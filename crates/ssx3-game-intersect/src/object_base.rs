//! Object bases and timing used by the collision visitors' animated objects, native
//! (`docs/plans/single-loop.md`, cluster n10, list `list-n10-object-base`): the world's seconds
//! per tick (`World_GetSecondsPerTick`), the animation base constructor (`AnimObject_BaseCtor_2`),
//! the constructors of the world, sync-process and move-node bases (`WorldObj_ctor_2`,
//! `SyncProcess_ctor_2`, `ModObj_ctor_2`), the world object's kill script and saver
//! (`WorldObj_RunKillScript`, `WorldObj_Save`) and the move node's message (`ModObj_v36`).
//!
//! The objects and the replay stream stay in guest RAM where the register-level code still
//! reads them, through the named offsets below. The stream calls (`vcall`) read the stream's
//! v-table, the `this` adjustment halfword and the method at every call, as the old bodies do.
//! The constructors pass `this`, `a1` and the stream whole to the base constructor and return
//! `this` whole; the node references, the modifier block and the allocation result are the
//! callees' whole registers, of which the bodies keep the low word. The base constructors,
//! the process saver, the modifier block, the node allocation and the kill script are still
//! register-level: they are called by address (`call64`) with the registers the old bodies pass.
//!
//! The order of effects is the old one where a callee can change what the next step reads: the
//! node count of `AnimObject_BaseCtor_2` is read after the move-node constructor, the new
//! node table's word is stored before `AllocNodeInfo`, the modifier block of `ModObj_ctor_2` is
//! read after `CreateModifierBlock` and its flags after `ModObj_v48`, every vtable store follows
//! the base constructor. The 4-byte flag of `ModObj_ctor_2` and the unused 4-byte word of
//! `AnimObject_BaseCtor_2` are read into a scratch buffer (`framed`) because the stream's
//! `Read` writes through a pointer. The replay stream's `Read` (`EA_MemCopy` of `size` bytes from
//! the cursor, then the cursor moves on) has no failure path and no status, so it always writes
//! the flag; the scratch word is not cleared first, and the flag is whatever `Read` wrote, as in
//! the old body (a stream whose `Read` wrote nothing would give both bodies stale stack).
//!
//! `World_GetSecondsPerTick` returns the float; its adapter also leaves the world pointer in
//! `v0`, as the register-level body does, for the register-level callers that may still read it.
//!
//! Not reproduced on purpose: cycle charges, the old frames (0x10 to 0x60 bytes) and the saved
//! registers, `v0` of the void functions, the stale `a1`..`a3` the old bodies leave for callees
//! that take fewer arguments (the table below).
//!
//! The callees by address and what each reads (ELF and `tools/argreads.py` on the audit of the
//! strict run; `?` entries are registers the linear scan could not follow past an indirect
//! call, covered by the C++ prototypes, which take at most three arguments):
//!
//! | callee | address | reads |
//! |---|---|---|
//! | `ModObj_ctor_2(this, a1, stream)` | 0x3552d8 | `a0 a1 a2` |
//! | `WorldObj_ctor_2(this, a1, stream)` | 0x34fb90 | `a0 a1 a2` |
//! | `SyncProcess_ctor_2(this, a1, stream)` | 0x3548c0 | `a0 a1 a2` |
//! | `TypedProcess_ctor_2(this, a1, stream)` | 0x354788 | `a0 a1 a2` |
//! | `SyncProcess_Save(this, stream)` | 0x354980 | `a0 a1` |
//! | `ModifierBlock_HandleEvent(block, message; f12)` | 0x352f40 | `a0 a1 f12` |
//! | `ModifierBlock_Load(block, stream)` | 0x3536d8 | `a0 a1` |
//! | `ModObj_CreateModifierBlock(this)` | 0x355468 | `a0` |
//! | `ModObj_v48(this)` | 0x356780 | `a0` |
//! | `AnimObject_AllocNodeInfo(this)` | 0x34e448 | `a0` (writes `a1` before it reads it) |
//! | `AnimObject_v52(this)` | 0x34e348 | `a0` |
//! | `WScriptMan_TryRunKillScript(script)` | 0x2d19e8 | `a0` |
//! | `operator_new_named(size, name, flags, 0)` | 0x317e30 | `a0 a1 a2 a3` |
//!
//! The replay stream (`cBxReplayFrame`, v-table 0x481898; a halfword `this` adjustment and the
//! method per slot):
//!
//! | slot | method | target | reads |
//! |---|---|---|---|
//! | 0x10 | `Read(this, dst, size)` | 0x26ea20 | `a0 a1 a2` |
//! | 0x20 | `ReadNodeRef(this, node)` | 0x26ec08 | `a0 a1` |
//! | 0x30 | `WriteNodeRef(this, node)` | 0x26ed28 | `a0 a1` |

use crate::abi::{arg, arg64, farg, ret, set_fret, set_ret};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::mod_state::{ModPart, block_of};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::obj_node::{
    AnimNodePart, adopt_node, is_typed_node, node_flags, node_instance, node_type, set_node_flags,
    with_node,
};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. ------------------------------------------------

