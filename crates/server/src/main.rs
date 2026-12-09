//! laptrace-server: receives raw shared-memory pages from laptrace-bridge over
//! UDP, decodes them per game, and serves a live debug page + WebSocket.

mod achievements;
mod ac;
mod acc;
mod accsetup;
mod acclaunch;
mod accsession;
mod bridgecheck;
mod aclaunch;
mod livery; // livery editor (docs/livery-editor.md)
mod liverydds;
mod liverykn5;
mod liveryfinish;
mod liveryskins;
mod liverydetail;
mod accliv; // ACC custom liveries (docs/livery-editor.md, "ACC")
mod evoliv; // EVO saved cars: colours, finish, number (docs/livery-editor.md, "EVO")
mod backgrounds; // page background from the user's screenshots (#271)
mod backup;
mod banter;
mod brakepoints;
mod carcompare;
mod challenge;
mod cornercoach;
mod rlcoach;
mod rlshadow; // RL driver shadow mode: the policy beside your driving, no pad (#241)
mod codriver; // AC Rally co-driver (#76)
mod cars;
mod consistency;
mod corners;
mod debrief;
mod distance;
mod edges;
mod idealline;
mod evoauto;
mod evocontent;
mod evoguard;
mod evoimages;
mod evoinput;
mod evolaunch;
mod evolivery;
mod evomodmgr;
mod evomods;
mod firstrun; // first-run setup page (#256)
mod evofreeroam;
mod evoworld; // free roam map, key art, routes, tips for #/evo/freeroam
mod evoopts;
mod evostats;
mod evosetup;
mod evosetups;
mod engineer;
mod exclude;
mod focus;
mod fundamentals;
mod junk;
mod goals;
mod practice;
mod pressure;
mod progress;
mod races;
mod rally;
mod refcombo; // the live reference only for the combo the game is on
mod rallymap; // AC Rally map fix: stored runs back in AC's coordinates
mod rallytemps; // AC Rally writes kelvin: live pages and stored runs in °C
mod launchpics; // pictures for the ACC and AC Rally launcher cards
mod rallylaunch;
mod rallystage;
mod rallylive; // AC Rally: live stage delta, splits, distance to go
mod rallysurface; // AC Rally: stage surface from the game's road materials
mod rallycoach; // AC Rally: time lost per pace-note corner, engineer tips
mod ratings;
mod ideal;
mod simlap;
mod spokendebrief;
mod launcher;
mod lights; // WLED shift/flag matrices + ambient strip (#347)
mod lights_ddp;
mod lights_layout;
mod limits;
mod lockups;
mod ffbhealth;
mod wheelfix; // wheel health step 3: suggestions, AC apply/restore (#309)
mod mastery;
mod references;
mod moments; // highlight moments: PBs, passes, incidents, battles (#305)
mod clips; // clips cut from the OBS recordings (#305)
mod clipoverlay; // telemetry strip and title cards for clips (#305)
mod clipreel; // overlay / 9:16 clips and the session reel (#305)
mod mldrive; // RL driver arm switch (#98 phase 2)
mod mlproc; // RL driver processes run from the page (#98)
mod mlreal; // RL driver learning from its laps in the game: its laps are not the player's (#98)
mod mlexp; // training experiments outside the night loop (#405)
mod mlruns; // RL driver run logs and calibration (#98)
mod mlgen; // RL driver night training: generations, learning, A/B (#357)
mod mlmiles; // RL driver night training: milestones and the data export (#357)
mod mlnight; // RL driver night training loop (#357)
mod mlprogress; // RL driver night training: the progress bar (#357)
mod mlrespawn; // RL driver night training: restart the session in AC instead of relaunching it (#357)
mod steamlog; // Steam waiting for a click before a launch (#357)
mod mlsetup; // RL driver setup checklist (#219)
mod motec;
mod notify;
mod handling;
mod health;
mod healthlog; // PC health log, freeze-surviving (#202)
mod offtrack; // incident heatmap per track (#239)
mod others;
mod pacenotes; // AC Rally pace notes (#76)
mod recce; // AC Rally recce: pace notes said on push-to-talk (#344)
mod plan;
mod recorder;
mod recording;
mod registercars;
mod reference;
mod platform; // Linux / Windows differences (#254)
mod rigbusy; // 'a game is running' lock (#202)
mod rldemo; // RL driver one-button demo lap (#220)
mod acrl; // RL driver in AC: controls preset, Hotlap start (#281)
mod realdriver; // real-car RL driving: off unless built with --features real-driver (#259)
mod status; // one header status dot (#225)
mod rival;
mod sessions;
mod sessiontypes; // every session type in the launcher (#143)
mod stars;
mod setup;
mod setupfx;
mod setupsim; // setup suggestions from the simulated car (#248)
mod setupwrite;
mod shadowcoach;
mod shaker;
mod spotter;
mod share;
mod store;
mod strategy;
mod gaptrend; // gain/lose trend on the relative + session ideal (#14)
mod talk;
mod trackpage;
mod trackbrief; // new-track brief before the first laps (#345)
mod carpage; // #284
mod carpics; // car pictures for AC Rally / ACC: the game's own (AC Rally), screenshots
mod iostore; // read-only UE5 IoStore reader for carpics (unencrypted containers only)
mod ghost;
mod evoghost; // AC EVO native .ghost files (#207)
mod cspghost;
mod driverprofile; // phone idle screen: driver name and number
mod obssetup; // Settings → Video: set up OBS for me (#267)
mod ptt;
mod trailbrake;
mod training; // training plans: skills, drills, weekly plan (#307)
mod drillmode; // live drill mode: laps scored against the picked drill (#307)
mod versions;
mod replay3d; // 3D replay positions (#308)
mod video; // screen recordings synced to laps (#247)
mod awake; // keep the screen on while recording
mod vidcheck; // flag recordings whose picture froze
mod weekly;

use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::extract::{Path as UrlPath, Query, State};
use axum::http::StatusCode;
use axum::response::{Html, IntoResponse};
use axum::routing::get;
use axum::{Json, Router};
use laptrace_proto::{decode, Game, Page, DEFAULT_UDP_PORT, MAX_PAGE};
use serde::Serialize;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::net::UdpSocket;

const DEFAULT_HTTP_PORT: u16 = 8420;
const LIVE_EVERY: Duration = Duration::from_millis(33);

