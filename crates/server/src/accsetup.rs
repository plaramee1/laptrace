//! ACC setup files for the setup assistant (#118).
//!
//! - **Where**: `Documents/Assetto Corsa Competizione/Setups/<carModel>/<track>/
//!   <name>.json` in ACC's Proton prefix (Steam app 805550), or
//!   `LAPTRACE_ACC_SETUPS`. Car and track folders are the shared-memory
//!   `carModel` and `track` strings; an existing folder is matched without
//!   regard to case.
//! - **Base**: ACC publishes no setup over shared memory, so the base is a setup
//!   file already in that folder (the newest by default, or the one picked).
//! - **Format** (ACC 1.9 setup JSON, from the community's published setups and
//!   the setup screen; no ACC setup existed on the game PC to read when this was
//!   written): every value is a whole number of clicks from the car's minimum.
//!   The settings moved here:
//!   - `basicSetup.tyres.tyrePressure[FL, FR, RL, RR]`: 0.1 psi per click,
//!     click 0 = 20.3 psi (GT3/GT4/Cup, dry and wet).
//!   - `advancedSetup.mechanicalBalance.aRBFront` / `aRBRear`: bar clicks.
//!   - `advancedSetup.mechanicalBalance.brakeBias`: 0.2 % per click (on most
//!     cars), higher = more front.
//!   - `advancedSetup.drivetrain.preload`: diff preload, 10 Nm per click.
//! - **Editing**: only the number of each changed value is replaced in the
//!   original text, so key order, spacing and every other value stay byte for
//!   byte; the file keeps its encoding (UTF-8, UTF-8 with BOM or UTF-16 LE).

use std::collections::BTreeMap;
use std::ops::Range;
use std::path::{Path, PathBuf};

/// ACC's Steam app id.
pub const ACC_APP: &str = "805550";
/// Pressure: psi of click 0 and psi per click.
pub const PSI_BASE: f32 = 20.3;
pub const PSI_STEP: f32 = 0.1;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Seg {
    Key(&'static str),
    Idx(usize),
}
use Seg::{Idx, Key};

const MB: Seg = Key("advancedSetup");
const TYRES: [Seg; 3] = [Key("basicSetup"), Key("tyres"), Key("tyrePressure")];

/// The settings laptrace can move, by the assistant's keys.
const PATHS: [(&str, &[Seg]); 8] = [
    ("FRONT_BIAS", &[MB, Key("mechanicalBalance"), Key("brakeBias")]),
    ("ARB_FRONT", &[MB, Key("mechanicalBalance"), Key("aRBFront")]),
    ("ARB_REAR", &[MB, Key("mechanicalBalance"), Key("aRBRear")]),
    ("DIFF_PRELOAD", &[MB, Key("drivetrain"), Key("preload")]),
    ("PRESSURE_LF", &[TYRES[0], TYRES[1], TYRES[2], Idx(0)]),
    ("PRESSURE_RF", &[TYRES[0], TYRES[1], TYRES[2], Idx(1)]),
    ("PRESSURE_LR", &[TYRES[0], TYRES[1], TYRES[2], Idx(2)]),
    ("PRESSURE_RR", &[TYRES[0], TYRES[1], TYRES[2], Idx(3)]),
];

/// "26.5 psi" for a pressure click.
pub fn psi_text(click: i64) -> String {
    format!("{:.1} psi", PSI_BASE + click as f32 * PSI_STEP)
}

// ---------------------------------------------------------------- encoding

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Enc {
    Utf8,
    Utf8Bom,
    Utf16Le,
}

pub fn decode(b: &[u8]) -> Option<(String, Enc)> {
    if let Some(rest) = b.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        return Some((String::from_utf8(rest.to_vec()).ok()?, Enc::Utf8Bom));
    }
    if let Some(rest) = b.strip_prefix(&[0xFF, 0xFE]) {
        if rest.len() % 2 != 0 {
            return None;
        }
        let units: Vec<u16> = rest.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect();
        return Some((String::from_utf16(&units).ok()?, Enc::Utf16Le));
    }
    Some((String::from_utf8(b.to_vec()).ok()?, Enc::Utf8))
}

pub fn encode(s: &str, enc: Enc) -> Vec<u8> {
    match enc {
        Enc::Utf8 => s.as_bytes().to_vec(),
        Enc::Utf8Bom => [&[0xEF, 0xBB, 0xBF][..], s.as_bytes()].concat(),
        Enc::Utf16Le => [0xFF, 0xFE].into_iter().chain(s.encode_utf16().flat_map(u16::to_le_bytes)).collect(),
    }
}

