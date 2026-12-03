//! The chatty engineer (#161): short encouragement and awareness lines, at
//! Chattiness::Chatty only — "Good pass on Nigel", "Watch your back, Alain is
//! closing", "Nice and tidy, three clean ones", "That's the lap!".
//!
//! Every line comes from data the engineer already reads: positions and gaps by
//! driver name (AC's shared memory has no race numbers, so the name stands in
//! for "number N"), sectors and the live delta, the PB, track-limits and lock-up
//! events (lockups.rs), damage, tyre temperatures, and the whole-second lap
//! milestones of mastery.rs.
//!
//! Rules, all here so engineer.rs only hooks in:
//! - several variants per line, never the same variant twice in a row;
//! - a cooldown per line, and at most one banter line every `GAP_MS`;
//! - never during or within `CRITICAL_CLEAR_MS` of a critical call (anything
//!   High or Urgent: spotter, flags, fuel and box calls, damage, position) —
//!   the engineer asks `clear()` before saying a banter line;
//! - spoken at the lowest priority, so every other message goes first.

use crate::engineer::{say_diff, words, Input};
use crate::lockups::Kind;
use crate::practice::Say;
use serde::Serialize;
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};

/// At most one banter line this often.
pub const GAP_MS: u64 = 30_000;
/// Nothing within this long of a critical call.
pub const CRITICAL_CLEAR_MS: u64 = 3_000;
/// A banter line waiting longer than this is stale and dropped (s).
pub const TTL_S: u64 = 30;
/// "Long stint" check-in every this long on track.
const STINT_MS: u64 = 30 * 60_000;
/// A position must hold this long (as the engineer's own position call).
const HOLD_MS: u64 = 3_000;

// ---------------------------------------------------------------- lines

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Line {
    // race
    Pass,
    LostPlace,
    Defended,
    Closing,
    DroppingBack,
    GoodStart,
    HeldStart,
    CleanRace,
    RacePb,
    LastLap,
    Win,
    Podium,
    Gained,
    Finished,
    // practice
    Pb,
    Milestone,
    NearPb,
    Tidy,
    Consistent,
    Messy,
    // qualifying / hotlap
    PushLap,
    UpOnBest,
    HotPb,
    Abort,
    // any
    Welcome,
    TyresIn,
    LongStint,
}

/// Which session the line belongs to (the Settings preview groups by it).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    Race,
    Practice,
    Qualifying,
    Any,
}

impl Line {
    pub const ALL: [Line; 27] = [
        Line::Pass, Line::LostPlace, Line::Defended, Line::Closing, Line::DroppingBack, Line::GoodStart, Line::HeldStart, Line::CleanRace,
        Line::RacePb, Line::LastLap, Line::Win, Line::Podium, Line::Gained, Line::Finished, Line::Pb, Line::Milestone, Line::NearPb,
        Line::Tidy, Line::Consistent, Line::Messy, Line::PushLap, Line::UpOnBest, Line::HotPb, Line::Abort, Line::Welcome, Line::TyresIn,
        Line::LongStint,
    ];

