//! Windows audio: WASAPI (shared mode) through cpal.
//!
//! Devices are named by their WASAPI endpoint id (cpal's `DeviceId`), which
//! survives restarts and replugging, and described by their friendly name
//! ("Speakers (USB Audio Device)").
//!
//! Shakers: a stream on the chosen endpoint with the device's own channel
//! count (ours first, the rest silent) at the synthesizer's rate (WASAPI's
//! converter adapts it; if the device refuses, we resample ourselves). The
//! callback drains a small queue (`Fifo`, ~21 ms) that the synthesizer's
//! `write` blocks on, which paces it like the PipeWire pipe does on Linux.
//!
//! Push-to-talk: the microphone's own format, mixed down to mono and
//! converted to 16-bit at the rate asked for when the recording stops.
//!
//! cpal streams are kept on a thread of their own (they are not `Send` on
//! every platform); dropping the handle ends that thread and the stream.

use super::audio::{convert_rate, downmix, spread, to_s16le, Fifo, Linear, Sink, Source};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{BufferSize, Device, FromSample, SampleFormat, SizedSample, StreamConfig};
use std::str::FromStr;
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

pub const BACKEND: &str = "Windows audio (WASAPI)";

/// Device frames the playback queue holds: 1024 at 48 kHz is ~21 ms.
const QUEUE_FRAMES: usize = 1024;

/// Enumerates the audio endpoints once, before anything else in the process
/// uses WASAPI or winmm's joysticks. Under Wine (11.20) the first
/// endpoint enumeration and the first joystick poll hang when they run at the
/// same time; once either has run, they mix freely. The joystick reader
/// (input_windows) calls this too, so whichever comes first waits for it.
pub fn warm_up() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let host = cpal::default_host();
        let _ = host.output_devices().map(Iterator::count);
        let _ = host.input_devices().map(Iterator::count);
    });
}

fn id_of(d: &Device) -> Option<String> {
    d.id().ok().map(|i| i.to_string())
}

fn label_of(d: &Device) -> String {
    d.description().map(|x| x.name().to_string()).unwrap_or_else(|_| id_of(d).unwrap_or_default())
}

pub fn list_sinks() -> Result<Vec<Sink>, String> {
    warm_up();
    let host = cpal::default_host();
    let devs = host.output_devices().map_err(|e| format!("cannot list audio outputs: {e}"))?;
    Ok(devs
        .filter_map(|d| {
            let channels = d.default_output_config().ok()?.channels() as usize;
            Some(Sink { name: id_of(&d)?, description: label_of(&d), channels })
        })
        .collect())
}

pub fn sources() -> (Vec<Source>, String) {
    warm_up();
    let host = cpal::default_host();
    let list = host
        .input_devices()
        // Monitors of outputs are not microphones (Wine lists them; so does Linux, which drops them too).
        .map(|it| it.filter_map(|d| Some(Source { name: id_of(&d)?, label: label_of(&d) })).filter(|s| !s.label.contains("Monitor of ")).collect())
        .unwrap_or_default();
    let default = host.default_input_device().and_then(|d| id_of(&d)).unwrap_or_default();
    (list, default)
}

fn find(id: &str, input: bool) -> Option<Device> {
    warm_up();
    let host = cpal::default_host();
    if let Ok(did) = cpal::DeviceId::from_str(id) {
        if let Some(d) = host.device_by_id(&did) {
            return Some(d);
        }
    }
    let mut it: Box<dyn Iterator<Item = Device>> = if input {
        Box::new(host.input_devices().ok()?)
    } else {
        Box::new(host.output_devices().ok()?)
    };
    it.find(|d| id_of(d).as_deref() == Some(id))
}

/// Runs `make` on a thread of its own, keeps what it returns (the stream)
/// alive there until `stop` is dropped or sent to, and hands back `make`'s
/// result.
fn hold<T: Send + 'static>(
    name: &str,
    make: impl FnOnce() -> Result<(cpal::Stream, T), String> + Send + 'static,
) -> Result<(T, mpsc::Sender<()>, JoinHandle<()>), String> {
    let (ready_tx, ready_rx) = mpsc::sync_channel::<Result<T, String>>(1);
    let (stop_tx, stop_rx) = mpsc::channel::<()>();
    let th = std::thread::Builder::new()
        .name(name.into())
        .spawn(move || match make() {
            Ok((stream, v)) => {
                if let Err(e) = stream.play() {
                    let _ = ready_tx.send(Err(format!("cannot start the audio stream: {e}")));
                    return;
                }
                let _ = ready_tx.send(Ok(v));
                let _ = stop_rx.recv();
                drop(stream);
            }
            Err(e) => {
                let _ = ready_tx.send(Err(e));
            }
        })
        .map_err(|e| e.to_string())?;
    match ready_rx.recv_timeout(Duration::from_secs(5)) {
        Ok(Ok(v)) => Ok((v, stop_tx, th)),
        Ok(Err(e)) => {
            let _ = th.join();
            Err(e)
        }
        Err(_) => Err("the audio device did not start within 5 s".into()),
    }
}