// ---------------------------------------------------------------- JSON spans

struct Scan<'a> {
    b: &'a [u8],
}

impl Scan<'_> {
    fn ws(&self, mut i: usize) -> usize {
        while i < self.b.len() && self.b[i].is_ascii_whitespace() {
            i += 1;
        }
        i
    }

    /// The end of the string starting at `i` (on its opening quote).
    fn string_end(&self, i: usize) -> Option<usize> {
        let mut j = i + 1;
        while j < self.b.len() {
            match self.b[j] {
                b'\\' => j += 2,
                b'"' => return Some(j + 1),
                _ => j += 1,
            }
        }
        None
    }

    /// The end of the value starting at `i`.
    fn value_end(&self, i: usize) -> Option<usize> {
        match *self.b.get(i)? {
            b'"' => self.string_end(i),
            b'{' | b'[' => {
                let mut depth = 0usize;
                let mut j = i;
                while j < self.b.len() {
                    match self.b[j] {
                        b'"' => {
                            j = self.string_end(j)?;
                            continue;
                        }
                        b'{' | b'[' => depth += 1,
                        b'}' | b']' => {
                            depth -= 1;
                            if depth == 0 {
                                return Some(j + 1);
                            }
                        }
                        _ => {}
                    }
                    j += 1;
                }
                None
            }
            _ => {
                let mut j = i;
                while j < self.b.len() && !matches!(self.b[j], b',' | b'}' | b']') && !self.b[j].is_ascii_whitespace() {
                    j += 1;
                }
                (j > i).then_some(j)
            }
        }
    }

    /// The byte range of the value at `path`, starting from the value at `i`.
    fn find(&self, i: usize, path: &[Seg]) -> Option<Range<usize>> {
        let i = self.ws(i);
        let Some((seg, rest)) = path.split_first() else { return Some(i..self.value_end(i)?) };
        let (open, close) = match seg {
            Key(_) => (b'{', b'}'),
            Idx(_) => (b'[', b']'),
        };
        if *self.b.get(i)? != open {
            return None;
        }
        let mut j = self.ws(i + 1);
        let mut n = 0usize;
        while *self.b.get(j)? != close {
            let at = match seg {
                Key(want) => {
                    let end = self.string_end(j)?;
                    let key = &self.b[j + 1..end - 1];
                    j = self.ws(end);
                    if *self.b.get(j)? != b':' {
                        return None;
                    }
                    j = self.ws(j + 1);
                    key == want.as_bytes()
                }
                Idx(want) => n == *want,
            };
            if at {
                return self.find(j, rest);
            }
            j = self.ws(self.value_end(j)?);
            n += 1;
            match *self.b.get(j)? {
                b',' => j = self.ws(j + 1),
                c if c == close => {}
                _ => return None,
            }
        }
        None
    }
}

fn span(text: &str, path: &[Seg]) -> Option<Range<usize>> {
    Scan { b: text.as_bytes() }.find(0, path)
}

/// The movable settings of an ACC setup, as the assistant's keys → whole
/// numbers; None when the text is not JSON.
pub fn values(text: &str) -> Option<BTreeMap<String, String>> {
    serde_json::from_str::<serde_json::Value>(text).ok()?;
    let mut out = BTreeMap::new();
    for (key, path) in PATHS {
        if let Some(r) = span(text, path) {
            if text[r.clone()].parse::<i64>().is_ok() {
                out.insert(key.to_string(), text[r].to_string());
            }
        }
    }
    Some(out)
}

/// The setup text with each (key, new value) written in; None if a key is not
/// in the file or the result would not be JSON.
pub fn apply(text: &str, changes: &[(&str, i64)]) -> Option<String> {
    let mut edits: Vec<(Range<usize>, String)> = Vec::new();
    for (key, to) in changes {
        let path = PATHS.iter().find(|(k, _)| k == key)?.1;
        let r = span(text, path)?;
        text[r.clone()].parse::<i64>().ok()?;
        edits.push((r, to.to_string()));
    }
    edits.sort_by_key(|(r, _)| std::cmp::Reverse(r.start));
    let mut out = text.to_string();
    for (r, v) in edits {
        out.replace_range(r, &v);
    }
    serde_json::from_str::<serde_json::Value>(&out).ok()?;
    Some(out)
}

// ---------------------------------------------------------------- folders

/// ACC's setups folder: `LAPTRACE_ACC_SETUPS` if set, else ACC's Proton prefix.
pub fn setups_root() -> Option<PathBuf> {
    crate::setupwrite::steam_documents("LAPTRACE_ACC_SETUPS", ACC_APP, "Assetto Corsa Competizione/Setups")
}

