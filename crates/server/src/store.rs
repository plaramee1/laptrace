//! SQLite lap store. One row per finished lap; samples are a packed f32 blob
//! (see `recorder::encode_samples`).

use crate::lockups::WheelEvent;
use crate::recorder::{self, FinishedLap, TyreSummary};
use rusqlite::{params, Connection, OptionalExtension};
use serde::Serialize;
use std::path::Path;

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS laps (
    id             INTEGER PRIMARY KEY,
    game           TEXT    NOT NULL,
    track          TEXT    NOT NULL,
    layout         TEXT    NOT NULL DEFAULT '',
    car            TEXT    NOT NULL,
    driver         TEXT    NOT NULL DEFAULT '',
    lap_number     INTEGER NOT NULL,
    lap_ms         INTEGER NOT NULL,
    sector_ms      TEXT    NOT NULL,          -- JSON array
    valid          INTEGER NOT NULL,
    kind           TEXT    NOT NULL,          -- timed | outlap | partial
    invalid_reason TEXT,
    track_length_m REAL    NOT NULL DEFAULT 0,
    sample_count   INTEGER NOT NULL,
    samples        BLOB    NOT NULL,
    recorded_at    INTEGER NOT NULL           -- unix ms
);
CREATE INDEX IF NOT EXISTS laps_combo ON laps (game, track, layout, car, lap_ms);
";

#[derive(Clone, Debug, PartialEq)]
pub struct Context {
    pub game: String,
    pub track: String,
    pub layout: String,
    pub car: String,
    pub driver: String,
    pub track_length_m: f32,
}

impl Context {
    /// What a personal best is per: game, track, layout, car.
    pub fn combo(&self) -> String {
        format!("{}|{}|{}|{}", self.game, self.track, self.layout, self.car)
    }
}

#[derive(Serialize)]
pub struct LapRow {
    pub id: i64,
    pub game: String,
    pub track: String,
    pub layout: String,
    pub car: String,
    pub lap_number: i32,
    pub lap_ms: i32,
    pub sector_ms: Vec<i32>,
    pub valid: bool,
    pub kind: String,
    pub invalid_reason: Option<String>,
    pub track_length_m: f32,
    pub sample_count: i64,
    pub recorded_at: i64,
    /// True for the fastest valid lap of this game/track/layout/car.
    pub personal_best: bool,
    pub has_setup: bool,
    pub driver: String,
    /// "player", "ai", "remote", or "import" (a lap file from someone else).
    pub source: String,
    pub tag: Option<String>,
    /// Tyre and brake summary (#36); null for laps recorded before it or without tyre data.
    pub tyres: Option<TyreSummary>,
    /// Lock-ups and wheelspin (#52); absent for laps without wheel speeds.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub events: Option<Vec<WheelEvent>>,
    /// Left out of every stat (#90): its session was excluded.
    pub excluded: bool,
}

/// The stored wheel-events column, tolerant of NULL and of anything unreadable.
fn events_col(v: Option<String>) -> Option<Vec<WheelEvent>> {
    v.and_then(|j| serde_json::from_str(&j).ok())
}

/// The stored tyre summary column, tolerant of NULL and of anything unreadable.
fn tyres_col(v: Option<String>) -> Option<TyreSummary> {
    v.and_then(|j| serde_json::from_str(&j).ok())
}

pub fn open(path: &Path) -> rusqlite::Result<Connection> {
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let conn = Connection::open(path)?;
    conn.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL;")?;
    conn.execute_batch(SCHEMA)?;
    migrate(&conn)?;
    Ok(conn)
}

