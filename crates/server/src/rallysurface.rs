//! Surface of each AC Rally stage (gravel, tarmac, snow), read from the game's
//! own file list (#76).
//!
//! The game publishes no surface in shared memory, and its data tables are in
//! compressed paks. But `Manifest_UFSFiles_Win64.txt` (the packager's list of
//! every file inside the paks, the same file rallylaunch.rs reads the stages
//! from) names each level's road materials, one folder per level under
//! `acr/Content/Environments/<Level>/`:
//!
//! - `AsphaltMaterial(Instances)/MI_MunsterAsphalt1…` → tarmac;
//! - `GravelMaterial(Instances)/MI_LoutrakiGravel…` → gravel;
//! - `TrackMaterial(s)/MI_SwedenS1_SnowTrack`, `TrackTextures/Snow_Road_…` → snow.
//!
//! Rules: a snow track material wins (Livigno has an asphalt material for its
//! car park, but its track is `MI_LivignoSnowTrack`); otherwise the most named
//! of tarmac and gravel, with the other one as a mix when it is at least a fifth
//! of the road materials (Elatia: gravel with tarmac sections). A level with no
//! road material of its own uses its rally's shared folder (`SwedenShared`,
//! `AlsaceShared`). Without the manifest, or for a location with no hint at
//! all, the surface is laptrace's table in rallylaunch.rs (the real event's),
//! marked `from: "table"`. A recorded stage that matches no location is
//! unknown.

use crate::rallylaunch::{self, LocRow, Stage};
use serde::Serialize;
use std::collections::BTreeMap;

const ENVIRONMENTS: &str = "acr/Content/Environments/";
/// The second surface counts as a mix from this share of the road materials.
const MIX_SHARE: f32 = 0.2;

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Surface {
    /// "gravel", "tarmac", "snow", "ice" (the table only), or "unknown".
    pub surface: String,
    /// The second surface of a mixed stage ("tarmac" on Elatia).
    pub mix: Option<String>,
    /// "game" (read from the manifest), "table" (laptrace's own), or "" (unknown).
    pub from: String,
}

impl Surface {
    pub fn unknown() -> Self {
        Surface { surface: "unknown".into(), mix: None, from: String::new() }
    }
}

/// Road-material hints in one environment folder.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Hints {
    snow_track: u32,
    tarmac: u32,
    gravel: u32,
}

impl Hints {
    fn any(&self) -> bool {
        self.snow_track + self.tarmac + self.gravel > 0
    }
    fn surface(&self) -> Option<Surface> {
        if !self.any() {
            return None;
        }
        let game = |s: &str, mix: Option<&str>| Some(Surface { surface: s.into(), mix: mix.map(Into::into), from: "game".into() });
        if self.snow_track > 0 {
            return game("snow", None);
        }
        let (a, b, na, nb) = if self.gravel >= self.tarmac { ("gravel", "tarmac", self.gravel, self.tarmac) } else { ("tarmac", "gravel", self.tarmac, self.gravel) };
        let mix = (nb as f32 >= (na + nb) as f32 * MIX_SHARE).then_some(b);
        game(a, mix)
    }
}

/// Hints per environment folder, from the manifest's text.
fn hints(manifest: &str) -> BTreeMap<String, Hints> {
    let mut out: BTreeMap<String, Hints> = BTreeMap::new();
    for line in manifest.lines() {
        let p = line.split('\t').next().unwrap_or("").trim();
        let Some(rest) = p.strip_prefix(ENVIRONMENTS) else { continue };
        // One count per asset, not per .uasset/.uexp/.ubulk.
        if !rest.ends_with(".uasset") {
            continue;
        }
        let mut it = rest.split('/');
        let (Some(env), Some(sub), Some(file)) = (it.next(), it.next(), it.next()) else { continue };
        if sub.contains("ServicePark") || file.contains("ServicePark") {
            continue;
        }
        let h = out.entry(env.to_string()).or_default();
        let snowy = file.contains("Snow") && (sub.starts_with("Track") || file.contains("SnowTrack") || file.contains("SnowRoad") || file.contains("Snow_Road") || file.contains("Snowy_Road"));
        if snowy {
            h.snow_track += 1;
        } else if file.contains("Asphalt") || sub.contains("Asphalt") {
            h.tarmac += 1;
        } else if file.contains("Gravel") || sub.contains("Gravel") {
            h.gravel += 1;
        }
    }
    out
}

/// The road hints of a location: its level's folder, else its rally's shared
/// folder (Col du Charbonnier and Fredriksberg have no road material of their own).
fn env_of<'a>(loc: &LocRow, envs: &'a BTreeMap<String, Hints>) -> Option<&'a Hints> {
    if let Some(h) = loc.0.and_then(|lv| envs.get(lv)).filter(|h| h.any()) {
        return Some(h);
    }
    let shared = format!("{}Shared", loc.1.replace(' ', ""));
    envs.get(&shared).filter(|h| h.any())
}

