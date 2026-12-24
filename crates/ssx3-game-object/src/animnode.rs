//! `animnode` (object system): the time-window query and the floating-node
//! destructor/constructors from `src/object/animnode.cpp`.
//!
//! The node-position query, the node-velocity pass, the node-aware `AnimObject_v42` update and
//! the stream constructor of the floating node are native here too:
//!
//! - `AnimObject_GetNodePosition` (0x0034e600): the matched branch calls the object's virtual
//!   slot `vt+0xe8` and copies the quad at `result+0x30`; the other calls slot `vt+0x108`, which
//!   fills a 24-entry `sMat` table (`0x600` bytes) the old body kept in its `0x640`-byte frame at
//!   `frame+0x10`, and copies `table[idx].r[3]`. The table is a [`with_stack`] buffer lent to that
//!   one call (the callee is a slot of an unknown class); the owned core
//!   [`anim_object_node_position_value`] returns the quad as a Rust value and the adapter stores
//!   it at `out`.
//! - `AnimObject_v42` (0x0034e698): calls the core for the node position `p` (no `frame+0`
//!   out-vector any more) and adds the bone's velocity and angular velocity to the body with the
//!   VU0 vector arithmetic in [`VuF32`] lanes.
//! - `AnimObject_ComputeNodeVelocities` (0x0034e798): the per-bone velocity pass. The two
//!   derivative out-vectors (`frame+0`, `frame+0x10`) and the four sine/cosine words
//!   (`frame+0xb0..0xbf`) are one `0x180`-byte [`with_stack`] frame lent to the register-level
//!   `IntersectInfo_EvalDerivative` and `Math_SinCos`; everything else (the rotation matrix, the
//!   scaled rates, the lever-arm cross product) is Rust values. `FpuF32` carries the scalar
//!   arithmetic and `VuF32` the VU0 lanes in the old operation order.
//! - `Floating_ctor_2` (0x0034ed88): the `hasInfo` word the stream's virtual `read` writes lives
//!   in a [`with_stack`] cell lent to that one call.
//!
//! Frames: the old frame sizes are kept for the lent buffers (`0x640`, `0x180`, `0x50`), so stale words in them read the same on both sides in the boundary tests.
//!
//! Installed bodies: `AnimObject_IsTimeInWindow` reads the float fields as `FpuF32` and embeds
//! the `1e10` no-window sentinel constant; `Floating_ctor` embeds the `1e-6` torque scale and
//! performs its only float arithmetic (`info->f18 * 1e-6f`) with `FpuF32::mul` (the same PS2
//! FPU routine as `mul.s`). Calls to code that is still register-level stay `call_full` calls
//! by address with whole 64-bit argument lanes, returning the callee's whole 64-bit `v0` where
//! the old body keeps it. Not reproduced on purpose: cycle charges, guest stack frames and
//! saved registers, stale argument registers for callees that ignore them, the dead
//! allocation-size `-1` branch (cycles and a dead `a0`), volatile FPU leftovers, VU0 register and
//! accumulator leftovers, event delivery inside the velocity loop, and stale `a1`..`a3`/`t0`..`t3`
//! values the virtual callees ignore. Kernel services: none.

use crate::abi::{arg, arg64, farg, set_ret};
use crate::call::{call_ptr, gcall, gvcall, Unwound, VSlot, JOB_RA};
use crate::ps2f::{FpuF32, VuF32};
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;
use std::ops::Mul;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const FLOATING_V49: u32 = 0x0034_f048;
const BUILTIN_DELETE: u32 = 0x0031_7e50;
const MOD_OBJ_DTOR: u32 = 0x0035_53c0;
const MOD_OBJ_CTOR: u32 = 0x0035_5280;
const FLOATING_ALLOC_BOUND_BOX: u32 = 0x0034_eeb8;
const OPERATOR_NEW_NAMED: u32 = 0x0031_7e30;
const MOD_OBJ_CTOR_2: u32 = 0x0035_52d8;
const MOD_OBJ_V42: u32 = 0x0035_6ae0;
const ANIM_COMPUTE_NODE_VELOCITIES: u32 = 0x0034_e798;
const INTERSECT_INFO_EVAL_DERIVATIVE: u32 = 0x0035_1660;
const MATH_SIN_COS: u32 = 0x0031_be50;

// --- Guest data, constants and field offsets. -------------------------------------------------

/// `D_0048F858`: the floating-node vtable pointer stored at `+0xc`.
const FLOATING_VTABLE: u32 = 0x0048_f858;
/// Allocator tag `D_0048E880` (`0x490000 - 0x1780`) and flags `0x20000000`.
const FRAME_ALLOC_TAG: u64 = 0x0048_e880;
const FRAME_ALLOC_FLAGS: u64 = 0x2000_0000;

/// The `1e10` no-window sentinel (`0x4a0650` in `.lit4`) and the `1e-6` torque scale (`0x4a0654`).
const NO_WINDOW_BITS: u32 = 0x5015_02f9;
const ONE_E_MINUS6_BITS: u32 = 0x3586_37bd;

// `AnimObject` fields used by IsTimeInWindow.
const AO_START: u32 = 0x08;
const AO_END: u32 = 0x0c;

// `AnimObject` fields of the node queries and the velocity pass.
/// The embedded animation object (`this + 0x14`) the virtual slots receive as `this`.
const AO_BASE: u32 = 0x14;
/// `this + 0x10`: the "velocities are stale" flag `ComputeNodeVelocities` clears.
const AO_STALE: u32 = 0x10;
/// The vtable pointer (`this + 0x20`), which is `AO_BASE + 0xc`.
const AO_VTABLE: u32 = 0x20;
const AO_VTABLE_FROM_BASE: u32 = 0x0c;
/// `lhu this + 0x26`: bit 0 asks for the pre-update slot before the pass.
const AO_FLAGS: u32 = 0x26;
/// `float` frame time.
const AO_TIME: u32 = 0x04;
/// The selected node id compared by `GetNodePosition`.
const AO_SELECTED: u32 = 0x2c;
/// The node's model pointer (`base + 0x18`).
const AO_MODEL_FROM_BASE: u32 = 0x18;
/// Bone matrices (`+0x44`, 0x40 bytes per bone), node infos (`+0x48`) and the per-bone delta
/// table (`+0x4c`, 0x20 bytes per bone: velocity quad, angular-velocity quad).
const AO_MATS: u32 = 0x44;
const AO_NODES: u32 = 0x48;
const AO_DELTAS: u32 = 0x4c;
/// Virtual slots (byte offsets in the vtable).
const SLOT_NODE_MATRIX: u32 = 0xe8;
const SLOT_NODE_TABLE: u32 = 0x108;
const SLOT_PRE_UPDATE: u32 = 0x198 / 8;
const SLOT_SPEED: u32 = 0x1a8 / 8;
/// `Body` fields used by `AnimObject_v42`.
const BODY_POS: u32 = 0x00;
const BODY_VEL: u32 = 0x20;
const BODY_ANG_VEL: u32 = 0x30;
const BODY_ANIM: u32 = 0x50;
const BODY_BONE: u32 = 0x5c;
/// Per-node entries of the model's definition block: `{ parent(i32), _, active, _ }`.
const ENTRY_PARENT: u32 = 0x00;
const ENTRY_ACTIVE: u32 = 0x08;
const ENTRY_STRIDE: u32 = 0x10;
/// Size of one node info record: the k-th active node's info is at `nodes + k * 0xd0`.
const NODE_INFO_STRIDE: u32 = 0xd0;
/// Node info fields: the rotation angles in degrees (`y`, `z`; the old body also loaded and
/// negated `+0x50`, which nothing reads).
const NODE_AXIS_Y: u32 = 0x54;
const NODE_AXIS_Z: u32 = 0x58;
/// The guest globals: `gp - 0x2aa4` is `pi / 180` in `.lit4`; `gp + 0x2a74` the app manager
/// whose `+0x10` is the rate word; `0x4ff120` is the zero vector the delta table starts from.
const DEG_TO_RAD_BITS: u32 = 0x3c8e_fa36;
const GP_APP: u32 = 0x2a74;
const APP_RATE: u32 = 0x10;
const ZERO_QUAD: u32 = 0x004f_f120;
// `cFloatingNode` stream constructor: the stream's `read(buf, n)` slot and the instance block.
const STREAM_READ_SLOT: u32 = 0x10;
const FN_STREAM_BLOCK: u32 = 0x2c;
const FN_STREAM_BLOCK_LEN: u64 = 0x48;

