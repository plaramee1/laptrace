# Architecture

Every moving part of laptrace, and where it lives in the code. One overview,
then four focused diagrams: the live data path, a lap's lifecycle, the ML side,
and the platform / deploy layer. The tables under each diagram map every box to
the files that implement it.

The overview is also exported as [`site/architecture.svg`](../site/architecture.svg)
for the website. To re-export it after changing the overview block, see
[Re-rendering](#re-rendering).

## Ports

| Port | Proto | Who listens | Who talks to it | Code |
|---|---|---|---|---|
| 8420 | HTTP + WebSocket | `laptrace-server` (all interfaces) | browsers (PC, phone, tablet, OBS), CSP app, pit wall launcher, ML scripts | `crates/server/src/main.rs` (`DEFAULT_HTTP_PORT`, `--http-port`) |
| 8421 | UDP, 127.0.0.1 | `laptrace-server` | `laptrace-bridge.exe` in the game's session | `crates/proto/src/lib.rs` (`DEFAULT_UDP_PORT`), `main.rs` `udp_loop`, `--udp-port` |
| 8422 | HTTP, 127.0.0.1 | `laptrace-voice` (Kokoro + faster-whisper) | the server (`/speak`, `/transcribe`, `/health`) | `deploy/laptrace-voice/server.py`, `engineer.rs` (`LAPTRACE_VOICE`) |
| 8429 | UDP, 127.0.0.1 | `drive pad` (virtual gamepad daemon) | `drive live` / `bind` / `shadow` | `ml/laptrace_ml/drive.py` (`PAD_ADDR`); started by `mlproc.rs` |
| 4455 | WebSocket | OBS (obs-websocket) | the server | `video.rs` (`obs_url`), `obssetup.rs` (`DEFAULT_PORT`) |
| 11434 | HTTP | Ollama (optional, not part of laptrace) | the server (session debrief) | `debrief.rs`, `spokendebrief.rs` (`LAPTRACE_OLLAMA`) |

WebSockets on 8420: `/ws/live` (the live snapshot, ~30/s), `/ws/engineer`
(engineer and co-driver messages with an audio URL), `/ws/spotter`.

## Overview

```mermaid
flowchart TB
  subgraph GAME["Game session: Proton on Linux, native on Windows"]
    direction LR
    AC["Assetto Corsa<br/>shared memory acpmf_*"]
    CSP["CSP app in AC<br/>every car + setup,<br/>ghost car"]
    ACC["ACC / AC Rally<br/>shared memory acpmf_*"]
    EVO["AC EVO<br/>shared memory acevo_pmf_*"]
  end
  BRIDGE["laptrace-bridge.exe<br/>forwards raw pages"]
  AC --> BRIDGE
  CSP --> BRIDGE
  ACC --> BRIDGE
  EVO --> BRIDGE

  subgraph SERVER["laptrace-server (crates/server), HTTP + WebSocket :8420"]
    direction LR
    UDP["UDP in + per-game decode<br/>ac, acc, rally, cars, setup"]
    LIVE["Live state<br/>/api/live, /ws/live"]
    REC["Recorder<br/>laps, recording switch"]
    STORE[("SQLite store<br/>laptrace.db")]
    ANALYSIS["Analysis<br/>corners, ideal, sessions,<br/>setups, simlap"]
    ENG["Race engineer<br/>rules, coach, spotter,<br/>co-driver, push-to-talk"]
    SHAKER["Shakers<br/>synth"]
    LAUNCH["Launchers + mods<br/>AC, ACC, EVO: game config<br/>files, start through Steam"]
    VIDEO["Video / OBS"]
    OPS["Health, status, backup,<br/>PC health log, game lock"]
    MLSRV["RL driver half<br/>mlproc, mldrive, shadow, ghosts"]
    UDP --> LIVE --> REC --> STORE --> ANALYSIS
    LIVE --> ENG
    LIVE --> SHAKER
  end
  BRIDGE -- "UDP 127.0.0.1:8421, LPTR packets" --> UDP
  CSP -. "GET ghost lap :8420" .-> SERVER

  subgraph WEB["Web app: web/, served on :8420"]
    direction LR
    PCV["PC: analysis, launch,<br/>settings, health"]
    PIT["Tablet: pit wall<br/>+ engineer audio"]
    PHONE["Phone view"]
    DASH["Dashboard"]
    OVL["OBS overlay<br/>overlay.html"]
  end
  SERVER <-- "HTTP + /ws/live, /ws/engineer, /ws/spotter" --> WEB

  VOICE["laptrace-voice :8422<br/>Kokoro TTS + Whisper"]
  OBS["OBS, obs-websocket :4455"]
  AUDIO["PipeWire / WASAPI<br/>shaker sink"]
  EXT["Ollama :11434, ntfy push,<br/>off-PC backup target"]
  ML["ml/ Python: training, RL,<br/>shadow, sim2real, setup sweep"]
  PAD["drive pad, UDP :8429<br/>virtual gamepad into the game<br/>real-driver feature only"]
  ENG <-- "HTTP" --> VOICE
  VIDEO <-- "WebSocket" --> OBS
  SHAKER --> AUDIO
  OPS --> EXT
  MLSRV <-- "HTTP + /ws/live" --> ML
  MLSRV -- "starts" --> PAD
  ML -- "UDP :8429" --> PAD
```

| Box | Code |
|---|---|
| AC / ACC / AC Rally / AC EVO shared memory | read by `crates/bridge/src/main.rs`; layouts in `crates/server/src/ac.rs`, `acc.rs` (ACC + EVO), `rally.rs` |
| CSP app | `csp-app/laptrace/laptrace.lua` (cars page, layout = `cars.rs` / `setup.rs`), `ghost.lua` (served by `cspghost.rs`); layout version in `versions.rs` |
| laptrace-bridge.exe | `crates/bridge/src/main.rs`, wire format `crates/proto/src/lib.rs` (`LPTR` header + raw page) |
| UDP in + decode | `crates/server/src/main.rs` (`udp_loop`), `ac.rs`, `acc.rs`, `rally.rs`, `cars.rs`, `setup.rs`, `races.rs` |
| Live state | `main.rs` (`/api/live`, `/ws/live`), `versions.rs` (bridge / CSP warnings) |
| Recorder | `recorder.rs`, `recording.rs` (pause, unknown EVO sessions), `others.rs` (other cars' laps), `lockups.rs`, `exclude.rs`, `junk.rs` |
| SQLite store | `store.rs` (default `~/.local/share/laptrace/laptrace.db`), `share.rs` (lap files), `motec.rs` (MoTeC `.ld` in/out) |
| Analysis | `corners.rs`, `ideal.rs`, `idealline.rs`, `edges.rs`, `reference.rs`, `sessions.rs`, `progress.rs`, `consistency.rs`, `brakepoints.rs`, `trailbrake.rs`, `limits.rs`, `simlap.rs`, `handling.rs`, `setupfx.rs`, `setupwrite.rs`, `carpage.rs`, `trackpage.rs`, `carcompare.rs`, `achievements.rs`, `challenge.rs`, `weekly.rs`, `mastery.rs`, `ratings.rs`, `goals.rs`, `plan.rs`, `focus.rs`, `fundamentals.rs`, `stars.rs` |
| Race engineer | `engineer.rs` (rules, queue, `/ws/engineer`), `practice.rs` (coach mode), `rival.rs`, `strategy.rs`, `pressure.rs`, `banter.rs`, `spotter.rs` (`/ws/spotter`), `codriver.rs` + `pacenotes.rs`, `talk.rs` (push-to-talk intents), `ptt.rs` (wheel button read by the server), `debrief.rs`, `spokendebrief.rs`, `cornercoach.rs`, `notify.rs` |
| Shakers | `shaker/` (`effects.rs`, `synth.rs`, `output.rs`, `profiles.rs`, `config.rs`, `simlap.rs`); see [shakers.md](shakers.md) |
| Launchers + mods | `aclaunch.rs`, `acclaunch.rs`, `accsetup.rs`, `evolaunch.rs`, `evoauto.rs`, `evoinput.rs`, `evoopts.rs`, `evomods.rs`, `evomodmgr.rs`, `evocontent.rs`, `evolivery.rs`, `evosetup.rs`, `evosetups.rs`, `evoghost.rs`, `evoguard.rs`, `evostats.rs`, `evoimages.rs`, `registercars.rs`, `rallystage.rs`, `launcher.rs` (pit wall auto-open settings) |
| Video / OBS | `video.rs`, `obssetup.rs` |
| Health, status, backup | `health.rs`, `status.rs`, `healthlog.rs`, `rigbusy.rs` (game lock), `backup.rs`, `firstrun.rs` |
| RL driver half | `mlproc.rs`, `mldrive.rs`, `mlruns.rs`, `mlsetup.rs`, `mlreal.rs`, `realdriver.rs` (feature gate), `acrl.rs`, `rldemo.rs`, `rlshadow.rs`, `shadowcoach.rs`, `rlcoach.rs`, `ghost.rs`, `setupsim.rs` |
| Web app | `web/index.html` + `web/src/main.ts` (router); `pitwall.ts`, `dash.ts`, `phone.ts`, `overlay.ts` + `overlayhud.ts` (`web/overlay.html`, its own bundle); `api.ts` |
| laptrace-voice | `deploy/laptrace-voice/server.py`, `deploy/laptrace-voice.service`, `packaging/windows/setup-voice.ps1` |
| OBS | external; set up by `obssetup.rs` |
| ml/ Python | `ml/laptrace_ml/*`, `ml/run*.sh` |
| drive pad | `ml/laptrace_ml/drive.py` (`pad`), `realdriver.py`; built only with `--features real-driver` (`crates/server/Cargo.toml`) |
| PipeWire / WASAPI | `shaker/output.rs`, `platform/audio_unix.rs`, `platform/audio_windows.rs` |
| Ollama, ntfy, backup target | `debrief.rs`, `notify.rs`, `backup.rs` |

## Live data path

From a game frame to the pages, the engineer's voice and the shakers.

```mermaid
flowchart LR
  SHM["Game shared memory<br/>physics, graphics, static"] --> BR["laptrace-bridge.exe<br/>reads pages ~every frame"]
  CSPL["CSP app<br/>Local\laptrace_cars"] --> BR
  BR -- "UDP 127.0.0.1:8421<br/>16-byte LPTR header + page" --> DEC["udp_loop<br/>decode per game + page"]
  DEC --> LV["Live state"]
  DEC --> SH["Shaker feed<br/>(UDP thread)"] --> SYN["synth thread"] --> OUT["pw-cat / WASAPI<br/>shaker sink"]
  LV --> WSL["/ws/live ~30/s"]
  WSL --> PG["Dashboard, pit wall,<br/>phone, OBS overlay"]
  WSL --> PY["drive.py / shadow.py<br/>(read only)"]
  LV --> SP["spotter"] --> WSS["/ws/spotter"] --> PG
  LV --> EN["engineer rules ~10/s<br/>coach, rival, strategy, pressure"] --> Q["message queue<br/>quiet in corners"]
  Q --> WSE["/ws/engineer<br/>caption + audio URL"] --> PG
  Q -- "POST /speak" --> VO["laptrace-voice :8422<br/>Kokoro, disk cache"]
  PTT["wheel button<br/>/dev/input or winmm"] --> REC2["parec / WASAPI<br/>16 kHz WAV"] --> TK["talk: /transcribe<br/>then keyword intents"]
  PG -- "POST /api/engineer/ask" --> TK
  TK -- "POST /transcribe" --> VO
  TK --> Q
```

| Box | Code |
|---|---|
| bridge | `crates/bridge/src/main.rs` (`--game ac\|acc\|evo\|rally`, `--wait-for`, `--launch`) |
| udp_loop / decode | `crates/server/src/main.rs`, `ac.rs`, `acc.rs`, `rally.rs`, `cars.rs`, `setup.rs` |
| Shaker | `shaker/mod.rs` (`Shaker::feed`), `synth.rs`, `output.rs` |
| /ws/live | `main.rs` (`ws_handler`); readers `web/src/dash.ts`, `pitwall.ts`, `phone.ts`, `overlayhud.ts`, `ml/laptrace_ml/drive.py`, `shadow.py` |
| spotter | `spotter.rs`, `web/src/spotter.ts` |
| engineer | `engineer.rs`, `practice.rs`, `rival.rs`, `strategy.rs`, `pressure.rs`, `codriver.rs`; page side `web/src/engineer.ts` |
| push-to-talk | `ptt.rs`, `platform/input_win32.rs`, `platform/input_windows.rs`, `talk.rs`, `web/src/talk.ts` |
| voice | `deploy/laptrace-voice/server.py` |

## Lap lifecycle

```mermaid
flowchart TB
  F["Frame from any game<br/>recorder::Frame"] --> R{"Recording on?<br/>recording.rs"}
  R -- "paused / unknown EVO session" --> X["live only, nothing stored"]
  R -- "yes" --> S["Samples, 12 f32 fields<br/>recorder::FIELDS"]
  S --> T{"Lap counter ticks"}
  T --> E["Events: lock-ups, wheelspin<br/>per wheel, with position"]
  E --> W[("laps row<br/>samples LZ1 + deflate<br/>source player / ai / remote / ghost / import<br/>tag, setup, events JSON")]
  W --> PB["PB, reference, ideal<br/>source = player only"]
  W --> SE["Sessions, progress,<br/>setups lab"]
  W --> AN["Compare, corners, coach,<br/>car and track pages"]
  W --> SIM["Simulated lap / limits"]
  W --> EXP["Export: lap file, MoTeC .ld,<br/>EVO .ghost, CSP ghost"]
  W --> VID["Video synced to lap<br/>(OBS recording start)"]
  W --> NT["Session end: ntfy push,<br/>debrief via Ollama"]
  W --> BK["Nightly backup 04:30<br/>gzip, rotate, rsync off-PC"]
```

| Box | Code |
|---|---|
| Frame, samples, lap split | `recorder.rs` |
| Recording switch | `recording.rs` (pit wall REC chip: `web/src/recording.ts`) |
| Events | `lockups.rs` (`events` JSON column) |
| laps row | `store.rs` |
| PB / reference / ideal | `reference.rs`, `ideal.rs`, `idealline.rs`, `ghost.rs` (keeps RL laps out) |
| Sessions, progress, setups | `sessions.rs`, `progress.rs`, `setupfx.rs`, `setupwrite.rs` |
| Analysis pages | `offtrack.rs` (incidents), `corners.rs`, `cornercoach.rs`, `carpage.rs`, `trackpage.rs`, `carcompare.rs`; `web/src/compare.ts`, `coach.ts` |
| Simulated lap | `simlap.rs`, `limits.rs` |
| Export | `share.rs`, `motec.rs`, `evoghost.rs`, `cspghost.rs` |
| Video | `video.rs` |
| Session end | `notify.rs`, `debrief.rs`, `spokendebrief.rs` |
| Backup | `backup.rs` (`laptrace-server backup`), `deploy/laptrace-backup.service` + `.timer`, `docs/backup.md` |

## ML pipeline

Everything heavy runs only while no game runs (the game lock, `rigbusy`).
Driving the real car is behind the `real-driver` cargo feature (off by default)
and `LAPTRACE_REAL_DRIVER`.

```mermaid
flowchart TB
  DB[("laptrace.db<br/>copied read-only")] --> DATA["data.py<br/>30 Hz, on the reference line"]
  EDG["/api/track-edges"] --> DATA
  DATA --> TRAIN["train.py: imitation<br/>mlp, gru, lookup"] --> EVAL["evaluate.py<br/>reports/"]
  DATA --> SIMC["dynamics.py + env.py<br/>car from learnt limits"]
  TRAIN --> RL["rl.py: PPO in the lap sim"]
  SIMC --> RL
  RL --> GH["export_ghost.py<br/>ghost laps"] -- "import_ghost" --> SRV["laptrace-server<br/>ghost.rs, rlcoach.rs"]
  RL --> SW["setupsweep.py"] --> SS["setupsim.rs<br/>setup suggestions"]
  LIVE["/ws/live"] --> SHD["shadow.py<br/>no pad, logs to mlshadow/"]
  SHD --> SHS["rlshadow.rs, shadowcoach.rs"]
  SHD --> SYS["sysid.py + finetune_real.py<br/>sim2real"] --> RL
  subgraph REAL["real-driver feature only"]
    direction TB
    MP["mlproc.rs<br/>pad, bind, live slots"] --> PADD["drive pad<br/>uinput / ViGEm, UDP :8429"]
    DRV["drive.py live<br/>armed from /api/mldrive"] -- "UDP :8429" --> PADD
    RT["realtrain.py<br/>learns from its own laps"] --> DRV
    RT -- "POST /api/mlreal/status" --> MR["mlreal.rs<br/>laps stored as source ghost"]
    DEMO["rldemo.rs, acrl.rs<br/>demo lap, AC controls"] --> DRV
  end
  LIVE --> DRV
  PADD -. "virtual gamepad" .-> GAME["game"]
```

| Box | Code |
|---|---|
| data, train, evaluate | `ml/laptrace_ml/data.py`, `train.py`, `models.py`, `evaluate.py`, `ml/run.sh` |
| lap sim + RL | `dynamics.py`, `env.py`, `simlap.py`, `rl.py`, `bc.py`, `ml/run_rl.sh`, `run_sim2.sh`, `run_sim3.sh` |
| ghosts | `export_ghost.py`, `crates/server/examples/import_ghost.rs`, `ghost.rs`, `rlcoach.rs` |
| setup sweep | `setupsweep.py`, `setupsim.rs` |
| shadow | `shadow.py`, `rlshadow.rs`, `shadowcoach.rs` |
| sim2real | `sysid.py`, `finetune_real.py`, `ml/run_sim2real.sh` |
| real driver | `drive.py`, `realdriver.py`, `calib.py`, `realtrain.py`, `pitout.py`, `ac_start.py`; server `mlproc.rs`, `mldrive.rs`, `mlruns.rs`, `mlsetup.rs`, `mlreal.rs`, `realdriver.rs`, `rldemo.rs`, `acrl.rs` |
| game lock | `ml/rigbusy.sh`, `ml/laptrace_ml/rigbusy.py`, `crates/server/src/rigbusy.rs`, `deploy/rigbusy-guard.sh` |

More: [ml/README.md](../ml/README.md), [ml-driver-live.md](ml-driver-live.md),
[ml-driver-realtrain.md](ml-driver-realtrain.md), [ml-driver-ac.md](ml-driver-ac.md).

## Platform, deploy and CI

```mermaid
flowchart TB
  subgraph SRC["Repository"]
    CODE["crates/, web/, ml/, csp-app/"]
  end
  subgraph PLAT["Platform layer: crates/server/src/platform"]
    direction LR
    LNX["Linux: /proc, signals, systemd,<br/>PipeWire, evdev / uinput,<br/>Steam + Proton prefixes"]
    WIN["Windows: ToolHelp, WASAPI,<br/>winmm + SendInput, Task Scheduler,<br/>Steam from the registry"]
  end
  CODE --> PLAT
  CODE --> DEP["deploy/deploy.sh + install.sh<br/>build on the game PC"]
  DEP --> UNITS["systemd user units:<br/>laptrace, laptrace-voice,<br/>laptrace-backup timer, laptrace-pitwall"]
  DEP --> INST["bridge into the game prefix,<br/>CSP app into AC"]
  CODE --> CI["CI: ci.yml<br/>Linux + Windows, real-driver build,<br/>web tests"]
  CODE --> REL["release.yml on v* tags"] --> PKG["Windows zip, Linux tarball<br/>packaging/"]
  PKG --> WINST["install.ps1, start-laptrace,<br/>setup-venv, setup-voice"]
  CODE --> EXPO["tools/export-public.sh<br/>check-public.sh"] --> PUB["public repo"]
  PUB --> PAGES["pages.yml: site/build.sh<br/>GitHub Pages"]
```

| Box | Code |
|---|---|
| Platform layer | `crates/server/src/platform/mod.rs`, `unix.rs`, `windows.rs`, `audio_*.rs`, `input_*.rs`, `services.rs` |
| deploy | `deploy/deploy.sh`, `deploy/install.sh`, `deploy/deploy.env.example`, `docs/linux.md` |
| units | `deploy/laptrace.service`, `deploy/laptrace-voice.service`, `deploy/laptrace-backup.service` + `.timer`, `deploy/pitwall-launcher/` (KWin rule + watcher), `deploy/windows/pitwall-launcher.ps1` |
| CI | `.github/workflows/ci.yml` |
| Release | `.github/workflows/release.yml`, `packaging/linux/package.sh`, `packaging/windows/*.ps1`, `packaging/README.md` |
| Public export | `tools/export-public.sh`, `tools/check-public.sh` (also run by `crates/server/tests/check_public.rs`) |
| Website | `site/`, `site/build.sh`, `.github/workflows/pages.yml` |

## Re-rendering

The Mermaid blocks render on GitHub as they are. To check them all and to
re-export `site/architecture.svg` (the overview, first block) with
[mermaid-cli](https://github.com/mermaid-js/mermaid-cli), in a scratch folder
outside the repo:

```sh
npm install @mermaid-js/mermaid-cli
cat > cfg.json <<'JSON'
{"theme":"dark","htmlLabels":false,
 "themeVariables":{"background":"#0d1015","primaryColor":"#1a2029","primaryBorderColor":"#4c9aff",
  "primaryTextColor":"#e8ebf1","lineColor":"#8b93a3","clusterBkg":"#141920","clusterBorder":"#2d3542",
  "fontFamily":"system-ui, -apple-system, Segoe UI, Roboto, sans-serif"},
 "flowchart":{"htmlLabels":false,"curve":"basis"}}
JSON
# every block; exits non-zero on a syntax error
npx mmdc -c cfg.json -b '#0d1015' -i <repo>/docs/architecture.md -o out/arch.md
# the overview alone, as plain SVG text (no HTML labels, so it works in <img>)
awk '/^```mermaid/{n++; if(n==1){f=1; next}} f&&/^```/{exit} f' <repo>/docs/architecture.md > overview.mmd
npx mmdc -c cfg.json -b '#0d1015' -i overview.mmd -o <repo>/site/architecture.svg
```

Colours are the site's (`site/style.css`, from `web/src/theme.css`).
