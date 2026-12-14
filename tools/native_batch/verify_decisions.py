#!/usr/bin/env python3
"""verify_decisions.py CLUSTER [--write]: reconcile reviewer decisions with the latest audit.

For every candidate entry: its pairs (scanner verdict != no) come from effective-pair-cases.json/argreads.tsv.
Each pair must be covered by a decision row (callee, register, entry) in <unit>/audit-decisions.tsv; NO-READ and
FIXED close it, OPEN or missing do not. An entry marked CLOSED in qualification.tsv with an uncovered/OPEN pair is
downgraded to OPEN (with --write) and listed. An entry whose pairs are all NO-READ may stay OPEN for other reasons.
"""
import subprocess
import collections
import csv
import json
import re
import sys
from pathlib import Path

root = Path(subprocess.check_output(["git", "rev-parse", "--show-toplevel"], text=True).strip())
cluster = sys.argv[1]
write = "--write" in sys.argv
out = root / "target/gate/native" / cluster
entries = json.loads((out / "candidate-index.json").read_text())
pair_cases = json.loads((out / "effective-pair-cases.json").read_text())
scanned = {" ".join(l.split()[:2]): l.split()[2]
           for l in (out / "argreads.tsv").read_text().splitlines() if len(l.split()) == 3}
by_test = {e["test"]: e for e in entries if e["status"] == "candidate"}
decisions = collections.defaultdict(dict)   # (callee, reg) -> {entry -> decision}
generic = collections.defaultdict(set)      # (callee, reg) -> decisions without an entry list
for unit in sorted({e["unit"] for e in entries}):
    path = out / unit / "audit-decisions.tsv"
    if not path.exists():
        continue
    with path.open() as stream:
        for row in csv.DictReader(stream, delimiter="\t"):
            key = (row["callee"].lower().removeprefix("0x").zfill(8), row["register"].lower())
            ents = [x.lower().removeprefix("0x") for x in re.split(r"[,\s]+", row.get("entries", "")) if x]
            for a in ents:
                decisions[key][a] = row["decision"]
            if not ents:
                generic[key].add(row["decision"])
# The fixture's miss hook sits on a REAL function (EventSelect_OnActivate), so a scanner verdict on its code
# proves nothing about the real virtual targets: pairs on these targets always need a reviewer decision.
FIXTURE_TARGETS = {"00200ac0", "0020a4e0"}
accepted = {}
acc_path = root / "docs/porting/native-accepted-decisions.tsv"
if acc_path.exists():
    with acc_path.open() as stream:
        for row in csv.DictReader(stream, delimiter="\t"):
            accepted[(row["callee"].lower().zfill(8), row["register"].lower())] = row["decision"]
loc_path = out / "locale-format-decisions.tsv"
if loc_path.exists():
    with loc_path.open() as stream:
        for row in csv.DictReader(stream, delimiter="\t"):
            key = (row["callee"].lower().removeprefix("0x").zfill(8), row["register"].lower())
            for a in [x.lower().removeprefix("0x") for x in re.split(r"[,\s]+", row.get("entries", "")) if x]:
                if decisions[key].get(a) not in ("NO-READ", "FIXED"):   # a later NO-READ resolves an OPEN row
                    decisions[key][a] = row["decision"]
problems = collections.defaultdict(list)
closed_entries = collections.Counter()
for pair, cases in pair_cases.items():
    callee, reg = pair.split()
    if scanned[pair] == "no" and callee not in FIXTURE_TARGETS:
        continue
    for case in cases:
        e = by_test.get(case)
        if not e:
            continue
        decision = decisions.get((callee, reg), {}).get(e["address"])
        if decision not in ("NO-READ", "FIXED") and (callee, reg) in accepted and callee not in FIXTURE_TARGETS \
                and int(callee, 16) >= 0x100000:
            decision = accepted[(callee, reg)]   # a global decision on a real callee
        if decision is None:
            decision = "UNCOVERED"
        if decision not in ("NO-READ", "FIXED"):
            problems[e["address"]].append(f"{pair}={decision}")
qual = {}
for unit in sorted({e["unit"] for e in entries}):
    path = out / unit / "qualification.tsv"
    with path.open() as stream:
        reader = csv.DictReader(stream, delimiter="\t")
        fields, rows = reader.fieldnames, list(reader)
    changed = False
    for r in rows:
        a = r["address"].removeprefix("0x").lower()
        qual[a] = r
        if a in problems and r["status"] == "CLOSED":
            closed_entries[unit] += 1
            if write:
                r["status"] = "OPEN"
                r["frontier"] = "pair not closed by the review: " + "; ".join(problems[a][:6])
                changed = True
    if write and changed:
        with path.open("w", newline="") as stream:
            w = csv.DictWriter(stream, fieldnames=fields, delimiter="\t", lineterminator="\n")
            w.writeheader()
            w.writerows(rows)
uncovered = sum(1 for a, ps in problems.items() if any(p.endswith("UNCOVERED") for p in ps))
print(f"{cluster}: entries with an open/uncovered pair: {len(problems)} (uncovered: {uncovered}); "
      f"of which marked CLOSED (downgraded{'' if write else ' only with --write'}): {sum(closed_entries.values())}")
print("  by unit:", dict(closed_entries))
for a, ps in list(problems.items())[:8]:
    print("  ", a, qual[a]["status"], ps[:2])
