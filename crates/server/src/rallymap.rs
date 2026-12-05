//! AC Rally positions on the map (#76 follow-up: "the map does not work on rally").
//!
//! Root cause, from the first real stage (lap 108: Greece Loutraki - Aghii
//! Theodori, Hyundai i20N Rally2, 9:29.967, stage 10 773.6 m): acr.exe writes
//! carCoordinates in AC's own frame and units (x, y up, z; metres), but #182
//! read them as Unreal (cm, Z up), multiplied by 0.01 and rotated the axes. So
//! the stored x was the height (a smooth 284 → 737 m climb), the stored y and z
//! the plan scaled down 100×: the whole 10.8 km stage fitted in a 7 × 54 m box.
//! Every map (pit wall, dash, compare and replay, stage route, pace-note radii)
//! drew that.
//!
//! Read as AC's frame, the same samples give a 10.6 km plan-view path for a
//! stage of 10.8 km driven to 97%, a 454 m height range, and the steering
//! agrees with the bends in the same sense as AC and EVO laps (tests below).
//!
//! [`fix_stored_laps`] puts rally laps recorded before the fix back in AC's
//! frame: (x, y, z) ← (z, x, y) × 100. It only touches a lap whose plan view is
//! far too small for its stage, so it is safe to run on every start.

use rusqlite::{params, Connection};

use crate::recorder::{self, Sample};

/// A stored run is in #182's frame when its plan view spans less than this
/// share of the stage length (lap 108: 54 m for 10 774 m; a real stage cannot
/// fold into a box 1/20 of its length).
const OLD_FRAME_SPAN: f32 = 1.0 / 20.0;

/// #182's stored (x, y, z) → AC's (x, y up, z) in metres.
pub fn unrotate([x, y, z]: [f32; 3]) -> [f32; 3] {
    [z * 100.0, x * 100.0, y * 100.0]
}

/// Plan-view span (the larger of the x and z ranges), leaving out (0, 0, 0)
/// samples (the game writes those before the car is placed).
pub fn plan_span(samples: &[Sample]) -> f32 {
    let (mut x0, mut x1, mut z0, mut z1) = (f32::INFINITY, f32::NEG_INFINITY, f32::INFINITY, f32::NEG_INFINITY);
    for s in samples.iter().filter(|s| !is_origin(s)) {
        x0 = x0.min(s.x);
        x1 = x1.max(s.x);
        z0 = z0.min(s.z);
        z1 = z1.max(s.z);
    }
    if x1 < x0 { 0.0 } else { (x1 - x0).max(z1 - z0) }
}

fn is_origin(s: &Sample) -> bool {
    s.x == 0.0 && s.y == 0.0 && s.z == 0.0
}

/// True when a rally run is still in #182's frame.
pub fn is_old_frame(samples: &[Sample], stage_length_m: f32) -> bool {
    stage_length_m > 0.0 && samples.iter().any(|s| !is_origin(s)) && plan_span(samples) < stage_length_m * OLD_FRAME_SPAN
}

/// Back to AC's frame, and every (0, 0, 0) sample given the nearest real
/// position (the one before, or the first one for leading samples).
pub fn fix_samples(samples: &mut [Sample]) {
    let first = samples.iter().find(|s| !is_origin(s)).map(|s| unrotate([s.x, s.y, s.z]));
    let mut last = first;
    for s in samples.iter_mut() {
        let p = if is_origin(s) { last } else { Some(unrotate([s.x, s.y, s.z])) };
        if let Some([x, y, z]) = p {
            (s.x, s.y, s.z) = (x, y, z);
            last = p;
        }
    }
}

