# bisect_typed.py CRATE [EVENT]: find the typed function of crates/ssx3-game-CRATE whose
# replacement makes the event (default ARA1) halt or panic, by SSX3_SKIP_TYPED halving
# (assumes one culprit). Needs a built target/game/ssx3-headless.
import re, glob, os, subprocess, sys
S = os.path.dirname(os.path.abspath(__file__))
os.chdir(os.path.dirname(S))
crate = sys.argv[1]
event = sys.argv[2] if len(sys.argv) > 2 else 'ARA1'
addrs = set()
for f in glob.glob(f'crates/ssx3-game-{crate}/src/*.rs'):
    s = open(f).read(); i = s.find('pub const TYPED')
    if i < 0: continue
    addrs |= {int(a.replace('_', ''), 16) for a in re.findall(r'\(\s*(0x[0-9a-f_]+)\s*,', s[i:s.index('];', i)])}
addrs = sorted(addrs)
print('typed', len(addrs), flush=True)
def halts(skip):
    spec = ','.join(f'{a:x}-{a+4:x}' for a in skip)
    env = dict(os.environ, SSX3_SKIP_TYPED=spec, SSX3_EVENT=event)
    out = subprocess.run(['python3', f'{S}/tlimit.py', '600', 'target/game/ssx3-headless', '1600'], env=env, capture_output=True, text=True)
    t = out.stdout + out.stderr
    return 'halted: Some' in t or 'panicked' in t or 'TIMEOUT' in t
assert not halts(addrs), 'still halts with all skipped'
cand = addrs
while len(cand) > 1:
    half = cand[:len(cand) // 2]
    # skip all but the first half's complement: keep `half` typed, everything else old.
    rest = [a for a in addrs if a not in half]
    if halts(rest): cand = half
    else: cand = cand[len(cand) // 2:]
    print(len(cand), [hex(a) for a in cand[:4]], flush=True)
print('culprit', hex(cand[0]))
