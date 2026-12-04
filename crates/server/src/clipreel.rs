//! Re-encoded clips (#305, steps 3 and 4): the telemetry overlay, the 9:16
//! phone variant and the session reel.
//!
//! A plain clip is a stream copy (clips.rs). With the overlay on, or in 9:16,
//! the clip is re-encoded: the recording is scaled to 1920×1080 (letterboxed)
//! or 1080×1920 (cropped around the centre), and clipoverlay.rs's strip is
//! drawn into RGBA frames that are piped into ffmpeg as a second input and
//! overlaid. The encoder is the GPU's when ffmpeg has one that works
//! (NVENC, then AMF on Windows, then Quick Sync), else x264 `fast`; set
//! `LAPTRACE_CLIP_ENCODER=x264` to force the CPU.
//!
//! The reel: the session's moments ranked (finish, PB, overtakes, battles,
//! fastest sectors, incidents), each trimmed to its few best seconds, picked
//! until about a minute, put back in order, each captioned with its title,
//! after a 3-second title card (track, car, best lap, date). No music: the
//! recording's own sound, silence where there is none.

use crate::clipoverlay::{self, Canvas, Card, LapTrack, Shape};
use crate::clips;
use crate::moments::{self, Moment};
use crate::store;
use crate::video;
use crate::Shared;
use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::Json;
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::OnceLock;

/// Frames per second of everything re-encoded (the overlay layer is drawn at `LAYER_FPS`).
pub const OUT_FPS: u32 = 60;
pub const LAYER_FPS: u32 = 30;
/// Length of the reel's title card.
pub const CARD_S: f64 = 3.0;
/// Default reel length.
pub const REEL_TARGET_S: f64 = 60.0;

// ------------------------------------------------------------------ encoder

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Encoder {
    Nvenc,
    Amf,
    Qsv,
    X264,
}

impl Encoder {
    /// Video codec arguments: about the same quality whichever it is.
    pub fn args(self) -> Vec<String> {
        let a: &[&str] = match self {
            Encoder::Nvenc => &["-c:v", "h264_nvenc", "-preset", "p4", "-rc", "vbr", "-cq", "21", "-b:v", "0", "-pix_fmt", "yuv420p"],
            Encoder::Amf => &["-c:v", "h264_amf", "-quality", "balanced", "-rc", "cqp", "-qp_i", "20", "-qp_p", "22", "-pix_fmt", "yuv420p"],
            Encoder::Qsv => &["-c:v", "h264_qsv", "-global_quality", "21", "-pix_fmt", "nv12"],
            Encoder::X264 => &["-c:v", "libx264", "-preset", "fast", "-crf", "20", "-pix_fmt", "yuv420p"],
        };
        a.iter().map(|s| s.to_string()).collect()
    }
}

/// GPU encoders worth trying on this OS, best first.
pub fn candidates() -> Vec<Encoder> {
    if cfg!(windows) { vec![Encoder::Nvenc, Encoder::Amf, Encoder::Qsv] } else { vec![Encoder::Nvenc, Encoder::Qsv] }
}

/// Does `e` really encode here (listed is not enough: NVENC is listed without an NVIDIA card)?
fn works(e: Encoder) -> bool {
    let mut a: Vec<String> = ["-hide_banner", "-loglevel", "error", "-nostdin", "-f", "lavfi", "-i", "color=c=black:s=320x240:r=30:d=0.2"].iter().map(|s| s.to_string()).collect();
    a.extend(e.args());
    a.extend(["-f", "null", "-"].iter().map(|s| s.to_string()));
    clips::run_ffmpeg(&a).is_ok()
}

/// The encoder to use: `LAPTRACE_CLIP_ENCODER` (x264, nvenc, amf, qsv), else
/// the first GPU one that works, else x264. Found once per run.
pub fn encoder() -> Encoder {
    static PICK: OnceLock<Encoder> = OnceLock::new();
    *PICK.get_or_init(|| {
        match std::env::var("LAPTRACE_CLIP_ENCODER").unwrap_or_default().to_ascii_lowercase().as_str() {
            "x264" | "libx264" | "cpu" => return Encoder::X264,
            "nvenc" => return Encoder::Nvenc,
            "amf" => return Encoder::Amf,
            "qsv" => return Encoder::Qsv,
            _ => {}
        }
        candidates().into_iter().find(|&e| works(e)).unwrap_or(Encoder::X264)
    })
}

// ------------------------------------------------------------------ ffmpeg arguments (pure, tested)

