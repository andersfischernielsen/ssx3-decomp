# Single loop: the game without guest threads

Branch `feat/single-loop` (worktree `../ssx3-decomp-loop`), from `main` after
#83. Follows `guest-thread-removal.md` and `docs/investigation/native-thread-attempts.md`:
five of the seven guest threads are native; the SND thread (8), main (1) and
the worker (5) block in the middle of their bodies, which a single stack cannot
represent without making every function on those paths resumable.

Decision (owner, 2026-11-25): be as modern as possible. The end state is one
deterministic step per frame that the frontends call, with threads only where
they buy throughput. That gives up the byte-identical guest schedule, so
equivalence is defined anew (step 1) before anything changes.

## Modern shape

- One fixed-step `frame()`: tick, render, end-frame, sound pump, in a defined order.
- Sound: `ssx3-snd` driven from the frame step through a command queue; no guest
  SND thread, no mutex contention.
- Loading: async requests that complete into a queue (native files are already on).
- Waits (`DelayTicks`, frame wait, RPC replies): timers and synchronous completion.
- Real threads (job pool, render, audio) only where profiling shows a gain.

## Steps

1. **Acceptance first.** Define "equivalent" once the byte-identical RAM gate is
   gone: the race result, a per-frame hash of the game-logic state (excluding
   scheduler and stack memory), and screenshots at fixed frames. Record it on the
   old tree as the new baseline. Keep the old byte-identical baseline for the last
   commit before the change, so a regression can be bisected.
2. **A `frame()` step.** The tick, main's render and `EndFrame` become one function
   the frontends call per VBlank; the frame-semaphore waits go away.
3. **SND.** Drive `ssx3-snd` from the frame step through a command queue; remove the
   guest SND thread and the mutex contention.
4. **Worker and loading.** The worker's jobs become async requests that complete into
   a queue.
5. **Main's waits.** Replace the `DelayTicks` alarm waits with timers and synchronous
   completion.
6. **Delete.** Remove `threads.rs`, `corosensei`, the `StackSwitcher` and the guest
   kernel scheduler.
7. **Threads for real.** A job pool and a render and audio thread only where profiling
   shows a gain.

## Rules

- Steps 2 to 6 change behaviour; each one lands only after the step-1 checks agree
  with the step-1 baseline (race result, state hashes, screenshots).
- The byte-identical gate stays as the check up to the last step that keeps it.
- Browser smoke test last. Never push this branch without the owner's OK to merge.

## Status

