//! Clips cut from the OBS recordings (#305, step 2).
//!
//! A clip is a moment (moments.rs) or a whole lap, cut out of the recording
//! that holds it with a few seconds before and after. ffmpeg copies the
//! streams (no re-encode): the cut starts at the keyframe at or before the
//! lead-in, so a clip can start up to one keyframe interval (OBS: 2 s) early.
//! Only when the copy fails (a codec MP4 cannot hold, a damaged file) is it
//! re-encoded with x264. Clips are written to the clips folder (Settings →
//! Video; default `<recording folder>/clips`) and listed in the `clips` table.
//! Nothing leaves the machine.
//!
//! With the telemetry overlay or in 9:16 the clip is re-encoded instead
//! (clipreel.rs, #305 steps 3–4), which also makes the session reel.
//!
//! ffmpeg is found as `LAPTRACE_FFMPEG`, else beside the server's exe
//! (the Windows zip), else on PATH — `ffmpeg` on Linux, `ffmpeg.exe` on Windows.

use crate::moments::{self, Moment};
use crate::store;
use crate::video;
use crate::Shared;
use axum::body::Body;
use axum::extract::{Path as UrlPath, Query, State};
use axum::http::{Request, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::Command;

const SETTINGS_KEY: &str = "clip_settings";
/// Longest clip cut in one go (a long battle is trimmed to its last part).
pub const MAX_CLIP_S: f64 = 600.0;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Settings {
    /// Where clips are written; empty = `<recording folder>/clips`.
    pub dir: String,
    /// Seconds of video before the moment…
    pub lead_s: f64,
    /// …and after it.
    pub tail_s: f64,
}

impl Default for Settings {
    fn default() -> Self {
        Settings { dir: String::new(), lead_s: 3.0, tail_s: 3.0 }
    }
}

pub fn load(conn: &Connection) -> Settings {
    store::setting(conn, SETTINGS_KEY).and_then(|j| serde_json::from_str(&j).ok()).unwrap_or_default()
}

/// The folder clips go to: the setting, else `clips` in the recording folder.
pub fn clips_dir(s: &Settings, video_dir: &str) -> PathBuf {
    if s.dir.trim().is_empty() {
        Path::new(video_dir).join("clips")
    } else {
        PathBuf::from(s.dir.trim())
    }
}

pub fn ensure(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS clips (
            id           INTEGER PRIMARY KEY,
            path         TEXT    NOT NULL UNIQUE,
            recording_id INTEGER,
            kind         TEXT    NOT NULL,     -- a moment kind, or lap
            title        TEXT    NOT NULL,
            detail       TEXT    NOT NULL DEFAULT '',
            session_key  INTEGER,
            lap_id       INTEGER,
            start_ms     INTEGER NOT NULL,     -- the moment, unix ms (without lead-in/out)
            end_ms       INTEGER NOT NULL,
            clip_s       REAL    NOT NULL DEFAULT 0,
            bytes        INTEGER NOT NULL DEFAULT 0,
            reencoded    INTEGER NOT NULL DEFAULT 0,
            created_ms   INTEGER NOT NULL
        );
        CREATE INDEX IF NOT EXISTS clips_session ON clips (session_key);",
    )?;
    // "", overlay, phone, phone-overlay (#305 steps 3–4).
    let has: bool = conn.query_row("SELECT COUNT(*) FROM pragma_table_info('clips') WHERE name = 'variant'", [], |r| r.get::<_, i64>(0)).map(|n| n > 0)?;
    if !has {
        conn.execute_batch("ALTER TABLE clips ADD COLUMN variant TEXT NOT NULL DEFAULT ''")?;
    }
    Ok(())
}

