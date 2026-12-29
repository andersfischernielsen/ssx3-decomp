#!/usr/bin/env python3
"""Writer lists for the pending tests that still fail (#412, docs/porting/pending-brief.md).

Reads the logs of `vectors.py record --pending --logs DIR` (one `<crate>.log` per crate, a
`==== name: status` block per failed test), finds each test's file, and cuts the failures into
writer lists of about BUDGET tests: a file is never split between two lists, and a list holds
one crate's files only.

    python3 tools/pending_lists.py LOGDIR OUTDIR [BUDGET]

Writes OUTDIR/list-<n>.txt (per test: name, file, status and the panic) and OUTDIR/lists.tsv
(list, crate, tests, files).
"""
import os
import re
import sys
from collections import OrderedDict, defaultdict

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))


def blocks(log):
    """(name, status, text) per failed test of a crate log."""
    text = open(log, encoding='utf-8', errors='replace').read()
    parts = re.split(r'^==== ', text, flags=re.M)[1:]
    for p in parts:
        head, _, body = p.partition('\n')
        name, _, status = head.rpartition(': ')
        yield name.strip(), status.strip(), body


def panic(body):
    """The panic message of a test's output (or its last lines when there is none)."""
    lines = body.splitlines()
    for i, l in enumerate(lines):
        if ' panicked at ' in l:
            out = []
            for m in lines[i:]:
                if m.startswith('note: run with') or m.startswith('failures:'):
                    break
                out.append(m)
            return '\n'.join(out[:30]).rstrip()
    tail = [l for l in lines if l.strip()][-12:]
    return '\n'.join(tail)


def find_file(crate, name):
    """The source file of test `name` (`a::b::tests::t`), by module path, else by search."""
    src = os.path.join(ROOT, 'crates', crate, 'src')
    mods = [m for m in name.split('::')[:-1] if m not in ('tests',) and not m.endswith('_tests')]
    for base in (src, os.path.join(src, 'game')):
        for k in range(len(mods), 0, -1):
            path = os.path.join(base, *mods[:k])
            for cand in (path + '.rs', os.path.join(path, 'mod.rs')):
                if os.path.isfile(cand):
                    return os.path.relpath(cand, ROOT)
    leaf = name.split('::')[-1]
    for dp, _, fs in os.walk(src):
        for f in fs:
            if f.endswith('.rs'):
                p = os.path.join(dp, f)
                if re.search(r'\b' + re.escape(leaf) + r'\b', open(p, encoding='utf-8').read()):
                    return os.path.relpath(p, ROOT)
    return '?'


def main():
    if len(sys.argv) < 3:
        sys.exit(__doc__)
    logdir, outdir = sys.argv[1], sys.argv[2]
    budget = int(sys.argv[3]) if len(sys.argv) > 3 else 40
    os.makedirs(outdir, exist_ok=True)
    per_crate = OrderedDict()
    for log in sorted(os.listdir(logdir)):
        if not log.endswith('.log') or not log.startswith('ssx3-'):
            continue
        crate = log[:-4]
        files = defaultdict(list)
        for name, status, body in blocks(os.path.join(logdir, log)):
            files[find_file(crate, name)].append((name, status, panic(body)))
        if files:
            per_crate[crate] = files
    n = 0
    rows = []
    for crate, files in per_crate.items():
        cur, cur_files = [], []

        def flush():
            nonlocal n, cur, cur_files
            if not cur:
                return
            n += 1
            with open(os.path.join(outdir, f'list-{n}.txt'), 'w') as f:
                f.write(f'# crate {crate}; files: {" ".join(cur_files)}\n\n')
                for file, name, status, msg in cur:
                    f.write(f'==== {name}\nfile: {file}\nstatus: {status}\n{msg}\n\n')
            rows.append((n, crate, len(cur), ' '.join(cur_files)))
            cur, cur_files = [], []

        for file in sorted(files, key=lambda f: -len(files[f])):
            if cur and len(cur) + len(files[file]) > budget:
                flush()
            cur += [(file, *t) for t in files[file]]
            cur_files.append(file)
        flush()
    with open(os.path.join(outdir, 'lists.tsv'), 'w') as f:
        f.write('list\tcrate\ttests\tfiles\n')
        for r in rows:
            f.write('\t'.join(map(str, r)) + '\n')
    for r in rows:
        print(f'list-{r[0]:<3} {r[1]:22} {r[2]:4}  {r[3][:90]}')


if __name__ == '__main__':
    main()
