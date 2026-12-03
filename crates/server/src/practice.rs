//! The race engineer's practice / hotlap coach (#49): what he says at the line
//! and in the pits when nobody is racing you. Kept apart from the race rules
//! and free of timing so each call can be tested from plain lap facts.
//!
//! - One **focus corner** at a time: over the last 3 push laps, the corner
//!   losing the most time to the reference, with one thing to try (entry =
//!   braking, exit = throttle). It stays the focus until the time is found.
//!   Entry advice is about the brake release when the last laps show it
//!   (#77, `trailbrake`): off the brake too early, or a release too sudden.
//! - **Consistency**: three push laps within two tenths.
//! - **Run debrief** on entering the pits, with the cold pressure change
//!   from the run's settled laps (#51, `pressure`).

use crate::engineer::{capitalize, fmt_lap, say_diff, say_lap, words, Chattiness};
use crate::pressure::{self, LapPsi, Window};
use crate::trailbrake::{self, Braking};
use std::collections::VecDeque;

/// Time lost through one corner on one lap, split at the slowest point.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CornerLoss {
    /// Corner number as counted on its own lap (may shift when a kink is missed).
    pub n: u32,
    /// Lap position (0..1) of the slowest point: what matches a corner across laps.
    pub pos: f32,
    /// Seconds, positive = slower than the reference.
    pub total: f32,
    pub entry: f32,
    pub exit: f32,
}

/// What the coach knows about a lap just completed.
#[derive(Clone, Debug, Default)]
pub struct LapFacts {
    pub lap_ms: i32,
    /// Personal best before this lap.
    pub pb_before: Option<i32>,
    /// Theoretical best (best mini-sectors), before this lap.
    pub ideal_ms: Option<i32>,
    pub corners: Vec<CornerLoss>,
    /// Tyre pressures at the line (FL, FR, RL, RR); zeros when the game sends none.
    pub psi: [f32; 4],
    /// Each braked corner's brake release (#77).
    pub braking: Vec<Braking>,
}

/// One thing to say.
#[derive(Clone, Debug, PartialEq)]
pub struct Say {
    pub kind: &'static str,
    pub high: bool,
    pub level: Chattiness,
    pub text: String,
    pub speech: String,
}

impl Say {
    fn new(kind: &'static str, level: Chattiness, text: String, speech: String) -> Self {
        Say { kind, high: false, level, text, speech }
    }
}

/// Laps in the focus-corner window.
pub const WINDOW: usize = 3;
/// A corner is worth a focus when it costs at least this much a lap (s).
pub const FOCUS_MIN_S: f32 = 0.08;
/// Push laps within this spread (ms) count as consistent.
pub const CONSISTENT_MS: i32 = 200;
/// A lap slower than the reference by more than this share is not a push lap.
const PUSH_SLACK: f32 = 0.05;
/// Laps on one focus corner before moving on anyway.
const FOCUS_GIVE_UP: usize = 6;
/// Two laps' corners are the same corner when their apexes are this close
/// (share of a lap). The slowest point of a long corner wanders: on Kyalami
/// it moved 0.034 of a lap between two laps, while distinct corners were at
/// least 0.05 apart.
const SAME_CORNER: f32 = 0.035;

fn gap(a: f32, b: f32) -> f32 {
    let d = (a - b).abs();
    d.min(1.0 - d)
}

fn near(a: f32, b: f32) -> bool {
    gap(a, b) < SAME_CORNER
}

/// The corner of `lap` matching position `pos`: the nearest one within `SAME_CORNER`.
fn matching(lap: &[CornerLoss], pos: f32) -> Option<&CornerLoss> {
    lap.iter().filter(|x| near(x.pos, pos)).min_by(|a, b| gap(a.pos, pos).total_cmp(&gap(b.pos, pos)))
}

