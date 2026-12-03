//! Spoken debrief: when a session ends, the engineer says how it went in 20 s
//! or less, and the text stays with the session (session page, pit wall).
//!
//! - **End**: no telemetry for `GONE_MS` (game closed), or `MENU_MS` stopped in
//!   the pits or out of the car (menu, replay). A pause is not an end.
//! - **When**: at least `MIN_LAPS` timed laps since the last debrief of that
//!   session, and the laps are fresh. Driving on into a second run updates it.
//! - **What**: PB or not, best lap against the previous best and the simulated
//!   lap, the one or two corners that cost the most, kilometres. Corners are
//!   `debrief::CornerFinding`s worked out from the stored laps with the
//!   session page's rules; what to do there comes from `plan`'s findings.
//! - **Words**: a template over those facts. The local model rewords it only
//!   when it is already loaded and answers within `MODEL_MS`, and only a reply
//!   with the template's numbers, in the template's order, is used.
//! - **Voice**: the engineer's (Kokoro, /ws/engineer), so nothing is said when
//!   the engineer is off or no page is open. The text is kept either way.
//!
//! Setting (settings table, `spoken_debrief`): off, short (default) or full.

use crate::debrief::{self, CornerFinding};
use crate::engineer::{say_diff, say_lap, words};
use crate::reference::RefLap;
use crate::sessions::{self, SESSION_GAP_MS};
use crate::store::{self, PlayerLap};
use crate::{recorder, Shared};
use axum::extract::{Path as UrlPath, Query, State};
use axum::http::StatusCode;
use axum::routing::get;
use axum::{Json, Router};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;
use std::time::{Duration, Instant};

/// No telemetry this long: the game was closed.
pub const GONE_MS: u64 = 30_000;
/// Stopped in the pits, or in the menu, this long.
pub const MENU_MS: u64 = 60_000;
/// Timed laps needed for a debrief.
pub const MIN_LAPS: usize = 3;
/// The newest lap must be younger than this, else nothing was stored this time.
const FRESH_MS: i64 = 20 * 60 * 1000;
/// Longest debrief (seconds spoken), and the voice's pace.
pub const MAX_S: f32 = 20.0;
const WORDS_PER_S: f32 = 2.7;
/// The local model has this long, all in.
pub const MODEL_MS: u64 = 4_000;
const STOPPED_KMH: f32 = 2.0;
/// A corner is worth naming when it costs at least this (s); a tenth reads as a tenth.
const CORNER_MIN_S: f64 = 0.05;
/// The session page's rules (web/src/sessions.ts).
const INCONSISTENT_STD_S: f64 = 0.08;
const INCONSISTENT_VS_MEDIAN: f64 = 1.5;
const SLOW_S: f64 = 0.08;
const MORE_SPEED: &str = "carry more speed to the apex";
const SETTING: &str = "spoken_debrief";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    Off,
    #[default]
    Short,
    Full,
}

// ------------------------------------------------------------------ when

/// One reading of the live state.
#[derive(Clone, Copy, Debug, Default)]
pub struct Tick {
    pub now_ms: u64,
    /// Time since the last packet; None before any.
    pub rx_age_ms: Option<u64>,
    /// The game's status: 0 off (menu), 1 replay, 2 live, 3 pause.
    pub status: i32,
    pub in_pit: bool,
    pub speed_kmh: f32,
    /// Player laps stored since the server started.
    pub laps: u32,
}

/// Says once per stop that the session may be over, when laps were driven since.
#[derive(Default)]
pub struct Detector {
    baseline: Option<u32>,
    since: Option<u64>,
}

impl Detector {
    pub fn tick(&mut self, t: &Tick) -> bool {
        let base = *self.baseline.get_or_insert(t.laps);
        if t.laps <= base {
            self.since = None;
            return false;
        }
        let gone = t.rx_age_ms.is_none_or(|a| a >= GONE_MS);
        let out = matches!(t.status, 0 | 1) || (t.status == 2 && t.in_pit && t.speed_kmh < STOPPED_KMH);
        let waited = if out {
            t.now_ms - *self.since.get_or_insert(t.now_ms) > MENU_MS
        } else {
            self.since = None;
            false
        };
        if gone || waited {
            self.baseline = Some(t.laps);
            self.since = None;
            return true;
        }
        false
    }
}

/// Whether session `s` (oldest lap first) gets a debrief; `last` is the last
/// lap the previous one covered.
pub fn due(s: &[&PlayerLap], last: Option<i64>, now_ms: i64) -> bool {
    let new = s.iter().filter(|l| l.kind == "timed" && last.is_none_or(|id| l.id > id)).count();
    new >= MIN_LAPS && s.last().is_some_and(|l| now_ms - l.recorded_at <= FRESH_MS)
}

// ------------------------------------------------------------------ facts

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Cost {
    /// A normal lap loses this to your best through the corner.
    Varies(f64),
    /// Your best through the corner is this slower than the simulated lap.
    Slow(f64),
}

impl Cost {
    fn s(self) -> f64 {
        match self {
            Cost::Varies(s) | Cost::Slow(s) => s,
        }
    }
}

/// A corner to work on.
#[derive(Clone, Debug, PartialEq)]
pub struct Work {
    pub corner: u32,
    pub cost: Cost,
    /// What to do: "carry more speed to the apex".
    pub how: Option<&'static str>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Facts {
    pub best_ms: Option<i32>,
    /// Best on this car and track before the session.
    pub before_ms: Option<i32>,
    pub sim_ms: Option<i32>,
    pub work: Vec<Work>,
    /// When no corner stands out: "mid-corner understeer".
    pub general: Option<String>,
    /// The session's focus, scored (crate::focus).
    pub focus: Option<String>,
    pub km: f64,
    pub laps: usize,
    pub valid: usize,
}