/// Wheel events (lockups.rs) carry the x/z where they started: take them from
/// the fixed samples at the event's position along the stage.
pub fn fix_events(events: &str, samples: &[Sample]) -> Option<String> {
    let mut v: serde_json::Value = serde_json::from_str(events).ok()?;
    for e in v.as_array_mut()? {
        let Some(pos) = e.get("pos").and_then(|p| p.as_f64()) else { continue };
        let Some(s) = samples.iter().min_by(|a, b| (a.pos as f64 - pos).abs().total_cmp(&(b.pos as f64 - pos).abs())) else { continue };
        e["x"] = serde_json::json!(s.x);
        e["z"] = serde_json::json!(s.z);
    }
    serde_json::to_string(&v).ok()
}

fn to_samples(cols: &[Vec<f32>]) -> Vec<Sample> {
    let n = cols.iter().map(Vec::len).min().unwrap_or(0);
    (0..n)
        .map(|i| Sample {
            t_ms: cols[0][i],
            pos: cols[1][i],
            speed_kmh: cols[2][i],
            gas: cols[3][i],
            brake: cols[4][i],
            steer: cols[5][i],
            gear: cols[6][i],
            rpm: cols[7][i],
            x: cols[8][i],
            y: cols[9][i],
            z: cols[10][i],
            tyres_out: cols[11][i],
        })
        .collect()
}

/// Rewrite the rally laps still in #182's frame. Returns how many were fixed.
pub fn fix_stored_laps(conn: &Connection) -> rusqlite::Result<usize> {
    let rows: Vec<(i64, f32, Vec<u8>, Option<String>)> = conn
        .prepare("SELECT id, track_length_m, samples, events FROM laps WHERE game = 'rally'")?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?
        .collect::<rusqlite::Result<_>>()?;
    let mut fixed = 0;
    for (id, len, blob, events) in rows {
        let mut samples = to_samples(&recorder::decode_columns(&blob));
        if !is_old_frame(&samples, len) {
            continue;
        }
        fix_samples(&mut samples);
        let events = events.map(|e| fix_events(&e, &samples).unwrap_or(e));
        conn.execute(
            "UPDATE laps SET samples = ?1, events = ?2 WHERE id = ?3",
            params![recorder::encode_samples(&samples), events, id],
        )?;
        fixed += 1;
    }
    Ok(fixed)
}

