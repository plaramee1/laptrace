laptrace for Linux
==================

Lap analysis and live telemetry for Assetto Corsa, ACC, AC EVO and AC Rally
running under Steam Proton.

Run
  ./laptrace-server            then open http://localhost:8420
  The first visit opens the setup page: it shows the games found in your Steam
  libraries, lets you correct their folders, and installs the optional engineer
  voice and ML driver into Python venvs (needs python3 with venv).

The bridge
  laptrace-bridge.exe runs inside the game's Proton session and forwards the
  game's telemetry to the server, e.g. `laptrace-bridge.exe --game evo
  --wait-for AssettoCorsaEVO.exe`. How to start it in each game's prefix
  (PROTON_REMOTE_DEBUG_CMD and friends) is in the repository's README.md.

Start at login (systemd user unit, ~/.config/systemd/user/laptrace.service)
  [Service]
  ExecStart=/path/to/laptrace-server
  Restart=on-failure
  [Install]
  WantedBy=default.target
  then: systemctl --user enable --now laptrace

Where things are
  Laps, settings and venvs: ~/.local/share/laptrace (setup.json holds the
  folders saved on the setup page).
