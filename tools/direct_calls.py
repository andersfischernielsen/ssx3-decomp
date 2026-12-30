#!/usr/bin/env python3
"""Constant-target guest calls between ports become direct calls (docs/plans/delete-oracle.md,
stage 4).

    python3 tools/direct_calls.py [--write] [--pairs FILE] [CRATE...]
    python3 tools/direct_calls.py --check

For a callee whose signature is known (`signatures.tsv`, `tools/signatures.py`: its adapter
reads its arguments through `arg`/`arg64` alone), it writes `call_<name>(c, lanes...) ->
Result<u32, Unwound>` beside the adapter: the adapter's body with each argument read replaced by
its parameter, run as `gcall` runs it (`ra` = `JOB_RA`, `pc` = the callee, `v0` the result),
without the function table, and recorded with the declared lanes. A slot re-hooked after the
ports were installed (a test fake, a plugin) is still called through the slot.

Each `gcall(c, CONST, [args])` of production code whose callee has such a function in the same
crate or in a dependency becomes `call_<name>(c, args...)`: the arguments the callee does not
declare are dropped when they are 0 or an expression with no effect (no `?`, macro or `&mut`,
and the machine only read; in a lane the callee hands on to register-level code, `p`, only a 0),
a missing a0..a3 is 0, a missing t0..t3 keeps the site as it is. Float
lanes come from the `c.f[12..15] = value;` lines right above the call (`--fold-only`: only such
sites), or else the register as it is. `--hold FILE` leaves the callees listed in FILE (hex
addresses) on `gcall`; so does a site under a `// Stays on `gcall`: reason` line. Without
`--write` it only counts. `--pairs FILE` writes the calls skipped because the callee's crate is not a dependency: caller crate, callee crate, calls.
Adapters built by macros are read through `tools/rust_macros.py`; call sites inside
`#[cfg(test)] mod` items are left alone. `--check` fails when a wrapper's parameters are not its
callee's lanes (a direct call would record other lanes than the slot's entry).
"""
import glob
import re
import sys
from collections import Counter, defaultdict
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from rust_macros import definitions, expand, in_spans, test_spans  # noqa: E402

ROOT = Path(__file__).resolve().parent.parent
SIG = ROOT / "crates/ssx3-game-base/src/difftest/signatures.tsv"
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
ENTRY = re.compile(r'\(\s*(0x[0-9a-fA-F_]+|[A-Z_][A-Z0-9_]*)\s*,\s*([A-Za-z_][\w:]*)\s*,\s*"([^"]*)"\s*,?\s*\)', re.S)
CONST = re.compile(r"\bconst ([A-Z_][A-Z0-9_]*)\s*:\s*u32\s*=\s*(0x[0-9a-fA-F_]+)\s*;")
ARG = re.compile(r"(?:[\w:]*::)?\b(arg|arg64)\(\s*c\s*,\s*(\d)\s*\)")
FARG = re.compile(r"(?:[\w:]*::)?\bfarg\(\s*c\s*,\s*(\d)\s*\)")
# A float argument set on the line before the call: `c.f[12] = bits;`.
FSET = re.compile(r"^\s*c\.f\[(1[2-5])\]\s*=\s*(.+?);\s*$")
# What may stand before the call on its own line for the lines above to be folded into it.
LEAD = re.compile(r"^\s*(let\s+[^=]+=\s*|return\s+|[\w.]+\s*=\s*)?(?:[\w:]*::)?$")
# Reads of the machine an argument left out may make: they have no effect.
READ = re.compile(r"\b(?:rd(?:8|16|32|64)?|read_\w+|lw|lh|lb|lwu|lhu|lbu)\(\s*c\s*,|\bc\.(?:g|f)\[")


def pure(x):
    """Whether the argument `x` can be left out: no `?`, macro or `&mut`, and `c` only read."""
    if re.search(r"[?!]|&mut\b", x):
        return False
    return re.search(r"\bc\b", READ.sub("", x)) is None
