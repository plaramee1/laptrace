//! Night training: milestones and the data export (#357).
//!
//! Asked for on 2026-12-06: "keep the data for later analysis! and flag
//! milestones (first full lap, first 10 laps, first lap that beat my PB, etc.)".
//!
//! **Milestones** ([`detect`], a pure function over a combo's episode history
//! and the player's PB): the first episode that drove 500 m, 1 km and half a
//! lap; the first completed lap; 10 completed laps in total; 10 laps in a row
//! (one episode, or episodes chained by "time is up, drive on"); the first
//! valid lap within 5 % and 1 % of the player's personal best for that
//! game/track/layout/car, and the first that beats it. The PB is the player's
//! own fastest valid timed lap in the database (`source = 'player'`, as
//! store::best_lap); with none, the PB milestones are skipped. Each is stored
//! once per combo (`mlnight_milestones`, UNIQUE(combo, kind)) with the
//! episode, generation, time, the lap's row (its recording in laptrace), the
//! kept drive log and the screen recording covering it when OBS made one
//! (that recording is marked kept, so the video storage limit never deletes
//! it). New ones are logged, pushed through ntfy when it is set up, listed in
//! the night's summary, shown on the Night training card and on the Runs
//! chart. Detection runs over the whole history after every driven episode,
//! so episodes from before this existed get their milestones too (stored,
//! not pushed: only the episode that just ended pushes).
//!
//! **Keeping the data.** Nothing in the server deletes night data:
//! `mlnight_episodes` and `mlnight_milestones` rows are never deleted (no
//! clean-up in store.rs, exclude.rs or anywhere else touches them); the
//! drive logs are copied out of the runs folder (which keeps 50) into
//! `<models>/night/<combo>/logs/` and that folder is never pruned; every
//! generation keeps its folder `<models>/night/<combo>/gen-NNN/` with its
//! `cycle.json` (sysid and fine-tune report) — nightlearn.py removes only the
//! database copy it made and a generation folder it is about to retrain
//! because the attempt was interrupted before writing `cycle.json`; the
//! lineage (setting `mlnight_gens`) keeps every generation and its A/B. The
//! RL laps themselves are `source = 'ghost'`, which neither the "fastest"
//! clean-up of other drivers' laps (ai/remote) nor exclude.rs (player,
//! ai/remote) deletes.
//!
//! **Export**: `GET /api/mlnight/export` = one JSON object per line (JSONL),
//! `?format=csv` = the same rows as one CSV (nested values as JSON text).
//! Each row has a `type`: `episode`, `generation`, `cycle` (a generation's
//! cycle.json), `milestone`.

use crate::mlnight::{End, Episode};
use axum::extract::{Query, State};
use axum::http::{header, StatusCode};
use axum::response::IntoResponse;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::path::Path;

/// Laps in a row / in total for the lap-count milestones.
pub const LAPS_MANY: u32 = 10;
/// Distance bands (m).
pub const BANDS_M: [f64; 2] = [500.0, 1000.0];
/// "Within N % of the PB" bands.
pub const PB_NEAR: [f64; 2] = [0.05, 0.01];

// ------------------------------------------------------------------ kinds

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    #[serde(rename = "dist_500")]
    Dist500,
    #[serde(rename = "dist_1k")]
    Dist1k,
    HalfLap,
    FirstLap,
    #[serde(rename = "laps_10")]
    Laps10,
    #[serde(rename = "row_10")]
    Row10,
    #[serde(rename = "pb_5")]
    Pb5,
    #[serde(rename = "pb_1")]
    Pb1,
    PbBeat,
}

pub const KINDS: [Kind; 9] = [Kind::Dist500, Kind::Dist1k, Kind::HalfLap, Kind::FirstLap, Kind::Laps10, Kind::Row10, Kind::Pb5, Kind::Pb1, Kind::PbBeat];

impl Kind {
    pub fn key(self) -> &'static str {
        match self {
            Kind::Dist500 => "dist_500",
            Kind::Dist1k => "dist_1k",
            Kind::HalfLap => "half_lap",
            Kind::FirstLap => "first_lap",
            Kind::Laps10 => "laps_10",
            Kind::Row10 => "row_10",
            Kind::Pb5 => "pb_5",
            Kind::Pb1 => "pb_1",
            Kind::PbBeat => "pb_beat",
        }
    }

    pub fn of(key: &str) -> Option<Kind> {
        KINDS.into_iter().find(|k| k.key() == key)
    }

    /// The card's and the push's words.
    pub fn label(self) -> &'static str {
        match self {
            Kind::Dist500 => "first 500 m",
            Kind::Dist1k => "first 1 km",
            Kind::HalfLap => "first half lap",
            Kind::FirstLap => "first full lap",
            Kind::Laps10 => "10 laps",
            Kind::Row10 => "10 laps in a row",
            Kind::Pb5 => "first lap within 5% of your PB",
            Kind::Pb1 => "first lap within 1% of your PB",
            Kind::PbBeat => "first lap faster than your PB",
        }
    }
}

