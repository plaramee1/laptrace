//! The race engineer (#33): short spoken messages from live data.
//!
//! Rules turn a stream of `Input` snapshots (built from the live state ~10×/s)
//! into messages with a priority and an expiry. A queue picks what to say:
//! never two messages closer than `min_gap_s`, and nothing but urgent calls
//! while the driver is cornering ("quiet in corners": only on a straight, i.e.
//! low steering, high throttle, no brake). The chattiness setting decides which
//! rules speak at all.
//!
//! Messages go out on /ws/engineer with a caption and an audio URL; the audio
//! comes from the laptrace-voice sidecar (Kokoro-82M, deploy/laptrace-voice),
//! at `LAPTRACE_VOICE` (default http://127.0.0.1:8422).

use serde::{Deserialize, Serialize};
use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::Duration;

// ---------------------------------------------------------------- settings

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Chattiness {
    Minimal,
    #[default]
    Normal,
    Chatty,
}

/// Who the engineer is: a race engineer, a practice coach (#49), or whichever
/// fits the session (coach outside races).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    #[default]
    Auto,
    Race,
    Coach,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub enabled: bool,
    pub chattiness: Chattiness,
    pub mode: Mode,
    pub voice: String,
    pub speed: f32,
    /// Never two messages closer than this (urgent calls: URGENT_GAP_MS).
    pub min_gap_s: f32,
    /// Tyre core temperature window (°C) and hot pressure window (psi; 0 = off).
    pub tyre_temp_lo: f32,
    pub tyre_temp_hi: f32,
    pub psi_lo: f32,
    pub psi_hi: f32,
    /// Stint planner (#55): laps of fuel added on top of what the race needs.
    pub fuel_margin_laps: f32,
    /// Spotter calls in races (#85, crate::spotter).
    pub spotter: bool,
    /// Coach mode: say when a corner was braked too early (crate::brakepoints).
    pub brake_points: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            enabled: false,
            chattiness: Chattiness::Normal,
            mode: Mode::Auto,
            voice: "am_michael".into(),
            speed: 1.0,
            min_gap_s: 8.0,
            tyre_temp_lo: 65.0,
            tyre_temp_hi: 105.0,
            psi_lo: 0.0,
            psi_hi: 0.0,
            fuel_margin_laps: 1.0,
            spotter: true,
            brake_points: true,
        }
    }
}

pub const VOICES: [&str; 6] = ["am_michael", "bm_george", "am_adam", "bm_lewis", "af_heart", "bf_emma"];

impl Settings {
    fn sane(mut self) -> Self {
        if !VOICES.contains(&self.voice.as_str()) {
            self.voice = Settings::default().voice;
        }
        self.speed = self.speed.clamp(0.7, 1.5);
        self.min_gap_s = self.min_gap_s.clamp(2.0, 60.0);
        self.fuel_margin_laps = if self.fuel_margin_laps.is_finite() { self.fuel_margin_laps.clamp(0.0, 5.0) } else { 1.0 };
        self
    }
}

// ---------------------------------------------------------------- messages

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Priority {
    Low,
    Normal,
    High,
    /// Spoken mid-corner too, and after URGENT_GAP_MS instead of min_gap_s.
    Urgent,
}

#[derive(Clone, Debug, Serialize)]
pub struct Message {
    pub id: u64,
    pub kind: &'static str,
    pub priority: Priority,
    /// Caption (may use digits and lap-time notation).
    pub text: String,
    /// What the voice says (numbers in words).
    pub speech: String,
}

const URGENT_GAP_MS: u64 = 3_000;
/// How long the car must be on a straight before a non-urgent message.
const STRAIGHT_MS: u64 = 600;
/// Brakes below this (°C) are cold (same scale as the pit wall's brake tiles).
pub const BRAKES_COLD_C: f32 = 150.0;
/// A yellow at least this long (ms) cools the car enough to check it again after.
const YELLOW_MIN_MS: u64 = 30_000;

use crate::practice::{CornerLoss, LapFacts, Practice, Say};

/// One live reading, everything the rules look at.
#[derive(Clone, Debug, Default)]
pub struct Input {
    pub now_ms: u64,
    /// Connected and the session is running (not paused or replay).
    pub live: bool,
    pub in_pit: bool,
    pub speed_kmh: f32,
    pub gas: f32,
    pub brake: f32,
    /// Normalized −1..1.
    pub steer: f32,
    pub completed_laps: i32,
    /// Lap position 0..1.
    pub norm_pos: f32,
    pub last_ms: i32,
    /// Personal best for this car and track (the live delta's reference).
    pub pb_ms: Option<i32>,
    /// 0-based sector the car is in, and the time of the sector just completed.
    pub sector_index: i32,
    pub last_sector_ms: i32,
    pub delta_ms: Option<i32>,
    pub fuel: f32,
    /// The game's (CSP's) fuel use per lap; the engineer prefers its own measurement.
    pub fuel_per_lap: f32,
    /// Tank capacity (statics.max_fuel; 0 = unknown).
    pub tank_l: f32,
    pub race: bool,
    /// Qualifying or hotlap (the chatty engineer's push-lap lines, crate::banter).
    pub quali: bool,
    /// Timed sessions: time left (ms); None when the session counts laps.
    pub time_left_ms: Option<f32>,
    /// Laps in the session (0 = timed).
    pub total_laps: i32,
    pub position: i32,
    pub ahead: Option<Rival>,
    pub behind: Option<Rival>,
    pub tyre_core_c: [f32; 4],
    pub tyre_psi: [f32; 4],
    pub brake_temp_c: [f32; 4],
    pub damage: [f32; 5],
    /// A yellow flag is out for the player.
    pub yellow: bool,
    /// Theoretical best for this car and track (best mini-sectors of every valid lap).
    pub ideal_ms: Option<i32>,
    /// Fastest split per sector across every car (0 = none yet); None without the cars feed.
    pub overall_best_splits: Option<[i32; 3]>,
    /// The car's hot tyre pressure window (#51); None = the default.
    pub psi_target: Option<crate::pressure::Window>,
    /// You and the car ahead in a race, from the cars feed (#54; None on EVO).
    pub pace: Option<crate::rival::Pace>,
    /// The last finished lap's lock-ups and wheelspin (#52).
    pub wheels: Option<std::sync::Arc<crate::lockups::LapWheels>>,
    /// The last finished lap's understeer / oversteer (#68).
    pub handling: Option<std::sync::Arc<crate::handling::LapHandling>>,
    /// World position (AC's x and z), for the corner coach's line (#160).
    pub x: f32,
    pub z: f32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Rival {
    pub name: String,
    pub gap_s: f32,
}

// ---------------------------------------------------------------- spoken numbers

const ONES: [&str; 20] = [
    "zero", "one", "two", "three", "four", "five", "six", "seven", "eight", "nine", "ten", "eleven", "twelve", "thirteen", "fourteen",
    "fifteen", "sixteen", "seventeen", "eighteen", "nineteen",
];
const TENS: [&str; 10] = ["", "", "twenty", "thirty", "forty", "fifty", "sixty", "seventy", "eighty", "ninety"];

/// 0..=999 in words.
pub fn words(n: u32) -> String {
    match n {
        0..=19 => ONES[n as usize].to_string(),
        20..=99 if n % 10 == 0 => TENS[(n / 10) as usize].to_string(),
        20..=99 => format!("{}-{}", TENS[(n / 10) as usize], ONES[(n % 10) as usize]),
        _ if n % 100 == 0 => format!("{} hundred", ONES[(n / 100).min(19) as usize]),
        _ => format!("{} hundred {}", ONES[(n / 100).min(19) as usize], words(n % 100)),
    }
}

/// "1:39.412" for captions.
pub fn fmt_lap(ms: i32) -> String {
    let ms = ms.max(0);
    format!("{}:{:02}.{:03}", ms / 60_000, (ms / 1000) % 60, ms % 1000)
}

/// A lap time the way an engineer says it: 99 412 ms → "one thirty-nine point four".
pub fn say_lap(ms: i32) -> String {
    let tenths = (ms.max(0) + 50) / 100;
    let (m, s, t) = (tenths / 600, (tenths / 10) % 60, tenths % 10);
    let secs = if m > 0 && s < 10 { format!("oh {}", words(s as u32)) } else { words(s as u32) };
    let head = if m > 0 { format!("{} {}", words(m as u32), secs) } else { secs };
    format!("{head} point {}", words(t as u32))
}

/// A time difference: "a tenth", "three tenths", "one point two seconds".
pub fn say_diff(ms: i32) -> String {
    let tenths = (ms.unsigned_abs() + 50) / 100;
    match tenths {
        0 => "a few hundredths".into(),
        1 => "a tenth".into(),
        2..=9 => format!("{} tenths", words(tenths)),
        _ => format!("{} point {} seconds", words(tenths / 10), words(tenths % 10)),
    }
}

/// A gap in seconds: 1.43 → "one point four".
pub fn say_gap(s: f32) -> String {
    let tenths = (s.abs() * 10.0).round() as u32;
    format!("{} point {}", words(tenths / 10), words(tenths % 10))
}

fn say_sector(k: usize) -> &'static str {
    ["one", "two", "three"].get(k).copied().unwrap_or("three")
}

const WHEEL: [&str; 4] = ["Front left", "Front right", "Rear left", "Rear right"];
const ZONE: [&str; 5] = ["the front", "the rear", "the left side", "the right side", "the car"];

/// First word of a driver name, enough to say on the radio.
fn short_name(name: &str) -> String {
    let n = name.trim();
    n.split_whitespace().last().unwrap_or(n).to_string()
}

// ---------------------------------------------------------------- corners

