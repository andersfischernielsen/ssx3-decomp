# Writer brief: pending boundary tests (#412)

You are a subagent (a writer), not the orchestrator. Your crate's pending tests
(`crates/<crate>/vectors-pending.txt`) have no recorded outcomes: run live against the
generated-code oracle they fail, or never end, on the synthetic image. Once the oracle is
deleted they can never be recorded. Your job is to fix their fixtures so they run, while the
oracle still exists.

Read first: `docs/porting/oracle-vectors.md` ("Fixtures", "Pending tests", "Failures") and
`AGENTS.md` ("Differential tests and recorded outcomes").

## Your input

- Your list: `target/gate/oracle/list-<crate>.txt`, one block per test: its name, its file, and
  the failure output of its live run (`==== name: status` followed by the panic). In `"x vs y"`
  lines x is the old body (the generated code), y the typed side.
- The test's own code, the typed function it tests and the generated body
  (`generated/ee/...`, `python3 tools/refsrc.py <name>` for the C++) for what the old body reads.

## What to change

Only the test modules (`#[cfg(test)] mod tests` and the fixture helpers they use) of the files
your tests live in. Never production code, `difftest.rs`, `fakes.rs`, a `vectors-pending.txt`,
a `vectors.bin`, `Cargo.toml` or `lib.rs`. Never run cargo, never commit.

The usual causes and their fixes:

- **The old body reads game data the synthetic image does not have** (a vtable, a `.lit4`
  float constant, a string, a table of pointers, a format string): the fixture writes it after
  `difftest::elf_image`, with `difftest::put_words`, `put_floats`, `put_c_str`. Write the value
  the typed code documents (its named constant), or your own where any will do (names, ids,
  method pointers to fakes). Never read `orig/` or `generated/`.
- **A loop that never ends on hash words** ("cycle budget exceeded", "the run ended at ...
  not at its caller"): find the word the loop waits on or walks to (a list's null terminator, a
  count, a state the callee sets) and have the fixture write it, or make the gated fake set it.
- **A call that halts on purpose in the typed side** ("fatal at ...: the kernel has no
  semaphores"): the old body reached a removed kernel service through a callee. Map it the way
  the passing tests of the same file do (`kernel_map` or the file's own map), or gate the callee
  with a fake that answers it.
- **dlmalloc or allocator state**: set up the heap the test needs (see the passing allocator
  tests for the pattern) instead of relying on image words.
- **A test of a port that no longer exists or duplicates another test**: do not delete it;
  report it.
- **A test that passes beside the oracle but fails a replay** (the lists cut from replay logs:
  "generated EE code is not present", "no recorded outcomes", or "the typed outcome changed"
  between record and replay): the test runs generated code outside the harness, or its digest
  depends on the old side. Give it a replay path the way the recorded tests of its file do: in
  live mode compare old and typed as before; when `difftest::vectors::replay()` is true, run
  only the typed side and fold what it does (result, RAM it writes, calls) into a `Digest` for
  `check_outcome`. A fake that falls back to a callee runs the callee's port
  (`fall_back(c, prev_cell(fake), ..)`, `ee::get_override(addr)`), never `..__generated`. Checks
  of what only the old side fills (coverage sets, masks) run only live. Values that hold stack
  addresses go through `vectors::value_or_stack`. Read `docs/porting/oracle-vectors.md` first.

Rules that keep the outcomes recordable (CI replays on Linux x86_64): no host libm
(`difftest::Portable`), no host NaN stored raw (`difftest::canon`), no `f32::min`/`max` on
zeros or NaNs (`difftest::fmin`), no files.

Never weaken a test to make it pass: no skipped comparisons, no fewer seeds, no `skip` ranges
that hide RAM the function writes, no forced results. The old body stays the authority: if old
and typed really differ, report it (that is a port bug, not a fixture bug).

## Report

Per test: fixed (what the fixture now writes or answers, and why that was the cause), or left
(what is missing, what you tried). Then stop.
