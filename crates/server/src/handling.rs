//! Understeer / oversteer per corner phase (#68).
//!
//! The car's yaw rate (physics `localAngularVel[1]` @300, rad/s; the vector
//! starts @296 in AC's SPageFilePhysics, after roadTemp @292, and ACC/EVO share
//! the struct) is compared with the yaw rate the steering asks for. A bicycle
//! model gives that as `v * steer_angle / wheelbase`; the games publish neither
//! the wheelbase nor the steering ratio (and AC's `steerAngle` scale is not
//! documented), so the factor is learnt from each lap's own steady frames
//! (off the brake, steering held, well under the lap's peak lateral g).
//!
//! The factor is not one number: a real car's yaw per unit of steering falls
//! with speed (its understeer gradient, `K`), so the steady-state bicycle model
//! is `expected = gain * v * steer / (1 + k * v²)`, with `gain` and `k` fitted
//! from the steady frames by speed (`1/g = 1/gain + (k/gain)·v²`). The first
//! version learnt a single gain from light, mostly fast frames; on a GT3 car
//! that read every slow corner as ~140 % (loose) and fast ones as ~60 % (#68).
//! Readings stored by that version (`model` < `MODEL`) are not shown. The gain
//! also absorbs the sign convention of the yaw axis, which is unverified live.
//!
//! Per corner (apexes from the lap's speed trace, numbered by the track's
//! shared corner list, crate::corners)
//! the steered part around the apex is split into entry, mid and exit, and each
//! gets `ratio = actual / expected`: under 1 the car turns less than the wheel
//! asks (understeer, pushing), over 1 it turns more (oversteer, loose).
//!
//! The 12-float sample blob has no yaw rate, so each lap's result is stored as
//! JSON in its own nullable `balance` column of the laps table (not in
//! `events`, whose entries are per-wheel moments with a position on the map;
//! these are per-corner spans). The engineer calls a phase that pushes or goes
//! loose two laps running; the setup page turns the pattern into hints.

use crate::engineer::Chattiness;
use crate::practice::Say;
use crate::Shared;
use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::Json;
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// What the detector keeps from one frame, alongside the lap's samples.
#[derive(Clone, Copy, Debug, Default)]
pub struct Point {
    pub pos: f32,
    pub speed_kmh: f32,
    pub steer: f32,
    pub brake: f32,
    /// rad/s about the car's vertical axis (sign as the game sends it).
    pub yaw: f32,
    /// Lateral acceleration in g (physics accG[0]).
    pub lat_g: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Phase {
    Entry,
    Mid,
    Exit,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Balance {
    /// Turning less than the steering asks: pushing.
    Under,
    Neutral,
    /// Turning more than the steering asks: loose.
    Over,
}

/// One phase of one corner.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PhaseBalance {
    /// 1-based, in lap order.
    pub corner: u32,
    pub phase: Phase,
    /// Lap positions (0..1) the phase spans.
    pub from: f32,
    pub to: f32,
    /// Actual / expected yaw rate.
    pub ratio: f32,
    pub balance: Balance,
}

/// A lap's handling balance, stored in the laps table's `balance` column.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LapBalance {
    /// The learnt model: expected yaw rate = gain * v * steer / (1 + k * v²), v in m/s.
    pub gain: f32,
    #[serde(default)]
    pub k: f32,
    /// Version of the measurement; readings before `MODEL` were mis-scaled.
    #[serde(default)]
    pub model: u32,
    pub phases: Vec<PhaseBalance>,
}

/// The current measurement (2: speed-dependent yaw gain).
pub const MODEL: u32 = 2;

/// Below this ratio a phase is understeer, above `OVER` oversteer.
pub const UNDER: f32 = 0.85;
pub const OVER: f32 = 1.15;
/// Frames the model is learnt from: moving, off the brake, steering held
/// steady, and under `LINEAR_SHARE` of the lap's peak lateral g (at least
/// `NEUTRAL_G`), where a car answers its steering linearly.
const LEARN_MIN_KMH: f32 = 30.0;
const NEUTRAL_G: f32 = 0.8;
const LINEAR_SHARE: f32 = 0.6;
/// Speed bands of the fit, km/h, and the fewest frames a band needs.
const BAND_KMH: f32 = 20.0;
const BAND_MIN: usize = 8;
const MIN_STEER: f32 = 0.005;
const MIN_YAW: f32 = 0.02;
const STEADY: f32 = 0.02;
const LEARN_FRAMES: usize = 40;
/// Share of learning frames that must agree on the sign of the gain.
const SIGN_SHARE: f32 = 0.8;
/// Expected yaw rate (rad/s) above which the car is turning: the corner's extent.
const TURNING: f32 = 0.08;
/// Furthest a corner reaches from its apex (lap share).
const REACH: f32 = 0.04;
/// Fewest frames for a phase to be judged.
const PHASE_FRAMES: usize = 4;

