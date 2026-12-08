//! Did a recording's picture freeze? (awake.rs has why it happens: the screen
//! went to sleep and the screen capture kept repeating the last frame.)
//!
//! After OBS stops a recording, and for any recording not looked at yet (two a
//! minute, with the folder scan), laptrace samples frames spread over the file
//! (one a minute, 4 to 30 of them) with ffmpeg, shrunk to 64×36 grey, and
//! compares neighbours. A run of identical samples that covers half the
//! recording, or 5 minutes of it, means the picture froze from the first of
//! them. Without ffmpeg it falls back to the bitrate: a frozen 1080p60 file is
//! 0.4–1.5 Mb/s where a real one is ~10, i.e. under 0.015 bits per pixel per
//! frame. The Video page shows "picture froze (screen was off?)".

use rusqlite::{params, Connection};
use serde::Serialize;
use std::collections::HashMap;
use std::path::Path;
use std::process::Command;

/// Samples this close (mean absolute difference, 0–255 grey) are the same picture.
const SAME_MAD: f64 = 1.0;
/// Under this many bits per pixel per frame the file is a still picture.
const STILL_BPP: f64 = 0.015;
/// A frozen stretch at least this long is flagged, whatever the recording's length.
const FROZEN_MIN_S: f64 = 300.0;
/// Recordings shorter than this are not judged.
const SHORTEST_S: f64 = 20.0;
const W: usize = 64;
const H: usize = 36;

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Check {
    pub frozen: bool,
    /// Seconds into the file where the picture stopped changing.
    pub frozen_from_s: Option<f64>,
    /// Video bits per pixel per frame.
    pub bpp: Option<f64>,
    /// Video bitrate, Mb/s.
    pub mbps: Option<f64>,
    /// "frames" or "bitrate": what the verdict rests on.
    pub by: String,
}

pub fn create_table(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS video_checks (
            video_id      INTEGER PRIMARY KEY,
            frozen        INTEGER NOT NULL,
            frozen_from_s REAL,
            bpp           REAL,
            mbps          REAL,
            by            TEXT NOT NULL,
            checked_at    INTEGER NOT NULL
        )",
    )
}

/// Every check, by recording id (empty when there are none or the table is not there).
pub fn all(conn: &Connection) -> HashMap<i64, Check> {
    let _ = create_table(conn);
    let Ok(mut st) = conn.prepare("SELECT video_id, frozen, frozen_from_s, bpp, mbps, by FROM video_checks") else { return HashMap::new() };
    st.query_map([], |r| Ok((r.get::<_, i64>(0)?, Check { frozen: r.get::<_, i64>(1)? != 0, frozen_from_s: r.get(2)?, bpp: r.get(3)?, mbps: r.get(4)?, by: r.get(5)? })))
        .map(|it| it.flatten().collect())
        .unwrap_or_default()
}

fn save(conn: &Connection, id: i64, c: &Check) -> rusqlite::Result<()> {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0);
    conn.execute(
        "INSERT OR REPLACE INTO video_checks (video_id, frozen, frozen_from_s, bpp, mbps, by, checked_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![id, c.frozen as i64, c.frozen_from_s, c.bpp, c.mbps, c.by, now],
    )?;
    Ok(())
}

// ------------------------------------------------------------------ pure parts (tested)

/// Mean absolute difference of two grey pictures.
pub fn mad(a: &[u8], b: &[u8]) -> f64 {
    if a.is_empty() || a.len() != b.len() {
        return f64::MAX;
    }
    a.iter().zip(b).map(|(x, y)| (*x as i32 - *y as i32).unsigned_abs() as u64).sum::<u64>() as f64 / a.len() as f64
}

/// Sample times for a recording of `dur_s`: one a minute, 4 to 30, centred in equal slices.
pub fn sample_times(dur_s: f64) -> Vec<f64> {
    let n = ((dur_s / 60.0).round() as usize).clamp(4, 30);
    (0..n).map(|i| dur_s * (i as f64 + 0.5) / n as f64).collect()
}

