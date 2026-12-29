#!/bin/sh
# Build and run the game headless.
#   tools/run-headless.sh FRAMES [--shot-every N]
set -e
cd "$(dirname "$0")/.."
cargo build -q --profile game -p ssx3 --bin ssx3-headless
exec perl -e 'alarm shift; exec @ARGV' "${SSX3_TIMEOUT:-600}" ./target/game/ssx3-headless "$@"
