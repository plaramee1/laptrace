//! Race pace against the car ahead (#54).
//!
//! After each of your race laps the engineer compares your last lap's sector
//! splits with the car directly ahead in the race order: its last lap, and the
//! average of its last 3 clean laps when they have been seen. Where you are at
//! least two tenths faster in a sector he says so and names where to attack
//! (the first corner of the next sector); when the car ahead is quicker in every
//! sector and pulling away, he tells you to look after your tyres. At most one
//! such call every 2 laps.
//!
//! Needs every car's splits, i.e. AC with the laptrace CSP app. AC EVO publishes
//! no other cars' times: there is no cars feed and nothing is said.

use crate::cars::Cars;
use crate::engineer::{say_diff, words, Chattiness, Input};
use crate::practice::{CornerLoss, Say};
use std::collections::{HashMap, VecDeque};

/// A sector advantage worth an attack call (ms).
pub const ATTACK_MS: i32 = 200;
/// The gap to the car ahead growing by this much over a lap is "pulling away" (s).
pub const PULLING_S: f32 = 0.1;
/// Laps between two calls.
pub const EVERY_LAPS: i32 = 2;
/// Laps of the car ahead kept for the average.
pub const KEEP: usize = 3;

/// One car's timing as the rule needs it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PaceCar {
    pub index: usize,
    pub name: String,
    pub lap_count: i32,
    pub last_splits: [i32; 3],
    pub in_pitlane: bool,
}

impl PaceCar {
    fn of(c: &crate::cars::Car) -> Self {
        PaceCar { index: c.index, name: c.name.clone(), lap_count: c.lap_count, last_splits: c.last_splits, in_pitlane: c.in_pitlane }
    }
}

/// You and the car directly ahead in the race order, from the cars feed.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Pace {
    pub me: PaceCar,
    pub ahead: Option<PaceCar>,
    /// Seconds to the car ahead.
    pub gap_s: Option<f32>,
}

/// Only in races (the cars come ordered by race position there).
pub fn pace(c: &Cars) -> Option<Pace> {
    if c.session_type != 3 {
        return None;
    }
    let i = c.cars.iter().position(|x| x.index as i32 == c.player)?;
    let me = &c.cars[i];
    Some(Pace { me: PaceCar::of(me), ahead: i.checked_sub(1).map(|a| PaceCar::of(&c.cars[a])), gap_s: me.gap_ahead_s })
}

fn complete(s: &[i32; 3]) -> bool {
    s.iter().all(|&v| v > 0)
}

/// Laps seen of one car: (lap count, splits, clean = never in the pit lane).
#[derive(Default, Debug)]
struct Seen {
    laps: VecDeque<(i32, [i32; 3], bool)>,
    lap: i32,
    pitted: bool,
}

#[derive(Default, Debug)]
pub struct RacePace {
    /// Lap position where each sector starts, learned from your own laps.
    sector_start: [Option<f32>; 3],
    prev_sector: Option<i32>,
    seen: HashMap<usize, Seen>,
    gap_at_line: Option<(usize, f32)>,
    last_call_lap: Option<i32>,
}

impl RacePace {
    /// Every live reading: learn sector starts, remember the car ahead's laps.
    pub fn feed(&mut self, inp: &Input) {
        if self.prev_sector.is_some_and(|p| inp.sector_index == (p + 1) % 3 && inp.sector_index > 0) {
            self.sector_start[inp.sector_index as usize] = Some(inp.norm_pos);
        }
        self.prev_sector = Some(inp.sector_index);
        let Some(a) = inp.pace.as_ref().and_then(|p| p.ahead.as_ref()) else { return };
        let s = self.seen.entry(a.index).or_insert_with(|| Seen { lap: a.lap_count, pitted: true, ..Default::default() });
        if a.lap_count != s.lap {
            // The lap just ended was clean if the car never touched the pit lane on it.
            let clean = !s.pitted && a.lap_count == s.lap + 1;
            s.laps.push_back((a.lap_count, a.last_splits, clean));
            while s.laps.len() > KEEP {
                s.laps.pop_front();
            }
            s.lap = a.lap_count;
            s.pitted = a.in_pitlane;
        } else {
            s.pitted |= a.in_pitlane;
            // Splits can land a frame after the lap count.
            if let Some(last) = s.laps.back_mut().filter(|l| l.0 == a.lap_count) {
                last.1 = a.last_splits;
            }
        }
    }

