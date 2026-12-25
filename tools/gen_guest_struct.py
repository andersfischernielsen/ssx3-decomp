#!/usr/bin/env python3
"""Generate `guest_struct!` / `guest_record!` declarations from the reference headers.

The reference decompilation (`../devvydont-ssx3`, override with SSX3_REF) writes each member
with its offset, either `/* 0x110 */ t4Vector mPosition; // ...` or `float ChatterTime; // 0x00
...`. This reads the members of the named C++ structs and prints Rust declarations for them:

    python3 tools/gen_guest_struct.py SPEC.json > out.rs

SPEC (JSON; "also" adds headers that declare the records, "consts" names array lengths):
    {"header": "include/ai/rider.h",
     "records": [{"cpp": "sRiderPair", "rust": "RiderPair"}, ...],
     "structs": [{"rust": "Rider", "size": "0xb40", "doc": "...",
                  "parts": [{"cpp": "cRiderState", "base": "0x0"},
                            {"cpp": "cRider", "base": "0x0", "from": "0x6c0"}],
                  "skip_members": ["PlayerIrradiance"], "partial": true, "snapshot": false}]}

Members named `unk_*`/`pad_*` are left out (their bytes stay guest). A member whose type is not
known is reported on stderr and left out. Names become snake_case without the `m` prefix.
"""

import json
import os
import re
import sys

# Array lengths named by constants (the spec's "consts", e.g. {"kMaxBoxes": 6}).
CONSTS = {}

REF = os.environ.get("SSX3_REF", os.path.join(os.path.dirname(__file__), "..", "..", "devvydont-ssx3"))

SCALARS = {
    "int": ("i32", 4), "signed int": ("i32", 4), "long": ("i32", 4), "signed": ("i32", 4),
    "unsigned int": ("u32", 4), "unsigned": ("u32", 4), "unsigned long": ("u32", 4),
    "uint": ("u32", 4), "u32": ("u32", 4), "int32_t": ("i32", 4), "uint32_t": ("u32", 4),
    "short": ("i16", 2), "signed short": ("i16", 2), "unsigned short": ("u16", 2),
    "s16": ("i16", 2), "u16": ("u16", 2), "int16_t": ("i16", 2), "uint16_t": ("u16", 2),
    "char": ("i8", 1), "signed char": ("i8", 1), "unsigned char": ("u8", 1), "u8": ("u8", 1),
    "uint8_t": ("u8", 1), "int8_t": ("i8", 1),
    "int64_t": ("u64", 8), "uint64_t": ("u64", 8), "long long": ("u64", 8),
    "unsigned long long": ("u64", 8), "u64": ("u64", 8),
    "float": ("f32", 4), "f32": ("f32", 4),
    "t4Vector": ("[f32; 4]", 16), "tQuaternion": ("[f32; 4]", 16), "t3Vector": ("[f32; 3]", 12),
    "t2Vector": ("[f32; 2]", 8), "t4Matrix": ("[[f32; 4]; 4]", 64),
    "tResourceID": ("u32", 4), "tPose": ("[[f32; 4]; 2]", 32),
    "tARGB": ("[f32; 4]", 16),
}

MEMBER = re.compile(
    r"^\s*(?:/\*\s*(0x[0-9A-Fa-f]+)\s*\*/)?\s*"
    r"((?:const\s+|volatile\s+|struct\s+|class\s+|enum\s+)*[A-Za-z_][\w:<>]*(?:\s+(?:int|long|short|char))*)"
    r"\s*(\**)\s*([A-Za-z_]\w*)\s*((?:\[[^\]]+\])*)\s*;\s*(?://\s*(0x[0-9A-Fa-f]+)?\s*(.*))?$"
)


def snake(name):
    if re.match(r"^m[A-Z]", name):
        name = name[1:]
    s = re.sub(r"([a-z0-9])([A-Z])", r"\1_\2", name)
    s = re.sub(r"([A-Z]+)([A-Z][a-z])", r"\1_\2", s)
    s = s.lower()
    return {"type": "kind", "loop": "loop_", "move": "move_", "ref": "ref_", "self": "self_",
            "match": "match_", "fn": "fn_", "box": "box_", "use": "use_", "mod": "mod_"}.get(s, s)


def body(text, name):
    m = re.search(r"^(?:struct|class)\s+" + re.escape(name) + r"\b[^;{]*\{", text, re.M)
    if not m:
        sys.exit(f"{name}: not found")
    i, depth = m.end(), 1
    while depth:
        c = text[i]
        depth += c == "{"
        depth -= c == "}"
        i += 1
    return text[m.end(): i - 1]


