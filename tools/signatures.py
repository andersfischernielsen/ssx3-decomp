#!/usr/bin/env python3
"""The argument lanes each port declares, for the boundary digests (docs/plans/delete-oracle.md,
stage 4).

    python3 tools/signatures.py [--check]

Reads every `TYPED` table and its register adapters (macro-built ones expanded,
`tools/rust_macros.py`) and writes
`crates/ssx3-game-base/src/difftest/signatures.tsv`: one row per function whose adapter reads
its arguments only through `arg(c, i)`, `arg64(c, i)` and `farg(c, i)` with literal indices, and
whose typed function (one call deep) reads no argument register itself. Columns: start (hex),
the integer lanes a0..a3, t0..t3 (`w`: 32 bits, `d`: 64 bits, `-`: not an argument), the float
lanes f12..f15 (`f` or `-`). A function with no row keeps every lane at full width.

`--check` fails if the file is not what the sources give.
"""
import glob
import re
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from rust_macros import definitions, expand  # noqa: E402

ROOT = Path(__file__).resolve().parent.parent
OUT = ROOT / "crates/ssx3-game-base/src/difftest/signatures.tsv"

TABLE = re.compile(r"pub const TYPED: &\[\(u32, GuestFn, &str\)\] = &\[(.*?)\];", re.S)
ENTRY = re.compile(r'\(\s*(0x[0-9a-fA-F_]+)\s*,\s*([A-Za-z_][\w:]*)\s*,\s*"[^"]*"\s*,?\s*\)', re.S)
LIT = re.compile(r"\b(arg|arg64|farg)\(\s*c\s*,\s*(\d+)\s*\)")
# Any other way of reading an argument register: the lanes are not known.
OTHER = re.compile(
    r"c\.g\[\s*(A[0-3]|T[0-3]|[4-9]|1[01])\s*\]|c\.f\[\s*1[2-9]\s*\]|\b(reg|r32|gpr128)\(\s*c\b"
    r"|\b(arg|arg64|farg)\(\s*c\s*,\s*[^\d\s]"
)
# A write of an argument register (arguments for a register-level callee) reads nothing.
WRITE = re.compile(r"(c\.g\[\s*(A[0-3]|T[0-3]|[4-9]|1[01])\s*\]\[0\]|c\.f\[\s*1[2-9]\s*\])\s*=(?!=)")
FN = re.compile(r"\bfn ([A-Za-z_]\w*)\s*(<[^>]*>)?\s*\(")
CALL_WITH_C = re.compile(r"\b([a-z_]\w*)\s*\(\s*c\s*[,)]")
HELPERS = {"arg", "arg64", "farg", "ret", "set_ret", "set_fret", "set_word", "set_reg", "sx"}


def bodies(src: str):
    """Every `fn name(...) { ... }` of a file: name -> body (the first of a name wins)."""
    out = {}
    for m in FN.finditer(src):
        i = src.find("{", m.end())
        semi = src.find(";", m.end())
        if i < 0 or (0 <= semi < i):
            continue
        depth = 0
        for j in range(i, len(src)):
            ch = src[j]
            if ch == "{":
                depth += 1
            elif ch == "}":
                depth -= 1
                if depth == 0:
                    out.setdefault(m.group(1), src[m.start() : j + 1])
                    break
    return out


def reads(body: str) -> bool:
    """Whether `body` reads an argument register other than through literal `arg` calls."""
    return OTHER.search(WRITE.sub("", body)) is not None


def lanes(adapter: str, index: dict, local: dict):
    """The lanes of one adapter body, or None when they are not known."""
    if reads(adapter):
        return None
    ints, floats = ["-"] * 8, ["-"] * 4
    for kind, n in LIT.findall(adapter):
        n = int(n)
        if kind == "farg":
            if n >= 4:
                return None
            floats[n] = "f"
        else:
            if n >= 8:
                return None
            w = "d" if kind == "arg64" else "w"
            ints[n] = "d" if "d" in (ints[n], w) else w
    # The typed functions it hands `c` to read no argument register of their own.
    for name in set(CALL_WITH_C.findall(adapter)) - HELPERS:
        callee = local.get(name) or index.get(name)
        if callee is None:
            if not name.startswith(("done_", "set_", "ret")):
                return None
        elif reads(callee) or LIT.search(callee):
            return None
    return "".join(ints), "".join(floats)


def crate_macros(files):
    """Every crate's `macro_rules!` items (for calls of a macro defined in another module)."""
    out = {}
    for p in files:
        crate = Path(p).relative_to(ROOT).parts[1]
        out.setdefault(crate, {}).update(definitions(Path(p).read_text())[0])
    return out


def file_bodies(src, macros):
    """`bodies` of a file and of what its macro calls expand to (the file's own items win)."""
    b = bodies(src)
    for k, v in bodies(expand(src, macros)).items():
        b.setdefault(k, v)
    return b


def rows():
    files = sorted(glob.glob(str(ROOT / "crates/*/src/**/*.rs"), recursive=True))
    macros = crate_macros(files)
    per_file = {}
    index = {}
    for p in files:
        b = file_bodies(Path(p).read_text(), macros[Path(p).relative_to(ROOT).parts[1]])
        per_file[p] = b
        for k, v in b.items():
            index.setdefault(k, v)
    out = {}
    for p in files:
        src = Path(p).read_text()
        for t in TABLE.finditer(src):
            for e in ENTRY.finditer(t.group(1)):
                start = int(e.group(1).replace("_", ""), 16)
                adapter = per_file[p].get(e.group(2).split("::")[-1])
                if adapter is None:
                    continue
                got = lanes(adapter, index, per_file[p])
                if got is not None:
                    out[start] = got
    return out


def text(sig: dict) -> str:
    head = (
        "# Argument lanes per port (tools/signatures.py): start, a0..a3 t0..t3 (w 32-bit, d 64-bit),"
        " f12..f15.\n"
    )
    return head + "".join(f"{s:08x}\t{i}\t{f}\n" for s, (i, f) in sorted(sig.items()))


def main():
    new = text(rows())
    if "--check" in sys.argv[1:]:
        if not OUT.exists() or OUT.read_text() != new:
            sys.exit(f"{OUT.relative_to(ROOT)} is out of date: python3 tools/signatures.py")
        return
    OUT.write_text(new)
    print(f"{new.count(chr(10)) - 1} signatures -> {OUT.relative_to(ROOT)}")


if __name__ == "__main__":
    main()