/// From samples at `times` (seconds) of a recording of `dur_s`: where the
/// picture froze, if a run of identical samples covers half the recording or
/// FROZEN_MIN_S. The run's span is counted from its first sample to the end of
/// its last sample's slice.
pub fn frozen_from(frames: &[Vec<u8>], times: &[f64], dur_s: f64) -> Option<f64> {
    if frames.len() < 2 || frames.len() != times.len() {
        return None;
    }
    let slice = dur_s / frames.len() as f64;
    let mut best: Option<(usize, usize)> = None; // (first, last) of the longest run
    let mut start = 0;
    for i in 1..=frames.len() {
        let same = i < frames.len() && mad(&frames[i - 1], &frames[i]) < SAME_MAD;
        if !same {
            if i - 1 > start && best.is_none_or(|(a, b)| i - 1 - start > b - a) {
                best = Some((start, i - 1));
            }
            start = i;
        }
    }
    let (a, b) = best?;
    // From the slice before the first identical sample (the picture changed somewhere in it) to the end.
    let from = if a == 0 { 0.0 } else { times[a] - slice / 2.0 };
    let to = if b + 1 == frames.len() { dur_s } else { times[b] + slice / 2.0 };
    let span = to - from;
    (span >= dur_s * 0.5 || span >= FROZEN_MIN_S).then_some(from.max(0.0))
}

/// Video bits per pixel per frame.
pub fn bpp(bits_per_s: f64, w: f64, h: f64, fps: f64) -> Option<f64> {
    (w > 0.0 && h > 0.0 && fps > 0.0 && bits_per_s > 0.0).then(|| bits_per_s / (w * h * fps))
}

/// "60/1", "30000/1001" → frames per second.
pub fn parse_rate(s: &str) -> Option<f64> {
    let (n, d) = s.split_once('/').unwrap_or((s, "1"));
    let (n, d): (f64, f64) = (n.parse().ok()?, d.parse().ok()?);
    (d > 0.0).then(|| n / d)
}

/// What ffprobe says about the video: (bits/s, width, height, fps, duration s).
pub fn parse_probe(j: &serde_json::Value, file_bytes: u64) -> Option<(Option<f64>, f64, f64, f64, f64)> {
    let s = &j["streams"][0];
    let num = |v: &serde_json::Value| v.as_str().and_then(|s| s.parse::<f64>().ok()).or_else(|| v.as_f64());
    let (w, h) = (s["width"].as_f64()?, s["height"].as_f64()?);
    let fps = s["avg_frame_rate"].as_str().and_then(parse_rate).filter(|f| *f > 0.0).or_else(|| s["r_frame_rate"].as_str().and_then(parse_rate))?;
    let dur = num(&j["format"]["duration"])?;
    // The stream's own rate when the container has it (MP4); the whole file's otherwise (MKV), audio included.
    let rate = num(&s["bit_rate"]).or_else(|| num(&j["format"]["bit_rate"])).or_else(|| (dur > 0.0 && file_bytes > 0).then(|| file_bytes as f64 * 8.0 / dur));
    Some((rate, w, h, fps, dur))
}

// ------------------------------------------------------------------ ffmpeg

/// ffmpeg/ffprobe at the lowest priority where `nice` exists.
fn tool(name: &str) -> Command {
    #[cfg(unix)]
    if Path::new("/usr/bin/nice").exists() {
        let mut c = Command::new("/usr/bin/nice");
        c.args(["-n", "19", name]);
        return c;
    }
    Command::new(name)
}

fn frame_at(path: &Path, t: f64) -> Option<Vec<u8>> {
    let out = tool("ffmpeg")
        .args(["-v", "error", "-ss", &format!("{t:.2}"), "-i"])
        .arg(path)
        .args(["-frames:v", "1", "-vf", &format!("scale={W}:{H},format=gray"), "-f", "rawvideo", "-"])
        .output()
        .ok()?;
    (out.status.success() && out.stdout.len() == W * H).then_some(out.stdout)
}

/// Look at one file. None: not a video ffprobe can read, or too short to judge.
pub fn check_file(path: &Path) -> Option<Check> {
    let out = tool("ffprobe")
        .args(["-v", "error", "-select_streams", "v:0", "-show_entries", "stream=width,height,avg_frame_rate,r_frame_rate,bit_rate:format=bit_rate,duration", "-of", "json"])
        .arg(path)
        .output()
        .ok()?;
    let j: serde_json::Value = serde_json::from_slice(&out.stdout).ok()?;
    let bytes = std::fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    let (rate, w, h, fps, dur) = parse_probe(&j, bytes)?;
    if dur < SHORTEST_S {
        return None;
    }
    let bpp = rate.and_then(|r| bpp(r, w, h, fps));
    let mbps = rate.map(|r| (r / 1e5).round() / 10.0);
    let times = sample_times(dur);
    let frames: Option<Vec<Vec<u8>>> = times.iter().map(|t| frame_at(path, *t)).collect();
    Some(match frames {
        Some(f) => {
            let from = frozen_from(&f, &times, dur);
            Check { frozen: from.is_some(), frozen_from_s: from, bpp, mbps, by: "frames".into() }
        }
        None => {
            let frozen = bpp.is_some_and(|b| b < STILL_BPP);
            Check { frozen, frozen_from_s: frozen.then_some(0.0), bpp, mbps, by: "bitrate".into() }
        }
    })
}

