//! Real-car RL driving is off unless asked for (#259).
//!
//! The RL driver driving the car in the game — the virtual pad (uinput /
//! ViGEm) and its autostart, takeover (`/api/mldrive/arm`), the one-button
//! demo lap, pit start, calibration and bind sweeps — is experimental and
//! only for the maintainer's own setup. Everything else about the RL driver
//! stays: training in the simulator, its ghost laps, the ideal line, its
//! coaching tips, shadow mode (sends no input), the Runs and Learning panels.
//!
//! Two switches, both needed:
//!
//! * **Build**: the cargo feature `real-driver` (off by default;
//!   `cargo build --release -p laptrace-server --features real-driver`,
//!   or `LAPTRACE_FEATURES=real-driver` in deploy/deploy.env).
//! * **Run**: `LAPTRACE_REAL_DRIVER` — on by default in a build that has the
//!   feature; `off` (or `0`, `false`) turns it off without rebuilding.
//!
//! When off, the gated routes answer 404 with [`OFF_REASON`], the pad daemon
//! is not autostarted, and children of mlproc get `LAPTRACE_REAL_DRIVER=0`
//! (ml/laptrace_ml/drive.py makes no pad unless it is `1`).
//! `GET /api/features` → `{real_driver, built}` tells the web page what to show.
//!
//! The code stays compiled either way (`cfg!`, not `#[cfg]`), so both builds
//! are checked by the same tests.

use axum::http::StatusCode;
use axum::routing::{any, get};
use axum::{Json, Router};
use serde::Serialize;
use std::sync::OnceLock;

/// The runtime switch, also passed to drive.py (`1` = may make a pad).
pub const ENV: &str = "LAPTRACE_REAL_DRIVER";
/// Built with `--features real-driver`.
pub const BUILT: bool = cfg!(feature = "real-driver");
pub const OFF_REASON: &str = "Real-car driving is off in this build: it needs the real-driver feature (#259).";

/// Every route that drives (or prepares to drive) the car. The modules'
/// own route lists are checked against this in the tests.
pub const GATED: &[&str] = &[
    // mldrive.rs: the switch, pad, bind, preview, pit start
    "/api/mldrive",
    "/api/mldrive/arm",
    "/api/mldrive/stop",
    "/api/mldrive/heartbeat",
    "/api/mldrive/models",
    "/api/mldrive/pad",
    "/api/mldrive/pad/autostart",
    "/api/mldrive/bind",
    "/api/mldrive/bind/stop",
    "/api/mldrive/preview",
    "/api/mldrive/preview/stop",
    "/api/mldrive/pitout",
    // mlruns.rs: calibration
    "/api/mldrive/calib",
    "/api/mldrive/calibrate",
    "/api/mldrive/calibrate/stop",
    // mlsetup.rs: the drive checklist
    "/api/mldrive/setup",
    "/api/mldrive/setup/bindcheck",
    // rldemo.rs: the one-button demo lap
    "/api/rldemo",
    "/api/rldemo/start",
    "/api/rldemo/cancel",
    // acrl.rs: AC controls preset and Hotlap start (#281)
    "/api/acrl",
    "/api/acrl/controls/apply",
    "/api/acrl/controls/restore",
    // mlnight.rs: the night training loop (#357)
    "/api/mlnight",
    "/api/mlnight/settings",
    "/api/mlnight/stop",
    "/api/mlnight/champion",
];

/// On or off, from the build and the environment value.
pub fn decide(built: bool, env: Option<&str>) -> bool {
    built && !matches!(env.map(|v| v.trim().to_ascii_lowercase()).as_deref(), Some("off" | "0" | "false" | "no"))
}

/// This process: decided once.
pub fn enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| {
        let env = std::env::var(ENV).ok();
        let on = decide(BUILT, env.as_deref());
        if !BUILT && env.is_some_and(|v| decide(true, Some(&v))) {
            eprintln!("laptrace-server: {ENV} is set but this build has no real-driver feature: real-car driving stays off");
        }
        on
    })
}

/// The real routes when on; otherwise the same paths answering 404 with the reason.
pub fn gate<S: Clone + Send + Sync + 'static>(on: bool, real: impl FnOnce() -> Router<S>) -> Router<S> {
    if on {
        return real();
    }
    GATED.iter().fold(Router::new(), |r, p| r.route(p, any(off_http)))
}

async fn off_http() -> (StatusCode, &'static str) {
    (StatusCode::NOT_FOUND, OFF_REASON)
}

#[derive(Serialize, Debug, PartialEq)]
pub struct Features {
    pub real_driver: bool,
    pub built: bool,
}

