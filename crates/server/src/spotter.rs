//! The spotter (#85): "Car left", "Car right", "Three wide", "Clear", "Still there",
//! from every car's position.
//!
//! Geometry: the player's heading comes from its own last positions; another car
//! overlaps when it is within about a car length forward or back of the player
//! and 1–3 m to the side, in the player's frame. AC's world is left-handed (x
//! right, +z down the map), so the driver's left is (fz, −fx).
//!
//! The spotter is its own channel, not one of the engineer's rules: it runs in
//! its own loop at the cars feed's rate (~30 Hz, the engineer ticks at 10 Hz),
//! ignores the engineer's quiet-in-corners rule, its minimum gap and its queue,
//! and a newer call replaces one not yet said. Every phrase is synthesised when
//! the engineer is switched on (and when the voice changes), so a call is a
//! cache hit; the pit wall also fetches and decodes them all up front
//! (/api/spotter/phrases) and plays a call without the radio static.

use serde::Serialize;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

/// Another car overlaps within this distance forward or back (m), centre to centre.
pub const ALONG_M: f32 = 5.0;
/// Once overlapping, it stays so until this far (hysteresis, m).
const ALONG_EXIT_M: f32 = 6.0;
/// Lateral window (m): closer than LAT_MIN is the same line (nose to tail), not alongside.
const LAT_MIN_M: f32 = 1.0;
pub const LAT_MAX_M: f32 = 3.0;
const LAT_EXIT_M: f32 = 3.6;
/// Cars further apart in height are on another level (a bridge, a crossover).
const MAX_DY_M: f32 = 3.0;
/// A side must stay clear this long before "Clear" (no flicker at the edge).
const CLEAR_HOLD_MS: u64 = 250;
/// "Still there" while a car stays alongside, every this long.
pub const STILL_MS: u64 = 3_000;
/// Below this the spotter is quiet (grid, pit lane, a spin).
const MIN_SPEED_KMH: f32 = 30.0;
/// The heading is the direction of the last move at least this long (m).
const HEADING_STEP_M: f32 = 0.5;
/// A jump further than this is a teleport (back to the pits): forget the heading.
const TELEPORT_M: f32 = 60.0;

// ---------------------------------------------------------------- calls

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Call {
    CarLeft,
    CarRight,
    ThreeWide,
    ClearLeft,
    ClearRight,
    Clear,
    StillThere,
}

impl Call {
    pub const ALL: [Call; 7] = [Call::CarLeft, Call::CarRight, Call::ThreeWide, Call::ClearLeft, Call::ClearRight, Call::Clear, Call::StillThere];

