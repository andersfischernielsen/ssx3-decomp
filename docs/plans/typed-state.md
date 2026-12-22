# Typed state: guest-RAM layouts become Rust state

Status: started 2026-12-22 (census, design). Roadmap: "Shared guest-RAM layouts → typed Rust
state with explicit serialization/ABI views at real boundaries" (`docs/plans/roadmap.md`,
issue #217).

## Goal

The typed functions still keep their state in guest RAM: `c.lw(this + 0x1e0)` instead of
`rider.vel`. This step moves that state into Rust values, one struct at a time. A struct's guest
layout survives only as an explicit **view** at a real boundary: code that has to see the bytes
(the gate's RAM dump, the renderer's frame snapshot, a save file, a network packet, a remaining
register-level reader).

## Rule: a struct moves only when every accessor is typed

A struct leaves guest RAM when every function that reads or writes it is typed. Until then it
stays at its address and layout, accessed through named offsets.

- **Held functions that block a struct are made native as part of that struct's work.** A held
  entry (`docs/porting/*-held.tsv`) that touches the struct is not a reason to skip it: the
  cluster types the held function first (giving its producer an owned result, as the printf
  and UTF-16 formatter work did), then moves the struct. The held entries left are the ones
  no struct needs yet.
- **Crate-root register-level ports** (`crates/ssx3-game/src/*.rs`, about 385 functions) are
  claimed by brad-richardson (#217). A struct with crate-root accessors waits for that work, or
  is coordinated with it; it is not converted around it.
- **Render data** (vertex buffers, matrices, emitter arrays, VIF caches) is read by the native
  renderer from the frame snapshot and by DMA chains: those are hardware boundaries and move
  with the native-rendering steps (`docs/plans/native-rendering.md`), not here.

## Measure: the census

The census build counts every guest-RAM access per dispatched function and records every
named allocation, so each accessed byte is attributed to an allocation tag (the class name the
game passes to `EA_MemAllocNamed`) and each accessor to its status.

```sh
sh tools/census_runs.sh                      # census build, menu replay + four events (~10 min)
C=target/gate/census
python3 tools/census.py $C/replay $C/ev-ARA1 $C/ev-ASS1 $C/ev-ABA1 $C/ev-BHP1 --all > summary.tsv
python3 tools/census.py $C/replay $C/ev-ARA1 --tag InputPad   # one struct: accessors, offsets
```

- Feature `census` (`crates/ssx3-ee-rt/src/census.rs`, `SSX3_CENSUS=<prefix>:<from>:<to>`): every
  slot wrapper of the function table pushes its entry address for the call, the bus and the
  `Cpu` fast paths count reads and writes per (entry, 16-byte line), and `EA_MemAllocNamed`
  records (pointer, size, tag) from boot. Without the feature every hook is an empty inline
  function.
- Classes: `typed` (an installed `TYPED` entry), `held` (a held row), `root` (a crate-root
  register-level port), `legacy` (another register-level port), `job` (no dispatched function:
  native job-level code).
- **What it does not see:** paths the runs do not take (online play, rare menus), direct
  `bus.ram` slice accesses (native `memcpy`/`memset`, about 50 sites), the renderer's reads of
  the frame snapshot, and DMA. A struct's census is completed by a static pass: the reference
  C++ users of the class (`../devvydont-ssx3`, `include/` and `src/`), the holders of its
  pointer, and the `bus.ram` sites.

First census (menu replay 6000 frames and ARA1, ASS1, ABA1, BHP1 1600 frames each, all counted
from frame 1):

| | tags |
| --- | ---: |
| allocation tags touched | 607 |
| only typed accessors | 197 |
| typed and held accessors only | 59 |
| crate-root or other register-level accessors too | 351 |

The core race objects all have crate-root accessors: `Player` (14 held, 43 root),
`ComputerRider` (12 held, 36 root), `GameCamera` (1 held, 26 root: `chase.rs`), the chase
camera algorithm (21 root), `GameModule` (16 held, 21 root), `AI` (11 held, 5 root). The fully
typed tags are mostly world-painter patch caches and render data, and the input chain:
`InputPad` (6.2M accesses, 7 typed accessors), `InputMap`, `Input` (the binding) and `OVUIInput`.

## Typed state

A converted struct is a plain Rust type in its area crate, reached through `c.state::<T>()`
(`crates/ssx3-ee-rt/src/state.rs`, one value per type, created on first use):

- **Identity stays a guest address.** Guest code and other structs hold pointers to the object,
  so the guest allocation stays allocated and its address is the handle: a per-type table
  (`Vec<(u32, T)>` for a few objects, a map for many) keyed by that address. The constructor
  inserts, the destructor or free removes.
- **One lookup per function, not per field.** `c.state::<T>()` hashes a `TypeId`; a function
  takes the struct once and works on `&mut T`. Hot state that many types share gets a direct
  field later if the lookup shows up in a profile.
- **No guest storage while the struct is typed.** Between boundary moments the guest bytes are
  stale by design; nothing reads them, because every accessor is typed.

## Views at the boundaries

Each converted struct has exactly one view of its old layout: `write_guest(&self, c, addr)` (and
`read_guest` where a boundary produces it). Views are used only at:

1. **The gate's RAM dump.** `SSX3_RAM_DUMP` writes every registered view into its object's
   guest block before writing RAM. With the struct typed and behaving the same, **the replay
   RAM stays byte-identical to the baseline**: the gate keeps checking the moved state exactly,
   and a conversion needs no re-baseline. A difference is a bug in the conversion (or a view).
2. **The renderer's frame snapshot**, only for a struct the renderer reads (none of the first
   candidates). Such a struct writes its view before the snapshot, or the renderer reads the
   typed value.
3. **Files and packets**: memory-card saves, replays (`PlaybackMan`), the online input sync
   (`InputSync`'s `cGameComm` packets). The serializer reads or writes the view; the struct
   itself never lives in guest RAM.

## Order

1. Census and this plan (done with the first PR).
2. The input chain: `InputPad` (P1/P2 and the online synced pads), then `InputBinding` and
   `InputMap`. All accessors typed; the replay and the online sync are the boundaries to check.
3. Other fully typed logic structs from the census (`AIFwdDiffCache`, `cWScriptCache`,
   `IdleLists`, `GameAnimMap`, `BERace`, `TableData`, ...), by traffic.
4. Structs with held accessors only (59 tags): type the held functions, then move the struct.
5. The race objects after the crate-root ports are typed (coordinated with that work).

Each struct: census and static pass, the typed struct and its view, the accessors switched to
it, the boundary tests updated, the nine events, eight scenarios and the replay gate, which must
stay identical.

**Boundary tests with typed state.** The fixture still builds guest bytes (the old body needs
them). Before the typed side runs, `read_guest` loads the objects it touches into the typed
table; after it runs, `write_guest` puts them back, and the oracle compares RAM as before. So
`read_guest` exists for every converted struct, and the oracle checks the view in both
directions on every seed.
