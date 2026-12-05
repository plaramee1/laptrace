//! Recce mode for AC Rally pace notes (#344).
//!
//! A slow run where the driver says the calls on push-to-talk and laptrace
//! pins each one to the distance along the stage where the driver started
//! speaking. Stopping shows the recorded set on the Stages page for review;
//! only "Use these notes" replaces the stage's notes (crate::pacenotes::save,
//! so the generated set stays there to reset to).
//!
//! - **Hearing**: crate::talk::ask_audio hands every transcript to `on_heard`
//!   first. While a recce of the stage being driven is recording, the
//!   transcript is a call, not a question for the engineer: it is put in the
//!   house style by `normalize` ("four left one fifty" → "left 4, 150") and the
//!   co-driver's reply reads it back. "Scratch" (or "delete", "undo") takes the
//!   last call out. Words that are no call at all get "Say again?".
//! - **Distance**: a 20 Hz loop keeps the last `HIST_S` seconds of (time,
//!   distance) while recording. A call is pinned where the car was when the
//!   push-to-talk clip began (WAV length from its header; `GUESS_CLIP_MS` for
//!   a browser clip), not where it was once Whisper had finished.
//! - **Kept**: the recording is stored in the settings table (key `recce`)
//!   after every change, so it survives a restart until applied or discarded.
//! - POST /api/recce/call takes a typed call (and an optional `at_m`), which is
//!   also how a test scripts the talk input without a microphone.

use crate::pacenotes::{self, Note};
use crate::{store, Shared};
use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::sync::Mutex;
use std::time::Duration;

/// Seconds of distance history kept while recording.
pub const HIST_S: i64 = 30;
/// A browser clip's length is not known (webm); assume this much speech.
pub const GUESS_CLIP_MS: i64 = 1500;
/// The distance going back more than this is a restart: the history starts again.
const RESTART_M: f32 = 30.0;

// ---------------------------------------------------------------- the call grammar

/// A call taken apart: what the editor's chips and a recce transcript both build.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Call {
    /// 0, 1 "caution", 2 "double caution".
    pub caution: u8,
    pub dir: Option<&'static str>,
    pub sev: Option<u32>,
    pub hairpin: bool,
    pub long: bool,
    /// "tightens" / "opens".
    pub shape: Option<&'static str>,
    pub crest: bool,
    pub jump: bool,
    pub dont_cut: bool,
    /// "keep in" / "keep out".
    pub keep: Option<&'static str>,
    /// Anything else said, in order ("narrows", "bump").
    pub extra: Vec<String>,
    pub into: bool,
    /// The distance to the next call, metres.
    pub dist: Option<u32>,
}

/// Words that make a transcript a call even without a direction.
const KNOWN_EXTRA: [&str; 24] = [
    "flat", "square", "narrows", "bump", "bumps", "ruts", "finish", "junction", "care", "water", "ford", "bridge", "gravel", "tarmac", "late",
    "early", "brake", "tree", "rock", "wall", "middle", "fence", "ditch", "maybe",
];
/// Said but not part of a call.
const FILLER: [&str; 9] = ["and", "the", "then", "uh", "um", "a", "er", "okay", "ok"];

#[derive(Clone, Debug, PartialEq)]
enum Tok {
    W(String),
    N(u32),
}

fn unit(w: &str) -> Option<u32> {
    let us = ["zero", "one", "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten", "eleven", "twelve", "thirteen", "fourteen", "fifteen", "sixteen", "seventeen", "eighteen", "nineteen"];
    match w {
        "won" => Some(1),
        "to" | "too" => None, // too risky: "keep left to the..." is not a 2
        "for" => None,
        _ => us.iter().position(|u| *u == w).map(|i| i as u32),
    }
}

fn tens(w: &str) -> Option<u32> {
    let ts = ["twenty", "thirty", "forty", "fifty", "sixty", "seventy", "eighty", "ninety"];
    ts.iter().position(|t| *t == w).map(|i| 20 + 10 * i as u32)
}