    /// Variants. `{name}` a driver, `{n}` a count, `{p}` a position, `{d}` a
    /// time difference, `{t}` a lap time; digits in the caption, words in the speech.
    pub fn phrases(self) -> &'static [&'static str] {
        match self {
            Line::Pass => &["Good pass on {name}!", "Nicely done, {name} dealt with.", "Lovely move on {name}.", "That's {name} done. Go get the next one."],
            Line::LostPlace => &["Shake it off. Plenty of race left.", "Head down, you'll get it back.", "Reset. Stay patient, the chance will come."],
            Line::Defended => &["Clean defence. {name} has dropped back.", "Good defending, {name} couldn't find a way.", "Well held. {name} is backing off."],
            Line::Closing => &["Watch your back, {name} is closing.", "{name} is coming, {d} a lap.", "Heads up, {name} is reeling you in."],
            Line::DroppingBack => &["{name} is dropping back.", "You're pulling away from {name}.", "Gap to {name} is growing. Keep it up."],
            Line::GoodStart => &["Great start, up {n}!", "Mega launch, {n} gained.", "Good start. Up {n} already."],
            Line::HeldStart => &["Clean start. Position held.", "Good, through the start clean.", "Safe start. Now settle in."],
            Line::CleanRace => &["Clean race so far. Keep it up.", "Tidy race, no damage. Keep doing that.", "Halfway and clean. Good job."],
            Line::RacePb => &["Personal best in the race. Mega.", "Fastest you've ever been here, in traffic too.", "That's a PB under pressure. Lovely."],
            Line::LastLap => &["Bring it home.", "Last one. Keep it clean.", "One more. Nice and tidy to the flag."],
            Line::Win => &["P1! Get in there!", "You win it! Brilliant drive.", "Race winner. Fantastic job."],
            Line::Podium => &["{p} at the flag. Podium!", "Podium, {p}. Great drive.", "That's a podium. Well done."],
            Line::Gained => &["{p} at the flag, up {n} from the start. Good race.", "Up {n} on the day. Well driven.", "{n} places gained. Good work."],
            Line::Finished => &["Race done. Good effort.", "Car home in one piece. Good job.", "That's the flag. Well driven."],
            Line::Pb => &["Lovely lap.", "Mega. That's the stuff.", "New best, nicely done.", "That's a cracking lap."],
            Line::Milestone => &["Under {t} for the first time!", "Below {t} now. Big step.", "You've broken {t}. Brilliant."],
            Line::NearPb => &["So close. {d} off your best.", "Nearly. Only {d} in it.", "It's in there, {d} to find."],
            Line::Tidy => &["Nice and tidy, {n} clean ones.", "{n} clean laps in a row. Good.", "Tidy driving, {n} laps clean."],
            Line::Consistent => &["Very consistent. Lap after lap.", "Metronomic. Good.", "Same lap again. That's how you build it."],
            Line::Messy => &["That was a messy one. Reset.", "Scrappy lap. Shake it off, go again.", "Bit untidy that one. Breathe, reset."],
            Line::PushLap => &["Go for it.", "Push lap. Everything you've got.", "Tyres are ready. Go."],
            Line::UpOnBest => &["Good first sector. Keep it going.", "Up on your best. Don't let go.", "Strong start to the lap. Keep building."],
            Line::HotPb => &["That's the lap!", "Get in! That's the one.", "Mega lap. That'll do it."],
            Line::Abort => &["That one's gone. Cool it down.", "Abort. Cool the tyres, go again.", "Not this one. Back off and reset."],
            Line::Welcome => &["Welcome back. Ease into it.", "Good to have you out. Build it up.", "Morning. Take a few laps to wake up."],
            Line::TyresIn => &["Tyres are in now.", "Temps are up. Tyres are ready.", "Tyres switched on. Off you go."],
            Line::LongStint => &["{n} minutes in this stint. Keep drinking.", "{n} minutes on track. How are you feeling?", "Long stint, {n} minutes. Stay sharp."],
        }
    }

    pub fn mode(self) -> Mode {
        match self {
            Line::Pass | Line::LostPlace | Line::Defended | Line::Closing | Line::DroppingBack | Line::GoodStart | Line::HeldStart
            | Line::CleanRace | Line::RacePb | Line::LastLap | Line::Win | Line::Podium | Line::Gained | Line::Finished => Mode::Race,
            Line::Pb | Line::Milestone | Line::NearPb | Line::Tidy | Line::Consistent | Line::Messy => Mode::Practice,
            Line::PushLap | Line::UpOnBest | Line::HotPb | Line::Abort => Mode::Qualifying,
            Line::Welcome | Line::TyresIn | Line::LongStint => Mode::Any,
        }
    }

    /// The same line again no sooner than this (ms).
    fn cooldown_ms(self) -> u64 {
        match self {
            Line::Welcome | Line::GoodStart | Line::HeldStart | Line::CleanRace => 3_600_000,
            Line::Win | Line::Podium | Line::Gained | Line::Finished | Line::LastLap => 600_000,
            Line::Consistent | Line::Tidy => 300_000,
            Line::Closing | Line::DroppingBack | Line::Defended | Line::NearPb | Line::Messy | Line::LostPlace => 120_000,
            Line::LongStint => STINT_MS,
            _ => 60_000,
        }
    }

    /// The flag lines are said even within GAP_MS of another banter line.
    fn finale(self) -> bool {
        matches!(self, Line::Win | Line::Podium | Line::Gained | Line::Finished)
    }

    fn kind(self) -> &'static str {
        "banter"
    }
}

/// What fills a line's placeholders.
#[derive(Clone, Debug, Default)]
pub struct Fill {
    pub name: String,
    pub n: u32,
    pub p: i32,
    pub d_ms: i32,
    pub t_s: i32,
}

impl Fill {
    fn name(name: &str) -> Self {
        Fill { name: short_name(name), ..Default::default() }
    }
}

