//! `splinemodifier` (object system), native (`docs/plans/single-loop.md`, cluster n22, list
//! `list-n22-object-splinemodifier-1`): the spline modifier's constructor, its intersect-info
//! body, the multi-spline modifier's destructor/instance allocation/update/step/reference
//! count and the three rail-list link helpers.
//!
//! The multi-spline modifier keeps its state in `MultiSplineModifier`. Its follower is
//! separate, and the node boxes (typed `tBoundBox` parts), instance matrices and debug colour
//! cross calls by pointer.
//!
//! `MultiSplineModifier_v11` (0x0035b418) is native since n47: its `0x40`-byte matrix buffer
//! (the old frame's `frame+0`, written by the virtual slot-43 method on the world
//! (`vt+0x158`, returning its matrix through the hidden `a0` pointer) and passed on as `a3` to
//! the slot-93 hit test (`vt+0x2e8`)) is a four-quadword frame cell lent to those two virtual
//! calls (accepted bridge: both targets are register-level virtuals with no owned core; typed
//! code never reads the matrix).
//!
//! Floats: scalar arithmetic (`mul_s`, `div_s`, `sqrt_s`, `add_s`, `sub_s`, `neg_s`, `abs_s`,
//! comparisons) uses [`FpuF32`] in the old operation order; VU0 vector arithmetic uses
//! [`VuF32`] with the same add/sub/mul/madd/msub/rsqrt operation order. VU0 register/FMAC
//! leftovers are not reproduced (no consumer is known; the boundary oracle compares RAM and
//! calls). `MultiSplineModifier_v24` copies the old element box into a typed-filled `0xc0`-byte
//! scratch frame and lends it to its one `SpatialHash_Update` call (accepted Rule 4 bridge);
//! `SplineModifier_ctor_2` reads the `D_004FF120` quad from guest memory and the two gp-relative
//! `.lit4` constants are read from guest memory as the old bodies do.
//!
//! Typed state (area `ob`, list O3-2): `SplineModifier_ctor_2` adopts the modifier's own words
//! ([`SplineModifier`]) and its cursor ([`SplineCursor`] at `+0xd8`) once the stream and the
//! path loader have written them; `SplineModifier_v22` reads them typed. The multi-spline
//! modifier's cursor (`+0x48`) is read through [`read_cursor`]. List O4-2: `SplineModifier_ctor_2`
//! adopts the box (`+0x10`, `obj_node::BoundBox`) with the modifier, and `MultiSplineModifier_v24`
//! writes and reads the node boxes (`node + 0x30`, adopted by `MultiSplineModifier_AllocArrays`)
//! typed. The transform matrix (`+0x60`, read by the native renderer), the debug colour and the
//! node instances stay guest.
//!
//! Not reproduced on purpose: cycle charges; guest stack frames and saved registers (apart from
//! the `v24` scratch frame and the `v11` matrix cell); the old VU0/FPU register leftovers; stale
//! argument registers for callees that ignore them; the event back-edges of the loops (native
//! code charges no cycles, so no event becomes due inside them). Kernel services: none. No other
//! function is held out of `TYPED`.

use crate::abi::{arg, arg64, farg};
use crate::call::{JOB_RA, Unwound, call_ptr, gcall, gvcall};
use crate::ps2f::{FpuF32, VuF32, floats, lanes};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::obj_node::{
    MODIFIER_BOX_AT, NODE_BOX_AT, adopt_box, mod_link_next, mod_link_prev, read_box,
    set_mod_link_next, set_mod_link_prev, with_box, with_mod_link,
};
use ssx3_game_base::world_tables::{adopt_words, set_table_word, table_word};
use ssx3_game_intersect::transform_modifiers::{
    MULTI_CURSOR_AT, MultiSplineModifier, SPLINE_CURSOR_AT, SplineCursor, SplineModifier,
    adopt_spline_modifier, read_cursor, read_spline_modifier, with_cursor, with_spline_modifier,
};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const CSPLINE_READ_FROM_REPLAY_FRAME: u32 = 0x0034_5570;
const MULTI_SPLINE_REMOVE_NODES: u32 = 0x0035_a780;
const EA_MEM_FREE: u32 = 0x0031_7e98;
const GET_INSTANCE_MAN: u32 = 0x002d_1ce0;
const INSTANCES_MAN_FREE: u32 = 0x0035_1260;
const INSTANCES_MAN_ALLOC: u32 = 0x0035_1170;
const BUILTIN_DELETE: u32 = 0x0031_7e50;
const WORLD_GET_SECONDS_PER_TICK: u32 = 0x002d_1c70;
const WORLD_GET_NASH: u32 = 0x002d_1be0;
const SPATIAL_HASH_UPDATE: u32 = 0x0032_91e0;
const MULTI_SPLINE_DEBUG_DRAW_PATH: u32 = 0x0034_5430;

// --- Guest data, constants and field offsets. -------------------------------------------------

/// Stream virtual slot `v02` (`{ i16 delta; i16; u32 fn }` at vtable `+0x10`).
const STREAM_V02_SLOT: u32 = 0x10;
/// `D_0048F250`: `cSplineModifier` vtable (`0x490000 - 0xdb0`).
const SPLINE_MODIFIER_VTABLE: u32 = 0x0048_f250;
/// `D_004FF120`: the initial 16-byte quad stored into `qB0` and `qC0`.
const SPLINE_MODIFIER_QUAD_INIT: u32 = 0x004f_f120;
/// `gp - 0x2a30`: the `1e-5` small-tangent threshold loaded by `SplineModifier_v22`.
const GP_SMALL_DIR: u32 = 0x2a30;
/// `gp - 0x2a28`: the speed conversion scale loaded by `MultiSplineModifier_SetSpeed`.
const GP_SPEED_SCALE: u32 = 0x2a28;

/// `cSplineModifier::Transform` (`+0x60`): the root matrix, read by the native renderer in guest
/// RAM.
const SM_TRANSFORM: u32 = 0x60;
/// `cSplineModifier` words the fixtures write (the typed [`SplineModifier`] fields).
#[cfg(test)]
const SM_VELOCITY: u32 = 0x48;
#[cfg(test)]
const SM_COMPLETE: u32 = 0x50;
#[cfg(test)]
const SM_START: u32 = 0x54;
#[cfg(test)]
const SM_POS: u32 = 0xa0;
#[cfg(test)]
const SM_DIR: u32 = 0xb0;
#[cfg(test)]
const SM_DDIR: u32 = 0xc0;
#[cfg(test)]
const SM_X2: u32 = 0xd0;
#[cfg(test)]
const SM_Y2: u32 = 0xd4;

// The intersect body (`{ pos, f10, vel, rot }`).
const BODY_POS: u32 = 0x00;
const BODY_VEL: u32 = 0x20;
const BODY_ROT: u32 = 0x30;

// `MultiSplineModifier` fields.
const MS_VTABLE: u32 = 0x00;
const MS_ELEM_SIZE: u32 = 0x60;
/// The node's box maximum (`NODE_BOX_AT + 0x10`), handed to the hit test by address.
const MS_ELEM_BOX_MAX: u32 = 0x40;
const MS_INST_POS: u32 = 0x40;
const MS_INST_BOX_MIN: u32 = 0x60;
const MS_INST_BOX_MAX: u32 = 0x6c;

/// `D_0048F168`: the `MultiSplineModifier` vtable.
const MULTI_SPLINE_VTABLE: u32 = 0x0048_f168;
/// `D_004913F8`: the vtable installed by the destructor before the delete.
const MULTI_SPLINE_VTABLE_DELETED: u32 = 0x0049_13f8;

/// `cMultiSplineModifier::Colour` (`+0x20`), passed by address to the path draw beside the cursor.
const MS_COLOUR: u32 = 0x20;
/// `gp + 0x2a90`: the world object; its vtable at `+0x10d8` (slot 43 returns the view matrix
/// through a hidden pointer, slot 93 is the box hit test).
const GP_WORLD: u32 = 0x2a90;
const WORLD_VTABLE: u32 = 0x10d8;
const WORLD_SLOT_MATRIX: u32 = 43;
const WORLD_SLOT_HIT_TEST: u32 = 93;
/// The element's world-space box (`boxes[i]`: minimum `+0x30`, maximum `+0x40`); the model's
/// object (`model+0xc`), whose vtable (`+0xc`) slot 33 places the instance (`insts[i]+0x10`, mode)
/// and slot 5 sets the draw flags (`0x420` when the box hit test answers non-zero, else `0x400`).
const MODEL_OBJECT: u32 = 0x0c;
const OBJECT_VTABLE: u32 = 0x0c;
const OBJECT_SLOT_PLACE: u32 = 33;
const OBJECT_SLOT_FLAGS: u32 = 5;
const INSTANCE_MATRIX: u32 = 0x10;
const FLAGS_HIT: u32 = 0x420;
const FLAGS_MISS: u32 = 0x400;

/// Vtable slot 3 (callback invoked while dirty) and its `{delta, fn}` entry.
const VTABLE_DIRTY_SLOT: u32 = 0x18;

/// `cRailLink` fields (`ModLink`: `next` `+0x00`, `prev` `+0x04`), for the fixtures.
#[cfg(test)]
const LINK_NEXT: u32 = 0x00;
#[cfg(test)]
const LINK_PREV: u32 = 0x04;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.bus.read32(a)
}

#[inline]
fn rdf(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(rd32(c, a))
}

#[inline]
fn gp_minus(c: &Cpu, off: u32) -> u32 {
    (c.g[GP][0] as u32).wrapping_sub(off)
}

