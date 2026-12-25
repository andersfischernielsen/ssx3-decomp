//! `src/camera/trigger/cameratriggerfactory.cpp`, native (cluster n32, list
//! `list-n32-camera-cameratriggerfactory-4`): the script camera's look-at copy and deleting
//! destructor, the point-bound clamp, the two trigger-array destructors, the octree trigger
//! collector (`descend`), the chase-camera constructors / eye-drop and tuning getters /
//! `ResetForRider` leaves for the default 2/3/4, direction-NE and spoke cameras.
//!
//! Guest objects stay in RAM where the register-level code reads them, through named offsets.
//! Calls into code that is still register-level (the chase base constructor, the active trigger
//! list's `Find`/`Add`, `ChaseCameraAlgorithm_ResetForRider`/`InitFromRider`, the virtual
//! slots, the allocator's delete) stay `gcall`s / `gvcall`s by address, so the call logs match
//! the old bodies'. The `ResetForRider`s compare and pass the rider index as the whole 64-bit
//! value the old bodies used (`arg64` in the adapter, full `v0` after the virtual getter, full
//! `a1` at the reset call). The octree walk is an explicit Rust stack (preorder, re-reading each
//! sibling after the preceding subtree), so it does not grow the host stack.
//!
//! Floats: the direction constructor's angle uses [`FpuF32`] (`cvt.s.w`, `mul.s`); the eye-drop
//! and tuning leaves copy the raw bits. Not reproduced on purpose: cycle charges, stack frames
//! and callee-saved spills, FCC leftovers, and the stale argument registers the old bodies
//! leave for callees that do not read them. Kernel services: none.
//!
//! The spoke camera's `GetFocusPoint` (0x177ef8), `ComputeDesiredEye` (0x177fc0), `Update`
//! (0x178208) and `ResetForRider` (0x1783e0) keep their vec4 results in Rust: the two getters
//! have owned `*_value` cores that `Update` and `ResetForRider` call directly (VU0 macro-ops as
//! lane arithmetic in the old order: `vmul`/`vadd`/`vsub` by a broadcast scalar, the four-lane
//! dot product with `sqrt`, the normalising `div`). The hidden-return virtual slots of the
//! rider camera target (slots 1, 3, 4 and the pointer-returning slot 10 and the rider's slot
//! 5) are real boundaries: a small lent `with_stack` buffer is the ABI view of the out-vec4 and
//! is read back into a Rust value. `Update` lends a 0x70-byte `sCamInfo` to the typed
//! `GatherRiderState` (called by address with `f12..f19` as the old body does) and reads its
//! velocity (`+0x20`) back as the `ComputeDesiredEye` input.

use crate::abi::{arg, arg64, ret, set_fret, set_gpr128, set_ret};
use crate::call::{JOB_RA, Unwound, call_ptr, gcall, gvcall};
use crate::cameratriggerman_4::with_stack;
use crate::chase_post::{ChaseTuning, store_tuning};
use crate::ps2f::{FpuF32, VuF32};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::race::{read_chase, with_chase};
use ssx3_game_base::tick;

type R<T> = Result<T, Unwound>;

const NO_ARGS: [u32; 0] = [];

// --- Guest functions still called by address. --------------------------------------------------

/// `__builtin_delete(p)`.
const BUILTIN_DELETE: u32 = 0x0031_7e50;
/// `ChaseCameraAlgorithm_ctor(this)`.
const CHASE_ALGORITHM_CTOR: u32 = 0x0016_2318;
/// `ChaseCameraAlgorithm_ResetForRider(this, id)`, `..._InitFromRider(this)`.
const CHASE_RESET_FOR_RIDER: u32 = 0x0016_6c60;
const CHASE_INIT_FROM_RIDER: u32 = 0x0016_6550;
/// `ActiveCameraTriggerList_Find(list, trigger)`, `..._Add(list, trigger)`.
const ACTIVE_FIND: u32 = 0x0016_c6b0;
const ACTIVE_ADD: u32 = 0x0016_c718;

// --- Guest object layouts. ---------------------------------------------------------------------

/// An algorithm's method table.
const ALGORITHM_VTABLE: u32 = 0x10;
/// The target's owner pointer and the rider object inside the owner.
const TARGET_OWNER: u32 = 0x4;
const RIDER_OBJECT: u32 = 0x6c0;
/// The rider's `getCurrentAlgorithm` virtual slot (7) and the algorithm's notify slot (5).
const SLOT_RIDER_INDEX: u32 = 7;
const SLOT_NOTIFY: u32 = 5;
/// `ResetForRider`'s initialisation `f13` (300.0).
const INIT_HEIGHT_300: u32 = 0x4396_0000;

/// The octree node: children at `+0x0..+0x1c`, trigger-list head at `+0x28`.
const NODE_CHILDREN: u32 = 0x0;
const NODE_CHILDREN_END: u32 = 0x20;
const NODE_LIST: u32 = 0x28;
/// A trigger-list entry: next at `+0`, kind at `+8` (4 = camera trigger), trigger at `+0xc`.
const ENTRY_NEXT: u32 = 0x0;
const ENTRY_TYPE: u32 = 0x8;
const ENTRY_TRIGGER: u32 = 0xc;
const ENTRY_CAMERA_TRIGGER: u32 = 4;
/// The active-list node's flag word set to 1 on a hit.
const ACTIVE_NODE_FLAG: u32 = 0xc;
/// The collision callback: active list at `+0`, rider owner at `+4`.
const CTX_LIST: u32 = 0x0;
const CTX_OWNER: u32 = 0x4;
/// A camera trigger: its volume at `+8`.
const TRIGGER_VOLUME: u32 = 0x8;
/// A volume: method-table pointer at `+0x24`, slot 7 (`containsPoint`) at `+0x38`.
const VOLUME_VTABLE: u32 = 0x24;
const VT_VOLUME_CONTAINS: u32 = 0x38;
const VT_RIDER_POSITION: u32 = 0x28;

/// The dtor vtable installed by `AlgorithmicScriptCameraAlgo_dtor` (`0x460000 - 0x4220`).
const SCRIPT_RELATIVE_VTABLE: u32 = 0x0045_bde0;
/// The point-bound point's `w` lane.
const ONE_BITS: u32 = 0x3f80_0000;

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

fn lh_delta(c: &mut Cpu, a: u32) -> u32 {
    c.lh(a) as u32
}

/// The game's `gp` register plus a signed offset.
fn gp_addr(c: &Cpu, off: i32) -> u32 {
    (c.g[GP][0] as u32).wrapping_add(off as u32)
}

fn gp_float(c: &mut Cpu, off: i32) -> FpuF32 {
    let a = gp_addr(c, off);
    FpuF32(rd32(c, a))
}

// --- Script camera helpers. --------------------------------------------------------------------

/// `void* ScriptCameraAlgo_GetLookAt(out, src)` (0x176358): copy the 16-byte quad at
/// `src + 0x20` to `out` and return `out`.
pub fn script_camera_algo_get_look_at(c: &mut Cpu, out: u32, src: u32) -> u32 {
    let q = c.bus.read128(src.wrapping_add(0x20));
    c.bus.write128(out, q);
    out
}

/// `void AlgorithmicScriptCameraAlgo_dtor(this, flags)` (0x1763f8): install the class vtable at
/// `this + 0x10` and delete `this` when bit 0 of `flags` is set. The old body leaves the vtable
/// constant in `v0` when it does not delete.
pub fn algorithmic_script_camera_algo_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<()> {
    set_ret(c, SCRIPT_RELATIVE_VTABLE);
    wr32(
        c,
        this.wrapping_add(ALGORITHM_VTABLE),
        SCRIPT_RELATIVE_VTABLE,
    );
    if flags & 1 != 0 {
        gcall(c, BUILTIN_DELETE, [this])?;
    }
    Ok(())
}

/// `void CameraPointBoundObj_ClampPoint(v, out)` (0x176808): copy `v`'s x/y/z and write 1.0 in
/// the w lane, all loads before the stores so overlapping inputs work. The old `lq v0, 0(sp)`
/// copy is a 128-bit GPR write, so `v0` ends holding the same `{x, y, z, 1.0}` quad.
pub fn camera_point_bound_obj_clamp_point(c: &mut Cpu, v: u32, out: u32) {
    let z = rd32(c, v.wrapping_add(8));
    let y = rd32(c, v.wrapping_add(4));
    let x = rd32(c, v);
    set_gpr128(
        c,
        V0,
        (x as u128) | ((y as u128) << 32) | ((z as u128) << 64) | ((ONE_BITS as u128) << 96),
    );
    wr32(c, out, x);
    wr32(c, out.wrapping_add(4), y);
    wr32(c, out.wrapping_add(8), z);
    wr32(c, out.wrapping_add(0xc), ONE_BITS);
}

/// `int* p = *(int**)(this + 8); if (p) operator_delete(p);` shared by the two trigger-array
/// destructors (0x176840 / 0x176868).
fn delete_array_member(c: &mut Cpu, this: u32) -> R<()> {
    let p = rd32(c, this.wrapping_add(8));
    if p != 0 {
        gcall(c, BUILTIN_DELETE, [p])?;
    }
    Ok(())
}

/// `void CameraTriggerArray_45c1d0_v01(this)` (0x176840).
pub fn camera_trigger_array_45c1d0_v01(c: &mut Cpu, this: u32) -> R<()> {
    delete_array_member(c, this)
}

/// `void CameraTriggerArray_45c1b8_v01(this)` (0x176868).
pub fn camera_trigger_array_45c1b8_v01(c: &mut Cpu, this: u32) -> R<()> {
    delete_array_member(c, this)
}

// --- CameraTriggerMan_CollectOctreeNodeTriggers (0x176890). -------------------------------------

/// Walk one node's trigger list, activating each kind-4 camera trigger whose volume accepts the
/// rider position, in the old read order (volume vtable read before the rider's `getPosition`,
/// the `containsPoint` function pointer after it).
fn visit_node_triggers(c: &mut Cpu, node: u32, ctx: u32) -> R<()> {
    let mut entry = rd32(c, node.wrapping_add(NODE_LIST));
    while entry != 0 {
        if rd32(c, entry.wrapping_add(ENTRY_TYPE)) == ENTRY_CAMERA_TRIGGER {
            let trigger = rd32(c, entry.wrapping_add(ENTRY_TRIGGER));
            let owner = rd32(c, ctx.wrapping_add(CTX_OWNER));
            let volume = rd32(c, trigger.wrapping_add(TRIGGER_VOLUME));
            let rider = owner.wrapping_add(RIDER_OBJECT);
            let rider_vt = rd32(c, rider);
            let volume_vt = rd32(c, volume.wrapping_add(VOLUME_VTABLE));
            let rider_delta = lh_delta(c, rider_vt.wrapping_add(VT_RIDER_POSITION));
            let volume_delta = lh_delta(c, volume_vt.wrapping_add(VT_VOLUME_CONTAINS));
            let get_position = rd32(c, rider_vt.wrapping_add(VT_RIDER_POSITION + 4));
            let rider_this = rider.wrapping_add(rider_delta);
            let volume_this = volume.wrapping_add(volume_delta);
            gcall(c, get_position, [rider_this])?;
            let position = c.g[V0][0] as u32;
            let contains = rd32(c, volume_vt.wrapping_add(VT_VOLUME_CONTAINS + 4));
            gcall(c, contains, [volume_this, position])?;
            let hit = c.g[V0][0];
            if hit != 0 {
                let list = rd32(c, ctx.wrapping_add(CTX_LIST));
                gcall(c, ACTIVE_FIND, [list, trigger])?;
                let found = c.g[V0][0];
                if found != 0 {
                    wr32(c, (found as u32).wrapping_add(ACTIVE_NODE_FLAG), 1);
                } else {
                    let list = rd32(c, ctx.wrapping_add(CTX_LIST));
                    gcall(c, ACTIVE_ADD, [list, trigger])?;
                }
            }
        }
        entry = rd32(c, entry.wrapping_add(ENTRY_NEXT));
    }
    Ok(())
}

/// `void CameraTriggerMan_CollectOctreeNodeTriggers(node, ctx)` (0x176890, `descend`): preorder
/// walk of the octree node and its eight children; the pending `(node, next child offset)`
/// frames live in a Rust stack, and each child pointer is read after the preceding subtree.
pub fn camera_trigger_man_collect_octree_node_triggers(c: &mut Cpu, node: u32, ctx: u32) -> R<()> {
    let mut stack: Vec<(u32, u32)> = Vec::new();
    let mut at = node;
    loop {
        visit_node_triggers(c, at, ctx)?;
        stack.push((at, NODE_CHILDREN));
        let mut descended = false;
        while let Some((parent, next)) = stack.last_mut() {
            if *next >= NODE_CHILDREN_END {
                stack.pop();
                continue;
            }
            let child = rd32(c, parent.wrapping_add(*next));
            *next += 4;
            if child != 0 {
                at = child;
                descended = true;
                break;
            }
        }
        if !descended {
            break;
        }
    }
    Ok(())
}

