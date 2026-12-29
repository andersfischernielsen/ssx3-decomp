#!/usr/bin/env python3
"""Recorded outcomes of the differential tests (docs/porting/oracle-vectors.md).

  vectors.py stats [CRATE...]
      Tests and outcomes per crate.
  vectors.py replay [CRATE...] [--shard K/N] [--logs DIR] [--timeout SECONDS] [--prune]
      Build every game crate's lib tests once (game profile) and run every test in its own
      process (tests share global state, such as the port slots, so a test's outcome must not
      depend on what runs beside it), all crates' tests in one parallel pool (the long ones in
      tools/vectors-slow.tsv first). Exits nonzero when a test fails. A test still running
      after --timeout seconds (default 600) is stopped and fails. Prints the slowest tests;
      every test's time is in DIR/durations.tsv. Lists the recorded entries of tests that no
      longer exist; --prune deletes them from vectors.bin.
      --shard K/N runs the K-th of N groups of crates (1-based), balanced by each crate's
      build and test time (tools/vectors-slow.tsv): CI's matrix jobs. This is what CI runs.

  vectors.py rekey [CRATE...]
      After a replay with SSX3_VECTORS_REKEY=<the old signatures.tsv> (which checks every
      recorded digest by the old signatures and writes the new one to target/vectors-rekey/),
      write the new digests into each crate's vectors.bin. Fails on a test whose re-keyed
      digests do not cover every recorded one.
  vectors.py rename MAP
      Move recorded outcomes to new test names (a test moved to another module or crate keeps
      its digests): MAP has one tab-separated line per test, `old_crate old_test new_crate
      new_test`. Renames the entries of vectors.bin, vectors-pending.txt and
      tools/vectors-slow.tsv; fails on a test with no entry or a name already taken.
The outcomes were recorded against the generated code for the last time at the tag
`oracle-final`; they are the only oracle now and can no longer be recorded.

The format (crates/ssx3-game-base/src/difftest/vectors.rs, `load`): the magic
SSX3VEC1, then per test, sorted by name, a u16 name length, the name, a u32 count and
that many u32 digests, little-endian.
"""

import concurrent.futures
import json
import os
import re
import struct
import subprocess
import sys
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
# Tests that run long (seconds, then "crate test"): started first, so they do not end a run on
# their own. Refresh from a run's `durations.tsv`.
SLOW = ROOT / "tools" / "vectors-slow.tsv"
# For --shard: what building a crate's test binary costs on a CI runner per MB of its source
# (fitted to CI runs: about 0.36 s per thousand lines), and the runner's cores (GitHub's public
# ubuntu-latest).
BUILD_SECONDS_PER_MB = 10
RUNNER_CORES = 4
MAGIC = b"SSX3VEC1"


def entries(b: bytes, p: int = 0):
    while p < len(b):
        (n,) = struct.unpack_from("<H", b, p)
        p += 2
        name = b[p : p + n].decode()
        p += n
        (count,) = struct.unpack_from("<I", b, p)
        p += 4
        digests = b[p : p + 4 * count]
        p += 4 * count
        yield name, digests


def read_pack(path: Path) -> dict:
    if not path.exists():
        return {}
    b = path.read_bytes()
    if b[:8] != MAGIC:
        sys.exit(f"{path}: not a vectors file")
    return dict(entries(b, 8))


