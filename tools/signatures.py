#!/usr/bin/env python3
"""The argument lanes each port declares, for the boundary digests (docs/plans/delete-oracle.md,
stage 4).

    python3 tools/signatures.py [--check | --why START...]

Reads every `TYPED` table and its register adapters (macro-built ones expanded,
`tools/rust_macros.py`) and writes
`crates/ssx3-game-base/src/difftest/signatures.tsv`: one row per function whose adapter reads
its arguments only through `arg(c, i)`, `arg64(c, i)` and `farg(c, i)` with literal indices, and
whose typed function reads no argument register itself, nor the functions of the same file it
hands `c` on to (a float register read after the same body wrote it is not an argument). Columns: start (hex),
the integer lanes a0..a3, t0..t3 (`w`: 32 bits, `d`: 64 bits, `p`: a0..a3 handed on as it is to
a register-level call, `-`: not an argument), the float lanes f12..f15 (`f` or `-`). A function with no row keeps every lane at full width.

`--check` fails if the file is not what the sources give. `--why START...` writes nothing and
prints, for each start, its lanes or what keeps it from having them.
"""
import glob
import re
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from rust_macros import definitions, expand  # noqa: E402

ROOT = Path(__file__).resolve().parent.parent
OUT = ROOT / "crates/ssx3-game-base/src/difftest/signatures.tsv"

ROW_CONST = re.compile(r"\bconst ([A-Z_][A-Z0-9_]*)\s*:\s*u32\s*=\s*(0x[0-9a-fA-F_]+)\s*;")


def row_start(text, src):
    """A `TYPED` row's address: a hex literal, or a `u32` constant of the same file."""
    if text.startswith("0x"):
        return int(text.replace("_", ""), 16)
    for name, value in ROW_CONST.findall(src):
        if name == text:
            return int(value.replace("_", ""), 16)
    return None

TABLE = re.compile(r"pub const TYPED: &\[\(u32, GuestFn, &str\)\] = &\[(.*?)\];", re.S)
ENTRY = re.compile(r'\(\s*(0x[0-9a-fA-F_]+|[A-Z_][A-Z0-9_]*)\s*,\s*([A-Za-z_][\w:]*)\s*,\s*"[^"]*"\s*,?\s*\)', re.S)
LIT = re.compile(r"\b(arg|arg64|farg)\(\s*c\s*,\s*(\d+)\s*\)")
# Any other way of reading an argument register: the lanes are not known.
OTHER = re.compile(
    r"c\.f\[\s*1[2-9]\s*\]"
    r"|\b(reg|r32|gpr128)\(\s*c\s*,(?!\s*(GP|SP|RA)\b|\s*(st|self)\.)"
    r"|\b(arg|arg64|farg)\(\s*c\s*,\s*[^\d\s]"
)
# A write of an argument register (arguments for a register-level callee) reads nothing.
WRITE = re.compile(r"(c\.g\[[^\[\]]*\](?:\[[01]\])?|c\.f\[\s*1[2-9]\s*\])\s*=(?!=)")
# `c.g[INDEX]`: an argument register unless INDEX is plainly another one.
GREG = re.compile(r"c\.g\[([^\[\]]*)\]")
NOT_ARG = re.compile(
    r"^\s*(?:[\w:]*::)?(ZERO|AT|V0|V1|T[4-9]|S[0-8]|K[01]|GP|SP|FP|RA|0|[1-3]|1[2-9]|2\d|3[01])\s*$"
    r"|^\s*(?:[\w:]*::)?S[0-7]\s*\+"
)
# A file's own register accessors: their callers are checked by name (`OTHER`).
ACCESSOR = re.compile(r"^\s*(?:pub(?:\([^)]*\))?\s+)?fn (reg|r32|gpr128|set_gpr128|set_reg|set_word)\b")
FN = re.compile(r"\bfn ([A-Za-z_]\w*)\s*(<[^>]*>)?\s*\(")
CALL_WITH_C = re.compile(r"\b([a-z_]\w*)\s*\(\s*c\s*[,)]")
CLOSURE = re.compile(r"\blet\s+(?:mut\s+)?([a-z_]\w*)\s*=\s*(?:move\s*)?\|")
HELPERS = {"arg", "arg64", "farg", "ret", "set_ret", "set_fret", "set_word", "set_reg", "sx"}