/// Scale the recording into the output frame: letterboxed 16:9, or cropped
/// around the centre for 9:16.
pub fn video_chain(shape: Shape) -> String {
    let (w, h) = shape.frame();
    match shape {
        Shape::Wide => format!("fps={OUT_FPS},scale={w}:{h}:force_original_aspect_ratio=decrease,pad={w}:{h}:(ow-iw)/2:(oh-ih)/2:color=black,setsar=1"),
        Shape::Tall => format!("fps={OUT_FPS},scale={w}:{h}:force_original_aspect_ratio=increase,crop={w}:{h},setsar=1"),
    }
}

/// Where the overlay layer goes: the bottom, above the phone apps' bar in 9:16.
pub fn layer_y(shape: Shape) -> String {
    match shape {
        Shape::Wide => "H-h-24".into(),
        Shape::Tall => "H-h-220".into(),
    }
}

/// Arguments for one segment: `input` from `from_s` for `len_s`, scaled to
/// `shape`, with the RGBA layer from stdin on top, sound from the recording
/// (or silence when it has none), encoded with `enc`.
pub fn segment_args(input: &Path, output: &Path, from_s: f64, len_s: f64, shape: Shape, has_audio: bool, enc: Encoder) -> Vec<String> {
    let (lw, lh) = shape.layer();
    let mut a: Vec<String> = vec!["-hide_banner".into(), "-loglevel".into(), "error".into(), "-y".into()];
    a.extend(["-ss".into(), format!("{from_s:.3}"), "-t".into(), format!("{len_s:.3}"), "-i".into(), input.to_string_lossy().into_owned()]);
    a.extend(["-f", "rawvideo", "-pix_fmt", "rgba"].iter().map(|s| s.to_string()));
    a.extend(["-s".into(), format!("{lw}x{lh}"), "-r".into(), LAYER_FPS.to_string(), "-i".into(), "pipe:0".into()]);
    if !has_audio {
        a.extend(["-f", "lavfi", "-i", "anullsrc=r=48000:cl=stereo"].iter().map(|s| s.to_string()));
    }
    let audio = if has_audio { "[0:a]aresample=48000,aformat=channel_layouts=stereo[a]" } else { "[2:a]anull[a]" };
    a.push("-filter_complex".into());
    a.push(format!("[0:v]{}[bg];[1:v]format=rgba[ov];[bg][ov]overlay=0:{}:eof_action=pass,format=yuv420p[v];{audio}", video_chain(shape), layer_y(shape)));
    a.extend(["-map", "[v]", "-map", "[a]"].iter().map(|s| s.to_string()));
    a.extend(enc.args());
    a.extend(["-c:a", "aac", "-b:a", "160k", "-ar", "48000", "-t"].iter().map(|s| s.to_string()));
    a.push(format!("{len_s:.3}"));
    a.extend(["-movflags", "+faststart"].iter().map(|s| s.to_string()));
    a.push(output.to_string_lossy().into_owned());
    a
}

/// Arguments for a still title card from stdin, with silence, encoded like the segments.
pub fn card_args(output: &Path, len_s: f64, shape: Shape, enc: Encoder) -> Vec<String> {
    let (w, h) = shape.frame();
    let mut a: Vec<String> = ["-hide_banner", "-loglevel", "error", "-y", "-f", "rawvideo", "-pix_fmt", "rgba"].iter().map(|s| s.to_string()).collect();
    a.extend(["-s".into(), format!("{w}x{h}"), "-r".into(), LAYER_FPS.to_string(), "-i".into(), "pipe:0".into()]);
    a.extend(["-f", "lavfi", "-i", "anullsrc=r=48000:cl=stereo", "-vf"].iter().map(|s| s.to_string()));
    a.push(format!("fps={OUT_FPS},format=yuv420p,setsar=1"));
    a.extend(["-map", "0:v", "-map", "1:a"].iter().map(|s| s.to_string()));
    a.extend(enc.args());
    a.extend(["-c:a", "aac", "-b:a", "160k", "-ar", "48000", "-t"].iter().map(|s| s.to_string()));
    a.push(format!("{len_s:.3}"));
    a.push(output.to_string_lossy().into_owned());
    a
}

/// The concat demuxer's list: one `file '…'` line per part, quotes escaped.
pub fn concat_list(parts: &[PathBuf]) -> String {
    parts.iter().map(|p| format!("file '{}'\n", p.to_string_lossy().replace('\'', "'\\''"))).collect()
}

// ------------------------------------------------------------------ running ffmpeg with frames on stdin

