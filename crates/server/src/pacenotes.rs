//! Pace notes for AC Rally stages (#76), generated from the player's best run.
//!
//! The best run's route (x, y, z by distance along the stage) is resampled
//! every `STEP_M` metres. Then:
//!
//! - **Corners**: the heading's rate of change is the curvature (AC's world is
//!   left-handed, x right, +z down the map, so a growing `atan2(dx, dz)` turns
//!   left). A corner is a stretch tighter than `MAX_RADIUS_M`, one direction,
//!   turning at least `MIN_ANGLE_DEG`. Its severity comes from its tightest
//!   radius, on this scale (1 = slowest, 6 = nearly flat):
//!
//!   | severity | tightest radius |
//!   |----------|-----------------|
//!   | 1        | under 20 m      |
//!   | 2        | 20–35 m         |
//!   | 3        | 35–55 m         |
//!   | 4        | 55–85 m         |
//!   | 5        | 85–130 m        |
//!   | 6        | 130–200 m       |
//!
//!   A 1 turning 140° or more is a hairpin. "long" for a 3 or faster turning
//!   110° or more; "tightens" / "opens" when the tightest point is in the last /
//!   first third and the other end is half as wide again.
//! - **Crests and jumps**: where the road falls away, the car goes light when
//!   v² × (vertical curvature) nears g. At the best run's speed, above
//!   `CREST_LIFT` m/s² it is a crest, above `JUMP_LIFT` a jump. One inside a
//!   corner becomes "over crest" on that corner.
//! - **Caution**: on a corner of 3 or faster where, on at least half of the
//!   player's runs of the stage, the speed fell by `CAUTION_DROP` or more from
//!   the entry AND to under `CAUTION_VS_GRIP` of what the radius allows at that
//!   run's own cornering grip (every tight corner drops a lot from entry; the
//!   radius check keeps only the ones slower than they look).
//! - **Distances**: from the end of a note to the start of the next, rounded to
//!   a call (30, 50, 70, 100, 150...); closer than `INTO_M` is "into".
//!
//! The list is editable on the Stages page; an edited list is kept per stage in
//! the settings table (key `pacenotes|track|layout`) and replaces the generated
//! one until reset. The co-driver (crate::codriver) reads notes by `at_m`.

use crate::{recorder, rallystage, store, Shared};
use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::routing::get;
use axum::{Json, Router};
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use std::f32::consts::PI;
use std::sync::atomic::{AtomicU64, Ordering};

pub const STEP_M: f32 = 5.0;
/// Heading is differenced over ±this many steps (±10 m).
const HEADING_WIN: usize = 2;
/// Tightest radius (m) of each severity, 1..6; wider is not a corner.
pub const SEVERITY_R: [f32; 6] = [20.0, 35.0, 55.0, 85.0, 130.0, 200.0];
pub const MAX_RADIUS_M: f32 = 200.0;
const MIN_ANGLE_DEG: f32 = 20.0;
/// Two same-way pieces closer than this are one corner.
const MERGE_GAP_M: f32 = 15.0;
const HAIRPIN_DEG: f32 = 140.0;
const LONG_DEG: f32 = 110.0;
/// v² × vertical curvature (m/s²) at which a crest / a jump is called.
pub const CREST_LIFT: f32 = 5.0;
pub const JUMP_LIFT: f32 = 9.0;
/// Vertical curvature over ±this many steps (±10 m).
const VERT_WIN: usize = 2;
pub const INTO_M: f32 = 30.0;
pub const CAUTION_DROP: f32 = 0.35;
pub const CAUTION_VS_GRIP: f32 = 0.8;
/// Calls a distance is rounded to.
const CALL_M: [u32; 14] = [30, 50, 70, 100, 150, 200, 250, 300, 400, 500, 600, 800, 1000, 1500];
/// Route points sent to the page, every this many metres.
const ROUTE_STEP_M: f32 = 10.0;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Note {
    /// Where the corner starts or the crest tops, metres from the start.
    pub at_m: f32,
    /// The call as shown and said ("left 4 long, 100").
    pub text: String,
    /// "corner", "crest", "jump", or "note" (added by hand).
    #[serde(default = "note_kind")]
    pub kind: String,
    /// Generated details (not kept for an edited list).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<Detail>,
}

