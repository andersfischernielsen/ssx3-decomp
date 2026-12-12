#!/usr/bin/env python3
"""promote_open.py CLUSTER [--write]: promote OPEN entries whose pairs are all decided to CLOSED.

Runs after verify_decisions.py logic (same decision sources, incl. accepted-decisions.tsv and locale-format
decisions). An OPEN candidate with no open/uncovered pair is listed with its frontier; it is promoted only when the
frontier carries no other hold (callee-written scratch / rule 4, dependency, continuation, output provenance,
register memento, equivalence, writer 'not rewritten'), and it is not in forced-holds.json.
"""
import collections
import csv
import json
import re
import subprocess
import sys
from pathlib import Path

root = Path(subprocess.check_output(["git", "rev-parse", "--show-toplevel"], text=True).strip())
cluster = sys.argv[1]
write = "--write" in sys.argv
out = root / "target/gate/native" / cluster
# reuse verify_decisions' pair logic by running it in-process
ns = {"__name__": "vd", "sys": sys}
sys.argv = ["verify_decisions.py", cluster]
src = (root / "tools/native_batch/verify_decisions.py").read_text()
exec(compile(src, "verify_decisions.py", "exec"), ns)
problems = ns["problems"]
entries = json.loads((out / "candidate-index.json").read_text())
forced = set(json.loads((out / "forced-holds.json").read_text())) if (out / "forced-holds.json").exists() else set()
HOLD = re.compile(r"scratch|rule 4|private|guest.stack|callee-written|out.word|provenance|memento|equivalen|"
                  r"not rewritten|dependenc|continuation|uninitiali|str_hash", re.I)
promote, held = [], []
for unit in sorted({e["unit"] for e in entries}):
    path = out / unit / "qualification.tsv"
    with path.open() as f:
        reader = csv.DictReader(f, delimiter="\t")
        fields, rows = reader.fieldnames, list(reader)
    by_addr = {e["address"]: e for e in entries if e["unit"] == unit}
    for r in rows:
        a = r["address"].removeprefix("0x").lower()
        e = by_addr[a]
        if e["status"] != "candidate" or r["status"] == "CLOSED" or a in problems or a in forced:
            continue
        if HOLD.search(r["frontier"] or "") or HOLD.search(" ".join(e["frontiers"])):
            held.append((unit, a, e["name"], (r["frontier"] or "")[:140].replace("\n", " ")))
            continue
        promote.append((unit, a, e["name"], (r["frontier"] or "")[:100].replace("\n", " ")))
        r["status"] = "CLOSED"
        r["proof"] = ("every dropped-argument pair of this entry is decided NO-READ or FIXED (reviewer decisions, "
                      "accepted-decisions.tsv, locale-format decisions); no other hold")
        r["frontier"] = ""
    if write:
        with path.open("w", newline="") as f:
            w = csv.DictWriter(f, fieldnames=fields, delimiter="\t", lineterminator="\n")
            w.writeheader()
            w.writerows(rows)
print(f"{cluster}: promoted {len(promote)}{'' if write else ' (dry run)'}, still held for another reason {len(held)}")
for row in promote[:60]:
    print("  PROMOTE", *row)
for row in held[:40]:
    print("  HOLD   ", *row)
