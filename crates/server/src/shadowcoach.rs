//! Coach mode speaks the RL shadow's tips (#246).
//!
//! Shadow mode (#241, `rlshadow`) compares, per corner, what the RL policy
//! would have done with what you did on the same pass. This turns the latest
//! shadow run for the car/track into spoken tips, the same way the RL ghost's
//! tips are spoken (#208, `rlcoach`):
//!
//! - **Tips**: a corner gets one when, over at least `MIN_LAPS` laps of the run
//!   (the run's median, `rlshadow::combine`), the policy brakes at least
//!   `rlcoach::BRAKE_M` later or earlier than you, or is at full throttle at
//!   least `rlcoach::THROTTLE_M` sooner. Those are the two things a shadow
//!   measures in metres and the next pass can be checked on; braking harder is
//!   added to the brake tip ("brake 20 m later and harder"). Steering more or
//!   less is left out: it is a line, not a point you can aim for. Corners are
//!   ranked by how far past those thresholds they are, and a tip says the one
//!   or two differences of its corner ("Turn nine, brake seventy metres later
//!   and full throttle twenty metres sooner.").
//! - **Live**: `rlcoach::Live` does the rest: one tip at a time, said before
//!   the corner with the corner coach's timing (#176, `cornercoach::trigger_m`),
//!   checked on the next pass (applied when the brake point or full throttle
//!   moved half way to the policy's), next tip when applied or after
//!   `rlcoach::TRIES` passes. The pass time is said against the PB lap's pass.
//! - **Which run**: the newest log in `mlshadow/` with the car/track's header,
//!   reloaded whenever a lap is stored (a `shadow live` run grows by a lap):
//!   the corners done stay done. A run whose commands fail the sanity check
//!   (other than a few missing numbers) is not used.
//! - **Not at once with the ghost**: while the RL ghost's coach works on a
//!   corner, the shadow does not call the same one; while the corner coach
//!   trains a section the driver picked, it is quiet (as the ghost's tips are).
//! - **Setting** `shadowcoach_live` (default on), from the RL shadow page.

use crate::cornercoach::{self, Out, Pass, Section, Tick};
use crate::corners::TrackCorner;
use crate::engineer::words;
use crate::rlcoach::{self, Corner, Item, Measure, Tip, BRAKE_M, THROTTLE_M};
use crate::rlshadow::{self, CornerDiff, BRAKE_P};
use crate::{recorder, store, Shared};
use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::get;
use axum::{Json, Router};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::io::BufRead;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, RwLock};

/// A corner's median needs this many laps of the run before it is a tip.
pub const MIN_LAPS: u32 = 2;
/// A section without braking: the call ends this far before the apex, metres (as rlcoach).
const NO_BRAKE_M: f32 = 80.0;
const SETTING: &str = "shadowcoach_live";
/// The call's caption starts with this (the ghost's tips say "RL: ").
const PREFIX: &str = "RL shadow: ";

// ---------------------------------------------------------------- tips

fn round5(m: f32) -> u32 {
    ((m.abs() / 5.0).round() * 5.0).max(5.0) as u32
}

/// What a corner's shadow says, brake first (driving order): the first item is
/// what the next pass is checked on.
pub fn items(d: &CornerDiff) -> Vec<Item> {
    let mut out = Vec::new();
    if let (Some(y), Some(r)) = (d.you_brake_m, d.rl_brake_m) {
        let later = r - y;
        if later.abs() >= BRAKE_M {
            let m = round5(later);
            let way = if later > 0.0 { "later" } else { "earlier" };
            let harder = d.rl_brake_max - d.you_brake_max >= BRAKE_P;
            let and = if harder { " and harder" } else { "" };
            out.push(Item {
                measure: Measure::Brake,
                score: later.abs() / BRAKE_M + if harder { 0.5 } else { 0.0 },
                text: format!("brake {m} m {way}{and}"),
                speech: format!("brake {} metres {way}{and}", words(m)),
                base: y,
                target: r,
            });
        }
    }
    if let (Some(y), Some(r)) = (d.you_full_m, d.rl_full_m) {
        if y - r >= THROTTLE_M {
            let m = round5(y - r);
            out.push(Item {
                measure: Measure::Throttle,
                score: (y - r) / THROTTLE_M,
                text: format!("full throttle {m} m sooner"),
                speech: format!("full throttle {} metres sooner", words(m)),
                base: y,
                target: r,
            });
        }
    }
    out
}

