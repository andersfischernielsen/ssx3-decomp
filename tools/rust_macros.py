#!/usr/bin/env python3
"""Expand the `macro_rules!` items of a Rust file, for tools that read adapter bodies
(`signatures.py`, `direct_calls.py`).

    from rust_macros import expand
    extra = expand(src, crate_macros)  # the items the file's macro calls expand to

A small macro-by-example engine: fragments `ident`, `literal`, `tt`, `block`, `expr`, `ty`,
`path`, `pat` and `vis`, repetitions `$( ... ) sep? op`, rules tried in order. It works on text:
a fragment's binding is the call's text, and a transcriber is the rule's text with the bindings
put in, so expansions keep their layout. Calls it cannot match are left out. Only calls outside
test modules are expanded, two levels deep (a macro that calls another).
"""
import re

OPEN = {"(": ")", "[": "]", "{": "}"}
PUNCT3 = ("..=", "...", "<<=", ">>=")
PUNCT2 = ("::", "=>", "->", "==", "!=", "<=", ">=", "&&", "||", "+=", "-=", "*=", "/=", "..",
          "<<", ">>", "|=", "&=", "^=", "%=")
IDENT = re.compile(r"[A-Za-z_]\w*")
NUMBER = re.compile(r"\d[\w.]*")


def skip_space(s, i):
    n = len(s)
    while i < n:
        if s[i].isspace():
            i += 1
        elif s.startswith("//", i):
            j = s.find("\n", i)
            i = n if j < 0 else j + 1
        elif s.startswith("/*", i):
            j = s.find("*/", i + 2)
            i = n if j < 0 else j + 2
        else:
            break
    return i


def string_end(s, i):
    """The end of the string, char or raw string literal starting at `i`, or None."""
    if s[i] == '"':
        j = i + 1
        while j < len(s):
            if s[j] == "\\":
                j += 2
                continue
            if s[j] == '"':
                return j + 1
            j += 1
        return len(s)
    m = re.match(r'b?r(#*)"', s[i:])
    if m:
        close = '"' + m.group(1)
        j = s.find(close, i + m.end())
        return len(s) if j < 0 else j + len(close)
    if s.startswith('b"', i):
        return string_end(s, i + 1)
    if s[i] == "'" or s.startswith("b'", i):
        k = i + (2 if s[i] == "b" else 1)
        m = re.match(r"(\\.|\\u\{[0-9a-fA-F]+\}|\\x..|[^\\'])'", s[k:])
        if m:
            return k + m.end()
    return None


def tokens(s, i=0, end=None):
    """Token trees of `s[i:end]`: (kind, start, end, children) with kind `group`, `ident`,
    `lit`, `punct` or `dollar`."""
    end = len(s) if end is None else end
    out = []
    while True:
        i = skip_space(s, i)
        if i >= end:
            return out
        ch = s[i]
        if ch in OPEN:
            j = group_end(s, i)
            out.append(("group", i, j, tokens(s, i + 1, j - 1)))
            i = j
            continue
        if ch in ")]}":
            raise ValueError(f"unbalanced {ch!r} at {i}")
        e = string_end(s, i) if ch in "\"'br" else None
        if e is not None:
            out.append(("lit", i, e, None))
            i = e
            continue
        if ch == "'":  # a lifetime
            m = IDENT.match(s, i + 1)
            j = m.end() if m else i + 1
            out.append(("ident", i, j, None))
            i = j
            continue
        m = IDENT.match(s, i)
        if m:
            out.append(("ident", i, m.end(), None))
            i = m.end()
            continue
        m = NUMBER.match(s, i)
        if m:
            out.append(("lit", i, m.end(), None))
            i = m.end()
            continue
        if ch == "$":
            out.append(("dollar", i, i + 1, None))
            i += 1
            continue
        for p in PUNCT3 + PUNCT2:
            if s.startswith(p, i):
                out.append(("punct", i, i + len(p), None))
                i += len(p)
                break
        else:
            out.append(("punct", i, i + 1, None))
            i += 1


def group_end(s, i):
    """The index after the delimiter closing the group opened at `i`."""
    stack = [OPEN[s[i]]]
    j = i + 1
    while j < len(s):
        j = skip_space(s, j)
        if j >= len(s):
            break
        ch = s[j]
        if ch in "\"'br":
            e = string_end(s, j)
            if e is not None and (ch != "'" or s[j + 1 : j + 2] == "\\" or s[j + 2 : j + 3] == "'"):
                j = e
                continue
        if ch in OPEN:
            stack.append(OPEN[ch])
        elif ch in ")]}":
            if ch != stack.pop():
                raise ValueError(f"mismatched {ch!r} at {j}")
            if not stack:
                return j + 1
        j += 1
    raise ValueError("unclosed group")


