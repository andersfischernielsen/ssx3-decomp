#!/usr/bin/env python3
"""Recorded outcomes of the differential tests (docs/porting/oracle-vectors.md).

  vectors.py pack [CRATE...] [--fresh]
      Merge what a record run wrote (target/vectors/<crate>/*.bin, one file per test)
      into crates/<crate>/vectors.bin; the recorded tests replace their entries, the
      others are kept. --fresh drops every entry first (after recording a whole crate).
      Tests in the crate's vectors-pending.txt are left out (replay never checks them).
      Without CRATE: every crate with a record directory. The record files are removed.
  vectors.py stats [CRATE...]
      Tests and outcomes per crate.
  vectors.py replay [CRATE...] [--shard K/N] [--logs DIR] [--timeout SECONDS] [--update-pending]
      Build every game crate's lib tests once (game profile, no oracle: replay mode) and run
      every test in its own process (tests share global state, such as the override slots, so
      a test's outcome must not depend on what runs beside it), all crates' tests in one
      parallel pool (the long ones in tools/vectors-slow.tsv first), skipping the tests
      listed in crates/<crate>/vectors-pending.txt. Exits nonzero when a test fails. A test
      still running after --timeout seconds (default 600) is stopped and fails. Prints the
      slowest tests; every test's time is in DIR/durations.tsv.
      --shard K/N runs the K-th of N groups of crates (1-based), balanced by each crate's
      build and test time (tools/vectors-slow.tsv): CI's matrix jobs.
      --update-pending writes each crate's failed tests into its vectors-pending.txt (to
      establish the list; CI never does this). This is what CI runs.
  vectors.py record [CRATE...] [--logs DIR] [--timeout SECONDS] [--update-pending] [--pending]
      The same with the oracle (each crate's `ee-reference` feature): each test runs live
      first (old against typed, SSX3_DIFF_STRICT=args), and if that passes again with
      SSX3_VECTORS=record (the typed side alone, as a replay runs it), which writes its
      outcomes for `pack`.
      --pending runs only the crates' pending tests; with --update-pending the ones that
      recorded leave vectors-pending.txt (then `pack CRATE`, without --fresh). The logs hold
      the failures of the others. A test that runs the generated code outside the harness
      passes here but fails a replay: replay the crates afterwards and put those back.

vectors-pending.txt: the tests whose outcomes are not recorded yet because their fixture
still needs data of the real executable (or does not end on the synthetic image). Replay
skips them; fixing a fixture means recording the test and deleting its line.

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


def pack(crates: list, fresh: bool) -> None:
    rec = ROOT / "target" / "vectors"
    if not crates:
        crates = sorted(p.name for p in rec.iterdir()) if rec.exists() else []
    for krate in crates:
        src = rec / krate
        files = sorted(src.glob("*.bin")) if src.exists() else []
        if not files:
            print(f"{krate}: nothing recorded")
            continue
        dest = ROOT / "crates" / krate / "vectors.bin"
        tests = {} if fresh else read_pack(dest)
        new = 0
        for f in files:
            for name, digests in entries(f.read_bytes()):
                new += name not in tests or tests[name] != digests
                tests[name] = digests
        tests = without_pending(krate, tests)
        write_pack(dest, tests)
        for f in files:
            f.unlink()
        print(f"{krate}: {len(files)} tests recorded, {new} changed or new, {len(tests)} in {dest.relative_to(ROOT)}")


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


PENDING_HEADER = """\
# Tests without recorded outcomes yet (docs/porting/oracle-vectors.md): their fixtures still
# need data of the real executable, or do not end on the synthetic image. Replay skips them.
# Fix the fixture, record the test, then delete its line.
"""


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


def pending_path(krate: str) -> Path:
    return ROOT / "crates" / krate / "vectors-pending.txt"


def read_pending(krate: str) -> list:
    p = pending_path(krate)
    if not p.exists():
        return []
    return [l.strip() for l in p.read_text().splitlines() if l.strip() and not l.startswith("#")]


def without_pending(krate: str, tests: dict) -> dict:
    """`tests` but the crate's pending ones: replay skips those, so their outcomes are never
    checked and would only go stale."""
    pending = set(read_pending(krate))
    return {t: d for t, d in tests.items() if t not in pending}


def write_pending(krate: str, tests: set) -> None:
    p = pending_path(krate)
    if not tests:
        p.unlink(missing_ok=True)
    else:
        p.write_text(PENDING_HEADER + "".join(f"{t}\n" for t in sorted(tests)))
    dest = ROOT / "crates" / krate / "vectors.bin"
    if dest.exists():
        write_pack(dest, without_pending(krate, read_pack(dest)))


def build(crates: list, oracle: bool) -> dict:
    """Build the crates' lib test binaries; {crate: executable}."""
    cmd = ["cargo", "test", "--locked", "--profile", "game", "--lib", "--no-run",
           "--message-format=json-render-diagnostics"]
    for c in crates:
        cmd += ["-p", c]
    if oracle:
        cmd += ["--features", ",".join(f"{c}/ee-reference" for c in crates if c != "ssx3-game-base")]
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


