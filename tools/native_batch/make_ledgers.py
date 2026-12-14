#!/usr/bin/env python3
"""make_ledgers.py CLUSTER NAME [--write]: docs/porting/fe-NAME-args.tsv (decided pairs on installed boundaries)
and the held entries appended to docs/porting/fe-held.tsv (entries not yet in it)."""
import subprocess
import collections
import csv
import json
import re
import sys
from pathlib import Path

root = Path(subprocess.check_output(["git", "rev-parse", "--show-toplevel"], text=True).strip())
cluster, name = sys.argv[1], sys.argv[2]
write = "--write" in sys.argv
out = root / "target/gate/native" / cluster
entries = json.loads((out / "candidate-index.json").read_text())
selected = {row["address"] for row in json.loads((out / "registration-applied.json").read_text())["selected"]} \
    if (out / "registration-applied.json").exists() else \
    {row["address"] for row in json.loads((out / "registration-plan.json").read_text())["selected"]}
by_test = {e["test"]: e for e in entries if e["status"] == "candidate"}
pair_cases = json.loads((out / "effective-pair-cases.json").read_text())
scanned = {" ".join(l.split()[:2]): l.split()[2] for l in (out / "argreads.tsv").read_text().splitlines() if len(l.split()) == 3}
rows = collections.defaultdict(lambda: {"entries": set(), "status": set(), "proof": ""})
unit_dec = collections.defaultdict(dict)       # (callee, reg) -> entry -> (decision, proof)
for unit in sorted({e["unit"] for e in entries}):
    p = out / unit / "audit-decisions.tsv"
    if p.exists():
        for r in csv.DictReader(p.open(), delimiter="\t"):
            if r.get("callee"):
                for a in [x.lower().removeprefix("0x") for x in re.split(r"[,\s]+", r.get("entries", "")) if x]:
                    unit_dec[(r["callee"].lower().removeprefix("0x").zfill(8), r["register"].lower())][a] = (r["decision"], r["proof"])
loc = {}
lp = out / "locale-format-decisions.tsv"
if lp.exists():
    for r in csv.DictReader(lp.open(), delimiter="\t"):
        for a in [x.lower().removeprefix("0x") for x in re.split(r"[,\s]+", r.get("entries", "")) if x]:
            loc[(r["callee"].lower().removeprefix("0x").zfill(8), r["register"].lower(), a)] = r["proof"]
acc = {}
ap = root / "docs/porting/native-accepted-decisions.tsv"
for r in csv.DictReader(ap.open(), delimiter="\t"):
    acc[(r["callee"].lower().zfill(8), r["register"].lower())] = r["proof"]
for pair, cases in sorted(pair_cases.items()):
    callee, reg = pair.split()
    if scanned[pair] == "no" and callee not in ("00200ac0", "0020a4e0"):
        continue
    for case in cases:
        e = by_test.get(case)
        if not e or e["address"] not in selected:
            continue
        a = e["address"]
        d = unit_dec.get((callee, reg), {}).get(a)
        if (callee, reg, a) in loc and (d is None or d[0] not in ("NO-READ", "FIXED")):
            status, proof = "CLOSED-LOCALE-FORMAT", loc[(callee, reg, a)]
        elif d and d[0] in ("NO-READ", "FIXED"):
            status, proof = f"CLOSED-{cluster.upper()}-{d[0]}", d[1]
        elif (callee, reg) in acc and int(callee, 16) >= 0x100000:
            status, proof = f"ACCEPTED-{cluster.upper()}-ASSUMPTION", acc[(callee, reg)]
        else:
            status, proof = "UNDECIDED", ""
        key = (callee, reg)
        rows[key]["entries"].add(a)
        rows[key]["status"].add(status)
        if len(proof) > len(rows[key]["proof"]):
            rows[key]["proof"] = proof
lines = ["callee\tregister\tscanner\tstatus\tentries\tproof"]
for (callee, reg), v in sorted(rows.items()):
    lines.append("\t".join([callee, reg, scanned.get(f"{callee} {reg}", "?"), "+".join(sorted(v["status"])),
                            ",".join(sorted(v["entries"])), re.sub(r"\s+", " ", v["proof"])[:600]]))
undecided = [l for l in lines if "UNDECIDED" in l]
held_rows = []
held_path = root / "docs/porting/fe-held.tsv"
known = {l.split("\t")[0] for l in held_path.read_text().splitlines()[1:]}
qual = {}
for unit in sorted({e["unit"] for e in entries}):
    for r in csv.DictReader((out / unit / "qualification.tsv").open(), delimiter="\t"):
        qual[r["address"].removeprefix("0x").lower()] = r
for e in entries:
    if e["address"] in selected or e["address"] in known:
        continue
    q = qual.get(e["address"], {})
    why = (e.get("reason") if e["status"] == "left-legacy" else q.get("frontier")) or ""
    held_rows.append("\t".join([e["address"], e["name"], e["unit"],
                                ("legacy: " if e["status"] == "left-legacy" else "") + re.sub(r"\s+", " ", why)[:200]]))
print(f"{cluster}: ledger rows {len(lines) - 1} (undecided: {len(undecided) - 1 if undecided else 0}), held rows to append {len(held_rows)}")
if write:
    (root / f"docs/porting/fe-{name}-args.tsv").write_text("\n".join(lines) + "\n")
    with held_path.open("a") as f:
        f.write("\n".join(held_rows) + "\n")