/// Columns added after the first release; laps recorded before have NULL.
fn migrate(conn: &Connection) -> rusqlite::Result<()> {
    let cols: Vec<String> = conn
        .prepare("SELECT name FROM pragma_table_info('laps')")?
        .query_map([], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    conn.execute_batch("CREATE TABLE IF NOT EXISTS settings (key TEXT PRIMARY KEY, value TEXT NOT NULL)")?;
    crate::goals::create_table(conn)?;
    crate::plan::create_table(conn)?;
    crate::ghost::create_table(conn)?;
    for (name, ty) in [("setup", "TEXT"), ("incar", "TEXT"), ("source", "TEXT NOT NULL DEFAULT 'player'"), ("tag", "TEXT"), ("tyres", "TEXT"), ("events", "TEXT"), ("balance", "TEXT"), ("excluded", "INTEGER NOT NULL DEFAULT 0")] {
        if !cols.iter().any(|c| c == name) {
            conn.execute_batch(&format!("ALTER TABLE laps ADD COLUMN {name} {ty}"))?;
        }
    }
    Ok(())
}

/// Setup text and in-car settings (JSON) to store with a lap.
#[derive(Clone, Debug, Default)]
pub struct LapSetup {
    pub text: Option<String>,
    pub incar: Option<String>,
}

/// Who drove a stored lap: "player", "ai" or "remote"; and why another
/// driver's lap was kept: "fastest", "winner", "fastest winner" or "race".
#[derive(Clone, Debug)]
pub struct Owner {
    pub source: &'static str,
    pub tag: Option<String>,
}

impl Owner {
    pub fn player() -> Self {
        Owner { source: "player", tag: None }
    }
}

pub fn setting(conn: &Connection, key: &str) -> Option<String> {
    conn.query_row("SELECT value FROM settings WHERE key = ?1", [key], |r| r.get(0)).optional().ok().flatten()
}

pub fn set_setting(conn: &Connection, key: &str, value: &str) -> rusqlite::Result<()> {
    conn.execute("INSERT INTO settings (key, value) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET value = excluded.value", [key, value])?;
    Ok(())
}

/// Fastest stored lap by another driver for a car/track: (id, lap_ms).
pub fn fastest_other(conn: &Connection, ctx: &Context) -> rusqlite::Result<Option<(i64, i32)>> {
    conn.query_row(
        "SELECT id, lap_ms FROM laps WHERE game = ?1 AND track = ?2 AND layout = ?3 AND car = ?4
           AND source IN ('ai', 'remote') AND valid = 1 AND kind = 'timed' AND excluded = 0 ORDER BY lap_ms, id LIMIT 1",
        params![ctx.game, ctx.track, ctx.layout, ctx.car],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )
    .optional()
}

/// Drop a "fastest" tag from older other-driver laps of a combo; delete the ones kept only for that.
pub fn retire_fastest(conn: &Connection, ctx: &Context, keep_id: i64) -> rusqlite::Result<()> {
    let w = "game = ?1 AND track = ?2 AND layout = ?3 AND car = ?4 AND id != ?5 AND source IN ('ai', 'remote')";
    conn.execute(&format!("DELETE FROM laps WHERE {w} AND tag = 'fastest'"), params![ctx.game, ctx.track, ctx.layout, ctx.car, keep_id])?;
    conn.execute(&format!("UPDATE laps SET tag = 'winner' WHERE {w} AND tag = 'fastest winner'"), params![ctx.game, ctx.track, ctx.layout, ctx.car, keep_id])?;
    Ok(())
}

/// Mark an already stored other-driver lap as also being the winner's (avoids a duplicate row).
pub fn tag_existing(conn: &Connection, ctx: &Context, lap_number: i32, lap_ms: i32, tag: &str) -> rusqlite::Result<bool> {
    let n = conn.execute(
        "UPDATE laps SET tag = CASE WHEN tag IS NULL THEN ?7 WHEN instr(tag, ?7) > 0 THEN tag ELSE tag || ' ' || ?7 END
          WHERE game = ?1 AND track = ?2 AND layout = ?3 AND car = ?4 AND driver = ?5 AND lap_number = ?6 AND lap_ms = ?8
            AND source IN ('ai', 'remote') AND recorded_at > ?9",
        params![ctx.game, ctx.track, ctx.layout, ctx.car, ctx.driver, lap_number, tag, lap_ms,
                std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64 - 6 * 3_600_000).unwrap_or(0)],
    )?;
    Ok(n > 0)
}

