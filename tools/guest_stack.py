#!/usr/bin/env python3
"""Guest-stack inventory (#408): typed functions that still keep data on the guest stack.

Scans the game crates' non-test code for functions that move the guest stack pointer
(`c.g[SP][0] = ...`, `Frame::open`). A function that moves it and takes a closure is a
scratch helper (`with_stack`, `framed`, ...); every non-test call of a helper is a use.

    python3 tools/guest_stack.py                 # summary per crate
    python3 tools/guest_stack.py --tsv OUT.tsv   # one row per site
    python3 tools/guest_stack.py --crate fe      # one crate

TSV columns: crate, file, line, function, kind (`open`: moves sp itself; `use`: calls a
scratch helper), helper (for `use`), bytes (the size argument when it is a literal).
"""
import argparse
import os
import re
import sys

ROOT = os.path.join(os.path.dirname(os.path.abspath(__file__)), '..')
SP_WRITE = re.compile(r'g\[(?:SP|29)\]\[0\]\s*=(?!=)|Frame::open\(')
FN = re.compile(r'^\s*(?:pub(?:\([^)]*\))?\s+)?(?:async\s+)?fn\s+([A-Za-z_][A-Za-z0-9_]*)', re.M)


def strip_comments(s):
    """Blank out comments and string literals, keeping offsets and newlines."""
    out = list(s)
    i, n = 0, len(s)
    while i < n:
        if s.startswith('//', i):
            j = s.find('\n', i)
            j = n if j < 0 else j
            for k in range(i, j):
                out[k] = ' '
            i = j
        elif s.startswith('/*', i):
            j = s.find('*/', i + 2)
            j = n if j < 0 else j + 2
            for k in range(i, j):
                if out[k] != '\n':
                    out[k] = ' '
            i = j
        elif s[i] == '"' and (i == 0 or s[i - 1] not in "'\\b"):
            j = i + 1
            while j < n and s[j] != '"':
                j += 2 if s[j] == '\\' else 1
            for k in range(i + 1, min(j, n)):
                if out[k] != '\n':
                    out[k] = ' '
            i = j + 1
        else:
            i += 1
    return ''.join(out)


def block_end(s, open_at):
    """Index after the `}` matching the `{` at `open_at`."""
    depth = 0
    for i in range(open_at, len(s)):
        if s[i] == '{':
            depth += 1
        elif s[i] == '}':
            depth -= 1
            if depth == 0:
                return i + 1
    return len(s)


def test_ranges(s):
    """Ranges of `#[cfg(test)]` / `#[cfg(all(test, ...))]` items (modules and functions)."""
    ranges = []
    for m in re.finditer(r'#\[cfg\((?:test|all\(test[^\]]*)\)\]', s):
        b = s.find('{', m.end())
        semi = s.find(';', m.end())
        if b < 0 or (0 <= semi < b):
            continue
        ranges.append((m.start(), block_end(s, b)))
    for m in re.finditer(r'#\[test\]', s):
        b = s.find('{', m.end())
        if b >= 0:
            ranges.append((m.start(), block_end(s, b)))
    return ranges


def functions(s, skip):
    """(name, start, body_start, body_end, header) of every fn outside `skip`."""
    def skipped(i):
        return any(a <= i < b for a, b in skip)
    out = []
    for m in FN.finditer(s):
        if skipped(m.start()):
            continue
        b = s.find('{', m.end())
        semi = s.find(';', m.end())
        if b < 0 or (0 <= semi < b and '(' not in s[m.end():semi]):
            continue
        out.append((m.group(1), m.start(), b, block_end(s, b), s[m.start():b]))
    return out


def scan(crates):
    rows = []
    helpers_by_crate = {}
    sources = {}
    for crate in crates:
        src = os.path.join(ROOT, 'crates', crate, 'src')
        for dirpath, _, files in os.walk(src):
            for f in files:
                if not f.endswith('.rs'):
                    continue
                p = os.path.join(dirpath, f)
                raw = open(p, encoding='utf-8').read()
                s = strip_comments(raw)
                if os.path.basename(dirpath) in ('tests', 'difftest') or f in ('difftest.rs', 'fakes.rs'):
                    continue
                skip = test_ranges(s)
                sources[p] = (crate, s, skip)
                for name, start, b, e, header in functions(s, skip):
                    # Nested fns are scanned on their own; a parent counts only its own lines.
                    body = s[b:e]
                    if SP_WRITE.search(body):
                        line = s.count('\n', 0, start) + 1
                        helper = 'FnOnce' in header or 'FnMut' in header or 'Fn(' in header
                        if helper:
                            helpers_by_crate.setdefault(crate, set()).add(name)
                        rows.append([crate, os.path.relpath(p, ROOT), line, name,
                                     'helper' if helper else 'open', '', size_of(body)])
    every_helper = set().union(*helpers_by_crate.values()) if helpers_by_crate else set()
    if every_helper:
        call = re.compile(r'(?<![A-Za-z0-9_])(' + '|'.join(sorted(map(re.escape, every_helper))) + r')\s*\(')
        for p, (crate, s, skip) in sources.items():
            fns = functions(s, skip)
            for m in call.finditer(s):
                i = m.start()
                if any(a <= i < b for a, b in skip):
                    continue
                if re.match(r'fn\s', s[max(0, i - 3):i + 0] + ' ') or s[max(0, i - 3):i] == 'fn ':
                    continue
                owner = None
                for name, start, b, e, _ in fns:
                    if b <= i < e and (owner is None or start > owner[1]):
                        owner = (name, start)
                if owner is None or owner[0] == m.group(1):
                    continue
                size = re.match(r'\s*\(\s*c\s*,\s*(0x[0-9a-fA-F_]+|\d+)', s[m.end() - 1:])
                rows.append([crate, os.path.relpath(p, ROOT), s.count('\n', 0, i) + 1, owner[0], 'use',
                             m.group(1), size.group(1) if size else ''])
    return rows


def size_of(body):
    m = re.search(r'Frame::open\(\s*c\s*,\s*(0x[0-9a-fA-F_]+|\d+)', body)
    if m:
        return m.group(1)
    m = re.search(r'wrapping_sub\(\s*(0x[0-9a-fA-F_]+|\d+)\s*\)', body)
    return m.group(1) if m else ''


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
            f.write('crate\tfile\tline\tfunction\tkind\thelper\tbytes\n')
            for r in sorted(rows, key=lambda r: (r[0], r[1], r[2])):
                f.write('\t'.join(map(str, r)) + '\n')
    per = {}
    for r in rows:
        k = per.setdefault(r[0], {'helper': 0, 'open': 0, 'use': set(), 'files': set()})
        if r[4] == 'use':
            k['use'].add((r[1], r[3]))
        else:
            k[r[4]] += 1
        if r[4] != 'helper':
            k['files'].add(r[1])
    print(f'{"crate":28} {"helpers":>7} {"open":>5} {"users":>6} {"files":>5}')
    tot = [0, 0, 0, 0]
    for c in sorted(per, key=lambda c: -(per[c]['open'] + len(per[c]['use']))):
        k = per[c]
        v = [k['helper'], k['open'], len(k['use']), len(k['files'])]
        tot = [x + y for x, y in zip(tot, v)]
        print(f'{c:28} {v[0]:7} {v[1]:5} {v[2]:6} {v[3]:5}')
    print(f'{"total":28} {tot[0]:7} {tot[1]:5} {tot[2]:6} {tot[3]:5}')
    print('open: functions that move sp themselves; users: functions that call a scratch helper', file=sys.stderr)


if __name__ == '__main__':
    main()
