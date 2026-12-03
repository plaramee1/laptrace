# laptrace on Windows

Windows is a first-class platform beside Linux: the same server, website and
data. The port is in progress — the platform layer (#254), input (#255) and
the installer (#256) — and this page grows with it.

How it differs from Linux:

| | Linux | Windows |
|---|---|---|
| Games | under Steam's Proton | native |
| Bridge | inside the game's Proton session | not needed, or run natively beside the game |
| Game folders | Steam libraries + Proton prefixes | Steam libraries (registry + `libraryfolders.vdf`) + Documents |
| Autostart | systemd user units | a scheduled task / startup entry |
| Game running? | `/proc` | the process list |
| Auto-start keys | `/dev/uinput` | SendInput |
| Audio | PipeWire | WASAPI |

## Build from source

Install Rust (rustup, MSVC toolchain) and Node.js 20+, then from the checkout:

```powershell
cargo build --release -p laptrace-server
cargo build --release -p laptrace-bridge
cd web; npm install; npm run build; cd ..
.\target\release\laptrace-server.exe --web-dir web\dist
```

Open <http://localhost:8420>. Where the database lives and how game folders
are found on Windows is set by the platform layer (#254); this page will say
once it lands.
