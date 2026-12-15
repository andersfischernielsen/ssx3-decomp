#!/usr/bin/env python3
"""delete_manual_macros.py CLEANUP_JSON [--write]: delete the dead macro invocations the cleanup tool could not parse.

For every `manual` item (file, line) of a cleanup_warnings plan, the statement-level macro invocation `name!(...)`
that covers that line is erased (with its attached doc comments/attributes), and afterwards every `macro_rules!`
definition no longer invoked anywhere in the file (nor re-exported with `pub(crate) use name;`) is erased too.
"""
import subprocess
import collections
import json
import re
import sys
from pathlib import Path

root = Path(subprocess.check_output(["git", "rev-parse", "--show-toplevel"], text=True).strip())
sys.path.insert(0, str(root / "tools"))
import prune_native

plan = json.loads(Path(sys.argv[1]).read_text())
write = "--write" in sys.argv
byfile = collections.defaultdict(set)
for item in plan["manual"]:   # match by NAME: the plan's line numbers refer to the file before the cleanup wrote
    byfile[root / item["file"]].add(item["name"])
total = 0
for path, names_wanted in sorted(byfile.items()):
    text = path.read_text()
    mask = prune_native.mask_rust(text)
    starts = [0] + [m.end() for m in re.finditer("\n", text)]
    invocations = []
    for m in re.finditer(r"(?m)^[ \t]*(?!macro_rules)(\w+)!\s*[\(\{\[]", mask):
        opening = m.end() - 1
        closing = prune_native.close_delimiter(mask, opening)
        stop = closing + 1 if mask[closing:closing + 1] == ";" else closing
        invocations.append((m.start(), stop, mask[m.start():stop], m.group(1)))
    ranges = []
    found = set()
    for begin, stop, body, name in invocations:
        hit = {n for n in names_wanted if re.search(rf"\b{re.escape(n)}\b", body)}
        if hit:
            found |= hit
            ranges.append((prune_native.attached_start(text, begin, mask), stop))
    for n in sorted(names_wanted - found):
        print("WARNING: no statement-level macro invocation mentions", path.name, n)
    updated = prune_native.erase(text, ranges)
    while True:   # macro definitions nothing invokes any more
        remaining = prune_native.mask_rust(updated)
        unused = []
        for m in re.finditer(r"(?m)^[ \t]*macro_rules!\s*(\w+)\s*\{", remaining):
            begin = prune_native.attached_start(updated, m.start(), remaining)
            stop = prune_native.close_delimiter(remaining, m.end() - 1)
            outside = remaining[:begin] + " " * (stop - begin) + remaining[stop:]
            uses = [u for u in re.finditer(rf"\b{re.escape(m[1])}\b", outside)]
            reexport_only = all(re.match(r"[ \t]*pub(?:\([^)]*\))?\s+use\s+" + re.escape(m[1]) + r"\s*;",
                                         outside[outside.rfind("\n", 0, u.start()) + 1:]) for u in uses)
            if not uses or reexport_only:
                unused.append((begin, stop))
                for u in uses:   # drop the re-export line as well
                    ls = outside.rfind("\n", 0, u.start()) + 1
                    le = outside.find("\n", u.start()) + 1
                    unused.append((ls, le))
        if not unused:
            break
        updated = prune_native.erase(updated, unused)
    total += len(ranges)
    print(f"{path.relative_to(root)}: invocations erased {len(ranges)}, lines {len(text.splitlines())} -> {len(updated.splitlines())}")
    if write:
        path.write_text(updated)
print("total invocations erased:", total, "" if write else "(dry run)")
