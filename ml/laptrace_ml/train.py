"""Train the imitation models for each combo the dataset builder wrote.

Two small networks per track/car combo, predicting (steer, gas, brake) from the
car's state and the next 200 m of the line:
  mlp  the current sample only
  gru  the last second of samples (RATE_HZ steps)
plus a non-learned baseline, "lookup": the training laps' average input at the
same metre of track. A model that cannot beat that has learned nothing a lookup
table does not already know.

Split, per combo, by recording order k: test = laps with k % 5 == 2 (held out,
never seen in training or early stopping), val = the first k % 5 == 4 lap
(early stopping), train = the rest.

The GPU is chosen by name (default "3070", the spare card in the training PC); the
5070 Ti ran other GPU jobs and is never used.
"""

from __future__ import annotations

import argparse
import json
import time
from pathlib import Path

import numpy as np
import torch
import torch.nn as nn

SEQ = 30  # GRU window: 1 s at 30 Hz
LOOKUP_BIN_M = 5.0
LOSS_W = torch.tensor([1.0, 4.0, 4.0])  # steer (z-scored), gas, brake (0..1)


def pick_device(name: str) -> torch.device:
    if name == "cpu":
        return torch.device("cpu")
    if not torch.cuda.is_available():
        raise SystemExit("CUDA is not available (use --gpu cpu to train on the CPU)")
    for i in range(torch.cuda.device_count()):
        if name.lower() in torch.cuda.get_device_name(i).lower():
            return torch.device(f"cuda:{i}")
    names = [torch.cuda.get_device_name(i) for i in range(torch.cuda.device_count())]
    raise SystemExit(f"no CUDA device matching {name!r}: {names}")


def split(meta: list[dict]) -> dict[str, list[int]]:
    ks = [m["k"] for m in meta]
    test = [k for k in ks if k % 5 == 2]
    val = [k for k in ks if k % 5 == 4][:1]
    train = [k for k in ks if k not in test and k not in val]
    return dict(train=train, val=val, test=test)


def load(data: Path, combo: str):
    info = json.loads((data / f"{combo}.json").read_text())
    z = np.load(data / f"{combo}.npz")
    laps = {}
    for m in info["laps"]:
        k = m["k"]
        laps[k] = {n: z[f"lap{k}_{n}"] for n in ("state", "ahead", "target", "station", "t", "x", "z")}
    return info, laps


def inputs(lap) -> np.ndarray:
    return np.concatenate([lap["state"], lap["ahead"]], axis=1)


class Norm:
    def __init__(self, laps, ks):
        X = np.concatenate([inputs(laps[k]) for k in ks])
        Y = np.concatenate([laps[k]["target"] for k in ks])
        self.mu = X.mean(0)
        self.sd = X.std(0) + 1e-6
        # Curvature columns share one scale so their shape ahead is preserved.
        self.sd[3:] = X[:, 3:].std() + 1e-6
        self.mu[3:] = 0.0
        self.steer_mu = float(Y[:, 0].mean())
        self.steer_sd = float(Y[:, 0].std() + 1e-6)

    def x(self, X):
        return (X - self.mu) / self.sd

    def y(self, Y):
        Y = Y.copy()
        Y[:, 0] = (Y[:, 0] - self.steer_mu) / self.steer_sd
        return Y

    def y_inv(self, Y):
        Y = Y.copy()
        Y[:, 0] = Y[:, 0] * self.steer_sd + self.steer_mu
        return Y

    def state(self):
        return dict(mu=self.mu.tolist(), sd=self.sd.tolist(), steer_mu=self.steer_mu, steer_sd=self.steer_sd)


class MLP(nn.Module):
    def __init__(self, d_in, hidden=128):
        super().__init__()
        self.net = nn.Sequential(nn.Linear(d_in, hidden), nn.GELU(), nn.Linear(hidden, hidden), nn.GELU(), nn.Linear(hidden, 3))

    def forward(self, x):  # x: (B, d) or (B, T, d) -> uses the last step
        if x.dim() == 3:
            x = x[:, -1]
        return head(self.net(x))


class GRU(nn.Module):
    def __init__(self, d_in, hidden=96):
        super().__init__()
        self.gru = nn.GRU(d_in, hidden, batch_first=True)
        self.out = nn.Sequential(nn.Linear(hidden + d_in, 64), nn.GELU(), nn.Linear(64, 3))

    def forward(self, x):  # (B, T, d)
        h, _ = self.gru(x)
        return head(self.out(torch.cat([h[:, -1], x[:, -1]], dim=1)))


def head(o):
    # steer: z-scored, unbounded; gas and brake: 0..1.
    return torch.cat([o[:, :1], torch.sigmoid(o[:, 1:])], dim=1)


def windows(X: np.ndarray) -> np.ndarray:
    """(n, d) -> (n, SEQ, d): each step with the second before it (edge-padded)."""
    pad = np.concatenate([np.repeat(X[:1], SEQ - 1, axis=0), X])
    idx = np.arange(len(X))[:, None] + np.arange(SEQ)[None, :]
    return pad[idx]


def tensors(laps, ks, norm, dev):
    X = np.concatenate([windows(norm.x(inputs(laps[k]))) for k in ks]).astype(np.float32)
    Y = np.concatenate([norm.y(laps[k]["target"]) for k in ks]).astype(np.float32)
    return torch.from_numpy(X).to(dev), torch.from_numpy(Y).to(dev)


def loss_fn(p, y):
    return (((p - y) ** 2).mean(0) * LOSS_W.to(p.device)).sum()


