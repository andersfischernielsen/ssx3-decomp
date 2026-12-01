"""Self and inclusive time per function of a samply profile (`prof_report.py BASE`
reads BASE.json.gz and BASE.json.syms.json); see docs/plans/single-loop.md."""
import gzip,json,sys,bisect,collections,subprocess
base=sys.argv[1]
p=json.load(gzip.open(base+'.json.gz')); s=json.load(open(base+'.json.syms.json'))
st=s['string_table']
libs=p['libs']
syms={}
for l in libs:
    for d in s['data']:
        if d['debug_name']==l['debugName'] and d['debug_id'].replace('-','').upper()==l['breakpadId'][:32].upper():
            t=sorted(d['symbol_table'],key=lambda x:x['rva']); syms[l['name']]=([x['rva'] for x in t],t)
def name(lib,addr):
    if lib not in syms: return lib+'?'
    r,t=syms[lib]; i=bisect.bisect_right(r,addr)-1
    if i<0: return '?'
    return st[t[i]['symbol']]
out=[]
for th in p['threads']:
    n=th['samples']['length']
    if n<500: continue
    ft=th['frameTable']; fn=th['funcTable']; rt=th['resourceTable']; sk=th['stackTable']
    def fname(f):
        res=fn['resource'][ft['func'][f]]
        lib=libs[rt['lib'][res]]['name'] if res is not None and res>=0 else '?'
        return name(lib,ft['address'][f])
    cache={}
    selfc=collections.Counter(); incl=collections.Counter()
    for stk in th['samples']['stack']:
        if stk is None: continue
        top=True; seen=set()
        while stk is not None:
            f=sk['frame'][stk]
            if f not in cache: cache[f]=fname(f)
            nm=cache[f]
            if top: selfc[nm]+=1; top=False
            if nm not in seen: incl[nm]+=1; seen.add(nm)
            stk=sk['prefix'][stk]
    print('=== thread',th['name'],n,'samples')
    print('-- self'); 
    for k,v in selfc.most_common(60): print(f'{100*v/n:5.1f}% {k[:110]}')
    print('-- inclusive')
    for k,v in incl.most_common(60): print(f'{100*v/n:5.1f}% {k[:110]}')
