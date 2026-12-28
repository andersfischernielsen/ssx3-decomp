//! `instanceman` (object system), native (`docs/plans/single-loop.md`, cluster n22, list
//! `list-n22-object-instanceman-1`): the instance-pool handle resolver, the intersect-info
//! source/duration/derivative helpers, the mesh-animation save/kill/render and its debris update.
//!
//! Object state stays in guest RAM at the game's layout, reached through the named offsets
//! below. Calls into code that is still register-level go through `call_full` by address with
//! whole 64-bit argument lanes (same-unit calls included so the call logs match the generated
//! twins). `MeshAnim_Render` builds one 4x4 matrix per bone in a private frame of the old size
//! (`0x610`) and lends that buffer to its single draw call (accepted Rule 4 bridge; the old VU0
//! math is evaluated in Rust with [`VuF32`]). `MeshAnim_Update` folds its `Math_SinCos` calls
//! into the same pure PS2 sin/cos core as `ssx3_game_util::math_sincos` (mirrored here because
//! this crate does not depend on `ssx3-game-util`), and evaluates the quaternion product and
//! renormalisation with [`VuF32`] in the old operation order.
//!
//! Floats: the FPU scalar arithmetic of `IntersectInfo_EvalDerivative`, `MeshAnim_Render`
//! (alpha), `MeshAnim_Update` (timer and gravity step) and the pure `Math_SinCos` core uses
//! [`FpuF32`] in the old operation order; the VU vector/matrix/quaternion math uses [`VuF32`]
//! in the old MAC order.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers (apart from
//! the render matrix buffer and the stack extent of the calls), the old VU0 VF/ACC/Q register
//! leftovers, the FPU register leftovers, event back-edge delivery timing (native code charges
//! no cycles; the 60 Hz boundary fixtures never make an event due), and stale argument registers
//! for callees that ignore them. Kernel services: none.

use crate::abi::{arg, arg64, farg, ret, set_fret};
use crate::call::{JOB_RA, Unwound, VSlot, call_ptr};
use crate::events::{deliver_event_here, event_due};
use crate::ps2f::{FpuF32, VuF32};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::obj_node::{read_frame, with_frame as with_anim_frame};
use ssx3_game_base::section_cache::shared_textures;
use ssx3_game_base::world::current_cache;
use ssx3_game_base::world_tables::table_word;

type R<T> = Result<T, Unwound>;
type V4 = [VuF32; 4];

// --- Guest functions still called by address. --------------------------------------------------

const WORLD_OBJ_RUN_KILL_SCRIPT: u32 = 0x0034_fcc0;
const WORLD_OBJ_REPLACE_WITH_DEAD_NODE: u32 = 0x0034_fe28;
const WORLD_OBJ_SAVE: u32 = 0x0034_fe90;
const INTERSECT_INFO_FIND_KEY_SEGMENT: u32 = 0x0035_1a80;

// --- Guest data and offsets. -------------------------------------------------------------------

/// `InstancesMan` pool fields: generation word, slot-array pointer; slot stride `0xb0`.
const POOL_GEN: u32 = 0x00;
const POOL_SLOTS: u32 = 0x0c;
const SLOT_STRIDE: u32 = 0xb0;
const SLOT_FLAGS: u32 = 0x08;
const SLOT_RID: u32 = 0x78;
const SLOT_FLAG_IN_USE: u64 = 0x2000;

/// `IntersectInfo` / `cAnimFrame` fields.
#[cfg(test)]
const INFO_SOURCE: u32 = 0x40;
const INFO_CURVE_TABLE: u32 = 0x18;
const INFO_CURVES: u32 = 0x20;

/// Curve record and segment layout (`sImSeg`: a,b,c,d,lo,hi; `0x18` bytes).
const CURVE_SEGS: u32 = 0x04;
const SEG_STRIDE: u32 = 0x18;
const SEG_A: u32 = 0x00;
const SEG_B: u32 = 0x04;
const SEG_C: u32 = 0x08;
const SEG_LO: u32 = 0x10;
const SEG_HI: u32 = 0x14;
const CURVE_LOOP_HEAD: u32 = 0x0035_16c8;
const THREE_F32: u32 = 0x4040_0000;

/// `MeshAnim` fields (render/kill/update share the `cMeshAnimNode` layout).
const NODE_VTABLE: u32 = 0x0c;
const NODE_MODEL: u32 = 0x18;
const NODE_FADE: u32 = 0x1c;
const NODE_ALPHA_LIMIT: u32 = 0x24;
const NODE_ROTATIONS: u32 = 0x30;
const NODE_AXES: u32 = 0x1b0;
const NODE_SPIN: u32 = 0x330;
const NODE_POSITIONS: u32 = 0x3b0;
const NODE_VELOCITIES: u32 = 0x530;
const NODE_GRAVITY: u32 = 0x6b4;
const NODE_DEAD_KIND: u32 = 0x6b0;
const NODE_RESTORABLE_DEAD: u64 = 2;

/// Model fields: skeleton pointer, part/mesh pointer; skeleton: part list at `+0xc`, count `+4`.
const MODEL_SKELETON: u32 = 0x80;
const MODEL_PARTS: u32 = 0x94;
const SKELETON_COUNT: u32 = 0x04;
const SKELETON_LIST: u32 = 0x0c;
const PART_ID: u32 = 0x00;
const PART_STRIDE: u32 = 0x04;

/// The table of the shared resources: its texture references and their count.
#[cfg(test)]
const VIS_TABLE_ENTRIES: u32 = 0x4c;
#[cfg(test)]
const VIS_TABLE_COUNT: u32 = 0x50;
const VIS_MASK_HIGH: u64 = 0xffff_ffff_ffff_ff00;

/// Graphics manager (`gp+0x2a90`): vtable at `+0x10d8`, skinned-mesh draw slot `+0x2f8`.
const GP_GFX: u32 = 0x2a90;
const GFX_VTABLE: u32 = 0x10d8;
const GFX_DRAW_SLOT: u32 = 0x2f8;
const DRAW_STATIC_MATRIX: u32 = 0x004f_f1a0;
const DRAW_PARAM: u64 = 0x420;

/// Frame timer object (`gp+0x2a74`): frame delta at `+0x14`.
const GP_FRAME_TIMER: u32 = 0x2a74;
const FRAME_DELTA: u32 = 0x14;
const NEG_980_BITS: u32 = 0xc475_0000;
const HALF_F32: u32 = 0x3f00_0000;
const NODE_KILL_SLOT: u32 = 0x110;
const NODE_UPDATE_HEAD_SPIN: u32 = 0x0035_25b0;
const NODE_UPDATE_HEAD_MOVE: u32 = 0x0035_2688;
const RENDER_HEAD_PARTS: u32 = 0x0035_2878;
const RENDER_HEAD_BONES: u32 = 0x0035_2940;
const RENDER_FRAME: u32 = 0x610;

