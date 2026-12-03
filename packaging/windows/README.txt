laptrace for Windows
====================

Lap analysis and live telemetry for Assetto Corsa, ACC, AC EVO and AC Rally.

Install
  1. Unzip this folder somewhere it can stay (for example C:\laptrace).
  2. Right-click install.ps1 > Run with PowerShell.
     It adds Start menu > laptrace, starts laptrace at logon, and opens
     http://localhost:8420 on the setup page.
  3. On the setup page check the game folders, and add the optional parts:
     - Engineer voice (Kokoro speech, Whisper push-to-talk), about 3 GB
     - ML driver (PyTorch), about 3 GB
     Both need Python 3.12 from python.org. setup-venv.ps1 does the same from
     a console.

Run
  start-laptrace.cmd (or the Start menu entry) starts the server, a bridge for
  whichever game is running, and the voice when installed. Drive; laps appear
  in the browser.

  Assetto Corsa with CSP: copy the csp-app-laptrace folder to
  <Assetto Corsa>\apps\lua\laptrace for every car and setups in the race.

Where things are
  Laps, settings, venvs and logs: %LOCALAPPDATA%\laptrace
  Saved folders from the setup page: %LOCALAPPDATA%\laptrace\setup.json

Not on Windows yet
  Shakers and push-to-talk audio, EVO auto-start keys and the RL driver's
  virtual pad are Linux-only for now (issues #254, #255).

Remove
  uninstall.ps1 removes the shortcuts and stops laptrace; your laps stay.
