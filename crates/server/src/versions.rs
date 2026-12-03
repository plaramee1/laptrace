//! Checks that the pieces running inside the game match this server: the
//! laptrace-bridge exe (its version byte in every packet header) and the CSP
//! Lua app (the `version` field of the cars page). Both only reload when the
//! game restarts, so after a deploy the old ones can keep running for a while.

/// Layout version of the cars page the server decodes (cars.rs, laptrace.lua `mmf.version`).
pub const CSP_LAYOUT: i32 = 3;
/// Bridge version this server was built with.
pub const BRIDGE: u8 = laptrace_proto::BRIDGE_VERSION;

/// The cars page's layout version, at offset 4 of its header.
pub fn csp_layout(cars_page: &[u8]) -> Option<i32> {
    Some(i32::from_le_bytes(cars_page.get(4..8)?.try_into().ok()?))
}

/// Warnings for the dashboards. `bridge` is the version the last packet carried
/// (None before any packet); `csp` is the cars page's layout (None when the CSP
/// app is not sending, which is normal outside AC or without CSP).
pub fn warnings(bridge: Option<u8>, csp: Option<i32>) -> Vec<String> {
    let mut out = Vec::new();
    match bridge {
        Some(b) if b < BRIDGE => out.push(format!(
            "Old bridge running (v{b}, expected v{BRIDGE}): restart Content Manager"
        )),
        Some(b) if b > BRIDGE => out.push(format!(
            "Bridge v{b} is newer than the server (v{BRIDGE}): deploy the server"
        )),
        _ => {}
    }
    match csp {
        Some(v) if v < CSP_LAYOUT => out.push(format!(
            "Old in-game app (v{v}, expected v{CSP_LAYOUT}): restart AC to load the new in-game app"
        )),
        Some(v) if v > CSP_LAYOUT => out.push(format!(
            "In-game app v{v} is newer than the server (v{CSP_LAYOUT}): deploy the server"
        )),
        _ => {}
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matching_versions_give_no_warning() {
        assert!(warnings(Some(BRIDGE), Some(CSP_LAYOUT)).is_empty());
        assert!(warnings(None, None).is_empty());
        assert!(warnings(Some(BRIDGE), None).is_empty());
    }

    #[test]
    fn old_csp_app_asks_for_an_ac_restart() {
        let w = warnings(Some(BRIDGE), Some(2));
        assert_eq!(w.len(), 1);
        assert!(w[0].contains("restart AC to load the new in-game app"), "{}", w[0]);
        assert!(w[0].contains("v2"));
    }

    #[test]
    fn pre_version_bridge_is_flagged() {
        let w = warnings(Some(0), Some(CSP_LAYOUT));
        assert_eq!(w.len(), 1);
        assert!(w[0].contains("bridge"), "{}", w[0]);
    }

    #[test]
    fn newer_pieces_ask_for_a_server_deploy() {
        let w = warnings(Some(BRIDGE + 1), Some(CSP_LAYOUT + 1));
        assert_eq!(w.len(), 2);
        assert!(w.iter().all(|m| m.contains("deploy the server")));
    }

    #[test]
    fn reads_the_version_from_the_cars_header() {
        let mut page = vec![0u8; 32];
        page[4..8].copy_from_slice(&3i32.to_le_bytes());
        assert_eq!(csp_layout(&page), Some(3));
        assert_eq!(csp_layout(&page[..6]), None);
    }
}
