//! `object_matrices`: native matrix getters and cache updates of the world objects
//! (`docs/plans/single-loop.md`, cluster n10, list `list-n10-object-matrices`): the modifier
//! `getRootTransform()` (slot 18) getters that bring their matrix up to date first,
//! `cMoveNode::getMatrix`, the matrix-cache refreshes of the object classes (slot 51), the
//! parent modifier's `updateTransform()` and the multi-spline modifier's node update.
//!
//! The objects, their v-tables and the matrix caches stay in guest RAM where the register-level
//! code still reads them, through the named offsets below; the position, parent, multi-spline and magnet
//! modifiers' words, dirty flags included, are typed (`transform_modifiers`). Virtual methods are
//! called through their slots as the old bodies did: the slot's signed halfword `this`
//! adjustment, the whole `v0` handed back where the body uses it. Reads that follow a call are
//! fresh reads (a callee may change the object, its v-table or a v-table entry); the one
//! v-table pointer the old `Floating_v51` keeps in a callee-saved register is read once there
//! (and its slot-33 adjustment before the first call, the slot-33 method after it), every other
//! body reads it again.
//!
//! The getters (`PositionModifier_GetMatrix`, `MagnetModifier_v18`, `SplineModifier_v18`,
//! `MultiSplineModifier_v18`) call slot 3 `updateTransform()` of the modifier when its dirty word
//! is set, `this` only: no body behind the slot reads `a1`. `MultiSplineModifier_v03` (the slot-3
//! method) is `MultiSplineModifier_UpdateNodes` (a tail call in the old body; a direct call).
//! The spline modifier's dirty word is its typed `RootTransformDirty`.
//! `ParentModifier_UpdateTransform` asks its parent object's `hasAnimMats()` (slot 26): with animation matrices the parent's matrix at
//! `index` (slot 29, a pointer; the four rows are copied to the matrix at +0x50), else
//! `Instance_GetNodeMatrix` fills it; then the translation row grows by the offset at +0x30
//! rotated by the matrix (`vel + M * offset`, VU lane order) and the dirty word is cleared.
//!
//! `MultiSplineModifier_UpdateNodes` spreads the nodes evenly over the path (`start + i *
//! length / count`, wrapped into `[0, length)`), evaluates the path at each (the value core
//! `spline_eval_segment` on the cursor at +0x48; the point is stored into the node's typed path
//! vectors, `MultiNodePath`), derives the yaw
//! (modes 2 and 3) and the pitch (modes 1 and 3) from the direction (`-atan(dy / dx)` and
//! `atan(dz / |dxy|)`, put into the right quadrant by `pi` or `+-pi/2`), writes the node object's
//! matrix (the rotation rows from the sines and cosines, the position) and, with a spin angle,
//! multiplies it by the rotation about the world up axis. The distance table is a Rust array
//! (the old frame held 256 words); the node objects, their matrices (#403: the renderer reads
//! them) and the key records stay in RAM. Guest reads and stores keep the old order (the node's
//! object may alias the node's state, which the matrix stores overwrite before the position is
//! copied: the matrix is lent, and the position read through the node's path part): the node
//! object array and the mode are read again after every path evaluation, the state array pointer
//! once.
//!
//! Whole registers: the pointers handed to callees and the answers of the slots are whole
//! registers (a pointer field is a sign-extended `lw`, `this + offset` arithmetic wraps on the
//! low word and sign-extends, like the machine's `addu`).
//!
//! Not reproduced on purpose: cycle charges, stack frames and saved registers; the dead stack
//! and bounce copies of the old bodies; the stale `a1`..`a3` / `t0`..`t3` the old bodies leave
//! for callees that do not read them (none is an argument of the interface; the typed side passes
//! zeros); the FPU leftovers and the VU0 status flags; a node count above 256, the node loop
//! outgrowing the distance table and a spin angle that turns non-zero while the nodes are updated
//! (the old frame holds garbage there: the machine stops with a message); the `f13` the old body
//! leaves for the sine, cosine and arc tangent calls (`sin(spin) * up.z` after the spin matrix),
//! which take `f12` only.
//!
//! VU0 state: the two bodies that do VU work, `ParentModifier_UpdateTransform` and
//! `MultiSplineModifier_UpdateNodes`, leave the VF registers and the accumulator they wrote (all
//! four lanes; Q, I and the VI registers are never written), as a register-level reader of slot
//! 3 might still depend on them (no such reader is proven absent). The typed math keeps its
//! values in Rust; `leave_vf` / `leave_acc` publish the final values where the old body wrote
//! them: `updateTransform` after its last call, `UpdateNodes` after each node's product (the
//! next node's callees clobber them as they did); the path evaluation publishes the segment's
//! (`object_spline_segment`). The other ten bodies run no VU code.

use crate::abi::{addu, arg64};
use crate::call::{JOB_RA, Unwound, VSlot, call_ptr};
use crate::mod_state::{block_of, transform_of};
use crate::object_spline_segment::spline_eval_segment;
use crate::ps2f::{FpuF32, Vec4, VuF32, lanes, vu0_scratch};
use crate::transform_modifiers::{
    MULTI_CURSOR_AT, MagnetModifier, MultiNodePath, MultiSplineModifier, NodeSquares, ParentPart,
    PositionModifier, read_node_path, read_spline_modifier, with_node_path,
};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::obj_node::{node_flags, node_instance, read_anim_node, set_node_flags};
use ssx3_game_base::scratch::lend;
use ssx3_game_base::world_tables::table_word;

type R<T> = Result<T, Unwound>;

/// Four VU lanes (x, y, z, w).
type V4 = [VuF32; 4];

// --- Guest functions still called by address. --------------------------------------------------

/// `Math_SinCos(float* sin, float* cos; f12 = angle)`.
const SIN_COS: u32 = 0x0031_be50;
/// `Math_Atan(; f12 = x)`: the angle in `f0`.
const ATAN: u32 = 0x0031_c228;
/// `Instance_GetNodeMatrix(instance, index, matrix*)`.
const INSTANCE_GET_NODE_MATRIX: u32 = 0x0034_fed8;

// --- Guest layouts. ----------------------------------------------------------------------------

/// The v-table entries (8 bytes each: a signed halfword `this` adjustment, a padding halfword,
/// the method): `updateTransform()`, `getRootTransform()`, the node's matrix, `hasAnimMats()`,
/// the matrix of an animation index, `setMatrix(matrix, matrices)`, the matrix cache refresh and
/// the slot after it.
const VT_UPDATE_TRANSFORM: u32 = 3 * 8;
const VT_GET_ROOT_TRANSFORM: u32 = 18 * 8;
const VT_GET_MATRIX: u32 = 24 * 8;
const VT_HAS_ANIM_MATS: u32 = 26 * 8;
const VT_GET_MATRIX_AT: u32 = 29 * 8;
const VT_SET_MATRIX: u32 = 33 * 8;
const VT_UPDATE_MATRICES: u32 = 51 * 8;
const VT_SLOT_52: u32 = 52 * 8;

/// A modifier object starts with its v-table pointer.
const OBJECT_VTABLE: u32 = 0x00;

/// A `cModObj` / `AnimObject`: an embedded modifier at +0x14 (an address), the modifier's v-table
/// pointer, the flags (bit 0: the matrices are out of date) and the matrix cache pointer.
const MODOBJ_MODIFIER: u32 = 0x14;
const MODOBJ_VTABLE: u32 = 0x20;
#[cfg(test)]
const MODOBJ_FLAGS: u32 = 0x26;
#[cfg(test)]
const MODOBJ_MATRICES: u32 = 0x44;
/// A `cFloatingNode`: the v-table pointer, the same flags and the matrix cache pointer.
const FLOATING_VTABLE: u32 = 0x0c;
#[cfg(test)]
const FLOATING_FLAGS: u32 = 0x12;
const FLOATING_MATRICES: u32 = 0x74;
/// The flag bit the matrix cache refreshes clear.
const FLAG_STALE: u64 = 0x0001;

/// `cMoveNode`: the instance (its matrix is the node's own at +0x10); the node's word 0x18 is
/// `NodePart::instance`.
#[cfg(test)]
const NODE_INSTANCE: u32 = 0x18;
const INST_MATRIX: u32 = 0x10;

/// The transform modifiers: the matrix the getter answers (it stays guest: #403).
const POSITION_MATRIX: u32 = 0x50;
const MAGNET_MATRIX: u32 = 0x60;
const SPLINE_MATRIX: u32 = 0x60;

/// `ParentModifier`: the matrix (rows at +0x50, the translation row at +0x80), and in the parent's
/// instance the pointer to the parent object.
const PARENT_MATRIX: u32 = 0x50;
const PARENT_TRANSLATION: u32 = 0x80;
const HOLDER_PARENT: u32 = 0x0c;
/// The parent object's v-table pointer.
const PARENT_OBJECT_VTABLE: u32 = 0x0c;

/// The node state (`tMultiNode`, 0x60 bytes: the path vectors, the box, the squares).
const NS_STRIDE: u32 = 0x60;
/// A node object's matrix.
const NODE_MATRIX: u32 = 0x10;
/// The distance table of the old frame.
const MAX_NODES: usize = 256;
/// The world up axis (a global vec3) the spin rotates about.
const UP_AXIS: u32 = 0x004f_f160;
/// The game's `gp`: the `.lit4` constants are read at `gp - off`: pi (the quadrant fix), and the
/// `-+pi/2` of a zero denominator for the yaw and the pitch.
const GP_BASE: u32 = 0x004a_30f0;
const GP_PI: u32 = 0x2a24;
const GP_YAW_NEG: u32 = 0x2a20;
const GP_YAW_POS: u32 = 0x2a1c;
const GP_PITCH_NEG: u32 = 0x2a18;
const GP_PITCH_POS: u32 = 0x2a14;

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

fn rdf(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(rd32(c, a))
}

fn wrf(c: &mut Cpu, a: u32, v: FpuF32) {
    wr32(c, a, v.0);
}

/// A `.lit4` constant at `gp - off`.
fn lit(c: &mut Cpu, off: u32) -> FpuF32 {
    rdf(c, GP_BASE.wrapping_sub(off))
}

/// A quadword (`lq` / `lqc2`: the low four address bits are ignored).
fn rdq(c: &mut Cpu, a: u32) -> V4 {
    let q = c.bus.read128(a);
    [
        VuF32(q as u32),
        VuF32((q >> 32) as u32),
        VuF32((q >> 64) as u32),
        VuF32((q >> 96) as u32),
    ]
}

fn wrq(c: &mut Cpu, a: u32, v: V4) {
    let q =
        (v[0].0 as u128) | (v[1].0 as u128) << 32 | (v[2].0 as u128) << 64 | (v[3].0 as u128) << 96;
    c.bus.write128(a, q);
}

/// The four rows of the matrix at `mat`.
fn rows_at(c: &mut Cpu, mat: u32) -> [V4; 4] {
    [
        rdq(c, mat),
        rdq(c, mat.wrapping_add(0x10)),
        rdq(c, mat.wrapping_add(0x20)),
        rdq(c, mat.wrapping_add(0x30)),
    ]
}

/// The matrix `rows` times the vector `v`: `mula` of row 0 by `v.x`, `madda` of rows 1 and 2 by
/// `v.y` and `v.z`, `madd` of row 3 by `v.w`, per lane. Returns the accumulator after the
/// `madda` of row 2 (`madd` does not write it) and the product.
pub(crate) fn mat_mul_acc(rows: [V4; 4], v: V4) -> (V4, V4) {
    let acc: V4 = std::array::from_fn(|l| {
        let acc = rows[0][l] * v[0];
        VuF32::madd(VuF32::madd(acc, rows[1][l], v[1]), rows[2][l], v[2])
    });
    let product = std::array::from_fn(|l| VuF32::madd(acc[l], rows[3][l], v[3]));
    (acc, product)
}

