//! Linux audio: PipeWire through its command-line tools (what laptrace has
//! always used). Shakers: `pw-cat` targeted at one sink by name, so they never
//! fall back to the default device (the headset); raw f32 samples go down a
//! pipe shrunk to one page (512 stereo frames, ~11 ms), so the blocking write
//! paces the synthesizer and caps the latency. Push-to-talk: `parec`.

use super::audio::{Sink, Source};
use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const BACKEND: &str = "PipeWire (pactl)";

/// Sinks from `pactl -f json list sinks`.
pub fn parse_sinks(json: &str) -> Vec<Sink> {
    let Ok(serde_json::Value::Array(list)) = serde_json::from_str::<serde_json::Value>(json) else { return Vec::new() };
    list.iter()
        .filter_map(|s| {
            let name = s.get("name")?.as_str()?.to_string();
            let description = s.get("description").and_then(|d| d.as_str()).unwrap_or(&name).to_string();
            let channels = s
                .get("channel_map")
                .and_then(|m| m.as_str())
                .map(|m| m.split(',').filter(|c| !c.is_empty()).count())
                .filter(|&n| n > 0)
                .unwrap_or(2);
            Some(Sink { name, description, channels })
        })
        .collect()
}

pub fn list_sinks() -> Result<Vec<Sink>, String> {
    let out = Command::new("pactl").args(["-f", "json", "list", "sinks"]).output().map_err(|e| format!("cannot run pactl: {e}"))?;
    if !out.status.success() {
        return Err(format!("pactl failed: {}", String::from_utf8_lossy(&out.stderr).trim()));
    }
    Ok(parse_sinks(&String::from_utf8_lossy(&out.stdout)))
}

/// Inputs from `pactl list sources` (the long form: every pactl has it); monitors are left out.
pub fn parse_sources(text: &str) -> Vec<Source> {
    let mut out: Vec<Source> = Vec::new();
    let mut name: Option<String> = None;
    for line in text.lines() {
        let t = line.trim();
        if t.starts_with("Source #") {
            name = None;
        } else if let Some(v) = t.strip_prefix("Name: ") {
            name = Some(v.trim().to_string());
        } else if let Some(v) = t.strip_prefix("Description: ") {
            if let Some(n) = name.take().filter(|n| !n.ends_with(".monitor")) {
                out.push(Source { label: v.trim().to_string(), name: n });
            }
        }
    }
    out
}

fn pactl(args: &[&str]) -> String {
    Command::new("pactl").args(args).env("LC_ALL", "C").output().map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default()
}

pub fn sources() -> (Vec<Source>, String) {
    (parse_sources(&pactl(&["list", "sources"])), pactl(&["get-default-source"]).trim().to_string())
}

// ------------------------------------------------------------------ playback

pub struct Playback {
    child: Child,
    stdin: ChildStdin,
    bytes: Vec<u8>,
}

#[cfg(target_os = "linux")]
fn shrink_pipe(stdin: &ChildStdin) {
    use std::os::fd::AsRawFd;
    const F_SETPIPE_SZ: i32 = 1031;
    unsafe extern "C" {
        fn fcntl(fd: i32, cmd: i32, ...) -> i32;
    }
    // SAFETY: fcntl on a pipe descriptor we own; failure only leaves the default size.
    unsafe {
        fcntl(stdin.as_raw_fd(), F_SETPIPE_SZ, 4096i32);
    }
}

#[cfg(not(target_os = "linux"))]
fn shrink_pipe(_: &ChildStdin) {}