fn classify(ratio: f32) -> Balance {
    if ratio < UNDER {
        Balance::Under
    } else if ratio > OVER {
        Balance::Over
    } else {
        Balance::Neutral
    }
}

/// The steering-to-yaw model `(gain, k)` from steady frames (see the module
/// doc); None when the game sends no yaw rate or the frames disagree on its sign.
pub fn learn_model(p: &[Point]) -> Option<(f32, f32)> {
    let mut lat: Vec<f32> = p.iter().filter(|x| x.speed_kmh >= LEARN_MIN_KMH).map(|x| x.lat_g.abs()).collect();
    if lat.is_empty() {
        return None;
    }
    lat.sort_by(|a, b| a.total_cmp(b));
    let max_g = (lat[(lat.len() - 1) * 95 / 100] * LINEAR_SHARE).max(NEUTRAL_G);
    let mut est: Vec<(f32, f32)> = p
        .windows(2)
        .filter_map(|w| {
            let (a, b) = (&w[0], &w[1]);
            let ok = b.speed_kmh >= LEARN_MIN_KMH
                && b.brake <= 0.05
                && b.lat_g.abs() <= max_g
                && b.steer.abs() >= MIN_STEER
                && b.yaw.abs() >= MIN_YAW
                && (b.steer - a.steer).abs() <= STEADY;
            let v = b.speed_kmh / 3.6;
            let g = b.yaw / (v * b.steer);
            (ok && g.is_finite()).then_some((v, g))
        })
        .collect();
    if est.len() < LEARN_FRAMES {
        return None;
    }
    let positive = est.iter().filter(|e| e.1 > 0.0).count();
    let n = est.len();
    let sign = if positive as f32 >= SIGN_SHARE * n as f32 {
        1.0
    } else if (n - positive) as f32 >= SIGN_SHARE * n as f32 {
        -1.0
    } else {
        return None;
    };
    est.retain(|e| e.1 * sign > 0.0);
    let median = |v: &mut Vec<f32>| {
        v.sort_by(|a, b| a.total_cmp(b));
        v[v.len() / 2]
    };
    let flat = 1.0 / median(&mut est.iter().map(|e| e.1.abs()).collect());
    // Per speed band: the median speed² and the median 1/|g|; then 1/g = a + b·v².
    let mut bands: Vec<(f32, f32, f32)> = Vec::new();
    let top = est.iter().map(|e| e.0).fold(0.0f32, f32::max);
    let mut lo = LEARN_MIN_KMH / 3.6;
    while lo <= top {
        let hi = lo + BAND_KMH / 3.6;
        let inb: Vec<&(f32, f32)> = est.iter().filter(|e| e.0 >= lo && e.0 < hi).collect();
        if inb.len() >= BAND_MIN {
            let v = median(&mut inb.iter().map(|e| e.0).collect());
            let y = median(&mut inb.iter().map(|e| 1.0 / e.1.abs()).collect());
            bands.push((v * v, y, inb.len() as f32));
        }
        lo = hi;
    }
    let (a, b) = if bands.len() >= 2 {
        let w: f32 = bands.iter().map(|b| b.2).sum();
        let mx = bands.iter().map(|b| b.0 * b.2).sum::<f32>() / w;
        let my = bands.iter().map(|b| b.1 * b.2).sum::<f32>() / w;
        let sxx: f32 = bands.iter().map(|b| (b.0 - mx).powi(2) * b.2).sum();
        let sxy: f32 = bands.iter().map(|b| (b.0 - mx) * (b.1 - my) * b.2).sum();
        let slope = if sxx > 0.0 { sxy / sxx } else { 0.0 };
        let a = my - slope * mx;
        // An oversteering gradient, or a fit through zero, is noise: one gain.
        if slope > 0.0 && a > 0.0 { (a, slope) } else { (flat, 0.0) }
    } else {
        (flat, 0.0)
    };
    Some((sign / a, b / a))
}

