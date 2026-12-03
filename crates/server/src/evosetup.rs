//! AC EVO saved car setups (#119), read-only.
//!
//! EVO keeps a saved setup as `Saved Games/ACE/Car Setups/<car>/<track>/<name>.carsetup`
//! (path from community setup sites; the `.carsetup` extension and the
//! per-car-and-track preset list are confirmed in the game executable). EVO's
//! other save files (`*.assistpresetsave`, `*.gamemodesave`) are bare protobuf
//! with no header, so a `.carsetup` is expected to be a bare `CarSetupData`
//! message. Its schema comes from the descriptor `CarSetup.proto` embedded in
//! `AssettoCorsaEVO.exe`; see docs/evo-setups.md. Until a real file has been
//! saved and checked, the decoder below is the best guess: it returns every
//! field by name, keeps anything it does not know as `?<number>`, and the
//! session page is not wired to it yet.
//!
//! `GET /api/evo/setups` lists every `.carsetup` with its decoded values.

use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::get;
use axum::{Json, Router};
use serde::Serialize;
use std::path::Path;

/// Field types of the messages in EVO's `CarSetup.proto`.
#[derive(Clone, Copy)]
enum Ty {
    F32,
    I32,
    Bool,
    Str,
    Msg(&'static [(u32, &'static str, Ty)]),
}

const DAMPER: &[(u32, &str, Ty)] = &[(1, "slow_bump", Ty::F32), (2, "fast_bump", Ty::F32), (3, "slow_rebound", Ty::F32), (4, "fast_rebound", Ty::F32)];
const BUMP_STOP: &[(u32, &str, Ty)] = &[(1, "range", Ty::F32), (2, "rate", Ty::F32)];
const SUSPENSION: &[(u32, &str, Ty)] = &[
    (1, "wheel_rate", Ty::F32),
    (2, "bump_stop_up", Ty::Msg(BUMP_STOP)),
    (3, "bump_stop_down", Ty::Msg(BUMP_STOP)),
    (4, "helper_rate", Ty::F32),
    (5, "helper_range", Ty::F32),
];
const BRAKES: &[(u32, &str, Ty)] = &[(1, "front_bias", Ty::F32), (2, "torque_multiplier", Ty::F32), (3, "brake_ducts", Ty::F32)];
const DIFF: &[(u32, &str, Ty)] = &[
    (1, "power", Ty::F32),
    (2, "coast", Ty::F32),
    (3, "preload", Ty::F32),
    (4, "friction_faces", Ty::F32),
    (5, "power_ramp_deg", Ty::F32),
    (6, "coast_ramp_deg", Ty::F32),
];
const ELECTRONICS: &[(u32, &str, Ty)] = &[
    (1, "tc1", Ty::F32),
    (2, "tc2", Ty::F32),
    (3, "abs", Ty::F32),
    (4, "engine_map", Ty::F32),
    (5, "telemetry_laps_to_record", Ty::F32),
    (6, "esc", Ty::F32),
    (7, "turbo_boost_lv", Ty::F32),
    (8, "ers_deployment_map", Ty::F32),
    (9, "ers_recharge_lv", Ty::F32),
    (10, "ers_heat_charging", Ty::F32),
    (11, "ebb", Ty::F32),
];
const AERO: &[(u32, &str, Ty)] = &[
    (1, "collar_positions_mm", Ty::F32),
    (2, "front_target_height", Ty::F32),
    (3, "rear_target_height", Ty::F32),
    (4, "front_wing_angle", Ty::F32),
    (5, "rear_wing_angle", Ty::F32),
];
const BALANCE: &[(u32, &str, Ty)] = &[(1, "arbs", Ty::F32), (2, "steer_ratio", Ty::F32), (3, "brakes", Ty::Msg(BRAKES)), (4, "differential", Ty::Msg(DIFF))];
const ALIGNMENT: &[(u32, &str, Ty)] = &[
    (1, "pressure", Ty::F32),
    (2, "camber", Ty::F32),
    (3, "toe", Ty::F32),
    (4, "caster", Ty::F32),
    (5, "static_camber", Ty::F32),
    (6, "toe_out_linear", Ty::F32),
    (7, "compound", Ty::F32),
];
/// Repeated fields, named with an index.
const REPEATED: &[&str] = &["arbs", "brake_ducts", "collar_positions_mm", "suspensions", "dampers", "alignments"];
const FUEL: &[(u32, &str, Ty)] = &[(1, "fuel", Ty::F32)];
/// `CarSetupData`, the top-level message.
const SETUP: &[(u32, &str, Ty)] = &[
    (1, "mechanical_balance", Ty::Msg(BALANCE)),
    (2, "suspensions", Ty::Msg(SUSPENSION)),
    (3, "dampers", Ty::Msg(DAMPER)),
    (4, "alignments", Ty::Msg(ALIGNMENT)),
    (5, "electronics", Ty::Msg(ELECTRONICS)),
    (6, "aero", Ty::Msg(AERO)),
    (7, "fuel_strategy", Ty::Msg(FUEL)),
    (9, "final_state_name", Ty::Str),
    (10, "version", Ty::I32),
    (11, "is_setup_shared", Ty::Bool),
];

