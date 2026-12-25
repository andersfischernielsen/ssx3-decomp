#!/bin/sh
# Guest-RAM census for tools/census.py (docs/plans/typed-state.md): the menu replay (boot,
# menus, race; whole run), one run per event kind and every recorded scenario
# (tools/scenarios.py list, each on a copy of its memory card), each counted from frame 1 so
# load-time setup counts too. One heavy process; about an hour (SSX3_CENSUS_QUICK=1: the replay
# and the events only, about 10 minutes). Needs SSX3_ISO (the game's disc image), as every game
# run does. A failed run fails the script: no stale counts are left behind.
cd "$(dirname "$0")/.."
set -e
C=target/gate/census; mkdir -p $C
rm -f $C/*-access.tsv $C/*-alloc.tsv
CARGO_TARGET_DIR=target-census caffeinate -s cargo build --profile game -p ssx3 --bin ssx3-headless --features census > $C/build.log 2>&1
B=target-census/game/ssx3-headless
IN="$(python3 tools/integrate_wave.py race-input)"
SSX3_INPUT="$IN" SSX3_CENSUS=$PWD/$C/replay:1:6000 caffeinate -s python3 tools/tlimit.py 3600 $B 6001 > $C/replay.log 2>&1 || { echo "replay failed: $C/replay.log"; exit 1; }
for e in ARA1 ASS1 ABA1 BHP1; do
  SSX3_EVENT=$e SSX3_CENSUS=$PWD/$C/ev-$e:1:1600 caffeinate -s python3 tools/tlimit.py 1800 $B 1601 > $C/ev-$e.log 2>&1 || { echo "$e failed: $C/ev-$e.log"; exit 1; }
done
if [ -z "$SSX3_CENSUS_QUICK" ]; then
  for s in $(python3 tools/scenarios.py list); do
    n=$(python3 tools/scenarios.py frames "$s")
    card=$(python3 tools/scenarios.py card "$s")
    mc=$C/sc-$s.ps2
    rm -f "$mc"
    [ "$card" = fresh ] || cp "$card" "$mc"
    SSX3_INPUT="$(python3 tools/scenarios.py input "$s")" SSX3_MEMCARD=$PWD/$mc SSX3_CENSUS=$PWD/$C/sc-$s:1:$n \
      caffeinate -s python3 tools/tlimit.py 3600 $B $((n + 1)) > $C/sc-$s.log 2>&1 || { echo "$s failed: $C/sc-$s.log"; exit 1; }
    rm -f "$mc"
  done
fi
ls $C/*-access.tsv
