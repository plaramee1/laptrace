//! Audio devices (#263): the shakers' output and the push-to-talk microphone.
//!
//! Linux (`audio_unix.rs`) is what laptrace always did: `pactl` lists the
//! devices, `pw-cat` plays to one sink by name, `parec` records. Windows
//! (`audio_windows.rs`) uses WASAPI through cpal: devices are named by their
//! WASAPI endpoint id, which stays the same across restarts, so the saved
//! shaker device and microphone keep working.
//!
//! The pure parts both need or test (the blocking sample queue that paces the
//! synthesizer, channel spreading, resampling, 16-bit conversion) are here so
//! they run in the Linux tests too.

use serde::Serialize;
use std::collections::VecDeque;
use std::sync::{Condvar, Mutex};
use std::time::Duration;

#[cfg(unix)]
use super::audio_unix as imp;
#[cfg(windows)]
use super::audio_windows as imp;

/// An output device.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Sink {
    /// PipeWire sink name (Linux), WASAPI endpoint id (Windows).
    pub name: String,
    pub description: String,
    pub channels: usize,
}

/// An input device (microphone).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Source {
    /// PipeWire source name (Linux), WASAPI endpoint id (Windows).
    pub name: String,
    pub label: String,
}

/// What answers for audio, for health messages: "PipeWire (pactl)", "Windows audio (WASAPI)".
pub const BACKEND: &str = imp::BACKEND;

pub fn list_sinks() -> Result<Vec<Sink>, String> {
    imp::list_sinks()
}

/// The inputs (monitors left out) and the default input's name ("" when none).
pub fn sources() -> (Vec<Source>, String) {
    imp::sources()
}

/// Interleaved f32 playback to one device, never the default as a fallback.
pub struct Playback {
    inner: imp::Playback,
    pub sink: Sink,
}

impl Playback {
    /// `device` by name, `channels` interleaved at `rate` Hz.
    pub fn open(device: &str, channels: usize, rate: u32) -> Result<Playback, String> {
        let sinks = list_sinks()?;
        let Some(sink) = sinks.iter().find(|s| s.name == device).cloned() else {
            let names: Vec<&str> = sinks.iter().map(|s| s.description.as_str()).collect();
            return Err(format!("audio device {device} not found (available: {})", names.join(", ")));
        };
        if channels > sink.channels {
            return Err(format!("{} has {} channels, the settings use {channels}", sink.description, sink.channels));
        }
        Ok(Playback { inner: imp::Playback::open(&sink, channels, rate)?, sink })
    }

    /// Blocks until the device has room: this is what paces the synthesizer.
    pub fn write(&mut self, samples: &[f32]) -> std::io::Result<()> {
        self.inner.write(samples)
    }
}

/// A microphone recording into memory: 16-bit little-endian mono.
pub struct Capture {
    inner: imp::Capture,
    /// The input asked for; None = the default input.
    pub source: Option<String>,
}

impl Capture {
    pub fn start(source: Option<String>, rate: u32) -> std::io::Result<Capture> {
        Ok(Capture { inner: imp::Capture::start(source.as_deref(), rate)?, source })
    }

    /// Stop and return the PCM (s16le mono at the rate asked for).
    pub fn stop(self) -> Vec<u8> {
        self.inner.stop()
    }
}

// ------------------------------------------------------------------ pure helpers
// Used by the Windows side; tested on both.

/// A bounded sample queue between the synthesizer (which blocks in `push`
/// while it is full) and the device callback (which never blocks in `pop_into`).
#[cfg_attr(unix, allow(dead_code))]
pub struct Fifo {
    st: Mutex<FifoState>,
    cv: Condvar,
    cap: usize,
    stall: Duration,
}

#[cfg_attr(unix, allow(dead_code))]
struct FifoState {
    buf: VecDeque<f32>,
    error: Option<String>,
}

#[cfg_attr(unix, allow(dead_code))]
impl Fifo {
    /// Holds at most `cap` samples (one push larger than that is let in when
    /// empty); `push` gives up when nothing drained for `stall`.
    pub fn new(cap: usize, stall: Duration) -> Fifo {
        Fifo { st: Mutex::new(FifoState { buf: VecDeque::with_capacity(cap * 2), error: None }), cv: Condvar::new(), cap, stall }
    }

