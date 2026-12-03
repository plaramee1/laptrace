//! The setup page written by the laptrace CSP app: the player's in-car
//! settings and the full setup as AC's INI text. Layout must match laptrace.lua.

use crate::ac::{f32_at, i32_at};
use serde::Serialize;
use std::collections::BTreeMap;

const TEXT_AT: usize = 112;

#[derive(Clone, Debug, Default, PartialEq, Serialize, serde::Deserialize)]
pub struct InCar {
    /// Front share of braking, 0..1.
    pub brake_bias: f32,
    pub tc: i32,
    pub abs: i32,
    pub engine_brake: i32,
    pub diff_preload: f32,
    pub diff_coast: f32,
    pub diff_power: f32,
    pub fuel_per_lap: f32,
    pub tc_modes: i32,
    pub abs_modes: i32,
    pub engine_brake_count: i32,
    pub fuel: f32,
    /// Collision damage per zone (front, rear, left, right, centre), km/h.
    #[serde(default)]
    pub damage: [f32; 5],
    #[serde(default)]
    pub water_temp_c: f32,
    #[serde(default)]
    pub oil_temp_c: f32,
    #[serde(default)]
    pub gearbox_damage: f32,
    #[serde(default)]
    pub fuel_map: i32,
}

#[derive(Clone, Debug, Default)]
pub struct Setup {
    pub incar: InCar,
    /// Bumped by the CSP app each time the setup text changes.
    #[allow(dead_code)]
    pub text_version: i32,
    pub text: String,
}

pub fn decode(b: &[u8]) -> Option<Setup> {
    let len = (i32_at(b, 4)?.max(0) as usize).min(b.len().saturating_sub(TEXT_AT));
    let text = String::from_utf8_lossy(b.get(TEXT_AT..TEXT_AT + len)?).into_owned();
    Some(Setup {
        incar: InCar {
            brake_bias: f32_at(b, 16)?,
            tc: i32_at(b, 20)?,
            abs: i32_at(b, 24)?,
            engine_brake: i32_at(b, 28)?,
            diff_preload: f32_at(b, 32)?,
            diff_coast: f32_at(b, 36)?,
            diff_power: f32_at(b, 40)?,
            fuel_per_lap: f32_at(b, 44)?,
            tc_modes: i32_at(b, 48)?,
            abs_modes: i32_at(b, 52)?,
            engine_brake_count: i32_at(b, 56)?,
            fuel: f32_at(b, 60)?,
            damage: [f32_at(b, 64)?, f32_at(b, 68)?, f32_at(b, 72)?, f32_at(b, 76)?, f32_at(b, 80)?],
            water_temp_c: f32_at(b, 84)?,
            oil_temp_c: f32_at(b, 88)?,
            gearbox_damage: f32_at(b, 92)?,
            fuel_map: i32_at(b, 96)?,
        },
        text_version: i32_at(b, 8)?,
        text,
    })
}

/// AC setup INI → { "PRESSURE_LF": "26", "CAR.MODEL": "..." }. A section's
/// `VALUE=` becomes the section name; any other key is `SECTION.KEY`.
pub fn parse(text: &str) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    let mut section = String::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with(';') {
            continue;
        }
        if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            section = name.trim().to_string();
            continue;
        }
        if let Some((k, v)) = line.split_once('=') {
            let (k, v) = (k.trim(), v.trim().to_string());
            let key = if k.eq_ignore_ascii_case("VALUE") { section.clone() } else { format!("{section}.{k}") };
            out.insert(key, v);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_ac_setup_ini() {
        let m = parse("[ABS]\nVALUE=4\n\n[CAR]\nMODEL=pagani_zonda_r\n[PRESSURE_LF]\nVALUE=26\n");
        assert_eq!(m.get("ABS").map(String::as_str), Some("4"));
        assert_eq!(m.get("PRESSURE_LF").map(String::as_str), Some("26"));
        assert_eq!(m.get("CAR.MODEL").map(String::as_str), Some("pagani_zonda_r"));
    }

    #[test]
    fn decodes_page() {
        let text = b"[WING_1]\nVALUE=3\n";
        let mut b = vec![0u8; 8192];
        b[4..8].copy_from_slice(&(text.len() as i32).to_le_bytes());
        b[8..12].copy_from_slice(&2i32.to_le_bytes());
        b[16..20].copy_from_slice(&0.58f32.to_le_bytes());
        b[20..24].copy_from_slice(&3i32.to_le_bytes());
        b[TEXT_AT..TEXT_AT + text.len()].copy_from_slice(text);
        let s = decode(&b).unwrap();
        assert_eq!(s.incar.brake_bias, 0.58);
        assert_eq!(s.incar.tc, 3);
        assert_eq!(s.text_version, 2);
        assert_eq!(parse(&s.text).get("WING_1").map(String::as_str), Some("3"));
    }
}