/// `ModObj_ctor_2`, `WorldObj_ctor_2`, `SyncProcess_ctor_2`, `TypedProcess_ctor_2`:
/// `(this, a1, stream)`, returning `this`.
const MOD_OBJ_CTOR_2: u32 = 0x0035_52d8;
const WORLD_OBJ_CTOR_2: u32 = 0x0034_fb90;
const SYNC_PROCESS_CTOR_2: u32 = 0x0035_48c0;
const TYPED_PROCESS_CTOR_2: u32 = 0x0035_4788;
/// `SyncProcess_Save(this, stream)`.
const SYNC_PROCESS_SAVE: u32 = 0x0035_4980;
/// `ModifierBlock_HandleEvent(block, message; f12 = value)`.
const MODIFIER_BLOCK_HANDLE_EVENT: u32 = 0x0035_2f40;
/// `ModifierBlock_Load(block, stream)`.
const MODIFIER_BLOCK_LOAD: u32 = 0x0035_36d8;
/// `ModObj_CreateModifierBlock(this)`: stores the new block in the object.
const MOD_OBJ_CREATE_MODIFIER_BLOCK: u32 = 0x0035_5468;
/// `ModObj_v48(this)`.
const MOD_OBJ_V48: u32 = 0x0035_6780;
/// `AnimObject_AllocNodeInfo(this)` and `AnimObject_v52(this)`.
const ANIM_OBJECT_ALLOC_NODE_INFO: u32 = 0x0034_e448;
const ANIM_OBJECT_V52: u32 = 0x0034_e348;
/// `WScriptMan_TryRunKillScript(script)`.
const WSCRIPT_TRY_RUN_KILL_SCRIPT: u32 = 0x002d_19e8;
/// `operator_new_named(size, name, flags, 0)`.
const OPERATOR_NEW_NAMED: u32 = 0x0031_7e30;

// --- Guest layouts. ----------------------------------------------------------------------------

/// The classes' v-tables the constructors store (the move node's, the world object's, the sync
/// process's and the animation base's) and the object's v-table and flags words.
const MOD_OBJ_VTABLE: u32 = 0x0049_1028;
const WORLD_OBJ_VTABLE: u32 = 0x0049_1c80;
const SYNC_PROCESS_VTABLE: u32 = 0x0049_1e00;
const ANIM_BASE_VTABLE: u32 = 0x0049_0cc8;
const OBJ_VTABLE: u32 = 0xc;
#[cfg(test)]
const OBJ_FLAGS: u32 = 0x12;
/// The four bytes the sync process reads from the stream.
const SYNC_DATA: u32 = 0x14;
/// The world object's node reference (the stream's `ReadNodeRef`; the kill script's argument):
/// the node part's `instance`.
#[cfg(test)]
const WORLD_NODE_REF: u32 = 0x18;
/// The first of the three words the move node reads from the stream.
const MOD_DATA: u32 = 0x20;
/// The animation object's move-node base (its constructor is called with `this + 0x14`), the
/// base's instance pointer (`this + 0x2c`), the node table (`this + 0x44`) and the bytes the base
/// reads from the stream into `this`.
const ANIM_BASE: u32 = 0x14;
const BASE_INSTANCE: u32 = 0x18;
const ANIM_NODES: u32 = 0x44;
const ANIM_HEADER_BYTES: u64 = 0x14;
/// The instance's info pointer and the info's node count, the node table's name, flags and the
/// size of one node (a shift).
const INSTANCE_INFO: u32 = 0x80;
const INFO_NODES: u32 = 4;
const NODE_SHIFT: u32 = 6;
const ALLOC_NAME: u64 = 0x0048_e758;
const ALLOC_FLAGS: u64 = 0x2000_0000;
/// The replay stream's v-table slots (`Read`, `ReadNodeRef`, `WriteNodeRef`).
const STREAM_READ: u32 = 0x10;
const STREAM_READ_NODE: u32 = 0x20;
const STREAM_WRITE_NODE: u32 = 0x30;
/// The world's `gp`-relative pointer and, in the world, the seconds per tick.
const GP_APP: u32 = 0x848;
const APP_SECONDS_PER_TICK: u32 = 0x14;
/// The scratch buffer a `Read` into a local is given (16-byte aligned like the old frames).
const SCRATCH: u32 = 0x10;

fn at(base: u32, off: u32) -> u32 {
    base.wrapping_add(off)
}

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

fn rdf(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(rd32(c, a))
}

