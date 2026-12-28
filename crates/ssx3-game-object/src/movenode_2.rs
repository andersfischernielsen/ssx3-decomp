//! `movenode_2` (object), native (`docs/plans/single-loop.md`, cluster n22, list
//! `list-n22-object-movenode-2`): the object/particle constructors, the position, parent, magnet
//! and avalanche-spline modifiers, and the multi-particle manager and particle lifecycle.
//!
//! The words of the four modifiers are typed (`transform_modifiers`), and so are their boxes: the
//! constructors adopt each box as a `tBoundBox` part keyed at its address (`obj_node::BoundBox`,
//! `+0x10`, the magnet's `+0x20`; area `ob`, list O4-1), and the saves stream them through a
//! window. Their matrices (read by the native renderer) and the other objects stay in guest RAM at
//! their real layouts, and those fields are reached through the named offsets below.
//! `MagnetModifier_Update` still reads the rider's position through a window (`peek_at`): it gets
//! only the pointer `World_GetRiderPosition`'s virtual returns. Calls into code that is still register-level stay `call_full` calls by address
//! with whole 64-bit argument lanes (same-unit calls included, so the call logs match the
//! generated bodies). Whole incoming argument lanes the old wrappers hand to a base constructor
//! are forwarded unchanged; virtual calls pass their real arguments only.
//!
//! Floats: `MagnetModifier_ctor` multiplies the incoming speed by the `gp-0x2a84` constant with
//! [`FpuF32`], `MagnetModifier_Update` runs the PS2 scalar `add.s`/`div.s`/`mul.s` in the old
//! operation order with [`FpuF32`] and the vector sub/dot/scale/add with [`VuF32`] lane by lane.
//! `MagnetModifier_Update` keeps the old tick-rate scaling of the distance step (`tick::rate`,
//! exact at 60 Hz). Matrix copies (`lqc2`/`sqc2` quadruples) publish VF1..VF4; the update's final
//! VF3/VF4/VF5 scratch is published too. Raw float bits are copied otherwise.
//!
//! `MultiParticleMan_Load` (0x0035_7d28) is typed with a lent 4-byte stack word (accepted Rule 4
//! bridge, `with_frame`): the stream's slot-2 `Read` is a virtual call of unknown class that
//! writes the `has` word through its `a1`, and the body reads it back to choose between a null
//! slot and an allocated, constructed particle.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, stale
//! argument registers for callees that ignore them, incidental GPR/FPU/VU scratch leftovers apart
//! from the matrix copies and the update's final VF3/VF4/VF5, and event back-edge delivery timing
//! (native code charges no cycles; the 60 Hz boundary fixtures never make an event due). Kernel
//! services: none.

use crate::abi::{arg64, farg};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::events::{deliver_event_here, event_due};
use crate::multiparticle_state::{MANAGER_SLOTS, MultiParticle, MultiParticleMan, slot_index};
use crate::ps2f::{FpuF32, Vec4, VuF32, floats, lanes, vu0_scratch};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::emitter::{PARTICLE_IN_STATIC, read_particle_emitter};
use ssx3_game_base::obj_node::{
    BLOCK_EFFECTS, MAGNET_BOX_AT, MODIFIER_BOX_AT, adopt_box, mod_link_next,
};
use ssx3_game_intersect::mod_state::block_of;
use ssx3_game_intersect::transform_modifiers::{
    AvaSplineModifier, MagnetModifier, ParentPart, PositionModifier,
};

type R<T> = Result<T, Unwound>;
type V4 = [VuF32; 4];

// --- Guest functions still called by address. --------------------------------------------------

const MOD_OBJ_CTOR_2: u32 = 0x0035_52d8;
const POSITION_MODIFIER_CTOR: u32 = 0x0035_6eb8;
const POSITION_MODIFIER_CTOR_3: u32 = 0x0035_6f68;
const POSITION_MODIFIER_SAVE: u32 = 0x0035_7000;
const MOD_OBJ_UPDATE: u32 = 0x0035_6198;
const MULTI_PARTICLE_DTOR: u32 = 0x0035_7fa0;
const MULTI_PARTICLE_CTOR: u32 = 0x0035_7dd8;
const MULTI_PARTICLE_CTOR_2: u32 = 0x0035_7e80;
const MULTI_PARTICLE_MAN_CREATE_SLOT: u32 = 0x0035_7a78;
const MULTI_PARTICLE_MAN_CLEAR: u32 = 0x0035_7b38;
const MULTI_PARTICLE_REMOVE_SECTION_INSTANCES: u32 = 0x0035_8140;
const MULTI_PARTICLE_CREATE_EMITTER: u32 = 0x0035_8020;
const MEM_MAN_ALLOC: u32 = 0x0031_7d70;
const BUILTIN_DELETE: u32 = 0x0031_7e50;
const MEM_FREE: u32 = 0x0031_7e98;
const MEM_COPY_3E6574: u32 = 0x003e_6574;
const DESC_READ_370AF8: u32 = 0x0037_0af8;
const WORLD_GET_RIDER: u32 = 0x002d_1b08;
const WORLD_GET_RIDER_POSITION: u32 = 0x002d_1b58;
const WORLD_GET_SECONDS_PER_TICK: u32 = 0x002d_1c70;
const WORLD_GET_AVALANCHE_MATRIX: u32 = 0x002d_1cf0;

// --- Guest data, gp-relative offsets and object field offsets. --------------------------------

/// The identity matrix (`D_004FF1A0`), copied by the position modifier constructor.
const IDENTITY_MATRIX: u32 = 0x004f_f1a0;
/// `MagnetModifier_ctor` loads this float from `gp - 0x2a84` and scales the speed by it.
const GP_MAGNET_SCALE: u32 = 0x2a84;
/// `gp + 0xf38`: the singleton `MultiParticleMan*` pointer.
const GP_MULTI_PARTICLE_MAN: u32 = 0xf38;

/// Object vtables.
const OBJECT_VTABLE: u32 = 0x0049_0e80;
const PARTICLE_VTABLE: u32 = 0x0048_ee60;
const POSITION_MODIFIER_VTABLE: u32 = 0x0048_f5f0;
const PARENT_MODIFIER_VTABLE: u32 = 0x0048_f508;
const MAGNET_MODIFIER_VTABLE: u32 = 0x0048_f420;
const AVA_SPLINE_MODIFIER_VTABLE: u32 = 0x0048_f338;

/// `ModObj` / `Particle` fields.
const OBJ_VTABLE: u32 = 0x0c;
const OBJ_FIELD_5C: u32 = 0x5c;

/// The matrix of a `PositionModifier` / `ParentModifier` and its translation row.
const POSMOD_MATRIX: u32 = 0x50;
const POSMOD_TRANSLATION: u32 = 0x80;

/// The part of a `MagnetModifier` the stream moves before the matrix, and the matrix with its
/// translation row.
const MAGNET_STATE: u32 = 0x10;
const MAGNET_MATRIX: u32 = 0x60;
const MAGNET_TRANSLATION: u32 = 0x90;
/// A magnet nearer than this to its rider has arrived.
const MAGNET_ARRIVAL_DISTANCE: f32 = 50.0;

/// The part of an `AvaSplineModifier` the stream moves, and its matrix.
const AVA_STATE: u32 = 0x10;
const AVA_MATRIX: u32 = 0x40;
/// An instance's matrix.
const INSTANCE_MATRIX: u32 = 0x10;

/// `MultiParticle` / `sMultiPart_7DD8` fields.
const MP_COUNT: u32 = 0x04;
const MP_AB: u32 = 0x20;
const MP_POS: u32 = 0x40;
const MP_DATA_SIZE: u32 = 0xd8;
const MP_ALLOC_TAG: u64 = 0x0048_ea10;
const MP_ALLOC_FLAGS: u64 = 0x2000_0000;
const MP_SLOT_SIZE: u32 = 0x50;
const MP_SLOT_TAG: u64 = 0x0048_ea00;
const MP_SLOT_FLAGS: u64 = 0x2000_0000;
const MP_DTOR_OWNER_VTABLE: u32 = 0x18c;

/// Stream vtable slots `{ i16 delta; i16; u32 fn }`.
const STREAM_WRITE_SLOT: u32 = 0x08;
const STREAM_READ_SLOT: u32 = 0x10;
const STREAM_PTR_SLOT: u32 = 0x18;
const STREAM_OBJ_SLOT: u32 = 0x28;

/// Virtual slot on the parent object (`vt[42]`, `0x150`/`0x154`).
const PARENT_ATTACH_SLOT: u32 = 0x150;
/// Virtual slot on the multi-particle owner (`vt[1]`, `0x08`/`0x0c`).
const OBJ_DONE_SLOT: u32 = 0x08;
/// Virtual slot on the rider object (`vt[8]`, `0x40`/`0x44`).
const RIDER_CHECK_SLOT: u32 = 0x40;

/// Old loop back-edge heads for event delivery.
const MP_MAN_DTOR_LOOP: u32 = 0x0035_7a28;
const MP_MAN_CLEAR_LOOP: u32 = 0x0035_7b50;
const MP_MAN_LOAD_LOOP: u32 = 0x0035_7d58;
const MP_MAN_UNLOAD_LOOP: u32 = 0x0035_7bb8;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rdq(c: &mut Cpu, a: u32) -> u128 {
    c.bus.read128(a)
}

#[inline]
fn wrq(c: &mut Cpu, a: u32, q: u128) {
    c.bus.write128(a, q);
}

#[inline]
fn to_v4(q: u128) -> V4 {
    [
        VuF32(q as u32),
        VuF32((q >> 32) as u32),
        VuF32((q >> 64) as u32),
        VuF32((q >> 96) as u32),
    ]
}

#[inline]
fn as_vec4(v: V4) -> Vec4 {
    Vec4 {
        x: v[0],
        y: v[1],
        z: v[2],
        w: v[3],
    }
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

/// A virtual call through `{ delta; pad; fn }` at `vt + off`, with `this = obj + delta`,
/// followed by the real argument lanes in `args`.
fn vcall_slot(c: &mut Cpu, obj: u32, vt: u64, off: u32, args: &[u64]) -> R<u64> {
    let vt_lo = vt as u32;
    let delta = c.lh(vt_lo.wrapping_add(off)) as u32;
    let func = c.lw(vt_lo.wrapping_add(off + 4)) as u32;
    let recv = sx(obj.wrapping_add(delta));
    let mut regs = [0u64; 8];
    regs[0] = recv as u64;
    for (i, &arg) in args.iter().enumerate().take(7) {
        regs[i + 1] = arg;
    }
    call_full(c, func, regs)
}

/// Four VU0 `lqc2`/`sqc2` pairs, loaded before stored and publishing VF1..VF4.
fn copy_matrix_quads(c: &mut Cpu, src: u32, dst: u32) {
    let q = [
        rdq(c, src),
        rdq(c, src.wrapping_add(0x10)),
        rdq(c, src.wrapping_add(0x20)),
        rdq(c, src.wrapping_add(0x30)),
    ];
    for (i, &v) in q.iter().enumerate() {
        vu0_scratch::set_vf(c, i + 1, 0b1111, Vec4::from_bits(v));
    }
    for (i, &v) in q.iter().enumerate() {
        wrq(c, dst.wrapping_add(0x10 * i as u32), v);
    }
}

/// The old `vaddw.x vf6; vmul.xyzw vf4; vadday.x ACC; vmaddaz.x ACC; vmaddw.x vf4` sequence.
fn vu_length(v: V4) -> VuF32 {
    let sq = [v[0] * v[0], v[1] * v[1], v[2] * v[2], v[3] * v[3]];
    let acc = sq[0] + sq[1];
    let acc = VuF32::madd(acc, VuF32::ONE, sq[2]);
    let dot = VuF32::madd(acc, VuF32::ONE, sq[3]);
    VuF32::sqrt(dot)
}

#[inline]
fn vsub(a: V4, b: V4) -> V4 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2], a[3] - b[3]]
}

#[inline]
fn vadd(a: V4, b: V4) -> V4 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2], a[3] + b[3]]
}

#[inline]
fn vscale(v: V4, s: VuF32) -> V4 {
    [v[0] * s, v[1] * s, v[2] * s, v[3] * s]
}

// --- Object_ctor_2 / Particle_ctor (0x356e60 / 0x357918). --------------------------------------

/// `Object* Object_ctor_2(Object* self, ...)` (0x356e60): construct the move node base (the
/// base constructor reads the stream in `a2`; all incoming lanes are forwarded), install the
/// object vtable at `+0xc`, and return whole `self`.
pub fn object_ctor_2(
    c: &mut Cpu,
    this_full: u64,
    a1_full: u64,
    a2_full: u64,
    a3_full: u64,
) -> R<u64> {
    call_full(
        c,
        MOD_OBJ_CTOR_2,
        [this_full, a1_full, a2_full, a3_full, 0, 0, 0, 0],
    )?;
    let this = this_full as u32;
    c.sw(this.wrapping_add(OBJ_VTABLE), OBJECT_VTABLE as u64);
    Ok(this_full)
}

/// `Particle* Particle_ctor(Particle* self, ...)` (0x357918): construct the move node base,
/// install the particle vtable at `+0xc`, and return whole `self`.
pub fn particle_ctor(
    c: &mut Cpu,
    this_full: u64,
    a1_full: u64,
    a2_full: u64,
    a3_full: u64,
) -> R<u64> {
    call_full(
        c,
        MOD_OBJ_CTOR_2,
        [this_full, a1_full, a2_full, a3_full, 0, 0, 0, 0],
    )?;
    let this = this_full as u32;
    c.sw(this.wrapping_add(OBJ_VTABLE), PARTICLE_VTABLE as u64);
    Ok(this_full)
}

// --- PositionModifier (0x356eb8 / 0x356ff0). ---------------------------------------------------

/// Adopt the box (`tBoundBox`) of the transform modifier at `this` (`at`: `MODIFIER_BOX_AT` or
/// `MAGNET_BOX_AT`), after the constructor's raw writes of the box words (none, or a stream
/// read). A null `self` (an allocation that failed) adopts nothing: its writes stay views.
fn adopt_modifier_box(c: &mut Cpu, this: u32, at: u32) {
    if this != 0 {
        adopt_box(c, this.wrapping_add(at));
    }
}

/// `PositionModifier* PositionModifier_ctor(PositionModifier* self, const Quad* pos)`
/// (0x356eb8): install the vtable, adopt the box (`+0x10`, a `BoundBox`: the bounds setter and
/// every reader of `getBoundBox`'s answer use it typed from here on), copy `pos` to `+0x30`, copy
/// the identity matrix at `0x004ff1a0` to `+0x50` (all four quads loaded before stored), set the
/// pending flag at `+0x44` and copy the home position (`+0x30`) to `+0x80`; return whole `self`.
/// A null `self` (a failed allocation) adopts nothing.
pub fn position_modifier_ctor(c: &mut Cpu, this_full: u64, pos_full: u64) -> u64 {
    let this = this_full as u32;
    c.sw(this, POSITION_MODIFIER_VTABLE as u64);
    adopt_modifier_box(c, this, MODIFIER_BOX_AT);
    let position = rdq(c, pos_full as u32);
    c.with_view(this, |m: &mut PositionModifier| {
        m.position = Vec4::from_bits(position).to_f32s();
        m.changed = 1;
    });
    copy_matrix_quads(c, IDENTITY_MATRIX, this.wrapping_add(POSMOD_MATRIX));
    wrq(c, this.wrapping_add(POSMOD_TRANSLATION), position);
    this_full
}

/// `void PositionModifier_UpdateTransform(PositionModifier* self)` (0x356ff0): publish the
/// node's offset (`+0x30`, a quadword) at `+0x80` and clear the pending flag at `+0x44`.
pub fn position_modifier_update_transform(c: &mut Cpu, this_full: u64) {
    let this = this_full as u32;
    let m = c.object::<PositionModifier>(this);
    m.changed = 0;
    let position = Vec4::from_f32s(m.position).to_bits();
    wrq(c, this.wrapping_add(POSMOD_TRANSLATION), position);
}

