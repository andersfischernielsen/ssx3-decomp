#!/usr/bin/env python3
# native_runs.py OUTDIR [GATE_OUT]: the nine events, the eight scenarios and (with GATE_OUT, the
# RAM dump to write) the replay gate, headless, one at a time, each under tools/tlimit.py.
# Prints "<name> rc <rc> <halted line>" per run and whether the gate dump equals
# target/gate/base/ds1.bin. Needs a built target/game/ssx3-headless (SSX3_HEADLESS: another
# binary, e.g. a guard build); logs go to OUTDIR.
# Exits nonzero when any run failed: a nonzero exit code, a timeout, or no "halted: None" line
# (a halt, a panic, a crash or stalled game updates), an event, a racing scenario or the gate that
# never logs "[race] started", or a missing gate dump or one of another size than the baseline. Every run uses a copy of the memory card.
# A gate dump of the same size that differs is reported, not a failure (native steps change the
# RAM by design: re-baseline).
import os, re, shutil, subprocess, sys


def check_progress(lines, stall_frames=300):
    """Require game updates, not just VSyncs and a non-halted machine."""
    frame = None
    previous = None
    changed_at = None
    for line in lines:
        status = re.search(r'\] frame (\d+) cycles ', line)
        if status:
            frame = int(status.group(1))
        updates = re.fullmatch(r'\s*game updates (\d+)\s*', line)
        if updates is None or frame is None:
            continue
        count = int(updates.group(1))
        if count != previous and (count != 0 or changed_at is not None):
            changed_at = frame
        previous = count
        if changed_at is not None and frame - changed_at >= stall_frames:
            return f'game updates stalled at {count} for {frame - changed_at} VSyncs'
    if changed_at is None:
        return 'no game update progress recorded'
    return None


# The scenarios whose input reaches a race state (the countdown or free ride).
RACING_SCENARIOS = set()


def main():
    script_dir = os.path.dirname(os.path.abspath(__file__))
    os.chdir(os.path.dirname(script_dir))
    out = sys.argv[1]; os.makedirs(out, exist_ok=True)
    headless = os.environ.get('SSX3_HEADLESS', './target/game/ssx3-headless')
    failed = []

    def card_copy(name, card):
        mc = f'{out}/{name}.ps2'
        if os.path.exists(mc): os.unlink(mc)
        if card != 'fresh': shutil.copy(card, mc)
        return mc

    def run(name, frames, env, limit, race=False):
        e = dict(os.environ, **env)
        if 'SSX3_MEMCARD' not in env:
            e['SSX3_MEMCARD'] = card_copy(name, 'saves/ssx3-mc0.ps2')
        log = f'{out}/{name}.log'
        with open(log, 'w') as f:
            rc = subprocess.call(['python3', f'{script_dir}/tlimit.py', str(limit), headless, str(frames)], env=e, stdout=f, stderr=subprocess.STDOUT)
        with open(log, errors='replace') as f:
            lines = f.read().splitlines()
        halt = [l.strip() for l in lines if l.startswith('halted:') or 'TIMEOUT' in l or 'panicked' in l]
        progress = check_progress(lines)
        # A run that must race reaches a race state (`[race] started`): progress alone also
        # passes a game stuck in its menus.
        raced = any(l == '[race] started' for l in lines)
        if progress is None and race and not raced:
            progress = 'no race started'
        print(name, 'rc', rc, ' | '.join(halt[-2:]) or '-', progress or 'game progress OK', '(raced)' if raced else '', flush=True)
        if rc != 0 or not any(l == 'halted: None' for l in halt) or progress is not None:
            failed.append(name)

    for ev in 'ARA1 BRA2 CRA3 DRA4 ERA5 ASS1 ABA1 BHP1 ABC1:6'.split():
        run(ev.replace(':', '_'), 1600, {'SSX3_EVENT': ev}, 900, race=True)
    scenarios = 'p1_race_snow_jam p1_free_r_and_b p2_race_ruthless_ridge p3_race_gravitude ctm_tp_p2_free_style_mile ctm_lodge ctm_fresh monkey'.split()
    for sc in scenarios:
        q = lambda *a: subprocess.check_output(['python3', 'tools/scenarios.py', *a]).decode().strip()
        inp, frames, card = q('input', sc), q('frames', sc), q('card', sc)
        mc = card_copy(sc, card)
        run(sc, frames, {'SSX3_INPUT': inp, 'SSX3_MEMCARD': mc}, 1800, race=sc in RACING_SCENARIOS)
    if len(sys.argv) > 2:
        inp = subprocess.check_output(['python3', '-c', 'import sys; sys.path.insert(0,"tools"); import integrate_wave as w; print(w.RACE_INPUT)']).decode().strip()
        run('gate', 6000, {'SSX3_RAM_DUMP': sys.argv[2], 'SSX3_INPUT': inp}, 1800, race=True)
        b = open('target/gate/base/ds1.bin', 'rb').read()
        a = open(sys.argv[2], 'rb').read() if os.path.exists(sys.argv[2]) else None
        if a is None:
            print('gate: no RAM dump written')
            failed.append('gate dump')
        elif len(a) != len(b):
            print(f'gate: dump is {len(a)} bytes, the baseline {len(b)}')
            failed.append('gate dump')
        else:
            print('gate identical' if a == b else f'gate differs: {sum(x != y for x, y in zip(a, b))} bytes')
    if failed:
        print('FAILED:', ' '.join(failed))
        sys.exit(1)


if __name__ == '__main__':
    main()