/// The pure `Math_SinCos` core constants (the same as `ssx3_game_util::math_sincos`).
const TWO_OVER_PI: FpuF32 = FpuF32(0x3f22_f983);
const HALF_PI: FpuF32 = FpuF32(0x3fc9_0fdb);
const SIN_POLY: [FpuF32; 4] = [
    FpuF32(0x3638_ef1f),
    FpuF32(0xb950_0d03),
    FpuF32(0x3c08_8889),
    FpuF32(0xbe2a_aaab),
];
const HALF: FpuF32 = FpuF32(0x3f00_0000);

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn rdf(c: &mut Cpu, a: u32) -> FpuF32 {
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

/// Run `f` in a scratch frame of `size` bytes below `sp`; `sp` is restored when `f` returns
/// normally and left lowered when it unwinds (the old epilogue).
fn with_frame<T>(c: &mut Cpu, size: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let old = c.g[SP][0];
    let frame = (old as u32).wrapping_sub(size);
    c.g[SP][0] = sx(frame);
    let r = f(c, frame);
    if r.is_ok() {
        c.g[SP][0] = old;
    }
    r
}

fn rdq(c: &mut Cpu, a: u32) -> V4 {
    let q = c.bus.read128(a);
    [
        VuF32(q as u32),
        VuF32((q >> 32) as u32),
        VuF32((q >> 64) as u32),
        VuF32((q >> 96) as u32),
    ]
}

fn quad_bits(v: V4) -> u128 {
    (v[0].0 as u128)
        | ((v[1].0 as u128) << 32)
        | ((v[2].0 as u128) << 64)
        | ((v[3].0 as u128) << 96)
}

fn wrq(c: &mut Cpu, a: u32, v: V4) {
    c.bus.write128(a, quad_bits(v));
}

/// The VU0 outer product (`opmula` / `opmsub`): `a x b`, w lane zero.
fn vcross(a: V4, b: V4) -> V4 {
    let acc = [a[1] * b[2], a[2] * b[0], a[0] * b[1]];
    [
        VuF32::msub(acc[0], b[1], a[2]),
        VuF32::msub(acc[1], b[2], a[0]),
        VuF32::msub(acc[2], b[0], a[1]),
        VuF32::ZERO,
    ]
}

/// The quaternion product `a (x) b` the VU0 sequence builds: the vector part is
/// `a.xyz*b.w + b.xyz*a.w + a.xyz x b.xyz` in that accumulation order; `w` is
/// `a.w b.w - a.x b.x - a.y b.y - a.z b.z`.
fn qmul(a: V4, b: V4) -> V4 {
    let one = VuF32::ONE;
    let prod = [a[0] * b[0], a[1] * b[1], a[2] * b[2], a[3] * b[3]];
    let cross = vcross(a, b);
    let mut out = [VuF32::ZERO; 4];
    for i in 0..3 {
        let acc = a[i] * b[3];
        let acc = VuF32::madd(acc, b[i], a[3]);
        out[i] = VuF32::madd(acc, cross[i], one);
    }
    let acc = prod[3] - prod[0];
    let acc = VuF32::msub(acc, one, prod[1]);
    out[3] = VuF32::msub(acc, one, prod[2]);
    out
}

/// The pure `Math_SinCos` core (same operation order as the typed `Math_SinCos` owner).
fn quarter_turns(x: FpuF32) -> (i32, FpuF32) {
    let scaled = x * TWO_OVER_PI;
    let biased = if x.lt(FpuF32::ZERO) {
        scaled - HALF
    } else {
        scaled + HALF
    };
    let n = biased.to_i32();
    (n, x - FpuF32::from_i32(n) * HALF_PI)
}

fn horner3(s: FpuF32, k: &[FpuF32]) -> FpuF32 {
    (s * k[0] + k[1]) * s + k[2]
}

fn sin_cos(rad: FpuF32) -> (FpuF32, FpuF32) {
    let (n, p) = quarter_turns(rad);
    let s = p * p;
    let factor = (horner3(s, &SIN_POLY) * s + SIN_POLY[3]) * s + FpuF32::ONE;
    let sin_p = factor * p;
    let cos_p = (FpuF32::ONE - sin_p * sin_p).sqrt();
    match n & 3 {
        0 => (sin_p, cos_p),
        1 => (cos_p, -sin_p),
        2 => (-sin_p, -cos_p),
        _ => (-cos_p, sin_p),
    }
}

// --- InstancesMan_ResolveHandle (0x3512c0). ---------------------------------------------------

/// `void* InstancesMan_ResolveHandle(InstancesMan* man, uint handle)` (0x3512c0): when the low
/// byte of the handle matches the pool generation, resolve `handle >> 8` to a `0xb0`-byte slot,
/// stamp the slot's RID (`gen | index << 8`) and set flag `0x2000`; otherwise return 0. Returns
/// the sign-extended slot pointer. The old multiply-magic division by `0xb0` is the index already
/// carried in the handle's upper bits.
pub fn instances_man_resolve_handle(c: &mut Cpu, this: u64, handle: u64) -> u64 {
    let self_lo = this as u32;
    let generation = c.lw(self_lo.wrapping_add(POOL_GEN));
    if (handle & 0xff) != generation {
        return 0;
    }
    let index = sx((handle as u32) >> 8);
    let offset = sx((index as u32).wrapping_mul(SLOT_STRIDE));
    let base = c.lw(self_lo.wrapping_add(POOL_SLOTS));
    let slot_full = sx((base as u32).wrapping_add(offset as u32));
    let slot = slot_full as u32;
    let gen_byte = c.lbu(self_lo);
    c.sb(slot.wrapping_add(SLOT_RID), gen_byte);
    let flags = c.lw(slot.wrapping_add(SLOT_FLAGS));
    let slot_ret = slot_full;
    let base_again = c.lw(self_lo.wrapping_add(POOL_SLOTS));
    let gen_again = c.lbu(slot.wrapping_add(SLOT_RID));
    let flags_set = flags | SLOT_FLAG_IN_USE;
    let diff = sx(slot.wrapping_sub(base_again as u32));
    c.sw(slot.wrapping_add(SLOT_FLAGS), flags_set);
    let magic = 0xba2e_8ba3u32;
    let quotient = sx((diff as u32).wrapping_mul(magic));
    let quotient = sx(((quotient as u32) as i32 >> 4) as u32);
    let quotient = sx((quotient as u32) << 8);
    let rid = gen_again | quotient;
    c.sw(slot.wrapping_add(SLOT_RID), rid);
    slot_ret
}

// --- IntersectInfo_SetSource (0x351398). ------------------------------------------------------

/// `void IntersectInfo_SetSource(IntersectInfo* info, const void* src)` (0x351398): store the
/// source pointer at `+0x40` and copy its first six 32-bit float words to `+0x44..+0x58`.
pub fn intersect_info_set_source(c: &mut Cpu, info: u32, src: u32) {
    with_anim_frame(c, info, |f| f.record = src);
    // Word by word: `src` may overlap the values it is copied into.
    for i in 0..6u32 {
        let word = c.bus.read32(src.wrapping_add(4 * i));
        with_anim_frame(c, info, |f| f.vals[i as usize] = f32::from_bits(word));
    }
}

// --- IntersectInfo_GetDuration (0x351508). ----------------------------------------------------

/// `float IntersectInfo_GetDuration(IntersectInfo* info)` (0x351508): follow
/// `info+0x40 -> +0x20 -> 0 -> +0x4 -> +0x10` and return that float, or 0.0 when any link is null.
pub fn intersect_info_get_duration(c: &mut Cpu, this: u32) -> FpuF32 {
    let action = read_frame(c, this, |f| f.record) as i32 as i64 as u64;
    let a = c.lw((action as u32).wrapping_add(INFO_CURVES));
    if a == 0 {
        return FpuF32::ZERO;
    }
    let b = c.lw(a as u32);
    if b == 0 {
        return FpuF32::ZERO;
    }
    let out = c.lw((b as u32).wrapping_add(4));
    if out == 0 {
        return FpuF32::ZERO;
    }
    FpuF32(c.bus.read32((out as u32).wrapping_add(0x10)))
}

// --- IntersectInfo_EvalDerivative (0x351660). -------------------------------------------------

/// `void IntersectInfo_EvalDerivative(IntersectInfo* self, Vec4* vel, Vec4* rotVel, float t)`
/// (0x351660): for each of the 16 curves selected by the curve mask, evaluate the derivative of
/// the current segment (re-finding the key segment through `IntersectInfo_FindKeySegment` when
/// `t` left it), then write `[out0, out1, out2, 0]` to `vel` and the negated rotational part
/// `[-out3, -out4, -out5, 0]` to `rotVel`. `out` is a Rust array; the two output writes keep the
/// old quad-store alignment and ordering.
pub fn intersect_info_eval_derivative(
    c: &mut Cpu,
    this_full: u64,
    vel_full: u64,
    rot_full: u64,
    t: FpuF32,
) -> R<()> {
    let self_lo = this_full as u32;
    let record = read_frame(c, self_lo, |f| f.record);
    let mut curves_ptr = c.lw(record.wrapping_add(INFO_CURVES));
    let mut cur_ptr = this_full;
    let mut key = 0usize;
    let mut out = [0u32; 16];
    let mut mask = 1u64;
    let three = FpuF32(THREE_F32);
    for i in 0..16usize {
        let mask_word = c.lw(record.wrapping_add(INFO_CURVE_TABLE));
        let off = (mask_word & mask) == 0;
        let curve_full = c.lw(curves_ptr as u32);
        let value = if !off {
            let cur_index = read_frame(c, self_lo, |f| f.seg[key]);
            let segs = c.lw((curve_full as u32).wrapping_add(CURVE_SEGS));
            let seg_off = sx((cur_index as u32).wrapping_mul(SEG_STRIDE));
            let mut seg = sx((segs as u32).wrapping_add(seg_off as u32));
            let lo = FpuF32(c.bus.read32((seg as u32).wrapping_add(SEG_LO)));
            let mut in_range = false;
            if lo.le(t) {
                let hi = FpuF32(c.bus.read32((seg as u32).wrapping_add(SEG_HI)));
                if t.lt(hi) {
                    in_range = true;
                }
            }
            if !in_range {
                c.f[12] = t.0;
                // The finder advances the stored key cursor.
                let r = c.lend_span(cur_ptr as u32, 4, |c| {
                    call_full(
                        c,
                        INTERSECT_INFO_FIND_KEY_SEGMENT,
                        [curve_full, cur_ptr, 0, 0, 0, 0, 0, 0],
                    )
                })?;
                seg = r;
            }
            let f2 = t * three;
            let a = FpuF32(c.bus.read32((seg as u32).wrapping_add(SEG_A)));
            let b = FpuF32(c.bus.read32((seg as u32).wrapping_add(SEG_B)));
            let cc = FpuF32(c.bus.read32((seg as u32).wrapping_add(SEG_C)));
            let f0 = a * f2;
            let f1 = b + b;
            let f0 = f0 * t;
            let f1 = f1 * t;
            let f0 = f0 + f1;
            let f0 = f0 + cc;
            curves_ptr = sx((curves_ptr as u32).wrapping_add(4));
            cur_ptr = sx((cur_ptr as u32).wrapping_add(4));
            key += 1;
            f0.0
        } else {
            0
        };
        out[i] = value;
        mask = sx((mask as u32) << 1);
        if i != 15 && event_due(c) {
            deliver_event_here(c, CURVE_LOOP_HEAD);
        }
    }
    let vel_bits = (out[0] as u128) | ((out[1] as u128) << 32) | ((out[2] as u128) << 64);
    c.bus.write128(vel_full as u32, vel_bits);
    let neg = |v: u32| v ^ 0x8000_0000;
    let rot_bits =
        (neg(out[3]) as u128) | ((neg(out[4]) as u128) << 32) | ((neg(out[5]) as u128) << 64);
    c.bus.write128(rot_full as u32, rot_bits);
    Ok(())
}

// --- MeshAnim_KillRestorable (0x352708). -------------------------------------------------------

/// `void MeshAnim_KillRestorable(MeshAnim* self, int run_script)` (0x352708): run the kill script
/// when asked and return if it accepts; replace the node at `+0x6b0` with a dead node when it is
/// not already set; when it is now kind 2 (restorable dead) and `self` is non-null, notify it
/// through vtable slot 1 (`+8`) with argument 3.
pub fn mesh_anim_kill_restorable(c: &mut Cpu, this_full: u64, run_script_full: u64) -> R<()> {
    let this_lo = this_full as u32;
    if run_script_full != 0 {
        let r = call_full(
            c,
            WORLD_OBJ_RUN_KILL_SCRIPT,
            [this_full, run_script_full, 0, 0, 0, 0, 0, 0],
        )?;
        if r != 0 {
            return Ok(());
        }
    }
    let mut dead = c.lw(this_lo.wrapping_add(NODE_DEAD_KIND));
    if dead == 0 {
        call_full(
            c,
            WORLD_OBJ_REPLACE_WITH_DEAD_NODE,
            [this_full, 0, 0, 0, 0, 0, 0, 0],
        )?;
        dead = c.lw(this_lo.wrapping_add(NODE_DEAD_KIND));
    }
    if dead != NODE_RESTORABLE_DEAD {
        return Ok(());
    }
    if this_full == 0 {
        return Ok(());
    }
    let vt = c.lw(this_lo.wrapping_add(NODE_VTABLE));
    let slot = VSlot::read(c, vt, 8);
    let adjusted = sx(this_lo.wrapping_add(slot.delta as u32));
    call_full(c, slot.func as u32, [adjusted, 3, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

// --- MeshAnim_Save (0x352a58). ----------------------------------------------------------------

/// `void MeshAnim_Save(MeshAnim* self, Stream* stream)` (0x352a58): save the world-object base
/// through `WorldObj_Save`, then write the 0x0c-byte block at `self+0x1c` through the stream's
/// vtable slot at `+8` (with `stream + delta` as `this`).
pub fn mesh_anim_save(c: &mut Cpu, this_full: u64, stream_full: u64) -> R<()> {
    call_full(
        c,
        WORLD_OBJ_SAVE,
        [this_full, stream_full, 0, 0, 0, 0, 0, 0],
    )?;
    let stream_lo = stream_full as u32;
    let vt = c.lw(stream_lo);
    let slot = VSlot::read(c, vt, 8);
    let a0 = sx(stream_lo.wrapping_add(slot.delta as u32));
    let a1 = sx((this_full as u32).wrapping_add(NODE_FADE));
    call_full(c, slot.func as u32, [a0, a1, 0x0c, 0, 0, 0, 0, 0])?;
    Ok(())
}

// --- MeshAnim_Render (0x352810). --------------------------------------------------------------

/// The quaternion-to-matrix VU0 sequence: the first three rows of the rotation matrix of `q`
/// (`vf5 = 2q`, `vf6 = 2q*q`, `vf7 = 2q*w`, `vf8 = cross terms`), with row 3 taken raw from the
/// translation quad at `pos_addr`; written to the 0x40-byte matrix at `out`.
fn bone_matrix(c: &mut Cpu, rot_addr: u32, pos_addr: u32, out: u32) {
    let q = rdq(c, rot_addr);
    let pos = c.bus.read128(pos_addr);
    let [x, y, z, w] = q;
    let (zero, one) = (VuF32::ZERO, VuF32::ONE);
    let (x2, y2, z2) = (x + x, y + y, z + z);
    let sq = [x2 * x, y2 * y, z2 * z];
    let sw = [x2 * w, y2 * w, z2 * w];
    let cross = [
        VuF32::madd(y2 * z, zero, zero),
        VuF32::madd(z2 * x, zero, zero),
        VuF32::madd(x2 * y, zero, zero),
    ];
    let m00 = VuF32::msub(one - sq[1], one, sq[2]);
    let m11 = VuF32::msub(one - sq[2], one, sq[0]);
    let m22 = VuF32::msub(one - sq[0], one, sq[1]);
    let m01 = VuF32::madd(zero + cross[2], one, sw[2]);
    let m12 = VuF32::madd(zero + cross[0], one, sw[0]);
    let m10 = VuF32::msub(zero + cross[2], one, sw[2]);
    let m02 = VuF32::msub(zero + cross[1], one, sw[1]);
    let m21 = VuF32::msub(zero + cross[0], one, sw[0]);
    let m20 = VuF32::madd(zero + cross[1], one, sw[1]);
    let rows = [
        [m00, m01, m02, zero],
        [m10, m11, m12, zero],
        [m20, m21, m22, zero],
    ];
    for (k, row) in rows.into_iter().enumerate() {
        wrq(c, out.wrapping_add(0x10 * k as u32), row);
    }
    c.bus.write128(out.wrapping_add(0x30), pos);
}

/// `void MeshAnim_Render(MeshAnim* self)` (0x352810): nothing when the fade is <= 0 or any of
/// the model's parts belongs to an object not visible in the frame visibility table. Otherwise
/// build one 0x40-byte matrix per bone (rotation quaternion + raw translation row) in the old
/// `0x610`-byte frame and call the graphics manager's skinned-mesh draw slot (`+0x2f8`) with
/// `alpha` in `f12`, `a3 = D_004FF1A0`, matrices in `t0`, `t1 = 0`, `t2 = 0x420`.
pub fn mesh_anim_render(c: &mut Cpu, this_full: u64) -> R<()> {
    let me = this_full as u32;
    let fade = rdf(c, me.wrapping_add(NODE_FADE));
    if fade.le(FpuF32::ZERO) {
        return Ok(());
    }
    with_frame(c, RENDER_FRAME, |c, frame| -> R<()> {
        let model_full = c.lw(me.wrapping_add(NODE_MODEL));
        let model = model_full as u32;
        let skeleton = c.lw(model.wrapping_add(MODEL_SKELETON));
        let counts = c.lw((skeleton as u32).wrapping_add(SKELETON_LIST));
        let part_count = c.lw(counts as u32);
        if (part_count as i64) > 0 {
            let cache = current_cache(c);
            let (textures, count) = shared_textures(c, cache);
            let count_word = sx(count);
            let parts = c.lw(model.wrapping_add(MODEL_PARTS));
            let mut next_part = sx((parts as u32).wrapping_add(PART_STRIDE));
            let mut t2: u64 = 0;
            loop {
                let part = c.lw(next_part as u32);
                let id_raw = c.lh((part as u32).wrapping_add(PART_ID));
                let id = sx((id_raw as u32) & 0x00ff_ffff);
                let visible = if count_word < id {
                    false
                } else {
                    let at = sx(((id as u32) << 2).wrapping_add(textures));
                    let flags = table_word(c, at as u32) as i32 as i64 as u64;
                    (flags & VIS_MASK_HIGH) != 0
                };
                if !visible {
                    return Ok(());
                }
                t2 = sx((t2 as u32).wrapping_add(1));
                if !((t2 as i64) < (part_count as i64)) {
                    break;
                }
                next_part = sx((next_part as u32).wrapping_add(PART_STRIDE));
                if event_due(c) {
                    deliver_event_here(c, RENDER_HEAD_PARTS);
                }
            }
        }

        let skeleton = c.lw(model.wrapping_add(MODEL_SKELETON));
        let skel_lo = skeleton as u32;
        let bone_count = c.lw(skel_lo.wrapping_add(SKELETON_COUNT));
        if (bone_count as i64) > 0 {
            let mut a0 = sx(me.wrapping_add(NODE_POSITIONS));
            let mut v1 = sx(frame);
            let mut i: u64 = 0;
            loop {
                let pos = a0 as u32;
                let rot = pos.wrapping_sub(NODE_POSITIONS - NODE_ROTATIONS);
                bone_matrix(c, rot, pos, v1 as u32);
                i = sx((i as u32).wrapping_add(1));
                a0 = sx((a0 as u32).wrapping_add(0x10));
                let n = c.lw(skel_lo.wrapping_add(SKELETON_COUNT));
                let more = (i as i64) < (n as i64);
                v1 = sx((v1 as u32).wrapping_add(0x40));
                if !more {
                    break;
                }
                if event_due(c) {
                    deliver_event_here(c, RENDER_HEAD_BONES);
                }
            }
        }

        let limit = rdf(c, me.wrapping_add(NODE_ALPHA_LIMIT));
        let mut alpha = FpuF32::ONE;
        if FpuF32::ZERO.le(limit) {
            let fade = rdf(c, me.wrapping_add(NODE_FADE));
            if fade.le(limit) {
                alpha = fade;
            }
        }
        let gp_lo = c.g[GP][0] as u32;
        let gfx = c.lw(gp_lo.wrapping_add(GP_GFX));
        let vt = c.lw((gfx as u32).wrapping_add(GFX_VTABLE));
        let slot = VSlot::read(c, vt, GFX_DRAW_SLOT);
        let model_full = c.lw(me.wrapping_add(NODE_MODEL));
        let mesh_full = c.lw((model_full as u32).wrapping_add(MODEL_PARTS));
        let a0 = sx((gfx as u32).wrapping_add(slot.delta as u32));
        let a3 = sx(DRAW_STATIC_MATRIX);
        c.f[12] = alpha.0;
        let _ = call_full(
            c,
            slot.func as u32,
            [a0, model_full, mesh_full, a3, sx(frame), 0, DRAW_PARAM, 0],
        )?;
        Ok(())
    })
}

// --- MeshAnim_Update (0x352500). --------------------------------------------------------------

/// `void MeshAnim_Update(sDebris* self)` (0x352500): decrement the life timer by the frame
/// delta when it is positive and kill the instance (`vt+0x110`, argument 1) when it runs out;
/// return when the timer is <= 0. Otherwise spin each part (rotation quaternion times the
/// axis-angle quaternion of half its spin, renormalised on VU0) and move it
/// (`position += velocity`, `velocity.z += gravity * -980 * dt`).
pub fn mesh_anim_update(c: &mut Cpu, this_full: u64) -> R<()> {
    let me = this_full as u32;
    with_frame(c, 0xb0, |c, _frame| -> R<()> {
        let timer = rdf(c, me.wrapping_add(NODE_FADE));
        let mut current = timer;
        if FpuF32::ZERO.lt(timer) {
            let timer_obj = c.lw((c.g[GP][0] as u32).wrapping_add(GP_FRAME_TIMER));
            let dt = FpuF32(c.bus.read32((timer_obj as u32).wrapping_add(FRAME_DELTA)));
            let next = timer - dt;
            c.bus.write32(me.wrapping_add(NODE_FADE), next.0);
            if next.le(FpuF32::ZERO) {
                let vt = c.lw(me.wrapping_add(NODE_VTABLE));
                let slot = VSlot::read(c, vt, NODE_KILL_SLOT);
                let a0 = sx(me.wrapping_add(slot.delta as u32));
                let _ = call_full(c, slot.func as u32, [a0, 1, 0, 0, 0, 0, 0, 0])?;
                return Ok(());
            }
            current = rdf(c, me.wrapping_add(NODE_FADE));
        }
        if !FpuF32::ZERO.lt(current) {
            return Ok(());
        }

        let model = c.lw(me.wrapping_add(NODE_MODEL)) as u32;
        let skel = c.lw(model.wrapping_add(MODEL_SKELETON));
        let skel_lo = skel as u32;
        let count = c.lw(skel_lo.wrapping_add(SKELETON_COUNT));
        if (count as i64) > 0 {
            let mut rot = sx(me.wrapping_add(NODE_ROTATIONS));
            let mut spin = sx(me.wrapping_add(NODE_SPIN));
            let mut i: u64 = 0;
            loop {
                let angle = FpuF32(c.bus.read32(spin as u32)) * FpuF32(HALF_F32);
                let (sin, cos) = sin_cos(angle);
                spin = sx((spin as u32).wrapping_add(4));
                i = sx((i as u32).wrapping_add(1));
                let rot_lo = rot as u32;
                let axis_x = FpuF32(
                    c.bus
                        .read32(rot_lo.wrapping_add(NODE_AXES - NODE_ROTATIONS)),
                );
                let axis_y = FpuF32(
                    c.bus
                        .read32(rot_lo.wrapping_add(NODE_AXES - NODE_ROTATIONS + 4)),
                );
                let axis_z = FpuF32(
                    c.bus
                        .read32(rot_lo.wrapping_add(NODE_AXES - NODE_ROTATIONS + 8)),
                );
                let q = [
                    VuF32((sin * axis_x).0),
                    VuF32((sin * axis_y).0),
                    VuF32((sin * axis_z).0),
                    VuF32(cos.0),
                ];
                let old_rot = rdq(c, rot_lo);
                let new_rot = qmul(old_rot, q);
                let sq = [
                    new_rot[0] * new_rot[0],
                    new_rot[1] * new_rot[1],
                    new_rot[2] * new_rot[2],
                    new_rot[3] * new_rot[3],
                ];
                let one = VuF32::ONE;
                let acc = sq[0] + sq[1];
                let acc = VuF32::madd(acc, one, sq[2]);
                let norm = VuF32::madd(acc, one, sq[3]);
                let inv = VuF32::rsqrt(one, norm);
                let normalized = [
                    new_rot[0] * inv,
                    new_rot[1] * inv,
                    new_rot[2] * inv,
                    new_rot[3] * inv,
                ];
                wrq(c, rot_lo, normalized);
                let n = c.lw(skel_lo.wrapping_add(SKELETON_COUNT));
                let more = (i as i64) < (n as i64);
                rot = sx((rot as u32).wrapping_add(0x10));
                if !more {
                    break;
                }
                if event_due(c) {
                    deliver_event_here(c, NODE_UPDATE_HEAD_SPIN);
                }
            }
        }

        let count = c.lw(skel_lo.wrapping_add(SKELETON_COUNT));
        if (count as i64) > 0 {
            let mut vel = sx(me.wrapping_add(NODE_VELOCITIES));
            let mut i: u64 = 0;
            loop {
                let vel_lo = vel as u32;
                let pos_lo = vel_lo.wrapping_sub(NODE_VELOCITIES - NODE_POSITIONS);
                let p = rdq(c, pos_lo);
                let v = rdq(c, vel_lo);
                wrq(
                    c,
                    pos_lo,
                    [p[0] + v[0], p[1] + v[1], p[2] + v[2], p[3] + v[3]],
                );
                i = sx((i as u32).wrapping_add(1));
                let gravity = rdf(c, me.wrapping_add(NODE_GRAVITY));
                let timer_obj = c.lw((c.g[GP][0] as u32).wrapping_add(GP_FRAME_TIMER));
                let g = gravity * FpuF32(NEG_980_BITS);
                let dt = FpuF32(c.bus.read32((timer_obj as u32).wrapping_add(FRAME_DELTA)));
                let dz = g * dt;
                let v3 = rdq(c, vel_lo);
                let zero = VuF32::ZERO;
                wrq(
                    c,
                    vel_lo,
                    [
                        v3[0] + zero,
                        v3[1] + zero,
                        v3[2] + VuF32(dz.0),
                        v3[3] + zero,
                    ],
                );
                let n = c.lw(skel_lo.wrapping_add(SKELETON_COUNT));
                let more = (i as i64) < (n as i64);
                vel = sx((vel as u32).wrapping_add(0x10));
                if !more {
                    break;
                }
                if event_due(c) {
                    deliver_event_here(c, NODE_UPDATE_HEAD_MOVE);
                }
            }
        }
        Ok(())
    })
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

fn a_instances_man_resolve_handle(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = instances_man_resolve_handle(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, Ok(v));
}

fn a_intersect_info_set_source(c: &mut Cpu) {
    let ra = c.g[RA][0];
    intersect_info_set_source(c, arg(c, 0), arg(c, 1));
    done_void(c, ra, Ok(()));
}

fn a_intersect_info_get_duration(c: &mut Cpu) {
    let v = intersect_info_get_duration(c, arg(c, 0));
    set_fret(c, v);
    ret(c);
}

fn a_intersect_info_eval_derivative(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = intersect_info_eval_derivative(c, arg64(c, 0), arg64(c, 1), arg64(c, 2), farg(c, 0));
    done_void(c, ra, r);
}

fn a_mesh_anim_kill_restorable(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = mesh_anim_kill_restorable(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_mesh_anim_save(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = mesh_anim_save(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_mesh_anim_render(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = mesh_anim_render(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_mesh_anim_update(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = mesh_anim_update(c, arg64(c, 0));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0035_12c0,
        a_instances_man_resolve_handle,
        "InstancesMan_ResolveHandle",
    ),
    (
        0x0035_1398,
        a_intersect_info_set_source,
        "IntersectInfo_SetSource",
    ),
    (
        0x0035_1508,
        a_intersect_info_get_duration,
        "IntersectInfo_GetDuration",
    ),
    (
        0x0035_1660,
        a_intersect_info_eval_derivative,
        "IntersectInfo_EvalDerivative",
    ),
    (
        0x0035_2708,
        a_mesh_anim_kill_restorable,
        "MeshAnim_KillRestorable",
    ),
    (0x0035_2a58, a_mesh_anim_save, "MeshAnim_Save"),
    (0x0035_2810, a_mesh_anim_render, "MeshAnim_Render"),
    (0x0035_2500, a_mesh_anim_update, "MeshAnim_Update"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::hold_live;
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::world::World;

    const GP_VIS_TABLES: u32 = 0x16c8;

    /// This module's gate word and magic (`target/gate/native/n22/gates.tsv` row `instanceman`).
    const GATE: u32 = DATA + 0x2c70;
    const MAGIC: u32 = 0x5e22_0018;

    const RESULT: u32 = DATA + 0x10000;
    const CURVE_COUNT: u32 = 0x00;
    const RENDER_OLD_HEAD: u32 = 0x0035_2810;
    const CFG: u32 = DATA + 0x10100;
    const CFG_RUN_RET: u32 = 0x00;
    const CFG_DEAD: u32 = 0x08;
    const CFG_NEW_VT: u32 = 0x10;
    const CFG_SAVE_RET: u32 = 0x18;

    /// `Math_SinCos`'s `.lit4` constants (read by the real generated leaf in the old body).
    const GP_TWO_OVER_PI: u32 = 0x2ec0;
    const GP_HALF_PI: u32 = 0x2ebc;
    const GP_SIN_POLY: u32 = 0x2eb8;

    fn put16(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
    }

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

    fn fill_floats(c: &mut Cpu, r: &mut Rng, at: u32, words: u32, mode: u32) {
        for i in 0..words {
            let v = match mode {
                0 => r.edge_f32(),
                1 => r.next_u32(),
                _ => r.f32(4.0),
            };
            c.bus.write32(at.wrapping_add(4 * i), v);
        }
    }

    fn delta_for(seed: u32, r: &mut Rng) -> i16 {
        match seed % 6 {
            0 => 0,
            1 => 4,
            2 => -4,
            3 => 0x7ffc,
            4 => i16::MIN,
            _ => (r.next_u32() as i16) & !3,
        }
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    fn fake_run_kill_script(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_run_kill_script),
                ssx3_ee::s11::f_0034fcc0__generated,
            );
        }
        c.g[V0][0] = c.bus.read64(CFG + CFG_RUN_RET);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_replace_dead(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_replace_dead),
                ssx3_ee::s11::f_0034fe28__generated,
            );
        }
        let this = c.g[A0][0] as u32;
        let kind = c.bus.read32(CFG + CFG_DEAD);
        c.bus.write32(this.wrapping_add(NODE_DEAD_KIND), kind);
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_world_obj_save(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_world_obj_save),
                ssx3_ee::s11::f_0034fe90__generated,
            );
        }
        let stream = c.g[A1][0] as u32;
        let new_vt = c.bus.read32(CFG + CFG_NEW_VT);
        if new_vt != 0 {
            c.bus.write32(stream, new_vt);
        }
        c.g[V0][0] = c.bus.read64(CFG + CFG_SAVE_RET);
        c.pc = c.g[RA][0] as u32;
    }

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            use std::ptr::addr_of_mut;
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_0034FCC0),
                fake_run_kill_script,
                prev_cell(fake_run_kill_script),
            );
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_0034FE28),
                fake_replace_dead,
                prev_cell(fake_replace_dead),
            );
            hook(
                addr_of_mut!(ssx3_ee::s11::OVERRIDE_0034FE90),
                fake_world_obj_save,
                prev_cell(fake_world_obj_save),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write64(RESULT, 0);
        for i in 0..0x40u32 {
            c.bus.write32(CFG + 4 * i, 0);
        }
        arm(c);
        r
    }

    macro_rules! pair_u64 {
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

    // --- InstancesMan_ResolveHandle. -----------------------------------------------------------
    // Branches: generation match (resolve + writes) and mismatch (return 0); index 0..3 with
    // random high bits in both pointer lanes (ignored); flags word and RID word random/signed;
    // mismatching stored generation.

    pair_u64!(
        old_resolve_handle,
        new_resolve_handle,
        ssx3_ee::s11::f_003512c0__generated,
        a_instances_man_resolve_handle
    );

    #[test]
    fn instances_man_resolve_handle_boundary() {
        const ENTRY: u32 = 0x0035_12c0;
        fakes::boundary_mapped(
            old_resolve_handle,
            new_resolve_handle,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                let this = DATA + 0x20000;
                let slots = DATA + 0x21000;
                fill(c, &mut r, this, 0x20 / 4);
                fill(c, &mut r, slots, (4 * SLOT_STRIDE) / 4);
                let index = (seed % 4) as u32;
                let generation = (r.next_u32() & 0xff) as u32;
                let low = generation;
                let stored = if seed % 3 == 0 {
                    generation
                } else {
                    generation + 0x100
                };
                put32(c, this + POOL_GEN, stored);
                put32(c, this + POOL_SLOTS, slots);
                let slot = slots + index * SLOT_STRIDE;
                put32(c, slot + SLOT_FLAGS, r.next_u32());
                put32(c, slot + SLOT_RID, r.next_u32());
                let handle = high_bits(&mut r, seed / 2) | (((index << 8) | low) as u64);
                c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
                c.g[A1][0] = handle;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- IntersectInfo_SetSource. -------------------------------------------------------------
    // Branches: none (straight line); src aliases info+0x40, info+0x44, info or is separate.

    pair_void!(
        old_set_source,
        new_set_source,
        ssx3_ee::s11::f_00351398__generated,
        a_intersect_info_set_source
    );

    #[test]
    fn intersect_info_set_source_boundary() {
        const ENTRY: u32 = 0x0035_1398;
        fakes::boundary_mapped(
            old_set_source,
            new_set_source,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                let info = DATA + 0x20000;
                let src = match seed % 4 {
                    0 => info + INFO_SOURCE,
                    1 => info + INFO_SOURCE + 4,
                    2 => info,
                    _ => DATA + 0x21000,
                };
                fill(c, &mut r, info, 0x80 / 4);
                if seed % 4 == 3 {
                    fill(c, &mut r, src, 0x40 / 4);
                }
                c.g[A0][0] = high_bits(&mut r, seed) | info as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | src as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- IntersectInfo_GetDuration. -----------------------------------------------------------
    // Branches: action null, cell null (b == 0), out pointer null, valid float (edge/random);
    // returns 0.0 in the three null cases.

    fn old_get_duration(c: &mut Cpu) {
        ssx3_ee::s11::f_00351508__generated(c);
        let v = c.f[0];
        c.bus.write32(RESULT, v);
    }

    fn new_get_duration(c: &mut Cpu) {
        a_intersect_info_get_duration(c);
        let v = c.f[0];
        c.bus.write32(RESULT, v);
    }

    #[test]
    fn intersect_info_get_duration_boundary() {
        const ENTRY: u32 = 0x0035_1508;
        fakes::boundary_mapped(
            old_get_duration,
            new_get_duration,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                let info = DATA + 0x20000;
                let action = DATA + 0x20100;
                let cell = DATA + 0x20200;
                let b = DATA + 0x20300;
                let out = DATA + 0x20400;
                fill(c, &mut r, info, 0x60 / 4);
                fill(c, &mut r, action, 0x40 / 4);
                fill(c, &mut r, cell, 0x10 / 4);
                fill(c, &mut r, b, 0x20 / 4);
                fill(c, &mut r, out, 0x20 / 4);
                put32(c, info + INFO_SOURCE, action);
                put32(c, out + 0x10, r.edge_f32());
                match seed % 5 {
                    0 => put32(c, action + INFO_CURVES, 0),
                    1 => {
                        put32(c, action + INFO_CURVES, cell);
                        put32(c, cell, 0);
                    }
                    2 => {
                        put32(c, action + INFO_CURVES, cell);
                        put32(c, cell, b);
                        put32(c, b + 4, 0);
                    }
                    _ => {
                        put32(c, action + INFO_CURVES, cell);
                        put32(c, cell, b);
                        put32(c, b + 4, out);
                    }
                }
                c.g[A0][0] = high_bits(&mut r, seed) | info as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- IntersectInfo_EvalDerivative. --------------------------------------------------------
    // Branches: mask bit off (zero output) and on; segment in range (no call) and out of range
    // (real `IntersectInfo_FindKeySegment`, which also advances the stored key); t 2.5 / 7.0 /
    // 20.0 / edge; full high bits in self/vel/rot (self is forwarded whole on the first call);
    // vel == rot alias on every seventh seed; full 64-bit `a2` forwarded to the finder.

    pair_void!(
        old_eval_derivative,
        new_eval_derivative,
        ssx3_ee::s11::f_00351660__generated,
        a_intersect_info_eval_derivative
    );

    #[test]
    fn intersect_info_eval_derivative_boundary() {
        const ENTRY: u32 = 0x0035_1660;
        fakes::boundary_mapped(
            old_eval_derivative,
            new_eval_derivative,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                let this = DATA + 0x20000;
                let curveset = DATA + 0x21000;
                let curves = DATA + 0x21100;
                let curve = DATA + 0x22000;
                let segs = DATA + 0x23000;
                let vel = DATA + 0x24000;
                let rot = DATA + 0x24100;
                fill(c, &mut r, this, 0x80 / 4);
                fill(c, &mut r, curveset, 0x40 / 4);
                fill(c, &mut r, curves, 0x80 / 4);
                fill(c, &mut r, curve, 0x10 / 4);
                fill(c, &mut r, segs, 0x60 / 4);
                fill(c, &mut r, vel, 0x20 / 4);
                fill(c, &mut r, rot, 0x20 / 4);
                put32(c, this + INFO_SOURCE, curveset);
                let masks = [0xffffu32, 0x5555, 0x00ff, 0x0001];
                put32(c, curveset + INFO_CURVE_TABLE, masks[(seed % 4) as usize]);
                put32(c, curveset + INFO_CURVES, curves);
                for j in 0..16u32 {
                    put32(c, curves + 4 * j, curve);
                    put32(c, this + 4 * j, r.next_u32() % 3);
                }
                put32(c, curve + CURVE_COUNT, 3);
                put32(c, curve + CURVE_SEGS, segs);
                for k in 0..3u32 {
                    let s = segs + k * SEG_STRIDE;
                    put32(c, s + SEG_A, r.edge_f32());
                    put32(c, s + SEG_B, r.edge_f32());
                    put32(c, s + SEG_C, r.edge_f32());
                    if (seed + k) % 2 == 0 {
                        put32(c, s + SEG_LO, 0.0f32.to_bits());
                        put32(c, s + SEG_HI, 5.0f32.to_bits());
                    } else {
                        put32(c, s + SEG_LO, 5.0f32.to_bits());
                        put32(c, s + SEG_HI, 10.0f32.to_bits());
                    }
                }
                let t = match seed % 3 {
                    0 => 20.0f32,
                    1 => 2.5f32,
                    _ => f32::from_bits(r.edge_f32()),
                };
                c.f[12] = t.to_bits();
                c.f[13] = r.edge_f32();
                let vel_full = high_bits(&mut r, seed / 2) | vel as u64;
                let rot_full = if seed % 7 == 0 {
                    vel_full
                } else {
                    high_bits(&mut r, seed / 3) | rot as u64
                };
                c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
                c.g[A1][0] = vel_full;
                c.g[A2][0] = rot_full;
                c.g[A3][0] = 0;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- MeshAnim_KillRestorable. -------------------------------------------------------------
    // Branches: run_script zero / nonzero (including high-only nonzero); script accepts
    // (nonzero return -> early return) or declines (0); dead node kind initially 0 (replace, whose
    // fake writes 0/2/7), 2 or 7; final kind 2 with self null (skip) and non-null (vtable slot 1
    // with signed deltas); self high bits ignored by addressing.

    pair_void!(
        old_kill_restorable,
        new_kill_restorable,
        ssx3_ee::s11::f_00352708__generated,
        a_mesh_anim_kill_restorable
    );

    #[test]
    fn mesh_anim_kill_restorable_boundary() {
        const ENTRY: u32 = 0x0035_2708;
        fakes::boundary(old_kill_restorable, new_kill_restorable, 120, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            let this = DATA + 0x20000;
            let vt = DATA + 0x21000;
            fill(c, &mut r, this, 0x700 / 4);
            fill(c, &mut r, vt, 0x20 / 4);
            put32(c, this + NODE_VTABLE, vt);
            put16(c, vt + 8, delta_for(seed, &mut r) as u16);
            put32(c, vt + 0xc, fakes::FAKE);
            let script = match seed % 4 {
                0 => 0u64,
                1 => 1,
                2 => 0x0000_0001_0000_0000,
                _ => 0xffff_ffff_ffff_ffff,
            };
            let run_ret = match (seed / 4) % 3 {
                0 => 0u64,
                1 => 1,
                _ => 0x0000_0001_0000_0000,
            };
            put64(c, CFG + CFG_RUN_RET, run_ret);
            put32(c, CFG + CFG_DEAD, [0u32, 2, 7][(seed / 3) as usize % 3]);
            let initial_dead = match (seed / 5) % 4 {
                0 => 0u32,
                1 => 2,
                2 => 7,
                _ => 1,
            };
            let null_self = seed % 13 == 0;
            let this_full = if null_self { 0 } else { this as u64 };
            if null_self {
                put32(c, 0x6b0, 2);
            } else {
                put32(c, this + NODE_DEAD_KIND, initial_dead);
            }
            c.g[A0][0] = this_full;
            c.g[A1][0] = script;
            c.g[A2][0] = 0;
            c.g[A3][0] = 0;
        });
    }

    // --- MeshAnim_Save. ----------------------------------------------------------------------
    // Branches: none inside (two calls); the gated WorldObj_Save fake may repoint the stream's
    // vtable to a second slot with another signed delta, and the second call gets the adjusted
    // stream pointer, `self + 0x1c` and size 0x0c; high bits of self/stream are forwarded whole to
    // WorldObj_Save and stripped for the slot `this`.

    pair_void!(
        old_save,
        new_save,
        ssx3_ee::s11::f_00352a58__generated,
        a_mesh_anim_save
    );

    #[test]
    fn mesh_anim_save_boundary() {
        const ENTRY: u32 = 0x0035_2a58;
        fakes::boundary(old_save, new_save, 64, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            let this = DATA + 0x20000;
            let stream = DATA + 0x21000;
            let vt1 = DATA + 0x22000;
            let vt2 = DATA + 0x22100;
            fill(c, &mut r, this, 0x80 / 4);
            fill(c, &mut r, stream, 0x20 / 4);
            fill(c, &mut r, vt1, 0x20 / 4);
            fill(c, &mut r, vt2, 0x20 / 4);
            put32(c, stream, vt1);
            put16(c, vt1 + 8, delta_for(seed, &mut r) as u16);
            put32(c, vt1 + 0xc, fakes::FAKE);
            put16(c, vt2 + 8, delta_for(seed / 3, &mut r) as u16);
            put32(c, vt2 + 0xc, fakes::FAKE);
            put64(c, CFG + CFG_SAVE_RET, full64(&mut r));
            put32(c, CFG + CFG_NEW_VT, if seed % 3 == 0 { vt2 } else { 0 });
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | stream as u64;
            c.g[A2][0] = 0;
            c.g[A3][0] = 0;
        });
    }

    // --- MeshAnim_Render. --------------------------------------------------------------------
    // Branches: fade <= 0 (return), fade > 0; part count <= 0 and positive with all visible,
    // hidden by count < id, hidden by flags with only the low byte, visible with high flag bits,
    // and a negative part id; bone count <= 0 and 1..3 with quaternion/translation matrices;
    // alpha limit < 0 (1.0), fade <= limit (fade), fade > limit (1.0); vtable draw slot with
    // signed deltas. Event back edges are not reached at 60 Hz.

    pair_void!(
        old_render,
        new_render,
        ssx3_ee::s11::f_00352810__generated,
        a_mesh_anim_render
    );

    #[test]
    fn mesh_anim_render_boundary() {
        const ENTRY: u32 = RENDER_OLD_HEAD;
        fakes::boundary(old_render, new_render, 120, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            let me = DATA + 0x20000;
            let model = DATA + 0x21000;
            let skeleton = DATA + 0x22000;
            let counts = DATA + 0x23000;
            let parts = DATA + 0x24000;
            let part_base = DATA + 0x25000;
            let vis_holder = DATA + 0x26000;
            let vis = DATA + 0x26100;
            let rec = DATA + 0x26200;
            let flags = DATA + 0x26300;
            let gfx = DATA + 0x28000;
            let vt = DATA + 0x29000;
            fill(c, &mut r, me, 0x700 / 4);
            fill(c, &mut r, model, 0x100 / 4);
            fill(c, &mut r, skeleton, 0x20 / 4);
            fill(c, &mut r, counts, 0x10 / 4);
            fill(c, &mut r, parts, 0x80 / 4);
            fill(c, &mut r, part_base, 0x100 / 4);
            fill(c, &mut r, vis_holder, 0x10 / 4);
            fill(c, &mut r, vis, 0x10 / 4);
            fill(c, &mut r, rec, 0x60 / 4);
            fill(c, &mut r, flags, 0x40 / 4);
            fill(c, &mut r, vt, 0x20 / 4);
            fill_floats(c, &mut r, me + NODE_FADE, 4, seed % 3);
            let fade = match seed % 6 {
                0 => 0.0f32,
                1 => -0.5f32,
                n => 0.5f32 + (n as f32) * 0.1f32,
            };
            put32(c, me + NODE_FADE, fade.to_bits());
            let alpha_limit = match (seed / 6) % 3 {
                0 => -1.0f32,
                1 => fade * 0.5f32,
                _ => fade + 1.0f32,
            };
            put32(c, me + NODE_ALPHA_LIMIT, alpha_limit.to_bits());
            put32(c, me + NODE_MODEL, model);
            put32(c, model + MODEL_SKELETON, skeleton);
            put32(c, skeleton + SKELETON_LIST, counts);
            let n_parts = match (seed / 3) % 6 {
                0 => 0i32,
                1 => -1,
                n => (n - 1) as i32,
            };
            put32(c, counts, n_parts as u32);
            put32(c, model + MODEL_PARTS, parts);
            put32(c, GAME_GP + GP_VIS_TABLES, vis_holder);
            put32(c, vis_holder, vis);
            hold_live::<World>(c, vis_holder);
            put32(c, vis + 4, rec);
            put32(c, rec + VIS_TABLE_COUNT, 6);
            put32(c, rec + VIS_TABLE_ENTRIES, flags);
            let vis_mode = seed % 5;
            for id in 0..8u32 {
                let w = if vis_mode == 2 && id == 2 {
                    r.next_u32() & 0xff
                } else {
                    r.next_u32() | 0x100
                };
                put32(c, flags + 4 * id, w);
            }
            for i in 0..4u32 {
                let part = part_base + 0x10 * i;
                put32(c, parts + 4 + 4 * i, part);
                let id: i16 = match vis_mode {
                    1 if i == 0 => 7,
                    2 if i == 0 => 2,
                    4 if i == 0 => -1,
                    _ => (r.next_u32() % 6) as i16,
                };
                put16(c, part, id as u16);
            }
            let n_bones = match (seed / 7) % 5 {
                0 => 0i32,
                1 => -1,
                n => n as i32,
            };
            put32(c, skeleton + SKELETON_COUNT, n_bones as u32);
            for b in 0..4u32 {
                fill_floats(c, &mut r, me + NODE_ROTATIONS + 0x10 * b, 4, seed % 3);
                fill_floats(c, &mut r, me + NODE_POSITIONS + 0x10 * b, 4, (seed / 2) % 3);
            }
            put16(c, vt + GFX_DRAW_SLOT, delta_for(seed, &mut r) as u16);
            put32(c, vt + GFX_DRAW_SLOT + 4, fakes::FAKE);
            put32(c, GAME_GP + GP_GFX, gfx);
            put32(c, gfx + GFX_VTABLE, vt);
            c.g[A0][0] = high_bits(&mut r, seed) | me as u64;
            c.g[A1][0] = 0;
            c.g[A2][0] = 0;
            c.g[A3][0] = 0;
        });
    }

    // --- MeshAnim_Update. --------------------------------------------------------------------
    // Branches: timer <= 0 (no update), positive timer that expires (timer store + vtable kill
    // slot + unwind return), positive timer that stays alive; part count <= 0, negative and 1..3
    // (spin with folded Math_SinCos and VU quaternion product/normalisation, then velocity and
    // gravity move); signed kill deltas. The old body's Math_SinCos calls are dropped from the
    // call log (the pure core replaces them) and the 60 Hz fixtures never reach loop events.

    pair_void!(
        old_update,
        new_update,
        ssx3_ee::s11::f_00352500__generated,
        a_mesh_anim_update
    );

    fn drop_sin_cos(c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        if r[0] as u32 == 0x0031_be50 {
            fakes::Map::Drop(0)
        } else {
            fakes::kernel_map(c, r)
        }
    }

    #[test]
    fn mesh_anim_update_boundary() {
        const ENTRY: u32 = 0x0035_2500;
        fakes::boundary_mapped(
            old_update,
            new_update,
            120,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                let me = DATA + 0x20000;
                let model = DATA + 0x21000;
                let skeleton = DATA + 0x22000;
                let timer_obj = DATA + 0x23000;
                let vt = DATA + 0x24000;
                fill(c, &mut r, me, 0x700 / 4);
                fill(c, &mut r, model, 0x100 / 4);
                fill(c, &mut r, skeleton, 0x20 / 4);
                fill(c, &mut r, timer_obj, 0x20 / 4);
                fill(c, &mut r, vt, 0x120 / 4);
                let dt = [1.0f32 / 60.0, 1.0 / 30.0, 1.0 / 120.0][(seed % 3) as usize];
                put32(c, GAME_GP + GP_FRAME_TIMER, timer_obj);
                put32(c, timer_obj + FRAME_DELTA, dt.to_bits());
                let timer = match (seed / 4) % 4 {
                    0 => -0.5f32 * ((seed % 3) as f32),
                    1 => dt * 0.5,
                    2 => dt * 2.0,
                    _ => 1.0 + (seed % 100) as f32 * 0.01,
                };
                put32(c, me + NODE_FADE, timer.to_bits());
                put32(c, me + NODE_VTABLE, vt);
                put16(c, vt + NODE_KILL_SLOT, delta_for(seed, &mut r) as u16);
                put32(c, vt + NODE_KILL_SLOT + 4, fakes::FAKE);
                put32(c, me + NODE_MODEL, model);
                put32(c, model + MODEL_SKELETON, skeleton);
                let count = match (seed / 7) % 5 {
                    0 => 0i32,
                    1 => -1,
                    n => n as i32,
                };
                put32(c, skeleton + SKELETON_COUNT, count as u32);
                put32(c, me + NODE_GRAVITY, r.f32(2.0));
                for k in 0..4u32 {
                    fill_floats(c, &mut r, me + NODE_ROTATIONS + 0x10 * k, 4, seed % 3);
                    fill_floats(c, &mut r, me + NODE_AXES + 0x10 * k, 4, (seed / 2) % 3);
                    put32(c, me + NODE_SPIN + 4 * k, r.f32(6.0));
                    fill_floats(c, &mut r, me + NODE_POSITIONS + 0x10 * k, 4, seed % 3);
                    fill_floats(
                        c,
                        &mut r,
                        me + NODE_VELOCITIES + 0x10 * k,
                        4,
                        (seed / 3) % 3,
                    );
                }
                put32(c, GAME_GP - GP_TWO_OVER_PI, 0x3f22_f983);
                put32(c, GAME_GP - GP_HALF_PI, 0x3fc9_0fdb);
                put32(c, GAME_GP - GP_SIN_POLY, 0x3638_ef1f);
                put32(c, GAME_GP - GP_SIN_POLY + 4, 0xb950_0d03);
                put32(c, GAME_GP - GP_SIN_POLY + 8, 0x3c08_8889);
                put32(c, GAME_GP - GP_SIN_POLY + 12, 0xbe2a_aaab);
                c.f[12] = r.edge_f32();
                c.f[13] = r.edge_f32();
                c.g[A0][0] = high_bits(&mut r, seed) | me as u64;
                c.g[A1][0] = 0;
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
            },
            drop_sin_cos,
            &[],
        );
    }
}
