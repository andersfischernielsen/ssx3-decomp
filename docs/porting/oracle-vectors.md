# Recorded test outcomes (oracle vectors)

The differential tests once compared each typed function with its old body: the generated code
(`generated/ee`), the oracle. Every test's outcomes were recorded against it as 32-bit digests per
seed, in `crates/<crate>/vectors.bin`. The generated code is gone now (tag `oracle-final` is the
last tree that has it; `docs/plans/delete-oracle.md`), so the recorded outcomes are the only
oracle left: a test runs the typed side and checks each seed's digest. Nothing can be recorded any
more.

`crates/ssx3-game-base/src/difftest/vectors.rs` holds the code; `tools/vectors.py` handles the
files.

A digest covers what the harness compares, taken from the typed machine alone:
- the guest calls and their arguments (pointers into the stack window as one token): the lanes
  the callee declares at their width (`difftest/signatures.tsv`, written by
  `tools/signatures.py`), every argument register for a callee with no signature. A change of
  an adapter's argument reads changes the signature: run `tools/signatures.py --check`;
- how a boundary run ended. A run that came back adds the function's result (`v0` or `f0`, all 32
  or 64 bits, zero included), looked up by the fixture's `pc` in `difftest/results.tsv`. That list
  is inferred from the executable (`tools/resultreads.py`): a function outside it may still return
  something, and is not compared. `v0:32` marks the one function compared by its low word. Any two
  addresses in the stack window count as equal, because the two sides lay their stacks out
  differently. A run that a fake unwound adds that fake's mark. A run that stops anywhere else
  fails, unless the fixture says `fakes::may_not_return` (a throw, a halt, a jump table that is
  wrong on purpose); then only the fact is compared, since the typed side has no such address.
  Any `pc` from `0xdead0000` to `0xdeaeffff` counts as such a mark, also when no fake set it;
- the RAM it leaves (nonzero words of written pages, outside the windows the harness skips;
  inside the game image, words that differ from what `elf_image` wrote);
- for `check`/`compare`, the registers compared hard, LO/HI, `fcr31`, `pc`, the cycles and the
  event deadlines.

The oracle certified the typed side once, and the digest checks that its outcome has not
changed. The outcome was recorded from a run of the typed side alone: ports keep state across
seeds, and tests share the override slots.

## Commands

```sh
# What CI runs. CI splits it into eight matrix jobs (--shard 1/8 .. 8/8): crates balanced by
# their build and test time (tools/vectors-slow.tsv). Each shard runs all its tests in one pool,
# the long ones first, and prints the slowest; every test's time is in the log folder's
# durations.tsv.
python3 tools/vectors.py replay                     # or name crates: replay ssx3-game-camera
python3 tools/vectors.py replay --prune             # also drop the outcomes of deleted tests
python3 tools/vectors.py stats                      # tests and outcomes per crate
```

`vectors.py replay` builds every crate's tests once, then runs every test in its own process, in
parallel. A test that runs longer than `--timeout` (default 600 s) is stopped and fails. Tests
share process-wide state, such as the override slots, which some fixtures change, so outcomes are
only checked in isolation. Plain `cargo test --profile game -p <crate> --lib` runs many tests per
process; a failure there can come from a neighbour, so rerun the test alone (`-- <test> --exact`)
before you look into it. The runner prints each failure with its output, and the logs go to the
`--logs` folder.

## Changing a test

A recorded outcome cannot be recorded again. So:
- a typed function's observable behaviour stays as it is, unless the change is meant;
- a test keeps its name, its fixture, its seeds and the order of its harness calls (the digests
  are keyed by test name and by that order);
- a test that has to change (a fixture, a meant change of behaviour) and every new test get their
  expected values by hand (the C++ reference, Ghidra), like any hand-written test, and are checked
  against the events, the scenarios and the replay gate. Such a test checks its values with
  assertions, not with `vectors.bin`;
- a deleted test leaves orphaned outcomes: `vectors.py replay` lists them, `--prune` deletes them.
- a test moved to another module or crate keeps its digests under its new name:
  `vectors.py rename MAP` (one tab-separated line per test: old crate, old name, new crate, new
  name), then `vectors.py replay` of both crates.

### Changing signatures

A call's digest takes the lanes its callee declares in `difftest/signatures.tsv`, so a changed
signature changes the digests of every test that calls that port. They are re-keyed by one replay
that checks each recorded digest by the old signatures and writes the new one beside it:

```sh
git show HEAD:crates/ssx3-game-base/src/difftest/signatures.tsv > /tmp/sig-old.tsv
python3 tools/signatures.py                                   # the new table
rm -rf target/vectors-rekey
SSX3_VECTORS_REKEY=/tmp/sig-old.tsv python3 tools/vectors.py replay
python3 tools/vectors.py rekey                                # into every vectors.bin
python3 tools/vectors.py replay                               # the new digests check
```

The re-key replay fails where a recorded digest does not match by the old signatures: then the
typed behaviour changed too, and that change has to go first. Change signatures and call sites in
separate steps:

1. Sign the callees (adapters, `signatures.py`) with every call site still on `gcall`, and re-key
   against the committed table. Commit.
2. Convert the call sites (`direct_calls.py --write`), and re-key against the table of step 1.

A call that drops an argument its callee does not read only checks against a table in which that
callee already leaves the lane out: in one step, a callee that was unsigned before takes all its
lanes in the old digest, and every drop fails. The same holds along a chain (a caller that no
longer forwards a register because its callee stopped reading it): another step per link.