#[derive(Clone, Debug)]
struct Focus {
    /// Number among the corners every lap of the window has, and its position.
    n: u32,
    pos: f32,
    start_loss: f32,
    since: Vec<f32>,
}

#[derive(Default)]
pub struct Practice {
    recent: VecDeque<Vec<CornerLoss>>,
    /// Braked corners of the same laps as `recent`.
    recent_braking: VecDeque<Vec<Braking>>,
    focus: Option<Focus>,
    /// Push lap times this run (since leaving the pits).
    run_push: Vec<i32>,
    run_laps: u32,
    run_best: Option<i32>,
    /// Corners sorted this run (number, position) and the time each gave back (s).
    fixed: Vec<(u32, f32, f32)>,
    consistent_said: bool,
    /// Every lap of the run with its pressures at the line, for the pressure coach.
    run_psi: Vec<LapPsi>,
    /// Braked too early into a corner (crate::brakepoints).
    pub brake_points: crate::brakepoints::Calls,
    /// The training section's call before its braking zone (#160, crate::cornercoach).
    pub corner_coach: crate::cornercoach::Coach,
    /// The RL ghost's tips, one at a time before its corner (#208, crate::rlcoach).
    pub rl_coach: crate::rlcoach::Live,
    /// The RL shadow's tips, the same way (#246, crate::shadowcoach).
    pub shadow_coach: crate::shadowcoach::Live,
}

/// A lap counts as a push lap when it is within `PUSH_SLACK` of the reference.
pub fn is_push(lap_ms: i32, reference: Option<i32>) -> bool {
    lap_ms > 0 && reference.is_none_or(|r| (lap_ms as f32) <= r as f32 * (1.0 + PUSH_SLACK))
}

fn advice(entry: f32, exit: f32) -> (&'static str, &'static str) {
    if entry >= exit {
        ("entry", "You lose most of it on the way in. Try braking a touch later.")
    } else {
        ("exit", "You lose it on the exit. Get back to full throttle earlier.")
    }
}

impl Practice {
    #[cfg(test)]
    pub fn focus_corner(&self) -> Option<u32> {
        self.focus.as_ref().map(|f| f.n)
    }

    /// The focus corner: (turn, lap position, loss a lap in s when picked), for the session plan (#103).
    pub fn focus(&self) -> Option<(u32, f32, f32)> {
        self.focus.as_ref().map(|f| (f.n, f.pos, f.start_loss))
    }

    /// Average loss per corner over the window, matched across laps by apex
    /// position. Only corners every lap of the window has count, numbered in
    /// lap order among themselves, so a kink caught on one lap and not the
    /// next does not shift the turn numbers.
    fn averages(&self) -> Vec<CornerLoss> {
        let Some(last) = self.recent.back() else { return Vec::new() };
        let k = self.recent.len() as f32;
        let mut out: Vec<CornerLoss> = last
            .iter()
            .filter_map(|c| {
                let all: Vec<&CornerLoss> = self.recent.iter().filter_map(|lap| matching(lap, c.pos)).collect();
                (all.len() == self.recent.len()).then(|| CornerLoss {
                    n: 0,
                    pos: c.pos,
                    total: all.iter().map(|x| x.total).sum::<f32>() / k,
                    entry: all.iter().map(|x| x.entry).sum::<f32>() / k,
                    exit: all.iter().map(|x| x.exit).sum::<f32>() / k,
                })
            })
            .collect();
        out.sort_by(|a, b| a.pos.total_cmp(&b.pos));
        for (i, c) in out.iter_mut().enumerate() {
            c.n = crate::corners::live_number(c.pos).unwrap_or(i as u32 + 1);
        }
        out
    }

    /// A lap's corners numbered as the coach numbers them (the focus corner's
    /// "turn N"), for the session goals (#70). Before the coach has a window
    /// (race mode, the first laps), the lap's own numbering.
    pub fn coach_numbers(&self, lap: &[CornerLoss]) -> Vec<CornerLoss> {
        let avg = self.averages();
        if avg.is_empty() {
            return lap.to_vec();
        }
        avg.iter().filter_map(|a| matching(lap, a.pos).map(|c| CornerLoss { n: a.n, ..*c })).collect()
    }

