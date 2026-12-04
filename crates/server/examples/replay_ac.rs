//! Replays recorded laps from a laptrace database as a live AC race, for
//! screenshots on a real track (the pit wall on the README and the website):
//! `REPLAY_DB=copy.db REPLAY_LAPS=66,67,68 cargo run -p laptrace-server --example replay_ac`
//!
//! The player drives the given laps one after another, at their real speed and
//! with their real inputs, positions, tyre pressures, tyre and brake temperatures
//! (from each lap's `tyres` summary). An AI field with made-up names runs the same
//! line spread around the lap, so gaps follow from where the cars are; their lap
//! times vary lap to lap around the player's pace. The database is opened
//! read-only. Point it at a COPY, never at your real database, and run the test
//! server on that copy so the pit wall's track map comes from the same laps.
//!
//! Env:
//! - REPLAY_DB: the database copy (required).
//! - REPLAY_LAPS: lap ids to drive in order, comma-separated (required). One
//!   track and car; their `game` must be `ac` in the copy for the map to show.
//! - REPLAY_TRACK, REPLAY_LAYOUT, REPLAY_CAR: override the names sent (default:
//!   the first lap's).
//! - REPLAY_LAP (the lap it starts on, default 6, so lap 7 is the first one the
//!   server sees whole), REPLAY_RACE_LAPS (default 15),
//!   REPLAY_CARS (field size, default 12), REPLAY_POSITION (player's place, default 3).
//! - REPLAY_START: fraction of the first lap already driven (default 0; a part
//!   lap skews the pit wall's measured fuel use).
//! - FAKE_PORT: the server's UDP port (default 8421).

use laptrace_proto::{encode_as, Game, Page, BRIDGE_VERSION, DEFAULT_UDP_PORT};
use rusqlite::{Connection, OpenFlags};
use std::net::UdpSocket;
use std::time::{Duration, Instant};

/// Made-up names, not real drivers; short enough for the track relative panel.
const NAMES: [&str; 15] = [
    "M. Okafor", "L. Brandt", "T. Vance", "J. Lind", "R. Hale", "S. Moreau", "D. Kowal", "A. Osei", "N. Haddad",
    "E. Novak", "P. Berg", "C. Ibarra", "F. Marino", "H. Tanaka", "O. White",
];

