//! `railmodifier_2` (object), native (`docs/plans/single-loop.md`, cluster n22, list
//! `list-n22-object-railmodifier-2`): the texture-flip and UV-scroll modifiers, the process /
//! object-node helpers, the rail-modifier destructors and list-node destructors, the float and
//! spring rail mesh getters, the transform-bounds setters and the anim-object query helpers.
//!
//! The UV scroller is a typed object ([`UvScrollModifier`]). The other modifier, anim, stream and
//! descriptor records stay in guest RAM at their original layouts and
//! are reached through the named offsets below. Calls into code that is still register-level
//! (same-unit callees included) stay `call_full` calls by address with whole 64-bit argument
//! lanes, so the call logs match the generated bodies'. The shared deleting-destructor and
//! 16-byte transform-copy shapes are small helpers.
//!
//! Floats: `TexFlipModifier_Update`, `UVScrollModifier_ctor`, `UVScrollModifier_Update` and the
//! anim/roller query helpers run every scalar `add.s`/`sub.s`/`mul.s`/`div.s`/`c.*.s`/`cvt.s.w`
//! on [`FpuF32`] in the original operation order. `UVScrollModifier_Update` keeps the existing
//! 60/rate velocity scale on the two UV steps (exactly 1 at the 60 Hz boundary). The float
//! transform setters only copy raw quadwords (`lq`/`sq`), so they need no float arithmetic.
//!
//! Typed state (area `ob`, list O4-2): the five `*_SetTransformBounds` of the position, magnet,
//! avalanche-spline, spline and multi-spline modifiers write the box into its `tBoundBox` part
//! (`obj_node::BoundBox`, adopted by the modifiers' constructors and the multi-spline node
//! allocation), and read the source box typed when it is one; other boxes (stack boxes) stay
//! guest bytes. The roller modifier's box at `+0x220` is not a typed part.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, FPU/VU0
//! register and condition-bit leftovers, stale argument registers for callees that ignore them,
//! and incidental `v0` leftovers on void paths (the `lq` scratch registers of the transform
//! copies included). Kernel services: none.

use crate::abi::arg64;
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::ps2f::{FpuF32, Vec4};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::obj_node::{
    BoundBox, MAGNET_BOX_AT, MODIFIER_BOX_AT, NODE_BOX_AT, node_sort_index, node_type,
    read_anim_node, read_anim_object, read_box, with_box,
};
use ssx3_game_intersect::transform_modifiers::MultiSplineModifier;
use ssx3_game_intersect::uv_scroll::UvScrollModifier;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const TEX_FLIP_INIT: u32 = 0x0035_f218;
const TEX_FLIP_SET_FRAME: u32 = 0x0035_f378;
const RAND_NEXT: u32 = 0x0031_77f0;
const MODIFIER_LIST_UNLINK: u32 = 0x0034_5760;
const RAIL_MODIFIER_LIST_UNLINK: u32 = 0x0035_b6d0;
const ANIM_OBJECT_BASE_DTOR: u32 = 0x0034_dba8;
const ANIM_OBJECT_DTOR: u32 = 0x0034_1cf0;
const BUILTIN_DELETE: u32 = 0x0031_7e50;

// --- Guest data, constants and field offsets. -------------------------------------------------

/// `D_004A5B64`: the app-manager pointer read through `gp + 0x2a74`.
const GP_APPMAN_PTR: u32 = 0x2a74;
const APPMAN_RATE: u32 = 0x10;
/// `gp - 0x29cc`: the phase-wrap constant of `UVScrollModifier_Update`.
const GP_UV_WRAP_BACK: u32 = 0x29cc;

/// `TexFlipModifier` fields.
const TEX_FLIP_MODE: u32 = 0x00;
const TEX_FLIP_ACC: u32 = 0x04;
const TEX_FLIP_SPEED: u32 = 0x08;
const TEX_FLIP_BASE_SPEED: u32 = 0x0c;
const TEX_FLIP_DIRECTION: u32 = 0x10;
const TEX_FLIP_INDEX: u32 = 0x14;
const TEX_FLIP_FRAME_DATA: u32 = 0x18;
const TEX_FLIP_COUNT: u32 = 0x20;
const TEX_FLIP_V02_SLOT: u32 = 0x10;
const TEX_FLIP_V03_SLOT: u32 = 0x18;
const TEX_FLIP_FLAGS: u64 = 0x18;

/// The fields of a `UVScrollModifier` descriptor, and the stream call that loads one.
const UV_DESC_MODE: u32 = 0x04;
const UV_DESC_U: u32 = 0x08;
const UV_DESC_V: u32 = 0x0c;
const UV_DESC_DU: u32 = 0x10;
const UV_DESC_DV: u32 = 0x14;
const UV_DESC_CYCLE: u32 = 0x18;
const UV_DESC_DELAY: u32 = 0x1c;
const UV_DESC_PHASE_STEP: u32 = 0x20;
const UV_DESC_AXIS: u32 = 0x24;
const UV_DESC_AXIS_Y: u32 = 0x28;
const UV_DESC_AXIS_Z: u32 = 0x2c;
const UV_STREAM_CTOR_SLOT: u32 = 0x10;

/// Stream virtual slots (`{ i16 delta; i16; u32 fn }`).
const STREAM_SAVE_SLOT: u32 = 0x08;
const STREAM_SAVE_GROUP_SLOT: u32 = 0x28;
const STREAM_SAVE_GROUP_BYTES: u64 = 0x18;

/// Process / object-node / modifier v-table fields and slots.
#[cfg(test)]
const TYPED_PROCESS_TYPE: u32 = 0x10;
const SYNC_PROCESS_VTABLE: u32 = 0x0c;
#[cfg(test)]
const SYNC_PROCESS_ID: u32 = 0x14;
const OBJECT_GET_ID_SLOT: u32 = 0x40;
const OBJECT_VTABLE: u32 = 0x0c;
const WORLD_OBJ_UPDATE_SLOT: u32 = 0x78;
const MOD_OBJ_APPLY_SLOT: u32 = 0x190;

/// Class v-tables and destructor offsets.
const MODIFIER_VTABLE: u32 = 0x0049_13f8;
const BOOST_MODIFIER_VTABLE: u32 = 0x0049_13b8;
const INTERSECT_INFO_VTABLE: u32 = 0x0049_0af0;
const ANIM_TEETER_VTABLE: u32 = 0x0049_08f8;
const MODIFIER_LIST_NODE_VTABLE: u32 = 0x0049_1340;
const RAIL_MODIFIER_LIST_NODE_VTABLE: u32 = 0x0049_1200;
/// `0x0049_0000 - 0x1590`.
const ANIM_DELTA_VTABLE: u32 = 0x0048_ea70;
const ANIM_TEETER_VTABLE_OFF: u32 = 0x50;
const ANIM_TEETER_BASE_OFF: u32 = 0x30;
const ANIM_DELTA_VTABLE_OFF: u32 = 0x3c;
const BOOST_MODIFIER_VTABLE_OFF: u32 = 0x04;
const INTERSECT_INFO_VTABLE_OFF: u32 = 0x84;
const DELETE_FLAG: u64 = 1;

/// Anim-object query fields.
const ANIM_INPUT: u32 = 0x00;
#[cfg(test)]
const ANIM_FINISHED: u32 = 0x08;
#[cfg(test)]
const ANIM_TIME: u32 = 0x10;
const ANIM_TEETER_TIME: u32 = 0x04;
const ANIM_COMBO_FLAG: u32 = 0x14;
#[cfg(test)]
const ANIM_COMBO_TIME: u32 = 0x28;
const ANIM_COMBO_OBJECT: u32 = 0x18;
const ANIM_FRAME_SCALE: u32 = 0x41f0_0000; // 30.0f
const ROLLER_COMPLETE_RADIUS: FpuF32 = FpuF32(0x4188_0000); // 17.0f

/// Rail entry tables and their mesh words.
const RAIL_ENTRIES: u32 = 0x70;
const FLOAT_RAIL_STRIDE: u32 = 0x50;
const FLOAT_RAIL_MESH: u32 = 0x44;
const SPRING_RAIL_STRIDE: u32 = 0x60;
const SPRING_RAIL_MESH: u32 = 0x54;

/// The roller modifier's box (`+0x220` minimum, `+0x230` maximum): guest words, not a typed
/// `tBoundBox` part. The other transform modifiers' boxes are the `BoundBox` parts at
/// `MODIFIER_BOX_AT` / `MAGNET_BOX_AT` and, for a multi-spline modifier, at `NODE_BOX_AT` of its
/// first node.
const ROLLER_BOUNDS_A: u32 = 0x220;
const ROLLER_BOUNDS_B: u32 = 0x230;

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
fn rd_fpu(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(c.bus.read32(a))
}

