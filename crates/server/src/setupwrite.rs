//! Setup assistant (#104): turn the findings for one car and track into a
//! concrete setup change, and save it as a NEW AC setup file on request.
//!
//! - **Base**: the setup of the player's latest lap on that car and track
//!   (setup capture, the laps table's `setup` column; AC only).
//! - **Findings used**: the balance hints of the recent laps
//!   (crate::handling::hints, per corner phase) and the tyre pressure advice
//!   of the latest session that has one (crate::pressure). The simulated lap
//!   says *where* time is lost, not which setting would find it, so it is not
//!   turned into a change.
//! - **Changes**: one click per finding, at most `MAX_BALANCE` balance
//!   changes (the most frequent first) plus the pressures. AC setup files store
//!   each setting as a whole number of the car's steps (`VALUE=3` = third
//!   click), so ±1 is one click; pressures are whole psi.
//! - **Writing**: only from the explicit save request, only under AC's
//!   `Documents/Assetto Corsa/setups/<car>/<track>/`, only as
//!   `laptrace – <name>.ini`, and never over an existing file (create-new;
//!   a taken name gets " (2)", " (3)"…).
//! - **ACC** (#118): the base is a setup file already in ACC's Setups folder
//!   (ACC publishes no setup over shared memory); the same findings move ACC's
//!   bars, brake bias, diff preload and pressures (0.1 psi clicks), and the new
//!   file is written the same way, as `laptrace – <name>.json`. Format and
//!   folders: crate::accsetup.
//! - **EVO**: it keeps no setup files on disk (Saved Games/ACE holds only
//!   binary profile saves; setups are the car's built-in presets), and laptrace
//!   captures no EVO setup, so it is not supported.

use crate::handling::{Balance, Hint, Hints, Phase};
use crate::pressure::Advice;
use crate::Shared;
use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::routing::get;
use axum::{Json, Router};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};

/// Every file the assistant writes starts with this.
pub const PREFIX: &str = "laptrace – ";
/// Balance findings turned into changes.
const MAX_BALANCE: usize = 2;
/// AC's Steam app id: its Proton prefix holds the setups folder.
const AC_APP: &str = "244210";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Change {
    /// The setup INI section, e.g. "ARB_FRONT".
    pub key: String,
    pub from: i64,
    pub to: i64,
    /// Short words for the file name: "softer front ARB".
    pub label: String,
    /// Why, in plain words.
    pub why: String,
    /// The values in the game's units when a click is not one ("26.5 psi").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from_text: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to_text: Option<String>,
}

/// Which game's setup the changes are for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Flavor {
    Ac,
    Acc,
}

impl Flavor {
    pub fn of(game: &str) -> Option<Flavor> {
        match game {
            "ac" => Some(Flavor::Ac),
            "acc" => Some(Flavor::Acc),
            _ => None,
        }
    }
    /// psi per pressure click.
    fn psi_step(self) -> f32 {
        match self {
            Flavor::Ac => 1.0,
            Flavor::Acc => crate::accsetup::PSI_STEP,
        }
    }
    fn ext(self) -> &'static str {
        match self {
            Flavor::Ac => "ini",
            Flavor::Acc => "json",
        }
    }
}

/// One candidate setting for a finding: (section, step, label, how it helps).
type Knob = (&'static str, i64, &'static str, &'static str);

/// The knobs tried for a finding, in order; the first one the setup has wins.
fn knobs(f: Flavor, b: Balance, phase: Phase) -> &'static [Knob] {
    if f == Flavor::Acc {
        return acc_knobs(b, phase);
    }
    match (b, phase) {
        (Balance::Under, Phase::Entry) => &[
            ("FRONT_BIAS", -1, "brake bias rearward", "moves braking to the rear so the fronts keep grip to turn in"),
            ("DIFF_COAST", -1, "less diff coast", "a freer diff off throttle lets the car rotate on entry"),
            ("ARB_FRONT", -1, "softer front ARB", "a softer front bar gives the fronts more grip as you turn in"),
        ],
        (Balance::Under, Phase::Mid) => &[
            ("ARB_FRONT", -1, "softer front ARB", "a softer front bar gives the fronts more grip mid-corner"),
            ("ARB_REAR", 1, "stiffer rear ARB", "a stiffer rear bar moves grip balance to the front mid-corner"),
        ],
        (Balance::Under, Phase::Exit) => &[
            ("DIFF_POWER", -1, "less diff power", "a freer diff on power lets the car turn on exit"),
            ("ARB_REAR", 1, "stiffer rear ARB", "a stiffer rear bar helps the car rotate on exit"),
        ],
        (Balance::Over, Phase::Entry) => &[
            ("FRONT_BIAS", 1, "brake bias forward", "moves braking to the front so the rear stays planted on entry"),
            ("DIFF_COAST", 1, "more diff coast", "more coast lock steadies the rear off throttle"),
            ("ARB_REAR", -1, "softer rear ARB", "a softer rear bar gives the rear more grip on entry"),
        ],
        (Balance::Over, Phase::Mid) => &[
            ("ARB_REAR", -1, "softer rear ARB", "a softer rear bar gives the rear more grip mid-corner"),
            ("ARB_FRONT", 1, "stiffer front ARB", "a stiffer front bar moves grip balance to the rear mid-corner"),
        ],
        (Balance::Over, Phase::Exit) => &[
            ("DIFF_POWER", -1, "less diff power", "less power lock stops the inside rear pushing the car round on exit"),
            ("ARB_REAR", -1, "softer rear ARB", "a softer rear bar gives the rear more traction on exit"),
        ],
        (Balance::Neutral, _) => &[],
    }
}