fn note_kind() -> String {
    "note".into()
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Detail {
    pub end_m: f32,
    /// "left" / "right" for corners.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dir: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub severity: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub radius_m: Option<f32>,
    pub angle_deg: f32,
    pub mods: Vec<String>,
    pub caution: bool,
    pub into: bool,
    /// The rounded distance called after the note, if any.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dist_m: Option<u32>,
}

/// One run's columns as stored (recorder::FIELDS).
pub struct RunCols {
    pub pos: Vec<f32>,
    pub x: Vec<f32>,
    pub y: Vec<f32>,
    pub z: Vec<f32>,
    pub speed_kmh: Vec<f32>,
}

impl RunCols {
    pub fn from_blob(blob: &[u8]) -> Self {
        let mut c = recorder::decode_columns(blob);
        let take = |c: &mut Vec<Vec<f32>>, i: usize| std::mem::take(&mut c[i]);
        RunCols { pos: take(&mut c, 1), speed_kmh: take(&mut c, 2), x: take(&mut c, 8), y: take(&mut c, 9), z: take(&mut c, 10) }
    }
}

/// A run every `step` metres along the stage; speed in m/s.
#[derive(Clone, Debug, Default)]
pub struct Grid {
    pub x: Vec<f32>,
    pub y: Vec<f32>,
    pub z: Vec<f32>,
    pub v: Vec<f32>,
}

impl Grid {
    pub fn len(&self) -> usize {
        self.x.len()
    }
}

/// Resample a run by distance (pos × length), interpolating; samples that do
/// not move forward are skipped. Stops at the run's last sample.
pub fn resample(r: &RunCols, length_m: f32, step: f32) -> Grid {
    let n = [r.pos.len(), r.x.len(), r.y.len(), r.z.len(), r.speed_kmh.len()].into_iter().min().unwrap_or(0);
    let mut idx: Vec<usize> = Vec::with_capacity(n);
    let mut last = f32::NEG_INFINITY;
    for i in 0..n {
        let d = r.pos[i] * length_m;
        if d > last {
            idx.push(i);
            last = d;
        }
    }
    let mut g = Grid::default();
    if idx.len() < 2 || length_m <= 0.0 {
        return g;
    }
    let mut k = 0;
    let mut d = 0.0f32;
    while d <= length_m + 1e-3 {
        while k + 1 < idx.len() && r.pos[idx[k + 1]] * length_m < d {
            k += 1;
        }
        if k + 1 >= idx.len() {
            break;
        }
        let (a, b) = (idx[k], idx[k + 1]);
        let (da, db) = (r.pos[a] * length_m, r.pos[b] * length_m);
        let f = ((d - da) / (db - da)).clamp(0.0, 1.0);
        let lerp = |c: &[f32]| c[a] + f * (c[b] - c[a]);
        g.x.push(lerp(&r.x));
        g.y.push(lerp(&r.y));
        g.z.push(lerp(&r.z));
        g.v.push(lerp(&r.speed_kmh) / 3.6);
        d += step;
    }
    g
}

fn wrap(a: f32) -> f32 {
    let mut a = a % (2.0 * PI);
    if a > PI {
        a -= 2.0 * PI;
    } else if a < -PI {
        a += 2.0 * PI;
    }
    a
}

/// Signed curvature (1/m, + = left) at every grid point.
pub fn curvature(g: &Grid, step: f32) -> Vec<f32> {
    let n = g.len();
    if n < 3 {
        return vec![0.0; n];
    }
    // Unwrapped heading of each piece between two points; a piece that does not move keeps the last heading.
    let mut h = Vec::with_capacity(n - 1);
    let mut prev = 0.0f32;
    for i in 0..n - 1 {
        let (dx, dz) = (g.x[i + 1] - g.x[i], g.z[i + 1] - g.z[i]);
        let raw = if dx.hypot(dz) < 0.05 * step { prev } else { dx.atan2(dz) };
        let v = if i == 0 { raw } else { prev + wrap(raw - prev) };
        h.push(v);
        prev = v;
    }
    let m = h.len();
    (0..n)
        .map(|i| {
            let a = i.saturating_sub(HEADING_WIN).min(m - 1);
            let b = (i + HEADING_WIN - 1).min(m - 1);
            if b <= a {
                0.0
            } else {
                (h[b] - h[a]) / ((b - a) as f32 * step)
            }
        })
        .collect()
}

pub fn severity(radius_m: f32) -> Option<u8> {
    SEVERITY_R.iter().position(|&r| radius_m < r).map(|i| i as u8 + 1)
}

#[derive(Clone, Debug, PartialEq)]
pub struct Corner {
    pub start: usize,
    pub end: usize,
    pub left: bool,
    pub min_r: f32,
    pub angle_deg: f32,
    /// Grid index of the tightest point.
    pub apex: usize,
}

pub fn corners(k: &[f32], step: f32) -> Vec<Corner> {
    let thr = 1.0 / MAX_RADIUS_M;
    let mut pieces: Vec<(usize, usize, bool)> = Vec::new();
    let mut i = 0;
    while i < k.len() {
        if k[i].abs() <= thr {
            i += 1;
            continue;
        }
        let left = k[i] > 0.0;
        let s = i;
        while i < k.len() && k[i].abs() > thr && (k[i] > 0.0) == left {
            i += 1;
        }
        pieces.push((s, i - 1, left));
    }
    let gap = (MERGE_GAP_M / step).ceil() as usize;
    let mut merged: Vec<(usize, usize, bool)> = Vec::new();
    for p in pieces {
        match merged.last_mut() {
            Some(m) if m.2 == p.2 && p.0 <= m.1 + gap => m.1 = p.1,
            _ => merged.push(p),
        }
    }
    merged
        .into_iter()
        .filter_map(|(s, e, left)| {
            let angle = k[s..=e].iter().sum::<f32>() * step;
            let deg = angle.abs().to_degrees();
            if deg < MIN_ANGLE_DEG {
                return None;
            }
            let apex = (s..=e).max_by(|&a, &b| k[a].abs().total_cmp(&k[b].abs()))?;
            Some(Corner { start: s, end: e, left, min_r: 1.0 / k[apex].abs(), angle_deg: deg, apex })
        })
        .collect()
}

/// Lift (m/s²) at every point: v² × vertical curvature, + where the road falls away.
pub fn lift(g: &Grid, step: f32) -> Vec<f32> {
    let n = g.len();
    let w = VERT_WIN;
    (0..n)
        .map(|i| {
            if i < w || i + w >= n {
                return 0.0;
            }
            let kv = -(g.y[i + w] - 2.0 * g.y[i] + g.y[i - w]) / ((w as f32 * step) * (w as f32 * step));
            g.v[i] * g.v[i] * kv
        })
        .collect()
}

/// Crest tops: (grid index, is a jump), one per stretch over `CREST_LIFT`.
pub fn crests(lift: &[f32]) -> Vec<(usize, bool)> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < lift.len() {
        if lift[i] < CREST_LIFT {
            i += 1;
            continue;
        }
        let s = i;
        while i < lift.len() && lift[i] >= CREST_LIFT {
            i += 1;
        }
        let top = (s..i).max_by(|&a, &b| lift[a].total_cmp(&lift[b])).unwrap_or(s);
        out.push((top, lift[top] >= JUMP_LIFT));
    }
    out
}

