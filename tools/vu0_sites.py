#!/usr/bin/env python3
"""VU0 inventory (#410): typed functions that still use the VU0 register file.

Scans the game crates' non-test code for uses of VU0 through the machine: macro ops
(`c.vu0().madd(..)`), moves between EE and VU0 registers (`lqc2`, `sqc2`, `qmtc2`, `qmfc2`,
`cfc2`, `ctc2`), and microprogram calls (`vcallms`, `vu0lib::run`). Plain `VuF32` math and
`vu0lib`'s typed routines are not uses: they keep no VU0 state.

    python3 tools/vu0_sites.py                 # summary per crate
    python3 tools/vu0_sites.py --tsv OUT.tsv   # one row per function
    python3 tools/vu0_sites.py --crate camera  # one crate

TSV columns: crate, file, line, function, vu0 (accesses through `c.vu0()`: macro ops and
register-file reads and writes), moves (register moves),
micro (microprogram calls), ops (the distinct `c.vu0()` methods and moves used).
"""
import argparse
import collections
import os
import re
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from guest_stack import ROOT, functions, strip_comments, test_ranges  # noqa: E402

MACRO = re.compile(r'\.vu0\(\)\s*\.\s*([a-z_0-9]+)\s*\(')
VU0 = re.compile(r'\.vu0\(\)')
MOVE = re.compile(r'(?<![A-Za-z0-9_])(lqc2|sqc2|qmtc2|qmfc2|cfc2|ctc2)\s*\(')
MICRO = re.compile(r'(?<![A-Za-z0-9_])(vcallms|vcallmsr)\s*\(|vu0lib::run\b')


def scan(crates):
    rows = []
    for crate in crates:
        src = os.path.join(ROOT, 'crates', crate, 'src')
        for dirpath, _, files in os.walk(src):
            if os.path.basename(dirpath) in ('tests', 'difftest'):
                continue
            for f in files:
                if not f.endswith('.rs') or f in ('difftest.rs', 'fakes.rs'):
                    continue
                p = os.path.join(dirpath, f)
                s = strip_comments(open(p, encoding='utf-8').read())
                skip = test_ranges(s)
                fns = functions(s, skip)
                per = {}
                for rx, kind in ((VU0, 'vu0'), (MOVE, 'moves'), (MICRO, 'micro')):
                    for m in rx.finditer(s):
                        i = m.start()
                        if any(a <= i < b for a, b in skip):
                            continue
                        if s[max(0, i - 3):i] == 'fn ':
                            continue
                        owner = None
                        for name, start, b, e, _ in fns:
                            if b <= i < e and (owner is None or start > owner[1]):
                                owner = (name, start)
                        key = owner or ('<item>', i)
                        r = per.setdefault(key, {'vu0': 0, 'moves': 0, 'micro': 0, 'ops': set()})
                        r[kind] += 1
                        if kind == 'vu0':
                            op = MACRO.match(s, i)
                            r['ops'].add(op.group(1) if op else 'vu0')
                        elif kind == 'moves':
                            r['ops'].add(m.group(1))
                        else:
                            r['ops'].add(m.group(1) or 'vu0lib::run')
                for (name, start), r in per.items():
                    rows.append([crate, os.path.relpath(p, ROOT), s.count('\n', 0, start) + 1, name,
                                 r['vu0'], r['moves'], r['micro'], ','.join(sorted(r['ops']))])
    return rows


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument('--tsv')
    ap.add_argument('--crate', action='append')
    a = ap.parse_args()
    crates = sorted(d for d in os.listdir(os.path.join(ROOT, 'crates'))
                    if d.startswith('ssx3-game') and os.path.isdir(os.path.join(ROOT, 'crates', d, 'src')))
    if a.crate:
        crates = [c if c.startswith('ssx3-game') else f'ssx3-game-{c}' for c in a.crate]
    rows = scan(crates)
    if a.tsv:
        with open(a.tsv, 'w') as f:
            f.write('crate\tfile\tline\tfunction\tvu0\tmoves\tmicro\tops\n')
            for r in sorted(rows, key=lambda r: (r[0], r[1], r[2])):
                f.write('\t'.join(map(str, r)) + '\n')
    per = collections.defaultdict(lambda: [0, 0, 0, 0, set()])
    for r in rows:
        k = per[r[0]]
        k[0] += 1
        k[1] += r[4]
        k[2] += r[5]
        k[3] += r[6]
        k[4].add(r[1])
    print(f'{"crate":28} {"fns":>5} {"vu0":>6} {"moves":>6} {"micro":>6} {"files":>6}')
    tot = [0, 0, 0, 0, 0]
    for c in sorted(per, key=lambda c: -per[c][0]):
        k = per[c]
        v = k[:4] + [len(k[4])]
        tot = [x + y for x, y in zip(tot, v)]
        print(f'{c:28} {v[0]:5} {v[1]:6} {v[2]:6} {v[3]:6} {v[4]:6}')
    print(f'{"total":28} {tot[0]:5} {tot[1]:6} {tot[2]:6} {tot[3]:6} {tot[4]:6}')
    print('fns: non-test functions that use VU0 through the machine', file=sys.stderr)


if __name__ == '__main__':
    main()