/// ACC: one diff setting (preload) instead of power and coast; brake bias
/// clicks are higher = more front, as in AC.
fn acc_knobs(b: Balance, phase: Phase) -> &'static [Knob] {
    match (b, phase) {
        (Balance::Under, Phase::Entry) => &[
            ("FRONT_BIAS", -1, "brake bias rearward", "moves braking to the rear so the fronts keep grip to turn in"),
            ("DIFF_PRELOAD", -1, "less diff preload", "a freer diff off throttle lets the car rotate on entry"),
            ("ARB_FRONT", -1, "softer front ARB", "a softer front bar gives the fronts more grip as you turn in"),
        ],
        (Balance::Under, Phase::Mid) => &[
            ("ARB_FRONT", -1, "softer front ARB", "a softer front bar gives the fronts more grip mid-corner"),
            ("ARB_REAR", 1, "stiffer rear ARB", "a stiffer rear bar moves grip balance to the front mid-corner"),
        ],
        (Balance::Under, Phase::Exit) => &[
            ("DIFF_PRELOAD", -1, "less diff preload", "a freer diff on power lets the car turn on exit"),
            ("ARB_REAR", 1, "stiffer rear ARB", "a stiffer rear bar helps the car rotate on exit"),
        ],
        (Balance::Over, Phase::Entry) => &[
            ("FRONT_BIAS", 1, "brake bias forward", "moves braking to the front so the rear stays planted on entry"),
            ("DIFF_PRELOAD", 1, "more diff preload", "more preload steadies the rear off throttle"),
            ("ARB_REAR", -1, "softer rear ARB", "a softer rear bar gives the rear more grip on entry"),
        ],
        (Balance::Over, Phase::Mid) => &[
            ("ARB_REAR", -1, "softer rear ARB", "a softer rear bar gives the rear more grip mid-corner"),
            ("ARB_FRONT", 1, "stiffer front ARB", "a stiffer front bar moves grip balance to the rear mid-corner"),
        ],
        (Balance::Over, Phase::Exit) => &[("ARB_REAR", -1, "softer rear ARB", "a softer rear bar gives the rear more traction on exit")],
        (Balance::Neutral, _) => &[],
    }
}

fn phase_word(p: Phase) -> &'static str {
    match p {
        Phase::Entry => "on entry",
        Phase::Mid => "mid-corner",
        Phase::Exit => "on exit",
    }
}

fn corners_word(c: &[u32]) -> String {
    let list: Vec<String> = c.iter().take(4).map(|n| format!("T{n}")).collect();
    let more = if c.len() > 4 { ", …" } else { "" };
    format!("{}{more}", list.join(", "))
}

fn balance_why(h: &Hint, laps: usize, how: &str) -> String {
    let what = if h.balance == Balance::Under { "Pushing" } else { "Loose" };
    format!(
        "{what} {} in {:.0} % of corners ({}) over the last {laps} lap{}: {how}.",
        phase_word(h.phase),
        h.share * 100.0,
        corners_word(&h.corners),
        if laps == 1 { "" } else { "s" }
    )
}

const WHEELS: [(&str, &str); 4] = [("LF", "FL"), ("RF", "FR"), ("LR", "RL"), ("RR", "RR")];

/// The changes the findings ask for, and what was found but not turned into
/// a change (and why).
pub fn propose(f: Flavor, base: &BTreeMap<String, String>, hints: &Hints, pressure: Option<&Advice>) -> (Vec<Change>, Vec<String>) {
    let mut out: Vec<Change> = Vec::new();
    let mut notes = Vec::new();
    let value = |k: &str| base.get(k).and_then(|v| v.trim().parse::<i64>().ok());
    for h in hints.hints.iter().filter(|h| h.balance != Balance::Neutral) {
        if out.len() >= MAX_BALANCE {
            notes.push(format!("Also {} {}: left for the next step, one change at a time.", if h.balance == Balance::Under { "pushing" } else { "loose" }, phase_word(h.phase)));
            continue;
        }
        let pick = knobs(f, h.balance, h.phase).iter().find_map(|&(key, step, label, how)| {
            let from = value(key)?;
            let to = from + step;
            (to >= 0 && !out.iter().any(|c| c.key == key)).then(|| Change { key: key.into(), from, to, label: label.into(), why: balance_why(h, hints.laps, how), from_text: None, to_text: None })
        });
        match pick {
            Some(c) => out.push(c),
            None => notes.push(format!("{} {}: this setup has no setting laptrace can move for it.", if h.balance == Balance::Under { "Pushing" } else { "Loose" }, phase_word(h.phase))),
        }
    }
    if let Some(a) = pressure {
        for (i, (wheel, name)) in WHEELS.iter().enumerate() {
            let key = format!("PRESSURE_{wheel}");
            let (Some(d), Some(from)) = (a.change[i], value(&key)) else { continue };
            let step = (d / f.psi_step()).round() as i64;
            if step == 0 {
                notes.push(format!("{name} pressure is {:+.1} psi off: less than a click ({} psi), left as is.", d, f.psi_step()));
                continue;
            }
            let to = (from + step).max(0);
            let cold = (to - from) as f32 * f.psi_step();
            let (from_text, to_text) = match f {
                Flavor::Ac => (None, None),
                Flavor::Acc => (Some(crate::accsetup::psi_text(from)), Some(crate::accsetup::psi_text(to))),
            };
            out.push(Change {
                key,
                from,
                to,
                from_text,
                to_text,
                label: "pressures".into(),
                why: format!(
                    "{name} ran {:.1} psi hot over the last {} settled lap{}, target {:.1}: {} psi cold.",
                    a.hot[i],
                    a.laps.len(),
                    if a.laps.len() == 1 { "" } else { "s" },
                    a.target,
                    match f {
                        Flavor::Ac if cold > 0.0 => format!("+{cold:.0}"),
                        Flavor::Ac => format!("−{:.0}", -cold),
                        Flavor::Acc if cold > 0.0 => format!("+{cold:.1}"),
                        Flavor::Acc => format!("−{:.1}", -cold),
                    }
                ),
            });
        }
    }
    (out, notes)
}