impl Playback {
    pub fn open(sink: &Sink, channels: usize, rate: u32) -> Result<Playback, String> {
        let mut child = Command::new("pw-cat")
            .args(["--playback", "--raw", "--format", "f32", "--rate", &rate.to_string(), "--channels", &channels.to_string()])
            .args(["--latency", "256", "--target", &sink.name, "--media-role", "Game"])
            .args(["-P", "{ node.name = laptrace-shaker node.description = \"laptrace shaker\" node.dont-fallback = true node.dont-reconnect = true }"])
            .arg("-")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("cannot start pw-cat: {e}"))?;
        let stdin = child.stdin.take().ok_or("pw-cat has no stdin")?;
        shrink_pipe(&stdin);
        let errors = Arc::new(Mutex::new(String::new()));
        if let Some(err) = child.stderr.take() {
            let errors = errors.clone();
            std::thread::spawn(move || {
                for line in BufReader::new(err).lines().map_while(Result::ok) {
                    eprintln!("laptrace-server: shaker: pw-cat: {line}");
                    let mut e = errors.lock().unwrap();
                    e.push_str(&line);
                    e.push(' ');
                }
            });
        }
        std::thread::sleep(Duration::from_millis(150));
        if let Ok(Some(status)) = child.try_wait() {
            std::thread::sleep(Duration::from_millis(50));
            return Err(format!("pw-cat exited ({status}): {}", errors.lock().unwrap().trim()));
        }
        Ok(Playback { child, stdin, bytes: Vec::new() })
    }

    /// Blocks until pw-cat has room.
    pub fn write(&mut self, samples: &[f32]) -> std::io::Result<()> {
        self.bytes.clear();
        for s in samples {
            self.bytes.extend_from_slice(&s.to_le_bytes());
        }
        self.stdin.write_all(&self.bytes)
    }
}

impl Drop for Playback {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

// ------------------------------------------------------------------ capture

/// A parec running into memory.
pub struct Capture {
    child: Child,
    reader: std::thread::JoinHandle<Vec<u8>>,
}

impl Capture {
    pub fn start(source: Option<&str>, rate: u32) -> std::io::Result<Capture> {
        let mut cmd = Command::new("parec");
        cmd.args([&format!("--rate={rate}"), "--channels=1", "--format=s16le", "--raw", "--latency-msec=20", "--client-name=laptrace"]);
        if let Some(s) = source {
            cmd.arg(format!("--device={s}"));
        }
        let mut child = cmd.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn()?;
        let mut out = child.stdout.take().expect("piped");
        let reader = std::thread::spawn(move || {
            let mut pcm = Vec::new();
            let _ = out.read_to_end(&mut pcm);
            pcm
        });
        Ok(Capture { child, reader })
    }

    /// Stop (SIGINT lets parec write out what it has) and return the PCM.
    pub fn stop(mut self) -> Vec<u8> {
        let _ = Command::new("kill").args(["-INT", &self.child.id().to_string()]).status();
        let t = Instant::now();
        while t.elapsed() < Duration::from_secs(1) {
            if let Ok(Some(_)) = self.child.try_wait() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
        self.reader.join().unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_pactl_json() {
        let j = r#"[{"name":"alsa_output.pci-0000_0d_00.4.analog-stereo","description":"Starship/Matisse HD Audio Controller Analog Stereo","channel_map":"front-left,front-right"},
                   {"name":"quad","channel_map":"front-left,front-right,rear-left,rear-right"},{"nope":1}]"#;
        let s = parse_sinks(j);
        assert_eq!(s.len(), 2);
        assert_eq!((s[0].channels, s[0].description.as_str()), (2, "Starship/Matisse HD Audio Controller Analog Stereo"));
        assert_eq!((s[1].channels, s[1].description.as_str()), (4, "quad"));
        assert!(parse_sinks("not json").is_empty());
    }

    #[test]
    fn parses_pactl_sources() {
        let pactl = "Source #62\n\tState: SUSPENDED\n\tName: alsa_output.pci-0000_0d_00.4.analog-stereo.monitor\n\tDescription: Monitor of Built-in Audio\n\tDriver: PipeWire\n\nSource #63\n\tName: alsa_input.pci-0000_0d_00.4.analog-stereo\n\tDescription: Built-in Audio Analog Stereo\n\nSource #342\n\tState: RUNNING\n\tName: alsa_input.usb-Logitech_PRO_X_000000000000-00.mono-fallback\n\tDescription: PRO X Mono\n\tProperties:\n\t\tdevice.description = \"PRO X\"\n";
        let s = parse_sources(pactl);
        assert_eq!(s.len(), 2, "the monitor is left out");
        assert_eq!(s[0], Source { name: "alsa_input.pci-0000_0d_00.4.analog-stereo".into(), label: "Built-in Audio Analog Stereo".into() });
        assert_eq!(s[1].label, "PRO X Mono");
    }
}