def bodies(src: str):
    """Every `fn name(...) { ... }` of a file: name -> body (the first of a name wins)."""
    out = {}
    for m in FN.finditer(src):
        # The body's `{`, or a `;` ending a declaration: outside the parameters' brackets (a
        # `[u32; 4]` parameter has a `;` of its own).
        i, depth = -1, 1
        for j in range(m.end(), len(src)):
            ch = src[j]
            if ch in "([":
                depth += 1
            elif ch in ")]":
                depth -= 1
            elif depth == 0 and ch in "{;":
                i = j if ch == "{" else -1
                break
        if i < 0:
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


FREAD = re.compile(r"c\.f\[\s*(1[2-9])\s*\]")
DIRECT = re.compile(r"\bcall_\w+\(\s*c\s*,")
PASS_F = re.compile(r"(?<=[(,])\s*c\.f\[\s*1[2-5]\s*\]\s*(?=[,)])")


def passed_floats(body: str) -> str:
    """`body` without the float registers handed whole to a direct call (`call_x(c, .., c.f[12])`,
    what `direct_calls.py` writes for a lane the site does not set): the register goes on as it
    is, as it does through `gcall`, which counts as no read."""
    out, last = [], 0
    for m in DIRECT.finditer(body):
        if m.start() < last:
            continue
        depth, k = 0, body.index("(", m.start())
        while k < len(body):
            depth += {"(": 1, ")": -1}.get(body[k], 0)
            if depth == 0:
                break
            k += 1
        out.append(body[last : m.start()])
        out.append(PASS_F.sub(" 0", body[m.start() : k + 1]))
        last = k + 1
    out.append(body[last:])
    return "".join(out)
# A register-level call (`call_ptr`) hands the callee every argument register as it is: a0..a3
# that the body did not write before it are read. (Undeclared t and float lanes keep their value
# on every call path, so only a0..a3 can be lost.)
CALL_PTR = re.compile(r"\b(?:call_ptr|call_indirect|call_function)\s*\(")
A_WRITE = re.compile(
    r"c\.g\[\s*(?:[\w:]*::)?(A[0-3])\s*\](?:\[0\])?\s*=(?!=)"
    r"|\bset_(?:reg|word|gpr128)\(\s*c\s*,\s*(?:[\w:]*::)?(A[0-3])\b"
)
# A register list a loop writes (`for r in [A1, A2, A3] { c.g[r][0] = .. }`), or `ARG_REGS`.
# An indexed write in a loop (`c.g[A0 + i]`, `set_reg(c, A0 + i, ..)`) counts as all four.
A_LIST = re.compile(
    r"\[\s*((?:(?:[\w:]*::)?[AT][0-3]\s*,\s*)+(?:[\w:]*::)?[AT][0-3])\s*,?\s*\]|\bARG_REGS\b"
    r"|(?:c\.g\[|\bset_reg\(\s*c\s*,)\s*(?:[\w:]*::)?A0\s*\+"
)
A_ALL = {"A0", "A1", "A2", "A3"}


def forwards(body: str) -> set:
    """The argument registers a0..a3 (as lane numbers) a register-level call in `body` hands on
    without the body writing them first (undeclared t and float lanes keep their value on every
    call path, so only these differ between a call through `gcall` and a direct one)."""
    out = set()
    for m in CALL_PTR.finditer(body):
        written = set()
        for w in A_WRITE.finditer(body, 0, m.start()):
            written.add(w.group(1) or w.group(2))
        for w in A_LIST.finditer(body, 0, m.start()):
            if w.group(1) is None:
                written |= A_ALL
            else:
                written |= {r.split("::")[-1].strip() for r in w.group(1).split(",")} & A_ALL
        out |= {int(r[1]) for r in A_ALL - written}
    for m in ICALL.finditer(body):
        written = set()
        for w in A_WRITE.finditer(body, 0, m.start()):
            written.add(w.group(1) or w.group(2))
        for w in A_LIST.finditer(body, 0, m.start()):
            if w.group(1) is None:
                written |= A_ALL
            else:
                written |= {r.split("::")[-1].strip() for r in w.group(1).split(",")} & A_ALL
        sets = args_lanes(body, m)
        out |= {int(r[1]) for r in A_ALL - written if int(r[1]) not in sets}
    return out


