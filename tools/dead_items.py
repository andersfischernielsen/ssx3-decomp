#!/usr/bin/env python3
"""dead_items.py LOG [--write]: delete the dead items a `cargo ... --message-format=short` log reports.

Handles what the prune leaves behind in old units: unused single-line imports, dead constants,
statics, functions, enums and structs (with their doc comments and attributes), and dead rows of
fixture macros (`(name, 0x..., ...),`, one line or split by rustfmt). Items it cannot place are
listed. Rebuild after `--write`; a file that then fails goes back to its earlier text by hand.
"""

import collections
import re
import sys
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
from prune_native import close_delimiter, mask_rust  # noqa: E402

WARN = re.compile(r"^([^:\s]+\.rs):(\d+):(\d+): warning: (?:(constant|function|static|enum|struct) "
                  r"`(\w+)` is never (?:used|constructed)|unused import: `([^`]+)`|unused macro definition: `(\w+)`)")


def line_starts(text):
    starts = [0]
    for i, ch in enumerate(text):
        if ch == "\n":
            starts.append(i + 1)
    return starts


def leading_attrs(text, start):
    """Move `start` (a line start) up over the doc comments and attributes attached to it."""
    while start > 0:
        prev = text.rfind("\n", 0, start - 1) + 1
        line = text[prev:start].strip()
        if line.startswith("///") or line.startswith("#["):
            start = prev
        else:
            break
    return start


def item_span(text, mask, pos):
    """The span of the item whose name is at `pos`: from its attributes to `;` or its closing `}`."""
    start = text.rfind("\n", 0, pos) + 1
    start = leading_attrs(text, start)
    depth = 0
    i = pos
    while i < len(mask):
        ch = mask[i]
        if ch in "([":
            i = close_delimiter(mask, i)
            continue
        if ch == ";" and depth == 0:
            end = i + 1
            break
        if ch == "{":
            end = close_delimiter(mask, i)
            if text[end:end + 1] == ";":
                end += 1
            break
        i += 1
    else:
        return None
    if text[end:end + 1] == "\n":
        end += 1
    return start, end


def row_span(text, mask, pos):
    """The span of the macro tuple row `(name, ...)` around `pos`."""
    depth = 0
    i = pos - 1
    while i >= 0:
        ch = mask[i]
        if ch == ")" or ch == "]" or ch == "}":
            depth += 1
        elif ch in "([{":
            if depth == 0:
                break
            depth -= 1
        i -= 1
    if i < 0 or mask[i] != "(" or mask[i + 1:pos].strip():
        return None
    end = close_delimiter(mask, i)
    while end < len(text) and text[end] in " ,":
        end += 1
    if text[end:end + 1] == "\n":
        end += 1
    start = text.rfind("\n", 0, i) + 1
    head = text[start:i].strip()
    if re.fullmatch(r"\w+!", head):
        # A whole statement macro (`fake!(name, PREV, 0x..);`): its items die together.
        if text[end - 1:end] != "\n":
            pass
        tail = end
        while tail < len(text) and text[tail] in " ;":
            tail += 1
        if text[tail:tail + 1] == "\n":
            tail += 1
        return leading_attrs(text, start), tail
    if head:
        return None
    return start, end


def main():
    log = Path(sys.argv[1]).read_text()
    write = "--write" in sys.argv[2:]
    found = collections.defaultdict(set)
    for line in log.splitlines():
        m = WARN.match(line)
        if m:
            if m.group(7):  # a dead `macro_rules!`: delete it like an item
                found[m.group(1)].add((int(m.group(2)), int(m.group(3)), "macro", m.group(7), None))
                continue
            found[m.group(1)].add((int(m.group(2)), int(m.group(3)), m.group(4), m.group(5), m.group(6)))
    total = skipped = 0
    for f, items in sorted(found.items()):
        text = Path(f).read_text()
        mask = mask_rust(text)
        starts = line_starts(text)
        spans = []
        for ln, col, kind, name, imported in items:
            pos = starts[ln - 1] + col - 1
            span = None
            if imported:
                start = starts[ln - 1]
                end = starts[ln] if ln < len(starts) else len(text)
                if re.fullmatch(r"\s*(pub(\([\w:]+\))?\s+)?use [\w:]+(::\*)?( as \w+)?;\s*", text[start:end]):
                    span = (leading_attrs(text, start), end)  # with its `#[cfg(test)]`
            elif text[pos:pos + len(name)] == name:
                before = text[starts[ln - 1]:pos]
                line_end = starts[ln] if ln < len(starts) else len(text)
                rest = text[pos + len(name):line_end]
                if before.strip() == "" and re.fullmatch(r"\s*=[^;{}]*;\s*", rest):
                    span = (starts[ln - 1], line_end)  # `name = path / f @ 0x..;` row
                elif before.strip() in ("", "("):
                    span = row_span(text, mask, pos)
                elif re.search(r"\b(const|static|fn|enum|struct)\s+$|macro_rules!\s*$", before):
                    span = item_span(text, mask, pos)
            if span:
                spans.append(span)
            else:
                skipped += 1
                print(f"SKIP\t{f}:{ln}\t{kind or 'import'} {name or imported}")
        # Drop nested or overlapping spans (an item inside a deleted item).
        spans.sort()
        merged = []
        for s, e in spans:
            if merged and s < merged[-1][1]:
                merged[-1] = (merged[-1][0], max(e, merged[-1][1]))
            else:
                merged.append((s, e))
        for s, e in reversed(merged):
            text = text[:s] + text[e:]
        total += len(merged)
        if write:
            Path(f).write_text(text)
    print(f"{'deleted' if write else 'would delete'} {total} spans, skipped {skipped}")


if __name__ == "__main__":
    main()
