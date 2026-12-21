//! `boardwakefx_9` (visualfx), native (`docs/plans/single-loop.md`, cluster n27, list
//! `list-n27-visualfx-boardwakefx-9`): the board-wake trail builder and the lens-flare quad
//! draw.
//!
//! The wake object, rider, trail elements, ring segments and the default point table stay in
//! guest RAM at their real layouts, reached through the named offsets below. Calls into code
//! that is still register-level go through `gcall` / `call_full` by address with whole 64-bit
//! argument lanes, so the call logs match the generated bodies'. `cBoardWakeFX_BuildTrail`
//! computes its vector operations with [`VuF32`] in the old operation order (the velocity
//! length runs the old `add/mul/adda/madda/madd/sqrt/waitq` VU0 sequence on the machine) and
//! reads the two gp-relative `.lit4` factors at their real words; `LensFX_DrawFlareQuad`
//! fills its colour/position/size/UV buffers in a one-call `with_stack` bridge lent to the
//! renderer's `DrawRotatedSprites` slot (0x003781a0). Floats use [`FpuF32`] in the old
//! operation order wherever a comparison or a guest value is produced.
//!
//! Held out of `TYPED` under Rule 4 (private guest-stack scratch written by a legacy callee
//! and passed on to another callee across calls; the old register-level body stays in
//! `ssx3-game`):
//!
//! - `cDynamicSprayFX_UpdateEmitter8` (0x002e1f70): `cDynamicSprayFX_AddRandomVelocity`
//!   (0x002de398) writes the 16-byte position at `frame+0x00..frame+0x0f`, and the same
//!   pointer is passed as the position (`a1`) to `DynamicEmitter_SpawnAt` (0x003717c0) in
//!   the spawn branch (the colour at `frame+0x10..0x1f` and velocity at
//!   `frame+0x20..0x2f` are typed-filled and lent to the spawn call only). Frontier: the
//!   AddRandomVelocity-written 16-byte position vector at `frame+0x00..frame+0x0f`.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, event
//! back-edge delivery timing (native code charges no cycles, so the 60 Hz boundary fixtures
//! never make an event due), stale argument registers for callees that ignore them, FPU/VU
//! register leftovers outside the old `vu_length` sequence and the void functions'
//! incidental `v0` values. Kernel services: none.

use crate::abi::{arg, arg64, ret};
use crate::call::{call_ptr, gcall, Unwound, JOB_RA};
use crate::events::{deliver_event_here, event_due};
use crate::ps2f::{FpuF32, VuF32};
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::vu0::{Src, W, Y, Z};
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;
type V4 = [VuF32; 4];

// --- Guest functions still called by address. --------------------------------------------------

const NOISE_FRACTAL_1D: u32 = 0x002d_1928;
#[cfg(all(test, feature = "ee-reference"))]
const DRAW_ROTATED_SPRITES: u32 = 0x0037_81a0;

// --- Board-wake layout and constants. ----------------------------------------------------------

const WAKE_RIDER: u32 = 0x00;
const WAKE_HEAD: u32 = 0x08;
const WAKE_ELEMS: u32 = 0x0c;
const WAKE_RINGS: u32 = 0x10;
const WAKE_PHASE: u32 = 0x38;
const WAKE_SPREAD: u32 = 0x60;
const WAKE_CURVE: u32 = 0x70;
const WAKE_BACK: u32 = 0x80;
const WAKE_WIDTH: u32 = 0x90;
const WAKE_ALPHA: u32 = 0x94;
const WAKE_POINTS: u32 = 0xb4;
const RIDER_VEL: u32 = 0x1e0;
const RIDER_UP: u32 = 0x370;
const ELEM_SIZE: u32 = 0x70;
const ELEM_DIR: u32 = 0x50;
const ELEM_WIDTH: u32 = 0x60;
const ELEM_CLEAR: u32 = 0x64;
const SEG_SIZE: u32 = 0x30;
const SEG_POS: u32 = 0x20;
const SEG_ALPHA: u32 = 0x1c;
/// `D_004FF120_DD30`: the default first point copied into the head element.
const DEFAULT_POINT: u32 = 0x004f_f120;
/// `gp - 0x3be4`: the trail direction scale (0.85 in the image).
const GP_DIR_SCALE: u32 = 0x3be4;
/// `gp - 0x3be0`: the last-point `t` scale (0.9 in the image).
const GP_LAST_T_SCALE: u32 = 0x3be0;
const TRAIL_LOOP_HEAD: u32 = 0x002d_de88;
const RING_COPY_LOOP_HEAD: u32 = 0x002d_dfe8;
const K_QUARTER: u32 = 0x3e80_0000;
const K_NEG_ONE: u32 = 0xbf80_0000;
const K_POINT_75: u32 = 0x3f40_0000;
const K_FIVE: u32 = 0x40a0_0000;
const K_128: u32 = 0x4300_0000;