/// Words and numbers: "four left one fifty" → [4, left, 150].
fn tokens(heard: &str) -> Vec<Tok> {
    let clean: String = heard.to_lowercase().replace(['’', '`'], "'").chars().map(|c| if c.is_alphanumeric() || c == '\'' { c } else { ' ' }).collect();
    let words: Vec<String> = clean.split_whitespace().map(|w| w.trim_matches('\'').to_string()).filter(|w| !w.is_empty()).collect();
    let mut out: Vec<Tok> = Vec::new();
    // The number being built from words, and what its last word was.
    #[derive(PartialEq, Clone, Copy)]
    enum Last {
        None,
        Unit,
        Tens,
        TensUnit,
        Hundred,
    }
    let mut cur: Option<u32> = None;
    let mut last = Last::None;
    let flush = |out: &mut Vec<Tok>, cur: &mut Option<u32>, last: &mut Last| {
        if let Some(v) = cur.take() {
            out.push(Tok::N(v));
        }
        *last = Last::None;
    };
    for (i, w) in words.iter().enumerate() {
        let next_is_hundred = words.get(i + 1).is_some_and(|n| n == "hundred" || n == "thousand");
        if w == "and" && last == Last::Hundred && words.get(i + 1).is_some_and(|n| unit(n).is_some() || tens(n).is_some()) {
            continue; // "one hundred and fifty"
        }
        if let Ok(v) = w.parse::<u32>() {
            flush(&mut out, &mut cur, &mut last);
            out.push(Tok::N(v));
        } else if let Some(u) = unit(w).or_else(|| (w == "a" && next_is_hundred).then_some(1)) {
            match last {
                Last::Tens | Last::Hundred => {
                    *cur.get_or_insert(0) += u;
                    last = if last == Last::Tens { Last::TensUnit } else { Last::Unit };
                }
                _ => {
                    flush(&mut out, &mut cur, &mut last);
                    cur = Some(u);
                    last = Last::Unit;
                }
            }
        } else if let Some(t) = tens(w) {
            match (last, cur) {
                // "one fifty" = 150: a lone digit then tens.
                (Last::Unit, Some(c)) if (1..10).contains(&c) => {
                    cur = Some(c * 100 + t);
                    last = Last::Tens;
                }
                (Last::Hundred, Some(c)) => {
                    cur = Some(c + t);
                    last = Last::Tens;
                }
                _ => {
                    flush(&mut out, &mut cur, &mut last);
                    cur = Some(t);
                    last = Last::Tens;
                }
            }
        } else if w == "hundred" || w == "thousand" {
            let k = if w == "hundred" { 100 } else { 1000 };
            cur = Some(cur.unwrap_or(1).max(1) * k);
            last = Last::Hundred;
        } else {
            flush(&mut out, &mut cur, &mut last);
            out.push(Tok::W(w.clone()));
        }
    }
    flush(&mut out, &mut cur, &mut last);
    out
}

