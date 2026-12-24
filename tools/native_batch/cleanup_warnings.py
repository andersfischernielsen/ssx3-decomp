"""cleanup_warnings.py LOG [--write]: delete the dead items a cargo test/check log reports (imports, constants, functions,
statics, enums, structs); items it cannot parse (test-macro rows) are listed as manual for delete_manual_macros.py.
Feed it only the lib-TEST section of the log (see gate_lib_only.py): an item dead only in the lib build is test-used."""
#!/usr/bin/env python3
import collections
import hashlib
import json
from pathlib import Path
import re
import subprocess
import sys

root = Path(subprocess.check_output(
    ["git", "rev-parse", "--show-toplevel"], text=True).strip())
sys.path.insert(0, str(root / "tools"))
import prune_native

source = Path(sys.argv[1]).resolve()
out = source.parent
write = "--write" in sys.argv[2:]
text = source.read_text()
diagnostics = re.split(r"(?=^warning)", text, flags=re.MULTILINE)
items = collections.defaultdict(list)
manual = []
for block in diagnostics:
    match = re.match(
        r"warning: (?:unused import: `([^`]+)`|"
        r"(constant|function|static|enum|struct) `(\w+)` is never (?:used|constructed))", block)
    if not match:
        # Other kinds (unused macros, methods, fields) are left for a hand edit.
        continue
    location = re.search(r"--> ([^:\n]+\.rs):(\d+):(\d+)", block)
    assert location, block
    path = root / location[1]
    assert path.is_relative_to(root / "crates/ssx3-game/src"), path
    items[path].append({
        "kind": "import" if match[1] else match[2],
        "name": match[1] or match[3],
        "line": int(location[2]),
    })