def text(s, t):
    return s[t[1] : t[2]]


# --- Matchers. -------------------------------------------------------------------------------


def matcher(s, toks):
    """Pattern elements of a matcher's token trees: ("var", name, frag), ("rep", sub, sep, op),
    ("group", open, sub) or ("tok", text)."""
    out = []
    i = 0
    while i < len(toks):
        t = toks[i]
        if t[0] == "dollar" and i + 1 < len(toks):
            n = toks[i + 1]
            if n[0] == "ident" and i + 3 < len(toks) and text(s, toks[i + 2]) == ":":
                out.append(("var", text(s, n), text(s, toks[i + 3])))
                i += 4
                continue
            if n[0] == "group" and s[n[1]] == "(":
                sub = matcher(s, n[3])
                j = i + 2
                sep = None
                if j < len(toks) and text(s, toks[j]) not in ("*", "+", "?"):
                    sep = text(s, toks[j])
                    j += 1
                op = text(s, toks[j]) if j < len(toks) else "*"
                out.append(("rep", sub, sep, op))
                i = j + 1
                continue
        if t[0] == "group":
            out.append(("group", s[t[1]], matcher(s, t[3])))
        else:
            out.append(("tok", text(s, t)))
        i += 1
    return out


STOP = {"expr": {",", ";", "=>"}, "ty": {",", ";", "=", "=>", "|", "{"},
        "path": {",", ";", "=", "=>"}, "pat": {",", "=>", "=", "if", "in", "|"}}


def match(pat, s, toks, i=0):
    """Match pattern `pat` against `toks[i:]` of text `s`: (bindings, next index) or None.
    Bindings: name -> text for plain variables, and "$reps" -> [[bindings per iteration]...]
    for each repetition."""
    b = {"$reps": []}
    for k, el in enumerate(pat):
        kind = el[0]
        if kind == "tok":
            if i >= len(toks) or text(s, toks[i]) != el[1]:
                return None
            i += 1
        elif kind == "group":
            if i >= len(toks) or toks[i][0] != "group" or s[toks[i][1]] != el[1]:
                return None
            got = match(el[2], s, toks[i][3])
            if got is None or got[1] != len(toks[i][3]):
                return None
            merge(b, got[0])
            i += 1
        elif kind == "var":
            j = fragment(el[2], s, toks, i, pat[k + 1 :])
            if j is None:
                return None
            b[el[1]] = s[toks[i][1] : toks[j - 1][2]] if j > i else ""
            i = j
        else:  # rep
            _, sub, sep, op = el
            iters = []
            while i < len(toks):
                if iters and sep is not None:
                    if text(s, toks[i]) != sep:
                        break
                    got = match(sub, s, toks, i + 1)
                    if got is None:
                        break
                else:
                    got = match(sub, s, toks, i)
                    if got is None or got[1] == i:
                        break
                iters.append(got[0])
                i = got[1]
                if op == "?":
                    break
            if op == "+" and not iters:
                return None
            b["$reps"].append(iters)
    return b, i


def merge(b, other):
    reps = other.pop("$reps")
    b.update(other)
    b["$reps"].extend(reps)


def fragment(frag, s, toks, i, rest):
    """The index after fragment `frag` starting at `toks[i]`, or None."""
    if i >= len(toks):
        return None
    t = toks[i]
    if frag == "ident":
        return i + 1 if t[0] == "ident" else None
    if frag == "lifetime":
        return i + 1 if t[0] == "ident" and s[t[1]] == "'" else None
    if frag == "literal":
        if text(s, t) == "-" and i + 1 < len(toks) and toks[i + 1][0] == "lit":
            return i + 2
        return i + 1 if t[0] == "lit" or text(s, t) in ("true", "false") else None
    if frag == "tt":
        return i + 1
    if frag == "block":
        return i + 1 if t[0] == "group" and s[t[1]] == "{" else None
    if frag == "vis":
        if text(s, t) == "pub":
            j = i + 1
            if j < len(toks) and toks[j][0] == "group" and s[toks[j][1]] == "(":
                j += 1
            return j
        return i
    stop = STOP.get(frag, STOP["expr"])
    # The next literal token of the pattern ends the fragment too.
    if rest and rest[0][0] == "tok":
        stop = stop | {rest[0][1]}
    j = i
    depth = 0  # angle brackets in types and paths
    while j < len(toks):
        x = text(s, toks[j])
        if frag in ("ty", "path"):
            if x == "<":
                depth += 1
            elif x == ">" and depth:
                depth -= 1
            elif x == ">>" and depth:
                depth = max(0, depth - 2)
        if depth == 0 and toks[j][0] != "group" and x in stop:
            break
        j += 1
    return j if j > i else None


