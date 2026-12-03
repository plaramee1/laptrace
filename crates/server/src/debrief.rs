//! Session debrief (#16): a local model on the game PC turns a session's computed
//! findings into "3 things to work on".
//!
//! The page computes the findings (session stats, per-corner consistency and
//! losses, coach tips) and POSTs them to `/api/debrief`. This module picks the
//! ones worth talking about, numbers them as facts F1..Fn, and sends only
//! those facts to Ollama (`/api/chat`, no samples, no raw laps). The prompt
//! forbids any number that is not in the facts, and the reply is checked: a
//! number that appears in no fact is returned in `unverified` so the page can
//! say so. The facts go back with the text, so the page shows the numbers
//! the model was given next to what it wrote.
//!
//! Config (env): `LAPTRACE_OLLAMA` (default http://localhost:11434),
//! `LAPTRACE_DEBRIEF_MODEL` (default gpt-oss:20b), `LAPTRACE_DEBRIEF_TIMEOUT_S`
//! (default 120; the first request after a while loads the model).

use axum::http::StatusCode;
use axum::Json;
use serde::{Deserialize, Serialize};
use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::{Duration, Instant};

pub const DEFAULT_URL: &str = "http://localhost:11434";
pub const DEFAULT_MODEL: &str = "gpt-oss:20b";
pub const DEFAULT_TIMEOUT_S: u64 = 120;

const MAX_INCONSISTENT: usize = 3;
const MAX_SLOW: usize = 2;
const MAX_CORNERS: usize = 5;
const MAX_TIPS: usize = 4;
/// A coach tip only counts when the corner costs at least this much.
const MIN_TIP_LOSS_S: f64 = 0.02;

