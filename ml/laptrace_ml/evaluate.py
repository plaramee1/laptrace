"""Evaluate the trained models on the held-out laps and write the report.

Open loop: every model is fed the held-out lap's real state (speed, offset,
heading, line ahead) and its predicted inputs are compared with what the driver
actually did at that moment. That checks imitation; whether the model can
drive a lap by itself (closed loop) is phase 2.

Writes reports/<date>/report.md plus PNG plots beside it.
"""

from __future__ import annotations

import argparse
import datetime as dt
import json
from pathlib import Path

import matplotlib

matplotlib.use("Agg")
import matplotlib.pyplot as plt
import numpy as np

from .train import load, split

MODELS = ["lookup", "mlp", "gru"]
LABEL = {"actual": "Driver", "lookup": "lookup (avg of training laps)", "mlp": "MLP", "gru": "GRU"}
COLOR = {"actual": "#222222", "lookup": "#9aa0a6", "mlp": "#1a73e8", "gru": "#e8710a"}
CH = ["steer", "gas", "brake"]
CORNER_CURV = 1 / 200  # radius under 200 m
BRAKE_ON, BRAKE_OFF = 0.15, 0.05
MATCH_M = 80.0


# ---------------------------------------------------------------- corners


def corners(curv: np.ndarray, step: float = 1.0) -> list[dict]:
    """Stretches where the line bends tighter than CORNER_CURV, one per
    direction: a left and the right after it are two corners."""
    n = len(curv)
    side = np.where(curv > CORNER_CURV, 1, np.where(curv < -CORNER_CURV, -1, 0))
    segs, i = [], 0
    while i < n:
        if side[i]:
            j = i
            while j < n and side[j] == side[i]:
                j += 1
            segs.append([i, j, side[i]])
            i = j
        else:
            i += 1
    merged = []
    for s in segs:
        if merged and merged[-1][2] == s[2] and s[0] - merged[-1][1] < 25 / step:
            merged[-1][1] = s[1]
        else:
            merged.append(s)
    if len(merged) > 1 and merged[0][0] == 0 and merged[-1][1] == n and merged[0][2] == merged[-1][2]:
        merged[0][0] = merged[-1][0] - n
        merged.pop()
    merged = [m[:2] for m in merged]
    out = []
    for a, b in merged:
        if (b - a) * step < 15:
            continue
        idx = np.arange(a, b) % n
        apex = idx[np.argmax(np.abs(curv[idx]))]
        out.append(dict(start=a * step, end=b * step, apex=apex * step, radius=1 / abs(curv[apex]), left=bool(curv[apex] > 0)))
    out.sort(key=lambda c: c["apex"])
    for k, c in enumerate(out):
        c["name"] = f"C{k + 1}"
    return out


def in_zone(station, c, length, lead=100.0):
    s = np.mod(station, length)
    a, b = (c["start"] - lead) % length, c["end"] % length
    return (s >= a) & (s < b) if a < b else (s >= a) | (s < b)


# ---------------------------------------------------------------- braking points


def brake_onsets(brake: np.ndarray, station: np.ndarray, rate: int) -> np.ndarray:
    """Stations where the brake goes above BRAKE_ON after at least half a
    second under BRAKE_OFF (a ramp through the middle band still counts)."""
    quiet = int(0.5 * rate)
    out, below, armed = [], quiet, True
    for i, b in enumerate(brake):
        if b < BRAKE_OFF:
            below += 1
            if below >= quiet:
                armed = True
        else:
            below = 0
            if b > BRAKE_ON and armed:
                out.append(station[i])
                armed = False
    return np.array(out)


def match_onsets(actual, pred):
    rows = []
    for a in actual:
        d = pred - a
        if len(d) and np.min(np.abs(d)) <= MATCH_M:
            rows.append((a, float(d[np.argmin(np.abs(d))])))
        else:
            rows.append((a, None))
    extra = sum(1 for p in pred if not len(actual) or np.min(np.abs(actual - p)) > MATCH_M)
    return rows, extra


# ---------------------------------------------------------------- metrics


def steer_range(t):
    lo, hi = np.percentile(t[:, 0], [1, 99])
    return max(hi - lo, 1e-6)


def errs(pred, act, rng):
    e = np.abs(pred - act)
    return dict(steer=100 * e[:, 0].mean() / rng, gas=100 * e[:, 1].mean(), brake=100 * e[:, 2].mean())