# --- Transcription. --------------------------------------------------------------------------


def transcribe(body, b):
    """The transcriber text `body` with the bindings `b` put in."""
    out = []
    i = 0
    n = len(body)
    while i < n:
        ch = body[i]
        if ch == "$" and i + 1 < n and body[i + 1] == "(":
            j = group_end(body, i + 1)
            inner = body[i + 2 : j - 1]
            k = skip_space(body, j)
            sep = ""
            if k < n and body[k] not in "*+?":
                m = re.match(r"\s*(::|=>|->|[^\s\w$])", body[k:])
                sep = m.group(1) if m else ""
                k = skip_space(body, k + len(sep))
            op_end = k + 1 if k < n and body[k] in "*+?" else k
            names = set(re.findall(r"\$([A-Za-z_]\w*)", inner))
            iters = next((r for r in b["$reps"] if r and names & set(r[0])), [])
            parts = []
            for it in iters:
                sub = dict(b)
                sub.update(it)
                sub["$reps"] = b["$reps"] + it.get("$reps", [])
                parts.append(transcribe(inner, sub))
            out.append(sep.join(parts) if sep != "," else ", ".join(parts))
            i = op_end
            continue
        if ch == "$":
            m = IDENT.match(body, i + 1)
            if m and m.group(0) in b:
                out.append(b[m.group(0)])
                i = m.end()
                continue
        out.append(ch)
        i += 1
    return "".join(out)


# --- Definitions and calls. ------------------------------------------------------------------

TEST_MOD = re.compile(
    r"#\[cfg\(test\)\]\s*(?:#\[[^\]]*\]\s*)*(?:pub(?:\([^)]*\))?\s+)?mod\s+\w+\s*\{"
)


def test_spans(src):
    """The spans of the `#[cfg(test)] mod name { ... }` items of `src` (code after an inline test
    module is production code again)."""
    out = []
    for m in TEST_MOD.finditer(src):
        if any(a <= m.start() < b for a, b in out):
            continue
        try:
            out.append((m.start(), group_end(src, m.end() - 1)))
        except ValueError:
            out.append((m.start(), len(src)))
    return out


def in_spans(i, spans):
    return any(a <= i < b for a, b in spans)

DEF = re.compile(r"\bmacro_rules!\s*([A-Za-z_]\w*)\s*\{")


def definitions(src):
    """`macro_rules!` items of `src`: name -> [(matcher pattern, transcriber text)], and the
    spans they take."""
    out = {}
    spans = []
    for m in DEF.finditer(src):
        try:
            end = group_end(src, m.end() - 1)
        except ValueError:
            continue
        spans.append((m.start(), end))
        toks = tokens(src, m.end(), end - 1)
        rules = []
        k = 0
        while k + 2 < len(toks):
            lhs, arrow, rhs = toks[k], toks[k + 1], toks[k + 2]
            if lhs[0] != "group" or text(src, arrow) != "=>" or rhs[0] != "group":
                break
            rules.append((matcher(src, lhs[3]), src[rhs[1] + 1 : rhs[2] - 1]))
            k += 3
            if k < len(toks) and text(src, toks[k]) == ";":
                k += 1
        out[m.group(1)] = rules
    return out, spans


def calls(src, names, spans, tests):
    """Calls `name!(...)` of the macros `names` outside `spans` and the test spans `tests`:
    (name, args start, args end)."""
    if not names:
        return
    pat = re.compile(r"\b(" + "|".join(map(re.escape, names)) + r")!\s*([(\[{])")
    for m in pat.finditer(src):
        if in_spans(m.start(), tests) or in_spans(m.start(), spans):
            continue
        try:
            end = group_end(src, m.start(2))
        except ValueError:
            continue
        yield m.group(1), m.start(2) + 1, end - 1


def expand_once(src, macros, tests):
    out = []
    _, spans = definitions(src)
    for name, a, b in calls(src, list(macros), spans, tests):
        try:
            toks = tokens(src, a, b)
        except ValueError:
            continue
        for pat, body in macros[name]:
            got = match(pat, src, toks)
            if got is not None and got[1] == len(toks):
                out.append(transcribe(body, got[0]))
                break
    return "\n".join(out)


def expand(src, extra_macros=None):
    """The text of what the macro calls of `src` outside its test module expand to (two levels
    deep); `extra_macros` (name -> rules, from `definitions`) are macros defined elsewhere."""
    macros = dict(extra_macros or {})
    local, _ = definitions(src)
    macros.update(local)
    first = expand_once(src, macros, test_spans(src))
    second = expand_once(first, macros, []) if first else ""
    return first + ("\n" + second if second else "")