/// Corners found from the live speed trace (same shape as coach.ts: an apex is a
/// speed minimum at least 12 km/h under the peak before it). A corner's zone runs
/// from the speed peak before it to the peak before the next one, and its loss
/// is the change of the live delta across that zone.
#[derive(Default, Debug)]
struct Corners {
    n: u32,
    peak_speed: f32,
    peak_delta: Option<i32>,
    zone_start_delta: Option<i32>,
    in_corner: bool,
    min_speed: f32,
    /// Delta and lap position at the slowest point of the corner in progress:
    /// splits entry from exit, and matches the corner across laps.
    apex_delta: Option<i32>,
    apex_pos: f32,
    last_delta: Option<i32>,
    /// Corners of the lap in progress.
    losses: Vec<CornerLoss>,
}

impl Corners {
    fn feed(&mut self, speed: f32, delta: Option<i32>, pos: f32) {
        let Some(d) = delta else { return };
        if self.last_delta.is_some_and(|p| (d - p).abs() > 1_000) {
            *self = Corners::default(); // a jump (reset to pits, new reference)
        }
        self.last_delta = Some(d);
        if !self.in_corner {
            if speed >= self.peak_speed {
                self.peak_speed = speed;
                self.peak_delta = Some(d);
            } else if speed < self.peak_speed - 12.0 {
                // A new corner starts at the peak just passed: close the previous one.
                self.close(self.peak_delta);
                self.zone_start_delta = self.peak_delta;
                self.n += 1;
                self.in_corner = true;
                self.min_speed = speed;
                self.apex_delta = Some(d);
                self.apex_pos = pos;
            }
        } else {
            if speed < self.min_speed {
                self.min_speed = speed;
                self.apex_delta = Some(d);
                self.apex_pos = pos;
            }
            if speed > self.min_speed + 8.0 {
                self.in_corner = false;
                self.peak_speed = speed;
                self.peak_delta = Some(d);
            }
        }
    }

    fn close(&mut self, end: Option<i32>) {
        if let (Some(a), Some(b)) = (self.zone_start_delta, end) {
            if self.n > 0 {
                let apex = self.apex_delta.unwrap_or(b);
                self.losses.push(CornerLoss {
                    n: crate::corners::live_number(self.apex_pos).unwrap_or(self.n),
                    pos: self.apex_pos,
                    total: (b - a) as f32 / 1000.0,
                    entry: (apex - a) as f32 / 1000.0,
                    exit: (b - apex) as f32 / 1000.0,
                });
            }
        }
    }

    /// At the line: the lap's corners, and start counting again.
    fn finish_lap(&mut self) -> Vec<CornerLoss> {
        self.close(self.last_delta);
        let out = std::mem::take(&mut self.losses);
        *self = Corners { peak_speed: self.peak_speed, ..Corners::default() };
        out
    }
}

// ---------------------------------------------------------------- engine

struct Pending {
    msg: Message,
    expires: u64,
}

#[derive(Default)]
pub struct Engineer {
    settings: Settings,
    next_id: u64,
    queue: Vec<Pending>,
    last_spoken: Option<u64>,
    straight_since: Option<u64>,
    cooldown: HashMap<String, u64>,
    prev: Option<Input>,
    /// Set when completed_laps ticks; the lap is announced a moment later,
    /// once the game has updated the last-lap time: (when, PB before the lap).
    line_at: Option<(u64, Option<i32>)>,
    /// Fuel per lap and race pace, measured at the line (shared with the stint planner, #55).
    meter: crate::strategy::Meter,
    /// The race-start plan summary has been considered.
    plan_said: bool,
    gap_ahead_at_line: Option<(String, f32)>,
    own_best_sector: [i32; 3],
    position_said: Option<i32>,
    /// Laps to go last seen: the flag is called only straight after the final lap.
    laps_left_seen: Option<i32>,
    position_since: Option<(i32, u64)>,
    damage_base: [f32; 5],
    temp_out_since: [Option<u64>; 4],
    psi_out_since: [Option<u64>; 4],
    corners: Corners,
    fuel_warned_lap: Option<i32>,
    practice: Practice,
    /// Each corner's brake release, for the practice coach (#77).
    trail: crate::trailbrake::Tracker,
    /// Race start, out of the pits, or a long yellow just ended: check brakes
    /// and tyres once up to speed.
    warmup_armed: bool,
    race_pace: crate::rival::RacePace,
    yellow_since: Option<u64>,
    wheel_calls: crate::lockups::Calls,
    limit_calls: crate::limits::Calls,
    /// The last lap's corners, for the session goals (#70, crate::goals).
    goal_lap: Option<Vec<CornerLoss>>,
    balance_calls: crate::handling::Calls,
    /// Leaving the pits in coach mode: read the session plan (#103, crate::plan).
    out_lap: bool,
    /// Chatty only: encouragement and awareness lines (#161).
    banter: crate::banter::Banter,
}

impl Engineer {
    pub fn new(settings: Settings) -> Self {
        // Ids go into audio URLs the pit wall's browser caches and de-duplicates:
        // starting at 1 on every server restart replayed an older run's WAV under
        // a new caption. Start from the clock so ids never repeat across runs.
        let epoch_s = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        Engineer { settings: settings.sane(), next_id: epoch_s * 1_000_000, ..Default::default() }
    }

    pub fn settings(&self) -> &Settings {
        &self.settings
    }

    pub fn set_settings(&mut self, s: Settings) {
        self.settings = s.sane();
    }

    fn reset_session(&mut self) {
        let settings = self.settings.clone();
        let next_id = self.next_id;
        *self = Engineer { settings, next_id, ..Default::default() };
    }

    fn make(&mut self, kind: &'static str, priority: Priority, text: String, speech: String) -> Message {
        self.next_id += 1;
        Message { id: self.next_id, kind, priority, text, speech }
    }

    /// Queue a message unless its key is cooling down; a newer message of the
    /// same kind replaces an older one still waiting.
    fn push(&mut self, now: u64, key: &str, cooldown_s: u64, kind: &'static str, priority: Priority, text: String, speech: String, ttl_s: u64) {
        if self.cooldown.get(key).is_some_and(|&t| now < t) {
            return;
        }
        self.cooldown.insert(key.to_string(), now + cooldown_s * 1000);
        self.queue.retain(|p| p.msg.kind != kind);
        let msg = self.make(kind, priority, text, speech);
        self.queue.push(Pending { msg, expires: now + ttl_s * 1000 });
    }

    fn level(&self, min: Chattiness) -> bool {
        self.settings.chattiness >= min
    }

    /// A message for the test button, outside the rules and the queue.
    pub fn test_message(&mut self, text: Option<String>) -> Message {
        let text = text.filter(|t| !t.trim().is_empty()).unwrap_or_else(|| "Radio check. Engineer on the pit wall.".into());
        self.make("test", Priority::Urgent, text.clone(), text)
    }

    /// Feed one live reading; returns the message to say now, if any.
    pub fn tick(&mut self, inp: &Input) -> Option<Message> {
        if let Some(p) = &self.prev {
            let restarted = inp.completed_laps < p.completed_laps
                || matches!((p.time_left_ms, inp.time_left_ms), (Some(a), Some(b)) if b > a + 5_000.0);
            if restarted {
                self.reset_session();
            }
        }
        if !inp.live {
            self.straight_since = None;
            self.prev = Some(inp.clone());
            return None;
        }
        if self.prev.as_ref().is_some_and(|p| p.live) {
            self.rules(inp);
        } else {
            // First live reading: take the baselines without speaking.
            self.position_said = (inp.position > 0).then_some(inp.position);
            self.damage_base = inp.damage;
            self.meter.baseline(inp.fuel);
            self.laps_left_seen = (inp.total_laps > 0).then(|| inp.total_laps - inp.completed_laps);
            // On the grid: the first time up to speed after the green.
            self.warmup_armed = inp.race && inp.completed_laps == 0 && inp.speed_kmh < 80.0;
        }
        self.prev = Some(inp.clone());
        let quiet_ok = self.on_straight(inp);
        self.choose(inp, quiet_ok)
    }

    /// Quiet in corners: a straight is low steering, throttle on, off the brake.
    fn on_straight(&mut self, inp: &Input) -> bool {
        let straight = inp.steer.abs() < 0.06 && inp.gas > 0.7 && inp.brake < 0.05;
        let slow = inp.speed_kmh < 30.0 || inp.in_pit;
        if straight {
            let since = *self.straight_since.get_or_insert(inp.now_ms);
            inp.now_ms - since >= STRAIGHT_MS
        } else {
            self.straight_since = None;
            slow
        }
    }

    fn choose(&mut self, inp: &Input, quiet_ok: bool) -> Option<Message> {
        let now = inp.now_ms;
        self.queue.retain(|p| p.expires > now);
        let real = |m: &Message| m.kind != "banter"; // banter goes after every other message (#161)
        let best = self.queue.iter().enumerate().max_by(|(_, a), (_, b)| real(&a.msg).cmp(&real(&b.msg)).then(a.msg.priority.cmp(&b.msg.priority)).then(b.msg.id.cmp(&a.msg.id)))?.0;
        if self.queue[best].msg.kind == "banter" && !self.banter.clear(now) {
            return None; // never within 3 s of a critical call (#161)
        }
        let urgent = self.queue[best].msg.priority == Priority::Urgent;
        // The corner coach's call (#160) is timed for the approach: off the brake is
        // enough, and only an urgent call's gap, else its moment has passed.
        let timed = [crate::cornercoach::KIND, crate::rlcoach::KIND].contains(&self.queue[best].msg.kind) && inp.brake < 0.05;
        let gap = if urgent || timed { URGENT_GAP_MS } else { (self.settings.min_gap_s * 1000.0) as u64 };
        if self.last_spoken.is_some_and(|t| now < t + gap) {
            return None;
        }
        if !urgent && !quiet_ok && !timed {
            return None;
        }
        if !urgent && !timed && (self.practice.corner_coach.holding() || self.practice.rl_coach.holding() || self.practice.shadow_coach.holding()) {
            return None; // the radio is kept for the corner coach's call
        }
        self.last_spoken = Some(now);
        if self.queue[best].msg.priority >= Priority::High {
            self.banter.critical(now);
        }
        Some(self.queue.remove(best).msg)
    }