# A call through the erased ABI (`ssx3_game_base::icall`): it writes only the lanes its `Args`
# set, and hands the other argument registers on as they are, as `call_ptr` does.
ICALL = re.compile(r"(?<!fn )(?<![\w.])(icall|ivcall|icall::method)\s*\(\s*c\s*,")


def top_level(text: str) -> list:
    """`text` split at its top-level commas."""
    out, depth, cur = [], 0, ""
    for ch in text:
        depth += ch in "([{"
        depth -= ch in ")]}"
        if ch == "," and depth == 0:
            out.append(cur)
            cur = ""
        else:
            cur += ch
    return out + [cur]


def balanced(text: str, open_at: int) -> str:
    """The text inside the parentheses that open at `open_at`."""
    depth = 0
    for i in range(open_at, len(text)):
        if text[i] in "([{":
            depth += 1
        elif text[i] in ")]}":
            depth -= 1
            if depth == 0:
                return text[open_at + 1 : i]
    return text[open_at + 1 :]


def args_lanes(body: str, m) -> set:
    """The a0..a3 lanes (0..3) the call at `m` sets: from its `Args` expression (`words` sets all
    four; `whole(&[..])` and `whole_zeroed` as many as they name; `.int(k, ..)` lane k; `Args` in a
    variable, from its `let`). A method call (`ivcall`, `method`) sets a0 (`this`) and shifts the
    rest up a lane. A length the expression does not show counts as all four set."""
    inner = balanced(body, body.index("(", m.start()))
    parts = top_level(inner)
    expr = ",".join(parts[2 if m.group(1) == "icall" else 4 :]).strip().lstrip("&")
    if re.fullmatch(r"\w+", expr):
        let = re.search(r"\blet (?:mut )?%s\s*=(.*?);" % expr, body[: m.start()], re.S)
        if not let:
            return {0, 1, 2, 3}
        expr = let.group(1)
    lanes = set()
    if "Args::words(" in expr:
        lanes |= {0, 1, 2, 3}
    for w in re.finditer(r"Args::whole(_zeroed)?\(", expr):
        arg = balanced(expr, w.end() - 1)
        lit = re.match(r"\s*&?\[(.*)\]\s*(,\s*(\d+))?\s*$", arg, re.S)
        if lit:
            n = len([x for x in top_level(lit.group(1)) if x.strip()])
            lanes |= set(range(min(n, 4)))
            if lit.group(3):
                lanes |= set(range(min(int(lit.group(3)), 4)))
        else:
            lanes |= {0, 1, 2, 3}
    for k in re.finditer(r"\.int\(\s*(\d+)\s*,", expr):
        lanes.add(int(k.group(1)))
    if re.search(r"\.int\(\s*[^\d\s]", expr) or "fold(" in expr:
        lanes |= {0, 1, 2, 3}
    if m.group(1) != "icall":
        lanes = {0} | {k + 1 for k in lanes}
        if "Args::words(" in expr:
            lanes |= {0, 1, 2, 3}
    return {k for k in lanes if k < 4}


def reads(body: str) -> bool:
    """Whether `body` reads an argument register other than through literal `arg` calls. A float
    register read after the body wrote it is its own value (no call path writes undeclared float
    lanes, so a miss here changes no behaviour, only what a digest covers)."""
    body = passed_floats(body)
    written, kept, last = set(), [], 0
    for m in re.finditer(
        r"c\.f\[\s*(1[2-9])\s*\]\s*=(?!=)|\bset_f(1[2-9])\(\s*c\s*,|" + FREAD.pattern, body
    ):
        if m.group(2):
            written.add(m.group(2))
        elif m.group(0).rstrip().endswith("=") and not m.group(0).endswith("=="):
            written.add(m.group(1))
        elif m.group(3) in written:
            kept.append(body[last : m.start()])
            last = m.end()
    body = WRITE.sub("", "".join(kept) + body[last:])
    if not ACCESSOR.match(body) and any(not NOT_ARG.match(m.group(1)) for m in GREG.finditer(body)):
        return True
    return OTHER.search(body) is not None