/// Take a call apart. Typed calls ("left 4 long, 100") and transcripts
/// ("Four left, long, one hundred.") both work.
pub fn parse(text: &str) -> Call {
    let t = tokens(text);
    let mut c = Call::default();
    let w = |i: usize| match t.get(i) {
        Some(Tok::W(s)) => s.as_str(),
        _ => "",
    };
    let n = |i: usize| match t.get(i) {
        Some(Tok::N(v)) => Some(*v),
        _ => None,
    };
    let mut i = 0;
    while i < t.len() {
        let word = w(i);
        match (word, n(i)) {
            (_, Some(v)) => {
                // A 1-6 next to a direction is its severity; any other number is the distance.
                let by_dir = matches!(w(i + 1), "left" | "right") || (i > 0 && matches!(w(i - 1), "left" | "right"));
                if (1..=6).contains(&v) && c.sev.is_none() && by_dir {
                    c.sev = Some(v);
                } else if v >= 10 {
                    c.dist = Some(v);
                } else if c.sev.is_none() && (1..=6).contains(&v) {
                    c.sev = Some(v);
                } else {
                    c.extra.push(v.to_string());
                }
            }
            ("left" | "right", _) => c.dir = Some(if word == "left" { "left" } else { "right" }),
            ("double" | "doubles", _) if w(i + 1) == "caution" => {
                c.caution = 2;
                i += 1;
            }
            ("caution", _) => c.caution = c.caution.max(1),
            ("hairpin" | "hairpins", _) => c.hairpin = true,
            ("long", _) => c.long = true,
            ("tightens" | "tighten" | "tightening" | "tight", _) => c.shape = Some("tightens"),
            ("opens" | "open" | "opening", _) => c.shape = Some("opens"),
            ("over", _) if matches!(w(i + 1), "crest" | "jump") => {}
            ("crest" | "crests", _) => c.crest = true,
            ("jump" | "jumps", _) => c.jump = true,
            ("don't" | "dont" | "do" | "no", _) if w(i + 1) == "cut" || (w(i + 1) == "not" && w(i + 2) == "cut") => {
                c.dont_cut = true;
                i += if w(i + 1) == "cut" { 1 } else { 2 };
            }
            ("keep", _) if matches!(w(i + 1), "in" | "inside") => {
                c.keep = Some("keep in");
                i += 1;
            }
            ("keep", _) if matches!(w(i + 1), "out" | "outside") => {
                c.keep = Some("keep out");
                i += 1;
            }
            ("into", _) => c.into = true,
            (f, _) if FILLER.contains(&f) => {}
            (other, _) => c.extra.push(other.to_string()),
        }
        i += 1;
    }
    c
}

impl Call {
    pub fn corner(&self) -> bool {
        self.dir.is_some() || self.hairpin
    }

    /// Is there a call in it at all ("thank you" is not)?
    pub fn is_call(&self) -> bool {
        self.corner()
            || self.crest
            || self.jump
            || self.caution > 0
            || self.dont_cut
            || self.keep.is_some()
            || self.shape.is_some()
            || self.long
            || self.extra.iter().any(|e| KNOWN_EXTRA.contains(&e.as_str()))
    }

    pub fn kind(&self) -> &'static str {
        if self.corner() {
            "corner"
        } else if self.jump {
            "jump"
        } else if self.crest {
            "crest"
        } else {
            "note"
        }
    }

    /// In the generated notes' order: "double caution left 4 long tightens over crest don't cut keep in narrows into, 100".
    pub fn render(&self) -> String {
        let mut ws: Vec<String> = Vec::new();
        match self.caution {
            0 => {}
            1 => ws.push("caution".into()),
            _ => ws.push("double caution".into()),
        }
        if self.hairpin {
            ws.push("hairpin".into());
            ws.extend(self.dir.map(String::from));
        } else if let Some(d) = self.dir {
            ws.push(d.into());
            ws.extend(self.sev.map(|s| s.to_string()));
        } else if let Some(s) = self.sev {
            ws.push(s.to_string());
        }
        if !self.corner() {
            if self.jump {
                ws.push("jump".into());
            } else if self.crest {
                ws.push("crest".into());
            }
        }
        if self.long {
            ws.push("long".into());
        }
        ws.extend(self.shape.map(String::from));
        if self.corner() && (self.crest || self.jump) {
            ws.push(if self.jump { "over jump" } else { "over crest" }.into());
        }
        if self.dont_cut {
            ws.push("don't cut".into());
        }
        ws.extend(self.keep.map(String::from));
        ws.extend(self.extra.iter().cloned());
        if self.into {
            ws.push("into".into());
        }
        let mut text = ws.join(" ");
        if let Some(d) = self.dist {
            text = if text.is_empty() { d.to_string() } else { format!("{text}, {d}") };
        }
        text
    }
}

/// A transcript in the house style, or None when it holds no call.
pub fn normalize(heard: &str) -> Option<(String, &'static str)> {
    let c = parse(heard);
    c.is_call().then(|| (c.render(), c.kind()))
}

fn is_scratch(heard: &str) -> bool {
    let t = tokens(heard);
    t.len() <= 3 && t.iter().any(|w| matches!(w, Tok::W(s) if matches!(s.as_str(), "scratch" | "delete" | "undo" | "cancel")))
}