/// Corner findings from the session's valid laps, as the session page does it:
/// `times[lap][corner]` (s) and the sim's time through each corner.
pub fn findings(ns: &[u32], times: &[Vec<f64>], sim: Option<&[f64]>) -> Vec<CornerFinding> {
    if times.is_empty() {
        return Vec::new();
    }
    let col = |k: usize| times.iter().map(|t| t[k]).collect::<Vec<f64>>();
    let mean = |v: &[f64]| v.iter().sum::<f64>() / v.len() as f64;
    let std = |v: &[f64]| {
        let m = mean(v);
        if v.len() < 2 { 0.0 } else { (v.iter().map(|x| (x - m).powi(2)).sum::<f64>() / (v.len() - 1) as f64).sqrt() }
    };
    let median = |mut v: Vec<f64>| {
        v.sort_by(f64::total_cmp);
        if v.is_empty() { 0.0 } else { (v[(v.len() - 1) / 2] + v[v.len() / 2]) / 2.0 }
    };
    let limit = INCONSISTENT_STD_S.max(INCONSISTENT_VS_MEDIAN * median((0..ns.len()).map(|k| std(&col(k))).collect()));
    ns.iter()
        .enumerate()
        .map(|(k, n)| {
            let v = col(k);
            let best = v.iter().copied().fold(f64::INFINITY, f64::min);
            let slow_by = sim.map(|s| best - s[k]);
            let verdict = if v.len() >= 3 && std(&v) >= limit {
                "inconsistent"
            } else if slow_by.is_some_and(|d| d >= SLOW_S) {
                "slow"
            } else {
                "ok"
            };
            CornerFinding {
                n: *n,
                best_s: best,
                avg_s: mean(&v),
                std_s: std(&v),
                // The consistency card's "free time".
                spread_cost_s: median(v.clone()) - best,
                slow_by_s: slow_by,
                verdict: verdict.into(),
                ..Default::default()
            }
        })
        .collect()
}

/// The two corners that cost the most.
pub fn biggest(f: &[CornerFinding], how: &BTreeMap<u32, &'static str>) -> Vec<Work> {
    let mut v: Vec<Work> = f
        .iter()
        .filter_map(|c| {
            let cost = match c.verdict.as_str() {
                "inconsistent" => Cost::Varies(c.spread_cost_s),
                "slow" => Cost::Slow(c.slow_by_s?),
                _ => return None,
            };
            // "More speed" is no answer to a corner you already take well now and then.
            let how = how.get(&c.n).copied().filter(|h| matches!(cost, Cost::Slow(_)) || *h != MORE_SPEED);
            (cost.s() >= CORNER_MIN_S).then(|| Work { corner: c.n, cost, how })
        })
        .collect();
    v.sort_by(|a, b| b.cost.s().total_cmp(&a.cost.s()));
    v.truncate(2);
    v
}

/// What to do at each corner, from the plan's findings (the first one wins:
/// grip, braking, limits).
fn hows(items: &[crate::plan::Item]) -> BTreeMap<u32, &'static str> {
    use crate::plan::Kind;
    let mut out = BTreeMap::new();
    for i in items {
        let how = match i.kind {
            Kind::Braking if i.todo.contains("too early") => "carry some brake into the turn",
            Kind::Braking => "ease off the brake as you turn",
            Kind::Limits => "keep it inside the track limits",
            Kind::Grip => MORE_SPEED,
            _ => continue,
        };
        if let Some(n) = i.corner {
            out.entry(n).or_insert(how);
        }
    }
    out
}

/// Everything the debrief of session `s` may say.
pub fn gather(conn: &Connection, db: &Path, ac_root: &Path, s: &[&PlayerLap], all: &[PlayerLap]) -> Facts {
    let first = s[0];
    let st = sessions::stats(s.iter().copied());
    let start = first.recorded_at - first.lap_ms as i64;
    let before = sessions::stats(all.iter().filter(|l| l.combo() == first.combo() && l.recorded_at <= start));
    let sim = st.best_lap_id.and_then(|id| crate::simlap::compute(conn, ac_root, id).ok()).map(|(_, s)| s);
    let sim_ms = sim.as_ref().map(|s| (s.lap_s * 1000.0).round() as i32);
    let field = |n: &str| recorder::FIELDS.iter().position(|f| *f == n).unwrap_or(0);
    let (fx, fz, fp, ft) = (field("x"), field("z"), field("pos"), field("t_ms"));
    let list = crate::corners::for_track(conn, &first.game, &first.track, &first.layout);
    // Laps and zones of the session page's consistency card, so the two agree.
    let len = s.iter().map(|l| l.track_length_m).fold(0.0, f32::max);
    let segs = if list.corners.is_empty() { Vec::new() } else { crate::consistency::segments(&list.corners, len) };
    let used: Vec<i64> = crate::consistency::used_laps(s, &Default::default()).iter().map(|l| l.id).collect();
    let through = |r: &RefLap| {
        let t = |&(from, to): &(f32, f32)| crate::weekly::corner_ms(r, from, if to > 1.0 { to - 1.0 } else { to }) as f64 / 1000.0;
        segs.iter().map(t).collect::<Vec<f64>>()
    };
    let (mut m, mut times) = (0.0, Vec::new());
    for l in s {
        let Ok(Some((_, ms, blob))) = store::lap_with_context(conn, l.id) else { continue };
        let cols = recorder::decode_columns(&blob);
        if let (Some(x), Some(z)) = (cols.get(fx), cols.get(fz)) {
            m += crate::distance::path_m(x, z);
        }
        if let (true, Some(p), Some(t)) = (used.contains(&l.id), cols.get(fp), cols.get(ft)) {
            times.extend(RefLap::new(l.id, ms, p, t).map(|r| through(&r)));
        }
    }
    let sim_times = sim.as_ref().zip(sim_ms).and_then(|(s, ms)| {
        let cols = s.columns();
        RefLap::new(-1, ms, cols.get(fp)?, cols.get(ft)?).map(|r| through(&r))
    });
    let ns: Vec<u32> = list.corners.iter().map(|c| c.n).collect();
    let items = crate::plan::candidates_of(conn, db, ac_root, s);
    let work = biggest(&findings(&ns, &times, sim_times.as_deref()), &hows(&items));
    let general = items.iter().find(|i| i.kind == crate::plan::Kind::Balance).map(|i| i.label.to_lowercase());
    Facts {
        best_ms: st.best_ms,
        before_ms: before.best_ms,
        sim_ms,
        work,
        general,
        focus: crate::focus::debrief(conn, s, all).map(|f| f.text),
        km: m / 1000.0,
        laps: s.iter().filter(|l| l.kind == "timed").count(),
        valid: s.iter().filter(|l| l.counts()).count(),
    }
}