/// `dir/name`, or an existing entry of `dir` that differs only in case.
pub fn child_ci(dir: &Path, name: &str) -> PathBuf {
    let exact = dir.join(name);
    if exact.exists() {
        return exact;
    }
    std::fs::read_dir(dir)
        .ok()
        .and_then(|d| d.filter_map(|e| e.ok()).map(|e| e.file_name()).find(|n| n.to_str().is_some_and(|s| s.eq_ignore_ascii_case(name))))
        .map(|n| dir.join(n))
        .unwrap_or(exact)
}

/// The `.json` setups in a folder, newest first, with their times (unix ms).
pub fn setups_in(dir: &Path) -> Vec<(String, i64)> {
    let mut v: Vec<(String, i64)> = std::fs::read_dir(dir)
        .map(|d| {
            d.filter_map(|e| {
                let e = e.ok()?;
                let name = e.file_name().into_string().ok()?;
                let meta = e.metadata().ok()?;
                let ms = meta.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_millis() as i64;
                (meta.is_file() && name.to_ascii_lowercase().ends_with(".json")).then_some((name, ms))
            })
            .collect()
        })
        .unwrap_or_default();
    v.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    v
}

/// A base setup read from the folder: its text (decoded), encoding and time.
pub struct Base {
    pub file: String,
    pub at: i64,
    pub text: String,
    pub enc: Enc,
}

