"""Ablation study for section boundary detection on the Beat This! bar grid.

Measures which changes between the shipped detector (beats.rs) and the prototype
(structure_dsp.py) actually earn the F1 gain on held-out tracks 25-49.

usage: python -I ablate_structure.py <apple_dir> <tracks.txt> <shipped_dir> <out.json>
"""
import itertools
import json
import os
import sys
import numpy as np
import librosa

sys.path.insert(0, os.path.abspath("engineering/spikes/music-analysis-alternatives"))
from common import load_apple, decode, match_f

SRL = 22050
HOP = 512


def zscore(X):
    return (X - X.mean(0)) / (X.std(0) + 1e-6)


def agg_bars(F, times, bars):
    edges = np.append(bars, bars[-1] + (bars[-1] - bars[-2]))
    out = []
    for a, b in zip(edges[:-1], edges[1:]):
        m = (times >= a) & (times < b)
        out.append(F[:, m].mean(1) if m.any() else F[:, -1])
    return np.array(out, dtype=np.float64)


def extract_4hz_features(y44, sr, bars):
    """Exact 4 Hz hop (0.25 s, FFT=2048) features matching CoarseFeatureExtractor in beats.rs."""
    hop = max(int(round(sr * 0.25)), 2048)
    n_fft = 2048
    win = np.hanning(n_fft).astype(np.float32)
    freqs = np.fft.rfftfreq(n_fft, d=1.0 / sr)
    sub_mask = (freqs >= 20.0) & (freqs <= 120.0)
    high_mask = freqs >= 2500.0

    # Precompute 8 and 16 log-spaced band masks (30 Hz to 16 kHz)
    def make_bands(nb):
        edges = np.geomspace(30.0, min(16000.0, sr * 0.49), nb + 1)
        masks = []
        for lo, hi in zip(edges[:-1], edges[1:]):
            m = (freqs >= lo) & (freqs < hi)
            if not m.any():
                idx = int(np.argmin(np.abs(freqs - 0.5 * (lo + hi))))
                m = np.zeros_like(freqs, dtype=bool)
                m[idx] = True
            masks.append(m)
        return masks

    b8_masks = make_bands(8)
    b16_masks = make_bands(16)
    mel_fb = librosa.filters.mel(sr=sr, n_fft=n_fft, n_mels=40)

    n_frames = len(y44) // hop
    if n_frames == 0:
        n_frames = 1
    times = np.arange(n_frames, dtype=np.float64) * 0.25

    coarse3 = np.zeros((3, n_frames), dtype=np.float64)
    bands8 = np.zeros((8, n_frames), dtype=np.float64)
    bands16 = np.zeros((16, n_frames), dtype=np.float64)
    mel40 = np.zeros((41, n_frames), dtype=np.float64)

    for fi in range(n_frames):
        seg = y44[fi * hop : fi * hop + hop]
        rms = float(np.sqrt(np.mean(seg * seg))) if len(seg) else 0.0
        frame = seg[:n_fft]
        if len(frame) < n_fft:
            frame = np.pad(frame, (0, n_fft - len(frame)))
        spec = np.fft.rfft(frame * win)
        mag2 = (spec.real ** 2 + spec.imag ** 2).astype(np.float64)
        tot = mag2.sum()
        sub = np.sqrt(mag2[sub_mask].sum())
        high_ratio = float(np.clip(np.sqrt(mag2[high_mask].sum() / tot), 0.0, 1.0)) if tot > 1e-9 else 0.0
        coarse3[:, fi] = [rms, sub, high_ratio]
        for bi, m in enumerate(b8_masks):
            bands8[bi, fi] = np.log10(mag2[m].sum() + 1e-10)
        for bi, m in enumerate(b16_masks):
            bands16[bi, fi] = np.log10(mag2[m].sum() + 1e-10)
        mel40[:40, fi] = 10.0 * np.log10(np.maximum(mel_fb @ mag2, 1e-10))
        mel40[40, fi] = 10.0 * np.log10(tot + 1e-10)

    return {
        "coarse3": zscore(agg_bars(coarse3, times, bars)),
        "bands8_4hz": zscore(agg_bars(bands8, times, bars)),
        "bands16_4hz": zscore(agg_bars(bands16, times, bars)),
        "mel40_4hz": zscore(agg_bars(mel40, times, bars)),
    }