/// Run ffmpeg with `args`, writing `frames` RGBA frames from `draw` to its stdin.
fn run_piped(args: &[String], frames: usize, mut draw: impl FnMut(usize) -> Vec<u8>) -> Result<(), String> {
    let bin = clips::ffmpeg_bin();
    let mut child = clips::command(&bin)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("could not run {}: {e}", bin.display()))?;
    // stderr is read on its own thread so a chatty ffmpeg cannot block the frames.
    let mut err = child.stderr.take().unwrap();
    let errs = std::thread::spawn(move || {
        let mut s = String::new();
        let _ = std::io::Read::read_to_string(&mut err, &mut s);
        s
    });
    {
        let mut stdin = child.stdin.take().unwrap();
        for k in 0..frames {
            if stdin.write_all(&draw(k)).is_err() {
                break; // ffmpeg stopped early: its error says why
            }
        }
    }
    let status = child.wait().map_err(|e| e.to_string())?;
    let err = errs.join().unwrap_or_default();
    if status.success() {
        Ok(())
    } else {
        Err(err.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("ffmpeg failed").to_string())
    }
}

fn frames_for(len_s: f64) -> usize {
    (len_s * LAYER_FPS as f64).ceil().max(1.0) as usize
}

/// Run `make` with the chosen encoder; when a GPU encoder fails, once more with x264.
fn with_fallback(mut make: impl FnMut(Encoder) -> Result<(), String>) -> Result<Encoder, String> {
    let e = encoder();
    match make(e) {
        Ok(()) => Ok(e),
        Err(_) if e != Encoder::X264 => make(Encoder::X264).map(|()| Encoder::X264),
        Err(err) => Err(err),
    }
}

/// What one re-encoded segment shows.
pub struct Segment<'a> {
    pub input: &'a Path,
    pub from_s: f64,
    pub len_s: f64,
    /// Unix ms at `from_s` in the recording.
    pub unix_at_from: i64,
    pub caption: &'a str,
}

/// Encode one segment with the strip (when `telemetry`) and its caption.
pub fn render_segment(seg: &Segment, out: &Path, shape: Shape, telemetry: bool, tracks: &[LapTrack]) -> Result<Encoder, String> {
    let has_audio = has_audio(seg.input);
    let (lw, lh) = shape.layer();
    let n = frames_for(seg.len_s);
    with_fallback(|enc| {
        let mut c = Canvas::new(lw, lh);
        run_piped(&segment_args(seg.input, out, seg.from_s, seg.len_s, shape, has_audio, enc), n, |k| {
            let at = seg.unix_at_from + (k as i64 * 1000) / LAYER_FPS as i64;
            let inst = clipoverlay::instant_at(tracks, at);
            clipoverlay::draw_strip(&mut c, shape, inst.as_ref(), seg.caption, telemetry);
            c.px.clone()
        })
    })
}

fn render_card(card: &Card, out: &Path, shape: Shape) -> Result<Encoder, String> {
    let (w, h) = shape.frame();
    let mut c = Canvas::new(w, h);
    clipoverlay::draw_card(&mut c, card);
    with_fallback(|enc| run_piped(&card_args(out, CARD_S, shape, enc), frames_for(CARD_S), |_| c.px.clone()))
}

fn has_audio(path: &Path) -> bool {
    let out = clips::command(&clips::ffprobe_bin()).args(["-v", "error", "-select_streams", "a", "-show_entries", "stream=index", "-of", "csv=p=0"]).arg(path).output();
    out.is_ok_and(|o| !String::from_utf8_lossy(&o.stdout).trim().is_empty())
}

/// Unix ms shown at second `v_s` of a recording (video::video_time_s inverted).
pub fn unix_at(rec: &video::Recording, v_s: f64) -> i64 {
    rec.start_ms - rec.offset_ms + (v_s * 1000.0).round() as i64
}

/// The variant stored with a clip: "", "overlay", "phone" or "phone-overlay".
pub fn variant(phone: bool, overlay: bool) -> &'static str {
    match (phone, overlay) {
        (false, false) => "",
        (false, true) => "overlay",
        (true, false) => "phone",
        (true, true) => "phone-overlay",
    }
}

pub fn shape_of(phone: bool) -> Shape {
    if phone { Shape::Tall } else { Shape::Wide }
}