pub(crate) fn open(db: &Path) -> rusqlite::Result<Connection> {
    let conn = store::open(db)?;
    ensure(&conn)?;
    video::create_table(&conn)?;
    Ok(conn)
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Clip {
    pub id: i64,
    pub path: String,
    pub recording_id: Option<i64>,
    pub kind: String,
    pub title: String,
    pub detail: String,
    pub session_key: Option<i64>,
    pub lap_id: Option<i64>,
    pub start_ms: i64,
    pub end_ms: i64,
    pub clip_s: f64,
    pub bytes: i64,
    pub reencoded: bool,
    pub created_ms: i64,
    /// "", "overlay", "phone" or "phone-overlay".
    pub variant: String,
    /// The file is still there.
    pub exists: bool,
}

const COLS: &str = "id, path, recording_id, kind, title, detail, session_key, lap_id, start_ms, end_ms, clip_s, bytes, reencoded, created_ms, variant";

fn row(r: &rusqlite::Row) -> rusqlite::Result<Clip> {
    let path: String = r.get(1)?;
    Ok(Clip {
        id: r.get(0)?,
        exists: Path::new(&path).exists(),
        path,
        recording_id: r.get(2)?,
        kind: r.get(3)?,
        title: r.get(4)?,
        detail: r.get(5)?,
        session_key: r.get(6)?,
        lap_id: r.get(7)?,
        start_ms: r.get(8)?,
        end_ms: r.get(9)?,
        clip_s: r.get(10)?,
        bytes: r.get(11)?,
        reencoded: r.get::<_, i64>(12)? != 0,
        created_ms: r.get(13)?,
        variant: r.get(14)?,
    })
}

pub fn list(conn: &Connection, session: Option<i64>) -> rusqlite::Result<Vec<Clip>> {
    match session {
        Some(k) => conn.prepare(&format!("SELECT {COLS} FROM clips WHERE session_key = ?1 ORDER BY start_ms DESC, id DESC"))?.query_map([k], row)?.collect(),
        None => conn.prepare(&format!("SELECT {COLS} FROM clips ORDER BY created_ms DESC, id DESC"))?.query_map([], row)?.collect(),
    }
}

pub(crate) fn get(conn: &Connection, id: i64) -> rusqlite::Result<Option<Clip>> {
    conn.query_row(&format!("SELECT {COLS} FROM clips WHERE id = ?1"), [id], row).optional()
}

// ------------------------------------------------------------------ pure parts (tested)

/// The part of the recording to cut, seconds: the moment with the lead-in and
/// lead-out, kept inside the file and under `MAX_CLIP_S` (the end is kept).
pub fn cut_range(start_s: f64, end_s: f64, duration_s: f64, lead_s: f64, tail_s: f64) -> Option<(f64, f64)> {
    let mut a = (start_s - lead_s.max(0.0)).max(0.0);
    let mut b = end_s + tail_s.max(0.0);
    if duration_s > 0.0 {
        b = b.min(duration_s);
        a = a.min(duration_s);
    }
    if b - a > MAX_CLIP_S {
        a = b - MAX_CLIP_S;
    }
    (b - a >= 0.5).then_some((a, b))
}

/// A file name that is safe on Linux and Windows: letters, digits, '-', '_'.
pub fn safe_name(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.ends_with('-') && !out.is_empty() {
            out.push('-');
        }
    }
    out.trim_end_matches('-').chars().take(60).collect()
}

/// "2026-12-03_18-04-05 monza pb-1-12" style name, unique per moment.
pub fn clip_name(track: &str, m: &Moment, local_stamp: &str) -> String {
    let lap = m.lap_number.map(|n| format!("-lap{n}")).unwrap_or_default();
    format!("{local_stamp} {} {}{lap}", safe_name(track), safe_name(m.kind))
}

