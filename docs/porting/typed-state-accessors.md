# Typed-state accessor brief (large structs)

For a struct with hundreds of accessors (the rider, `docs/plans/typed-state.md`) the
orchestrator declares the typed struct first, then writers switch the accessors file by file,
then the orchestrator adopts the object and checks with the raw-access guard. You are such a
writer: you switch typed Rust functions from raw guest-RAM accesses of the struct to its typed
value. The functions are typed ports already; their behaviour does not change.

You are a subagent: edit only the files you were given, never run cargo, never commit, never
edit `Cargo.toml`, a `lib.rs`/`mod.rs`, `ssx3-ee-rt` or `ssx3-game-base`.

## The struct

The orchestrator names the struct's file. For the rider: `crates/ssx3-game-base/src/race/rider.rs`
(`Rider`, `read_rider`, `with_rider`, re-exported from `ssx3_game_base::race`). Read it first: the
fields are named after the reference C++, with the offset and the reference comment on each.

- `read_rider(c, r, |x| ...)` reads, `with_rider(c, r, |x| ...)` changes. Both work whether the
  typed object is live or not, so a converted function agrees with unconverted code at every
  step. Take the fields a function reads together in one call:
  `let (pos, vel) = read_rider(c, r, |x| (x.position, x.velocity));`.
- The closures cannot use `c`: read, compute outside, write back. Keep the old order of guest
  calls relative to the reads and writes (a callee may change the struct in between).
- Field types: `i32`/`u32`/`u16`/`u64` as declared; pointers are `u32`; floats are `f32` holding
  the exact bits (`FpuF32::from_f32(x.f)`, `.to_f32()`; the same on `VuF32`); vectors are
  `[f32; 4]` (`ps2f::lanes`, `ps2f::floats`, `Vec4::from_f32s`, `Vec4::to_f32s`); matrices are
  `[[f32; 4]; 4]` (rows); embedded records have their own types (`x.slewed[3].target`).
- An old `lw` sign-extends: where the old code kept the 64-bit value (a register result,
  `set_ret`, a compare), reproduce it from the field (`x.f as i64 as u64`, `sx(x.f as u32)`).

## What to convert

Every read and write of the struct's **named fields** through a pointer to it, in your files:
`c.lw(r + OFF)`, `c.bus.read32(..)`, `Addr(r).off(OFF).read_u32(c)`, `lq`/`lqc2`/`read_vec4` of a
vector field, the unit's small wrappers around them, and accesses through the owner
(`player + 0xe10 + OFF`: the rider is at `owner + Rider::IN_PLAYER` or `owner + Rider::IN_COMPUTER`).
The census list you get names the functions seen touching the struct at run time; convert the
other accesses in your files too. Check that each pointer really is the struct: the old constant
names are often wrong (`0x77c` is `rider_handler`, `0x86c` is `ai_index`, whatever the local const
says).

Leave raw, and list in your report:

- offsets the struct does not name (`unk_*` in the reference, the vtables, the embedded records
  left in guest RAM): the offset, the width and what the code uses it for;
- a pointer into the struct handed to a callee (`gcall` arguments, `r + OFF` passed to a helper
  that reads guest memory): the callee and the field. Do not change those calls.

## Tests

Keep every boundary test as it is: fixtures still write the struct's bytes raw before the call
(the layout the old body reads), and the comparison flushes typed objects first. Constants only
the tests still use move into the test module. Two fixture changes are allowed, each named in
the report:

- a fixture that places the struct unaligned: make it 16-byte aligned (the typed fields are read
  at their offsets; `lq` rounded an unaligned address down);
- a fake the typed side no longer calls is dropped from the comparison.

## Style

Native code: no new register traffic, no new frames. Drop the constants and helpers your change
leaves unused (the build denies warnings and dead code). Fix the module doc where it says the
struct stays in guest RAM. Keep comments short and factual.

## Report

Per file: the functions converted; the accesses left raw (offset, width, use) and why; the
pointers that escape into callees; the fixture changes; anything uncertain. Then stop.

## Pointers into a typed object

Once the struct is adopted (a live typed object), raw code that reads or writes its bytes through
a pointer is stale. Where your function itself does that, wrap the raw access instead of leaving
it:

- a read through a pointer that may point into the object (a getter's answer such as the rider's
  `getPosition`/`getVelocity`, a position a holder kept, a box or axis parameter):
  `let v = c.peek_at(&[ptr], |c| rdq(c, ptr));` (keep the read itself as it was; `f` must not
  change the object);
- a callee or raw code that may write through such pointers (out parameters, bulk copies):
  `c.lend_at(&[ptr, ...], |c| ...)`; typed accessors inside see the block.

Field accesses on the object's own address are converted to the accessors as above, never
wrapped.

## Embedded objects and object lifetimes

- An object embedded in another (a `skip` range of the outer struct, like the chase algorithm at
  `GameCamera+0xc0`) owns those bytes: an offset on the outer struct that lands in the embedded
  one is the embedded object's field (`cam + 0xe0` is the chase algorithm's `target_pos`), read
  and written through its accessors at `outer + offset of the embedded object`.
- An object constructed in a stack frame (a C++ local) dies with the frame. The class's
  destructor releases it (`c.release_object(this)`), and every subclass destructor runs that one;
  otherwise the stale object outlives the frame and the code that reuses the stack sees its bytes
  as typed.
- Raw bulk copies do not always stop at their own block: `TexMan_LoadTexture` copies a palette
  in 0x400-byte steps and reads the next block's head. When the replay RAM differs in bytes of
  a typed object's neighbour, look for such a copy (a watch on the address in `Bus::mark` and
  the native `memcpy`/`EA_MemCopy` names it) and write the object back (`c.sync_object`) before
  the call that copies.
- The census sees only the runs it was taken on, and an accessor that runs rarely (a grind
  exit, a wipeout spin, a reset, a front-end preview) or only in another event is missing from
  it. Before the gate, run the guard build over every event and scenario
  (`SSX3_HEADLESS=<guard build> SSX3_GUARD=log:<file> python3 tools/native_runs.py OUTDIR`) and
  convert every site it logs. A raw write lost under a typed object fails far from its cause:
  a track's animation id written raw sent the sampler through garbage bank and curve pointers
  and ended in a jump to address 0.
