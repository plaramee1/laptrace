//! Training plans (#307, steps 1 and 2): a skill model per car and track from
//! the coaching measurements that exist, a drill library with objective scoring
//! of a lap against a drill, and a weekly plan of 3–5 drills built from the
//! biggest weaknesses.
//!
//! - **Measuring**: every corner of the track's shared list (`corners`) is read
//!   on every lap the way the corner coach reads a pass (`cornercoach::read`):
//!   time through the corner's zone, brake point (as `brakepoints::find`), brake
//!   still on at turn-in (trail braking), slowest speed, where full throttle
//!   comes back, coasting. The reference is the PB lap (player laps only).
//! - **Skill model**: per corner, the median of the recent laps against the PB
//!   lap; each corner's time loss is put down to the one cause furthest past its
//!   threshold (`BRAKE_M`, `TRAIL_ON`, `MIN_KMH`, `THROTTLE_M`, `COAST_S`), or to
//!   plain corner time when none is. Each skill gets a 0–100 score and the time a
//!   lap it costs; consistency is the lap-level spread (median lap − best recent).
//! - **Drills**: one kind per skill, each with a target taken from the PB lap
//!   (halfway from your usual lap to the PB lap) and a time-loss cap so a drill
//!   cannot be passed by going slower. A lap is
//!   scored 0–100 (100 = on target) and passes when every condition holds. A
//!   drill is done when `PASS_LAPS` of its laps pass.
//! - **Plan**: the corners losing the most, each with the drill for its cause
//!   (distinct corners, at most two drills of one kind), plus a consistency run
//!   when that skill is weak; `MIN_DRILLS`..=`MAX_DRILLS`. One plan per combo and
//!   week (Monday 00:00 UTC), stored so the scores can be followed; rebuilt on
//!   request.
//!
//! Steps 3 and 4: live drill mode is drillmode.rs (each stored lap scored with
//! `score_lap`, engineer cues, the HUD); a drill passed there, or done on the
//! latest session, counts as passed and the plan's next drill comes up. The
//! page also shows the skills week by week (`history`: each week's laps against
//! the PB as it stood then), the drills passed each week, and where the combo
//! stands for mastery (mastery.rs) and this week's challenge (challenge.rs).

use crate::cornercoach::{read, Pass, Section};
use crate::corners::TrackCorner;
use crate::sessions::{group_sessions, SESSION_GAP_MS};
use crate::store::{self, PlayerLap};
use crate::{recorder, Shared};
use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};

/// Recent valid laps the model is built from.
pub const RECENT_LAPS: usize = 40;
/// Fewer laps than this through a corner (or in total): nothing to say.
pub const MIN_LAPS: usize = 5;
/// Laps slower than this against the recent best are left out (a spin, traffic).
const SLOW_LAP: f32 = 1.07;
/// A median brake point this far off the PB's (metres) is a weakness.
pub const BRAKE_M: f32 = 8.0;
/// Brake still on at turn-in at this level or more is trail braking.
pub const TRAIL_ON: f32 = 0.10;
/// A slowest speed this much under the PB's (km/h) is a weakness.
pub const MIN_KMH: f32 = 2.0;
/// Full throttle this much later than on the PB (metres) is a weakness.
pub const THROTTLE_M: f32 = 15.0;
/// Coasting through a corner (s) worth a throttle drill.
pub const COAST_S: f32 = 0.3;
/// A corner losing less than this a lap (s) gets no drill.
pub const LOSS_MIN_S: f32 = 0.05;
/// Past the minimum, a corner with no named cause gets a corner-time drill from this loss (s).
pub const LOSS_FILL_S: f32 = 0.1;
/// Consistency run: laps within this of the PB (percent).
pub const CONSISTENT_PCT: f32 = 1.0;
/// Laps a drill asks for, and how many must pass.
pub const DRILL_LAPS: u32 = 10;
pub const PASS_LAPS: u32 = 7;
pub const MIN_DRILLS: usize = 3;
pub const MAX_DRILLS: usize = 5;
/// Tolerances drills are given.
const BRAKE_TOL_M: f32 = 5.0;
const KMH_TOL: f32 = 1.0;
const THROTTLE_TOL_M: f32 = 5.0;

const DAY_MS: i64 = 86_400_000;

// ------------------------------------------------------------------ who

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Who {
    pub game: String,
    pub track: String,
    #[serde(default)]
    pub layout: String,
    pub car: String,
}

impl Who {
    pub fn of(l: &PlayerLap) -> Who {
        Who { game: l.game.clone(), track: l.track.clone(), layout: l.layout.clone(), car: l.car.clone() }
    }
    pub fn is(&self, l: &PlayerLap) -> bool {
        l.game == self.game && l.track == self.track && l.layout == self.layout && l.car == self.car
    }
}

// ------------------------------------------------------------------ reading laps

/// One corner of one lap.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct CornerRead {
    pub n: u32,
    /// Time through the corner's zone, ms.
    pub time_ms: f32,
    /// Brake point, metres before the apex; None when not braked for.
    pub brake_m: Option<f32>,
    /// Brake at turn-in (0..1); None without braking or a turn-in.
    pub at_turn_in: Option<f32>,
    pub min_kmh: f32,
    /// Full throttle, metres after the apex; None when it never comes in the zone.
    pub full_m: Option<f32>,
    pub coast_s: f32,
}

/// The zone of one corner, ready to read passes through.
pub struct Zone {
    pub n: u32,
    sec: Section,
    apex_r: f32,
}

/// Every corner's zone of a track.
pub struct Zones {
    list: Vec<TrackCorner>,
    len_m: f32,
    pub zones: Vec<Zone>,
}

impl Zones {
    /// One zone per corner of the list (a corner the section cannot be made for is left out).
    pub fn new(list: &[TrackCorner], len_m: f32) -> Zones {
        let zones = list
            .iter()
            .filter_map(|c| {
                let sec = Section::new(list, len_m, c.n, c.n)?;
                Some(Zone { n: c.n, apex_r: sec.rel(c.apex), sec })
            })
            .collect();
        Zones { list: list.to_vec(), len_m, zones }
    }
}

impl CornerRead {
    /// A pass through a zone: from a stored lap, or (step 3) the live stream.
    pub fn of_pass(z: &Zone, p: &Pass) -> Option<CornerRead> {
        let time_ms = p.time_ms(z.sec.span)?;
        let r = read(&z.sec, p).into_iter().next()?;
        Some(CornerRead { n: z.n, time_ms, brake_m: r.brake_r.map(|b| z.apex_r - b), at_turn_in: r.at_turn_in, min_kmh: r.min_kmh, full_m: r.full_m, coast_s: r.coast_s })
    }
}

/// One lap, every corner read.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LapRead {
    pub lap_id: i64,
    pub lap_ms: i32,
    pub valid: bool,
    pub corners: Vec<CornerRead>,
}

impl LapRead {
    /// Time, speed and throttle from each corner's zone; brake points from the
    /// whole lap as the brake points page finds them, so a braking run that
    /// starts before a zone does is not lost.
    pub fn of(z: &Zones, lap_id: i64, lap_ms: i32, valid: bool, cols: &[Vec<f32>]) -> LapRead {
        let mut corners: Vec<CornerRead> = z.zones.iter().filter_map(|k| CornerRead::of_pass(k, &Pass::of_lap(&k.sec, cols, lap_ms)?)).collect();
        let col = |name: &str| recorder::FIELDS.iter().position(|f| *f == name).and_then(|i| cols.get(i));
        if let (Some(pos), Some(brake), Some(steer)) = (col("pos"), col("brake"), col("steer")) {
            let d: Vec<f32> = crate::reference::unwrap_positions(pos).into_iter().map(|p| p * z.len_m).collect();
            let found = crate::brakepoints::find(&z.list, z.len_m, &d, brake, steer);
            for c in &mut corners {
                let k = z.list.iter().position(|t| t.n == c.n);
                let f = found.iter().find(|f| Some(f.corner) == k);
                c.brake_m = f.map(|f| f.to_apex_m);
                c.at_turn_in = f.and_then(|f| {
                    let at = z.list[f.corner].apex * z.len_m - f.to_apex_m + f.to_turn_in_m?;
                    let i = d.partition_point(|&x| x < at).min(brake.len().saturating_sub(1));
                    brake.get(i).copied()
                });
            }
        }
        LapRead { lap_id, lap_ms, valid, corners }
    }
    fn corner(&self, n: u32) -> Option<&CornerRead> {
        self.corners.iter().find(|c| c.n == n)
    }
}

