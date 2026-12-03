//! Stars and favourite combos (#147), kept on the server so the phone and the
//! desktop agree.
//!
//! - A **star** is a (kind, key) pair: kind `car` or `track`; the key is the
//!   web's (`evo:<car id>`, `evo:<track>|<layout>`, `ac:<track>|<layout>`;
//!   `evo:<track>|` stars every layout of a track). The server does not read
//!   the keys, only bounds them.
//! - A **favourite** is a named launcher pick (car, track, mode, weather,
//!   time, laps, AI) saved as the web sent it, opaque JSON with a size limit.
//! - **Continue** is the last pick the launcher launched, in the settings table.
//!
//! Tables are created on first use, so store.rs needs no change.

use crate::store;
use crate::Shared;
use axum::extract::{Path as UrlPath, State};
use axum::http::StatusCode;
use axum::routing::{delete, get, post, put};
use axum::{Json, Router};
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use serde_json::Value;

const LAST_KEY: &str = "evo_last_combo";
/// Longest star key, favourite name and combo JSON accepted.
const MAX_KEY: usize = 200;
const MAX_NAME: usize = 60;
const MAX_COMBO: usize = 2_000;
/// Most favourites kept; the launcher row would be unreadable past this.
const MAX_FAVOURITES: i64 = 40;

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Favourite {
    pub id: i64,
    pub name: String,
    pub combo: Value,
    pub created_ms: i64,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Stars {
    pub cars: Vec<String>,
    pub tracks: Vec<String>,
    /// Newest first.
    pub favourites: Vec<Favourite>,
    /// The last combo launched (None before the first launch).
    pub last: Option<Value>,
}

#[derive(Debug, Deserialize)]
pub struct Toggle {
    pub kind: String,
    pub key: String,
    pub on: bool,
}

#[derive(Debug, Deserialize)]
pub struct NewFavourite {
    pub name: String,
    pub combo: Value,
}

#[derive(Debug, Deserialize)]
pub struct Last {
    pub combo: Value,
}

pub fn create_tables(conn: &Connection) -> rusqlite::Result<()> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS stars (kind TEXT NOT NULL, key TEXT NOT NULL, created_ms INTEGER NOT NULL, PRIMARY KEY (kind, key));
         CREATE TABLE IF NOT EXISTS favourite_combos (id INTEGER PRIMARY KEY, name TEXT NOT NULL, combo TEXT NOT NULL, created_ms INTEGER NOT NULL);",
    )
}

fn kind_ok(k: &str) -> bool {
    k == "car" || k == "track"
}

/// A combo is a JSON object of modest size.
fn combo_ok(c: &Value) -> bool {
    c.is_object() && c.to_string().len() <= MAX_COMBO
}

pub fn load(conn: &Connection) -> rusqlite::Result<Stars> {
    create_tables(conn)?;
    let mut cars = Vec::new();
    let mut tracks = Vec::new();
    let mut q = conn.prepare("SELECT kind, key FROM stars ORDER BY created_ms, key")?;
    for r in q.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))? {
        let (k, key) = r?;
        if k == "car" { cars.push(key) } else if k == "track" { tracks.push(key) }
    }
    let mut q = conn.prepare("SELECT id, name, combo, created_ms FROM favourite_combos ORDER BY created_ms DESC, id DESC")?;
    let favourites = q
        .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, i64>(3)?)))?
        .filter_map(|r| r.ok())
        .filter_map(|(id, name, combo, created_ms)| serde_json::from_str(&combo).ok().map(|combo| Favourite { id, name, combo, created_ms }))
        .collect();
    let last = store::setting(conn, LAST_KEY).and_then(|s| serde_json::from_str(&s).ok());
    Ok(Stars { cars, tracks, favourites, last })
}

#[derive(Debug)]
pub enum Bad {
    Request,
    Db,
}

impl From<rusqlite::Error> for Bad {
    fn from(_: rusqlite::Error) -> Self {
        Bad::Db
    }
}

