# Deleting the oracle, the slots and the register file (#412)

The roadmap's "Delete the generated code", steps 3 to 5, in stages. After every stage the
workspace builds, `python3 tools/vectors.py replay` passes and the replay gate is unchanged.
A stage that changes code leaves every `vectors.bin` byte-identical; only a re-key stage
changes them, and it changes nothing else.

## Where things are

- **Slots.** An indexed table in `ssx3-ee-rt/src/funcs.rs` (`set_port`, `port`), one slot per
  function of `generated/ee-symbols.tsv` (13,306 functions), compiled in; an empty slot panics
  with "no port". The table's entry of a function runs `prof::enter`, the census, then the slot
  of the function `call_indirect` entered (`Cpu::entered`). `ssx3_game::install()` fills the
  slots at boot from every area crate's `TYPED` list. (Before stage 3: one `static mut
  OVERRIDE_X` and one `f_X` wrapper per function in the generated `ssx3-ee` skeleton.)
- **Function table.** `funcs::game_functions()` (`[start, end)`, `ports::ranges()`), registered
  into `ssx3-ee-rt/src/funcs.rs`. Every call between ports goes through it: `gcall` (about
  10,400 production sites, 9,800 with a constant target), `call_ptr` (795), the vcalls (521).
- **Code that re-hooks slots at run time.** About 44 production sites: plugins
  (`hookable.txt`), `career_guard`, `event_boot`, `capture`, `native_files`, `debug`,
  `pluginmenu`, the engine's LensFX hook, `shadow.rs` (`SSX3_SHADOW`, needs the oracle).
- **Tests.** Before stage 2: 4,863 `fakes::hook` calls on raw slots, about 19,600 slot names
  and 32,300 `f_X__generated` names (old sides), 6,049 gated-fake macro lines, 3,202
  `fall_back`, 7,799 `prev_cell`. Since stage 4b fakes intercept beside the slots and carry no
  cells.
- **Digests.** Calls are recorded at the dispatcher. `Digest::call` hashes a0-a3, f12/f13 and the
  extra lanes (t0-t3, f14/f15), which are not cleared in boundary mode. RAM digests hash guest
  RAM; register checks hash the register file. Stages 1 to 3 keep the recording point where
  it is; stages 4 to 6 re-key first.

## Stages

0. **Freeze.** Record the last pending tests, then a final full `record` and `pack --fresh`.
   Tag the commit `oracle-final`: live runs stay possible from it.
1. **Address-keyed ports facade.** `ssx3-game-base::ports` (`set`, `get`, `call`, `ranges`),
   forwarding to `ssx3_ee` for now. The 44 production sites and the difftest internals move to
   it. `fakes::hook(addr, fake, prev)` takes an address, and `fall_back(c, prev)` drops its
   generated argument. Scripted. **Done.**
2. **Delete the old side and live mode** (needs stage 0). Harness calls lose their `old`
   argument, `OVERRIDE_X` becomes an address, macro lines lose their `sNN OVERRIDE_X
   f_x__generated` tokens, the `fn old_*` wrappers go (scripted, per crate). Writers take the
   macro definitions and live-only branches the script cannot rewrite. Also deleted: live and
   record modes, `shadow.rs`, `vectors.py record`, every `ee-reference` feature, the EE half of
   `ssx3-recomp`, `tools/ee_skeleton.py`, `overrides.txt` and `hookable.txt`. The recorded
   vectors become the only oracle; replay is unchanged, so they stay valid. **Done**, except
   for the macro tokens and the other `ssx3_ee::`/`__generated` references still in tests
   (fakes' fallback slots, slot rows, `fakes::fold` producers, `store_v0!(o, …)`): they go
   with `ssx3-ee` in stage 3. The phase-2 porting tools that read `generated/ee`
   (`stage_wave.py`, `auto_port.py`, `pick_wave.py`, the `refdossier` tools, ...) go then too.
3. **Delete `ssx3-ee`.** The ranges move to a data file in `ssx3-ee-rt`, and the slots become
   an indexed table whose default panics with "no port". `ports::call` keeps the skeleton's
   semantics (`prof::enter`, the census, the slot), so the digests are unchanged. `generated/ee`,
   the crate, the `ee-threads` features and the `ssx3_ee` aliases go. **Done.** The symbol list
   stays in `generated/ee-symbols.tsv` (the porting tools read it) and the runtime compiles it
   in. A test that named a generated body now names `fakes::deleted_body`, which panics as the
   skeleton's bodies did: every use marks a branch no replay takes, left to delete with the
   macro tokens that still spell slot and body names (`s01 OVERRIDE_X f_X__generated`).
4. **Re-key, then direct calls.** (a) A replay that checks the current digest also writes a
   second one over `(start, the declared arguments, the result)`, with no unused lanes, from a
   `signatures.tsv` derived from the adapters. The run that matches the old digest certifies the
   new one. (b) In test builds each port records its typed call and consults an interception
   map. (c) Constant-target calls become direct typed calls (scripted; writers where the
   arguments cannot be decoded). Fakes become interceptions, so `fall_back` and `prev_cell`
   go. A call into a crate that is not a dependency keeps address dispatch.
   - (a) **Done.** `tools/signatures.py` writes `difftest/signatures.tsv` (12,362 ports whose
     adapter, written out or built by a `macro_rules` call (`tools/rust_macros.py` expands
     them), reads its arguments only through `arg`/`arg64`/`farg`, and whose typed function
     reads no argument register itself (writing one, for a register-level callee, is no read); the
     others keep every lane). A digest takes a call by
     its declared lanes at their width (`w` 32 bits, `d` 64); the per-call result is left out,
     the callee's own outcome covers it. The first re-key was one replay that checked the old
     digest and wrote the new one beside it: every test matched, about 9,300 of 14,000 tests
     changed. A later signature change is re-keyed the same way (`SSX3_VECTORS_REKEY`,
     `vectors.py rekey`, `docs/porting/oracle-vectors.md`): the macro-built adapters added 3,216
     signatures and changed 2,248 tests; counting argument-register writes as no reads added 601
     and changed 1,964; signing every argument an adapter reads, the helpers it calls included,
     changed 1,092. A float register a site hands whole to a direct call (`c.f[12]`) is the
     register passed on as it is, as through `gcall`, and no read (12,788 signatures). An adapter that hands a0..a3 on unwritten to a
     register-level call (`call_ptr`) has those lanes as `p`: digested whole, never a
     parameter of the direct call, which may drop only a 0 there.
   - (b, c) **Done for the calls a script can convert.** `tools/direct_calls.py` writes
     `call_<name>` beside the adapter of each callee with a signature (3,041 wrappers; float
     lanes are parameters, folded from the `c.f[12..15] = value;` lines above a site): the
     adapter's body on the arguments, run as `gcall` runs it, recorded through `ports::Direct`
     with the declared lanes. It still writes the argument registers `gcall` wrote, for
     register-level code below the callee. When the slot holds anything but that adapter (a
     fake, a plugin, the other copy of the crate in its own test binary), or the function table
     is a fixture's own (`funcs::PortSlot::rehooked`), the call goes through the slot.
     `SSX3_DIRECT=0` (or a list of hex addresses) turns direct calls off, to compare or bisect.
     A site drops the arguments its callee does not declare when they are 0 or have no effect.
     Constant-target `gcall` sites outside the wrappers: 4,030 before the last two rounds,
     1,621 now. A site under a `// Stays on `gcall`: reason` line is left alone.
     - The audit modules (`ssx3-game/src/game/native_audit_*`) moved to the crates that own
       their functions, and the C library helpers to a new `ssx3-game-libc`, so their callers
       can depend on them.
     - 121 dependency edges between area crates were added where they make no cycle and lengthen
       the critical path of the build by at most 0.5 s (40.8 s to 41.1 s for `ssx3-game-base`
       and the area crates).
     - Fakes are interceptions (4b): `ports::intercept` keeps a stack of fakes per function
       beside its slot, which the slot's entry runs before the port and a direct call notices
       (`PortSlot::rehooked`). `fakes::hook(addr, fake)` and `fakes::fall_back(c)` take no
       cells: a fake hands the call to the one below it or to the port, by the address being
       intercepted. 49 places that ran what is below another fake use
       `fakes::fall_back_from(c, fake)`. `prev_cell` and the `PREV_*` statics are gone; tests no
       longer write slots.
     - The last round was re-keyed in two steps (signatures with the call sites unchanged, then
       the conversions against that table; `docs/porting/oracle-vectors.md`). 111 sites
       stay on `gcall` (marked) because a test fake or a fixture's stand-in target writes the argument
       they would drop into guest RAM: the recorded outcome would change with nothing in the
       game changed, and there is no oracle to record it again.
     - Left (#412): 759 calls into a crate that is not a dependency (cycles: `sys` to `misc`
       and `seg`, `util` to `fe`, `ai` to `misc`, `animation` to `ai`, ...), 712 into callees
       with no signature (they read argument registers themselves: variadics, floats past f15,
       forwarding fixtures), the 111 held sites, 107 that pass a `t` lane the signature leaves
       out and 22 that pass a nonzero value in a `p` lane.
     - The four `cLunoTable` functions that `direct_calls.py` kept on `gcall` (a typed view's
       refcount differed in `lunovm::tests::vm_execute_boundary`) call directly now: the
       difference no longer shows, in the tests or the game runs.