| step | status |
| --- | --- |
| Worktree on `main` | ✅ |
| 1 Acceptance | ✅ `tools/accept.py record/compare`, `SSX3_STATE_LOG` |
| 2 `frame()` step | ✅ `Engine::step` runs the main thread on the driver's stack; it unwinds at `PS2ExecMan_WaitFrame` and re-enters there; boundaries inside in-place waits are made up (`Sched::host_frames`) |
| 3 SND | ✅ the mixer round runs as a frame step: `SND_EeThread` is a *step thread* (`kernel::register_step_entry`, `STEP_THREAD_ENTRIES`); the SIF handler's `iSignalSema` only wakes it, and `kernel::run_steps` runs the round from the top of the frame driver loop when nothing is nested and no thread is inside a lock. No preemption, no mutex wait for the round. The round is still guest code (a hand port); a command queue for game-thread SND calls is not done. (The old priority schedule, `SSX3_SND_THREAD=1`, is gone.) Acceptance: `tools/accept.py` (race, 4 scenarios without halts; screenshots differ by sub-frame jitter only, 2nd/6, same clock) |
| 4 Worker and loading | ✅ the worker (0x31ac60) is a step thread like SND: woken by its job semaphore, run from the frame driver loop, no priority preemption. Race RAM at exit and 2 scenarios are identical to the SND-step run. Jobs are still guest functions. The VSync thread (0x31ac08) cannot be a step: it has to preempt main (tried: the picture is wrong) |
| 5 Main's waits | ✅ `DelayTicks` etc. wait in place (the machine idles on main's frames) |
| 6a Threads that park once | ✅ the four (`INERT_THREAD_ENTRIES`: libkernl helper, `EAFile_CdReadThread`, libcdvd callback, `Renderer_DmaKickThread`) are never run: `StartThread` leaves them dormant (`SSX3_PARK_THREADS=1`, which ran them, is gone). `tools/accept.py`: state logs identical, screenshots identical |
| 5b Main's boot waits resumable | ✅ `EAFile_DelayTicks`'s wait (0x3e35fc) is a main-thread resume site: the chain `ssx_SystemInit` → `EAFile_Startup` → `EAFile_Init` → `EAFile_CdInit` → `EAFile_CdScanDir`/`EAFile_CdReset` → `EAFile_DelayTicks` has resume arms (return points added to `generated/entries.txt`; native `_resume` bodies by `tools/resume_port.py`; `CdReset`/`CdScanDir` split like the twin). `SSX3_TRACE_INPLACE=1` logs every wait that stays on the host stack: the main thread has none in the replay and the nine event runs; the byte gate is unchanged |
| 5c Worker's load chains resumable | ✅ `THREAD_yieldticks`' wait (0x3e5324) is a worker resume site; chains `InitLoadScreen_Enter` → `SSXApp_BootLoad` → `ssx_LoadNetModules`, and `GameModule_Load` → `AI_Init` → `AI_CreatePlayers` → `Rider_Load`, and the worker loop's job-call return have resume arms (`entries.txt`, `resume_port.py`). No thread waits in place in the replay or the nine event runs; gate unchanged |
| 6b VSync as a step | ✅ `PS2ExecMan_VSyncThread` is a step thread now (`STEP_THREAD_ENTRIES`). What blocked it: main holds a lock (semaphore 8, created with count 1) across its frame wait, and `run_steps` refused to run while any thread held a lock, so the woken VSync step never ran. With main unwound (empty `nest`) nobody is buried below a step, so the lock check is gone: a step that blocks on a held lock waits in place and the holder runs above it. Acceptance (`tools/accept.py`, race replay): same race state at every screenshot (position, rank, clock), only particle jitter differs (worst screenshot 4.25 at two frames of 24); the byte gate (legacy schedule) is unchanged |
| 6c One schedule | ✅ the byte gate runs on step mode (baseline recorded 2026-11-30 from the step-mode replay; the legacy baseline is kept as `target/gate/base/ds1-legacy.bin`). `SSX3_SND_THREAD` and `SSX3_PARK_THREADS` are removed: VSync, SND and the worker are always steps, the four parking threads always inert. With 5b, 5c and 6b, no in-place wait (a wait there is fatal now) in the race replay, the nine event runs and eight scenarios (a race, a freestyle, an event at each peak, Conquer The Mountain, lodge, fresh card, monkey); none halts. The in-place wait and nested scheduling (`Kernel::nest`, `idle_in_place`, priority) stay as a safety net for paths that no run reaches; a wait there is logged with `SSX3_TRACE_INPLACE=1` |
| 6 Delete | 🟡 `threads.rs`, `threads_switcher.rs`, `corosensei` and the `StackSwitcher` deleted. The scheduler and the thread/semaphore syscalls stay while guest code calls them: main (the game loop) and the four threads that park once are still guest threads; VSync, SND and the worker are steps. They go when the code that creates and waits on them is ported to Rust (the game-logic residue) |
| 7 Threads for real | ⬜ not started: needs a profile of the step-mode build first (the SND and worker rounds are the first candidates for another thread, since they now run to completion at the top of the frame) |

## Free of guest threads: milestones (2026-11-30, owner: "complete all of the list overnight")

