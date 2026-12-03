//! First-run setup (#256, epic #252): find the games, let the driver correct
//! their folders, and install the optional Python parts (the race engineer's
//! voice, the ML driver) into venvs with one click.
//!
//! The choices live in `setup.json` beside the database: `{"done": true,
//! "env": {"LAPTRACE_AC_ROOT": "D:\\SteamLibrary\\…"}}`. At start-up
//! [`apply_saved`] turns each saved entry into the environment variable every
//! module already reads, unless the variable is set already (a variable given
//! by the service or the shell wins). So the folders need no new plumbing, and
//! a change applies at the next start.
//!
//! Detection is the platform layer's (#254): Steam roots and libraries, each
//! game's `steamapps/common/<folder>`, the documents folder (Proton prefix on
//! Linux, the real one on Windows).
//!
//! `GET /api/firstrun` → [`View`]; `POST /api/firstrun` `{done, env}` saves;
//! `POST /api/firstrun/venv/{ml|voice}` starts a venv install, whose progress
//! comes back in the view.

use axum::extract::{Path as UrlPath, State};
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Mutex, OnceLock};

pub const FILE: &str = "setup.json";

/// Folder overrides the page may save: (variable, what it is).
pub const FOLDERS: &[(&str, &str)] = &[
    ("LAPTRACE_STEAM_DIR", "Steam"),
    ("LAPTRACE_AC_ROOT", "Assetto Corsa"),
    ("LAPTRACE_ACC_ROOT", "Assetto Corsa Competizione"),
    ("LAPTRACE_EVO_DIR", "Assetto Corsa EVO"),
];
/// Set by a finished venv install, not typed by the driver.
const ML_PYTHON: &str = "LAPTRACE_ML_PYTHON";

/// PyTorch with CUDA (both venvs use torch): its own index, PyPI for the rest.
const TORCH_INDEX: [&str; 4] = ["--index-url", "https://download.pytorch.org/whl/cu128", "--extra-index-url", "https://pypi.org/simple"];

// ---------------------------------------------------------------- saved choices

#[derive(Serialize, Deserialize, Default, Debug, Clone, PartialEq)]
pub struct Saved {
    #[serde(default)]
    pub done: bool,
    #[serde(default)]
    pub env: BTreeMap<String, String>,
}

fn allowed(key: &str) -> bool {
    key == ML_PYTHON || FOLDERS.iter().any(|(k, _)| *k == key)
}

pub fn load(dir: &Path) -> Saved {
    std::fs::read_to_string(dir.join(FILE)).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

fn store(dir: &Path, s: &Saved) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let tmp = dir.join(format!("{FILE}.tmp"));
    std::fs::write(&tmp, serde_json::to_vec_pretty(s).unwrap_or_default()).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, dir.join(FILE)).map_err(|e| e.to_string())
}

/// What `apply_saved` put into the environment, to tell the page a restart
/// is needed when the file changed since.
static APPLIED: OnceLock<BTreeMap<String, String>> = OnceLock::new();

/// The saved entries to apply: allowed keys, non-empty, not already in `env`.
pub fn to_apply(saved: &Saved, env: impl Fn(&str) -> bool) -> BTreeMap<String, String> {
    saved.env.iter().filter(|(k, v)| allowed(k) && !v.trim().is_empty() && !env(k)).map(|(k, v)| (k.clone(), v.trim().to_string())).collect()
}

/// At start-up, before anything reads them: saved folders become the
/// `LAPTRACE_*` variables the modules read.
pub fn apply_saved(db_path: &Path) {
    let dir = data_dir(db_path);
    let apply = to_apply(&load(&dir), |k| std::env::var_os(k).is_some());
    for (k, v) in &apply {
        // SAFETY: called first thing in main, before any task or thread reads
        // the environment.
        unsafe { std::env::set_var(k, v) };
        eprintln!("laptrace-server: {k}={v} (from {})", dir.join(FILE).display());
    }
    let _ = APPLIED.set(apply);
}

/// setup.json and the venvs live beside the database.
pub fn data_dir(db_path: &Path) -> PathBuf {
    db_path.parent().filter(|p| !p.as_os_str().is_empty()).map_or_else(|| PathBuf::from("."), Path::to_path_buf)
}