// ------------------------------------------------------------------ detection (pure)

/// What detection needs besides the episodes.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Ctx {
    /// The player's PB for the combo (ms); None: no PB milestones.
    pub pb_ms: Option<i32>,
    /// The track's length (m); None: no half-lap milestone.
    pub track_m: Option<f64>,
}

/// A milestone found: which, in which episode (index into the history), and its number
/// (metres, laps or the lap time in ms).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hit {
    pub kind: Kind,
    pub ep: usize,
    pub value: f64,
}

/// Timed laps completed in an episode: the counted ones, or one when only a lap time is known (older rows).
pub fn laps_of(e: &Episode) -> u32 {
    e.laps.unwrap_or(u32::from(e.lap_ms.is_some_and(|ms| ms > 0)))
}

/// The milestones of `history` (one combo's episodes, oldest first) not in `have`, each at the
/// first episode that reached it.
pub fn detect(history: &[Episode], ctx: &Ctx, have: &[Kind]) -> Vec<Hit> {
    let mut got: Vec<Kind> = have.to_vec();
    let mut out = Vec::new();
    let mut hit = |kind: Kind, ep: usize, value: f64, got: &mut Vec<Kind>| {
        if !got.contains(&kind) {
            got.push(kind);
            out.push(Hit { kind, ep, value });
        }
    };
    let (mut total, mut row) = (0u32, 0u32);
    let mut chained = false;
    for (i, e) in history.iter().enumerate() {
        if !e.engaged {
            // A start that never drove breaks a run of laps, unless the car was left driving on.
            chained = false;
            row = 0;
            continue;
        }
        if let Some(d) = e.distance_m {
            for (b, k) in BANDS_M.into_iter().zip([Kind::Dist500, Kind::Dist1k]) {
                if d >= b {
                    hit(k, i, d, &mut got);
                }
            }
            if ctx.track_m.is_some_and(|t| t > 0.0 && d >= t / 2.0) {
                hit(Kind::HalfLap, i, d, &mut got);
            }
        }
        let n = laps_of(e);
        if n >= 1 {
            // A lap means the half lap and the distance bands were driven too, whatever the log says.
            hit(Kind::FirstLap, i, f64::from(n), &mut got);
        }
        total += n;
        row = if chained { row + n } else { n };
        if total >= LAPS_MANY {
            hit(Kind::Laps10, i, f64::from(total), &mut got);
        }
        if row >= LAPS_MANY {
            hit(Kind::Row10, i, f64::from(row), &mut got);
        }
        chained = e.end == End::Time;
        if let (Some(pb), Some(ms), Some(true)) = (ctx.pb_ms.filter(|p| *p > 0), e.lap_ms.filter(|m| *m > 0), e.lap_valid) {
            for (f, k) in PB_NEAR.into_iter().zip([Kind::Pb5, Kind::Pb1]) {
                if f64::from(ms) <= f64::from(pb) * (1.0 + f) {
                    hit(k, i, f64::from(ms), &mut got);
                }
            }
            if ms < pb {
                hit(Kind::PbBeat, i, f64::from(ms), &mut got);
            }
        }
    }
    out
}

fn dist(m: f64) -> String {
    if m >= 1000.0 { format!("{:.2} km", m / 1000.0) } else { format!("{m:.0} m") }
}

/// 92_345 -> "1:32.345".
pub fn lap_text(ms: i32) -> String {
    let ms = ms.max(0);
    format!("{}:{:06.3}", ms / 60_000, f64::from(ms % 60_000) / 1000.0)
}

/// "First full lap: 1:52.341 (gen 3)" — the push and the log line.
pub fn text_of(kind: Kind, value: f64, r#gen: Option<u32>, pb_ms: Option<i32>) -> String {
    let what = match kind {
        Kind::Dist500 | Kind::Dist1k | Kind::HalfLap => dist(value),
        Kind::FirstLap => "a lap completed".into(),
        Kind::Laps10 | Kind::Row10 => format!("{value:.0} laps"),
        Kind::Pb5 | Kind::Pb1 | Kind::PbBeat => match pb_ms {
            Some(pb) => format!("{} (your PB {}, {:+.1}%)", lap_text(value as i32), lap_text(pb), (value / f64::from(pb) - 1.0) * 100.0),
            None => lap_text(value as i32),
        },
    };
    let label = kind.label();
    let head = format!("{}{}", label[..1].to_uppercase(), &label[1..]);
    match r#gen {
        Some(g) => format!("{head}: {what} (gen {g})"),
        None => format!("{head}: {what}"),
    }
}