// --- Chase-camera constructors. ------------------------------------------------------------------

/// The common chase-camera constructor: base constructor, type tag at `+0xc`, class method table
/// at `+0x10`; returns `this`.
fn chase_algorithm_ctor(c: &mut Cpu, this: u32, tag: u32, vtable: u32) -> R<u32> {
    gcall(c, CHASE_ALGORITHM_CTOR, [this])?;
    with_chase(c, this, |a| a.algorithm_type = tag as i32);
    wr32(c, this.wrapping_add(ALGORITHM_VTABLE), vtable);
    Ok(this)
}

/// `Default_2ChaseCameraAlgorithm_ctor(this)` (0x176a68): tag 0x3c, vtable `D_0045CAB0`.
pub fn default_2_chase_camera_algorithm_ctor(c: &mut Cpu, this: u32) -> R<u32> {
    chase_algorithm_ctor(c, this, 0x3c, 0x0045_cab0)
}

/// `Default_3ChaseCameraAlgorithm_ctor(this)` (0x176d68): tag 0x3d, vtable `D_0045CA38`.
pub fn default_3_chase_camera_algorithm_ctor(c: &mut Cpu, this: u32) -> R<u32> {
    chase_algorithm_ctor(c, this, 0x3d, 0x0045_ca38)
}

/// `Default_4ChaseCameraAlgorithm_ctor(this)` (0x177068): tag 0x3e, vtable `D_0045C9C0`.
pub fn default_4_chase_camera_algorithm_ctor(c: &mut Cpu, this: u32) -> R<u32> {
    chase_algorithm_ctor(c, this, 0x3e, 0x0045_c9c0)
}

/// `DirectionNeChaseCameraAlgorithm_ctor(this, n)` (0x1774c0): tag `n + 0x12`, vtable
/// `D_0045CB28` and the orbit angle `(float)n * 0.7853982` at `+0x390`.
pub fn direction_ne_chase_camera_algorithm_ctor(c: &mut Cpu, this: u32, n: u32) -> R<u32> {
    gcall(c, CHASE_ALGORITHM_CTOR, [this])?;
    let angle = FpuF32::from_i32(n as i32) * gp_float(c, -0x5f4c);
    with_chase(c, this, |a| a.algorithm_type = n.wrapping_add(0x12) as i32);
    wr32(c, this.wrapping_add(ALGORITHM_VTABLE), 0x0045_cb28);
    wr32(c, this.wrapping_add(0x390), angle.0);
    Ok(this)
}

/// `SpokeChaseCameraAlgorithm_ctor(this)` (0x177e50): tag 0x42, vtable `D_0045CCC8`.
pub fn spoke_chase_camera_algorithm_ctor(c: &mut Cpu, this: u32) -> R<u32> {
    chase_algorithm_ctor(c, this, 0x42, 0x0045_ccc8)
}

// --- Eye-drop and tuning getters. -----------------------------------------------------------------

/// The tuning (x, y, z, w) of the default 2/3/4, direction-NE and spoke cameras: the four
/// constants at `gp + base` (y), `+ 4` (x), `+ 8` (w) and `+ 0xc` (z), flag set.
fn tuning_value(c: &mut Cpu, base: i32) -> ChaseTuning {
    let y = gp_float(c, base);
    let x = gp_float(c, base + 4);
    let w = gp_float(c, base + 8);
    let z = gp_float(c, base + 0xc);
    Some([x, y, z, w])
}

/// The old bodies' output: `v0 = 1` and the record at `out`.
fn write_tuning(c: &mut Cpu, out: u32, t: ChaseTuning) {
    set_ret(c, 1);
    store_tuning(c, out, t);
}

/// `float Default_2ChaseCameraAlgorithm_GetEyeDrop(this)` (0x176ad0): `gp - 0x61ec`.
pub fn default_2_chase_camera_algorithm_get_eye_drop(c: &mut Cpu) -> FpuF32 {
    gp_float(c, -0x61ec)
}

/// `float Default_3ChaseCameraAlgorithm_GetEyeDrop(this)` (0x176dd0): `gp - 0x6134`.
pub fn default_3_chase_camera_algorithm_get_eye_drop(c: &mut Cpu) -> FpuF32 {
    gp_float(c, -0x6134)
}

/// `float Default_4ChaseCameraAlgorithm_GetEyeDrop(this)` (0x1770d0): `gp - 0x6078`.
pub fn default_4_chase_camera_algorithm_get_eye_drop(c: &mut Cpu) -> FpuF32 {
    gp_float(c, -0x6078)
}

/// `float SpokeChaseCameraAlgorithm_GetEyeDrop(this)` (0x177eb8): `gp - 0x5e20`.
pub fn spoke_chase_camera_algorithm_get_eye_drop(c: &mut Cpu) -> FpuF32 {
    gp_float(c, -0x5e20)
}

/// `void Default_2ChaseCameraAlgorithm_GetTuning(this, out)` (0x176ae0): `gp - 0x61e8`.
pub fn default_2_chase_camera_algorithm_get_tuning(c: &mut Cpu, out: u32) {
    let t = default_2_chase_camera_algorithm_get_tuning_value(c);
    write_tuning(c, out, t);
}

/// The owned core of the getter above (`ChaseCameraAlgorithm_PostUpdate` calls it directly).
pub fn default_2_chase_camera_algorithm_get_tuning_value(c: &mut Cpu) -> ChaseTuning {
    tuning_value(c, -0x61e8)
}

/// `void Default_3ChaseCameraAlgorithm_GetTuning(this, out)` (0x176de0): `gp - 0x6130`.
pub fn default_3_chase_camera_algorithm_get_tuning(c: &mut Cpu, out: u32) {
    let t = default_3_chase_camera_algorithm_get_tuning_value(c);
    write_tuning(c, out, t);
}

/// The owned core of the getter above (`ChaseCameraAlgorithm_PostUpdate` calls it directly).
pub fn default_3_chase_camera_algorithm_get_tuning_value(c: &mut Cpu) -> ChaseTuning {
    tuning_value(c, -0x6130)
}

/// `void Default_4ChaseCameraAlgorithm_GetTuning(this, out)` (0x1770e0): `gp - 0x6074`.
pub fn default_4_chase_camera_algorithm_get_tuning(c: &mut Cpu, out: u32) {
    let t = default_4_chase_camera_algorithm_get_tuning_value(c);
    write_tuning(c, out, t);
}

/// The owned core of the getter above (`ChaseCameraAlgorithm_PostUpdate` calls it directly).
pub fn default_4_chase_camera_algorithm_get_tuning_value(c: &mut Cpu) -> ChaseTuning {
    tuning_value(c, -0x6074)
}

/// `void DirectionNeChaseCameraAlgorithm_GetTuning(this, out)` (0x177558): `gp - 0x5f48`.
pub fn direction_ne_chase_camera_algorithm_get_tuning(c: &mut Cpu, out: u32) {
    let t = direction_ne_chase_camera_algorithm_get_tuning_value(c);
    write_tuning(c, out, t);
}

/// The owned core of the getter above (`ChaseCameraAlgorithm_PostUpdate` calls it directly).
pub fn direction_ne_chase_camera_algorithm_get_tuning_value(c: &mut Cpu) -> ChaseTuning {
    tuning_value(c, -0x5f48)
}

/// `void SpokeChaseCameraAlgorithm_GetTuning(this, out)` (0x177ec8): `gp - 0x5e1c`.
pub fn spoke_chase_camera_get_tuning(c: &mut Cpu, out: u32) {
    let t = spoke_chase_camera_get_tuning_value(c);
    write_tuning(c, out, t);
}

/// The owned core of the getter above (`ChaseCameraAlgorithm_PostUpdate` calls it directly).
pub fn spoke_chase_camera_get_tuning_value(c: &mut Cpu) -> ChaseTuning {
    tuning_value(c, -0x5e1c)
}

// --- Chase-camera ResetForRider leaves. ----------------------------------------------------------

/// Whether the camera's rider (virtual method 7 of the object at `owner + 0x6c0` of the
/// target's owner) is `id`; the old bodies compare the whole 64-bit `v0` with the 64-bit id.
fn rider_matches(c: &mut Cpu, this: u32, id: u64) -> R<bool> {
    let target = read_chase(c, this, |a| a.target);
    let owner = rd32(c, target.wrapping_add(TARGET_OWNER));
    gvcall(
        c,
        owner.wrapping_add(RIDER_OBJECT),
        0,
        SLOT_RIDER_INDEX,
        &NO_ARGS,
    )?;
    Ok(c.g[V0][0] == id)
}

/// `ChaseCameraAlgorithm_ResetForRider(this, id)` with the id forwarded in all 64 bits.
fn algorithm_reset_for_rider(c: &mut Cpu, this: u32, id: u64) -> R<()> {
    c.g[A0][0] = sx(this);
    c.g[A1][0] = id;
    c.g[A2][0] = 0;
    c.g[A3][0] = 0;
    call_ptr(c, CHASE_RESET_FOR_RIDER, JOB_RA)?;
    Ok(())
}

/// Shared `ResetForRider`: when the followed rider is `id`, reset the chase algorithm, initialise
/// it with `gp - f12_off` and 300.0 (`f12`, `f13`) and notify the algorithm (method 5).
fn chase_reset_for_rider(c: &mut Cpu, this: u32, id: u64, f12_off: u32) -> R<()> {
    if !rider_matches(c, this, id)? {
        return Ok(());
    }
    algorithm_reset_for_rider(c, this, id)?;
    let f12 = gp_float(c, -(f12_off as i32));
    c.f[12] = f12.0;
    c.f[13] = INIT_HEIGHT_300;
    gcall(c, CHASE_INIT_FROM_RIDER, [this])?;
    gvcall(c, this, ALGORITHM_VTABLE, SLOT_NOTIFY, &NO_ARGS)?;
    Ok(())
}

/// `void Default_2ChaseCameraAlgorithm_ResetForRider(this, id)` (0x176ce0): f12 `gp - 0x6138`.
pub fn default_2_chase_camera_reset_for_rider(c: &mut Cpu, this: u32, id: u64) -> R<()> {
    chase_reset_for_rider(c, this, id, 0x6138)
}

/// `void Default_3ChaseCameraAlgorithm_ResetForRider(this, id)` (0x176fe0): f12 `gp - 0x607c`.
pub fn default_3_chase_camera_reset_for_rider(c: &mut Cpu, this: u32, id: u64) -> R<()> {
    chase_reset_for_rider(c, this, id, 0x607c)
}

/// `void Default_4ChaseCameraAlgorithm_ResetForRider(this, id)` (0x1772e0): f12 `gp - 0x5fc0`.
pub fn default_4_chase_camera_reset_for_rider(c: &mut Cpu, this: u32, id: u64) -> R<()> {
    chase_reset_for_rider(c, this, id, 0x5fc0)
}

/// `void DirectionNeChaseCameraAlgorithm_ResetForRider(this, id)` (0x177588): f12 `gp - 0x5f38`.
pub fn direction_ne_chase_camera_reset_for_rider(c: &mut Cpu, this: u32, id: u64) -> R<()> {
    chase_reset_for_rider(c, this, id, 0x5f38)
}

// --- Spoke camera (GetFocusPoint, ComputeDesiredEye, Update, ResetForRider). --------------------

/// Four VU lanes (x, y, z, w).
type V4 = [VuF32; 4];