// ------------------------------------------------------------------ words

/// "1:44.7"
pub(crate) fn lap(ms: i32) -> String {
    let t = (ms.max(0) + 50) / 100;
    if t >= 600 { format!("{}:{:02}.{}", t / 600, t / 10 % 60, t % 10) } else { format!("{}.{} seconds", t / 10, t % 10) }
}

/// "0.3 seconds", or words when it would round to nothing.
pub(crate) fn diff(ms: i32) -> String {
    let t = (ms.unsigned_abs() + 50) / 100;
    match t {
        0 => "a few hundredths".into(),
        10 => "1 second".into(),
        _ => format!("{} seconds", one_decimal(t as f64 / 10.0)),
    }
}

fn one_decimal(v: f64) -> String {
    format!("{v:.1}").trim_end_matches(".0").to_string()
}

fn work_text(w: &Work, lead: &str) -> String {
    let (n, ms) = (w.corner, (w.cost.s() * 1000.0).round() as i32);
    let why = match w.cost {
        Cost::Varies(_) => format!("your time there varies, it costs {} a lap", diff(ms)),
        Cost::Slow(_) => format!("{} off the simulated lap", diff(ms)),
    };
    let how = w.how.map(|h| format!(", {h}")).unwrap_or_default();
    format!("{lead} turn {n}: {why}{how}.")
}

fn sentences(f: &Facts, mode: Mode) -> Vec<(u8, String)> {
    let mut v: Vec<(u8, String)> = Vec::new();
    v.push((0, match (f.best_ms, f.before_ms) {
        (None, _) => "Session done, no valid lap this time.".into(),
        (Some(b), None) => format!("First best here: {}.", lap(b)),
        (Some(b), Some(p)) if b < p => format!("New personal best, {}, {} faster than before.", lap(b), diff(p - b)),
        (Some(b), Some(p)) if b == p => format!("Best lap {}, level with your personal best.", lap(b)),
        (Some(b), Some(p)) => format!("No personal best. Best lap {}, {} off it.", lap(b), diff(b - p)),
    }));
    v.extend(f.focus.iter().map(|t| (0, t.clone())));
    if let (Some(b), Some(s)) = (f.best_ms, f.sim_ms) {
        // A simulated lap well under your own pace is a bad simulation: not worth a word.
        match b - s {
            d if d >= 50 => v.push((2, format!("The simulated lap is {} quicker.", diff(d)))),
            d if d > -50 => v.push((2, "That matches the simulated lap.".into())),
            _ => {}
        }
    }
    match (f.work.first(), &f.general) {
        (Some(w), _) => v.push((1, work_text(w, "Work on"))),
        (None, Some(g)) => v.push((1, format!("Main thing to work on: {g}."))),
        _ => {}
    }
    if mode == Mode::Full {
        if let Some(w) = f.work.get(1) {
            v.push((3, work_text(w, "Then")));
        }
        v.push((4, format!("{} of {} timed laps valid.", f.valid, f.laps)));
    }
    if f.km >= 0.1 {
        v.push((1, format!("{} kilometres this session.", one_decimal(f.km))));
    }
    v
}

/// Seconds the voice needs for `speech`.
pub fn spoken_s(speech: &str, speed: f32) -> f32 {
    speech.split(|c: char| c.is_whitespace() || c == '-').filter(|w| !w.is_empty()).count() as f32 / (WORDS_PER_S * speed.max(0.1))
}

/// The template: what fits in `MAX_S`, the least important left out first.
pub fn template(f: &Facts, mode: Mode, speed: f32) -> String {
    let mut v = sentences(f, mode);
    loop {
        let text = v.iter().map(|(_, s)| s.as_str()).collect::<Vec<_>>().join(" ");
        let worst = v.iter().map(|(p, _)| *p).max().unwrap_or(0);
        if worst == 0 || spoken_s(&speech(&text), speed) <= MAX_S {
            return text;
        }
        let at = v.iter().rposition(|(p, _)| *p == worst).unwrap();
        v.remove(at);
    }
}

/// The text as the voice says it: numbers in words.
pub fn speech(text: &str) -> String {
    let b = text.as_bytes();
    let (mut out, mut i) = (String::new(), 0);
    while i < b.len() {
        if !b[i].is_ascii_digit() {
            let start = i;
            while i < b.len() && !b[i].is_ascii_digit() {
                i += 1;
            }
            out += &text[start..i];
            continue;
        }
        let start = i;
        while i < b.len() && (b[i].is_ascii_digit() || (matches!(b[i], b'.' | b':') && b.get(i + 1).is_some_and(u8::is_ascii_digit))) {
            i += 1;
        }
        let n = &text[start..i];
        if let Some((m, s)) = n.split_once(':') {
            let ms = m.parse::<f64>().unwrap_or(0.0) * 60_000.0 + s.parse::<f64>().unwrap_or(0.0) * 1000.0;
            out += &say_lap(ms.round() as i32);
        } else if let Some(v) = (n.contains('.') && text[i..].starts_with(" seconds")).then(|| n.parse::<f64>().ok()).flatten() {
            out += &say_diff((v * 1000.0).round() as i32);
            i += " seconds".len();
        } else {
            let (whole, frac) = n.split_once('.').unwrap_or((n, ""));
            out += &words(whole.parse().unwrap_or(0));
            if !frac.is_empty() {
                out += " point";
                for d in frac.chars() {
                    out += " ";
                    out += &words(d.to_digit(10).unwrap_or(0));
                }
            }
        }
    }
    out
}

// ------------------------------------------------------------------ the model

const SYSTEM: &str = "You are a race engineer on the radio. Reword the debrief you are given so it sounds natural, in plain words. \
Keep every number exactly as written and in the same order. Never add a number, a corner or a claim, and never write a number as a word. \
Keep 'seconds', 'turn' and 'kilometres' next to their numbers. One paragraph, no longer than the original, no markdown, no greeting.";