// --- ParentModifier (0x357038 / 0x357090 / 0x357210 / 0x357278). -------------------------------

/// `ParentModifier* ParentModifier_ctor(self, a1, a2, pos)` (0x357038): construct the position
/// modifier with `pos` in `a3` (it adopts the box), then install the parent vtable and store `a1`
/// at `+0xa0` and `a2` at `+0x90`; return whole `self`. The base call keeps the old lanes:
/// `(self, pos, a2, pos)`.
pub fn parent_modifier_ctor(
    c: &mut Cpu,
    this_full: u64,
    a1_full: u64,
    a2_full: u64,
    a3_full: u64,
) -> R<u64> {
    call_full(
        c,
        POSITION_MODIFIER_CTOR,
        [this_full, a3_full, a2_full, a3_full, 0, 0, 0, 0],
    )?;
    let this = this_full as u32;
    // The base constructor adopted the box; this keeps it typed even when it ran as old code.
    adopt_modifier_box(c, this, MODIFIER_BOX_AT);
    c.with_view(ParentPart::of(this), |m: &mut ParentPart| {
        m.instance = a1_full as u32;
        m.node = a2_full as u32;
    });
    c.sw(this, PARENT_MODIFIER_VTABLE as u64);
    Ok(this_full)
}

/// `ParentModifier* ParentModifier_ctor_2(ParentModifier* self, Stream* stream)` (0x357090):
/// construct the base position modifier (forwarding the incoming lanes; it reads and adopts the
/// box), install the parent
/// vtable, write `self + 0x90` (4 bytes) through the stream's slot 2 and store the slot-3 getter
/// result at `+0xa0`; the stream vtable is re-read before the second call; return whole `self`.
pub fn parent_modifier_ctor_2(
    c: &mut Cpu,
    this_full: u64,
    stream_full: u64,
    a2_full: u64,
    a3_full: u64,
) -> R<u64> {
    let this = this_full as u32;
    c.release_object(this);
    c.release_object(ParentPart::of(this));
    call_full(
        c,
        POSITION_MODIFIER_CTOR_3,
        [this_full, stream_full, a2_full, a3_full, 0, 0, 0, 0],
    )?;
    // The base constructor read the box from the stream and adopted it (kept typed here too).
    adopt_modifier_box(c, this, MODIFIER_BOX_AT);
    let stream = stream_full as u32;
    c.sw(this, PARENT_MODIFIER_VTABLE as u64);
    let node = sx(ParentPart::of(this)) as u64;
    let vt = c.lw(stream);
    vcall_slot(c, stream, vt, STREAM_READ_SLOT, &[node, 4])?;
    let vt = c.lw(stream);
    let instance = vcall_slot(c, stream, vt, STREAM_PTR_SLOT, &[])?;
    c.with_view(ParentPart::of(this), |m: &mut ParentPart| {
        m.instance = instance as u32
    });
    Ok(this_full)
}

/// `void ParentModifier_v22(ParentModifier* self, void* obj)` (0x357210): when the parent and
/// its owner exist, temporarily store `self->+0x90` in `obj->+0x5c`, call the parent's attach
/// slot with `(parent, obj)`, and restore the saved word.
pub fn parent_modifier_v22(c: &mut Cpu, this_full: u64, obj_full: u64) -> R<()> {
    let obj = obj_full as u32;
    let (instance, node) = c.read_object(ParentPart::of(this_full as u32), |m: &ParentPart| {
        (m.instance, m.node)
    });
    if instance == 0 {
        return Ok(());
    }
    let owner = c.lw(instance.wrapping_add(OBJ_VTABLE));
    if owner == 0 {
        return Ok(());
    }
    let saved = c.lw(obj.wrapping_add(OBJ_FIELD_5C));
    c.sw(obj.wrapping_add(OBJ_FIELD_5C), node as u64);
    let vt = c.lw((owner as u32).wrapping_add(OBJ_VTABLE));
    vcall_slot(c, owner as u32, vt, PARENT_ATTACH_SLOT, &[obj_full])?;
    c.sw(obj.wrapping_add(OBJ_FIELD_5C), saved);
    Ok(())
}

/// `void ParentModifier_Save(ParentModifier* self, Stream* stream)` (0x357278): save the base
/// position modifier, write `self+0x90` (4 bytes) through stream slot 1, then reload the stream
/// vtable and write `*(self+0xa0)` through stream slot 5.
pub fn parent_modifier_save(
    c: &mut Cpu,
    this_full: u64,
    stream_full: u64,
    a2_full: u64,
    a3_full: u64,
) -> R<()> {
    let this = this_full as u32;
    c.release_object(this);
    c.release_object(ParentPart::of(this));
    call_full(
        c,
        POSITION_MODIFIER_SAVE,
        [this_full, stream_full, a2_full, a3_full, 0, 0, 0, 0],
    )?;
    let stream = stream_full as u32;
    let vt = c.lw(stream);
    let node = sx(ParentPart::of(this)) as u64;
    vcall_slot(c, stream, vt, STREAM_WRITE_SLOT, &[node, 4])?;
    let vt = c.lw(stream);
    let instance = c.read_object(ParentPart::of(this), |m: &ParentPart| sx(m.instance));
    vcall_slot(c, stream, vt, STREAM_OBJ_SLOT, &[instance])?;
    Ok(())
}

// --- MagnetModifier (0x3572e0 / 0x357358 / 0x3573f8 / 0x357528 / 0x357660 / 0x3576d0). ---------

/// `MagnetModifier* MagnetModifier_ctor(self, owner, mat, float a, float b)` (0x3572e0):
/// install the vtable, adopt the box (`+0x20`, a `BoundBox`; none for a null `self`), store the
/// owner at `+0xa0`, the first float at `+0x40` and the second
/// scaled by the `gp-0x2a84` float at `+0x48`, clear `+0x4c`/`+0x54`, initialise the target id to
/// `-1`, copy the 4x4 matrix to `+0x60`, then copy the matrix's last quad (now at `+0x90`) to
/// `+0x10`, mark `+0x50` and return whole `self`.
pub fn magnet_modifier_ctor(
    c: &mut Cpu,
    this_full: u64,
    owner_full: u64,
    mat_full: u64,
    a: FpuF32,
    b: FpuF32,
) -> u64 {
    let this = this_full as u32;
    let mat = mat_full as u32;
    let gp = c.g[GP][0] as u32;
    let scale = FpuF32(c.bus.read32(gp.wrapping_sub(GP_MAGNET_SCALE)));
    let speed = b * scale;
    c.sw(this, MAGNET_MODIFIER_VTABLE as u64);
    adopt_modifier_box(c, this, MAGNET_BOX_AT);
    copy_matrix_quads(c, mat, this.wrapping_add(MAGNET_MATRIX));
    let place = rdq(c, this.wrapping_add(MAGNET_TRANSLATION));
    c.with_view(this, |m: &mut MagnetModifier| {
        m.position = Vec4::from_bits(place).to_f32s();
        m.radius = a.to_f32();
        m.target = -1;
        m.speed = speed.to_f32();
        m.time = 0.0;
        m.changed = 1;
        m.arrived = 0;
        m.instance = owner_full as u32;
    });
    this_full
}

/// `MagnetModifier* MagnetModifier_ctor_2(MagnetModifier* self, Stream* stream)` (0x357358):
/// install the vtable, read the owner id through stream slot 3 into `+0xa0`, read `0x50` bytes
/// into `+0x10` and `0x40` bytes into `+0x60` through slot 2 (re-reading the stream vtable before
/// every read), adopt the box the first read filled (`+0x20`), mark `+0x50` and return whole
/// `self`.
pub fn magnet_modifier_ctor_2(c: &mut Cpu, this_full: u64, stream_full: u64) -> R<u64> {
    let this = this_full as u32;
    let stream = stream_full as u32;
    c.release_object(this);
    c.sw(this, MAGNET_MODIFIER_VTABLE as u64);
    let vt = c.lw(stream);
    let instance = vcall_slot(c, stream, vt, STREAM_PTR_SLOT, &[])?;
    c.with_view(this, |m: &mut MagnetModifier| m.instance = instance as u32);
    let vt = c.lw(stream);
    let dst = sx(this.wrapping_add(MAGNET_STATE)) as u64;
    vcall_slot(c, stream, vt, STREAM_READ_SLOT, &[dst, 0x50])?;
    let vt = c.lw(stream);
    let dst = sx(this.wrapping_add(MAGNET_MATRIX)) as u64;
    vcall_slot(c, stream, vt, STREAM_READ_SLOT, &[dst, 0x40])?;
    // The stream wrote the box (inside the 0x50 bytes at `+0x10`): typed from here on.
    adopt_modifier_box(c, this, MAGNET_BOX_AT);
    c.with_view(this, |m: &mut MagnetModifier| m.changed = 1);
    Ok(this_full)
}

/// `void MagnetModifier_Update(MagnetModifier* self)` (0x3573f8): advance the magnet time, pull
/// the target position from the rider world, and move `self+0x10` toward it (or mark arrival
/// when within 50 units or when the step would overshoot); returns the old body's leftover `v0`
/// (negative target word on the early exit, otherwise 1).
pub fn magnet_modifier_update(c: &mut Cpu, this_full: u64) -> R<u64> {
    let this = this_full as u32;
    // A magnet that waits for a rider is taken up too: it is asked for its state every frame.
    let target = c.object::<MagnetModifier>(this).target;
    if target < 0 {
        return Ok(sx(target as u32));
    }

    call_full(c, WORLD_GET_SECONDS_PER_TICK, [0; 8])?;
    let tick = FpuF32(c.f[0]);
    let m = c.object::<MagnetModifier>(this);
    m.time = (FpuF32::from_f32(m.time) + tick).to_f32();
    let target = sx(m.target as u32);
    let rider_ptr = call_full(c, WORLD_GET_RIDER_POSITION, [target, 0, 0, 0, 0, 0, 0, 0])?;
    let rider = rider_ptr as u32;
    let target_vec = to_v4(c.peek_at(&[rider], |c| rdq(c, rider)));
    let (pos, speed, now) = c.read_object(this, |m: &MagnetModifier| {
        (
            lanes(m.position),
            FpuF32::from_f32(m.speed),
            FpuF32::from_f32(m.time),
        )
    });
    let d = vsub(target_vec, pos);
    let len = vu_length(d);
    let len_f = FpuF32(len.0);

    let mut vf3 = d;
    let mut vf4 = step_squares(d);
    let mut vf5 = d;
    let mut arrived = len_f.lt(FpuF32::from_f32(MAGNET_ARRIVAL_DISTANCE));
    let mut moved_to = None;
    if !arrived {
        let mut scalar = speed.div(len_f) * now;
        let hz = ssx3_game_base::tick::rate(c);
        if hz != 60 {
            let k = FpuF32::from_f32(60.0 / hz as f32);
            scalar = scalar * k;
        }
        let step0 = vscale(d, VuF32(scalar.0));
        let step_len = vu_length(step0);
        arrived = len_f.lt(FpuF32(step_len.0));
        let step = if arrived { d } else { step0 };
        let new_pos = vadd(pos, step);
        moved_to = Some(floats(new_pos));
        vf3 = pos;
        vf4 = step;
        vf5 = new_pos;
    }
    vu0_scratch::set_vf(c, 3, 0b1111, as_vec4(vf3));
    vu0_scratch::set_vf(c, 4, 0b1111, as_vec4(vf4));
    vu0_scratch::set_vf(c, 5, 0b1111, as_vec4(vf5));

    let m = c.object::<MagnetModifier>(this);
    if let Some(position) = moved_to {
        m.position = position;
    }
    if arrived {
        m.arrived = 1;
    }
    m.changed = 1;
    Ok(1)
}

/// The `vmul.xyzw vf4, vf3, vf3` product of the old length sequence (only used to publish the
/// scratch lanes in the early-arrival path).
fn step_squares(v: V4) -> V4 {
    [v[0] * v[0], v[1] * v[1], v[2] * v[2], v[3] * v[3]]
}

/// `void MagnetModifier_UpdateTransform(MagnetModifier* self)` (0x357528): publish the magnet
/// target (`+0x10`) at `+0x90` and clear the pending flag at `+0x50`.
pub fn magnet_modifier_update_transform(c: &mut Cpu, this_full: u64) {
    let this = this_full as u32;
    let m = c.object::<MagnetModifier>(this);
    m.changed = 0;
    let position = Vec4::from_f32s(m.position).to_bits();
    wrq(c, this.wrapping_add(MAGNET_TRANSLATION), position);
}

/// `int MagnetModifier_v09(MagnetModifier* self, int id)` (0x357660): with an unset target id
/// (`+0x44` < 0), ask the rider world for the rider, query its validity slot, and remember `id`
/// when valid; when set, return the cached arrived word (`+0x54`) if the whole 64-bit id matches
/// or 0 otherwise.
pub fn magnet_modifier_v09(c: &mut Cpu, this_full: u64, id_full: u64) -> R<u64> {
    let this = this_full as u32;
    let (target, arrived) = c.read_object(this, |m: &MagnetModifier| (m.target, m.arrived));
    if target >= 0 {
        let same = sx(target as u32) == id_full;
        return Ok(if same { sx(arrived) } else { 0 });
    }
    let obj = call_full(c, WORLD_GET_RIDER, [id_full, 0, 0, 0, 0, 0, 0, 0])?;
    let obj_lo = obj as u32;
    let vt = c.lw(obj_lo);
    let delta = c.lh((vt as u32).wrapping_add(RIDER_CHECK_SLOT)) as u32;
    let func = c.lw((vt as u32).wrapping_add(RIDER_CHECK_SLOT + 4)) as u32;
    let recv = sx(obj_lo.wrapping_add(delta));
    let ok = call_full(c, func, [recv as u64, 0, 0, 0, 0, 0, 0, 0])?;
    if ok != 0 {
        c.with_view(this, |m: &mut MagnetModifier| m.target = id_full as i32);
    }
    Ok(0)
}

/// `void MagnetModifier_Save(MagnetModifier* self, Stream* stream)` (0x3576d0): write the owner
/// at `+0xa0` through stream slot 5, then write `0x50` bytes from `+0x10` and `0x40` bytes from
/// `+0x60` through stream slot 1 (the stream vtable is re-read before every call).
pub fn magnet_modifier_save(c: &mut Cpu, this_full: u64, stream_full: u64) -> R<()> {
    let this = this_full as u32;
    let stream = stream_full as u32;
    c.release_object(this);
    let vt = c.lw(stream);
    let instance = c.read_object(this, |m: &MagnetModifier| sx(m.instance));
    vcall_slot(c, stream, vt, STREAM_OBJ_SLOT, &[instance])?;
    let vt = c.lw(stream);
    let state = this.wrapping_add(MAGNET_STATE);
    // The stream copies the box out of its bytes: a window over the streamed span.
    c.peek_span(state, 0x50, |c| {
        vcall_slot(c, stream, vt, STREAM_WRITE_SLOT, &[sx(state), 0x50])
    })?;
    let vt = c.lw(stream);
    let src = sx(this.wrapping_add(MAGNET_MATRIX)) as u64;
    vcall_slot(c, stream, vt, STREAM_WRITE_SLOT, &[src, 0x40])?;
    Ok(())
}

// --- AvaSplineModifier (0x357750 / 0x357820 / 0x357848). ---------------------------------------