// ------------------------------------------------------------------ stored

/// One stored milestone.
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Milestone {
    pub id: i64,
    pub combo: String,
    pub kind: Kind,
    pub label: String,
    pub text: String,
    pub episode_id: i64,
    pub r#gen: Option<u32>,
    pub model: String,
    /// When the episode that reached it ended (unix ms).
    pub at_ms: u64,
    /// Metres, laps, or the lap time (ms).
    pub value: f64,
    /// The player's PB it was measured against (PB milestones).
    pub pb_ms: Option<i32>,
    /// The lap's row in the laps table: its recording in laptrace.
    pub lap_id: Option<i64>,
    /// The episode's drive log, kept under `<models>/night/<combo>/logs`.
    pub log_path: Option<String>,
    /// The screen recording (videos table) covering the episode, if OBS made one.
    pub video_id: Option<i64>,
    /// Found just now for the episode that just ended (pushed); false for a stored or back-filled one.
    #[serde(skip)]
    pub fresh: bool,
}

pub fn create_table(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS mlnight_milestones (
            id INTEGER PRIMARY KEY,
            combo TEXT NOT NULL,
            kind TEXT NOT NULL,
            episode_id INTEGER NOT NULL,
            gen INTEGER,
            model TEXT NOT NULL,
            at_ms INTEGER NOT NULL,
            value REAL NOT NULL,
            pb_ms INTEGER,
            lap_id INTEGER,
            log_path TEXT,
            video_id INTEGER,
            text TEXT NOT NULL,
            UNIQUE (combo, kind)
        )",
    )
}