// `cFloatingNode` / `ModObj` fields used here.
const FN_VTABLE: u32 = 0x0c;
const FN_FLAGS: u32 = 0x12;
const FN_MODEL: u32 = 0x18;
const FN_SPRING_2C: u32 = 0x2c;
const FN_SPRING_30: u32 = 0x30;
const FN_SPRING_34: u32 = 0x34;
const FN_SPRING_38: u32 = 0x38;
const FN_SPRING_3C: u32 = 0x3c;
const FN_SPRING_40: u32 = 0x40;
const FN_ZERO_44: u32 = 0x44;
const FN_ZERO_48: u32 = 0x48;
const FN_POS_4C: u32 = 0x4c;
const FN_POS_50: u32 = 0x50;
const FN_ZERO_54: u32 = 0x54;
const FN_ZERO_5C: u32 = 0x5c;
const FN_ZERO_60: u32 = 0x60;
const FN_ZERO_64: u32 = 0x64;
const FN_ZERO_6C: u32 = 0x6c;
const FN_ZERO_70: u32 = 0x70;
const FN_FRAMES: u32 = 0x74;
const FN_ZERO_78: u32 = 0x78;
/// The part pointer `Floating_ctor_2` clears (the same word `Floating_ctor` zeroes at `+0x78`).
const FN_PART: u32 = 0x78;

// `info` record fields read by `Floating_ctor`.
const INFO_F4: u32 = 0x04;
const INFO_F8: u32 = 0x08;
const INFO_FC: u32 = 0x0c;
const INFO_F10: u32 = 0x10;
const INFO_F14: u32 = 0x14;
const INFO_F18: u32 = 0x18;

// Model/definition fields.
const MODEL_FLAGS: u32 = 0x08;
const MODEL_TRANSLATION_Z: u32 = 0x48;
const MODEL_DEFS: u32 = 0x80;
const DEFS_COUNT: u32 = 0x04;
const DEFS_ENTRIES: u32 = 0x08;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

#[inline]
fn rd_f32(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(rd32(c, a))
}

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

// --- AnimObject_IsTimeInWindow (0x34ebe0). ----------------------------------------------------

/// `int AnimObject_IsTimeInWindow(AnimObject* self, float t)` (0x34ebe0): is `t` inside the
/// object's `[start, end)` play window? A start equal to the `1e10` sentinel means no window;
/// a window whose end is not after its start wraps (`end <= t < start`).
pub fn anim_object_is_time_in_window(c: &mut Cpu, this: u32, t: FpuF32) -> u32 {
    let start = rd_f32(c, this.wrapping_add(AO_START));
    if start.eq_s(FpuF32(NO_WINDOW_BITS)) {
        return 0;
    }
    let end = rd_f32(c, this.wrapping_add(AO_END));
    if start.lt(end) {
        return ((start.le(t)) && t.lt(end)) as u32;
    }
    if !end.le(t) {
        return 0;
    }
    t.lt(start) as u32
}

// --- Floating_v01 (0x34ee68). -----------------------------------------------------------------

/// `void Floating_v01(Floating* self, int flags)` (0x34ee68): the floating node's destructor:
/// install the vtable, run the subclass teardown, free the owned frame block and the base
/// object. Leaves the last callee's whole `v0`.
pub fn floating_v01(c: &mut Cpu, this: u64, flags: u64) -> R<()> {
    let me = this as u32;
    c.sw(me.wrapping_add(FN_VTABLE), FLOATING_VTABLE as u64);
    let _ = call_full(c, FLOATING_V49, [this, 0, 0, 0, 0, 0, 0, 0])?;
    let owned = c.lw(me.wrapping_add(FN_FRAMES));
    let _ = call_full(c, BUILTIN_DELETE, [owned, 0, 0, 0, 0, 0, 0, 0])?;
    let _ = call_full(c, MOD_OBJ_DTOR, [this, flags, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

// --- Floating_ctor (0x34ec58). ----------------------------------------------------------------

/// `void* Floating_ctor(Floating* self, int a1, void* a2, Info* info)` (0x34ec58): build the
/// kind-0xe `ModObj` with `self, a1, 0xe, a2`, install the vtable, copy the spring/damping
/// constants from `info` (scaling `f18` by `1e-6` in PS2 float arithmetic), seed the motion
/// state from the model's translation `z`, allocate one frame per mesh and set the instance
/// flag bit 2 (clearing bit 1). Returns the whole 64-bit `self`.
pub fn floating_ctor(c: &mut Cpu, this: u64, a1: u64, a2: u64, info: u64) -> R<u64> {
    let me = this as u32;
    let info = info as u32;
    let _ = call_full(c, MOD_OBJ_CTOR, [this, a1, 0x0e, a2, 0, 0, 0, 0])?;
    let model = rd32(c, me.wrapping_add(FN_MODEL));
    c.sw(me.wrapping_add(FN_VTABLE), FLOATING_VTABLE as u64);

    let bits = rd32(c, info.wrapping_add(INFO_F4));
    wr32(c, me.wrapping_add(FN_SPRING_2C), bits);
    let bits = rd32(c, info.wrapping_add(INFO_F8));
    wr32(c, me.wrapping_add(FN_SPRING_30), bits);
    let bits = rd32(c, info.wrapping_add(INFO_F14));
    wr32(c, me.wrapping_add(FN_SPRING_34), bits);
    let bits = rd32(c, info.wrapping_add(INFO_FC));
    wr32(c, me.wrapping_add(FN_SPRING_38), bits);
    let bits = rd32(c, info.wrapping_add(INFO_F10));
    wr32(c, me.wrapping_add(FN_SPRING_3C), bits);
    let scaled = rd_f32(c, info.wrapping_add(INFO_F18)).mul(FpuF32(ONE_E_MINUS6_BITS));
    wr32(c, me.wrapping_add(FN_SPRING_40), scaled.0);

    // The old body spills the model translation quad at `model+0x40` to its frame and reloads
    // its third word (`p.z`) from there; the value is captured before the field clears below.
    let pz = rd32(c, model.wrapping_add(MODEL_TRANSLATION_Z));
    wr32(c, me.wrapping_add(FN_ZERO_54), 0);
    wr32(c, me.wrapping_add(FN_ZERO_5C), 0);
    wr32(c, me.wrapping_add(FN_ZERO_60), 0);
    wr32(c, me.wrapping_add(FN_ZERO_64), 0);
    wr32(c, me.wrapping_add(FN_ZERO_6C), 0);
    wr32(c, me.wrapping_add(FN_ZERO_70), 0);
    wr32(c, me.wrapping_add(FN_ZERO_48), 0);
    wr32(c, me.wrapping_add(FN_ZERO_44), 0);
    wr32(c, me.wrapping_add(FN_ZERO_78), 0);
    wr32(c, me.wrapping_add(FN_POS_50), pz);
    wr32(c, me.wrapping_add(FN_POS_4C), pz);

    let _ = call_full(c, FLOATING_ALLOC_BOUND_BOX, [this, 0, 0, 0, 0, 0, 0, 0])?;

    // Reloaded after the callee: the callee may replace the node's model.
    let model_new = rd32(c, me.wrapping_add(FN_MODEL));
    let defs = rd32(c, model_new.wrapping_add(MODEL_DEFS));
    let count = rd32(c, defs.wrapping_add(DEFS_COUNT));
    let size = sx(count << 6) as u64;
    let frames = call_full(
        c,
        OPERATOR_NEW_NAMED,
        [size, FRAME_ALLOC_TAG, FRAME_ALLOC_FLAGS, 0, 0, 0, 0, 0],
    )?;
    c.sw(me.wrapping_add(FN_FRAMES), frames);

    let flags16 = c.lhu(me.wrapping_add(FN_FLAGS));
    // Reloaded again after the allocation call, as the old body does before updating the model.
    let model_final = rd32(c, me.wrapping_add(FN_MODEL));
    c.sh(me.wrapping_add(FN_FLAGS), flags16 | 1);
    let model_flags = rd32(c, model_final.wrapping_add(MODEL_FLAGS));
    wr32(
        c,
        model_final.wrapping_add(MODEL_FLAGS),
        (model_flags & 0xffff_fffd) | 4,
    );
    Ok(this)
}

// --- Lent buffers and vector helpers. ----------------------------------------------------------

/// Four VU lanes (x, y, z, w), as stored in a quadword.
type V4 = [VuF32; 4];

/// Run `f` with a guest stack frame of `bytes` below `sp`; restored only on normal return, as
/// the generated prologue/epilogue does. The frame is where the old body kept the buffers a
/// register-level callee fills; `f` gets its base.
fn with_stack<T>(c: &mut Cpu, bytes: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let old = c.g[SP][0];
    let base = sx((old as u32).wrapping_sub(bytes));
    c.g[SP][0] = base;
    let r = f(c, base as u32);
    if r.is_ok() {
        c.g[SP][0] = old;
    }
    r
}

/// Call `target` with the whole 64-bit lanes `a0`..`a3` (`t0`..`t3` and the float registers stay
/// as they are) and return the low word of `v0`.
fn call_args(c: &mut Cpu, target: u32, a: [u64; 4]) -> R<u32> {
    for (r, v) in [A0, A1, A2, A3].into_iter().zip(a) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0] as u32)
}

/// A quadword (`lq` / `lqc2`: the low four address bits are ignored).
fn rdq(c: &mut Cpu, a: u32) -> V4 {
    q_to_v4(c.bus.read128(a))
}

fn wrq(c: &mut Cpu, a: u32, v: V4) {
    c.bus.write128(a, v4_to_q(v));
}

fn q_to_v4(q: u128) -> V4 {
    [
        VuF32(q as u32),
        VuF32((q >> 32) as u32),
        VuF32((q >> 64) as u32),
        VuF32((q >> 96) as u32),
    ]
}

fn v4_to_q(v: V4) -> u128 {
    (v[0].0 as u128) | (v[1].0 as u128) << 32 | (v[2].0 as u128) << 64 | (v[3].0 as u128) << 96
}

/// `vadd.xyzw` / `vsub.xyzw`.
fn vadd(a: V4, b: V4) -> V4 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2], a[3] + b[3]]
}