#[inline]
fn wr_fpu(c: &mut Cpu, a: u32, v: FpuF32) {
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

/// Read vtable slot `off` `{ i16 delta; i16; u32 fn }` from the table at `vt` as `(delta, fn)`.
#[inline]
fn vtable_slot(c: &mut Cpu, vt: u32, off: u32) -> (u32, u32) {
    let delta = c.lh(vt.wrapping_add(off)) as u32;
    let func = c.lw(vt.wrapping_add(off + 4)) as u32;
    (delta, func)
}

/// The shared deleting destructor: republish `vtable` at `this + off` and free `this` when bit 0
/// of the destructor flags is set.
fn reset_vtable_and_delete(
    c: &mut Cpu,
    this_full: u64,
    flags_full: u64,
    off: u32,
    vtable: u32,
) -> R<()> {
    let this = this_full as u32;
    wr32(c, this.wrapping_add(off), vtable);
    if (flags_full & DELETE_FLAG) != 0 {
        call_full(c, BUILTIN_DELETE, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    }
    Ok(())
}

/// One 128-bit transform chunk: `lq`/`sq` (the low four address bits are ignored, as on the
/// PS2 load/store).
#[inline]
fn copy_quad(c: &mut Cpu, dst: u32, src: u32) {
    let q = c.bus.read128(src);
    c.bus.write128(dst, q);
}

/// The quadword an `lq` at `at` loads (the address aligned down to 16 bytes): the `min` or `max`
/// corner of the typed box ([`BoundBox`], keyed at its own address) when `at` is one of them,
/// else the guest bytes (a stack box, another object).
fn box_quad(c: &mut Cpu, at: u32) -> u128 {
    let at = at & !0xf;
    if c.live_object::<BoundBox>(at).is_some() {
        return read_box(c, at, |b| Vec4::from_f32s(b.min).to_bits());
    }
    let base = at.wrapping_sub(0x10);
    if c.live_object::<BoundBox>(base).is_some() {
        return read_box(c, base, |b| Vec4::from_f32s(b.max).to_bits());
    }
    c.bus.read128(at)
}

/// Store the quadword an `sq` at `at` stores: into the typed box's corner when `at` is one,
/// else into the guest bytes.
fn set_box_quad(c: &mut Cpu, at: u32, q: u128) {
    let at = at & !0xf;
    let base = at.wrapping_sub(0x10);
    if c.live_object::<BoundBox>(at).is_some() {
        with_box(c, at, |b| b.min = Vec4::from_bits(q).to_f32s());
    } else if c.live_object::<BoundBox>(base).is_some() {
        with_box(c, base, |b| b.max = Vec4::from_bits(q).to_f32s());
    } else {
        c.bus.write128(at, q);
    }
}

/// `*box = *xf` of a `*_SetTransformBounds`: the minimum quadword, then the maximum one read
/// after that store (the source may overlap the box), each a box corner or guest bytes.
fn set_bounds(c: &mut Cpu, bx: u32, src: u32) {
    let q = box_quad(c, src);
    set_box_quad(c, bx, q);
    let q = box_quad(c, src.wrapping_add(0x10));
    set_box_quad(c, bx.wrapping_add(0x10), q);
}

/// The clock rate the app manager holds.
#[inline]
fn uv_clock_rate(c: &mut Cpu) -> FpuF32 {
    let gp = c.g[GP][0] as u32;
    let clock = rd32(c, gp.wrapping_add(GP_APPMAN_PTR));
    FpuF32::from_i32(c.bus.read32(clock.wrapping_add(APPMAN_RATE)) as i32)
}

/// The 60-Hz-normalised UV velocity step (`60 / rate`, exactly 1 at 60 Hz).
#[inline]
fn uv_velocity_scale(c: &mut Cpu) -> FpuF32 {
    let r = ssx3_game_base::tick::rate(c);
    if r == 60 {
        FpuF32::ONE
    } else {
        FpuF32::from_f32(60.0f32 / r as f32)
    }
}

// --- TexFlipModifier_ctor_2 (0x35f1a8). ---------------------------------------------------------

/// `TexFlipModifier* TexFlipModifier_ctor_2(TexFlipModifier* self, void* obj)` (0x35f1a8):
/// call `obj`'s v02(self, 0x18) and v03() through its v-table (re-read between the calls),
/// store v03's low word at `self + 0x18`, run `TexFlipModifier_Init(self)` and return the whole
/// incoming `self`.
pub fn tex_flip_modifier_ctor_2(c: &mut Cpu, this_full: u64, obj_full: u64) -> R<u64> {
    let this = this_full as u32;
    let obj = obj_full as u32;
    let vt = rd32(c, obj);
    let (delta1, target1) = vtable_slot(c, vt, TEX_FLIP_V02_SLOT);
    call_full(
        c,
        target1,
        [
            sx(obj.wrapping_add(delta1)),
            this_full,
            TEX_FLIP_FLAGS,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    let vt = rd32(c, obj);
    let (delta2, target2) = vtable_slot(c, vt, TEX_FLIP_V03_SLOT);
    let v = call_full(
        c,
        target2,
        [sx(obj.wrapping_add(delta2)), 0, 0, 0, 0, 0, 0, 0],
    )?;
    wr32(c, this.wrapping_add(TEX_FLIP_FRAME_DATA), v as u32);
    call_full(c, TEX_FLIP_INIT, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    Ok(this_full)
}

// --- TexFlipModifier_Update (0x35f410). --------------------------------------------------------

/// `void TexFlipModifier_Update(TexFlipModifier* self)` (0x35f410): advance the frame
/// accumulator; once it reaches 1, step the frame index forwards or backwards (or switch modes
/// 1/2 with a new speed, mode 2 drawing a random 25..100% rate through `RAND_NEXT`) and hand the
/// resulting index to `TEX_FLIP_SET_FRAME`.
pub fn tex_flip_modifier_update(c: &mut Cpu, this_full: u64) -> R<()> {
    let this = this_full as u32;
    let speed = rd_fpu(c, this.wrapping_add(TEX_FLIP_SPEED));
    if !FpuF32::ZERO.lt(speed) {
        return Ok(());
    }
    let acc = rd_fpu(c, this.wrapping_add(TEX_FLIP_ACC));
    let acc = acc + speed;
    let enough = FpuF32::ONE.le(acc);
    wr_fpu(c, this.wrapping_add(TEX_FLIP_ACC), acc);
    if !enough {
        return Ok(());
    }
    let acc = acc - FpuF32::ONE;
    wr_fpu(c, this.wrapping_add(TEX_FLIP_ACC), acc);
    let mode = c.lw(this.wrapping_add(TEX_FLIP_MODE));

    if mode == 0 {
        let direction = c.lw(this.wrapping_add(TEX_FLIP_DIRECTION));
        let index = c.lw(this.wrapping_add(TEX_FLIP_INDEX));
        if direction == 0 {
            let count = c.lw(this.wrapping_add(TEX_FLIP_COUNT));
            let next = sx((index as u32).wrapping_add(1));
            let keep = (next as i64) < (count as i64);
            wr32(c, this.wrapping_add(TEX_FLIP_INDEX), next as u32);
            if !keep {
                wr32(c, this.wrapping_add(TEX_FLIP_INDEX), 0);
            }
        } else {
            let prev = sx((index as u32).wrapping_sub(1));
            let non_negative = (prev as i64) >= 0;
            wr32(c, this.wrapping_add(TEX_FLIP_INDEX), prev as u32);
            if !non_negative {
                let count = c.lw(this.wrapping_add(TEX_FLIP_COUNT));
                let last = sx((count as u32).wrapping_sub(1));
                wr32(c, this.wrapping_add(TEX_FLIP_INDEX), last as u32);
            }
        }
    } else if mode == 1 {
        let gp = c.g[GP][0] as u32;
        let app = rd32(c, gp.wrapping_add(GP_APPMAN_PTR));
        let rate_bits = c.bus.read32(app.wrapping_add(APPMAN_RATE));
        let rate = FpuF32::from_i32(rate_bits as i32);
        let index = c.lw(this.wrapping_add(TEX_FLIP_INDEX));
        let count = c.lw(this.wrapping_add(TEX_FLIP_COUNT));
        let next = sx((index as u32).wrapping_add(1));
        wr32(c, this.wrapping_add(TEX_FLIP_MODE), 2);
        let new_speed = FpuF32(0x4120_0000).div(rate); // 10.0f / rate
        let keep = (next as i64) < (count as i64);
        wr32(c, this.wrapping_add(TEX_FLIP_INDEX), next as u32);
        wr_fpu(c, this.wrapping_add(TEX_FLIP_SPEED), new_speed);
        if !keep {
            wr32(c, this.wrapping_add(TEX_FLIP_INDEX), 0);
        }
    } else if mode == 2 {
        let rand = call_full(c, RAND_NEXT, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
        let bits = (rand as u32 & 0x007f_ffff) | 0x3f80_0000;
        let u = FpuF32(bits);
        let f_c = rd_fpu(c, this.wrapping_add(TEX_FLIP_BASE_SPEED));
        let index = c.lw(this.wrapping_add(TEX_FLIP_INDEX));
        let count = c.lw(this.wrapping_add(TEX_FLIP_COUNT));
        let next = sx((index as u32).wrapping_add(1));
        wr32(c, this.wrapping_add(TEX_FLIP_MODE), 1);
        let keep = (next as i64) < (count as i64);
        wr32(c, this.wrapping_add(TEX_FLIP_INDEX), next as u32);
        let f0 = (u - FpuF32::ONE) * FpuF32(0x3f40_0000); // * 0.75f
        let f0 = f0 + FpuF32(0x3e80_0000); // + 0.25f
        let new_speed = f_c * f0;
        wr_fpu(c, this.wrapping_add(TEX_FLIP_SPEED), new_speed);
        if !keep {
            wr32(c, this.wrapping_add(TEX_FLIP_INDEX), 0);
        }
    }

    let index = c.lw(this.wrapping_add(TEX_FLIP_INDEX));
    call_full(c, TEX_FLIP_SET_FRAME, [this_full, index, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

// --- TexFlipModifier_Save (0x35f688). ----------------------------------------------------------

/// `void TexFlipModifier_Save(TexFlipModifier* self, Stream* stream)` (0x35f688): write
/// `self[0..0x18]` through stream slot 1 (`0x08`, `(receiver, self, 0x18)`) and `self + 0x18`
/// through slot 5 (`0x28`), re-reading the stream's v-table before the second call.
pub fn tex_flip_modifier_save(c: &mut Cpu, this_full: u64, stream_full: u64) -> R<()> {
    let this = this_full as u32;
    let stream = stream_full as u32;
    let vt = rd32(c, stream);
    let (delta1, target1) = vtable_slot(c, vt, STREAM_SAVE_SLOT);
    call_full(
        c,
        target1,
        [
            sx(stream.wrapping_add(delta1)),
            this_full,
            STREAM_SAVE_GROUP_BYTES,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    let vt = rd32(c, stream);
    let (delta2, target2) = vtable_slot(c, vt, STREAM_SAVE_GROUP_SLOT);
    let group = c.lw(this.wrapping_add(TEX_FLIP_FRAME_DATA));
    call_full(
        c,
        target2,
        [sx(stream.wrapping_add(delta2)), group, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

// --- UVScrollModifier_ctor (0x35f6e8). ---------------------------------------------------------

/// `UVScrollModifier* UVScrollModifier_ctor(UVScrollModifier* self, Desc* d)` (0x35f6e8):
/// initialise the modifier from its descriptor (speed step `d+0x20 * (1 / rate)`, axis quadword
/// `(d+0x24, d+0x28, d+0x2c, 0)`, running = 1) and return the whole incoming `self`.
pub fn uv_scroll_modifier_ctor(c: &mut Cpu, this_full: u64, desc_full: u64) -> u64 {
    let desc = desc_full as u32;
    let step = FpuF32::ONE.div(uv_clock_rate(c));
    let mode = rd32(c, desc.wrapping_add(UV_DESC_MODE));
    let word = |c: &mut Cpu, off: u32| rd_fpu(c, desc.wrapping_add(off));
    let (u, v) = (word(c, UV_DESC_U), word(c, UV_DESC_V));
    let (scroll_u, scroll_v) = (word(c, UV_DESC_DU), word(c, UV_DESC_DV));
    let (time_on, time_off) = (word(c, UV_DESC_CYCLE), word(c, UV_DESC_DELAY));
    let angle_step = word(c, UV_DESC_PHASE_STEP) * step;
    let axis = [
        word(c, UV_DESC_AXIS),
        word(c, UV_DESC_AXIS_Y),
        word(c, UV_DESC_AXIS_Z),
        FpuF32::ZERO,
    ];

    c.with_view(this_full as u32, |m: &mut UvScrollModifier| {
        m.mode = mode;
        m.time = FpuF32::ZERO;
        m.time_on = time_on;
        m.time_off = time_off;
        m.angle = FpuF32::ZERO;
        m.angle_step = angle_step;
        m.axis = axis;
        (m.u, m.v) = (u, v);
        (m.scroll_u, m.scroll_v) = (scroll_u, scroll_v);
        m.running = 1;
    });
    this_full
}

// --- UVScrollModifier_ctor_2 (0x35f788). -------------------------------------------------------

/// `UVScrollModifier* UVScrollModifier_ctor_2(UVScrollModifier* self, Stream* s)` (0x35f788):
/// call stream slot 2 (`vt+0x10`, `(receiver, self, 0x50)`) with the whole incoming `self` lane
/// and return that whole lane. The stream writes the block, so no object may live there.
pub fn uv_scroll_modifier_ctor_2(c: &mut Cpu, this_full: u64, stream_full: u64) -> R<u64> {
    c.release_object(this_full as u32);
    let stream = stream_full as u32;
    let vt = rd32(c, stream);
    let (delta, target) = vtable_slot(c, vt, UV_STREAM_CTOR_SLOT);
    call_full(
        c,
        target,
        [
            sx(stream.wrapping_add(delta)),
            this_full,
            UvScrollModifier::SIZE as u64,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    Ok(this_full)
}

// --- UVScrollModifier_Update (0x35f7d0). -------------------------------------------------------

/// `void UVScrollModifier_Update(UVScrollModifier* m)` (0x35f7d0): advance a texture scroll by
/// one tick (`1 / rate`); wait out the delay while stopped, advance the phase accumulator, end
/// the cycle after `CYCLE` (reversing the velocity in modes 2 and 6), move the UV offset (mode 6
/// along the triangular speed ramp area) and wrap it into `[-1, 1]`.
pub fn uv_scroll_modifier_update(c: &mut Cpu, this_full: u64) {
    let gp = c.g[GP][0] as u32;
    let step = FpuF32::ONE.div(uv_clock_rate(c));
    let wrap = rd_fpu(c, gp.wrapping_sub(GP_UV_WRAP_BACK));
    let scale = uv_velocity_scale(c);
    uv_scroll_advance(c.object(this_full as u32), step, wrap, scale);
}

/// The body of `UVScrollModifier_Update`: one tick of `step` seconds; `wrap` is the bound of the
/// angle step, `scale` the 60 Hz factor of the scroll.
fn uv_scroll_advance(m: &mut UvScrollModifier, step: FpuF32, wrap: FpuF32, scale: FpuF32) {
    const ZERO: FpuF32 = FpuF32::ZERO;
    const ONE: FpuF32 = FpuF32::ONE;
    const HALF: FpuF32 = FpuF32(0x3f00_0000);

    if !ZERO.lt(m.time_on) && !ZERO.lt(m.time_off) {
        return;
    }
    m.time = m.time + step;

    if m.running == 0 {
        if m.time_off.le(m.time) {
            m.time = ZERO;
            if ZERO.lt(m.time_on) {
                m.running = 1;
            }
        }
        return;
    }

    let turn = m.angle_step;
    if !turn.eq_s(ZERO) {
        m.angle = m.angle + turn;
        if wrap.le(turn) {
            m.angle_step = turn - wrap;
        } else if turn.le(wrap) {
            m.angle_step = turn + wrap;
        }
    }

    if m.time_on.le(m.time) {
        m.time = ZERO;
        if ZERO.lt(m.time_off) {
            m.running = 0;
        }
        if m.mode == 2 || m.mode == 6 {
            m.scroll_u = -m.scroll_u;
            m.scroll_v = -m.scroll_v;
        }
    }
    if m.running == 0 {
        return;
    }

    if m.mode != 6 {
        m.u = m.u + m.scroll_u * scale;
        m.v = m.v + m.scroll_v * scale;
    } else {
        let t = if m.scroll_u.lt(ZERO) {
            m.time
        } else {
            m.time_on - m.time
        };
        let rate = ONE.div(m.time_on);
        let ramp = if t.lt(m.time_on * HALF) {
            t
        } else {
            m.time_on - t
        };
        m.u = m.u + m.scroll_u * ramp * rate * scale;
        m.v = m.v + m.scroll_v * ramp * rate * scale;
    }
    m.u = uv_wrap(m.u);
    m.v = uv_wrap(m.v);
}

/// An offset outside `[-1, 1]` moved by one towards it (once: a signal can set up to 4).
fn uv_wrap(x: FpuF32) -> FpuF32 {
    if FpuF32::ONE.lt(x) {
        x - FpuF32::ONE
    } else if x.lt(-FpuF32::ONE) {
        x + FpuF32::ONE
    } else {
        x
    }
}

// --- GameProcess_v11 (0x360768). ---------------------------------------------------------------

/// `int GameProcess_v11(GameProcess* this)` (0x360768): always returns -1 (all ones).
pub fn game_process_v11() -> u64 {
    u64::MAX
}

// --- TypedProcess_IsType (0x3607a0). -----------------------------------------------------------

/// `int TypedProcess_IsType(TypedProcess* this, int type)` (0x3607a0): 1 when the sign-extended
/// type tag at `+0x10` equals the whole incoming type lane.
pub fn typed_process_is_type(c: &mut Cpu, this_full: u64, type_full: u64) -> u64 {
    let tag = node_type(c, this_full as u32) as i64 as u64;
    ((tag ^ type_full) < 1) as u64
}

// --- SyncProcess_IdLessEqual (0x360800). -------------------------------------------------------

/// `bool SyncProcess_IdLessEqual(SyncProcess* self, Obj* obj)` (0x360800): call `obj`'s GetId
/// slot (`vt+0x40`) and return `id >= self->id` (`self + 0x14`), comparing both whole 64-bit
/// values.
pub fn sync_process_id_less_equal(c: &mut Cpu, this_full: u64, obj_full: u64) -> R<u64> {
    let this = this_full as u32;
    let obj = obj_full as u32;
    let vt = rd32(c, obj.wrapping_add(SYNC_PROCESS_VTABLE));
    let (delta, target) = vtable_slot(c, vt, OBJECT_GET_ID_SLOT);
    let id = call_full(
        c,
        target,
        [sx(obj.wrapping_add(delta)), 0, 0, 0, 0, 0, 0, 0],
    )?;
    let limit = node_sort_index(c, this) as i32 as i64 as u64;
    let less = id < limit;
    Ok((less as u64) ^ 1)
}

// --- WorldObj_Update (0x3608e8). ---------------------------------------------------------------

/// `void WorldObj_Update(WorldObj* this)` (0x3608e8): call the object's v-table slot at
/// `vt+0x78` with the adjusted `this` (`vt = *(this + 0xc)`).
pub fn world_obj_update(c: &mut Cpu, this_full: u64) -> R<()> {
    let this = this_full as u32;
    let vt = rd32(c, this.wrapping_add(OBJECT_VTABLE));
    let (delta, target) = vtable_slot(c, vt, WORLD_OBJ_UPDATE_SLOT);
    call_full(
        c,
        target,
        [sx(this.wrapping_add(delta)), 0, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

// --- Destructors. ------------------------------------------------------------------------------

/// `void RollerModifier_dtor(RollerModifier* this, int flags)` (0x360b00).
pub fn roller_modifier_dtor(c: &mut Cpu, this_full: u64, flags_full: u64) -> R<()> {
    reset_vtable_and_delete(c, this_full, flags_full, 0, MODIFIER_VTABLE)
}

/// `void BoostModifier_BaseDtor(BoostModifier* this, int flags)` (0x360c28).
pub fn boost_modifier_base_dtor(c: &mut Cpu, this_full: u64, flags_full: u64) -> R<()> {
    reset_vtable_and_delete(
        c,
        this_full,
        flags_full,
        BOOST_MODIFIER_VTABLE_OFF,
        BOOST_MODIFIER_VTABLE,
    )
}

/// `void ModifierListNode_dtor(ModifierListNode* this, int flags)` (0x360c98): publish the
/// node v-table at `+8`, unlink through `MODIFIER_LIST_UNLINK(this, flags)` and free `this`
/// when bit 0 of the flags is set.
pub fn modifier_list_node_dtor(c: &mut Cpu, this_full: u64, flags_full: u64) -> R<()> {
    let this = this_full as u32;
    wr32(c, this.wrapping_add(0x08), MODIFIER_LIST_NODE_VTABLE);
    call_full(
        c,
        MODIFIER_LIST_UNLINK,
        [this_full, flags_full, 0, 0, 0, 0, 0, 0],
    )?;
    if (flags_full & DELETE_FLAG) != 0 {
        call_full(c, BUILTIN_DELETE, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    }
    Ok(())
}

/// `void RailModifierListNode_dtor(RailModifierListNode* this, int flags)` (0x360d40): publish
/// the rail-link v-table at `+8`, unlink through `RAIL_MODIFIER_LIST_UNLINK(this, flags)` and
/// free `this` when bit 0 of the flags is set.
pub fn rail_modifier_list_node_dtor(c: &mut Cpu, this_full: u64, flags_full: u64) -> R<()> {
    let this = this_full as u32;
    wr32(c, this.wrapping_add(0x08), RAIL_MODIFIER_LIST_NODE_VTABLE);
    call_full(
        c,
        RAIL_MODIFIER_LIST_UNLINK,
        [this_full, flags_full, 0, 0, 0, 0, 0, 0],
    )?;
    if (flags_full & DELETE_FLAG) != 0 {
        call_full(c, BUILTIN_DELETE, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    }
    Ok(())
}

// --- ModObj_v03 (0x360da0). --------------------------------------------------------------------

/// `void ModObj_v03(ModObj* this)` (0x360da0): forward to the object's slot at
/// `vt+0x190` (`vt = *(this + 0xc)`) with the adjusted `this`.
pub fn mod_obj_v03(c: &mut Cpu, this_full: u64) -> R<()> {
    let this = this_full as u32;
    let vt = rd32(c, this.wrapping_add(OBJECT_VTABLE));
    let (delta, target) = vtable_slot(c, vt, MOD_OBJ_APPLY_SLOT);
    call_full(
        c,
        target,
        [sx(this.wrapping_add(delta)), 0, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

// --- Anim-object queries. ----------------------------------------------------------------------

/// `float AnimObject_v30(AnimObject* this)` (0x361068): the input at `+0` scaled by 30.0f.
pub fn anim_object_v30(c: &mut Cpu, this_full: u64) -> FpuF32 {
    // `this` is the cAnimNode: `+0` is its current time.
    let input = FpuF32(read_anim_node(c, this_full as u32, |a| {
        a.curr_time.to_bits()
    }));
    input * FpuF32(ANIM_FRAME_SCALE)
}

/// `float AnimObject_v53(AnimObject* this)` (0x361158): leave the finished word (`+8`) in `v0`;
/// `f0` is the time at `+0x10` when that word is zero, else 0.
pub fn anim_object_v53(c: &mut Cpu, this_full: u64) -> (u64, FpuF32) {
    let this = this_full as u32;
    let (complete, speed) = read_anim_object(c, this, |a| (a.complete, a.speed));
    let finished = complete as i32 as i64 as u64;
    let f0 = if complete == 0 {
        FpuF32(speed.to_bits())
    } else {
        FpuF32::ZERO
    };
    (finished, f0)
}

/// `int AnimObject_v31(AnimObject* this)` (0x361170): 1 when the time at `+0x10` is >= 0, else
/// -1 (all ones).
pub fn anim_object_v31(c: &mut Cpu, this_full: u64) -> u64 {
    let x = FpuF32(read_anim_object(c, this_full as u32, |a| a.speed).to_bits());
    if FpuF32::ZERO.le(x) { 1 } else { u64::MAX }
}

/// `void IntersectInfo_dtor_3(IntersectInfo* this, int flags)` (0x361340).
pub fn intersect_info_dtor_3(c: &mut Cpu, this_full: u64, flags_full: u64) -> R<()> {
    reset_vtable_and_delete(
        c,
        this_full,
        flags_full,
        INTERSECT_INFO_VTABLE_OFF,
        INTERSECT_INFO_VTABLE,
    )
}

/// `void AnimTeeterNode_dtor(AnimTeeterNode* this, int flags)` (0x361400): publish the
/// anim-teeter v-table at `+0x50`, call `ANIM_OBJECT_BASE_DTOR(this + 0x30, 0)` and free `this`
/// when bit 0 of the flags is set.
pub fn anim_teeter_dtor(c: &mut Cpu, this_full: u64, flags_full: u64) -> R<()> {
    let this = this_full as u32;
    wr32(
        c,
        this.wrapping_add(ANIM_TEETER_VTABLE_OFF),
        ANIM_TEETER_VTABLE,
    );
    call_full(
        c,
        ANIM_OBJECT_BASE_DTOR,
        [
            sx(this.wrapping_add(ANIM_TEETER_BASE_OFF)),
            0,
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    if (flags_full & DELETE_FLAG) != 0 {
        call_full(c, BUILTIN_DELETE, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    }
    Ok(())
}

/// `int AnimTeeter_v31(AnimTeeterNode* this)` (0x361460): 1 when the time at `+0x4` is >= 0,
/// else -1 (all ones).
pub fn anim_teeter_v31(c: &mut Cpu, this_full: u64) -> u64 {
    let x = rd_fpu(c, (this_full as u32).wrapping_add(ANIM_TEETER_TIME));
    if FpuF32::ZERO.le(x) { 1 } else { u64::MAX }
}

/// `void BoostModifier_v01(BoostModifier* this, int flags)` (0x361488).
pub fn boost_modifier_v01(c: &mut Cpu, this_full: u64, flags_full: u64) -> R<()> {
    reset_vtable_and_delete(
        c,
        this_full,
        flags_full,
        BOOST_MODIFIER_VTABLE_OFF,
        BOOST_MODIFIER_VTABLE,
    )
}

// --- Rail mesh getters. ------------------------------------------------------------------------

/// `int FloatRail_v49(FloatRail* this, int index)` (0x3615a8): the mesh word at
/// `entries[index].+0x44`, `entries = *(this + 0x70)`, stride `0x50`.
pub fn float_rail_v49(c: &mut Cpu, this_full: u64, index_full: u64) -> u64 {
    let this = this_full as u32;
    let index = index_full as u32;
    let entries = rd32(c, this.wrapping_add(RAIL_ENTRIES));
    let entry = index.wrapping_mul(FLOAT_RAIL_STRIDE).wrapping_add(entries);
    c.lw(entry.wrapping_add(FLOAT_RAIL_MESH))
}

/// `int SpringRail_v49(SpringRail* this, int index)` (0x3615c0): the mesh word at
/// `entries[index].+0x54`, `entries = *(this + 0x70)`, stride `0x60`.
pub fn spring_rail_v49(c: &mut Cpu, this_full: u64, index_full: u64) -> u64 {
    let this = this_full as u32;
    let index = index_full as u32;
    let entries = rd32(c, this.wrapping_add(RAIL_ENTRIES));
    let entry = index.wrapping_mul(SPRING_RAIL_STRIDE).wrapping_add(entries);
    c.lw(entry.wrapping_add(SPRING_RAIL_MESH))
}

/// `void PositionModifier_v01(PositionModifier* this, int flags)` (0x3618c8).
pub fn position_modifier_v01(c: &mut Cpu, this_full: u64, flags_full: u64) -> R<()> {
    reset_vtable_and_delete(c, this_full, flags_full, 0, MODIFIER_VTABLE)
}

/// `void PositionModifier_SetTransformBounds(PositionModifier* this, void* xf)` (0x361918):
/// copy the 0x20-byte box `xf` into the modifier's box (`this + 0x10`, a typed `BoundBox`).
pub fn position_modifier_set_transform_bounds(c: &mut Cpu, this_full: u64, src_full: u64) {
    let this = this_full as u32;
    set_bounds(c, this.wrapping_add(MODIFIER_BOX_AT), src_full as u32);
}

/// `void ParentModifier_v01(ParentModifier* this, int flags)` (0x361988).
pub fn parent_modifier_v01(c: &mut Cpu, this_full: u64, flags_full: u64) -> R<()> {
    reset_vtable_and_delete(c, this_full, flags_full, 0, MODIFIER_VTABLE)
}

/// `void MagnetModifier_v01(MagnetModifier* this, int flags)` (0x3619e0).
pub fn magnet_modifier_v01(c: &mut Cpu, this_full: u64, flags_full: u64) -> R<()> {
    reset_vtable_and_delete(c, this_full, flags_full, 0, MODIFIER_VTABLE)
}

/// `void MagnetModifier_SetTransformBounds(MagnetModifier* this, void* xf)` (0x361a30):
/// copy the 0x20-byte box `xf` into the modifier's box (`this + 0x20`, a typed `BoundBox`).
pub fn magnet_modifier_set_transform_bounds(c: &mut Cpu, this_full: u64, src_full: u64) {
    let this = this_full as u32;
    set_bounds(c, this.wrapping_add(MAGNET_BOX_AT), src_full as u32);
}

/// `void AvaSplineModifier_v01(AvaSplineModifier* this, int flags)` (0x361aa8).
pub fn ava_spline_modifier_v01(c: &mut Cpu, this_full: u64, flags_full: u64) -> R<()> {
    reset_vtable_and_delete(c, this_full, flags_full, 0, MODIFIER_VTABLE)
}

/// `void AvaSplineModifier_SetTransformBounds(AvaSplineModifier* this, void* xf)` (0x361ae0):
/// copy the 0x20-byte box `xf` into the modifier's box (`this + 0x10`, a typed `BoundBox`).
pub fn ava_spline_modifier_set_transform_bounds(c: &mut Cpu, this_full: u64, src_full: u64) {
    let this = this_full as u32;
    set_bounds(c, this.wrapping_add(MODIFIER_BOX_AT), src_full as u32);
}

/// `void SplineModifier_SetTransformBounds(SplineModifier* this, void* xf)` (0x361b60):
/// copy the 0x20-byte box `xf` into the modifier's box (`this + 0x10`, a typed `BoundBox`).
pub fn spline_modifier_set_transform_bounds(c: &mut Cpu, this_full: u64, src_full: u64) {
    let this = this_full as u32;
    set_bounds(c, this.wrapping_add(MODIFIER_BOX_AT), src_full as u32);
}

/// `void MultiSplineModifier_SetTransformBounds(MultiSplineModifier* this, void* xf)`
/// (0x361bf0): copy the 0x20-byte box `xf` into the first node's box (`nodes + 0x30`, a typed
/// `BoundBox`).
pub fn multi_spline_modifier_set_transform_bounds(c: &mut Cpu, this_full: u64, src_full: u64) {
    let this = this_full as u32;
    let nodes = c.read_object(this, |m: &MultiSplineModifier| m.nodes);
    set_bounds(c, nodes.wrapping_add(NODE_BOX_AT), src_full as u32);
}

/// `void RollerModifier_v01(RollerModifier* this, int flags)` (0x361c78).
pub fn roller_modifier_v01(c: &mut Cpu, this_full: u64, flags_full: u64) -> R<()> {
    reset_vtable_and_delete(c, this_full, flags_full, 0, MODIFIER_VTABLE)
}

/// `int RollerModifier_IsTransformFinished(RollerModifier* this)` (0x361cb0): 1 when the
/// radius at `+0x20` is >= 17.0f, else 0.
pub fn roller_modifier_is_transform_finished(c: &mut Cpu, this_full: u64) -> u64 {
    let x = rd_fpu(c, (this_full as u32).wrapping_add(0x20));
    if ROLLER_COMPLETE_RADIUS.le(x) { 1 } else { 0 }
}

/// `void RollerModifier_SetTransformBounds(RollerModifier* this, void* xf)` (0x361d00):
/// copy the 0x20-byte transform into `this + 0x220`.
pub fn roller_modifier_set_transform_bounds(c: &mut Cpu, this_full: u64, src_full: u64) {
    let this = this_full as u32;
    let src = src_full as u32;
    copy_quad(c, this.wrapping_add(ROLLER_BOUNDS_A), src);
    copy_quad(
        c,
        this.wrapping_add(ROLLER_BOUNDS_B),
        src.wrapping_add(0x10),
    );
}

/// `int RailMan_v11(RailManNode* this)` (0x361d78): always returns -1 (all ones).
pub fn rail_man_v11() -> u64 {
    u64::MAX
}

/// `int AnimCombo_v31(AnimComboNode* this)` (0x361d90): when the byte flag at `+0x14` is
/// zero, test the time at `+0x28`; otherwise test the time at `+0`. Returns 1 when the chosen
/// time is >= 0, else -1 (all ones).
pub fn anim_combo_v31(c: &mut Cpu, this_full: u64) -> u64 {
    let this = this_full as u32;
    let flag = c.lb(this.wrapping_add(ANIM_COMBO_FLAG));
    let x = if flag == 0 {
        let speed = read_anim_object(c, this.wrapping_add(ANIM_COMBO_OBJECT), |a| a.speed);
        FpuF32(speed.to_bits())
    } else {
        rd_fpu(c, this.wrapping_add(ANIM_INPUT))
    };
    if FpuF32::ZERO.le(x) { 1 } else { u64::MAX }
}

/// `void AnimDeltaNode_dtor(AnimDeltaNode* this, int flags)` (0x361de0): publish the
/// anim-delta v-table at `+0x3c` and call `ANIM_OBJECT_DTOR(this, flags)`.
pub fn anim_delta_dtor(c: &mut Cpu, this_full: u64, flags_full: u64) -> R<()> {
    let this = this_full as u32;
    wr32(
        c,
        this.wrapping_add(ANIM_DELTA_VTABLE_OFF),
        ANIM_DELTA_VTABLE,
    );
    call_full(
        c,
        ANIM_OBJECT_DTOR,
        [this_full, flags_full, 0, 0, 0, 0, 0, 0],
    )?;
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

fn done_f0(c: &mut Cpu, ra: u64, r: R<FpuF32>) {
    if let Ok(v) = r {
        c.f[0] = v.0;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_v0_f0(c: &mut Cpu, ra: u64, r: R<(u64, FpuF32)>) {
    if let Ok((v, f)) = r {
        c.g[V0][0] = v;
        c.f[0] = f.0;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_tex_flip_modifier_ctor_2(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = tex_flip_modifier_ctor_2(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_tex_flip_modifier_update(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = tex_flip_modifier_update(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_tex_flip_modifier_save(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = tex_flip_modifier_save(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_uv_scroll_modifier_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = uv_scroll_modifier_ctor(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, Ok(v));
}

fn a_uv_scroll_modifier_ctor_2(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = uv_scroll_modifier_ctor_2(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_uv_scroll_modifier_update(c: &mut Cpu) {
    let ra = c.g[RA][0];
    uv_scroll_modifier_update(c, arg64(c, 0));
    done_void(c, ra, Ok(()));
}

fn a_game_process_v11(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = game_process_v11();
    done_u64(c, ra, Ok(v));
}

fn a_typed_process_is_type(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = typed_process_is_type(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, Ok(v));
}

fn a_sync_process_id_less_equal(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = sync_process_id_less_equal(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_world_obj_update(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = world_obj_update(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_roller_modifier_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = roller_modifier_dtor(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_boost_modifier_base_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = boost_modifier_base_dtor(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_modifier_list_node_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = modifier_list_node_dtor(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_rail_modifier_list_node_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = rail_modifier_list_node_dtor(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_mod_obj_v03(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = mod_obj_v03(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_anim_object_v30(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = anim_object_v30(c, arg64(c, 0));
    done_f0(c, ra, Ok(v));
}

fn a_anim_object_v53(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = anim_object_v53(c, arg64(c, 0));
    done_v0_f0(c, ra, Ok(v));
}

fn a_anim_object_v31(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = anim_object_v31(c, arg64(c, 0));
    done_u64(c, ra, Ok(v));
}

fn a_intersect_info_dtor_3(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = intersect_info_dtor_3(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_anim_teeter_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = anim_teeter_dtor(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_anim_teeter_v31(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = anim_teeter_v31(c, arg64(c, 0));
    done_u64(c, ra, Ok(v));
}

fn a_boost_modifier_v01(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = boost_modifier_v01(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_float_rail_v49(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = float_rail_v49(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, Ok(v));
}

fn a_spring_rail_v49(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = spring_rail_v49(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, Ok(v));
}

fn a_position_modifier_v01(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = position_modifier_v01(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_position_modifier_set_transform_bounds(c: &mut Cpu) {
    let ra = c.g[RA][0];
    position_modifier_set_transform_bounds(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, Ok(()));
}

fn a_parent_modifier_v01(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = parent_modifier_v01(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_magnet_modifier_v01(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = magnet_modifier_v01(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_magnet_modifier_set_transform_bounds(c: &mut Cpu) {
    let ra = c.g[RA][0];
    magnet_modifier_set_transform_bounds(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, Ok(()));
}

fn a_ava_spline_modifier_v01(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ava_spline_modifier_v01(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_ava_spline_modifier_set_transform_bounds(c: &mut Cpu) {
    let ra = c.g[RA][0];
    ava_spline_modifier_set_transform_bounds(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, Ok(()));
}

fn a_spline_modifier_set_transform_bounds(c: &mut Cpu) {
    let ra = c.g[RA][0];
    spline_modifier_set_transform_bounds(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, Ok(()));
}

fn a_multi_spline_modifier_set_transform_bounds(c: &mut Cpu) {
    let ra = c.g[RA][0];
    multi_spline_modifier_set_transform_bounds(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, Ok(()));
}

fn a_roller_modifier_v01(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = roller_modifier_v01(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_roller_modifier_is_transform_finished(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = roller_modifier_is_transform_finished(c, arg64(c, 0));
    done_u64(c, ra, Ok(v));
}

fn a_roller_modifier_set_transform_bounds(c: &mut Cpu) {
    let ra = c.g[RA][0];
    roller_modifier_set_transform_bounds(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, Ok(()));
}

fn a_rail_man_v11(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = rail_man_v11();
    done_u64(c, ra, Ok(v));
}

fn a_anim_combo_v31(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = anim_combo_v31(c, arg64(c, 0));
    done_u64(c, ra, Ok(v));
}

fn a_anim_delta_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = anim_delta_dtor(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0035_f1a8,
        a_tex_flip_modifier_ctor_2,
        "TexFlipModifier_ctor_2",
    ),
    (
        0x0035_f410,
        a_tex_flip_modifier_update,
        "TexFlipModifier_Update",
    ),
    (
        0x0035_f688,
        a_tex_flip_modifier_save,
        "TexFlipModifier_Save",
    ),
    (
        0x0035_f6e8,
        a_uv_scroll_modifier_ctor,
        "UVScrollModifier_ctor",
    ),
    (
        0x0035_f788,
        a_uv_scroll_modifier_ctor_2,
        "UVScrollModifier_ctor_2",
    ),
    (
        0x0035_f7d0,
        a_uv_scroll_modifier_update,
        "UVScrollModifier_Update",
    ),
    (0x0036_0768, a_game_process_v11, "GameProcess_v11"),
    (0x0036_07a0, a_typed_process_is_type, "TypedProcess_IsType"),
    (
        0x0036_0800,
        a_sync_process_id_less_equal,
        "SyncProcess_IdLessEqual",
    ),
    (0x0036_08e8, a_world_obj_update, "WorldObj_Update"),
    (0x0036_0b00, a_roller_modifier_dtor, "RollerModifier_dtor"),
    (
        0x0036_0c28,
        a_boost_modifier_base_dtor,
        "BoostModifier_BaseDtor",
    ),
    (
        0x0036_0c98,
        a_modifier_list_node_dtor,
        "ModifierListNode_dtor",
    ),
    (
        0x0036_0d40,
        a_rail_modifier_list_node_dtor,
        "RailModifierListNode_dtor",
    ),
    (0x0036_0da0, a_mod_obj_v03, "ModObj_v03"),
    (0x0036_1068, a_anim_object_v30, "AnimObject_v30"),
    (0x0036_1158, a_anim_object_v53, "AnimObject_v53"),
    (0x0036_1170, a_anim_object_v31, "AnimObject_v31"),
    (0x0036_1340, a_intersect_info_dtor_3, "IntersectInfo_dtor_3"),
    (0x0036_1400, a_anim_teeter_dtor, "AnimTeeter_dtor"),
    (0x0036_1460, a_anim_teeter_v31, "AnimTeeter_v31"),
    (0x0036_1488, a_boost_modifier_v01, "BoostModifier_v01"),
    (0x0036_15a8, a_float_rail_v49, "FloatRail_v49"),
    (0x0036_15c0, a_spring_rail_v49, "SpringRail_v49"),
    (0x0036_18c8, a_position_modifier_v01, "PositionModifier_v01"),
    (
        0x0036_1918,
        a_position_modifier_set_transform_bounds,
        "PositionModifier_SetTransformBounds",
    ),
    (0x0036_1988, a_parent_modifier_v01, "ParentModifier_v01"),
    (0x0036_19e0, a_magnet_modifier_v01, "MagnetModifier_v01"),
    (
        0x0036_1a30,
        a_magnet_modifier_set_transform_bounds,
        "MagnetModifier_SetTransformBounds",
    ),
    (
        0x0036_1aa8,
        a_ava_spline_modifier_v01,
        "AvaSplineModifier_v01",
    ),
    (
        0x0036_1ae0,
        a_ava_spline_modifier_set_transform_bounds,
        "AvaSplineModifier_SetTransformBounds",
    ),
    (
        0x0036_1b60,
        a_spline_modifier_set_transform_bounds,
        "SplineModifier_SetTransformBounds",
    ),
    (
        0x0036_1bf0,
        a_multi_spline_modifier_set_transform_bounds,
        "MultiSplineModifier_SetTransformBounds",
    ),
    (0x0036_1c78, a_roller_modifier_v01, "RollerModifier_v01"),
    (
        0x0036_1cb0,
        a_roller_modifier_is_transform_finished,
        "RollerModifier_IsTransformFinished",
    ),
    (
        0x0036_1d00,
        a_roller_modifier_set_transform_bounds,
        "RollerModifier_SetTransformBounds",
    ),
    (0x0036_1d78, a_rail_man_v11, "RailMan_v11"),
    (0x0036_1d90, a_anim_combo_v31, "AnimCombo_v31"),
    (0x0036_1de0, a_anim_delta_dtor, "AnimDelta_dtor"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::Cpu;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};
    use ssx3_ee_rt::cpu::sx;

    const MULTI_SPLINE_SUB: u32 = 0x3c;

    /// This module's gate word and magic (`target/gate/native/n22/gates.tsv` row `railmodifier_2`).
    const GATE: u32 = DATA + 0x2d40;
    const MAGIC: u32 = 0x5e22_0025;

    /// Fixture range for this module: DATA + 0x300000 .. DATA + 0x320000.
    const F: u32 = DATA + 0x30_0000;
    const RESULT: u32 = F;
    const CFG: u32 = F + 0x100;
    const CFG_MUT_PTR: u32 = CFG + 0x00;
    const CFG_MUT_NEW: u32 = CFG + 0x04;
    const CFG_MUT_ON: u32 = CFG + 0x08;
    const CLOCK: u32 = F + 0x800;

    fn put16(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
    }

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    fn f(v: f32) -> u32 {
        v.to_bits()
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

    fn set_slot(c: &mut Cpu, vt: u32, off: u32, delta: i16, target: u32) {
        put16(c, vt.wrapping_add(off), delta as u16);
        put32(c, vt.wrapping_add(off + 4), target);
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    macro_rules! gated_fake {
        ($name:ident, $module:ident, $generated:ident, $target:expr) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c, prev_cell($name), ssx3_ee::$module::$generated);
                }
                let ra = c.g[RA][0] as u32;
                fakes::fake(c, $target, ra);
            }
        };
    }

    gated_fake!(
        fake_tex_flip_init,
        s12,
        f_0035f218__generated,
        TEX_FLIP_INIT
    );
    gated_fake!(
        fake_tex_flip_set_frame,
        s12,
        f_0035f378__generated,
        TEX_FLIP_SET_FRAME
    );
    gated_fake!(fake_rand_next, s10, f_003177f0__generated, RAND_NEXT);
    gated_fake!(
        fake_modifier_unlink,
        s11,
        f_00345760__generated,
        MODIFIER_LIST_UNLINK
    );
    gated_fake!(
        fake_rail_unlink,
        s11,
        f_0035b6d0__generated,
        RAIL_MODIFIER_LIST_UNLINK
    );
    gated_fake!(
        fake_anim_base_dtor,
        s11,
        f_0034dba8__generated,
        ANIM_OBJECT_BASE_DTOR
    );
    gated_fake!(
        fake_anim_object_dtor,
        s11,
        f_00341cf0__generated,
        ANIM_OBJECT_DTOR
    );
    gated_fake!(
        fake_builtin_delete,
        s10,
        f_00317e50__generated,
        BUILTIN_DELETE
    );

    /// The `miss` hook used by fixtures that repoint a v-table inside a fake callee:
    /// log the call as `fakes::fake_call` does, then apply the CFG-specified pointer rewrite so
    /// the caller's v-table re-read sees the second table.
    fn miss_mutate(c: &mut Cpu, target: u32) {
        fakes::fake_call(c, target);
        if c.bus.read32(CFG_MUT_ON) != 0 {
            let ptr = c.bus.read32(CFG_MUT_PTR);
            let new = c.bus.read32(CFG_MUT_NEW);
            c.bus.write32(ptr, new);
        }
    }

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            use std::ptr::addr_of_mut;
            macro_rules! install {
                ($module:ident, $slot:ident, $fake:ident) => {
                    hook(
                        addr_of_mut!(ssx3_ee::$module::$slot),
                        $fake,
                        prev_cell($fake),
                    );
                };
            }
            install!(s12, OVERRIDE_0035F218, fake_tex_flip_init);
            install!(s12, OVERRIDE_0035F378, fake_tex_flip_set_frame);
            install!(s10, OVERRIDE_003177F0, fake_rand_next);
            install!(s11, OVERRIDE_00345760, fake_modifier_unlink);
            install!(s11, OVERRIDE_0035B6D0, fake_rail_unlink);
            install!(s11, OVERRIDE_0034DBA8, fake_anim_base_dtor);
            install!(s11, OVERRIDE_00341CF0, fake_anim_object_dtor);
            install!(s10, OVERRIDE_00317E50, fake_builtin_delete);
        });
        c.bus.write32(GATE, MAGIC);
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        for i in 0..(0x40u32 / 4) {
            put32(c, CFG + 4 * i, 0);
        }
        put64(c, RESULT, 0);
        put32(c, RESULT + 8, 0);
        arm(c);
        r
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

    macro_rules! pair_f0 {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                let v = c.f[0];
                c.bus.write32(RESULT, v);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
                let v = c.f[0];
                c.bus.write32(RESULT, v);
            }
        };
    }

    macro_rules! pair_v0_f0 {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                let v = c.g[V0][0];
                let f = c.f[0];
                c.bus.write64(RESULT, v);
                c.bus.write32(RESULT + 8, f);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
                let v = c.g[V0][0];
                let f = c.f[0];
                c.bus.write64(RESULT, v);
                c.bus.write32(RESULT + 8, f);
            }
        };
    }

    // --- TexFlipModifier_ctor_2 (0x35f1a8). ----------------------------------------------------
    // Branches: both v-table slots called with signed deltas; the object's v-table is rewritten
    // by the first fake call and re-read for the second; `Init` receives the whole incoming
    // self; the whole incoming self is returned.

    pair_u64!(
        old_tex_flip_ctor_2,
        new_tex_flip_ctor_2,
        ssx3_ee::s12::f_0035f1a8__generated,
        a_tex_flip_modifier_ctor_2
    );

    #[test]
    fn tex_flip_modifier_ctor_2_boundary() {
        const ENTRY: u32 = 0x0035_f1a8;
        fakes::boundary(old_tex_flip_ctor_2, new_tex_flip_ctor_2, 72, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            let this = F + 0x1000;
            let obj = F + 0x2000;
            let vt1 = F + 0x3000;
            let vt2 = F + 0x4000;
            fill(c, &mut r, this, 0x40 / 4);
            fill(c, &mut r, obj, 0x20 / 4);
            fill(c, &mut r, vt1, 0x40 / 4);
            fill(c, &mut r, vt2, 0x40 / 4);
            put32(c, obj, vt1);
            set_slot(
                c,
                vt1,
                TEX_FLIP_V02_SLOT,
                delta_for(seed, &mut r),
                fakes::FAKE,
            );
            set_slot(
                c,
                vt2,
                TEX_FLIP_V03_SLOT,
                delta_for(seed / 2, &mut r),
                fakes::FAKE,
            );
            put32(c, CFG_MUT_ON, 1);
            put32(c, CFG_MUT_PTR, obj);
            put32(c, CFG_MUT_NEW, vt2);
            c.hooks.miss = miss_mutate;
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | obj as u64;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- TexFlipModifier_Update (0x35f410). ---------------------------------------------------
    // Branches: speed <= 0 / positive; accumulator < 1 / >= 1; mode 0 forward increment with and
    // without wrap and backward decrement with and without wrap; mode 1 rate conversion (signed
    // deltas); mode 2 random-rate path with the gated BXrand and increment wrap; mode 3 no-op;
    // SetFrame always called with the sign-extended index and whole self; negative and high-bit
    // count/index edge values.

    pair_void!(
        old_tex_flip_update,
        new_tex_flip_update,
        ssx3_ee::s12::f_0035f410__generated,
        a_tex_flip_modifier_update
    );

    #[test]
    fn tex_flip_modifier_update_boundary() {
        const ENTRY: u32 = 0x0035_f410;
        fakes::boundary(old_tex_flip_update, new_tex_flip_update, 192, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            let this = F + 0x1000;
            let app = F + 0x2000;
            fill(c, &mut r, this, 0x40 / 4);
            put32(c, GAME_GP.wrapping_add(GP_APPMAN_PTR), app);
            put32(
                c,
                app.wrapping_add(APPMAN_RATE),
                [30u32, 60, 120, 24, 0][(seed / 3) as usize % 5],
            );
            let speed = match seed % 10 {
                0 => 0,
                1 => 0x8000_0000, // -0.0
                2 => 0xbf80_0000, // -1.0
                3 => 0x0000_0001, // denormal -> zero key
                _ => f(0.25 + ((seed % 7) as f32) * 0.25),
            };
            put32(c, this.wrapping_add(TEX_FLIP_SPEED), speed);
            let acc = match (seed / 5) % 5 {
                0 => 0.0,
                1 => 0.25,
                2 => 0.75,
                3 => 1.5,
                _ => 3.0,
            };
            put32(c, this.wrapping_add(TEX_FLIP_ACC), f(acc));
            put32(
                c,
                this.wrapping_add(TEX_FLIP_MODE),
                [0u32, 1, 2, 3, 0xffff_ffff, 0][(seed / 2) as usize % 6],
            );
            put32(
                c,
                this.wrapping_add(TEX_FLIP_DIRECTION),
                if (seed / 7) % 2 == 0 {
                    0
                } else {
                    1 + (seed % 5)
                },
            );
            let count = [0u32, 1, 4, 4, 8, 0xffff_ffff][(seed / 11) as usize % 6];
            put32(c, this.wrapping_add(TEX_FLIP_COUNT), count);
            let index = match (seed / 13) % 5 {
                0 => 0,
                1 => 1,
                2 => count.wrapping_sub(1),
                3 => count,
                _ => 0x8000_0000,
            };
            put32(c, this.wrapping_add(TEX_FLIP_INDEX), index);
            put32(
                c,
                this.wrapping_add(TEX_FLIP_BASE_SPEED),
                if seed % 3 == 0 {
                    r.edge_f32()
                } else {
                    r.f32(2.0)
                },
            );
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- TexFlipModifier_Save (0x35f688). -----------------------------------------------------
    // Branches: both stream slots called with signed deltas; the stream v-table is rewritten by
    // the first fake call and re-read for the second; whole lanes reach the first call, the
    // sign-extended field reaches the second.

    pair_void!(
        old_tex_flip_save,
        new_tex_flip_save,
        ssx3_ee::s12::f_0035f688__generated,
        a_tex_flip_modifier_save
    );

    #[test]
    fn tex_flip_modifier_save_boundary() {
        const ENTRY: u32 = 0x0035_f688;
        fakes::boundary(old_tex_flip_save, new_tex_flip_save, 72, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            let this = F + 0x1000;
            let stream = F + 0x2000;
            let vt1 = F + 0x3000;
            let vt2 = F + 0x4000;
            fill(c, &mut r, this, 0x40 / 4);
            fill(c, &mut r, stream, 0x40 / 4);
            fill(c, &mut r, vt1, 0x40 / 4);
            fill(c, &mut r, vt2, 0x40 / 4);
            put32(c, stream, vt1);
            set_slot(
                c,
                vt1,
                STREAM_SAVE_SLOT,
                delta_for(seed, &mut r),
                fakes::FAKE,
            );
            set_slot(
                c,
                vt2,
                STREAM_SAVE_GROUP_SLOT,
                delta_for(seed / 2, &mut r),
                fakes::FAKE,
            );
            put32(c, this.wrapping_add(TEX_FLIP_FRAME_DATA), r.next_u32());
            put32(c, CFG_MUT_ON, 1);
            put32(c, CFG_MUT_PTR, stream);
            put32(c, CFG_MUT_NEW, vt2);
            c.hooks.miss = miss_mutate;
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | stream as u64;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- The UV scroller as a live object. -----------------------------------------------------

    /// Half of the time a live scroller at `at` (with the words it holds now), whose block then
    /// holds other words.
    fn uv_maybe_live(c: &mut Cpu, r: &mut Rng, at: u32) {
        if r.next_u32() % 2 == 0 {
            c.object::<UvScrollModifier>(at);
            fill(c, r, at, UvScrollModifier::SIZE / 4);
        }
    }

    /// The old bodies work on the block: they get the live scroller's words.
    fn uv_released(c: &mut Cpu, body: GuestFn) {
        c.release_object(c.g[A0][0] as u32);
        body(c);
    }

    /// The stream of `UVScrollModifier_ctor_2`: it writes `a2` bytes to `a1`.
    fn miss_stream_fills(c: &mut Cpu, target: u32) {
        let (to, len) = (c.g[A1][0] as u32, c.g[A2][0] as u32);
        assert!(
            c.live_object::<UvScrollModifier>(to).is_none(),
            "the block belongs to the stream now"
        );
        for off in (0..len).step_by(4) {
            put32(c, to.wrapping_add(off), 0x5eed_0000 + off);
        }
        fakes::fake_call(c, target);
    }

    // --- UVScrollModifier_ctor (0x35f6e8). ----------------------------------------------------
    // Leaf (no guest calls). Branches: none; rate values 30/60/120/240, random descriptor words
    // and edge floats, high halves on both pointer lanes.

    pair_u64!(
        old_uv_ctor,
        new_uv_ctor,
        |c: &mut Cpu| uv_released(c, ssx3_ee::s12::f_0035f6e8__generated),
        a_uv_scroll_modifier_ctor
    );

    #[test]
    fn uv_scroll_modifier_ctor_boundary() {
        const ENTRY: u32 = 0x0035_f6e8;
        fakes::boundary_mapped(
            old_uv_ctor,
            new_uv_ctor,
            96,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                let this = F + 0x1000;
                let desc = F + 0x2000;
                fill(c, &mut r, this, 0x60 / 4);
                fill(c, &mut r, desc, 0x40 / 4);
                put32(c, GAME_GP.wrapping_add(GP_APPMAN_PTR), CLOCK);
                put32(
                    c,
                    CLOCK.wrapping_add(APPMAN_RATE),
                    [30u32, 60, 120, 240][(seed / 2) as usize % 4],
                );
                put32(c, desc.wrapping_add(UV_DESC_MODE), r.next_u32());
                for off in [
                    UV_DESC_U,
                    UV_DESC_V,
                    UV_DESC_DU,
                    UV_DESC_DV,
                    UV_DESC_CYCLE,
                    UV_DESC_DELAY,
                    UV_DESC_PHASE_STEP,
                    UV_DESC_AXIS,
                    UV_DESC_AXIS_Y,
                    UV_DESC_AXIS_Z,
                ] {
                    let v = if seed % 3 == 0 {
                        r.edge_f32()
                    } else {
                        r.next_u32()
                    };
                    put32(c, desc.wrapping_add(off), v);
                }
                uv_maybe_live(c, &mut r, this);
                c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | desc as u64;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- UVScrollModifier_ctor_2 (0x35f788). -------------------------------------------------
    // Branches: none; slot 2 of the stream's v-table called with signed deltas, whole incoming
    // self lane, `a2 = 0x50`, and the whole lane returned.

    pair_u64!(
        old_uv_ctor_2,
        new_uv_ctor_2,
        |c: &mut Cpu| uv_released(c, ssx3_ee::s12::f_0035f788__generated),
        a_uv_scroll_modifier_ctor_2
    );

    #[test]
    fn uv_scroll_modifier_ctor_2_boundary() {
        const ENTRY: u32 = 0x0035_f788;
        fakes::boundary(old_uv_ctor_2, new_uv_ctor_2, 64, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            let this = F + 0x1000;
            let stream = F + 0x2000;
            let vt = F + 0x3000;
            fill(c, &mut r, this, 0x60 / 4);
            fill(c, &mut r, stream, 0x40 / 4);
            fill(c, &mut r, vt, 0x40 / 4);
            put32(c, stream, vt);
            set_slot(
                c,
                vt,
                UV_STREAM_CTOR_SLOT,
                delta_for(seed, &mut r),
                fakes::FAKE,
            );
            uv_maybe_live(c, &mut r, this);
            c.hooks.miss = miss_stream_fills;
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | stream as u64;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- UVScrollModifier_Update (0x35f7d0). -------------------------------------------------
    // Leaf (no guest calls). Branches: early return (cycle <= 0 and delay <= 0); delay wait with
    // and without start (cycle positive / non-positive); phase-step zero and non-zero with wrap;
    // cycle end with pause (delay > 0), without pause, and with velocity reversal in modes 2/6;
    // normal vs mode 6 ramp (negative and non-negative du, first and second half); U wrap above
    // +1, below -1 and in range; V wrap above +1, below -1 and in range; 60 Hz rate.

    pair_void!(
        old_uv_update,
        new_uv_update,
        |c: &mut Cpu| uv_released(c, ssx3_ee::s12::f_0035f7d0__generated),
        a_uv_scroll_modifier_update
    );

    #[test]
    fn uv_scroll_modifier_update_boundary() {
        const ENTRY: u32 = 0x0035_f7d0;
        fakes::boundary_mapped(
            old_uv_update,
            new_uv_update,
            320,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                put32(c, GAME_GP.wrapping_add(GP_APPMAN_PTR), CLOCK);
                put32(c, CLOCK.wrapping_add(APPMAN_RATE), 60);
                put32(c, GAME_GP.wrapping_sub(GP_UV_WRAP_BACK), f(1.0));
                let m = F + 0x1000 + 4 * (seed % 2);
                fill(c, &mut r, m, 0x48 / 4);
                let cycle = pick(&mut r, &[0.0f32, 1.0, 0.5, 2.0, -1.0], (seed / 2) as usize);
                let delay = pick(&mut r, &[0.0f32, 0.5, -1.0, 3.0, 0.01], (seed / 3) as usize);
                let time = pick(&mut r, &[0.0f32, 0.2, 0.6, 1.0, 1.5], (seed / 5) as usize)
                    * cycle.abs().max(0.5);
                put32(c, m, [0u32, 2, 6, 6, 1, 3, 5][(seed / 11) as usize % 7]);
                put32(c, m + 0x08, f(cycle));
                put32(c, m + 0x04, f(time));
                put32(c, m + 0x0c, f(delay));
                put32(c, m + 0x10, r.edge_f32());
                let phase_step = match (seed / 7) % 4 {
                    0 => 0.0,
                    1 => 0.5,
                    2 => 1.0,
                    _ => 2.0,
                };
                put32(c, m + 0x14, f(phase_step));
                put32(
                    c,
                    m + 0x30,
                    f(pick(
                        &mut r,
                        &[0.0f32, 0.5, 1.5, -1.5, -1.0, 1.0],
                        (seed / 17) as usize,
                    )),
                );
                put32(
                    c,
                    m + 0x34,
                    f(pick(
                        &mut r,
                        &[0.0f32, 0.5, 1.5, -1.5, -1.0, 1.0],
                        (seed / 19) as usize,
                    )),
                );
                put32(
                    c,
                    m + 0x38,
                    f(pick(
                        &mut r,
                        &[0.0f32, 0.3, -0.3, 2.5, -2.5, 1.0],
                        (seed / 13) as usize,
                    )),
                );
                put32(
                    c,
                    m + 0x3c,
                    f(pick(
                        &mut r,
                        &[0.0f32, 0.3, -0.3, 2.5, -2.5, 1.0],
                        (seed / 23) as usize,
                    )),
                );
                put32(
                    c,
                    m + 0x40,
                    if (seed / 29) % 3 == 0 {
                        0
                    } else {
                        1 + (seed % 3)
                    },
                );
                uv_maybe_live(c, &mut r, m);
                c.g[A0][0] = high_bits(&mut r, seed) | m as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// The game's own case, which the generated body cannot check (it knows 60 Hz only): a live
    /// scroller of mode 5 at 120 ticks a second, in the middle of its cycle, both speeds set, over
    /// a block that holds other words. A tick is 1/120 s and moves the offset half as far.
    #[test]
    fn uv_scroll_modifier_update_at_120_hz() {
        let mut c = crate::difftest::fresh();
        prepare(&mut c, 0, 0x0035_f7d0);
        ssx3_game_base::tick::set_for_test(&mut c, 120);
        put32(
            &mut c,
            GAME_GP.wrapping_sub(GP_UV_WRAP_BACK),
            1.0f32.to_bits(),
        );
        let at = F + 0x1000;
        let word = FpuF32::from_f32;
        let m = c.object::<UvScrollModifier>(at);
        (m.mode, m.running) = (5, 1);
        (m.time, m.time_on, m.time_off) = (word(0.25), word(10.0), FpuF32::ZERO);
        (m.angle, m.angle_step) = (FpuF32::ZERO, FpuF32::ZERO);
        (m.u, m.v) = (word(0.125), word(-0.25));
        (m.scroll_u, m.scroll_v) = (word(0.5), word(-0.125));
        for off in (0..UvScrollModifier::SIZE).step_by(4) {
            put32(&mut c, at + off, 0x5eed_0000 | off);
        }
        c.g[A0][0] = at as u64;
        a_uv_scroll_modifier_update(&mut c);
        let step = FpuF32::ONE.div(word(120.0));
        let m = c.live_object::<UvScrollModifier>(at).expect("still live");
        assert_eq!(m.time, word(0.25) + step);
        assert_eq!((m.u, m.v), (word(0.375), word(-0.3125)));
        assert_eq!((m.scroll_u, m.scroll_v), (word(0.5), word(-0.125)));
        assert_eq!((m.mode, m.running), (5, 1));
        assert_eq!(
            c.bus.read32(at + 0x30),
            0x5eed_0030,
            "the block is not written"
        );
    }

    /// An allocation that failed (the game goes on with a null modifier): the words land where the
    /// old body put them, and no object is made there.
    #[test]
    fn a_null_uv_scroller_is_not_adopted() {
        let mut c = crate::difftest::fresh();
        prepare(&mut c, 0, 0x0035_f6e8);
        ssx3_game_base::tick::set_for_test(&mut c, 60);
        uv_scroll_modifier_ctor(&mut c, 0, (F + 0x2000) as u64);
        assert!(c.live_object::<UvScrollModifier>(0).is_none());
        assert_eq!(c.bus.read32(0x40), 1);
    }

    fn pick(r: &mut Rng, vals: &[f32], n: usize) -> f32 {
        let _ = r;
        vals[n % vals.len()]
    }

    // --- GameProcess_v11 (0x360768). ---------------------------------------------------------
    // Leaf: no branches; returns all ones.

    pair_u64!(
        old_game_process,
        new_game_process,
        ssx3_ee::s12::f_00360768__generated,
        a_game_process_v11
    );

    #[test]
    fn game_process_v11_boundary() {
        const ENTRY: u32 = 0x0036_0768;
        fakes::boundary_mapped(
            old_game_process,
            new_game_process,
            32,
            &|c, seed| {
                let _ = prepare(c, seed, ENTRY);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- TypedProcess_IsType (0x3607a0). -----------------------------------------------------
    // Leaf. Branches: type tag (signed short) equal to the whole sign-extended type lane
    // (returns 1), and differing in the low or high word (returns 0), including negative tags.

    pair_u64!(
        old_is_type,
        new_is_type,
        ssx3_ee::s12::f_003607a0__generated,
        a_typed_process_is_type
    );

    #[test]
    fn typed_process_is_type_boundary() {
        const ENTRY: u32 = 0x0036_07a0;
        fakes::boundary_mapped(
            old_is_type,
            new_is_type,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                let this = F + 0x1000;
                fill(c, &mut r, this, 0x20 / 4);
                let tag = (r.next_u32() & 0xffff) as u16;
                put16(c, this.wrapping_add(TYPED_PROCESS_TYPE), tag);
                let canonical = sx(tag as i16 as i32 as u32);
                let ty = match seed % 5 {
                    0 => canonical,
                    1 => canonical ^ (1u64 << 32),
                    2 => canonical ^ 1,
                    3 => 0x0000_0001_0000_0000,
                    _ => full64(&mut r),
                };
                c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
                c.g[A1][0] = ty;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- SyncProcess_IdLessEqual (0x360800). -------------------------------------------------
    // Branches: virtual GetId slot called with signed deltas; result >= limit (returns 1) and
    // result < limit (returns 0), with limit 0, -1 (sign-extended huge), positive and high-bit
    // words; whole 64-bit compare.

    pair_u64!(
        old_id_le,
        new_id_le,
        ssx3_ee::s12::f_00360800__generated,
        a_sync_process_id_less_equal
    );

    #[test]
    fn sync_process_id_less_equal_boundary() {
        const ENTRY: u32 = 0x0036_0800;
        fakes::boundary(old_id_le, new_id_le, 80, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            let this = F + 0x1000;
            let obj = F + 0x2000;
            let vt = F + 0x3000;
            fill(c, &mut r, this, 0x40 / 4);
            fill(c, &mut r, obj, 0x20 / 4);
            fill(c, &mut r, vt, 0x80 / 4);
            put32(c, obj.wrapping_add(SYNC_PROCESS_VTABLE), vt);
            set_slot(
                c,
                vt,
                OBJECT_GET_ID_SLOT,
                delta_for(seed, &mut r),
                fakes::FAKE,
            );
            let limit = match seed % 6 {
                0 => 0,
                1 => 0x0080_0001,
                2 => 0x7fff_ffff,
                3 => 0xffff_ffff,
                _ => r.next_u32(),
            };
            put32(c, this.wrapping_add(SYNC_PROCESS_ID), limit);
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | obj as u64;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- WorldObj_Update (0x3608e8). ----------------------------------------------------------
    // Branches: none; virtual update slot called with signed deltas and adjusted receiver.

    pair_void!(
        old_world_update,
        new_world_update,
        ssx3_ee::s12::f_003608e8__generated,
        a_world_obj_update
    );

    #[test]
    fn world_obj_update_boundary() {
        const ENTRY: u32 = 0x0036_08e8;
        fakes::boundary(old_world_update, new_world_update, 64, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            let this = F + 0x1000;
            let vt = F + 0x3000;
            fill(c, &mut r, this, 0x40 / 4);
            fill(c, &mut r, vt, 0x100 / 4);
            put32(c, this.wrapping_add(OBJECT_VTABLE), vt);
            set_slot(
                c,
                vt,
                WORLD_OBJ_UPDATE_SLOT,
                delta_for(seed, &mut r),
                fakes::FAKE,
            );
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- Shared destructor fixture. ------------------------------------------------------------
    fn destructor_fixture(c: &mut Cpu, seed: u32, entry: u32, off: u32, this_size: u32) {
        let mut r = prepare(c, seed, entry);
        let this = F + 0x1000;
        fill(c, &mut r, this, this_size / 4);
        let flags = match seed % 8 {
            0 => 0,
            1 => 1,
            2 => 2,
            3 => 3,
            4 => 0xffff_ffff_ffff_fffe,
            5 => 0x0000_0001_0000_0000,
            6 => 0x0000_0001_0000_0001,
            _ => full64(&mut r) | 1,
        };
        // Keep a v-table word in the target slot so the republish store is observable.
        put32(c, this.wrapping_add(off), r.next_u32());
        c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
        c.g[A1][0] = flags;
        c.g[A2][0] = full64(&mut r);
        c.g[A3][0] = full64(&mut r);
    }

    // --- RollerModifier_dtor (0x360b00). -----------------------------------------------------
    // Branches: flags bit 0 clear (vtable only) and set (vtable + delete); vtable at +0.

    pair_void!(
        old_roller_dtor,
        new_roller_dtor,
        ssx3_ee::s12::f_00360b00__generated,
        a_roller_modifier_dtor
    );

    #[test]
    fn roller_modifier_dtor_boundary() {
        const ENTRY: u32 = 0x0036_0b00;
        fakes::boundary(old_roller_dtor, new_roller_dtor, 48, &|c, seed| {
            destructor_fixture(c, seed, ENTRY, 0, 0x20);
        });
    }

    // --- BoostModifier_BaseDtor (0x360c28). --------------------------------------------------
    // Branches: flags bit 0 clear/set; vtable at +4.

    pair_void!(
        old_boost_base_dtor,
        new_boost_base_dtor,
        ssx3_ee::s12::f_00360c28__generated,
        a_boost_modifier_base_dtor
    );

    #[test]
    fn boost_modifier_base_dtor_boundary() {
        const ENTRY: u32 = 0x0036_0c28;
        fakes::boundary(old_boost_base_dtor, new_boost_base_dtor, 48, &|c, seed| {
            destructor_fixture(c, seed, ENTRY, BOOST_MODIFIER_VTABLE_OFF, 0x20);
        });
    }

    // --- ModifierListNode_dtor (0x360c98). ---------------------------------------------------
    // Branches: flags bit 0 clear/set; vtable at +8, unlink always, delete when set; whole flags
    // forwarded to unlink.

    pair_void!(
        old_mod_list_dtor,
        new_mod_list_dtor,
        ssx3_ee::s12::f_00360c98__generated,
        a_modifier_list_node_dtor
    );

    #[test]
    fn modifier_list_node_dtor_boundary() {
        const ENTRY: u32 = 0x0036_0c98;
        fakes::boundary(old_mod_list_dtor, new_mod_list_dtor, 48, &|c, seed| {
            destructor_fixture(c, seed, ENTRY, 0x08, 0x20);
        });
    }

    // --- RailModifierListNode_dtor (0x360d40). -----------------------------------------------
    // Branches: flags bit 0 clear/set; vtable at +8, rail unlink always, delete when set; whole
    // flags forwarded to unlink.

    pair_void!(
        old_rail_node_dtor,
        new_rail_node_dtor,
        ssx3_ee::s12::f_00360d40__generated,
        a_rail_modifier_list_node_dtor
    );

    #[test]
    fn rail_modifier_list_node_dtor_boundary() {
        const ENTRY: u32 = 0x0036_0d40;
        fakes::boundary(old_rail_node_dtor, new_rail_node_dtor, 48, &|c, seed| {
            destructor_fixture(c, seed, ENTRY, 0x08, 0x20);
        });
    }

    // --- ModObj_v03 (0x360da0). --------------------------------------------------------------
    // Branches: none; virtual slot 0x190 called with signed deltas and adjusted receiver.

    pair_void!(
        old_mod_obj_v03,
        new_mod_obj_v03,
        ssx3_ee::s12::f_00360da0__generated,
        a_mod_obj_v03
    );

    #[test]
    fn mod_obj_v03_boundary() {
        const ENTRY: u32 = 0x0036_0da0;
        fakes::boundary(old_mod_obj_v03, new_mod_obj_v03, 64, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            let this = F + 0x1000;
            let vt = F + 0x3000;
            fill(c, &mut r, this, 0x40 / 4);
            fill(c, &mut r, vt, 0x200 / 4);
            put32(c, this.wrapping_add(OBJECT_VTABLE), vt);
            set_slot(
                c,
                vt,
                MOD_OBJ_APPLY_SLOT,
                delta_for(seed, &mut r),
                fakes::FAKE,
            );
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- AnimObject_v30 (0x361068). ----------------------------------------------------------
    // Leaf: no branches; input * 30.0f on FpuF32.

    pair_f0!(
        old_anim_v30,
        new_anim_v30,
        ssx3_ee::s12::f_00361068__generated,
        a_anim_object_v30
    );

    #[test]
    fn anim_object_v30_boundary() {
        const ENTRY: u32 = 0x0036_1068;
        fakes::boundary_mapped(
            old_anim_v30,
            new_anim_v30,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                let this = F + 0x1000;
                fill(c, &mut r, this, 0x20 / 4);
                let v = if seed % 2 == 0 {
                    r.edge_f32()
                } else {
                    r.f32(100.0)
                };
                put32(c, this.wrapping_add(ANIM_INPUT), v);
                c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- AnimObject_v53 (0x361158). ----------------------------------------------------------
    // Leaf. Branches: finished word zero (f0 = time, v0 = 0) and non-zero (f0 = 0, v0 = word,
    // including high-bit words); whole v0 compared.

    pair_v0_f0!(
        old_anim_v53,
        new_anim_v53,
        ssx3_ee::s12::f_00361158__generated,
        a_anim_object_v53
    );

    #[test]
    fn anim_object_v53_boundary() {
        const ENTRY: u32 = 0x0036_1158;
        fakes::boundary_mapped(
            old_anim_v53,
            new_anim_v53,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                let this = F + 0x1000;
                fill(c, &mut r, this, 0x20 / 4);
                let finished = match seed % 4 {
                    0 => 0,
                    1 => r.next_u32(),
                    2 => 0x8000_0000,
                    _ => 0xffff_ffff,
                };
                put32(c, this.wrapping_add(ANIM_FINISHED), finished);
                put32(c, this.wrapping_add(ANIM_TIME), r.edge_f32());
                c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- AnimObject_v31 (0x361170). ----------------------------------------------------------
    // Leaf. Branches: time +0x10 >= 0 (1) and < 0 (-1, including -0? -0 has key 0 so >= 0).

    pair_u64!(
        old_anim_v31,
        new_anim_v31,
        ssx3_ee::s12::f_00361170__generated,
        a_anim_object_v31
    );

    #[test]
    fn anim_object_v31_boundary() {
        const ENTRY: u32 = 0x0036_1170;
        fakes::boundary_mapped(
            old_anim_v31,
            new_anim_v31,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                let this = F + 0x1000;
                fill(c, &mut r, this, 0x20 / 4);
                let bits = match seed % 6 {
                    0 => 0x3f80_0000,
                    1 => 0xbf80_0000,
                    2 => 0,
                    3 => 0x8000_0000,
                    4 => 0x0000_0001,
                    _ => r.edge_f32(),
                };
                put32(c, this.wrapping_add(ANIM_TIME), bits);
                c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- IntersectInfo_dtor_3 (0x361340). ---------------------------------------------------
    // Branches: flags bit 0 clear/set; vtable at +0x84.

    pair_void!(
        old_intersect_dtor,
        new_intersect_dtor,
        ssx3_ee::s12::f_00361340__generated,
        a_intersect_info_dtor_3
    );

    #[test]
    fn intersect_info_dtor_3_boundary() {
        const ENTRY: u32 = 0x0036_1340;
        fakes::boundary(old_intersect_dtor, new_intersect_dtor, 48, &|c, seed| {
            destructor_fixture(c, seed, ENTRY, INTERSECT_INFO_VTABLE_OFF, 0x100);
        });
    }

    // --- AnimTeeter_dtor (0x361400). --------------------------------------------------------
    // Branches: flags bit 0 clear/set; vtable at +0x50; base dtor always at this+0x30 with a1=0.

    pair_void!(
        old_anim_teeter_dtor,
        new_anim_teeter_dtor,
        ssx3_ee::s12::f_00361400__generated,
        a_anim_teeter_dtor
    );

    #[test]
    fn anim_teeter_dtor_boundary() {
        const ENTRY: u32 = 0x0036_1400;
        fakes::boundary(
            old_anim_teeter_dtor,
            new_anim_teeter_dtor,
            48,
            &|c, seed| {
                destructor_fixture(c, seed, ENTRY, ANIM_TEETER_VTABLE_OFF, 0x80);
            },
        );
    }

    // --- AnimTeeter_v31 (0x361460). ---------------------------------------------------------
    // Leaf. Branches: time +4 >= 0 (1) and < 0 (-1).

    pair_u64!(
        old_anim_teeter_v31,
        new_anim_teeter_v31,
        ssx3_ee::s12::f_00361460__generated,
        a_anim_teeter_v31
    );

    #[test]
    fn anim_teeter_v31_boundary() {
        const ENTRY: u32 = 0x0036_1460;
        fakes::boundary_mapped(
            old_anim_teeter_v31,
            new_anim_teeter_v31,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                let this = F + 0x1000;
                fill(c, &mut r, this, 0x20 / 4);
                let bits = match seed % 6 {
                    0 => 0x3f80_0000,
                    1 => 0xbf80_0000,
                    2 => 0,
                    3 => 0x8000_0000,
                    4 => 0x0000_0001,
                    _ => r.edge_f32(),
                };
                put32(c, this.wrapping_add(ANIM_TEETER_TIME), bits);
                c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- BoostModifier_v01 (0x361488). ------------------------------------------------------
    // Branches: flags bit 0 clear/set; vtable at +4.

    pair_void!(
        old_boost_v01,
        new_boost_v01,
        ssx3_ee::s12::f_00361488__generated,
        a_boost_modifier_v01
    );

    #[test]
    fn boost_modifier_v01_boundary() {
        const ENTRY: u32 = 0x0036_1488;
        fakes::boundary(old_boost_v01, new_boost_v01, 48, &|c, seed| {
            destructor_fixture(c, seed, ENTRY, BOOST_MODIFIER_VTABLE_OFF, 0x20);
        });
    }

    // --- FloatRail_v49 (0x3615a8). ----------------------------------------------------------
    // Leaf. Branches: none; indices 0..3 and -1 exercise signed multiply/add addressing.

    pair_u64!(
        old_float_rail,
        new_float_rail,
        ssx3_ee::s12::f_003615a8__generated,
        a_float_rail_v49
    );

    #[test]
    fn float_rail_v49_boundary() {
        const ENTRY: u32 = 0x0036_15a8;
        fakes::boundary_mapped(
            old_float_rail,
            new_float_rail,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                let this = F + 0x1000;
                let entries = F + 0x4000;
                fill(c, &mut r, this, 0x80 / 4);
                fill(c, &mut r, entries - 0x100, 0x400 / 4);
                put32(c, this.wrapping_add(RAIL_ENTRIES), entries);
                c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
                c.g[A1][0] = match seed % 5 {
                    0 => 0,
                    1 => 1,
                    2 => 2,
                    3 => 3,
                    _ => 0xffff_ffff,
                };
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- SpringRail_v49 (0x3615c0). ---------------------------------------------------------
    // Leaf. Branches: none; indices 0..3 and -1 exercise signed multiply/add addressing.

    pair_u64!(
        old_spring_rail,
        new_spring_rail,
        ssx3_ee::s12::f_003615c0__generated,
        a_spring_rail_v49
    );

    #[test]
    fn spring_rail_v49_boundary() {
        const ENTRY: u32 = 0x0036_15c0;
        fakes::boundary_mapped(
            old_spring_rail,
            new_spring_rail,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                let this = F + 0x1000;
                let entries = F + 0x4000;
                fill(c, &mut r, this, 0x80 / 4);
                fill(c, &mut r, entries - 0x100, 0x400 / 4);
                put32(c, this.wrapping_add(RAIL_ENTRIES), entries);
                c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
                c.g[A1][0] = match seed % 5 {
                    0 => 0,
                    1 => 1,
                    2 => 2,
                    3 => 3,
                    _ => 0xffff_ffff,
                };
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- PositionModifier_v01 (0x3618c8). ---------------------------------------------------
    // Branches: flags bit 0 clear/set; vtable at +0.

    pair_void!(
        old_position_v01,
        new_position_v01,
        ssx3_ee::s12::f_003618c8__generated,
        a_position_modifier_v01
    );

    #[test]
    fn position_modifier_v01_boundary() {
        const ENTRY: u32 = 0x0036_18c8;
        fakes::boundary(old_position_v01, new_position_v01, 48, &|c, seed| {
            destructor_fixture(c, seed, ENTRY, 0, 0x20);
        });
    }

    // --- PositionModifier_SetTransformBounds (0x361918). ------------------------------------
    // Leaf. Branches: none; copy to this+0x10/+0x20, including src aliasing this and this+0x10.

    pair_void!(
        old_position_bounds,
        new_position_bounds,
        ssx3_ee::s12::f_00361918__generated,
        a_position_modifier_set_transform_bounds
    );

    #[test]
    fn position_modifier_set_transform_bounds_boundary() {
        const ENTRY: u32 = 0x0036_1918;
        fakes::boundary_mapped(
            old_position_bounds,
            new_position_bounds,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                let this = F + 0x1000;
                let src = match seed % 4 {
                    0 => F + 0x2000,
                    1 => this,
                    2 => this + 0x10,
                    _ => F + 0x2100,
                };
                fill(c, &mut r, this, 0x80 / 4);
                if src != this && src != this + 0x10 {
                    fill(c, &mut r, src, 0x40 / 4);
                }
                c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | src as u64;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
                // The typed box: adopted on half the seeds, after every raw write.
                if seed % 8 >= 4 {
                    crate::difftest::adopt_stale::<BoundBox>(c, this + MODIFIER_BOX_AT);
                }
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- ParentModifier_v01 (0x361988). -----------------------------------------------------
    // Branches: flags bit 0 clear/set; vtable at +0.

    pair_void!(
        old_parent_v01,
        new_parent_v01,
        ssx3_ee::s12::f_00361988__generated,
        a_parent_modifier_v01
    );

    #[test]
    fn parent_modifier_v01_boundary() {
        const ENTRY: u32 = 0x0036_1988;
        fakes::boundary(old_parent_v01, new_parent_v01, 48, &|c, seed| {
            destructor_fixture(c, seed, ENTRY, 0, 0x20);
        });
    }

    // --- MagnetModifier_v01 (0x3619e0). -----------------------------------------------------
    // Branches: flags bit 0 clear/set; vtable at +0.

    pair_void!(
        old_magnet_v01,
        new_magnet_v01,
        ssx3_ee::s12::f_003619e0__generated,
        a_magnet_modifier_v01
    );

    #[test]
    fn magnet_modifier_v01_boundary() {
        const ENTRY: u32 = 0x0036_19e0;
        fakes::boundary(old_magnet_v01, new_magnet_v01, 48, &|c, seed| {
            destructor_fixture(c, seed, ENTRY, 0, 0x20);
        });
    }

    // --- MagnetModifier_SetTransformBounds (0x361a30). --------------------------------------
    // Leaf. Branches: none; copy to this+0x20/+0x30, including src aliasing this / this+0x10.

    pair_void!(
        old_magnet_bounds,
        new_magnet_bounds,
        ssx3_ee::s12::f_00361a30__generated,
        a_magnet_modifier_set_transform_bounds
    );

    #[test]
    fn magnet_modifier_set_transform_bounds_boundary() {
        const ENTRY: u32 = 0x0036_1a30;
        fakes::boundary_mapped(
            old_magnet_bounds,
            new_magnet_bounds,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                let this = F + 0x1000;
                let src = match seed % 4 {
                    0 => F + 0x2000,
                    1 => this,
                    2 => this + 0x10,
                    _ => F + 0x2100,
                };
                fill(c, &mut r, this, 0x100 / 4);
                if src != this && src != this + 0x10 {
                    fill(c, &mut r, src, 0x40 / 4);
                }
                c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | src as u64;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
                // The typed box: adopted on half the seeds, after every raw write.
                if seed % 8 >= 4 {
                    crate::difftest::adopt_stale::<BoundBox>(c, this + MAGNET_BOX_AT);
                }
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- AvaSplineModifier_v01 (0x361aa8). --------------------------------------------------
    // Branches: flags bit 0 clear/set; vtable at +0.

    pair_void!(
        old_ava_v01,
        new_ava_v01,
        ssx3_ee::s12::f_00361aa8__generated,
        a_ava_spline_modifier_v01
    );

    #[test]
    fn ava_spline_modifier_v01_boundary() {
        const ENTRY: u32 = 0x0036_1aa8;
        fakes::boundary(old_ava_v01, new_ava_v01, 48, &|c, seed| {
            destructor_fixture(c, seed, ENTRY, 0, 0x20);
        });
    }

    // --- AvaSplineModifier_SetTransformBounds (0x361ae0). -----------------------------------
    // Leaf. Branches: none; copy to this+0x10/+0x20, including src alias cases.

    pair_void!(
        old_ava_bounds,
        new_ava_bounds,
        ssx3_ee::s12::f_00361ae0__generated,
        a_ava_spline_modifier_set_transform_bounds
    );

    #[test]
    fn ava_spline_modifier_set_transform_bounds_boundary() {
        const ENTRY: u32 = 0x0036_1ae0;
        fakes::boundary_mapped(
            old_ava_bounds,
            new_ava_bounds,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                let this = F + 0x1000;
                let src = match seed % 4 {
                    0 => F + 0x2000,
                    1 => this,
                    2 => this + 0x10,
                    _ => F + 0x2100,
                };
                fill(c, &mut r, this, 0x80 / 4);
                if src != this && src != this + 0x10 {
                    fill(c, &mut r, src, 0x40 / 4);
                }
                c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | src as u64;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
                // The typed box: adopted on half the seeds, after every raw write.
                if seed % 8 >= 4 {
                    crate::difftest::adopt_stale::<BoundBox>(c, this + MODIFIER_BOX_AT);
                }
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- SplineModifier_SetTransformBounds (0x361b60). --------------------------------------
    // Leaf. Branches: none; copy to this+0x10/+0x20, including src alias cases.

    pair_void!(
        old_spline_bounds,
        new_spline_bounds,
        ssx3_ee::s12::f_00361b60__generated,
        a_spline_modifier_set_transform_bounds
    );

    #[test]
    fn spline_modifier_set_transform_bounds_boundary() {
        const ENTRY: u32 = 0x0036_1b60;
        fakes::boundary_mapped(
            old_spline_bounds,
            new_spline_bounds,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                let this = F + 0x1000;
                let src = match seed % 4 {
                    0 => F + 0x2000,
                    1 => this,
                    2 => this + 0x10,
                    _ => F + 0x2100,
                };
                fill(c, &mut r, this, 0x80 / 4);
                if src != this && src != this + 0x10 {
                    fill(c, &mut r, src, 0x40 / 4);
                }
                c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | src as u64;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
                // The typed box: adopted on half the seeds, after every raw write.
                if seed % 8 >= 4 {
                    crate::difftest::adopt_stale::<BoundBox>(c, this + MODIFIER_BOX_AT);
                }
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- MultiSplineModifier_SetTransformBounds (0x361bf0). --------------------------------
    // Leaf. Branches: none; sub-pointer at this+0x3c, copy to sub+0x30/+0x40.

    pair_void!(
        old_multi_bounds,
        new_multi_bounds,
        ssx3_ee::s12::f_00361bf0__generated,
        a_multi_spline_modifier_set_transform_bounds
    );

    #[test]
    fn multi_spline_modifier_set_transform_bounds_boundary() {
        const ENTRY: u32 = 0x0036_1bf0;
        fakes::boundary_mapped(
            old_multi_bounds,
            new_multi_bounds,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                let this = F + 0x1000;
                let sub = F + 0x3000;
                let src = F + 0x2000;
                fill(c, &mut r, this, 0x60 / 4);
                fill(c, &mut r, sub, 0x80 / 4);
                fill(c, &mut r, src, 0x40 / 4);
                put32(c, this.wrapping_add(MULTI_SPLINE_SUB), sub);
                c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
                crate::difftest::adopt_stale::<MultiSplineModifier>(c, this);
                c.g[A1][0] = high_bits(&mut r, seed / 2) | src as u64;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
                // The first node's typed box: adopted on half the seeds, after every raw write.
                if seed % 2 == 1 {
                    crate::difftest::adopt_stale::<BoundBox>(c, sub + NODE_BOX_AT);
                }
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- RollerModifier_v01 (0x361c78). -----------------------------------------------------
    // Branches: flags bit 0 clear/set; vtable at +0.

    pair_void!(
        old_roller_v01,
        new_roller_v01,
        ssx3_ee::s12::f_00361c78__generated,
        a_roller_modifier_v01
    );

    #[test]
    fn roller_modifier_v01_boundary() {
        const ENTRY: u32 = 0x0036_1c78;
        fakes::boundary(old_roller_v01, new_roller_v01, 48, &|c, seed| {
            destructor_fixture(c, seed, ENTRY, 0, 0x20);
        });
    }

    // --- RollerModifier_IsTransformFinished (0x361cb0). ------------------------------------
    // Leaf. Branches: radius >= 17.0f (1) and < 17.0f (0), including exact 17.0 and negatives.

    pair_u64!(
        old_roller_finished,
        new_roller_finished,
        ssx3_ee::s12::f_00361cb0__generated,
        a_roller_modifier_is_transform_finished
    );

    #[test]
    fn roller_modifier_is_transform_finished_boundary() {
        const ENTRY: u32 = 0x0036_1cb0;
        fakes::boundary_mapped(
            old_roller_finished,
            new_roller_finished,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                let this = F + 0x1000;
                fill(c, &mut r, this, 0x40 / 4);
                let bits = match seed % 6 {
                    0 => 0x4188_0000,
                    1 => 0x4188_0001,
                    2 => 0x4187_ffff,
                    3 => 0,
                    4 => 0xbf80_0000,
                    _ => r.edge_f32(),
                };
                put32(c, this.wrapping_add(0x20), bits);
                c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- RollerModifier_SetTransformBounds (0x361d00). -------------------------------------
    // Leaf. Branches: none; copy to this+0x220/+0x230, including src alias cases.

    pair_void!(
        old_roller_bounds,
        new_roller_bounds,
        ssx3_ee::s12::f_00361d00__generated,
        a_roller_modifier_set_transform_bounds
    );

    #[test]
    fn roller_modifier_set_transform_bounds_boundary() {
        const ENTRY: u32 = 0x0036_1d00;
        fakes::boundary_mapped(
            old_roller_bounds,
            new_roller_bounds,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                let this = F + 0x1000;
                let src = match seed % 4 {
                    0 => F + 0x2000,
                    1 => this,
                    2 => this + 0x10,
                    _ => F + 0x2100,
                };
                fill(c, &mut r, this, 0x280 / 4);
                if src != this && src != this + 0x10 {
                    fill(c, &mut r, src, 0x40 / 4);
                }
                c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | src as u64;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- RailMan_v11 (0x361d78). -----------------------------------------------------------
    // Leaf: no branches; returns all ones.

    pair_u64!(
        old_rail_man,
        new_rail_man,
        ssx3_ee::s12::f_00361d78__generated,
        a_rail_man_v11
    );

    #[test]
    fn rail_man_v11_boundary() {
        const ENTRY: u32 = 0x0036_1d78;
        fakes::boundary_mapped(
            old_rail_man,
            new_rail_man,
            32,
            &|c, seed| {
                let _ = prepare(c, seed, ENTRY);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- AnimCombo_v31 (0x361d90). ---------------------------------------------------------
    // Leaf. Branches: flag byte zero -> time +0x28, nonzero (positive and negative) -> time +0;
    // each chosen time >= 0 (1) and < 0 (-1).

    pair_u64!(
        old_anim_combo,
        new_anim_combo,
        ssx3_ee::s12::f_00361d90__generated,
        a_anim_combo_v31
    );

    #[test]
    fn anim_combo_v31_boundary() {
        const ENTRY: u32 = 0x0036_1d90;
        fakes::boundary_mapped(
            old_anim_combo,
            new_anim_combo,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                let this = F + 0x1000;
                fill(c, &mut r, this, 0x40 / 4);
                let flag = match seed % 4 {
                    0 => 0,
                    1 => 1,
                    2 => 0x80,
                    _ => 0xff,
                };
                c.bus.write8(this.wrapping_add(ANIM_COMBO_FLAG), flag);
                let t0 = if (seed / 2) % 2 == 0 {
                    0x3f80_0000
                } else {
                    0xbf80_0000
                };
                let t28 = if (seed / 4) % 2 == 0 {
                    0x4000_0000
                } else {
                    0xc000_0000
                };
                put32(c, this.wrapping_add(ANIM_INPUT), t0);
                put32(c, this.wrapping_add(ANIM_COMBO_TIME), t28);
                c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- AnimDelta_dtor (0x361de0). --------------------------------------------------------
    // Branches: none; vtable at +0x3c, `ANIM_OBJECT_DTOR(this, flags)` receives whole this and
    // the whole incoming flags lane.

    pair_void!(
        old_anim_delta_dtor,
        new_anim_delta_dtor,
        ssx3_ee::s12::f_00361de0__generated,
        a_anim_delta_dtor
    );

    #[test]
    fn anim_delta_dtor_boundary() {
        const ENTRY: u32 = 0x0036_1de0;
        fakes::boundary(old_anim_delta_dtor, new_anim_delta_dtor, 64, &|c, seed| {
            destructor_fixture(c, seed, ENTRY, ANIM_DELTA_VTABLE_OFF, 0x60);
        });
    }
}
