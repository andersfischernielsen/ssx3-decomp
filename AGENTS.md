# Native while you look:
- Whenever you study a function (in Ghidra, the C++ reference or the old register-level Rust) for any task and it is still PS2-shaped (register file, guest stack frames, cycle charges, kernel semaphores/threads/alarms, goto-style control flow), also rewrite it as typed native Rust while you are there, with its boundary test (native loop below). Use subagents for this, if possible.

# Goals:
- Get the entire game native, instead of PS2-shaped: typed Rust over typed state, driven by one loop, with no PS2 machine emulation in the codebase. That means no register-file continuations, no guest stack frames as storage for locals, no kernel thread, semaphore or alarm services, no guest-RAM mutex structs, no cycle accounting, no PS2 idioms where plain Rust is exact enough.
- Every function already has a hand-written port (`docs/plans/no-ee.md`); the generated code is only the oracle of the differential tests. The work now is making the ports native (`docs/plans/roadmap.md`, "What is PS2-shaped today"; `docs/plans/single-loop.md`).

# General rules:
Keep the work:
  - as native as possible
  - as good performance as possible
  - avoid too many heavy validation runs
  - prefer unit tests (boundary oracle) to whole-game runs
  - when you restructure anything in the `ssx3-game` crate, split it up while you are there (its own crate or smaller units) so it builds faster

Keep commit messages very brief and to the point.
Never co-author commits. No "Generated with" trailers on PRs; PR titles without "(WIP)".
Wait with the browser build as the final step of your work (smoke test), after the merge into `main`. The browser is the lowest-priority platform target.

Debugging aid: `SSX3_EVENT=<code>` (`SSX3_RIDER=<name>`) boots straight into an event (racing at about frame 400: no memory card, title or menus); codes in `docs/options.md`, `SSX3_EVENT=list`. Use it to look at or measure one course; keep the menu replay for the gate and the scenarios.

## Differential tests and recorded outcomes (oracle vectors)

The boundary and differential tests compare a typed function with its old body, the generated code (the oracle, feature `ee-reference`). The oracle is translated game code: it is not in git and CI has no copy of it. Every test's outcomes are therefore recorded once against the oracle, as 32-bit digests of the typed side's outcome per seed, in `crates/<crate>/vectors.bin`. Without the oracle the harness runs only the typed side and checks those digests. The full workflow is `docs/porting/oracle-vectors.md`; read it before changing a test, a fixture or the harness.

- **Modes:**
  - **Live:** the `ee-reference` build compares old and typed as always.
  - **Record:** `SSX3_VECTORS=record` with `ee-reference`: a replay that writes the typed side's digests instead of checking them (to `target/vectors/<crate>/`, merged with `python3 tools/vectors.py pack <crate>`, `--fresh` after a whole crate). Record with `python3 tools/vectors.py record [crate]`. It runs every test alone in its own process, live first (old against typed), and records it only if that passes. A digest taken live, beside the old side or beside another test, can differ from a replay: ports keep state across seeds, and tests share the override slots.
  - **Replay:** the default skeleton build (CI), or `SSX3_VECTORS=replay`: typed side only, against `vectors.bin`.