    pub fn push(&self, samples: &[f32]) -> Result<(), String> {
        let mut st = self.st.lock().unwrap();
        loop {
            if let Some(e) = &st.error {
                return Err(e.clone());
            }
            if st.buf.is_empty() || st.buf.len() + samples.len() <= self.cap {
                break;
            }
            let (g, t) = self.cv.wait_timeout(st, self.stall).unwrap();
            st = g;
            if t.timed_out() && !st.buf.is_empty() && st.buf.len() + samples.len() > self.cap && st.error.is_none() {
                return Err("the audio device stopped taking samples".into());
            }
        }
        st.buf.extend(samples);
        Ok(())
    }

    /// Fills `out` from the queue, `silence` where it runs dry; returns how many were real.
    pub fn pop_into<T: Copy>(&self, out: &mut [T], silence: T, conv: impl Fn(f32) -> T) -> usize {
        let mut st = self.st.lock().unwrap();
        let n = st.buf.len().min(out.len());
        for (o, s) in out.iter_mut().zip(st.buf.drain(..n)) {
            *o = conv(s);
        }
        for o in &mut out[n..] {
            *o = silence;
        }
        drop(st);
        self.cv.notify_all();
        n
    }

    /// The device failed (unplugged): the next `push` returns `e`.
    pub fn fail(&self, e: String) {
        self.st.lock().unwrap().error.get_or_insert(e);
        self.cv.notify_all();
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.st.lock().unwrap().buf.len()
    }
}

/// `src` has `n` interleaved channels; append it to `out` with `d` (>= n)
/// channels, ours first and the device's extra ones silent.
#[cfg_attr(unix, allow(dead_code))]
pub fn spread(src: &[f32], n: usize, d: usize, out: &mut Vec<f32>) {
    if n == 0 {
        return;
    }
    for frame in src.chunks_exact(n) {
        out.extend_from_slice(frame);
        out.extend(std::iter::repeat_n(0.0, d.saturating_sub(n)));
    }
}

/// Streaming linear resampler for interleaved frames (used only when a device
/// refuses the synthesizer's rate).
#[cfg_attr(unix, allow(dead_code))]
pub struct Linear {
    ch: usize,
    /// Input frames per output frame.
    step: f64,
    /// Position of the next output frame, counted from `prev`.
    pos: f64,
    prev: Vec<f32>,
}

#[cfg_attr(unix, allow(dead_code))]
impl Linear {
    pub fn new(ch: usize, from: u32, to: u32) -> Linear {
        Linear { ch, step: from as f64 / to as f64, pos: 0.0, prev: vec![0.0; ch] }
    }

    pub fn process(&mut self, input: &[f32], out: &mut Vec<f32>) {
        let ch = self.ch;
        let n = input.len() / ch;
        if n == 0 {
            return;
        }
        // Frame 0 is the previous chunk's last frame, 1..=n this chunk's.
        let frame = |i: usize| if i == 0 { &self.prev[..] } else { &input[(i - 1) * ch..i * ch] };
        while self.pos < n as f64 {
            let i = self.pos as usize;
            let f = (self.pos - i as f64) as f32;
            let (a, b) = (frame(i), frame(i + 1));
            out.extend(a.iter().zip(b).map(|(a, b)| a + (b - a) * f));
            self.pos += self.step;
        }
        self.pos -= n as f64;
        self.prev.copy_from_slice(&input[(n - 1) * ch..]);
    }
}

/// Interleaved `ch` channels → mono (the average).
#[cfg_attr(unix, allow(dead_code))]
pub fn downmix(src: &[f32], ch: usize, out: &mut Vec<f32>) {
    let ch = ch.max(1);
    out.extend(src.chunks_exact(ch).map(|f| f.iter().sum::<f32>() / ch as f32));
}

/// A whole mono recording from `from` Hz to `to` Hz: down by averaging each
/// output sample's span (a box filter, enough for speech), up by interpolating.
#[cfg_attr(unix, allow(dead_code))]
pub fn convert_rate(src: &[f32], from: u32, to: u32) -> Vec<f32> {
    if from == to || src.is_empty() {
        return src.to_vec();
    }
    let len = (src.len() as u64 * to as u64 / from as u64) as usize;
    let r = from as f64 / to as f64;
    (0..len)
        .map(|k| {
            if from > to {
                let a = (k as f64 * r) as usize;
                let b = (((k + 1) as f64 * r) as usize).clamp(a + 1, src.len());
                src[a..b].iter().sum::<f32>() / (b - a) as f32
            } else {
                let p = k as f64 * r;
                let i = p as usize;
                let f = (p - i as f64) as f32;
                let a = src[i];
                let b = *src.get(i + 1).unwrap_or(&a);
                a + (b - a) * f
            }
        })
        .collect()
}