/// The surface of every location (keyed by its level, or picture folder), read
/// from the manifest where it says, laptrace's table elsewhere.
pub fn by_location(manifest: Option<&str>) -> BTreeMap<String, Surface> {
    let envs = manifest.map(hints).unwrap_or_default();
    rallylaunch::LOCATIONS
        .iter()
        .map(|loc| {
            let key = loc.0.unwrap_or(loc.3).to_string();
            let s = env_of(loc, &envs).and_then(Hints::surface).unwrap_or_else(|| Surface { surface: loc.4.into(), mix: None, from: "table".into() });
            (key, s)
        })
        .collect()
}

/// Put the read surfaces on the catalogue's stages (rallylaunch's hook).
pub fn apply(stages: &mut [Stage], manifest: Option<&str>) {
    let by = by_location(manifest);
    for s in stages {
        if let Some(r) = by.get(&s.location) {
            s.surface = r.surface.clone();
            s.surface_mix = r.mix.clone();
            s.surface_from = r.from.clone();
        }
    }
}

/// The surface of a recorded stage name ("Greece Loutraki - Aghii Theodori"),
/// from the catalogue's stages; unknown when no location matches.
pub fn for_track(track: &str, stages: &[Stage]) -> Surface {
    let st = rallylaunch::match_stage(track, stages).or_else(|| {
        let loc = rallylaunch::match_location(track)?;
        let key = loc.0.unwrap_or(loc.3);
        stages.iter().find(|s| s.location == key)
    });
    match st {
        Some(s) => Surface { surface: s.surface.clone(), mix: s.surface_mix.clone(), from: s.surface_from.clone() },
        None => Surface::unknown(),
    }
}

/// The installed game's catalogue (cached by rallylaunch), for the Stages page.
pub fn stages_now() -> Vec<Stage> {
    rallylaunch::catalogue(&rallylaunch::find_root()).stages
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The Environments lines of AC Rally's real manifest (build 26756580) that
    /// name road materials: up to four per folder, all of Elatia's road pieces.
    const ENVS: &str = include_str!("../testdata/rally/environments.txt");

    fn get(by: &BTreeMap<String, Surface>, k: &str) -> (String, Option<String>, String) {
        let s = &by[k];
        (s.surface.clone(), s.mix.clone(), s.from.clone())
    }

    #[test]
    fn surfaces_come_from_the_road_materials() {
        let by = by_location(Some(ENVS));
        let g = |s: &str| (s.to_string(), None, "game".to_string());
        assert_eq!(get(&by, "MonteCarloS1Bollene"), g("tarmac"));
        assert_eq!(get(&by, "MonteCarloS2Sisteron"), g("tarmac"));
        assert_eq!(get(&by, "AlsaceS2Munster"), g("tarmac"));
        assert_eq!(get(&by, "AlsaceS4Saverne"), g("tarmac"));
        assert_eq!(get(&by, "ColCharbonnier"), g("tarmac"), "no material of its own: AlsaceShared");
        assert_eq!(get(&by, "GreeceS4Loutraki"), g("gravel"));
        assert_eq!(get(&by, "GreeceS3Elatia"), ("gravel".into(), Some("tarmac".into()), "game".into()), "gravel with tarmac sections");
        assert_eq!(get(&by, "SwedenS1Vargasen"), g("snow"));
        assert_eq!(get(&by, "SwedenS3Fredriksberg"), g("snow"), "from SwedenShared's snow road mask");
        assert_eq!(get(&by, "WalesS3HafrenNorth"), g("gravel"));
        assert_eq!(get(&by, "WalesS4HafrenSouth"), g("gravel"));
        assert_eq!(get(&by, "LivignoIceDrivingSchool"), g("snow"), "its track is MI_LivignoSnowTrack, the asphalt is beside it");
    }

    #[test]
    fn without_the_manifest_the_table() {
        let by = by_location(None);
        assert_eq!(get(&by, "LivignoIceDrivingSchool"), ("ice".into(), None, "table".into()));
        assert_eq!(get(&by, "GreeceS4Loutraki"), ("gravel".into(), None, "table".into()));
        let by = by_location(Some("acr/Content/Environments/GreeceS4Loutraki/Props/SM_Rock.uasset\n"));
        assert_eq!(by["GreeceS4Loutraki"].from, "table", "no road material: the table");
    }

    #[test]
    fn recorded_names_get_their_surface_or_unknown() {
        let mut stages = rallylaunch::catalogue_from(None).stages;
        apply(&mut stages, Some(ENVS));
        let s = for_track("Greece Loutraki - Aghii Theodori", &stages);
        assert_eq!((s.surface.as_str(), s.from.as_str()), ("gravel", "game"));
        assert_eq!(for_track("Sweden Värgåsen", &stages).surface, "snow");
        assert_eq!(for_track("Fakeland Forest", &stages), Surface::unknown());
    }
}
