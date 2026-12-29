//! `object_transform_access`: native accessors of the transform modifiers and the animated nodes
//! (`docs/plans/single-loop.md`, cluster n10, list `list-n10-transform-access`): the
//! multi-spline modifier's per-instance matrix getters (slot 19 `getRootTransform(item)`, slot 23
//! `getAnimMats(item)`), the floating node's `getAnimMat(index)`, the animated node's frame
//! matrix, and the three one-line modifier methods (`MagnetModifier::hasIntersect`,
//! `RollerModifier::getRootTransform` and its per-instance twin).
//!
//! The v-tables and matrix caches stay in guest RAM. Virtual methods are called through
//! their slots as the old bodies did (the slot's signed halfword `this` adjustment, the whole
//! `v0` handed back where the body uses it) and every read that follows a call is a fresh read
//! (a callee may change the modifier, the instance record, the node or a v-table).
//!
//! `MultiSplineModifier_v19` (0x35aaf0) brings the nodes up to date through slot 3 when the dirty
//! word (+0x30) is set, then answers for `item`: when it is the modifier's own instance record
//! (+0x40, a whole-register compare: the upper halves count) the node of the record asks
//! its `getMatrix()` (slot 24), otherwise the record's own matrix (the record plus 0x10).
//! `MultiSplineModifier_v23` (0x35ab60) answers the animation matrices of `item`: for the
//! modifier's own record the node's `hasAnimMats()` (slot 26, whole `v0`: zero answers zero)
//! then its `getAnimMats()` (slot 27, the record and node read again after the first call, the
//! callee's whole `v0` handed back); for any other record the modifier's own matrices
//! (+0x38) are filled through the node's `makeAnimMats(record matrix, matrices)` (slot 33) and
//! the pointer is read again for the answer. `Floating_v29` (0x361800) is `getMatrices()` plus
//! the index: the cache (+0x74) refreshed through slot 51 when the stale bit is set, then the
//! matrix `index * 0x40` further (the cache pointer read after the call). The leaf
//! `AnimObject_GetNodeIntersectMatrix` (0x34e320) answers the frame table's (+0x48) entry
//! `index * 0xd0 + 0x90`, the engine's identity matrix (0x4ff1a0) without a table.
//! Typed callers take the matrix's rows by value from the core `node_intersect_matrix` (the
//! typed `FrameMatrix` when one lives there) instead of the pointer.
//!
//! Not reproduced on purpose: cycle charges, stack frames and saved registers; the stale
//! `a1`..`a3` / `t0`..`t3` the old bodies leave for callees that do not read them (every callee
//! behind these slots reads `a0` only, and `a0`..`a2` for slot 33; the typed side passes
//! zeros); the `a0` / `LO` / `HI` the three-operand `mult` of `AnimObject_GetNodeIntersectMatrix`
//! clobbers (compiled callers never read them after a call); the FPU leftovers (none of these
//! bodies touches the FPU or the VU0).

use crate::abi::{addu, arg, arg64, ret, set_ret};
use crate::call::{JOB_RA, Unwound, VSlot, call_ptr};
use crate::transform_modifiers::MultiSplineModifier;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::obj_node::{node_flags, read_anim_node, read_frame_matrix};

type R<T> = Result<T, Unwound>;

// --- Guest layouts. ----------------------------------------------------------------------------

/// The v-table entries (8 bytes each: a signed halfword `this` adjustment, a padding halfword,
/// the method): the modifier's `updateTransform()`, the node's `getMatrix()`, `hasAnimMats()`,
/// `getAnimMats()` and `makeAnimMats(root, matrices)`, and the floating node's matrix cache
/// refresh.
const VT_UPDATE_TRANSFORM: u32 = 3 * 8;
const VT_GET_MATRIX: u32 = 24 * 8;
const VT_HAS_ANIM_MATS: u32 = 26 * 8;
const VT_GET_ANIM_MATS: u32 = 27 * 8;
const VT_SET_MATRIX: u32 = 33 * 8;
const VT_UPDATE_MATRICES: u32 = 51 * 8;

/// A modifier object starts with its v-table pointer.
const OBJECT_VTABLE: u32 = 0x00;

/// `tInstanceRecord`: the active node (an object with its v-table pointer at +0xc) and the
/// record's own matrix.
const INST_NODE: u32 = 0x0c;
const INST_MATRIX: u32 = 0x10;
const NODE_VTABLE: u32 = 0x0c;

/// A `cFloatingNode`: the v-table pointer, the flags (bit 0: the matrices are out of date) and
/// the matrix cache pointer.
const FLOATING_VTABLE: u32 = 0x0c;
const FLOATING_MATRICES: u32 = 0x74;
const FLAG_STALE: u64 = 0x0001;
/// One matrix of the cache: `index << 6`.
const MATRIX_SHIFT: u32 = 6;

/// A `cAnimNode`: the table of the per-mesh animation frames (`cMeshAnimFrame`, 0xd0 each, the
/// intersect matrix at +0x90) and the engine's identity matrix `t4mat_Identity` (the answer
/// without a table, `0x500000 - 0xe60`).
#[cfg(test)]
const ANIM_FRAMES: u32 = 0x48;
const FRAME_SIZE: u32 = 0xd0;
const FRAME_MATRIX: u32 = 0x90;
const IDENTITY_MATRIX: u32 = 0x004f_f1a0;

/// A `cRollerModifier`: its root transform is the matrix at +0x240.
const ROLLER_MATRIX: u32 = 0x240;

// --- Helpers. ----------------------------------------------------------------------------------

