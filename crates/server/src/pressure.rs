//! Tyre pressure coach (#51): from the hot pressures of a stint, the cold
//! pressure change to make per corner so the hot pressure lands on target.
//!
//! - **Stint**: from an out lap or a rejoin (a "partial" lap) to the next one.
//! - **Settled laps**: the stint's laps less its first lap (out lap / rejoin)
//!   and its first push lap, less any lap more than 7 % off the stint's best
//!   (in laps, cool-downs, spins); the last three of those are averaged.
//! - **Hot pressure** of a lap = the pressure at its end (#36 `psi.end`):
//!   taken at the same place every lap, with the tyres up to temperature.
//! - **Cold change** = target − hot, close to 1:1 psi at the same tyre
//!   temperature; rounded to 0.1 and nothing said within ±0.2.
//! - **Target window** per game and car (default 27.0–28.0 hot, GT3-like),
//!   stored in the settings table as `psi_target|<game>|<car>`; the target is
//!   the middle of the window.

use crate::engineer::words;
use crate::store::{self, PlayerLap};
use axum::extract::{Path as UrlPath, Query, State};
use axum::http::StatusCode;
use axum::routing::get;
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::Path;
use std::sync::{Mutex, OnceLock};

/// Settled laps averaged for the hot pressure.
pub const USE_LAPS: usize = 3;
/// Changes this small (psi) are not worth making.
pub const DEADBAND: f32 = 0.2;
/// A lap more than this share off the stint's best is not a settled lap.
const SLOW_SHARE: f32 = 0.07;
/// Pressures below this are no reading (games that publish none send zeros).
const MIN_PSI: f32 = 5.0;

/// Hot pressure window (psi).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Window {
    pub lo: f32,
    pub hi: f32,
}

impl Default for Window {
    fn default() -> Self {
        Window { lo: 27.0, hi: 28.0 }
    }
}

impl Window {
    pub fn target(&self) -> f32 {
        (self.lo + self.hi) / 2.0
    }
    fn sane(&self) -> bool {
        self.lo.is_finite() && self.hi.is_finite() && (MIN_PSI..=80.0).contains(&self.lo) && self.lo <= self.hi && self.hi - self.lo <= 10.0 && self.hi <= 80.0
    }
}

/// What the coach needs of one lap.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LapPsi {
    pub id: i64,
    /// First lap of a stint: an out lap, or the lap the game was rejoined on.
    pub fresh: bool,
    pub lap_ms: i32,
    /// Pressures at the end of the lap (FL, FR, RL, RR); None when the game sent none.
    pub hot: Option<[f32; 4]>,
}

impl LapPsi {
    pub fn of(l: &PlayerLap) -> Self {
        LapPsi {
            id: l.id,
            fresh: l.kind != "timed",
            lap_ms: l.lap_ms,
            hot: l.tyres.as_ref().and_then(|t| t.psi).map(|r| r.end).filter(|p| p.iter().all(|v| v.is_finite() && *v >= MIN_PSI)),
        }
    }
}

/// The last stint: from its last fresh lap (or the first lap) to the end.
pub fn last_stint(laps: &[LapPsi]) -> &[LapPsi] {
    let start = laps.iter().rposition(|l| l.fresh).unwrap_or(0);
    &laps[start..]
}

/// The settled laps of one stint, oldest first, at most `USE_LAPS`.
pub fn settled(stint: &[LapPsi]) -> Vec<LapPsi> {
    let mut rest = stint;
    if rest.first().is_some_and(|l| l.fresh) {
        rest = &rest[1..];
    }
    // The first push lap: pressures still climbing.
    let rest = rest.get(1..).unwrap_or(&[]);
    let Some(best) = rest.iter().filter(|l| l.lap_ms > 0).map(|l| l.lap_ms).min() else { return Vec::new() };
    let ok: Vec<LapPsi> = rest.iter().filter(|l| l.lap_ms > 0 && l.hot.is_some() && l.lap_ms as f32 <= best as f32 * (1.0 + SLOW_SHARE)).copied().collect();
    ok[ok.len().saturating_sub(USE_LAPS)..].to_vec()
}

