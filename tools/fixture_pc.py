#!/usr/bin/env python3
"""Check that a boundary fixture's `pc` is the address of the function its test runs.

    python3 tools/fixture_pc.py [-v]    # -v: also list the tests it cannot read

The harness looks up by the `pc` what the function returns (`difftest/results.tsv`). At run time
it only sees that some function is there: the old side is a wrapper in most tests, and the linker
merges functions with the same code. So this reads the sources: the function that the `pc` is in,
which a test, or a function of its file that it names, sets, against the `f_<address>__generated`
that it names.
"""
import bisect
import glob
import os
import re
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
BODY = re.compile(r"\bf_([0-9a-f]{8})(?:__generated|\()")
NOISE = re.compile(r'//[^\n]*|"(?:\\.|[^"\\\n])*"|\'(?:\\.|[^\'\\])\'')
TEST = re.compile(r"#\[test\]\s*(?:#\[[^\]]*\]\s*)*$")
FN = re.compile(r"\bfn (\w+)\s*(?:<[^>(]*>)?\(")
MACRO = re.compile(r"\b(\w+)!\s*[({]\s*(\w+)\s*,")
MACRO_RULES = re.compile(r"\bmacro_rules! (\w+)")
HARNESS = re.compile(r"\bboundary\w*\(")
CALL = re.compile(r"\b(\w+)\(")
WORD = re.compile(r"\b[A-Za-z_]\w*\b")
HEX = re.compile(r"0x[0-9a-f_]+")
SPANS = sorted(
    (int(line.split("\t")[1], 16), int(line.split("\t")[2], 16))
    for line in open(os.path.join(ROOT, "generated", "ee-symbols.tsv"))
    if re.match(r"\w+\t[0-9a-f]{8}\t[0-9a-f]{8}\t", line)
)
# Functions that a test runs through their real caller: the queries of BELibrary_GetInterface.
THROUGH = {"0014dd58": {"001530e0", "00156390", "001565c8"}}
SET_PC = re.compile(r"\b(?:c|cpu)\.pc = ([\w]+)(?: as u32)?;")


def block(text, start):
    """The text from `start` to the end of the first bracket that opens after it."""
    at = re.compile(r"[({]").search(text, start).start()
    pair, depth = {"(": "()", "{": "{}"}[text[at]], 0
    for m in re.compile("[" + re.escape(pair) + "]").finditer(text, at):
        depth += 1 if m[0] == pair[0] else -1
        if depth == 0:
            return text[start:m.end()]
    return text[start:]


def arguments(call):
    """The arguments of a call or a parameter list, up to its closing bracket."""
    depth, args = 0, [""]
    for ch in call[call.index("("):]:
        depth += (ch in "([{") - (ch in ")]}")
        if depth == 0:
            break
        if ch == "," and depth == 1:
            args.append("")
        elif depth > 1 or ch != "(":
            args[-1] += ch
    return [a.strip() for a in args]


def naming_macros(text):
    """The macros that `text` defines, and whether each writes a function with its first argument
    as the name."""
    found = {}
    for m in MACRO_RULES.finditer(text):
        body = block(text, m.start())
        names = re.findall(r"[({]\s*(?:\$\(\s*)?\$(\w+):ident", body)
        found[m[1]] = found.get(m[1], False) or any(f"fn ${name}" in body for name in names[:1])
    return found


