"""Learning between night episodes (#357 phase 2): one generation.

The night loop (crates/server/src/mlnight.rs, mlgen.rs) drives AC episode
after episode and keeps each episode's drive log (drive.py's run log: what the
policy commanded, what the game read back, where the car went). Every N
episodes, with AC closed, it runs this once:

1. **Wait for a free PC**: no game running (rigbusy.py, process names), and
   no other job holding the target GPU (`nvidia-smi`: a compute process that
   is not one of the always-on ones, using GPU_JOB_MIB or more, or less than
   FREE_MIB free on the card). An Ollama benchmark held 11.5 GB of a card on
   2026-12-06 and broke OBS: training beside such a job is refused, not
   squeezed in. Gives up after --max-wait-s (exit 4).
2. **Copy the database** (SQLite's backup API, the live DB opened read-only)
   into the generation's directory: simlap's envelope comes from it.
3. **sysid.py** fits the parent generation's car to what the real car did:
   in the night's drive logs (the game's steer/gas/brake readings drove it),
   weighted up (sysid.NIGHT_SHARE), and in YOUR laps of the combo, replayed
   from the database copy by shadow.py as run_sim2real.sh does (the last
   PLAYER_LAPS). A night's 10 short episodes alone are too few windows for a
   fit (gen 1 on 2026-12-06: 41 / 20, no correction); your laps always are.
4. **finetune_real.py** runs PPO from the parent policy in the corrected car,
   from the hand-over the game gives: the night logs' hand-over states are the
   evaluation start, and LAUNCH_SHARE of the training stints start near them
   at launch speeds or in the drifts the real car got into (see
   `launch_states`). The policies trained before never saw a start below
   89 km/h: at Lime Rock the sim3-to-real policy left the road 39-67 m after
   a 40-55 km/h hand-over in the corrected car too, as it does in AC.
   Its acceptance rule (faster lap in the corrected car, as many randomised
   cars finished) decides whether there is a candidate at all.
   One addition
   for the night ([`further`]): when neither policy laps the corrected car,
   one that gets FURTHER_M or more further on average (the nominal corrected
   car and the randomised ones) is a candidate too, however many randomised
   cars finish: getting further is what the A/B in the game tests, and it is
   the judge. (2026-12-06, from the day's 43 real episodes: 531 m -> 1599 m in
   the corrected car, neither lapping it; finetune_real alone rejected it.)
5. Writes `<out>/cycle.json`: what happened, for the server to read (with
   `timing`, seconds per stage). While it runs, `<out>/progress.json` says
   which stage it is in and how long is left (nightprogress.py: real PPO
   update counts and the --minutes budget; the last generation's times for
   the rest), for the ML driver page's progress bar. A
   candidate is `<out>/work/rl/<combo>.rl.pt`; the server then lets it drive
   K episodes against the parent (the A/B) and promotes it only if it gets
   further.

Each generation is its own directory (`<models>/night/<combo>/gen-NNN/`,
finetune_real's layout: `work/rl`, `work/data`, `sysid`), so every generation
stays loadable for a rollback; the parent is only read.

While it runs, a watchdog checks every WATCH_S for a game: if one starts it
stops at once (exit 3), as ml/rigbusy.sh's jobs do. It runs at nice 19 and
idle I/O priority.

    python -m laptrace_ml.nightlearn cycle --parent-run RUN --out GEN_DIR --logs DIR --combo C \\
        --live-db ~/.local/share/laptrace/laptrace.db [--gpu 3070] [--updates 300] [--minutes 15]
    python -m laptrace_ml.nightlearn gpu [--gpu 3070]      # is the GPU free? (prints why not)
"""

from __future__ import annotations

import argparse
import json
import os
import re
import shutil
import sqlite3
import subprocess
import sys
import threading
import time
from pathlib import Path

import numpy as np