fn rdq(c: &mut Cpu, a: u32) -> [VuF32; 4] {
    let q = c.bus.read128(a);
    [
        VuF32(q as u32),
        VuF32((q >> 32) as u32),
        VuF32((q >> 64) as u32),
        VuF32((q >> 96) as u32),
    ]
}

fn wrq(c: &mut Cpu, a: u32, v: [VuF32; 4]) {
    let q = (v[0].0 as u128)
        | ((v[1].0 as u128) << 32)
        | ((v[2].0 as u128) << 64)
        | ((v[3].0 as u128) << 96);
    c.bus.write128(a, q);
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

/// Run `f` in a scratch frame of `bytes` bytes below `sp`; `sp` is restored when `f` completes
/// normally and left lowered when it unwinds (the old prologue/epilogue).
fn with_frame<T>(c: &mut Cpu, bytes: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let stack = c.g[SP][0];
    let base = (stack as u32).wrapping_sub(bytes);
    c.g[SP][0] = sx(base);
    let r = f(c, base);
    if r.is_ok() {
        c.g[SP][0] = stack;
    }
    r
}

// --- SplineModifier_ctor_2 (0x003595d8). -------------------------------------------------------

/// `SplineModifier* SplineModifier_ctor_2(SplineModifier* self, Stream* stream)` (0x3595d8,
/// `cSplineModifier(cBxReplayFrame*)`): install the vtable, reset the cursor (`Spline`, `+0xd8`),
/// let the stream's `v02` write the 0x50-byte replay state (`+0x10`: the box and the modifier's
/// words), load the cursor from the replay frame, then adopt the modifier, its box (`+0x10`, a
/// `BoundBox`) and its cursor and
/// set `Dir` and `DDir` to the initial quad (`D_004FF120`), `RootTransformDirty` to 1 and
/// `X2`/`Y2` to 0; returns the whole incoming `self`.
pub fn spline_modifier_ctor_2(c: &mut Cpu, this: u64, stream: u64) -> R<u64> {
    let this_lo = this as u32;
    let stream_lo = stream as u32;
    let cursor = this_lo.wrapping_add(SPLINE_CURSOR_AT);
    c.sw(this_lo, SPLINE_MODIFIER_VTABLE as u64);
    with_cursor(c, cursor, SplineCursor::reset);
    // stream->v02(self + 0x10, 0x50)
    let vt = rd32(c, stream_lo);
    let delta = c.lh(vt.wrapping_add(STREAM_V02_SLOT)) as u32;
    let target = rd32(c, vt.wrapping_add(STREAM_V02_SLOT + 4));
    let recv = sx(stream_lo.wrapping_add(delta));
    call_full(
        c,
        target,
        [recv, sx(this_lo.wrapping_add(0x10)), 0x50, 0, 0, 0, 0, 0],
    )?;
    // Spline.readFromReplayFrame(stream)
    call_full(
        c,
        CSPLINE_READ_FROM_REPLAY_FRAME,
        [sx(cursor), stream, 0, 0, 0, 0, 0, 0],
    )?;
    // Every raw writer of the modifier's words, its box and its cursor has run: typed from here on.
    adopt_spline_modifier(c, this_lo);
    adopt_box(c, this_lo.wrapping_add(MODIFIER_BOX_AT));
    // The quad is read-only data (the old body copies it twice, around the flag store).
    let quad = rdq(c, SPLINE_MODIFIER_QUAD_INIT).map(|l| f32::from_bits(l.0));
    with_spline_modifier(c, this_lo, |m| {
        m.dir = quad;
        m.root_transform_dirty = 1;
        m.ddir = quad;
        m.x2 = 0.0;
        m.y2 = 0.0;
    });
    Ok(this)
}

// --- SplineModifier_v22 (0x00359cf8). ----------------------------------------------------------

/// `void SplineModifier_v22(SplineModifier* self, Body* body)` (0x359cf8,
/// `updateIntersectInfo`): turn the spline point's tangent/curvature terms into velocity and
/// angular velocity and add them into the body's `vel` (`+0x20`) and `rot` (`+0x30`). Early-out
/// when not started or complete. The modifier's words are read typed (one read: the body's
/// stores come last); the transform matrix (`+0x60`) is read in guest RAM.
pub fn spline_modifier_v22(c: &mut Cpu, this: u32, body: u32) {
    let (start, complete, pos, dir, ddir, x2, y2, velocity) =
        read_spline_modifier(c, this, |m: &SplineModifier| {
            (
                m.start, m.complete, m.pos, m.dir, m.ddir, m.x2, m.y2, m.velocity,
            )
        });
    if start == 0 || complete != 0 {
        return;
    }
    let fpu = |x: f32| FpuF32(x.to_bits());
    let vu = |v: [f32; 4]| v.map(|x| VuF32(x.to_bits()));
    let eps_addr = gp_minus(c, GP_SMALL_DIR);
    let eps = rdf(c, eps_addr);
    let dir_x = fpu(dir[0]);
    let (a, b) = if eps.lt(dir_x.abs()) {
        let c4 = fpu(ddir[1]);
        let c0 = fpu(ddir[0]);
        let d0 = fpu(x2);
        let d4 = fpu(y2);
        let dir_y = fpu(dir[1]);
        let dir_z = fpu(dir[2]);
        let f7 = c4.div(dir_x);
        let sum = d0 + d4;
        let f4 = dir_y * c0;
        let f2 = dir_z * (c0 + c4);
        let f4 = f4.div(d0);
        let f2 = f2.div(sum);
        let f8 = (-d0).div(sum);
        let f5 = FpuF32::ONE.div(sum.sqrt());
        let c8 = fpu(ddir[2]);
        let f7 = f7 - f4;
        let f1 = c8 - f2;
        (f5 * f1, f8 * f7)
    } else {
        (FpuF32::ZERO, FpuF32::ZERO)
    };

    // VU0 normalize(dir): squares, ACC.x = x^2 + y^2 + z^2 + w^2, Q = 1/sqrt(x^2+y^2+z^2+w^2),
    // result = dir * Q in all four lanes. VF0.w is 1.0 in the VU.
    let dir = vu(dir);
    let vf4 = [
        dir[0] * dir[0],
        dir[1] * dir[1],
        dir[2] * dir[2],
        dir[3] * dir[3],
    ];
    let one = VuF32::ONE;
    let acc_x = vf4[0] + vf4[1];
    let acc_x = VuF32::madd(acc_x, one, vf4[2]);
    let dot = VuF32::madd(acc_x, one, vf4[3]);
    let q = VuF32::rsqrt(one, dot);
    let norm = [dir[0] * q, dir[1] * q, dir[2] * q, dir[3] * q];
    let speed_vu = VuF32(velocity.to_bits());
    let vel = [
        norm[0] * speed_vu,
        norm[1] * speed_vu,
        norm[2] * speed_vu,
        norm[3] * speed_vu,
    ];

    // w = (0, a * speed, b * speed, 0) with FPU multiplies, then w = mat * w in VU order.
    let speed_fpu = fpu(velocity);
    let wy = a * speed_fpu;
    let wz = b * speed_fpu;
    let w = [VuF32::ZERO, VuF32(wy.0), VuF32(wz.0), VuF32::ZERO];
    let mat = [
        rdq(c, this.wrapping_add(SM_TRANSFORM)),
        rdq(c, this.wrapping_add(SM_TRANSFORM + 0x10)),
        rdq(c, this.wrapping_add(SM_TRANSFORM + 0x20)),
        rdq(c, this.wrapping_add(SM_TRANSFORM + 0x30)),
    ];
    let mut acc = [VuF32::ZERO; 4];
    for l in 0..4 {
        acc[l] = mat[0][l] * w[0];
    }
    for l in 0..4 {
        acc[l] = VuF32::madd(acc[l], mat[1][l], w[1]);
    }
    for l in 0..4 {
        acc[l] = VuF32::madd(acc[l], mat[2][l], w[2]);
    }
    let w_res: [VuF32; 4] = std::array::from_fn(|l| VuF32::madd(acc[l], mat[3][l], w[3]));

    // d = body->pos - self->pos; v = vel + (d x w); body->vel += v; body->rot += w.
    let body_pos = rdq(c, body.wrapping_add(BODY_POS));
    let origin = vu(pos);
    let d: [VuF32; 4] = std::array::from_fn(|l| body_pos[l] - origin[l]);
    let acc_x = d[1] * w_res[2];
    let acc_y = d[2] * w_res[0];
    let acc_z = d[0] * w_res[1];
    let cross = [
        VuF32::msub(acc_x, w_res[1], d[2]),
        VuF32::msub(acc_y, w_res[2], d[0]),
        VuF32::msub(acc_z, w_res[0], d[1]),
        VuF32::ZERO,
    ];
    let add: [VuF32; 4] = std::array::from_fn(|l| vel[l] + cross[l]);
    let old_vel = rdq(c, body.wrapping_add(BODY_VEL));
    let new_vel = std::array::from_fn(|l| old_vel[l] + add[l]);
    wrq(c, body.wrapping_add(BODY_VEL), new_vel);
    let old_rot = rdq(c, body.wrapping_add(BODY_ROT));
    let new_rot = std::array::from_fn(|l| old_rot[l] + w_res[l]);
    wrq(c, body.wrapping_add(BODY_ROT), new_rot);
}

// --- MultiSplineModifier_v01 (0x0035a250). -----------------------------------------------------

/// `void MultiSplineModifier::~MultiSplineModifier(self, flags)` (0x35a250): install the base
/// vtable, remove the node instances, free the node and data arrays, release every instance,
/// free the instance array, install the final vtable and, when bit 0 of `flags` is set, delete
/// the object.
pub fn multisplinemodifier_v01(c: &mut Cpu, this_full: u64, flags_full: u64) -> R<()> {
    let this = this_full as u32;
    c.sw(this, MULTI_SPLINE_VTABLE as u64);
    call_full(
        c,
        MULTI_SPLINE_REMOVE_NODES,
        [this_full, 0, 0, 0, 0, 0, 0, 0],
    )?;
    let nodes_full = sx(c.read_object(this, |m: &MultiSplineModifier| m.anim_mats));
    if nodes_full != 0 {
        call_full(c, EA_MEM_FREE, [nodes_full, 0, 0, 0, 0, 0, 0, 0])?;
    }
    let data_full = sx(c.read_object(this, |m: &MultiSplineModifier| m.nodes));
    if data_full != 0 {
        call_full(c, EA_MEM_FREE, [data_full, 0, 0, 0, 0, 0, 0, 0])?;
    }
    let keep = (flags_full & 1) != 0;
    let count = c.read_object(this, |m: &MultiSplineModifier| m.count) as i64;
    if count > 0 {
        let mut i: i32 = 0;
        loop {
            let man = call_full(c, GET_INSTANCE_MAN, [0; 8])?;
            let insts = c.read_object(this, |m: &MultiSplineModifier| m.node_instances);
            let slot = ((i as u32) << 2).wrapping_add(insts);
            i = i.wrapping_add(1);
            let inst = sx(table_word(c, slot));
            call_full(c, INSTANCES_MAN_FREE, [man, inst, 0, 0, 0, 0, 0, 0])?;
            let count_now = c.read_object(this, |m: &MultiSplineModifier| m.count) as i64;
            let more = (i as i64) < count_now;
            if !more {
                break;
            }
        }
    }
    let insts_full = sx(c.read_object(this, |m: &MultiSplineModifier| m.node_instances));
    if insts_full != 0 {
        call_full(c, EA_MEM_FREE, [insts_full, 0, 0, 0, 0, 0, 0, 0])?;
    }
    c.sw(this, MULTI_SPLINE_VTABLE_DELETED as u64);
    if keep {
        call_full(c, BUILTIN_DELETE, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    }
    Ok(())
}

// --- MultiSplineModifier_AllocNodeInstances (0x0035a3f0). --------------------------------------

/// `void MultiSplineModifier_AllocNodeInstances(MultiSplineModifier* self)` (0x35a3f0):
/// allocate one instance per element (`count` at `+4`) and store each pointer into the
/// instance array at `+0x44`.
pub fn multi_spline_modifier_alloc_node_instances(c: &mut Cpu, this: u32) -> R<()> {
    let count = c.read_object(this, |m: &MultiSplineModifier| m.count) as i64;
    if count > 0 {
        let mut i: i32 = 0;
        loop {
            let man = call_full(c, GET_INSTANCE_MAN, [0; 8])?;
            let inst = call_full(c, INSTANCES_MAN_ALLOC, [man, 0, 0, 0, 0, 0, 0, 0])?;
            let insts = c.read_object(this, |m: &MultiSplineModifier| m.node_instances);
            let slot = ((i as u32) << 2).wrapping_add(insts);
            i = i.wrapping_add(1);
            set_table_word(c, slot, inst as u32);
            let count_now = c.read_object(this, |m: &MultiSplineModifier| m.count) as i64;
            let more = (i as i64) < count_now;
            if !more {
                break;
            }
        }
    }
    // The loop was the last raw writer of the array: the typed copy owns it from here.
    let insts = c.read_object(this, |m: &MultiSplineModifier| m.node_instances);
    adopt_words(c, insts);
    Ok(())
}

// --- MultiSplineModifier_SetSpeed (0x0035a550). ------------------------------------------------

/// `void MultiSplineModifier_SetSpeed(MultiSplineModifier* self, float speed)` (0x35a550):
/// store `speed * <gp-relative scale>` into `self + 0x14`.
pub fn multi_spline_modifier_set_speed(c: &mut Cpu, this: u32, speed: FpuF32) {
    let scale_addr = gp_minus(c, GP_SPEED_SCALE);
    let scale = rdf(c, scale_addr);
    let v = speed * scale;
    c.with_view(this, |m: &mut MultiSplineModifier| {
        m.speed = f32::from_bits(v.0)
    });
}

// --- MultiSplineModifier_Update (0x0035a560). ---------------------------------------------------

/// `void MultiSplineModifier_Update(MultiSplineModifier* self)` (0x35a560): advance `+0x10` by
/// `+0x14 * World_GetSecondsPerTick()`, wrapping into `[0, length)` (the cursor's path length,
/// `+0x54`), then set the dirty word `+0x30` to 1. Returns the old body's `v0` (always 1).
pub fn multi_spline_modifier_update(c: &mut Cpu, this: u32) -> R<u64> {
    let _ = call_full(c, WORLD_GET_SECONDS_PER_TICK, [0; 8])?;
    let dt = FpuF32(c.f[0]);
    let len = read_cursor(c, this.wrapping_add(MULTI_CURSOR_AT), SplineCursor::length);
    let m = c.object::<MultiSplineModifier>(this);
    let t = FpuF32(m.distance.to_bits()) + FpuF32(m.speed.to_bits()) * dt;
    let distance = if t.lt(FpuF32::ZERO) {
        t + len
    } else if len.le(t) {
        t - len
    } else {
        t
    };
    m.distance = f32::from_bits(distance.0);
    m.dirty = 1;
    Ok(1)
}

// --- MultiSplineModifier_v24 (0x0035a918). ----------------------------------------------------

/// `void MultiSplineModifier_v24(MultiSplineModifier* self)` (0x35a918): invoke the dirty
/// callback (vtable slot 3) when `+0x30` is set, then for every element `1..count` rebuild its
/// world-space box (the node's typed `tBoundBox` at `+0x30`) from the instance position
/// (`+0x40`) and radius (`+0x18`), notify `SpatialHash_Update` with the new box and the old box
/// copy, and copy the new min/max into the instance (`+0x60`/`+0x6c`, guest: #403). It reads no
/// path vectors.
pub fn multi_spline_modifier_v24(c: &mut Cpu, this: u32) -> R<()> {
    if c.read_object(this, |m: &MultiSplineModifier| m.dirty) != 0 {
        let vt = rd32(c, this.wrapping_add(MS_VTABLE));
        let delta = c.lh(vt.wrapping_add(VTABLE_DIRTY_SLOT)) as u32;
        let target = rd32(c, vt.wrapping_add(VTABLE_DIRTY_SLOT + 4));
        let recv = sx(this.wrapping_add(delta));
        call_full(c, target, [recv, 0, 0, 0, 0, 0, 0, 0])?;
    }
    if c.read_object(this, |m: &MultiSplineModifier| m.count) <= 1 {
        return Ok(());
    }
    with_frame(c, 0xc0, |c, frame| {
        let mut i: i32 = 1;
        loop {
            let offset = (i as u32).wrapping_mul(MS_ELEM_SIZE);
            let s2 = (i as u32) << 2;
            let (boxes, radius, insts) = c.read_object(this, |m: &MultiSplineModifier| {
                (m.nodes, VuF32(m.radius.to_bits()), m.node_instances)
            });
            i = i.wrapping_add(1);
            // The node's box: a `tBoundBox` keyed at `node + 0x30` (adopted by `AllocArrays`).
            let bx = boxes.wrapping_add(offset).wrapping_add(NODE_BOX_AT);
            let inst_slot = insts.wrapping_add(s2);
            // Save the old box for the spatial-hash update.
            let (old_min, old_max) = read_box(c, bx, |b| (lanes(b.min), lanes(b.max)));
            wrq(c, frame, old_min);
            wrq(c, frame.wrapping_add(0x10), old_max);
            let ext = [radius, radius, radius, VuF32::ZERO];
            // box.min = instPos(i) - ext
            let inst1 = table_word(c, inst_slot);
            let pos1 = rdq(c, inst1.wrapping_add(MS_INST_POS));
            let min: [VuF32; 4] = std::array::from_fn(|l| pos1[l] - ext[l]);
            with_box(c, bx, |b| b.min = floats(min));
            // Read the instance and its position again after the store.
            let inst2 = table_word(c, inst_slot);
            let pos2 = rdq(c, inst2.wrapping_add(MS_INST_POS));
            let max: [VuF32; 4] = std::array::from_fn(|l| pos2[l] + ext[l]);
            with_box(c, bx, |b| b.max = floats(max));
            // Instance pointer for the update, then World_GetNash().
            let inst_full = sx(table_word(c, inst_slot));
            let nash = call_full(c, WORLD_GET_NASH, [0; 8])?;
            let boxes3 = c.read_object(this, |m: &MultiSplineModifier| m.nodes);
            let new_box = boxes3.wrapping_add(offset).wrapping_add(NODE_BOX_AT);
            call_full(
                c,
                SPATIAL_HASH_UPDATE,
                [nash, 0, inst_full, sx(new_box), sx(frame), 0, 0, 0],
            )?;
            // Copy the box min into instance +0x60/+0x64/+0x68.
            let (boxes4, insts4) =
                c.read_object(this, |m: &MultiSplineModifier| (m.nodes, m.node_instances));
            let bx4 = boxes4.wrapping_add(offset).wrapping_add(NODE_BOX_AT);
            let min = read_box(c, bx4, |b| b.min.map(f32::to_bits));
            let inst4 = table_word(c, insts4.wrapping_add(s2));
            for (k, v) in min.into_iter().take(3).enumerate() {
                c.sw(inst4.wrapping_add(MS_INST_BOX_MIN + 4 * k as u32), v as u64);
            }
            // Copy the box max into instance +0x6c/+0x70/+0x74 (the box read again after the
            // instance stores).
            let max = read_box(c, bx4, |b| b.max.map(f32::to_bits));
            let inst5 = table_word(c, insts4.wrapping_add(s2));
            for (k, v) in max.into_iter().take(3).enumerate() {
                c.sw(inst5.wrapping_add(MS_INST_BOX_MAX + 4 * k as u32), v as u64);
            }
            let count_now = c.read_object(this, |m: &MultiSplineModifier| m.count) as i64;
            let more = (i as i64) < count_now;
            if !more {
                break;
            }
        }
        Ok(())
    })
}

// --- MultiSplineModifier_v11 (0x0035b418). -----------------------------------------------------

/// `void MultiSplineModifier_v11(MultiSplineModifier* self)` (0x35b418, `render`): invoke the
/// dirty callback (vtable slot 3) when `+0x30` is set; then for every element `1..count` ask the
/// world for its matrix (slot 43, into a frame cell) and run the box hit test (slot 93, box
/// `boxes[i]+0x30`/`+0x40`, that matrix). A hit test answering exactly `1` does nothing more;
/// otherwise the model's object places the instance (`insts[i]+0x10`, mode at `+0x38`, slot 33)
/// and sets its draw flags (slot 5: `0x420` when the test answered non-zero, else `0x400`).
/// Finally, when `+0x1c` is set, draw the spline path (`0x345430(self+0x48, self+0x20)`).
pub fn multi_spline_modifier_v11(c: &mut Cpu, this: u32) -> R<()> {
    if c.read_object(this, |m: &MultiSplineModifier| m.dirty) != 0 {
        gvcall(c, this, MS_VTABLE, 3, &[])?;
    }
    let (model, count) = c.read_object(this, |m: &MultiSplineModifier| (m.instance, m.count));
    let object = rd32(c, model.wrapping_add(MODEL_OBJECT));
    let world_at = (c.g[GP][0] as u32).wrapping_add(GP_WORLD);
    let world = rd32(c, world_at);
    if count > 1 {
        with_frame(c, 0x40, |c, matrix| {
            let mut i: i32 = 1;
            loop {
                let vt = rd32(c, world.wrapping_add(WORLD_VTABLE));
                let boxes = c.read_object(this, |m: &MultiSplineModifier| m.nodes);
                let elem = boxes.wrapping_add((i as u32).wrapping_mul(MS_ELEM_SIZE));
                let hit_delta = c.lh(vt.wrapping_add(WORLD_SLOT_HIT_TEST * 8)) as u32;
                let matrix_delta = c.lh(vt.wrapping_add(WORLD_SLOT_MATRIX * 8)) as u32;
                let matrix_fn = rd32(c, vt.wrapping_add(WORLD_SLOT_MATRIX * 8 + 4));
                call_full(
                    c,
                    matrix_fn,
                    [
                        sx(matrix),
                        sx(world.wrapping_add(matrix_delta)),
                        0,
                        0,
                        0,
                        0,
                        0,
                        0,
                    ],
                )?;
                let hit_fn = rd32(c, vt.wrapping_add(WORLD_SLOT_HIT_TEST * 8 + 4));
                let hit = call_full(
                    c,
                    hit_fn,
                    [
                        sx(world.wrapping_add(hit_delta)),
                        sx(elem.wrapping_add(NODE_BOX_AT)),
                        sx(elem.wrapping_add(MS_ELEM_BOX_MAX)),
                        sx(matrix),
                        0,
                        0,
                        0,
                        0,
                    ],
                )?;
                if hit != 1 {
                    let (insts, mode) = c.read_object(this, |m: &MultiSplineModifier| {
                        (m.node_instances, m.anim_mats)
                    });
                    let item = table_word(c, insts.wrapping_add((i as u32) << 2));
                    gvcall(
                        c,
                        object,
                        OBJECT_VTABLE,
                        OBJECT_SLOT_PLACE,
                        &[item.wrapping_add(INSTANCE_MATRIX), mode],
                    )?;
                    let mode = c.read_object(this, |m: &MultiSplineModifier| m.anim_mats);
                    let flags = if hit == 0 { FLAGS_MISS } else { FLAGS_HIT };
                    gvcall(c, object, OBJECT_VTABLE, OBJECT_SLOT_FLAGS, &[mode, flags])?;
                }
                i = i.wrapping_add(1);
                if i >= c.read_object(this, |m: &MultiSplineModifier| m.count) {
                    return Ok(());
                }
            }
        })?;
    }
    if c.read_object(this, |m: &MultiSplineModifier| m.draw_path) != 0 {
        gcall(
            c,
            MULTI_SPLINE_DEBUG_DRAW_PATH,
            [
                this.wrapping_add(MULTI_CURSOR_AT),
                this.wrapping_add(MS_COLOUR),
            ],
        )?;
    }
    Ok(())
}

// --- MultiSplineModifier_Release (0x0035aae0). ------------------------------------------------

/// `void* MultiSplineModifier_Release(MultiSplineModifier* self)` (0x35aae0): decrement the
/// focus/reference count at `+0x34`, store it back and return the sign-extended new value.
pub fn multi_spline_modifier_release(c: &mut Cpu, this: u32) -> u64 {
    c.with_view(this, |m: &mut MultiSplineModifier| {
        m.focus_count = m.focus_count.wrapping_sub(1);
        sx(m.focus_count)
    })
}

// --- Rail modifier list helpers. ---------------------------------------------------------------

/// `void RailModifier_ListPushFront(cRailLink* list, cRailLink* item)` (0x35b670): insert `item`
/// at the head of `list` (the head is `list->next`). `list->next` is read again after the stores,
/// as the old body does: `item` may be the list or its head.
pub fn rail_modifier_list_push_front(c: &mut Cpu, list: u32, item: u32) {
    let head = mod_link_next(c, list);
    if head != 0 {
        set_mod_link_prev(c, head, item);
    }
    set_mod_link_prev(c, item, list);
    let head = mod_link_next(c, list);
    set_mod_link_next(c, item, head);
    set_mod_link_next(c, list, item);
}

/// `void RailModifier_ListPushBack(cRailLink* link, cRailLink* item)` (0x35b690): follow `next`
/// from `link` to the tail and append `item` there.
pub fn rail_modifier_list_push_back(c: &mut Cpu, link: u32, item: u32) {
    let mut tail = link;
    loop {
        let next = mod_link_next(c, tail);
        if next == 0 {
            break;
        }
        tail = next;
    }
    set_mod_link_next(c, item, 0);
    set_mod_link_prev(c, item, tail);
    set_mod_link_next(c, tail, item);
}

/// `void RailModifier_ListUnlink(cRailLink* link)` (0x35b6d0): unlink `link` from its list and
/// clear both its words. Each word is read again after the neighbour's store, as the old body
/// does: a neighbour may be `link` itself.
pub fn rail_modifier_list_unlink(c: &mut Cpu, link: u32) {
    let next = mod_link_next(c, link);
    if next != 0 {
        let prev = mod_link_prev(c, link);
        set_mod_link_prev(c, next, prev);
    }
    let prev = mod_link_prev(c, link);
    if prev != 0 {
        let next = mod_link_next(c, link);
        set_mod_link_next(c, prev, next);
    }
    with_mod_link(c, link, |l| {
        l.prev = 0;
        l.next = 0;
    });
}

// --- Adapters. ---------------------------------------------------------------------------------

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

fn a_multi_spline_modifier_v11(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = multi_spline_modifier_v11(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_spline_modifier_ctor_2(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = spline_modifier_ctor_2(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_spline_modifier_v22(c: &mut Cpu) {
    spline_modifier_v22(c, arg(c, 0), arg(c, 1));
    c.pc = c.g[RA][0] as u32;
}

fn a_multisplinemodifier_v01(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = multisplinemodifier_v01(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_multi_spline_modifier_alloc_node_instances(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = multi_spline_modifier_alloc_node_instances(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_multi_spline_modifier_set_speed(c: &mut Cpu) {
    multi_spline_modifier_set_speed(c, arg(c, 0), farg(c, 0));
    c.pc = c.g[RA][0] as u32;
}

fn a_multi_spline_modifier_update(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = multi_spline_modifier_update(c, arg(c, 0));
    done_u64(c, ra, r);
}

fn a_multi_spline_modifier_v24(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = multi_spline_modifier_v24(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_multi_spline_modifier_release(c: &mut Cpu) {
    let v = multi_spline_modifier_release(c, arg(c, 0));
    c.g[V0][0] = v;
    c.pc = c.g[RA][0] as u32;
}

fn a_rail_modifier_list_push_front(c: &mut Cpu) {
    rail_modifier_list_push_front(c, arg(c, 0), arg(c, 1));
    c.pc = c.g[RA][0] as u32;
}

fn a_rail_modifier_list_push_back(c: &mut Cpu) {
    rail_modifier_list_push_back(c, arg(c, 0), arg(c, 1));
    c.pc = c.g[RA][0] as u32;
}

fn a_rail_modifier_list_unlink(c: &mut Cpu) {
    rail_modifier_list_unlink(c, arg(c, 0));
    c.pc = c.g[RA][0] as u32;
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0035_95d8,
        a_spline_modifier_ctor_2,
        "SplineModifier_ctor_2",
    ),
    (0x0035_9cf8, a_spline_modifier_v22, "SplineModifier_v22"),
    (
        0x0035_a250,
        a_multisplinemodifier_v01,
        "MultiSplineModifier_v01",
    ),
    (
        0x0035_a3f0,
        a_multi_spline_modifier_alloc_node_instances,
        "MultiSplineModifier_AllocNodeInstances",
    ),
    (
        0x0035_a550,
        a_multi_spline_modifier_set_speed,
        "MultiSplineModifier_SetSpeed",
    ),
    (
        0x0035_a560,
        a_multi_spline_modifier_update,
        "MultiSplineModifier_Update",
    ),
    (
        0x0035_a918,
        a_multi_spline_modifier_v24,
        "MultiSplineModifier_v24",
    ),
    (
        0x0035_aae0,
        a_multi_spline_modifier_release,
        "MultiSplineModifier_Release",
    ),
    (
        0x0035_b418,
        a_multi_spline_modifier_v11,
        "MultiSplineModifier_v11",
    ),
    (
        0x0035_b670,
        a_rail_modifier_list_push_front,
        "RailModifier_ListPushFront",
    ),
    (
        0x0035_b690,
        a_rail_modifier_list_push_back,
        "RailModifier_ListPushBack",
    ),
    (
        0x0035_b6d0,
        a_rail_modifier_list_unlink,
        "RailModifier_ListUnlink",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, Rng, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, V0};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::obj_node::adopt_mod_link;
    use ssx3_game_intersect::object_call_helpers::make_cursor_live;

    const MS_COUNT: u32 = 0x04;
    const MS_POS: u32 = 0x10;
    const MS_RATE: u32 = 0x14;
    const MS_RADIUS: u32 = 0x18;
    const MS_DIRTY: u32 = 0x30;
    const MS_REFS: u32 = 0x34;
    const MS_NODES: u32 = 0x38;
    const MS_DATA: u32 = 0x3c;
    const MS_INSTS: u32 = 0x44;
    const MS_MODEL: u32 = 0x40;
    const MS_DRAW_PATH: u32 = 0x1c;

    /// This module's gate word and magic (`target/gate/native/n22/gates.tsv` row `splinemodifier`).
    const GATE: u32 = DATA + 0x2e40;
    const MAGIC: u32 = 0x5e22_0035;

    const RESULT: u32 = DATA + 0x60000;
    const CFG: u32 = DATA + 0x60100;
    const CFG_SIZE: u32 = 0x200;

    // Fake configuration words (relative to CFG).
    const CFG_TICK_CNT: u32 = 0x00;
    const CFG_TICK_VALS: u32 = 0x10;
    const CFG_READ_FRAME_RET: u32 = 0x40;
    const CFG_INSTANCE_MAN_CNT: u32 = 0x48;
    const CFG_INSTANCE_MAN_RES: u32 = 0x50;
    const CFG_ALLOC_CNT: u32 = 0x90;
    const CFG_ALLOC_RES: u32 = 0x98;
    const CFG_NASH_RET: u32 = 0xe0;
    const CFG_J_OLD_BOX: u32 = 0x100;
    const CFG_J_NEW_BOX: u32 = 0x120;
    const CFG_HIT_CNT: u32 = 0x140;
    const CFG_HIT_RES: u32 = 0x148;

    // Fixture objects: DATA + 0x40000 .. 0x4ffff.
    const SELF: u32 = DATA + 0x40000;
    const STREAM: u32 = DATA + 0x40200;
    const VT: u32 = DATA + 0x40400;
    const BODY: u32 = DATA + 0x41000;
    const BOXES: u32 = DATA + 0x42000;
    const INSTS: u32 = DATA + 0x43000;
    const INST_A: u32 = DATA + 0x44000;
    const INST_B: u32 = DATA + 0x44100;
    const INST_C: u32 = DATA + 0x44200;
    const INST_D: u32 = DATA + 0x44300;
    const NODES: u32 = DATA + 0x45000;
    const DATA_BLOCK: u32 = DATA + 0x45100;
    const LINK: u32 = DATA + 0x48000;
    const NEXT_NODE: u32 = DATA + 0x48100;
    const PREV_NODE: u32 = DATA + 0x48200;
    const HEAD_NODE: u32 = DATA + 0x48300;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    fn full64(r: &mut Rng) -> u64 {
        ((r.next_u32() as u64) << 32) | r.next_u32() as u64
    }

    fn high_bits(r: &mut Rng, seed: u32) -> u64 {
        match seed % 4 {
            0 => 0,
            1 => 0xdead_beef_0000_0000,
            2 => 0xffff_ffff_0000_0000,
            _ => full64(r) & 0xffff_ffff_0000_0000,
        }
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write64(RESULT, 0);
        for i in 0..(CFG_SIZE / 4) {
            c.bus.write32(CFG + 4 * i, 0);
        }
        arm(c);
        r
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    fn next_ret(c: &mut Cpu, cnt: u32, res: u32) -> u64 {
        let n = c.bus.read32(CFG + cnt);
        c.bus.write32(CFG + cnt, n.wrapping_add(1));
        c.bus.read64(CFG + res + 8 * (n % 8))
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident |$c:ident| $body:expr;)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c, prev_cell($name), ssx3_ee::$shard::$gen);
                    }
                    $body
                    fakes::may_unwind($c);
                }
            )*

            fn arm(c: &mut Cpu) {
                $(
                    hook(
                        std::ptr::addr_of_mut!(ssx3_ee::$shard::$slot),
                        $name,
                        prev_cell($name),
                    );
                )*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_cspline_read_from_replay_frame s11 OVERRIDE_00345570 f_00345570__generated |c| {
            c.g[V0][0] = c.bus.read64(CFG + CFG_READ_FRAME_RET);
            c.pc = c.g[RA][0] as u32;
        };
        fake_remove_node_instances s11 OVERRIDE_0035A780 f_0035a780__generated |c| {
            c.g[V0][0] = 0;
            c.pc = c.g[RA][0] as u32;
        };
        fake_instances_man_free s11 OVERRIDE_00351260 f_00351260__generated |c| {
            c.g[V0][0] = 0;
            c.pc = c.g[RA][0] as u32;
        };
        fake_instances_man_alloc s11 OVERRIDE_00351170 f_00351170__generated |c| {
            c.g[V0][0] = next_ret(c, CFG_ALLOC_CNT, CFG_ALLOC_RES);
            c.pc = c.g[RA][0] as u32;
        };
        fake_ea_mem_free s10 OVERRIDE_00317E98 f_00317e98__generated |c| {
            c.g[V0][0] = 0;
            c.pc = c.g[RA][0] as u32;
        };
        fake_builtin_delete s10 OVERRIDE_00317E50 f_00317e50__generated |c| {
            c.g[V0][0] = 0;
            c.pc = c.g[RA][0] as u32;
        };
        fake_world_get_nash s09 OVERRIDE_002D1BE0 f_002d1be0__generated |c| {
            c.g[V0][0] = c.bus.read64(CFG + CFG_NASH_RET);
            c.pc = c.g[RA][0] as u32;
        };
        fake_world_get_seconds_per_tick s09 OVERRIDE_002D1C70 f_002d1c70__generated |c| {
            let n = c.bus.read32(CFG + CFG_TICK_CNT);
            c.bus.write32(CFG + CFG_TICK_CNT, n.wrapping_add(1));
            c.f[0] = c.bus.read32(CFG + CFG_TICK_VALS + 4 * (n % 8));
            c.g[V0][0] = 0;
            c.pc = c.g[RA][0] as u32;
        };
        fake_get_instance_man s09 OVERRIDE_002D1CE0 f_002d1ce0__generated |c| {
            c.g[V0][0] = next_ret(c, CFG_INSTANCE_MAN_CNT, CFG_INSTANCE_MAN_RES);
            c.pc = c.g[RA][0] as u32;
        };
        fake_debug_draw_path s11 OVERRIDE_00345430 f_00345430__generated |c| {
            c.g[V0][0] = 0;
            c.pc = c.g[RA][0] as u32;
        };
        fake_spatial_hash_update s10 OVERRIDE_003291E0 f_003291e0__generated |c| {
            let old = c.g[T0][0] as u32;
            let new = c.g[A3][0] as u32;
            // The new box is a node's `tBoundBox` (typed on the typed side's adopted seeds).
            let new_words: [u32; 8] = ssx3_game_base::obj_node::read_box(c, new, |b| {
                std::array::from_fn(|k| [b.min, b.max][k / 4][k % 4].to_bits())
            });
            for i in 0..8u32 {
                let v = c.bus.read32(old.wrapping_add(4 * i));
                c.bus.write32(CFG + CFG_J_OLD_BOX + 4 * i, v);
                c.bus.write32(CFG + CFG_J_NEW_BOX + 4 * i, new_words[i as usize]);
            }
            c.g[V0][0] = 0;
            c.pc = c.g[RA][0] as u32;
        };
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

    macro_rules! pair_void {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
            }
        };
    }

    // --- SplineModifier_ctor_2. ---------------------------------------------------------------
    // Branches: virtual stream slot delta (0, +, -, 0x7ffc, -0x8000); readFromReplayFrame called
    // with the whole 64-bit stream and `self+0xd8`; qB0/qC0 copied from guest 0x4ff120; returns
    // the whole 64-bit self. The old stack frame is ignored.

    pair!(
        old_spline_modifier_ctor_2,
        new_spline_modifier_ctor_2,
        |c: &mut Cpu| {
            c.release_object(SELF + SPLINE_CURSOR_AT);
            ssx3_ee::s11::f_003595d8__generated(c);
        },
        a_spline_modifier_ctor_2
    );

    #[test]
    fn spline_modifier_ctor_2_boundary() {
        const ENTRY: u32 = 0x0035_95d8;
        fakes::boundary(
            old_spline_modifier_ctor_2,
            new_spline_modifier_ctor_2,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                fill(c, &mut r, SELF, 0x100 / 4);
                if r.next_u32() % 2 == 0 {
                    make_cursor_live(c, SELF + SPLINE_CURSOR_AT);
                }
                fill(c, &mut r, STREAM, 0x40 / 4);
                fill(c, &mut r, VT, 0x20 / 4);
                let delta = match seed % 5 {
                    0 => 0i16,
                    1 => 4,
                    2 => -4,
                    3 => 0x7ffc,
                    _ => i16::MIN,
                };
                c.bus.write16(VT + 0x10, delta as u16);
                c.bus.write32(VT + 0x14, fakes::FAKE);
                c.bus.write32(STREAM, VT);
                for i in 0..4u32 {
                    let w = r.next_u32();
                    c.bus.write32(0x004f_f120 + 4 * i, w);
                }
                put64(c, CFG + CFG_READ_FRAME_RET, full64(&mut r));
                c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | STREAM as u64;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- SplineModifier_v22. ------------------------------------------------------------------
    // Branches: active == 0 (early return); active != 0 and stopped != 0 (early return); both
    // clear with small tangent (`|dir.x| <= 1e-5`, a=b=0) and with the full curvature math
    // (`|dir.x| > 1e-5`, including negative dir.x); body vel/rot updated in both cases.

    pair_void!(
        old_spline_modifier_v22,
        new_spline_modifier_v22,
        ssx3_ee::s11::f_00359cf8__generated,
        a_spline_modifier_v22
    );

    #[test]
    fn spline_modifier_v22_boundary() {
        const ENTRY: u32 = 0x0035_9cf8;
        fakes::boundary_mapped(
            old_spline_modifier_v22,
            new_spline_modifier_v22,
            96,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                fill(c, &mut r, SELF, 0x100 / 4);
                fill(c, &mut r, BODY, 0x80 / 4);
                let eps_addr = gp_minus(c, GP_SMALL_DIR);
                c.bus.write32(eps_addr, 0x3727_c5ac); // 1e-5f
                let active = match seed % 5 {
                    0 => 0u32,
                    1 => 1,
                    2 => 0x8000_0000,
                    _ => r.next_u32() | 1,
                };
                put32(c, SELF + SM_START, active);
                put32(
                    c,
                    SELF + SM_COMPLETE,
                    if seed % 3 == 0 { r.next_u32() | 1 } else { 0 },
                );
                let dir_x = match seed % 8 {
                    0 => 0.0f32.to_bits(),
                    1 => 1.0e-6f32.to_bits(),
                    2 => (-1.0e-6f32).to_bits(),
                    3 => 1.0e-5f32.to_bits(),
                    4 => (-1.0e-5f32).to_bits(),
                    5 => (-2.5f32).to_bits(),
                    6 => 1.75f32.to_bits(),
                    _ => r.edge_f32(),
                };
                put32(c, SELF + SM_DIR, dir_x);
                for off in [
                    SM_DIR + 4,
                    SM_DIR + 8,
                    SM_DIR + 0xc,
                    SM_DDIR,
                    SM_DDIR + 4,
                    SM_DDIR + 8,
                    SM_X2,
                    SM_Y2,
                    SM_POS,
                    SM_POS + 4,
                    SM_POS + 8,
                    SM_POS + 0xc,
                    SM_VELOCITY,
                    SM_TRANSFORM,
                    SM_TRANSFORM + 0x14,
                    SM_TRANSFORM + 0x28,
                    SM_TRANSFORM + 0x3c,
                ] {
                    put32(c, SELF + off, r.edge_f32());
                }
                // Keep the sum and the divisor away from exact zero on the math path often.
                if seed % 4 != 0 {
                    put32(c, SELF + SM_X2, 1.5f32.to_bits());
                    put32(c, SELF + SM_Y2, 2.25f32.to_bits());
                    put32(c, SELF + SM_DDIR, r.edge_f32());
                    put32(c, SELF + SM_DDIR + 4, r.edge_f32());
                }
                put32(c, BODY + BODY_POS, r.edge_f32());
                put32(c, BODY + BODY_POS + 4, r.edge_f32());
                put32(c, BODY + BODY_POS + 8, r.edge_f32());
                put32(c, BODY + BODY_POS + 0xc, r.edge_f32());
                // The typed path: every other run of eight seeds adopts the modifier.
                if (seed / 8) % 2 == 1 {
                    crate::difftest::adopt_stale::<SplineModifier>(c, SELF);
                }
                c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | BODY as u64;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- MultiSplineModifier_v01. -------------------------------------------------------------
    // Branches: nodes null/non-null and data null/non-null (each free); element count <= 0 and
    // 1..3 (instance-man free loop); insts null/non-null (free); delete flag bit 0 clear/set
    // (high flags bits ignored); self whole 64 bits forwarded to RemoveNodeInstances/delete.

    pair_void!(
        old_multisplinemodifier_v01,
        new_multisplinemodifier_v01,
        ssx3_ee::s11::f_0035a250__generated,
        a_multisplinemodifier_v01
    );

    #[test]
    fn multisplinemodifier_v01_boundary() {
        const ENTRY: u32 = 0x0035_a250;
        fakes::boundary(
            old_multisplinemodifier_v01,
            new_multisplinemodifier_v01,
            72,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                fill(c, &mut r, SELF, 0x80 / 4);
                fill(c, &mut r, INSTS, 0x20 / 4);
                for (n, a) in [INST_A, INST_B, INST_C].into_iter().enumerate() {
                    put32(c, INSTS + 4 * n as u32, DATA + 0x46000 + 0x100 * n as u32);
                    fill(c, &mut r, a, 0x20 / 4);
                }
                let count = match seed % 6 {
                    0 => -1i32,
                    1 => 0,
                    2 => 1,
                    3 => 2,
                    4 => 3,
                    _ => (r.next_u32() % 4) as i32,
                };
                put32(c, SELF + MS_COUNT, count as u32);
                let nodes = match seed % 5 {
                    0 => 0u32,
                    1 => 0x8000_0000 | (NODES & 0x7fff_ffff),
                    2 => r.next_u32() | 0x8000_0000,
                    _ => NODES,
                };
                let data = match seed % 4 {
                    0 => 0u32,
                    1 => 0x8000_0000 | (DATA_BLOCK & 0x7fff_ffff),
                    _ => DATA_BLOCK,
                };
                let insts = match seed % 5 {
                    0 => 0u32,
                    _ => INSTS,
                };
                put32(c, SELF + MS_NODES, nodes);
                put32(c, SELF + MS_DATA, data);
                put32(c, SELF + MS_INSTS, insts);
                for n in 0..8u32 {
                    let v = high_bits(&mut r, seed + n) | (DATA + 0x47000 + 8 * n) as u64;
                    put64(c, CFG + CFG_INSTANCE_MAN_RES + 8 * n, v);
                }
                let flags = match seed % 6 {
                    0 => 0u64,
                    1 => 1,
                    2 => 2,
                    3 => 0xffff_ffff_ffff_fffe,
                    4 => 0xdead_beef_0000_0001,
                    _ => full64(&mut r),
                };
                c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
                crate::difftest::adopt_stale::<MultiSplineModifier>(c, SELF);
                c.g[A1][0] = flags;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- MultiSplineModifier_AllocNodeInstances. ----------------------------------------------
    // Branches: count <= 0 (skip loop) and 1..3 (one getInstanceMan + InstancesMan_Alloc per
    // element, stored into the instance array); whole 64-bit getInstanceMan result forwarded to
    // the allocator and its low 32 bits stored.

    pair_void!(
        old_multi_spline_modifier_alloc_node_instances,
        new_multi_spline_modifier_alloc_node_instances,
        ssx3_ee::s11::f_0035a3f0__generated,
        a_multi_spline_modifier_alloc_node_instances
    );

    #[test]
    fn multi_spline_modifier_alloc_node_instances_boundary() {
        const ENTRY: u32 = 0x0035_a3f0;
        fakes::boundary(
            old_multi_spline_modifier_alloc_node_instances,
            new_multi_spline_modifier_alloc_node_instances,
            56,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                fill(c, &mut r, SELF, 0x80 / 4);
                fill(c, &mut r, INSTS, 0x20 / 4);
                let count = match seed % 6 {
                    0 => -1i32,
                    1 => 0,
                    2 => 1,
                    3 => 2,
                    4 => 3,
                    _ => (r.next_u32() % 4) as i32,
                };
                put32(c, SELF + MS_COUNT, count as u32);
                put32(c, SELF + MS_INSTS, INSTS);
                for n in 0..8u32 {
                    let man = high_bits(&mut r, seed + n) | (DATA + 0x47000 + 8 * n) as u64;
                    let inst = high_bits(&mut r, seed / 2 + n) | (DATA + 0x48000 + 0x20 * n) as u64;
                    put64(c, CFG + CFG_INSTANCE_MAN_RES + 8 * n, man);
                    put64(c, CFG + CFG_ALLOC_RES + 8 * n, inst);
                }
                c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
                crate::difftest::adopt_stale::<MultiSplineModifier>(c, SELF);
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- MultiSplineModifier_SetSpeed. --------------------------------------------------------
    // Leaf: speed * gp-relative scale into +0x14, PS2 FPU mul.

    pair_void!(
        old_multi_spline_modifier_set_speed,
        new_multi_spline_modifier_set_speed,
        ssx3_ee::s11::f_0035a550__generated,
        a_multi_spline_modifier_set_speed
    );

    #[test]
    fn multi_spline_modifier_set_speed_boundary() {
        const ENTRY: u32 = 0x0035_a550;
        fakes::boundary_mapped(
            old_multi_spline_modifier_set_speed,
            new_multi_spline_modifier_set_speed,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                fill(c, &mut r, SELF, 0x40 / 4);
                let scale = match seed % 4 {
                    0 => 0x41de_38e4u32, // 27.7777786f
                    1 => 0,
                    2 => 0xbf80_0000, // -1.0
                    _ => r.edge_f32(),
                };
                let scale_addr = gp_minus(c, GP_SPEED_SCALE);
                put32(c, scale_addr, scale);
                let speed = match seed % 5 {
                    0 => 0,
                    1 => 1.0f32.to_bits(),
                    2 => (-2.5f32).to_bits(),
                    3 => 0x0000_0001,
                    _ => r.edge_f32(),
                };
                c.f[12] = speed;
                c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
                crate::difftest::adopt_stale::<MultiSplineModifier>(c, SELF);
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    #[test]
    fn the_first_update_adopts_the_modifier_beside_its_follower() {
        let mut c = crate::difftest::fresh();
        prepare(&mut c, 0, 0x0035_a560);
        put32(&mut c, SELF + MS_POS, 9.0f32.to_bits());
        put32(&mut c, SELF + MS_RATE, 1.0f32.to_bits());
        put32(&mut c, CFG + CFG_TICK_VALS, 2.0f32.to_bits());
        c.object::<SplineCursor>(SELF + MULTI_CURSOR_AT).length = 10.0;
        multi_spline_modifier_update(&mut c, SELF).unwrap();
        let m = c.live_object::<MultiSplineModifier>(SELF).unwrap();
        assert_eq!((m.distance, m.dirty), (1.0, 1));
        c.release_object(SELF);
        assert_eq!(c.bus.read32(SELF + 0x10), 1.0f32.to_bits());
        assert!(
            c.live_object::<SplineCursor>(SELF + MULTI_CURSOR_AT)
                .is_some()
        );
    }

    // --- MultiSplineModifier_Update. ----------------------------------------------------------
    // Branches: t < 0 (wrap +length); t >= length (wrap -length, including equality t ==
    // length); 0 <= t < length (keep); zero/negative length edge. Returns v0 = 1 and sets
    // dirty (+0x30).

    pair!(
        old_multi_spline_modifier_update,
        new_multi_spline_modifier_update,
        |c: &mut Cpu| {
            c.release_object(SELF + MULTI_CURSOR_AT);
            ssx3_ee::s11::f_0035a560__generated(c);
        },
        a_multi_spline_modifier_update
    );

    #[test]
    fn multi_spline_modifier_update_boundary() {
        const ENTRY: u32 = 0x0035_a560;
        fakes::boundary(
            old_multi_spline_modifier_update,
            new_multi_spline_modifier_update,
            96,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                fill(c, &mut r, SELF, 0x80 / 4);
                let (pos, rate, len, dt) = match seed % 8 {
                    0 => (-5.0f32, 1.0f32, 10.0f32, 3.0f32),
                    1 => (10.0f32, 1.0f32, 10.0f32, 3.0f32),
                    2 => (2.0f32, 2.0f32, 10.0f32, 3.0f32),
                    3 => (4.0f32, 2.0f32, 10.0f32, 3.0f32),
                    4 => (0.0f32, 1.0f32, 10.0f32, 0.0f32),
                    5 => (1.0f32, 1.0f32, -5.0f32, 2.0f32),
                    6 => (
                        f32::from_bits(r.edge_f32()),
                        f32::from_bits(r.edge_f32()),
                        f32::from_bits(r.edge_f32()),
                        f32::from_bits(r.edge_f32()),
                    ),
                    _ => (0.0f32, 1.0f32, 10.0f32, f32::from_bits(r.edge_f32())),
                };
                put32(c, SELF + MS_POS, pos.to_bits());
                put32(c, SELF + MS_RATE, rate.to_bits());
                put32(c, SELF + MULTI_CURSOR_AT + 0xc, len.to_bits());
                if r.next_u32() % 2 == 0 {
                    make_cursor_live(c, SELF + MULTI_CURSOR_AT);
                }
                put32(c, SELF + MS_DIRTY, r.next_u32());
                put32(c, CFG + CFG_TICK_VALS, dt.to_bits());
                for n in 1..8u32 {
                    put32(c, CFG + CFG_TICK_VALS + 4 * n, r.edge_f32());
                }
                c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
                crate::difftest::adopt_stale::<MultiSplineModifier>(c, SELF);
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- MultiSplineModifier_v24. -------------------------------------------------------------
    // Branches: dirty callback taken/skipped; count <= 1 / count 2..4; old box saved and
    // passed to SpatialHash_Update (T0 journal) with new box pointer; instance min/max copy;
    // whole 64-bit World_GetNash return forwarded as a0.

    pair_void!(
        old_multi_spline_modifier_v24,
        new_multi_spline_modifier_v24,
        ssx3_ee::s11::f_0035a918__generated,
        a_multi_spline_modifier_v24
    );

    #[test]
    fn multi_spline_modifier_v24_boundary() {
        const ENTRY: u32 = 0x0035_a918;
        let setup = |c: &mut Cpu, seed: u32| {
            let mut r = prepare(c, seed, ENTRY);
            fill(c, &mut r, SELF, 0x80 / 4);
            fill(c, &mut r, VT, 0x40 / 4);
            fill(c, &mut r, BOXES, (4 * MS_ELEM_SIZE) / 4);
            fill(c, &mut r, INSTS, 0x20 / 4);
            for (n, a) in [INST_A, INST_B, INST_C, INST_D].into_iter().enumerate() {
                fill(c, &mut r, a, 0x80 / 4);
                put32(c, INSTS + 4 * n as u32, a);
            }
            let delta = match seed % 4 {
                0 => 0i16,
                1 => -4,
                2 => 0x7ffc,
                _ => i16::MIN,
            };
            c.bus.write16(VT + VTABLE_DIRTY_SLOT, delta as u16);
            c.bus.write32(VT + VTABLE_DIRTY_SLOT + 4, fakes::FAKE);
            let dirty = if seed % 3 == 0 {
                0
            } else if seed % 7 == 0 {
                r.next_u32() | 1
            } else {
                1
            };
            put32(c, SELF + MS_VTABLE, VT);
            put32(c, SELF + MS_DIRTY, dirty);
            let count = match (seed / 3) % 6 {
                0 => -1i32,
                1 => 0,
                2 => 1,
                3 => 2,
                4 => 3,
                _ => 4,
            };
            put32(c, SELF + MS_COUNT, count as u32);
            put32(c, SELF + MS_RADIUS, r.edge_f32());
            put32(c, SELF + MS_DATA, BOXES);
            put32(c, SELF + MS_INSTS, INSTS);
            put64(
                c,
                CFG + CFG_NASH_RET,
                high_bits(&mut r, seed) | (DATA + 0x4a000) as u64,
            );
            c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
            crate::difftest::adopt_stale::<MultiSplineModifier>(c, SELF);
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
            // The node boxes (as `AllocArrays` adopts them): typed on half the seeds.
            if seed % 2 == 1 {
                for n in 0..4 {
                    crate::difftest::adopt_stale::<ssx3_game_base::obj_node::BoundBox>(
                        c,
                        BOXES + n * MS_ELEM_SIZE + NODE_BOX_AT,
                    );
                }
            }
        };
        fakes::boundary(
            old_multi_spline_modifier_v24,
            new_multi_spline_modifier_v24,
            64,
            &setup,
        );
        // And with each call in turn not coming back.
        fakes::boundary_mapped_unwinding(
            old_multi_spline_modifier_v24,
            new_multi_spline_modifier_v24,
            192,
            8,
            &setup,
            |_, _| fakes::Map::Keep,
            &[],
        );
    }

    // --- MultiSplineModifier_Release. ---------------------------------------------------------
    // Leaf: decrement +0x34 and return the sign-extended new value (0 -> -1, sign bit wraps).

    pair!(
        old_multi_spline_modifier_release,
        new_multi_spline_modifier_release,
        ssx3_ee::s11::f_0035aae0__generated,
        a_multi_spline_modifier_release
    );

    #[test]
    fn multi_spline_modifier_release_boundary() {
        const ENTRY: u32 = 0x0035_aae0;
        fakes::boundary_mapped(
            old_multi_spline_modifier_release,
            new_multi_spline_modifier_release,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                fill(c, &mut r, SELF, 0x40 / 4);
                let v = match seed % 6 {
                    0 => 0u32,
                    1 => 1,
                    2 => 0x8000_0000,
                    3 => 0x7fff_ffff,
                    4 => 0xffff_ffff,
                    _ => r.next_u32(),
                };
                put32(c, SELF + MS_REFS, v);
                c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
                crate::difftest::adopt_stale::<MultiSplineModifier>(c, SELF);
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- RailModifier_ListPushFront. ----------------------------------------------------------
    // Branches: head == 0 (skip head->prev write) and head != 0; alias cases (node == list,
    // head == node/head == list) preserve the reload of *list before node->next. Seeds 20..39
    // and 60..63 adopt the three links (every node/head pair once).

    pair_void!(
        old_rail_modifier_list_push_front,
        new_rail_modifier_list_push_front,
        ssx3_ee::s11::f_0035b670__generated,
        a_rail_modifier_list_push_front
    );

    #[test]
    fn rail_modifier_list_push_front_boundary() {
        const ENTRY: u32 = 0x0035_b670;
        fakes::boundary_mapped(
            old_rail_modifier_list_push_front,
            new_rail_modifier_list_push_front,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                fill(c, &mut r, LINK, 0x20 / 4);
                fill(c, &mut r, NEXT_NODE, 0x20 / 4);
                fill(c, &mut r, HEAD_NODE, 0x20 / 4);
                let node = match seed % 5 {
                    0 => LINK,
                    1 => HEAD_NODE,
                    2 => NEXT_NODE,
                    _ => HEAD_NODE,
                };
                let head = match seed % 4 {
                    0 => 0u32,
                    1 => HEAD_NODE,
                    2 => NEXT_NODE,
                    _ => LINK,
                };
                put32(c, LINK, head);
                if (seed / 20) % 2 == 1 {
                    for at in [LINK, HEAD_NODE, NEXT_NODE] {
                        adopt_mod_link(c, at);
                    }
                }
                c.g[A0][0] = high_bits(&mut r, seed) | LINK as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | node as u64;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- RailModifier_ListPushBack. -----------------------------------------------------------
    // Branches: first link has next == 0 (append at head) and chains of 1..4 nodes (walk to
    // the tail); item next cleared, item prev = tail, tail next = item. Odd `seed / 5` adopts the
    // chain and the item (every length once).

    pair_void!(
        old_rail_modifier_list_push_back,
        new_rail_modifier_list_push_back,
        ssx3_ee::s11::f_0035b690__generated,
        a_rail_modifier_list_push_back
    );

    #[test]
    fn rail_modifier_list_push_back_boundary() {
        const ENTRY: u32 = 0x0035_b690;
        fakes::boundary_mapped(
            old_rail_modifier_list_push_back,
            new_rail_modifier_list_push_back,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                const NODE_BASE: u32 = DATA + 0x4b000;
                fill(c, &mut r, NODE_BASE, (5 * 0x20) / 4);
                fill(c, &mut r, HEAD_NODE, 0x20 / 4);
                let len = (seed % 5) as u32;
                for k in 0..=len {
                    let at = NODE_BASE + 0x20 * k;
                    let next = if k < len {
                        NODE_BASE + 0x20 * (k + 1)
                    } else {
                        0
                    };
                    put32(c, at, next);
                    put32(c, at + LINK_PREV, r.next_u32());
                }
                if (seed / 5) % 2 == 1 {
                    for k in 0..=len {
                        adopt_mod_link(c, NODE_BASE + 0x20 * k);
                    }
                    adopt_mod_link(c, HEAD_NODE);
                }
                c.g[A0][0] = high_bits(&mut r, seed) | NODE_BASE as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | HEAD_NODE as u64;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- RailModifier_ListUnlink. -------------------------------------------------------------
    // Branches: next null/non-null and prev null/non-null (all four combinations), including
    // next == prev and next/prev pointing at the link itself. Odd `seed / 8` adopts the three
    // links (every case once).

    pair_void!(
        old_rail_modifier_list_unlink,
        new_rail_modifier_list_unlink,
        ssx3_ee::s11::f_0035b6d0__generated,
        a_rail_modifier_list_unlink
    );

    #[test]
    fn rail_modifier_list_unlink_boundary() {
        const ENTRY: u32 = 0x0035_b6d0;
        fakes::boundary_mapped(
            old_rail_modifier_list_unlink,
            new_rail_modifier_list_unlink,
            72,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                fill(c, &mut r, LINK, 0x20 / 4);
                fill(c, &mut r, NEXT_NODE, 0x20 / 4);
                fill(c, &mut r, PREV_NODE, 0x20 / 4);
                let (next, prev) = match seed % 8 {
                    0 => (0u32, 0u32),
                    1 => (0, PREV_NODE),
                    2 => (NEXT_NODE, 0),
                    3 => (NEXT_NODE, PREV_NODE),
                    4 => (NEXT_NODE, NEXT_NODE),
                    5 => (LINK, PREV_NODE),
                    6 => (NEXT_NODE, LINK),
                    _ => (LINK, LINK),
                };
                put32(c, LINK + LINK_NEXT, next);
                put32(c, LINK + LINK_PREV, prev);
                if (seed / 8) % 2 == 1 {
                    for at in [LINK, NEXT_NODE, PREV_NODE] {
                        adopt_mod_link(c, at);
                    }
                }
                c.g[A0][0] = high_bits(&mut r, seed) | LINK as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }
    // --- MultiSplineModifier_v11. -------------------------------------------------------------
    // The world's slot-43 matrix and slot-93 hit test, the model object's slot-33 placement and
    // slot-5 flags are synthetic virtuals; the map forces the hit test's answer.

    const V_MODEL: u32 = DATA + 0x46000;
    const V_OBJ: u32 = DATA + 0x46100;
    const V_OVT: u32 = DATA + 0x46200;
    const V_WORLD: u32 = DATA + 0x46800;
    const V_WVT: u32 = DATA + 0x46c00;
    const HIT_FN: u32 = fakes::FAKE + 0x60;

    fn hit_map(c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        if r[0] as u32 == HIT_FN {
            let n = c.bus.read32(CFG + CFG_HIT_CNT);
            c.bus.write32(CFG + CFG_HIT_CNT, n.wrapping_add(1));
            return fakes::Map::AsWith(*r, c.bus.read64(CFG + CFG_HIT_RES + 8 * (n as u32 % 8)));
        }
        fakes::kernel_map(c, r)
    }

    pair_void!(
        old_multi_spline_modifier_v11,
        new_multi_spline_modifier_v11,
        ssx3_ee::s11::f_0035b418__generated,
        a_multi_spline_modifier_v11
    );

    /// `MultiSplineModifier_v11` against the generated body. Branches: dirty zero / non-zero (the
    /// slot-3 callback with a `this` delta of either sign); count -1, 0, 1 (no element), 2..4;
    /// the hit test answering exactly 1 (nothing more), 0 (flags `0x400`) and other values
    /// including `0x1_0000_0001` (flags `0x420`); every virtual's `this` delta of both signs;
    /// the draw-path word zero / non-zero (the path draw with `self+0x48`, `self+0x20`). Not
    /// reached: none.
    #[test]
    fn multi_spline_modifier_v11_boundary() {
        const ENTRY: u32 = 0x0035_b418;
        fakes::boundary_mapped(
            old_multi_spline_modifier_v11,
            new_multi_spline_modifier_v11,
            192,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                fill(c, &mut r, SELF, 0x80 / 4);
                fill(c, &mut r, VT, 0x40 / 4);
                fill(c, &mut r, BOXES, (4 * MS_ELEM_SIZE) / 4);
                fill(c, &mut r, INSTS, 0x20 / 4);
                for (n, a) in [INST_A, INST_B, INST_C, INST_D].into_iter().enumerate() {
                    fill(c, &mut r, a, 0x80 / 4);
                    put32(c, INSTS + 4 * n as u32, a);
                }
                let delta = |k: u32| -> u16 {
                    [0i16, 4, -4, 0x7ffc, i16::MIN, 0x100][((seed / 3 + k) % 6) as usize] as u16
                };
                c.bus.write16(VT + VTABLE_DIRTY_SLOT, delta(0));
                put32(c, VT + VTABLE_DIRTY_SLOT + 4, fakes::FAKE);
                put32(c, SELF + MS_VTABLE, VT);
                put32(
                    c,
                    SELF + MS_DIRTY,
                    [0u32, 1, r.next_u32() | 1][(seed % 3) as usize],
                );
                let count = match (seed / 3) % 6 {
                    0 => -1i32,
                    1 => 0,
                    2 => 1,
                    3 => 2,
                    4 => 3,
                    _ => 4,
                };
                put32(c, SELF + MS_COUNT, count as u32);
                put32(c, SELF + MS_DATA, BOXES);
                put32(c, SELF + MS_INSTS, INSTS);
                put32(c, SELF + MS_NODES, r.next_u32());
                put32(
                    c,
                    SELF + MS_DRAW_PATH,
                    [0u32, 1, 0x8000_0000][((seed / 7) % 3) as usize],
                );
                put32(c, SELF + MS_MODEL, V_MODEL);
                fill(c, &mut r, V_MODEL, 0x20 / 4);
                put32(c, V_MODEL + MODEL_OBJECT, V_OBJ);
                fill(c, &mut r, V_OBJ, 0x20 / 4);
                put32(c, V_OBJ + OBJECT_VTABLE, V_OVT);
                c.bus.write16(V_OVT + OBJECT_SLOT_PLACE * 8, delta(1));
                put32(c, V_OVT + OBJECT_SLOT_PLACE * 8 + 4, fakes::FAKE + 0x30);
                c.bus.write16(V_OVT + OBJECT_SLOT_FLAGS * 8, delta(2));
                put32(c, V_OVT + OBJECT_SLOT_FLAGS * 8 + 4, fakes::FAKE + 0x40);
                let world_slot = gp_minus(c, 0).wrapping_add(GP_WORLD);
                put32(c, world_slot, V_WORLD);
                fill(c, &mut r, V_WORLD, 0x20 / 4);
                put32(c, V_WORLD + WORLD_VTABLE, V_WVT);
                c.bus.write16(V_WVT + WORLD_SLOT_MATRIX * 8, delta(3));
                put32(c, V_WVT + WORLD_SLOT_MATRIX * 8 + 4, fakes::FAKE + 0x50);
                c.bus.write16(V_WVT + WORLD_SLOT_HIT_TEST * 8, delta(4));
                put32(c, V_WVT + WORLD_SLOT_HIT_TEST * 8 + 4, HIT_FN);
                for n in 0..8u32 {
                    let v = [
                        1u64,
                        0,
                        2,
                        0xffff_ffff_ffff_ffff,
                        0x1_0000_0001,
                        1,
                        0,
                        0x8000_0000,
                    ][((n + seed) % 8) as usize];
                    put64(c, CFG + CFG_HIT_RES + 8 * n, v);
                }
                c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
                crate::difftest::adopt_stale::<MultiSplineModifier>(c, SELF);
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            hit_map,
            &[],
        );
    }
}
