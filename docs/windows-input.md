# Input on Windows (#255)

Linux and Windows do the same input jobs, each with its own APIs. Linux is
unchanged by the Windows port. (The RL driver's virtual pad stays Linux-only:
the public version does not drive the real car, #259.)

| Job | Linux | Windows |
| --- | --- | --- |
| EVO auto-start keys | uinput keyboard (crates/server/src/evoinput.rs) | `SendInput` with scan codes (crates/server/src/platform/input_windows.rs) |
| Focus check before every key | KWin script | `GetForegroundWindow` + exe name `AssettoCorsaEVO.exe` |
| Stop on any real touch | evdev wheel / keyboards / mice | winmm wheel (polled every 10 ms) + low-level keyboard and mouse hooks; the keys we send ourselves are flagged injected and skipped |
| Wheel / talk buttons | evdev joystick buttons (ptt.rs) | `input_windows::poll_buttons` + `input_win32::button_edges` (same button codes, so bindings and labels read the same) |

`crate::platform::input` is `evoinput` on Linux and `input_windows` on
Windows, with the same API (`VirtualKeyboard`, `Watch`, `active_window`,
`is_evo`, `key_code`, `KEY_NAMES`). The logic (scan codes, touch detection,
hook filtering) is in `input_win32.rs`, compiled and tested on Linux too with a
mock of the Win32 calls.

## Limits

* winmm sees at most 16 joysticks and 32 buttons per device; a wheel button
  above 32 cannot be the talk button on Windows.
* `SendInput` cannot reach a game running as administrator unless laptrace
  is elevated too (Windows' UIPI). Run both as the same user, not elevated.

## Windows tester checklist

No Windows machine with the games was available; the code was cross-compiled
(`x86_64-pc-windows-gnu`) and its tests run under Wine. On a real Windows PC,
once the server runs there (#254/#256):

1. EVO auto-start: the keys reach EVO's menu and the sequence completes.
2. Click another window mid-sequence: it stops ("not EVO's window").
3. Press a keyboard key, a mouse button, a wheel button or a pedal
   mid-sequence: it stops and names what was touched.
4. The launcher page lists the wheel (and "keyboards", "mice") as watched.
5. The talk button learns a wheel button and fires from it.
