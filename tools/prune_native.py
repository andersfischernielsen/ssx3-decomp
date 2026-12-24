#!/usr/bin/env python3
"""prune_native.py CRATE AREA [--write]: remove replaced, unreachable old bodies.

AREA is a folder `game/AREA/` or a single file `game/AREA.rs`.

The typed crate's TYPED tables define the replaced addresses. Keep old bodies
reachable from remaining overrides or direct callers outside the old area.
Remove the deleted bodies' old tests; the typed crate keeps their boundary tests.
Dry-run by default. Run the crate tests and warning-free build after --write.
"""

import argparse
from collections import defaultdict
from dataclasses import dataclass
from pathlib import Path
import re

RAW_STRING = re.compile(r'(?:br|r)(#{0,255})"')
CHAR_LITERAL = re.compile(r"'(?:\\(?:u\{[0-9a-fA-F]+\}|x[0-9a-fA-F]{2}|.)|[^'\\\n])'")
TEST_MODULE = re.compile(r"(?m)^[ \t]*(?:pub(?:\([^)]*\))?\s+)?mod tests\s*\{")
LITERAL_START = re.compile(r"""//|/\*|(?:br|r)#{0,255}"|"|'""")


def mask_rust(text):
    """Hide comments and literals without moving delimiters or line numbers."""
    out = list(text)
    i = 0
    while i < len(text):
        next_literal = LITERAL_START.search(text, i)
        if next_literal is None:
            break
        i = next_literal.start()
        end = None
        if text.startswith("//", i):
            end = text.find("\n", i)
            if end < 0:
                end = len(text)
        elif text.startswith("/*", i):
            depth, end = 1, i + 2
            while depth:
                if end >= len(text):
                    raise ValueError("unterminated block comment")
                if text.startswith("/*", end):
                    depth += 1
                    end += 2
                elif text.startswith("*/", end):
                    depth -= 1
                    end += 2
                else:
                    end += 1
        elif match := RAW_STRING.match(text, i):
            delimiter = '"' + match[1]
            at = text.find(delimiter, i + len(match[0]))
            if at < 0:
                raise ValueError("unterminated raw string")
            end = at + len(delimiter)
        elif text[i] == '"':
            end = i + 1
            while end < len(text):
                if text[end] == "\\":
                    end += 2
                elif text[end] == '"':
                    end += 1
                    break
                else:
                    end += 1
            else:
                raise ValueError("unterminated string")
        elif match := CHAR_LITERAL.match(text, i):
            end = i + len(match[0])
        if end is None:
            i += 1
        else:
            for j in range(i, end):
                if out[j] != "\n":
                    out[j] = " "
            i = end
    return "".join(out)


def close_delimiter(mask, start):
    opening, closing = mask[start], {"{": "}", "[": "]", "(": ")"}[mask[start]]
    depth = 0
    for i in range(start, len(mask)):
        if mask[i] == opening:
            depth += 1
        elif mask[i] == closing:
            depth -= 1
            if depth == 0:
                return i + 1
    raise ValueError(f"unclosed {opening} at {start}")


def attached_start(text, start, mask=None):
    while start:
        previous = text.rfind("\n", 0, start - 1) + 1
        line = text[previous:start].strip()
        if not line or line.startswith("///") or line.startswith("#["):
            start = previous
        elif line.endswith("]"):
            mask = mask if mask is not None else mask_rust(text)
            end = start
            while end and mask[end - 1].isspace():
                end -= 1
            opening, depth = end - 1, 1
            while opening:
                opening -= 1
                if mask[opening] == "]":
                    depth += 1
                elif mask[opening] == "[":
                    depth -= 1
                    if depth == 0:
                        break
            attribute = text.rfind("\n", 0, opening) + 1
            if depth or opening == 0 or mask[opening - 1] != "#" or mask[attribute:opening - 1].strip():
                break
            start = attribute
        else:
            break
    return start


@dataclass
class Function:
    name: str
    start: int
    end: int
    body: str
    test: bool


def test_module_ranges(text, mask=None):
    mask = mask if mask is not None else mask_rust(text)
    return [(attached_start(text, match.start(), mask),
             close_delimiter(mask, match.end() - 1))
            for match in TEST_MODULE.finditer(mask)]


def functions(text):
    mask = mask_rust(text)
    test_ranges = test_module_ranges(text, mask)
    pattern = r"(?m)^[ \t]*(?:pub(?:\([^)]*\))?\s+)?(?:const\s+)?(?:async\s+)?(?:unsafe\s+)?fn\s+(\w+)\b"
    result = []
    for match in re.finditer(pattern, mask):
        if result and match.start() < result[-1].end:
            continue
        opening = mask.find("{", match.end())
        if opening < 0:
            raise ValueError(f"missing body for {match[1]}")
        end = close_delimiter(mask, opening)
        result.append(Function(match[1], attached_start(text, match.start(), mask), end,
                               mask[opening:end],
                               any(start <= match.start() < stop
                                   for start, stop in test_ranges)))
    return result