    fn rules(&mut self, inp: &Input) {
        let prev = self.prev.clone().unwrap_or_default();
        let now = inp.now_ms;
        self.corners.feed(inp.speed_kmh, inp.delta_ms, inp.norm_pos);
        self.trail.feed(now, inp.speed_kmh, inp.brake, inp.steer, inp.norm_pos);
        self.race_pace.feed(inp);

        if inp.completed_laps > prev.completed_laps {
            self.line_at = Some((now, prev.pb_ms.or(inp.pb_ms)));
        }
        if let Some((at, pb)) = self.line_at {
            if now >= at + 500 {
                self.line_at = None;
                self.at_the_line(inp, pb);
            }
        }
        if inp.sector_index != prev.sector_index && inp.sector_index == (prev.sector_index + 1) % 3 {
            self.sector_done(inp, prev.sector_index.clamp(0, 2) as usize);
        }
        let coaching = self.coaching(inp);
        if inp.in_pit && !prev.in_pit {
            self.warmup_armed = false;
            if let Some(d) = coaching.then(|| self.practice.pitted(inp.psi_target.unwrap_or_default())).flatten() {
                self.say(now, d);
            }
        } else if !inp.in_pit && prev.in_pit {
            self.warmup_armed = true;
            self.out_lap = coaching;
        }
        if !coaching && !self.plan_said && inp.race && inp.completed_laps == 0 && inp.speed_kmh > 60.0 && inp.norm_pos > 0.02 && inp.norm_pos < 0.5 {
            self.plan_summary(inp);
        }
        if inp.yellow {
            self.yellow_since.get_or_insert(now);
        } else if let Some(since) = self.yellow_since.take() {
            self.warmup_armed |= now >= since + YELLOW_MIN_MS;
        }
        self.warmup(inp);
        for s in self.wheel_calls.tick(inp.wheels.as_deref()) {
            self.say(now, s);
        }
        for s in self.limit_calls.tick(inp.wheels.as_deref(), coaching) {
            self.say(now, s);
        }
        let on = coaching && self.settings.brake_points && !inp.in_pit && !inp.yellow;
        if let Some(s) = self.practice.brake_points.feed(on, inp.norm_pos, inp.brake, inp.steer, inp.delta_ms) {
            self.say(now, s);
        }
        // The training section (#160): a call timed before its braking zone.
        let on = crate::cornercoach::active(coaching, inp);
        for o in self.practice.corner_coach.feed(on, &crate::cornercoach::Tick::of(inp, self.settings.speed)) {
            self.say_coach(now, o);
        }
        for o in self.practice.rl_coach.feed(on, &crate::cornercoach::Tick::of(inp, self.settings.speed)) {
            self.say_coach(now, o); // the RL ghost's tip for the next corner (#208)
        }
        let ghost = self.practice.rl_coach.current().map(|t| t.n);
        for o in self.practice.shadow_coach.feed(on, &crate::cornercoach::Tick::of(inp, self.settings.speed), ghost) {
            self.say_coach(now, o); // the RL shadow's tip (#246)
        }
        for s in self.balance_calls.tick(inp.handling.as_deref()) {
            self.say(now, s);
        }
        self.position(inp);
        self.damage(inp);
        self.tyres(inp);
        self.clock(inp, &prev);
        if self.level(Chattiness::Chatty) {
            let s = self.banter.tick(inp, &prev, self.settings.tyre_temp_lo);
            self.banter_say(now, s);
        }
    }

    /// A chatty line (#161, crate::banter): lowest priority, dropped when stale.
    fn banter_say(&mut self, now: u64, s: Option<Say>) {
        if let Some(s) = s {
            self.push(now, "banter", 0, "banter", Priority::Low, s.text, s.speech, crate::banter::TTL_S);
        }
    }

    /// Coach (practice/hotlap) or race engineer, from the mode setting.
    pub fn coaching(&self, inp: &Input) -> bool {
        match self.settings.mode {
            Mode::Auto => !inp.race,
            Mode::Race => false,
            Mode::Coach => true,
        }
    }

    fn say(&mut self, now: u64, s: Say) {
        if !self.level(s.level) {
            return;
        }
        let pri = if s.high { Priority::High } else { Priority::Normal };
        self.push(now, s.kind, 0, s.kind, pri, s.text, s.speech, 40);
    }

    /// The corner coach (#160): its call is High (ahead of queued lap times, below
    /// urgent calls) and dropped once it could no longer end before the braking zone.
    fn say_coach(&mut self, now: u64, o: crate::cornercoach::Out) {
        match o {
            crate::cornercoach::Out::Call { say, until_ms, .. } if self.level(say.level) => {
                self.queue.retain(|p| p.msg.kind != say.kind);
                let msg = self.make(say.kind, Priority::High, say.text, say.speech);
                self.queue.push(Pending { msg, expires: until_ms });
            }
            crate::cornercoach::Out::After(say) => self.say(now, say),
            _ => {}
        }
    }

    /// Once up to speed after the start, the pits or a long yellow: cold brakes or tyres.
    fn warmup(&mut self, inp: &Input) {
        if !self.warmup_armed || inp.speed_kmh < 80.0 || inp.yellow {
            return;
        }
        self.warmup_armed = false;
        // Games that publish no brake temperature report zeros.
        let brakes_known = inp.brake_temp_c.iter().any(|&t| t > 1.0);
        let brakes_cold = brakes_known && inp.brake_temp_c.iter().any(|&t| t < crate::engineer::BRAKES_COLD_C);
        let tyres_known = inp.tyre_core_c.iter().any(|&t| t > 1.0);
        let tyres_cold = tyres_known && inp.tyre_core_c.iter().any(|&t| t < self.settings.tyre_temp_lo);
        let (text, speech) = match (brakes_cold, tyres_cold) {
            (true, true) => ("Brakes and tyres cold", "Brakes and tyres are cold. Build the heat before you push."),
            (true, false) => ("Brakes cold", "Brakes are cold. Lean on them into the first corners."),
            (false, true) => ("Tyres cold", "Tyres are cold. Build the heat before you push."),
            (false, false) => return,
        };
        if self.level(Chattiness::Normal) {
            self.push(inp.now_ms, "warmup", 60, "warmup", Priority::Normal, text.into(), speech.into(), 30);
        }
    }

    fn at_the_line(&mut self, inp: &Input, pb_before: Option<i32>) {
        let now = inp.now_ms;
        let lap = inp.last_ms;
        let losses = self.corners.finish_lap();
        let braking = self.trail.finish_lap();
        if self.level(Chattiness::Chatty) {
            let s = self.banter.at_line(inp, pb_before);
            self.banter_say(now, s);
        }
        self.goal_lap = (!inp.in_pit).then(|| losses.clone());
        if self.coaching(inp) {
            if !inp.in_pit {
                let facts = LapFacts { lap_ms: lap, pb_before, ideal_ms: inp.ideal_ms, corners: losses, psi: inp.tyre_psi, braking };
                for s in self.practice.lap(&facts) {
                    self.say(now, s);
                }
            }
            self.fuel(inp);
            return;
        }
        // Lap time.
        if lap > 0 && !inp.in_pit {
            match pb_before {
                Some(pb) if lap < pb => {
                    let d = pb - lap;
                    self.push(now, "lap", 0, "lap", Priority::High,
                        format!("Personal best {} (−{:.3})", fmt_lap(lap), d as f32 / 1000.0),
                        format!("Personal best. {}. {} quicker.", capitalize(&say_lap(lap)), capitalize(&say_diff(d))), 25);
                }
                Some(pb) if self.level(Chattiness::Normal) => {
                    let d = lap - pb;
                    let rel = if d < 50 { "Right on your best.".to_string() } else { format!("{} off your best.", say_diff(d)) };
                    self.push(now, "lap", 0, "lap", Priority::Normal,
                        format!("{} (+{:.3})", fmt_lap(lap), d as f32 / 1000.0),
                        format!("{}. {}", capitalize(&say_lap(lap)), capitalize(&rel)), 25);
                }
                None if self.level(Chattiness::Normal) => {
                    self.push(now, "lap", 0, "lap", Priority::Normal, fmt_lap(lap), format!("{}.", capitalize(&say_lap(lap))), 25);
                }
                _ => {}
            }
        }
        // Where the lap went.
        let min_loss = if self.level(Chattiness::Chatty) { 0.1 } else { 0.2 };
        if self.level(Chattiness::Normal) {
            if let Some(&CornerLoss { n, total: loss, .. }) = losses.iter().filter(|c| c.total >= min_loss).max_by(|a, b| a.total.total_cmp(&b.total)) {
                let ms = (loss * 1000.0) as i32;
                self.push(now, "corner", 0, "corner", Priority::Low,
                    format!("Most time lost: corner {n}, +{loss:.2}"),
                    format!("Most time lost in turn {}. {}.", words(n), capitalize(&say_diff(ms))), 40);
            }
        }
        self.fuel(inp);
        self.laps_to_go(inp);
        self.gaps(inp);
        if let Some(s) = self.race_pace.at_line(inp, &losses) {
            self.say(now, s);
        }
    }

