"""DSP structure route: bar-level self-similarity novelty on a given bar grid.

usage: python -I structure_dsp.py <apple_dir> <tracks.txt> <out.json>

The bar grid comes from Apple's output here, to isolate the structure method
from beat tracking. Beat This! cost is measured separately.
"""
import json, sys, glob, os
import numpy as np, librosa
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from common import *

SRL = 22050; HOP = 512

def bar_features(y, beats, bars):
    S = np.abs(librosa.stft(y, n_fft=2048, hop_length=HOP)) ** 2
    mel = librosa.power_to_db(librosa.feature.melspectrogram(S=S, sr=SRL, n_mels=40))
    chroma = librosa.feature.chroma_stft(S=S, sr=SRL)
    rms = librosa.power_to_db(S.sum(0, keepdims=True) + 1e-10)
    F = np.vstack([mel, chroma * 10, rms])
    times = librosa.frames_to_time(np.arange(F.shape[1]), sr=SRL, hop_length=HOP)
    edges = np.append(bars, bars[-1] + (bars[-1] - bars[-2]))
    out = []
    for a, b in zip(edges[:-1], edges[1:]):
        m = (times >= a) & (times < b)
        out.append(F[:, m].mean(1) if m.any() else F[:, -1])
    X = np.array(out)
    X = (X - X.mean(0)) / (X.std(0) + 1e-6)
    return X

def novelty(X, L):
    n = len(X)
    d = np.linalg.norm(X[:, None] - X[None], axis=2)
    ssm = np.exp(-d / (np.median(d) + 1e-9))
    k = np.ones((2 * L, 2 * L)); k[:L, L:] = -1; k[L:, :L] = -1
    nov = np.zeros(n)
    P = np.pad(ssm, L, mode="edge")
    for i in range(n):
        nov[i] = (P[i:i + 2 * L, i:i + 2 * L] * k).sum()
    return nov / (L * L)

def pick(nov, min_dist, thr_sigma=0.3, grid=None, gw=0.5):
    z = (nov - nov.mean()) / (nov.std() + 1e-9)
    if grid:
        ph = max(range(grid), key=lambda p: z[p::grid].sum())
        z = z + gw * ((np.arange(len(z)) - ph) % grid == 0)
    cand = [i for i in range(1, len(z) - 1) if z[i] >= z[i - 1] and z[i] > z[i + 1] and z[i] > thr_sigma]
    cand.sort(key=lambda i: -z[i])
    keep = []
    for i in cand:
        if all(abs(i - j) >= min_dist for j in keep): keep.append(i)
    return sorted(keep)

def run(ap, y):
    X = bar_features(y, ap["beats"], ap["bars"])
    res = {}
    for name, L, md, grid in (("sec", 8, 8, None), ("sec_grid", 8, 8, 8), ("seg", 4, 4, None)):
        nov = novelty(X, L)
        idx = pick(nov, md, grid=grid)
        res[name] = sorted(set([0.0] + [float(ap["bars"][i]) for i in idx]))
    return res

def null_grid(ap, n):
    return [float(b) for b in ap["bars"][::n]]

if __name__ == "__main__":
    adir, tracks, out = sys.argv[1:4]
    paths = open(tracks).read().split("\n")
    rows = []
    for i in range(len(paths)):
        f = f"{adir}/{i}/0.json"
        if not os.path.exists(f): continue
        ap = load_apple(f)
        with Meter() as md: y = librosa.resample(decode(ap["path"], 44100), orig_sr=44100, target_sr=SRL)
        with Meter() as m: res = run(ap, y)
        row = {"i": i, "dur": ap["dur"], "bpm": ap["bpm"], "n_bars": len(ap["bars"]), "cost": m.result, "decode_cost": md.result,
               "apple_n": {k: len(ap[k]) for k in ("sections", "segments", "phrases")}}
        for tol in (0.5, 2.0):
            for refname in ("sections", "segments"):
                ref = ap[refname]
                cands = {"dsp_sec": res["sec"], "dsp_sec_grid": res["sec_grid"], "dsp_seg": res["seg"],
                         "null16": null_grid(ap, 16), "null8": null_grid(ap, 8), "null4": null_grid(ap, 4)}
                for cn, est in cands.items():
                    f1, p, r = match_f(ref, est, tol)
                    row[f"{cn}|{refname}|{tol}"] = {"f1": f1, "p": p, "r": r, "n": len(est)}
        rows.append(row); print(i, "ok", flush=True)
    json.dump(rows, open(out, "w"))