// ------------------------------------------------------------------ playback

pub struct Playback {
    fifo: Arc<Fifo>,
    channels: usize,
    dev_channels: usize,
    resample: Option<Linear>,
    spread_buf: Vec<f32>,
    out_buf: Vec<f32>,
    stop: Option<mpsc::Sender<()>>,
    thread: Option<JoinHandle<()>>,
}

fn output_stream<T>(dev: &Device, cfg: StreamConfig, fifo: Arc<Fifo>) -> Result<cpal::Stream, String>
where
    T: SizedSample + FromSample<f32>,
{
    let on_err = {
        let fifo = fifo.clone();
        move |e: cpal::Error| fifo.fail(format!("audio device error: {e}"))
    };
    dev.build_output_stream::<T, _, _>(
        cfg,
        move |out: &mut [T], _| {
            fifo.pop_into(out, T::EQUILIBRIUM, T::from_sample);
        },
        on_err,
        None,
    )
    .map_err(|e| e.to_string())
}

fn build_output(dev: &Device, cfg: StreamConfig, fmt: SampleFormat, fifo: Arc<Fifo>) -> Result<cpal::Stream, String> {
    match fmt {
        SampleFormat::F32 => output_stream::<f32>(dev, cfg, fifo),
        SampleFormat::I16 => output_stream::<i16>(dev, cfg, fifo),
        SampleFormat::I32 => output_stream::<i32>(dev, cfg, fifo),
        SampleFormat::U16 => output_stream::<u16>(dev, cfg, fifo),
        other => Err(format!("unsupported sample format {other}")),
    }
}

impl Playback {
    pub fn open(sink: &Sink, channels: usize, rate: u32) -> Result<Playback, String> {
        let id = sink.name.clone();
        let desc = sink.description.clone();
        let dev_channels = sink.channels.max(channels);
        let fifo = Arc::new(Fifo::new(QUEUE_FRAMES * dev_channels, Duration::from_secs(1)));
        let f = fifo.clone();
        let (dev_rate, stop, thread) = hold("shaker-audio", move || {
            let dev = find(&id, false).ok_or_else(|| format!("audio device {desc} is gone"))?;
            let def = dev.default_output_config().map_err(|e| format!("{desc}: {e}"))?;
            let cfg = |r| StreamConfig { channels: dev_channels as u16, sample_rate: r, buffer_size: BufferSize::Default };
            // Our rate first (WASAPI converts); the device's own if it refuses.
            match build_output(&dev, cfg(rate), def.sample_format(), f.clone()) {
                Ok(s) => Ok((s, rate)),
                Err(first) => build_output(&dev, cfg(def.sample_rate()), def.sample_format(), f)
                    .map(|s| (s, def.sample_rate()))
                    .map_err(|e| format!("{desc}: {first}; at {} Hz: {e}", def.sample_rate())),
            }
        })?;
        let resample = (dev_rate != rate).then(|| Linear::new(dev_channels, rate, dev_rate));
        Ok(Playback { fifo, channels, dev_channels, resample, spread_buf: Vec::new(), out_buf: Vec::new(), stop: Some(stop), thread: Some(thread) })
    }

    /// Blocks until the device has room.
    pub fn write(&mut self, samples: &[f32]) -> std::io::Result<()> {
        self.spread_buf.clear();
        spread(samples, self.channels, self.dev_channels, &mut self.spread_buf);
        let buf = match &mut self.resample {
            Some(r) => {
                self.out_buf.clear();
                r.process(&self.spread_buf, &mut self.out_buf);
                &self.out_buf
            }
            None => &self.spread_buf,
        };
        self.fifo.push(buf).map_err(std::io::Error::other)
    }
}