// ---------------------------------------------------------------- detection

#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct Game {
    pub id: &'static str,
    pub name: &'static str,
    /// The variable that overrides the install folder.
    pub var: &'static str,
    /// The install folder in use (or where it was looked for).
    pub install: String,
    pub found: bool,
    /// "set" (variable or setup.json) or "steam" (found in a library).
    pub from: &'static str,
    /// Where the game keeps the driver's setups and saves, once it made it.
    pub docs: Option<String>,
}

#[derive(Serialize, Debug, Clone)]
pub struct Python {
    pub cmd: Vec<String>,
    pub version: String,
}

#[derive(Serialize, Debug, Clone)]
pub struct Env {
    pub id: &'static str,
    pub name: &'static str,
    pub what: &'static str,
    pub dir: String,
    pub ready: bool,
    pub requirements: Option<String>,
    pub job: Option<Job>,
}

#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct Job {
    /// "running", "ok" or "failed".
    pub state: &'static str,
    pub step: String,
    /// The last lines of the install log.
    pub tail: Vec<String>,
    pub log: String,
}

#[derive(Serialize, Debug)]
pub struct View {
    pub os: &'static str,
    /// Show the page without being asked: never set up and no lap yet.
    pub needed: bool,
    pub done: bool,
    pub data_dir: String,
    pub steam: Vec<String>,
    pub libraries: Vec<String>,
    pub games: Vec<Game>,
    /// The saved folder overrides (for the inputs).
    pub saved: BTreeMap<String, String>,
    pub python: Option<Python>,
    pub envs: Vec<Env>,
    /// setup.json differs from what this server started with.
    pub restart: bool,
}

fn s(p: &Path) -> String {
    p.display().to_string()
}

fn var(k: &str) -> Option<PathBuf> {
    std::env::var_os(k).filter(|v| !v.is_empty()).map(PathBuf::from)
}

pub fn games() -> Vec<Game> {
    let game = |id, name, var_name: &'static str, install: PathBuf, set: bool, docs: Option<PathBuf>| Game {
        id,
        name,
        var: var_name,
        found: install.is_dir(),
        install: s(&install),
        from: if set { "set" } else { "steam" },
        docs: docs.filter(|d| d.is_dir()).map(|d| s(&d)),
    };
    let ac = var("LAPTRACE_AC_ROOT");
    let acc = var("LAPTRACE_ACC_ROOT");
    let evo = crate::evomods::Paths::from_env();
    vec![
        game(
            "ac",
            "Assetto Corsa",
            "LAPTRACE_AC_ROOT",
            ac.clone().unwrap_or_else(|| crate::platform::steam_app_dir("assettocorsa")),
            ac.is_some(),
            crate::setupwrite::steam_documents("LAPTRACE_AC_DOCS", "244210", "Assetto Corsa"),
        ),
        game(
            "acc",
            "Assetto Corsa Competizione",
            "LAPTRACE_ACC_ROOT",
            acc.clone().unwrap_or_else(|| crate::platform::steam_app_dir("Assetto Corsa Competizione")),
            acc.is_some(),
            crate::setupwrite::steam_documents("LAPTRACE_ACC_DOCS", "805550", "Assetto Corsa Competizione"),
        ),
        game("evo", "Assetto Corsa EVO", "LAPTRACE_EVO_DIR", evo.install, var("LAPTRACE_EVO_DIR").is_some(), Some(evo.saved)),
    ]
}

/// Python 3 to make the venvs with: `py -3.12` / `py -3` / `python` on
/// Windows, `python3.12` / `python3` elsewhere. The first that answers.
pub fn find_python() -> Option<Python> {
    let tries: &[&[&str]] = if cfg!(windows) { &[&["py", "-3.12"], &["py", "-3"], &["python"]] } else { &[&["python3.12"], &["python3"]] };
    tries.iter().find_map(|t| {
        let out = Command::new(t[0]).args(&t[1..]).arg("--version").stdin(Stdio::null()).output().ok()?;
        let text = String::from_utf8_lossy(if out.stdout.is_empty() { &out.stderr } else { &out.stdout }).trim().to_string();
        let version = text.strip_prefix("Python ")?.to_string();
        (out.status.success() && version.starts_with('3')).then(|| Python { cmd: t.iter().map(|a| a.to_string()).collect(), version })
    })
}