/// `Rider_getMotionState(rider)` (0x11fe98) and `ChaseCameraAlgorithm_GatherRiderState` (0x162568).
const RIDER_GET_MOTION_STATE: u32 = 0x0011_fe98;
const GATHER_RIDER_STATE: u32 = 0x0016_2568;
/// `D_004FF160`, the fixed offset vector the spoke camera adds (scaled) to its focus point.
const SPOKE_OFFSET_VECTOR: u32 = 0x004f_f160;
/// The motion state that makes `ComputeDesiredEye` take the target's direction and
/// `Update` square-root its blend weight.
const MOTION_STATE_SPECIAL: u64 = 5;
/// The spoke algorithm's fields: the focus point, the eye position and the last eye direction.
const SPOKE_EYE_DIRECTION: u32 = 0x390;
/// The rider camera target's slots (vtable byte offsets): `position(out)`, `velocity(out)`,
/// `defaultDirection(out)`, and the pointer-returning `direction()`.
const TARGET_SLOT_POSITION: u32 = 0x8;
const TARGET_SLOT_VELOCITY: u32 = 0x18;
const TARGET_SLOT_REST_DIRECTION: u32 = 0x20;
const TARGET_SLOT_DIRECTION: u32 = 0x50;
/// The rider's `position()` virtual slot (5): returns a pointer to its vec4.
const SLOT_RIDER_POSITION: u32 = 5;
/// The gathered rider state (`sCamInfo`) lent to `GatherRiderState`; its velocity is at `+0x20`.
const CAM_INFO_SIZE: u32 = 0x70;
const CAM_INFO_VELOCITY: u32 = 0x20;
/// `37.0f` and `30.0f` / `250.0f` (the focus and eye offsets' scales).
const SCALE_37: u32 = 0x4214_0000;
const SCALE_30: u32 = 0x41f0_0000;
const SCALE_250: u32 = 0x437a_0000;
/// `150.0f`: the eye/focus distance where `Update` starts blending.
const BLEND_START: u32 = 0x4316_0000;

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

/// A chase algorithm's vector field (bits) as lanes, and back.
fn lanes_of(a: [u32; 4]) -> V4 {
    a.map(VuF32)
}

fn bits_of(v: V4) -> [u32; 4] {
    v.map(|l| l.0)
}

fn wrq(c: &mut Cpu, a: u32, v: V4) {
    let q =
        (v[0].0 as u128) | (v[1].0 as u128) << 32 | (v[2].0 as u128) << 64 | (v[3].0 as u128) << 96;
    c.bus.write128(a, q);
}

/// `vadd.xyzw` / `vsub.xyzw`.
fn vadd(a: V4, b: V4) -> V4 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2], a[3] + b[3]]
}

fn vsub(a: V4, b: V4) -> V4 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2], a[3] - b[3]]
}

/// `vmulx.xyzw` / `vmulq.xyzw`: every lane times a scalar.
fn vscale(a: V4, s: VuF32) -> V4 {
    [a[0] * s, a[1] * s, a[2] * s, a[3] * s]
}

/// The four-lane dot product the old bodies build in `vf4.x`: `vmul`, then `adda.x` (lane x plus
/// lane y), `madda.x` and `madd.x` with `vf6.x = 1` (plus lane z, plus lane w).
fn vdot(a: V4, b: V4) -> VuF32 {
    let p = [a[0] * b[0], a[1] * b[1], a[2] * b[2], a[3] * b[3]];
    let acc = p[0] + p[1];
    let acc = VuF32::madd(acc, VuF32::ONE, p[2]);
    VuF32::madd(acc, VuF32::ONE, p[3])
}

/// `sqrt(dot(a, a))` through the VU's `sqrt` (Q).
fn vlength(a: V4) -> VuF32 {
    VuF32::sqrt(vdot(a, a))
}

/// The function and adjusted `this` of the target's vtable slot (`lh vt+slot`, `lw vt+slot+4`),
/// reloading the target from `this + 0x30` as the old bodies do before each call.
fn target_slot(c: &mut Cpu, me: u32, slot: u32) -> (u32, u32) {
    let obj = read_chase(c, me, |a| a.target);
    let vt = rd32(c, obj);
    let delta = lh_delta(c, vt.wrapping_add(slot));
    let f = rd32(c, vt.wrapping_add(slot + 4));
    (f, obj.wrapping_add(delta))
}

/// A hidden-return target method `fn(out, target + delta)` read back as a vec4. Real boundary:
/// the lent buffer is the ABI view of the virtual slot's out-parameter.
fn target_out_vec(c: &mut Cpu, me: u32, slot: u32) -> R<V4> {
    with_stack(c, 0x20, |c, buf| {
        let (f, this) = target_slot(c, me, slot);
        gcall(c, f, [buf, this])?;
        Ok(rdq(c, buf))
    })
}

/// A float literal at `gp + off`.
fn lit(c: &mut Cpu, off: i32) -> VuF32 {
    VuF32(gp_float(c, off).0)
}

/// The followed rider's motion state (the whole 64-bit `v0`).
fn rider_motion_state(c: &mut Cpu, this: u32) -> R<u64> {
    let target = read_chase(c, this, |a| a.target);
    let rider = rd32(c, target.wrapping_add(TARGET_OWNER));
    gcall(c, RIDER_GET_MOTION_STATE, [rider])?;
    Ok(c.g[V0][0])
}

/// `t4Vector SpokeChaseCameraAlgorithm_GetFocusPoint(this)` (0x177ef8): the rider's position
/// (slot 5, a pointer to its vec4) times `gp - 0x5e0c` plus the target's position (slot 1)
/// times `gp - 0x5e08`.
pub fn spoke_chase_camera_algorithm_get_focus_point_value(c: &mut Cpu, this: u32) -> R<V4> {
    let target = read_chase(c, this, |a| a.target);
    let owner = rd32(c, target.wrapping_add(TARGET_OWNER));
    let p = gvcall(
        c,
        owner.wrapping_add(RIDER_OBJECT),
        0,
        SLOT_RIDER_POSITION,
        &NO_ARGS,
    )?;
    let rider_position = c.peek_at(&[p], |c| rdq(c, p));
    let a = vscale(rider_position, lit(c, -0x5e0c));
    let position = target_out_vec(c, this, TARGET_SLOT_POSITION)?;
    let b = vscale(position, lit(c, -0x5e08));
    Ok(vadd(a, b))
}

/// `SpokeChaseCameraAlgorithm_GetFocusPoint(out, this)`: the value core stored to `out`;
/// returns `out`.
pub fn spoke_chase_camera_algorithm_get_focus_point(c: &mut Cpu, out: u32, this: u32) -> R<u32> {
    let v = spoke_chase_camera_algorithm_get_focus_point_value(c, this)?;
    wrq(c, out, v);
    Ok(out)
}

/// `t4Vector SpokeChaseCameraAlgorithm_ComputeDesiredEye(this, input)` (0x177fc0): the unit
/// direction (the target's direction in motion state 5, else `input`; the target's rest
/// direction when it is shorter than `gp - 0x5e04`), blended into the last eye direction
/// (`this + 0x390`, weights `gp - 0x5e00` / `gp - 0x5dfc`, renormalised unless shorter than
/// `gp - 0x5df8`, stored back), then the focus point plus `30 * D_004FF160` minus `250` times
/// that direction.
pub fn spoke_chase_camera_algorithm_compute_desired_eye_value(
    c: &mut Cpu,
    this: u32,
    input: V4,
) -> R<V4> {
    let motion = rider_motion_state(c, this)?;
    let mut dir = if motion == MOTION_STATE_SPECIAL {
        let (f, target) = target_slot(c, this, TARGET_SLOT_DIRECTION);
        let p = gcall(c, f, [target])?;
        c.peek_at(&[p], |c| rdq(c, p))
    } else {
        input
    };
    let len = vlength(dir);
    if FpuF32(len.0).lt(gp_float(c, -0x5e04)) {
        dir = target_out_vec(c, this, TARGET_SLOT_REST_DIRECTION)?;
    } else {
        dir = vscale(dir, VuF32::div(VuF32::ONE, len));
    }

    let last = rdq(c, this.wrapping_add(SPOKE_EYE_DIRECTION));
    let blended = vadd(vscale(last, lit(c, -0x5e00)), vscale(dir, lit(c, -0x5dfc)));
    let len = vlength(blended);
    let eye_dir = if FpuF32(len.0).lt(gp_float(c, -0x5df8)) {
        dir
    } else {
        vscale(blended, VuF32::div(VuF32::ONE, len))
    };
    wrq(c, this.wrapping_add(SPOKE_EYE_DIRECTION), eye_dir);

    let focus = spoke_chase_camera_algorithm_get_focus_point_value(c, this)?;
    let offset = rdq(c, SPOKE_OFFSET_VECTOR);
    let above = vadd(focus, vscale(offset, VuF32(SCALE_30)));
    Ok(vsub(above, vscale(eye_dir, VuF32(SCALE_250))))
}

/// `SpokeChaseCameraAlgorithm_ComputeDesiredEye(out, this, input)`: `input` is a pointer to a
/// vec4 (read here; the old body reads it only outside motion state 5, and both callers pass
/// a valid vec4). Stores the value core's result to `out`; returns `out`.
pub fn spoke_chase_camera_algorithm_compute_desired_eye(
    c: &mut Cpu,
    out: u32,
    this: u32,
    input: u32,
) -> R<u32> {
    let input = c.peek_at(&[input], |c| rdq(c, input));
    let v = spoke_chase_camera_algorithm_compute_desired_eye_value(c, this, input)?;
    wrq(c, out, v);
    Ok(out)
}

/// The focus point plus `37 * D_004FF160` (what `Update` and `ResetForRider` store at `+0x20`).
fn spoke_focus_target(c: &mut Cpu, this: u32) -> R<V4> {
    let focus = spoke_chase_camera_algorithm_get_focus_point_value(c, this)?;
    let offset = rdq(c, SPOKE_OFFSET_VECTOR);
    Ok(vadd(focus, vscale(offset, VuF32(SCALE_37))))
}

/// `void SpokeChaseCameraAlgorithm_Update(this)` (0x178208): gather the rider state (eight
/// tuning floats `gp - 0x5df4..-0x5dd8` in `f12..f19`), store `gp - 0x5dd4` at `this + 0`,
/// blend the eye (`+0x40`) towards the new desired eye by a weight that follows the focus/eye
/// distance (0 below 150, 1 above `gp - 0x5dd0`, linear in between over `gp - 0x5dcc`; times
/// `gp - 0x5dc8`, square-rooted in motion state 5), and move the focus (`+0x20`).
///
/// Tick rate: the kept share is raised to the power 60 / rate, so the eye keeps as much per
/// 1/60 s as at 60 Hz.
pub fn spoke_chase_camera_algorithm_update(c: &mut Cpu, this: u32) -> R<()> {
    // The lent `sCamInfo` of the typed `GatherRiderState`; its velocity is read back as the
    // eye input.
    with_stack(c, CAM_INFO_SIZE, |c, info| {
        let tuning = [
            (12usize, -0x5df4i32),
            (13, -0x5df0),
            (14, -0x5dec),
            (15, -0x5de8),
            (16, -0x5de4),
            (17, -0x5de0),
            (18, -0x5ddc),
            (19, -0x5dd8),
        ];
        for (reg, off) in tuning {
            let v = gp_float(c, off);
            c.f[reg] = v.0;
        }
        gcall(c, GATHER_RIDER_STATE, [this, info])?;

        let rate = gp_float(c, -0x5dd4);
        with_chase(c, this, |a| a.fov = rate.0);

        let (focus, eye) = read_chase(c, this, |a| (lanes_of(a.target_pos), lanes_of(a.position)));
        let distance = FpuF32(vlength(vsub(focus, eye)).0);
        let start = FpuF32(BLEND_START);
        let weight = if !start.le(distance) {
            FpuF32::ZERO
        } else if !distance.le(gp_float(c, -0x5dd0)) {
            FpuF32::ONE
        } else {
            (distance - start).div(gp_float(c, -0x5dcc))
        };
        let mut keep = (FpuF32::ONE - weight) * gp_float(c, -0x5dc8);
        if rider_motion_state(c, this)? == MOTION_STATE_SPECIAL {
            keep = keep.sqrt();
        }
        // Tick rate: the share is kept per 1/60 second (exact at 60).
        let hz = tick::rate(c);
        if hz != 60 {
            keep = FpuF32::from_f32(keep.to_f32().powf(60.0 / hz as f32));
        }

        let held = vscale(read_chase(c, this, |a| lanes_of(a.position)), VuF32(keep.0));
        let velocity = rdq(c, info.wrapping_add(CAM_INFO_VELOCITY));
        let desired = spoke_chase_camera_algorithm_compute_desired_eye_value(c, this, velocity)?;
        let take = FpuF32::ONE - keep;
        let eye = bits_of(vadd(held, vscale(desired, VuF32(take.0))));
        with_chase(c, this, |a| a.position = eye);

        let focus = spoke_focus_target(c, this)?;
        with_chase(c, this, |a| a.target_pos = bits_of(focus));
        Ok(())
    })
}

