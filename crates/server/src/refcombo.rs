//! Which reference lap the live snapshot may show (map fix: "the pit wall drew
//! the rally stage at Croft").
//!
//! The reference is loaded for `Live::ref_combo`, which only moves once the new
//! game reports a live session (status 2). In between — AC at Croft in its
//! menus after an AC Rally stage — the snapshot kept sending the rally run's
//! lap id, and the live maps drew it as Croft's outline. The reference now
//! applies only while its combo is the one the current static page describes.

use crate::ac;

/// game | track | layout | car of what the game is on now (as `store::Context::combo`).
pub fn live_combo(game: &str, st: &ac::Static) -> String {
    format!("{}|{}|{}|{}", game, st.track, st.track_config, st.car)
}

/// The loaded reference (for `ref_combo`) applies to the live session: it was
/// loaded for the current `ref_combo`, and the static page (when there is one)
/// still names that combo.
pub fn applies(loaded_for: &str, ref_combo: Option<&str>, now: Option<&str>) -> bool {
    ref_combo == Some(loaded_for) && now.is_none_or(|n| n == loaded_for)
}

#[cfg(test)]
mod tests {
    use super::*;

    const RALLY: &str = "rally|Greece Loutraki - Aghii Theodori||Hyundai i20N Rally2";

    fn croft() -> ac::Static {
        ac::Static { track: "zw_croft".into(), track_config: "full".into(), car: "ks_bmw_m4".into(), ..Default::default() }
    }

    #[test]
    fn the_rally_reference_does_not_follow_into_croft() {
        let now = live_combo("ac", &croft());
        assert_eq!(now, "ac|zw_croft|full|ks_bmw_m4");
        // AC in its menus: ref_combo still the rally stage's, the static page Croft's.
        assert!(!applies(RALLY, Some(RALLY), Some(&now)));
        // Live at Croft: ref_combo moved, the rally reference no longer matches.
        assert!(!applies(RALLY, Some(&now), Some(&now)));
    }

    #[test]
    fn the_current_reference_applies() {
        let now = live_combo("ac", &croft());
        assert!(applies(&now, Some(&now), Some(&now)));
        assert!(applies(RALLY, Some(RALLY), None), "no static page yet");
        assert!(!applies(RALLY, None, None));
    }
}