/// ffmpeg arguments: stream copy (`copy` true) or x264/AAC re-encode.
pub fn ffmpeg_args(input: &Path, output: &Path, from_s: f64, len_s: f64, copy: bool) -> Vec<String> {
    let mut a: Vec<String> = ["-hide_banner", "-loglevel", "error", "-nostdin", "-y", "-ss"].iter().map(|s| s.to_string()).collect();
    a.push(format!("{from_s:.3}"));
    a.push("-i".into());
    a.push(input.to_string_lossy().into_owned());
    a.push("-t".into());
    a.push(format!("{len_s:.3}"));
    a.extend(["-map", "0:v:0?", "-map", "0:a?"].iter().map(|s| s.to_string()));
    if copy {
        a.extend(["-c", "copy", "-avoid_negative_ts", "make_zero"].iter().map(|s| s.to_string()));
    } else {
        a.extend(["-c:v", "libx264", "-preset", "veryfast", "-crf", "20", "-pix_fmt", "yuv420p", "-c:a", "aac", "-b:a", "160k"].iter().map(|s| s.to_string()));
    }
    if output.extension().is_some_and(|e| e.eq_ignore_ascii_case("mp4")) {
        a.extend(["-movflags", "+faststart"].iter().map(|s| s.to_string()));
    }
    a.push(output.to_string_lossy().into_owned());
    a
}

// ------------------------------------------------------------------ ffmpeg

pub fn ffmpeg_bin() -> PathBuf {
    if let Ok(p) = std::env::var("LAPTRACE_FFMPEG") {
        if !p.is_empty() {
            return PathBuf::from(p);
        }
    }
    let exe = if cfg!(windows) { "ffmpeg.exe" } else { "ffmpeg" };
    if let Some(beside) = std::env::current_exe().ok().and_then(|e| e.parent().map(|d| d.join(exe))).filter(|p| p.is_file()) {
        return beside;
    }
    PathBuf::from(exe)
}

pub(crate) fn command(bin: &Path) -> Command {
    #[allow(unused_mut)]
    let mut c = Command::new(bin);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW: no console flashing up
    }
    c
}

/// Is ffmpeg there? Its version line, or why not.
pub fn ffmpeg_version() -> Result<String, String> {
    let bin = ffmpeg_bin();
    let out = command(&bin).arg("-version").output().map_err(|e| format!("{}: {e}", bin.display()))?;
    let s = String::from_utf8_lossy(&out.stdout);
    s.lines().next().map(|l| l.to_string()).filter(|l| !l.is_empty()).ok_or_else(|| "ffmpeg gave no version".into())
}

pub(crate) fn run_ffmpeg(args: &[String]) -> Result<(), String> {
    let bin = ffmpeg_bin();
    let out = command(&bin).args(args).output().map_err(|e| format!("could not run {}: {e}", bin.display()))?;
    if out.status.success() {
        Ok(())
    } else {
        let err = String::from_utf8_lossy(&out.stderr);
        Err(err.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("ffmpeg failed").to_string())
    }
}

/// ffprobe beside ffmpeg, else on PATH.
pub(crate) fn ffprobe_bin() -> PathBuf {
    let probe = if cfg!(windows) { "ffprobe.exe" } else { "ffprobe" };
    let bin = ffmpeg_bin().with_file_name(probe);
    if bin.is_file() { bin } else { PathBuf::from(probe) }
}

pub(crate) fn probe_s(path: &Path) -> Option<f64> {
    let out = command(&ffprobe_bin()).args(["-v", "error", "-show_entries", "format=duration", "-of", "csv=p=0"]).arg(path).output().ok()?;
    String::from_utf8_lossy(&out.stdout).trim().parse().ok()
}

/// Cut `[from_s, to_s]` of `input` into `out_base` + extension. MP4 by stream
/// copy first, then Matroska by copy (codecs MP4 will not take), then an MP4
/// re-encode. Returns the file written and whether it was re-encoded.
pub fn cut(input: &Path, out_base: &Path, from_s: f64, to_s: f64) -> Result<(PathBuf, bool), String> {
    let len = to_s - from_s;
    let mut last = String::new();
    for (ext, copy) in [("mp4", true), ("mkv", true), ("mp4", false)] {
        let out = out_base.with_extension(ext);
        match run_ffmpeg(&ffmpeg_args(input, &out, from_s, len, copy)) {
            Ok(()) if std::fs::metadata(&out).is_ok_and(|m| m.len() > 0) => return Ok((out, !copy)),
            Ok(()) => last = "ffmpeg wrote an empty file".into(),
            Err(e) => last = e,
        }
        let _ = std::fs::remove_file(&out);
    }
    Err(last)
}