/// Words that are numbers (or fractions): the reply may hold none the template does not.
const NUMBER_WORDS: [&str; 30] = [
    "zero", "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten", "eleven", "twelve", "thirteen", "fourteen", "fifteen", "sixteen",
    "seventeen", "eighteen", "nineteen", "twenty", "thirty", "forty", "fifty", "sixty", "hundred", "half", "quarter", "tenth", "tenths", "dozen",
];

/// Every run of digits, with its decimals or lap-time colon ("T5" too).
fn digits(text: &str) -> Vec<&str> {
    let b = text.as_bytes();
    let (mut out, mut i) = (Vec::new(), 0);
    while i < b.len() {
        let start = i;
        while i < b.len() && (b[i].is_ascii_digit() || (i > start && matches!(b[i], b'.' | b':') && b.get(i + 1).is_some_and(u8::is_ascii_digit))) {
            i += 1;
        }
        if i > start {
            out.push(&text[start..i]);
        } else {
            i += 1;
        }
    }
    out
}

fn lower_words(text: &str) -> Vec<String> {
    text.to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(String::from).collect()
}

/// A model reply that can be said: the draft's numbers in the draft's order,
/// nothing new claimed, and short enough. None = use the template.
pub fn accept(reply: &str, draft: &str, speed: f32) -> Option<String> {
    let r = reply.split_whitespace().collect::<Vec<_>>().join(" ");
    let (rw, dw) = (lower_words(&r), lower_words(draft));
    let has = |v: &[String], w: &str| v.iter().any(|x| x == w);
    // Words that turn a fact round, or a claim the draft does not make.
    let claims = ["faster", "quicker", "slower", "record", "pb", "best", "personal", "first", "no", "not", "new", "missed", "improved", "behind", "ahead", "beat", "matches", "varies", "simulated"];
    // What the draft says must still be there.
    let must = ["first", "personal", "no", "new", "faster", "level", "simulated", "varies", "valid"];
    let ok = !r.is_empty()
        && !r.chars().any(|c| matches!(c, '*' | '#' | '[' | ']' | '_' | '`' | '-' | '+' | '−' | '%'))
        && !r.chars().any(|c| c.is_numeric() && !c.is_ascii_digit())
        && debrief::unverified(&r, &[debrief::Fact { id: "F1".into(), text: draft.into() }]).is_empty()
        && digits(&r) == digits(draft)
        && NUMBER_WORDS.iter().all(|w| !has(&rw, w) || has(&dw, w))
        && claims.iter().all(|w| !has(&rw, w) || has(&dw, w))
        && must.iter().all(|w| !has(&dw, w) || has(&rw, w))
        && r.matches("seconds").count() == draft.matches("seconds").count()
        && r.matches("kilometres").count() == draft.matches("kilometres").count()
        && r.to_lowercase().matches("turn ").count() >= draft.matches("turn ").count()
        && crate::focus::verdict_kept(&r, draft)
        && spoken_s(&speech(&r), speed) <= MAX_S;
    ok.then_some(r)
}

/// Is `model` loaded (Ollama's /api/ps)? A cold load never makes the deadline,
/// and would take the graphics card while the game may still be running.
fn loaded(url: &str, model: &str) -> bool {
    let Ok((200, b)) = crate::engineer::http(url, "GET", "/api/ps", b"", Duration::from_millis(1500)) else { return false };
    let v: serde_json::Value = serde_json::from_slice(&b).unwrap_or_default();
    v["models"].as_array().is_some_and(|m| m.iter().any(|m| m["name"] == model || m["model"] == model))
}

/// The model's wording of `draft`, when it is loaded, in time and passes `accept`.
pub fn reword(url: &str, model: &str, draft: &str, speed: f32, within: Duration) -> Option<String> {
    let (tx, rx) = std::sync::mpsc::channel();
    let (u, m, d) = (url.to_string(), model.to_string(), draft.to_string());
    std::thread::spawn(move || {
        if !loaded(&u, &m) {
            return;
        }
        let think = if m.starts_with("gpt-oss") { serde_json::json!("low") } else { serde_json::json!(false) };
        let body = serde_json::json!({
            "model": m, "stream": false, "think": think, "options": { "temperature": 0.3 },
            "messages": [{ "role": "system", "content": SYSTEM }, { "role": "user", "content": d }],
        });
        let Ok((200, b)) = crate::engineer::http(&u, "POST", "/api/chat", body.to_string().as_bytes(), within) else { return };
        if let Ok(t) = debrief::reply_text(&b) {
            let _ = tx.send(t);
        }
    });
    accept(&rx.recv_timeout(within).ok()?, draft, speed)
}

// ------------------------------------------------------------------ kept with the session

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Saved {
    pub session: i64,
    /// Last lap it covers.
    pub last_lap: i64,
    pub saved_ms: i64,
    pub text: String,
    /// Sent to the voice (false: engineer off, no page open, or driving again).
    pub spoken: bool,
    /// "template" or "model".
    pub source: String,
}

fn ensure(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch("CREATE TABLE IF NOT EXISTS spoken_debriefs (session_key INTEGER PRIMARY KEY, body TEXT NOT NULL, saved_ms INTEGER NOT NULL)")
}

fn save(conn: &Connection, d: &Saved) -> rusqlite::Result<()> {
    ensure(conn)?;
    let body = serde_json::to_string(d).unwrap_or_default();
    conn.execute("INSERT OR REPLACE INTO spoken_debriefs (session_key, body, saved_ms) VALUES (?1, ?2, ?3)", params![d.session, body, d.saved_ms])?;
    Ok(())
}

/// The debrief of session `key`, or the latest one.
fn saved(conn: &Connection, key: Option<i64>) -> rusqlite::Result<Option<Saved>> {
    ensure(conn)?;
    let body: Option<String> = conn
        .query_row("SELECT body FROM spoken_debriefs WHERE ?1 IS NULL OR session_key = ?1 ORDER BY saved_ms DESC LIMIT 1", [key], |r| r.get(0))
        .optional()?;
    Ok(body.and_then(|b| serde_json::from_str(&b).ok()))
}

/// exclude.rs: the session was deleted.
pub fn delete(conn: &Connection, key: i64) -> rusqlite::Result<usize> {
    ensure(conn)?;
    conn.execute("DELETE FROM spoken_debriefs WHERE session_key = ?1", [key])
}