    fn fuel(&mut self, inp: &Input) {
        let now = inp.now_ms;
        self.meter.line(inp.fuel, inp.last_ms, !inp.in_pit);
        let per_lap = self.meter.per_lap(inp.fuel_per_lap);
        if !(per_lap > 0.0) || inp.in_pit {
            return;
        }
        if !self.plan_said && inp.race && !self.coaching(inp) && inp.completed_laps <= 2 {
            self.plan_summary(inp);
        }
        let laps_of_fuel = inp.fuel / per_lap;
        let n = laps_of_fuel.floor().max(0.0) as u32;
        // The stint planner: box one lap before the stop it plans.
        let plan = crate::strategy::facts(inp, &self.meter, self.settings.fuel_margin_laps).and_then(|f| crate::strategy::plan(&f));
        if let Some(p) = plan.filter(|p| !p.finishes) {
            let to_go = p.laps_to_go;
            if p.laps_to_box.is_some_and(|l| l <= 1) {
                let (text, speech) = crate::strategy::box_call(&p);
                self.push(now, "box", 0, "fuel", Priority::Urgent, text, speech, 30);
                return;
            }
            if self.fuel_warned_lap.map_or(true, |l| inp.completed_laps >= l + 5) {
                self.fuel_warned_lap = Some(inp.completed_laps);
                let short = (to_go - laps_of_fuel).ceil() as u32;
                self.push(now, "fuel-short", 0, "fuel", Priority::High,
                    format!("Fuel for {n} laps, {} to go: plan a stop", to_go as u32),
                    format!("Fuel is short by {} {}. Plan a stop.", words(short), if short == 1 { "lap" } else { "laps" }), 30);
                return;
            }
        }
        let say = self.level(Chattiness::Chatty) || (self.level(Chattiness::Normal) && (n <= 3 || inp.completed_laps % 5 == 0));
        if say {
            self.push(now, "fuel", 0, "fuel", Priority::Low, format!("Fuel for {laps_of_fuel:.1} laps"),
                format!("Fuel for {} {}.", words(n), if n == 1 { "lap" } else { "laps" }), 40);
        }
    }

    /// The plan once, at the start of a race, when it needs a stop.
    fn plan_summary(&mut self, inp: &Input) {
        let Some(p) = crate::strategy::facts(inp, &self.meter, self.settings.fuel_margin_laps).and_then(|f| crate::strategy::plan(&f)) else { return };
        self.plan_said = true;
        if let (false, Some((text, speech))) = (p.finishes, crate::strategy::summary(&p)) {
            self.fuel_warned_lap = Some(inp.completed_laps);
            self.push(inp.now_ms, "strategy", 0, "strategy", Priority::High, text, speech, 40);
        }
    }

    fn laps_to_go(&mut self, inp: &Input) {
        if inp.total_laps <= 0 {
            return;
        }
        let now = inp.now_ms;
        let left = inp.total_laps - inp.completed_laps;
        let before = self.laps_left_seen.replace(left);
        if left == 0 && before != Some(1) {
            // A count that jumps to zero (a lap counter carried over from another
            // session, a reconnect) is not the end of the race.
            return;
        }
        let (min, pri, text) = match left {
            5 => (Chattiness::Normal, Priority::Normal, "Five laps to go.".to_string()),
            2 => (Chattiness::Normal, Priority::Normal, "Two to go.".to_string()),
            1 => (Chattiness::Minimal, Priority::High, "Final lap.".to_string()),
            0 if inp.race && inp.position > 0 => (Chattiness::Minimal, Priority::High, format!("Chequered flag. P {}.", words(inp.position as u32))),
            0 => (Chattiness::Minimal, Priority::High, "Chequered flag.".to_string()),
            _ => return,
        };
        if self.level(min) {
            let caption = if left == 0 && inp.race && inp.position > 0 { format!("Chequered flag. P{}", inp.position) } else { text.clone() };
            self.push(now, &format!("togo{left}"), 600, "togo", pri, caption, text, 30);
        }
    }

    fn gaps(&mut self, inp: &Input) {
        if !inp.race || !self.level(Chattiness::Normal) {
            return;
        }
        let now = inp.now_ms;
        let chatty = self.level(Chattiness::Chatty);
        if let Some(a) = inp.ahead.as_ref().filter(|a| a.gap_s < 5.0) {
            let before = self.gap_ahead_at_line.as_ref().filter(|(n, _)| *n == a.name).map(|(_, g)| *g);
            let change = before.map(|b| b - a.gap_s); // + = closing
            let worth = chatty || change.is_some_and(|c| c.abs() >= 0.2) || inp.completed_laps % 2 == 0;
            if worth {
                let name = short_name(&a.name);
                let trend = match change {
                    Some(c) if c >= 0.05 => format!(", closing {}", say_diff((c * 1000.0) as i32)),
                    Some(c) if c <= -0.05 => format!(", losing {} a lap", say_diff((c * 1000.0) as i32)),
                    _ => String::new(),
                };
                let caption_trend = change.map(|c| format!(" ({}{:.1}/lap)", if c >= 0.0 { "−" } else { "+" }, c.abs())).unwrap_or_default();
                self.push(now, "gap", 0, "gap", Priority::Normal,
                    format!("{name} ahead +{:.1}{caption_trend}", a.gap_s),
                    format!("Gap to {name}, {}{trend}.", say_gap(a.gap_s)), 30);
            }
        }
        self.gap_ahead_at_line = inp.ahead.as_ref().map(|a| (a.name.clone(), a.gap_s));
        if let Some(b) = inp.behind.as_ref().filter(|b| b.gap_s >= 0.05 && b.gap_s < 1.0) {
            let name = short_name(&b.name);
            self.push(now, "behind", 60, "behind", Priority::Normal, format!("{name} behind −{:.1}", b.gap_s),
                format!("{name} right behind, {}.", say_gap(b.gap_s)), 20);
        }
    }

    fn sector_done(&mut self, inp: &Input, k: usize) {
        let now = inp.now_ms;
        let t = inp.last_sector_ms;
        if t <= 0 || inp.in_pit {
            return;
        }
        let own = self.own_best_sector[k];
        let own_best = own == 0 || t < own;
        if own_best {
            self.own_best_sector[k] = t;
        }
        let purple = inp.overall_best_splits.is_some_and(|o| o[k] > 0 && t <= o[k]);
        if purple && self.level(Chattiness::Normal) {
            self.push(now, "sector", 0, "sector", Priority::Normal, format!("Purple sector {} ({:.3})", k + 1, t as f32 / 1000.0),
                format!("Purple sector {}.", say_sector(k)), 15);
        } else if own_best && own > 0 && self.level(Chattiness::Chatty) {
            self.push(now, "sector", 0, "sector", Priority::Low, format!("Best sector {} ({:.3})", k + 1, t as f32 / 1000.0),
                format!("Best sector {} so far.", say_sector(k)), 15);
        }
    }

    /// Position changes, once the new position has held for 3 s.
    fn position(&mut self, inp: &Input) {
        if !inp.race || inp.position <= 0 {
            return;
        }
        let now = inp.now_ms;
        match self.position_since {
            Some((p, _)) if p == inp.position => {}
            _ => self.position_since = Some((inp.position, now)),
        }
        let (p, since) = self.position_since.unwrap();
        if now < since + 3_000 {
            return;
        }
        let Some(said) = self.position_said else {
            self.position_said = Some(p);
            return;
        };
        if p == said {
            return;
        }
        self.position_said = Some(p);
        let (text, speech) = if p < said {
            let n = (said - p) as u32;
            (format!("P{p} (+{n})"), format!("P {}. Up {}.", words(p as u32), if n == 1 { "one".into() } else { words(n) }))
        } else {
            let n = (p - said) as u32;
            (format!("P{p} (−{n})"), format!("{}. P {}.", if n == 1 { "Lost a place".to_string() } else { format!("Lost {} places", words(n)) }, words(p as u32)))
        };
        self.push(now, "position", 0, "position", Priority::High, text, speech, 20);
    }

    fn damage(&mut self, inp: &Input) {
        let now = inp.now_ms;
        let mut worst = (0usize, 0.0f32);
        for i in 0..5 {
            let d = inp.damage[i] - self.damage_base[i];
            if d > worst.1 {
                worst = (i, d);
            }
            if inp.damage[i] < self.damage_base[i] {
                self.damage_base[i] = inp.damage[i]; // repaired
            }
        }
        if worst.1 >= 1.0 {
            self.damage_base = inp.damage;
            self.push(now, "damage", 15, "damage", Priority::Urgent, format!("Damage: {}", ZONE[worst.0]),
                format!("Contact. Damage to {}.", ZONE[worst.0]), 20);
        }
    }

    fn tyres(&mut self, inp: &Input) {
        if !self.level(Chattiness::Normal) {
            return;
        }
        let now = inp.now_ms;
        let moving = inp.speed_kmh > 60.0 && !inp.in_pit;
        let s = self.settings.clone();
        for w in 0..4 {
            let c = inp.tyre_core_c[w];
            let hot = c > s.tyre_temp_hi;
            let cold = c > 0.0 && c < s.tyre_temp_lo && inp.completed_laps >= 1;
            if moving && (hot || cold) {
                let since = *self.temp_out_since[w].get_or_insert(now);
                if now >= since + 15_000 {
                    let word = if hot { "hot" } else { "cold" };
                    self.push(now, &format!("temp{w}"), 180, "tyres", Priority::Normal, format!("{} {word}: {c:.0}°C", WHEEL[w]),
                        format!("{} is {word}, {} degrees.", WHEEL[w], words(c.round().max(0.0) as u32)), 30);
                }
            } else {
                self.temp_out_since[w] = None;
            }
            if s.psi_hi > 0.0 {
                let p = inp.tyre_psi[w];
                let high = p > s.psi_hi;
                let low = p > 0.0 && p < s.psi_lo;
                if moving && (high || low) {
                    let since = *self.psi_out_since[w].get_or_insert(now);
                    if now >= since + 20_000 {
                        let word = if high { "high" } else { "low" };
                        let tenths = (p * 10.0).round() as u32;
                        self.push(now, &format!("psi{w}"), 300, "tyres", Priority::Normal, format!("{} pressure {word}: {p:.1} psi", WHEEL[w]),
                            format!("{} pressure {word}, {} point {}.", WHEEL[w], words(tenths / 10), words(tenths % 10)), 30);
                    }
                } else {
                    self.psi_out_since[w] = None;
                }
            }
        }
    }