pub(crate) fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

/// "YYYY-MM-DD_HH-MM-SS" (UTC) of a unix ms time: clip names sort by when
/// the moment happened. Civil date from days (Howard Hinnant's algorithm).
pub(crate) fn stamp(ms: i64) -> String {
    let s = ms.div_euclid(1000);
    let (days, rem) = (s.div_euclid(86_400), s.rem_euclid(86_400));
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{y:04}-{m:02}-{d:02}_{:02}-{:02}-{:02}", rem / 3600, rem % 3600 / 60, rem % 60)
}

// ------------------------------------------------------------------ making one

#[derive(Deserialize)]
pub struct NewClip {
    /// A moment from GET /api/moments, by its id…
    pub moment: Option<String>,
    /// …of this session…
    pub session: Option<i64>,
    /// …or of this lap (moment absent = the whole lap).
    pub lap: Option<i64>,
    /// Burn in the telemetry strip (re-encodes).
    #[serde(default)]
    pub overlay: bool,
    /// 9:16, cropped around the centre (re-encodes).
    #[serde(default)]
    pub phone: bool,
}

/// Find the moment, cut it, store it.
pub fn make(conn: &Connection, ac_root: &Path, db_path: &Path, req: &NewClip) -> Result<Clip, (StatusCode, String)> {
    let e500 = |e: rusqlite::Error| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string());
    let rep = match (req.session, req.lap) {
        (Some(s), _) => moments::for_session(conn, ac_root, db_path, s),
        (None, Some(l)) => moments::for_lap(conn, ac_root, db_path, l),
        _ => return Err((StatusCode::BAD_REQUEST, "give session or lap".into())),
    }
    .map_err(e500)?
    .ok_or((StatusCode::NOT_FOUND, "no such session or lap".into()))?;
    let m = match &req.moment {
        Some(id) => rep.moments.iter().find(|m| &m.id == id),
        None => rep.moments.iter().find(|m| m.kind == "lap"),
    }
    .ok_or((StatusCode::NOT_FOUND, "that moment is not there any more".into()))?;
    let v = m.video.as_ref().ok_or((StatusCode::CONFLICT, "no recording holds this moment".into()))?;
    let rec = video::list(conn).map_err(e500)?.into_iter().find(|r| r.id == v.recording_id).ok_or((StatusCode::NOT_FOUND, "recording gone".into()))?;
    if !Path::new(&rec.path).is_file() {
        return Err((StatusCode::NOT_FOUND, format!("recording file missing: {}", rec.path)));
    }
    let s = load(conn);
    let (from, to) = cut_range(v.start_s, v.end_s, v.duration_s, s.lead_s, s.tail_s).ok_or((StatusCode::CONFLICT, "the moment is not inside the recording".into()))?;
    let dir = clips_dir(&s, &video::load(conn).dir);
    std::fs::create_dir_all(&dir).map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, format!("clips folder {}: {e}", dir.display())))?;
    let v = crate::clipreel::variant(req.phone, req.overlay);
    let name = clip_name(&rep.track, m, &stamp(m.start_ms));
    let base = dir.join(if v.is_empty() { name } else { format!("{name}-{v}") });
    let (path, reencoded) = if v.is_empty() {
        cut(Path::new(&rec.path), &base, from, to)
    } else {
        crate::clipreel::render_clip(conn, &rec, from, to, &base, req.phone, req.overlay).map(|p| (p, true))
    }
    .map_err(|e| (StatusCode::BAD_GATEWAY, format!("ffmpeg: {e}")))?;
    let bytes = std::fs::metadata(&path).map(|m| m.len() as i64).unwrap_or(0);
    let clip_s = probe_s(&path).unwrap_or(to - from);
    let p = path.to_string_lossy().into_owned();
    conn.execute(
        "INSERT INTO clips (path, recording_id, kind, title, detail, session_key, lap_id, start_ms, end_ms, clip_s, bytes, reencoded, created_ms, variant)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)
         ON CONFLICT(path) DO UPDATE SET clip_s = excluded.clip_s, bytes = excluded.bytes, reencoded = excluded.reencoded, created_ms = excluded.created_ms",
        params![p, rec.id, m.kind, m.title, m.detail, rep.session, m.lap_id, m.start_ms, m.end_ms, clip_s, bytes, reencoded as i64, now_ms(), v],
    )
    .map_err(e500)?;
    let id: i64 = conn.query_row("SELECT id FROM clips WHERE path = ?1", [&p], |r| r.get(0)).map_err(e500)?;
    get(conn, id).map_err(e500)?.ok_or((StatusCode::INTERNAL_SERVER_ERROR, "clip not stored".into()))
}