- **CI** runs `python3 tools/vectors.py replay`: every game crate's test binary in replay, with each crate's pending tests skipped. Run the same command locally before pushing (`record` is the oracle version: `vectors.py record`, then `vectors.py pack --fresh`). A PR that changes a recorded outcome on purpose (a fixture, a seed count, a typed function's calls or RAM, a moved layout) records the touched tests again and commits the changed `vectors.bin` in the same PR. A replay failure means the typed behaviour changed: run the test live for the difference. Never record only to make a replay pass.
- **Pending tests:** `crates/<crate>/vectors-pending.txt` lists tests with no recorded outcomes yet. Their fixture still needs data of the real executable (a real vtable, a `.lit4` constant, dlmalloc's state), or a native loop never ends on the synthetic image. Replay skips them. To fix one, the fixture writes what it needs itself; then record the test and delete its line. Never add a test to the list to get past a failure. A new test is recorded in the PR that adds it.
- **Fixtures hold no game data.** `difftest::elf_image` writes a synthetic image (each word a hash of its address), with newlib's constant tables written from their definitions (`library_constants`). In oracle runs, the old bodies' jump tables come from the local `orig/SLUS_207.72`. A fixture that needs a real value writes it itself, and reads no file (`orig/`, `generated/`).
- **Fixtures compute the same bits on every platform** (CI replays on Linux x86_64): no host libm (`difftest::Portable`: `x.psin()`, `x.patan()`, ...), no host NaN stored raw (`difftest::canon(v)`), no `f32::min`/`max` on zeros or NaNs (`difftest::fmin`). See `docs/porting/oracle-vectors.md`, "Fixtures".
- **Slot table.** Tests run with the game's slot table: every port in its override slot (`ssx3_game_base::test_ports!()` in each game crate's root, `ssx3-game` and `ctor` as dev-dependencies). Only the old body under test is generated code. A test may not run an old body outside the harness: replay has none (it panics "generated EE code is not present").
- **The oracle stays local** until typed state and the native work are done (roadmap "Delete the generated code"). After that a new case gets its expected values by hand.

---

## The native loop (typed Rust in place of PS2-shaped code)

Folder layout: this repository and its companions sit side by side in one parent folder, wherever that is: `ssx3-decomp/`, `devvydont-ssx3/`, `peak3-ssx3/`, `ssx3-web/` (and worktrees). Paths below starting with `../` are relative to this repository; the tools find the references there (override with `SSX3_REF`, `SSX3_REF2`).

Goal: remove PS2 semantics one cluster at a time. A **cluster** is the code that owns one PS2 construct: the functions that create, signal or wait on one semaphore, one thread's loop, one interrupt handler, one SIF/IOP exchange, one library (`PS2ExecMan`, `PS2GraphicsMan_EndFrame` and the kick handshake, the SND library, libcdvd and the EA file layer, ...), or a hot goto-style dispatcher. Each rewrite is verified by a **boundary test** against the old register-level body, by the nine events and eight scenarios, and by the replay gate (re-baselined per step). The old body is the authority for what is observable (RAM writes, calls and their arguments, the result); the C++ in `devvydont-ssx3` and Ghidra's decompilation are readability aids. Design and status: `docs/plans/single-loop.md`; writer rules: `docs/porting/native-brief.md`.

The orchestrator (you, in the main session) runs clusters: pick one, split it into writer lists, start subagent writers, verify their work, install, re-baseline, push. Writers only write code and tests; the orchestrator does every build and run.

**Batch validation.** Group several writer lists and dependency clusters into a larger area batch before expensive validation. Compile and audit the completed batch together, then run the full crate tests and runtime gates once for that batch, not once per helper list. Smaller checks are for concrete blockers or failure isolation. Every installed entry still needs its passing boundary and argument proof; keep unresolved entries uninstalled. Prune before the final runtime gate where practical.

### Places and names

- Cluster `N` is one more than the highest in `target/gate/native/` (`nN-*.txt`). Its working directory is `target/gate/native/nN/` (cluster list, dossiers in `ref/`, writer lists `list-nN-W.txt`, logs).
- Milestones are stacked PRs (A main frame function and load chains, B jobs/handlers/native I/O completions, C native sync then the kernel deleted, D ...). A new milestone is a new branch on top of the last; PRs merge in order, merging is the owner's decision.
- The writer brief is `docs/porting/native-brief.md`. `target/gate/` is not in git: if it is gone, rebuild the gate baseline (`SSX3_RAM_DUMP=target/gate/base/ds1.bin SSX3_INPUT=... target/game/ssx3-headless 6000`; copies of earlier baselines go next to it as `ds1-<step>.bin`).

### Before a session

- The branch is up to date and green. After pulling the references (`../devvydont-ssx3`, fallback `../peak3-ssx3`), rebuild their indexes: `python3 tools/refindex.py`.
- Ghidra is open on `SLUS_207.72` with the GhidraMCP plugin (port 8080; check with `mcp__ghidra__get_program_info`). Without it, dossiers of functions with no C++ have no pseudo-C; say so and go on.
- Warnings fail every build (`.cargo/config.toml` denies them, as CI does), and clippy is required: `cargo lint` (CI runs it; the allowed lints and their reasons are `[workspace.lints.clippy]` in `Cargo.toml`).
- Long builds: wrap heavy commands in `caffeinate -s`. **One heavy process at a time** (a build, a test run or a game run), never two in parallel.
- Test runs always log to a file (`cargo test ... > target/gate/<name>.log 2>&1`, never piped through `tail` or `grep` alone) and are watched with Monitor, not polled. Use `-- --test-threads=N` or `--nocapture` as needed.
- No `sed -i` (macOS), no `timeout`; use python for edits in shell scripts.
- Tools for the loop (in `tools/`, not the session scratchpad, which gets cleared):
  - `tlimit.py SECONDS cmd...`: every game run and long build under a time limit (TIMEOUT is a failure).
  - `mkarea.py CLUSTER AREA "DESC" BUDGET`: a new area crate with placeholder modules, registered in the workspace and `ssx3-game`, and the writer lists cut by MIPS byte budget. Excludes addresses already installed by native crates/tables, including named address constants; old `OVERRIDES` alone are not a remaining-work inventory.
  - `native_runs.py OUTDIR [GATE_OUT]`: the nine events, the eight scenarios and the replay gate, one at a time, on copied memory cards. Requires game-update progress; 300 VSyncs without an update fail even with `halted: None`.
  - `guard_runs.sh [OUTDIR]` (typed-state work): the raw-access guard build over the nine events and eight scenarios; prints the raw accesses to typed words it logged, each site with its callers. Run it before the gate when a struct moves.
  - `bisect_typed.py CRATE [EVENT]`: which typed function of a crate makes a run halt (`SSX3_SKIP_TYPED` halving).
  - `argreads.py ELF AUDIT` checks dropped and mismatched arguments. Review every non-`no` pair. A skipped site closes nothing and cannot replace a targeted fake. See [the audit procedure](docs/porting/native-brief.md).
  - `prune_native.py CRATE AREA [--write]`: dry-run deletion of replaced old bodies, const helpers and macro-generated tests, keeping bodies reachable from remaining overrides or direct Rust callers; `--write` applies it. Production bodies/callbacks after inline test modules remain production, not fixtures. Remove dead constants/fakes afterward and verify both tests and the warning-free build.
  - `dead_items.py LOG [--write]`: after a prune, deletes what a `--message-format=short` build log reports dead (imports, constants, statics, functions, macros, fixture-macro rows and whole fixture macro calls). Snapshot the folder first; rerun build and tool until clean; then build the lib too (`#[cfg(test)]`-only users) and gate what only tests use.
  - `census_runs.sh` and `census.py` (typed-state work, `docs/plans/typed-state.md`): a census build counts every guest-RAM access per function and allocation tag over the menu replay, four events and every scenario of `tools/scenarios.py` (about an hour; `SSX3_CENSUS_QUICK=1`: replay and events, about 10 minutes); `census.py PREFIX... --own` (a folder: every run in it) ranks the structs left in guest RAM by their own accessors (the table in issue #217), `--tag TAG` lists one struct's accessors and offsets.
  - `native_batch/` (README there): the batch helpers for large FE-style batches: cut lists (`prepare_fe.py`), normalize
    and close writer candidates (`normalize_candidates.py`, `close_clean.py`), reconcile reviewer decisions with the audit
    (`verify_decisions.py`, `promote_open.py`; accepted assumptions live in `docs/porting/native-accepted-decisions.tsv`),
    fill `TYPED` (`register_qualified.py`), delete dead test-macro rows (`delete_manual_macros.py`) and write the ledgers
    (`make_ledgers.py`). Pairs on a fixture's stand-in virtual target need a real-receiver decision whatever `argreads.py` says.

### Orchestrator

1. **Measure.** What PS2 construct is left, and how much of it runs? Per race run: `SSX3_TRACE_SYSCALLS=1` (the syscall counts: `SignalSema`, `WaitSema`, `CreateSema`, `SetAlarm`, `SifSetDma`, ...) and the guest callers of each (`ra` and enclosing function), `tools/progress.py` (goto-style L1 vs structured L2 bodies), `target/gate/edges.tsv` (the call profile, `sh tools/callprof_wide.sh`, about 15 minutes, only when missing or the replay changed). Write the targets to `target/gate/native/targets.tsv`: construct, callers, calls per run.
2. **Pick.** First ask the user which kind of cluster this is (`AskUserQuestion`), unless they said so when asking: **kernel users** (what keeps a semaphore, thread, alarm or handler registration alive), **hot paths** (by `calls/frame * bytes`), **an area** (`ai,camera`, a unit), or **goto-style dispatchers**. Never pick without that answer. A cluster is the whole caller chain that must change together (a semaphore and every function that signals or waits on it), small enough to finish: about 5 to 20 functions.
3. **Dossiers.** `python3 tools/refdossier2.py target/gate/native/nN/ref $(cut -f1 target/gate/native/nN/nN-all.txt)`: the C++ body with its callees and globals mapped to addresses, or Ghidra's pseudo-C when there is no C++. Add the old Rust body's path and line for each function and the guest-RAM structs it touches (`docs/investigation/structs/`).
4. **Decide the shape before the writers start.** For each construct, one line: what it becomes (a job and `.await` point, a flag, a direct call, a hook, a plain Rust value), which guest-RAM layout must stay (readers that are still register-level), and which register-level callers/callees remain. Semaphores: list creators, signal sites and wait sites first; a handshake between two typed sides becomes a flag or a direct call, with the RAM word kept only while a register-level reader remains. A wait with no other job to run halts with a message.
5. **Writers.** One subagent per list (up to 8 at a time; writers never build, so they do not load the machine), each on the model the list needs (Sonnet for lists with dispatchers or functions of 500 bytes or more, Haiku for small leaf lists), each with a fresh context and exactly this prompt, filled in:

   > You are a subagent (a writer), not the orchestrator. Read `docs/porting/native-brief.md` and follow it. Your file: `<unit file>`. Your functions: `target/gate/native/nN/list-nN-W.txt`. Rewrite them in order, each with its boundary test, then report per function and stop. Never run cargo.

   One writer per file, never two in one. A finished writer is never given a new list (contexts that grow across lists cost far too many tokens); a fix request for its own work goes back to the same writer.
6. **Verify.** One heavy process at a time:
   - build the tests (`cargo test --profile game -p ssx3-game --lib --no-run`, log to a file); fix mechanical compile errors yourself (u32/u64, double borrow, `?` outside a `Flow` function, a `&mut Cpu` kept across an `.await`);
   - run the new boundary tests and the strict tests of the touched units (`SSX3_DIFF_STRICT=args cargo test --profile game -p ssx3-game --features ssx3-game/ee-reference --lib <unit>::`); send semantic failures back to the same writer with the failing output (in `"x vs y"` lines x is the old body);
   - record the touched crates' outcomes (`python3 tools/vectors.py record <crate>`, then `python3 tools/vectors.py pack <crate> --fresh`; each test runs alone in its own process, which recording needs) and commit the changed `vectors.bin` (`docs/porting/oracle-vectors.md`);
   - a writer that cannot find the cause after one round, or a fixture that cannot be bounded: keep the old body installed, say so, and list the function as open. Never leave an override pointing at a function without a passing test.
   - run the [dropped-argument audit](docs/porting/native-brief.md) with a fresh absolute file per binary. Fix real omissions and list unresolved pairs in `docs/porting/<area>-dropped-args.tsv` (callee, name, register, scanner verdict, status).
7. **Install and gate.** Repoint the override table entry to the typed function, `cargo build --profile game -p ssx3 --bins` and `cargo lint` (clippy; warnings fail both, here and in CI), then:
   - the nine events (`SSX3_EVENT=ARA1 BRA2 CRA3 DRA4 ERA5 ASS1 ABA1 BHP1 ABC1:6`, `target/game/ssx3-headless 1600`): no panic;
   - the eight scenarios (`tools/scenarios.py`: a race, a freestyle, an event at each peak, Conquer The Mountain, lodge, fresh card, monkey): no halt;
   - the replay gate `python3 tools/integrate_wave.py gate`: the replay finishes; the RAM differs from the baseline by design (native code charges no cycles, layouts change): keep the old baseline as `ds1-<step>.bin`, record the new one, say so in the PR;
   - the syscall counts of the cluster's construct dropped as planned (write the before and after into `docs/plans/single-loop.md`).
8. **Delete.** First resolve the open pairs in `docs/porting/<area>-dropped-args.tsv` (fix the real ones, mark the rest, delete the file when none are left). When no register-level caller remains, delete the old body (and its generated-oracle test if the oracle no longer applies), the semaphore/thread/handler creation it needed, and the kernel service nothing calls any more (a call to a removed service halts with a message). `cargo fmt --all`, no warnings in `cargo test --profile game -p ssx3-game --lib --no-run`, `cargo build --profile game -p ssx3 --bins` and `cargo lint`.
9. **Finish.** Update the docs the cluster touched (`docs/plans/single-loop.md` status and counts, `docs/plans/roadmap.md` "What is PS2-shaped today", `docs/architecture.md` if the picture changed) and add new writer lessons to `docs/porting/native-brief.md` in the same commit. Commit briefly, push, update the PR description (what changed, counts before and after, what was re-baselined, what is left). The full strict suite (about 50 minutes, log to a file) runs once at the end of a milestone and after a change to shared test code (`difftest`, `fakes`), not per cluster. Then the next cluster. Stop at a pushed point when the session is running out of context or tokens. Format the codebase using `cargo fmt`.

### Writer rules (summary; the full brief is `docs/porting/native-brief.md`)

- You are a subagent. Rewrite only the functions on your list, in order, each with its boundary test; report and stop.
- Edit only your file. Never edit `overrides.txt`, `Cargo.toml`, `lib.rs`, a `mod.rs`, the kernel or `ssx3-ee-rt`. Never run cargo. Never commit.
- Typed signature, typed locals: no `Frame::open`, no `c.g[...]` for locals, no cycle charges. Registers appear only in the thin adapter in the override table and where `gcall`/`gvcall` set them for a register-level callee.
- Guest state that register-level code still reads keeps its address and layout, accessed through named offsets; state only your code uses becomes a Rust value.
- Kernel services become jobs and awaits (`Ctx::sleep`, `Ctx::yield_now`, `Hooks::poll_sema`), owner/depth words, or hook calls; a wait nothing can satisfy halts with a message.
- A `&mut Cpu` is never held across an `.await`.
- One `#[test]` per function from `difftest::fakes::boundary(old, typed, seeds, setup)`: same guest calls and arguments, same RAM outside the stack window, same result; fixtures reach every branch.
- Report per function: rewritten or left (and why), the test and its branches, what was not reproduced on purpose, the kernel services no longer used, anything uncertain.

---

## Tick-rate pass (configurable game rate)

Goal: the game runs correctly at any tick rate (`SSX3_TICK_HZ`, settings "Game rate"), and stays bit-exact at 60. Read `docs/plans/configurable-tick-rate.md` first: the rate switch, the conversion rules, the work order. The inventory is `docs/plans/tick-rate-functions.tsv` (`tools/scan_framerate.py`; the `pool` column maps each load site to its `.lit4` entry). The rate lives in `crates/ssx3-game/src/tick.rs` only.

### Orchestrator

1. **Waves follow the plan's work order** (T1, T2, then T3 by system). One writer per output file; at most four writers; the same machine limits and "one heavy process at a time" as the porting loop.
2. **T1 (classification, no code).** Give each writer up to 50 `.lit4` entries (rows of the inventory, grouped by unit) and one output file `docs/plans/tick/t1-<writer>.tsv` with the columns `entry  site  function  class  reason`. `class` is `STEP` (seconds per tick: follows the rate, the default), `NOT_A_STEP` (1/60 meaning something else, e.g. seconds to minutes for a clock display) or `UNSURE`. Check every `NOT_A_STEP` and `UNSURE` yourself against the code; add confirmed `NOT_A_STEP` entries to `tick::NOT_A_STEP` with the reason as a comment.
3. **T2/T3 (conversion).** Give each writer one unit file (`crates/ssx3-game/src/game/<dir>/<unit>.rs`) and the functions of that unit to convert; never two writers in one file. Every function has a port, so there is nothing to port first; a function the native loop has not typed yet is converted as it is (or after its cluster).
4. **Verify each report yourself:** `SSX3_DIFF_STRICT=args cargo test --profile game -p ssx3-game --lib game::<dir>::<unit>::` (the 60 Hz differential tests must pass unchanged, and the new rate tests), then `cargo build --profile game -p ssx3 --bins`, `python3 tools/integrate_wave.py gate` (must print `GATE: race replay RAM identical to the baseline`, the baseline being the last recorded one), commit.
5. **End of each wave:** `python3 tools/tick_ab.py 120` (two headless runs) and look at the sheets: race clock and course % must agree up to a constant offset; note anything that runs fast or slow in the plan's "Measured" table and turn it into T3 work. Update the plan's status, commit and push.

### Subagent (tick-rate writer)

- You are a subagent. Edit only the file you were given. Never edit `overrides.txt`, `Cargo.toml`, `lib.rs`, `tick.rs` or generated code, and never run cargo.
- Read `docs/plans/configurable-tick-rate.md` ("Conversion rules") and `crates/ssx3-game/src/tick.rs`.
- T1: for each entry, read the function at the site (the hand-written port if `ported` is `yes`, else `generated/ee` and `python3 tools/refsrc.py <name>`) and decide what the loaded `1/60` means there. Write one row per entry. Give a concrete reason for anything that is not `STEP`.
- T2/T3: use only `tick::rate(c)`, `tick::dt(c)`, `tick::ticks_from_frames60(c, n)`. At 60 the code must do exactly what it did: same values, same registers, same cycles, same calls. When the converted expression is not bit-exact at 60, write `if tick::rate(c) == 60 { original } else { converted }`, and put the converted value where the original put its value (same register or memory). Loads from `.lit4` already follow the rate: leave them alone.
- Look for what the scan cannot see in your functions: frame counters and thresholds in frames, `v *= k` decay, `x += (t - x) * a` smoothing, `+= c` per tick, random chances per tick. Leave `n % 3`-style load spreading in ticks.
- Keep each function's differential test unchanged. Add one rate test per converted function: `tick::set_for_test(c, 120)`, write `tick::step_bits(120)` into the `.lit4` entries the function loads, run it twice, and compare the timing quantity with one run at 60 (exact for counters, a small tolerance for floats).
- Report: per function the class or conversion, the tests added, anything left unconverted and why, and anything uncertain.
