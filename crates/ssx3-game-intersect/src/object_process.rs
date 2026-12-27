//! Process construction and list insertion used by object loading, native
//! (`docs/plans/single-loop.md`, cluster n10, list `list-n10-object-process`):
//! `TypedProcess_ctor_2` (0x354788), `GameProcess_ctor_2` (0x354688), `ProcessList_Add`
//! (0x354c08), `WorldObj_ctor` (0x34fb00), `GameProcess_PostUpdate` (0x360728) and `ModObj_v51`
//! (0x360dd8).
//!
//! The constructors chain (`_2` is the stream constructor, the other the in-memory one):
//!
//! ```text
//! WorldObj_ctor -> SyncProcess_ctor (guest, 0x354850) -> TypedProcess_ctor (guest, 0x354720)
//!               -> GameProcess_ctor (guest, 0x354648) -> ProcessList_Add
//! TypedProcess_ctor_2 -> GameProcess_ctor_2 -> ProcessList_Add
//! ```
//!
//! The objects and the process list stay in guest RAM where register-level code still reads
//! them, through the named offsets below: the v-table at `+0xc`, the process type (a halfword
//! the replay stream writes, or the constructor's argument) at `+0x10`, the list links at `+4`
//! (previous) and `+8` (next) written by `ProcessList_Add`, the flags halfword at `+0x12`, the
//! world object's node reference at `+0x18`, and the per-type object counts at 0x44aff0. The
//! list is `gp + 0x2898`: a word at `+4` points at an array of 0x44-byte buckets; a bucket has a
//! flags word (bit 0 picks the queue) and two circular queues, a sentinel node at `+4` (previous
//! at `+8`, next at `+0xc`) and one at `+0x24` (`+0x28`, `+0x2c`).
//!
//! `this`, `a1` (the list index) and the stream are whole 64-bit registers handed on to the
//! callees and returned as they came (the bodies use their low words as pointers); the node
//! reference and the process type of `WorldObj_ctor` are whole too (the type is compared whole,
//! the node's low word is stored and its whole register passed on). `ProcessList_Add` is a void
//! leaf over the low words (a pointer, a pointer, an index): it does not call anything.
//!
//! The order of effects is the old one wherever a callee or an alias can change what the next
//! step reads: the vtable stores follow the base constructors; the stream's `Read` writes the
//! type at `+0x10` after the vtable store and the type is read after it; the node reference of
//! `WorldObj_ctor` and its vtable are stored after the process constructor and before the
//! instance link, and the node's flags are read after `WorldObj_LinkInstance`. `ProcessList_Add`
//! re-reads the bucket array pointer (`list + 4`) at every step, as the old body does (the
//! entry's own links can overlap the list's words), and reads the queue's tail once, from the
//! first bucket address.
//!
//! The callees by address and what each reads (ELF and `tools/argreads.py`; `?` entries are
//! registers the linear scan could not follow past an indirect call, settled by hand below):
//!
//! | callee | address | reads |
//! |---|---|---|
//! | `GameProcess_ctor_2(this, a1)` | 0x354688 | `a0 a1` |
//! | `SyncProcess_ctor(this, a1, type)` | 0x354850 | `a0 a1 a2` |
//! | `TypedProcess_ctor(this, a1, type)` | 0x354720 | `a0 a1 a2` |
//! | `GameProcess_ctor(this, a1)` | 0x354648 | `a0 a1` |
//! | `ProcessList_Add(list, entry, index)` | 0x354c08 | `a0 a1 a2` |
//! | `WorldObj_LinkInstance(this, node)` | 0x34fc78 | `a0 a1` |
//! | `World_AddFocusObject(node)` | 0x2d1bf0 | `a0` |
//! | replay stream `Read(this, dst, size)`, slot 0x10 of v-table 0x481898 | 0x26ea20 | `a0 a1 a2` |
//!
//! `WorldObj_ctor` reads `a0 a1 a2 a3` and nothing else: `t0`..`t3` are read by no function of
//! its chain (`argreads`: `no` for every callee above; `Read`'s `?` entries are the registers
//! past its call into `EA_MemCopy` (0x3e6574), which reads `a0 a1 a2` and is called with
//! `(dst, cursor, size)`). `a1` is a real argument (the list index it ends up as, through the
//! three constructors) and is passed on whole. `a3` (the node) is used by `WorldObj_ctor`
//! itself; the old body also left it in `a3` for `SyncProcess_ctor`, which does not read it:
//! the typed body passes zero. The same holds for the stale `a2` the old `GameProcess_ctor_2`
//! passes to `ProcessList_Add` (`a2 = a1` is the real third argument) and for the stream (`a2`)
//! the old `TypedProcess_ctor_2` leaves in `GameProcess_ctor_2`'s `a2` (not read).
//!
//! The functions of the chain that are still register-level and called by address:
//! `SyncProcess_ctor` 0x354850, `WorldObj_LinkInstance` 0x34fc78 (an 8-byte leaf: `sw(a1 + 0xc,
//! a0)`) and `World_AddFocusObject` 0x2d1bf0 (reads `gp - 0x848`, then three pointers, then
//! calls 0x1032c0): candidates to type next; `TypedProcess_ctor` 0x354720 and
//! `GameProcess_ctor` 0x354648 behind `SyncProcess_ctor`.
//!
//! Not reproduced on purpose: cycle charges, the old frames and saved registers, `LO`/`HI` of
//! the `mult` in `ProcessList_Add`, its clobbered `a2` and `v0`/`v1`, the void functions' `v0`
//! (`ProcessList_Add`, `GameProcess_PostUpdate`, `ModObj_v51`), the stale `a1`..`a3` above.
//! `GameProcess_PostUpdate` is the old body's `jr ra` and nothing else: a typed no-op.

