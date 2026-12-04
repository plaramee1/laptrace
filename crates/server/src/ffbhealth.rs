//! Wheel and force-feedback health (#309, steps 1 and 2): what the wheel,
//! pedals and force feedback are doing wrong, per car, from what laptrace
//! records. Suggestions, applying them to AC and the before/after comparison
//! (step 3) are in wheelfix.rs.
//!
//! **Signals.** All three games share AC's physics page (ac.rs), so one decoder
//! reads them all:
//! - `finalFF` @308 (after `localAngularVel[3]` @296): the force sent to the
//!   wheel, ±1 = full output. AC fills it; ACC documents it at the same offset;
//!   EVO is unknown — a lap whose `finalFF` never moves has no FFB data and the
//!   page says so. It is not in the lap sample blob: the recorder keeps a side
//!   buffer (`Point`), summarised per lap into the `lap_ffb` table this module
//!   owns.
//! - `steerAngle` @24 (-1..1 of the car's steering lock), `gas`, `brake`: in
//!   every stored lap already, so pedal and steering checks work on old laps.
//! - AC only: `Documents/Assetto Corsa/cfg/controls.ini` (read-only) for the
//!   wheel's rotation, FFB gain/filter/min force, steering filter and pedal
//!   curves.
//!
//! **Checks** (per car, over its latest player laps): FFB clipping (share of
//! driving time at full output, and where), FFB headroom, steering hitting full
//! lock (wheel rotation lower than the car's lock), brake never reaching
//! 100 %, throttle not returning to 0, brake reading above 0 at full throttle,
//! input smoothing (AC steering filter, slow brake application).

use crate::recorder;
use crate::Shared;
use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::routing::get;
use axum::{Json, Router};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, VecDeque};
use std::sync::{Mutex, OnceLock};

// ------------------------------------------------------------------ recording

/// `finalFF` in the physics page of AC, ACC and EVO.
pub const FINAL_FF: usize = 308;

/// One frame of force feedback, kept beside the lap's samples.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Point {
    pub t_ms: i32,
    pub pos: f32,
    pub ff: f32,
    pub speed_kmh: f32,
    pub x: f32,
    pub z: f32,
}

/// |finalFF| at or above this is full output: the wheel is clipping.
pub const CLIP: f32 = 0.98;
/// Frames slower than this do not count (pits, spins, the grid).
const MOVING_KMH: f32 = 20.0;
/// Shortest clipping stretch kept as a spot, and the gap that ends one.
const CLIP_MIN_MS: i32 = 60;
const CLIP_GAP_MS: i32 = 80;

/// One stretch of clipping.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Clip {
    pub pos: f32,
    pub x: f32,
    pub z: f32,
    pub ms: u32,
    pub speed_kmh: f32,
}

/// One lap's force feedback, as stored in `lap_ffb`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct LapFfb {
    /// Driving time (above 20 km/h) and the part of it at full output, ms.
    pub moving_ms: u32,
    pub clip_ms: u32,
    /// Largest |finalFF|, and the 95th percentile of it while driving.
    pub peak: f32,
    pub p95: f32,
    pub clips: Vec<Clip>,
    /// Driving time per |finalFF| bin of `HIST_STEP` (the last bin, from 0.98, is
    /// clipping), ms. Empty on laps stored before step 3.
    #[serde(default)]
    pub hist: Vec<u32>,
}

/// Width of a `LapFfb::hist` bin; `HIST_BINS` bins cover 0..1, the last one is clipping.
pub const HIST_STEP: f32 = 0.02;
pub const HIST_BINS: usize = 50;

/// A lap's FFB summary; None when `finalFF` never moved (the game does not fill it).
pub fn summarise(points: &[Point]) -> Option<LapFfb> {
    if !points.iter().any(|p| p.ff.is_finite() && p.ff.abs() > 0.001) {
        return None;
    }
    let mut out = LapFfb { hist: vec![0; HIST_BINS], ..Default::default() };
    let mut mags = Vec::new();
    let mut open: Option<(Point, i32)> = None; // first frame, last clipping t
    for w in points.windows(2) {
        let (a, b) = (w[0], w[1]);
        let dt = b.t_ms - a.t_ms;
        if !(1..=200).contains(&dt) || a.speed_kmh < MOVING_KMH || !a.ff.is_finite() {
            continue;
        }
        let m = a.ff.abs();
        out.moving_ms += dt as u32;
        out.peak = out.peak.max(m);
        mags.push(m);
        out.hist[((m / HIST_STEP) as usize).min(HIST_BINS - 1)] += dt as u32;
        if m >= CLIP {
            out.clip_ms += dt as u32;
            match &mut open {
                Some((_, last)) if a.t_ms - *last <= CLIP_GAP_MS => *last = b.t_ms,
                _ => {
                    close(&mut out.clips, open.take());
                    open = Some((a, b.t_ms));
                }
            }
        } else if open.is_some_and(|(_, last)| a.t_ms - last > CLIP_GAP_MS) {
            close(&mut out.clips, open.take());
        }
    }
    close(&mut out.clips, open);
    out.p95 = percentile(&mut mags, 0.95);
    Some(out)
}