#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct Value {
    /// Dotted path, e.g. `dampers[2].slow_bump`, `mechanical_balance.arbs[0]`.
    pub name: String,
    pub value: serde_json::Value,
}

fn varint(b: &[u8], i: &mut usize) -> Option<u64> {
    let mut r = 0u64;
    for shift in (0..64).step_by(7) {
        let c = *b.get(*i)?;
        *i += 1;
        r |= u64::from(c & 0x7f) << shift;
        if c < 0x80 {
            return Some(r);
        }
    }
    None
}

/// One wire-level field: number, wire type, and its payload.
enum Wire<'a> {
    Varint(u64),
    Fixed32([u8; 4]),
    Fixed64([u8; 8]),
    Bytes(&'a [u8]),
}

fn fields(b: &[u8]) -> Option<Vec<(u32, Wire<'_>)>> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        let tag = varint(b, &mut i)?;
        let (num, wt) = ((tag >> 3) as u32, tag & 7);
        if num == 0 {
            return None;
        }
        let w = match wt {
            0 => Wire::Varint(varint(b, &mut i)?),
            1 => {
                let v = b.get(i..i + 8)?.try_into().ok()?;
                i += 8;
                Wire::Fixed64(v)
            }
            2 => {
                let n = usize::try_from(varint(b, &mut i)?).ok()?;
                let v = b.get(i..i.checked_add(n)?)?;
                i += n;
                Wire::Bytes(v)
            }
            5 => {
                let v = b.get(i..i + 4)?.try_into().ok()?;
                i += 4;
                Wire::Fixed32(v)
            }
            _ => return None,
        };
        out.push((num, w));
    }
    Some(out)
}

fn f32_json(v: f32) -> serde_json::Value {
    // f32 -> f64 shows 0.1 as 0.10000000149; round to what the game shows.
    let r = (f64::from(v) * 1e5).round() / 1e5;
    serde_json::Number::from_f64(r).map(serde_json::Value::Number).unwrap_or(serde_json::Value::Null)
}

fn decode_into(b: &[u8], schema: &[(u32, &str, Ty)], prefix: &str, out: &mut Vec<Value>) -> Option<()> {
    let fs = fields(b)?;
    // Repeated fields get an index; count occurrences first so a single
    // occurrence of a repeated message is still indexed like its siblings.
    let mut seen: std::collections::HashMap<u32, usize> = Default::default();
    for (num, w) in fs {
        let def = schema.iter().find(|(n, _, _)| *n == num);
        let Some(&(_, fname, ty)) = def else {
            let raw = match w {
                Wire::Varint(v) => serde_json::json!(v),
                Wire::Fixed32(v) => f32_json(f32::from_le_bytes(v)),
                Wire::Fixed64(v) => serde_json::json!(f64::from_le_bytes(v)),
                Wire::Bytes(v) => serde_json::json!(format!("{} bytes", v.len())),
            };
            out.push(Value { name: format!("{prefix}?{num}"), value: raw });
            continue;
        };
        let k = seen.entry(num).or_default();
        let idx = *k;
        *k += 1;
        let repeated = REPEATED.contains(&fname);
        let path = |i: usize| if repeated { format!("{prefix}{fname}[{i}]") } else { format!("{prefix}{fname}") };
        match (ty, w) {
            (Ty::F32, Wire::Fixed32(v)) => out.push(Value { name: path(idx), value: f32_json(f32::from_le_bytes(v)) }),
            // Packed repeated floats (proto3 default).
            (Ty::F32, Wire::Bytes(v)) if v.len() % 4 == 0 => {
                for (j, c) in v.chunks_exact(4).enumerate() {
                    out.push(Value { name: path(j), value: f32_json(f32::from_le_bytes(c.try_into().ok()?)) });
                }
            }
            (Ty::I32, Wire::Varint(v)) => out.push(Value { name: path(idx), value: serde_json::json!(v as i64 as i32) }),
            (Ty::Bool, Wire::Varint(v)) => out.push(Value { name: path(idx), value: serde_json::json!(v != 0) }),
            (Ty::Str, Wire::Bytes(v)) => out.push(Value { name: path(idx), value: serde_json::json!(String::from_utf8_lossy(v)) }),
            (Ty::Msg(sub), Wire::Bytes(v)) => {
                let p = if repeated { format!("{prefix}{fname}[{idx}].") } else { format!("{prefix}{fname}.") };
                decode_into(v, sub, &p, out)?;
            }
            _ => return None,
        }
    }
    Some(())
}

