//! Setup suggestions from the simulated car (#248).
//!
//! `ml/laptrace_ml/setupsweep.py` sweeps the setup parts the sim3 car models
//! (brake bias, mechanical balance, downforce, tyre grip) per car and track on a
//! GPU and writes one JSON file per combo into the sweep folder:
//! `LAPTRACE_SETUPSIM_DIR`, else `setupsim/` in the ML models folder
//! (`LAPTRACE_ML_MODELS`, default ~/laptrace-ml/models, as mlproc.rs). This
//! module only reads those files:
//!
//! * `GET /api/setupsim` lists the sweeps (car, track, when, the nominal lap,
//!   how many suggestions);
//! * `GET /api/setupsim/one?game&track&layout&car` returns one sweep as written.
//!
//! Nothing here writes a setup or a file; a suggestion goes into the game only
//! through the setup assistant's "Save as a new setup" or by hand.

use axum::extract::Query;
use axum::http::StatusCode;
use axum::routing::get;
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::{Path, PathBuf};

/// Sweep files larger than this are not read (a sweep is ~20 kB).
const MAX_BYTES: u64 = 4 << 20;

pub fn dir() -> PathBuf {
    if let Some(d) = std::env::var_os("LAPTRACE_SETUPSIM_DIR").filter(|v| !v.is_empty()) {
        return PathBuf::from(d);
    }
    let models = std::env::var_os("LAPTRACE_ML_MODELS")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default().join("laptrace-ml/models"));
    models.join("setupsim")
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Summary {
    pub game: String,
    pub track: String,
    pub layout: String,
    pub car: String,
    /// Unix ms the sweep finished.
    pub generated: i64,
    /// The policy's lap in the nominal car, s (None = it did not finish).
    pub base_lap_s: Option<f64>,
    pub suggestions: usize,
}

#[derive(Debug, Deserialize)]
pub struct Combo {
    pub game: String,
    pub track: String,
    #[serde(default)]
    pub layout: String,
    pub car: String,
}

fn s(v: &Value, k: &str) -> Option<String> {
    v.get(k)?.as_str().map(str::to_owned)
}

/// A file's sweep, if it is one (the four combo keys and a variants list).
pub fn parse(text: &str) -> Option<(Summary, Value)> {
    let v: Value = serde_json::from_str(text).ok()?;
    v.get("variants")?.as_array()?;
    let sum = Summary {
        game: s(&v, "game")?,
        track: s(&v, "track")?,
        layout: s(&v, "layout").unwrap_or_default(),
        car: s(&v, "car")?,
        generated: v.get("generated").and_then(Value::as_i64).unwrap_or(0),
        base_lap_s: v.pointer("/base/lap_s").and_then(Value::as_f64),
        suggestions: v.get("suggestions").and_then(Value::as_array).map_or(0, Vec::len),
    };
    Some((sum, v))
}

/// Every sweep in `dir`, newest first; for a combo swept twice, the newest only.
pub fn load_all(dir: &Path) -> Vec<(Summary, Value)> {
    let Ok(rd) = std::fs::read_dir(dir) else { return vec![] };
    let mut out: Vec<(Summary, Value)> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .filter(|p| std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.len() <= MAX_BYTES))
        .filter_map(|p| std::fs::read_to_string(p).ok())
        .filter_map(|t| parse(&t))
        .collect();
    out.sort_by(|a, b| b.0.generated.cmp(&a.0.generated).then_with(|| a.0.track.cmp(&b.0.track)));
    let mut seen = std::collections::HashSet::new();
    out.retain(|(s, _)| seen.insert((s.game.clone(), s.track.clone(), s.layout.clone(), s.car.clone())));
    out
}

pub fn find(dir: &Path, c: &Combo) -> Option<Value> {
    load_all(dir)
        .into_iter()
        .find(|(s, _)| s.game == c.game && s.track == c.track && s.layout == c.layout && s.car == c.car)
        .map(|(_, v)| v)
}

#[derive(Serialize)]
struct List {
    dir: String,
    sweeps: Vec<Summary>,
}

async fn list_http() -> Result<Json<List>, StatusCode> {
    let d = dir();
    tokio::task::spawn_blocking(move || {
        Json(List { sweeps: load_all(&d).into_iter().map(|(s, _)| s).collect(), dir: d.display().to_string() })
    })
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)
}

async fn one_http(Query(c): Query<Combo>) -> Result<Json<Value>, StatusCode> {
    let d = dir();
    tokio::task::spawn_blocking(move || find(&d, &c))
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
        .map(Json)
        .ok_or(StatusCode::NOT_FOUND)
}

pub fn routes() -> Router<crate::Shared> {
    Router::new().route("/api/setupsim", get(list_http)).route("/api/setupsim/one", get(one_http))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sweep(track: &str, generated: i64, lap: Option<f64>, n_sugg: usize) -> String {
        serde_json::json!({
            "game": "evo", "track": track, "layout": "GP", "car": "Ferrari 296 GT3", "generated": generated,
            "base": { "lap_s": lap },
            "variants": [{ "knob": "brake_bias", "step": 2 }],
            "suggestions": vec![serde_json::json!({ "knob": "brake_bias" }); n_sugg],
        })
        .to_string()
    }

    fn tmp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("laptrace-setupsim-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn parses_a_sweep() {
        let (s, v) = parse(&sweep("Kyalami", 5, Some(120.5), 2)).unwrap();
        assert_eq!(s.track, "Kyalami");
        assert_eq!(s.layout, "GP");
        assert_eq!(s.base_lap_s, Some(120.5));
        assert_eq!(s.suggestions, 2);
        assert!(v.get("variants").is_some());
    }

    #[test]
    fn a_dnf_base_and_no_layout() {
        let t = r#"{"game":"ac","track":"t","car":"c","base":{"lap_s":null},"variants":[]}"#;
        let (s, _) = parse(t).unwrap();
        assert_eq!((s.layout.as_str(), s.base_lap_s, s.suggestions, s.generated), ("", None, 0, 0));
    }

    #[test]
    fn not_a_sweep() {
        assert!(parse("{").is_none());
        assert!(parse(r#"{"game":"ac","track":"t","car":"c"}"#).is_none()); // no variants
        assert!(parse(r#"{"track":"t","car":"c","variants":[]}"#).is_none()); // no game
    }

    #[test]
    fn lists_newest_first_one_per_combo_and_finds() {
        let d = tmp("list");
        std::fs::write(d.join("a.json"), sweep("Kyalami", 10, Some(120.0), 1)).unwrap();
        std::fs::write(d.join("b.json"), sweep("Kyalami", 20, Some(119.0), 3)).unwrap();
        std::fs::write(d.join("c.json"), sweep("Spa", 15, None, 0)).unwrap();
        std::fs::write(d.join("bad.json"), "not json").unwrap();
        std::fs::write(d.join("notes.txt"), sweep("Monza", 30, None, 0)).unwrap();
        let all = load_all(&d);
        assert_eq!(all.iter().map(|(s, _)| (s.track.as_str(), s.generated)).collect::<Vec<_>>(), vec![("Kyalami", 20), ("Spa", 15)]);
        let c = Combo { game: "evo".into(), track: "Kyalami".into(), layout: "GP".into(), car: "Ferrari 296 GT3".into() };
        assert_eq!(find(&d, &c).unwrap()["generated"], 20);
        let other = Combo { car: "BMW M4 GT3".into(), ..c };
        assert!(find(&d, &other).is_none());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn no_folder_is_no_sweeps() {
        assert!(load_all(Path::new("/nonexistent/laptrace-setupsim")).is_empty());
    }
}