fn close(clips: &mut Vec<Clip>, open: Option<(Point, i32)>) {
    if let Some((p, last)) = open {
        let ms = last - p.t_ms;
        if ms >= CLIP_MIN_MS {
            clips.push(Clip { pos: p.pos, x: p.x, z: p.z, ms: ms as u32, speed_kmh: p.speed_kmh });
        }
    }
}

fn pending() -> &'static Mutex<VecDeque<(i32, i32, LapFfb)>> {
    static P: OnceLock<Mutex<VecDeque<(i32, i32, LapFfb)>>> = OnceLock::new();
    P.get_or_init(Mutex::default)
}

/// The recorder finished a lap: park its FFB until the writer stores the lap.
pub fn finished(lap_number: i32, lap_ms: i32, points: &[Point]) {
    if let Some(s) = summarise(points) {
        let mut q = pending().lock().unwrap();
        q.push_back((lap_number, lap_ms, s));
        while q.len() > 8 {
            q.pop_front();
        }
    }
}

fn ensure(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch("CREATE TABLE IF NOT EXISTS lap_ffb (lap_id INTEGER PRIMARY KEY, data TEXT NOT NULL)")
}

/// The writer stored lap `id`: save the FFB the recorder parked for it.
pub fn stored(conn: &Connection, id: i64, lap_number: i32, lap_ms: i32) {
    let s = {
        let mut q = pending().lock().unwrap();
        let Some(i) = q.iter().position(|(n, ms, _)| *n == lap_number && *ms == lap_ms) else { return };
        q.remove(i).map(|(_, _, s)| s)
    };
    let Some(s) = s else { return };
    let r = ensure(conn).and_then(|_| {
        conn.execute("INSERT OR REPLACE INTO lap_ffb (lap_id, data) VALUES (?1, ?2)", params![id, serde_json::to_string(&s).unwrap_or_default()])
    });
    if let Err(e) = r {
        eprintln!("laptrace-server: could not store the lap's FFB: {e}");
    }
}

fn has_ffb_table(conn: &Connection) -> bool {
    conn.query_row("SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'lap_ffb'", [], |_| Ok(())).optional().ok().flatten().is_some()
}

// ------------------------------------------------------------------ pedals and steering (stored laps)

/// |steer| at or above this is full lock.
pub const FULL_LOCK: f32 = 0.99;

/// What one stored lap says about the pedals and the steering.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct LapInputs {
    pub brake_max: f32,
    /// Lowest throttle while driving (2nd percentile, so one glitch does not count).
    pub gas_floor: f32,
    /// Median brake while at full throttle (None: never at full throttle).
    pub brake_at_full_gas: Option<f32>,
    /// Frames driving, and of them at full steering lock.
    pub moving: u32,
    pub lock_frames: u32,
    /// Largest |steer| while driving.
    pub steer_peak: f32,
    /// Median time from 10 % to 80 % brake, over the lap's brake applications.
    pub brake_rise_ms: Option<f32>,
    /// Where the steering hit full lock (one spot per stretch).
    #[serde(skip)]
    pub lock_spots: Vec<(f32, f32, f32)>,
}

fn percentile(v: &mut [f32], q: f32) -> f32 {
    if v.is_empty() {
        return 0.0;
    }
    v.sort_by(|a, b| a.total_cmp(b));
    v[((v.len() - 1) as f32 * q).round() as usize]
}

fn median(v: &mut [f32]) -> Option<f32> {
    (!v.is_empty()).then(|| percentile(v, 0.5))
}

/// Pedal and steering figures of one lap (columns in `recorder::FIELDS` order).
pub fn lap_inputs(cols: &[Vec<f32>]) -> Option<LapInputs> {
    let col = |name: &str| recorder::FIELDS.iter().position(|f| *f == name).and_then(|i| cols.get(i));
    let (t, pos, speed, gas, brake, steer, x, z) = (col("t_ms")?, col("pos")?, col("speed_kmh")?, col("gas")?, col("brake")?, col("steer")?, col("x")?, col("z")?);
    let n = t.len();
    let moving: Vec<usize> = (0..n).filter(|&i| speed[i] > MOVING_KMH).collect();
    if moving.len() < 50 {
        return None;
    }
    let mut out = LapInputs { moving: moving.len() as u32, ..Default::default() };
    let mut gas_moving: Vec<f32> = moving.iter().map(|&i| gas[i]).collect();
    out.gas_floor = percentile(&mut gas_moving, 0.02);
    out.brake_max = brake.iter().copied().fold(0.0, f32::max);
    let mut at_full: Vec<f32> = moving.iter().filter(|&&i| gas[i] > 0.95).map(|&i| brake[i]).collect();
    out.brake_at_full_gas = median(&mut at_full);
    let mut in_lock = false;
    for &i in &moving {
        let s = steer[i].abs();
        out.steer_peak = out.steer_peak.max(s);
        let locked = s >= FULL_LOCK;
        if locked {
            out.lock_frames += 1;
            if !in_lock {
                out.lock_spots.push((pos[i], x[i], z[i]));
            }
        }
        in_lock = locked;
    }
    // Brake applications: 10 % → 80 % without letting go in between.
    let mut rises = Vec::new();
    let mut i = 1;
    while i < n {
        if brake[i - 1] < 0.1 && brake[i] >= 0.1 {
            let t0 = t[i];
            let mut j = i;
            while j < n && brake[j] < 0.8 && brake[j] >= 0.05 && t[j] - t0 < 1500.0 {
                j += 1;
            }
            if j < n && brake[j] >= 0.8 {
                rises.push(t[j] - t0);
            }
            i = j.max(i + 1);
        } else {
            i += 1;
        }
    }
    out.brake_rise_ms = median(&mut rises);
    Some(out)
}