def members(text, name):
    out = []
    pending = None
    for line in body(text, name).splitlines():
        if "(" in line.split("//")[0]:
            continue
        m = MEMBER.match(line)
        if not m:
            continue
        pre, ty, stars, mname, dims, post, comment = m.groups()
        off = pre or post
        ty = re.sub(r"\b(const|volatile|struct|class|enum)\s+", "", ty).strip()
        dims = [CONSTS[d] if d in CONSTS else int(d, 0) for d in re.findall(r"\[([^\]]+)\]", dims)]
        out.append(dict(off=None if off is None else int(off, 16), ty=ty, ptr=bool(stars), name=mname, dims=dims,
                        doc=(comment or "").strip()))
    return out


def rust_type(m, records, gap):
    if m["ptr"]:
        base = ("u32", 4)
    elif m["ty"] == "bool":
        base = ("i32", 4) if gap is None or gap >= 4 else ("u8", 1)
    elif m["ty"] in SCALARS:
        base = SCALARS[m["ty"]]
    elif m["ty"] in records:
        base = records[m["ty"]]
    elif m["ty"].startswith("e") and m["ty"][1:2].isupper():
        base = ("i32", 4)
    else:
        return None
    ty, size = base
    for d in reversed(m["dims"]):
        ty, size = f"[{ty}; {d}]", size * d
    return ty, size


def emit(kind, rust, size, doc, fields, extra=""):
    lines = [f"ssx3_ee_rt::{kind}! {{"]
    for d in doc:
        lines.append(f"    /// {d}")
    lines.append(f"    pub struct {rust}: {size:#x} {{")
    for off, name, ty, d in fields:
        if d:
            lines.append(f"        {off:#05x} =>")
            lines.append(f"            /// {d}")
            lines.append(f"            pub {name}: {ty},")
        else:
            lines.append(f"        {off:#05x} => pub {name}: {ty},")
    lines.append("    }")
    if extra:
        lines.append(extra)
    lines.append("}")
    return "\n".join(lines)


def collect(text, part, records, skip, warn):
    ms = members(text, part["cpp"])
    at = 0
    for m in ms:
        if m["off"] is None:
            t = rust_type(m, records, None)
            size = t[1] if t else 4
            align = 16 if t and "f32; 4]" in t[0] and not m["dims"] else min(size, 4)
            m["off"] = (at + align - 1) // align * align
        t = rust_type(m, records, None)
        at = m["off"] + (t[1] if t else 4)
    base = int(part.get("base", "0"), 0)
    lo = int(part.get("from", "0"), 0)
    hi = int(part.get("to", "0x100000"), 0)
    ms = [m for m in ms if lo <= m["off"] < hi]
    out = []
    for i, m in enumerate(ms):
        nxt = ms[i + 1]["off"] if i + 1 < len(ms) else None
        if re.match(r"^(unk|pad|field)_", m["name"]) or m["name"] in skip:
            continue
        t = rust_type(m, records, None if nxt is None else nxt - m["off"])
        if t is None:
            warn(f"{part['cpp']}.{m['name']} @ {m['off']:#x}: unknown type {m['ty']}")
            continue
        doc = m["doc"]
        if len(doc) > 92:
            doc = doc[:92].rsplit(" ", 1)[0] + " ..."
        name = m["name"]
        out.append((base + m["off"], snake(name), t[0], f"`{name}` {doc}".strip()))
    return out


def main():
    spec = json.load(open(sys.argv[1]))
    CONSTS.update(spec.get("consts", {}))
    text = open(os.path.join(REF, spec["header"])).read()
    for extra in spec.get("also", []):
        text += "\n" + open(os.path.join(REF, extra)).read()
    records = {}
    out = [f"// Generated by tools/gen_guest_struct.py from {spec['header']} ({sys.argv[1]})."]
    warn = lambda s: print("warning:", s, file=sys.stderr)
    for r in spec.get("records", []):
        fields = collect(text, {"cpp": r["cpp"]}, records, set(r.get("skip_members", [])), warn)
        size = int(r["size"], 0)
        records[r["cpp"]] = (r["rust"], size)
        out.append(emit("guest_record", r["rust"], size, [f"`{r['cpp']}`."], fields))
    for s in spec["structs"]:
        skip = set(s.get("skip_members", []))
        fields = []
        for part in s["parts"]:
            fields += collect(text, part, records, skip, warn)
        extra = []
        if s.get("skip"):
            extra.append("    skip [" + ", ".join(f"({a}, {b})" for a, b in s["skip"]) + "]")
        if s.get("snapshot"):
            extra.append("    snapshot: true")
        if s.get("partial", True):
            extra.append("    partial: true")
        out.append(emit("guest_struct", s["rust"], int(s["size"], 0), s.get("doc", []), fields,
                        "\n".join(extra)))
    print("\n\n".join(out))


if __name__ == "__main__":
    main()