// The legacy VU0 state. The old bodies of `ParentModifier::updateTransform` and `UpdateNodes` do
// their matrix math in VU0 registers and leave the last values in VF registers (all four lanes)
// and the accumulator; Q, I and the VI registers are never written. A register-level caller
// might still read them, so the typed bodies publish the final values of what the old body
// wrote, at the place it wrote them (after its last call before them, so a later callee clobbers
// them as it did). The math itself runs on typed values and never reads these registers.

fn vec4(v: V4) -> Vec4 {
    Vec4 {
        x: v[0],
        y: v[1],
        z: v[2],
        w: v[3],
    }
}

/// `VF[reg]` = `v`, all four lanes.
fn leave_vf(c: &mut Cpu, reg: usize, v: V4) {
    vu0_scratch::set_vf(c, reg, 0b1111, vec4(v));
}

/// ACC = `v`, all four lanes.
fn leave_acc(c: &mut Cpu, v: V4) {
    vu0_scratch::set_acc(c, 0b1111, vec4(v));
}

/// Stop the machine with a diagnostic; the caller returns the `Unwound` this gives.
fn halt(c: &mut Cpu, msg: &str) -> Unwound {
    let pc = c.pc;
    c.fatal(pc, msg);
    Unwound
}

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

/// [`done64`] for a function with no result.
fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

// --- Matrix cache refreshes. -------------------------------------------------------------------

/// `Matrix* cModObj::getMatrices()` (0x361098): the object's matrix cache (+0x44), first letting
/// the embedded modifier refresh it (slot 51 of the modifier v-table at +0x20, `this` the
/// modifier at +0x14) when the stale bit is set. The cache pointer is read after the call.
pub fn mod_obj_get_matrices(c: &mut Cpu, this: u64) -> R<u64> {
    let obj = this as u32;
    if u64::from(node_flags(c, obj.wrapping_add(MODOBJ_MODIFIER))) & FLAG_STALE != 0 {
        let vtable = c.lw(obj.wrapping_add(MODOBJ_VTABLE));
        let modifier = sx(obj.wrapping_add(MODOBJ_MODIFIER));
        call_virtual(c, vtable, VT_UPDATE_MATRICES, modifier, &[])?;
    }
    Ok(sx(read_anim_node(c, obj, |a| a.anim_mats)))
}

/// `Matrix* cFloatingNode::getMatrices()` (0x3617b8): the matrix cache (+0x74), first refreshed
/// through the node's own slot 51 when the stale bit is set. The cache pointer is read after the
/// call.
pub fn floating_get_matrices(c: &mut Cpu, this: u64) -> R<u64> {
    let obj = this as u32;
    if u64::from(node_flags(c, obj)) & FLAG_STALE != 0 {
        let vtable = c.lw(obj.wrapping_add(FLOATING_VTABLE));
        call_virtual(c, vtable, VT_UPDATE_MATRICES, this, &[])?;
    }
    Ok(c.lw(obj.wrapping_add(FLOATING_MATRICES)))
}

/// `void cFloatingNode::updateMatrices()` (0x361858, slot 51): hand the node's matrix (slot 24,
/// `getMatrix()`) and its matrix cache to slot 33 `setMatrix(matrix, matrices)` of the same
/// v-table (read once; the slot-33 adjustment is read before the first call, the slot-33 method
/// after it), then clear the stale bit.
pub fn floating_update_matrices(c: &mut Cpu, this: u64) -> R<()> {
    let obj = this as u32;
    let vtable = c.lw(obj.wrapping_add(FLOATING_VTABLE));
    let set_delta = c.lh((vtable as u32).wrapping_add(VT_SET_MATRIX));
    let target = addu(this, set_delta);
    let matrix = call_virtual(c, vtable, VT_GET_MATRIX, this, &[])?;
    let set_matrix = c.lw((vtable as u32).wrapping_add(VT_SET_MATRIX + 4));
    let matrices = c.lw(obj.wrapping_add(FLOATING_MATRICES));
    call_regs(c, set_matrix as u32, &[target, matrix, matrices])?;
    clear_stale(c, obj);
    Ok(())
}

/// `void AnimObject::updateMatrices()` (0x34dc90, slot 51): slot 52 of the modifier v-table
/// (+0x20) for `this`, then, with the v-table read again, the same hand-over to slot 33 as the
/// floating node's for the embedded modifier at +0x14 (the matrix from slot 24 of that v-table),
/// the matrix cache at +0x44, and the stale bit cleared.
pub fn anim_object_update_matrices(c: &mut Cpu, this: u64) -> R<()> {
    let obj = this as u32;
    let vtable = c.lw(obj.wrapping_add(MODOBJ_VTABLE));
    call_virtual(c, vtable, VT_SLOT_52, this, &[])?;
    let vtable = c.lw(obj.wrapping_add(MODOBJ_VTABLE));
    let modifier = sx(obj.wrapping_add(MODOBJ_MODIFIER));
    let set_delta = c.lh((vtable as u32).wrapping_add(VT_SET_MATRIX));
    let target = addu(modifier, set_delta);
    let matrix = call_virtual(c, vtable, VT_GET_MATRIX, modifier, &[])?;
    let set_matrix = c.lw((vtable as u32).wrapping_add(VT_SET_MATRIX + 4));
    let matrices = sx(read_anim_node(c, obj, |a| a.anim_mats));
    call_regs(c, set_matrix as u32, &[target, matrix, matrices])?;
    clear_stale(c, obj.wrapping_add(MODOBJ_MODIFIER));
    Ok(())
}

/// Clear the stale bit of the node at `node`'s flags (read again).
fn clear_stale(c: &mut Cpu, node: u32) {
    let flags = node_flags(c, node) & 0xfffe;
    set_node_flags(c, node, flags);
}

/// `void* cMoveNode::getMatrix()` (0x356078, slot 24): the modifier object's root transform (its
/// slot 18, `this` only, the callee's whole `v0` handed back), or, without a modifier block or a
/// modifier object, the instance's own matrix (the instance pointer plus 0x10: a pointer into the
/// instance).
pub fn mod_obj_get_matrix(c: &mut Cpu, this: u64) -> R<u64> {
    let node = this as u32;
    let block = block_of(c, node) as u32;
    let object = if block == 0 {
        0
    } else {
        transform_of(c, block)
    };
    if object == 0 {
        let instance = node_instance(c, node);
        return Ok(sx(instance.wrapping_add(INST_MATRIX)));
    }
    let vtable = c.lw((object as u32).wrapping_add(OBJECT_VTABLE));
    call_virtual(c, vtable, VT_GET_ROOT_TRANSFORM, object, &[])
}

// --- The transform modifiers' getters. ---------------------------------------------------------

/// The modifier's `updateTransform()` (slot 3, `this` only) when its matrix is out of date.
fn update_transform_if(c: &mut Cpu, this: u64, dirty: bool) -> R<()> {
    let obj = this as u32;
    if dirty {
        let vtable = c.lw(obj.wrapping_add(OBJECT_VTABLE));
        call_virtual(c, vtable, VT_UPDATE_TRANSFORM, this, &[])?;
    }
    Ok(())
}

/// `Matrix* PositionModifier::getRootTransform()` (0x361940): the matrix at +0x50, brought up to
/// date first (slot 3) when the dirty word at +0x44 is set. The answer is a pointer into the
/// object.
pub fn position_modifier_get_matrix(c: &mut Cpu, this: u64) -> R<u64> {
    let changed = c.read_object(this as u32, |m: &PositionModifier| m.changed);
    update_transform_if(c, this, changed != 0)?;
    Ok(sx((this as u32).wrapping_add(POSITION_MATRIX)))
}

/// `Matrix* MagnetModifier::getRootTransform()` (0x361a60): the matrix at +0x60 (dirty word at
/// +0x50).
pub fn magnet_modifier_get_root_transform(c: &mut Cpu, this: u64) -> R<u64> {
    let changed = c.read_object(this as u32, |m: &MagnetModifier| m.changed);
    update_transform_if(c, this, changed != 0)?;
    Ok(sx((this as u32).wrapping_add(MAGNET_MATRIX)))
}

/// `Matrix* SplineModifier::getRootTransform()` (0x361b90): the matrix at +0x60, brought up to
/// date first (slot 3) when `RootTransformDirty` (+0x58) is set.
pub fn spline_modifier_get_root_transform(c: &mut Cpu, this: u64) -> R<u64> {
    let dirty = read_spline_modifier(c, this as u32, |m| m.root_transform_dirty) != 0;
    update_transform_if(c, this, dirty)?;
    Ok(sx((this as u32).wrapping_add(SPLINE_MATRIX)))
}

/// `Matrix* MultiSplineModifier::getRootTransform()` (0x361c20): the first node object's matrix
/// (the node object array at +0x44, read after the update; the object's pointer plus 0x10), the
/// nodes brought up to date first (slot 3) when the dirty word at +0x30 is set.
pub fn multi_spline_modifier_get_root_transform(c: &mut Cpu, this: u64) -> R<u64> {
    let dirty = c.read_object(this as u32, |m: &MultiSplineModifier| m.dirty) != 0;
    update_transform_if(c, this, dirty)?;
    let nodes = c.read_object(this as u32, |m: &MultiSplineModifier| m.node_instances);
    let first = table_word(c, nodes);
    Ok(sx(first.wrapping_add(NODE_MATRIX)))
}

// --- ParentModifier. ---------------------------------------------------------------------------

/// `void ParentModifier::updateTransform()` (0x357108, slot 3): the parent object is the holder's
/// +0xc (none: only the dirty word is cleared). Its `hasAnimMats()` (slot 26, whole `v0`) decides
/// where the matrix at +0x50 comes from: with animation matrices the parent's matrix at the
/// animation index (slot 29, a pointer: the four rows are read first, then stored, so a matrix
/// that overlaps the destination copies as a whole), without them `Instance_GetNodeMatrix(holder,
/// index, matrix)` (the holder and the index are read again). Then the translation row (+0x80,
/// read after the copy or call) grows by the offset (+0x30) rotated by the matrix, and the dirty
/// word is cleared.
pub fn parent_modifier_update_transform(c: &mut Cpu, this: u64) -> R<()> {
    let obj = this as u32;
    let matrix_at = obj.wrapping_add(PARENT_MATRIX);
    let part = ParentPart::of(obj);
    let holder = c.object::<ParentPart>(part).instance;
    let parent = c.lw(holder.wrapping_add(HOLDER_PARENT));
    if parent == 0 {
        c.object::<PositionModifier>(obj).changed = 0;
        return Ok(());
    }
    let vtable = c.lw((parent as u32).wrapping_add(PARENT_OBJECT_VTABLE));
    // The first two rows the animation path copied (VF1 and VF2 keep them).
    let copied = if call_virtual(c, vtable, VT_HAS_ANIM_MATS, parent, &[])? != 0 {
        let vtable = c.lw((parent as u32).wrapping_add(PARENT_OBJECT_VTABLE));
        let index = c.read_object(part, |m: &ParentPart| sx(m.node));
        let source = call_virtual(c, vtable, VT_GET_MATRIX_AT, parent, &[index])?;
        let rows = rows_at(c, source as u32);
        for (i, row) in rows.into_iter().enumerate() {
            wrq(c, matrix_at.wrapping_add(0x10 * i as u32), row);
        }
        Some([rows[0], rows[1]])
    } else {
        let (holder, index) = c.read_object(part, |m: &ParentPart| (sx(m.instance), sx(m.node)));
        call_regs(c, INSTANCE_GET_NODE_MATRIX, &[holder, index, sx(matrix_at)])?;
        None
    };
    let translation = rdq(c, obj.wrapping_add(PARENT_TRANSLATION));
    let m = c.object::<PositionModifier>(obj);
    m.changed = 0;
    let offset = lanes(m.position);
    let rows = rows_at(c, matrix_at);
    let (acc, moved) = mat_mul_acc(rows, offset);
    let sum: V4 = std::array::from_fn(|l| translation[l] + moved[l]);
    wrq(c, obj.wrapping_add(PARENT_TRANSLATION), sum);

    // Legacy VU0 state (no call follows the old body's first VU write): VF1, VF2 the copied
    // rows (animation path only), VF3 the translation, VF4 and VF12 the rotated offset, VF5 the
    // sum, VF6 and VF7 the matrix's rows 2 and 3, VF8 the offset, ACC the rotated offset before
    // row 3's term.
    if let Some([row0, row1]) = copied {
        leave_vf(c, 1, row0);
        leave_vf(c, 2, row1);
    }
    leave_vf(c, 3, translation);
    leave_vf(c, 4, moved);
    leave_vf(c, 5, sum);
    leave_vf(c, 6, rows[2]);
    leave_vf(c, 7, rows[3]);
    leave_vf(c, 8, offset);
    leave_vf(c, 12, moved);
    leave_acc(c, acc);
    Ok(())
}