    /// Caption and speech (the same: short words, said fast).
    pub fn text(self) -> &'static str {
        match self {
            Call::CarLeft => "Car left",
            Call::CarRight => "Car right",
            Call::ThreeWide => "Three wide",
            Call::ClearLeft => "Clear left",
            Call::ClearRight => "Clear right",
            Call::Clear => "Clear",
            Call::StillThere => "Still there",
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Sides {
    pub left: bool,
    pub right: bool,
}

impl Sides {
    fn any(self) -> bool {
        self.left || self.right
    }
}

/// What to say when the driver's sides change from `old` to `new`.
pub fn transition(old: Sides, new: Sides) -> Option<Call> {
    if old == new {
        return None;
    }
    Some(match (new.left, new.right) {
        (true, true) => Call::ThreeWide,
        (false, false) if old.left && old.right => Call::Clear,
        (false, false) if old.left => Call::ClearLeft,
        (false, false) => Call::ClearRight,
        (true, false) if old.left => Call::ClearRight, // was three wide
        (true, false) => Call::CarLeft,
        (false, true) if old.right => Call::ClearLeft,
        (false, true) => Call::CarRight,
    })
}

// ---------------------------------------------------------------- geometry

/// Where `other` is in the frame of a car at `me` heading `f` (unit, x/z):
/// (along: + ahead, lat: + to the driver's left).
pub fn relative(me: [f32; 3], f: [f32; 2], other: [f32; 3]) -> (f32, f32) {
    let (dx, dz) = (other[0] - me[0], other[2] - me[2]);
    let along = dx * f[0] + dz * f[1];
    // Driver's left = (fz, −fx) in AC's left-handed world.
    let lat = dx * f[1] - dz * f[0];
    (along, lat)
}

/// Which sides have a car alongside. `prev` widens the window for a side that
/// already had one (hysteresis).
pub fn sides(me: [f32; 3], f: [f32; 2], others: &[[f32; 3]], prev: Sides) -> Sides {
    let mut s = Sides::default();
    for o in others {
        if (o[1] - me[1]).abs() > MAX_DY_M {
            continue;
        }
        let (along, lat) = relative(me, f, *o);
        let held = if lat > 0.0 { prev.left } else { prev.right };
        let (len, wide) = if held { (ALONG_EXIT_M, LAT_EXIT_M) } else { (ALONG_M, LAT_MAX_M) };
        if along.abs() > len || lat.abs() < LAT_MIN_M || lat.abs() > wide {
            continue;
        }
        if lat > 0.0 {
            s.left = true;
        } else {
            s.right = true;
        }
    }
    s
}

// ---------------------------------------------------------------- state

/// One reading of every car's position.
#[derive(Clone, Debug, Default)]
pub struct Frame {
    pub now_ms: u64,
    /// The spotter should speak: on, a race, live, out of the pits.
    pub active: bool,
    pub speed_kmh: f32,
    /// The player's x/y/z (world, m).
    pub me: [f32; 3],
    /// Every other car on track (not in the pit lane).
    pub others: Vec<[f32; 3]>,
}

#[derive(Default, Debug)]
pub struct Spotter {
    anchor: Option<[f32; 2]>,
    heading: Option<[f32; 2]>,
    /// What the driver was last told.
    told: Sides,
    clear_since: [Option<u64>; 2],
    last_call_ms: u64,
}

impl Spotter {
    /// The sides as last told to the driver (the pit wall's indicator).
    pub fn sides(&self) -> Sides {
        self.told
    }

    pub fn update(&mut self, fr: &Frame) -> Option<Call> {
        self.track_heading(fr.me);
        let (true, true, Some(f)) = (fr.active, fr.speed_kmh >= MIN_SPEED_KMH, self.heading) else {
            // Quiet, and start from clear when it speaks again.
            self.told = Sides::default();
            self.clear_since = [None; 2];
            return None;
        };
        let raw = sides(fr.me, f, &fr.others, self.told);
        let mut new = self.told;
        for (k, (now_on, told)) in [(raw.left, self.told.left), (raw.right, self.told.right)].into_iter().enumerate() {
            let slot = if k == 0 { &mut new.left } else { &mut new.right };
            if now_on {
                *slot = true;
                self.clear_since[k] = None;
            } else if told {
                let since = *self.clear_since[k].get_or_insert(fr.now_ms);
                if fr.now_ms >= since + CLEAR_HOLD_MS {
                    *slot = false;
                    self.clear_since[k] = None;
                }
            }
        }
        let mut call = transition(self.told, new);
        if call.is_none() && new.any() && fr.now_ms >= self.last_call_ms + STILL_MS {
            call = Some(Call::StillThere);
        }
        if call.is_some() {
            self.last_call_ms = fr.now_ms;
        }
        self.told = new;
        call
    }

    fn track_heading(&mut self, me: [f32; 3]) {
        let p = [me[0], me[2]];
        let Some(a) = self.anchor else {
            self.anchor = Some(p);
            return;
        };
        let (dx, dz) = (p[0] - a[0], p[1] - a[1]);
        let d = (dx * dx + dz * dz).sqrt();
        if d > TELEPORT_M {
            self.anchor = Some(p);
            self.heading = None;
        } else if d >= HEADING_STEP_M {
            self.heading = Some([dx / d, dz / d]);
            self.anchor = Some(p);
        }
    }
}

// ---------------------------------------------------------------- live

/// The frame from the live state; None without a fresh cars feed.
pub(crate) fn frame(l: &crate::Live, on: bool, now_ms: u64) -> Option<Frame> {
    let fresh = |t: Option<Instant>| t.is_some_and(|t| t.elapsed() < Duration::from_secs(2));
    let (Some(g), Some(p), Some(cars)) = (l.graphics.as_ref(), l.physics.as_ref(), l.cars.as_ref().filter(|_| fresh(l.cars_rx))) else {
        return None;
    };
    let me = cars.cars.iter().find(|c| c.index as i32 == cars.player)?;
    let race = cars.session_type == 3;
    Some(Frame {
        now_ms,
        active: on && race && fresh(l.last_rx) && g.status == 2 && g.is_in_pit == 0 && !me.in_pitlane,
        speed_kmh: p.speed_kmh,
        me: [me.x, me.y, me.z],
        others: cars.cars.iter().filter(|c| c.index != me.index && !c.in_pitlane).map(|c| [c.x, c.y, c.z]).collect(),
    })
}

fn sides_tx() -> &'static tokio::sync::watch::Sender<Sides> {
    static TX: OnceLock<tokio::sync::watch::Sender<Sides>> = OnceLock::new();
    TX.get_or_init(|| tokio::sync::watch::channel(Sides::default()).0)
}

/// Bumped by every call; a call still being synthesised when a newer one comes is dropped.
static GENERATION: AtomicU64 = AtomicU64::new(0);

fn epoch_ms() -> u128 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis())
}

