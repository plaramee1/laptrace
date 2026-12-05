//! Push-to-talk to the race engineer (#57).
//!
//! The pit wall records a question while the driver holds a wheel button and
//! POSTs the audio to /api/engineer/ask. The voice sidecar's /transcribe
//! (faster-whisper, deploy/laptrace-voice) turns it into text, simple keyword
//! rules pick what was asked, and the answer is said through the engineer's Hub:
//! same voice, same radio static, on /ws/engineer like every other message.
//! Anything the rules do not recognise gets "Say again?".
//!
//! The browser only sees the wheel and the microphone while its window has
//! focus, so the server also reads the button and records itself (crate::ptt).

use crate::engineer::{capitalize, fmt_lap, input, say_diff, say_gap, say_lap, words, Input, Out, Rival};
use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, State};
use axum::http::{header, HeaderMap, StatusCode};
use axum::routing::post;
use axum::{Json, Router};
use serde::Serialize;
use std::time::Duration;

/// A few seconds of webm/opus is ~50 KB; a minute of 16 kHz WAV ~2 MB.
const MAX_AUDIO: usize = 4 * 1024 * 1024;

// ---------------------------------------------------------------- intents

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Intent {
    GapAhead,
    GapBehind,
    Fuel,
    LastLap,
    BestLap,
    Position,
    Remaining,
    HowAmIDoing,
    /// "Train turn five", "stop training" (#160, crate::cornercoach).
    Train,
    Unknown,
}

/// What was asked, from keywords. Order matters: "laps of fuel" is fuel, not laps
/// left; "who's behind" is behind even though it says "gap".
pub fn intent(heard: &str) -> Intent {
    let t: String = heard.to_lowercase().chars().map(|c| if c.is_alphanumeric() || c == '\'' { c } else { ' ' }).collect();
    let t = format!(" {} ", t.split_whitespace().collect::<Vec<_>>().join(" "));
    let has = |ws: &[&str]| ws.iter().any(|w| t.contains(&format!(" {w} ")));
    if crate::cornercoach::heard(heard).is_some() {
        Intent::Train
    } else if has(&["fuel", "petrol", "gas", "litres", "liters", "tank"]) {
        Intent::Fuel
    } else if has(&["behind", "behind me", "back", "following", "chasing"]) {
        Intent::GapBehind
    } else if has(&["ahead", "in front", "front", "gap", "gaps", "interval", "leader"]) {
        Intent::GapAhead
    } else if has(&["last lap", "last time", "previous lap", "lap time", "that lap", "last"]) {
        Intent::LastLap
    } else if has(&["best", "fastest", "pb", "personal best", "quickest", "record"]) {
        Intent::BestLap
    } else if has(&["left", "to go", "remaining", "how long", "how many laps", "time", "minutes"]) {
        Intent::Remaining
    } else if has(&["position", "place", "where am i", "what p", "p", "running"]) {
        Intent::Position
    } else if has(&["how am i doing", "how am i going", "how's it going", "how is it going", "doing", "delta", "pace", "how am i"]) {
        Intent::HowAmIDoing
    } else {
        Intent::Unknown
    }
}

// ---------------------------------------------------------------- answers

/// What the answers look at: the engineer's live input plus a few extras.
#[derive(Clone, Debug, Default)]
pub struct Facts {
    /// The game is sending data at all.
    pub connected: bool,
    pub inp: Input,
    /// Best lap this session (the game's), 0 = none.
    pub session_best_ms: i32,
    /// The engineer's own fuel use per lap, if it has measured a lap.
    pub fuel_per_lap: Option<f32>,
    /// Cars in the session (0 = no cars feed).
    pub cars: usize,
}

fn short_name(name: &str) -> String {
    let n = name.trim();
    n.split_whitespace().last().unwrap_or(n).to_string()
}

fn plural(n: u32, one: &str, many: &str) -> String {
    format!("{} {}", words(n), if n == 1 { one } else { many })
}