pub fn insert(conn: &Connection, ctx: &Context, lap: &FinishedLap, setup: &LapSetup, owner: &Owner) -> rusqlite::Result<i64> {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0);
    insert_at(conn, ctx, lap, setup, owner, now)
}

/// `insert` with the time the lap was driven given (an imported lap keeps its own).
pub fn insert_at(conn: &Connection, ctx: &Context, lap: &FinishedLap, setup: &LapSetup, owner: &Owner, recorded_at: i64) -> rusqlite::Result<i64> {
    conn.execute(
        "INSERT INTO laps (game, track, layout, car, driver, lap_number, lap_ms, sector_ms, valid, kind,
                           invalid_reason, track_length_m, sample_count, samples, recorded_at, setup, incar, source, tag, tyres, events, balance)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22)",
        params![
            ctx.game,
            ctx.track,
            ctx.layout,
            ctx.car,
            ctx.driver,
            lap.lap_number,
            lap.lap_ms,
            serde_json::to_string(&lap.sector_ms).unwrap_or_else(|_| "[]".into()),
            lap.valid,
            lap.kind.as_str(),
            lap.invalid_reason,
            ctx.track_length_m,
            lap.samples.len() as i64,
            recorder::encode_samples(&lap.samples),
            recorded_at,
            setup.text,
            setup.incar,
            owner.source,
            owner.tag,
            lap.tyres.as_ref().and_then(|t| serde_json::to_string(t).ok()),
            lap.events.as_ref().and_then(|e| serde_json::to_string(e).ok()),
            crate::handling::to_column(&lap.balance),
        ],
    )?;
    let id = conn.last_insert_rowid();
    if owner.source == "player" {
        inherit_excluded(conn, ctx, id, recorded_at, lap.lap_ms)?;
    }
    Ok(id)
}

/// A lap that continues an excluded session (#90) is excluded with it.
fn inherit_excluded(conn: &Connection, ctx: &Context, id: i64, recorded_at: i64, lap_ms: i32) -> rusqlite::Result<()> {
    conn.execute(
        "UPDATE laps SET excluded = 1 WHERE id = ?1 AND EXISTS (
           SELECT 1 FROM (SELECT excluded, recorded_at FROM laps
                           WHERE source = 'player' AND game = ?2 AND track = ?3 AND layout = ?4 AND car = ?5
                             AND id != ?1 AND recorded_at <= ?6 ORDER BY recorded_at DESC, id DESC LIMIT 1)
            WHERE excluded != 0 AND recorded_at >= ?7)",
        params![id, ctx.game, ctx.track, ctx.layout, ctx.car, recorded_at, recorded_at - lap_ms as i64 - crate::sessions::SESSION_GAP_MS],
    )?;
    Ok(())
}

/// An already imported lap with the same car/track, driver, time and date.
pub fn find_import(conn: &Connection, ctx: &Context, lap_ms: i32, recorded_at: i64) -> rusqlite::Result<Option<i64>> {
    conn.query_row(
        "SELECT id FROM laps WHERE source = 'import' AND game = ?1 AND track = ?2 AND layout = ?3 AND car = ?4
           AND driver = ?5 AND lap_ms = ?6 AND recorded_at = ?7 LIMIT 1",
        params![ctx.game, ctx.track, ctx.layout, ctx.car, ctx.driver, lap_ms, recorded_at],
        |r| r.get(0),
    )
    .optional()
}

