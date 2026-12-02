# Single loop: the game without guest threads

Goal: the game is `loop { tasks(); main_frame(); }` in typed Rust. No register-file
continuations, no guest stack frames as storage for locals, no kernel thread, semaphore or alarm
services, no guest-RAM mutex structs. The branch stack is #127 (no host threads) → #129
(milestone A) → #131 (B) → #133 (C), merged in that order.

History in one paragraph: the kernel used to run the game's seven threads as coroutines, then as
nested calls that unwound at registered waits, then as native "tasks" and "step threads". All of
that machinery (coroutines, `threads.rs`, `corosensei`, the `StackSwitcher`, tasks, resume arms,
`NATIVE_THREAD_ENTRIES`, the priority scheduler) is deleted. `git log` has it.

## Decisions (owner)

- **Time model: new.** Native code charges no cycles. One call of the main frame function is one
  VSync; game time is frames over the game rate. Code that is still register-level keeps the
  cycle counter, advanced by a fixed budget per frame, for the remaining cycle-based consumers
  (SPU2, timers, alarms).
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
- **Typed guest calls** (`ssx3-game/src/call.rs`): `gcall(c, addr, args)` zeroes the unlisted
  argument registers; `gvcall(obj, vtoff, slot, args)` calls a gcc 2.9x vtable slot
  (`{i16 delta; i16; u32 fn}`). The EE ABI passes eight register arguments (a0-a3, t0-t3), the
  ninth at the caller's `sp+0`.
- **Threads are jobs.** `register_thread_job(entry, job)`; `StartThread` of a registered entry
  spawns the job with the thread's gp and stack and its argument in `a0`. The kernel schedules
  nothing: a job that blocks outside a poll hook, or is preempted, halts with a message.
  VSync, SND, the worker and main are jobs (`game/bx/loopjobs.rs`, `mainjob.rs`).
- **Interrupt handlers are Rust** (`game/bx/handlers.rs`, `kernel::register_native_handler`,
  `kernel::run_handler`): SND vblank, renderer vblank start and VIF1 DMAC, ExecMan vblank end,
  VIF1, VU1, the library tick (EATimer), the SIF command interrupt and the sound driver's
  user-command-1 handler.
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
| C3 | Delete the kernel. | ⬜ |

## What is left of the kernel (per race run)

The frame handshakes between jobs and handlers (`SignalSema`/`iSignalSema`/`WaitSema` of the
VSync, kick and SND semaphores, about 10k each), `CreateSema`/`DeleteSema` (29), thread creation
and start for the four job threads, interrupt handler registration, alarms (kept: libgraph's
`sceGsSyncPath` and `sceDmaPause` use them for timeouts and their tests drive them), `PollSema` for
main's frame drain. They belong to the register-level `PS2ExecMan`, `PS2GraphicsMan_EndFrame`, the
SND library and libcdvd / the EA file layer; the semaphores go when those are typed. The `Thread`
and `Context` records stay as the thread API's id registry until then.

Order that works: type the caller (keeping the RAM layout the readers still see), then replace
its semaphore with a flag or a direct call behind a gate re-baseline, then delete the handler.

## Verification

- `python3 tools/integrate_wave.py gate` must end with a replay that finishes; re-baseline per
  step (`target/gate/base/ds1.bin`, copies kept).
- The nine events (`ARA1 BRA2 CRA3 DRA4 ERA5 ASS1 ABA1 BHP1 ABC1:6`,
  `SSX3_EVENT=<code> target/game/ssx3-headless 1600`) without a panic; `tools/scenarios.py`'s
  eight scenarios (a race, a freestyle, an event at each peak, Conquer The Mountain, lodge, fresh
  card, monkey) without a halt.
- Full strict suite: `SSX3_DIFF_STRICT=args cargo test --profile game -p ssx3-game --features
  ssx3-game/ee-reference --lib` (about 50 minutes, log to a file); last result 14,280 passed.
- Syscall counts per race run: `SSX3_TRACE_SYSCALLS=1`.
- Browser smoke test last, after the merge into `main`.

## Profiling

Profile of the game thread (`SSX3_EVENT=ARA1`, 2400 frames; the race starts at about frame 480):

1. `cargo build --profile profiling --config 'profile.profiling.inherits="game"' --config 'profile.profiling.debug="line-tables-only"' -p ssx3 --bin ssx3-headless` (about 6 minutes).
2. `dsymutil target/profiling/ssx3-headless -o target/profiling/ssx3-headless.dSYM`.
3. `SSX3_EVENT=ARA1 SSX3_INPUT="450:4000:2000" samply record --save-only --unstable-presymbolicate -o BASE.json.gz -- target/profiling/ssx3-headless 2400`.
4. `python3 tools/prof_report.py BASE` (the game thread is `ssx3-headless`).

The kernel costs nothing in it (`reschedule`, `run_steps`, `service_events` each below 1%).
One heavy process at a time.