/// The yaw rate (rad/s) the steering asks for at `speed_kmh`.
pub fn expected_yaw(gain: f32, k: f32, speed_kmh: f32, steer: f32) -> f32 {
    let v = speed_kmh / 3.6;
    gain * v * steer / (1.0 + k * v * v)
}

/// Analyse one lap's frames; None when nothing could be measured.
pub fn analyse(p: &[Point]) -> Option<LapBalance> {
    let (gain, k) = learn_model(p)?;
    let speed: Vec<f32> = p.iter().map(|x| x.speed_kmh).collect();
    let pos: Vec<f32> = p.iter().map(|x| x.pos).collect();
    let exp: Vec<f32> = p.iter().map(|x| expected_yaw(gain, k, x.speed_kmh, x.steer)).collect();
    let turning = |i: usize| exp[i].abs() > TURNING;
    let mut phases = Vec::new();
    for (n, apex) in crate::lockups::apexes(&speed, &pos).into_iter().enumerate() {
        let Some(ia) = pos.iter().position(|&q| q == apex) else { continue };
        // The steered part around the apex (the apex itself may be a hair off it).
        let Some(ic) = (0..p.len())
            .filter(|&i| (pos[i] - apex).abs() <= 0.01 && turning(i))
            .min_by(|&a, &b| (pos[a] - apex).abs().total_cmp(&(pos[b] - apex).abs()))
        else {
            continue;
        };
        let (mut s, mut e) = (ic, ic);
        while s > 0 && turning(s - 1) && apex - pos[s - 1] <= REACH {
            s -= 1;
        }
        while e + 1 < p.len() && turning(e + 1) && pos[e + 1] - apex <= REACH {
            e += 1;
        }
        let ia = ia.clamp(s, e);
        let (m1, m2) = ((s + ia) / 2, (ia + e) / 2);
        for (phase, from, to) in [(Phase::Entry, s, m1), (Phase::Mid, m1, m2), (Phase::Exit, m2, e)] {
            let (mut num, mut den, mut frames) = (0.0f32, 0.0f32, 0usize);
            for i in from..=to {
                if exp[i].abs() > TURNING * 0.6 {
                    num += p[i].yaw * exp[i].signum();
                    den += exp[i].abs();
                    frames += 1;
                }
            }
            if frames < PHASE_FRAMES || den <= 0.0 {
                continue;
            }
            let ratio = num / den;
            let corner = crate::corners::live_number(apex).unwrap_or(n as u32 + 1);
            phases.push(PhaseBalance { corner, phase, from: pos[from], to: pos[to], ratio, balance: classify(ratio) });
        }
    }
    Some(LapBalance { gain, k, model: MODEL, phases })
}

// ---------------------------------------------------------------- engineer

/// A finished lap's balance, for the engineer.
#[derive(Clone, Debug, Default)]
pub struct LapHandling {
    /// Counts up with every lap the recorder finishes.
    pub seq: u64,
    pub balance: Option<LapBalance>,
}

/// Laps a corner phase stays quiet after it was called.
const REPEAT_LAPS: u64 = 3;

/// The engineer's understeer / oversteer calls: a phase that pushes or goes
/// loose two laps running.
#[derive(Debug, Default)]
pub struct Calls {
    seen: Option<u64>,
    prev: Vec<(u32, Phase, Balance)>,
    quiet: Vec<(u32, Phase, u64)>,
}

/// "Pushing in the middle of turn five."
pub fn phrase(b: Balance, phase: Phase, corner: u32, spoken: bool) -> String {
    let what = if b == Balance::Under { "Pushing" } else { "Loose" };
    let n = if spoken { crate::engineer::words(corner) } else { corner.to_string() };
    let end = if spoken { "." } else { "" };
    match phase {
        Phase::Entry => format!("{what} into turn {n}{end}"),
        Phase::Mid => format!("{what} in the middle of turn {n}{end}"),
        Phase::Exit => format!("{what} on the exit of turn {n}{end}"),
    }
}

impl Calls {
    /// Call once per engineer reading with the recorder's latest lap; speaks
    /// only when a new lap has finished since the last call.
    pub fn tick(&mut self, lap: Option<&LapHandling>) -> Vec<Say> {
        let seq = lap.map_or(0, |l| l.seq);
        let first = self.seen.is_none();
        if self.seen == Some(seq) {
            return Vec::new();
        }
        self.seen = Some(seq);
        match lap {
            Some(l) if !first => self.lap(l),
            _ => Vec::new(), // the lap before the engineer started listening
        }
    }