pub fn list(conn: &Connection, limit: i64) -> rusqlite::Result<Vec<LapRow>> {
    let mut stmt = conn.prepare(
        "SELECT l.id, l.game, l.track, l.layout, l.car, l.lap_number, l.lap_ms, l.sector_ms, l.valid, l.kind,
                l.invalid_reason, l.track_length_m, l.sample_count, l.recorded_at,
                COALESCE(l.id = (SELECT b.id FROM laps b
                         WHERE b.game = l.game AND b.track = l.track AND b.layout = l.layout AND b.car = l.car
                           AND b.valid = 1 AND b.source = 'player' AND b.excluded = 0
                         ORDER BY b.lap_ms, b.id LIMIT 1), 0),
                l.setup IS NOT NULL, l.driver, l.source, l.tag, l.tyres, l.events, l.excluded
         FROM laps l ORDER BY l.id DESC LIMIT ?1",
    )?;
    let rows = stmt.query_map([limit], |r| {
        let sectors: String = r.get(7)?;
        Ok(LapRow {
            id: r.get(0)?,
            game: r.get(1)?,
            track: r.get(2)?,
            layout: r.get(3)?,
            car: r.get(4)?,
            lap_number: r.get(5)?,
            lap_ms: r.get(6)?,
            sector_ms: serde_json::from_str(&sectors).unwrap_or_default(),
            valid: r.get(8)?,
            kind: r.get(9)?,
            invalid_reason: r.get(10)?,
            track_length_m: r.get(11)?,
            sample_count: r.get(12)?,
            recorded_at: r.get(13)?,
            personal_best: r.get(14)?,
            has_setup: r.get(15)?,
            driver: r.get(16)?,
            source: r.get(17)?,
            tag: r.get(18)?,
            tyres: tyres_col(r.get(19)?),
            events: events_col(r.get(20)?),
            excluded: r.get(21)?,
        })
    })?;
    rows.collect()
}

/// The fastest valid timed lap for a car/track: (id, lap_ms, samples blob).
pub fn best_lap(conn: &Connection, ctx: &Context) -> rusqlite::Result<Option<(i64, i32, Vec<u8>)>> {
    conn.query_row(
        "SELECT id, lap_ms, samples FROM laps
          WHERE game = ?1 AND track = ?2 AND layout = ?3 AND car = ?4 AND valid = 1 AND kind = 'timed' AND source = 'player' AND excluded = 0
          ORDER BY lap_ms, id LIMIT 1",
        params![ctx.game, ctx.track, ctx.layout, ctx.car],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )
    .optional()
}

/// A lap's stored setup: (INI text, in-car settings JSON).
pub fn lap_setup(conn: &Connection, id: i64) -> rusqlite::Result<Option<(Option<String>, Option<String>)>> {
    conn.query_row("SELECT setup, incar FROM laps WHERE id = ?1", [id], |r| Ok((r.get(0)?, r.get(1)?))).optional()
}

/// One lap's car/track context, lap time and samples (for the ideal-lap request).
pub fn lap_with_context(conn: &Connection, id: i64) -> rusqlite::Result<Option<(Context, i32, Vec<u8>)>> {
    conn.query_row(
        "SELECT game, track, layout, car, driver, track_length_m, lap_ms, samples FROM laps WHERE id = ?1",
        [id],
        |r| {
            Ok((
                Context { game: r.get(0)?, track: r.get(1)?, layout: r.get(2)?, car: r.get(3)?, driver: r.get(4)?, track_length_m: r.get(5)? },
                r.get(6)?,
                r.get(7)?,
            ))
        },
    )
    .optional()
}

/// Every valid timed lap of a car/track: (id, lap_ms, sector_ms, samples).
pub fn valid_laps(conn: &Connection, ctx: &Context) -> rusqlite::Result<Vec<(i64, i32, Vec<i32>, Vec<u8>)>> {
    let mut stmt = conn.prepare(
        "SELECT id, lap_ms, sector_ms, samples FROM laps
          WHERE game = ?1 AND track = ?2 AND layout = ?3 AND car = ?4 AND valid = 1 AND kind = 'timed' AND source = 'player' AND excluded = 0",
    )?;
    let rows = stmt.query_map(params![ctx.game, ctx.track, ctx.layout, ctx.car], |r| {
        let sectors: String = r.get(2)?;
        Ok((r.get(0)?, r.get(1)?, serde_json::from_str(&sectors).unwrap_or_default(), r.get(3)?))
    })?;
    rows.collect()
}