// ------------------------------------------------------------------ skill model

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Skill {
    Braking,
    Trail,
    MinSpeed,
    Throttle,
    Corners,
    Consistency,
}

impl Skill {
    pub const ALL: [Skill; 6] = [Skill::Braking, Skill::Trail, Skill::MinSpeed, Skill::Throttle, Skill::Corners, Skill::Consistency];
    pub fn name(self) -> &'static str {
        match self {
            Skill::Braking => "Brake points",
            Skill::Trail => "Trail braking",
            Skill::MinSpeed => "Minimum speed",
            Skill::Throttle => "Throttle pickup",
            Skill::Corners => "Corner time",
            Skill::Consistency => "Consistency",
        }
    }
}

/// One corner of the model: the recent laps' medians against the PB lap.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct CornerSkill {
    pub n: u32,
    pub passes: usize,
    pub pb_ms: f32,
    /// Median time lost to the PB lap here, s (negative: quicker than the PB lap).
    pub loss_s: f32,
    /// Spread of the corner times (75th − 25th percentile), s.
    pub spread_s: f32,
    pub brake_m: Option<f32>,
    pub pb_brake_m: Option<f32>,
    pub trail: Option<f32>,
    pub pb_trail: Option<f32>,
    pub min_kmh: f32,
    pub pb_min_kmh: f32,
    pub full_m: Option<f32>,
    pub pb_full_m: Option<f32>,
    pub coast_s: f32,
    pub pb_coast_s: f32,
    /// What the time loss is put down to, and in words.
    pub cause: Skill,
    pub text: String,
}

impl CornerSkill {
    /// How far past its threshold each cause is (1 = at the threshold).
    fn devs(&self) -> [(Skill, f32); 4] {
        let braking = match (self.brake_m, self.pb_brake_m) {
            (Some(b), Some(p)) => (b - p).abs() / BRAKE_M,
            _ => 0.0,
        };
        // Braked for, but off the brake by turn-in: worse when the PB lap trailed.
        let trail = match (self.brake_m, self.trail) {
            (Some(_), t) if t.unwrap_or(0.0) < TRAIL_ON => {
                let pb = self.pb_trail.unwrap_or(0.0);
                if pb >= TRAIL_ON { 1.0 + (pb - t.unwrap_or(0.0)) / TRAIL_ON * 0.5 } else { 0.8 }
            }
            _ => 0.0,
        };
        let min = (self.pb_min_kmh - self.min_kmh) / MIN_KMH;
        let late = match (self.full_m, self.pb_full_m) {
            (Some(f), Some(p)) => (f - p) / THROTTLE_M,
            (None, Some(_)) => 2.0,
            _ => 0.0,
        };
        [(Skill::Braking, braking), (Skill::Trail, trail), (Skill::MinSpeed, min), (Skill::Throttle, late.max((self.coast_s - self.pb_coast_s) / COAST_S))]
    }