/// `void SpokeChaseCameraAlgorithm_ResetForRider(this, id)` (0x1783e0): when the followed rider
/// is `id` (the 64-bit compare), take the target's rest direction as the eye direction, the
/// desired eye from the target's velocity, the focus point, reset the chase algorithm and
/// initialise it with `gp - 0x5dc4` and 300.0, and notify (method 5).
pub fn spoke_chase_camera_algorithm_reset_for_rider(c: &mut Cpu, this: u32, id: u64) -> R<()> {
    if !rider_matches(c, this, id)? {
        return Ok(());
    }
    let rest = target_out_vec(c, this, TARGET_SLOT_REST_DIRECTION)?;
    wrq(c, this.wrapping_add(SPOKE_EYE_DIRECTION), rest);
    let velocity = target_out_vec(c, this, TARGET_SLOT_VELOCITY)?;
    let eye = spoke_chase_camera_algorithm_compute_desired_eye_value(c, this, velocity)?;
    with_chase(c, this, |a| a.position = bits_of(eye));
    let focus = spoke_focus_target(c, this)?;
    with_chase(c, this, |a| a.target_pos = bits_of(focus));
    algorithm_reset_for_rider(c, this, id)?;
    let f12 = gp_float(c, -0x5dc4);
    c.f[12] = f12.0;
    c.f[13] = INIT_HEIGHT_300;
    gcall(c, CHASE_INIT_FROM_RIDER, [this])?;
    gvcall(c, this, ALGORITHM_VTABLE, SLOT_NOTIFY, &NO_ARGS)?;
    Ok(())
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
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

fn a_script_camera_algo_get_look_at(c: &mut Cpu) {
    let r = script_camera_algo_get_look_at(c, arg(c, 0), arg(c, 1));
    set_ret(c, r);
    ret(c);
}

fn a_algorithmic_script_camera_algo_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = algorithmic_script_camera_algo_dtor(c, arg(c, 0), arg(c, 1));
    done_void(c, ra, r);
}

fn a_camera_point_bound_obj_clamp_point(c: &mut Cpu) {
    camera_point_bound_obj_clamp_point(c, arg(c, 0), arg(c, 1));
    ret(c);
}

fn a_camera_trigger_array_45c1d0_v01(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = camera_trigger_array_45c1d0_v01(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_camera_trigger_array_45c1b8_v01(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = camera_trigger_array_45c1b8_v01(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_camera_trigger_man_collect_octree_node_triggers(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = camera_trigger_man_collect_octree_node_triggers(c, arg(c, 0), arg(c, 1));
    done_void(c, ra, r);
}

fn a_default_2_chase_camera_algorithm_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = default_2_chase_camera_algorithm_ctor(c, arg(c, 0));
    done(c, ra, r);
}

fn a_default_3_chase_camera_algorithm_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = default_3_chase_camera_algorithm_ctor(c, arg(c, 0));
    done(c, ra, r);
}

fn a_default_4_chase_camera_algorithm_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = default_4_chase_camera_algorithm_ctor(c, arg(c, 0));
    done(c, ra, r);
}

fn a_direction_ne_chase_camera_algorithm_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = direction_ne_chase_camera_algorithm_ctor(c, arg(c, 0), arg(c, 1));
    done(c, ra, r);
}

fn a_spoke_chase_camera_algorithm_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = spoke_chase_camera_algorithm_ctor(c, arg(c, 0));
    done(c, ra, r);
}

fn a_spoke_chase_camera_algorithm_get_focus_point(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = spoke_chase_camera_algorithm_get_focus_point(c, arg(c, 0), arg(c, 1));
    done(c, ra, r);
}

fn a_spoke_chase_camera_algorithm_compute_desired_eye(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = spoke_chase_camera_algorithm_compute_desired_eye(c, arg(c, 0), arg(c, 1), arg(c, 2));
    done(c, ra, r);
}

fn a_spoke_chase_camera_algorithm_update(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = spoke_chase_camera_algorithm_update(c, arg(c, 0));
    done_void(c, ra, r);
}

macro_rules! float_getter_adapter {
    ($name:ident, $f:ident) => {
        fn $name(c: &mut Cpu) {
            let v = $f(c);
            set_fret(c, v);
            ret(c);
        }
    };
}

macro_rules! tuning_adapter {
    ($name:ident, $f:ident) => {
        fn $name(c: &mut Cpu) {
            $f(c, arg(c, 1));
            ret(c);
        }
    };
}

macro_rules! reset_adapter {
    ($name:ident, $f:ident) => {
        fn $name(c: &mut Cpu) {
            let ra = c.g[RA][0];
            let r = $f(c, arg(c, 0), arg64(c, 1));
            done_void(c, ra, r);
        }
    };
}

float_getter_adapter!(
    a_default_2_chase_camera_algorithm_get_eye_drop,
    default_2_chase_camera_algorithm_get_eye_drop
);
float_getter_adapter!(
    a_default_3_chase_camera_algorithm_get_eye_drop,
    default_3_chase_camera_algorithm_get_eye_drop
);
float_getter_adapter!(
    a_default_4_chase_camera_algorithm_get_eye_drop,
    default_4_chase_camera_algorithm_get_eye_drop
);
float_getter_adapter!(
    a_spoke_chase_camera_algorithm_get_eye_drop,
    spoke_chase_camera_algorithm_get_eye_drop
);

tuning_adapter!(
    a_default_2_chase_camera_algorithm_get_tuning,
    default_2_chase_camera_algorithm_get_tuning
);
tuning_adapter!(
    a_default_3_chase_camera_algorithm_get_tuning,
    default_3_chase_camera_algorithm_get_tuning
);
tuning_adapter!(
    a_default_4_chase_camera_algorithm_get_tuning,
    default_4_chase_camera_algorithm_get_tuning
);
tuning_adapter!(
    a_direction_ne_chase_camera_algorithm_get_tuning,
    direction_ne_chase_camera_algorithm_get_tuning
);
tuning_adapter!(
    a_spoke_chase_camera_get_tuning,
    spoke_chase_camera_get_tuning
);

