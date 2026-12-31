# Roadmap

Goal: a complete decompilation of SSX 3 (`SLUS_207.72`) to Rust that runs natively, then becomes readable, typed Rust, and finally a native port with no PS2 machine emulation (`AGENTS.md`, "Goals").

Order matters: each phase is the safety net for the next one (see "Verification" below).

Legend: 
- ✅ done
- 🟡 in progress
- ⬜ not started

## Where we are

| Layer | Today |
| --- | --- |
| Game logic (EE) | Every function has a hand-written Rust port (13,305; `no-ee.md`); the default build runs no generated body. The ports are still PS2-shaped: register file, guest RAM, PS2 float rules, cycle charges, and about 900 keep the generated body's goto-style control flow ("Port quality" below). The main loop and the load chains are typed async Rust. |
| Kernel | One executor: the game's threads (main, VSync, SND, worker) are async jobs, the interrupt handlers are Rust, SIF RPC, SIF DMA, the EA/SND mutexes and the sound driver's IOP link are direct (`single-loop.md`). Left: the frame-handshake semaphores of the register-level `PS2ExecMan`, `PS2GraphicsMan_EndFrame`, the SND library and libcdvd, alarms, thread/semaphore records. |
| Graphics | Native: the draw functions record typed draws, `ssx3-gfx` (wgpu) renders them. The emulated DMA/VIF/VU1/GS remain only for the reference path (`--features vu1-microcode`). |
| Movies, sound, files, pads, memory card | Native (`ssx3-mpeg`, `ssx3-snd`, `std::fs`, native libpad/libmc). The IOP does not run; the sound driver is called directly from the EE's SND library. |
| Game rate | Configurable (`SSX3_TICK_HZ`), bit-exact at 60: `configurable-tick-rate.md`. |

Detailed status of the native work: `native-rendering.md` (N1-N6). 
Runtime and kernel: `single-loop.md`; review and layout history: `port-architecture.md`.
Open issues: `../investigation/limitations.md`.

## Standing decisions

- **As much hand-written native Rust as possible**, for performance. 
  A register-level port does not count as native: the VU0 library with
  emulated VF/VI/ACC/flags is not what "VU0 in native Rust" means; VU0 call sites become
  typed functions on game data with the same arithmetic.
- **PS2 floats stay exact** where the game's state depends on them.
- **VU1 microcode does not matter**: it lives only in the reference build.
- **wgpu** is the graphics API (no direct Metal, Vulkan or OpenGL backends).
- **No new art** (models, normal maps, materials). Where the native lighting and the
  artists' bake disagree, realistic sun lighting wins; the bake's tone is matched.
- **This repository is for computers** (desktop and the browser); other platforms are
  front ends in their own repositories (`../frontends.md`).
- **Plugins are generic**: SSX Tricky now, On Tour later and community maps without a
  disc, in Rust only (`plugins.md`).

## Phase 1: full static recompilation, playable natively ✅

Everything the game executes is statically translated (EE: 13,306 functions, mostly structured Rust, no runtime decode; VU microprograms; the IOP sound, pad and memory-card modules) and the game is playable at full speed: boot, movies, menus, memory-card save/load, every course and mode scripted in `tools/scenarios.py`. 

History: `../archive/` (recompiler, GS/VU/IOP models, build-time split, coverage).

## Phase 2: "Rust-ify": readable, typed source 🟡

Turn machine-shaped Rust into source a person can read and change.

1. ✅ Names: every function is named (Ghidra passes 1-5,
   `../investigation/naming.md`).
2. 🟡 Types for the core data structures (rider, camera, world, render,
   input, app: `../investigation/structs/`); typed views in `ssx3-game`.
3. 🟡 Hand-written replacements, one verified function at a time (the
   porting loop in `AGENTS.md`; mechanism `../investigation/phase2-overrides.md`).
4. ⬜ Function signatures (arguments/returns from the MIPS ABI) instead of
   the register file at call boundaries (port quality L3).
5. ⬜ Register promotion: guest registers → typed locals, so functions stop
   reading/writing `c.g[...]` internally (L3).
6. ⬜ Replace PS2 idioms with plain Rust where semantics allow (memcpy/memset,
   strings, fixed-point/float helpers), keeping bit-exactness where it
   matters (L4).

Done when the subsystems in phase 3 have clear, typed interfaces.

### Port quality

"Hand-written" is a ladder, and the porting waves climb only its first rungs:

| Level | What the function is | Today (hand-written, 2026-11-26) |
| --- | --- | --- |
| L0 | Generated (machine-shaped Rust) | none: every function is ported |
| L1 | Goto-style transcription: the generated body's labelled loops, labelled blocks or `match pc` state machine, register file, cycle charges, `call_ptr` calls | about 900 functions (about 29,000 lines in the 34 largest dispatchers alone) |
| L2 | Structured control flow (`if`/`loop`/`while`/early return) over the register file, every register, cycle and call still reproduced | about 9,100 functions |
| L3 | Typed signature and typed locals: arguments and results as Rust values, no `c.g[...]` inside | the main loop and load chains, the SND link, the mutexes, the SIF RPC and the interrupt handlers (`single-loop.md`) |
| L4 | Idiomatic Rust: PS2 idioms replaced (memcpy, strings, float helpers), bit-exact only where it matters | none |

`python3 tools/progress.py` prints the L1/L2 split (the counter classifies the
functions of the `OVERRIDES` tables by control flow; it cannot see L3/L4 yet:
extend it when L3 starts). The differential tests against the generated body
keep every level honest, so a conversion is verified exactly like a port.

Order of work (`AGENTS.md`, the native loop): lift the PS2-shaped code that owns kernel services first (it unblocks deleting the kernel), then the hot paths, then the rest, L1→L3 directly where the function is small (the typed form is easier to read than the structured register form). Each rewrite is checked by the boundary oracle against the old body, which stays as the reference until nothing calls it. The call boundary changes with it: `call_ptr`/slot indirection goes away with the signatures.

## Phase 3: native port: move the boundary upward 🟡

Replace hardware models with host implementations at the game's own interfaces, one subsystem at a time:

