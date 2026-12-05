//! Sends synthetic AC Rally pages to the server, for testing the stage pages
//! without the game: `cargo run -p laptrace-server --example fake_rally`
//!
//! Pages are what acr.exe writes (docs/ac-rally.md, crates/server/src/rally.rs):
//! ACC's physics, a static page with only car / stage / player / stage length,
//! and a graphics page with only packetId, the stage clock as text,
//! distanceTraveled and the player's coordinates (AC's frame, metres, as the game
//! writes them: see crates/server/src/rallymap.rs).
//!
//! Two point-to-point stages, driven in turn, two runs each: a gravel one
//! (slower corners, lower top speed) and a tarmac one. Every run has its own
//! pace, and some have a moment (a big slow-down past half distance), so two
//! runs compare with a real delta. Each run: a short wait on the line at 0:00,
//! the stage, then the clock stops at the finish while the car rolls to the
//! stop control, then the next run starts from 0:00.
//!
//! Env: FAKE_PORT (UDP port, default 8421), FAKE_SPEEDUP (stage time per wall
//! second, default 1; 8 drives a 3-minute stage in ~25 s), FAKE_RUNS (stop after
//! this many finished runs, default never).

use laptrace_proto::{encode, Game, Page, DEFAULT_UDP_PORT};
use std::net::UdpSocket;
use std::time::{Duration, Instant};

const PHYSICS_SIZE: usize = 0x320;
const GRAPHICS_SIZE: usize = 0x610;
const STATIC_SIZE: usize = 0x334;

fn put(b: &mut [u8], off: usize, v: [u8; 4]) {
    b[off..off + 4].copy_from_slice(&v);
}
fn put_wstr(b: &mut [u8], off: usize, s: &str) {
    for (i, u) in s.encode_utf16().enumerate() {
        b[off + i * 2..off + i * 2 + 2].copy_from_slice(&u.to_le_bytes());
    }
}

struct StageDef {
    name: &'static str,
    car: &'static str,
    length_m: f32,
    top_kmh: f32,
    /// Grip: lateral and braking limit, m/s².
    lat: f32,
    brake: f32,
    accel: f32,
    /// Curvature mix: (amplitude 1/m, wavelength m, phase); the long one makes the route wander.
    bends: [(f32, f32, f32); 4],
}

const STAGES: [StageDef; 2] = [
    StageDef {
        name: "Fakeland Forest Gravel",
        car: "fake_rally4",
        length_m: 4200.0,
        top_kmh: 150.0,
        lat: 7.0,
        brake: 6.5,
        accel: 3.2,
        bends: [(0.018, 410.0, 0.3), (0.011, 170.0, 1.7), (0.006, 95.0, 0.9), (0.0035, 2600.0, 0.5)],
    },
    StageDef {
        name: "Fakeland Coast Tarmac",
        car: "fake_rally4",
        length_m: 3600.0,
        top_kmh: 175.0,
        lat: 11.0,
        brake: 10.0,
        accel: 4.0,
        bends: [(0.014, 520.0, 2.1), (0.012, 230.0, 0.4), (0.005, 120.0, 2.8), (0.003, 2200.0, 4.0)],
    },
];

/// One run of a stage at 1 m steps: position, speed (m/s), stage clock (s).
struct Profile {
    xyz: Vec<[f32; 3]>,
    curv: Vec<f32>,
    v: Vec<f32>,
    t: Vec<f32>,
}