fn put(b: &mut [u8], off: usize, v: [u8; 4]) {
    b[off..off + 4].copy_from_slice(&v);
}
fn put_wstr(b: &mut [u8], off: usize, s: &str) {
    for (i, u) in s.encode_utf16().take(32).enumerate() {
        b[off + i * 2..off + i * 2 + 2].copy_from_slice(&u.to_le_bytes());
    }
}
fn env<T: std::str::FromStr>(k: &str, d: T) -> T {
    std::env::var(k).ok().and_then(|v| v.parse().ok()).unwrap_or(d)
}
fn lap_str(ms: f32) -> String {
    let ms = ms.max(0.0) as u32;
    format!("{}:{:02}.{:03}", ms / 60_000, ms / 1000 % 60, ms % 1000)
}
/// Deterministic noise in [0, 1) for car `i`, lap `m`.
fn noise(i: usize, m: i64, salt: u64) -> f32 {
    let mut h = (i as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ (m as u64).wrapping_mul(0xC2B2_AE3D_27D4_EB4F) ^ salt;
    h ^= h >> 31;
    h = h.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    h ^= h >> 29;
    (h % 10_000) as f32 / 10_000.0
}

/// One recorded lap, column-major (recorder::FIELDS order), plus derived values.
struct Lap {
    ms: f32,
    t: Vec<f32>,
    cols: Vec<Vec<f32>>,
    lat_g: Vec<f32>,
    long_g: Vec<f32>,
    yaw: Vec<f32>,
    /// Lap time at the end of sectors 1, 2 and 3 (thirds of the lap).
    sector_end: [f32; 3],
    psi: [[f32; 4]; 2],
    core: [[f32; 4]; 2],
    brake_max: [f32; 4],
}

const POS: usize = 1;
const SPEED: usize = 2;
const GAS: usize = 3;
const BRAKE: usize = 4;
const STEER: usize = 5;
const GEAR: usize = 6;
const RPM: usize = 7;
const X: usize = 8;
const Y: usize = 9;
const Z: usize = 10;
const OUT: usize = 11;

/// Same format as recorder::decode_columns: "LZ1\0" + deflate of 12 f32 per sample.
fn decode_columns(blob: &[u8]) -> Vec<Vec<f32>> {
    use std::io::Read;
    let mut raw = Vec::new();
    let data = if let Some(z) = blob.strip_prefix(b"LZ1\0") {
        flate2::read::DeflateDecoder::new(z).read_to_end(&mut raw).expect("inflate samples");
        &raw[..]
    } else {
        blob
    };
    let mut cols = vec![Vec::new(); 12];
    for rec in data.chunks_exact(48) {
        for (i, c) in rec.chunks_exact(4).enumerate() {
            cols[i].push(f32::from_le_bytes([c[0], c[1], c[2], c[3]]));
        }
    }
    cols
}

fn arr4(v: &serde_json::Value, path: &[&str], d: f32) -> [f32; 4] {
    let mut v = v;
    for p in path {
        v = &v[*p];
    }
    let mut out = [d; 4];
    for (k, o) in out.iter_mut().enumerate() {
        if let Some(x) = v.get(k).and_then(|x| x.as_f64()) {
            *o = x as f32;
        }
    }
    out
}

impl Lap {
    fn new(ms: f32, cols: Vec<Vec<f32>>, tyres: &serde_json::Value) -> Lap {
        let t = cols[0].clone();
        let n = t.len();
        let (mut lat_g, mut long_g, mut yaw) = (vec![0.0; n], vec![0.0; n], vec![0.0; n]);
        let w = 6;
        let head = |i: usize, j: usize| (cols[Z][j] - cols[Z][i]).atan2(cols[X][j] - cols[X][i]);
        for i in w..n.saturating_sub(w) {
            let dt = (t[i + w] - t[i - w]) / 1000.0;
            if dt <= 0.0 {
                continue;
            }
            let mut dh = head(i, i + w) - head(i - w, i);
            while dh > std::f32::consts::PI {
                dh -= std::f32::consts::TAU;
            }
            while dh < -std::f32::consts::PI {
                dh += std::f32::consts::TAU;
            }
            let v = cols[SPEED][i] / 3.6;
            yaw[i] = dh / (dt / 2.0);
            lat_g[i] = (v * yaw[i] / 9.81).clamp(-3.0, 3.0);
            long_g[i] = ((cols[SPEED][i + w] - cols[SPEED][i - w]) / 3.6 / dt / 9.81).clamp(-3.0, 3.0);
        }
        // Sector ends: the first sample past 1/3 and 2/3 of the lap (skipping the
        // samples just after the line, where pos can still read 0.99).
        let past = |p: f32| (0..n).find(|&i| t[i] > 2000.0 && cols[POS][i] >= p && cols[POS][i] < p + 0.2).map_or(ms * p, |i| t[i]);
        let sector_end = [past(1.0 / 3.0), past(2.0 / 3.0), ms];
        Lap {
            ms,
            t,
            cols,
            lat_g,
            long_g,
            yaw,
            sector_end,
            psi: [arr4(tyres, &["psi", "start"], 26.0), arr4(tyres, &["psi", "end"], 26.5)],
            core: [arr4(tyres, &["core_c", "start"], 70.0), arr4(tyres, &["core_c", "end"], 75.0)],
            brake_max: arr4(tyres, &["brake_max_c"], 400.0),
        }
    }
    /// Sample index and blend weight at lap time `ms`.
    fn at(&self, ms: f32) -> (usize, f32) {
        let i = self.t.partition_point(|&v| v <= ms).clamp(1, self.t.len() - 1);
        let (a, b) = (self.t[i - 1], self.t[i]);
        (i - 1, if b > a { ((ms - a) / (b - a)).clamp(0.0, 1.0) } else { 0.0 })
    }
    fn get(&self, col: usize, at: (usize, f32)) -> f32 {
        let c = &self.cols[col];
        let (i, w) = at;
        c[i] + (c[(i + 1).min(c.len() - 1)] - c[i]) * w
    }
    fn sector(&self, ms: f32) -> usize {
        self.sector_end.iter().position(|&e| ms < e).unwrap_or(2)
    }
}

/// The player's laps driven back to back, forever (and backwards before the start).
struct Stream<'a> {
    laps: &'a [Lap],
    cum: Vec<f32>,
    cycle: f32,
}

