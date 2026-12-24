//! `deadfadenode` (object system), native (`docs/plans/single-loop.md`, cluster n22, list
//! `list-n22-object-deadfadenode-1`): the dead-fade node and its two sibling node constructors
//! (`Hide`, `RestoreNode`), their update/kill/save methods and the full dead-fade constructor.
//!
//! `cDeadFadeNode`, `cHideNode` and `cRestoreNode` stay in guest RAM at their original addresses
//! and layouts, reached through the named field offsets below. Calls to every other function stay
//! `call_full` calls by address (same-file callees included) so the call logs match the generated
//! twins'. Whole 64-bit pointer/argument lanes are passed through; the 8-register call helper
//! forwards `a0`..`a3` and `t0`..`t3`.
//!
//! Floats: `DeadFade_Update` and `DeadFade_ctor_2` use `FpuF32` (the PS2 FPU add/sub/mul/div and
//! total-order compare); the per-part matrix blend in `DeadFade_ctor_2` uses `VuF32` lane by lane in
//! the old VU0 macro instruction order, and publishes the final VF1..VF15/ACC values the old
//! inline VU code left in the shared VU0 state (`ps2f::vu0_scratch`).
//!
//! `DeadFade_Render` (0x0035_0cb8) is native: the visibility test, the box cull through the
//! graphics manager's view-data (slot 43) and cull (slot 93) virtuals, and the draw (slot 95). The
//! view-data buffer the slot-43 method writes through its hidden `a0` pointer is a `with_stack`
//! buffer of the size the old frame gave it (`0x60` bytes up to the saved `ra`), lent to the two
//! calls in [`view_cull`] and not read back. The same helpers serve `Conveyor_Render`,
//! `SplineModifier_IsNodeVisible` and `SplineModifier_IsPathVisible`.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, event
//! back-edge delivery timing (native code charges no cycles; the 60 Hz boundary fixtures never
//! make an event due), the VU0 registers vf1..vf4 the old inline matrix copy left, the stale
//! `a2`/`a3` of the view-data call and the incidental `v0` of the void `DeadFade_Render`. Kernel
//! services: none.

use crate::abi::{arg, arg64};
use crate::call::{JOB_RA, Unwound, call_ptr, gcall};
use crate::events::{deliver_event_here, event_due};
use crate::ps2f::{FpuF32, Vec4, VuF32, vu0_scratch};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const INSTANCE_NODE_CTOR: u32 = 0x0034_fb90;
const WORLD_OBJ_CTOR: u32 = 0x0034_fb00;
const WORLD_OBJ_DTOR: u32 = 0x0034_fbf0;
const WORLD_OBJ_SAVE: u32 = 0x0034_fe90;
const WORLD_CREATE_DEAD_NODE: u32 = 0x002d_1cc0;
const EA_MEM_FREE: u32 = 0x0031_7e98;
const GET_UPDATE_TIME: u32 = 0x002d_1c70;
const OPERATOR_NEW_NAMED: u32 = 0x0031_7e30;
const MEM_COPY: u32 = 0x003e_6574;

// --- Guest data and object field offsets. ------------------------------------------------------

const VTABLE: u32 = 0x0c;
const INSTANCE: u32 = 0x18;
const FADE: u32 = 0x28;
const FADE_RATE: u32 = 0x2c;
const DIST: u32 = 0x30;
const DIST_RATE: u32 = 0x34;
const MATS: u32 = 0x38;

const FLAGS: u32 = 0x08;
const MODEL: u32 = 0x80;
const SCALE: u32 = 0x84;

const MODEL_COUNT: u32 = 0x04;
const MODEL_PARTS: u32 = 0x08;
const PART_MAT: u32 = 0x0c;
const PART_SIZE: u32 = 0x10;

const VTABLE_DEAD_FADE: u32 = 0x0049_1980;
const VTABLE_HIDE: u32 = 0x0049_1800;
const VTABLE_RESTORE: u32 = 0x0049_1680;
const STR_DEAD_FADE_ANIM_MATS: u32 = 0x0048_e8a8;

const KIND_HIDE: u32 = 0x10;
const KIND_RESTORE: u32 = 0x13;
const KIND_DEAD_FADE: u32 = 0x16;

/// Loop back-edge head of `DeadFade_ctor_2`'s per-part loop.
const PART_LOOP_HEAD: u32 = 0x0035_08d8;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd_f32(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(c.bus.read32(a))
}