EXIT_GAME = 3  # a game started (or ran) while it had to wait or train
EXIT_BUSY = 4  # the GPU stayed busy for --max-wait-s
GPU_JOB_MIB = 300  # another compute process using this much on the card is a job
FREE_MIB = 3000  # PPO with 512 cars needs ~1.5 GB: refuse below this free
WATCH_S = 30.0
FURTHER_M = 50.0  # the night's own rule when neither policy laps the corrected car
PLAYER_LAPS = 40  # your laps of the combo replayed for sysid (run_sim2real.sh's LIMIT)
PLAYER_MIN_MS = 10_000  # a lap with less driving than this breaks the replay (run_sim2real.sh)
DRIFT_EVERY = 3  # every 3rd frame of a driven episode becomes a training start (finetune_real.launch_starts)
# Always on, not a job (ml/run_sim2real.sh's list): the desktop, the voice service, ComfyUI held idle.
ALWAYS_ON = ("kwin", "owe-render", "laptrace-voice", "comfyui", "xwayland")


# ---------------------------------------------------------------- the PC


def _smi(args: list[str]) -> str | None:
    try:
        return subprocess.run(["nvidia-smi", *args], capture_output=True, text=True, timeout=20, check=True).stdout
    except (OSError, subprocess.SubprocessError):
        return None


def gpu_busy(gpu: str, smi=_smi, own_pids: set[int] | None = None) -> str | None:
    """Why the GPU matching `gpu` (a name part, e.g. "3070") may not take a training now, or None.
    No nvidia-smi or no such card: None (pick_device then fails with its own message)."""
    if gpu == "cpu":
        return None
    own = own_pids or {os.getpid()}
    cards = smi(["--query-gpu=index,name,uuid,memory.used,memory.total", "--format=csv,noheader,nounits"])
    if not cards:
        return None
    card = None
    for line in cards.strip().splitlines():
        f = [x.strip() for x in line.split(",")]
        if len(f) >= 5 and gpu.lower() in f[1].lower():
            card = f
            break
    if card is None:
        return None
    _, name, uuid, used, total = card[:5]
    apps = smi(["--query-compute-apps=gpu_uuid,pid,process_name,used_memory", "--format=csv,noheader,nounits"]) or ""
    for line in apps.strip().splitlines():
        f = [x.strip() for x in line.split(",")]
        if len(f) < 4 or f[0] != uuid:
            continue
        try:
            pid, mib = int(f[1]), float(f[3])
        except ValueError:
            continue
        full = f[2].replace("\\", "/")
        proc = full.rsplit("/", 1)[-1]
        # the whole path: laptrace-voice and ComfyUI run as .../laptrace-voice/venv/bin/python
        if pid in own or any(k in full.lower() for k in ALWAYS_ON) or mib < GPU_JOB_MIB:
            continue
        return f"{proc} (pid {pid}) holds {mib / 1024:.1f} GB of the {name}"
    try:
        free = float(total) - float(used)
    except ValueError:
        return None
    if free < FREE_MIB:
        return f"only {free / 1024:.1f} GB free on the {name}"
    return None


def game_running(proc: str | Path = "/proc") -> str | None:
    from .rigbusy import running

    g = running(proc)
    return g[0] if g else None


def wait_free(gpu: str, max_wait_s: float, game=game_running, busy=gpu_busy, sleep=time.sleep, clock=time.monotonic, log=print) -> tuple[int, str] | None:
    """Wait until no game runs and the GPU is free. None when free; (exit code, why) when it gave up."""
    t0 = clock()
    said = None
    while True:
        g = game()
        why = f"a game is running ({g})" if g else busy(gpu)
        if why is None:
            return None
        if g:
            return EXIT_GAME, why  # the server only starts a cycle with AC closed: a game now is a person's
        if why != said:
            log(f"{time.strftime('%T')} waiting: {why}")
            said = why
        if clock() - t0 >= max_wait_s:
            return EXIT_BUSY, why
        sleep(30.0)


def watchdog(game=game_running, every_s: float = WATCH_S, exit=os._exit, log=print) -> threading.Thread:
    """Stop the whole process the moment a game starts (the game PC froze with GPU load beside a game)."""

    def run():
        while True:
            time.sleep(every_s)
            g = game()
            if g:
                log(f"{time.strftime('%T')} a game started ({g}): stopping")
                sys.stdout.flush()
                exit(EXIT_GAME)

    t = threading.Thread(target=run, daemon=True)
    t.start()
    return t