#[derive(Default)]
struct Live {
    game: Option<Game>,
    last_rx: Option<Instant>,
    physics: Option<ac::Physics>,
    graphics: Option<ac::Graphics>,
    statics: Option<ac::Static>,
    /// Packets per page since the last rate sample, and the computed rates.
    counts: [u32; 5],
    rates: [f32; 5],
    rate_mark: Option<Instant>,
    /// Last raw body per page, for checking layouts against the game.
    raw: [Vec<u8>; 5],
    /// The player's setup and in-car settings (from the laptrace CSP app).
    setup: Option<setup::Setup>,
    setup_rx: Option<Instant>,
    /// Every car on track (from the laptrace CSP Lua app), when it is running.
    cars: Option<cars::Cars>,
    cars_rx: Option<Instant>,
    gap_trend: gaptrend::Tracker,
    /// Version byte of the last packet's bridge, and the cars page's layout version.
    bridge_version: Option<u8>,
    csp_layout: Option<i32>,
    session: cars::SessionTracker,
    others: others::OtherRecorder,
    /// The current race's leader, so its laps can be kept when the race ends.
    race_watch: Option<RaceWatch>,
    /// The player's race in progress, for the race log (#75).
    races: races::Tracker,
    recorder: recorder::Recorder,
    /// Recording paused by hand (#66; kept in the settings table).
    rec_paused: bool,
    /// Why laps are not recorded right now (pause, EVO free roam), for the status and the log.
    rec_skip: Option<String>,
    /// Car/track the reference lap was last requested for.
    ref_combo: Option<String>,
    /// AC EVO: its own static page (track, session), and the lap counter the
    /// server keeps because EVO's lap fields are not documented well enough.
    evo_static: Option<acc::EvoStatic>,
    evo_laps: acc::EvoLaps,
    /// EVO lap fields as the game reports them, for checking the counter live.
    evo_check: Option<serde_json::Value>,
    /// AC Rally: finished stages, counted by the server (rally.rs).
    rally: rally::Stages,
}

#[derive(Clone, Debug)]
struct RaceWatch {
    winner_index: usize,
    winner_name: String,
}

enum WriterMsg {
    Lap(store::Context, recorder::FinishedLap, store::LapSetup),
    /// Another driver finished a lap.
    Other(store::Context, others::OtherLap),
    /// The race is over: keep the winner's laps.
    RaceEnd(RaceWatch),
    LoadRef(store::Context),
}

/// The personal-best lap for a car/track combo, used for the live delta.
type Reference = Arc<Mutex<Option<(String, reference::RefLap)>>>;

struct App {
    /// Assetto Corsa install folder (for track data such as the AI line).
    ac_root: PathBuf,
    live: Mutex<Live>,
    writer: Mutex<mpsc::Sender<WriterMsg>>,
    reference: Reference,
    db_path: PathBuf,
    /// The race engineer's rules, voice and listeners (#33).
    engineer: engineer::Hub,
    /// Bass shakers (#32), fed from every physics page.
    shaker: Arc<shaker::Shaker>,
}

type Shared = Arc<App>;

#[derive(Serialize)]
struct Snapshot {
    game: Option<&'static str>,
    connected: bool,
    age_ms: Option<u128>,
    gear: Option<String>,
    physics: Option<ac::Physics>,
    graphics: Option<ac::Graphics>,
    statics: Option<ac::Static>,
    /// Packets per second for physics, graphics, static, cars, setup.
    rates_hz: [f32; 5],
    note: Option<&'static str>,
    laps_recorded: u32,
    /// Why laps are not being recorded (None = recording).
    not_recording: Option<String>,
    lap_samples_buffered: usize,
    /// Live gain (negative) or loss (positive) vs the personal best, in ms.
    delta_ms: Option<i32>,
    ref_lap_ms: Option<i32>,
    ref_lap_id: Option<i64>,
    /// Theoretical best for the car/track (best mini-sectors of every valid lap).
    ideal_ms: Option<i32>,
    /// Personal best + current delta.
    predicted_ms: Option<i32>,
    /// Gain/lose per lap on the cars ahead and behind, and the session's ideal lap.
    gap_trend: Option<gaptrend::Trend>,
    /// All cars, ordered for the timing table (None when the CSP app is not running).
    cars: Option<cars::Cars>,
    /// Live in-car settings (brake bias, TC, ABS, engine brake...).
    incar: Option<setup::InCar>,
    /// AC EVO only: the game's raw lap fields next to the server's count.
    #[serde(skip_serializing_if = "Option::is_none")]
    evo_check: Option<serde_json::Value>,
    /// Bridge or in-game app out of step with this server (empty when all match).
    warnings: Vec<String>,
    /// AC Rally only: delta to the stage's best run, splits, distance to go.
    #[serde(skip_serializing_if = "Option::is_none")]
    rally: Option<rallylive::LiveStage>,
}

fn snapshot(live: &Live, reference: &Reference) -> Snapshot {
    let refl = reference.lock().unwrap();
    let now = live.statics.as_ref().map(|st| refcombo::live_combo(live.game.map(Game::name).unwrap_or("ac"), st));
    let r = refl.as_ref().filter(|(combo, _)| refcombo::applies(combo, live.ref_combo.as_deref(), now.as_deref())).map(|(_, r)| r);
    let delta_ms = match (r, live.graphics.as_ref()) {
        (Some(r), Some(g)) if g.status == 2 => r.delta(g.current_ms, g.norm_pos),
        _ => None,
    };
    let age = live.last_rx.map(|t| t.elapsed());
    let note = match live.game {
        Some(Game::Ac) | None => None,
        Some(Game::Acc) => Some("ACC layout from Kunos's documentation, not yet checked in a live session (issue #3)"),
        Some(Game::Evo) => Some("AC EVO layout from community documentation, not yet checked in a live session (issue #3)"),
        Some(Game::Rally) => Some("AC Rally layout read from the game's code, not yet checked in a live session (issue #76)"),
    };
    Snapshot {
        game: live.game.map(Game::name),
        connected: age.is_some_and(|a| a < Duration::from_secs(2)),
        age_ms: age.map(|a| a.as_millis()),
        gear: live.physics.as_ref().map(|p| ac::gear_label(p.gear_raw)),
        physics: live.physics.clone(),
        graphics: live.graphics.clone(),
        statics: live.statics.clone(),
        rates_hz: live.rates,
        note,
        laps_recorded: live.recorder.laps_recorded,
        not_recording: live.rec_skip.clone().or_else(|| live.rec_paused.then(|| "Recording paused".to_string())),
        lap_samples_buffered: live.recorder.buffered(),
        delta_ms,
        ref_lap_ms: r.map(|r| r.lap_ms),
        ref_lap_id: r.map(|r| r.lap_id),
        ideal_ms: r.and_then(|r| r.ideal_ms),
        predicted_ms: r.zip(delta_ms).map(|(r, d)| r.lap_ms + d),
        gap_trend: live.cars.as_ref().filter(|_| live.cars_rx.is_some_and(|t| t.elapsed() < Duration::from_secs(2))).map(|_| live.gap_trend.latest().clone()),
        cars: live.cars.clone().filter(|_| live.cars_rx.is_some_and(|t| t.elapsed() < Duration::from_secs(2))),
        incar: live
            .setup
            .as_ref()
            .filter(|_| live.setup_rx.is_some_and(|t| t.elapsed() < Duration::from_secs(2)))
            .map(|s| s.incar.clone()),
        evo_check: live.evo_check.clone().filter(|_| live.game == Some(Game::Evo)),
        rally: rallylive::snapshot(live.game == Some(Game::Rally), live.graphics.as_ref(), live.statics.as_ref()),
        warnings: versions::warnings(
            live.bridge_version.filter(|_| age.is_some_and(|a| a < Duration::from_secs(10))),
            live.csp_layout.filter(|_| live.cars_rx.is_some_and(|t| t.elapsed() < Duration::from_secs(10))),
        ),
    }
}