/// The call nearest to a distance.
pub fn round_call(m: f32) -> u32 {
    *CALL_M.iter().min_by(|a, b| ((**a as f32) - m).abs().total_cmp(&((**b as f32) - m).abs())).unwrap()
}

/// Did this run slow much more than this corner needs? (entry drop and vs its own grip)
fn slowed(g: &Grid, c: &Corner, grip: f32, step: f32) -> Option<bool> {
    let back = (60.0 / step) as usize;
    let end = (c.end + 2).min(g.len().checked_sub(1)?);
    if c.start >= g.len() {
        return None;
    }
    let entry = g.v[c.start.saturating_sub(back)..=c.start].iter().copied().fold(0.0, f32::max);
    let min = g.v[c.start..=end].iter().copied().fold(f32::INFINITY, f32::min);
    if entry < 20.0 / 3.6 || !min.is_finite() {
        return None;
    }
    let expected = (grip * c.min_r).sqrt();
    Some(1.0 - min / entry >= CAUTION_DROP && min < CAUTION_VS_GRIP * expected)
}

/// A run's cornering grip: the median of v²/r at the tightest point of each corner.
fn grip(g: &Grid, cs: &[Corner]) -> Option<f32> {
    let mut a: Vec<f32> = cs.iter().filter(|c| c.apex < g.len()).map(|c| g.v[c.apex] * g.v[c.apex] / c.min_r).collect();
    if a.is_empty() {
        return None;
    }
    a.sort_by(f32::total_cmp);
    Some(a[a.len() / 2])
}