    fn explain(&self) -> String {
        let t = format!("T{}", self.n);
        match self.cause {
            Skill::Braking => {
                let d = self.brake_m.unwrap_or(0.0) - self.pb_brake_m.unwrap_or(0.0);
                format!("You brake {:.0} m {} into {t} than on your PB lap", d.abs(), if d > 0.0 { "earlier" } else { "later" })
            }
            Skill::Trail => match self.pb_trail {
                Some(p) if p >= TRAIL_ON => format!("You are off the brake by turn-in at {t}; your PB lap still had {:.0} % on", p * 100.0),
                _ => format!("You are off the brake by turn-in at {t}"),
            },
            Skill::MinSpeed => format!("{:.0} km/h slower at the slowest point of {t} than on your PB lap", self.pb_min_kmh - self.min_kmh),
            Skill::Throttle => match (self.full_m, self.pb_full_m) {
                _ if self.coast_s - self.pb_coast_s >= COAST_S => format!("You coast {:.1} s through {t}, {:.1} s more than on your PB lap", self.coast_s, self.coast_s - self.pb_coast_s),
                (Some(f), Some(p)) => format!("Full throttle {:.0} m later out of {t} than on your PB lap", f - p),
                _ => format!("No full throttle out of {t}, where your PB lap had it"),
            },
            _ => format!("{t} is {:.2} s slower than on your PB lap", self.loss_s),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct SkillScore {
    pub skill: Skill,
    pub name: &'static str,
    /// 0..100, higher is better; None when no corner could be measured for it.
    pub score: Option<u8>,
    /// Time a lap put down to it, s.
    pub loss_s: f32,
    /// Its corners, most loss first.
    pub corners: Vec<u32>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Model {
    pub laps: usize,
    pub pb_lap_id: i64,
    pub pb_ms: i32,
    pub median_ms: i32,
    pub best_recent_ms: i32,
    pub corners: Vec<CornerSkill>,
    pub skills: Vec<SkillScore>,
}

fn median(v: &mut [f32]) -> Option<f32> {
    quantile(v, 0.5)
}

fn quantile(v: &mut [f32], q: f32) -> Option<f32> {
    if v.is_empty() {
        return None;
    }
    v.sort_by(|a, b| a.total_cmp(b));
    let x = q * (v.len() - 1) as f32;
    let (i, f) = (x.floor() as usize, x.fract());
    Some(v[i] + (v[(i + 1).min(v.len() - 1)] - v[i]) * f)
}

/// Median of the values present, when at least half the passes have one.
fn median_some(v: impl Iterator<Item = Option<f32>>, of: usize) -> Option<f32> {
    let mut x: Vec<f32> = v.flatten().collect();
    (2 * x.len() >= of && !x.is_empty()).then(|| median(&mut x)).flatten()
}

fn clamp01(v: f32) -> f32 {
    v.clamp(0.0, 1.0)
}

/// The model from the PB lap and the recent laps (which may include it).
pub fn model(pb: &LapRead, laps: &[LapRead]) -> Option<Model> {
    if laps.len() < MIN_LAPS {
        return None;
    }
    let mut corners = Vec::new();
    for p in &pb.corners {
        let cs: Vec<&CornerRead> = laps.iter().filter_map(|l| l.corner(p.n)).collect();
        let n = cs.len();
        if n < MIN_LAPS {
            continue;
        }
        let mut times: Vec<f32> = cs.iter().map(|c| c.time_ms).collect();
        let med = median(&mut times)?;
        let spread = quantile(&mut times, 0.75)? - quantile(&mut times, 0.25)?;
        let mut c = CornerSkill {
            n: p.n,
            passes: n,
            pb_ms: p.time_ms,
            loss_s: (med - p.time_ms) / 1000.0,
            spread_s: spread / 1000.0,
            brake_m: median_some(cs.iter().map(|c| c.brake_m), n),
            pb_brake_m: p.brake_m,
            trail: median_some(cs.iter().map(|c| c.brake_m.map(|_| c.at_turn_in.unwrap_or(0.0))), n),
            pb_trail: p.brake_m.map(|_| p.at_turn_in.unwrap_or(0.0)),
            min_kmh: median(&mut cs.iter().map(|c| c.min_kmh).collect::<Vec<_>>())?,
            pb_min_kmh: p.min_kmh,
            full_m: median_some(cs.iter().map(|c| c.full_m), n),
            pb_full_m: p.full_m,
            coast_s: median(&mut cs.iter().map(|c| c.coast_s).collect::<Vec<_>>())?,
            pb_coast_s: p.coast_s,
            cause: Skill::Corners,
            text: String::new(),
        };
        let (cause, dev) = c.devs().into_iter().max_by(|a, b| a.1.total_cmp(&b.1)).unwrap_or((Skill::Corners, 0.0));
        if dev >= 1.0 {
            c.cause = cause;
        }
        c.text = c.explain();
        corners.push(c);
    }
    if corners.is_empty() {
        return None;
    }
    let mut lap_ms: Vec<f32> = laps.iter().map(|l| l.lap_ms as f32).collect();
    let median_ms = median(&mut lap_ms)?;
    let best_recent = lap_ms[0];
    let pb_ms = pb.lap_ms as f32;

    let mut skills = Vec::new();
    for s in Skill::ALL {
        let mut mine: Vec<&CornerSkill> = corners.iter().filter(|c| c.cause == s && c.loss_s > 0.0).collect();
        mine.sort_by(|a, b| b.loss_s.total_cmp(&a.loss_s));
        let loss: f32 = mine.iter().map(|c| c.loss_s).sum();
        let score = match s {
            Skill::Corners => 1.0 - clamp01(corners.iter().map(|c| c.loss_s.max(0.0)).sum::<f32>() / (0.03 * pb_ms / 1000.0)),
            // 0.5 % of the PB between a normal lap and your good ones is fine; 3 % is poor.
            Skill::Consistency => 1.0 - clamp01(((median_ms - best_recent) / pb_ms * 100.0 - 0.5) / 2.5),
            _ => {
                let measured = |c: &&CornerSkill| match s {
                    Skill::Braking => c.brake_m.is_some() && c.pb_brake_m.is_some(),
                    Skill::Trail => c.brake_m.is_some(),
                    Skill::Throttle => c.pb_full_m.is_some(),
                    _ => true,
                };
                let devs: Vec<f32> = corners.iter().filter(measured).map(|c| c.devs().iter().find(|d| d.0 == s).map_or(0.0, |d| d.1)).collect();
                if devs.is_empty() { f32::NAN } else { 1.0 - devs.iter().map(|d| clamp01(d / 3.0)).sum::<f32>() / devs.len() as f32 }
            }
        };
        skills.push(SkillScore {
            skill: s,
            name: s.name(),
            score: (!score.is_nan()).then(|| (score * 100.0).round() as u8),
            loss_s: if s == Skill::Consistency { (median_ms - best_recent) / 1000.0 } else { loss },
            corners: mine.iter().map(|c| c.n).collect(),
        });
    }
    Some(Model { laps: laps.len(), pb_lap_id: pb.lap_id, pb_ms: pb.lap_ms, median_ms: median_ms.round() as i32, best_recent_ms: best_recent.round() as i32, corners, skills })
}

// ------------------------------------------------------------------ drills

/// A drill with its targets. Corner drills carry the PB lap's time through the
/// corner (`ref_ms`) and a cap on the time lost to it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Drill {
    BrakePoint { n: u32, target_m: f32, tol_m: f32, max_loss_s: f32, ref_ms: f32 },
    Trail { n: u32, min_brake: f32, max_loss_s: f32, ref_ms: f32 },
    MinSpeed { n: u32, target_kmh: f32, max_loss_s: f32, ref_ms: f32 },
    Throttle { n: u32, target_m: f32, max_coast_s: f32, max_loss_s: f32, ref_ms: f32 },
    CornerTime { n: u32, target_ms: f32 },
    Consistency { target_ms: i32, pct: f32 },
}

/// The library, for the page: what each kind of drill asks and how it is scored.
#[derive(Clone, Debug, Serialize)]
pub struct DrillKind {
    pub kind: &'static str,
    pub skill: Skill,
    pub name: &'static str,
    pub what: &'static str,
    pub scored: &'static str,
}

pub static LIBRARY: [DrillKind; 6] = [
    DrillKind { kind: "brake_point", skill: Skill::Braking, name: "Brake point", what: "Move your brake point into one corner toward your PB lap's.", scored: "Brake point within 5 m of the target and under the time-loss cap through the corner." },
    DrillKind { kind: "trail", skill: Skill::Trail, name: "Trail braking", what: "Carry some brake to turn-in instead of letting go before it.", scored: "At least 10 % brake at turn-in and under the time-loss cap through the corner." },
    DrillKind { kind: "min_speed", skill: Skill::MinSpeed, name: "Minimum speed", what: "Carry more speed to the slowest point of a corner.", scored: "Slowest speed within 1 km/h of the target and under the time-loss cap." },
    DrillKind { kind: "throttle", skill: Skill::Throttle, name: "Throttle pickup", what: "Get to full throttle sooner out of one corner.", scored: "Full throttle no more than 5 m past the target, coasting capped, and under the time-loss cap." },
    DrillKind { kind: "corner_time", skill: Skill::Corners, name: "Corner time", what: "Take time out of one corner, any way you like.", scored: "Time through the corner at or under the target." },
    DrillKind { kind: "consistency", skill: Skill::Consistency, name: "Consistency run", what: "String laps together close to your PB.", scored: "A valid lap within 1 % of the PB." },
];

fn secs(ms: f32) -> String {
    format!("{:.2} s", ms / 1000.0)
}

fn lap_time(ms: i32) -> String {
    let s = ms as f32 / 1000.0;
    format!("{}:{:06.3}", (s / 60.0).floor() as i32, s % 60.0)
}

impl Drill {
    pub fn key(&self) -> String {
        match self.corner() {
            Some(n) => format!("{}-{n}", self.kind()),
            None => self.kind().to_string(),
        }
    }
    pub fn kind(&self) -> &'static str {
        match self {
            Drill::BrakePoint { .. } => "brake_point",
            Drill::Trail { .. } => "trail",
            Drill::MinSpeed { .. } => "min_speed",
            Drill::Throttle { .. } => "throttle",
            Drill::CornerTime { .. } => "corner_time",
            Drill::Consistency { .. } => "consistency",
        }
    }
    pub fn skill(&self) -> Skill {
        match self {
            Drill::BrakePoint { .. } => Skill::Braking,
            Drill::Trail { .. } => Skill::Trail,
            Drill::MinSpeed { .. } => Skill::MinSpeed,
            Drill::Throttle { .. } => Skill::Throttle,
            Drill::CornerTime { .. } => Skill::Corners,
            Drill::Consistency { .. } => Skill::Consistency,
        }
    }
    pub fn corner(&self) -> Option<u32> {
        match *self {
            Drill::BrakePoint { n, .. } | Drill::Trail { n, .. } | Drill::MinSpeed { n, .. } | Drill::Throttle { n, .. } | Drill::CornerTime { n, .. } => Some(n),
            Drill::Consistency { .. } => None,
        }
    }
    pub fn title(&self) -> String {
        match *self {
            Drill::BrakePoint { n, .. } => format!("Brake point into T{n}"),
            Drill::Trail { n, .. } => format!("Trail-brake into T{n}"),
            Drill::MinSpeed { n, .. } => format!("Carry speed through T{n}"),
            Drill::Throttle { n, .. } => format!("Throttle out of T{n}"),
            Drill::CornerTime { n, .. } => format!("Time through T{n}"),
            Drill::Consistency { .. } => "Consistency run".into(),
        }
    }
    /// What to do, with the numbers.
    pub fn how(&self) -> String {
        let cap = |n: u32, s: f32| format!("lose under {s:.2} s to your PB lap through T{n}");
        match *self {
            Drill::BrakePoint { n, target_m, tol_m, max_loss_s, .. } => format!("Brake {target_m:.0} m before the apex (±{tol_m:.0} m), {}.", cap(n, max_loss_s)),
            Drill::Trail { n, min_brake, max_loss_s, .. } => format!("Keep at least {:.0} % brake at turn-in, {}.", min_brake * 100.0, cap(n, max_loss_s)),
            Drill::MinSpeed { n, target_kmh, max_loss_s, .. } => format!("At least {:.0} km/h at the slowest point, {}.", target_kmh - KMH_TOL, cap(n, max_loss_s)),
            Drill::Throttle { n, target_m, max_coast_s, max_loss_s, .. } => {
                let by = target_m + THROTTLE_TOL_M;
                let at = if by >= 0.0 { format!("{by:.0} m after the apex") } else { format!("{:.0} m before the apex", -by) };
                let coast = if max_coast_s <= 0.1 { "no coasting".to_string() } else { format!("at most {max_coast_s:.1} s off both pedals") };
                format!("Full throttle by {at}, {coast}, {}.", cap(n, max_loss_s))
            }
            Drill::CornerTime { n, target_ms } => format!("Through T{n} in {} or less.", secs(target_ms)),
            Drill::Consistency { target_ms, pct } => format!("Valid laps within {pct:.0} % of your PB: {} or quicker.", lap_time(target_ms)),
        }
    }
}

/// One lap scored against a drill.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LapScore {
    pub lap_id: i64,
    /// 0..100; 100 = every condition met.
    pub score: u8,
    pub pass: bool,
    /// What was measured, in words ("brake 104 m, +0.08 s").
    pub note: String,
}

/// A condition: how far past its limit (≤ 0: met) and the scale of a miss.
/// 0 points at twice the scale past the limit.
fn part(excess: f32, scale: f32) -> (f32, bool) {
    if excess <= 0.0 {
        (100.0, true)
    } else {
        ((100.0 * (1.0 - excess / (2.0 * scale.max(1e-3)))).max(0.0), false)
    }
}

fn fold(parts: &[(f32, bool)]) -> (u8, bool) {
    let s = parts.iter().map(|p| p.0).fold(100.0, f32::min);
    (s.round() as u8, parts.iter().all(|p| p.1))
}

fn loss_part(c: &CornerRead, ref_ms: f32, max_loss_s: f32) -> ((f32, bool), f32) {
    let loss = (c.time_ms - ref_ms) / 1000.0;
    (part(loss - max_loss_s, max_loss_s.max(0.1)), loss)
}

/// Score one pass through the drill's corner: (score, pass, note). None for a
/// drill of another corner or a lap-level drill. The hook live drill mode calls.
pub fn score_pass(d: &Drill, c: &CornerRead) -> Option<(u8, bool, String)> {
    if d.corner() != Some(c.n) {
        return None;
    }
    let sign = |l: f32| format!("{}{:.2} s", if l >= 0.0 { "+" } else { "−" }, l.abs());
    Some(match *d {
        Drill::BrakePoint { target_m, tol_m, max_loss_s, ref_ms, .. } => {
            let (lp, loss) = loss_part(c, ref_ms, max_loss_s);
            let bp = c.brake_m.map_or((0.0, false), |b| part((b - target_m).abs() - tol_m, tol_m));
            let (s, ok) = fold(&[bp, lp]);
            (s, ok, format!("{}, {}", c.brake_m.map_or("no braking".into(), |b| format!("brake {b:.0} m")), sign(loss)))
        }
        Drill::Trail { min_brake, max_loss_s, ref_ms, .. } => {
            let (lp, loss) = loss_part(c, ref_ms, max_loss_s);
            let t = c.at_turn_in.unwrap_or(0.0);
            let (s, ok) = fold(&[part(min_brake - t, min_brake), lp]);
            (s, ok, format!("{:.0} % at turn-in, {}", t * 100.0, sign(loss)))
        }
        Drill::MinSpeed { target_kmh, max_loss_s, ref_ms, .. } => {
            let (lp, loss) = loss_part(c, ref_ms, max_loss_s);
            let (s, ok) = fold(&[part(target_kmh - KMH_TOL - c.min_kmh, MIN_KMH), lp]);
            (s, ok, format!("{:.0} km/h, {}", c.min_kmh, sign(loss)))
        }
        Drill::Throttle { target_m, max_coast_s, max_loss_s, ref_ms, .. } => {
            let (lp, loss) = loss_part(c, ref_ms, max_loss_s);
            let full = c.full_m.map_or((0.0, false), |f| part(f - target_m - THROTTLE_TOL_M, THROTTLE_M));
            let coast = part(c.coast_s - max_coast_s, COAST_S);
            let (s, ok) = fold(&[full, coast, lp]);
            (s, ok, format!("{}, {}", c.full_m.map_or("never full".into(), |f| format!("full at {f:.0} m")), sign(loss)))
        }
        Drill::CornerTime { target_ms, .. } => {
            let (s, ok) = fold(&[part(c.time_ms - target_ms, target_ms * 0.02)]);
            (s, ok, format!("{} ({})", secs(c.time_ms), sign((c.time_ms - target_ms) / 1000.0)))
        }
        Drill::Consistency { .. } => return None,
    })
}

/// Score a lap against a drill; None when the lap has no pass through the drill's corner.
pub fn score_lap(d: &Drill, lap: &LapRead) -> Option<LapScore> {
    let (score, pass, note) = match *d {
        Drill::Consistency { target_ms, pct } => {
            let over = (lap.lap_ms - target_ms) as f32;
            let (p, ok) = part(over, target_ms as f32 * pct / 100.0);
            let (s, ok) = if lap.valid { (p.round() as u8, ok) } else { (0, false) };
            (s, ok, format!("{}{}", lap_time(lap.lap_ms), if lap.valid { "" } else { " (invalid)" }))
        }
        _ => score_pass(d, lap.corner(d.corner()?)?)?,
    };
    Some(LapScore { lap_id: lap.lap_id, score, pass, note })
}

/// A drill scored over a set of laps.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct DrillResult {
    pub laps: usize,
    pub passed: usize,
    pub avg_score: u8,
    pub best_score: u8,
    /// `PASS_LAPS` laps passed.
    pub done: bool,
    pub scores: Vec<LapScore>,
}

