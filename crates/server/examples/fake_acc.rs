//! Sends synthetic ACC (or AC EVO) pages to the server, for testing without the game:
//! `cargo run -p laptrace-server --example fake_acc`
//! Env: FAKE_GAME (acc or evo, default acc), FAKE_LAP_S (lap length, default 90),
//! FAKE_PORT (UDP port, default 8421). Offsets mirror crates/server/src/acc.rs.

use laptrace_proto::{encode, Game, Page, DEFAULT_UDP_PORT};
use std::f32::consts::TAU;
use std::net::UdpSocket;
use std::time::{Duration, Instant};

fn put(b: &mut [u8], off: usize, v: [u8; 4]) {
    b[off..off + 4].copy_from_slice(&v);
}
fn put_u64(b: &mut [u8], off: usize, v: u64) {
    b[off..off + 8].copy_from_slice(&v.to_le_bytes());
}
fn put_wstr(b: &mut [u8], off: usize, s: &str) {
    for (i, u) in s.encode_utf16().enumerate() {
        b[off + i * 2..off + i * 2 + 2].copy_from_slice(&u.to_le_bytes());
    }
}
fn put_cstr(b: &mut [u8], off: usize, s: &str) {
    b[off..off + s.len()].copy_from_slice(s.as_bytes());
}

const CARS: usize = 8;

/// Where car `i` is at time `t`: (laps done, phase 0..1). Car 0 is the player.
fn progress(i: usize, t: f32, lap_s: f32) -> (i32, f32) {
    let prog = if i == 0 { t / lap_s } else { t / (lap_s * (1.0 + i as f32 * 0.015)) + 0.9 - i as f32 * 0.11 };
    (prog.floor() as i32, prog.fract())
}