/// Tips from a shadow run's corners (`rlshadow::Report::corners`), ranked, with
/// the PB lap's pass through each corner for the time said after the check.
pub fn tips(diffs: &[CornerDiff], list: &[TrackCorner], len_m: f32, pb_ms: i32, pb: &[Vec<f32>]) -> Vec<Corner> {
    let mut out: Vec<(f32, Corner)> = Vec::new();
    for d in diffs.iter().filter(|d| d.laps >= MIN_LAPS) {
        let its = items(d);
        if its.is_empty() {
            continue;
        }
        let Some(c) = list.iter().find(|c| c.n == d.n) else { continue };
        let Some(sec) = Section::new(list, len_m, c.n, c.n) else { continue };
        let Some(pt) = Pass::of_lap(&sec, pb, pb_ms).and_then(|p| p.time_ms(sec.span)) else { continue };
        let score: f32 = its.iter().map(|i| i.score).sum();
        let (text, speech) = rlcoach::sentence(c.n, &its);
        let apex_r = sec.rel(c.apex);
        let target_r = [d.you_brake_m, d.rl_brake_m].into_iter().flatten().reduce(f32::min).unwrap_or(apex_r - NO_BRAKE_M).max(0.0);
        let tip = Tip {
            n: c.n,
            dir: c.dir,
            apex_m: d.apex_m,
            from_m: d.from_m,
            to_m: d.to_m,
            gain_s: 0.0,
            best_lap_id: None,
            best_gain_s: None,
            items: its,
            text,
            speech,
        };
        out.push((score, Corner { tip, sec, ghost_read: Default::default(), pb_ms: pt, target_r }));
    }
    out.sort_by(|a, b| b.0.total_cmp(&a.0));
    out.into_iter().map(|x| x.1).collect()
}

/// A run's commands are fit to coach from: sane, or only a few frames without a number.
pub fn usable(s: &rlshadow::Sanity) -> bool {
    s.frames > 0 && s.problems.iter().all(|p| p.contains("without a number")) && s.missing * 20 <= s.frames
}

// ---------------------------------------------------------------- the plan

#[derive(Clone, Debug, Default, Serialize)]
pub struct PlanView {
    pub combo: String,
    /// The run's id (its log's name), and its laps.
    pub run: Option<String>,
    pub laps: usize,
    pub tips: Vec<TipView>,
    /// Why there are no tips.
    pub note: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct TipView {
    pub n: u32,
    pub text: String,
}

struct Plan {
    key: String,
    /// Changes whenever the tips do.
    ver: u64,
    corners: Vec<Corner>,
    view: PlanView,
    /// The log read, its size and the PB lap, to skip reading it again unchanged.
    file: Option<(PathBuf, u64, Option<i64>)>,
}

fn plan() -> &'static RwLock<Option<Arc<Plan>>> {
    static P: OnceLock<RwLock<Option<Arc<Plan>>>> = OnceLock::new();
    P.get_or_init(RwLock::default)
}

static ENABLED: AtomicBool = AtomicBool::new(true);

/// The newest shadow log of a car/track.
pub fn latest_log(dir: &Path, ctx: &store::Context) -> Option<PathBuf> {
    rlshadow::files(dir).into_iter().rev().find(|p| {
        let Ok(f) = std::fs::File::open(p) else { return false };
        let mut line = String::new();
        if std::io::BufReader::new(f).read_line(&mut line).is_err() {
            return false;
        }
        let Ok(h) = serde_json::from_str::<serde_json::Value>(&line) else { return false };
        let game = rlshadow::hs(&h, "game");
        let game = if game.is_empty() { "ac".to_string() } else { game };
        game == ctx.game && rlshadow::hs(&h, "track") == ctx.track && rlshadow::hs(&h, "layout") == ctx.layout && rlshadow::hs(&h, "car") == ctx.car
    })
}

fn version(run: &str, corners: &[Corner]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    run.hash(&mut h);
    for c in corners {
        c.tip.text.hash(&mut h);
    }
    h.finish()
}