// ------------------------------------------------------------------ AC controls.ini

/// The wheel settings AC uses (Documents/Assetto Corsa/cfg/controls.ini).
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct AcControls {
    pub input: String,
    /// Wheel rotation, degrees lock to lock.
    pub lock: Option<f32>,
    pub ff_gain: Option<f32>,
    pub filter_ff: Option<f32>,
    pub min_ff: Option<f32>,
    pub steer_filter: Option<f32>,
    pub steer_gamma: Option<f32>,
    pub brake_gamma: Option<f32>,
    pub throttle_gamma: Option<f32>,
}

pub fn parse_controls(text: &str) -> AcControls {
    let ini = crate::aclaunch::Ini::parse(text);
    let f = |s: &str, k: &str| ini.get(s, k).and_then(|v| v.trim().parse::<f32>().ok());
    AcControls {
        input: ini.get("HEADER", "INPUT_METHOD").unwrap_or("").trim().to_string(),
        lock: f("STEER", "LOCK"),
        ff_gain: f("STEER", "FF_GAIN"),
        filter_ff: f("STEER", "FILTER_FF"),
        min_ff: f("FF_TWEAKS", "MIN_FF"),
        steer_filter: f("STEER", "STEER_FILTER"),
        steer_gamma: f("STEER", "STEER_GAMMA"),
        brake_gamma: f("BRAKES", "GAMMA"),
        throttle_gamma: f("THROTTLE", "GAMMA"),
    }
}

fn ac_controls(app: &Shared) -> Option<AcControls> {
    let docs = crate::aclaunch::Dirs::new(app).docs?;
    let text = std::fs::read(docs.join("cfg/controls.ini")).ok()?;
    Some(parse_controls(&String::from_utf8_lossy(&text)))
}

// ------------------------------------------------------------------ verdicts

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    /// A problem worth fixing.
    Warn,
    /// Worth knowing, maybe nothing.
    Info,
    Ok,
    /// Not enough data to tell.
    None,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Finding {
    /// clipping | ffb_strength | rotation | brake_range | throttle_zero | brake_drag | smoothing
    pub key: &'static str,
    pub level: Level,
    pub title: String,
    pub detail: String,
}

fn find(key: &'static str, level: Level, title: impl Into<String>, detail: impl Into<String>) -> Finding {
    Finding { key, level, title: title.into(), detail: detail.into() }
}

/// Clipping above this share of driving time is a problem; above `CLIP_SOME`, worth knowing.
pub const CLIP_WARN: f32 = 0.03;
pub const CLIP_SOME: f32 = 0.005;

fn pct(v: f32) -> String {
    let p = v * 100.0;
    if p > 0.0 && p < 1.0 {
        format!("{p:.1} %")
    } else {
        format!("{p:.0} %")
    }
}