/// The base INI text with each change's `VALUE=` rewritten; everything else
/// (order, other sections, CSP's extra sections) kept as it was.
pub fn apply(text: &str, changes: &[Change]) -> String {
    let mut section = String::new();
    let mut out = String::with_capacity(text.len());
    for line in text.split_inclusive('\n') {
        let t = line.trim();
        if let Some(name) = t.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            section = name.trim().to_string();
        } else if let Some((k, _)) = t.split_once('=') {
            if k.trim().eq_ignore_ascii_case("VALUE") {
                if let Some(c) = changes.iter().find(|c| c.key == section) {
                    let eol = if line.ends_with("\r\n") { "\r\n" } else if line.ends_with('\n') { "\n" } else { "" };
                    out.push_str(&format!("VALUE={}{eol}", c.to));
                    continue;
                }
            }
        }
        out.push_str(line);
    }
    out
}

/// "softer front ARB, pressures" from the changes' labels.
pub fn default_name(changes: &[Change]) -> String {
    let mut labels: Vec<&str> = Vec::new();
    for c in changes {
        if !labels.contains(&c.label.as_str()) {
            labels.push(&c.label);
        }
    }
    labels.join(", ")
}

/// The name a user typed, made safe for a Windows file name; None if empty.
pub fn clean_name(name: &str) -> Option<String> {
    let s: String = name.chars().filter(|c| !c.is_control() && !"/\\:*?\"<>|".contains(*c)).collect();
    let s = s.trim().trim_end_matches('.').trim();
    let s = s.strip_prefix(PREFIX.trim_end()).map(str::trim).unwrap_or(s);
    let s: String = s.chars().take(80).collect();
    (!s.is_empty()).then_some(s)
}

/// A car or track folder name: one plain path component.
fn safe_component(s: &str) -> bool {
    !s.is_empty() && s != "." && s != ".." && !s.contains(['/', '\\', ':', '\0'])
}

