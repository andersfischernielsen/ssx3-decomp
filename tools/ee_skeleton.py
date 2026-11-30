#!/usr/bin/env python3
"""The EE code's symbols without its code, so CI can build the hand-written crates.

    python3 tools/ee_skeleton.py dump    # generated/ee -> generated/ee-symbols.tsv

`generated/ee` is the game's code translated, so it is never committed. The
hand-written crates (`ssx3-game`, `ssx3-engine`, the bins) name its functions,
override slots and generated bodies. `dump` records only those names (shard,
address range, slot, resume entries, aliases: no code, no data) in
`generated/ee-symbols.tsv`. The committed crate `crates/ssx3-ee` turns them into
a skeleton at build time (`build.rs`): the same API, bodies that panic, installed
overrides still running through their slots. Its `ee-reference` feature builds
the real `generated/ee` instead.

`integrate_wave.py regen` runs `dump`, so the list follows `overrides.txt`.
"""
import os
import re
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
EE = os.path.join(ROOT, "generated", "ee")
TSV = os.path.join(ROOT, "generated", "ee-symbols.tsv")

ROW = re.compile(r"\s+FnEntry \{ start: 0x([0-9a-f]{8}), end: 0x([0-9a-f]{8}), f: ssx3_ee_(s\d\d)::f_\1 \},")


def dump():
    game = open(os.path.join(EE, "game", "src", "lib.rs")).read()
    if "FnEntry; 0]" in game:
        sys.exit("error: generated/ee is a stub; dump needs the real generated code")
    rows = [m.groups() for m in map(ROW.match, game.splitlines()) if m]
    shards = sorted({s for _, _, s in rows})
    slot, entries, aliases = set(), set(), {}
    for s in shards:
        for line in open(os.path.join(EE, s, "src", "lib.rs")):
            if line.startswith("pub static mut OVERRIDE_"):
                slot.add(line[24:32].lower())
            elif line.startswith("pub fn f_") and line[17:26] == "__entries":
                entries.add(line[9:17])
            elif line.startswith("pub use self::f_"):
                m = re.match(r"pub use self::f_([0-9a-f]{8}) as (\w+);", line)
                aliases.setdefault(m[1], []).append(m[2])
    with open(TSV, "w") as f:
        f.write("# Symbols of generated/ee (tools/ee_skeleton.py dump): shard, start, end,\n"
                "# flags (o: override slot, e: resume entries), aliases. Names only, no code.\n")
        for start, end, s in rows:
            flags = ("o" if start in slot else "") + ("e" if start in entries else "")
            f.write(f"{s}\t{start}\t{end}\t{flags or '-'}\t{','.join(aliases.get(start, [])) or '-'}\n")
    print(f"{TSV}: {len(rows)} functions, {len(slot)} slots, {len(shards)} shards")


if __name__ == "__main__":
    {"dump": dump}.get(sys.argv[1] if len(sys.argv) > 1 else "", lambda: sys.exit(__doc__))()
