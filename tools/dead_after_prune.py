#!/usr/bin/env python3
"""dead_after_prune.py CRATE [--write]: remove what a prune left unused in CRATE.

Checks the crate three ways (library, default tests, reference tests) and reads the
`dead_code` and `unused_imports` warnings:

- unused in both test builds: the constant, static or function is deleted (with its doc comment
  and attributes), but only once no `use` statement names it any more (the import goes first,
  in an earlier round); the import is removed as rustc suggests;
- unused in the library only: it gets `#[cfg(test)]`;
- unused in the library and the default tests: `#[cfg(all(test, feature = "ee-reference"))]`.

Repeats until nothing changes (a deletion can leave its helpers unused). Other dead items
(structs, fields, variants) are listed for a hand edit. Dry-run by default.
"""

import argparse
import json
import re
import subprocess
from collections import defaultdict
from pathlib import Path

from prune_native import mask_rust

ITEM = re.compile(r"\b(const|static|fn)\b")
REF_FEATURE = "ee-reference"


def warnings(crate, mode):
    # `check --lib --tests` would also check the plain library and report its warnings with the
    # test ones: build the test harness alone instead.
    if mode == "lib":
        cmd = ["cargo", "check", "--profile", "game", "-p", crate, "--lib"]
    else:
        cmd = ["cargo", "test", "--no-run", "--profile", "game", "-p", crate, "--lib"]
        if mode == "ref":
            cmd += ["--features", f"{crate}/{REF_FEATURE}"]
    cmd.append("--message-format=json")
    out = subprocess.run(cmd, capture_output=True, text=True).stdout
    found = []
    for line in out.splitlines():
        try:
            msg = json.loads(line)
        except json.JSONDecodeError:
            continue
        if msg.get("reason") != "compiler-message":
            continue
        m = msg["message"]
        code = (m.get("code") or {}).get("code")
        if code in ("dead_code", "unused_imports"):
            found.append(m)
    return found


USE = re.compile(r"^\s*(?:pub(?:\([^)]*\))?\s+)?use\s+([^;]+);", re.M)


def imported_names(crate):
    """Every name a `use` statement in the crate's sources imports (the last path segment, the
    original name before any `as`)."""
    root = Path("crates") / crate / "src"
    names = set()
    for f in root.rglob("*.rs"):
        for m in USE.finditer(f.read_text()):
            for w in re.findall(r"(\w+)(?:\s+as\s+\w+)?\s*(?=[,}]|$)", m.group(1).strip()):
                names.add(w)
    return names


def key(span):
    return (span["file_name"], span["byte_start"])


def item_range(text, mask, name_at):
    """(start, end) of the const/static/fn whose name starts at `name_at`, with its docs."""
    line_start = text.rfind("\n", 0, name_at) + 1
    head = mask[line_start:name_at]
    kind = ITEM.findall(head)
    if not kind:
        return None
    kind = kind[-1]
    # Preceding doc comments and attributes.
    start = line_start
    while start > 0:
        prev = text.rfind("\n", 0, start - 1) + 1
        s = text[prev:start].strip()
        if s.startswith("///") or (s.startswith("#[") and s.endswith("]")):
            start = prev
        else:
            break
    depth, i = 0, name_at
    if kind == "fn":
        while i < len(mask):
            ch = mask[i]
            if ch in "([":
                depth += 1
            elif ch in ")]":
                depth -= 1
            elif ch == "{" and depth == 0:
                break
            elif ch == ";" and depth == 0:  # a declaration without a body
                return start, i + 1
            i += 1
        depth = 0
        while i < len(mask):
            if mask[i] == "{":
                depth += 1
            elif mask[i] == "}":
                depth -= 1
                if depth == 0:
                    break
            i += 1
    else:
        while i < len(mask):
            ch = mask[i]
            if ch in "([{":
                depth += 1
            elif ch in ")]}":
                depth -= 1
            elif ch == ";" and depth == 0:
                break
            i += 1
    end = i + 1
    if text.startswith("\n", end):
        end += 1
    return start, end


INVOCATION = re.compile(r"(?m)^([ \t]*)(\w+)!\s*[({]")