def lanes(adapter: str, index: dict, local: dict, why=None):
    """The lanes of one adapter body, or None when they are not known (the reason appended to
    `why`, when given)."""
    def no(reason):
        if why is not None:
            why.append(reason)
        return None

    if reads(adapter):
        return no("the adapter reads a register other than through arg/arg64/farg(c, LITERAL)")
    ints, floats = ["-"] * 8, ["-"] * 4
    for kind, n in LIT.findall(adapter):
        n = int(n)
        if kind == "farg":
            if n >= 4:
                return no(f"farg(c, {n}): only f12..f15 are lanes")
            floats[n] = "f"
        else:
            if n >= 8:
                return no(f"arg(c, {n}): only a0..t3 are lanes")
            w = "d" if kind == "arg64" else "w"
            ints[n] = "d" if "d" in (ints[n], w) else w
    # The typed functions it hands `c` to read no argument register of their own, nor what they
    # hand `c` on to in the same file.
    passed = forwards(adapter)
    seen = set()
    todo = [(name, 1) for name in set(CALL_WITH_C.findall(adapter)) - HELPERS]
    while todo:
        name, depth = todo.pop()
        if name in seen:
            continue
        seen.add(name)
        # Below the first level only the file's own functions: names repeat across crates.
        callee = local.get(name) or (index.get(name) if depth == 1 else None)
        if callee is None:
            if depth == 1 and not name.startswith(("done_", "set_", "ret")):
                return no(f"`{name}` (given `c`) has no body found by name")
            continue
        if reads(callee) or LIT.search(callee):
            return no(f"`{name}` (given `c`, depth {depth}) reads an argument register")
        passed |= forwards(callee)
        closures = set(CLOSURE.findall(callee))
        todo.extend((n, depth + 1) for n in set(CALL_WITH_C.findall(callee)) - HELPERS - closures)
    # An argument register handed on as it is to a register-level callee: `p` (its digest lane
    # is the whole register; a direct call puts 0 there, as `gcall` does).
    for i in passed:
        if ints[i] == "-":
            ints[i] = "p"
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


def rows(why=None):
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
                start = row_start(e.group(1), src)
                if start is None:
                    continue
                adapter = per_file[p].get(e.group(2).split("::")[-1])
                if adapter is None:
                    continue
                adapter = through_entry(adapter, per_file[p])
                reasons = [] if why is not None else None
                got = lanes(adapter, index, per_file[p], reasons)
                if got is not None:
                    out[start] = got
                elif why is not None:
                    why[start] = f"{Path(p).relative_to(ROOT)} {e.group(2)}: {reasons[0]}"
    return out


ADAPT = re.compile(r"\{\s*(?:[\w:]*::)?adapt\(\s*c\s*,\s*(\w+)\s*,?\s*\)\s*\}\s*$")
LANE = re.compile(r"\b(?:a|args)\.([wdf])\((\d+)\)")


def through_entry(adapter: str, local: dict) -> str:
    """An adapter that only runs a typed entry (`adapt(c, entry)`): the entry's body, its lane
    reads (`a.w(i)`, `a.d(i)`, `a.f(i)`; `args.` where a local is named `a`) as the `arg`, `arg64` and `farg` reads they stand for."""
    m = ADAPT.search(adapter)
    entry = m and local.get(m.group(1))
    if not entry:
        return adapter
    kind = {"w": "arg", "d": "arg64", "f": "farg"}
    return LANE.sub(lambda l: f"{kind[l.group(1)]}(c, {l.group(2)})", entry)


def text(sig: dict) -> str:
    head = (
        "# Argument lanes per port (tools/signatures.py): start, a0..a3 t0..t3 (w 32-bit, d 64-bit),"
        " f12..f15.\n"
    )
    return head + "".join(f"{s:08x}\t{i}\t{f}\n" for s, (i, f) in sorted(sig.items()))


def main():
    if "--why" in sys.argv[1:]:
        why = {}
        got = rows(why)
        for a in sys.argv[sys.argv.index("--why") + 1 :]:
            start = int(a.replace("_", ""), 16)
            if start in got:
                print(f"{start:#010x}\t{got[start][0]}\t{got[start][1]}")
            else:
                print(f"{start:#010x}\t{why.get(start, 'no TYPED row found for it')}")
        return
    new = text(rows())
    if "--check" in sys.argv[1:]:
        if not OUT.exists() or OUT.read_text() != new:
            sys.exit(f"{OUT.relative_to(ROOT)} is out of date: python3 tools/signatures.py")
        return
    OUT.write_text(new)
    print(f"{new.count(chr(10)) - 1} signatures -> {OUT.relative_to(ROOT)}")


if __name__ == "__main__":
    main()
