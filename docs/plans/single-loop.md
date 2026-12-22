# Single loop: the game without guest threads

Goal: the game is `loop { tasks(); main_frame(); }` in typed Rust. No register-file
continuations, no guest stack frames as storage for locals, no kernel thread, semaphore or alarm
services, no guest-RAM mutex structs. The branch stack is #127 (no host threads) → #129
(milestone A) → #131 (B) → #133 (C1, C2), merged in that order; C3 (the kernel deleted) is
`feat/native-c3`.

History in one paragraph: the kernel used to run the game's seven threads as coroutines, then as
nested calls that unwound at registered waits, then as native "tasks" and "step threads". All of
that machinery (coroutines, `threads.rs`, `corosensei`, the `StackSwitcher`, tasks, resume arms,
`NATIVE_THREAD_ENTRIES`, the priority scheduler) is deleted. `git log` has it.

## Decisions (owner)

- **Time model: new.** Native code charges no cycles. One call of the main frame function is one
  VSync; game time is frames over the game rate. Code that is still register-level keeps the
  cycle counter, advanced by a fixed budget per frame, for the remaining cycle-based consumers
  (SPU2, timers).
- **The gate is re-baselined per step**, old copies kept in `target/gate/base/` (`ds1-*.bin`),
  said in the PR. Equivalence is judged by the nine events, the eight scenarios, the replay
  without a halt, and screenshots.
- **Uncovered paths** (online, movies, USB keyboard, some memory card flows) halt with a message
  and are listed as work, not converted blind.
- **Hybrid style.** Long sequential chains are `async fn` on one small executor the frame driver
  polls (no tokio, no wakers); the per-frame main function is a plain function.

## Design

- **Executor** (`ssx3_ee_rt::exec`): single-threaded, polled by the frame driver
  (`kernel::run_steps` → `poll_jobs`, repolled while `kernel.signals` changes). A job is an
  `async fn(Ctx)`. `Ctx::cpu(&mut self)` borrows the context, so a `&mut Cpu` can never be held
  across an `.await`. Each job owns a register file (`Regs`, including pc and depth), swapped in
  for a poll, so register-level callees keep working. Suspension points: `Ctx::sleep(frames)`,
  `Ctx::yield_now()`, a semaphore through `Hooks::poll_sema`. `Ctx::child()` runs a nested job.
- **Typed guest calls** (`ssx3-game-base/src/call.rs`): `gcall(c, addr, args)` forwards up to eight
  words, zeroes unlisted a0-a3, and preserves unspecified t0-t3 for manually prepared ABI bridges;
  `gvcall(obj, vtoff, slot, args)` calls a gcc 2.9x vtable slot
  (`{i16 delta; i16; u32 fn}`). The EE ABI passes eight register arguments (a0-a3, t0-t3), the
  ninth at the caller's `sp+0`.
- **Threads are jobs.** `register_thread_job(entry, job)`; `StartThread` of a registered entry
  spawns the job with the thread's gp and stack and its argument in `a0`. The kernel schedules
  nothing: a job that blocks outside a poll hook, or is preempted, halts with a message.
  VSync, SND, the worker and main are jobs (`game/bx/loopjobs.rs`, `mainjob.rs`).
- **Interrupt handlers are Rust** (`game/bx/handlers.rs`, `kernel::register_native_handler`,
  `kernel::run_handler`): SND vblank, renderer vblank start and VIF1 DMAC, ExecMan vblank end,
  VIF1, VU1, the library tick (EATimer), the SIF command interrupt and the sound driver's
  user-command-1 handler. Registered INTC/DMAC handlers retain their registering GP; delivery
  restores the interrupted host context instead of inheriting an idle job's global base.
- **Typed libraries**: SIF RPC bind, call and check-status (`game/lib/sifrpc.rs`, answered
  directly by `Hooks::sif_rpc`/`sif::native_rpc`, since every HLE server finishes at once),
  `sceSifSetDma`/`sceSifDmaStat` (the same hook), the EA and SND mutexes and `EAThread_Yield`
  (`game/lib/mutex.rs`: the owner and depth words only), the sound driver's transfer queue and
  command handler (`game/lib/sndlink.rs`), `EAFile_DelayTicks` (advances the clock, delivers the
  events due).