#[derive(Clone, Debug, Default, Deserialize)]
pub struct Findings {
    pub track: String,
    pub car: String,
    pub valid_laps: u32,
    pub lap_count: u32,
    pub best_ms: Option<f64>,
    pub avg_ms: Option<f64>,
    pub std_ms: Option<f64>,
    /// Best ever for this car and track, when it is not this session's best.
    pub personal_best_ms: Option<f64>,
    /// What the tips and "slow" verdicts compare against, e.g. "your best ever (1:39.435)".
    pub reference: Option<String>,
    #[serde(default)]
    pub corners: Vec<CornerFinding>,
    #[serde(default)]
    pub tips: Vec<TipFinding>,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct CornerFinding {
    pub n: u32,
    pub name: Option<String>,
    pub best_s: f64,
    pub avg_s: f64,
    pub std_s: f64,
    pub spread_cost_s: f64,
    pub brake_spread_m: Option<f64>,
    pub min_speed_avg: f64,
    pub min_speed_spread: f64,
    pub slow_by_s: Option<f64>,
    /// "inconsistent", "slow" or "ok".
    pub verdict: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
pub struct TipFinding {
    pub n: u32,
    pub name: Option<String>,
    /// Seconds lost to the reference through this corner.
    pub loss_s: f64,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Fact {
    pub id: String,
    pub text: String,
}

pub fn fmt_lap(ms: f64) -> String {
    let ms = ms.round() as i64;
    format!("{}:{:02}.{:03}", ms / 60000, (ms / 1000) % 60, ms % 1000)
}

fn corner_label(n: u32, name: &Option<String>) -> String {
    match name.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(name) => format!("T{n} ({name})"),
        None => format!("T{n}"),
    }
}

fn corner_fact(c: &CornerFinding, reference: &str) -> String {
    let mut s = format!(
        "{}: best {:.2} s, average {:.2} s (the average loses {:.2} s here), spread ±{:.2} s",
        corner_label(c.n, &c.name),
        c.best_s,
        c.avg_s,
        c.spread_cost_s,
        c.std_s
    );
    if let Some(b) = c.brake_spread_m {
        s += &format!(", braking point moves ±{b:.0} m");
    }
    s += &format!(", minimum speed {:.0} ±{:.1} km/h", c.min_speed_avg, c.min_speed_spread);
    match c.verdict.as_str() {
        "inconsistent" => s += ". Verdict: inconsistent from lap to lap.",
        "slow" => match c.slow_by_s {
            Some(d) => s += &format!(". Verdict: consistent but your best here is {d:.2} s slower than {reference}."),
            None => s += ". Verdict: slow.",
        },
        _ => s += ".",
    }
    s
}

/// The findings worth talking about, as numbered facts.
pub fn facts(f: &Findings) -> Vec<Fact> {
    let mut out: Vec<String> = Vec::new();
    let reference = f.reference.clone().unwrap_or_else(|| "the reference lap".into());

    let mut s = format!("Session: {} in the {}. {} valid laps of {}.", f.track, f.car, f.valid_laps, f.lap_count);
    if let Some(b) = f.best_ms {
        s += &format!(" Best lap {}", fmt_lap(b));
        if let Some(a) = f.avg_ms {
            s += &format!(", average {} ({:.2} s slower than the best)", fmt_lap(a), (a - b) / 1000.0);
        }
        s += ".";
    }
    if let Some(sd) = f.std_ms {
        s += &format!(" Lap-time standard deviation {:.2} s.", sd / 1000.0);
    }
    out.push(s);

    if let (Some(pb), Some(b)) = (f.personal_best_ms, f.best_ms) {
        if pb < b {
            out.push(format!("Best ever on this car and track: {}; this session's best is {:.2} s off it.", fmt_lap(pb), (b - pb) / 1000.0));
        }
    }

    if !f.corners.is_empty() {
        let total: f64 = f.corners.iter().map(|c| c.spread_cost_s.max(0.0)).sum();
        out.push(format!(
            "Added up over all {} corners, an average lap loses {:.2} s to the session's best time through each corner.",
            f.corners.len(),
            total
        ));
    }

    // Corners: the most costly inconsistent ones, then the slowest consistent ones,
    // then the most costly of the rest until MAX_CORNERS.
    let mut picked: Vec<&CornerFinding> = Vec::new();
    let by = |key: fn(&CornerFinding) -> f64, verdict: Option<&str>| {
        let mut v: Vec<&CornerFinding> = f.corners.iter().filter(|c| verdict.is_none_or(|w| c.verdict == w)).collect();
        v.sort_by(|a, b| key(b).total_cmp(&key(a)));
        v
    };
    picked.extend(by(|c| c.spread_cost_s, Some("inconsistent")).into_iter().take(MAX_INCONSISTENT));
    picked.extend(by(|c| c.slow_by_s.unwrap_or(0.0), Some("slow")).into_iter().take(MAX_SLOW));
    for c in by(|c| c.spread_cost_s, None) {
        if picked.len() >= MAX_CORNERS {
            break;
        }
        if !picked.iter().any(|p| p.n == c.n) {
            picked.push(c);
        }
    }
    for c in picked {
        out.push(corner_fact(c, &reference));
    }

    // Coach tips: the costliest corner first, one tip per corner.
    let mut tips: Vec<&TipFinding> = f.tips.iter().filter(|t| t.loss_s >= MIN_TIP_LOSS_S && !t.text.trim().is_empty()).collect();
    tips.sort_by(|a, b| b.loss_s.total_cmp(&a.loss_s));
    let mut seen = Vec::new();
    for t in tips {
        if seen.contains(&t.n) {
            continue;
        }
        seen.push(t.n);
        out.push(format!(
            "Coach tip for {}, compared with {}: loses {:.2} s there. {}",
            corner_label(t.n, &t.name),
            reference,
            t.loss_s,
            t.text.trim()
        ));
        if seen.len() >= MAX_TIPS {
            break;
        }
    }

    out.into_iter().enumerate().map(|(i, text)| Fact { id: format!("F{}", i + 1), text }).collect()
}

pub const SYSTEM_PROMPT: &str = "You are a sim-racing driving coach writing a short debrief after a practice session. \
You are given numbered facts (F1, F2, ...) that were measured from the driver's laps. \
Write exactly three things to work on next time, the ones with the most time to gain first. \
Format: three lines, numbered 1. 2. 3.; each one or two short sentences, ending with the ids of the facts it rests on in brackets, like [F2, F5]. \
NUMBERS: use only numbers that appear in the facts, copied exactly as written. Never calculate, add, estimate, round or invent a number, time, distance, speed, lap or corner. \
If a point needs a number the facts do not give, make it without the number. \
Use only corners named in the facts. No introduction, no summary, no headings, no markdown.";

pub fn user_prompt(facts: &[Fact]) -> String {
    let mut s = String::from("Facts:\n");
    for f in facts {
        s += &format!("{}: {}\n", f.id, f.text);
    }
    s += "\nWrite the three things to work on.";
    s
}

/// The JSON body for Ollama's /api/chat.
pub fn chat_body(model: &str, facts: &[Fact]) -> serde_json::Value {
    // gpt-oss always reasons and takes "low"/"medium"/"high"; for others, turn thinking off.
    let think = if model.starts_with("gpt-oss") { serde_json::json!("low") } else { serde_json::json!(false) };
    serde_json::json!({
        "model": model,
        "stream": false,
        "think": think,
        "options": { "temperature": 0.2 },
        "messages": [
            { "role": "system", "content": SYSTEM_PROMPT },
            { "role": "user", "content": user_prompt(facts) },
        ],
    })
}

/// Numbers in `text`, as written. Skips fact ids (F3), corner ids (T5) and
/// list markers ("2." at the start of a line), which are not measurements.
pub fn numbers(text: &str) -> Vec<String> {
    let b = text.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        if !b[i].is_ascii_digit() {
            i += 1;
            continue;
        }
        let start = i;
        while i < b.len() && (b[i].is_ascii_digit() || ((b[i] == b'.' || b[i] == b':') && i + 1 < b.len() && b[i + 1].is_ascii_digit())) {
            i += 1;
        }
        let prev = if start > 0 { b[start - 1] } else { b' ' };
        if prev.is_ascii_alphabetic() {
            continue; // F3, T5, gear names like "R2"
        }
        let line_start = text[..start].rfind('\n').map_or(0, |p| p + 1);
        let is_marker = text[line_start..start].trim().is_empty() && b.get(i).is_some_and(|c| *c == b'.' || *c == b')');
        if is_marker {
            continue;
        }
        out.push(text[start..i].to_string());
    }
    out
}

fn value(n: &str) -> Option<f64> {
    if n.contains(':') {
        let (m, s) = n.split_once(':')?;
        return Some(m.parse::<f64>().ok()? * 60.0 + s.parse::<f64>().ok()?);
    }
    n.parse().ok()
}

/// Numbers in the reply that appear in none of the facts.
pub fn unverified(reply: &str, facts: &[Fact]) -> Vec<String> {
    let given: Vec<f64> = facts.iter().flat_map(|f| numbers(&f.text)).filter_map(|n| value(&n)).collect();
    let mut out: Vec<String> = Vec::new();
    for n in numbers(reply) {
        let ok = value(&n).is_some_and(|v| given.iter().any(|g| (g - v).abs() < 1e-9));
        if !ok && !out.contains(&n) {
            out.push(n);
        }
    }
    out
}

// ------------------------------------------------------------------ Ollama

#[derive(Debug, PartialEq)]
pub enum AskError {
    /// Nothing listening at the URL.
    NotRunning(String),
    Timeout(u64),
    /// Ollama answered, but not with a reply (model missing, bad request...).
    Ollama(String),
}

/// `http://host:port` → ("host", port).
pub fn host_port(url: &str) -> Option<(String, u16)> {
    let rest = url.strip_prefix("http://")?;
    let hp = rest.split('/').next()?;
    match hp.rsplit_once(':') {
        Some((h, p)) => Some((h.to_string(), p.parse().ok()?)),
        None => Some((hp.to_string(), 80)),
    }
}

fn dechunk(body: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut rest = body;
    loop {
        let nl = rest.windows(2).position(|w| w == b"\r\n")?;
        let size_line = std::str::from_utf8(&rest[..nl]).ok()?;
        let size = usize::from_str_radix(size_line.split(';').next()?.trim(), 16).ok()?;
        rest = &rest[nl + 2..];
        if size == 0 {
            return Some(out);
        }
        out.extend_from_slice(rest.get(..size)?);
        rest = rest.get(size + 2..)?;
    }
}

/// Splits a raw HTTP/1.1 response into (status, body).
pub fn parse_response(raw: &[u8]) -> Option<(u16, Vec<u8>)> {
    let end = raw.windows(4).position(|w| w == b"\r\n\r\n")?;
    let head = std::str::from_utf8(&raw[..end]).ok()?;
    let status: u16 = head.split_whitespace().nth(1)?.parse().ok()?;
    let body = &raw[end + 4..];
    let chunked = head.lines().any(|l| {
        let l = l.to_ascii_lowercase();
        l.starts_with("transfer-encoding:") && l.contains("chunked")
    });
    Some((status, if chunked { dechunk(body)? } else { body.to_vec() }))
}

/// One blocking POST of `body` to `url` + `path`; plain HTTP is all Ollama needs.
fn post(url: &str, path: &str, body: &[u8], timeout: Duration) -> Result<(u16, Vec<u8>), AskError> {
    let (host, port) = host_port(url).ok_or_else(|| AskError::NotRunning(format!("{url} is not an http://host:port URL")))?;
    // "localhost" resolves to ::1 first, while Ollama listens on 127.0.0.1 only: try every address.
    let addrs: Vec<_> = (host.as_str(), port).to_socket_addrs().map_err(|e| AskError::NotRunning(format!("{host}: {e}")))?.collect();
    let mut last = format!("{host}: no address");
    let mut conn = None;
    for a in addrs {
        match TcpStream::connect_timeout(&a, Duration::from_secs(3)) {
            Ok(s) => {
                conn = Some(s);
                break;
            }
            Err(e) => last = format!("{url}: {e}"),
        }
    }
    let mut s = conn.ok_or(AskError::NotRunning(last))?;
    let timed_out = |e: std::io::Error| match e.kind() {
        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut => AskError::Timeout(timeout.as_secs()),
        _ => AskError::Ollama(e.to_string()),
    };
    s.set_read_timeout(Some(timeout)).ok();
    s.set_write_timeout(Some(Duration::from_secs(10))).ok();
    let head = format!(
        "POST {path} HTTP/1.1\r\nHost: {host}:{port}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    s.write_all(head.as_bytes()).and_then(|_| s.write_all(body)).map_err(timed_out)?;
    let mut raw = Vec::new();
    s.read_to_end(&mut raw).map_err(timed_out)?;
    parse_response(&raw).ok_or_else(|| AskError::Ollama("unreadable HTTP response".into()))
}

/// The reply text from an /api/chat response body.
pub fn reply_text(body: &[u8]) -> Result<String, AskError> {
    let v: serde_json::Value = serde_json::from_slice(body).map_err(|e| AskError::Ollama(format!("bad JSON from Ollama: {e}")))?;
    if let Some(e) = v.get("error").and_then(|e| e.as_str()) {
        return Err(AskError::Ollama(e.to_string()));
    }
    let text = v.pointer("/message/content").and_then(|c| c.as_str()).unwrap_or("").trim().to_string();
    if text.is_empty() {
        return Err(AskError::Ollama("the model returned an empty reply".into()));
    }
    Ok(text)
}

pub fn ask(url: &str, model: &str, facts: &[Fact], timeout: Duration) -> Result<String, AskError> {
    let body = serde_json::to_vec(&chat_body(model, facts)).expect("json");
    let (status, resp) = post(url, "/api/chat", &body, timeout)?;
    match reply_text(&resp) {
        Ok(t) if status == 200 => Ok(t),
        Err(e) => Err(e),
        Ok(_) => Err(AskError::Ollama(format!("HTTP {status}"))),
    }
}

// ------------------------------------------------------------------ HTTP

#[derive(Serialize, Deserialize)]
pub struct Debrief {
    pub model: String,
    /// When it was written (unix ms), for a debrief saved with its session.
    #[serde(default)]
    pub saved_ms: Option<i64>,
    pub facts: Vec<Fact>,
    pub text: Option<String>,
    /// Numbers in `text` that appear in no fact.
    pub unverified: Vec<String>,
    pub elapsed_ms: u64,
    /// "not_running", "timeout" or "ollama" when there is no text.
    pub error: Option<String>,
    pub message: Option<String>,
}

#[derive(Deserialize)]
pub struct DebriefQuery {
    /// The session it is for: a successful debrief is saved with it.
    pub session: Option<i64>,
}

pub async fn debrief_http(
    axum::extract::State(app): axum::extract::State<crate::Shared>,
    axum::extract::Query(q): axum::extract::Query<DebriefQuery>,
    Json(f): Json<Findings>,
) -> (StatusCode, Json<Debrief>) {
    let url = std::env::var("LAPTRACE_OLLAMA").unwrap_or_else(|_| DEFAULT_URL.into());
    let model = std::env::var("LAPTRACE_DEBRIEF_MODEL").unwrap_or_else(|_| DEFAULT_MODEL.into());
    let secs = std::env::var("LAPTRACE_DEBRIEF_TIMEOUT_S").ok().and_then(|s| s.parse().ok()).unwrap_or(DEFAULT_TIMEOUT_S);
    let facts = facts(&f);
    let t0 = Instant::now();
    let (u, m, fs) = (url.clone(), model.clone(), facts.clone());
    let job = tokio::task::spawn_blocking(move || ask(&u, &m, &fs, Duration::from_secs(secs)));
    let res = match tokio::time::timeout(Duration::from_secs(secs + 5), job).await {
        Ok(Ok(r)) => r,
        Ok(Err(e)) => Err(AskError::Ollama(e.to_string())),
        Err(_) => Err(AskError::Timeout(secs)),
    };
    let elapsed_ms = t0.elapsed().as_millis() as u64;
    let mut out = Debrief { model, saved_ms: None, facts, text: None, unverified: vec![], elapsed_ms, error: None, message: None };
    let status = match res {
        Ok(text) => {
            out.unverified = unverified(&text, &out.facts);
            out.text = Some(text);
            StatusCode::OK
        }
        Err(AskError::NotRunning(m)) => {
            out.error = Some("not_running".into());
            out.message = Some(format!("Ollama is not running ({m}). Start it on the game PC with: systemctl --user start ollama"));
            StatusCode::SERVICE_UNAVAILABLE
        }
        Err(AskError::Timeout(s)) => {
            out.error = Some("timeout".into());
            out.message = Some(format!("No answer from {} within {s} s. The model may still be loading; try again.", out.model));
            StatusCode::GATEWAY_TIMEOUT
        }
        Err(AskError::Ollama(m)) => {
            out.error = Some("ollama".into());
            out.message = Some(format!("Ollama ({}): {m}", out.model));
            StatusCode::BAD_GATEWAY
        }
    };
    if let (Some(key), true) = (q.session, out.text.is_some()) {
        out.saved_ms = Some(std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64));
        if let Ok(body) = serde_json::to_string(&out) {
            let path = app.db_path.clone();
            let saved = out.saved_ms.unwrap_or(0);
            let _ = tokio::task::spawn_blocking(move || {
                crate::store::open(&path).and_then(|c| save(&c, key, &body, saved)).map_err(|e| eprintln!("laptrace-server: could not save the debrief: {e}"))
            })
            .await;
        }
    }
    (status, Json(out))
}

// ------------------------------------------------------------------ saved with the session

pub fn ensure(conn: &rusqlite::Connection) -> rusqlite::Result<()> {
    conn.execute_batch("CREATE TABLE IF NOT EXISTS debriefs (session_key INTEGER PRIMARY KEY, body TEXT NOT NULL, saved_ms INTEGER NOT NULL)")
}

/// Keep the latest debrief of a session (a redo replaces it).
pub fn save(conn: &rusqlite::Connection, key: i64, body: &str, saved_ms: i64) -> rusqlite::Result<()> {
    ensure(conn)?;
    conn.execute("INSERT OR REPLACE INTO debriefs (session_key, body, saved_ms) VALUES (?1, ?2, ?3)", rusqlite::params![key, body, saved_ms])?;
    Ok(())
}

pub fn load(conn: &rusqlite::Connection, key: i64) -> rusqlite::Result<Option<Debrief>> {
    use rusqlite::OptionalExtension;
    ensure(conn)?;
    let body: Option<String> = conn.query_row("SELECT body FROM debriefs WHERE session_key = ?1", [key], |r| r.get(0)).optional()?;
    Ok(body.and_then(|b| serde_json::from_str(&b).ok()))
}

pub fn delete(conn: &rusqlite::Connection, key: i64) -> rusqlite::Result<usize> {
    ensure(conn)?;
    conn.execute("DELETE FROM debriefs WHERE session_key = ?1", [key])
}

/// The debrief saved with session `key`, if any.
pub async fn saved_http(
    axum::extract::State(app): axum::extract::State<crate::Shared>,
    axum::extract::Path(key): axum::extract::Path<i64>,
) -> Result<Json<Debrief>, StatusCode> {
    let path = app.db_path.clone();
    tokio::task::spawn_blocking(move || {
        let conn = crate::store::open(&path).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        load(&conn, key).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?.map(Json).ok_or(StatusCode::NOT_FOUND)
    })
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
}

#[cfg(test)]
mod tests {
    use super::*;