/// The lap writer, with the reference lap (on a new car/track and after every
/// stored lap): the tips from the newest shadow run of the car/track.
pub fn load_live(conn: &Connection, ctx: &store::Context, db: &Path) {
    ENABLED.store(store::setting(conn, SETTING).as_deref() != Some("false"), Ordering::Relaxed);
    let key = cornercoach::track_key(&ctx.game, &ctx.track, &ctx.layout);
    let path = latest_log(&rlshadow::dir(db), ctx);
    let pb = store::best_lap(conn, ctx).ok().flatten();
    let file = path.as_ref().and_then(|p| Some((p.clone(), std::fs::metadata(p).ok()?.len(), pb.as_ref().map(|b| b.0))));
    let old = plan().read().unwrap().clone();
    if file.is_some() && old.as_ref().is_some_and(|o| o.file == file && o.view.combo == ctx.combo()) {
        return; // the same log, unchanged
    }
    let mut view = PlanView { combo: ctx.combo(), ..Default::default() };
    let mut corners = Vec::new();
    match path.as_ref().and_then(|p| Some((p.file_stem()?.to_str()?.to_string(), rlshadow::read_log(p)?))) {
        None => view.note = Some("No shadow run for this car and track.".into()),
        Some((id, log)) => {
            view.run = Some(id.clone());
            view.laps = log.marks.len();
            let san = rlshadow::sanity(&log);
            let (len, list, src) = rlshadow::track(conn, &log);
            if !usable(&san) {
                view.note = Some(format!("The run's commands are not sane: {}.", san.problems.join(", ")));
            } else if pb.is_none() {
                view.note = Some("No valid lap of yours yet to check a tip against.".into());
            } else if let Some((_, pb_ms, blob)) = pb {
                let rep = rlshadow::report(&id, &log, &list, len, &src);
                corners = tips(&rep.corners, &list, len, pb_ms, &recorder::decode_columns(&blob));
                if corners.is_empty() {
                    view.note = Some(format!("Nothing to say yet: a corner needs {MIN_LAPS} laps of the run and a difference worth a tip."));
                }
            }
        }
    }
    view.tips = corners.iter().map(|c| TipView { n: c.tip.n, text: c.tip.text.clone() }).collect();
    let ver = version(view.run.as_deref().unwrap_or(""), &corners);
    if old.as_ref().is_none_or(|o| o.ver != ver || o.key != key) {
        eprintln!("shadowcoach: {} tips for {} from run {:?}", corners.len(), ctx.combo(), view.run);
    }
    *plan().write().unwrap() = Some(Arc::new(Plan { key, ver, corners, view, file }));
}

// ---------------------------------------------------------------- live

/// The live coach: one per engineer (in `practice::Practice`).
#[derive(Default)]
pub struct Live {
    inner: rlcoach::Live,
    ver: Option<u64>,
    key: String,
}

impl Live {
    /// A call is coming up: other non-urgent messages wait.
    pub fn holding(&self) -> bool {
        self.inner.holding()
    }

    #[cfg(test)]
    pub fn current(&self) -> Option<&Tip> {
        self.inner.current()
    }

    /// Take new tips: the same track keeps its progress (`rlcoach::Live::update`).
    pub fn take(&mut self, key: &str, ver: u64, corners: Vec<Corner>) {
        if self.ver == Some(ver) && self.key == key {
            return;
        }
        if self.key == key {
            self.inner.update(corners);
        } else {
            self.inner.set(corners);
        }
        self.ver = Some(ver);
        self.key = key.to_string();
    }

    fn follow(&mut self) {
        let Some(p) = plan().read().unwrap().clone() else { return };
        self.take(&p.key, p.ver, p.corners.clone());
    }

    /// One engineer tick. `on`: coach mode, on track, no yellow. `ghost`: the
    /// corner the RL ghost's coach works on (`rlcoach::Live::current`).
    pub fn feed(&mut self, on: bool, t: &Tick, ghost: Option<u32>) -> Vec<Out> {
        let on = on && ENABLED.load(Ordering::Relaxed);
        if on {
            self.follow();
        }
        let training = !self.key.is_empty() && cornercoach::training(&self.key).is_some_and(|t| t.source != "focus");
        let out = self.step(on && !training, t, ghost);
        for o in &out {
            log(o, t);
        }
        out
    }