/// Write `bytes` as a new `laptrace – <name>.<ext>` under `root/<car>/<track>/`
/// (an existing car or track folder that differs only in case is used);
/// a taken name gets " (2)", " (3)"…; an existing file is never opened for writing.
pub fn write_new(root: &Path, car: &str, track: &str, name: &str, ext: &str, bytes: &[u8]) -> std::io::Result<PathBuf> {
    use std::io::{Error, ErrorKind};
    if !safe_component(car) || !safe_component(track) {
        return Err(Error::new(ErrorKind::InvalidInput, "bad car or track name"));
    }
    let name = clean_name(name).ok_or_else(|| Error::new(ErrorKind::InvalidInput, "empty name"))?;
    if !root.is_dir() {
        return Err(Error::new(ErrorKind::NotFound, "setups folder not found"));
    }
    let dir = crate::accsetup::child_ci(&crate::accsetup::child_ci(root, car), track);
    std::fs::create_dir_all(&dir)?;
    let (root_c, dir_c) = (root.canonicalize()?, dir.canonicalize()?);
    if !dir_c.starts_with(&root_c) {
        return Err(Error::new(ErrorKind::InvalidInput, "outside the setups folder"));
    }
    for n in 1..100 {
        let file = if n == 1 { format!("{PREFIX}{name}.{ext}") } else { format!("{PREFIX}{name} ({n}).{ext}") };
        let path = dir_c.join(file);
        match std::fs::OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(mut f) => {
                f.write_all(bytes)?;
                return Ok(path);
            }
            Err(e) if e.kind() == ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(Error::new(ErrorKind::AlreadyExists, "too many setups with that name"))
}

/// AC's setups folder: `LAPTRACE_AC_SETUPS` if set, else found through Steam's
/// library folders (AC's Proton prefix).
pub fn ac_setups_root() -> Option<PathBuf> {
    steam_documents("LAPTRACE_AC_SETUPS", AC_APP, "Assetto Corsa/setups")
}

/// `env` if set, else `Documents/<rel>` in Steam app `app`'s Proton prefix,
/// looked for in every Steam library; only an existing folder.
pub fn steam_documents(env: &str, app: &str, rel: &str) -> Option<PathBuf> {
    if let Some(p) = std::env::var_os(env) {
        return Some(PathBuf::from(p)).filter(|p| p.is_dir());
    }
    crate::platform::steam_libraries().into_iter().map(|l| crate::platform::game_user_dir(&l, app, "Documents", rel)).find(|p| p.is_dir())
}

// ---------------------------------------------------------------- HTTP

#[derive(Clone, Debug, Deserialize)]
pub struct Combo {
    pub game: String,
    pub track: String,
    #[serde(default)]
    pub layout: String,
    pub car: String,
    /// ACC: the setup file to start from (a name in the folder); newest if absent.
    #[serde(default)]
    pub base: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Proposal {
    /// False with `note` saying why (EVO, no setup recorded…).
    pub supported: bool,
    pub note: Option<String>,
    /// The lap whose setup is the base, and when it was driven (unix ms).
    pub base_lap: Option<i64>,
    pub base_at: Option<i64>,
    /// ACC: the setup file the changes start from, and the ones to pick from
    /// (newest first).
    pub base_file: Option<String>,
    pub bases: Vec<String>,
    /// File extension of the new setup ("ini" for AC, "json" for ACC).
    pub ext: String,
    pub changes: Vec<Change>,
    /// Findings not turned into a change.
    pub notes: Vec<String>,
    /// Laps with a balance reading, and whether pressure advice was found.
    pub balance_laps: usize,
    pub has_pressure: bool,
    /// Suggested name (without the "laptrace – " prefix).
    pub name: String,
    /// Where the file would go, and the setups already there.
    pub folder: Option<String>,
    pub existing: Vec<String>,
}

fn base_setup(conn: &Connection, c: &Combo) -> rusqlite::Result<Option<(i64, i64, String)>> {
    conn.query_row(
        "SELECT id, recorded_at, setup FROM laps WHERE game = ?1 AND track = ?2 AND layout = ?3 AND car = ?4
           AND source = 'player' AND setup IS NOT NULL AND setup != '' ORDER BY recorded_at DESC, id DESC LIMIT 1",
        params![c.game, c.track, c.layout, c.car],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )
    .optional()
}

/// Pressure advice of the latest session on this car and track that has one.
fn pressure_advice(conn: &Connection, db: &Path, c: &Combo) -> rusqlite::Result<Option<Advice>> {
    let laps = crate::store::player_laps(conn)?;
    let mine: Vec<_> = laps.into_iter().filter(|l| (l.game.as_str(), l.track.as_str(), l.layout.as_str(), l.car.as_str()) == (c.game.as_str(), c.track.as_str(), c.layout.as_str(), c.car.as_str())).collect();
    let window = crate::pressure::target(db, &c.game, &c.car);
    Ok(crate::sessions::group_sessions(&mine, crate::sessions::SESSION_GAP_MS).iter().find_map(|s| crate::pressure::for_session(s, window).advice))
}

fn existing(dir: &Path, ext: &str) -> Vec<String> {
    let dot = format!(".{ext}");
    let mut v: Vec<String> = std::fs::read_dir(dir)
        .map(|d| d.filter_map(|e| e.ok()?.file_name().into_string().ok()).filter(|n| n.to_ascii_lowercase().ends_with(&dot)).collect())
        .unwrap_or_default();
    v.sort();
    v
}

fn empty_proposal(ext: &str) -> Proposal {
    Proposal {
        supported: false,
        note: None,
        base_lap: None,
        base_at: None,
        base_file: None,
        bases: vec![],
        ext: ext.into(),
        changes: vec![],
        notes: vec![],
        balance_laps: 0,
        has_pressure: false,
        name: String::new(),
        folder: None,
        existing: vec![],
    }
}

/// The proposal and the bytes of the new setup file (None when unsupported).
pub fn build(conn: &Connection, db: &Path, root: Option<&Path>, c: &Combo, base_lap: Option<i64>) -> rusqlite::Result<(Proposal, Option<Vec<u8>>)> {
    match Flavor::of(&c.game) {
        Some(Flavor::Ac) => build_ac(conn, db, root, c, base_lap),
        Some(Flavor::Acc) => build_acc(conn, db, root, c),
        None => {
            let mut p = empty_proposal("ini");
            p.note = Some("Only Assetto Corsa and ACC setups can be written. EVO keeps no setup files on disk (only its built-in presets and binary save data), and laptrace records no EVO setup.".into());
            Ok((p, None))
        }
    }
}

/// ACC: the base is a setup file in the folder, picked by `c.base` or the newest.
fn build_acc(conn: &Connection, db: &Path, root: Option<&Path>, c: &Combo) -> rusqlite::Result<(Proposal, Option<Vec<u8>>)> {
    use crate::accsetup as acc;
    let mut p = empty_proposal("json");
    let Some(root) = root else {
        p.note = Some("ACC's setups folder was not found on this machine (start ACC once, or set LAPTRACE_ACC_SETUPS).".into());
        return Ok((p, None));
    };
    if !safe_component(&c.car) || !safe_component(&c.track) {
        p.note = Some("This car or track name cannot be a folder name.".into());
        return Ok((p, None));
    }
    let dir = acc::child_ci(&acc::child_ci(root, &c.car), &c.track);
    p.folder = Some(dir.display().to_string());
    p.existing = existing(&dir, "json");
    p.bases = acc::setups_in(&dir).into_iter().map(|(n, _)| n).collect();
    let Some(base) = acc::read_base(&dir, c.base.as_deref()) else {
        p.note = Some(match &c.base {
            Some(b) => format!("{b} is no longer in the setups folder."),
            None => "No ACC setup saved for this car and track yet. Save one from ACC's setup screen first; laptrace builds on it.".into(),
        });
        return Ok((p, None));
    };
    let Some(values) = acc::values(&base.text) else {
        p.note = Some(format!("{} could not be read as an ACC setup.", base.file));
        return Ok((p, None));
    };
    let hints = crate::handling::hints(&crate::handling::recent(conn, &c.game, &c.track, &c.layout, &c.car)?);
    let advice = pressure_advice(conn, db, c)?;
    let (changes, notes) = propose(Flavor::Acc, &values, &hints, advice.as_ref());
    let edits: Vec<(&str, i64)> = changes.iter().map(|ch| (ch.key.as_str(), ch.to)).collect();
    let Some(text) = acc::apply(&base.text, &edits) else {
        p.note = Some(format!("{} could not be changed safely.", base.file));
        return Ok((p, None));
    };
    p.supported = true;
    p.base_at = Some(base.at);
    p.base_file = Some(base.file);
    p.balance_laps = hints.laps;
    p.has_pressure = advice.is_some();
    p.name = default_name(&changes);
    p.notes = notes;
    p.changes = changes;
    Ok((p, Some(acc::encode(&text, base.enc))))
}

fn build_ac(conn: &Connection, db: &Path, root: Option<&Path>, c: &Combo, base_lap: Option<i64>) -> rusqlite::Result<(Proposal, Option<Vec<u8>>)> {
    let mut p = empty_proposal("ini");
    let base = match base_lap {
        Some(id) => conn
            .query_row("SELECT id, recorded_at, setup FROM laps WHERE id = ?1 AND game = 'ac' AND track = ?2 AND car = ?3 AND setup IS NOT NULL", params![id, c.track, c.car], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?))
            })
            .optional()?,
        None => base_setup(conn, c)?,
    };
    let Some((id, at, text)) = base else {
        p.note = Some("No setup recorded for this car and track yet. It is saved with each lap while the laptrace CSP app is running.".into());
        return Ok((p, None));
    };
    let hints = crate::handling::hints(&crate::handling::recent(conn, &c.game, &c.track, &c.layout, &c.car)?);
    let advice = pressure_advice(conn, db, c)?;
    let (changes, notes) = propose(Flavor::Ac, &crate::setup::parse(&text), &hints, advice.as_ref());
    p.supported = true;
    p.base_lap = Some(id);
    p.base_at = Some(at);
    p.balance_laps = hints.laps;
    p.has_pressure = advice.is_some();
    p.name = default_name(&changes);
    p.notes = notes;
    if let Some(root) = root.filter(|_| safe_component(&c.car) && safe_component(&c.track)) {
        let dir = root.join(&c.car).join(&c.track);
        p.existing = existing(&dir, "ini");
        p.folder = Some(dir.display().to_string());
    } else {
        p.note = Some("AC's setups folder was not found on this machine, so nothing can be saved (set LAPTRACE_AC_SETUPS).".into());
    }
    let new = apply(&text, &changes);
    p.changes = changes;
    Ok((p, Some(new.into_bytes())))
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Result<T, StatusCode> + Send + 'static) -> Result<T, StatusCode> {
    tokio::task::spawn_blocking(f).await.map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
}

