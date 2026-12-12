#!/usr/bin/env python3
"""normalize_candidates.py CLUSTER [TESTLIST]: make a batch's candidates.json files collect.py-clean.

- strips a leading `ssx3_game_fe::` (and `<unit>::`) from test/core/adapter names (writers disagree on the form)
- moves non-address entries out of `dependencies` into `frontiers` (installed-owner notes are not pending deps)
- core=null on a candidate: use the adapter name (a bare-return function whose adapter is the whole typed body)
- verifies every candidate's test exists in the test list (TESTLIST: a file with one test path per line)
"""
import subprocess
import json
import re
import sys
from pathlib import Path

root = Path(subprocess.check_output(["git", "rev-parse", "--show-toplevel"], text=True).strip())
cluster = sys.argv[1]
out = root / "target/gate/native" / cluster
names = set(Path(sys.argv[2]).read_text().split()) if len(sys.argv) > 2 else None
fixed = deps = cores = missing = 0
for assignment in json.loads((out / "assignments.json").read_text()):
    path = out / assignment["unit"] / "candidates.json"
    rows = json.loads(path.read_text())
    for row in rows:
        test = row.get("test")
        if test and test.startswith("ssx3_game_fe::"):
            row["test"] = test.removeprefix("ssx3_game_fe::")
            fixed += 1
        for key in ("core", "adapter"):
            value = row.get(key)
            if value:
                stripped = value.removeprefix("ssx3_game_fe::").removeprefix(assignment["unit"] + "::")
                if stripped != value:
                    row[key] = stripped
                    fixed += 1
        if row["status"] in ("left", "legacy", "left_legacy"):
            row["status"] = "left-legacy"
            fixed += 1
        if row["status"] == "left-legacy":
            for key in ("core", "adapter", "test"):
                row[key] = None
        bad = [v for v in row["dependencies"] if not re.fullmatch(r"[0-9a-f]{8}", v)]
        if bad:
            row["dependencies"] = [v for v in row["dependencies"] if v not in bad]
            row["frontiers"] = row["frontiers"] + ["note (not a pending dependency): " + "; ".join(bad)]
            deps += 1
        if row["status"] == "candidate":
            if not row.get("core") and row.get("adapter"):
                row["core"] = row["adapter"]
                cores += 1
            if names is not None and row["test"] not in names:
                missing += 1
                print("MISSING TEST", assignment["unit"], row["address"], row["test"])
    path.write_text(json.dumps(rows, indent=2) + "\n")
print(f"{cluster}: prefix fixed {fixed}, dependencies moved {deps}, cores defaulted {cores}, missing tests {missing}")