impl Profile {
    fn new(st: &StageDef, pace: f32, moment: bool, seed: f32) -> Self {
        let n = st.length_m as usize + 1;
        let curv: Vec<f32> = (0..n)
            .map(|i| {
                let s = i as f32;
                st.bends.iter().map(|(a, w, p)| a * (s / w * std::f32::consts::TAU + p).sin()).sum()
            })
            .collect();
        let (mut x, mut z, mut h) = (0.0f32, 0.0f32, 0.4f32);
        let mut xyz = Vec::with_capacity(n);
        for (i, k) in curv.iter().enumerate() {
            // A gentle crest and a sharp one (a jump at speed), for the pace notes (#76).
            let bump = |at: f32, h: f32, w: f32| h * (-((i as f32 - st.length_m * at) / w).powi(2)).exp();
            let y = 12.0 * (i as f32 / 900.0).sin() + 4.0 * (i as f32 / 230.0).cos() + bump(0.22, 1.5, 22.0) + bump(0.75, 2.5, 10.0);
            xyz.push([x, y, z]);
            h += k;
            // AC: x right, z down the screen; heading 0 = down the screen.
            x += h.sin();
            z += h.cos();
        }
        let top = st.top_kmh / 3.6 * pace;
        // Each run is a little better here and worse there, around its pace.
        let wobble = |i: usize| 1.0 + 0.03 * (i as f32 / 350.0 + seed).sin();
        let mut v: Vec<f32> = curv.iter().enumerate().map(|(i, k)| (st.lat * pace * wobble(i) / k.abs().max(1e-4)).sqrt().min(top * wobble(i))).collect();
        if moment {
            // A moment past half distance: off line, nearly stopped, then away again.
            let at = (st.length_m * 0.58) as usize;
            for vi in &mut v[at..at + 40] {
                *vi = vi.min(4.0);
            }
        }
        v[0] = 0.0;
        for i in 1..n {
            v[i] = v[i].min((v[i - 1] * v[i - 1] + 2.0 * st.accel).sqrt());
        }
        for i in (0..n - 1).rev() {
            v[i] = v[i].min((v[i + 1] * v[i + 1] + 2.0 * st.brake).sqrt());
        }
        let mut t = vec![0.0f32; n];
        for i in 1..n {
            t[i] = t[i - 1] + 2.0 / (v[i - 1] + v[i]).max(0.5);
        }
        Profile { xyz, curv, v, t }
    }

    fn total_s(&self) -> f32 {
        *self.t.last().unwrap()
    }

    /// Index along the stage at stage time `secs`.
    fn at(&self, secs: f32) -> usize {
        self.t.partition_point(|&t| t <= secs).saturating_sub(1)
    }
}


fn clock(ms: i32) -> String {
    format!("{:02}:{:02}.{:03}", ms / 60_000, ms / 1000 % 60, ms % 1000)
}

enum Phase {
    Line(Instant),
    Driving,
    Finished(Instant),
}

