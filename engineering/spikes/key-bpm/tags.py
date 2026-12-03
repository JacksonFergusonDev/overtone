"""Adds file-tag BPM and key (via ffprobe) to truth.jsonl.

usage: python3 -I tags.py <music root> truth.jsonl > truth_tags.jsonl
Key text is parsed later by score.py's parser, so only raw text is stored.
"""

import json
import subprocess
import sys
from concurrent.futures import ThreadPoolExecutor

root = sys.argv[1]
rows = [json.loads(l) for l in open(sys.argv[2])]

BPM_TAGS = ("tbpm", "bpm", "tempo")
KEY_TAGS = ("tkey", "initialkey", "initial_key", "key")


def probe(rel):
    try:
        out = subprocess.run(
            ["ffprobe", "-v", "error", "-of", "json", "-show_entries", "format_tags:stream_tags", f"{root}/{rel}"],
            capture_output=True, timeout=30, check=False,
        ).stdout
        d = json.loads(out or b"{}")
    except Exception:
        return None, None
    tags = {}
    for src in [d.get("format", {})] + d.get("streams", []):
        for k, v in (src.get("tags") or {}).items():
            tags.setdefault(k.lower(), v)
    bpm = None
    for t in BPM_TAGS:
        if t in tags:
            try:
                bpm = float(str(tags[t]).replace(",", ".").split()[0])
                break
            except ValueError:
                pass
    key = next((tags[t] for t in KEY_TAGS if t in tags), None)
    return bpm, key


spike = sys.argv[3]
with ThreadPoolExecutor(8) as ex:
    probed = list(ex.map(lambda r: probe(r["rel"]), rows))
texts = [(k or "").replace("\n", " ") for _, k in probed]
parsed = subprocess.run([spike, "parse-keys"], input="\n".join(texts) + "\n", capture_output=True, text=True, check=True).stdout.splitlines()
for r, (bpm, key), pk in zip(rows, probed, parsed):
    r["tag_bpm"] = bpm if bpm and bpm > 0 else None
    r["tag_key_text"] = key
    r["tag_key"] = json.loads(pk) if key else None
    print(json.dumps(r))
