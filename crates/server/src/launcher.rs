//! Pit wall auto-open (#71): the settings the watcher on the game PC reads
//! (deploy/pitwall-launcher). It polls /api/live and, when the game connects,
//! opens the pit wall full screen on the monitor above the TV; when the game
//! has been gone for over a minute it closes it again, or leaves it open.
//!
//! Stored in the settings table as `pitwall_open` ("true"/"false", default on)
//! and `pitwall_on_disconnect` ("close"/"leave", default close).

use crate::store;
use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::get;
use axum::{Json, Router};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum OnDisconnect {
    /// Close the pit wall once the game has been gone for over a minute.
    #[default]
    Close,
    /// Leave it open.
    Leave,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LauncherSettings {
    /// Open the pit wall when the game connects.
    pub enabled: bool,
    #[serde(default)]
    pub on_disconnect: OnDisconnect,
}

impl Default for LauncherSettings {
    fn default() -> Self {
        LauncherSettings { enabled: true, on_disconnect: OnDisconnect::Close }
    }
}

pub fn load(conn: &Connection) -> LauncherSettings {
    let d = LauncherSettings::default();
    LauncherSettings {
        enabled: store::setting(conn, "pitwall_open").map_or(d.enabled, |v| v != "false"),
        on_disconnect: match store::setting(conn, "pitwall_on_disconnect").as_deref() {
            Some("leave") => OnDisconnect::Leave,
            Some("close") => OnDisconnect::Close,
            _ => d.on_disconnect,
        },
    }
}

pub fn save(conn: &Connection, s: &LauncherSettings) -> rusqlite::Result<()> {
    store::set_setting(conn, "pitwall_open", if s.enabled { "true" } else { "false" })?;
    store::set_setting(conn, "pitwall_on_disconnect", if s.on_disconnect == OnDisconnect::Leave { "leave" } else { "close" })
}

pub fn routes() -> Router<crate::Shared> {
    Router::new().route("/api/pitwall-launcher", get(get_http).put(put_http))
}

async fn get_http(State(app): State<crate::Shared>) -> Result<Json<LauncherSettings>, StatusCode> {
    let db = app.db_path.clone();
    tokio::task::spawn_blocking(move || {
        let conn = store::open(&db).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        Ok(Json(load(&conn)))
    })
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
}

async fn put_http(State(app): State<crate::Shared>, Json(s): Json<LauncherSettings>) -> Result<Json<LauncherSettings>, StatusCode> {
    let db = app.db_path.clone();
    tokio::task::spawn_blocking(move || {
        let conn = store::open(&db).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        save(&conn, &s).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        Ok(Json(load(&conn)))
    })
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
}

#[cfg(test)]
mod tests {
    use super::*;

    fn db() -> Connection {
        store::open(std::path::Path::new(":memory:")).unwrap()
    }

    #[test]
    fn defaults_to_open_and_close() {
        let conn = db();
        assert_eq!(load(&conn), LauncherSettings { enabled: true, on_disconnect: OnDisconnect::Close });
    }

    #[test]
    fn round_trips() {
        let conn = db();
        let s = LauncherSettings { enabled: false, on_disconnect: OnDisconnect::Leave };
        save(&conn, &s).unwrap();
        assert_eq!(load(&conn), s);
    }

    #[test]
    fn json_shape() {
        let s: LauncherSettings = serde_json::from_str(r#"{"enabled":true,"on_disconnect":"leave"}"#).unwrap();
        assert_eq!(s.on_disconnect, OnDisconnect::Leave);
        let s: LauncherSettings = serde_json::from_str(r#"{"enabled":false}"#).unwrap();
        assert_eq!(s.on_disconnect, OnDisconnect::Close);
        assert_eq!(serde_json::to_string(&LauncherSettings::default()).unwrap(), r#"{"enabled":true,"on_disconnect":"close"}"#);
    }
}
