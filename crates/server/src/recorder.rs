//! Splits the live feed into laps. Fed one frame per graphics update (~120 Hz in
//! AC) with the latest physics; returns a finished lap when the lap counter ticks.
//! Every game is reduced to a `Frame` first, so AC, ACC and EVO share this logic.

use crate::ac;
use crate::handling::{self, LapBalance, LapHandling};
use crate::lockups::{self, LapWheels, WheelEvent};
use std::sync::Arc;

/// What the recorder needs from one graphics update plus the latest physics.
#[derive(Clone, Copy, Debug, Default)]
pub struct Frame {
    /// 0 off, 1 replay, 2 live, 3 pause (the same in AC, ACC and EVO).
    pub status: i32,
    pub completed_laps: i32,
    pub current_ms: i32,
    pub last_ms: i32,
    pub norm_pos: f32,
    /// Current sector index and the last sector's time; None when the game has none.
    pub sector: Option<(i32, i32)>,
    pub in_pit: bool,
    pub coords: [f32; 3],
    pub speed_kmh: f32,
    pub gas: f32,
    pub brake: f32,
    pub steer: f32,
    /// Real gear: -1 reverse, 0 neutral, 1.. forward.
    pub gear: i32,
    pub rpm: f32,
    pub tyres_out: i32,
    /// The game's own verdict on the lap in progress, when it publishes one.
    pub game_valid: Option<bool>,
    /// FL, FR, RL, RR: pressure (psi), core temperature (°C), wear, brake temperature (°C).
    pub tyre_psi: [f32; 4],
    pub tyre_core_c: [f32; 4],
    pub tyre_wear: [f32; 4],
    pub brake_temp_c: [f32; 4],
    /// FL, FR, RL, RR wheel angular speed (rad/s), for lock-ups and wheelspin (#52).
    pub wheel_omega: [f32; 4],
    /// Yaw rate (rad/s) and lateral g, for understeer / oversteer (#68).
    pub yaw_rate: f32,
    pub lat_g: f32,
    /// The game's force-feedback output (`finalFF`), for wheel health (#309).
    pub ff: f32,
}

impl Frame {
    /// From the AC-shaped structs every decoder (ac.rs, acc.rs) produces.
    pub fn new(p: &ac::Physics, g: &ac::Graphics) -> Self {
        Frame {
            status: g.status,
            completed_laps: g.completed_laps,
            current_ms: g.current_ms,
            last_ms: g.last_ms,
            norm_pos: g.norm_pos,
            sector: (!g.no_sectors).then_some((g.sector_index, g.last_sector_ms)),
            in_pit: g.is_in_pit != 0,
            coords: g.coords,
            speed_kmh: p.speed_kmh,
            gas: p.gas,
            brake: p.brake,
            steer: p.steer,
            gear: p.gear_raw - 1,
            rpm: p.rpm as f32,
            tyres_out: p.tyres_out,
            game_valid: g.lap_valid,
            tyre_psi: p.tyre_psi,
            tyre_core_c: p.tyre_core_c,
            tyre_wear: p.tyre_wear,
            brake_temp_c: p.brake_temp_c,
            wheel_omega: p.wheel_omega,
            yaw_rate: p.angular_vel[1],
            lat_g: p.acc_g[0],
            ff: p.final_ff,
        }
    }
}

/// One stored sample. Kept as f32 columns so a lap is a compact blob.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Sample {
    pub t_ms: f32,
    pub pos: f32,
    pub speed_kmh: f32,
    pub gas: f32,
    pub brake: f32,
    pub steer: f32,
    /// Real gear: -1 reverse, 0 neutral, 1.. forward.
    pub gear: f32,
    pub rpm: f32,
    pub x: f32,
    pub y: f32,
    pub z: f32,
    pub tyres_out: f32,
}

pub const FIELDS: [&str; 12] = ["t_ms", "pos", "speed_kmh", "gas", "brake", "steer", "gear", "rpm", "x", "y", "z", "tyres_out"];

impl Sample {
    fn values(&self) -> [f32; 12] {
        [self.t_ms, self.pos, self.speed_kmh, self.gas, self.brake, self.steer, self.gear, self.rpm, self.x, self.y, self.z, self.tyres_out]
    }
}

/// Stored blobs since compression: this prefix, then deflate of the raw records.
const DEFLATE_MAGIC: &[u8; 4] = b"LZ1\0";

pub fn encode_samples(samples: &[Sample]) -> Vec<u8> {
    use std::io::Write;
    let mut raw = Vec::with_capacity(samples.len() * 48);
    for s in samples {
        for v in s.values() {
            raw.extend_from_slice(&v.to_le_bytes());
        }
    }
    let mut enc = flate2::write::DeflateEncoder::new(DEFLATE_MAGIC.to_vec(), flate2::Compression::default());
    if enc.write_all(&raw).is_err() {
        return raw;
    }
    enc.finish().unwrap_or(raw)
}