/// GET /api/setupasst?game=&track=&layout=&car=: the proposed change. Reads only.
async fn proposal_get(State(app): State<Shared>, Query(c): Query<Combo>) -> Result<Json<Proposal>, StatusCode> {
    let db = app.db_path.clone();
    blocking(move || {
        let conn = crate::store::open(&db).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        let root = setups_root(&c.game);
        build(&conn, &db, root.as_deref(), &c, None).map(|(p, _)| Json(p)).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)
    })
    .await
}

#[derive(Deserialize)]
struct SaveReq {
    #[serde(flatten)]
    combo: Combo,
    /// AC: the lap whose setup is the base. ACC: `combo.base` names the file.
    #[serde(default)]
    base_lap: Option<i64>,
    name: String,
    /// The changes the user saw and kept: each must still be what the
    /// findings say, else 409 (reload and look again).
    changes: Vec<KeepChange>,
}

#[derive(Deserialize)]
struct KeepChange {
    key: String,
    to: i64,
}

#[derive(Serialize)]
struct Saved {
    path: String,
    file: String,
}

/// POST /api/setupasst/save: write the new setup file (the only write).
async fn save_post(State(app): State<Shared>, Json(r): Json<SaveReq>) -> Result<Json<Saved>, (StatusCode, String)> {
    let db = app.db_path.clone();
    let err = |s: StatusCode, m: &str| (s, m.to_string());
    tokio::task::spawn_blocking(move || {
        if r.changes.is_empty() {
            return Err(err(StatusCode::BAD_REQUEST, "no change kept"));
        }
        let flavor = Flavor::of(&r.combo.game).ok_or_else(|| err(StatusCode::BAD_REQUEST, "only AC and ACC setups can be written"))?;
        match flavor {
            Flavor::Ac if r.base_lap.is_none() => return Err(err(StatusCode::BAD_REQUEST, "no base lap")),
            Flavor::Acc if r.combo.base.is_none() => return Err(err(StatusCode::BAD_REQUEST, "no base setup")),
            _ => {}
        }
        let root = setups_root(&r.combo.game).ok_or_else(|| err(StatusCode::NOT_FOUND, "setups folder not found"))?;
        let conn = crate::store::open(&db).map_err(|_| err(StatusCode::INTERNAL_SERVER_ERROR, "database"))?;
        let (p, _) = build(&conn, &db, Some(&root), &r.combo, r.base_lap).map_err(|_| err(StatusCode::INTERNAL_SERVER_ERROR, "database"))?;
        if !p.supported {
            return Err(err(StatusCode::BAD_REQUEST, p.note.as_deref().unwrap_or("not supported")));
        }
        let mut keep = Vec::new();
        for k in &r.changes {
            match p.changes.iter().find(|c| c.key == k.key && c.to == k.to) {
                Some(c) => keep.push(c.clone()),
                None => return Err(err(StatusCode::CONFLICT, "the findings changed since this was shown; look again")),
            }
        }
        let bytes = match flavor {
            Flavor::Ac => {
                let text: String = conn
                    .query_row("SELECT setup FROM laps WHERE id = ?1", [r.base_lap], |row| row.get(0))
                    .map_err(|_| err(StatusCode::NOT_FOUND, "base setup gone"))?;
                apply(&text, &keep).into_bytes()
            }
            Flavor::Acc => {
                use crate::accsetup as acc;
                let dir = acc::child_ci(&acc::child_ci(&root, &r.combo.car), &r.combo.track);
                let base = acc::read_base(&dir, r.combo.base.as_deref()).ok_or_else(|| err(StatusCode::NOT_FOUND, "base setup gone"))?;
                let edits: Vec<(&str, i64)> = keep.iter().map(|c| (c.key.as_str(), c.to)).collect();
                let text = acc::apply(&base.text, &edits).ok_or_else(|| err(StatusCode::CONFLICT, "the base setup changed; look again"))?;
                acc::encode(&text, base.enc)
            }
        };
        let path = write_new(&root, &r.combo.car, &r.combo.track, &r.name, flavor.ext(), &bytes).map_err(|e| err(StatusCode::BAD_REQUEST, &e.to_string()))?;
        let file = path.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
        Ok(Json(Saved { path: path.display().to_string(), file }))
    })
    .await
    .map_err(|_| err(StatusCode::INTERNAL_SERVER_ERROR, "task"))?
}