def evaluate_combo(data, runs, combo, outdir, draw=True):
    info, laps = load(data, combo)
    tr = json.loads((runs / f"{combo}.train.json").read_text())
    sp = tr["split"]
    P = np.load(runs / f"{combo}.preds.npz")
    length = info["ref_length_m"]
    curv = np.load(data / f"{combo}.npz")["ref_curv"]
    refp = np.load(data / f"{combo}.npz")["ref_p"]
    cs = corners(curv)
    rate = info["rate_hz"]
    overall = {m: [] for m in MODELS}
    per_corner = {m: {c["name"]: [] for c in cs} for m in MODELS}
    brakes = {m: dict(errors=[], missed=0, extra=0, actual=0) for m in MODELS}
    for k in sp["test"]:
        L = laps[k]
        act = L["target"]
        rng = steer_range(act)
        a_on = brake_onsets(act[:, 2], L["station"], rate)
        for m in MODELS:
            p = P[f"lap{k}_{m}"]
            overall[m].append(errs(p, act, rng))
            for c in cs:
                z = in_zone(L["station"], c, length)
                if z.sum() > 5:
                    per_corner[m][c["name"]].append(errs(p[z], act[z], rng))
            rows, extra = match_onsets(a_on, brake_onsets(p[:, 2], L["station"], rate))
            brakes[m]["actual"] += len(rows)
            brakes[m]["extra"] += extra
            for a, d in rows:
                if d is None:
                    brakes[m]["missed"] += 1
                else:
                    brakes[m]["errors"].append(dict(lap=k, at=a, d=d))
    avg = lambda rows: {c: float(np.mean([r[c] for r in rows])) if rows else float("nan") for c in CH}
    summary = dict(
        combo=combo,
        info=info,
        split=sp,
        train=tr,
        corners=cs,
        overall={m: avg(overall[m]) for m in MODELS},
        per_corner={m: {n: avg(v) for n, v in per_corner[m].items()} for m in MODELS},
        brakes={m: dict(
            actual=b["actual"], matched=len(b["errors"]), missed=b["missed"], extra=b["extra"],
            mean_abs_m=float(np.mean([abs(e["d"]) for e in b["errors"]])) if b["errors"] else float("nan"),
            mean_m=float(np.mean([e["d"] for e in b["errors"]])) if b["errors"] else float("nan"),
            errors=b["errors"]) for m, b in brakes.items()},
    )
    if draw:
        plots(summary, laps, P, refp, length, outdir)
    return summary


# ---------------------------------------------------------------- plots