def be_nice():
    """nice 19, idle I/O (ml/run_sim2real.sh's `nice -n 19 ionice -c3`)."""
    try:
        os.nice(19)
    except OSError:
        pass
    try:
        subprocess.run(["ionice", "-c3", "-p", str(os.getpid())], capture_output=True, timeout=5)
    except (OSError, subprocess.SubprocessError):
        pass


def copy_db(src: Path, dst: Path):
    """SQLite backup of the live DB, opened read-only, to `dst`."""
    dst.parent.mkdir(parents=True, exist_ok=True)
    tmp = dst.with_name(dst.name + ".part")
    tmp.unlink(missing_ok=True)
    s = sqlite3.connect(f"file:{src}?mode=ro", uri=True)
    d = sqlite3.connect(tmp)
    s.backup(d)
    d.close()
    s.close()
    tmp.replace(dst)


# ---------------------------------------------------------------- the logs


def night_logs(logs: Path, combo: str) -> list[dict]:
    """The drive logs (drive.py run logs, mode "drive") of `combo` under `logs`, in sysid's shape."""
    from . import sysid as S

    out = []
    if not Path(logs).is_dir():
        return out
    for p in S.find_logs([logs]):
        lg = S.read_log(p)
        h = lg["header"]
        if h.get("combo") == combo and h.get("mode") == "drive" and lg["frames"]:
            out.append(lg)
    return out


def player_lap_ids(db: Path, combo: str, limit: int = PLAYER_LAPS) -> list[int]:
    """Your laps of `combo` with at least PLAYER_MIN_MS of driving, the last `limit` (run_sim2real.sh's pick)."""
    from .data import COL, combo_id, decode_samples

    ids = []
    try:
        conn = sqlite3.connect(f"file:{db}?mode=ro", uri=True)
    except sqlite3.Error:
        return []
    try:
        rows = conn.execute("select id, game, track, layout, car, samples from laps where source='player' "
                            "and kind in ('timed','partial','outlap') order by recorded_at")
        for i, g, t, l, car, blob in rows:
            if combo_id(g, t, l, car) != combo or not blob:
                continue
            s = decode_samples(blob)
            if len(s) > 30 and s[-1, COL["t_ms"]] - s[0, COL["t_ms"]] >= PLAYER_MIN_MS:
                ids.append(int(i))
    except sqlite3.Error:
        return []
    finally:
        conn.close()
    return ids[-limit:]


def player_logs(db: Path, parent_model: Path, data: Path, combo: str, out: Path, limit: int = PLAYER_LAPS, log=print) -> list[dict]:
    """Your laps of the combo as a shadow log (shadow.py's replay through the parent policy, the path
    run_sim2real.sh feeds sysid), written once to <out>/shadow/<combo>-replay.jsonl."""
    from . import sysid as S

    path = out / "shadow" / f"{combo}-replay.jsonl"
    if not path.exists():
        ids = player_lap_ids(db, combo, limit)
        if not ids:
            log(f"{combo}: none of your laps to replay")
            return []
        from . import drive as D
        from . import shadow as SH

        rows = SH.lap_rows(db, ids, None, None, len(ids))
        g, tr, la, car = rows[0][1:5]
        pol = D.load_policy(parent_model, data, combo)
        part = path.with_name(path.name + ".part")
        part.unlink(missing_ok=True)
        hdr = dict(mode="replay", game=g, track=tr, layout=la, car=car, combo=combo, model=str(parent_model), data=str(data),
                   line_m=round(pol.line.length, 1), pad="none (replay)", laps=ids)
        sl = SH.ShadowLog(part, hdr)
        SH.run_replay(pol, rows, sl)
        sl.end("replayed")
        part.replace(path)
        log(f"{combo}: replayed {len(ids)} of your laps")
    lg = S.read_log(path)
    return [lg] if lg["frames"] else []