// --- Lens-flare layout and constants. ----------------------------------------------------------

/// `gp + 0x2a90`: the graphics manager (`D_004A5B80`).
const GP_GFX: u32 = 0x2a90;
const FLARE_ON: u32 = 0x2c;
const FLARE_USE_ALPHA: u32 = 0x2e;
const FLARE_PARTICLE: u32 = 0x20;
const FLARE_ROTATION: u32 = 0x28;
const PARTICLE_TYPE: u32 = 0x0c;
const PARTICLE_VELOCITY: u32 = 0x10;
const PARTICLE_POSITION: u32 = 0x1c;
const PARTICLE_ALPHA: u32 = 0x40;
const GFX_STATE_TOP: u32 = 0xe84;
const GFX_TEX_GLOW: u32 = 0x1024;
const GFX_TEX_RING: u32 = 0x1028;
const GFX_VTABLE: u32 = 0x10d8;
const STATE_FLAGS: u32 = 0x04;
const STATE_TEX: u32 = 0x10;
/// Slot 79 `{delta, fn}` at the renderer vtable (`DrawRotatedSprites` at 0x003781a0).
const VT_DRAW_ROTATED: u32 = 0x278;
const FLARE_FLAGS_CLEAR_23_24: u32 = 0xfe7f_ffff;
const FLARE_FLAG_BIT_24: u32 = 0x0100_0000;
const FLARE_FLAG_BIT_23: u32 = 0x0080_0000;
const FLARE_FLAGS_CLEAR_20_21: u32 = 0xffcf_ffff;
const FLARE_FLAGS_CLEAR_12_19: u32 = 0xfff0_0fff;
const FLARE_FLAGS_SET_12_19: u32 = 0x0001_4000;
const SIZE_180: u32 = 0x4334_0000;
const SIZE_100: u32 = 0x42c8_0000;
const SIZE_350: u32 = 0x43af_0000;

// --- Helpers. ----------------------------------------------------------------------------------

/// A quadword (`lq`/`lqc2`: the low four address bits are ignored).
#[inline]
fn rdq(c: &mut Cpu, a: u32) -> V4 {
    let q = c.bus.read128(a);
    [
        VuF32(q as u32),
        VuF32((q >> 32) as u32),
        VuF32((q >> 64) as u32),
        VuF32((q >> 96) as u32),
    ]
}

/// A quadword store (`sq`/`sqc2`: the low four address bits are ignored).
#[inline]
fn wrq(c: &mut Cpu, a: u32, v: V4) {
    let q =
        (v[0].0 as u128) | (v[1].0 as u128) << 32 | (v[2].0 as u128) << 64 | (v[3].0 as u128) << 96;
    c.bus.write128(a, q);
}

#[inline]
fn vadd(a: V4, b: V4) -> V4 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2], a[3] + b[3]]
}

#[inline]
fn vsub(a: V4, b: V4) -> V4 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2], a[3] - b[3]]
}

#[inline]
fn vscale(v: V4, s: VuF32) -> V4 {
    [v[0] * s, v[1] * s, v[2] * s, v[3] * s]
}

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
#[inline]
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// The old `add/mul/adda/madda/madd/sqrt/waitq` length sequence; returns the Q length and
/// leaves VF3/VF4/VF6/ACC/Q as the old code did.
fn vu_length(c: &mut Cpu, src: u32) -> FpuF32 {
    c.lqc2(3, src);
    c.vu0().add(0b1000, 6, 0, Src::Bc(0, W));
    c.vu0().mul(0b1111, 4, 3, Src::Vec(3));
    c.vu0().adda(0b1000, 4, Src::Bc(4, Y));
    c.vu0().madda(0b1000, 6, Src::Bc(4, Z));
    c.vu0().madd(0b1000, 4, 6, Src::Bc(4, W));
    c.vu0().sqrt(4, 0);
    c.vu0().waitq();
    FpuF32(c.vu0().read_ctrl(22))
}

/// A one-call stack buffer bridge: `bytes` below `sp`, 16-byte aligned, restored on success.
fn with_stack<T>(c: &mut Cpu, bytes: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let stack = c.g[SP][0];
    let buffer = (stack as u32).wrapping_sub(bytes) & !0xf;
    c.g[SP][0] = sx(buffer);
    let result = f(c, buffer);
    if result.is_ok() {
        c.g[SP][0] = stack;
    }
    result
}