/// Caption and speech of one variant.
pub fn render(phrase: &str, f: &Fill) -> (String, String) {
    let t_caption = format!("{}:{:02}", f.t_s / 60, f.t_s % 60);
    let t_speech = if f.t_s >= 60 {
        let s = f.t_s % 60;
        let secs = if s == 0 { "flat".to_string() } else if s < 10 { format!("oh {}", words(s as u32)) } else { words(s as u32) };
        format!("{} {secs}", words((f.t_s / 60) as u32))
    } else {
        words(f.t_s.max(0) as u32)
    };
    let caption = phrase
        .replace("{name}", &f.name)
        .replace("{n}", &f.n.to_string())
        .replace("{p}", &format!("P{}", f.p))
        .replace("{d}", &format!("{:.2} s", f.d_ms.abs() as f32 / 1000.0))
        .replace("{t}", &t_caption);
    let speech = phrase
        .replace("{name}", &f.name)
        .replace("{n}", &words(f.n))
        .replace("{p}", &format!("P {}", words(f.p.max(0) as u32)))
        .replace("{d}", &say_diff(f.d_ms))
        .replace("{t}", &t_speech);
    (caption, speech)
}

fn short_name(name: &str) -> String {
    let n = name.trim();
    n.split_whitespace().last().unwrap_or(n).to_string()
}

// ---------------------------------------------------------------- spotter

/// Wall-clock ms of the spotter's last call: it has its own channel and clock,
/// so it marks itself here and `clear()` reads it.
static SPOTTER_AT: AtomicU64 = AtomicU64::new(0);

fn wall_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

/// engineer.rs: the spotter is about to speak.
pub fn spotter_called() {
    SPOTTER_AT.store(wall_ms(), Ordering::Relaxed);
}

fn spotter_quiet() -> bool {
    wall_ms().saturating_sub(SPOTTER_AT.load(Ordering::Relaxed)) >= CRITICAL_CLEAR_MS
}

// ---------------------------------------------------------------- state

#[derive(Default)]
pub struct Banter {
    rng: u64,
    last_line_at: Option<u64>,
    last_critical: Option<u64>,
    next_ok: HashMap<Line, u64>,
    last_variant: HashMap<Line, usize>,
    // any
    welcomed: bool,
    stint_from: Option<u64>,
    stint_said: u32,
    tyres_cold: bool,
    tyres_said: bool,
    // race
    start_pos: Option<i32>,
    pos_said: Option<i32>,
    pos_hold: Option<(i32, u64)>,
    /// The car ahead while in the position last said: who a pass was on.
    ahead_before: Option<String>,
    behind_at_line: Option<(String, f32)>,
    /// Closest the car behind came since the last line (same car).
    behind_min: Option<(String, f32)>,
    laps_left_seen: Option<i32>,
    race_dirty: bool,
    damage_sum: Option<f32>,
    // laps
    recent: VecDeque<i32>,
    clean_streak: u32,
    wheels_seq: Option<u64>,
    out_lap: bool,
    abort_lap: Option<i32>,
    up_lap: Option<i32>,
}

