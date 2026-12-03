//! Theoretical best for a car/track: the sum of the best mini-sector times
//! across all valid laps (and the plainer "best sectors" from the game's own
//! sector splits).

use crate::reference::{unwrap_positions, RefLap};
use serde::Serialize;

pub struct LapInput {
    pub id: i64,
    pub lap_ms: i32,
    pub sector_ms: Vec<i32>,
    pub reference: RefLap,
}

#[derive(Serialize, Debug)]
pub struct Segment {
    pub from_pos: f32,
    pub to_pos: f32,
    pub best_ms: i32,
    /// Lap that set the best time through this mini-sector.
    pub lap_id: i64,
}

#[derive(Serialize, Debug)]
pub struct Ideal {
    pub laps_used: usize,
    pub pb_ms: Option<i32>,
    pub ideal_ms: Option<i32>,
    pub segments: Vec<Segment>,
    pub best_sectors_ms: Option<i32>,
    pub best_sectors: Vec<i32>,
    /// Mini-sector times of the lap the request was made for (if it is one of the inputs or given).
    pub lap_segments: Vec<i32>,
}

/// Times through each of `n` equal mini-sectors (by track position).
pub fn segment_times(lap: &RefLap, lap_ms: i32, n: usize) -> Vec<i32> {
    let mut bounds: Vec<f32> = (0..n).map(|k| lap.time_at(k as f32 / n as f32)).collect();
    bounds.push(lap_ms as f32);
    bounds[0] = bounds[0].max(0.0);
    bounds.windows(2).map(|w| (w[1] - w[0]).round() as i32).collect()
}

pub fn mini_sector_count(track_length_m: f32) -> usize {
    ((track_length_m / 100.0).round() as usize).clamp(10, 40)
}

pub fn compute(laps: &[LapInput], n: usize, this_lap: Option<(&RefLap, i32)>) -> Ideal {
    let pb_ms = laps.iter().map(|l| l.lap_ms).min();
    let mut segments: Vec<Segment> = Vec::new();
    for l in laps {
        for (k, t) in segment_times(&l.reference, l.lap_ms, n).into_iter().enumerate() {
            if t <= 0 {
                continue; // malformed: skip rather than invent a free mini-sector
            }
            match segments.get_mut(k) {
                Some(s) if t < s.best_ms => {
                    s.best_ms = t;
                    s.lap_id = l.id;
                }
                Some(_) => {}
                None => segments.push(Segment {
                    from_pos: k as f32 / n as f32,
                    to_pos: (k + 1) as f32 / n as f32,
                    best_ms: t,
                    lap_id: l.id,
                }),
            }
        }
    }
    let ideal_ms = (segments.len() == n && !laps.is_empty()).then(|| segments.iter().map(|s| s.best_ms).sum());

    let sector_n = laps.iter().map(|l| l.sector_ms.len()).max().unwrap_or(0);
    let mut best_sectors: Vec<i32> = Vec::new();
    if sector_n >= 2 {
        for i in 0..sector_n {
            if let Some(m) = laps.iter().filter(|l| l.sector_ms.len() == sector_n).map(|l| l.sector_ms[i]).filter(|&v| v > 0).min() {
                best_sectors.push(m);
            }
        }
    }
    let best_sectors_ms = (best_sectors.len() == sector_n && sector_n >= 2).then(|| best_sectors.iter().sum());
    Ideal {
        laps_used: laps.len(),
        pb_ms,
        ideal_ms,
        segments,
        best_sectors_ms,
        best_sectors,
        lap_segments: this_lap.map(|(r, ms)| segment_times(r, ms, n)).unwrap_or_default(),
    }
}