impl Stream<'_> {
    /// At stream time `s` (ms): laps completed since the start (negative before), lap index, time into it.
    fn at(&self, s: f32) -> (i64, usize, f32) {
        let k = (s / self.cycle).floor();
        let r = s - k * self.cycle;
        let j = (self.cum.partition_point(|&c| c <= r) - 1).min(self.laps.len() - 1);
        (k as i64 * self.laps.len() as i64 + j as i64, j, r - self.cum[j])
    }
    fn lap(&self, done: i64) -> &Lap {
        &self.laps[done.rem_euclid(self.laps.len() as i64) as usize]
    }
}

struct Ai {
    name: &'static str,
    /// Seconds ahead of the player on the road at the start, and drift in s/s.
    ahead_s: f32,
    drift: f32,
    /// Pace against the player's mean lap, s/lap (negative = faster).
    pace_s: f32,
}

fn main() {
    let db = std::env::var("REPLAY_DB").expect("REPLAY_DB: a copy of a laptrace database");
    let ids: Vec<i64> = std::env::var("REPLAY_LAPS").expect("REPLAY_LAPS: lap ids").split(',').filter_map(|s| s.trim().parse().ok()).collect();
    assert!(!ids.is_empty(), "REPLAY_LAPS: no lap ids");
    let conn = Connection::open_with_flags(&db, OpenFlags::SQLITE_OPEN_READ_ONLY).expect("open REPLAY_DB");
    let mut laps = Vec::new();
    let mut names = (String::new(), String::new(), String::new(), 0f32);
    for id in &ids {
        let (ms, blob, tyres, track, layout, car, len): (i64, Vec<u8>, Option<String>, String, String, String, f64) = conn
            .query_row("SELECT lap_ms, samples, tyres, track, layout, car, track_length_m FROM laps WHERE id = ?1", [id], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?))
            })
            .unwrap_or_else(|e| panic!("lap {id}: {e}"));
        let cols = decode_columns(&blob);
        assert!(cols[0].len() > 100, "lap {id}: too few samples");
        let tyres: serde_json::Value = tyres.and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
        if laps.is_empty() {
            names = (track, layout, car, len as f32);
        }
        laps.push(Lap::new(ms as f32, cols, &tyres));
    }
    let track = std::env::var("REPLAY_TRACK").unwrap_or(names.0);
    let layout = std::env::var("REPLAY_LAYOUT").unwrap_or(names.1);
    let car = std::env::var("REPLAY_CAR").unwrap_or(names.2);
    let track_len = if names.3 > 0.0 { names.3 } else { 3000.0 };
    let lap0: i64 = env::<i64>("REPLAY_LAP", 6) - 1;
    let race_laps: i32 = env("REPLAY_RACE_LAPS", 15);
    let field: usize = env::<usize>("REPLAY_CARS", 12).clamp(2, NAMES.len() + 1);
    let my_pos: usize = env::<usize>("REPLAY_POSITION", 3).clamp(1, field);
    let port: u16 = env("FAKE_PORT", DEFAULT_UDP_PORT);
    let mut cum = vec![0.0];
    for l in &laps {
        cum.push(cum.last().unwrap() + l.ms);
    }
    let cycle = cum.pop().unwrap(); // `cum` keeps each lap's start
    let stream = Stream { laps: &laps, cum, cycle };
    let mean_ms = cycle / laps.len() as f32;
    let best_ms = laps.iter().map(|l| l.ms).fold(f32::MAX, f32::min);
    let fastest = laps.iter().find(|l| l.ms == best_ms).unwrap();
    let frac = [fastest.sector_end[0] / best_ms, (fastest.sector_end[1] - fastest.sector_end[0]) / best_ms];
    println!("replay_ac: {track} {layout} / {car}: {} laps, {} to {}", laps.len(), lap_str(best_ms), lap_str(laps.iter().map(|l| l.ms).fold(0.0, f32::max)));

    // The field: cars ahead of the player gap out over a few seconds each, cars
    // behind spread back to about a third of a lap. Faster cars pull away slowly.
    let mut ai = Vec::new();
    let (mut up, mut down) = (0.0f32, 0.0f32);
    for k in 0..field - 1 {
        let ahead = k + 1 < my_pos;
        let ahead_s = if ahead {
            up += 0.9 + 2.6 * noise(k, 0, 7);
            up
        } else {
            down -= 0.7 + 3.4 * noise(k, 0, 7);
            down
        };
        // Cars further up the order are a little quicker.
        let pace_s = -ahead_s * 0.03 + 0.4 * (noise(k, 0, 11) - 0.5);
        ai.push(Ai { name: NAMES[k], ahead_s, drift: -pace_s / (mean_ms / 1000.0) * 0.3, pace_s });
    }
    ai.sort_by(|a, b| b.ahead_s.total_cmp(&a.ahead_s));
    let ai_lap = |a: &Ai, i: usize, m: i64| -> f32 { mean_ms + a.pace_s * 1000.0 + 1600.0 * noise(i, m, 3) - 700.0 };
    let ai_splits = |lt: f32, i: usize, m: i64| -> [i32; 3] {
        let s1 = lt * frac[0] + 120.0 * (noise(i, m, 5) - 0.5);
        let s2 = lt * frac[1] + 120.0 * (noise(i, m, 6) - 0.5);
        [s1 as i32, s2 as i32, (lt - s1 - s2) as i32]
    };

    let sock = UdpSocket::bind("127.0.0.1:0").unwrap();
    sock.connect(("127.0.0.1", port)).unwrap();
    let mut st = vec![0u8; 1024];
    put_wstr(&mut st, 0, "1.7");
    put_wstr(&mut st, 30, "1.16");
    put_wstr(&mut st, 68, &car);
    put_wstr(&mut st, 134, &track);
    put_wstr(&mut st, 200, "You");
    put(&mut st, 400, 3i32.to_le_bytes());
    put(&mut st, 412, 7500i32.to_le_bytes());
    put(&mut st, 416, 45f32.to_le_bytes());
    put(&mut st, 520, track_len.to_le_bytes());
    put_wstr(&mut st, 524, &layout);

    let start = Instant::now();
    let start_off = env("REPLAY_START", 0.0f32).clamp(0.0, 0.99) * laps[0].ms;
    let (mut seq, mut pkt) = (0u32, Vec::new());
    let mut last_static = Instant::now() - Duration::from_secs(2);
    let mut last_cars = Instant::now();
    let mut last_tick = Instant::now();
    let fuel_per_lap = 2.55f32;
    let mut brake_c = [0f32; 4];
    for (w, b) in brake_c.iter_mut().enumerate() {
        *b = 120.0 + (laps[0].brake_max[w] - 120.0) * 0.45;
    }
    for id in 0i32.. {
        let dt = last_tick.elapsed().as_secs_f32();
        last_tick = Instant::now();
        let el = start.elapsed().as_secs_f32();
        let s = el * 1000.0 + start_off;
        let (done, j, tin) = stream.at(s);
        let lap = &laps[j];
        let at = lap.at(tin);
        let completed = (lap0 + done) as i32;
        let pos = lap.get(POS, at).clamp(0.0, 0.9999);
        let speed = lap.get(SPEED, at);
        let brake = lap.get(BRAKE, at);
        let prog_in = (tin / lap.ms).clamp(0.0, 1.0);
        let last_ms = stream.lap(done - 1).ms;
        let fuel = 40.0 - fuel_per_lap * (completed as f32 + prog_in);
        let i = at.0;

        let mut ph = vec![0u8; 1024];
        put(&mut ph, 0, id.to_le_bytes());
        put(&mut ph, 4, lap.get(GAS, at).to_le_bytes());
        put(&mut ph, 8, brake.to_le_bytes());
        put(&mut ph, 12, fuel.to_le_bytes());
        put(&mut ph, 16, (lap.cols[GEAR][i] as i32 + 1).to_le_bytes());
        put(&mut ph, 20, (lap.get(RPM, at) as i32).to_le_bytes());
        put(&mut ph, 24, lap.get(STEER, at).to_le_bytes());
        put(&mut ph, 28, speed.to_le_bytes());
        put(&mut ph, 44, lap.lat_g[i].to_le_bytes());
        put(&mut ph, 52, lap.long_g[i].to_le_bytes());
        put(&mut ph, 300, lap.yaw[i].to_le_bytes());
        put(&mut ph, 244, (lap.cols[OUT][i] as i32).to_le_bytes());
        put(&mut ph, 364, 1f32.to_le_bytes());
        for w in 0..4 {
            let psi = lap.psi[0][w] + (lap.psi[1][w] - lap.psi[0][w]) * prog_in;
            let core = lap.core[0][w] + (lap.core[1][w] - lap.core[0][w]) * prog_in;
            // Brakes heat while braking, towards the lap's recorded maximum, and cool between.
            let max = lap.brake_max[w].max(150.0);
            brake_c[w] += brake * (max - 120.0) * 1.1 * dt - (brake_c[w] - 120.0) * 0.09 * dt;
            brake_c[w] = brake_c[w].clamp(100.0, max);
            put(&mut ph, 88 + w * 4, psi.to_le_bytes());
            put(&mut ph, 104 + w * 4, (speed / 3.6 / 0.3).to_le_bytes());
            put(&mut ph, 120 + w * 4, (99.6 - 0.11 * (completed as f32 + prog_in)).to_le_bytes());
            put(&mut ph, 152 + w * 4, core.to_le_bytes());
            put(&mut ph, 348 + w * 4, brake_c[w].to_le_bytes());
            let side = if w % 2 == 0 { 1.0 } else { -1.0 };
            put(&mut ph, 368 + w * 4, (core + 2.5 * side).to_le_bytes());
            put(&mut ph, 384 + w * 4, core.to_le_bytes());
            put(&mut ph, 400 + w * 4, (core - 2.5 * side).to_le_bytes());
        }
        seq += 1;
        encode_as(BRIDGE_VERSION, Game::Ac, Page::Physics, seq, &ph, &mut pkt);
        let _ = sock.send(&pkt);

        // Every car's place in the race, from progress along the same line.
        let my_prog = completed as f32 + pos;
        let ai_state: Vec<(i64, usize, f32, f32)> = ai
            .iter()
            .map(|a| {
                let (d, jj, t) = stream.at(s + (a.ahead_s + a.drift * el) * 1000.0);
                let p = laps[jj].get(POS, laps[jj].at(t)).clamp(0.0, 0.9999);
                (lap0 + d, jj, t, (lap0 + d) as f32 + p)
            })
            .collect();
        let my_place = 1 + ai_state.iter().filter(|x| x.3 > my_prog).count() as i32;

        if id % 5 == 0 {
            let mut g = vec![0u8; 1024];
            put(&mut g, 0, id.to_le_bytes());
            put(&mut g, 4, 2i32.to_le_bytes());
            put(&mut g, 8, 2i32.to_le_bytes());
            put_wstr(&mut g, 12, &lap_str(tin));
            put_wstr(&mut g, 42, &lap_str(last_ms));
            put_wstr(&mut g, 72, &lap_str(best_ms));
            put(&mut g, 132, completed.to_le_bytes());
            put(&mut g, 136, my_place.to_le_bytes());
            put(&mut g, 140, (tin as i32).to_le_bytes());
            put(&mut g, 144, (last_ms as i32).to_le_bytes());
            put(&mut g, 148, (best_ms as i32).to_le_bytes());
            put(&mut g, 152, ((race_laps - completed).max(0) as f32 * mean_ms - tin).to_le_bytes());
            put(&mut g, 156, (my_prog * track_len).to_le_bytes());
            let sec = lap.sector(tin);
            put(&mut g, 164, (sec as i32).to_le_bytes());
            let last_sector = if sec == 0 { let p = stream.lap(done - 1); p.ms - p.sector_end[1] } else { lap.sector_end[sec - 1] - if sec == 2 { lap.sector_end[0] } else { 0.0 } };
            put(&mut g, 168, (last_sector as i32).to_le_bytes());
            put(&mut g, 172, race_laps.to_le_bytes());
            put_wstr(&mut g, 176, "Semislicks");
            put(&mut g, 248, pos.to_le_bytes());
            put(&mut g, 252, lap.get(X, at).to_le_bytes());
            put(&mut g, 256, lap.get(Y, at).to_le_bytes());
            put(&mut g, 260, lap.get(Z, at).to_le_bytes());
            seq += 1;
            encode_as(BRIDGE_VERSION, Game::Ac, Page::Graphics, seq, &g, &mut pkt);
            let _ = sock.send(&pkt);
        }
        let static_due = last_static.elapsed() >= Duration::from_secs(1);
        if static_due {
            last_static = Instant::now();
            seq += 1;
            encode_as(BRIDGE_VERSION, Game::Ac, Page::Static, seq, &st, &mut pkt);
            let _ = sock.send(&pkt);
            // The CSP app's setup page (crates/server/src/setup.rs): an MX-5 Cup-like car.
            let text = b"[PRESSURE_LF]\nVALUE=18\n[PRESSURE_RF]\nVALUE=20\n[PRESSURE_LR]\nVALUE=18\n[PRESSURE_RR]\nVALUE=20\n[FUEL]\nVALUE=40\n[ABS]\nVALUE=1\n[ARB_FRONT]\nVALUE=2\n[ARB_REAR]\nVALUE=1\n";
            let mut sp = vec![0u8; 1024];
            put(&mut sp, 4, (text.len() as i32).to_le_bytes());
            put(&mut sp, 8, 1i32.to_le_bytes());
            put(&mut sp, 16, 0.58f32.to_le_bytes()); // brake bias
            put(&mut sp, 20, 0i32.to_le_bytes()); // TC
            put(&mut sp, 24, 1i32.to_le_bytes()); // ABS
            put(&mut sp, 44, fuel_per_lap.to_le_bytes());
            put(&mut sp, 48, 1i32.to_le_bytes()); // TC modes
            put(&mut sp, 52, 1i32.to_le_bytes()); // ABS modes
            put(&mut sp, 60, fuel.to_le_bytes());
            put(&mut sp, 84, 88f32.to_le_bytes()); // water
            put(&mut sp, 88, 97f32.to_le_bytes()); // oil
            sp[112..112 + text.len()].copy_from_slice(text);
            seq += 1;
            encode_as(BRIDGE_VERSION, Game::Ac, Page::Setup, seq, &sp, &mut pkt);
            let _ = sock.send(&pkt);
        }
        if last_cars.elapsed() >= Duration::from_millis(33) {
            last_cars = Instant::now();
            // The laptrace CSP app's cars page (crates/server/src/cars.rs, layout 3).
            let mut c = vec![0u8; 32 + 64 * 172];
            put(&mut c, 0, id.to_le_bytes());
            put(&mut c, 4, 3i32.to_le_bytes());
            put(&mut c, 8, (ai.len() as i32 + 1).to_le_bytes());
            put(&mut c, 20, track_len.to_le_bytes());
            put(&mut c, 24, 3i32.to_le_bytes()); // race
            put(&mut c, 28, ((race_laps - completed).max(0) as f32 * mean_ms - tin).to_le_bytes());
            let mut places: Vec<f32> = ai_state.iter().map(|x| x.3).collect();
            places.push(my_prog);
            places.sort_by(|a, b| b.total_cmp(a));
            let place_of = |p: f32| 1 + places.iter().filter(|&&q| q > p).count() as i32;
            // Car 0 is the player.
            let my_splits = |l: &Lap| [l.sector_end[0] as i32, (l.sector_end[1] - l.sector_end[0]) as i32, (l.ms - l.sector_end[1]) as i32];
            let best_splits = (0..3).map(|k| laps.iter().map(|l| my_splits(l)[k]).min().unwrap()).collect::<Vec<_>>();
            let mut cur = [0i32; 3];
            let sec = lap.sector(tin);
            for (k, v) in my_splits(lap).iter().enumerate().take(sec) {
                cur[k] = *v;
            }
            let me = CarRow {
                name: "You",
                xyz: [lap.get(X, at), lap.get(Y, at), lap.get(Z, at)],
                spline: pos,
                speed,
                lap_ms: tin,
                last_ms,
                best_ms,
                laps: completed,
                place: place_of(my_prog),
                last_splits: my_splits(stream.lap(done - 1)),
                best_splits: [best_splits[0], best_splits[1], best_splits[2]],
                cur,
                sector: sec as i32,
                driven: my_prog * track_len,
                inputs: [lap.get(GAS, at), brake, lap.get(STEER, at)],
                gear: lap.cols[GEAR][i] as i32,
                rpm: lap.get(RPM, at),
                ai: false,
            };
            me.write(&mut c, 0, &car);
            for (k, (a, (d, jj, t, prog))) in ai.iter().zip(&ai_state).enumerate() {
                let l = &laps[*jj];
                let at = l.at(*t);
                let laps_done = *d as i32;
                let (mut best, mut best_sp) = (f32::MAX, [i32::MAX; 3]);
                for m in 1..laps_done.max(1) as i64 {
                    let lt = ai_lap(a, k, m);
                    best = best.min(lt);
                    let sp = ai_splits(lt, k, m);
                    for q in 0..3 {
                        best_sp[q] = best_sp[q].min(sp[q]);
                    }
                }
                let last = if laps_done > 1 { ai_lap(a, k, laps_done as i64 - 1) } else { 0.0 };
                let sec = l.sector(*t);
                let now_sp = ai_splits(ai_lap(a, k, laps_done as i64), k, laps_done as i64);
                let mut cur = [0i32; 3];
                cur[..sec].copy_from_slice(&now_sp[..sec]);
                let row = CarRow {
                    name: a.name,
                    xyz: [l.get(X, at), l.get(Y, at), l.get(Z, at)],
                    spline: (prog - laps_done as f32).clamp(0.0, 0.9999),
                    speed: l.get(SPEED, at),
                    lap_ms: *t,
                    last_ms: last,
                    best_ms: if best < f32::MAX { best } else { 0.0 },
                    laps: laps_done,
                    place: place_of(*prog),
                    last_splits: if laps_done > 1 { ai_splits(last, k, laps_done as i64 - 1) } else { [0; 3] },
                    best_splits: if best < f32::MAX { best_sp } else { [0; 3] },
                    cur,
                    sector: sec as i32,
                    driven: prog * track_len,
                    inputs: [l.get(GAS, at), l.get(BRAKE, at), l.get(STEER, at)],
                    gear: l.cols[GEAR][at.0] as i32,
                    rpm: l.get(RPM, at),
                    ai: true,
                };
                row.write(&mut c, k + 1, &car);
            }
            seq += 1;
            encode_as(BRIDGE_VERSION, Game::Ac, Page::Cars, seq, &c, &mut pkt);
            let _ = sock.send(&pkt);
        }
        std::thread::sleep(Duration::from_millis(3));
    }
}