/// Runs the spotter at the cars feed's rate while the engineer and spotter are on.
pub fn spawn(app: crate::Shared) {
    // LAPTRACE_SPOTTER_LOG=1: one line per call, with the wall clock (latency checks).
    let log = std::env::var("LAPTRACE_SPOTTER_LOG").is_ok_and(|v| v == "1");
    tokio::spawn(async move {
        let start = Instant::now();
        let mut tick = tokio::time::interval(Duration::from_millis(30));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let mut sp = Spotter::default();
        let mut warm = String::new();
        loop {
            tick.tick().await;
            let s = app.engineer.settings();
            let on = s.enabled && s.spotter;
            let voice = format!("{}|{:.2}", s.voice, s.speed);
            if on && voice != warm {
                warm = voice;
                let a = app.clone();
                tokio::task::spawn_blocking(move || prewarm(&a));
            }
            let fr = {
                let l = app.live.lock().unwrap();
                frame(&l, on, start.elapsed().as_millis() as u64)
            };
            let call = match fr {
                Some(fr) => sp.update(&fr),
                None => sp.update(&Frame::default()),
            };
            sides_tx().send_if_modified(|v| std::mem::replace(v, sp.sides()) != sp.sides());
            let Some(c) = call else { continue };
            if log {
                eprintln!("laptrace-server: spotter {:?} \"{}\" at {}", sp.sides(), c.text(), epoch_ms());
            }
            let generation = GENERATION.fetch_add(1, Ordering::SeqCst) + 1;
            let a = app.clone();
            tokio::task::spawn_blocking(move || {
                let _ = a.engineer.phrase(c.text()); // a cache hit once warmed
                if GENERATION.load(Ordering::SeqCst) == generation {
                    let msg = a.engineer.spot_message(c.text());
                    a.engineer.say_now(msg);
                }
            });
        }
    });
}

/// Synthesises every phrase in the current voice (the sidecar also keeps them on disk).
fn prewarm(app: &crate::Shared) {
    let t0 = Instant::now();
    let failed = Call::ALL.iter().filter(|c| app.engineer.phrase(c.text()).is_err()).count();
    eprintln!("laptrace-server: spotter phrases ready in {} ms ({failed} failed)", t0.elapsed().as_millis());
}

// ---------------------------------------------------------------- HTTP

use axum::extract::ws::{Message as WsMessage, WebSocket, WebSocketUpgrade};
use axum::extract::{Path as UrlPath, State};
use axum::http::{header, StatusCode};
use axum::response::IntoResponse;
use axum::routing::get;
use axum::{Json, Router};

pub fn routes() -> Router<crate::Shared> {
    Router::new()
        .route("/ws/spotter", get(ws))
        .route("/api/spotter/phrases", get(phrases))
        .route("/api/spotter/audio/{i}", get(audio))
}

async fn ws(ws: WebSocketUpgrade) -> impl IntoResponse {
    ws.on_upgrade(push)
}