def run_one(exe: str, name: str, cwd: Path, envs: list, timeout: int):
    """One test in its own process (no other test shares its globals), once per environment in
    `envs` while it passes; (status, output, seconds)."""
    out = ""
    t0 = time.monotonic()
    for env in envs:
        try:
            p = subprocess.run([exe, "--exact", name, "--test-threads=1"], cwd=cwd, env=env,
                               stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=timeout)
        except subprocess.TimeoutExpired as e:
            out = (e.stdout or b"").decode(errors="replace")
            return f"stopped after {timeout} s", out, time.monotonic() - t0
        out = p.stdout.decode(errors="replace")
        if p.returncode != 0:
            return "FAILED", out, time.monotonic() - t0
    return "ok", out, time.monotonic() - t0


def list_tests(exe: str, cwd: Path, env: dict) -> list:
    listed = subprocess.run([exe, "--list", "--format", "terse"], cwd=cwd, env=env,
                            stdout=subprocess.PIPE, text=True, check=True).stdout
    return [l[: -len(": test")] for l in listed.splitlines() if l.endswith(": test")]


def run(crates: list, logs: Path, timeout: int, update: bool, oracle: bool,
        pending_only: bool = False) -> None:
    """Every test of `crates` (but the pending ones; only those with `pending_only`), each in
    its own process, all in one pool: the slow tests named in `SLOW` first, then crate by
    crate."""
    crates = crates or game_crates()
    logs.mkdir(parents=True, exist_ok=True)
    exes = build(crates, oracle)
    slow = read_slow()
    plan = []  # (crate, test, cwd, envs)
    skips = {}
    for krate in crates:
        if krate not in exes:
            sys.exit(f"{krate}: no lib test binary was built")
        cwd = ROOT / "crates" / krate
        env = dict(os.environ, CARGO_MANIFEST_DIR=str(cwd))
        env.pop("SSX3_VECTORS", None)
        # Record: live against the oracle first, then (if that passes) the typed side alone,
        # recording what a replay will check.
        envs = ([dict(env, SSX3_DIFF_STRICT="args"), dict(env, SSX3_VECTORS="record")]
                if oracle else [env])
        skips[krate] = read_pending(krate)
        skip = set(skips[krate])
        listed = list_tests(exes[krate], cwd, env)
        if pending_only:
            plan += [(krate, t, cwd, envs) for t in listed if t in skip]
        else:
            plan += [(krate, t, cwd, envs) for t in listed if t not in skip]
    plan.sort(key=lambda j: -slow.get(f"{j[0]} {j[1]}", 0))
    results = {}
    with concurrent.futures.ThreadPoolExecutor(os.cpu_count() or 4) as pool:
        jobs = {pool.submit(run_one, exes[k], t, cwd, envs, timeout): (k, t)
                for k, t, cwd, envs in plan}
        for job in concurrent.futures.as_completed(jobs):
            results[jobs[job]] = job.result()
    bad = 0
    for krate in crates:
        mine = {t: r for (k, t), r in results.items() if k == krate}
        failed = {t: f"{st}\n{out}" for t, (st, out, _) in mine.items() if st != "ok"}
        with open(logs / f"{krate}.log", "w") as f:
            f.write(f"{len(mine)} run, {len(skips[krate])} pending skipped, {len(failed)} failed\n")
            for name in sorted(failed):
                f.write(f"\n==== {name}: {failed[name]}\n")
        print(f"{krate}: {len(mine)} run, {len(skips[krate])} pending skipped, "
              f"{len(failed)} failed", flush=True)
        for t in sorted(failed):
            print(f"  FAILED {t}")
            if not update:
                print("    " + failed[t].strip()[-3000:].replace("\n", "\n    "))
        if update and pending_only:
            write_pending(krate, set(skips[krate]) - (set(mine) - set(failed)))
        elif update:
            write_pending(krate, set(skips[krate]) | set(failed))
        bad += len(failed)
    times = sorted(((r[2], k, t) for (k, t), r in results.items()), reverse=True)
    with open(logs / "durations.tsv", "w") as f:
        f.writelines(f"{s:.2f}\t{k} {t}\n" for s, k, t in times)
    print(f"slowest of {len(times)} tests ({sum(s for s, _, _ in times):.0f} s in all):")
    for s, k, t in times[:15]:
        print(f"  {s:7.1f} s  {k} {t}")
    if bad and not update:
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


def main() -> None:
    args = sys.argv[1:]
    if not args or args[0] not in ("pack", "stats", "replay", "record"):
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
    if args[0] == "pack":
        pack(rest, "--fresh" in opts)
    elif args[0] in ("replay", "record"):
        oracle = args[0] == "record"
        if "--shard" in opts:
            k, n = map(int, opts["--shard"].split("/"))
            rest = shard(rest or game_crates(), k, n)
            print(f"shard {k}/{n}: {' '.join(rest)}", flush=True)
        logs = Path(opts.get("--logs", ROOT / "target" / f"vectors-{args[0]}-logs"))
        if "--pending" in opts and not oracle:
            sys.exit("--pending records: use it with `record`")
        run(rest, logs, int(opts.get("--timeout", 600)), "--update-pending" in opts, oracle,
            "--pending" in opts)
    else:
        stats(rest)


if __name__ == "__main__":
    main()