/// One car of the cars page (layout 3, 172 bytes).
struct CarRow {
    name: &'static str,
    xyz: [f32; 3],
    spline: f32,
    speed: f32,
    lap_ms: f32,
    last_ms: f32,
    best_ms: f32,
    laps: i32,
    place: i32,
    last_splits: [i32; 3],
    best_splits: [i32; 3],
    cur: [i32; 3],
    sector: i32,
    driven: f32,
    inputs: [f32; 3],
    gear: i32,
    rpm: f32,
    ai: bool,
}

impl CarRow {
    fn write(&self, c: &mut [u8], slot: usize, car: &str) {
        let o = 32 + slot * 172;
        put(c, o, self.xyz[0].to_le_bytes());
        put(c, o + 4, self.xyz[1].to_le_bytes());
        put(c, o + 8, self.xyz[2].to_le_bytes());
        put(c, o + 12, self.spline.to_le_bytes());
        put(c, o + 16, self.speed.to_le_bytes());
        put(c, o + 20, (self.lap_ms as i32).to_le_bytes());
        put(c, o + 24, (self.last_ms as i32).to_le_bytes());
        put(c, o + 28, (self.best_ms as i32).to_le_bytes());
        put(c, o + 32, self.laps.max(0).to_le_bytes());
        put(c, o + 36, self.place.to_le_bytes());
        put(c, o + 40, (32i32 | 64 | if self.ai { 4 } else { 0 }).to_le_bytes());
        let n = self.name.len().min(27);
        c[o + 48..o + 48 + n].copy_from_slice(&self.name.as_bytes()[..n]);
        for k in 0..3 {
            put(c, o + 76 + k * 4, self.last_splits[k].to_le_bytes());
            put(c, o + 88 + k * 4, self.best_splits[k].to_le_bytes());
            put(c, o + 100 + k * 4, self.cur[k].to_le_bytes());
        }
        put(c, o + 112, self.sector.to_le_bytes());
        put(c, o + 116, self.driven.to_le_bytes());
        put(c, o + 120, self.inputs[0].to_le_bytes());
        put(c, o + 124, self.inputs[1].to_le_bytes());
        put(c, o + 128, self.inputs[2].to_le_bytes());
        put(c, o + 132, self.gear.to_le_bytes());
        put(c, o + 136, self.rpm.to_le_bytes());
        let id = car.as_bytes();
        let n = id.len().min(31);
        c[o + 140..o + 140 + n].copy_from_slice(&id[..n]);
    }
}
