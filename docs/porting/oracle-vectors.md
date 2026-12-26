# Recorded test outcomes (oracle vectors)

The differential tests compare a typed function with its old body. The old body is the
generated code (`generated/ee`, feature `ee-reference`): the oracle. It is translated game code,
so it is never in the repository, and CI has no copy of it. To run the full suite anyway, each
test's outcomes are recorded once against the oracle and checked without it.

`crates/ssx3-game-base/src/difftest/vectors.rs` holds the code; `tools/vectors.py` handles the
files.

## Modes

| Mode | When | What a harness call does |
| --- | --- | --- |
| Live | `ee-reference` build (the default there) | Runs the old body and the typed one seed by seed and compares them, as always. Nothing is written. |
| Record | `ee-reference` build with `SSX3_VECTORS=record` | Exactly a replay (the typed side alone, the same image), but each seed's 32-bit digest is written, not checked. A test that passes writes its digests to `target/vectors/<crate>/`. `vectors.py record` runs every test live first and records only the tests that pass live. |
| Replay | skeleton build (no `ee-reference`: CI, any checkout without the generated code), or `SSX3_VECTORS=replay` | Runs only the typed side and checks each seed's digest against `crates/<crate>/vectors.bin`. |

A digest covers what the harness compares, taken from the typed machine alone:
- the guest calls and their arguments (pointers into the stack window as one token);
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

The oracle certifies the typed side once (the live run), and the replay checks that its outcome
has not changed. The outcome is recorded from a run of the typed side alone, not from the live
run. Some callees are ports with state outside guest RAM that lasts across seeds; beside the old
side that state advances twice as fast, so a digest taken live would not match a replay.

Paths only the oracle can check are skipped in replay: `require_paths` (the old body's paths),
`check_reaching`, the fake-call counts of `covered`, and the event counts of `check_events`.
They were checked when the outcomes were recorded.

## Commands

```sh
# What CI runs (replay, every game crate, pending tests skipped): no generated code needed.
# CI splits it into eight matrix jobs (--shard 1/8 .. 8/8): crates balanced by their build and
# test time (tools/vectors-slow.tsv). Each shard runs all its tests in one pool, the long ones
# first, and prints the slowest; every test's time is in the log folder's durations.tsv.
python3 tools/vectors.py replay                     # or name crates: replay ssx3-game-camera

# Record every game crate against the oracle (needs generated/ee and orig/SLUS_207.72), then
# merge into the crates' vectors.bin:
python3 tools/vectors.py record
python3 tools/vectors.py pack --fresh

python3 tools/vectors.py stats                      # tests and outcomes per crate
```

One crate, module or test with plain cargo:

```sh
# Replay:
cargo test --profile game -p ssx3-game-camera --lib
# Live, against the oracle:
cargo test --profile game -p ssx3-game-camera --features ssx3-game-camera/ee-reference --lib
# Record one test: live first (it must pass), then alone in record mode; merge (the recorded
# tests replace their entries; --fresh only after recording a whole crate):
SSX3_DIFF_STRICT=args cargo test --profile game -p ssx3-game-camera --features ssx3-game-camera/ee-reference --lib -- <test> --exact
SSX3_VECTORS=record cargo test --profile game -p ssx3-game-camera --features ssx3-game-camera/ee-reference --lib -- <test> --exact
python3 tools/vectors.py pack ssx3-game-camera
# Record a whole crate:
python3 tools/vectors.py record ssx3-game-camera && python3 tools/vectors.py pack ssx3-game-camera --fresh
```

`vectors.py replay` and `record` build every crate's tests once. Then they run every test in
its own process, in parallel, skipping the crate's pending tests. A test that runs longer than
`--timeout` (default 600 s) is stopped and fails. Tests share process-wide state, such as the
override slots, which some fixtures change. A digest taken while another test runs in the same
process could record that test's stubs. So outcomes are only recorded and replayed in
isolation. Plain `cargo test` runs many tests per process: for a live comparison that is fine,
but a replay failure there can come from a neighbour. Rerun the test alone (`-- <test>
--exact`) before you look into it. The runners print each failure with its output, and the logs
go to `target/vectors-<mode>-logs/<crate>.log`.

## Pending tests

`crates/<crate>/vectors-pending.txt` lists the tests that do not replay yet. There are three
reasons:
- the fixture still depends on data of the real executable: an object's real vtable, a `.lit4`
  constant, dlmalloc's initial state;
- it never ends on the synthetic image, because a native loop walks hash words;
- the test calls an old body outside the harness (`f_..._generated` in the test body, a
  check of its own on the old side), which replay does not have.

Replay skips them, and so does `record`. They have no entries in `vectors.bin`: `pack` leaves
them out, and `--update-pending` drops a test's entries when it lists it. A test stays on the list until it is fixed: its
fixture writes what it needs itself (see Fixtures), or its old-body part goes through the harness
or is skipped in replay (`difftest::vectors::replay()`, with `vectors::note` for what it compares
beyond the harness). Then record it and delete its line.

`--update-pending` (on `record` or `replay`) adds the run's failures to the lists. It sets up
the lists, after a harness change that needs a full re-record. Never use it to hide a
regression: a test that was recorded and now fails is a change in behaviour (see Failures).
New tests are recorded in the PR that adds them, not listed as pending.

## When to record again

Record (and commit the changed `vectors.bin`) in the same PR whenever a recorded outcome
changes on purpose:
- a fixture changes (a new seed shape, a different setup, more seeds);
- a typed function's observable behaviour changes intentionally (an argument it now passes, a
  layout or field that moved, a typed-state object written back differently);