State before: one schedule (step mode, the gate's baseline); VSync, SND and the worker are
step *threads* (a context, a guest stack and a semaphore each, created by guest code with
`CreateThread`/`StartThread`); main is a guest thread that unwinds at its waits; the kernel
still emulates threads, semaphores, alarms and the scheduler (`nest`, `idle_in_place`,
priority). All game code is hand-written Rust, but the ports are register-level translations
that still call the kernel the way the PS2 code did, so what changes is the kernel and its
users, not "porting from generated". The creators need no rewrite if the kernel recognises
task entries (`CreateThread`/`StartThread` of them make no thread).

Each milestone is committed on its own, checked with the byte gate (step-mode baseline;
if only thread-stack words differ, say so and rebaseline), `tools/accept.py` against the
previous recording, the nine event runs and the eight scenarios of 6c with
`SSX3_TRACE_INPLACE=1`.

| milestone | what | status |
| --- | --- | --- |
| M1 VSync task | `PS2ExecMan_VSyncThread` is a native *task* (`ssx3_ee_rt::task::TaskSpec`, `kernel::register_task`, `TASK_THREAD_ENTRIES`): `StartThread` records `(entry, arg)` and makes no runnable thread; a signal of its semaphore (`task_signal`, like `kick.rs`) counts a pending pass; `run_steps` runs the pass natively (`vsync_task_pass`: `App_VSyncCallback`, or the exit path when `+0x20` is set) at the top of the frame, in thread-id order with the other steps. Acceptance: equivalent (screenshots identical, at most 1 page differs at one frame, 0 at the end); the gate differs only in the VSync thread's stack page (227 bytes at 0x608000), baseline re-recorded with the owner's OK (old one: `ds1-step-m0.bin`) | ✅ |
| M2 SND task | `SND_EeThread` is a kernel task (`SND_TASK`): one pass = the loop body from the wait's return (`snd_ee_thread_run(c, once)`), the prologue registers set by the task; the semaphore is `state2 + 0x1aa4`. Acceptance: equivalent to M1 (screenshots identical, 1 page at the last frame); gate differs in 2 bytes of the SND thread's stack and one byte at 0xE7C204 (cycle-dependent); baseline re-recorded (owner's OK; previous: `ds1-m1.bin`) | ✅ |
| M3 Worker as a job runner | `PS2ExecMan_WorkerThread` is a kernel task (`WORKER_TASK`): a signal of the job semaphore (`this + 0x14044`) starts a pass natively; the pass's own `WaitSema` ends it (`wait_sema` intercept); a job that blocks at a resumable wait (`THREAD_yieldticks`, 5c) leaves its continuation in the thread record, resumed like a step thread when woken; a new pass starts only when the previous one is over. `STEP_THREAD_ENTRIES` is gone: no thread is created or scheduled for VSync, SND or the worker. Acceptance: equivalent to M2 (0 pages at the last frame, screenshots identical), nine events and eight scenarios: no halt, no in-place wait; gate differs in 4 bytes of the worker's stack; baseline re-recorded (previous: `ds1-m2.bin`) | ✅ |
| M4 Main is `frame()` | ✅ main runs on the frame driver's stack and unwinds at its registered waits (`PS2ExecMan_WaitFrame`, boot delays) back to `run_frame`, which is the engine's frame step; nothing schedules it (cooperative, no priority, no preemption, no nested waits). The thread record that remains for it is its saved context (the continuation `run_current_native` re-enters), not a scheduler entity | ✅ |
| M5 Native semaphores | ✅ semaphores are native counters (`Sema`) with a waiter list; the only waiters are continuations (main, a worker job); tasks take their signals before they reach the counter (`task_signal`) and their own loop wait ends the pass; `Sema.owner`/lock bookkeeping is gone. The thread and semaphore *syscalls* stay as the API the EA thread library ports and mutexes call (~170k `WaitSema`/`SignalSema` per replay, three mutex families and main's frame wait): they are thin handlers on these counters. A mutex is not a no-op: main holds semaphore 8 across its frame wait | ✅ |
| M6 Delete | ✅ deleted: `nest`, `idle_owners`, `held`, `on_stack`, `order`, `Sema.owner`, `idle_in_place`, `leave_stack`, the nested scheduling loop in `switch_to`, `best_eligible`, priority scheduling and preemption, `SSX3_TRACE_INPLACE`, the step-entry registry. A wait that is not a resume site and, in the booted game, a `StartThread` of an unregistered entry halt the machine with a message. What remains is inherent or test scaffolding: `Thread`/`Context` records are the saved continuations of main and a worker job and the id registry for the thread API (`ReferThreadStatus`, `GetThreadId`, `WakeupThread`); `reschedule` picks main when nothing else is pending; `host_threads=false` (unit-test machines, where a blocking call unwinds the function under test: about 30 event-delivery tests across the units depend on it, tried and kept) with the generic `trampoline` it needs |

Result: the byte-identical gate still passes (the final RAM of the race replay is
identical to the old baseline) with every thread native.

## Profiling

How the numbers in the roadmap's performance section were made (2026-12-01, `SSX3_EVENT=ARA1`, 2400 frames; the race starts at about frame 480):

1. `cargo build --profile profiling --config 'profile.profiling.inherits="game"' --config 'profile.profiling.debug="line-tables-only"' -p ssx3 --bin ssx3-headless` (about 6 minutes; the normal cache is untouched).
2. `dsymutil target/profiling/ssx3-headless -o target/profiling/ssx3-headless.dSYM` (needed to resolve inlined frames with `atos -i`).
3. `SSX3_EVENT=ARA1 SSX3_INPUT="450:4000:2000" samply record --save-only --unstable-presymbolicate -o BASE.json.gz -- target/profiling/ssx3-headless 2400`.
4. `python3 tools/prof_report.py BASE` prints self and inclusive time per function for each thread; the game thread is `ssx3-headless`.

One heavy process at a time. Kernel check: `reschedule`, `run_steps`, `service_events` and the task passes should each stay below 1% of the game thread.

## Next: what is left after M6

1. ✅ **Removed the `host_threads=false` unit-test mode and the trampoline** (PR #127). The flag is gone and the trampoline is `machine::run_nested`. The event-delivery tests (`difftest/events.rs`) needed no rewrite: a ready frame outside `run_frame` unwinds the function under test (see "How the native kernel works"). The first attempt had lost the `sched.host_frames` catch-up and failed the gate; the catch-up was kept.
   `sched.host_frames` was handled in step 4 below (it moved out of the machine into `Engine`). Folding it with `frame_ready` into one `pending_frames` counter was examined and dropped: `frame_ready` is "a VBlank came up during this `run_frame` iteration" (cleared at the start of each of the up to 8 catch-up iterations in host-clock mode), so a single counter would end an iteration at once whenever an earlier one left VBlanks pending.
2. 🟡 **The `Thread`/`Context` records** shrank (the Suspend state is gone) but stay. `Context` is the full register file that a resume arm restores (main at its frame wait, the worker's job), and the `Thread` fields that `ReferThreadStatus` reports are guest-visible. They go when the code at those resume points is native Rust control flow instead of register-level ports.
3. 🟡 **The thread API is pruned to what the game calls**, not yet replaced. Over the replay, the nine events and the eight scenarios the game makes only these calls: `CreateThread`, `StartThread`, `ChangeThreadPriority`, `GetThreadId`, `ReferThreadStatus`, `RotateThreadReadyQueue`, `SleepThread`, `iWakeupThread`, `CreateSema`, `DeleteSema`, `SignalSema`, `iSignalSema`, `WaitSema`, `PollSema`, `SetAlarm`. Every other thread, semaphore and alarm syscall now halts with a message (`DeleteThread`, terminate, release-wait, wakeup, cancel-wakeup, suspend and resume, the interrupt variants of priority, rotate and refer, `ReferSemaStatus`, `ReleaseAlarm`). The callers: `SND_MutexLock/Unlock` and `EAMutex_Lock/Unlock` (about 500k and 86k-172k calls a replay), `EAThread_Yield` (83k), the init and teardown paths (`PS2ExecMan_Init`, `SND_IopInit`, `Renderer_Init`, `EAFile_CdInit`, `EAFile_DelayTicks`, `sceSifCallRpc`, `sceSifBindRpc`), `PS2ExecMan_WaitFrame`/`VSyncThread`, `PS2GraphicsMan_EndFrame`, `libcdvd`. What blocks replacing them with host-side primitives: these ports write their stack frames and the mutex fields (owner thread id, depth, semaphore id) into guest RAM, so a native mutex changes RAM and needs a gate re-baseline (owner's OK); `ssx3-game` also reaches the kernel only through the `syscall` hook, so typed calls need a hook in `ssx3-ee-rt`. The order that works: port the callers to typed Rust that keeps the RAM layout, then move the hot ones (`SND_Mutex*`, `EAMutex_*`, `EAThread_Yield`) to a native mutex behind a re-baseline, then delete the handlers.
4. ✅ **Dropped the host-frame contract in the machine** (PR #127). `machine::run_frame` runs until at least one VBlank has passed (a slice can cross several) and `sched.frames` says how many; `sched.host_frames` and the catch-up are gone from the machine. The one-VSync-per-step promise that the frontends rely on (the windowed app's pacer, the browser) lives in `Engine::step` now: it returns at once while `Engine::frames()` is ahead of the VSyncs it has returned for (`Engine::delivered`). The byte gate stays identical, no frontend changed. A frontend that wants to present only the latest image after a long slice can compare `frames()` before and after instead; none does yet.

## Getting rid of the PS2 semantics (decided 2026-12-01)

Goal: no register-file continuations, no guest stack frames as storage for locals, no kernel thread/semaphore/alarm services, no guest-RAM mutex structs. The game is `loop { tasks(); main_frame(); }` in typed Rust.

Decisions (owner):
- **Time model: new.** Native code does not charge cycles. One call of the main frame function is one VSync; game time is frames over the game rate. Code that is still register-level keeps the cycle counter, advanced by a fixed budget per frame (instead of by what it executes), for the remaining cycle-based consumers (SPU2, timers, alarms). VBlank, SND tick and alarm timing therefore stop depending on what the code does; load times and audio sync shift once and are re-validated.
- **Gate: re-baseline per step**, old copies kept (`target/gate/base/`), said in the PR. The byte gate becomes a gate on the game-state regions; equivalence is judged by the nine events, the eight scenarios and screenshots.
- **PRs: three milestones.** (A) the main frame function and the load chains; (B) worker jobs, native I/O completions and interrupt handlers; (C) native sync in place of the semaphores and mutexes, then the kernel deleted.
- **Uncovered paths** (online, movies, USB keyboard, some memory card flows) halt with a message and are listed here as work, not converted blind.
- **Style: hybrid.** Long sequential load chains are `async fn` run by one small executor that the frame driver polls once per frame (no tokio, no wakers; the `Cpu` is passed back in on every poll, never held across an `.await`). The per-frame main function is a plain function; state that must be inspected or saved is an explicit enum.

Blockers to work through, in order: (1) the differential test cannot compare registers and stack garbage of a typed rewrite, so these functions get a boundary oracle (the structures they write, the calls they make, their return value) next to the generated twin; (2) readers of the same guest memory (load objects, mutex fields, thread and semaphore ids) must be ported before the structure moves; (3) I/O completions (CD, SIF RPC, libcdvd) and interrupt handlers (`SND_SifCmdHandler`, `EAFile_AlarmHandler`, VBlank signal) become native; (4) semaphore 8 is held by main across its frame wait: assert that no task pass needs it while main is parked. First experiment: `Rider_Load` as an `async fn`, to see the cost of the `&mut Cpu` handle before the other chains follow.

### Milestone A status (PR stacked on #127)

- ✅ A1: `ssx3_ee_rt::exec` — `Executor`, `Ctx::with` (scoped `&mut Cpu`, never across an `.await`), `Ctx::sleep(frames)`; three tests.
- ✅ A2: the worker's job call asks `Hooks::start_job` first; a job registered in `NATIVE_JOBS` runs on the executor (`Machine.jobs`, polled once per VBlank in `run_steps`, as the task's thread, Running while polled; the task takes no new pass while `busy`). First job: `GameModule_Load` (0x22ebc8) with `AI_Init`, `AI_CreatePlayers` and `Rider_Load` as `async` bodies (`*_job` next to the originals). The two waits became frame sleeps (`THREAD_yieldticks(1)` in `Rider_Load`, `EAThread_Yield(0)` in the preload loop). The bodies are still register-level (`Ctx::raw`); the job owns its register file (`exec::Regs`), so they survive an `.await` without the kernel's `Context`. Gate re-baselined (old copy `ds1-pre-a1.bin`; 539 pages differ: the load now takes whole frames); nine events and eight scenarios clean.
- ✅ A3: second chain `InitLoadScreen_Enter` → `SSXApp_BootLoad` → `ssx_LoadNetModules` (`THREAD_yieldticks(10)` is `sleep(10)`). With both chains async the worker has no resume site left (`NATIVE_THREAD_ENTRIES` lists none for it); nine events, eight scenarios and the replay run without a halt. Gate re-baselined again (`ds1-a1.bin` is the A2 state). The old register-level bodies and their `_resume` arms stay as the differential references until the async bodies are typed.
- ✅ A4: **main is a job.** `crt0`'s entry (0x100008), `ssx_main`, `App_Run_MainLoop`, `App_RunModuleLoop` and `PS2ExecMan_WaitFrame` are `async` bodies (`game/bx/mainjob.rs`; every call goes through `acall`, which runs the jobs of that file for their addresses). The frame wait polls the frame semaphore and yields to the driver (`Ctx::yield_now`); the driver polls the jobs on every `run_steps` iteration, so the VSync task's signal is seen in the same pass. `EAFile_DelayTicks` (the boot waits, 15 frames deep) no longer blocks: it advances the clock and delivers the events due on the way. With that the kernel no longer schedules a thread: **deleted** `Thread.step/native/resume_tail`, step threads, `run_native*`, `run_current_native`, `NATIVE_THREAD_ENTRIES` and `register_native_entry`, `native_slices`, `boundary_in_native`. A job or a task pass that blocks in the middle halts with a message; a pass ends at its own wait. Gate re-baselined (old copy `ds1-a3.bin`); nine events, eight scenarios and the replay without a halt.
- ✅ A5: **the jobs are typed.** `GameModule_Load` (`gameloadjob.rs`), `AI_Init`/`AI_CreatePlayers`/`Rider_Load` (`aijobs.rs`), `InitLoadScreen_Enter`/`SSXApp_BootLoad`/`ssx_LoadNetModules` (`bootloadjob.rs`), and the main chain (crt0, `ssx_main`, `cAppMan::run`, `cAppMan::mainLoop`, the frame wait: `mainjob.rs`, `appmain.rs`) are `async` Rust over the readable C++: locals are Rust variables, no `Frame::open`, no S registers, no cycle charges, no `Ctx::raw`. Guest calls go through `gcall`/`gvcall` (they zero the argument registers the callee does not take). The only awaits are frame sleeps (`THREAD_yieldticks`, `EAThread_Yield`) and the frame wait. Checked by the **boundary oracle** (`difftest::fakes::boundary`): the same guest calls with the same arguments (trailing zero arguments are unused) and the same RAM outside the stack window, against the old register-level body, over its fixtures: 5 tests. The old bodies stay as the references (and as the code other callers run); the generated async copies are deleted. Gate re-baselined (old copy `ds1-a4.bin`); nine events, eight scenarios and the replay without a halt.

### Milestone B status

- ✅ B1: **the loop threads are jobs.** VSync, SND, the worker (and main) are registered as thread jobs (`game::bx::loopjobs::THREAD_JOBS`); `StartThread` of such an entry spawns the job with the thread's gp and stack and its argument in `a0`. Each loop waits for its semaphore (a `PollSema` poll that yields the machine) and runs one pass; the worker is typed (wait, shutdown check, run the job's `vtable[0x10]`, clear the slot) and awaits registered async jobs (`WORKER_JOBS`) directly. Deleted: `Task`, `run_task`, `task_signal`, `task_of_sema`, `register_task`, the busy flag, `Hooks::start_job`, `WORKER_TASK`; `best_ready` is `None` (the kernel schedules nothing). The driver polls the jobs again while a round signalled a semaphore. Gate re-baselined (old copy `ds1-b0.bin`); nine events, eight scenarios and the replay clean.

- ⬜ B2: **interrupt handlers and alarms.** What the game registers in a race run (`SSX3_TRACE_SYSCALLS`): INTC VBON (2): `SND_VBlankHandler` 0x3c1980 (bumps a VBlank counter), `Renderer_VBlankStartIntc` 0x3825c0 (the graphics manager's `handleVblank`: counts the blank, and after a finished frame signals the kick semaphore); VBOF (3): `PS2ExecMan_VBlankEndIntc` 0x31a490 (calls `PS2ExecMan_VBlankSignal` with the FPU saved); VIF1 (5) `intc_handleVif1` 0x362340 (cancels a VIF1 stall); VU1 (7) `intc_handleVu1` 0x3623a8 (nothing); TIM1 (10) `tmrint` 0x3e4db8 (the EA timer tick and its eight sub-routines); DMAC channel 1 `dmac_handleVif1End` 0x382650 (advances the kick state), channel 5 `sceSifCmdIntrHandler` 0x426230. All are small and have readable C++ (except the SIF one). `kernel::service` runs them through `run_guest`, which saves the whole register file, sets COP0 status and a kernel stack, because the code they interrupt is register-level and may be anywhere in a function: that save is what keeps the handlers invisible to it. The step is typed `fn(&mut Cpu, cause, arg)` handlers registered by entry address and called by `service` without the nested guest run, with the register save kept until the interrupted code is typed.
- ⬜ B3: **I/O completions.** `sceSifCallRpc` and the SIF command channel (DMAC channel 5 → `sceSifCmdIntrHandler` → RPC end functions → `iSignalSema`), libcdvd and the EA file layer wait for completions through semaphores signalled from those handlers. They need the SIF/RPC library as typed Rust (bind, call, check-status, the command-packet handlers) with the native HLE servers answering directly. Until then these completions are the semaphores of milestone C.

### Milestone C status

- ✅ C1: **mutexes and yield are native** (`game/lib/mutex.rs`): `EAMutex_Lock/Unlock`, `SND_MutexLock/Unlock` are the owner and depth words and nothing else (no semaphore wait or signal, no `GetThreadId` syscall: `Hooks::thread_id`), `EAThread_Yield(0)` only delivers due events. A job never loses the machine inside a lock, so a lock another thread holds halts with a message. Per race run: `GetThreadId` 213k → 12, `SignalSema` 85k → 4.7k, `WaitSema` 82k → 1.5k, `RotateThreadReadyQueue` 21k → 0, `ReferThreadStatus` 21k → 71. The mutex words keep their layout; their semaphores are no longer used (RAM differs: gate re-baselined, old copy `ds1-b4.bin`).
- What is left of the kernel after C1 (per race run): the frame handshakes between jobs and handlers (`SignalSema`/`iSignalSema`/`WaitSema` of the VSync, kick and SND semaphores, ~10k each), `CreateSema`/`DeleteSema` (29), thread creation and start for the four job threads, interrupt handler registration, alarms, `PollSema` for main's frame drain. These are the code of `PS2ExecMan`, `PS2GraphicsMan_EndFrame`, the SND library and libcdvd, which are still register-level; the semaphores go when those are typed.

## How the native kernel works (after M1-M4)

- **Tasks** (`ssx3_ee_rt::task::TaskSpec`, `TASK_THREAD_ENTRIES`): VSync, SND and the worker.
  `StartThread` of their entry records the argument and makes nothing runnable. A signal of
  the task's semaphore (`task_signal`, SIF handler, vblank handler or game code) counts a
  pending pass; the frame driver's `run_steps` runs the pass natively, at the top of the loop,
  on the driver's stack, in thread-id order, with the task's thread id, gp and a stack of its
  own. A pass runs to completion (VSync, SND) or to the task's own wait, where `wait_sema`
  ends it. A worker job that blocks at a resume site leaves its continuation in the thread
  record (`step = true`) and goes on when woken.
- **Main** (the crt0 thread) runs on the driver's stack and unwinds at a wait it is
  registered for (`NATIVE_THREAD_ENTRIES`: the entry and the syscall return addresses where
  it may unwind). Its frames are rebuilt by re-entering at the return address: every function
  between the entry and the wait is a dispatcher-shaped port with resume arms
  (`generated/entries.txt` return points, `tools/resume_port.py`).
- **Cooperative scheduling**: a running thread keeps the machine until it blocks or exits;
  `reschedule` then picks the best ready thread (`best_ready`). Nothing preempts, nothing nests
  on the host stack, nothing waits in place: a wait at a site that is not registered halts the
  machine with `thread N waits at ra ..., which is not a resume site` and a stack walk of the
  guest stack (the chain to add return points for).
- `run_frame` returns at a VBlank.
- One mode only (the `host_threads` flag is gone). `run_frame` counts as the frame driver
  (`sched.driving`); a unit test that drives one function outside it gets a ready frame as an
  unwind (`c.pc |= UNWIND`), which `difftest::events::drive` re-enters. Interrupt handlers run
  to completion through `machine::run_nested`.

## Step 3 design: the SND round as a frame step

Today `SND_EeThread` (0x3c19a8) is a native guest thread: it waits on the mixer
semaphore (`state + 0x1aa4`), which the SIF command handler (`SND_SifCmdHandler`,
0x3c1578, command 0) signals once per audio frame through `iSignalSema`; it then
runs one mix round and waits again.

Plan:

1. Split `snd_ee_thread` into the setup (the constants it loads into the saved
   registers) and `snd_round(c)`, one round from the mix-flag test to the
   post-mix hooks. The thread body becomes `loop { wait; snd_round }`, so the
   gate stays identical while this is done.
2. Register the entry as a *step entry* in the kernel: StartThread of it creates
   no runnable thread; the signal on its semaphore only counts a pending round.
3. The frame step (`run_frame`, after the frame's guest work) runs the pending
   rounds on the driver's stack (`call_guest` with the sound stack as sp), unless
   a thread holds the SND lock (`Kernel.held`); then the round is deferred to the
   next frame step. No thread, no mutex wait, no mid-body block.
4. The byte-identical gate stops holding at this step (the mixer runs at a
   different point of the frame). Acceptance is `tools/accept.py` (race result,
   per-frame state hash, screenshots) and the audio output; the old baseline
   stays for bisecting.

## Step 1: acceptance (done)

`SSX3_STATE_LOG=path` (headless) writes, every `SSX3_STATE_EVERY` frames, a hash of each
4 KiB page of EE RAM with the guest thread stacks and `InitMainThread`'s stack left
out (`crates/ssx3/src/state_log.rs`). `tools/accept.py record DIR` runs the gate replay
with it, takes screenshots every 250 frames and keeps the final RAM; `compare A B`
says "RAM identical", or reports the first differing frame and pages, how the number of
differing pages evolves, and the screenshot differences. A change of schedule is
accepted when the last logged frame differs in at most `PAGE_TOL` pages and every
screenshot is within `SHOT_TOL` (defaults 64 pages, 2.0). Both runs of the unchanged
tree compare identical, and a corrupted log is found.

Baseline of the byte-identical tree: `target/accept/base0` (not in git; record it again
with `tools/accept.py record` on the last commit before a behaviour change).