def table_entries(text, name):
    match = re.search(rf"\bpub const {name}\b[^=]*=\s*&\[", text)
    if not match:
        return []
    opening = match.end() - 1
    end = close_delimiter(mask_rust(text), opening)
    constants = {
        m[1]: int(m[2].replace("_", ""), 0)
        for m in re.finditer(
            r"\bconst\s+(\w+)\s*:\s*u32\s*=\s*(0x[0-9a-fA-F_]+|[0-9_]+)\s*;",
            mask_rust(text),
        )
    }
    pattern = r'\(\s*(0x[0-9a-fA-F_]+|\w+(?:\.\w+)?),\s*([\w:]+),\s*"([^"]+)"\s*,?\s*\)\s*,?'
    entries = []
    for m in re.finditer(pattern, text[opening:end]):
        token = m[1]
        if token.startswith("0x") or token.isdecimal():
            address = int(token.replace("_", ""), 0)
        elif token in constants:
            address = constants[token]
        elif "." in token:
            address = struct_field_constant(text, *token.split("."))
        else:
            raise ValueError(f"{name}: unresolved address constant {token}")
        entries.append((address, m[2], m[3], opening + m.start(), opening + m.end()))
    # A row the pattern above cannot read would drop an installed entry without a word.
    rows = re.findall(r'\(\s*[^,()\s][^,()]*,\s*[\w:]+,\s*"[^"]+"\s*,?\s*\)', text[opening:end])
    if len(rows) != len(entries):
        raise ValueError(f"{name}: {len(rows) - len(entries)} rows not understood")
    return entries


def struct_field_constant(text, const, field):
    """The integer `field` of `const CONST: T = T { field: 0x..., ... };` (an address in a struct)."""
    match = re.search(rf"\bconst\s+{const}\s*:\s*\w+\s*=\s*\w+\s*\{{", mask_rust(text))
    if not match:
        raise ValueError(f"unresolved address constant {const}.{field}")
    body = text[match.end():close_delimiter(mask_rust(text), match.end() - 1)]
    value = re.search(rf"\b{field}\s*:\s*(0x[0-9a-fA-F_]+|[0-9_]+)\s*,", body)
    if not value:
        raise ValueError(f"unresolved address constant {const}.{field}")
    return int(value[1].replace("_", ""), 0)


def installed_typed_addresses(root=Path(".")):
    """Read only TYPED tables registered by the game's native installation chain."""
    game = root / "crates/ssx3-game/src/lib.rs"
    text = game.read_text()
    sources = set()
    for crate in re.findall(r"\bv\.extend\(ssx3_game_(\w+)::typed\(\)\)", text):
        src = root / "crates" / f"ssx3-game-{crate.replace('_', '-')}" / "src"
        for module in re.findall(r"\b([\w:]+)::TYPED\b", (src / "lib.rs").read_text()):
            sources.add(src / (module.replace("::", "/") + ".rs"))
    for module in re.findall(r"\bv\.extend_from_slice\(game::([\w:]+)::TYPED\)", text):
        sources.add(game.parent / "game" / (module.replace("::", "/") + ".rs"))
    return {address for path in sources
            for address, *_ in table_entries(path.read_text(), "TYPED")}


def erase(text, ranges):
    merged = []
    for start, end in sorted(ranges):
        if merged and start <= merged[-1][1]:
            merged[-1] = (merged[-1][0], max(end, merged[-1][1]))
        else:
            merged.append((start, end))
    for start, end in reversed(merged):
        text = text[:start] + text[end:]
    return text


def prune_test_references(text, obsolete):
    """Remove obsolete macro-generated tests and their forwarding helpers."""
    obsolete = set(obsolete)
    while True:
        mask = mask_rust(text)
        modules = test_module_ranges(text, mask)
        if not modules:
            return text
        fs = functions(text)
        definitions = []
        for match in re.finditer(r"\bmacro_rules!\s*\w+\s*[\{(]", mask):
            opening = match.end() - 1
            definitions.append((match.start(), close_delimiter(mask, opening)))
        ranges = []
        for match in re.finditer(r"\b(?:\w+::)*\w+!\s*[\{(\[]", mask):
            if not any(start <= match.start() < end for start, end in modules) or any(
                start <= match.start() < end
                for start, end in definitions + [(fn.start, fn.end) for fn in fs]
            ):
                continue
            opening = match.end() - 1
            end = close_delimiter(mask, opening)
            tokens = re.findall(r"\b\w+\b", mask[opening:end])
            if obsolete.intersection(tokens):
                if tokens:
                    obsolete.add(tokens[0])
                if mask[end:end + 1] == ";":
                    end += 1
                ranges.append((match.start(), end))
        for fn in fs:
            if fn.test and obsolete.intersection(re.findall(r"\b\w+\b", fn.body)):
                obsolete.add(fn.name)
                ranges.append((fn.start, fn.end))
        # Individual old-body imports remain after their generated tests disappear.
        for match in re.finditer(r"(?m)^[ \t]*(?:pub(?:\([^)]*\))?\s+)?use\s+[^;]+;", mask):
            if (
                any(start <= match.start() < end for start, end in modules)
                and "{" not in match[0]
                and obsolete.intersection(re.findall(r"\b\w+\b", match[0]))
            ):
                ranges.append((match.start(), match.end()))
        if not ranges:
            return text
        text = erase(text, ranges)