    fn pick(&self, except: Option<f32>) -> Option<CornerLoss> {
        self.averages()
            .into_iter()
            .filter(|c| !except.is_some_and(|p| near(p, c.pos)) && c.total >= FOCUS_MIN_S && !self.fixed.iter().any(|(_, p, _)| near(*p, c.pos)))
            .max_by(|a, b| a.total.total_cmp(&b.total))
    }

    fn focus_on(&mut self, c: CornerLoss) -> (String, String) {
        let ms = (c.total * 1000.0).round() as i32;
        let (part, generic) = advice(c.entry, c.exit);
        let tip = match part {
            "entry" => trailbrake::entry_tip(&self.braking_at(c.pos), c.n).unwrap_or_else(|| generic.to_string()),
            _ => generic.to_string(),
        };
        self.focus = Some(Focus { n: c.n, pos: c.pos, start_loss: c.total, since: Vec::new() });
        (
            format!("Focus: turn {} (+{:.2} s/lap, {part})", c.n, c.total),
            format!("turn {}. {} a lap. {tip}", words(c.n), capitalize(&say_diff(ms))),
        )
    }

    /// The window's braking at the corner at `pos`, one per lap that braked there.
    fn braking_at(&self, pos: f32) -> Vec<Braking> {
        self.recent_braking
            .iter()
            .filter_map(|lap| lap.iter().filter(|b| near(b.pos, pos)).min_by(|a, b| gap(a.pos, pos).total_cmp(&gap(b.pos, pos))).copied())
            .collect()
    }

    /// The lap message and anything the coach has to add, after a lap.
    pub fn lap(&mut self, f: &LapFacts) -> Vec<Say> {
        let mut out = Vec::new();
        let reference = f.pb_before.or(f.ideal_ms);
        if f.lap_ms <= 0 {
            return out;
        }
        self.run_laps += 1;
        self.run_psi.push(LapPsi {
            id: self.run_laps as i64,
            fresh: self.run_laps == 1,
            lap_ms: f.lap_ms,
            hot: Some(f.psi).filter(|p| p.iter().all(|v| v.is_finite() && *v >= 5.0)),
        });
        if !is_push(f.lap_ms, reference) {
            // Out laps and cool-down laps: nothing to coach.
            return out;
        }
        out.push(self.lap_time(f));
        self.run_push.push(f.lap_ms);
        self.run_best = Some(self.run_best.map_or(f.lap_ms, |b| b.min(f.lap_ms)));

        // Focus corner.
        self.recent.push_back(f.corners.clone());
        self.recent_braking.push_back(f.braking.clone());
        while self.recent.len() > WINDOW {
            self.recent.pop_front();
        }
        while self.recent_braking.len() > WINDOW {
            self.recent_braking.pop_front();
        }
        if let Some(mut focus) = self.focus.take() {
            let now = matching(&f.corners, focus.pos).map_or(focus.start_loss, |c| c.total);
            focus.since.push(now);
            let last2 = &focus.since[focus.since.len().saturating_sub(2)..];
            let mean2 = last2.iter().sum::<f32>() / last2.len() as f32;
            let sorted = last2.len() == 2 && mean2 <= (focus.start_loss * 0.4).max(0.05);
            if sorted || focus.since.len() >= FOCUS_GIVE_UP {
                let gained = (focus.start_loss - mean2).max(0.0);
                if sorted {
                    self.fixed.push((focus.n, focus.pos, gained));
                    crate::notify::corner_sorted(focus.n, gained);
                }
                let head = if sorted {
                    format!("Turn {} sorted. {} better.", words(focus.n), capitalize(&say_diff((gained * 1000.0) as i32)))
                } else {
                    format!("Let's leave turn {} for now.", words(focus.n))
                };
                let cap = if sorted { format!("Turn {} sorted (−{gained:.2} s)", focus.n) } else { format!("Leaving turn {}", focus.n) };
                match self.pick(Some(focus.pos)) {
                    Some(c) => {
                        let (text, speech) = self.focus_on(c);
                        out.push(Say::new("focus", Chattiness::Normal, format!("{cap} · {text}"), format!("{head} Next, {speech}")));
                    }
                    None => out.push(Say::new("focus", Chattiness::Normal, cap, head)),
                }
            } else {
                if now < focus.start_loss * 0.6 && self.recent.len() > 1 {
                    out.push(Say::new("focus", Chattiness::Chatty, format!("Better in turn {}", focus.n), format!("Better in turn {}.", words(focus.n))));
                }
                self.focus = Some(focus);
            }
        } else if self.recent.len() >= WINDOW {
            if let Some(c) = self.pick(None) {
                let (text, speech) = self.focus_on(c);
                out.push(Say::new("focus", Chattiness::Normal, text, format!("Focus, {speech}")));
            }
        }

        // Consistency.
        if self.run_push.len() >= 3 {
            let last3 = &self.run_push[self.run_push.len() - 3..];
            let spread = last3.iter().max().unwrap() - last3.iter().min().unwrap();
            if spread <= CONSISTENT_MS && !self.consistent_said {
                self.consistent_said = true;
                out.push(Say::new(
                    "consistency",
                    Chattiness::Normal,
                    format!("3 laps within {:.2} s", spread as f32 / 1000.0),
                    format!("Three laps within {}. Nice and consistent.", say_diff(spread.max(100))),
                ));
            } else if spread > 2 * CONSISTENT_MS {
                self.consistent_said = false;
            }
        }
        out
    }