/// Run `f` with a scratch buffer of `size` bytes below `sp` (what a register-level callee writes
/// through); `sp` is put back.
fn framed<T>(c: &mut Cpu, size: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let old = c.g[SP][0];
    let buf = (old as u32).wrapping_sub(size);
    c.g[SP][0] = sx(buf);
    let r = f(c, buf);
    c.g[SP][0] = old;
    r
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

/// The pointer to the world (`gp - 0x848`).
fn world_app(c: &mut Cpu) -> u32 {
    let gp = c.g[GP][0] as u32;
    rd32(c, gp.wrapping_sub(GP_APP))
}

// --- The world. --------------------------------------------------------------------------------

/// `World_GetSecondsPerTick()`: the world's seconds per tick.
pub fn world_get_seconds_per_tick(c: &mut Cpu) -> FpuF32 {
    let app = world_app(c);
    rdf(c, at(app, APP_SECONDS_PER_TICK))
}

// --- Object bases. -----------------------------------------------------------------------------

/// `AnimObject_BaseCtor_2(this, a1, stream)`: the move-node constructor on `this + 0x14`, the
/// vtable, a node table of `64 * nodes` bytes (the count of the instance's info), the header and
/// an unused word from the stream; returns `this`.
pub fn anim_object_base_ctor_2(c: &mut Cpu, this: u64, a1: u64, stream: u64) -> R<u64> {
    let this32 = this as u32;
    let base = at(this32, ANIM_BASE);
    call64(c, MOD_OBJ_CTOR_2, [sx(base), a1, stream, 0])?;
    wr32(c, at(base, OBJ_VTABLE), ANIM_BASE_VTABLE);
    let instance = rd32(c, at(base, BASE_INSTANCE));
    let info = rd32(c, at(instance, INSTANCE_INFO));
    let nodes = rd32(c, at(info, INFO_NODES));
    let size = sx(nodes.wrapping_shl(NODE_SHIFT));
    let table = call64(c, OPERATOR_NEW_NAMED, [size, ALLOC_NAME, ALLOC_FLAGS, 0])?;
    wr32(c, at(this32, ANIM_NODES), table as u32);
    call64(c, ANIM_OBJECT_ALLOC_NODE_INFO, [this, 0, 0, 0])?;
    // The stream writes the header into the anim node's own words.
    c.lend_span(this32, ANIM_HEADER_BYTES as u32, |c| {
        vcall(
            c,
            stream as u32,
            0,
            STREAM_READ,
            [this, ANIM_HEADER_BYTES, 0],
        )
    })?;
    // The base constructors have written the node's type; the anim node's words are typed from
    // here for every gated class.
    if is_typed_node(node_type(c, base)) {
        c.object::<AnimNodePart>(this32);
    }
    framed(c, SCRATCH, |c, unused| {
        vcall(c, stream as u32, 0, STREAM_READ, [sx(unused), 4, 0])
    })?;
    call64(c, ANIM_OBJECT_V52, [this, 0, 0, 0])?;
    Ok(this)
}

/// `WorldObj_ctor_2(this, a1, stream)` (`cInstanceNode`): the sync process's constructor, the
/// vtable, the node reference from the stream; returns `this`.
pub fn world_obj_ctor_2(c: &mut Cpu, this: u64, a1: u64, stream: u64) -> R<u64> {
    let this32 = this as u32;
    call64(c, SYNC_PROCESS_CTOR_2, [this, a1, stream, 0])?;
    wr32(c, at(this32, OBJ_VTABLE), WORLD_OBJ_VTABLE);
    let node = vcall(c, stream as u32, 0, STREAM_READ_NODE, [this, 0, 0])?;
    with_node(c, this32, |n| n.instance = node as u32);
    // The type and the sort index came in with the stream's constructors; `ReadNodeRef` has
    // run, so the register-level callees saw the guest words.
    adopt_node(c, this32);
    Ok(this)
}

/// `WorldObj_RunKillScript(this)`: the kill script of the node reference.
pub fn world_obj_run_kill_script(c: &mut Cpu, this: u32) -> R<()> {
    let node = node_instance(c, this);
    call64(c, WSCRIPT_TRY_RUN_KILL_SCRIPT, [sx(node), 0, 0, 0])?;
    Ok(())
}

/// `WorldObj_Save(this, stream)`: the sync process's saver, then the node reference.
pub fn world_obj_save(c: &mut Cpu, this: u64, stream: u64) -> R<()> {
    call64(c, SYNC_PROCESS_SAVE, [this, stream, 0, 0])?;
    vcall(c, stream as u32, 0, STREAM_WRITE_NODE, [this, 0, 0])?;
    Ok(())
}

/// `SyncProcess_ctor_2(this, a1, stream)`: the typed process's constructor, the vtable, four
/// bytes from the stream into `this + 0x14`; returns `this`.
pub fn sync_process_ctor_2(c: &mut Cpu, this: u64, a1: u64, stream: u64) -> R<u64> {
    let this32 = this as u32;
    call64(c, TYPED_PROCESS_CTOR_2, [this, a1, stream, 0])?;
    wr32(c, at(this32, OBJ_VTABLE), SYNC_PROCESS_VTABLE);
    let data = sx(at(this32, SYNC_DATA));
    // The stream writes the sort index into the node's words.
    c.lend_span(at(this32, SYNC_DATA), 4, |c| {
        vcall(c, stream as u32, 0, STREAM_READ, [data, 4, 0])
    })?;
    Ok(this)
}

/// `ModObj_ctor_2(this, a1, stream)` (`cMoveNode`): the world object's constructor, no block,
/// the vtable, three words and a flag from the stream; with the flag, the modifier block is
/// created and loaded; the node's `v48` and the flags' low bit; returns `this`.
pub fn mod_obj_ctor_2(c: &mut Cpu, this: u64, a1: u64, stream: u64) -> R<u64> {
    let this32 = this as u32;
    call64(c, WORLD_OBJ_CTOR_2, [this, a1, stream, 0])?;
    if is_typed_node(node_type(c, this32)) {
        c.object::<ModPart>(this32);
    }
    c.with_view(this32, |o: &mut ModPart| o.block = 0);
    wr32(c, at(this32, OBJ_VTABLE), MOD_OBJ_VTABLE);
    // The stream writes the three words (countdown, alpha, hidden) into the object.
    c.lend_span(at(this32, MOD_DATA), 12, |c| {
        for off in [MOD_DATA, MOD_DATA + 4, MOD_DATA + 8] {
            let dst = sx(at(this32, off));
            vcall(c, stream as u32, 0, STREAM_READ, [dst, 4, 0])?;
        }
        Ok(())
    })?;
    let has_block = framed(c, SCRATCH, |c, flag| {
        vcall(c, stream as u32, 0, STREAM_READ, [sx(flag), 4, 0])?;
        Ok(rd32(c, flag) != 0)
    })?;
    if has_block {
        call64(c, MOD_OBJ_CREATE_MODIFIER_BLOCK, [this, 0, 0, 0])?;
        let block = block_of(c, this32) as u32;
        call64(c, MODIFIER_BLOCK_LOAD, [sx(block), stream, 0, 0])?;
    }
    call64(c, MOD_OBJ_V48, [this, 0, 0, 0])?;
    let flags = node_flags(c, this32);
    set_node_flags(c, this32, flags | 1);
    Ok(this)
}

/// `ModObj_v36(this, message; f12 = value)`: the message (and value) to the modifier block, if
/// there is one.
pub fn mod_obj_v36(c: &mut Cpu, this: u32, message: u64, value: FpuF32) -> R<()> {
    let block = block_of(c, this) as u32;
    if block != 0 {
        c.f[12] = value.0;
        call64(c, MODIFIER_BLOCK_HANDLE_EVENT, [sx(block), message, 0, 0])?;
    }
    Ok(())
}

// --- Adapters. ---------------------------------------------------------------------------------

/// Finish a function that made calls: the whole 64-bit result and the caller's return address
/// back (nothing if a callee unwound).
fn done64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_world_get_seconds_per_tick(c: &mut Cpu) {
    let v = world_get_seconds_per_tick(c);
    let app = world_app(c);
    set_ret(c, app);
    set_fret(c, v);
    ret(c);
}

fn a_anim_object_base_ctor_2(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = anim_object_base_ctor_2(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done64(c, ra, r);
}

fn a_world_obj_ctor_2(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_obj_ctor_2(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done64(c, ra, r);
}

fn a_world_obj_run_kill_script(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_obj_run_kill_script(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_world_obj_save(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_obj_save(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_sync_process_ctor_2(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = sync_process_ctor_2(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done64(c, ra, r);
}

fn a_mod_obj_ctor_2(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = mod_obj_ctor_2(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done64(c, ra, r);
}

fn a_mod_obj_v36(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = mod_obj_v36(c, arg(c, 0), arg64(c, 1), farg(c, 0));
    done_void(c, ra, r);
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x002d_1c70,
        a_world_get_seconds_per_tick,
        "World_GetSecondsPerTick",
    ),
    (
        0x0034_dac8,
        a_anim_object_base_ctor_2,
        "AnimObject_BaseCtor_2",
    ),
    (0x0034_fb90, a_world_obj_ctor_2, "WorldObj_ctor_2"),
    (
        0x0034_fcc0,
        a_world_obj_run_kill_script,
        "WorldObj_RunKillScript",
    ),
    (0x0034_fe90, a_world_obj_save, "WorldObj_Save"),
    (0x0035_48c0, a_sync_process_ctor_2, "SyncProcess_ctor_2"),
    (0x0035_52d8, a_mod_obj_ctor_2, "ModObj_ctor_2"),
    (0x0035_6b08, a_mod_obj_v36, "ModObj_v36"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use crate::difftest::{maybe_stale, store32};

    /// The typed words as the guest lays them out.
    const MOD_BLOCK: u32 = 0x1c;

    const SEEDS: u32 = 300;
    /// The gate word of the fakes (the real bodies run when it is off) and its magic.
    const GATE: u32 = DATA + 0x82c0;
    const MAGIC: u32 = 0x5e0a_002c;
    const STACK: u32 = crate::difftest::SP;
    /// The call counter, the call index the fakes unwind at (none: all ones), the mutation switch
    /// (bit 0: the move-node constructor fake changes the instance pointer), the script of
    /// answers (8 whole registers), the stream's words (16), the word the wrappers store the
    /// outcome in, and the journal: one 0x40-byte slot per fake call (a tag, the whole registers
    /// the callee reads at +0x08, `f12` at +0x30, a word the fake looked at at +0x38).
    const COUNTER: u32 = DATA + 0x10000;
    const UNWIND_AT: u32 = DATA + 0x10004;
    const MUTATE: u32 = DATA + 0x10008;
    const SCRIPT: u32 = DATA + 0x10040;
    const WORDS: u32 = DATA + 0x10100;
    const RESULT: u32 = DATA + 0x10200;
    const JOURNAL: u32 = DATA + 0x10400;
    /// Fixture data (all 16-aligned): the stream's v-table and the stream, the object under test,
    /// two instances with their infos, a modifier block, the world.
    const STREAM_VT: u32 = DATA + 0x20000;
    const STREAM: u32 = DATA + 0x20100;
    const THIS: u32 = DATA + 0x20400;
    const INSTANCES: [u32; 2] = [DATA + 0x20600, DATA + 0x20800];
    const INFOS: [u32; 2] = [DATA + 0x20700, DATA + 0x20900];
    const BLOCK: u32 = DATA + 0x20a00;
    const WORLD: u32 = DATA + 0x20b00;
    /// The real replay stream methods the fixture's v-table points at (the module doc has the
    /// registers each reads).
    const REPLAY_READ: u32 = 0x0026_ea20;
    const REPLAY_READ_NODE_REF: u32 = 0x0026_ec08;
    const REPLAY_WRITE_NODE_REF: u32 = 0x0026_ed28;
    /// The `this` adjustments the fixture's v-table entries take, as halfwords.
    const ADJUSTMENTS: [u32; 6] = [0, 4, 0x10, 0xfff8, 0x7ffc, 0x8000];
    /// Answers whose whole register matters: low word zero with the upper word set, all ones,
    /// negative words, a pointer.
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
    /// Node counts: small, near the shift's wrap, and with the high bits set.
    const COUNTS: [u32; 10] = [
        0,
        1,
        2,
        3,
        0x3ff,
        0x0200_0000,
        0x0400_0000,
        0x4000_0000,
        0x8000_0000,
        0xffff_ffff,
    ];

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
        (r.next_u32() as u64) << 32 | r.next_u32() as u64
    }

    /// A float: mostly one of the common values, sometimes an edge case.
    fn fpick(r: &mut Rng) -> u32 {
        const OF: [f32; 6] = [1.0 / 60.0, 1.0 / 30.0, 0.0, 1.0, -0.5, 0.25];
        match r.next_u32() % 8 {
            0 => r.edge_f32(),
            _ => OF[r.next_u32() as usize % OF.len()].to_bits(),
        }
    }

    /// An argument register for the low word `v`: sign-extended, one time in four with a random
    /// upper half (the bodies use the low word of a pointer argument or hand it on whole).
    fn junk(r: &mut Rng, v: u32) -> u64 {
        match r.next_u32() % 4 {
            0 => (r.next_u32() as u64) << 32 | v as u64,
            _ => sx(v),
        }
    }

    /// The integer argument registers `a0`.., whole 64-bit.
    fn args64(c: &mut Cpu, a: &[u64]) {
        for (i, v) in a.iter().enumerate() {
            c.g[[A0, A1, A2, A3][i]][0] = *v;
        }
    }

    // --- The fake callees. -----------------------------------------------------------------------

    /// A whole register for the journal. The bodies pass buffers of their own frames, which sit
    /// at other stack addresses in the old and the typed body: a low word in the stack window is
    /// logged as 1 (the upper half is kept).
    fn win(v: u64) -> u64 {
        if (STACK - 0x1000..STACK).contains(&(v as u32)) {
            (v & !0xffff_ffff) | 1
        } else {
            v
        }
    }

    /// Open the journal slot of this call (the tag and the registers the callee reads); the call
    /// number.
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

    /// Answer call `n` with the next scripted whole `v0`; return, or unwind when it is the call
    /// the fixture picked.
    fn finish(c: &mut Cpu, n: u32) {
        c.g[V0][0] = c.bus.read64(SCRIPT + 8 * (n % 8));
        c.pc = if n == c.bus.read32(UNWIND_AT) {
            0xdead_0000 | n << 4
        } else {
            c.g[RA][0] as u32
        };
    }

    fn effect_none(_: &mut Cpu, _: u32) {}

    /// A base constructor that leaves junk where the derived constructor stores afterwards (the
    /// v-table, the node reference, the modifier block): the derived stores must come after it.
    fn effect_base_ctor(c: &mut Cpu, n: u32) {
        let this = c.g[A0][0] as u32;
        put32(c, at(this, OBJ_VTABLE), 0x1111_1100 | n);
        put32(c, at(this, WORLD_NODE_REF), 0x2222_2200 | n);
        store32(c, at(this, MOD_BLOCK), 0x3333_3300 | n);
    }

    /// The move-node constructor of the animation base: a junk v-table, and with the mutation
    /// switch another instance (the count must be read after the constructor).
    fn effect_mod_ctor(c: &mut Cpu, n: u32) {
        let base = c.g[A0][0] as u32;
        put32(c, at(base, OBJ_VTABLE), 0x4444_4400 | n);
        if c.bus.read32(MUTATE) & 1 != 0 {
            put32(c, at(base, BASE_INSTANCE), INSTANCES[1]);
        }
    }

    /// `CreateModifierBlock`: the object gets a block (the fixture's word: a pointer, a word with
    /// the high bit set, all ones or none): the block must be read after the call.
    fn effect_create_block(c: &mut Cpu, _: u32) {
        let this = c.g[A0][0] as u32;
        let block = c.bus.read32(WORDS + 0x3c);
        store32(c, at(this, MOD_BLOCK), block);
    }

    /// `v48`: the object's flags change (the low bit comes out set or clear): the flags must be
    /// read after the call.
    fn effect_v48(c: &mut Cpu, _: u32) {
        let this = c.g[A0][0] as u32;
        let flags = c.bus.read32(WORDS + 0x38) as u16;
        c.bus.write16(at(this, OBJ_FLAGS), flags);
    }

    /// `AllocNodeInfo`: the node table word, as it stands when the call is made.
    fn effect_alloc_node_info(c: &mut Cpu, n: u32) {
        let this = c.g[A0][0] as u32;
        let table = c.bus.read32(at(this, ANIM_NODES));
        put32(c, JOURNAL + 0x40 * (n % 32) + 0x38, table);
    }

    /// `HandleEvent`: `f12`.
    fn effect_event(c: &mut Cpu, n: u32) {
        let f12 = c.f[12];
        put32(c, JOURNAL + 0x40 * (n % 32) + 0x30, f12);
    }

    /// The stream's `Read(this, dst, size)`: `size / 4` words of the fixture's words (starting at
    /// the call's number) at `dst`.
    fn effect_read(c: &mut Cpu, n: u32) {
        let (dst, size) = (c.g[A1][0] as u32, c.g[A2][0] as u32);
        for i in 0..size.min(0x20) / 4 {
            let w = c.bus.read32(WORDS + 4 * ((n + i) % 16));
            put32(c, dst.wrapping_add(4 * i), w);
        }
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident $tag:literal [$($reg:expr),*] $effect:expr;)*) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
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
        fake_mod_obj_ctor s11 OVERRIDE_003552D8 f_003552d8__generated 1 [A0, A1, A2] effect_mod_ctor;
        fake_world_obj_ctor s11 OVERRIDE_0034FB90 f_0034fb90__generated 2 [A0, A1, A2] effect_base_ctor;
        fake_sync_process_ctor s11 OVERRIDE_003548C0 f_003548c0__generated 3 [A0, A1, A2] effect_base_ctor;
        fake_typed_process_ctor s11 OVERRIDE_00354788 f_00354788__generated 4 [A0, A1, A2] effect_base_ctor;
        fake_sync_process_save s11 OVERRIDE_00354980 f_00354980__generated 5 [A0, A1] effect_none;
        fake_handle_event s11 OVERRIDE_00352F40 f_00352f40__generated 6 [A0, A1] effect_event;
        fake_block_load s11 OVERRIDE_003536D8 f_003536d8__generated 7 [A0, A1] effect_none;
        fake_create_block s11 OVERRIDE_00355468 f_00355468__generated 8 [A0] effect_create_block;
        fake_v48 s11 OVERRIDE_00356780 f_00356780__generated 9 [A0] effect_v48;
        fake_alloc_node_info s11 OVERRIDE_0034E448 f_0034e448__generated 10 [A0] effect_alloc_node_info;
        fake_v52 s11 OVERRIDE_0034E348 f_0034e348__generated 11 [A0] effect_none;
        fake_new_named s10 OVERRIDE_00317E30 f_00317e30__generated 12 [A0, A1, A2, A3] effect_none;
        fake_kill_script s09 OVERRIDE_002D19E8 f_002d19e8__generated 13 [A0] effect_none;
        fake_replay_read s07 OVERRIDE_0026EA20 f_0026ea20__generated 14 [A0, A1, A2] effect_read;
        fake_replay_read_node_ref s07 OVERRIDE_0026EC08 f_0026ec08__generated 15 [A0, A1] effect_none;
        fake_replay_write_node_ref s07 OVERRIDE_0026ED28 f_0026ed28__generated 16 [A0, A1] effect_none;
    }

    // --- The machine. ----------------------------------------------------------------------------

    /// The world the bodies run in: the world pointer, the scripted answers (whole registers),
    /// the stream's words, the stream with its v-table (the three methods at random adjustments,
    /// the real methods), the stack window zeroed; on one seed in seven the call numbered
    /// `(seed / 7) % calls` unwinds (`calls`: the most calls the function makes; none if zero).
    fn world(c: &mut Cpu, r: &mut Rng, seed: u32, calls: u32) {
        put32(c, COUNTER, 0);
        put32(c, MUTATE, 0);
        let unwind = if calls > 0 && seed % 7 == 6 {
            (seed / 7) % calls
        } else {
            !0
        };
        put32(c, UNWIND_AT, unwind);
        put32(c, GAME_GP - GP_APP, WORLD);
        for k in 0..8 {
            let v = pick64(r, &WIDE);
            put64(c, SCRIPT + 8 * k, v);
        }
        fill(c, r, WORDS, 16);
        fill(c, r, STREAM_VT, 0x10);
        let methods = [
            (STREAM_READ, REPLAY_READ),
            (STREAM_READ_NODE, REPLAY_READ_NODE_REF),
            (STREAM_WRITE_NODE, REPLAY_WRITE_NODE_REF),
        ];
        for (slot, target) in methods {
            let adjustment = pick(r, &ADJUSTMENTS);
            let padding = r.next_u32() << 16;
            put32(c, STREAM_VT + slot, adjustment | padding);
            put32(c, STREAM_VT + slot + 4, target);
        }
        fill(c, r, STREAM, 0x10);
        put32(c, STREAM, STREAM_VT);
        for off in (0..0x400).step_by(4) {
            put32(c, STACK - 0x400 + off, 0);
        }
    }

    /// A scrambled machine at `entry`, the fakes armed, the world set up, then `fix`.
    fn run(
        old: fn(&mut Cpu),
        typed: fn(&mut Cpu),
        entry: u32,
        calls: u32,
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
                world(c, &mut r, seed, calls);
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// Store the outcome the oracle compares (it compares RAM, not registers): where the function
    /// went and, once it returned, the stack and return registers and (for the functions with a
    /// result) the whole `v0`.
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

    /// The float result and the `v0` the register-level getter leaves.
    macro_rules! wrapped_f0 {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                let (f0, v0) = (c.f[0], c.g[V0][0]);
                put32(c, RESULT, f0);
                put64(c, RESULT + 8, v0);
            }
        };
    }

    /// An animation object for `seed`: random words, the instance pointer at +0x2c (the first
    /// instance; the mutation switch moves it to the second inside the move-node constructor, on
    /// one seed in two by `(seed / 10) % 2`), each instance's info with a node count (the
    /// seed's count and another one).
    fn anim_object(c: &mut Cpu, r: &mut Rng, seed: u32) {
        fill(c, r, THIS, 0x40);
        for (k, offset) in [0, 3].into_iter().enumerate() {
            fill(c, r, INSTANCES[k], 0x40);
            put32(c, INSTANCES[k] + INSTANCE_INFO, INFOS[k]);
            fill(c, r, INFOS[k], 8);
            let count = COUNTS[(seed as usize + offset) % COUNTS.len()];
            put32(c, INFOS[k] + INFO_NODES, count);
        }
        put32(c, THIS + ANIM_BASE + BASE_INSTANCE, INSTANCES[0]);
        put32(c, MUTATE, (seed / 10) % 2);
    }

    // --- World_GetSecondsPerTick. ----------------------------------------------------------------

    wrapped_f0!(old_seconds, ssx3_ee::s09::f_002d1c70__generated);
    wrapped_f0!(typed_seconds, a_world_get_seconds_per_tick);

    // Branches: the float at the world pointer's +0x14 (common and edge floats), the world
    // pointer at three places; the world pointer left in `v0`.
    #[test]
    fn world_get_seconds_per_tick_boundary() {
        run(old_seconds, typed_seconds, 0x002d_1c70, 0, &|c, r, seed| {
            let app = [WORLD, WORLD + 0x40, DATA + 0x30000][seed as usize % 3];
            put32(c, GAME_GP - GP_APP, app);
            let tick = fpick(r);
            put32(c, app + APP_SECONDS_PER_TICK, tick);
        });
    }

    // --- AnimObject_BaseCtor_2. ------------------------------------------------------------------

    wrapped!(old_base_ctor, ssx3_ee::s11::f_0034dac8__generated, true);
    wrapped!(typed_base_ctor, a_anim_object_base_ctor_2, true);

    // Branches: the move-node constructor with `this + 0x14`, `a1` and the stream whole (random
    // upper halves stay); its v-table junk overwritten; the node count of the instance read
    // after it (the mutation switch changes the instance; ten counts, with the shift wrapping to
    // zero, to a negative size and to a large one) and the table size sign-extended; the new
    // table's low word stored before `AllocNodeInfo` (a whole scripted `v0`: zero, one, with
    // upper bits); the header read (0x14 bytes into `this`) and the unused word (into a scratch)
    // through the stream's v-table at the six adjustments; `this` whole as the result; on one seed
    // in seven a callee unwinds at one of the six calls.
    #[test]
    fn anim_object_base_ctor_2_boundary() {
        run(
            old_base_ctor,
            typed_base_ctor,
            0x0034_dac8,
            6,
            &|c, r, seed| {
                anim_object(c, r, seed);
                let (this, a1, stream) = (junk(r, THIS), word64(r), junk(r, STREAM));
                args64(c, &[this, a1, stream]);
            },
        );
    }

    // --- WorldObj_ctor_2. ------------------------------------------------------------------------

    wrapped!(old_world_ctor, ssx3_ee::s11::f_0034fb90__generated, true);
    wrapped!(typed_world_ctor, a_world_obj_ctor_2, true);

    // Branches: the sync process's constructor with `this`, `a1` and the stream whole; the
    // v-table store after it (the fake leaves junk); the node reference from the stream's slot
    // 0x20 (the six adjustments), its low word stored at +0x18 after the call (a whole scripted
    // `v0`); `this` whole as the result; one seed in seven unwinds at one of the two calls.
    #[test]
    fn world_obj_ctor_2_boundary() {
        run(
            old_world_ctor,
            typed_world_ctor,
            0x0034_fb90,
            2,
            &|c, r, _| {
                fill(c, r, THIS, 0x40);
                let (this, a1, stream) = (junk(r, THIS), word64(r), junk(r, STREAM));
                args64(c, &[this, a1, stream]);
            },
        );
    }

    // --- WorldObj_RunKillScript. -----------------------------------------------------------------

    wrapped!(old_kill, ssx3_ee::s11::f_0034fcc0__generated, false);
    wrapped!(typed_kill, a_world_obj_run_kill_script, false);

    // Branches: the node reference at +0x18 (zero, one, the high bit, all ones, a pointer) passed
    // sign-extended; `this` with a random upper half on one seed in four (the low word is used);
    // one seed in seven unwinds in the call.
    #[test]
    fn world_obj_run_kill_script_boundary() {
        run(old_kill, typed_kill, 0x0034_fcc0, 1, &|c, r, _| {
            fill(c, r, THIS, 0x40);
            let node = pick(r, &[0, 1, 0x8000_0000, 0xffff_ffff, THIS, 0x7fff_ffff]);
            put32(c, THIS + WORLD_NODE_REF, node);
            args64(c, &[junk(r, THIS)]);
        });
    }

    // --- WorldObj_Save. --------------------------------------------------------------------------

    wrapped!(old_save, ssx3_ee::s11::f_0034fe90__generated, false);
    wrapped!(typed_save, a_world_obj_save, false);

    // Branches: the process saver with `this` and the stream whole; the node reference written
    // through the stream's slot 0x30 (the six adjustments) with `this` whole; `this` and the
    // stream with random upper halves on one seed in four; one seed in seven unwinds.
    #[test]
    fn world_obj_save_boundary() {
        run(old_save, typed_save, 0x0034_fe90, 2, &|c, r, _| {
            fill(c, r, THIS, 0x40);
            args64(c, &[junk(r, THIS), junk(r, STREAM)]);
        });
    }

    // --- SyncProcess_ctor_2. ---------------------------------------------------------------------

    wrapped!(old_sync_ctor, ssx3_ee::s11::f_003548c0__generated, true);
    wrapped!(typed_sync_ctor, a_sync_process_ctor_2, true);

    // Branches: the typed process's constructor with `this`, `a1` and the stream whole; the
    // v-table store after it; four bytes read from the stream (slot 0x10, the six adjustments)
    // into `this + 0x14`; `this` whole as the result; one seed in seven unwinds at one of the
    // two calls.
    #[test]
    fn sync_process_ctor_2_boundary() {
        run(
            old_sync_ctor,
            typed_sync_ctor,
            0x0035_48c0,
            2,
            &|c, r, _| {
                fill(c, r, THIS, 0x40);
                let (this, a1, stream) = (junk(r, THIS), word64(r), junk(r, STREAM));
                args64(c, &[this, a1, stream]);
            },
        );
    }

    // --- ModObj_ctor_2. --------------------------------------------------------------------------

    wrapped!(old_mod_ctor, ssx3_ee::s11::f_003552d8__generated, true);
    wrapped!(typed_mod_ctor, a_mod_obj_ctor_2, true);

    // Branches: the world object's constructor with `this`, `a1` and the stream whole (its fake
    // leaves junk in the block and v-table words, which the zero and the v-table store overwrite
    // afterwards); the three words read into `this + 0x20..0x2c` and the flag into a scratch,
    // each through the stream's slot 0x10 (the six adjustments); the flag zero (seed % 3 == 0:
    // no block) and nonzero (the block created, then read after the call: a pointer, the high
    // bit, all ones or none, passed sign-extended to the block's `Load` with the stream whole);
    // `v48` always, its flags change read after the call and the low bit set; `this` whole as
    // the result; one seed in seven unwinds at one of the calls (the eight with a block, before or
    // after the flag).
    #[test]
    fn mod_obj_ctor_2_boundary() {
        run(
            old_mod_ctor,
            typed_mod_ctor,
            0x0035_52d8,
            8,
            &|c, r, seed| {
                fill(c, r, THIS, 0x40);
                let flag = if seed % 3 == 0 {
                    0
                } else {
                    r.next_u32() | 0x100
                };
                put32(c, WORDS + 0x10, flag);
                let block = pick(r, &[BLOCK, 0x8000_0000, 0xffff_fff0, 0, BLOCK]);
                put32(c, WORDS + 0x3c, block);
                let flags = r.next_u32();
                put32(c, WORDS + 0x38, flags);
                let (this, a1, stream) = (junk(r, THIS), word64(r), junk(r, STREAM));
                args64(c, &[this, a1, stream]);
                maybe_stale::<ModPart>(c, r, THIS);
            },
        );
    }

    // --- ModObj_v36. -----------------------------------------------------------------------------

    wrapped!(old_v36, ssx3_ee::s11::f_00356b08__generated, false);
    wrapped!(typed_v36, a_mod_obj_v36, false);

    // Branches: no block (the word at +0x1c zero: nothing is called); a block (a pointer, the high
    // bit, all ones, random) passed sign-extended with the message whole (a wide value) and `f12`
    // untouched (common and edge floats); `this` with a random upper half on one seed in four;
    // one seed in seven unwinds.
    #[test]
    fn mod_obj_v36_boundary() {
        run(old_v36, typed_v36, 0x0035_6b08, 1, &|c, r, _| {
            fill(c, r, THIS, 0x40);
            let random = r.next_u32();
            let block = pick(r, &[0, BLOCK, 0x8000_0000, 0xffff_ffff, random]);
            put32(c, THIS + MOD_BLOCK, block);
            let message = pick64(r, &WIDE);
            args64(c, &[junk(r, THIS), message]);
            c.f[12] = fpick(r);
            maybe_stale::<ModPart>(c, r, THIS);
        });
    }
}