- **Boundary oracle** for typed rewrites (`difftest::fakes::boundary(old, typed, seeds, setup)`):
  deterministic fakes (`fake_det`: a call's result depends only on its index and target); compares
  the guest calls (same targets, same arguments, trailing zero arguments ignored) and the RAM
  outside the stack window against the old register-level body. The old bodies stay as the
  references until nothing calls them.

## Status

| milestone | what | status |
| --- | --- | --- |
| A (#129) | The main frame function and the load chains are typed `async` bodies: `GameModule_Load`, `AI_Init`, `AI_CreatePlayers`, `Rider_Load`, `InitLoadScreen_Enter`, `SSXApp_BootLoad`, `ssx_LoadNetModules`, crt0, `ssx_main`, `cAppMan::run`, `cAppMan::mainLoop`, the frame wait. Boundary-oracle tests (5). | ✅ |
| B (#131) | VSync, SND and the worker are jobs; eight interrupt handlers are Rust; `PollSema` for jobs is a direct count check (1.1M → 1.7k syscalls per race run); SIF RPC is typed and direct (CreateSema 158 → 29). | ✅ |
| C1 (#133) | EA/SND mutexes and `EAThread_Yield` native (per race run `GetThreadId` 213k → 12, `SignalSema` 85k → 4.7k, `WaitSema` 82k → 1.5k, `RotateThreadReadyQueue` 21k → 0). | ✅ |
| C2 (#133) | The sound driver's link to the IOP is direct: `sceSifSetDma`/`DmaStat` through the hook (no syscall), `SND_SifSetDma`, `SND_SifDmaStartNext` typed (the upload command is answered by the native driver, no packet), and the driver's replies (tick, upload done) are queued natively and delivered to a Rust `SND_SifCmdHandler` when interrupts are on (no packet, SIF DMA or DMAC interrupt). libpad has no SIF traffic left to move: the pad buffers are written into guest RAM by the machine each VBlank, and `libpad_SendActDma` goes through the typed `sceSifSetDma`. With the recompiled IOP (`SSX3_IOP=1`, `SSX3_SND=iop`) the hooks decline and the packet path runs. | ✅ `SSX3_EVENT=ARA1`, 1600 frames: SIF command packets to the machine 451 → 3, IOP→EE packets 2867 → 1; audio unchanged in kind (25.8 s of non-silent output). Nine events and eight scenarios clean; gate re-baselined (old copy `ds1-c1.bin`). |
| C3 | The kernel users are native Rust in the new crate `ssx3-game-sys` (153 functions: the execution manager's frame handshake, the graphics manager's kick, libcdvd, the EA file layer and EA threads, sceFs and the malloc lock, libmc, libusbkb, libkernel's setup, the SND driver's setup): semaphores are counters in typed machine state (`Cpu::state`, `Cpu::wake`) or nothing (locks), threads are jobs (`Hooks::start_job`), handlers are routed by `Hooks::add_handler`/`remove_handler`/`irq_enable`, the kick is `Hooks::kick`. The kernel's thread, semaphore, alarm and handler services, the `Thread`/`Context`/`Sema`/`Alarm` records, the scheduler remains, inert threads and the custom syscall table are deleted; those syscalls halt. Boundary oracle across the kernel boundary: `fakes::boundary_mapped` with `kernel_map`. | ✅ Per race run (`SSX3_EVENT=ARA1`, 1600 frames) the syscalls went from 13.6k (`SignalSema` 4689, `iSignalSema` 3103, `PollSema` 1655, `WaitSema` 1531, `ReferThreadStatus` 71, `CreateSema` 29, `CreateThread`/`StartThread` 7, `AddIntcHandler` 6, ...) to init and hardware settings only: `SetGsCrt` 1, `InitMainThread` 1, `InitHeap` 1, `EndOfHeap` 3, `GetOsdConfigParam` 7, the SIF registers 23, `GsPutIMR` 1, `Deci2Call` 1, and `FlushCache` 2422 (the SND thread's register-level pass). Nine events and eight scenarios clean; the gate re-baselined (old copy `ds1-c2.bin`; 161 bytes differ: kernel id words, thread/semaphore parameter blocks, stack leftovers). |
| Libs (n3-n5) | The PS2 system libraries, the compiler runtime and C library, and the SND library are native Rust in `ssx3-game-sys` (n3: 432 functions of libkernel, SIF, DMA, libgraph, libpad, scf, deci2, the EA file layer and library, libusbkb, libcdvd, libmpeg; n4: the compiler runtime and C library; n5: 489 functions of the SND library: core API, configuration, channels, effects, DSP chain, sample decoders, EE mixer and its thread pass, streams, speech, DTS encoder). Each with a boundary test against the generated twin; the old register-level bodies are deleted. | ✅ Per race run the syscalls are init and hardware settings only (`SifSetDma` 2487 and `SifDmaStat` 63 from the typed `sceSifSetDma`/`DmaStat`, the SIF registers, `SetGsCrt`, `GsPutIMR`, `InitMainThread`, `InitHeap`, `EndOfHeap`, `GetOsdConfigParam`, `Deci2Call`); `FlushCache` from the SND pass is gone. Nine events and eight scenarios clean; the gate re-baselined per step (copies `ds1-n3a`, `ds1-n3b`, `ds1-n4a`, `ds1-n4b`; n5 differs from n4 in about 2.4k bytes: timing, and the register leftovers `SPCH_QueueEvent` no longer copies into a request's unused argument words). |
| Areas (n6) | Eleven game areas are typed Rust in their own crates (`ssx3-game-<area>`, 979 functions): path, scripter, camera, replay, util, wscript, movie, animation, input, luno, mem. Each with a boundary test; the old bodies of path, luno, mem, animation and input are deleted. `LunoVM_Execute` lets time pass on a backward jump and halts with a message on a loop that never ends. Debug aid: `SSX3_SKIP_TYPED` (docs/options.md). Open: `RiderModel_BlendAnimPose`, `RiderModel_Setup`, `WScriptMan_FocusLeave`, three MCManager states. | ✅ Nine events and eight scenarios clean. Bugs found in-game and fixed: arguments the boundary oracle could not see dropped (`WScriptMan_CallFunc`, `WorldState_Write`, `Replay_BeginHighlight`), and a stack buffer smaller than the old frame (`ScriptMovie_Open`). An audit of all eleven crates (`SSX3_DIFF_ARGS_AUDIT`, callee register use from the disassembly, buffer sizes against the old frames) found one more deviation, kept on purpose: `WScriptMan_CollectItem` passes 0 where the original passes a stale register. Gate re-baselined (copy `ds1-n5`; 26.5k bytes differ: timing). |
| Areas (n6b) | The rest of the camera (72 functions), replay (`replaycache`, 75), scripter (`ssxscriptengine`, 172) and util (`menu`, 66) units, one crate per stacked PR, in new modules `<unit>_<k>.rs`. A forwarding thunk that loads its target into an argument register was found by the oracle (`MenuSysGroupItem_PageForwardV03`/`V04`). Found on the way: `tools/export-ghidra-boundaries.py` did not page (the plugin answers at most 2000 instructions), so functions longer than that lost their straight-line tails in the generated code and in the ports made from it: `ScriptObjCam_BuildMatrixFromScript` (the algorithmic camera's X rotation) and `Emitter_ComputeDescBounds` (a bounds fold); fixed, with the shards kept as `generated/ee-symbols.tsv` records them. | ✅ Crate tests, the dropped-argument audit, nine events and eight scenarios clean; gate re-baselined (copy `ds1-n6`; 556 bytes differ: timing). |
| Areas (n7) | The ai area as its own crate `ssx3-game-ai` (566 installed entries in 10 units and 94 modules; the original report counted 447), each with a boundary test (593 tests). Found on the way: `RiderMetrix_UpdateTrickHUD` dropped the delay-slot `ShowHUDText` argument 4. The argument audit fixed `SectionMan_FindLogicalSection` from two AI paths, `GameModule_GetSplashManager`, `RiderMetrix_GetRecoveryBoost`, `RiderMetrix_AwardBonusPoints`, `RiderMetrix_AwardPoints` and `Rider_OnSplitMarker`; the section argument caused every run to halt, found with `tools/bisect_typed.py`. The open audit pairs and old bodies are handled by n8. | ✅ Crate tests (strict args, 593), nine events and eight scenarios clean; gate re-baselined (copy `ds1-bp2`; 672k bytes differ: the AI runs every frame and charges no cycles now). |
| Cleanup (n8, #190) | AI old-body cleanup and the expanded callee audit. All 133 original pairs and 168 newly exposed pairs are resolved by hand (301 unique pairs); the open-pairs file is deleted. Fixed previous-state forwarding in `RiderBase_EnterMainState` and animation-id forwarding in `AnimController_GetCurrentAnimLength`, each with a failing-before/passing-after fixture. Of 566 AI entries, deleted 557 old bodies; nine remain for direct callers. Added 71 typed audit callees and deleted 68 of their old bodies (three C-library bodies retain direct callers): 625 replaced bodies deleted in total, plus dead helpers and fixtures. Rider LOD, visibility, model rendering and placement use typed locals; visibility no longer invokes VU0. Three inspected functions remain open: `Rider_HandleImpact`, `cBoardSparkFX_ctor`, `CameraTriggerMan_UpdateForRider`. | ✅ 595 strict AI tests, 90 targeted boundary/coverage tests and 15 tool tests pass; native binaries and test compilation have no warnings. Nine events, eight scenarios and replay finish without a halt. Gate re-baselined (old copy `ds1-n8-before.bin`; 860,754 bytes differ). No kernel service is changed by this cleanup. |
| Area lib (n9, #191) | Constant-aware inventory found 63 of 67 legacy entries already installed by `ssx3-game-sys`, including `_dtoa_r` and `_gcvt` (the old open list was stale). Two memory-card helpers and the inspected `memcpy`/`strlen` callees are now native in `ssx3-game-lib`. Deleted 56 replaced old bodies and their dead helpers/fixtures; eleven old library bodies remain conservatively rooted by cross-module or test references. The two EH fragments remain dedicated caller-chain work. `mkarea.py` now excludes installed native tables instead of scheduling duplicate rewrites. All three scanner-unknown argument pairs are resolved by hand as unused incoming registers. | ✅ 12 new strict boundaries, 40 retained library/coverage tests, 228 system-library boundaries and 14 tool tests pass; production and test compilation have no warnings. Nine events, eight scenarios and replay finish without a halt. Gate re-baselined (old copy `ds1-n9-before.bin`; 94,244 bytes differ). No kernel service changed; no syscall-count reduction planned. |
| Area intersect (n10, #193) | All 174 original entries and 108 inspected callees are native in `ssx3-game-intersect`. Another 26 inspected callees are in mem (13), wscript (5), util (6), replay (1) and animation (1). Eight app/input/focus entries bring the total to 316 new installed entries; the existing AI focus traversal is also native. Typed bicubic grid math replaces VU0 execution, retaining compatibility outputs for legacy readers. The app frame handshake and both focus walks/full update use typed state and Rust-owned scratch collections. Deleted 315 replaced registered bodies, the PS2-shaped AI traversal and dead helpers/fixtures. Only `operator_new_named` retains an old body among the original 308 entries for direct Rust callers. | ✅ All 473 scoped intersection argument pairs are closed (431 conservative scanner `no`, 42 manual proofs), plus four focus notification pairs. Final strict native/PS2 runs: 4296 passed, one pre-existing ignore; focused strict root checks: nine passed after the full root run's sole inventory failure was fixed. Production and default test compilation have no warnings. Nine events, eight scenarios and the 6000-frame replay pass with advancing game updates. The saved-profile 120 Hz menu replay completes 17,900 frames, over 9000 in Snow Jam, without a stall or crash. Gate re-baselined: 69,054 bytes differ from `ds1-n10-before.bin`; the invalid no-halt-only baseline is separately retained as `ds1-n10-stalled.bin`. No kernel service removal or syscall-count reduction is claimed. |
| FE foundations (n11) | First front-end chunk in `ssx3-game-fe`: 104 new entries (92 FE, 12 inspected UI/render/FX/hash helpers), covering screen and state lifecycle, event and multiplayer selection, circuits, transitions, bonus material, the custom-state factory/dispatcher and rider previews. Deleted all 104 replaced old bodies and 18 dead production helpers. Four existing EA-file query wrappers now consume Rust-owned optional results, preserving alias-sensitive compatibility stores; the producer/platform ABI buffers remain follow-up work. Pruning now recognizes production bodies and callbacks after inline test modules. | ✅ 104 strict FE boundaries, 120 strict EA-file boundaries, 1984 retained root/coverage tests and 17 pruning-tool tests pass. All 258 omitted-register pairs are closed (224 scanner `no`, 34 manual proofs). Production binaries and default test compilation are warning-free; formatting and the production generated-code check pass. Nine events, eight scenarios, the 6000-frame replay and the saved-profile 120 Hz menu replay (17,900 frames, over 9000 in Snow Jam) pass with advancing updates and no stall/crash. All cards are copies. Gate re-baselined: 239 bytes differ from `ds1-n11-before.bin`. No kernel service changed; no syscall-count reduction is claimed. |
| FE states (n12) | 178 new entries (93 FE, 85 inspected helpers; 282 cumulative entries in `ssx3-game-fe`): audio options, character setup, debug keyboard, rider biography/detail, rewards and the bounded credits lifecycle; profile, preview, popup, music and UI/text caller chains. Names, UTF16 strings, vectors, preview values and layout rectangles are Rust values. Group input uses an iterative Rust cursor stack, with an on-demand pointer ABI bridge only for unknown extensions. Deleted 174 replaced old bodies and 39 dead production helpers; four bodies remain conservatively rooted. | ✅ 287 strict FE tests and 1855 retained-unit/coverage/layout tests pass. All 523 omitted-register pairs are closed (444 scanner `no`, 79 manual proofs). Final reference/default test compilation and production binaries are warning-free; formatting and the production generated-code check pass. Nine events, eight scenarios, the 6000-frame replay and the saved-profile 120 Hz menu replay (17,900 frames, over 9000 in Snow Jam) pass with advancing updates and no stall/crash. All cards are copies. Gate re-baselined: 3226 bytes differ from `ds1-n12-before.bin`. Three private-vector initialization paths remain old/open below. No kernel service changed; no syscall-count reduction is claimed. |
| FE menus (n13) | 143 new entries (93 FE, 50 inspected helpers; 425 cumulative FE-crate entries): the bounded autosave-popup, menu/overlay/lodge/store/character-selection support and audio/input/asset chains. Movie options, archive-mount results and stream/request status have owned result APIs. All 143 replaced old bodies are deleted, with dead helpers, constants and fixtures. Unsupported caller/proof dependencies remain uninstalled, not normalized away. | ✅ 500 strict FE tests, 251 strict provider tests and 3541 retained-root/coverage/layout tests pass. All 168 installed-boundary argument pairs are qualified (131 scanner `no`, 37 manual proofs); broader inherited debt and 76 uninstalled assignments are recorded below. Final reference/default test compilation and production binaries are warning-free; formatting and the production generated-code check pass. Nine events, eight scenarios and the 6000-frame replay pass before pruning; the final rebuilt binary passes the 17,900-frame saved-profile 120 Hz menu replay, over 9000 frames in Snow Jam, without a stall/crash. All cards are copies. Gate re-baselined: 2598 bytes differ from `ds1-n13-before.bin`. No kernel service changed; no syscall-count reduction is claimed. |
| FE backend/load states (n14) | A larger 198-assignment batch installs 132 entries (125 FE and seven backend query/getter entries; 557 cumulative FE-crate entries): concrete backend queries, bounded load/game/profile/rule/lodge states and 19 previously held menu callers. Clear-color input is a Rust value. Deleted 128 replaced old bodies, 23 dead production helpers and dead fixture/import chains; four bodies remain rooted by direct callers. | Complete: 676 strict FE boundaries and 1231 retained-root/cleanup tests pass; all 158 installed-boundary argument pairs are qualified (117 scanner `no`, 41 manual proofs). Final reference/default test compilation and production binaries are warning-free; formatting and the production generated-code check pass. Nine events, eight scenarios, the 6000-frame replay and the final 17,900-frame saved-profile 120 Hz menu replay pass after pruning, with advancing updates and no stall/crash. Gate re-baselined: 217 bytes differ from `ds1-n14-before.bin`. Six unsupported prototypes were withdrawn after one repair round; 85 assignments remain uninstalled and the cumulative held ledger has 141 unique entries. No kernel service changed; no syscall-count reduction is claimed. |
| FE online/async states (n15) | The complete `feasyncfile` unit as eight new modules in `ssx3-game-fe` (`feasyncfile` ... `feasyncfile_8`): AsyncFile and FEAsyncManager, the NetFEState family and its online states (messenger, chat room, account/persona creation, net config and card scan, lobby, quick play, online main menu, agreement), challenge and popup states. 496 of 568 assigned entries (100,712 of 143,164 MIPS bytes; 1,053 cumulative FE-crate entries) are installed; the other 72 are held in `docs/porting/fe-held.tsv` (33 left legacy by their writers: legacy-produced stack buffers, the kernel-shaped `AsyncFile_Shutdown` wait; 39 open: callee-written guest-stack scratch, four private guest-stack temporaries, unproven receiver pairs). Deleted the 496 replaced old bodies and 739 dead helper bodies plus about 1,100 dead constants, imports and statics: the old unit shrinks from 125,737 to 51,588 lines. | Complete: 545 strict boundary tests (each run individually with the argument audit) and the 676 earlier FE tests pass; 101 root tests (port inventory included) pass; default and reference test builds and production binaries are warning-free. Nine events, eight scenarios and the 6000-frame replay pass; the saved-profile 120 Hz menu replay (17,900 frames, last sample 17,880) reaches Snow Jam with clock 00:37 -> 01:19 and course 14% -> 28%; the card is unchanged. The replay RAM is identical to the n14 baseline (0 bytes differ: these online, network and async states are not reached offline), so nothing is re-baselined and the boundary tests are the real validation. Dropped-argument audit: 971 unique pairs (955 after repairs); 465 needed a decision (367 on real callees, 98 on fixture targets). Seven reviewers decided them: NO-READ by path-complete liveness proofs over the ELF (class families, jump tables, localisation formats read from the AMER `.LOC` files), 10 typed bodies changed to pass the exact old lane. Five global assumptions are recorded in `docs/porting/native-accepted-decisions.tsv` and the ledger `docs/porting/fe-async-args.tsv` (373 rows). A gap found on the way: pairs on the fixture's stand-in virtual target `0x200ac0` got a meaningless scanner `no`; 14 entries were re-decided against the real receivers. No kernel service changed; no syscall-count reduction is claimed. |
| FE popup, keyboard and message-center states (n16) | The old `fepopupmisc`, `fepopup` and `debugfe` units as eight new modules in `ssx3-game-fe` (`fepopups` ... `fepopups_8`): `cFEPopupConfirm` and its layout helpers, `cKeyboardPopup`, MessageCenter and its OV overlay, UIInputBase/FEUIInput wrappers, the debug lobby menu, the online reward-gallery, stats, room and persona states. 538 of 590 assigned entries (68,136 of 100,868 MIPS bytes; 1,591 cumulative FE-crate entries) are installed; the other 52 are held in `docs/porting/fe-held.tsv` (9 left legacy by their writers: uninitialised stack buffers, the two giant debug renderers; 43 open: callee-written guest-stack scratch, output-provenance frontiers, a register memento, menu-slot pairs no scan closed). Deleted the 538 replaced old bodies and 618 dead helper bodies plus about 1,050 dead constants, imports and statics: the three old units go from 82,762 to 35,705 lines. | Complete: 581 strict boundary tests (each run individually with the argument audit; after the repair rounds) and the 676 earlier FE tests pass; 105 root tests (port inventory included) pass; default and reference test builds and production binaries are warning-free. Nine events, eight scenarios and the 6000-frame replay pass; the saved-profile 120 Hz menu replay (17,900 frames, last sample 17,880) reaches Snow Jam with clock 00:37 -> 01:19 and course 14% -> 28%; the card is unchanged. The replay RAM is identical to the n15 baseline (0 bytes differ: these popup and online states are not reached offline), so nothing is re-baselined and the boundary tests are the real validation. Dropped-argument audit: 702 unique pairs after repairs; 338 needed a decision (228 on real callees, 110 on fixture targets, 49 of the real ones already proved in n15). Eight reviewers decided them: 460 NO-READ rows, 13 FIXED (typed bodies now pass the exact lane), 18 open. All 230 decided pairs on the installed boundaries are in `docs/porting/fe-popups-args.tsv`; the accepted global assumptions of n15 are in `docs/porting/native-accepted-decisions.tsv`. No kernel service changed; no syscall-count reduction is claimed. |
| FE overlay, HUD, memory-card and event-select states (n17) | The old `ovstatereplay`, `ovstatepause`, `festatecharequipdetail`, `fememcardcallbacks`, `festateoptions`, `festaterewards`, `ovstatehud` and `uitemplatemap` units as eight new modules in `ssx3-game-fe` (`festates` ... `festates_8`): the HUD/overlay state base and its static tables, the EventSelect family, the options, options-HUD and options-sound states, CharEquip, MemCardUI and MemCardStateBase, BoltFileIndexManager and the BoltFile cache, the reward gallery states, the replay menu and the in-game error, rival, save-replay and BE-options screens. 463 of 568 assigned entries (155,028 of 238,840 MIPS bytes) are installed; the other 105 are held in `docs/porting/fe-held.tsv` (93 left legacy by their writers: callee-written stack scratch, 47 label fragments of the old replay overlay unit, VU0 chains, or not attempted for budget; 12 open on callee-written scratch or on receivers no scan closed). Deleted the 463 replaced old bodies and 684 dead helpers plus the dead constants, imports and statics they left: about 106,000 lines. | Complete: 476 strict boundary tests (each individually with the argument audit, after the repair rounds) and the 1,802 earlier FE tests pass; 137 root tests pass; default and reference test builds and the production binaries are warning-free. Nine events, eight scenarios and the 6000-frame replay pass; the saved-profile 120 Hz menu replay (17,900 frames, last sample 17,880) reaches Snow Jam with clock 00:37 -> 01:19 and course 14% -> 28%; the card is unchanged. Re-baselined: the replay RAM differs from the n16 baseline in 20 bytes (old copy `ds1-n17-before.bin`): 12 guest-stack words at the top of the stack (frames that no longer exist), a pair of frame-time floats at 0x6180f8 and a cycle-derived counter at 0xe7cb84 (native code charges no cycles). Dropped-argument audit: 679 unique pairs after repairs (724 before); 5 reviewers decided them: 512 NO-READ rows, 31 FIXED (the typed bodies now pass the exact lane), 5 open; all 286 decided pairs on the installed boundaries are in `docs/porting/fe-states-args.tsv`. The assumptions accepted in n15 and n16 are in `docs/porting/native-accepted-decisions.tsv`; n17 extends assumption A to UIList_DeleteAll 0x39e4a0. No kernel service changed; no syscall-count reduction is claimed. |

| FE remaining small states (n18) | The 26 remaining small old units as eight new modules in `ssx3-game-fe` (`festatesmisc` ... `festatesmisc_8`): CharSelect, CharEquip previews/options, options sound, load hints/screens, store, profile, trophy room, overlay trophy/profile/map/lodge/enter-lodge, net help popup, big radio, credits, legal, splash manager, memory card and reward-gallery states. 318 of 384 assigned entries (68,412 of 131,464 MIPS bytes; 2,372 cumulative FE-crate entries) are installed; 66 are held in `docs/porting/fe-held.tsv` (62 left legacy: 52 callee-written stack scratch, 8 not attempted for budget, 2 other; four TrophyRoom candidates stay held on unresolved registry sites/forced holds). Deleted 318 replaced old bodies and 408 dead helpers plus dead constants, imports and statics: about 54,000 lines removed from the old units. | Complete: 322 strict boundary tests (after one repair round) and 2,278 earlier FE tests pass; 70 root tests pass; default and reference test builds and production binaries warning-free; batch files formatted. Nine events, eight scenarios and the 6000-frame replay pass; the saved-profile 120 Hz menu replay (17,900 frames, last sample 17,880) passes with advancing updates and no stall/crash; card unchanged. Re-baselined: replay RAM differs from the n17 baseline in 259 bytes (old copy `ds1-n18-before.bin`), all guest-stack residue from frames that no longer exist. Dropped-argument audit: 821 unique pairs after repairs (822 before); 373 unique pair rows decided (501 NO-READ, 1 FIXED, 13 OPEN on held entries), one typed body repaired (bragging-rights action lane), 4 accepted global assumption rows (SND callback registry and installed WScriptMan owner) in `docs/porting/native-accepted-decisions.tsv`; all 355 decided ledger rows on installed boundaries are in `docs/porting/fe-misc-args.tsv`. No kernel service changed; no syscall-count reduction is claimed. |

| FE final wave (n19) | The remaining 53 giant FE functions (HUD draws, HUD1P Init/Update/Render giants, CharEquip/CharSelect/Options/MemCard/overlay states, splash manager) in nine new modules `festatesskip` ... `festatesskip_9`. 17 of 53 assigned entries (22,408 of 90,964 MIPS bytes; 2,389 cumulative FE-crate entries) are installed; 36 are held in `docs/porting/fe-held.tsv` (18 left legacy by writers: HUD getter stack scratch, VU0/giant render frontiers, an uninitialized stack word; 18 passing candidates held on rule-4 callee-written stack scratch or receiver/locale provenance). Deleted 17 replaced old bodies and 42 dead helpers plus dead constants, imports and statics: about 14,800 lines removed from 13 old FE units. | Complete: 35 strict boundary tests (all 35 candidates, after one repair round) and 2,600 earlier FE tests pass; 98 root tests pass; default and reference test builds and production binaries warning-free; batch files formatted. Nine events, eight scenarios and the 6000-frame replay pass; the saved-profile 120 Hz menu replay (17,900 frames, last sample 17,880) passes with advancing updates and no stall/crash; card unchanged. Re-baselined: replay RAM differs from the n18 baseline in 45 bytes (old copy `ds1-n19-before.bin`), all guest-stack residue in five ranges from frames that no longer exist. Dropped-argument audit: 398 unique pairs; 135 pairs needed review, all NO-READ, with one real dropped lane FIXED (HUD1P Init's first renderer texture-index `a1`) that then vanished; 94 decided pair rows on installed boundaries are in `docs/porting/fe-final-args.tsv`. `close_clean.py` was tightened to flag scratch frontiers. No kernel service changed; no syscall-count reduction is claimed. |
| Sound (n20, #218) | The sound area as a new crate `ssx3-game-sound` (86 writer lists / 846 assigned entries covering AsyncSys, BankManager, BankMonitor, StreamSys, SSXAudio, PS2SoundMan, SoundSys and WorldTriggerManager): 782 of 846 entries installed across 82 typed modules, each with a strict boundary test against its generated twin. The 64 held entries are in `docs/porting/sound-held.tsv` (rule-4 callee-written private guest-stack scratch: legacy INI/FileParser objects, stream/song/patch status records and out-words, sprintf buffers consumed by later calls, private voice backups); their old bodies and tests stay. Deleted 782 replaced old bodies and dead helpers/constants/imports across the old sound units. | Complete: 827 strict boundary tests (each run individually with the dropped-argument audit) pass; the 97 root sound/inventory tests pass; default and reference test builds and production binaries are warning-free. Nine events, eight scenarios and the 6000-frame replay pass; the saved-profile 120 Hz menu replay completes 17,900 frames (last sample 17,880) without a stall or crash; the card is unchanged. Re-baselined: replay RAM differs from the first-batch n20 baseline in 1,122 bytes (first-batch baseline preserved as `ds1-n20b-before.bin`; main baseline as `ds1-n20-before.bin`). Dropped-argument audit: 1,300 unique pairs; all 547 non-`no` pairs are NO-READ (no body changes), with decisions in `docs/porting/sound-final-args.tsv`. No kernel service changed; no syscall-count reduction is claimed. |

| Dirtysock (n21) | The network stack as a new crate `ssx3-game-dirtysock` (62 writer lists / 789 assigned entries across buddyapi, dnasauth, gamecomm, lobbyapi, lobbyutil, slogin, tags and tagsunk): 648 of 789 entries installed across 62 typed modules, each with a strict boundary test against its generated twin. The 141 held entries are in `docs/porting/dirtysock-held.tsv` (rule-4 callee-written private guest-stack scratch: legacy TagField*/DirtyRpc* request/reply records, tag buffers built across TagFieldSet*/sprintf calls, cBXString temporaries and RTC/checksum out-words); their old bodies and tests stay. Deleted 648 replaced old bodies and 768 dead helpers plus dead constants/imports/statics across the old dirtysock units. | Complete: 697 strict boundary tests (each run individually with the dropped-argument audit) pass; the 97 root sound/inventory tests pass; default and reference test builds and production binaries are warning-free; batch files formatted. Nine events, eight scenarios and the 6000-frame replay pass; the gate RAM is identical to the baseline (0 bytes differ; old copy preserved as `ds1-n21-before.bin`), so nothing is re-baselined. Dropped-argument audit: 769 unique pairs before repairs and 767 after; 507 are `no`, and all 260 non-`no` pairs are closed in `docs/porting/dirtysock-dropped-args.tsv` (234 `?` fixture/parameter checks and 26 `READ` false positives); two real dropped lanes were fixed (`Net_StartConnect` forwards its incoming `a1` to `cCommSystem_Connect`; `LobbyMan_RequestStatsPage` passes the list handle in `a2` to `LobbyApi_DestroyList`). No kernel service changed; no syscall-count reduction is claimed. |

| Object first chunk (n22, #221) | The first object chunk in a new crate `ssx3-game-object` (8 of 57 writer lists: animnode, bucketman, deadfadenode, floatingnode, objnode, spline3d, spring, instancenode): 58 of 64 assigned entries installed across 8 typed modules, each with a strict boundary test against its generated twin. The six held entries are in `docs/porting/object-held.tsv` (rule-4 callee-written guest-stack scratch: `AnimObject_GetNodePosition`, `AnimObject_v42`, `AnimObject_ComputeNodeVelocities`, `Floating_ctor_2`, `DeadFade_Render`, `SplineModifier_IsNodeVisible`); their old bodies and tests stay. Deleted 58 replaced old bodies and 72 dead helpers plus dead constants/imports/statics across the old object units. | Complete: 58 strict boundary tests pass with the dropped-argument audit; default root test compile and lib check, reference crate test build and production binaries are warning-free; batch files formatted. Nine events, eight scenarios and the 6000-frame replay pass; the gate re-baselined: 12 bytes differ from `ds1-n22-before.bin` in four words (0x15c9678, 0x15ddb28, 0x162d6a8, 0x1669608). Dropped-argument audit: 80 unique pairs, 47 scanner `no`, all 33 non-`no` pairs closed in `docs/porting/object-dropped-args.tsv` (13 fixture-target, 20 manual NO-READ). No kernel service changed; no syscall-count reduction is claimed. |

| Object second chunk (n22b, #222) | The next 8 object writer lists (effectlink, flagset, flexbridgenode, flexrailnode, instanceman, modifierblock, multiparticle, splinemodifier): 122 of 128 assigned entries installed, each with a strict boundary test against its generated twin (180 object entries cumulative). Six held entries are appended to `docs/porting/object-held.tsv` (rule-4 callee-written guest-stack scratch: `cFlagManager_GroupUpdate`, `cFlagManager_GroupRender`, `FlexBridge_Render`, `FlexBridge_BuildMesh`, `RailMan_EnableRail`, `MultiSplineModifier_v11`); their old bodies and tests stay. Deleted 122 replaced old bodies and 129 dead helpers plus dead constants/imports/statics across the old object units. | Complete: 181 object crate tests pass with the dropped-argument audit; default root test compile and lib check, reference crate test build and production binaries are warning-free; batch files formatted. Nine events, eight scenarios and the 6000-frame replay pass; the gate re-baselined: 420 bytes differ from `ds1-n22b-before.bin` in 146 ranges (mostly heap/stack residue from the object updates). Dropped-argument audit: 233 unique pairs, 150 scanner `no`, all 83 non-`no` pairs closed in `docs/porting/object-dropped-args.tsv` (24 fixture-target, 59 manual NO-READ). No kernel service changed; no syscall-count reduction is claimed. |

| Object third chunk (n22c, #223) | The next 8 object writer lists (debouncenode, debouncenode_2, effectlink_2, flagset_2, flagset_3, flagset_4, flagset_5, flexbridgenode_2): 54 of 58 assigned entries installed (234 object entries cumulative), each with a strict boundary test against its generated twin. Four held entries are appended to `docs/porting/object-held.tsv` (`FlexBridge_ctor`, `Fence_Render`, `cFlagManager_GroupBuildMesh`, `Fence_BuildMesh`); their old bodies stay. Deleted 54 replaced old bodies and 71 dead helpers plus dead constants/imports/statics across the old object units. | Complete: 236 object crate tests pass with the dropped-argument audit; default root test compile and lib check, reference crate test build and production binaries are warning-free; batch files formatted. Nine events, eight scenarios and the 6000-frame replay pass; the gate re-baselined: 407 bytes differ from `ds1-n22c-before.bin` in 68 ranges. Dropped-argument audit: 308 unique pairs, 205 scanner `no`, all 103 non-`no` pairs closed in `docs/porting/object-dropped-args.tsv` (24 fixture-target, 79 manual NO-READ); one real dropped lane was fixed (`Debounce_v36` now forwards `a1`..`a3` to `ModObj_v36`, which passes `a1` to `ModifierBlock_HandleEvent`). No kernel service changed; no syscall-count reduction is claimed. |

| Object fourth chunk (n22d, #224) | The next 8 object writer lists (debouncenode_3, debouncenode_4, flexbridgenode_3, flexrailnode_2, flexrailnode_3, flexrailnode_4, floatingnode_2, instanceman_2): 35 of 40 assigned entries installed (269 object entries cumulative), each with a strict boundary test against its generated twin. Five held entries are appended to `docs/porting/object-held.tsv` (`SplineModifier_IsPathVisible`, `Conveyor_Render`, `FlexRail_Render`, `FlexRail_RegisterSpaceNode`, `FlexRail_UnregisterSpaceNode`; 21 held total); their old bodies stay. Deleted 35 replaced old bodies and 58 dead helpers plus dead constants/imports/statics across the old object units. | Complete: 271 object crate tests pass with the dropped-argument audit; default root test compile and lib check, reference crate test build and production binaries are warning-free; batch files formatted. Nine events, eight scenarios and the 6000-frame replay pass; the gate RAM is identical to the baseline (0 bytes differ), so nothing is re-baselined. Dropped-argument audit: 349 unique pairs, 232 scanner `no`, all 117 non-`no` pairs closed in `docs/porting/object-dropped-args.tsv` (24 fixture-target, 93 manual NO-READ). No kernel service changed; no syscall-count reduction is claimed. |

| Object fifth chunk (n22e, #225) | The next 8 object writer lists (instanceman_3, multiparticle_2, splinemodifier_2, splinemodifier_3, splinemodifier_4, railmodifier_3, railmodifier_4, railmodifier_6): 39 of 47 assigned entries installed (308 object entries cumulative), each with a strict boundary test against its generated twin. Eight held entries are appended to `docs/porting/object-held.tsv` (`RailMan_DisableRail`, `DeferMan_EmitDefaultState`, `RailModifier_ctor`, `MultiSplineModifier_InsertNodeInstances`, `RailModifier_v01`, `MultiSplineModifier_ctor_2`, `MultiSplineModifier_RemoveNodeInstances`, `RailModifier_ctor_2`; 29 held total); their old bodies stay. Deleted 39 replaced old bodies and 61 dead helpers plus dead constants/imports/statics across the old object units. | Complete: 310 object crate tests pass with the dropped-argument audit; default root test compile and lib check, reference crate test build and production binaries are warning-free; batch files formatted. Nine events, eight scenarios and the 6000-frame replay pass; the gate re-baselined: 1 byte differs from `ds1-n22f-before.bin` at 0xe7fc74. Dropped-argument audit: 405 unique pairs, 273 scanner `no`, all 132 non-`no` pairs closed in `docs/porting/object-dropped-args.tsv` (24 fixture-target, 108 manual NO-READ). No kernel service changed; no syscall-count reduction is claimed. |

| Object sixth chunk (n22g, #226) | The next 8 railmodifier writer lists (railmodifier, railmodifier_2, railmodifier_5, railmodifier_7, railmodifier_8, railmodifier_9, railmodifier_10, railmodifier_11): all 94 assigned entries installed (402 object entries cumulative), each with a strict boundary test against its generated twin. No new holds. Deleted 94 replaced old bodies and 112 dead helpers plus dead constants/imports/statics across the old object units. | Complete: 404 object crate tests pass with the dropped-argument audit; default root test compile and lib check, reference crate test build and production binaries are warning-free; batch files formatted. Nine events, eight scenarios and the 6000-frame replay pass; the gate re-baselined: 12 bytes differ from `ds1-n22g-before.bin` (2 bytes at 0xe7fc74..0xe7fc75 and 10 bytes of guest-stack residue at 0x1ffed81..0x1ffed8f). Dropped-argument audit: 483 unique pairs, 318 scanner `no`, all 165 non-`no` pairs closed in `docs/porting/object-dropped-args.tsv` (24 fixture-target, 141 manual NO-READ). No kernel service changed; no syscall-count reduction is claimed. |

| Object seventh chunk (n22h, #227) | The next 8 object writer lists (railmodifier_12, railmodifier_13, railmodifier_14, railmodifier_15, railmodifier_16, movenode, movenode_2, movenode_3): 223 of 229 assigned entries installed (625 object entries cumulative), each with a strict boundary test against its generated twin. Six held entries are appended to `docs/porting/object-held.tsv` (`PS2GraphicsMan_RenderFrame`, `DeferMan_EmitStateChange`, `RollerModifier_ctor`, `RollerModifier_CollideWorld`, `ModObj_Render`, `MultiParticleMan_Load`; 35 held total); their old bodies stay. Deleted 223 replaced old bodies and 228 dead helpers plus dead constants/imports/statics across the old object units; removed stale macro-generated test fakes in `animsequencer`/`handplantcontrol` and the dead shared helpers they used. | Complete: 628 object crate tests pass with the dropped-argument audit (including fixes to `DeferMan_BuildBuckets`' sort-insert arm and `ModObj_v50`'s minimum-box corner); default root test compile and lib check, reference crate test build and production binaries are warning-free; batch files formatted. Nine events, eight scenarios and the 6000-frame replay pass. The validation saves in `saves/` were updated before this run: with those saves, the previous commit already differs from `ds1-n22i-before.bin` by 16,153,284 bytes while game updates stay equal, so the gate is re-baselined; relative to the previous commit with the same saves, 126 bytes differ across 51 ranges (heap/object/stack residue, e.g. 0xe7cb84, 0x158665a..0x1587e8f, 0x15af794..0x165067f, 0x1ffd690..0x1ffd697). Dropped-argument audit: 594 unique pairs, 381 scanner `no`, all 213 non-`no` pairs closed in `docs/porting/object-dropped-args.tsv` (25 fixture-target, 188 manual NO-READ). No kernel service changed; no syscall-count reduction is claimed. |

| Object eighth chunk (n22i, #228) | The last object writer list (movenode_4): all 9 assigned entries installed (634 object entries cumulative; 35 held entries remain in `docs/porting/object-held.tsv`). No new holds; deleted 9 replaced old bodies and 10 dead helpers plus dead constants/imports/statics across the old object units. | Complete: 637 object crate tests pass with the dropped-argument audit; default root test compile and lib check, reference crate test build and production binaries are warning-free; batch files formatted. Nine events, eight scenarios and the 6000-frame replay pass; the gate RAM is identical to the baseline (0 bytes differ), so nothing is re-baselined. Dropped-argument audit: 608 unique pairs, 387 scanner `no`, all 221 non-`no` pairs closed in `docs/porting/object-dropped-args.tsv` (33 fixture-target, 188 manual NO-READ). No kernel service changed; no syscall-count reduction is claimed. |
| Root maths, heap and replay helpers | The 42 entries of `math.rs`, `containers.rs` and `replay_script.rs` move to eleven area crates, among them the VRAM heap (object), the random number generator (bx) and the native mutex pair (sys). | One strict boundary test per entry, plus long sequences for the generator and the heap. |

| Backend first chunk (n23a, #229) | The complete `be` area as a new crate `ssx3-game-be` (41 writer lists across 19 units: be, bedbprofile, bedbreward, beintaggression, beintbagt, beintcharacter, beintecon, beintmission, beintnetwork, beintnewrace, beintoption, beintplayer, beintreward, beintsavefile, beintscore, beintstat, belibrary, beprepoststate, bestate): 510 of 519 assigned entries installed, each with a strict boundary test against its generated twin. The nine held entries are in `docs/porting/be-held.tsv` (`BEAggressionInt_LoadState`, `BE_EnsureDefaultBoltsEquipped`, `BE_ApplyBoltDependencies`, `BEOptionInt_GetQuickMessageKey`, `BELibrary_ResetPlayerProfile`, `BEBoltInt_GetRiderBoltState`, `BEBoltInt_SetBoltEquipped`, `BEBoltInt_CharRecordCall52368`, `BEBoltInt_GetRiderBoltStates`); their old bodies stay. Deleted 510 replaced old bodies and 628 dead helpers plus dead constants/imports/statics/structs/enums across the old be units. | Complete: 510 object-style be crate tests pass with the dropped-argument audit; default root test compile and lib check, reference crate test build and production binaries are warning-free; batch files formatted. Nine events, eight scenarios and the 6000-frame replay pass; the gate re-baselined: 12,142 bytes differ from `ds1-n23a-before.bin` across 1,260 ranges (dynamic backend state and heap residue, 0x44c468..0x1ff78d3). Dropped-argument audit: 503 unique pairs, 364 scanner `no`, all 139 non-`no` pairs closed in `docs/porting/be-dropped-args.tsv` (27 fixture-target, 112 manual NO-READ, including six variadic save-area READ false positives). No kernel service changed; no syscall-count reduction is claimed. |

| Main first chunk (n24a, #230) | The complete `main` area as a new crate `ssx3-game-main` (55 writer lists across 14 units: all_in_one_main, debugmenu, game, gameload, gamemode, gamerender, gamestate, loadscreens, loadscreens_prestart, racestate, sectionman, ssxapp, ssxappdtor, streampause): 495 of 510 assigned entries installed, each with a strict boundary test against its generated twin. The 15 held entries are in `docs/porting/main-held.tsv` (`GMHandler1_PickOpponents`, `GameModule_LoadWorld`, `InputSync_SendSample`, `GameStateEventSwitchLoad_Update`, `cGameLoadScreen_LoadPictures`, `CrowdMan2d_InitSlot`, `SSXApp_ParseCommandLine`, `ssx_LoadNetModules`, `GameModule_Render`, `InputMap_LoadFromFile`, `CrowdMan2d_LoadState`, `Nash_GatherVisible`, `cGameLoadState_TransitionIn`, `cGameLoadStateOutLodge_TransitionIn`, `cGameLoadStateConquer_TransitionIn`); their old bodies stay. Deleted 495 replaced old bodies and 656 dead helpers plus dead constants/imports/statics across the old main units. | Complete: 504 main crate tests pass with the dropped-argument audit; 4,442 root tests pass; default root test compile and lib check, reference crate test build and production binaries are warning-free; batch files formatted. Nine events, eight scenarios and the 6000-frame replay pass; the gate re-baselined: 13,246 bytes differ from `ds1-n24a-before.bin` across 2,662 ranges between 0x612310 and 0x1fffd5f (main state and heap/stack residue). Dropped-argument audit: 1,363 unique pairs, 808 scanner `no`, all 555 non-`no` pairs closed in `docs/porting/main-dropped-args.tsv` (78 fixture-target, 462 manual NO-READ, 15 variadic save-area/dead-branch READ false positives). No kernel service changed; no syscall-count reduction is claimed. |

| Render first chunk (n25a) | The complete `render` area as a new crate `ssx3-game-render` (67 writer lists across bezierman, font, graphicsman, irradiance, lightman, particle, ps2bezierman, ps2graphicsman, ps2lightman and shps): 448 of 468 assigned entries installed, each with a strict boundary test against its generated twin. The 20 held entries are in `docs/porting/render-held.tsv` (`Font_DrawTextCenteredF`, `Font_DrawTextRightF`, `Emitter_Render`, `Emitter_Load`, `PS2GraphicsMan_RenderDepthFog`, `Render2D_DrawQuadXform`, `Render2D_DrawQuadRot90Xform`, `Render2D_DrawQuadUVXform`, `Render2D_DrawQuadUVRot90Xform`, `TexMan_SwizzleT4`, `TexMan_SwizzleT8`, `TexMan_SwizzleT4Page`, `TexMan_SwizzleT8Page`, `DynamicEmitter_Load`, `Irradiance_AddDynamicLight`, `PS2GraphicsMan_EmitModelHeader`, `PS2GraphicsMan_DrawModel`, `cPS2GridMesh_Draw`, `DrawLineStrip`, `TexMan_BindTextures`); their old bodies stay. Deleted 448 replaced old bodies and 127 dead helpers plus dead constants, imports, statics and test fixtures across the old render units. | Complete: 448 render crate tests pass with the dropped-argument audit; 3,955 root tests pass; default root test compile and lib check, reference crate test build and production binaries are warning-free; batch files formatted. Nine events, eight scenarios and the 6000-frame replay pass; the gate re-baselined: 764 bytes differ from `ds1-n25a-before.bin` across 179 ranges between 0x7ff10 and 0x1fff8df (render state and heap/stack residue). Dropped-argument audit: 363 unique pairs, 232 scanner `no`, all 131 non-`no` pairs closed in `docs/porting/render-dropped-args.tsv` (14 fixture-target, 104 manual NO-READ, 13 variadic save-area/dead-branch READ false positives). No kernel service changed; no syscall-count reduction is claimed. |

| World painter first chunk (n26a) | The complete `worldpainter` area as a new crate `ssx3-game-worldpainter` (22 writer lists across 7 old units: quadtree, worldpainterman, worldpaintermanquery, worldpainterquery, worldpainterqueryctor, wpfile, wpigd): 406 of 418 assigned entries installed, each with a strict boundary test against its generated twin. The 12 held entries are in `docs/porting/worldpainter-held.tsv` (`WPFile_PollLoad`, `WPFile_BeginLoad`, `cPS2MemCard_RequestListDirW`, `cPS2MemCard_v38`, `cPS2MemCard_v29`, `UStr_vsprintf`, `cPS2MemCard_GetSlotName`, `cPS2MemCard_SetState`, `cPS2MemCard_GetStatusString`, `UStr_FormatFloat`, `UStr_FormatNumberField`, `QuadTree_Compact`); their old bodies stay. Deleted 406 replaced old bodies and 69 dead helpers plus dead constants, imports, statics and test fixtures across the old worldpainter units. | Complete: 411 worldpainter crate tests pass with the dropped-argument audit; 3,544 root tests pass; default root test compile and lib check, reference crate test build and production binaries are warning-free; batch files formatted. Nine events, eight scenarios and the 6000-frame replay pass; the gate re-baselined: 3,101 bytes differ from `ds1-n26-before.bin` across 586 ranges between 0x50b588 and 0x1fff822 (worldpainter state and heap/stack residue). Dropped-argument audit: 230 unique pairs, 152 scanner `no`, all 82 non-`no` pairs closed in `docs/porting/worldpainter-dropped-args.tsv` (15 fixture-target, 63 manual NO-READ, 4 READ false positives). No kernel service changed; no syscall-count reduction is claimed. |
| Root graphics, view and copy routines | 45 register-level entries of `world_painter.rs`, `graphics.rs`, `render.rs` and `util.rs` move to render (18), visualfx (13), object (6), sys (3), worldpainter (3), main and seg. The packetless link hook and the capture adapter stay in the root. | One strict boundary test per entry. `WorldPainter_BlendViewColours`, `tWPIGD_Camera_Blend` and `tWPIGD_Fog_Blend` still smooth once per call at every rate. |

| Visual effects first chunk (n27a) | The complete `visualfx` area as a new crate `ssx3-game-visualfx` (53 writer lists across 11 old units: angerfx, attachedemitterfx, avalanche, boardsparkfx, boardtrailfx, boardwakefx, crowdrender2d, hudfx, lensfx, renderstateman, worldlightman): 334 of 351 assigned entries installed, each with a strict boundary test against its generated twin. The 17 held entries are in `docs/porting/visualfx-held.tsv` (`WorldPainter_SampleSurfaceColours`, `WorldPainter_UpdateView`, `WorldLightMan_AddPointLights`, `Avalanche_LoadState`, `Avalanche_UpdateInstance`, `LensFX_PrepareView`, `cDynamicSprayFX_UpdateEmitter3`, `cDynamicSprayFX_UpdateEmitter0`, `cDynamicSprayFX_UpdateEmitter8`, `LensFX_ProjectSource`, `LensFX_UpdateSourceVisibility`, `cDynamicSprayFX_UpdateEmitter1`, `cCircle_TObj_Draw`, `Avalanche_WriteHistoryFile`, `Avalanche_LoadHistoryFile`, `WorldLightMan_GetInstanceLighting`, `Avalanche_BakeNodeHistory`); their old bodies stay. Deleted 334 replaced old bodies and 133 dead helpers plus dead constants, imports, statics and test fixtures across the old visualfx units. | Complete: 336 visualfx crate tests pass with the dropped-argument audit; 3,201 root tests pass; default root test compile and lib check, reference crate test build and production binaries are warning-free; batch files formatted. Nine events, eight scenarios and the 6000-frame replay pass; the gate re-baselined: 354 bytes differ from `ds1-n27-before.bin` across 63 ranges between 0x7ff3c and 0x1ffe7bf (visualfx state and heap/stack residue). Dropped-argument audit: 633 unique pairs, 395 scanner `no`, all 238 non-`no` pairs closed in `docs/porting/visualfx-dropped-args.tsv` (40 fixture-target, 190 manual NO-READ, 8 variadic save-area/dead-branch READ false positives). No kernel service changed; no syscall-count reduction is claimed. |

| UI first chunk (n28a) | The complete `ui` area as a new crate `ssx3-game-ui` (23 writer lists across 11 old units: focusman, uianimation, uiengine, uilistbox, uimenu, uiscreen, uistate, uistatestack, uitext, uithing, uivector): 279 of 289 assigned entries installed, each with a strict boundary test against its generated twin. The 10 held entries are in `docs/porting/ui-held.tsv` (`cUIProgress_SetValue`, `UIObject_AnimLoopTail`, `UIVector_SetAnimParams`, `UIText_Render`, `cUIScroll_SetRange`, `cUISlider_Render`, `cUITextScroll_Render`, `UIListBox_Render`, `UIEngine_LoadTextures`, `UIIcon_Render`); their old bodies stay. Deleted 279 replaced old bodies and 60 dead helpers plus dead constants, imports, statics and test fixtures across the old ui units. | Complete: 291 ui crate tests pass with the dropped-argument audit; 2,909 root tests pass; default root test compile and lib check, reference crate test build and production binaries are warning-free; batch files formatted. Nine events, eight scenarios and the 6000-frame replay pass; the gate re-baselined: 5 bytes differ from `ds1-n28-before.bin` in five single-byte ranges (0xe7cb84 and 0x1ffef38..0x1ffef3e, guest-stack residue). Dropped-argument audit: 224 unique pairs, 129 scanner `no`, all 95 non-`no` pairs closed in `docs/porting/ui-dropped-args.tsv` (32 fixture-target, 58 manual NO-READ, 5 variadic save-area/dead-branch READ false positives). No kernel service changed; no syscall-count reduction is claimed. |
| Root HUD, text and UI state manager | The 23 entries of `ui.rs` move to ui, fe, render, visualfx and ai. The HUD edge setting for wide screens, which is not the game's, moves with `HUD_GetElemPos`. | One strict boundary test per entry, and the edge setting on and off. |

| BX first chunk (n29a) | The complete `bx` area as a new crate `ssx3-game-bx` (23 writer lists across 11 old units: appman, bigfile, blockman, bxrandom, bxstring, bxstringctor, cubicspline, execman, memblockman, ps2main, seg_1ba100): 305 of 325 assigned entries installed, each with a strict boundary test against its generated twin. The 20 held entries are in `docs/porting/bx-held.tsv` (`cBXString_OpPlusStrStr`, `cBXString_OpPlusStrCStr`, `cBXString_OpPlusCStrStr`, `cBXString_GetBuffer`, `cBXString_Right`, `cBXString_Left`, `cBXString_OpPlusStrChar`, `cBXString_OpPlusCharStr`, `MEM_GetHeapInfo`, `BigFile_GetFooterVersion`, `BigFile_GetEntryOffset`, `BigFile_GetEntryOffset_2`, `BigFile_GetEntryDataByIndex`, `BigFile_GetEntryDataByIndex_2`, `cBXString_ConcatInPlace`, `cBXString_FreeExtra`, `cBXString_Mid`, `Path_ReadEvent`, `App_Run_MainLoop`, `App_RunModuleLoop`); their old bodies stay. Deleted 305 replaced old bodies and 50 dead helpers plus dead constants, imports, statics and test fixtures across the old bx units. | Complete: 310 bx crate tests pass with the dropped-argument audit; 2,588 root tests pass; default root test compile and lib check, reference crate test build and production binaries are warning-free; batch files formatted. Nine events, eight scenarios and the 6000-frame replay pass; the gate re-baselined: 1,410 bytes differ across 386 ranges between 0x50b588 and 0x1fff8df (bx state and heap/stack residue). Dropped-argument audit: 244 unique pairs, 148 scanner `no`, all 96 non-`no` pairs closed in `docs/porting/bx-dropped-args.tsv` (3 fixture-target, 76 manual NO-READ, 17 variadic save-area/dead-branch READ false positives). No kernel service changed; no syscall-count reduction is claimed. |
| Root audio files | 76 register-level entries move, 39 to `ssx3-game-sys` (handles, allocator, lists, stream files) and 37 to `ssx3-game-sound` (audio update, bank monitors, board loops). 0x2ac868 is held. | One strict boundary test per entry, returning and with an unwinding call. The level easing in 0x293538 and 0x293bb0 is still per call at every rate. |

| World first chunk (n30a) | The complete `world` area as a new crate `ssx3-game-world` (23 writer lists across 5 old units: streamman, world, worldcache, worldview, wscriptcache): 266 of 281 assigned entries installed, each with a strict boundary test against its generated twin. The 15 held entries are in `docs/porting/world-held.tsv` (`AV_ParseSubtitles`, `World_Load`, `World_SdbHasSections`, `AV_Audio_Init`, `RCMP_DECODER_GetChunk`, `cWorldCache_Load`, `cWorldCache_StreamerUpdate`, `tWScriptCache_PollLoad`, `tWScriptCache_Load`, `SHP_Create`, `cPS2ChunkResolve_Resolve`, `SHP_GetBlockSize`, `AV_Player_Start`, `AV_Player_GetTimeMs`, `cPS2ChunkResolve_Release`); their old bodies stay. Deleted 266 replaced old bodies and 51 dead helpers plus dead constants, imports, statics and test fixtures across the old world units. | Complete: 271 world crate tests pass with the dropped-argument audit; 2,284 root tests pass; default root test compile and lib check, reference crate test build and production binaries are warning-free; batch files formatted. Nine events, eight scenarios and the 6000-frame replay pass; the gate re-baselined: 425,083 bytes differ from `ds1-n30-before.bin` across 77,755 ranges between 0x44e178 and 0x1ffe629 (world cache, section and heap/stack state). Dropped-argument audit: 477 unique pairs, 309 scanner `no`, all 168 non-`no` pairs closed in `docs/porting/world-dropped-args.tsv` (5 fixture-target, 152 manual NO-READ, 11 variadic save-area/dead-branch READ false positives). No kernel service changed; no syscall-count reduction is claimed. |
| World culling | `Nash_CullNode` and `Nash_CollectInstances` join the other Nash collectors in `ssx3-game-main`; `World_GetNash` and `QuadTree_FindLeaf` bring `ssx3-game-world` to 268 entries. They are the first functions out of the crate root's `world.rs`, which no held ledger lists. `Nash_GatherVisible` stays held on the camera's slot 43 matrix output. | Four strict boundary tests, one of them over the whole recursive walk. The gate replay differs in two bytes at 0xe7cb84–85, the first PATH player's stream position; main without these four bodies' cycle charges gives the same dump. Input audit: [world-cull-args.tsv](../porting/world-cull-args.tsv). |

| Segment loader first chunk (n31a) | The complete `seg` area as a new crate `ssx3-game-seg` (40 writer lists across 11 old units: seg_14b10, seg_156860, seg_1d3510, seg_1dcd10, seg_1f1548, seg_1fbe38, seg_21e5a8, seg_2fe810, seg_316fb8, seg_3249a0, seg_325220): 252 of 259 assigned entries installed, each with a strict boundary test against its generated twin. The 7 held entries are in `docs/porting/seg-held.tsv` (`libmpeg_IpuCscDma`, `libmpeg_Errorf`, `libmpeg_GetHeader`, `libmpeg_DecodeSlice`, `__kernel_rem_pio2f`, `cCommSystem_Update`, `__svfscanf`); their old bodies stay. Deleted 252 replaced old bodies and 219 dead helpers plus dead constants, imports, statics and test fixtures across the old seg units. | Complete: 254 seg crate tests pass with the dropped-argument audit; 2,030 root tests pass (1 ignored); default root test compile and lib check, reference crate test build and production binaries are warning-free; batch files formatted. Nine events, eight scenarios and the 6000-frame replay pass; the gate re-baselined: 14,019 bytes differ from `ds1-n31-before.bin` across 3,096 ranges between 0x44c468 and 0x18da675 (segment-loader and heap/stack state). Dropped-argument audit: 415 unique pairs, 253 scanner `no`, all 162 non-`no` pairs closed in `docs/porting/seg-dropped-args.tsv` (56 fixture-target, 106 manual NO-READ, including 24 variadic save-area/dead-branch READ false positives). No kernel service changed; no syscall-count reduction is claimed. |
| Root skeleton and rider transforms | The 19 entries of `skeleton.rs` and the rider matrix 0x11e098 move to ai, animation, bx, intersect and render. The last root rider override goes with them. | One strict boundary test per entry. |

| Camera, misc and small leftovers first chunk (n32a) | The complete remaining camera, misc and small-leftover inventory: extends `ssx3-game-camera` with 6 units (`scriptcontroller`, `cameratriggerfactory`, `cameratriggerlist`, `cameratriggerman`, `cameratriggervolumes`, `triggeralgorithms`; 33 writer lists) and creates `ssx3-game-misc` with 8 units (`misc`, `animmodel`, `hashvalue`, `gcc`, `md5`, `movieplayer`, `crt0`, `wscriptman`; 33 writer lists): 405 of 449 assigned entries installed (192 camera and 213 misc), each with a strict boundary test against its generated twin. The 44 held entries are in `docs/porting/camera-misc-held.tsv`; their old bodies stay. Deleted 405 replaced old bodies and 114 dead helpers plus dead constants, imports, statics and test fixtures across the old camera/misc/small-leftover units. | Complete: 370 camera crate tests and 221 misc crate tests pass with the dropped-argument audit; 1,592 root tests pass (1 ignored); default root test compile and lib check, reference crate test build and production binaries are warning-free; batch files formatted. Nine events, eight scenarios and the 6000-frame replay pass; the gate re-baselined: 114,455 bytes differ from `ds1-n32-before.bin` across 34,605 ranges between 0x44e178 and 0x1fffc5b (camera, misc and small-leftover state, heap and stack residue). Dropped-argument audit: camera 539 unique pairs (353 scanner `no`, all 186 non-`no` pairs closed in `docs/porting/camera-dropped-args.tsv`: 24 fixture-target, 162 manual NO-READ); misc 654 unique pairs (322 scanner `no`, all 332 non-`no` pairs closed in `docs/porting/misc-dropped-args.tsv`: 180 fixture-target, 152 manual NO-READ). No kernel service changed; no syscall-count reduction is claimed. |
| Root back end and rider files | The 93 register-level entries of `ai.rs`, `state.rs`, `anim.rs` and `rider_states.rs` move to nine area crates, most of them to ai (41) and be (31). No held ledger listed them. | One strict boundary test per entry. `RiderRailslideSub_Enter` (0x131d08) still moves the lean by 1/15 per tick at every rate, as before; it has no row in [tick-rate-functions.tsv](tick-rate-functions.tsv) yet. |

| Owned printf (n34, #248) | The game's printf engine (newlib `vfprintf` as linked: both engines and their dispatch scan, `_mbtowc_r` for all four charsets, `vfprintf_FloatToStr`/`RoundDigits`/`IntToStr`, the thousands separator, the string-stream room) as the pure crate `ssx3-printf`, its guest side in `ssx3_game_sys::printf` (locale, `va_list` and register sources, the owned `sprintf_bytes`/`sprintf_guest_format` API), and the entries `sprintf`, `_sprintf_r`, `vsprintf` and `vsnprintf` moved onto it: no guest FILE, no va_list spill, no `vfprintf` call. `vfprintf` and its chain stay for `printf`. Two old-code faults are flagged instead of reproduced and halt with a message: a multibyte character that runs past the format's NUL (non-"C" locales only), and `FloatToStr` overflowing its 168-byte static buffer. | Complete: the engine matches the generated `sprintf` chain on 20,000 random formats, integer/float/multibyte edge tables and the owned API; the four entries match their twins on random formats, every `vsnprintf` room and stack-passed arguments. Nine events, eight scenarios and the 6000-frame replay pass; the gate re-baselined: 92 bytes differ from `ds1-n34-before.bin` (FloatToStr's digit buffer and old string-FILE residue on two stacks). The typed entries make no guest calls, so there is nothing for the dropped-argument audit. No kernel service changed. |

The saved-profile 120 Hz menu replay subsequently exposed two gaps in that
no-halt-only verification: registered IRQs inherited idle-host `gp=0`, and
`gcall` silently dropped arguments five through eight. The former stopped game
updates at GO; the latter let a collision hint overwrite an octree node and
overflow the recursive focus traversal. Registration context, eight-argument
forwarding and iterative native focus walks now pass the saved-profile 120 Hz
menu replay on the final binary: 17,900 requested frames, last sampled status
17,880, exit 0, `halted: None`, and no update stall. Screenshots at
7000/8000/12000/17000 show the Snow Jam event card, then the race clock advancing
from 00:04 to 01:19 and course progress from 2% through 14% to 28%, over 9000
event frames without a stall or crash. The native focus update passes 13 strict
boundaries, with Rust-owned boxes, keys and scratch lists and live manager fields
kept in RAM. All runs use copied cards; the original saved profile is unchanged.
Main through `3c50c462` is integrated bottom-to-top; three main rate tests from
deleted AI units are preserved in native units (32 strict unit tests pass).

The n10 replay baseline is 32 MiB. SHA-256 before:
`d6d3d04295e4b25a9a27c65bbd532d8ec1251f0476a789b082cd06569633ffb3`;
after: `8381b2805b9e6f48b23db3d704ab3478a8107032ab81f61eaecfbc9d8a43aeaa`.
The previous baseline remains in `target/gate/base/ds1-n10-before.bin`; 69,054
bytes differ. The old no-halt-only n10 baseline
(`1e337287e7c5a1a9796b73d0f43c12916e741101ded88f9df54e1d7ad89ff815`)
is retained as `ds1-n10-stalled.bin`; 1,944,462 bytes differ from that invalid
gameplay baseline. The progressing dump is installed as `target/gate/base/ds1.bin`.
This native step intentionally re-baselines RAM rather than requiring byte identity
with the register-level step.
Final checks also pass: warning-free `cargo test --profile game -p ssx3-game --lib
--no-run`, `cargo fmt --all --check`, and `tools/prod_generated.py --check`.

The n11 baseline keeps that passing n10 dump as `ds1-n11-before.bin`.
Its 32 MiB successor is
`62c34bd5b0c8bf43455830b510af4afb44e362c10815a16ed6ce7f70b8adfa75`;
239 bytes differ intentionally. The final 120 Hz saved-menu screenshots show the
Snow Jam event card at frame 7000, then the race clock advancing from 00:04 to
01:19 and course progress from 2% through 14% to 28% at frames 8000/12000/17000.
The original saved profile remains unchanged.

The n12 baseline keeps the passing n11 dump as `ds1-n12-before.bin`.
Its 32 MiB successor is
`6c1135285decfd80b052dd0b7bc807fb43f65d072f56f9e03e37eaee0df498b8`;
3226 bytes differ intentionally. On the final pruned binary, the saved-profile
120 Hz menu replay finishes 17,900 frames (last sample 17,880) without a stall
or crash. Frames 7000/8000/12000/17000 show the Snow Jam event card, then race
clock 00:04/00:37/01:19 and course progress 2%/14%/28%. The source card's SHA-256
remains `3fe419535718291b26b3d1f8190abfa62e9f554ec936b2aaa75d7722df43217f`.

Three n12 functions remain open rather than installing an unproved native override:
`cFEOptionsCredits_OnActivate` (`0x185ba0`), `cFEOptionsCredits_Render` (`0x185f40`)
and `cFEStateUberTrick_SetButtonIcon` (`0x183d08`). Their private-vector producers
need a bounded caller-chain fixture that establishes every initial component.
The installed vector API takes an explicit initial value and preserves null or
partial-write results; it does not invent a zero vector for these old locals.

The continuation-aware scanner correction (#201) supersedes the earlier blanket
argument-closure claims. A callee that ignores an incoming register can return it
unchanged to a later consumer; caller-saved is not evidence of an overwrite.
Rechecking the 79 inherited n12 manual certificates against their current native
owners qualifies 53 and leaves 26 unrequalified pairs in
`docs/porting/fe-dropped-args.tsv`. These are incomplete proofs, not 26 demonstrated
gameplay bugs. Earlier scanner counts remain historical, not current certificates.

The n13 menu installation is deliberately narrower than its passing test suite:
143 new entries, 20,040 MIPS bytes, 425 cumulative FE-crate entries and 4494
cumulative native addresses. Its 143 installed boundaries expose 168 unique
omitted-register pairs: 131 conservative scanner `no`, 33 scanner-unknown manual
proofs and four `READ` manual proofs. The 37 manual decisions and their exact
boundary contexts are preserved in `docs/porting/fe-menu-args.tsv`; this does not
close every pair from the broader 500-test suite or its held prototypes.

The n13 batch left 76 assigned-but-uninstalled addresses; the current cumulative
ledger is `docs/porting/fe-held.tsv`.
The historical 198-entry candidate snapshot accounts for 55 of them; the rest
include earlier holds, pending audits and unchanged old frontiers. Passing
prototypes retain their tests, but exclusive adapters are reference-test-only.
Holds propagate through direct Rust calls and native-owner proof dependencies.
In particular, an incoming-lane no-read proof for old `UIMenu_SetSelection` is
valid independently of its held native owner, but is not an all-return kill or
proof of that prototype's outgoing arguments. The five keyboard direction
certificates conditional on `InputBinding_EvalBool` now have their required
native owner installed.

The n13 baseline keeps the passing n12 dump as `ds1-n13-before.bin`.
Its 32 MiB successor is
`804e50a0884aaae84740b4e4ee0f3ae657f7bb6e5036cbaa888d528cb0493258`;
2598 bytes differ intentionally. The final pruned binary has SHA-256
`3f9f22b4b42b92fc14856ec26c3ffae7a9e51f07dfc427a4c3bdb6ab99909f05`.
Its saved-profile menu replay finishes 17,900 frames (last sample 17,880),
exit 0, `halted: None`, with advancing updates and no stall. Screenshots at
7000/8000/12000/17000 show the Snow Jam event card, then race clock
00:04/00:37/01:19 and course progress 2%/14%/28%. The source card remains at
SHA-256 `3fe419535718291b26b3d1f8190abfa62e9f554ec936b2aaa75d7722df43217f`.

The n14 argument audit is scoped to its 132 installed boundaries, not all 676
passing FE tests: 158 unique pairs, including 37 scanner-unknown and four `READ`
manual decisions in `docs/porting/fe-backend-args.tsv`. The concrete backend
queries never consume incoming a2/a3, but cached/default returns may preserve
them. Each promoted caller therefore has its own continuation proof; there is
no blanket caller-saved kill or substituted-vtable certificate. The 26 inherited
n12 pairs still require their remaining caller contexts to be requalified.

Of the 198 new assignments, 113 qualify, 63 passing prototypes remain held and
22 keep their original bodies without a replacement prototype. Separately, 19
earlier held callers now qualify. The current held ledger has 141 unique
addresses: 57 retained earlier holds plus 85 batch holds, with overlay shutdown
appearing in both. The six withdrawn prototypes cover loadscreen load/unload,
finish/prerace updates and two memory-card load handlers; their exact argument
frontiers remain recorded rather than hidden by broader test normalization.

The n14 replay baseline keeps the passing n13 dump as `ds1-n14-before.bin`.
Its 32 MiB successor is
`f7ad698110c944a19f3828268d30cbaf13ea06f06559623eab2fdf117f110fc6`;
217 bytes differ intentionally. All runtime checks use the final pruned binary,
SHA-256 `238cc0f65438fad95ec39281a3294810c4c49ea44d143882783ea870a8591e8e`.
The 120 Hz saved-profile menu replay finishes 17,900 frames (last sample 17,880,
17,775 updates), exit 0, `halted: None`, with no stall or crash. Screenshots at
7000/8000/12000/17000 show the Snow Jam event card, then race clock
00:04/00:37/01:19 and course progress 2%/14%/28%. All cards are copies; the
original profile remains at its n13 SHA-256 above.

The n22 baseline keeps the passing n21 dump as `ds1-n22-before.bin`.
Its 32 MiB successor is
`db518f44e0d30999eaea93f0899062a7a22fe03dc2c601df985e4759c4a9bdb6`;
12 bytes differ intentionally in four words (`0x15c9678`, `0x15ddb28`,
`0x162d6a8`, `0x1669608`).

The n22b baseline keeps the passing n22 dump as `ds1-n22b-before.bin`.
Its 32 MiB successor is
`1cb608ec91e711cba99bc5646c8129ee2a8e2bac19811b3fc978aae67735d031`;
420 bytes differ intentionally in 146 ranges.

The n22c baseline keeps the passing n22b dump as `ds1-n22c-before.bin`.
Its 32 MiB successor is
`7321bcca0568b76e1cbbdaa38c408ccedbb37c70a89924c1f4497dffb759300f`;
407 bytes differ intentionally in 68 ranges.

The n22e baseline keeps the passing n22d dump as `ds1-n22f-before.bin`.
Its 32 MiB successor is
`e1ad2554e18c0d0bec23596849b28f74d8badead7d3d24f0626b8bf2baf9cb75`;
1 byte differs intentionally at `0xe7fc74` (0xcb -> 0xc1).

The n22g baseline keeps the passing n22e dump as `ds1-n22g-before.bin`.
Its 32 MiB successor is
`52c57ca2d00a1e7fd45f8c0ace895bbc560bb12f96e58cce16af1108e9d9f772`;
12 bytes differ intentionally (2 at 0xe7fc74..0xe7fc75 and 10 of guest-stack residue at 0x1ffed81..0x1ffed8f).

The n22h baseline keeps the passing n22g dump as `ds1-n22i-before.bin`.
Its 32 MiB successor is
`85c8b04a7f5324b2f2ea08a606892e35ef2148d7efb1c57beb07032164addb16`.
The validation saves changed the gate by 16,153,284 bytes (game updates unchanged); relative to the previous commit with the same
saves, 126 bytes differ intentionally across 51 ranges between 0xe7cb84 and 0x1ffd697.

The n23a baseline keeps the passing n22i dump as `ds1-n23a-before.bin`.
Its 32 MiB successor is
`824830c81cafdf100e6513b445bbb7c93e0045e9af6082fa31c649db10aa9c11`.
12,142 bytes differ intentionally across 1,260 ranges between 0x44c468 and 0x1ff78d3.

The n24a baseline keeps the passing n23a dump as `ds1-n24a-before.bin`.
Its 32 MiB successor is
`c08762246ef6e2f7797144a1c001d954275a31601cd9356d776267877dcf0196`.
13,246 bytes differ intentionally across 2,662 ranges between 0x612310 and 0x1fffd5f.

The n25a baseline keeps the passing n24a dump as `ds1-n25a-before.bin`.
Its 32 MiB successor is
`6361343539cff1dcaf0666f47d88bd7660c9f78c12bf988fed8c5deb81be9e49`.
764 bytes differ intentionally across 179 ranges between 0x7ff10 and 0x1fff8df.

The n26a baseline keeps the passing n25a dump as `ds1-n26-before.bin`.
Its 32 MiB successor is
`1b11d549f0d03df77e2d11ef5666d86d72ad27d9a9795e58287d5b67d3efc53b`.
3,101 bytes differ intentionally across 586 ranges between 0x50b588 and 0x1fff822.

The n27a baseline keeps the passing n26a dump as `ds1-n27-before.bin`.
Its 32 MiB successor is
`1117b223989b6ef2b9ad71be1a5fba7888afe766a714cb8978935454b22899ee`.
354 bytes differ intentionally across 63 ranges between 0x7ff3c and 0x1ffe7bf.

The n28a baseline keeps the passing n27a dump as `ds1-n28-before.bin`.
Its 32 MiB successor is
`ca775e8c5c5a5aff5c62d33b4c36fa58429c532a06280d15ffe5c50cd4018ef5`.
5 bytes differ intentionally at 0xe7cb84 and 0x1ffef38..0x1ffef3e.

The n29a baseline keeps the passing n28a dump as `ds1-n29-before.bin`.
Its 32 MiB successor is
`6a91ef1e52f363049d01fd5edd11f582e73a16ac1d32d4165ed467ccaf1d5449`.
1,410 bytes differ intentionally across 386 ranges between 0x50b588 and 0x1fff8df.

The n30a baseline keeps the passing n29a dump as `ds1-n30-before.bin`.
Its 32 MiB successor is
`e441b292373c674941aa57ab15a169dc6536dbcc5fc0ae5a58d8a524c808741b`.
425,083 bytes differ intentionally across 77,755 ranges between 0x44e178 and 0x1ffe629.

The n31a baseline keeps the passing n30a dump as `ds1-n31-before.bin`.
Its 32 MiB successor is
`37d83702dddb62972e2617926c7a833d11b3da19f1826849eab4812ff47fa7ba`.
14,019 bytes differ intentionally across 3,096 ranges between 0x44c468 and 0x18da675.

The n32a baseline keeps the passing n31a dump as `ds1-n32-before.bin`.
Its 32 MiB successor is
`f089b6541e1c6186d5de9133ff6b46976765b3e337922c8f269eff46f79ee082`.
114,455 bytes differ intentionally across 34,605 ranges between 0x44e178 and 0x1fffc5b.

The n34 baseline keeps the passing n32a dump as `ds1-n34-before.bin`.
Its 32 MiB successor is
`458daf9122cef65a7842cb7d7e7eff63cc9ca3815136be0d55843b15e3fbe5b9`.
92 bytes differ intentionally: FloatToStr's digit buffer at 0x52adf0 and old string-FILE residue
on the main stack and one thread stack.

## Areas left

By area, largest-first starting with fe, one area finished before the next.
Each area has one crate (`ssx3-game-<area>`); verified chunks are separate stacked PRs.
The previous AI/library/intersection stack (#190, #191, #193) is merged;
the front-end successor starts from main.
PS2 floats stay exact (VU0 becomes typed functions with the same arithmetic).
Remaining counts for the requested areas (installed-table inventory after n32a):
fe 278, sound 64, dirtysock 141, object 35, be 9, main 15, render 20, worldpainter 12,
visualfx 17, ui 10, bx 20, world 15, seg 7, camera 16, misc 28, intersect 0.
Next: the remaining held entries in `docs/porting/*-held.tsv`
(including `docs/porting/camera-misc-held.tsv`).
The two library EH fragments remain open above.
Hardware state (DMAC/INTC/timers/VIF,
`native-rendering.md` N6) comes last. Lists are cut by MIPS byte budget (about 3000 bytes per
list); list `k >= 2` of a unit goes in the module `<unit>_<k>.rs`, and each module has its own
gate word and magic.

## What is left of the kernel

`ssx3-ps2/src/kernel.rs` keeps the job registry and the frame poll (`run_steps`, re-polled while
`Cpu::wake` was called), the interrupt routing to the native handlers (`register_native_handler`,
`run_handler`), nested guest calls for the DMA kick (`run_guest`), the boot thread's stack and
heap (`InitMainThread`, `InitHeap`, `EndOfHeap`) and the syscalls that are hardware or firmware
settings (`SetGsCrt`, `GsPutIMR`, `SetVSyncFlag`, the SIF registers, the OSD configuration,
`FlushCache` as a no-op). No register-level function calls a removed service any more
(`python3 tools/kernel_users.py` lists those that do; the tail went in a second cluster: the
EAThread queries, the SIF multi-thread RPC and `sceSifRpcLoop`, the interrupt-context mask
wrappers, the libmpeg IPU transfer and its DMAC handler, `PS2ExecMan_v06`, the DirtyRpc reply
pump). Uncovered paths that halt with a message: the online stack (`DirtyRpc_Startup` when the
IOP answers, `DirtyRpc_Send`, `ssx_InstallPowerOffHandler` with `dev9` loaded and its power-off
thread), a USB keyboard that is present (its handler 0x40cf88 has no native version), the
`libcdvd`/`libmc` delay spins and `sceSifRpc` resends (they waited on alarms),
`EAThread_Destroy`/`WaitForExit`/`Exit`, `sceSifRpcLoop` with an empty queue, an m-RPC packet
reply that has not arrived, a callback wait of `PS2ExecMan_RunCallbackSync` with no count, the
never-started thread bodies (`libcdvd_CallbackThread`, `EAFile_CdReadThread`,
`libkernl_IntrHelperThread`, the DMA kick thread), and the `SSX3_NATIVE_KICK=0` and
emulated-GS kick paths. The generated reference code still makes the removed calls: the test
machine answers them as the old kernel answered a test (`difftest::reference_syscall`).

Next: the interrupt routing and the remaining syscalls become typed calls of the hardware model
(the hardware milestone).

## Verification

- `python3 tools/integrate_wave.py gate` must end with a replay that finishes; re-baseline per
  step (`target/gate/base/ds1.bin`, copies kept).
- The nine events (`ARA1 BRA2 CRA3 DRA4 ERA5 ASS1 ABA1 BHP1 ABC1:6`,
  `SSX3_EVENT=<code> target/game/ssx3-headless 1600`) without a panic; `tools/scenarios.py`'s
  eight scenarios (a race, a freestyle, an event at each peak, Conquer The Mountain, lodge, fresh
  card, monkey) without a halt.
- Full strict suite: `SSX3_DIFF_STRICT=args cargo test --profile game -p ssx3-game --features
  ssx3-game/ee-reference --lib` plus the native packages and `ssx3-ps2` (enable each native
  package's `ee-reference`, log to a file). Last milestone: the root run had 9955 passes,
  one inventory-only failure and one pre-existing ignore; the inventory was restored and
  nine focused strict root checks passed. The remaining 17 packages had 4296 passes and
  one pre-existing ignore. Shared `difftest`/`fakes` code is unchanged.
- Syscall counts per race run: `SSX3_TRACE_SYSCALLS=1`.
- Browser smoke test last, after the merge into `main`.

## Profiling

Profile of the game thread (`SSX3_EVENT=ARA1`, 2400 frames; the race starts at about frame 480):

1. `cargo build --profile profiling --config 'profile.profiling.inherits="game"' --config 'profile.profiling.debug="line-tables-only"' -p ssx3 --bin ssx3-headless` (about 6 minutes).
2. `dsymutil target/profiling/ssx3-headless -o target/profiling/ssx3-headless.dSYM`.
3. `SSX3_EVENT=ARA1 SSX3_INPUT="450:4000:2000" samply record --save-only --unstable-presymbolicate -o BASE.json.gz -- target/profiling/ssx3-headless 2400`.
4. `python3 tools/prof_report.py BASE` (the game thread is `ssx3-headless`).
5. For inlined frames: `atos -i -o target/profiling/ssx3-headless.dSYM/Contents/Resources/DWARF/ssx3-headless -l 0x100000000 <addresses>`
   (frame addresses plus 0x100000000; put a sentinel `0x1` between addresses to split the
   blocks). samply's inline frames are per symbol, not per address; atos cannot read the DWARF
   inside `.rlib` members without the dSYM.

The kernel costs nothing in it (`reschedule`, `run_steps`, `service_events` each below 1%).
One heavy process at a time.