/// A gcc 2.9x vtable slot `{i16 delta; i16; u32 fn}` at `vt + off`.
#[inline]
fn read_slot(c: &mut Cpu, vt: u32, off: u32) -> (u32, u32) {
    let delta = c.bus.read16(vt.wrapping_add(off)) as i16 as i32 as u32;
    let func = c.bus.read32(vt.wrapping_add(off.wrapping_add(4)));
    (delta, func)
}

// --- cBoardWakeFX_BuildTrail (0x002ddd30). -----------------------------------------------------

/// `void cBoardWakeFX_BuildTrail(cBoardWakeFX* wake, const Vec4* pos, float width)`
/// (0x002ddd30): fill the head trail element. The trail width is modulated by the 1D fractal
/// noise of `wake+0x38`; the direction is the reversed wake back vector scaled by the rider's
/// speed, minus the reversed velocity, times the gp direction factor; the points follow
/// `w * (0.75 * t^2 * curve + t * spread)` with the last `t` pulled in by the gp factor; the
/// head slot of every ring gets `pos - 5 up` and `(int)(alpha * 128)`; the element width is
/// stored last.
pub fn board_wake_fx_build_trail(c: &mut Cpu, wake: u32, pos: u32, width: FpuF32) -> R<()> {
    let gp = c.g[GP][0] as u32;

    let phase = FpuF32(c.bus.read32(wake.wrapping_add(WAKE_PHASE)));
    c.f[12] = phase.0;
    let _ = gcall(c, NOISE_FRACTAL_1D, [3])?;
    let noise = FpuF32(c.f[0]);

    let head = c.lw(wake.wrapping_add(WAKE_HEAD)) as u32;
    let elems = c.lw(wake.wrapping_add(WAKE_ELEMS)) as u32;
    let elem = elems.wrapping_add(head.wrapping_mul(ELEM_SIZE));
    let width_factor = FpuF32(c.bus.read32(wake.wrapping_add(WAKE_WIDTH)));
    let dir_scale = FpuF32(c.bus.read32(gp.wrapping_sub(GP_DIR_SCALE)));
    let dir_scale_v = VuF32(dir_scale.0);
    c.bus.write32(elem.wrapping_add(ELEM_CLEAR), 0);
    let default_point = c.bus.read128(DEFAULT_POINT);
    c.bus.write128(elem, default_point);
    let w = width_factor * (noise * FpuF32(K_QUARTER) + FpuF32::ONE);

    // dir = (-back * |vel| - (-vel)) * dir_scale.
    let neg_one = VuF32(K_NEG_ONE);
    let back = rdq(c, wake.wrapping_add(WAKE_BACK));
    let neg_back = vscale(back, neg_one);
    let rider = c.lw(wake.wrapping_add(WAKE_RIDER)) as u32;
    let length = vu_length(c, rider.wrapping_add(RIDER_VEL));
    let neg_back_len = vscale(neg_back, VuF32(length.0));
    let vel = rdq(c, rider.wrapping_add(RIDER_VEL));
    let neg_vel = vscale(vel, neg_one);
    let dir = vscale(vsub(neg_back_len, neg_vel), dir_scale_v);
    wrq(c, elem.wrapping_add(ELEM_DIR), dir);

    // The trail points.
    let mut n = c.lw(wake.wrapping_add(WAKE_POINTS));
    if (n as i64) > 0 {
        let last_scale = FpuF32(c.bus.read32(gp.wrapping_sub(GP_LAST_T_SCALE)));
        let mut i_low: u32 = 0;
        let mut point = elem;
        loop {
            let n_low = n as u32;
            let last_word = n_low.wrapping_sub(1);
            let fi = FpuF32::from_i32(i_low as i32);
            let fd = FpuF32::from_i32(last_word as i32);
            let mut t = fi.div(fd);
            let a = t * t;
            if i_low == last_word {
                t = t * last_scale;
            }
            let curve = rdq(c, wake.wrapping_add(WAKE_CURVE));
            let curve_a = vscale(curve, VuF32(a.0));
            i_low = i_low.wrapping_add(1);
            let curve_075 = vscale(curve_a, VuF32(K_POINT_75));
            let spread = rdq(c, wake.wrapping_add(WAKE_SPREAD));
            let spread_t = vscale(spread, VuF32(t.0));
            let sum = vadd(curve_075, spread_t);
            let point_vec = vscale(sum, VuF32(w.0));
            wrq(c, point, point_vec);
            let n_now = c.lw(wake.wrapping_add(WAKE_POINTS));
            let more = (sx(i_low) as i64) < (n_now as i64);
            point = point.wrapping_add(0x10);
            n = n_now;
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, TRAIL_LOOP_HEAD);
            }
        }
    }

    // Ring 0's head segment: pos - 5 up, alpha * 128.
    let rings0 = c.lw(wake.wrapping_add(WAKE_RINGS)) as u32;
    let head = c.lw(wake.wrapping_add(WAKE_HEAD)) as u32;
    let rider = c.lw(wake.wrapping_add(WAKE_RIDER)) as u32;
    let seg = rings0.wrapping_add(head.wrapping_mul(SEG_SIZE));
    let up = rdq(c, rider.wrapping_add(RIDER_UP));
    let up5 = vscale(up, VuF32(K_FIVE));
    let pos_vec = rdq(c, pos);
    let seg_pos = vsub(pos_vec, up5);
    wrq(c, seg.wrapping_add(SEG_POS), seg_pos);

    let head = c.lw(wake.wrapping_add(WAKE_HEAD)) as u32;
    let alpha = FpuF32(c.bus.read32(wake.wrapping_add(WAKE_ALPHA)));
    let head_prod = head.wrapping_mul(SEG_SIZE);
    let rings0 = c.lw(wake.wrapping_add(WAKE_RINGS)) as u32;
    let alpha_scaled = alpha * FpuF32(K_128);
    let seg = rings0.wrapping_add(head_prod);
    let alpha_i = alpha_scaled.to_i32() as u32;
    c.bus.write32(seg.wrapping_add(SEG_ALPHA), alpha_i);

    // Copy it into the head slot of rings 1..n.
    let n_ring = c.lw(wake.wrapping_add(WAKE_POINTS));
    let mut a3: u32 = 1;
    if (sx(a3) as i64) < (n_ring as i64) {
        let mut ring_slot = wake.wrapping_add(WAKE_RINGS + 4);
        loop {
            let head = c.lw(wake.wrapping_add(WAKE_HEAD)) as u32;
            a3 = a3.wrapping_add(1);
            let rings0 = c.lw(wake.wrapping_add(WAKE_RINGS)) as u32;
            let prod = head.wrapping_mul(SEG_SIZE);
            let dst_ring = c.lw(ring_slot) as u32;
            let src_seg = rings0.wrapping_add(prod);
            let src_pos = c.bus.read128(src_seg.wrapping_add(SEG_POS));
            let dst_seg = dst_ring.wrapping_add(prod);
            c.bus.write128(dst_seg.wrapping_add(SEG_POS), src_pos);

            let head = c.lw(wake.wrapping_add(WAKE_HEAD)) as u32;
            let rings0 = c.lw(wake.wrapping_add(WAKE_RINGS)) as u32;
            let prod = head.wrapping_mul(SEG_SIZE);
            let dst_ring = c.lw(ring_slot) as u32;
            let src_seg = rings0.wrapping_add(prod);
            let alpha_word = c.bus.read32(src_seg.wrapping_add(SEG_ALPHA));
            let dst_seg = dst_ring.wrapping_add(prod);
            c.bus.write32(dst_seg.wrapping_add(SEG_ALPHA), alpha_word);

            let n_now = c.lw(wake.wrapping_add(WAKE_POINTS));
            let more = (sx(a3) as i64) < (n_now as i64);
            ring_slot = ring_slot.wrapping_add(4);
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, RING_COPY_LOOP_HEAD);
            }
        }
    }
    c.bus.write32(elem.wrapping_add(ELEM_WIDTH), width.0);
    Ok(())
}