fn vsub(a: V4, b: V4) -> V4 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2], a[3] - b[3]]
}

/// `vmulx.xyzw`: every lane times a scalar.
fn vscale(a: V4, s: VuF32) -> V4 {
    [a[0] * s, a[1] * s, a[2] * s, a[3] * s]
}

/// `opmula` then `opmsub` (`vf4 = a`, `vf5 = b`), then `w = w - w`: the cross product `a x b`
/// with a zero `w` lane.
fn cross(a: &V4, b: &V4) -> V4 {
    let acc = [a[1] * b[2], a[2] * b[0], a[0] * b[1]];
    [
        VuF32::msub(acc[0], b[1], a[2]),
        VuF32::msub(acc[1], b[2], a[0]),
        VuF32::msub(acc[2], b[0], a[1]),
        VuF32::ZERO,
    ]
}

/// `mula` / `madda` / `madda` / `madd` with the broadcast lanes of `v`: `rows[0] * v.x +
/// rows[1] * v.y + rows[2] * v.z + rows[3] * v.w`, lane by lane.
fn vecmat(rows: &[V4; 4], v: V4) -> V4 {
    let mut out = [VuF32::ZERO; 4];
    for (i, o) in out.iter_mut().enumerate() {
        let acc = rows[0][i] * v[0];
        let acc = VuF32::madd(acc, rows[1][i], v[1]);
        let acc = VuF32::madd(acc, rows[2][i], v[2]);
        *o = VuF32::madd(acc, rows[3][i], v[3]);
    }
    out
}

fn rd_matrix(c: &mut Cpu, a: u32) -> [V4; 4] {
    [
        rdq(c, a),
        rdq(c, a.wrapping_add(0x10)),
        rdq(c, a.wrapping_add(0x20)),
        rdq(c, a.wrapping_add(0x30)),
    ]
}

// --- AnimObject_GetNodePosition (0x34e600). ---------------------------------------------------

/// The owned core of `AnimObject_GetNodePosition`: the node's 16-byte position as a value. When
/// `node` is the selected node, slot `vt+0xe8` answers a matrix whose row 3 (`+0x30`) is the
/// position; otherwise slot `vt+0x108` fills a 24-entry matrix table in a lent `0x640`-byte
/// frame (table at `+0x10`) and row 3 of entry `idx` is the position. `node` and `idx` are the
/// whole 64-bit argument lanes (the selected-node compare is 64-bit; the table index is the low
/// word).
pub fn anim_object_node_position_value(c: &mut Cpu, obj: u32, node: u64, idx: u64) -> R<u128> {
    let base = obj.wrapping_add(AO_BASE);
    let selected = c.lw(obj.wrapping_add(AO_SELECTED));
    let vt = c.lw(obj.wrapping_add(AO_VTABLE));
    if node == selected {
        let slot = VSlot::read(c, vt, SLOT_NODE_MATRIX);
        let m = call_args(c, slot.func as u32, [slot.this(sx(base)), idx, 0, 0])?;
        return Ok(c.bus.read128(m.wrapping_add(0x30)));
    }
    let id = sx((node as u32).wrapping_add(0x10));
    with_stack(c, 0x640, |c, sp| {
        let table = sp.wrapping_add(0x10);
        let slot = VSlot::read(c, vt, SLOT_NODE_TABLE);
        call_args(c, slot.func as u32, [slot.this(sx(base)), id, sx(table), 0])?;
        let at = sp.wrapping_add((idx as u32) << 6).wrapping_add(0x40);
        Ok(c.bus.read128(at))
    })
}

/// `void AnimObject_GetNodePosition(AnimObject* obj, int node, int idx, Vec4* out)` (0x34e600):
/// store the node's position at `out`.
pub fn anim_object_get_node_position(
    c: &mut Cpu,
    obj: u32,
    node: u64,
    idx: u64,
    out: u32,
) -> R<()> {
    let q = anim_object_node_position_value(c, obj, node, idx)?;
    c.bus.write128(out, q);
    Ok(())
}

// --- AnimObject_v42 (0x34e698). ---------------------------------------------------------------

/// `void AnimObject_v42(AnimObject* self, Body* body)` (0x34e698): update the intersect info and,
/// for a body bound to a bone, add the bone's velocity (position delta plus angular x lever arm)
/// and angular velocity to the body.
pub fn anim_object_v42(c: &mut Cpu, this: u32, body: u32) -> R<()> {
    gcall(c, MOD_OBJ_V42, [this.wrapping_add(AO_BASE), body])?;
    let bone = c.lw(body.wrapping_add(BODY_BONE));
    if (bone as i64) < 0 {
        return Ok(());
    }
    if rd32(c, this.wrapping_add(AO_STALE)) != 0 {
        gcall(c, ANIM_COMPUTE_NODE_VELOCITIES, [this])?;
    }
    let anim = c.lw(body.wrapping_add(BODY_ANIM));
    let p = q_to_v4(anim_object_node_position_value(c, this, anim, bone)?);
    let pos = rdq(c, body.wrapping_add(BODY_POS));
    let d = vsub(pos, p);
    let at = (bone as u32) << 5;
    let delta = rd32(c, this.wrapping_add(AO_DELTAS)).wrapping_add(at);
    let omega = rdq(c, delta.wrapping_add(0x10));
    let lever = cross(&d, &omega);
    let y = vadd(rdq(c, delta), lever);
    let vel = rdq(c, body.wrapping_add(BODY_VEL));
    wrq(c, body.wrapping_add(BODY_VEL), vadd(vel, y));
    let ang = rdq(c, body.wrapping_add(BODY_ANG_VEL));
    wrq(c, body.wrapping_add(BODY_ANG_VEL), vadd(ang, omega));
    Ok(())
}

// --- AnimObject_ComputeNodeVelocities (0x34e798). ---------------------------------------------

/// `void AnimObject::ComputeNodeVelocities(this)` (0x34e798): per active node, take the animation
/// derivative (position and rotation rates, scaled by the anim speed and the rate word), rotate
/// by the node and bone matrices, add the parent bone's motion (lever-arm cross product) and
/// store the result in the per-bone delta table (`+0x4c`). Clears `+0x10`.
pub fn anim_object_compute_node_velocities(c: &mut Cpu, this: u32) -> R<()> {
    let anim = this.wrapping_add(AO_BASE);
    if c.lhu(this.wrapping_add(AO_FLAGS)) & 1 != 0 {
        gvcall(c, anim, AO_VTABLE_FROM_BASE, SLOT_PRE_UPDATE, &[])?;
    }
    let model = rd32(c, anim.wrapping_add(AO_MODEL_FROM_BASE));
    let defs = rd32(c, model.wrapping_add(MODEL_DEFS));
    let mut entry = rd32(c, defs.wrapping_add(DEFS_ENTRIES));
    if (c.lw(defs.wrapping_add(DEFS_COUNT)) as i64) > 0 {
        let mut i = 0u32;
        // The old body's `s6`: the info record index counts only the active nodes handled so far.
        let mut active_index = 0u32;
        loop {
            node_velocity(c, this, entry, i, &mut active_index)?;
            i = i.wrapping_add(1);
            entry = entry.wrapping_add(ENTRY_STRIDE);
            let count = rd32(c, defs.wrapping_add(DEFS_COUNT)) as i32;
            if (i as i32) >= count {
                break;
            }
        }
    }
    wr32(c, this.wrapping_add(AO_STALE), 0);
    Ok(())
}