// ---------------------------------------------------------------- recording

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Pin {
    pub at_m: f32,
    pub text: String,
    pub kind: String,
    /// What Whisper heard.
    pub heard: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Recce {
    pub track: String,
    pub layout: String,
    pub active: bool,
    pub started_ms: i64,
    pub pins: Vec<Pin>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Heard {
    Pinned(Pin),
    Scratched(Option<Pin>),
    NotACall,
}

impl Recce {
    pub fn new(track: &str, layout: &str, now_ms: i64) -> Self {
        Recce { track: track.into(), layout: layout.into(), active: true, started_ms: now_ms, pins: Vec::new() }
    }

    /// Take what was heard at `at_m` metres.
    pub fn hear(&mut self, heard: &str, at_m: f32) -> Heard {
        if is_scratch(heard) {
            return Heard::Scratched(self.pins.pop());
        }
        let Some((text, kind)) = normalize(heard) else { return Heard::NotACall };
        let pin = Pin { at_m: (at_m.max(0.0) * 10.0).round() / 10.0, text, kind: kind.into(), heard: heard.trim().into() };
        // Kept in distance order: a call typed in afterwards for an earlier corner goes where it belongs.
        let k = self.pins.partition_point(|p| p.at_m <= pin.at_m);
        self.pins.insert(k, pin.clone());
        Heard::Pinned(pin)
    }

    pub fn notes(&self) -> Vec<Note> {
        self.pins.iter().map(|p| Note { at_m: p.at_m, text: p.text.clone(), kind: p.kind.clone(), detail: None }).collect()
    }
}

/// (caption, speech) the co-driver answers with.
pub fn reply(h: &Heard) -> (String, String) {
    match h {
        Heard::Pinned(p) => (format!("Recce {:.2} km: {}", p.at_m / 1000.0, p.text), pacenotes::speech(&p.text)),
        Heard::Scratched(Some(p)) => (format!("Recce: scratched {}", p.text), "Scratched.".into()),
        Heard::Scratched(None) => ("Recce: nothing to scratch".into(), "Nothing to scratch.".into()),
        Heard::NotACall => ("Recce: say again?".into(), "Say again?".into()),
    }
}

/// The distance at `ms`, from (ms, metres) samples in time order.
pub fn dist_at(hist: &VecDeque<(i64, f32)>, ms: i64) -> Option<f32> {
    let (first, last) = (hist.front()?, hist.back()?);
    if ms <= first.0 {
        return Some(first.1);
    }
    if ms >= last.0 {
        return Some(last.1);
    }
    let k = hist.partition_point(|s| s.0 <= ms);
    let (a, b) = (hist[k - 1], hist[k]);
    let f = if b.0 > a.0 { (ms - a.0) as f32 / (b.0 - a.0) as f32 } else { 0.0 };
    Some(a.1 + f * (b.1 - a.1))
}

/// Add a sample, dropping what is older than HIST_S, and everything on a restart.
pub fn push_hist(hist: &mut VecDeque<(i64, f32)>, ms: i64, dist_m: f32) {
    if hist.back().is_some_and(|b| dist_m + RESTART_M < b.1) {
        hist.clear();
    }
    hist.push_back((ms, dist_m));
    while hist.front().is_some_and(|f| f.0 < ms - HIST_S * 1000) {
        hist.pop_front();
    }
}

/// When the driver started speaking: the clip's length back from when it arrived.
pub fn spoke_at(ctype: &str, body: &[u8], arrived_ms: i64) -> i64 {
    arrived_ms - wav_ms(ctype, body).unwrap_or(GUESS_CLIP_MS)
}

/// A WAV clip's length from its header (byte rate and data chunk).
pub fn wav_ms(ctype: &str, b: &[u8]) -> Option<i64> {
    if !ctype.contains("wav") || b.len() < 12 || &b[0..4] != b"RIFF" || &b[8..12] != b"WAVE" {
        return None;
    }
    let u32_at = |o: usize| b.get(o..o + 4).map(|s| u32::from_le_bytes([s[0], s[1], s[2], s[3]]));
    let (mut o, mut rate, mut data) = (12usize, None, None);
    while o + 8 <= b.len() {
        let size = u32_at(o + 4)? as usize;
        match &b[o..o + 4] {
            b"fmt " => rate = u32_at(o + 8 + 8),
            b"data" => data = Some(size.min(b.len() - o - 8)),
            _ => {}
        }
        o += 8 + size + (size & 1);
    }
    let (rate, data) = (rate.filter(|r| *r > 0)?, data?);
    Some((data as i64 * 1000) / rate as i64)
}

// ---------------------------------------------------------------- live

struct Live {
    /// None until read from the database.
    recce: Option<Option<Recce>>,
    hist: VecDeque<(i64, f32)>,
}

static STATE: Mutex<Live> = Mutex::new(Live { recce: None, hist: VecDeque::new() });
const KEY: &str = "recce";

pub fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)
}