/// Timed laps driven at a track by anyone, fastest first (valid ones before
/// invalid), for building approximate track edges: samples only.
pub fn track_paths(conn: &Connection, game: &str, track: &str, layout: &str, limit: i64) -> rusqlite::Result<Vec<Vec<u8>>> {
    let mut stmt = conn.prepare(
        "SELECT samples FROM laps
          WHERE game = ?1 AND track = ?2 AND layout = ?3 AND kind = 'timed' AND source != 'ghost'
          ORDER BY valid DESC, lap_ms ASC LIMIT ?4",
    )?;
    let rows = stmt.query_map(params![game, track, layout, limit], |r| r.get(0))?;
    rows.collect()
}

/// One of the player's laps without its samples (for sessions and the setup lab).
#[derive(Clone, Debug)]
pub struct PlayerLap {
    pub id: i64,
    pub game: String,
    pub track: String,
    pub layout: String,
    pub car: String,
    pub lap_number: i32,
    pub lap_ms: i32,
    pub sector_ms: Vec<i32>,
    pub valid: bool,
    /// "timed", "outlap" or "partial".
    pub kind: String,
    pub invalid_reason: Option<String>,
    pub track_length_m: f32,
    /// Unix ms when the lap ended.
    pub recorded_at: i64,
    pub setup: Option<String>,
    pub incar: Option<String>,
    pub tyres: Option<TyreSummary>,
}

impl PlayerLap {
    pub fn combo(&self) -> (&str, &str, &str, &str) {
        (&self.game, &self.track, &self.layout, &self.car)
    }
    /// A full lap with a valid time: what averages and bests are made of.
    pub fn counts(&self) -> bool {
        self.valid && self.kind == "timed"
    }
}

/// Every lap the player drove that counts in stats (excluded sessions left out, #90), oldest first.
pub fn player_laps(conn: &Connection) -> rusqlite::Result<Vec<PlayerLap>> {
    player_laps_where(conn, "source = 'player' AND excluded = 0")
}

/// Every lap the player drove, excluded ones too, and the ids of the excluded
/// ones: for the sessions list, which shows excluded sessions greyed out.
pub fn player_laps_with_excluded(conn: &Connection) -> rusqlite::Result<(Vec<PlayerLap>, std::collections::HashSet<i64>)> {
    let laps = player_laps_where(conn, "source = 'player'")?;
    let mut stmt = conn.prepare("SELECT id FROM laps WHERE source = 'player' AND excluded != 0")?;
    let ids = stmt.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
    Ok((laps, ids))
}

fn player_laps_where(conn: &Connection, filter: &str) -> rusqlite::Result<Vec<PlayerLap>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT id, game, track, layout, car, lap_number, lap_ms, sector_ms, valid, kind, invalid_reason,
                track_length_m, recorded_at, setup, incar, tyres
           FROM laps WHERE {filter} ORDER BY recorded_at, id",
    ))?;
    let rows = stmt.query_map([], |r| {
        let sectors: String = r.get(7)?;
        Ok(PlayerLap {
            id: r.get(0)?,
            game: r.get(1)?,
            track: r.get(2)?,
            layout: r.get(3)?,
            car: r.get(4)?,
            lap_number: r.get(5)?,
            lap_ms: r.get(6)?,
            sector_ms: serde_json::from_str(&sectors).unwrap_or_default(),
            valid: r.get(8)?,
            kind: r.get(9)?,
            invalid_reason: r.get(10)?,
            track_length_m: r.get(11)?,
            recorded_at: r.get(12)?,
            setup: r.get(13)?,
            incar: r.get(14)?,
            tyres: tyres_col(r.get(15)?),
        })
    })?;
    rows.collect()
}