/// The overlap sides, now and on every change.
async fn push(mut socket: WebSocket) {
    let mut rx = sides_tx().subscribe();
    loop {
        let json = serde_json::to_string(&*rx.borrow_and_update()).unwrap_or_default();
        if socket.send(WsMessage::Text(json.into())).await.is_err() {
            return;
        }
        tokio::select! {
            r = rx.changed() => if r.is_err() { return },
            r = socket.recv() => if !matches!(r, Some(Ok(_))) { return },
        }
    }
}

/// The phrases and the voice they are in, so the pit wall can load them all up front.
async fn phrases(State(app): State<crate::Shared>) -> Json<serde_json::Value> {
    let s = app.engineer.settings();
    let list: Vec<_> = Call::ALL.iter().enumerate().map(|(i, c)| serde_json::json!({ "speech": c.text(), "audio": format!("/api/spotter/audio/{i}") })).collect();
    Json(serde_json::json!({ "voice": format!("{}|{:.2}", s.voice, s.speed), "phrases": list }))
}

async fn audio(State(app): State<crate::Shared>, UrlPath(i): UrlPath<usize>) -> Result<impl IntoResponse, StatusCode> {
    let c = *Call::ALL.get(i).ok_or(StatusCode::NOT_FOUND)?;
    let wav = tokio::task::spawn_blocking(move || app.engineer.phrase(c.text()))
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
    Ok(([(header::CONTENT_TYPE, "audio/wav"), (header::CACHE_CONTROL, "no-store")], wav.to_vec()))
}

// ---------------------------------------------------------------- tests

#[cfg(test)]
mod tests {
    use super::*;

    const E: [f32; 2] = [1.0, 0.0]; // heading +x

    #[test]
    fn left_is_fz_minus_fx() {
        // Heading +x (right on the map); +z is down the map, so the driver's left is −z.
        assert!(relative([0.0; 3], E, [0.0, 0.0, -2.0]).1 > 0.0);
        assert!(relative([0.0; 3], E, [0.0, 0.0, 2.0]).1 < 0.0);
        // Heading +z (down the map): left is +x.
        assert!(relative([0.0; 3], [0.0, 1.0], [2.0, 0.0, 0.0]).1 > 0.0);
        let (along, lat) = relative([10.0, 0.0, 10.0], [0.0, 1.0], [10.0, 0.0, 14.0]);
        assert_eq!((along, lat), (4.0, 0.0));
    }

    #[test]
    fn overlap_window() {
        let none = Sides::default();
        let at = |x: f32, z: f32| sides([0.0; 3], E, &[[x, 0.0, z]], none);
        assert_eq!(at(0.0, -2.0), Sides { left: true, right: false });
        assert_eq!(at(-4.5, 2.5), Sides { left: false, right: true });
        assert_eq!(at(5.5, -2.0), none, "more than a car length ahead");
        assert_eq!(at(0.0, -3.5), none, "too wide");
        assert_eq!(at(3.0, 0.3), none, "same line, nose to tail");
        assert_eq!(sides([0.0; 3], E, &[[0.0, 5.0, -2.0]], none), none, "on a bridge");
        assert_eq!(sides([0.0; 3], E, &[[0.0, 0.0, -2.0], [1.0, 0.0, 2.0]], none), Sides { left: true, right: true });
    }

    #[test]
    fn hysteresis_keeps_a_held_side() {
        let held = Sides { left: true, right: false };
        assert!(sides([0.0; 3], E, &[[5.5, 0.0, -2.0]], held).left);
        assert!(sides([0.0; 3], E, &[[0.0, 0.0, -3.3]], held).left);
        assert!(!sides([0.0; 3], E, &[[6.5, 0.0, -2.0]], held).left);
        assert!(!sides([0.0; 3], E, &[[5.5, 0.0, 2.0]], held).right, "the other side is not widened");
    }