/// A venv's python: `Scripts\python.exe` on Windows, `bin/python` elsewhere.
pub fn venv_python(dir: &Path) -> PathBuf {
    if cfg!(windows) { dir.join("Scripts").join("python.exe") } else { dir.join("bin").join("python") }
}

/// `rel` in the first of the exe's folders (or their parents) that has it:
/// the repo when run from target/release, the unpacked package otherwise.
pub fn find_beside_exe(exe: Option<PathBuf>, rels: &[&str]) -> Option<PathBuf> {
    let exe = exe?;
    exe.ancestors().skip(1).find_map(|a| rels.iter().map(|r| a.join(r)).find(|p| p.is_file()))
}

/// The release packages put the site in `web/` beside the exe.
pub fn packaged_web_dir(exe: Option<PathBuf>) -> Option<PathBuf> {
    let d = exe?.parent()?.join("web");
    d.join("index.html").is_file().then_some(d)
}

struct EnvSpec {
    id: &'static str,
    name: &'static str,
    what: &'static str,
    /// Candidate requirements files, relative to the repo or package root.
    reqs: &'static [&'static str],
}

const ENVS: [EnvSpec; 2] = [
    EnvSpec {
        id: "voice",
        name: "Engineer voice",
        what: "Kokoro speech and Whisper push-to-talk. About 3 GB; fast with an NVIDIA GPU.",
        reqs: &["voice/requirements.txt", "deploy/laptrace-voice/requirements.txt"],
    },
    EnvSpec {
        id: "ml",
        name: "ML driver",
        what: "PyTorch for training and the RL driver. About 3 GB; needs an NVIDIA GPU.",
        reqs: &["ml/requirements.txt"],
    },
];

fn spec(id: &str) -> Option<&'static EnvSpec> {
    ENVS.iter().find(|e| e.id == id)
}

fn venv_dir(data: &Path, id: &str) -> PathBuf {
    data.join(format!("venv-{id}"))
}

fn requirements(sp: &EnvSpec) -> Option<PathBuf> {
    // LAPTRACE_ML_DIR points at ml/ when the server runs from elsewhere.
    if sp.id == "ml"
        && let Some(d) = var("LAPTRACE_ML_DIR")
    {
        return Some(d.join("requirements.txt")).filter(|p| p.is_file());
    }
    find_beside_exe(std::env::current_exe().ok(), sp.reqs)
}

pub fn view(db_path: &Path, laps: i64) -> View {
    let dir = data_dir(db_path);
    let saved = load(&dir);
    // A variable set from outside still wins, so it never asks for a restart.
    let restart = APPLIED.get().is_some_and(|a| to_apply(&saved, |k| !a.contains_key(k) && std::env::var_os(k).is_some()) != *a);
    let jobs = JOBS.lock().unwrap().clone();
    View {
        os: if cfg!(windows) { "windows" } else if cfg!(target_os = "macos") { "macos" } else { "linux" },
        needed: !saved.done && laps == 0,
        done: saved.done,
        data_dir: s(&dir),
        steam: crate::platform::steam_roots().iter().map(|p| s(p)).collect(),
        libraries: crate::platform::steam_libraries().iter().map(|p| s(p)).collect(),
        games: games(),
        saved: saved.env.iter().filter(|(k, _)| FOLDERS.iter().any(|(f, _)| f == k)).map(|(k, v)| (k.clone(), v.clone())).collect(),
        python: find_python(),
        envs: ENVS
            .iter()
            .map(|e| {
                let d = venv_dir(&dir, e.id);
                Env {
                    id: e.id,
                    name: e.name,
                    what: e.what,
                    ready: venv_python(&d).is_file() && d.join(STAMP).is_file(),
                    dir: s(&d),
                    requirements: requirements(e).map(|p| s(&p)),
                    job: jobs.get(e.id).cloned(),
                }
            })
            .collect(),
        restart,
    }
}

