//! Stint and pit planner (#55).
//!
//! From fuel per lap (measured at the line, else CSP's estimate), the fuel in
//! the car, the tank size and what is left of the race (laps, or the clock and
//! the average lap), work out whether the car finishes, how many stops it needs,
//! the laps of each stint, the lap to box on and the fuel to add.
//!
//! Distances are in laps from the race start (completed laps + lap position),
//! so the plan holds mid-lap too. A stint ends at the last line the fuel
//! reaches with STINT_RESERVE_LAPS to spare; the fuel added covers the rest of
//! the race plus the margin (Settings.fuel_margin_laps, default one lap), up to
//! a full tank. The time a stop costs is not counted: in a timed race the
//! margin lap covers it.
//!
//! The same `Meter` feeds the engineer's fuel calls and the pit wall's
//! Strategy panel (GET /api/strategy), so both say the same thing.

use serde::Serialize;
use std::collections::VecDeque;
use std::sync::Mutex;
use std::time::Duration;

/// Fuel left over when boxing, in laps: never plan a stint to the last drop.
pub const STINT_RESERVE_LAPS: f32 = 0.1;
/// Laps of fuel use averaged.
const FUEL_LAPS: usize = 3;
/// Lap times averaged for a timed race.
const PACE_LAPS: usize = 5;
const MAX_STOPS: u32 = 10;

// ---------------------------------------------------------------- measurement

/// Fuel used per lap and lap times, taken at the line.
#[derive(Clone, Debug, Default)]
pub struct Meter {
    fuel_at_line: Option<f32>,
    used: VecDeque<f32>,
    laps: VecDeque<i32>,
}

impl Meter {
    /// The first reading of a session: the baseline, nothing measured.
    pub fn baseline(&mut self, fuel: f32) {
        self.fuel_at_line = Some(fuel);
    }

    /// At the line: the fuel now and the lap just finished (`lap_ms` 0 or
    /// `clean` false keeps it out of the pace average: pit laps, out laps).
    pub fn line(&mut self, fuel: f32, lap_ms: i32, clean: bool) {
        let mut refuelled = false;
        if let Some(f0) = self.fuel_at_line {
            let used = f0 - fuel;
            if used > 0.05 && used < 20.0 {
                self.used.push_back(used);
                if self.used.len() > FUEL_LAPS {
                    self.used.pop_front();
                }
            } else if used < -0.5 {
                self.used.clear();
                refuelled = true;
            }
        }
        self.fuel_at_line = Some(fuel);
        if clean && !refuelled && lap_ms > 0 {
            self.laps.push_back(lap_ms);
            if self.laps.len() > PACE_LAPS {
                self.laps.pop_front();
            }
        }
    }

    /// Measured use per lap, else the game's estimate (0 = unknown).
    pub fn per_lap(&self, game: f32) -> f32 {
        if self.used.is_empty() {
            game.max(0.0)
        } else {
            self.used.iter().sum::<f32>() / self.used.len() as f32
        }
    }

    pub fn measured(&self) -> bool {
        !self.used.is_empty()
    }

    /// Average race lap: the recent clean laps within 7% of the quickest
    /// (a standing start or a spin is not the pace).
    pub fn avg_lap_ms(&self) -> Option<i32> {
        let best = *self.laps.iter().min()?;
        let ok: Vec<i32> = self.laps.iter().copied().filter(|&l| l as f32 <= best as f32 * 1.07).collect();
        Some((ok.iter().map(|&l| l as i64).sum::<i64>() / ok.len() as i64) as i32)
    }
}

// ---------------------------------------------------------------- planner