    /// Time-left milestones in timed sessions.
    fn clock(&mut self, inp: &Input, prev: &Input) {
        let (Some(a), Some(b)) = (prev.time_left_ms, inp.time_left_ms) else { return };
        let now = inp.now_ms;
        for (mins, min_level) in [(10u32, Chattiness::Normal), (5, Chattiness::Minimal), (2, Chattiness::Normal), (1, Chattiness::Minimal)] {
            let t = mins as f32 * 60_000.0;
            if a > t && b <= t && self.level(min_level) {
                let speech = if mins == 1 { "One minute left.".to_string() } else { format!("{} minutes left.", capitalize(&words(mins))) };
                self.push(now, &format!("clock{mins}"), 120, "clock", Priority::High, format!("{mins} min left"), speech, 30);
            }
        }
    }
}

pub(crate) fn capitalize(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
}

// ---------------------------------------------------------------- live input

/// The rules' view of the live state.
pub(crate) fn input(l: &crate::Live, reference: &crate::Reference, now_ms: u64) -> Input {
    let snap = crate::snapshot(l, reference);
    let (Some(p), Some(g)) = (snap.physics.as_ref(), snap.graphics.as_ref()) else { return Input { now_ms, ..Default::default() } };
    let cars = snap.cars.as_ref();
    let me = cars.and_then(|c| c.cars.iter().position(|x| x.index as i32 == c.player));
    let race = cars.map_or(g.session == 2, |c| c.session_type == 3);
    let (mut ahead, mut behind) = (None, None);
    if let (Some(c), Some(i), true) = (cars, me, race) {
        let car = &c.cars[i];
        if i > 0 {
            ahead = car.gap_ahead_s.map(|gap_s| Rival { name: c.cars[i - 1].name.clone(), gap_s });
        }
        behind = c.cars.get(i + 1).and_then(|b| b.gap_ahead_s.map(|gap_s| Rival { name: b.name.clone(), gap_s }));
    }
    let position = match (cars, me) {
        (Some(c), Some(i)) if c.cars[i].race_position > 0 => c.cars[i].race_position,
        _ => g.position,
    };
    let time_left = cars.map_or(g.session_time_left_ms, |c| c.session_time_left_ms);
    Input {
        now_ms,
        live: snap.connected && g.status == 2,
        in_pit: g.is_in_pit != 0,
        speed_kmh: p.speed_kmh,
        gas: p.gas,
        brake: p.brake,
        steer: p.steer,
        completed_laps: g.completed_laps,
        norm_pos: g.norm_pos,
        last_ms: g.last_ms,
        pb_ms: snap.ref_lap_ms,
        sector_index: g.sector_index,
        last_sector_ms: g.last_sector_ms,
        delta_ms: snap.delta_ms,
        fuel: p.fuel,
        fuel_per_lap: snap.incar.as_ref().map_or(0.0, |i| i.fuel_per_lap),
        tank_l: snap.statics.as_ref().map_or(0.0, |s| s.max_fuel),
        race,
        quali: cars.map_or(matches!(g.session, 1 | 3), |c| matches!(c.session_type, 2 | 4)),
        time_left_ms: (g.number_of_laps <= 0 && time_left > 0.0).then_some(time_left),
        total_laps: g.number_of_laps.max(0),
        position,
        ahead,
        behind,
        tyre_core_c: p.tyre_core_c,
        tyre_psi: p.tyre_psi,
        brake_temp_c: p.brake_temp_c,
        damage: p.car_damage,
        yellow: g.yellow,
        ideal_ms: snap.ideal_ms,
        overall_best_splits: cars.map(|c| c.overall_best_splits),
        psi_target: None,
        pace: cars.and_then(crate::rival::pace),
        wheels: l.recorder.wheels.clone(),
        handling: l.recorder.handling.clone(),
        x: g.coords[0],
        z: g.coords[2],
    }
}

// ---------------------------------------------------------------- voice + transport

pub const DEFAULT_VOICE_URL: &str = "http://127.0.0.1:8422";

/// A message as the pit wall receives it.
#[derive(Clone, Debug, Serialize)]
pub struct Out {
    #[serde(flatten)]
    pub msg: Message,
    /// GET this for the WAV (None when the voice sidecar failed).
    pub audio: Option<String>,
    /// Time to audio in the server (sidecar call, 0 on a cache hit).
    pub synth_ms: u64,
    pub error: Option<String>,
}

pub struct Hub {
    engine: Mutex<Engineer>,
    tx: tokio::sync::broadcast::Sender<Out>,
    voice_url: String,
    /// Recent messages' audio by id, and every phrase said, by voice|speed|text.
    audio: Mutex<VecDeque<(u64, Arc<Vec<u8>>)>>,
    phrases: Mutex<HashMap<String, Arc<Vec<u8>>>>,
}

impl Hub {
    pub fn new(db: &std::path::Path) -> Self {
        let settings = rusqlite::Connection::open(db)
            .ok()
            .and_then(|c| crate::store::setting(&c, "engineer"))
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        Hub {
            engine: Mutex::new(Engineer::new(settings)),
            tx: tokio::sync::broadcast::channel(16).0,
            voice_url: std::env::var("LAPTRACE_VOICE").unwrap_or_else(|_| DEFAULT_VOICE_URL.into()),
            audio: Mutex::default(),
            phrases: Mutex::default(),
        }
    }

    /// Push-to-talk (#57, crate::talk): the sidecar's URL, the engineer's own fuel
    /// use per lap, and an answer said now through the same voice and radio.
    pub(crate) fn voice_url(&self) -> &str {
        &self.voice_url
    }
    pub(crate) fn fuel_per_lap(&self) -> Option<f32> {
        let e = self.engine.lock().unwrap();
        e.meter.measured().then(|| e.meter.per_lap(0.0))
    }
    pub(crate) fn answer(&self, text: String, speech: String) -> Out {
        let msg = self.engine.lock().unwrap().make("answer", Priority::Urgent, text, speech);
        self.speak(msg)
    }

    /// Push-to-talk status (#57, crate::ptt) for the pit wall: shown, never spoken.
    pub(crate) fn notice(&self, kind: &'static str, text: String) {
        let msg = Message { id: 0, kind, priority: Priority::Low, text, speech: String::new() };
        let _ = self.tx.send(Out { msg, audio: None, synth_ms: 0, error: None });
    }

    pub fn settings(&self) -> Settings {
        self.engine.lock().unwrap().settings().clone()
    }

    /// The spotter (#85, crate::spotter): its own urgent channel, outside the
    /// rules, the queue and the gaps; phrases are synthesised up front.
    pub(crate) fn spot_message(&self, text: &str) -> Message {
        crate::banter::spotter_called();
        self.engine.lock().unwrap().make("spotter", Priority::Urgent, text.to_string(), text.to_string())
    }
    pub(crate) fn say_now(&self, msg: Message) -> Out {
        self.speak(msg)
    }

    /// The debrief after a session (crate::spokendebrief); None when the engineer
    /// is off or no page is listening.
    pub(crate) fn say_debrief(&self, text: &str, speech: &str) -> Option<Out> {
        let msg = {
            let mut e = self.engine.lock().unwrap();
            if !e.settings().enabled || self.tx.receiver_count() == 0 {
                return None;
            }
            e.make("debrief", Priority::Normal, text.to_string(), speech.to_string())
        };
        Some(self.speak(msg))
    }
    #[cfg(test)]
    pub(crate) fn test_hub(settings: Settings, voice_url: String) -> (Self, tokio::sync::broadcast::Receiver<Out>) {
        let (tx, rx) = tokio::sync::broadcast::channel(16);
        (Hub { engine: Mutex::new(Engineer::new(settings)), tx, voice_url, audio: Mutex::default(), phrases: Mutex::default() }, rx)
    }

    /// A phrase's WAV in the current voice, from the cache or the sidecar.
    pub(crate) fn phrase(&self, speech: &str) -> Result<Arc<Vec<u8>>, String> {
        let s = self.engine.lock().unwrap().settings().clone();
        self.phrase_in(&s.voice, s.speed, speech)
    }

    /// The co-driver (#76, crate::codriver): its own voice, through the same radio.
    pub(crate) fn say_as(&self, kind: &'static str, text: String, speech: String, voice: &str, speed: f32) -> Out {
        let msg = self.engine.lock().unwrap().make(kind, Priority::Urgent, text, speech);
        self.speak_in(msg, Some((voice, speed)))
    }
    pub(crate) fn listening(&self) -> bool {
        self.tx.receiver_count() > 0
    }

    pub(crate) fn phrase_in(&self, voice: &str, speed: f32, speech: &str) -> Result<Arc<Vec<u8>>, String> {
        let s = Settings { voice: voice.to_string(), speed, ..Default::default() };
        let key = format!("{}|{:.2}|{}", s.voice, s.speed, speech);
        if let Some(w) = self.phrases.lock().unwrap().get(&key).cloned() {
            return Ok(w);
        }
        let body = serde_json::json!({ "text": speech, "voice": s.voice, "speed": s.speed }).to_string();
        let w = http(&self.voice_url, "POST", "/speak", body.as_bytes(), Duration::from_secs(10)).and_then(|(code, b)| {
            if code == 200 { Ok(Arc::new(b)) } else { Err(format!("voice: HTTP {code} {}", String::from_utf8_lossy(&b))) }
        })?;
        let mut ph = self.phrases.lock().unwrap();
        if ph.len() > 300 {
            ph.clear();
        }
        ph.insert(key, w.clone());
        Ok(w)
    }