/// The milestones of `combo` (None: every combo), in the order they were hit.
pub fn list(conn: &Connection, combo: Option<&str>) -> Vec<Milestone> {
    let read = || -> rusqlite::Result<Vec<Milestone>> {
        create_table(conn)?;
        let mut st = conn.prepare(
            "SELECT id, combo, kind, episode_id, gen, model, at_ms, value, pb_ms, lap_id, log_path, video_id, text
               FROM mlnight_milestones WHERE ?1 IS NULL OR combo = ?1 ORDER BY at_ms, id",
        )?;
        let rows = st.query_map([combo], |r| {
            let key: String = r.get(2)?;
            Ok((key, r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, i64>(3)?, r.get::<_, Option<u32>>(4)?, r.get::<_, String>(5)?, r.get::<_, i64>(6)?, r.get::<_, f64>(7)?, r.get::<_, Option<i32>>(8)?, r.get::<_, Option<i64>>(9)?, r.get::<_, Option<String>>(10)?, r.get::<_, Option<i64>>(11)?, r.get::<_, String>(12)?))
        })?;
        let mut v = Vec::new();
        for row in rows {
            let (key, id, combo, episode_id, r#gen, model, at, value, pb_ms, lap_id, log_path, video_id, text) = row?;
            let Some(kind) = Kind::of(&key) else { continue };
            v.push(Milestone { id, combo, kind, label: kind.label().into(), text, episode_id, r#gen, model, at_ms: at as u64, value, pb_ms, lap_id, log_path, video_id, fresh: false });
        }
        Ok(v)
    };
    read().unwrap_or_default()
}

/// Store `m` unless its combo already has that kind; true when it was new.
pub fn insert(conn: &Connection, m: &Milestone) -> rusqlite::Result<bool> {
    create_table(conn)?;
    let n = conn.execute(
        "INSERT OR IGNORE INTO mlnight_milestones (combo, kind, episode_id, gen, model, at_ms, value, pb_ms, lap_id, log_path, video_id, text)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
        params![m.combo, m.kind.key(), m.episode_id, m.r#gen, m.model, m.at_ms as i64, m.value, m.pb_ms, m.lap_id, m.log_path, m.video_id, m.text],
    )?;
    Ok(n > 0)
}

/// The player's PB (ms) for `combo` and the track's length (m), from the laps table.
pub fn ctx_of(conn: &Connection, combo: &str) -> Ctx {
    let read = || -> rusqlite::Result<Ctx> {
        let mut st = conn.prepare(
            "SELECT game, track, layout, car,
                    MIN(CASE WHEN source = 'player' AND valid = 1 AND kind = 'timed' AND excluded = 0 AND lap_ms > 0 THEN lap_ms END),
                    MAX(track_length_m)
               FROM laps GROUP BY game, track, layout, car",
        )?;
        let mut ctx = Ctx::default();
        let rows = st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, String>(3)?, r.get::<_, Option<i32>>(4)?, r.get::<_, Option<f64>>(5)?)))?;
        for row in rows {
            let (g, t, l, c, pb, len) = row?;
            if crate::rldemo::combo_id(&g, &t, &l, &c) == combo {
                ctx.pb_ms = match (ctx.pb_ms, pb) {
                    (Some(a), Some(b)) => Some(a.min(b)),
                    (a, b) => a.or(b),
                };
                if let Some(len) = len.filter(|x| *x > 0.0) {
                    ctx.track_m = Some(ctx.track_m.map_or(len, |t| t.max(len)));
                }
            }
        }
        Ok(ctx)
    };
    read().unwrap_or_default()
}

/// The screen recording covering `[from, to]` (ms), marked kept so the video clean-up leaves it.
fn keep_video(conn: &Connection, from: u64, to: u64) -> Option<i64> {
    let id: i64 = conn
        .query_row(
            "SELECT id FROM videos WHERE start_ms <= ?2 AND (duration_ms IS NULL OR start_ms + duration_ms >= ?1) ORDER BY start_ms DESC LIMIT 1",
            params![from as i64, to as i64],
            |r| r.get(0),
        )
        .optional()
        .ok()
        .flatten()?;
    let _ = conn.execute("UPDATE videos SET keep = 1 WHERE id = ?1", [id]);
    Some(id)
}

/// Detect and store `combo`'s new milestones. Returns the new ones; `fresh` on those reached by
/// the newest episode (the one that just ended).
pub fn update(conn: &Connection, combo: &str) -> rusqlite::Result<Vec<Milestone>> {
    let history = crate::mlnight::list_combo(conn, combo)?;
    let have: Vec<Kind> = list(conn, Some(combo)).into_iter().map(|m| m.kind).collect();
    let ctx = ctx_of(conn, combo);
    let newest = history.len().checked_sub(1);
    let mut out = Vec::new();
    for h in detect(&history, &ctx, &have) {
        let e = &history[h.ep];
        let pb = matches!(h.kind, Kind::Pb5 | Kind::Pb1 | Kind::PbBeat).then_some(ctx.pb_ms).flatten();
        let lap = matches!(h.kind, Kind::FirstLap | Kind::Laps10 | Kind::Row10 | Kind::Pb5 | Kind::Pb1 | Kind::PbBeat);
        let mut m = Milestone {
            id: 0,
            combo: combo.to_string(),
            kind: h.kind,
            label: h.kind.label().into(),
            text: text_of(h.kind, h.value, e.r#gen, pb),
            episode_id: e.id,
            r#gen: e.r#gen,
            model: e.model.clone(),
            at_ms: e.ended_ms,
            value: h.value,
            pb_ms: pb,
            lap_id: e.lap_id.filter(|_| lap),
            log_path: e.log_path.clone(),
            video_id: keep_video(conn, e.started_ms, e.ended_ms),
            fresh: Some(h.ep) == newest,
        };
        if insert(conn, &m)? {
            m.id = conn.last_insert_rowid();
            out.push(m);
        }
    }
    Ok(out)
}

/// Push each fresh milestone through ntfy when it is set up.
pub fn push(conn: &Connection, found: &[Milestone]) {
    let fresh: Vec<&Milestone> = found.iter().filter(|m| m.fresh).collect();
    if fresh.is_empty() {
        return;
    }
    let n = crate::notify::load(conn);
    if !n.enabled || n.problem().is_some() {
        return;
    }
    let link = if n.link.trim().is_empty() { crate::notify::default_link(8420) } else { n.link.trim().to_string() };
    let msgs: Vec<crate::notify::Summary> = fresh
        .iter()
        .map(|m| crate::notify::Summary { title: "Night training milestone".into(), body: m.text.clone(), click: format!("{}/#/ml-driver", link.trim_end_matches('/')), tags: "trophy".into() })
        .collect();
    std::thread::spawn(move || {
        for m in msgs {
            if let Err(e) = crate::notify::send(&n, &m) {
                eprintln!("laptrace-server: night training milestone push not sent: {e}");
            }
        }
    });
}

/// The timed laps the RL driver completed for `combo` since `since_ms`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Laps {
    pub count: u32,
    /// The fastest (valid ones first): (ms, valid, lap row id).
    pub best: Option<(i32, bool, i64)>,
}

/// From the laps table: the RL driver's laps (mlreal.rs: source ghost, tag rl-real).
pub fn episode_laps(conn: &Connection, combo: &str, since_ms: u64) -> Laps {
    let read = || -> rusqlite::Result<Laps> {
        let mut st = conn.prepare(
            "SELECT id, game, track, layout, car, lap_ms, valid FROM laps
              WHERE source = ?1 AND tag = ?2 AND kind = 'timed' AND lap_ms > 0 AND recorded_at >= ?3",
        )?;
        let rows = st.query_map(params![crate::ghost::SOURCE, crate::mlreal::TAG, since_ms as i64], |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, String>(3)?, r.get::<_, String>(4)?, r.get::<_, i32>(5)?, r.get::<_, bool>(6)?))
        })?;
        let mut l = Laps::default();
        for row in rows {
            let (id, g, t, lay, c, ms, valid) = row?;
            if crate::rldemo::combo_id(&g, &t, &lay, &c) != combo {
                continue;
            }
            l.count += 1;
            if l.best.map_or(true, |b| (!valid, ms) < (!b.1, b.0)) {
                l.best = Some((ms, valid, id));
            }
        }
        Ok(l)
    };
    read().unwrap_or_default()
}