changes = {}
report = []
for path, entries in items.items():
    original = path.read_text()
    mask = prune_native.mask_rust(original)
    lines = [0] + [m.end() for m in re.finditer("\n", original)]
    functions = prune_native.functions(original)
    dead_names = {item["name"] for item in entries if item["kind"] != "import"}
    generated_positions = [lines[item["line"] - 1] for item in entries
                           if item["kind"] in ("static", "function")]
    macros = []
    for match in re.finditer(r"(?m)^[ \t]*\w+!\s*[\[({]", mask):
        opening = match.end() - 1
        closing = prune_native.close_delimiter(mask, opening)
        if not any(match.start() <= position < closing
                   for position in generated_positions):
            continue
        content = mask[opening + 1:closing - 1].strip()
        pairs = []
        if content.startswith("("):
            cursor = opening + 1
            while cursor < closing - 1:
                if mask[cursor] in " \t\r\n,":
                    cursor += 1
                    continue
                assert mask[cursor] == "(", (path, content)
                stop = prune_native.close_delimiter(mask, cursor)
                pairs.extend(re.findall(r"\b\w+\b", mask[cursor:stop])[:2])
                cursor = stop
        elif ";" in content:
            for record in content.split(";"):
                if record.strip():
                    pairs.extend(re.findall(r"\b\w+\b", record)[:2])
        else:
            pairs = re.findall(r"\b\w+\b", content)[:2]
        macros.append((match.start(), closing, pairs))

    def macro_item(position, name):
        found = [(begin, stop, tokens) for begin, stop, tokens in macros
                 if begin <= position < stop and name in tokens]
        assert len(found) == 1, (path, position, name)
        begin, stop, tokens = found[0]
        assert len(tokens) >= 2 and set(tokens) <= dead_names, (
            path, name, tokens, "All generated declarations must be dead")
        if mask[stop:stop + 1] == ";":
            stop += 1
        return prune_native.attached_start(original, begin, mask), stop

    ranges = []
    for item in entries:
        start = lines[item["line"] - 1]
        end = original.find("\n", start)
        line = original[start:end if end >= 0 else len(original)]
        if item["kind"] == "function":
            matches = [f for f in functions if f.name == item["name"]
                       and f.start <= start < f.end]
            if matches:
                assert len(matches) == 1, (path, item, line)
                begin, stop = matches[0].start, matches[0].end
            else:
                try:
                    begin, stop = macro_item(start, item["name"])
                except AssertionError:
                    manual.append({"file": str(path.relative_to(root)), **item, "why": "macro shape"})
                    continue
        elif item["kind"] in ("enum", "struct"):
            match = re.match(
                rf"\s*(?:pub(?:\([^)]*\))?\s+)?{item['kind']}\s+{re.escape(item['name'])}\b",
                line,
            )
            assert match, (path, item, line)
            opening = mask.index("{", start)
            stop = prune_native.close_delimiter(mask, opening)
            begin = prune_native.attached_start(original, start, mask)
        else:
            keyword = "const" if item["kind"] == "constant" else item["kind"]
            pattern = (r"\s*(?:pub(?:\([^)]*\))?\s+)?use\b"
                       if item["kind"] == "import" else
                       rf"\s*(?:pub(?:\([^)]*\))?\s+)?"
                       rf"{keyword}\s+{re.escape(item['name'])}\b")
            if not re.match(pattern, line):
                assert item["kind"] == "static", (path, item, line)
                try:
                    begin, stop = macro_item(start, item["name"])
                except AssertionError:
                    manual.append({"file": str(path.relative_to(root)), **item, "why": "macro shape"})
                    continue
                ranges.append((begin, stop))
                report.append({"file": str(path.relative_to(root)), **item,
                               "start": begin, "end": stop})
                continue
            cursor = start
            while cursor < len(mask):
                if mask[cursor] in "([{":
                    cursor = prune_native.close_delimiter(mask, cursor)
                elif mask[cursor] == ";":
                    break
                else:
                    cursor += 1
            assert cursor < len(mask), (path, item)
            stop = cursor + 1
            if item["kind"] == "import" and "{" in mask[start:stop]:
                manual.append({"file": str(path.relative_to(root)), **item})
                continue
            assert item["name"].split(" as ")[-1].split("::")[-1] in original[start:stop]
            begin = prune_native.attached_start(original, start, mask)
        ranges.append((begin, stop))
        report.append({"file": str(path.relative_to(root)), **item,
                       "start": begin, "end": stop})
    updated = prune_native.erase(original, ranges)
    while True:
        remaining = prune_native.mask_rust(updated)
        unused_macros = []
        for match in re.finditer(r"(?m)^[ \t]*macro_rules!\s*(\w+)\s*\{", remaining):
            begin = prune_native.attached_start(updated, match.start(), remaining)
            stop = prune_native.close_delimiter(remaining, match.end() - 1)
            outside = remaining[:begin] + " " * (stop - begin) + remaining[stop:]
            if not re.search(rf"\b{re.escape(match[1])}\b", outside):
                unused_macros.append((begin, stop))
                report.append({"file": str(path.relative_to(root)),
                               "kind": "macro", "name": match[1]})
        if not unused_macros:
            break
        updated = prune_native.erase(updated, unused_macros)
    remaining = prune_native.mask_rust(updated)
    trailing_imports = []
    for match in re.finditer(r"(?m)^[ \t]*use\s+([^;{}\n]+);", remaining):
        source_path = match[1].strip()
        if source_path not in (
            "crate::call::Callee", "super::Callee", "ssx3_ee as ee", "super::ee",
        ):
            continue
        name = "ee" if source_path.endswith((" as ee", "::ee")) else "Callee"
        outside = remaining[:match.start()] + remaining[match.end():]
        if not re.search(rf"\b{name}\b", outside):
            begin = prune_native.attached_start(updated, match.start(), remaining)
            trailing_imports.append((begin, match.end()))
            report.append({"file": str(path.relative_to(root)), "kind": "import",
                           "name": source_path, "reason": "unreferenced module/type"})
    updated = prune_native.erase(updated, trailing_imports)
    if updated != original:
        changes[path] = (original, updated)

summary = {
    "source": str(source),
    "source_sha256": hashlib.sha256(text.encode()).hexdigest(),
    "items": report,
    "manual": manual,
    "changed": [str(path.relative_to(root)) for path in changes],
}
name = source.stem + "-cleanup"
plan = out / (name + ".json")
if write:
    print("manual items left:", len(manual))
    assert json.loads(plan.read_text()) == summary, "Review the exact dry run first"
    backup = out / (name + "-before")
    assert not backup.exists(), backup
    for path, (original, updated) in changes.items():
        copied = backup / path.relative_to(root)
        copied.parent.mkdir(parents=True, exist_ok=True)
        copied.write_text(original)
        path.write_text(updated)
else:
    plan.write_text(json.dumps(summary, indent=2) + "\n")
print("Items:", dict(collections.Counter(item["kind"] for item in report)),
      "files:", len(changes), "manual:", manual)