pub fn mode(conn: &Connection) -> Mode {
    store::setting(conn, SETTING).and_then(|s| serde_json::from_value(serde_json::Value::String(s)).ok()).unwrap_or_default()
}

// ------------------------------------------------------------------ live loop

fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)
}

/// The session ended: work the debrief out, save it, say it. Blocking.
fn run(app: &Shared) -> Option<()> {
    let conn = store::open(&app.db_path).ok()?;
    let mode = mode(&conn);
    if mode == Mode::Off {
        return None;
    }
    let all = store::player_laps(&conn).ok()?;
    let groups = sessions::group_sessions(&all, SESSION_GAP_MS);
    let s = groups.first()?;
    let key = s[0].id;
    let last = saved(&conn, Some(key)).ok().flatten().map(|d| d.last_lap);
    if !due(s, last, now_ms()) {
        return None;
    }
    let speed = app.engineer.settings().speed;
    let draft = template(&gather(&conn, &app.db_path, &app.ac_root, s, &all), mode, speed);
    let url = std::env::var("LAPTRACE_OLLAMA").unwrap_or_else(|_| debrief::DEFAULT_URL.into());
    let model = std::env::var("LAPTRACE_DEBRIEF_MODEL").unwrap_or_else(|_| debrief::DEFAULT_MODEL.into());
    let reworded = reword(&url, &model, &draft, speed, Duration::from_millis(MODEL_MS));
    let source = if reworded.is_some() { "model" } else { "template" };
    let text = reworded.unwrap_or(draft);
    let mut d = Saved { session: key, last_lap: s.last()?.id, saved_ms: now_ms(), text, spoken: false, source: source.into() };
    if let Err(e) = save(&conn, &d) {
        eprintln!("laptrace-server: could not save the spoken debrief: {e}");
    }
    // Back on track while it was being worked out: text only.
    let driving = {
        let l = app.live.lock().unwrap();
        l.last_rx.is_some_and(|r| r.elapsed() < Duration::from_secs(2)) && l.graphics.as_ref().is_some_and(|g| g.status == 2) && l.physics.as_ref().is_some_and(|p| p.speed_kmh > 30.0)
    };
    if !driving {
        if let Some(out) = app.engineer.say_debrief(&d.text, &speech(&d.text)) {
            d.spoken = out.error.is_none();
            let _ = save(&conn, &d);
        }
    }
    eprintln!("laptrace-server: session debrief ({source}, {}): {}", if d.spoken { "spoken" } else { "text only" }, d.text);
    Some(())
}

/// Watches the live state for the end of a session.
pub fn spawn(app: Shared) {
    tokio::spawn(async move {
        let start = Instant::now();
        let mut det = Detector::default();
        let mut tick = tokio::time::interval(Duration::from_secs(2));
        loop {
            tick.tick().await;
            let t = {
                let l = app.live.lock().unwrap();
                Tick {
                    now_ms: start.elapsed().as_millis() as u64,
                    rx_age_ms: l.last_rx.map(|r| r.elapsed().as_millis() as u64),
                    status: l.graphics.as_ref().map_or(0, |g| g.status),
                    in_pit: l.graphics.as_ref().is_some_and(|g| g.is_in_pit != 0),
                    speed_kmh: l.physics.as_ref().map_or(0.0, |p| p.speed_kmh),
                    laps: l.recorder.laps_recorded,
                }
            };
            if det.tick(&t) {
                let app = app.clone();
                tokio::task::spawn_blocking(move || {
                    // Let the writer store the last lap first.
                    std::thread::sleep(Duration::from_secs(2));
                    run(&app);
                });
            }
        }
    });
}

// ------------------------------------------------------------------ HTTP

#[derive(Serialize, Deserialize)]
struct SettingsBody {
    mode: Mode,
}

#[derive(Deserialize)]
struct PreviewQuery {
    mode: Option<Mode>,
    session: Option<i64>,
}

pub fn routes() -> Router<Shared> {
    Router::new()
        .route("/api/spoken-debrief/settings", get(settings_get).put(settings_put))
        .route("/api/spoken-debrief/preview", get(preview))
        .route("/api/spoken-debrief/latest", get(latest))
        .route("/api/spoken-debrief/{key}", get(of_session))
}

/// `f` on the database, off the async threads.
async fn with_db<T: Send + 'static>(app: Shared, f: impl FnOnce(&Connection, &Shared) -> Result<T, StatusCode> + Send + 'static) -> Result<Json<T>, StatusCode> {
    tokio::task::spawn_blocking(move || {
        let conn = store::open(&app.db_path).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        f(&conn, &app).map(Json)
    })
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
}

async fn settings_get(State(app): State<Shared>) -> Result<Json<SettingsBody>, StatusCode> {
    with_db(app, |c, _| Ok(SettingsBody { mode: mode(c) })).await
}

async fn settings_put(State(app): State<Shared>, Json(b): Json<SettingsBody>) -> Result<Json<SettingsBody>, StatusCode> {
    with_db(app, move |c, _| {
        let v = serde_json::to_value(b.mode).ok().and_then(|v| v.as_str().map(String::from)).unwrap_or_default();
        store::set_setting(c, SETTING, &v).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        Ok(b)
    })
    .await
}

/// What would be said for a session (the latest): the template, nothing saved or spoken.
async fn preview(State(app): State<Shared>, Query(q): Query<PreviewQuery>) -> Result<Json<serde_json::Value>, StatusCode> {
    with_db(app, move |c, app| {
        let all = store::player_laps(c).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        let groups = sessions::group_sessions(&all, SESSION_GAP_MS);
        let s = match q.session {
            Some(k) => groups.iter().find(|s| s[0].id == k),
            None => groups.iter().find(|s| s.iter().filter(|l| l.kind == "timed").count() >= MIN_LAPS),
        }
        .ok_or(StatusCode::NOT_FOUND)?;
        let speed = app.engineer.settings().speed;
        let m = q.mode.filter(|m| *m != Mode::Off).unwrap_or_default();
        let text = template(&gather(c, &app.db_path, &app.ac_root, s, &all), m, speed);
        let speech = speech(&text);
        let seconds = spoken_s(&speech, speed).round();
        Ok(serde_json::json!({ "session": s[0].id, "text": text, "speech": speech, "seconds": seconds }))
    })
    .await
}