def extract_proto_features(y22, bars):
    S = np.abs(librosa.stft(y22, n_fft=2048, hop_length=HOP)) ** 2
    mel = librosa.power_to_db(librosa.feature.melspectrogram(S=S, sr=SRL, n_mels=40))
    chroma = librosa.feature.chroma_stft(S=S, sr=SRL)
    rms = librosa.power_to_db(S.sum(0, keepdims=True) + 1e-10)
    times = librosa.frames_to_time(np.arange(S.shape[1]), sr=SRL, hop_length=HOP)
    return {
        "mel40": zscore(agg_bars(np.vstack([mel, rms]), times, bars)),
        "chroma12": zscore(agg_bars(np.vstack([chroma, rms]), times, bars)),
        "mel40_chroma12": zscore(agg_bars(np.vstack([mel, chroma * 10, rms]), times, bars)),
    }


def novelty(X, L, sim="exp"):
    n = len(X)
    if sim == "exp":
        d = np.linalg.norm(X[:, None] - X[None], axis=2)
        ssm = np.exp(-d / (np.median(d) + 1e-9))
    elif sim == "cosine":
        norms = np.linalg.norm(X, axis=1, keepdims=True) + 1e-9
        Xn = X / norms
        ssm = Xn @ Xn.T
    else:
        raise ValueError(sim)
    k = np.ones((2 * L, 2 * L))
    k[:L, L:] = -1
    k[L:, :L] = -1
    nov = np.zeros(n)
    P = np.pad(ssm, L, mode="edge")
    for i in range(n):
        nov[i] = (P[i : i + 2 * L, i : i + 2 * L] * k).sum()
    return nov / (L * L)


def pick(nov, min_dist=8, thr_sigma=-0.5, grid=None, gw=0.5, mode="sorted", thr_mode="z"):
    if thr_mode == "z":
        z = (nov - nov.mean()) / (nov.std() + 1e-9)
        thr = thr_sigma
    elif thr_mode == "mean":
        z = nov.copy()
        thr = nov.mean() * thr_sigma
    else:
        raise ValueError(thr_mode)
    if grid:
        ph = max(range(grid), key=lambda p: z[p::grid].sum())
        z = z + gw * ((np.arange(len(z)) - ph) % grid == 0)
    cand = [
        i
        for i in range(1, len(z) - 1)
        if z[i] >= z[i - 1] and z[i] > z[i + 1] and z[i] > thr
    ]
    if mode == "sorted":
        cand.sort(key=lambda i: -z[i])
        keep = []
        for i in cand:
            if all(abs(i - j) >= min_dist for j in keep):
                keep.append(i)
        return sorted(keep)
    elif mode == "greedy_lr":
        keep = [0]
        for i in cand:
            if i - keep[-1] >= min_dist:
                keep.append(i)
        return keep[1:]
    else:
        raise ValueError(mode)


def to_times(bars, idx):
    return sorted(set([0.0] + [float(bars[j]) for j in idx]))


def eval_rows(rows, est_of):
    out = {}
    for tol in (0.5, 2.0):
        r = [match_f(d["ap"]["sections"], est_of(d), tol) + (len(est_of(d)),) for d in rows]
        f, p, rc, n = np.mean(np.array(r), axis=0)
        out[str(tol)] = dict(f1=float(f), precision=float(p), recall=float(rc), boundaries=float(n))
    return out


def paired_ci(rows, est_a, est_b, tol):
    diff = np.array([
        match_f(d["ap"]["sections"], est_a(d), tol)[0] - match_f(d["ap"]["sections"], est_b(d), tol)[0]
        for d in rows
    ])
    boot = np.random.default_rng(0).choice(diff, (10000, len(diff))).mean(1)
    return [float(diff.mean()), float(np.percentile(boot, 2.5)), float(np.percentile(boot, 97.5))]


