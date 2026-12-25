# Development and verification

## Build and regenerate

```sh
cargo setup                                          # fresh checkout: extract, translate EE, VU, IOP into generated/
./target/release/recomp-ee                           # regenerate generated/ee (host-thread form)
cargo build --profile game -p ssx3                   # window + headless
```

Regenerate after editing `crates/ssx3-game/overrides.txt` (a new override
slot) or the recompiler. A change to `ssx3-ee-rt` recompiles all generated
crates (`archive/crate-split.md`).

**Machine limits (8 GB):** one heavy process at a time: a build (`-j 4`) or
one headless run, never two runs or a run during a build. A build chained with
two parallel runs can exhausted swap and the kernel watchdog rebooted. 
Before starting a run, check that no `cargo`, `rustc` or `ssx3-headless` process
 is alive; run bisects one step after the other.

**Time limits:** every game run (events, scenarios, gate) and every other long
command runs under a time limit, so a hang is noticed (a typed function once hung
an event for two hours unseen). macOS has no `timeout`: use a small Python killer
(`subprocess` with `start_new_session=True`, `os.killpg` on expiry, exit 124 and
print `TIMEOUT`). 
Limits from normal run times: an event at 1600 frames about 300 s, a scenario or 
the gate about 900 s. A `TIMEOUT` is a failure: sample the process's stack 
(`sample <pid>`) before killing it.

**Worktrees:** a second working tree shares the main checkout's `target/` (never a
second target directory: about 18 GB), and links `generated/*`, `orig/`,
`target/gate` and the ISO into it (excluded in `.git/info/exclude`). The gate in a
worktree needs `SSX3_ISO` and a copy of `saves/ssx3-mc0.ps2`; without the memory
card the replay differs. One agent session per tree: two sessions running waves in
one tree raced, duplicated writers and pushed without a green suite.

## Running without the generated code

Every one of the game's EE functions has a hand-written port, and no production
code runs a generated body, so the game runs on the hand-written crates alone.
`generated/ee` (the translated game, never committed) is needed only by the
differential tests, which compare each port with its generated body, and by
`SSX3_SHADOW`.

```sh
cargo build --profile game -p ssx3 --bins
# with the real generated code in generated/ee (differential tests, SSX3_SHADOW):
cargo test --profile game -p ssx3-game --features ssx3-game/ee-reference --lib
```

`crates/ssx3-ee` is the EE function table and slots. By default its build script
makes a skeleton of them from `generated/ee-symbols.tsv` (names only; `ee_skeleton.py
dump` refreshes it from the real code): the same API as the generated code, bodies
that panic. The `ee-reference` feature (on `ssx3-game`, `ssx3-engine`, `ssx3`) compiles
the real `generated/ee` instead. Without it the tests that run a generated body panic
(`integrate_wave.py` passes the feature). With the skeleton the replay in `integrate_wave.py
gate` and the `SSX3_EVENT` runs finish and leave the baseline RAM; a body that
still ran would panic with its address. `python3 tools/prod_generated.py --check`
(CI) fails if production code uses a generated body, and the test
`every_function_has_a_port` fails if a function has no registered port.

CI runs from a clean checkout without a disc, extracted assets, or translated
game code. It checks the committed Cargo lockfiles and runs the engine and desktop
frontend unit tests and every game crate's tests. The differential tests run there
without the generated code: they check the outcomes recorded against it
(`crates/*/vectors.bin`, [oracle-vectors.md](porting/oracle-vectors.md);
`python3 tools/vectors.py replay` runs them as CI does). A change to
a recorded outcome records the touched tests again, with the generated code, in the
same PR. The no-game-material check remains separate. The replay gate, the events
and the scenarios need the disc and still run locally.

## Headless runs

`target/game/ssx3-headless FRAMES [--shot-every N]` runs without a window,
deterministically (fixed RTC). Common variables:

| Variable | Effect |
| --- | --- |
| `SSX3_INPUT="frame:buttons:frames,..."` | Scripted pad input (libpad bits: Select 0x1, Start 0x8, Up 0x10, Right 0x20, Down 0x40, Left 0x80, L2 0x100, R2 0x200, L1 0x400, R1 0x800, Triangle 0x1000, Circle 0x2000, Cross 0x4000, Square 0x8000) |
| `SSX3_SHOTS=dir` | Screenshots (with `--shot-every`) |
| `SSX3_RAM_DUMP=file` | The 32 MiB of EE RAM at exit, for A/B comparisons |
| `SSX3_EVENT=BRA2` (`SSX3_RIDER=moby`) | Boot straight into an event, racing at about frame 400 (`crates/ssx3-game/src/event_boot.rs`; codes in `options.md`, `SSX3_EVENT=list`) |
| `SSX3_SKIP_MOVIES=0` | Play the boot movies (headless skips them by default) |
| `SSX3_DEBUG_LENSFX_VIS=1` | The ported light-visibility query (`LensFX_v04`) instead of the native one (deterministic everywhere) |

The reference race: `tools/scenarios.py input p1_race_snow_jam`, or the
classic `1600:0008:8,2000:4000:8,2500:4000:8,2700:4000:8,2900:4000:8,3100:4000:8,3300:4000:8,3500:4000:8,3700:4000:8,4250:4000:8,4600:4000:3000`
to 6000 frames.

To look at or measure one event without the ~4,600 frames of menus, use
`SSX3_EVENT` instead: `SSX3_EVENT=BRA2 SSX3_RIDER=moby target/game/ssx3-headless 2000`
is racing Metro City from about frame 400. Right after the boot load it sets the race up
the way the menus do, and goes to the race load instead of the memory card check, the
title and the front end (`event_boot.rs`), so it is not frame-identical to a menu replay: keep using
the replay for the gate and the scenarios.

## Verifying hand-written code

- **Differential and boundary tests** per function (`cargo test --profile game -p ssx3-game --lib -- <module>::`):
  a port against its generated body (needs `--features ssx3-game/ee-reference`), a typed rewrite against the old register-level body (`difftest::fakes::boundary`) from random states
  (`porting/native-brief.md`, "Tests").
