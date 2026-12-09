//! The RL driver in Assetto Corsa (#281), behind the real-driver feature (#259).
//!
//! **Controls.** The virtual pad is an Xbox 360 controller (left stick X =
//! steer, RT = throttle, LT = brake), so AC uses it best through its own X360
//! input method: no axis to bind, and AC's gamepad steering helpers (gamma,
//! filter, speed sensitivity, dead zone, rumble) set to neutral. On the user's
//! click, or by the night training loop (mlnight.rs, which restores them when
//! the night ends), `apply` backs up `Documents/Assetto Corsa/cfg/controls.ini`,
//! saves the preset as `cfg/controllers/savedsetups/laptrace RL.ini` (where
//! CM lists the user's presets) and writes it into controls.ini, which AC reads
//! when it starts. Only the keys of [`PRESET`] change; every other line, comment
//! and line ending stays byte for byte (the wheel's bindings are kept, unused
//! while the input method is X360). `restore` puts the backup back, and refuses
//! when controls.ini no longer holds the preset (changed in CM since), so it
//! never overwrites the user's own later changes. Both refuse while AC or CM
//! runs. Backups: `<data>/acrl-backups/<ms>/cfg/controls.ini`; a second apply
//! takes no backup, so the newest is always the user's own controls.
//!
//! **AC's start menu (#357).** Every AC session opens on its start menu (Drive,
//! Info, Setup) with the car held: neutral, brake 1.0, and no input read, pad
//! or wheel, until somebody clicks Drive. The night loop's Hotlap sat there for
//! 40 s at a time (2026-12-06): the pad was fine. The preset therefore also
//! turns on CSP's own "Force start" (`cfg/extension/gui.ini` `[BASIC]
//! FORCE_START=1`, which goes straight to driving), with the same backup and
//! restore: the file as it was (or "there was none") is kept beside the
//! controls, and restore puts it back only while FORCE_START is still the one
//! the preset wrote. **Gears:** the policy has none and AC's automatic gearbox
//! is Content Manager's assist (rewritten into assists.ini at every launch),
//! so drive.py shifts through the pad: `[GEARUP]`/`[GEARDN]` `XBOXBUTTON` =
//! A / X, AC's own X360 defaults, written explicitly.
//!
//! **Hotlap start.** The policy can only take over a moving car on its line;
//! AC's Hotlap session puts the car on the track at the track's
//! AC_HOTLAP_START_0 (Lime Rock: 1.3 m from fast_lane.ai, ~710 m before the
//! line) instead of the pit box. [`hotlap`] writes race.ini the way the
//! launcher (aclaunch.rs) does for practice, alone, then makes the session a
//! Hotlap (`TYPE=4`, `SPAWN_SET=HOTLAP_START`, as CM's HotlapProperties). From
//! there ml/laptrace_ml/ac_start.py launches the car onto the line and hands it
//! to the policy. The race.ini backup goes with the launcher's own
//! (`ac-backups`), so its "Restore race.ini" brings back the previous race.
//!
//! **Demo.** rldemo.rs calls [`ready`] and [`launch_hotlap`] for `ac-` combos.
//!
//! HTTP (gated by realdriver.rs): `GET /api/acrl?combo=` (status and what the
//! Hotlap would change in race.ini), `POST /api/acrl/controls/apply`,
//! `POST /api/acrl/controls/restore`.
//!
//! Development never touches the real files: the tests work on copies
//! (testdata/ac/controls-cm.ini is the game PC's controls.ini), and
//! `LAPTRACE_AC_DOCS` points a test server at a copied Documents folder.

use crate::aclaunch::{self, Content, Ini, Mode, Pick};
use crate::evolaunch;
use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::Duration;

pub const PRESET_NAME: &str = "laptrace RL";
pub const CONTROLS_INI: &str = "cfg/controls.ini";
pub const PRESET_FILE: &str = "cfg/controllers/savedsetups/laptrace RL.ini";
const AC_RUNNING: &str = "AC or Content Manager is running. Close it first: AC reads its controls when it starts.";

/// What the preset sets in controls.ini; nothing else changes.
pub const PRESET: &[(&str, &[(&str, &str)])] = &[
    ("HEADER", &[("INPUT_METHOD", "X360")]),
    (
        "X360",
        &[
            // the pad is the only XInput controller (the wheel is not one)
            ("JOYPAD_INDEX", "0"),
            ("STEER_THUMB", "LEFT"),
            ("STEER_GAMMA", "1"),
            ("STEER_FILTER", "0"),
            ("SPEED_SENSITIVITY", "0"),
            ("STEER_DEADZONE", "0"),
            // how fast AC's steering follows the stick: fastest
            ("STEER_SPEED", "1"),
            ("RUMBLE_INTENSITY", "0"),
        ],
    ),
    // drive.py shifts with the pad's A and X (ml/laptrace_ml/gears.py): AC's X360 defaults
    ("GEARUP", &[("XBOXBUTTON", "A")]),
    ("GEARDN", &[("XBOXBUTTON", "X")]),
    // The night loop restarts the session in AC through the pad (#357, mlrespawn.rs):
    // CSP's "Restart session" hotkey (`extension/config/data_controls_props.ini`
    // `__CM_RESET_SESSION="Restart session"`, handled by CSP per
    // `data_hotkeys_supported.txt`), on the right stick's click, which AC's X360
    // defaults leave free. CSP reads `XBOXBUTTON` with XInput names (dwrite.dll's
    // table: LSHOULDER, RSHOULDER, LTHUMB_PRESS, RTHUMB_PRESS, DPAD_*, ...).
    (RESTART_SECTION, &[("XBOXBUTTON", RESTART_BUTTON)]),
];

/// CSP's "Restart session" hotkey section in controls.ini.
pub const RESTART_SECTION: &str = "__CM_RESET_SESSION";
/// The pad button bound to it (CSP's XInput name).
pub const RESTART_BUTTON: &str = "RTHUMB_PRESS";
/// Sections added to the preset after it first shipped: a controls.ini with
/// the rest of the preset is still "on the preset" for the backup (it holds no
/// player controls to keep) and for restore.
const ADDED: &[&str] = &[RESTART_SECTION];

/// CSP's UI settings, where "Force start" lives.
pub const CSP_GUI: &str = "cfg/extension/gui.ini";
/// In a backup: there was no gui.ini before the preset (restore removes it).
const CSP_GUI_ABSENT: &str = "cfg/extension/gui.ini.absent";
/// A backup of gui.ini once put back (kept, but never restored twice).
const CSP_GUI_DONE: &str = "cfg/extension/gui.ini.restored";
/// CSP's "Force start": straight to driving, no start menu waiting for a click on Drive.
pub const FORCE_START: (&str, &str, &str) = ("BASIC", "FORCE_START", "1");

/// Does CSP's gui.ini skip AC's start menu?
pub fn start_forced(gui: &str) -> bool {
    Ini::parse(gui).get(FORCE_START.0, FORCE_START.1).is_some_and(|v| v == FORCE_START.2)
}

/// gui.ini with Force start on; every other byte as it was.
pub fn force_start(gui: &str) -> String {
    set_keys(gui, FORCE_START.0, &[(FORCE_START.1, FORCE_START.2)])
}

// ------------------------------------------------------------------ controls.ini