/// The setups folder of a game, if it has one on this machine.
fn setups_root(game: &str) -> Option<PathBuf> {
    match Flavor::of(game)? {
        Flavor::Ac => ac_setups_root(),
        Flavor::Acc => crate::accsetup::setups_root(),
    }
}

/// One ACC car and track driven, for the setup page (ACC laps carry no setup,
/// so they are not among its setup groups).
#[derive(Serialize)]
struct AccCombo {
    game: &'static str,
    track: String,
    layout: String,
    car: String,
    laps: i64,
    last_driven: i64,
}

fn acc_combos(conn: &Connection) -> rusqlite::Result<Vec<AccCombo>> {
    let mut stmt = conn.prepare(
        "SELECT track, layout, car, COUNT(*), MAX(recorded_at) FROM laps WHERE game = 'acc' AND source = 'player'
           GROUP BY track, layout, car ORDER BY MAX(recorded_at) DESC",
    )?;
    let rows = stmt.query_map([], |r| Ok(AccCombo { game: "acc", track: r.get(0)?, layout: r.get(1)?, car: r.get(2)?, laps: r.get(3)?, last_driven: r.get(4)? }))?;
    rows.collect()
}

/// GET /api/setupasst/acc: the ACC cars and tracks driven. Reads only.
async fn acc_combos_get(State(app): State<Shared>) -> Result<Json<Vec<AccCombo>>, StatusCode> {
    let db = app.db_path.clone();
    blocking(move || {
        let conn = crate::store::open(&db).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        acc_combos(&conn).map(Json).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)
    })
    .await
}