// ---------------------------------------------------------------- saving

#[derive(Deserialize, Debug, Default)]
pub struct Save {
    #[serde(default)]
    pub done: Option<bool>,
    /// Folder variable → path; "" removes the override.
    #[serde(default)]
    pub env: BTreeMap<String, String>,
}

/// Merge a save into the file's contents. Folders must exist.
pub fn merge(mut saved: Saved, req: Save) -> Result<Saved, String> {
    for (k, v) in req.env {
        if !FOLDERS.iter().any(|(f, _)| *f == k) {
            return Err(format!("{k} cannot be set here"));
        }
        let v = v.trim().trim_matches('"').to_string();
        if v.is_empty() {
            saved.env.remove(&k);
        } else if !Path::new(&v).is_dir() {
            let what = FOLDERS.iter().find(|(f, _)| *f == k).map_or("", |(_, w)| w);
            return Err(format!("{what}: no folder at {v}"));
        } else {
            saved.env.insert(k, v);
        }
    }
    if let Some(d) = req.done {
        saved.done = d;
    }
    Ok(saved)
}

// ---------------------------------------------------------------- venv installs

/// Written into a venv once its requirements installed.
const STAMP: &str = ".laptrace-ready";

static JOBS: Mutex<BTreeMap<&'static str, Job>> = Mutex::new(BTreeMap::new());

/// The commands of one install, in order: (step name, argv).
pub fn install_steps(python: &[String], venv: &Path, reqs: &Path) -> Vec<(String, Vec<String>)> {
    let vpy = s(&venv_python(venv));
    let mut make = python.to_vec();
    make.extend(["-m".into(), "venv".into(), s(venv)]);
    let mut pip = vec![vpy.clone(), "-m".into(), "pip".into(), "install".into(), "--disable-pip-version-check".into(), "-r".into(), s(reqs)];
    pip.extend(TORCH_INDEX.iter().map(|a| a.to_string()));
    vec![
        ("Making the venv".into(), make),
        ("Updating pip".into(), vec![vpy, "-m".into(), "pip".into(), "install".into(), "--upgrade".into(), "pip".into()]),
        ("Installing packages (several GB, can take a while)".into(), pip),
    ]
}

fn tail(path: &Path, n: usize) -> Vec<String> {
    let text = std::fs::read(path).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
    let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    lines[lines.len().saturating_sub(n)..].iter().map(|l| l.chars().take(200).collect()).collect()
}

fn set_job(id: &'static str, state: &'static str, step: &str, log: &Path) {
    JOBS.lock().unwrap().insert(id, Job { state, step: step.into(), tail: tail(log, 8), log: s(log) });
}

/// Start installing venv `id`. Err when one is running, Python or the
/// requirements are missing.
pub fn start_install(db_path: &Path, id: &str) -> Result<(), String> {
    let sp = spec(id).ok_or("no such install")?;
    if JOBS.lock().unwrap().get(sp.id).is_some_and(|j| j.state == "running") {
        return Err("already installing".into());
    }
    let python = find_python().ok_or("Python 3 not found. Install Python 3.12 from python.org, then try again.")?;
    let reqs = requirements(sp).ok_or("requirements.txt not found beside laptrace-server")?;
    let data = data_dir(db_path);
    let venv = venv_dir(&data, sp.id);
    let log = data.join(format!("venv-{}.log", sp.id));
    std::fs::create_dir_all(&data).map_err(|e| e.to_string())?;
    let steps = install_steps(&python.cmd, &venv, &reqs);
    set_job(sp.id, "running", &steps[0].0, &log);
    let (id, db_path) = (sp.id, db_path.to_path_buf());
    std::thread::spawn(move || {
        let _ = std::fs::write(&log, "");
        for (step, argv) in &steps {
            set_job(id, "running", step, &log);
            let ok = (|| -> std::io::Result<bool> {
                let mut f = std::fs::OpenOptions::new().append(true).open(&log)?;
                writeln!(f, "== {step}: {}", argv.join(" "))?;
                let st = Command::new(&argv[0]).args(&argv[1..]).stdin(Stdio::null()).stdout(f.try_clone()?).stderr(f).status()?;
                Ok(st.success())
            })();
            if !matches!(ok, Ok(true)) {
                if let Err(e) = &ok {
                    let _ = std::fs::OpenOptions::new().append(true).open(&log).and_then(|mut f| writeln!(f, "could not run {}: {e}", argv[0]));
                }
                set_job(id, "failed", step, &log);
                return;
            }
        }
        let _ = std::fs::write(venv.join(STAMP), "");
        if id == "ml" {
            let dir = data_dir(&db_path);
            let mut saved = load(&dir);
            saved.env.insert(ML_PYTHON.into(), s(&venv_python(&venv)));
            let _ = store(&dir, &saved);
        }
        set_job(id, "ok", "Installed", &log);
    });
    Ok(())
}