GCALL = re.compile(r"(?:[\w:]*::)?\bgcall\(\s*c\s*,\s*([A-Za-z_][\w:]*|0x[0-9a-fA-F_]+)\s*,\s*(&?)\[")
LANES = ["a0", "a1", "a2", "a3", "t0", "t1", "t2", "t3"]
# Callees kept on `gcall`: direct calls into them change an outcome for a reason not found yet
# (#412). `cLunoTable` ctor, dtor, Alloc and Assign: `lunovm::tests::vm_execute_boundary`
# leaves the refcount word of a typed `LunoTable` view different (seed 13).
DENY = {0x0022_4DA0, 0x0022_4DF0, 0x0022_4E50, 0x0022_5068}
# `--fold-only`: a float lane must come from the lines right above the call (passing the register
# as it is would read it in the caller).
FOLD_ONLY = False
# A site whose line above starts with this comment stays on `gcall` (a test's fake or stand-in
# target records an argument a direct call would drop: its recorded outcome would change).
HELD = "// Stays on `gcall`"
# Callees left on `gcall` for this run (`--hold FILE`: one hex start per line).
HOLD = set()
ZERO = re.compile(r"^(0x0+|0)(u32)?$")


# The a0..a3 lanes each callee hands on as they are to a register-level call (`p` in the table):
# no parameter of its wrapper, which puts 0 there as `gcall` does, so a site may drop only a 0.
PASSED = {}


def signatures():
    out = {}
    for line in SIG.read_text().splitlines():
        if line.startswith("#") or not line:
            continue
        start, ints, floats = line.split("\t")
        PASSED[int(start, 16)] = {i for i, k in enumerate(ints) if k == "p"}
        out[int(start, 16)] = (ints.replace("p", "-"), floats)
    return out


WRAPPER = re.compile(r"\bpub fn call_\w+\(\s*c: &mut Cpu\b")


def wrapper_spans(src):
    """The spans of the `call_*` wrappers already in `src`."""
    out = []
    for m in WRAPPER.finditer(src):
        i = src.find("{", src.find("->", m.end()))
        depth = 0
        for j in range(i, len(src)):
            if src[j] == "{":
                depth += 1
            elif src[j] == "}":
                depth -= 1
                if depth == 0:
                    out.append((m.start(), j + 1))
                    break
    return out


def adapter_body(src, name, macros):
    """`fn_body` of an adapter, written out or built by a macro call (`tools/rust_macros.py`)."""
    return fn_body(src, name) or fn_body(expand(src, macros), name)


def fn_body(src, name):
    m = re.search(r"\bfn " + re.escape(name) + r"\s*\(\s*c\s*:\s*&mut\s+Cpu\s*\)\s*\{", src)
    if not m:
        return None
    i = m.end() - 1
    depth = 0
    for j in range(i, len(src)):
        if src[j] == "{":
            depth += 1
        elif src[j] == "}":
            depth -= 1
            if depth == 0:
                return m.start(), src[i + 1 : j], j + 1
    return None


def module_path(path):
    rel = Path(path).relative_to(ROOT).parts  # crates/<crate>/src/...
    parts = list(rel[3:])
    parts[-1] = parts[-1][:-3]
    if parts[-1] in ("lib", "mod"):
        parts.pop()
    return parts


def visible(crate_dir, parts, cross):
    """Every module of `parts` is declared `pub` (for another crate) or at all (in-crate,
    a private module below the root only from inside its parent: not checked here, so only
    root-level modules count for in-crate paths)."""
    parent = ROOT / "crates" / crate_dir / "src" / "lib.rs"
    for k, name in enumerate(parts):
        if not parent.exists():
            return False
        src = parent.read_text()
        decl = re.search(r"^\s*(pub(?:\([^)]*\))?\s+)?mod\s+" + name + r"\s*;", src, re.M)
        if not decl:
            return False
        is_pub = (decl.group(1) or "").strip()
        if cross and is_pub != "pub":
            return False
        if not cross and k > 0 and not is_pub:
            return False
        d = parent.parent if parent.name in ("lib.rs", "mod.rs") else parent.with_suffix("")
        parent = d / f"{name}.rs" if (d / f"{name}.rs").exists() else d / name / "mod.rs"
    return True


def deps(crate_dir):
    toml = (ROOT / "crates" / crate_dir / "Cargo.toml").read_text()
    sect = re.search(r"^\[dependencies\](.*?)(^\[|\Z)", toml, re.S | re.M)
    return set(re.findall(r"^([\w-]+)\s*=", sect.group(1), re.M)) if sect else set()


