#!/bin/sh
# Guest-RAM census for tools/census.py (docs/plans/typed-state.md): the menu replay (boot,
# menus, race; whole run) and one run per event kind, each counted from frame 1 so load-time
# setup counts too. One heavy process; about 10 minutes.
cd "$(dirname "$0")/.."
set -e
C=target/gate/census; mkdir -p $C
CARGO_TARGET_DIR=target-census caffeinate -s cargo build --profile game -p ssx3 --bin ssx3-headless --features census > $C/build.log 2>&1
B=target-census/game/ssx3-headless
IN="$(python3 tools/integrate_wave.py race-input)"
SSX3_INPUT="$IN" SSX3_CENSUS=$PWD/$C/replay:1:6000 caffeinate -s python3 tools/tlimit.py 3600 $B 6001 > $C/replay.log 2>&1 || echo "replay failed"
for e in ARA1 ASS1 ABA1 BHP1; do
  SSX3_EVENT=$e SSX3_CENSUS=$PWD/$C/ev-$e:1:1600 caffeinate -s python3 tools/tlimit.py 1800 $B 1601 > $C/ev-$e.log 2>&1 || echo "$e failed"
done
ls $C/*-access.tsv