    pub fn step(&mut self, on: bool, t: &Tick, ghost: Option<u32>) -> Vec<Out> {
        let clash = ghost.is_some() && ghost == self.inner.current().map(|x| x.n);
        let mut out = self.inner.step(on && !clash, t);
        for o in &mut out {
            if let Out::Call { say, .. } = o {
                say.text = format!("{PREFIX}{}", say.text.trim_start_matches("RL: "));
            }
        }
        out
    }
}

// ---------------------------------------------------------------- what was said

#[derive(Clone, Debug, Serialize)]
pub struct Logged {
    pub at_ms: i64,
    /// "call" or "result".
    pub kind: &'static str,
    pub text: String,
}

fn said_log() -> &'static Mutex<VecDeque<Logged>> {
    static L: OnceLock<Mutex<VecDeque<Logged>>> = OnceLock::new();
    L.get_or_init(Mutex::default)
}

fn log(o: &Out, t: &Tick) {
    let at_ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64);
    let (kind, s) = match o {
        Out::Call { say, .. } => ("call", say),
        Out::After(say) => ("result", say),
    };
    eprintln!("shadowcoach: {kind} \"{}\" at lap {:.3}, {:.0} km/h", s.text, t.pos, t.speed_kmh);
    let mut l = said_log().lock().unwrap();
    l.push_front(Logged { at_ms, kind, text: s.text.clone() });
    l.truncate(20);
}

// ---------------------------------------------------------------- HTTP

pub fn routes() -> Router<Shared> {
    Router::new().route("/api/shadowcoach", get(get_http).put(put_http))
}

#[derive(Serialize)]
struct View {
    /// Coach mode speaks the shadow's tips.
    on: bool,
    /// The car/track being driven, once a lap has been stored or loaded.
    plan: Option<PlanView>,
    said: Vec<Logged>,
}

async fn get_http(State(app): State<Shared>) -> Result<Json<View>, StatusCode> {
    tokio::task::spawn_blocking(move || {
        let conn = store::open(&app.db_path).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        Ok(Json(View {
            on: store::setting(&conn, SETTING).as_deref() != Some("false"),
            plan: plan().read().unwrap().as_ref().map(|p| p.view.clone()),
            said: said_log().lock().unwrap().iter().cloned().collect(),
        }))
    })
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
}

#[derive(Deserialize)]
struct Put {
    on: bool,
}

async fn put_http(State(app): State<Shared>, Json(b): Json<Put>) -> Result<Json<serde_json::Value>, StatusCode> {
    tokio::task::spawn_blocking(move || {
        let conn = store::open(&app.db_path).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        store::set_setting(&conn, SETTING, if b.on { "true" } else { "false" }).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        ENABLED.store(b.on, Ordering::Relaxed);
        Ok(Json(serde_json::json!({ "on": b.on })))
    })
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
}

// ---------------------------------------------------------------- tests

#[cfg(test)]
mod tests {
    use super::*;
    use crate::practice::Say;
    use crate::rlshadow::{Fr, Log, Mark};

    const LEN: f32 = 2000.0;

    fn corner(n: u32, apex_m: f32, dir: &'static str) -> TrackCorner {
        TrackCorner { n, apex: apex_m / LEN, start: (apex_m - 40.0) / LEN, end: (apex_m + 40.0) / LEN, dir, min_radius: 40.0 }
    }

    fn list() -> Vec<TrackCorner> {
        vec![corner(1, 400.0, "R"), corner(2, 1000.0, "L"), corner(3, 1600.0, "R")]
    }

    /// How a driver takes a corner: brake point before the apex, full throttle after it, brake pressure.
    #[derive(Clone, Copy)]
    struct Drive {
        brake_m: f32,
        full_m: f32,
        brake: f32,
    }

    const ME: Drive = Drive { brake_m: 120.0, full_m: 10.0, brake: 0.7 };

