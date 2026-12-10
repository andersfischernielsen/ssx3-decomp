#!/usr/bin/env python3
# native_runs.py OUTDIR [GATE_OUT]: the nine events, the eight scenarios and (with GATE_OUT, the
# RAM dump to write) the replay gate, headless, one at a time, each under tools/tlimit.py.
# Prints "<name> rc <rc> <halted line>" per run and whether the gate dump equals
# target/gate/base/ds1.bin. Needs a built target/game/ssx3-headless; logs go to OUTDIR.
import os, shutil, subprocess, sys
S = os.path.dirname(os.path.abspath(__file__))
os.chdir(os.path.dirname(S))
out = sys.argv[1]; os.makedirs(out, exist_ok=True)
H = './target/game/ssx3-headless'
def run(name, frames, env, limit):
    e = dict(os.environ, **env)
    log = f'{out}/{name}.log'
    with open(log, 'w') as f:
        rc = subprocess.call(['python3', f'{S}/tlimit.py', str(limit), H, str(frames)], env=e, stdout=f, stderr=subprocess.STDOUT)
    halt = [l.strip() for l in open(log, errors='replace') if l.startswith('halted:') or 'TIMEOUT' in l or 'panicked' in l]
    print(name, 'rc', rc, ' | '.join(halt[-2:]) or '-', flush=True)
for ev in 'ARA1 BRA2 CRA3 DRA4 ERA5 ASS1 ABA1 BHP1 ABC1:6'.split():
    run(ev.replace(':', '_'), 1600, {'SSX3_EVENT': ev}, 900)
SC = 'p1_race_snow_jam p1_free_r_and_b p2_race_ruthless_ridge p3_race_gravitude ctm_tp_p2_free_style_mile ctm_lodge ctm_fresh monkey'.split()
for sc in SC:
    q = lambda *a: subprocess.check_output(['python3', 'tools/scenarios.py', *a]).decode().strip()
    inp, frames, card = q('input', sc), q('frames', sc), q('card', sc)
    mc = f'{out}/{sc}.ps2'
    if os.path.exists(mc): os.unlink(mc)
    if card != 'fresh': shutil.copy(card, mc)
    run(sc, frames, {'SSX3_INPUT': inp, 'SSX3_MEMCARD': mc}, 1800)
if len(sys.argv) > 2:
    inp = subprocess.check_output(['python3', '-c', 'import sys; sys.path.insert(0,"tools"); import integrate_wave as w; print(w.RACE_INPUT)']).decode().strip()
    run('gate', 6000, {'SSX3_RAM_DUMP': sys.argv[2], 'SSX3_INPUT': inp}, 1800)
    a = open(sys.argv[2], 'rb').read(); b = open('target/gate/base/ds1.bin', 'rb').read()
    print('gate identical' if a == b else f'gate differs: {sum(x != y for x, y in zip(a, b))} bytes')