/// Every check for one car. `ac` is AC's controls.ini when the car is an AC car.
pub fn verdicts(laps: &[LapInputs], ffb: &[LapFfb], ac: Option<&AcControls>) -> Vec<Finding> {
    let mut out = Vec::new();
    // Force feedback.
    let moving: u32 = ffb.iter().map(|f| f.moving_ms).sum();
    if ffb.is_empty() || moving == 0 {
        out.push(find("clipping", Level::None, "No force-feedback data yet", "laptrace records the game's FFB output from now on. AC sends it; ACC and EVO show here if the game fills it."));
    } else {
        let clip: u32 = ffb.iter().map(|f| f.clip_ms).sum();
        let share = clip as f32 / moving as f32;
        let laps_n = ffb.len();
        let per_lap = clip as f32 / laps_n as f32 / 1000.0;
        let detail = format!("{} of driving time at full force, {per_lap:.1} s a lap ({laps_n} lap{}).", pct(share), if laps_n == 1 { "" } else { "s" });
        out.push(if share >= CLIP_WARN {
            find("clipping", Level::Warn, "FFB clipping", format!("{detail} Detail is lost where it clips: see the map."))
        } else if share >= CLIP_SOME {
            find("clipping", Level::Info, "Some FFB clipping", detail)
        } else {
            find("clipping", Level::Ok, "No FFB clipping", detail)
        });
        let mut p95: Vec<f32> = ffb.iter().map(|f| f.p95).collect();
        let p95 = median(&mut p95).unwrap_or(0.0);
        if p95 < 0.4 && share < CLIP_SOME {
            out.push(find("ffb_strength", Level::Info, "FFB is light", format!("Forces stay under {} of the wheel's output most of the time: there is room for more gain.", pct(p95))));
        }
    }
    if laps.is_empty() {
        out.push(find("pedals", Level::None, "No laps to check the pedals and steering", "Drive a few laps of this car."));
        return out;
    }
    let n = laps.len();
    let most = |count: usize| count * 2 > n;
    // Steering lock.
    let lock: u32 = laps.iter().map(|l| l.lock_frames).sum();
    let mov: u32 = laps.iter().map(|l| l.moving).sum();
    let lock_share = lock as f32 / mov.max(1) as f32;
    let mut peaks: Vec<f32> = laps.iter().map(|l| l.steer_peak).collect();
    let peak = median(&mut peaks).unwrap_or(0.0);
    let rot = ac.and_then(|c| c.lock).map(|d| format!(" Wheel rotation in AC: {d:.0}°.")).unwrap_or_default();
    out.push(if lock_share >= 0.005 {
        find("rotation", Level::Warn, "Steering hits full lock", format!("Full lock {} of the time while driving: the wheel's rotation is probably smaller than the car's, so the car runs out of lock before the wheel does.{rot}", pct(lock_share)))
    } else if peak < 0.12 {
        find("rotation", Level::Info, "Very little steering used", format!("Typical peak is {} of the car's lock: the wheel's rotation may be much larger than the car's (slow steering).{rot}", pct(peak)))
    } else {
        find("rotation", Level::Ok, "Steering range fine", format!("Never at full lock; typical peak {} of the car's lock.{rot}", pct(peak)))
    });
    // Brake range.
    let best = laps.iter().map(|l| l.brake_max).fold(0.0, f32::max);
    let mut maxes: Vec<f32> = laps.iter().map(|l| l.brake_max).collect();
    let typical = median(&mut maxes).unwrap_or(0.0);
    let curve = ac.and_then(|c| c.brake_gamma).filter(|g| (g - 1.0).abs() > 0.01).map(|g| format!(" AC brake gamma is {g}.")).unwrap_or_default();
    out.push(if best < 0.05 {
        find("brake_range", Level::None, "No braking on these laps", "")
    } else if best < 0.97 {
        find("brake_range", Level::Warn, "Brake never reaches 100 %", format!("The most it read was {}. Recalibrate the pedal, or lower its maximum, so a full stamp reads 100 %.{curve}", pct(best)))
    } else if typical < 0.9 {
        find("brake_range", Level::Info, "Brake rarely reaches 100 %", format!("It can reach 100 %, but a typical lap peaks at {}.{curve}", pct(typical)))
    } else {
        find("brake_range", Level::Ok, "Brake reaches 100 %", format!("Typical lap peak {}.{curve}", pct(typical)))
    });
    // Throttle back to zero.
    let stuck = laps.iter().filter(|l| l.gas_floor > 0.02).count();
    let mut floors: Vec<f32> = laps.iter().map(|l| l.gas_floor).collect();
    let floor = median(&mut floors).unwrap_or(0.0);
    out.push(if most(stuck) {
        find("throttle_zero", Level::Warn, "Throttle does not return to 0", format!("Off the pedal it still reads {}. Add a small dead zone at the bottom of the throttle.", pct(floor)))
    } else {
        find("throttle_zero", Level::Ok, "Throttle returns to 0", "")
    });
    // Brake reading at full throttle.
    let mut drag: Vec<f32> = laps.iter().filter_map(|l| l.brake_at_full_gas).collect();
    if let Some(d) = median(&mut drag) {
        out.push(if d > 0.03 {
            find("brake_drag", Level::Warn, "Brake reads above 0 at full throttle", format!("Typically {} on the straights: a dead zone at the top of the brake, or your foot resting on it.", pct(d)))
        } else {
            find("brake_drag", Level::Ok, "Brake rests at 0", "")
        });
    }
    // Input smoothing.
    let filt = ac.and_then(|c| c.steer_filter).filter(|f| *f > 0.0);
    let mut rises: Vec<f32> = laps.iter().filter_map(|l| l.brake_rise_ms).collect();
    let rise = median(&mut rises);
    out.push(if let Some(f) = filt {
        find("smoothing", Level::Warn, "Steering filter on", format!("AC's steering filter is {f}: it delays the steering. 0 is right for a wheel."))
    } else if let Some(r) = rise.filter(|r| *r > 350.0) {
        find("smoothing", Level::Info, "Slow brake application", format!("10 → 80 % brake takes {r:.0} ms on a typical stop. If you press faster than that, check for pedal smoothing in the wheel software.{curve}"))
    } else {
        find("smoothing", Level::Ok, "No input smoothing seen", rise.map(|r| format!("10 → 80 % brake in {r:.0} ms.")).unwrap_or_default())
    });
    out
}