/// A moment clip with the overlay and/or in 9:16 (clips::make calls this
/// instead of the stream copy). Returns the file written.
pub fn render_clip(conn: &Connection, rec: &video::Recording, from_s: f64, to_s: f64, out_base: &Path, phone: bool, overlay: bool) -> Result<PathBuf, String> {
    let (a, b) = (unix_at(rec, from_s), unix_at(rec, to_s));
    let all = store::player_laps_with_excluded(conn).map_err(|e| e.to_string())?.0;
    let tracks = if overlay { clipoverlay::tracks_between(conn, &all, a, b).map_err(|e| e.to_string())? } else { Vec::new() };
    let out = out_base.with_extension("mp4");
    let seg = Segment { input: Path::new(&rec.path), from_s, len_s: to_s - from_s, unix_at_from: a, caption: "" };
    render_segment(&seg, &out, shape_of(phone), overlay, &tracks).inspect_err(|_| {
        let _ = std::fs::remove_file(&out);
    })?;
    Ok(out)
}

// ------------------------------------------------------------------ the reel: planning (pure, tested)

/// How much a kind of moment is worth in a reel.
pub fn score(kind: &str) -> i32 {
    match kind {
        "finish" => 100,
        "pb" => 90,
        "overtake" => 80,
        "battle" => 60,
        "sector" => 50,
        "spin" => 45,
        "contact" => 40,
        "off" => 35,
        "lost" => 30,
        _ => 0,
    }
}

/// The few seconds of a moment that go in a reel, unix ms.
pub fn trim(m: &Moment) -> (i64, i64) {
    let (s, e) = (m.start_ms, m.end_ms);
    let (a, b) = match m.kind {
        // The run to the line and a moment after it.
        "pb" => (e - 10_000, e + 2_000),
        "sector" => (e - 8_000, e + 1_000),
        // The finish moment is 20 s before the line to 8 s after.
        "finish" => (e - 16_000, e - 4_000),
        // Its last 12 s.
        "battle" => (e - 12_000, e),
        // From just before it happens.
        "contact" | "off" | "spin" => (s + 2_000, (s + 12_000).min(e.max(s + 6_000))),
        _ => (s, e.min(s + 12_000)),
    };
    (a, b)
}

#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct ReelPart {
    pub moment: String,
    pub kind: &'static str,
    pub title: String,
    pub start_ms: i64,
    pub end_ms: i64,
    pub recording_id: i64,
    /// Seconds into the recording.
    pub from_s: f64,
    pub to_s: f64,
}

/// A reel part shorter than this is not worth a cut.
pub const MIN_PART_MS: i64 = 4_000;

/// `[a, b]` less the parts already `taken`: a part that overlaps another
/// loses the overlapping end (or, when it would straddle one, the shorter
/// side). None when too little is left.
pub fn free_span(mut a: i64, mut b: i64, taken: &[(i64, i64)]) -> Option<(i64, i64)> {
    let mut t = taken.to_vec();
    t.sort();
    for (s, e) in t {
        if s < b && a < e {
            if s <= a {
                a = e;
            } else if e >= b {
                b = s;
            } else if s - a >= b - e {
                b = s;
            } else {
                a = e;
            }
        }
    }
    (b - a >= MIN_PART_MS).then_some((a, b))
}

/// The best moments, trimmed, up to about `target_ms`, in the order they
/// happened. A higher-ranked moment keeps its seconds; one that overlaps it
/// keeps what is left, if enough is.
pub fn plan(moments: &[Moment], target_ms: i64) -> Vec<ReelPart> {
    let mut ranked: Vec<&Moment> = moments.iter().filter(|m| m.video.is_some() && score(m.kind) > 0).collect();
    ranked.sort_by_key(|m| (-score(m.kind), m.start_ms));
    let mut out: Vec<ReelPart> = Vec::new();
    let mut total = 0i64;
    for m in ranked {
        if total >= target_ms {
            break;
        }
        let v = m.video.as_ref().unwrap();
        let (a, b) = trim(m);
        let taken: Vec<(i64, i64)> = out.iter().map(|p| (p.start_ms, p.end_ms)).collect();
        let Some((a, b)) = free_span(a, b, &taken) else { continue };
        // Into the recording, kept inside it.
        let to_v = |t: i64| {
            let s = v.start_s + (t - m.start_ms) as f64 / 1000.0;
            if v.duration_s > 0.0 { s.clamp(0.0, v.duration_s) } else { s.max(0.0) }
        };
        let (from_s, to_s) = (to_v(a), to_v(b));
        let len = ((to_s - from_s) * 1000.0) as i64;
        if len < MIN_PART_MS {
            continue;
        }
        // Over the target by a little is fine; a long one that would blow it is skipped.
        if total > 0 && total + len > target_ms + target_ms / 8 {
            continue;
        }
        total += len;
        out.push(ReelPart { moment: m.id.clone(), kind: m.kind, title: m.title.clone(), start_ms: a, end_ms: b, recording_id: v.recording_id, from_s, to_s });
    }
    out.sort_by_key(|p| p.start_ms);
    out
}