impl Banter {
    fn rand(&mut self) -> u64 {
        // xorshift64*; any fixed seed will do.
        if self.rng == 0 {
            self.rng = 0x9E37_79B9_7F4A_7C15;
        }
        self.rng ^= self.rng >> 12;
        self.rng ^= self.rng << 25;
        self.rng ^= self.rng >> 27;
        self.rng.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    /// A critical call (High or Urgent) is being said now.
    pub fn critical(&mut self, now: u64) {
        self.last_critical = Some(now);
    }

    /// No critical call in the last `CRITICAL_CLEAR_MS`, from the engineer or the spotter.
    pub fn clear(&self, now: u64) -> bool {
        self.last_critical.map_or(true, |t| now >= t + CRITICAL_CLEAR_MS) && spotter_quiet()
    }

    /// The line, if its cooldown, the banter gap and the critical gap allow it.
    fn line(&mut self, now: u64, line: Line, fill: Fill) -> Option<Say> {
        if self.next_ok.get(&line).is_some_and(|&t| now < t) || !self.clear(now) {
            return None;
        }
        if !line.finale() && self.last_line_at.is_some_and(|t| now < t + GAP_MS) {
            return None;
        }
        let phrases = line.phrases();
        let last = self.last_variant.get(&line).copied();
        let mut i = (self.rand() % phrases.len() as u64) as usize;
        if phrases.len() > 1 && Some(i) == last {
            i = (i + 1 + (self.rand() % (phrases.len() as u64 - 1)) as usize) % phrases.len();
        }
        self.last_variant.insert(line, i);
        self.next_ok.insert(line, now + line.cooldown_ms());
        self.last_line_at = Some(now);
        let (text, speech) = render(phrases[i], &fill);
        Some(Say { kind: line.kind(), high: false, level: crate::engineer::Chattiness::Chatty, text, speech })
    }

    /// Every live reading (Chatty only). `tyre_lo`: the bottom of the tyre window.
    pub fn tick(&mut self, inp: &Input, prev: &Input, tyre_lo: f32) -> Option<Say> {
        let now = inp.now_ms;
        let mut out = None;
        let mut offer = |b: &mut Banter, line: Line, fill: Fill| {
            if out.is_none() {
                out = b.line(now, line, fill);
            }
        };

        // Stint and pits.
        if inp.in_pit {
            self.stint_from = None;
            self.stint_said = 0;
            self.tyres_said = false;
            self.tyres_cold = false;
            if !prev.in_pit {
                self.clean_streak = 0;
            }
        } else if prev.in_pit {
            self.out_lap = true;
        }
        if !inp.in_pit && inp.speed_kmh > 30.0 {
            self.stint_from.get_or_insert(now);
        }

        // Welcome, once a session, 10 s into the first run outside a race.
        if !self.welcomed && !inp.race && !inp.in_pit && inp.speed_kmh > 60.0 && self.stint_from.is_some_and(|t| now >= t + 10_000) {
            self.welcomed = true;
            self.out_lap = true;
            offer(self, Line::Welcome, Fill::default());
        }

        // Tyres coming in after a cold start.
        let known = inp.tyre_core_c.iter().all(|&t| t > 1.0);
        if known && !inp.in_pit {
            if inp.tyre_core_c.iter().any(|&t| t < tyre_lo) {
                self.tyres_cold = true;
            } else if self.tyres_cold && !self.tyres_said {
                self.tyres_said = true;
                offer(self, Line::TyresIn, Fill::default());
            }
        }

        // Long stint check-in.
        if let Some(from) = self.stint_from {
            let due = (now.saturating_sub(from) / STINT_MS) as u32;
            if due > self.stint_said {
                self.stint_said = due;
                offer(self, Line::LongStint, Fill { n: due * 30, ..Default::default() });
            }
        }

        // Damage spoils a clean race.
        let dmg: f32 = inp.damage.iter().sum();
        let base = *self.damage_sum.get_or_insert(dmg);
        if dmg > base + 0.5 {
            self.race_dirty = true;
        }
        if dmg < base {
            self.damage_sum = Some(dmg); // repaired
        }

        // The last finished lap's incidents (lockups.rs, limits.rs).
        if let Some(w) = inp.wheels.as_deref() {
            let first = self.wheels_seq.is_none();
            if self.wheels_seq.replace(w.seq) != Some(w.seq) && !first {
                let offs = w.events.iter().filter(|e| e.kind == Kind::Off).count();
                let locks = w.events.iter().filter(|e| e.kind == Kind::Lock).count();
                if offs > 0 {
                    self.race_dirty = true;
                }
                if offs == 0 && locks == 0 {
                    self.clean_streak += 1;
                    let n = self.clean_streak;
                    if !inp.race && n >= 3 && n % 3 == 0 {
                        offer(self, Line::Tidy, Fill { n, ..Default::default() });
                    }
                } else {
                    self.clean_streak = 0;
                    if !inp.race && (offs >= 2 || (offs >= 1 && locks >= 2) || locks >= 4) {
                        offer(self, Line::Messy, Fill::default());
                    }
                }
            }
        }

        // Qualifying / hotlap: the sector just done against the live delta.
        let quali = inp.quali && !inp.race;
        if quali && inp.sector_index != prev.sector_index && inp.sector_index == (prev.sector_index + 1) % 3 && !inp.in_pit && !self.out_lap {
            let k = prev.sector_index;
            match inp.delta_ms {
                Some(d) if d >= 1_000 && k < 2 && self.abort_lap != Some(inp.completed_laps) => {
                    self.abort_lap = Some(inp.completed_laps);
                    offer(self, Line::Abort, Fill::default());
                }
                Some(d) if d <= -100 && k == 0 && self.up_lap != Some(inp.completed_laps) => {
                    self.up_lap = Some(inp.completed_laps);
                    offer(self, Line::UpOnBest, Fill::default());
                }
                _ => {}
            }
        }

        // Race positions.
        if inp.race && inp.position > 0 {
            if self.start_pos.is_none() && inp.completed_laps == 0 {
                self.start_pos = Some(inp.position);
            }
            match self.pos_hold {
                Some((p, _)) if p == inp.position => {}
                _ => self.pos_hold = Some((inp.position, now)),
            }
            let (p, since) = self.pos_hold.unwrap();
            if self.pos_said.is_none() {
                self.pos_said = Some(p);
            }
            let said = self.pos_said.unwrap();
            if p == said {
                if let Some(a) = &inp.ahead {
                    self.ahead_before = Some(a.name.clone());
                }
            } else if now >= since + HOLD_MS {
                self.pos_said = Some(p);
                let passed = self.ahead_before.take();
                let left = (inp.total_laps > 0).then(|| inp.total_laps - inp.completed_laps);
                if p == said - 1 {
                    // Passed the car that was ahead: it is now the one behind.
                    if let Some(name) = passed.filter(|n| inp.behind.as_ref().is_some_and(|b| &b.name == n)) {
                        offer(self, Line::Pass, Fill::name(&name));
                    }
                } else if p > said && left.map_or(true, |l| l > 2) {
                    offer(self, Line::LostPlace, Fill::default());
                }
            }
            // The car behind: closest it came.
            if let Some(b) = &inp.behind {
                match &mut self.behind_min {
                    Some((n, g)) if *n == b.name => *g = g.min(b.gap_s),
                    _ => self.behind_min = Some((b.name.clone(), b.gap_s)),
                }
            }
        }
        out
    }

    /// At the line, once the last lap time is in. `pb_before`: the PB before this lap.
    pub fn at_line(&mut self, inp: &Input, pb_before: Option<i32>) -> Option<Say> {
        let now = inp.now_ms;
        let lap = inp.last_ms;
        let out_lap = std::mem::take(&mut self.out_lap);
        if inp.in_pit {
            return None;
        }
        let mut cands: Vec<(Line, Fill)> = Vec::new();

        if inp.race {
            self.race_line(inp, lap, pb_before, &mut cands);
        } else if lap > 0 && !out_lap {
            let quali = inp.quali;
            self.recent.push_back(lap);
            while self.recent.len() > 5 {
                self.recent.pop_front();
            }
            match pb_before {
                Some(pb) if lap < pb => {
                    if let Some(s) = crate::mastery::second_passed(pb, lap) {
                        cands.push((Line::Milestone, Fill { t_s: s, ..Default::default() }));
                    }
                    cands.push((if quali { Line::HotPb } else { Line::Pb }, Fill::default()));
                }
                Some(pb) if (1..=150).contains(&(lap - pb)) => cands.push((Line::NearPb, Fill { d_ms: lap - pb, ..Default::default() })),
                _ => {}
            }
            if !quali && self.recent.len() == 5 {
                let (lo, hi) = (self.recent.iter().min().unwrap(), self.recent.iter().max().unwrap());
                if hi - lo <= 400 {
                    cands.push((Line::Consistent, Fill::default()));
                }
            }
        }
        // Qualifying: crossing the line off the out lap starts the push lap.
        if inp.quali && !inp.race && out_lap {
            cands.push((Line::PushLap, Fill::default()));
        }
        cands.into_iter().find_map(|(l, f)| self.line(now, l, f))
    }

    fn race_line(&mut self, inp: &Input, lap: i32, pb_before: Option<i32>, cands: &mut Vec<(Line, Fill)>) {
        let left = (inp.total_laps > 0).then(|| inp.total_laps - inp.completed_laps);
        let before = std::mem::replace(&mut self.laps_left_seen, left);
        let start = self.start_pos;
        // The flag.
        if left == Some(0) && before == Some(1) && inp.position > 0 {
            let p = inp.position;
            let gained = start.map_or(0, |s| s - p);
            let f = Fill { p, n: gained.max(0) as u32, ..Default::default() };
            cands.push(match p {
                1 => (Line::Win, f),
                2 | 3 => (Line::Podium, f),
                _ if gained > 0 => (Line::Gained, f),
                _ => (Line::Finished, f),
            });
            return;
        }
        if left == Some(1) {
            cands.push((Line::LastLap, Fill::default()));
        }
        if lap > 0 && pb_before.is_some_and(|pb| lap < pb) {
            cands.push((Line::RacePb, Fill::default()));
        }
        if inp.completed_laps == 1 {
            if let (Some(s), true) = (start, inp.position > 0) {
                if inp.position < s {
                    cands.push((Line::GoodStart, Fill { n: (s - inp.position) as u32, ..Default::default() }));
                } else if inp.position == s {
                    cands.push((Line::HeldStart, Fill::default()));
                }
            }
        }
        let half = match left {
            Some(_) => inp.total_laps >= 6 && inp.completed_laps == inp.total_laps / 2,
            None => inp.completed_laps == 5,
        };
        if half && !self.race_dirty {
            cands.push((Line::CleanRace, Fill::default()));
        }
        // The car behind, against the last line.
        let behind = inp.behind.clone();
        let closest = self.behind_min.take();
        if let Some(b) = &behind {
            if let Some((name, g0)) = self.behind_at_line.as_ref().filter(|(n, _)| *n == b.name) {
                let change = g0 - b.gap_s; // + = closing
                let min = closest.as_ref().filter(|(n, _)| *n == b.name).map_or(b.gap_s, |(_, g)| *g);
                if min < 0.6 && b.gap_s > 1.0 {
                    cands.push((Line::Defended, Fill::name(name)));
                } else if change >= 0.3 && b.gap_s >= 1.0 && b.gap_s < 2.5 {
                    cands.push((Line::Closing, Fill { d_ms: (change * 1000.0) as i32, ..Fill::name(name) }));
                } else if change <= -0.3 && *g0 < 1.5 {
                    cands.push((Line::DroppingBack, Fill::name(name)));
                }
            }
        }
        self.behind_at_line = behind.map(|b| (b.name, b.gap_s));
    }
}

// ---------------------------------------------------------------- preview

#[derive(Serialize)]
pub struct Group {
    pub mode: Mode,
    pub lines: Vec<String>,
}

/// Every variant, filled with sample values, grouped by session (Settings preview).
pub fn samples() -> Vec<Group> {
    let fill = Fill { name: "Nigel".into(), n: 3, p: 2, d_ms: 120, t_s: 100 };
    [Mode::Race, Mode::Practice, Mode::Qualifying, Mode::Any]
        .into_iter()
        .map(|mode| Group {
            mode,
            lines: Line::ALL.iter().filter(|l| l.mode() == mode).flat_map(|l| l.phrases().iter().map(|p| render(p, &fill).0)).collect(),
        })
        .collect()
}

pub fn routes() -> axum::Router<crate::Shared> {
    axum::Router::new().route("/api/engineer/banter", axum::routing::get(|| async { axum::Json(samples()) }))
}

// ---------------------------------------------------------------- tests

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engineer::Rival;
    use crate::lockups::{LapWheels, WheelEvent};
    use std::sync::Arc;