    fn lap(&mut self, lap: &LapHandling) -> Vec<Say> {
        self.quiet.retain(|q| q.2 > lap.seq);
        let now: Vec<&PhaseBalance> = lap.balance.iter().flat_map(|b| &b.phases).filter(|p| p.balance != Balance::Neutral).collect();
        let pick = now
            .iter()
            .filter(|p| self.prev.contains(&(p.corner, p.phase, p.balance)))
            .filter(|p| !self.quiet.iter().any(|q| q.0 == p.corner && q.1 == p.phase))
            .max_by(|a, b| (a.ratio - 1.0).abs().total_cmp(&(b.ratio - 1.0).abs()));
        let mut out = Vec::new();
        if let Some(p) = pick {
            self.quiet.push((p.corner, p.phase, lap.seq + REPEAT_LAPS));
            out.push(Say {
                kind: "balance",
                high: false,
                level: Chattiness::Normal,
                text: phrase(p.balance, p.phase, p.corner, false),
                speech: phrase(p.balance, p.phase, p.corner, true),
            });
        }
        self.prev = now.iter().map(|p| (p.corner, p.phase, p.balance)).collect();
        out
    }
}

// ---------------------------------------------------------------- setup hints

/// A setup hint from the balance of recent laps.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Hint {
    pub phase: Phase,
    pub balance: Balance,
    /// Corners where it happened (most often first).
    pub corners: Vec<u32>,
    /// Share of the measured corner phases of this kind (entry, mid or exit).
    pub share: f32,
    /// Laps it happened on (anywhere).
    pub on_laps: usize,
    pub text: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Hints {
    /// Laps with a balance reading among those looked at.
    pub laps: usize,
    pub hints: Vec<Hint>,
}

/// Share of a phase's readings that must lean one way for a hint.
const HINT_SHARE: f32 = 0.25;
const HINT_MIN: usize = 3;

pub fn hint_text(b: Balance, phase: Phase) -> &'static str {
    match (b, phase) {
        (Balance::Under, Phase::Entry) => "Try brake bias a click rearward, less diff coast lock, or a softer front anti-roll bar.",
        (Balance::Under, Phase::Mid) => "Try a softer front anti-roll bar, more front wing, or a little less front tyre pressure.",
        (Balance::Under, Phase::Exit) => "Try a stiffer rear anti-roll bar, less diff power lock, or wait a moment longer for the throttle.",
        (Balance::Over, Phase::Entry) => "Try brake bias a click forward, more diff coast lock, or a softer rear anti-roll bar.",
        (Balance::Over, Phase::Mid) => "Try a softer rear anti-roll bar, more rear wing, or a little less rear tyre pressure.",
        (Balance::Over, Phase::Exit) => "Try less diff power lock, softer rear springs or anti-roll bar, more rear wing, or a smoother throttle.",
        (Balance::Neutral, _) => "",
    }
}

/// Hints from laps' balances (any order).
pub fn hints(laps: &[LapBalance]) -> Hints {
    let mut out = Vec::new();
    for phase in [Phase::Entry, Phase::Mid, Phase::Exit] {
        let all: Vec<&PhaseBalance> = laps.iter().flat_map(|l| &l.phases).filter(|p| p.phase == phase).collect();
        for b in [Balance::Under, Balance::Over] {
            let hit: Vec<&&PhaseBalance> = all.iter().filter(|p| p.balance == b).collect();
            let share = if all.is_empty() { 0.0 } else { hit.len() as f32 / all.len() as f32 };
            if hit.len() < HINT_MIN || share < HINT_SHARE {
                continue;
            }
            let mut count: Vec<(u32, usize)> = Vec::new();
            for p in &hit {
                match count.iter_mut().find(|c| c.0 == p.corner) {
                    Some(c) => c.1 += 1,
                    None => count.push((p.corner, 1)),
                }
            }
            count.sort_by_key(|&(c, n)| (std::cmp::Reverse(n), c));
            let on_laps = laps.iter().filter(|l| l.phases.iter().any(|p| p.phase == phase && p.balance == b)).count();
            out.push(Hint { phase, balance: b, corners: count.iter().map(|c| c.0).collect(), share, on_laps, text: hint_text(b, phase).into() });
        }
    }
    out.sort_by(|a, b| b.share.total_cmp(&a.share));
    Hints { laps: laps.len(), hints: out }
}