/// One node of the pass: clear its delta entry, and for an active node rebuild it.
fn node_velocity(c: &mut Cpu, this: u32, entry: u32, i: u32, active_index: &mut u32) -> R<()> {
    let at = i << 5;
    for off in [0, 0x10] {
        let deltas = rd32(c, this.wrapping_add(AO_DELTAS));
        let zero = rdq(c, ZERO_QUAD);
        wrq(c, deltas.wrapping_add(at).wrapping_add(off), zero);
    }
    if rd32(c, entry.wrapping_add(ENTRY_ACTIVE)) == 0 {
        return Ok(());
    }
    let info = rd32(c, this.wrapping_add(AO_NODES))
        .wrapping_add(active_index.wrapping_mul(NODE_INFO_STRIDE));
    *active_index = active_index.wrapping_add(1);
    gvcall(c, this, AO_VTABLE, SLOT_SPEED, &[])?;
    let speed = FpuF32(c.f[0]);
    c.f[12] = rd32(c, this.wrapping_add(AO_TIME));
    // The derivative's two out-vectors (`+0`, `+0x10`) and the two sine/cosine pairs
    // (`+0xb0..0xbf`) live in the old `0x180`-byte frame.
    let (vel, rot, sin1, cos1, sin2, cos2) = with_stack(c, 0x180, |c, buf| {
        gcall(
            c,
            INTERSECT_INFO_EVAL_DERIVATIVE,
            [info, buf, buf.wrapping_add(0x10)],
        )?;
        let ay = -rd_f32(c, info.wrapping_add(NODE_AXIS_Y));
        let az = -rd_f32(c, info.wrapping_add(NODE_AXIS_Z));
        let app = rd32(c, (c.g[GP][0] as u32).wrapping_add(GP_APP));
        let rate = FpuF32::from_i32(rd32(c, app.wrapping_add(APP_RATE)) as i32);
        let scaled = speed * rate;
        let vel = vscale(rdq(c, buf), VuF32(scaled.0));
        let rot_scale = scaled * FpuF32(DEG_TO_RAD_BITS);
        let rot = vscale(rdq(c, buf.wrapping_add(0x10)), VuF32(rot_scale.0));
        c.f[12] = ay.0;
        gcall(
            c,
            MATH_SIN_COS,
            [buf.wrapping_add(0xb0), buf.wrapping_add(0xb4)],
        )?;
        c.f[12] = az.0;
        gcall(
            c,
            MATH_SIN_COS,
            [buf.wrapping_add(0xb8), buf.wrapping_add(0xbc)],
        )?;
        Ok((
            vel,
            rot,
            rd_f32(c, buf.wrapping_add(0xb0)),
            rd_f32(c, buf.wrapping_add(0xb4)),
            rd_f32(c, buf.wrapping_add(0xb8)),
            rd_f32(c, buf.wrapping_add(0xbc)),
        ))
    })?;
    let zero = VuF32::ZERO;
    let one = VuF32::ONE;
    let v = |f: FpuF32| VuF32(f.0);
    let rows: [V4; 4] = [
        [v(cos1 * cos2), v((-cos1) * sin2), v(sin1), zero],
        [v(sin2), v(cos2), zero, zero],
        [zero, zero, one, zero],
        [zero, zero, zero, one],
    ];
    let rot1 = vecmat(&rows, rot);
    let bone = rd32(c, this.wrapping_add(AO_MATS)).wrapping_add(i << 6);
    let bone_rows = rd_matrix(c, bone);
    let vel1 = vecmat(&bone_rows, vel);
    let rot2 = vecmat(&bone_rows, rot1);
    let parent = rd32(c, entry.wrapping_add(ENTRY_PARENT)) as i32;
    let (vel_out, rot_out) = if parent < 0 {
        (vel1, rot2)
    } else {
        let mats = rd32(c, this.wrapping_add(AO_MATS));
        let own = rdq(c, mats.wrapping_add(i << 6).wrapping_add(0x30));
        let up = rdq(
            c,
            mats.wrapping_add((parent as u32) << 6).wrapping_add(0x30),
        );
        let d = vsub(own, up);
        let deltas = rd32(c, this.wrapping_add(AO_DELTAS));
        let p = deltas.wrapping_add((parent as u32) << 5);
        let omega = rdq(c, p.wrapping_add(0x10));
        let rot3 = vadd(rot2, omega);
        let lever = cross(&d, &omega);
        let y = vadd(rdq(c, p), lever);
        (vadd(vel1, y), rot3)
    };
    let own = rd32(c, this.wrapping_add(AO_DELTAS)).wrapping_add(at);
    wrq(c, own, vel_out);
    let own = rd32(c, this.wrapping_add(AO_DELTAS)).wrapping_add(at);
    let r1 = rdq(c, own.wrapping_add(0x10));
    wrq(c, own.wrapping_add(0x10), vadd(r1, rot_out));
    Ok(())
}

// --- Floating_ctor_2 (0x34ed88). --------------------------------------------------------------

/// `stream->read(dst, n)`: virtual slot `+0x10` of the stream's vtable, with the receiver moved
/// by the slot's delta (the vtable is reloaded at every call).
fn stream_read(c: &mut Cpu, stream: u64, dst: u32, n: u64) -> R<()> {
    let vt = c.lw(stream as u32);
    let slot = VSlot::read(c, vt, STREAM_READ_SLOT);
    call_args(c, slot.func as u32, [slot.this(stream), sx(dst), n, 0])?;
    Ok(())
}