pub fn routes() -> Router<Shared> {
    Router::new()
        .route("/api/setupasst", get(proposal_get))
        .route("/api/setupasst/acc", get(acc_combos_get))
        .route("/api/setupasst/save", axum::routing::post(save_post))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pressure::Window;

    /// The MX5 Cup setup recorded at Road America (live database, lap 33).
    pub const MX5_RA: &str = "[ABS]\nVALUE=1\n\n[ARB_FRONT]\nVALUE=2\n\n[ARB_REAR]\nVALUE=1\n\n[BRAKE_POWER_MULT]\nVALUE=80\n\n[CAMBER_LF]\nVALUE=-38\n\n[CAR]\nMODEL=ks_mazda_mx5_cup\n\n[FUEL]\nVALUE=18\n\n[PRESSURE_LF]\nVALUE=18\n\n[PRESSURE_LR]\nVALUE=18\n\n[PRESSURE_RF]\nVALUE=20\n\n[PRESSURE_RR]\nVALUE=20\n\n[TRACTION_CONTROL]\nVALUE=0\n\n[__EXT_PATCH]\nVERSION=0.2.7-preview1\n";

    fn hint(b: Balance, phase: Phase, share: f32, corners: Vec<u32>) -> Hint {
        Hint { phase, balance: b, corners, share, on_laps: 5, text: String::new() }
    }

    fn advice(change: [Option<f32>; 4]) -> Advice {
        Advice { window: Window::default(), target: 27.5, hot: [28.6, 28.4, 27.3, 27.6], change, laps: vec![31, 32, 33] }
    }

    #[test]
    fn mid_corner_understeer_softens_the_front_bar_and_fixes_pressures() {
        let base = crate::setup::parse(MX5_RA);
        let hints = Hints { laps: 6, hints: vec![hint(Balance::Under, Phase::Mid, 0.4, vec![5, 3, 12])] };
        let (ch, notes) = propose(Flavor::Ac, &base, &hints, Some(&advice([Some(-1.1), Some(-0.9), None, Some(-0.1)])));
        assert_eq!(ch.iter().map(|c| (c.key.as_str(), c.from, c.to)).collect::<Vec<_>>(), vec![("ARB_FRONT", 2, 1), ("PRESSURE_LF", 18, 17), ("PRESSURE_RF", 20, 19)]);
        assert!(ch[0].why.contains("Pushing mid-corner in 40 % of corners (T5, T3, T12)"), "{}", ch[0].why);
        assert!(ch[1].why.contains("FL ran 28.6 psi hot"), "{}", ch[1].why);
        // RR is -0.1: rounds to no click.
        assert!(notes.iter().any(|n| n.starts_with("RR pressure")), "{notes:?}");
        assert_eq!(default_name(&ch), "softer front ARB, pressures");
        let text = apply(MX5_RA, &ch);
        assert!(text.contains("[ARB_FRONT]\nVALUE=1\n"));
        assert!(text.contains("[PRESSURE_LF]\nVALUE=17\n") && text.contains("[PRESSURE_RF]\nVALUE=19\n"));
        assert!(text.contains("[ARB_REAR]\nVALUE=1\n") && text.contains("[PRESSURE_RR]\nVALUE=20\n"));
        assert!(text.contains("[CAR]\nMODEL=ks_mazda_mx5_cup\n") && text.ends_with("VERSION=0.2.7-preview1\n"));
        assert_eq!(text.lines().count(), MX5_RA.lines().count());
    }

    #[test]
    fn falls_through_to_a_setting_the_car_has_and_never_below_zero() {
        // MX5 Cup has no brake bias or diff in its setup: entry understeer → front bar.
        let base = crate::setup::parse(MX5_RA);
        let hints = Hints { laps: 4, hints: vec![hint(Balance::Under, Phase::Entry, 0.5, vec![1])] };
        let (ch, _) = propose(Flavor::Ac, &base, &hints, None);
        assert_eq!((ch[0].key.as_str(), ch[0].to), ("ARB_FRONT", 1));
        // A bar already at 0 cannot go softer: the next knob is tried.
        let mut b0 = base.clone();
        b0.insert("ARB_REAR".into(), "0".into());
        let hints = Hints { laps: 4, hints: vec![hint(Balance::Over, Phase::Mid, 0.5, vec![1])] };
        let (ch, _) = propose(Flavor::Ac, &b0, &hints, None);
        assert_eq!((ch[0].key.as_str(), ch[0].to), ("ARB_FRONT", 3));
    }

    #[test]
    fn at_most_two_balance_changes_and_no_key_twice() {
        let base = crate::setup::parse(MX5_RA);
        let hints = Hints {
            laps: 8,
            hints: vec![hint(Balance::Under, Phase::Mid, 0.5, vec![1]), hint(Balance::Under, Phase::Entry, 0.4, vec![2]), hint(Balance::Over, Phase::Exit, 0.3, vec![3])],
        };
        let (ch, notes) = propose(Flavor::Ac, &base, &hints, None);
        // Entry understeer would also soften the front bar: already moved, so nothing for it.
        assert_eq!(ch.iter().map(|c| c.key.as_str()).collect::<Vec<_>>(), vec!["ARB_FRONT", "ARB_REAR"]);
        assert_eq!(ch[1].to, 0);
        assert!(notes.iter().any(|n| n.contains("Pushing on entry")), "{notes:?}");
    }

    #[test]
    fn brake_bias_first_when_the_car_has_it() {
        let base = crate::setup::parse("[FRONT_BIAS]\nVALUE=60\n[ARB_FRONT]\nVALUE=4\n");
        let hints = Hints { laps: 4, hints: vec![hint(Balance::Over, Phase::Entry, 0.5, vec![1])] };
        let (ch, _) = propose(Flavor::Ac, &base, &hints, None);
        assert_eq!((ch[0].key.as_str(), ch[0].from, ch[0].to, ch[0].label.as_str()), ("FRONT_BIAS", 60, 61, "brake bias forward"));
    }

    #[test]
    fn apply_keeps_crlf_and_untouched_sections() {
        let t = "[ARB_FRONT]\r\nVALUE=2\r\n[ARB_REAR]\r\nVALUE=1\r\n";
        let c = Change { key: "ARB_FRONT".into(), from: 2, to: 1, label: String::new(), why: String::new(), from_text: None, to_text: None };
        assert_eq!(apply(t, &[c]), "[ARB_FRONT]\r\nVALUE=1\r\n[ARB_REAR]\r\nVALUE=1\r\n");
    }

    #[test]
    fn names_are_made_safe() {
        assert_eq!(clean_name("softer front ARB").as_deref(), Some("softer front ARB"));
        assert_eq!(clean_name("laptrace – a/b:c?").as_deref(), Some("abc"));
        assert_eq!(clean_name("  ..  "), None);
        assert_eq!(clean_name("x."), Some("x".into()));
    }

    #[test]
    #[cfg_attr(windows, ignore = "Linux test fixture: asserts /-separated paths (#256)")]
    fn writes_a_new_file_and_never_overwrites() {
        let root = std::env::temp_dir().join(format!("laptrace-setupwrite-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("ks_mazda_mx5_cup/lilski_road_america")).unwrap();
        let mine = root.join("ks_mazda_mx5_cup/lilski_road_america/RA_Race.ini");
        std::fs::write(&mine, "mine").unwrap();
        let a = write_new(&root, "ks_mazda_mx5_cup", "lilski_road_america", "softer front ARB", "ini", b"A").unwrap();
        let b = write_new(&root, "ks_mazda_mx5_cup", "lilski_road_america", "softer front ARB", "ini", b"B").unwrap();
        assert!(a.ends_with("laptrace – softer front ARB.ini"));
        assert!(b.ends_with("laptrace – softer front ARB (2).ini"));
        assert_eq!(std::fs::read_to_string(&a).unwrap(), "A");
        assert_eq!(std::fs::read_to_string(&mine).unwrap(), "mine");
        // A new track folder is made; paths cannot climb out.
        assert!(write_new(&root, "ks_mazda_mx5_cup", "monza", "x", "ini", b"C").is_ok());
        assert!(write_new(&root, "..", "x", "x", "ini", b"C").is_err());
        assert!(write_new(&root, "car", "../../etc", "x", "ini", b"C").is_err());
        assert!(write_new(&root.join("missing"), "car", "t", "x", "ini", b"C").is_err());
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    #[cfg_attr(windows, ignore = "Linux test fixture: asserts /-separated paths (#256)")]
    fn acc_moves_bars_bias_preload_and_pressures_in_tenth_psi_clicks() {
        use crate::accsetup::{self as acc, tests::P992_MONZA};
        let base = acc::values(P992_MONZA).unwrap();
        // Entry oversteer: brake bias forward first; mid understeer: front bar.
        let hints = Hints { laps: 5, hints: vec![hint(Balance::Over, Phase::Entry, 0.5, vec![1, 2]), hint(Balance::Under, Phase::Mid, 0.4, vec![4])] };
        let (ch, notes) = propose(Flavor::Acc, &base, &hints, Some(&advice([Some(-1.1), Some(-0.9), None, Some(-0.04)])));
        assert_eq!(
            ch.iter().map(|c| (c.key.as_str(), c.from, c.to)).collect::<Vec<_>>(),
            vec![("FRONT_BIAS", 22, 23), ("ARB_FRONT", 4, 3), ("PRESSURE_LF", 60, 49), ("PRESSURE_RF", 59, 50)]
        );
        assert_eq!((ch[2].from_text.as_deref(), ch[2].to_text.as_deref()), (Some("26.3 psi"), Some("25.2 psi")));
        assert!(ch[2].why.ends_with("−1.1 psi cold."), "{}", ch[2].why);
        assert!(notes.iter().any(|n| n.contains("less than a click (0.1 psi)")), "{notes:?}");
        // Exit understeer on ACC: diff preload (ACC has no power/coast split).
        let (ch, _) = propose(Flavor::Acc, &base, &Hints { laps: 3, hints: vec![hint(Balance::Under, Phase::Exit, 0.5, vec![1])] }, None);
        assert_eq!((ch[0].key.as_str(), ch[0].to, ch[0].label.as_str()), ("DIFF_PRELOAD", 11, "less diff preload"));

        // Written as a new .json next to the player's own, which is untouched.
        let root = std::env::temp_dir().join(format!("laptrace-accwrite-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let dir = root.join("porsche_992_gt3_r/monza");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("race.json"), P992_MONZA).unwrap();
        let edits: Vec<(&str, i64)> = vec![("FRONT_BIAS", 23), ("ARB_FRONT", 3), ("PRESSURE_LF", 49), ("PRESSURE_RF", 50)];
        let text = acc::apply(P992_MONZA, &edits).unwrap();
        let path = write_new(&root, "porsche_992_gt3_r", "monza", "brake bias forward, softer front ARB, pressures", "json", text.as_bytes()).unwrap();
        assert!(path.ends_with("porsche_992_gt3_r/monza/laptrace – brake bias forward, softer front ARB, pressures.json"));
        assert_eq!(std::fs::read_to_string(dir.join("race.json")).unwrap(), P992_MONZA);
        let back = acc::values(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!((back["FRONT_BIAS"].as_str(), back["ARB_FRONT"].as_str(), back["PRESSURE_LF"].as_str()), ("23", "3", "49"));
        if std::env::var_os("LAPTRACE_SHOW_DIFF").is_some() {
            let out = std::process::Command::new("diff").arg("-u").arg(dir.join("race.json")).arg(&path).output().unwrap();
            println!("{}", String::from_utf8_lossy(&out.stdout));
        }
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    #[cfg_attr(windows, ignore = "Linux test fixture: asserts /-separated paths (#256)")]
    fn acc_without_folder_or_base_is_explained() {
        let db = std::env::temp_dir().join(format!("laptrace-accbuild-{}.db", std::process::id()));
        let _ = std::fs::remove_file(&db);
        let conn = crate::store::open(&db).unwrap();
        let c = Combo { game: "acc".into(), track: "monza".into(), layout: String::new(), car: "porsche_992_gt3_r".into(), base: None };
        let (p, t) = build(&conn, &db, None, &c, None).unwrap();
        assert!(!p.supported && t.is_none() && p.note.unwrap().contains("ACC's setups folder was not found"));
        let root = std::env::temp_dir().join(format!("laptrace-accbuild-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("porsche_992_gt3_r/Monza")).unwrap();
        let (p, _) = build(&conn, &db, Some(&root), &c, None).unwrap();
        assert!(!p.supported && p.note.unwrap().contains("No ACC setup saved"));
        assert!(p.folder.unwrap().ends_with("porsche_992_gt3_r/Monza"));
        std::fs::write(root.join("porsche_992_gt3_r/Monza/race.json"), crate::accsetup::tests::P992_MONZA).unwrap();
        let (p, t) = build(&conn, &db, Some(&root), &c, None).unwrap();
        // No laps: nothing to change, but the base is read.
        assert!(p.supported && p.changes.is_empty() && t.is_some(), "{p:?}");
        assert_eq!((p.base_file.as_deref(), p.bases.clone(), p.ext.as_str()), (Some("race.json"), vec!["race.json".to_string()], "json"));
        drop(conn);
        let _ = std::fs::remove_file(&db);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn evo_and_missing_setups_are_explained() {
        let db = std::env::temp_dir().join(format!("laptrace-setupwrite-{}.db", std::process::id()));
        let _ = std::fs::remove_file(&db);
        let conn = crate::store::open(&db).unwrap();
        let evo = Combo { game: "evo".into(), track: "Kyalami".into(), layout: "GP".into(), car: "Ferrari 296 GT3".into(), base: None };
        let (p, t) = build(&conn, &db, None, &evo, None).unwrap();
        assert!(!p.supported && t.is_none() && p.note.unwrap().contains("EVO"));
        let ac = Combo { game: "ac".into(), track: "lilski_road_america".into(), layout: String::new(), car: "ks_mazda_mx5_cup".into(), base: None };
        let (p, _) = build(&conn, &db, None, &ac, None).unwrap();
        assert!(!p.supported && p.note.unwrap().contains("No setup recorded"));
        drop(conn);
        let _ = std::fs::remove_file(&db);
    }
}
