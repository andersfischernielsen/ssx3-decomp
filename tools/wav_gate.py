#!/usr/bin/env python3
"""The audio gate: WAV captures (`SSX3_WAV`) of the nine events, compared with a baseline.

    python3 tools/wav_gate.py record DIR     # capture into DIR
    python3 tools/wav_gate.py check DIR BASE # capture into DIR, compare with BASE

Each event runs `target/game/ssx3-headless 1600` under `tools/tlimit.py` (`SSX3_ISO` must be set).
The captures are deterministic, so `check` wants every file identical; it prints, per event,
`identical` or the first differing sample frame.
"""
import hashlib
import os
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
EVENTS = ["ARA1", "BRA2", "CRA3", "DRA4", "ERA5", "ASS1", "ABA1", "BHP1", "ABC1:6"]


def capture(out: Path) -> bool:
    out.mkdir(parents=True, exist_ok=True)
    ok = True
    for ev in EVENTS:
        name = ev.replace(":", "-")
        env = dict(os.environ, SSX3_EVENT=ev, SSX3_WAV=str(out / f"{name}.wav"))
        with open(out / f"{name}.log", "w") as log:
            r = subprocess.run(
                [sys.executable, str(ROOT / "tools/tlimit.py"), "400",
                 str(ROOT / "target/game/ssx3-headless"), "1600"],
                env=env, stdout=log, stderr=subprocess.STDOUT)
        if r.returncode != 0:
            print(f"{ev}: run failed ({r.returncode}), see {out / (name + '.log')}")
            ok = False
    return ok


def first_difference(a: bytes, b: bytes) -> str:
    n = min(len(a), len(b))
    for i in range(44, n, 4):
        if a[i : i + 4] != b[i : i + 4]:
            return f"first differing frame {(i - 44) // 4} ({(i - 44) / 4 / 48000:.2f} s)"
    return "lengths differ" if len(a) != len(b) else "headers differ"


def main():
    cmd, out = sys.argv[1], Path(sys.argv[2])
    ok = capture(out)
    if cmd == "check":
        base = Path(sys.argv[3])
        for ev in EVENTS:
            name = ev.replace(":", "-") + ".wav"
            a, b = (base / name).read_bytes(), (out / name).read_bytes()
            same = hashlib.sha1(a).digest() == hashlib.sha1(b).digest()
            print(f"{ev}: {'identical' if same else first_difference(a, b)}")
            ok &= same
    sys.exit(0 if ok else 1)


main()