def fit(kind, Xtr, Ytr, Xva, Yva, dev, epochs, seed):
    torch.manual_seed(seed)
    d = Xtr.shape[-1]
    model = (MLP(d) if kind == "mlp" else GRU(d)).to(dev)
    opt = torch.optim.AdamW(model.parameters(), lr=2e-3, weight_decay=1e-3)
    sched = torch.optim.lr_scheduler.CosineAnnealingLR(opt, epochs)
    best, best_state, hist, patience = float("inf"), None, [], 0
    bs = 512
    for ep in range(epochs):
        model.train()
        perm = torch.randperm(len(Xtr), device=dev)
        tot = 0.0
        for a in range(0, len(Xtr), bs):
            i = perm[a : a + bs]
            # Small input noise: the model must not lean on one exact trace.
            x = Xtr[i] + 0.03 * torch.randn_like(Xtr[i])
            loss = loss_fn(model(x), Ytr[i])
            opt.zero_grad()
            loss.backward()
            opt.step()
            tot += loss.item() * len(i)
        sched.step()
        model.eval()
        with torch.no_grad():
            vl = loss_fn(model(Xva), Yva).item()
        hist.append(dict(epoch=ep, train=tot / len(Xtr), val=vl))
        if vl < best - 1e-5:
            best, patience = vl, 0
            best_state = {k: v.detach().clone() for k, v in model.state_dict().items()}
        else:
            patience += 1
            if patience >= 40:
                break
    model.load_state_dict(best_state)
    return model, hist


def lookup_table(laps, ks, length):
    nb = int(np.ceil(length / LOOKUP_BIN_M))
    acc = np.zeros((nb, 3))
    cnt = np.zeros(nb)
    for k in ks:
        b = (np.floor(laps[k]["station"] / LOOKUP_BIN_M).astype(int)) % nb
        np.add.at(acc, b, laps[k]["target"])
        np.add.at(cnt, b, 1)
    tab = acc / np.maximum(cnt, 1)[:, None]
    # Fill empty bins from their neighbours.
    for i in np.where(cnt == 0)[0]:
        j = np.argmin(np.abs(np.where(cnt > 0)[0] - i))
        tab[i] = tab[np.where(cnt > 0)[0][j]]
    return tab


def run_combo(data: Path, out: Path, combo: str, dev, epochs: int, seed: int):
    info, laps = load(data, combo)
    sp = split(info["laps"])
    norm = Norm(laps, sp["train"])
    Xtr, Ytr = tensors(laps, sp["train"], norm, dev)
    Xva, Yva = tensors(laps, sp["val"], norm, dev)
    res = dict(combo=combo, split=sp, device=str(dev), device_name=torch.cuda.get_device_name(dev) if dev.type == "cuda" else "cpu", norm=norm.state(), models={})
    preds = {}
    tab = lookup_table(laps, sp["train"], info["ref_length_m"])
    nb = len(tab)
    for k in sp["test"] + sp["val"]:
        b = (np.floor(laps[k]["station"] / LOOKUP_BIN_M).astype(int)) % nb
        preds[f"lap{k}_lookup"] = tab[b].astype(np.float32)
    for kind in ("mlp", "gru"):
        t0 = time.time()
        model, hist = fit(kind, Xtr, Ytr, Xva, Yva, dev, epochs, seed)
        secs = time.time() - t0
        model.eval()
        for k in sp["test"] + sp["val"]:
            Xk, _ = tensors(laps, [k], norm, dev)
            with torch.no_grad():
                p = model(Xk).cpu().numpy()
            preds[f"lap{k}_{kind}"] = norm.y_inv(p).astype(np.float32)
        # Inference latency for one sample (batch of 1), as the live loop would call it.
        x1 = Xtr[:1]
        with torch.no_grad():
            for _ in range(20):
                model(x1)
            if dev.type == "cuda":
                torch.cuda.synchronize(dev)
            t1 = time.perf_counter()
            for _ in range(200):
                model(x1)
            if dev.type == "cuda":
                torch.cuda.synchronize(dev)
        lat_ms = (time.perf_counter() - t1) / 200 * 1000
        params = sum(p.numel() for p in model.parameters())
        torch.save(dict(kind=kind, state=model.state_dict(), norm=norm.state(), d_in=Xtr.shape[-1], seq=SEQ), out / f"{combo}.{kind}.pt")
        res["models"][kind] = dict(params=params, train_seconds=round(secs, 1), epochs=len(hist), best_val=min(h["val"] for h in hist), latency_ms=round(lat_ms, 3), history=hist)
        print(f"{combo} {kind}: {params} params, {len(hist)} epochs in {secs:.0f} s, val {res['models'][kind]['best_val']:.4f}, {lat_ms:.2f} ms/step")
    np.savez_compressed(out / f"{combo}.preds.npz", **preds)
    (out / f"{combo}.train.json").write_text(json.dumps(res, indent=1))


def main():
    ap = argparse.ArgumentParser(description="Train the imitation models (see module doc)")
    ap.add_argument("--data", type=Path, default=Path("data"))
    ap.add_argument("--out", type=Path, default=Path("runs"))
    ap.add_argument("--gpu", default="3070", help='CUDA device name substring, or "cpu"')
    ap.add_argument("--epochs", type=int, default=300)
    ap.add_argument("--seed", type=int, default=0)
    a = ap.parse_args()
    a.out.mkdir(parents=True, exist_ok=True)
    dev = pick_device(a.gpu)
    print("device:", dev, torch.cuda.get_device_name(dev) if dev.type == "cuda" else "")
    for combo in json.loads((a.data / "manifest.json").read_text()):
        run_combo(a.data, a.out, combo, dev, a.epochs, a.seed)


if __name__ == "__main__":
    main()