/// Startup hook: fix what is there and say so in the log.
pub fn on_start(conn: &Connection) {
    match fix_stored_laps(conn) {
        Ok(0) => {}
        Ok(n) => eprintln!("laptrace-server: put {n} AC Rally run(s) back in AC's coordinates (map fix)"),
        Err(e) => eprintln!("laptrace-server: AC Rally map fix failed: {e}"),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub const LAP108_LENGTH_M: f32 = 10_773.611;

    /// Lap 108 as #182 stored it, every 100th sample (rallymap_lap108.csv).
    pub fn lap108_old() -> Vec<Sample> {
        include_str!("rallymap_lap108.csv")
            .lines()
            .filter(|l| !l.starts_with('#') && !l.is_empty())
            .map(|l| {
                let v: Vec<f32> = l.split(',').map(|f| f.parse().unwrap()).collect();
                Sample { t_ms: v[0], pos: v[1], speed_kmh: v[2], steer: v[3], x: v[4], y: v[5], z: v[6], ..Default::default() }
            })
            .collect()
    }

    fn plan_length(s: &[Sample]) -> f32 {
        s.windows(2).map(|w| (w[1].x - w[0].x).hypot(w[1].z - w[0].z)).sum()
    }

    /// Steering against the bend the path turns through, as a share of agreeing
    /// samples (-1..1). Uses AC's convention (driver's left = (fz, -fx)).
    fn steer_agrees(s: &[Sample]) -> f32 {
        let (mut sum, mut n) = (0.0, 0.0);
        for w in s.windows(3) {
            let (a, b, c) = (&w[0], &w[1], &w[2]);
            let cross = (b.x - a.x) * (c.z - b.z) - (b.z - a.z) * (c.x - b.x);
            if b.speed_kmh > 20.0 && b.steer.abs() > 0.05 && cross.abs() > 1e-3 {
                sum += if cross * b.steer > 0.0 { 1.0 } else { -1.0 };
                n += 1.0;
            }
        }
        sum / n
    }

    #[test]
    fn lap108_as_stored_is_far_too_small_and_on_its_side() {
        let old = lap108_old();
        assert!(old.len() > 350);
        assert!(plan_span(&old) < 60.0, "the 10.8 km stage fitted in {} m", plan_span(&old));
        assert!(is_old_frame(&old, LAP108_LENGTH_M));
        // The stored x rises steadily with the stage: it is the height.
        let real: Vec<&Sample> = old.iter().filter(|s| s.x != 0.0).collect();
        assert!(real.first().unwrap().x < 3.0 && real.last().unwrap().x > 7.0);
    }

    #[test]
    fn lap108_in_acs_frame_is_the_stage() {
        let mut s = lap108_old();
        fix_samples(&mut s);
        let driven = s.last().unwrap().pos * LAP108_LENGTH_M; // 97% of the stage
        let plan = plan_length(&s);
        assert!((plan - driven).abs() / driven < 0.06, "plan view {plan:.0} m for {driven:.0} m driven");
        assert!(plan_span(&s) > 3000.0, "span {}", plan_span(&s));
        let (lo, hi) = s.iter().fold((f32::MAX, f32::MIN), |(lo, hi), p| (lo.min(p.y), hi.max(p.y)));
        assert!((400.0..500.0).contains(&(hi - lo)), "height range {} m", hi - lo);
        assert!(steer_agrees(&s) > 0.5, "steering agrees with the bends: {}", steer_agrees(&s));
        assert!(!s.iter().any(|p| p.x == 0.0 && p.z == 0.0), "no spike to the origin");
        assert!(!is_old_frame(&s, LAP108_LENGTH_M), "fixing twice is a no-op");
    }

    #[test]
    fn fixes_stored_runs_once_and_leaves_others() {
        let conn = crate::store::open(std::path::Path::new(":memory:")).unwrap();
        let put = |game: &str, samples: &[Sample], events: Option<&str>| {
            conn.execute(
                "INSERT INTO laps (game, track, layout, car, lap_number, lap_ms, sector_ms, valid, kind, track_length_m, sample_count, samples, recorded_at, events)
                 VALUES (?1, 'Greece Loutraki - Aghii Theodori', '', 'Hyundai i20N Rally2', 1, 569967, '[]', 1, 'timed', ?2, ?3, ?4, 0, ?5)",
                params![game, LAP108_LENGTH_M, samples.len() as i64, recorder::encode_samples(samples), events],
            )
            .unwrap();
            conn.last_insert_rowid()
        };
        let old = lap108_old();
        let ev = r#"[{"pos":0.5,"wheel":0,"kind":"lock","speed_kmh":80.0,"duration_ms":300,"x":6.3,"z":-5.9}]"#;
        let rally = put("rally", &old, Some(ev));
        let ac = put("ac", &old, None);
        assert_eq!(fix_stored_laps(&conn).unwrap(), 1);
        assert_eq!(fix_stored_laps(&conn).unwrap(), 0, "idempotent");
        let read = |id: i64| -> (Vec<Sample>, Option<String>) {
            conn.query_row("SELECT samples, events FROM laps WHERE id = ?1", [id], |r| {
                Ok((to_samples(&recorder::decode_columns(&r.get::<_, Vec<u8>>(0)?)), r.get(1)?))
            })
            .unwrap()
        };
        let (s, e) = read(rally);
        assert!(plan_span(&s) > 3000.0);
        let e: serde_json::Value = serde_json::from_str(&e.unwrap()).unwrap();
        let near = s.iter().min_by(|a, b| (a.pos - 0.5).abs().total_cmp(&(b.pos - 0.5).abs())).unwrap();
        assert_eq!((e[0]["x"].as_f64().unwrap() as f32, e[0]["z"].as_f64().unwrap() as f32), (near.x, near.z));
        assert_eq!(e[0]["kind"], "lock");
        assert_eq!(read(ac).0, old, "other games untouched");
    }
}
