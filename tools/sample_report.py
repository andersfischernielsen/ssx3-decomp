#!/usr/bin/env python3
"""Self and inclusive time per function of one thread of a macOS `sample` report.

    sample PID 30 1 -mayDie -file OUT.txt            # while the game runs
    uv run --with rust-demangler python3 tools/sample_report.py OUT.txt           # the main thread (the game thread)
    uv run --with rust-demangler python3 tools/sample_report.py OUT.txt --thread ssx3-frame-build --top 40
    uv run --with rust-demangler python3 tools/sample_report.py OUT.txt --callers commit_macro

Run it with `uv run --with rust-demangler python3 tools/sample_report.py ...` (the names are
demangled). Shares are of the thread's samples.
"""
import argparse
import collections
import re

import rust_demangler

LINE = re.compile(r'^(\s*[+!:| ]*)(\d+) (.*)$')
HEAD = re.compile(r'^    (\d+) Thread_')


def short(name):
    """`_RNvNtCs..._12ssx3_game_ai5ai_1211a_ai_update` -> `ssx3_game_ai::ai_12::a_ai_update`."""
    name = re.sub(r'\s+\(in [^)]*\).*$', '', name).strip()
    if not name.startswith('_R'):
        return name
    try:
        return re.sub(r'\[[0-9a-f]{16}\]', '', rust_demangler.demangle(name))
    except Exception:
        return name


def threads(path):
    """{thread title: [(depth, count, name)]} from the call graph."""
    out = {}
    cur = None
    in_graph = False
    for line in open(path, encoding='utf-8', errors='replace'):
        if line.startswith('Call graph:'):
            in_graph = True
            continue
        if not in_graph:
            continue
        if line.startswith('Total number in stack') or line.startswith('Sort by top of stack'):
            break
        if HEAD.match(line):
            cur = line.strip()
            out[cur] = []
            continue
        m = LINE.match(line.rstrip('\n'))
        if m and cur:
            out[cur].append((len(m.group(1)), int(m.group(2)), m.group(3)))
    return out


def costs(nodes, callers_of=None):
    selfc, incl = collections.Counter(), collections.Counter()
    callers = collections.Counter()
    stack = []  # (depth, name, count, children)
    def close(entry):
        d, nm, cnt, kids = entry
        selfc[nm] += cnt - kids
    for depth, count, raw in nodes:
        nm = short(raw)
        while stack and stack[-1][0] >= depth:
            close(stack.pop())
        if stack:
            stack[-1][3] += count
        names = {e[1] for e in stack}
        if nm not in names:
            incl[nm] += count
        if callers_of and callers_of in nm and stack:
            callers[stack[-1][1]] += count
        stack.append([depth, nm, count, 0])
    while stack:
        close(stack.pop())
    return selfc, incl, callers


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument('report')
    ap.add_argument('--thread', default='main-thread')
    ap.add_argument('--top', type=int, default=30)
    ap.add_argument('--grep', help='only names containing this')
    ap.add_argument('--callers', help='direct callers of functions whose name contains this')
    a = ap.parse_args()
    th = threads(a.report)
    title = next((t for t in th if a.thread in t), None)
    if title is None:
        raise SystemExit('threads: ' + '; '.join(th))
    nodes = th[title]
    total = nodes[0][1] if nodes else 1
    selfc, incl, callers = costs(nodes, a.callers)
    print(f'{title}: {total} samples')
    if a.callers:
        print(f'-- direct callers of *{a.callers}*')
        for nm, n in callers.most_common(a.top):
            print(f'{100 * n / total:6.2f}%  {nm}')
        return
    for label, c in (('self', selfc), ('inclusive', incl)):
        print(f'-- {label}')
        rows = [(nm, n) for nm, n in c.most_common() if not a.grep or a.grep in nm]
        for nm, n in rows[:a.top]:
            print(f'{100 * n / total:6.2f}%  {nm}')


if __name__ == '__main__':
    main()