/// f32 → s16le bytes, clipped.
#[cfg_attr(unix, allow(dead_code))]
pub fn to_s16le(src: &[f32]) -> Vec<u8> {
    src.iter().flat_map(|s| ((s.clamp(-1.0, 1.0) * 32767.0).round() as i16).to_le_bytes()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn fifo_paces_and_fills_silence() {
        let q = Arc::new(Fifo::new(8, Duration::from_secs(2)));
        q.push(&[1.0; 6]).unwrap();
        // A second push of 6 does not fit: it waits for the consumer.
        let q2 = q.clone();
        let t = std::thread::spawn(move || q2.push(&[2.0; 6]));
        std::thread::sleep(Duration::from_millis(50));
        assert!(!t.is_finished(), "blocked while full");
        let mut out = [0.0f32; 4];
        assert_eq!(q.pop_into(&mut out, 0.0, |s| s), 4);
        assert_eq!(out, [1.0; 4]);
        t.join().unwrap().unwrap();
        assert_eq!(q.len(), 8);
        let mut out = [9i16; 10];
        assert_eq!(q.pop_into(&mut out, 0, |s| s as i16), 8);
        assert_eq!(out, [1, 1, 2, 2, 2, 2, 2, 2, 0, 0], "silence after it runs dry");
        // Larger than the cap: let in when empty.
        q.push(&[3.0; 20]).unwrap();
        assert_eq!(q.len(), 20);
    }

    #[test]
    fn fifo_reports_a_dead_device() {
        let q = Fifo::new(4, Duration::from_millis(30));
        q.push(&[0.0; 4]).unwrap();
        assert!(q.push(&[0.0; 4]).unwrap_err().contains("stopped taking"), "nobody drains");
        q.fail("device unplugged".into());
        q.fail("later error".into());
        assert_eq!(q.push(&[0.0]).unwrap_err(), "device unplugged");
    }

    #[test]
    fn spreads_into_wider_devices() {
        let mut out = Vec::new();
        spread(&[1.0, 2.0, 3.0, 4.0], 2, 4, &mut out);
        assert_eq!(out, [1.0, 2.0, 0.0, 0.0, 3.0, 4.0, 0.0, 0.0]);
        out.clear();
        spread(&[1.0, 2.0], 2, 2, &mut out);
        assert_eq!(out, [1.0, 2.0]);
    }

    #[test]
    fn linear_resampler_streams() {
        // Same rate: the input, one frame late (the first is the silent "previous").
        let mut r = Linear::new(1, 48_000, 48_000);
        let mut out = Vec::new();
        r.process(&[1.0, 2.0, 3.0], &mut out);
        r.process(&[4.0, 5.0], &mut out);
        assert_eq!(out, [0.0, 1.0, 2.0, 3.0, 4.0]);
        // 48 → 44.1 kHz in uneven chunks: the right count, a ramp stays a ramp.
        let mut r = Linear::new(2, 48_000, 44_100);
        let mut out = Vec::new();
        let ramp: Vec<f32> = (0..4800).flat_map(|i| [i as f32, -(i as f32)]).collect();
        for c in ramp.chunks(2 * 333) {
            r.process(c, &mut out);
        }
        assert!((out.len() / 2).abs_diff(4410) <= 1, "{}", out.len() / 2);
        for f in out.chunks(2).skip(2).collect::<Vec<_>>().windows(2) {
            let d = f[1][0] - f[0][0];
            assert!((d - 48.0 / 44.1).abs() < 1e-3, "step {d}");
            assert_eq!(f[0][0], -f[0][1]);
        }
    }

    #[test]
    fn mic_to_16k_mono() {
        let mut m = Vec::new();
        downmix(&[1.0, 0.0, 0.5, 0.5], 2, &mut m);
        assert_eq!(m, [0.5, 0.5]);
        // 48 kHz → 16 kHz: a third as many, DC stays DC.
        let d = convert_rate(&vec![0.25; 4800], 48_000, 16_000);
        assert_eq!(d.len(), 1600);
        assert!(d.iter().all(|v| (v - 0.25).abs() < 1e-6));
        // 44.1 kHz → 16 kHz.
        assert_eq!(convert_rate(&vec![0.0; 44_100], 44_100, 16_000).len(), 16_000);
        // 8 kHz → 16 kHz interpolates.
        assert_eq!(convert_rate(&[0.0, 1.0], 8_000, 16_000), [0.0, 0.5, 1.0, 1.0]);
        assert_eq!(to_s16le(&[0.0, 1.0, -2.0]), [0, 0, 0xff, 0x7f, 0x01, 0x80]);
    }
}