// --- MultiSplineModifier. ----------------------------------------------------------------------

/// `void MultiSplineModifier::updateTransform()` (0x35a5d8, slot 3): `UpdateNodes(this)` (the
/// old body's tail call through the function table; a direct call).
pub fn multi_spline_modifier_update_transform(c: &mut Cpu, this: u64) -> R<()> {
    multi_spline_modifier_update_nodes(c, this)
}

/// The sine and cosine of `angle` (the guest routine writes them into lent memory; read once).
fn sin_cos(c: &mut Cpu, angle: FpuF32) -> R<(FpuF32, FpuF32)> {
    lend(c, 0x10, |c, buf| {
        c.f[12] = angle.0;
        call_regs(c, SIN_COS, &[sx(buf), sx(buf.wrapping_add(4))])?;
        Ok((rdf(c, buf), rdf(c, buf.wrapping_add(4))))
    })
}

/// The rotation by `spin` about the world up axis (Rodrigues' form, the rows of a matrix with
/// the bottom row 0, 0, 0, 1).
fn spin_matrix(c: &mut Cpu, spin: FpuF32) -> R<[V4; 4]> {
    let (sin, cos) = sin_cos(c, spin)?;
    let one = FpuF32::ONE;
    let t = one - cos;
    let ax = rdf(c, UP_AXIS);
    let ay = rdf(c, UP_AXIS.wrapping_add(4));
    let az = rdf(c, UP_AXIS.wrapping_add(8));
    let (tx, ty, tz) = (t * ax, t * ay, t * az);
    let (s_ax, s_ay, s_az) = (sin * ax, sin * ay, sin * az);
    let lane = |x: FpuF32| VuF32(x.0);
    let zero = VuF32(0);
    Ok([
        [
            lane((tx * ax) + cos),
            lane((ty * ax) - s_az),
            lane((tz * ax) + s_ay),
            zero,
        ],
        [
            lane((tx * ay) + s_az),
            lane((ty * ay) + cos),
            lane((tz * ay) - s_ax),
            zero,
        ],
        [
            lane((tx * az) - s_ay),
            lane((ty * az) + s_ax),
            lane((tz * az) + cos),
            zero,
        ],
        [zero, zero, zero, lane(one)],
    ])
}

/// One angle of a node: `atan(num / den)` (the guest routine) put into the right quadrant by
/// `+-pi`, or the constant `pos` (`neg` when `num` is negative) when `den` is zero, `num` itself
/// when both are.
fn node_angle(c: &mut Cpu, den: FpuF32, num: FpuF32, neg: u32, pos: u32, pi: FpuF32) -> R<FpuF32> {
    let zero = FpuF32::ZERO;
    if den.eq_s(zero) {
        if num.eq_s(zero) {
            return Ok(num);
        }
        let angle = if zero.le(num) {
            lit(c, pos)
        } else {
            lit(c, neg)
        };
        return Ok(angle);
    }
    c.f[12] = num.div(den).0;
    call_regs(c, ATAN, &[])?;
    let angle = FpuF32(c.f[0]);
    if !den.lt(zero) {
        return Ok(angle);
    }
    Ok(if zero.lt(num) { angle + pi } else { angle - pi })
}

/// The node object's matrix (at `obj + 0x10`) from the sines and cosines of roll, pitch and yaw,
/// the position of the node state `st` in the translation row (read through the node's path
/// part after the rotation rows are stored, each lane before the store of the one before it:
/// the state may overlap the matrix, which the caller lends), w = 1.
fn write_node_matrix(
    c: &mut Cpu,
    obj: u32,
    st: u32,
    roll: (FpuF32, FpuF32),
    pitch: (FpuF32, FpuF32),
    yaw: (FpuF32, FpuF32),
) {
    let (s_r, c_r) = roll;
    let (s_p, c_p) = pitch;
    let (s_y, c_y) = yaw;
    let m = |o: u32| obj.wrapping_add(NODE_MATRIX + o);
    let s_r_s_p = s_r * s_p;
    wrf(c, m(0x00), c_p * c_y);
    wrf(c, m(0x04), (-c_p) * s_y);
    wr32(c, m(0x0c), 0);
    wrf(c, m(0x08), s_p);
    wrf(c, m(0x10), (s_r_s_p * c_y) + (c_r * s_y));
    wrf(c, m(0x14), (c_r * c_y) - (s_r_s_p * s_y));
    wr32(c, m(0x1c), 0);
    wrf(c, m(0x18), (-s_r) * c_p);
    wrf(c, m(0x20), (s_r * s_y) - ((c_r * s_p) * c_y));
    wrf(c, m(0x24), ((c_r * s_y) * s_p) + (s_r * c_y));
    wrf(c, m(0x28), c_r * c_p);
    wr32(c, m(0x2c), 0);
    let lane = |c: &mut Cpu, i: usize| read_node_path(c, st, |p| FpuF32(p.pos[i].to_bits()));
    let x = lane(c, 0);
    wrf(c, m(0x30), x);
    let y = lane(c, 1);
    wrf(c, m(0x34), y);
    let z = lane(c, 2);
    wrf(c, m(0x3c), FpuF32::ONE);
    wrf(c, m(0x38), z);
}

/// One node of `UpdateNodes`: the path evaluated at `dist` (the value core on the cursor) and
/// stored into the node's path vectors at `st`, the squared direction, the yaw and the pitch
/// from the direction, the node object's matrix and, with a spin angle, the product with the
/// spin matrix.
fn update_node(
    c: &mut Cpu,
    this: u32,
    st: u32,
    index: usize,
    dist: FpuF32,
    pi: FpuF32,
    spin_rows: &Option<[V4; 4]>,
) -> R<()> {
    let zero = FpuF32::ZERO;
    let point = spline_eval_segment(c, this.wrapping_add(MULTI_CURSOR_AT), dist.to_f32());
    with_node_path(c, st, |p: &mut MultiNodePath| {
        (p.pos, p.dir, p.ddir) = (point.pos, point.dir, point.ddir);
    });
    let [dir_x, dir_y, dir_z, _] = point.dir.map(|x| FpuF32(x.to_bits()));
    let squares = c.object::<NodeSquares>(NodeSquares::of(st));
    squares.x = f32::from_bits((dir_x * dir_x).0);
    squares.y = f32::from_bits((dir_y * dir_y).0);

    let mode = c.read_object(this, |m: &MultiSplineModifier| m.mode);
    let yaw = if mode.wrapping_sub(2) < 2 {
        zero - node_angle(c, dir_x, dir_y, GP_YAW_NEG, GP_YAW_POS, pi)?
    } else {
        zero
    };
    let mode = c.read_object(this, |m: &MultiSplineModifier| m.mode);
    let pitch = if mode == 1 || mode == 3 {
        let (sq_x, sq_y) = c.read_object(NodeSquares::of(st), |q: &NodeSquares| {
            (FpuF32(q.x.to_bits()), FpuF32(q.y.to_bits()))
        });
        let flat = (sq_x + sq_y).sqrt();
        zero + node_angle(c, flat, dir_z, GP_PITCH_NEG, GP_PITCH_POS, pi)?
    } else {
        zero
    };

    let nodes = c.read_object(this, |m: &MultiSplineModifier| m.node_instances);
    let obj = table_word(c, nodes.wrapping_add(4 * index as u32));
    let roll = sin_cos(c, zero)?;
    let pitch = sin_cos(c, pitch)?;
    let yaw = sin_cos(c, yaw)?;
    // In the game the matrix lives in a separate instance. The boundary fixture also
    // places it inside this node or the preceding one, so lend any overlapping squares.
    let matrix_at = obj.wrapping_add(NODE_MATRIX);
    c.lend_at(&[matrix_at], |c| {
        write_node_matrix(c, obj, st, roll, pitch, yaw);

        let spin = c.read_object(this, |m: &MultiSplineModifier| m.spin);
        if !FpuF32(spin.to_bits()).eq_s(zero) {
            let Some(spin_rows) = spin_rows else {
                return Err(halt(
                    c,
                    "MultiSplineModifier_UpdateNodes: the spin angle became non-zero during the update",
                ));
            };
            let rows = rows_at(c, matrix_at);
            let products: [(V4, V4); 4] = std::array::from_fn(|i| mat_mul_acc(rows, spin_rows[i]));
            let product: [V4; 4] = std::array::from_fn(|i| products[i].1);
            for (i, row) in product.into_iter().enumerate() {
                wrq(c, matrix_at.wrapping_add(0x10 * i as u32), row);
            }

            // The next node's calls may clobber this VU0 state. VF1..VF4 and VF12..VF15
            // hold the product, VF5..VF7 hold rows 1 to 3 of the node matrix, and VF8..VF11
            // hold the spin matrix. ACC holds the last product row before row 3's term.
            for (i, (row, spin)) in product.iter().zip(spin_rows.iter()).enumerate() {
                leave_vf(c, 1 + i, *row);
                leave_vf(c, 8 + i, *spin);
                leave_vf(c, 12 + i, *row);
            }
            for (i, row) in rows.iter().enumerate().skip(1) {
                leave_vf(c, 4 + i, *row);
            }
            leave_acc(c, products[3].0);
        }
        Ok(())
    })
}

/// `void MultiSplineModifier::UpdateNodes()` (0x35ac20): see the module doc.
pub fn multi_spline_modifier_update_nodes(c: &mut Cpu, this: u64) -> R<()> {
    let this = this as u32;
    let at = |o: u32| this.wrapping_add(o);
    let zero = FpuF32::ZERO;

    let (count, start, spin) = c.read_object(this, |m: &MultiSplineModifier| {
        (
            m.count,
            FpuF32(m.distance.to_bits()),
            FpuF32(m.spin.to_bits()),
        )
    });
    if count > MAX_NODES as i32 {
        return Err(halt(
            c,
            "MultiSplineModifier_UpdateNodes: more nodes than the distance table holds",
        ));
    }
    let nodes = count.max(0) as usize;
    let length = crate::transform_modifiers::read_cursor(c, at(MULTI_CURSOR_AT), |k| k.length());
    let step = length.div(FpuF32::from_i32(count));
    let mut dist = [zero; MAX_NODES];
    dist[0] = start;
    let mut previous = dist[0];
    for d in dist.iter_mut().take(nodes).skip(1) {
        previous = previous + step;
        *d = previous;
    }
    for d in dist.iter_mut().take(nodes) {
        if d.lt(zero) {
            *d = *d + length;
        } else if length.le(*d) {
            *d = *d - length;
        }
    }

    let spin_rows = if spin.eq_s(zero) {
        None
    } else {
        Some(spin_matrix(c, spin)?)
    };

    let (count, states) = c.read_object(this, |m: &MultiSplineModifier| (m.count, m.nodes));
    if count > 0 {
        let pi = lit(c, GP_PI);
        let computed = nodes.max(1);
        let mut st = states;
        let mut index = 0;
        loop {
            if index >= computed {
                return Err(halt(
                    c,
                    "MultiSplineModifier_UpdateNodes: the node count grew during the update",
                ));
            }
            update_node(c, this, st, index, dist[index], pi, &spin_rows)?;
            index += 1;
            st = st.wrapping_add(NS_STRIDE);
            let count = c.read_object(this, |m: &MultiSplineModifier| m.count);
            if index as i32 >= count {
                break;
            }
        }
    }
    c.with_view(this, |m: &mut MultiSplineModifier| m.dirty = 0);
    Ok(())
}

