//! laptrace-bridge: runs inside the game's Wine session, reads the Kunos
//! shared-memory pages and forwards them raw over UDP to laptrace-server.
//!
//! Usage: laptrace-bridge.exe --version
//!        laptrace-bridge.exe --game ac|acc|evo|rally [--target 127.0.0.1:8421]
//!        [--wait-for AssettoCorsa.exe,acs.exe [--wait-secs 90]] [--launch C:\path\app.exe]...
//!
//! `--game` picks the section names (EVO publishes `acevo_pmf_*`, AC, ACC and
//! AC Rally `acpmf_*`) and tags every packet so the server decodes the right layout.
//! EVO: `--game evo --wait-for AssettoCorsaEVO.exe`; ACC: `--game acc
//! --wait-for AC2-Win64-Shipping.exe`; AC Rally: `--game rally --wait-for
//! acr.exe,acr-Win64-Shipping.exe` (docs/ac-rally.md).
//!
//! With --wait-for, the bridge idles until one of those processes runs (and exits
//! quietly if none appears within --wait-secs, e.g. in Steam's install-step
//! sessions), then starts each --launch program and forwards telemetry. Once the
//! watched processes are gone for 10 s it closes what it launched and exits, so
//! the Proton session can end.

#[cfg(windows)]
fn main() {
    if let Err(e) = win::run() {
        eprintln!("laptrace-bridge: {e}");
        std::process::exit(1);
    }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("laptrace-bridge only runs on Windows/Wine; build it with --target x86_64-pc-windows-gnu");
    std::process::exit(2);
}