/// (caption, speech) for a question.
pub fn answer(intent: Intent, f: &Facts) -> (String, String) {
    let say = |s: &str| (s.to_string(), s.to_string());
    if intent == Intent::Unknown {
        return say("Say again?");
    }
    if !f.connected {
        return ("No data from the car".into(), "I've got no data from the car.".into());
    }
    let i = &f.inp;
    match intent {
        Intent::GapAhead | Intent::GapBehind => {
            if !i.race {
                return ("No gaps outside a race".into(), "No gaps, we're not racing.".into());
            }
            if f.cars == 0 {
                return ("No timing for the other cars".into(), "I don't have timing for the other cars.".into());
            }
            let ahead = intent == Intent::GapAhead;
            let rival: Option<&Rival> = if ahead { i.ahead.as_ref() } else { i.behind.as_ref() };
            match rival {
                // Under 0.05 s the timing cannot tell them apart.
                Some(r) if r.gap_s < 0.05 => {
                    let name = short_name(&r.name);
                    (format!("{name} alongside"), format!("{name} right with you."))
                }
                Some(r) => {
                    let name = short_name(&r.name);
                    if ahead {
                        (format!("{name} ahead +{:.1}", r.gap_s), format!("Gap to {name} ahead, {}.", say_gap(r.gap_s)))
                    } else {
                        (format!("{name} behind −{:.1}", r.gap_s), format!("{name} behind, {}.", say_gap(r.gap_s)))
                    }
                }
                None if ahead && i.position == 1 => say("You're leading."),
                None if !ahead && i.position > 0 && i.position as usize >= f.cars => say("Nobody behind."),
                None => ("No gap yet".into(), "No gap yet.".into()),
            }
        }
        Intent::Fuel => {
            let per_lap = f.fuel_per_lap.filter(|v| *v > 0.0).unwrap_or(i.fuel_per_lap);
            if i.fuel <= 0.0 {
                return ("No fuel reading".into(), "I can't see the fuel.".into());
            }
            if !(per_lap > 0.0) {
                let l = i.fuel.round().max(0.0) as u32;
                return (format!("Fuel {:.1} L, use not measured yet", i.fuel), format!("{} in the tank. No fuel use measured yet.", capitalize(&plural(l, "litre", "litres"))));
            }
            let laps = i.fuel / per_lap;
            let n = laps.floor().max(0.0) as u32;
            let to_go = laps_to_go(i);
            let mut text = format!("Fuel for {laps:.1} laps ({:.1} L)", i.fuel);
            let mut speech = format!("Fuel for {}.", plural(n, "lap", "laps"));
            if let Some(g) = to_go.filter(|g| *g > 0.0) {
                if laps >= g {
                    text += ", enough to the end";
                    speech += " Enough to the end.";
                } else {
                    let short = (g - laps).ceil() as u32;
                    text += &format!(", {short} short");
                    speech += &format!(" Short by {}.", plural(short, "lap", "laps"));
                }
            }
            (text, speech)
        }
        Intent::LastLap => {
            if i.last_ms <= 0 {
                return say("No lap completed yet.");
            }
            let lap = i.last_ms;
            match i.pb_ms {
                Some(pb) if lap < pb => (format!("Last lap {} (−{:.3}, PB)", fmt_lap(lap), (pb - lap) as f32 / 1000.0), format!("{}. Personal best.", capitalize(&say_lap(lap)))),
                Some(pb) => {
                    let d = lap - pb;
                    let rel = if d < 50 { "Right on your best.".to_string() } else { format!("{} off your best.", capitalize(&say_diff(d))) };
                    (format!("Last lap {} (+{:.3})", fmt_lap(lap), d as f32 / 1000.0), format!("{}. {rel}", capitalize(&say_lap(lap))))
                }
                None => (format!("Last lap {}", fmt_lap(lap)), format!("{}.", capitalize(&say_lap(lap)))),
            }
        }
        Intent::BestLap => {
            let session = (f.session_best_ms > 0).then_some(f.session_best_ms);
            match (session, i.pb_ms) {
                (Some(s), Some(pb)) if s > pb => (
                    format!("Session best {}, PB {}", fmt_lap(s), fmt_lap(pb)),
                    format!("Best today {}. Your PB is {}.", say_lap(s), say_lap(pb)),
                ),
                (Some(s), _) => (format!("Best lap {}", fmt_lap(s)), format!("Best lap {}.", say_lap(s))),
                (None, Some(pb)) => (format!("No lap this session, PB {}", fmt_lap(pb)), format!("No lap yet today. Your PB is {}.", say_lap(pb))),
                (None, None) => say("No lap completed yet."),
            }
        }
        Intent::Position => {
            if i.position <= 0 {
                return ("No position".into(), "I don't have a position.".into());
            }
            let of = if f.cars > 0 { format!(" of {}", f.cars) } else { String::new() };
            (format!("P{}{of}", i.position), format!("P {}.", words(i.position as u32)))
        }
        Intent::Remaining => {
            if i.total_laps > 0 {
                let left = (i.total_laps - i.completed_laps).max(0) as u32;
                return match left {
                    0 => say("That's the flag."),
                    1 => say("Final lap."),
                    n => (format!("{n} laps to go"), format!("{} to go.", capitalize(&plural(n, "lap", "laps")))),
                };
            }
            match i.time_left_ms {
                Some(t) if t >= 60_000.0 => {
                    let m = (t / 60_000.0).floor() as u32;
                    (format!("{m} min left"), format!("{} left.", capitalize(&plural(m, "minute", "minutes"))))
                }
                Some(t) => {
                    let s = (t / 1000.0).round().max(0.0) as u32;
                    (format!("{s} s left"), format!("{} left.", capitalize(&plural(s, "second", "seconds"))))
                }
                None => ("No time or lap limit".into(), "No limit on this session.".into()),
            }
        }
        Intent::HowAmIDoing => {
            let (Some(d), true) = (i.delta_ms, i.pb_ms.is_some()) else {
                return match (i.last_ms > 0, i.pb_ms) {
                    (true, Some(pb)) => {
                        let d = i.last_ms - pb;
                        (format!("Last lap {:+.3} to your best", d as f32 / 1000.0), if d <= 0 { "Last lap was your best.".into() } else { format!("Last lap {} off your best.", say_diff(d)) })
                    }
                    _ => ("No reference lap yet".into(), "No reference lap yet. Set a time.".into()),
                };
            };
            let caption = format!("{:+.3} to your best", d as f32 / 1000.0);
            let speech = if d.abs() < 50 {
                "Right on your best.".to_string()
            } else if d < 0 {
                format!("{} up on your best.", capitalize(&say_diff(d)))
            } else {
                format!("{} down on your best.", capitalize(&say_diff(d)))
            };
            (caption, speech)
        }
        Intent::Train => say("Copy."),
        Intent::Unknown => unreachable!(),
    }
}