def launch_states(logs: list[dict], track) -> dict:
    """From the night's drive logs: where the policy was handed the car (station, offset, heading, speed m/s,
    steer: env.LapEnv's start state), and the states it drove into after (every DRIFT_EVERY-th driven frame
    still on the road). The heading is the driven path's (sysid.heading_err), as data.py and the sim see it."""
    from . import sysid as S

    hand, drift = [], []
    for lg in logs:
        fr = [f for f in lg["frames"] if all(f.get(k) is not None for k in ("x", "z", "st", "off", "v"))]
        if len(fr) < 5:
            continue
        x, z, st = (np.array([f[k] for f in fr], float) for k in ("x", "z", "st"))
        head = S.heading_err(x, z, st, track)
        k0 = next((i for i, f in enumerate(fr) if f.get("e") and f.get("ph") in ("handover", "rl")), None)
        if k0 is None:
            continue
        row = lambda i: [float(fr[i]["st"]), float(fr[i]["off"]), float(head[i]), float(fr[i]["v"]) / 3.6, float(fr[i].get("gs") or 0.0)]
        hand.append(row(k0))
        for i in range(k0 + DRIFT_EVERY, len(fr) - 1, DRIFT_EVERY):
            f = fr[i]
            if not f.get("e") or f.get("bad"):
                continue
            wl, wr = f.get("wl"), f.get("wr")
            if wl is not None and wr is not None and not (-float(wr) <= float(f["off"]) <= float(wl)):
                continue  # past an edge: the episode is ending
            drift.append(row(i))
    return dict(handover=hand, drift=drift)


# ---------------------------------------------------------------- one cycle


def mean_reach(ev: dict) -> float:
    """How far a policy gets on average: the nominal corrected car and the randomised ones
    (finetune_real.evaluate's rand_mean_m); the nominal car alone for a report without it."""
    nom = float(ev.get("reached_m") or 0.0)
    rm, n = ev.get("rand_mean_m"), int(ev.get("rand_cars") or 0)
    return nom if rm is None or n <= 0 else (nom + float(rm) * n) / (n + 1)


def further(before: dict, after: dict) -> tuple[bool, str]:
    """The night's rule beside finetune_real.accept: while neither laps the nominal corrected car, the new
    one is a candidate when it gets FURTHER_M further on average (nominal + randomised cars, mean_reach).
    The in-game A/B is the judge; this only decides what is worth trying there. (Finishing fewer
    randomised cars no longer vetoes it: gen 2 on 2026-12-06 went 534 m -> 2082 m and was rejected for it.)"""
    if before.get("lap_s") is not None or after.get("lap_s") is not None:
        return False, ""
    a, b = mean_reach(before), mean_reach(after)
    na, nb = float(before.get("reached_m") or 0.0), float(after.get("reached_m") or 0.0)
    both = "rand_mean_m" in before and "rand_mean_m" in after
    what = "on average over the corrected and randomised cars" if both else "in the corrected car"
    if b < a + FURTHER_M:
        return False, f"neither laps the corrected car, and it gets only {b - a:+.0f} m further {what} ({a:.0f} m -> {b:.0f} m)"
    extra = f"; corrected car {na:.0f} m -> {nb:.0f} m" if both else ""
    return True, f"further {what}: {a:.0f} m -> {b:.0f} m (neither laps it{extra})"


def adopt(out: Path, combo: str, ft: dict) -> dict:
    """finetune_real rejected it, the night's rule takes it: <combo>.rejected.pt becomes the candidate's
    <combo>.rl.pt (+ .rl.json), as finetune_real writes an accepted one."""
    from . import finetune_real as F

    rl = out / "work" / "rl"
    src, dst = rl / f"{combo}{F.SUFFIX_REJECTED}", rl / f"{combo}{F.SUFFIX_OK}"
    if src.exists():
        src.replace(dst)
    sj = ft.get("sysid") or {}
    (rl / f"{combo}.rl.json").write_text(json.dumps(dict(combo=combo, env_kind="dynamic", rand=True, parent=ft.get("parent"), scales=sj.get("scales"),
                                                         fit=ft.get("fit"), best_update=ft.get("best_update"), night_rule="further", reached_m=ft["after"]["corrected"]["reached_m"]), indent=1))
    return dict(ft, model=str(dst), accepted=True)


def _sysid_summary(sj: dict) -> dict:
    keep = ("windows_train", "windows_held_out", "windows_night_train", "windows_night_held_out", "night_weight", "laps_held_out", "held_out_rule",
            "kept", "scales", "held_out", "held_out_night", "notes", "frames", "segments", "player_laps")
    return {k: sj.get(k) for k in keep}