def plots(S, laps, P, refp, length, outdir):
    combo, k = S["combo"], S["split"]["test"][0]
    L = laps[k]
    st = L["station"]
    fig, ax = plt.subplots(4, 1, figsize=(13, 9), sharex=True, gridspec_kw=dict(height_ratios=[1, 1.3, 1, 1]))
    ax[0].plot(st, L["state"][:, 0] * 3.6, color=COLOR["actual"], lw=1)
    ax[0].set_ylabel("speed km/h")
    for i, ch in enumerate(CH):
        a = ax[i + 1]
        a.plot(st, L["target"][:, i], color=COLOR["actual"], lw=1.6, label=LABEL["actual"])
        for m in MODELS:
            a.plot(st, P[f"lap{k}_{m}"][:, i], color=COLOR[m], lw=1, alpha=0.9, label=LABEL[m])
        a.set_ylabel(ch)
    for c in S["corners"]:
        for a in ax:
            a.axvspan(c["start"], c["end"], color="#000", alpha=0.04, lw=0)
        ax[0].text(c["apex"], ax[0].get_ylim()[1], c["name"], ha="center", va="bottom", fontsize=7)
    ax[1].legend(loc="upper right", fontsize=8, ncol=4)
    ax[-1].set_xlabel("metres along the line")
    fig.suptitle(f"{title(S)} — held-out lap {lap_label(S, k)}", fontsize=11)
    fig.tight_layout()
    fig.savefig(outdir / f"{combo}-trace.png", dpi=110)
    plt.close(fig)

    # Per-corner error, GRU vs MLP vs lookup.
    names = [c["name"] for c in S["corners"]]
    if names:
        fig, ax = plt.subplots(3, 1, figsize=(max(8, len(names) * 0.7), 7), sharex=True)
        w = 0.27
        x = np.arange(len(names))
        for i, ch in enumerate(CH):
            for j, m in enumerate(MODELS):
                ax[i].bar(x + (j - 1) * w, [S["per_corner"][m][n][ch] for n in names], w, color=COLOR[m], label=LABEL[m])
            ax[i].set_ylabel(f"{ch} error %")
        ax[0].legend(fontsize=8, ncol=3)
        ax[-1].set_xticks(x, names)
        fig.suptitle(f"{title(S)} — mean input error per corner (zone = 100 m before entry to exit), held-out laps", fontsize=10)
        fig.tight_layout()
        fig.savefig(outdir / f"{combo}-corners.png", dpi=110)
        plt.close(fig)

    # Braking points: model minus actual, per actual braking point.
    fig, ax = plt.subplots(figsize=(10, 3.6))
    for j, m in enumerate(MODELS):
        e = S["brakes"][m]["errors"]
        ax.scatter([r["at"] for r in e], [r["d"] for r in e], s=22, color=COLOR[m], label=f"{LABEL[m]} (mean |Δ| {S['brakes'][m]['mean_abs_m']:.1f} m)", alpha=0.85)
    ax.axhline(0, color="#000", lw=0.8)
    ax.set_xlabel("The driver's braking point, metres along the line")
    ax.set_ylabel("model − driver, m (+ = later)")
    ax.legend(fontsize=8)
    ax.set_title(f"{title(S)} — predicted vs actual braking points, held-out laps", fontsize=10)
    fig.tight_layout()
    fig.savefig(outdir / f"{combo}-braking.png", dpi=110)
    plt.close(fig)

    # Map: line with corners, the held-out lap coloured by GRU steering error.
    fig, ax = plt.subplots(figsize=(7, 7))
    ax.plot(refp[:, 0], refp[:, 1], color="#ccc", lw=4, zorder=0)
    e = np.abs(P[f"lap{k}_gru"][:, 0] - L["target"][:, 0]) / steer_range(L["target"]) * 100
    sc = ax.scatter(L["x"], L["z"], c=e, s=3, cmap="viridis", vmin=0, vmax=np.percentile(e, 98))
    for c in S["corners"]:
        i = int(c["apex"]) % len(refp)
        ax.annotate(c["name"], refp[i], fontsize=8, ha="center", va="center", bbox=dict(boxstyle="round,pad=0.15", fc="white", ec="#888", lw=0.5))
    ax.set_aspect("equal")
    ax.invert_yaxis()  # AC world: +z down the screen
    ax.set_xticks([])
    ax.set_yticks([])
    fig.colorbar(sc, ax=ax, shrink=0.7, label="GRU steering error, % of steering range")
    ax.set_title(f"{title(S)}\ncorners and GRU steering error", fontsize=10)
    fig.tight_layout()
    fig.savefig(outdir / f"{combo}-map.png", dpi=110)
    plt.close(fig)

    # Training curves.
    fig, ax = plt.subplots(figsize=(8, 3.2))
    for m in ("mlp", "gru"):
        h = S["train"]["models"][m]["history"]
        ax.plot([r["train"] for r in h], color=COLOR[m], lw=1, alpha=0.6, label=f"{m} train")
        ax.plot([r["val"] for r in h], color=COLOR[m], lw=1.6, ls="--", label=f"{m} val")
    ax.set_yscale("log")
    ax.set_xlabel("epoch")
    ax.set_ylabel("loss")
    ax.legend(fontsize=8, ncol=4)
    ax.set_title(f"{title(S)} — training", fontsize=10)
    fig.tight_layout()
    fig.savefig(outdir / f"{combo}-training.png", dpi=110)
    plt.close(fig)


def title(S):
    i = S["info"]
    return f"{i['track']}{' ' + i['layout'] if i['layout'] else ''} · {i['car']}"


def fmt_ms(ms):
    return f"{ms // 60000}:{(ms % 60000) / 1000:06.3f}"


def lap_label(S, k):
    m = next(l for l in S["info"]["laps"] if l["k"] == k)
    return f"#{m['id']} ({fmt_ms(m['lap_ms'])})"


# ---------------------------------------------------------------- report