    fn lap_time(&self, f: &LapFacts) -> Say {
        let lap = f.lap_ms;
        match (f.pb_before, f.ideal_ms) {
            (Some(pb), ideal) if lap < pb => {
                let d = pb - lap;
                let to_ideal = ideal.filter(|&i| i < lap).map(|i| lap - i);
                let tail = to_ideal.map_or(String::new(), |g| format!(" Ideal is {} away.", say_diff(g)));
                Say {
                    kind: "lap",
                    high: true,
                    level: Chattiness::Minimal,
                    text: format!("Personal best {} (−{:.3})", fmt_lap(lap), d as f32 / 1000.0),
                    speech: format!("Personal best. {}. {} quicker.{tail}", capitalize(&say_lap(lap)), capitalize(&say_diff(d))),
                }
            }
            (_, Some(ideal)) => {
                let d = (lap - ideal).max(0);
                let rel = if d < 50 { "Right on your ideal.".to_string() } else { format!("{} off your ideal.", capitalize(&say_diff(d))) };
                Say::new("lap", Chattiness::Normal, format!("{} (+{:.3} to ideal)", fmt_lap(lap), d as f32 / 1000.0), format!("{}. {rel}", capitalize(&say_lap(lap))))
            }
            (Some(pb), None) => {
                let d = lap - pb;
                let rel = if d < 50 { "Right on your best.".to_string() } else { format!("{} off your best.", capitalize(&say_diff(d))) };
                Say::new("lap", Chattiness::Normal, format!("{} (+{:.3})", fmt_lap(lap), d as f32 / 1000.0), format!("{}. {rel}", capitalize(&say_lap(lap))))
            }
            (None, None) => Say::new("lap", Chattiness::Normal, fmt_lap(lap), format!("{}.", capitalize(&say_lap(lap)))),
        }
    }

