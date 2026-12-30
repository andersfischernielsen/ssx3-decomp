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
//! the replay stream writes, or the constructor's argument) at `+0x10`, the flags halfword at
//! `+0x12`, the world object's node reference at `+0x18`, and the per-type object counts at
//! 0x44aff0. The list links (`+4` `Next`, `+8` `Prev`) are typed (`obj_node::NodeLinks`, adopted
//! by `ProcessList_Add`), and so is the list (`gp + 0x2898`, a `BucketMan`: its bucket array at
//! `+4`) with its 0x44-byte buckets (`Bucket`: bit 0 of the flags picks the queue; each queue a
//! sentinel, `Head` at `+4` and `AddHead` at `+0x24`, whose `Next` word holds the queue's tail).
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
//! re-reads the bucket array pointer (`list + 4`) and the queue's tail where the old body does.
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

use crate::abi::ret;
use crate::call::Unwound;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_base::obj_node::{
    BUCKET_ADD_HEAD, BUCKET_HEAD, adopt_links, adopt_node, bucket_addr, bucket_flags, node_flags,
    node_next, node_type, read_bucket_man, set_node_flags, set_node_next, set_node_prev, with_node,
};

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
/// The process list at `gp + 0x2898` (`gBucketMan`) and the per-type object counts (a word per
/// type).
const GP_PROCESS_LIST: u32 = 0x2898;
const TYPE_COUNTS: u32 = 0x0044_aff0;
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
    Ok(icall(c, f, &Args::whole(&args))?.v0)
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
/// `index` (bit 0 of the bucket's flags picks it: `Head`, or `AddHead` for a sorting bucket). The
/// queue's sentinel keeps the queue's tail in its `Next` word: the entry's `Next` becomes the old
/// tail, the old tail's `Prev` the entry, the entry's `Prev` the sentinel, and the sentinel's
/// `Next` the entry. Adopts the entry's links (`NodeLinks`) first: every node joins a bucket here.
/// The bucket array pointer is read again at every step, after the stores before it.
pub fn process_list_add(c: &mut Cpu, list: u32, entry: u32, index: u32) {
    adopt_links(c, entry);
    let bucket = |c: &mut Cpu| bucket_addr(read_bucket_man(c, list, |m| m.buckets), index);
    let first = bucket(c);
    let head = if bucket_flags(c, first) & 1 == 0 {
        BUCKET_HEAD
    } else {
        BUCKET_ADD_HEAD
    };
    let last = node_next(c, at(first, head));
    set_node_next(c, entry, last);
    let sentinel = at(bucket(c), head);
    let last = node_next(c, sentinel);
    set_node_prev(c, last, entry);
    let sentinel = at(bucket(c), head);
    set_node_prev(c, entry, sentinel);
    let sentinel = at(bucket(c), head);
    set_node_next(c, sentinel, entry);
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
    adapt(c, e_typed_process_ctor_2)
}

fn e_typed_process_ctor_2(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(typed_process_ctor_2(c, a.d(0), a.d(1), a.d(2))?))
}

fn a_game_process_ctor_2(c: &mut Cpu) {
    adapt(c, e_game_process_ctor_2)
}

fn e_game_process_ctor_2(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(game_process_ctor_2(c, a.d(0), a.d(1))?))
}

fn a_process_list_add(c: &mut Cpu) {
    adapt(c, e_process_list_add)
}

fn e_process_list_add(c: &mut Cpu, a: &Args) -> Done {
    process_list_add(c, a.w(0), a.w(1), a.w(2));
    Ok(Out::VOID)
}

fn a_world_obj_ctor(c: &mut Cpu) {
    adapt(c, e_world_obj_ctor)
}

fn e_world_obj_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(world_obj_ctor(c, a.d(0), a.d(1), a.d(2), a.d(3))?))
}

fn a_game_process_post_update(c: &mut Cpu) {
    game_process_post_update();
    ret(c);
}

fn a_mod_obj_v51(c: &mut Cpu) {
    adapt(c, e_mod_obj_v51)
}

fn e_mod_obj_v51(c: &mut Cpu, a: &Args) -> Done {
    mod_obj_v51(c, a.w(0));
    Ok(Out::VOID)
}