pub fn result(d: &Drill, laps: &[LapRead]) -> Option<DrillResult> {
    let scores: Vec<LapScore> = laps.iter().filter_map(|l| score_lap(d, l)).collect();
    if scores.is_empty() {
        return None;
    }
    let passed = scores.iter().filter(|s| s.pass).count();
    Some(DrillResult {
        laps: scores.len(),
        passed,
        avg_score: (scores.iter().map(|s| s.score as f32).sum::<f32>() / scores.len() as f32).round() as u8,
        best_score: scores.iter().map(|s| s.score).max().unwrap_or(0),
        done: passed >= PASS_LAPS as usize,
        scores,
    })
}

// ------------------------------------------------------------------ plan

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PlanDrill {
    pub key: String,
    pub drill: Drill,
    pub skill: Skill,
    pub title: String,
    pub how: String,
    pub why: String,
    /// Time a lap it is worth, s (the corner's median loss to the PB lap).
    pub loss_s: f32,
    pub laps: u32,
    pub pass_laps: u32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Plan {
    pub id: i64,
    pub created_ms: i64,
    /// Monday 00:00 UTC of the plan's week.
    pub week_ms: i64,
    pub who: Who,
    pub pb_ms: i32,
    pub laps_used: usize,
    pub drills: Vec<PlanDrill>,
}

/// Rounded up to 0.05 s, at least 0.05.
fn cap(s: f32) -> f32 {
    ((s / 0.05).ceil() * 0.05).max(0.05)
}

/// Halfway from the usual value to the PB lap's (the PB's when there is no usual one).
fn halfway(usual: Option<f32>, pb: f32) -> f32 {
    usual.map_or(pb, |u| (u + pb) / 2.0).round()
}

/// The drill for a corner's weakness: its target halfway from the usual lap
/// to the PB lap (one step, not the whole way: the PB lap is the best of many),
/// its loss cap half the median loss.
pub fn drill_for(c: &CornerSkill) -> Drill {
    let max_loss_s = cap(c.loss_s / 2.0);
    let (n, ref_ms) = (c.n, c.pb_ms);
    match c.cause {
        Skill::Braking if c.pb_brake_m.is_some() => Drill::BrakePoint { n, target_m: halfway(c.brake_m, c.pb_brake_m.unwrap_or(0.0)), tol_m: BRAKE_TOL_M, max_loss_s, ref_ms },
        Skill::Trail => Drill::Trail { n, min_brake: TRAIL_ON, max_loss_s, ref_ms },
        Skill::MinSpeed => Drill::MinSpeed { n, target_kmh: halfway(Some(c.min_kmh), c.pb_min_kmh), max_loss_s, ref_ms },
        Skill::Throttle if c.pb_full_m.is_some() => {
            // Coasting is only held down when it is what costs the time; else it may stay as it is.
            let late = c.full_m.zip(c.pb_full_m).map_or(0.0, |(f, p)| (f - p) / THROTTLE_M);
            let coasting = (c.coast_s - c.pb_coast_s) / COAST_S;
            let max_coast_s = if coasting >= late { (c.coast_s + c.pb_coast_s) / 2.0 + 0.1 } else { c.coast_s.max(c.pb_coast_s) + COAST_S };
            Drill::Throttle { n, target_m: halfway(c.full_m, c.pb_full_m.unwrap_or(0.0)), max_coast_s: (max_coast_s * 10.0).round() / 10.0, max_loss_s, ref_ms }
        }
        _ => Drill::CornerTime { n, target_ms: c.pb_ms + c.loss_s.max(0.0) * 1000.0 / 2.0 },
    }
}

fn plan_drill(drill: Drill, why: String, loss_s: f32) -> PlanDrill {
    PlanDrill { key: drill.key(), skill: drill.skill(), title: drill.title(), how: drill.how(), why, loss_s, laps: DRILL_LAPS, pass_laps: PASS_LAPS, drill }
}

/// The week's drills: the corners losing the most with the drill for their
/// cause, at most two of a kind, plus a consistency run when that is weak.
pub fn build_plan(m: &Model, who: Who, now_ms: i64) -> Plan {
    let mut ranked: Vec<&CornerSkill> = m.corners.iter().filter(|c| c.loss_s >= LOSS_MIN_S).collect();
    ranked.sort_by(|a, b| b.loss_s.total_cmp(&a.loss_s).then(a.n.cmp(&b.n)));
    let consistency = m.skills.iter().find(|s| s.skill == Skill::Consistency).filter(|s| s.score.is_some_and(|v| v < 80));
    let corner_slots = MAX_DRILLS - consistency.is_some() as usize;
    let mut drills: Vec<PlanDrill> = Vec::new();
    // First the corners with a named cause, then plain corner time to make up the minimum.
    for pass in [false, true] {
        for c in &ranked {
            if drills.len() >= corner_slots {
                break;
            }
            // Plain corner time: to make up the minimum, or for a corner worth it.
            if pass && drills.len() >= MIN_DRILLS - consistency.is_some() as usize && c.loss_s < LOSS_FILL_S {
                continue;
            }
            if drills.iter().any(|d| d.drill.corner() == Some(c.n)) {
                continue;
            }
            let d = if pass { Drill::CornerTime { n: c.n, target_ms: c.pb_ms + c.loss_s * 1000.0 / 2.0 } } else { drill_for(c) };
            if !pass && d.skill() == Skill::Corners {
                continue;
            }
            if drills.iter().filter(|x| x.skill == d.skill()).count() >= 2 {
                continue;
            }
            let why = format!("{}; {:.2} s a lap.", c.text, c.loss_s);
            drills.push(plan_drill(d, why, c.loss_s));
        }
    }
    if let Some(s) = consistency {
        let target_ms = (m.pb_ms as f32 * (1.0 + CONSISTENT_PCT / 100.0)).round() as i32;
        let why = format!("Your median lap is {:.2} s off your best recent one.", s.loss_s);
        drills.push(plan_drill(Drill::Consistency { target_ms, pct: CONSISTENT_PCT }, why, s.loss_s));
    }
    Plan { id: 0, created_ms: now_ms, week_ms: week_of(now_ms), who, pb_ms: m.pb_ms, laps_used: m.laps, drills }
}

/// Monday 00:00 UTC of the week `ms` is in.
pub fn week_of(ms: i64) -> i64 {
    let day = ms.div_euclid(DAY_MS);
    // 1970-01-05 (day 4) was a Monday.
    (day - (day + 3).rem_euclid(7)) * DAY_MS
}

// ------------------------------------------------------------------ storage

fn ensure(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS training_plans (
            id         INTEGER PRIMARY KEY,
            created_ms INTEGER NOT NULL,
            week_ms    INTEGER NOT NULL,
            game       TEXT    NOT NULL,
            track      TEXT    NOT NULL,
            layout     TEXT    NOT NULL,
            car        TEXT    NOT NULL,
            plan       TEXT    NOT NULL           -- JSON training::Plan
        )",
    )
}