class File:
    """One source file: its functions, what they run and which `pc` they set."""

    def __init__(self, text, macros):
        """`macros`: the [`naming_macros`] of all files; the file's own go first."""
        self.text = NOISE.sub(lambda m: " " * len(m[0]), text)
        self.runs, self.sets, self.setters, self.tests = {}, {}, {}, []
        functions = []
        for m in FN.finditer(self.text):
            params, body = arguments(self.text[m.start():]), block(self.text, self.body_at(m))
            self.runs.setdefault(m[1], set()).update(BODY.findall(body))
            names = [p.split(":")[0].replace("mut ", "").strip() for p in params]
            functions.append((m[1], names, body))
            for value in SET_PC.findall(body):
                if value in names:
                    self.setters[m[1]] = names.index(value)
            self.sets.setdefault(m[1], []).append(body)
            if TEST.search(self.text[max(0, m.start() - 200):m.start()]):
                self.tests.append((m[1], m.start(), body))
        for _ in range(3):  # a function that hands its argument on to a setter is one too
            for name, names, body in functions:
                for value in self.handed(body):
                    if value in names:
                        self.setters.setdefault(name, names.index(value))
        macros = {**macros, **naming_macros(self.text)}
        for m in MACRO.finditer(self.text):  # wrappers and tests that a macro writes
            if not macros.get(m[1]):
                continue
            body = block(self.text, m.start())
            self.runs.setdefault(m[2], set()).update(BODY.findall(body))
            if BODY.search(body) and self.pcs(body):
                self.tests.append((m[2], m.start(), body))

    def body_at(self, m):
        return m.start() + len(m[0]) - 1 + self.text[m.end() - 1:].index("{")

    def address(self, value, body):
        """The function that a literal or a constant (of `body`, or else of the file) is in."""
        for text in (body, self.text):
            values = set(re.findall(rf"\bconst {value}: u32 = (0x[0-9a-f_]+);", text))
            if len(values) == 1:
                value = values.pop()
        if not HEX.fullmatch(value):
            return set()
        pc = int(value.replace("_", ""), 16)
        start, end = SPANS[bisect.bisect(SPANS, (pc, 1 << 32)) - 1]
        return {f"{start:08x}"} if start <= pc < end else set()

    def old_side(self, body):
        """The generated bodies that the wrapper handed first to the harness in `body` runs."""
        olds = (arguments(body[m.start():])[0] for m in HARNESS.finditer(body))
        return set().union(*(self.runs.get(old, ()) for old in olds))

    def handed(self, body):
        """The arguments that `body` calls setters with."""
        for m in CALL.finditer(body):
            index = self.setters.get(m[1])
            if index is not None and not body[:m.start()].endswith("fn "):
                args = arguments(body[m.start():])
                if index < len(args):
                    yield re.sub(r"\W.*", "", args[index])

    def pcs(self, body):
        """The functions that `body` sets the `pc` to, itself or through a setter."""
        values = {*SET_PC.findall(body), *self.handed(body)}
        return set().union(*(self.address(v, body) for v in values))

    def check(self):
        for name, at, body in self.tests:
            used = set(WORD.findall(body)) - {name}
            if not any("boundary" in b for b in [body, *(b for u in used for b in self.sets.get(u, ()))]):
                continue
            ran = set(BODY.findall(body)) | self.old_side(body)
            ran = ran or set().union(*(self.runs.get(u, ()) for u in used))
            ran |= set().union(*(THROUGH.get(f, ()) for f in ran))
            pcs = self.pcs(body) or set().union(*(self.pcs(b) for u in used for b in self.sets.get(u, ())))
            yield name, self.text.count("\n", 0, at) + 1, pcs, ran


def main():
    wrong = read = unread = 0
    paths = sorted(glob.glob(os.path.join(ROOT, "crates", "*", "src", "**", "*.rs"), recursive=True))
    texts = {path: open(path).read() for path in paths}
    macros = {}
    for text in texts.values():
        macros.update({name: names or macros.get(name, False) for name, names in naming_macros(text).items()})
    for path, text in texts.items():
        if "boundary" not in text:
            continue
        for name, line, pcs, ran in File(text, macros).check():
            at = f"{os.path.relpath(path, ROOT)}:{line} {name}"
            if not pcs or not ran:
                unread += 1
                if "-v" in sys.argv:
                    print(f"not read: {at}")
            elif pcs <= ran:
                read += 1
            else:
                wrong += 1
                print(f"{at}: the `pc` {' '.join(sorted(pcs - ran))} is not in a function it runs")
    print(f"{read} tests read, {wrong} wrong, {unread} not read")
    return bool(wrong)


if __name__ == "__main__":
    sys.exit(main())
