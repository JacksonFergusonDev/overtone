"""Scores keybpm-spike results against Serato and Rekordbox values.

usage: python3 -I score.py truth.jsonl results.jsonl
"""

import json
import statistics
import sys


def load(path):
    with open(path) as f:
        return {r["rel"]: r for r in map(json.loads, f) if r}


truth = load(sys.argv[1])
res = load(sys.argv[2])


def same_key(a, b):
    return a["pc"] == b["pc"] and a["minor"] == b["minor"]


def key_class(est, ref):
    """exact, fifth (Camelot +-1, same letter), relative (same Camelot number),
    parallel (same tonic, other mode), other."""
    if est is None:
        return "none"
    if same_key(est, ref):
        return "exact"
    d = (est["pc"] - ref["pc"]) % 12
    if est["minor"] == ref["minor"]:
        if d in (5, 7):
            return "fifth"
        return "other"
    # relative: major tonic = minor tonic + 3
    if ref["minor"] and d == 3:
        return "relative"
    if not ref["minor"] and d == 9:
        return "relative"
    if d == 0:
        return "parallel"
    return "other"


def bpm_class(est, ref):
    if est is None or est <= 0:
        return "none"
    if abs(est - ref) <= 0.5:
        return "ok05"
    if abs(est - ref) <= 1.0:
        return "ok1"
    for f in (2.0, 0.5):
        if abs(est - ref * f) <= 1.0 * f:
            return "octave"
    for f in (1.5, 2 / 3, 3.0, 1 / 3):
        if abs(est - ref * f) <= 1.0 * f:
            return "triple"
    return "other"


KEY_ALGOS = {
    "stratum-dsp": lambda r: (r.get("stratum") or {}).get("key"),
    "libkeyfinder": lambda r: r.get("keyfinder_key"),
    "qm-dsp": lambda r: r.get("qm_key"),
}


def bt(r, field):
    v = r.get(field)
    return v and v.get("mean")


def bt_med(r, field):
    v = r.get(field)
    return v and v.get("median")


BPM_ALGOS = {
    "stratum-dsp": lambda r: (r.get("stratum") or {}).get("bpm"),
    "Beat This! (mean interval)": lambda r: bt(r, "beatthis_bpm"),
    "Beat This! (median interval)": lambda r: bt_med(r, "beatthis_bpm"),
    "qm-dsp (mean interval)": lambda r: bt(r, "qm_bpm"),
    "aubio (mean interval)": lambda r: bt(r, "aubio_bpm"),
}

TIMES = {
    "decode (ffmpeg)": "decode_ms",
    "stratum-dsp (key+BPM)": "stratum_ms",
    "libkeyfinder": "keyfinder_ms",
    "qm-dsp key": "qm_key_ms",
    "qm-dsp tempo": "qm_bpm_ms",
    "aubio tempo": "aubio_ms",
    "Beat This! small": "beatthis_ms",
}


def pct(n, d):
    return f"{100 * n / d:.1f}%" if d else "-"


def key_refs(t):
    s, r = t.get("serato_key"), t.get("rb_key")
    out = {}
    if s:
        out["Serato"] = s
    if r:
        out["Rekordbox"] = r
    if s and r and same_key(s, r):
        out["Agreed"] = s
    return out


def bpm_refs(t):
    s, r = t.get("serato_bpm"), t.get("rb_bpm")
    out = {}
    if s:
        out["Serato"] = s
    if r:
        out["Rekordbox"] = r
    if s and r and abs(s - r) <= 0.5:
        out["Agreed"] = (s + r) / 2
    return out


rels = [k for k in res if "error" not in res[k] and k in truth]
print(f"analyzed {len(res)} files, {len(rels)} decoded, errors {len(res) - len(rels)}")

# Inter-app agreement (ceiling).
both_k = [t for t in truth.values() if t.get("serato_key") and t.get("rb_key")]
cls = [key_class(t["rb_key"], t["serato_key"]) for t in both_k]
print(f"\nSerato vs Rekordbox key ({len(both_k)} tracks with both):",
      {c: pct(cls.count(c), len(cls)) for c in sorted(set(cls))})
both_b = [t for t in truth.values() if t.get("serato_bpm") and t.get("rb_bpm")]
cls = [bpm_class(t["rb_bpm"], t["serato_bpm"]) for t in both_b]
print(f"Serato vs Rekordbox BPM ({len(both_b)} tracks with both):",
      {c: pct(cls.count(c), len(cls)) for c in sorted(set(cls))})