/// Check recording `id` now (video.rs, when OBS stopped it). Logs a frozen one.
pub fn check_one(conn: &Connection, id: i64) {
    let _ = create_table(conn);
    let Ok(path) = conn.query_row("SELECT path FROM videos WHERE id = ?1", [id], |r| r.get::<_, String>(0)) else { return };
    let c = check_file(Path::new(&path)).unwrap_or(Check { frozen: false, frozen_from_s: None, bpp: None, mbps: None, by: "none".into() });
    if c.frozen {
        eprintln!("laptrace-server: recording {path}: the picture froze {}(screen was off?)", c.frozen_from_s.filter(|s| *s > 0.0).map(|s| format!("after {:.0} min ", s / 60.0)).unwrap_or_default());
    }
    let _ = save(conn, id, &c);
}

/// Check up to `max` recordings not looked at yet, newest first.
pub fn check_pending(conn: &Connection, max: usize) {
    let _ = create_table(conn);
    let ids: Vec<i64> = conn
        .prepare("SELECT id FROM videos WHERE id NOT IN (SELECT video_id FROM video_checks) ORDER BY start_ms DESC LIMIT ?1")
        .and_then(|mut st| st.query_map([max as i64], |r| r.get(0))?.collect())
        .unwrap_or_default();
    for id in ids {
        check_one(conn, id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pic(v: u8) -> Vec<u8> {
        vec![v; W * H]
    }

    #[test]
    fn whole_recording_frozen() {
        let t = sample_times(600.0);
        assert_eq!(t.len(), 10);
        let f: Vec<_> = t.iter().map(|_| pic(40)).collect();
        assert_eq!(frozen_from(&f, &t, 600.0), Some(0.0));
    }

    #[test]
    fn moving_picture_is_not_frozen() {
        let t = sample_times(600.0);
        let f: Vec<_> = (0..t.len()).map(|i| pic(i as u8 * 20)).collect();
        assert_eq!(frozen_from(&f, &t, 600.0), None);
    }

    #[test]
    fn froze_part_way_through() {
        // 20 min, 20 samples: moving for 8, then the same picture for 12.
        let t = sample_times(1200.0);
        let f: Vec<_> = (0..20).map(|i| if i < 8 { pic(i as u8 * 10) } else { pic(200) }).collect();
        let from = frozen_from(&f, &t, 1200.0).unwrap();
        assert!((from - 480.0).abs() < 1e-9, "{from}"); // sample 8 at 510 s, minus half a slice
    }

    #[test]
    fn a_short_still_moment_is_not_frozen() {
        // 30 min, a 2-sample pause (a menu) in a moving race.
        let t = sample_times(1800.0);
        let f: Vec<_> = (0..30).map(|i| if i == 10 || i == 11 { pic(7) } else { pic((i * 8) as u8) }).collect();
        assert_eq!(frozen_from(&f, &t, 1800.0), None);
    }

    #[test]
    fn noise_below_the_threshold_counts_as_same() {
        let mut b = pic(100);
        b[0] = 130; // one pixel off
        assert!(mad(&pic(100), &b) < SAME_MAD);
        assert!(mad(&pic(100), &pic(110)) >= SAME_MAD);
    }

    #[test]
    fn bitrate_of_frozen_and_real_files() {
        // Measured on the build PC: frozen 1080p60 0.4–1.5 Mb/s, a real one ~10.
        assert!(bpp(1.5e6, 1920.0, 1080.0, 60.0).unwrap() < STILL_BPP);
        assert!(bpp(10e6, 1920.0, 1080.0, 60.0).unwrap() > STILL_BPP * 2.0);
        assert_eq!(parse_rate("30000/1001").map(|f| (f * 100.0).round()), Some(2997.0));
    }

    #[test]
    fn probe_falls_back_to_the_file_rate() {
        let j = serde_json::json!({ "streams": [{ "width": 1920, "height": 1080, "avg_frame_rate": "60/1" }], "format": { "duration": "100.0" } });
        let (rate, w, _, fps, dur) = parse_probe(&j, 125_000_000).unwrap();
        assert_eq!((rate, w, fps, dur), (Some(10e6), 1920.0, 60.0, 100.0));
        let j = serde_json::json!({ "streams": [{ "width": 1920, "height": 1080, "avg_frame_rate": "60/1", "bit_rate": "800000" }], "format": { "duration": "100.0", "bit_rate": "900000" } });
        assert_eq!(parse_probe(&j, 0).unwrap().0, Some(800_000.0));
    }
}
