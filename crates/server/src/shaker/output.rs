//! Audio out for the shakers, targeted at one device by name so they never
//! fall back to the default device (the headset): PipeWire's `pw-cat` on
//! Linux, WASAPI on Windows (crate::platform::audio).
//!
//! The blocking write paces the synthesizer and caps the latency.

use super::synth::RATE;
use crate::platform::audio::Playback;
pub use crate::platform::audio::{list_sinks, Sink};

pub struct Output {
    play: Playback,
    pub sink: Sink,
    pub channels: usize,
}

impl Output {
    pub fn open(device: &str, channels: usize) -> Result<Output, String> {
        let play = Playback::open(device, channels, RATE)?;
        Ok(Output { sink: play.sink.clone(), channels, play })
    }

    /// Blocks until the device has room: this is what paces the synthesizer.
    pub fn write(&mut self, samples: &[f32]) -> std::io::Result<()> {
        self.play.write(samples)
    }
}