/// Decode a `CarSetupData` message. `None` when the bytes are not valid
/// protobuf for this schema (a wrong guess about the file format).
pub fn decode(b: &[u8]) -> Option<Vec<Value>> {
    let mut out = Vec::new();
    decode_into(b, SETUP, "", &mut out)?;
    // A file that decodes to nothing we know is not a setup.
    if out.iter().all(|v| v.name.contains('?')) {
        return None;
    }
    Some(out)
}

#[derive(Serialize, Debug)]
pub struct SavedSetup {
    pub car: String,
    pub track: String,
    pub name: String,
    pub path: String,
    pub bytes: u64,
    pub modified: u64,
    /// Decoded values; empty with `error` set when the file did not decode.
    pub values: Vec<Value>,
    pub error: Option<String>,
}

#[derive(Serialize, Debug)]
pub struct Setups {
    pub folder: String,
    pub exists: bool,
    pub setups: Vec<SavedSetup>,
}

/// Every `.carsetup` under `<saved>/Car Setups`, at any depth up to car/track.
pub fn scan(saved: &Path) -> Setups {
    let root = saved.join("Car Setups");
    let mut setups = Vec::new();
    let mut stack = vec![(root.clone(), 0)];
    while let Some((dir, depth)) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                if depth < 3 {
                    stack.push((p, depth + 1));
                }
                continue;
            }
            if p.extension().and_then(|x| x.to_str()) != Some("carsetup") {
                continue;
            }
            let rel: Vec<String> = p.strip_prefix(&root).unwrap_or(&p).iter().map(|c| c.to_string_lossy().into_owned()).collect();
            let (car, track) = match rel.len() {
                n if n >= 3 => (rel[0].clone(), rel[1].clone()),
                2 => (rel[0].clone(), String::new()),
                _ => (String::new(), String::new()),
            };
            let meta = e.metadata().ok();
            let modified = meta
                .as_ref()
                .and_then(|m| m.modified().ok())
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map_or(0, |d| d.as_secs());
            let (values, error) = match std::fs::read(&p) {
                Ok(b) => match decode(&b) {
                    Some(v) => (v, None),
                    None => (Vec::new(), Some(format!("not a CarSetupData message ({} bytes)", b.len()))),
                },
                Err(err) => (Vec::new(), Some(err.to_string())),
            };
            setups.push(SavedSetup {
                car,
                track,
                name: p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default(),
                path: p.to_string_lossy().into_owned(),
                bytes: meta.map_or(0, |m| m.len()),
                modified,
                values,
                error,
            });
        }
    }
    setups.sort_by(|a, b| b.modified.cmp(&a.modified));
    Setups { folder: root.to_string_lossy().into_owned(), exists: root.is_dir(), setups }
}

pub fn routes() -> Router<crate::Shared> {
    Router::new().route("/api/evo/setups", get(setups_http))
}