def report(summaries, outdir, cmdline):
    L = []
    w = L.append
    w("# ML driver, phase 1 — imitation from the driver's laps\n")
    w(f"Generated {dt.datetime.now():%Y-%m-%d %H:%M} on the training PC. Part of #98. Reproduce with `{cmdline}` (see `ml/README.md`).\n")
    w("**What was tested.** For each of the track/car combos with the most player laps, two small networks learn to predict "
      "steering, throttle and brake from the car's speed, its offset and heading against the track's reference line, and "
      "the line's curvature over the next 200 m. They are checked **open loop** on laps they never saw: fed the driver's real "
      "state at each moment, how close are their inputs to his? The baseline, *lookup*, is no model at all: the average "
      "input of the training laps at the same metre of track. Beating it means the network reacts to where the car "
      "actually is, not just to where it is on the lap.\n")
    w("Errors: steering as % of the held-out lap's steering range (1st–99th percentile); throttle and brake in % pedal. "
      "Braking points: the driver's brake applications (brake above 15% after half a second off it) matched to the model's "
      "within 80 m; + means the model brakes later.\n")
    w("## Summary\n")
    seeds = len(summaries[0].get("seeds", [None]))
    w(f"Each network was trained {seeds} times (seeds 0..{seeds - 1}); errors are the mean over seeds, ± half the spread. "
      "Lookup has no randomness. Plots and per-corner tables are from seed 0.\n")
    w("| Combo | laps (train/val/test) | model | steer err | throttle err | brake err | braking point mean abs | missed / extra |")
    w("|---|---|---|---|---|---|---|---|")
    for S in summaries:
        sp = S["split"]
        for m in MODELS:
            runs = [r["overall"][m] for r in S.get("seeds", [S])]
            br = [r["brakes"][m] for r in S.get("seeds", [S])]
            def cell(vals, unit, sign=False):
                v = np.array(vals, dtype=float)
                mid = f"{v.mean():+.1f}" if sign else f"{v.mean():.1f}"
                return mid + unit + (f" ±{(v.max() - v.min()) / 2:.1f}" if len(v) > 1 and m != "lookup" else "")
            b = S["brakes"][m]
            w(f"| {title(S)} | {len(sp['train'])}/{len(sp['val'])}/{len(sp['test'])} | {m} | "
              f"{cell([r['steer'] for r in runs], '%')} | {cell([r['gas'] for r in runs], '%')} | {cell([r['brake'] for r in runs], '%')} | "
              f"{cell([r['mean_abs_m'] for r in br], ' m')} (bias {cell([r['mean_m'] for r in br], ' m', True)}) | "
              f"{np.mean([r['missed'] for r in br]):.1f}/{np.mean([r['extra'] for r in br]):.1f} of {b['actual']} |")
    w("")
    w("## Findings\n")
    for line in findings(summaries):
        w(f"- {line}")
    w("- Read across combos: the gain over the lookup is largest on throttle and brake, where the networks react to the "
      "car's actual speed rather than the lap's average, and small on steering, where a same-driver average is already "
      "close. That is the expected shape for imitation of one driver; it is a starting policy for phase 2, not a faster one.")
    w("- Corners on the EVO line (built from driven laps, not an AI file) include a few artefacts near the start line, "
      "where that line's seam bends it; their near-zero errors are those.")
    w("")
    for S in summaries:
        i, c = S["info"], S["combo"]
        tr = S["train"]
        w(f"## {title(S)}\n")
        w(f"Game `{i['game']}`. Reference line: {i['ref_source']}, {i['ref_length_m']:.0f} m. "
          f"Test laps: {', '.join(lap_label(S, k) for k in S['split']['test'])}. "
          f"Validation (early stopping): {', '.join(lap_label(S, k) for k in S['split']['val'])}. "
          f"Trained on {tr['device_name']}.\n")
        w("| model | parameters | epochs | train time | inference (1 step) |")
        w("|---|---|---|---|---|")
        for m in ("mlp", "gru"):
            t = tr["models"][m]
            w(f"| {m} | {t['params']:,} | {t['epochs']} | {t['train_seconds']} s | {t['latency_ms']} ms |")
        w("")
        w(f"![trace]({c}-trace.png)\n")
        w(f"![map]({c}-map.png)\n")
        if S["corners"]:
            w("Per corner (corners found from the line's curvature, radius under 200 m; numbered from the start line, "
              "not the track's own turn numbers):\n")
            w("| corner | radius | lookup steer / brake | MLP steer / brake | GRU steer / brake |")
            w("|---|---|---|---|---|")
            for cn in S["corners"]:
                n = cn["name"]
                cells = [f"{S['per_corner'][m][n]['steer']:.1f}% / {S['per_corner'][m][n]['brake']:.1f}%" for m in MODELS]
                w(f"| {n} ({'L' if cn['left'] else 'R'}) | {cn['radius']:.0f} m | " + " | ".join(cells) + " |")
            w("")
            w(f"![corners]({c}-corners.png)\n")
        w(f"![braking]({c}-braking.png)\n")
        w(f"![training]({c}-training.png)\n")
    w("## Limits\n")
    w("- About ten laps per combo, all the driver's. The networks see a few thousand samples of one driver's style, so "
      "they imitate it; they cannot beat it yet.")
    w("- Open loop only: errors do not compound here. A model that drives (phase 2, uinput) feeds on its own mistakes, "
      "and a 5% steering error held for a second puts the car off the line. Expect closed loop to be harder than these numbers.")
    w("- No grip or yaw-rate input: the stored samples carry speed, inputs and position, not the car's slip, so the "
      "model cannot see a slide coming. Heading is taken from the path.")
    w("- The EVO reference line is the server's line built from driven laps, not a game AI line.")
    (outdir / "report.md").write_text("\n".join(L) + "\n")