    fn corner(n: u32, verdict: &str, cost: f64, slow: Option<f64>) -> CornerFinding {
        CornerFinding {
            n,
            name: None,
            best_s: 4.0 + n as f64,
            avg_s: 4.0 + n as f64 + cost,
            std_s: cost / 2.0,
            spread_cost_s: cost,
            brake_spread_m: Some(6.0),
            min_speed_avg: 90.0,
            min_speed_spread: 1.5,
            slow_by_s: slow,
            verdict: verdict.into(),
        }
    }

    fn findings() -> Findings {
        Findings {
            track: "Lime Rock".into(),
            car: "Porsche 911 GT3 RS".into(),
            valid_laps: 8,
            lap_count: 10,
            best_ms: Some(59_412.0),
            avg_ms: Some(60_102.0),
            std_ms: Some(512.0),
            personal_best_ms: Some(58_990.0),
            reference: Some("your best ever (0:58.990)".into()),
            corners: vec![
                corner(1, "ok", 0.05, Some(0.01)),
                corner(2, "inconsistent", 0.31, None),
                corner(3, "slow", 0.04, Some(0.12)),
                corner(4, "inconsistent", 0.18, None),
                corner(5, "ok", 0.09, None),
                corner(6, "ok", 0.02, None),
                CornerFinding { name: Some("Big Bend".into()), ..corner(7, "slow", 0.03, Some(0.2)) },
            ],
            tips: vec![
                TipFinding { n: 2, name: None, loss_s: 0.25, text: "You start braking 12 m earlier than the reference. Brake later.".into() },
                TipFinding { n: 2, name: None, loss_s: 0.25, text: "second tip, same corner".into() },
                TipFinding { n: 5, name: None, loss_s: 0.01, text: "too small to mention".into() },
                TipFinding { n: 7, name: Some("Big Bend".into()), loss_s: 0.2, text: "Minimum speed is 5 km/h lower (85 vs 90).".into() },
            ],
        }
    }