/// Column-major view of a stored blob (compressed or, for old laps, raw):
/// one Vec per field in `FIELDS` order.
pub fn decode_columns(blob: &[u8]) -> Vec<Vec<f32>> {
    use std::io::Read;
    let inflated;
    let blob = if blob.starts_with(DEFLATE_MAGIC) {
        let mut out = Vec::new();
        if flate2::read::DeflateDecoder::new(&blob[4..]).read_to_end(&mut out).is_err() {
            return vec![Vec::new(); FIELDS.len()];
        }
        inflated = out;
        &inflated[..]
    } else {
        blob
    };
    let mut cols = vec![Vec::with_capacity(blob.len() / 48); FIELDS.len()];
    for rec in blob.chunks_exact(48) {
        for (i, c) in rec.chunks_exact(4).enumerate() {
            cols[i].push(f32::from_le_bytes([c[0], c[1], c[2], c[3]]));
        }
    }
    cols
}

#[derive(Clone, Debug, PartialEq)]
pub enum LapKind {
    /// Started at the line: a full timed lap.
    Timed,
    /// Joined mid-lap (pit exit, session join): its time is not a real lap.
    OutLap,
    /// Recording began mid-lap with the lap timer already running (the server
    /// started, or the game came back from a menu or replay, during a lap).
    Partial,
}

impl LapKind {
    /// How the kind is stored and sent: "timed", "outlap" or "partial".
    pub fn as_str(&self) -> &'static str {
        match self {
            LapKind::Timed => "timed",
            LapKind::OutLap => "outlap",
            LapKind::Partial => "partial",
        }
    }
    pub fn parse(s: &str) -> Self {
        match s {
            "outlap" => LapKind::OutLap,
            "partial" => LapKind::Partial,
            _ => LapKind::Timed,
        }
    }
}

/// Start, end and highest value per wheel (FL, FR, RL, RR) over a lap.
#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct WheelRange {
    pub start: [f32; 4],
    pub end: [f32; 4],
    pub max: [f32; 4],
}

impl WheelRange {
    fn new(v: [f32; 4]) -> Self {
        WheelRange { start: v, end: v, max: v }
    }
    fn add(&mut self, v: [f32; 4]) {
        self.end = v;
        for i in 0..4 {
            self.max[i] = self.max[i].max(v[i]);
        }
    }
}

/// Per-lap tyre and brake summary (#36). A quantity the game never reported
/// (all zero for the whole lap) is None.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct TyreSummary {
    pub psi: Option<WheelRange>,
    pub core_c: Option<WheelRange>,
    /// Wear at the end of the lap (AC: 100 = new).
    pub wear_end: Option<[f32; 4]>,
    pub brake_max_c: Option<[f32; 4]>,
}

/// Running tyre figures for the lap in progress.
#[derive(Clone, Copy, Debug, Default)]
struct TyreAcc {
    psi: Option<WheelRange>,
    core: Option<WheelRange>,
    wear: Option<WheelRange>,
    brake: Option<WheelRange>,
}

impl TyreAcc {
    fn add(&mut self, g: &Frame) {
        for (slot, v) in [(&mut self.psi, g.tyre_psi), (&mut self.core, g.tyre_core_c), (&mut self.wear, g.tyre_wear), (&mut self.brake, g.brake_temp_c)] {
            match slot {
                Some(r) => r.add(v),
                None => *slot = Some(WheelRange::new(v)),
            }
        }
    }
    fn summary(&self) -> Option<TyreSummary> {
        let seen = |r: &Option<WheelRange>| r.filter(|r| r.max.iter().chain(&r.start).any(|v| *v != 0.0 && v.is_finite()));
        let s = TyreSummary {
            psi: seen(&self.psi),
            core_c: seen(&self.core),
            wear_end: seen(&self.wear).map(|r| r.end),
            brake_max_c: seen(&self.brake).map(|r| r.max),
        };
        (s != TyreSummary::default()).then_some(s)
    }
}

#[derive(Clone, Debug)]
pub struct FinishedLap {
    pub lap_number: i32,
    pub lap_ms: i32,
    pub sector_ms: Vec<i32>,
    pub valid: bool,
    pub kind: LapKind,
    pub invalid_reason: Option<String>,
    pub samples: Vec<Sample>,
    /// Tyre and brake figures over the lap; None when the game sent none.
    pub tyres: Option<TyreSummary>,
    /// Lock-ups and wheelspin (#52); None when the game sent no wheel speeds.
    pub events: Option<Vec<WheelEvent>>,
    /// Understeer / oversteer per corner phase (#68); None without a yaw rate.
    pub balance: Option<LapBalance>,
}

#[derive(Default)]
pub struct Recorder {
    buf: Vec<Sample>,
    /// AC resets the lap timer a few frames before it bumps completedLaps. When
    /// the timer jumps back near the line, the finished lap's samples wait here
    /// until the counter confirms it (or the wait runs out: then it was a reset).
    pending: Option<Pending>,
    /// Set when completedLaps moved before the lap timer reset (the opposite
    /// ordering); the frames until the timer resets belong to no lap.
    awaiting_timer_reset: bool,
    prev_laps: Option<i32>,
    prev_current_ms: i32,
    prev_sector: i32,
    sectors: Vec<i32>,
    max_tyres_out: i32,
    touched_pit: bool,
    /// The game flagged the lap in progress invalid (ACC/EVO).
    game_invalid: bool,
    tyres: TyreAcc,
    /// Lock-up / wheelspin detection (runs across laps) and the lap's events.
    wheels_detector: lockups::Detector,
    /// Track-limit excursions (#69); they join `events`.
    limits: crate::limits::Tracker,
    events: Vec<WheelEvent>,
    /// The last finished lap's wheel events, for the engineer.
    pub wheels: Option<Arc<LapWheels>>,
    wheels_seq: u64,
    /// The lap's yaw-rate frames, beside `buf` (#68), and the last finished
    /// lap's balance for the engineer.
    yaw: Vec<handling::Point>,
    pub handling: Option<Arc<LapHandling>>,
    /// The lap's force feedback, beside `buf` (#309, ffbhealth.rs).
    ffb: Vec<crate::ffbhealth::Point>,
    /// The lap in progress began on the recorder's first live frame (server
    /// start, or back from a menu or replay), not after a line, reset or pit.
    started_fresh: bool,
    /// Where the last finished lap's samples ended (normalised position): the
    /// next lap starts there when the laps are back to back.
    last_end_pos: Option<f32>,
    /// Laps written since the server started, for the status line.
    pub laps_recorded: u32,
}

