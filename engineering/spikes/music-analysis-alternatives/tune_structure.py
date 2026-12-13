"""Compare section detectors against Apple's structure on the Beat This! bar grid.

usage: python -I tune_structure.py <apple_dir> <tracks.txt> <shipped_dir> <out.json>

Candidates: the detector Overtone ships (phrase_boundaries from
analyze_beat_structure), the prototype in structure_dsp.py, and blind grids.
The prototype's knobs are chosen on tracks 0-24; every number reported as
"test" is on tracks 25-49.
"""
import itertools, json, os, sys
import numpy as np, librosa
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from common import *
from structure_dsp import bar_features, novelty, pick, SRL

adir, tracks, sdir, out = sys.argv[1:5]
paths = open(tracks).read().split("\n")
data = []
for i in range(len(paths)):
    f = f"{adir}/{i}/0.json"
    if not os.path.exists(f): continue
    ap = load_apple(f)
    sh = json.load(open(f"{sdir}/{i}.json"))
    # Same bar fallback as segment_structure in beats.rs.
    bars = sh["downbeats"] if len(sh["downbeats"]) >= 4 else sh["beats"][::4]
    if len(bars) < 4: bars = np.arange(0.0, ap["dur"], 2.0)
    bars = np.array(bars, float)
    y = librosa.resample(decode(ap["path"], 44100), orig_sr=44100, target_sr=SRL)
    X = bar_features(y, None, bars)
    data.append(dict(i=i, ap=ap, bars=bars, shipped=sh["phrase_boundaries"], nov={L: novelty(X, L) for L in (4, 8, 16)}))
    print(i, flush=True)

REF = {"sec": "sections", "seg": "segments"}

def proto(d, L, md, thr, grid, gw):
    idx = pick(d["nov"][L], md, thr_sigma=thr, grid=grid, gw=gw)
    return sorted(set([0.0] + [float(d["bars"][j]) for j in idx]))

def score(rows, level, est_of, tol):
    r = [match_f(d["ap"][REF[level]], est_of(d), tol) + (len(est_of(d)),) for d in rows]
    f, p, rc, n = np.mean(np.array(r), axis=0)
    return dict(f1=float(f), precision=float(p), recall=float(rc), boundaries=float(n))

train = [d for d in data if d["i"] < 25]; test = [d for d in data if d["i"] >= 25]
res = {"n_train": len(train), "n_test": len(test)}
for level, md in (("sec", 8), ("seg", 4)):
    grids = [(None, 0.0)] + [(g, w) for g in (8, 16) for w in (0.5, 1.0, 2.0)]
    cfgs = [dict(L=L, md=md, thr=t, grid=g, gw=w) for L, t, (g, w) in itertools.product((4, 8, 16), (-0.5, 0.0, 0.3), grids)]
    best = max(cfgs, key=lambda c: score(train, level, lambda d: proto(d, **c), 0.5)["f1"])
    cands = {"shipped": lambda d: d["shipped"], "prototype": lambda d: proto(d, **best)}
    for n in (4, 8, 16):
        cands[f"grid{n}"] = lambda d, n=n: [float(b) for b in d["bars"][::n]]
    # Paired bootstrap over test tracks: prototype minus shipped, 95% interval.
    diff = {}
    for tol in (0.5, 2.0):
        d = np.array([match_f(x["ap"][REF[level]], cands["prototype"](x), tol)[0] - match_f(x["ap"][REF[level]], cands["shipped"](x), tol)[0] for x in test])
        boot = np.random.default_rng(0).choice(d, (10000, len(d))).mean(1)
        diff[str(tol)] = [float(d.mean()), float(np.percentile(boot, 2.5)), float(np.percentile(boot, 97.5))]
    print("  prototype - shipped", {k: [round(a, 3) for a in v] for k, v in diff.items()})
    res[level] = {"prototype_minus_shipped": diff, "prototype_config": best, "scores": {c: {str(tol): score(test, level, fn, tol) for tol in (0.5, 2.0)} for c, fn in cands.items()}}
    print(level, best)
    for c, s in res[level]["scores"].items():
        print(f"  {c:10s} " + "  ".join(f"±{t}s F1 {v['f1']:.3f} P {v['precision']:.2f} R {v['recall']:.2f} n {v['boundaries']:.1f}" for t, v in s.items()))
json.dump(res, open(out, "w"), indent=1)