fn stored(conn: &Connection, who: &Who, week_ms: i64) -> rusqlite::Result<Option<Plan>> {
    ensure(conn)?;
    let mut st = conn.prepare("SELECT id, plan FROM training_plans WHERE week_ms = ?1 AND game = ?2 AND track = ?3 AND layout = ?4 AND car = ?5 ORDER BY id DESC LIMIT 1")?;
    let mut rows = st.query(params![week_ms, who.game, who.track, who.layout, who.car])?;
    Ok(match rows.next()? {
        Some(r) => {
            let id: i64 = r.get(0)?;
            let json: String = r.get(1)?;
            serde_json::from_str::<Plan>(&json).ok().map(|p| Plan { id, ..p })
        }
        None => None,
    })
}

pub(crate) fn save(conn: &Connection, p: &Plan) -> rusqlite::Result<i64> {
    ensure(conn)?;
    conn.execute(
        "INSERT INTO training_plans (created_ms, week_ms, game, track, layout, car, plan) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![p.created_ms, p.week_ms, p.who.game, p.who.track, p.who.layout, p.who.car, serde_json::to_string(p).unwrap_or_default()],
    )?;
    Ok(conn.last_insert_rowid())
}

/// A stored plan by id (live drill mode keeps the plan's id).
pub fn plan_by_id(conn: &Connection, id: i64) -> Option<Plan> {
    ensure(conn).ok()?;
    let json: String = conn.query_row("SELECT plan FROM training_plans WHERE id = ?1", [id], |r| r.get(0)).ok()?;
    serde_json::from_str::<Plan>(&json).ok().map(|p| Plan { id, ..p })
}

/// The week's plan for a combo, if one was made.
pub fn active_plan(conn: &Connection, who: &Who, now_ms: i64) -> Option<Plan> {
    stored(conn, who, week_of(now_ms)).ok().flatten()
}

// ------------------------------------------------------------------ loading

pub(crate) fn read_laps(conn: &Connection, zones: &Zones, laps: &[&PlayerLap]) -> Vec<LapRead> {
    laps.iter()
        .filter_map(|l| {
            let (_, ms, blob) = store::lap_with_context(conn, l.id).ok()??;
            let cols = recorder::decode_columns(&blob);
            Some(LapRead::of(zones, l.id, ms, l.valid, &cols))
        })
        .filter(|r| !r.corners.is_empty())
        .collect()
}

/// The combo's model, and the laps read for it.
pub struct Loaded {
    pub model: Model,
    pub recent: Vec<LapRead>,
    zones: Zones,
}

pub fn load(conn: &Connection, who: &Who, all: &[PlayerLap]) -> Option<Loaded> {
    let mine: Vec<&PlayerLap> = all.iter().filter(|l| who.is(l) && l.counts()).collect();
    let pb = *mine.iter().min_by_key(|l| (l.lap_ms, l.id))?;
    let len = mine.iter().map(|l| l.track_length_m).fold(0.0, f32::max);
    let list = crate::corners::for_track(conn, &who.game, &who.track, &who.layout);
    let zones = Zones::new(&list.corners, len);
    let mut recent: Vec<&PlayerLap> = mine.iter().rev().take(RECENT_LAPS).copied().collect();
    let best = recent.iter().map(|l| l.lap_ms).min()? as f32;
    recent.retain(|l| l.lap_ms as f32 <= best * SLOW_LAP);
    recent.reverse();
    let pb_read = read_laps(conn, &zones, &[pb]).pop()?;
    let laps = read_laps(conn, &zones, &recent);
    Some(Loaded { model: model(&pb_read, &laps)?, recent: laps, zones })
}

// ------------------------------------------------------------------ http

pub fn routes() -> Router<Shared> {
    Router::new()
        .route("/api/training", get(get_http))
        .route("/api/training/plan", post(rebuild_http))
        .route("/api/training/drills", get(drills_http))
        .route("/api/training/progress", get(progress_http))
}

#[derive(Clone, Debug, Serialize)]
struct ComboRef {
    #[serde(flatten)]
    who: Who,
    laps: usize,
    last_driven: i64,
}