async fn latest(State(app): State<Shared>) -> Result<Json<Option<Saved>>, StatusCode> {
    with_db(app, |c, _| saved(c, None).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)).await
}

/// The debrief kept with a session, null when none.
async fn of_session(State(app): State<Shared>, UrlPath(key): UrlPath<i64>) -> Result<Json<Option<Saved>>, StatusCode> {
    with_db(app, move |c, _| saved(c, Some(key)).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)).await
}

// ------------------------------------------------------------------ tests

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::{Arc, Mutex};

    fn lap_at(id: i64, kind: &str, at: i64) -> PlayerLap {
        PlayerLap {
            id,
            game: "evo".into(),
            track: "spa".into(),
            layout: "".into(),
            car: "gt3".into(),
            lap_number: id as i32,
            lap_ms: 100_000,
            sector_ms: vec![],
            valid: true,
            kind: kind.into(),
            invalid_reason: None,
            track_length_m: 7000.0,
            recorded_at: at,
            setup: None,
            incar: None,
            tyres: None,
        }
    }

    fn facts() -> Facts {
        Facts {
            best_ms: Some(104_721),
            before_ms: Some(105_321),
            sim_ms: Some(103_500),
            work: vec![
                Work { corner: 5, cost: Cost::Slow(0.412), how: Some("carry more speed to the apex") },
                Work { corner: 8, cost: Cost::Varies(0.21), how: None },
            ],
            general: None,
            focus: None,
            km: 25.23,
            laps: 7,
            valid: 5,
        }
    }

    // ---- when

    /// Ticks every 2 s from `from` to `to` (s); the time it fired.
    fn drive(d: &mut Detector, from: u64, to: u64, t: Tick) -> Option<u64> {
        (from..=to).step_by(2).find(|s| d.tick(&Tick { now_ms: s * 1000, ..t }))
    }
    const LIVE: Tick = Tick { now_ms: 0, rx_age_ms: Some(10), status: 2, in_pit: false, speed_kmh: 150.0, laps: 0 };

    #[test]
    fn fires_after_a_minute_stopped_in_the_pits_once() {
        let mut d = Detector::default();
        assert_eq!(drive(&mut d, 0, 10, LIVE), None);
        let pits = Tick { in_pit: true, speed_kmh: 0.0, laps: 4, ..LIVE };
        assert_eq!(drive(&mut d, 12, 72, pits), None, "60 s is not more than 60 s");
        assert_eq!(drive(&mut d, 74, 100, pits), Some(74));
        assert_eq!(drive(&mut d, 102, 600, pits), None, "once per stop");
        assert_eq!(drive(&mut d, 602, 700, Tick { laps: 5, ..LIVE }), None);
        assert_eq!(drive(&mut d, 702, 800, Tick { laps: 5, ..pits }), Some(764), "another lap, another stop");
    }

    #[test]
    fn driving_in_between_starts_the_minute_again_and_a_pause_is_not_an_end() {
        let mut d = Detector::default();
        d.tick(&LIVE);
        let pits = Tick { in_pit: true, speed_kmh: 0.0, laps: 3, ..LIVE };
        assert_eq!(drive(&mut d, 2, 50, pits), None);
        assert_eq!(drive(&mut d, 52, 54, Tick { laps: 3, ..LIVE }), None);
        assert_eq!(drive(&mut d, 56, 114, pits), None);
        assert_eq!(drive(&mut d, 116, 900, Tick { status: 3, laps: 3, ..LIVE }), None);
    }

    #[test]
    fn fires_in_the_menu_and_when_the_game_is_gone() {
        for status in [0, 1] {
            let mut d = Detector::default();
            d.tick(&LIVE);
            assert_eq!(drive(&mut d, 2, 200, Tick { status, laps: 3, ..LIVE }), Some(64));
        }
        let mut d = Detector::default();
        d.tick(&LIVE);
        assert!(!d.tick(&Tick { rx_age_ms: Some(GONE_MS - 1), laps: 3, ..LIVE }));
        assert!(d.tick(&Tick { rx_age_ms: Some(GONE_MS), laps: 3, ..LIVE }));
    }

    #[test]
    fn nothing_without_a_lap() {
        let mut d = Detector::default();
        assert_eq!(drive(&mut d, 0, 600, Tick { rx_age_ms: None, status: 0, ..LIVE }), None);
        let mut d = Detector::default();
        assert_eq!(drive(&mut d, 0, 600, Tick { laps: 12, status: 0, ..LIVE }), None, "laps from before the server watched");
    }

    #[test]
    fn needs_three_new_timed_fresh_laps() {
        let laps = [lap_at(1, "outlap", 1), lap_at(2, "timed", 2), lap_at(3, "timed", 3), lap_at(4, "timed", 4), lap_at(5, "timed", 5)];
        let s: Vec<&PlayerLap> = laps.iter().collect();
        assert!(!due(&s[..3], None, 10), "an out lap is not a timed lap");
        assert!(due(&s[..4], None, 10));
        assert!(!due(&s, Some(4), 10), "one lap since the last debrief");
        assert!(due(&s, Some(2), 10));
        assert!(!due(&s, None, 5 + FRESH_MS + 1), "an old session");
        assert!(!due(&[], None, 0));
    }

    // ---- words

    #[test]
    fn short_says_pb_sim_one_corner_and_km() {
        assert_eq!(
            template(&facts(), Mode::Short, 1.0),
            "New personal best, 1:44.7, 0.6 seconds faster than before. The simulated lap is 1.2 seconds quicker. \
             Work on turn 5: 0.4 seconds off the simulated lap, carry more speed to the apex. 25.2 kilometres this session."
        );
    }

    #[test]
    fn full_drops_the_least_important_to_stay_under_twenty_seconds() {
        let full = template(&facts(), Mode::Full, 1.5);
        assert!(full.contains("Then turn 8: your time there varies, it costs 0.2 seconds a lap."), "{full}");
        assert!(full.contains("5 of 7 timed laps valid."));
        for speed in [0.7, 1.0, 1.5] {
            for mode in [Mode::Short, Mode::Full] {
                let t = template(&facts(), mode, speed);
                assert!(spoken_s(&speech(&t), speed) <= MAX_S, "{speed}: {t}");
                assert!(t.contains("1:44.7") && t.contains("turn 5") && t.contains("kilometres"), "{t}");
            }
        }
        assert!(!template(&facts(), Mode::Full, 0.7).contains("timed laps valid"));
    }

    #[test]
    fn openings_for_every_case() {
        let t = |best, before| template(&Facts { best_ms: best, before_ms: before, ..Default::default() }, Mode::Short, 1.0);
        assert_eq!(t(None, Some(1)), "Session done, no valid lap this time.");
        assert_eq!(t(Some(59_400), None), "First best here: 59.4 seconds.");
        assert_eq!(t(Some(111_261), Some(110_000)), "No personal best. Best lap 1:51.3, 1.3 seconds off it.");
        assert_eq!(t(Some(111_261), Some(111_261)), "Best lap 1:51.3, level with your personal best.");
        assert_eq!(t(Some(111_261), Some(111_290)), "New personal best, 1:51.3, a few hundredths faster than before.");
        let sim = |ms| template(&Facts { best_ms: Some(59_400), sim_ms: Some(ms), ..Default::default() }, Mode::Short, 1.0);
        assert!(sim(59_380).ends_with("That matches the simulated lap."));
        assert!(!sim(90_000).contains("simulated"), "a simulated lap slower than yours is wrong");
        let g = Facts { general: Some("mid-corner understeer".into()), ..Default::default() };
        assert!(template(&g, Mode::Short, 1.0).ends_with("Main thing to work on: mid-corner understeer."));
    }

    #[test]
    fn the_focus_is_always_said() {
        let f = Facts { focus: Some("Focus not met: 1:44.7, 0.2 seconds off the target of 1:44.5.".into()), ..facts() };
        let t = template(&f, Mode::Short, 1.0);
        assert!(t.starts_with("New personal best, 1:44.7, 0.6 seconds faster than before. Focus not met: 1:44.7,"), "{t}");
        assert!(spoken_s(&speech(&t), 1.0) <= MAX_S);
        assert!(accept(&t, &t, 1.0).is_some());
        assert!(accept(&t.replace("not met", "met"), &t, 1.0).is_none());
    }

    #[test]
    fn no_number_has_more_than_one_decimal() {
        for km in [0.14, 3.0, 25.25, 119.99] {
            let t = template(&Facts { km, ..facts() }, Mode::Full, 1.5);
            for n in digits(&t) {
                assert!(n.split('.').nth(1).is_none_or(|d| d.len() == 1), "{n} in {t}");
            }
        }
        assert_eq!(one_decimal(3.0), "3");
    }

    #[test]
    fn spoken_numbers_are_words() {
        assert_eq!(speech("Best lap 1:44.7, 0.6 seconds off it."), "Best lap one forty-four point seven, six tenths off it.");
        assert_eq!(speech("First best here: 59.4 seconds."), "First best here: fifty-nine point four seconds.");
        assert_eq!(speech("Work on turn 5: 1.2 seconds off."), "Work on turn five: one point two seconds off.");
        assert_eq!(speech(&format!("{} off, {} off.", diff(4_020), diff(980))), "four seconds off, one second off.");
        assert_eq!(speech("25.2 kilometres this session."), "twenty-five point two kilometres this session.");
        assert!(digits(&speech(&template(&facts(), Mode::Full, 1.5))).is_empty());
    }

    // ---- corners

    #[test]
    fn corners_are_ranked_by_what_they_cost() {
        // Corner 1 steady and on the sim, 2 steady but 0.3 s slow, 3 all over the place.
        let times = vec![vec![4.0, 5.30, 6.0], vec![4.01, 5.31, 6.9], vec![4.0, 5.32, 6.6], vec![4.01, 5.31, 7.0]];
        let f = findings(&[1, 2, 3], &times, Some(&[4.0, 5.0, 5.9]));
        assert_eq!(f.iter().map(|c| c.verdict.as_str()).collect::<Vec<_>>(), ["ok", "slow", "inconsistent"]);
        let how = BTreeMap::from([(2, MORE_SPEED), (3, MORE_SPEED)]);
        let w = biggest(&f, &how);
        assert_eq!(w.iter().map(|w| w.corner).collect::<Vec<_>>(), [3, 2]);
        assert!(matches!(w[0].cost, Cost::Varies(s) if (s - 0.75).abs() < 1e-9));
        assert!(matches!(w[1].cost, Cost::Slow(s) if (s - 0.3).abs() < 1e-9));
        assert_eq!((w[0].how, w[1].how), (None, Some(MORE_SPEED)));
        assert!(findings(&[1], &[], None).is_empty());
        assert!(biggest(&findings(&[1], &[vec![4.0], vec![4.5]], None), &how).is_empty(), "two laps say nothing about consistency");
    }

    // ---- the model

    #[test]
    fn a_reply_must_keep_the_numbers_and_the_claims() {
        let draft = template(&facts(), Mode::Short, 1.0);
        let good = "New personal best at 1:44.7, 0.6 seconds faster than before. The simulated lap still has 1.2 seconds on you. \
                    Work on turn 5, 0.4 seconds off the simulated lap, carry more speed to the apex. 25.2 kilometres this session.";
        assert!(accept(good, &draft, 1.0).is_some());
        assert!(accept(&good.replace("0.4", "0.5"), &draft, 1.0).is_none(), "another number");
        assert!(accept(&good.replace("turn 5, 0.4", "turn 0.4, 5"), &draft, 1.0).is_none(), "swapped");
        assert!(accept(&good.replace("turn 5", "T7, turn 5"), &draft, 1.0).is_none(), "a corner that is not in the facts");
        assert!(accept(&good.replace("25.2 kilometres", "Many kilometres"), &draft, 1.0).is_none(), "a number left out");
        assert!(accept(&format!("{good} Find three tenths."), &draft, 1.0).is_none(), "a number in words");
        assert!(accept(&good.replace("faster", "slower"), &draft, 1.0).is_none(), "turned round");
        assert!(accept(&format!("**{good}**"), &draft, 1.0).is_none(), "markdown");
        assert!(accept(&format!("{good} {}", "Well driven. ".repeat(30)), &draft, 1.0).is_none(), "too long");
        assert!(accept("", &draft, 1.0).is_none());
        let off = template(&Facts { before_ms: Some(104_000), ..facts() }, Mode::Short, 1.0);
        assert!(accept(&off.replace("No personal best.", "New personal best."), &off, 1.0).is_none(), "a PB that was not");
        assert!(accept(&off, &off, 1.0).is_some());
        assert!(accept("The best lap was 59.4 seconds.", "First best here: 59.4 seconds.", 1.0).is_none(), "a fact dropped");
    }

    /// A one-thread HTTP server on a free port; `reply(request line)` is (type, body, delay).
    fn mock(reply: impl Fn(&str) -> (Vec<u8>, u64) + Send + 'static) -> (String, Arc<Mutex<Vec<String>>>) {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", l.local_addr().unwrap());
        let seen = Arc::new(Mutex::new(Vec::new()));
        let log = seen.clone();
        std::thread::spawn(move || {
            for s in l.incoming() {
                let Ok(mut s) = s else { return };
                let (mut req, mut buf) = (Vec::new(), [0u8; 4096]);
                loop {
                    let n = s.read(&mut buf).unwrap_or(0);
                    req.extend_from_slice(&buf[..n]);
                    let text = String::from_utf8_lossy(&req).to_string();
                    let want = text.lines().find_map(|l| l.strip_prefix("Content-Length: ")).and_then(|v| v.trim().parse::<usize>().ok()).unwrap_or(0);
                    if n == 0 || text.find("\r\n\r\n").is_some_and(|h| req.len() >= h + 4 + want) {
                        break;
                    }
                }
                let text = String::from_utf8_lossy(&req).to_string();
                let (body, delay) = reply(text.lines().next().unwrap_or(""));
                log.lock().unwrap().push(text);
                std::thread::sleep(Duration::from_millis(delay));
                let _ = s.write_all(format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n", body.len()).as_bytes());
                let _ = s.write_all(&body);
            }
        });
        (url, seen)
    }

    fn ollama(loaded: bool, delay: u64) -> (String, Arc<Mutex<Vec<String>>>) {
        mock(move |line| {
            if line.contains("/api/ps") {
                (if loaded { r#"{"models":[{"name":"m","model":"m"}]}"# } else { r#"{"models":[]}"# }.into(), 0)
            } else {
                (r#"{"message":{"content":"That was 1:44.7, well done."}}"#.into(), delay)
            }
        })
    }

    #[test]
    fn the_model_is_used_only_when_loaded_and_in_time() {
        let draft = "Best lap 1:44.7.";
        // "best" is not a claim that must stay; the number is.
        let (url, _) = ollama(true, 0);
        assert_eq!(reword(&url, "m", draft, 1.0, Duration::from_secs(2)).as_deref(), Some("That was 1:44.7, well done."));
        let (url, seen) = ollama(false, 0);
        assert_eq!(reword(&url, "m", draft, 1.0, Duration::from_secs(2)), None);
        assert!(seen.lock().unwrap().iter().all(|r| !r.contains("/api/chat")), "never loads the model");
        let (url, _) = ollama(true, 1500);
        let t0 = Instant::now();
        assert_eq!(reword(&url, "m", draft, 1.0, Duration::from_millis(300)), None);
        assert!(t0.elapsed() < Duration::from_millis(1200), "does not wait past the deadline");
        assert_eq!(reword("http://127.0.0.1:9", "m", draft, 1.0, Duration::from_secs(1)), None);
    }

    // ---- voice (a mock sidecar) and storage

    #[test]
    fn says_it_through_the_engineers_voice() {
        let (url, seen) = mock(|_| (b"RIFFmock".to_vec(), 0));
        let on = crate::engineer::Settings { enabled: true, ..Default::default() };
        let (hub, mut rx) = crate::engineer::Hub::test_hub(on, url.clone());
        let text = "Best lap 1:44.7.";
        let out = hub.say_debrief(text, &speech(text)).expect("spoken");
        assert!(out.error.is_none() && out.audio.is_some());
        let req = seen.lock().unwrap()[0].clone();
        assert!(req.starts_with("POST /speak") && req.contains("one forty-four point seven"), "{req}");
        let got = rx.try_recv().expect("sent to the pit wall");
        assert_eq!((got.msg.kind, got.msg.text.as_str()), ("debrief", text));

        drop(rx);
        assert!(hub.say_debrief(text, "x").is_none(), "nobody listening");
        let (hub, _rx) = crate::engineer::Hub::test_hub(crate::engineer::Settings { enabled: false, ..Default::default() }, url);
        assert!(hub.say_debrief(text, "x").is_none(), "engineer off");
        assert_eq!(seen.lock().unwrap().len(), 1);
    }

    #[test]
    fn kept_with_the_session_and_deleted_with_it() {
        let conn = store::open(Path::new(":memory:")).unwrap();
        assert_eq!(saved(&conn, None).unwrap(), None);
        let d = |session, saved_ms| Saved { session, last_lap: session + 3, saved_ms, text: "Best lap 1:44.7.".into(), spoken: true, source: "template".into() };
        save(&conn, &d(10, 100)).unwrap();
        save(&conn, &d(20, 50)).unwrap();
        save(&conn, &d(10, 200)).unwrap();
        assert_eq!(saved(&conn, Some(20)).unwrap(), Some(d(20, 50)));
        assert_eq!(saved(&conn, None).unwrap(), Some(d(10, 200)), "the latest");
        delete(&conn, 10).unwrap();
        assert_eq!(saved(&conn, Some(10)).unwrap(), None);
    }

    #[test]
    fn the_setting_is_short_until_changed() {
        let conn = store::open(Path::new(":memory:")).unwrap();
        assert_eq!(mode(&conn), Mode::Short);
        for (v, m) in [("off", Mode::Off), ("full", Mode::Full), ("nonsense", Mode::Short)] {
            store::set_setting(&conn, SETTING, v).unwrap();
            assert_eq!(mode(&conn), m);
        }
    }
}