// ------------------------------------------------------------------ HTTP

type HttpErr = (StatusCode, String);

fn err500<E: std::fmt::Display>(e: E) -> HttpErr {
    (StatusCode::INTERNAL_SERVER_ERROR, e.to_string())
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Result<T, HttpErr> + Send + 'static) -> Result<T, HttpErr> {
    tokio::task::spawn_blocking(f).await.map_err(err500)?
}

#[derive(Deserialize)]
pub struct ListQuery {
    pub session: Option<i64>,
}

/// GET /api/clips[?session=KEY]: clips, settings, the folder and ffmpeg's state.
pub async fn list_http(State(app): State<Shared>, Query(q): Query<ListQuery>) -> Result<Json<Value>, HttpErr> {
    let db = app.db_path.clone();
    blocking(move || {
        let conn = open(&db).map_err(err500)?;
        let s = load(&conn);
        let dir = clips_dir(&s, &video::load(&conn).dir);
        let ff = ffmpeg_version();
        Ok(Json(json!({
            "settings": s,
            "dir": dir,
            "ffmpeg": ff.as_ref().ok(),
            "ffmpeg_error": ff.err(),
            "clips": list(&conn, q.session).map_err(err500)?,
        })))
    })
    .await
}

/// POST /api/clips {moment, session | lap}: cut a clip.
pub async fn create_http(State(app): State<Shared>, Json(req): Json<NewClip>) -> Result<Json<Clip>, HttpErr> {
    let (root, db) = (app.ac_root.clone(), app.db_path.clone());
    blocking(move || {
        let conn = open(&db).map_err(err500)?;
        make(&conn, &root, &db, &req).map(Json)
    })
    .await
}

/// PUT /api/clips/settings: fields present replace the stored ones.
pub async fn settings_http(State(app): State<Shared>, Json(body): Json<Value>) -> Result<Json<Settings>, HttpErr> {
    let db = app.db_path.clone();
    blocking(move || {
        let conn = open(&db).map_err(err500)?;
        let mut v = serde_json::to_value(load(&conn)).map_err(err500)?;
        if let (Some(base), Some(over)) = (v.as_object_mut(), body.as_object()) {
            for (k, val) in over {
                base.insert(k.clone(), val.clone());
            }
        }
        let s: Settings = serde_json::from_value(v).map_err(|e| (StatusCode::BAD_REQUEST, e.to_string()))?;
        if !(0.0..=60.0).contains(&s.lead_s) || !(0.0..=60.0).contains(&s.tail_s) {
            return Err((StatusCode::BAD_REQUEST, "lead-in and lead-out must be 0–60 s".into()));
        }
        store::set_setting(&conn, SETTINGS_KEY, &serde_json::to_string(&s).map_err(err500)?).map_err(err500)?;
        Ok(Json(s))
    })
    .await
}