/// Notes from the best run, with caution from every run of the player (best included).
pub fn generate(best: &RunCols, runs: &[RunCols], length_m: f32) -> Vec<Note> {
    let g = resample(best, length_m, STEP_M);
    if g.len() < 6 {
        return Vec::new();
    }
    let k = curvature(&g, STEP_M);
    let cs = corners(&k, STEP_M);
    let lf = lift(&g, STEP_M);
    let mut tops = crests(&lf);
    let grids: Vec<Grid> = runs.iter().map(|r| resample(r, length_m, STEP_M)).collect();
    let grips: Vec<Option<f32>> = grids.iter().map(|rg| grip(rg, &cs)).collect();

    struct Raw {
        start: usize,
        end: usize,
        kind: &'static str,
        dir: Option<&'static str>,
        sev: Option<u8>,
        r: Option<f32>,
        angle: f32,
        mods: Vec<String>,
        caution: bool,
    }
    let mut raw: Vec<Raw> = Vec::new();
    for c in &cs {
        let Some(sev) = severity(c.min_r) else { continue };
        let mut mods = Vec::new();
        // Tightest radius in the first and the last third.
        let third = ((c.end - c.start) / 3).max(1);
        let r_in = |a: usize, b: usize| 1.0 / k[a..=b].iter().fold(1e-6f32, |m, v| m.max(v.abs()));
        if sev == 1 && c.angle_deg >= HAIRPIN_DEG {
            mods.push("hairpin".to_string());
        } else {
            if sev >= 3 && c.angle_deg >= LONG_DEG {
                mods.push("long".into());
            }
            if c.end - c.start >= 3 {
                let (first, last) = (r_in(c.start, c.start + third), r_in(c.end - third, c.end));
                if first > 1.5 * last {
                    mods.push("tightens".into());
                } else if last > 1.5 * first {
                    mods.push("opens".into());
                }
            }
        }
        // A crest inside the corner is part of its call.
        let inside: Vec<usize> = tops.iter().enumerate().filter(|(_, (t, _))| *t >= c.start && *t <= c.end).map(|(i, _)| i).collect();
        if let Some(&j) = inside.iter().max_by_key(|&&j| tops[j].1) {
            mods.push(if tops[j].1 { "over jump" } else { "over crest" }.into());
        }
        for j in inside.into_iter().rev() {
            tops.remove(j);
        }
        let votes: Vec<bool> = grids.iter().zip(&grips).filter_map(|(rg, gr)| slowed(rg, c, (*gr)?, STEP_M)).collect();
        let caution = sev >= 3 && !votes.is_empty() && votes.iter().filter(|&&v| v).count() * 2 >= votes.len();
        raw.push(Raw {
            start: c.start,
            end: c.end,
            kind: "corner",
            dir: Some(if c.left { "left" } else { "right" }),
            sev: Some(sev),
            r: Some(c.min_r),
            angle: c.angle_deg,
            mods,
            caution,
        });
    }
    for (t, jump) in tops {
        raw.push(Raw { start: t, end: t, kind: if jump { "jump" } else { "crest" }, dir: None, sev: None, r: None, angle: 0.0, mods: vec![], caution: false });
    }
    raw.sort_by_key(|r| r.start);

    let mut notes = Vec::with_capacity(raw.len());
    for i in 0..raw.len() {
        let r = &raw[i];
        let gap = raw.get(i + 1).map(|n| (n.start as f32 - r.end as f32) * STEP_M);
        let into = gap.is_some_and(|g| g < INTO_M);
        let dist_m = gap.filter(|_| !into).map(round_call);
        let mut words: Vec<String> = Vec::new();
        if r.caution {
            words.push("caution".into());
        }
        match r.kind {
            "corner" => {
                let hairpin = r.mods.first().is_some_and(|m| m == "hairpin");
                if hairpin {
                    words.push("hairpin".into());
                    words.push(r.dir.unwrap_or_default().into());
                } else {
                    words.push(r.dir.unwrap_or_default().into());
                    words.push(r.sev.unwrap_or(0).to_string());
                }
                words.extend(r.mods.iter().filter(|m| *m != "hairpin").cloned());
            }
            k => words.push(k.into()),
        }
        if into {
            words.push("into".into());
        }
        let mut text = words.join(" ");
        if let Some(d) = dist_m {
            text = format!("{text}, {d}");
        }
        notes.push(Note {
            at_m: r.start as f32 * STEP_M,
            text,
            kind: r.kind.into(),
            detail: Some(Detail {
                end_m: r.end as f32 * STEP_M,
                dir: r.dir.map(String::from),
                severity: r.sev,
                radius_m: r.r.map(|v| v.round()),
                angle_deg: r.angle.round(),
                mods: r.mods.clone(),
                caution: r.caution,
                into,
                dist_m,
            }),
        });
    }
    notes
}