struct Pending {
    samples: Vec<Sample>,
    sectors: Vec<i32>,
    max_tyres_out: i32,
    touched_pit: bool,
    game_invalid: bool,
    tyres: TyreAcc,
    events: Vec<WheelEvent>,
    yaw: Vec<handling::Point>,
    ffb: Vec<crate::ffbhealth::Point>,
    started_fresh: bool,
    frames: u32,
}

/// ~2 s of graphics frames at 120 Hz.
const PENDING_FRAMES: u32 = 240;

fn near_line(pos: f32) -> bool {
    !(0.05..=0.95).contains(&pos)
}

/// AC lets two wheels leave the track; more than that counts as a cut.
const MAX_TYRES_OUT: i32 = 2;
const STATUS_LIVE: i32 = 2;
const STATUS_PAUSE: i32 = 3;

impl Recorder {
    pub fn buffered(&self) -> usize {
        self.buf.len()
    }

    fn reset(&mut self) {
        self.pending = None;
        self.awaiting_timer_reset = false;
        self.buf.clear();
        self.sectors.clear();
        self.max_tyres_out = 0;
        self.touched_pit = false;
        self.game_invalid = false;
        self.tyres = TyreAcc::default();
        self.events.clear();
        self.yaw.clear();
        self.ffb.clear();
        self.started_fresh = false;
        self.last_end_pos = None;
    }

    pub fn on_frame(&mut self, g: &Frame) -> Option<FinishedLap> {
        if g.status == STATUS_PAUSE {
            return None;
        }
        if g.status != STATUS_LIVE {
            // Menu or replay: drop any partial lap and forget the counter.
            self.reset();
            self.wheels_detector.flush();
            self.limits.flush();
            self.prev_laps = None;
            return None;
        }
        let offs = self.limits.feed(&crate::limits::Reading::of(g));
        self.events.extend(offs);
        let mut finished = None;
        let first_live_frame = self.prev_laps.is_none();
        let timer_went_back = self.prev_laps.is_some() && g.current_ms + 500 < self.prev_current_ms;
        match self.prev_laps {
            Some(prev) if g.completed_laps == prev + 1 => {
                if let Some(p) = self.pending.take() {
                    // Timer reset first, counter now: the parked samples are the lap.
                    let new_lap = std::mem::replace(&mut self.buf, p.samples);
                    let new_sectors = std::mem::replace(&mut self.sectors, p.sectors);
                    let (tyres, pit, inv) = (self.max_tyres_out, self.touched_pit, self.game_invalid);
                    let (acc, fresh) = (self.tyres, self.started_fresh);
                    let events = std::mem::replace(&mut self.events, p.events);
                    let yaw = std::mem::replace(&mut self.yaw, p.yaw);
                    let ffb = std::mem::replace(&mut self.ffb, p.ffb);
                    self.max_tyres_out = p.max_tyres_out;
                    self.touched_pit = p.touched_pit;
                    self.game_invalid = p.game_invalid;
                    self.tyres = p.tyres;
                    self.started_fresh = p.started_fresh;
                    finished = self.finish(g);
                    self.buf = new_lap;
                    self.sectors = new_sectors;
                    self.max_tyres_out = tyres;
                    self.touched_pit = pit;
                    self.game_invalid = inv;
                    self.tyres = acc;
                    self.events = events;
                    self.yaw = yaw;
                    self.ffb = ffb;
                    self.started_fresh = fresh;
                } else {
                    finished = self.finish(g);
                }
                self.awaiting_timer_reset = g.current_ms > 2000;
            }
            Some(prev) if g.completed_laps != prev => self.reset(), // session restart or jump
            Some(_) if timer_went_back && self.awaiting_timer_reset => {
                // Counter first, timer now: frames since the line belong to no lap.
                self.awaiting_timer_reset = false;
                self.buf.clear();
                self.tyres = TyreAcc::default();
                self.events.clear();
                self.yaw.clear();
                self.ffb.clear();
            }
            Some(_) if timer_went_back && near_line(g.norm_pos) && self.pending.is_none() => {
                self.pending = Some(Pending {
                    samples: std::mem::take(&mut self.buf),
                    sectors: std::mem::take(&mut self.sectors),
                    max_tyres_out: std::mem::take(&mut self.max_tyres_out),
                    touched_pit: std::mem::take(&mut self.touched_pit),
                    game_invalid: std::mem::take(&mut self.game_invalid),
                    tyres: std::mem::take(&mut self.tyres),
                    events: std::mem::take(&mut self.events),
                    yaw: std::mem::take(&mut self.yaw),
                    ffb: std::mem::take(&mut self.ffb),
                    started_fresh: std::mem::take(&mut self.started_fresh),
                    frames: 0,
                });
            }
            Some(_) if timer_went_back => self.reset(), // back to the pits / restart
            _ => {}
        }
        if let Some(p) = &mut self.pending {
            p.frames += 1;
            if p.frames > PENDING_FRAMES {
                // The counter never moved: it was a reset at the line, not a lap.
                self.pending = None;
            }
        }
        self.prev_laps = Some(g.completed_laps);
        self.prev_current_ms = g.current_ms;

        if let Some((sector_index, last_sector_ms)) = g.sector {
            if sector_index > self.prev_sector && !self.buf.is_empty() {
                self.sectors.push(last_sector_ms);
            }
            self.prev_sector = sector_index;
        }
        self.max_tyres_out = self.max_tyres_out.max(g.tyres_out);
        self.touched_pit |= g.in_pit;
        self.game_invalid |= g.game_valid == Some(false);
        if self.buf.is_empty() {
            self.started_fresh = first_live_frame;
        }
        self.tyres.add(g);
        let ended = self.wheels_detector.feed(&lockups::Reading {
            t_ms: g.current_ms,
            pos: g.norm_pos,
            speed_kmh: g.speed_kmh,
            gas: g.gas,
            brake: g.brake,
            omega: g.wheel_omega,
            x: g.coords[0],
            z: g.coords[2],
        });
        self.events.extend(ended);
        self.ffb.push(crate::ffbhealth::Point { t_ms: g.current_ms, pos: g.norm_pos, ff: g.ff, speed_kmh: g.speed_kmh, x: g.coords[0], z: g.coords[2] });
        self.yaw.push(handling::Point { pos: g.norm_pos, speed_kmh: g.speed_kmh, steer: g.steer, brake: g.brake, yaw: g.yaw_rate, lat_g: g.lat_g });
        self.buf.push(Sample {
            t_ms: g.current_ms as f32,
            pos: g.norm_pos,
            speed_kmh: g.speed_kmh,
            gas: g.gas,
            brake: g.brake,
            steer: g.steer,
            gear: g.gear as f32,
            rpm: g.rpm,
            x: g.coords[0],
            y: g.coords[1],
            z: g.coords[2],
            tyres_out: g.tyres_out as f32,
        });
        finished
    }