def main():
    adir, tracks, sdir, out = sys.argv[1:5]
    paths = [p for p in open(tracks).read().splitlines() if p.strip()]
    data = []
    for i in range(len(paths)):
        f = f"{adir}/{i}/0.json"
        sf = f"{sdir}/{i}.json"
        if not os.path.exists(f) or not os.path.exists(sf):
            continue
        ap = load_apple(f)
        sh = json.load(open(sf))
        bars = sh["downbeats"] if len(sh["downbeats"]) >= 4 else sh["beats"][::4]
        if len(bars) < 4:
            bars = np.arange(0.0, ap["dur"], 2.0)
        bars = np.array(bars, float)
        y44 = decode(ap["path"], 44100)
        y22 = librosa.resample(y44, orig_sr=44100, target_sr=SRL)
        feats = {}
        feats.update(extract_4hz_features(y44, 44100, bars))
        feats.update(extract_proto_features(y22, bars))
        data.append(dict(i=i, ap=ap, bars=bars, shipped=sh["phrase_boundaries"], feats=feats))
        print(f"loaded {i}", flush=True)

    train = [d for d in data if d["i"] < 25]
    test = [d for d in data if d["i"] >= 25]
    print(f"\ntrain={len(train)}, test={len(test)}\n")

    # Precompute novelties for all features, L in (4, 8), sim in ("exp", "cosine")
    for d in data:
        d["nov"] = {}
        for fn, X in d["feats"].items():
            for L in (4, 8):
                for sim in ("exp", "cosine"):
                    d["nov"][(fn, L, sim)] = novelty(X, L, sim=sim)

    def make_fn(fn, L=8, sim="exp", thr=-0.5, grid=16, gw=0.5, mode="sorted", thr_mode="z"):
        return lambda d: to_times(
            d["bars"],
            pick(d["nov"][(fn, L, sim)], min_dist=8, thr_sigma=thr, grid=grid, gw=gw, mode=mode, thr_mode=thr_mode),
        )

    shipped_fn = lambda d: d["shipped"]

    # 1. Fixed prototype config across feature sets (both with and without grid bonus)
    experiments = [
        ("shipped (beats.rs)", shipped_fn),
        # Leave-one-out from full prototype (mel40_chroma12, L=8, exp, thr=-0.5, grid=16/0.5, sorted)
        ("proto full (mel40+chr12, L8, exp, z-0.5, g16/0.5)", make_fn("mel40_chroma12", L=8, sim="exp", thr=-0.5, grid=16, gw=0.5)),
        ("  - drop chroma (mel40, L8, exp, z-0.5, g16/0.5)", make_fn("mel40", L=8, sim="exp", thr=-0.5, grid=16, gw=0.5)),
        ("  - drop mel (chroma12, L8, exp, z-0.5, g16/0.5)", make_fn("chroma12", L=8, sim="exp", thr=-0.5, grid=16, gw=0.5)),
        ("  - drop grid (mel40+chr12, L8, exp, z-0.5, no grid)", make_fn("mel40_chroma12", L=8, sim="exp", thr=-0.5, grid=None, gw=0.0)),
        ("  - L=4 instead of L=8 (mel40+chr12, L4, g16/0.5)", make_fn("mel40_chroma12", L=4, sim="exp", thr=-0.5, grid=16, gw=0.5)),
        ("  - cosine instead of exp (mel40+chr12, L8, cos)", make_fn("mel40_chroma12", L=8, sim="cosine", thr=-0.5, grid=16, gw=0.5)),
        ("  - greedy_lr instead of sorted (mel40+chr12, L8)", make_fn("mel40_chroma12", L=8, sim="exp", thr=-0.5, grid=16, gw=0.5, mode="greedy_lr")),
        ("  - thr=0.3 instead of -0.5 (mel40+chr12, L8)", make_fn("mel40_chroma12", L=8, sim="exp", thr=0.3, grid=16, gw=0.5)),
        # Cheap 4 Hz features (same hop & FFT as CoarseFeatureExtractor!)
        ("4Hz coarse3 (L8, exp, z-0.5, g16/0.5)", make_fn("coarse3", L=8, sim="exp", thr=-0.5, grid=16, gw=0.5)),
        ("4Hz coarse3 (L8, exp, z-0.5, no grid)", make_fn("coarse3", L=8, sim="exp", thr=-0.5, grid=None, gw=0.0)),
        ("4Hz coarse3 (L4, exp, z-0.5, g16/0.5)", make_fn("coarse3", L=4, sim="exp", thr=-0.5, grid=16, gw=0.5)),
        ("4Hz bands8  (L8, exp, z-0.5, g16/0.5)", make_fn("bands8_4hz", L=8, sim="exp", thr=-0.5, grid=16, gw=0.5)),
        ("4Hz bands8  (L8, exp, z-0.5, no grid)", make_fn("bands8_4hz", L=8, sim="exp", thr=-0.5, grid=None, gw=0.0)),
        ("4Hz bands16 (L8, exp, z-0.5, g16/0.5)", make_fn("bands16_4hz", L=8, sim="exp", thr=-0.5, grid=16, gw=0.5)),
        ("4Hz mel40   (L8, exp, z-0.5, g16/0.5)", make_fn("mel40_4hz", L=8, sim="exp", thr=-0.5, grid=16, gw=0.5)),
        ("4Hz mel40   (L8, exp, z-0.5, no grid)", make_fn("mel40_4hz", L=8, sim="exp", thr=-0.5, grid=None, gw=0.0)),
        ("4Hz bands16 (L8, cos, z-0.5, g16/0.5)", make_fn("bands16_4hz", L=8, sim="cosine", thr=-0.5, grid=16, gw=0.5)),
    ]

    results = {}
    print(f"{'Experiment':52s} | {'±0.5s F1':>8s} | {'±2.0s F1':>8s} | {'P/R (2s)':>9s} | {'n':>4s} | {'Δ2s vs ship (95% CI)'}")
    print("-" * 115)
    for name, fn in experiments:
        sc = eval_rows(test, fn)
        ci2 = paired_ci(test, fn, shipped_fn, 2.0)
        ci05 = paired_ci(test, fn, shipped_fn, 0.5)
        results[name] = {"test": sc, "delta_vs_shipped_0.5": ci05, "delta_vs_shipped_2.0": ci2}
        s05, s2 = sc["0.5"], sc["2.0"]
        print(
            f"{name:52s} | {s05['f1']:8.3f} | {s2['f1']:8.3f} | {s2['precision']:.2f}/{s2['recall']:.2f} | {s2['boundaries']:4.1f} | "
            f"{ci2[0]:+.3f} [{ci2[1]:+.3f}, {ci2[2]:+.3f}]"
        )

    # 2. Fair tuned comparison per feature set (tuning L, thr, grid, gw on train 0-24, scoring on test 25-49)
    print("\n--- Per-feature-set tuned on tracks 0-24, evaluated on tracks 25-49 ---")
    tuned_res = {}
    grids = [(None, 0.0)] + [(g, w) for g in (8, 16) for w in (0.5, 1.0, 2.0)]
    for fn_name in ("coarse3", "bands8_4hz", "bands16_4hz", "mel40_4hz", "mel40", "chroma12", "mel40_chroma12"):
        cfgs = [
            dict(L=L, thr=t, grid=g, gw=w)
            for L, t, (g, w) in itertools.product((4, 8), (-0.5, 0.0, 0.3), grids)
        ]
        best = max(cfgs, key=lambda c: eval_rows(train, make_fn(fn_name, **c))["0.5"]["f1"])
        bfn = make_fn(fn_name, **best)
        sc = eval_rows(test, bfn)
        ci2 = paired_ci(test, bfn, shipped_fn, 2.0)
        tuned_res[fn_name] = {"config": best, "test": sc, "delta_vs_shipped_2.0": ci2}
        s05, s2 = sc["0.5"], sc["2.0"]
        print(
            f"{fn_name:16s} {str(best):44s} | ±0.5s {s05['f1']:.3f} | ±2.0s {s2['f1']:.3f} | "
            f"P/R {s2['precision']:.2f}/{s2['recall']:.2f} n={s2['boundaries']:.1f} | Δ2s {ci2[0]:+.3f} [{ci2[1]:+.3f}, {ci2[2]:+.3f}]"
        )

    json.dump({"ablations": results, "tuned": tuned_res}, open(out, "w"), indent=2)


if __name__ == "__main__":
    main()