fn loaded<'a>(s: &'a mut Live, db: &std::path::Path) -> &'a mut Option<Recce> {
    s.recce.get_or_insert_with(|| store::open(db).ok().and_then(|c| store::setting(&c, KEY)).and_then(|v| serde_json::from_str(&v).ok()))
}

fn persist(db: &std::path::Path, r: &Option<Recce>) {
    let Ok(conn) = store::open(db) else { return };
    let res = match r {
        Some(r) => store::set_setting(&conn, KEY, &serde_json::to_string(r).unwrap_or_default()),
        None => conn.execute("DELETE FROM settings WHERE key = ?1", [KEY]).map(|_| ()),
    };
    if let Err(e) = res {
        eprintln!("laptrace-server: recce not kept: {e}");
    }
}

/// The rally stage being driven: (track, metres along it).
fn driving(app: &Shared) -> Option<(String, f32)> {
    let l = app.live.lock().unwrap();
    if l.game != Some(laptrace_proto::Game::Rally) || l.last_rx.is_none_or(|t| t.elapsed() > Duration::from_secs(2)) {
        return None;
    }
    Some((l.statics.as_ref()?.track.clone(), l.graphics.as_ref()?.distance_traveled))
}

/// Keeps the distance history while a recce is recording.
pub fn spawn(app: Shared) {
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(Duration::from_millis(50));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            tick.tick().await;
            let d = driving(&app);
            let mut s = STATE.lock().unwrap();
            let rec = s.recce.as_ref().and_then(|r| r.as_ref()).is_some_and(|r| r.active);
            match d {
                Some((_, m)) if rec => push_hist(&mut s.hist, now_ms(), m),
                _ => s.hist.clear(),
            }
        }
    });
}

/// A push-to-talk transcript (crate::talk): Some(caption, speech) when a recce of
/// the stage being driven took it, None to let the engineer answer.
pub fn on_heard(app: &Shared, heard: &str, spoke_ms: i64) -> Option<(String, String)> {
    let (track, now_m) = driving(app)?;
    let mut s = STATE.lock().unwrap();
    let at = dist_at(&s.hist, spoke_ms).unwrap_or(now_m);
    let r = loaded(&mut s, &app.db_path);
    let rec = r.as_mut().filter(|r| r.active && r.track == track)?;
    let h = rec.hear(heard, at);
    eprintln!("laptrace-server: recce heard {heard:?} at {at:.0} m -> {h:?}");
    let snapshot = r.clone();
    drop(s);
    persist(&app.db_path, &snapshot);
    Some(reply(&h))
}

// ---------------------------------------------------------------- HTTP

#[derive(Serialize)]
struct Status {
    recce: Option<Recce>,
    /// The rally stage being driven now, and where.
    live_track: Option<String>,
    live_m: Option<f32>,
}

#[derive(Deserialize)]
struct StartBody {
    track: String,
    #[serde(default)]
    layout: String,
    /// Carry on with the stopped recording of this stage instead of a new one.
    #[serde(default)]
    resume: bool,
}

#[derive(Deserialize)]
struct CallBody {
    text: String,
    at_m: Option<f32>,
}

#[derive(Deserialize, Default)]
struct ApplyBody {
    /// The reviewed list; the recording as it is when absent.
    notes: Option<Vec<Note>>,
}