    #[test]
    fn facts_are_numbered_and_carry_session_stats() {
        let f = facts(&findings());
        assert_eq!(f[0].id, "F1");
        assert!(f.iter().enumerate().all(|(i, x)| x.id == format!("F{}", i + 1)));
        assert!(f[0].text.contains("8 valid laps of 10"), "{}", f[0].text);
        assert!(f[0].text.contains("Best lap 0:59.412"));
        assert!(f[0].text.contains("average 1:00.102 (0.69 s slower"));
        assert!(f[0].text.contains("standard deviation 0.51 s"));
        assert!(f[1].text.contains("Best ever on this car and track: 0:58.990"), "{}", f[1].text);
        assert!(f[1].text.contains("0.42 s off"));
        assert!(f[2].text.contains("all 7 corners") && f[2].text.contains("0.72 s"), "{}", f[2].text);
    }

    #[test]
    fn picks_costliest_inconsistent_then_slowest_slow_then_the_rest() {
        let f = facts(&findings());
        let corners: Vec<&str> = f.iter().filter(|x| x.text.starts_with('T')).map(|x| x.text.split(':').next().unwrap()).collect();
        assert_eq!(corners, vec!["T2", "T4", "T7 (Big Bend)", "T3", "T5"]);
        let t3 = f.iter().find(|x| x.text.starts_with("T3")).unwrap();
        assert!(t3.text.contains("0.12 s slower than your best ever (0:58.990)"), "{}", t3.text);
        let t2 = f.iter().find(|x| x.text.starts_with("T2")).unwrap();
        assert!(t2.text.contains("inconsistent") && t2.text.contains("braking point moves ±6 m"), "{}", t2.text);
    }

