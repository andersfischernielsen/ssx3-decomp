#!/usr/bin/env python3
"""census.py PREFIX... [--tag TAG] [--top N] [--all]: who touches which guest struct (docs/plans/typed-state.md).

A PREFIX that is a folder (target/gate/census) stands for every run in it: the menu replay, the
events and the scenarios tools/census_runs.sh recorded.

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
With --tag and --lines: per accessor, the 16-byte offsets of the struct it touches (the worklist of
a struct's move); --range LO:HI keeps only offsets in [LO, HI).

With --own: one row per tag counting only its own accessors. An accessor that touches --noise
tags or more (default 25: the allocator, the file reader, RefPack, the UI list helpers, blocks
freed and reused under another owner) is left out. Columns: own accesses, own accessor count,
all accesses, the crates holding the accessors (share of own accesses; `game` is a typed module
still in crates/ssx3-game/src/game) and the top accessors. This is the table of issue #217.
"""
import argparse
import bisect
import collections
from pathlib import Path
import re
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


def typed_crates():
    """Installed TYPED entry -> the crate holding it (mirrors prune_native.installed_typed_addresses)."""
    out = {}
    game = ROOT / "crates/ssx3-game/src/lib.rs"
    text = game.read_text()
    for crate in re.findall(r"\bv\.extend\(ssx3_game_(\w+)::typed\(\)\)", text):
        src = ROOT / "crates" / f"ssx3-game-{crate.replace('_', '-')}" / "src"
        for module in re.findall(r"\b([\w:]+)::TYPED\b", (src / "lib.rs").read_text()):
            path = src / (module.replace("::", "/") + ".rs")
            for address, *_ in prune_native.table_entries(path.read_text(), "TYPED"):
                out[address] = crate
    for module in re.findall(r"\bv\.extend_from_slice\(game::([\w:]+)::TYPED\)", text):
        path = game.parent / "game" / (module.replace("::", "/") + ".rs")
        for address, *_ in prune_native.table_entries(path.read_text(), "TYPED"):
            out[address] = "game"
    return out


def own_report(entries, by_tag, syms, noise):
    """Per tag: accesses and accessors without the ones that touch `noise` tags or more."""
    spread = collections.Counter(e for tag in entries for e in entries[tag])
    common = {e for e, n in spread.items() if n >= noise}
    crate_of = typed_crates()
    rows = []
    for tag, accessors in entries.items():
        own = {e: r + w for e, (r, w) in accessors.items() if e and e not in common}
        if not own:
            continue
        total = sum(own.values())
        crates = collections.Counter()
        for e, n in own.items():
            crates[crate_of.get(e, "?")] += n
        top = sorted(own, key=lambda e: -own[e])[:5]
        rows.append((total, tag, len(own), sum(by_tag[tag].values()),
                     " ".join(f"{k}:{100 * v // total}%" for k, v in crates.most_common(3)),
                     ", ".join(syms.get(e, f"{e:08x}") for e in top)))
    print("tag\town\taccessors\ttotal\tcrates\ttop")
    for total, tag, n, everything, crates, top in sorted(rows, reverse=True):
        print(f"{tag}\t{total}\t{n}\t{everything}\t{crates}\t{top}")


def allocations(path):
    rows = []
    for line in Path(path).read_text().splitlines():
        if line.startswith("#") or not line.strip():
            continue
        frame, ptr, size, name = (line.split("\t") + [""])[:4]
        rows.append((int(ptr, 16), int(size, 16), name or "(anonymous)", int(frame)))
    # The latest allocation wins where blocks were freed and reused. An earlier block keeps the
    # parts of it no later block covers (offsets stay measured from its own start): a long-lived
    # block (the front end's module, say) is not lost because a later block reused one corner.
    rows.sort(key=lambda r: r[3])
    pieces = []  # (start, end, base, name), disjoint
    for ptr, size, name, frame in rows:
        end = ptr + size
        kept = []
        for lo, hi, base, nm in pieces:
            if hi <= ptr or end <= lo:
                kept.append((lo, hi, base, nm))
                continue
            if lo < ptr:
                kept.append((lo, ptr, base, nm))
            if end < hi:
                kept.append((end, hi, base, nm))
        kept.append((ptr, end, ptr, name))
        pieces = kept
    pieces.sort()
    starts = [p[0] for p in pieces]
    return starts, pieces


def owner(starts, spans, addr):
    i = bisect.bisect_right(starts, addr) - 1
    if i >= 0:
        lo, hi, base, name = spans[i]
        if addr < hi:
            return name, base, addr - base
    return None, None, None


def runs(prefix):
    """The run prefixes `prefix` names: itself, or every `*-access.tsv` run in a folder."""
    p = Path(prefix)
    if not p.is_dir():
        return [prefix]
    return sorted(str(f)[: -len("-access.tsv")] for f in p.glob("*-access.tsv"))


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("prefix", nargs="+")
    ap.add_argument("--all", action="store_true", help="every tag, not only the top N")
    ap.add_argument("--tag")
    ap.add_argument("--top", type=int, default=40)
    ap.add_argument("--lines", action="store_true", help="with --tag: per accessor, the offsets it touches")
    ap.add_argument("--range", help="with --lines: LO:HI, only offsets in [LO, HI)")
    ap.add_argument("--own", action="store_true", help="per tag, only its own accessors (#217's table)")
    ap.add_argument("--noise", type=int, default=25, help="with --own: accessors touching this many tags are left out")
    args = ap.parse_args()
    args.prefix = [q for p in args.prefix for q in runs(p)]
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
    lines = collections.defaultdict(collections.Counter)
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
                lines[entry][off & ~15] += r + w

    if args.own:
        own_report(entries, by_tag, syms, args.noise)
        return

    if args.tag and args.lines:
        lo, hi = (int(x, 0) for x in (args.range or "0:0x7fffffff").split(":"))
        print("entry\tclass\taccesses\tname\toffsets")
        rows = []
        for entry, c in lines.items():
            offs = sorted(o for o in c if lo <= o < hi)
            if offs:
                rows.append((sum(c[o] for o in offs), entry, offs))
        for n, entry, offs in sorted(rows, reverse=True):
            print(f"{entry:08x}\t{klass(entry)}\t{n}\t{syms.get(entry, '')}\t"
                  + " ".join(f"{o:#x}" for o in offs))
        return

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