pub fn toggle(conn: &Connection, t: &Toggle, now_ms: i64) -> Result<(), Bad> {
    let key = t.key.trim();
    if !kind_ok(&t.kind) || key.is_empty() || key.len() > MAX_KEY {
        return Err(Bad::Request);
    }
    create_tables(conn)?;
    if t.on {
        conn.execute("INSERT OR IGNORE INTO stars (kind, key, created_ms) VALUES (?1, ?2, ?3)", params![t.kind, key, now_ms])?;
    } else {
        conn.execute("DELETE FROM stars WHERE kind = ?1 AND key = ?2", params![t.kind, key])?;
    }
    Ok(())
}

pub fn add_favourite(conn: &Connection, f: &NewFavourite, now_ms: i64) -> Result<i64, Bad> {
    let name = f.name.trim();
    if name.is_empty() || name.chars().count() > MAX_NAME || !combo_ok(&f.combo) {
        return Err(Bad::Request);
    }
    create_tables(conn)?;
    let n: i64 = conn.query_row("SELECT COUNT(*) FROM favourite_combos", [], |r| r.get(0))?;
    if n >= MAX_FAVOURITES {
        return Err(Bad::Request);
    }
    conn.execute("INSERT INTO favourite_combos (name, combo, created_ms) VALUES (?1, ?2, ?3)", params![name, f.combo.to_string(), now_ms])?;
    Ok(conn.last_insert_rowid())
}

pub fn delete_favourite(conn: &Connection, id: i64) -> Result<(), Bad> {
    create_tables(conn)?;
    conn.execute("DELETE FROM favourite_combos WHERE id = ?1", [id])?;
    Ok(())
}

pub fn set_last(conn: &Connection, combo: &Value) -> Result<(), Bad> {
    if !combo_ok(combo) {
        return Err(Bad::Request);
    }
    store::set_setting(conn, LAST_KEY, &combo.to_string())?;
    Ok(())
}

// ------------------------------------------------------------------ HTTP

pub fn routes() -> Router<Shared> {
    Router::new()
        .route("/api/stars", get(get_http).put(put_http))
        .route("/api/stars/favourites", post(add_http))
        .route("/api/stars/favourites/{id}", delete(delete_http))
        .route("/api/stars/last", put(last_http))
}

fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0)
}

/// Run `f` on the database, then answer with every star and favourite.
async fn with_db(app: Shared, f: impl FnOnce(&Connection) -> Result<(), Bad> + Send + 'static) -> Result<Json<Stars>, StatusCode> {
    let db = app.db_path.clone();
    tokio::task::spawn_blocking(move || {
        let conn = store::open(&db).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        f(&conn).map_err(|e| match e {
            Bad::Request => StatusCode::BAD_REQUEST,
            Bad::Db => StatusCode::INTERNAL_SERVER_ERROR,
        })?;
        load(&conn).map(Json).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)
    })
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
}

/// GET /api/stars
async fn get_http(State(app): State<Shared>) -> Result<Json<Stars>, StatusCode> {
    with_db(app, |_| Ok(())).await
}

/// PUT /api/stars {kind: "car"|"track", key, on}
async fn put_http(State(app): State<Shared>, Json(t): Json<Toggle>) -> Result<Json<Stars>, StatusCode> {
    with_db(app, move |c| toggle(c, &t, now_ms())).await
}

/// POST /api/stars/favourites {name, combo}
async fn add_http(State(app): State<Shared>, Json(f): Json<NewFavourite>) -> Result<Json<Stars>, StatusCode> {
    with_db(app, move |c| add_favourite(c, &f, now_ms()).map(|_| ())).await
}

/// DELETE /api/stars/favourites/{id}
async fn delete_http(State(app): State<Shared>, UrlPath(id): UrlPath<i64>) -> Result<Json<Stars>, StatusCode> {
    with_db(app, move |c| delete_favourite(c, id)).await
}