    /// Into the pits: a short debrief of the run, then start a new one.
    /// `psi_target` is the car's hot pressure window.
    pub fn pitted(&mut self, psi_target: Window) -> Option<Say> {
        let run = std::mem::take(&mut self.run_push);
        let laps = std::mem::take(&mut self.run_laps);
        let best = self.run_best.take();
        let fixed = std::mem::take(&mut self.fixed);
        let psi = pressure::advise(&std::mem::take(&mut self.run_psi), psi_target).map(|a| pressure::debrief(&a));
        self.consistent_said = false;
        let Some(best) = best.filter(|_| run.len() >= 2) else {
            let (text, speech) = psi?;
            return Some(Say { kind: "debrief", high: true, level: Chattiness::Minimal, text, speech });
        };
        let mut speech = format!("Good run. {} laps, best {}.", capitalize(&words(laps.min(999))), say_lap(best));
        let mut text = format!("Run: {laps} laps · best {}", fmt_lap(best));
        let mut sorted = run.clone();
        sorted.sort_unstable();
        let top3 = &sorted[..sorted.len().min(3)];
        if top3.len() == 3 {
            let spread = top3[2] - top3[0];
            text += &format!(" · top 3 within {:.2} s", spread as f32 / 1000.0);
            speech += &format!(" Best three within {}.", say_diff(spread.max(100)));
        }
        if let Some((n, _, g)) = fixed.iter().max_by(|a, b| a.2.total_cmp(&b.2)) {
            text += &format!(" · turn {n} −{g:.2} s");
            speech += &format!(" Turn {} is {} better.", words(*n), say_diff((g * 1000.0) as i32));
        }
        if let Some(f) = &self.focus {
            text += &format!(" · next run: turn {}", f.n);
            speech += &format!(" Next run, keep working on turn {}.", words(f.n));
        }
        if let Some((t, s)) = psi {
            text += &format!(" · {t}");
            speech += &format!(" {s}");
        }
        Some(Say { kind: "debrief", high: true, level: Chattiness::Minimal, text, speech })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn c(n: u32, total: f32, entry: f32) -> CornerLoss {
        CornerLoss { n, pos: n as f32 * 0.15, total, entry, exit: total - entry }
    }

    #[test]
    fn corners_match_by_nearest_apex() {
        let lap = [c(1, 0.1, 0.0), c(2, 0.2, 0.0)];
        assert_eq!(matching(&lap, 0.33).map(|x| x.n), Some(2), "long corner's apex wandered 0.03");
        assert_eq!(matching(&lap, 0.22), None, "between corners");
        assert_eq!(matching(&[CornerLoss { pos: 0.99, ..c(1, 0.1, 0.0) }], 0.01).map(|x| x.n), Some(1), "across the line");
    }

    /// Five corners; turn 3 costs `t3` (mostly on entry), the rest a little.
    fn lap(ms: i32, t3: f32) -> LapFacts {
        LapFacts {
            lap_ms: ms,
            pb_before: Some(100_000),
            ideal_ms: Some(99_000),
            corners: vec![c(1, 0.02, 0.01), c(2, 0.05, 0.0), c(3, t3, t3 * 0.8), c(4, 0.03, 0.01), c(5, 0.01, 0.0)],
            psi: [0.0; 4],
            braking: Vec::new(),
        }
    }

    fn kinds(s: &[Say]) -> Vec<&str> {
        s.iter().map(|x| x.kind).collect()
    }

    #[test]
    fn lap_time_against_the_ideal() {
        let mut p = Practice::default();
        let s = p.lap(&lap(100_300, 0.1));
        assert_eq!(s[0].speech, "One forty point three. One point three seconds off your ideal.");
        assert_eq!(s[0].text, "1:40.300 (+1.300 to ideal)");
    }

    #[test]
    fn personal_best_says_how_far_the_ideal_is() {
        let mut p = Practice::default();
        let s = p.lap(&lap(99_500, 0.1));
        assert!(s[0].high);
        assert_eq!(s[0].speech, "Personal best. One thirty-nine point five. Five tenths quicker. Ideal is five tenths away.");
    }

    #[test]
    fn out_laps_are_ignored() {
        let mut p = Practice::default();
        assert!(p.lap(&lap(112_000, 0.4)).is_empty());
        assert!(p.recent.is_empty());
    }

    #[test]
    fn focus_after_three_laps_on_the_costliest_corner() {
        let mut p = Practice::default();
        assert_eq!(kinds(&p.lap(&lap(100_400, 0.30))), ["lap"]);
        assert_eq!(kinds(&p.lap(&lap(100_900, 0.25))), ["lap"]);
        let s = p.lap(&lap(100_350, 0.35));
        let f = s.iter().find(|x| x.kind == "focus").expect("focus");
        assert_eq!(f.speech, "Focus, turn three. Three tenths a lap. You lose most of it on the way in. Try braking a touch later.");
        assert_eq!(p.focus_corner(), Some(3));
    }

    #[test]
    fn entry_advice_about_the_brake_release_when_the_laps_show_it() {
        // Turn 3's apex is at 0.45; every lap comes off the brake 12 m before turn-in.
        let early = Braking { pos: 0.452, peak: 0.9, at_turn_in: 0.0, off_before_turn_in_m: 12.0, release_s: 0.3, overlap_m: 0.0 };
        let with = |b: Braking| LapFacts { braking: vec![Braking { pos: 0.15, ..b }, b], ..lap(100_400, 0.3) };
        let mut p = Practice::default();
        p.lap(&with(early));
        p.lap(&with(early));
        let s = p.lap(&with(early));
        let f = s.iter().find(|x| x.kind == "focus").expect("focus");
        assert_eq!(f.speech, "Focus, turn three. Three tenths a lap. Off the brake too early into turn three, carry some into the turn.");

        let sudden = Braking { at_turn_in: 0.6, off_before_turn_in_m: -8.0, release_s: 0.1, overlap_m: 6.0, ..early };
        let mut p = Practice::default();
        for _ in 0..3 {
            p.lap(&with(sudden));
        }
        assert_eq!(p.focus.as_ref().map(|f| f.n), Some(3));
        let tip = trailbrake::entry_tip(&p.braking_at(0.45), 3);
        assert_eq!(tip.as_deref(), Some("Release is too sudden in turn three, ease off as you turn."));

        // A good release keeps the general advice.
        let good = Braking { at_turn_in: 0.4, off_before_turn_in_m: -20.0, release_s: 1.0, overlap_m: 25.0, ..early };
        let mut p = Practice::default();
        let mut last = Vec::new();
        for _ in 0..3 {
            last = p.lap(&with(good));
        }
        assert!(last.iter().any(|x| x.speech.ends_with("Try braking a touch later.")), "{last:?}");
    }

    #[test]
    fn exit_losses_get_throttle_advice() {
        assert_eq!(advice(0.05, 0.2).0, "exit");
        assert_eq!(advice(0.2, 0.05).0, "entry");
    }

    #[test]
    fn focus_moves_on_once_sorted() {
        let mut p = Practice::default();
        for _ in 0..3 {
            p.lap(&lap(100_400, 0.30));
        }
        assert_eq!(p.focus_corner(), Some(3));
        // Turn 3 fixed; turn 2 now the worst (0.05 is under FOCUS_MIN_S, so make it 0.15).
        let fixed = |ms| {
            let mut l = lap(ms, 0.02);
            l.corners[1] = c(2, 0.15, 0.02);
            l
        };
        p.lap(&fixed(100_100));
        let s = p.lap(&fixed(100_050));
        let f = s.iter().find(|x| x.kind == "focus").expect("focus");
        assert!(f.speech.starts_with("Turn three sorted. Three tenths better. Next, turn two."), "{}", f.speech);
        assert!(f.speech.contains("exit"), "{}", f.speech);
        assert_eq!(p.focus_corner(), Some(2));
    }

    #[test]
    fn nothing_worth_a_focus_says_nothing() {
        let mut p = Practice::default();
        for _ in 0..4 {
            let s = p.lap(&lap(100_400, 0.05));
            assert!(!kinds(&s).contains(&"focus"));
        }
    }

    #[test]
    fn consistency_called_once() {
        let mut p = Practice::default();
        p.lap(&lap(100_400, 0.05));
        p.lap(&lap(100_500, 0.05));
        let s = p.lap(&lap(100_350, 0.05));
        let m = s.iter().find(|x| x.kind == "consistency").expect("consistency");
        assert_eq!(m.speech, "Three laps within two tenths. Nice and consistent.");
        assert!(!kinds(&p.lap(&lap(100_420, 0.05))).contains(&"consistency"));
    }

    #[test]
    fn a_kink_seen_on_one_lap_does_not_shift_the_turn_numbers() {
        let mut p = Practice::default();
        p.lap(&lap(100_400, 0.3));
        // This lap also catches a fast kink between turns 1 and 2, so its own
        // numbering runs one ahead from there.
        let mut kinked = lap(100_400, 0.3);
        kinked.corners.insert(1, CornerLoss { n: 2, pos: 0.22, total: 0.0, entry: 0.0, exit: 0.0 });
        for (i, c) in kinked.corners.iter_mut().enumerate() {
            c.n = i as u32 + 1;
        }
        p.lap(&kinked);
        let s = p.lap(&lap(100_400, 0.3));
        let f = s.iter().find(|x| x.kind == "focus").expect("focus");
        assert!(f.speech.starts_with("Focus, turn three."), "{}", f.speech);
    }

    #[test]
    fn debrief_in_the_pits() {
        let mut p = Practice::default();
        assert!(p.pitted(Window::default()).is_none());
        p.lap(&lap(112_000, 0.3)); // out lap
        for ms in [100_400, 100_200, 100_300] {
            p.lap(&lap(ms, 0.3));
        }
        let d = p.pitted(Window::default()).expect("debrief");
        assert!(d.speech.starts_with("Good run. Four laps, best one forty point two. Best three within two tenths."), "{}", d.speech);
        assert!(d.speech.ends_with("Next run, keep working on turn three."), "{}", d.speech);
        assert!(p.pitted(Window::default()).is_none(), "a new run starts empty");
    }

    #[test]
    fn debrief_tells_the_cold_pressure_change() {
        let mut p = Practice::default();
        let with_psi = |ms, psi| LapFacts { psi, ..lap(ms, 0.3) };
        p.lap(&with_psi(112_000, [24.0; 4])); // out lap
        p.lap(&with_psi(100_600, [27.0; 4])); // first push lap: still climbing
        for ms in [100_400, 100_200, 100_300] {
            p.lap(&with_psi(ms, [27.9, 27.9, 27.6, 27.4]));
        }
        let d = p.pitted(Window::default()).expect("debrief");
        assert!(d.speech.ends_with("Next run, keep working on turn three. Fronts are high: take four tenths out cold."), "{}", d.speech);
        assert!(d.text.ends_with("Cold psi for 27.5 hot: FL −0.4 FR −0.4 RL ok RR ok"), "{}", d.text);
    }

    #[test]
    fn pressures_alone_still_make_a_debrief() {
        let mut p = Practice::default();
        // No reference beaten: slow laps are not push laps, but pressures still count.
        let slow = |ms, psi| LapFacts { psi, pb_before: Some(90_000), ideal_ms: None, ..lap(ms, 0.3) };
        p.lap(&slow(112_000, [24.0; 4]));
        p.lap(&slow(100_600, [26.0; 4]));
        p.lap(&slow(100_400, [26.9; 4]));
        let d = p.pitted(Window::default()).expect("pressure debrief");
        assert_eq!(d.speech, "All four are low: add six tenths cold.");
    }
}
