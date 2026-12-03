//! Shaker profiles per car (issue #73). A profile is a saved tuning — volume
//! and effects — for one `game|car`; when that car is live, its profile plays,
//! and any other car plays the default config.
//!
//! The output setup itself (on/off, mute, device, channels, mono) is one setting for
//! every car: it always comes from the default, and an edit to it while a
//! profile is active is saved into the default.
//!
//! Stored as JSON (`{ "game|car": Config, … }`) under the `shaker_profiles`
//! key of the settings table, beside the default under `shaker`.

use super::config::Config;
use serde::Serialize;
use std::collections::BTreeMap;

pub const SETTING_KEY: &str = "shaker_profiles";

/// The profile key for a car: `game|car`.
pub fn key(game: &str, car: &str) -> String {
    format!("{game}|{car}")
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ProfileInfo {
    pub key: String,
    pub game: String,
    pub car: String,
}

impl ProfileInfo {
    fn of(key: &str) -> ProfileInfo {
        let (game, car) = key.split_once('|').unwrap_or(("", key));
        ProfileInfo { key: key.into(), game: game.into(), car: car.into() }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Profiles {
    /// The config for cars without a profile; also holds the output settings.
    pub default: Config,
    pub saved: BTreeMap<String, Config>,
    /// The live car's key, once the game has said which car it is.
    pub car: Option<String>,
}

impl Profiles {
    pub fn load(default_json: Option<&str>, profiles_json: Option<&str>) -> Profiles {
        let saved = profiles_json
            .and_then(|s| serde_json::from_str::<BTreeMap<String, serde_json::Value>>(s).ok())
            .unwrap_or_default()
            .into_iter()
            .map(|(k, v)| (k, Config::from_json(Some(&v.to_string()))))
            .collect();
        Profiles { default: Config::from_json(default_json), saved, car: None }
    }

    pub fn saved_json(&self) -> String {
        serde_json::to_string(&self.saved).unwrap_or_else(|_| "{}".into())
    }

    /// The key of the profile playing now, if the live car has one.
    pub fn active_key(&self) -> Option<&str> {
        self.car.as_deref().filter(|k| self.saved.contains_key(*k))
    }

    /// What plays now: the live car's profile on the default's output settings,
    /// or the default.
    pub fn active(&self) -> Config {
        match self.active_key().and_then(|k| self.saved.get(k)) {
            Some(p) => with_rig(p.clone(), &self.default),
            None => self.default.clone(),
        }
    }

    /// The live car changed: true when that changes which profile plays.
    pub fn set_car(&mut self, car: String) -> bool {
        if self.car.as_deref() == Some(car.as_str()) {
            return false;
        }
        let before = self.active_key().map(String::from);
        self.car = Some(car);
        before.as_deref() != self.active_key()
    }

    /// Save what plays now as the profile for `key`.
    pub fn save_as(&mut self, key: String) {
        let c = self.active();
        self.saved.insert(key, c);
    }

    /// An edit from the page while profile `key` is active: the tuning goes to
    /// the profile, the output settings to the default.
    pub fn edit(&mut self, key: &str, c: Config) -> bool {
        if !self.saved.contains_key(key) {
            return false;
        }
        self.default = with_rig(self.default.clone(), &c);
        self.saved.insert(key.into(), c);
        true
    }

    pub fn remove(&mut self, key: &str) -> bool {
        self.saved.remove(key).is_some()
    }

    pub fn list(&self) -> Vec<ProfileInfo> {
        self.saved.keys().map(|k| ProfileInfo::of(k)).collect()
    }
}

/// `c` with the output settings of `out`.
fn with_rig(mut c: Config, out: &Config) -> Config {
    c.enabled = out.enabled;
    c.muted = out.muted;
    c.device = out.device.clone();
    c.channels = out.channels.clone();
    c.mono = out.mono;
    c
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shaker::config::EffectId;

    fn tuned(master: f32) -> Config {
        Config { master, ..Config::default() }
    }

    #[test]
    fn switches_with_the_car_and_falls_back_to_the_default() {
        let mut p = Profiles { default: tuned(35.0), ..Profiles::default() };
        p.saved.insert(key("ac", "ks_mazda_mx5_cup"), tuned(60.0));
        assert_eq!(p.active().master, 35.0);
        assert!(p.set_car(key("ac", "ks_mazda_mx5_cup")));
        assert_eq!((p.active_key(), p.active().master), (Some("ac|ks_mazda_mx5_cup"), 60.0));
        assert!(!p.set_car(key("ac", "ks_mazda_mx5_cup")));
        // Another game's car of the same name is not the same profile.
        assert!(p.set_car(key("evo", "ks_mazda_mx5_cup")));
        assert_eq!((p.active_key(), p.active().master), (None, 35.0));
        // Between two cars without a profile nothing changes.
        assert!(!p.set_car(key("ac", "bmw_m3_e30")));
    }

    #[test]
    fn rig_settings_are_shared_by_every_profile() {
        let mut p = Profiles::default();
        p.default.enabled = true;
        p.default.channels = vec![crate::shaker::config::Position::Rear];
        let mut car = tuned(80.0);
        car.enabled = false;
        car.muted = true;
        p.saved.insert("ac|f40".into(), car);
        p.car = Some("ac|f40".into());
        let a = p.active();
        assert!(a.enabled && !a.muted);
        assert_eq!((a.master, a.channels.len()), (80.0, 1));

        // Muting from the page while the profile plays mutes the output.
        let mut edit = a.clone();
        edit.muted = true;
        edit.effects[EffectId::Gear.index()].gain = 10.0;
        assert!(p.edit("ac|f40", edit));
        assert!(p.default.muted);
        assert_eq!(p.default.effects[EffectId::Gear.index()].gain, Config::default().effects[EffectId::Gear.index()].gain);
        assert_eq!(p.active().effects[EffectId::Gear.index()].gain, 10.0);
        assert!(!p.edit("ac|nope", Config::default()));
    }

    #[test]
    fn save_delete_and_reload() {
        let mut p = Profiles { default: tuned(40.0), ..Profiles::default() };
        p.set_car(key("acc", "porsche_992_gt3_r"));
        p.save_as(key("acc", "porsche_992_gt3_r"));
        assert_eq!(p.active_key(), Some("acc|porsche_992_gt3_r"));
        let back = Profiles::load(None, Some(&p.saved_json()));
        assert_eq!(back.list(), vec![ProfileInfo { key: "acc|porsche_992_gt3_r".into(), game: "acc".into(), car: "porsche_992_gt3_r".into() }]);
        assert_eq!(back.saved["acc|porsche_992_gt3_r"].master, 40.0);
        assert!(p.remove("acc|porsche_992_gt3_r"));
        assert_eq!((p.active_key(), p.active().master), (None, 40.0));
        assert!(Profiles::load(None, Some("garbage")).saved.is_empty());
    }
}
