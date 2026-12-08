//! Night training: restart the session inside AC instead of relaunching it (#357).
//!
//! Asked for on 2026-12-06, watching the night loop: "something faster could be to
//! respawn instead of reloading the whole game". Each episode then was ~15 s of
//! driving and ~45 s of quitting AC and starting it again through Steam and CM.
//!
//! After an off, a spin or a missed launch (the policy's or the launch's own
//! stop, telemetry still fine) the loop (mlnight.rs) now:
//!
//! 1. presses **Restart session** through the laptrace virtual pad: the right
//!    stick's click ([`BUTTON_RTHUMB`]), which the RL controls preset binds to
//!    CSP's `__CM_RESET_SESSION` hotkey (acrl.rs, `XBOXBUTTON=RTHUMB_PRESS`);
//! 2. waits for the car back where the Hotlap put it after AC's start (the
//!    spawn, from telemetry): within [`NEAR_M`], under [`STILL_KMH`] — and
//!    either it was away from there when the button went down, or
//!    [`SETTLE_MS`] have passed (a launch that never left the spot);
//! 3. arms the driver again (the launch onto the line, as after a start).
//!
//! It relaunches AC as before instead when: the car is not back within
//! [`WAIT_MS`] (and after [`FAILS_OFF`] such misses in a row, or an in-game
//! restart whose car then never moved, in-game restarts are off for the rest
//! of the night); the episode ended on lost telemetry, a failed start or no
//! take-over; no spawn is known; and every `relaunch_every` in-game restarts
//! (setting), to clear whatever drifts in a long-running AC.
//!
//! Each episode row says how its start was reached ([`Reset`]) and how long
//! that took (`reset_ms`: from the previous episode's end to the arm).

use serde::{Deserialize, Serialize};
use std::time::Duration;

/// The pad daemon's button bit for the right stick's click (drive.py PAD_BUTTONS: BTN_THUMBR).
pub const BUTTON_RTHUMB: u32 = 512;
/// How long the button is held.
pub const PRESS_MS: u64 = 200;
/// The car must be back at the spawn within this, else AC is relaunched.
pub const WAIT_MS: u64 = 15_000;
/// "Back at the spawn": this close to where the Hotlap put it (m)...
pub const NEAR_M: f64 = 5.0;
/// ...and standing (km/h).
pub const STILL_KMH: f64 = 2.0;
/// Away from the spawn when pressed: farther than this (m). Otherwise wait SETTLE_MS before believing it.
pub const AWAY_M: f64 = 15.0;
pub const SETTLE_MS: u64 = 3_000;
/// In-game restarts that did not bring the car back, in a row, before they are off for the night.
pub const FAILS_OFF: u32 = 2;

/// How an episode's start was reached.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Reset {
    /// AC started (the night's first start, or after learning).
    Launch,
    /// AC quit and started again (lost telemetry, a failed start, in-game restarts off or impossible).
    Relaunch,
    /// AC relaunched because the in-game restart did not bring the car back.
    Fallback,
    /// AC relaunched after `relaunch_every` in-game restarts.
    Scheduled,
    /// The session restarted in AC through the pad.
    InGame,
    /// Session time was up: armed again where the car stood.
    DriveOn,
}

impl Reset {
    pub fn key(self) -> &'static str {
        match self {
            Reset::Launch => "launch",
            Reset::Relaunch => "relaunch",
            Reset::Fallback => "fallback",
            Reset::Scheduled => "scheduled",
            Reset::InGame => "in_game",
            Reset::DriveOn => "drive_on",
        }
    }

    pub fn from_key(k: &str) -> Option<Reset> {
        [Reset::Launch, Reset::Relaunch, Reset::Fallback, Reset::Scheduled, Reset::InGame, Reset::DriveOn].into_iter().find(|r| r.key() == k)
    }

    /// AC was (re)started for it: the car stands at the Hotlap spawn.
    pub fn fresh_ac(self) -> bool {
        matches!(self, Reset::Launch | Reset::Relaunch | Reset::Fallback | Reset::Scheduled)
    }
}

/// The player's car now, from telemetry: AC world x/z (m) and speed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CarNow {
    pub x: f64,
    pub z: f64,
    pub kmh: f64,
}

impl CarNow {
    pub fn dist(&self, p: (f64, f64)) -> f64 {
        ((self.x - p.0).powi(2) + (self.z - p.1).powi(2)).sqrt()
    }
}

/// Is the car back at the spawn after the press? `away`: it was more than
/// AWAY_M from it when the button went down; `since_ms`: time since then.
pub fn back_at_start(spawn: (f64, f64), car: &CarNow, away: bool, since_ms: u64) -> bool {
    car.dist(spawn) <= NEAR_M && car.kmh < STILL_KMH && (away || since_ms >= SETTLE_MS)
}

/// A spawn worth remembering: the car standing right after AC's start.
pub fn spawn_of(car: Option<CarNow>) -> Option<(f64, f64)> {
    car.filter(|c| c.kmh < STILL_KMH && c.x.is_finite() && c.z.is_finite() && (c.x, c.z) != (0.0, 0.0)).map(|c| (c.x, c.z))
}