// --- cDynamicSprayFX_UpdateEmitter8 (0x002e1f70) is held out of TYPED (see the module doc). ---

// --- LensFX_DrawFlareQuad (0x002e2868). --------------------------------------------------------

/// `void LensFX_DrawFlareQuad(LensFX* fx, int idx)` (0x002e2868): draw one lens-flare sprite.
/// Skipped unless `fx+0x2c` is set. The colour direction is the particle velocity at `+0x10`
/// normalised (left raw when zero); alpha is `particle.alpha[idx]` when `fx+0x2e` is set else
/// 1.0, and the render state flags are patched to match. A positive alpha reads the texture
/// (glow at `+0x1024`, ring at `+0x1028`) and size (180 / 100 / 350, else 0) from the particle
/// type bits `+0xc & 0x70` and calls the renderer's `DrawRotatedSprites` slot (`+0x278`, fn
/// 0x003781a0) with position, size, UVs, colour, rotation (`fx+0x28`) and mode 2.
pub fn lens_fx_draw_flare_quad(c: &mut Cpu, this_full: u64, idx: u32) -> R<()> {
    let fx = this_full as u32;
    if c.lhu(fx.wrapping_add(FLARE_ON)) == 0 {
        return Ok(());
    }
    let part = c.lw(fx.wrapping_add(FLARE_PARTICLE)) as u32;
    let vx = FpuF32(c.bus.read32(part.wrapping_add(PARTICLE_VELOCITY)));
    let vy = FpuF32(c.bus.read32(part.wrapping_add(PARTICLE_VELOCITY + 4)));
    let x2 = vx * vx;
    let vz = FpuF32(c.bus.read32(part.wrapping_add(PARTICLE_VELOCITY + 8)));
    let y2 = vy * vy;
    let z2 = vz * vz;
    let len = (x2 + y2 + z2).sqrt();
    let (dx, dy, dz) = if len.eq_s(FpuF32::ZERO) {
        let y = FpuF32(c.bus.read32(part.wrapping_add(PARTICLE_VELOCITY + 4)));
        let z = FpuF32(c.bus.read32(part.wrapping_add(PARTICLE_VELOCITY + 8)));
        (vx, y, z)
    } else {
        let inv = FpuF32::ONE.div(len);
        (vx * inv, vy * inv, vz * inv)
    };

    let use_alpha = c.lhu(fx.wrapping_add(FLARE_USE_ALPHA)) != 0;
    let gp = c.g[GP][0] as u32;
    let gfx = c.lw(gp.wrapping_add(GP_GFX)) as u32;
    let (alpha, set_bit) = if use_alpha {
        let part_now = c.lw(fx.wrapping_add(FLARE_PARTICLE)) as u32;
        let at = part_now
            .wrapping_add(PARTICLE_ALPHA)
            .wrapping_add(idx.wrapping_shl(2));
        (FpuF32(c.bus.read32(at)), FLARE_FLAG_BIT_24)
    } else {
        (FpuF32::ONE, FLARE_FLAG_BIT_23)
    };

    let top = c.lw(gfx.wrapping_add(GFX_STATE_TOP)) as u32;
    let flags = c.bus.read32(top.wrapping_add(STATE_FLAGS));
    c.bus.write32(
        top.wrapping_add(STATE_FLAGS),
        (flags & FLARE_FLAGS_CLEAR_23_24) | set_bit,
    );
    let top = c.lw(gfx.wrapping_add(GFX_STATE_TOP)) as u32;
    let flags = c.bus.read32(top.wrapping_add(STATE_FLAGS));
    c.bus.write32(
        top.wrapping_add(STATE_FLAGS),
        flags & FLARE_FLAGS_CLEAR_20_21,
    );
    let top = c.lw(gfx.wrapping_add(GFX_STATE_TOP)) as u32;
    let flags = c.bus.read32(top.wrapping_add(STATE_FLAGS));
    let final_flags = (flags & FLARE_FLAGS_CLEAR_12_19) | FLARE_FLAGS_SET_12_19;
    c.bus.write32(top.wrapping_add(STATE_FLAGS), final_flags);

    if alpha.le(FpuF32::ZERO) {
        return Ok(());
    }

    let part = c.lw(fx.wrapping_add(FLARE_PARTICLE)) as u32;
    let kind = (c.lw(part.wrapping_add(PARTICLE_TYPE)) as u32) & 0x70;
    let mut size = FpuF32::ZERO;
    let mut tex = None;
    match kind {
        0x10 => {
            tex = Some(c.lw(gfx.wrapping_add(GFX_TEX_GLOW)) as u32);
            size = FpuF32(SIZE_180);
        }
        0x20 => {
            tex = Some(c.lw(gfx.wrapping_add(GFX_TEX_RING)) as u32);
            size = FpuF32(SIZE_100);
        }
        0x40 => {
            tex = Some(c.lw(gfx.wrapping_add(GFX_TEX_GLOW)) as u32);
            size = FpuF32(SIZE_350);
        }
        _ => {}
    }
    if let Some(tex) = tex {
        let top = c.lw(gfx.wrapping_add(GFX_STATE_TOP)) as u32;
        c.sh(top.wrapping_add(STATE_TEX), tex as u64);
    }

    let part = c.lw(fx.wrapping_add(FLARE_PARTICLE)) as u32;
    with_stack(c, 0x50, |c, base| -> R<()> {
        let colour = base;
        let pos_ptr = base.wrapping_add(0x10);
        let size_ptr = base.wrapping_add(0x20);
        let uv0 = base.wrapping_add(0x30);
        let uv1 = base.wrapping_add(0x40);
        let vt = c.lw(gfx.wrapping_add(GFX_VTABLE)) as u32;

        c.bus.write32(colour, alpha.0);
        c.bus.write32(colour.wrapping_add(4), dx.0);
        c.bus.write32(colour.wrapping_add(8), dy.0);
        c.bus.write32(colour.wrapping_add(0x0c), dz.0);
        let px = FpuF32(c.bus.read32(part.wrapping_add(PARTICLE_POSITION)));
        c.bus.write32(pos_ptr, px.0);
        let py = FpuF32(c.bus.read32(part.wrapping_add(PARTICLE_POSITION + 4)));
        let pz = FpuF32(c.bus.read32(part.wrapping_add(PARTICLE_POSITION + 8)));
        c.bus.write32(pos_ptr.wrapping_add(4), py.0);
        c.bus.write32(pos_ptr.wrapping_add(8), pz.0);
        c.bus.write32(pos_ptr.wrapping_add(0x0c), FpuF32::ONE.0);
        c.bus.write32(size_ptr, size.0);
        c.bus.write32(size_ptr.wrapping_add(4), size.0);
        c.bus.write32(uv0, 0);
        c.bus.write32(uv0.wrapping_add(4), 0);
        c.bus.write32(uv1, FpuF32::ONE.0);
        c.bus.write32(uv1.wrapping_add(4), FpuF32::ONE.0);

        let (delta, func) = read_slot(c, vt, VT_DRAW_ROTATED);
        let this = sx(gfx.wrapping_add(delta));
        let rotation = FpuF32(c.bus.read32(fx.wrapping_add(FLARE_ROTATION)));
        c.f[12] = rotation.0;
        let _ = call_full(
            c,
            func,
            [
                this,
                sx(pos_ptr),
                sx(size_ptr),
                sx(uv0),
                sx(uv1),
                sx(colour),
                2,
                this_full,
            ],
        )?;
        Ok(())
    })?;
    Ok(())
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        ret(c);
    }
}

