//! AC Rally temperatures are in kelvin. It fills ACC's physics page (°C there),
//! but acr.exe's writer copies the sim's tyre core and brake temperatures into
//! it with no conversion (docs/ac-rally.md, "Temperatures"). Lap 108 stored a
//! tyre core of 316 "°C" (43 °C) and brakes of 403 (130 °C).
//!
//! [`to_celsius`] converts each live physics page; [`fix_stored_laps`] repairs
//! the tyre summaries of runs recorded before that.

use rusqlite::{params, Connection};

use crate::ac;
use crate::recorder::TyreSummary;

const ZERO_C_K: f32 = 273.15;
/// Above this a reading can only be kelvin for a tyre core: -73 °C as K, far
/// past anything a tyre reaches as °C.
const KELVIN_ABOVE: f32 = 200.0;

/// K → °C. 0 (not written yet) and anything already in °C range stay.
fn celsius(v: f32) -> f32 {
    if v > KELVIN_ABOVE { v - ZERO_C_K } else { v }
}

/// A rally physics page as decoded by ACC's layout, put in °C. The tyre
/// surface temperatures (I/M/O) are never written by the game.
pub fn to_celsius(p: &mut ac::Physics) {
    p.tyre_core_c = p.tyre_core_c.map(celsius);
    p.brake_temp_c = p.brake_temp_c.map(celsius);
}

/// Put a stored summary in °C. Returns false when it already is.
///
/// The tyre core decides for the whole run: brakes pass 200 °C in normal
/// driving, so their own value cannot say whether they were converted.
pub fn fix_summary(s: &mut TyreSummary) -> bool {
    let kelvin = s.core_c.is_some_and(|r| r.max.iter().any(|&v| v > KELVIN_ABOVE));
    if !kelvin {
        return false;
    }
    if let Some(r) = s.core_c.as_mut() {
        (r.start, r.end, r.max) = (r.start.map(celsius), r.end.map(celsius), r.max.map(celsius));
    }
    s.brake_max_c = s.brake_max_c.map(|b| b.map(celsius));
    true
}

/// Rewrite the rally runs whose tyre summary is still in kelvin. Returns how
/// many were fixed.
pub fn fix_stored_laps(conn: &Connection) -> rusqlite::Result<usize> {
    let rows: Vec<(i64, String)> = conn
        .prepare("SELECT id, tyres FROM laps WHERE game = 'rally' AND tyres IS NOT NULL")?
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    let mut fixed = 0;
    for (id, json) in rows {
        let Ok(mut s) = serde_json::from_str::<TyreSummary>(&json) else { continue };
        if !fix_summary(&mut s) {
            continue;
        }
        let Ok(json) = serde_json::to_string(&s) else { continue };
        conn.execute("UPDATE laps SET tyres = ?1 WHERE id = ?2", params![json, id])?;
        fixed += 1;
    }
    Ok(fixed)
}

/// Startup hook: fix what is there and say so in the log.
pub fn on_start(conn: &Connection) {
    match fix_stored_laps(conn) {
        Ok(0) => {}
        Ok(n) => eprintln!("laptrace-server: put the temperatures of {n} AC Rally run(s) in °C"),
        Err(e) => eprintln!("laptrace-server: AC Rally temperature fix failed: {e}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Lap 108's `tyres` column, as stored.
    const LAP108: &str = r#"{"psi":{"start":[0.0,0.0,0.0,0.0],"end":[30.533102,30.497992,30.500021,30.418858],"max":[30.533104,30.497992,30.501286,30.418858]},"core_c":{"start":[0.0,0.0,0.0,0.0],"end":[316.6301,316.2652,316.23822,315.21338],"max":[316.6798,316.28156,316.24637,315.2291]},"wear_end":null,"brake_max_c":[402.5358,400.74838,403.21945,400.25864]}"#;

    fn near(a: [f32; 4], b: [f32; 4]) -> bool {
        a.iter().zip(b).all(|(a, b)| (a - b).abs() < 0.01)
    }

    #[test]
    fn a_live_page_comes_out_in_celsius() {
        let mut b = vec![0u8; crate::rally::PHYSICS_SIZE];
        for (i, (core, brake)) in [(293.15f32, 293.15f32), (316.63, 402.54), (363.15, 873.15), (0.0, 0.0)].iter().enumerate() {
            b[152 + i * 4..156 + i * 4].copy_from_slice(&core.to_le_bytes());
            b[348 + i * 4..352 + i * 4].copy_from_slice(&brake.to_le_bytes());
        }
        b[88..92].copy_from_slice(&30.5f32.to_le_bytes());
        let p = crate::rally::physics(&b).unwrap();
        assert!(near(p.tyre_core_c, [20.0, 43.48, 90.0, 0.0]), "{:?}", p.tyre_core_c);
        assert!(near(p.brake_temp_c, [20.0, 129.39, 600.0, 0.0]), "{:?}", p.brake_temp_c);
        assert_eq!(p.tyre_psi[0], 30.5, "pressure is psi already");
    }

    #[test]
    fn lap108_is_repaired() {
        let mut s: TyreSummary = serde_json::from_str(LAP108).unwrap();
        let psi = s.psi;
        assert!(fix_summary(&mut s));
        let core = s.core_c.unwrap();
        assert_eq!(core.start, [0.0; 4], "never reported stays 0");
        assert!(near(core.end, [43.48, 43.12, 43.09, 42.06]), "{:?}", core.end);
        assert!(near(core.max, [43.53, 43.13, 43.10, 42.08]), "{:?}", core.max);
        assert!(near(s.brake_max_c.unwrap(), [129.39, 127.60, 130.07, 127.11]));
        assert_eq!(s.psi, psi);
    }

    #[test]
    fn repairs_stored_runs_once_even_with_hot_brakes() {
        let conn = crate::store::open(std::path::Path::new(":memory:")).unwrap();
        let put = |game: &str, tyres: Option<&str>| {
            conn.execute(
                "INSERT INTO laps (game, track, layout, car, lap_number, lap_ms, sector_ms, valid, kind, track_length_m, sample_count, samples, recorded_at, tyres)
                 VALUES (?1, 't', '', 'c', 1, 1, '[]', 1, 'timed', 1.0, 0, x'', 0, ?2)",
                params![game, tyres],
            )
            .unwrap();
            conn.last_insert_rowid()
        };
        // Brakes at 600 °C: still above 200 once converted.
        let hot = LAP108.replace("402.5358", "873.15");
        let rally = put("rally", Some(&hot));
        let other = put("acc", Some(LAP108));
        put("rally", None);
        let read = |id: i64| -> String { conn.query_row("SELECT tyres FROM laps WHERE id = ?1", [id], |r| r.get(0)).unwrap() };
        assert_eq!(fix_stored_laps(&conn).unwrap(), 1);
        let once = read(rally);
        assert_eq!(fix_stored_laps(&conn).unwrap(), 0, "idempotent");
        assert_eq!(read(rally), once);
        let s: TyreSummary = serde_json::from_str(&once).unwrap();
        assert!((s.brake_max_c.unwrap()[0] - 600.0).abs() < 0.01);
        assert_eq!(read(other), LAP108, "other games untouched");
    }
}
