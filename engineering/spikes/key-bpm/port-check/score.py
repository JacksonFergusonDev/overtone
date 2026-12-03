import json, sys, statistics
import re
rows = [json.loads(re.sub(r"\\u\{([0-9a-f]+)\}", lambda m: chr(int(m.group(1), 16)), l)) for l in open(sys.argv[1]) if l.strip()]
err = [r for r in rows if 'error' in r]
ok = [r for r in rows if 'error' not in r]
same = [r for r in ok if r['cpp'] == r['rust']]
print(f"decoded {len(ok)}, decode errors {len(err)}")
print(f"identical keys {len(same)}/{len(ok)} = {100*len(same)/len(ok):.2f}%")
print("cpp self-check (classifier on C++ chroma == C++ key):", sum(r['cpp'] == r['cpp_check'] for r in ok))
rel = sorted(r['chroma_max_rel'] for r in ok)
print("chroma max rel diff: median %.2e p99 %.2e max %.2e" % (rel[len(rel)//2], rel[int(len(rel)*.99)], rel[-1]))
for r in ok:
    if r['cpp'] != r['rust']:
        print("MISMATCH", r['path'], r['cpp'], r['rust'], r['margin'], r['rust_top2'], r['cpp_top2'], r['chroma_max_rel'])
for k in ['rust_ms', 'cpp_ms', 'decode_ms', 'secs']:
    v = [r[k] for r in ok]
    print(k, "median %.1f mean %.1f p90 %.1f" % (statistics.median(v), statistics.mean(v), sorted(v)[int(len(v)*.9)]))
ratio = [r['rust_ms'] / r['cpp_ms'] for r in ok if r['cpp_ms'] > 0]
print("rust/cpp time ratio median %.2f" % statistics.median(ratio))
print("rust ms per minute of audio median %.1f" % statistics.median(r['rust_ms'] / (r['secs'] / 60) for r in ok if r['secs'] > 0))
print("silence:", sum(r['rust'] == 'silence' for r in ok))
for r in err:
    print("ERR", r['path'])