/// Sample columns (recorder::FIELDS order) of a stitched lap: for each
/// mini-sector, the samples of the lap that set its best time, with time
/// shifted so the clock runs on continuously. `laps` maps lap id → (RefLap, columns).
pub fn compose(segments: &[Segment], laps: &std::collections::HashMap<i64, (RefLap, Vec<Vec<f32>>)>) -> Vec<Vec<f32>> {
    let mut out: Vec<Vec<f32>> = vec![Vec::new(); crate::recorder::FIELDS.len()];
    let mut clock = 0.0f32;
    let n = segments.len();
    for (k, seg) in segments.iter().enumerate() {
        let Some((r, cols)) = laps.get(&seg.lap_id) else { continue };
        let u = unwrap_positions(&cols[1]);
        let t_from = r.time_at(seg.from_pos);
        for i in 0..u.len() {
            let inside = u[i] >= seg.from_pos && (u[i] < seg.to_pos || (k + 1 == n && u[i] <= seg.to_pos + 0.001));
            if !inside {
                continue;
            }
            for (f, col) in cols.iter().enumerate() {
                out[f].push(if f == 0 { cols[0][i] - t_from + clock } else { col[i] });
            }
        }
        clock += seg.best_ms as f32;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 100 s lap whose pace through the first half is `first_half_ms`.
    fn lap(id: i64, first_half_ms: f32, second_half_ms: f32, sectors: Vec<i32>) -> LapInput {
        let pos: Vec<f32> = (0..=100).map(|i| i as f32 / 100.0).collect();
        let t: Vec<f32> = (0..=100)
            .map(|i| if i <= 50 { first_half_ms * i as f32 / 50.0 } else { first_half_ms + second_half_ms * (i - 50) as f32 / 50.0 })
            .collect();
        let lap_ms = (first_half_ms + second_half_ms) as i32;
        LapInput { id, lap_ms, sector_ms: sectors, reference: RefLap::new(id, lap_ms, &pos, &t).unwrap() }
    }

    #[test]
    fn ideal_combines_the_best_halves() {
        // Lap 1 is quick in the first half, lap 2 in the second.
        let laps = vec![lap(1, 48_000.0, 54_000.0, vec![30_000, 72_000]), lap(2, 51_000.0, 50_000.0, vec![31_000, 70_000])];
        let r = compute(&laps, 10, None);
        assert_eq!(r.pb_ms, Some(101_000));
        assert_eq!(r.ideal_ms, Some(98_000));
        assert_eq!(r.segments[0].lap_id, 1);
        assert_eq!(r.segments[9].lap_id, 2);
        assert_eq!(r.best_sectors, vec![30_000, 70_000]);
        assert_eq!(r.best_sectors_ms, Some(100_000));
    }

    #[test]
    fn segment_times_add_up_to_the_lap() {
        let l = lap(1, 50_000.0, 52_000.0, vec![]);
        let s = segment_times(&l.reference, l.lap_ms, 20);
        assert_eq!(s.len(), 20);
        assert_eq!(s.iter().sum::<i32>(), 102_000);
    }

    #[test]
    fn composed_lap_runs_on_one_clock() {
        let laps = vec![lap(1, 48_000.0, 54_000.0, vec![]), lap(2, 51_000.0, 50_000.0, vec![])];
        let r = compute(&laps, 10, None);
        let mut map = std::collections::HashMap::new();
        for l in &laps {
            let pos: Vec<f32> = (0..=100).map(|i| i as f32 / 100.0).collect();
            let t: Vec<f32> = (0..=100).map(|i| l.reference.time_at(i as f32 / 100.0)).collect();
            let cols = vec![t, pos.clone(), vec![l.id as f32; 101], vec![0.0; 101], vec![0.0; 101], vec![0.0; 101], vec![0.0; 101], vec![0.0; 101], vec![0.0; 101], vec![0.0; 101], vec![0.0; 101], vec![0.0; 101]];
            map.insert(l.id, (RefLap::new(l.id, l.lap_ms, &pos, &cols[0]).unwrap(), cols));
        }
        let c = compose(&r.segments, &map);
        let t = &c[0];
        assert!(t.windows(2).all(|w| w[1] >= w[0] - 1.0), "clock never runs backwards");
        assert!((t.last().unwrap() - 98_000.0).abs() < 1.0, "ends at the ideal time, got {}", t.last().unwrap());
        // The first half comes from lap 1, the second from lap 2 (speed column holds the lap id here).
        assert_eq!(c[2][0], 1.0);
        assert_eq!(*c[2].last().unwrap(), 2.0);
    }

    #[test]
    fn mini_sector_count_scales_with_length() {
        assert_eq!(mini_sector_count(2360.0), 24);
        assert_eq!(mini_sector_count(500.0), 10);
        assert_eq!(mini_sector_count(20_000.0), 40);
    }
}