/// `AvaSplineModifier* AvaSplineModifier_ctor(AvaSplineModifier* self, void* src)`
/// (0x357750): install the vtable, adopt the box (`+0x10`, a `BoundBox`; none for a null `self`),
/// store `src` at `+0x80`, clear `+0x30`, and copy four quads from `src+0x10` to `self+0x40` (all
/// loaded before stored); return whole `self`.
pub fn ava_spline_modifier_ctor(c: &mut Cpu, this_full: u64, src_full: u64) -> u64 {
    let this = this_full as u32;
    let src = src_full as u32;
    c.sw(this, AVA_SPLINE_MODIFIER_VTABLE as u64);
    adopt_modifier_box(c, this, MODIFIER_BOX_AT);
    c.with_view(this, |m: &mut AvaSplineModifier| {
        m.instance = src;
        m.radius = 0.0;
    });
    copy_matrix_quads(
        c,
        src.wrapping_add(INSTANCE_MATRIX),
        this.wrapping_add(AVA_MATRIX),
    );
    this_full
}

/// `void AvaSplineModifier_Update(AvaSplineModifier* self)` (0x357820):
/// `World_GetAvalancheMatrix(*(self+0x80), self+0x40)`.
pub fn ava_spline_modifier_update(
    c: &mut Cpu,
    this_full: u64,
    a2_full: u64,
    a3_full: u64,
) -> R<()> {
    let this = this_full as u32;
    let instance = sx(c.object::<AvaSplineModifier>(this).instance);
    let out = sx(this.wrapping_add(AVA_MATRIX)) as u64;
    call_full(
        c,
        WORLD_GET_AVALANCHE_MATRIX,
        [instance, out, a2_full, a3_full, 0, 0, 0, 0],
    )?;
    Ok(())
}

/// `void AvaSplineModifier_Save(AvaSplineModifier* self, Stream* stream)` (0x357848): write
/// `*(self+0x80)` through stream slot 5, then reload the stream vtable and write `0x30` bytes
/// from `self+0x10` through stream slot 1.
pub fn ava_spline_modifier_save(c: &mut Cpu, this_full: u64, stream_full: u64) -> R<()> {
    let this = this_full as u32;
    let stream = stream_full as u32;
    c.release_object(this);
    let vt = c.lw(stream);
    let instance = c.read_object(this, |m: &AvaSplineModifier| sx(m.instance));
    vcall_slot(c, stream, vt, STREAM_OBJ_SLOT, &[instance])?;
    let vt = c.lw(stream);
    let state = this.wrapping_add(AVA_STATE);
    // The stream copies the box out of its bytes: a window over the streamed span.
    c.peek_span(state, 0x30, |c| {
        vcall_slot(c, stream, vt, STREAM_WRITE_SLOT, &[sx(state), 0x30])
    })?;
    Ok(())
}

// --- Particle_Update (0x357950). ---------------------------------------------------------------

/// `void Particle_Update(Particle* self)` (0x357950): run the base object update; unless the
/// modifier block (`+0x1c`) still has effects (its effect list's first link is not null), tell
/// the object's vtable slot 1 (`+8`) it is done (`a1 = 3`).
pub fn particle_update(
    c: &mut Cpu,
    this_full: u64,
    a1_full: u64,
    a2_full: u64,
    a3_full: u64,
) -> R<()> {
    call_full(
        c,
        MOD_OBJ_UPDATE,
        [this_full, a1_full, a2_full, a3_full, 0, 0, 0, 0],
    )?;
    let this = this_full as u32;
    let block = block_of(c, this);
    if block != 0 && mod_link_next(c, (block as u32).wrapping_add(BLOCK_EFFECTS)) != 0 {
        return Ok(());
    }
    if this_full != 0 {
        let vt = c.lw(this.wrapping_add(OBJ_VTABLE));
        vcall_slot(c, this, vt, OBJ_DONE_SLOT, &[3])?;
    }
    Ok(())
}

// --- MultiParticleMan (0x3579c8 / 0x357a00 / 0x357a78 / 0x357b38 / 0x357b90 / 0x357d28). ---

/// `MultiParticleMan* MultiParticleMan_ctor(MultiParticleMan* man)` (0x3579c8): publish the
/// singleton at `gp+0xf38` and clear the four slot pointers at `man+0xc` down to `man+0`; return
/// whole `man`.
pub fn multi_particle_man_ctor(c: &mut Cpu, this_full: u64) -> u64 {
    let this = this_full as u32;
    let gp = c.g[GP][0] as u32;
    c.sw(gp.wrapping_add(GP_MULTI_PARTICLE_MAN), this_full);
    c.object::<MultiParticleMan>(this).slots.fill(0);
    this_full
}