/// Samples of one lap as named columns.
pub fn samples(conn: &Connection, id: i64) -> rusqlite::Result<Option<serde_json::Value>> {
    let blob: Option<Vec<u8>> = conn.query_row("SELECT samples FROM laps WHERE id = ?1", [id], |r| r.get(0)).optional()?;
    Ok(blob.map(|b| {
        let cols = recorder::decode_columns(&b);
        let map: serde_json::Map<String, serde_json::Value> =
            recorder::FIELDS.iter().zip(cols).map(|(k, v)| (k.to_string(), serde_json::json!(v))).collect();
        serde_json::Value::Object(map)
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::recorder::{LapKind, Sample, WheelRange};

    fn lap(ms: i32, valid: bool) -> FinishedLap {
        FinishedLap {
            lap_number: 1,
            lap_ms: ms,
            sector_ms: vec![ms / 2, ms - ms / 2],
            valid,
            kind: LapKind::Timed,
            invalid_reason: (!valid).then(|| "cut".into()),
            samples: vec![Sample { speed_kmh: 150.0, ..Default::default() }; 3],
            tyres: None,
            events: None,
            balance: None,
        }
    }

    #[test]
    fn insert_list_samples_and_best() {
        let conn = open(Path::new(":memory:")).unwrap();
        let ctx = Context { game: "ac".into(), track: "spa".into(), layout: "".into(), car: "gt3".into(), driver: "".into(), track_length_m: 7004.0 };
        let none = LapSetup::default();
        insert(&conn, &ctx, &lap(140_000, true), &none, &Owner::player()).unwrap();
        let fast_invalid = insert(&conn, &ctx, &lap(130_000, false), &none, &Owner::player()).unwrap();
        let with = LapSetup { text: Some("[WING_1]\nVALUE=3\n".into()), incar: Some("{}".into()) };
        let best = insert(&conn, &ctx, &lap(138_500, true), &with, &Owner::player()).unwrap();
        let rows = list(&conn, 10).unwrap();
        assert_eq!(rows.len(), 3);
        let pb: Vec<i64> = rows.iter().filter(|r| r.personal_best).map(|r| r.id).collect();
        assert_eq!(pb, vec![best], "an invalid lap is never the personal best");
        assert!(rows.iter().any(|r| r.id == fast_invalid && !r.valid));
        let s = samples(&conn, best).unwrap().unwrap();
        assert_eq!(s["speed_kmh"], serde_json::json!([150.0, 150.0, 150.0]));
        assert!(samples(&conn, 999).unwrap().is_none());
        assert!(rows.iter().find(|r| r.id == best).unwrap().has_setup);
        assert_eq!(lap_setup(&conn, best).unwrap().unwrap().0.as_deref(), Some("[WING_1]\nVALUE=3\n"));
    }

    /// Another driver's faster lap is never the player's personal best or reference.
    #[test]
    fn other_drivers_do_not_set_the_personal_best() {
        let conn = open(Path::new(":memory:")).unwrap();
        let ctx = Context { game: "ac".into(), track: "spa".into(), layout: "".into(), car: "gt3".into(), driver: "Me".into(), track_length_m: 7004.0 };
        let mine = insert(&conn, &ctx, &lap(140_000, true), &LapSetup::default(), &Owner::player()).unwrap();
        let ai = Owner { source: "ai", tag: Some("fastest".into()) };
        let theirs = insert(&conn, &ctx, &lap(135_000, true), &LapSetup::default(), &ai).unwrap();
        let rows = list(&conn, 10).unwrap();
        assert!(rows.iter().find(|r| r.id == mine).unwrap().personal_best);
        assert!(!rows.iter().find(|r| r.id == theirs).unwrap().personal_best);
        assert_eq!(best_lap(&conn, &ctx).unwrap().unwrap().0, mine);
        assert_eq!(fastest_other(&conn, &ctx).unwrap().unwrap().0, theirs);
        // A newer fastest retires the old one.
        let newer = insert(&conn, &ctx, &lap(134_000, true), &LapSetup::default(), &ai).unwrap();
        retire_fastest(&conn, &ctx, newer).unwrap();
        assert_eq!(list(&conn, 10).unwrap().len(), 2);
        set_setting(&conn, "keep_all_cars", "true").unwrap();
        assert_eq!(setting(&conn, "keep_all_cars").as_deref(), Some("true"));
    }

    /// A database from before setup capture gains the columns on open.
    #[test]
    fn migrates_old_schema() {
        let dir = std::env::temp_dir().join(format!("laptrace-mig-{}", std::process::id()));
        let path = dir.join("old.db");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let old = Connection::open(&path).unwrap();
        old.execute_batch(SCHEMA).unwrap();
        drop(old);
        let conn = open(&path).unwrap();
        let n: i64 = conn.query_row("SELECT count(*) FROM pragma_table_info('laps') WHERE name IN ('setup','incar','source','tag','tyres','events','excluded')", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 7);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A database from before tyre summaries (#36) gains the column; its laps keep NULL.
    #[test]
    fn migrates_db_without_tyres_and_keeps_old_rows() {
        let dir = std::env::temp_dir().join(format!("laptrace-mig-tyres-{}", std::process::id()));
        let path = dir.join("old.db");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let old = Connection::open(&path).unwrap();
        old.execute_batch(SCHEMA).unwrap();
        for (c, ty) in [("setup", "TEXT"), ("incar", "TEXT"), ("source", "TEXT NOT NULL DEFAULT 'player'"), ("tag", "TEXT")] {
            old.execute_batch(&format!("ALTER TABLE laps ADD COLUMN {c} {ty}")).unwrap();
        }
        old.execute(
            "INSERT INTO laps (game, track, car, lap_number, lap_ms, sector_ms, valid, kind, invalid_reason, sample_count, samples, recorded_at)
             VALUES ('ac', 'lime_rock', 'mx5', 3, 61000, '[]', 0, 'outlap', 'out lap', 0, x'', 1)",
            [],
        )
        .unwrap();
        drop(old);
        let conn = open(&path).unwrap();
        let ctx = Context { game: "ac".into(), track: "lime_rock".into(), layout: "".into(), car: "mx5".into(), driver: "".into(), track_length_m: 2400.0 };
        let mut l = lap(60_000, true);
        let psi = WheelRange { start: [26.0; 4], end: [27.5; 4], max: [27.6; 4] };
        l.tyres = Some(TyreSummary { psi: Some(psi), core_c: None, wear_end: Some([99.0; 4]), brake_max_c: Some([500.0; 4]) });
        let id = insert(&conn, &ctx, &l, &LapSetup::default(), &Owner::player()).unwrap();
        let mut part = lap(30_000, false);
        part.kind = LapKind::Partial;
        insert(&conn, &ctx, &part, &LapSetup::default(), &Owner::player()).unwrap();
        let rows = list(&conn, 10).unwrap();
        assert_eq!(rows.len(), 3);
        let old_row = rows.iter().find(|r| r.lap_number == 3).unwrap();
        assert_eq!((old_row.kind.as_str(), old_row.tyres.is_none()), ("outlap", true), "old rows are left as they were");
        assert_eq!(rows.iter().find(|r| r.id == id).unwrap().tyres.as_ref().unwrap().psi, Some(psi));
        assert!(rows.iter().any(|r| r.kind == "partial"));
        let players = player_laps(&conn).unwrap();
        assert_eq!(players.iter().find(|p| p.id == id).unwrap().tyres.as_ref().unwrap().brake_max_c, Some([500.0; 4]));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A car/track with only invalid laps has no personal best; listing must still work.
    #[test]
    fn list_with_no_valid_lap_for_a_combo() {
        let conn = open(Path::new(":memory:")).unwrap();
        let ctx = Context { game: "ac".into(), track: "monza".into(), layout: "".into(), car: "f40".into(), driver: "".into(), track_length_m: 5793.0 };
        insert(&conn, &ctx, &lap(120_000, false), &LapSetup::default(), &Owner::player()).unwrap();
        let rows = list(&conn, 10).unwrap();
        assert_eq!(rows.len(), 1);
        assert!(!rows[0].personal_best);
    }

    /// An excluded lap (#90) is never the personal best, the reference, an
    /// ideal-lap input, a fastest other driver or a player lap; restoring brings it back.
    #[test]
    fn excluded_laps_do_not_count() {
        let conn = open(Path::new(":memory:")).unwrap();
        let ctx = Context { game: "ac".into(), track: "spa".into(), layout: "".into(), car: "gt3".into(), driver: "".into(), track_length_m: 7004.0 };
        let slow = insert(&conn, &ctx, &lap(140_000, true), &LapSetup::default(), &Owner::player()).unwrap();
        let fast = insert(&conn, &ctx, &lap(130_000, true), &LapSetup::default(), &Owner::player()).unwrap();
        let ai = insert(&conn, &ctx, &lap(125_000, true), &LapSetup::default(), &Owner { source: "ai", tag: Some("fastest".into()) }).unwrap();
        assert_eq!(best_lap(&conn, &ctx).unwrap().unwrap().0, fast);
        conn.execute("UPDATE laps SET excluded = 1 WHERE id IN (?1, ?2)", [fast, ai]).unwrap();
        assert_eq!(best_lap(&conn, &ctx).unwrap().unwrap().0, slow, "the excluded PB no longer counts");
        assert_eq!(valid_laps(&conn, &ctx).unwrap().iter().map(|l| l.0).collect::<Vec<_>>(), vec![slow]);
        assert!(fastest_other(&conn, &ctx).unwrap().is_none());
        assert_eq!(player_laps(&conn).unwrap().iter().map(|l| l.id).collect::<Vec<_>>(), vec![slow]);
        let (all, ex) = player_laps_with_excluded(&conn).unwrap();
        assert_eq!((all.len(), ex.into_iter().collect::<Vec<_>>()), (2, vec![fast]));
        let rows = list(&conn, 10).unwrap();
        let row = |id| rows.iter().find(|r| r.id == id).unwrap();
        assert!(row(fast).excluded && !row(fast).personal_best);
        assert!(row(slow).personal_best && !row(slow).excluded);
        conn.execute("UPDATE laps SET excluded = 0", []).unwrap();
        assert_eq!(best_lap(&conn, &ctx).unwrap().unwrap().0, fast);
    }

    /// Wheel events (#52) round-trip through the events column; a lap without
    /// wheel data stores NULL and lists none.
    #[test]
    fn wheel_events_are_stored_with_the_lap() {
        use crate::lockups::Kind;
        let conn = open(Path::new(":memory:")).unwrap();
        let ctx = Context { game: "ac".into(), track: "spa".into(), layout: "".into(), car: "gt3".into(), driver: "".into(), track_length_m: 7004.0 };
        let mut l = lap(140_000, true);
        let ev = WheelEvent { pos: 0.42, wheel: 1, kind: Kind::Lock, speed_kmh: 182.0, duration_ms: 240, x: 10.0, z: -5.0 };
        l.events = Some(vec![ev.clone()]);
        let with = insert(&conn, &ctx, &l, &LapSetup::default(), &Owner::player()).unwrap();
        let without = insert(&conn, &ctx, &lap(141_000, true), &LapSetup::default(), &Owner::player()).unwrap();
        let rows = list(&conn, 10).unwrap();
        assert_eq!(rows.iter().find(|r| r.id == with).unwrap().events, Some(vec![ev]));
        let none = rows.iter().find(|r| r.id == without).unwrap();
        assert!(none.events.is_none());
        assert!(serde_json::to_value(none).unwrap().get("events").is_none());
        let json = serde_json::to_value(rows.iter().find(|r| r.id == with).unwrap()).unwrap();
        assert_eq!(json["events"][0]["kind"], "lock");
    }
}