def plan(typed_addresses, sources, external_text):
    items = {path: functions(text) for path, text in sources.items()}
    entries = {path: table_entries(text, "OVERRIDES") for path, text in sources.items()}
    replaced = {(path, name) for path, rows in entries.items()
                for address, name, *_ in rows if address in typed_addresses}
    names = defaultdict(set)
    bodies = {}
    for path, fs in items.items():
        for fn in fs:
            if not fn.test:
                key = (path, fn.name)
                names[fn.name].add(key)
                bodies.setdefault(key, set()).update(re.findall(r"\b\w+\b", fn.body))
    roots = set()
    for token in re.findall(r"\b\w+\b", mask_rust(external_text)):
        roots.update(names.get(token, ()))
    for path, rows in entries.items():
        for address, name, *_ in rows:
            if address not in typed_addresses:
                roots.update(names.get(name, ()))
        # Non-function production items can hold callbacks or re-export bodies.
        text = sources[path]
        fs = items[path]
        ranges = [(fn.start, fn.end) for fn in fs]
        ranges += test_module_ranges(text)
        ranges += [(start, stop) for address, _, _, start, stop in rows
                   if address in typed_addresses]
        remainder = erase(text, ranges)
        for token in re.findall(r"\b\w+\b", mask_rust(remainder)):
            roots.update(names.get(token, ()))
    live, pending = set(), list(roots)
    while pending:
        key = pending.pop()
        if key in live:
            continue
        live.add(key)
        for token in bodies.get(key, ()):
            pending.extend(names.get(token, set()) - live)
    obsolete = {name for path, name in replaced - live}
    invalid_tests = set()
    changed = True
    while changed:
        changed = False
        for path, fs in items.items():
            for fn in fs:
                key = (path, fn.name)
                if fn.test and key not in invalid_tests and obsolete.intersection(
                    re.findall(r"\b\w+\b", fn.body)
                ):
                    invalid_tests.add(key)
                    obsolete.add(fn.name)
                    changed = True
    pending = []
    for path, fs in items.items():
        for fn in fs:
            if fn.test and (path, fn.name) not in invalid_tests:
                for token in re.findall(r"\b\w+\b", fn.body):
                    pending.extend(names.get(token, set()) - (replaced - live))
    while pending:
        key = pending.pop()
        if key in live:
            continue
        live.add(key)
        for token in bodies.get(key, ()):
            pending.extend(names.get(token, set()) - live)
    removed = set(bodies) - live
    deleted_names = {name for _, name in removed} - {name for _, name in live}
    results = {}
    for path, text in sources.items():
        ranges = [(start, end) for address, _, _, start, end in entries[path]
                  if address in typed_addresses]
        for fn in items[path]:
            if (path, fn.name) in removed or (path, fn.name) in invalid_tests:
                ranges.append((fn.start, fn.end))
        results[path] = prune_test_references(
            erase(text, ranges), deleted_names | {name for _, name in invalid_tests}
        )
    return results, replaced, removed, replaced & live


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("crate")
    parser.add_argument("area")
    parser.add_argument("--write", action="store_true")
    args = parser.parse_args()
    if not re.fullmatch(r"ssx3-game-[a-z0-9-]+", args.crate):
        parser.error("expected a typed ssx3-game-AREA crate")
    if not re.fullmatch(r"[a-z0-9_]+", args.area):
        parser.error("expected an area name, not a path")
    typed_dir = Path("crates") / args.crate / "src"
    old_dir = Path("crates/ssx3-game/src/game") / args.area
    old_file = old_dir.with_suffix(".rs")
    if not typed_dir.is_dir() or not (old_dir.is_dir() or old_file.is_file()):
        parser.error("typed crate or old area does not exist")
    old_paths = list(old_dir.rglob("*.rs")) if old_dir.is_dir() else [old_file]
    addresses = {address for path in typed_dir.rglob("*.rs")
                 for address, *_ in table_entries(path.read_text(), "TYPED")}
    sources = {path: path.read_text() for path in old_paths
               if table_entries(path.read_text(), "OVERRIDES")}
    external = "\n".join(path.read_text() for path in Path("crates/ssx3-game/src").rglob("*.rs")
                         if path not in sources)
    result, replaced, removed, retained = plan(addresses, sources, external)
    print(f"typed {len(addresses)}, replaced old {len(replaced)}, "
          f"removable bodies/helpers {len(removed)}, retained replaced {len(retained)}")
    for path, name in sorted(retained):
        print(f"KEEP\t{path}\t{name}")
    for path, text in result.items():
        if text != sources[path]:
            print(f"{'WRITE' if args.write else 'PLAN'}\t{path}\t"
                  f"{len(sources[path].splitlines()) - len(text.splitlines())} lines removed")
            if args.write:
                path.write_text(text)


if __name__ == "__main__":
    main()
