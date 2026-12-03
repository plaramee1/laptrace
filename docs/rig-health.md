# PC health: the game lock and the freeze log (#202)

On 2026-12-02 the development PC hard-froze 4 times while AC EVO ran together
with GPU training and cargo builds. Each time the journal simply stopped: no kernel
oops, no NVRM line. Two things came out of it.

## 1. The game lock

While a game runs on the PC, nothing heavy starts: no deploy, no GPU training,
no build.

A game is found from each process's **name**, never its arguments:
`/proc/<pid>/comm` (the kernel's 15-character name — Wine sets it to the .exe,
so EVO shows as `AssettoCorsaEVO`) and the file name of argv[0] (Wine puts the
Windows path there). Games: `AssettoCorsaEVO.exe` (evo), `acs.exe` /
`acs_x86.exe` (ac), `AC2-Win64-Shipping.exe` (acc), `acr.exe` (rally).

Why not `pgrep -f 'AssettoCorsaEVO.exe|acs.exe…'`: `-f` matches the whole
command line, and an ssh'd `bash -c "pgrep -f '…AssettoCorsaEVO.exe…'"` names
the game in its own arguments — it reported a game when none ran. (If you must
use pgrep by hand, bracket the first letter: `'[A]ssettoCorsaEVO.exe|[a]cs.exe'`.)

Three copies of the same rules, each with tests:

| Where | Used by |
|---|---|
| `crates/server/src/rigbusy.rs` → `GET /api/rig/busy` | the RL driver page, the Health page, anything that can ask the server |
| `ml/rigbusy.sh` (run it, or source it) | `deploy/deploy.sh` (through `deploy/rigbusy-guard.sh`), `ml/run.sh`, `ml/run_rl.sh`, `ml/run_sim2.sh` — they must work with the server stopped |
| `ml/laptrace_ml/rigbusy.py` | `realtrain train` (refuses, and stops if a game starts) |

`GET /api/rig/busy`:

```json
{"busy": true, "game": "evo", "name": "AC EVO", "pid": 4242, "since": 1764700000.5, "in_session": true}
```

`since` is the process start (unix s); `in_session` is telemetry arriving in
the last 3 s (on track, not in the menus).

**deploy.sh** refuses with exit 3 while a game runs; `--even-if-game`
overrides, `--dry-run` only notes it.

**Training scripts** start with `. ./rigbusy.sh && rig_guard`:
- a game running → refuse (exit 3); `RIG_WAIT=1` waits for it to close
  instead; `LAPTRACE_IGNORE_GAME=1` skips the check;
- while the job runs, every `RIG_WATCH_S` (60) seconds: a game starting
  stops the script's children and the script (resume from checkpoints).

A new script: `cd "$(dirname "$0")"; . ./rigbusy.sh && rig_guard`. By hand:
`ml/rigbusy.sh` prints the game and exits 1 when busy; `ml/rigbusy.sh --wait`
blocks until free.

`realtrain session --train-in-game` still trains between runs beside the game
when asked to; that is its documented opt-in.

## 2. The health log

`crates/server/src/healthlog.rs`, a thread in laptrace-server. Every 10 s:

- per GPU (`nvidia-smi --query-gpu=…`, 5 s timeout since a wedged GPU can hang
  it): temperature, power, SM and memory clocks, load, VRAM;
- new kernel lines containing `Xid` (`journalctl -k`, readable as your
  user; `dmesg` is not);
- CPU temperature (hwmon `k10temp` Tctl, or `coretemp`);
- load average, available RAM, swap used, and which game runs.

One JSON line per sample, appended to `~/.local/share/laptrace/health/h-<hour>.jsonl`
(hour = unix time / 3600) and **fsynced** at once (and the folder, when a new
hour's file appears), so the last samples before a freeze are on disk.
A line torn by the freeze is skipped when read and closed before the next
append. Files older than 24 h are removed (~4 MB a day).

Each sample carries the boot id (`/proc/sys/kernel/random/boot_id`). The
Health page shows this boot's charts (1 / 6 / 24 h), and after a reboot
**Before the last reboot**: the previous boot's last 15 minutes as a table and
charts, the time of its last sample and how long nothing came. A server
restart keeps the boot id; the charts just show a gap.

`GET /api/rig/health?hours=N` → `{boot, now, every_s, samples, previous}`.
`LAPTRACE_HEALTHLOG=off` turns the sampler off; `LAPTRACE_HEALTH_DIR` moves the
folder (test servers).

What to look for after a freeze: GPU temperature or power at the edge, the
clock pinned or collapsing, RAM near zero / swap climbing, an Xid line. A log
that stops with everything normal points at a hard hang below the OS
(PSU, a card falling off the bus without a message, BIOS/PCIe) — then the
kernel options below are the next step.

## 3. Catching the next one in the kernel (optional, needs root)

None of this was set on the development PC (2026-12-02: `panic_on_oops=0`,
`panic=0`, `/sys/fs/pstore` not readable as the user). It is your call.

**Turn silent hangs into panics that leave a record:**

```sh
# /etc/sysctl.d/90-freeze-evidence.conf
kernel.panic_on_oops = 1
kernel.softlockup_panic = 1
kernel.hardlockup_panic = 1   # needs the NMI watchdog: kernel.nmi_watchdog = 1
kernel.hung_task_panic = 0    # 1 is too eager with Wine/GPU waits
kernel.panic = 30             # reboot 30 s after a panic instead of hanging
```

**pstore** keeps the last kernel messages across a reboot in firmware memory
(EFI variables on the development PC's board). Check `ls /sys/fs/pstore` as root after a
crash; systemd-pstore.service moves entries to `/var/lib/systemd/pstore/`.
Needs `CONFIG_EFI_VARS_PSTORE` (most distro kernels) and, to log more than
panics, `printk.always_kmsg_dump=1` on the kernel command line.

**netconsole** sends kernel messages over UDP as they happen, so even a hang
that never panics leaves its last lines on another machine:

```sh
# on the game PC (root), wired NIC only (Wi-Fi drivers are not netpoll capable):
modprobe netconsole netconsole=6666@<pc-ip>/<iface>,6666@<other-ip>/<other-mac-addr>
# on another computer:
nc -u -l 6666 | tee ~/netconsole.log
```

Make it permanent with `/etc/modules-load.d/netconsole.conf` and an
`options netconsole …` line. Raise the console log level (`dmesg -n 8`) to get
everything, not just errors.

**NVIDIA**: `nvidia-smi -q -d PERFORMANCE` shows throttle reasons;
`NVreg_ResmanDebugLevel` is far too noisy for everyday use.