#[derive(Serialize)]
struct DrillView {
    key: String,
    /// Scored on the laps the plan was built from.
    before: Option<DrillResult>,
    /// Scored on the latest session since the plan was made.
    last: Option<DrillResult>,
    last_session_ms: Option<i64>,
    /// Driven in live drill mode (drillmode.rs): runs and the latest one's tally.
    live: Option<crate::drillmode::RunSummary>,
    /// Passed this week: a live run passed, or 7 passes on the latest session.
    passed: bool,
}

/// Where the combo stands for mastery (mastery.rs).
#[derive(Serialize)]
struct MasteryLink {
    level: Option<crate::mastery::Level>,
    next: Option<crate::mastery::Next>,
    pb_ms: i32,
    valid_laps: usize,
    /// Valid laps needed before there is a level.
    min_laps: usize,
}

/// This week's challenge, when it is this car and track (challenge.rs).
#[derive(Serialize)]
struct ChallengeLink {
    target_ms: i32,
    goal: String,
    week_end: i64,
    best_ms: Option<i32>,
    met: bool,
}

#[derive(Serialize)]
struct View {
    combos: Vec<ComboRef>,
    who: Option<Who>,
    min_laps: usize,
    model: Option<Model>,
    plan: Option<Plan>,
    results: Vec<DrillView>,
    /// The drill to drive next: the first one not passed (None: all passed).
    next_key: Option<String>,
    /// The drill being driven live, when it is this plan's.
    active_key: Option<String>,
    mastery: Option<MasteryLink>,
    challenge: Option<ChallengeLink>,
    library: &'static [DrillKind],
}

fn combos(all: &[PlayerLap]) -> Vec<ComboRef> {
    let mut out: Vec<ComboRef> = Vec::new();
    for l in all.iter().filter(|l| l.counts()) {
        match out.iter_mut().find(|c| c.who.is(l)) {
            Some(c) => {
                c.laps += 1;
                c.last_driven = c.last_driven.max(l.recorded_at);
            }
            None => out.push(ComboRef { who: Who::of(l), laps: 1, last_driven: l.recorded_at }),
        }
    }
    out.retain(|c| c.laps >= MIN_LAPS);
    out.sort_by(|a, b| b.last_driven.cmp(&a.last_driven));
    out
}

fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)
}

fn view(conn: &Connection, ac_root: &std::path::Path, want: Option<Who>, rebuild: bool) -> rusqlite::Result<View> {
    let all = store::player_laps(conn)?;
    let combos = combos(&all);
    let who = want.filter(|w| !w.car.is_empty()).or_else(|| combos.first().map(|c| c.who.clone()));
    let mut v = View { combos, who: who.clone(), min_laps: MIN_LAPS, model: None, plan: None, results: Vec::new(), next_key: None, active_key: None, mastery: None, challenge: None, library: &LIBRARY[..] };
    let Some(who) = who else { return Ok(v) };
    let Some(loaded) = load(conn, &who, &all) else { return Ok(v) };
    let now = now_ms();
    let plan = match active_plan(conn, &who, now) {
        Some(p) if !rebuild => p,
        _ => {
            let mut p = build_plan(&loaded.model, who.clone(), now);
            p.id = save(conn, &p)?;
            p
        }
    };
    // The latest session driven since the plan was made.
    let since: Vec<PlayerLap> = all.iter().filter(|l| who.is(l) && l.recorded_at > plan.created_ms).cloned().collect();
    let groups = group_sessions(&since, SESSION_GAP_MS);
    let last_session: Vec<&PlayerLap> = groups.first().map(|g| g.iter().copied().filter(|l| l.counts()).collect()).unwrap_or_default();
    let last_reads = read_laps(conn, &loaded.zones, &last_session);
    let live_passed = crate::drillmode::passed_keys(conn, plan.id);
    v.results = plan
        .drills
        .iter()
        .map(|d| {
            let last = result(&d.drill, &last_reads);
            DrillView {
                key: d.key.clone(),
                before: result(&d.drill, &loaded.recent),
                passed: live_passed.contains(&d.key) || last.as_ref().is_some_and(|r| r.done),
                last,
                last_session_ms: last_session.first().map(|l| l.recorded_at),
                live: crate::drillmode::run_summary(conn, plan.id, &d.key),
            }
        })
        .collect();
    v.next_key = plan.drills.iter().zip(&v.results).find(|(_, r)| !r.passed).map(|(d, _)| d.key.clone());
    v.active_key = crate::drillmode::active(conn).filter(|a| a.plan_id == plan.id).map(|a| a.key);
    let mine: Vec<PlayerLap> = all.iter().filter(|l| who.is(l)).cloned().collect();
    v.mastery = crate::mastery::live_combos(conn, ac_root, &mine).into_iter().next().map(|c| MasteryLink { level: c.level, next: c.next, pb_ms: c.pb_ms, valid_laps: c.valid_laps, min_laps: c.min_laps });
    v.challenge = challenge_link(conn, &who, &mine, now);
    v.model = Some(loaded.model);
    v.plan = Some(plan);
    Ok(v)
}