/// Laps still to drive (as the fuel rule counts them), None when unknown.
fn laps_to_go(i: &Input) -> Option<f32> {
    if i.total_laps > 0 {
        return Some((i.total_laps - i.completed_laps).max(0) as f32);
    }
    let pace = i.last_ms.max(i.pb_ms.unwrap_or(0));
    match (i.time_left_ms, pace > 0) {
        (Some(t), true) => Some((t / pace as f32).ceil().max(0.0)),
        _ => None,
    }
}

// ---------------------------------------------------------------- HTTP

pub fn routes() -> Router<crate::Shared> {
    Router::new()
        .route("/api/engineer/ask", post(ask).layer(DefaultBodyLimit::max(MAX_AUDIO)))
        // The wheel button and the microphone read by the server itself (crate::ptt).
        .merge(crate::ptt::routes())
}

#[derive(Serialize)]
pub(crate) struct AskReply {
    /// What Whisper heard.
    pub heard: String,
    pub intent: Intent,
    /// Transcription time in the sidecar, and the whole request's.
    pub transcribe_ms: u64,
    pub total_ms: u64,
    /// The spoken answer (also sent on /ws/engineer).
    pub answer: Out,
}

#[derive(serde::Deserialize)]
struct Transcript {
    text: String,
    #[serde(default)]
    ms: u64,
}

async fn ask(State(app): State<crate::Shared>, headers: HeaderMap, body: Bytes) -> Result<Json<AskReply>, (StatusCode, Json<serde_json::Value>)> {
    let ctype = headers.get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).unwrap_or("application/octet-stream").to_string();
    ask_audio(&app, ctype, body).await.map(Json).map_err(|(code, msg)| (code, Json(serde_json::json!({ "error": msg }))))
}

