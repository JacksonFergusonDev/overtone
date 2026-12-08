import json, subprocess, sys
NAMES = {'c':0,'csharp':1,'dflat':1,'d':2,'dsharp':3,'eflat':3,'e':4,'f':5,'fsharp':6,'gflat':6,'g':7,'gsharp':8,'aflat':8,'a':9,'asharp':10,'bflat':10,'b':11}
TAG = {'C':0,'C#':1,'Db':1,'D':2,'D#':3,'Eb':3,'E':4,'F':5,'F#':6,'Gb':6,'G':7,'G#':8,'Ab':8,'A':9,'A#':10,'Bb':10,'B':11}
CAM_MIN = {'1A':8,'2A':3,'3A':10,'4A':5,'5A':0,'6A':7,'7A':2,'8A':9,'9A':4,'10A':11,'11A':6,'12A':1}
CAM_MAJ = {'1B':11,'2B':6,'3B':1,'4B':8,'5B':3,'6B':10,'7B':5,'8B':0,'9B':7,'10B':2,'11B':9,'12B':4}
def tagkey(s):
    s = s.strip()
    if s.upper() in CAM_MIN: return (CAM_MIN[s.upper()], True)
    if s.upper() in CAM_MAJ: return (CAM_MAJ[s.upper()], False)
    minor = s.endswith('m') or 'min' in s.lower()
    root = s[:2] if len(s)>1 and s[1] in '#b' else s[:1]
    return (TAG.get(root), minor) if root in TAG else None
def mukey(s):
    name = s.split(' @')[0].lower(); minor = name.endswith('m') and name not in NAMES
    base = name[:-1] if minor else name
    return (NAMES[base], minor)
n=bpm_ok=bpm_oct=key_ok=key_rel=0; times=[]; ratios=[]
for line in open(sys.argv[1]):
    r = json.loads(line)
    if 'error' in r: print('ERR', r['path'], r['error']); continue
    tags = json.loads(subprocess.run(['ffprobe','-v','quiet','-show_entries','format_tags','-of','json',r['path']],capture_output=True,text=True,cwd=sys.argv[2]).stdout).get('format',{}).get('tags',{})
    t = {k.lower():v for k,v in tags.items()}
    tb = float(t.get('tbpm') or t.get('bpm') or 0); tk = t.get('tkey') or t.get('initialkey') or t.get('key')
    n+=1; times.append(r['secs']); ratios.append(r['dur']/r['secs'])
    b = r.get('bpm') or 0
    bm = 'ok' if tb and abs(b-tb)<=0.5 else ('oct' if tb and (abs(b*2-tb)<=1 or abs(b/2-tb)<=0.5) else 'X')
    bpm_ok += bm=='ok'; bpm_oct += bm=='oct'
    km='?'
    if tk and r.get('keys'):
        a = tagkey(tk); m = mukey(r['keys'][0])
        if a and a[0] is not None:
            if a==m: km='ok'; key_ok+=1
            elif a[1]!=m[1] and ((a[1] and (m[0]-a[0])%12==3) or (not a[1] and (a[0]-m[0])%12==3)): km='rel'; key_rel+=1
            else: km='X'
    print(f"{bm:3} {km:3} tag {tb:6.1f} {tk or '-':5} | mu {b:6.1f} {r.get('keys')} {r['secs']:.1f}s  {r['path'][-50:]}")
print(f"n={n} bpm within 0.5: {bpm_ok}, octave: {bpm_oct}; key exact: {key_ok}, relative: {key_rel}; median secs {sorted(times)[len(times)//2]:.1f}, median realtime x{sorted(ratios)[len(ratios)//2]:.0f}")