// --- Adapters. ---------------------------------------------------------------------------------

fn a_mod_obj_get_matrices(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = mod_obj_get_matrices(c, arg64(c, 0));
    done64(c, ra, r);
}

fn a_floating_get_matrices(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = floating_get_matrices(c, arg64(c, 0));
    done64(c, ra, r);
}

fn a_floating_update_matrices(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = floating_update_matrices(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_mod_obj_get_matrix(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = mod_obj_get_matrix(c, arg64(c, 0));
    done64(c, ra, r);
}

fn a_anim_object_update_matrices(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = anim_object_update_matrices(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_parent_modifier_update_transform(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = parent_modifier_update_transform(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_multi_spline_modifier_update_nodes(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = multi_spline_modifier_update_nodes(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_multi_spline_modifier_update_transform(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = multi_spline_modifier_update_transform(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_position_modifier_get_matrix(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = position_modifier_get_matrix(c, arg64(c, 0));
    done64(c, ra, r);
}

fn a_magnet_modifier_get_root_transform(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = magnet_modifier_get_root_transform(c, arg64(c, 0));
    done64(c, ra, r);
}

fn a_spline_modifier_get_root_transform(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = spline_modifier_get_root_transform(c, arg64(c, 0));
    done64(c, ra, r);
}

fn a_multi_spline_modifier_get_root_transform(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = multi_spline_modifier_get_root_transform(c, arg64(c, 0));
    done64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0034_dc90, a_anim_object_update_matrices, "AnimObject_v51"),
    (0x0035_6078, a_mod_obj_get_matrix, "ModObj_v24"),
    (
        0x0035_7108,
        a_parent_modifier_update_transform,
        "ParentModifier_UpdateTransform",
    ),
    (
        0x0035_a5d8,
        a_multi_spline_modifier_update_transform,
        "MultiSplineModifier_v03",
    ),
    (
        0x0035_ac20,
        a_multi_spline_modifier_update_nodes,
        "MultiSplineModifier_UpdateNodes",
    ),
    (0x0036_1098, a_mod_obj_get_matrices, "ModObj_GetMatrices"),
    (0x0036_17b8, a_floating_get_matrices, "Floating_v27"),
    (0x0036_1858, a_floating_update_matrices, "Floating_v51"),
    (
        0x0036_1940,
        a_position_modifier_get_matrix,
        "PositionModifier_GetMatrix",
    ),
    (
        0x0036_1a60,
        a_magnet_modifier_get_root_transform,
        "MagnetModifier_v18",
    ),
    (
        0x0036_1b90,
        a_spline_modifier_get_root_transform,
        "SplineModifier_v18",
    ),
    (
        0x0036_1c20,
        a_multi_spline_modifier_get_root_transform,
        "MultiSplineModifier_v18",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, Map, MapFn, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, Rng, adopt_stale, elf_image, fill, fresh};
    use crate::difftest::{maybe_stale, store32};
    use crate::mod_state::{ModPart, ModifierBlock};
    use crate::object_call_helpers::make_cursor_live;
    use crate::transform_modifiers::SplineModifier;
    use std::sync::atomic::{AtomicU32, Ordering};

    /// The typed words as the guest lays them out.
    const MSM_COUNT: u32 = 0x04;
    const MSM_MODE: u32 = 0x08;
    const MSM_SPIN: u32 = 0x0c;
    const MSM_START: u32 = 0x10;
    const MSM_DIRTY: u32 = 0x30;
    const MSM_STATES: u32 = 0x3c;
    const MSM_NODES: u32 = 0x44;
    /// `cSplineModifier::RootTransformDirty`.
    const SPLINE_DIRTY: u32 = 0x58;
    const NODE_MODIFIER_BLOCK: u32 = 0x1c;
    const POSITION_DIRTY: u32 = 0x44;
    const MAGNET_DIRTY: u32 = 0x50;
    const PARENT_INDEX: u32 = 0x90;
    const PARENT_HOLDER: u32 = 0xa0;

    const SEEDS: u32 = 300;
    /// This list's gate word (the real bodies run when it is off) and magic.
    const GATE: u32 = DATA + 0x8320;
    const MAGIC: u32 = 0x5e0a_0032;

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
    // The VU0 clobber seed (non-zero: every fake call overwrites part of VF1..VF15 and ACC) and
    // the VU0 state the wrappers of the two VU bodies store (VF1..VF31 as quadwords at
    // `VUOUT + 0x10 * n`, then ACC, I and Q).
    const CLOBBER: u32 = DATA + 0x1_0300;
    const VUOUT: u32 = DATA + 0x1_0400;
    const SCRIPT: u32 = DATA + 0x1_1000;
    const JOURNAL: u32 = DATA + 0x3_0000;

    // The fakes: slot 51 and 52 (`void(this)`), slot 3, slot 18, slot 24, slot 33 of the
    // floating node and of the animation object, slot 26 (the two real leaves, 0 and 1), slot 29,
    // `Instance_GetNodeMatrix` and `Math_SinCos` (only the typed-only halt test answers it).
    const ID_UPDATE: u32 = 1;
    const ID_TRANSFORM: u32 = 2;
    const ID_ROOT: u32 = 3;
    const ID_GET_MATRIX: u32 = 4;
    const ID_SET_FLOATING: u32 = 5;
    const ID_SET_ANIM: u32 = 6;
    const ID_HAS_0: u32 = 7;
    const ID_HAS_1: u32 = 8;
    const ID_GET_AT: u32 = 9;
    const ID_NODE_MATRIX: u32 = 10;
    const ID_SIN_COS: u32 = 11;

    // Called by address by the old bodies only: the path evaluation and its segment (the typed
    // body runs the value core), `UpdateNodes` (`updateTransform` calls it directly).
    const EVAL_PATH_AT_DISTANCE: u32 = 0x0034_5248;
    const EVAL_SEGMENT: u32 = 0x0034_5048;
    const UPDATE_NODES: u32 = 0x0035_ac20;

    // The virtual method targets (their override slots are hooked to the fakes): real
    // implementations of each interface, the registers each body consumes noted.
    //   slot 3 0x35ed88, slot 51/52 0x360728: leaves, nothing read.
    //   slot 18 0x360bb8, slot 26 0x360990 (answers 0) and 0x361090 (answers 1): leaves.
    //   slot 24 0x360970: `a0` (answers `lw(a0 + 0x18) + 0x10`).
    //   slot 33 0x34f120 (floating node) and 0x34dd18 (animation object): `a0`, `a1`, `a2`; their
    //   bodies are unbounded (they rebuild bone data): always faked.
    //   slot 29 0x3610e0: `a0`, `a1`; always faked (a pointer answer).
    const FN_UPDATE: u32 = 0x0036_0728;
    const FN_TRANSFORM: u32 = 0x0035_ed88;
    const FN_ROOT: u32 = 0x0036_0bb8;
    const FN_GET_MATRIX: u32 = 0x0036_0970;
    const FN_SET_FLOATING: u32 = 0x0034_f120;
    const FN_SET_ANIM: u32 = 0x0034_dd18;
    const FN_HAS_0: u32 = 0x0036_0990;
    const FN_HAS_1: u32 = 0x0036_1090;
    const FN_GET_AT: u32 = 0x0036_10e0;

    // The scene (all inside the scratch window): the entity (the object of the cache refreshes
    // and the getters), its two v-tables, the parent objects' two v-tables, the two holders and
    // parent objects of the parent modifier, two pointer words, the move node with its block and
    // modifier object, the matrix sources, the path's key chain (four keys, 0x100 apart), the
    // node objects, the two node object arrays, the multi-spline modifier and the two node state
    // arrays (with room below for the aliasing node objects).
    const OBJ: u32 = DATA + 0x1_4000;
    const VT: [u32; 2] = [DATA + 0x1_4800, DATA + 0x1_4a00];
    const OVT: [u32; 2] = [DATA + 0x1_4c00, DATA + 0x1_4e00];
    const HOLDERS: [u32; 2] = [DATA + 0x1_5000, DATA + 0x1_5040];
    const PARENTS: [u32; 2] = [DATA + 0x1_5100, DATA + 0x1_5140];
    const PTRW: [u32; 2] = [DATA + 0x1_5200, DATA + 0x1_5240];
    const NODE: u32 = DATA + 0x1_5300;
    const BLOCK: u32 = DATA + 0x1_5400;
    const ROOT_OBJ: u32 = DATA + 0x1_5440;
    const MATSRC: u32 = DATA + 0x1_5500;
    const MATS: u32 = DATA + 0x1_5600;
    const KEYS: u32 = DATA + 0x1_5800;
    const KEY_COUNT: u32 = 4;
    const NODEOBJ: u32 = DATA + 0x1_5c00;
    const OBJS: [u32; 2] = [DATA + 0x1_6000, DATA + 0x1_6400];
    const MSM: u32 = DATA + 0x1_6800;
    const ST: [u32; 2] = [DATA + 0x1_7100, DATA + 0x1_e100];

    /// The `this` adjustments: zero, positive, negative, and the halfword's extremes; the ones
    /// the real node matrix getter can take (it reads `lw(this + 0x18)`).
    const DELTAS: [i16; 8] = [0, 4, 0x10, 0x7ffc, -0x10, -0x8000, -4, 0x20];
    const MATRIX_DELTAS: [i16; 5] = [0, 8, -8, 0x10, -0x10];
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
    /// The node counts: none, one, a few, negative, the table's size.
    const COUNTS: [i32; 14] = [0, 1, 1, 2, 2, 3, 4, 5, 8, -1, i32::MIN, 16, 64, 256];
    /// The modes: the four real ones and out-of-range values.
    const MODES: [u32; 12] = [0, 1, 2, 3, 0, 1, 2, 3, 4, 0xffff_ffff, 5, 0x8000_0002];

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

    // A float from a small pool, an edge float one time in six.
    fn small_f(r: &mut Rng) -> u32 {
        let edge = r.edge_f32();
        if r.next_u32() % 6 == 0 {
            edge
        } else {
            pick(r, &[-3.0f32, -1.0, -0.5, 0.0, 0.5, 1.0, 2.0, 4.0]).to_bits()
        }
    }

    // A direction component: zero (both signs) and negatives often, an edge float now and then.
    fn dir_f(r: &mut Rng) -> u32 {
        let edge = r.edge_f32();
        if r.next_u32() % 10 == 0 {
            edge
        } else {
            pick(
                r,
                &[-2.0f32, -1.0, -0.5, -0.0, 0.0, 0.0, 0.5, 1.0, 2.0, 0.25],
            )
            .to_bits()
        }
    }

    // --- The fakes (gated by `GATE`: the real bodies run when it is off, and for the ids the
    // fixture leaves out of `ENABLED`). -------------------------------------------------------------

    // One journal record (0x100 bytes): the fake's id and the first `a` of `a0`..`a3` its real
    // callee reads (whole 64 bits; the others are not recorded: a stale register the callee never
    // reads may differ), `f12` when it is read. The two sides must write the same record.
    fn journal(c: &mut Cpu, id: u32, a: usize, f12: bool) -> u32 {
        let n = c.bus.read32(CNT);
        c.bus.write32(CNT, n.wrapping_add(1));
        let at = JOURNAL + 0x100 * (n % 256);
        c.bus.write64(at, id as u64);
        for i in 0..4 {
            let v = if i < a { c.g[A0 + i][0] } else { 0 };
            c.bus.write64(at + 8 + 8 * i as u32, v);
        }
        if id == ID_SIN_COS {
            let (sin, cos) = sin_cos_args(c.g[A0][0], c.g[A1][0]);
            c.bus.write64(at + 8, sin);
            c.bus.write64(at + 0x10, cos);
        }
        let f = if f12 { c.f[12] as u64 } else { 0 };
        c.bus.write64(at + 0x48, f);
        n
    }

    // With the clobber seed set, a fake call leaves VU0 as a callee that uses it would: a
    // pseudo-random half of VF1..VF15 (all lanes) and, one time in two, ACC overwritten, from the
    // seed, the fake's id and the journal index (the same on both sides). Q, I and VF16.. stay.
    fn clobber(c: &mut Cpu, id: u32, cnt: u32) {
        let seed = c.bus.read32(CLOBBER);
        if seed == 0 {
            return;
        }
        let mut h = ((seed as u64) << 32 | (id as u64) << 16 | cnt as u64)
            .wrapping_mul(0x9e37_79b9_7f4a_7c15);
        let mut quad = || {
            let mut word = || {
                h ^= h << 13;
                h ^= h >> 7;
                h ^= h << 17;
                h
            };
            let (a, b) = (word(), word());
            [a as u32, (a >> 32) as u32, b as u32, (b >> 32) as u32]
        };
        for reg in 1..16 {
            let (v, pick) = (quad(), quad());
            if pick[0] & 1 != 0 {
                c.bus.plat.set_vf(reg, v);
            }
        }
        let (v, pick) = (quad(), quad());
        if pick[0] & 1 != 0 {
            c.bus.plat.set_acc(v);
        }
    }

    // `Math_SinCos`' two output pointers are scratch in the caller's frame: their absolute
    // addresses depend on the frames above it (`updateTransform`'s old body calls `UpdateNodes`
    // inside a frame of its own, the typed one does not), so the journal and the call log keep
    // only the cosine pointer's distance from the sine pointer; what the callee stores there is
    // compared through the matrices built from it.
    fn sin_cos_args(sin: u64, cos: u64) -> (u64, u64) {
        (0, cos.wrapping_sub(sin))
    }

    // A fake call: journal the registers the real callee consumes, take the next scripted whole
    // answer, do the fake's own work (the matrix `Instance_GetNodeMatrix` fills, the sine (the
    // angle) and cosine (one) `Math_SinCos` stores), make the write the fixture asked for (a
    // callee that changes a field, a v-table pointer or a v-table entry), return (or unwind at the
    // chosen call index).
    fn behave(c: &mut Cpu, id: u32) {
        let (a, f12) = match id {
            ID_SET_FLOATING | ID_SET_ANIM | ID_NODE_MATRIX => (3, false),
            ID_GET_AT => (2, false),
            ID_SIN_COS => (2, true),
            _ => (1, false),
        };
        let cnt = journal(c, id, a, f12);
        let n = c.bus.read32(COUNTERS + 4 * id);
        c.bus.write32(COUNTERS + 4 * id, n.wrapping_add(1));
        let v = c.bus.read64(SCRIPT + 0x80 * id + 8 * (n % 16));
        match id {
            ID_NODE_MATRIX => {
                let out = c.g[A2][0] as u32;
                for row in 0..4 {
                    let q = c.bus.read128(MATSRC + 0x40 * (n % 4) + 0x10 * row);
                    c.bus.write128(out.wrapping_add(0x10 * row), q);
                }
            }
            ID_SIN_COS => {
                let (sin, cos) = (c.g[A0][0] as u32, c.g[A1][0] as u32);
                let angle = c.f[12];
                c.bus.write32(sin, angle);
                c.bus.write32(cos, FpuF32::ONE.0);
            }
            _ => {}
        }
        clobber(c, id, cnt);
        let write = MUTATION + 0x10 * id;
        let (to, with) = (c.bus.read32(write), c.bus.read32(write + 4));
        if to != 0 {
            store32(c, to, with);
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
        fake_update s12 OVERRIDE_00360728 f_00360728__generated ID_UPDATE;
        fake_transform s11 OVERRIDE_0035ED88 f_0035ed88__generated ID_TRANSFORM;
        fake_root s12 OVERRIDE_00360BB8 f_00360bb8__generated ID_ROOT;
        fake_get_matrix s12 OVERRIDE_00360970 f_00360970__generated ID_GET_MATRIX;
        fake_set_floating s11 OVERRIDE_0034F120 f_0034f120__generated ID_SET_FLOATING;
        fake_set_anim s11 OVERRIDE_0034DD18 f_0034dd18__generated ID_SET_ANIM;
        fake_has_0 s12 OVERRIDE_00360990 f_00360990__generated ID_HAS_0;
        fake_has_1 s12 OVERRIDE_00361090 f_00361090__generated ID_HAS_1;
        fake_get_at s12 OVERRIDE_003610E0 f_003610e0__generated ID_GET_AT;
        fake_node_matrix s11 OVERRIDE_0034FED8 f_0034fed8__generated ID_NODE_MATRIX;
        fake_sin_cos s10 OVERRIDE_0031BE50 f_0031be50__generated ID_SIN_COS;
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

    // The scripted whole answers of fake `id`.
    fn script(c: &mut Cpu, r: &mut Rng, id: u32) {
        for n in 0..16 {
            let v = pick(r, &ANSWERS);
            put64(c, SCRIPT + 0x80 * id + 8 * n, v);
        }
    }

    // One v-table entry `{ short delta; short noise; fn }` at `vt + off`.
    fn slot(c: &mut Cpu, vt: u32, off: u32, delta: i16, noise: u32, func: u32) {
        put32(c, vt + off, delta as u16 as u32 | noise << 16);
        put32(c, vt + off + 4, func);
    }

    // The entry `off` of both v-tables of a kind: the adjustments differ (a table read again after
    // a callee switched the pointer shows), the methods are `funcs`.
    fn slot_pair(
        c: &mut Cpu,
        r: &mut Rng,
        vts: [u32; 2],
        off: u32,
        deltas: &[i16],
        funcs: [u32; 2],
    ) {
        let (base, noise) = (r.next_u32() as usize, r.next_u32() >> 16);
        for (k, vt) in vts.into_iter().enumerate() {
            let delta = deltas[(base + 3 * k) % deltas.len()];
            slot(c, vt, off, delta, noise, funcs[k]);
        }
    }

    // The two v-tables of the entity (random words, the slots the bodies call set): slot 33 has
    // the floating node's or the animation object's method in either table.
    fn vtables(c: &mut Cpu, r: &mut Rng) {
        for vt in VT {
            fill(c, r, vt, 0x80);
        }
        slot_pair(c, r, VT, VT_UPDATE_TRANSFORM, &DELTAS, [FN_TRANSFORM; 2]);
        slot_pair(c, r, VT, VT_GET_ROOT_TRANSFORM, &DELTAS, [FN_ROOT; 2]);
        slot_pair(c, r, VT, VT_GET_MATRIX, &MATRIX_DELTAS, [FN_GET_MATRIX; 2]);
        let sets = if r.next_u32() % 2 == 0 {
            [FN_SET_FLOATING, FN_SET_ANIM]
        } else {
            [FN_SET_ANIM, FN_SET_FLOATING]
        };
        slot_pair(c, r, VT, VT_SET_MATRIX, &DELTAS, sets);
        slot_pair(c, r, VT, VT_UPDATE_MATRICES, &DELTAS, [FN_UPDATE; 2]);
        slot_pair(c, r, VT, VT_SLOT_52, &DELTAS, [FN_UPDATE; 2]);
    }

    // A word whose bit 16 (bit 0 of the flag halfword at +2) is set or clear.
    fn stale_word(c: &mut Cpu, r: &mut Rng, at: u32) {
        let w = r.next_u32();
        let w = if r.next_u32() % 2 == 0 {
            w | 0x1_0000
        } else {
            w & !0x1_0000
        };
        put32(c, at, w);
    }

    // The entity: random words, its v-table pointer at +0, +0xc and +0x20, the stale bits of the
    // two flag halfwords (+0x12, +0x26) random.
    fn entity(c: &mut Cpu, r: &mut Rng) -> u32 {
        vtables(c, r);
        fill(c, r, OBJ, 0x40);
        for off in [0x00, 0x0c, 0x20] {
            put32(c, OBJ + off, VT[0]);
        }
        stale_word(c, r, OBJ + 0x10);
        stale_word(c, r, OBJ + 0x24);
        OBJ
    }

    // The wrappers store the outcome the oracle compares (it compares RAM, not registers): the
    // whole `v0` (value-returning functions), where the function went, and the stack and return
    // registers once it returned (an unwound body leaves them in its own state).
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

    // [`wrapped!`] for the void functions: `v0` is not a result there, so it is not stored.
    macro_rules! wrapped_void {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                let ra = c.g[RA][0];
                ($f)(c);
                let (pc, sp, ra_now) = (c.pc, c.g[SP][0], c.g[RA][0]);
                put64(c, RESULT + 8, pc as u64);
                if pc == ra as u32 {
                    put64(c, RESULT + 0x10, sp);
                    put64(c, RESULT + 0x18, ra_now);
                }
            }
        };
    }

    // The VU0 state a register-level reader could see: VF1..VF31 (index 1..31), ACC, I and Q.
    type VuState = ([[u32; 4]; 32], [u32; 4], u32, u32);

    fn vu_state(c: &mut Cpu) -> VuState {
        let mut vf = [[0; 4]; 32];
        for (r, v) in vf.iter_mut().enumerate().skip(1) {
            *v = c.bus.plat.vf(r);
        }
        let acc = c.bus.plat.acc();
        (vf, acc, c.bus.plat.read_ctrl(21), c.bus.plat.read_ctrl(22))
    }

    // The words the oracle compares: the whole VU0 state into RAM, so that a typed body that
    // leaves a register different (or touches Q or I) shows as a RAM difference.
    fn store_vu(c: &mut Cpu, s: &VuState) {
        for (r, v) in s.0.iter().enumerate().skip(1) {
            for (l, w) in v.iter().enumerate() {
                c.bus.write32(VUOUT + 0x10 * r as u32 + 4 * l as u32, *w);
            }
        }
        for (l, w) in s.1.iter().enumerate() {
            c.bus.write32(VUOUT + 0x200 + 4 * l as u32, *w);
        }
        c.bus.write32(VUOUT + 0x210, s.2);
        c.bus.write32(VUOUT + 0x214, s.3);
    }

    // What an old body wrote, over all the seeds without a clobber seed (a fake could write more):
    // bit n = VF n differs from its value on entry for some seed, `VU_ACC` the accumulator,
    // `VU_I_Q` I or Q, `VU_HIGH` any of VF16..VF31.
    const VU_ACC: u32 = 1 << 16;
    const VU_I_Q: u32 = 1 << 17;
    const VU_HIGH: u32 = 1 << 18;
    static PARENT_VU: AtomicU32 = AtomicU32::new(0);
    static NODES_VU: AtomicU32 = AtomicU32::new(0);

    fn note_vu(c: &mut Cpu, written: &AtomicU32, before: &VuState, after: &VuState) {
        if c.bus.read32(CLOBBER) != 0 {
            return;
        }
        let mut mask = 0;
        for (r, (b, a)) in before.0.iter().zip(&after.0).enumerate().take(16).skip(1) {
            if b != a {
                mask |= 1 << r;
            }
        }
        if before.0[16..] != after.0[16..] {
            mask |= VU_HIGH;
        }
        if before.1 != after.1 {
            mask |= VU_ACC;
        }
        if (before.2, before.3) != (after.2, after.3) {
            mask |= VU_I_Q;
        }
        written.fetch_or(mask, Ordering::Relaxed);
    }

    // [`wrapped_void!`] for the two bodies that leave VU0 state: also stores the VU0 state after
    // the function (an unwound body leaves what it wrote before the callee unwound), and, for the
    // old body (`$written`), notes which registers it wrote.
    macro_rules! wrapped_void_vu {
        ($name:ident, $f:expr, $written:expr) => {
            fn $name(c: &mut Cpu) {
                let ra = c.g[RA][0];
                let before = vu_state(c);
                ($f)(c);
                let after = vu_state(c);
                let written: Option<&AtomicU32> = $written;
                if let Some(written) = written {
                    note_vu(c, written, &before, &after);
                }
                store_vu(c, &after);
                let (pc, sp, ra_now) = (c.pc, c.g[SP][0], c.g[RA][0]);
                put64(c, RESULT + 8, pc as u64);
                if pc == ra as u32 {
                    put64(c, RESULT + 0x10, sp);
                    put64(c, RESULT + 0x18, ra_now);
                }
            }
        };
    }

    // The fixture's VU0 side: random I and Q (nothing may write them) and, on half of the seeds,
    // the clobber seed (the fakes overwrite part of VF1..VF15 and ACC at every call).
    fn vu_fixture(c: &mut Cpu, r: &mut Rng) {
        let (i, q) = (r.next_u32(), r.next_u32());
        c.bus.plat.write_ctrl(21, i);
        c.bus.plat.write_ctrl(22, q);
        let seed = if r.next_u32() % 2 == 0 {
            r.next_u32() | 1
        } else {
            0
        };
        put32(c, CLOBBER, seed);
    }

    // A scrambled machine at `entry`, no fake unwinding unless the fixture arms one, then `fix`.
    fn run(
        entry: u32,
        old: fn(&mut Cpu),
        typed: fn(&mut Cpu),
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        run_mapped(entry, old, typed, fix, fakes::kernel_map);
    }

    // [`run`] with the calls mapped by `map`.
    fn run_mapped(
        entry: u32,
        old: fn(&mut Cpu),
        typed: fn(&mut Cpu),
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
        map: MapFn,
    ) {
        fakes::boundary_mapped(
            old,
            typed,
            SEEDS,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
                c.pc = entry;
                put32(c, UNWIND_AT, u32::MAX);
                fix(c, &mut r, seed);
            },
            map,
            &[],
        );
    }

    // `this` and the stale argument register a caller leaves.
    fn args(c: &mut Cpu, r: &mut Rng, this: u32) {
        c.g[A0][0] = junk(r, this);
        c.g[A1][0] = word64(r);
    }

    // --- ModObj_GetMatrices. ---------------------------------------------------------------------

    wrapped!(old_get_matrices, ssx3_ee::s12::f_00361098__generated);
    wrapped!(typed_get_matrices, a_mod_obj_get_matrices);

    // Branches: stale bit clear (the cache pointer at +0x44 answered, nothing called); set: the
    // modifier v-table pointer at +0x20, slot 51 (the neighbouring slots hold other methods, the
    // adjustment zero, positive, negative or a halfword extreme) called with the embedded modifier
    // (`this + 0x14`) plus the adjustment, nothing else, answered by the real leaf or on half of
    // the seeds by the fake; the cache pointer read after the call (one seed in three the fake
    // changes it); on one armed seed in four the callee unwinds. `a0` has a random upper half on
    // one seed in four, the cache pointers are whole random words.
    #[test]
    fn mod_obj_get_matrices_boundary() {
        run(
            0x0036_1098,
            old_get_matrices,
            typed_get_matrices,
            &|c, r, _| {
                let this = entity(c, r);
                arm_random(c, r, &[ID_UPDATE], &[]);
                if r.next_u32() % 3 == 0 {
                    let w = r.next_u32();
                    mutate(c, ID_UPDATE, this + MODOBJ_MATRICES, w);
                }
                args(c, r, this);
            },
        );
    }

    // --- Floating_v27. ---------------------------------------------------------------------------

    wrapped!(old_floating_get, ssx3_ee::s12::f_003617b8__generated);
    wrapped!(typed_floating_get, a_floating_get_matrices);

    // Branches: as `ModObj_GetMatrices`, for the node's own v-table (+0xc), flags (+0x12), cache
    // (+0x74); slot 51 gets `this` plus the adjustment.
    #[test]
    fn floating_get_matrices_boundary() {
        run(
            0x0036_17b8,
            old_floating_get,
            typed_floating_get,
            &|c, r, _| {
                let this = entity(c, r);
                arm_random(c, r, &[ID_UPDATE], &[]);
                if r.next_u32() % 3 == 0 {
                    let w = r.next_u32();
                    mutate(c, ID_UPDATE, this + FLOATING_MATRICES, w);
                }
                args(c, r, this);
            },
        );
    }

    // --- Floating_v51. ---------------------------------------------------------------------------

    wrapped_void!(old_floating_update, ssx3_ee::s12::f_00361858__generated);
    wrapped_void!(typed_floating_update, a_floating_update_matrices);

    // Branches: the v-table pointer at +0xc read once (one seed in seven the slot-24 fake switches
    // it to the second table, which must change nothing: the old body keeps it); slot 33's
    // adjustment read before slot 24's call (a write to it by the call must not show); slot 24
    // called with `this` plus its adjustment (the real getter or the fake's whole answer); slot
    // 33's method read after the call (a write to it shows: the floating node's or the animation
    // object's, both faked) and called with `this` plus its adjustment, slot 24's whole answer and
    // the cache pointer (read after the call: a write shows); the flag halfword read again at the
    // end and its bit 0 cleared (a write to it by the slot-33 fakes shows); on one armed seed in
    // four a callee unwinds.
    #[test]
    fn floating_update_matrices_boundary() {
        run(
            0x0036_1858,
            old_floating_update,
            typed_floating_update,
            &|c, r, _| {
                let this = entity(c, r);
                script(c, r, ID_GET_MATRIX);
                arm_random(c, r, &[ID_GET_MATRIX], &[ID_SET_FLOATING, ID_SET_ANIM]);
                let word = r.next_u32();
                let other = pick(r, &[FN_SET_FLOATING, FN_SET_ANIM]);
                match r.next_u32() % 7 {
                    0 => mutate(c, ID_GET_MATRIX, this + FLOATING_VTABLE, VT[1]),
                    1 => mutate(c, ID_GET_MATRIX, VT[0] + VT_SET_MATRIX, word),
                    2 => mutate(c, ID_GET_MATRIX, VT[0] + VT_SET_MATRIX + 4, other),
                    3 => mutate(c, ID_GET_MATRIX, this + FLOATING_MATRICES, word),
                    4 => {
                        for id in [ID_SET_FLOATING, ID_SET_ANIM] {
                            mutate(c, id, this + FLOATING_FLAGS - 2, word);
                        }
                    }
                    _ => {}
                }
                args(c, r, this);
            },
        );
    }

    // --- AnimObject_v51. -------------------------------------------------------------------------

    wrapped_void!(old_anim_update, ssx3_ee::s11::f_0034dc90__generated);
    wrapped_void!(typed_anim_update, a_anim_object_update_matrices);

    // Branches: slot 52 of the v-table at +0x20 first (`this` plus its adjustment, the real leaf
    // or the fake); the v-table pointer then read again (one seed in seven the slot-52 fake
    // switches it to the second table: every later slot comes from it; the slot-24 fake's switch
    // must change nothing); slot 33's adjustment read before slot 24's call and its method after
    // it (writes by the slot-24 fake: the adjustment must not show, the method must), slot 24
    // and 33 called for the embedded modifier (`this + 0x14`), the cache pointer (+0x44) read
    // after the slot-24 call, the flag halfword (+0x26) read again at the end (a write by the
    // slot-33 fakes shows); on one armed seed in four a callee unwinds.
    #[test]
    fn anim_object_update_matrices_boundary() {
        run(
            0x0034_dc90,
            old_anim_update,
            typed_anim_update,
            &|c, r, _| {
                let this = entity(c, r);
                script(c, r, ID_GET_MATRIX);
                arm_random(
                    c,
                    r,
                    &[ID_GET_MATRIX, ID_UPDATE],
                    &[ID_SET_FLOATING, ID_SET_ANIM],
                );
                let word = r.next_u32();
                let other = pick(r, &[FN_SET_FLOATING, FN_SET_ANIM]);
                let by = pick(r, &[ID_UPDATE, ID_GET_MATRIX]);
                match r.next_u32() % 7 {
                    0 => mutate(c, by, this + MODOBJ_VTABLE, VT[1]),
                    1 => mutate(c, ID_GET_MATRIX, VT[0] + VT_SET_MATRIX, word),
                    2 => mutate(c, ID_GET_MATRIX, VT[0] + VT_SET_MATRIX + 4, other),
                    3 => mutate(c, by, this + MODOBJ_MATRICES, word),
                    4 => {
                        for id in [ID_SET_FLOATING, ID_SET_ANIM] {
                            mutate(c, id, this + MODOBJ_FLAGS - 2, word);
                        }
                    }
                    _ => {}
                }
                args(c, r, this);
            },
        );
    }

    // --- ModObj_v24 (`getMatrix`). ---------------------------------------------------------------

    wrapped!(old_get_matrix, ssx3_ee::s11::f_00356078__generated);
    wrapped!(typed_get_matrix, a_mod_obj_get_matrix);

    // Branches: no modifier block, or a block whose first word is null: the instance pointer
    // (+0x18, a random word, edge values included) plus 0x10 sign-extended, nothing called; a
    // modifier object: its v-table at +0 and slot 18 (the neighbouring slots hold other methods,
    // adjustments zero, positive, negative or a halfword extreme) called with `this` only, the
    // callee's whole `v0` handed back (the real leaf's 0, or on half of the seeds the fake's
    // scripted low-word-zero, all-ones, negative or pointer answer); on one armed seed in four the
    // callee unwinds. `a0` has a random upper half on one seed in four.
    #[test]
    fn mod_obj_get_matrix_boundary() {
        run(0x0035_6078, old_get_matrix, typed_get_matrix, &|c, r, _| {
            vtables(c, r);
            fill(c, r, NODE, 0x10);
            fill(c, r, ROOT_OBJ, 4);
            put32(c, ROOT_OBJ + OBJECT_VTABLE, VT[0]);
            let held = if r.next_u32() % 6 == 0 { 0 } else { BLOCK };
            put32(c, NODE + NODE_MODIFIER_BLOCK, held);
            let root = if r.next_u32() % 6 == 0 { 0 } else { ROOT_OBJ };
            put32(c, BLOCK, root);
            let instance = pick(r, &[0x0080_5c40, 0x7fff_fff0, 0xffff_fff8, 0, 0x8000_0000]);
            let instance = if r.next_u32() % 2 == 0 {
                instance
            } else {
                r.next_u32()
            };
            put32(c, NODE + NODE_INSTANCE, instance);
            script(c, r, ID_ROOT);
            arm_random(c, r, &[ID_ROOT], &[]);
            args(c, r, NODE);
            maybe_stale::<ModPart>(c, r, NODE);
            maybe_stale::<ModifierBlock>(c, r, BLOCK);
        });
    }

    // --- ParentModifier_UpdateTransform. ---------------------------------------------------------

    wrapped_void_vu!(
        old_parent_update,
        ssx3_ee::s11::f_00357108__generated,
        Some(&PARENT_VU)
    );
    wrapped_void_vu!(
        typed_parent_update,
        a_parent_modifier_update_transform,
        None
    );

    // The modifier: small floats at +0x30..+0xbf (the offset vector and the matrix rows, the
    // translation row at +0x80), random words elsewhere; the holder (+0xa0) whose +0xc is the
    // parent object (none one time in six) with its v-table pointer at +0xc; the parent's two
    // v-tables: slot 26 one of the two real leaves, slot 29 the real implementer (always faked);
    // the matrix sources, and the scripted pointer answers of slot 29: a source matrix, one a
    // quadword away, a misaligned one or the modifier's own matrix (the destination), whole
    // registers with a random upper half now and then.
    fn parent_scene(c: &mut Cpu, r: &mut Rng) {
        fill(c, r, OBJ, 0x40);
        for i in 0..0x24 {
            let w = small_f(r);
            put32(c, OBJ + 0x30 + 4 * i, w);
        }
        for (k, holder) in HOLDERS.into_iter().enumerate() {
            fill(c, r, holder, 0x10);
            fill(c, r, PARENTS[k], 0x10);
            put32(c, PARENTS[k] + PARENT_OBJECT_VTABLE, OVT[0]);
            let parent = if r.next_u32() % 6 == 0 { 0 } else { PARENTS[k] };
            put32(c, holder + HOLDER_PARENT, parent);
        }
        put32(c, OBJ + PARENT_HOLDER, HOLDERS[0]);
        for vt in OVT {
            fill(c, r, vt, 0x80);
        }
        let leaves = if r.next_u32() % 2 == 0 {
            [FN_HAS_0, FN_HAS_1]
        } else {
            [FN_HAS_1, FN_HAS_0]
        };
        slot_pair(c, r, OVT, VT_HAS_ANIM_MATS, &DELTAS, leaves);
        slot_pair(c, r, OVT, VT_GET_MATRIX_AT, &DELTAS, [FN_GET_AT; 2]);
        for i in 0..0x40 {
            let w = small_f(r);
            put32(c, MATSRC + 4 * i, w);
            let w = small_f(r);
            put32(c, MATS + 4 * i, w);
        }
        for n in 0..16 {
            let at = pick(
                r,
                &[
                    MATS,
                    MATS + 0x10,
                    MATS + 0x20,
                    MATS + 8,
                    OBJ + PARENT_MATRIX,
                    OBJ + PARENT_MATRIX + 8,
                ],
            );
            let v = junk(r, at);
            put64(c, SCRIPT + 0x80 * ID_GET_AT + 8 * n, v);
        }
        for id in [ID_HAS_0, ID_HAS_1] {
            script(c, r, id);
        }
    }

    // Branches: no parent object (the holder's +0xc null): only the dirty word cleared, nothing
    // called; a parent whose slot 26 (a real leaf, 0 or 1, or on half of the seeds the fake's
    // whole scripted answer: low-word-zero and wide values count as non-zero) answers non-zero:
    // the v-table pointer read again (one seed in four the fake switches it to the second table),
    // the animation index (+0x90, whole, read after the call: one seed in four the fake changes
    // it) and the slot-29 call (`parent + adjustment`, the index), its whole pointer answer copied
    // as four whole quadwords to +0x50 (the loads all before the stores, so a source that
    // overlaps the destination copies as a whole); zero: `Instance_GetNodeMatrix(holder, index,
    // +0x50)` (the holder and index read again: one seed in four the fake changes the holder),
    // whose fake writes a matrix; then the translation row (read after the copy or call) plus the
    // offset rotated by the matrix, the dirty word (+0x44) cleared. On one armed seed in four a
    // callee unwinds. The wrapper stores the whole VU0 state after the call (VF1..VF31, ACC, I,
    // Q, seeded random by the scrambled machine and the fixture): the old body's VF1..VF8, VF12
    // and ACC (VF1 and VF2 on the animation path only) are republished with the same values, and
    // nothing else changes; half of the seeds make every fake call overwrite part of VF1..VF15
    // and ACC first (the publication comes after the last call, and an unwound call leaves
    // nothing published).
    #[test]
    fn parent_modifier_update_transform_boundary() {
        run(
            0x0035_7108,
            old_parent_update,
            typed_parent_update,
            &|c, r, _| {
                parent_scene(c, r);
                arm_random(c, r, &[ID_HAS_0, ID_HAS_1], &[ID_GET_AT, ID_NODE_MATRIX]);
                let word = r.next_u32();
                let write = match r.next_u32() % 4 {
                    0 => Some((PARENTS[0] + PARENT_OBJECT_VTABLE, OVT[1])),
                    1 => Some((OBJ + PARENT_INDEX, word)),
                    2 => Some((OBJ + PARENT_HOLDER, HOLDERS[1])),
                    _ => None,
                };
                if let Some((to, with)) = write {
                    for id in [ID_HAS_0, ID_HAS_1] {
                        mutate(c, id, to, with);
                    }
                }
                vu_fixture(c, r);
                args(c, r, OBJ);
                maybe_stale::<PositionModifier>(c, r, OBJ);
                maybe_stale::<ParentPart>(c, r, ParentPart::of(OBJ));
            },
        );
        // What the old body wrote of VU0 (the test compares all of it, the typed side must
        // match): VF1..VF8, VF12 and ACC, nothing else, Q and I never. Only the oracle runs the
        // old body: a replay (and a record run) has nothing to note.
        if !crate::difftest::vectors::replay() {
            let written = PARENT_VU.load(Ordering::Relaxed);
            assert_eq!(
                written,
                0x1fe | (1 << 12) | VU_ACC,
                "VU0 registers the old body wrote"
            );
        }
    }

    // --- MultiSplineModifier_v03. ----------------------------------------------------------------

    wrapped_void_vu!(old_msm_transform, ssx3_ee::s11::f_0035a5d8__generated, None);
    wrapped_void_vu!(
        typed_msm_transform,
        a_multi_spline_modifier_update_transform,
        None
    );

    // The one path: `UpdateNodes(this)`, a tail call through the function table in the old body
    // (dropped from its log: it runs the real `UpdateNodes`), a direct call in the typed one; the
    // scenes of `UpdateNodes`' boundary. `a0` has a random upper half on one seed in four.
    #[test]
    fn multi_spline_modifier_update_transform_boundary() {
        run_mapped(
            0x0035_a5d8,
            old_msm_transform,
            typed_msm_transform,
            &nodes_fixture,
            nodes_map,
        );
    }

    // --- The root transform getters. -------------------------------------------------------------

    wrapped!(old_position_get, ssx3_ee::s12::f_00361940__generated);
    wrapped!(typed_position_get, a_position_modifier_get_matrix);
    wrapped!(old_magnet_get, ssx3_ee::s12::f_00361a60__generated);
    wrapped!(typed_magnet_get, a_magnet_modifier_get_root_transform);
    wrapped!(old_spline_get, ssx3_ee::s12::f_00361b90__generated);
    wrapped!(typed_spline_get, a_spline_modifier_get_root_transform);
    wrapped!(old_msm_get, ssx3_ee::s12::f_00361c20__generated);
    wrapped!(typed_msm_get, a_multi_spline_modifier_get_root_transform);

    // The entity as a modifier: its v-table at +0, the dirty word at `dirty` (zero, one, a word
    // with only bit 31 or all ones, a word that is zero in its low halfword only), slot 3 the
    // real no-op leaf (or the fake on half of the seeds, which on one seed in three clears the
    // dirty word after the call: the old body does not look again), on one armed seed in four
    // unwinding.
    fn getter_fixture(c: &mut Cpu, r: &mut Rng, dirty: u32) -> u32 {
        let this = entity(c, r);
        let word = pick(r, &[0, 0, 1, 0x8000_0000, 0xffff_ffff, 0x1_0000, 0x10]);
        put32(c, this + dirty, word);
        arm_random(c, r, &[ID_TRANSFORM], &[]);
        if r.next_u32() % 3 == 0 {
            mutate(c, ID_TRANSFORM, this + dirty, 0);
        }
        args(c, r, this);
        this
    }

    // Branches: dirty word zero (the matrix pointer, `this` plus the matrix offset sign-extended
    // from the low word, nothing called) and non-zero (slot 3 first, `this` plus the adjustment,
    // `a0` only: the callee must not be given `a1`; the answer is the same pointer).
    #[test]
    fn position_modifier_get_matrix_boundary() {
        run(
            0x0036_1940,
            old_position_get,
            typed_position_get,
            &|c, r, _| {
                let this = getter_fixture(c, r, POSITION_DIRTY);
                maybe_stale::<PositionModifier>(c, r, this);
            },
        );
    }

    // As `PositionModifier_GetMatrix`, for the dirty word at +0x50 and the matrix at +0x60.
    #[test]
    fn magnet_modifier_get_root_transform_boundary() {
        run(0x0036_1a60, old_magnet_get, typed_magnet_get, &|c, r, _| {
            let this = getter_fixture(c, r, MAGNET_DIRTY);
            maybe_stale::<MagnetModifier>(c, r, this);
        });
    }

    // As `PositionModifier_GetMatrix`, for the dirty word at +0x58 (`RootTransformDirty`, a live
    // spline modifier on half of the seeds) and the matrix at +0x60.
    #[test]
    fn spline_modifier_get_root_transform_boundary() {
        run(0x0036_1b90, old_spline_get, typed_spline_get, &|c, r, _| {
            let this = getter_fixture(c, r, SPLINE_DIRTY);
            maybe_stale::<SplineModifier>(c, r, this);
        });
    }

    // Branches as the others, for the dirty word at +0x30; the answer is the first node object's
    // matrix: the pointer at +0x44 read after the update (one seed in three the slot-3 fake
    // switches it to the second pointer word), the word it points to (random, bit 31 included)
    // plus 0x10 sign-extended.
    #[test]
    fn multi_spline_modifier_get_root_transform_boundary() {
        run(0x0036_1c20, old_msm_get, typed_msm_get, &|c, r, _| {
            let this = getter_fixture(c, r, MSM_DIRTY);
            for p in PTRW {
                let w = r.next_u32();
                put32(c, p, w);
            }
            put32(c, this + MSM_NODES, PTRW[0]);
            crate::difftest::adopt_stale::<MultiSplineModifier>(c, this);
            if r.next_u32() % 3 == 0 {
                mutate(c, ID_TRANSFORM, this + MSM_NODES, PTRW[1]);
            }
        });
    }

    // --- MultiSplineModifier_UpdateNodes. --------------------------------------------------------

    wrapped_void_vu!(
        old_update_nodes,
        ssx3_ee::s11::f_0035ac20__generated,
        Some(&NODES_VU)
    );
    wrapped_void_vu!(
        typed_update_nodes,
        a_multi_spline_modifier_update_nodes,
        None
    );

    // The old bodies evaluate the path by address (`EvalPathAtDistance`, which calls the segment
    // entry by address): dropped from the log, the old side runs the real ones (their stores are
    // compared in RAM, their VU0 state by the wrapper) and the typed side the value core;
    // `UpdateNodes` itself (from `updateTransform`) the same way. The sine, cosine and arc tangent
    // take `f12` only: the `f13` the old body leaves for them is not compared, nor the absolute
    // addresses of the sine and cosine scratch ([`sin_cos_args`]).
    fn nodes_map(c: &mut Cpu, r: &[u64; 7]) -> Map {
        match r[0] as u32 {
            EVAL_PATH_AT_DISTANCE | EVAL_SEGMENT | UPDATE_NODES => Map::Drop(0),
            SIN_COS => {
                let mut call = *r;
                (call[1], call[2]) = sin_cos_args(r[1], r[2]);
                call[6] = 0;
                Map::As(call)
            }
            ATAN => {
                let mut call = *r;
                call[6] = 0;
                Map::As(call)
            }
            _ => fakes::kernel_map(c, r),
        }
    }

    fn key_at(i: u32) -> u32 {
        KEYS + 0x100 * i
    }

    // The path's key chain (the real evaluation walks it): four keys starting at `length * (i +
    // 1) / 5` (PS2 arithmetic), their basis rows from the direction pool, with one lane zero in
    // every row now and then (a zero direction component: the angles' zero denominators and
    // numerators), small coefficients; the cursor on a random key with a random index.
    fn key_chain(c: &mut Cpu, r: &mut Rng, length: u32) {
        for i in 0..KEY_COUNT {
            let key = key_at(i);
            fill(c, r, key, 0x40);
            for lane in 0..4 {
                let zero = r.next_u32() % 4 == 0;
                for row in 0..4 {
                    let v = if zero { 0 } else { dir_f(r) };
                    put32(c, key + 0x10 + 0x10 * row + 4 * lane, v);
                }
            }
            for k in 0..4 {
                let v = small_f(r);
                put32(c, key + 0x50 + 4 * k, v);
            }
            let prev = if i == 0 { 0 } else { key_at(i - 1) };
            let next = if i + 1 == KEY_COUNT { 0 } else { key_at(i + 1) };
            put32(c, key + 0x60, prev);
            put32(c, key + 0x64, next);
            let share = FpuF32::from_f32((i + 1) as f32 / (KEY_COUNT + 1) as f32);
            put32(c, key + 0x84, (FpuF32(length) * share).0);
        }
        let cursor = MSM + MULTI_CURSOR_AT;
        let index = r.next_u32();
        put32(c, cursor + 4, index);
        let start = key_at(r.next_u32() % KEY_COUNT);
        put32(c, cursor + 8, start);
    }

    // The modifier with `count` nodes: mode, spin, start and length, the path's key chain, the
    // states (random words), the node objects (own objects, or objects that overlap the node's
    // state, so the matrix stores overwrite what the position is read from) and a second object
    // array. The game image is loaded: the real sine, cosine and arc tangent run. Last, on half
    // of the seeds each, the cursor and the nodes' path vectors are live (adopted after every raw
    // write, their block bytes inverted).
    fn nodes_scene(c: &mut Cpu, r: &mut Rng, count: i32, mode: u32, spin: u32) {
        elf_image(c);
        fill(c, r, MSM, 0x20);
        put32(c, MSM + MSM_COUNT, count as u32);
        put32(c, MSM + MSM_MODE, mode);
        put32(c, MSM + MSM_SPIN, spin);
        let start = small_f(r);
        put32(c, MSM + MSM_START, start);
        let length = if r.next_u32() % 4 == 0 {
            small_f(r)
        } else {
            pick(r, &[1.0f32, 2.0, 0.5, 4.0, 10.0, 0.0, -1.0]).to_bits()
        };
        put32(c, MSM + MULTI_CURSOR_AT + 0xc, length);
        key_chain(c, r, length);
        put32(c, MSM + MSM_STATES, ST[0]);
        put32(c, MSM + MSM_NODES, OBJS[0]);
        for st in ST {
            fill(c, r, st - 0x100, (0x100 + 0x60 * MAX_NODES as u32) / 4);
        }
        fill(c, r, NODEOBJ, 0x80 * 8 / 4);
        for k in 0..MAX_NODES as u32 {
            let state = ST[0] + NS_STRIDE * k;
            let own = NODEOBJ + 0x80 * (k % 8);
            let first = pick(
                r,
                &[
                    own,
                    own,
                    own,
                    state,
                    state - 0x10,
                    state - 0x40,
                    state - 0x30,
                    state + 0x20,
                    state + NS_STRIDE,
                    state - 0x20,
                ],
            );
            put32(c, OBJS[0] + 4 * k, first);
            put32(c, OBJS[1] + 4 * k, NODEOBJ + 0x80 * ((k + 3) % 8));
        }
        if r.next_u32() % 2 == 0 {
            make_cursor_live(c, MSM + MULTI_CURSOR_AT);
        }
        if r.next_u32() % 2 == 0 {
            for k in 0..MAX_NODES as u32 {
                adopt_stale::<MultiNodePath>(c, ST[0] + NS_STRIDE * k);
            }
        }
    }

    // The fixture of the two `UpdateNodes` boundaries: a random count, mode and spin angle, the
    // scene, the modifier's typed part live, the VU0 side. On one seed in four the sine fake
    // answers (the angle and one) and switches one field after its first call: the node objects
    // array, the state array (ignored), the mode, the count (shrinking) or the spin angle (to zero
    // or another value when it was not zero); its call 0..3 unwinds on one of those seeds in four.
    fn nodes_fixture(c: &mut Cpu, r: &mut Rng, _: u32) {
        let count = pick(r, &COUNTS);
        let mode = pick(r, &MODES);
        let spin = if r.next_u32() % 3 == 0 {
            pick(r, &[0, 0x8000_0000])
        } else if r.next_u32() % 5 == 0 {
            r.edge_f32()
        } else {
            pick(r, &[0.5f32, 1.0, -0.7, 3.0, 0.001, 100.0]).to_bits()
        };
        nodes_scene(c, r, count, mode, spin);
        adopt_stale::<MultiSplineModifier>(c, MSM);
        arm_random(c, r, &[], &[]);
        if r.next_u32() % 4 == 0 {
            let nonzero = !FpuF32(spin).eq_s(FpuF32::ZERO);
            let another = pick(r, &[2.0f32, -1.5, 0.25]).to_bits();
            match r.next_u32() % 6 {
                0 if count > 1 => {
                    let shrunk = 1 + r.next_u32() % (count as u32 - 1);
                    mutate(c, ID_SIN_COS, MSM + MSM_COUNT, shrunk);
                }
                1 => mutate(c, ID_SIN_COS, MSM + MSM_MODE, pick(r, &MODES)),
                2 => mutate(c, ID_SIN_COS, MSM + MSM_NODES, OBJS[1]),
                3 => mutate(c, ID_SIN_COS, MSM + MSM_STATES, ST[1]),
                4 if nonzero => mutate(c, ID_SIN_COS, MSM + MSM_SPIN, pick(r, &[0, another])),
                _ => put32(c, ENABLED, 1 << ID_SIN_COS),
            }
        }
        vu_fixture(c, r);
        args(c, r, MSM);
    }

    // Branches: the count (none, one, a few, negative, the table's size) with the distances
    // `start + i * length / count` (the step of a zero count is a division by zero) wrapped into
    // `[0, length)` (below zero: plus the length, at or above the length: minus it; a negative
    // or zero length); the spin matrix with a non-zero angle (zero of both signs: none) and the
    // node matrix times it; the path evaluated for each node (the cursor's walk over the key
    // chain, back, forward or neither; the cursor live or its guest words) and stored into the
    // node's path vectors (live or guest words); the squared direction stored; the mode read
    // after each evaluation (2 and 3: the yaw, 1 and 3: the pitch, with zero, both signs and zero
    // denominators); the object array read after it (the node object may overlap its state: the
    // position is read after the rotation rows are stored), the state pointer once and the count
    // at the end of every node (switched by the sine fake on some seeds); the guest sine, cosine
    // and arc tangent called in the old order; the dirty word cleared. The wrapper stores the
    // whole VU0 state after the call: with a spin angle every node leaves VF1..VF15 and ACC,
    // without one the last evaluation's VF3..VF8, VF12 and ACC show; when the sine fake clobbers
    // part of them and unwinds, or the spin angle turns zero, the earlier published registers
    // show through where the clobber did not reach.
    #[test]
    fn multi_spline_modifier_update_nodes_boundary() {
        run_mapped(
            0x0035_ac20,
            old_update_nodes,
            typed_update_nodes,
            &nodes_fixture,
            nodes_map,
        );
        // VF1..VF15 and ACC (the nodes with a spin angle), nothing else, Q and I never. Only the
        // oracle runs the old body: a replay (and a record run) has nothing to note.
        if !crate::difftest::vectors::replay() {
            let written = NODES_VU.load(Ordering::Relaxed);
            assert_eq!(written, 0xfffe | VU_ACC, "VU0 registers the old body wrote");
        }
    }

    // A node count above the old frame's 256-word distance table, a count that grows past the
    // distances computed (the old loop reads the stack beyond them), or a spin angle that turns
    // non-zero after the spin matrix was skipped (the old body multiplies by the frame's garbage)
    // has nothing to compare it with: the typed body halts. Typed only: the fatal hook marks the
    // machine, the call fails, and the dirty word is not cleared. Only a callee can change the
    // count or the spin angle during the update: the sine fake does here (every node calls it
    // three times, before the spin angle is read again).
    #[test]
    fn multi_spline_modifier_update_nodes_malformed_halts() {
        const MARK: u32 = 0xdead_0b1d;
        // (count, spin angle, the sine fake's write, nodes updated before the halt)
        let cases: [(i32, u32, Option<(u32, u32)>, u32); 5] = [
            (257, 0, None, 0),
            (0x7fff_ffff, 0, None, 0),
            (1, 0, Some((MSM + MSM_COUNT, 3)), 1),
            (2, 0, Some((MSM + MSM_COUNT, 0x100)), 2),
            (3, 0, Some((MSM + MSM_SPIN, 0x3f80_0000)), 1),
        ];
        for (seed, (count, spin, write, nodes)) in cases.into_iter().enumerate() {
            let mut c = fresh();
            let mut r = fakes::machine(&mut c, seed as u32, MAGIC as u64 ^ 0x0035_ac20, 0);
            c.hooks.fatal = |c, _, _| c.cop0[0] = MARK;
            c.cop0[0] = 0;
            nodes_scene(&mut c, &mut r, count, 3, spin);
            // Keep the matrices off the nodes we check after the halt.
            for i in 0..nodes {
                put32(&mut c, OBJS[0] + 4 * i, NODEOBJ + 0x80 * i);
            }
            put32(&mut c, MSM + MSM_DIRTY, 0x1234_5678);
            arm(&mut c);
            c.bus.write32(CNT, 0);
            put32(&mut c, ENABLED, 0);
            put32(&mut c, UNWIND_AT, u32::MAX);
            if let Some((to, with)) = write {
                mutate(&mut c, ID_SIN_COS, to, with);
            }
            adopt_stale::<MultiSplineModifier>(&mut c, MSM);
            let result = multi_spline_modifier_update_nodes(&mut c, MSM as u64);
            assert!(result.is_err(), "case {seed}: the call must halt");
            assert_eq!(c.cop0[0], MARK, "case {seed}: the fatal hook ran");
            let ran = c.bus.read32(COUNTERS + 4 * ID_SIN_COS);
            assert_eq!(ran, 3 * nodes, "case {seed}: sine calls before the halt");
            for i in 0..nodes {
                let node = ST[0] + i * NS_STRIDE;
                let dir = read_node_path(&mut c, node, |p| p.dir);
                let [x, y] = [dir[0], dir[1]].map(|v| FpuF32(v.to_bits()));
                let q = c.live_object::<NodeSquares>(node + 0x50).unwrap();
                let squares = (q.x.to_bits(), q.y.to_bits());
                assert_eq!(squares, ((x * x).0, (y * y).0), "case {seed}, node {i}");
            }
            let dirty = c.live_object::<MultiSplineModifier>(MSM).unwrap().dirty;
            assert_eq!(dirty, 0x1234_5678, "case {seed}: dirty word kept");
        }
    }
}
