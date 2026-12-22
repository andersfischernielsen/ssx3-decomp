#!/usr/bin/env python3
"""census.py PREFIX... [--tag TAG] [--top N] [--all]: who touches which guest struct (docs/plans/typed-state.md).

Reads the census of one or more runs (merged per tag) built with `--features census` (`SSX3_CENSUS=PREFIX:FROM:TO`):
PREFIX-access.tsv (entry, 16-byte line, reads, writes) and PREFIX-alloc.tsv (named
allocations). Each accessed line is mapped to the latest named allocation covering it, and
each entry is classified:

  typed    in an installed TYPED table (prune_native.installed_typed_addresses)
  held     a row of docs/porting/*-held.tsv (still register-level, with a recorded blocker)
  root     a register-level port in the `ssx3-game` crate root (crates/ssx3-game/src/*.rs)
  legacy   any other register-level port
  job      no dispatched function on the census stack (native job-level code)

Without --tag: one row per allocation tag (instances summed), the accesses by class and the
number of distinct held and legacy entries; sorted by total accesses. With --tag: that struct's
accessors (entry, class, name, reads, writes) and, per 16-byte offset, the classes touching it.
"""
import argparse
import bisect
import collections
from pathlib import Path
import sys

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / "tools"))
import prune_native  # noqa: E402


def names():
    out = {}
    for line in (ROOT / "generated/ee-symbols.tsv").read_text().splitlines():
        f = line.split("\t")
        if len(f) >= 5:
            out[int(f[1], 16)] = f[4]
    return out


def held():
    out = {}
    for path in sorted((ROOT / "docs/porting").glob("*-held.tsv")):
        for line in path.read_text().splitlines()[1:]:
            f = line.split("\t")
            if f and f[0]:
                out[int(f[0], 16)] = path.name
    return out


def root_ports():
    """Entries of the OVERRIDES tables in the ssx3-game crate root (not src/game/)."""
    out = set()
    for path in sorted((ROOT / "crates/ssx3-game/src").glob("*.rs")):
        text = path.read_text()
        if "OVERRIDES" not in text:
            continue
        try:
            out.update(a for a, *_ in prune_native.table_entries(text, "OVERRIDES"))
        except Exception:
            continue
    return out


def allocations(path):
    rows = []
    for line in Path(path).read_text().splitlines():
        if line.startswith("#") or not line.strip():
            continue
        frame, ptr, size, name = (line.split("\t") + [""])[:4]
        rows.append((int(ptr, 16), int(size, 16), name or "(anonymous)", int(frame)))
    # The latest allocation wins where blocks were freed and reused.
    rows.sort(key=lambda r: r[3])
    spans = {}
    for ptr, size, name, frame in rows:
        for other in [p for p in spans if p < ptr + size and ptr < p + spans[p][0]]:
            del spans[other]
        spans[ptr] = (size, name)
    starts = sorted(spans)
    return starts, spans


def owner(starts, spans, addr):
    i = bisect.bisect_right(starts, addr) - 1
    if i >= 0:
        ptr = starts[i]
        size, name = spans[ptr]
        if addr < ptr + size:
            return name, ptr, addr - ptr
    return None, None, None


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("prefix", nargs="+")
    ap.add_argument("--all", action="store_true", help="every tag, not only the top N")
    ap.add_argument("--tag")
    ap.add_argument("--top", type=int, default=40)
    args = ap.parse_args()
    typed = prune_native.installed_typed_addresses(ROOT)
    holds, syms, root = held(), names(), root_ports()

    def klass(entry):
        if entry == 0:
            return "job"
        if entry in typed:
            return "typed"
        if entry in holds:
            return "held"
        if entry in root:
            return "root"
        return "legacy"

    by_tag = collections.defaultdict(lambda: collections.Counter())
    entries = collections.defaultdict(lambda: collections.defaultdict(lambda: [0, 0]))
    offsets = collections.defaultdict(lambda: collections.defaultdict(set))
    for prefix in args.prefix:
        starts, spans = allocations(f"{prefix}-alloc.tsv")
        for line in Path(f"{prefix}-access.tsv").read_text().splitlines():
            if line.startswith("#"):
                continue
            e, l, r, w = line.split("\t")
            entry, addr, r, w = int(e, 16), int(l, 16), int(r), int(w)
            tag, _, off = owner(starts, spans, addr)
            if tag is None:
                continue
            k = klass(entry)
            by_tag[tag][k] += r + w
            entries[tag][entry][0] += r
            entries[tag][entry][1] += w
            if args.tag == tag:
                offsets[off & ~15][k].add(entry)

    if args.tag:
        rows = sorted(entries[args.tag].items(), key=lambda kv: -sum(kv[1]))
        print(f"# {args.tag}: {len(rows)} entries")
        print("entry\tclass\treads\twrites\tname")
        for entry, (r, w) in rows:
            print(f"{entry:08x}\t{klass(entry)}\t{r}\t{w}\t{syms.get(entry, '')}")
        print("\n# offset\ttyped\theld\troot\tlegacy\tjob")
        for off in sorted(offsets):
            c = offsets[off]
            print(f"+{off:#06x}\t" + "\t".join(str(len(c[k])) for k in ("typed", "held", "root", "legacy", "job")))
        return

    print("tag\ttotal\ttyped%\theld\troot\tlegacy\tjob\theld_n\troot_n\tlegacy_n")
    rows = sorted(by_tag.items(), key=lambda kv: -sum(kv[1].values()))
    for tag, c in rows if args.all else rows[: args.top]:
        total = sum(c.values())
        n = collections.Counter(klass(e) for e in entries[tag])
        print(f"{tag}\t{total}\t{100 * c['typed'] / total:.1f}\t{c['held']}\t{c['root']}\t{c['legacy']}"
              f"\t{c['job']}\t{n['held']}\t{n['root']}\t{n['legacy']}")


if __name__ == "__main__":
    main()
