#!/usr/bin/env python3
"""Hardware-register inventory (#411): typed functions that still name PS2 hardware addresses.

Scans the game crates' non-test code for address literals in the PS2's register blocks (the
EE timers, IPU, GIF, VIF, DMAC channels, INTC, the VU memories and the GS privileged
registers) and groups them by block. A function that names one of them reaches the hardware
models through the bus. Constants count where they are defined (function `<item>`); `--uses`
also counts the functions that use a constant of this kind by name.

    python3 tools/mmio_sites.py                  # summary per block
    python3 tools/mmio_sites.py --tsv OUT.tsv    # one row per function and block
    python3 tools/mmio_sites.py --block spr      # one block (substring of its name)

TSV columns: crate, file, line, function, block, count, addresses.
"""
import argparse
import collections
import os
import re
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from guest_stack import ROOT, functions, strip_comments, test_ranges  # noqa: E402

LIT = re.compile(r'(?<![A-Za-z0-9_])0x(1[012]0[0-9a-fA-F_]{4,7})(?:u32|u64|i32|usize)?(?![0-9a-fA-F_])')
CONST = re.compile(r'\b(?:pub(?:\([a-z]+\))?\s+)?const\s+([A-Z][A-Z0-9_]*)\s*:\s*[a-z0-9]+\s*=\s*0x(1[012]0[0-9a-fA-F_]{4,7})')

# (start, end, name): the register blocks, first match wins.
BLOCKS = [
    (0x1000_0000, 0x1000_2000, 'timer'),
    (0x1000_2000, 0x1000_3000, 'ipu'),
    (0x1000_3000, 0x1000_3800, 'gif'),
    (0x1000_3800, 0x1000_3c00, 'vif0'),
    (0x1000_3c00, 0x1000_4000, 'vif1'),
    (0x1000_4000, 0x1000_8000, 'fifo'),
    (0x1000_8000, 0x1000_9000, 'dma0-vif0'),
    (0x1000_9000, 0x1000_a000, 'dma1-vif1'),
    (0x1000_a000, 0x1000_b000, 'dma2-gif'),
    (0x1000_b000, 0x1000_c000, 'dma3/4-ipu'),
    (0x1000_c000, 0x1000_d000, 'dma5-7-sif'),
    (0x1000_d000, 0x1000_d400, 'dma8-from-spr'),
    (0x1000_d400, 0x1000_e000, 'dma9-to-spr'),
    (0x1000_e000, 0x1000_f000, 'dmac'),
    (0x1000_f000, 0x1001_0000, 'intc/misc'),
    (0x1100_0000, 0x1100_4000, 'vu0-micro'),
    (0x1100_4000, 0x1100_8000, 'vu0-data'),
    (0x1100_8000, 0x1100_c000, 'vu1-micro'),
    (0x1100_c000, 0x1101_0000, 'vu1-data'),
    (0x1200_0000, 0x1200_2000, 'gs-priv'),
]


def block(addr):
    for a, b, name in BLOCKS:
        if a <= addr < b:
            return name
    return None


def crates():
    return sorted(d for d in os.listdir(os.path.join(ROOT, 'crates'))
                  if d == 'ssx3-game' or d.startswith('ssx3-game-'))


def scan(names, uses):
    rows = collections.OrderedDict()
    files = []
    for crate in names:
        src = os.path.join(ROOT, 'crates', crate, 'src')
        for dirpath, _, fs in os.walk(src):
            if os.path.basename(dirpath) in ('tests', 'difftest'):
                continue
            for f in fs:
                if f.endswith('.rs') and f not in ('difftest.rs', 'fakes.rs'):
                    files.append((crate, os.path.join(dirpath, f)))
    consts = {}
    texts = {}
    for crate, p in files:
        s = strip_comments(open(p, encoding='utf-8').read())
        skip = test_ranges(s)
        texts[p] = (crate, s, skip, functions(s, skip))
        for m in CONST.finditer(s):
            if not any(a <= m.start() < b for a, b in skip):
                b = block(int(m.group(2).replace('_', ''), 16))
                if b:
                    consts.setdefault(m.group(1), b)

    def add(crate, p, s, fns, i, blk, what):
        owner = None
        for name, start, b, e, _ in fns:
            if b <= i < e and (owner is None or start > owner[1]):
                owner = (name, start)
        name, start = owner or ('<item>', i)
        line = s.count('\n', 0, start) + 1
        key = (crate, os.path.relpath(p, ROOT), name, blk)
        r = rows.setdefault(key, {'line': line, 'count': 0, 'what': set()})
        r['count'] += 1
        r['what'].add(what)

    use_rx = re.compile(r'\b(' + '|'.join(map(re.escape, consts)) + r')\b') if uses and consts else None
    for p, (crate, s, skip, fns) in texts.items():
        for m in LIT.finditer(s):
            if any(a <= m.start() < b for a, b in skip):
                continue
            addr = int(m.group(1).replace('_', ''), 16)
            blk = block(addr)
            if blk:
                add(crate, p, s, fns, m.start(), blk, f'{addr:#010x}')
        if use_rx:
            for m in use_rx.finditer(s):
                if any(a <= m.start() < b for a, b in skip):
                    continue
                if re.match(r'\s*:', s[m.end():m.end() + 3]):
                    continue  # the definition
                add(crate, p, s, fns, m.start(), consts[m.group(1)], m.group(1))
    return rows


def main():
    ap = argparse.ArgumentParser(description=__doc__.split('\n')[0])
    ap.add_argument('--tsv')
    ap.add_argument('--block')
    ap.add_argument('--crate')
    ap.add_argument('--uses', action='store_true', help='also count uses of the constants')
    a = ap.parse_args()
    names = [c for c in crates() if not a.crate or a.crate in c]
    rows = scan(names, a.uses)
    if a.block:
        rows = {k: v for k, v in rows.items() if a.block in k[3]}
    if a.tsv:
        with open(a.tsv, 'w') as f:
            f.write('crate\tfile\tline\tfunction\tblock\tcount\taddresses\n')
            for (crate, p, fn, blk), r in rows.items():
                f.write(f'{crate}\t{p}\t{r["line"]}\t{fn}\t{blk}\t{r["count"]}\t'
                        f'{",".join(sorted(r["what"]))}\n')
    per = collections.defaultdict(lambda: [set(), 0, set()])
    for (crate, p, fn, blk), r in rows.items():
        e = per[blk]
        e[0].add((p, fn))
        e[1] += r['count']
        e[2].add(p)
    print(f'{"block":16} {"fns":>5} {"refs":>6} {"files":>6}')
    for blk in [b[2] for b in BLOCKS]:
        if blk in per:
            fns, n, fs = per[blk]
            print(f'{blk:16} {len(fns):5} {n:6} {len(fs):6}')
    print('fns: non-test functions (or <item> for constants) naming a register of the block',
          file=sys.stderr)


if __name__ == '__main__':
    main()