/// Transcribe a question, pick the intent, say the answer. Used by the browser's
/// POST and by the server's own push-to-talk (crate::ptt).
pub(crate) async fn ask_audio(app: &crate::Shared, ctype: String, body: Bytes) -> Result<AskReply, (StatusCode, String)> {
    let err = |code: StatusCode, msg: String| (code, msg);
    if body.is_empty() {
        return Err(err(StatusCode::BAD_REQUEST, "no audio".into()));
    }
    let t0 = std::time::Instant::now();
    let spoke_ms = crate::recce::spoke_at(&ctype, &body, crate::recce::now_ms()); // recce pins a call where it began (#344)
    let url = app.engineer.voice_url().to_string();
    let r = tokio::task::spawn_blocking(move || post_audio(&url, &ctype, &body))
        .await
        .map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    let tr: Transcript = match r {
        Ok((200, b)) => serde_json::from_slice(&b).map_err(|e| err(StatusCode::BAD_GATEWAY, format!("transcribe: {e}")))?,
        Ok((code, b)) => return Err(err(StatusCode::BAD_GATEWAY, format!("transcribe: HTTP {code} {}", String::from_utf8_lossy(&b)))),
        Err(e) => return Err(err(StatusCode::BAD_GATEWAY, e)),
    };
    let heard = tr.text.trim().to_string();
    let what = intent(&heard);
    let facts = {
        let l = app.live.lock().unwrap();
        let snap = crate::snapshot(&l, &app.reference);
        Facts {
            connected: snap.connected && snap.graphics.is_some(),
            inp: input(&l, &app.reference, 0),
            session_best_ms: snap.graphics.as_ref().map_or(0, |g| g.best_ms),
            fuel_per_lap: app.engineer.fuel_per_lap(),
            cars: snap.cars.as_ref().map_or(0, |c| c.cars.len()),
        }
    };
    let (text, speech) = crate::recce::on_heard(app, &heard, spoke_ms).or_else(|| crate::cornercoach::on_heard(&heard)).unwrap_or_else(|| answer(what, &facts));
    let a = app.clone();
    let out = tokio::task::spawn_blocking(move || a.engineer.answer(text, speech)).await.map_err(|e| err(StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    let reply = AskReply { heard, intent: what, transcribe_ms: tr.ms, total_ms: t0.elapsed().as_millis() as u64, answer: out };
    eprintln!("engineer ask: {:?} -> {:?} -> {:?} ({} ms transcribe, {} ms total)", reply.heard, reply.intent, reply.answer.msg.text, reply.transcribe_ms, reply.total_ms);
    Ok(reply)
}

/// POST the audio to the sidecar's /transcribe (plain HTTP on this machine).
fn post_audio(url: &str, ctype: &str, body: &[u8]) -> Result<(u16, Vec<u8>), String> {
    use std::io::{Read, Write};
    use std::net::{TcpStream, ToSocketAddrs};
    let (host, port) = crate::debrief::host_port(url).ok_or_else(|| format!("{url} is not an http://host:port URL"))?;
    let addrs: Vec<_> = (host.as_str(), port).to_socket_addrs().map_err(|e| format!("{host}: {e}"))?.collect();
    let mut s = addrs
        .iter()
        .find_map(|a| TcpStream::connect_timeout(a, Duration::from_secs(2)).ok())
        .ok_or_else(|| format!("voice not running at {url} (deploy/laptrace-voice)"))?;
    s.set_read_timeout(Some(Duration::from_secs(15))).ok();
    let ctype: String = ctype.chars().filter(|c| !c.is_control()).take(100).collect();
    let head = format!(
        "POST /transcribe HTTP/1.1\r\nHost: {host}:{port}\r\nContent-Type: {ctype}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    s.write_all(head.as_bytes()).and_then(|_| s.write_all(body)).map_err(|e| e.to_string())?;
    let mut raw = Vec::new();
    s.read_to_end(&mut raw).map_err(|e| e.to_string())?;
    crate::debrief::parse_response(&raw).ok_or_else(|| "unreadable HTTP response".into())
}

// ---------------------------------------------------------------- tests

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn intents_from_questions() {
        for (q, want) in [
            ("What's the gap to the car ahead?", Intent::GapAhead),
            ("Gap?", Intent::GapAhead),
            ("How far is the guy in front", Intent::GapAhead),
            ("Who's behind me and how close?", Intent::GapBehind),
            ("What's the gap behind", Intent::GapBehind),
            ("How much fuel have I got?", Intent::Fuel),
            ("How many laps of fuel?", Intent::Fuel),
            ("How am I doing on fuel", Intent::Fuel),
            ("What was my last lap?", Intent::LastLap),
            ("Lap time?", Intent::LastLap),
            ("What's my best lap", Intent::BestLap),
            ("What's my PB", Intent::BestLap),
            ("What position am I?", Intent::Position),
            ("Where am I running?", Intent::Position),
            ("How many laps are left?", Intent::Remaining),
            ("How long to go", Intent::Remaining),
            ("Time remaining?", Intent::Remaining),
            ("How am I doing?", Intent::HowAmIDoing),
            ("How's it going", Intent::HowAmIDoing),
            ("", Intent::Unknown),
            ("Thank you.", Intent::Unknown),
            ("Pineapple pizza", Intent::Unknown),
        ] {
            assert_eq!(intent(q), want, "{q:?}");
        }
    }

    fn race() -> Facts {
        Facts {
            connected: true,
            cars: 8,
            session_best_ms: 99_412,
            inp: Input {
                live: true,
                race: true,
                position: 3,
                ahead: Some(Rival { name: "Max Power".into(), gap_s: 1.43 }),
                behind: Some(Rival { name: "Ann Lee".into(), gap_s: 0.62 }),
                last_ms: 99_712,
                pb_ms: Some(99_412),
                delta_ms: Some(-310),
                fuel: 20.0,
                total_laps: 10,
                completed_laps: 4,
                ..Default::default()
            },
            ..Default::default()
        }
    }

    #[test]
    fn answers() {
        let f = race();
        assert_eq!(answer(Intent::GapAhead, &f), ("Power ahead +1.4".into(), "Gap to Power ahead, one point four.".into()));
        assert_eq!(answer(Intent::GapBehind, &f).1, "Lee behind, zero point six.");
        assert_eq!(answer(Intent::Position, &f), ("P3 of 8".into(), "P three.".into()));
        assert_eq!(answer(Intent::Remaining, &f), ("6 laps to go".into(), "Six laps to go.".into()));
        assert_eq!(answer(Intent::LastLap, &f).1, "One thirty-nine point seven. Three tenths off your best.");
        assert_eq!(answer(Intent::BestLap, &f).0, "Best lap 1:39.412");
        assert_eq!(answer(Intent::HowAmIDoing, &f), ("-0.310 to your best".into(), "Three tenths up on your best.".into()));
        assert_eq!(answer(Intent::Unknown, &f).0, "Say again?");
    }

    #[test]
    fn fuel_answers() {
        let mut f = race();
        // No measurement: the litres only.
        assert_eq!(answer(Intent::Fuel, &f).1, "Twenty litres in the tank. No fuel use measured yet.");
        // 2.5 L a lap, 6 to go: 8 laps of fuel is enough.
        f.fuel_per_lap = Some(2.5);
        assert_eq!(answer(Intent::Fuel, &f), ("Fuel for 8.0 laps (20.0 L), enough to the end".into(), "Fuel for eight laps. Enough to the end.".into()));
        // The game's figure when the engineer has none; 4 L a lap: 5 laps, one short.
        f.fuel_per_lap = None;
        f.inp.fuel_per_lap = 4.0;
        assert_eq!(answer(Intent::Fuel, &f).1, "Fuel for five laps. Short by one lap.");
    }

    #[test]
    fn edge_cases() {
        let mut f = race();
        f.inp.behind = Some(Rival { name: "Ann Lee".into(), gap_s: 0.0 });
        assert_eq!(answer(Intent::GapBehind, &f).1, "Lee right with you.");
        f.inp.ahead = None;
        f.inp.position = 1;
        assert_eq!(answer(Intent::GapAhead, &f).0, "You're leading.");
        f.inp.behind = None;
        f.inp.position = 8;
        assert_eq!(answer(Intent::GapBehind, &f).0, "Nobody behind.");
        f.inp.race = false;
        assert_eq!(answer(Intent::GapAhead, &f).0, "No gaps outside a race");
        f.inp.total_laps = 0;
        f.inp.time_left_ms = Some(12.5 * 60_000.0);
        assert_eq!(answer(Intent::Remaining, &f).1, "Twelve minutes left.");
        f.inp.time_left_ms = Some(40_000.0);
        assert_eq!(answer(Intent::Remaining, &f).1, "Forty seconds left.");
        f.session_best_ms = 0;
        assert_eq!(answer(Intent::BestLap, &f).1, "No lap yet today. Your PB is one thirty-nine point four.");
        f.connected = false;
        assert_eq!(answer(Intent::Fuel, &f).0, "No data from the car");
        assert_eq!(answer(Intent::Unknown, &f).0, "Say again?");
    }
}