def _write(out: Path, res: dict) -> dict:
    out.mkdir(parents=True, exist_ok=True)
    (out / "cycle.json").write_text(json.dumps(res, indent=1, default=float))
    return res


def cycle(parent_run: Path, out: Path, logs: Path, combo: str, live_db: Path, gpu: str = "3070", updates: int = 300, minutes: float = 15.0,
          envs: int = 512, seed: int = 0, max_wait_s: float = 1800.0, log=print, waiter=wait_free, finetune=None,
          player_laps: bool = True) -> tuple[int, dict | None]:
    """One generation. (exit code, cycle.json's content or None)."""
    from . import finetune_real as F
    from . import sysid as S

    done = out / "cycle.json"
    if done.exists():
        log(f"{out}: already done")
        return 0, json.loads(done.read_text())
    parent_model = parent_run / "work" / "rl" / f"{combo}{F.SUFFIX_OK}"
    data = parent_run / "work" / "data"
    if not parent_model.is_file() or not (data / "manifest.json").is_file() or not (data / f"{combo}.dyn.json").is_file():
        return 0, _write(out, dict(status="failed", combo=combo, parent=str(parent_model),
                                   why=f"the parent {parent_run} is not a run with work/rl/{combo}.rl.pt and its sim3 dataset (work/data with {combo}.dyn.json)"))
    t0 = time.time()
    lgs = night_logs(logs, combo)
    log(f"{combo}: {len(lgs)} drive logs in {logs}")
    if not lgs:
        return 0, _write(out, dict(status="no_data", combo=combo, parent=str(parent_model), why="no drive logs of this combo yet", logs=0))

    from . import nightprogress as P

    prog = P.Progress(out, P.estimates(out, minutes), updates=updates, minutes=minutes)
    prog.enter("wait")
    stop = waiter(gpu, max_wait_s)
    if stop:
        log(f"not training: {stop[1]}")
        (out / P.FILE).unlink(missing_ok=True)
        return stop[0], None
    prog.enter("prepare")
    db = out / "laptrace-copy.db"
    if "/.local/share/laptrace/" in str(db.resolve()):
        raise SystemExit("refusing to write next to the live database")
    copy_db(live_db, db)
    try:
        conn = sqlite3.connect(f"file:{db}?mode=ro", uri=True)
        track, info = S.load_track(data, combo, conn)
        seen = {int(m["id"]) for m in info["laps"] if "id" in m}
        mine = player_logs(db, parent_model, data, combo, out, log=log) if player_laps else []
        n_mine = len(mine[0]["header"].get("laps") or []) if mine else 0
        log(f"{combo}: sysid from {len(lgs)} drive logs and {n_mine} of your laps")
        sj = S.identify(track, lgs + mine, seen, log=log)
        sj["player_laps"] = n_mine
        (out / "sysid").mkdir(parents=True, exist_ok=True)
        (out / "sysid" / f"{combo}.sysid.json").write_text(json.dumps(sj, indent=1))
        launch = launch_states(lgs, track)
        base = dict(combo=combo, parent=str(parent_model), logs=len(lgs), player_laps=n_mine, sysid=_sysid_summary(sj),
                    launch=dict(handovers=len(launch["handover"]), drift_states=len(launch["drift"])), sysid_seconds=round(time.time() - t0, 1))
        if not sj.get("held_out"):
            return 0, _write(out, dict(base, status="no_data", why="; ".join(sj.get("notes") or ["too little data for sysid"])))
        import torch

        from .train import pick_device

        torch.set_num_threads(4)
        dev = pick_device(gpu)
        log(f"{combo}: fine-tuning on {dev}")
        prog.enter("eval_before")
        ft = (finetune or F.finetune)(combo, parent_run, out, db, dev, updates=updates, minutes=minutes, envs=envs, seed=seed, log=prog.watch(log),
                                      launch=launch if launch["handover"] else None)
        res = dict(decided(out, combo, ft, base, t0), timing=prog.end())
        log(f"{combo}: {'candidate' if res['accepted'] else 'no candidate'}: {res['why']}")
        return 0, _write(out, res)
    finally:
        for p in (db, db.with_name(db.name + "-shm"), db.with_name(db.name + "-wal"), out / P.FILE):
            p.unlink(missing_ok=True)  # regenerable, and 30 MB per generation