- **Replay gate:** the race replay's RAM must stay identical
  (`tools/integrate_wave.py gate`). The baseline (`target/gate/base/ds1.bin`)
  holds on macOS it was recorded on (aarch64) only. A Linux build replays
  deterministically but ends about 365 KB different (game counters off by one,
  then divergence), most likely because the VU EFU's `sin`/`atan2`
  (`crates/ssx3-vu/src/vu/mod.rs`) use the host libm (the toolchain itself is
  pinned in `rust-toolchain.toml`). Accepted: never compare another platform's RAM
  dumps with it. The fix, if ever wanted: a deterministic EFU (the PS2's polynomials).
- **Scenario harness:** `scripts/scenarios.sh OUT LIST` runs every scenario
  of `tools/scenarios.py` (all races and freestyle events of the three peaks
  with boost and tricks, random menu input, ...) with the ports in `LIST`
  installed and skipped, and compares the RAM; `tools/bisect_overrides.py`
  finds the port behind a difference. It is expensive: run it once, then
  localise each difference with single-scenario runs and fix it under unit
  tests, instead of rerunning the whole harness.
- **Mutation testing:** `tools/mutants.py` makes small changes to a PR's
  hand-written bodies and reruns their tests; a change no test fails on marks
  a line the tests do not check (`porting/mutation-testing.md`).
- **`SSX3_DIFF_STRICT=args`** (unit tests): also compare the arguments of
  every call the function makes (the `calltrace` feature records them);
  `SSX3_DIFF_STRICT=1`: also every scratch register and the call sequence.
- **`SSX3_SHADOW=addr,...|all`:** each call of the listed replacements runs
  the hand-written form and the generated body from the same state and
  reports the first differing registers, cycles or memory
  (`SSX3_SHADOW_FIRST`, `SSX3_SHADOW_EVERY` for sampling; set
  `SSX3_SHADOW_FIRST` high to check every call). The VU0 clip flags are restored
  between the two runs (status and MAC cannot be). Build with
  `--features ssx3-game/shadow-trace` to also compare the calls made, their
  arguments and the cycle each starts at (slows every call; use it to debug a
  port that passes its tests but diverges the race replay: wave 253's
  `RiderAirState_PostUpdate` ran a draw the generated body skips on a branch no
  fixture reached; 404 differing calls shrank to 3 once clip was restored, and
  to 0 once the branch was fixed). Event delivery is off during a shadowed
  call: differences that depend on when an event lands inside a callee show as
  differing call start cycles.
- **Finding a divergent frame:** run the race replay twice (`SSX3_SKIP_OVERRIDES`
  vs installed) with `SSX3_STATE_LOG=path SSX3_STATE_EVERY=5` and compare
  the per-page hashes (`tools/accept.py`'s `read_log`): the first differing frame
  and pages; then `SSX3_RAM_DUMP` at that frame for both and diff the dumps.
- **`SSX3_SKIP_OVERRIDES=addr,...`**, `SSX3_OVERRIDES=addr,...` (only
  these), `SSX3_NO_OVERRIDES=1` (none; this also drops the native draw
  functions, so RAM differs by design). Add `SSX3_CHARGES=1`: generated
  loops wait by charging cycles, which the game does not count as time.
- **Draw functions:** `scripts/draw-check.sh` (`SSX3_DRAW_CHECK=1`) compares
  each native draw function with its generated body per call.

## Porting workflow

`tools/pick_wave.py` (hot functions from a `callprof` profile, optionally one area: `SSX3_FOCUS`),
`tools/refsrc.py` / `refbody.py` / `refdossier2.py` (the matching C++
decompilation, `../devvydont-ssx3`, by address),
`tools/integrate_wave.py` (wire, regenerate, test, build, gate). Profile:
`CARGO_TARGET_DIR=target-prof cargo build --profile game -p ssx3 --bin ssx3-headless --features callprof`,
then `SSX3_CALLPROF=edges.tsv:5000:5300`.

Writer lists: a writer costs about 139k tokens fixed plus about 37 tokens per
MIPS byte, so lists of about 20 small functions (one large function alone)
are the cheapest without a drop in quality. Small model writers skip
about 45% of what they get (long bodies, resumable dispatchers): restage the
leftovers for fresh larger model writers; dispatcher-shaped functions go to the
orchestrator (`tools/port_dispatcher.py`). A three-wave cycle (about 240
picked functions) took 2.5-4 hours including the full suite.

Dead code after deleting old bodies: cargo reports a warning once even when
the library and the test target both have it, so check `cargo test ... --lib
--no-run` and `--tests` separately (dead in both: delete; only in the library:
`#[cfg(test)]`; only in the tests: delete). A dead gated-fake macro invocation
goes whole. `cargo fix --lib` strips imports only the tests use: run
`cargo fix --tests` instead.

## Git and pull requests

- Game material never enters git: `orig/`, `generated/ee`, `generated/iop`,
  `generated/vu`, the ISO, `saves/`, WAVs, RAM dumps, reference screenshots.
  Never force-add an ignored file. CI's no-game-material check guards this.
- Stacked PRs: the repository allows squash merges only and deletes merged
  head branches. Merge a stack in order: retarget the next PR to `main`, squash
  it, then `git rebase --update-refs --onto origin/main <old tip of the merged
  branch> <top branch>` and force-push the rest before the next merge.
- CI follows stable Rust; a new stable release can add lints that fail CI's 
  warning check.

## Finding your way through the game

`scripts/explore.sh OUT "INPUT" FRAMES [FIRST [EVERY]]` takes screenshots
and a contact sheet (`OUT.png`) to map menus and timings.

## Verification builds

The default build has no GS emulation. The emulated GS (`SSX3_RENDER=emu` /
`shadow`, GS captures, VRAM dumps, `gs_replay`, the GS and VIF unit tests)
needs `--features vu1-microcode` (which brings `emu-gs`):
`cargo build --profile game -p ssx3 --features vu1-microcode`,
`cargo test -p ssx3-ps2 --features emu-gs`.

## Releases

Every push to `main` becomes a source-only patch release (`.github/workflows/release.yml`):
the next `vMAJOR.MINOR.PATCH` after the latest `v*` tag, with generated notes and no artifacts.
Add `[skip release]` to a commit message to skip it.

## Native-path switches

| Variable | Effect |
| --- | --- |
| `SSX3_PACKETS=1` | The generated draw functions (building packets) instead of the native ones |
| `SSX3_NATIVE_RENDER_FRAME=0` | The generated `RenderFrame` |
| `SSX3_NATIVE_KICK=0` | The guest DMA kick thread instead of the native one |
| `SSX3_NATIVE_MPEG=0` | libmpeg + the IPU model instead of the native movie decoder; `SSX3_MOVIE_HASH=1` prints a hash per picture (both need the real generated code: `--features ee-reference`, since `sceMpegGetPicture` has no other port) |
| `SSX3_DEPTH_SYNC=0` | Light queries read the latest depth instead of the frame two back |
| `SSX3_PACKETLESS_SKIP=Name,...` | Keep these draw functions generated |
| `SSX3_CLIP_DEPTH=0` | The GPU programs' GS depth written per pixel by the fragment shader (exact to the GS's depth rules) instead of from the vertices (clip distances, unclipped depth; ~1.6 ms a frame faster at 1080p, a few pixels differ where surfaces meet). Without the device features the renderer uses the per-pixel path anyway |
| `SSX3_GFX_KEYED=0` | No keyed pipelines: every draw takes the generic pipeline, whose fragment stage branches on the batch's uniforms. A keyed pipeline has that state compiled in and takes less GPU time; on Metal some of its pixels differ, mostly by one level, where a blend rounds a tie |

## Diagnostics

`SSX3_BENCH=from:to` (headless: wall time per frame over those frames,
with the render thread's stages, its GPU wait and the passes, snapshots and
draws per frame; Metro City is the heaviest course:
`SSX3_EVENT=BRA2 SSX3_TICK_HZ=120 SSX3_RENDER_SIZE=1920x1080 SSX3_BENCH=1000:3600 target/game/ssx3-headless 3600`),
`SSX3_MMIO_PROFILE=1` (hardware registers the game touches),
`SSX3_FRAME_ISSUES=1`, `SSX3_FRAME_DUMP=n` (+ `gfx_replay`),
`SSX3_TRACE_THREADS`, `SSX3_TRACE_SYSCALLS`, `SSX3_TRACE_SIF`,
`SSX3_WAV=file` (audio). Runtime misses (untranslated code) are appended to
`generated/entries.txt`; rerun `recomp-ee`.

## What the disc contains

| File | Purpose |
| --- | --- |
| `SYSTEM.CNF` | Boot config: `BOOT2=cdrom0:\SLUS_207.72;1` |
| `SLUS_207.72` | The executable: ELF32, little-endian, MIPS R5900, stripped |
| `DATA/` | ~2.3 GB of level and asset archives |
| `NETGUI/` | ~8 MB network UI |

Image base `0x00100000`, entry point `0x00100008`, 93 segments; `.vutext`
(`0x0042e590`) holds the VU1 microcode. The ELF is stripped, but it was built
with `-ffunction-sections`, so its `.gnu.linkonce.t.*` section names still
carry mangled C++ symbol names.

## Analysis in Ghidra

Optional: the function inventory (`generated/functions.tsv`) is committed.

1. Import `orig/SLUS_207.72` as an ELF.
2. Set the language to `r5900:LE:32:default` from
   [ghidra-emotionengine-reloaded](https://github.com/chaoticgd/ghidra-emotionengine-reloaded)
   (plain MIPS does not decode EE instructions).
3. Run Analysis → Auto Analyze.
4. `tools/import-ghidra-names.py` imports the project's names; with the
   GhidraMCP plugin running, `tools/export-ghidra-functions.py` writes them
   back to `generated/functions.{json,tsv}`. See
   [`investigation/tools.md`](investigation/tools.md).