def mean_overall(S):
    runs = S.get("seeds", [S])
    return {m: {ch: float(np.mean([r["overall"][m][ch] for r in runs])) for ch in CH} for m in MODELS}


def findings(summaries):
    out = []
    for S in summaries:
        o = mean_overall(S)
        best = min(("mlp", "gru"), key=lambda m: o[m]["steer"] + o[m]["brake"] + o[m]["gas"])
        base = o["lookup"]
        bo = o[best]
        gain = lambda ch: (base[ch] - bo[ch]) / base[ch] * 100 if base[ch] > 0 else 0
        runs = S.get("seeds", [S])
        b = dict(mean_abs_m=float(np.mean([r["brakes"][best]["mean_abs_m"] for r in runs])),
                 missed=float(np.mean([r["brakes"][best]["missed"] for r in runs])), actual=S["brakes"][best]["actual"])
        bb = S["brakes"]["lookup"]
        worst = None
        if S["corners"]:
            worst = max(S["corners"], key=lambda c: S["per_corner"][best][c["name"]]["steer"] + S["per_corner"][best][c["name"]]["brake"])
        s = (f"**{title(S)}**: {best.upper()} is the better network — steering {bo['steer']:.1f}% vs lookup {base['steer']:.1f}% "
             f"({abs(gain('steer')):.0f}% {'lower' if gain('steer') >= 0 else 'higher'}), throttle {bo['gas']:.1f}% vs {base['gas']:.1f}%, brake {bo['brake']:.1f}% vs {base['brake']:.1f}%. "
             f"Braking points within {b['mean_abs_m']:.1f} m on average (lookup {bb['mean_abs_m']:.1f} m), "
             f"{b['missed']:.1f} of {b['actual']} missed (mean over seeds).")
        if worst:
            s += f" Hardest corner: {worst['name']} (radius {worst['radius']:.0f} m)."
        out.append(s)
    return out


def main():
    ap = argparse.ArgumentParser(description="Evaluate on held-out laps and write the report")
    ap.add_argument("--data", type=Path, default=Path("data"))
    ap.add_argument("--runs", type=Path, nargs="+", default=[Path("runs")], help="one run directory per seed; plots from the first")
    ap.add_argument("--reports", type=Path, default=Path("reports"))
    ap.add_argument("--name", default=dt.date.today().isoformat())
    ap.add_argument("--cmdline", default="ml/run.sh")
    a = ap.parse_args()
    outdir = a.reports / a.name
    outdir.mkdir(parents=True, exist_ok=True)
    summaries = []
    for combo in json.loads((a.data / "manifest.json").read_text()):
        S = evaluate_combo(a.data, a.runs[0], combo, outdir)
        S["seeds"] = [S] + [evaluate_combo(a.data, r, combo, outdir, draw=False) for r in a.runs[1:]]
        summaries.append(S)
    report(summaries, outdir, a.cmdline)
    slim = [{k: v for k, v in S.items() if k not in ("train", "seeds")} | {"seed_overall": [r["overall"] for r in S["seeds"]], "seed_brakes": [{m: {kk: vv for kk, vv in b.items() if kk != "errors"} for m, b in r["brakes"].items()} for r in S["seeds"]]} | {"train": {m: {kk: vv for kk, vv in t.items() if kk != "history"} for m, t in S["train"]["models"].items()}} for S in summaries]
    (outdir / "metrics.json").write_text(json.dumps(slim, indent=1, default=float))
    print("report:", outdir / "report.md")


if __name__ == "__main__":
    main()