use crate::abi::{arg, arg64, ret};
use crate::call::{JOB_RA, Unwound, call_ptr};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::obj_node::{adopt_node, node_flags, node_type, set_node_flags, with_node};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. ------------------------------------------------

/// `GameProcess_ctor_2(this, a1)`, `SyncProcess_ctor(this, a1, type)`,
/// `ProcessList_Add(list, entry, index)`, `WorldObj_LinkInstance(this, node)`,
/// `World_AddFocusObject(node)`.
const GAME_PROCESS_CTOR_2: u32 = 0x0035_4688;
const SYNC_PROCESS_CTOR: u32 = 0x0035_4850;
const PROCESS_LIST_ADD: u32 = 0x0035_4c08;
const WORLD_OBJ_LINK_INSTANCE: u32 = 0x0034_fc78;
const WORLD_ADD_FOCUS_OBJECT: u32 = 0x002d_1bf0;

// --- Guest layouts. --------------------------------------------------------------------------

/// The v-tables the constructors leave (`cGameProcess`, `cTypedProcess`, `cInstanceNode`).
const GAME_PROCESS_VTABLE: u32 = 0x0049_1f00;
const TYPED_PROCESS_VTABLE: u32 = 0x0049_1e80;
const WORLD_OBJ_VTABLE: u32 = 0x0049_1c80;
/// The process object: v-table, process type (a halfword), flags (a halfword), and the world
/// object's node reference.
const OBJ_VTABLE: u32 = 0xc;
/// The process type and the node reference live in the typed `NodePart` (`obj_node`).
#[cfg(test)]
const PROCESS_TYPE: u32 = 0x10;
#[cfg(test)]
const OBJ_FLAGS: u32 = 0x12;
#[cfg(test)]
const WORLD_NODE_REF: u32 = 0x18;
/// The span of the node's words the replay stream's `Read` writes (type and flags).
const STREAM_SPAN: u32 = 0x10;
/// The node's flags word; bit 8 keeps the node from becoming a focus object.
const NODE_FLAGS: u32 = 8;
const NODE_NO_FOCUS: u32 = 0x100;
/// The process list at `gp + 0x2898` and the per-type object counts (a word per type).
const GP_PROCESS_LIST: u32 = 0x2898;
const TYPE_COUNTS: u32 = 0x0044_aff0;
/// The list's pointer to its bucket array; a bucket is 0x44 bytes: the flags word, then two
/// queues, each a sentinel node (previous at `+4`, next at `+8` of it) at `HEAD` of which the
/// queue's tail is `TAIL`, the sentinel's previous word.
const LIST_BUCKETS: u32 = 4;
const BUCKET_BYTES: u32 = 0x44;
const BUCKET_FLAGS: u32 = 0;
const HEAD0: u32 = 0x4;
const TAIL0: u32 = 0x8;
const HEAD1: u32 = 0x24;
const TAIL1: u32 = 0x28;
/// A list node's previous and next links (the entry's own `+4` and `+8`).
const NODE_PREV: u32 = 4;
const NODE_NEXT: u32 = 8;
/// The replay stream's `Read(this, dst, size)`: its slot in the stream's v-table.
const STREAM_READ: u32 = 0x10;