reset_adapter!(
    a_default_2_chase_camera_reset_for_rider,
    default_2_chase_camera_reset_for_rider
);
reset_adapter!(
    a_default_3_chase_camera_reset_for_rider,
    default_3_chase_camera_reset_for_rider
);
reset_adapter!(
    a_default_4_chase_camera_reset_for_rider,
    default_4_chase_camera_reset_for_rider
);
reset_adapter!(
    a_direction_ne_chase_camera_reset_for_rider,
    direction_ne_chase_camera_reset_for_rider
);
reset_adapter!(
    a_spoke_chase_camera_reset_for_rider,
    spoke_chase_camera_algorithm_reset_for_rider
);

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0017_6358,
        a_script_camera_algo_get_look_at,
        "ScriptCameraAlgo_GetLookAt",
    ),
    (
        0x0017_63f8,
        a_algorithmic_script_camera_algo_dtor,
        "AlgorithmicScriptCameraAlgo_dtor",
    ),
    (
        0x0017_6808,
        a_camera_point_bound_obj_clamp_point,
        "CameraPointBoundObj_ClampPoint",
    ),
    (
        0x0017_6840,
        a_camera_trigger_array_45c1d0_v01,
        "CameraTriggerArray_45c1d0_v01",
    ),
    (
        0x0017_6868,
        a_camera_trigger_array_45c1b8_v01,
        "CameraTriggerArray_45c1b8_v01",
    ),
    (
        0x0017_6890,
        a_camera_trigger_man_collect_octree_node_triggers,
        "CameraTriggerMan_CollectOctreeNodeTriggers",
    ),
    (
        0x0017_6a68,
        a_default_2_chase_camera_algorithm_ctor,
        "Default_2ChaseCameraAlgorithm_ctor",
    ),
    (
        0x0017_6ad0,
        a_default_2_chase_camera_algorithm_get_eye_drop,
        "Default_2ChaseCameraAlgorithm_GetEyeDrop",
    ),
    (
        0x0017_6ae0,
        a_default_2_chase_camera_algorithm_get_tuning,
        "Default_2ChaseCameraAlgorithm_GetTuning",
    ),
    (
        0x0017_6ce0,
        a_default_2_chase_camera_reset_for_rider,
        "Default_2ChaseCameraAlgorithm_ResetForRider",
    ),
    (
        0x0017_6d68,
        a_default_3_chase_camera_algorithm_ctor,
        "Default_3ChaseCameraAlgorithm_ctor",
    ),
    (
        0x0017_6dd0,
        a_default_3_chase_camera_algorithm_get_eye_drop,
        "Default_3ChaseCameraAlgorithm_GetEyeDrop",
    ),
    (
        0x0017_6de0,
        a_default_3_chase_camera_algorithm_get_tuning,
        "Default_3ChaseCameraAlgorithm_GetTuning",
    ),
    (
        0x0017_6fe0,
        a_default_3_chase_camera_reset_for_rider,
        "Default_3ChaseCameraAlgorithm_ResetForRider",
    ),
    (
        0x0017_7068,
        a_default_4_chase_camera_algorithm_ctor,
        "Default_4ChaseCameraAlgorithm_ctor",
    ),
    (
        0x0017_70d0,
        a_default_4_chase_camera_algorithm_get_eye_drop,
        "Default_4ChaseCameraAlgorithm_GetEyeDrop",
    ),
    (
        0x0017_70e0,
        a_default_4_chase_camera_algorithm_get_tuning,
        "Default_4ChaseCameraAlgorithm_GetTuning",
    ),
    (
        0x0017_72e0,
        a_default_4_chase_camera_reset_for_rider,
        "Default_4ChaseCameraAlgorithm_ResetForRider",
    ),
    (
        0x0017_74c0,
        a_direction_ne_chase_camera_algorithm_ctor,
        "DirectionNeChaseCameraAlgorithm_ctor",
    ),
    (
        0x0017_7558,
        a_direction_ne_chase_camera_algorithm_get_tuning,
        "DirectionNeChaseCameraAlgorithm_GetTuning",
    ),
    (
        0x0017_7588,
        a_direction_ne_chase_camera_reset_for_rider,
        "DirectionNeChaseCameraAlgorithm_ResetForRider",
    ),
    (
        0x0017_7e50,
        a_spoke_chase_camera_algorithm_ctor,
        "SpokeChaseCameraAlgorithm_ctor",
    ),
    (
        0x0017_7eb8,
        a_spoke_chase_camera_algorithm_get_eye_drop,
        "SpokeChaseCameraAlgorithm_GetEyeDrop",
    ),
    (
        0x0017_7ec8,
        a_spoke_chase_camera_get_tuning,
        "SpokeChaseCameraAlgorithm_GetTuning",
    ),
    (
        0x0017_7ef8,
        a_spoke_chase_camera_algorithm_get_focus_point,
        "SpokeChaseCameraAlgorithm_GetFocusPoint",
    ),
    (
        0x0017_7fc0,
        a_spoke_chase_camera_algorithm_compute_desired_eye,
        "SpokeChaseCameraAlgorithm_ComputeDesiredEye",
    ),
    (
        0x0017_8208,
        a_spoke_chase_camera_algorithm_update,
        "SpokeChaseCameraAlgorithm_Update",
    ),
    (
        0x0017_83e0,
        a_spoke_chase_camera_reset_for_rider,
        "SpokeChaseCameraAlgorithm_ResetForRider",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use ssx3_game_base::difftest::Portable as _;
    const ALGORITHM_TARGET: u32 = 0x30;
    const SPOKE_FOCUS: u32 = 0x20;
    const SPOKE_EYE: u32 = 0x40;
    use crate::difftest::fakes::{self, Map, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};

    const SEEDS: u32 = 64;
    /// This module's gate word and magic (`target/gate/native/n32/gates.tsv` row
    /// `cameratriggerfactory_4`).
    const GATE: u32 = DATA + 0x4780;
    const MAGIC: u32 = 0x5e32_0009;
    /// Private fixture range: `DATA + 0x174_0000 .. DATA + 0x178_0000`.
    const FIX: u32 = DATA + 0x174_0000;
    const RESULT: u32 = FIX + 0x3_0000;
    const RESF: u32 = FIX + 0x3_0008;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    fn put16(c: &mut Cpu, a: u32, v: i16) {
        c.bus.write16(a, v as u16);
    }

    fn gp_at(off: i32) -> u32 {
        GAME_GP.wrapping_add(off as u32)
    }

    fn pick(r: &mut Rng, of: &[u32]) -> u32 {
        of[r.next_u32() as usize % of.len()]
    }

    fn rf(r: &mut Rng) -> u32 {
        if r.next_u32() % 5 == 0 {
            r.edge_f32()
        } else {
            pick(
                r,
                &[
                    0,
                    0x3f80_0000,
                    0xbf80_0000,
                    0x3f49_0fdb,
                    0x42c8_0000,
                    0x4396_0000,
                    0x3e4c_cccd,
                    0x7f80_0000,
                    0x8000_0000,
                ],
            )
        }
    }

    fn args(c: &mut Cpu, a: &[u32]) {
        for (i, v) in a.iter().enumerate() {
            c.g[[A0, A1, A2, A3, T0, T1, T2, T3][i]][0] = sx(*v);
        }
    }

    fn store_v0(c: &mut Cpu, f: fn(&mut Cpu)) {
        f(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn store_f0(c: &mut Cpu, f: fn(&mut Cpu)) {
        f(c);
        let v0 = c.g[V0][0];
        let f0 = c.f[0];
        c.bus.write64(RESULT, v0);
        c.bus.write32(RESF, f0);
    }

    macro_rules! v0_pair {
        ($old:ident, $new:ident, $old_fn:expr, $new_fn:expr) => {
            fn $old(c: &mut Cpu) {
                store_v0(c, $old_fn);
            }
            fn $new(c: &mut Cpu) {
                store_v0(c, $new_fn);
            }
        };
    }

    macro_rules! f0_pair {
        ($old:ident, $new:ident, $old_fn:expr, $new_fn:expr) => {
            fn $old(c: &mut Cpu) {
                store_f0(c, $old_fn);
            }
            fn $new(c: &mut Cpu) {
                store_f0(c, $new_fn);
            }
        };
    }

    /// Boundary run with the default kernel map.
    fn run(
        old: fn(&mut Cpu),
        typed: fn(&mut Cpu),
        entry: u32,
        seeds: u32,
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        fakes::boundary_mapped(
            old,
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
                c.pc = entry;
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// Boundary run with a custom map.
    fn run_map(
        old: fn(&mut Cpu),
        typed: fn(&mut Cpu),
        entry: u32,
        seeds: u32,
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
        map: fakes::MapFn,
    ) {
        fakes::boundary_mapped(
            old,
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
                c.pc = entry;
                fix(c, &mut r, seed);
            },
            map,
            &[],
        );
    }

    // --- Fixture addresses. ---------------------------------------------------------------------

    const LOOK_SRC: u32 = FIX + 0x200;
    const LOOK_OUT: u32 = FIX + 0x100;
    const OBJ: u32 = FIX + 0x100;
    const OUT: u32 = FIX + 0x200;
    const VEC: u32 = FIX + 0x300;
    const ARR_PTR: u32 = FIX + 0x400;
    const RESET_TARGET: u32 = FIX + 0x500;
    const RESET_OWNER: u32 = FIX + 0x600;
    const RESET_RIDER_VT: u32 = FIX + 0x1000;
    const RESET_SELF_VT: u32 = FIX + 0x1100;
    const RESET_ANS64: u32 = FIX + 0x1200;
    const RESET_LOG: u32 = FIX + 0x1300;
    const RESET_GETTER: u32 = fakes::FAKE;
    const RESET_NOTIFY: u32 = fakes::FAKE + 0x10;

    // The octree collector's fixture.
    const COLLECT_ROOT: u32 = FIX + 0x1000;
    const COLLECT_NODE1: u32 = FIX + 0x1040;
    const COLLECT_LEAVES: u32 = FIX + 0x1080;
    const COLLECT_MUT: u32 = FIX + 0x1300;
    const COLLECT_ENTRIES: u32 = FIX + 0x2000;
    const COLLECT_TRIGGERS: u32 = FIX + 0x3000;
    const COLLECT_VOLUMES: u32 = FIX + 0x3800;
    const COLLECT_VTABLES: u32 = FIX + 0x4000;
    const COLLECT_CTX: u32 = FIX + 0x5000;
    const COLLECT_ACTIVE_LIST: u32 = FIX + 0x5040;
    const COLLECT_OWNER: u32 = FIX + 0x5100;
    const COLLECT_ACTIVE_NODE: u32 = FIX + 0x5300;
    const COLLECT_RIDER_POS: u32 = FIX + 0x5400;
    const COLLECT_RIDER_VT: u32 = FIX + 0x6000;
    const COLLECT_GET_POSITION: u32 = fakes::FAKE;
    const COLLECT_CONTAINS: u32 = fakes::FAKE + 0x10;
    const COLLECT_T_REJECT: u32 = COLLECT_TRIGGERS;
    const COLLECT_T_HIT: u32 = COLLECT_TRIGGERS + 0x40;
    const COLLECT_T_MISS_ROOT: u32 = COLLECT_TRIGGERS + 0x80;
    const COLLECT_T_MISS_MUT: u32 = COLLECT_TRIGGERS + 0xc0;
    const MUTATE_ADDR: u32 = COLLECT_ROOT + 4;
    const MUTATE_VAL: u32 = COLLECT_MUT;
    const PATTERNS: [u32; 5] = [0xFF, 0x0F, 0xF0, 0xAA, 0x55];

    // --- Fake callees gated on this module's gate word. -----------------------------------------

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_delete(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_delete),
                ssx3_ee::s10::f_00317e50__generated,
            );
        }
        answer(c, 0);
    }

    fn fake_chase_ctor(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_chase_ctor),
                ssx3_ee::s01::f_00162318__generated,
            );
        }
        answer(c, 0);
    }

    fn fake_reset_for_rider(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_reset_for_rider),
                ssx3_ee::s02::f_00166c60__generated,
            );
        }
        c.bus.write64(RESET_LOG, c.g[A1][0]);
        answer(c, 0);
    }

    fn fake_init_from_rider(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_init_from_rider),
                ssx3_ee::s02::f_00166550__generated,
            );
        }
        answer(c, 0);
    }

    fn fake_find(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_find), ssx3_ee::s02::f_0016c6b0__generated);
        }
        let trigger = c.g[A1][0] as u32;
        let ans = c.bus.read32(trigger.wrapping_add(0x10));
        answer(c, ans);
    }

    fn fake_add(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_add), ssx3_ee::s02::f_0016c718__generated);
        }
        let trigger = c.g[A1][0] as u32;
        if c.bus.read32(trigger.wrapping_add(0x14)) != 0 {
            c.bus.write32(MUTATE_ADDR, MUTATE_VAL);
        }
        answer(c, 0);
    }

    /// `GatherRiderState`: the info block's velocity (`+0x20`) from the fixture; the real
    /// body is covered by its own test.
    fn fake_gather(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_gather),
                ssx3_ee::s01::f_00162568__generated,
            );
        }
        let info = c.g[A1][0] as u32;
        let q = c.bus.read128(S_INFO_VEL);
        c.bus.write128(info.wrapping_add(0x20), q);
        answer(c, 0);
    }

    /// `Rider_getMotionState`: the fixture's 64-bit answer.
    fn fake_motion_state(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_motion_state),
                ssx3_ee::s00::f_0011fe98__generated,
            );
        }
        c.g[V0][0] = c.bus.read64(S_MODE);
        c.pc = c.g[RA][0] as u32;
    }

    fn arm(c: &mut Cpu) {
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s01::OVERRIDE_00162568),
            fake_gather,
            prev_cell(fake_gather),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s00::OVERRIDE_0011FE98),
            fake_motion_state,
            prev_cell(fake_motion_state),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E50),
            fake_delete,
            prev_cell(fake_delete),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s01::OVERRIDE_00162318),
            fake_chase_ctor,
            prev_cell(fake_chase_ctor),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s02::OVERRIDE_00166C60),
            fake_reset_for_rider,
            prev_cell(fake_reset_for_rider),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s02::OVERRIDE_00166550),
            fake_init_from_rider,
            prev_cell(fake_init_from_rider),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s02::OVERRIDE_0016C6B0),
            fake_find,
            prev_cell(fake_find),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s02::OVERRIDE_0016C718),
            fake_add,
            prev_cell(fake_add),
        );
        c.bus.write32(GATE, MAGIC);
    }

    // --- Wrappers. -----------------------------------------------------------------------------

    v0_pair!(
        old_look_at,
        new_look_at,
        ssx3_ee::s02::f_00176358__generated,
        a_script_camera_algo_get_look_at
    );
    v0_pair!(
        old_dtor,
        new_dtor,
        ssx3_ee::s02::f_001763f8__generated,
        a_algorithmic_script_camera_algo_dtor
    );
    v0_pair!(
        old_clamp,
        new_clamp,
        ssx3_ee::s02::f_00176808__generated,
        a_camera_point_bound_obj_clamp_point
    );
    v0_pair!(
        old_arr_45c1d0,
        new_arr_45c1d0,
        ssx3_ee::s02::f_00176840__generated,
        a_camera_trigger_array_45c1d0_v01
    );
    v0_pair!(
        old_arr_45c1b8,
        new_arr_45c1b8,
        ssx3_ee::s02::f_00176868__generated,
        a_camera_trigger_array_45c1b8_v01
    );
    v0_pair!(
        old_collect,
        new_collect,
        ssx3_ee::s02::f_00176890__generated,
        a_camera_trigger_man_collect_octree_node_triggers
    );

    v0_pair!(
        old_d2_ctor,
        new_d2_ctor,
        ssx3_ee::s02::f_00176a68__generated,
        a_default_2_chase_camera_algorithm_ctor
    );
    f0_pair!(
        old_d2_drop,
        new_d2_drop,
        ssx3_ee::s02::f_00176ad0__generated,
        a_default_2_chase_camera_algorithm_get_eye_drop
    );
    v0_pair!(
        old_d2_tuning,
        new_d2_tuning,
        ssx3_ee::s02::f_00176ae0__generated,
        a_default_2_chase_camera_algorithm_get_tuning
    );
    v0_pair!(
        old_d2_reset,
        new_d2_reset,
        ssx3_ee::s02::f_00176ce0__generated,
        a_default_2_chase_camera_reset_for_rider
    );

    v0_pair!(
        old_d3_ctor,
        new_d3_ctor,
        ssx3_ee::s02::f_00176d68__generated,
        a_default_3_chase_camera_algorithm_ctor
    );
    f0_pair!(
        old_d3_drop,
        new_d3_drop,
        ssx3_ee::s02::f_00176dd0__generated,
        a_default_3_chase_camera_algorithm_get_eye_drop
    );
    v0_pair!(
        old_d3_tuning,
        new_d3_tuning,
        ssx3_ee::s02::f_00176de0__generated,
        a_default_3_chase_camera_algorithm_get_tuning
    );
    v0_pair!(
        old_d3_reset,
        new_d3_reset,
        ssx3_ee::s02::f_00176fe0__generated,
        a_default_3_chase_camera_reset_for_rider
    );

    v0_pair!(
        old_d4_ctor,
        new_d4_ctor,
        ssx3_ee::s02::f_00177068__generated,
        a_default_4_chase_camera_algorithm_ctor
    );
    f0_pair!(
        old_d4_drop,
        new_d4_drop,
        ssx3_ee::s02::f_001770d0__generated,
        a_default_4_chase_camera_algorithm_get_eye_drop
    );
    v0_pair!(
        old_d4_tuning,
        new_d4_tuning,
        ssx3_ee::s02::f_001770e0__generated,
        a_default_4_chase_camera_algorithm_get_tuning
    );
    v0_pair!(
        old_d4_reset,
        new_d4_reset,
        ssx3_ee::s02::f_001772e0__generated,
        a_default_4_chase_camera_reset_for_rider
    );

    v0_pair!(
        old_dir_ctor,
        new_dir_ctor,
        ssx3_ee::s02::f_001774c0__generated,
        a_direction_ne_chase_camera_algorithm_ctor
    );
    v0_pair!(
        old_dir_tuning,
        new_dir_tuning,
        ssx3_ee::s02::f_00177558__generated,
        a_direction_ne_chase_camera_algorithm_get_tuning
    );
    v0_pair!(
        old_dir_reset,
        new_dir_reset,
        ssx3_ee::s02::f_00177588__generated,
        a_direction_ne_chase_camera_reset_for_rider
    );

    v0_pair!(
        old_spoke_ctor,
        new_spoke_ctor,
        ssx3_ee::s02::f_00177e50__generated,
        a_spoke_chase_camera_algorithm_ctor
    );
    f0_pair!(
        old_spoke_drop,
        new_spoke_drop,
        ssx3_ee::s02::f_00177eb8__generated,
        a_spoke_chase_camera_algorithm_get_eye_drop
    );
    v0_pair!(
        old_spoke_tuning,
        new_spoke_tuning,
        ssx3_ee::s02::f_00177ec8__generated,
        a_spoke_chase_camera_get_tuning
    );

    v0_pair!(
        old_spoke_focus,
        new_spoke_focus,
        ssx3_ee::s02::f_00177ef8__generated,
        a_spoke_chase_camera_algorithm_get_focus_point
    );
    v0_pair!(
        old_spoke_eye,
        new_spoke_eye,
        ssx3_ee::s02::f_00177fc0__generated,
        a_spoke_chase_camera_algorithm_compute_desired_eye
    );
    v0_pair!(
        old_spoke_reset,
        new_spoke_reset,
        ssx3_ee::s02::f_001783e0__generated,
        a_spoke_chase_camera_reset_for_rider
    );
    // `Update` is void: its `v0` is a leftover (the old body's last constant), not compared.
    fn old_spoke_update(c: &mut Cpu) {
        ssx3_ee::s02::f_00178208__generated(c);
    }
    fn new_spoke_update(c: &mut Cpu) {
        a_spoke_chase_camera_algorithm_update(c);
    }

    // --- Simple leaf and call tests. -----------------------------------------------------------

    /// Straight-line quad copy and return `out`; aligned out/src and an overlapping out.
    #[test]
    fn script_camera_algo_get_look_at_boundary() {
        run(
            old_look_at,
            new_look_at,
            0x0017_6358,
            SEEDS,
            &|c, r, seed| {
                let src = LOOK_SRC;
                let out = if seed % 5 == 0 { src } else { LOOK_OUT };
                fill(c, r, LOOK_SRC, 0x80 / 4);
                fill(c, r, LOOK_OUT, 0x40 / 4);
                args(c, &[out, src]);
            },
        );
    }

    /// Vtable install always; delete call with `flags & 1` (0 and nonzero flags), and the
    /// vtable constant left in `v0` on the no-delete path.
    #[test]
    fn algorithmic_script_camera_algo_dtor_boundary() {
        run(old_dtor, new_dtor, 0x0017_63f8, SEEDS, &|c, r, _| {
            arm(c);
            fill(c, r, OBJ, 0x40 / 4);
            let flags = pick(r, &[0, 1, 2, 3, 0xffff_ffff, 0x1234_5679]);
            args(c, &[OBJ, flags]);
        });
    }

    /// Straight-line clamp: distinct and overlapping in/out pointers; all three inputs read
    /// before the writes.
    #[test]
    fn camera_point_bound_obj_clamp_point_boundary() {
        run(old_clamp, new_clamp, 0x0017_6808, SEEDS, &|c, r, seed| {
            fill(c, r, VEC, 0x20 / 4);
            fill(c, r, OUT, 0x20 / 4);
            let (v, out) = match seed % 5 {
                0 => (OUT, OUT),
                1 => (VEC, VEC),
                _ => (VEC, OUT),
            };
            args(c, &[v, out]);
        });
    }

    /// Array member null (no call) and non-null (delete call) for the first array destructor.
    #[test]
    fn camera_trigger_array_45c1d0_v01_boundary() {
        run(
            old_arr_45c1d0,
            new_arr_45c1d0,
            0x0017_6840,
            SEEDS,
            &|c, r, seed| {
                arm(c);
                fill(c, r, OBJ, 0x40 / 4);
                put32(c, OBJ + 8, if seed % 3 == 0 { 0 } else { ARR_PTR });
                args(c, &[OBJ]);
            },
        );
    }

    /// Array member null and non-null for the second array destructor.
    #[test]
    fn camera_trigger_array_45c1b8_v01_boundary() {
        run(
            old_arr_45c1b8,
            new_arr_45c1b8,
            0x0017_6868,
            SEEDS,
            &|c, r, seed| {
                arm(c);
                fill(c, r, OBJ, 0x40 / 4);
                put32(c, OBJ + 8, if seed % 3 == 0 { 0 } else { ARR_PTR });
                args(c, &[OBJ]);
            },
        );
    }

    /// Branches: null list; non-camera entry kinds; rejecting volume; accepting volume with
    /// active-list Find hit (flag set) and miss (Add); all eight root child links; recursive
    /// depth 0/1/2; child pointers re-read after the preceding subtree (the mutating Add writes
    /// root+4 during NODE1's subtree); rider/volume vtable deltas zero/positive/negative.
    #[test]
    fn camera_trigger_man_collect_octree_node_triggers_boundary() {
        run_map(
            old_collect,
            new_collect,
            0x0017_6890,
            SEEDS,
            &|c, r, seed| {
                arm(c);
                let deltas: [i16; 4] = [0, 0x10, -0x10, 0x20];
                for (i, &trig) in [
                    COLLECT_T_REJECT,
                    COLLECT_T_HIT,
                    COLLECT_T_MISS_ROOT,
                    COLLECT_T_MISS_MUT,
                ]
                .iter()
                .enumerate()
                {
                    let vol = COLLECT_VOLUMES + 0x80 * i as u32;
                    let vt = COLLECT_VTABLES + 0x40 * i as u32;
                    let delta = deltas[(seed as usize + i) % deltas.len()];
                    put32(c, trig + TRIGGER_VOLUME, vol);
                    let find_ans = if i == 1 { COLLECT_ACTIVE_NODE } else { 0 };
                    put32(c, trig + 0x10, find_ans);
                    let mutate = if i == 3 && seed % 2 == 0 { 1 } else { 0 };
                    put32(c, trig + 0x14, mutate);
                    put32(c, vol + VOLUME_VTABLE, vt);
                    put16(c, vt.wrapping_add(VT_VOLUME_CONTAINS), delta);
                    put32(c, vt + VT_VOLUME_CONTAINS + 4, COLLECT_CONTAINS);
                    let vol_this = vol.wrapping_add(delta as u32);
                    put32(c, vol_this + 0x30, if i == 0 { 0 } else { 1 });
                }
                put32(c, COLLECT_CTX, COLLECT_ACTIVE_LIST);
                put32(c, COLLECT_CTX + CTX_OWNER, COLLECT_OWNER);
                put32(c, COLLECT_OWNER + RIDER_OBJECT, COLLECT_RIDER_VT);
                let rider_delta: i16 = [0, 0x10, -0x10][(seed as usize) % 3];
                put16(
                    c,
                    COLLECT_RIDER_VT.wrapping_add(VT_RIDER_POSITION),
                    rider_delta,
                );
                put32(
                    c,
                    COLLECT_RIDER_VT + VT_RIDER_POSITION + 4,
                    COLLECT_GET_POSITION,
                );
                fill(c, r, COLLECT_RIDER_POS, 0x10 / 4);
                put32(c, COLLECT_ACTIVE_NODE + ACTIVE_NODE_FLAG, r.next_u32());

                let zero_node = |c: &mut Cpu, at: u32| {
                    for i in 0..11u32 {
                        put32(c, at + 4 * i, 0);
                    }
                };
                zero_node(c, COLLECT_ROOT);
                zero_node(c, COLLECT_NODE1);
                for i in 0..8u32 {
                    zero_node(c, COLLECT_LEAVES + 0x40 * i);
                }
                zero_node(c, COLLECT_MUT);

                let e_root = COLLECT_ENTRIES;
                put32(c, e_root, e_root + 0x10);
                put32(c, e_root + 4, 0);
                put32(c, e_root + 8, 3);
                put32(c, e_root + 0xc, COLLECT_T_REJECT);
                for (j, &trig) in [COLLECT_T_REJECT, COLLECT_T_HIT, COLLECT_T_MISS_ROOT]
                    .iter()
                    .enumerate()
                {
                    let at = e_root + 0x10 + 0x10 * j as u32;
                    let next = if j == 2 { 0 } else { at + 0x10 };
                    put32(c, at, next);
                    put32(c, at + 4, 0);
                    put32(c, at + 8, 4);
                    put32(c, at + 0xc, trig);
                }
                put32(c, COLLECT_ROOT + NODE_LIST, e_root);
                put32(c, COLLECT_ROOT + NODE_CHILDREN, COLLECT_NODE1);
                let pattern = PATTERNS[(seed as usize / 2) % PATTERNS.len()];
                for i in 1..8u32 {
                    let child = if (pattern >> i) & 1 != 0 {
                        COLLECT_LEAVES + 0x40 * i
                    } else {
                        0
                    };
                    put32(c, COLLECT_ROOT + 4 * i, child);
                }
                let e_n1 = COLLECT_ENTRIES + 0x40;
                put32(c, e_n1, 0);
                put32(c, e_n1 + 4, 0);
                put32(c, e_n1 + 8, 4);
                put32(c, e_n1 + 0xc, COLLECT_T_MISS_MUT);
                put32(c, COLLECT_NODE1 + NODE_LIST, e_n1);
                put32(c, COLLECT_NODE1 + 4 * 0, COLLECT_LEAVES);
                put32(c, COLLECT_NODE1 + 4 * 2, COLLECT_LEAVES + 0x80);
                let e_leaf = COLLECT_ENTRIES + 0x50;
                for i in 0..8u32 {
                    let node = COLLECT_LEAVES + 0x40 * i;
                    let kind = i % 3;
                    if kind != 0 {
                        let e = e_leaf + 0x10 * i;
                        put32(c, e, 0);
                        put32(c, e + 4, 0);
                        put32(c, e + 8, 4);
                        put32(
                            c,
                            e + 0xc,
                            if kind == 1 {
                                COLLECT_T_REJECT
                            } else {
                                COLLECT_T_HIT
                            },
                        );
                        put32(c, node + NODE_LIST, e);
                    }
                }
                if seed % 4 == 0 {
                    let e_mut = COLLECT_ENTRIES + 0x140;
                    put32(c, e_mut, 0);
                    put32(c, e_mut + 4, 0);
                    put32(c, e_mut + 8, 4);
                    put32(c, e_mut + 0xc, COLLECT_T_REJECT);
                    put32(c, COLLECT_MUT + NODE_LIST, e_mut);
                }
                args(c, &[COLLECT_ROOT, COLLECT_CTX]);
            },
            collect_map,
        );
    }

    /// `descend`'s self-recursion trace entries are dropped (typed uses a Rust stack); the rider
    /// `getPosition` fake returns the fixture vector, the `containsPoint` fake answers from the
    /// per-volume word at `volume_this + 0x30`.
    fn collect_map(c: &mut Cpu, r: &[u64; 7]) -> Map {
        match r[0] as u32 {
            0x0017_6890 => Map::Drop(0),
            COLLECT_GET_POSITION => Map::AsWith(*r, COLLECT_RIDER_POS as u64),
            COLLECT_CONTAINS => {
                let volume_this = r[1] as u32;
                let ans = c.bus.read32(volume_this.wrapping_add(0x30)) as u64;
                Map::AsWith(*r, ans)
            }
            _ => fakes::kernel_map(c, r),
        }
    }

    // --- Constructors. -------------------------------------------------------------------------

    fn ctor_setup(c: &mut Cpu, r: &mut Rng, this: u32) {
        arm(c);
        fill(c, r, this, 0x40 / 4);
        c.g[A0][0] = sx(this);
    }

    /// Base constructor call, tag 0x3c and vtable `D_0045CAB0`; returns `this`.
    #[test]
    fn default_2_chase_camera_algorithm_ctor_boundary() {
        run(old_d2_ctor, new_d2_ctor, 0x0017_6a68, SEEDS, &|c, r, _| {
            ctor_setup(c, r, OBJ);
        });
    }

    /// Base constructor call, tag 0x3d and vtable `D_0045CA38`; returns `this`.
    #[test]
    fn default_3_chase_camera_algorithm_ctor_boundary() {
        run(old_d3_ctor, new_d3_ctor, 0x0017_6d68, SEEDS, &|c, r, _| {
            ctor_setup(c, r, OBJ);
        });
    }

    /// Base constructor call, tag 0x3e and vtable `D_0045C9C0`; returns `this`.
    #[test]
    fn default_4_chase_camera_algorithm_ctor_boundary() {
        run(old_d4_ctor, new_d4_ctor, 0x0017_7068, SEEDS, &|c, r, _| {
            ctor_setup(c, r, OBJ);
        });
    }

    /// Base constructor call, tag 0x42 and vtable `D_0045CCC8`; returns `this`.
    #[test]
    fn spoke_chase_camera_algorithm_ctor_boundary() {
        run(
            old_spoke_ctor,
            new_spoke_ctor,
            0x0017_7e50,
            SEEDS,
            &|c, r, _| {
                ctor_setup(c, r, OBJ);
            },
        );
    }

    /// Direction constructor: base call, tag `n + 0x12` (wrapping), vtable 0x45cb28 and angle
    /// `(float)n * gp(-0x5f4c)` for positive, zero, negative and boundary `n`.
    #[test]
    fn direction_ne_chase_camera_algorithm_ctor_boundary() {
        run(
            old_dir_ctor,
            new_dir_ctor,
            0x0017_74c0,
            SEEDS,
            &|c, r, _| {
                arm(c);
                fill(c, r, OBJ, 0x40 / 4);
                put32(c, gp_at(-0x5f4c), rf(r));
                let n = pick(
                    r,
                    &[
                        0,
                        1,
                        0x42,
                        0xffff_ffff,
                        0x8000_0000,
                        0x7fff_ffff,
                        0x1234_5678,
                    ],
                );
                c.g[A0][0] = sx(OBJ);
                c.g[A1][0] = sx(n);
            },
        );
    }

    // --- Eye-drop getters. ---------------------------------------------------------------------

    fn eye_drop_setup(c: &mut Cpu, r: &mut Rng, off: i32) {
        put32(c, gp_at(off), rf(r));
    }

    #[test]
    fn default_2_chase_camera_algorithm_get_eye_drop_boundary() {
        run(old_d2_drop, new_d2_drop, 0x0017_6ad0, SEEDS, &|c, r, _| {
            eye_drop_setup(c, r, -0x61ec);
        });
    }

    #[test]
    fn default_3_chase_camera_algorithm_get_eye_drop_boundary() {
        run(old_d3_drop, new_d3_drop, 0x0017_6dd0, SEEDS, &|c, r, _| {
            eye_drop_setup(c, r, -0x6134);
        });
    }

    #[test]
    fn default_4_chase_camera_algorithm_get_eye_drop_boundary() {
        run(old_d4_drop, new_d4_drop, 0x0017_70d0, SEEDS, &|c, r, _| {
            eye_drop_setup(c, r, -0x6078);
        });
    }

    #[test]
    fn spoke_chase_camera_algorithm_get_eye_drop_boundary() {
        run(
            old_spoke_drop,
            new_spoke_drop,
            0x0017_7eb8,
            SEEDS,
            &|c, r, _| {
                eye_drop_setup(c, r, -0x5e20);
            },
        );
    }

    // --- Tuning getters. -----------------------------------------------------------------------

    fn tuning_setup(c: &mut Cpu, r: &mut Rng, seed: u32, base: i32) {
        for i in 0..4 {
            put32(c, gp_at(base + 4 * i), rf(r));
        }
        fill(c, r, OUT, 0x20 / 4);
        let out = if seed % 5 == 0 { gp_at(base) } else { OUT };
        c.g[A0][0] = sx(OBJ);
        c.g[A1][0] = sx(out);
    }

    #[test]
    fn default_2_chase_camera_algorithm_get_tuning_boundary() {
        run(
            old_d2_tuning,
            new_d2_tuning,
            0x0017_6ae0,
            SEEDS,
            &|c, r, seed| {
                tuning_setup(c, r, seed, -0x61e8);
            },
        );
    }

    #[test]
    fn default_3_chase_camera_algorithm_get_tuning_boundary() {
        run(
            old_d3_tuning,
            new_d3_tuning,
            0x0017_6de0,
            SEEDS,
            &|c, r, seed| {
                tuning_setup(c, r, seed, -0x6130);
            },
        );
    }

    #[test]
    fn default_4_chase_camera_algorithm_get_tuning_boundary() {
        run(
            old_d4_tuning,
            new_d4_tuning,
            0x0017_70e0,
            SEEDS,
            &|c, r, seed| {
                tuning_setup(c, r, seed, -0x6074);
            },
        );
    }

    #[test]
    fn direction_ne_chase_camera_algorithm_get_tuning_boundary() {
        run(
            old_dir_tuning,
            new_dir_tuning,
            0x0017_7558,
            SEEDS,
            &|c, r, seed| {
                tuning_setup(c, r, seed, -0x5f48);
            },
        );
    }

    #[test]
    fn spoke_chase_camera_get_tuning_boundary() {
        run(
            old_spoke_tuning,
            new_spoke_tuning,
            0x0017_7ec8,
            SEEDS,
            &|c, r, seed| {
                tuning_setup(c, r, seed, -0x5e1c);
            },
        );
    }

    // --- ResetForRider leaves. -----------------------------------------------------------------

    fn reset_map(c: &mut Cpu, r: &[u64; 7]) -> Map {
        if r[0] as u32 == RESET_GETTER {
            let ans = c.bus.read64(RESET_ANS64);
            Map::AsWith(*r, ans)
        } else {
            fakes::kernel_map(c, r)
        }
    }

    fn reset_setup(c: &mut Cpu, r: &mut Rng, seed: u32, f12_off: u32) {
        arm(c);
        let deltas: [i16; 4] = [0, 0x10, -0x10, 0x100];
        let delta = deltas[(seed as usize) % deltas.len()];
        let self_delta = deltas[(seed as usize / 2 + 1) % deltas.len()];
        put32(c, OBJ + ALGORITHM_TARGET, RESET_TARGET);
        put32(c, RESET_TARGET + TARGET_OWNER, RESET_OWNER);
        put32(c, RESET_OWNER + RIDER_OBJECT, RESET_RIDER_VT);
        put16(c, RESET_RIDER_VT.wrapping_add(VT_RIDER_POSITION), delta);
        put32(c, RESET_RIDER_VT + VT_RIDER_POSITION + 4, RESET_GETTER);
        put32(c, OBJ + ALGORITHM_VTABLE, RESET_SELF_VT);
        put16(c, RESET_SELF_VT.wrapping_add(SLOT_NOTIFY * 8), self_delta);
        put32(c, RESET_SELF_VT + SLOT_NOTIFY * 8 + 4, RESET_NOTIFY);
        let f12 = if seed % 3 == 0 { 0x42c8_0000 } else { rf(r) };
        put32(c, gp_at(-(f12_off as i32)), f12);
        let cases: [(u64, u64); 8] = [
            (0, 0),
            (1, 0),
            (0, 1),
            (5, 5),
            (0x0000_0000_ffff_fff5, 0x0000_0000_ffff_fff5),
            (0xdead_beef_0000_0005, 0xdead_beef_0000_0005),
            (0xdead_beef_0000_0005, 0x0000_0000_0000_0005),
            (0xffff_ffff_ffff_fffb, 0xffff_ffff_ffff_fffb),
        ];
        let (id, ans) = cases[(seed as usize) % cases.len()];
        put64(c, RESET_ANS64, ans);
        c.g[A0][0] = sx(OBJ);
        c.g[A1][0] = id;
    }

    /// Both branches (rider index equals/does not equal id, including noncanonical high words in
    /// the 64-bit compare and forwarded reset id), vtable deltas, and `f12/f13` on the init call.
    #[test]
    fn default_2_chase_camera_reset_for_rider_boundary() {
        run_map(
            old_d2_reset,
            new_d2_reset,
            0x0017_6ce0,
            SEEDS,
            &|c, r, seed| reset_setup(c, r, seed, 0x6138),
            reset_map,
        );
    }

    #[test]
    fn default_3_chase_camera_reset_for_rider_boundary() {
        run_map(
            old_d3_reset,
            new_d3_reset,
            0x0017_6fe0,
            SEEDS,
            &|c, r, seed| reset_setup(c, r, seed, 0x607c),
            reset_map,
        );
    }

    #[test]
    fn default_4_chase_camera_reset_for_rider_boundary() {
        run_map(
            old_d4_reset,
            new_d4_reset,
            0x0017_72e0,
            SEEDS,
            &|c, r, seed| reset_setup(c, r, seed, 0x5fc0),
            reset_map,
        );
    }

    #[test]
    fn direction_ne_chase_camera_reset_for_rider_boundary() {
        run_map(
            old_dir_reset,
            new_dir_reset,
            0x0017_7588,
            SEEDS,
            &|c, r, seed| reset_setup(c, r, seed, 0x5f38),
            reset_map,
        );
    }

    // --- The spoke camera. ---------------------------------------------------------------------

    // Fixture: the algorithm, its target and the target's owner (the rider object at
    // `owner + 0x6c0`), the three vtables and the vectors the fake slots hand out.
    const S_THIS: u32 = FIX + 0x1_0000;
    const S_TARGET: u32 = FIX + 0x1_0400;
    const S_TVT: u32 = FIX + 0x1_0500;
    const S_RVT: u32 = FIX + 0x1_0600;
    const S_SELF_VT: u32 = FIX + 0x1_0700;
    const S_IN: u32 = FIX + 0x1_0800;
    const S_OUT: u32 = FIX + 0x1_0900;
    const S_QPOS: u32 = FIX + 0x1_0a00;
    const S_QVEL: u32 = FIX + 0x1_0a10;
    const S_QREST: u32 = FIX + 0x1_0a20;
    const S_FOCUS: u32 = FIX + 0x1_0a30;
    const S_DIR: u32 = FIX + 0x1_0a40;
    const S_INFO_VEL: u32 = FIX + 0x1_0a50;
    const S_MODE: u32 = FIX + 0x1_0a60;
    const S_RIDER_INDEX: u32 = FIX + 0x1_0a68;
    const S_OWNER: u32 = FIX + 0x1_1000;
    // The virtual slots' targets (kernel-free fake addresses the map answers).
    const T_RIDER_INDEX: u32 = fakes::FAKE + 0x20;
    const T_NOTIFY: u32 = fakes::FAKE + 0x30;
    const T_RIDER_POSITION: u32 = fakes::FAKE + 0x40;
    const T_POSITION: u32 = fakes::FAKE + 0x50;
    const T_VELOCITY: u32 = fakes::FAKE + 0x60;
    const T_REST: u32 = fakes::FAKE + 0x70;
    const T_DIRECTION: u32 = fakes::FAKE + 0x80;

    fn copy_quad(c: &mut Cpu, to: u32, from: u32) {
        let q = c.bus.read128(from);
        c.bus.write128(to, q);
    }

    /// The old body's calls as the typed side makes them: its inner `GetFocusPoint` /
    /// `ComputeDesiredEye` entries are dropped (the typed side calls the cores); the target's
    /// hidden-return slots write their fixture vector to `a0`; the pointer-returning slots and
    /// the rider index answer from the fixture.
    fn spoke_map(c: &mut Cpu, r: &[u64; 7]) -> Map {
        let out = r[1] as u32;
        match r[0] as u32 {
            0x0017_7ef8 | 0x0017_7fc0 => Map::Drop(0),
            T_RIDER_INDEX => {
                let ans = c.bus.read64(S_RIDER_INDEX);
                Map::AsWith(*r, ans)
            }
            T_NOTIFY => Map::AsWith(*r, 0x77),
            T_RIDER_POSITION => Map::AsWith(*r, S_FOCUS as u64),
            T_DIRECTION => Map::AsWith(*r, S_DIR as u64),
            T_POSITION => {
                copy_quad(c, out, S_QPOS);
                Map::AsWith(*r, 0)
            }
            T_VELOCITY => {
                copy_quad(c, out, S_QVEL);
                Map::AsWith(*r, 0)
            }
            T_REST => {
                copy_quad(c, out, S_QREST);
                Map::AsWith(*r, 0)
            }
            _ => fakes::kernel_map(c, r),
        }
    }

    /// A vector: ordinary lanes, zeros, tiny lanes (a length below the thresholds) and edge bits.
    fn rvec(r: &mut Rng, seed: u32) -> [u32; 4] {
        let tiny = [0.001f32, -0.002, 0.0, 0.0015];
        match r.next_u32() % 6 {
            0 => [0, 0, 0, 0],
            1 => tiny.map(|v| v.to_bits()),
            2 => [rf(r), rf(r), rf(r), rf(r)],
            3 if seed % 2 == 0 => [r.edge_f32(), rf(r), r.edge_f32(), rf(r)],
            _ => [r.f32(5.0), r.f32(5.0), r.f32(5.0), r.f32(1.0)],
        }
    }

    fn put_vec4(c: &mut Cpu, a: u32, v: [u32; 4]) {
        for (i, w) in v.iter().enumerate() {
            put32(c, a + 4 * i as u32, *w);
        }
    }

    /// The common spoke fixture: pointers and vtables (with the four vtable deltas varied per
    /// seed), the thresholds and weights at their real values (some seeds random), the vectors
    /// and the rider's motion state / index answers.
    fn spoke_setup(c: &mut Cpu, r: &mut Rng, seed: u32) {
        arm(c);
        fill(c, r, S_THIS, 0x400 / 4);
        put32(c, S_THIS + ALGORITHM_TARGET, S_TARGET);
        put32(c, S_THIS + ALGORITHM_VTABLE, S_SELF_VT);
        put32(c, S_TARGET, S_TVT);
        put32(c, S_TARGET + TARGET_OWNER, S_OWNER);
        put32(c, S_OWNER + RIDER_OBJECT, S_RVT);
        let deltas: [i16; 4] = [0, 0x10, -0x10, 0x100];
        let d = |k: usize| deltas[(seed as usize / (k + 1) + k) % deltas.len()];
        for (k, (slot, f)) in [
            (0x8u32, T_POSITION),
            (0x18, T_VELOCITY),
            (0x20, T_REST),
            (0x50, T_DIRECTION),
        ]
        .into_iter()
        .enumerate()
        {
            put16(c, S_TVT + slot, d(k));
            put32(c, S_TVT + slot + 4, f);
        }
        put16(c, S_RVT + 0x28, d(1));
        put32(c, S_RVT + 0x2c, T_RIDER_POSITION);
        put16(c, S_RVT + 0x38, d(2));
        put32(c, S_RVT + 0x3c, T_RIDER_INDEX);
        put16(c, S_SELF_VT + 0x28, d(3));
        put32(c, S_SELF_VT + 0x2c, T_NOTIFY);
        for q in [S_QPOS, S_QVEL, S_QREST, S_IN, S_INFO_VEL, S_OUT] {
            let v = rvec(r, seed);
            put_vec4(c, q, v);
        }
        // The pointer-returning slots hand out these vectors.
        let v = rvec(r, seed / 3);
        put_vec4(c, S_FOCUS, v);
        let v = rvec(r, seed / 5);
        put_vec4(c, S_DIR, v);
        // Literals: real values on most seeds, random on the rest.
        let real: [(i32, f32); 11] = [
            (-0x5e0c, 0.2),
            (-0x5e08, 0.8),
            (-0x5e04, 0.01),
            (-0x5e00, 0.96),
            (-0x5dfc, 0.04),
            (-0x5df8, 0.02),
            (-0x5dd4, 3.0),
            (-0x5dd0, 400.0),
            (-0x5dcc, 250.0),
            (-0x5dc8, 0.7),
            (-0x5dc4, 100.0),
        ];
        for (off, v) in real {
            let bits = if seed % 4 == 3 { rf(r) } else { v.to_bits() };
            put32(c, gp_at(off), bits);
        }
        // Eight random tuning floats for the gather call.
        for off in (0x5dd8..=0x5df4).step_by(4) {
            put32(c, gp_at(-(off as i32)), rf(r));
        }
        let modes: [u64; 5] = [5, 1, 0, 0x1_0000_0005, 0xffff_ffff_ffff_fffb];
        c.bus
            .write64(S_MODE, modes[(seed as usize / 2) % modes.len()]);
        let ids: [u64; 4] = [3, 3, 0x1_0000_0003, 0];
        c.bus
            .write64(S_RIDER_INDEX, ids[(seed as usize / 3) % ids.len()]);
    }

    /// Rider position pointer, target position (slot 1) scaled and summed;
    /// vtable deltas on both slots; the out vector.
    #[test]
    fn spoke_chase_camera_algorithm_get_focus_point_boundary() {
        run_map(
            old_spoke_focus,
            new_spoke_focus,
            0x0017_7ef8,
            SEEDS,
            &|c, r, seed| {
                spoke_setup(c, r, seed);
                args(c, &[S_OUT, S_THIS]);
            },
            spoke_map,
        );
    }

    /// Motion state 5 (the target's direction, slot 10) and others (including a noncanonical
    /// high word and a negative one: the compare is on all 64 bits, so these are not 5), the
    /// input direction shorter than 0.01 (the rest direction, slot 4) and longer (normalised),
    /// the blended direction shorter than 0.02 (taken as is) and longer (normalised), zero last
    /// directions, random literals; the focus point and the `+0x390` store.
    #[test]
    fn spoke_chase_camera_algorithm_compute_desired_eye_boundary() {
        run_map(
            old_spoke_eye,
            new_spoke_eye,
            0x0017_7fc0,
            SEEDS * 2,
            &|c, r, seed| {
                spoke_setup(c, r, seed);
                if seed % 5 == 0 {
                    put_vec4(c, S_THIS + SPOKE_EYE_DIRECTION, [0, 0, 0, 0]);
                }
                if seed % 7 == 0 {
                    // Both directions tiny: the blend is shorter than 0.02.
                    let tiny = [0.001f32, 0.001, 0.0, 0.0].map(|v| v.to_bits());
                    put_vec4(c, S_IN, tiny);
                    put_vec4(c, S_DIR, tiny);
                    put_vec4(c, S_THIS + SPOKE_EYE_DIRECTION, [0, 0, 0, 0]);
                    put_vec4(c, S_QREST, tiny);
                }
                args(c, &[S_OUT, S_THIS, S_IN]);
            },
            spoke_map,
        );
    }

    /// The gather call with `f12..f19`, the stored `gp - 0x5dd4`, the focus/eye distance below
    /// 150, exactly 150, between 150 and `gp - 0x5dd0`, exactly that, and above it; motion state
    /// 5 (square-rooted weight) and others; the info velocity as the eye input; the eye (`+0x40`)
    /// and focus (`+0x20`) stores.
    #[test]
    fn spoke_chase_camera_algorithm_update_boundary() {
        run_map(
            old_spoke_update,
            new_spoke_update,
            0x0017_8208,
            SEEDS * 2,
            &|c, r, seed| {
                spoke_setup(c, r, seed);
                let dx: [f32; 6] = [50.0, 150.0, 200.0, 400.0, 500.0, 0.0];
                let dx = dx[(seed as usize / 2) % dx.len()];
                let focus = [1000.0f32, 20.0, -30.0, 0.0].map(|v| v.to_bits());
                let eye = [1000.0 + dx, 20.0, -30.0, 0.0].map(|v| v.to_bits());
                put_vec4(c, S_THIS + SPOKE_FOCUS, focus);
                put_vec4(c, S_THIS + SPOKE_EYE, eye);
                args(c, &[S_THIS]);
            },
            spoke_map,
        );
    }

    /// Rider index equal / unequal (64-bit, including noncanonical ids), the whole sequence:
    /// rest direction stored at `+0x390`, velocity into `ComputeDesiredEye`, eye and focus
    /// stores, the chase reset with the id, `f12`/`f13` on the init call and the notify.
    #[test]
    fn spoke_chase_camera_reset_for_rider_boundary() {
        run_map(
            old_spoke_reset,
            new_spoke_reset,
            0x0017_83e0,
            SEEDS * 2,
            &|c, r, seed| {
                spoke_setup(c, r, seed);
                let ids: [u64; 4] = [3, 0x1_0000_0003, 0, 3];
                let id = ids[(seed as usize / 3 + seed as usize % 2) % ids.len()];
                c.g[A0][0] = sx(S_THIS);
                c.g[A1][0] = id;
            },
            spoke_map,
        );
    }

    // --- The spoke camera at other tick rates. -------------------------------------------------

    /// The virtual slots of the rate tests: each answers its fixture vector.
    fn spoke_rate_target(c: &mut Cpu, target: u32) {
        let out = c.g[A0][0] as u32;
        match target {
            T_RIDER_POSITION => c.g[V0][0] = sx(S_FOCUS),
            T_DIRECTION => c.g[V0][0] = sx(S_DIR),
            T_POSITION => copy_quad(c, out, S_QPOS),
            _ => panic!("unexpected spoke target {target:#x}"),
        }
        c.pc = c.g[RA][0] as u32;
    }

    /// The spoke camera at `hz` with the game's own constants, a rider at the origin that moves
    /// along x, and the camera `away` from it with the eye direction `heading`.
    fn spoke_at(hz: u32, motion: u64, away: f32, heading: [f32; 2]) -> Box<Cpu> {
        let mut c = crate::difftest::fresh();
        let mut r = fakes::machine(&mut c, 0, MAGIC as u64, 0);
        spoke_setup(&mut c, &mut r, 0);
        crate::difftest::elf_image(&mut c);
        tick::set_for_test(&mut c, hz);
        for (at, bits) in tick::per_tick_values(hz) {
            put32(&mut c, at, bits);
        }
        c.hooks.miss = spoke_rate_target;
        c.bus.write64(S_MODE, motion);
        for (at, v) in [
            (SPOKE_OFFSET_VECTOR, [0.0, 0.0, 1.0, 0.0]),
            (S_FOCUS, [0.0; 4]),
            (S_QPOS, [0.0; 4]),
            (S_INFO_VEL, [60.0, 0.0, 0.0, 0.0]),
            (S_DIR, [60.0, 0.0, 0.0, 0.0]),
            (S_THIS + SPOKE_FOCUS, [0.0, 0.0, 37.0, 0.0]),
            (S_THIS + SPOKE_EYE, [away, 0.0, 30.0, 0.0]),
            (
                S_THIS + SPOKE_EYE_DIRECTION,
                [heading[0], heading[1], 0.0, 0.0],
            ),
        ] {
            put_vec4(&mut c, at, v.map(f32::to_bits));
        }
        c
    }

    fn spoke_step(c: &mut Cpu, update: fn(&mut Cpu)) {
        c.g[A0][0] = sx(S_THIS);
        c.g[RA][0] = sx(crate::difftest::RA);
        c.g[SP][0] = sx(crate::difftest::SP);
        update(c);
        assert_eq!(c.pc, crate::difftest::RA);
    }

    /// Four samples of the vector at `field` over one second.
    fn spoke_second(c: &mut Cpu, hz: u32, field: u32) -> Vec<[f32; 3]> {
        let mut out = Vec::new();
        for n in 1..=hz {
            spoke_step(c, a_spoke_chase_camera_algorithm_update);
            if n % (hz / 4) == 0 {
                out.push([0, 4, 8].map(|i| f32::from_bits(c.bus.read32(S_THIS + field + i))));
            }
        }
        out
    }

    /// One update at 120 and 240 Hz is the old body with the kept share to the power 60 / rate.
    #[test]
    fn spoke_chase_camera_keeps_the_same_share_per_second() {
        const KEEP: i32 = -0x5dc8;
        for hz in [60u32, 120, 240] {
            let mut typed = spoke_at(hz, 0, -80.0, [1.0, 0.0]);
            let mut old = spoke_at(hz, 0, -80.0, [1.0, 0.0]);
            let keep = f32::from_bits(old.bus.read32(gp_at(KEEP)));
            assert!(keep > 0.9 && keep < 1.0);
            put32(
                &mut old,
                gp_at(KEEP),
                keep.ppowf(60.0 / hz as f32).to_bits(),
            );
            spoke_step(&mut typed, a_spoke_chase_camera_algorithm_update);
            spoke_step(&mut old, ssx3_ee::s02::f_00178208__generated);
            for field in [SPOKE_FOCUS, SPOKE_EYE, SPOKE_EYE_DIRECTION] {
                let [a, b] = [&mut typed, &mut old].map(|c| c.bus.read128(S_THIS + field));
                assert_eq!(a, b, "{hz} Hz, field {field:#x}");
            }
        }
    }

    /// The eye takes as long at any rate. The share follows the distance, which is looked at
    /// each tick: a start that crosses the ramp is approximate (1 unit), one on the ramp closer
    /// (0.3), and beyond the far limit every rate snaps.
    #[test]
    fn spoke_chase_camera_eye_follows_the_rate() {
        for motion in [0, MOTION_STATE_SPECIAL] {
            for (away, tolerance) in [(-80.0f32, 1.0f32), (-200.0, 0.3), (-2000.0, 0.001)] {
                let sample =
                    |hz| spoke_second(&mut spoke_at(hz, motion, away, [1.0, 0.0]), hz, SPOKE_EYE);
                let stock = sample(60);
                for hz in [120, 240] {
                    for (n, (a, b)) in sample(hz).iter().zip(&stock).enumerate() {
                        for axis in 0..3 {
                            assert!(
                                (a[axis] - b[axis]).abs() < tolerance,
                                "motion {motion}, {away}, {hz} Hz, sample {n}: {a:?} vs {b:?}"
                            );
                        }
                    }
                }
            }
        }
    }

    /// The eye direction turns as fast at any rate (its two shares are `tick::PER_TICK` rows).
    #[test]
    fn spoke_chase_camera_heading_follows_the_rate() {
        for start in [10.0f32, 45.0, 90.0] {
            let (sin, cos) = start.to_radians().psin_cos();
            let sample = |hz| -> Vec<f32> {
                let mut c = spoke_at(hz, 0, -200.0, [cos, sin]);
                spoke_second(&mut c, hz, SPOKE_EYE_DIRECTION)
                    .iter()
                    .map(|v| v[1].patan2(v[0]).to_degrees())
                    .collect()
            };
            let stock = sample(60);
            for hz in [120, 240] {
                for (a, b) in sample(hz).iter().zip(&stock) {
                    assert!((a - b).abs() < 0.5, "from {start}, {hz} Hz: {a} vs {b}");
                }
            }
        }
    }
}