def invocation_range(text, mask, name_at):
    """(start, end) of the statement-level macro invocation `m!(name, ...);` whose first argument
    is the name at `name_at` (a fake, a test or a static the macro generates), or None."""
    for m in INVOCATION.finditer(mask, 0, name_at):
        last = m
    else:
        last = locals().get("last")
    if last is None or last.group(2) == "macro_rules":
        return None
    open_at = last.end() - 1
    first = re.match(r"\s*(\w+)", mask[open_at + 1:])
    if first is None or open_at + 1 + first.start(1) != name_at:
        return None
    depth, i = 0, open_at
    while i < len(mask):
        if mask[i] in "([{":
            depth += 1
        elif mask[i] in ")]}":
            depth -= 1
            if depth == 0:
                break
        i += 1
    end = i + 1
    if mask.startswith(";", end):
        end += 1
    if text.startswith("\n", end):
        end += 1
    start = last.start()
    # Preceding doc comments and attributes.
    while start > 0:
        prev = text.rfind("\n", 0, start - 1) + 1
        t = text[prev:start].strip()
        if t.startswith("///") or t.startswith("//") or (t.startswith("#[") and t.endswith("]")):
            start = prev
        else:
            break
    return start, end


def unused_macros(root):
    """(file, start, end) of every `macro_rules!` in the crate that nothing invokes any more."""
    files = {f: f.read_text() for f in root.rglob("*.rs")}
    masks = {f: mask_rust(t) for f, t in files.items()}
    out = []
    for f, mask in masks.items():
        for m in re.finditer(r"(?m)^([ \t]*)macro_rules!\s*(\w+)\s*\{", mask):
            name = m.group(2)
            used = any(re.search(rf"(?<![\w:]){name}!", re.sub(rf"macro_rules!\s*{name}\b", "", t))
                       for t in masks.values())
            if used:
                continue
            depth, i = 0, m.end() - 1
            while i < len(mask):
                if mask[i] == "{":
                    depth += 1
                elif mask[i] == "}":
                    depth -= 1
                    if depth == 0:
                        break
                i += 1
            start, end = m.start(), i + 1
            text = files[f]
            while start > 0:
                prev = text.rfind("\n", 0, start - 1) + 1
                t = text[prev:start].strip()
                if t.startswith("///") or (t.startswith("#[") and t.endswith("]")):
                    start = prev
                else:
                    break
            if text.startswith("\n", end):
                end += 1
            out.append((str(f), start, end))
    return out