    /// Synthesize (or reuse) the message's audio, then send it to every pit wall.
    fn speak(&self, msg: Message) -> Out {
        self.speak_in(msg, None)
    }

    fn speak_in(&self, msg: Message, voice: Option<(&str, f32)>) -> Out {
        let t0 = std::time::Instant::now();
        let wav = match voice {
            Some((v, sp)) => self.phrase_in(v, sp, &msg.speech),
            None => self.phrase(&msg.speech),
        };
        let synth_ms = t0.elapsed().as_millis() as u64;
        let out = match wav {
            Ok(w) => {
                let mut a = self.audio.lock().unwrap();
                a.push_back((msg.id, w));
                while a.len() > 32 {
                    a.pop_front();
                }
                Out { audio: Some(format!("/api/engineer/audio/{}", msg.id)), msg, synth_ms, error: None }
            }
            Err(e) => Out { msg, audio: None, synth_ms, error: Some(e) },
        };
        let _ = self.tx.send(out.clone());
        out
    }
}

/// One blocking plain-HTTP request (the sidecar is on this machine).
pub(crate) fn http(url: &str, method: &str, path: &str, body: &[u8], timeout: Duration) -> Result<(u16, Vec<u8>), String> {
    use std::io::{Read, Write};
    use std::net::{TcpStream, ToSocketAddrs};
    let (host, port) = crate::debrief::host_port(url).ok_or_else(|| format!("{url} is not an http://host:port URL"))?;
    let addrs: Vec<_> = (host.as_str(), port).to_socket_addrs().map_err(|e| format!("{host}: {e}"))?.collect();
    let mut s = addrs
        .iter()
        .find_map(|a| TcpStream::connect_timeout(a, Duration::from_secs(2)).ok())
        .ok_or_else(|| format!("voice not running at {url} (deploy/laptrace-voice)"))?;
    s.set_read_timeout(Some(timeout)).ok();
    let head = format!(
        "{method} {path} HTTP/1.1\r\nHost: {host}:{port}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    s.write_all(head.as_bytes()).and_then(|_| s.write_all(body)).map_err(|e| e.to_string())?;
    let mut raw = Vec::new();
    s.read_to_end(&mut raw).map_err(|e| e.to_string())?;
    crate::debrief::parse_response(&raw).ok_or_else(|| "unreadable HTTP response".into())
}

/// Runs the rules ~10×/s while the engineer is on.
pub fn spawn(app: crate::Shared) {
    tokio::spawn(async move {
        let start = std::time::Instant::now();
        let mut tick = tokio::time::interval(Duration::from_millis(100));
        loop {
            tick.tick().await;
            let hub = &app.engineer;
            if !hub.engine.lock().unwrap().settings().enabled {
                continue;
            }
            let mut inp = {
                let l = app.live.lock().unwrap();
                input(&l, &app.reference, start.elapsed().as_millis() as u64)
            };
            inp.psi_target = Some(crate::pressure::live_target(&app));
            let msg = {
                let mut e = hub.engine.lock().unwrap();
                let msg = e.tick(&inp);
                // Session goals (#70): score the lap's corners, then say how the goals went.
                if let Some(lap) = e.goal_lap.take() {
                    let lap = e.practice.coach_numbers(&lap);
                    crate::goals::on_corners(&app.db_path, &lap);
                    crate::plan::on_corners(app.clone(), lap, e.practice.focus());
                }
                if let Some(s) = crate::goals::take_call() {
                    e.say(inp.now_ms, s);
                }
                // Session plan (#103): read on the out lap in coach mode.
                if std::mem::take(&mut e.out_lap) {
                    crate::plan::out_lap(app.clone());
                }
                if let Some(s) = crate::plan::take_call() {
                    e.say(inp.now_ms, s);
                }
                // Live drill mode (#307): the target, then pass or miss after each lap.
                if let Some(s) = crate::drillmode::take_call() {
                    e.say(inp.now_ms, s);
                }
                // AC Rally (#76): tips after a stage, from the biggest consistent corner losses.
                if let Some(s) = crate::rallycoach::take_call() {
                    e.say(inp.now_ms, s);
                }
                // Achievements (#165): a new one is said (Chatty).
                if let Some(s) = crate::achievements::take_call() {
                    e.say(inp.now_ms, s);
                }
                // Session focus (#146): briefed once, at pit exit.
                if let Some(s) = crate::focus::briefing(&app, inp.live, inp.in_pit, hub.tx.receiver_count() > 0) {
                    e.say(inp.now_ms, s);
                }
                // New-track brief (#345): once per combo with no laps, at pit exit.
                if let Some(s) = crate::trackbrief::out_lap_call(&app, inp.live, inp.in_pit, hub.tx.receiver_count() > 0, e.settings().chattiness) {
                    e.say(inp.now_ms, s);
                }
                msg
            };
            // Nobody listening: the rules still run (baselines stay current), nothing is said.
            if let (Some(m), true) = (msg, hub.tx.receiver_count() > 0) {
                let app = app.clone();
                let _ = tokio::task::spawn_blocking(move || app.engineer.speak(m)).await;
            }
        }
    });
}

// ---------------------------------------------------------------- HTTP

use axum::extract::ws::{Message as WsMessage, WebSocket, WebSocketUpgrade};
use axum::extract::{Path as UrlPath, State};
use axum::http::{header, StatusCode};
use axum::response::IntoResponse;
use axum::routing::{get, post};
use axum::{Json, Router};

pub fn routes() -> Router<crate::Shared> {
    Router::new()
        .route("/ws/engineer", get(ws))
        .route("/api/engineer/settings", get(settings_get).put(settings_put))
        .route("/api/engineer/test", post(test))
        .route("/api/engineer/audio/{id}", get(audio))
        .route("/api/engineer/voice", get(voice_health))
}

async fn ws(ws: WebSocketUpgrade, State(app): State<crate::Shared>) -> impl IntoResponse {
    ws.on_upgrade(move |socket| push(socket, app))
}

async fn push(mut socket: WebSocket, app: crate::Shared) {
    let mut rx = app.engineer.tx.subscribe();
    loop {
        tokio::select! {
            m = rx.recv() => match m {
                Ok(out) => {
                    let json = serde_json::to_string(&out).unwrap_or_default();
                    if socket.send(WsMessage::Text(json.into())).await.is_err() {
                        return;
                    }
                }
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                Err(_) => return,
            },
            r = socket.recv() => if !matches!(r, Some(Ok(_))) { return },
        }
    }
}

async fn settings_get(State(app): State<crate::Shared>) -> Json<Settings> {
    Json(app.engineer.engine.lock().unwrap().settings().clone())
}

async fn settings_put(State(app): State<crate::Shared>, Json(s): Json<Settings>) -> Result<Json<Settings>, StatusCode> {
    let s = {
        let mut e = app.engineer.engine.lock().unwrap();
        e.set_settings(s);
        e.settings().clone()
    };
    let path = app.db_path.clone();
    let json = serde_json::to_string(&s).unwrap_or_default();
    tokio::task::spawn_blocking(move || {
        let conn = crate::store::open(&path).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        crate::store::set_setting(&conn, "engineer", &json).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)
    })
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)??;
    Ok(Json(s))
}

#[derive(Deserialize, Default)]
struct TestReq {
    text: Option<String>,
}

/// The pit wall's test button: says a sentence now, whatever the rules think.
async fn test(State(app): State<crate::Shared>, body: Option<Json<TestReq>>) -> Json<Out> {
    let text = body.and_then(|b| b.0.text).map(|t| t.chars().take(200).collect());
    let msg = app.engineer.engine.lock().unwrap().test_message(text);
    let a = app.clone();
    let out = tokio::task::spawn_blocking(move || a.engineer.speak(msg)).await.expect("speak");
    Json(out)
}

async fn audio(State(app): State<crate::Shared>, UrlPath(id): UrlPath<u64>) -> Result<impl IntoResponse, StatusCode> {
    let a = app.engineer.audio.lock().unwrap();
    let wav = a.iter().find(|(i, _)| *i == id).map(|(_, w)| w.clone()).ok_or(StatusCode::NOT_FOUND)?;
    Ok(([(header::CONTENT_TYPE, "audio/wav"), (header::CACHE_CONTROL, "no-store")], wav.to_vec()))
}

/// The sidecar's /health, so the pit wall can say whether the voice is up.
async fn voice_health(State(app): State<crate::Shared>) -> Json<serde_json::Value> {
    let url = app.engineer.voice_url.clone();
    let r = tokio::task::spawn_blocking(move || http(&url, "GET", "/health", b"", Duration::from_secs(3))).await;
    Json(match r {
        Ok(Ok((200, b))) => serde_json::from_slice(&b).unwrap_or(serde_json::json!({ "ok": false })),
        Ok(Ok((c, _))) => serde_json::json!({ "ok": false, "error": format!("HTTP {c}") }),
        Ok(Err(e)) => serde_json::json!({ "ok": false, "error": e }),
        Err(e) => serde_json::json!({ "ok": false, "error": e.to_string() }),
    })
}

// ---------------------------------------------------------------- tests

#[cfg(test)]
mod tests {
    use super::*;

    fn eng(level: Chattiness) -> Engineer {
        Engineer::new(Settings { enabled: true, chattiness: level, min_gap_s: 8.0, ..Default::default() })
    }

