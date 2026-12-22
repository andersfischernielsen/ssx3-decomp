# Typed-state brief (struct writers)

You are a **subagent** (a writer) in the SSX 3 repository. The orchestrator gave you one guest
struct (an allocation tag from the census) and the files you may edit. Move the struct out of
guest RAM into a Rust value, following `docs/plans/typed-state.md`, or report why it cannot move
yet. Then stop. Read `docs/plans/typed-state.md` and the example first: `cInputPad`
(`crates/ssx3-game-input/src/pad.rs` and its accessors) and `cInputMap`
(`crates/ssx3-game-input/src/inputmap.rs`, `InputMap`).

## Rules

- Edit only the files the orchestrator named (plus one new module file it named). Never edit
  `Cargo.toml`, `lib.rs`, a `mod.rs`, `ssx3-ee-rt`, `ssx3-game-base`, the kernel, or anything
  under `crates/ssx3-game/src/` (the crate root is another contributor's). **Never run cargo.**
  Never commit. Scratch files go in `target/gate/typed/<struct>/`.
- Every accessor must be typed. First make the full accessor list (below). If any accessor is
  register-level (in `crates/ssx3-game/src/`, or a function not in any area crate's `TYPED`
  table), held (`docs/porting/*-held.tsv`), a host-side reader (`bus.ram` slices, the renderer's
  frame snapshot, DMA), or a generic helper also used on other types: **change nothing** and
  report the blocker.

## 1. The accessor list

- The census rows the orchestrator gave you: `python3 tools/census.py target/gate/census/replay
  target/gate/census/ev-ARA1 target/gate/census/ev-ASS1 target/gate/census/ev-ABA1
  target/gate/census/ev-BHP1 --tag "<tag>"`. Rows from functions that cannot touch the struct
  (fonts, graphics, `memcpy` of unrelated buffers) are blocks freed and reused under another
  owner: check, then ignore them.
- The reference C++: every user of the class in `../devvydont-ssx3` (`include/`, `src/`), and
  everyone who holds a pointer to it.
- The Rust: every typed function that reads or writes the struct's offsets (grep the constants
  and the reference names in the area crates), its creators (the allocation and the constructor)
  and its destructor.

Write the list to `target/gate/typed/<struct>/accessors.tsv` (address, name, file, reads/writes,
typed or blocker).

## 2. The typed struct

- A Rust struct in the crate that owns the class (the orchestrator names the file), with named
  fields, implementing `ssx3_ee_rt::GuestObject` (`load` every byte of the block, `store` it
  back: the view must round-trip the whole allocation exactly, including padding and words the
  game never sets). Keep guest words where the old code compares raw words; pointers to other
  guest objects stay `u32`.
- Writers take `c.object::<T>(addr)`; readers `c.read_object::<T, _>(addr, |t| ...)`. Never read
  or write the struct's guest offsets once it is typed (the block is stale between flushes).
- Pure logic goes into methods on the struct (no `Cpu`), the accessors become thin.
- A state the game never reaches that the old body would turn into a read or write outside the
  block halts with a message (`(c.hooks.fatal)`), and the fixture stops generating it.
- Add one unit test for the view (fill the block with distinct words, `load`, clear, `store`,
  compare) and, where there is logic, one for the methods.

## 3. The tests

- The boundary tests of the accessors stay as they are: every harness flushes typed objects after
  each side runs. Fixtures keep writing guest bytes; the typed side loads them on first use.
- A call the old body made that the typed side no longer needs (a `memset` of the block, a guest
  getter inlined into the struct) is dropped with a map, and its fake must do the real work so
  the old side's RAM still matches (see `pad_update_boundary`).
- Give a fixture's creators distinct blocks: a flush writes the whole object back over anything
  placed inside it.

## Report

Per accessor: converted or blocked (why). The struct and its file, what the view keeps raw, any
halt you added, any fixture you changed and why, anything uncertain.

## Lessons

- A guest callee handed a pointer into the typed object itself (a stream `Read`/`Write` with the
  object as its buffer) sees stale bytes: `c.release_object(addr)` before the call writes the
  view back and drops the object, and the next typed access loads it again with what the callee
  wrote (`cLunoTable_Write`/`_Read`).
- Check the crate graph first: a reader in a crate that cannot see the owner's type needs a
  dependency, which the orchestrator adds (`ssx3-game-wscript` → `ssx3-game-world`).
- Every census row is an accessor until shown otherwise: `World_GetSectionScriptFunc` read
  `cWScriptCache::entries` raw (`SCRIPTS_CACHES`, a name that does not say "cache entries"), was
  missed, read the stale zero word and stopped every script loop. Grep the offsets under every
  name, not only the struct's own constants. The orchestrator checks a conversion with a census
  of one run on the converted build: only the creator's first `load` and allocator rows may
  still read the struct's lines raw. The census writes its tables at exit too, so a run that
  halts still has one.
- Look for the family before the struct: a census tag is often one of several owners of one class
  (`tIntHint` for the line, wall and camera hints) or one kind among siblings that share a base
  header and generic helpers (the 14 world-painter query-data kinds). A generic accessor blocks
  the single tag; the family moves together, in one batch, with every owner's tag on the list.
- A variable-length array is a `GuestArray` (`load(bus, addr, len)`, `len` from the allocation:
  `c.array`/`c.read_array`); every fixture that builds one calls `c.note_block(block, len)`. A hot
  reader takes the array once per call (`BoneChannelIndex` in `RiderModel_BlendAnimPose`).