/// Call the guest function at `f` with the whole registers `a` (`a0`..`a3`; the registers `a`
/// does not reach are zeroed, so nothing stale gets through); its whole `v0`.
fn call_regs(c: &mut Cpu, f: u32, a: &[u64]) -> R<u64> {
    for (i, reg) in [A0, A1, A2, A3].into_iter().enumerate() {
        c.g[reg][0] = a.get(i).copied().unwrap_or(0);
    }
    call_ptr(c, f, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// Call the virtual method at `off` of the v-table `vtable` for `object` (`this` adjusted by the
/// slot's signed delta) with the whole arguments `a` after `this`; its whole `v0`.
fn call_virtual(c: &mut Cpu, vtable: u64, off: u32, object: u64, a: &[u64]) -> R<u64> {
    let slot = VSlot::read(c, vtable, off);
    let mut regs = [0u64; 4];
    regs[0] = slot.this(object);
    regs[1..=a.len()].copy_from_slice(a);
    call_regs(c, slot.func as u32, &regs[..=a.len()])
}

/// Finish a function with a result: the whole 64-bit `v0` and the caller's return address back
/// (nothing if a callee unwound).
fn done64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// The active node of the instance record `record` and the node's v-table pointer (two reads,
/// in this order).
fn active_node(c: &mut Cpu, record: u64) -> (u64, u64) {
    let node = c.lw((record as u32).wrapping_add(INST_NODE));
    let vtable = c.lw((node as u32).wrapping_add(NODE_VTABLE));
    (node, vtable)
}

// --- cMultiSplineModifier. ---------------------------------------------------------------------

/// `Matrix* cMultiSplineModifier::getRootTransform(tInstanceRecord* item)` (0x35aaf0, slot 19):
/// the nodes brought up to date first (slot 3, `this` only) when the dirty word is set; then, for
/// the modifier's own record (read after the update, compared as whole registers), the node's
/// `getMatrix()` (slot 24, `this` only, the callee's whole `v0` handed back), for any other
/// record the pointer to the record's own matrix (the record plus 0x10 from its low word).
pub fn multi_spline_modifier_get_root_transform_for(c: &mut Cpu, this: u64, item: u64) -> R<u64> {
    let obj = this as u32;
    if sx(c.read_object(obj, |m: &MultiSplineModifier| m.dirty)) != 0 {
        let vtable = c.lw(obj.wrapping_add(OBJECT_VTABLE));
        call_virtual(c, vtable, VT_UPDATE_TRANSFORM, this, &[])?;
    }
    if item != sx(c.read_object(obj, |m: &MultiSplineModifier| m.instance)) {
        return Ok(sx((item as u32).wrapping_add(INST_MATRIX)));
    }
    let (node, vtable) = active_node(c, item);
    call_virtual(c, vtable, VT_GET_MATRIX, node, &[])
}

/// `Matrix* cMultiSplineModifier::getAnimMats(tInstanceRecord* item)` (0x35ab60, slot 23): for
/// the modifier's own record the node's `hasAnimMats()` (slot 26, `this` only, a whole-register
/// zero test: zero answers zero), then, with the record and the node read again, its
/// `getAnimMats()` (slot 27, `this` only, whole `v0` handed back); for any other record the
/// node of the modifier's record gets `makeAnimMats(record matrix, matrices)` (slot 33: the
/// record's matrix pointer and the whole word at +0x38) and the answer is that word, read again.
pub fn multi_spline_modifier_get_anim_mats(c: &mut Cpu, this: u64, item: u64) -> R<u64> {
    let obj = this as u32;
    let current = sx(c.read_object(obj, |m: &MultiSplineModifier| m.instance));
    if item == current {
        let (node, vtable) = active_node(c, item);
        if call_virtual(c, vtable, VT_HAS_ANIM_MATS, node, &[])? == 0 {
            return Ok(0);
        }
        let current = sx(c.read_object(obj, |m: &MultiSplineModifier| m.instance));
        let (node, vtable) = active_node(c, current);
        return call_virtual(c, vtable, VT_GET_ANIM_MATS, node, &[]);
    }
    let node = c.lw((current as u32).wrapping_add(INST_NODE));
    let root = sx((item as u32).wrapping_add(INST_MATRIX));
    let matrices = sx(c.read_object(obj, |m: &MultiSplineModifier| m.anim_mats));
    let vtable = c.lw((node as u32).wrapping_add(NODE_VTABLE));
    call_virtual(c, vtable, VT_SET_MATRIX, node, &[root, matrices])?;
    Ok(sx(c.read_object(obj, |m: &MultiSplineModifier| m.anim_mats)))
}

// --- cFloatingNode and cAnimNode. --------------------------------------------------------------

/// `Matrix* cFloatingNode::getAnimMat(int index)` (0x361800, slot 29): the matrix cache (+0x74),
/// first refreshed through the node's own slot 51 (`this` only) when the stale bit is set, plus
/// `index * 0x40` (the low word, wrapped, sign-extended). The cache pointer is read after the
/// call.
pub fn floating_get_anim_mat(c: &mut Cpu, this: u64, index: u64) -> R<u64> {
    let obj = this as u32;
    if u64::from(node_flags(c, obj)) & FLAG_STALE != 0 {
        let vtable = c.lw(obj.wrapping_add(FLOATING_VTABLE));
        call_virtual(c, vtable, VT_UPDATE_MATRICES, this, &[])?;
    }
    let cache = c.lw(obj.wrapping_add(FLOATING_MATRICES));
    Ok(addu(cache, ((index as u32) << MATRIX_SHIFT) as u64))
}

/// `void* cAnimNode::getFrameMat(int node)` (0x34e320): the intersect matrix of the animation
/// frame `node` (the frame table at +0x48, 0xd0 bytes a frame, the matrix at +0x90 of it, the
/// product wrapped to 32 bits like the machine's `mult`), the identity matrix without a table.
pub fn anim_object_get_node_intersect_matrix(c: &mut Cpu, this: u32, node: u32) -> u32 {
    match frame_of(c, this, node) {
        Some(frame) => frame.wrapping_add(FRAME_MATRIX),
        None => IDENTITY_MATRIX,
    }
}

/// The mesh frame `node` of the frame table of `this` (the product wrapped to 32 bits), `None`
/// without a table.
fn frame_of(c: &mut Cpu, this: u32, node: u32) -> Option<u32> {
    let frames = read_anim_node(c, this, |a| a.anim_frames);
    if frames == 0 {
        return None;
    }
    Some(frames.wrapping_add(node.wrapping_mul(FRAME_SIZE)))
}

/// The value core of [`anim_object_get_node_intersect_matrix`] for typed callers: the four rows
/// (float bits) of the matrix it points at. The frame's [`FrameMatrix`] is read typed when one
/// lives there, else its guest words; without a frame table the engine's identity matrix in
/// rodata (guest words).
///
/// [`FrameMatrix`]: ssx3_game_base::obj_node::FrameMatrix
pub fn node_intersect_matrix(c: &mut Cpu, this: u32, node: u32) -> [[u32; 4]; 4] {
    let words: [u32; 16] = match frame_of(c, this, node) {
        Some(frame) => read_frame_matrix(c, frame, |f| f.matrix.map(f32::to_bits)),
        None => {
            let mut words = [0; 16];
            for (i, w) in words.iter_mut().enumerate() {
                *w = c.bus.read32(IDENTITY_MATRIX + 4 * i as u32);
            }
            words
        }
    };
    std::array::from_fn(|r| std::array::from_fn(|k| words[4 * r + k]))
}

// --- The one-line modifier methods. ------------------------------------------------------------

/// `bool cMagnetModifier::hasIntersect() const` (0x361a20, slot 20): always.
pub fn magnet_modifier_has_intersect() -> bool {
    true
}

/// `Matrix* cRollerModifier::getRootTransform()` (0x361d30, slot 18): the matrix at +0x240, a
/// pointer into the object.
pub fn roller_modifier_get_root_transform(this: u32) -> u32 {
    this.wrapping_add(ROLLER_MATRIX)
}

/// `Matrix* cRollerModifier::getRootTransform(tInstanceRecord*)` (0x361d38, slot 19): the same
/// matrix; the record is not looked at.
pub fn roller_modifier_get_root_transform_for(this: u32, _item: u32) -> u32 {
    roller_modifier_get_root_transform(this)
}

// --- Adapters. ---------------------------------------------------------------------------------

fn a_multi_spline_modifier_get_root_transform_for(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = multi_spline_modifier_get_root_transform_for(c, arg64(c, 0), arg64(c, 1));
    done64(c, ra, r);
}

fn a_multi_spline_modifier_get_anim_mats(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = multi_spline_modifier_get_anim_mats(c, arg64(c, 0), arg64(c, 1));
    done64(c, ra, r);
}

fn a_floating_get_anim_mat(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = floating_get_anim_mat(c, arg64(c, 0), arg64(c, 1));
    done64(c, ra, r);
}

fn a_anim_object_get_node_intersect_matrix(c: &mut Cpu) {
    let v = anim_object_get_node_intersect_matrix(c, arg(c, 0), arg(c, 1));
    set_ret(c, v);
    ret(c);
}

fn a_magnet_modifier_has_intersect(c: &mut Cpu) {
    set_ret(c, u32::from(magnet_modifier_has_intersect()));
    ret(c);
}

fn a_roller_modifier_get_root_transform(c: &mut Cpu) {
    let v = roller_modifier_get_root_transform(arg(c, 0));
    set_ret(c, v);
    ret(c);
}

fn a_roller_modifier_get_root_transform_for(c: &mut Cpu) {
    let v = roller_modifier_get_root_transform_for(arg(c, 0), arg(c, 1));
    set_ret(c, v);
    ret(c);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0034_e320,
        a_anim_object_get_node_intersect_matrix,
        "AnimObject_GetNodeIntersectMatrix",
    ),
    (
        0x0035_aaf0,
        a_multi_spline_modifier_get_root_transform_for,
        "MultiSplineModifier_v19",
    ),
    (
        0x0035_ab60,
        a_multi_spline_modifier_get_anim_mats,
        "MultiSplineModifier_v23",
    ),
    (0x0036_1800, a_floating_get_anim_mat, "Floating_v29"),
    (
        0x0036_1a20,
        a_magnet_modifier_has_intersect,
        "MagnetModifier_v20",
    ),
    (
        0x0036_1d30,
        a_roller_modifier_get_root_transform,
        "RollerModifier_GetMatrix",
    ),
    (
        0x0036_1d38,
        a_roller_modifier_get_root_transform_for,
        "RollerModifier_v19",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, Rng, fill};

    // Guest offsets used to build the oracle fixtures.
    const MSM_DIRTY: u32 = 0x30;
    const MSM_ANIM_MATS: u32 = 0x38;
    const MSM_INSTANCE: u32 = 0x40;

    const SEEDS: u32 = 300;
    /// This list's gate word (the real bodies run when it is off) and magic.
    const GATE: u32 = DATA + 0x83c0;
    const MAGIC: u32 = 0x5e0a_003c;

    // Fake bookkeeping (scratch `DATA + 0x10000..0x40000`): the journal count, the call index at
    // which a fake unwinds, the mask of the fakes that answer (the others run the real leaf), the
    // call counter of each fake id, the outcome the wrappers store, the writes a fake makes after
    // journaling (`{address, value}` per id), the scripts (16 whole answers per id, `0x80` each)
    // and the journal (256 records of 0x100 bytes).
    const CNT: u32 = DATA + 0x1_0000;
    const UNWIND_AT: u32 = DATA + 0x1_0004;
    const ENABLED: u32 = DATA + 0x1_0008;
    const COUNTERS: u32 = DATA + 0x1_0010;
    const RESULT: u32 = DATA + 0x1_0100;
    const MUTATION: u32 = DATA + 0x1_0200;
    const SCRIPT: u32 = DATA + 0x1_1000;
    const JOURNAL: u32 = DATA + 0x3_0000;

    // The fakes: the multi-spline modifier's slot 3, the node's slot 24, slot 26 (the three real
    // leaves), slot 27 (the real leaf, the animated and the floating node's), slot 33 (the node,
    // animated and floating node's) and the floating node's slot 51.
    const ID_MSM_UPDATE: u32 = 1;
    const ID_GET_MATRIX: u32 = 2;
    const ID_HAS_NODE: u32 = 3;
    const ID_HAS_ANIM: u32 = 4;
    const ID_HAS_FLOAT: u32 = 5;
    const ID_ANIMS_NODE: u32 = 6;
    const ID_ANIMS_ANIM: u32 = 7;
    const ID_ANIMS_FLOAT: u32 = 8;
    const ID_SET_NODE: u32 = 9;
    const ID_SET_ANIM: u32 = 10;
    const ID_SET_FLOAT: u32 = 11;
    const ID_FLOAT_UPDATE: u32 = 12;

    // The virtual method targets (their override slots are hooked to the fakes), each the exact
    // implementation of its slot in the v-table of the class whose object the body hands it,
    // the registers each body consumes noted (read from the generated bodies).
    //   slot 3 of cMultiSplineModifier: 0x35a5d8 (`a0`; its body tail-calls the unbounded node
    //   update: always faked).
    //   slot 24 of every node table: 0x356078 (`a0`; chases the node's block: always faked).
    //   slot 26: 0x360990 (instance node, answers 0), 0x361090 (animated node, 1), 0x3617b0
    //   (floating node, 1): leaves, nothing read.
    //   slot 27: 0x360998 (instance node, a leaf answering 0), 0x361098 (animated node) and
    //   0x3617b8 (floating node): `a0`, and they refresh the matrix caches (always faked).
    //   slot 33: 0x350288 (instance node), 0x34dd18 (animated node), 0x34f120 (floating node):
    //   `a0`, `a1`, `a2` (their bodies are unbounded: always faked).
    //   slot 51 of cFloatingNode: 0x361858 (`a0`; calls slots 24 and 33: always faked).
    const FN_MSM_UPDATE: u32 = 0x0035_a5d8;
    const FN_GET_MATRIX: u32 = 0x0035_6078;
    const FN_HAS: [u32; 3] = [0x0036_0990, 0x0036_1090, 0x0036_17b0];
    const FN_ANIMS: [u32; 3] = [0x0036_0998, 0x0036_1098, 0x0036_17b8];
    const FN_SET: [u32; 3] = [0x0035_0288, 0x0034_dd18, 0x0034_f120];
    const FN_FLOAT_UPDATE: u32 = 0x0036_1858;
    /// The fake ids of slots 26, 27 and 33 by node class.
    const IDS_HAS: [u32; 3] = [ID_HAS_NODE, ID_HAS_ANIM, ID_HAS_FLOAT];
    const IDS_ANIMS: [u32; 3] = [ID_ANIMS_NODE, ID_ANIMS_ANIM, ID_ANIMS_FLOAT];
    const IDS_SET: [u32; 3] = [ID_SET_NODE, ID_SET_ANIM, ID_SET_FLOAT];

    // The scene (all inside the scratch window): the multi-spline modifier with its v-table, two
    // instance records, two node objects, the three node v-tables (instance node, animated node,
    // floating node), the floating node with its two v-tables and the animated node's object.
    const MSM: u32 = DATA + 0x1_4000;
    const MVT: u32 = DATA + 0x1_4400;
    const ITEMS: [u32; 2] = [DATA + 0x1_4800, DATA + 0x1_4900];
    const NODES: [u32; 2] = [DATA + 0x1_4a00, DATA + 0x1_4b00];
    const NVT: [u32; 3] = [DATA + 0x1_5000, DATA + 0x1_5200, DATA + 0x1_5400];
    const FLOATING: u32 = DATA + 0x1_5800;
    const FVT: [u32; 2] = [DATA + 0x1_5a00, DATA + 0x1_5c00];
    const ANIM: u32 = DATA + 0x1_6000;

    /// The `this` adjustments: zero, positive, negative, and the halfword's extremes.
    const DELTAS: [i16; 8] = [0, 4, 0x10, 0x7ffc, -0x10, -0x8000, -4, 0x20];
    /// Whole-register answers of the fakes: mostly zero, low word zero with the upper word set,
    /// all ones, negative words, a pointer.
    const ANSWERS: [u64; 10] = [
        0,
        0,
        0,
        0x1_0000_0000,
        0xffff_ffff_0000_0000,
        !0,
        0x8000_0000,
        0xffff_ffff_8000_0000,
        0x1234_5678_9abc_def0,
        0x0080_5c40,
    ];

    fn put32(c: &mut Cpu, at: u32, v: u32) {
        c.bus.write32(at, v);
    }

    fn put64(c: &mut Cpu, at: u32, v: u64) {
        c.bus.write64(at, v);
    }

    fn word64(r: &mut Rng) -> u64 {
        ((r.next_u32() as u64) << 32) | r.next_u32() as u64
    }

    fn pick<T: Copy>(r: &mut Rng, of: &[T]) -> T {
        of[r.next_u32() as usize % of.len()]
    }

    /// An argument register for the low word `v`: sign-extended, one time in four with a random
    /// upper half (the bodies use the low word of a pointer argument only).
    fn junk(r: &mut Rng, v: u32) -> u64 {
        match r.next_u32() % 4 {
            0 => (r.next_u32() as u64) << 32 | v as u64,
            _ => sx(v),
        }
    }

    // --- The fakes (gated by `GATE`: the real bodies run when it is off, and for the ids the
    // fixture leaves out of `ENABLED`). -------------------------------------------------------------

    // One journal record (0x100 bytes): the fake's id and the first `a` of `a0`..`a3` its real
    // callee reads (whole 64 bits; the others are not recorded: a stale register the callee never
    // reads may differ). The two sides must write the same record.
    fn journal(c: &mut Cpu, id: u32, a: usize) -> u32 {
        let n = c.bus.read32(CNT);
        c.bus.write32(CNT, n.wrapping_add(1));
        let at = JOURNAL + 0x100 * (n % 256);
        c.bus.write64(at, id as u64);
        for i in 0..4 {
            let v = if i < a { c.g[A0 + i][0] } else { 0 };
            c.bus.write64(at + 8 + 8 * i as u32, v);
        }
        n
    }

    // A fake call: journal the registers the real callee consumes, take the next scripted whole
    // answer, make the write the fixture asked for (a callee that changes a field, a v-table
    // pointer or a v-table entry), return (or unwind at the chosen call index).
    fn behave(c: &mut Cpu, id: u32) {
        let a = if IDS_SET.contains(&id) { 3 } else { 1 };
        let cnt = journal(c, id, a);
        let n = c.bus.read32(COUNTERS + 4 * id);
        c.bus.write32(COUNTERS + 4 * id, n.wrapping_add(1));
        let v = c.bus.read64(SCRIPT + 0x80 * id + 8 * (n % 16));
        let write = MUTATION + 0x10 * id;
        let (to, with) = (c.bus.read32(write), c.bus.read32(write + 4));
        if to != 0 {
            crate::difftest::store32(c, to, with);
        }
        c.g[V0][0] = v;
        c.pc = if cnt == c.bus.read32(UNWIND_AT) {
            0xdead_0000
        } else {
            c.g[RA][0] as u32
        };
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident $id:expr;)*) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC || (c.bus.read32(ENABLED) >> $id) & 1 == 0 {
                        return fall_back(c, prev_cell($name), ssx3_ee::$shard::$gen);
                    }
                    behave(c, $id)
                }
            )*

            // Hook the fakes into the override slots (once per process) and open the gate for
            // this machine.
            fn arm(c: &mut Cpu) {
                $(hook(ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)), $name, prev_cell($name));)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_msm_update s11 OVERRIDE_0035A5D8 f_0035a5d8__generated ID_MSM_UPDATE;
        fake_get_matrix s11 OVERRIDE_00356078 f_00356078__generated ID_GET_MATRIX;
        fake_has_node s12 OVERRIDE_00360990 f_00360990__generated ID_HAS_NODE;
        fake_has_anim s12 OVERRIDE_00361090 f_00361090__generated ID_HAS_ANIM;
        fake_has_float s12 OVERRIDE_003617B0 f_003617b0__generated ID_HAS_FLOAT;
        fake_anims_node s12 OVERRIDE_00360998 f_00360998__generated ID_ANIMS_NODE;
        fake_anims_anim s12 OVERRIDE_00361098 f_00361098__generated ID_ANIMS_ANIM;
        fake_anims_float s12 OVERRIDE_003617B8 f_003617b8__generated ID_ANIMS_FLOAT;
        fake_set_node s11 OVERRIDE_00350288 f_00350288__generated ID_SET_NODE;
        fake_set_anim s11 OVERRIDE_0034DD18 f_0034dd18__generated ID_SET_ANIM;
        fake_set_float s11 OVERRIDE_0034F120 f_0034f120__generated ID_SET_FLOAT;
        fake_float_update s12 OVERRIDE_00361858 f_00361858__generated ID_FLOAT_UPDATE;
    }

    // --- The fixtures. ---------------------------------------------------------------------------

    // Open the gate, let the fakes in `ids` answer on half of the seeds each (the real leaves run
    // for the others), those in `always` on all, and on one seed in four make the fake call with
    // the index 0..3 unwind.
    fn arm_random(c: &mut Cpu, r: &mut Rng, ids: &[u32], always: &[u32]) {
        arm(c);
        c.bus.write32(CNT, 0);
        let mut mask = 0;
        for &id in always {
            mask |= 1 << id;
        }
        for &id in ids {
            if r.next_u32() % 2 == 0 {
                mask |= 1 << id;
            }
        }
        put32(c, ENABLED, mask);
        let at = if r.next_u32() % 4 == 0 {
            r.next_u32() % 4
        } else {
            u32::MAX
        };
        put32(c, UNWIND_AT, at);
    }

    // Make fake `id` write `value` to `addr` after it is journaled (and let it answer).
    fn mutate(c: &mut Cpu, id: u32, addr: u32, value: u32) {
        put32(c, MUTATION + 0x10 * id, addr);
        put32(c, MUTATION + 0x10 * id + 4, value);
        let mask = c.bus.read32(ENABLED);
        put32(c, ENABLED, mask | 1 << id);
    }

    // [`mutate`] for every fake of `ids`.
    fn mutate_all(c: &mut Cpu, ids: &[u32], addr: u32, value: u32) {
        for &id in ids {
            mutate(c, id, addr, value);
        }
    }

    // The scripted whole answers of fake `id`.
    fn script(c: &mut Cpu, r: &mut Rng, id: u32) {
        for n in 0..16 {
            let v = pick(r, &ANSWERS);
            put64(c, SCRIPT + 0x80 * id + 8 * n, v);
        }
    }

    // One v-table entry `{ short delta; short noise; fn }` at `vt + off`: the adjustment from
    // `DELTAS`, noise in the padding halfword.
    fn slot(c: &mut Cpu, r: &mut Rng, vt: u32, off: u32, func: u32) {
        let delta = pick(r, &DELTAS);
        let noise = r.next_u32() >> 16;
        put32(c, vt + off, delta as u16 as u32 | noise << 16);
        put32(c, vt + off + 4, func);
    }

    // The three node v-tables: random words, then the slots the bodies call, each class with its
    // own methods.
    fn node_tables(c: &mut Cpu, r: &mut Rng) {
        for (k, vt) in NVT.into_iter().enumerate() {
            fill(c, r, vt, 0x80);
            slot(c, r, vt, VT_GET_MATRIX, FN_GET_MATRIX);
            slot(c, r, vt, VT_HAS_ANIM_MATS, FN_HAS[k]);
            slot(c, r, vt, VT_GET_ANIM_MATS, FN_ANIMS[k]);
            slot(c, r, vt, VT_SET_MATRIX, FN_SET[k]);
        }
    }

    // The wrappers store the outcome the oracle compares (it compares RAM, not registers): the
    // whole `v0`, where the function went, and the stack and return registers once it returned
    // (an unwound body leaves them in its own state).
    macro_rules! wrapped {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                let ra = c.g[RA][0];
                ($f)(c);
                let (v0, pc, sp, ra_now) = (c.g[V0][0], c.pc, c.g[SP][0], c.g[RA][0]);
                put64(c, RESULT, v0);
                put64(c, RESULT + 8, pc as u64);
                if pc == ra as u32 {
                    put64(c, RESULT + 0x10, sp);
                    put64(c, RESULT + 0x18, ra_now);
                }
            }
        };
    }

    // A scrambled machine at `entry`, no fake unwinding unless the fixture arms one, then `fix`.
    fn run(entry: u32, old: fn(&mut Cpu), typed: fn(&mut Cpu), fix: &dyn Fn(&mut Cpu, &mut Rng)) {
        fakes::boundary_mapped(
            old,
            typed,
            SEEDS,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
                c.pc = entry;
                put32(c, UNWIND_AT, u32::MAX);
                fix(c, &mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- The multi-spline modifier. --------------------------------------------------------------

    // The modifier: its v-table at +0 (slot 3 the real implementation, faked), the dirty word at
    // +0x30 (zero, one, a word with only bit 31 or all ones, a word that is zero in its low
    // halfword only), the matrices word and the instance record (one of the two, at +0x40); the
    // records, their nodes (random one of the two) and the nodes' v-tables (random one of the
    // three). Answers the index of the modifier's record.
    fn msm_scene(c: &mut Cpu, r: &mut Rng) -> usize {
        fill(c, r, MSM, 0x30);
        fill(c, r, MVT, 0x20);
        slot(c, r, MVT, VT_UPDATE_TRANSFORM, FN_MSM_UPDATE);
        put32(c, MSM + OBJECT_VTABLE, MVT);
        let dirty = pick(r, &[0, 0, 1, 0x8000_0000, 0xffff_ffff, 0x1_0000, 0x10]);
        put32(c, MSM + MSM_DIRTY, dirty);
        let current = (r.next_u32() % 2) as usize;
        put32(c, MSM + MSM_INSTANCE, ITEMS[current]);
        for item in ITEMS {
            fill(c, r, item, 0x40);
            let node = pick(r, &NODES);
            put32(c, item + INST_NODE, node);
        }
        for node in NODES {
            fill(c, r, node, 0x40);
            let vt = pick(r, &NVT);
            put32(c, node + NODE_VTABLE, vt);
        }
        node_tables(c, r);
        current
    }

    // The record argument: the modifier's own record (most seeds), one with only the low word of
    // it (the upper half random: the compare is a whole register one), the other record, a node
    // address, a random register.
    fn item_arg(r: &mut Rng, current: usize) -> u64 {
        match r.next_u32() % 7 {
            0..=2 => sx(ITEMS[current]),
            3 => (r.next_u32() as u64) << 32 | ITEMS[current] as u64,
            4 => sx(ITEMS[1 - current]),
            5 => sx(pick(r, &NODES)),
            _ => word64(r),
        }
    }

    // `this` and the record (the other argument registers keep the machine's scrambled values).
    fn msm_args(c: &mut Cpu, r: &mut Rng, current: usize) {
        c.g[A0][0] = junk(r, MSM);
        c.g[A1][0] = item_arg(r, current);
    }

    wrapped!(old_msm_root, ssx3_ee::s11::f_0035aaf0__generated);
    wrapped!(
        typed_msm_root,
        a_multi_spline_modifier_get_root_transform_for
    );

    // Branches: dirty word zero (no call) and non-zero (slot 3 first, `this` plus the adjustment,
    // `a0` only: the callee must not be given `a1`; on one seed in three the fake changes the
    // modifier's record, the record's node or the node's v-table, which the body reads after
    // the call); the record compared with the modifier's own as a whole register (the low-word
    // twin and every other record answer the record's matrix: the record plus 0x10 from its low
    // word, nothing else called); the modifier's own record: slot 24 of the node's v-table
    // (read after the update, the neighbouring slots hold other methods, the adjustment zero,
    // positive, negative or a halfword extreme), `this` of the node plus the adjustment, `a0`
    // only, the callee's whole answer handed back (low word zero with the upper word set,
    // all ones, a pointer); on one armed seed in four a callee unwinds.
    #[test]
    fn multi_spline_modifier_get_root_transform_for_boundary() {
        run(0x0035_aaf0, old_msm_root, typed_msm_root, &|c, r| {
            let current = msm_scene(c, r);
            script(c, r, ID_GET_MATRIX);
            arm_random(c, r, &[], &[ID_MSM_UPDATE, ID_GET_MATRIX]);
            let node = c.bus.read32(ITEMS[current] + INST_NODE);
            let vt = c.bus.read32(node + NODE_VTABLE);
            let other = (r.next_u32() % 2) as usize;
            let word = pick(r, &NVT);
            match r.next_u32() % 6 {
                0 => mutate(c, ID_MSM_UPDATE, MSM + MSM_INSTANCE, ITEMS[1 - current]),
                1 => mutate(c, ID_MSM_UPDATE, ITEMS[current] + INST_NODE, NODES[other]),
                2 => mutate(c, ID_MSM_UPDATE, node + NODE_VTABLE, word),
                3 => mutate(c, ID_MSM_UPDATE, vt + VT_GET_MATRIX, 0xffff_fff8),
                _ => {}
            }
            msm_args(c, r, current);
            crate::difftest::adopt_stale::<MultiSplineModifier>(c, MSM);
        });
    }

    wrapped!(old_msm_anims, ssx3_ee::s11::f_0035ab60__generated);
    wrapped!(typed_msm_anims, a_multi_spline_modifier_get_anim_mats);

    // Branches: the record the modifier's own (a whole-register compare, as for slot 19): slot 26
    // of the node's v-table, `this` of the node plus the adjustment, `a0` only (the real leaf
    // or, on half of the seeds, the fake with a whole answer: a zero test on the whole `v0`, so
    // low word zero with the upper word set is non-zero); zero answers zero with nothing else
    // called; non-zero: the modifier's record, its node and the node's v-table read again (one
    // seed in four the slot-26 fake changes the record, the node or the v-table pointer, or
    // the slot-27 entry the v-table holds), slot 27 called with `this` of that node plus its
    // adjustment, `a0` only, its whole answer handed back. Any other record: the modifier's
    // record's node (not the argument's) gets slot 33 `this` plus the adjustment, the argument's
    // low word plus 0x10 (sign-extended) and the whole word at +0x38 (sign-extended), and the
    // answer is the word at +0x38 read after the call (one seed in two the fake changes it); on
    // one armed seed in four a callee unwinds.
    #[test]
    fn multi_spline_modifier_get_anim_mats_boundary() {
        run(0x0035_ab60, old_msm_anims, typed_msm_anims, &|c, r| {
            let current = msm_scene(c, r);
            for id in IDS_HAS.into_iter().chain(IDS_ANIMS).chain(IDS_SET) {
                script(c, r, id);
            }
            let always = [
                ID_ANIMS_ANIM,
                ID_ANIMS_FLOAT,
                ID_SET_NODE,
                ID_SET_ANIM,
                ID_SET_FLOAT,
            ];
            arm_random(
                c,
                r,
                &[ID_HAS_NODE, ID_HAS_ANIM, ID_HAS_FLOAT, ID_ANIMS_NODE],
                &always,
            );
            let node = c.bus.read32(ITEMS[current] + INST_NODE);
            let vt = c.bus.read32(node + NODE_VTABLE);
            let other = (r.next_u32() % 2) as usize;
            let table = pick(r, &NVT);
            let func = pick(r, &FN_ANIMS);
            let word = r.next_u32();
            match r.next_u32() % 8 {
                0 => mutate_all(c, &IDS_HAS, MSM + MSM_INSTANCE, ITEMS[1 - current]),
                1 => mutate_all(c, &IDS_HAS, ITEMS[current] + INST_NODE, NODES[other]),
                2 => mutate_all(c, &IDS_HAS, node + NODE_VTABLE, table),
                3 => mutate_all(c, &IDS_HAS, vt + VT_GET_ANIM_MATS + 4, func),
                4 | 5 => mutate_all(c, &IDS_SET, MSM + MSM_ANIM_MATS, word),
                _ => {}
            }
            msm_args(c, r, current);
            crate::difftest::adopt_stale::<MultiSplineModifier>(c, MSM);
        });
    }

    // --- Floating_v29. ---------------------------------------------------------------------------

    wrapped!(old_floating_mat, ssx3_ee::s12::f_00361800__generated);
    wrapped!(typed_floating_mat, a_floating_get_anim_mat);

    // The index: zero, small, the values whose `<< 6` reaches the sign bit and drops out of the
    // word, negative, and with an upper half (the body uses the low word of the register).
    const INDICES: [u64; 12] = [
        0,
        1,
        2,
        7,
        0x03ff_ffff,
        0x0400_0000,
        0x7fff_ffff,
        0x8000_0000,
        0xffff_ffff,
        !0,
        0x1_0000_0003,
        0x0fff_ffff_0000_0005,
    ];

    // Branches: the stale bit (bit 0 of the halfword at +0x12) clear (the cache pointer at +0x74
    // plus `index << 6`, nothing called) and set (slot 51 of the node's own v-table at +0xc,
    // `this` plus the adjustment, `a0` only: the callee must not be given the index; the cache
    // pointer read after the call: one seed in three the fake changes it); the sum wraps in 32
    // bits and is sign-extended from bit 31 (a random cache word, indices that overflow the
    // shift); on one armed seed in four the callee unwinds.
    #[test]
    fn floating_get_anim_mat_boundary() {
        run(
            0x0036_1800,
            old_floating_mat,
            typed_floating_mat,
            &|c, r| {
                for vt in FVT {
                    fill(c, r, vt, 0x80);
                    slot(c, r, vt, VT_UPDATE_MATRICES, FN_FLOAT_UPDATE);
                }
                fill(c, r, FLOATING, 0x40);
                put32(c, FLOATING + FLOATING_VTABLE, pick(r, &FVT));
                let w = r.next_u32();
                let w = if r.next_u32() % 2 == 0 {
                    w | 0x1_0000
                } else {
                    w & !0x1_0000
                };
                put32(c, FLOATING + 0x10, w);
                arm_random(c, r, &[], &[ID_FLOAT_UPDATE]);
                if r.next_u32() % 3 == 0 {
                    let w = r.next_u32();
                    mutate(c, ID_FLOAT_UPDATE, FLOATING + FLOATING_MATRICES, w);
                }
                c.g[A0][0] = junk(r, FLOATING);
                c.g[A1][0] = match r.next_u32() % 4 {
                    0 => word64(r),
                    _ => pick(r, &INDICES),
                };
            },
        );
    }

    // --- AnimObject_GetNodeIntersectMatrix. ------------------------------------------------------

    wrapped!(old_node_matrix, ssx3_ee::s11::f_0034e320__generated);
    wrapped!(typed_node_matrix, a_anim_object_get_node_intersect_matrix);

    // Branches (a pure leaf: no calls): the frame table word at +0x48 zero (the identity matrix
    // at 0x4ff1a0, whatever the index) and non-zero (table + `index * 0xd0` + 0x90: the product
    // wraps in 32 bits, the index is a signed word with a random upper half that must not
    // count, the table words include ones whose sum crosses bit 31 and 2^32).
    #[test]
    fn anim_object_get_node_intersect_matrix_boundary() {
        run(0x0034_e320, old_node_matrix, typed_node_matrix, &|c, r| {
            fill(c, r, ANIM, 0x40);
            let table = match r.next_u32() % 5 {
                0 | 1 => 0,
                2 => r.next_u32(),
                _ => pick(
                    r,
                    &[
                        0x0081_6800,
                        0x7fff_ff00,
                        0x8000_0000,
                        0xffff_ff00,
                        0xffff_fff0,
                    ],
                ),
            };
            put32(c, ANIM + ANIM_FRAMES, table);
            c.g[A0][0] = junk(r, ANIM);
            c.g[A1][0] = match r.next_u32() % 3 {
                0 => word64(r),
                _ => pick(
                    r,
                    &[
                        0,
                        1,
                        2,
                        5,
                        0x13a0,
                        0x4000_0000,
                        0x7fff_ffff,
                        0x8000_0000,
                        0xffff_ffff,
                        !0,
                        0x1_0000_0003,
                        0xffff_ffff_0000_0002,
                    ],
                ),
            };
        });
    }

    // --- The value core `node_intersect_matrix`. -------------------------------------------------

    /// Four mesh frames (0xd0 each) for the core's fixture: their matrices at +0x90.
    const FRAMES: u32 = DATA + 0x1_8000;
    /// Where both sides store the matrix rows (the generated getter's answer followed through).
    const ROWS: u32 = RESULT + 0x20;

    // The old side follows the generated getter's pointer and stores the 0x40 bytes it points
    // at; the typed side stores the core's rows. The core answers no pointer: `v0` is zeroed on
    // both sides.
    fn old_node_rows(c: &mut Cpu) {
        let ra = c.g[RA][0];
        ssx3_ee::s11::f_0034e320__generated(c);
        if c.pc == ra as u32 {
            let at = c.g[V0][0] as u32;
            for i in 0..16 {
                let w = c.bus.read32(at.wrapping_add(4 * i));
                put32(c, ROWS + 4 * i, w);
            }
            c.g[V0][0] = 0;
        }
    }

    fn typed_node_rows(c: &mut Cpu) {
        let ra = c.g[RA][0];
        let rows = node_intersect_matrix(c, arg(c, 0), arg(c, 1));
        for (i, w) in rows.as_flattened().iter().enumerate() {
            put32(c, ROWS + 4 * i as u32, *w);
        }
        c.g[V0][0] = 0;
        c.pc = ra as u32;
    }

    // Branches: no frame table (the identity rows from rodata, written by the fixture) and a
    // table of four frames (index 0..3 with a random upper half that must not count), each
    // frame matrix a guest one or, on half the seeds, a live `FrameMatrix` (its block stale).
    #[test]
    fn node_intersect_matrix_boundary() {
        run(0x0034_e320, old_node_rows, typed_node_rows, &|c, r| {
            fill(c, r, ANIM, 0x40);
            fill(c, r, IDENTITY_MATRIX, 16);
            fill(c, r, FRAMES, 4 * FRAME_SIZE / 4);
            let table = if r.next_u32() % 3 == 0 { 0 } else { FRAMES };
            put32(c, ANIM + ANIM_FRAMES, table);
            c.g[A0][0] = junk(r, ANIM);
            let index = r.next_u32() % 4;
            c.g[A1][0] = junk(r, index);
            if r.next_u32() % 2 == 0 {
                for k in 0..4 {
                    crate::difftest::adopt_stale::<ssx3_game_base::obj_node::FrameMatrix>(
                        c,
                        FRAMES + k * FRAME_SIZE,
                    );
                }
            }
        });
    }

    // --- The one-line methods. -------------------------------------------------------------------

    wrapped!(old_magnet_has, ssx3_ee::s12::f_00361a20__generated);
    wrapped!(typed_magnet_has, a_magnet_modifier_has_intersect);

    // A pure leaf with no branch: the answer is one whatever the (scrambled) argument registers
    // hold; nothing else is written.
    #[test]
    fn magnet_modifier_has_intersect_boundary() {
        run(0x0036_1a20, old_magnet_has, typed_magnet_has, &|_, _| {});
    }

    wrapped!(old_roller_root, ssx3_ee::s12::f_00361d30__generated);
    wrapped!(typed_roller_root, a_roller_modifier_get_root_transform);
    wrapped!(old_roller_root_for, ssx3_ee::s12::f_00361d38__generated);
    wrapped!(
        typed_roller_root_for,
        a_roller_modifier_get_root_transform_for
    );

    // `this` for the roller leaves: ordinary pointers and the ones whose `+ 0x240` crosses bit 31
    // and wraps past 2^32 (the answer is the low word's sum, sign-extended; the upper half of the
    // register does not count).
    fn roller_this(c: &mut Cpu, r: &mut Rng) {
        let this = match r.next_u32() % 4 {
            0 => r.next_u32(),
            _ => pick(
                r,
                &[
                    0x0081_6800,
                    0x7fff_fdc0,
                    0x7fff_fdbf,
                    0xffff_fdc0,
                    0xffff_fdbf,
                    0,
                ],
            ),
        };
        c.g[A0][0] = junk(r, this);
    }

    // A pure leaf with no branch: the matrix at `this + 0x240`, nothing else written.
    #[test]
    fn roller_modifier_get_root_transform_boundary() {
        run(0x0036_1d30, old_roller_root, typed_roller_root, &|c, r| {
            roller_this(c, r);
        });
    }

    // As `RollerModifier_GetMatrix`; the record in `a1` is not looked at (whatever it holds).
    #[test]
    fn roller_modifier_get_root_transform_for_boundary() {
        run(
            0x0036_1d38,
            old_roller_root_for,
            typed_roller_root_for,
            &|c, r| {
                roller_this(c, r);
                c.g[A1][0] = word64(r);
            },
        );
    }
}