async fn udp_loop(sock: UdpSocket, app: Shared) {
    let mut buf = vec![0u8; MAX_PAGE + 64];
    loop {
        let Ok((n, _)) = sock.recv_from(&mut buf).await else { continue };
        let Some((h, body)) = decode(&buf[..n]) else { continue };
        let mut l = app.live.lock().unwrap();
        l.game = Some(h.game);
        l.last_rx = Some(Instant::now());
        l.bridge_version = Some(h.bridge);
        l.counts[h.page as usize - 1] += 1;
        let now = Instant::now();
        let mark = *l.rate_mark.get_or_insert(now);
        let dt = now.duration_since(mark).as_secs_f32();
        if dt >= 1.0 {
            let counts = l.counts;
            l.rates = counts.map(|c| c as f32 / dt);
            l.counts = [0; 5];
            l.rate_mark = Some(now);
        }
        l.raw[h.page as usize - 1] = body.to_vec();
        if h.page == Page::Cars {
            l.csp_layout = versions::csp_layout(body);
            let mut decoded = cars::decode(body);
            if let Some(c) = decoded.as_mut() {
                if l.session.apply(c) {
                    l.others.reset();
                    if let Some(w) = l.race_watch.take() {
                        let _ = app.writer.lock().unwrap().send(WriterMsg::RaceEnd(w));
                    }
                }
                if c.session_type == 3 {
                    if let Some(leader) = c.cars.first() {
                        l.race_watch = Some(RaceWatch { winner_index: leader.index, winner_name: leader.name.clone() });
                    }
                }
                let live = l.graphics.as_ref().is_some_and(|g| g.status == 2) && l.rec_skip.is_none();
                if let (true, Some(st)) = (live, l.statics.clone()) {
                    for lap in l.others.on_cars(c) {
                        let ctx = store::Context {
                            game: l.game.map(Game::name).unwrap_or("ac").to_string(),
                            track: st.track.clone(),
                            layout: st.track_config.clone(),
                            car: lap.car_id.clone(),
                            driver: lap.driver.clone(),
                            track_length_m: st.track_length_m,
                        };
                        let _ = app.writer.lock().unwrap().send(WriterMsg::Other(ctx, lap));
                    }
                }
            }
            if let Some(c) = decoded.as_ref() {
                l.gap_trend.update_now(c);
            }
            l.cars = decoded;
            l.cars_rx = Some(Instant::now());
        } else if h.page == Page::Setup {
            l.setup = setup::decode(body);
            l.setup_rx = Some(Instant::now());
        } else if h.game == Game::Ac {
            match h.page {
                Page::Physics => l.physics = ac::physics(body),
                Page::Graphics => {
                    l.graphics = ac::graphics(body);
                    record_frame(&mut l, &app);
                }
                Page::Static => l.statics = ac::statics(body),
                Page::Cars | Page::Setup => {}
            }
        } else if h.game == Game::Rally {
            let lv = &mut *l;
            if rally::on_page(h.page, body, &mut lv.physics, &mut lv.graphics, &mut lv.statics, &mut lv.rally) {
                rallylive::on_frame(lv.graphics.as_ref(), lv.statics.as_ref()); // split times
                record_frame(lv, &app);
            }
        } else {
            acc_evo_page(&mut l, h.game, h.page, body, &app);
        }
        if matches!(h.page, Page::Cars | Page::Graphics) {
            races::on_frame(&mut l, &app);
            moments::on_frame(&l, &app); // race trace for overtakes and battles (#305)
        }
        if h.page == Page::Physics {
            let max_rpm = l.physics.as_ref().map(|p| p.current_max_rpm).filter(|&r| r > 0).or(l.statics.as_ref().map(|s| s.max_rpm));
            if let Some(st) = &l.statics {
                app.shaker.set_car(h.game, &st.car);
            }
            app.shaker.feed(h.game, body, l.graphics.as_ref().map(|g| g.status), max_rpm);
        }
    }
}

/// ACC and EVO pages, decoded into the AC-shaped structs; their graphics page
/// also carries every car's position, which becomes the live map's cars list.
fn acc_evo_page(l: &mut Live, game: Game, page: Page, body: &[u8], app: &App) {
    match (game, page) {
        (Game::Acc, Page::Physics) => l.physics = acc::acc_physics(body),
        (Game::Evo, Page::Physics) => l.physics = acc::evo_physics(body),
        (Game::Acc, Page::Static) => l.statics = acc::acc_statics(body),
        (Game::Evo, Page::Static) => l.evo_static = acc::evo_statics(body),
        (Game::Acc, Page::Graphics) => {
            let Some(a) = acc::acc_graphics(body) else {
                l.graphics = None;
                return;
            };
            let (name, len) = l.statics.as_ref().map(|s| (s.player.clone(), s.track_length_m)).unwrap_or_default();
            l.cars = Some(acc::cars_list(&a.cars, &a.g, &name, acc::acc_session_to_csp(a.g.session), len));
            l.cars_rx = Some(Instant::now());
            l.graphics = Some(a.g);
            record_frame(l, app);
        }
        (Game::Evo, Page::Graphics) => {
            let Some(mut e) = acc::evo_graphics(body) else {
                l.graphics = None;
                return;
            };
            let session = l.evo_static.as_ref().map_or(-1, |s| s.session);
            e.g.session = session;
            l.evo_laps.apply(&mut e.g);
            if let Some(st) = &l.evo_static {
                let max_rpm = l.physics.as_ref().map_or(0, |p| p.current_max_rpm);
                l.statics = Some(acc::evo_merge_static(st, &e, max_rpm));
            }
            l.evo_check = Some(serde_json::json!({
                "counted_laps": e.g.completed_laps,
                "total_lap_count": e.total_lap_count,
                "session_current_lap": e.session_current_lap,
                "sm_version": l.evo_static.as_ref().map(|s| s.sm_version.clone()),
                "game_version": l.evo_static.as_ref().map(|s| s.game_version.clone()),
            }));
            let (name, len) = l.statics.as_ref().map(|s| (s.player.clone(), s.track_length_m)).unwrap_or_default();
            l.cars = Some(acc::cars_list(&e.cars, &e.g, &name, acc::evo_session_to_csp(session), len));
            l.cars_rx = Some(Instant::now());
            l.graphics = Some(e.g);
            record_frame(l, app);
        }
        _ => {}
    }
}

