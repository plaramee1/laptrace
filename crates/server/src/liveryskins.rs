//! Our own skins (docs/livery-editor.md, phase 3): reopen, re-install over,
//! duplicate and delete the skins laptrace's livery editor made — and only
//! those. A skin is ours when its folder is `lt_*`, a real folder (not a
//! link) and holds `laptrace-livery.json`. Every other skin is refused before
//! anything is read or written.
//!
//! Nothing is ever deleted outright: a skin that is replaced or deleted is
//! moved to laptrace's own data folder (`livery-backups/<car>/<id>-<ms>/`,
//! beside the database, never inside the game), and the newest few per skin
//! are kept.

use crate::livery::{car_dir, safe, skin_id, Installed, MARKER};
use std::path::{Path, PathBuf};

/// Backups kept per skin.
pub const KEEP: usize = 5;

/// The folder of one of our skins, or why it is not one.
pub fn ours(skins: &Path, id: &str) -> Result<PathBuf, String> {
    let d = skins.join(id);
    let real_dir = std::fs::symlink_metadata(&d).is_ok_and(|m| m.is_dir());
    if !safe(id) || !id.starts_with("lt_") || !real_dir || !d.join(MARKER).is_file() {
        return Err(format!("{id} is not a skin laptrace made: it is left alone."));
    }
    Ok(d)
}

/// The backups' folder for a database at `db`: beside it.
pub fn backups_dir(db: &Path) -> PathBuf {
    db.parent().unwrap_or(Path::new(".")).join("livery-backups")
}

fn now_ms() -> u128 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis())
}

fn copy_dir(a: &Path, b: &Path) -> Result<(), String> {
    std::fs::create_dir_all(b).map_err(|e| format!("{}: {e}", b.display()))?;
    for e in std::fs::read_dir(a).map_err(|e| e.to_string())?.flatten() {
        let t = b.join(e.file_name());
        let ft = e.file_type().map_err(|e| e.to_string())?;
        if ft.is_dir() {
            copy_dir(&e.path(), &t)?;
        } else if ft.is_file() {
            std::fs::copy(e.path(), &t).map_err(|e| format!("{}: {e}", t.display()))?;
        }
    }
    Ok(())
}

/// Move a folder, across file systems if need be (copy, then remove).
fn move_dir(a: &Path, b: &Path) -> Result<(), String> {
    if let Some(p) = b.parent() {
        std::fs::create_dir_all(p).map_err(|e| format!("{}: {e}", p.display()))?;
    }
    if std::fs::rename(a, b).is_ok() {
        return Ok(());
    }
    copy_dir(a, b)?;
    std::fs::remove_dir_all(a).map_err(|e| format!("{}: {e}", a.display()))
}

/// Move our skin `dir` into the backups; returns where it went.
pub fn backup(dir: &Path, backups: &Path, car: &str, id: &str) -> Result<PathBuf, String> {
    let to = backups.join(car).join(format!("{id}-{}", now_ms()));
    move_dir(dir, &to)?;
    // keep the newest few of this skin
    let mut old: Vec<PathBuf> = std::fs::read_dir(backups.join(car))
        .map(|r| r.flatten().map(|e| e.path()).filter(|p| p.file_name().and_then(|f| f.to_str()).and_then(|f| f.strip_prefix(id)).and_then(|r| r.strip_prefix('-')).is_some_and(|r| r.chars().all(|c| c.is_ascii_digit()))).collect())
        .unwrap_or_default();
    old.sort();
    for p in old.iter().rev().skip(KEEP) {
        let _ = std::fs::remove_dir_all(p);
    }
    Ok(to)
}

/// Put a backup back where it was (a failed re-install).
pub fn restore(from: &Path, dir: &Path) -> Result<(), String> {
    move_dir(from, dir)
}

/// The saved livery of one of our skins (laptrace-livery.json).
pub fn read(root: &Path, car: &str, id: &str) -> Result<serde_json::Value, String> {
    let d = ours(&car_dir(root, car)?.join("skins"), id)?;
    let b = std::fs::read(d.join(MARKER)).map_err(|e| e.to_string())?;
    serde_json::from_slice(&b).map_err(|e| format!("{MARKER}: {e}"))
}

/// Delete one of our skins: it is moved to the backups.
pub fn delete(root: &Path, car: &str, id: &str, backups: &Path) -> Result<String, String> {
    let d = ours(&car_dir(root, car)?.join("skins"), id)?;
    let to = backup(&d, backups, car, id)?;
    crate::aclaunch::forget_content();
    Ok(to.display().to_string())
}

/// A copy of one of our skins under a new name (and a new `lt_` folder).
pub fn duplicate(root: &Path, car: &str, id: &str, name: &str) -> Result<Installed, String> {
    let skins = car_dir(root, car)?.join("skins");
    let src = ours(&skins, id)?;
    let name = name.trim();
    if name.is_empty() {
        return Err("Give the skin a name.".into());
    }
    let base_id = skin_id(name);
    let new = (1..1000).map(|n| if n == 1 { base_id.clone() } else { format!("{base_id}_{n}") }).find(|x| !skins.join(x).exists()).ok_or("too many skins with that name")?;
    let tmp = skins.join(format!(".{new}.laptrace-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&tmp);
    let write = || -> Result<Vec<String>, String> {
        copy_dir(&src, &tmp)?;
        let edit = |file: &str, f: &dyn Fn(&mut serde_json::Value)| -> Result<(), String> {
            let p = tmp.join(file);
            let mut v: serde_json::Value = std::fs::read(&p).ok().and_then(|b| crate::aclaunch::lenient(&b)).unwrap_or_else(|| serde_json::json!({}));
            f(&mut v);
            std::fs::write(&p, serde_json::to_string_pretty(&v).unwrap()).map_err(|e| format!("{file}: {e}"))
        };
        edit("ui_skin.json", &|v| v["skinname"] = name.into())?;
        edit(MARKER, &|v| {
            if v["project"].is_object() {
                v["project"]["name"] = name.into();
            }
            v["copied_from"] = id.into();
        })?;
        let to = skins.join(&new);
        if to.exists() {
            return Err(format!("{} appeared while writing", to.display()));
        }
        std::fs::rename(&tmp, &to).map_err(|e| format!("{}: {e}", to.display()))?;
        let mut files: Vec<String> = std::fs::read_dir(&to).map_err(|e| e.to_string())?.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        files.sort();
        Ok(files)
    };
    match write() {
        Ok(files) => {
            crate::aclaunch::forget_content();
            Ok(Installed { car: car.into(), path: skins.join(&new).display().to_string(), id: new, files, backup: None })
        }
        Err(e) => {
            let _ = std::fs::remove_dir_all(&tmp);
            Err(e)
        }
    }
}