    #[test]
    fn transitions() {
        let s = |l, r| Sides { left: l, right: r };
        assert_eq!(transition(s(false, false), s(true, false)), Some(Call::CarLeft));
        assert_eq!(transition(s(false, false), s(false, true)), Some(Call::CarRight));
        assert_eq!(transition(s(true, false), s(true, true)), Some(Call::ThreeWide));
        assert_eq!(transition(s(true, true), s(true, false)), Some(Call::ClearRight));
        assert_eq!(transition(s(true, true), s(false, true)), Some(Call::ClearLeft));
        assert_eq!(transition(s(true, true), s(false, false)), Some(Call::Clear));
        assert_eq!(transition(s(true, false), s(false, false)), Some(Call::ClearLeft));
        assert_eq!(transition(s(false, true), s(false, false)), Some(Call::ClearRight));
        assert_eq!(transition(s(true, false), s(true, false)), None);
    }

    /// Drive along +x at 50 m/s for `secs`, with `rel(t)` giving the other cars'
    /// offsets from the player; returns (t, call) pairs.
    fn drive(secs: f32, rel: impl Fn(f32) -> Vec<[f32; 2]>) -> Vec<(f32, Call)> {
        let mut sp = Spotter::default();
        let mut out = vec![];
        let mut t = 0.0;
        while t < secs {
            let x = 50.0 * t;
            let fr = Frame {
                now_ms: (t * 1000.0) as u64,
                active: true,
                speed_kmh: 180.0,
                me: [x, 0.0, 0.0],
                others: rel(t).into_iter().map(|[a, l]| [x + a, 0.0, -l]).collect(),
            };
            if let Some(c) = sp.update(&fr) {
                out.push((t, c));
            }
            t += 0.03;
        }
        out
    }

    #[test]
    fn a_car_passes_on_the_left_then_the_right() {
        // 2 m/s faster: from 16 m behind to 16 m ahead on the left, then on the right.
        let calls = drive(36.0, |t| {
            let (side, s) = if t < 18.0 { (2.2, t) } else { (-2.2, t - 18.0) };
            vec![[-16.0 + 2.0 * s, side]]
        });
        let seq: Vec<Call> = calls.iter().map(|c| c.1).collect();
        assert_eq!(seq, vec![Call::CarLeft, Call::StillThere, Call::ClearLeft, Call::CarRight, Call::StillThere, Call::ClearRight]);
        // Called as the nose reaches 5 m behind (5.5 s), cleared after 6 m ahead + the hold.
        assert!((calls[0].0 - 5.5).abs() < 0.1, "{calls:?}");
        assert!((calls[2].0 - 11.25).abs() < 0.1, "{calls:?}");
    }

    #[test]
    fn three_wide_and_out() {
        let calls = drive(20.0, |t| vec![[-16.0 + 2.0 * t, 2.2], [-18.0 + 2.0 * t, -2.2]]);
        let seq: Vec<Call> = calls.iter().map(|c| c.1).collect();
        assert_eq!(seq, vec![Call::CarLeft, Call::ThreeWide, Call::StillThere, Call::ClearLeft, Call::ClearRight]);
    }

    #[test]
    fn quiet_when_inactive_slow_or_without_heading() {
        let mut sp = Spotter::default();
        let fr = |t: u64, active, speed| Frame { now_ms: t, active, speed_kmh: speed, me: [t as f32 * 0.05, 0.0, 0.0], others: vec![[t as f32 * 0.05, 0.0, -2.0]] };
        assert_eq!(sp.update(&fr(0, true, 180.0)), None, "no heading from one position");
        assert_eq!(sp.update(&fr(100, false, 180.0)), None);
        assert_eq!(sp.update(&fr(200, true, 20.0)), None);
        assert_eq!(sp.update(&fr(300, true, 180.0)), Some(Call::CarLeft));
        // Teleport (reset to the pits): the heading is gone.
        let far = Frame { now_ms: 400, active: true, speed_kmh: 180.0, me: [900.0, 0.0, 0.0], others: vec![[900.0, 0.0, -2.0]] };
        assert_eq!(sp.update(&far), None);
        assert_eq!(sp.sides(), Sides::default());
    }

    #[test]
    fn a_brief_gap_is_not_a_clear() {
        // The car drops out of the window for 150 ms (less than the hold) and comes back.
        let calls = drive(4.0, |t| if (1.0..1.15).contains(&t) { vec![] } else { vec![[0.0, 2.0]] });
        assert_eq!(calls.iter().map(|c| c.1).collect::<Vec<_>>(), vec![Call::CarLeft, Call::StillThere]);
    }
}