/// `void MultiParticleMan_dtor(self, flags)` (0x357a00): destroy the four owned particle groups
/// (flags 3), clear the singleton pointer, and free the object when `flags & 1`.
pub fn multi_particle_man_dtor(c: &mut Cpu, this_full: u64, flags_full: u64) -> R<()> {
    let this = this_full as u32;
    // The slots, taken once: the particle destructors cannot refill them.
    let slots = c.read_object::<MultiParticleMan, _>(this, |m| m.slots);
    for (i, &slot) in slots.iter().enumerate() {
        if slot != 0 {
            call_full(c, MULTI_PARTICLE_DTOR, [sx(slot), 3, 0, 0, 0, 0, 0, 0])?;
        }
        if i + 1 < slots.len() && event_due(c) {
            deliver_event_here(c, MP_MAN_DTOR_LOOP);
        }
    }
    let gp = c.g[GP][0] as u32;
    c.sw(gp.wrapping_add(GP_MULTI_PARTICLE_MAN), 0);
    if (flags_full & 1) != 0 {
        call_full(c, BUILTIN_DELETE, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    }
    Ok(())
}

/// `void MultiParticleMan_CreateSlot(m, i, a2, a3)` (0x357a78): create slot `i`'s particle on
/// first use through cMemMan_alloc + `MultiParticle_ctor`, store it in the slot, and return the
/// old body's leftover `v0` (the loaded slot value when occupied, the constructor's whole `v0`
/// when created).
pub fn multi_particle_man_create_slot(
    c: &mut Cpu,
    this_full: u64,
    i_full: u64,
    a2_full: u64,
    a3_full: u64,
) -> R<u64> {
    let this = this_full as u32;
    let index = slot_index(c, MULTI_PARTICLE_MAN_CREATE_SLOT, i_full as u32)?;
    let mut v0 = sx(c.read_object::<MultiParticleMan, _>(this, |m| m.slots[index]));
    if v0 == 0 {
        let alloc = call_full(
            c,
            MEM_MAN_ALLOC,
            [
                MP_SLOT_SIZE as u64,
                MP_SLOT_TAG,
                MP_SLOT_FLAGS,
                0,
                0,
                0,
                0,
                0,
            ],
        )?;
        let created = call_full(
            c,
            MULTI_PARTICLE_CTOR,
            [alloc, a2_full, a3_full, 0, 0, 0, 0, 0],
        )?;
        c.object::<MultiParticleMan>(this).slots[index] = created as u32;
        v0 = created;
    }
    Ok(v0)
}

/// `void MultiParticleMan_Clear(MultiParticle** list)` (0x357b38): destroy and clear the four
/// particle slots at `list[0..3]`.
pub fn multi_particle_man_clear(c: &mut Cpu, list_full: u64) -> R<()> {
    // Nothing here constructs the manager, so it is not adopted. Each slot is cleared as soon as
    // its particle is destroyed: a later destructor that unwinds leaves no freed pointer behind.
    let list = list_full as u32;
    for i in 0..MANAGER_SLOTS {
        let slot = c.read_object::<MultiParticleMan, _>(list, |m| m.slots[i]);
        if slot != 0 {
            call_full(c, MULTI_PARTICLE_DTOR, [sx(slot), 3, 0, 0, 0, 0, 0, 0])?;
        }
        c.with_view::<MultiParticleMan, _>(list, |m| m.slots[i] = 0);
        if i + 1 < MANAGER_SLOTS && event_due(c) {
            deliver_event_here(c, MP_MAN_CLEAR_LOOP);
        }
    }
    Ok(())
}

/// `void MultiParticleMan_Load(MultiParticle** self, Stream* stream)` (0x357d28): clear the
/// manager, then for each of the four slots ask the stream (virtual slot 2, `Read(&has, 4)`) whether
/// a particle is stored; when it is, allocate 0x50 bytes and construct it from the stream
/// (`MultiParticle_ctor_2`), otherwise store null. The `has` word is a lent stack buffer.
pub fn multi_particle_man_load(c: &mut Cpu, this_full: u64, stream_full: u64) -> R<()> {
    const STREAM_READ_SLOT: u32 = 0x10;
    let stream = stream_full as u32;
    call_full(
        c,
        MULTI_PARTICLE_MAN_CLEAR,
        [this_full, 0, 0, 0, 0, 0, 0, 0],
    )?;
    let stack = c.g[SP][0];
    let has_at = (stack as u32).wrapping_sub(0x10);
    c.g[SP][0] = sx(has_at);
    let this = this_full as u32;
    let r = (|| -> R<()> {
        for index in 0..MANAGER_SLOTS {
            let vt = c.lw(stream);
            vcall_slot(c, stream, vt, STREAM_READ_SLOT, &[sx(has_at), 4])?;
            let has = c.lw(has_at);
            if has == 0 {
                c.object::<MultiParticleMan>(this).slots[index] = 0;
            } else {
                let alloc = call_full(
                    c,
                    MEM_MAN_ALLOC,
                    [
                        MP_SLOT_SIZE as u64,
                        MP_SLOT_TAG,
                        MP_SLOT_FLAGS,
                        0,
                        0,
                        0,
                        0,
                        0,
                    ],
                )?;
                let created = call_full(
                    c,
                    MULTI_PARTICLE_CTOR_2,
                    [alloc, stream_full, 0, 0, 0, 0, 0, 0],
                )?;
                c.object::<MultiParticleMan>(this).slots[index] = created as u32;
            }
            if index + 1 < MANAGER_SLOTS && event_due(c) {
                deliver_event_here(c, MP_MAN_LOAD_LOOP);
            }
        }
        Ok(())
    })();
    if r.is_ok() {
        c.g[SP][0] = stack;
    }
    r
}

/// `void MultiParticleMan_OnSectionUnload(self, arg)` (0x357b90): call
/// `MultiParticle_RemoveSectionInstances(slot, arg)` for each of the four non-null slots.
pub fn multi_particle_man_on_section_unload(c: &mut Cpu, this_full: u64, arg_full: u64) -> R<()> {
    let this = this_full as u32;
    let slots = c.read_object::<MultiParticleMan, _>(this, |m| m.slots);
    for (i, &slot) in slots.iter().enumerate() {
        if slot != 0 {
            call_full(
                c,
                MULTI_PARTICLE_REMOVE_SECTION_INSTANCES,
                [sx(slot), arg_full, 0, 0, 0, 0, 0, 0],
            )?;
        }
        if i + 1 < slots.len() && event_due(c) {
            deliver_event_here(c, MP_MAN_UNLOAD_LOOP);
        }
    }
    Ok(())
}

// --- MultiParticle_ctor / MultiParticle_ctor_2 / MultiParticle_dtor (0x357dd8 / 0x357e80 / 0x357fa0). ---

/// `sMultiPart* MultiParticle_ctor(mem, src, capacity)` (0x357dd8): store the capacity at `+0`, clear
/// `+4`, allocate the 0xd8-byte data block at `+8` and copy `src` into it, create the emitter,
/// then copy the descriptor's two quads (`+0x160`, `+0x170`) and its position (the `x0` of the
/// particle emitter at `desc + 0x10`, `+0xc0..+0xc8`) plus a zero word to `+0x20`, `+0x30`,
/// `+0x40`; return whole `mem`.
pub fn multi_particle_ctor(
    c: &mut Cpu,
    this_full: u64,
    src_full: u64,
    capacity_full: u64,
) -> R<u64> {
    let this = this_full as u32;
    {
        let p = c.object::<MultiParticle>(this);
        p.capacity = capacity_full as u32;
        p.count = 0;
    }
    let alloc = call_full(
        c,
        MEM_MAN_ALLOC,
        [
            MP_DATA_SIZE as u64,
            MP_ALLOC_TAG,
            MP_ALLOC_FLAGS,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    c.object::<MultiParticle>(this).data = alloc as u32;
    call_full(
        c,
        MEM_COPY_3E6574,
        [alloc, src_full, MP_DATA_SIZE as u64, 0, 0, 0, 0, 0],
    )?;
    call_full(
        c,
        MULTI_PARTICLE_CREATE_EMITTER,
        [this_full, 0, 0, 0, 0, 0, 0, 0],
    )?;
    let desc = c.read_object::<MultiParticle, _>(this, |p| p.desc);
    let q1 = rdq(c, desc.wrapping_add(0x160));
    let q2 = rdq(c, desc.wrapping_add(0x170));
    // The position is the particle emitter's `x0` (`desc + 0x10`, `+0xb0`); floats keep their bits.
    let x0 = read_particle_emitter(c, desc.wrapping_add(PARTICLE_IN_STATIC), |p| p.x0);
    {
        let p = c.object::<MultiParticle>(this);
        p.box_min = [
            q1 as u32,
            (q1 >> 32) as u32,
            (q1 >> 64) as u32,
            (q1 >> 96) as u32,
        ];
        p.box_max = [
            q2 as u32,
            (q2 >> 32) as u32,
            (q2 >> 64) as u32,
            (q2 >> 96) as u32,
        ];
        p.center = [x0[0].to_bits(), x0[1].to_bits(), x0[2].to_bits(), 0];
    }
    Ok(this_full)
}

/// `void* MultiParticle_ctor_2(mem, stream)` (0x357e80): read the two leading 4-byte fields,
/// allocate 0xd8 bytes and read them into the data block, create the emitter, load the
/// descriptor from the stream, read the position (`0x10` at `+0x40`) and boxes (`0x20` at
/// `+0x20`), and when the count at `+4` is positive read `count * 4` bytes into `*(mem+0xc)`.
/// The stream vtable is re-read before every read; return whole `mem`.
pub fn multi_particle_ctor_2(c: &mut Cpu, this_full: u64, stream_full: u64) -> R<u64> {
    let this = this_full as u32;
    let stream = stream_full as u32;

    // The stream writes this block's bytes: drop any typed copy first so the
    // reads land in RAM, then adopt what was read.
    c.release_object(this);
    let vt = c.lw(stream);
    vcall_slot(c, stream, vt, STREAM_READ_SLOT, &[this_full, 4])?;
    let vt = c.lw(stream);
    let dst4 = sx(this.wrapping_add(MP_COUNT)) as u64;
    vcall_slot(c, stream, vt, STREAM_READ_SLOT, &[dst4, 4])?;

    let alloc = call_full(
        c,
        MEM_MAN_ALLOC,
        [
            MP_DATA_SIZE as u64,
            MP_ALLOC_TAG,
            MP_ALLOC_FLAGS,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    c.object::<MultiParticle>(this).data = alloc as u32;

    let vt = c.lw(stream);
    vcall_slot(
        c,
        stream,
        vt,
        STREAM_READ_SLOT,
        &[alloc, MP_DATA_SIZE as u64],
    )?;
    call_full(
        c,
        MULTI_PARTICLE_CREATE_EMITTER,
        [this_full, 0, 0, 0, 0, 0, 0, 0],
    )?;
    let desc = c.read_object::<MultiParticle, _>(this, |p| p.desc);
    call_full(
        c,
        DESC_READ_370AF8,
        [sx(desc), stream_full, 0, 0, 0, 0, 0, 0],
    )?;

    // The position and box reads write this block's bytes too.
    c.release_object(this);
    let vt = c.lw(stream);
    let pos_dst = sx(this.wrapping_add(MP_POS)) as u64;
    vcall_slot(c, stream, vt, STREAM_READ_SLOT, &[pos_dst, 0x10])?;
    let vt = c.lw(stream);
    let ab_dst = sx(this.wrapping_add(MP_AB)) as u64;
    vcall_slot(c, stream, vt, STREAM_READ_SLOT, &[ab_dst, 0x20])?;

    let (count, items) = c.read_object::<MultiParticle, _>(this, |p| (p.count, p.items));
    let size = sx((count as u32) << 2);
    if count > 0 {
        let vt = c.lw(stream);
        vcall_slot(c, stream, vt, STREAM_READ_SLOT, &[sx(items), size as u64])?;
    }
    Ok(this_full)
}

/// `void MultiParticle_dtor(self, flags)` (0x357fa0): free the particle data pointer (`+8`),
/// the optional buffer (`+0xc`), notify the optional owner (`+0x10`) through its vtable slot 1
/// with `(owner, 3)`, and free the object itself when `flags & 1`.
pub fn multi_particle_dtor(c: &mut Cpu, this_full: u64, flags_full: u64) -> R<()> {
    let this = this_full as u32;
    // The owned pointers, taken once: the frees cannot change them.
    let (data, buf, owner) = c.read_object::<MultiParticle, _>(this, |p| (p.data, p.items, p.desc));
    call_full(c, BUILTIN_DELETE, [sx(data), 0, 0, 0, 0, 0, 0, 0])?;
    if buf != 0 {
        call_full(c, MEM_FREE, [sx(buf), 0, 0, 0, 0, 0, 0, 0])?;
    }
    let owner = sx(owner);
    if owner != 0 {
        let vt = c.lw((owner as u32).wrapping_add(MP_DTOR_OWNER_VTABLE));
        vcall_slot(c, owner as u32, vt, OBJ_DONE_SLOT, &[3])?;
    }
    if (flags_full & 1) != 0 {
        call_full(c, BUILTIN_DELETE, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    }
    Ok(())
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

fn a_object_ctor_2(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = object_ctor_2(c, arg64(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_u64(c, ra, r);
}

fn a_position_modifier_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = position_modifier_ctor(c, arg64(c, 0), arg64(c, 1));
    c.g[V0][0] = v;
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn a_position_modifier_update_transform(c: &mut Cpu) {
    let ra = c.g[RA][0];
    position_modifier_update_transform(c, arg64(c, 0));
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn a_parent_modifier_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = parent_modifier_ctor(c, arg64(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_u64(c, ra, r);
}

fn a_parent_modifier_ctor_2(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = parent_modifier_ctor_2(c, arg64(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_u64(c, ra, r);
}

fn a_parent_modifier_v22(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = parent_modifier_v22(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_parent_modifier_save(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = parent_modifier_save(c, arg64(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_void(c, ra, r);
}

fn a_magnet_modifier_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = magnet_modifier_ctor(
        c,
        arg64(c, 0),
        arg64(c, 1),
        arg64(c, 2),
        farg(c, 0),
        farg(c, 1),
    );
    c.g[V0][0] = v;
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn a_magnet_modifier_ctor_2(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = magnet_modifier_ctor_2(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_magnet_modifier_update(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = magnet_modifier_update(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_magnet_modifier_update_transform(c: &mut Cpu) {
    let ra = c.g[RA][0];
    magnet_modifier_update_transform(c, arg64(c, 0));
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn a_magnet_modifier_v09(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = magnet_modifier_v09(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_magnet_modifier_save(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = magnet_modifier_save(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_ava_spline_modifier_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = ava_spline_modifier_ctor(c, arg64(c, 0), arg64(c, 1));
    c.g[V0][0] = v;
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn a_ava_spline_modifier_update(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ava_spline_modifier_update(c, arg64(c, 0), arg64(c, 2), arg64(c, 3));
    done_void(c, ra, r);
}

fn a_ava_spline_modifier_save(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ava_spline_modifier_save(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_particle_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = particle_ctor(c, arg64(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_u64(c, ra, r);
}

fn a_particle_update(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = particle_update(c, arg64(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_void(c, ra, r);
}

fn a_multi_particle_man_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = multi_particle_man_ctor(c, arg64(c, 0));
    c.g[V0][0] = v;
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn a_multi_particle_man_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = multi_particle_man_dtor(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_multi_particle_man_create_slot(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = multi_particle_man_create_slot(c, arg64(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_u64(c, ra, r);
}

fn a_multi_particle_man_load(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = multi_particle_man_load(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_multi_particle_man_clear(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = multi_particle_man_clear(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_multi_particle_man_on_section_unload(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = multi_particle_man_on_section_unload(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_multi_particle_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = multi_particle_ctor(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_multi_particle_ctor_2(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = multi_particle_ctor_2(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_multi_particle_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = multi_particle_dtor(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0035_6e60, a_object_ctor_2, "Object_ctor_2"),
    (
        0x0035_6eb8,
        a_position_modifier_ctor,
        "PositionModifier_ctor",
    ),
    (
        0x0035_6ff0,
        a_position_modifier_update_transform,
        "PositionModifier_UpdateTransform",
    ),
    (0x0035_7038, a_parent_modifier_ctor, "ParentModifier_ctor"),
    (
        0x0035_7090,
        a_parent_modifier_ctor_2,
        "ParentModifier_ctor_2",
    ),
    (0x0035_7210, a_parent_modifier_v22, "ParentModifier_v22"),
    (0x0035_7278, a_parent_modifier_save, "ParentModifier_Save"),
    (0x0035_72e0, a_magnet_modifier_ctor, "MagnetModifier_ctor"),
    (
        0x0035_7358,
        a_magnet_modifier_ctor_2,
        "MagnetModifier_ctor_2",
    ),
    (
        0x0035_73f8,
        a_magnet_modifier_update,
        "MagnetModifier_Update",
    ),
    (
        0x0035_7528,
        a_magnet_modifier_update_transform,
        "MagnetModifier_UpdateTransform",
    ),
    (0x0035_7660, a_magnet_modifier_v09, "MagnetModifier_v09"),
    (0x0035_76d0, a_magnet_modifier_save, "MagnetModifier_Save"),
    (
        0x0035_7750,
        a_ava_spline_modifier_ctor,
        "AvaSplineModifier_ctor",
    ),
    (
        0x0035_7820,
        a_ava_spline_modifier_update,
        "AvaSplineModifier_Update",
    ),
    (
        0x0035_7848,
        a_ava_spline_modifier_save,
        "AvaSplineModifier_Save",
    ),
    (0x0035_7918, a_particle_ctor, "Particle_ctor"),
    (0x0035_7950, a_particle_update, "Particle_Update"),
    (
        0x0035_79c8,
        a_multi_particle_man_ctor,
        "MultiParticleMan_ctor",
    ),
    (
        0x0035_7a00,
        a_multi_particle_man_dtor,
        "MultiParticleMan_dtor",
    ),
    (
        0x0035_7a78,
        a_multi_particle_man_create_slot,
        "MultiParticleMan_CreateSlot",
    ),
    (
        0x0035_7b38,
        a_multi_particle_man_clear,
        "MultiParticleMan_Clear",
    ),
    (
        0x0035_7b90,
        a_multi_particle_man_on_section_unload,
        "MultiParticleMan_OnSectionUnload",
    ),
    (
        0x0035_7d28,
        a_multi_particle_man_load,
        "MultiParticleMan_Load",
    ),
    (0x0035_7dd8, a_multi_particle_ctor, "MultiParticle_ctor"),
    (0x0035_7e80, a_multi_particle_ctor_2, "MultiParticle_ctor_2"),
    (0x0035_7fa0, a_multi_particle_dtor, "MultiParticle_dtor"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, FAKE, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use crate::difftest::{adopt_stale, maybe_stale, store32};
    use crate::ssx3_ee;
    use ssx3_ee_rt::Cpu;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::obj_node::{BoundBox, ModLink};
    use ssx3_game_base::race::rider::Rider;
    use ssx3_game_intersect::mod_state::ModPart;

    /// The typed words as the guest lays them out.
    const OBJ_BLOCK: u32 = 0x1c;
    const PARENTMOD_NODE: u32 = 0x90;
    const PARENTMOD_INSTANCE: u32 = 0xa0;
    const MAGNET_POS: u32 = 0x10;
    const MAGNET_TARGET: u32 = 0x44;
    const MAGNET_SPEED: u32 = 0x48;
    const MAGNET_TIME: u32 = 0x4c;
    const MAGNET_ARRIVED: u32 = 0x54;
    const MAGNET_INSTANCE: u32 = 0xa0;
    const RIDER_POSITION: u32 = 0x110;
    const AVA_INSTANCE: u32 = 0x80;

    /// This module's gate word and magic (`target/gate/native/n22/gates.tsv` row `movenode_2`).
    const GATE: u32 = DATA + 0x2cd0;
    const MAGIC: u32 = 0x5e22_001e;

    /// Private fixture range: DATA + 0x1e_0000 .. 0x1e_9000.
    const FIX: u32 = DATA + 0x1e_0000;
    const RESULT: u32 = FIX;
    const CFG: u32 = FIX + 0x100;

    // `MultiParticle` fields.
    const MP_DATA: u32 = 0x08;
    const MP_ITEMS: u32 = 0x0c;
    const MP_DESC: u32 = 0x10;

    const CFG_ALLOC_RET: u32 = 0x00;
    const CFG_CTOR_RET: u32 = 0x08;
    const CFG_TICK_F0: u32 = 0x10;
    const CFG_RIDER_POS: u32 = 0x18;
    const CFG_WORLD_GET: u32 = 0x20;
    const CFG_MISS_ZERO: u32 = 0x28;
    const CFG_MUT_STREAM: u32 = 0x30;
    const CFG_MUT_VT: u32 = 0x34;
    const CFG_MUT2_STREAM: u32 = 0x38;
    const CFG_MUT2_VT: u32 = 0x3c;
    const CFG_MUT_ADDR: u32 = 0x40;
    const CFG_MUT_VAL: u32 = 0x44;
    const CFG_HAS_MASK: u32 = 0x48;
    const CFG_HAS_N: u32 = 0x4c;
    /// The manager whose slots the particle destructor journals (0: none), its calls so far, and
    /// the call at which it unwinds (from 1; 0: never).
    const CFG_DTOR_MAN: u32 = 0x50;
    const CFG_DTOR_N: u32 = 0x54;
    const CFG_DTOR_UNWIND: u32 = 0x58;
    /// The table and emitter `CreateEmitter` gives its particle (0: it leaves the particle alone).
    const CFG_EMITTER_ITEMS: u32 = 0x5c;
    const CFG_EMITTER_DESC: u32 = 0x60;
    /// Where the stream's next payload lies.
    const CFG_PAYLOAD: u32 = 0x64;
    /// Four slots for each destructor call.
    const DTOR_JOURNAL: u32 = FIX + 0x200;
    /// What `CreateEmitter` finds in the particle.
    const EMITTER_JOURNAL: u32 = FIX + 0x240;
    /// The manager of the fixtures.
    const MANAGER: u32 = FIX + 0x1000;
    /// The particle of the fixtures.
    const PARTICLE: u32 = FIX + 0x1000;
    /// How many bytes the stream has moved.
    const CFG_MOVED: u32 = 0x70;
    /// A write (address, word) that `World_GetSecondsPerTick`, `World_GetRiderPosition` make.
    const CFG_MUT_TICK: u32 = 0x78;
    const CFG_MUT_RIDER: u32 = 0x80;
    /// The modifier of the modifier tests, and what the stream took of it.
    const MODIFIER: u32 = FIX + 0x1000;
    const TAKEN: u32 = FIX + 0x7000;
    /// The owner a save hands to the stream.
    const OWNER: u32 = FIX + 0x7100;
    /// The stream's slot-2 `Read(&has, 4)`: writes the scripted `has` word through `a1`.
    const READ_FN: u32 = FAKE + 0x20;
    /// The stream's slot-2 `Read(dst, len)`: copies the next `len` payload bytes to `dst`.
    const READ_PAYLOAD_FN: u32 = FAKE + 0x40;
    /// A modifier's stream: `Write(from, n)` takes the bytes, `Read(to, n)` writes other ones.
    const STREAM_TAKES: u32 = FAKE + 0x80;
    const STREAM_FILLS: u32 = FAKE + 0x90;
    /// ... `WriteObjectRef(owner)` and the getter of the owner.
    const STREAM_TAKES_OWNER: u32 = FAKE + 0xa0;
    const STREAM_GIVES_OWNER: u32 = FAKE + 0xb0;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    /// The owner of the modifier in a save's test: never zero, another one for each seed.
    fn owner_of(seed: u32) -> u32 {
        (seed % 2) << 31 | (0x0012_3400 + seed)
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

    fn ptr_hi(ptr: u32, hi: u64) -> u64 {
        hi | ptr as u64
    }

    fn delta_i16(seed: u32, r: &mut Rng) -> i16 {
        match seed % 6 {
            0 => 0,
            1 => 4,
            2 => -4,
            3 => 0x7ffc,
            4 => i16::MIN,
            _ => (r.next_u32() as i16) & !3,
        }
    }

    fn set_slot(c: &mut Cpu, vt: u32, off: u32, delta: i16, target: u32) {
        c.bus.write16(vt.wrapping_add(off), delta as u16);
        put32(c, vt.wrapping_add(off + 4), target);
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        put64(c, RESULT, 0);
        for i in 0..(0x80 / 4) {
            put32(c, CFG + 4 * i, 0);
        }
        c.hooks.miss = miss_cfg;
        arm(c);
        r
    }

    /// The block of the modifier is the stream's from the first call on: no part of it may be live.
    fn block_is_released(c: &mut Cpu) {
        assert!(
            c.live_object::<PositionModifier>(MODIFIER).is_none()
                && c.live_object::<ParentPart>(ParentPart::of(MODIFIER))
                    .is_none()
                && c.live_object::<MagnetModifier>(MODIFIER).is_none()
                && c.live_object::<AvaSplineModifier>(MODIFIER).is_none(),
            "the block belongs to the stream now"
        );
    }

    fn stream_moves(c: &mut Cpu, fills: bool) {
        let (at, len) = (c.g[A1][0] as u32, c.g[A2][0] as u32);
        let moved = c.bus.read32(CFG + CFG_MOVED);
        for off in (0..len).step_by(4) {
            if fills {
                put32(c, at + off, 0x5eed_0000 + moved + off);
            } else {
                let word = c.bus.read32(at + off);
                put32(c, TAKEN + moved + off, word);
            }
        }
        put32(c, CFG + CFG_MOVED, moved + len);
    }

    /// The write a callee makes to a word that may be typed.
    fn callee_writes(c: &mut Cpu, entry: u32) {
        let to = c.bus.read32(CFG + entry);
        if to != 0 {
            let word = c.bus.read32(CFG + entry + 4);
            store32(c, to, word);
        }
    }

    fn miss_cfg(c: &mut Cpu, target: u32) {
        let a1 = c.g[A1][0] as u32;
        let len = c.g[A2][0] as u32;
        if (STREAM_TAKES..=STREAM_GIVES_OWNER).contains(&target) {
            block_is_released(c);
        }
        match target {
            STREAM_TAKES | STREAM_FILLS => stream_moves(c, target == STREAM_FILLS),
            // The comparison of calls ignores a last argument of zero.
            STREAM_TAKES_OWNER => {
                let owner = c.g[A1][0];
                put64(c, OWNER, owner);
            }
            _ => {}
        }
        fakes::fake_call(c, target);
        if target == READ_PAYLOAD_FN {
            if (PARTICLE..PARTICLE + MultiParticle::SIZE).contains(&a1) {
                let live = c.live_object::<MultiParticle>(PARTICLE).is_some();
                assert!(!live, "the stream writes the bytes of a live particle");
            }
            let at = c.bus.read32(CFG + CFG_PAYLOAD);
            let bytes = c.bus.read_bytes(at, len as usize);
            c.bus.write_bytes(a1, &bytes);
            c.bus.write32(CFG + CFG_PAYLOAD, at + len);
        }
        if target == READ_FN {
            let n = c.bus.read32(CFG + CFG_HAS_N);
            let mask = c.bus.read32(CFG + CFG_HAS_MASK);
            let has = if (mask >> n) & 1 != 0 {
                0x8000_0000 | (n + 1)
            } else {
                0
            };
            c.bus.write32(a1, has);
            c.bus.write32(CFG + CFG_HAS_N, n + 1);
        }
        if c.bus.read32(CFG + CFG_MISS_ZERO) != 0 {
            c.g[V0][0] = 0;
        }
        let new_vt = c.bus.read32(CFG + CFG_MUT_VT);
        if new_vt != 0 {
            let stream = c.bus.read32(CFG + CFG_MUT_STREAM);
            if stream != 0 {
                c.bus.write32(stream, new_vt);
            }
            c.bus.write32(CFG + CFG_MUT_VT, 0);
        } else {
            let new_vt = c.bus.read32(CFG + CFG_MUT2_VT);
            if new_vt != 0 {
                let stream = c.bus.read32(CFG + CFG_MUT2_STREAM);
                if stream != 0 {
                    c.bus.write32(stream, new_vt);
                }
                c.bus.write32(CFG + CFG_MUT2_VT, 0);
            }
        }
        let addr = c.bus.read32(CFG + CFG_MUT_ADDR);
        if addr != 0 {
            let val = c.bus.read32(CFG + CFG_MUT_VAL);
            c.bus.write32(addr, val);
            c.bus.write32(CFG + CFG_MUT_ADDR, 0);
        }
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
                static ONCE: std::sync::Once = std::sync::Once::new();
                ONCE.call_once(|| {
                    $(
                        hook(
                            std::ptr::addr_of_mut!(ssx3_ee::$shard::$slot),
                            $name,
                            prev_cell($name),
                        );
                    )*
                });
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_multi_particle_man_clear s11 OVERRIDE_00357B38 f_00357b38__generated |c| {
            c.g[V0][0] = 0;
            c.pc = c.g[RA][0] as u32;
        };
        fake_multi_particle_ctor_2 s11 OVERRIDE_00357E80 f_00357e80__generated |c| {
            c.g[V0][0] = c.bus.read64(CFG + CFG_CTOR_RET);
            c.pc = c.g[RA][0] as u32;
        };
        fake_mod_obj_ctor_2 s11 OVERRIDE_003552D8 f_003552d8__generated |c| {
            c.g[V0][0] = 0;
            c.pc = c.g[RA][0] as u32;
        };
        fake_position_modifier_ctor s11 OVERRIDE_00356EB8 f_00356eb8__generated |c| {
            c.g[V0][0] = 0;
            c.pc = c.g[RA][0] as u32;
        };
        fake_position_modifier_ctor_3 s11 OVERRIDE_00356F68 f_00356f68__generated |c| {
            block_is_released(c);
            c.g[V0][0] = 0;
            c.pc = c.g[RA][0] as u32;
        };
        fake_position_modifier_save s11 OVERRIDE_00357000 f_00357000__generated |c| {
            block_is_released(c);
            c.g[V0][0] = 0;
            c.pc = c.g[RA][0] as u32;
        };
        fake_mod_obj_update s11 OVERRIDE_00356198 f_00356198__generated |c| {
            c.g[V0][0] = 0;
            c.pc = c.g[RA][0] as u32;
        };
        fake_multi_particle_dtor s11 OVERRIDE_00357FA0 f_00357fa0__generated |c| {
            let manager = c.bus.read32(CFG + CFG_DTOR_MAN);
            let call = c.bus.read32(CFG + CFG_DTOR_N) + 1;
            if manager != 0 {
                c.bus.write32(CFG + CFG_DTOR_N, call);
                let slots = c.read_object::<MultiParticleMan, _>(manager, |m| m.slots);
                crate::difftest::put_words(c, DTOR_JOURNAL + 0x10 * (call - 1), &slots);
            }
            c.g[V0][0] = 0;
            c.pc = if call == c.bus.read32(CFG + CFG_DTOR_UNWIND) {
                0xdead_0000
            } else {
                c.g[RA][0] as u32
            };
        };
        fake_multi_particle_ctor s11 OVERRIDE_00357DD8 f_00357dd8__generated |c| {
            c.g[V0][0] = c.bus.read64(CFG + CFG_CTOR_RET);
            c.pc = c.g[RA][0] as u32;
        };
        fake_remove_section s11 OVERRIDE_00358140 f_00358140__generated |c| {
            c.g[V0][0] = 0;
            c.pc = c.g[RA][0] as u32;
        };
        fake_mem_man_alloc s10 OVERRIDE_00317D70 f_00317d70__generated |c| {
            c.g[V0][0] = c.bus.read64(CFG + CFG_ALLOC_RET);
            c.pc = c.g[RA][0] as u32;
        };
        fake_builtin_delete s10 OVERRIDE_00317E50 f_00317e50__generated |c| {
            c.g[V0][0] = 0;
            c.pc = c.g[RA][0] as u32;
        };
        fake_mem_free s10 OVERRIDE_00317E98 f_00317e98__generated |c| {
            c.g[V0][0] = 0;
            c.pc = c.g[RA][0] as u32;
        };
        fake_mem_copy s14 OVERRIDE_003E6574 f_003e6574__generated |c| {
            c.g[V0][0] = 0;
            c.pc = c.g[RA][0] as u32;
        };
        fake_desc_read s12 OVERRIDE_00370AF8 f_00370af8__generated |c| {
            c.g[V0][0] = 0;
            c.pc = c.g[RA][0] as u32;
        };
        fake_create_emitter s11 OVERRIDE_00358020 f_00358020__generated |c| {
            let this = c.g[A0][0] as u32;
            let items = c.bus.read32(CFG + CFG_EMITTER_ITEMS);
            let desc = c.bus.read32(CFG + CFG_EMITTER_DESC);
            if items != 0 {
                // A live particle changes alone, else its block does.
                let seen = c.with_view::<MultiParticle, _>(this, |p| {
                    (p.items, p.desc) = (items, desc);
                    [p.capacity, p.count as u32, p.data]
                });
                crate::difftest::put_words(c, EMITTER_JOURNAL, &seen);
            }
            c.g[V0][0] = 0;
            c.pc = c.g[RA][0] as u32;
        };
        fake_world_get_rider s09 OVERRIDE_002D1B08 f_002d1b08__generated |c| {
            c.g[V0][0] = c.bus.read64(CFG + CFG_WORLD_GET);
            c.pc = c.g[RA][0] as u32;
        };
        fake_world_get_rider_position s09 OVERRIDE_002D1B58 f_002d1b58__generated |c| {
            callee_writes(c, CFG_MUT_RIDER);
            c.g[V0][0] = c.bus.read64(CFG + CFG_RIDER_POS);
            c.pc = c.g[RA][0] as u32;
        };
        fake_world_get_seconds_per_tick s09 OVERRIDE_002D1C70 f_002d1c70__generated |c| {
            callee_writes(c, CFG_MUT_TICK);
            c.f[0] = c.bus.read32(CFG + CFG_TICK_F0);
            c.g[V0][0] = 0;
            c.pc = c.g[RA][0] as u32;
        };
        fake_world_get_avalanche_matrix s09 OVERRIDE_002D1CF0 f_002d1cf0__generated |c| {
            c.g[V0][0] = 0;
            c.pc = c.g[RA][0] as u32;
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

    // --- Object_ctor_2 (0x356e60). -------------------------------------------------------------
    // Straight line: base constructor receives all four incoming whole lanes, then the vtable is
    // stored at self+0xc; whole self is returned.

    pair_u64!(
        old_object_ctor_2,
        new_object_ctor_2,
        ssx3_ee::s11::f_00356e60__generated,
        a_object_ctor_2
    );

    #[test]
    fn object_ctor_2_boundary() {
        fakes::boundary(old_object_ctor_2, new_object_ctor_2, 32, &|c, seed| {
            let mut r = prepare(c, seed, 0x00356e60);
            let this = FIX + 0x1000;
            fill(c, &mut r, this, 0x40 / 4);
            c.g[A0][0] = ptr_hi(this, high_bits(&mut r, seed));
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- PositionModifier_ctor (0x356eb8). -----------------------------------------------------
    // Leaf. Branches: none; source quad may alias the object (read after the vtable store); all
    // four identity quads are loaded before stored; returns whole self.

    pair_u64!(
        old_position_modifier_ctor,
        new_position_modifier_ctor,
        ssx3_ee::s11::f_00356eb8__generated,
        a_position_modifier_ctor
    );

    #[test]
    fn position_modifier_ctor_boundary() {
        fakes::boundary_mapped(
            old_position_modifier_ctor,
            new_position_modifier_ctor,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x00356eb8);
                let this = FIX + 0x1000;
                let pos_base = FIX + 0x3000;
                fill(c, &mut r, this, 0x100 / 4);
                fill(c, &mut r, pos_base, 0x40 / 4);
                fill(c, &mut r, IDENTITY_MATRIX, 0x40 / 4);
                let pos = match seed % 4 {
                    0 => this,
                    1 => this + 0x30,
                    2 => this + 0x70,
                    _ => pos_base,
                };
                c.g[A0][0] = ptr_hi(this, high_bits(&mut r, seed));
                c.g[A1][0] = ptr_hi(pos, high_bits(&mut r, seed / 2));
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
                if pos == pos_base && r.next_u32() % 2 == 0 {
                    adopt_stale::<PositionModifier>(c, this);
                }
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- PositionModifier_UpdateTransform (0x356ff0). -------------------------------------------
    // Leaf. Copies the quad at self+0x30 to self+0x80 and clears self+0x44.

    pair_void!(
        old_position_modifier_update_transform,
        new_position_modifier_update_transform,
        ssx3_ee::s11::f_00356ff0__generated,
        a_position_modifier_update_transform
    );

    #[test]
    fn position_modifier_update_transform_boundary() {
        fakes::boundary_mapped(
            old_position_modifier_update_transform,
            new_position_modifier_update_transform,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x00356ff0);
                let this = FIX + 0x1000;
                fill(c, &mut r, this, 0x100 / 4);
                c.g[A0][0] = ptr_hi(this, high_bits(&mut r, seed));
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
                maybe_stale::<PositionModifier>(c, &mut r, this);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- ParentModifier_ctor (0x357038). -------------------------------------------------------
    // Straight line: base call lanes (self, pos, a2, pos), then stores a1 at +0xa0, a2 at +0x90
    // and the parent vtable; returns whole self.

    pair_u64!(
        old_parent_modifier_ctor,
        new_parent_modifier_ctor,
        ssx3_ee::s11::f_00357038__generated,
        a_parent_modifier_ctor
    );

    #[test]
    fn parent_modifier_ctor_boundary() {
        fakes::boundary(
            old_parent_modifier_ctor,
            new_parent_modifier_ctor,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x00357038);
                let this = FIX + 0x1000;
                let pos = FIX + 0x3000;
                fill(c, &mut r, this, 0x100 / 4);
                c.g[A0][0] = ptr_hi(this, high_bits(&mut r, seed));
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = ptr_hi(pos, high_bits(&mut r, seed / 2));
                maybe_stale::<ParentPart>(c, &mut r, ParentPart::of(this));
            },
        );
    }

    // --- ParentModifier_ctor_2 (0x357090). -----------------------------------------------------
    // Branches: stream vt reload after the slot-2 write may switch vt1 -> vt2; slot-3 getter may
    // return zero or nonzero (stored low word at +0xa0); returns whole self.

    pair_u64!(
        old_parent_modifier_ctor_2,
        new_parent_modifier_ctor_2,
        ssx3_ee::s11::f_00357090__generated,
        a_parent_modifier_ctor_2
    );

    #[test]
    fn parent_modifier_ctor_2_boundary() {
        fakes::boundary(
            old_parent_modifier_ctor_2,
            new_parent_modifier_ctor_2,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x00357090);
                let this = FIX + 0x1000;
                let stream = FIX + 0x6000;
                let vt1 = FIX + 0x6100;
                let vt2 = FIX + 0x6200;
                fill(c, &mut r, this, 0x100 / 4);
                fill(c, &mut r, stream, 0x40 / 4);
                fill(c, &mut r, vt1, 0x40 / 4);
                fill(c, &mut r, vt2, 0x40 / 4);
                put32(c, stream, vt1);
                set_slot(
                    c,
                    vt1,
                    STREAM_READ_SLOT,
                    delta_i16(seed, &mut r),
                    STREAM_FILLS,
                );
                set_slot(
                    c,
                    vt1,
                    STREAM_PTR_SLOT,
                    delta_i16(seed + 1, &mut r),
                    STREAM_GIVES_OWNER,
                );
                set_slot(
                    c,
                    vt2,
                    STREAM_READ_SLOT,
                    delta_i16(seed + 2, &mut r),
                    STREAM_FILLS,
                );
                set_slot(
                    c,
                    vt2,
                    STREAM_PTR_SLOT,
                    delta_i16(seed + 3, &mut r),
                    STREAM_GIVES_OWNER,
                );
                if seed % 2 == 0 {
                    put32(c, CFG + CFG_MUT_STREAM, stream);
                    put32(c, CFG + CFG_MUT_VT, vt2);
                }
                if seed % 3 == 0 {
                    put32(c, CFG + CFG_MISS_ZERO, 1);
                }
                c.g[A0][0] = ptr_hi(this, high_bits(&mut r, seed));
                c.g[A1][0] = ptr_hi(stream, high_bits(&mut r, seed / 2));
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
                maybe_stale::<PositionModifier>(c, &mut r, this);
                maybe_stale::<ParentPart>(c, &mut r, ParentPart::of(this));
            },
        );
    }

    // --- ParentModifier_v22 (0x357210). --------------------------------------------------------
    // Branches: no parent (+0xa0 null), parent without owner (+0xc null), full attach path with
    // temporary obj+0x5c store and restore (the virtual call also mutates obj+0x5c).

    pair_void!(
        old_parent_modifier_v22,
        new_parent_modifier_v22,
        ssx3_ee::s11::f_00357210__generated,
        a_parent_modifier_v22
    );

    #[test]
    fn parent_modifier_v22_boundary() {
        fakes::boundary(
            old_parent_modifier_v22,
            new_parent_modifier_v22,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x00357210);
                let this = FIX + 0x1000;
                let obj = FIX + 0x2000;
                let parent = FIX + 0x3000;
                let owner = FIX + 0x4000;
                let vt = FIX + 0x4100;
                fill(c, &mut r, this, 0x100 / 4);
                fill(c, &mut r, obj, 0x80 / 4);
                fill(c, &mut r, parent, 0x40 / 4);
                fill(c, &mut r, owner, 0x40 / 4);
                fill(c, &mut r, vt, 0x180 / 4);
                let kind = seed % 4;
                put32(
                    c,
                    this + PARENTMOD_INSTANCE,
                    if kind == 0 { 0 } else { parent },
                );
                put32(c, parent + OBJ_VTABLE, if kind == 1 { 0 } else { owner });
                put32(c, owner + OBJ_VTABLE, vt);
                put32(c, this + PARENTMOD_NODE, r.next_u32());
                set_slot(c, vt, PARENT_ATTACH_SLOT, delta_i16(seed, &mut r), FAKE);
                if seed % 3 == 0 {
                    put32(c, CFG + CFG_MUT_ADDR, obj + OBJ_FIELD_5C);
                    put32(c, CFG + CFG_MUT_VAL, r.next_u32());
                }
                c.g[A0][0] = ptr_hi(this, high_bits(&mut r, seed));
                c.g[A1][0] = ptr_hi(obj, high_bits(&mut r, seed / 2));
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
                maybe_stale::<ParentPart>(c, &mut r, ParentPart::of(this));
            },
        );
    }

    // --- ParentModifier_Save (0x357278). -------------------------------------------------------
    // Straight line: base save with all four lanes, then stream slot-1 write of self+0x90 and
    // slot-5 write of *(self+0xa0); vt re-read between writes (vt1 -> vt2).

    pair_void!(
        old_parent_modifier_save,
        new_parent_modifier_save,
        ssx3_ee::s11::f_00357278__generated,
        a_parent_modifier_save
    );

    #[test]
    fn parent_modifier_save_boundary() {
        fakes::boundary(
            old_parent_modifier_save,
            new_parent_modifier_save,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x00357278);
                let this = FIX + 0x1000;
                let stream = FIX + 0x6000;
                let vt1 = FIX + 0x6100;
                let vt2 = FIX + 0x6200;
                fill(c, &mut r, this, 0x100 / 4);
                put32(c, this + PARENTMOD_INSTANCE, owner_of(seed));
                fill(c, &mut r, stream, 0x40 / 4);
                fill(c, &mut r, vt1, 0x40 / 4);
                fill(c, &mut r, vt2, 0x40 / 4);
                put32(c, stream, vt1);
                set_slot(
                    c,
                    vt1,
                    STREAM_WRITE_SLOT,
                    delta_i16(seed, &mut r),
                    STREAM_TAKES,
                );
                set_slot(
                    c,
                    vt1,
                    STREAM_OBJ_SLOT,
                    delta_i16(seed + 1, &mut r),
                    STREAM_TAKES_OWNER,
                );
                set_slot(
                    c,
                    vt2,
                    STREAM_WRITE_SLOT,
                    delta_i16(seed + 2, &mut r),
                    STREAM_TAKES,
                );
                set_slot(
                    c,
                    vt2,
                    STREAM_OBJ_SLOT,
                    delta_i16(seed + 3, &mut r),
                    STREAM_TAKES_OWNER,
                );
                if seed % 2 == 0 {
                    put32(c, CFG + CFG_MUT_STREAM, stream);
                    put32(c, CFG + CFG_MUT_VT, vt2);
                }
                c.g[A0][0] = ptr_hi(this, high_bits(&mut r, seed));
                c.g[A1][0] = ptr_hi(stream, high_bits(&mut r, seed / 2));
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
                maybe_stale::<PositionModifier>(c, &mut r, this);
                maybe_stale::<ParentPart>(c, &mut r, ParentPart::of(this));
                // The typed box (the base save streams it through a window): half the seeds.
                if seed % 2 == 1 {
                    adopt_stale::<BoundBox>(c, this + MODIFIER_BOX_AT);
                }
            },
        );
    }

    // --- MagnetModifier_ctor (0x3572e0). -------------------------------------------------------
    // Leaf. Speed is the second float times the gp-0x2a84 float (PS2 mul.s); matrix copy fills
    // +0x60..+0x9f and its last row (now at +0x90) is copied to +0x10; returns whole self.

    pair_u64!(
        old_magnet_modifier_ctor,
        new_magnet_modifier_ctor,
        ssx3_ee::s11::f_003572e0__generated,
        a_magnet_modifier_ctor
    );

    #[test]
    fn magnet_modifier_ctor_boundary() {
        fakes::boundary_mapped(
            old_magnet_modifier_ctor,
            new_magnet_modifier_ctor,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003572e0);
                let this = FIX + 0x1000;
                let mat = FIX + 0x4000;
                fill(c, &mut r, this, 0x100 / 4);
                fill(c, &mut r, mat, 0x40 / 4);
                c.bus.write32(
                    GAME_GP.wrapping_sub(GP_MAGNET_SCALE),
                    if seed % 3 == 0 {
                        r.edge_f32()
                    } else {
                        0x41b0_f000
                    },
                );
                c.f[12] = if seed % 4 == 0 {
                    r.edge_f32()
                } else {
                    1.5f32.to_bits()
                };
                c.f[13] = if seed % 4 == 1 {
                    r.edge_f32()
                } else {
                    2.25f32.to_bits()
                };
                c.g[A0][0] = ptr_hi(this, high_bits(&mut r, seed));
                c.g[A1][0] = ptr_hi(FIX + 0x2000, high_bits(&mut r, seed / 2));
                c.g[A2][0] = ptr_hi(mat, high_bits(&mut r, seed + 1));
                c.g[A3][0] = full64(&mut r);
                maybe_stale::<MagnetModifier>(c, &mut r, this);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- MagnetModifier_ctor_2 (0x357358). -----------------------------------------------------
    // Three stream reads through the stream vtable (slot 3 getter, slot 2 0x50, slot 2 0x40);
    // vt reloads before each call, tested with vt1 -> vt2 -> vt3 mutations; getter zero/nonzero;
    // returns whole self.

    pair_u64!(
        old_magnet_modifier_ctor_2,
        new_magnet_modifier_ctor_2,
        ssx3_ee::s11::f_00357358__generated,
        a_magnet_modifier_ctor_2
    );

    #[test]
    fn magnet_modifier_ctor_2_boundary() {
        fakes::boundary(
            old_magnet_modifier_ctor_2,
            new_magnet_modifier_ctor_2,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x00357358);
                let this = FIX + 0x1000;
                let stream = FIX + 0x6000;
                let vt1 = FIX + 0x6100;
                let vt2 = FIX + 0x6200;
                let vt3 = FIX + 0x6300;
                fill(c, &mut r, this, 0x100 / 4);
                fill(c, &mut r, stream, 0x40 / 4);
                for vt in [vt1, vt2, vt3] {
                    fill(c, &mut r, vt, 0x40 / 4);
                }
                put32(c, stream, vt1);
                for (i, vt) in [vt1, vt2, vt3].into_iter().enumerate() {
                    set_slot(
                        c,
                        vt,
                        STREAM_PTR_SLOT,
                        delta_i16(seed + i as u32, &mut r),
                        STREAM_GIVES_OWNER,
                    );
                    set_slot(
                        c,
                        vt,
                        STREAM_READ_SLOT,
                        delta_i16(seed + 4 + i as u32, &mut r),
                        STREAM_FILLS,
                    );
                }
                match seed % 3 {
                    0 => {}
                    1 => {
                        put32(c, CFG + CFG_MUT_STREAM, stream);
                        put32(c, CFG + CFG_MUT_VT, vt2);
                    }
                    _ => {
                        put32(c, CFG + CFG_MUT_STREAM, stream);
                        put32(c, CFG + CFG_MUT_VT, vt2);
                        put32(c, CFG + CFG_MUT2_STREAM, stream);
                        put32(c, CFG + CFG_MUT2_VT, vt3);
                    }
                }
                if seed % 4 == 0 {
                    put32(c, CFG + CFG_MISS_ZERO, 1);
                }
                c.g[A0][0] = ptr_hi(this, high_bits(&mut r, seed));
                c.g[A1][0] = ptr_hi(stream, high_bits(&mut r, seed / 2));
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
                maybe_stale::<MagnetModifier>(c, &mut r, this);
            },
        );
    }

    // --- MagnetModifier_Update (0x3573f8). -----------------------------------------------------
    // Branches: negative target (early exit, leftover v0 = target word); len(d) < 50 (arrived);
    // len >= 50 with step length <= len (pos += step) and step length > len (clamp to d, arrived);
    // edge floats in the tick/rider pull. Returns old leftover v0.

    pair_u64!(
        old_magnet_modifier_update,
        new_magnet_modifier_update,
        ssx3_ee::s11::f_003573f8__generated,
        a_magnet_modifier_update
    );

    #[test]
    fn magnet_modifier_update_boundary() {
        fakes::boundary(
            old_magnet_modifier_update,
            new_magnet_modifier_update,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003573f8);
                let this = FIX + 0x1000;
                let tgt = FIX + 0x5000;
                fill(c, &mut r, this, 0x100 / 4);
                fill(c, &mut r, tgt, 0x10 / 4);
                let mode = seed % 8;
                let target = match mode {
                    0 => 0xffff_ffffu32,
                    1 => 0x8000_0000u32,
                    _ => 1 + (seed % 5) as u32,
                };
                put32(c, this + MAGNET_TARGET, target);
                let tick = if mode >= 5 {
                    r.edge_f32()
                } else {
                    1.0f32.to_bits()
                };
                put32(c, CFG + CFG_TICK_F0, tick);
                put64(c, CFG + CFG_RIDER_POS, ptr_hi(tgt, high_bits(&mut r, seed)));
                match mode {
                    2 => {
                        for i in 0..4 {
                            put32(c, this + MAGNET_POS + 4 * i, 0);
                            put32(c, tgt + 4 * i, 0);
                        }
                        put32(c, this + MAGNET_POS, 0.0f32.to_bits());
                        put32(c, tgt, 3.0f32.to_bits());
                        put32(c, this + MAGNET_SPEED, 1.0f32.to_bits());
                        put32(c, this + MAGNET_TIME, 1.0f32.to_bits());
                    }
                    3 => {
                        for i in 0..4 {
                            put32(c, this + MAGNET_POS + 4 * i, 0);
                            put32(c, tgt + 4 * i, 0);
                        }
                        put32(c, this + MAGNET_POS, 0.0f32.to_bits());
                        put32(c, tgt, 100.0f32.to_bits());
                        put32(c, this + MAGNET_SPEED, 100.0f32.to_bits());
                        put32(c, this + MAGNET_TIME, 2.0f32.to_bits());
                    }
                    4 => {
                        for i in 0..4 {
                            put32(c, this + MAGNET_POS + 4 * i, 0);
                            put32(c, tgt + 4 * i, 0);
                        }
                        put32(c, this + MAGNET_POS, 0.0f32.to_bits());
                        put32(c, tgt, 100.0f32.to_bits());
                        put32(c, this + MAGNET_SPEED, 1.0f32.to_bits());
                        put32(c, this + MAGNET_TIME, 1.0f32.to_bits());
                    }
                    5..=7 => {
                        for i in 0..4 {
                            put32(c, this + MAGNET_POS + 4 * i, r.edge_f32());
                            put32(c, tgt + 4 * i, r.edge_f32());
                        }
                        put32(c, this + MAGNET_SPEED, r.edge_f32());
                        put32(c, this + MAGNET_TIME, r.edge_f32());
                    }
                    _ => {}
                }
                // A callee that changes the target, the speed or the place: read after the call.
                let (entry, field, word) = match seed / 8 % 4 {
                    1 => (CFG_MUT_TICK, MAGNET_TARGET, 9),
                    2 => (CFG_MUT_RIDER, MAGNET_SPEED, 0.25f32.to_bits()),
                    3 => (CFG_MUT_RIDER, MAGNET_POS + 4, 2.0f32.to_bits()),
                    _ => (CFG_MUT_RIDER, 0, 0),
                };
                // The rider's position in an object that is live, of whatever type.
                if r.next_u32() % 2 == 0 {
                    adopt_stale::<PositionModifier>(c, tgt - 0x30);
                }
                if field != 0 {
                    put32(c, CFG + entry, this + field);
                    put32(c, CFG + entry + 4, word);
                }
                c.f[12] = r.edge_f32();
                c.f[13] = r.edge_f32();
                c.g[A0][0] = ptr_hi(this, high_bits(&mut r, seed));
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
                maybe_stale::<MagnetModifier>(c, &mut r, this);
            },
        );
    }

    /// The step scales by 60 over the rate, which the generated body cannot check (it knows 60 Hz
    /// only): half as far in a tick at 120 Hz. Magnet and rider are live over other words.
    #[test]
    fn magnet_modifier_update_follows_the_rate() {
        let run = |hz: u32| {
            let mut c = crate::difftest::fresh();
            prepare(&mut c, 0, 0x003573f8);
            let rider = FIX + 0x5000;
            adopt_stale::<Rider>(&mut c, rider);
            c.object::<Rider>(rider).position = [70.0, 100.0, 30.0, 40.0];
            let m = c.object::<MagnetModifier>(MODIFIER);
            m.position = [10.0, 20.0, 30.0, 40.0];
            (m.radius, m.speed, m.time) = (7.0, 50.0, 1.0);
            // 0: the first human player.
            (m.target, m.arrived, m.changed, m.instance) = (0, 0, 0, 8);
            for off in (0..MagnetModifier::SIZE).step_by(4) {
                c.bus.set_ram_u32(MODIFIER + off, 0x5eed_0000 | off);
            }
            put32(&mut c, CFG + CFG_TICK_F0, 1.0f32.to_bits());
            put64(&mut c, CFG + CFG_RIDER_POS, (rider + RIDER_POSITION) as u64);
            ssx3_game_base::tick::set_for_test(&mut c, hz);
            magnet_modifier_update(&mut c, sx(MODIFIER)).unwrap();
            assert_eq!(
                c.bus.ram_u32(MODIFIER + MAGNET_POS),
                0x5eed_0010,
                "the block is not written"
            );
            let m = c
                .live_object::<MagnetModifier>(MODIFIER)
                .expect("still live");
            assert_eq!((m.radius, m.speed, m.time), (7.0, 50.0, 2.0));
            assert_eq!(
                (m.target, m.arrived, m.changed, m.instance),
                (0, 0, 1, 8),
                "moved, not arrived"
            );
            m.position
        };
        assert_eq!(run(60), [70.0, 100.0, 30.0, 40.0]);
        assert_eq!(run(120), [40.0, 60.0, 30.0, 40.0]);
    }

    /// A magnet that waits for a rider is live after its update, so that the questions asked of it
    /// every frame do not load the whole block each time.
    #[test]
    fn a_waiting_magnet_is_taken_up() {
        let mut c = crate::difftest::fresh();
        prepare(&mut c, 0, 0x003573f8);
        put32(&mut c, MODIFIER + MAGNET_TARGET, u32::MAX);
        let waits = magnet_modifier_update(&mut c, sx(MODIFIER)).unwrap();
        assert_eq!(waits, u64::MAX);
        assert!(c.live_object::<MagnetModifier>(MODIFIER).is_some());
    }

    /// Allocations that failed (the game goes on with a null modifier): the words land where the
    /// old bodies put them, and no constructor makes an object there.
    #[test]
    fn a_null_modifier_is_not_adopted() {
        let none_live = |c: &mut Cpu, by: &str| {
            assert!(
                c.live_object::<PositionModifier>(0).is_none()
                    && c.live_object::<ParentPart>(ParentPart::of(0)).is_none()
                    && c.live_object::<MagnetModifier>(0).is_none()
                    && c.live_object::<AvaSplineModifier>(0).is_none(),
                "adopted by the {by}"
            );
        };
        let mut c = crate::difftest::fresh();
        prepare(&mut c, 0, 0x00356eb8);
        let (source, stream, vt) = (FIX + 0x3000, FIX + 0x6000, FIX + 0x6100);
        put32(&mut c, stream, vt);
        for off in [STREAM_READ_SLOT, STREAM_PTR_SLOT] {
            set_slot(&mut c, vt, off, 0, FAKE);
        }
        let (source, stream) = (source as u64, stream as u64);
        position_modifier_ctor(&mut c, 0, source);
        assert_eq!(c.bus.read32(0x44), 1);
        none_live(&mut c, "position constructor");
        parent_modifier_ctor(&mut c, 0, 5, 6, source).unwrap();
        assert_eq!((c.bus.read32(0xa0), c.bus.read32(0x90)), (5, 6));
        none_live(&mut c, "parent constructor");
        parent_modifier_ctor_2(&mut c, 0, stream, 0, 0).unwrap();
        none_live(&mut c, "parent stream constructor");
        magnet_modifier_ctor(&mut c, 0, 7, source, FpuF32::ONE, FpuF32::ONE);
        assert_eq!((c.bus.read32(0xa0), c.bus.read32(0x44)), (7, u32::MAX));
        none_live(&mut c, "magnet constructor");
        let (rider, rider_vt) = (FIX + 0x2000, FIX + 0x2100);
        put32(&mut c, rider, rider_vt);
        set_slot(&mut c, rider_vt, RIDER_CHECK_SLOT, 0, FAKE);
        put32(&mut c, CFG + CFG_WORLD_GET, rider);
        assert_eq!(magnet_modifier_v09(&mut c, 0, 9).unwrap(), 0);
        assert_eq!(c.bus.read32(0x44), 9);
        none_live(&mut c, "rider check");
        magnet_modifier_ctor_2(&mut c, 0, stream).unwrap();
        none_live(&mut c, "magnet stream constructor");
        ava_spline_modifier_ctor(&mut c, 0, source);
        assert_eq!(c.bus.read32(0x80), source as u32);
        none_live(&mut c, "avalanche constructor");
    }

    // --- MagnetModifier_UpdateTransform (0x357528). ---------------------------------------------
    // Leaf. Copies the quad at self+0x10 to self+0x90 and clears self+0x50.

    pair_void!(
        old_magnet_modifier_update_transform,
        new_magnet_modifier_update_transform,
        ssx3_ee::s11::f_00357528__generated,
        a_magnet_modifier_update_transform
    );

    #[test]
    fn magnet_modifier_update_transform_boundary() {
        fakes::boundary_mapped(
            old_magnet_modifier_update_transform,
            new_magnet_modifier_update_transform,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x00357528);
                let this = FIX + 0x1000;
                fill(c, &mut r, this, 0x100 / 4);
                c.g[A0][0] = ptr_hi(this, high_bits(&mut r, seed));
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
                maybe_stale::<MagnetModifier>(c, &mut r, this);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- MagnetModifier_v09 (0x357660). --------------------------------------------------------
    // Branches: cached id equal (whole 64-bit, returns +0x54 sign-extended), cached id different
    // (0), unset (-1) with rider lookup + validity slot zero/nonzero (id stored low word), and
    // high-bit differences in the id comparison.

    pair_u64!(
        old_magnet_modifier_v09,
        new_magnet_modifier_v09,
        ssx3_ee::s11::f_00357660__generated,
        a_magnet_modifier_v09
    );

    #[test]
    fn magnet_modifier_v09_boundary() {
        fakes::boundary(
            old_magnet_modifier_v09,
            new_magnet_modifier_v09,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x00357660);
                let this = FIX + 0x1000;
                let obj = FIX + 0x2000;
                let vt = FIX + 0x2100;
                fill(c, &mut r, this, 0x100 / 4);
                fill(c, &mut r, obj, 0x40 / 4);
                fill(c, &mut r, vt, 0x60 / 4);
                put32(c, obj, vt);
                set_slot(c, vt, RIDER_CHECK_SLOT, delta_i16(seed, &mut r), FAKE);
                put32(c, CFG + CFG_WORLD_GET, obj);
                let id = match seed % 6 {
                    0 => 0x0000_0000_0000_0010u64,
                    1 => 0x0000_0001_0000_0010u64,
                    2 => 0xffff_ffff_0000_0010u64,
                    3 => 0x8000_0002_0000_0007u64,
                    4 => 0x0000_0000_0000_0020u64,
                    _ => full64(&mut r),
                };
                let cur = match seed % 4 {
                    0 => 0xffff_ffffu32,
                    1 => 0x0000_0010u32,
                    2 => 0x0000_0020u32,
                    _ => 0xffff_ffffu32,
                };
                // The first human player is rider 0: asked before and after the arrival.
                let (id, cur, arrived) = match seed % 8 {
                    5 => (0, 0, seed / 8 % 2),
                    _ => (id, cur, 0x8000_0005),
                };
                put32(c, this + MAGNET_TARGET, cur);
                put32(c, this + MAGNET_ARRIVED, arrived);
                if seed % 5 == 0 {
                    put32(c, CFG + CFG_MISS_ZERO, 1);
                }
                c.g[A0][0] = ptr_hi(this, high_bits(&mut r, seed));
                c.g[A1][0] = id;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
                maybe_stale::<MagnetModifier>(c, &mut r, this);
            },
        );
    }

    // --- MagnetModifier_Save (0x3576d0). -------------------------------------------------------
    // Three stream calls: slot 5 owner write, slot 1 write 0x50, slot 1 write 0x40; the stream
    // vtable is re-read before each call (mutations vt1 -> vt2 -> vt3).

    pair_void!(
        old_magnet_modifier_save,
        new_magnet_modifier_save,
        ssx3_ee::s11::f_003576d0__generated,
        a_magnet_modifier_save
    );

    #[test]
    fn magnet_modifier_save_boundary() {
        fakes::boundary(
            old_magnet_modifier_save,
            new_magnet_modifier_save,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003576d0);
                let this = FIX + 0x1000;
                let stream = FIX + 0x6000;
                let vt1 = FIX + 0x6100;
                let vt2 = FIX + 0x6200;
                let vt3 = FIX + 0x6300;
                fill(c, &mut r, this, 0x100 / 4);
                put32(c, this + MAGNET_INSTANCE, owner_of(seed));
                fill(c, &mut r, stream, 0x40 / 4);
                for vt in [vt1, vt2, vt3] {
                    fill(c, &mut r, vt, 0x40 / 4);
                }
                put32(c, stream, vt1);
                for (i, vt) in [vt1, vt2, vt3].into_iter().enumerate() {
                    set_slot(
                        c,
                        vt,
                        STREAM_OBJ_SLOT,
                        delta_i16(seed + i as u32, &mut r),
                        STREAM_TAKES_OWNER,
                    );
                    set_slot(
                        c,
                        vt,
                        STREAM_WRITE_SLOT,
                        delta_i16(seed + 4 + i as u32, &mut r),
                        STREAM_TAKES,
                    );
                }
                match seed % 3 {
                    0 => {}
                    1 => {
                        put32(c, CFG + CFG_MUT_STREAM, stream);
                        put32(c, CFG + CFG_MUT_VT, vt2);
                    }
                    _ => {
                        put32(c, CFG + CFG_MUT_STREAM, stream);
                        put32(c, CFG + CFG_MUT_VT, vt2);
                        put32(c, CFG + CFG_MUT2_STREAM, stream);
                        put32(c, CFG + CFG_MUT2_VT, vt3);
                    }
                }
                c.g[A0][0] = ptr_hi(this, high_bits(&mut r, seed));
                c.g[A1][0] = ptr_hi(stream, high_bits(&mut r, seed / 2));
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
                maybe_stale::<MagnetModifier>(c, &mut r, this);
                // The typed box (streamed through a window): adopted on half the seeds.
                if seed % 2 == 1 {
                    adopt_stale::<BoundBox>(c, this + MAGNET_BOX_AT);
                }
            },
        );
    }

    // --- AvaSplineModifier_ctor (0x357750). ----------------------------------------------------
    // Leaf. Copies four quads from src+0x10 to self+0x40 (loads all before stores; src may alias
    // self overlapping the destination); returns whole self.

    pair_u64!(
        old_ava_spline_modifier_ctor,
        new_ava_spline_modifier_ctor,
        ssx3_ee::s11::f_00357750__generated,
        a_ava_spline_modifier_ctor
    );

    #[test]
    fn ava_spline_modifier_ctor_boundary() {
        fakes::boundary_mapped(
            old_ava_spline_modifier_ctor,
            new_ava_spline_modifier_ctor,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x00357750);
                let this = FIX + 0x1000;
                let src_base = FIX + 0x5000;
                fill(c, &mut r, this, 0x100 / 4);
                fill(c, &mut r, src_base, 0x60 / 4);
                let src = match seed % 4 {
                    0 => this,
                    1 => this + 0x20,
                    2 => this + 0x30,
                    _ => src_base,
                };
                c.g[A0][0] = ptr_hi(this, high_bits(&mut r, seed));
                c.g[A1][0] = ptr_hi(src, high_bits(&mut r, seed / 2));
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
                if src == src_base && r.next_u32() % 2 == 0 {
                    adopt_stale::<AvaSplineModifier>(c, this);
                }
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- AvaSplineModifier_Update (0x357820). --------------------------------------------------
    // Straight line: World_GetAvalancheMatrix(*(self+0x80), self+0x40) with incoming a2/a3.

    pair_void!(
        old_ava_spline_modifier_update,
        new_ava_spline_modifier_update,
        ssx3_ee::s11::f_00357820__generated,
        a_ava_spline_modifier_update
    );

    #[test]
    fn ava_spline_modifier_update_boundary() {
        fakes::boundary(
            old_ava_spline_modifier_update,
            new_ava_spline_modifier_update,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x00357820);
                let this = FIX + 0x1000;
                fill(c, &mut r, this, 0x100 / 4);
                put32(
                    c,
                    this + AVA_INSTANCE,
                    0x8000_3000u32.wrapping_add((seed % 4) * 0x100),
                );
                c.g[A0][0] = ptr_hi(this, high_bits(&mut r, seed));
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
                maybe_stale::<AvaSplineModifier>(c, &mut r, this);
            },
        );
    }

    // --- AvaSplineModifier_Save (0x357848). ----------------------------------------------------
    // Two stream calls: slot 5 writes *(self+0x80), then reload vt and slot 1 writes 0x30 bytes
    // from self+0x10; mutations vt1 -> vt2 -> vt3.

    pair_void!(
        old_ava_spline_modifier_save,
        new_ava_spline_modifier_save,
        ssx3_ee::s11::f_00357848__generated,
        a_ava_spline_modifier_save
    );

    #[test]
    fn ava_spline_modifier_save_boundary() {
        fakes::boundary(
            old_ava_spline_modifier_save,
            new_ava_spline_modifier_save,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x00357848);
                let this = FIX + 0x1000;
                let stream = FIX + 0x6000;
                let vt1 = FIX + 0x6100;
                let vt2 = FIX + 0x6200;
                let vt3 = FIX + 0x6300;
                fill(c, &mut r, this, 0x100 / 4);
                put32(c, this + AVA_INSTANCE, owner_of(seed));
                fill(c, &mut r, stream, 0x40 / 4);
                for vt in [vt1, vt2, vt3] {
                    fill(c, &mut r, vt, 0x40 / 4);
                }
                put32(c, stream, vt1);
                for (i, vt) in [vt1, vt2, vt3].into_iter().enumerate() {
                    set_slot(
                        c,
                        vt,
                        STREAM_OBJ_SLOT,
                        delta_i16(seed + i as u32, &mut r),
                        STREAM_TAKES_OWNER,
                    );
                    set_slot(
                        c,
                        vt,
                        STREAM_WRITE_SLOT,
                        delta_i16(seed + 4 + i as u32, &mut r),
                        STREAM_TAKES,
                    );
                }
                if seed % 3 != 0 {
                    put32(c, CFG + CFG_MUT_STREAM, stream);
                    put32(c, CFG + CFG_MUT_VT, vt2);
                }
                if seed % 3 == 2 {
                    put32(c, CFG + CFG_MUT2_STREAM, stream);
                    put32(c, CFG + CFG_MUT2_VT, vt3);
                }
                c.g[A0][0] = ptr_hi(this, high_bits(&mut r, seed));
                c.g[A1][0] = ptr_hi(stream, high_bits(&mut r, seed / 2));
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
                maybe_stale::<AvaSplineModifier>(c, &mut r, this);
                // The typed box (streamed through a window): adopted on half the seeds.
                if seed % 2 == 1 {
                    adopt_stale::<BoundBox>(c, this + MODIFIER_BOX_AT);
                }
            },
        );
    }

    // --- Particle_ctor (0x357918). -------------------------------------------------------------
    // Straight line: base constructor gets all four incoming lanes, then the particle vtable is
    // stored at self+0xc; whole self is returned.

    pair_u64!(
        old_particle_ctor,
        new_particle_ctor,
        ssx3_ee::s11::f_00357918__generated,
        a_particle_ctor
    );

    #[test]
    fn particle_ctor_boundary() {
        fakes::boundary(old_particle_ctor, new_particle_ctor, 32, &|c, seed| {
            let mut r = prepare(c, seed, 0x00357918);
            let this = FIX + 0x1000;
            fill(c, &mut r, this, 0x40 / 4);
            c.g[A0][0] = ptr_hi(this, high_bits(&mut r, seed));
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- Particle_Update (0x357950). -----------------------------------------------------------
    // Branches: null self; block null; block+0x10 zero (falls through to vtable slot 1 with 3);
    // block+0x10 nonzero (early return). The effect head is typed (`ModLink`) on half of the
    // seeds.

    pair_void!(
        old_particle_update,
        new_particle_update,
        ssx3_ee::s11::f_00357950__generated,
        a_particle_update
    );

    #[test]
    fn particle_update_boundary() {
        fakes::boundary(old_particle_update, new_particle_update, 48, &|c, seed| {
            let mut r = prepare(c, seed, 0x00357950);
            let this = FIX + 0x1000;
            let block = FIX + 0x2000;
            let vt = FIX + 0x2100;
            fill(c, &mut r, this, 0x100 / 4);
            fill(c, &mut r, block, 0x40 / 4);
            fill(c, &mut r, vt, 0x40 / 4);
            let kind = seed % 5;
            let self_full = if kind == 0 {
                0
            } else {
                ptr_hi(this, high_bits(&mut r, seed))
            };
            put32(
                c,
                this + OBJ_BLOCK,
                match kind {
                    1 => 0,
                    2 => block,
                    3 => block,
                    _ => block,
                },
            );
            put32(c, block + BLOCK_EFFECTS, if kind == 3 { 1 } else { 0 });
            put32(c, this + OBJ_VTABLE, vt);
            set_slot(c, vt, OBJ_DONE_SLOT, delta_i16(seed, &mut r), FAKE);
            c.g[A0][0] = self_full;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
            maybe_stale::<ModPart>(c, &mut r, this);
            maybe_stale::<ModLink>(c, &mut r, block + BLOCK_EFFECTS);
        });
    }

    // --- MultiParticleMan_ctor (0x3579c8). -----------------------------------------------------
    // Leaf. Clears the four slots at self+0xc..self+0, stores the whole self pointer at gp+0xf38,
    // and returns whole self.

    pair_u64!(
        old_multi_particle_man_ctor,
        new_multi_particle_man_ctor,
        |c: &mut Cpu| {
            c.release_object(MANAGER);
            ssx3_ee::s11::f_003579c8__generated(c)
        },
        a_multi_particle_man_ctor
    );

    #[test]
    fn multi_particle_man_ctor_boundary() {
        fakes::boundary_mapped(
            old_multi_particle_man_ctor,
            new_multi_particle_man_ctor,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x003579c8);
                let this = FIX + 0x1000;
                fill(c, &mut r, this, 0x40 / 4);
                adopt_stale::<MultiParticleMan>(c, this);
                put32(c, GAME_GP + GP_MULTI_PARTICLE_MAN, 0xdead_beef);
                c.g[A0][0] = ptr_hi(this, high_bits(&mut r, seed));
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- MultiParticleMan_dtor (0x357a00). -----------------------------------------------------
    // Branches: each of the four slots null/non-null (dtor only for non-null), flags bit 0 clear
    // vs set (free self after clearing gp+0xf38).

    pair_void!(
        old_multi_particle_man_dtor,
        new_multi_particle_man_dtor,
        |c: &mut Cpu| {
            c.release_object(MANAGER);
            ssx3_ee::s11::f_00357a00__generated(c)
        },
        a_multi_particle_man_dtor
    );

    #[test]
    fn multi_particle_man_dtor_boundary() {
        fakes::boundary(
            old_multi_particle_man_dtor,
            new_multi_particle_man_dtor,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x00357a00);
                let this = FIX + 0x1000;
                fill(c, &mut r, this, 0x40 / 4);
                for i in 0..4u32 {
                    let slot = if (seed >> i) & 1 == 1 {
                        FIX + 0x2000 + 0x40 * i
                    } else {
                        0
                    };
                    put32(c, this + 4 * i, slot);
                }
                adopt_stale::<MultiParticleMan>(c, this);
                put32(c, GAME_GP + GP_MULTI_PARTICLE_MAN, 0xdead_beef);
                let flags = match seed % 4 {
                    0 => 0u64,
                    1 => 1,
                    2 => 2,
                    _ => full64(&mut r) | 1,
                };
                c.g[A0][0] = ptr_hi(this, high_bits(&mut r, seed));
                c.g[A1][0] = flags;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- MultiParticleMan_CreateSlot (0x357a78). -----------------------------------------------
    // Branches: slot occupied (returns loaded slot value sign-extended, no calls) vs empty
    // (alloc + constructor call, stores the constructor's low word, returns its whole word).

    pair_u64!(
        old_multi_particle_man_create_slot,
        new_multi_particle_man_create_slot,
        |c: &mut Cpu| {
            c.release_object(MANAGER);
            ssx3_ee::s11::f_00357a78__generated(c)
        },
        a_multi_particle_man_create_slot
    );

    #[test]
    fn multi_particle_man_create_slot_boundary() {
        fakes::boundary(
            old_multi_particle_man_create_slot,
            new_multi_particle_man_create_slot,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x00357a78);
                let this = FIX + 0x1000;
                let alloc_ptr = FIX + 0x3000;
                let new_ptr = FIX + 0x3100;
                fill(c, &mut r, this, 0x40 / 4);
                let i = seed % 4;
                let occupied = seed % 2 == 0;
                put32(c, this + 4 * i, if occupied { 0x8000_2000u32 } else { 0 });
                adopt_stale::<MultiParticleMan>(c, this);
                put64(
                    c,
                    CFG + CFG_ALLOC_RET,
                    ptr_hi(alloc_ptr, high_bits(&mut r, seed)),
                );
                put64(
                    c,
                    CFG + CFG_CTOR_RET,
                    ptr_hi(new_ptr, high_bits(&mut r, seed / 2)),
                );
                c.g[A0][0] = ptr_hi(this, high_bits(&mut r, seed + 1));
                // The scaling by 4 drops the id's top two bits.
                let id = i | ((seed / 4) % 4) << 30;
                c.g[A1][0] = (id as u64) | high_bits(&mut r, seed / 2);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    /// A slot the manager does not have halts before any call.
    #[test]
    fn multi_particle_man_create_slot_past_the_slots_halts() {
        thread_local! {
            static HALT: std::cell::RefCell<Option<(u32, String)>> = const { std::cell::RefCell::new(None) };
        }
        fn halting(_: &mut Cpu, pc: u32, msg: &str) {
            HALT.with(|h| *h.borrow_mut() = Some((pc, msg.to_string())));
        }
        for id in [4u64, 0x3fff_ffff, 0x4000_0004, 0xffff_ffff_ffff_ffff] {
            let mut c = crate::difftest::fresh();
            prepare(&mut c, 0, 0x0035_7a78);
            c.hooks.fatal = halting;
            let r = multi_particle_man_create_slot(&mut c, MANAGER as u64, id, 0, 0);
            assert!(r.is_err(), "id {id:#x}");
            let (pc, msg) = HALT.with(|h| h.borrow_mut().take()).expect("halted");
            assert_eq!(pc, 0x0035_7a78);
            assert!(msg.contains(&format!("{:#x}", id as u32)), "{msg}");
        }
    }

    // --- MultiParticleMan_Clear (0x357b38). ---------------------------------------------------
    // Branches: each of the four slots null/non-null; the destructor journals the four slots, so
    // each is cleared before the next call; no unwind, or one in the first or second destructor;
    // a live manager over a stale block, and none.

    pair_void!(
        old_multi_particle_man_clear,
        new_multi_particle_man_clear,
        |c: &mut Cpu| {
            c.release_object(MANAGER);
            ssx3_ee::s11::f_00357b38__generated(c)
        },
        a_multi_particle_man_clear
    );

    #[test]
    fn multi_particle_man_clear_boundary() {
        fakes::boundary(
            old_multi_particle_man_clear,
            new_multi_particle_man_clear,
            96,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x00357b38);
                let list = FIX + 0x1000;
                fill(c, &mut r, list, 0x20 / 4);
                for i in 0..4u32 {
                    let slot = if (seed >> i) & 1 == 1 {
                        FIX + 0x2000 + 0x40 * i
                    } else {
                        0
                    };
                    put32(c, list + 4 * i, slot);
                }
                put32(c, CFG + CFG_DTOR_MAN, list);
                put32(c, CFG + CFG_DTOR_UNWIND, (seed / 16) % 3);
                if seed < 48 {
                    adopt_stale::<MultiParticleMan>(c, list);
                }
                c.g[A0][0] = ptr_hi(list, high_bits(&mut r, seed));
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- MultiParticleMan_Load (0x357d28). ------------------------------------------------------
    // Branches: each of the four stream reads answers present (allocate, construct, store the
    // constructor's whole result) or absent (store null), over all 16 combinations; the slot-2
    // delta takes zero, positive, negative and extreme values.

    pair_void!(
        old_multi_particle_man_load,
        new_multi_particle_man_load,
        |c: &mut Cpu| {
            c.release_object(MANAGER);
            ssx3_ee::s11::f_00357d28__generated(c)
        },
        a_multi_particle_man_load
    );

    #[test]
    fn multi_particle_man_load_boundary() {
        fakes::boundary(
            old_multi_particle_man_load,
            new_multi_particle_man_load,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x00357d28);
                let this = FIX + 0x1000;
                let stream = FIX + 0x6000;
                let vt = FIX + 0x6100;
                fill(c, &mut r, this, 0x20 / 4);
                adopt_stale::<MultiParticleMan>(c, this);
                fill(c, &mut r, stream, 0x40 / 4);
                fill(c, &mut r, vt, 0x40 / 4);
                put32(c, stream, vt);
                set_slot(c, vt, 0x10, delta_i16(seed, &mut r), READ_FN);
                put32(c, CFG + CFG_HAS_MASK, seed & 0xf);
                put64(
                    c,
                    CFG + CFG_ALLOC_RET,
                    ptr_hi(FIX + 0x3000, high_bits(&mut r, seed)),
                );
                put64(
                    c,
                    CFG + CFG_CTOR_RET,
                    ptr_hi(FIX + 0x3100, high_bits(&mut r, seed / 2)),
                );
                c.g[A0][0] = ptr_hi(this, high_bits(&mut r, seed + 1));
                c.g[A1][0] = ptr_hi(stream, high_bits(&mut r, seed / 3));
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- MultiParticleMan_OnSectionUnload (0x357b90). -----------------------------------------
    // Branches: each of the four slots null/non-null; arg passed whole to the removal call.

    pair_void!(
        old_multi_particle_man_on_section_unload,
        new_multi_particle_man_on_section_unload,
        |c: &mut Cpu| {
            c.release_object(MANAGER);
            ssx3_ee::s11::f_00357b90__generated(c)
        },
        a_multi_particle_man_on_section_unload
    );

    #[test]
    fn multi_particle_man_on_section_unload_boundary() {
        fakes::boundary(
            old_multi_particle_man_on_section_unload,
            new_multi_particle_man_on_section_unload,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x00357b90);
                let list = FIX + 0x1000;
                fill(c, &mut r, list, 0x20 / 4);
                for i in 0..4u32 {
                    let slot = if (seed >> i) & 1 == 1 {
                        FIX + 0x2000 + 0x40 * i
                    } else {
                        0
                    };
                    put32(c, list + 4 * i, slot);
                }
                adopt_stale::<MultiParticleMan>(c, list);
                c.g[A0][0] = ptr_hi(list, high_bits(&mut r, seed));
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- MultiParticle_ctor (0x357dd8). -------------------------------------------------------
    // Straight line: owner low word at +0, clear +4, alloc 0xd8 + copy 0xd8 into it at +8, create
    // emitter, then copy descriptor quads +0x160/+0x170 to +0x20/+0x30 and floats +0xc0/+0xc4/
    // +0xc8 plus zero to +0x40; returns whole mem.

    pair_u64!(
        old_multi_particle_ctor,
        new_multi_particle_ctor,
        |c: &mut Cpu| {
            c.release_object(PARTICLE);
            ssx3_ee::s11::f_00357dd8__generated(c)
        },
        a_multi_particle_ctor
    );

    #[test]
    fn multi_particle_ctor_boundary() {
        fakes::boundary(
            old_multi_particle_ctor,
            new_multi_particle_ctor,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x00357dd8);
                let this = FIX + 0x1000;
                let src = FIX + 0x6000;
                let desc = FIX + 0x7000;
                fill(c, &mut r, this, 0x80 / 4);
                fill(c, &mut r, src, MP_DATA_SIZE / 4);
                fill(c, &mut r, desc, 0x180 / 4);
                put32(c, this + MP_DESC, desc);
                adopt_stale::<MultiParticle>(c, this);
                put64(
                    c,
                    CFG + CFG_ALLOC_RET,
                    ptr_hi(FIX + 0x8000, high_bits(&mut r, seed)),
                );
                c.g[A0][0] = ptr_hi(this, high_bits(&mut r, seed));
                c.g[A1][0] = ptr_hi(src, high_bits(&mut r, seed / 2));
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- MultiParticle_ctor_2 (0x357e80). -----------------------------------------------------
    // Branches: count at +4 <= 0 (skip trailing read) vs > 0 (trailing read of count*4 bytes);
    // stream vtable re-read before each of the six reads (vt1 -> vt2 -> vt3 mutations). Every
    // fixture loads twice, each time over a live particle with other values, and the emitter gives
    // each load a table and an emitter of its own.

    /// Load the two payloads into the particle one after the other.
    fn load_twice(c: &mut Cpu, load: fn(&mut Cpu)) {
        let args = [A0, A1, A2, A3].map(|r| c.g[r][0]);
        for round in 0..2 {
            for (r, v) in [A0, A1, A2, A3].into_iter().zip(args) {
                c.g[r][0] = v;
            }
            put32(c, CFG + CFG_EMITTER_ITEMS, LOAD_ITEMS + 0x100 * round);
            put32(c, CFG + CFG_EMITTER_DESC, LOAD_DESC + 0x100 * round);
            adopt_stale::<MultiParticle>(c, PARTICLE);
            load(c);
            let v = c.g[V0][0];
            put64(c, RESULT + 8 * round, v);
            // What this load left, before the next one overwrites it.
            let loaded = c.read_object::<MultiParticle, _>(PARTICLE, |p| {
                let head = [p.capacity, p.count as u32, p.data, p.items, p.desc];
                [&head[..], &p.box_min, &p.box_max, &p.center].concat()
            });
            crate::difftest::put_words(c, LOADED + 0x80 * round, &loaded);
        }
    }

    const LOAD_ITEMS: u32 = FIX + 0x4000;
    const LOAD_DESC: u32 = FIX + 0x5000;
    const LOADED: u32 = FIX + 0x300;
    const PAYLOAD: u32 = FIX + 0x7000;

    fn old_multi_particle_ctor_2(c: &mut Cpu) {
        load_twice(c, |c| {
            c.release_object(PARTICLE);
            ssx3_ee::s11::f_00357e80__generated(c);
        });
    }

    fn new_multi_particle_ctor_2(c: &mut Cpu) {
        load_twice(c, a_multi_particle_ctor_2);
    }

    #[test]
    fn multi_particle_ctor_2_boundary() {
        fakes::boundary(
            old_multi_particle_ctor_2,
            new_multi_particle_ctor_2,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x00357e80);
                let this = FIX + 0x1000;
                let stream = FIX + 0x6000;
                let vt1 = FIX + 0x6100;
                let vt2 = FIX + 0x6200;
                let vt3 = FIX + 0x6300;
                fill(c, &mut r, this, 0x80 / 4);
                fill(c, &mut r, stream, 0x40 / 4);
                for vt in [vt1, vt2, vt3] {
                    fill(c, &mut r, vt, 0x40 / 4);
                }
                put32(c, stream, vt1);
                for (i, vt) in [vt1, vt2, vt3].into_iter().enumerate() {
                    set_slot(
                        c,
                        vt,
                        STREAM_READ_SLOT,
                        delta_i16(seed + i as u32, &mut r),
                        READ_PAYLOAD_FN,
                    );
                }
                let mut at = PAYLOAD;
                put32(c, CFG + CFG_PAYLOAD, at);
                for load in 0..2 {
                    let count = match (seed + 2 * load) % 5 {
                        0 => 0xffff_ffffu32,
                        1 => 0,
                        2 => 1,
                        3 => 3,
                        _ => r.next_u32() | 0x8000_0000,
                    };
                    let items = if (count as i32) > 0 { count } else { 0 };
                    // Capacity, count, template, centre, bounds and items.
                    let words = 2 + (MP_DATA_SIZE + 0x10 + 0x20) / 4 + items;
                    fill(c, &mut r, at, words);
                    put32(c, at + MP_COUNT, count);
                    at += 4 * words;
                }
                put64(
                    c,
                    CFG + CFG_ALLOC_RET,
                    ptr_hi(FIX + 0x3000, high_bits(&mut r, seed)),
                );
                match seed % 3 {
                    0 => {}
                    1 => {
                        put32(c, CFG + CFG_MUT_STREAM, stream);
                        put32(c, CFG + CFG_MUT_VT, vt2);
                    }
                    _ => {
                        put32(c, CFG + CFG_MUT_STREAM, stream);
                        put32(c, CFG + CFG_MUT_VT, vt2);
                        put32(c, CFG + CFG_MUT2_STREAM, stream);
                        put32(c, CFG + CFG_MUT2_VT, vt3);
                    }
                }
                c.g[A0][0] = ptr_hi(this, high_bits(&mut r, seed));
                c.g[A1][0] = ptr_hi(stream, high_bits(&mut r, seed / 2));
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- MultiParticle_dtor (0x357fa0). -------------------------------------------------------
    // Branches: buffer +0xc null/non-null (free), owner +0x10 null/non-null (virtual slot 1 with
    // 3), flags bit 0 clear/set (free self); always frees data at +8 first.

    pair_void!(
        old_multi_particle_dtor,
        new_multi_particle_dtor,
        |c: &mut Cpu| {
            c.release_object(PARTICLE);
            ssx3_ee::s11::f_00357fa0__generated(c)
        },
        a_multi_particle_dtor
    );

    #[test]
    fn multi_particle_dtor_boundary() {
        fakes::boundary(
            old_multi_particle_dtor,
            new_multi_particle_dtor,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x00357fa0);
                let this = FIX + 0x1000;
                let owner = FIX + 0x2000;
                let vt = FIX + 0x2100;
                fill(c, &mut r, this, 0x40 / 4);
                fill(c, &mut r, owner, 0x40 / 4);
                fill(c, &mut r, vt, 0x40 / 4);
                put32(c, this + MP_DATA, 0x8000_1100u32.wrapping_add(seed));
                put32(
                    c,
                    this + MP_ITEMS,
                    if seed % 2 == 0 { 0 } else { 0x8000_2200u32 },
                );
                put32(c, this + MP_DESC, if seed % 3 == 0 { 0 } else { owner });
                adopt_stale::<MultiParticle>(c, this);
                put32(c, owner + MP_DTOR_OWNER_VTABLE, vt);
                set_slot(c, vt, OBJ_DONE_SLOT, delta_i16(seed, &mut r), FAKE);
                let flags = match seed % 4 {
                    0 => 0u64,
                    1 => 1,
                    2 => 0x0000_0002_0000_0000,
                    _ => full64(&mut r) | 1,
                };
                c.g[A0][0] = ptr_hi(this, high_bits(&mut r, seed));
                c.g[A1][0] = flags;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }
}