/// The key of an `key=value ; comment` line.
fn key_of(line: &str) -> Option<&str> {
    let l = line.split(';').next()?.trim();
    let (k, _) = l.split_once('=')?;
    Some(k.trim())
}

fn header_of(line: &str) -> Option<&str> {
    line.split(';').next()?.trim().strip_prefix('[')?.split(']').next()
}

/// Set `kv` in `section`, every other byte as it was: matching lines are
/// rewritten, missing keys go after the section's last key, a missing section
/// at the end. Line endings follow the file (CRLF when it has any).
pub fn set_keys(text: &str, section: &str, kv: &[(&str, &str)]) -> String {
    let nl = if text.contains("\r\n") || text.is_empty() { "\r\n" } else { "\n" };
    let mut lines: Vec<String> = text.split_inclusive('\n').map(str::to_string).collect();
    let body = |l: &str| l.trim_end_matches(['\r', '\n']).to_string();
    let start = lines.iter().position(|l| header_of(l).is_some_and(|h| h.eq_ignore_ascii_case(section)));
    let Some(start) = start else {
        let mut out = text.to_string();
        if !out.is_empty() && !out.ends_with('\n') {
            out.push_str(nl);
        }
        out.push_str(&format!("[{section}]{nl}"));
        for (k, v) in kv {
            out.push_str(&format!("{k}={v}{nl}"));
        }
        out.push_str(nl);
        return out;
    };
    let end = lines[start + 1..].iter().position(|l| header_of(l).is_some()).map_or(lines.len(), |i| start + 1 + i);
    let mut missing = Vec::new();
    for (k, v) in kv {
        match (start + 1..end).find(|&i| key_of(&lines[i]).is_some_and(|x| x.eq_ignore_ascii_case(k))) {
            Some(i) => {
                let ending = &lines[i][body(&lines[i]).len()..];
                let key = key_of(&lines[i]).unwrap().to_string();
                lines[i] = format!("{key}={v}{}", if ending.is_empty() { nl } else { ending });
            }
            None => missing.push(format!("{k}={v}{nl}")),
        }
    }
    let last_key = (start..end).rev().find(|&i| i == start || key_of(&lines[i]).is_some()).unwrap_or(start);
    if !missing.is_empty() && !lines[last_key].ends_with('\n') {
        lines[last_key].push_str(nl);
    }
    for (j, m) in missing.into_iter().enumerate() {
        lines.insert(last_key + 1 + j, m);
    }
    lines.concat()
}

/// controls.ini with the preset in it.
pub fn preset(text: &str) -> String {
    PRESET.iter().fold(text.to_string(), |t, (s, kv)| set_keys(&t, s, kv))
}

/// Does controls.ini hold the preset (every key of it)?
pub fn is_applied(text: &str) -> bool {
    holds(text, true)
}

/// Is controls.ini on the preset, maybe one written before [`ADDED`] (no backup
/// to take: they are not the player's controls; restore may put them back)?
pub fn holds_preset(text: &str) -> bool {
    holds(text, false)
}

fn holds(text: &str, all: bool) -> bool {
    let ini = Ini::parse(text);
    PRESET.iter().filter(|(s, _)| all || !ADDED.contains(s)).all(|(s, kv)| kv.iter().all(|(k, v)| ini.get(s, k).is_some_and(|x| x.parse::<f64>().ok().zip(v.parse::<f64>().ok()).map_or(x.eq_ignore_ascii_case(v), |(a, b)| a == b))))
}

#[derive(Clone, Debug)]
pub struct Dirs {
    /// `Documents/Assetto Corsa` (or LAPTRACE_AC_DOCS).
    pub docs: Option<PathBuf>,
    pub backups: PathBuf,
}

impl Dirs {
    pub fn new(app: &crate::Shared) -> Dirs {
        Dirs { docs: aclaunch::Dirs::new(app).docs, backups: app.db_path.parent().map(Path::to_path_buf).unwrap_or_default().join("acrl-backups") }
    }

    fn docs(&self) -> Result<&Path, String> {
        self.docs.as_deref().ok_or_else(|| "AC's Documents folder was not found: start AC once from Steam.".to_string())
    }
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Written {
    /// The backup taken (unix ms), if any.
    pub backup: Option<u64>,
    pub changed: Vec<String>,
}

fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(p) = path.parent() {
        std::fs::create_dir_all(p).map_err(|e| format!("{}: {e}", p.display()))?;
    }
    let tmp = path.with_extension("laptrace-tmp");
    std::fs::write(&tmp, bytes).and_then(|_| std::fs::rename(&tmp, path)).map_err(|e| format!("write {}: {e}", path.display()))?;
    if std::fs::read(path).ok().as_deref() != Some(bytes) {
        return Err(format!("{} did not read back as written; restore the backup.", path.display()));
    }
    Ok(())
}

/// Copy `docs/rel` to `backups/<now ms>/rel`; the stamp.
fn backup(docs: &Path, backups: &Path, rel: &str) -> Result<u64, String> {
    let ts = new_stamp(backups);
    backup_into(docs, backups, ts, rel)?;
    Ok(ts)
}

fn new_stamp(backups: &Path) -> u64 {
    let mut ts = evolaunch::now_ms();
    while backups.join(ts.to_string()).exists() {
        ts += 1;
    }
    ts
}

fn backup_into(docs: &Path, backups: &Path, ts: u64, rel: &str) -> Result<(), String> {
    let bytes = std::fs::read(docs.join(rel)).map_err(|e| format!("{rel}: {e}"))?;
    let to = backups.join(ts.to_string()).join(rel);
    std::fs::create_dir_all(to.parent().unwrap()).map_err(|e| format!("backup: {e}"))?;
    std::fs::write(&to, bytes).map_err(|e| format!("backup: {e}"))
}

/// The newest backup stamp holding any of `rels`, and which.
fn newest_with<'a>(backups: &Path, rels: &[&'a str]) -> Option<(u64, &'a str)> {
    evolaunch::backups(backups).into_iter().find_map(|ts| rels.iter().find(|r| backups.join(ts.to_string()).join(r).exists()).map(|r| (ts, *r)))
}

fn read_text(p: &Path) -> Result<String, String> {
    std::fs::read(p).map(|b| String::from_utf8_lossy(&b).into_owned()).map_err(|e| format!("{}: {e}", p.display()))
}