    fn base() -> Input {
        Input { now_ms: 100_000, live: true, speed_kmh: 150.0, gas: 1.0, tyre_core_c: [80.0; 4], ..Default::default() }
    }

    fn race() -> Input {
        Input { race: true, total_laps: 10, position: 3, ..base() }
    }

    fn rival(name: &str, gap_s: f32) -> Option<Rival> {
        Some(Rival { name: name.into(), gap_s })
    }

    /// Feeds `inp` every 100 ms from t0 to t1; collects the lines.
    fn run(b: &mut Banter, inp: &mut Input, t0: u64, t1: u64, mut f: impl FnMut(u64, &mut Input)) -> Vec<Say> {
        let mut out = Vec::new();
        let mut prev = inp.clone();
        let mut t = t0;
        while t <= t1 {
            inp.now_ms = t;
            f(t, inp);
            out.extend(b.tick(inp, &prev, 65.0));
            prev = inp.clone();
            t += 100;
        }
        out
    }

    fn wheels(seq: u64, offs: usize, locks: usize) -> Option<Arc<LapWheels>> {
        let ev = |kind| WheelEvent { pos: 0.5, wheel: 0, kind, speed_kmh: 100.0, duration_ms: 200, x: 0.0, z: 0.0 };
        let mut events: Vec<WheelEvent> = (0..offs).map(|_| ev(Kind::Off)).collect();
        events.extend((0..locks).map(|_| ev(Kind::Lock)));
        Some(Arc::new(LapWheels { seq, events, apexes: vec![] }))
    }