/// What the voice says for a note's text: numbers in words, "," kept as a pause.
pub fn speech(text: &str) -> String {
    text.split_whitespace()
        .map(|w| {
            let core = w.trim_end_matches([',', '.', ';']);
            let tail = &w[core.len()..];
            match core.parse::<u32>() {
                Ok(n) => format!("{}{tail}", number_words(n)),
                Err(_) => w.to_string(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn number_words(n: u32) -> String {
    use crate::engineer::words;
    match n {
        0..=999 => words(n),
        _ if n % 1000 == 0 && n < 1_000_000 => format!("{} thousand", words(n / 1000)),
        _ if n < 1_000_000 => format!("{} thousand {}", words(n / 1000), words(n % 1000)),
        _ => n.to_string(),
    }
}

// ---------------------------------------------------------------- per stage

/// Bumped on every save or reset, so the co-driver reloads.
pub static EDITS: AtomicU64 = AtomicU64::new(0);

fn key(track: &str, layout: &str) -> String {
    format!("pacenotes|{track}|{layout}")
}

#[derive(Serialize, Deserialize)]
struct Saved {
    notes: Vec<Note>,
    run_id: Option<i64>,
    saved_at: i64,
}

#[derive(Clone, Debug, Serialize)]
pub struct StageNotes {
    pub track: String,
    pub layout: String,
    pub length_m: f32,
    /// The run the notes (and the route) come from.
    pub run_id: Option<i64>,
    pub run_ms: Option<i32>,
    /// How many of the player's runs the caution calls looked at.
    pub runs: usize,
    pub edited: bool,
    pub notes: Vec<Note>,
    /// The generated notes, so the page can show what an edit changed.
    pub generated: Vec<Note>,
    /// The best run's line, every ROUTE_STEP_M metres: [x, z].
    pub route: Vec<[f32; 2]>,
}

pub fn stage_notes(conn: &Connection, track: &str, layout: &str) -> rusqlite::Result<Option<StageNotes>> {
    let mut stmt = conn.prepare(
        "SELECT id, lap_ms, valid, track_length_m, recorded_at, samples FROM laps
          WHERE game = ?1 AND track = ?2 AND layout = ?3 AND kind = 'timed' AND excluded = 0 AND source = 'player'
          ORDER BY lap_ms, id",
    )?;
    type Row = (i64, i32, bool, f32, i64, Vec<u8>);
    let rows: Vec<Row> = stmt
        .query_map(params![rallystage::GAME, track, layout], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)))?
        .collect::<rusqlite::Result<_>>()?;
    let saved: Option<Saved> = store::setting(conn, &key(track, layout)).and_then(|s| serde_json::from_str(&s).ok());
    if rows.is_empty() && saved.is_none() {
        return Ok(None);
    }
    let length_m = rows.iter().max_by_key(|r| r.4).map_or(0.0, |r| r.3);
    let best = rows.iter().find(|r| r.2).or(rows.first());
    let cols: Vec<RunCols> = rows.iter().map(|r| RunCols::from_blob(&r.5)).collect();
    let best_k = best.and_then(|b| rows.iter().position(|r| r.0 == b.0));
    let generated = best_k.map_or_else(Vec::new, |k| generate(&cols[k], &cols, length_m));
    let route = best_k.map_or_else(Vec::new, |k| {
        let g = resample(&cols[k], length_m, ROUTE_STEP_M);
        g.x.iter().zip(&g.z).map(|(x, z)| [*x, *z]).collect()
    });
    let (edited, notes) = match saved {
        Some(s) => (true, s.notes),
        None => (false, generated.clone()),
    };
    Ok(Some(StageNotes {
        track: track.into(),
        layout: layout.into(),
        length_m,
        run_id: best.map(|b| b.0),
        run_ms: best.map(|b| b.1),
        runs: rows.len(),
        edited,
        notes,
        generated,
        route,
    }))
}

/// Keep an edited list: sorted by distance, empty texts dropped, texts trimmed to 80 characters.
pub fn save(conn: &Connection, track: &str, layout: &str, notes: Vec<Note>, run_id: Option<i64>) -> rusqlite::Result<Vec<Note>> {
    let mut notes: Vec<Note> = notes
        .into_iter()
        .filter(|n| n.at_m.is_finite() && n.at_m >= 0.0 && !n.text.trim().is_empty())
        .map(|n| Note { at_m: (n.at_m * 10.0).round() / 10.0, text: n.text.trim().chars().take(80).collect(), kind: n.kind, detail: None })
        .collect();
    notes.sort_by(|a, b| a.at_m.total_cmp(&b.at_m));
    let saved = Saved { notes: notes.clone(), run_id, saved_at: chrono_ms() };
    store::set_setting(conn, &key(track, layout), &serde_json::to_string(&saved).unwrap_or_default())?;
    EDITS.fetch_add(1, Ordering::SeqCst);
    Ok(notes)
}

pub fn reset(conn: &Connection, track: &str, layout: &str) -> rusqlite::Result<()> {
    conn.execute("DELETE FROM settings WHERE key = ?1", [key(track, layout)])?;
    EDITS.fetch_add(1, Ordering::SeqCst);
    Ok(())
}

fn chrono_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)
}

// ---------------------------------------------------------------- HTTP

#[derive(Deserialize)]
struct StageQuery {
    track: String,
    #[serde(default)]
    layout: String,
}

#[derive(Deserialize)]
struct SaveBody {
    track: String,
    #[serde(default)]
    layout: String,
    notes: Vec<Note>,
    run_id: Option<i64>,
}

fn blocking<T: Send + 'static>(app: &Shared, f: impl FnOnce(&Connection) -> Result<T, StatusCode> + Send + 'static) -> impl std::future::Future<Output = Result<T, StatusCode>> {
    let path = app.db_path.clone();
    async move {
        tokio::task::spawn_blocking(move || {
            let conn = store::open(&path).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
            f(&conn)
        })
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
    }
}