    /// On a straight at speed, mid-session.
    fn base() -> Input {
        Input {
            live: true,
            speed_kmh: 200.0,
            gas: 1.0,
            completed_laps: 2,
            last_ms: 100_000,
            pb_ms: Some(99_000),
            fuel: 30.0,
            race: true,
            total_laps: 20,
            position: 4,
            tyre_core_c: [85.0; 4],
            tyre_psi: [27.0; 4],
            ..Default::default()
        }
    }

    /// Feed `inp` from t0 to t1 every 100 ms (mutated by `f(t)`), collecting what is said.
    fn run(e: &mut Engineer, inp: &mut Input, t0: u64, t1: u64, mut f: impl FnMut(u64, &mut Input)) -> Vec<Message> {
        let mut said = Vec::new();
        let mut t = t0;
        while t <= t1 {
            inp.now_ms = t;
            f(t, inp);
            if let Some(m) = e.tick(inp) {
                said.push(m);
            }
            t += 100;
        }
        said
    }

    #[test]
    fn numbers_in_words() {
        assert_eq!(say_lap(99_412), "one thirty-nine point four");
        assert_eq!(say_lap(62_050), "one oh two point one");
        assert_eq!(say_lap(58_940), "fifty-eight point nine");
        assert_eq!(say_diff(210), "two tenths");
        assert_eq!(say_diff(-90), "a tenth");
        assert_eq!(say_diff(1_240), "one point two seconds");
        assert_eq!(say_gap(1.43), "one point four");
        assert_eq!(words(112), "one hundred twelve");
        assert_eq!(fmt_lap(99_412), "1:39.412");
    }

    #[test]
    fn lap_time_at_the_line_with_delta_to_best() {
        let mut e = eng(Chattiness::Normal);
        let mut i = base();
        let said = run(&mut e, &mut i, 0, 3_000, |t, i| {
            if t >= 1_000 {
                i.completed_laps = 3;
                i.last_ms = 99_212;
            }
        });
        let lap = said.iter().find(|m| m.kind == "lap").expect("lap message");
        assert_eq!(lap.speech, "One thirty-nine point two. Two tenths off your best.");
        assert_eq!(lap.text, "1:39.212 (+0.212)");
    }

    #[test]
    fn personal_best_is_said_even_when_minimal() {
        let mut e = eng(Chattiness::Minimal);
        let mut i = base();
        let said = run(&mut e, &mut i, 0, 3_000, |t, i| {
            if t >= 1_000 {
                i.completed_laps = 3;
                i.last_ms = 98_700;
                i.pb_ms = Some(98_700); // the reference reloads straight after the lap is stored
            }
        });
        assert_eq!(said.len(), 1, "{said:?}");
        assert!(said[0].speech.starts_with("Personal best. One thirty-eight point seven. Three tenths quicker."));
    }

    #[test]
    fn minimal_skips_ordinary_lap_times() {
        let mut e = eng(Chattiness::Minimal);
        let mut i = base();
        let said = run(&mut e, &mut i, 0, 3_000, |t, i| if t >= 1_000 { i.completed_laps = 3 });
        assert!(said.iter().all(|m| m.kind != "lap"), "{said:?}");
    }

    #[test]
    fn quiet_in_corners_waits_for_the_straight() {
        let mut e = eng(Chattiness::Normal);
        let mut i = base();
        // Cross the line, then corner (steering, braking) until t = 6 s.
        let said = run(&mut e, &mut i, 0, 10_000, |t, i| {
            if t >= 1_000 {
                i.completed_laps = 3;
            }
            let corner = (1_200..6_000).contains(&t);
            i.steer = if corner { 0.3 } else { 0.0 };
            i.gas = if corner { 0.2 } else { 1.0 };
        });
        assert_eq!(said.len(), 1);
        // Held until 600 ms into the straight.
        assert!(said[0].kind == "lap");
        assert!(e.last_spoken.unwrap() >= 6_600, "spoke at {:?}", e.last_spoken);
    }

    #[test]
    fn urgent_calls_interrupt_a_corner() {
        let mut e = eng(Chattiness::Normal);
        let mut i = base();
        let said = run(&mut e, &mut i, 0, 2_000, |t, i| {
            i.steer = 0.4;
            i.brake = 0.8;
            i.gas = 0.0;
            if t >= 1_000 {
                i.damage = [4.0, 0.0, 0.0, 0.0, 0.0];
            }
        });
        assert_eq!(said.len(), 1);
        assert_eq!(said[0].speech, "Contact. Damage to the front.");
    }

    #[test]
    fn never_two_messages_within_the_gap_and_highest_priority_first() {
        let mut e = eng(Chattiness::Chatty);
        let mut i = base();
        i.ahead = Some(Rival { name: "Manuel Saby".into(), gap_s: 1.4 });
        // One line crossing queues the lap time, a fuel warning and the gap at once.
        let mut said: Vec<(u64, Message)> = Vec::new();
        let mut t = 0;
        while t <= 30_000 {
            i.now_ms = t;
            if t >= 1_000 {
                i.completed_laps = 3;
                i.fuel = 27.0; // 3 L a lap: 9 laps of fuel, 17 to go
            }
            if let Some(m) = e.tick(&i) {
                said.push((t, m));
            }
            t += 100;
        }
        let kinds: Vec<_> = said.iter().map(|(_, m)| m.kind).collect();
        assert_eq!(kinds, ["fuel", "lap", "gap"]);
        assert!(said.windows(2).all(|w| w[1].0 - w[0].0 >= 8_000), "{:?}", said.iter().map(|x| x.0).collect::<Vec<_>>());
        assert_eq!(said[0].1.speech, "Fuel is short by eight laps. Plan a stop.");
    }

    #[test]
    fn fuel_box_call_when_fuel_will_not_reach_the_end() {
        let mut e = eng(Chattiness::Minimal);
        let mut i = base();
        i.total_laps = 10;
        i.fuel = 6.0;
        // Lap 3 → 4 uses 3 L: 1 lap of fuel left, 6 to go.
        let said = run(&mut e, &mut i, 0, 3_000, |t, i| {
            if t >= 1_000 {
                i.completed_laps = 3;
                i.fuel = 3.0;
            }
        });
        let fuel: Vec<_> = said.iter().filter(|m| m.kind == "fuel").collect();
        assert_eq!(fuel.len(), 1, "{said:?}");
        assert_eq!(fuel[0].priority, Priority::Urgent);
        // 6 laps + 1 margin at 3 L a lap (no tank size: no cap).
        assert_eq!(fuel[0].speech, "Box this lap. Add twenty-one litres.");
    }

    #[test]
    fn fuel_for_n_laps_uses_measured_consumption() {
        let mut e = eng(Chattiness::Chatty);
        let mut i = base();
        i.total_laps = 0; // practice: no box call
        i.race = false;
        let said = run(&mut e, &mut i, 0, 12_000, |t, i| {
            if t >= 1_000 {
                i.completed_laps = 3;
                i.fuel = 27.5; // 2.5 L a lap → 11 laps
            }
        });
        let f = said.iter().find(|m| m.kind == "fuel").expect("fuel");
        assert_eq!(f.speech, "Fuel for eleven laps.");
    }

    #[test]
    fn purple_sector() {
        let mut e = eng(Chattiness::Normal);
        let mut i = base();
        i.overall_best_splits = Some([30_000, 35_000, 34_000]);
        let said = run(&mut e, &mut i, 0, 2_000, |t, i| {
            if t >= 1_000 {
                i.sector_index = 1;
                i.last_sector_ms = 29_950;
            }
        });
        assert_eq!(said.len(), 1);
        assert_eq!(said[0].speech, "Purple sector one.");
    }

    #[test]
    fn position_change_after_it_holds() {
        let mut e = eng(Chattiness::Minimal);
        let mut i = base();
        let said = run(&mut e, &mut i, 0, 8_000, |t, i| {
            // A brief swap (1 s) is not announced; a pass that sticks is.
            i.position = match t {
                1_000..=2_000 => 3,
                3_000.. => 3,
                _ => 4,
            };
        });
        assert_eq!(said.len(), 1, "{said:?}");
        assert_eq!(said[0].speech, "P three. Up one.");
        assert_eq!(said[0].text, "P3 (+1)");
        assert!(e.last_spoken.unwrap() >= 6_000);
    }

    #[test]
    fn lost_places() {
        let mut e = eng(Chattiness::Minimal);
        let mut i = base();
        let said = run(&mut e, &mut i, 0, 5_000, |t, i| if t >= 500 { i.position = 6 });
        assert_eq!(said[0].speech, "Lost two places. P six.");
    }

    #[test]
    fn gap_ahead_with_closing_rate() {
        let mut e = eng(Chattiness::Normal);
        let mut i = base();
        i.ahead = Some(Rival { name: "Manuel Saby".into(), gap_s: 1.7 });
        let said = run(&mut e, &mut i, 0, 40_000, |t, i| {
            if t >= 1_000 {
                i.completed_laps = 3;
            }
            if t >= 20_000 {
                i.completed_laps = 4;
                i.ahead = Some(Rival { name: "Manuel Saby".into(), gap_s: 1.4 });
            }
        });
        let gap: Vec<_> = said.iter().filter(|m| m.kind == "gap").collect();
        assert_eq!(gap.len(), 1, "{said:?}"); // lap 3: odd lap, no change known yet
        assert_eq!(gap[0].speech, "Gap to Saby, one point four, closing three tenths.");
    }

