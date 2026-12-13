"""Open-Unmix (umxhq) stems reduced to 20 Hz activity, compared with Apple's curves.

usage: python -I activity_umx.py <apple_dir> <n_tracks> <out_dir> [excerpt_seconds]
Runs on CPU with one thread so instruction counts are comparable across machines.
"""
import json, sys, os
import numpy as np, torch
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from common import *
from openunmix import utils

torch.set_num_threads(1)
TARGETS = ["vocals", "drums", "bass", "other"]
MAP = {"vocals": "vocal", "drums": "drum", "bass": "bass", "other": "other"}

def db(x): return 10 * np.log10(np.maximum(x, 1e-12))

def frame_power(a, hop=2205):
    n = len(a) // hop
    return (a[: n * hop].reshape(n, hop) ** 2).mean(1)

if __name__ == "__main__":
    adir, n, out = sys.argv[1], int(sys.argv[2]), sys.argv[3]
    exc = float(sys.argv[4]) if len(sys.argv) > 4 else 90.0
    os.makedirs(out, exist_ok=True)
    sep = utils.load_separator(model_str_or_path="umxhq", targets=TARGETS, niter=0, residual=False, device="cpu")
    sep.freeze(); sep.eval()
    rows = []
    for i in range(n):
        f = f"{adir}/{i}/0.json"
        if not os.path.exists(f): continue
        ap = load_apple(f)
        start = max(0.0, ap["dur"] / 2 - exc / 2); dur = min(exc, ap["dur"])
        x = decode(ap["path"], 44100, mono=False, start=start, dur=dur)
        audio = torch.from_numpy(x)[None]
        with Meter() as m, torch.no_grad():
            est = sep(audio)[0]  # (targets, channels, samples)
        est = est.numpy()
        mix_db = db(frame_power(x.mean(0)).mean())
        res = {"i": i, "dur": dur, "start": start, "cost": m.result}
        a0 = int(round(start * 20))
        for ti, tg in enumerate(TARGETS):
            k = MAP[tg]
            p = db(frame_power(est[ti].mean(0))) - mix_db
            ac = ap["activity"][k][a0: a0 + len(p)]
            L = min(len(p), len(ac)); p, ac = p[:L], ac[:L]
            mid = (np.arange(L) + a0 + 0.5) / 20.0
            lab = np.zeros(L, bool)
            for s, e in ap["ranges"].get(k, []): lab |= (mid >= s) & (mid < e)
            np.savez(f"{out}/{i}_{k}.npz", umx_db=p, apple_act=ac, apple_on=lab)
        rows.append(res); print(i, f"{m.result['instructions']/1e9:.0f}G instr", f"{m.result['wall_s']:.0f}s", flush=True)
    json.dump(rows, open(f"{out}/cost.json", "w"))