/// Back up what is not on the preset yet (controls.ini, CSP's gui.ini or the
/// fact it did not exist, in one stamp), save the preset file, write the preset
/// into controls.ini and Force start into gui.ini.
pub fn apply(d: &Dirs, running: bool) -> Result<Written, String> {
    if running {
        return Err(AC_RUNNING.into());
    }
    let docs = d.docs()?;
    let path = docs.join(CONTROLS_INI);
    if !path.is_file() {
        return Err("controls.ini not found: start AC once (or set up your controls in Content Manager) first.".into());
    }
    let old = read_text(&path)?;
    let new = preset(&old);
    let gui_path = docs.join(CSP_GUI);
    let gui_old = if gui_path.is_file() { Some(read_text(&gui_path)?) } else { None };
    let gui_new = force_start(gui_old.as_deref().unwrap_or(""));
    let mut out = Written { backup: None, changed: vec![] };
    let gui_todo = !gui_old.as_deref().is_some_and(start_forced);
    let keep = !holds_preset(&old);
    if keep || gui_todo {
        let ts = new_stamp(&d.backups);
        if keep {
            backup_into(docs, &d.backups, ts, CONTROLS_INI)?;
        }
        if gui_todo {
            match gui_old {
                Some(_) => backup_into(docs, &d.backups, ts, CSP_GUI)?,
                None => {
                    let to = d.backups.join(ts.to_string()).join(CSP_GUI_ABSENT);
                    std::fs::create_dir_all(to.parent().unwrap()).and_then(|_| std::fs::write(&to, b"")).map_err(|e| format!("backup: {e}"))?;
                }
            }
        }
        out.backup = Some(ts);
    }
    if std::fs::read(docs.join(PRESET_FILE)).ok().as_deref() != Some(new.as_bytes()) {
        write_atomic(&docs.join(PRESET_FILE), new.as_bytes())?;
        out.changed.push(PRESET_FILE.into());
    }
    if old != new {
        write_atomic(&path, new.as_bytes())?;
        out.changed.push(CONTROLS_INI.into());
    }
    if gui_todo {
        write_atomic(&gui_path, gui_new.as_bytes())?;
        out.changed.push(CSP_GUI.into());
    }
    Ok(out)
}

/// Put the newest backup of controls.ini back, when controls.ini still holds
/// the preset, and CSP's gui.ini as it was before the preset, when Force start
/// is still on and a backup of it waits (a restored one is renamed, so a
/// Force start the user turns on later is never undone).
pub fn restore(d: &Dirs, running: bool) -> Result<Written, String> {
    if running {
        return Err(AC_RUNNING.into());
    }
    let docs = d.docs()?;
    let path = docs.join(CONTROLS_INI);
    let cur = read_text(&path)?;
    let mut out = Written { backup: None, changed: vec![] };
    let gui_path = docs.join(CSP_GUI);
    let gui_cur = read_text(&gui_path).ok();
    if gui_cur.as_deref().is_some_and(start_forced) {
        if let Some((ts, rel)) = newest_with(&d.backups, &[CSP_GUI, CSP_GUI_ABSENT, CSP_GUI_DONE]).filter(|(_, r)| *r != CSP_GUI_DONE) {
            let dir = d.backups.join(ts.to_string());
            if rel == CSP_GUI {
                let b = std::fs::read(dir.join(CSP_GUI)).map_err(|e| format!("backup {ts}: {e}"))?;
                write_atomic(&gui_path, &b)?;
            } else {
                std::fs::remove_file(&gui_path).map_err(|e| format!("{}: {e}", gui_path.display()))?;
            }
            std::fs::rename(dir.join(rel), dir.join(CSP_GUI_DONE)).map_err(|e| format!("backup {ts}: {e}"))?;
            out.backup = Some(ts);
            out.changed.push(CSP_GUI.into());
        }
    }
    if !holds_preset(&cur) {
        if !out.changed.is_empty() {
            return Ok(out);
        }
        return Err("controls.ini does not hold the laptrace RL preset (changed in Content Manager since?): nothing restored.".into());
    }
    let (ts, _) = newest_with(&d.backups, &[CONTROLS_INI]).ok_or("No backup of your controls yet.")?;
    let b = std::fs::read(d.backups.join(ts.to_string()).join(CONTROLS_INI)).map_err(|e| format!("backup {ts}: {e}"))?;
    write_atomic(&path, &b)?;
    out.backup = Some(ts);
    out.changed.insert(0, CONTROLS_INI.into());
    Ok(out)
}

// ------------------------------------------------------------------ race.ini: Hotlap

/// The content's track layout and car for a combo id (data.py's combo_id).
pub fn find_combo(c: &Content, combo: &str) -> Option<(String, String)> {
    for t in &c.tracks {
        for car in &c.cars {
            if crate::rldemo::combo_id("ac", &t.id, &t.layout, &car.id) == combo {
                return Some((t.key.clone(), car.id.clone()));
            }
        }
    }
    None
}

/// race.ini for a Hotlap of the combo: the launcher's practice alone, then a
/// Hotlap session from the track's hotlap spawn point.
pub fn hotlap(old: &Ini, c: &Content, combo: &str, skins_of: &dyn Fn(&str) -> Vec<aclaunch::Skin>) -> Result<Ini, String> {
    let (track, car) = find_combo(c, combo).ok_or(format!("{combo} is not in AC's content (track, layout and car)."))?;
    let pick = Pick { mode: Some(Mode::Practice), car: Some(car), track: Some(track), ai: Some(0), ..Pick::default() };
    let mut f = aclaunch::edit(old, &aclaunch::resolve(&pick, old, c, skins_of)?);
    // CM's HotlapProperties: one session, type Hotlap, spawned at HOTLAP_START.
    for (k, v) in [("NAME", "Hotlap"), ("TYPE", "4"), ("DURATION_MINUTES", "0"), ("SPAWN_SET", "HOTLAP_START")] {
        f.set("SESSION_0", k, v);
    }
    f.set("RACE", "CARS", 1);
    Ok(f)
}

fn read_race(docs: &Path) -> Result<Ini, String> {
    match std::fs::read(docs.join(aclaunch::RACE_INI)) {
        Ok(b) => Ok(Ini::parse(&String::from_utf8_lossy(&b))),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Ini::default()),
        Err(e) => Err(format!("race.ini: {e}")),
    }
}

/// The RL driver's car setup for a car and track, in AC's setups folder.
/// Edit or replace this file to tune the car the night trains in; with none, AC's default setup.
pub const SETUP_FILE: &str = "laptrace RL.ini";

/// A Windows path for a file inside the Wine prefix (`…/drive_c/x/y` → `C:\x\y`).
fn windows_path(p: &Path) -> Option<String> {
    let s = p.to_str()?;
    let i = s.find("/drive_c/")?;
    Some(format!("C:\\{}", s[i + "/drive_c/".len()..].replace('/', "\\")))
}

/// Load `setups/<car>/<track>/laptrace RL.ini` when there is one: `[CAR_0] SETUP` holds
/// its id under the car's setups (as CM writes it), `_EXT_SETUP_FILENAME` the full path (CSP).
fn with_setup(f: &mut Ini, docs: &Path) {
    let (Some(car), Some(track)) = (f.get("RACE", "MODEL").map(str::to_string), f.get("RACE", "TRACK").map(str::to_string)) else { return };
    let file = docs.join("setups").join(&car).join(&track).join(SETUP_FILE);
    if !file.is_file() {
        return;
    }
    f.set("CAR_0", "SETUP", format!("{track}\\{}", SETUP_FILE.to_lowercase()));
    if let Some(w) = windows_path(&file) {
        f.set("CAR_0", "_EXT_SETUP_FILENAME", w);
    }
}

/// race.ini as it is and as the Hotlap would have it.
pub fn plan_hotlap(d: &aclaunch::Dirs, combo: &str) -> Result<(Ini, Ini), String> {
    let docs = d.docs.as_deref().ok_or("AC's Documents folder was not found: start AC once from Steam.")?;
    let old = read_race(docs)?;
    let mut new = hotlap(&old, &aclaunch::content(&d.root), combo, &|car| aclaunch::read_skins(&d.root, car))?;
    with_setup(&mut new, docs);
    optimum_track(&mut new);
    Ok((old, new))
}