/// Feed the recorder; hand finished laps to the writer thread, and ask for the
/// reference lap whenever the car/track changes.
fn record_frame(l: &mut Live, app: &App) {
    let (Some(p), Some(g), Some(st)) = (l.physics.clone(), l.graphics.clone(), l.statics.clone()) else { return };
    let ctx = store::Context {
        game: l.game.map(Game::name).unwrap_or("ac").to_string(),
        track: st.track,
        layout: st.track_config,
        car: st.car,
        driver: st.player,
        track_length_m: st.track_length_m,
    };
    if g.status == 2 && !ctx.car.is_empty() && l.ref_combo.as_deref() != Some(ctx.combo().as_str()) {
        l.ref_combo = Some(ctx.combo());
        let _ = app.writer.lock().unwrap().send(WriterMsg::LoadRef(ctx.clone()));
    }
    let skip = recording::skip_reason(l.game, l.evo_static.as_ref().map(|s| s.session), l.rec_paused);
    if skip != l.rec_skip {
        eprintln!("laptrace-server: recording {}", skip.as_deref().unwrap_or("on"));
        l.rec_skip = skip;
    }
    if l.rec_skip.is_some() {
        // Drop the lap in progress: resuming starts a fresh (partial) lap.
        let n = l.recorder.laps_recorded;
        l.recorder = recorder::Recorder::default();
        l.recorder.laps_recorded = n;
        return;
    }
    let Some(lap) = l.recorder.on_frame(&recorder::Frame::new(&p, &g)) else { return };
    eprintln!("laptrace-server: lap {} {} ms valid={} ({:?})", lap.lap_number, lap.lap_ms, lap.valid, lap.kind);
    // The setup in use when the lap ended (fresh only: a stale one belongs to an earlier session).
    let lap_setup = l
        .setup
        .as_ref()
        .filter(|_| l.setup_rx.is_some_and(|t| t.elapsed() < Duration::from_secs(5)))
        .map(|s| store::LapSetup {
            text: (!s.text.is_empty()).then(|| s.text.clone()),
            incar: serde_json::to_string(&s.incar).ok(),
        })
        .unwrap_or_default();
    if !mlreal::mark(&ctx, &lap) {
        goals::on_lap(&app.db_path, &ctx, &lap);
    }
    let _ = app.writer.lock().unwrap().send(WriterMsg::Lap(ctx, lap, lap_setup));
}

async fn ws_handler(ws: WebSocketUpgrade, State(app): State<Shared>) -> impl IntoResponse {
    ws.on_upgrade(move |socket| push_live(socket, app))
}

async fn push_live(socket: WebSocket, app: Shared) {
    push_every(socket, LIVE_EVERY, move || {
        let l = app.live.lock().unwrap();
        serde_json::to_string(&snapshot(&l, &app.reference)).unwrap_or_default()
    })
    .await
}

/// Send `make()` every `every` until the client goes away. Reads as well as writes:
/// a socket that is never read never answers the client's pings, and the RL driver's
/// client (Python websockets: a ping every 20 s, 20 s to answer) dropped the feed
/// 41 s into every drive (#373).
async fn push_every(mut socket: WebSocket, every: Duration, make: impl Fn() -> String) {
    let mut tick = tokio::time::interval(every);
    loop {
        tokio::select! {
            _ = tick.tick() => {
                if socket.send(Message::Text(make().into())).await.is_err() {
                    return;
                }
            }
            r = socket.recv() => if !matches!(r, Some(Ok(_))) { return },
        }
    }
}

/// Lengths and a hex dump of the last raw page of each kind.
async fn raw_json(State(app): State<Shared>) -> impl IntoResponse {
    let l = app.live.lock().unwrap();
    let pages: Vec<serde_json::Value> = Page::ALL
        .iter()
        .zip(l.raw.iter())
        .map(|(p, b)| {
            let hex: Vec<String> = b.chunks(16).take(24).map(|c| c.iter().map(|x| format!("{x:02x}")).collect::<Vec<_>>().join(" ")).collect();
            serde_json::json!({ "page": format!("{p:?}"), "len": b.len(), "hex": hex })
        })
        .collect();
    Json(serde_json::json!({ "game": l.game.map(Game::name), "pages": pages }))
}

async fn live_json(State(app): State<Shared>) -> impl IntoResponse {
    let l = app.live.lock().unwrap();
    Json(serde_json::to_value(snapshot(&l, &app.reference)).unwrap_or_default())
}

#[derive(serde::Deserialize)]
struct ListQuery {
    limit: Option<i64>,
}

async fn laps_json(State(app): State<Shared>, Query(q): Query<ListQuery>) -> Result<Json<serde_json::Value>, StatusCode> {
    let path = app.db_path.clone();
    let limit = q.limit.unwrap_or(100).clamp(1, 1000);
    tokio::task::spawn_blocking(move || {
        let conn = store::open(&path).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        let rows = store::list(&conn, limit).map_err(|e| {
            eprintln!("laptrace-server: listing laps failed: {e}");
            StatusCode::INTERNAL_SERVER_ERROR
        })?;
        Ok(Json(serde_json::to_value(rows).unwrap_or_default()))
    })
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
}

async fn lap_samples_json(State(app): State<Shared>, UrlPath(id): UrlPath<i64>) -> Result<Json<serde_json::Value>, StatusCode> {
    let path = app.db_path.clone();
    tokio::task::spawn_blocking(move || {
        let conn = store::open(&path).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        match store::samples(&conn, id) {
            Ok(Some(v)) => Ok(Json(v)),
            Ok(None) => Err(StatusCode::NOT_FOUND),
            Err(_) => Err(StatusCode::INTERNAL_SERVER_ERROR),
        }
    })
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
}

/// `<repo>/web/dist` when running from `<repo>/target/release/`.
/// A lap's setup: raw INI, parsed values, and in-car settings (all null if not recorded).
async fn setup_json(State(app): State<Shared>, UrlPath(id): UrlPath<i64>) -> Result<Json<serde_json::Value>, StatusCode> {
    let path = app.db_path.clone();
    tokio::task::spawn_blocking(move || {
        let conn = store::open(&path).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        let (text, incar) = store::lap_setup(&conn, id).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?.ok_or(StatusCode::NOT_FOUND)?;
        let values = text.as_deref().map(setup::parse);
        let incar: Option<serde_json::Value> = incar.and_then(|j| serde_json::from_str(&j).ok());
        Ok(Json(serde_json::json!({ "text": text, "values": values, "incar": incar })))
    })
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
}

/// Theoretical best for the car/track of lap `id`, plus that lap's mini-sectors.
async fn ideal_json(State(app): State<Shared>, UrlPath(id): UrlPath<i64>) -> Result<Json<serde_json::Value>, StatusCode> {
    let path = app.db_path.clone();
    tokio::task::spawn_blocking(move || {
        let conn = store::open(&path).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        let (ctx, lap_ms, blob) = store::lap_with_context(&conn, id).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?.ok_or(StatusCode::NOT_FOUND)?;
        let to_ref = |id: i64, ms: i32, blob: &[u8]| {
            let cols = recorder::decode_columns(blob);
            reference::RefLap::new(id, ms, &cols[1], &cols[0])
        };
        let laps: Vec<ideal::LapInput> = store::valid_laps(&conn, &ctx)
            .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
            .into_iter()
            .filter_map(|(id, ms, sectors, blob)| Some(ideal::LapInput { id, lap_ms: ms, sector_ms: sectors, reference: to_ref(id, ms, &blob)? }))
            .collect();
        let this = to_ref(id, lap_ms, &blob);
        let n = ideal::mini_sector_count(ctx.track_length_m);
        let r = ideal::compute(&laps, n, this.as_ref().map(|r| (r, lap_ms)));
        Ok(Json(serde_json::to_value(r).unwrap_or_default()))
    })
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
}