    #[test]
    fn tips_one_per_corner_costliest_first_small_ones_dropped() {
        let f = facts(&findings());
        let tips: Vec<&Fact> = f.iter().filter(|x| x.text.starts_with("Coach tip")).collect();
        assert_eq!(tips.len(), 2);
        assert!(tips[0].text.starts_with("Coach tip for T2, compared with your best ever"));
        assert!(tips[0].text.contains("loses 0.25 s there. You start braking 12 m earlier"));
        assert!(tips[1].text.contains("T7 (Big Bend)"));
        assert!(!f.iter().any(|x| x.text.contains("too small") || x.text.contains("second tip")));
    }

    #[test]
    fn no_pb_line_when_the_session_holds_it_and_no_corner_lines_without_corners() {
        let f = facts(&Findings { personal_best_ms: None, corners: vec![], tips: vec![], ..findings() });
        assert_eq!(f.len(), 1);
        let f = facts(&Findings { personal_best_ms: Some(59_412.0), ..findings() });
        assert!(!f.iter().any(|x| x.text.contains("Best ever")));
    }

    #[test]
    fn prompt_lists_every_fact_and_forbids_new_numbers() {
        let f = facts(&findings());
        let p = user_prompt(&f);
        for x in &f {
            assert!(p.contains(&format!("{}: {}", x.id, x.text)));
        }
        assert!(SYSTEM_PROMPT.contains("Never calculate"));
        assert!(SYSTEM_PROMPT.contains("use only numbers that appear in the facts"));
        assert!(SYSTEM_PROMPT.contains("exactly three"));
        let body = chat_body("gpt-oss:20b", &f);
        assert_eq!(body["stream"], false);
        assert_eq!(body["think"], "low");
        assert_eq!(body["messages"][0]["content"], SYSTEM_PROMPT);
        assert_eq!(body["messages"][1]["content"], p);
        assert_eq!(chat_body("qwen3:14b", &f)["think"], false);
    }

