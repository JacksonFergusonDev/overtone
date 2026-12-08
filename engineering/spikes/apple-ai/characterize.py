import json,base64,struct,glob,math,statistics as st,sys
def T(t): return t['value']/t['timescale']
def R(r): return (T(r['start']), T(r['start'])+T(r['duration']))
def arr(v):
    b=base64.b64decode(v['scalars']); return list(struct.unpack('<%df'%(len(b)//4),b)), v['shape']
def num(x): return float(x) if not isinstance(x,str) else (-math.inf if x=='-inf' else float(x))
for f in sorted(glob.glob(sys.argv[1]+'/*.json'), key=lambda p:int(p.split('/')[-1][:-5])):
    d=json.load(open(f)); dur=d['_dur']; name=d['_path'].split('/')[-1][:45]
    print('\n=====', name, f'{dur:.0f}s analyzed in {d["_secs"]:.1f}s')
    rh=d['rhythm']; beats=[T(x) for x in rh['beats']]; bars=[T(x) for x in rh['bars']]
    iv=[b-a for a,b in zip(beats,beats[1:])]
    bpb=[sum(1 for b in beats if s<=b<e-1e-3) for s,e in zip(bars,bars[1:])]
    print(f'RHYTHM bpm={rh.get("beatsPerMinute")} beats={len(beats)} bars={len(bars)} first beat {beats[0]:.2f}s first bar {bars[0]:.2f}s last beat {beats[-1]:.1f}s')
    print(f'  beat interval median {st.median(iv)*1000:.1f}ms min {min(iv)*1000:.0f} max {max(iv)*1000:.0f}; local bpm range {60/max(iv):.1f}-{60/min(iv):.1f}; beats/bar counts { {k:bpb.count(k) for k in set(bpb)} }')
    # all bars on beats?
    print(f'  bars on a beat: {sum(1 for b in bars if min(abs(b-x) for x in beats)<0.002)}/{len(bars)}')
    ks=d['key']['ranges']; print('KEY', [(k['value']['tonic']+('m' if k['value']['mode']=='minor' else ''), round(R(k['range'])[0]), round(R(k['range'])[1])) for k in ks])
    s=d['structure']
    for lvl in ['sections','segments','phrases']:
        rs=[R(x) for x in s[lvl]]
        gaps=sum(1 for a,b in zip(rs,rs[1:]) if abs(b[0]-a[1])>0.01)
        lens_bars=[sum(1 for b in bars if a<=b<e-1e-3) for a,e in rs]
        onbar=sum(1 for a,_ in rs if min(abs(a-b) for b in bars)<0.01)
        print(f'STRUCT {lvl}: n={len(rs)} covers {rs[0][0]:.1f}-{rs[-1][1]:.1f}s gaps={gaps} starts on a bar {onbar}/{len(rs)} length in bars { {k:lens_bars.count(k) for k in sorted(set(lens_bars))} }')
    secs=[R(x) for x in s['sections']]; segs=[R(x) for x in s['segments']]; phr=[R(x) for x in s['phrases']]
    nest=lambda child,parent: sum(1 for a,_ in parent if min(abs(a-c) for c,_ in child)<0.01)
    print(f'  nesting: section starts that are segment starts {nest(segs,secs)}/{len(secs)}, segment starts that are phrase starts {nest(phr,segs)}/{len(segs)}')
    pc=d['pace']['ranges']; vals=sorted(set(round(p['value'],3) for p in pc)); bpm=rh.get('beatsPerMinute') or 0
    print(f'PACE n={len(pc)} values {vals} as bpm multiples {[round(v/bpm,4) for v in vals] if bpm else "-"}; pace changes on section starts {sum(1 for p in pc if min(abs(R(p["range"])[0]-a) for a,_ in secs)<0.01)}/{len(pc)}')
    L=d['loudness']; mom=[num(x['value']) for x in L['momentary']]; stt=[num(x['value']) for x in L['shortTerm']]
    mt=[T(x['time']) for x in L['momentary']]
    print(f'LOUD integrated {num(L["integrated"]["value"]):.2f} LUFS peak {num(L["peak"]["value"]):.4f} dB at {T(L["peak"]["time"]):.1f}s; momentary n={len(mom)} step {mt[1]-mt[0]:.3f}s -inf count {sum(1 for x in mom if x==-math.inf)}; shortTerm n={len(stt)} max {max(stt):.1f}')
    ia=d['instrumentActivity']
    for inst in ['vocal','drum','bass','other']:
        acts=ia['activity'].get(inst,[]); rs=[R(x) for x in ia['ranges'].get(inst,[])]
        if not acts: print('INST',inst,'none'); continue
        at=[T(x['time']) for x in acts]; av=[num(x['value']) for x in acts]
        inr=[v for t,v in zip(at,av) if any(a<=t<e for a,e in rs)]; outr=[v for t,v in zip(at,av) if not any(a<=t<e for a,e in rs)]
        cover=sum(e-a for a,e in rs)/dur
        print(f'INST {inst}: points={len(av)} step {at[1]-at[0]:.3f}s ranges={len(rs)} cover {cover*100:.0f}% | inside min {min(inr) if inr else 0:.2f} median {st.median(inr) if inr else 0:.2f} | outside max {max(outr) if outr else 0:.2f} median {st.median(outr) if outr else 0:.2f}; shortest range {min((e-a for a,e in rs),default=0):.2f}s')
    sp=d['structurePredictions']; kinds,shape=arr(sp['kinds']); n=shape[2]; res=sp['predictionResolution']
    def sm(i):
        z=[kinds[c*n+i] for c in range(3)]; m=max(z); e=[math.exp(x-m) for x in z]; s_=sum(e); return [x/s_ for x in e]
    print('KINDS per section: start | mean softmax k0 k1 k2 | shortTerm LUFS | drum bass vocal activity')
    def mean_act(inst,a,e):
        v=[num(x['value']) for x in ia['activity'].get(inst,[]) if a<=T(x['time'])<e]; return sum(v)/len(v) if v else 0
    for a,e in secs:
        fr=range(int(a/res), min(n,int(e/res)))
        p=[sum(sm(i)[c] for i in fr)/len(fr) for c in range(3)]
        lv=[x for t,x in zip([T(x['time']) for x in L['shortTerm']],stt) if a<=t<e and x>-math.inf]
        print(f'  {a:6.1f} | {p[0]:.2f} {p[1]:.2f} {p[2]:.2f} | {sum(lv)/len(lv) if lv else -99:6.1f} | {mean_act("drum",a,e):.2f} {mean_act("bass",a,e):.2f} {mean_act("vocal",a,e):.2f}')
    pa,pshape=arr(sp['pace']); bins=pshape[1]
    am=[max(range(bins),key=lambda c:pa[c*n+i]) for i in range(0,n,20)]
    print(f'PACE logits: {bins} bins; argmax bins used {sorted(set(am))}')
