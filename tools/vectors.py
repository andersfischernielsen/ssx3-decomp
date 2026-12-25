#!/usr/bin/env python3
"""Recorded outcomes of the differential tests (docs/porting/oracle-vectors.md).

  vectors.py pack [CRATE...] [--fresh]
      Merge what a record run wrote (target/vectors/<crate>/*.bin, one file per test)
      into crates/<crate>/vectors.bin; the recorded tests replace their entries, the
      others are kept. --fresh drops every entry first (after recording a whole crate).
      Without CRATE: every crate with a record directory. The record files are removed.
  vectors.py stats [CRATE...]
      Tests and outcomes per crate.
  vectors.py replay [CRATE...] [--shard K/N] [--logs DIR] [--timeout SECONDS] [--update-pending]
      Build every game crate's lib tests once (game profile, no oracle: replay mode) and run
      every test in its own process (tests share global state, such as the override slots, so
      a test's outcome must not depend on what runs beside it), in parallel, skipping the
      tests listed in crates/<crate>/vectors-pending.txt. Exits nonzero when a test fails. A
      test still running after --timeout seconds (default 600) is stopped and fails.
      --shard K/N runs the K-th of N groups of crates (1-based), balanced by source size:
      CI's matrix jobs.
      --update-pending writes each crate's failed tests into its vectors-pending.txt (to
      establish the list; CI never does this). This is what CI runs.
  vectors.py record [CRATE...] [--logs DIR] [--timeout SECONDS] [--update-pending]
      The same with the oracle (each crate's `ee-reference` feature): each test runs live
      first (old against typed, SSX3_DIFF_STRICT=args), and if that passes again with
      SSX3_VECTORS=record (the typed side alone, as a replay runs it), which writes its
      outcomes for `pack`.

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
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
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


def shard(crates: list, k: int, n: int) -> list:
    """The k-th (1-based) of n groups of `crates`, balanced by source size (largest first, each
    to the lightest group)."""
    size = {c: sum(f.stat().st_size for f in (ROOT / "crates" / c / "src").rglob("*.rs"))
            for c in crates}
    groups = [[] for _ in range(n)]
    load = [0] * n
    for c in sorted(crates, key=lambda c: (-size[c], c)):
        i = load.index(min(load))
        groups[i].append(c)
        load[i] += size[c]
    return sorted(groups[k - 1])


def pending_path(krate: str) -> Path:
    return ROOT / "crates" / krate / "vectors-pending.txt"


def read_pending(krate: str) -> list:
    p = pending_path(krate)
    if not p.exists():
        return []
    return [l.strip() for l in p.read_text().splitlines() if l.strip() and not l.startswith("#")]


def write_pending(krate: str, tests: set) -> None:
    p = pending_path(krate)
    if not tests:
        p.unlink(missing_ok=True)
        return
    p.write_text(PENDING_HEADER + "".join(f"{t}\n" for t in sorted(tests)))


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
    `envs` while it passes; (name, status, output)."""
    out = ""
    for env in envs:
        try:
            p = subprocess.run([exe, "--exact", name, "--test-threads=1"], cwd=cwd, env=env,
                               stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=timeout)
        except subprocess.TimeoutExpired as e:
            out = (e.stdout or b"").decode(errors="replace")
            return name, f"stopped after {timeout} s", out
        out = p.stdout.decode(errors="replace")
        if p.returncode != 0:
            return name, "FAILED", out
    return name, "ok", out


def run_binary(krate: str, exe: str, skips: list, log: Path, timeout: int, oracle: bool):
    """Run a crate's tests, each in its own process, in parallel; {failed test: output}."""
    cwd = ROOT / "crates" / krate
    env = dict(os.environ, CARGO_MANIFEST_DIR=str(cwd))
    env.pop("SSX3_VECTORS", None)
    # Record: live against the oracle first, then (if that passes) the typed side alone,
    # recording what a replay will check.
    envs = [dict(env, SSX3_DIFF_STRICT="args"), dict(env, SSX3_VECTORS="record")] if oracle else [env]
    listed = subprocess.run([exe, "--list", "--format", "terse"], cwd=cwd, env=env,
                            stdout=subprocess.PIPE, text=True, check=True).stdout
    skip = set(skips)
    tests = [l[: -len(": test")] for l in listed.splitlines() if l.endswith(": test")]
    tests = [t for t in tests if t not in skip]
    failed = {}
    with concurrent.futures.ThreadPoolExecutor(os.cpu_count() or 4) as pool:
        jobs = [pool.submit(run_one, exe, t, cwd, envs, timeout) for t in tests]
        for job in concurrent.futures.as_completed(jobs):
            name, status, out = job.result()
            if status != "ok":
                failed[name] = f"{status}\n{out}"
    with open(log, "w") as f:
        f.write(f"{len(tests)} run, {len(skip)} pending skipped, {len(failed)} failed\n")
        for name in sorted(failed):
            f.write(f"\n==== {name}: {failed[name]}\n")
    return failed, len(tests)


def run(crates: list, logs: Path, timeout: int, update: bool, oracle: bool) -> None:
    crates = crates or game_crates()
    logs.mkdir(parents=True, exist_ok=True)
    exes = build(crates, oracle)
    bad = 0
    for krate in crates:
        if krate not in exes:
            sys.exit(f"{krate}: no lib test binary was built")
        skips = read_pending(krate)
        log = logs / f"{krate}.log"
        failed, ran = run_binary(krate, exes[krate], skips, log, timeout, oracle)
        print(f"{krate}: {ran} run, {len(skips)} pending skipped, {len(failed)} failed", flush=True)
        for t in sorted(failed):
            print(f"  FAILED {t}")
            if not update:
                print("    " + failed[t].strip()[-3000:].replace("\n", "\n    "))
        if update:
            write_pending(krate, set(skips) | set(failed))
        bad += len(failed)
    if bad and not update:
        sys.exit(f"{bad} tests failed (logs in {logs})")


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
        run(rest, logs, int(opts.get("--timeout", 600)), "--update-pending" in opts, oracle)
    else:
        stats(rest)


if __name__ == "__main__":
    main()
