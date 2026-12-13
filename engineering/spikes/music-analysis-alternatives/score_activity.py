"""Score Open-Unmix activity against Apple's curves and ranges.

usage: python -I score_activity.py <umx_out_dir> <out.json>
Metrics per stem: mean per-track Spearman (curve vs curve), mean per-track ROC AUC
(stem level predicting Apple's on/off ranges), and frame F1 at one global threshold
chosen on tracks 0-24 and reported on tracks 25-49.
"""
import glob, json, os, sys
import numpy as np
from scipy.stats import spearmanr

d, out = sys.argv[1:3]
def auc(score, lab):
    pos, neg = score[lab], score[~lab]
    if len(pos) == 0 or len(neg) == 0: return None
    r = np.argsort(np.argsort(np.concatenate([pos, neg]))) + 1
    return (r[: len(pos)].sum() - len(pos) * (len(pos) + 1) / 2) / (len(pos) * len(neg))
def f1(pred, lab):
    tp = (pred & lab).sum(); p = tp / max(pred.sum(), 1); r = tp / max(lab.sum(), 1)
    return 0.0 if tp == 0 else 2 * p * r / (p + r)
res = {}
for k in ("vocal", "drum", "bass", "other"):
    rows = []
    for f in glob.glob(f"{d}/*_{k}.npz"):
        i = int(os.path.basename(f).split("_")[0]); z = np.load(f)
        rows.append((i, z["umx_db"], z["apple_act"], z["apple_on"]))
    rows.sort(key=lambda r: r[0])
    sp = [spearmanr(u, a)[0] for _, u, a, _ in rows if np.std(a) > 1e-6 and np.std(u) > 1e-6]
    au = [x for x in (auc(u, l) for _, u, _, l in rows) if x is not None]
    train = [r for r in rows if r[0] < 25]; test = [r for r in rows if r[0] >= 25]
    ths = np.arange(-40, 5, 1.0)
    tr = [np.mean([f1(u > t, l) for _, u, _, l in train]) for t in ths]; t = ths[int(np.argmax(tr))]
    res[k] = {"n_tracks": len(rows), "spearman": float(np.nanmean(sp)), "auc": float(np.mean(au)), "threshold_db": float(t),
              "f1_train": float(max(tr)), "f1_test": float(np.mean([f1(u > t, l) for _, u, _, l in test])),
              "apple_on_frac": float(np.mean(np.concatenate([l for *_, l in rows])))}
    print(k, {a: round(b, 3) if isinstance(b, float) else b for a, b in res[k].items()})
json.dump(res, open(out, "w"), indent=1)