def split_args(text, i):
    """The comma-separated items of the bracket list opening at text[i - 1] and the index after
    its closing bracket."""
    depth, start, items = 0, i, []
    for j in range(i, len(text)):
        ch = text[j]
        if ch in "([{":
            depth += 1
        elif ch in ")]}":
            if depth == 0:
                last = text[start:j].strip()
                if last:
                    items.append(last)
                return items, j + 1
            depth -= 1
        elif ch == "," and depth == 0:
            items.append(text[start:j].strip())
            start = j + 1
    return None, None


def wrapper(name, title, at, ints, floats, body, base, adapter):
    pre = "crate" if base else "ssx3_game_base"
    params = "".join(f", x{i}: u32" for i, k in enumerate(ints) if k != "-")
    params += "".join(f", f{i}: u32" for i, k in enumerate(floats) if k != "-")
    fregs = "".join(f"    c.f[{12 + i}] = f{i};\n" for i, k in enumerate(floats) if k != "-")
    flanes = ", ".join("0" if k == "-" else f"f{i}" for i, k in enumerate(floats))
    enter = (
        f"{pre}::ports::Direct::enter({{k}}, [{{lanes}}])"
        if fregs == ""
        else f"{pre}::ports::Direct::enter_f({{k}}, [{{lanes}}], [{flanes}])"
    )
    lanes = ", ".join(
        "0" if k == "-" else (f"x{i} as u64" if k == "w" else f"ssx3_ee_rt::cpu::sx(x{i})")
        for i, k in enumerate(ints)
    )
    top = max(i for i, k in enumerate(list(ints) + ["w"]) if k != "-" or i == 8)
    n = max([i + 1 for i, k in enumerate(ints) if k != "-"] + [0])
    fallback = ", ".join(f"x{i}" if ints[i] != "-" else "0" for i in range(n))
    del top

    def sub(m):
        i = int(m.group(2))
        return f"x{i}" if m.group(1) == "arg" else f"ssx3_ee_rt::cpu::sx(x{i})"

    body = ARG.sub(sub, body)
    body = FARG.sub(lambda m: f"{pre}::ps2f::FpuF32(f{m.group(1)})", body)
    regs = "".join(
        f"    c.g[ssx3_ee_rt::cpu::reg::{LANES[i].upper()}][0] = "
        + (f"ssx3_ee_rt::cpu::sx(x{i});\n" if ints[i] != "-" else "0;\n")
        for i in range(8)
        if i < 4 or ints[i] != "-"
    )
    # The register `AT` of an adapter body must not meet the wrapper's own constant.
    k = "START" if re.search(r"\bAT\b", body) else "AT"
    return f"""
/// {title} called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn {name}(c: &mut Cpu{params}) -> Result<u32, {pre}::call::Unwound> {{
    const {k}: u32 = {at:#010x};
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT.get_or_init(|| {pre}::ports::slot({k})).rehooked({adapter}) {{
{fregs}        return {pre}::call::gcall(c, {k}, [{fallback}]);
    }}
    let _call = {enter.format(lanes=lanes, k=k)};
    // The argument registers `gcall` leaves, for register-level code below the callee.
{regs}{fregs}    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx({pre}::call::JOB_RA);
    c.pc = {k};
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {{{body}}})(c);
    {pre}::call::returned(c, {pre}::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}}
"""


def stale_wrappers(files, sig):
    """Wrappers whose parameters are not their callee's lanes in `signatures.tsv` (a signature
    changed after the wrapper was written): (file, start, wrapper lanes, signature or None)."""
    out = []
    for p in files:
        s = Path(p).read_text()
        for b, e in wrapper_spans(s):
            w = s[b:e]
            at = re.search(r"const (?:AT|START): u32 = (0x[0-9a-fA-F_]+);", w)
            if not at:
                continue
            start = int(at.group(1).replace("_", ""), 16)
            head = w[: w.find("->")]
            xs = {int(i) for i in re.findall(r"\bx(\d): u32", head)}
            fs = {int(i) for i in re.findall(r"\bf(\d): u32", head)}
            got = sig.get(start)
            want = None
            if got is not None:
                want = (
                    {i for i, k in enumerate(got[0]) if k != "-"},
                    {i for i, k in enumerate(got[1]) if k != "-"},
                )
            if want != (xs, fs):
                out.append((str(Path(p).relative_to(ROOT)), start, (xs, fs), got))
    return out


