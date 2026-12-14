#!/usr/bin/env python3
"""register_qualified.py CLUSTER [--write]: fill each module's TYPED table with the qualified entries.

An entry is installed when its candidate-index row is a candidate, its qualification row is CLOSED, its test
passed in the latest effective results, it is not in forced-holds.json, and every dependency is itself
installed (or already installed before). Dry run writes registration-plan.json and registration.patch;
--write applies exactly that plan.
"""
import subprocess
import collections
import csv
import difflib
import hashlib
import json
import re
import sys
from pathlib import Path

root = Path(subprocess.check_output(["git", "rev-parse", "--show-toplevel"], text=True).strip())
sys.path.insert(0, str(root / "tools"))
import prune_native

cluster = sys.argv[1]
write = "--write" in sys.argv
out = root / "target/gate/native" / cluster
entries = json.loads((out / "candidate-index.json").read_text())
results = json.loads((out / "effective-results.json").read_text())
passing = {row["name"] for row in results if row["exit"] == 0}
# the installed set is read from the live TYPED tables when the tool runs (a stacked series installs batch after batch,
# so the cluster file written at preparation time goes stale); the first dry run records it for the later --write.
before = prune_native.installed_typed_addresses(root) if not write else \
    set(json.loads((out / "installed-before.json").read_text()))
if not write:
    (out / "installed-before.json").write_text(json.dumps(sorted(before)) + "\n")
by_address = {row["address"]: row for row in entries}
assert len(by_address) == len(entries)
qualified = {}
for unit in sorted({row["unit"] for row in entries}):
    with (out / unit / "qualification.tsv").open() as stream:
        for row in csv.DictReader(stream, delimiter="\t"):
            address = row["address"].removeprefix("0x").lower()
            assert address in by_address and by_address[address]["unit"] == unit, row
            assert address not in qualified, row
            qualified[address] = row
selected = {row["address"] for row in entries
            if row["status"] == "candidate" and qualified[row["address"]]["status"] == "CLOSED"
            and row["test"] in passing}
forced_path = out / "forced-holds.json"
forced = set(json.loads(forced_path.read_text())) if forced_path.exists() else set()
selected -= forced
installed_before = {f"{value:08x}" for value in before}
while True:
    blocked = {a for a in selected if set(by_address[a]["dependencies"]) - selected - installed_before}
    if not blocked:
        break
    selected -= blocked
changed = {}
for unit in sorted({row["unit"] for row in entries}):
    path = root / f"crates/ssx3-game-fe/src/{unit}.rs"
    text = path.read_text()
    match = re.search(r"\bpub const TYPED\b[^=]*=\s*&\[", text)
    assert match, path
    opening = match.end() - 1
    end = prune_native.close_delimiter(prune_native.mask_rust(text), opening)
    assert text[end] == ";", (path, text[end:end + 10])
    chosen = [row for row in entries if row["unit"] == unit and row["address"] in selected]
    declaration = "pub const TYPED: &[(u32, GuestFn, &'static str)] = &[\n"
    declaration += "".join(
        f'    (0x{row["address"][:4]}_{row["address"][4:]}, {row["adapter"]}, "{row["name"]}"),\n'
        for row in chosen)
    declaration += "];"
    result = text[:match.start()] + declaration + text[end + 1:]
    if result != text:
        changed[path] = result
manifest = {
    "selected": [by_address[a] | {"qualification": qualified[a]} for a in sorted(selected)],
    "held": [row | {"qualification": qualified.get(row["address"])}
             for row in entries if row["address"] not in selected],
}
if write:
    assert manifest == json.loads((out / "registration-plan.json").read_text()), "plan changed since the dry run"
    for path, text in changed.items():
        path.write_text(text)
    expected = before | {int(a, 16) for a in selected}
    assert prune_native.installed_typed_addresses(root) == expected
    (out / "registration-applied.json").write_text(json.dumps(manifest, indent=2) + "\n")
else:
    (out / "registration-plan.json").write_text(json.dumps(manifest, indent=2) + "\n")
    (out / "registration.patch").write_text("".join("".join(difflib.unified_diff(
        path.read_text().splitlines(keepends=True), text.splitlines(keepends=True),
        fromfile="a/" + str(path.relative_to(root)), tofile="b/" + str(path.relative_to(root))))
        for path, text in changed.items()))
print(f"{cluster}: selected {len(selected)} of {sum(r['status'] == 'candidate' for r in entries)} candidates "
      f"({len(entries)} assigned), held {len(entries) - len(selected)}, MIPS bytes "
      f"{sum(by_address[a]['bytes'] for a in selected) if 'bytes' in next(iter(by_address.values())) else 'n/a'}")
print("By unit:", dict(collections.Counter(by_address[a]["unit"] for a in selected)))
