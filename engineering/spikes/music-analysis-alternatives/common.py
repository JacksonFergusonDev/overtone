"""Shared helpers: Apple JSON loading, decoding, and noise-robust cost counters.

Cost is measured with Apple Silicon hardware counters (instructions retired and
cycles) read through proc_pid_rusage, which do not depend on how busy the
machine is. CPU seconds and wall seconds are recorded as secondary figures.
"""
import ctypes, ctypes.util, json, os, subprocess, time
import numpy as np

SR = 44100

def t(x):
    return x["value"] / x["timescale"]

def load_apple(path):
    d = json.load(open(path))
    out = {"path": d["_path"], "dur": d["_dur"], "apple_secs": d["_secs"], "bpm": d["rhythm"]["beatsPerMinute"]}
    out["beats"] = np.array([t(b) for b in d["rhythm"]["beats"]])
    out["bars"] = np.array([t(b) for b in d["rhythm"]["bars"]])
    for lvl in ("sections", "segments", "phrases"):
        out[lvl] = np.array([t(r["start"]) for r in d["structure"][lvl]])
    ia = d["instrumentActivity"]
    out["activity"] = {k: np.array([p["value"] for p in v]) for k, v in ia["activity"].items()}
    out["ranges"] = {k: [(t(r["start"]), t(r["start"]) + t(r["duration"])) for r in v] for k, v in ia["ranges"].items()}
    return out

def decode(path, sr=SR, mono=True, start=None, dur=None):
    cmd = ["ffmpeg", "-v", "error"]
    if start is not None: cmd += ["-ss", str(start)]
    if dur is not None: cmd += ["-t", str(dur)]
    cmd += ["-i", path, "-f", "f32le", "-ac", "1" if mono else "2", "-ar", str(sr), "-"]
    raw = subprocess.run(cmd, capture_output=True, check=True).stdout
    a = np.frombuffer(raw, dtype=np.float32)
    return a if mono else a.reshape(-1, 2).T.copy()

_lib = ctypes.CDLL(ctypes.util.find_library("proc"))
_lib.proc_pid_rusage.argtypes = [ctypes.c_int, ctypes.c_int, ctypes.c_void_p]

def _rusage():
    buf = (ctypes.c_uint64 * 40)()  # rusage_info_v4 is 16-byte uuid + 35 u64
    # uuid occupies first 2 u64 slots
    _lib.proc_pid_rusage(os.getpid(), 4, ctypes.byref(buf))
    v = list(buf)[2:]
    return {"instructions": v[29], "cycles": v[30], "footprint": v[7], "peak_footprint": v[33]}

class Meter:
    """with Meter() as m: work(); m.result -> counters for just that block."""
    def __enter__(self):
        self.a = _rusage(); self.c = time.process_time(); self.w = time.perf_counter(); return self
    def __exit__(self, *e):
        b = _rusage()
        self.result = {
            "instructions": b["instructions"] - self.a["instructions"],
            "cycles": b["cycles"] - self.a["cycles"],
            "cpu_s": time.process_time() - self.c,
            "wall_s": time.perf_counter() - self.w,
            "peak_footprint_mb": b["peak_footprint"] / 1e6,
        }

def match_f(ref, est, tol):
    """Boundary hit F-measure with one-to-one matching inside +-tol seconds."""
    ref, est = np.asarray(ref), np.asarray(est)
    if len(ref) == 0 or len(est) == 0: return 0.0, 0.0, 0.0
    used = set(); hits = 0
    for e in est:
        j = np.argmin(np.abs(ref - e))
        if abs(ref[j] - e) <= tol and j not in used:
            used.add(j); hits += 1
    p, r = hits / len(est), hits / len(ref)
    return (0.0 if hits == 0 else 2 * p * r / (p + r)), p, r
