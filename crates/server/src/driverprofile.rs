//! The driver card for the phone's idle screen: name, number, team, country,
//! accent colour and an on/off switch. Kept in the settings table as one JSON
//! value. The name the game last reported (from the newest player lap) is
//! offered as the default, and the newest player lap says what was driven last.

use axum::{extract::State, http::StatusCode, routing::get, Json, Router};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};

use crate::{store, Shared};

const KEY: &str = "driver_profile";

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default)]
pub struct Profile {
    pub enabled: bool,
    pub name: String,
    pub number: Option<u16>,
    pub team: String,
    /// Two letters (ISO 3166); the page turns it into a flag emoji.
    pub country: String,
    /// "#rrggbb".
    pub accent: String,
}

impl Default for Profile {
    fn default() -> Self {
        Profile { enabled: true, name: String::new(), number: None, team: String::new(), country: String::new(), accent: "#4c9aff".into() }
    }
}

impl Profile {
    /// Why this can't be saved, in words for the page.
    pub fn problem(&self) -> Option<String> {
        if self.name.chars().count() > 40 {
            return Some("Name: 40 characters at most".into());
        }
        if self.team.chars().count() > 40 {
            return Some("Team: 40 characters at most".into());
        }
        if self.number.is_some_and(|n| n > 999) {
            return Some("Number: 0 to 999".into());
        }
        if !self.country.is_empty() && !(self.country.len() == 2 && self.country.chars().all(|c| c.is_ascii_uppercase())) {
            return Some("Country: two letters, like CA".into());
        }
        let a = self.accent.as_bytes();
        if !(a.len() == 7 && a[0] == b'#' && a[1..].iter().all(u8::is_ascii_hexdigit)) {
            return Some("Colour: like #4c9aff".into());
        }
        None
    }

    fn tidy(mut self) -> Self {
        self.name = self.name.trim().to_string();
        self.team = self.team.trim().to_string();
        self.country = self.country.trim().to_ascii_uppercase();
        self.accent = self.accent.trim().to_ascii_lowercase();
        self
    }
}

pub fn load(conn: &Connection) -> Profile {
    store::setting(conn, KEY).and_then(|v| serde_json::from_str(&v).ok()).unwrap_or_default()
}

pub fn save(conn: &Connection, p: &Profile) -> rusqlite::Result<()> {
    store::set_setting(conn, KEY, &serde_json::to_string(p).unwrap_or_default())
}

#[derive(Serialize, Debug, PartialEq)]
pub struct Last {
    pub car: String,
    pub track: String,
    pub at_ms: i64,
}

/// The newest lap the player drove: the name the game gave, and what it was in.
pub fn last_seen(conn: &Connection) -> (Option<String>, Option<Last>) {
    let name = conn
        .query_row("SELECT driver FROM laps WHERE source = 'player' AND driver <> '' ORDER BY id DESC LIMIT 1", [], |r| r.get::<_, String>(0))
        .ok();
    let last = conn
        .query_row("SELECT car, track, recorded_at FROM laps WHERE source = 'player' ORDER BY id DESC LIMIT 1", [], |r| {
            Ok(Last { car: r.get(0)?, track: r.get(1)?, at_ms: r.get(2)? })
        })
        .ok();
    (name, last)
}

#[derive(Serialize)]
struct Out {
    profile: Profile,
    /// The game's player name, when laptrace has seen one: the default for an empty name.
    seen_name: Option<String>,
    last: Option<Last>,
}

fn out(conn: &Connection) -> Out {
    let (seen_name, last) = last_seen(conn);
    Out { profile: load(conn), seen_name, last }
}

async fn get_http(State(app): State<Shared>) -> Result<Json<Out>, StatusCode> {
    let path = app.db_path.clone();
    tokio::task::spawn_blocking(move || {
        let conn = store::open(&path).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        Ok(Json(out(&conn)))
    })
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
}

async fn put_http(State(app): State<Shared>, Json(p): Json<Profile>) -> Result<Json<Out>, (StatusCode, String)> {
    let p = p.tidy();
    if let Some(why) = p.problem() {
        return Err((StatusCode::BAD_REQUEST, why));
    }
    let path = app.db_path.clone();
    tokio::task::spawn_blocking(move || {
        let conn = store::open(&path).map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
        save(&conn, &p).map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
        Ok(Json(out(&conn)))
    })
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
}

pub fn routes() -> Router<Shared> {
    Router::new().route("/api/driver", get(get_http).put(put_http))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn db() -> Connection {
        store::open(Path::new(":memory:")).unwrap()
    }

    fn lap(conn: &Connection, driver: &str, car: &str, source: &str) {
        conn.execute(
            "INSERT INTO laps (game, track, layout, car, driver, lap_number, lap_ms, sector_ms, valid, kind, sample_count, samples, recorded_at, source) VALUES ('ac','monza','',?1,?2,1,90000,'[]',1,'timed',0,x'',1000,?3)",
            [car, driver, source],
        )
        .unwrap();
    }

    #[test]
    fn defaults_are_on_and_valid() {
        let p = load(&db());
        assert!(p.enabled && p.problem().is_none() && p.number.is_none());
    }

    #[test]
    fn round_trips() {
        let c = db();
        let p = Profile { name: "Pat".into(), number: Some(77), team: "Garage".into(), country: "CA".into(), ..Profile::default() };
        save(&c, &p).unwrap();
        assert_eq!(load(&c), p);
    }

    #[test]
    fn rejects_bad_values() {
        let ok = Profile::default();
        assert!(Profile { number: Some(1000), ..ok.clone() }.problem().unwrap().contains("999"));
        assert!(Profile { country: "Canada".into(), ..ok.clone() }.problem().is_some());
        assert!(Profile { accent: "red".into(), ..ok.clone() }.problem().is_some());
        assert!(Profile { name: "x".repeat(41), ..ok.clone() }.problem().is_some());
        assert!(Profile { number: Some(0), country: "CA".into(), ..ok }.problem().is_none());
    }

    #[test]
    fn tidy_cleans_up() {
        let p = Profile { name: " Pat ".into(), country: "ca".into(), accent: "#4C9AFF".into(), ..Profile::default() }.tidy();
        assert_eq!((p.name.as_str(), p.country.as_str(), p.accent.as_str()), ("Pat", "CA", "#4c9aff"));
    }

    #[test]
    fn last_seen_is_the_players_newest_lap() {
        let c = db();
        assert_eq!(last_seen(&c), (None, None));
        lap(&c, "Pat", "ks_mazda", "player");
        lap(&c, "Bot", "ks_ferrari", "ai");
        let (name, last) = last_seen(&c);
        assert_eq!(name.as_deref(), Some("Pat"));
        assert_eq!(last.unwrap().car, "ks_mazda");
    }

    #[test]
    fn missing_fields_fall_back_to_defaults() {
        let p: Profile = serde_json::from_str(r#"{"name":"A"}"#).unwrap();
        assert!(p.enabled && p.name == "A" && p.accent == "#4c9aff");
    }
}