    #[test]
    fn prompt_sends_findings_only() {
        // Nothing but the facts: no raw lap list, no samples, no field names.
        let p = user_prompt(&facts(&findings()));
        assert!(!p.contains("spread_cost") && !p.contains("samples") && !p.contains('{'));
    }

    #[test]
    fn numbers_skip_ids_and_list_markers() {
        let t = "1. Brake 12 m later into T2 [F4, F7].\n2) Carry 5 km/h more; best 0:58.990 vs 1:00.102, 0.31 s.";
        assert_eq!(numbers(t), vec!["12", "5", "0:58.990", "1:00.102", "0.31"]);
    }

    #[test]
    fn unverified_flags_only_invented_numbers() {
        let f = facts(&findings());
        let ok = "1. T2 costs 0.31 s on average; brake 12 m later [F4].\n2. Lap time 0:59.412.\n3. Carry speed through T7 [F6].";
        assert!(unverified(ok, &f).is_empty(), "{:?}", unverified(ok, &f));
        let bad = "1. You could gain 0.45 s in T2 by braking 15 m later.";
        assert_eq!(unverified(bad, &f), vec!["0.45", "15"]);
    }

    #[test]
    fn parses_plain_and_chunked_responses() {
        let plain = b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 2\r\n\r\n{}";
        assert_eq!(parse_response(plain), Some((200, b"{}".to_vec())));
        let chunked = b"HTTP/1.1 404 Not Found\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nhello\r\n6\r\n world\r\n0\r\n\r\n";
        assert_eq!(parse_response(chunked), Some((404, b"hello world".to_vec())));
        assert_eq!(host_port("http://localhost:11434"), Some(("localhost".into(), 11434)));
        assert_eq!(host_port("http://gamepc.local:11434/"), Some(("gamepc.local".into(), 11434)));
        assert_eq!(host_port("https://x"), None);
    }