/// Cold change (psi) to bring `hot` onto `target`, rounded to 0.1; None within the deadband.
pub fn cold_change(target: f32, hot: f32) -> Option<f32> {
    let d = ((target - hot) * 10.0).round() / 10.0;
    (d.abs() > DEADBAND + 1e-3).then_some(d)
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Advice {
    pub window: Window,
    pub target: f32,
    /// Average hot pressure per wheel over the settled laps.
    pub hot: [f32; 4],
    /// Cold change per wheel; None = leave it.
    pub change: [Option<f32>; 4],
    /// Ids of the laps averaged.
    pub laps: Vec<i64>,
}

/// Advice from the settled laps of a stint; None with no settled lap.
pub fn advise(stint: &[LapPsi], window: Window) -> Option<Advice> {
    let use_ = settled(stint);
    if use_.is_empty() {
        return None;
    }
    let n = use_.len() as f32;
    let mut hot = [0.0f32; 4];
    for l in &use_ {
        for (h, v) in hot.iter_mut().zip(l.hot.unwrap()) {
            *h += v / n;
        }
    }
    let target = window.target();
    Some(Advice { window, target, hot, change: hot.map(|h| cold_change(target, h)), laps: use_.iter().map(|l| l.id).collect() })
}

// ------------------------------------------------------------------ words

/// "four tenths", "one point two psi", "one psi".
pub fn say_psi(v: f32) -> String {
    let t = (v.abs() * 10.0).round() as u32;
    match t {
        1 => "one tenth".into(),
        2..=9 => format!("{} tenths", words(t)),
        _ if t % 10 == 0 => format!("{} psi", words(t / 10)),
        _ => format!("{} point {} psi", words(t / 10), words(t % 10)),
    }
}

fn action(d: f32) -> (&'static str, String) {
    if d < 0.0 {
        ("high", format!("take {} out cold", say_psi(d)))
    } else {
        ("low", format!("add {} cold", say_psi(d)))
    }
}

/// One axle: "Fronts are high: take four tenths out cold." or per wheel.
fn axle(plural: &str, names: [&str; 2], a: Option<f32>, b: Option<f32>) -> (Vec<String>, Option<f32>) {
    match (a, b) {
        (Some(x), Some(y)) if x.signum() == y.signum() && (x - y).abs() <= DEADBAND + 1e-3 => {
            let d = ((x + y) / 2.0 * 10.0).round() / 10.0;
            let (state, act) = action(d);
            (vec![format!("{plural} are {state}: {act}.")], Some(d))
        }
        _ => {
            let v = [a, b]
                .iter()
                .zip(names)
                .filter_map(|(d, name)| {
                    d.map(|d| {
                        let (state, act) = action(d);
                        format!("{name} is {state}: {act}.")
                    })
                })
                .collect();
            (v, None)
        }
    }
}

/// What the engineer says about pressures: (caption, speech).
pub fn debrief(a: &Advice) -> (String, String) {
    let c = a.change;
    let mut text = format!("Cold psi for {:.1} hot:", a.target);
    for (w, d) in ["FL", "FR", "RL", "RR"].iter().zip(c) {
        text += &match d {
            Some(d) => format!(" {w} {d:+.1}"),
            None => format!(" {w} ok"),
        };
    }
    let text = text.replace('-', "−");
    if c.iter().all(Option::is_none) {
        return (text, "Pressures are on target.".into());
    }
    let (front, fd) = axle("Fronts", ["Front left", "Front right"], c[0], c[1]);
    let (rear, rd) = axle("Rears", ["Rear left", "Rear right"], c[2], c[3]);
    if let (Some(f), Some(r)) = (fd, rd) {
        if (f - r).abs() < 1e-3 {
            let (state, act) = action(f);
            return (text, format!("All four are {state}: {act}."));
        }
    }
    (text, front.into_iter().chain(rear).collect::<Vec<_>>().join(" "))
}

// ------------------------------------------------------------------ targets

fn setting_key(game: &str, car: &str) -> String {
    format!("psi_target|{game}|{car}")
}

fn cache() -> &'static Mutex<HashMap<String, Window>> {
    static C: OnceLock<Mutex<HashMap<String, Window>>> = OnceLock::new();
    C.get_or_init(Default::default)
}

/// The stored window for a car, or None for the default.
fn stored(conn: &rusqlite::Connection, game: &str, car: &str) -> Option<Window> {
    store::setting(conn, &setting_key(game, car)).and_then(|v| serde_json::from_str::<Window>(&v).ok()).filter(Window::sane)
}

/// The window for a car, read from the database once and then cached (the
/// engineer asks ten times a second).
pub fn target(db: &Path, game: &str, car: &str) -> Window {
    let key = setting_key(game, car);
    if let Some(w) = cache().lock().unwrap().get(&key) {
        return *w;
    }
    let w = store::open(db).ok().and_then(|c| stored(&c, game, car)).unwrap_or_default();
    cache().lock().unwrap().insert(key, w);
    w
}

/// The window for the car being driven now.
pub fn live_target(app: &crate::App) -> Window {
    let (game, car) = {
        let l = app.live.lock().unwrap();
        (l.game.map(laptrace_proto::Game::name).unwrap_or("ac").to_string(), l.statics.as_ref().map(|s| s.car.clone()).unwrap_or_default())
    };
    if car.is_empty() {
        return Window::default();
    }
    target(&app.db_path, &game, &car)
}