// ------------------------------------------------------------------ export

fn tagged(kind: &str, v: Value, extra: &[(&str, Value)]) -> Map<String, Value> {
    let mut m = Map::new();
    m.insert("type".into(), Value::from(kind));
    for (k, x) in extra {
        m.insert((*k).into(), x.clone());
    }
    if let Value::Object(o) = v {
        for (k, x) in o {
            m.entry(k).or_insert(x);
        }
    }
    m
}

/// Every row of the export: episodes, generations (with their A/B), learning cycles, milestones.
pub fn rows(conn: &Connection) -> rusqlite::Result<Vec<Map<String, Value>>> {
    let mut out = Vec::new();
    for e in crate::mlnight::list(conn, -1)? {
        out.push(tagged("episode", serde_json::to_value(&e).unwrap_or_default(), &[]));
    }
    for l in crate::mlgen::load_all(conn) {
        let base = [("base_model", Value::from(l.base.clone())), ("combo", Value::from(l.combo.clone()))];
        for g in &l.gens {
            let mut extra = base.to_vec();
            extra.push(("champion", Value::from(g.n == l.champion)));
            out.push(tagged("generation", serde_json::to_value(g).unwrap_or_default(), &extra));
            let cycle = std::fs::read_to_string(Path::new(&g.dir).join("cycle.json")).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok());
            if let Some(c) = cycle.filter(|_| g.parent.is_some()) {
                let mut extra = base.to_vec();
                extra.push(("gen", Value::from(g.n)));
                extra.push(("dir", Value::from(g.dir.clone())));
                extra.push(("report", c));
                out.push(tagged("cycle", Value::Null, &extra));
            }
        }
    }
    for m in list(conn, None) {
        out.push(tagged("milestone", serde_json::to_value(&m).unwrap_or_default(), &[]));
    }
    Ok(out)
}

pub fn jsonl(rows: &[Map<String, Value>]) -> String {
    rows.iter().map(|r| serde_json::to_string(r).unwrap_or_default() + "\n").collect()
}

/// One CSV: the union of the rows' fields (type first, then in first-seen order); nested values as JSON.
pub fn csv(rows: &[Map<String, Value>]) -> String {
    let mut cols: Vec<String> = vec!["type".into()];
    for r in rows {
        for k in r.keys() {
            if !cols.contains(k) {
                cols.push(k.clone());
            }
        }
    }
    let cell = |v: Option<&Value>| -> String {
        let s = match v {
            None | Some(Value::Null) => String::new(),
            Some(Value::String(s)) => s.clone(),
            Some(Value::Bool(b)) => b.to_string(),
            Some(Value::Number(n)) => n.to_string(),
            Some(v) => v.to_string(),
        };
        if s.contains([',', '"', '\n', '\r']) { format!("\"{}\"", s.replace('"', "\"\"")) } else { s }
    };
    let mut out = cols.iter().map(|c| cell(Some(&Value::from(c.as_str())))).collect::<Vec<_>>().join(",") + "\n";
    for r in rows {
        out += &(cols.iter().map(|c| cell(r.get(c))).collect::<Vec<_>>().join(",") + "\n");
    }
    out
}

#[derive(Deserialize)]
pub struct ExportQuery {
    format: Option<String>,
}