// ------------------------------------------------------------------ data

pub(crate) struct Lap {
    pub(crate) id: i64,
    pub(crate) game: String,
    pub(crate) track: String,
    pub(crate) layout: String,
    pub(crate) car: String,
    pub(crate) blob: Vec<u8>,
    pub(crate) ffb: Option<LapFfb>,
}

/// Laps checked per car (the newest).
pub(crate) const LAPS_PER_CAR: usize = 30;

pub(crate) fn player_laps(conn: &Connection, filter: Option<(&str, &str)>) -> rusqlite::Result<Vec<Lap>> {
    let ffb = has_ffb_table(conn);
    let sql = format!(
        "SELECT l.game, l.track, l.layout, l.car, l.samples, {}, l.id FROM laps l {} WHERE l.source = 'player' AND l.excluded = 0 AND l.kind != 'partial' {} ORDER BY l.id DESC",
        if ffb { "f.data" } else { "NULL" },
        if ffb { "LEFT JOIN lap_ffb f ON f.lap_id = l.id" } else { "" },
        if filter.is_some() { "AND l.game = ?1 AND l.car = ?2" } else { "" },
    );
    let mut st = conn.prepare(&sql)?;
    let map = |r: &rusqlite::Row| {
        Ok(Lap {
            game: r.get(0)?,
            track: r.get(1)?,
            layout: r.get(2)?,
            car: r.get(3)?,
            blob: r.get(4)?,
            ffb: r.get::<_, Option<String>>(5)?.and_then(|s| serde_json::from_str(&s).ok()),
            id: r.get(6)?,
        })
    };
    let rows = match filter {
        Some((g, c)) => st.query_map(params![g, c], map)?.collect::<rusqlite::Result<Vec<_>>>()?,
        None => st.query_map([], map)?.collect::<rusqlite::Result<Vec<_>>>()?,
    };
    Ok(rows)
}

#[derive(Clone, Debug, Serialize)]
pub struct TrackRef {
    pub track: String,
    pub layout: String,
    pub laps: usize,
}