pub fn routes<S: Clone + Send + Sync + 'static>() -> Router<S> {
    Router::new().route("/api/features", get(|| async { Json(Features { real_driver: enabled(), built: BUILT }) }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::Request;
    use axum::routing::post;
    use tower::ServiceExt;

    async fn call(r: &Router, method: &str, path: &str) -> (StatusCode, String) {
        let req = Request::builder().method(method).uri(path).body(Body::empty()).unwrap();
        let res = r.clone().oneshot(req).await.unwrap();
        let st = res.status();
        let b = axum::body::to_bytes(res.into_body(), 1 << 16).await.unwrap();
        (st, String::from_utf8_lossy(&b).into_owned())
    }

    fn fake_real() -> Router {
        Router::new().route("/api/mldrive/arm", post(|| async { "armed" })).route("/api/rldemo", get(|| async { "demo" }))
    }

    #[test]
    fn decide_needs_the_build_and_no_off() {
        assert!(!decide(false, None));
        assert!(!decide(false, Some("on")));
        assert!(!decide(false, Some("1")));
        assert!(decide(true, None));
        assert!(decide(true, Some("on")));
        assert!(decide(true, Some("1")));
        for off in ["off", "0", "false", "OFF", " no "] {
            assert!(!decide(true, Some(off)), "{off}");
        }
    }

    #[test]
    fn default_build_is_off() {
        // `cargo test` without --features: the feature is off and so is driving.
        if !BUILT {
            assert!(!enabled());
        }
    }

    #[tokio::test]
    async fn off_every_gated_route_is_a_404_with_the_reason() {
        let r = gate(false, fake_real);
        for p in GATED {
            for m in ["GET", "POST", "PUT", "DELETE"] {
                let (st, body) = call(&r, m, p).await;
                assert_eq!(st, StatusCode::NOT_FOUND, "{m} {p}");
                assert_eq!(body, OFF_REASON, "{m} {p}");
            }
        }
        // The real handlers are not there.
        assert_eq!(call(&r, "POST", "/api/mldrive/arm").await.1, OFF_REASON);
    }

    #[tokio::test]
    async fn on_the_real_routes_answer() {
        let r = gate(true, fake_real);
        assert_eq!(call(&r, "POST", "/api/mldrive/arm").await, (StatusCode::OK, "armed".into()));
        assert_eq!(call(&r, "GET", "/api/rldemo").await, (StatusCode::OK, "demo".into()));
    }

    #[tokio::test]
    async fn off_the_kept_routes_are_not_shadowed() {
        let kept = Router::new().route("/api/mldrive/runs", get(|| async { "runs" }));
        let r = gate(false, fake_real).merge(kept);
        assert_eq!(call(&r, "GET", "/api/mldrive/runs").await, (StatusCode::OK, "runs".into()));
    }

    #[tokio::test]
    async fn features_says_what_this_build_does() {
        let r: Router = routes();
        let (st, body) = call(&r, "GET", "/api/features").await;
        assert_eq!(st, StatusCode::OK);
        let v: serde_json::Value = serde_json::from_str(&body).unwrap();
        assert_eq!(v["real_driver"], enabled());
        assert_eq!(v["built"], BUILT);
    }

    /// `.route("…"` paths in a slice of source.
    fn paths(src: &str) -> Vec<String> {
        src.split(".route(\"").skip(1).map(|s| s.split('"').next().unwrap().to_string()).collect()
    }

    /// Between `pub fn <name>(` and the next `}` at column 0.
    fn fn_body<'a>(src: &'a str, name: &str) -> &'a str {
        let start = src.find(&format!("pub fn {name}(")).unwrap_or_else(|| panic!("no fn {name}"));
        let rest = &src[start..];
        &rest[..rest.find("\n}").unwrap()]
    }

    #[test]
    fn gated_list_covers_the_driving_modules_routes() {
        let mut real = Vec::new();
        real.extend(paths(fn_body(include_str!("mldrive.rs"), "routes")));
        real.extend(paths(fn_body(include_str!("mlruns.rs"), "calib_routes")));
        real.extend(paths(fn_body(include_str!("mlsetup.rs"), "routes")));
        real.extend(paths(fn_body(include_str!("rldemo.rs"), "routes")));
        real.extend(paths(fn_body(include_str!("acrl.rs"), "routes")));
        real.extend(paths(fn_body(include_str!("mlnight.rs"), "routes")));
        assert!(real.len() >= 20, "{real:?}");
        for p in &real {
            assert!(GATED.contains(&p.as_str()), "{p} is not in GATED");
        }
        for p in GATED {
            assert!(real.contains(&p.to_string()), "{p} is in GATED but no module serves it");
        }
        // Runs, Learning and shadow stay.
        let kept: Vec<String> = [fn_body(include_str!("mlruns.rs"), "routes"), fn_body(include_str!("mlreal.rs"), "routes"), fn_body(include_str!("rlshadow.rs"), "routes"), fn_body(include_str!("mlnight.rs"), "episode_routes")]
            .iter()
            .flat_map(|s| paths(s))
            .collect();
        assert!(!kept.is_empty());
        for p in &kept {
            assert!(!GATED.contains(&p.as_str()), "{p} must stay without the feature");
        }
    }
}
