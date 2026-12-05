//! Replays a recorded AC Rally run from a laptrace database as live AC Rally
//! pages, the way acr.exe writes them (crates/server/src/rally.rs), for checking
//! the live maps on a real stage without the game:
//! `REPLAY_DB=copy.db REPLAY_LAP=108 cargo run -p laptrace-server --example replay_rally`
//!
//! The database is opened read-only. Point it at a COPY, never at your real
//! database, and run the test server on that copy so its map outline (the
//! stage's best run) comes from the same data. A run stored before the map fix
//! (#182's frame) is sent in the game's frame all the same.
//!
//! Env: REPLAY_DB (required), REPLAY_LAP (lap id, required), REPLAY_START
//! (fraction of the run to skip, default 0), FAKE_SPEEDUP (default 1),
//! FAKE_PORT (default 8421). Physics carries speed, inputs, gear and rpm; the
//! damage fields stay zero, as acr.exe leaves them.

use laptrace_proto::{encode, Game, Page, DEFAULT_UDP_PORT};
use rusqlite::{Connection, OpenFlags};
use std::net::UdpSocket;
use std::time::{Duration, Instant};

fn put(b: &mut [u8], off: usize, v: [u8; 4]) {
    b[off..off + 4].copy_from_slice(&v);
}
fn put_wstr(b: &mut [u8], off: usize, s: &str) {
    for (i, u) in s.encode_utf16().enumerate() {
        b[off + i * 2..off + i * 2 + 2].copy_from_slice(&u.to_le_bytes());
    }
}
fn env<T: std::str::FromStr>(k: &str, d: T) -> T {
    std::env::var(k).ok().and_then(|v| v.parse().ok()).unwrap_or(d)
}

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

fn main() {
    let db = std::env::var("REPLAY_DB").expect("REPLAY_DB: a copy of the laptrace database");
    let id: i64 = env("REPLAY_LAP", 0);
    let conn = Connection::open_with_flags(&db, OpenFlags::SQLITE_OPEN_READ_ONLY).expect("open the database copy");
    let (track, car, len, blob): (String, String, f32, Vec<u8>) = conn
        .query_row("SELECT track, car, track_length_m, samples FROM laps WHERE id = ?1 AND game = 'rally'", [id], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
        })
        .expect("REPLAY_LAP: a rally lap id in the copy");
    let c = decode_columns(&blob);
    let n = c[0].len();
    // #182's frame (plan view far too small for the stage) → the game's frame.
    let span = |a: &[f32]| a.iter().fold((f32::MAX, f32::MIN), |(lo, hi), v| (lo.min(*v), hi.max(*v)));
    let ((x0, x1), (z0, z1)) = (span(&c[8]), span(&c[10]));
    let old = (x1 - x0).max(z1 - z0) < len / 20.0;
    let xyz = |i: usize| if old { [c[10][i] * 100.0, c[8][i] * 100.0, c[9][i] * 100.0] } else { [c[8][i], c[9][i], c[10][i]] };

    let port: u16 = env("FAKE_PORT", DEFAULT_UDP_PORT);
    let speedup: f32 = env("FAKE_SPEEDUP", 1.0);
    let sock = UdpSocket::bind("127.0.0.1:0").unwrap();
    let mut out = Vec::new();
    let mut seq = 0u32;
    let mut send = |page: Page, body: &[u8], seq: &mut u32| {
        encode(Game::Rally, page, *seq, body, &mut out);
        *seq += 1;
        let _ = sock.send_to(&out, ("127.0.0.1", port));
    };
    let mut stat = vec![0u8; 0x334];
    put_wstr(&mut stat, 68, &car);
    put_wstr(&mut stat, 134, &track);
    put_wstr(&mut stat, 200, "Replay");
    put(&mut stat, 520, len.to_le_bytes());
    send(Page::Static, &stat, &mut seq);
    eprintln!("replay_rally: lap {id}, {track}, {car}, {n} samples, {}", if old { "#182 frame, sent in the game's" } else { "game frame" });

    let start = ((env("REPLAY_START", 0.0f32).clamp(0.0, 1.0) * n as f32) as usize).min(n.saturating_sub(1));
    let t0 = Instant::now();
    let base = c[0][start];
    let mut last_static = Instant::now();
    for i in start..n {
        let due = Duration::from_secs_f32(((c[0][i] - base) / 1000.0 / speedup).max(0.0));
        if let Some(wait) = due.checked_sub(t0.elapsed()) {
            std::thread::sleep(wait);
        }
        let mut ph = vec![0u8; 0x320];
        put(&mut ph, 0, (i as i32).to_le_bytes());
        put(&mut ph, 4, c[3][i].to_le_bytes());
        put(&mut ph, 8, c[4][i].to_le_bytes());
        put(&mut ph, 12, 40f32.to_le_bytes());
        put(&mut ph, 16, (c[6][i] as i32 + 1).to_le_bytes()); // AC encoding: 0 = R, 1 = N
        put(&mut ph, 20, (c[7][i] as i32).to_le_bytes());
        put(&mut ph, 24, c[5][i].to_le_bytes());
        put(&mut ph, 28, c[2][i].to_le_bytes());
        put(&mut ph, 588, 7800i32.to_le_bytes());
        send(Page::Physics, &ph, &mut seq);

        let mut g = vec![0u8; 0x610];
        put(&mut g, 0, (i as i32).to_le_bytes());
        let ms = c[0][i] as i32;
        put_wstr(&mut g, 12, &format!("{:02}:{:02}.{:03}", ms / 60_000, ms / 1000 % 60, ms % 1000));
        put(&mut g, 156, (c[1][i] * len).to_le_bytes());
        for (k, v) in xyz(i).iter().enumerate() {
            put(&mut g, 256 + k * 4, v.to_le_bytes());
        }
        send(Page::Graphics, &g, &mut seq);
        if last_static.elapsed() >= Duration::from_secs(1) {
            last_static = Instant::now();
            send(Page::Static, &stat, &mut seq);
        }
    }
}