    /// At your line, 0.5 s after the lap counted: the call to make, if any.
    pub fn at_line(&mut self, inp: &Input, corners: &[CornerLoss]) -> Option<Say> {
        let p = inp.pace.as_ref()?;
        let gap_before = self.gap_at_line.take();
        let ahead = p.ahead.as_ref()?;
        if let Some(g) = p.gap_s {
            self.gap_at_line = Some((ahead.index, g));
        }
        if !inp.race || inp.in_pit || inp.completed_laps < 2 || self.last_call_lap.is_some_and(|l| inp.completed_laps < l + EVERY_LAPS) {
            return None;
        }
        let mine = p.me.last_splits;
        if !complete(&mine) {
            return None;
        }
        let laps = &self.seen.get(&ahead.index)?.laps;
        let (_, theirs, clean) = *laps.back()?;
        if !clean || !complete(&theirs) {
            return None;
        }
        let clean: Vec<[i32; 3]> = laps.iter().filter(|l| l.2 && complete(&l.1)).map(|l| l.1).collect();
        // A sector counts by the smaller of the two leads (last lap, 3-lap average).
        let adv: [i32; 3] = std::array::from_fn(|k| {
            let avg = clean.iter().map(|s| s[k]).sum::<i32>() / clean.len() as i32;
            (theirs[k] - mine[k]).min(avg - mine[k])
        });
        let name = short_name(&ahead.name);
        let (k, best) = adv.iter().copied().enumerate().max_by_key(|&(_, v)| v)?;
        let say = if best >= ATTACK_MS {
            let next = (k + 1) % 3;
            let (into_text, into_speech) = match self.first_corner(next, corners) {
                Some(n) => (format!("T{n}"), format!("turn {}", words(n))),
                None => (format!("S{}", next + 1), format!("sector {}", words(next as u32 + 1))),
            };
            Say {
                kind: "rival",
                high: false,
                level: Chattiness::Normal,
                text: format!("S{} −{:.2} on {name} → attack {into_text}", k + 1, best as f32 / 1000.0),
                speech: format!("You're {} faster than {name} in sector {}. Attack into {into_speech}.", say_diff(best), words(k as u32 + 1)),
            }
        } else {
            let behind_everywhere = (0..3).all(|k| theirs[k] < mine[k]);
            let pulling = match (gap_before, p.gap_s) {
                (Some((idx, before)), Some(now)) if idx == ahead.index => now - before >= PULLING_S,
                _ => false,
            };
            if !(behind_everywhere && pulling) {
                return None;
            }
            Say {
                kind: "rival",
                high: false,
                level: Chattiness::Normal,
                text: format!("{name} quicker in every sector — look after your tyres"),
                speech: "Car ahead is quicker. Look after your tyres.".into(),
            }
        };
        self.last_call_lap = Some(inp.completed_laps);
        Some(say)
    }

    /// The first corner of sector `k` on the lap just driven (engineer's numbering).
    fn first_corner(&self, k: usize, corners: &[CornerLoss]) -> Option<u32> {
        let start = if k == 0 { 0.0 } else { self.sector_start[k]? };
        corners.iter().filter(|c| c.pos >= start).min_by(|a, b| a.pos.total_cmp(&b.pos)).map(|c| c.n)
    }
}