// ---------------------------------------------------------------- storage + HTTP

/// The stored balance column, tolerant of NULL and of anything unreadable;
/// None for a reading of an older, mis-scaled model.
pub fn from_column(v: Option<String>) -> Option<LapBalance> {
    v.and_then(|j| serde_json::from_str::<LapBalance>(&j).ok()).filter(|b| b.model >= MODEL)
}

/// Give a lap's corners the track's shared numbers (crate::corners): each
/// corner's phases span its apex, so the middle of their span finds it.
pub fn renumber(b: &mut LapBalance, apexes: &[f32]) {
    if apexes.is_empty() {
        return;
    }
    let mut span: Vec<(u32, f32, f32)> = Vec::new();
    for p in &b.phases {
        match span.iter_mut().find(|s| s.0 == p.corner) {
            Some(s) => {
                s.1 = s.1.min(p.from);
                s.2 = s.2.max(p.to);
            }
            None => span.push((p.corner, p.from, p.to)),
        }
    }
    for p in &mut b.phases {
        if let Some(s) = span.iter().find(|s| s.0 == p.corner) {
            p.corner = crate::corners::number(apexes, (s.1 + s.2) / 2.0).unwrap_or(p.corner);
        }
    }
}

pub fn to_column(b: &Option<LapBalance>) -> Option<String> {
    b.as_ref().and_then(|b| serde_json::to_string(b).ok())
}

/// Balance of the given laps (those that have one).
pub fn for_laps(conn: &Connection, ids: &[i64]) -> rusqlite::Result<HashMap<i64, LapBalance>> {
    let mut stmt = conn.prepare("SELECT balance, game, track, layout FROM laps WHERE id = ?1")?;
    let mut out = HashMap::new();
    for &id in ids {
        let row: Option<(Option<String>, String, String, String)> = stmt.query_row(params![id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))).ok();
        let Some((col, game, track, layout)) = row else { continue };
        if let Some(mut b) = from_column(col) {
            renumber(&mut b, &crate::corners::for_track(conn, &game, &track, &layout).apexes());
            out.insert(id, b);
        }
    }
    Ok(out)
}

/// Laps looked at for setup hints.
const HINT_LAPS: i64 = 15;

/// The latest player laps' balance for one car and track.
pub fn recent(conn: &Connection, game: &str, track: &str, layout: &str, car: &str) -> rusqlite::Result<Vec<LapBalance>> {
    let mut stmt = conn.prepare(
        "SELECT balance FROM laps WHERE game = ?1 AND track = ?2 AND layout = ?3 AND car = ?4
           AND source = 'player' AND excluded = 0 AND balance IS NOT NULL ORDER BY id DESC LIMIT ?5",
    )?;
    let rows = stmt.query_map(params![game, track, layout, car, HINT_LAPS], |r| r.get::<_, Option<String>>(0))?;
    let apexes = crate::corners::for_track(conn, game, track, layout).apexes();
    Ok(rows
        .filter_map(|r| from_column(r.ok().flatten()))
        .map(|mut b| {
            renumber(&mut b, &apexes);
            b
        })
        .collect())
}

#[derive(Deserialize)]
pub struct IdsQuery {
    #[serde(default)]
    ids: String,
}

async fn with_conn<T: Send + 'static>(app: Shared, f: impl FnOnce(&Connection) -> rusqlite::Result<T> + Send + 'static) -> Result<Json<T>, StatusCode> {
    let path = app.db_path.clone();
    tokio::task::spawn_blocking(move || {
        let conn = crate::store::open(&path).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        f(&conn).map(Json).map_err(|e| {
            eprintln!("laptrace-server: reading balance failed: {e}");
            StatusCode::INTERNAL_SERVER_ERROR
        })
    })
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
}

/// GET /api/balance?ids=1,2,3: `{ "<id>": LapBalance }` for laps that have one.
pub async fn balance_json(State(app): State<Shared>, Query(q): Query<IdsQuery>) -> Result<Json<HashMap<i64, LapBalance>>, StatusCode> {
    let ids: Vec<i64> = q.ids.split(',').filter_map(|s| s.trim().parse().ok()).take(500).collect();
    with_conn(app, move |c| for_laps(c, &ids)).await
}

#[derive(Deserialize)]
pub struct ComboQuery {
    game: String,
    track: String,
    #[serde(default)]
    layout: String,
    car: String,
}

