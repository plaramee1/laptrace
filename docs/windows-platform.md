# Linux and Windows: the platform layer

laptrace runs on Linux (Proton, uinput, KWin, systemd, PipeWire) and on
Windows. Both are first-class: everything Linux-specific stays, and Windows
gets its native equivalent beside it. The differences live in one module,
`crates/server/src/platform/` (`mod.rs` is the API both share, `unix.rs` and
`windows.rs` the per-OS code). Other modules call `crate::platform::…` and
never `cfg` on the OS themselves.

| What | Linux | Windows |
|---|---|---|
| Local time (backups, MoTeC, achievements) | `localtime_r` | `SystemTimeToTzSpecificLocalTime` |
| Is a game running (`/api/rig/busy`, health, launchers) | `/proc/<pid>/comm`, `cmdline`, `stat` | ToolHelp snapshot + `GetProcessTimes` |
| Stop an ML child | its process group, `kill(SIGTERM)` | new process group, `TerminateProcess` |
| Database | `$XDG_DATA_HOME/laptrace` (`~/.local/share/laptrace`) | `%LOCALAPPDATA%\laptrace` |
| Steam | `~/.local/share/Steam`, `~/.steam/steam` + `libraryfolders.vdf` | registry `HKCU\Software\Valve\Steam\SteamPath` (else `C:\Program Files (x86)\Steam`) + `libraryfolders.vdf` |
| Game documents / Saved Games | the app's Proton prefix (`compatdata/<app>/pfx/…/steamuser/Documents`) | `%USERPROFILE%\Documents`, `%USERPROFILE%\Saved Games` |
| Start a game | `systemd-run --user … steam -applaunch <app>` | `steam.exe -applaunch <app>` |
| Free disk space | `df` | `GetDiskFreeSpaceExW` |
| Pit-wall launcher service | systemd user unit | optional logon task `laptrace-pitwall` (`deploy/windows/pitwall-launcher.ps1 -Install`; health Off until installed) |
| Shakers, push-to-talk mic | PipeWire (`pactl`, `pw-cat`, `parec`) | WASAPI through cpal ([windows-audio.md](windows-audio.md)) |

Every `LAPTRACE_*` override (`LAPTRACE_AC_ROOT`, `LAPTRACE_EVO_DIR`,
`LAPTRACE_STEAM_DIR`, `LAPTRACE_AC_DOCS`, …) works the same on both.

## Running on Windows

1. Build: `cargo build --release -p laptrace-server -p laptrace-bridge`
   (or cross-compile on Linux with `--target x86_64-pc-windows-gnu`).
2. Run `laptrace-server.exe` and, beside it, `laptrace-bridge.exe --game <ac|acc|evo>`
   natively (no Wine): the bridge reads the game's shared memory and sends
   it to the server over UDP exactly as it does from inside Proton.
3. Start at logon (instead of systemd), from a normal PowerShell:

   ```powershell
   schtasks /Create /TN laptrace /SC ONLOGON /RL LIMITED /TR "\"C:\path\to\laptrace-server.exe\" --web-dir \"C:\path\to\web\dist\""
   ```

## Not on Windows yet

- EVO auto-start keys, the wheel watch and the active window are Linux
  (uinput, evdev, KWin); the Windows side is #255.
- Backups to another machine use `rsync`; local backups work.
- Ollama runs anywhere; its health "fix" line still names `systemctl`.

## Testing

`platform::tests` run on both targets. On Linux they run with the rest
(`cargo test -p laptrace-server`); for Windows, cross-compile the tests and
run them under Wine with a scratch prefix:

```sh
cargo test --no-run -p laptrace-server --target x86_64-pc-windows-gnu
WINEPREFIX=$PWD/wineprefix wine <the .exe cargo printed as "Executable"> platform::
```

The full suite under Wine passes except tests whose fixtures are Linux tools
(shell-script fake children, `rsync`, `bsdtar`, `diff`) or that assume a
case-sensitive file system; Windows CI (#256) sorts those.