    #[test]
    fn pass_names_the_car() {
        let mut b = Banter::default();
        let mut inp = Input { ahead: rival("Nigel Mansell", 0.4), behind: rival("Alain", 2.0), ..race() };
        let said = run(&mut b, &mut inp, 100_000, 110_000, |t, i| {
            if t >= 104_000 {
                i.position = 2;
                i.ahead = rival("Ayrton", 3.0);
                i.behind = rival("Nigel Mansell", 0.3);
            }
        });
        assert_eq!(said.len(), 1, "{said:?}");
        assert!(said[0].text.contains("Mansell"), "{}", said[0].text);
        assert_eq!(said[0].kind, "banter");
    }

    #[test]
    fn no_pass_line_for_a_place_gained_in_the_pits() {
        let mut b = Banter::default();
        let mut inp = Input { ahead: rival("Nigel", 0.4), behind: rival("Alain", 2.0), ..race() };
        let said = run(&mut b, &mut inp, 100_000, 110_000, |t, i| {
            if t >= 104_000 {
                i.position = 2;
                i.ahead = rival("Ayrton", 3.0);
            }
        });
        assert!(said.is_empty(), "{said:?}");
    }

    #[test]
    fn closing_car_behind() {
        let mut b = Banter::default();
        let mut inp = Input { completed_laps: 3, behind: rival("Alain Prost", 2.2), ..race() };
        assert!(b.at_line(&inp, None).is_none());
        inp.completed_laps = 4;
        inp.now_ms += 90_000;
        inp.behind = rival("Alain Prost", 1.6);
        let s = b.at_line(&inp, None).expect("closing");
        assert!(s.text.contains("Prost"), "{}", s.text);
        assert!(["closing", "coming", "reeling"].iter().any(|w| s.text.contains(w)), "{}", s.text);
    }

