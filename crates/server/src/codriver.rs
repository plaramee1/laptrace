//! The co-driver (#76): reads the stage's pace notes (crate::pacenotes) ahead
//! of the car in AC Rally, through the engineer's voice pipeline (Kokoro via
//! laptrace-voice, played by the pit wall) but in its own voice and role.
//!
//! - Only in AC Rally, and only when switched on (settings key `codriver`); the
//!   race engineer's own on/off does not matter.
//! - A note is called when the car is `lead_s` (default 2.5 s) away from it at
//!   the current speed, plus `LATENCY_S` for synthesis and the radio; never
//!   closer than `MIN_LEAD_M`.
//! - It never talks over itself: after a call it waits until the call has been
//!   said (word count at the voice speed, as the corner coach does) plus
//!   `GAP_MS`. Notes that come due while it speaks are said together in the
//!   next call (up to `MAX_BUNDLE`), and a note it can no longer call
//!   `MIN_AHEAD_S` before the car gets there is dropped rather than said late.
//! - The clock or distance going back (a restart) starts from the first note.

use crate::pacenotes;
use serde::{Deserialize, Serialize};
use std::sync::atomic::Ordering;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Synthesis + websocket + radio, seconds, added to the lead.
pub const LATENCY_S: f32 = 0.4;
pub const MIN_LEAD_M: f32 = 25.0;
pub const GAP_MS: u64 = 250;
pub const MAX_BUNDLE: usize = 3;
pub const MIN_AHEAD_S: f32 = 0.6;
/// Below this the car is treated as moving at it (the line, a spin).
const MIN_SPEED_MS: f32 = 3.0;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub enabled: bool,
    pub voice: String,
    pub speed: f32,
    /// Seconds ahead of the note at the current speed.
    pub lead_s: f32,
}

impl Default for Settings {
    fn default() -> Self {
        Settings { enabled: false, voice: "bf_emma".into(), speed: 1.15, lead_s: 2.5 }
    }
}

impl Settings {
    pub fn sane(mut self) -> Self {
        if !crate::engineer::VOICES.contains(&self.voice.as_str()) {
            self.voice = Settings::default().voice;
        }
        self.speed = if self.speed.is_finite() { self.speed.clamp(0.7, 1.5) } else { 1.15 };
        self.lead_s = if self.lead_s.is_finite() { self.lead_s.clamp(1.0, 5.0) } else { 2.5 };
        self
    }
}

/// A note as the co-driver says it.
#[derive(Clone, Debug, PartialEq)]
pub struct Spoken {
    pub at_m: f32,
    pub text: String,
    pub speech: String,
}