fn err(e: rusqlite::Error) -> StatusCode {
    eprintln!("laptrace-server: pace notes failed: {e}");
    StatusCode::INTERNAL_SERVER_ERROR
}

async fn get_json(State(app): State<Shared>, Query(q): Query<StageQuery>) -> Result<Json<StageNotes>, StatusCode> {
    blocking(&app, move |c| stage_notes(c, &q.track, &q.layout).map_err(err)?.map(Json).ok_or(StatusCode::NOT_FOUND)).await
}

async fn put_json(State(app): State<Shared>, Json(b): Json<SaveBody>) -> Result<Json<StageNotes>, StatusCode> {
    if b.notes.len() > 1000 {
        return Err(StatusCode::PAYLOAD_TOO_LARGE);
    }
    blocking(&app, move |c| {
        save(c, &b.track, &b.layout, b.notes, b.run_id).map_err(err)?;
        stage_notes(c, &b.track, &b.layout).map_err(err)?.map(Json).ok_or(StatusCode::NOT_FOUND)
    })
    .await
}

async fn delete_json(State(app): State<Shared>, Query(q): Query<StageQuery>) -> Result<Json<StageNotes>, StatusCode> {
    blocking(&app, move |c| {
        reset(c, &q.track, &q.layout).map_err(err)?;
        stage_notes(c, &q.track, &q.layout).map_err(err)?.map(Json).ok_or(StatusCode::NOT_FOUND)
    })
    .await
}