def decided(out: Path, combo: str, ft: dict, base: dict, t0: float) -> dict:
    """cycle.json's verdict from finetune_real's result, with the night's own rule."""
    if not ft["accepted"]:
        ok, why = further(ft["before"]["corrected"], ft["after"]["corrected"])
        if ok:
            ft = dict(adopt(out, combo, ft), why=why)
        elif why:
            ft = dict(ft, why=f"{ft['why']}; {why}")
    return dict(base, status="trained", accepted=bool(ft["accepted"]), why=ft["why"],
                model=ft["model"] if ft["accepted"] else None, rejected_model=None if ft["accepted"] else ft["model"],
                before=ft["before"]["corrected"], after=ft["after"]["corrected"], train_seconds=ft.get("train_seconds"),
                flying=dict(before=ft["before"].get("flying"), after=ft["after"].get("flying")) if ft["before"].get("flying") else None,
                device=ft.get("device"), seconds=round(time.time() - t0, 1))


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    sub = ap.add_subparsers(dest="cmd", required=True)
    p = sub.add_parser("cycle", help="one generation: sysid -> fine-tune -> cycle.json")
    p.add_argument("--parent-run", type=Path, required=True, help="the parent generation's run dir (work/rl/<combo>.rl.pt, work/data)")
    p.add_argument("--out", type=Path, required=True, help="this generation's new dir")
    p.add_argument("--logs", type=Path, required=True, help="the night's drive logs (dir)")
    p.add_argument("--combo", required=True)
    p.add_argument("--live-db", type=Path, default=Path.home() / ".local/share/laptrace/laptrace.db", help="copied read-only")
    p.add_argument("--gpu", default="3070")
    p.add_argument("--updates", type=int, default=300)
    p.add_argument("--minutes", type=float, default=15.0)
    p.add_argument("--envs", type=int, default=512)
    p.add_argument("--seed", type=int, default=0)
    p.add_argument("--max-wait-s", type=float, default=1800.0)
    p.add_argument("--no-player-laps", action="store_true", help="sysid from the night's drive logs only")
    r = sub.add_parser("decide", help="decide a finished generation again from its finetune.json (the night's rule included)")
    r.add_argument("--out", type=Path, required=True)
    r.add_argument("--combo", required=True)
    g = sub.add_parser("gpu", help="is the GPU free for training?")
    g.add_argument("--gpu", default="3070")
    a = ap.parse_args(argv)
    if a.cmd == "gpu":
        why = gpu_busy(a.gpu)
        print(why or "free")
        raise SystemExit(1 if why else 0)
    if a.cmd == "decide":
        old = json.loads((a.out / "cycle.json").read_text())
        ft = json.loads((a.out / "work" / "rl" / f"{a.combo}.finetune.json").read_text())
        keep = ("combo", "parent", "logs", "player_laps", "sysid", "launch", "sysid_seconds")
        res = _write(a.out, dict(decided(a.out, a.combo, ft, {k: old[k] for k in keep if k in old}, time.time() - old.get("seconds", 0.0)), redecided=True))
        print("cycle: " + json.dumps(dict(status=res["status"], accepted=res["accepted"], why=res["why"], model=res.get("model"))))
        return
    if game_running():
        print("a game is running: not learning now")
        raise SystemExit(EXIT_GAME)
    be_nice()
    watchdog()
    # gen-NNN, or <base run>-gen-NNN when another lineage holds gen-NNN (#382)
    if a.out.exists() and re.search(r"(^|-)gen-\d+$", a.out.name) and not (a.out / "cycle.json").exists():
        # an interrupted attempt: start the generation over (finetune refuses a dir it already wrote)
        shutil.rmtree(a.out)
    code, res = cycle(a.parent_run, a.out, a.logs, a.combo, a.live_db, a.gpu, a.updates, a.minutes, a.envs, a.seed, a.max_wait_s,
                      player_laps=not a.no_player_laps)
    if res is not None:
        print("cycle: " + json.dumps(dict(status=res.get("status"), accepted=res.get("accepted"), why=res.get("why"))))
    raise SystemExit(code)


if __name__ == "__main__":
    main()