/// WorldObj_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_world_obj_ctor(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0034fb00;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_world_obj_ctor)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
            ssx3_ee_rt::cpu::sx(x3),
            0,
            0,
            0,
            0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = world_obj_ctor(
            c,
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
            ssx3_ee_rt::cpu::sx(x3),
        );
        done64(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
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
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, adopt_stale, fill};
    use ssx3_game_base::obj_node::{BUCKET_SENTINELS, BUCKET_SIZE, Bucket, BucketMan, NodeLinks};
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
    // so the indexes -2..=5 are valid) and four list nodes.
    const STREAM_VT: u32 = DATA + 0x6_3000;
    const STREAM: u32 = DATA + 0x6_3100;
    const THIS: u32 = DATA + 0x6_3400;
    const NODE: u32 = DATA + 0x6_3600;
    const LIST: u32 = DATA + 0x6_3800;
    const BUCKETS: u32 = DATA + 0x6_4000;
    const BASE: u32 = BUCKETS + 2 * BUCKET_SIZE;
    const NODES: [u32; 4] = [
        DATA + 0x6_4400,
        DATA + 0x6_4410,
        DATA + 0x6_4420,
        DATA + 0x6_4430,
    ];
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
                        return fall_back(c);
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
                $(hook(ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)), $name);)*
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
        typed: fn(&mut Cpu),
        entry: u32,
        calls: u32,
        real: u32,
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        fakes::boundary_mapped(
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

    // The raw offsets the fixtures write: `BucketMan::buckets`, and the word of each queue
    // sentinel (`Head`, `AddHead`) that holds the queue's tail (its `NodeLinks::next`).
    const MAN_BUCKETS: u32 = 4;
    const QUEUES: [u32; 2] = [BUCKET_HEAD, BUCKET_ADD_HEAD];
    const SENTINEL_NEXT: u32 = 4;

    // A process list at `list` and its eight buckets: random words, the bucket pointer at the
    // third bucket, each queue's tail the queue's sentinel or one of four list nodes.
    fn list_state(c: &mut Cpu, r: &mut Rng, list: u32) {
        fill(c, r, list, 4);
        put32(c, at(list, MAN_BUCKETS), BASE);
        fill(c, r, BUCKETS, 8 * BUCKET_SIZE / 4);
        fill(c, r, NODES[0], 0x10);
        for k in 0..8 {
            let bucket = BUCKETS + BUCKET_SIZE * k;
            for head in QUEUES {
                let sentinel = bucket + head;
                let last = pick(
                    r,
                    &[sentinel, sentinel, NODES[0], NODES[1], NODES[2], NODES[3]],
                );
                put32(c, sentinel + SENTINEL_NEXT, last);
            }
        }
    }

    // The typed list: the list (`BucketMan`), the eight buckets (flags and the four sentinels)
    // and the four list nodes' links live over stale guest words. After every raw write of the
    // fixture. The entry is adopted by `ProcessList_Add` itself.
    fn adopt_list(c: &mut Cpu, list: u32) {
        adopt_stale::<BucketMan>(c, list);
        for k in 0..8 {
            let bucket = BUCKETS + BUCKET_SIZE * k;
            adopt_stale::<Bucket>(c, bucket);
            for s in BUCKET_SENTINELS {
                adopt_stale::<NodeLinks>(c, bucket + s);
            }
        }
        for node in NODES {
            adopt_stale::<NodeLinks>(c, node);
        }
    }

    // --- ProcessList_Add. ------------------------------------------------------------------------

    wrapped!(typed_list_add, a_process_list_add, false);

    const FLAG0: u32 = 1;
    const FLAG1: u32 = 2;

    // Branches: the bucket's flag bit 0 clear (the first queue: sentinel `+4`, tail `+8`) and set
    // (the second: `+0x24`, `+0x28`); the ten indexes (buckets 0..=3, -1, -2, and the products
    // that wrap the 32 bits), passed with a random upper half one seed in four; the tail the
    // queue's sentinel or a list node; the entry the object or one of the four nodes, which can
    // be the tail itself; the list read at `+4` four times. Odd seeds run over the typed list
    // (the entry's links are adopted by the function on every seed). The old shapes where the
    // entry overlapped the list's own words are gone: a typed link and a guest word cannot
    // overlap, and the game never links a node over its list.
    #[test]
    fn process_list_add_boundary() {
        REACHED.with(|r| r.set(0));
        run(typed_list_add, 0x0035_4c08, 0, 0, &|c, r, seed| {
            let index = INDEXES[(seed / 2) as usize % INDEXES.len()];
            fill(c, r, THIS, 0x10);
            list_state(c, r, LIST);
            let nodes = [THIS + 0x20, NODES[0], NODES[1], NODES[2], NODES[3]];
            let entry = pick(r, &nodes);
            let buckets = c.bus.read32(at(LIST, MAN_BUCKETS));
            let flags = c.bus.read32(at(buckets, index.wrapping_mul(BUCKET_SIZE)));
            reached(if flags & 1 == 0 { FLAG0 } else { FLAG1 });
            args64(c, &[junk(r, LIST), junk(r, entry), junk(r, index)]);
            if seed % 2 == 1 {
                adopt_list(c, LIST);
            }
        });
        assert_eq!(
            reached_all(),
            FLAG0 | FLAG1,
            "fixtures reached {:#x}",
            reached_all()
        );
    }

    // --- GameProcess_ctor_2. ---------------------------------------------------------------------

    wrapped!(typed_game_ctor, a_game_process_ctor_2, true);

    // Branches: the v-table store; the list `gp + 0x2898` (gp at its real value or, one seed in
    // two, another with a random upper half: the typed body reads the register) with `this`
    // and `a1` whole (`a1` a wide random value, junk upper halves included) handed to
    // `ProcessList_Add` as `(list, this, a1)`; `this` whole as the result; one seed in seven
    // unwinds in the call.
    #[test]
    fn game_process_ctor_2_boundary() {
        run(typed_game_ctor, 0x0035_4688, 1, 0, &|c, r, seed| {
            fill(c, r, THIS, 0x10);
            if seed % 2 == 1 {
                let gp = GAME_GP + 0x10 * (r.next_u32() % 8);
                c.g[GP][0] = junk(r, gp);
            }
            let (this, a1) = (junk(r, THIS), word64(r));
            args64(c, &[this, a1]);
        });
    }

    // The same with the real `ProcessList_Add` and a real list at `gp + 0x2898`: the links of
    // `this` and of the old tail, the new tail, the buckets of every index; half the seeds over
    // the typed list.
    #[test]
    fn game_process_ctor_2_real_list_boundary() {
        run(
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
                if r.next_u32() % 2 == 0 {
                    adopt_list(c, GAME_GP + GP_PROCESS_LIST);
                }
            },
        );
    }

    // --- TypedProcess_ctor_2. --------------------------------------------------------------------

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
        run(typed_typed_ctor, 0x0035_4788, 2, 0, &|c, r, seed| {
            fill(c, r, THIS, 0x10);
            type_fixture(c, r, seed);
            let (this, a1, stream) = (junk(r, THIS), word64(r), junk(r, STREAM));
            args64(c, &[this, a1, stream]);
        });
    }

    // The same with the real `GameProcess_ctor_2` and `ProcessList_Add` over a real list: the
    // links of `this` and the neighbours, the v-table words of both constructors; half the seeds
    // over the typed list.
    #[test]
    fn typed_process_ctor_2_real_chain_boundary() {
        run(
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
                if r.next_u32() % 2 == 0 {
                    adopt_list(c, GAME_GP + GP_PROCESS_LIST);
                }
            },
        );
    }

    // --- WorldObj_ctor. --------------------------------------------------------------------------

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
        run(typed_world_ctor, 0x0034_fb00, 3, 0, &|c, r, seed| {
            fill(c, r, THIS, 0x10);
            fill(c, r, NODE, 0x10);
            let kind = KINDS[seed as usize % KINDS.len()];
            let flags = NODE_FLAG_WORDS[(seed / 15) as usize % NODE_FLAG_WORDS.len()];
            put64(c, KIND, kind);
            put32(c, FLAGS_WORD, flags);
            let (this, a1, node) = (junk(r, THIS), word64(r), junk(r, NODE));
            args64(c, &[this, a1, kind, node]);
        });
        let got = reached_all();
        assert!(
            got & OTHER == 0
                && got & (FOCUS | BY_FLAG | BY_KIND6 | BY_KIND10 | BY_KIND16 | UNWOUND)
                    == FOCUS | BY_FLAG | BY_KIND6 | BY_KIND10 | BY_KIND16 | UNWOUND,
            "fixtures reached {got:#x}"
        );
    }

    // --- GameProcess_PostUpdate. -----------------------------------------------------------------

    wrapped_leaf!(typed_post_update, a_game_process_post_update);

    // The old body is a `jr ra`: the return and the callee-saved registers as they were, on
    // scrambled machines.
    #[test]
    fn game_process_post_update_boundary() {
        run(typed_post_update, 0x0036_0728, 0, 0, &|_, _, _| {});
    }

    // --- ModObj_v51. -----------------------------------------------------------------------------

    wrapped_leaf!(typed_v51, a_mod_obj_v51);

    // Branches: the flags halfword at `+0x12` with bit 0 clear and set (and other bits, all
    // ones, the sign bit, a random halfword): bit 0 cleared and nothing else (the neighbouring
    // halfwords unchanged); `this` with a random upper half on one seed in four.
    #[test]
    fn mod_obj_v51_boundary() {
        run(typed_v51, 0x0036_0dd8, 0, 0, &|c, r, seed| {
            fill(c, r, THIS, 0x10);
            let random = r.next_u32();
            let flags = [0, 1, 0xffff, 0xfffe, 0x8001, 0x100, 0x7ffe, random][seed as usize % 8];
            c.bus.write16(THIS + OBJ_FLAGS, flags as u16);
            args64(c, &[junk(r, THIS)]);
        });
    }
}