def write_pack(path: Path, tests: dict) -> None:
    out = bytearray(MAGIC)
    for name in sorted(tests):
        raw = name.encode()
        d = tests[name]
        out += struct.pack("<H", len(raw)) + raw + struct.pack("<I", len(d) // 4) + d
    path.write_bytes(bytes(out))


def stats(crates: list) -> None:
    paths = [ROOT / "crates" / c / "vectors.bin" for c in crates] or sorted(
        (ROOT / "crates").glob("*/vectors.bin")
    )
    total = 0
    for p in paths:
        t = read_pack(p)
        n = sum(len(d) // 4 for d in t.values())
        total += p.stat().st_size if p.exists() else 0
        print(f"{p.parent.name:28} {len(t):6} tests {n:9} outcomes {p.stat().st_size if p.exists() else 0:10} bytes")
    print(f"total {total} bytes")


def game_crates() -> list:
    return sorted(
        p.name for p in (ROOT / "crates").iterdir()
        if p.name == "ssx3-game" or p.name.startswith("ssx3-game-")
    )


def source_mb(krate: str) -> float:
    return sum(f.stat().st_size for f in (ROOT / "crates" / krate / "src").rglob("*.rs")) / 1e6


def shard(crates: list, k: int, n: int) -> list:
    """The k-th (1-based) of n groups of `crates`, balanced by an estimate of each crate's cost
    on a CI runner (largest first, each to the cheapest group): building its test binary (its
    source size, `BUILD_SECONDS_PER_MB`) and its tests over the runner's cores (the `crate *`
    totals of `SLOW`; a crate without one counts as the median)."""
    totals = {name[:-2]: secs for name, secs in read_slow().items() if name.endswith(" *")}
    known = sorted(totals.get(c, 0) for c in crates if c in totals) or [0]
    median = known[len(known) // 2]
    cost = {
        c: source_mb(c) * BUILD_SECONDS_PER_MB + totals.get(c, median) / RUNNER_CORES for c in crates
    }
    groups = [[] for _ in range(n)]
    load = [0.0] * n
    for c in sorted(crates, key=lambda c: (-cost[c], c)):
        i = load.index(min(load))
        groups[i].append(c)
        load[i] += cost[c]
    return sorted(groups[k - 1])


def build(crates: list) -> dict:
    """Build the crates' lib test binaries; {crate: executable}."""
    cmd = ["cargo", "test", "--locked", "--profile", "game", "--lib", "--no-run",
           "--message-format=json-render-diagnostics"]
    for c in crates:
        cmd += ["-p", c]
    out = subprocess.run(cmd, cwd=ROOT, stdout=subprocess.PIPE, text=True)
    if out.returncode != 0:
        sys.exit("the test build failed")
    exes = {}
    for line in out.stdout.splitlines():
        if not line.startswith("{"):
            continue
        m = json.loads(line)
        if (m.get("reason") == "compiler-artifact" and m.get("executable")
                and m["profile"]["test"] and m["target"]["kind"] == ["lib"]):
            exes[m["target"]["name"].replace("_", "-")] = m["executable"]
    return exes


def run_one(exe: str, name: str, cwd: Path, env: dict, timeout: int):
    """One test in its own process (no other test shares its globals); (status, output,
    seconds)."""
    t0 = time.monotonic()
    try:
        p = subprocess.run([exe, "--exact", name, "--test-threads=1"], cwd=cwd, env=env,
                           stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=timeout)
    except subprocess.TimeoutExpired as e:
        out = (e.stdout or b"").decode(errors="replace")
        return f"stopped after {timeout} s", out, time.monotonic() - t0
    out = p.stdout.decode(errors="replace")
    return ("ok" if p.returncode == 0 else "FAILED"), out, time.monotonic() - t0


def list_tests(exe: str, cwd: Path, env: dict) -> list:
    listed = subprocess.run([exe, "--list", "--format", "terse"], cwd=cwd, env=env,
                            stdout=subprocess.PIPE, text=True, check=True).stdout
    return [l[: -len(": test")] for l in listed.splitlines() if l.endswith(": test")]


def run(crates: list, logs: Path, timeout: int, prune: bool) -> None:
    """Every test of `crates`, each in its own process, all in one pool: the slow tests named in
    `SLOW` first, then crate by crate."""
    crates = crates or game_crates()
    logs.mkdir(parents=True, exist_ok=True)
    exes = build(crates)
    slow = read_slow()
    plan = []  # (crate, test, cwd, env)
    listed_by = {}
    for krate in crates:
        if krate not in exes:
            sys.exit(f"{krate}: no lib test binary was built")
        cwd = ROOT / "crates" / krate
        env = dict(os.environ, CARGO_MANIFEST_DIR=str(cwd))
        listed_by[krate] = list_tests(exes[krate], cwd, env)
        plan += [(krate, t, cwd, env) for t in listed_by[krate]]
    plan.sort(key=lambda j: -slow.get(f"{j[0]} {j[1]}", 0))
    results = {}
    with concurrent.futures.ThreadPoolExecutor(os.cpu_count() or 4) as pool:
        jobs = {pool.submit(run_one, exes[k], t, cwd, env, timeout): (k, t)
                for k, t, cwd, env in plan}
        for job in concurrent.futures.as_completed(jobs):
            results[jobs[job]] = job.result()
    bad = 0
    for krate in crates:
        mine = {t: r for (k, t), r in results.items() if k == krate}
        failed = {t: f"{st}\n{out}" for t, (st, out, _) in mine.items() if st != "ok"}
        with open(logs / f"{krate}.log", "w") as f:
            f.write(f"{len(mine)} run, {len(failed)} failed\n")
            for name in sorted(failed):
                f.write(f"\n==== {name}: {failed[name]}\n")
        print(f"{krate}: {len(mine)} run, {len(failed)} failed", flush=True)
        for t in sorted(failed):
            print(f"  FAILED {t}")
            print("    " + failed[t].strip()[-3000:].replace("\n", "\n    "))
        dest = ROOT / "crates" / krate / "vectors.bin"
        recorded = read_pack(dest)
        orphans = sorted(set(recorded) - set(listed_by[krate]))
        for t in orphans:
            print(f"  recorded but gone: {t}")
        if prune and orphans:
            write_pack(dest, {t: d for t, d in recorded.items() if t not in orphans})
        bad += len(failed)
    times = sorted(((r[2], k, t) for (k, t), r in results.items()), reverse=True)
    with open(logs / "durations.tsv", "w") as f:
        f.writelines(f"{s:.2f}\t{k} {t}\n" for s, k, t in times)
    print(f"slowest of {len(times)} tests ({sum(s for s, _, _ in times):.0f} s in all):")
    for s, k, t in times[:15]:
        print(f"  {s:7.1f} s  {k} {t}")
    if bad:
        sys.exit(f"{bad} tests failed (logs in {logs})")


def read_slow() -> dict:
    """`SLOW`: tests that take long enough to start first ({"crate test": seconds}), and each
    crate's total ({"crate *": seconds})."""
    if not SLOW.exists():
        return {}
    out = {}
    for line in SLOW.read_text().splitlines():
        if line.strip() and not line.startswith("#"):
            secs, name = line.split("\t", 1)
            out[name.strip()] = float(secs)
    return out


def rename(map_file: Path) -> None:
    moves = []
    for line in map_file.read_text().splitlines():
        if line.strip() and not line.startswith("#"):
            oc, ot, nc, nt = line.split("\t")
            moves.append((oc, ot, nc, nt))
    packs = {}

    def pack(krate: str) -> dict:
        if krate not in packs:
            packs[krate] = read_pack(ROOT / "crates" / krate / "vectors.bin")
        return packs[krate]

    pending = {}

    def pend(krate: str) -> list:
        if krate not in pending:
            f = ROOT / "crates" / krate / "vectors-pending.txt"
            pending[krate] = f.read_text().splitlines() if f.exists() else None
        return pending[krate]

    moved = 0
    for oc, ot, nc, nt in moves:
        src, dst = pack(oc), pack(nc)
        p = pend(oc)
        if ot in src:
            if nt in dst:
                sys.exit(f"{nc} {nt}: already recorded")
            dst[nt] = src.pop(ot)
            moved += 1
        elif p is not None and ot in p:
            p.remove(ot)
            q = pend(nc)
            pending[nc] = (q or []) + [nt]
        else:
            sys.exit(f"{oc} {ot}: no recorded outcome and not pending")
    for krate, tests in packs.items():
        write_pack(ROOT / "crates" / krate / "vectors.bin", tests)
    for krate, lines in pending.items():
        if lines is not None:
            f = ROOT / "crates" / krate / "vectors-pending.txt"
            f.write_text("".join(f"{x}\n" for x in sorted(set(lines))))
    if SLOW.exists():
        names = {f"{oc} {ot}": f"{nc} {nt}" for oc, ot, nc, nt in moves}
        out = []
        for line in SLOW.read_text().splitlines():
            if line.strip() and not line.startswith("#"):
                secs, name = line.split("\t", 1)
                line = f"{secs}\t{names.get(name.strip(), name.strip())}"
            out.append(line)
        SLOW.write_text("".join(f"{x}\n" for x in out))
    print(f"{moved} recorded tests renamed, {len(moves) - moved} pending")


def rekey(crates: list) -> None:
    src = ROOT / "target" / "vectors-rekey"
    crates = crates or sorted(p.name for p in src.iterdir() if p.is_dir())
    changed = 0
    for krate in crates:
        new = {}
        for f in (src / krate).iterdir():
            for line in f.read_text().splitlines():
                i, v = line.split("\t")
                new.setdefault(f.name, {})[int(i)] = int(v, 16)
        dest = ROOT / "crates" / krate / "vectors.bin"
        tests = read_pack(dest)
        for test, by_index in new.items():
            old = tests.get(test)
            if old is None:
                sys.exit(f"{krate} {test}: re-keyed but not recorded")
            n = len(old) // 4
            if sorted(by_index) != list(range(n)):
                sys.exit(f"{krate} {test}: {len(by_index)} re-keyed digests for {n} recorded")
            d = b"".join(struct.pack("<I", by_index[i]) for i in range(n))
            if d != old:
                changed += 1
            tests[test] = d
        write_pack(dest, tests)
        print(f"{krate}: {len(new)} tests re-keyed")
    print(f"{changed} tests changed")


def main() -> None:
    args = sys.argv[1:]
    if args[:1] == ["rekey"]:
        return rekey(args[1:])
    if args[:1] == ["rename"] and len(args) == 2:
        return rename(Path(args[1]))
    if not args or args[0] not in ("stats", "replay"):
        sys.exit(__doc__)
    rest = []
    opts = {}
    it = iter(args[1:])
    for a in it:
        if a in ("--logs", "--timeout", "--shard"):
            opts[a] = next(it)
        elif a.startswith("--"):
            opts[a] = True
        else:
            rest.append(a)
    if args[0] == "replay":
        if "--shard" in opts:
            k, n = map(int, opts["--shard"].split("/"))
            rest = shard(rest or game_crates(), k, n)
            print(f"shard {k}/{n}: {' '.join(rest)}", flush=True)
        logs = Path(opts.get("--logs", ROOT / "target" / "vectors-replay-logs"))
        run(rest, logs, int(opts.get("--timeout", 600)), "--prune" in opts)
    else:
        stats(rest)


if __name__ == "__main__":
    main()