pub fn plan_seconds(parts: &[ReelPart]) -> f64 {
    parts.iter().map(|p| p.to_s - p.from_s).sum()
}

/// The caption over a reel part.
pub fn part_caption(p: &ReelPart) -> String {
    p.title.clone()
}

// ------------------------------------------------------------------ the reel: making it

#[derive(Deserialize)]
pub struct NewReel {
    pub session: i64,
    #[serde(default)]
    pub overlay: bool,
    #[serde(default)]
    pub phone: bool,
    pub target_s: Option<f64>,
}

fn http(code: StatusCode) -> impl Fn(String) -> (StatusCode, String) {
    move |e| (code, e)
}

pub fn make_reel(conn: &Connection, ac_root: &Path, db_path: &Path, req: &NewReel) -> Result<clips::Clip, (StatusCode, String)> {
    let e500 = |e: rusqlite::Error| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string());
    let rep = moments::for_session(conn, ac_root, db_path, req.session).map_err(e500)?.ok_or((StatusCode::NOT_FOUND, "no such session".into()))?;
    let target = (req.target_s.unwrap_or(REEL_TARGET_S).clamp(10.0, 600.0) * 1000.0) as i64;
    let parts = plan(&rep.moments, target);
    if parts.is_empty() {
        return Err((StatusCode::CONFLICT, "no moment of this session is in a recording".into()));
    }
    let recs = video::list(conn).map_err(e500)?;
    let all = store::player_laps_with_excluded(conn).map_err(e500)?.0;
    let tracks = if req.overlay {
        let a = parts.first().unwrap().start_ms - 1_000;
        let b = parts.last().unwrap().end_ms + 1_000;
        clipoverlay::tracks_between(conn, &all, a, b).map_err(e500)?
    } else {
        Vec::new()
    };

    let s = clips::load(conn);
    let dir = clips::clips_dir(&s, &video::load(conn).dir);
    std::fs::create_dir_all(&dir).map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, format!("clips folder {}: {e}", dir.display())))?;
    let work = dir.join(format!(".reel-{}-{}", req.session, std::process::id()));
    let _ = std::fs::remove_dir_all(&work);
    std::fs::create_dir_all(&work).map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, format!("{}: {e}", work.display())))?;
    let result = build(conn, &rep, &parts, &recs, &all, &tracks, &work, &dir, req);
    let _ = std::fs::remove_dir_all(&work);
    let path = result?;

    let bytes = std::fs::metadata(&path).map(|m| m.len() as i64).unwrap_or(0);
    let secs = clips::probe_s(&path).unwrap_or(plan_seconds(&parts) + CARD_S);
    let p = path.to_string_lossy().into_owned();
    let detail = format!("{} moments", parts.len());
    conn.execute(
        "INSERT INTO clips (path, recording_id, kind, title, detail, session_key, lap_id, start_ms, end_ms, clip_s, bytes, reencoded, created_ms, variant)
         VALUES (?1, NULL, 'reel', 'Session reel', ?2, ?3, NULL, ?4, ?5, ?6, ?7, 1, ?8, ?9)
         ON CONFLICT(path) DO UPDATE SET detail = excluded.detail, clip_s = excluded.clip_s, bytes = excluded.bytes, start_ms = excluded.start_ms, end_ms = excluded.end_ms, created_ms = excluded.created_ms",
        params![p, detail, rep.session, parts.first().unwrap().start_ms, parts.last().unwrap().end_ms, secs, bytes, clips::now_ms(), variant(req.phone, req.overlay)],
    )
    .map_err(e500)?;
    let id: i64 = conn.query_row("SELECT id FROM clips WHERE path = ?1", [&p], |r| r.get(0)).map_err(e500)?;
    clips::get(conn, id).map_err(e500)?.ok_or((StatusCode::INTERNAL_SERVER_ERROR, "reel not stored".into()))
}

/// The card's lines: car, the session's best lap (and PB when it is one), the date.
pub fn card_lines(car: &str, best_ms: Option<i32>, is_pb: bool, date: &str) -> Vec<String> {
    let mut l = vec![crate::notify::pretty(car)];
    if let Some(b) = best_ms {
        l.push(format!("BEST LAP {}{}", moments::fmt_ms(b as i64), if is_pb { "  PB" } else { "" }));
    }
    l.push(date.to_string());
    l
}