pub fn routes() -> Router<Shared> {
    Router::new().route("/api/pacenotes", get(get_json).put(put_json).delete(delete_json))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A run along a path built from (length m, curvature 1/m) pieces, with a
    /// height bump list (at m, height m, half-width m) and speed from `v(d, k)`.
    pub(crate) fn path(pieces: &[(f32, f32)], bumps: &[(f32, f32, f32)], v: impl Fn(f32, f32) -> f32) -> (RunCols, f32) {
        let (mut x, mut z, mut h) = (0.0f32, 0.0f32, 0.0f32);
        let mut cols = RunCols { pos: vec![], x: vec![], y: vec![], z: vec![], speed_kmh: vec![] };
        let total: f32 = pieces.iter().map(|p| p.0).sum();
        let mut d = 0.0;
        for &(len, k) in pieces {
            let mut s = 0.0;
            while s < len {
                let y: f32 = bumps.iter().map(|&(at, hgt, w)| hgt * (-((d - at) / w).powi(2)).exp()).sum();
                cols.pos.push(d / total);
                cols.x.push(x);
                cols.y.push(y);
                cols.z.push(z);
                cols.speed_kmh.push(v(d, k) * 3.6);
                h += k;
                x += h.sin();
                z += h.cos();
                s += 1.0;
                d += 1.0;
            }
        }
        (cols, total)
    }

    #[test]
    fn severity_scale() {
        assert_eq!(severity(10.0), Some(1));
        assert_eq!(severity(25.0), Some(2));
        assert_eq!(severity(40.0), Some(3));
        assert_eq!(severity(70.0), Some(4));
        assert_eq!(severity(100.0), Some(5));
        assert_eq!(severity(150.0), Some(6));
        assert_eq!(severity(250.0), None);
    }

    #[test]
    fn rounds_distances_to_calls() {
        assert_eq!(round_call(95.0), 100);
        assert_eq!(round_call(130.0), 150);
        assert_eq!(round_call(42.0), 50);
        assert_eq!(round_call(5000.0), 1500);
    }

    #[test]
    fn speech_says_numbers_in_words() {
        assert_eq!(speech("left 4 long, 100"), "left four long, one hundred");
        assert_eq!(speech("caution right 2 into"), "caution right two into");
        assert_eq!(speech("crest, 1500"), "crest, one thousand five hundred");
    }

    #[test]
    fn corners_have_direction_severity_and_modifiers() {
        // 200 m straight, a right 90° of radius 40 m (curvature −1/40: + is left), 150 m straight,
        // a left hairpin (r 12 m, 180°), 20 m, then a right 4 (r 70), then the finish.
        let r90 = 40.0 * std::f32::consts::FRAC_PI_2;
        let hp = 12.0 * PI;
        let (run, len) = path(&[(200.0, 0.0), (r90, -1.0 / 40.0), (150.0, 0.0), (hp, 1.0 / 12.0), (20.0, 0.0), (70.0 * 1.2, -1.0 / 70.0), (200.0, 0.0)], &[], |_, _| 20.0);
        let notes = generate(&run, &[], len);
        let corners: Vec<&Note> = notes.iter().filter(|n| n.kind == "corner").collect();
        assert_eq!(corners.len(), 3, "{notes:#?}");
        let d0 = corners[0].detail.as_ref().unwrap();
        assert_eq!((d0.dir.as_deref(), d0.severity), (Some("right"), Some(3)));
        assert!((corners[0].at_m - 200.0).abs() <= 15.0, "starts near 200 m: {}", corners[0].at_m);
        assert_eq!(corners[0].text, "right 3, 150");
        let d1 = corners[1].detail.as_ref().unwrap();
        assert_eq!((d1.dir.as_deref(), d1.severity), (Some("left"), Some(1)));
        assert!(corners[1].text.starts_with("hairpin left into"), "{}", corners[1].text);
        assert!(d1.into);
        let d2 = corners[2].detail.as_ref().unwrap();
        assert_eq!((d2.dir.as_deref(), d2.severity), (Some("right"), Some(4)));
        assert_eq!(corners[2].text, "right 4", "last note: no distance");
    }

    #[test]
    fn a_corner_that_tightens() {
        // r 120 for 60 m, then r 40 for 50 m: tightest at the end.
        let (run, len) = path(&[(150.0, 0.0), (60.0, 1.0 / 120.0), (50.0, 1.0 / 40.0), (150.0, 0.0)], &[], |_, _| 20.0);
        let n = generate(&run, &[], len);
        assert_eq!(n.len(), 1, "{n:#?}");
        assert_eq!(n[0].text, "left 3 tightens");
    }

    #[test]
    fn crests_and_jumps_by_speed() {
        // A 2 m bump with a 15 m half-width: vertical curvature 2·2/15² ≈ 0.018 at the top.
        let bumps = [(300.0, 2.0, 15.0)];
        let (slow, len) = path(&[(600.0, 0.0)], &bumps, |_, _| 12.0); // ≈ 2: nothing
        assert!(generate(&slow, &[], len).is_empty());
        let (mid, _) = path(&[(600.0, 0.0)], &bumps, |_, _| 22.0); // ≈ 7: crest (10 m differences see ≈ 0.0144)
        let n = generate(&mid, &[], len);
        assert_eq!(n.iter().map(|n| n.text.as_str()).collect::<Vec<_>>(), vec!["crest"]);
        assert!((n[0].at_m - 300.0).abs() <= 5.0);
        let (fast, _) = path(&[(600.0, 0.0)], &bumps, |_, _| 30.0); // ≈ 13: jump
        assert_eq!(generate(&fast, &[], len)[0].text, "jump");
    }

    #[test]
    fn a_crest_in_a_corner_is_part_of_its_call() {
        let (run, len) = path(&[(200.0, 0.0), (100.0, 1.0 / 60.0), (200.0, 0.0)], &[(250.0, 2.0, 15.0)], |_, _| 20.0);
        let n = generate(&run, &[], len);
        assert_eq!(n.len(), 1, "{n:#?}");
        assert_eq!(n[0].text, "left 4 over crest");
    }

    #[test]
    fn caution_where_most_runs_slowed_more_than_the_radius_needs() {
        // Four r 60 m lefts (90°), 300 m apart; grip 8 m/s² → ~22 m/s in each, 35 m/s between.
        let r = 60.0 * std::f32::consts::FRAC_PI_2;
        let mut pieces = vec![(300.0, 0.0)];
        for _ in 0..4 {
            pieces.push((r, 1.0 / 60.0));
            pieces.push((300.0, 0.0));
        }
        let third = 300.0 + 2.0 * (r + 300.0); // where the third corner starts
        let v = |slow: bool| {
            move |d: f32, k: f32| {
                if slow && d >= third && d < third + r {
                    8.0 // nearly stopped in the third corner
                } else if k != 0.0 {
                    (8.0f32 * 60.0).sqrt()
                } else {
                    35.0
                }
            }
        };
        let (best, len) = path(&pieces, &[], v(false));
        let (bad1, _) = path(&pieces, &[], v(true));
        let (bad2, _) = path(&pieces, &[], v(true));
        let (ok, _) = path(&pieces, &[], v(false));
        let n = generate(&best, &[best_clone(&best), bad1, bad2, ok], len);
        let calls: Vec<&str> = n.iter().map(|n| n.text.as_str()).collect();
        assert_eq!(calls.len(), 4, "{calls:?}");
        assert!(calls[2].starts_with("caution left 4"), "{calls:?}");
        assert!(calls.iter().enumerate().all(|(i, c)| i == 2 || !c.contains("caution")), "{calls:?}");
        // One run in four is not enough.
        let (bad, _) = path(&pieces, &[], v(true));
        let n = generate(&best, &[best_clone(&best), bad, best_clone(&best), best_clone(&best)], len);
        assert!(n.iter().all(|n| !n.text.contains("caution")));
    }

    fn best_clone(r: &RunCols) -> RunCols {
        RunCols { pos: r.pos.clone(), x: r.x.clone(), y: r.y.clone(), z: r.z.clone(), speed_kmh: r.speed_kmh.clone() }
    }

    #[test]
    fn edits_are_kept_per_stage_and_reset() {
        use crate::recorder::{FinishedLap, LapKind, Sample};
        use crate::store::{Context, LapSetup, Owner};
        let conn = store::open(std::path::Path::new(":memory:")).unwrap();
        let (run, len) = path(&[(200.0, 0.0), (40.0 * std::f32::consts::FRAC_PI_2, -1.0 / 40.0), (300.0, 0.0)], &[], |_, _| 20.0);
        let samples: Vec<Sample> = (0..run.pos.len())
            .step_by(3)
            .map(|i| Sample { t_ms: i as f32 * 50.0, pos: run.pos[i], speed_kmh: run.speed_kmh[i], x: run.x[i], y: run.y[i], z: run.z[i], ..Default::default() })
            .collect();
        let lap = FinishedLap { lap_number: 1, lap_ms: 60_000, sector_ms: vec![], valid: true, kind: LapKind::Timed, invalid_reason: None, samples, tyres: None, events: None, balance: None };
        let ctx = Context { game: rallystage::GAME.into(), track: "Test Stage".into(), layout: "".into(), car: "c".into(), driver: "P".into(), track_length_m: len };
        let id = store::insert(&conn, &ctx, &lap, &LapSetup::default(), &Owner::player()).unwrap();

        let s = stage_notes(&conn, "Test Stage", "").unwrap().unwrap();
        assert_eq!((s.run_id, s.edited, s.runs), (Some(id), false, 1));
        assert_eq!(s.notes.iter().map(|n| n.text.as_str()).collect::<Vec<_>>(), vec!["right 3"]);
        assert!(s.route.len() > 50);

        let mine = vec![
            Note { at_m: 400.0, text: "finish straight".into(), kind: "note".into(), detail: None },
            Note { at_m: 195.0, text: " right 3 don't cut ".into(), kind: "corner".into(), detail: None },
            Note { at_m: 10.0, text: "   ".into(), kind: "note".into(), detail: None },
        ];
        let before = EDITS.load(Ordering::SeqCst);
        save(&conn, "Test Stage", "", mine, Some(id)).unwrap();
        assert!(EDITS.load(Ordering::SeqCst) > before);
        let s = stage_notes(&conn, "Test Stage", "").unwrap().unwrap();
        assert!(s.edited);
        assert_eq!(s.notes.iter().map(|n| (n.at_m, n.text.as_str())).collect::<Vec<_>>(), vec![(195.0, "right 3 don't cut"), (400.0, "finish straight")]);
        assert_eq!(s.generated.len(), 1);
        assert!(stage_notes(&conn, "Other Stage", "").unwrap().is_none());

        reset(&conn, "Test Stage", "").unwrap();
        let s = stage_notes(&conn, "Test Stage", "").unwrap().unwrap();
        assert!(!s.edited && s.notes[0].text == "right 3");
    }
}