- a harness or digest change (then record every crate, with `--fresh`).

Never record only to make a failing replay pass. Run the test live first (it shows the actual
difference against the old body). `vectors.py record` runs every test live before recording it,
so it cannot record a test that disagrees with the old body while the oracle exists.

Without the oracle (after `generated/ee` is deleted, roadmap "Delete the generated code"), a
new or changed case can no longer be recorded. Its expected values are then derived by hand
(the C++ reference, Ghidra), like any hand-written test, and checked against the events, the
scenarios and the replay gate.

## Failures

- `the typed outcome changed (recorded outcome N …)`: the typed side now does something
  different for that seed. Run the test live for the difference, fix the code, or record again
  if the change is intended.
- `no recorded outcomes for <test>`: a new test, or one never recorded. Record it (a pending
  test is skipped and never reports this).
- `more outcomes than the N recorded`: the test now makes more harness calls or seeds. Record it.
- `<test> checked N of its M recorded outcomes` (the process aborts): the test made fewer
  harness calls or seeds than when it was recorded. Record it again.
- `generated EE code is not present (skeleton build)`: the test runs an old body outside the
  harness (for example `run_generated` in the test body, or a fake falling back to a generated
  body). Go through the harness, or skip that part in replay (`difftest::vectors::replay()`).
- A harness whose typed side compares more than the harness does (a script of fake calls, the
  result registers): fold that into the outcome with `difftest::vectors::note` /
  `note_debug` from the typed side, and skip the comparison with the old side in replay (the
  dirtysock and sound driver row fakes do this).

`SSX3_VECTORS_TRACE=<file>` writes every hashed item of each outcome to a file. Diffing a record
trace against a replay trace of one test shows what changed:

```sh
SSX3_VECTORS=record SSX3_VECTORS_TRACE=/tmp/rec.txt cargo test --profile game -p <crate> --features <crate>/ee-reference --lib -- <test> --exact
SSX3_VECTORS_TRACE=/tmp/rep.txt cargo test --profile game -p <crate> --lib -- <test> --exact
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
- **Jump tables.** In live and record runs, the old bodies' switch jump tables are laid over the
  synthetic image from the local `orig/SLUS_207.72`. Only the generated code reads them. Inside
  the image, the digest leaves out words equal to the image and words that look like jump-table
  entries (`jump_table_like`: an address inside a function, not its start). Some fixtures write a
  table themselves. So replay, which has no overlay, gives the same digests.
- **The same bits on every platform.** CI replays on Linux x86_64, while outcomes are recorded
  on whatever machine has the oracle (often arm64 macOS). So a fixture must compute the same
  inputs on both:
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
- **No files.** A fixture never reads `orig/` or `generated/`: a build without the oracle has
  neither. What only the old side needs (jump tables) is skipped when `vectors::replay()`.
- **Local settings stay out of the digest.** `SSX3_CYCLE_BUDGET` sets `next_event`; a deadline
  still at the budget is hashed as a marker.
- **Library constants.** newlib's constant tables in the image (`dtoa`'s powers and strings,
  `printf`'s padding and digits, `scanf`'s radixes, the locale names, the `ctype.h` classes) are
  written from their definitions in newlib's source, not copied, so the conversions end and a parser
  finds its words (`library_constants` in `difftest.rs`). Add a table there when standard-library
  code reads one; game data stays out.
- **The game's slot table.** Every test process puts every port in its override slot before any
  test starts (`difftest::install_ports`, `ssx3_game::install`, from a constructor), as the game
  does at boot. A test's own slot setup (stubs, gated fakes) lands on top of it. The
  old body under test is generated code, but its callees, like the typed side's, are ports. So
  the typed side runs the same with or without the oracle. Each game crate registers the table
  with `ssx3_game_base::test_ports!()` in its crate root, with `ssx3-game` and `ctor` as
  dev-dependencies (a new game crate needs the same three lines).
- Tests are keyed by name (the test thread's name) and by the order of harness calls within the
  test. Renaming a test, or reordering its harness calls, needs a new recording.