/// The stitched theoretical-best lap for lap `id`'s car/track, as sample columns.
async fn ideal_samples_json(State(app): State<Shared>, UrlPath(id): UrlPath<i64>) -> Result<Json<serde_json::Value>, StatusCode> {
    let path = app.db_path.clone();
    tokio::task::spawn_blocking(move || {
        let conn = store::open(&path).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        let (ctx, _, _) = store::lap_with_context(&conn, id).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?.ok_or(StatusCode::NOT_FOUND)?;
        let mut inputs = Vec::new();
        let mut by_id = std::collections::HashMap::new();
        for (lid, ms, sectors, blob) in store::valid_laps(&conn, &ctx).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)? {
            let cols = recorder::decode_columns(&blob);
            let Some(r) = reference::RefLap::new(lid, ms, &cols[1], &cols[0]) else { continue };
            inputs.push(ideal::LapInput { id: lid, lap_ms: ms, sector_ms: sectors, reference: r.clone() });
            by_id.insert(lid, (r, cols));
        }
        let n = ideal::mini_sector_count(ctx.track_length_m);
        let result = ideal::compute(&inputs, n, None);
        if result.ideal_ms.is_none() {
            return Err(StatusCode::NOT_FOUND);
        }
        let cols = ideal::compose(&result.segments, &by_id);
        let map: serde_json::Map<String, serde_json::Value> =
            recorder::FIELDS.iter().zip(cols).map(|(k, v)| (k.to_string(), serde_json::json!(v))).collect();
        Ok(Json(serde_json::Value::Object(map)))
    })
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
}

#[derive(serde::Deserialize, serde::Serialize)]
struct Settings {
    keep_all_cars: bool,
}

async fn settings_get(State(app): State<Shared>) -> Result<Json<Settings>, StatusCode> {
    let path = app.db_path.clone();
    tokio::task::spawn_blocking(move || {
        let conn = store::open(&path).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        Ok(Json(Settings { keep_all_cars: store::setting(&conn, "keep_all_cars").as_deref() == Some("true") }))
    })
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
}

async fn settings_put(State(app): State<Shared>, Json(s): Json<Settings>) -> Result<Json<Settings>, StatusCode> {
    let path = app.db_path.clone();
    tokio::task::spawn_blocking(move || {
        let conn = store::open(&path).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        store::set_setting(&conn, "keep_all_cars", if s.keep_all_cars { "true" } else { "false" }).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        Ok(Json(s))
    })
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
}

#[derive(serde::Deserialize)]
struct RecordingBody {
    paused: bool,
}

fn recording_state(l: &Live) -> serde_json::Value {
    serde_json::json!({ "paused": l.rec_paused, "reason": l.rec_skip.clone().or_else(|| l.rec_paused.then(|| "Recording paused".to_string())) })
}

/// Recording on or paused (#66), and why laps are not recorded right now.
async fn recording_json(State(app): State<Shared>) -> Json<serde_json::Value> {
    Json(recording_state(&app.live.lock().unwrap()))
}

async fn put_recording(State(app): State<Shared>, Json(b): Json<RecordingBody>) -> Result<Json<serde_json::Value>, StatusCode> {
    let path = app.db_path.clone();
    tokio::task::spawn_blocking(move || {
        let conn = store::open(&path).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
        let _ = junk::note_pause(&conn, b.paused, junk::now_ms()); // #107: "paused part-way"
        store::set_setting(&conn, "recording_paused", if b.paused { "true" } else { "false" }).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)
    })
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)??;
    let mut l = app.live.lock().unwrap();
    l.rec_paused = b.paused;
    Ok(Json(recording_state(&l)))
}

#[derive(serde::Deserialize)]
struct EdgesQuery {
    track: String,
    #[serde(default)]
    layout: String,
    /// When given and the game has no AI line file, edges come from driven laps.
    #[serde(default)]
    game: String,
}

/// Track edges from the game's AI line, for drawing the road on corner maps.
async fn edges_json(State(app): State<Shared>, Query(q): Query<EdgesQuery>) -> Result<Json<edges::Edges>, StatusCode> {
    let root = app.ac_root.clone();
    let db_path = app.db_path.clone();
    tokio::task::spawn_blocking(move || {
        if q.game.is_empty() || q.game == "ac" {
            if let Some(path) = edges::find(&root, &q.track, &q.layout) {
                let bytes = std::fs::read(&path).map_err(|_| StatusCode::NOT_FOUND)?;
                return edges::parse(&bytes).map(Json).ok_or(StatusCode::UNPROCESSABLE_ENTITY);
            }
            if q.game.is_empty() {
                return Err(StatusCode::NOT_FOUND);
            }
        }
        // No AI line (ACC, EVO, or an AC track without one): where cars have driven.
        let blobs = {
            let conn = store::open(&db_path).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
            store::track_paths(&conn, &q.game, &q.track, &q.layout, 60).map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
        };
        let paths: Vec<edges::Path2> = blobs
            .iter()
            .map(|b| {
                let mut c = recorder::decode_columns(b);
                let col = |name: &str| recorder::FIELDS.iter().position(|f| *f == name).unwrap_or(0);
                edges::Path2 { x: std::mem::take(&mut c[col("x")]), z: std::mem::take(&mut c[col("z")]), speed: std::mem::take(&mut c[col("speed_kmh")]) }
            })
            .collect();
        edges::from_laps(&paths).map(Json).ok_or(StatusCode::NOT_FOUND)
    })
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
}

/// The game's own ideal racing line for a track (#204, idealline.rs).
async fn ideal_line_json(State(app): State<Shared>, Query(q): Query<EdgesQuery>) -> Result<Json<idealline::IdealLine>, (StatusCode, String)> {
    let (root, db) = (app.ac_root.clone(), app.db_path.clone());
    tokio::task::spawn_blocking(move || idealline::get(&root, &db, &q.game, &q.track, &q.layout))
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
        .map(|l| Json((*l).clone()))
        .map_err(|e| (StatusCode::NOT_FOUND, e))
}

fn default_web_dir() -> PathBuf {
    if let Some(d) = firstrun::packaged_web_dir(std::env::current_exe().ok()) {
        return d; // the Windows zip / Linux tarball: web/ beside the exe (#256)
    }
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent()?.parent()?.parent().map(|repo| repo.join("web/dist")))
        .unwrap_or_else(|| PathBuf::from("web/dist"))
}

fn default_db_path() -> PathBuf {
    platform::data_dir().join("laptrace.db")
}