    #[test]
    fn dropping_back_and_clean_defence() {
        let mut b = Banter::default();
        let mut inp = Input { completed_laps: 3, total_laps: 20, behind: rival("Alain", 1.2), ..race() };
        b.at_line(&inp, None);
        inp.completed_laps = 4;
        inp.now_ms += 90_000;
        inp.behind = rival("Alain", 1.8);
        let s = b.at_line(&inp, None).expect("dropping back");
        assert!(s.text.contains("Alain"));
        // Then he gets within half a second during the lap and falls back.
        let mut prev = inp.clone();
        inp.behind = rival("Alain", 0.4);
        inp.now_ms += 1_000;
        b.tick(&inp, &prev, 65.0);
        prev = inp.clone();
        inp.behind = rival("Alain", 1.3);
        inp.now_ms += 1_000;
        b.tick(&inp, &prev, 65.0);
        inp.completed_laps = 5;
        inp.now_ms += 90_000;
        let s = b.at_line(&inp, None).expect("defence");
        assert!(s.text.contains("Alain") && (s.text.contains("defen") || s.text.contains("held")), "{}", s.text);
    }

    #[test]
    fn personal_best_in_practice_qualifying_and_race() {
        let mut b = Banter::default();
        let inp = Input { completed_laps: 3, last_ms: 100_500, ..base() };
        let s = b.at_line(&inp, Some(100_800)).expect("pb");
        assert!(Line::Pb.phrases().iter().any(|p| render(p, &Fill::default()).0 == s.text), "{}", s.text);

        let mut b = Banter::default();
        let q = Input { quali: true, ..inp.clone() };
        let s = b.at_line(&q, Some(100_800)).expect("hot pb");
        assert!(Line::HotPb.phrases().contains(&s.text.as_str()), "{}", s.text);

        let mut b = Banter::default();
        let r = Input { completed_laps: 3, last_ms: 100_500, ..race() };
        let s = b.at_line(&r, Some(100_800)).expect("race pb");
        assert!(Line::RacePb.phrases().contains(&s.text.as_str()), "{}", s.text);
    }

    #[test]
    fn pb_under_a_whole_second_is_a_milestone() {
        let mut b = Banter::default();
        let inp = Input { completed_laps: 3, last_ms: 99_900, ..base() };
        let s = b.at_line(&inp, Some(100_200)).expect("milestone");
        assert!(s.text.contains("1:40"), "{}", s.text);
        assert!(s.speech.contains("one forty"), "{}", s.speech);
    }

    #[test]
    fn clean_streak_and_messy_lap() {
        let mut b = Banter::default();
        let mut inp = base();
        let mut said = Vec::new();
        let mut seq = 0;
        said.extend(run(&mut b, &mut inp, 100_000, 111_000, |_, i| i.wheels = wheels(0, 0, 0)));
        assert!(said.iter().any(|s| Line::Welcome.phrases().contains(&s.text.as_str())), "{said:?}");
        let _ = said.drain(..); // the welcome
        for lap in 0..3u64 {
            seq += 1;
            let t = 200_000 + lap * 60_000;
            said.extend(run(&mut b, &mut inp, t, t, |_, i| i.wheels = wheels(seq, 0, 0)));
        }
        assert_eq!(said.len(), 1, "{said:?}");
        assert!(said[0].text.contains('3') && said[0].speech.contains("three"), "{:?}", said[0]);
        let messy = run(&mut b, &mut inp, 500_000, 500_000, |_, i| i.wheels = wheels(10, 2, 0));
        assert_eq!(messy.len(), 1);
        assert!(Line::Messy.phrases().contains(&messy[0].text.as_str()), "{}", messy[0].text);
    }

    #[test]
    fn race_end_lines() {
        for (start, p, line) in [(5, 1, Line::Win), (5, 3, Line::Podium), (8, 5, Line::Gained), (4, 6, Line::Finished)] {
            let mut b = Banter::default();
            let mut inp = Input { position: start, ..race() };
            b.tick(&inp, &inp.clone(), 65.0); // the grid
            inp.completed_laps = 9;
            inp.position = p;
            b.at_line(&inp, None);
            inp.completed_laps = 10;
            inp.now_ms += 5_000; // within GAP_MS of the last-lap line: the flag still goes
            let s = b.at_line(&inp, None).expect("flag");
            let f = Fill { p, n: (start - p).max(0) as u32, ..Default::default() };
            assert!(line.phrases().iter().any(|ph| render(ph, &f).0 == s.text), "{line:?}: {}", s.text);
        }
    }