// ---------------------------------------------------------------- HTTP

pub fn routes() -> Router<crate::Shared> {
    Router::new().route("/api/firstrun", get(view_http).post(save_http)).route("/api/firstrun/venv/{id}", post(venv_http))
}

fn lap_count(db: &Path) -> i64 {
    rusqlite::Connection::open_with_flags(db, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
        .and_then(|c| c.query_row("SELECT COUNT(*) FROM laps", [], |r| r.get(0)))
        .unwrap_or(0)
}

async fn view_http(State(app): State<crate::Shared>) -> Result<Json<View>, StatusCode> {
    let db = app.db_path.clone();
    tokio::task::spawn_blocking(move || Json(view(&db, lap_count(&db)))).await.map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)
}

async fn save_http(State(app): State<crate::Shared>, Json(req): Json<Save>) -> Result<Json<View>, (StatusCode, String)> {
    let db = app.db_path.clone();
    tokio::task::spawn_blocking(move || {
        let dir = data_dir(&db);
        let saved = merge(load(&dir), req).map_err(|e| (StatusCode::BAD_REQUEST, e))?;
        store(&dir, &saved).map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))?;
        Ok(Json(view(&db, lap_count(&db))))
    })
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
}

async fn venv_http(State(app): State<crate::Shared>, UrlPath(id): UrlPath<String>) -> Result<StatusCode, (StatusCode, String)> {
    start_install(&app.db_path, &id).map(|_| StatusCode::ACCEPTED).map_err(|e| (StatusCode::CONFLICT, e))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("laptrace-firstrun-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn saves_and_loads() {
        let d = tmp("store");
        assert_eq!(load(&d), Saved::default(), "no file = not set up");
        let s = merge(Saved::default(), Save { done: Some(true), env: BTreeMap::from([("LAPTRACE_AC_ROOT".into(), s(&d))]) }).unwrap();
        store(&d, &s).unwrap();
        assert_eq!(load(&d), s);
        assert!(load(&d).done);
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn merge_checks_keys_and_folders() {
        let d = tmp("merge");
        let one = |k: &str, v: &str| Save { done: None, env: BTreeMap::from([(k.to_string(), v.to_string())]) };
        assert!(merge(Saved::default(), one("PATH", "x")).unwrap_err().contains("cannot be set"));
        assert!(merge(Saved::default(), one(ML_PYTHON, "x")).is_err(), "only the install sets the python");
        let missing = s(&d.join("nope"));
        assert!(merge(Saved::default(), one("LAPTRACE_EVO_DIR", &missing)).unwrap_err().contains("Assetto Corsa EVO"));
        // Quotes from a pasted Explorer path are dropped; "" removes.
        let quoted = format!("\"{}\"", s(&d));
        let set = merge(Saved::default(), one("LAPTRACE_STEAM_DIR", &quoted)).unwrap();
        assert_eq!(set.env["LAPTRACE_STEAM_DIR"], s(&d));
        assert!(!set.done, "saving folders alone does not finish setup");
        let cleared = merge(set, one("LAPTRACE_STEAM_DIR", " ")).unwrap();
        assert!(cleared.env.is_empty());
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn environment_wins_over_the_file() {
        let saved = Saved {
            done: true,
            env: BTreeMap::from([
                ("LAPTRACE_AC_ROOT".into(), "/games/ac".into()),
                ("LAPTRACE_EVO_DIR".into(), "/games/evo".into()),
                ("LAPTRACE_ML_PYTHON".into(), "/v/bin/python".into()),
                ("LAPTRACE_SHAKER".into(), "on".into()),
                ("LAPTRACE_ACC_ROOT".into(), "  ".into()),
            ]),
        };
        let apply = to_apply(&saved, |k| k == "LAPTRACE_AC_ROOT");
        assert_eq!(apply.keys().collect::<Vec<_>>(), ["LAPTRACE_EVO_DIR", "LAPTRACE_ML_PYTHON"], "set vars, unknown keys and blanks are skipped");
    }

    #[test]
    fn data_dir_is_the_db_folder() {
        assert_eq!(data_dir(Path::new("/x/y/laptrace.db")), PathBuf::from("/x/y"));
        assert_eq!(data_dir(Path::new("laptrace.db")), PathBuf::from("."));
    }

    #[test]
    fn steps_make_then_install() {
        let venv = Path::new("/d/venv-ml");
        let steps = install_steps(&["py".into(), "-3.12".into()], venv, Path::new("/r/ml/requirements.txt"));
        assert_eq!(steps.len(), 3);
        assert_eq!(steps[0].1[..4], ["py", "-3.12", "-m", "venv"]);
        let vpy = s(&venv_python(venv));
        assert_eq!(steps[1].1[0], vpy);
        let pip = &steps[2].1;
        assert_eq!(pip[0], vpy);
        assert!(pip.windows(2).any(|w| w[0] == "-r" && w[1].ends_with("requirements.txt")));
        assert!(pip.iter().any(|a| a.contains("download.pytorch.org")), "torch with CUDA");
        assert!(venv_python(venv).ends_with(if cfg!(windows) { "Scripts/python.exe" } else { "bin/python" }));
    }

    #[test]
    fn finds_files_beside_the_exe() {
        let d = tmp("beside");
        std::fs::create_dir_all(d.join("voice")).unwrap();
        std::fs::create_dir_all(d.join("target/release")).unwrap();
        std::fs::write(d.join("voice/requirements.txt"), "x").unwrap();
        let rels = ["voice/requirements.txt", "deploy/laptrace-voice/requirements.txt"];
        // Package: the exe sits beside voice/.
        assert_eq!(find_beside_exe(Some(d.join("laptrace-server.exe")), &rels), Some(d.join("voice/requirements.txt")));
        // Repo: target/release/laptrace-server, two levels down.
        assert_eq!(find_beside_exe(Some(d.join("target/release/laptrace-server")), &rels), Some(d.join("voice/requirements.txt")));
        assert_eq!(find_beside_exe(Some(d.join("target/release/laptrace-server")), &["nope.txt"]), None);
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn package_layout_web_dir() {
        let d = tmp("web");
        assert_eq!(packaged_web_dir(Some(d.join("laptrace-server.exe"))), None);
        std::fs::create_dir_all(d.join("web")).unwrap();
        std::fs::write(d.join("web/index.html"), "<html>").unwrap();
        assert_eq!(packaged_web_dir(Some(d.join("laptrace-server.exe"))), Some(d.join("web")));
        assert_eq!(packaged_web_dir(None), None);
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn view_without_setup_is_needed_only_with_no_laps() {
        let d = tmp("view");
        let db = d.join("laptrace.db");
        let v = view(&db, 0);
        assert!(v.needed && !v.done);
        assert_eq!(v.games.iter().map(|g| g.id).collect::<Vec<_>>(), ["ac", "acc", "evo"]);
        assert_eq!(v.envs.iter().map(|e| e.id).collect::<Vec<_>>(), ["voice", "ml"]);
        assert!(v.envs.iter().all(|e| !e.ready && e.job.is_none()));
        assert!(!view(&db, 5).needed, "a database with laps is set up already");
        store(&d, &Saved { done: true, env: BTreeMap::new() }).unwrap();
        assert!(!view(&db, 0).needed);
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn unknown_install_is_refused() {
        assert_eq!(start_install(Path::new("/nonexistent/laptrace.db"), "nope").unwrap_err(), "no such install");
    }
}