/// `void* Floating_ctor_2(Floating* self, int a1, Stream* stream)` (0x34ed88): the stream
/// constructor of the floating node (the same node without the spring setup). Builds the
/// `ModObj` (`ModObj_ctor_2`), installs the vtable and clears the part pointer (`+0x78`), reads
/// the `hasInfo` word from the stream and bounds the node when it is set
/// (`Floating_AllocBoundBox`), reads the instance block into `+0x2c`, allocates one frame per
/// mesh and sets flag bit 0. Returns the whole 64-bit `self`.
pub fn floating_ctor_2(c: &mut Cpu, this: u64, a1: u64, stream: u64) -> R<u64> {
    let me = this as u32;
    call_full(c, MOD_OBJ_CTOR_2, [this, a1, stream, 0, 0, 0, 0, 0])?;
    c.sw(me.wrapping_add(FN_PART), 0);
    c.sw(me.wrapping_add(FN_VTABLE), FLOATING_VTABLE as u64);
    // The 4-byte `hasInfo` cell in the old `0x50`-byte frame (at `+0`), lent to one read.
    let has_info = with_stack(c, 0x50, |c, cell| {
        stream_read(c, stream, cell, 4)?;
        Ok(c.lw(cell))
    })?;
    if has_info != 0 {
        call_full(c, FLOATING_ALLOC_BOUND_BOX, [this, 0, 0, 0, 0, 0, 0, 0])?;
    }
    stream_read(
        c,
        stream,
        me.wrapping_add(FN_STREAM_BLOCK),
        FN_STREAM_BLOCK_LEN,
    )?;
    let model = rd32(c, me.wrapping_add(FN_MODEL));
    let defs = rd32(c, model.wrapping_add(MODEL_DEFS));
    let count = rd32(c, defs.wrapping_add(DEFS_COUNT));
    let size = sx(count << 6);
    let frames = call_full(
        c,
        OPERATOR_NEW_NAMED,
        [size, FRAME_ALLOC_TAG, FRAME_ALLOC_FLAGS, 0, 0, 0, 0, 0],
    )?;
    c.sw(me.wrapping_add(FN_FRAMES), frames);
    let flags16 = c.lhu(me.wrapping_add(FN_FLAGS));
    c.sh(me.wrapping_add(FN_FLAGS), flags16 | 1);
    Ok(this)
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u32(c: &mut Cpu, ra: u64, r: u32) {
    set_ret(c, r);
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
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

fn a_anim_object_is_time_in_window(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this = arg(c, 0);
    let t = farg(c, 0);
    let r = anim_object_is_time_in_window(c, this, t);
    done_u32(c, ra, r);
}

fn a_floating_v01(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this = arg64(c, 0);
    let flags = arg64(c, 1);
    let r = floating_v01(c, this, flags);
    done_void(c, ra, r);
}

fn a_floating_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this = arg64(c, 0);
    let a1 = arg64(c, 1);
    let a2 = arg64(c, 2);
    let info = arg64(c, 3);
    let r = floating_ctor(c, this, a1, a2, info);
    done_u64(c, ra, r);
}

fn a_anim_object_get_node_position(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let obj = arg(c, 0);
    let node = arg64(c, 1);
    let idx = arg64(c, 2);
    let out = arg(c, 3);
    let r = anim_object_get_node_position(c, obj, node, idx, out);
    done_void(c, ra, r);
}

fn a_anim_object_v42(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this = arg(c, 0);
    let body = arg(c, 1);
    let r = anim_object_v42(c, this, body);
    done_void(c, ra, r);
}

fn a_anim_object_compute_node_velocities(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this = arg(c, 0);
    let r = anim_object_compute_node_velocities(c, this);
    done_void(c, ra, r);
}

fn a_floating_ctor_2(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this = arg64(c, 0);
    let a1 = arg64(c, 1);
    let stream = arg64(c, 2);
    let r = floating_ctor_2(c, this, a1, stream);
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0034_ebe0,
        a_anim_object_is_time_in_window,
        "AnimObject_IsTimeInWindow",
    ),
    (0x0034_ee68, a_floating_v01, "Floating_v01"),
    (0x0034_ec58, a_floating_ctor, "Floating_ctor"),
    (
        0x0034_e600,
        a_anim_object_get_node_position,
        "AnimObject_GetNodePosition",
    ),
    (0x0034_e698, a_anim_object_v42, "AnimObject_v42"),
    (
        0x0034_e798,
        a_anim_object_compute_node_velocities,
        "AnimObject_ComputeNodeVelocities",
    ),
    (0x0034_ed88, a_floating_ctor_2, "Floating_ctor_2"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA, GAME_GP};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, AT, RA, T0, T1, T2, T3, V0, V1};

    /// This module's gate word and magic (`target/gate/native/n22/gates.tsv` row `animnode`).
    const GATE: u32 = DATA + 0x2b00;
    const MAGIC: u32 = 0x5e22_0001;

    // Fixture range: DATA + 0x2b000 .. 0x2c100.
    const RESULT: u32 = DATA + 0x2b000;
    const CFG: u32 = DATA + 0x2b100;
    const SELF: u32 = DATA + 0x2b400;
    const INFO: u32 = DATA + 0x2b600;
    const MODEL_A: u32 = DATA + 0x2b800;
    const MODEL_B: u32 = DATA + 0x2ba00;
    const MODEL_C: u32 = DATA + 0x2bc00;
    const DEFS: u32 = DATA + 0x2be00;
    const WINDOW: u32 = DATA + 0x2c000;

    // CFG words.
    const CFG_FV49_RET: u32 = 0x00;
    const CFG_DELETE_RET: u32 = 0x08;
    const CFG_DTOR_RET: u32 = 0x10;
    const CFG_CTOR_RET: u32 = 0x18;
    const CFG_BBOX_RET: u32 = 0x20;
    const CFG_NEW_RET: u32 = 0x28;
    const CFG_FV49_MUT_ADDR: u32 = 0x30;
    const CFG_FV49_MUT_VAL: u32 = 0x34;
    const CFG_CTOR_MUT_ADDR: u32 = 0x38;
    const CFG_CTOR_MUT_VAL: u32 = 0x3c;
    const CFG_BBOX_MUT_ADDR: u32 = 0x40;
    const CFG_BBOX_MUT_VAL: u32 = 0x44;
    const CFG_NEW_MUT_ADDR: u32 = 0x48;
    const CFG_NEW_MUT_VAL: u32 = 0x4c;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    fn reset(c: &mut Cpu) {
        put64(c, RESULT, 0);
        for i in 0..(0x60u32 / 4) {
            put32(c, CFG + 4 * i, 0);
        }
    }

    fn full64(r: &mut Rng) -> u64 {
        ((r.next_u32() as u64) << 32) | r.next_u32() as u64
    }

    fn pick_full(r: &mut Rng, seed: u32) -> u64 {
        match seed % 6 {
            0 => 0,
            1 => u64::MAX,
            2 => 0x0000_0001_0000_0000,
            3 => 0x8000_0000_0000_0001,
            4 => 0xdead_beef_1234_5678,
            _ => full64(r),
        }
    }

    fn clobber(c: &mut Cpu) {
        for r in [AT, A0, A1, A2, A3, T0, T1, T2, T3, V1] {
            c.g[r][0] = 0;
        }
    }

    fn mutate(c: &mut Cpu, addr_off: u32, val_off: u32) {
        let addr = c.bus.read32(CFG + addr_off);
        if addr != 0 {
            let val = c.bus.read32(CFG + val_off);
            c.bus.write32(addr, val);
        }
    }

    // --- Gated fake callees. ------------------------------------------------------------------

    fn fake_floating_v49(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_floating_v49),
                ssx3_ee::s11::f_0034f048__generated,
            );
        }
        mutate(c, CFG_FV49_MUT_ADDR, CFG_FV49_MUT_VAL);
        let ans = c.bus.read64(CFG + CFG_FV49_RET);
        clobber(c);
        c.g[V0][0] = ans;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_operator_delete(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_operator_delete),
                ssx3_ee::s10::f_00317e50__generated,
            );
        }
        let ans = c.bus.read64(CFG + CFG_DELETE_RET);
        clobber(c);
        c.g[V0][0] = ans;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_mod_obj_dtor(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_mod_obj_dtor),
                ssx3_ee::s11::f_003553c0__generated,
            );
        }
        let ans = c.bus.read64(CFG + CFG_DTOR_RET);
        clobber(c);
        c.g[V0][0] = ans;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_mod_obj_ctor(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_mod_obj_ctor),
                ssx3_ee::s11::f_00355280__generated,
            );
        }
        mutate(c, CFG_CTOR_MUT_ADDR, CFG_CTOR_MUT_VAL);
        let ans = c.bus.read64(CFG + CFG_CTOR_RET);
        clobber(c);
        c.g[V0][0] = ans;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_alloc_bound_box(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_alloc_bound_box),
                ssx3_ee::s11::f_0034eeb8__generated,
            );
        }
        mutate(c, CFG_BBOX_MUT_ADDR, CFG_BBOX_MUT_VAL);
        let ans = c.bus.read64(CFG + CFG_BBOX_RET);
        clobber(c);
        c.g[V0][0] = ans;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_operator_new_named(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_operator_new_named),
                ssx3_ee::s10::f_00317e30__generated,
            );
        }
        mutate(c, CFG_NEW_MUT_ADDR, CFG_NEW_MUT_VAL);
        let ans = c.bus.read64(CFG + CFG_NEW_RET);
        clobber(c);
        c.g[V0][0] = ans;
        c.pc = c.g[RA][0] as u32;
    }

    // Fixture range of the node tests: DATA + 0x2e000 .. 0x2f800.
    const CFG2: u32 = DATA + 0x2e000;
    const C2_SEED: u32 = 0x00;
    const C2_HAS_INFO: u32 = 0x04;
    const C2_MV42_ADDR: u32 = 0x08;
    const C2_MV42_VAL: u32 = 0x0c;
    const C2_COUNT: u32 = 0x10;
    const OBJ: u32 = DATA + 0x2e100;
    const BODY: u32 = DATA + 0x2e200;
    const VT: u32 = DATA + 0x2e300;
    const MATS: u32 = DATA + 0x2e600;
    const NODES: u32 = DATA + 0x2e800;
    const DELTAS: u32 = DATA + 0x2ea00;
    const ENTRIES: u32 = DATA + 0x2eb00;
    const MODEL_V: u32 = DATA + 0x2ec00;
    const DEFS_V: u32 = DATA + 0x2ed00;
    const APP: u32 = DATA + 0x2ee00;
    const STREAM: u32 = DATA + 0x2ef00;
    const OUT: u32 = DATA + 0x2f200;
    const MATRIX: u32 = DATA + 0x2f300;
    const DEFS_C: u32 = DATA + 0x2f400;
    const MODEL_F: u32 = DATA + 0x2f500;
    const MODEL_F2: u32 = DATA + 0x2f600;

    /// Virtual-method numbers of the fake slot functions (`fakes::FAKE + 0x10 * n`).
    const N_NODE_MATRIX: u32 = 0;
    const N_NODE_TABLE: u32 = 1;
    const N_PRE_UPDATE: u32 = 2;
    const N_SPEED: u32 = 3;
    const N_STREAM_READ: u32 = 4;

    /// A finite float in `[0.25, 8)` (either sign) from the fixture seed word and a key.
    fn fl(seed: u32, k: u32) -> u32 {
        let mut x =
            seed.wrapping_mul(0x9e37_79b1) ^ k.wrapping_mul(0x85eb_ca6b).wrapping_add(0x1234_5679);
        x ^= x >> 15;
        x = x.wrapping_mul(0x2c1b_3c6d);
        x ^= x >> 12;
        x = x.wrapping_mul(0x297a_2d39);
        x ^= x >> 15;
        (x & 0x807f_ffff) | 0x3e80_0000 | (((x >> 24) & 3) << 23)
    }

    fn bump(c: &mut Cpu) -> u32 {
        let n = c.bus.read32(CFG2 + C2_COUNT);
        c.bus.write32(CFG2 + C2_COUNT, n + 1);
        fl(c.bus.read32(CFG2 + C2_SEED), n + 0x100)
    }

    fn fake_mod_obj_v42(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_mod_obj_v42),
                ssx3_ee::s11::f_00356ae0__generated,
            );
        }
        mutate(c, C2_MV42_ADDR + (CFG2 - CFG), C2_MV42_VAL + (CFG2 - CFG));
        clobber(c);
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_compute_velocities(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_compute_velocities),
                ssx3_ee::s11::f_0034e798__generated,
            );
        }
        clobber(c);
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_mod_obj_ctor_2(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_mod_obj_ctor_2),
                ssx3_ee::s11::f_003552d8__generated,
            );
        }
        mutate(c, CFG_CTOR_MUT_ADDR, CFG_CTOR_MUT_VAL);
        let ans = c.bus.read64(CFG + CFG_CTOR_RET);
        clobber(c);
        c.g[V0][0] = ans;
        c.pc = c.g[RA][0] as u32;
    }

    /// `IntersectInfo_EvalDerivative(info, vel, rotVel)`: writes both out-vectors.
    fn fake_eval_derivative(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_eval_derivative),
                ssx3_ee::s11::f_00351660__generated,
            );
        }
        let (vel, rot) = (c.g[A1][0] as u32, c.g[A2][0] as u32);
        for k in 0..3 {
            let w = bump(c);
            c.bus.write32(vel + 4 * k, w);
            let w = bump(c);
            c.bus.write32(rot + 4 * k, w);
        }
        c.bus.write32(vel + 12, 0);
        c.bus.write32(rot + 12, 0);
        clobber(c);
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    /// `Math_SinCos(&s, &c, angle)`: writes one word to each pointer.
    fn fake_sin_cos(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_sin_cos),
                ssx3_ee::s10::f_0031be50__generated,
            );
        }
        let (s, co) = (c.g[A0][0] as u32, c.g[A1][0] as u32);
        let w = bump(c);
        c.bus.write32(s, w);
        let w = bump(c);
        c.bus.write32(co, w);
        clobber(c);
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    /// The `miss` hook of the node tests: the answers of the virtual slot functions.
    fn node_miss(c: &mut Cpu, target: u32) {
        let at = target.wrapping_sub(fakes::FAKE);
        let n = at / 0x10;
        let known = target >= fakes::FAKE && at % 0x10 == 0 && n <= N_STREAM_READ;
        if known && n == N_NODE_TABLE {
            // `vt+0x108`: fills the 24-entry matrix table at `a2`.
            let buf = c.g[A2][0] as u32;
            for k in 0..0x180 {
                let w = bump(c);
                c.bus.write32(buf.wrapping_add(4 * k), w);
            }
        }
        if known && n == N_SPEED {
            c.f[0] = bump(c);
        }
        if known && n == N_STREAM_READ && c.g[A2][0] == 4 {
            let w = c.bus.read32(CFG2 + C2_HAS_INFO);
            c.bus.write32(c.g[A1][0] as u32, w);
        }
        fakes::fake_call(c, target);
        if known && n == N_NODE_MATRIX {
            c.g[V0][0] = MATRIX as u64;
        }
    }

    /// A vtable slot `{ delta, fake method n }` at `vt + off`.
    fn slot(c: &mut Cpu, r: &mut Rng, vt: u32, off: u32, n: u32) {
        let delta = (r.next_u32() as i16 as i32 & !3) as u32;
        c.bus.write16(vt + off, delta as u16);
        c.bus.write32(vt + off + 4, fakes::FAKE + 0x10 * n);
    }

    /// Reset the node tests' config words and gate the fakes on.
    fn node_setup(c: &mut Cpu, seed: u32) {
        reset(c);
        for k in 0..0x40 {
            put32(c, CFG2 + 4 * k, 0);
        }
        put32(
            c,
            CFG2 + C2_SEED,
            seed.wrapping_mul(2_654_435_761).wrapping_add(1),
        );
        arm(c);
        c.hooks.miss = node_miss;
    }

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            use std::ptr::addr_of_mut;
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_0034F048),
                fake_floating_v49,
                prev_cell(fake_floating_v49),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E50),
                fake_operator_delete,
                prev_cell(fake_operator_delete),
            );
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_003553C0),
                fake_mod_obj_dtor,
                prev_cell(fake_mod_obj_dtor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_00355280),
                fake_mod_obj_ctor,
                prev_cell(fake_mod_obj_ctor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_0034EEB8),
                fake_alloc_bound_box,
                prev_cell(fake_alloc_bound_box),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E30),
                fake_operator_new_named,
                prev_cell(fake_operator_new_named),
            );
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_00356AE0),
                fake_mod_obj_v42,
                prev_cell(fake_mod_obj_v42),
            );
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_0034E798),
                fake_compute_velocities,
                prev_cell(fake_compute_velocities),
            );
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_003552D8),
                fake_mod_obj_ctor_2,
                prev_cell(fake_mod_obj_ctor_2),
            );
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_00351660),
                fake_eval_derivative,
                prev_cell(fake_eval_derivative),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_0031BE50),
                fake_sin_cos,
                prev_cell(fake_sin_cos),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    macro_rules! pair {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
        };
    }

    // --- AnimObject_IsTimeInWindow. -----------------------------------------------------------
    // Leaf. Branches: start == 1e10 sentinel (no window); start < end with t below start,
    // inside [start, end), and at end; start >= end (including start == end) with end > t,
    // end <= t < start (wrapped inside) and t >= start; PS2 float edge cases (-0 == +0,
    // denormal start compared as zero). High bits of the `self` argument are ignored in the
    // address; the return value is written to RESULT and compared.

    pair!(
        old_is_time_in_window,
        new_is_time_in_window,
        ssx3_ee::s11::f_0034ebe0__generated,
        a_anim_object_is_time_in_window
    );

    #[test]
    fn anim_object_is_time_in_window_boundary() {
        fakes::boundary_mapped(
            old_is_time_in_window,
            new_is_time_in_window,
            48,
            &|c, seed| {
                let _ = fakes::machine(c, seed, MAGIC as u64 ^ 0x0034_ebe0, 0);
                c.pc = 0x0034_ebe0;
                put32(c, GAME_GP.wrapping_sub(0x2aa0), NO_WINDOW_BITS);
                let hi = if seed % 5 == 0 {
                    0xdead_beef_0000_0000u64
                } else {
                    0
                };
                c.g[A0][0] = hi | WINDOW as u64;

                let one = 0x3f80_0000u32;
                let two = 0x4000_0000u32;
                let half = 0x3f00_0000u32;
                let one_half = 0x3fc0_0000u32;
                let two_half = 0x4020_0000u32;
                let neg_one = 0xbf80_0000u32;
                let neg_half = 0xbf00_0000u32;
                let (start, end, t) = match seed % 12 {
                    0 => (NO_WINDOW_BITS, two, one),
                    1 => (one, two, one_half),
                    2 => (one, two, two),
                    3 => (one, two, half),
                    4 => (two, one, two_half),
                    5 => (two, one, one_half),
                    6 => (two, one, half),
                    7 => (one, one, one),
                    8 => (0x8000_0000, 0x0000_0000, 0x8000_0000),
                    9 => (0x0000_0001, one, 0x0000_0000),
                    10 => (neg_one, half, neg_half),
                    _ => (one, two, one),
                };
                put32(c, WINDOW + AO_START, start);
                put32(c, WINDOW + AO_END, end);
                c.f[12] = t;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Floating_v01. -----------------------------------------------------------------------
    // Branches: the three teardown calls always run; the owned frame pointer is zero, a
    // positive low word, sign-extended from a negative word, and replaced by the subclass
    // teardown fake (re-read after the call); `this` and `flags` keep nonzero upper words.

    pair!(
        old_floating_v01,
        new_floating_v01,
        ssx3_ee::s11::f_0034ee68__generated,
        a_floating_v01
    );

    #[test]
    fn floating_v01_boundary() {
        fakes::boundary(old_floating_v01, new_floating_v01, 64, &|c, seed| {
            let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x0034_ee68, 0);
            c.pc = 0x0034_ee68;
            reset(c);
            fill(c, &mut r, SELF, 0x100 / 4);
            let owned: [u32; 4] = [0, (DATA + 0x2d000) as u32, 0x8000_0001, 0xffff_fffc];
            put32(c, SELF + 0x74, owned[(seed % 4) as usize]);
            put64(c, CFG + CFG_FV49_RET, full64(&mut r));
            put64(c, CFG + CFG_DELETE_RET, pick_full(&mut r, seed));
            put64(c, CFG + CFG_DTOR_RET, pick_full(&mut r, seed / 2));
            if seed % 2 == 0 {
                put32(c, CFG + CFG_FV49_MUT_ADDR, SELF + 0x74);
                put32(
                    c,
                    CFG + CFG_FV49_MUT_VAL,
                    0x9000_0000u32.wrapping_add(4 * (seed % 16)),
                );
            }
            let hi = if seed % 4 == 0 {
                0xdead_beef_0000_0000u64
            } else {
                0
            };
            c.g[A0][0] = hi | SELF as u64;
            c.g[A1][0] = pick_full(&mut r, seed + 1);
            c.g[A2][0] = pick_full(&mut r, seed + 2);
            c.g[A3][0] = pick_full(&mut r, seed + 3);
            arm(c);
        });
    }

    // --- Floating_ctor. ----------------------------------------------------------------------
    // Branches: the three callees always run; model pointer reloaded after ModObj_ctor and
    // after Floating_AllocBoundBox (fakes replace `self+0x18` with MODEL_B / MODEL_C), mesh
    // count zero, small positive, negative (sign-extended shifted size) and wrap-to-zero,
    // allocation answer zero and nonzero/upper-word bits; `self` returned whole 64-bit.

    pair!(
        old_floating_ctor,
        new_floating_ctor,
        ssx3_ee::s11::f_0034ec58__generated,
        a_floating_ctor
    );

    #[test]
    fn floating_ctor_boundary() {
        fakes::boundary(old_floating_ctor, new_floating_ctor, 120, &|c, seed| {
            let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x0034_ec58, 0);
            c.pc = 0x0034_ec58;
            reset(c);
            // The old body loads the 1e-6 torque scale from gp-0x2a9c; the typed body embeds
            // its real value, so seed the same bits for the generated twin.
            put32(c, GAME_GP.wrapping_sub(0x2a9c), ONE_E_MINUS6_BITS);
            fill(c, &mut r, SELF, 0x100 / 4);
            fill(c, &mut r, INFO, 0x20 / 4);
            for off in [INFO_F4, INFO_F8, INFO_FC, INFO_F10, INFO_F14, INFO_F18] {
                put32(c, INFO + off, r.edge_f32());
            }
            for m in [MODEL_A, MODEL_B, MODEL_C] {
                fill(c, &mut r, m, 0xa0 / 4);
                put32(c, m + MODEL_TRANSLATION_Z, r.edge_f32());
                put32(c, m + MODEL_DEFS, DEFS);
                put32(c, m + MODEL_FLAGS, r.next_u32());
            }
            let counts: [u32; 8] = [
                0,
                1,
                2,
                7,
                0xffff_ffff,
                0x0200_0000,
                0x0400_0000,
                r.next_u32(),
            ];
            put32(c, DEFS + DEFS_COUNT, counts[(seed % 8) as usize]);
            put32(c, SELF + FN_MODEL, MODEL_A);
            put64(c, CFG + CFG_CTOR_RET, full64(&mut r));
            put64(c, CFG + CFG_BBOX_RET, full64(&mut r));
            let alloc = match seed % 4 {
                0 => 0,
                1 => 0x0000_0001_0000_1000,
                2 => 0xdead_beef_1234_5678,
                _ => full64(&mut r),
            };
            put64(c, CFG + CFG_NEW_RET, alloc);
            if seed % 3 == 0 {
                put32(c, CFG + CFG_CTOR_MUT_ADDR, SELF + FN_MODEL);
                put32(c, CFG + CFG_CTOR_MUT_VAL, MODEL_B);
            }
            if seed % 4 == 0 {
                put32(c, CFG + CFG_BBOX_MUT_ADDR, SELF + FN_MODEL);
                put32(c, CFG + CFG_BBOX_MUT_VAL, MODEL_C);
            }
            if seed % 5 == 0 {
                put32(c, CFG + CFG_NEW_MUT_ADDR, SELF + FN_MODEL);
                put32(c, CFG + CFG_NEW_MUT_VAL, MODEL_A);
            }
            let hi = if seed % 6 == 0 {
                0x8000_0000_0000_0000u64
            } else {
                0
            };
            c.g[A0][0] = hi | SELF as u64;
            c.g[A1][0] = pick_full(&mut r, seed + 1);
            c.g[A2][0] = hi ^ MODEL_A as u64;
            c.g[A3][0] = hi ^ INFO as u64;
            arm(c);
        });
    }

    // --- Node tests: shared fixture pieces. ---------------------------------------------------

    /// `n` finite floats at `addr`.
    fn ffill(c: &mut Cpu, r: &mut Rng, addr: u32, n: u32) {
        for k in 0..n {
            let w = r.f32(10.0);
            put32(c, addr + 4 * k, w);
        }
    }

    // --- AnimObject_GetNodePosition. ----------------------------------------------------------
    // Branches: node == selected (slot `vt+0xe8` answers a matrix pointer, row 3 is copied) and
    // not equal (slot `vt+0x108` fills the 24-entry table, row 3 of entry `idx` is copied);
    // `idx` from 0 to 23 with upper garbage in the argument lane; `node` and `obj` with garbage in
    // the upper word (the compare is 64-bit, so garbage in `node` takes the table branch); random
    // slot deltas. The old frame's stale words are not an input: the slot function writes the
    // table (`node_miss`).

    #[test]
    fn anim_object_get_node_position_boundary() {
        fakes::boundary(
            ssx3_ee::s11::f_0034e600__generated,
            a_anim_object_get_node_position,
            96,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x0034_e600, 0);
                c.pc = 0x0034_e600;
                node_setup(c, seed);
                fill(c, &mut r, OBJ, 0x100 / 4);
                fill(c, &mut r, OUT, 8);
                ffill(c, &mut r, MATRIX, 0x80 / 4);
                slot(c, &mut r, VT, SLOT_NODE_MATRIX, N_NODE_MATRIX);
                slot(c, &mut r, VT, SLOT_NODE_TABLE, N_NODE_TABLE);
                put32(c, OBJ + AO_VTABLE, VT);
                let node = r.next_u32();
                let selected = if seed % 2 == 0 { node } else { node ^ 0x40 };
                put32(c, OBJ + AO_SELECTED, selected);
                let hi = |on: bool| if on { 0xdead_beef_0000_0000u64 } else { 0 };
                c.g[A0][0] = hi(seed % 5 == 0) | OBJ as u64;
                c.g[A1][0] = if seed % 7 == 3 {
                    hi(true) | node as u64
                } else {
                    sx(node)
                };
                c.g[A2][0] = hi(seed % 3 == 0) | ((seed / 2) % 24) as u64;
                c.g[A3][0] = OUT as u64;
            },
        );
    }

    // --- AnimObject_v42. ----------------------------------------------------------------------
    // Branches: bone < 0 (return after `ModObj_v42`), bone >= 0 with the stale flag clear and
    // set (`ComputeNodeVelocities` runs), the node position through the matched and the table
    // branch of the real old `GetNodePosition` (its own entry is dropped from the comparison: the
    // typed side calls the owned core), and a `ModObj_v42` that changes the body's bone word.

    fn drop_node_position(_c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        if r[0] as u32 == 0x0034_e600 {
            fakes::Map::Drop(0)
        } else {
            fakes::Map::Keep
        }
    }

    #[test]
    fn anim_object_v42_boundary() {
        fakes::boundary_mapped(
            ssx3_ee::s11::f_0034e698__generated,
            a_anim_object_v42,
            96,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x0034_e698, 0);
                c.pc = 0x0034_e698;
                node_setup(c, seed);
                fill(c, &mut r, OBJ, 0x100 / 4);
                ffill(c, &mut r, BODY, 0x80 / 4);
                ffill(c, &mut r, DELTAS, 0x100 / 4);
                ffill(c, &mut r, MATRIX, 0x80 / 4);
                slot(c, &mut r, VT, SLOT_NODE_MATRIX, N_NODE_MATRIX);
                slot(c, &mut r, VT, SLOT_NODE_TABLE, N_NODE_TABLE);
                put32(c, OBJ + AO_VTABLE, VT);
                put32(c, OBJ + AO_DELTAS, DELTAS);
                put32(c, OBJ + AO_STALE, (seed / 4) % 2);
                let bone = [-1i32, 0, 1, 2][(seed % 4) as usize];
                put32(c, BODY + BODY_BONE, bone as u32);
                let anim = r.next_u32();
                put32(c, BODY + BODY_ANIM, anim);
                put32(
                    c,
                    OBJ + AO_SELECTED,
                    if seed % 3 == 0 { anim } else { anim ^ 0x10 },
                );
                if seed % 6 == 0 {
                    put32(c, CFG2 + C2_MV42_ADDR, BODY + BODY_BONE);
                    put32(c, CFG2 + C2_MV42_VAL, 1);
                }
                c.g[A0][0] = OBJ as u64;
                c.g[A1][0] = BODY as u64;
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
            },
            drop_node_position,
            &[],
        );
    }

    // --- AnimObject_ComputeNodeVelocities. ----------------------------------------------------
    // Branches: the pre-update slot called and not (`+0x26` bit 0), node counts 0, 1, 2, 3, 4 and
    // a negative count (no pass), inactive nodes (the delta entry is only cleared), active nodes
    // with and without a parent bone (parent index below the node), a derivative and a sine/cosine
    // pair written by their fakes, and a rate word from 0 to 99. The first slot call keeps the
    // old stale `a1`..`a3`, which the typed side drops (arguments past the typed side's last
    // nonzero one are not compared).

    #[test]
    fn anim_object_compute_node_velocities_boundary() {
        fakes::boundary(
            ssx3_ee::s11::f_0034e798__generated,
            a_anim_object_compute_node_velocities,
            200,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x0034_e798, 0);
                c.pc = 0x0034_e798;
                node_setup(c, seed);
                fill(c, &mut r, OBJ, 0x100 / 4);
                c.bus.write16(OBJ + AO_FLAGS, (seed % 2) as u16);
                put32(c, OBJ + AO_TIME, r.f32(1.0));
                put32(c, OBJ + AO_BASE + AO_MODEL_FROM_BASE, MODEL_V);
                put32(c, MODEL_V + MODEL_DEFS, DEFS_V);
                let count = if seed % 11 == 10 {
                    0xffff_fffe
                } else {
                    (seed / 2) % 5
                };
                put32(c, DEFS_V + DEFS_COUNT, count);
                put32(c, DEFS_V + DEFS_ENTRIES, ENTRIES);
                for i in 0..4u32 {
                    let parent = if i == 0 || r.next_u32() % 3 == 0 {
                        0xffff_ffff
                    } else {
                        r.next_u32() % i
                    };
                    put32(c, ENTRIES + ENTRY_STRIDE * i + ENTRY_PARENT, parent);
                    let active = (r.next_u32() % 4 != 0) as u32;
                    put32(c, ENTRIES + ENTRY_STRIDE * i + ENTRY_ACTIVE, active);
                }
                put32(c, OBJ + AO_MATS, MATS);
                put32(c, OBJ + AO_NODES, NODES);
                put32(c, OBJ + AO_DELTAS, DELTAS);
                ffill(c, &mut r, MATS, 0x100 / 4);
                ffill(c, &mut r, DELTAS, 0x100 / 4);
                ffill(c, &mut r, NODES, 0x140 / 4);
                slot(c, &mut r, VT, 0x198, N_PRE_UPDATE);
                slot(c, &mut r, VT, 0x1a8, N_SPEED);
                put32(c, OBJ + AO_VTABLE, VT);
                put32(c, GAME_GP.wrapping_add(GP_APP), APP);
                put32(c, APP + APP_RATE, r.next_u32() % 100);
                put32(c, GAME_GP.wrapping_sub(0x2aa4), DEG_TO_RAD_BITS);
                crate::difftest::put_vec(
                    c,
                    ZERO_QUAD,
                    [r.f32(2.0), r.f32(2.0), r.f32(2.0), r.f32(2.0)],
                );
                c.g[A0][0] = OBJ as u64;
                // The old body passes its stale `a3` to the derivative; the typed side zeroes it.
                c.g[A3][0] = 0;
            },
        );
    }

    // --- Floating_ctor_2. ---------------------------------------------------------------------
    // Branches: `hasInfo` zero and nonzero (`Floating_AllocBoundBox` runs), the model pointer
    // replaced by the bound-box fake (re-read for the frame count), mesh counts 0, 1, 2, 7, a
    // negative and a wrapping one, allocation answers with upper words, the flag halfword changed
    // by the allocation fake (re-read before `|= 1`), `this` with an upper word, and the stream
    // as a 64-bit lane with garbage in the upper word. The `ModObj_ctor_2` call gets `a3 = 0`
    // (the old body leaves a stale `a3`).

    pair!(
        old_floating_ctor_2,
        new_floating_ctor_2,
        ssx3_ee::s11::f_0034ed88__generated,
        a_floating_ctor_2
    );

    #[test]
    fn floating_ctor_2_boundary() {
        fakes::boundary(old_floating_ctor_2, new_floating_ctor_2, 120, &|c, seed| {
            let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x0034_ed88, 0);
            c.pc = 0x0034_ed88;
            node_setup(c, seed);
            fill(c, &mut r, OBJ, 0x100 / 4);
            put32(c, STREAM, STREAM + 0x100);
            slot(c, &mut r, STREAM + 0x100, STREAM_READ_SLOT, N_STREAM_READ);
            for m in [MODEL_F, MODEL_F2] {
                fill(c, &mut r, m, 0xa0 / 4);
                put32(c, m + MODEL_DEFS, DEFS_C);
            }
            let counts: [u32; 7] = [0, 1, 2, 7, 0xffff_ffff, 0x0200_0000, 0x0400_0000];
            put32(c, DEFS_C + DEFS_COUNT, counts[(seed % 7) as usize]);
            put32(c, OBJ + FN_MODEL, MODEL_F);
            let has_info = if seed % 2 == 0 { 0 } else { r.next_u32() | 1 };
            put32(c, CFG2 + C2_HAS_INFO, has_info);
            put64(c, CFG + CFG_CTOR_RET, full64(&mut r));
            put64(c, CFG + CFG_BBOX_RET, full64(&mut r));
            let alloc = match seed % 4 {
                0 => 0,
                1 => 0x0000_0001_0000_1000,
                2 => 0xdead_beef_1234_5678,
                _ => full64(&mut r),
            };
            put64(c, CFG + CFG_NEW_RET, alloc);
            if seed % 3 == 0 {
                put32(c, CFG + CFG_BBOX_MUT_ADDR, OBJ + FN_MODEL);
                put32(c, CFG + CFG_BBOX_MUT_VAL, MODEL_F2);
            }
            if seed % 4 == 0 {
                put32(c, CFG + CFG_NEW_MUT_ADDR, OBJ + 0x10);
                put32(c, CFG + CFG_NEW_MUT_VAL, r.next_u32());
            }
            let hi = if seed % 5 == 0 {
                0xdead_beef_0000_0000u64
            } else {
                0
            };
            c.g[A0][0] = if seed % 6 == 0 {
                0x8000_0000_0000_0000u64 | OBJ as u64
            } else {
                OBJ as u64
            };
            c.g[A1][0] = pick_full(&mut r, seed + 1);
            c.g[A2][0] = hi | STREAM as u64;
            c.g[A3][0] = 0;
        });
    }
}