async fn setups_http(State(_): State<crate::Shared>) -> Result<Json<Setups>, StatusCode> {
    tokio::task::spawn_blocking(|| Json(scan(&crate::evomods::Paths::from_env().saved)))
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tag(num: u32, wt: u8) -> Vec<u8> {
        let mut v = Vec::new();
        let mut t = u64::from(num) << 3 | u64::from(wt);
        loop {
            let c = (t & 0x7f) as u8;
            t >>= 7;
            if t == 0 {
                v.push(c);
                return v;
            }
            v.push(c | 0x80);
        }
    }
    fn f(num: u32, x: f32) -> Vec<u8> {
        [tag(num, 5), x.to_le_bytes().to_vec()].concat()
    }
    fn msg(num: u32, body: Vec<u8>) -> Vec<u8> {
        [tag(num, 2), vec![body.len() as u8], body].concat()
    }
    fn get<'a>(v: &'a [Value], name: &str) -> &'a serde_json::Value {
        &v.iter().find(|x| x.name == name).unwrap_or_else(|| panic!("no {name} in {v:?}")).value
    }

    #[test]
    fn decodes_a_setup() {
        let packed_arbs = [tag(1, 2), vec![8], 3f32.to_le_bytes().to_vec(), 5f32.to_le_bytes().to_vec()].concat();
        let balance = [packed_arbs, f(2, 13.5), msg(3, [f(1, 0.556), f(2, 1.0)].concat()), msg(4, [f(1, 0.4), f(3, 80.0)].concat())].concat();
        let b = [
            msg(1, balance),
            msg(3, f(1, 4.0)),
            msg(3, f(1, 6.0)),
            msg(4, [f(1, 26.5), f(2, -3.2)].concat()),
            msg(5, [f(1, 3.0), f(3, 2.0)].concat()),
            msg(6, f(5, 7.0)),
            msg(7, f(1, 30.0)),
            [tag(10, 0), vec![2]].concat(),
            [tag(12, 0), vec![9]].concat(),
        ]
        .concat();
        let v = decode(&b).unwrap();
        assert_eq!(get(&v, "mechanical_balance.arbs[0]"), &serde_json::json!(3.0));
        assert_eq!(get(&v, "mechanical_balance.arbs[1]"), &serde_json::json!(5.0));
        assert_eq!(get(&v, "mechanical_balance.steer_ratio"), &serde_json::json!(13.5));
        assert_eq!(get(&v, "mechanical_balance.brakes.front_bias"), &serde_json::json!(0.556));
        assert_eq!(get(&v, "mechanical_balance.differential.preload"), &serde_json::json!(80.0));
        assert_eq!(get(&v, "dampers[0].slow_bump"), &serde_json::json!(4.0));
        assert_eq!(get(&v, "dampers[1].slow_bump"), &serde_json::json!(6.0));
        assert_eq!(get(&v, "alignments[0].camber"), &serde_json::json!(-3.2));
        assert_eq!(get(&v, "electronics.abs"), &serde_json::json!(2.0));
        assert_eq!(get(&v, "aero.rear_wing_angle"), &serde_json::json!(7.0));
        assert_eq!(get(&v, "fuel_strategy.fuel"), &serde_json::json!(30.0));
        assert_eq!(get(&v, "version"), &serde_json::json!(2));
        assert_eq!(get(&v, "?12"), &serde_json::json!(9));
    }

    #[test]
    fn rejects_non_setup_bytes() {
        assert!(decode(b"<?xml version=\"1.0\"?>").is_none());
        assert!(decode(&[]).is_none());
        // Valid protobuf, but no field this schema knows.
        assert!(decode(&[tag(40, 0), vec![1]].concat()).is_none());
    }

    #[test]
    fn scans_car_and_track_folders() {
        let dir = std::env::temp_dir().join(format!("laptrace-evosetup-{}", std::process::id()));
        let t = dir.join("Car Setups/ks_ferrari_296_gt3/kyalami");
        std::fs::create_dir_all(&t).unwrap();
        std::fs::write(t.join("quali.carsetup"), msg(7, f(1, 42.0))).unwrap();
        std::fs::write(t.join("junk.carsetup"), b"\xff\xff").unwrap();
        std::fs::write(t.join("notes.txt"), b"x").unwrap();
        let s = scan(&dir);
        std::fs::remove_dir_all(&dir).ok();
        assert!(s.exists);
        assert_eq!(s.setups.len(), 2);
        let q = s.setups.iter().find(|x| x.name == "quali").unwrap();
        assert_eq!((q.car.as_str(), q.track.as_str()), ("ks_ferrari_296_gt3", "kyalami"));
        assert_eq!(get(&q.values, "fuel_strategy.fuel"), &serde_json::json!(42.0));
        assert!(s.setups.iter().find(|x| x.name == "junk").unwrap().error.is_some());
    }

    #[test]
    fn missing_folder_is_empty() {
        let s = scan(Path::new("/nonexistent/laptrace"));
        assert!(!s.exists);
        assert!(s.setups.is_empty());
    }
}