/// Last word of a driver name, enough to say on the radio.
fn short_name(name: &str) -> String {
    let n = name.trim();
    n.split_whitespace().last().unwrap_or(n).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn car(index: usize, name: &str, lap_count: i32, s: [i32; 3]) -> PaceCar {
        PaceCar { index, name: name.into(), lap_count, last_splits: s, in_pitlane: false }
    }

    fn input(laps: i32, me: [i32; 3], ahead: Option<PaceCar>, gap: f32) -> Input {
        Input { race: true, completed_laps: laps, pace: Some(Pace { me: car(0, "Charlie", laps, me), ahead, gap_s: Some(gap) }), ..Default::default() }
    }

    /// Feed the car ahead completing laps 1..=n with `s`, then you at your line.
    fn rp_with_laps(n: i32, s: [i32; 3]) -> RacePace {
        let mut rp = RacePace::default();
        for lap in 0..=n {
            rp.feed(&input(lap, [0; 3], Some(car(5, "Max Verstappen", lap, s)), 1.0));
        }
        rp
    }

    fn corners() -> Vec<CornerLoss> {
        [(1, 0.1), (2, 0.25), (3, 0.4), (4, 0.6), (5, 0.7), (6, 0.9)]
            .iter()
            .map(|&(n, pos)| CornerLoss { n, pos, total: 0.0, entry: 0.0, exit: 0.0 })
            .collect()
    }

    #[test]
    fn faster_in_a_sector_names_the_next_sectors_first_corner() {
        let mut rp = rp_with_laps(3, [30_000, 30_000, 30_000]);
        // Sectors start at 1/3 and 2/3 of the lap.
        for (s, pos) in [(0, 0.0), (1, 0.34), (2, 0.67)] {
            rp.feed(&Input { sector_index: s, norm_pos: pos, ..Default::default() });
        }
        let inp = input(3, [30_000, 29_700, 30_050], Some(car(5, "Max Verstappen", 3, [30_000; 3])), 1.0);
        let say = rp.at_line(&inp, &corners()).expect("attack call");
        assert_eq!(say.speech, "You're three tenths faster than Verstappen in sector two. Attack into turn five.");
        assert_eq!(say.text, "S2 −0.30 on Verstappen → attack T5");
    }

    #[test]
    fn sector_three_attacks_into_turn_one_and_unknown_corners_name_the_sector() {
        let mut rp = rp_with_laps(3, [30_000; 3]);
        let inp = input(3, [30_000, 30_000, 29_600], Some(car(5, "Max", 3, [30_000; 3])), 1.0);
        assert!(rp.at_line(&inp, &corners()).unwrap().speech.ends_with("Attack into turn one."));
        let mut rp = rp_with_laps(3, [30_000; 3]);
        let inp = input(3, [29_600, 30_000, 30_000], Some(car(5, "Max", 3, [30_000; 3])), 1.0);
        assert!(rp.at_line(&inp, &[]).unwrap().speech.ends_with("Attack into sector two."), "no corners known");
    }

    #[test]
    fn a_lead_must_hold_against_the_three_lap_average() {
        let mut rp = RacePace::default();
        let a = |lap, s| Some(car(5, "Max", lap, s));
        rp.feed(&input(0, [0; 3], a(0, [0; 3]), 1.0));
        rp.feed(&input(0, [0; 3], a(1, [29_500; 3]), 1.0));
        rp.feed(&input(0, [0; 3], a(2, [29_500; 3]), 1.0));
        rp.feed(&input(0, [0; 3], a(3, [30_400; 3]), 1.0)); // one slow lap
        // 0.4 s up on the last lap, but slower than its clean-lap average (29.95).
        let inp = input(3, [30_000; 3], a(3, [30_400; 3]), 1.0);
        assert!(rp.at_line(&inp, &[]).is_none());
    }

    #[test]
    fn small_leads_are_not_worth_a_call() {
        let mut rp = rp_with_laps(3, [30_000; 3]);
        let inp = input(3, [29_850, 29_900, 29_950], Some(car(5, "Max", 3, [30_000; 3])), 1.0);
        assert!(rp.at_line(&inp, &[]).is_none());
    }

    #[test]
    fn quicker_everywhere_and_pulling_away_means_tyres() {
        let mut rp = rp_with_laps(3, [29_800; 3]);
        rp.at_line(&input(2, [30_000; 3], Some(car(5, "Max", 3, [29_800; 3])), 1.0), &[]); // gap 1.0 at the last line
        let inp = input(3, [30_000; 3], Some(car(5, "Max", 3, [29_800; 3])), 1.6);
        let say = rp.at_line(&inp, &[]).expect("tyres call");
        assert_eq!(say.speech, "Car ahead is quicker. Look after your tyres.");
        // Not pulling away: nothing.
        let mut rp = rp_with_laps(3, [29_800; 3]);
        rp.at_line(&input(2, [30_000; 3], Some(car(5, "Max", 3, [29_800; 3])), 1.0), &[]);
        assert!(rp.at_line(&input(3, [30_000; 3], Some(car(5, "Max", 3, [29_800; 3])), 1.02), &[]).is_none());
    }

    #[test]
    fn at_most_one_call_every_two_laps() {
        let mut rp = rp_with_laps(5, [30_000; 3]);
        let call = |rp: &mut RacePace, lap| rp.at_line(&input(lap, [29_500; 3], Some(car(5, "Max", 5, [30_000; 3])), 1.0), &[]);
        assert!(call(&mut rp, 3).is_some());
        assert!(call(&mut rp, 4).is_none());
        assert!(call(&mut rp, 5).is_some());
    }

    #[test]
    fn a_pit_lap_of_the_car_ahead_is_not_compared() {
        let mut rp = rp_with_laps(2, [30_000; 3]);
        let mut a = car(5, "Max", 2, [30_000; 3]);
        a.in_pitlane = true;
        rp.feed(&input(2, [0; 3], Some(a.clone()), 1.0));
        a.lap_count = 3;
        a.in_pitlane = false;
        a.last_splits = [30_000, 30_000, 50_000];
        rp.feed(&input(3, [0; 3], Some(a.clone()), 1.0));
        assert!(rp.at_line(&input(3, [29_500; 3], Some(a), 1.0), &[]).is_none());
    }

    #[test]
    fn nothing_without_a_car_ahead_or_outside_races() {
        let mut rp = rp_with_laps(3, [30_000; 3]);
        assert!(rp.at_line(&input(3, [29_000; 3], None, 1.0), &[]).is_none());
        let mut inp = input(3, [29_000; 3], Some(car(5, "Max", 3, [30_000; 3])), 1.0);
        inp.race = false;
        assert!(rp.at_line(&inp, &[]).is_none());
        // No cars feed at all (AC EVO).
        let inp = Input { race: true, completed_laps: 3, ..Default::default() };
        assert!(rp.at_line(&inp, &[]).is_none());
    }

    #[test]
    fn pace_takes_the_car_ahead_in_race_order() {
        let mk = |index, name: &str, pos| crate::cars::Car { index, name: name.into(), race_position: pos, ..Default::default() };
        let mut c = Cars { player: 0, session_type: 3, cars: vec![mk(1, "Ayrton", 1), mk(0, "Tester", 2), mk(2, "Alain", 3)], ..Default::default() };
        c.cars[1].gap_ahead_s = Some(0.8);
        let p = pace(&c).unwrap();
        assert_eq!(p.ahead.unwrap().name, "Ayrton");
        assert_eq!(p.gap_s, Some(0.8));
        c.session_type = 1;
        assert!(pace(&c).is_none());
    }
}