/// `GET /api/mlnight/export[?format=csv]`: a download of everything the nights kept.
pub async fn export_http(State(app): State<crate::Shared>, Query(q): Query<ExportQuery>) -> Result<impl IntoResponse, (StatusCode, String)> {
    let as_csv = q.format.as_deref().is_some_and(|f| f.eq_ignore_ascii_case("csv"));
    let body = tokio::task::spawn_blocking(move || {
        let c = crate::store::open(&app.db_path).map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
        let r = rows(&c).map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
        Ok::<_, (StatusCode, String)>(if as_csv { csv(&r) } else { jsonl(&r) })
    })
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))??;
    let day = crate::platform::local_time((crate::evolaunch::now_ms() / 1000) as i64).map_or_else(|| "data".into(), |t| format!("{:04}-{:02}-{:02}", t.year, t.month, t.day));
    let (ty, ext) = if as_csv { ("text/csv; charset=utf-8", "csv") } else { ("application/x-ndjson", "jsonl") };
    Ok(([(header::CONTENT_TYPE, ty.to_string()), (header::CONTENT_DISPOSITION, format!("attachment; filename=\"laptrace-night-{day}.{ext}\""))], body))
}

// ------------------------------------------------------------------ tests

#[cfg(test)]
mod tests {
    use super::*;

    const COMBO: &str = "ac-lime_rock-default-ks_mazda_mx5_cup";

    fn ep(id: i64, dist: Option<f64>, laps: u32, lap: Option<(i32, bool)>, end: End) -> Episode {
        Episode {
            id,
            night_ms: 1,
            model: "/m/run/work/rl/x.rl.pt".into(),
            combo: COMBO.into(),
            started_ms: id as u64 * 1000,
            ended_ms: id as u64 * 1000 + 500,
            end,
            end_label: end.label(),
            reason: String::new(),
            engaged: dist.is_some(),
            distance_m: dist,
            lap_ms: lap.map(|l| l.0),
            lap_valid: lap.map(|l| l.1),
            r#gen: Some(id as u32 / 10),
            seed: None,
            temp: None,
            handover_kmh: None,
            trial: false,
            laps: dist.map(|_| laps),
            lap_id: lap.map(|_| id * 100),
            log_path: dist.map(|_| format!("/m/night/{COMBO}/logs/{id}.jsonl")),
            reset: None,
            reset_ms: None,
        }
    }

    fn kinds(h: &[Hit]) -> Vec<(Kind, usize)> {
        h.iter().map(|h| (h.kind, h.ep)).collect()
    }

    #[test]
    fn distance_bands_and_half_lap_at_the_first_episode_that_reached_them() {
        let h = vec![ep(1, Some(70.0), 0, None, End::OffTrack), ep(2, None, 0, None, End::StartFailed), ep(3, Some(612.0), 0, None, End::OffTrack), ep(4, Some(400.0), 0, None, End::OffTrack), ep(5, Some(1550.0), 0, None, End::OffTrack)];
        let ctx = Ctx { pb_ms: None, track_m: Some(2400.0) };
        assert_eq!(kinds(&detect(&h, &ctx, &[])), vec![(Kind::Dist500, 2), (Kind::Dist1k, 4), (Kind::HalfLap, 4)]);
        // No track length: no half lap.
        assert_eq!(kinds(&detect(&h, &Ctx::default(), &[])), vec![(Kind::Dist500, 2), (Kind::Dist1k, 4)]);
        // Already stored: found once only.
        assert_eq!(kinds(&detect(&h, &ctx, &[Kind::Dist500, Kind::HalfLap])), vec![(Kind::Dist1k, 4)]);
    }

    #[test]
    fn laps_in_total_and_in_a_row() {
        // 3 + 4 laps (broken by an off), then 6 + 5 chained by "time is up, drive on".
        let h = vec![
            ep(1, Some(9000.0), 3, Some((95_000, true)), End::OffTrack),
            ep(2, Some(12000.0), 4, Some((94_000, true)), End::OffTrack),
            ep(3, Some(18000.0), 6, Some((93_000, true)), End::Time),
            ep(4, Some(15000.0), 5, Some((93_500, true)), End::OffTrack),
        ];
        let got = detect(&h, &Ctx::default(), &[Kind::Dist500, Kind::Dist1k]);
        assert_eq!(kinds(&got), vec![(Kind::FirstLap, 0), (Kind::Laps10, 2), (Kind::Row10, 3)]);
        assert_eq!(got[1].value, 13.0);
        assert_eq!(got[2].value, 11.0);
        // A start that never drove between them breaks the run.
        let h2 = vec![ep(1, Some(18000.0), 6, Some((93_000, true)), End::Time), ep(2, None, 0, None, End::StartFailed), ep(3, Some(15000.0), 5, Some((93_500, true)), End::OffTrack)];
        assert!(!kinds(&detect(&h2, &Ctx::default(), &[])).iter().any(|k| k.0 == Kind::Row10));
    }

