#!/usr/bin/env python3
"""Recorded outcomes of the differential tests (docs/porting/oracle-vectors.md).

  vectors.py pack [CRATE...] [--fresh]
      Merge what a record run wrote (target/vectors/<crate>/*.bin, one file per test)
      into crates/<crate>/vectors.bin; the recorded tests replace their entries, the
      others are kept. --fresh drops every entry first (after recording a whole crate).
      Without CRATE: every crate with a record directory. The record files are removed.
  vectors.py stats [CRATE...]
      Tests and outcomes per crate.

The format (crates/ssx3-game-base/src/difftest/vectors.rs, `load`): the magic
SSX3VEC1, then per test, sorted by name, a u16 name length, the name, a u32 count and
that many u32 digests, little-endian.
"""

import struct
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
MAGIC = b"SSX3VEC1"


def entries(b: bytes, p: int = 0):
    while p < len(b):
        (n,) = struct.unpack_from("<H", b, p)
        p += 2
        name = b[p : p + n].decode()
        p += n
        (count,) = struct.unpack_from("<I", b, p)
        p += 4
        digests = b[p : p + 4 * count]
        p += 4 * count
        yield name, digests


def read_pack(path: Path) -> dict:
    if not path.exists():
        return {}
    b = path.read_bytes()
    if b[:8] != MAGIC:
        sys.exit(f"{path}: not a vectors file")
    return dict(entries(b, 8))


def write_pack(path: Path, tests: dict) -> None:
    out = bytearray(MAGIC)
    for name in sorted(tests):
        raw = name.encode()
        d = tests[name]
        out += struct.pack("<H", len(raw)) + raw + struct.pack("<I", len(d) // 4) + d
    path.write_bytes(bytes(out))


def pack(crates: list, fresh: bool) -> None:
    rec = ROOT / "target" / "vectors"
    if not crates:
        crates = sorted(p.name for p in rec.iterdir()) if rec.exists() else []
    for krate in crates:
        src = rec / krate
        files = sorted(src.glob("*.bin")) if src.exists() else []
        if not files:
            print(f"{krate}: nothing recorded")
            continue
        dest = ROOT / "crates" / krate / "vectors.bin"
        tests = {} if fresh else read_pack(dest)
        new = 0
        for f in files:
            for name, digests in entries(f.read_bytes()):
                new += name not in tests or tests[name] != digests
                tests[name] = digests
        write_pack(dest, tests)
        for f in files:
            f.unlink()
        print(f"{krate}: {len(files)} tests recorded, {new} changed or new, {len(tests)} in {dest.relative_to(ROOT)}")


def stats(crates: list) -> None:
    paths = [ROOT / "crates" / c / "vectors.bin" for c in crates] or sorted(
        (ROOT / "crates").glob("*/vectors.bin")
    )
    total = 0
    for p in paths:
        t = read_pack(p)
        n = sum(len(d) // 4 for d in t.values())
        total += p.stat().st_size if p.exists() else 0
        print(f"{p.parent.name:28} {len(t):6} tests {n:9} outcomes {p.stat().st_size if p.exists() else 0:10} bytes")
    print(f"total {total} bytes")


def main() -> None:
    args = sys.argv[1:]
    if not args or args[0] not in ("pack", "stats"):
        sys.exit(__doc__)
    rest = [a for a in args[1:] if not a.startswith("--")]
    if args[0] == "pack":
        pack(rest, "--fresh" in args)
    else:
        stats(rest)


if __name__ == "__main__":
    main()
