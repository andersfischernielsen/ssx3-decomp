#!/usr/bin/env python3
"""The replay gate: the deterministic race replay against the baseline RAM.

    python3 tools/integrate_wave.py build                  # ssx3-headless
    python3 tools/integrate_wave.py gate                   # race replay vs baseline
    python3 tools/integrate_wave.py race-input             # print the gate's SSX3_INPUT

The baseline RAM is the deterministic race replay of the accepted tree
(SSX3_INPUT race, 6000 frames, SSX3_RAM_DUMP); the gate compares the whole of
EE RAM at exit. Run one heavy step at a time (builds and game runs).
"""
import os
import subprocess
import sys
import tempfile

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
# Gate data (the baseline RAM dump, base/ds1.bin): kept out of git.
SCRATCH = os.environ.get("SSX3_SCRATCH", os.path.join(ROOT, "target", "gate"))
BASELINE = os.path.join(SCRATCH, "base", "ds1.bin")
RACE_INPUT = (
    "1600:0008:8,2000:4000:8,2500:4000:8,2700:4000:8,2900:4000:8,"
    "3100:4000:8,3300:4000:8,3500:4000:8,3700:4000:8,4250:4000:8,"
    "4600:4000:3000"
)


def run(cmd, **kw):
    print("+", " ".join(cmd), flush=True)
    return subprocess.run(cmd, cwd=ROOT, check=True, **kw)


def build():
    run(["cargo", "build", "--profile", "game", "-p", "ssx3", "--bin", "ssx3-headless"])


def gate():
    out = tempfile.mktemp(suffix=".bin")
    # The baseline is the step-mode schedule (the only one): VSync, SND and the worker
    # are step threads, main unwinds at its waits.
    env = dict(os.environ, SSX3_RAM_DUMP=out, SSX3_INPUT=RACE_INPUT)
    # Under a time limit: a run that stops making progress must fail, not hang.
    rc = subprocess.run([sys.executable, "tools/tlimit.py", "1800", "./target/game/ssx3-headless", "6000"],
                        cwd=ROOT, env=env, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL).returncode
    if rc == 124:
        sys.exit("GATE FAILED: the race replay ran past 1800 s")
    if rc != 0 or not os.path.exists(out):
        sys.exit(f"GATE FAILED: the race replay exited with {rc}")
    same = open(out, "rb").read() == open(BASELINE, "rb").read()
    os.unlink(out)
    if not same:
        sys.exit("GATE FAILED: race replay RAM differs from the baseline")
    print("GATE: race replay RAM identical to the baseline")


def main(argv):
    mode = argv[0] if argv else None
    if mode == "build":
        build()
    elif mode == "gate":
        gate()
    elif mode == "race-input":
        print(RACE_INPUT)
    else:
        sys.exit(__doc__)


if __name__ == "__main__":
    main(sys.argv[1:])