    #[test]
    fn pb_bands_need_a_valid_lap_and_a_pb() {
        let pb = 90_000; // 1:30.000
        let h = vec![
            ep(1, Some(3000.0), 1, Some((99_000, true)), End::OffTrack),  // +10 %
            ep(2, Some(3000.0), 1, Some((80_000, false)), End::OffTrack), // invalid: ignored
            ep(3, Some(3000.0), 1, Some((94_000, true)), End::OffTrack),  // +4.4 %
            ep(4, Some(3000.0), 1, Some((90_800, true)), End::OffTrack),  // +0.9 %
            ep(5, Some(3000.0), 1, Some((89_950, true)), End::OffTrack),  // beats it
        ];
        let have = [Kind::Dist500, Kind::Dist1k, Kind::FirstLap];
        let got = detect(&h, &Ctx { pb_ms: Some(pb), track_m: None }, &have);
        assert_eq!(kinds(&got), vec![(Kind::Pb5, 2), (Kind::Pb1, 3), (Kind::PbBeat, 4)]);
        assert_eq!(got[2].value, 89_950.0);
        // No PB: none of them.
        assert!(detect(&h, &Ctx::default(), &have).is_empty());
        // One lap can hit all three at once.
        let fast = vec![ep(1, Some(3000.0), 1, Some((88_000, true)), End::OffTrack)];
        assert_eq!(kinds(&detect(&fast, &Ctx { pb_ms: Some(pb), track_m: None }, &have)), vec![(Kind::Pb5, 0), (Kind::Pb1, 0), (Kind::PbBeat, 0)]);
    }

    #[test]
    fn an_older_row_with_a_lap_time_but_no_count_is_one_lap() {
        let mut e = ep(1, Some(2500.0), 0, Some((95_000, true)), End::OffTrack);
        e.laps = None;
        assert_eq!(laps_of(&e), 1);
        assert!(kinds(&detect(&[e], &Ctx::default(), &[])).contains(&(Kind::FirstLap, 0)));
    }

    /// The JSON names are the stored keys (web/src/mlnight.ts MilestoneKind).
    #[test]
    fn kinds_serialize_as_their_keys() {
        for k in KINDS {
            assert_eq!(serde_json::to_value(k).unwrap(), Value::from(k.key()));
            assert_eq!(Kind::of(k.key()), Some(k));
        }
    }

    #[test]
    fn texts() {
        assert_eq!(text_of(Kind::Dist500, 612.4, Some(2), None), "First 500 m: 612 m (gen 2)");
        assert_eq!(text_of(Kind::FirstLap, 1.0, Some(3), None), "First full lap: a lap completed (gen 3)");
        assert_eq!(text_of(Kind::Row10, 11.0, None, None), "10 laps in a row: 11 laps");
        assert_eq!(text_of(Kind::PbBeat, 89_950.0, Some(7), Some(90_000)), "First lap faster than your PB: 1:29.950 (your PB 1:30.000, -0.1%) (gen 7)");
    }