fn main() {
    let evo = std::env::var("FAKE_GAME").is_ok_and(|g| g.eq_ignore_ascii_case("evo"));
    let game = if evo { Game::Evo } else { Game::Acc };
    let sock = UdpSocket::bind("127.0.0.1:0").unwrap();
    let port: u16 = std::env::var("FAKE_PORT").ok().and_then(|v| v.parse().ok()).unwrap_or(DEFAULT_UDP_PORT);
    sock.connect(("127.0.0.1", port)).unwrap();
    let lap_s: f32 = std::env::var("FAKE_LAP_S").ok().and_then(|v| v.parse().ok()).unwrap_or(90.0);
    let start = Instant::now();
    let (mut seq, mut pkt) = (0u32, Vec::new());

    let st = if evo {
        let mut s = vec![0u8; 2048];
        put_cstr(&mut s, 0, "1.1");
        put_cstr(&mut s, 15, "0.5-fake");
        put(&mut s, 32, 1i32.to_le_bytes()); // race
        put_cstr(&mut s, 136, "fake_track");
        put(&mut s, 204, 2500f32.to_le_bytes());
        s
    } else {
        let mut s = vec![0u8; 2048];
        put_wstr(&mut s, 0, "1.9");
        put_wstr(&mut s, 30, "1.10");
        put_wstr(&mut s, 68, "fake_gt3");
        put_wstr(&mut s, 134, "fake_track");
        put_wstr(&mut s, 200, "Tester");
        put(&mut s, 400, 3i32.to_le_bytes());
        put(&mut s, 412, 8000i32.to_le_bytes());
        put(&mut s, 416, 120f32.to_le_bytes());
        put(&mut s, 520, 2500f32.to_le_bytes());
        s
    };
    let mut last_static = Instant::now() - Duration::from_secs(2);
    eprintln!("fake_acc: sending {} pages to 127.0.0.1:{port}, {lap_s} s laps", game.name());

    for id in 0i32.. {
        let t = start.elapsed().as_secs_f32();
        let (laps, phase) = progress(0, t, lap_s);
        let speed = 120.0 + 80.0 * (phase * TAU * 3.0).sin();
        // Physics: the AC-compatible struct, the same for ACC and EVO.
        let mut ph = vec![0u8; 4096];
        put(&mut ph, 0, id.to_le_bytes());
        put(&mut ph, 4, (speed / 200.0).clamp(0.0, 1.0).to_le_bytes());
        put(&mut ph, 8, if speed < 70.0 { 0.8f32 } else { 0.0 }.to_le_bytes());
        put(&mut ph, 12, (100.0 - t * 0.02).to_le_bytes());
        put(&mut ph, 16, (2 + (speed / 45.0) as i32).to_le_bytes());
        put(&mut ph, 20, (3000 + (speed * 25.0) as i32).to_le_bytes());
        put(&mut ph, 28, speed.to_le_bytes());
        for w in 0..4 {
            put(&mut ph, 88 + w * 4, (27.5 + w as f32 * 0.1).to_le_bytes());
            put(&mut ph, 152 + w * 4, (80.0 + w as f32 * 3.0).to_le_bytes());
            put(&mut ph, 348 + w * 4, (300.0 + speed).to_le_bytes());
        }
        put(&mut ph, 364, 1f32.to_le_bytes());
        put(&mut ph, 588, 8000i32.to_le_bytes()); // currentMaxRpm
        seq += 1;
        encode(game, Page::Physics, seq, &ph, &mut pkt);
        let _ = sock.send(&pkt);

        if id % 3 == 0 {
            let cur_ms = (phase * lap_s * 1000.0) as i32;
            let last_ms = if laps > 0 { (lap_s * 1000.0) as i32 } else { 0 };
            // Lap 3 of every 4 gets cut (the game's lap-valid flag drops mid-lap).
            let valid = !(laps % 4 == 2 && phase > 0.5);
            let xyz = |i: usize| {
                let (_, ph) = progress(i, t, lap_s);
                [500.0 * (ph * TAU).cos(), 0.0, 300.0 * (ph * TAU).sin()]
            };
            let g = if evo {
                let mut g = vec![0u8; 8192];
                put(&mut g, 0, id.to_le_bytes());
                put(&mut g, 4, 2i32.to_le_bytes());
                put_u64(&mut g, 24, 1000);
                put_u64(&mut g, 32, 7);
                put(&mut g, 188, cur_ms.to_le_bytes());
                put_cstr(&mut g, 220 + 36, "Soft");
                put(&mut g, 1244, phase.to_le_bytes());
                put(&mut g, 2384, 20i32.to_le_bytes()); // session laps, not the player's
                put(&mut g, 2388, 2i32.to_le_bytes());
                // A new value every lap (+laps ms), so the server sees the game publish it.
                put(&mut g, 2396, if laps > 0 { last_ms + laps } else { -1 }.to_le_bytes());
                put(&mut g, 2400, last_ms.to_le_bytes());
                put(&mut g, 2476 + 48, (((1_800.0 - t) * 1000.0) as i32).to_le_bytes());
                put(&mut g, 2476 + 68, 20i32.to_le_bytes());
                put(&mut g, 2476 + 72, (laps + 1).to_le_bytes());
                put_cstr(&mut g, 2732, &format!("{:.3}", phase * lap_s));
                put_cstr(&mut g, 3020, "Tester");
                put_cstr(&mut g, 3086, "fake_evo_car");
                g[3121] = valid as u8;
                g[3852] = CARS as u8;
                for i in 0..CARS {
                    let p = xyz(i);
                    for k in 0..3 {
                        put(&mut g, 3124 + i * 12 + k * 4, p[k].to_le_bytes());
                    }
                    // The player sits in slot 3, to check the id lookup.
                    let slot_id = if i == 3 { [1000, 7] } else { [i as u64 + 1, 0] };
                    put_u64(&mut g, 3940 + i * 16, slot_id[0]);
                    put_u64(&mut g, 3940 + i * 16 + 8, slot_id[1]);
                }
                // Slot 3 is the player, so swap its coordinates with car 0's.
                let (p0, p3) = (xyz(0), xyz(3));
                for k in 0..3 {
                    put(&mut g, 3124 + 3 * 12 + k * 4, p0[k].to_le_bytes());
                    put(&mut g, 3124 + k * 4, p3[k].to_le_bytes());
                }
                put(&mut g, 3928, 120f32.to_le_bytes());
                g
            } else {
                let mut g = vec![0u8; 2048];
                put(&mut g, 0, id.to_le_bytes());
                put(&mut g, 4, 2i32.to_le_bytes());
                put(&mut g, 8, 2i32.to_le_bytes()); // race
                put_wstr(&mut g, 12, &format!("{:.3}", phase * lap_s));
                put(&mut g, 132, laps.to_le_bytes());
                put(&mut g, 136, 2i32.to_le_bytes());
                put(&mut g, 140, cur_ms.to_le_bytes());
                put(&mut g, 144, last_ms.to_le_bytes());
                put(&mut g, 148, last_ms.to_le_bytes());
                put(&mut g, 152, ((1_800.0 - t) * 1000.0).to_le_bytes());
                put(&mut g, 164, ((phase * 3.0) as i32).to_le_bytes());
                put(&mut g, 168, ((lap_s * 1000.0 / 3.0) as i32).to_le_bytes());
                put_wstr(&mut g, 176, "dry_compound");
                put(&mut g, 248, phase.to_le_bytes());
                put(&mut g, 252, (CARS as i32).to_le_bytes());
                for i in 0..CARS {
                    let p = xyz(i);
                    for k in 0..3 {
                        put(&mut g, 256 + i * 12 + k * 4, p[k].to_le_bytes());
                    }
                    put(&mut g, 976 + i * 4, (100 + i as i32).to_le_bytes());
                }
                put(&mut g, 1216, 100i32.to_le_bytes());
                put(&mut g, 1408, (valid as i32).to_le_bytes());
                g
            };
            seq += 1;
            encode(game, Page::Graphics, seq, &g, &mut pkt);
            let _ = sock.send(&pkt);
        }
        if last_static.elapsed() >= Duration::from_secs(1) {
            last_static = Instant::now();
            seq += 1;
            encode(game, Page::Static, seq, &st, &mut pkt);
            let _ = sock.send(&pkt);
        }
        std::thread::sleep(Duration::from_millis(3));
    }
}