    /// Speed and inputs (steer, gas, brake) at metre `m` of a lap driven as `d` per corner.
    fn at(m: f32, d: &impl Fn(u32) -> Drive) -> (f32, [f32; 3]) {
        let c = list().into_iter().min_by(|a, b| (a.apex * LEN - m).abs().total_cmp(&(b.apex * LEN - m).abs())).unwrap();
        let dr = d(c.n);
        let apex = c.apex * LEN;
        let bp = apex - dr.brake_m;
        let v = if m < bp {
            250.0
        } else if m < apex - 20.0 {
            250.0 + (90.0 - 250.0) * (m - bp) / (apex - 20.0 - bp)
        } else if m < apex + 10.0 {
            90.0
        } else {
            (90.0 + (m - apex - 10.0) * 0.8).min(250.0)
        };
        let brake = if m >= bp && m < apex - 30.0 { dr.brake } else { 0.0 };
        let gas = if m < bp || m >= apex + dr.full_m { 1.0 } else { 0.3 * f32::from(m >= apex) };
        let steer = if (apex - 50.0..apex + 40.0).contains(&m) { 0.4 } else { 0.0 };
        (v, [steer, gas, brake])
    }

    /// One lap every 2 m: (m, t_ms, speed, inputs).
    fn samples(d: impl Fn(u32) -> Drive) -> Vec<(f32, f32, f32, [f32; 3])> {
        let mut out = Vec::new();
        let (mut m, mut t) = (0.0f32, 0.0f32);
        while m < LEN {
            let (v, i) = at(m, &d);
            out.push((m, t, v, i));
            t += 2.0 / (v / 3.6) * 1000.0;
            m += 2.0;
        }
        out
    }

    /// A stored lap's columns (recorder::FIELDS).
    fn lap_cols(d: impl Fn(u32) -> Drive) -> (i32, Vec<Vec<f32>>) {
        let s = samples(d);
        let mut cols = vec![Vec::new(); recorder::FIELDS.len()];
        for (m, t, v, i) in &s {
            let row = [*t, m / LEN, *v, i[1], i[2], i[0], 3.0, 5000.0, *m, 0.0, 0.0, 0.0];
            for (k, x) in row.iter().enumerate() {
                cols[k].push(*x);
            }
        }
        (s.last().unwrap().1 as i32, cols)
    }

    /// A shadow run: you drive `ME`, the policy's inputs are `rl` on the same pass.
    fn run(laps: i64, rl: impl Fn(u32) -> Drive) -> Log {
        let mut log = Log::default();
        let mut t0 = 0.0f64;
        for lap in 0..laps {
            let you = samples(|_| ME);
            for (m, t, v, y) in &you {
                let (_, r) = at(*m, &rl);
                log.frames.push(Fr { t: t0 + *t as f64 / 1000.0, lap, pos: m / LEN, v: *v, x: *m, z: 0.0, you: *y, rl: r, bad: false });
            }
            let ms = you.last().unwrap().1 as i64;
            log.marks.push(Mark { lap, lap_id: Some(100 + lap), w: None, lap_ms: Some(ms) });
            t0 += ms as f64 / 1000.0 + 1.0;
        }
        log
    }

    fn plan_for(laps: i64, rl: impl Fn(u32) -> Drive) -> Vec<Corner> {
        let rep = rlshadow::report("r", &run(laps, rl), &list(), LEN, "test");
        let (pms, pb) = lap_cols(|_| ME);
        tips(&rep.corners, &list(), LEN, pms, &pb)
    }

    /// T3: the policy brakes 70 m later; T1: 20 m later and on the throttle 30 m sooner; T2: same as you.
    fn rl(n: u32) -> Drive {
        match n {
            1 => Drive { brake_m: 100.0, full_m: -20.0, ..ME },
            3 => Drive { brake_m: 50.0, ..ME },
            _ => ME,
        }
    }

    #[test]
    fn tips_ranked_by_how_much_the_policy_differs() {
        let c = plan_for(3, rl);
        let texts: Vec<&str> = c.iter().map(|c| c.tip.text.as_str()).collect();
        assert_eq!(texts, ["T3: brake 70 m later", "T1: brake 20 m later, full throttle 30 m sooner"], "{texts:?}");
        assert_eq!(c[0].tip.speech, "Turn three, brake seventy metres later.");
        assert_eq!(c[1].tip.speech, "Turn one, brake twenty metres later and full throttle thirty metres sooner.");
        assert_eq!(c[0].tip.items[0].measure, Measure::Brake);
        // The call must end before the earlier of the two brake points (yours).
        let you_r = c[0].tip.items[0].base;
        assert!((c[0].target_r - you_r).abs() < 0.01 && c[0].target_r < c[0].tip.items[0].target);
        assert!(c[0].pb_ms > 0.0);
    }