/// Keep or drop another driver's lap: everything when "keep whole race" is on;
/// otherwise only a new fastest valid lap for its car/track.
fn store_other(conn: &rusqlite::Connection, ctx: &store::Context, lap: &others::OtherLap) {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64);
    references::on_other_lap(conn, ctx, lap.remote, lap.valid && lap.kind == recorder::LapKind::Timed, lap.lap_ms, now); // an AI reference being measured
    let source = if lap.remote { "remote" } else { "ai" };
    let keep_all = store::setting(conn, "keep_all_cars").as_deref() == Some("true");
    let fastest = lap.valid
        && lap.kind == recorder::LapKind::Timed
        && store::fastest_other(conn, ctx).ok().flatten().is_none_or(|(_, ms)| lap.lap_ms < ms);
    if !keep_all && !fastest {
        return;
    }
    let tag = match (keep_all, fastest) {
        (true, true) => "race fastest",
        (true, false) => "race",
        _ => "fastest",
    };
    let finished = other_as_finished(lap);
    match store::insert(conn, ctx, &finished, &store::LapSetup::default(), &store::Owner { source, tag: Some(tag.into()) }) {
        Ok(id) => {
            if fastest {
                let _ = store::retire_fastest(conn, ctx, id);
            }
            eprintln!("laptrace-server: kept {}'s lap {} ({} ms, {tag})", lap.driver, lap.lap_number, lap.lap_ms);
        }
        Err(e) => eprintln!("laptrace-server: could not store {}'s lap: {e}", lap.driver),
    }
}

fn other_as_finished(lap: &others::OtherLap) -> recorder::FinishedLap {
    recorder::FinishedLap {
        lap_number: lap.lap_number,
        lap_ms: lap.lap_ms,
        sector_ms: lap.sector_ms.clone(),
        valid: lap.valid,
        kind: lap.kind.clone(),
        invalid_reason: (!lap.valid).then(|| if lap.kind == recorder::LapKind::OutLap { "out lap".to_string() } else { "invalid (game)".to_string() }),
        samples: lap.samples.clone(),
        tyres: None,
        events: None,
        balance: None,
    }
}

/// Theoretical best for the live car/track, for the engineer's coach mode.
fn live_ideal(conn: &rusqlite::Connection, ctx: &store::Context) -> Option<i32> {
    let laps: Vec<ideal::LapInput> = store::valid_laps(conn, ctx)
        .ok()?
        .into_iter()
        .filter_map(|(id, ms, sectors, blob)| {
            let cols = recorder::decode_columns(&blob);
            Some(ideal::LapInput { id, lap_ms: ms, sector_ms: sectors, reference: reference::RefLap::new(id, ms, &cols[1], &cols[0])? })
        })
        .collect();
    ideal::compute(&laps, ideal::mini_sector_count(ctx.track_length_m), None).ideal_ms
}

/// Owns the write connection: inserts laps as the recorder finishes them and
/// (re)loads the personal-best reference lap for the live delta.
fn spawn_writer(path: PathBuf, reference: Reference) -> mpsc::Sender<WriterMsg> {
    let (tx, rx) = mpsc::channel::<WriterMsg>();
    std::thread::spawn(move || {
        let conn = store::open(&path).expect("open lap database");
        // Every other driver's laps of the current race, until the race ends.
        let mut session_laps: Vec<(store::Context, others::OtherLap)> = Vec::new();
        let load_ref = |ctx: &store::Context| {
            let mut r = store::best_lap(&conn, ctx).ok().flatten().and_then(|(id, lap_ms, blob)| {
                let cols = recorder::decode_columns(&blob);
                reference::RefLap::new(id, lap_ms, &cols[1], &cols[0])
            });
            if let Some(r) = r.as_mut() {
                r.ideal_ms = live_ideal(&conn, ctx);
            }
            match &r {
                Some(r) => eprintln!("laptrace-server: reference for {} is lap #{} ({} ms)", ctx.combo(), r.lap_id, r.lap_ms),
                None => eprintln!("laptrace-server: no valid lap yet for {}", ctx.combo()),
            }
            *reference.lock().unwrap() = r.map(|r| (ctx.combo(), r));
            corners::load_live(&conn, ctx); // the turn numbers the engineer says
            brakepoints::load_live(&conn, ctx); // where the reference brakes, for the coach
            cornercoach::load_live(&conn, ctx); // the training section's reference pass (#160)
            rlcoach::load_live(&conn, ctx); // the RL ghost's tips for coach mode (#208)
            shadowcoach::load_live(&conn, ctx, &path); // the RL shadow's tips for coach mode (#246)
            rallylive::load_live(&conn, ctx); // AC Rally: the stage's best run for the live splits
        };
        for msg in rx {
            match msg {
                WriterMsg::Lap(ctx, lap, lap_setup) => {
                    let o = mlreal::owner_for(ctx, &lap); // the RL driver's laps are stored as ghosts
                    let ctx = o.ctx.clone();
                    match store::insert(&conn, &ctx, &lap, &lap_setup, &o.owner) {
                        Ok(id) => {
                            mlreal::stored(&conn, id, &o);
                            ffbhealth::stored(&conn, id, lap.lap_number, lap.lap_ms); // wheel health (#309)
                            drillmode::stored(&conn, &ctx, id, o.owner.source, lap.valid, lap.kind == recorder::LapKind::Timed); // #307
                            rallycoach::stored(&conn, &ctx, id, o.owner.source, lap.kind == recorder::LapKind::Timed); // #76 tips
                            eprintln!("laptrace-server: stored lap #{id} ({} samples)", lap.samples.len())
                        }
                        Err(e) => eprintln!("laptrace-server: could not store lap: {e}"),
                    }
                    load_ref(&ctx); // a new personal best becomes the reference straight away
                }
                WriterMsg::LoadRef(ctx) => load_ref(&ctx),
                WriterMsg::Other(ctx, lap) => {
                    store_other(&conn, &ctx, &lap);
                    if session_laps.len() < 5_000 {
                        session_laps.push((ctx, lap));
                    }
                }
                WriterMsg::RaceEnd(w) => {
                    let mut kept = 0;
                    for (ctx, lap) in session_laps.iter().filter(|(_, l)| l.index == w.winner_index) {
                        if store::tag_existing(&conn, ctx, lap.lap_number, lap.lap_ms, "winner").unwrap_or(false) {
                            kept += 1;
                            continue;
                        }
                        let source = if lap.remote { "remote" } else { "ai" };
                        if store::insert(&conn, ctx, &other_as_finished(lap), &store::LapSetup::default(), &store::Owner { source, tag: Some("winner".into()) }).is_ok() {
                            kept += 1;
                        }
                    }
                    eprintln!("laptrace-server: race over, kept {kept} laps of the winner {}", w.winner_name);
                    session_laps.clear();
                }
            }
        }
    });
    tx
}