    /// A fresh laptrace database (store.rs schema), removed with the returned guard.
    struct Db(Connection, std::path::PathBuf);
    impl Drop for Db {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.1);
        }
    }
    impl std::ops::Deref for Db {
        type Target = Connection;
        fn deref(&self) -> &Connection {
            &self.0
        }
    }
    fn db() -> Db {
        use std::sync::atomic::{AtomicU32, Ordering};
        static N: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!("mlmiles-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
        let _ = std::fs::remove_dir_all(&dir);
        let c = crate::store::open(&dir.join("t.db")).unwrap();
        Db(c, dir)
    }

    fn add_lap(c: &Connection, source: &str, tag: Option<&str>, ms: i32, valid: bool, at: i64) -> i64 {
        c.execute(
            "INSERT INTO laps (game, track, layout, car, lap_number, lap_ms, sector_ms, valid, kind, recorded_at, track_length_m, sample_count, samples, source, tag)
             VALUES ('ac', 'lime_rock', '', 'ks_mazda_mx5_cup', 1, ?1, '[]', ?2, 'timed', ?3, 2410.0, 0, x'', ?4, ?5)",
            params![ms, valid, at, source, tag],
        )
        .unwrap();
        c.last_insert_rowid()
    }

    #[test]
    fn stored_once_per_combo_with_the_pb_from_the_players_laps() {
        let c = db();
        add_lap(&c, "player", None, 90_000, true, 1);
        add_lap(&c, "player", None, 85_000, false, 2); // invalid: not the PB
        add_lap(&c, crate::ghost::SOURCE, Some(crate::mlreal::TAG), 70_000, true, 3); // the RL driver's own: not the player's PB
        assert_eq!(ctx_of(&c, COMBO), Ctx { pb_ms: Some(90_000), track_m: Some(2410.0) });
        assert_eq!(ctx_of(&c, "ac-other-default-car"), Ctx::default());

        // The RL driver's laps of an episode: counted, the fastest valid one kept.
        add_lap(&c, crate::ghost::SOURCE, Some(crate::mlreal::TAG), 93_000, false, 5_000);
        let best = add_lap(&c, crate::ghost::SOURCE, Some(crate::mlreal::TAG), 94_000, true, 5_100);
        let l = episode_laps(&c, COMBO, 5_000);
        assert_eq!((l.count, l.best), (2, Some((94_000, true, best))));

        crate::mlnight::insert(&c, &ep(1, Some(700.0), 0, None, End::OffTrack)).unwrap();
        let m = update(&c, COMBO).unwrap();
        assert_eq!(m.iter().map(|m| (m.kind, m.fresh)).collect::<Vec<_>>(), vec![(Kind::Dist500, true)]);
        assert_eq!(m[0].log_path.as_deref(), Some(format!("/m/night/{COMBO}/logs/1.jsonl").as_str()));
        // Again: nothing new; a later episode adds only what is new.
        assert!(update(&c, COMBO).unwrap().is_empty());
        crate::mlnight::insert(&c, &ep(2, Some(2600.0), 1, Some((99_000, true)), End::OffTrack)).unwrap();
        let m = update(&c, COMBO).unwrap();
        assert_eq!(m.iter().map(|m| m.kind).collect::<Vec<_>>(), vec![Kind::Dist1k, Kind::HalfLap, Kind::FirstLap]);
        assert_eq!(m[2].lap_id, Some(200));
        assert_eq!(list(&c, Some(COMBO)).len(), 4);
        assert!(list(&c, Some("ac-other-default-car")).is_empty());
    }

    #[test]
    fn backfilled_milestones_are_not_fresh() {
        let c = db();
        crate::mlnight::insert(&c, &ep(1, Some(1200.0), 0, None, End::OffTrack)).unwrap();
        crate::mlnight::insert(&c, &ep(2, Some(80.0), 0, None, End::OffTrack)).unwrap();
        let m = update(&c, COMBO).unwrap();
        assert_eq!(m.len(), 2);
        assert!(m.iter().all(|m| !m.fresh));
    }

    #[test]
    fn export_has_every_kind_of_row_as_jsonl_and_csv() {
        let c = db();
        crate::mlnight::insert(&c, &ep(1, Some(700.0), 0, None, End::OffTrack)).unwrap();
        crate::mlnight::insert(&c, &ep(2, Some(50.0), 0, None, End::OffTrack)).unwrap();
        update(&c, COMBO).unwrap();
        let dir = std::env::temp_dir().join(format!("mlmiles-export-{}", std::process::id()));
        let g1 = dir.join("gen-001");
        std::fs::create_dir_all(&g1).unwrap();
        std::fs::write(g1.join("cycle.json"), r#"{"status":"candidate","sysid":{"offset_m":[0.29,0.19]},"why":"faster, \"really\""}"#).unwrap();
        let mut l = crate::mlgen::Lineage::new("/m/run/work/rl/x.rl.pt", COMBO, 5);
        l.start_training(&dir, 10).unwrap();
        crate::mlgen::save_all(&c, &[l]).unwrap();

        let r = rows(&c).unwrap();
        let types: Vec<&str> = r.iter().map(|m| m["type"].as_str().unwrap()).collect();
        assert_eq!(types, vec!["episode", "episode", "generation", "generation", "cycle", "milestone"]);
        let j = jsonl(&r);
        assert_eq!(j.lines().count(), 6);
        let cyc: Value = serde_json::from_str(j.lines().nth(4).unwrap()).unwrap();
        assert_eq!(cyc["report"]["sysid"]["offset_m"][1], 0.19);
        assert_eq!(cyc["gen"], 1);

        let s = csv(&r);
        let mut lines = s.lines();
        let head: Vec<&str> = lines.next().unwrap().split(',').collect();
        assert_eq!(head[0], "type");
        assert!(head.contains(&"distance_m") && head.contains(&"report") && head.contains(&"kind"));
        assert_eq!(s.lines().count(), 7);
        // A nested value with quotes and commas stays one cell.
        assert!(s.contains(r#""{""status"":""candidate"",""sysid"":{""offset_m"":[0.29,0.19]},""why"":""faster, \""really\""""}""#), "{s}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