    #[test]
    fn harder_braking_joins_the_brake_tip() {
        let c = plan_for(2, |n| if n == 2 { Drive { brake_m: 95.0, brake: 1.0, ..ME } } else { ME });
        assert_eq!(c.len(), 1);
        assert_eq!(c[0].tip.text, "T2: brake 25 m later and harder");
    }

    #[test]
    fn one_lap_is_not_enough() {
        assert!(plan_for(1, rl).is_empty());
    }

    #[test]
    fn small_differences_say_nothing() {
        assert!(plan_for(3, |_| Drive { brake_m: 115.0, full_m: 5.0, ..ME }).is_empty());
    }

    #[test]
    fn a_run_with_bad_commands_is_not_used() {
        let mut log = run(2, rl);
        assert!(usable(&rlshadow::sanity(&log)));
        log.missing = 3;
        assert!(usable(&rlshadow::sanity(&log)), "a few missing numbers are fine");
        for f in log.frames.iter_mut() {
            f.rl[0] = -f.you[0] - 0.3; // steering the other way
        }
        assert!(!usable(&rlshadow::sanity(&log)));
    }

    // ------------------------------------------------------------ live

    fn live(corners: Vec<Corner>) -> Live {
        let mut l = Live::default();
        l.take("ac|t|", 1, corners);
        l
    }

    /// Feed a whole lap driven as `d` from clock `t0`; what was said, where, and the clock after.
    fn drive(l: &mut Live, d: impl Fn(u32) -> Drive, t0: u64, ghost: Option<u32>) -> (Vec<(f32, f32, Out)>, u64) {
        let mut out = Vec::new();
        let mut now = t0;
        for (m, t, v, i) in samples(d) {
            now = t0 + t as u64;
            let tick = Tick { now_ms: now, pos: m / LEN, speed_kmh: v, gas: i[1], brake: i[2], steer: i[0], x: m, z: 0.0, voice_speed: 1.0 };
            for o in l.step(true, &tick, ghost) {
                out.push((m, v, o));
            }
        }
        (out, now + 20)
    }

    fn calls(out: &[(f32, f32, Out)]) -> Vec<(f32, f32, Say, f32)> {
        out.iter().filter_map(|(m, v, o)| if let Out::Call { say, before_m, .. } = o { Some((*m, *v, say.clone(), *before_m)) } else { None }).collect()
    }

    #[test]
    fn the_top_tip_is_said_before_its_brake_point() {
        let mut l = live(plan_for(3, rl));
        let (out, _) = drive(&mut l, |_| ME, 0, None);
        let c = calls(&out);
        assert_eq!(c.len(), 1, "one call a lap: {out:?}");
        let (m, kmh, say, before_m) = &c[0];
        assert_eq!(say.kind, rlcoach::KIND, "timed like the corner coach's call");
        assert_eq!(say.text, "RL shadow: T3: brake 70 m later");
        assert_eq!(say.speech, "Turn three, brake seventy metres later.");
        // You brake 120 m before the 1600 m apex: said with time to finish before 1480 m.
        let secs = cornercoach::speech_s(&say.speech, 1.0);
        assert!(*before_m >= cornercoach::last_moment_m(*kmh, secs) && *before_m <= cornercoach::trigger_m(*kmh, secs), "{before_m} m before at {kmh} km/h");
        assert!((m - (1480.0 - before_m)).abs() < 3.0, "said at {m} m");
    }

    const LATER: fn(u32) -> Drive = |n| if n == 3 { Drive { brake_m: 70.0, ..ME } } else { ME };