// ------------------------------------------------------------------ HTTP

pub fn routes() -> Router<crate::Shared> {
    Router::new()
        .route("/api/pressure/target", get(target_get).put(target_put))
        .route("/api/pressure/session/{key}", get(session_get))
        .route("/api/pressure/live", get(live_get))
}

#[derive(Deserialize)]
struct CarQuery {
    game: String,
    car: String,
}

#[derive(Serialize, Deserialize)]
struct Target {
    game: String,
    car: String,
    #[serde(flatten)]
    window: Window,
    /// False = the default window.
    #[serde(default)]
    custom: bool,
}

async fn blocking<T: Send + 'static>(f: impl FnOnce() -> Result<T, StatusCode> + Send + 'static) -> Result<T, StatusCode> {
    tokio::task::spawn_blocking(f).await.map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
}

async fn target_get(State(app): State<crate::Shared>, Query(q): Query<CarQuery>) -> Result<Json<Target>, StatusCode> {
    let db = app.db_path.clone();
    blocking(move || {
        let conn = store::open(&db).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        let s = stored(&conn, &q.game, &q.car);
        Ok(Json(Target { window: s.unwrap_or_default(), custom: s.is_some(), game: q.game, car: q.car }))
    })
    .await
}

async fn target_put(State(app): State<crate::Shared>, Json(t): Json<Target>) -> Result<Json<Target>, StatusCode> {
    if !t.window.sane() || t.car.is_empty() {
        return Err(StatusCode::BAD_REQUEST);
    }
    let w = Window { lo: (t.window.lo * 10.0).round() / 10.0, hi: (t.window.hi * 10.0).round() / 10.0 };
    let db = app.db_path.clone();
    blocking(move || {
        let conn = store::open(&db).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        let key = setting_key(&t.game, &t.car);
        store::set_setting(&conn, &key, &serde_json::to_string(&w).unwrap()).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        cache().lock().unwrap().insert(key, w);
        Ok(Json(Target { game: t.game, car: t.car, window: w, custom: true }))
    })
    .await
}

#[derive(Serialize)]
pub struct StintPressure {
    pub game: String,
    pub car: String,
    pub window: Window,
    /// Laps in the last stint, and how many of them had pressures.
    pub stint_laps: usize,
    pub with_psi: usize,
    pub advice: Option<Advice>,
}

/// Pressure advice for the last stint of a session's laps (oldest first).
pub fn for_session(s: &[&PlayerLap], window: Window) -> StintPressure {
    let laps: Vec<LapPsi> = s.iter().map(|l| LapPsi::of(l)).collect();
    let stint = last_stint(&laps);
    StintPressure {
        game: s[0].game.clone(),
        car: s[0].car.clone(),
        window,
        stint_laps: stint.len(),
        with_psi: stint.iter().filter(|l| l.hot.is_some()).count(),
        advice: advise(stint, window),
    }
}

fn session_of(conn: &rusqlite::Connection, pick: impl Fn(&[&PlayerLap]) -> bool) -> Result<Option<StintPressure>, StatusCode> {
    let laps = store::player_laps(conn).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let groups = crate::sessions::group_sessions(&laps, crate::sessions::SESSION_GAP_MS);
    Ok(groups.iter().find(|s| pick(s)).map(|s| {
        let w = stored(conn, &s[0].game, &s[0].car).unwrap_or_default();
        for_session(s, w)
    }))
}

/// GET /api/pressure/session/{key}: advice for the session's last stint.
async fn session_get(State(app): State<crate::Shared>, UrlPath(key): UrlPath<i64>) -> Result<Json<StintPressure>, StatusCode> {
    let db = app.db_path.clone();
    blocking(move || {
        let conn = store::open(&db).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        session_of(&conn, |s| s[0].id == key)?.map(Json).ok_or(StatusCode::NOT_FOUND)
    })
    .await
}