/// GET /api/balance/hints?game=&track=&layout=&car=: setup hints from the latest laps.
pub async fn hints_json(State(app): State<Shared>, Query(q): Query<ComboQuery>) -> Result<Json<Hints>, StatusCode> {
    with_conn(app, move |c| Ok(hints(&recent(c, &q.game, &q.track, &q.layout, &q.car)?))).await
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A fake lap: `corners` evenly spaced, speed dipping into each; steering
    /// peaks at the apex; the yaw rate is `gain * v * steer` times the corner
    /// phase's balance `m(corner, phase)`; light frames learn the gain.
    pub(crate) fn lap(gain: f32, corners: usize, m: impl Fn(u32, Phase) -> f32) -> Vec<Point> {
        let n = 3000;
        (0..n)
            .map(|i| {
                let pos = i as f32 / n as f32;
                let cyc = pos * corners as f32;
                let (k, c) = (cyc as u32, cyc.fract());
                let speed = 140.0 - 70.0 * (-(c - 0.5).powi(2) / 0.02).exp();
                let d = c - 0.5;
                let steer = if d.abs() < 0.2 { 0.25 * (std::f32::consts::PI * d / 0.4).cos() } else { 0.0 };
                let phase = if d < -0.07 { Phase::Entry } else if d > 0.07 { Phase::Exit } else { Phase::Mid };
                let mul = if steer.abs() > 0.15 { m(k + 1, phase) } else { 1.0 };
                let yaw = gain * speed / 3.6 * steer * mul;
                Point { pos, speed_kmh: speed, steer, brake: if d < -0.1 { 0.5 } else { 0.0 }, yaw, lat_g: 6.0 * steer.abs() }
            })
            .collect()
    }

    #[test]
    fn learns_the_gain_and_its_sign() {
        let (g, k) = learn_model(&lap(0.4, 4, |_, _| 1.0)).unwrap();
        assert!((g - 0.4).abs() < 0.01 && k.abs() < 1e-4, "{g} {k}");
        let (g, _) = learn_model(&lap(-0.4, 4, |_, _| 1.0)).unwrap();
        assert!((g + 0.4).abs() < 0.01, "a game with the yaw axis the other way: {g}");
    }

    /// A car whose yaw per unit of steering falls with speed (an understeer
    /// gradient), corners from 60 to 200 km/h: every phase is the car's normal
    /// steady state, so none is loose or pushing. The first model read the slow
    /// corners as loose (one gain from the fast, light frames).
    #[test]
    fn speed_dependent_gain_is_not_read_as_oversteer() {
        let k = 0.002;
        let mut p = lap(0.4, 4, |_, _| 1.0);
        let n = p.len();
        for (i, x) in p.iter_mut().enumerate() {
            let corner = (i * 4 / n) as f32;
            x.speed_kmh = x.speed_kmh / 140.0 * (60.0 + 45.0 * corner);
            x.yaw = expected_yaw(0.4, k, x.speed_kmh, x.steer);
        }
        let (g, kk) = learn_model(&p).unwrap();
        assert!((g - 0.4).abs() < 0.03 && (kk - k).abs() < 0.0005, "gain {g} k {kk}");
        let b = analyse(&p).unwrap();
        assert!(b.phases.len() >= 9, "{:?}", b.phases);
        assert!(b.phases.iter().all(|p| p.balance == Balance::Neutral), "{:?}", b.phases);
        // One gain learnt at 150 km/h calls 60 km/h nearly three times "loose".
        let one = expected_yaw(0.4, k, 150.0, 1.0) / (150.0 / 3.6);
        assert!(expected_yaw(0.4, k, 60.0, 0.1) / (one * 60.0 / 3.6 * 0.1) > 2.5);
    }

    #[test]
    fn old_mis_scaled_readings_are_not_shown() {
        let old = r#"{"gain":-0.05,"phases":[{"corner":1,"phase":"entry","from":0.1,"to":0.12,"ratio":1.48,"balance":"over"}]}"#;
        assert!(from_column(Some(old.into())).is_none());
        let b = analyse(&lap(0.4, 4, |_, _| 1.0)).unwrap();
        assert_eq!(from_column(to_column(&Some(b.clone()))), Some(b));
    }

    #[test]
    fn renumbered_by_the_shared_corner_list() {
        let mut b = analyse(&lap(0.4, 4, |_, _| 1.0)).unwrap();
        // The track has an extra kink before each of this lap's corners.
        let apexes = [0.05, 0.125, 0.3, 0.375, 0.55, 0.625, 0.8, 0.875];
        renumber(&mut b, &apexes);
        let corners: Vec<u32> = b.phases.iter().map(|p| p.corner).collect();
        assert_eq!(corners, vec![2, 2, 2, 4, 4, 4, 6, 6, 6, 8, 8, 8]);
    }

    #[test]
    fn no_yaw_rate_means_no_reading() {
        let mut p = lap(0.4, 4, |_, _| 1.0);
        for x in &mut p {
            x.yaw = 0.0;
        }
        assert!(analyse(&p).is_none());
    }

    #[test]
    fn neutral_car_is_neutral_everywhere() {
        let b = analyse(&lap(0.4, 4, |_, _| 1.0)).unwrap();
        assert_eq!(b.phases.len(), 12, "{:?}", b.phases);
        assert!(b.phases.iter().all(|p| p.balance == Balance::Neutral), "{:?}", b.phases);
        let corners: Vec<u32> = b.phases.iter().map(|p| p.corner).collect();
        assert_eq!(corners, vec![1, 1, 1, 2, 2, 2, 3, 3, 3, 4, 4, 4]);
    }

    #[test]
    fn pushing_mid_corner_and_loose_on_exit() {
        for gain in [0.4, -0.4] {
            let b = analyse(&lap(gain, 4, |c, ph| match (c, ph) {
                (2, Phase::Mid) => 0.6,
                (3, Phase::Exit) => 1.5,
                _ => 1.0,
            }))
            .unwrap();
            let at = |c: u32, ph: Phase| b.phases.iter().find(|p| p.corner == c && p.phase == ph).unwrap();
            assert_eq!(at(2, Phase::Mid).balance, Balance::Under, "{:?}", b.phases);
            assert_eq!(at(3, Phase::Exit).balance, Balance::Over, "{:?}", b.phases);
            assert_eq!(at(1, Phase::Mid).balance, Balance::Neutral);
            assert!(at(2, Phase::Mid).from < at(2, Phase::Mid).to && at(2, Phase::Entry).to <= at(2, Phase::Mid).from + 1e-6);
            let off: Vec<_> = b.phases.iter().filter(|p| p.balance != Balance::Neutral).collect();
            assert_eq!(off.len(), 2, "{off:?}");
        }
    }

    fn handled(seq: u64, under_mid: &[u32]) -> LapHandling {
        let phases = under_mid
            .iter()
            .map(|&c| PhaseBalance { corner: c, phase: Phase::Mid, from: 0.1, to: 0.2, ratio: 0.7, balance: Balance::Under })
            .collect();
        LapHandling { seq, balance: Some(LapBalance { gain: 0.4, k: 0.0, model: MODEL, phases }) }
    }

    #[test]
    fn engineer_calls_a_phase_pushing_two_laps_running() {
        let mut c = Calls::default();
        assert!(c.tick(None).is_empty());
        assert!(c.tick(Some(&handled(1, &[5]))).is_empty(), "once is not a pattern");
        let s = c.tick(Some(&handled(2, &[5])));
        assert_eq!(s.len(), 1);
        assert_eq!(s[0].speech, "Pushing in the middle of turn five.");
        assert_eq!(s[0].text, "Pushing in the middle of turn 5");
        assert_eq!(s[0].kind, "balance");
        assert!(c.tick(Some(&handled(2, &[5]))).is_empty(), "the same lap is not said twice");
        assert!(c.tick(Some(&handled(3, &[5]))).is_empty(), "quiet for three laps");
        assert!(c.tick(Some(&handled(4, &[5]))).is_empty());
        assert_eq!(c.tick(Some(&handled(5, &[5]))).len(), 1);
        // A different corner, two laps running.
        assert!(c.tick(Some(&handled(6, &[2]))).is_empty());
        assert_eq!(c.tick(Some(&handled(7, &[2])))[0].speech, "Pushing in the middle of turn two.");
    }

    #[test]
    fn the_lap_already_finished_when_the_engineer_starts_is_not_said() {
        let mut c = Calls::default();
        assert!(c.tick(Some(&handled(7, &[5]))).is_empty());
        assert!(c.tick(Some(&handled(8, &[5]))).is_empty(), "nor does it count as the first of two");
        assert_eq!(c.tick(Some(&handled(9, &[5]))).len(), 1);
    }

    #[test]
    fn phrases() {
        assert_eq!(phrase(Balance::Over, Phase::Entry, 3, true), "Loose into turn three.");
        assert_eq!(phrase(Balance::Under, Phase::Exit, 12, false), "Pushing on the exit of turn 12");
    }

    #[test]
    fn setup_hints_from_a_pattern() {
        let laps: Vec<LapBalance> = (0..4)
            .map(|_| analyse(&lap(0.4, 4, |c, ph| if ph == Phase::Mid && c != 4 { 0.6 } else { 1.0 })).unwrap())
            .collect();
        let h = hints(&laps);
        assert_eq!(h.laps, 4);
        assert_eq!(h.hints.len(), 1, "{h:?}");
        assert_eq!((h.hints[0].phase, h.hints[0].balance), (Phase::Mid, Balance::Under));
        assert_eq!(h.hints[0].corners, vec![1, 2, 3]);
        assert_eq!(h.hints[0].on_laps, 4);
        assert!(h.hints[0].text.contains("front anti-roll bar"));
        assert!(hints(&[analyse(&lap(0.4, 4, |_, _| 1.0)).unwrap()]).hints.is_empty());
    }

    /// The recorder keeps the yaw rate beside the lap and hands the finished
    /// lap's balance to the store and the engineer.
    #[test]
    fn recorder_measures_the_lap() {
        use crate::ac::{Graphics, Physics};
        use crate::recorder::{Frame, Recorder};
        let pts = lap(0.4, 4, |c, ph| if (c, ph) == (2, Phase::Mid) { 0.6 } else { 1.0 });
        let mut rec = Recorder::default();
        let lap_ms = 90_000;
        let n = pts.len() as i32;
        for (i, x) in pts.iter().enumerate() {
            let p = Physics { speed_kmh: x.speed_kmh, steer: x.steer, brake: x.brake, angular_vel: [0.0, x.yaw, 0.0], acc_g: [x.lat_g, 0.0, 0.0], gear_raw: 4, ..Default::default() };
            let g = Graphics { status: 2, completed_laps: 1, current_ms: lap_ms * i as i32 / n, norm_pos: x.pos, ..Default::default() };
            assert!(rec.on_frame(&Frame::new(&p, &g)).is_none());
        }
        let p = Physics { speed_kmh: 140.0, gear_raw: 4, ..Default::default() };
        let g = Graphics { status: 2, completed_laps: 2, current_ms: 10, norm_pos: 0.001, last_ms: lap_ms, ..Default::default() };
        let done = rec.on_frame(&Frame::new(&p, &g)).expect("lap");
        let b = done.balance.expect("balance");
        let off: Vec<_> = b.phases.iter().filter(|p| p.balance != Balance::Neutral).map(|p| (p.corner, p.phase, p.balance)).collect();
        assert_eq!(off, vec![(2, Phase::Mid, Balance::Under)]);
        assert_eq!(rec.handling.as_ref().unwrap().balance.as_ref(), Some(&b));
    }

    #[test]
    fn stored_and_read_back() {
        let conn = crate::store::open(std::path::Path::new(":memory:")).unwrap();
        let ctx = crate::store::Context { game: "ac".into(), track: "spa".into(), layout: "".into(), car: "gt3".into(), driver: "".into(), track_length_m: 7004.0 };
        let b = analyse(&lap(0.4, 4, |c, ph| if (c, ph) == (2, Phase::Mid) { 0.6 } else { 1.0 })).unwrap();
        let mut fl = crate::recorder::FinishedLap {
            lap_number: 1,
            lap_ms: 100_000,
            sector_ms: vec![],
            valid: true,
            kind: crate::recorder::LapKind::Timed,
            invalid_reason: None,
            samples: vec![crate::recorder::Sample::default(); 2],
            tyres: None,
            events: None,
            balance: Some(b.clone()),
        };
        let with = crate::store::insert(&conn, &ctx, &fl, &crate::store::LapSetup::default(), &crate::store::Owner::player()).unwrap();
        fl.balance = None;
        let without = crate::store::insert(&conn, &ctx, &fl, &crate::store::LapSetup::default(), &crate::store::Owner::player()).unwrap();
        let got = for_laps(&conn, &[with, without, 999]).unwrap();
        assert_eq!(got.len(), 1);
        assert_eq!(got[&with], b);
        assert_eq!(recent(&conn, "ac", "spa", "", "gt3").unwrap(), vec![b]);
        assert!(recent(&conn, "ac", "spa", "", "f1").unwrap().is_empty());
    }
}