fn at(base: u32, off: u32) -> u32 {
    base.wrapping_add(off)
}

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// Call the guest function at `f` with the whole 64-bit registers `a0`..`a3`; its whole `v0`.
fn call64(c: &mut Cpu, f: u32, args: [u64; 4]) -> R<u64> {
    for (reg, v) in [A0, A1, A2, A3].into_iter().zip(args) {
        c.g[reg][0] = v;
    }
    call_ptr(c, f, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// The method at `slot` of the v-table the word at `obj + vtable_at` points to, called with
/// `this = obj + adjustment` and the rest of the arguments; its whole `v0`.
fn vcall(c: &mut Cpu, obj: u32, vtable_at: u32, slot: u32, rest: [u64; 3]) -> R<u64> {
    let vtable = rd32(c, at(obj, vtable_at));
    let adjust = c.lh(at(vtable, slot)) as u32;
    let method = rd32(c, at(vtable, slot + 4));
    call64(c, method, [sx(at(obj, adjust)), rest[0], rest[1], rest[2]])
}

// --- Process list. ---------------------------------------------------------------------------

/// `ProcessList_Add(list, entry, index)`: append `entry` to the end of the queue of bucket
/// `index` (the queue bit 0 of the bucket's flags picks): its previous link is the queue's tail,
/// the old tail's next link and its next link (the queue's sentinel) are set, and the entry
/// becomes the tail. The bucket array is read again at every step, after the stores before it.
pub fn process_list_add(c: &mut Cpu, list: u32, entry: u32, index: u32) {
    let offset = index.wrapping_mul(BUCKET_BYTES);
    let buckets = rd32(c, at(list, LIST_BUCKETS));
    let bucket = at(buckets, offset);
    let (head, tail) = if rd32(c, at(bucket, BUCKET_FLAGS)) & 1 == 0 {
        (HEAD0, TAIL0)
    } else {
        (HEAD1, TAIL1)
    };
    let last = rd32(c, at(bucket, tail));
    wr32(c, at(entry, NODE_PREV), last);
    let bucket = at(rd32(c, at(list, LIST_BUCKETS)), offset);
    let last = rd32(c, at(bucket, tail));
    wr32(c, at(last, NODE_NEXT), entry);
    let bucket = at(rd32(c, at(list, LIST_BUCKETS)), offset);
    wr32(c, at(entry, NODE_NEXT), at(bucket, head));
    let bucket = at(rd32(c, at(list, LIST_BUCKETS)), offset);
    wr32(c, at(bucket, tail), entry);
}

// --- Process constructors. -------------------------------------------------------------------

/// `GameProcess_ctor_2(this, a1)`: the v-table, then `this` into the process list's bucket `a1`;
/// returns `this`.
pub fn game_process_ctor_2(c: &mut Cpu, this: u64, a1: u64) -> R<u64> {
    wr32(c, at(this as u32, OBJ_VTABLE), GAME_PROCESS_VTABLE);
    let list = at(c.g[GP][0] as u32, GP_PROCESS_LIST);
    call64(c, PROCESS_LIST_ADD, [sx(list), this, a1, 0])?;
    Ok(this)
}

/// `TypedProcess_ctor_2(this, a1, stream)`: the game process's constructor, the v-table, the
/// process type (two bytes of a four-byte read) from the stream into `this + 0x10`, and the
/// count of that type incremented; returns `this`.
pub fn typed_process_ctor_2(c: &mut Cpu, this: u64, a1: u64, stream: u64) -> R<u64> {
    let this32 = this as u32;
    call64(c, GAME_PROCESS_CTOR_2, [this, a1, 0, 0])?;
    wr32(c, at(this32, OBJ_VTABLE), TYPED_PROCESS_VTABLE);
    let dst = sx(at(this32, STREAM_SPAN));
    c.lend_span(at(this32, STREAM_SPAN), 4, |c| {
        vcall(c, stream as u32, 0, STREAM_READ, [dst, 4, 0])
    })?;
    let kind = node_type(c, this32) as i32 as u32;
    let count = at(TYPE_COUNTS, kind << 2);
    let n = rd32(c, count).wrapping_add(1);
    wr32(c, count, n);
    Ok(this)
}

/// `WorldObj_ctor(this, a1, type, node)`: the sync process's constructor, the node reference and
/// the v-table, the instance link and, unless bit 8 of the node's flags (read after the link) is
/// set or the process type (the whole register) is 6, 0x10 or 0x16, the node becomes a focus
/// object; returns `this`.
pub fn world_obj_ctor(c: &mut Cpu, this: u64, a1: u64, kind: u64, node: u64) -> R<u64> {
    let this32 = this as u32;
    call64(c, SYNC_PROCESS_CTOR, [this, a1, kind, 0])?;
    adopt_node(c, this32);
    with_node(c, this32, |n| n.instance = node as u32);
    wr32(c, at(this32, OBJ_VTABLE), WORLD_OBJ_VTABLE);
    call64(c, WORLD_OBJ_LINK_INSTANCE, [this, node, 0, 0])?;
    let flags = rd32(c, at(node as u32, NODE_FLAGS));
    if flags & NODE_NO_FOCUS == 0 && !matches!(kind, 6 | 0x10 | 0x16) {
        call64(c, WORLD_ADD_FOCUS_OBJECT, [node, 0, 0, 0])?;
    }
    Ok(this)
}

// --- Process updates. ------------------------------------------------------------------------

/// `GameProcess_PostUpdate()`: nothing.
pub fn game_process_post_update() {}

/// `ModObj_v51(this)`: clear bit 0 of the object's flags (the bit `ModObj_ctor_2` sets).
pub fn mod_obj_v51(c: &mut Cpu, this: u32) {
    let flags = node_flags(c, this);
    set_node_flags(c, this, flags & !1);
}

// --- Adapters. -------------------------------------------------------------------------------

/// Finish a function that made calls: the whole 64-bit result and the caller's return address
/// back (nothing if a callee unwound).
fn done64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_typed_process_ctor_2(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = typed_process_ctor_2(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done64(c, ra, r);
}

fn a_game_process_ctor_2(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = game_process_ctor_2(c, arg64(c, 0), arg64(c, 1));
    done64(c, ra, r);
}

fn a_process_list_add(c: &mut Cpu) {
    process_list_add(c, arg(c, 0), arg(c, 1), arg(c, 2));
    ret(c);
}

fn a_world_obj_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_obj_ctor(c, arg64(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done64(c, ra, r);
}

fn a_game_process_post_update(c: &mut Cpu) {
    game_process_post_update();
    ret(c);
}

fn a_mod_obj_v51(c: &mut Cpu) {
    mod_obj_v51(c, arg(c, 0));
    ret(c);
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0035_4788, a_typed_process_ctor_2, "TypedProcess_ctor_2"),
    (0x0035_4688, a_game_process_ctor_2, "GameProcess_ctor_2"),
    (0x0035_4c08, a_process_list_add, "ProcessList_Add"),
    (0x0034_fb00, a_world_obj_ctor, "WorldObj_ctor"),
    (
        0x0036_0728,
        a_game_process_post_update,
        "GameProcess_PostUpdate",
    ),
    (0x0036_0dd8, a_mod_obj_v51, "ModObj_v51"),
];

// --- Tests. ----------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use std::cell::Cell;

    const SEEDS: u32 = 300;
    // The gate word of the fakes (the real bodies run when it is off) and its magic.
    const GATE: u32 = DATA + 0x8360;
    const MAGIC: u32 = 0x5e0a_0036;
    const STACK: u32 = crate::difftest::SP;
    // The call counter, the call index the fakes unwind at (none: all ones), the mask of fakes
    // that run the real body instead (bit = their tag), the word the stream's `Read` writes, the
    // node flags word `WorldObj_LinkInstance` leaves in the node, the count of focus calls, the
    // process type of the fixture (whole), the scripted answers (8 whole registers), the word the
    // wrappers store the outcome in, and the journal: one 0x40-byte slot per fake call (a tag and
    // the whole registers the callee reads at +0x08).
    const COUNTER: u32 = DATA + 0x6_2000;
    const UNWIND_AT: u32 = DATA + 0x6_2004;
    const REAL: u32 = DATA + 0x6_2008;
    const READ_WORD: u32 = DATA + 0x6_200c;
    const FLAGS_WORD: u32 = DATA + 0x6_2010;
    const FOCUS_CALLS: u32 = DATA + 0x6_2014;
    const KIND: u32 = DATA + 0x6_2018;
    const SCRIPT: u32 = DATA + 0x6_2040;
    const RESULT: u32 = DATA + 0x6_2200;
    const JOURNAL: u32 = DATA + 0x6_2400;
    // Fixture data (all 16-aligned): the stream's v-table and the stream, the process under
    // test, the node, a process list, its eight buckets (the list's bucket pointer is the third,
    // so the indexes -2..=5 are valid) and four list nodes, and a pool of pointers into itself
    // for the aliasing fixtures (every word of it is a pointer into its middle third, a third of
    // them with bit 0 set).
    const STREAM_VT: u32 = DATA + 0x6_3000;
    const STREAM: u32 = DATA + 0x6_3100;
    const THIS: u32 = DATA + 0x6_3400;
    const NODE: u32 = DATA + 0x6_3600;
    const LIST: u32 = DATA + 0x6_3800;
    const BUCKETS: u32 = DATA + 0x6_4000;
    const BASE: u32 = BUCKETS + 2 * BUCKET_BYTES;
    const NODES: [u32; 4] = [
        DATA + 0x6_4400,
        DATA + 0x6_4410,
        DATA + 0x6_4420,
        DATA + 0x6_4430,
    ];
    const POOL: u32 = DATA + 0x6_5000;
    // The real replay `Read` the fixture's v-table points at (the module doc has its registers).
    const REPLAY_READ: u32 = 0x0026_ea20;
    // The fakes that can run their real body: `GameProcess_ctor_2` (tag 1) and `ProcessList_Add`
    // (tag 3).
    const REAL_GAME_CTOR: u32 = 1 << 1;
    const REAL_LIST_ADD: u32 = 1 << 3;
    // The `this` adjustments the fixture's v-table entry takes, as halfwords.
    const ADJUSTMENTS: [u32; 6] = [0, 4, 0x10, 0xfff8, 0x7ffc, 0x8000];
    // Answers whose whole register matters: low word zero with the upper word set, all ones,
    // negative words, a pointer.
    const WIDE: [u64; 8] = [
        0,
        1,
        0x1_0000_0000,
        0xffff_ffff_0000_0000,
        !0,
        0x8000_0000,
        0xffff_ffff_8000_0000,
        0x1234_5678_9abc_def0,
    ];
    // The list indexes (low words): the buckets 0..=3, -1 and -2, and indexes whose product with
    // 0x44 wraps the 32 bits (0x4000_0000 * 0x44 is a multiple of 2^32) to the same buckets.
    const INDEXES: [u32; 10] = [
        0,
        1,
        2,
        3,
        0xffff_ffff,
        0xffff_fffe,
        0x4000_0001,
        0x8000_0002,
        0xc000_0003,
        0x4000_0000,
    ];
    // The process types (whole registers): the three the constructor does not register, their
    // neighbours, and registers whose low word is one of the three with other upper bits.
    const KINDS: [u64; 15] = [
        6,
        0x10,
        0x16,
        0,
        1,
        5,
        7,
        0xf,
        0x11,
        0x15,
        0x17,
        0x1_0000_0006,
        0x1_0000_0010,
        0xffff_ffff_0000_0016,
        0xffff_ffff_ffff_fff6,
    ];
    // The node flags (bit 8 clear and set, other bits, the high bit).
    const NODE_FLAG_WORDS: [u32; 8] = [
        0,
        0x100,
        0xff,
        0x1ff,
        0x8000_0100,
        0xffff_feff,
        0x200,
        0xffff_ffff,
    ];
    // The process type halfwords the stream writes (with a random upper half): small, near the
    // sign bit, negative.
    const TYPE_HALVES: [u32; 10] = [
        0, 1, 5, 0x7fff, 0x8000, 0xffff, 0xfffe, 0x4000, 0xc000, 0xff,
    ];
    // The counts the table holds before the increment.
    const COUNT_WORDS: [u32; 5] = [0, 1, 0xffff_ffff, 0x7fff_ffff, 0x8000_0000];

    // What the fixtures reached on this test thread (a set of bits).
    thread_local! {
        static REACHED: Cell<u32> = const { Cell::new(0) };
    }

    fn reached(bit: u32) {
        REACHED.with(|r| r.set(r.get() | bit));
    }

    fn reached_all() -> u32 {
        REACHED.with(|r| r.get())
    }

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    fn pick(r: &mut Rng, of: &[u32]) -> u32 {
        of[r.next_u32() as usize % of.len()]
    }

    fn pick64(r: &mut Rng, of: &[u64]) -> u64 {
        of[r.next_u32() as usize % of.len()]
    }

    fn word64(r: &mut Rng) -> u64 {
        ((r.next_u32() as u64) << 32) | r.next_u32() as u64
    }

    // An argument register for the low word `v`: sign-extended, one time in four with a random
    // upper half (the bodies use the low word of a pointer argument or hand it on whole).
    fn junk(r: &mut Rng, v: u32) -> u64 {
        match r.next_u32() % 4 {
            0 => ((r.next_u32() as u64) << 32) | v as u64,
            _ => sx(v),
        }
    }

    // The integer argument registers `a0`.., whole 64-bit.
    fn args64(c: &mut Cpu, a: &[u64]) {
        for (i, v) in a.iter().enumerate() {
            c.g[[A0, A1, A2, A3][i]][0] = *v;
        }
    }

    // --- The fake callees. -----------------------------------------------------------------------

    // A whole register for the journal. The bodies pass buffers of their own frames, which sit
    // at other stack addresses in the old and the typed body: a low word in the stack window is
    // logged as 1 (the upper half is kept).
    fn win(v: u64) -> u64 {
        if (STACK - 0x1000..STACK).contains(&(v as u32)) {
            (v & !0xffff_ffff) | 1
        } else {
            v
        }
    }

    // Open the journal slot of this call (the tag and the registers the callee reads); the call
    // number.
    fn journal(c: &mut Cpu, tag: u64, regs: &[usize]) -> u32 {
        let n = c.bus.read32(COUNTER);
        put32(c, COUNTER, n + 1);
        let slot = JOURNAL + 0x40 * (n % 32);
        put64(c, slot, tag);
        for (i, r) in regs.iter().enumerate() {
            let v = c.g[*r][0];
            put64(c, slot + 8 + 8 * i as u32, win(v));
        }
        n
    }

    // Answer call `n` with the next scripted whole `v0`; return, or unwind when it is the call
    // the fixture picked.
    fn finish(c: &mut Cpu, n: u32) {
        c.g[V0][0] = c.bus.read64(SCRIPT + 8 * (n % 8));
        c.pc = if n == c.bus.read32(UNWIND_AT) {
            0xdead_0000 | (n << 4)
        } else {
            c.g[RA][0] as u32
        };
    }

    fn effect_none(_: &mut Cpu, _: u32) {}

    // `GameProcess_ctor_2`: junk where the typed constructor stores afterwards (the v-table) or
    // reads after the stream wrote (the process type): the stores and the read must follow the
    // calls.
    fn effect_game_ctor(c: &mut Cpu, n: u32) {
        let this = c.g[A0][0] as u32;
        put32(c, at(this, OBJ_VTABLE), 0x1111_1100 | n);
        put32(c, at(this, PROCESS_TYPE), 0x7777_7700 | n);
    }

    // `SyncProcess_ctor`: junk in the v-table and the node reference, which `WorldObj_ctor`
    // stores after it.
    fn effect_sync_ctor(c: &mut Cpu, n: u32) {
        let this = c.g[A0][0] as u32;
        put32(c, at(this, OBJ_VTABLE), 0x2222_2200 | n);
        put32(c, at(this, WORLD_NODE_REF), 0x3333_3300 | n);
    }

    // `WorldObj_LinkInstance`: its real effect (`this` into `node + 0xc`) and the node's flags
    // word as the fixture wants it afterwards: the flags must be read after the call.
    fn effect_link(c: &mut Cpu, _: u32) {
        let (this, node) = (c.g[A0][0] as u32, c.g[A1][0] as u32);
        put32(c, at(node, 0xc), this);
        let flags = c.bus.read32(FLAGS_WORD);
        put32(c, at(node, NODE_FLAGS), flags);
    }

    // `World_AddFocusObject`: counts the call.
    fn effect_focus(c: &mut Cpu, _: u32) {
        let n = c.bus.read32(FOCUS_CALLS);
        put32(c, FOCUS_CALLS, n + 1);
    }

    // The stream's `Read(this, dst, size)`: the fixture's word at `dst` (all the typed bodies
    // here read four bytes).
    fn effect_read(c: &mut Cpu, _: u32) {
        let dst = c.g[A1][0] as u32;
        let word = c.bus.read32(READ_WORD);
        put32(c, dst, word);
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident $tag:literal [$($reg:expr),*] $effect:expr;)*) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC || c.bus.read32(REAL) & (1 << $tag) != 0 {
                        return fall_back(c, prev_cell($name), ssx3_ee::$shard::$gen);
                    }
                    let n = journal(c, $tag, &[$($reg),*]);
                    let effect: fn(&mut Cpu, u32) = $effect;
                    effect(c, n);
                    finish(c, n);
                }
            )*

            // Hook the fakes into the override slots (once per process) and open the gate for
            // this machine.
            fn arm(c: &mut Cpu) {
                $(hook(std::ptr::addr_of_mut!(ssx3_ee::$shard::$slot), $name, prev_cell($name));)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_game_process_ctor_2 s11 OVERRIDE_00354688 f_00354688__generated 1 [A0, A1] effect_game_ctor;
        fake_sync_process_ctor s11 OVERRIDE_00354850 f_00354850__generated 2 [A0, A1, A2] effect_sync_ctor;
        fake_process_list_add s11 OVERRIDE_00354C08 f_00354c08__generated 3 [A0, A1, A2] effect_none;
        fake_link_instance s11 OVERRIDE_0034FC78 f_0034fc78__generated 4 [A0, A1] effect_link;
        fake_add_focus_object s09 OVERRIDE_002D1BF0 f_002d1bf0__generated 5 [A0] effect_focus;
        fake_replay_read s07 OVERRIDE_0026EA20 f_0026ea20__generated 6 [A0, A1, A2] effect_read;
    }

    // --- The machine. ----------------------------------------------------------------------------

    // The world the bodies run in: the scripted answers (whole registers), the stream with its
    // v-table (the real `Read` at a random adjustment), the stack window zeroed; on one seed in
    // seven the call numbered `(seed / 7) % calls` unwinds (`calls`: the most fake calls the
    // function makes; none if zero); `real`: the mask of fakes that run their real body.
    fn world(c: &mut Cpu, r: &mut Rng, seed: u32, calls: u32, real: u32) {
        put32(c, COUNTER, 0);
        put32(c, REAL, real);
        put32(c, FOCUS_CALLS, 0);
        let unwind = if calls > 0 && seed % 7 == 6 {
            (seed / 7) % calls
        } else {
            !0
        };
        put32(c, UNWIND_AT, unwind);
        for k in 0..8 {
            let v = pick64(r, &WIDE);
            put64(c, SCRIPT + 8 * k, v);
        }
        fill(c, r, STREAM_VT, 0x10);
        let adjustment = pick(r, &ADJUSTMENTS);
        let padding = r.next_u32() << 16;
        put32(c, STREAM_VT + STREAM_READ, adjustment | padding);
        put32(c, STREAM_VT + STREAM_READ + 4, REPLAY_READ);
        fill(c, r, STREAM, 0x10);
        put32(c, STREAM, STREAM_VT);
        for off in (0..0x400).step_by(4) {
            put32(c, STACK - 0x400 + off, 0);
        }
    }

    // A scrambled machine at `entry`, the fakes armed, the world set up, then `fix`.
    fn run(
        old: fn(&mut Cpu),
        typed: fn(&mut Cpu),
        entry: u32,
        calls: u32,
        real: u32,
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        fakes::boundary_mapped(
            old,
            typed,
            SEEDS,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
                c.pc = entry;
                arm(c);
                world(c, &mut r, seed, calls, real);
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // Store the outcome the oracle compares (it compares RAM, not registers): where the function
    // went and, once it returned, the stack and return registers and (for the functions with a
    // result) the whole `v0`.
    fn outcome(c: &mut Cpu, ra: u32, whole_v0: bool) {
        let (v0, pc, sp, ra_now) = (c.g[V0][0], c.pc, c.g[SP][0], c.g[RA][0]);
        put64(c, RESULT + 8, pc as u64);
        if pc == ra {
            put64(c, RESULT + 0x10, sp);
            put64(c, RESULT + 0x18, ra_now);
            if whole_v0 {
                put64(c, RESULT, v0);
            }
        }
    }

    macro_rules! wrapped {
        ($name:ident, $f:expr, $whole_v0:expr) => {
            fn $name(c: &mut Cpu) {
                let ra = c.g[RA][0] as u32;
                ($f)(c);
                outcome(c, ra, $whole_v0);
            }
        };
    }

    // The leaf functions that touch no register: the outcome and the callee-saved registers
    // (the old `jr ra` and the typed no-op both leave them as they were).
    macro_rules! wrapped_leaf {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                let ra = c.g[RA][0] as u32;
                ($f)(c);
                outcome(c, ra, false);
                for (i, reg) in [S0, S1, S2, S3, S4, S5, S6, S7, GP, FP]
                    .into_iter()
                    .enumerate()
                {
                    let v = c.g[reg][0];
                    put64(c, RESULT + 0x20 + 8 * i as u32, v);
                }
            }
        };
    }

    // What `WorldObj_ctor` did, from the outcome: the node became a focus object, was kept from it
    // by the flag or by one of the three process types, or the run unwound.
    const FOCUS: u32 = 1;
    const BY_FLAG: u32 = 2;
    const BY_KIND6: u32 = 4;
    const BY_KIND10: u32 = 8;
    const BY_KIND16: u32 = 16;
    const UNWOUND: u32 = 32;
    const OTHER: u32 = 64;

    fn reached_world(c: &mut Cpu, ra: u32) {
        if c.pc != ra {
            return reached(UNWOUND);
        }
        let flags = c.bus.read32(NODE + NODE_FLAGS);
        let kind = c.bus.read64(KIND);
        let focus = c.bus.read32(FOCUS_CALLS) != 0;
        reached(match (flags & NODE_NO_FOCUS != 0, kind, focus) {
            (_, _, true) => FOCUS,
            (true, _, false) => BY_FLAG,
            (false, 6, false) => BY_KIND6,
            (false, 0x10, false) => BY_KIND10,
            (false, 0x16, false) => BY_KIND16,
            _ => OTHER,
        });
    }

    macro_rules! wrapped_world {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                let ra = c.g[RA][0] as u32;
                ($f)(c);
                outcome(c, ra, true);
                reached_world(c, ra);
            }
        };
    }

    // --- The list fixtures. ----------------------------------------------------------------------

    // A process list at `list` and its eight buckets: random words, the bucket pointer at the
    // third bucket, each queue's tail the queue's sentinel or one of four list nodes.
    fn list_state(c: &mut Cpu, r: &mut Rng, list: u32) {
        fill(c, r, list, 4);
        put32(c, at(list, LIST_BUCKETS), BASE);
        fill(c, r, BUCKETS, 8 * BUCKET_BYTES / 4);
        fill(c, r, NODES[0], 0x10);
        for k in 0..8 {
            let bucket = BUCKETS + BUCKET_BYTES * k;
            for (head, tail) in [(HEAD0, TAIL0), (HEAD1, TAIL1)] {
                let sentinel = bucket + head;
                let last = pick(
                    r,
                    &[sentinel, sentinel, NODES[0], NODES[1], NODES[2], NODES[3]],
                );
                put32(c, bucket + tail, last);
            }
        }
    }

    // The pool: 0x600 bytes of pointers into `POOL + 0x100..POOL + 0x300`, a third of them odd
    // (the flags words read from it then pick the second queue; every word read from the pool is
    // again a pointer into it, whatever the entry or the list overlaps).
    fn pool_state(c: &mut Cpu, r: &mut Rng) {
        for k in 0..0x180 {
            let p = POOL + 0x100 + 4 * (r.next_u32() % 0x80);
            let word = if r.next_u32() % 3 == 0 { p | 1 } else { p };
            put32(c, POOL + 4 * k, word);
        }
    }

    // --- ProcessList_Add. ------------------------------------------------------------------------

    wrapped!(old_list_add, ssx3_ee::s11::f_00354c08__generated, false);
    wrapped!(typed_list_add, a_process_list_add, false);

    const FLAG0: u32 = 1;
    const FLAG1: u32 = 2;
    const ALIAS: u32 = 4;

    // Branches: the bucket's flag bit 0 clear (the first queue: sentinel `+4`, tail `+8`) and set
    // (the second: `+0x24`, `+0x28`); the ten indexes (buckets 0..=3, -1, -2, and the products
    // that wrap the 32 bits), passed with a random upper half one seed in four; the tail the
    // queue's sentinel or a list node; a list state with clean words (even seeds: the entry is
    // the object or one of the four nodes, which can be the tail itself) and one where list,
    // buckets and entry are all pointers into the pool (odd seeds: the entry is the list or the
    // word before it on one seed in five, so its link stores overwrite the list's bucket pointer
    // and the next step must read the new value: the stores' order and the re-reads are the
    // old body's); the list read at `+4` four times.
    #[test]
    fn process_list_add_boundary() {
        REACHED.with(|r| r.set(0));
        run(
            old_list_add,
            typed_list_add,
            0x0035_4c08,
            0,
            0,
            &|c, r, seed| {
                let index = INDEXES[(seed / 2) as usize % INDEXES.len()];
                fill(c, r, THIS, 0x10);
                let (list, entry) = if seed % 2 == 0 {
                    list_state(c, r, LIST);
                    let nodes = [THIS + 0x20, NODES[0], NODES[1], NODES[2], NODES[3]];
                    (LIST, pick(r, &nodes))
                } else {
                    pool_state(c, r);
                    let list = POOL + 0x100 + 4 * (r.next_u32() % 0x70);
                    let entry = list.wrapping_add(4 * (r.next_u32() % 10)).wrapping_sub(12);
                    (list, entry)
                };
                let buckets = c.bus.read32(at(list, LIST_BUCKETS));
                let flags = c.bus.read32(at(buckets, index.wrapping_mul(BUCKET_BYTES)));
                reached(if flags & 1 == 0 { FLAG0 } else { FLAG1 });
                if entry == list || entry == list.wrapping_sub(4) {
                    reached(ALIAS);
                }
                args64(c, &[junk(r, list), junk(r, entry), junk(r, index)]);
            },
        );
        assert_eq!(
            reached_all(),
            FLAG0 | FLAG1 | ALIAS,
            "fixtures reached {:#x}",
            reached_all()
        );
    }

    // --- GameProcess_ctor_2. ---------------------------------------------------------------------

    wrapped!(old_game_ctor, ssx3_ee::s11::f_00354688__generated, true);
    wrapped!(typed_game_ctor, a_game_process_ctor_2, true);

    // Branches: the v-table store; the list `gp + 0x2898` (gp at its real value or, one seed in
    // two, another with a random upper half: the typed body reads the register) with `this`
    // and `a1` whole (`a1` a wide random value, junk upper halves included) handed to
    // `ProcessList_Add` as `(list, this, a1)`; `this` whole as the result; one seed in seven
    // unwinds in the call.
    #[test]
    fn game_process_ctor_2_boundary() {
        run(
            old_game_ctor,
            typed_game_ctor,
            0x0035_4688,
            1,
            0,
            &|c, r, seed| {
                fill(c, r, THIS, 0x10);
                if seed % 2 == 1 {
                    let gp = GAME_GP + 0x10 * (r.next_u32() % 8);
                    c.g[GP][0] = junk(r, gp);
                }
                let (this, a1) = (junk(r, THIS), word64(r));
                args64(c, &[this, a1]);
            },
        );
    }

    // The same with the real `ProcessList_Add` and a real list at `gp + 0x2898`: the links of
    // `this` and of the old tail, the new tail, the buckets of every index.
    #[test]
    fn game_process_ctor_2_real_list_boundary() {
        run(
            old_game_ctor,
            typed_game_ctor,
            0x0035_4688,
            0,
            REAL_LIST_ADD,
            &|c, r, seed| {
                list_state(c, r, GAME_GP + GP_PROCESS_LIST);
                fill(c, r, THIS, 0x10);
                let index = INDEXES[seed as usize % INDEXES.len()];
                let (this, a1) = (junk(r, THIS), junk(r, index));
                args64(c, &[this, a1]);
            },
        );
    }

    // --- TypedProcess_ctor_2. --------------------------------------------------------------------

    wrapped!(old_typed_ctor, ssx3_ee::s11::f_00354788__generated, true);
    wrapped!(typed_typed_ctor, a_typed_process_ctor_2, true);

    // The process type and its count for `seed`: the type's halfword (with a random upper half),
    // the count word of its entry in the table of types.
    fn type_fixture(c: &mut Cpu, r: &mut Rng, seed: u32) {
        let half = TYPE_HALVES[seed as usize % TYPE_HALVES.len()];
        let word = (r.next_u32() & 0xffff_0000) | half;
        put32(c, READ_WORD, word);
        let entry = at(TYPE_COUNTS, ((half as u16 as i16 as i32) << 2) as u32);
        let count = match r.next_u32() % 6 {
            5 => r.next_u32(),
            k => COUNT_WORDS[k as usize % COUNT_WORDS.len()],
        };
        put32(c, entry, count);
    }

    // Branches: the game process constructor with `this` and `a1` whole (the stream not passed:
    // it is not read); the v-table store after it (its fake leaves junk); the read of four bytes
    // into `this + 0x10` through the stream's v-table (the six adjustments of the halfword, a
    // random upper half of the stream pointer on one seed in four), the process type read after
    // it (a fake junk word is there before): ten halfwords (0, 1, 5, small, the sign bit, negative)
    // sign-extended, shifted by two and added to the table's address, the count (0, 1, all
    // ones, the largest signed, the sign bit, random) incremented; `this` whole as the result;
    // one seed in seven unwinds at one of the two calls.
    #[test]
    fn typed_process_ctor_2_boundary() {
        run(
            old_typed_ctor,
            typed_typed_ctor,
            0x0035_4788,
            2,
            0,
            &|c, r, seed| {
                fill(c, r, THIS, 0x10);
                type_fixture(c, r, seed);
                let (this, a1, stream) = (junk(r, THIS), word64(r), junk(r, STREAM));
                args64(c, &[this, a1, stream]);
            },
        );
    }

    // The same with the real `GameProcess_ctor_2` and `ProcessList_Add` over a real list: the
    // links of `this` and the neighbours, the v-table words of both constructors.
    #[test]
    fn typed_process_ctor_2_real_chain_boundary() {
        run(
            old_typed_ctor,
            typed_typed_ctor,
            0x0035_4788,
            1,
            REAL_GAME_CTOR | REAL_LIST_ADD,
            &|c, r, seed| {
                list_state(c, r, GAME_GP + GP_PROCESS_LIST);
                fill(c, r, THIS, 0x10);
                type_fixture(c, r, seed);
                let index = INDEXES[seed as usize % INDEXES.len()];
                let (this, a1, stream) = (junk(r, THIS), junk(r, index), junk(r, STREAM));
                args64(c, &[this, a1, stream]);
            },
        );
    }

    // --- WorldObj_ctor. --------------------------------------------------------------------------

    wrapped_world!(old_world_ctor, ssx3_ee::s11::f_0034fb00__generated);
    wrapped_world!(typed_world_ctor, a_world_obj_ctor);

    // Branches: the sync process's constructor with `this`, `a1` and the type whole (a3, the
    // node, is not read by it; t0..t3 are unused: the machine's are random); its junk in the
    // v-table and node reference overwritten after it (the node's low word, the v-table 0x491c80);
    // the instance link with `this` and the node whole (its real effect, then the flags word the
    // fixture wants: read after the call); the flags with bit 8 clear and set, the type (fifteen
    // whole registers: 6, 0x10 and 0x16 keep the node from the focus call, their neighbours and
    // the registers with the same low word and other upper bits do not) and the focus call with
    // the node whole; `this` whole as the result; one seed in seven unwinds at one of the three
    // calls. The fixture reaches every outcome (asserted).
    #[test]
    fn world_obj_ctor_boundary() {
        REACHED.with(|r| r.set(0));
        run(
            old_world_ctor,
            typed_world_ctor,
            0x0034_fb00,
            3,
            0,
            &|c, r, seed| {
                fill(c, r, THIS, 0x10);
                fill(c, r, NODE, 0x10);
                let kind = KINDS[seed as usize % KINDS.len()];
                let flags = NODE_FLAG_WORDS[(seed / 15) as usize % NODE_FLAG_WORDS.len()];
                put64(c, KIND, kind);
                put32(c, FLAGS_WORD, flags);
                let (this, a1, node) = (junk(r, THIS), word64(r), junk(r, NODE));
                args64(c, &[this, a1, kind, node]);
            },
        );
        let got = reached_all();
        assert!(
            got & OTHER == 0
                && got & (FOCUS | BY_FLAG | BY_KIND6 | BY_KIND10 | BY_KIND16 | UNWOUND)
                    == FOCUS | BY_FLAG | BY_KIND6 | BY_KIND10 | BY_KIND16 | UNWOUND,
            "fixtures reached {got:#x}"
        );
    }

    // --- GameProcess_PostUpdate. -----------------------------------------------------------------

    wrapped_leaf!(old_post_update, ssx3_ee::s12::f_00360728__generated);
    wrapped_leaf!(typed_post_update, a_game_process_post_update);

    // The old body is a `jr ra`: the return and the callee-saved registers as they were, on
    // scrambled machines.
    #[test]
    fn game_process_post_update_boundary() {
        run(
            old_post_update,
            typed_post_update,
            0x0036_0728,
            0,
            0,
            &|_, _, _| {},
        );
    }

    // --- ModObj_v51. -----------------------------------------------------------------------------

    wrapped_leaf!(old_v51, ssx3_ee::s12::f_00360dd8__generated);
    wrapped_leaf!(typed_v51, a_mod_obj_v51);

    // Branches: the flags halfword at `+0x12` with bit 0 clear and set (and other bits, all
    // ones, the sign bit, a random halfword): bit 0 cleared and nothing else (the neighbouring
    // halfwords unchanged); `this` with a random upper half on one seed in four.
    #[test]
    fn mod_obj_v51_boundary() {
        run(old_v51, typed_v51, 0x0036_0dd8, 0, 0, &|c, r, seed| {
            fill(c, r, THIS, 0x10);
            let random = r.next_u32();
            let flags = [0, 1, 0xffff, 0xfffe, 0x8001, 0x100, 0x7ffe, random][seed as usize % 8];
            c.bus.write16(THIS + OBJ_FLAGS, flags as u16);
            args64(c, &[junk(r, THIS)]);
        });
    }
}