#[cfg(windows)]
mod win {
    use laptrace_proto::{encode, Game, Page, BRIDGE_VERSION, DEFAULT_UDP_PORT, MAX_PAGE};
    use std::net::UdpSocket;
    use std::time::{Duration, Instant};
    use std::process::{Child, Command};
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
    };
    use windows_sys::Win32::System::Memory::{
        MapViewOfFile, OpenFileMappingW, UnmapViewOfFile, VirtualQuery, FILE_MAP_READ,
        MEMORY_BASIC_INFORMATION, MEMORY_MAPPED_VIEW_ADDRESS,
    };

    /// Physics in AC updates at ~333 Hz; poll a little faster and send only changes.
    const TICK: Duration = Duration::from_millis(2);
    const STATIC_EVERY: Duration = Duration::from_secs(1);
    const REOPEN_EVERY: Duration = Duration::from_secs(1);

    struct View {
        handle: isize,
        base: MEMORY_MAPPED_VIEW_ADDRESS,
        len: usize,
    }

    impl View {
        fn open(game: Game, page: Page) -> Option<View> {
            let name: Vec<u16> = page.mapping_name(game).encode_utf16().chain(Some(0)).collect();
            unsafe {
                let handle = OpenFileMappingW(FILE_MAP_READ, 0, name.as_ptr());
                if handle.is_null() {
                    return None;
                }
                let base = MapViewOfFile(handle, FILE_MAP_READ, 0, 0, 0);
                if base.Value.is_null() {
                    CloseHandle(handle);
                    return None;
                }
                let mut info: MEMORY_BASIC_INFORMATION = std::mem::zeroed();
                VirtualQuery(base.Value, &mut info, std::mem::size_of::<MEMORY_BASIC_INFORMATION>());
                let len = info.RegionSize.clamp(4, MAX_PAGE);
                Some(View { handle: handle as isize, base, len })
            }
        }

        /// Copy the page, retrying while the game is mid-write (packetId changed during the copy).
        fn read(&self, buf: &mut Vec<u8>) {
            let src = self.base.Value as *const u8;
            buf.resize(self.len, 0);
            for _ in 0..4 {
                unsafe {
                    let before = std::ptr::read_volatile(src as *const i32);
                    std::ptr::copy_nonoverlapping(src, buf.as_mut_ptr(), self.len);
                    let after = std::ptr::read_volatile(src as *const i32);
                    if before == after {
                        return;
                    }
                }
            }
        }
    }

    impl Drop for View {
        fn drop(&mut self) {
            unsafe {
                UnmapViewOfFile(self.base);
                CloseHandle(self.handle as _);
            }
        }
    }

    struct Args {
        game: Game,
        target: String,
        wait_for: Vec<String>,
        wait_secs: u64,
        launch: Vec<String>,
    }

    fn args() -> Result<Args, String> {
        let mut game = None;
        let mut target = format!("127.0.0.1:{DEFAULT_UDP_PORT}");
        let (mut wait_for, mut wait_secs, mut launch) = (Vec::new(), 90, Vec::new());
        let mut it = std::env::args().skip(1);
        while let Some(a) = it.next() {
            match a.as_str() {
                "--version" => {
                    println!("laptrace-bridge {BRIDGE_VERSION}");
                    std::process::exit(0);
                }
                "--game" => game = it.next().and_then(|g| Game::parse(&g)),
                "--target" => target = it.next().ok_or("--target needs host:port")?,
                "--wait-for" => {
                    let list = it.next().ok_or("--wait-for needs a,b.exe")?;
                    wait_for = list.split(',').map(|n| n.trim().to_ascii_lowercase()).filter(|n| !n.is_empty()).collect();
                }
                "--wait-secs" => wait_secs = it.next().and_then(|v| v.parse().ok()).ok_or("--wait-secs needs a number")?,
                "--launch" => launch.push(it.next().ok_or("--launch needs a path")?),
                other => return Err(format!("unknown argument {other}")),
            }
        }
        let game = game.ok_or("--game ac|acc|evo|rally is required")?;
        Ok(Args { game, target, wait_for, wait_secs, launch })
    }

    /// True when any process whose exe name (lowercase) is in `names` is running.
    fn any_running(names: &[String]) -> bool {
        unsafe {
            let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
            if snap == INVALID_HANDLE_VALUE {
                return false;
            }
            let mut entry: PROCESSENTRY32W = std::mem::zeroed();
            entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
            let mut found = false;
            let mut ok = Process32FirstW(snap, &mut entry) != 0;
            while ok && !found {
                let len = entry.szExeFile.iter().position(|&c| c == 0).unwrap_or(entry.szExeFile.len());
                let exe = String::from_utf16_lossy(&entry.szExeFile[..len]).to_ascii_lowercase();
                let base = exe.rsplit(['\\', '/']).next().unwrap_or(&exe).to_string();
                found = names.iter().any(|n| *n == base);
                ok = Process32NextW(snap, &mut entry) != 0;
            }
            CloseHandle(snap);
            found
        }
    }

    pub fn run() -> Result<(), String> {
        let Args { game, target, wait_for, wait_secs, launch } = args()?;
        if !wait_for.is_empty() {
            let deadline = Instant::now() + Duration::from_secs(wait_secs);
            while !any_running(&wait_for) {
                if Instant::now() >= deadline {
                    eprintln!("laptrace-bridge: none of {wait_for:?} started within {wait_secs}s; exiting");
                    return Ok(());
                }
                std::thread::sleep(Duration::from_secs(1));
            }
        }
        let mut children: Vec<Child> = Vec::new();
        for path in &launch {
            match Command::new(path).spawn() {
                Ok(c) => children.push(c),
                Err(e) => eprintln!("laptrace-bridge: could not start {path}: {e}"),
            }
        }
        let sock = UdpSocket::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
        sock.connect(&target).map_err(|e| format!("{target}: {e}"))?;
        eprintln!("laptrace-bridge v{BRIDGE_VERSION}: game={} -> {target}", game.name());

        let mut views: [Option<View>; 5] = [None, None, None, None, None];
        let mut last_id = [i32::MIN; 5];
        let mut last_open = Instant::now() - REOPEN_EVERY;
        let mut last_static = Instant::now() - STATIC_EVERY;
        let mut seq: u32 = 0;
        let mut last_seen = Instant::now();
        let mut last_check = Instant::now();
        let (mut page_buf, mut pkt) = (Vec::with_capacity(MAX_PAGE), Vec::with_capacity(MAX_PAGE + 16));

        loop {
            if !wait_for.is_empty() && last_check.elapsed() >= Duration::from_secs(1) {
                last_check = Instant::now();
                if any_running(&wait_for) {
                    last_seen = Instant::now();
                } else if last_seen.elapsed() >= Duration::from_secs(10) {
                    eprintln!("laptrace-bridge: game closed; stopping");
                    for c in &mut children {
                        let _ = c.kill();
                    }
                    return Ok(());
                }
            }
            if views.iter().any(Option::is_none) && last_open.elapsed() >= REOPEN_EVERY {
                last_open = Instant::now();
                for (i, page) in Page::ALL.iter().enumerate() {
                    if views[i].is_none() {
                        views[i] = View::open(game, *page);
                        if views[i].is_some() {
                            eprintln!("laptrace-bridge: opened {}", page.mapping_name(game));
                        }
                    }
                }
            }
            for (i, page) in Page::ALL.iter().enumerate() {
                let Some(view) = &views[i] else { continue };
                view.read(&mut page_buf);
                let id = i32::from_le_bytes(page_buf[0..4].try_into().unwrap());
                // Physics/graphics carry a changing packetId; the static page does not, so send it on a timer.
                let due = match page {
                    Page::Static => last_static.elapsed() >= STATIC_EVERY,
                    _ => id != last_id[i],
                };
                if !due {
                    continue;
                }
                if *page == Page::Static {
                    last_static = Instant::now();
                }
                last_id[i] = id;
                seq = seq.wrapping_add(1);
                encode(game, *page, seq, &page_buf, &mut pkt);
                // The server may not be up yet; dropping packets is fine.
                let _ = sock.send(&pkt);
            }
            std::thread::sleep(TICK);
        }
    }
}