impl Drop for Playback {
    fn drop(&mut self) {
        drop(self.stop.take());
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

// ------------------------------------------------------------------ capture

pub struct Capture {
    pcm: Arc<Mutex<Vec<f32>>>,
    dev_rate: u32,
    rate: u32,
    stop: Option<mpsc::Sender<()>>,
    thread: Option<JoinHandle<()>>,
}

fn input_stream<T>(dev: &Device, cfg: StreamConfig, pcm: Arc<Mutex<Vec<f32>>>) -> Result<cpal::Stream, String>
where
    T: SizedSample,
    f32: FromSample<T>,
{
    let ch = cfg.channels as usize;
    let mut tmp: Vec<f32> = Vec::new();
    dev.build_input_stream::<T, _, _>(
        cfg,
        move |data: &[T], _| {
            tmp.clear();
            tmp.extend(data.iter().map(|s| s.to_sample::<f32>()));
            downmix(&tmp, ch, &mut pcm.lock().unwrap());
        },
        |e| eprintln!("talk: microphone error: {e}"),
        None,
    )
    .map_err(|e| e.to_string())
}

impl Capture {
    pub fn start(source: Option<&str>, rate: u32) -> std::io::Result<Capture> {
        let pcm = Arc::new(Mutex::new(Vec::new()));
        let p = pcm.clone();
        let source = source.map(str::to_string);
        let (dev_rate, stop, thread) = hold("talk-mic", move || {
            let dev = match &source {
                Some(id) => find(id, true).ok_or_else(|| format!("microphone {id} not found"))?,
                None => {
                    warm_up();
                    cpal::default_host().default_input_device().ok_or("no microphone")?
                }
            };
            let def = dev.default_input_config().map_err(|e| format!("microphone: {e}"))?;
            let cfg = StreamConfig { channels: def.channels(), sample_rate: def.sample_rate(), buffer_size: BufferSize::Default };
            let s = match def.sample_format() {
                SampleFormat::F32 => input_stream::<f32>(&dev, cfg, p),
                SampleFormat::I16 => input_stream::<i16>(&dev, cfg, p),
                SampleFormat::I32 => input_stream::<i32>(&dev, cfg, p),
                SampleFormat::U16 => input_stream::<u16>(&dev, cfg, p),
                other => Err(format!("unsupported microphone format {other}")),
            }?;
            Ok((s, def.sample_rate()))
        })
        .map_err(std::io::Error::other)?;
        Ok(Capture { pcm, dev_rate, rate, stop: Some(stop), thread: Some(thread) })
    }

    pub fn stop(mut self) -> Vec<u8> {
        self.end();
        let mono = std::mem::take(&mut *self.pcm.lock().unwrap());
        to_s16le(&convert_rate(&mono, self.dev_rate, self.rate))
    }

    fn end(&mut self) {
        drop(self.stop.take());
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

impl Drop for Capture {
    fn drop(&mut self) {
        self.end();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Whatever the machine has (Wine on Linux shows the PipeWire devices; a
    /// Windows CI runner may have none): listing never panics and every
    /// device found can be looked up again by its id.
    #[test]
    fn lists_and_finds_devices() {
        let sinks = list_sinks().unwrap_or_default();
        eprintln!("outputs: {sinks:?}");
        for s in &sinks {
            assert!(s.channels > 0);
            assert!(find(&s.name, false).is_some(), "{} by id", s.name);
        }
        let (srcs, default) = sources();
        eprintln!("inputs: {srcs:?}, default {default:?}");
        for s in &srcs {
            assert!(find(&s.name, true).is_some(), "{} by id", s.name);
        }
        assert!(find("no-such-device", false).is_none());
    }

    /// Plays 0.3 s of silence to the first output, if there is one: the
    /// queue drains at about the device's pace.
    #[test]
    fn plays_silence_when_a_device_exists() {
        let Some(sink) = list_sinks().unwrap_or_default().into_iter().next() else {
            eprintln!("no audio output here: skipped");
            return;
        };
        let mut p = match Playback::open(&sink, 1, 48_000) {
            Ok(p) => p,
            Err(e) => {
                eprintln!("cannot open {}: {e}: skipped", sink.description);
                return;
            }
        };
        let t = std::time::Instant::now();
        let block = vec![0.0f32; 256];
        for _ in 0..(48_000 * 3 / 10 / 256) {
            p.write(&block).expect("write");
        }
        let el = t.elapsed();
        eprintln!("0.3 s of audio written in {el:?}");
        assert!(el >= Duration::from_millis(150), "paced by the device, not instant: {el:?}");
    }

    /// Records 0.5 s from the default microphone and checks the 16 kHz mono
    /// conversion (needs a microphone; nothing is kept).
    /// `wine <test exe> audio_windows -- --ignored`
    #[test]
    #[ignore]
    fn records_from_the_default_mic() {
        let c = Capture::start(None, 16_000).expect("microphone");
        std::thread::sleep(Duration::from_millis(500));
        let pcm = c.stop();
        eprintln!("{} bytes = {:.2} s", pcm.len(), pcm.len() as f32 / 32_000.0);
        assert!(pcm.len() > 32_000 * 3 / 10 && pcm.len() < 32_000 * 8 / 10, "about half a second at 16 kHz s16 mono");
    }
}