    #[test]
    fn reply_text_reads_content_and_errors() {
        assert_eq!(reply_text(br#"{"message":{"role":"assistant","content":" 1. a\n"}}"#), Ok("1. a".into()));
        assert_eq!(reply_text(br#"{"error":"model 'x' not found"}"#), Err(AskError::Ollama("model 'x' not found".into())));
        assert!(matches!(reply_text(br#"{"message":{"content":""}}"#), Err(AskError::Ollama(_))));
    }

    #[test]
    fn closed_port_is_not_running() {
        // Bind then drop to get a port nobody listens on.
        let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let r = ask(&format!("http://127.0.0.1:{port}"), "m", &[], Duration::from_secs(2));
        assert!(matches!(r, Err(AskError::NotRunning(_))), "{r:?}");
    }

    #[test]
    fn localhost_reaches_an_ipv4_only_listener() {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let h = std::thread::spawn(move || {
            let (mut s, _) = l.accept().unwrap();
            let mut buf = [0u8; 4096];
            let _ = s.read(&mut buf);
            let body = br#"{"message":{"content":"1. ok"}}"#;
            write!(s, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n", body.len()).unwrap();
            s.write_all(body).unwrap();
            // Drain the rest of the request before closing, or the close is a reset.
            s.shutdown(std::net::Shutdown::Write).unwrap();
            let _ = s.read_to_end(&mut Vec::new());
        });
        assert_eq!(ask(&format!("http://localhost:{port}"), "m", &[], Duration::from_secs(5)), Ok("1. ok".into()));
        h.join().unwrap();
    }

    #[test]
    fn silent_server_times_out() {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let h = std::thread::spawn(move || {
            let (s, _) = l.accept().unwrap();
            std::thread::sleep(Duration::from_millis(1500));
            drop(s);
        });
        let r = ask(&format!("http://127.0.0.1:{port}"), "m", &[], Duration::from_millis(300));
        assert_eq!(r, Err(AskError::Timeout(0)));
        h.join().unwrap();
    }

    #[test]
    fn saved_with_its_session_and_replaced_on_redo() {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        assert!(load(&conn, 7).unwrap().is_none());
        let d = |text: &str| Debrief { model: "m".into(), saved_ms: Some(1), facts: vec![Fact { id: "F1".into(), text: "best 1:52.3".into() }], text: Some(text.into()), unverified: vec![], elapsed_ms: 3, error: None, message: None };
        save(&conn, 7, &serde_json::to_string(&d("first")).unwrap(), 1).unwrap();
        save(&conn, 7, &serde_json::to_string(&d("redo")).unwrap(), 2).unwrap();
        let got = load(&conn, 7).unwrap().unwrap();
        assert_eq!(got.text.as_deref(), Some("redo"));
        assert_eq!(got.facts[0].id, "F1");
        assert_eq!(delete(&conn, 7).unwrap(), 1);
        assert!(load(&conn, 7).unwrap().is_none());
    }
}