fn a_board_wake_fx_build_trail(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = board_wake_fx_build_trail(c, arg(c, 0), arg(c, 1), FpuF32(c.f[12]));
    done_void(c, ra, r);
}

fn a_lens_fx_draw_flare_quad(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lens_fx_draw_flare_quad(c, arg64(c, 0), arg(c, 1));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x002d_dd30,
        a_board_wake_fx_build_trail,
        "cBoardWakeFX_BuildTrail",
    ),
    (
        0x002e_2868,
        a_lens_fx_draw_flare_quad,
        "LensFX_DrawFlareQuad",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, put_vec, Rng, DATA, GAME_GP};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, T1, T2, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n27/gates.tsv` row `boardwakefx_9`).
    const GATE: u32 = DATA + 0x3e10;
    const MAGIC: u32 = 0x5e27_0019;

    /// Private fixture range: DATA + 0x174_0000 .. DATA + 0x178_0000.
    const F: u32 = DATA + 0x174_0000;
    const CFG: u32 = F + 0x40;
    const CFG_NOISE: u32 = 0x00;
    const CFG_NOISE_UNWIND: u32 = 0x04;
    const CFG_DRAW_UNWIND: u32 = 0x08;
    const JOURNAL: u32 = F + 0x100;

    // Board-wake trail fixture.
    const T_WAKE: u32 = F + 0x1000;
    const T_RIDER: u32 = F + 0x1400;
    const T_ELEMS: u32 = F + 0x2000;
    const T_RINGS: u32 = F + 0x3000;
    const T_POS: u32 = F + 0x4000;

    // Lens-flare fixture.
    const D_FX: u32 = F + 0x10000;
    const D_PART: u32 = F + 0x11000;
    const D_GFX: u32 = F + 0x12000;
    const D_TOP: u32 = F + 0x14000;
    const D_VT: u32 = F + 0x14100;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put16(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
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

    // --- Gated fakes at the real callee implementations. --------------------------------------

    fn fake_noise(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_noise),
                ssx3_ee::s09::f_002d1928__generated,
            );
        }
        if c.bus.read32(CFG + CFG_NOISE_UNWIND) != 0 {
            c.pc = 0xdead_0000;
            return;
        }
        c.f[0] = c.bus.read32(CFG + CFG_NOISE);
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn arm_noise(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s09::OVERRIDE_002D1928),
                fake_noise,
                prev_cell(fake_noise),
            );
        });
        put32(c, GATE, MAGIC);
    }

    fn fake_draw_rotated(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_draw_rotated),
                ssx3_ee::s12::f_003781a0__generated,
            );
        }
        c.bus.write64(JOURNAL, c.g[T2][0]);
        let mut off = 8u32;
        for (r, words) in [(A1, 4u32), (A2, 2u32), (A3, 2u32), (T0, 2u32), (T1, 4u32)] {
            let ptr = c.g[r][0] as u32;
            for w in 0..words {
                let v = c.bus.read32(ptr.wrapping_add(4 * w));
                c.bus.write32(JOURNAL.wrapping_add(off), v);
                off += 4;
            }
        }
        c.g[V0][0] = 0;
        if c.bus.read32(CFG + CFG_DRAW_UNWIND) != 0 {
            c.pc = 0xdead_0000;
        } else {
            c.pc = c.g[RA][0] as u32;
        }
    }

    fn arm_draw_flare(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s12::OVERRIDE_003781A0),
                fake_draw_rotated,
                prev_cell(fake_draw_rotated),
            );
        });
        put32(c, GATE, MAGIC);
    }

    // --- cBoardWakeFX_BuildTrail. -------------------------------------------------------------
    // Branches: the noise call returning or unwinding; n = -1, 0 (points loop skipped) and
    // 1, 2, 3, 5 (entered, last-point branch taken and not taken, back-edge more/less including
    // n = 1); ring copy skipped for n <= 1 and entered for n >= 2; zero velocity vector
    // (length 0) and nonzero; edge width/alpha/noise values; heads 0..3; high halves in both
    // pointer arguments. Not reached: the loop back-edge event delivery (no fixture makes an
    // event due: native code charges no cycles and the old body stays far below the budget).

    fn old_build_trail(c: &mut Cpu) {
        ssx3_ee::s09::f_002ddd30__generated(c);
    }

    fn new_build_trail(c: &mut Cpu) {
        a_board_wake_fx_build_trail(c);
    }

    #[test]
    fn board_wake_fx_build_trail_boundary() {
        fakes::boundary(old_build_trail, new_build_trail, 96, &|c, seed| {
            let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x002d_dd30, 0);
            c.pc = 0x002d_dd30;
            c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
            for i in 0..8u32 {
                put32(c, CFG + 4 * i, 0);
            }
            put32(c, CFG + CFG_NOISE, r.edge_f32());
            put32(c, CFG + CFG_NOISE_UNWIND, (seed % 17 == 0) as u32);
            arm_noise(c);

            fill(c, &mut r, T_WAKE, 0x100 / 4);
            fill(c, &mut r, T_RIDER, 0x380 / 4);
            fill(c, &mut r, T_ELEMS, 0x600 / 4);
            fill(c, &mut r, T_RINGS, 0x600 / 4);
            fill(c, &mut r, T_POS, 0x40 / 4);
            let n = [-1i32, 0, 1, 2, 3, 5][(seed % 6) as usize];
            let head = (seed / 6) % 4;
            put32(c, T_WAKE + WAKE_RIDER, T_RIDER);
            put32(c, T_WAKE + WAKE_HEAD, head);
            put32(c, T_WAKE + WAKE_ELEMS, T_ELEMS);
            for j in 0..6u32 {
                put32(c, T_WAKE + WAKE_RINGS + 4 * j, T_RINGS + 0x100 * j);
            }
            put32(c, T_WAKE + WAKE_PHASE, r.f32(50.0));
            let v = |r: &mut Rng| -> [u32; 4] {
                if seed % 13 == 0 {
                    [r.edge_f32(), r.edge_f32(), r.edge_f32(), r.edge_f32()]
                } else {
                    [r.f32(10.0), r.f32(10.0), r.f32(10.0), r.f32(2.0)]
                }
            };
            let q = v(&mut r);
            put_vec(c, T_WAKE + WAKE_SPREAD, q);
            let q = v(&mut r);
            put_vec(c, T_WAKE + WAKE_CURVE, q);
            let q = v(&mut r);
            put_vec(c, T_WAKE + WAKE_BACK, q);
            put32(
                c,
                T_WAKE + WAKE_WIDTH,
                if seed % 19 == 0 {
                    r.edge_f32()
                } else {
                    r.f32(4.0)
                },
            );
            put32(
                c,
                T_WAKE + WAKE_ALPHA,
                if seed % 9 == 0 {
                    r.edge_f32()
                } else {
                    r.f32(2.0)
                },
            );
            put32(c, T_WAKE + WAKE_POINTS, n as u32);
            let q = if seed % 11 == 0 {
                [0, 0, 0, 0]
            } else {
                v(&mut r)
            };
            put_vec(c, T_RIDER + RIDER_VEL, q);
            let q = v(&mut r);
            put_vec(c, T_RIDER + RIDER_UP, q);
            let q = v(&mut r);
            put_vec(c, T_POS, q);
            let q = v(&mut r);
            put_vec(c, DEFAULT_POINT, q);
            put32(c, GAME_GP.wrapping_sub(GP_DIR_SCALE), 0x3f59_999a);
            put32(c, GAME_GP.wrapping_sub(GP_LAST_T_SCALE), 0x3f66_6666);
            c.g[A0][0] = high_bits(&mut r, seed) | T_WAKE as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | T_POS as u64;
            c.f[12] = if seed % 23 == 0 {
                r.edge_f32()
            } else {
                r.f32(3.0)
            };
            c.f[13] = r.edge_f32();
        });
    }

    // --- LensFX_DrawFlareQuad. ----------------------------------------------------------------
    // Branches: on halfword zero (early return) and nonzero; velocity zero (raw direction) and
    // nonzero (normalised); useAlpha halfword zero (alpha 1 and flag bit 23) and nonzero
    // (alpha[idx], flag bit 24); alpha zero/negative (early return after the flag stores) and
    // positive; type bits 0x10, 0x20, 0x40 and other (0x00, 0x30, 0x50, 0x60, 0x70); signed
    // positive and negative renderer slot delta; DrawRotatedSprites returning and unwinding;
    // high halves in both arguments. The one-call stack buffers are journalled by the fake.

    fn old_draw_flare(c: &mut Cpu) {
        ssx3_ee::s09::f_002e2868__generated(c);
    }

    fn new_draw_flare(c: &mut Cpu) {
        a_lens_fx_draw_flare_quad(c);
    }

    #[test]
    fn lens_fx_draw_flare_quad_boundary() {
        fakes::boundary(old_draw_flare, new_draw_flare, 128, &|c, seed| {
            let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x002e_2868, 0);
            c.pc = 0x002e_2868;
            c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
            for i in 0..8u32 {
                put32(c, CFG + 4 * i, 0);
            }
            put32(c, CFG + CFG_DRAW_UNWIND, (seed % 11 == 0) as u32);
            for i in 0..0x40u32 / 4 {
                put32(c, JOURNAL + 4 * i, 0);
            }
            arm_draw_flare(c);

            fill(c, &mut r, D_FX, 0x40 / 4);
            fill(c, &mut r, D_PART, 0x200 / 4);
            fill(c, &mut r, D_GFX, 0x1200 / 4);
            fill(c, &mut r, D_TOP, 0x40 / 4);
            fill(c, &mut r, D_VT, 0x400 / 4);
            put16(
                c,
                D_FX + FLARE_ON,
                if seed % 9 != 0 {
                    (1 + seed % 3) as u16
                } else {
                    0
                },
            );
            put16(c, D_FX + FLARE_USE_ALPHA, (seed % 3) as u16);
            put32(c, D_FX + FLARE_PARTICLE, D_PART);
            put32(c, D_FX + FLARE_ROTATION, r.f32(6.3));

            let zero_vel = seed % 7 == 3;
            for k in 0..3u32 {
                let v = if zero_vel {
                    0
                } else if seed % 13 == 0 {
                    r.edge_f32()
                } else {
                    r.f32(50.0)
                };
                put32(c, D_PART + PARTICLE_VELOCITY + 4 * k, v);
            }
            let idx = (seed / 2) % 8;
            for k in 0..16u32 {
                let a = match (seed + k) % 4 {
                    0 => 0u32,
                    1 => 0xbf80_0000,
                    2 => 0x3f00_0000,
                    _ => 0x3f80_0000,
                };
                put32(c, D_PART + PARTICLE_ALPHA + 4 * k, a);
            }
            let alpha = match seed % 4 {
                0 => 0u32,
                1 => 0xbf80_0000,
                2 => 0x3f00_0000,
                _ => 0x3f80_0000,
            };
            put32(c, D_PART + PARTICLE_ALPHA + 4 * idx, alpha);
            for k in 0..3u32 {
                put32(c, D_PART + PARTICLE_POSITION + 4 * k, r.f32(1000.0));
            }
            let kind =
                [0x10u32, 0x20, 0x40, 0x00, 0x30, 0x50, 0x60, 0x70][((seed / 2) % 8) as usize];
            put32(c, D_PART + PARTICLE_TYPE, (r.next_u32() & !0x70) | kind);
            put32(c, GAME_GP + GP_GFX, D_GFX);
            put32(c, D_GFX + GFX_STATE_TOP, D_TOP);
            put32(c, D_TOP + STATE_FLAGS, r.next_u32());
            put32(c, D_GFX + GFX_TEX_GLOW, r.next_u32());
            put32(c, D_GFX + GFX_TEX_RING, r.next_u32());
            put32(c, D_GFX + GFX_VTABLE, D_VT);
            let delta = ((r.next_u32() as i16) & !3) as u16;
            put16(c, D_VT + VT_DRAW_ROTATED, delta);
            put32(c, D_VT + VT_DRAW_ROTATED + 4, DRAW_ROTATED_SPRITES);
            c.g[A0][0] = high_bits(&mut r, seed) | D_FX as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | idx as u64;
            c.f[12] = r.edge_f32();
            c.f[13] = r.edge_f32();
        });
    }
}