/// PUT /api/stars/last {combo}: the launcher's pick as it launched.
async fn last_http(State(app): State<Shared>, Json(l): Json<Last>) -> Result<Json<Stars>, StatusCode> {
    with_db(app, move |c| set_last(c, &l.combo)).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn db() -> Connection {
        let c = Connection::open_in_memory().unwrap();
        c.execute_batch("CREATE TABLE settings (key TEXT PRIMARY KEY, value TEXT NOT NULL)").unwrap();
        c
    }

    fn t(kind: &str, key: &str, on: bool) -> Toggle {
        Toggle { kind: kind.into(), key: key.into(), on }
    }

    #[test]
    fn empty_store() {
        let c = db();
        assert_eq!(load(&c).unwrap(), Stars { cars: vec![], tracks: vec![], favourites: vec![], last: None });
    }

    #[test]
    fn star_and_unstar() {
        let c = db();
        toggle(&c, &t("car", "evo:ks_bmw_m4_gt3", true), 1).unwrap();
        toggle(&c, &t("track", "evo:Kyalami|GP", true), 2).unwrap();
        toggle(&c, &t("car", "evo:ks_bmw_m4_gt3", true), 3).unwrap(); // twice is once
        toggle(&c, &t("car", "evo:ks_ferrari_296_gt3", true), 4).unwrap();
        let s = load(&c).unwrap();
        assert_eq!(s.cars, vec!["evo:ks_bmw_m4_gt3", "evo:ks_ferrari_296_gt3"]);
        assert_eq!(s.tracks, vec!["evo:Kyalami|GP"]);
        toggle(&c, &t("car", "evo:ks_bmw_m4_gt3", false), 5).unwrap();
        toggle(&c, &t("car", "never-starred", false), 6).unwrap();
        assert_eq!(load(&c).unwrap().cars, vec!["evo:ks_ferrari_296_gt3"]);
    }

    #[test]
    fn rejects_bad_stars() {
        let c = db();
        assert!(matches!(toggle(&c, &t("driver", "x", true), 1), Err(Bad::Request)));
        assert!(matches!(toggle(&c, &t("car", "  ", true), 1), Err(Bad::Request)));
        assert!(matches!(toggle(&c, &t("car", &"x".repeat(MAX_KEY + 1), true), 1), Err(Bad::Request)));
        assert!(load(&c).unwrap().cars.is_empty());
    }

    #[test]
    fn favourites_newest_first_and_delete() {
        let c = db();
        let a = add_favourite(&c, &NewFavourite { name: " M4 at Kyalami ".into(), combo: json!({"mode": "race", "car": "g1", "track": "Kyalami|GP", "laps": 5}) }, 10).ok().unwrap();
        let b = add_favourite(&c, &NewFavourite { name: "Spa".into(), combo: json!({"mode": "practice"}) }, 20).ok().unwrap();
        let s = load(&c).unwrap();
        assert_eq!(s.favourites.iter().map(|f| f.id).collect::<Vec<_>>(), vec![b, a]);
        assert_eq!(s.favourites[1].name, "M4 at Kyalami");
        assert_eq!(s.favourites[1].combo["laps"], 5);
        delete_favourite(&c, b).ok().unwrap();
        assert_eq!(load(&c).unwrap().favourites.len(), 1);
    }

    #[test]
    fn rejects_bad_favourites() {
        let c = db();
        let bad = |name: &str, combo: Value| matches!(add_favourite(&c, &NewFavourite { name: name.into(), combo }, 1), Err(Bad::Request));
        assert!(bad("", json!({})));
        assert!(bad(&"n".repeat(MAX_NAME + 1), json!({})));
        assert!(bad("x", json!([1, 2])));
        assert!(bad("x", json!({ "pad": "p".repeat(MAX_COMBO) })));
        for i in 0..MAX_FAVOURITES {
            add_favourite(&c, &NewFavourite { name: format!("f{i}"), combo: json!({}) }, i).ok().unwrap();
        }
        assert!(bad("one too many", json!({})));
    }

    #[test]
    fn last_combo_replaces() {
        let c = db();
        set_last(&c, &json!({"mode": "practice", "track": "Monza|GP"})).ok().unwrap();
        set_last(&c, &json!({"mode": "race", "track": "Kyalami|GP", "opponents": 9})).ok().unwrap();
        assert_eq!(load(&c).unwrap().last, Some(json!({"mode": "race", "track": "Kyalami|GP", "opponents": 9})));
        assert!(matches!(set_last(&c, &json!("nope")), Err(Bad::Request)));
    }
}