A digest misses what no fixture observes, so a passing re-key does not show that a dropped
argument was unread. An adapter that hands a0..a3 on unwritten to a register-level call
(`call_ptr`: `Replay_FindSnapshot` passes the frame on in a1) has that lane as `p` in the table:
digested whole, never a parameter of its wrapper, and `direct_calls.py` drops only a 0 there. A
call through `icall` hands on the a0..a3 lanes its `Args` do not set in the same way
(`signatures.py` reads the lanes from the `Args` expression; a length it cannot see counts as all
four set). The game gates catch the rest (a call into address 0, a race that ends early).

A test fake that writes an argument register into guest RAM (a journal of its calls) records that
argument whether the real callee reads it or not, and so does a fixture's stand-in virtual target
whose port takes every lane. Dropping such an argument changes the recorded outcome without
changing the game. There is no oracle to record it again, so such a call site stays on `gcall`,
under a `// Stays on `gcall`: reason` line that `direct_calls.py` skips (to find which sites a failing test runs: `#[track_caller]` on the wrappers and a log of
`Location::caller()`, then compare with `SSX3_VECTORS_TRACE`).

## Failures

- `the typed outcome changed (recorded outcome N …)`: the typed side now does something
  different for that seed. Compare with the last good commit (`SSX3_VECTORS_TRACE` below).
- `no recorded outcomes for <test>`: a new test, or a renamed one. Rename it back, or check its
  values with assertions.
- `more outcomes than the N recorded`: the test now makes more harness calls or seeds.
- `<test> checked N of its M recorded outcomes` (the process aborts): the test made fewer
  harness calls or seeds than when it was recorded.

`SSX3_VECTORS_TRACE=<file>` writes every hashed item of each outcome to a file. Diffing the trace
of the last good commit against the current one shows what changed:

```sh
SSX3_VECTORS_TRACE=/tmp/after.txt cargo test --profile game -p <crate> --lib -- <test> --exact
```

## Fixtures

- **No game data.** `difftest::elf_image` fills the game image (0x100000, the executable's load
  segment) with synthetic words, each one a hash of its address. Neither fixtures nor vectors
  hold a byte of the executable. A fixture that needs a particular value there (a constant the
  typed code hardcodes, say) writes it itself after `elf_image`.
- **Constants the function compares with.** On hash words a comparison with a constant, a widget
  name or a table of pointers mostly goes one way for every seed, and the test passes without
  reaching the calls behind it. The fixture writes such values itself: `difftest::put_floats`,
  `put_words`, `put_c_str`, with the values the typed code documents, or its own where any will
  do (names, ids, tables).
- **Jump tables.** The recordings laid the old bodies' switch jump tables over the synthetic image.
  Inside the image, the digest leaves out words equal to the image and words that look like
  jump-table entries (`jump_table_like`: an address inside a function, not its start), so the
  digests do not depend on them.
- **The same bits on every platform.** CI replays on Linux x86_64, while the outcomes were
  recorded on arm64 macOS. So a fixture must compute the same inputs on both:
  - No host libm: `f32::sin`, `atan`, `powf` and the rest differ in the last bit between macOS
    and glibc, and even between Apple's x86 and arm64 builds. Use `difftest::Portable` (`x.psin()`,
    `x.patan2(y)`, `x.ppowf(e)`, ...), which is the pure-Rust `libm` crate.
  - No NaN from host arithmetic: which NaN an `f32` operation gives (sign and payload) depends on
    the architecture and on the operand order the compiler picks. Where an edge float or random
    bits can reach host arithmetic, store the result with `difftest::canon(v)`, not
    `v.to_bits()`.
  - No `f32::min`/`max` on zeros or NaNs: `min(-0.0, 0.0)` gives either zero. Use
    `difftest::fmin`, or compare explicitly.
  - `+ - * /` and `sqrt` on numbers are exact IEEE everywhere; the PS2 float types
    (`FpuF32`, `VuF32`) are exact by construction.
- **No files.** A fixture never reads `orig/` or `generated/`.
- **Local settings stay out of the digest.** `SSX3_CYCLE_BUDGET` sets `next_event`; a deadline
  still at the budget is hashed as a marker.
- **Library constants.** newlib's constant tables in the image (`dtoa`'s powers and strings,
  `printf`'s padding and digits, `scanf`'s radixes, the locale names, the `ctype.h` classes) are
  written from their definitions in newlib's source, not copied, so the conversions end and a parser
  finds its words (`library_constants` in `difftest.rs`). Add a table there when standard-library
  code reads one; game data stays out.
- **The game's slot table.** Every test process puts every port in its override slot before any
  test starts (`difftest::install_ports`, `ssx3_game::install`, from a constructor), as the game
  does at boot. A test's fakes intercept calls beside the slots (`fakes::hook`, a stack per
  function), so the slots keep their ports. Each game crate registers the table
  with `ssx3_game_base::test_ports!()` in its crate root, with `ssx3-game` and `ctor` as
  dev-dependencies (a new game crate needs the same three lines).
- **Fakes hand calls on without cells.** `fakes::hook(addr, fake)` puts a fake on top of the
  function's interceptions; with its gate off it calls `fakes::fall_back(c)`, which runs the
  fake below it or the port. Code that is not the fake itself (another fake, an arming function)
  runs what is below a fake with `fakes::fall_back_from(c, fake)`. rustc merges fakes with the
  same code into one function, so [`hook`](../../crates/ssx3-game-base/src/difftest/fakes.rs)
  skips only a fake it has seen at the same address, and `fall_back` follows the address it is
  intercepting.
- Tests are keyed by name (the test thread's name) and by the order of harness calls within the
  test. Renaming a test, or reordering its harness calls, loses its outcomes.
