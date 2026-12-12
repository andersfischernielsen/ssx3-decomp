#!/usr/bin/env python3
"""gate_lib_only.py LIBLOG [--write]: put #[cfg(test)] on every item a PRODUCTION-only check flags.

Procedure after a prune:
  1. cargo check --profile game -p CRATE --tests            -> TESTLOG: everything flagged is dead even for the tests:
     cleanup_warnings.py TESTLOG --write (and delete_manual_macros.py for the macro rows it lists), then repeat 1 until clean;
  2. cargo check --profile game -p CRATE --lib              -> LIBLOG: what is still flagged is used only by tests:
     gate_lib_only.py LIBLOG --write;
  3. cargo check --lib --tests must then be warning-free.
(cargo prints a warning shared by both targets once, as a duplicate, so one combined log cannot tell the cases apart.)
Insertion is bottom-up per file, so the log's line numbers stay valid.
"""
import collections
import re
import subprocess
import sys
from pathlib import Path

root = Path(subprocess.check_output(["git", "rev-parse", "--show-toplevel"], text=True).strip())
log = Path(sys.argv[1]).resolve()
write = "--write" in sys.argv
text = log.read_text(errors="replace")
KINDS = r"warning: (unused import|constant|function|static|enum|struct)"
per_file = collections.defaultdict(set)
for b in re.split(r"(?=^warning)", text, flags=re.M):
    if re.match(KINDS, b):
        m = re.search(r"--> ([^:\n]+):(\d+)", b)
        per_file[m.group(1)].add(int(m.group(2)))
done, manual = 0, []
for f, wanted in per_file.items():
    path = root / f
    lines = path.read_text().split("\n")
    for ln in sorted(wanted, reverse=True):
        t = lines[ln - 1]
        if "{" in t and re.match(r"\s*(pub(\([^)]*\))?\s+)?use\b", t):
            manual.append((f, ln))
            continue
        if write:
            lines.insert(ln - 1, re.match(r"\s*", t).group(0) + "#[cfg(test)]")
        done += 1
    if write:
        path.write_text("\n".join(lines))
print(f"items {'gated' if write else 'found'}: {done}; manual (grouped imports): {manual}")