5. **Indirect calls.** Guest function pointers stay in RAM until #403, so a static
   address-to-function table stays (about 1,300 sites), with an erased typed ABI in place of
   registers; an unwind becomes an error value.
   - Measured on main after #420 (production code): 513 `gvcall` and 7 `typed_vcall` (virtual
     methods), 626 `gcall` with a computed target, 701 `call_ptr` with a variable target (536 of
     them in the local call helpers of about 525 files: `call`, `call_full`, ...), 16
     `call_indirect`, 7 `Callee`, and the 759 constant calls of stage 4 into crates that are not
     dependencies.
   - (a) The erased ABI (`ssx3_game_base::icall`): `Args` (a0..a3, t0..t3 as 64-bit lanes,
     f12..f15 as bits, and which t and f lanes the call sets, as `gcall` and the helpers set
     them) and `Ret` (v0, v1, f0). `icall(c, target, &args) -> Result<Ret, Unwound>` calls the
     function at a guest address, `ivcall` a virtual method (the vtable stays in guest RAM). An
     unwind is the `Err` the callee returns.
   - (b) Until stage 6 every table entry is the port's register adapter, reached through one
     shim inside `icall` that writes the lanes `Args` sets, runs the slot and reads `Ret`: the
     recorded calls, the RAM and the digests stay as they are. The call sites stop touching
     registers: they build `Args` and read `Ret`.
   - (c) The call sites move to `icall`/`ivcall`: scripted where the pattern is regular (`gcall`
     and `gvcall` with literal argument lists, the local helpers), writers for the rest. The
     constant calls into crates that are not dependencies become `icall` by address.
   - **Done** (#425):
     - (a) `icall`, `ivcall` and `method` with `Args` (eight integer and eight float lanes,
       f12..f19 as the EABI passes them) and `Ret`. `gcall`, `gvcall` and `typed_vcall` are
       `icall` with `Args::words`, so every call reaches the slot through the one shim.
     - (c) 584 of the 660 local call helpers became one-line `icall`s by script (their writes
       mapped to `Args::whole`, `Args::whole_zeroed` or the first four lanes); writers converted
       the other register-level call sites. Production code outside `call.rs` and `icall.rs`:
       803 `call_ptr` before, 29 now; 963 literal argument-register writes (`c.g[A0][0] = ..`)
       before, 692 now.
     - `signatures.py` counts the a0..a3 lanes an `icall` leaves unset as handed on (`p`); its
       old pattern missed a loop form that writes every lane, so 15 rows changed and 162 tests
       were re-keyed (checked against the old table first).
   - Left: the 29 `call_ptr`, 8 `call_indirect` and 4 `Callee` sites. They are adapters that hand
     their own incoming registers on (`CheckDistance` tail calls, `request_state`, the timer and
     request callbacks, `__throw`), the exception-handling tail jumps and the C runtime's entry
     jump, a 3x3 determinant call with a ninth float on the stack, a caller that reads `a3` after
     its call, and a test that registers its own function table (where `Callee::call` reaches the
     game's table and `icall` the registered one). They are register-level by nature and go with
     stage 6.
   - Stage 6 then gives each port a typed erased entry (`fn(&mut Cpu, &Args) -> Result<Ret,
     Unwound>`, the typed function on the declared lanes) in place of its register adapter,
     and the shim and the register file go when no adapter is left.
6. **The register file.** `g`, `hi`, `lo`, `sa`, `f`, `fcr31`, `cop0`, `pc`, `cycles` leave `Cpu`,
   and so do `mmi.rs`, `fpu.rs`, `cop2.rs`, `vu0.rs`, the `abi` helpers and the about 8,700
   adapters (15,450 production `c.g[` sites). Fakes take typed arguments. Writers, many waves.
   `Cpu` keeps the bus (guest RAM, #403), the hooks and the typed state.
   - Measured after stage 5 (production code of the game crates): 19,565 argument reads through
     `abi` (`arg`, `arg64`, `farg`, `reg`, `r32`), 6,575 result writes (`set_ret`, `set_fret`,
     `done`), 14,811 `c.g[..]` reads and 20,156 writes, 1,024 `c.f[..]` reads and 2,110 writes,
     5,365 `c.pc`, 424 `set_reg`/`gpr128`/`mtc1`-style accesses.
   - A boundary test records the calls (by declared lanes), the RAM and the result (`v0`/`f0` per
     `results.tsv`); no other register is part of an outcome, so registers that only carried
     values between typed code can go without a re-key.
   - The order, bottom-up:
     - (a) **Typed entries.** Each port with a signature gets a typed entry, `fn(&mut Cpu, &Args)
       -> Result<Ret, Unwound>`: its adapter's body on the lanes, written in place of the adapter
       (scripted from the adapters `signatures.py` reads). The adapter becomes one line
       (`icall::adapt(c, entry)`: the lanes from the registers, the entry, the result back), and
       `icall` runs the entry directly, with the call recorded by its declared lanes, unless a test
       intercepts the function. Lanes a port hands on (`p`) are still written for the code below.
       - **Done** for the plain adapters (#426): 10,356 adapters are `adapt(c, e_name)` with
         the entry beside them (one typed call, arguments through `arg`/`arg64`/`farg` with
         literal lanes, a known result write and return). 2,767 of them were built by macros:
         each such macro call is now the literal adapters and entries, and the macros and
         finisher helpers nothing uses any more are gone. `signatures.py` reads an entry's lanes
         through `adapt`, so the table and every recorded outcome are unchanged. Production code:
         argument-register reads 19,565 before, 4,677 after; result writes 6,575 before, 2,884
         after; `c.g[..]` reads 14,811 before, 8,503 after.
       - Left: about 2,700 of the 13,193 `TYPED` rows. These are adapters of other shapes: a
         closure handed to a job adapter, a register array, a body that writes back through a
         pointer after the call, or register-level bodies.
     - (b) **Results as values.** Typed functions return what their adapter wrote with
       `set_ret`/`set_fret`; the entries build `Ret` from it.
     - (c) **Unwinds as `Result`.** `Err(Unwound)` propagates from the entries; the `pc`/`ra`
       protocol (`done`, `returned`, `c.pc`) goes.
     - (d) **Raw register use in typed bodies** (registers as locals, residue writes for
       register-level readers, `c.f[..]` floats): writer waves per crate, as their readers go.
     - (e) **Typed fakes.** Fakes take `Args` and answer `Ret`; fixtures build `Args` instead of
       setting registers.
     - (f) **Delete** the adapters, the shim, the `abi` helpers, `mmi.rs`, `fpu.rs`, `cop2.rs`,
       `vu0.rs` and the register fields.
7. **The reference models.** The emulated GS, the VIF/VU1 microcode path, the IPU model and
   the `*_verify` modules leave `ssx3-ps2`; the engine loses `SSX3_RENDER=emu/shadow`. Can land
   after stage 3.

## Blockers and risks

- #403 (guest RAM): `Cpu` cannot go entirely, only its registers; the address table stays while
  method tables and callbacks are RAM words.
- Register-level by nature, hand work in stage 6: `eh.rs` landing pads (the resume entries),
  the jump-table fragments, the SIF RPC adapters.
- After stage 2 nothing is compared with the original code again: stage 0 first.
- The plugin ABI (`fn(&mut Cpu)` at an address) needs a typed hook API before stage 6.