/// What the planner needs.
#[derive(Clone, Debug, Default)]
pub struct Facts {
    pub fuel_l: f32,
    pub per_lap_l: f32,
    /// Tank capacity (statics.max_fuel); 0 = unknown, no cap.
    pub tank_l: f32,
    pub completed_laps: i32,
    /// Lap position 0..1.
    pub norm_pos: f32,
    /// Laps in the race (0 = timed).
    pub total_laps: i32,
    /// Timed race: time left (ms) and the lap time to count it in.
    pub time_left_ms: Option<f32>,
    pub lap_ms: Option<i32>,
    pub margin_laps: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Plan {
    pub per_lap_l: f32,
    pub fuel_l: f32,
    pub tank_l: f32,
    /// Laps still to drive, from where the car is (fractional mid-lap).
    pub laps_to_go: f32,
    /// Lap time a timed race was counted with.
    pub lap_ms: Option<i32>,
    /// Fuel to the flag, without margin.
    pub fuel_to_finish_l: f32,
    /// Finishes on the fuel in the car.
    pub finishes: bool,
    /// Fuel left at the flag without stopping (negative: short), in litres and laps.
    pub spare_l: f32,
    pub spare_laps: f32,
    pub stops: u32,
    /// Laps of each stint from now on, the current one first (counting the lap in progress).
    pub stints: Vec<u32>,
    /// The next stop: box at the end of this lap number (1-based), i.e. the lap
    /// the car enters the pit lane on.
    pub box_lap: Option<i32>,
    /// Laps until that stop, the current one included (1 = box this lap).
    pub laps_to_box: Option<i32>,
    /// Fuel to add at the next stop (whole litres).
    pub add_l: Option<f32>,
    pub margin_laps: f32,
}

/// The plan, or None without a fuel use, or a race distance to plan for.
pub fn plan(f: &Facts) -> Option<Plan> {
    let c = f.per_lap_l;
    if !(c > 0.0) {
        return None;
    }
    let p = f.norm_pos.clamp(0.0, 0.999);
    let pos = f.completed_laps.max(0) as f32 + p;
    let to_go = if f.total_laps > 0 {
        (f.total_laps as f32 - pos).max(0.0)
    } else {
        // Timed: the flag falls at the end of the lap in which the clock runs out.
        let (t, lap) = (f.time_left_ms?, f.lap_ms.filter(|&l| l > 0)? as f32);
        let crossings = ((p * lap + t.max(0.0)) / lap).ceil().max(1.0);
        crossings - p
    };
    if to_go <= 0.0 {
        return None;
    }
    let finish = pos + to_go;
    let margin = f.margin_laps.max(0.0);
    let tank = if f.tank_l > 0.0 { f.tank_l } else { f32::INFINITY };
    let fuel_to_finish = to_go * c;
    let spare = f.fuel_l - fuel_to_finish;
    let mut plan = Plan {
        per_lap_l: c,
        fuel_l: f.fuel_l,
        tank_l: f.tank_l,
        laps_to_go: to_go,
        lap_ms: if f.total_laps > 0 { None } else { f.lap_ms },
        fuel_to_finish_l: fuel_to_finish,
        finishes: spare >= 0.0,
        spare_l: spare,
        spare_laps: spare / c,
        stops: 0,
        stints: vec![to_go.ceil() as u32],
        box_lap: None,
        laps_to_box: None,
        add_l: None,
        margin_laps: margin,
    };
    if plan.finishes {
        return Some(plan);
    }
    // Stint by stint: box at the last line the fuel reaches, then add what the
    // rest needs (plus margin), up to a full tank.
    let mut stints = Vec::new();
    let (mut at, mut fuel) = (pos, f.fuel_l.max(0.0));
    let mut first: Option<(i32, f32)> = None;
    while plan.stops < MAX_STOPS {
        let reach = at + fuel / c;
        if reach >= finish {
            break;
        }
        // A stop at a line crossing; at least the next one (box this lap).
        let line = ((reach - STINT_RESERVE_LAPS).floor()).max(at.floor() + 1.0).min(finish.ceil() - 1.0);
        if line <= at {
            break;
        }
        let left = (fuel - (line - at) * c).max(0.0);
        let want = ((finish - line + margin) * c - left).max(0.0);
        let add = want.min(tank - left).max(0.0).ceil();
        stints.push((line - at.floor()) as u32);
        plan.stops += 1;
        first.get_or_insert((line as i32, add));
        at = line;
        fuel = left + add;
        if add <= 0.0 {
            break; // the tank is too small to get anywhere
        }
    }
    stints.push((finish.ceil() - at.floor()).max(0.0) as u32);
    plan.stints = stints;
    if let Some((line, add)) = first {
        plan.box_lap = Some(line);
        plan.laps_to_box = Some(line - f.completed_laps.max(0));
        plan.add_l = Some(add);
    }
    Some(plan)
}

/// Facts from the engineer's view of the live state.
pub fn facts(inp: &crate::engineer::Input, meter: &Meter, margin_laps: f32) -> Option<Facts> {
    if !inp.race {
        return None;
    }
    let lap_ms = meter.avg_lap_ms().or_else(|| [inp.last_ms, inp.pb_ms.unwrap_or(0)].into_iter().filter(|&l| l > 0).max());
    Some(Facts {
        fuel_l: inp.fuel,
        per_lap_l: meter.per_lap(inp.fuel_per_lap),
        tank_l: inp.tank_l,
        completed_laps: inp.completed_laps,
        norm_pos: inp.norm_pos,
        total_laps: inp.total_laps,
        time_left_ms: inp.time_left_ms,
        lap_ms,
        margin_laps,
    })
}

// ---------------------------------------------------------------- spoken plan

/// "Box this lap. Add twenty-two litres."
pub fn box_call(p: &Plan) -> (String, String) {
    match p.add_l {
        Some(a) if a >= 1.0 => (
            format!("Box this lap — add {a:.0} L"),
            format!("Box this lap. Add {} {}.", crate::engineer::words(a as u32), if a as u32 == 1 { "litre" } else { "litres" }),
        ),
        _ => ("Box this lap".into(), "Box this lap.".into()),
    }
}

/// The plan at the start of a race that needs a stop:
/// "One stop. Box end of lap fourteen, add twenty-two litres."
pub fn summary(p: &Plan) -> Option<(String, String)> {
    let (lap, add) = (p.box_lap?, p.add_l?);
    let w = crate::engineer::words;
    let stops = if p.stops == 1 { "One stop".to_string() } else { format!("{} stops", crate::engineer::capitalize(&w(p.stops))) };
    Some((
        format!("{stops}: box end of lap {lap}, add {add:.0} L"),
        format!("{stops}. Box end of lap {}, add {} litres.", w(lap.max(0) as u32), w(add as u32)),
    ))
}

// ---------------------------------------------------------------- pit wall

/// The plan the pit wall shows, refreshed by `spawn`.
static LATEST: Mutex<Option<Status>> = Mutex::new(None);

#[derive(Clone, Debug, Serialize)]
pub struct Status {
    pub plan: Option<Plan>,
    /// Fuel use measured at the line (else CSP's estimate).
    pub measured: bool,
    /// Why there is no plan.
    pub why: Option<&'static str>,
}

/// Keeps a fuel meter on the live state ~4×/s, whether or not the engineer is on.
pub fn spawn(app: crate::Shared) {
    tokio::spawn(async move {
        let start = std::time::Instant::now();
        let mut tick = tokio::time::interval(Duration::from_millis(250));
        let mut meter = Meter::default();
        let mut prev: Option<crate::engineer::Input> = None;
        let mut line_at: Option<u64> = None;
        let mut lap_dirty = false;
        loop {
            tick.tick().await;
            let inp = {
                let l = app.live.lock().unwrap();
                crate::engineer::input(&l, &app.reference, start.elapsed().as_millis() as u64)
            };
            let margin = app.engineer.settings().fuel_margin_laps;
            if let Some(p) = &prev {
                if inp.completed_laps < p.completed_laps {
                    meter = Meter::default(); // a new session
                    line_at = None;
                }
                if !p.live && inp.live {
                    meter.baseline(inp.fuel);
                }
                if inp.completed_laps > p.completed_laps {
                    line_at = Some(inp.now_ms);
                }
            } else {
                meter.baseline(inp.fuel);
            }
            lap_dirty |= inp.in_pit;
            // The game updates the last lap time a moment after the line.
            if line_at.is_some_and(|t| inp.now_ms >= t + 500) {
                line_at = None;
                meter.line(inp.fuel, inp.last_ms, !lap_dirty);
                lap_dirty = inp.in_pit;
            }
            let status = match facts(&inp, &meter, margin) {
                _ if !inp.live => Status { plan: None, measured: meter.measured(), why: Some("not running") },
                None => Status { plan: None, measured: meter.measured(), why: Some("race only") },
                Some(f) => {
                    let plan = plan(&f);
                    let why = plan.is_none().then_some(if f.per_lap_l > 0.0 { "no lap time yet" } else { "fuel use after one lap" });
                    Status { plan, measured: meter.measured(), why }
                }
            };
            *LATEST.lock().unwrap() = Some(status);
            prev = Some(inp);
        }
    });
}

use axum::{routing::get, Json, Router};

pub fn routes() -> Router<crate::Shared> {
    Router::new().route("/api/strategy", get(status_http))
}

async fn status_http() -> Json<Status> {
    Json(LATEST.lock().unwrap().clone().unwrap_or(Status { plan: None, measured: false, why: Some("not running") }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn race(fuel: f32, per_lap: f32, tank: f32, completed: i32, total: i32) -> Facts {
        Facts { fuel_l: fuel, per_lap_l: per_lap, tank_l: tank, completed_laps: completed, total_laps: total, margin_laps: 1.0, ..Default::default() }
    }

    #[test]
    fn laps_race_one_stop() {
        // Lap 3 of 20 begins: 18 to go at 3 L = 54 L, 30 L in the car.
        let p = plan(&race(30.0, 3.0, 60.0, 2, 20)).unwrap();
        assert!(!p.finishes);
        assert_eq!(p.laps_to_go, 18.0);
        assert_eq!(p.spare_l, -24.0);
        assert_eq!(p.stops, 1);
        // 10 laps of fuel: box at the end of lap 11 (9 laps, this one included)…
        assert_eq!(p.box_lap, Some(11));
        assert_eq!(p.laps_to_box, Some(9));
        // …with 3 L left; 9 laps + 1 margin = 30 L, so add 27.
        assert_eq!(p.add_l, Some(27.0));
        assert_eq!(p.stints, vec![9, 9]);
    }

    #[test]
    fn timed_race_counts_the_clock_with_the_average_lap() {
        // 30 minutes left at the line, 1:40 laps: the flag after 18 more laps.
        let f = Facts {
            fuel_l: 20.0,
            per_lap_l: 2.5,
            tank_l: 60.0,
            completed_laps: 0,
            time_left_ms: Some(1_800_000.0),
            lap_ms: Some(100_000),
            margin_laps: 1.0,
            ..Default::default()
        };
        let p = plan(&f).unwrap();
        assert_eq!(p.laps_to_go, 18.0);
        assert_eq!(p.lap_ms, Some(100_000));
        assert_eq!(p.stops, 1);
        assert_eq!(p.box_lap, Some(7));
        // 2.5 L left after lap 7; 11 laps + 1 margin = 30 L → add 27.5 → 28.
        assert_eq!(p.add_l, Some(28.0));
        assert_eq!(p.stints, vec![7, 11]);
        // Half a lap in, 50 s later: the same flag, 17.5 laps away.
        let p = plan(&Facts { time_left_ms: Some(1_750_000.0), norm_pos: 0.5, ..f }).unwrap();
        assert_eq!(p.laps_to_go, 17.5);
    }

    #[test]
    fn already_enough_fuel() {
        let p = plan(&race(40.0, 3.0, 60.0, 10, 20)).unwrap();
        assert!(p.finishes);
        assert_eq!(p.stops, 0);
        assert_eq!(p.box_lap, None);
        assert_eq!(p.add_l, None);
        assert_eq!(p.stints, vec![10]);
        assert!((p.spare_laps - 10.0 / 3.0).abs() < 1e-4);
    }

    #[test]
    fn two_stops_fill_up_then_top_up() {
        // 60 laps at 3 L, 70 L tank, full at the start.
        let p = plan(&race(70.0, 3.0, 70.0, 0, 60)).unwrap();
        assert_eq!(p.stops, 2);
        assert_eq!(p.box_lap, Some(23));
        // 1 L left after 23 laps: fill up (69 L), box again after lap 46, then 14 laps.
        assert_eq!(p.add_l, Some(69.0));
        assert_eq!(p.stints, vec![23, 23, 14]);
    }

    #[test]
    fn short_of_this_lap_boxes_this_lap() {
        // 1.2 laps of fuel at the line: box at the end of this lap.
        let p = plan(&race(3.6, 3.0, 0.0, 3, 10)).unwrap();
        assert_eq!((p.box_lap, p.laps_to_box), (Some(4), Some(1)));
        // 0.6 L left; 6 laps + 1 margin = 21 L; no tank size known, no cap.
        assert_eq!(p.add_l, Some(21.0));
        assert_eq!(box_call(&p).1, "Box this lap. Add twenty-one litres.");
    }

    #[test]
    fn margin_is_configurable() {
        let p = plan(&Facts { margin_laps: 0.0, ..race(30.0, 3.0, 60.0, 2, 20) }).unwrap();
        assert_eq!(p.add_l, Some(24.0));
        let p = plan(&Facts { margin_laps: 2.0, ..race(30.0, 3.0, 60.0, 2, 20) }).unwrap();
        assert_eq!(p.add_l, Some(30.0));
    }

    #[test]
    fn nothing_without_fuel_use_or_lap_time() {
        assert!(plan(&race(30.0, 0.0, 60.0, 2, 20)).is_none());
        let timed = Facts { fuel_l: 30.0, per_lap_l: 3.0, time_left_ms: Some(600_000.0), ..Default::default() };
        assert!(plan(&timed).is_none());
    }

    #[test]
    fn meter_measures_at_the_line_and_resets_on_refuel() {
        let mut m = Meter::default();
        m.baseline(30.0);
        assert_eq!(m.per_lap(2.8), 2.8, "the game's estimate before a lap");
        m.line(27.0, 112_000, false); // standing start
        m.line(24.2, 100_000, true);
        m.line(21.2, 100_600, true);
        assert!((m.per_lap(2.8) - (3.0 + 2.8 + 3.0) / 3.0).abs() < 1e-4);
        assert_eq!(m.avg_lap_ms(), Some(100_300));
        m.line(60.0, 125_000, true); // refuelled: the stop lap is not the pace
        assert!(!m.measured());
        assert_eq!(m.avg_lap_ms(), Some(100_300));
    }

    #[test]
    fn engineer_says_the_plan_at_the_start_of_a_race() {
        use crate::engineer::{Chattiness, Engineer, Input, Settings};
        let mut e = Engineer::new(Settings { enabled: true, chattiness: Chattiness::Minimal, ..Default::default() });
        // On the way to turn one, CSP's estimate of 3 L a lap, 30 L in a 60 L tank, 20 laps.
        let mut i = Input { live: true, race: true, speed_kmh: 200.0, gas: 1.0, norm_pos: 0.2, fuel: 30.0, fuel_per_lap: 3.0, tank_l: 60.0, total_laps: 20, tyre_core_c: [85.0; 4], tyre_psi: [27.0; 4], ..Default::default() };
        let mut said = Vec::new();
        for t in 0..30 {
            i.now_ms = t * 100;
            said.extend(e.tick(&i));
        }
        assert_eq!(said.len(), 1, "{said:?}");
        assert_eq!(said[0].kind, "strategy");
        // 10.2 laps of fuel: box after lap 10 with 0.6 L, 10 laps + 1 margin = 33 L.
        assert_eq!(said[0].speech, "One stop. Box end of lap ten, add thirty-three litres.");
    }

    #[test]
    fn spoken_summary() {
        let p = plan(&race(30.0, 3.0, 60.0, 2, 20)).unwrap();
        assert_eq!(summary(&p).unwrap().1, "One stop. Box end of lap eleven, add twenty-seven litres.");
        let p = plan(&race(70.0, 3.0, 70.0, 0, 60)).unwrap();
        assert_eq!(summary(&p).unwrap().0, "Two stops: box end of lap 23, add 69 L");
    }
}