#[inline]
fn wr_f32(c: &mut Cpu, a: u32, v: FpuF32) {
    c.bus.write32(a, v.0);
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

/// Four VU lanes (x, y, z, w).
type V4 = [VuF32; 4];
/// A 4×4 row-major matrix, four VU quads.
type Mat4 = [V4; 4];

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

fn rdmat(c: &mut Cpu, a: u32) -> Mat4 {
    [
        rdq(c, a),
        rdq(c, a.wrapping_add(0x10)),
        rdq(c, a.wrapping_add(0x20)),
        rdq(c, a.wrapping_add(0x30)),
    ]
}

fn wrmat(c: &mut Cpu, a: u32, m: Mat4) {
    for (r, row) in m.into_iter().enumerate() {
        wrq(c, a.wrapping_add(0x10 * r as u32), row);
    }
}

/// The matrix product of the old `vmulax`/`vmadday`/`vmaddaz`/`vmaddw` sequence: result row `k`
/// is `rows[0] * other[k].x + rows[1] * other[k].y + rows[2] * other[k].z + rows[3] *
/// other[k].w`, lane by lane; also returns the accumulator value left for the last row (the
/// first three products).
fn mat_mul(rows: &Mat4, other: &Mat4) -> (Mat4, V4) {
    let mut out = [[VuF32::ZERO; 4]; 4];
    let mut acc_last = [VuF32::ZERO; 4];
    for k in 0..4 {
        let v = other[k];
        for i in 0..4 {
            let a0 = rows[0][i] * v[0];
            let a1 = VuF32::madd(a0, rows[1][i], v[1]);
            let a2 = VuF32::madd(a1, rows[2][i], v[2]);
            out[k][i] = VuF32::madd(a2, rows[3][i], v[3]);
            if k == 3 {
                acc_last[i] = a2;
            }
        }
    }
    (out, acc_last)
}

fn as_vec4(r: V4) -> Vec4 {
    Vec4 {
        x: r[0],
        y: r[1],
        z: r[2],
        w: r[3],
    }
}

/// The inline `partMat_0750` + `vu0CopyMat_0750` pair: build the local matrix from `src` with
/// its translation row scaled by `scale`, multiply `parent * local`, write the result later, and
/// leave the VU0 scratch state the old inline VU code left (VF1..VF4 result, VF5..VF7 parent
/// rows 1..3, VF8..VF11 local rows, VF12..VF15 result rows, ACC the last column's first three
/// products).
fn blend_part(c: &mut Cpu, src_addr: u32, parent_addr: u32, scale: V4) -> Mat4 {
    let src = rdmat(c, src_addr);
    let parent = rdmat(c, parent_addr);
    let local = [
        src[0],
        src[1],
        src[2],
        [
            src[3][0] * scale[0],
            src[3][1] * scale[1],
            src[3][2] * scale[2],
            src[3][3] * scale[3],
        ],
    ];
    let (result, acc) = mat_mul(&parent, &local);
    vu0_scratch::set_vf(c, 1, 0b1111, as_vec4(result[0]));
    vu0_scratch::set_vf(c, 2, 0b1111, as_vec4(result[1]));
    vu0_scratch::set_vf(c, 3, 0b1111, as_vec4(result[2]));
    vu0_scratch::set_vf(c, 4, 0b1111, as_vec4(result[3]));
    vu0_scratch::set_vf(c, 5, 0b1111, as_vec4(parent[1]));
    vu0_scratch::set_vf(c, 6, 0b1111, as_vec4(parent[2]));
    vu0_scratch::set_vf(c, 7, 0b1111, as_vec4(parent[3]));
    vu0_scratch::set_vf(c, 8, 0b1111, as_vec4(local[0]));
    vu0_scratch::set_vf(c, 9, 0b1111, as_vec4(local[1]));
    vu0_scratch::set_vf(c, 10, 0b1111, as_vec4(local[2]));
    vu0_scratch::set_vf(c, 11, 0b1111, as_vec4(local[3]));
    vu0_scratch::set_vf(c, 12, 0b1111, as_vec4(result[0]));
    vu0_scratch::set_vf(c, 13, 0b1111, as_vec4(result[1]));
    vu0_scratch::set_vf(c, 14, 0b1111, as_vec4(result[2]));
    vu0_scratch::set_vf(c, 15, 0b1111, as_vec4(result[3]));
    vu0_scratch::set_acc(c, 0b1111, as_vec4(acc));
    result
}

// --- Node constructors. -----------------------------------------------------------------------

/// `DeadFade* DeadFade_ctor(DeadFade* self, void* bucket, void* stream)` (0x350b98): run the
/// instance-node constructor, install vtable `0x491980`, set `Data.InstId = -1` (`+0x1c`) and
/// `AnimMats = 0` (`+0x38`); returns whole `self`.
pub fn dead_fade_ctor(c: &mut Cpu, this: u64, bucket: u64, stream: u64) -> R<u64> {
    call_full(c, INSTANCE_NODE_CTOR, [this, bucket, stream, 0, 0, 0, 0, 0])?;
    let lo = this as u32;
    c.sw(lo.wrapping_add(VTABLE), VTABLE_DEAD_FADE as u64);
    c.sw(lo.wrapping_add(0x1c), u64::MAX);
    c.sw(lo.wrapping_add(MATS), 0);
    Ok(this)
}

fn node_ctor(c: &mut Cpu, this: u64, node: u64, kind: u32, vtable: u32) -> R<u64> {
    let lo = this as u32;
    call_full(c, WORLD_OBJ_CTOR, [this, 1, kind as u64, node, 0, 0, 0, 0])?;
    let inst1 = c.lw(lo.wrapping_add(INSTANCE));
    c.sw(lo.wrapping_add(VTABLE), vtable as u64);
    let flags1 = c.lw((inst1 as u32).wrapping_add(FLAGS));
    c.sw(
        (inst1 as u32).wrapping_add(FLAGS),
        flags1 & 0xffff_ffff_ffff_ff9f,
    );
    let inst2 = c.lw(lo.wrapping_add(INSTANCE));
    let flags2 = c.lw((inst2 as u32).wrapping_add(FLAGS));
    c.sw(
        (inst2 as u32).wrapping_add(FLAGS),
        (flags2 & 0xffff_ffff_ffff_fffd) | 4,
    );
    Ok(this)
}

/// `Hide* Hide_ctor(Hide* self, void* node)` (0x350e90): world-object constructor kind `0x10`
/// with the node in `a3`, vtable `0x491800`, then clear the instance flags' bits 5/6 and set
/// bit 2; returns whole `self`.
pub fn hide_ctor(c: &mut Cpu, this: u64, node: u64) -> R<u64> {
    node_ctor(c, this, node, KIND_HIDE, VTABLE_HIDE)
}

/// `RestoreNode* RestoreNode_ctor(RestoreNode* self, void* node)` (0x350f60): world-object
/// constructor kind `0x13` with the node in `a3`, vtable `0x491680`, then the same instance flag
/// update; returns whole `self`.
pub fn restore_node_ctor(c: &mut Cpu, this: u64, node: u64) -> R<u64> {
    node_ctor(c, this, node, KIND_RESTORE, VTABLE_RESTORE)
}

fn derived_ctor(c: &mut Cpu, this: u64, bucket: u64, stream: u64, vtable: u32) -> R<u64> {
    call_full(c, INSTANCE_NODE_CTOR, [this, bucket, stream, 0, 0, 0, 0, 0])?;
    c.sw((this as u32).wrapping_add(VTABLE), vtable as u64);
    Ok(this)
}

/// `Hide* Hide_ctor_2(Hide* self, void* bucket, void* stream)` (0x350f08): instance-node
/// constructor then vtable `0x491800`; returns whole `self`.
pub fn hide_ctor_2(c: &mut Cpu, this: u64, bucket: u64, stream: u64) -> R<u64> {
    derived_ctor(c, this, bucket, stream, VTABLE_HIDE)
}

/// `RestoreNode* RestoreNode_ctor_2(RestoreNode* self, void* bucket, void* stream)`
/// (0x350fd8): instance-node constructor then vtable `0x491680`; returns whole `self`.
pub fn restore_node_ctor_2(c: &mut Cpu, this: u64, bucket: u64, stream: u64) -> R<u64> {
    derived_ctor(c, this, bucket, stream, VTABLE_RESTORE)
}

// --- Destructor / update / kill. ---------------------------------------------------------------

/// `DeadFade_dtor(DeadFade* self, int flags)` (0x350be0): install the vtable, free `AnimMats`
/// when nonzero, then run `WorldObj_dtor(self, flags)`; returns its whole `v0`.
pub fn dead_fade_dtor(c: &mut Cpu, this: u64, flags: u64) -> R<u64> {
    let lo = this as u32;
    c.sw(lo.wrapping_add(VTABLE), VTABLE_DEAD_FADE as u64);
    let mats = c.lw(lo.wrapping_add(MATS));
    if mats != 0 {
        call_full(c, EA_MEM_FREE, [mats, 0, 0, 0, 0, 0, 0, 0])?;
    }
    call_full(c, WORLD_OBJ_DTOR, [this, flags, 0, 0, 0, 0, 0, 0])
}

/// `void DeadFade_Update(DeadFade* self)` (0x350c38): add the dist rate to the depth; if the
/// fade is above zero subtract the fade rate, else apply the dead-fade data to the instance
/// via `World_CreateDeadNode(inst, &self->data)`. A void body: `v0` stays untouched on the
/// subtract path and holds the callee's answer on the spawn path.
pub fn dead_fade_update(c: &mut Cpu, this: u64) -> R<()> {
    let lo = this as u32;
    let dist = rd_f32(c, lo.wrapping_add(DIST));
    let dist_rate = rd_f32(c, lo.wrapping_add(DIST_RATE));
    let fade = rd_f32(c, lo.wrapping_add(FADE));
    let next_dist = dist + dist_rate;
    let fade_above_zero = FpuF32::ZERO.lt(fade);
    wr_f32(c, lo.wrapping_add(DIST), next_dist);
    if fade_above_zero {
        let fade_rate = rd_f32(c, lo.wrapping_add(FADE_RATE));
        let next_fade = fade - fade_rate;
        wr_f32(c, lo.wrapping_add(FADE), next_fade);
    } else {
        let world = c.lw(lo.wrapping_add(INSTANCE));
        let data = sx(lo.wrapping_add(0x1c));
        call_full(c, WORLD_CREATE_DEAD_NODE, [world, data, 0, 0, 0, 0, 0, 0])?;
    }
    Ok(())
}

/// `void DeadFade_Kill(DeadFade* self)` (0x350c90): `World_CreateDeadNode(inst, &self->data)`.
pub fn dead_fade_kill(c: &mut Cpu, this: u64) -> R<()> {
    let lo = this as u32;
    let world = c.lw(lo.wrapping_add(INSTANCE));
    let data = sx(lo.wrapping_add(0x1c));
    call_full(c, WORLD_CREATE_DEAD_NODE, [world, data, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

// --- Replay save wrappers. ---------------------------------------------------------------------

/// `void Hide_Save(Hide* self, Stream* stream)` (0x350f40): `WorldObj_Save(self, stream)`.
pub fn hide_save(c: &mut Cpu, this: u64, stream: u64) -> R<u64> {
    call_full(c, WORLD_OBJ_SAVE, [this, stream, 0, 0, 0, 0, 0, 0])
}

/// `void RestoreNode_Save(RestoreNode* self, Stream* stream)` (0x351010):
/// `WorldObj_Save(self, stream)`.
pub fn restore_node_save(c: &mut Cpu, this: u64, stream: u64) -> R<u64> {
    call_full(c, WORLD_OBJ_SAVE, [this, stream, 0, 0, 0, 0, 0, 0])
}

/// `void DeadFade_Save(DeadFade* self, Stream* stream)` (0x350e70):
/// `WorldObj_Save(self, stream)`.
pub fn dead_fade_save(c: &mut Cpu, this: u64, stream: u64) -> R<u64> {
    call_full(c, WORLD_OBJ_SAVE, [this, stream, 0, 0, 0, 0, 0, 0])
}

// --- DeadFade_ctor_2. --------------------------------------------------------------------------

/// `DeadFade* DeadFade_ctor_2(DeadFade* self, int bucket, void* obj, const Desc* desc,
/// const Other* other)` (0x350750): construct the world object kind `0x16`, install vtable
/// `0x491980`, copy the 12-byte fade data block, compute `FadeRate = getUpdateTime() / desc->f8`
/// and `DistRate = desc->fC * getUpdateTime()`, set `Dist = 0, Fade = 1`, allocate one 64-byte
/// animation matrix per model part, fill them either by copying `other->getAnimMats()` or by
/// building each part's matrix from the hierarchy (under `other->getRootTransform()` or the
/// instance's world matrix), delete `other` via slot 1 with flags 3 when present, clear bits
/// 5/6 and set bit 2 of the instance flags, and return whole `self`.
pub fn dead_fade_ctor_2(
    c: &mut Cpu,
    this: u64,
    bucket: u64,
    obj: u64,
    desc: u64,
    other: u64,
) -> R<u64> {
    let lo = this as u32;
    let desc_lo = desc as u32;
    call_full(
        c,
        WORLD_OBJ_CTOR,
        [this, bucket, KIND_DEAD_FADE as u64, obj, 0, 0, 0, 0],
    )?;
    c.sw(lo.wrapping_add(VTABLE), VTABLE_DEAD_FADE as u64);
    c.sw(lo.wrapping_add(0x1c), u64::MAX);
    // block = *(sDfBlock_0750*)desc (the old ldl/ldr + sdl/sdr unaligned 8-byte copy and the
    // word at +8).
    let block = crate::guest::Addr(desc_lo).read_u64_unaligned(c);
    let extra = c.lw(desc_lo.wrapping_add(8));
    crate::guest::Addr(lo.wrapping_add(0x1c)).write_u64_unaligned(c, block);
    c.sw(lo.wrapping_add(0x24), extra);

    // FadeRate = getUpdateTime() / desc->f8.
    call_full(c, GET_UPDATE_TIME, [0; 8])?;
    let update1 = FpuF32(c.f[0]);
    let fade_time = rd_f32(c, desc_lo.wrapping_add(8));
    let fade_rate = update1.div(fade_time);
    wr_f32(c, lo.wrapping_add(FADE_RATE), fade_rate);
    // DistRate = desc->fC * getUpdateTime().
    call_full(c, GET_UPDATE_TIME, [0; 8])?;
    let update2 = FpuF32(c.f[0]);
    let zvel = rd_f32(c, desc_lo.wrapping_add(0x0c));
    let dist_rate = zvel * update2;
    c.sw(lo.wrapping_add(DIST), 0);
    c.bus.write32(lo.wrapping_add(FADE), 0x3f80_0000);
    let inst = c.lw(lo.wrapping_add(INSTANCE));
    c.bus.write32(lo.wrapping_add(DIST_RATE), dist_rate.0);
    let model = c.lw((inst as u32).wrapping_add(MODEL));
    let count = c.lw((model as u32).wrapping_add(MODEL_COUNT));
    let size = sx((count as u32) << 6);
    let new_ptr = call_full(
        c,
        OPERATOR_NEW_NAMED,
        [
            size,
            STR_DEAD_FADE_ANIM_MATS as u64,
            0x2000_0000,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    c.sw(lo.wrapping_add(MATS), new_ptr);

    // Either copy the old node's animation matrices or build them from the part hierarchy.
    let base_addr: u32;
    let mut build_parts = false;
    if other != 0 {
        let other_lo = other as u32;
        let vt = c.lw(other_lo.wrapping_add(0x0c));
        let has_delta = c.lh((vt as u32).wrapping_add(0xd0));
        let has_fn = c.lw((vt as u32).wrapping_add(0xd4)) as u32;
        let has_this = sx(other_lo.wrapping_add(has_delta as u32));
        let has = call_full(c, has_fn, [has_this, 0, 0, 0, 0, 0, 0, 0])?;
        if has != 0 {
            let vt2 = c.lw(other_lo.wrapping_add(0x0c));
            let get_delta = c.lh((vt2 as u32).wrapping_add(0xd8));
            let get_fn = c.lw((vt2 as u32).wrapping_add(0xdc)) as u32;
            let get_this = sx(other_lo.wrapping_add(get_delta as u32));
            let src = call_full(c, get_fn, [get_this, 0, 0, 0, 0, 0, 0, 0])?;
            let count_now = c.lw((model as u32).wrapping_add(MODEL_COUNT));
            let mats = c.lw(lo.wrapping_add(MATS));
            let bytes = sx((count_now as u32) << 6);
            call_full(c, MEM_COPY, [mats, src, bytes, 0, 0, 0, 0, 0])?;
        } else {
            build_parts = true;
        }
    } else {
        build_parts = true;
    }

    if build_parts {
        let inst_after = c.lw(lo.wrapping_add(INSTANCE));
        if other != 0 {
            let other_lo = other as u32;
            let vt = c.lw(other_lo.wrapping_add(0x0c));
            let root_delta = c.lh((vt as u32).wrapping_add(0xc0));
            let root_fn = c.lw((vt as u32).wrapping_add(0xc4)) as u32;
            let root_this = sx(other_lo.wrapping_add(root_delta as u32));
            let root = call_full(c, root_fn, [root_this, 0, 0, 0, 0, 0, 0, 0])?;
            base_addr = root as u32;
        } else {
            base_addr = (inst_after as u32).wrapping_add(0x10);
        }

        let inst2 = c.lw(lo.wrapping_add(INSTANCE));
        let k_bits = c.bus.read32((inst2 as u32).wrapping_add(SCALE));
        let parts = c.lw((model as u32).wrapping_add(MODEL_PARTS));
        let scale = [VuF32(k_bits), VuF32(k_bits), VuF32(k_bits), VuF32::ONE];
        let count_pre = c.lw((model as u32).wrapping_add(MODEL_COUNT));
        if (count_pre as i64) > 0 {
            let mut part_ptr = parts as u32;
            let mut i: u64 = 0;
            loop {
                let parent = c.lw(part_ptr);
                let parent_none = parent == u64::MAX;
                let parent_index = (parent as u32) << 6;
                let result = if parent_none {
                    let src = c.lw(part_ptr.wrapping_add(PART_MAT));
                    blend_part(c, src as u32, base_addr, scale)
                } else {
                    let src = c.lw(part_ptr.wrapping_add(PART_MAT));
                    let mats = c.lw(lo.wrapping_add(MATS));
                    let parent_row = (mats as u32).wrapping_add(parent_index);
                    blend_part(c, src as u32, parent_row, scale)
                };
                let mats = c.lw(lo.wrapping_add(MATS));
                let out = (mats as u32).wrapping_add((i as u32) << 6);
                wrmat(c, out, result);
                let count_now = c.lw((model as u32).wrapping_add(MODEL_COUNT));
                i = sx((i as u32).wrapping_add(1));
                let more = (i as i64) < (count_now as i64);
                part_ptr = part_ptr.wrapping_add(PART_SIZE);
                if more {
                    if event_due(c) {
                        deliver_event_here(c, PART_LOOP_HEAD);
                    }
                    continue;
                }
                break;
            }
        }
    }

    if other != 0 {
        let other_lo = other as u32;
        let vt = c.lw(other_lo.wrapping_add(0x0c));
        let del_delta = c.lh((vt as u32).wrapping_add(0x8));
        let del_fn = c.lw((vt as u32).wrapping_add(0x0c)) as u32;
        let del_this = sx(other_lo.wrapping_add(del_delta as u32));
        call_full(c, del_fn, [del_this, 3, 0, 0, 0, 0, 0, 0])?;
    }
    let inst1 = c.lw(lo.wrapping_add(INSTANCE));
    let flags1 = c.lw((inst1 as u32).wrapping_add(FLAGS));
    c.sw(
        (inst1 as u32).wrapping_add(FLAGS),
        flags1 & 0xffff_ffff_ffff_ff9f,
    );
    let inst2 = c.lw(lo.wrapping_add(INSTANCE));
    let flags2 = c.lw((inst2 as u32).wrapping_add(FLAGS));
    c.sw(
        (inst2 as u32).wrapping_add(FLAGS),
        (flags2 & 0xffff_ffff_ffff_fffd) | 4,
    );
    Ok(this)
}

// --- Graphics-manager helpers shared with the other render functions of this crate. ------------

/// `gp + 0x16c8`: the world cell (`*cell` is the camera/visibility table).
pub(crate) const GP_WORLD: u32 = 0x16c8;
/// `gp + 0x2a90`: the graphics manager; its virtual table pointer sits at `+0x10d8`.
pub(crate) const GP_GRAPHICS: u32 = 0x2a90;
pub(crate) const GFX_VTABLE: u32 = 0x10d8;
/// Virtual slots of the graphics manager: `{ i16 delta; i16; u32 fn }`.
const VT_VIEW_DELTA: u32 = 0x158;
const VT_VIEW_FN: u32 = 0x15c;
const VT_CULL_DELTA: u32 = 0x2e8;
const VT_CULL_FN: u32 = 0x2ec;
/// The size of the old render frames' local area (the saved `ra` sits at `+0x60`).
pub(crate) const RENDER_FRAME: u32 = 0x60;
/// `1.0f`.
pub(crate) const ONE_BITS: u32 = 0x3f80_0000;
/// The global matrix (`0x500000 - 0xe60`) the render functions copy as their draw matrix.
pub(crate) const GLOBAL_MATRIX: u32 = 0x004f_f1a0;

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// Run `f` with a guest stack frame of `bytes` below `sp`; restored only on normal return, as
/// the generated prologue/epilogue does.
pub(crate) fn with_stack<T>(
    c: &mut Cpu,
    bytes: u32,
    f: impl FnOnce(&mut Cpu, u32) -> R<T>,
) -> R<T> {
    let old = c.g[SP][0];
    let base = sx((old as u32).wrapping_sub(bytes));
    c.g[SP][0] = base;
    let r = f(c, base as u32);
    if r.is_ok() {
        c.g[SP][0] = old;
    }
    r
}

/// Whether the instance `inst` is drawn: its state byte (`+0x7d`) is `0xff`, or the table's
/// `(state << 3) + 0x24` word is `6` and the `0x18`-byte record at `inst->+0x7e` has `3` at
/// `+0x3f0`.
pub(crate) fn instance_visible(c: &mut Cpu, inst: u32, table: u32) -> bool {
    let state = c.lbu(inst.wrapping_add(0x7d)) as u32;
    if state == 0xff {
        return true;
    }
    let slot = table.wrapping_add(state << 3);
    if rd32(c, slot.wrapping_add(0x24)) != 6 {
        return false;
    }
    let index = c.lh(inst.wrapping_add(0x7e)) as u32;
    let record = table.wrapping_add(index.wrapping_mul(0x18));
    rd32(c, record.wrapping_add(0x3f0)) == 3
}

/// The graphics manager's box test on the two boxes `buf` (min) and `buf + 0x10` (max): the view
/// data (slot 43) is written by the legacy method through `a0 = buf + 0x20` and handed on in `a3`
/// to the cull test (slot 93). Returns the cull test's whole `v0` (`1` means culled).
pub(crate) fn view_cull(c: &mut Cpu, gfx: u32, buf: u32) -> R<u64> {
    let vt = rd32(c, gfx.wrapping_add(GFX_VTABLE));
    let cull_this = gfx.wrapping_add(c.lh(vt.wrapping_add(VT_CULL_DELTA)) as u32);
    let vt_view = rd32(c, gfx.wrapping_add(GFX_VTABLE));
    let view_this = gfx.wrapping_add(c.lh(vt_view.wrapping_add(VT_VIEW_DELTA)) as u32);
    let view_fn = rd32(c, vt_view.wrapping_add(VT_VIEW_FN));
    gcall(c, view_fn, [buf.wrapping_add(0x20), view_this])?;
    let cull_fn = rd32(c, vt.wrapping_add(VT_CULL_FN));
    gcall(
        c,
        cull_fn,
        [
            cull_this,
            buf,
            buf.wrapping_add(0x10),
            buf.wrapping_add(0x20),
        ],
    )?;
    Ok(c.g[V0][0])
}

/// Store the box `min`/`max` words (`x y z` each, `w = 1.0`) at `buf` and `buf + 0x10`.
pub(crate) fn write_boxes(c: &mut Cpu, buf: u32, min: [u32; 3], max: [u32; 3]) {
    for i in 0..3u32 {
        wr32(c, buf.wrapping_add(4 * i), min[i as usize]);
        wr32(c, buf.wrapping_add(0x10 + 4 * i), max[i as usize]);
    }
    wr32(c, buf.wrapping_add(0xc), ONE_BITS);
    wr32(c, buf.wrapping_add(0x1c), ONE_BITS);
}

/// Copy the global draw matrix into `dst` (four quads).
pub(crate) fn copy_global_matrix(c: &mut Cpu, dst: u32) {
    for k in 0..4u32 {
        let q = c.bus.read128(GLOBAL_MATRIX.wrapping_add(0x10 * k));
        c.bus.write128(dst.wrapping_add(0x10 * k), q);
    }
}

// --- DeadFade_Render (0x350cb8). ---------------------------------------------------------------

/// `void DeadFade_Render(DeadFade* self)` (0x350cb8): draw the fade when the instance is visible
/// and its box (`inst+0x60..0x74`) is not culled, with the global matrix translated by
/// `(0, 0, -self->dist)` through draw slot 95 (`fade` in `f12`, the part materials in `t0`).
pub fn dead_fade_render(c: &mut Cpu, this: u32) -> R<()> {
    let gp = c.g[GP][0] as u32;
    let cell = rd32(c, gp.wrapping_add(GP_WORLD));
    let inst = rd32(c, this.wrapping_add(INSTANCE));
    let table = rd32(c, cell);
    if !instance_visible(c, inst, table) {
        return Ok(());
    }
    let gfx = rd32(c, gp.wrapping_add(GP_GRAPHICS));
    with_stack(c, RENDER_FRAME, |c, buf| {
        let inst = rd32(c, this.wrapping_add(INSTANCE));
        let mut b = [0u32; 6];
        for (i, w) in b.iter_mut().enumerate() {
            *w = rd32(c, inst.wrapping_add(0x60 + 4 * i as u32));
        }
        write_boxes(c, buf, [b[0], b[1], b[2]], [b[3], b[4], b[5]]);
        if view_cull(c, gfx, buf)? == 1 {
            return Ok(());
        }
        // The draw matrix: the global matrix with the translation row `(0, 0, -dist, 1)`.
        copy_global_matrix(c, buf);
        let dist = rd32(c, this.wrapping_add(DIST));
        wr32(c, buf.wrapping_add(0x30), 0);
        wr32(c, buf.wrapping_add(0x34), 0);
        wr32(c, buf.wrapping_add(0x38), dist ^ 0x8000_0000);
        wr32(c, buf.wrapping_add(0x3c), ONE_BITS);
        let inst = rd32(c, this.wrapping_add(INSTANCE));
        let mats = rd32(c, this.wrapping_add(MATS));
        c.f[12] = rd32(c, this.wrapping_add(FADE));
        let vt = rd32(c, gfx.wrapping_add(GFX_VTABLE));
        let draw_this = gfx.wrapping_add(c.lh(vt.wrapping_add(0x2f8)) as u32);
        let draw_fn = rd32(c, vt.wrapping_add(0x2fc));
        let insts = rd32(c, inst.wrapping_add(0x94));
        gcall(c, draw_fn, [draw_this, inst, insts, buf, mats, 0, 0])?;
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

fn a_dead_fade_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = dead_fade_ctor(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_dead_fade_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = dead_fade_dtor(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_dead_fade_update(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = dead_fade_update(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_dead_fade_kill(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = dead_fade_kill(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_hide_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = hide_ctor(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_hide_ctor_2(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = hide_ctor_2(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_restore_node_ctor_2(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = restore_node_ctor_2(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_hide_save(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = hide_save(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_restore_node_save(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = restore_node_save(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_restore_node_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = restore_node_ctor(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_dead_fade_ctor_2(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = dead_fade_ctor_2(
        c,
        arg64(c, 0),
        arg64(c, 1),
        arg64(c, 2),
        arg64(c, 3),
        arg64(c, 4),
    );
    done_u64(c, ra, r);
}

fn a_dead_fade_render(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = dead_fade_render(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_dead_fade_save(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = dead_fade_save(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0035_0b98, a_dead_fade_ctor, "DeadFade_ctor"),
    (0x0035_0be0, a_dead_fade_dtor, "DeadFade_dtor"),
    (0x0035_0c38, a_dead_fade_update, "DeadFade_Update"),
    (0x0035_0c90, a_dead_fade_kill, "DeadFade_Kill"),
    (0x0035_0e90, a_hide_ctor, "Hide_ctor"),
    (0x0035_0f08, a_hide_ctor_2, "Hide_ctor_2"),
    (0x0035_0fd8, a_restore_node_ctor_2, "RestoreNode_ctor_2"),
    (0x0035_0f40, a_hide_save, "Hide_Save"),
    (0x0035_1010, a_restore_node_save, "RestoreNode_Save"),
    (0x0035_0f60, a_restore_node_ctor, "RestoreNode_ctor"),
    (0x0035_0750, a_dead_fade_ctor_2, "DeadFade_ctor_2"),
    (0x0035_0e70, a_dead_fade_save, "DeadFade_Save"),
    (0x0035_0cb8, a_dead_fade_render, "DeadFade_Render"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, Rng, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::Cpu;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n22/gates.tsv` row `deadfadenode`).
    const GATE: u32 = DATA + 0x2b20;
    const MAGIC: u32 = 0x5e22_0003;

    // Fixture range: DATA + 0x2b2000 .. +0x2b4000.
    const F: u32 = DATA + 0x2b_2000;
    const CFG: u32 = F + 0x0000;
    const C_TIME: u32 = CFG + 0x00;
    const C_HAS: u32 = CFG + 0x04;
    const C_ANIM: u32 = CFG + 0x08;
    const C_ANIM_HI: u32 = CFG + 0x0c;
    const C_ROOT: u32 = CFG + 0x10;
    const C_ROOT_HI: u32 = CFG + 0x14;
    const C_NEW: u32 = CFG + 0x18;
    const C_NEW_HI: u32 = CFG + 0x1c;

    const RESULT: u32 = F + 0x0100;
    const SELF: u32 = F + 0x0200;
    const NODE: u32 = F + 0x0300;
    const INST: u32 = F + 0x0400;
    const MODEL_BUF: u32 = F + 0x0500;
    const PARTS: u32 = F + 0x0600;
    const MATS_BUF: u32 = F + 0x0800;
    const ANIM_SRC: u32 = F + 0x0c00;
    const ROOT_MAT: u32 = F + 0x0d00;
    const PART_MATS: u32 = F + 0x1000;
    const OTHER: u32 = F + 0x1500;
    const VTBL: u32 = F + 0x1600;
    const DESC: u32 = F + 0x1800;

    const J: u32 = F + 0x1a00;
    const J_NEW: u32 = J + 0x20;
    const J_HAS: u32 = J + 0x40;
    const J_GET: u32 = J + 0x48;
    const J_ROOT: u32 = J + 0x50;
    const J_COPY: u32 = J + 0x60;
    const J_DEL: u32 = J + 0x80;
    const J_INST: u32 = J + 0xa0;
    const J_WORLD: u32 = J + 0xc0;
    const J_DTOR: u32 = J + 0xe0;
    const J_FREE: u32 = J + 0x100;
    const J_CREATE: u32 = J + 0x120;
    const J_SAVE: u32 = J + 0x140;

    // Real addresses the fixture vtables point at; the overrides are gated fakes here.
    const VT_HAS_ANIM: u32 = 0x0014_06c0;
    const VT_GET_ANIM: u32 = 0x0014_06b0;
    const VT_ROOT: u32 = 0x0014_06d0;
    const VT_DELETE: u32 = 0x0014_0680;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn full64(r: &mut Rng) -> u64 {
        ((r.next_u32() as u64) << 32) | r.next_u32() as u64
    }

    fn journal_regs(c: &mut Cpu, at: u32, regs: &[usize]) {
        for (i, &r) in regs.iter().enumerate() {
            let v = c.g[r][0];
            c.bus.write64(at.wrapping_add(8 * i as u32), v);
        }
    }

    fn log_to(c: &mut Cpu, target: u32) {
        let ret = c.g[RA][0] as u32;
        fakes::fake(c, target, ret);
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident |$c:ident| $body:expr;)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c, prev_cell($name), ssx3_ee::$shard::$gen);
                    }
                    $body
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
        fake_instance_node_ctor s11 OVERRIDE_0034FB90 f_0034fb90__generated |c| {
            journal_regs(c, J_INST, &[A0, A1, A2]);
            log_to(c, INSTANCE_NODE_CTOR);
        };
        fake_world_obj_ctor s11 OVERRIDE_0034FB00 f_0034fb00__generated |c| {
            journal_regs(c, J_WORLD, &[A0, A1, A2, A3]);
            log_to(c, WORLD_OBJ_CTOR);
        };
        fake_world_obj_dtor s11 OVERRIDE_0034FBF0 f_0034fbf0__generated |c| {
            journal_regs(c, J_DTOR, &[A0, A1]);
            log_to(c, WORLD_OBJ_DTOR);
        };
        fake_world_obj_save s11 OVERRIDE_0034FE90 f_0034fe90__generated |c| {
            journal_regs(c, J_SAVE, &[A0, A1]);
            log_to(c, WORLD_OBJ_SAVE);
        };
        fake_ea_mem_free s10 OVERRIDE_00317E98 f_00317e98__generated |c| {
            journal_regs(c, J_FREE, &[A0]);
            log_to(c, EA_MEM_FREE);
        };
        fake_create_dead s09 OVERRIDE_002D1CC0 f_002d1cc0__generated |c| {
            journal_regs(c, J_CREATE, &[A0, A1]);
            log_to(c, WORLD_CREATE_DEAD_NODE);
        };
        fake_get_update_time s09 OVERRIDE_002D1C70 f_002d1c70__generated |c| {
            log_to(c, GET_UPDATE_TIME);
            c.f[0] = c.bus.read32(C_TIME);
        };
        fake_operator_new s10 OVERRIDE_00317E30 f_00317e30__generated |c| {
            journal_regs(c, J_NEW, &[A0, A1, A2, A3]);
            log_to(c, OPERATOR_NEW_NAMED);
            let lo = c.bus.read32(CFG + C_NEW);
            let hi = c.bus.read32(CFG + C_NEW_HI);
            c.g[V0][0] = ((hi as u64) << 32) | lo as u64;
        };
        fake_mem_copy s14 OVERRIDE_003E6574 f_003e6574__generated |c| {
            journal_regs(c, J_COPY, &[A0, A1, A2]);
            let dst = c.g[A0][0] as u32;
            let src = c.g[A1][0] as u32;
            let n = c.g[A2][0] as u32;
            log_to(c, MEM_COPY);
            for i in 0..n {
                let b = c.bus.read8(src.wrapping_add(i));
                c.bus.write8(dst.wrapping_add(i), b);
            }
        };
        fake_has_anim s01 OVERRIDE_001406C0 f_001406c0__generated |c| {
            journal_regs(c, J_HAS, &[A0]);
            log_to(c, VT_HAS_ANIM);
            c.g[V0][0] = match c.bus.read32(CFG + C_HAS) {
                0 => 0,
                1 => 1,
                2 => 0x0000_0001_0000_0000,
                _ => u64::MAX,
            };
        };
        fake_get_anim s01 OVERRIDE_001406B0 f_001406b0__generated |c| {
            journal_regs(c, J_GET, &[A0]);
            log_to(c, VT_GET_ANIM);
            let lo = c.bus.read32(CFG + C_ANIM);
            let hi = c.bus.read32(CFG + C_ANIM_HI);
            c.g[V0][0] = ((hi as u64) << 32) | lo as u64;
        };
        fake_root s01 OVERRIDE_001406D0 f_001406d0__generated |c| {
            journal_regs(c, J_ROOT, &[A0]);
            log_to(c, VT_ROOT);
            let lo = c.bus.read32(CFG + C_ROOT);
            let hi = c.bus.read32(CFG + C_ROOT_HI);
            c.g[V0][0] = ((hi as u64) << 32) | lo as u64;
        };
        fake_delete s01 OVERRIDE_00140680 f_00140680__generated |c| {
            journal_regs(c, J_DEL, &[A0, A1]);
            log_to(c, VT_DELETE);
        };
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32 + 8 * seed);
        for i in 0..(0x40u32 / 4) {
            c.bus.write32(CFG + 4 * i, 0);
        }
        c.bus.write64(RESULT, 0);
        for i in 0..(0x200u32 / 8) {
            c.bus.write64(J + 8 * i, 0);
        }
        arm(c);
        r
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

    fn run_case(
        old: fn(&mut Cpu),
        typed: fn(&mut Cpu),
        entry: u32,
        seeds: u32,
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        fakes::boundary(old, typed, seeds, &|c, seed| {
            let mut r = prepare(c, seed, entry);
            fix(c, &mut r, seed);
        });
    }

    // --- DeadFade_ctor. -------------------------------------------------------------------------
    // Straight-line: base instance-node constructor with whole self/bucket/stream lanes, then the
    // three field stores (vtable 0x491980, +0x1c = -1, +0x38 = 0) and whole-self return.

    pair!(
        old_ctor,
        new_ctor,
        ssx3_ee::s11::f_00350b98__generated,
        a_dead_fade_ctor
    );

    #[test]
    fn dead_fade_ctor_boundary() {
        run_case(old_ctor, new_ctor, 0x0035_0b98, 24, &|c, r, seed| {
            fill(c, r, SELF, 0x100 / 4);
            let hi = if seed % 3 == 0 {
                0x0000_0001_0000_0000u64
            } else {
                0
            };
            c.g[A0][0] = hi | SELF as u64;
            c.g[A1][0] = full64(r);
            c.g[A2][0] = full64(r);
            c.g[A3][0] = full64(r);
        });
    }

    // --- DeadFade_dtor. -------------------------------------------------------------------------
    // Branches: AnimMats zero (no free) and nonzero (normal pointer and sign-extended 0x80000000
    // passed whole to EA_MemFree), then WorldObj_dtor with whole self/flags; returns its v0.

    pair!(
        old_dtor,
        new_dtor,
        ssx3_ee::s11::f_00350be0__generated,
        a_dead_fade_dtor
    );

    #[test]
    fn dead_fade_dtor_boundary() {
        run_case(old_dtor, new_dtor, 0x0035_0be0, 36, &|c, r, seed| {
            fill(c, r, SELF, 0x100 / 4);
            let mats = match seed % 3 {
                0 => 0u32,
                1 => NODE,
                _ => 0x8000_0000,
            };
            put32(c, SELF + MATS, mats);
            let hi = if seed % 4 == 0 {
                0x1111_2222_0000_0000u64
            } else {
                0
            };
            c.g[A0][0] = hi | SELF as u64;
            c.g[A1][0] = full64(r);
        });
    }

    // --- DeadFade_Update. -----------------------------------------------------------------------
    // Branches: fade > 0 (subtract FadeRate, v0 untouched), fade == 0, negative, -0.0, denormal and
    // positive exponent-255 (spawn World_CreateDeadNode(inst, &self->data), v0 from callee); PS2
    // add/sub rounding on depth and fade with edge operands.

    pair!(
        old_update,
        new_update,
        ssx3_ee::s11::f_00350c38__generated,
        a_dead_fade_update
    );

    #[test]
    fn dead_fade_update_boundary() {
        run_case(old_update, new_update, 0x0035_0c38, 80, &|c, r, seed| {
            for off in [FADE, FADE_RATE, DIST, DIST_RATE] {
                put32(c, SELF + off, r.edge_f32());
            }
            let fade_bits = match seed % 6 {
                0 => r.edge_f32(),
                1 => 0,
                2 => 0x8000_0000,
                3 => 0x0000_0001,
                4 => 0x7f80_0001,
                _ => 0x3f80_0000,
            };
            put32(c, SELF + FADE, fade_bits);
            if seed % 5 == 0 {
                put32(c, SELF + DIST_RATE, r.edge_f32());
                put32(c, SELF + FADE_RATE, r.edge_f32());
            }
            let world = if seed % 3 == 0 {
                NODE
            } else if seed % 7 == 0 {
                0x8000_0000
            } else {
                INST
            };
            put32(c, SELF + INSTANCE, world);
            put32(c, SELF + 0x1c, r.next_u32());
            put32(c, SELF + 0x20, r.next_u32());
            let hi = if seed % 4 == 0 {
                0x0000_0001_0000_0000u64
            } else {
                0
            };
            c.g[A0][0] = hi | SELF as u64;
        });
    }

    // --- DeadFade_Kill. -------------------------------------------------------------------------
    // Straight-line: World_CreateDeadNode(inst, &self->data), with sign-extended loaded inst and
    // low-word data pointer; void body leaves callee v0.

    pair!(
        old_kill,
        new_kill,
        ssx3_ee::s11::f_00350c90__generated,
        a_dead_fade_kill
    );

    #[test]
    fn dead_fade_kill_boundary() {
        run_case(old_kill, new_kill, 0x0035_0c90, 16, &|c, r, seed| {
            fill(c, r, SELF, 0x40 / 4);
            let world = match seed % 3 {
                0 => INST,
                1 => 0x8000_0000,
                _ => r.next_u32(),
            };
            put32(c, SELF + INSTANCE, world);
            let hi = if seed % 2 == 0 {
                0x0000_0001_0000_0000u64
            } else {
                0
            };
            c.g[A0][0] = hi | SELF as u64;
            c.g[A1][0] = full64(r);
        });
    }

    // --- DeadFade_Render. -----------------------------------------------------------------------
    // Branches: the state byte 0xff (visible without the table), a table word != 6 (hidden), a
    // table word 6 with the record word != 3 (hidden) and == 3 (visible); then the cull answer 1
    // (culled: no draw) and any other answer (matrix copy, `(0, 0, -dist, 1)` translation row and
    // the slot-95 draw with `fade` in f12 and the part materials in t0). The slot-43 view call
    // gets the hidden out pointer, which the cull test receives in a3 (the stack pointers are
    // compared as equal). The fakes write nothing through the buffer.

    const RN: u32 = F + 0x1c00;
    const RN_CULL: u32 = RN;
    const RN_SELF: u32 = RN + 0x100;
    const RN_INST: u32 = RN + 0x200;
    const RN_CELL: u32 = RN + 0x400;
    const RN_GFX: u32 = RN + 0x500;
    const RN_VT: u32 = RN + 0x600;
    const RN_TABLE: u32 = RN + 0x1000;
    const RN_VIEW: u32 = fakes::FAKE;
    const RN_CULL_FN: u32 = fakes::FAKE + 0x10;
    const RN_DRAW: u32 = fakes::FAKE + 0x20;

    fn render_map(c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        if r[0] as u32 == RN_CULL_FN && c.bus.read32(RN_CULL) == 1 {
            fakes::Map::AsWith(*r, 1)
        } else {
            fakes::Map::Keep
        }
    }

    #[test]
    fn dead_fade_render_boundary() {
        fakes::boundary_mapped(
            ssx3_ee::s11::f_00350cb8__generated,
            a_dead_fade_render,
            160,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x350cb8, 0);
                c.pc = 0x0035_0cb8;
                c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
                let gp = crate::difftest::GAME_GP;
                put32(c, gp + 0x16c8, RN_CELL);
                put32(c, RN_CELL, RN_TABLE);
                put32(c, gp + 0x2a90, RN_GFX);
                put32(c, RN_GFX + 0x10d8, RN_VT);
                for (off, f) in [(0x158u32, RN_VIEW), (0x2e8, RN_CULL_FN), (0x2f8, RN_DRAW)] {
                    let d = (r.next_u32() as i16 as i32 & !3) as u32;
                    c.bus.write16(RN_VT + off, d as u16);
                    put32(c, RN_VT + off + 4, f);
                }
                fill(c, &mut r, RN_SELF, 0x40 / 4);
                put32(c, RN_SELF + INSTANCE, RN_INST);
                fill(c, &mut r, RN_INST, 0x100 / 4);
                let state = match seed % 4 {
                    0 => 0xffu8,
                    n => n as u8 - 1,
                };
                let index = (seed / 4 % 5) as u16;
                c.bus.write8(RN_INST + 0x7d, state);
                c.bus.write16(RN_INST + 0x7e, index);
                put32(c, RN_INST + 0x94, r.next_u32());
                let word = if seed / 20 % 3 == 1 { 5 } else { 6 };
                put32(c, RN_TABLE + ((state as u32) << 3) + 0x24, word);
                put32(
                    c,
                    RN_TABLE + index as u32 * 0x18 + 0x3f0,
                    if seed / 7 % 3 == 0 { 2 } else { 3 },
                );
                put32(c, RN_CULL, (seed / 3 % 2) as u32);
                c.g[A0][0] = ((seed as u64 % 3) << 32) | RN_SELF as u64;
            },
            render_map,
            &[],
        );
    }

    // --- Hide_ctor. -----------------------------------------------------------------------------
    // Straight-line: WorldObj_ctor(self, 1, 0x10, node) whole lanes, vtable 0x491800, then clear
    // bits 5/6 and clear bit 1 / set bit 2 of the instance flags; whole-self return.

    pair!(
        old_hide_ctor,
        new_hide_ctor,
        ssx3_ee::s11::f_00350e90__generated,
        a_hide_ctor
    );

    #[test]
    fn hide_ctor_boundary() {
        run_case(
            old_hide_ctor,
            new_hide_ctor,
            0x0035_0e90,
            24,
            &|c, r, seed| {
                fill(c, r, SELF, 0x100 / 4);
                fill(c, r, INST, 0x100 / 4);
                put32(c, SELF + INSTANCE, INST);
                let flags = match seed % 4 {
                    0 => 0x0000_0062,
                    1 => 0,
                    2 => r.next_u32() | 0x62,
                    _ => r.next_u32(),
                };
                put32(c, INST + FLAGS, flags);
                let hi = if seed % 3 == 0 {
                    0x2222_0000_0000_0000u64
                } else {
                    0
                };
                c.g[A0][0] = hi | SELF as u64;
                c.g[A1][0] = full64(r);
                c.g[A2][0] = full64(r);
                c.g[A3][0] = full64(r);
            },
        );
    }

    // --- Hide_ctor_2. ---------------------------------------------------------------------------
    // Straight-line: instance-node constructor with whole self/bucket/stream lanes, then vtable
    // 0x491800; whole-self return.

    pair!(
        old_hide_ctor_2,
        new_hide_ctor_2,
        ssx3_ee::s11::f_00350f08__generated,
        a_hide_ctor_2
    );

    #[test]
    fn hide_ctor_2_boundary() {
        run_case(
            old_hide_ctor_2,
            new_hide_ctor_2,
            0x0035_0f08,
            24,
            &|c, r, seed| {
                fill(c, r, SELF, 0x100 / 4);
                let hi = if seed % 3 == 0 {
                    0x0000_0001_0000_0000u64
                } else {
                    0
                };
                c.g[A0][0] = hi | SELF as u64;
                c.g[A1][0] = full64(r);
                c.g[A2][0] = full64(r);
                c.g[A3][0] = full64(r);
            },
        );
    }

    // --- RestoreNode_ctor_2. --------------------------------------------------------------------
    // Straight-line: instance-node constructor with whole self/bucket/stream lanes, then vtable
    // 0x491680; whole-self return.

    pair!(
        old_restore_ctor_2,
        new_restore_ctor_2,
        ssx3_ee::s11::f_00350fd8__generated,
        a_restore_node_ctor_2
    );

    #[test]
    fn restore_node_ctor_2_boundary() {
        run_case(
            old_restore_ctor_2,
            new_restore_ctor_2,
            0x0035_0fd8,
            24,
            &|c, r, seed| {
                fill(c, r, SELF, 0x100 / 4);
                let hi = if seed % 3 == 0 {
                    0x0000_0001_0000_0000u64
                } else {
                    0
                };
                c.g[A0][0] = hi | SELF as u64;
                c.g[A1][0] = full64(r);
                c.g[A2][0] = full64(r);
                c.g[A3][0] = full64(r);
            },
        );
    }

    // --- Hide_Save. -----------------------------------------------------------------------------
    // Straight-line: WorldObj_Save(self, stream) with both whole lanes; returns callee v0.

    pair!(
        old_hide_save,
        new_hide_save,
        ssx3_ee::s11::f_00350f40__generated,
        a_hide_save
    );

    #[test]
    fn hide_save_boundary() {
        run_case(
            old_hide_save,
            new_hide_save,
            0x0035_0f40,
            16,
            &|c, r, _seed| {
                c.g[A0][0] = full64(r);
                c.g[A1][0] = full64(r);
                c.g[A2][0] = full64(r);
                c.g[A3][0] = full64(r);
            },
        );
    }

    // --- RestoreNode_Save. ----------------------------------------------------------------------
    // Straight-line: WorldObj_Save(self, stream) with both whole lanes; returns callee v0.

    pair!(
        old_restore_save,
        new_restore_save,
        ssx3_ee::s11::f_00351010__generated,
        a_restore_node_save
    );

    #[test]
    fn restore_node_save_boundary() {
        run_case(
            old_restore_save,
            new_restore_save,
            0x0035_1010,
            16,
            &|c, r, _seed| {
                c.g[A0][0] = full64(r);
                c.g[A1][0] = full64(r);
                c.g[A2][0] = full64(r);
                c.g[A3][0] = full64(r);
            },
        );
    }

    // --- RestoreNode_ctor. ----------------------------------------------------------------------
    // Straight-line: WorldObj_ctor(self, 1, 0x13, node) whole lanes, vtable 0x491680, then clear
    // bits 5/6 and clear bit 1 / set bit 2 of the instance flags; whole-self return.

    pair!(
        old_restore_ctor,
        new_restore_ctor,
        ssx3_ee::s11::f_00350f60__generated,
        a_restore_node_ctor
    );

    #[test]
    fn restore_node_ctor_boundary() {
        run_case(
            old_restore_ctor,
            new_restore_ctor,
            0x0035_0f60,
            24,
            &|c, r, seed| {
                fill(c, r, SELF, 0x100 / 4);
                fill(c, r, INST, 0x100 / 4);
                put32(c, SELF + INSTANCE, INST);
                let flags = match seed % 4 {
                    0 => 0x0000_0062,
                    1 => 0,
                    2 => r.next_u32() | 0x62,
                    _ => r.next_u32(),
                };
                put32(c, INST + FLAGS, flags);
                let hi = if seed % 3 == 0 {
                    0x2222_0000_0000_0000u64
                } else {
                    0
                };
                c.g[A0][0] = hi | SELF as u64;
                c.g[A1][0] = full64(r);
                c.g[A2][0] = full64(r);
                c.g[A3][0] = full64(r);
            },
        );
    }

    // --- DeadFade_ctor_2. -----------------------------------------------------------------------
    // Branches: other null, other with hasAnimMats false, true (1) and high-word-only nonzero;
    // copied matrices path (memcpy with count<<6 and whole pointers) and hierarchy path (root
    // transform call or instance world matrix, per-part loop parent == -1 / child, count <= 0
    // skip, count 1..4, delete other via slot 1 with flags 3, instance flags update); descriptor
    // block copy with 4-byte-aligned desc, whole pointers/args, VU0 blend arithmetic with random
    // and edge float matrices.

    pair!(
        old_ctor_2,
        new_ctor_2,
        ssx3_ee::s11::f_00350750__generated,
        a_dead_fade_ctor_2
    );

    fn ctor2_setup(c: &mut Cpu, r: &mut Rng, seed: u32) {
        fill(c, r, SELF, 0x100 / 4);
        fill(c, r, INST, 0x100 / 4);
        fill(c, r, MODEL_BUF, 0x40 / 4);
        fill(c, r, PARTS, 0x100 / 4);
        fill(c, r, MATS_BUF, 0x400 / 4);
        fill(c, r, ANIM_SRC, 0x100 / 4);
        fill(c, r, ROOT_MAT, 0x40 / 4);
        fill(c, r, PART_MATS, 0x400 / 4);
        fill(c, r, OTHER, 0x100 / 4);
        fill(c, r, VTBL, 0x100 / 4);
        fill(c, r, DESC, 0x40 / 4);

        let mode = seed % 12;
        let (other_full, has_mode, count) = match mode {
            0 => (0u64, 0u32, 0u32),
            1 => (0u64, 0u32, 3u32),
            2 => (OTHER as u64, 0, 2),
            3 => (OTHER as u64, 1, 1),
            4 => (0xdead_beef_0000_0000u64 | OTHER as u64, 2, 3),
            5 => (OTHER as u64, 0, 0x8000_0000),
            6 => (OTHER as u64, 0, 0xffff_ffff),
            7 => (0x0000_0001_0000_0000u64 | OTHER as u64, 1, 4),
            8 => (OTHER as u64, 0, 4),
            9 => (OTHER as u64, 0, 0),
            10 => (0x0000_0001_0000_0000u64, 0, 1),
            _ => (OTHER as u64, 2, 2),
        };
        if mode == 10 {
            put32(c, 0x0c, VTBL);
        }

        put32(c, SELF + INSTANCE, INST);
        put32(c, INST + MODEL, MODEL_BUF);
        put32(c, INST + SCALE, r.edge_f32());
        if seed % 4 == 0 {
            put32(c, INST + FLAGS, 0x0000_0062);
        }
        put32(c, MODEL_BUF + MODEL_COUNT, count);
        put32(c, MODEL_BUF + MODEL_PARTS, PARTS);
        for i in 0..8u32 {
            let parent = match (seed.wrapping_add(i * 3)) % 5 {
                0 => u32::MAX,
                1 => 0,
                2 => 1,
                3 => 2,
                _ => i % 4,
            };
            put32(c, PARTS + PART_SIZE * i, parent);
            put32(
                c,
                PARTS + PART_SIZE * i + PART_MAT,
                PART_MATS + 0x40 * (i % 8),
            );
        }

        let desc_addr = DESC + 4 * (seed % 4);
        let fade_bits = match seed % 9 {
            0 => 0x3f80_0000,
            1 => 0xc000_0000,
            2 => 0x0000_0001,
            3 => 0x7f80_0000,
            4 => 0x8000_0000,
            5 => 0,
            _ => r.edge_f32(),
        };
        let zvel_bits = match seed % 6 {
            0 => 0,
            1 => 0x3f80_0000,
            2 => r.edge_f32(),
            3 => 0xc000_0000,
            _ => r.f32(100.0),
        };
        put32(c, desc_addr + 8, fade_bits);
        put32(c, desc_addr + 0x0c, zvel_bits);

        let time_bits = match seed % 8 {
            0 => r.edge_f32(),
            1 => 0x3f80_0000,
            2 => 0xc000_0000,
            3 => 0x0000_0001,
            4 => 0x7f80_0000,
            5 => 0x8000_0000,
            6 => 0,
            _ => r.f32(100.0),
        };
        put32(c, CFG + C_TIME, time_bits);
        put32(c, CFG + C_HAS, has_mode);
        let anim = (ANIM_SRC as u64)
            | if seed % 4 == 0 {
                0x0000_0001_0000_0000
            } else {
                0
            };
        put32(c, CFG + C_ANIM, anim as u32);
        put32(c, CFG + C_ANIM_HI, (anim >> 32) as u32);
        let root = (ROOT_MAT as u64)
            | if seed % 5 == 0 {
                0xdead_beef_0000_0000
            } else {
                0
            };
        put32(c, CFG + C_ROOT, root as u32);
        put32(c, CFG + C_ROOT_HI, (root >> 32) as u32);
        let newp = (MATS_BUF as u64)
            | if seed % 6 == 0 {
                0x1111_0000_0000_0000
            } else {
                0
            };
        put32(c, CFG + C_NEW, newp as u32);
        put32(c, CFG + C_NEW_HI, (newp >> 32) as u32);

        // Vtable slots: delete (1), root (24), hasAnimMats (26), getAnimMats (27).
        for (off, target) in [
            (0x08u32, VT_DELETE),
            (0xc0u32, VT_ROOT),
            (0xd0u32, VT_HAS_ANIM),
            (0xd8u32, VT_GET_ANIM),
        ] {
            let delta = (r.next_u32() as i16 as i32 & !3) as u32;
            c.bus.write16(VTBL + off, delta as u16);
            put32(c, VTBL + off + 4, target);
        }
        put32(c, OTHER + 0x0c, VTBL);

        let desc_hi = if seed % 7 == 0 {
            0x2222_0000_0000_0000u64
        } else {
            0
        };
        let self_hi = if seed % 5 == 0 {
            0x0000_0001_0000_0000u64
        } else {
            0
        };
        c.g[A0][0] = self_hi | SELF as u64;
        c.g[A1][0] = full64(r);
        c.g[A2][0] = full64(r);
        c.g[A3][0] = desc_hi | desc_addr as u64;
        c.g[T0][0] = other_full;
        c.g[T1][0] = full64(r);
    }

    #[test]
    fn dead_fade_ctor_2_boundary() {
        run_case(old_ctor_2, new_ctor_2, 0x0035_0750, 240, &|c, r, seed| {
            ctor2_setup(c, r, seed)
        });
    }

    // --- DeadFade_Save. -------------------------------------------------------------------------
    // Straight-line: WorldObj_Save(self, stream) with both whole lanes; returns callee v0.

    pair!(
        old_dead_fade_save,
        new_dead_fade_save,
        ssx3_ee::s11::f_00350e70__generated,
        a_dead_fade_save
    );

    #[test]
    fn dead_fade_save_boundary() {
        run_case(
            old_dead_fade_save,
            new_dead_fade_save,
            0x0035_0e70,
            16,
            &|c, r, _seed| {
                c.g[A0][0] = full64(r);
                c.g[A1][0] = full64(r);
                c.g[A2][0] = full64(r);
                c.g[A3][0] = full64(r);
            },
        );
    }
}