    #[test]
    fn good_start() {
        let mut b = Banter::default();
        let mut inp = Input { position: 6, speed_kmh: 0.0, ..race() };
        b.tick(&inp, &inp.clone(), 65.0);
        inp.position = 4;
        inp.completed_laps = 1;
        let s = b.at_line(&inp, None).expect("start");
        assert!(s.text.contains('2') && s.speech.contains("two"), "{}", s.text);
    }

    #[test]
    fn one_line_per_gap_and_cooldown_per_line() {
        let mut b = Banter::default();
        assert!(b.line(100_000, Line::Pb, Fill::default()).is_some());
        assert!(b.line(110_000, Line::NearPb, Fill::default()).is_none(), "within GAP_MS");
        assert!(b.line(100_000 + GAP_MS, Line::NearPb, Fill::default()).is_some());
        assert!(b.line(100_000 + 2 * GAP_MS, Line::NearPb, Fill::default()).is_none(), "NearPb cooling down");
    }

    #[test]
    fn never_the_same_variant_twice_in_a_row() {
        let mut b = Banter::default();
        let mut last = String::new();
        for k in 0..200u64 {
            let s = b.line(k * 1_000_000, Line::Pb, Fill::default()).unwrap();
            assert_ne!(s.text, last);
            last = s.text;
        }
    }

    #[test]
    fn quiet_within_three_seconds_of_a_critical_call() {
        let mut b = Banter::default();
        b.critical(100_000);
        assert!(!b.clear(102_900));
        assert!(b.line(102_900, Line::Pb, Fill::default()).is_none());
        assert!(b.clear(103_000));
        assert!(b.line(103_000, Line::Pb, Fill::default()).is_some());
    }

    #[test]
    fn quali_abort_and_push_lap() {
        let mut b = Banter::default();
        let mut inp = Input { quali: true, in_pit: true, speed_kmh: 50.0, ..base() };
        let prev = inp.clone();
        inp.in_pit = false;
        b.tick(&inp, &prev, 65.0); // out of the pits
        inp.completed_laps = 1;
        inp.now_ms += 60_000;
        let s = b.at_line(&inp, Some(100_000)).expect("push lap");
        assert!(Line::PushLap.phrases().contains(&s.text.as_str()));
        let prev = Input { sector_index: 0, ..inp.clone() };
        inp.sector_index = 1;
        inp.delta_ms = Some(1_400);
        inp.now_ms += 40_000;
        let s = b.tick(&inp, &prev, 65.0).expect("abort");
        assert!(Line::Abort.phrases().contains(&s.text.as_str()));
    }

    /// A race through the engineer: a pass on lap 3, then the line.
    fn engineer_race(level: crate::engineer::Chattiness) -> Vec<crate::engineer::Message> {
        use crate::engineer::{Engineer, Settings};
        let mut e = Engineer::new(Settings { enabled: true, chattiness: level, min_gap_s: 2.0, ..Default::default() });
        let mut inp = Input { completed_laps: 2, last_ms: 100_000, pb_ms: Some(99_000), fuel: 30.0, ahead: rival("Nigel", 0.4), behind: rival("Alain", 2.0), ..race() };
        let mut said = Vec::new();
        for k in 0..900u64 {
            inp.now_ms = 100_000 + k * 100;
            if k == 100 {
                inp.position = 2;
                inp.ahead = rival("Ayrton", 3.0);
                inp.behind = rival("Nigel", 0.3);
            }
            if k == 600 {
                inp.completed_laps = 3;
            }
            said.extend(e.tick(&inp));
        }
        said
    }

    #[test]
    fn normal_and_minimal_have_no_banter() {
        use crate::engineer::Chattiness;
        for level in [Chattiness::Minimal, Chattiness::Normal] {
            let said = engineer_race(level);
            assert!(said.iter().all(|m| m.kind != "banter"), "{level:?}: {said:?}");
            assert!(said.iter().any(|m| m.kind == "position"), "{level:?}: {said:?}");
        }
        let chatty = engineer_race(Chattiness::Chatty);
        assert!(chatty.iter().any(|m| m.kind == "banter"), "{chatty:?}");
    }

    #[test]
    fn banter_waits_for_the_critical_call() {
        use crate::engineer::Chattiness;
        let said = engineer_race(Chattiness::Chatty);
        let pos = said.iter().position(|m| m.kind == "position").expect("position call");
        let pass = said.iter().position(|m| m.kind == "banter" && m.text.contains("Nigel")).expect("pass line");
        assert!(pass > pos, "{said:?}");
    }

    #[test]
    fn samples_cover_every_mode() {
        let g = samples();
        assert_eq!(g.len(), 4);
        assert!(g.iter().all(|g| g.lines.len() >= 9));
        assert!(g[0].lines.iter().any(|l| l.contains("Nigel")));
        assert!(g.iter().flat_map(|g| &g.lines).all(|l| !l.contains('{')));
    }
}