    /// Speeches of calls and results over laps driven in turn, `before` called before each lap.
    fn laps(l: &mut Live, ds: &[fn(u32) -> Drive], mut before: impl FnMut(&mut Live, usize)) -> Vec<String> {
        let mut t = 0;
        let mut said = Vec::new();
        for (k, d) in ds.iter().enumerate() {
            before(l, k);
            let (out, t2) = drive(l, d, t, None);
            t = t2;
            for (_, _, o) in out {
                said.push(match o {
                    Out::Call { say, .. } => format!("call: {}", say.speech),
                    Out::After(s) => s.speech,
                });
            }
        }
        said
    }

    #[test]
    fn checked_on_the_next_pass_then_the_next_tip() {
        let mut l = live(plan_for(3, rl));
        // Turn 3's zone ends at the line: each pass is judged as the next lap starts.
        let said = laps(&mut l, &[|_| ME, LATER, |_| ME, |_| ME], |_, _| {});
        assert_eq!(said[0], "call: Turn three, brake seventy metres later.", "{said:?}");
        assert_eq!(said[1], "Turn three, not yet. Same time.", "{said:?}");
        assert_eq!(said[2], "call: Turn three, brake seventy metres later.", "{said:?}");
        assert!(said[3].starts_with("Turn three, that's it."), "{said:?}");
        assert_eq!(said[4], "call: Turn one, brake twenty metres later and full throttle thirty metres sooner.", "{said:?}");
    }

    #[test]
    fn a_longer_run_keeps_the_progress() {
        let mut l = live(plan_for(3, rl));
        // The run grows a lap before every lap: new versions of the same tips.
        let said = laps(&mut l, &[LATER, LATER, LATER, |_| ME, |_| ME, |_| ME, |_| ME], |l, k| l.take("ac|t|", 10 + k as u64, plan_for(3 + k as i64, rl)));
        let applied = said.iter().position(|s| s.starts_with("Turn three, that's it.")).expect("turn 3 applied");
        assert!(!said[applied + 1..].iter().any(|s| s.contains("Turn three")), "turn 3 stays done: {said:?}");
        // Turn 1 keeps its tries across the new versions: given up after TRIES passes.
        let t1: Vec<&String> = said.iter().filter(|s| s.starts_with("Turn one")).collect();
        assert_eq!(t1, ["Turn one, not yet. Same time.", "Turn one, not yet. Same time.", "Turn one, let's leave that one for now."], "{said:?}");
        assert!(l.current().is_none());
        // Another track starts over.
        l.take("ac|other|", 99, plan_for(3, rl));
        assert_eq!(l.current().map(|t| t.n), Some(3));
    }

    #[test]
    fn not_the_corner_the_ghost_coach_works_on() {
        let mut l = live(plan_for(3, rl));
        let (out, _) = drive(&mut l, |_| ME, 0, Some(3));
        assert!(out.is_empty(), "{out:?}");
        let (out, _) = drive(&mut l, |_| ME, 100_000, Some(1));
        assert_eq!(calls(&out).len(), 1);
    }

    #[test]
    fn nothing_when_off() {
        let mut l = live(plan_for(3, rl));
        for (m, t, v, i) in samples(|_| ME) {
            let tick = Tick { now_ms: t as u64, pos: m / LEN, speed_kmh: v, gas: i[1], brake: i[2], steer: i[0], x: m, z: 0.0, voice_speed: 1.0 };
            assert!(l.step(false, &tick, None).is_empty());
            assert!(!l.holding());
        }
    }

    #[test]
    fn the_newest_run_of_the_combo() {
        let dir = std::env::temp_dir().join(format!("shadowcoach-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let head = |car: &str| format!("{{\"kind\":\"header\",\"game\":\"ac\",\"track\":\"t\",\"layout\":\"\",\"car\":\"{car}\"}}\n");
        std::fs::write(dir.join("20261201-100000-live.jsonl"), head("c")).unwrap();
        std::fs::write(dir.join("20261202-100000-live.jsonl"), head("c")).unwrap();
        std::fs::write(dir.join("20261203-100000-live.jsonl"), head("other")).unwrap();
        let ctx = store::Context { game: "ac".into(), track: "t".into(), layout: String::new(), car: "c".into(), driver: String::new(), track_length_m: 0.0 };
        let p = latest_log(&dir, &ctx).unwrap();
        assert!(p.ends_with("20261202-100000-live.jsonl"), "{p:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