/// Why the next start cannot be an in-game restart (and how AC is restarted
/// instead), or None: restart in AC.
pub fn relaunch_instead(enabled: bool, off_tonight: bool, end: crate::mlnight::End, spawn: bool, since_launch: u32, relaunch_every: u32) -> Option<Reset> {
    use crate::mlnight::End;
    if !enabled || off_tonight || !spawn || !matches!(end, End::OffTrack | End::PitExit | End::Other | End::Time) {
        return Some(Reset::Relaunch);
    }
    if relaunch_every > 0 && since_launch >= relaunch_every {
        return Some(Reset::Scheduled);
    }
    None
}

/// The pad daemon (drive.py `drive pad`) on localhost.
pub const PAD_ADDR: &str = "127.0.0.1:8429";

/// The daemon's messages for one press of `mask`: held, then released.
pub fn press_messages(mask: u32) -> (String, String) {
    (format!("[0.0,0.0,0.0,{mask}]"), "[0.0,0.0,0.0]".to_string())
}

/// Press `mask` on the virtual pad: held PRESS_MS (repeated every 50 ms: the
/// daemon releases anything not refreshed within 250 ms), then released.
pub fn press(mask: u32) -> Result<(), String> {
    let sock = std::net::UdpSocket::bind("127.0.0.1:0").map_err(|e| format!("pad press: {e}"))?;
    let (down, up) = press_messages(mask);
    let steps = PRESS_MS / 50;
    for _ in 0..steps.max(1) {
        sock.send_to(down.as_bytes(), PAD_ADDR).map_err(|e| format!("pad press: {e}"))?;
        std::thread::sleep(Duration::from_millis(50));
    }
    for _ in 0..3 {
        sock.send_to(up.as_bytes(), PAD_ADDR).map_err(|e| format!("pad release: {e}"))?;
        std::thread::sleep(Duration::from_millis(20));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mlnight::End;

    const SPAWN: (f64, f64) = (-310.4, 122.9);

    fn car(x: f64, z: f64, kmh: f64) -> CarNow {
        CarNow { x, z, kmh }
    }

    #[test]
    fn back_at_the_spawn_standing() {
        assert!(back_at_start(SPAWN, &car(-309.0, 124.0, 0.3), true, 400));
        assert!(!back_at_start(SPAWN, &car(-309.0, 124.0, 12.0), true, 400), "still rolling");
        assert!(!back_at_start(SPAWN, &car(-250.0, 160.0, 0.0), true, 9_000), "still off where it stopped");
        // pressed next to the spawn (a launch that never left): wait before believing it
        assert!(!back_at_start(SPAWN, &car(-309.0, 124.0, 0.0), false, 1_000));
        assert!(back_at_start(SPAWN, &car(-309.0, 124.0, 0.0), false, SETTLE_MS));
    }

    #[test]
    fn a_spawn_is_a_standing_car_with_a_position() {
        assert_eq!(spawn_of(Some(car(-310.4, 122.9, 0.0))), Some(SPAWN));
        assert_eq!(spawn_of(Some(car(-310.4, 122.9, 30.0))), None);
        assert_eq!(spawn_of(Some(car(0.0, 0.0, 0.0))), None, "AC's page before the car is placed");
        assert_eq!(spawn_of(Some(car(f64::NAN, 1.0, 0.0))), None);
        assert_eq!(spawn_of(None), None);
    }

    #[test]
    fn which_ends_restart_in_ac() {
        for end in [End::OffTrack, End::PitExit, End::Other, End::Time] {
            assert_eq!(relaunch_instead(true, false, end, true, 0, 20), None, "{end:?}");
        }
        for end in [End::NoTelemetry, End::StartFailed, End::NoTakeOver, End::PadNotRead] {
            assert_eq!(relaunch_instead(true, false, end, true, 0, 20), Some(Reset::Relaunch), "{end:?}");
        }
        assert_eq!(relaunch_instead(false, false, End::OffTrack, true, 0, 20), Some(Reset::Relaunch), "turned off");
        assert_eq!(relaunch_instead(true, true, End::OffTrack, true, 0, 20), Some(Reset::Relaunch), "off for tonight");
        assert_eq!(relaunch_instead(true, false, End::OffTrack, false, 0, 20), Some(Reset::Relaunch), "no spawn known");
        assert_eq!(relaunch_instead(true, false, End::OffTrack, true, 19, 20), None);
        assert_eq!(relaunch_instead(true, false, End::OffTrack, true, 20, 20), Some(Reset::Scheduled));
        assert_eq!(relaunch_instead(true, false, End::OffTrack, true, 500, 0), None, "0 = never scheduled");
    }

    #[test]
    fn reset_keys_round_trip() {
        for r in [Reset::Launch, Reset::Relaunch, Reset::Fallback, Reset::Scheduled, Reset::InGame, Reset::DriveOn] {
            assert_eq!(Reset::from_key(r.key()), Some(r));
            assert_eq!(serde_json::to_string(&r).unwrap(), format!("\"{}\"", r.key()));
        }
        assert_eq!(Reset::from_key("x"), None);
        assert!(Reset::Fallback.fresh_ac() && !Reset::InGame.fresh_ac() && !Reset::DriveOn.fresh_ac());
    }

    /// The press is what drive.py's pad daemon reads (pad_message): held, then all at rest.
    #[test]
    fn press_messages_are_pad_messages() {
        let (down, up) = press_messages(BUTTON_RTHUMB);
        let d: Vec<f64> = serde_json::from_str(&down).unwrap();
        assert_eq!(d, [0.0, 0.0, 0.0, 512.0]);
        let u: Vec<f64> = serde_json::from_str(&up).unwrap();
        assert_eq!(u, [0.0, 0.0, 0.0]);
    }
}