    fn finish(&mut self, g: &Frame) -> Option<FinishedLap> {
        let samples = std::mem::take(&mut self.buf);
        let yaw = std::mem::take(&mut self.yaw);
        let ffb = std::mem::take(&mut self.ffb);
        let first = *samples.first()?;
        if samples.len() < 10 {
            return None;
        }
        // A timed lap starts at the line: the timer near 0, and the position near 0
        // (or just under 1), or where the previous lap ended. The game's position
        // origin is not always the timing line: EVO's Mount Panorama times laps at
        // 0.978.
        let prev_end = std::mem::replace(&mut self.last_end_pos, samples.last().map(|s| s.pos));
        let continues = prev_end.is_some_and(|e| {
            let d = (first.pos - e).abs();
            d.min(1.0 - d) < 0.005
        });
        let started_at_line = first.t_ms < 1500.0 && (near_line(first.pos) || continues);
        let kind = if started_at_line {
            LapKind::Timed
        } else if self.started_fresh && first.t_ms >= 1500.0 {
            // The timer was already running when recording began: the start of this lap was missed.
            LapKind::Partial
        } else {
            LapKind::OutLap
        };
        let mut sector_ms = std::mem::take(&mut self.sectors);
        let lap_ms = g.last_ms;
        let done: i32 = sector_ms.iter().sum();
        // No sector index in the game (EVO): leave the splits empty rather than one whole-lap "sector".
        if g.sector.is_some() && lap_ms > done {
            sector_ms.push(lap_ms - done);
        }
        let invalid_reason = if kind == LapKind::OutLap {
            Some("out lap".to_string())
        } else if kind == LapKind::Partial {
            Some("recording started mid-lap".to_string())
        } else if self.touched_pit {
            Some("pit".to_string())
        } else if self.max_tyres_out > MAX_TYRES_OUT {
            Some(format!("{} tyres off track", self.max_tyres_out))
        } else if self.game_invalid {
            Some("invalid (game)".to_string())
        } else {
            None
        };
        let tyres = std::mem::take(&mut self.tyres).summary();
        let events = std::mem::take(&mut self.events);
        let measuring = self.wheels_detector.measuring();
        self.wheels_seq += 1;
        let speeds: Vec<f32> = samples.iter().map(|s| s.speed_kmh).collect();
        let positions: Vec<f32> = samples.iter().map(|s| s.pos).collect();
        self.wheels = Some(Arc::new(LapWheels { seq: self.wheels_seq, events: events.clone(), apexes: crate::corners::live_apexes().unwrap_or_else(|| lockups::apexes(&speeds, &positions)) }));
        let balance = handling::analyse(&yaw);
        self.handling = Some(Arc::new(LapHandling { seq: self.wheels_seq, balance: balance.clone() }));
        self.max_tyres_out = 0;
        self.touched_pit = false;
        self.game_invalid = false;
        self.started_fresh = false;
        self.laps_recorded += 1;
        crate::ffbhealth::finished(g.completed_laps, lap_ms, &ffb);
        Some(FinishedLap {
            lap_number: g.completed_laps,
            lap_ms,
            sector_ms,
            valid: invalid_reason.is_none(),
            kind,
            invalid_reason,
            samples,
            tyres,
            events: (measuring || events.iter().any(|e| e.kind == lockups::Kind::Off)).then_some(events),
            balance,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(laps: i32, t: i32, pos: f32, sector: i32, last_sector: i32, last: i32) -> (ac::Physics, ac::Graphics) {
        let p = ac::Physics { speed_kmh: 100.0, gear_raw: 4, ..Default::default() };
        let g = ac::Graphics {
            status: 2,
            completed_laps: laps,
            current_ms: t,
            norm_pos: pos,
            sector_index: sector,
            last_sector_ms: last_sector,
            last_ms: last,
            ..Default::default()
        };
        (p, g)
    }

    /// Drive `rec` through one lap of `lap_ms` starting at `start_pos`.
    fn drive(rec: &mut Recorder, laps: i32, lap_ms: i32, start_pos: f32) -> Option<FinishedLap> {
        drive_cut(rec, laps, lap_ms, start_pos, None)
    }

    fn drive_cut(rec: &mut Recorder, laps: i32, lap_ms: i32, start_pos: f32, cut_at: Option<i32>) -> Option<FinishedLap> {
        let mut out = None;
        let steps = 100;
        for i in 0..steps {
            let t = lap_ms * i / steps;
            let pos = start_pos + (1.0 - start_pos) * i as f32 / steps as f32;
            let sector = ((pos * 3.0) as i32).min(2);
            let (mut p, g) = frame(laps, t, pos, sector, lap_ms / 3, 0);
            if cut_at == Some(i) {
                p.tyres_out = 4;
            }
            out = out.or(rec.on_frame(&Frame::new(&p, &g)));
        }
        // Cross the line.
        let (p, g) = frame(laps + 1, 10, 0.001, 0, lap_ms / 3, lap_ms);
        out.or(rec.on_frame(&Frame::new(&p, &g)))
    }

    #[test]
    fn timed_lap_when_the_line_is_not_at_position_zero() {
        // EVO Mount Panorama: the timing line is at 0.978 of the position spline
        let line = 0.978f32;
        let mut rec = Recorder::default();
        let lap_ms = 120_000;
        let mut laps = Vec::new();
        // out lap from the pit lane (0.6) to the line
        for i in 0..100 {
            let pos = 0.6 + (line - 0.6) * i as f32 / 100.0;
            let (p, g) = frame(0, lap_ms * i / 100, pos, 0, 0, 0);
            laps.extend(rec.on_frame(&Frame::new(&p, &g)));
        }
        // two flying laps, line to line, wrapping through 0
        for n in 1..=2 {
            for i in 0..100 {
                let pos = (line + i as f32 / 100.0).fract();
                let t = if i == 0 { 10 } else { lap_ms * i / 100 };
                let (p, g) = frame(n, t, pos, 0, 0, lap_ms);
                laps.extend(rec.on_frame(&Frame::new(&p, &g)));
            }
        }
        let (p, g) = frame(3, 10, line, 0, 0, lap_ms);
        laps.extend(rec.on_frame(&Frame::new(&p, &g)));
        assert_eq!(laps.len(), 3);
        assert_eq!(laps[0].kind, LapKind::OutLap);
        assert_eq!(laps[1].kind, LapKind::Timed);
        assert_eq!(laps[2].kind, LapKind::Timed);
    }

    #[test]
    fn out_lap_then_timed_lap() {
        let mut rec = Recorder::default();
        let out = drive(&mut rec, 0, 60_000, 0.6).expect("out lap ends at the line");
        assert_eq!(out.kind, LapKind::OutLap);
        assert!(!out.valid);

        let lap = drive(&mut rec, 1, 99_435, 0.0).expect("timed lap");
        assert_eq!(lap.kind, LapKind::Timed);
        assert!(lap.valid, "{:?}", lap.invalid_reason);
        assert_eq!(lap.lap_ms, 99_435);
        assert_eq!(lap.lap_number, 2);
        assert_eq!(lap.sector_ms.len(), 3);
        assert_eq!(lap.sector_ms.iter().sum::<i32>(), 99_435);
        assert!(lap.samples.len() > 90);
        assert_eq!(lap.samples[0].gear, 3.0);
    }

    #[test]
    fn cut_marks_lap_invalid() {
        let mut rec = Recorder::default();
        drive(&mut rec, 0, 30_000, 0.5);
        let lap = drive_cut(&mut rec, 1, 90_000, 0.0, Some(50)).expect("lap");
        assert_eq!(lap.kind, LapKind::Timed);
        assert!(!lap.valid);
        assert_eq!(lap.invalid_reason.as_deref(), Some("4 tyres off track"));
        // The cut does not leak into the next lap.
        let next = drive(&mut rec, 2, 90_000, 0.0).expect("next lap");
        assert!(next.valid);
    }

    #[test]
    fn reset_to_pits_discards_partial_lap() {
        let mut rec = Recorder::default();
        let (p, g) = frame(3, 40_000, 0.4, 1, 0, 0);
        rec.on_frame(&Frame::new(&p, &g));
        let (p, g) = frame(3, 100, 0.9, 0, 0, 0); // timer jumped back
        rec.on_frame(&Frame::new(&p, &g));
        assert_eq!(rec.buffered(), 1);
    }

    /// Real AC order at the line: the timer resets a few frames before completedLaps moves.
    #[test]
    fn timer_resets_before_counter() {
        let mut rec = Recorder::default();
        drive(&mut rec, 0, 30_000, 0.5); // out lap
        let mut lap = None;
        for i in 0..100 {
            let (p, g) = frame(1, 98_000 * i / 100, i as f32 / 100.0, ((i * 3) / 100).min(2), 30_000, 0);
            lap = lap.or(rec.on_frame(&Frame::new(&p, &g)));
        }
        assert!(lap.is_none());
        // Timer back to ~0 at the line, counter still 1 for three frames.
        for t in [8, 16, 24] {
            let (p, g) = frame(1, t, 0.999, 2, 30_000, 0);
            assert!(rec.on_frame(&Frame::new(&p, &g)).is_none());
        }
        let (p, g) = frame(2, 32, 0.001, 0, 30_000, 98_152);
        let lap = rec.on_frame(&Frame::new(&p, &g)).expect("lap after the counter moves");
        assert_eq!(lap.lap_ms, 98_152);
        assert!(lap.samples.len() >= 100, "kept the whole lap, got {}", lap.samples.len());
        assert_eq!(lap.kind, LapKind::Timed);
        assert_eq!(lap.sector_ms.len(), 3);
        // The frames after the line start the next lap.
        assert_eq!(rec.buffered(), 4);
    }

    /// The opposite order: counter first, then the timer resets.
    #[test]
    fn counter_moves_before_timer() {
        let mut rec = Recorder::default();
        drive(&mut rec, 0, 30_000, 0.5);
        for i in 0..100 {
            let (p, g) = frame(1, 98_000 * i / 100, i as f32 / 100.0, 0, 0, 0);
            rec.on_frame(&Frame::new(&p, &g));
        }
        let (p, g) = frame(2, 98_100, 0.999, 0, 0, 98_152);
        let lap = rec.on_frame(&Frame::new(&p, &g)).expect("lap");
        assert!(lap.samples.len() >= 100);
        let (p, g) = frame(2, 20, 0.001, 0, 0, 98_152);
        rec.on_frame(&Frame::new(&p, &g));
        assert_eq!(rec.buffered(), 1, "stale pre-reset frame dropped, new lap starts clean");
    }

    /// A reset to the pits near the line is not a lap.
    #[test]
    fn reset_near_line_without_counter_is_not_a_lap() {
        let mut rec = Recorder::default();
        for i in 0..50 {
            let (p, g) = frame(3, 1000 * i, 0.5 + i as f32 / 100.0, 1, 0, 0);
            rec.on_frame(&Frame::new(&p, &g));
        }
        let (p, g) = frame(3, 10, 0.99, 0, 0, 0);
        rec.on_frame(&Frame::new(&p, &g));
        for i in 0..(PENDING_FRAMES + 5) {
            let (p, g) = frame(3, 20 + i as i32 * 8, 0.99, 0, 0, 0);
            assert!(rec.on_frame(&Frame::new(&p, &g)).is_none());
        }
        assert!(rec.pending.is_none());
    }

    /// ACC/EVO: the game's own lap-valid flag invalidates the lap, and only that lap.
    #[test]
    fn game_invalid_flag_marks_lap_invalid() {
        let mut rec = Recorder::default();
        drive(&mut rec, 0, 30_000, 0.5);
        let mut lap = None;
        for i in 0..100 {
            let (p, mut g) = frame(1, 90_000 * i / 100, i as f32 / 100.0, 0, 0, 0);
            g.lap_valid = Some(!(40..45).contains(&i));
            lap = lap.or(rec.on_frame(&Frame::new(&p, &g)));
        }
        let (p, mut g) = frame(2, 10, 0.001, 0, 0, 90_000);
        g.lap_valid = Some(true);
        let lap = lap.or(rec.on_frame(&Frame::new(&p, &g))).expect("lap");
        assert_eq!(lap.invalid_reason.as_deref(), Some("invalid (game)"));
        let next = drive(&mut rec, 2, 90_000, 0.0).expect("next lap");
        assert!(next.valid);
    }

    /// EVO has no sector index: no made-up whole-lap "sector".
    #[test]
    fn no_sector_index_means_no_splits() {
        let mut rec = Recorder::default();
        let mut lap = None;
        for i in 0..100 {
            let (p, mut g) = frame(1, 60_000 * i / 100, i as f32 / 100.0, 0, 0, 0);
            g.no_sectors = true;
            lap = lap.or(rec.on_frame(&Frame::new(&p, &g)));
        }
        let (p, mut g) = frame(2, 10, 0.001, 0, 0, 60_000);
        g.no_sectors = true;
        let lap = lap.or(rec.on_frame(&Frame::new(&p, &g))).expect("lap");
        assert_eq!(lap.lap_ms, 60_000);
        assert!(lap.sector_ms.is_empty());
    }

    /// The server started mid-lap: the timer was already running, so the lap is
    /// partial, not an out lap; the next lap is a normal timed lap.
    #[test]
    fn recording_started_mid_lap_is_partial() {
        let mut rec = Recorder::default();
        let mut lap = None;
        for i in 0..100 {
            let pos = 0.17 + 0.83 * i as f32 / 100.0;
            let (p, g) = frame(4, 10_300 + 500 * i, pos, ((pos * 3.0) as i32).min(2), 20_000, 0);
            lap = lap.or(rec.on_frame(&Frame::new(&p, &g)));
        }
        let (p, g) = frame(5, 10, 0.001, 0, 20_000, 60_300);
        let lap = lap.or(rec.on_frame(&Frame::new(&p, &g))).expect("partial lap");
        assert_eq!(lap.kind, LapKind::Partial);
        assert_eq!(lap.kind.as_str(), "partial");
        assert!(!lap.valid);
        assert_eq!(lap.invalid_reason.as_deref(), Some("recording started mid-lap"));
        let next = drive(&mut rec, 5, 60_000, 0.0).expect("timed lap");
        assert_eq!(next.kind, LapKind::Timed);
        assert!(next.valid);
    }

    /// Back from a menu or replay mid-lap with the timer running: also partial.
    #[test]
    fn back_from_menu_mid_lap_is_partial() {
        let mut rec = Recorder::default();
        drive(&mut rec, 0, 30_000, 0.5);
        for i in 0..30 {
            let (p, g) = frame(1, 300 * i, i as f32 / 100.0, 0, 0, 0);
            rec.on_frame(&Frame::new(&p, &g));
        }
        let (p, mut g) = frame(1, 9_000, 0.3, 0, 0, 0);
        g.status = 1; // replay
        rec.on_frame(&Frame::new(&p, &g));
        // Back live with the timer at 0 (a new session): an out lap.
        let lap = drive(&mut rec, 1, 30_000, 0.4);
        assert!(lap.is_some_and(|l| l.kind == LapKind::OutLap));
        // Back live with the timer still running: partial.
        let mut rec = Recorder::default();
        let (p, mut g) = frame(1, 9_000, 0.3, 0, 0, 0);
        g.status = 0;
        rec.on_frame(&Frame::new(&p, &g));
        let mut lap = None;
        for i in 0..60 {
            let (p, g) = frame(1, 9_100 + 500 * i, 0.3 + 0.7 * i as f32 / 60.0, 0, 0, 0);
            lap = lap.or(rec.on_frame(&Frame::new(&p, &g)));
        }
        let (p, g) = frame(2, 10, 0.001, 0, 0, 39_000);
        let lap = lap.or(rec.on_frame(&Frame::new(&p, &g))).expect("lap");
        assert_eq!(lap.kind, LapKind::Partial);
    }

    /// A real out lap (pit exit, timer from 0 mid-track) stays an out lap.
    #[test]
    fn pit_exit_with_timer_at_zero_is_an_out_lap() {
        let mut rec = Recorder::default();
        let lap = drive(&mut rec, 0, 40_000, 0.8).expect("lap");
        assert_eq!(lap.kind, LapKind::OutLap);
        assert_eq!(lap.invalid_reason.as_deref(), Some("out lap"));
        // A reset to the pits mid-session (not a fresh start) with the timer running is still an out lap.
        let mut rec = Recorder::default();
        drive(&mut rec, 0, 30_000, 0.5);
        for i in 0..50 {
            let (p, g) = frame(1, 400 * i, i as f32 / 100.0, 0, 0, 0);
            rec.on_frame(&Frame::new(&p, &g));
        }
        let mut lap = None;
        for i in 0..50 {
            // Timer jumped back (reset to pits) but restarts above the 1.5 s line-start window.
            let (p, g) = frame(1, 2_000 + 400 * i, 0.5 + i as f32 / 100.0, 0, 0, 0);
            lap = lap.or(rec.on_frame(&Frame::new(&p, &g)));
        }
        let (p, g) = frame(2, 10, 0.001, 0, 0, 22_000);
        let lap = lap.or(rec.on_frame(&Frame::new(&p, &g))).expect("lap");
        assert_eq!(lap.kind, LapKind::OutLap);
    }

    fn tyre_frame(laps: i32, t: i32, pos: f32, last: i32, k: f32) -> Frame {
        let (mut p, g) = frame(laps, t, pos, 0, 0, last);
        p.tyre_psi = [26.0 + k, 26.5 + k, 25.0 + k, 25.5 + k];
        p.tyre_core_c = [70.0 + 10.0 * k, 71.0, 72.0, 73.0];
        p.tyre_wear = [100.0 - k * 0.1, 99.9, 99.8, 99.7];
        p.brake_temp_c = [300.0 + 200.0 * (k * 3.0).sin().abs(), 250.0, 200.0, 150.0];
        Frame::new(&p, &g)
    }

    /// Start, end and max per wheel, kept with the right lap through AC's
    /// timer-before-counter order at the line.
    #[test]
    fn tyre_summary_accumulates_per_lap() {
        let mut rec = Recorder::default();
        let mut lap = None;
        for i in 0..100 {
            let k = i as f32 / 99.0; // 0 → 1 over the lap
            lap = lap.or(rec.on_frame(&tyre_frame(1, 60_000 * i / 100, i as f32 / 100.0, 0, k)));
        }
        // Timer resets first (next lap's frames at k = 5), then the counter moves.
        for t in [8, 16] {
            assert!(rec.on_frame(&tyre_frame(1, t, 0.999, 0, 5.0)).is_none());
        }
        let lap = lap.or(rec.on_frame(&tyre_frame(2, 24, 0.001, 60_000, 5.0))).expect("lap");
        let ty = lap.tyres.expect("tyre summary");
        let psi = ty.psi.unwrap();
        assert_eq!(psi.start, [26.0, 26.5, 25.0, 25.5]);
        assert_eq!(psi.end, [27.0, 27.5, 26.0, 26.5]);
        assert_eq!(psi.max, [27.0, 27.5, 26.0, 26.5], "the next lap's frames do not leak in");
        let core = ty.core_c.unwrap();
        assert_eq!((core.start[0], core.end[0], core.max[0]), (70.0, 80.0, 80.0));
        assert!((ty.wear_end.unwrap()[0] - 99.9).abs() < 1e-4);
        let bmax = ty.brake_max_c.unwrap()[0];
        assert!(bmax > 490.0 && bmax <= 500.0, "{bmax}");
        // The next lap starts from the frames after the line.
        let mut next = None;
        for i in 0..100 {
            next = next.or(rec.on_frame(&tyre_frame(2, 60_000 * i / 100 + 100, i as f32 / 100.0, 0, 5.0)));
        }
        let next = next.or(rec.on_frame(&tyre_frame(3, 10, 0.001, 60_100, 5.0))).expect("next lap");
        assert_eq!(next.tyres.unwrap().psi.unwrap().start, [31.0, 31.5, 30.0, 30.5]);
    }

    /// A game that reports no tyre data gives no summary.
    #[test]
    fn no_tyre_data_no_summary() {
        let mut rec = Recorder::default();
        let lap = drive(&mut rec, 0, 30_000, 0.0).expect("lap");
        assert!(lap.tyres.is_none());
    }

    #[test]
    fn old_uncompressed_blobs_still_decode() {
        let s = Sample { speed_kmh: 123.0, ..Default::default() };
        let raw: Vec<u8> = s.values().iter().flat_map(|v| v.to_le_bytes()).collect();
        assert_eq!(decode_columns(&raw)[2], vec![123.0]);
    }

    #[test]
    fn compression_halves_a_real_lap_or_better() {
        let samples: Vec<Sample> = (0..7000)
            .map(|i| Sample { t_ms: i as f32 * 8.5, pos: i as f32 / 7000.0, speed_kmh: 100.0 + (i as f32 / 50.0).sin() * 50.0, gear: 3.0, rpm: 6000.0, ..Default::default() })
            .collect();
        let blob = encode_samples(&samples);
        assert!(blob.len() < 7000 * 48 / 2, "{} bytes", blob.len());
        assert_eq!(decode_columns(&blob)[0].len(), 7000);
    }

    #[test]
    fn blob_round_trip() {
        let s = Sample { t_ms: 1.0, pos: 0.5, speed_kmh: 200.0, gear: 4.0, x: -3.0, ..Default::default() };
        let cols = decode_columns(&encode_samples(&[s, s]));
        assert_eq!(cols.len(), FIELDS.len());
        assert_eq!(cols[2], vec![200.0, 200.0]);
        assert_eq!(cols[8], vec![-3.0, -3.0]);
    }

    /// A front-left lock-up mid-lap ends up in the finished lap and in the
    /// engineer's copy; a lap without wheel speeds has no events at all.
    #[test]
    fn lock_up_is_kept_with_its_lap() {
        let mut rec = Recorder::default();
        let lap_ms = 60_000;
        let mut out = None;
        for i in 0..600 {
            let t = lap_ms * i / 600;
            let pos = i as f32 / 600.0;
            let (mut p, g) = frame(1, t, pos, ((pos * 3.0) as i32).min(2), lap_ms / 3, 0);
            p.speed_kmh = 150.0;
            p.wheel_omega = [150.0 / 3.6 / 0.33; 4];
            if (300..330).contains(&i) {
                p.brake = 0.9;
                p.wheel_omega[0] = 2.0;
            }
            out = out.or(rec.on_frame(&Frame::new(&p, &g)));
        }
        assert!(out.is_none());
        let (p, g) = frame(2, 10, 0.001, 0, lap_ms / 3, lap_ms);
        let lap = rec.on_frame(&Frame::new(&p, &g)).expect("lap");
        let ev = lap.events.expect("wheel speeds were sent");
        assert_eq!(ev.len(), 1, "{ev:?}");
        assert_eq!((ev[0].wheel, ev[0].kind), (0, lockups::Kind::Lock));
        assert!((ev[0].pos - 0.5).abs() < 0.01);
        assert_eq!(rec.wheels.as_ref().unwrap().events.len(), 1);

        let mut plain = Recorder::default();
        let l = drive(&mut plain, 1, 60_000, 0.0).unwrap();
        assert!(l.events.is_none());
    }
}