fn main() {
    let sock = UdpSocket::bind("127.0.0.1:0").unwrap();
    let port: u16 = std::env::var("FAKE_PORT").ok().and_then(|v| v.parse().ok()).unwrap_or(DEFAULT_UDP_PORT);
    sock.connect(("127.0.0.1", port)).unwrap();
    let speedup: f32 = std::env::var("FAKE_SPEEDUP").ok().and_then(|v| v.parse().ok()).unwrap_or(1.0f32).max(0.1);
    let max_runs: Option<u32> = std::env::var("FAKE_RUNS").ok().and_then(|v| v.parse().ok());
    eprintln!("fake_rally: sending AC Rally pages to 127.0.0.1:{port}, x{speedup} time");

    let (mut seq, mut pkt, mut id) = (0u32, Vec::new(), 0i32);
    let mut send = |page: Page, body: &[u8], seq: &mut u32| {
        *seq += 1;
        encode(Game::Rally, page, *seq, body, &mut pkt);
        let _ = sock.send(&pkt);
    };

    for run in 0u32.. {
        if max_runs.is_some_and(|m| run >= m) {
            break;
        }
        let st = &STAGES[(run as usize / 2) % STAGES.len()];
        let pace = [1.0, 0.965, 0.99, 0.975, 1.01, 0.985][run as usize % 6];
        let moment = run % 3 == 1;
        let prof = Profile::new(st, pace, moment, run as f32 * 2.3);
        eprintln!("fake_rally: run {} on {} ({:.0} m), {:.3} s{}", run + 1, st.name, st.length_m, prof.total_s(), if moment { ", with a moment" } else { "" });

        let mut stat = vec![0u8; STATIC_SIZE];
        put_wstr(&mut stat, 68, st.car);
        put_wstr(&mut stat, 134, st.name);
        put_wstr(&mut stat, 200, "Tester");
        put(&mut stat, 520, st.length_m.to_le_bytes());
        send(Page::Static, &stat, &mut seq);
        let mut last_static = Instant::now();

        let mut phase = Phase::Line(Instant::now());
        let mut stage_t = 0.0f32; // seconds on the stage clock
        let mut rolled = 0.0f32; // metres past the finish
        let mut last = Instant::now();
        loop {
            let dt = last.elapsed().as_secs_f32();
            last = Instant::now();
            let (clock_s, dist, i, speed) = match phase {
                Phase::Line(since) => {
                    if since.elapsed() > Duration::from_millis(1500) {
                        phase = Phase::Driving;
                    }
                    (0.0, 0.0, 0, 0.0)
                }
                Phase::Driving => {
                    stage_t += dt * speedup;
                    if stage_t >= prof.total_s() {
                        stage_t = prof.total_s();
                        phase = Phase::Finished(Instant::now());
                    }
                    let i = prof.at(stage_t);
                    // Distance between the 1 m points, so the clock and distance agree.
                    let frac = if i + 1 < prof.t.len() { ((stage_t - prof.t[i]) / (prof.t[i + 1] - prof.t[i]).max(1e-4)).clamp(0.0, 1.0) } else { 0.0 };
                    (stage_t, i as f32 + frac, i, prof.v[i])
                }
                Phase::Finished(since) => {
                    if since.elapsed() > Duration::from_secs(3) {
                        break;
                    }
                    // The clock stops; the car rolls on to the stop control.
                    rolled = (rolled + dt * speedup * 8.0).min(40.0);
                    (prof.total_s(), st.length_m + rolled, prof.xyz.len() - 1, if rolled < 40.0 { 8.0 } else { 0.0 })
                }
            };
            let kmh = speed * 3.6;
            let next_v = prof.v.get(i + 1).copied().unwrap_or(speed);
            let accelerating = next_v >= speed;

            let mut ph = vec![0u8; PHYSICS_SIZE];
            put(&mut ph, 0, id.to_le_bytes());
            put(&mut ph, 4, if accelerating { 1.0f32 } else { 0.0 }.to_le_bytes());
            put(&mut ph, 8, if accelerating { 0.0f32 } else { 0.7 }.to_le_bytes());
            put(&mut ph, 12, 40f32.to_le_bytes());
            let gear = if kmh < 1.0 { 0 } else { 1 + ((kmh / (st.top_kmh / 5.0)) as i32).min(4) };
            put(&mut ph, 16, (gear + 1).to_le_bytes()); // AC encoding: 0 = R, 1 = N
            put(&mut ph, 20, (2500 + ((kmh % (st.top_kmh / 5.0)) * 120.0) as i32).to_le_bytes());
            put(&mut ph, 24, (prof.curv[i] * 40.0).clamp(-1.0, 1.0).to_le_bytes());
            put(&mut ph, 28, kmh.to_le_bytes());
            put(&mut ph, 588, 7500i32.to_le_bytes());
            // Pressures in psi, temperatures in kelvin as the game writes them
            // (rallytemps.rs): warming up along the stage.
            let warm = dist / st.length_m;
            for w in 0..4 {
                let front = if w < 2 { 1.0 } else { 0.0 };
                put(&mut ph, 88 + w * 4, (29.0 + 1.5 * warm).to_le_bytes());
                put(&mut ph, 152 + w * 4, (293.15 + 20.0 * warm + 3.0 * front).to_le_bytes());
                put(&mut ph, 348 + w * 4, (293.15 + 90.0 * warm + 40.0 * front).to_le_bytes());
            }
            send(Page::Physics, &ph, &mut seq);

            let mut g = vec![0u8; GRAPHICS_SIZE];
            put(&mut g, 0, id.to_le_bytes());
            put_wstr(&mut g, 12, &clock((clock_s * 1000.0) as i32));
            put(&mut g, 156, dist.to_le_bytes());
            let mut p = prof.xyz[i];
            if let Phase::Finished(_) = phase {
                p[2] += rolled;
            }
            for (k, v) in p.iter().enumerate() {
                put(&mut g, 256 + k * 4, v.to_le_bytes());
            }
            send(Page::Graphics, &g, &mut seq);

            if last_static.elapsed() >= Duration::from_secs(1) {
                last_static = Instant::now();
                send(Page::Static, &stat, &mut seq);
            }
            id += 1;
            std::thread::sleep(Duration::from_millis(4));
        }
    }
}