def main():
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("crate")
    ap.add_argument("--write", action="store_true")
    ap.add_argument("--keep-broken", action="store_true",
                    help="keep a round that breaks the build through another file, for a hand fix")
    args = ap.parse_args()
    skipped = set()
    for round_ in range(20):
        found = {mode: warnings(args.crate, mode) for mode in ("lib", "test", "ref")}
        unused = {mode: {key(s) for m in ms for s in m["spans"] if s["is_primary"]}
                  for mode, ms in found.items()}
        edits = defaultdict(list)  # file -> [(start, end, replacement)]
        imported = imported_names(args.crate)
        manual = set()
        held = defaultdict(list)  # file -> ranges of unused items kept back (still imported)
        item_names = {}  # (file, start) -> item name of a deletion
        # Deletions come from the reference test build, which compiles the most code (an item
        # whose only users are dead test fixtures is reported there too); the library's own
        # warnings that the test builds do not share get a test-only `cfg`.
        seen = set()
        for m in found["ref"] + found["lib"]:
            for s in (s for s in m["spans"] if s["is_primary"]):
                k = key(s)
                if k in seen:
                    continue
                seen.add(k)
                in_ref = k in unused["ref"]
                in_test = k in unused["test"]
                if m["code"]["code"] == "unused_imports":
                    # The suggestion removes every name the message lists: only when each of them
                    # is unused in the test builds too.
                    names = [key(x) for x in m["spans"] if x["is_primary"]]
                    if not all(n in unused["ref"] and n in unused["test"] for n in names):
                        if not (in_test and in_ref):
                            continue
                        manual.add((s["file_name"], s["line_start"], m["message"] + " (partly test-used)"))
                        continue
                    if k != names[0]:
                        continue
                    for child in m.get("children", []):
                        for cs in child.get("spans", []):
                            if cs.get("suggested_replacement") is not None:
                                edits[cs["file_name"]].append(
                                    (cs["byte_start"], cs["byte_end"], cs["suggested_replacement"]))
                    continue
                if not re.search(r"^(constant|static|function|associated function|constants|functions)",
                                 m["message"]):
                    manual.add((s["file_name"], s["line_start"], m["message"]))
                    continue
                path = Path(s["file_name"])
                text = path.read_text()
                mask = mask_rust(text)
                r = item_range(text, mask, s["byte_start"])
                if r is None and in_test and in_ref:
                    # Generated by a macro invocation that names it first: drop the invocation.
                    r = invocation_range(text, mask, s["byte_start"])
                    if r is not None:
                        edits[s["file_name"]].append((r[0], r[1], ""))
                        continue
                if r is None:
                    manual.add((s["file_name"], s["line_start"], m["message"]))
                    continue
                if in_test and in_ref:
                    # Not while an import still names it: the import goes first (it is reported
                    # unused too), the item in a later round.
                    name = s["file_name"], text[s["byte_start"]:s["byte_end"]]
                    if name[1] in imported:
                        held[s["file_name"]].append(r)
                        continue
                    edits[s["file_name"]].append((r[0], r[1], ""))
                    item_names[s["file_name"], r[0]] = name[1]
                else:
                    cfg = "#[cfg(test)]" if not in_test else f'#[cfg(all(test, feature = "{REF_FEATURE}"))]'
                    line_start = text.rfind("\n", 0, s["byte_start"]) + 1
                    if text[r[0]:line_start].find("#[cfg(") >= 0:
                        manual.add((s["file_name"], s["line_start"], m["message"] + " (already cfg)"))
                        continue
                    indent = re.match(r"[ \t]*", text[line_start:]).group(0)
                    edits[s["file_name"]].append((line_start, line_start, f"{indent}{cfg}\n"))
        # An item kept back keeps what it names: drop the deletion of any name a held item uses.
        for f, rs in held.items():
            text = Path(f).read_text()
            used = "\n".join(text[a:b] for a, b in rs)
            edits[f] = [e for e in edits[f]
                        if not (item_names.get((f, e[0])) and re.search(rf"\b{re.escape(item_names[f, e[0]])}\b", used))]
        if not any(edits.values()):
            for f, start, end in unused_macros(Path("crates") / args.crate / "src"):
                edits[f].append((start, end, ""))
        for f in skipped:
            edits.pop(f, None)
        n = sum(len(v) for v in edits.values())
        print(f"round {round_}: {n} edits in {len(edits)} files, {len(manual)} by hand")
        for f, line, msg in sorted(manual):
            print(f"HAND\t{f}:{line}\t{msg}")
        if not n or not args.write:
            break
        before = {f: Path(f).read_text() for f in edits}
        for f, es in edits.items():
            path = Path(f)
            text = path.read_text()
            # Apply back to front; drop overlaps (an import list edited twice, nested items).
            last = len(text) + 1
            for start, end, rep in sorted(set(es), key=lambda e: (e[0], e[1]), reverse=True):
                if end > last:
                    continue
                text = text[:start] + rep + text[end:]
                last = start
            path.write_text(text)
        # A deletion rustc's warnings cannot see through (a name a macro builds, an item a
        # sibling module reaches by path) breaks a build: put those files back as they were.
        # rustc reports errors in stages (parse, then resolution, then types): put the broken
        # files back until the build is clean or no edited file is left to blame.
        broken = broken_files(args.crate)
        while (blame := (broken | definers({n[5:] for n in broken if n.startswith("name:")}, before))
               & set(before) - skipped):
            for f in sorted(blame):
                Path(f).write_text(before[f])
                skipped.add(f)
                print(f"REVERTED\t{f} (left for a hand edit)")
            broken = broken_files(args.crate)
        broken = {f for f in broken if not f.startswith("name:")}
        if broken:
            if args.keep_broken:
                raise SystemExit("a round broke the build through another file; kept for a hand fix")
            # The break comes from a deletion in another file: undo the whole round and stop.
            for f, text in before.items():
                Path(f).write_text(text)
            raise SystemExit("a round broke the build through another file; reverted the round")


def broken_files(crate):
    """The files with compile errors in either test build (which also compile the library)."""
    files = set()
    for mode in ("test", "ref"):
        cmd = ["cargo", "test", "--no-run", "--profile", "game", "-p", crate, "--lib",
               "--message-format=json"]
        if mode == "ref":
            cmd[-1:-1] = ["--features", f"{crate}/{REF_FEATURE}"]
        out = subprocess.run(cmd, capture_output=True, text=True).stdout
        for line in out.splitlines():
            try:
                msg = json.loads(line)
            except json.JSONDecodeError:
                continue
            m = msg.get("message") if msg.get("reason") == "compiler-message" else None
            if m and m.get("level") == "error":
                files |= {s["file_name"] for s in m["spans"] if s["is_primary"]}
                # A name the error cannot find: blame the file that defined it.
                files |= {f"name:{n}" for n in re.findall(r"`(?:[\w:]*::)?(\w+)`", m["message"])}
    return files


def definers(names, before):
    """The edited files whose earlier text defined one of `names` and whose text no longer does."""
    found = set()
    for f, text in before.items():
        now = Path(f).read_text()
        for n in names:
            item = re.compile(rf"\b(?:fn|const|static|struct|enum|type|macro_rules!)\s+{re.escape(n)}\b")
            if item.search(text) and not item.search(now):
                found.add(f)
    return found


if __name__ == "__main__":
    main()