/// CM's "Optimum" track: full grip from the start, no randomness. The RL driver is
/// trained and compared on one grip level, so a race left on Green or Dusty in CM
/// must not carry over into its hotlap.
pub const OPTIMUM_TRACK: [(&str, u32); 4] = [("SESSION_START", 100), ("RANDOMNESS", 0), ("LAP_GAIN", 1), ("SESSION_TRANSFER", 100)];

fn optimum_track(f: &mut Ini) {
    for (k, v) in OPTIMUM_TRACK {
        f.set("DYNAMIC_TRACK", k, v);
    }
}

/// Back race.ini up (with the launcher's backups) and write the Hotlap.
pub fn write_hotlap(d: &aclaunch::Dirs, combo: &str, running: bool) -> Result<Written, String> {
    if running {
        return Err("AC or Content Manager is running. Close it first.".into());
    }
    let (_, new) = plan_hotlap(d, combo)?;
    let docs = d.docs.as_deref().unwrap();
    let path = docs.join(aclaunch::RACE_INI);
    let text = new.text();
    if std::fs::read(&path).ok().as_deref() == Some(text.as_bytes()) {
        return Ok(Written { backup: None, changed: vec![] });
    }
    let backup = if path.is_file() { Some(backup(docs, &d.backups, aclaunch::RACE_INI)?) } else { None };
    write_atomic(&path, text.as_bytes())?;
    Ok(Written { backup, changed: vec![aclaunch::RACE_INI.into()] })
}

// ------------------------------------------------------------------ the demo (rldemo.rs)

/// Is AC set up for the RL driver now: controls.ini on the preset and CSP's
/// Force start on (else the car waits on AC's start menu)?
pub fn applied(app: &crate::Shared) -> bool {
    Dirs::new(app).docs.is_some_and(|d| docs_applied(&d))
}

fn docs_applied(docs: &Path) -> bool {
    read_text(&docs.join(CONTROLS_INI)).is_ok_and(|t| is_applied(&t)) && read_text(&docs.join(CSP_GUI)).is_ok_and(|t| start_forced(&t))
}

/// Why the demo cannot start AC for this combo, or Ok.
pub fn ready(app: &crate::Shared, combo: &str) -> Result<(), String> {
    let d = Dirs::new(app);
    let docs = d.docs()?;
    if !docs_applied(docs) {
        return Err("AC: use the laptrace RL controls first (RL driver → Setup → AC controls).".into());
    }
    let ad = aclaunch::Dirs::new(app);
    find_combo(&aclaunch::content(&ad.root), combo).map(|_| ()).ok_or(format!("{combo} is not in AC's content."))
}

/// Write the Hotlap race.ini and start AC through CM (as the launcher does).
pub fn launch_hotlap(app: &crate::Shared, combo: &str) -> Result<u64, String> {
    ready(app, combo)?;
    if evolaunch::evo_running() {
        return Err("EVO is running. Close it first.".into());
    }
    let w = write_hotlap(&aclaunch::Dirs::new(app), combo, aclaunch::ac_running())?;
    eprintln!("laptrace-server: RL demo: Hotlap race.ini for {combo} (backup {:?})", w.backup);
    if std::env::var_os(aclaunch::DOCS_ENV).is_some() {
        return Err(format!("{} is set, so race.ini was written there and AC was not started.", aclaunch::DOCS_ENV));
    }
    aclaunch::launch()
}

// ------------------------------------------------------------------ HTTP

#[derive(Serialize)]
pub struct Status {
    /// The Documents folder found.
    pub docs: Option<String>,
    pub input_method: Option<String>,
    /// controls.ini holds the laptrace RL preset.
    pub applied: bool,
    /// CSP's Force start is on (AC drives off without its start menu).
    pub start_forced: bool,
    pub preset_saved: bool,
    /// The newest backup of the user's controls (unix ms).
    pub backup: Option<u64>,
    pub ac_running: bool,
    pub preset_name: &'static str,
    pub preset: Vec<(String, String)>,
    /// What the Hotlap would change in race.ini, for `combo`.
    pub hotlap: Option<Vec<String>>,
    pub hotlap_error: Option<String>,
}

fn status(app: &crate::Shared, combo: Option<&str>) -> Status {
    let d = Dirs::new(app);
    let text = d.docs.as_ref().and_then(|p| read_text(&p.join(CONTROLS_INI)).ok());
    let (hotlap, hotlap_error) = match combo.filter(|c| c.starts_with("ac-")) {
        None => (None, None),
        Some(c) => match plan_hotlap(&aclaunch::Dirs::new(app), c) {
            Ok((old, new)) => (Some(aclaunch::diff(&old, &new)), None),
            Err(e) => (None, Some(e)),
        },
    };
    Status {
        docs: d.docs.as_ref().map(|p| p.display().to_string()),
        input_method: text.as_deref().and_then(|t| Ini::parse(t).get("HEADER", "INPUT_METHOD").map(str::to_string)),
        applied: text.as_deref().is_some_and(is_applied),
        start_forced: d.docs.as_ref().and_then(|p| read_text(&p.join(CSP_GUI)).ok()).is_some_and(|t| start_forced(&t)),
        preset_saved: d.docs.as_ref().is_some_and(|p| p.join(PRESET_FILE).is_file()),
        backup: evolaunch::backups(&d.backups).first().copied(),
        ac_running: aclaunch::ac_running(),
        preset_name: PRESET_NAME,
        preset: PRESET
            .iter()
            .flat_map(|(s, kv)| kv.iter().map(move |(k, v)| (format!("[{s}] {k}"), v.to_string())))
            .chain([(format!("CSP gui.ini [{}] {}", FORCE_START.0, FORCE_START.1), FORCE_START.2.to_string())])
            .collect(),
        hotlap,
        hotlap_error,
    }
}

#[derive(Deserialize)]
struct StatusQuery {
    combo: Option<String>,
}

type Err = (StatusCode, String);

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Result<T, String> + Send + 'static) -> Result<Json<T>, Err> {
    tokio::task::spawn_blocking(f).await.map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?.map(Json).map_err(|e| (StatusCode::CONFLICT, e))
}

async fn status_http(State(app): State<crate::Shared>, Query(q): Query<StatusQuery>) -> Result<Json<Status>, Err> {
    blocking(move || Ok(status(&app, q.combo.as_deref()))).await
}

async fn apply_http(State(app): State<crate::Shared>) -> Result<Json<Written>, Err> {
    blocking(move || {
        let w = apply(&Dirs::new(&app), aclaunch::ac_running())?;
        eprintln!("laptrace-server: AC controls: laptrace RL preset written (backup {:?}, {:?})", w.backup, w.changed);
        Ok(w)
    })
    .await
}

async fn restore_http(State(app): State<crate::Shared>) -> Result<Json<Written>, Err> {
    blocking(move || {
        let w = restore(&Dirs::new(&app), aclaunch::ac_running())?;
        eprintln!("laptrace-server: AC controls: restored backup {:?}", w.backup);
        Ok(w)
    })
    .await
}

pub fn routes() -> Router<crate::Shared> {
    Router::new()
        .route("/api/acrl", get(status_http))
        .route("/api/acrl/controls/apply", post(apply_http))
        .route("/api/acrl/controls/restore", post(restore_http))
}

/// How long AC + CM may take from the launch to telemetry (rldemo.rs).
pub const LIVE_WAIT: Duration = Duration::from_secs(180);

// ------------------------------------------------------------------ tests