fn status(app: &Shared) -> Status {
    let live = driving(app);
    let mut s = STATE.lock().unwrap();
    Status { recce: loaded(&mut s, &app.db_path).clone(), live_track: live.as_ref().map(|l| l.0.clone()), live_m: live.map(|l| l.1) }
}

/// Change the recording under the lock, then keep it.
fn change<T>(app: &Shared, f: impl FnOnce(&mut Option<Recce>) -> Result<T, (StatusCode, String)>) -> Result<T, (StatusCode, String)> {
    let mut s = STATE.lock().unwrap();
    let r = loaded(&mut s, &app.db_path);
    let out = f(r)?;
    let snap = r.clone();
    drop(s);
    persist(&app.db_path, &snap);
    Ok(out)
}

type Res<T> = Result<Json<T>, (StatusCode, String)>;

async fn get_status(State(app): State<Shared>) -> Json<Status> {
    Json(tokio::task::spawn_blocking(move || status(&app)).await.unwrap_or(Status { recce: None, live_track: None, live_m: None }))
}

async fn start(State(app): State<Shared>, Json(b): Json<StartBody>) -> Res<Status> {
    let a = app.clone();
    tokio::task::spawn_blocking(move || {
        change(&a, |r| {
            match r {
                Some(rec) if b.resume && rec.track == b.track && rec.layout == b.layout => rec.active = true,
                _ => *r = Some(Recce::new(&b.track, &b.layout, now_ms())),
            }
            Ok(())
        })?;
        STATE.lock().unwrap().hist.clear();
        Ok(Json(status(&a)))
    })
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
}

async fn stop(State(app): State<Shared>) -> Res<Status> {
    let a = app.clone();
    tokio::task::spawn_blocking(move || {
        change(&a, |r| {
            if let Some(r) = r {
                r.active = false;
            }
            Ok(())
        })?;
        Ok(Json(status(&a)))
    })
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
}

/// A typed or scripted call, pinned at `at_m` or where the car is now.
async fn call(State(app): State<Shared>, Json(b): Json<CallBody>) -> Res<serde_json::Value> {
    let a = app.clone();
    tokio::task::spawn_blocking(move || {
        let live = driving(&a);
        let h = change(&a, |r| {
            let rec = r.as_mut().ok_or((StatusCode::CONFLICT, "no recce".to_string()))?;
            let at = match (b.at_m, &live) {
                (Some(m), _) if m.is_finite() => m,
                (_, Some((t, m))) if *t == rec.track => *m,
                _ => return Err((StatusCode::CONFLICT, "not driving this stage: give at_m".into())),
            };
            Ok(rec.hear(&b.text, at))
        })?;
        eprintln!("laptrace-server: recce call {:?} -> {h:?}", b.text);
        let (caption, _) = reply(&h);
        Ok(Json(serde_json::json!({ "caption": caption, "pinned": matches!(h, Heard::Pinned(_)) })))
    })
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
}

/// Replace the stage's notes with the recording (or the reviewed list) and end the recce.
async fn apply(State(app): State<Shared>, body: axum::body::Bytes) -> Res<pacenotes::StageNotes> {
    let b: ApplyBody = if body.iter().all(|c| c.is_ascii_whitespace()) {
        ApplyBody::default()
    } else {
        serde_json::from_slice(&body).map_err(|e| (StatusCode::BAD_REQUEST, e.to_string()))?
    };
    let a = app.clone();
    tokio::task::spawn_blocking(move || {
        let rec = change(&a, |r| r.take().ok_or((StatusCode::CONFLICT, "no recce".to_string())))?;
        let notes = b.notes.unwrap_or_else(|| rec.notes());
        let ise = |e: rusqlite::Error| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string());
        let conn = store::open(&a.db_path).map_err(ise)?;
        let run_id = pacenotes::stage_notes(&conn, &rec.track, &rec.layout).map_err(ise)?.and_then(|s| s.run_id);
        pacenotes::save(&conn, &rec.track, &rec.layout, notes, run_id).map_err(ise)?;
        pacenotes::stage_notes(&conn, &rec.track, &rec.layout).map_err(ise)?.map(Json).ok_or((StatusCode::NOT_FOUND, "no stage".into()))
    })
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
}