print("tracks with Serato key", sum(1 for t in truth.values() if t.get("serato_key")),
      "Rekordbox key", sum(1 for t in truth.values() if t.get("rb_key")),
      "of", len(truth))

print("\n## Key")
print("| Candidate | Reference | n | Exact | Fifth | Relative | Parallel | Other | Camelot-adjacent (exact+fifth+relative) | MIREX score |")
print("|---|---|---|---|---|---|---|---|---|---|")
for name, f in KEY_ALGOS.items():
    for ref_name in ("Agreed", "Serato", "Rekordbox"):
        c = []
        for k in rels:
            refs = key_refs(truth[k])
            if ref_name in refs and f(res[k]) is not None:
                c.append(key_class(f(res[k]), refs[ref_name]))
        n = len(c)
        if not n:
            continue
        ex, fi, re_, pa = (c.count(x) for x in ("exact", "fifth", "relative", "parallel"))
        mirex = (ex + 0.5 * fi + 0.3 * re_ + 0.2 * pa) / n
        print(f"| {name} | {ref_name} | {n} | {pct(ex, n)} | {pct(fi, n)} | {pct(re_, n)} | {pct(pa, n)} | "
              f"{pct(n - ex - fi - re_ - pa, n)} | {pct(ex + fi + re_, n)} | {100 * mirex:.1f} |")

print("\n## BPM")
print("| Candidate | Reference | n | Within 0.5 | Within 1 | Octave (x2, x1/2) | x3/2, x2/3 | Other or none |")
print("|---|---|---|---|---|---|---|---|")
for name, f in BPM_ALGOS.items():
    for ref_name in ("Agreed", "Serato", "Rekordbox"):
        c = []
        for k in rels:
            refs = bpm_refs(truth[k])
            if ref_name in refs and f(res[k]) is not None:
                c.append(bpm_class(f(res[k]), refs[ref_name]))
        n = len(c)
        if not n:
            continue
        a, b, o, tr = (c.count(x) for x in ("ok05", "ok1", "octave", "triple"))
        print(f"| {name} | {ref_name} | {n} | {pct(a, n)} | {pct(a + b, n)} | {pct(o, n)} | {pct(tr, n)} | "
              f"{pct(n - a - b - o - tr, n)} |")

print("\n## Speed (ms per track, from this run)")
durs = [res[k]["duration_s"] for k in rels]
print(f"median track length {statistics.median(durs):.0f} s")
print("| Step | median ms | mean ms | p95 ms |")
print("|---|---|---|---|")
for name, field in TIMES.items():
    v = sorted(res[k][field] for k in rels if field in res[k] and res[k][field] > 1)
    if not v:
        continue
    print(f"| {name} | {statistics.median(v):.0f} | {statistics.mean(v):.0f} | {v[int(len(v) * 0.95)]:.0f} |")

print("\n## By top folder, against Serato")
genres = sorted({k.split("/")[0] for k in rels})
print("| Candidate | " + " | ".join(genres) + " |")
print("|---|" + "---|" * len(genres))
for name, f in KEY_ALGOS.items():
    cells = []
    for g in genres:
        c = [key_class(f(res[k]), truth[k]["serato_key"]) for k in rels
             if k.startswith(g + "/") and truth[k].get("serato_key") and f(res[k]) is not None]
        cells.append(f"key exact {pct(c.count('exact'), len(c))} (n={len(c)})")
    print(f"| {name} | " + " | ".join(cells) + " |")
for name, f in BPM_ALGOS.items():
    cells = []
    for g in genres:
        c = [bpm_class(f(res[k]), truth[k]["serato_bpm"]) for k in rels
             if k.startswith(g + "/") and truth[k].get("serato_bpm") and f(res[k]) is not None]
        ok = c.count("ok05")
        cells.append(f"BPM {pct(ok, len(c))}, octave-tolerant {pct(ok + c.count('octave'), len(c))} (n={len(c)})")
    print(f"| {name} | " + " | ".join(cells) + " |")

print("\n## Agreement between key candidates")
names = list(KEY_ALGOS)
for i, a in enumerate(names):
    for b in names[i + 1:]:
        both = [(KEY_ALGOS[a](res[k]), KEY_ALGOS[b](res[k])) for k in rels]
        both = [(x, y) for x, y in both if x and y]
        if both:
            print(f"{a} vs {b}: {pct(sum(same_key(x, y) for x, y in both), len(both))} exact (n={len(both)})")