fn port_arg(flag: &str, default: u16) -> u16 {
    let args: Vec<String> = std::env::args().collect();
    args.iter()
        .position(|a| a == flag)
        .and_then(|i| args.get(i + 1))
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

#[tokio::main]
async fn main() {
    // `laptrace-server backup` / `restore` (#203)
    if let Some(code) = backup::cli(&std::env::args().collect::<Vec<_>>(), default_db_path()) {
        std::process::exit(code);
    }
    let http_port = port_arg("--http-port", DEFAULT_HTTP_PORT);
    let udp_port = port_arg("--udp-port", DEFAULT_UDP_PORT);
    let args: Vec<String> = std::env::args().collect();
    let db_path = args
        .iter()
        .position(|a| a == "--db")
        .and_then(|i| args.get(i + 1))
        .map(PathBuf::from)
        .unwrap_or_else(default_db_path);
    firstrun::apply_saved(&db_path); // folders chosen on the first-run page (#256)
    rallymap::on_start(&store::open(&db_path).expect("open lap database"));
    rallytemps::on_start(&store::open(&db_path).expect("open lap database"));
    let web_dir = args
        .iter()
        .position(|a| a == "--web-dir")
        .and_then(|i| args.get(i + 1))
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("LAPTRACE_WEB").map(PathBuf::from))
        .unwrap_or_else(default_web_dir);
    let reference: Reference = Arc::default();
    // AC's install folder: LAPTRACE_AC_ROOT, else the Steam library that has it.
    let ac_root = std::env::var_os("LAPTRACE_AC_ROOT").map(PathBuf::from).unwrap_or_else(|| platform::steam_app_dir("assettocorsa"));
    corners::init(ac_root.clone());
    rlcoach::init(ac_root.clone()); // the AI line's edges for the RL tips (#208)
    let app: Shared = Arc::new(App {
        ac_root,
        live: Mutex::new(Live {
            rec_paused: store::open(&db_path).ok().and_then(|c| store::setting(&c, "recording_paused")).as_deref() == Some("true"),
            ..Live::default()
        }),
        writer: Mutex::new(spawn_writer(db_path.clone(), reference.clone())),
        reference,
        db_path: db_path.clone(),
        engineer: engineer::Hub::new(&db_path),
        // Only the real server (default port) plays to the shakers unless told otherwise:
        // a worker's test server once drove the player's shakers with fake laps.
        shaker: shaker::Shaker::start(
            db_path.clone(),
            std::env::var("LAPTRACE_SHAKER").map_or(http_port == DEFAULT_HTTP_PORT, |v| v != "off"),
        ),
    });
    engineer::spawn(app.clone());
    // WLED lights (#347): only the real server sends unless LAPTRACE_LIGHTS=on.
    lights::spawn(app.clone(), std::env::var("LAPTRACE_LIGHTS").map_or(http_port == DEFAULT_HTTP_PORT, |v| v != "off"));
    spotter::spawn(app.clone());
    codriver::spawn(app.clone()); // AC Rally pace notes, read ahead (#76)
    recce::spawn(app.clone()); // recce distance history (#344)
    strategy::spawn(app.clone());
    notify::spawn(app.clone(), http_port);
    achievements::spawn(app.clone()); // announce new achievements (#165)
    spokendebrief::spawn(app.clone());
    ptt::spawn(app.clone()); // push-to-talk from the wheel (#57)
    // Screen recordings (#247): OBS and the storage limit only on the real server unless LAPTRACE_VIDEO=on.
    video::spawn(app.clone(), std::env::var("LAPTRACE_VIDEO").map_or(http_port == DEFAULT_HTTP_PORT, |v| v != "off"));
    obssetup::init(http_port == DEFAULT_HTTP_PORT); // real OBS config only on the real server (#267)
    healthlog::spawn(&db_path); // PC health samples every 10 s (#202)
    mlproc::init(http_port, http_port == DEFAULT_HTTP_PORT, &db_path); // RL driver pad and processes (#98)
    mlnight::init(app.clone(), http_port == DEFAULT_HTTP_PORT); // RL night training loop (#357)

    // A race also ends when the game simply stops sending (AC closed after the race).
    {
        let app = app.clone();
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(Duration::from_secs(5));
            loop {
                tick.tick().await;
                let mut l = app.live.lock().unwrap();
                races::on_tick(&mut l, &app);
                if l.race_watch.is_some() && l.cars_rx.is_some_and(|t| t.elapsed() > Duration::from_secs(20)) {
                    let w = l.race_watch.take().unwrap();
                    l.others.reset();
                    let _ = app.writer.lock().unwrap().send(WriterMsg::RaceEnd(w));
                }
            }
        });
    }

    // The bridge runs on this machine, so telemetry only needs loopback.
    let sock = UdpSocket::bind(("127.0.0.1", udp_port)).await.expect("bind UDP");
    tokio::spawn(udp_loop(sock, app.clone()));

    let app = Router::new()
        .route("/debug", get(|| async { Html(include_str!("../static/debug.html")) }))
        .route("/api/live", get(live_json))
        .route("/api/raw", get(raw_json))
        .route("/api/laps", get(laps_json))
        .route("/api/laps/{id}/samples", get(lap_samples_json))
        .route("/api/laps/{id}/limits", get(limits::lap_json))
        .route("/api/laps/{id}/ideal", get(ideal_json))
        .route("/api/laps/{id}/setup", get(setup_json))
        .route("/api/laps/{id}/ideal/samples", get(ideal_samples_json))
        .route("/api/laps/{id}/sim", get(simlap::summary_json))
        .route("/api/laps/{id}/sim/samples", get(simlap::samples_json))
        .route("/api/laps/{id}/pose", get(replay3d::pose))
        .route("/api/corners", get(corners::corners_json))
        .route("/api/laps/{id}/export", get(share::export_http))
        .route("/api/laps/{id}/motec.ld", get(motec::lap_ld))
        .route("/api/laps/{id}/evo.ghost", get(evoghost::lap_ghost))
        .route("/api/laps/{id}/motec.ldx", get(motec::lap_ldx))
        .route("/api/laps/{id}/motec", get(motec::lap_log_json))
        .route("/api/laps/{id}/motec/{channel}", get(motec::lap_channel_json))
        .route("/api/sessions/{key}/motec.ld", get(motec::session_ld))
        .route("/api/sessions/{key}/motec.ldx", get(motec::session_ldx))
        .route("/api/motec/logs", get(motec::logs_json))
        .route("/api/laps/import", axum::routing::post(share::import_http).layer(axum::extract::DefaultBodyLimit::max(share::MAX_IMPORT)))
        .route("/api/ghosts", axum::routing::post(ghost::import_http).layer(axum::extract::DefaultBodyLimit::max(ghost::MAX_IMPORT)))
        .route("/api/track-edges", get(edges_json))
        .route("/api/ideal-line", get(ideal_line_json))
        .route("/api/balance", get(handling::balance_json))
        .route("/api/balance/hints", get(handling::hints_json))
        .route("/api/recording", get(recording_json).put(put_recording))
        .route("/api/settings", get(settings_get).put(settings_put))
        .route("/api/cspghost/settings", get(cspghost::settings_get).put(cspghost::settings_put)) // #205
        .route("/api/cspghost/pick", get(cspghost::pick_http))
        .route("/api/cspghost/lap/{id}", get(cspghost::lap_http))
        .route("/api/video", get(video::status_http))
        .route("/api/video/settings", axum::routing::put(video::settings_http))
        .route("/api/video/scan", axum::routing::post(video::scan_http))
        .route("/api/video/import", axum::routing::post(video::import_http))
        .route("/api/video/lap/{id}", get(video::lap_http))
        .route("/api/video/file/{id}", get(video::file_http))
        .route("/api/video/recordings/{id}", axum::routing::put(video::patch_http).delete(video::delete_http))
        .route("/api/video/recordings/{id}/laps", get(video::recording_laps_http))
        .route("/api/moments", get(moments::json)) // #305
        .route("/api/clips", get(clips::list_http).post(clips::create_http))
        .route("/api/clips/settings", axum::routing::put(clips::settings_http))
        .route("/api/clips/reel", get(clipreel::plan_http).post(clipreel::create_http))
        .route("/api/clips/file/{id}", get(clips::file_http))
        .route("/api/clips/{id}", axum::routing::delete(clips::delete_http))
        .route("/api/obs/setup", get(obssetup::status_http).post(obssetup::setup_http))
        .route("/api/obs/setup/live", axum::routing::post(obssetup::live_http))
        .route("/api/obs/test", axum::routing::post(obssetup::test_http))
        .route("/api/sessions", get(sessions::list_json))
        .route("/api/sessions/{key}", get(sessions::detail_json).delete(exclude::delete_http))
        .route("/api/sessions/{key}/limits", get(limits::session_json))
        .route("/api/incidents", get(offtrack::json))
        .route("/api/fundamentals/lap/{id}", get(fundamentals::lap_json))
        .route("/api/fundamentals/session/{key}", get(fundamentals::session_json))
        .route("/api/setups", get(sessions::setups_json))
        .route("/api/progress", get(progress::progress_json))
        .route("/api/tracks", get(trackpage::tracks_json))
        .route("/api/track", get(trackpage::track_json))
        .route("/api/distance", get(distance::distance_json))
        .route("/api/weekly", get(weekly::weekly_json))
        .route("/api/debrief", axum::routing::post(debrief::debrief_http))
        .route("/api/debrief/{key}", get(debrief::saved_http))
        .route("/api/health", get(health::health_http))
        .route("/api/backup", get(backup::get_http).put(backup::put_http))
        .route("/api/backup/run", axum::routing::post(backup::run_http))
        .route("/api/lights", get(lights::get_http))
        .route("/api/lights/config", axum::routing::put(lights::put_config_http))
        .route("/api/lights/test", axum::routing::post(lights::test_http))
        .route("/api/lights/frame", get(lights::frame_http))
        .route("/api/lights/check", axum::routing::post(lights::check_http))
        .route("/api/shaker", get(shaker::get_http))
        .route("/api/shaker/config", axum::routing::put(shaker::put_config_http))
        .route("/api/shaker/profiles", axum::routing::post(shaker::save_profile_http))
        .route("/api/shaker/profiles/{key}", axum::routing::put(shaker::put_profile_http).delete(shaker::delete_profile_http))
        .route("/api/shaker/status", get(shaker::status_http))
        .route("/api/shaker/test", axum::routing::post(shaker::test_http))
        .route("/api/shaker/devices", get(shaker::devices_http))
        .route("/api/shaker/check", axum::routing::post(shaker::check_http))
        .route("/ws/live", get(ws_handler))
        .merge(engineer::routes())
        .merge(banter::routes())
        .merge(spotter::routes())
        .merge(goals::routes())
        .merge(plan::routes())
        .merge(focus::routes())
        .merge(trackbrief::routes()) // #345
        .merge(training::routes()) // #307
        .merge(drillmode::routes()) // #307 live drill mode
        .merge(brakepoints::routes())
        .merge(cornercoach::routes())
        .merge(rlcoach::routes())
        .merge(rlshadow::routes())
        .merge(backgrounds::routes())
        .merge(shadowcoach::routes())
        .merge(carcompare::routes())
        .merge(carpage::routes()) // #284
        .merge(carpics::routes())
        .merge(pressure::routes())
        .merge(setupwrite::routes())
        .merge(setupfx::routes())
        .merge(setupsim::routes())
        .merge(strategy::routes())
        .merge(talk::routes())
        .merge(races::routes())
        .merge(ratings::routes())
        .merge(exclude::routes())
        .merge(junk::routes())
        .merge(consistency::routes())
        .merge(notify::routes())
        .merge(spokendebrief::routes())
        .merge(mastery::routes())
        .merge(references::routes())
        .merge(achievements::routes())
        .merge(launcher::routes())
        .merge(evomodmgr::routes())
        .merge(evomods::routes())
        .merge(evolaunch::routes())
        .merge(aclaunch::routes())
        .merge(livery::routes())
        .merge(accliv::routes())
        .merge(evoliv::routes())
        .merge(ffbhealth::routes())
        .merge(acclaunch::routes())
        .merge(bridgecheck::routes())
        .merge(rallylaunch::routes())
        .merge(launchpics::routes())
        .merge(evosetup::routes())
        .merge(evosetups::routes())
        .merge(stars::routes())
        .merge(sessiontypes::routes())
        .merge(driverprofile::routes())
        .merge(challenge::routes())
        .merge(rallystage::routes())
        .merge(rallycoach::routes())
        .merge(pacenotes::routes())
        .merge(codriver::routes())
        .merge(recce::routes())
        // Real-car driving (pad, takeover, demo, pit start, calibration, bind): 404 unless on (#259).
        .merge(realdriver::gate(realdriver::enabled(), || mldrive::routes().merge(mlruns::calib_routes()).merge(mlsetup::routes()).merge(rldemo::routes()).merge(acrl::routes()).merge(mlnight::routes())))
        .merge(realdriver::routes())
        .merge(mlreal::routes())
        .merge(mlruns::routes())
        .merge(mlexp::routes())
        .merge(mlnight::episode_routes())
        .merge(rigbusy::routes())
        .merge(healthlog::routes())
        .merge(status::routes())
        .merge(firstrun::routes())
        .with_state(app)
        // The website (web/dist, built with `npm run build`); the debug page stays built in.
        .fallback_service(tower_http::services::ServeDir::new(&web_dir).fallback(tower_http::services::ServeFile::new(web_dir.join("index.html"))));

    // Pages are viewable from the home network.
    let addr = SocketAddr::from(([0, 0, 0, 0], http_port));
    let listener = tokio::net::TcpListener::bind(addr).await.expect("bind HTTP");
    eprintln!("laptrace-server: http://{addr}  (telemetry on udp 127.0.0.1:{udp_port}, laps in {}, site {})", db_path.display(), web_dir.display());
    axum::serve(listener, app).await.expect("serve");
}

#[cfg(test)]
mod ws_live_ping_tests {
    use super::*;
    use futures_util::{SinkExt, StreamExt};
    use tokio_tungstenite::tungstenite::Message as TMsg;

    #[tokio::test]
    async fn live_feed_answers_pings() {
        // #373: the feed must answer a client's ping while it keeps sending.
        let app = Router::new().route(
            "/ws",
            get(|ws: WebSocketUpgrade| async move { ws.on_upgrade(|s| push_every(s, Duration::from_millis(20), || "{}".to_string())) }),
        );
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = l.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
        let (mut ws, _) = tokio_tungstenite::connect_async(format!("ws://{addr}/ws")).await.unwrap();
        ws.send(TMsg::Ping(b"rl".to_vec().into())).await.unwrap();
        let pong = tokio::time::timeout(Duration::from_secs(3), async {
            while let Some(m) = ws.next().await {
                if let TMsg::Pong(p) = m.unwrap() {
                    return p;
                }
            }
            panic!("feed closed")
        })
        .await
        .expect("no pong within 3 s");
        assert_eq!(&pong[..], b"rl");
    }
}
