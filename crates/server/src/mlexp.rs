//! Training experiments outside the night loop (#405): settings sweeps, the generic
//! driver's runs. Each run writes `<models>/experiments/<experiment>/<run>.json`
//! (ml/laptrace_ml/experiment.py) as it goes; `GET /api/mlexp` lists the newest
//! experiments with their runs for the RL driver page's Learning tab (web/src/mlexp.ts).
//! The files are passed through as written, plus `stale`: a run still "running"
//! whose file has not moved for STALE_S (its process probably died).

use std::path::{Path, PathBuf};

use axum::{routing::get, Json, Router};
use serde::Serialize;
use serde_json::Value;

/// Experiments shown (newest first).
const KEEP: usize = 8;
/// A "running" run not updated for this long is shown as stopped.
const STALE_S: f64 = 900.0;

#[derive(Serialize, Debug)]
pub struct Experiment {
    pub name: String,
    /// The newest run file's change time (unix seconds).
    pub updated_s: f64,
    pub runs: Vec<Value>,
}

fn mtime_s(p: &Path) -> f64 {
    std::fs::metadata(p)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0.0, |d| d.as_secs_f64())
}

/// The experiments under `root` (`<models>/experiments`), newest first, at most KEEP.
pub fn list(root: &Path, now_s: f64) -> Vec<Experiment> {
    let Ok(dirs) = std::fs::read_dir(root) else { return vec![] };
    let mut out: Vec<Experiment> = dirs
        .flatten()
        .filter(|d| d.path().is_dir())
        .filter_map(|d| {
            let mut files: Vec<PathBuf> = std::fs::read_dir(d.path()).ok()?.flatten().map(|f| f.path()).filter(|p| p.extension().is_some_and(|e| e == "json")).collect();
            files.sort();
            let mut updated = 0.0f64;
            let runs: Vec<Value> = files
                .iter()
                .filter_map(|p| {
                    let mut v: Value = serde_json::from_str(&std::fs::read_to_string(p).ok()?).ok()?;
                    let t = mtime_s(p);
                    updated = updated.max(t);
                    let running = v.get("status").and_then(Value::as_str) == Some("running");
                    if let Some(o) = v.as_object_mut() {
                        o.insert("stale".into(), Value::Bool(running && now_s - t > STALE_S));
                        o.entry("run").or_insert_with(|| Value::String(p.file_stem().unwrap_or_default().to_string_lossy().into()));
                    }
                    Some(v)
                })
                .collect();
            (!runs.is_empty()).then(|| Experiment { name: d.file_name().to_string_lossy().into(), updated_s: updated, runs })
        })
        .collect();
    out.sort_by(|a, b| b.updated_s.total_cmp(&a.updated_s));
    out.truncate(KEEP);
    out
}

async fn list_http() -> Json<Vec<Experiment>> {
    let root = crate::mlproc::procs().lock().unwrap().cfg.models.join("experiments");
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64());
    Json(tokio::task::spawn_blocking(move || list(&root, now)).await.unwrap_or_default())
}

/// Read-only, kept without the feature like the Runs list.
pub fn routes() -> Router<crate::Shared> {
    Router::new().route("/api/mlexp", get(list_http))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_runs_newest_experiment_first_and_flags_dead_ones() {
        let tmp = std::env::temp_dir().join(format!("mlexp-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&tmp);
        for (exp, run, status) in [("a-old", "r1", "done"), ("b-new", "s0", "running"), ("b-new", "s1", "done")] {
            std::fs::create_dir_all(tmp.join(exp)).unwrap();
            std::fs::write(tmp.join(exp).join(format!("{run}.json")), format!(r#"{{"status":"{status}","points":[]}}"#)).unwrap();
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        std::fs::write(tmp.join("b-new").join("junk.txt"), "x").unwrap();
        std::fs::write(tmp.join("b-new").join("broken.json"), "{").unwrap();
        let now = mtime_s(&tmp.join("b-new").join("s1.json"));
        let l = list(&tmp, now);
        assert_eq!(l.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(), ["b-new", "a-old"]);
        assert_eq!(l[0].runs.len(), 2, "the broken file and the non-json one are skipped");
        assert_eq!(l[0].runs[0]["run"], "s0", "the run name defaults to the file name");
        assert_eq!(l[0].runs[0]["stale"], false);
        let later = list(&tmp, now + STALE_S + 1.0);
        assert_eq!(later[0].runs[0]["stale"], true, "running but not updated: stale");
        assert_eq!(later[0].runs[1]["stale"], false, "done is never stale");
        assert!(list(&tmp.join("missing"), now).is_empty());
        std::fs::remove_dir_all(&tmp).unwrap();
    }
}
