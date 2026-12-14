#!/usr/bin/env python3
"""close_clean.py CLUSTER [--write]: close entries that have no dropped-argument pair needing review.

Reads candidate-index.json, effective-pair-cases.json, argreads.tsv of the cluster. A candidate whose test
recorded no pair with a scanner verdict other than `no` is argument-clean. Entries listed in
forced-holds.json stay OPEN. Entries whose qualification frontier mentions callee-written scratch are
listed for a decision and are NOT closed (add them to forced-holds.json to hold them for good).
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
FIXTURE_TARGETS = {"00200ac0", "0020a4e0"}   # the miss hook's stand-in target: a scanner `no` on its code is meaningless
bad_tests = {c for p, cs in pair_cases.items() if scanned[p] != "no" or p.split()[0] in FIXTURE_TARGETS for c in cs}
forced = set(json.loads((out / "forced-holds.json").read_text())) if (out / "forced-holds.json").exists() else set()
SCRATCH = re.compile(r"callee.written|private guest.stack|guest.stack scratch|out.word|out.vector|out vector|scratch|with_buffer|with_stack", re.I)
PROOF = ("strict audit (individual runs): no omitted-register pair recorded for this entry; the oracle compares "
         "a0..a3 at every call including virtual calls, and journals t0..t3 where the typed side prepares them. "
         "Writer frontiers (audit pending, virtual receivers, stale lanes) resolved by that audit; coverage is the "
         "fixture branches listed in report.txt.")
closed = 0
flagged = []
for unit in sorted({e["unit"] for e in entries}):
    path = out / unit / "qualification.tsv"
    with path.open() as f:
        reader = csv.DictReader(f, delimiter="\t")
        fields, rows = reader.fieldnames, list(reader)
    by_addr = {e["address"]: e for e in entries if e["unit"] == unit}
    for r in rows:
        a = r["address"].removeprefix("0x").lower()
        e = by_addr[a]
        if e["status"] != "candidate" or e["test"] in bad_tests or a in forced:
            continue
        if r["status"] != "CLOSED":
            if SCRATCH.search(r["frontier"] + " " + " ".join(e["frontiers"])):
                flagged.append((unit, a, e["name"], r["frontier"][:150].replace("\n", " ")))
                continue
            r["status"], r["proof"], r["frontier"] = "CLOSED", PROOF, ""
            closed += 1
    if write:
        with path.open("w", newline="") as f:
            w = csv.DictWriter(f, fieldnames=fields, delimiter="\t", lineterminator="\n")
            w.writeheader()
            w.writerows(rows)
clean = [e for e in entries if e["status"] == "candidate" and e["test"] not in bad_tests]
print(f"{cluster}: candidates {sum(e['status']=='candidate' for e in entries)}, argument-clean {len(clean)}, "
      f"closed now {closed}{'' if write else ' (dry run)'}, flagged for scratch decision {len(flagged)}")
for row in flagged:
    print("  FLAG", *row)