- ✅ Files → `std::fs` (`../investigation/phase3-files.md`).
- ✅ Sound → native driver and mixer (`../investigation/phase3-sound.md`,
  `ssx3-snd`). The game's DTS speaker mode plays as discrete quad PCM on
  a surround device and folds to stereo elsewhere (`ssx3-audio`, issue
  #347); its S/PDIF and DTS encoder path is not rebuilt. The speaker menu
  also offers 5.1 (the library's DTS 5.1 setup: five speakers and the LFE),
  Headphones (a binaural render of it) and Native Surround (the OS's spatial
  audio). Next: the browser's multichannel output.
- ✅ Movies → native MPEG-2 decoder (`ssx3-mpeg`).
- 🟡 Rendering → the game's draw functions record typed draws, drawn with
  wgpu; higher resolutions, widescreen (`native-rendering.md`: N1, N2 done,
  N3/N4 in progress; design `../investigation/phase3-render.md`,
  `../investigation/n2-render-layer.md`).
- ✅ VU0 microcode → hand-written Rust (`crates/ssx3-vu/src/vu/vu0lib.rs`);
  the translated microcode (`generated/vu`) is only in the
  `vu1-microcode` reference build.
- 🟡 The rest of the PS2 (kernel, DMAC/INTC/timer state, guest RAM):
  `native-rendering.md` N4/N6, `port-architecture.md` task 3.

Done when the game runs without the PS2 hardware models (they stay available for verification until then).

## Delete the generated code (in progress, `delete-oracle.md`)

Goal (`AGENTS.md`): no PS2 machine emulation in the codebase. Every function runs as a
typed port; `generated/ee` (13,306 functions) is deleted, and the recorded outcomes are what is
left of the oracle. The override machinery (`install()`, `f_X` slots) goes next.

1. ✅ Port every function. The generated code is no longer the runtime (`no-ee.md`).
2. ✅ The oracle's future (owner decision, 2026-12-24): **freeze the expected results and
   delete it**, so that `ssx3-ee` and `generated/ee` go completely. Each boundary test's
   generated side becomes recorded vectors (inputs, the calls and arguments, the RAM writes,
   the result) captured once from the current oracle; the typed side is checked against them.
   New fixtures can no longer run against the original code, so a struct or signature change
   that needs a new case is checked against the recorded behaviour, the events, the scenarios
   and the replay gate instead.
3. ✅ Record the vectors, switch the tests to them, delete `generated/ee` and the
   `ee-reference` features (tag `oracle-final`), then the `ssx3-ee` skeleton: the runtime
   holds the function table and the slots (`delete-oracle.md`, stage 3).
4. Remove the slot machinery: ports call each other directly (typed signatures),
   `call_ptr`/`Callee` and the function table go.
5. Delete the PS2 machine layer the generated code needed (`Cpu` register file, guest RAM as
   the game's heap, the VU0/GS/DMA reference models).

Done when no generated EE code and no register-file CPU is left in the repository's build.

The stages: `docs/plans/delete-oracle.md`.

## Native temporal upscaling ⬜

Target MetalFX Temporal on macOS, DLSS 4.5 Super Resolution on Windows and
Linux (RTX/Vulkan), and FSR 4.1.2 on supported Windows GPUs. Native Linux
FSR 4 is contingent on a verified, redistributable runtime. Keep native
resolution as the default; frame generation and browser support are out of
scope.

Split scene and HUD resolution, then build shared depth, motion-vector, and
jitter inputs while validating GPU interop on each platform. Done when the
active scaler and its fallback are verified on real hardware, with GPU
timings and race captures checked for ghosting and HUD sharpness. See
[Native temporal upscaling](../investigation/native-upscaling.md) for the
backend matrix, renderer changes, and acceptance checks.

## Performance ⬜

Profile of the game thread after the single-loop rework (2026-12-01, `SSX3_EVENT=ARA1`, 2400 frames, `samply`; method in the profiling notes of `single-loop.md`). The kernel costs nothing: `reschedule` 0.2%, `run_steps` and `service_events` self 0.1-0.2%, the VSync and worker passes 0.4% and 0.8%. The time goes to game code that was there before:

| Area | Share | Idea |
|---|---|---|
| `ai_update` | 24% | Rider animation and the state tables; look at `anim_controller_evaluate_pose` and `rider_model_blend_anim_pose` first. |
| `nash_gather_visible` | 11% | `nash_cull_node` 5.3%, of it the VU `box_clip` closures 4%: a typed fast path at the call site instead of the VU0 library. |
| Sound (`snd_ee_mix`, `snd_native::run_tick`, SPU2 `render_batch`) | about 17% | The PS2-exact float resampler and `snd_utk_lpc_filter` (3.5% self). Must stay bit-exact against the gate. |
| VU macro ops (`commit_macro`, `madd`, `mul`, `flush`) | about 12% self | ✅ Under 1% by 2026-12-29 (typed state), and gone with #410: no production code runs a macro op. |
| Frame snapshot (`take_snapshot`) | 3.2% | malloc and memcpy of the RAM copy per frame; copy only what the build thread reads. |
| Wait for the depth (`Renderer::depth_of`) | 2.5% | The game thread blocks on the render thread. Pipelining by a frame changes when the game sees the answer: needs care. |
| Per-frame allocations (`RibbonInput::verts_join`, `draw_model`, `bone_batch`) | about 2% | Reusable buffers. |

Rules: every change stays RAM-identical under the gate (or is a pure data-layout change on the render side); profile again after each item.

## What is PS2-shaped today ⬜

The end state is a game with no PS2 semantics: typed Rust over typed state, driven by one loop.
What is left, in the order it unblocks the rest (details and per-run counts: `single-loop.md`):

1. **Kernel users.** ✅ (C3) No game function creates, signals or waits on a semaphore, starts a
   thread, sets an alarm or registers a handler through the kernel: the PS2 system libraries are
   native Rust in `ssx3-game-sys`, and the kernel's thread, semaphore, alarm and
   handler-registration services and records are deleted. The firmware and hardware settings
   are typed calls (`Cpu::firmware`, `Hooks::hardware`, #411): no production code issues a
   syscall (`single-loop.md`, "What is left of the kernel").
2. **Guest RAM as storage.** Locals on guest stacks are gone (#408): a buffer a register-level
   callee receives is lent below `sp` for that call only (`scratch::lend`). Mutex and queue structs in
   RAM, register-level callers of typed callees. Typed state in Rust, with the RAM layout kept
   only while a register-level reader remains. Shared structs move into Rust one at a time once
   every accessor is typed (held accessors are typed first), with their layout kept only as views
   at real boundaries; the guest-RAM census picks them (`typed-state.md`). The first is `cInputPad`: a Rust value
   per pad, flushed into its block only at the RAM dump, on free and in tests. The race objects
   followed (`GameModule`, `AI`, `GameCamera`, then the rider: its base, handler parts, own
   fields and sub-objects, #305). With the script state (#407) every struct of the census is typed
   (#217); guest RAM as the heap itself is #403, done one subsystem at a time: the sound
   library's EE mixer, DSP graph and decoders are owned Rust state (`snd::mixer`, `snd::graph`,
   `snd::utk`, ...; `docs/porting/sound-native.md`), verified by bit-identical WAV captures. The AI cleanup removes 557 replaced bodies;
   nine remain for direct register-level callers. Rider placement keeps only pointer-taking
   callees' ABI buffers in its adapter, not its locals. The library follow-up removes 56
   replaced bodies and their dead helpers; two memory-card helpers, `memcpy` and `strlen`
   now use typed locals in `ssx3-game-lib`. Eleven old library bodies remain conservatively
   rooted by cross-module or test references; the two EH fragments still need caller-chain work.
   Intersection's 174 original entries and 134 inspected callees are native in area crates;
   the cleanup deletes 307 replaced bodies and their dead helpers/fixtures. Among these
   entries, only the allocator's `operator_new_named` old body retains direct Rust callers.
   All 473 omitted-register pairs are resolved, including a conservative call-return recheck.
   The single-bone, matrix-product and spline helpers use typed math with their live
   register/VU compatibility outputs preserved; frame evaluation uses Rust-local trig pairs.
   Scalar sine/cosine are pure typed math, with full volatile compatibility in their adapters.
   The event-freeze repair adds eight app/input/focus entries (316 new entries in n10) and
   rewrites the remaining recursive AI focus collector. Focus boxes, keys and temporary
   collections are Rust values; live manager fields keep their layout. Registered IRQs retain
   their registering global base, and the shared call bridge forwards all eight arguments.
   The final saved-profile 120 Hz Snow Jam menu replay completes 17,900 frames, over 9000
   in the event, without a stall or crash. All nine events, eight scenarios and the replay gate
   pass with advancing updates; the gate is re-baselined. That stack is merged. The remaining
   areas proceed largest-first, starting with fe, with verified chunks published as stacked PRs.
   The front-end foundations add 104 native entries (92 FE and 12 inspected helpers) in
   `ssx3-game-fe`, deleting all 104 replaced old bodies and 18 dead production helpers.
   Four EA-file query wrappers now use Rust-owned optional results; genuine producer/platform
   ABI buffers remain explicit follow-up work. All 258 scoped omitted-register pairs are closed.
   The next FE states chunk adds 178 entries (93 FE and 85 inspected helpers), including
   Rust-owned names, text, vectors, preview values and iterative group input traversal.
   It deletes 174 replaced old bodies and 39 dead production helpers; four bodies remain
   conservatively rooted. Its historical 523-pair audit predates the call-continuation
   scanner correction (#201): 26 of its 79 manual certificates remain unrequalified,
   recorded in `docs/porting/fe-dropped-args.tsv` (incomplete proofs, not demonstrated bugs).
   The bounded menu chunk adds 143 entries (93 FE and 50 inspected helpers; 425 cumulative
   FE-crate entries), removing all 143 replaced old bodies and their dead helpers/fixtures.
   Movie options, archive-mount results and stream/request status now have owned result APIs.
   All 168 pairs attributed to its 143 installed boundaries are qualified; this is not a
   closure claim for the broader 500-test suite. It left 76 assigned-but-uninstalled addresses,
   including proof-dependent callers.
   The larger backend/load-state batch adds 132 entries (125 FE and seven backend
   query/getter entries; 557 cumulative FE-crate entries), including 19 earlier held callers.
   All 676 retained strict FE tests pass. Its 158 installed-boundary pairs are
   qualified in `docs/porting/fe-backend-args.tsv`; concrete query NO-READ proofs
   include each promoted caller's actual continuation, not a blanket return kill.
   Six unsupported prototypes were withdrawn after one repair round; 85 assignments
   remain uninstalled. The cumulative held ledger has 141 unique addresses in
   `docs/porting/fe-held.tsv`; the 26 inherited n12 proof obligations remain explicit.
   It deletes 128 replaced bodies and 23 dead production helpers, keeping four
   bodies for direct callers. The final pruned binary passes nine events, eight
   scenarios, the 6000-frame replay and 17,900 saved-profile menu frames at 120 Hz,
   with advancing race clock/course and no stall/crash; the gate is re-baselined.
   The online/async batch installs 496 of the 568 `feasyncfile` entries (eight new modules; 1,053 cumulative
   FE-crate entries; 1,614 FE entries remain), deleting the 496 replaced bodies and 739 dead helpers. Its 545 strict
   tests, nine events, eight scenarios, the 6000-frame replay and the 17,900-frame menu replay pass, and the replay
   RAM is identical to the previous baseline (these online states are not reached offline). Its 373 decided
   dropped-argument pairs are in `docs/porting/fe-async-args.tsv`; five global receiver-class assumptions are in
   `docs/porting/native-accepted-decisions.tsv`; 72 held entries are in `docs/porting/fe-held.tsv`.
   The popup/keyboard/message-center batch installs 538 of the 590 `fepopupmisc`, `fepopup` and `debugfe` entries (eight
   new modules; 1,591 cumulative FE-crate entries; 1,076 FE entries remain), deleting the 538 replaced bodies and 618
   dead helpers. Its 581 strict tests and the same runtime gates pass with the replay RAM again identical to the baseline;
   its 230 decided pairs are in `docs/porting/fe-popups-args.tsv` and 52 held entries are in `docs/porting/fe-held.tsv`.
   The overlay/HUD/memory-card/event-select batch installs 463 of the 568 entries of eight old units (eight new modules; 613 FE
   entries remain), deleting the 463 replaced bodies and 684 dead helpers. Its 476 strict tests and the same runtime gates pass;
   the replay RAM was re-baselined (20 bytes: stack residue and cycle-derived timing values); its 286 decided pairs are in
   `docs/porting/fe-states-args.tsv` and 105 held entries are in `docs/porting/fe-held.tsv`.
   The remaining-small-states batch installs 318 of the 384 entries of 26 old FE units (eight new modules; 2,372 cumulative
   FE-crate entries; 295 FE entries remain), deleting the 318 replaced bodies and 408 dead helpers. Its 322 strict tests and
   the same runtime gates pass; the replay RAM was re-baselined (259 bytes of guest-stack residue); its 355 decided pair rows
   are in `docs/porting/fe-misc-args.tsv` and 66 held entries are in `docs/porting/fe-held.tsv`.
   The final FE wave installs 17 of the 53 remaining giant FE entries (22,408 of 90,964 MIPS bytes; nine new
   modules; 2,389 cumulative FE-crate entries; 278 FE entries remain), holding 36 entries (18 left legacy, 18 passing
   candidates on rule-4 stack-scratch or receiver/locale provenance), deleting 17 replaced bodies and 42 dead helpers.
   Its 35 strict tests and the same runtime gates pass; the replay RAM was re-baselined (45 bytes of guest-stack
   residue); its 94 decided pair rows are in `docs/porting/fe-final-args.tsv`.
   Credits activation/render, UberTrick button-icon setup and FE module rendering remain
   old until their private vector/vertex initialization is established by bounded fixtures.
   The sound area in `ssx3-game-sound` installs 782 of its 846 assigned entries across 82 modules
   (AsyncSys, BankManager, BankMonitor, StreamSys, SSXAudio, PS2SoundMan, SoundSys and
   WorldTriggerManager), deleting 782 old bodies and the dead helpers/constants/fixtures they
   left. The 64 held entries in `docs/porting/sound-held.tsv` are the entire remaining sound
   inventory (legacy parser/status/sprintf stack scratch and private voice backups). All 547
   non-`no` omitted-register pairs are NO-READ and recorded in `docs/porting/sound-final-args.tsv`.
   Its 827 strict tests, 97 root tests, nine events, eight scenarios, replay gate and 120 Hz menu
   replay pass; the gate re-baselined by 1,122 bytes from the first sound batch
   (`ds1-n20b-before.bin`).
   The dirtysock area in `ssx3-game-dirtysock` installs 648 of its 789 assigned entries across 62
   modules (buddyapi, dnasauth, gamecomm, lobbyapi, lobbyutil, slogin, tags, tagsunk), deleting 648
   old bodies and 768 dead helpers plus the dead constants/imports/statics they left. The 141 held
   entries in `docs/porting/dirtysock-held.tsv` are the remaining dirtysock inventory (legacy
   TagField*/DirtyRpc* stack records, tag buffers built across TagFieldSet*/sprintf/sprintf-family
   calls, cBXString temporaries and RTC/checksum out-words). Its 697 strict tests, 97 root tests,
   nine events, eight scenarios and replay gate pass; the replay RAM is identical to the baseline
   (no re-baseline), and two real dropped lanes were fixed (see
   `docs/porting/dirtysock-dropped-args.tsv`, which closes all 260 non-`no` pairs).
   The object first chunk in `ssx3-game-object` installs 58 of 64 assigned entries across 8 modules (animnode, bucketman, deadfadenode, floatingnode, objnode, spline3d, spring, instancenode), deleting 58 old bodies and 72 dead helpers. The six held entries in `docs/porting/object-held.tsv` are rule-4 legacy-written stack scratch; its 58 strict tests pass, all 33 non-`no` audit pairs are closed in `docs/porting/object-dropped-args.tsv` (13 fixture targets, 20 NO-READ), and the gate re-baselined by 12 bytes (`ds1-n22-before.bin`).
   The second object chunk installs 122 of 128 assigned entries across 8 more modules (effectlink, flagset, flexbridgenode, flexrailnode, instanceman, modifierblock, multiparticle, splinemodifier), bringing object to 180 installed entries (489 remain). Six more rule-4 holds bring the held ledger to 12 entries; 181 object tests pass, all 83 non-`no` audit pairs are closed in `docs/porting/object-dropped-args.tsv` (24 fixture targets, 59 NO-READ), and the gate re-baselined by 420 bytes (`ds1-n22b-before.bin`).
   The third object chunk installs 54 of 58 assigned entries across 8 modules (debouncenode, debouncenode_2, effectlink_2, flagset_2–5, flexbridgenode_2), bringing object to 234 installed entries (435 remain). Four more rule-4 holds bring the held ledger to 16 entries; 236 object tests pass, all 103 non-`no` audit pairs are closed in `docs/porting/object-dropped-args.tsv` after fixing `Debounce_v36` to forward its argument lanes, and the gate re-baselined by 407 bytes (`ds1-n22c-before.bin`).
   The fourth object chunk installs 35 of 40 assigned entries across 8 modules (debouncenode_3/4, flexbridgenode_3, flexrailnode_2–4, floatingnode_2, instanceman_2), bringing object to 269 installed entries (400 remain). Five more rule-4 holds bring the held ledger to 21 entries; 271 object tests pass, all 117 non-`no` audit pairs are closed in `docs/porting/object-dropped-args.tsv` (24 fixture targets, 93 NO-READ), and the gate RAM is identical to the baseline (no re-baseline).
   The fifth object chunk installs 39 of 47 assigned entries across 8 modules (instanceman_3, multiparticle_2, splinemodifier_2–4, railmodifier_3/4/6), bringing object to 308 installed entries (361 remain). Eight more rule-4 holds bring the held ledger to 29 entries; 310 object tests pass, all 132 non-`no` audit pairs are closed in `docs/porting/object-dropped-args.tsv` (24 fixture targets, 108 NO-READ), and the gate re-baselined by 1 byte at 0xe7fc74 (`ds1-n22f-before.bin`).
   The sixth object chunk installs all 94 assigned entries across 8 railmodifier modules, bringing object to 402 installed entries (267 remain). No new holds (29 held total); 404 object tests pass, all 165 non-`no` audit pairs are closed in `docs/porting/object-dropped-args.tsv` (24 fixture targets, 141 NO-READ), and the gate re-baselined by 12 bytes (`ds1-n22g-before.bin`).
   The seventh object chunk installs 223 of 229 assigned entries across 8 modules (railmodifier_12–16, movenode 1–3), bringing object to 625 installed entries (44 remain). Six more rule-4 holds bring the held ledger to 35 entries; 628 object tests pass, all 213 non-`no` audit pairs are closed in `docs/porting/object-dropped-args.tsv` (25 fixture targets, 188 NO-READ), and the gate is re-baselined after the updated validation saves (`ds1-n22i-before.bin`; 126 bytes differ from the previous commit with the same saves).
   The eighth object chunk installs all 9 assigned entries in `movenode_4`, bringing object to 634 installed entries with 35 rule-4 held entries remaining. No new holds; 637 object tests pass, all 221 non-`no` audit pairs are closed in `docs/porting/object-dropped-args.tsv` (33 fixture targets, 188 NO-READ), and the gate RAM is identical to the baseline (no re-baseline).
   The first backend chunk creates `ssx3-game-be` and installs 510 of 519 assigned entries across 41 writer lists, bringing be to 510 installed entries with 9 rule-4 held entries remaining. Deleted 510 old bodies, 628 dead helpers and the dead old-be test scaffolding; 510 be tests pass, all 139 non-`no` audit pairs are closed in `docs/porting/be-dropped-args.tsv` (27 fixture targets, 112 NO-READ), and the gate re-baselined by 12,142 bytes across 1,260 dynamic-state ranges (`ds1-n23a-before.bin`).
   The first main chunk creates `ssx3-game-main` and installs 495 of 510 assigned entries across 55 writer lists, bringing main to 495 installed entries with 15 rule-4 held entries remaining. Deleted 495 old bodies, 656 dead helpers and the dead old-main test scaffolding; 504 main tests and 4,442 root tests pass, all 555 non-`no` audit pairs are closed in `docs/porting/main-dropped-args.tsv` (78 fixture targets, 462 NO-READ, 15 READ false positives), and the gate re-baselined by 13,246 bytes across 2,662 ranges (`ds1-n24a-before.bin`).
   The first render chunk creates `ssx3-game-render` and installs 448 of 468 assigned entries across 67 writer lists, bringing render to 448 installed entries with 20 rule-4 held entries remaining. Deleted 448 old bodies, 127 dead helpers and the dead old-render test scaffolding; 448 render tests and 3,955 root tests pass, all 131 non-`no` audit pairs are closed in `docs/porting/render-dropped-args.tsv` (14 fixture targets, 104 NO-READ, 13 READ false positives), and the gate re-baselined by 764 bytes across 179 ranges (`ds1-n25a-before.bin`).
   The first world painter chunk creates `ssx3-game-worldpainter` and installs 406 of 418 assigned entries across 22 writer lists, bringing worldpainter to 406 installed entries with 12 rule-4 held entries remaining. Deleted 406 old bodies, 69 dead helpers and the dead old-worldpainter test scaffolding; 411 worldpainter tests and 3,544 root tests pass, all 82 non-`no` audit pairs are closed in `docs/porting/worldpainter-dropped-args.tsv` (15 fixture targets, 63 NO-READ, 4 READ false positives), and the gate re-baselined by 3,101 bytes across 586 ranges (`ds1-n26-before.bin`).
   The first visual effects chunk creates `ssx3-game-visualfx` and installs 334 of 351 assigned entries across 53 writer lists, bringing visualfx to 334 installed entries with 17 rule-4 held entries remaining. Deleted 334 old bodies, 133 dead helpers and the dead old-visualfx test scaffolding; 336 visualfx tests and 3,201 root tests pass, all 238 non-`no` audit pairs are closed in `docs/porting/visualfx-dropped-args.tsv` (40 fixture targets, 190 NO-READ, 8 READ false positives), and the gate re-baselined by 354 bytes across 63 ranges (`ds1-n27-before.bin`).
   The first UI chunk creates `ssx3-game-ui` and installs 279 of 289 assigned entries across 23 writer lists, bringing ui to 279 installed entries with 10 held entries remaining (eight rule-4 stack holds and two jump-table fragment entries). Deleted 279 old bodies, 60 dead helpers and the dead old-ui test scaffolding; 291 ui tests and 2,909 root tests pass, all 95 non-`no` audit pairs are closed in `docs/porting/ui-dropped-args.tsv` (32 fixture targets, 58 NO-READ, 5 READ false positives), and the gate re-baselined by 5 bytes (`ds1-n28-before.bin`).
   The first BX chunk creates `ssx3-game-bx` and installs 305 of 325 assigned entries across 23 writer lists, bringing bx to 305 installed entries with 20 held entries remaining (18 rule-4 stack holds, one out-word pair and two async frame loops). Deleted 305 old bodies, 50 dead helpers and the dead old-bx test scaffolding; 310 bx tests and 2,588 root tests pass, all 96 non-`no` audit pairs are closed in `docs/porting/bx-dropped-args.tsv` (3 fixture targets, 76 NO-READ, 17 READ false positives), and the gate re-baselined by 1,410 bytes across 386 ranges (`ds1-n29-before.bin`).
   The first world chunk creates `ssx3-game-world` and installs 266 of 281 assigned entries across 23 writer lists, bringing world to 266 installed entries with 15 rule-4 held entries remaining. Deleted 266 old bodies, 51 dead helpers and the dead old-world test scaffolding; 271 world tests and 2,284 root tests pass, all 168 non-`no` audit pairs are closed in `docs/porting/world-dropped-args.tsv` (5 fixture targets, 152 NO-READ, 11 READ false positives), and the gate re-baselined by 425,083 bytes across 77,755 ranges (`ds1-n30-before.bin`).
   The first segment-loader chunk creates `ssx3-game-seg` and installs 252 of 259 assigned entries across 40 writer lists (11 old units), bringing seg to 252 installed entries with 7 rule-4 held entries remaining. Deleted 252 replaced old bodies and 219 dead helpers plus the dead old-seg test scaffolding; 254 seg tests and 2,030 root tests pass, all 162 non-`no` audit pairs are closed in `docs/porting/seg-dropped-args.tsv` (56 fixture targets, 106 NO-READ, 24 READ false positives), and the gate re-baselined by 14,019 bytes across 3,096 ranges (`ds1-n31-before.bin`).
   The camera/misc/small-leftover chunk extends `ssx3-game-camera` and creates `ssx3-game-misc`, installing 405 of 449 assigned entries across 66 writer lists (192 camera, 213 misc), with 44 rule-4 held entries remaining in `docs/porting/camera-misc-held.tsv`. Deleted 405 replaced old bodies and 114 dead helpers plus the dead old test scaffolding; 370 camera tests and 221 misc tests pass, all 186 camera and 332 misc non-`no` audit pairs are closed in `docs/porting/camera-dropped-args.tsv` and `docs/porting/misc-dropped-args.tsv` (24+180 fixture targets, 162+152 NO-READ), and the gate re-baselined by 114,455 bytes across 34,605 ranges (`ds1-n32-before.bin`).
   The held-entry phase starts with owned results for the producers that keep held callers on guest stacks. The game's printf engine is the pure crate `ssx3-printf`, with the owned `sprintf_bytes`/`sprintf_guest_format` API in `ssx3_game_sys::printf`; `sprintf`, `_sprintf_r`, `vsprintf` and `vsnprintf` run on it without a guest FILE, va_list spill or `vfprintf` call (only `printf` still uses the guest `vfprintf` chain). The gate re-baselined by 92 bytes (`ds1-n34-before.bin`). On those APIs, 22 held FE entries (confirm and keyboard popups, online widget fillers, career-stats pages) are installed (n35); the game's UTF-16 formatter is owned too (`ssx3_printf::wide`, `ssx3_game_sys::wprintf`, n36), and 17 held callers of `UStr_Sprintf`/`UStr_SprintfAsciiFmt` run on it (n37); owned results for the MCManager buffer producers, `cBXString` and an owned local address remain.
   Cluster n47 (#291) installs every remaining held entry (387 typed bodies given tests or argument decisions, 27 rewritten, 7 decided at their real receivers); no `*-held.tsv` ledger is left. The 53 `lbl_*` rows were jump-table fragments (`docs/porting/fragments.tsv`). The replaced old bodies in `crates/ssx3-game/src/game` and their dead fixtures are pruned (`tools/prune_native.py`, `tools/dead_items.py`); the only register-level entries left in old units are the 52 fragments and the three SIF RPC hook adapters at the IOP boundary. Every function runs as a typed port; what is left is the typed state (`typed-state.md`) and items 3-6 below.
3. **Cycle accounting.** Gone from the default build: native code charges none, the machine's
   time is `ssx3_ee_rt::Time` (VBlank, EE timers, the native sound tick and the SIF DMA as named
   durations), only the frame driver and the waits move it, and nothing reads charges (#409).
   `Cpu::cycles` is left for the test harness; the recompiled IOP (`ssx3-iop`, idle in the default
   build) keeps its own counter.
4. **PS2 arithmetic.** PS2 float rules stay bit-exact where the gate needs them (`VuF32`,
   `FpuF32`). No production code runs a VU0 macro op (#410): the VU0 math is typed, the
   microprograms are `vu0lib`'s typed routines, and the VF/ACC/Q values the old code left
   behind are plain storage for the context savers until the VU0 model goes (#412).
5. **Hardware state.** The game reads and writes no DMAC, INTC, timer or VIF register (#411):
   scratchpad transfers are native copies, the EA timer is a tick callback, the flip, the resets
   and the SIF acknowledge are typed calls, and interrupts reach the native handlers from the
   platform's status words. Left: the GS privileged registers and the CSR VSync poll of the
   flip, the reference models behind the typed calls (#412) and the VIF model the frame build
   replays through (`native-rendering.md`, N6).
6. **Oracle and generated code**: see "Delete the generated code".

Done when no guest thread, semaphore, alarm or guest-stack local exists, the register-file `Cpu`
is only the reference build's, and every front end runs the same code (the browser needs no stack
switching: guest threads are plain jobs).

## Verification (applies to every phase)

Runs are deterministic (fixed RTC), so any change can be checked by replaying the scripted race and comparing RAM (the gate) or screenshots byte for byte against the previous build (`../development.md`). 
Hand-written code has differential tests against its generated body. 
Other oracles: PCSX2 via PINE (`tools/pine.py`, `../investigation/tools.md`) and, in the reference build, `vu_diff` captures and `gs_replay` traces.