/// The weekly challenge running now, when it is this combo (its table is read, never made here).
fn challenge_link(conn: &Connection, who: &Who, mine: &[PlayerLap], now: i64) -> Option<ChallengeLink> {
    const WEEK_MS: i64 = 7 * DAY_MS;
    let (start, target_ms, goal): (i64, i32, String) = conn
        .query_row(
            "SELECT week_start, target_ms, goal FROM weekly_challenges WHERE week_start <= ?1 AND week_start > ?1 - ?2
               AND game = ?3 AND track = ?4 AND layout = ?5 AND car = ?6 ORDER BY week_start DESC LIMIT 1",
            params![now, WEEK_MS, who.game, who.track, who.layout, who.car],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .ok()?;
    let best_ms = mine.iter().filter(|l| l.counts() && l.recorded_at >= start && l.recorded_at < start + WEEK_MS).map(|l| l.lap_ms).min();
    Some(ChallengeLink { target_ms, goal, week_end: start + WEEK_MS, best_ms, met: best_ms.is_some_and(|b| b <= target_ms) })
}

// ------------------------------------------------------------------ progress over weeks (step 4)

/// Weeks of history shown.
pub const HISTORY_WEEKS: usize = 12;

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct SkillPoint {
    pub skill: Skill,
    pub score: Option<u8>,
    pub loss_s: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct WeekSkills {
    /// Monday 00:00 UTC.
    pub week_ms: i64,
    pub laps: usize,
    /// The PB as it stood at the end of the week (what the week is measured against).
    pub pb_ms: i32,
    pub best_ms: i32,
    pub skills: Vec<SkillPoint>,
    /// Drills passed in live drill mode that week.
    pub drills_passed: u32,
}

/// The skills week by week: each week's laps (as the model takes recent laps)
/// against the PB lap as it stood at the end of that week. Weeks with fewer
/// than `MIN_LAPS` laps are left out.
pub fn history(conn: &Connection, who: &Who, all: &[PlayerLap]) -> Vec<WeekSkills> {
    let mine: Vec<&PlayerLap> = all.iter().filter(|l| who.is(l) && l.counts()).collect();
    let Some(len) = mine.iter().map(|l| l.track_length_m).reduce(f32::max) else { return Vec::new() };
    let list = crate::corners::for_track(conn, &who.game, &who.track, &who.layout);
    let zones = Zones::new(&list.corners, len);
    let mut weeks: Vec<i64> = mine.iter().map(|l| week_of(l.recorded_at)).collect();
    weeks.dedup();
    let passed = crate::drillmode::passed_by_week(conn, who);
    let mut cache: std::collections::HashMap<i64, Option<LapRead>> = std::collections::HashMap::new();
    let mut read = |l: &PlayerLap| -> Option<LapRead> { cache.entry(l.id).or_insert_with(|| read_laps(conn, &zones, &[l]).pop()).clone() };
    let mut out = Vec::new();
    for &w in weeks.iter().rev().take(HISTORY_WEEKS).rev() {
        let end = w + 7 * DAY_MS;
        let Some(pb) = mine.iter().filter(|l| l.recorded_at < end).min_by_key(|l| (l.lap_ms, l.id)) else { continue };
        let mut week: Vec<&PlayerLap> = mine.iter().filter(|l| week_of(l.recorded_at) == w).copied().collect();
        week = week.split_off(week.len().saturating_sub(RECENT_LAPS));
        let Some(best) = week.iter().map(|l| l.lap_ms).min() else { continue };
        week.retain(|l| l.lap_ms as f32 <= best as f32 * SLOW_LAP);
        if week.len() < MIN_LAPS {
            continue;
        }
        let Some(pb_read) = read(*pb) else { continue };
        let laps: Vec<LapRead> = week.iter().filter_map(|l| read(*l)).collect();
        let Some(m) = model(&pb_read, &laps) else { continue };
        out.push(WeekSkills {
            week_ms: w,
            laps: laps.len(),
            pb_ms: pb.lap_ms,
            best_ms: best,
            skills: m.skills.iter().map(|s| SkillPoint { skill: s.skill, score: s.score, loss_s: s.loss_s }).collect(),
            drills_passed: passed.iter().find(|p| p.0 == w).map_or(0, |p| p.1),
        });
    }
    out
}

#[derive(Serialize)]
struct Progress {
    who: Option<Who>,
    weeks: Vec<WeekSkills>,
    skills: Vec<(Skill, &'static str)>,
}

fn db(e: rusqlite::Error) -> StatusCode {
    eprintln!("laptrace-server: training: {e}");
    StatusCode::INTERNAL_SERVER_ERROR
}

async fn with_db<T: Send + 'static>(app: Shared, f: impl FnOnce(&Connection, &std::path::Path) -> Result<T, StatusCode> + Send + 'static) -> Result<Json<T>, StatusCode> {
    tokio::task::spawn_blocking(move || {
        let conn = store::open(&app.db_path).map_err(db)?;
        f(&conn, &app.ac_root).map(Json)
    })
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
}

#[derive(Deserialize)]
struct Want {
    game: Option<String>,
    track: Option<String>,
    layout: Option<String>,
    car: Option<String>,
}

impl Want {
    fn who(self) -> Option<Who> {
        Some(Who { game: self.game?, track: self.track?, layout: self.layout.unwrap_or_default(), car: self.car? })
    }
}

/// GET /api/training?game&track&layout&car: skills, this week's plan (made on first view), scores.
async fn get_http(State(app): State<Shared>, Query(q): Query<Want>) -> Result<Json<View>, StatusCode> {
    with_db(app, move |c, root| view(c, root, q.who(), false).map_err(db)).await
}

/// POST /api/training/plan {game, track, layout, car}: a new plan for this week from the latest laps.
async fn rebuild_http(State(app): State<Shared>, Json(w): Json<Who>) -> Result<Json<View>, StatusCode> {
    with_db(app, move |c, root| view(c, root, Some(w), true).map_err(db)).await
}

/// GET /api/training/progress?game&track&layout&car: the skills week by week.
async fn progress_http(State(app): State<Shared>, Query(q): Query<Want>) -> Result<Json<Progress>, StatusCode> {
    with_db(app, move |c, _| {
        let all = store::player_laps(c).map_err(db)?;
        let who = q.who().filter(|w| !w.car.is_empty()).or_else(|| combos(&all).first().map(|c| c.who.clone()));
        let weeks = who.as_ref().map(|w| history(c, w, &all)).unwrap_or_default();
        Ok(Progress { who, weeks, skills: Skill::ALL.iter().map(|s| (*s, s.name())).collect() })
    })
    .await
}

/// GET /api/training/drills: the drill library.
async fn drills_http() -> Json<&'static [DrillKind]> {
    Json(&LIBRARY[..])
}

// ------------------------------------------------------------------ tests

#[cfg(test)]
mod tests {
    use super::*;

    fn cr(n: u32, time_ms: f32, brake_m: f32, trail: f32, min_kmh: f32, full_m: f32) -> CornerRead {
        CornerRead { n, time_ms, brake_m: Some(brake_m), at_turn_in: Some(trail), min_kmh, full_m: Some(full_m), coast_s: 0.0 }
    }

    /// The PB: T1 brakes 100 m out with 20 % at turn-in, T2 85 km/h, T3 full at 30 m, T4 fine.
    fn pb() -> LapRead {
        LapRead {
            lap_id: 1,
            lap_ms: 60_000,
            valid: true,
            corners: vec![cr(1, 8000.0, 100.0, 0.2, 70.0, 30.0), cr(2, 7000.0, 80.0, 0.2, 85.0, 20.0), cr(3, 6000.0, 60.0, 0.2, 90.0, 30.0), cr(4, 5000.0, 50.0, 0.2, 100.0, 20.0)],
        }
    }

    /// Recent laps: T1 braked 15 m early (0.30 s), T2 6 km/h slow (0.20 s), T3 full 30 m late (0.10 s), T4 as the PB.
    fn recent(n: usize) -> Vec<LapRead> {
        (0..n)
            .map(|i| {
                let j = i as f32 * 10.0;
                LapRead {
                    lap_id: 10 + i as i64,
                    lap_ms: 60_600 + i as i32 * 100,
                    valid: true,
                    corners: vec![
                        cr(1, 8300.0 + j, 115.0, 0.2, 70.0, 30.0),
                        cr(2, 7200.0 + j, 80.0, 0.2, 79.0, 20.0),
                        cr(3, 6100.0 + j, 60.0, 0.2, 90.0, 60.0),
                        cr(4, 5000.0 + j, 50.0, 0.2, 100.0, 20.0),
                    ],
                }
            })
            .collect()
    }

    fn who() -> Who {
        Who { game: "ac".into(), track: "rt_lime_rock_park".into(), layout: "no_chicane".into(), car: "ks_mazda_mx5_cup".into() }
    }

    #[test]
    fn each_corner_gets_its_cause() {
        let m = model(&pb(), &recent(9)).unwrap();
        let causes: Vec<(u32, Skill)> = m.corners.iter().map(|c| (c.n, c.cause)).collect();
        assert_eq!(causes, [(1, Skill::Braking), (2, Skill::MinSpeed), (3, Skill::Throttle), (4, Skill::Corners)]);
        assert!((m.corners[0].loss_s - 0.34).abs() < 0.001, "{:?}", m.corners[0]);
        assert_eq!(m.corners[0].text, "You brake 15 m earlier into T1 than on your PB lap");
        assert_eq!(m.corners[1].text, "6 km/h slower at the slowest point of T2 than on your PB lap");
        let braking = m.skills.iter().find(|s| s.skill == Skill::Braking).unwrap();
        assert_eq!(braking.corners, [1]);
        assert!(braking.score.is_some_and(|s| s < 100 && s > 50), "{braking:?}");
        assert_eq!(m.skills.iter().find(|s| s.skill == Skill::Trail).unwrap().score, Some(100));
        // Nothing braked for: brake points and trail braking are not measured, not perfect.
        let mut laps = recent(9);
        laps.iter_mut().flat_map(|l| l.corners.iter_mut()).for_each(|c| c.brake_m = None);
        let m = model(&pb(), &laps).unwrap();
        assert_eq!(m.skills.iter().filter(|s| s.score.is_none()).map(|s| s.skill).collect::<Vec<_>>(), [Skill::Braking, Skill::Trail]);
        assert!(model(&pb(), &recent(MIN_LAPS - 1)).is_none(), "too few laps");
    }

    #[test]
    fn letting_go_before_turn_in_is_trail_braking() {
        let mut laps = recent(6);
        for l in &mut laps {
            l.corners[3].at_turn_in = Some(0.0);
            l.corners[3].time_ms += 150.0;
        }
        let m = model(&pb(), &laps).unwrap();
        assert_eq!(m.corners[3].cause, Skill::Trail);
        assert!(m.corners[3].text.contains("still had 20 %"), "{}", m.corners[3].text);
    }

    #[test]
    fn the_plan_takes_the_biggest_losses_first() {
        let m = model(&pb(), &recent(9)).unwrap();
        let p = build_plan(&m, who(), 1_796_316_800_000);
        let keys: Vec<&str> = p.drills.iter().map(|d| d.key.as_str()).collect();
        // T4 loses only the spread (0.04 s median): under LOSS_MIN_S. Laps 600–1400 ms off: consistency is fine.
        assert_eq!(keys, ["brake_point-1", "min_speed-2", "throttle-3"]);
        assert_eq!(p.drills[0].how, "Brake 108 m before the apex (±5 m), lose under 0.20 s to your PB lap through T1.");
        assert_eq!(p.drills[1].how, "At least 81 km/h at the slowest point, lose under 0.15 s to your PB lap through T2.");
        assert_eq!(p.drills[0].why, "You brake 15 m earlier into T1 than on your PB lap; 0.34 s a lap.");
        assert!(p.drills.len() >= MIN_DRILLS && p.drills.len() <= MAX_DRILLS);
        assert_eq!(p.week_ms, week_of(p.created_ms));
    }

    #[test]
    fn a_weak_consistency_adds_a_run_and_corner_time_fills_up() {
        let mut laps = recent(9);
        for (i, l) in laps.iter_mut().enumerate() {
            l.lap_ms = 60_000 + i as i32 * 600;
            // Every corner as the PB but slower: no named cause.
            for c in &mut l.corners {
                c.brake_m = Some(match c.n { 1 => 100.0, 2 => 80.0, 3 => 60.0, _ => 50.0 });
                c.min_kmh = match c.n { 1 => 70.0, 2 => 85.0, 3 => 90.0, _ => 100.0 };
                c.full_m = Some(match c.n { 1 | 3 => 30.0, _ => 20.0 });
            }
        }
        let m = model(&pb(), &laps).unwrap();
        assert!(m.corners.iter().all(|c| c.cause == Skill::Corners));
        let p = build_plan(&m, who(), 0);
        let keys: Vec<&str> = p.drills.iter().map(|d| d.key.as_str()).collect();
        assert_eq!(keys, ["corner_time-1", "corner_time-2", "consistency"]);
        let Drill::Consistency { target_ms, .. } = p.drills[2].drill else { panic!() };
        assert_eq!(target_ms, 60_600);
    }

    #[test]
    fn a_lap_is_scored_against_a_drill() {
        let m = model(&pb(), &recent(9)).unwrap();
        let d = drill_for(&m.corners[0]);
        let mut lap = recent(1).remove(0);
        // As driven: 7 m off the target (2 past the tolerance), +0.30 s: fails.
        let s = score_lap(&d, &lap).unwrap();
        assert!(!s.pass && s.score == 75, "{s:?}");
        assert_eq!(s.note, "brake 115 m, +0.30 s");
        // On the point and quicker: passes with full marks.
        lap.corners[0].brake_m = Some(104.0);
        lap.corners[0].time_ms = 8100.0;
        let s = score_lap(&d, &lap).unwrap();
        assert!(s.pass && s.score == 100, "{s:?}");
        // On the point but slow: half marks for the time.
        lap.corners[0].time_ms = 8400.0;
        let s = score_lap(&d, &lap).unwrap();
        assert!(!s.pass && s.score == 50, "{s:?}");
        // No pass through the corner: not scored.
        lap.corners.remove(0);
        assert!(score_lap(&d, &lap).is_none());
        // Full throttle before the apex (a long corner), and some coasting allowed where the PB lap coasted too.
        let t = Drill::Throttle { n: 1, target_m: -80.0, max_coast_s: 0.8, max_loss_s: 0.1, ref_ms: 8000.0 };
        assert_eq!(t.how(), "Full throttle by 75 m before the apex, at most 0.8 s off both pedals, lose under 0.10 s to your PB lap through T1.");
        let mut c = cr(1, 8050.0, 100.0, 0.2, 70.0, -78.0);
        c.coast_s = 0.7;
        assert_eq!(score_pass(&t, &c).map(|s| s.1), Some(true));
        c.coast_s = 1.2;
        assert_eq!(score_pass(&t, &c).map(|s| s.1), Some(false));
        // Consistency: an invalid lap never passes.
        let c = Drill::Consistency { target_ms: 60_600, pct: 1.0 };
        let mut l = pb();
        assert!(score_lap(&c, &l).unwrap().pass);
        l.valid = false;
        assert!(!score_lap(&c, &l).unwrap().pass);
    }

    #[test]
    fn a_drill_is_done_after_seven_passes() {
        let d = Drill::Consistency { target_ms: 60_600, pct: 1.0 };
        let laps: Vec<LapRead> = (0..10).map(|i| LapRead { lap_id: i, lap_ms: if i < 7 { 60_500 } else { 62_000 }, valid: true, corners: vec![] }).collect();
        let r = result(&d, &laps).unwrap();
        assert_eq!((r.laps, r.passed, r.done), (10, 7, true));
        let r = result(&d, &laps[1..]).unwrap();
        assert!(!r.done);
        assert!(result(&Drill::CornerTime { n: 1, target_ms: 1.0 }, &laps).is_none());
    }

    #[test]
    fn weeks_start_on_monday() {
        // 2026-12-03 is a Thursday; its Monday is 2026-11-30.
        let thu = 1_796_342_400_000; // 2026-12-03 12:00 UTC... checked below by weekday only
        let w = week_of(thu);
        assert_eq!((w / DAY_MS + 3).rem_euclid(7), 0, "a Monday");
        assert!(thu - w < 7 * DAY_MS && thu >= w);
        assert_eq!(week_of(w), w);
        assert_eq!(week_of(w - 1), w - 7 * DAY_MS);
    }

    /// A stored lap of a 2000 m track with one corner at 1000 m, braking at `brake_at` m.
    fn stored_lap(brake_at: f32, min_kmh: f32) -> (i32, Vec<Vec<f32>>) {
        let len = 2000.0;
        let apex = 1000.0;
        let mut c = vec![Vec::new(); recorder::FIELDS.len()];
        let at = |n: &str| recorder::FIELDS.iter().position(|f| *f == n).unwrap();
        let (mut t, mut m) = (0.0f32, 0.0f32);
        while m < len {
            let v = if m < brake_at || m > apex + 150.0 { 200.0 } else if m < apex { 200.0 + (min_kmh - 200.0) * (m - brake_at) / (apex - brake_at) } else { min_kmh + (200.0 - min_kmh) * (m - apex) / 150.0 };
            let brake = if m >= brake_at && m < apex - 40.0 { 0.9 } else if m >= apex - 40.0 && m < apex - 10.0 { 0.25 } else { 0.0 };
            let gas = if m >= apex + 20.0 || m < brake_at { 1.0 } else { 0.0 };
            let steer = if (apex - 50.0..apex + 40.0).contains(&m) { 0.4 } else { 0.0 };
            for (k, val) in [("t_ms", t), ("pos", m / len), ("speed_kmh", v), ("gas", gas), ("brake", brake), ("steer", steer), ("x", m), ("z", 0.0)] {
                c[at(k)].push(val);
            }
            for k in ["gear", "rpm", "y", "tyres_out"] {
                c[at(k)].push(0.0);
            }
            t += 2.0 / (v / 3.6) * 1000.0;
            m += 2.0;
        }
        (t as i32, c)
    }

    #[test]
    fn a_stored_lap_is_read_per_corner() {
        let list = vec![
            TrackCorner { n: 1, apex: 0.5, start: 0.48, end: 0.52, dir: "R", min_radius: 0.0 },
            TrackCorner { n: 2, apex: 0.9, start: 0.88, end: 0.92, dir: "L", min_radius: 0.0 },
        ];
        let zones = Zones::new(&list, 2000.0);
        assert_eq!(zones.zones.len(), 2);
        let (ms, cols) = stored_lap(880.0, 80.0);
        let r = LapRead::of(&zones, 1, ms, true, &cols);
        let c = r.corner(1).unwrap();
        assert!((c.brake_m.unwrap() - 120.0).abs() < 3.0, "{c:?}");
        assert!(c.at_turn_in.unwrap() >= 0.2, "{c:?}");
        assert!((c.min_kmh - 80.0).abs() < 1.0, "{c:?}");
        assert!((c.full_m.unwrap() - 20.0).abs() < 3.0, "{c:?}");
        // Braking later and carrying more speed is quicker through the corner.
        let (ms2, cols2) = stored_lap(910.0, 90.0);
        let r2 = LapRead::of(&zones, 2, ms2, true, &cols2);
        assert!(r2.corner(1).unwrap().time_ms < c.time_ms);
    }
}