/// The base named `want` (a plain file name in `dir`), or the newest one the
/// player saved (a laptrace one only if there is no other: the findings come
/// from laps driven on the player's setup, so building on laptrace's own
/// output would apply the same advice twice).
pub fn read_base(dir: &Path, want: Option<&str>) -> Option<Base> {
    let all = setups_in(dir);
    let (file, at) = match want {
        Some(w) => all.into_iter().find(|(n, _)| n == w)?,
        None => {
            let mine = all.iter().find(|(n, _)| !n.starts_with(crate::setupwrite::PREFIX)).cloned();
            mine.or_else(|| all.into_iter().next())?
        }
    };
    let (text, enc) = decode(&std::fs::read(dir.join(&file)).ok()?)?;
    Some(Base { file, at, text, enc })
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// A Porsche 992 GT3 R setup in ACC 1.9's layout (shape of a setup saved
    /// from the game's setup screen; values illustrative).
    pub const P992_MONZA: &str = r#"{
    "carName": "porsche_992_gt3_r",
    "basicSetup": {
        "tyres": {
            "tyreCompound": 0,
            "tyrePressure": [ 60, 59, 57, 57 ]
        },
        "alignment": {
            "staticCamber": [ 11, 11, 7, 7 ],
            "toe": [ 34, 34, 46, 46 ],
            "casterLF": 18,
            "casterRF": 18,
            "steerRatio": 3,
            "toeOutLinear": [ 0, 0, 0, 0 ]
        },
        "electronics": {
            "tC1": 4,
            "tC2": 0,
            "abs": 3,
            "eCUMap": 0,
            "fuelMix": 0,
            "telemetryLaps": 0
        },
        "strategy": {
            "fuel": 60,
            "nPitStops": 0,
            "tyreSet": 0,
            "frontBrakePadCompound": 1,
            "rearBrakePadCompound": 1,
            "pitStrategy": [],
            "fuelPerLap": 3.1
        }
    },
    "advancedSetup": {
        "mechanicalBalance": {
            "aRBFront": 4,
            "aRBRear": 3,
            "wheelRate": [ 2, 2, 3, 3 ],
            "bumpStopRateUp": [ 8, 8, 6, 6 ],
            "bumpStopRateDn": [ 6, 6, 4, 4 ],
            "bumpStopWindow": [ 25, 25, 34, 34 ],
            "brakeTorque": 20,
            "brakeBias": 22
        },
        "dampers": {
            "bumpSlow": [ 12, 12, 10, 10 ],
            "bumpFast": [ 8, 8, 6, 6 ],
            "reboundSlow": [ 14, 14, 12, 12 ],
            "reboundFast": [ 8, 8, 8, 8 ]
        },
        "aeroBalance": {
            "rideHeight": [ 4, 13, 4, 13 ],
            "rodLength": [ -9, -9, -14, -14 ],
            "splitter": 0,
            "rearWing": 3,
            "brakeDuct": [ 2, 3 ]
        },
        "drivetrain": {
            "preload": 12
        }
    },
    "trackBaseName": "monza"
}
"#;

    #[test]
    fn reads_the_movable_settings() {
        let v = values(P992_MONZA).unwrap();
        let get = |k: &str| v.get(k).map(String::as_str);
        assert_eq!((get("ARB_FRONT"), get("ARB_REAR"), get("FRONT_BIAS"), get("DIFF_PRELOAD")), (Some("4"), Some("3"), Some("22"), Some("12")));
        assert_eq!((get("PRESSURE_LF"), get("PRESSURE_RF"), get("PRESSURE_LR"), get("PRESSURE_RR")), (Some("60"), Some("59"), Some("57"), Some("57")));
        assert_eq!(v.len(), 8);
        assert!(values("not json").is_none());
        // A key named like a wanted one inside a string or another object is not taken.
        assert_eq!(values(r#"{"x": {"aRBFront": 9}, "advancedSetup": {"note": "aRBFront", "mechanicalBalance": {"aRBFront": 2}}}"#).unwrap().get("ARB_FRONT").map(String::as_str), Some("2"));
    }

    #[test]
    fn apply_changes_only_those_numbers() {
        let out = apply(P992_MONZA, &[("ARB_FRONT", 3), ("PRESSURE_LF", 49), ("PRESSURE_RR", 60)]).unwrap();
        assert!(out.contains("\"aRBFront\": 3,") && out.contains("\"tyrePressure\": [ 49, 59, 57, 60 ]"));
        let diff: Vec<(&str, &str)> = P992_MONZA.lines().zip(out.lines()).filter(|(a, b)| a != b).collect();
        assert_eq!(diff.len(), 2, "{diff:?}");
        assert_eq!(out.len(), P992_MONZA.len());
        assert!(apply(P992_MONZA, &[("CAMBER_LF", 1)]).is_none());
        assert!(apply(r#"{"advancedSetup": {"mechanicalBalance": {"aRBFront": "x"}}}"#, &[("ARB_FRONT", 1)]).is_none());
    }

    #[test]
    fn keeps_the_file_encoding() {
        for enc in [Enc::Utf8, Enc::Utf8Bom, Enc::Utf16Le] {
            let bytes = encode(P992_MONZA, enc);
            let (text, got) = decode(&bytes).unwrap();
            assert_eq!((text.as_str(), got), (P992_MONZA, enc));
        }
        assert_eq!(&encode("{}", Enc::Utf16Le), &[0xFF, 0xFE, b'{', 0, b'}', 0]);
    }

    #[test]
    fn pressure_clicks_in_psi() {
        assert_eq!(psi_text(0), "20.3 psi");
        assert_eq!(psi_text(60), "26.3 psi");
    }

    #[test]
    #[cfg_attr(windows, ignore = "Linux test fixture: case-sensitive folder fixture (#256)")]
    fn finds_folders_without_regard_to_case_and_newest_base() {
        let root = std::env::temp_dir().join(format!("laptrace-accsetup-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let dir = root.join("porsche_992_gt3_r/Monza");
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(child_ci(&root.join("porsche_992_gt3_r"), "monza"), dir);
        assert_eq!(child_ci(&root, "audi_r8_lms_evo_ii"), root.join("audi_r8_lms_evo_ii"));
        std::fs::write(dir.join("old.json"), P992_MONZA).unwrap();
        std::fs::write(dir.join("notes.txt"), "x").unwrap();
        let t = std::time::SystemTime::now() - std::time::Duration::from_secs(3600);
        std::fs::File::options().write(true).open(dir.join("old.json")).unwrap().set_modified(t).unwrap();
        std::fs::write(dir.join("race.json"), encode(P992_MONZA, Enc::Utf16Le)).unwrap();
        assert_eq!(setups_in(&dir).iter().map(|s| s.0.as_str()).collect::<Vec<_>>(), vec!["race.json", "old.json"]);
        let b = read_base(&dir, None).unwrap();
        assert_eq!((b.file.as_str(), b.enc, b.text.as_str()), ("race.json", Enc::Utf16Le, P992_MONZA));
        assert_eq!(read_base(&dir, Some("old.json")).unwrap().enc, Enc::Utf8);
        assert!(read_base(&dir, Some("../x.json")).is_none());
        // laptrace's own newer file is not the default base, but can be picked.
        std::fs::write(dir.join("laptrace – pressures.json"), P992_MONZA).unwrap();
        assert_eq!(setups_in(&dir)[0].0, "laptrace – pressures.json");
        assert_eq!(read_base(&dir, None).unwrap().file, "race.json");
        assert!(read_base(&dir, Some("laptrace – pressures.json")).is_some());
        std::fs::remove_dir_all(&root).unwrap();
    }
}