/// GET /api/pressure/live: advice for the latest session of the car being
/// driven now; null when there is none yet.
async fn live_get(State(app): State<crate::Shared>) -> Result<Json<Option<StintPressure>>, StatusCode> {
    let (game, car) = {
        let l = app.live.lock().unwrap();
        (l.game.map(laptrace_proto::Game::name).unwrap_or("ac").to_string(), l.statics.as_ref().map(|s| s.car.clone()).unwrap_or_default())
    };
    if car.is_empty() {
        return Ok(Json(None));
    }
    let db = app.db_path.clone();
    blocking(move || {
        let conn = store::open(&db).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        // Sessions come newest first.
        Ok(Json(session_of(&conn, |s| s[0].game == game && s[0].car == car)?))
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lap(id: i64, fresh: bool, ms: i32, hot: [f32; 4]) -> LapPsi {
        LapPsi { id, fresh, lap_ms: ms, hot: Some(hot) }
    }

    #[test]
    fn cold_change_is_target_minus_hot_rounded() {
        assert_eq!(cold_change(27.5, 27.9), Some(-0.4));
        assert_eq!(cold_change(27.5, 26.86), Some(0.6));
        assert_eq!(cold_change(27.5, 27.7), None, "0.2 is within the deadband");
        assert_eq!(cold_change(27.5, 27.26), None, "rounds to +0.2");
        assert_eq!(cold_change(27.5, 27.24), Some(0.3));
    }

    #[test]
    fn last_stint_starts_at_the_last_out_lap() {
        let laps = [lap(1, true, 90_000, [0.0; 4]), lap(2, false, 80_000, [0.0; 4]), lap(3, true, 95_000, [0.0; 4]), lap(4, false, 80_000, [0.0; 4])];
        assert_eq!(last_stint(&laps).iter().map(|l| l.id).collect::<Vec<_>>(), [3, 4]);
        assert_eq!(last_stint(&laps[1..2]).len(), 1, "no out lap: the whole session");
    }

    #[test]
    fn settled_skips_the_out_lap_first_push_lap_and_slow_laps() {
        let p = [27.0; 4];
        let stint = [
            lap(1, true, 95_000, p),
            lap(2, false, 81_000, p), // first push lap
            lap(3, false, 80_000, p),
            lap(4, false, 80_500, p),
            lap(5, false, 90_000, p), // spin: 12 % off
            lap(6, false, 80_200, p),
            lap(7, false, 80_100, p),
        ];
        assert_eq!(settled(&stint).iter().map(|l| l.id).collect::<Vec<_>>(), [4, 6, 7]);
        assert!(settled(&stint[..2]).is_empty(), "out lap and one push lap: nothing settled yet");
        let no_psi = [lap(1, true, 95_000, p), lap(2, false, 80_000, p), LapPsi { hot: None, ..lap(3, false, 80_000, p) }];
        assert!(settled(&no_psi).is_empty());
    }

    #[test]
    fn advice_averages_the_settled_laps() {
        let stint = [
            lap(1, true, 95_000, [24.0; 4]),
            lap(2, false, 81_000, [26.5; 4]),
            lap(3, false, 80_000, [27.8, 27.9, 27.5, 26.9]),
            lap(4, false, 80_000, [28.0, 27.9, 27.6, 27.1]),
        ];
        let a = advise(&stint, Window::default()).unwrap();
        assert_eq!(a.laps, [3, 4]);
        assert!((a.hot[0] - 27.9).abs() < 1e-4);
        assert_eq!(a.change, [Some(-0.4), Some(-0.4), None, Some(0.5)]);
    }

    #[test]
    fn spoken_amounts() {
        assert_eq!(say_psi(-0.4), "four tenths");
        assert_eq!(say_psi(0.1), "one tenth");
        assert_eq!(say_psi(1.0), "one psi");
        assert_eq!(say_psi(-1.2), "one point two psi");
    }

    fn advice(change: [Option<f32>; 4]) -> Advice {
        Advice { window: Window::default(), target: 27.5, hot: [27.5; 4], change, laps: vec![1] }
    }

    #[test]
    fn debrief_groups_by_axle() {
        let (text, speech) = debrief(&advice([Some(-0.4), Some(-0.4), None, None]));
        assert_eq!(speech, "Fronts are high: take four tenths out cold.");
        assert_eq!(text, "Cold psi for 27.5 hot: FL −0.4 FR −0.4 RL ok RR ok");
        let (_, speech) = debrief(&advice([Some(-0.4), None, Some(0.3), Some(0.4)]));
        assert_eq!(speech, "Front left is high: take four tenths out cold. Rears are low: add four tenths cold.");
        let (_, speech) = debrief(&advice([Some(-0.5); 4]));
        assert_eq!(speech, "All four are high: take five tenths out cold.");
        let (_, speech) = debrief(&advice([None; 4]));
        assert_eq!(speech, "Pressures are on target.");
    }

    #[test]
    fn window_target_and_sanity() {
        assert_eq!(Window::default().target(), 27.5);
        assert!(!Window { lo: 28.0, hi: 27.0 }.sane());
        assert!(!Window { lo: 0.0, hi: 27.0 }.sane());
        assert!(Window { lo: 25.5, hi: 26.5 }.sane());
    }
}