/// GET /api/clips/file/{id}: the clip, with range requests for seeking.
pub async fn file_http(State(app): State<Shared>, UrlPath(id): UrlPath<i64>, req: Request<Body>) -> Response {
    use tower::ServiceExt;
    let db = app.db_path.clone();
    let clip = tokio::task::spawn_blocking(move || open(&db).ok().and_then(|c| get(&c, id).ok().flatten())).await.ok().flatten();
    let Some(clip) = clip else { return StatusCode::NOT_FOUND.into_response() };
    let p = PathBuf::from(&clip.path);
    let mime = if p.extension().is_some_and(|e| e.eq_ignore_ascii_case("mkv")) { "video/webm" } else { "video/mp4" };
    let Ok(r) = tower_http::services::ServeFile::new(&p).oneshot(req).await;
    let mut r = r.into_response();
    if r.status().is_success() {
        r.headers_mut().insert(axum::http::header::CONTENT_TYPE, axum::http::HeaderValue::from_static(mime));
    }
    r
}

/// DELETE /api/clips/{id}: delete the file and forget the clip.
pub async fn delete_http(State(app): State<Shared>, UrlPath(id): UrlPath<i64>) -> Result<StatusCode, HttpErr> {
    let db = app.db_path.clone();
    blocking(move || {
        let conn = open(&db).map_err(err500)?;
        let c = get(&conn, id).map_err(err500)?.ok_or((StatusCode::NOT_FOUND, "no such clip".into()))?;
        if Path::new(&c.path).exists() {
            std::fs::remove_file(&c.path).map_err(err500)?;
        }
        conn.execute("DELETE FROM clips WHERE id = ?1", [id]).map_err(err500)?;
        Ok(StatusCode::NO_CONTENT)
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cut_range_adds_lead_and_stays_in_the_file() {
        assert_eq!(cut_range(10.0, 20.0, 100.0, 3.0, 2.0), Some((7.0, 22.0)));
        assert_eq!(cut_range(1.0, 99.0, 100.0, 3.0, 3.0), Some((0.0, 100.0)));
        assert_eq!(cut_range(10.0, 20.0, 0.0, 3.0, 3.0), Some((7.0, 23.0)), "unknown length: no end clamp");
        assert_eq!(cut_range(200.0, 210.0, 100.0, 3.0, 3.0), None, "outside the file");
        let (a, b) = cut_range(0.0, 2000.0, 3000.0, 3.0, 3.0).unwrap();
        assert_eq!((a, b), (2003.0 - MAX_CLIP_S, 2003.0), "a long one keeps its end");
    }

    #[test]
    fn names_are_safe_everywhere() {
        assert_eq!(safe_name("ks_nurburgring / GP (2024)"), "ks-nurburgring-gp-2024");
        assert_eq!(safe_name("Kyalami"), "kyalami");
        let m = Moment { id: "pb-1".into(), kind: "pb", title: String::new(), detail: String::new(), lap_id: Some(3), lap_number: Some(7), start_ms: 0, end_ms: 0, video: None };
        assert_eq!(clip_name("Kyalami", &m, "2026-12-03_18-04-05"), "2026-12-03_18-04-05 kyalami pb-lap7");
        assert_eq!(stamp(1_796_058_661_817), "2026-11-30_17-11-01");
        assert_eq!(stamp(0), "1970-01-01_00-00-00");
    }

    #[test]
    fn ffmpeg_copies_unless_told_and_mp4_starts_fast() {
        let a = ffmpeg_args(Path::new("/v/in.mkv"), Path::new("/c/out.mp4"), 12.5, 30.0, true);
        let s = a.join(" ");
        assert!(s.contains("-ss 12.500 -i /v/in.mkv -t 30.000"), "{s}");
        assert!(s.contains("-c copy") && s.contains("+faststart") && s.ends_with("/c/out.mp4"), "{s}");
        let r = ffmpeg_args(Path::new("/v/in.mkv"), Path::new("/c/out.mkv"), 0.0, 5.0, false).join(" ");
        assert!(r.contains("libx264") && !r.contains("-c copy") && !r.contains("faststart"), "{r}");
    }

    #[test]
    fn clips_folder_defaults_beside_the_recordings() {
        assert_eq!(clips_dir(&Settings::default(), "/data/Videos"), Path::new("/data/Videos/clips"));
        assert_eq!(clips_dir(&Settings { dir: " /x/clips ".into(), ..Default::default() }, "/v"), Path::new("/x/clips"));
    }

    #[test]
    fn stored_and_listed_per_session() {
        let conn = store::open(Path::new(":memory:")).unwrap();
        ensure(&conn).unwrap();
        for (p, k) in [("/c/a.mp4", 1), ("/c/b.mp4", 2)] {
            conn.execute("INSERT INTO clips (path, kind, title, session_key, start_ms, end_ms, created_ms) VALUES (?1, 'pb', 'PB', ?2, 5, 9, 1)", params![p, k]).unwrap();
        }
        assert_eq!(list(&conn, Some(2)).unwrap().iter().map(|c| c.path.as_str()).collect::<Vec<_>>(), vec!["/c/b.mp4"]);
        assert_eq!(list(&conn, None).unwrap().len(), 2);
        assert!(!list(&conn, Some(1)).unwrap()[0].exists);
    }

    #[test]
    fn variant_column_is_added_to_an_old_table_once() {
        let conn = store::open(Path::new(":memory:")).unwrap();
        conn.execute_batch("CREATE TABLE clips (id INTEGER PRIMARY KEY, path TEXT NOT NULL UNIQUE, recording_id INTEGER, kind TEXT NOT NULL, title TEXT NOT NULL, detail TEXT NOT NULL DEFAULT '', session_key INTEGER, lap_id INTEGER, start_ms INTEGER NOT NULL, end_ms INTEGER NOT NULL, clip_s REAL NOT NULL DEFAULT 0, bytes INTEGER NOT NULL DEFAULT 0, reencoded INTEGER NOT NULL DEFAULT 0, created_ms INTEGER NOT NULL);
            INSERT INTO clips (path, kind, title, start_ms, end_ms, created_ms) VALUES ('/c/old.mp4', 'pb', 'PB', 1, 2, 3);").unwrap();
        ensure(&conn).unwrap();
        ensure(&conn).unwrap();
        assert_eq!(list(&conn, None).unwrap()[0].variant, "");
    }

    /// The whole path through a real ffmpeg, when there is one (the Linux CI box has it).
    #[test]
    fn cuts_a_real_file_when_ffmpeg_is_there() {
        if ffmpeg_version().is_err() {
            eprintln!("no ffmpeg: skipped");
            return;
        }
        let dir = std::env::temp_dir().join(format!("laptrace-clips-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("rec.mkv");
        let ok = command(&ffmpeg_bin())
            .args(["-hide_banner", "-loglevel", "error", "-y", "-f", "lavfi", "-i", "testsrc2=size=160x90:rate=30", "-f", "lavfi", "-i", "sine=frequency=440", "-t", "8", "-c:v", "libx264", "-g", "60", "-c:a", "aac"])
            .arg(&src)
            .status()
            .is_ok_and(|s| s.success());
        if !ok {
            eprintln!("ffmpeg cannot make a test file (no libx264?): skipped");
            let _ = std::fs::remove_dir_all(&dir);
            return;
        }
        let (out, reenc) = cut(&src, &dir.join("clip"), 2.0, 5.0).unwrap();
        assert_eq!(out.extension().unwrap(), "mp4");
        assert!(!reenc, "H.264 + AAC is copied, not re-encoded");
        let len = probe_s(&out).unwrap();
        assert!((2.9..=5.1).contains(&len), "clip length {len}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