#[cfg(test)]
mod tests {
    use super::*;
    use crate::aclaunch::{Car, Skin, Track};
    use crate::rldemo::{self, Demo, Env, Fake, Outcome, Phase, RlLap};

    /// The game PC's controls.ini (CM, a Moza R5 bound as the wheel), 2026-12-03.
    const CONTROLS: &str = include_str!("../testdata/ac/controls-cm.ini");
    const RACE: &str = include_str!("../testdata/ac/race-cm.ini");
    const COMBO: &str = "ac-rt_lime_rock_park-no_chicane-ks_mazda_mx5_cup";
    const MODEL: &str = "/m/2026-12-02/ac-rt_lime_rock_park-no_chicane-ks_mazda_mx5_cup.rl.pt";

    fn scratch(name: &str) -> Dirs {
        let top = std::env::temp_dir().join(format!("laptrace-acrl-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&top);
        let d = Dirs { docs: Some(top.join("docs")), backups: top.join("data/acrl-backups") };
        let p = d.docs.as_ref().unwrap().join(CONTROLS_INI);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(&p, CONTROLS).unwrap();
        d
    }

    fn cleanup(d: &Dirs) {
        std::fs::remove_dir_all(d.docs.as_ref().unwrap().parent().unwrap()).unwrap();
    }

    fn controls(d: &Dirs) -> String {
        std::fs::read_to_string(d.docs.as_ref().unwrap().join(CONTROLS_INI)).unwrap()
    }

    #[test]
    fn the_preset_changes_only_its_keys() {
        assert!(!is_applied(CONTROLS));
        let new = preset(CONTROLS);
        assert!(is_applied(&new));
        let ini = Ini::parse(&new);
        assert_eq!(ini.get("HEADER", "INPUT_METHOD"), Some("X360"));
        assert_eq!(ini.get("X360", "STEER_GAMMA"), Some("1"));
        assert_eq!(ini.get("X360", "JOYPAD_INDEX"), Some("0"));
        // the wheel's bindings and every comment stay
        assert_eq!(ini.get("STEER", "AXLE"), Some("0"));
        assert!(new.contains("KEY=0x4C ; L\r\n"));
        assert!(!new.replace("\r\n", "").contains('\n'), "CRLF throughout");
        // The restart key (#357) is the one line added: the section has no XBOXBUTTON yet.
        assert_eq!(ini.get(RESTART_SECTION, "XBOXBUTTON"), Some(RESTART_BUTTON));
        assert!(new.contains("[__CM_RESET_SESSION]\r\nBUTTON=-1\r\nBUTTON_MODIFICATOR=-1\r\nJOY=-1\r\nKEY=-1\r\nXBOXBUTTON=RTHUMB_PRESS\r\n\r\n"), "after the section's last key");
        let without = new.replacen("XBOXBUTTON=RTHUMB_PRESS\r\n", "", 1);
        let old_lines: Vec<&str> = CONTROLS.lines().collect();
        let new_lines: Vec<&str> = without.lines().collect();
        assert_eq!(old_lines.len(), new_lines.len(), "every other key exists: changed in place");
        let changed: Vec<(&str, &str)> = old_lines.iter().zip(&new_lines).filter(|(a, b)| a != b).map(|(a, b)| (*a, *b)).collect();
        assert_eq!(
            changed,
            [
                ("INPUT_METHOD=WHEEL", "INPUT_METHOD=X360"),
                ("RUMBLE_INTENSITY=1", "RUMBLE_INTENSITY=0"),
                ("SPEED_SENSITIVITY=0.5", "SPEED_SENSITIVITY=0"),
                ("STEER_DEADZONE=0.05", "STEER_DEADZONE=0"),
                ("STEER_FILTER=0.600999", "STEER_FILTER=0"),
                ("STEER_GAMMA=3.01", "STEER_GAMMA=1"),
                ("STEER_SPEED=0.2", "STEER_SPEED=1"),
            ]
        );
        assert_eq!(preset(&new), new, "idempotent");
    }

    #[test]
    fn set_keys_adds_what_is_missing() {
        let t = "[A]\r\nX=1 ; one\r\n\r\n[B]\r\nY=2\r\n";
        assert_eq!(set_keys(t, "A", &[("X", "5"), ("Z", "9")]), "[A]\r\nX=5\r\nZ=9\r\n\r\n[B]\r\nY=2\r\n");
        assert_eq!(set_keys(t, "C", &[("K", "v")]), format!("{t}[C]\r\nK=v\r\n\r\n"));
        assert_eq!(set_keys("[A]\nX=1", "A", &[("Y", "2")]), "[A]\nX=1\nY=2\n");
        assert_eq!(set_keys("", "A", &[("Y", "2")]), "[A]\r\nY=2\r\n\r\n");
        assert!(is_applied(&preset("")));
        assert!(is_applied(&preset("[X360]\r\nSTEER_GAMMA=1.0\r\n")), "1.0 is 1");
    }

    #[test]
    fn apply_and_restore_round_trip_on_a_copy() {
        let d = scratch("round");
        assert_eq!(apply(&d, true), Err(AC_RUNNING.into()), "refused while AC runs");
        assert_eq!(restore(&d, false).unwrap_err(), "controls.ini does not hold the laptrace RL preset (changed in Content Manager since?): nothing restored.");
        assert_eq!(controls(&d), CONTROLS, "untouched");

        let w = apply(&d, false).unwrap();
        assert_eq!(w.changed, [PRESET_FILE, CONTROLS_INI, CSP_GUI]);
        let ts = w.backup.unwrap();
        assert_eq!(std::fs::read_to_string(d.backups.join(ts.to_string()).join(CONTROLS_INI)).unwrap(), CONTROLS);
        assert!(is_applied(&controls(&d)));
        assert!(d.backups.join(ts.to_string()).join(CSP_GUI_ABSENT).is_file(), "there was no gui.ini");
        assert!(start_forced(&gui(&d).unwrap()));
        assert!(docs_applied(d.docs.as_ref().unwrap()));
        assert_eq!(std::fs::read_to_string(d.docs.as_ref().unwrap().join(PRESET_FILE)).unwrap(), controls(&d), "the preset CM lists");
        assert!(!d.docs.as_ref().unwrap().join(CONTROLS_INI).with_extension("laptrace-tmp").exists());

        // again: nothing to write, no second backup (the newest stays the user's own)
        assert_eq!(apply(&d, false).unwrap(), Written { backup: None, changed: vec![] });
        assert_eq!(evolaunch::backups(&d.backups), [ts]);

        assert_eq!(restore(&d, true), Err(AC_RUNNING.into()));
        assert_eq!(restore(&d, false).unwrap(), Written { backup: Some(ts), changed: vec![CONTROLS_INI.into(), CSP_GUI.into()] });
        assert_eq!(controls(&d), CONTROLS, "byte for byte");
        assert_eq!(gui(&d), None, "gui.ini did not exist: removed again");
        // the preset file stays for CM's list; a second restore has nothing to undo
        assert!(d.docs.as_ref().unwrap().join(PRESET_FILE).is_file());
        assert!(restore(&d, false).is_err());
        cleanup(&d);
    }

    #[test]
    fn restore_never_overwrites_later_changes() {
        let d = scratch("later");
        apply(&d, false).unwrap();
        // the user loads another preset in CM: X360 off again
        let p = d.docs.as_ref().unwrap().join(CONTROLS_INI);
        std::fs::write(&p, controls(&d).replace("INPUT_METHOD=X360", "INPUT_METHOD=WHEEL")).unwrap();
        let before = controls(&d);
        // CSP's Force start still goes back; the controls are left as the user set them
        assert_eq!(restore(&d, false).unwrap().changed, [CSP_GUI]);
        assert_eq!(controls(&d), before);
        assert!(restore(&d, false).is_err(), "nothing of ours left");
        cleanup(&d);
    }

    fn gui(d: &Dirs) -> Option<String> {
        std::fs::read_to_string(d.docs.as_ref().unwrap().join(CSP_GUI)).ok()
    }

    /// The game PC's gui.ini (CSP 0.3.1), 2026-12-06.
    const GUI: &str = "[DRIVER_TAGS]\nENABLED=1\n\n[NEW_UI]\nDRAW_AC_APPS_WITH_NEW_UI=1\n\n[NEW_PAUSE_MENU]\nENABLED=1\nSHIFT_CAMERA=1\n\n";

    #[test]
    fn force_start_round_trip_keeps_the_users_gui_ini() {
        assert!(!start_forced(GUI));
        let f = force_start(GUI);
        assert!(start_forced(&f));
        assert!(f.starts_with(GUI) && f.ends_with("[BASIC]\nFORCE_START=1\n\n"), "{f:?}");
        assert!(!start_forced("[BASIC]\nFORCE_START=0 ; off\n"));
        assert!(start_forced(&force_start("[BASIC]\nFORCE_START=0 ; off\nHIDE_UI=0\n")));

        let d = scratch("gui");
        let gp = d.docs.as_ref().unwrap().join(CSP_GUI);
        std::fs::create_dir_all(gp.parent().unwrap()).unwrap();
        std::fs::write(&gp, GUI).unwrap();
        let ts = apply(&d, false).unwrap().backup.unwrap();
        assert_eq!(std::fs::read_to_string(d.backups.join(ts.to_string()).join(CSP_GUI)).unwrap(), GUI);
        assert!(start_forced(&gui(&d).unwrap()));
        restore(&d, false).unwrap();
        assert_eq!(gui(&d).unwrap(), GUI, "byte for byte");

        // the user turns Force start on himself later: the preset neither backs it up nor undoes it
        std::fs::write(&gp, force_start(GUI)).unwrap();
        let w = apply(&d, false).unwrap();
        assert!(!w.changed.contains(&CSP_GUI.to_string()));
        assert!(!d.backups.join(w.backup.unwrap().to_string()).join(CSP_GUI).exists());
        assert_eq!(restore(&d, false).unwrap().changed, [CONTROLS_INI]);
        assert_eq!(gui(&d).unwrap(), force_start(GUI), "his own Force start stays");
        cleanup(&d);
    }

    #[test]
    fn an_older_apply_without_force_start_is_completed() {
        // the preset as it was before #357's fix: controls switched, gui.ini untouched
        let d = scratch("older");
        let p = d.docs.as_ref().unwrap().join(CONTROLS_INI);
        let ts0 = backup(d.docs.as_ref().unwrap(), &d.backups, CONTROLS_INI).unwrap();
        std::fs::write(&p, preset(CONTROLS)).unwrap();
        std::fs::create_dir_all(d.docs.as_ref().unwrap().join(PRESET_FILE).parent().unwrap()).unwrap();
        std::fs::write(d.docs.as_ref().unwrap().join(PRESET_FILE), preset(CONTROLS)).unwrap();
        assert!(!docs_applied(d.docs.as_ref().unwrap()), "not ready: AC would wait on its start menu");
        let w = apply(&d, false).unwrap();
        assert_eq!(w.changed, [CSP_GUI]);
        assert!(!d.backups.join(w.backup.unwrap().to_string()).join(CONTROLS_INI).exists(), "the controls backup stays the user's");
        assert!(docs_applied(d.docs.as_ref().unwrap()));
        let r = restore(&d, false).unwrap();
        assert_eq!(r.changed, [CONTROLS_INI, CSP_GUI]);
        assert_eq!(r.backup, Some(ts0), "controls from the older backup");
        assert_eq!(controls(&d), CONTROLS);
        assert_eq!(gui(&d), None);
        cleanup(&d);
    }

    /// The preset as the night loop left it before the restart key (#357, 2026-12-06):
    /// the key is added without a new controls backup, and restore still brings the player's back.
    #[test]
    fn a_preset_without_the_restart_key_is_completed() {
        let d = scratch("norestart");
        let docs = d.docs.clone().unwrap();
        let p = docs.join(CONTROLS_INI);
        let w0 = apply(&d, false).unwrap();
        let ts0 = w0.backup.unwrap();
        let older = Ini::parse(&controls(&d));
        assert_eq!(older.get(RESTART_SECTION, "XBOXBUTTON"), Some(RESTART_BUTTON));
        // as the older preset wrote it: everything but the restart key
        let mut text = CONTROLS.to_string();
        for (sec, kv) in PRESET.iter().filter(|(s, _)| !ADDED.contains(s)) {
            text = set_keys(&text, sec, kv);
        }
        std::fs::write(&p, &text).unwrap();
        assert!(holds_preset(&text) && !is_applied(&text));
        assert!(!docs_applied(&docs), "the loop applies again");
        let w = apply(&d, false).unwrap();
        assert_eq!(w.backup, None, "no backup of a preset: the newest stays the player's");
        assert_eq!(w.changed, [CONTROLS_INI]);
        assert!(is_applied(&controls(&d)) && docs_applied(&docs));
        assert_eq!(evolaunch::backups(&d.backups), [ts0]);
        let r = restore(&d, false).unwrap();
        assert_eq!(r.backup, Some(ts0));
        assert_eq!(controls(&d), CONTROLS, "the player's, byte for byte");
        // and an older preset is restored too (restore before the new key was ever written)
        apply(&d, false).unwrap();
        std::fs::write(&p, &text).unwrap();
        assert_eq!(restore(&d, false).unwrap().changed, [CONTROLS_INI, CSP_GUI]);
        assert_eq!(controls(&d), CONTROLS);
        cleanup(&d);
    }

    #[test]
    fn the_preset_binds_the_gear_buttons() {
        let ini = Ini::parse(&preset(""));
        assert_eq!(ini.get("GEARUP", "XBOXBUTTON"), Some("A"));
        assert_eq!(ini.get("GEARDN", "XBOXBUTTON"), Some("X"));
        // the game PC's file has them already: switching changes nothing there
        assert_eq!(Ini::parse(CONTROLS).get("GEARUP", "XBOXBUTTON"), Some("A"));
    }

    #[test]
    fn apply_needs_the_documents() {
        assert!(apply(&Dirs { docs: None, backups: PathBuf::from("/nonexistent") }, false).unwrap_err().contains("Documents"));
        let d = scratch("missing");
        std::fs::remove_file(d.docs.as_ref().unwrap().join(CONTROLS_INI)).unwrap();
        assert!(apply(&d, false).unwrap_err().contains("controls.ini not found"));
        assert!(!d.backups.exists());
        cleanup(&d);
    }

    // ---------------------------------------------------------------- Hotlap

    fn lime_rock() -> Content {
        let track = |layout: &str| Track {
            key: format!("rt_lime_rock_park|{layout}"),
            id: "rt_lime_rock_park".into(),
            layout: layout.into(),
            name: "Lime Rock Park".into(),
            country: "USA".into(),
            length_m: Some(2359),
            pits: Some(20),
            ai: true,
            preview: true,
            outline: true,
            geo: None,
        };
        let car = |id: &str| Car { id: id.into(), name: id.into(), brand: "Mazda".into(), class: "race".into(), year: None, power: String::new(), weight: String::new(), skin: "00_official".into(), skins: 2, stats: Default::default() };
        Content { cars: vec![car("ks_mazda_mx5_cup"), car("ks_mazda_mx5_nd")], tracks: vec![track("chicane"), track("no_chicane")], weather: vec![] }
    }

    fn skins(_: &str) -> Vec<Skin> {
        ["00_official", "04_cup_29"].map(|s| Skin { id: s.into(), name: s.into(), driver: String::new(), country: String::new(), number: String::new() }).into()
    }

    #[test]
    fn finds_the_combo_in_the_content() {
        assert_eq!(find_combo(&lime_rock(), COMBO), Some(("rt_lime_rock_park|no_chicane".into(), "ks_mazda_mx5_cup".into())));
        assert_eq!(find_combo(&lime_rock(), "ac-rt_lime_rock_park-chicane-ks_mazda_mx5_nd").map(|x| x.1), Some("ks_mazda_mx5_nd".into()));
        assert_eq!(find_combo(&lime_rock(), "ac-spa-default-ks_mazda_mx5_cup"), None);
    }

    #[test]
    fn hotlap_race_ini_for_lime_rock_mx5() {
        // From CM's 16-car race at Road America: a Hotlap at Lime Rock, alone.
        let old = Ini::parse(RACE);
        let new = hotlap(&old, &lime_rock(), COMBO, &skins).unwrap();
        let s0: Vec<(&str, &str)> = new.section("SESSION_0").unwrap().iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
        assert_eq!(s0, [("NAME", "Hotlap"), ("TYPE", "4"), ("DURATION_MINUTES", "0"), ("SPAWN_SET", "HOTLAP_START")]);
        assert_eq!(new.get("RACE", "TRACK"), Some("rt_lime_rock_park"));
        assert_eq!(new.get("RACE", "CONFIG_TRACK"), Some("no_chicane"));
        assert_eq!(new.get("RACE", "MODEL"), Some("ks_mazda_mx5_cup"));
        assert_eq!(new.get("RACE", "CARS"), Some("1"));
        assert_eq!(new.get("CAR_0", "MODEL"), Some("-"));
        assert!(new.section("CAR_1").is_none() && new.section("SESSION_1").is_none(), "alone, one session");
        for s in ["REMOTE", "REPLAY", "BENCHMARK"] {
            assert_eq!(new.get(s, "ACTIVE"), Some("0"), "{s}");
        }
        assert_eq!(new.get("GHOST_CAR", "ENABLED"), Some("0"));
        // the driver's name and the rest of CM's file carried over
        assert_eq!(new.get("CAR_0", "DRIVER_NAME"), old.get("CAR_0", "DRIVER_NAME"));
        let d = aclaunch::diff(&old, &new);
        assert!(d.iter().any(|l| l.contains("[SESSION_0] SPAWN_SET") && l.ends_with("HOTLAP_START")), "{d:?}");
        assert!(hotlap(&old, &lime_rock(), "ac-spa-default-ks_mazda_mx5_cup", &skins).unwrap_err().contains("not in AC's content"));
        // An empty race.ini works too.
        let fresh = hotlap(&Ini::default(), &lime_rock(), COMBO, &skins).unwrap();
        assert_eq!(fresh.get("SESSION_0", "TYPE"), Some("4"));
    }

    #[test]
    fn the_rl_setup_is_loaded_when_there_is_one() {
        let top = std::env::temp_dir().join(format!("laptrace-acrl-setup-{}", std::process::id())).join("pfx/drive_c/users/steamuser/Documents/Assetto Corsa");
        let mut f = hotlap(&Ini::parse(RACE), &lime_rock(), COMBO, &skins).unwrap();
        with_setup(&mut f, &top);
        assert_eq!(f.get("CAR_0", "SETUP"), Some(""), "none there");
        let file = top.join("setups/ks_mazda_mx5_cup/rt_lime_rock_park").join(SETUP_FILE);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, "[FUEL]\nVALUE=15\n").unwrap();
        with_setup(&mut f, &top);
        assert_eq!(f.get("CAR_0", "SETUP"), Some("rt_lime_rock_park\\laptrace rl.ini"));
        assert_eq!(f.get("CAR_0", "_EXT_SETUP_FILENAME"), Some("C:\\users\\steamuser\\Documents\\Assetto Corsa\\setups\\ks_mazda_mx5_cup\\rt_lime_rock_park\\laptrace RL.ini"));
        std::fs::remove_dir_all(top.ancestors().nth(6).unwrap()).unwrap();
    }

    #[test]
    fn write_hotlap_backs_up_race_ini() {
        let top = std::env::temp_dir().join(format!("laptrace-acrl-hot-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&top);
        let put = |p: PathBuf, t: &[u8]| {
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, t).unwrap();
        };
        let d = aclaunch::Dirs { root: top.join("game"), docs: Some(top.join("docs")), backups: top.join("data/ac-backups") };
        let c = d.root.join("content");
        put(c.join("cars/ks_mazda_mx5_cup/ui/ui_car.json"), b"{\"name\":\"Mazda MX5 Cup\"}");
        put(c.join("cars/ks_mazda_mx5_cup/skins/00_official/preview.jpg"), b"x");
        put(c.join("tracks/rt_lime_rock_park/ui/no_chicane/ui_track.json"), b"{\"name\":\"Lime Rock\",\"pitboxes\":\"20\"}");
        put(c.join("tracks/rt_lime_rock_park/models_no_chicane.ini"), b"x");
        put(c.join("tracks/rt_lime_rock_park/no_chicane/ai/fast_lane.ai"), b"x");
        put(top.join("docs").join(aclaunch::RACE_INI), RACE.as_bytes());
        assert!(write_hotlap(&d, COMBO, true).is_err());
        let w = write_hotlap(&d, COMBO, false).unwrap();
        assert_eq!(std::fs::read_to_string(d.backups.join(w.backup.unwrap().to_string()).join(aclaunch::RACE_INI)).unwrap(), RACE);
        let now = Ini::parse(&std::fs::read_to_string(top.join("docs").join(aclaunch::RACE_INI)).unwrap());
        assert_eq!(now.get("SESSION_0", "SPAWN_SET"), Some("HOTLAP_START"));
        for (k, v) in OPTIMUM_TRACK {
            assert_eq!(now.get("DYNAMIC_TRACK", k), Some(v.to_string().as_str()), "Optimum track: {k}");
        }
        assert_eq!(write_hotlap(&d, COMBO, false).unwrap(), Written { backup: None, changed: vec![] });
        assert_eq!(now.get("CAR_0", "SETUP"), Some(""), "no RL setup: AC's default");
        // the launcher's restore brings the previous race back
        evolaunch::restore(&evolaunch::Dirs { saved: top.join("docs"), backups: d.backups.clone(), since_ms: 0 }, false).unwrap();
        assert_eq!(std::fs::read_to_string(top.join("docs").join(aclaunch::RACE_INI)).unwrap(), RACE);
        std::fs::remove_dir_all(&top).unwrap();
    }

    #[test]
    fn hotlap_forces_the_optimum_track() {
        // A race left on CM's "Green" track (start 86 %, randomness 2) must not reach the RL hotlap.
        let green = RACE.replace("SESSION_START=100", "SESSION_START=86").replace("RANDOMNESS=0", "RANDOMNESS=2").replace("SESSION_TRANSFER=100", "SESSION_TRANSFER=50");
        let mut f = Ini::parse(&green);
        assert_eq!(f.get("DYNAMIC_TRACK", "SESSION_START"), Some("86"));
        optimum_track(&mut f);
        for (k, v) in OPTIMUM_TRACK {
            assert_eq!(f.get("DYNAMIC_TRACK", k), Some(v.to_string().as_str()), "{k}");
        }
    }

    /// The real files, COPIED out of the Proton prefix first (never the prefix itself):
    /// `cp -r "<prefix>/drive_c/users/steamuser/Documents/Assetto Corsa" /tmp/acrl-docs`, then
    /// `LAPTRACE_ACRL_DOCS_COPY=/tmp/acrl-docs LAPTRACE_AC_ROOT=/…/assettocorsa cargo test -p laptrace-server acrl::tests::real -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn real_copy() {
        let docs = PathBuf::from(std::env::var("LAPTRACE_ACRL_DOCS_COPY").expect("a COPY of Documents/Assetto Corsa"));
        assert!(!docs.to_string_lossy().contains("compatdata"), "a copy, never the Proton prefix");
        let d = Dirs { docs: Some(docs.clone()), backups: docs.join("../acrl-backups") };
        let before = std::fs::read(docs.join(CONTROLS_INI)).unwrap();
        let w = apply(&d, false).unwrap();
        println!("apply: {w:?}");
        let after = std::fs::read_to_string(docs.join(CONTROLS_INI)).unwrap();
        let old = String::from_utf8_lossy(&before).into_owned();
        for (a, b) in old.lines().zip(after.lines()).filter(|(a, b)| a != b) {
            println!("  {a}  ->  {b}");
        }
        assert!(is_applied(&after));
        restore(&d, false).unwrap();
        assert_eq!(std::fs::read(docs.join(CONTROLS_INI)).unwrap(), before, "restored byte for byte");
        if let Ok(root) = std::env::var("LAPTRACE_AC_ROOT") {
            let ad = aclaunch::Dirs { root: PathBuf::from(&root), docs: Some(docs.clone()), backups: docs.join("../ac-backups") };
            let (old, new) = plan_hotlap(&ad, COMBO).unwrap();
            println!("Hotlap at Lime Rock, MX5 Cup:\n{}", aclaunch::diff(&old, &new).join("\n"));
            let w = write_hotlap(&ad, COMBO, false).unwrap();
            println!("written to the copy: {w:?}");
            println!("{}", new.text());
        }
    }

    // ---------------------------------------------------------------- the demo, AC

    fn ac_fake() -> Fake {
        let mut f = Fake::new(COMBO);
        f.pitout = false; // AC starts on track: no pit-exit path needed
        f
    }

    fn tick(d: &mut Demo, f: &mut Fake, ms: u64) {
        f.advance(ms);
        d.tick(f);
    }

    #[test]
    fn ac_demo_launches_a_hotlap_and_drives_from_the_track() {
        let mut f = ac_fake();
        assert_eq!(rldemo::check(&f, MODEL), Ok(COMBO.to_string()));
        let mut d = Demo::start(&mut f, 1, MODEL, Some(1)).unwrap();
        assert_eq!(f.launched, 1);
        assert_eq!(f.launched_combo.as_deref(), Some(COMBO));
        assert_eq!(d.view().phase, Phase::Launch);
        assert!(!d.view().launch_skipped);
        assert!(d.view().doing.contains("Hotlap"), "{}", d.view().doing);
        tick(&mut d, &mut f, 30_000);
        assert_eq!(d.view().phase, Phase::Launch, "AC still loading");
        // AC is live with the car standing on the track (not in the pits)
        f.live = Some((COMBO.into(), false));
        tick(&mut d, &mut f, 250);
        assert_eq!(d.view().phase, Phase::Drive);
        assert_eq!(f.armed, 1);
        f.driver.engaged = true;
        f.driver.phase = Some("launch".into());
        tick(&mut d, &mut f, 250);
        assert!(d.view().doing.contains("Launching"), "{}", d.view().doing);
        f.driver.phase = Some("rl".into());
        f.laps.push((f.now_ms(), RlLap { id: 9, timed: true, valid: true }));
        tick(&mut d, &mut f, 250);
        assert_eq!(d.view().phase, Phase::Stop);
        tick(&mut d, &mut f, 250);
        assert_eq!(d.view().outcome, Some(Outcome::Done));
        assert_eq!(d.view().replay.as_deref(), Some("#/compare/7/9?play=1"));
        assert!(f.auto.is_none(), "no EVO auto-start for AC");
    }

    #[test]
    fn ac_demo_refusals() {
        let mut f = ac_fake();
        f.ac_ready = Err("AC: use the laptrace RL controls first".into());
        assert!(rldemo::check(&f, MODEL).unwrap_err().contains("controls"));
        let mut f = ac_fake();
        f.game = Some("ac".into());
        assert!(rldemo::check(&f, MODEL).unwrap_err().contains("not in a session"));
        // live in the pits: the pit start needs its path
        let mut f = ac_fake();
        f.live = Some((COMBO.into(), true));
        assert!(rldemo::check(&f, MODEL).unwrap_err().contains("pit-exit path"));
        f.pitout = true;
        assert!(rldemo::check(&f, MODEL).is_ok());
        // live on track: no launch, the driver starts where the car is
        let mut f = ac_fake();
        f.live = Some((COMBO.into(), false));
        let d = Demo::start(&mut f, 1, MODEL, None).unwrap();
        assert!(d.view().launch_skipped);
        assert_eq!((f.launched, f.armed), (0, 1));
        let mut f = ac_fake();
        f.auto_on = false;
        assert!(rldemo::check(&f, MODEL).is_ok(), "EVO's auto-start is not needed for AC");
    }

    #[test]
    fn ac_demo_gives_up_when_ac_never_shows() {
        let mut f = ac_fake();
        let mut d = Demo::start(&mut f, 1, MODEL, None).unwrap();
        for _ in 0..(LIVE_WAIT.as_millis() as u64 / 10_000) {
            tick(&mut d, &mut f, 10_000);
        }
        assert_eq!(d.view().outcome, None, "still within the wait");
        tick(&mut d, &mut f, 10_000);
        assert_eq!(d.view().outcome, Some(Outcome::Failed));
        assert!(d.view().reason.as_deref().unwrap().contains("did not see"));
    }

    #[test]
    fn ac_demo_launch_error_and_cancel() {
        let mut f = ac_fake();
        f.launch_err = Some("AC or Content Manager is running. Close it first.".into());
        assert!(Demo::start(&mut f, 1, MODEL, None).unwrap_err().contains("running"));
        let mut f = ac_fake();
        let mut d = Demo::start(&mut f, 1, MODEL, None).unwrap();
        d.cancel();
        tick(&mut d, &mut f, 250);
        assert_eq!(d.view().outcome, Some(Outcome::Cancelled));
    }
}