async fn discard(State(app): State<Shared>) -> Res<Status> {
    let a = app.clone();
    tokio::task::spawn_blocking(move || {
        change(&a, |r| {
            *r = None;
            Ok(())
        })?;
        Ok(Json(status(&a)))
    })
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
}

pub fn routes() -> Router<Shared> {
    Router::new()
        .route("/api/recce", get(get_status).delete(discard))
        .route("/api/recce/start", post(start))
        .route("/api/recce/stop", post(stop))
        .route("/api/recce/call", post(call))
        .route("/api/recce/apply", post(apply))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transcripts_become_calls_in_the_house_style() {
        for (heard, want) in [
            ("Left 4 long, 100.", "left 4 long, 100"),
            ("four left one fifty", "left 4, 150"),
            ("Right three tightens into.", "right 3 tightens into"),
            ("caution right two don't cut", "caution right 2 don't cut"),
            ("Double caution, hairpin left, keep in.", "double caution hairpin left keep in"),
            ("over crest left five keep out, seventy", "left 5 over crest keep out, 70"),
            ("Jump, two hundred.", "jump, 200"),
            ("crest one hundred and fifty", "crest, 150"),
            ("left six opens over jump, a hundred", "left 6 opens over jump, 100"),
            ("right 4 do not cut narrows, 30", "right 4 don't cut narrows, 30"),
            ("Left four, one thousand.", "left 4, 1000"),
        ] {
            assert_eq!(normalize(heard).map(|n| n.0).as_deref(), Some(want), "{heard:?}");
        }
        assert_eq!(normalize("Thank you."), None);
        assert_eq!(normalize(""), None);
        assert_eq!(normalize("What's the gap?"), None);
        assert_eq!(normalize("hairpin right").unwrap().1, "corner");
        assert_eq!(normalize("jump").unwrap().1, "jump");
        assert_eq!(normalize("caution bump").unwrap().1, "note");
    }

    #[test]
    fn render_round_trips_its_own_text() {
        for t in ["double caution left 4 long tightens over crest don't cut keep in, 100", "hairpin right into", "crest, 50", "caution jump"] {
            assert_eq!(parse(t).render(), t);
        }
    }

    #[test]
    fn calls_are_pinned_where_the_driver_started_speaking() {
        // Scripted recce: the car runs 0 → 600 m, slowing from 20 to 8 m/s at 300 m; the loop samples at 20 Hz.
        // The button goes down at 120 m, 310 m and 500 m; each clip is 1.6 s long and Whisper takes 0.4 s more.
        let script = [(120.0f32, "left four one hundred"), (310.0, "caution right two into"), (500.0, "crest")];
        let mut hist = VecDeque::new();
        let mut r = Recce::new("Loutraki", "", 0);
        let (mut t, mut d) = (1_000_000i64, 0.0f32);
        // (press time, transcript) waiting for Whisper.
        let mut pending: Vec<(i64, &str)> = Vec::new();
        let mut next = 0;
        let mut moved = Vec::new();
        while d < 600.0 {
            push_hist(&mut hist, t, d);
            if next < script.len() && d >= script[next].0 {
                pending.push((t, script[next].1));
                next += 1;
            }
            pending.retain(|&(press_t, said)| {
                let arrived = press_t + 1600;
                if t < arrived + 400 {
                    return true;
                }
                let spoke = spoke_at("audio/wav", &wav(1600), arrived);
                assert_eq!(spoke, press_t);
                let at = dist_at(&hist, spoke).unwrap();
                moved.push(d - at);
                assert!(matches!(r.hear(said, at), Heard::Pinned(_)));
                false
            });
            let v = if d < 300.0 { 20.0 } else { 8.0 };
            d += v * 0.05;
            t += 50;
        }
        assert!(moved.iter().all(|m| *m > 10.0), "the car has moved on by the time each is pinned: {moved:?}");
        let got: Vec<(f32, &str)> = r.pins.iter().map(|p| (p.at_m, p.text.as_str())).collect();
        assert_eq!(got.len(), 3, "{got:?}");
        for ((m, text), (want_m, want_t)) in got.iter().zip([(120.0, "left 4, 100"), (310.0, "caution right 2 into"), (500.0, "crest")]) {
            assert!((m - want_m).abs() <= 1.0, "{text} pinned at {m}, wanted {want_m}");
            assert_eq!(*text, want_t);
        }
        // Scratch the last, say again on noise; a late typed call slots in by distance.
        assert!(matches!(r.hear("Scratch that.", 520.0), Heard::Scratched(Some(ref p)) if p.text == "crest"));
        assert_eq!(r.hear("Thank you", 520.0), Heard::NotACall);
        r.hear("right 6", 200.0);
        assert_eq!(r.notes().iter().map(|n| n.text.as_str()).collect::<Vec<_>>(), vec!["left 4, 100", "right 6", "caution right 2 into"]);
        assert_eq!(r.notes()[1].kind, "corner");
    }

    #[test]
    fn history_starts_again_on_a_restart_and_forgets_the_old() {
        let mut h = VecDeque::new();
        push_hist(&mut h, 0, 500.0);
        push_hist(&mut h, 1000, 520.0);
        assert_eq!(dist_at(&h, 500), Some(510.0));
        push_hist(&mut h, 2000, 0.0); // restart
        assert_eq!(h.len(), 1);
        push_hist(&mut h, 2000 + HIST_S * 1000 + 1, 100.0);
        assert_eq!(h.len(), 1, "older than HIST_S dropped");
        assert_eq!(dist_at(&VecDeque::new(), 0), None);
    }

    #[test]
    fn clip_length_from_a_wav_header() {
        assert_eq!(wav_ms("audio/wav", &wav(2500)), Some(2500));
        assert_eq!(wav_ms("audio/webm", &wav(2500)), None);
        assert_eq!(spoke_at("audio/webm", b"\x1aE", 10_000), 10_000 - GUESS_CLIP_MS);
        assert_eq!(wav_ms("audio/wav", b"RIFFxxxxWAVE"), None);
    }

    /// A 16 kHz mono 16-bit WAV of `ms` milliseconds of silence.
    fn wav(ms: u32) -> Vec<u8> {
        let rate = 16_000u32;
        let data = rate * 2 * ms / 1000;
        let mut b = Vec::new();
        b.extend(b"RIFF");
        b.extend((36 + data).to_le_bytes());
        b.extend(b"WAVEfmt ");
        b.extend(16u32.to_le_bytes());
        b.extend(1u16.to_le_bytes());
        b.extend(1u16.to_le_bytes());
        b.extend(rate.to_le_bytes());
        b.extend((rate * 2).to_le_bytes());
        b.extend(2u16.to_le_bytes());
        b.extend(16u16.to_le_bytes());
        b.extend(b"data");
        b.extend(data.to_le_bytes());
        b.extend(vec![0u8; data as usize]);
        b
    }

    #[test]
    fn a_recording_survives_a_restart_and_applies_as_the_stage_notes() {
        let dir = std::env::temp_dir().join(format!("laptrace-recce-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = dir.join("t.db");
        let _ = store::open(&db).unwrap();
        let mut r = Some(Recce::new("Test Stage", "", 5));
        r.as_mut().unwrap().hear("left 3 don't cut", 240.0);
        persist(&db, &r);
        // A new process: read back from the settings table.
        let mut fresh = Live { recce: None, hist: VecDeque::new() };
        let back = loaded(&mut fresh, &db).clone().unwrap();
        assert_eq!(back, r.clone().unwrap());
        // Applied: the stage's notes are the recording, and the co-driver's source sees them.
        let conn = store::open(&db).unwrap();
        pacenotes::save(&conn, "Test Stage", "", back.notes(), None).unwrap();
        let saved = store::setting(&conn, "pacenotes|Test Stage|").unwrap();
        assert!(saved.contains("left 3 don't cut"), "{saved}");
        persist(&db, &None);
        assert!(store::setting(&conn, KEY).is_none());
        std::fs::remove_dir_all(&dir).ok();
    }
}
