# Native rewrite brief

You are a **subagent** (a writer) in the SSX 3 repository. The orchestrator gave you one unit
file under `crates/ssx3-game/src/game/` and a list of functions (`list-nN.txt`: addresses, names,
dossier paths, the old register-level Rust body, and what the cluster must stop using). Rewrite
each function, in the order given, as typed Rust with a test against the old body. Then report
and stop.

The goal is to remove PS2 semantics from the game (`AGENTS.md`, "The native loop"). This brief
is binding; the orchestrator adds lessons at the end after each cluster.

## Scope

- Only the functions on your list, then stop. Finish each one (code and test) before the next.
  If one is too hard, say why and leave the old body in place; never leave a half-converted
  function installed.
- Edit **only** your unit file (and a new file the orchestrator named). Never edit
  `overrides.txt`, `Cargo.toml`, `lib.rs`, a `mod.rs`, the kernel (`ssx3-ps2`) or `ssx3-ee-rt`.
  **Never run cargo** (build, test, check): the orchestrator builds, one heavy process at a
  time. Never commit.
- Other writers work at the same time in other files; scratch files go in a subdirectory named
  after your list (`target/gate/nN/<list>/`).

## Sources

- The old Rust body in the unit is the authority for what is observable (RAM writes, calls and
  their arguments, return value). Ghidra's pseudo-C and the C++ in the dossier
  (`python3 tools/refsrc.py <name>`; `devvydont-ssx3`, fallback `peak3-ssx3`) are readability
  aids: use them for structure, field names and types, and check the old body when they differ.
- `docs/investigation/structs/` and `naming.md` for field layouts and class maps.

## What "native" means here

- **Typed signature, typed locals.** Arguments and results are Rust values; locals are Rust
  variables. No `Frame::open`, no `c.g[...]` for locals or temporaries, no S-register saves, no
  `call_ptr` return-address bookkeeping inside the body. Registers appear only in the thin adapter
  that is installed in the override table (read `a0`..`a3`/`t0`..`t3`, call the typed function,
  write `v0`, `abi::ret(c)`), and where a register-level callee needs them (`gcall` sets them).
- **No cycle charges.** Native code charges none (the new time model, `docs/plans/single-loop.md`).
  Do not copy `c.cycles += n`.
- **Guest state stays where the readers still see it.** A struct that register-level code reads
  keeps its address and layout: read and write it through named offsets (constants with the C++
  field name), not magic numbers. State only your code uses becomes a Rust value.
- **Calls into code that is still register-level** go through `crate::call::gcall(c, addr, [args])`
  (unlisted a0-a3 are zeroed) and `gvcall(obj, vtoff, slot, args)` for gcc 2.9x
  vtable slots (`{i16 delta; i16; u32 fn}`, `this = obj + delta`). Eight register arguments
  exist (a0-a3, t0-t3), and `gcall` forwards all eight supplied words. Unspecified t0-t3
  remain untouched for bridges that prepare whole-register arguments explicitly.
  More than eight arguments are rejected; the ninth is on the stack
  at the caller's `sp+0`. Check `Result` (`Unwound`
  ends the function). Calls to functions already typed are direct Rust calls.
- **Kernel services disappear.** A semaphore wait that polls becomes a poll hook or an `.await`
  point in a job (`Ctx::sleep`, `Ctx::yield_now`, `Hooks::poll_sema`); a mutex is its owner/depth
  words (`game/lib/mutex.rs`); a SIF/IOP exchange is a hook call (`Hooks::sif_rpc`,
  `game/lib/sifrpc.rs`, `game/lib/sndlink.rs`). Anything that would block with no other job to
  run halts with a message (`(c.hooks.fatal)(c, pc, "what")`); never spin.
- **Awaits.** A function that waits is `async fn(cx: &mut Ctx, ...) -> Flow`. Take the machine
  with `cx.cpu()` for a statement at a time; never keep a `&mut Cpu` across an `.await` (the
  compiler rejects it; do not work around it with raw pointers).
- **PS2 arithmetic stays exact where observable.** Floats go through the PS2 float helpers
  (`ps2f`, `c.mul_s` and friends) when the result reaches guest memory or a comparison the game
  makes; plain `f32` where the old code only used IEEE-identical operations. Say which you chose.
- Uncovered paths (a branch no fixture or run reaches) are still converted; if you cannot, halt
  with a message there and list it in your report.

## Tests

One `#[test]` per function, from `difftest::fakes::boundary(old, typed, seeds, setup)`:

- `old` is the old register-level body (installed under its own name, or its `__generated` twin),
  `typed` the new adapter, `setup` builds a machine state from a seed. Fakes are deterministic
  (`fake_det`: a callee's result depends on its call index and target only), so both sides see
  the same callees.
- It compares the guest calls (same targets, same arguments; trailing zero arguments are
  ignored) and the RAM outside the stack window, and the return value. Fixtures must reach every
  branch; list the branches your fixture reaches in a comment, and say which you could not reach.
- A function that awaits: use `run_job` with a driver that polls it to completion; compare as above.
- A function with no guest-visible effect except through hooks (the SND link): test through a
  recording hook (see `game/lib/sndlink.rs`).
- The test's outcomes are recorded and replayed on another platform without the oracle
  (`docs/porting/oracle-vectors.md`). So the fixture writes no game data and reads no file, and
  computes the same bits everywhere: `difftest::Portable` (`x.psin()`, ...) in place of host
  libm, `difftest::canon(v)` for host arithmetic that can meet a NaN, `difftest::fmin` in place
  of `f32::min`. Call old bodies only through the harness.
- Never weaken a fixture to hide a failing case without saying so. In a failing test's
  `"x vs y"` lines, x is the old body and y the typed one.

## Report

Per function: rewritten or left (why), the test and the branches it reaches, what in the old
body you did not reproduce on purpose (cycle charges, register garbage, stack frames), the
kernel services the function no longer uses, and anything uncertain.

## Lessons

(The orchestrator appends pitfalls more than one writer hit.)

- **Crossing the kernel boundary (C3).** Test a rewrite that drops kernel calls with
  `fakes::boundary_mapped(old, typed, seeds, setup, map, skip)` and the generated twin as `old`:
  `kernel_map` drops semaphore, thread-id, priority, cache and thread-lifecycle calls (a semaphore
  call answers its id), turns `CreateThread`+`StartThread` into `hook::START_JOB`, handler calls
  into `hook::ADD_HANDLER`/`REMOVE_HANDLER` and interrupt masks into `hook::IRQ_ENABLE`; wrap it
  for what a unit maps differently, and list the RAM the old body wrote kernel ids into in `skip`.
  The map applies to both sides and to real (traced) callees; pointers into the test stack count
  as equal.
- **Every boundary fixture sets `c.pc`** to the function's address: the harness looks up by it what
  the function returns, and a dispatcher-shaped old body (`if c.pc != ENTRY { return entries(c) }`)
  otherwise jumps to 0.
- **Callee answers must end the old body's loops.** A fake that keeps a retry or spin loop going
  runs into the cycle budget ("runaway on test data"); script answers that end every loop within
  a few rounds, and leave branches only an endless old loop reaches to a typed-only test.
- **Debug prints of stack-derived values** (an RPC's failure code, `Deci2Call` buffers) are not
  worth matching: answer the callee with a gated fake so both sides print the same thing.
- **A function the old body calls through the call table stays a `gcall` by address** in the
  typed body (same-unit calls included) so the call logs match; direct Rust calls come after the
  old bodies are deleted.
- **Rust-owned results still need compatibility writes at their original points.** A guest
  output pointer can alias the input or state read by a later call; deferring its store until
  return changes behavior. Compose the real old producer in wrapper boundaries and drop only
  its now-internal call, keeping external argument journals and alias-mutation fixtures.
- **Same unit, same state struct.** Typed state shared by a signaller and a waiter is one
  `#[derive(Default)]` struct reached with `c.state::<T>()`; the signaller calls `c.wake()`.

- **A wait for something the machine finishes over time must let time pass.** Native code
  charges no cycles, so a loop that polls a hardware register, an IOP answer (a SIF register)
  or a timer tick never sees it change unless each round advances the clock and delivers what is
  due. Do that through `ssx3_game_base::waits` (`wait_round` is the bounded poll, `pass(c, d,
  at)` with a named `Time` step), never by adding to `c.cycles`, with a bound of about a second
  of scanlines (`waits::MAX_WAIT`) and a halt after it. A loop over guest state only the game
  changes (a list walk) needs no time.
- **`SP` in a sys test module is the difftest stack constant** (`crate::difftest::SP`, a `u32`),
  not the register index: write `c.g[ssx3_ee_rt::cpu::reg::SP]` there.
- **Jump tables and other `.rodata` the old body reads are zero in the test machine.** A
  generated body that dispatches through a table then "calls" pc 0 (`old: [0, ...]` in the
  call log). Write the table words from `orig/SLUS_207.72` into the fixture (or load the image
  with `fakes::elf_image`), and keep fixture tables inside their real extent: a write past the
  end lands in the next table the old body reads. Copy the words, never order them by guess: an
  invented table steers the old body the same wrong way as the port, and the test passes on a
  wrong case mapping (`evAddCash` showed the collectible popup for trick cash, issue #280).
- **Stack words the old body reads but never writes** (stale `done` flags, a soft-float
  helper's scratch) differ between the old frame and the typed one: zero the stack window in
  the fixture, so both sides read the same thing, instead of copying the garbage.
- **Plain `lw`/`sw`/`lh`/`sh` on an unaligned address faults on the PS2.** Keep fixture
  pointers aligned wherever the old body uses plain loads and stores; only `lwl`/`lwr`/`ldl`/
  `ldr` paths take unaligned pointers.
- **Leftover FPU registers are not outputs.** When a fake callee returns a float, give it a
  result that depends on its arguments; otherwise the old body stores whatever its own
  constants left in `f0`, and the test compares register leftovers.
- **Native paths come first.** If the code being replaced went through a hook (`sif_rpc`,
  `kick`, ...) before falling back to a guest stub, the typed body keeps that order; the
  boundary test then sets the hook to answer `None` for the stub path, and a second test checks
  the hook path.
- **`a(c, b(c))` does not compile** (two mutable borrows of `c`): read into a local first.
- **An argument the old body passes through in a register is a real argument.** A wrapper
  that calls on without touching `a1`..`a3` hands its own arguments to the callee
  (`SNDSTRM_CalcMemSizeEx` passes the chunk count on to `SNDSTRM_CalcMemSize`). `gcall` zeroes
  omitted `a0`..`a3` and preserves omitted `t0`..`t3`, so a dropped fifth argument that the old body
  only forwards compares equal and leaves no audit row. Read the old body's call sites and pass
  every argument it forwards.
  Ghidra can infer a unary forwarding wrapper even when it preserves `a1` deletion flags
  for its destructor target (`0x001d5428`); follow the target's reads, not just the header.
- **A wait on the machine advances to the next event, at most a scanline.** A fixed scanline
  per poll overshoots the old polling loop and shifts the game's timing (the gate drifts by
  megabytes); `waits::pass_to_event` keeps it close.

- **A fake's log may skip only what the callee really ignores.** A table of "arguments this
  callee takes" that is one short hides a dropped argument (`World_GetSectionScriptFunc(cache,
  handle)` logged only `cache`; the typed body lost `handle` and every world script ran the
  wrong function). Take the count from the callee's body, not from the caller's comment, and
  make fake answers and logs depend only on the call index, the target and those arguments,
  never on stale registers.
- **`gcall` returns 32 bits.** A callee that answers a 64-bit value in `v0` (a Luno value)
  needs `call_ptr` with full registers, and the value passed on in all 64 bits.
- **Boundary tests run at 60 Hz only.** Rate behaviour gets its own typed-only test.
- **Backward loops and waits must let time pass.** A loop that can wait on something else
  charges a fixed step per round and halts with a message after a bound, instead of spinning
  forever (`LunoVM_Execute`).
- **Recursive fixtures must be real trees**, and values the old body compares as 64-bit must be
  sign-extended in the fixture.
- **A stack buffer handed to a callee must be as large as the old frame gave it.** Fakes do not
  write through their pointer arguments, so a short buffer never overflows in a test; in the game
  the callee's last word lands on the caller's saved `ra` (`ScriptMovie_Open` gave
  `Player_InitOpenParams` 0x20 bytes, which writes `1.0f` at `+0x20`: the job returned to
  0x3f800000). Take the size from the old body's frame (`sp` up to its lowest register save).
- **Orchestrator audit for dropped arguments.** Run tests with `SSX3_DIFF_STRICT=args` and
  `SSX3_DIFF_ARGS_AUDIT="$audit"`. Use a fresh absolute path per binary. Writes append and
  now fail the test on error. The audit records nonzero trailing `a0`..`a3` and mismatches
  in `t0`..`t3` and `f14`..`f15`, including zero. Strict mode alone misses the six extra lanes.
  Pass `--show-output` to the test binary (after `--` with Cargo) to see trace warnings on success.
  Run `python3 tools/argreads.py orig/SLUS_207.72 "$audit" > argreads.tsv 2> sites.tsv`.
  Each selected site names its tests and its status in the [late argument ledger](late-args.tsv):
  look at the `NEW` ones. Review every `READ` regardless of origin. Check `SAVE` against the variadic consumer and
  `?` by hand. In the ledger, each listed lane applies to each listed call PC (old RA minus eight).
  Recheck a known site when its format or receiver changes.
- **A forwarding thunk is not always a pass-through.** `MenuSysGroupItem_PageForwardV03` loads
  its target object into `a3` before the call and `V04` into `a2`: the callee gets the object there,
  not the caller's register. Read the thunk's instructions, not only its name.
- **Functions that call nothing use `fakes::boundary_mapped(.., fakes::kernel_map, &[])`**:
  `fakes::boundary` demands at least `seeds / 4` fake calls and fails a leaf with "fake calls 0".
- **Give each new test module its own gate word, magic and fixture range.** Modules of one crate
  run in one test process and hook the same override slots.
- **The generated twin can be wrong too.** It is made from Ghidra's function ranges; an export that
  dropped part of a range (the plugin's 2000-instruction page) left two long functions without
  their tails until it was fixed. When the old body stops in the middle of straight-line code,
  check the real instructions after it.
- **Arguments five to eight and delay slots.** For late-lane saves and unknowns the tool
  selects fresh writes (`SET`, including null checks) and forwards (`INCOMING`) supported by
  a local read or direct parent setup. A local copy can hide a real argument as `LEFTOVER`.
  A caller `?` means the site could not be resolved. Pair `no` means no review was selected.
  A skipped site closes nothing and cannot replace a targeted fake. Check indirect receivers,
  tail calls and trace-limit warnings separately. The old register-level
  Rust sometimes dropped an argument the call's delay slot sets (`RiderMetrix` passes `a3 = 4`
  to `ShowHUDText` there): read the instruction after each `jal`, not only the ones before it.
- **The oracle compares `f12` and `f13` directly and audits `f14` and `f15`.** A callee that takes
  three or more floats (`cTransitionMan_Start(in, hold, out)`) needs `f14`.. set too.
  `ScriptList_Start` left `f14` stale and the event's fade from black ran for seconds.
- **The old hand-written Rust can be wrong where the generated twin is right.** It dropped
  delay-slot instructions (`RiderMetrix_UpdateTrickHUD` lost the `addiu a3, zero, 4` in the
  delay slot of a `jal`, so `ShowHUDText` got a stale `a3`) and early `move aN, aM`
  (`RiderBase_HandleSubStateInput` starts with `move a2, a0`). Take every argument register from
  the generated twin or the disassembly.
- **`f12` holds whatever the old body last put there**, not only explicit float arguments: a
  length moved from VU0 `Q` through `cfc2`/`mtc1` for a compare (`Rider_UpdateSkeleton`), the
  `f0` of a previous callee copied with `mov.s` (`Rider_AddBoost` takes its amount that way), or
  `-1.0` left from a `PlayAnim`. Set `c.f[12]` at the same points.
- **Read-only data is zero in the test machine.** Jump tables, `.lit4`/`.sdata` constants and
  `.bss` vectors the old body reads must come from `difftest::elf_image(c)` or be written by the
  fixture; otherwise the old side jumps to pc 0 or computes with 0.0 (`ComputerActorRider_ScorePathBranch`
  with pi = 0) and the typed side, which embeds the real constants, looks wrong.
- **A fake records only the registers its callee reads.** Recording a stale `a2`/`a3` makes the
  two sides differ in RAM although the calls are equivalent; so does a fake whose answer hashes a
  register the callee does not take (`AsyncFile_Load` in `Rider_LoadStep`'s test).
- **Store `v0`/`f0` for the oracle only when the function returns one**, and a tail call that
  passes the callee's answer through keeps all 64 bits of `v0` (do not `set_ret` a `u32`).
  Capture a whole-register pointer/handle result with `sd`, not `sw`, and seed its upper
  words: a low-word-only fixture hid `ClosestPointOnSegment` truncating `move v0,a0`.
- **Fake every callee that can run away on random data.** A real generated body looping on a
  fixture word exceeds the cycle budget ("runaway on test data").
- **Skip ranges in `boundary_mapped` are excluded before the RAM diff is counted**
  (`difftest::ram_diff_skipping`): register spills deep in the stack by real callees can be
  skipped with a range below the compared window.
- **Argument-audit output paths must be absolute.** Cargo runs each test binary from its crate
  directory; `SSX3_DIFF_ARGS_AUDIT=target/gate/...` can silently write nothing. Give the absolute
  path and confirm the audit file exists before running `tools/argreads.py`.
- **State-entry dispatchers forward the previous state.** `RiderBase_EnterMainState` passes
  `a1` through to the air and wipeout states. A fixture with `a1 = 0` hides its loss; exercise
  zero, 5 and other previous states, and have those states' fakes record the argument.
- **An animation getter's virtual query still takes the animation id.**
  `AnimController_GetCurrentAnimLength` forwards `a1` to the slot-4 query. Make a fake query
  record the id; a fixed answer alone hides its loss even when callers pass the id correctly.
- **Guest calls can change the state you just read.** Keep guest pointer, stance, position
  and axis reads at their original points across calls. `Rider_Place` has a boundary fixture
  whose callees repoint the animation controller and change that state.
- **Output stores can change the next input read without a call.** Newton refinement stores
  `*u`, then reads `*v`, and reloads the segment and patch each step. Preserve that order;
  test shared parameter words and parameters inside an input object before hoisting loads.
- **A vtable chain has read ordering too.** The visibility box builder caches the table and
  reads the test's `this` delta before the builder call, but reads its function pointer after
  it. A fake that changes the delta, function and table catches unsafe hoisting or rereading.
- **A scanner's unknown branch is not evidence of no argument.** `argreads.py` follows
  COP1/COP2 branches, handles likely delay-slot kills and R5900's three-operand multiply,
  and preserves an unknown taken path. Check the real virtual signature by hand.
- **Keep fixture-only imports inside test modules.** A normal-library unused-import fix can
  remove imports that shared legacy fixtures still need; repair test compilation before
  applying compiler-guided fixture cleanup.
- **Delete dead fixtures from a test-only build's diagnostics.** Use
  `cargo test --lib --no-run`, not `cargo check --lib --tests` or `cargo fix --tests`:
  the latter also check the normal library and can call test-needed constants dead.
  `target.test` in a compiler message describes the Cargo target, not that invocation's
  `cfg(test)`; confirm the main compiler artifact's `profile.test` is true.
- **Keep `#[cfg(test)]` separate from additional feature gates.** The production-code scanner
  recognizes that exact attribute; use a second `#[cfg(feature = "ee-reference")]` on
  boundary modules that need the generated oracle.
- **Preserve observable 64-bit ABI values.** `GetHumanRider` tests the whole returned index
  for its sign before using the low word as an offset; `AI_UpdateRivals` compares the whole
  level with 4. Exercise noncanonical high words and record wide forwarded arguments in RAM.
  A depth/level comparison can be signed 64-bit even when its next `addiu` or shift uses
  only the low word; ordinary 32-bit callers do not justify narrowing the comparison.
- **A full buffer can pass its end pointer to the next callee.** Pose evaluation's 64-track
  buffer is `0x1400` bytes inside a `0x1470`-byte ABI frame; keep that layout in the adapter
  so the full-buffer end pointer remains inside its scratch lifetime.
- **Do not silently clamp a broken callee contract.** `ThinkPrewind` asks for 12 events:
  negative or zero counts scan none, 1..12 scan exactly that many, and a larger count halts
  with a message instead of reading beyond the buffer or dropping events.
- **Inventory installed tables, not old overrides.** Native tables can use named `u32`
  address constants. The old lib area listed 67 entries, but 63 were already installed
  by `ssx3-game-sys`; do not launch duplicate rewrites from that stale inventory.
  A legacy `OVERRIDES` entry is not itself proof of a native body: scalar math can
  already use typed locals but still charge cycles. Check the installed implementation.
- **Shared VU state needs a consumer proof.** Matching produced RAM does not prove that
  VF/ACC/VI leftovers are dead. Check the installed consumers, trace live lanes in
  remaining macro code, and compare old/native builds followed by real consumers from
  the same randomized state. Preserve lanes the actual caller does not reload.
- **Virtual fakes need the real interface.** Use gated override-slot fakes at actual
  implementations of the same vtable slot. An arbitrary real address can have another
  ABI; a synthetic address has no body for the argument audit. Keep the existing
  supplied-argument journals when correcting targets, and prove ignored arguments
  against the old callee and Ghidra rather than shrinking the journal.
  The same vtable family is not enough: `Read` is not an implementation of the
  `Write` slot, even when their argument layouts match.
- **Fallback calls do not inherit a made-up register contract.** A preceding callee can
  clobber caller-saved arguments. Prove what the actual fallback implementations read
  and exercise those clobbers in the fixture; do not carry stale registers as native
  state just to satisfy an over-specified fake.
- **A no-read callee need not overwrite an argument.** A manual argument proof must
  also check the caller's continuation when the incoming value can survive the call.
  Resolve indirect sites to concrete class families, not just inferred prototype arity;
  include continuation-only destructor sites and only valid tables for that method.
  `argreads.py` follows those continuations using actual callee kill summaries;
  the caller-saved convention alone never closes a dropped-input pair.
- **Check the actual vtable base.** `WorldStateStream` is `0x481850`, not its first
  method at `0x481858`; both it and `ReplayStream` (`0x481898`) use slot 2 for `Read`
  and slot 3 for `ReadObjectRef`. Assert actual table words in interface fixtures.
- **Delete an obsolete ABI buffer with its last legacy consumer.** After moving
  `Math_SinCos` to a tested pure core and deleting its old body, `EvaluateMatrix`
  keeps the sine/cosine pairs in Rust. Its boundary composes the real old leaf and
  maps only that internal call out of the log; external-call journals stay intact.
- **Prune the actual legacy caller closure.** Inspected callees can live in top-level
  modules or other areas. Plan their deletions together: an old caller scheduled for
  deletion must not falsely root another replaced body. Keep genuine external callers.
  An empty override table does not make its module dead: other areas can still use
  its shared register helpers, constants and fixtures.
- **Keep test-only names in test scope.** After old-body deletion, qualify names in
  test helpers/macros or import them inside the test module; a production import fix
  can otherwise remove a name that only the test build uses.
- **Finish a shared math helper's legacy users.** Removing its cycle charges can
  break register-level users' differential tests. Type those scalar users too rather
  than restoring cycle accounting; preserve their volatile outputs in the adapters
  and compare the whole register file from randomized state.
- **Registered callbacks own their legacy global base.** Jobs swap their GPRs out
  between polls, so the idle host's `gp` is not the registering job's. Capture the
  registration context and restore the interrupted host after an IRQ; do not read
  a singleton through idle `gp=0` or hardcode one module's global base.
- **A no-halt run can still be frozen.** Require advancing application updates,
  then verify gameplay actually passes GO with a moving clock/course. The native
  run gate rejects 300 VSyncs without an update and uses copied memory cards.
- **Native tree walks must not grow the host stack.** Use typed iterative cursors
  for recursive traversals. Preserve preorder and re-read each sibling after the
  preceding subtree returns; callbacks can change child links and object chains.
  Keep child keys in Rust, and compose the real old traversal in the boundary.
- **Test the actual ABI helper, not just its callers' first four arguments.**
  `gcall` used to accept longer slices but forward only four words. A lost fifth
  collision-hint argument retained an octree pointer; remembering a hit corrupted
  the tree and made focus traversal recurse forever. The helper now forwards eight,
  and the ground-probe fake records its consumed `t0` into RAM.
- **Scratch collections are Rust values, live fields are still live.** Compose the
  real old collectors, sort and copy in the boundary rather than manufacturing a
  native guest frame. Keep the manager's layout for remaining readers and re-read
  its fields after callbacks or aliasing writes. An unsigned-key sort with reversed
  input-index ties matches the old merge sort without recursively allocating lists.
- **`overrides.txt` is still the complete port inventory.** Keep its entries after
  deleting old bodies; remove only the old unit's `OVERRIDES` entry. The native
  table still needs the address listed, as `overrides_txt_matches_table` checks.
- **A thin adapter cannot legitimize private guest-stack locals.** Do not seed a
  Rust value from the old callee's historical frame or publish it back there.
  If a getter can leave output untouched, carry its legitimate initial Rust value
  explicitly; otherwise leave the caller open until initialization provenance or
  the no-write path's unreachability is proved. Test partial writes as well.
- **Packed vectors need wordwise accesses.** `Bus::read64` and `write64` align
  down to eight bytes; a twelve-byte vector can start four bytes past that
  alignment. Preserve the old load/store grouping and input rereads for aliases.
- **Compose an owned text producer's whole internal chain.** ASCII conversion,
  wide-string length and copying can all become internal together. Execute the
  real old producers and remove only their identified call records, retaining
  dirty/style callbacks, allocation/free/count calls and persistent text journals.
  A profiler's entry cap can truncate long formatter traces; bound or locally
  compose those internal traces rather than suppressing external calls.
- **Check test discovery, not just the exit code.** A nested `#[test]` only warns
  and is not registered. Keep boundaries at test-module scope and verify every
  expected test name/count, with no warnings, before installing its override.
- **Do not invent volatile return outputs.** A speculative post-return GPR journal
  can force dead argument preparations back into a native core. Follow the actual
  consumer; keep proved compatibility outputs in the adapter, and pass Rust values
  explicitly at genuine calls rather than using argument registers as locals.
- **Prune unused re-exports with their declarations.** Dead constants/helpers can
  still have unused `pub(crate) use` chains; deleting only the declarations breaks
  those imports. Imports in a fully converted unit may now serve only its remaining
  shared test fixtures. Production-mode `cargo fix` can remove them incorrectly:
  preserve their test scope and check both reference-test and default configurations.
  Dead fake diagnostics can point into macro arguments; remove a whole invocation
  only when every generated fake, saved slot and installer in that group is unused.
- **Look up an output's installed native owner before leaving its caller open.**
  A pointer-only interface can hide an already-proved complete result. Share an
  owned options/result API with that implementation, keeping legacy close/read/
  copy/store ordering for aliases, instead of duplicating it or manufacturing a
  guest frame. Share existing native math types rather than copying their formulas.
- **Fixture ranges restrict private test data, not real live state.** Seed the
  actual globals and tables an assigned function reads, including online/bypass
  branches; keep fake-owned controls, objects and journals in the assigned range.
- **An old stack buffer is not an input-length contract.** An unbounded copy into
  a fixed frame does not justify a new native length limit. Use a growing owned
  value; halt on an oversized result only when the real callee contract proves
  that bound, not because a chosen compatibility buffer is too small.
- **Pin artifact runners to their owning worktree.** `target/` can be a shared
  symlink. Resolving a script beneath it can select another checkout's tools;
  obtain and validate the Git root from the intended working directory before
  importing tools or running commands.
- **Prove the object's class, not just a plausible slot offset.** A slot beyond
  UIObject's actual table reached UIList's destructor, inventing an a3 contract.
  Use the production resource's class and its exact table, and assert the slot:
  the main menu's UIText method takes `(self, enable)`, not destructor context.
- **Caller-saved does not mean overwritten.** Follow a no-read callee's return
  into the caller's continuation until an actual register write. A kill must hold
  on every returning path; an unknown indirect edge stays unknown even if the
  caller overwrites the lane afterward.
- **Argument proofs belong to the installed owner and their stated context.**
  Holding a native entry invalidates proofs that relied on its first overwrite;
  its old fallback needs separate evidence. Propagate holds through both direct
  Rust calls and argument-proof dependencies. No-input is not an all-return kill,
  and a callsite-specific proof is not a global callee certificate.
- **Bound an unresolved caller chain rather than guessing.** Attribute audit pairs
  to individual boundary tests, keep unsupported entries uninstalled, and record
  their exact frontier. Passing faked boundaries or preserving a prefix does not
  prove that an upstream omitted lane is unused.
- **Seed GP before populating GP-relative fixture caches.** A cache written with
  `gp=0` can miss the real singleton slot and unexpectedly enter allocation/file
  loading until a request pool is exhausted. Assert the intended cache address;
  fix the fixture rather than weakening its execution budget or fake contracts.
- **Project proved-ignored log fields, never repair the execution.** Keep each
  side's own live returning registers, and journal genuine downstream consumers.
  A scoped comparison projection cannot justify copying the oracle's registers,
  restoring an incoming snapshot or normalizing an unknown virtual argument.
- **Withdraw unbounded prototypes after the repair round.** Remove their exclusive
  cores, adapters and failing tests, retain the installed old body and record the
  exact mismatch/frontier. Preserve passing unrelated candidates. For a larger
  batch, retain per-case logs and source/artifact provenance so corrections rerun
  the affected units and dependents, not the entire already-passing suite.
- **Qualify actual ABI changes, not merely unknown callees.** An unchanged legacy
  address call that retains every original argument preparation and live return
  value does not require the callee's separate owned-output replacement to be
  installed. Conversely, removing an old argument-register temporary introduces
  a real obligation even if the new bridge preserves a prefix; follow that
  difference through the consumer and return continuation, without GPR mementos
  or invented opaque inputs.

- **The fixture's miss hook is not a callee.** A boundary fixture that answers virtual slots with one
  stand-in target sits on the address of a real function (`0x200ac0`, `EventSelect_OnActivate`); the audit
  records pairs against that address, and `argreads.py` scans the wrong code (`no` for a1/a2). Decide such
  pairs at the typed body's real virtual call sites (receiver class family, real slot targets), whatever the
  scanner says; a dtor-style slot reads its delete flag in a1.
- **Installed adapters are production code.** `CANDIDATES` may be test-only, but an entry's adapter must exist
  in production once it is in `TYPED` (macros, helpers and all). Adapters of held entries are `#[cfg(test)]`
  (the production build is dead-code clean); an item the remaining test fixtures use is `#[cfg(test)]` too,
  not deleted (cleanup tools read the lib-only warnings separately from the lib-test ones).
- **Return values and widths.** A void-looking function leaves a loaded word, the constant of a `li v0, N` or a
  compare result in `v0`; `(0u64 < reg)` is `sltu zero, reg` (unsigned, "not zero"). An argument that the old
  body spilled with `sw` and reloaded with `lw` is the sign-extended low word, not the whole register.
- **Read the complete twin.** A truncated dump of the generated twin produced a function that did only its
  first block; check every early exit (a conditional next to a `c.lq`) and recompute every `base +/- offset`
  constant against the twin.
- **Fixture hygiene.** The fake must not count, journal or unwind on calls the typed side folds away (private
  `sprintf`/`StrHash` on a stack buffer); journal stack-window pointers as a marker, not the raw address; zero
  stack words the old body never writes; NUL-terminate strings the real libc callees walk and never hand
  `strncpy` a negative count; keep every loop bounded; a fake's keyed answers hash only the registers the
  callee takes.
- **`argreads.py` false positives** (path-complete scanners were written for n15): `beq zero,zero` is an
  unconditional branch; a branch-likely delay slot executes only when taken; `ldl`/`ldr` and `lwl`/`lwr` pairs
  kill their register together; a sprintf-family a3/t-lane "read" is the va-save-area spill, consumed only by
  a further conversion (read the key's English text from the AMER `.LOC` files on the ISO).
- **Accepted assumptions are recorded.** A pair that no scan can close but every enumerated receiver family
  (and the ABI: a `(this, flags)` destructor reads no a3) agrees on is accepted once, with its proof and
  assumption, in `docs/porting/native-accepted-decisions.tsv`; it is not re-decided per unit.
- **`same_call` compares through the last nonzero typed `a` lane.** Passing a3 includes a1 and a2.
  Extra-lane rows contain `target lane old typed old-ra seed call-index test` (addresses and values in hex).
- **A stacked series refreshes its baseline.** The installed set a batch compares against is the live `TYPED`
  tables at that moment (`register_qualified.py` reads them), not the file written when the batch was prepared.
- **Dead-code cleanup is per build target.** After a prune: `cargo check --tests` and delete what it flags (repeat),
  then `cargo check --lib` and give what it still flags `#[cfg(test)]`. A single combined log cannot tell the two
  apart (cargo prints a warning shared by both targets once).
- **A `macro_rules!` over tuples must accept rustfmt's trailing comma** inside each multi-line tuple: end the tuple
  pattern with `$address:expr $(,)?`.
- **Find a generated twin's module with grep, never from a neighbour's address**
  (`grep -l "pub fn f_<addr>__generated" generated/ee/*/src/lib.rs`): twins and their `OVERRIDE_<ADDR>` statics are
  spread over `ee::s01` ... `ee::s10`. Define every address constant once and check each `call(c, NAME, ...)` site.
- **The fixture's `RESULT` word is the `v0` of old vs typed.** A function that leaves a stack pointer in `v0` compares
  a marker (frame depth differs); fakes that answer a lent scratch pointer answer a marked value, never the raw
  address. The first instructions of the old twin decide `v0` on early exits (`lw v0, N(s0)` before a null check).
- **Folding StrHash natively means dropping both records**: `StrHash` 0x317670 and its inner `StrHashElf` 0x317618.
  A callee the typed side folds into a shared core is dropped from the old call list with `boundary_mapped`, while its
  RAM effect stays in the whole-RAM diff.
- **Bound the loop counts a fixture feeds** (a generic fake answer can be huge; old loops compare signed 64-bit
  counts and run past the 50,000,000-cycle budget).
- **The `0x200ac0` stand-in is not the only one**: a fixture's virtual target can be any real function (`0x20a4e0`
  in `festates_3`); `FIXTURE_TARGETS` in the batch tools lists them, and every pair on one needs a decision at the real
  call site. The scanner verdict `no` on a stand-in says nothing.
- **The cleanup tool asserts on warning kinds it cannot parse** (unused macro definition, unused type alias): delete
  those by hand and rerun the `cargo check`. `cleanup_warnings.py --write` needs its own dry run first, and a deleted
  constant can leave a dead `pub(crate) use` re-export or an emptied test macro behind: remove the macro and its call.
- **Never run `cargo fmt --all` across an old stacked series**: it reformats dozens of files from earlier commits.
  Format only the files of the current batch (or `git restore` the rest).
- **Watch the disk**: the `ssx3-game` test build needs about 6 GB of codegen temporaries at its peak; at under 10 GB
  free it fails with "No space left on device" (not a code error). Reclaim regenerable build outputs (stale test
  executables, old hash directories), never gate data.
- **Dead-code cleanup has second-order casualties.** Removing a dead function can leave the top-level `use` that only
  it used, or a `pub(crate) use` re-export in another test module; after the first `cleanup_warnings.py --write` the
  `cargo check --tests` may fail with unresolved imports — delete those stale imports and rerun. When consecutive
  imports sit under one `#[cfg(test)]`, removing the first can leave the attribute over the next live import; delete
  the stray attribute before the `--lib` check.
- **An installed typed owner is a named assumption.** A stale-lane proof that depends on a callee being the installed
  native owner (instead of its old body) is valid only while that owner stays installed; record it with that condition
  in `docs/porting/native-accepted-decisions.tsv`, as with the SND callback registry and WScriptMan owners in n18.
- **Check `provenance-before.json` against the live baseline.** A cluster's provenance file can carry the baseline hash
  from when it was prepared, before the previous stacked step re-baselined; compare it with `target/gate/base/ds1.bin`
  and the previous `baseline-installed.json` before running `install_baseline.py`.
- **Rule 4 is about who owns the scratch, not who reads it.** A `with_stack` buffer the typed code fills and lends to
  one call (vertices, a colour vec, a one-character string) is an accepted bridge. Scratch that a legacy callee writes
  and that is later read back by typed code or passed on to another callee across calls (HUD getter out-vectors,
  sprintf/StrFromAscii wide buffers consumed by setters) is held legacy with the exact frontier, even if the typed body
  only passes the pointer on. `close_clean.py` now flags any `scratch`/`out.vector` frontier; never let a generic close
  pass silently close such an OPEN prototype.
- **Rerunning test phases needs clean artifact folders.** `fe-repair-tests` numbers its per-case audit files from
  `0000` in its own folder, and keeps previous rows for unaffected tests by path; if you move or reuse that folder, an
  old row can point at another test's audit and invent audit pairs. Move `effective-results.json`,
  `effective-pair-cases.json`, `effective-args.tsv`, `tested-source-hashes.json` and the phase `*-cases` folder aside
  together, then run a fresh `fe-tests` on the final installed/pruned state before the fresh repair round.
- **Grouped imports are a manual cleanup case.** `cleanup_warnings.py` handles singular `unused import:` lines; a
  grouped `unused imports: \`A\`, \`B\`, and \`C\`` warning needs the line deleted by hand before a dry run can plan.

- **Held entries in a new area crate keep their tests and adapters.** Remove only their `TYPED` rows before `prune_native.py`; the old bodies stay and the typed boundary tests still run. The lib build then warns that their private adapters/helpers are dead (`allow(dead_code)`/`#[cfg(test)]` them), while the lib-test build still needs them. `cleanup_warnings.py` must not be run on a lib-only log for a new area crate: it deletes those test-used adapters and the next test build fails.
- **An outer attribute on a `macro_rules!` adapter invocation becomes macro input.** List `#[allow(dead_code)]` inside the macro's expansion (or rename the adapter) instead of placing it before `foo_adapter!(...)`; otherwise rustc reports `no rules expected '#'`.

- **Void old bodies can still leave a live `v0`.** An adapter using `done_void` preserves only the
  last guest call's `v0`; check the generated twin's epilogue. `IniParser_ReadQuotedString`
  leaves `this + 0xc` in `v0`, and callers such as `IniParser_GetString` branch on it; leaving the
  last `Expect` result as zero broke sound parsing and hung bank loading in-game.
- **Pruning a giant old unit leaves dead macro-generated test fakes.** `prune_native.py` removes
  the old bodies/tests, but `oc396_fake!`/`oc338_fake!`/`oc772_fakes!` invocations and their
  `pub(crate) use` imports can remain and reference helpers in other units that cleanup then
  deletes. Remove whole one-shot macro invocations or dead entries, delete the resulting stale
  imports, and run cleanup on the lib and lib-test logs until both are silent.
- **Seed manager pointers in fixtures.** A boundary fixture that fills an array must also store the
  array pointer into its owning manager/global; otherwise both sides read a null manager, make no
  calls, and the boundary coverage floor fails (`WorldTriggerManager_StopAllWithOwner`).

- **Dead-branch reads in generated twins are audit false positives.** The translator turns an
  unconditional branch into `let t = true; if t { target } else { dead }`; the dead arm can read an
  uninitialised local (`TagFieldFind` `0x3eb758`, `cSetupMan_dtor` `0x26420c`, `Lobby_ListGrow`
  `0x3ee064`, `strncmp` `0x416cb0`, `LobbyApi_Update` via `LobbyApi_ProcessPings` `0x3e7c8c`). Verify
  the read address against the twin and the old body's local initialisation before treating a
  `READ` as a dropped argument.
- **Variadic save-area spills are not argument reads.** `sprintf`/`scePrintf`/`EA_DebugMessage`/
  `LobbyApi_DebugPrintf`/`BuddyApi_DebugPrintf` spill `a2`/`a3`/`t0`..`t3` regardless of the format,
  and `sceOpen` saves its variadic mode; check the format string from the ELF and whether more than
  one conversion consumes the lane before closing a `READ` pair. In n21 the only real READs were
  `cCommSystem_Connect` (`a1` stored) and `LobbyApi_DestroyList` (`a2` list handle).
- **Pruning leaves old tests for held functions.** They still use constants and helpers, so the
  lib-only build flags those as dead while the lib-test build needs them; attach `#[cfg(test)]` to
  the flagged items (and imports) instead of deleting them, after the lib-test log is clean.
- **Offline-unreached areas can leave the gate unchanged.** After pruning the dirtysock network
  stack, the 6000-frame replay RAM was byte-identical to the baseline (0 bytes differ). Still save
  the pre-step baseline (`ds1-n21-before.bin`) and record the zero-byte result; the 697 boundary
  tests are the validation.

- **`lq rt`/`sq rt` touch two 64-bit GPRs, not VU registers.** In the generated twins `Cpu::lq(rt, addr)` loads
  the 128-bit quad into `g[rt]` and `g[rt+1]`, and `sq(rt, addr)` stores that pair; `lq(4, ...)` clobbers
  `a0`/`a1`. `Floating_v49` leaves whatever `lq(4, sp+0x40)` loaded in `a0` when it calls `World_GetNash` (a
  no-argument singleton getter that reads only `gp`); the typed body must call it with zero lanes, not forward
  `self`/`info`. Check `lq`/`sq` register numbers before assuming `a0` survives a scratch-quad copy.
- **Synthetic fixture targets produce non-`no` audit pairs.** `fakes::FAKE` and its `+0x10`/`+0x20` slots, and
  data-region stand-ins such as `DATA+0x35000`, are not game functions; record their `?` pairs as
  `CLOSED-N22-FIXTURE-TARGET` (or the cluster equivalent) in the ledger, separate from the real-callee
  NO-READ proofs.

- **An owner object's v-table is at `+0xc`, not the modifier's `+0x8`.** `Modifier` instances keep their own
  v-table at `+0x8`, but the owner object (`WorldObj`/`ModObj`) keeps its v-table at `+0xc`; using the
  modifier's constant when reading `obj->vt` makes the generated twin load a different word (`+0xc`) and
  diverges (`ParticleModifier_ctor`). Keep separate named offsets for the two layouts.
- **`cleanup_warnings.py` can remove a `Callee`/`ee` import needed only inside a macro expansion.** When
  the remaining use of `use crate::call::Callee;` is a macro invocation such as `oc435_callee!` whose
  definition expands `Callee { .. }`, the tool's trailing-import pass may delete the import even though the
  test build needs it; restore the import and recompile after cleanup.

- **A forwarding thunk can hide a real dropped lane behind a callee chain.** `Debounce_v36` only forwards
  its incoming lanes to `ModObj_v36`, whose body overwrites `a0` and leaves `a1` intact to pass to
  `ModifierBlock_HandleEvent`. The typed wrapper took only `this` and zeroed `a1`, and the boundary
  oracle did not catch it because the typed side stopped at `a0`; the argument audit flagged
  `00356b08 a1 READ`. Forward every incoming lane the old body leaves live through such thunks.
- **Cleanup removal can delete a shared table constant that another module re-exports.** After pruning,
  `EA_MEM_ALLOC_NAMED` in `ai/computer::table` was flagged dead while `feasyncfile::table` re-exported it;
  deleting the definition broke the re-export. Remove the dead re-export and definition together, or
  keep the definition and re-export warning-free as a pair.

- **Generated copy loops can fall through to a fixed unaligned tail.** `cFlagManager_GroupAddFlag` copies two
  0x20-byte chunks (aligned or unaligned) and then always runs one extra 24-byte `ldl/ldr` tail copy at
  `+0x40..+0x57`, overwriting those bytes before the count/key stores. Mirror the tail, not just the loop
  bound, when reproducing generated copy sequences; the oracle compares RAM past the nominal copy size.
- **`ldl`/`ldr` scratch copies clobber argument GPRs.** The generated twin of `FlexRail_FindClosestPoint`
  loads a 16-byte stack copy through `ldl/ldr` into `a3` (register 7), so `a3` at the slot-49 call is
  scratch data, not the incoming `pos` pointer. The typed call must pass only the real `(this, index,
  vtable)` arguments and zero the dead lane; otherwise the boundary oracle compares an unreproducible stale
  value.

- **Base-relative matrix offsets and golden-section bracket updates.** `SplineModifier_UpdateTransform` addresses
  its 4x4 matrix relative to `self + 0x60` (offsets 0..0x3c), not from `self` (writing at `self + 0xc0` leaves the
  generated twin's target untouched); double-check the base before translating a block of stores. In the
  golden-section search, the `fd >= fc` arm must also assign `b = td` (`mov_s` before the branch); omitting it
  changes the converged tangent/hit record and `*bestDist`.
- **Compare gate changes against the same saves.** The validation saves under `saves/` can be replaced between batches; rebuild the previous commit with the new saves before attributing a large RAM diff to the batch (the save change moved 16,153,284 bytes here while game-update counts stayed equal, and the batch itself moved only 126 bytes in 51 residue ranges).
- **`cleanup_warnings.py` leaves unused macros and their test helpers.** After pruning object units, stale `macro_rules!` invocations and `asl_gated!`/`oc318_gated` fakes in other modules were reported as unused macros/functions; remove the whole stale macro block and its shared gate constants, then re-run the lib and lib-test warning passes.
- **Grouped unused imports and macro-site `Callee` imports need manual cleanup.** `cleanup_warnings.py` aborts on `warning: unused imports: `a` and `b`` from grouped lines such as `use crate::difftest::fakes::{covered, FAKE};`; remove those lines first. It also deletes `use crate::call::Callee;` at a module that invokes `oc435_callee!` because the macro body hides the use; restore the import at the call site after the final cleanup pass.
- **Pruning one area can delete shared test helpers used by other units.** After the main prune, `cleanup_warnings.py` removed old cross-module test fakes/constants (e.g. the `oc432_fake!` macro, `oc427`/`oc1543` gate constants) because their remaining users were unused re-export imports or stale tests; the next lib-test compile failed on missing imports/macro-generated names. Restore the shared macro/constant definitions (or delete genuinely dead re-export imports) and rerun cleanup until the lib-test log is silent.
- **Test-only constants shared with `ee-reference` boundary modules need the same gate.** A constant kept
  only for boundary tests must be `#[cfg(all(test, feature = "ee-reference"))]`, not `#[cfg(test)]`; otherwise
  the default test build (without `ee-reference`) reports it dead. Likewise, lib-only cleanup must not delete a
  library import whose only users are `#[cfg(all(test, feature = "ee-reference"))]` tests; restore it (with the
  matching gate) and recheck both default and `ee-reference` test builds.
- **Fixture machines need the VU0 fallback for microprogram calls.** A boundary fixture whose old twin calls
  `vcallmsr` (e.g. `PS2GraphicsMan_ClipTestBox`'s `box_clip` at `0x570`) must install
  `vu0.fallback = Some(ssx3_ps2::vu::vu0lib::run)`; without it the old machine halts with "no translated
  microcode". Also keep fixture loop counts bounded: large per-seed counts can exceed the 50M-cycle budget.
- **Fixture offsets near the top of RAM can overflow 32 MiB.** `DATA` is `0x80_0000`, so
  `DATA + offset` must stay below `0x200_0000` (`offset < 0x180_0000`). When a cluster runs past that
  boundary, use valid absolute RAM addresses (or the shared safe slot below `SP = 0x1f0_0000`); each
  boundary test runs on its own fresh machine, so reusing a safe range across modules is harmless.
- **Cross-module test macros and constants can disappear with an area prune.** `cleanup_warnings.py`
  removes file-local `macro_rules!` definitions and macro-generated constants whose remaining users are
  `pub(crate) use` re-exports in other modules; after the test compile, restore the macro definition or
  delete the now-dangling re-export imports (and any orphaned `#[cfg(test)]` attribute above them). The
  same applies to `#[cfg(test)]` on a production `Callee` import used by `oc435_callee!`.
- **Jump-table continuation fragments are holds too.** Multi-entry dispatchers split across jump
  tables leave partial "functions" (e.g. `UIObject_AnimLoopTail` 0x003a0274 and
  `UIVector_SetAnimParams` 0x003a3808); record the continuation address and jump-table handlers
  as the exact frontier rather than installing a partial body.
- **Held old-body path tests shift when sibling callees become native.** A held legacy function's
  `check_paths` totals count the cycle charges of its callees; once those callees are installed typed
  (zero cycle charges), update the old test's expected totals (e.g. `AV_Player_Start`'s 760/762 become
  772) while the held body itself stays.
- **Host hooks keep root integration code alive.** When a typed area replaces an old body that
  called crate-private host hooks (e.g. `cUIGroup_Render` calling `menu_layout::part` and
  `menu_flakes::icon` in `ssx3-game`), expose a hook from the area crate (`OnceLock` setter) and
  install it from `ssx3_game::install()`. Otherwise dead-code cleanup sees the root helpers as
  unused and deletes them, silently regressing dynamic-mode menus.
- **A real producer records its whole subtree.** When the typed side folds a producer into Rust (`sprintf`, `StrHash`
  of private text, `strcat`, a text setter's internals) and the old side's fake runs the real producer, every call the
  producer makes is recorded and the boundary comparison fails on calls the typed side never makes. Run the producer
  with `fakes::fold(c, f_xxx)` from the fake: its entry record is popped and nothing inside it is recorded; its RAM
  effects stay in the diff. A fake reached inside a fold panics, so everything the producer calls must run real code.
- **A test fake zeroes the lanes its callee does not take.** A fake that answers from argument registers it does not
  own (a stale `a1` left by an earlier call) makes the old side depend on residue the typed side never reproduces.
  Read only the callee's real arguments; when the fake writes results through registers, write exactly the ones the
  callee writes.
- **printf facts.** `vfprintf_FloatToStr` (0x41af88) does not use `_dtoa_r`: it takes digits with soft-float floor,
  `__ieee754_fmod` and `x10`, then `RoundDigits`, into the 168-byte static at 0x52adf0. In `vsnprintf` a literal run
  adds its full length to the count; a conversion that starts with no room left ends the format (no `%n` store); after
  a conversion with room left the count grows by `max(field, width)`, otherwise it becomes the room. Use
  `ssx3_printf::format_bounded` instead of modelling this by hand.
- **The UTF-16 formatter is owned.** Typed callers of `UStr_Sprintf`, `UStr_sprintf` or `UStr_SprintfAsciiFmt(_2)` use
  `ssx3_game_sys::wprintf` (`ustr_sprintf_units`, `ustr_sprintf_guest_format`, `ustr_sprintf_ascii_units`, or the
  `_checked` variants) and get a `Vec<u16>`; nothing is formatted into a guest buffer. Remember its quirks when reading
  old callers: `.0` is not a precision (the `0` is the conversion), `%u`/`%x` of a negative int print `0`, `%e`/`%g`
  print the truncated integer, and `%c` of 0 writes a NUL inside the text.
- **Read an entry's output by its returned end, not up to the first NUL.** A formatter can write NUL units inside its
  text; comparing `until_nul` on both sides hides or invents differences. Use the end address (`v0`) the old body
  returns.
- **A typed body zeroes the argument lanes it does not pass.** The oracle accepts a typed lane that is zero past the
  last real argument (the old value goes to the audit), but a stale typed lane must equal the old one, and in a typed
  body it never will: the old residue came from register-level code the typed side no longer runs. A file-local `call`
  that forwards lanes on purpose (for callees that read a forwarded `a3`) is no reason to leave a new body's lanes
  stale; give the new body a zeroing call and keep forwarding only where the callee's body reads the lane.
- **Owned text setters on the old side.** When the typed side uses `ui_text_set_wide_string` or `text_support`'s
  setters, run the old setter chain real and drop its records: `UIText_SetWideString` 0x3a0e90, its internal 0x3a0eb0,
  the UTF-16 length/copy/compare helpers 0x3dbca0/0x3dbe20/0x3dbe40, and for `UIText_SetString` 0x3a0c50 with
  0x3a0c70/0x397ad8. Their outer virtual calls (dirty/style slots, `FreeText`, allocate, `CountLines`) stay compared.
- **The owned UTF-16 formatter halts where the old one read garbage.** An int passed where the format has `%s` (or a
  missing argument) halts with a message. Before installing a caller that formats a localised line, read the key's
  English text in the AMER `.LOC` files on the ISO (`DATA/LOCALE/`) and check the conversions against the arguments.
- **Orchestrator: diff the audit against the base.** A whole-unit audit also lists pairs older clusters closed. Stash
  the cluster's crate changes, run the same units' strict tests with a second audit file, restore, and review only the
  pairs the cluster added.

- **Typed guest objects (`docs/plans/typed-state.md`).** A struct that moved into Rust is reached
  with `c.object::<T>(addr)` (writers: loads it from the block the first time) or
  `c.read_object::<T, _>(addr, |t| ...)` (readers: never adopts a block). Never read or write its
  guest offsets: the block is stale until a flush. The harnesses flush both machines after each
  run, so the boundary test stays as it was; a fixture fake the old body needed and the typed side
  no longer calls (`EA_MemSet` clearing new entries) is dropped with a map, and its fake must do
  the real work so the old side's RAM matches. Give a fixture's creators distinct blocks: a flush
  writes the whole object back over anything placed inside it.
- **Typed guest arrays (n44).** A per-bone array that moved into Rust (`SkelPoses`, `SkelMatrices`,
  the local pose) is reached with `c.array::<T>(ptr)` / `c.read_array::<T, _>(ptr, f)` or the
  per-record helpers (`skel_bone`, `skel_matrix`); a missing block or an index past it halts. A
  guest callee that gets a pointer into the array needs `c.release_object(ptr)` right before the
  call (the view goes back and the next typed access reloads). Fixtures register each array with
  `c.note_block(start, len)`, give it its own quad-aligned block (the old body's quad loads and
  stores round down, the typed array starts at the pointer) and never alias it with another array;
  shapes that only existed to exercise such aliasing or index wrap-around are dropped.

- **Owned-result cores (n43).** When a held caller is blocked by a callee that fills a stack
  out-value, give the callee a `*_value` core returning the value and make its adapter call the
  core and store the same bytes; the typed caller calls the core. Do not reproduce register residue
  (stale f12/f13, a2/a3) in a core or typed caller: if the old body left it and a test compares it,
  normalise it in that test's map (`Map::As`) for callees that take no such argument. Maps apply to
  journalling fakes too, but only in the test module whose `keep`/map you edited: with several
  boundary modules in one file, edit the right one.
- **Fixture traps (n43).** Read-only data (jump tables in `.rodata`, gp literals) is zero in the
  test machine: write the table the old body indexes into the fixture. A fake answer must hash
  only real arguments (the vertical HUD alignment helper takes `(screen, vertical)`; hashing its
  stale a2 made identical inputs answer differently). `fakes::fold` does not nest: fold the
  outermost real producer (the `sprintf` that calls `strlen`), not each level.
- **Orchestrator: the replay base.** Compare a cluster's replay with the replay of its own parent
  (the branch it sits on), not with an older gate file; bisect with `SSX3_SKIP_TYPED` on the exact
  addresses (`a-a+4`), since a wide range also drops functions whose old bodies are pruned (the
  run panics in the skeleton build). Padding bytes of records built from stack temporaries,
  job-stack residue and the cycle-dependent word at 0xe7cb84 change with typed code by design.
- **Orchestrator: after a prune.** Use `native_batch/cleanup_warnings.py` (dry run, then `--write`)
  on `cargo check --tests` logs until clean, then `gate_lib_only.py` on a `--lib` log. Never strip
  attributes by pattern: an attribute separated from its item by a blank line still applies to it.
- **A typed object is a whole class, not every object that starts with its fields.** The front
  end embeds plain `CameraBase`s in its modules, with module fields right after the base: a typed
  base method that adopted them as a 0x4b0-byte `GameCamera` wrote stale module words back at
  every release and broke the heap. Methods of a base class work on a base-sized view
  (`camera_base`, `Cpu::with_view`), changing the derived object only when one is typed there.
- **Typed parts sit at their real alignment (#305).** A fixture that puts a typed part (the
  rider handler's `HandplantMotion` at `handler + 0x110`) at an unaligned address to reach an
  `lq` rounding branch cannot be reproduced: a typed field has no rounding. Place the part where
  the game does (a 16-byte aligned block plus its offset) and drop the shape.
- **Typed fields keep their type in every setter.** A selector that once wrote `0` with an
  integer store into an `f32` field writes `0.0` now (`setf(.., ZERO)`, not `seti(.., 0)`): same
  bits, and the field stays the type the struct declares.
- **The census sees only the paths its runs take.** Sweep the struct's named offsets statically
  too (every `rd32(x + OFF)` whose base is the struct), and rerun the census after each wave: a
  directly called Rust callee's raw reads count as its caller's.
- **A fixture's `v0` must be a value the callee can return** (a sign-extended `int`, not any
  64-bit pattern), and a custom RAM comparison must flush the typed objects first, as the
  harnesses do.
- **Replay records carry dead stack bytes.** The recorder copies records with uninitialised pad
  halfwords from its stack, so a change in stack use changes those bytes in the replay buffers
  (`Frame Block`): compare two runs of one build before calling such a difference a bug.
- **The old real formatter's float path needs newlib's heap.** A fixture that runs the real `vsprintf` with `%f`
  (as a fold or on the old side) reaches `_dtoa`'s `Balloc`: `malloc` takes the lock (`WaitSema` stub 0x423de4,
  `GetThreadId` 0x423c94) and `sbrk` asks `EndOfHeap` (0x423d84, not in the shared stub table: match the
  address). Answer them in the test's syscall hook, load `difftest::elf_image` (the break word at 0x45516c
  starts at 0x53f115), and skip only what the old side writes: the heap blocks above the break, the malloc state
  (0x454000..0x455200) and the formatter's own callee frames below the window (`SP-0x4000..SP-0x1000`).
- **Integer-only callees get stale float lanes.** `same_call` always compares f12/f13; after an old real float
  formatter the old side leaves a double there. Zero them with `Map::As` for the integer-only callees, and
  for 2-argument virtuals reached from a real text chain (the widget dirty setters at vtable +0x28/+0xc0) zero
  a2/a3 too. Name the receivers; never normalise a whole thunk target.
- **A fake that stands in for a refcounting constructor must do the count.** `cBXString` ctor/dtor fakes on the
  old side must keep the word at `text-0xc`, or the typed side's native count differs in RAM.
- **Game formats can end in a lone `%`.** `"%s %d%"` (0x4a1b28) ends inside a conversion; newlib stops at the
  NUL. The native formatter halts on it by design: drop the dangling `%` at that call site, with the address.
- **Check locale formats against the ISO before writing a fixture.** The AMER `.LOC` files in `DATA/LOCALE/`
  hold the English texts (UTF-16): `%S` takes a C string where the game's own formats use `%s` for wide text.
- **`same_call` hides a typed zero.** It compares `a` lanes only up to the typed side's last nonzero lane, so a
  typed 0 where the old body passed a value passes the test; the argument audit is what catches it (the
  HandleLoadError count, the ProtoAriesRecv length cap). Have fakes record every lane the callee reads.
- **`lbl_*` rows are jump-table fragments.** Before writing one, check who reaches it: a fragment reached only
  from installed typed bodies is subsumed (`docs/porting/fragments.tsv`).
- **Prune leftovers go by build log, not by hand.** After `prune_native.py`, run `dead_items.py` on the default
  test build's log until it is clean, then build the lib: an item only tests use gets `#[cfg(test)]`, and one only
  `ee-reference` tests use gets `#[cfg(all(test, feature = "ee-reference"))]`. Deleting an item deletes its
  attributes with it; a stray `#[cfg(test)]` silently gates the next item.
- **A typed port written from the generated oracle drops later fixes to the hand port.** Before the prune deletes
  an old body, compare it with the commits since its port was written (`git log -L`): `DS_TimeToSecs` lost #282's
  end-of-range fix this way, and the date bisection hung again for dates past 2038. Keep such a fix in the typed
  port with its test, and say in the doc comment that it deviates on purpose.
- **A merge can land a fix in a body the other side deleted.** When `main` fixed an old register-level body
  (e.g. a `release_object` before a raw read of a typed race object) that the branch replaced with a typed port,
  git either conflicts or silently puts the old body back. Take the branch's file, then port the fix into the
  typed port (typed reads, or `release_object` before a register-level callee that reads the block), with a test
  where the live object and its block disagree. After the merge, diff the old units against the branch head to
  catch resurrected bodies, and check that no address is installed twice.
- An adapter whose body makes a guest call (`gcall`, `call_full`, `call_at`) leaves `ra` at the job
  sentinel; when the frame that used to save `ra` goes, save `ra` at the top and restore it on the way
  out (`done_void`), or the function returns to `0x100004` (seen as "the run ended at 00100004").
- A typed object that helpers find through `block_start` (name fields, rings, arrays) is only found
  when its block is noted: a fixture adopts it after `note_block`, as the game's allocator does.
- A stale gated fake for a callee the typed side now runs natively hides the old side's real work
  (a no-op qsort fake left the old keys unsorted): delete it and let both sides run the real port.
- In `guest_struct!` a field's doc comment goes after `0xNN =>`, not before the offset.
- A crate's test binary is a second copy of the crate: a type declared in the crate itself (not in
  `ssx3-game-base`) has a different `TypeId` in the test than in the library build the slot table
  runs. A test that adopts such a type and then reaches a port of the same crate by address sees
  the library copy write guest RAM under the live object. Declare shared types in
  `ssx3-game-base`, or hook a gated fake that runs the test crate's own adapter.
- A stale argument register a callee never reads (`Math_Asin`/`Math_Sin` take only `f12`) differs
  once the caller is a value core; blank those lanes on both sides with `Map::As`.
- `adopt_stale` inverts the guest bytes under the adopted object: no other fixture object may
  overlap it (check each struct's full size against the neighbouring constants), and every fake
  that reads an adoptable word reads it through the typed helper (`vbase`, `read_*`) or
  `peek_span`, never `c.bus.read32`/`c.lw`.
- A window (`peek_span`, `lend_span`, `peek_at`) opens structs, never typed arrays: they own no
  guest bytes. Before a guest copy (`EA_MemCopy`, `memcpy`) reads a typed array's block, write the
  array back with `c.sync_object(block)`; else the copy takes the stale guest bytes (the input map
  copied its map file's text in place of its compiled code, and no input worked). A fixture for
  such a copy writes the array's words through the typed setter after adopting it, and its copy
  fake copies the guest bytes (a no-op fake hides the stale copy).
- **A virtual-base pointer is typed state: read it with `vbase`.** The rider handler's 31 and the
  audio system's five `_vb$` words are `VbPtr` objects (`ssx3_game_base::vbase`); `rd32(this +
  HP_RIDER)` or `rd32(sys + 0)` on one is a raw read the guard reports. `vbase(c, at)` reads the
  guest word when nothing is adopted, so a fixture that never adopts keeps its outcome.
- **A sub-allocator's records move with its frees.** The InSeq heap frees a block with
  `Cpu::release_range` (write back and drop the typed objects in it) and its allocation forgets
  stale ones (`forget_objects`); records read through a pointer from a list (sound, event and block
  entries) are read with their typed helper once per use, never word by word.
- **Find a guard site's owner before fixing it.** A guard site names the access, not the typed
  object that owns the word; the same heap address can hold several types over a run. Trace the
  owners (`std::any::type_name` in `state.rs`'s `own`, temporarily) when the reader's struct is not
  obvious.
