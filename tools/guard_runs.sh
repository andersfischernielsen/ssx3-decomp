#!/bin/sh
# The raw-access guard over every event and scenario (docs/plans/typed-state.md): builds the game
# with the guard feature into target/guard (line tables for the sites), runs tools/native_runs.py
# on it with SSX3_GUARD=log, and prints the sites it logged (none: every typed word is read typed).
# Run it before the gate when a struct moves. Needs SSX3_ISO. One heavy process at a time.
#
#   sh tools/guard_runs.sh [OUTDIR]     (default target/gate/guard-runs)
set -u
OUT=${1:-target/gate/guard-runs}
mkdir -p "$OUT"
LOG=$PWD/$OUT/sites.log
rm -f "$LOG"
CARGO_TARGET_DIR=target/guard CARGO_PROFILE_GAME_DEBUG=line-tables-only caffeinate -s \
    python3 tools/tlimit.py 3000 cargo build --profile game -p ssx3 --bins --features ssx3-ee-rt/guard \
    > "$OUT/build.log" 2>&1 || { echo "guard build failed: $OUT/build.log"; exit 1; }
SSX3_HEADLESS=./target/guard/game/ssx3-headless SSX3_GUARD=log:$LOG caffeinate -s \
    python3 tools/native_runs.py "$OUT/runs" > "$OUT/runs.log" 2>&1
ok=$(grep -c 'halted: None game progress OK' "$OUT/runs.log")
sites=0
[ -f "$LOG" ] && sites=$(cut -f1 "$LOG" | sort -u | wc -l | tr -d ' ')
echo "runs OK: $ok of 17, guard sites: $sites"
[ "$sites" = 0 ] || cut -f1 "$LOG" | awk '{print $1}' | sort | uniq -c | sort -rn
[ "$ok" = 17 ] && [ "$sites" = 0 ]
