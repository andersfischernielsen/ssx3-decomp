#!/usr/bin/env python3
"""FE batch preparation: eight writer lists balanced by class family from the given old FE units."""
import collections
import hashlib
import json
from pathlib import Path
import re
import subprocess
import sys

# usage: prepare_fe.py CLUSTER PREFIX DATA_BASE MAGIC_BASE OLD_UNIT [OLD_UNIT ...]
CLUSTER = sys.argv[1]
PREFIX = sys.argv[2]
DATA_BASE = int(sys.argv[3], 0)
MAGIC_BASE = int(sys.argv[4], 0)
OLD_UNITS = sys.argv[5:]
assert OLD_UNITS, "no old units given"

root = Path.cwd()
sys.path.insert(0, str(root / "tools"))
import prune_native


def installed_addresses():
    """installed_typed_addresses, skipping modules a pending batch has not written yet."""
    game = root / "crates/ssx3-game/src/lib.rs"
    text = game.read_text()
    sources = set()
    for crate in re.findall(r"\bv\.extend\(ssx3_game_(\w+)::typed\(\)\)", text):
        src = root / "crates" / f"ssx3-game-{crate.replace('_', '-')}" / "src"
        for module in re.findall(r"\b([\w:]+)::TYPED\b", (src / "lib.rs").read_text()):
            sources.add(src / (module.replace("::", "/") + ".rs"))
    for module in re.findall(r"\bv\.extend_from_slice\(game::([\w:]+)::TYPED\)", text):
        sources.add(game.parent / "game" / (module.replace("::", "/") + ".rs"))
    return {
        address
        for path in sources if path.exists()
        for address, *_ in prune_native.table_entries(path.read_text(), "TYPED")
    }


out = root / "target/gate/native" / CLUSTER
assert not (out / "assignments.json").exists()
installed = installed_addresses()

sizes = {}
for line in (root / "generated/ee-symbols.tsv").read_text().splitlines():
    if not line.startswith("#"):
        parts = line.split("\t")
        sizes[int(parts[1], 16)] = int(parts[2], 16) - int(parts[1], 16)

rows = []  # (address, symbol, name, old_path, line)
legacy_hashes = {}
for unit in OLD_UNITS:
    old_path = Path(f"crates/ssx3-game/src/game/fe/{unit}.rs")
    old_text = (root / old_path).read_text()
    legacy_hashes[str(old_path)] = hashlib.sha256(old_text.encode()).hexdigest()
    locations = {
        function.name: old_text.count("\n", 0, function.start) + 1
        for function in prune_native.functions(old_text)
    }
    for match in re.finditer(r"\b\w+!\s*[\({]\s*(\w+)\b", old_text):
        locations.setdefault(match.group(1), old_text.count("\n", 0, match.start()) + 1)
    for address, symbol, name, *_ in prune_native.table_entries(old_text, "OVERRIDES"):
        if address in installed:
            continue
        rows.append((address, symbol, name, old_path, locations[symbol]))
assert len({row[0] for row in rows}) == len(rows), "duplicate address across old units"

families = collections.defaultdict(list)
for row in rows:
    families[row[2].split("_")[0]].append(row)
bins = [[] for _ in range(8)]
weights = [0] * 8
for family, members in sorted(
    families.items(), key=lambda pair: (-sum(sizes[r[0]] for r in pair[1]), pair[0])
):
    index = min(range(8), key=lambda i: (weights[i], i))
    bins[index].extend(members)
    weights[index] += sum(sizes[r[0]] for r in members)

(out / "ref").mkdir(parents=True, exist_ok=True)
assignments, all_rows = [], []
for index, members in enumerate(bins, 1):
    unit = PREFIX + (f"_{index}" if index > 1 else "")
    path = Path(f"crates/ssx3-game-fe/src/{unit}.rs")
    assert not (root / path).exists(), path
    (out / unit).mkdir(exist_ok=True)
    members.sort(key=lambda row: row[0])
    lines = [
        f"0x{address:08x}\t{name}\t{symbol}\t{old_path}\t{sizes[address]}\t{line}"
        f"\ttarget/gate/native/{CLUSTER}/ref/0x{address:08x}.md"
        for address, symbol, name, old_path, line in members
    ]
    listing = f"target/gate/native/{CLUSTER}/list-{CLUSTER}-{index}.txt"
    (root / listing).write_text("\n".join(lines) + "\n")
    all_rows.extend(lines)
    assignments.append({
        "writer": index, "unit": unit, "file": str(path), "list": listing,
        "count": len(members), "bytes": weights[index - 1],
        "families": sorted({row[2].split("_")[0] for row in members}),
        "data": f"0x{DATA_BASE + (index - 1) * 0x40000:08x}",
        "gate": f"0x{DATA_BASE + 0xF000 + (index - 1) * 0x40000:08x}",
        "magic": f"0x{MAGIC_BASE + index:08x}",
    })
(out / "assignments.json").write_text(json.dumps(assignments, indent=2) + "\n")
(out / f"{CLUSTER}-all.txt").write_text("\n".join(sorted(all_rows)) + "\n")
(out / "installed-before.json").write_text(json.dumps(sorted(installed)) + "\n")
(out / "provenance-before.json").write_text(json.dumps({
    "parent": subprocess.check_output(["git", "rev-parse", "HEAD"], text=True).strip(),
    "baseline_sha256": hashlib.sha256(
        (root / "target/gate/base/ds1.bin").read_bytes()
    ).hexdigest(),
    "card_sha256": hashlib.sha256((root / "saves/ssx3-mc0.ps2").read_bytes()).hexdigest(),
    "legacy_source_sha256": legacy_hashes,
}, indent=2) + "\n")
print("total", len(rows), "bytes", sum(weights))
for row in assignments:
    print(row["writer"], row["unit"], row["count"], row["bytes"], row["families"])