#[allow(clippy::too_many_arguments)]
fn build(conn: &Connection, rep: &moments::MomentsReport, parts: &[ReelPart], recs: &[video::Recording], all: &[store::PlayerLap], tracks: &[LapTrack], work: &Path, dir: &Path, req: &NewReel) -> Result<PathBuf, (StatusCode, String)> {
    let _ = conn;
    let shape = shape_of(req.phone);
    let bad = http(StatusCode::BAD_GATEWAY);
    // Title card.
    let in_session: Vec<&store::PlayerLap> = all.iter().filter(|l| l.combo() == (rep.game.as_str(), rep.track.as_str(), rep.layout.as_str(), rep.car.as_str())).collect();
    let best = in_session.iter().filter(|l| l.counts() && l.recorded_at >= rep.start_ms && l.recorded_at <= rep.end_ms).map(|l| l.lap_ms).min();
    let ever = in_session.iter().filter(|l| l.counts() && l.recorded_at <= rep.end_ms).map(|l| l.lap_ms).min();
    let date = clips::stamp(rep.start_ms)[..10].to_string();
    let lines = card_lines(&rep.car, best, best.is_some() && best == ever, &date);
    let title = crate::notify::pretty(&rep.track);
    let mut files = vec![work.join("00-card.mp4")];
    render_card(&Card { kicker: "SESSION REEL", title: &title, lines: &lines }, &files[0], shape).map_err(|e| bad(format!("title card: {e}")))?;
    // The moments.
    for (i, p) in parts.iter().enumerate() {
        let rec = recs.iter().find(|r| r.id == p.recording_id).ok_or((StatusCode::NOT_FOUND, "recording gone".into()))?;
        if !Path::new(&rec.path).is_file() {
            return Err((StatusCode::NOT_FOUND, format!("recording file missing: {}", rec.path)));
        }
        let out = work.join(format!("{:02}-{}.mp4", i + 1, p.kind));
        let caption = part_caption(p);
        let seg = Segment { input: Path::new(&rec.path), from_s: p.from_s, len_s: p.to_s - p.from_s, unix_at_from: unix_at(rec, p.from_s), caption: &caption };
        render_segment(&seg, &out, shape, req.overlay, tracks).map_err(|e| bad(format!("{}: {e}", p.title)))?;
        files.push(out);
    }
    // Stitched without a second encode: every part has the same codec, size and rate.
    let list = work.join("parts.txt");
    std::fs::write(&list, concat_list(&files)).map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    let v = variant(req.phone, req.overlay);
    let name = format!("{} {} reel{}", clips::stamp(rep.start_ms), clips::safe_name(&rep.track), if v.is_empty() { String::new() } else { format!("-{v}") });
    let out = dir.join(name).with_extension("mp4");
    let mut a: Vec<String> = ["-hide_banner", "-loglevel", "error", "-nostdin", "-y", "-f", "concat", "-safe", "0", "-i"].iter().map(|s| s.to_string()).collect();
    a.push(list.to_string_lossy().into_owned());
    a.extend(["-c", "copy", "-movflags", "+faststart"].iter().map(|s| s.to_string()));
    a.push(out.to_string_lossy().into_owned());
    clips::run_ffmpeg(&a).map_err(|e| bad(format!("joining the parts: {e}")))?;
    Ok(out)
}

// ------------------------------------------------------------------ HTTP

type HttpErr = (StatusCode, String);

fn err500<E: std::fmt::Display>(e: E) -> HttpErr {
    (StatusCode::INTERNAL_SERVER_ERROR, e.to_string())
}

#[derive(Deserialize)]
pub struct PlanQuery {
    pub session: i64,
    pub target_s: Option<f64>,
}

/// GET /api/clips/reel?session=KEY: what a reel of the session would hold.
pub async fn plan_http(State(app): State<Shared>, Query(q): Query<PlanQuery>) -> Result<Json<Value>, HttpErr> {
    let (root, db) = (app.ac_root.clone(), app.db_path.clone());
    tokio::task::spawn_blocking(move || {
        let conn = clips::open(&db).map_err(err500)?;
        let rep = moments::for_session(&conn, &root, &db, q.session).map_err(err500)?.ok_or((StatusCode::NOT_FOUND, "no such session".into()))?;
        let parts = plan(&rep.moments, (q.target_s.unwrap_or(REEL_TARGET_S).clamp(10.0, 600.0) * 1000.0) as i64);
        Ok(Json(json!({ "seconds": plan_seconds(&parts), "card_s": CARD_S, "parts": parts })))
    })
    .await
    .map_err(err500)?
}

