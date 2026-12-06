//! Sends synthetic AC pages to the server, for testing without the game:
//! `cargo run -p laptrace-server --example fake_ac`
//! Env: FAKE_LAP_S (lap length, default 90), FAKE_PORT (UDP port, default 8421).
//! FAKE_PIT_S=n: in the pits for the first n seconds (#146, the briefing at pit exit).
//! FAKE_SPOTTER=1 (#85): every 20 s a car passes the player 2.2 m to its left,
//! then one to its right, then two at once (three wide); each overlap's start
//! and end is printed with the wall clock, for the spotter's latency check.
//! FAKE_SETUP=1: the CSP app's setup page too (in-car TC/ABS/BB/EB/map, fuel per
//! lap, a short setup), so the pit wall's Car panel has values (README screenshots).
//! FAKE_FLAG=n (#347): AC `flag` @268 = n (1 blue, 2 yellow, 5 chequered...) during the
//! second quarter of every lap, for the WLED lights preview.

use laptrace_proto::{encode_as, Game, Page, DEFAULT_UDP_PORT};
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

fn main() {
    let sock = UdpSocket::bind("127.0.0.1:0").unwrap();
    let port: u16 = std::env::var("FAKE_PORT").ok().and_then(|v| v.parse().ok()).unwrap_or(DEFAULT_UDP_PORT);
    sock.connect(("127.0.0.1", port)).unwrap();
    let start = Instant::now();
    // FAKE_CSP_LAYOUT / FAKE_BRIDGE pretend an older in-game app or bridge is running.
    let csp_layout: i32 = std::env::var("FAKE_CSP_LAYOUT").ok().and_then(|v| v.parse().ok()).unwrap_or(3);
    let bridge: u8 = std::env::var("FAKE_BRIDGE").ok().and_then(|v| v.parse().ok()).unwrap_or(laptrace_proto::BRIDGE_VERSION);
    // FAKE_LOCKUPS=1: wheel speeds and braking, with lock-ups and wheelspin (#52).
    let lockups = std::env::var("FAKE_LOCKUPS").is_ok_and(|v| v == "1");
    let pit_s: f32 = std::env::var("FAKE_PIT_S").ok().and_then(|v| v.parse().ok()).unwrap_or(0.0);
    let flag: i32 = std::env::var("FAKE_FLAG").ok().and_then(|v| v.parse().ok()).unwrap_or(0);
    let spotter = std::env::var("FAKE_SPOTTER").is_ok_and(|v| v == "1");
    let mut overlapping = [false; 8];
    // FAKE_BALANCE=1: steering, yaw rate and lateral g; turn 2 pushes mid-corner, turn 3 is loose on exit (#68).
    let balance = std::env::var("FAKE_BALANCE").is_ok_and(|v| v == "1");
    // FAKE_FFB=1 (with FAKE_BALANCE): finalFF follows the steering and clips around each apex (#309).
    let ffb = std::env::var("FAKE_FFB").is_ok_and(|v| v == "1");
    // FAKE_PRACTICE=1: a practice session (the cars page says so), and with FAKE_LOCKUPS
    // the brake point moves lap to lap, for the corner coach (#160).
    let practice = std::env::var("FAKE_PRACTICE").is_ok_and(|v| v == "1");
    // FAKE_SESSION: the cars feed's session type (CSP: 1 practice, 2 qualifying, 3 race, 4 hotlap).
    let session: i32 = std::env::var("FAKE_SESSION").ok().and_then(|v| v.parse().ok()).unwrap_or(if practice { 1 } else { 3 });
    let setup = std::env::var("FAKE_SETUP").is_ok_and(|v| v == "1");
    let lap_s: f32 = std::env::var("FAKE_LAP_S").ok().and_then(|v| v.parse().ok()).unwrap_or(90.0);
    let (mut seq, mut pkt) = (0u32, Vec::new());
    let mut st = vec![0u8; 1024];
    put_wstr(&mut st, 0, "1.7");
    put_wstr(&mut st, 30, "1.16");
    put_wstr(&mut st, 68, "fake_car");
    put_wstr(&mut st, 134, "fake_track");
    put_wstr(&mut st, 200, "Tester");
    put(&mut st, 412, 8000i32.to_le_bytes());
    put(&mut st, 416, 60f32.to_le_bytes());
    if practice {
        put(&mut st, 520, (lap_s * 120.0 / 3.6).to_le_bytes()); // track length: the mean speed over a lap
    }
    let mut last_static = Instant::now() - Duration::from_secs(2);
    let mut last_cars = Instant::now();
    let names = ["Tester", "Ayrton", "Alain", "Nigel", "Gilles", "Jackie", "Niki", "Jim"];
    for id in 0i32.. {
        let t = start.elapsed().as_secs_f32();
        let phase = (t / lap_s).fract();
        let speed = 120.0 + 80.0 * (phase * std::f32::consts::TAU * 3.0).sin();
        let mut ph = vec![0u8; 1024];
        put(&mut ph, 0, id.to_le_bytes());
        put(&mut ph, 4, (speed / 200.0).clamp(0.0, 1.0).to_le_bytes());
        put(&mut ph, 16, (2 + (speed / 45.0) as i32).to_le_bytes());
        put(&mut ph, 20, (3000 + (speed * 25.0) as i32).to_le_bytes());
        put(&mut ph, 28, speed.to_le_bytes());
        put(&mut ph, 12, (40.0 - t * 0.02).to_le_bytes());
        for w in 0..4 {
            put(&mut ph, 88 + w * 4, (26.5 + w as f32 * 0.2 + t * 0.002).to_le_bytes());
            put(&mut ph, 120 + w * 4, (99.0 - t * 0.01).to_le_bytes());
            put(&mut ph, 152 + w * 4, (80.0 + w as f32 * 3.0).to_le_bytes());
            put(&mut ph, 348 + w * 4, (300.0 + speed).to_le_bytes());
            put(&mut ph, 368 + w * 4, (85.0 + w as f32).to_le_bytes());
            put(&mut ph, 384 + w * 4, (82.0 + w as f32).to_le_bytes());
            put(&mut ph, 400 + w * 4, (79.0 + w as f32).to_le_bytes());
        }
        put(&mut ph, 364, 1f32.to_le_bytes());
        if lockups {
            // Three corners a lap; braking while the speed falls.
            let cycle = phase * 3.0;
            let (k, c) = (cycle as i32, cycle.fract());
            let early = if practice { [0.0, 0.06, 0.03][(t / lap_s) as usize % 3] } else { 0.0 };
            let braking = (0.25 - early..0.75).contains(&c);
            let mut omega = [speed / 3.6 / 0.33; 4];
            let mut gas = if braking { 0.0 } else { (speed / 200.0).clamp(0.0, 1.0) };
            if (0.30..0.38).contains(&c) && k < 2 {
                omega[0] *= 0.1; // FL locks into corners 1 and 2, FR too into 2
                if k == 1 {
                    omega[1] *= 0.1;
                }
            }
            if (0.80..0.90).contains(&c) && k == 2 {
                gas = 1.0;
                omega[2] *= 1.4;
                omega[3] *= 1.4;
            }
            put(&mut ph, 4, gas.to_le_bytes());
            put(&mut ph, 8, (if braking { 0.8f32 } else { 0.0 }).to_le_bytes());
            for (w, o) in omega.iter().enumerate() {
                put(&mut ph, 104 + w * 4, o.to_le_bytes());
            }
        }
        if balance {
            // Steer into each speed minimum (three a lap), alternating left and right.
            let cycle = phase * 3.0;
            let (k, d) = (cycle as i32, cycle.fract() - 0.75);
            let dir = if k % 2 == 0 { 1.0 } else { -1.0 };
            let steer = if d.abs() < 0.2 { dir * 0.25 * (std::f32::consts::PI * d / 0.4).cos() } else { 0.0 };
            let m = match k {
                1 if d.abs() < 0.04 => 0.6,
                2 if (0.05..0.12).contains(&d) => 1.5,
                _ => 1.0,
            };
            let yaw = 0.2 * speed / 3.6 * steer * m;
            put(&mut ph, 24, steer.to_le_bytes());
            put(&mut ph, 44, (4.0 * steer).to_le_bytes());
            put(&mut ph, 300, yaw.to_le_bytes());
            if ffb {
                put(&mut ph, 308, (4.2 * steer * m).clamp(-1.0, 1.0).to_le_bytes());
            }
        }
        seq += 1;
        encode_as(bridge, Game::Ac, Page::Physics, seq, &ph, &mut pkt);
        let _ = sock.send(&pkt);
        if id % 5 == 0 {
            let mut g = vec![0u8; 1024];
            put(&mut g, 0, id.to_le_bytes());
            put(&mut g, 4, 2i32.to_le_bytes());
            put(&mut g, 160, ((t < pit_s) as i32).to_le_bytes());
            put(&mut g, 132, ((t / lap_s) as i32).to_le_bytes());
            put(&mut g, 140, ((phase * lap_s * 1000.0) as i32).to_le_bytes());
            put_wstr(&mut g, 12, &format!("{:.3}", phase * lap_s));
            put(&mut g, 164, ((phase * 3.0) as i32).to_le_bytes());
            put(&mut g, 168, ((lap_s * 1000.0 / 3.0) as i32).to_le_bytes());
            if t >= lap_s {
                put(&mut g, 144, ((lap_s * 1000.0) as i32).to_le_bytes());
            }
            // FAKE_LOCKUPS: odd laps run ahead then behind mid-lap, so the coach finds corners lost and gained.
            let wobble = if lockups && (t / lap_s) as i32 % 2 == 1 { 0.01 * (phase * std::f32::consts::TAU).sin() } else { 0.0 };
            put(&mut g, 248, (phase + wobble).to_le_bytes());
            if (0.25..0.5).contains(&phase) {
                put(&mut g, 268, flag.to_le_bytes());
            }
            put(&mut g, 152, (1_800_000.0 - t * 1000.0).to_le_bytes());
            put(&mut g, 252, (500.0 * (phase * std::f32::consts::TAU).cos()).to_le_bytes());
            put(&mut g, 260, (300.0 * (phase * std::f32::consts::TAU).sin()).to_le_bytes());
            seq += 1;
            encode_as(bridge, Game::Ac, Page::Graphics, seq, &g, &mut pkt);
            let _ = sock.send(&pkt);
        }
        let static_due = last_static.elapsed() >= Duration::from_secs(1);
        if static_due {
            last_static = Instant::now();
            seq += 1;
            encode_as(bridge, Game::Ac, Page::Static, seq, &st, &mut pkt);
            let _ = sock.send(&pkt);
        }
        if setup && static_due {
            // The layout of crates/server/src/setup.rs (laptrace.lua): text length at 4,
            // its version at 8, in-car values from 16, the INI text from 112.
            let text = b"[PRESSURE_LF]\nVALUE=26\n[PRESSURE_RF]\nVALUE=26\n[PRESSURE_LR]\nVALUE=25\n[PRESSURE_RR]\nVALUE=25\n[WING_1]\nVALUE=3\n";
            let mut sp = vec![0u8; 1024];
            put(&mut sp, 4, (text.len() as i32).to_le_bytes());
            put(&mut sp, 8, 1i32.to_le_bytes());
            put(&mut sp, 16, 0.565f32.to_le_bytes()); // brake bias
            put(&mut sp, 20, 3i32.to_le_bytes()); // TC
            put(&mut sp, 24, 2i32.to_le_bytes()); // ABS
            put(&mut sp, 28, 2i32.to_le_bytes()); // engine brake
            put(&mut sp, 44, 2.6f32.to_le_bytes()); // fuel per lap
            put(&mut sp, 48, 11i32.to_le_bytes()); // TC modes
            put(&mut sp, 52, 11i32.to_le_bytes()); // ABS modes
            put(&mut sp, 56, 3i32.to_le_bytes()); // engine brake settings
            put(&mut sp, 84, 88f32.to_le_bytes()); // water
            put(&mut sp, 88, 104f32.to_le_bytes()); // oil
            put(&mut sp, 96, 1i32.to_le_bytes()); // fuel map
            sp[112..112 + text.len()].copy_from_slice(text);
            seq += 1;
            encode_as(bridge, Game::Ac, Page::Setup, seq, &sp, &mut pkt);
            let _ = sock.send(&pkt);
        }
        if last_cars.elapsed() >= Duration::from_millis(33) {
            last_cars = Instant::now();
            // The laptrace CSP app's page: 8 cars on the same oval at slightly different paces.
            let mut c = vec![0u8; 32 + 64 * 172];
            put(&mut c, 0, id.to_le_bytes());
            put(&mut c, 4, csp_layout.to_le_bytes()); // layout version (laptrace.lua mmf.version)
            put(&mut c, 8, (names.len() as i32).to_le_bytes());
            put(&mut c, 20, 2500f32.to_le_bytes());
            put(&mut c, 24, session.to_le_bytes()); // 3 = race: order by position
            put(&mut c, 28, (1_800_000.0 - t * 1000.0).to_le_bytes()); // 30 min session
            for (i, name) in names.iter().enumerate() {
                let lap = lap_s * (1.0 + i as f32 * 0.015);
                let prog = if i == 0 { t / lap_s } else { t / lap + 0.9 - i as f32 * 0.11 };
                let ph = prog.fract();
                let o = 32 + i * 172;
                let (mut x, mut z) = (500.0 * (ph * std::f32::consts::TAU).cos(), 300.0 * (ph * std::f32::consts::TAU).sin());
                if let Some((along, lat)) = spotter.then(|| pass(t, i)).flatten() {
                    // Placed beside the player (car 0) in its frame: along the tangent, `lat` to its left.
                    let a = (t / lap_s).fract() * std::f32::consts::TAU;
                    let (px, pz) = (500.0 * a.cos(), 300.0 * a.sin());
                    let (tx, tz) = (-500.0 * a.sin(), 300.0 * a.cos());
                    let n = (tx * tx + tz * tz).sqrt();
                    let (fx, fz) = (tx / n, tz / n);
                    // AC is left-handed: the driver's left is (fz, -fx).
                    x = px + along * fx + lat * fz;
                    z = pz + along * fz - lat * fx;
                    let now = (-5.0..=6.0).contains(&along);
                    if now != overlapping[i] {
                        overlapping[i] = now;
                        let ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis());
                        println!("fake_ac: {} {} {} at {ms}", name, if now { "overlaps" } else { "leaves" }, if lat > 0.0 { "left" } else { "right" });
                    }
                }
                put(&mut c, o, x.to_le_bytes());
                put(&mut c, o + 8, z.to_le_bytes());
                put(&mut c, o + 12, ph.to_le_bytes());
                put(&mut c, o + 16, 150f32.to_le_bytes());
                put(&mut c, o + 20, ((ph * lap * 1000.0) as i32).to_le_bytes());
                let laps = prog.floor() as i32;
                if laps > 0 {
                    put(&mut c, o + 24, ((lap * 1000.0) as i32).to_le_bytes());
                    put(&mut c, o + 28, ((lap * 1000.0) as i32).to_le_bytes());
                }
                put(&mut c, o + 32, laps.max(0).to_le_bytes());
                // Race position from progress (fake cars spread out behind the player).
                // Ayrton leads the race, the player runs second.
                let pos = match i { 0 => 2, 1 => 1, _ => i as i32 + 1 };
                put(&mut c, o + 36, pos.to_le_bytes());
                let split = (lap * 1000.0 / 3.0) as i32;
                if laps > 0 {
                    for k in 0..3 {
                        put(&mut c, o + 76 + k * 4, (split + (k as i32 * 37 * (i as i32 + 1)) % 400).to_le_bytes());
                        put(&mut c, o + 88 + k * 4, (split - 50 + (k as i32 * 13 * (i as i32 + 1)) % 200).to_le_bytes());
                    }
                }
                let sector = ((ph * 3.0) as i32).min(2);
                for k in 0..sector as usize {
                    put(&mut c, o + 100 + k * 4, split.to_le_bytes());
                }
                put(&mut c, o + 112, sector.to_le_bytes());
                put(&mut c, o + 116, (prog * 2500.0).to_le_bytes());
                let spd = 120.0 + 70.0 * (ph * std::f32::consts::TAU * 3.0).sin();
                put(&mut c, o + 16, spd.to_le_bytes());
                put(&mut c, o + 120, (spd / 200.0).clamp(0.0, 1.0).to_le_bytes());
                put(&mut c, o + 132, (1 + (spd / 45.0) as i32).to_le_bytes());
                put(&mut c, o + 136, (3000.0 + spd * 25.0).to_le_bytes());
                put(&mut c, o + 40, (32i32 | 64 | if i > 0 { 4 } else { 0 }).to_le_bytes());
                if i == 3 && ph > 0.8 {
                    put(&mut c, o + 40, (32i32 | 64 | 4 | 1).to_le_bytes()); // car 4 dives into the pit lane near the end of each lap
                }
                c[o + 48..o + 48 + name.len()].copy_from_slice(name.as_bytes());
                c[o + 140..o + 148].copy_from_slice(b"fake_car");
            }
            seq += 1;
            encode_as(bridge, Game::Ac, Page::Cars, seq, &c, &mut pkt);
            let _ = sock.send(&pkt);
        }
        std::thread::sleep(Duration::from_millis(3));
    }
}

/// FAKE_SPOTTER: where car `i` is relative to the player at `t` (along, lat to the
/// left, m), while it passes: 2 m/s faster, from 16 m behind to 16 m ahead.
/// Period 20 s: Jim on the left, Jim on the right, then Niki left + Jim right.
fn pass(t: f32, i: usize) -> Option<(f32, f32)> {
    let (k, s) = ((t / 20.0) as u32 % 3, t % 20.0);
    if s >= 16.0 {
        return None;
    }
    match (k, i) {
        (0, 7) => Some((-16.0 + 2.0 * s, 2.2)),
        (1, 7) => Some((-16.0 + 2.0 * s, -2.2)),
        (2, 6) => Some((-16.0 + 2.0 * s, 2.2)),
        (2, 7) => Some((-18.0 + 2.0 * s, -2.2)),
        _ => None,
    }
}