impl Spoken {
    pub fn of(n: &pacenotes::Note) -> Self {
        Spoken { at_m: n.at_m, text: n.text.clone(), speech: pacenotes::speech(&n.text) }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Tick {
    pub now_ms: u64,
    /// Metres along the stage.
    pub dist_m: f32,
    pub speed_kmh: f32,
    /// Stage clock, ms.
    pub clock_ms: i32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Call {
    /// Indices of the notes said.
    pub notes: Vec<usize>,
    pub text: String,
    pub speech: String,
    /// How long it takes to say, seconds.
    pub secs: f32,
}

#[derive(Default)]
pub struct CoDriver {
    next: usize,
    busy_until: u64,
    last: Option<(f32, i32)>,
}

impl CoDriver {
    pub fn reset(&mut self) {
        *self = CoDriver::default();
    }

    /// One tick: the call to make now, if any.
    pub fn step(&mut self, notes: &[Spoken], t: &Tick, lead_s: f32, voice_speed: f32) -> Option<Call> {
        if let Some((d, c)) = self.last {
            if t.dist_m + 30.0 < d || t.clock_ms + 500 < c {
                self.reset(); // restart
            }
        }
        self.last = Some((t.dist_m, t.clock_ms));
        let v = (t.speed_kmh / 3.6).max(MIN_SPEED_MS);
        // Too late for these: the car is (nearly) there.
        while self.next < notes.len() && notes[self.next].at_m - t.dist_m < (v * MIN_AHEAD_S).max(2.0) {
            self.next += 1;
        }
        if self.next >= notes.len() || t.now_ms < self.busy_until {
            return None;
        }
        let lead = |extra_s: f32| (v * (lead_s + LATENCY_S + extra_s)).max(MIN_LEAD_M);
        if notes[self.next].at_m - t.dist_m > lead(0.0) {
            return None;
        }
        // This note, and the ones that come due before it has been said.
        let mut idx = vec![self.next];
        let mut secs = crate::cornercoach::speech_s(&notes[self.next].speech, voice_speed);
        while idx.len() < MAX_BUNDLE {
            let j = self.next + idx.len();
            if j >= notes.len() || notes[j].at_m - t.dist_m > lead(secs) {
                break;
            }
            secs += crate::cornercoach::speech_s(&notes[j].speech, voice_speed);
            idx.push(j);
        }
        self.next += idx.len();
        self.busy_until = t.now_ms + (secs * 1000.0) as u64 + GAP_MS + (LATENCY_S * 1000.0) as u64;
        let join = |f: fn(&Spoken) -> &str| idx.iter().map(|&i| f(&notes[i])).collect::<Vec<_>>().join(", ");
        Some(Call { text: join(|n| &n.text), speech: join(|n| &n.speech), secs, notes: idx })
    }
}

// ---------------------------------------------------------------- live

static SETTINGS: Mutex<Option<Settings>> = Mutex::new(None);

pub fn settings(db: &std::path::Path) -> Settings {
    let mut s = SETTINGS.lock().unwrap();
    s.get_or_insert_with(|| {
        rusqlite::Connection::open(db)
            .ok()
            .and_then(|c| crate::store::setting(&c, "codriver"))
            .and_then(|v| serde_json::from_str::<Settings>(&v).ok())
            .unwrap_or_default()
            .sane()
    })
    .clone()
}

/// The stage being driven, from the live state: (stage, length, tick).
fn live(app: &crate::Shared, now_ms: u64) -> Option<(String, f32, Tick)> {
    let l = app.live.lock().unwrap();
    if l.game != Some(laptrace_proto::Game::Rally) || l.last_rx.is_none_or(|t| t.elapsed() > Duration::from_secs(2)) {
        return None;
    }
    let (g, s) = (l.graphics.as_ref()?, l.statics.as_ref()?);
    let speed_kmh = l.physics.as_ref().map_or(0.0, |p| p.speed_kmh);
    Some((s.track.clone(), s.track_length_m, Tick { now_ms, dist_m: g.distance_traveled, speed_kmh, clock_ms: g.current_ms }))
}

fn load(app: &crate::Shared, track: &str, voice: &str, speed: f32) -> Vec<Spoken> {
    let notes = crate::store::open(&app.db_path)
        .ok()
        .and_then(|c| pacenotes::stage_notes(&c, track, "").ok().flatten())
        .map(|s| s.notes.iter().map(Spoken::of).collect::<Vec<_>>())
        .unwrap_or_default();
    // Every single note in the co-driver's voice now, so most calls are cache hits.
    let t0 = Instant::now();
    let failed = notes.iter().filter(|n| app.engineer.phrase_in(voice, speed, &n.speech).is_err()).count();
    eprintln!("laptrace-server: co-driver: {} notes for {track} ready in {} ms ({failed} failed)", notes.len(), t0.elapsed().as_millis());
    notes
}

/// Runs the co-driver at 20 Hz.
pub fn spawn(app: crate::Shared) {
    tokio::spawn(async move {
        let start = Instant::now();
        let mut tick = tokio::time::interval(Duration::from_millis(50));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let mut cd = CoDriver::default();
        // (stage, edits generation, voice) the notes were loaded for.
        let mut loaded: Option<(String, u64, String)> = None;
        let mut notes: Vec<Spoken> = Vec::new();
        let mut last_clock = 0;
        loop {
            tick.tick().await;
            let s = settings(&app.db_path);
            let now = start.elapsed().as_millis() as u64;
            let Some((track, _len, t)) = (if s.enabled { live(&app, now) } else { None }) else {
                cd.reset();
                continue;
            };
            // Reload on a new stage, an edit, a voice change, or a restart (a new best run).
            let want = (track.clone(), pacenotes::EDITS.load(Ordering::SeqCst), format!("{}|{:.2}", s.voice, s.speed));
            if loaded.as_ref() != Some(&want) || t.clock_ms + 500 < last_clock {
                let (a, tr, v, sp) = (app.clone(), track.clone(), s.voice.clone(), s.speed);
                notes = tokio::task::spawn_blocking(move || load(&a, &tr, &v, sp)).await.unwrap_or_default();
                loaded = Some(want);
            }
            last_clock = t.clock_ms;
            let Some(call) = cd.step(&notes, &t, s.lead_s, s.speed) else { continue };
            if !app.engineer.listening() {
                continue;
            }
            eprintln!("laptrace-server: co-driver \"{}\" at {:.0} m, {:.0} km/h", call.text, t.dist_m, t.speed_kmh);
            let a = app.clone();
            tokio::task::spawn_blocking(move || a.engineer.say_as("codriver", call.text, call.speech, &s.voice, s.speed));
        }
    });
}

// ---------------------------------------------------------------- HTTP

use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::get;
use axum::{Json, Router};

pub fn routes() -> Router<crate::Shared> {
    Router::new().route("/api/codriver/settings", get(get_settings).put(put_settings))
}

async fn get_settings(State(app): State<crate::Shared>) -> Json<Settings> {
    Json(settings(&app.db_path))
}

async fn put_settings(State(app): State<crate::Shared>, Json(s): Json<Settings>) -> Result<Json<Settings>, StatusCode> {
    let s = s.sane();
    let (path, json) = (app.db_path.clone(), serde_json::to_string(&s).unwrap_or_default());
    tokio::task::spawn_blocking(move || {
        let conn = crate::store::open(&path).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        crate::store::set_setting(&conn, "codriver", &json).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)
    })
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)??;
    *SETTINGS.lock().unwrap() = Some(s.clone());
    Ok(Json(s))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(at_m: f32, text: &str) -> Spoken {
        Spoken { at_m, text: text.into(), speech: pacenotes::speech(text) }
    }

    /// Drive the notes at a constant speed from `from_m`, 20 Hz; every call with the distance it was made at.
    fn drive(notes: &[Spoken], kmh: f32, from_m: f32, to_m: f32, lead_s: f32) -> Vec<(f32, u64, Call)> {
        let mut cd = CoDriver::default();
        let mut out = Vec::new();
        let v = kmh / 3.6;
        let mut now = 0u64;
        let mut d = from_m;
        while d < to_m {
            if let Some(c) = cd.step(notes, &Tick { now_ms: now, dist_m: d, speed_kmh: kmh, clock_ms: now as i32 }, lead_s, 1.0) {
                out.push((d, now, c));
            }
            now += 50;
            d += v * 0.05;
        }
        out
    }

    #[test]
    fn calls_a_note_its_lead_ahead_at_the_current_speed() {
        let notes = [note(1000.0, "left 4, 100")];
        for kmh in [72.0f32, 144.0] {
            let calls = drive(&notes, kmh, 0.0, 1100.0, 2.5);
            assert_eq!(calls.len(), 1);
            let (d, _, c) = &calls[0];
            let secs_ahead = (1000.0 - d) / (kmh / 3.6);
            assert!((secs_ahead - (2.5 + LATENCY_S)).abs() < 0.1, "{kmh} km/h: called {secs_ahead:.2} s ahead");
            assert_eq!((c.text.as_str(), c.speech.as_str()), ("left 4, 100", "left four, one hundred"));
        }
        // A longer lead calls earlier.
        let (d, _, _) = drive(&notes, 72.0, 0.0, 1100.0, 4.0)[0].clone();
        assert!((1000.0 - d) / 20.0 > 4.3);
        // Crawling: never closer than MIN_LEAD_M.
        let (d, _, _) = drive(&notes, 5.0, 900.0, 1100.0, 2.5)[0].clone();
        assert!((1000.0 - d - MIN_LEAD_M).abs() < 1.0, "{d}");
    }

    #[test]
    fn never_talks_over_itself_and_bundles_what_comes_due() {
        // A busy stretch at 100 km/h: notes every 25-60 m.
        let notes: Vec<Spoken> = [300.0, 325.0, 360.0, 420.0, 450.0, 480.0, 540.0, 600.0, 900.0]
            .iter()
            .enumerate()
            .map(|(i, &m)| note(m, if i % 2 == 0 { "right 3 into" } else { "left 5 long, 50" }))
            .collect();
        let calls = drive(&notes, 100.0, 0.0, 1000.0, 2.5);
        // Each call starts after the last one has been said.
        for w in calls.windows(2) {
            let (_, t0, c0) = &w[0];
            let (_, t1, _) = &w[1];
            assert!(*t1 as f32 >= *t0 as f32 + c0.secs * 1000.0, "call at {t1} ms overlaps the one at {t0} ms ({:.2} s)", c0.secs);
        }
        // Every note said exactly once, in order, some together.
        let said: Vec<usize> = calls.iter().flat_map(|c| c.2.notes.clone()).collect();
        assert_eq!(said, (0..notes.len()).collect::<Vec<_>>());
        assert!(calls.iter().any(|c| c.2.notes.len() > 1), "close notes are bundled");
        assert!(calls.iter().all(|c| c.2.notes.len() <= MAX_BUNDLE));
        // And none is said once the car is nearly there.
        for (d, _, c) in &calls {
            let first = &notes[c.notes[0]];
            assert!(first.at_m - d >= 100.0 / 3.6 * MIN_AHEAD_S, "{} called at {d}", first.text);
        }
    }

    #[test]
    fn a_note_too_close_is_dropped_not_said_late() {
        // Four long notes 10-20 m apart at 180 km/h: three fit in one call, the fourth is passed while they are said.
        let long = "caution hairpin left over crest don't cut, 30";
        let notes = [note(500.0, long), note(520.0, long), note(530.0, long), note(540.0, long), note(1200.0, "right 6")];
        let calls = drive(&notes, 180.0, 0.0, 1300.0, 2.5);
        let said: Vec<usize> = calls.iter().flat_map(|c| c.2.notes.clone()).collect();
        assert_eq!(calls[0].2.notes.len(), MAX_BUNDLE);
        assert!(!said.contains(&3), "the fourth comes due while the first three are said, and is passed by then: {said:?}");
        assert!(said.contains(&4));
    }

    #[test]
    fn starts_again_after_a_restart() {
        let notes = [note(100.0, "left 3"), note(400.0, "right 3")];
        let mut cd = CoDriver::default();
        let mut said = Vec::new();
        let mut now = 0;
        for lap in 0..2 {
            let mut d = 0.0;
            while d < 500.0 {
                if let Some(c) = cd.step(&notes, &Tick { now_ms: now, dist_m: d, speed_kmh: 72.0, clock_ms: (d * 50.0) as i32 }, 2.5, 1.0) {
                    said.push((lap, c.text));
                }
                now += 50;
                d += 1.0;
            }
        }
        assert_eq!(said, vec![(0, "left 3".to_string()), (0, "right 3".into()), (1, "left 3".into()), (1, "right 3".into())]);
        // Joining mid-stage: the notes behind are not said.
        let calls = drive(&notes, 72.0, 200.0, 500.0, 2.5);
        assert_eq!(calls.iter().map(|c| c.2.text.as_str()).collect::<Vec<_>>(), vec!["right 3"]);
    }

    #[test]
    fn settings_are_kept_sane() {
        let s = Settings { voice: "nope".into(), speed: 9.0, lead_s: f32::NAN, ..Default::default() }.sane();
        assert_eq!((s.voice.as_str(), s.speed, s.lead_s), ("bf_emma", 1.5, 2.5));
        assert!(!Settings::default().enabled, "off until switched on");
    }
}