/// POST /api/clips/reel {session, overlay, phone, target_s?}: make the reel.
pub async fn create_http(State(app): State<Shared>, Json(req): Json<NewReel>) -> Result<Json<clips::Clip>, HttpErr> {
    let (root, db) = (app.ac_root.clone(), app.db_path.clone());
    tokio::task::spawn_blocking(move || {
        let conn = clips::open(&db).map_err(err500)?;
        make_reel(&conn, &root, &db, &req).map(Json)
    })
    .await
    .map_err(err500)?
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::moments::VideoSpan;

    fn m(kind: &'static str, start_s: i64, end_s: i64) -> Moment {
        let (s, e) = (start_s * 1000, end_s * 1000);
        Moment {
            id: format!("{kind}-{s}"),
            kind,
            title: kind.to_uppercase(),
            detail: String::new(),
            lap_id: None,
            lap_number: None,
            start_ms: s,
            end_ms: e,
            video: Some(VideoSpan { recording_id: 1, start_s: start_s as f64, end_s: end_s as f64, duration_s: 10_000.0 }),
        }
    }

    #[test]
    fn plan_takes_the_best_up_to_a_minute_in_order() {
        let ms = vec![
            m("off", 100, 112),
            m("pb", 200, 290),         // 12 s
            m("overtake", 400, 412),   // 12 s
            m("sector", 500, 530),     // 9 s
            m("lost", 600, 612),       // 12 s
            m("battle", 700, 760),     // 12 s
            m("finish", 2000, 2028),   // 12 s
            m("spin", 800, 815),       // 10 s
        ];
        let p = plan(&ms, 60_000);
        let kinds: Vec<&str> = p.iter().map(|x| x.kind).collect();
        // finish, pb, overtake, battle (48 s), sector (57 s), spin (67 s: within the 1/8 slack), then stop.
        assert_eq!(kinds, vec!["pb", "overtake", "sector", "battle", "spin", "finish"], "{p:?}");
        assert!(p.windows(2).all(|w| w[0].start_ms < w[1].start_ms), "in order");
        let s = plan_seconds(&p);
        assert!((55.0..=68.0).contains(&s), "{s}");
        // PB: its last 10 s and 2 after the line.
        let pb = &p[0];
        assert_eq!((pb.from_s, pb.to_s), (280.0, 292.0));
        // Finish: 8 s before the line to 4 after.
        let f = p.last().unwrap();
        assert_eq!((f.from_s, f.to_s), (2012.0, 2024.0));
    }

    #[test]
    fn plan_skips_overlaps_and_moments_without_video() {
        let mut no_video = m("finish", 50, 78);
        no_video.video = None;
        let ms = vec![no_video, m("overtake", 100, 112), m("battle", 95, 115)];
        let p = plan(&ms, 60_000);
        assert_eq!(p.iter().map(|x| x.kind).collect::<Vec<_>>(), vec!["overtake"], "the battle is left with 3 s: dropped");
        assert!(plan(&[], 60_000).is_empty());
    }

    #[test]
    fn an_overlapping_moment_keeps_what_is_left() {
        // PB trimmed to 190–202 s; the pass (195–207) is ranked lower and keeps 202–207.
        let p = plan(&[m("pb", 110, 200), m("overtake", 195, 207)], 60_000);
        assert_eq!(p.iter().map(|x| (x.kind, x.from_s, x.to_s)).collect::<Vec<_>>(), vec![("pb", 190.0, 202.0), ("overtake", 202.0, 207.0)]);
        assert_eq!(free_span(0, 10_000, &[(4_000, 5_000)]), Some((5_000, 10_000)), "straddling: the longer side");
        assert_eq!(free_span(0, 10_000, &[(0, 7_000)]), None, "3 s left: too short");
        assert_eq!(free_span(0, 10_000, &[]), Some((0, 10_000)));
    }

    #[test]
    fn plan_stays_inside_the_recording() {
        let mut pb = m("pb", 0, 90);
        pb.video = Some(VideoSpan { recording_id: 1, start_s: 5.0, end_s: 95.0, duration_s: 96.0 });
        let p = plan(&[pb], 60_000);
        assert_eq!((p[0].from_s, p[0].to_s), (85.0, 96.0), "clamped to the file's end");
    }

    #[test]
    fn incidents_start_just_before_and_are_short() {
        let mut x = m("spin", 100, 125);
        assert_eq!(trim(&x), (102_000, 112_000));
        x.end_ms = 104_000;
        assert_eq!(trim(&x), (102_000, 106_000), "a short one still gets a few seconds");
    }

    #[test]
    fn segment_args_overlay_and_shape() {
        let a = segment_args(Path::new("/v/in.mkv"), Path::new("/c/out.mp4"), 12.5, 10.0, Shape::Wide, true, Encoder::X264).join(" ");
        assert!(a.contains("-ss 12.500 -t 10.000 -i /v/in.mkv"), "{a}");
        assert!(a.contains("-f rawvideo -pix_fmt rgba -s 1920x240 -r 30 -i pipe:0"), "{a}");
        assert!(a.contains("pad=1920:1080") && a.contains("overlay=0:H-h-24"), "{a}");
        assert!(a.contains("[0:a]aresample") && !a.contains("anullsrc"), "{a}");
        assert!(a.contains("libx264 -preset fast") && a.ends_with("/c/out.mp4"), "{a}");
        let t = segment_args(Path::new("/v/in.mkv"), Path::new("/c/o.mp4"), 0.0, 5.0, Shape::Tall, false, Encoder::Nvenc).join(" ");
        assert!(t.contains("crop=1080:1920") && t.contains("force_original_aspect_ratio=increase"), "{t}");
        assert!(t.contains("-s 1080x620") && t.contains("anullsrc") && t.contains("[2:a]anull[a]"), "{t}");
        assert!(t.contains("h264_nvenc"), "{t}");
    }

    #[test]
    fn encoders_and_variants() {
        assert!(candidates().contains(&Encoder::Nvenc));
        assert!(Encoder::Qsv.args().contains(&"nv12".to_string()));
        assert_eq!(variant(false, false), "");
        assert_eq!(variant(true, true), "phone-overlay");
        assert_eq!(concat_list(&[PathBuf::from("/c/it's.mp4")]), "file '/c/it'\\''s.mp4'\n");
        assert_eq!(card_lines("ks_ferrari_296_gt3", Some(107_234), true, "2026-12-03")[1], "BEST LAP 1:47.234  PB");
    }

    #[test]
    fn unix_time_from_video_time() {
        let rec = video::Recording { id: 1, path: String::new(), start_ms: 1_000_000, duration_ms: Some(60_000), bytes: 0, source: String::new(), offset_ms: 250, keep: false };
        let t = unix_at(&rec, 10.0);
        assert_eq!(t, 1_009_750);
        assert!((video::video_time_s(&rec, t) - 10.0).abs() < 1e-9, "round trip");
    }

    /// Overlay clip, 9:16 clip and a two-part reel through a real ffmpeg, when there is one.
    #[test]
    fn renders_overlay_phone_and_a_reel_when_ffmpeg_is_there() {
        if clips::ffmpeg_version().is_err() {
            eprintln!("no ffmpeg: skipped");
            return;
        }
        let dir = std::env::temp_dir().join(format!("laptrace-reel-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let src = dir.join("rec.mkv");
        let ok = clips::command(&clips::ffmpeg_bin())
            .args(["-hide_banner", "-loglevel", "error", "-y", "-f", "lavfi", "-i", "testsrc2=size=640x360:rate=30", "-t", "6", "-c:v", "libx264", "-g", "60"])
            .arg(&src)
            .status()
            .is_ok_and(|s| s.success());
        if !ok {
            eprintln!("ffmpeg cannot make a test file: skipped");
            let _ = std::fs::remove_dir_all(&dir);
            return;
        }
        let seg = Segment { input: &src, from_s: 1.0, len_s: 2.0, unix_at_from: 0, caption: "TEST" };
        let wide = dir.join("wide.mp4");
        render_segment(&seg, &wide, Shape::Wide, true, &[]).unwrap();
        let tall = dir.join("tall.mp4");
        render_segment(&seg, &tall, Shape::Tall, true, &[]).unwrap();
        for f in [&wide, &tall] {
            let len = clips::probe_s(f).unwrap();
            assert!((1.8..=2.3).contains(&len), "{}: {len}", f.display());
        }
        let card = dir.join("card.mp4");
        let lines = vec!["X".to_string()];
        render_card(&Card { kicker: "K", title: "T", lines: &lines }, &card, Shape::Wide).unwrap();
        std::fs::write(dir.join("l.txt"), concat_list(&[card.clone(), wide.clone()])).unwrap();
        let reel = dir.join("reel.mp4");
        let a: Vec<String> = ["-hide_banner", "-loglevel", "error", "-y", "-f", "concat", "-safe", "0", "-i"].iter().map(|s| s.to_string()).chain([dir.join("l.txt").to_string_lossy().into_owned(), "-c".into(), "copy".into(), reel.to_string_lossy().into_owned()]).collect();
        clips::run_ffmpeg(&a).unwrap();
        let len = clips::probe_s(&reel).unwrap();
        assert!((4.6..=5.4).contains(&len), "reel {len}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