def main():
    if "--check" in sys.argv[1:]:
        files = sorted(glob.glob(str(ROOT / "crates/*/src/**/*.rs"), recursive=True))
        bad = stale_wrappers(files, signatures())
        for p, start, have, got in bad:
            print(f"{p}: call wrapper of {start:#x} takes {have}, signature {got}")
        if bad:
            sys.exit(f"{len(bad)} wrappers do not match signatures.tsv")
        return
    write = "--write" in sys.argv[1:]
    args = sys.argv[1:]
    if "--fold-only" in args:
        global FOLD_ONLY
        FOLD_ONLY = True
        args.remove("--fold-only")
    if "--hold" in args:
        k = args.index("--hold")
        HOLD.update(int(x, 16) for x in Path(args[k + 1]).read_text().split())
        args = args[:k] + args[k + 2 :]
    if "--pairs" in args:
        k = args.index("--pairs")
        args = args[:k] + args[k + 2 :]
    only = {a for a in args if not a.startswith("--")}
    sig = signatures()
    files = sorted(glob.glob(str(ROOT / "crates/*/src/**/*.rs"), recursive=True))
    src = {p: Path(p).read_text() for p in files}
    macros = {}
    for p in files:
        macros.setdefault(Path(p).relative_to(ROOT).parts[1], {}).update(definitions(src[p])[0])
    callees = {}  # start -> (file, adapter, title)
    for p in files:
        for t in TABLE.finditer(src[p]):
            for e in ENTRY.finditer(t.group(1)):
                start = row_start(e.group(1), src[p])
                if start is None:
                    continue
                if start in sig and start not in DENY | HOLD and "::" not in e.group(2):
                    callees[start] = (p, e.group(2), e.group(3))
    stats = Counter()
    pairs = Counter()  # (caller crate, callee crate) -> calls skipped for a missing dependency
    wanted = defaultdict(set)  # file -> starts that need a wrapper
    edits = defaultdict(list)  # file -> (begin, end, text)
    names = {}
    uses = Counter((p, a) for p, a, _ in callees.values())
    for start, (p, adapter, title) in callees.items():
        base = adapter[2:] if adapter.startswith("a_") else adapter
        names[start] = "call_" + base + (f"_{start:x}" if uses[(p, adapter)] > 1 else "")
    for p in files:
        crate = Path(p).relative_to(ROOT).parts[1]
        if only and crate not in only:
            continue
        s = src[p]
        # Test modules and the wrappers written before (their slot fallback is a `gcall` too).
        tests = test_spans(s) + wrapper_spans(s)
        consts = {k: int(v.replace("_", ""), 16) for k, v in CONST.findall(s) if k != "AT"}
        my_deps = deps(crate)
        for m in GCALL.finditer(s):
            if in_spans(m.start(), tests):
                continue
            line0 = s.rfind("\n", 0, m.start()) + 1
            above = s[s.rfind("\n", 0, max(line0 - 1, 0)) + 1 : max(line0 - 1, 0)]
            if above.strip().startswith(HELD):
                stats["held"] += 1
                continue
            t = m.group(1)
            start = int(t.replace("_", ""), 16) if t.startswith("0x") else consts.get(t.split("::")[-1])
            if start not in callees:
                stats["no direct callee"] += 1
                continue
            cp = callees[start][0]
            ccrate = Path(cp).relative_to(ROOT).parts[1]
            cross = ccrate != crate
            if cross and ccrate not in my_deps:
                stats["callee crate not a dependency"] += 1
                pairs[(crate, ccrate)] += 1
                continue
            items, end = split_args(s, m.end())
            if items is not None:
                # A trailing comma after the list, then the closing parenthesis.
                while end < len(s) and s[end] in " \t\n,":
                    end += 1
            if items is None or end >= len(s) or s[end] != ")":
                stats["unparsed list"] += 1
                continue
            ints, floats = sig[start]
            # A t lane the site does not pass is the register as the caller left it: passing it
            # would read a register in the caller, so the site stays.
            if any(k != "-" and i >= len(items) and i >= 4 for i, k in enumerate(ints)):
                stats["t lane not passed"] += 1
                continue
            dropped = [(i, x) for i, x in enumerate(items) if i >= 8 or ints[i] == "-"]
            if any(not (ZERO.match(x) or pure(x)) for i, x in dropped):
                stats["drops an argument with an effect"] += 1
                continue
            if any(i in PASSED[start] and not ZERO.match(x) for i, x in dropped):
                stats["drops an argument the callee hands on"] += 1
                continue
            # Float lanes: the `c.f[..] = bits;` lines right above the call fold into it, when
            # nothing between them and the callee's own reads could change their value; the
            # other declared lanes pass the register as it is.
            line0 = s.rfind("\n", 0, m.start()) + 1
            fargs, fold = {}, []
            if floats.strip("-"):
                lead = s[line0 : m.start()]
                if LEAD.match(lead) and "c.f[" not in "".join(items):
                    k = line0
                    while k > 0:
                        prev = s.rfind("\n", 0, k - 1) + 1
                        fm = FSET.match(s[prev : k - 1])
                        if not fm:
                            break
                        lane = int(fm.group(1)) - 12
                        expr = fm.group(2)
                        # An expression that reads the machine folds only from the line right
                        # above the call, and only past arguments that read nothing either.
                        safe = not re.search(r"\bc\b", expr) or (
                            k == line0 and all("(" not in x and "?" not in x for x in items)
                        )
                        if floats[lane] != "-" and lane not in fargs and safe:
                            fargs[lane] = expr
                            fold.append((prev, k))
                        elif lane in fargs or floats[lane] == "-":
                            pass
                        else:
                            break
                        k = prev
            if FOLD_ONLY and any(k != "-" and i not in fargs for i, k in enumerate(floats)):
                stats["float lane not set right above"] += 1
                continue
            fl = [fargs.get(i, f"c.f[{12 + i}]") for i, k in enumerate(floats) if k != "-"]
            body = adapter_body(src[cp], callees[start][1], macros[ccrate])
            if body is None or re.search(r"\b[xf][0-7]\b", body[1]):
                stats["adapter body not usable"] += 1
                continue
            args = [items[i] if i < len(items) else "0" for i, k in enumerate(ints) if k != "-"]
            args += fl
            name = names[start]
            if cp == p:
                path = name
            else:
                parts = module_path(cp)
                if not visible(ccrate, parts, cross):
                    stats["module not visible"] += 1
                    continue
                root = ccrate.replace("-", "_") if cross else "crate"
                path = "::".join([root] + parts + [name])
            edits[p].append((m.start(), end + 1, f"{path}(c{''.join(', ' + a for a in args)})"))
            for b, e in fold:
                edits[p].append((b, e, ""))
            wanted[cp].add(start)
            stats["converted"] += 1
    print(dict(stats))
    if "--pairs" in sys.argv[1:]:
        out = Path(sys.argv[sys.argv.index("--pairs") + 1])
        out.write_text("".join(f"{a}\t{b}\t{n}\n" for (a, b), n in pairs.most_common()))
    print(f"{sum(len(v) for v in wanted.values())} wrappers in {len(wanted)} files")
    if not write:
        return
    for p in set(edits) | set(wanted):
        s = src[p]
        out = s
        for b, e, text in sorted(edits.get(p, []), reverse=True):
            out = out[:b] + text + out[e:]
        if p in wanted:
            base = Path(p).relative_to(ROOT).parts[1] == "ssx3-game-base"
            adds = []
            for start in sorted(wanted[p]):
                _, adapter, title = callees[start]
                if re.search(r"\bfn " + names[start] + r"\b", out):
                    continue
                body = adapter_body(out, adapter, macros[Path(p).relative_to(ROOT).parts[1]])
                ints, floats = sig[start]
                adds.append(
                    wrapper(names[start], title, start, ints, floats, body[1], base, adapter)
                )
            at = TABLE.search(out).start()
            out = out[:at] + "".join(adds).lstrip("\n") + "\n" + out[at:]
        Path(p).write_text(out)


if __name__ == "__main__":
    main()