#[derive(Clone, Debug, Serialize)]
pub struct CarHealth {
    pub game: String,
    pub car: String,
    pub laps: usize,
    pub ffb_laps: usize,
    pub findings: Vec<Finding>,
    pub tracks: Vec<TrackRef>,
    /// What to change, with the reason (wheelfix.rs).
    pub suggestions: Vec<crate::wheelfix::Suggestion>,
    /// The last change applied from here, with its laps before and after.
    pub change: Option<crate::wheelfix::Compare>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Health {
    pub cars: Vec<CarHealth>,
    /// AC's wheel settings, when controls.ini was found.
    pub ac_controls: Option<AcControls>,
}

fn health(laps: &[Lap], ac: Option<&AcControls>, fix: &crate::wheelfix::Context) -> Health {
    // Cars in order of their newest lap.
    let mut order: Vec<(String, String)> = Vec::new();
    let mut groups: BTreeMap<(String, String), Vec<&Lap>> = BTreeMap::new();
    for l in laps {
        let k = (l.game.clone(), l.car.clone());
        if !groups.contains_key(&k) {
            order.push(k.clone());
        }
        groups.entry(k).or_default().push(l);
    }
    let cars = order
        .into_iter()
        .map(|k| {
            let ls = &groups[&k];
            let mut tracks: Vec<TrackRef> = Vec::new();
            for l in ls.iter() {
                match tracks.iter_mut().find(|t| t.track == l.track && t.layout == l.layout) {
                    Some(t) => t.laps += 1,
                    None => tracks.push(TrackRef { track: l.track.clone(), layout: l.layout.clone(), laps: 1 }),
                }
            }
            let recent = &ls[..ls.len().min(LAPS_PER_CAR)];
            let inputs: Vec<LapInputs> = recent.iter().filter_map(|l| lap_inputs(&recorder::decode_columns(&l.blob))).collect();
            let ffb: Vec<LapFfb> = ls.iter().filter_map(|l| l.ffb.clone()).take(LAPS_PER_CAR).collect();
            let mut findings = verdicts(&inputs, &ffb, ac.filter(|_| k.0 == "ac"));
            findings.sort_by_key(|f| f.level);
            let suggestions = fix.suggest(&k.0, &k.1, &inputs, &ffb);
            let change = fix.compare(&k.0, &k.1, ls);
            CarHealth { game: k.0, car: k.1, laps: ls.len(), ffb_laps: ffb.len(), findings, tracks, suggestions, change }
        })
        .collect();
    Health { cars, ac_controls: ac.cloned() }
}

// ------------------------------------------------------------------ the per-corner map

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct CornerHealth {
    pub n: u32,
    pub dir: &'static str,
    pub x: f32,
    pub z: f32,
    /// Seconds at full force per lap in this corner, and on how many laps it clipped.
    pub clip_s_per_lap: f32,
    pub clip_laps: usize,
    /// Laps on which the steering hit full lock here.
    pub lock_laps: usize,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Spot {
    /// "clip" or "lock".
    pub kind: &'static str,
    pub x: f32,
    pub z: f32,
    pub ms: u32,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Map {
    pub laps: usize,
    pub ffb_laps: usize,
    /// The newest lap's line, [x, z] (AC world: +z is down the screen).
    pub outline: Vec<[f32; 2]>,
    pub corners: Vec<CornerHealth>,
    pub spots: Vec<Spot>,
}

const OUTLINE_POINTS: usize = 600;

/// The map of one car on one track: `laps` newest first, `corners` the track's list.
pub fn map(laps: &[(Vec<Vec<f32>>, Option<LapFfb>)], corners: &crate::corners::Corners) -> Map {
    let mut m = Map { laps: laps.len(), ..Default::default() };
    let Some((first, _)) = laps.first() else { return m };
    let col = |cols: &Vec<Vec<f32>>, name: &str| recorder::FIELDS.iter().position(|f| *f == name).and_then(|i| cols.get(i).cloned()).unwrap_or_default();
    let (pos, x, z) = (col(first, "pos"), col(first, "x"), col(first, "z"));
    let step = (x.len() / OUTLINE_POINTS).max(1);
    m.outline = x.iter().zip(&z).step_by(step).map(|(a, b)| [*a, *b]).collect();
    let at = |p: f32| -> (f32, f32) {
        let i = pos
            .iter()
            .enumerate()
            .min_by(|a, b| {
                let d = |q: f32| (q - p).abs().min(1.0 - (q - p).abs());
                d(*a.1).total_cmp(&d(*b.1))
            })
            .map(|(i, _)| i)
            .unwrap_or(0);
        (x.get(i).copied().unwrap_or(0.0), z.get(i).copied().unwrap_or(0.0))
    };
    let apexes = corners.apexes();
    let mut per: BTreeMap<u32, (u32, std::collections::BTreeSet<usize>, std::collections::BTreeSet<usize>)> = BTreeMap::new();
    for (li, (cols, ffb)) in laps.iter().enumerate() {
        if let Some(f) = ffb {
            m.ffb_laps += 1;
            for c in &f.clips {
                m.spots.push(Spot { kind: "clip", x: c.x, z: c.z, ms: c.ms });
                if let Some(n) = crate::corners::number(&apexes, c.pos) {
                    let e = per.entry(n).or_default();
                    e.0 += c.ms;
                    e.1.insert(li);
                }
            }
        }
        if let Some(inp) = lap_inputs(cols) {
            for &(p, sx, sz) in &inp.lock_spots {
                m.spots.push(Spot { kind: "lock", x: sx, z: sz, ms: 0 });
                if let Some(n) = crate::corners::number(&apexes, p) {
                    per.entry(n).or_default().2.insert(li);
                }
            }
        }
    }
    let ffb_laps = m.ffb_laps.max(1) as f32;
    m.corners = corners
        .corners
        .iter()
        .map(|c| {
            let (cx, cz) = at(c.apex);
            let e = per.get(&c.n);
            CornerHealth {
                n: c.n,
                dir: c.dir,
                x: cx,
                z: cz,
                clip_s_per_lap: e.map_or(0.0, |e| e.0 as f32 / 1000.0 / ffb_laps),
                clip_laps: e.map_or(0, |e| e.1.len()),
                lock_laps: e.map_or(0, |e| e.2.len()),
            }
        })
        .collect();
    m
}

// ------------------------------------------------------------------ HTTP

pub fn routes() -> Router<Shared> {
    Router::new().route("/api/wheel", get(health_json)).route("/api/wheel/map", get(map_json)).merge(crate::wheelfix::routes())
}

async fn health_json(State(app): State<Shared>) -> Result<Json<Health>, StatusCode> {
    let path = app.db_path.clone();
    let ac = ac_controls(&app);
    let dirs = crate::wheelfix::Dirs::new(&app);
    tokio::task::spawn_blocking(move || {
        let conn = crate::store::open(&path).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        let laps = player_laps(&conn, None).map_err(|e| {
            eprintln!("laptrace-server: wheel health: {e}");
            StatusCode::INTERNAL_SERVER_ERROR
        })?;
        let fix = crate::wheelfix::Context::load(&conn, &dirs, &laps);
        Ok(Json(health(&laps, ac.as_ref(), &fix)))
    })
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
}

#[derive(Deserialize)]
pub struct MapQuery {
    game: String,
    car: String,
    track: String,
    #[serde(default)]
    layout: String,
}

async fn map_json(State(app): State<Shared>, Query(q): Query<MapQuery>) -> Result<Json<Map>, StatusCode> {
    let path = app.db_path.clone();
    tokio::task::spawn_blocking(move || {
        let conn = crate::store::open(&path).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        let laps = player_laps(&conn, Some((&q.game, &q.car))).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        let laps: Vec<(Vec<Vec<f32>>, Option<LapFfb>)> = laps
            .into_iter()
            .filter(|l| l.track == q.track && l.layout == q.layout)
            .take(LAPS_PER_CAR)
            .map(|l| (recorder::decode_columns(&l.blob), l.ffb))
            .collect();
        let corners = crate::corners::for_track(&conn, &q.game, &q.track, &q.layout);
        Ok(Json(map(&laps, &corners)))
    })
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pt(t: i32, ff: f32) -> Point {
        Point { t_ms: t, pos: t as f32 / 100_000.0, ff, speed_kmh: 120.0, x: t as f32, z: 0.0 }
    }

    #[test]
    fn no_signal_is_no_data() {
        let pts: Vec<Point> = (0..500).map(|i| pt(i * 10, 0.0)).collect();
        assert!(summarise(&pts).is_none());
    }

    #[test]
    fn clipping_stretches_are_measured_and_located() {
        // 10 s at 100 Hz: 0.5 s at full force from 2 s, a 30 ms blip at 6 s.
        let pts: Vec<Point> = (0..1000)
            .map(|i| {
                let t = i * 10;
                let ff = if (2000..2500).contains(&t) { -1.0 } else if (6000..6030).contains(&t) { 0.99 } else { 0.5 };
                pt(t, ff)
            })
            .collect();
        let s = summarise(&pts).unwrap();
        assert_eq!(s.moving_ms, 9990);
        assert_eq!(s.clip_ms, 530);
        assert_eq!(s.clips.len(), 1, "the 30 ms blip is too short to be a spot");
        assert_eq!(s.clips[0].ms, 500);
        assert_eq!(s.clips[0].x, 2000.0);
        assert!(s.p95 > 0.9, "5 % of the frames clip");
        assert_eq!(s.peak, 1.0);
    }

    #[test]
    fn slow_frames_do_not_count() {
        let mut pts: Vec<Point> = (0..200).map(|i| pt(i * 10, 1.0)).collect();
        pts.iter_mut().for_each(|p| p.speed_kmh = 5.0);
        let s = summarise(&pts).unwrap();
        assert_eq!((s.moving_ms, s.clip_ms), (0, 0));
    }

    #[test]
    fn parked_ffb_is_saved_with_its_lap() {
        let conn = Connection::open_in_memory().unwrap();
        let pts: Vec<Point> = (0..300).map(|i| pt(i * 10, if i > 100 && i < 150 { 1.0 } else { 0.3 })).collect();
        finished(7777, 91_234, &pts);
        stored(&conn, 42, 7777, 91_000); // another lap: nothing saved
        assert!(!has_ffb_table(&conn) || conn.query_row("SELECT count(*) FROM lap_ffb", [], |r| r.get::<_, i64>(0)).unwrap() == 0);
        stored(&conn, 42, 7777, 91_234);
        let data: String = conn.query_row("SELECT data FROM lap_ffb WHERE lap_id = 42", [], |r| r.get(0)).unwrap();
        let f: LapFfb = serde_json::from_str(&data).unwrap();
        assert_eq!(f.clip_ms, 490);
        assert_eq!(f.clips.len(), 1);
    }

    /// A synthetic lap: 60 s at 100 Hz with two stops and a bend.
    fn cols(f: impl Fn(f32) -> (f32, f32, f32)) -> Vec<Vec<f32>> {
        let mut c = vec![Vec::new(); recorder::FIELDS.len()];
        for i in 0..6000 {
            let t = i as f32 * 10.0;
            let (gas, brake, steer) = f(t);
            let v = [t, i as f32 / 6000.0, 150.0, gas, brake, steer, 4.0, 7000.0, i as f32, 0.0, 0.0, 0.0];
            for (k, x) in v.into_iter().enumerate() {
                c[k].push(x);
            }
        }
        c
    }

    /// Stops at 10 s and 40 s: brake ramps 0 → `max` over `ramp_ms`, held 1 s.
    fn driver(max: f32, ramp_ms: f32, gas_floor: f32, rest_brake: f32, steer_peak: f32) -> impl Fn(f32) -> (f32, f32, f32) {
        move |t| {
            for s in [10_000.0, 40_000.0] {
                if t >= s && t < s + ramp_ms + 1000.0 {
                    return (gas_floor, (max * (t - s) / ramp_ms).min(max), 0.0);
                }
            }
            let steer = if (20_000.0..22_000.0).contains(&t) { steer_peak } else { 0.02 };
            (if t % 15_000.0 < 5_000.0 { 1.0 } else { 0.6 }, rest_brake, steer)
        }
    }

    fn level(f: &[Finding], key: &str) -> Level {
        f.iter().find(|x| x.key == key).map(|x| x.level).unwrap_or_else(|| panic!("no {key}"))
    }

    #[test]
    fn healthy_inputs_pass() {
        let l = lap_inputs(&cols(driver(1.0, 150.0, 0.0, 0.0, 0.4))).unwrap();
        assert_eq!(l.brake_max, 1.0);
        assert_eq!(l.gas_floor, 0.0);
        assert_eq!(l.lock_frames, 0);
        assert!(l.brake_rise_ms.unwrap() < 150.0);
        let f = verdicts(&[l.clone(), l.clone(), l], &[], None);
        for k in ["rotation", "brake_range", "throttle_zero", "brake_drag", "smoothing"] {
            assert_eq!(level(&f, k), Level::Ok, "{k}: {f:?}");
        }
        assert_eq!(level(&f, "clipping"), Level::None);
    }

    #[test]
    fn pedal_and_steering_problems_are_found() {
        let l = lap_inputs(&cols(driver(0.85, 600.0, 0.04, 0.06, 1.0))).unwrap();
        assert!(l.lock_frames > 100);
        assert_eq!(l.lock_spots.len(), 1);
        let f = verdicts(&[l.clone(), l], &[], None);
        assert_eq!(level(&f, "rotation"), Level::Warn);
        assert_eq!(level(&f, "brake_range"), Level::Warn);
        assert!(f.iter().any(|x| x.title.contains("never reaches") && x.detail.contains("85 %")), "{f:?}");
        assert_eq!(level(&f, "throttle_zero"), Level::Warn);
        assert_eq!(level(&f, "brake_drag"), Level::Warn);
        assert_eq!(level(&f, "smoothing"), Level::Info, "600 ms to 80 % is slow");
        let none = lap_inputs(&cols(|_| (1.0, 0.0, 0.1))).unwrap();
        assert_eq!(level(&verdicts(&[none], &[], None), "brake_range"), Level::None, "no braking is no data, not a bad pedal");
    }

    #[test]
    fn ac_steering_filter_is_smoothing() {
        let l = lap_inputs(&cols(driver(1.0, 150.0, 0.0, 0.0, 0.4))).unwrap();
        let ac = parse_controls("[HEADER]\nINPUT_METHOD=WHEEL\n[STEER]\nLOCK=900\nSTEER_FILTER=0.6\nFF_GAIN=0.85\n[BRAKES]\nGAMMA=2.4\n[FF_TWEAKS]\nMIN_FF=0.05\n");
        assert_eq!((ac.lock, ac.steer_filter, ac.brake_gamma, ac.min_ff), (Some(900.0), Some(0.6), Some(2.4), Some(0.05)));
        let f = verdicts(&[l], &[], Some(&ac));
        assert_eq!(level(&f, "smoothing"), Level::Warn);
        assert!(f.iter().any(|x| x.key == "rotation" && x.detail.contains("900°")));
    }

    #[test]
    fn clipping_levels() {
        let lap = |clip: u32| LapFfb { moving_ms: 100_000, clip_ms: clip, peak: 1.0, p95: 0.8, clips: vec![], hist: vec![] };
        assert_eq!(level(&verdicts(&[], &[lap(5_000)], None), "clipping"), Level::Warn);
        assert_eq!(level(&verdicts(&[], &[lap(1_000)], None), "clipping"), Level::Info);
        assert_eq!(level(&verdicts(&[], &[lap(100)], None), "clipping"), Level::Ok);
        let light = LapFfb { moving_ms: 100_000, clip_ms: 0, peak: 0.5, p95: 0.3, clips: vec![], hist: vec![] };
        assert_eq!(level(&verdicts(&[], &[light], None), "ffb_strength"), Level::Info);
    }

    #[test]
    fn map_puts_clips_and_full_lock_in_their_corners() {
        use crate::corners::{Corners, TrackCorner};
        let c = cols(driver(1.0, 150.0, 0.0, 0.0, 1.0)); // full lock 20–22 s (pos ≈ 0.35)
        let ffb = LapFfb { moving_ms: 60_000, clip_ms: 400, peak: 1.0, p95: 0.7, clips: vec![Clip { pos: 0.7, x: 4200.0, z: 0.0, ms: 400, speed_kmh: 120.0 }], hist: vec![] };
        let corners = Corners {
            source: "lap",
            corners: vec![
                TrackCorner { n: 1, apex: 0.35, start: 0.3, end: 0.4, dir: "L", min_radius: 0.0 },
                TrackCorner { n: 2, apex: 0.7, start: 0.65, end: 0.75, dir: "R", min_radius: 0.0 },
            ],
        };
        let m = map(&[(c.clone(), Some(ffb)), (c, None)], &corners);
        assert_eq!((m.laps, m.ffb_laps), (2, 1));
        assert!(m.outline.len() <= OUTLINE_POINTS + 1 && m.outline.len() > 100);
        assert_eq!(m.corners[0].lock_laps, 2);
        assert_eq!(m.corners[0].clip_laps, 0);
        assert_eq!(m.corners[1].clip_laps, 1);
        assert!((m.corners[1].clip_s_per_lap - 0.4).abs() < 1e-6);
        assert_eq!(m.corners[1].x, 4200.0);
        assert_eq!(m.spots.iter().filter(|s| s.kind == "lock").count(), 2);
    }
}