    #[test]
    fn tyre_hot_after_fifteen_seconds() {
        let mut e = eng(Chattiness::Normal);
        let mut i = base();
        let said = run(&mut e, &mut i, 0, 20_000, |t, i| if t >= 1_000 { i.tyre_core_c[1] = 112.0 });
        assert_eq!(said.len(), 1);
        assert_eq!(said[0].speech, "Front right is hot, one hundred twelve degrees.");
        assert!(e.last_spoken.unwrap() >= 16_000);
    }

    #[test]
    fn time_left_milestones() {
        let mut e = eng(Chattiness::Minimal);
        let mut i = base();
        i.total_laps = 0;
        i.time_left_ms = Some(5.0 * 60_000.0 + 500.0);
        let said = run(&mut e, &mut i, 0, 2_000, |_, i| i.time_left_ms = i.time_left_ms.map(|t| t - 100.0));
        assert_eq!(said.len(), 1);
        assert_eq!(said[0].speech, "Five minutes left.");
    }

    #[test]
    fn no_flag_when_the_count_jumps_to_the_end() {
        let mut e = eng(Chattiness::Minimal);
        let mut i = base();
        i.completed_laps = 2;
        i.total_laps = 10;
        let said = run(&mut e, &mut i, 0, 2_000, |t, i| if t >= 500 { i.completed_laps = 10 });
        assert!(!said.iter().any(|m| m.speech.starts_with("Chequered")), "{said:?}");
    }

    #[test]
    fn flag_after_the_final_lap() {
        let mut e = eng(Chattiness::Minimal);
        let mut i = base();
        i.completed_laps = 9;
        i.total_laps = 10;
        let said = run(&mut e, &mut i, 0, 2_000, |t, i| if t >= 500 { i.completed_laps = 10 });
        assert!(said.iter().any(|m| m.speech.starts_with("Chequered")), "{said:?}");
    }

    #[test]
    fn ids_do_not_restart_with_the_server() {
        let mut a = Engineer::new(Settings::default());
        let first = a.test_message(None).id;
        assert!(first > 1_000_000_000_000_000, "{first}");
        assert!(first < 1 << 53, "ids must stay exact in JavaScript");
    }

    #[test]
    fn coach_mode_outside_races() {
        let mut e = eng(Chattiness::Normal);
        let mut i = base();
        assert!(!e.coaching(&i), "auto: race engineer in a race");
        i.race = false;
        assert!(e.coaching(&i), "auto: coach in practice");
        i.ideal_ms = Some(98_500);
        i.completed_laps = 2;
        let said = run(&mut e, &mut i, 0, 3_000, |t, i| if t >= 500 { i.completed_laps = 3; i.last_ms = 99_300 });
        assert!(said.iter().any(|m| m.speech == "One thirty-nine point three. Eight tenths off your ideal."), "{said:?}");
        e.set_settings(Settings { mode: Mode::Race, ..e.settings().clone() });
        assert!(!e.coaching(&i));
    }

    #[test]
    fn warmup_call_after_leaving_the_pits() {
        let mut e = eng(Chattiness::Normal);
        let mut i = base();
        i.race = false;
        i.in_pit = true;
        i.speed_kmh = 50.0;
        i.brake_temp_c = [90.0; 4];
        let said = run(&mut e, &mut i, 0, 4_000, |t, i| {
            if t >= 500 { i.in_pit = false; }
            if t >= 1_500 { i.speed_kmh = 150.0; }
        });
        assert!(said.iter().any(|m| m.speech == "Brakes are cold. Lean on them into the first corners."), "{said:?}");
    }

    #[test]
    fn warmup_call_at_the_race_start() {
        let mut e = eng(Chattiness::Normal);
        let mut i = base();
        i.completed_laps = 0;
        i.speed_kmh = 0.0;
        i.brake_temp_c = [90.0; 4];
        i.tyre_core_c = [40.0; 4];
        let said = run(&mut e, &mut i, 0, 6_000, |t, i| if t >= 1_000 { i.speed_kmh = 150.0 });
        let calls: Vec<_> = said.iter().filter(|m| m.kind == "warmup").collect();
        assert_eq!(calls.len(), 1, "{said:?}");
        assert_eq!(calls[0].speech, "Brakes and tyres are cold. Build the heat before you push.");
    }

    #[test]
    fn no_start_call_when_joining_a_race_under_way() {
        let mut e = eng(Chattiness::Normal);
        let mut i = base();
        i.brake_temp_c = [90.0; 4];
        let said = run(&mut e, &mut i, 0, 4_000, |_, _| {});
        assert!(said.iter().all(|m| m.kind != "warmup"), "{said:?}");
    }

    #[test]
    fn warmup_call_on_the_out_lap_of_a_race() {
        let mut e = eng(Chattiness::Normal);
        let mut i = base();
        i.in_pit = true;
        i.speed_kmh = 50.0;
        i.brake_temp_c = [300.0; 4];
        i.tyre_core_c = [50.0; 4];
        let said = run(&mut e, &mut i, 0, 4_000, |t, i| {
            if t >= 500 { i.in_pit = false; }
            if t >= 1_500 { i.speed_kmh = 150.0; }
        });
        assert!(said.iter().any(|m| m.speech == "Tyres are cold. Build the heat before you push."), "{said:?}");
    }

    #[test]
    fn warmup_call_after_a_long_yellow_only() {
        let mut e = eng(Chattiness::Normal);
        let mut i = base();
        i.brake_temp_c = [120.0; 4];
        // A short local yellow: nothing.
        let said = run(&mut e, &mut i, 0, 15_000, |t, i| i.yellow = (1_000..6_000).contains(&t));
        assert!(said.iter().all(|m| m.kind != "warmup"), "{said:?}");
        // A long one: once, after it clears.
        let said = run(&mut e, &mut i, 15_100, 60_000, |t, i| i.yellow = (16_000..50_000).contains(&t));
        let calls: Vec<_> = said.iter().filter(|m| m.kind == "warmup").collect();
        assert_eq!(calls.len(), 1, "{said:?}");
        assert_eq!(calls[0].speech, "Brakes are cold. Lean on them into the first corners.");
    }

    #[test]
    fn warmup_skips_brakes_a_game_does_not_report() {
        let mut e = eng(Chattiness::Normal);
        let mut i = base();
        i.completed_laps = 0;
        i.speed_kmh = 0.0;
        i.brake_temp_c = [0.0; 4];
        let said = run(&mut e, &mut i, 0, 6_000, |t, i| if t >= 1_000 { i.speed_kmh = 150.0 });
        assert!(said.iter().all(|m| m.kind != "warmup"), "{said:?}");
        // Minimal chattiness never makes the call.
        let mut e = eng(Chattiness::Minimal);
        i.speed_kmh = 0.0;
        i.brake_temp_c = [90.0; 4];
        let said = run(&mut e, &mut i, 0, 6_000, |t, i| if t >= 1_000 { i.speed_kmh = 150.0 });
        assert!(said.iter().all(|m| m.kind != "warmup"), "{said:?}");
    }

    #[test]
    fn final_lap_call() {
        let mut e = eng(Chattiness::Minimal);
        let mut i = base();
        i.completed_laps = 8;
        i.total_laps = 10;
        let said = run(&mut e, &mut i, 0, 2_000, |t, i| if t >= 500 { i.completed_laps = 9 });
        assert!(said.iter().any(|m| m.speech == "Final lap."), "{said:?}");
    }

    #[test]
    fn corner_loss_summary_at_the_line() {
        let mut e = eng(Chattiness::Normal);
        let mut i = base();
        i.delta_ms = Some(0);
        // Two corners: the first costs 50 ms, the second 300 ms.
        let speed = |t: u64| -> f32 {
            match t % 10_000 {
                0..=2_999 => 200.0 - (t % 10_000) as f32 * 0.03, // 200 → 110
                3_000..=4_999 => 110.0 + ((t % 10_000) - 3_000) as f32 * 0.05, // → 210
                5_000..=6_999 => 210.0 - ((t % 10_000) - 5_000) as f32 * 0.05, // → 110
                _ => 110.0 + ((t % 10_000) - 7_000) as f32 * 0.03,
            }
        };
        let said = run(&mut e, &mut i, 0, 25_000, |t, i| {
            i.speed_kmh = speed(t);
            i.delta_ms = Some(match t {
                0..=4_999 => (t / 100) as i32, // +50 over corner 1
                5_000..=9_999 => 50 + ((t - 5_000) * 300 / 5_000) as i32,
                _ => 350,
            });
            if t >= 9_900 {
                i.completed_laps = 3;
            }
            // Keep it on the throttle and straight so the message can be said.
            i.steer = 0.0;
        });
        let c = said.iter().find(|m| m.kind == "corner").expect("corner summary");
        assert!(c.speech.starts_with("Most time lost in turn two."), "{}", c.speech);
    }

    #[test]
    fn nothing_when_not_live_and_baseline_on_first_reading() {
        let mut e = eng(Chattiness::Chatty);
        let mut i = base();
        i.live = false;
        i.damage = [9.0; 5];
        assert!(run(&mut e, &mut i, 0, 1_000, |_, _| {}).is_empty());
        i.live = true;
        // Existing damage at the first live reading is not "contact".
        assert!(run(&mut e, &mut i, 1_100, 3_000, |_, _| {}).is_empty());
    }

    #[test]
    fn settings_are_kept_sane() {
        let e = Engineer::new(Settings { voice: "nope".into(), speed: 5.0, min_gap_s: 0.0, ..Default::default() });
        assert_eq!(e.settings().voice, "am_michael");
        assert_eq!(e.settings().speed, 1.5);
        assert_eq!(e.settings().min_gap_s, 2.0);
        let s: Settings = serde_json::from_str(r#"{"enabled":true,"chattiness":"chatty"}"#).unwrap();
        assert!(s.enabled && s.chattiness == Chattiness::Chatty && s.voice == "am_michael");
    }
}
