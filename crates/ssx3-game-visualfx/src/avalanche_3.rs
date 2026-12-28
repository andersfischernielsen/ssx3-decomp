//! `avalanche_3` (visual effects), native (`docs/plans/single-loop.md`, cluster n27, list
//! `list-n27-visualfx-avalanche-3`): `Avalanche_SampleHistory` (0x002d5778; the reference calls
//! it `tActiveAvalancheNode_getFrameData`).
//!
//! The active avalanche node, its packed history, the frame records and the returned
//! `tFrameData` record stay in guest RAM at their real addresses and layouts, through the named
//! offsets below. The two register-level callees (`Avalanche_ComputeInstanceFade` 0x002d7c00 and
//! `DynamicEmitter_SpawnAt` 0x003717c0) stay whole-64-bit `call_full` calls by address, so the
//! call logs match the generated body's; the emitter update's `pos`/`col` arguments are a
//! one-call `with_stack` bridge (the old frame's 0x20-byte buffers). The `Math_SinCos` calls are
//! folded into the pure PS2 sin/cos core (`ssx3_game_util::math_sincos`, mirrored here because
//! this crate does not depend on it); the old body's calls are dropped from the boundary log.
//! The `t4vect_Origin`/`t4mat_Identity` globals (0x004ff130 / 0x004ff1a0) are read from guest RAM
//! where the old body reads them. Floats: FPU scalar arithmetic on [`FpuF32`] in the old
//! operation order; the vector adds, colour scale and 4x4 matrix products use [`VuF32`] in the
//! old VU0 MAC order; the old body's intermediate matrix writes before `MulMatrix` are not
//! observable (the same product overwrites all 0x40 bytes) and are kept in locals.
//!
//! The owned core is [`sample_history_value`]: it returns the sampled record as a
//! [`SampleFrame`]; the adapter stores it at `out` ([`write_sample_frame`]). Typed callers
//! (`avalanche_6`: `Avalanche_LoadState`, `Avalanche_UpdateInstance`) call the core directly.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, the old
//! VU0 VF/ACC/Q register leftovers, the FPU scratch registers (including the folded `Math_SinCos`
//! leftovers), event back-edge delivery timing (native code charges no cycles, so the 60 Hz
//! boundary fixtures never make an event due), and stale argument registers for callees that
//! ignore them. The emit-loop axis clamp and `ft < length` guard are kept as the old body has
//! them; the fixtures cannot reach them because the inner loop's frame invariant keeps `ft`
//! below `length`. Kernel services: none.

use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::events::{deliver_event_here, event_due};
use crate::ps2f::{FpuF32, VuF32};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::emitter::{PARTICLE_IN_DYNAMIC, with_particle_emitter};

type R<T> = Result<T, Unwound>;
type Mat = [[u32; 4]; 4];

// --- Guest functions still called by address. --------------------------------------------------

pub(crate) const AVALANCHE_COMPUTE_FADE: u32 = 0x002d_7c00;
pub(crate) const DYNAMIC_EMITTER_SPAWN_AT: u32 = 0x0037_17c0;

// --- Guest data, layouts and constants. --------------------------------------------------------

/// `gp`-relative avalanche constants.
pub(crate) const GP_UPDATE_TIME_STEP: u32 = 0x974;
pub(crate) const GP_PATCH_COLOUR_SCALE2: u32 = 0x9b8;
pub(crate) const GP_INV_30: u32 = 0x3d10;
pub(crate) const GP_REPLAY_AXIS_SCALE: u32 = 0x3d14;
pub(crate) const GP_EMITTER_DT: u32 = 0x3d0c;
pub(crate) const GP_REPLAY_ANGLE_SCALE: u32 = 0x3d08;
pub(crate) const GP_FINAL_AXIS_SCALE: u32 = 0x3d04;
pub(crate) const GP_ANGLE_RAD: u32 = 0x3d00;
pub(crate) const GP_INV_255: u32 = 0x3cfc;

/// The shared vectors and matrix the old body reads from guest RAM.
pub(crate) const T4VECT_ZERO: u32 = 0x004f_f120;
pub(crate) const T4VECT_ORIGIN: u32 = 0x004f_f130;
pub(crate) const T4MAT_IDENTITY: u32 = 0x004f_f1a0;

/// `sAvAct_5778` fields.
pub(crate) const AVSH_FRAME: u32 = 0x00;
pub(crate) const AVSH_POS: u32 = 0x10;
pub(crate) const AVSH_MAT: u32 = 0x20;
pub(crate) const AVSH_FADE: u32 = 0xb4;
pub(crate) const AVSH_EMITTER: u32 = 0xd0;
pub(crate) const AVSH_DATA: u32 = 0x2e0;
pub(crate) const AVSH_EMITTING: u32 = 0x2ec;

/// `sAvData_5778` fields.
pub(crate) const AVSH_D_START: u32 = 0xe0;
pub(crate) const AVSH_D_FRAMES: u32 = 0xfc;
pub(crate) const AVSH_D_LENGTH: u32 = 0x100;
pub(crate) const AVSH_D_RATE: u32 = 0x10c;

/// Frame record stride and byte fields.
pub(crate) const FRAME_SIZE: u32 = 10;
pub(crate) const FRAME_VEL_X: u32 = 0;
pub(crate) const FRAME_VEL_Y: u32 = 1;
pub(crate) const FRAME_VEL_Z: u32 = 2;
pub(crate) const FRAME_COL_R: u32 = 3;
pub(crate) const FRAME_COL_G: u32 = 4;
pub(crate) const FRAME_COL_B: u32 = 5;
pub(crate) const FRAME_AXIS_X: u32 = 6;
pub(crate) const FRAME_AXIS_Y: u32 = 7;
pub(crate) const FRAME_AXIS_Z: u32 = 8;
pub(crate) const FRAME_ROT: u32 = 9;

pub(crate) const THIRTY_BITS: u32 = 0x41f0_0000;
pub(crate) const ONE_128_BITS: u32 = 0x3c00_0000;

// --- Pure `Math_SinCos` core (same constants and order as `ssx3_game_util::math_sincos`). ------

pub(crate) const TWO_OVER_PI: FpuF32 = FpuF32(0x3f22_f983);
pub(crate) const HALF_PI: FpuF32 = FpuF32(0x3fc9_0fdb);
const HALF: FpuF32 = FpuF32(0x3f00_0000);
const SIN_POLY: [FpuF32; 4] = [
    FpuF32(0x3638_ef1f),
    FpuF32(0xb950_0d03),
    FpuF32(0x3c08_8889),
    FpuF32(0xbe2a_aaab),
];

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

fn sin_cos(rad: FpuF32) -> (FpuF32, FpuF32) {
    let (n, p) = quarter_turns(rad);
    let s = p * p;
    let h = (s * SIN_POLY[0] + SIN_POLY[1]) * s + SIN_POLY[2];
    let factor = (h * s + SIN_POLY[3]) * s + FpuF32::ONE;
    let sin_p = factor * p;
    let cos_p = (FpuF32::ONE - sin_p * sin_p).sqrt();
    match n & 3 {
        0 => (sin_p, cos_p),
        1 => (cos_p, -sin_p),
        2 => (-sin_p, -cos_p),
        _ => (-cos_p, sin_p),
    }
}

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn sx64(v: u32) -> i64 {
    sx(v) as i64
}

#[inline]
fn ldf(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(c.bus.read32(a))
}

fn quad_words(q: u128) -> [u32; 4] {
    [
        q as u32,
        (q >> 32) as u32,
        (q >> 64) as u32,
        (q >> 96) as u32,
    ]
}

pub(crate) fn words_quad(w: [u32; 4]) -> u128 {
    (w[0] as u128) | ((w[1] as u128) << 32) | ((w[2] as u128) << 64) | ((w[3] as u128) << 96)
}

fn read_mat(c: &mut Cpu, at: u32) -> Mat {
    let mut m = [[0u32; 4]; 4];
    for (i, row) in m.iter_mut().enumerate() {
        *row = quad_words(c.bus.read128(at.wrapping_add(0x10 * i as u32)));
    }
    m
}

pub(crate) fn write_mat(c: &mut Cpu, at: u32, m: &Mat) {
    for (i, row) in m.iter().enumerate() {
        c.bus
            .write128(at.wrapping_add(0x10 * i as u32), words_quad(*row));
    }
}

fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

fn with_stack<T>(c: &mut Cpu, bytes: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let old = c.g[SP][0];
    let base = (old as u32).wrapping_sub(bytes) & !0xf;
    c.g[SP][0] = sx(base);
    let result = f(c, base);
    if result.is_ok() {
        c.g[SP][0] = old;
    }
    result
}

fn vu_add4(a: [u32; 4], b: [u32; 4]) -> [u32; 4] {
    [
        (VuF32(a[0]) + VuF32(b[0])).0,
        (VuF32(a[1]) + VuF32(b[1])).0,
        (VuF32(a[2]) + VuF32(b[2])).0,
        (VuF32(a[3]) + VuF32(b[3])).0,
    ]
}

fn vu_scale4(v: [u32; 4], s: FpuF32) -> [u32; 4] {
    let s = VuF32(s.0);
    [
        (VuF32(v[0]) * s).0,
        (VuF32(v[1]) * s).0,
        (VuF32(v[2]) * s).0,
        (VuF32(v[3]) * s).0,
    ]
}

/// `d = b * a` in the old VU0 MAC order (`mula`/`madda`/`madd` with `b`'s rows broadcast).
fn vu_mul_mat(a: &Mat, b: &Mat) -> Mat {
    let mut out = [[0u32; 4]; 4];
    for (i, row) in out.iter_mut().enumerate() {
        for (lane, word) in row.iter_mut().enumerate() {
            let mut acc = VuF32(a[0][lane]) * VuF32(b[i][0]);
            acc = VuF32::madd(acc, VuF32(a[1][lane]), VuF32(b[i][1]));
            acc = VuF32::madd(acc, VuF32(a[2][lane]), VuF32(b[i][2]));
            *word = VuF32::madd(acc, VuF32(a[3][lane]), VuF32(b[i][3])).0;
        }
    }
    out
}

/// `Reset_5778`: frame = 0, pos = data->pos, mat = `t4mat_Identity`.
fn reset_frame(c: &mut Cpu, self_addr: u32, data: u32) {
    c.sw(self_addr.wrapping_add(AVSH_FRAME), 0);
    let start = c.bus.read128(data.wrapping_add(AVSH_D_START));
    c.bus.write128(self_addr.wrapping_add(AVSH_POS), start);
    let ident = read_mat(c, T4MAT_IDENTITY);
    write_mat(c, self_addr.wrapping_add(AVSH_MAT), &ident);
}

/// `RotateFrame_5778`: rotate `rows` (a copy of the old matrix saved with row 3 replaced by
/// `t4vect_Origin`) by `angle` about `axis`, then multiply `saved * rotation` as the old VU0
/// `MulMatrix` does.
fn rotate_frame_rows(c: &mut Cpu, rows: &Mat, axis: [FpuF32; 3], angle: FpuF32) -> Mat {
    let origin = quad_words(c.bus.read128(T4VECT_ORIGIN));
    let (sin, cos) = sin_cos(angle);
    let trans = rows[3];
    let mut saved = *rows;
    saved[3] = origin;
    let [ax, ay, az] = axis;
    let t = FpuF32::ONE - cos;
    let tx = t * ax;
    let ty = t * ay;
    let tz = t * az;
    let sxv = sin * ax;
    let sy = sin * ay;
    let sz = sin * az;
    // The old scalar rotation leaves `sin * axis.z` in f13, which survives to later calls.
    c.f[13] = sz.0;
    let tx_ax = tx * ax;
    let tx_ay = tx * ay;
    let tx_az = tx * az;
    let ty_ax = ty * ax;
    let ty_ay = ty * ay;
    let ty_az = ty * az;
    let tz_ax = tz * ax;
    let tz_ay = tz * ay;
    let tz_az = tz * az;
    let r0x = tx_ax + cos;
    let r0y = ty_ax - sz;
    let r0z = tz_ax + sy;
    let r1x = tx_ay + sz;
    let r1y = ty_ay + cos;
    let r1z = tz_ay - sxv;
    let r2x = tx_az - sy;
    let r2y = ty_az + sxv;
    let r2z = tz_az + cos;
    let new = [
        [r0x.0, r0y.0, r0z.0, 0],
        [r1x.0, r1y.0, r1z.0, 0],
        [r2x.0, r2y.0, r2z.0, 0],
        trans,
    ];
    vu_mul_mat(&new, &saved)
}

// --- Avalanche_SampleHistory (0x002d5778). -----------------------------------------------------

/// `tFrameData Avalanche_SampleHistory(tFrameData *out, sAvAct *self, float time)`
/// (0x2d5778): samples the packed avalanche history at `time` (30 Hz frames, 10 bytes per
/// frame: velocity, colour, axis, angle). Updates the instance fade, replays the history up to
/// the sampled frame (resetting for frame 0 or a backwards step, emitting particles through
/// `DynamicEmitter_SpawnAt` while `emitting`), and writes the sampled position, colour and
/// orientation record into `out`. Returns the old body's `v0`: the sign-extended `out` pointer.
pub fn avalanche_sample_history(c: &mut Cpu, out: u32, self_full: u64, time: FpuF32) -> R<u64> {
    let frame = sample_history_value(c, self_full, time)?;
    write_sample_frame(c, out, &frame);
    Ok(sx(out))
}

/// The sampled `tFrameData` record (0x60 bytes in guest memory): position at +0x00, colour at
/// +0x10, orientation matrix at +0x20.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SampleFrame {
    pub pos: [u32; 4],
    pub col: [u32; 4],
    pub mat: Mat,
}

/// Stores a [`SampleFrame`] at `out` with the old body's three quad stores and matrix rows.
pub fn write_sample_frame(c: &mut Cpu, out: u32, f: &SampleFrame) {
    c.bus.write128(out.wrapping_add(0x10), words_quad(f.col));
    c.bus.write128(out, words_quad(f.pos));
    write_mat(c, out.wrapping_add(0x20), &f.mat);
}

/// Owned-result core of `Avalanche_SampleHistory`: the same node updates, callee calls and
/// event delivery, with the sampled record returned as a Rust value instead of stored.
pub fn sample_history_value(c: &mut Cpu, self_full: u64, time: FpuF32) -> R<SampleFrame> {
    let self_addr = self_full as u32;
    c.f[12] = time.0;
    call_full(c, AVALANCHE_COMPUTE_FADE, [self_full, 0, 0, 0, 0, 0, 0, 0])?;
    let gp = c.g[GP][0] as u32;
    let data = c.lw(self_addr.wrapping_add(AVSH_DATA)) as u32;
    let x = time * FpuF32(THIRTY_BITS);
    let length_f = ldf(c, data.wrapping_add(AVSH_D_LENGTH));
    let frame_i = x.to_i32();
    let length_i = length_f.to_i32();
    let frac_raw = x - FpuF32::from_i32(frame_i);
    let fits = (frame_i as i64) < sx64(length_i.wrapping_sub(1) as u32);
    let (frame, frac) = if fits {
        (frame_i, frac_raw)
    } else {
        (length_i.wrapping_sub(2), FpuF32::ONE)
    };
    let ifrac = FpuF32::ONE - frac;
    let self_frame = c.lw(self_addr) as i32;

    if frame != self_frame {
        if frame == 0 {
            reset_frame(c, self_addr, data);
        } else {
            if frame < self_frame {
                reset_frame(c, self_addr, data);
            }
            let mut time_local = FpuF32::ZERO;
            let replay_axis_scale = ldf(c, gp.wrapping_sub(GP_REPLAY_AXIS_SCALE));
            loop {
                if c.lw(self_addr) as i32 == frame {
                    break;
                }
                if c.lw(self_addr.wrapping_add(AVSH_EMITTING)) != 0 {
                    let self_frame_now = c.lw(self_addr) as i32;
                    let one_128 = FpuF32(ONE_128_BITS);
                    let mut ft = time_local * FpuF32(THIRTY_BITS);
                    let i = ft.to_i32();
                    if i == self_frame_now {
                        loop {
                            let data_now = c.lw(self_addr.wrapping_add(AVSH_DATA)) as u32;
                            let length_here = ldf(c, data_now.wrapping_add(AVSH_D_LENGTH));
                            let emit_i_raw = ft.to_i32();
                            let length_here_i = length_here.to_i32();
                            let emit_fits =
                                (emit_i_raw as i64) < sx64(length_here_i.wrapping_sub(1) as u32);
                            let mut blend = ft - FpuF32::from_i32(emit_i_raw);
                            let mut emit_i = emit_i_raw;
                            if !emit_fits {
                                blend = FpuF32::ONE;
                                emit_i = length_here_i.wrapping_sub(2);
                            }
                            let inv_blend = FpuF32::ONE - blend;
                            let rate = ldf(c, data_now.wrapping_add(AVSH_D_RATE));
                            let step = ldf(c, gp.wrapping_add(GP_UPDATE_TIME_STEP)) * rate;
                            let max_time = length_here * ldf(c, gp.wrapping_sub(GP_INV_30));
                            let candidate = time_local + step;
                            time_local = if candidate.lt(max_time) {
                                candidate
                            } else {
                                max_time
                            };
                            if !ft.lt(length_here) {
                                break;
                            }
                            let frames = c.lw(data_now.wrapping_add(AVSH_D_FRAMES)) as u32;
                            let i_off = emit_i.wrapping_mul(FRAME_SIZE as i32) as u32;
                            let base = frames.wrapping_add(i_off);
                            let vel_z = c.lb(base.wrapping_add(FRAME_VEL_Z)) as i32;
                            let vel_x = c.lb(base.wrapping_add(FRAME_VEL_X)) as i32;
                            let vel_y = c.lb(base.wrapping_add(FRAME_VEL_Y)) as i32;
                            let vz = FpuF32::from_i32(vel_z) * blend;
                            let vx = FpuF32::from_i32(vel_x) * blend;
                            let vy = FpuF32::from_i32(vel_y) * blend;
                            let vz = vz + vz;
                            let vx = vx + vx;
                            let vy = vy + vy;
                            let self_pos =
                                quad_words(c.bus.read128(self_addr.wrapping_add(AVSH_POS)));
                            let pos = vu_add4([vx.0, vy.0, vz.0, 0], self_pos);

                            let data_col = c.lw(self_addr.wrapping_add(AVSH_DATA)) as u32;
                            let patch_scale = ldf(c, gp.wrapping_add(GP_PATCH_COLOUR_SCALE2));
                            let alpha = ldf(c, self_addr.wrapping_add(AVSH_FADE));
                            let frames_col = c.lw(data_col.wrapping_add(AVSH_D_FRAMES)) as u32;
                            let col_base = frames_col.wrapping_add(i_off);
                            let next_b =
                                c.lbu(col_base.wrapping_add(FRAME_SIZE + FRAME_COL_B)) as i32;
                            let cur_r = c.lbu(col_base.wrapping_add(FRAME_COL_R)) as i32;
                            let next_r =
                                c.lbu(col_base.wrapping_add(FRAME_SIZE + FRAME_COL_R)) as i32;
                            let cur_g = c.lbu(col_base.wrapping_add(FRAME_COL_G)) as i32;
                            let cur_b = c.lbu(col_base.wrapping_add(FRAME_COL_B)) as i32;
                            let next_g =
                                c.lbu(col_base.wrapping_add(FRAME_SIZE + FRAME_COL_G)) as i32;
                            let next_b_f = FpuF32::from_i32(next_b) * blend;
                            let cur_r_f = FpuF32::from_i32(cur_r) * inv_blend;
                            let cur_b_f = FpuF32::from_i32(cur_b) * inv_blend;
                            let next_r_f = FpuF32::from_i32(next_r) * blend;
                            let cur_g_f = FpuF32::from_i32(cur_g) * inv_blend;
                            let next_g_f = FpuF32::from_i32(next_g) * blend;
                            let r = ((cur_r_f + next_r_f) * one_128).0;
                            let b = ((cur_b_f + next_b_f) * one_128).0;
                            let g = ((cur_g_f + next_g_f) * one_128).0;
                            let col = vu_scale4([r, g, b, alpha.0], patch_scale);
                            // `+0x1fc` is the emitter's `Cr0.w` (the colour range's alpha).
                            with_particle_emitter(
                                c,
                                self_addr + AVSH_EMITTER + PARTICLE_IN_DYNAMIC,
                                |p| p.cr0[3] = f32::from_bits(alpha.0),
                            );
                            let len_now = ldf(c, data_col.wrapping_add(AVSH_D_LENGTH));
                            let on = ft.lt(len_now);
                            let dt = ldf(c, gp.wrapping_sub(GP_EMITTER_DT));
                            let emitter = sx(self_addr.wrapping_add(AVSH_EMITTER)) as u64;
                            let zero_vec = sx(T4VECT_ZERO) as u64;
                            c.f[12] = dt.0;
                            with_stack(c, 0x20, |c, base| -> R<()> {
                                c.bus.write128(base, words_quad(pos));
                                c.bus.write128(base.wrapping_add(0x10), words_quad(col));
                                call_full(
                                    c,
                                    DYNAMIC_EMITTER_SPAWN_AT,
                                    [
                                        emitter,
                                        sx(base) as u64,
                                        zero_vec,
                                        sx(base.wrapping_add(0x10)) as u64,
                                        on as u64,
                                        emitter,
                                        zero_vec,
                                        0,
                                    ],
                                )?;
                                Ok(())
                            })?;

                            let thirty = FpuF32(THIRTY_BITS);
                            let frame_after = c.lw(self_addr) as i32;
                            let new_ft = time_local * thirty;
                            let i_new = new_ft.to_i32();
                            if i_new == frame_after {
                                ft = new_ft;
                                if event_due(c) {
                                    deliver_event_here(c, 0x002d_5948);
                                }
                                continue;
                            } else {
                                break;
                            }
                        }
                    }
                }

                let frame_now = c.lw(self_addr) as i32;
                let data_adv = c.lw(self_addr.wrapping_add(AVSH_DATA)) as u32;
                let adv_off = frame_now.wrapping_mul(FRAME_SIZE as i32) as u32;
                let frames_adv = c.lw(data_adv.wrapping_add(AVSH_D_FRAMES)) as u32;
                let adv_base = frames_adv.wrapping_add(adv_off);
                let vel_z = c.lb(adv_base.wrapping_add(FRAME_VEL_Z)) as i32;
                let vel_x = c.lb(adv_base.wrapping_add(FRAME_VEL_X)) as i32;
                let vel_y = c.lb(adv_base.wrapping_add(FRAME_VEL_Y)) as i32;
                let vz = FpuF32::from_i32(vel_z);
                let vx = FpuF32::from_i32(vel_x);
                let vy = FpuF32::from_i32(vel_y);
                let vz = vz + vz;
                let vx = vx + vx;
                let vy = vy + vy;
                let self_pos = quad_words(c.bus.read128(self_addr.wrapping_add(AVSH_POS)));
                let pos_new = vu_add4(self_pos, [vx.0, vy.0, vz.0, 0]);
                c.bus
                    .write128(self_addr.wrapping_add(AVSH_POS), words_quad(pos_new));

                let frame_axis = c.lw(self_addr) as i32;
                let data_axis = c.lw(self_addr.wrapping_add(AVSH_DATA)) as u32;
                let axis_off = frame_axis.wrapping_mul(FRAME_SIZE as i32) as u32;
                let frames_axis = c.lw(data_axis.wrapping_add(AVSH_D_FRAMES)) as u32;
                let axis_base = frames_axis.wrapping_add(axis_off);
                let ax_b = c.lb(axis_base.wrapping_add(FRAME_AXIS_X)) as i32;
                let ay_b = c.lb(axis_base.wrapping_add(FRAME_AXIS_Y)) as i32;
                let az_b = c.lb(axis_base.wrapping_add(FRAME_AXIS_Z)) as i32;
                let ax = FpuF32::from_i32(ax_b) * replay_axis_scale;
                let ay = FpuF32::from_i32(ay_b) * replay_axis_scale;
                let az = FpuF32::from_i32(az_b) * replay_axis_scale;
                let len = ((ax * ax + ay * ay) + az * az).sqrt();
                let axis = if len.eq_s(FpuF32::ZERO) {
                    [ax, ay, az]
                } else {
                    let inv = FpuF32::ONE.div(len);
                    [ax * inv, ay * inv, az * inv]
                };

                let frame_rot = c.lw(self_addr) as i32;
                let rot_off = frame_rot.wrapping_mul(FRAME_SIZE as i32) as u32;
                let angle_scale = ldf(c, gp.wrapping_sub(GP_REPLAY_ANGLE_SCALE));
                let data_rot = c.lw(self_addr.wrapping_add(AVSH_DATA)) as u32;
                let frames_rot = c.lw(data_rot.wrapping_add(AVSH_D_FRAMES)) as u32;
                let rot_base = frames_rot.wrapping_add(rot_off);
                let angle_byte = c.lbu(rot_base.wrapping_add(FRAME_ROT)) as i32;
                let angle = FpuF32::from_i32(angle_byte) * angle_scale;
                let rows = read_mat(c, self_addr.wrapping_add(AVSH_MAT));
                let rotated = rotate_frame_rows(c, &rows, axis, angle);
                write_mat(c, self_addr.wrapping_add(AVSH_MAT), &rotated);

                let f = c.lw(self_addr) as i32;
                let next_frame = f.wrapping_add(1);
                c.sw(self_addr.wrapping_add(AVSH_FRAME), next_frame as u32 as u64);
                if next_frame != frame {
                    if event_due(c) {
                        deliver_event_here(c, 0x002d_5900);
                    }
                    continue;
                } else {
                    break;
                }
            }
            c.sw(self_addr.wrapping_add(AVSH_EMITTING), 0);
        }
    }

    // Sample the frame pair `frame` / `frame + 1`.
    let frame_off = frame.wrapping_mul(FRAME_SIZE as i32) as u32;
    let data_res = c.lw(self_addr.wrapping_add(AVSH_DATA)) as u32;
    let one_128 = FpuF32(ONE_128_BITS);
    let frames_res = c.lw(data_res.wrapping_add(AVSH_D_FRAMES)) as u32;
    let res_base = frames_res.wrapping_add(frame_off);
    let vel_z = c.lb(res_base.wrapping_add(FRAME_VEL_Z)) as i32;
    let vel_x = c.lb(res_base.wrapping_add(FRAME_VEL_X)) as i32;
    let vel_y = c.lb(res_base.wrapping_add(FRAME_VEL_Y)) as i32;
    let vz = FpuF32::from_i32(vel_z) * frac;
    let vx = FpuF32::from_i32(vel_x) * frac;
    let vy = FpuF32::from_i32(vel_y) * frac;
    let vz = vz + vz;
    let vx = vx + vx;
    let vy = vy + vy;
    let self_pos_res = quad_words(c.bus.read128(self_addr.wrapping_add(AVSH_POS)));
    let pos = vu_add4([vx.0, vy.0, vz.0, 0], self_pos_res);

    let data_col = c.lw(self_addr.wrapping_add(AVSH_DATA)) as u32;
    let patch_scale = ldf(c, gp.wrapping_add(GP_PATCH_COLOUR_SCALE2));
    let frames_col = c.lw(data_col.wrapping_add(AVSH_D_FRAMES)) as u32;
    let alpha = ldf(c, self_addr.wrapping_add(AVSH_FADE));
    let col_base = frames_col.wrapping_add(frame_off);
    let next_b = c.lbu(col_base.wrapping_add(FRAME_SIZE + FRAME_COL_B)) as i32;
    let cur_r = c.lbu(col_base.wrapping_add(FRAME_COL_R)) as i32;
    let next_r = c.lbu(col_base.wrapping_add(FRAME_SIZE + FRAME_COL_R)) as i32;
    let cur_g = c.lbu(col_base.wrapping_add(FRAME_COL_G)) as i32;
    let next_g = c.lbu(col_base.wrapping_add(FRAME_SIZE + FRAME_COL_G)) as i32;
    let cur_b = c.lbu(col_base.wrapping_add(FRAME_COL_B)) as i32;
    let cur_r_f = FpuF32::from_i32(cur_r) * ifrac;
    let next_r_f = FpuF32::from_i32(next_r) * frac;
    let cur_g_f = FpuF32::from_i32(cur_g) * ifrac;
    let next_g_f = FpuF32::from_i32(next_g) * frac;
    let cur_b_f = FpuF32::from_i32(cur_b) * ifrac;
    let next_b_f = FpuF32::from_i32(next_b) * frac;
    let r = ((cur_r_f + next_r_f) * one_128).0;
    let g = ((cur_g_f + next_g_f) * one_128).0;
    let b = ((cur_b_f + next_b_f) * one_128).0;
    let col = vu_scale4([r, g, b, alpha.0], patch_scale);
    let fd_rows = read_mat(c, self_addr.wrapping_add(AVSH_MAT));

    let data_axis = c.lw(self_addr.wrapping_add(AVSH_DATA)) as u32;
    let final_axis_scale = ldf(c, gp.wrapping_sub(GP_FINAL_AXIS_SCALE));
    let frames_axis = c.lw(data_axis.wrapping_add(AVSH_D_FRAMES)) as u32;
    let axis_base = frames_axis.wrapping_add(frame_off);
    let ax_b = c.lb(axis_base.wrapping_add(FRAME_AXIS_X)) as i32;
    let ay_b = c.lb(axis_base.wrapping_add(FRAME_AXIS_Y)) as i32;
    let az_b = c.lb(axis_base.wrapping_add(FRAME_AXIS_Z)) as i32;
    let ax = FpuF32::from_i32(ax_b) * final_axis_scale;
    let ay = FpuF32::from_i32(ay_b) * final_axis_scale;
    let az = FpuF32::from_i32(az_b) * final_axis_scale;
    let len = ((ax * ax + ay * ay) + az * az).sqrt();
    let axis_f = if len.eq_s(FpuF32::ZERO) {
        [ax, ay, az]
    } else {
        let inv = FpuF32::ONE.div(len);
        [ax * inv, ay * inv, az * inv]
    };

    let angle_rad_scale = ldf(c, gp.wrapping_sub(GP_ANGLE_RAD));
    let inv_255 = ldf(c, gp.wrapping_sub(GP_INV_255));
    let frames_rot = c.lw(data_axis.wrapping_add(AVSH_D_FRAMES)) as u32;
    let rot_base = frames_rot.wrapping_add(frame_off);
    let angle_byte = c.lbu(rot_base.wrapping_add(FRAME_ROT)) as i32;
    let angle = (frac * (FpuF32::from_i32(angle_byte) * angle_rad_scale)) * inv_255;
    let fd_rot = rotate_frame_rows(c, &fd_rows, axis_f, angle);

    Ok(SampleFrame {
        pos,
        col,
        mat: fd_rot,
    })
}

// --- Adapter. ----------------------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_avalanche_sample_history(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = avalanche_sample_history(
        c,
        crate::abi::arg(c, 0),
        crate::abi::arg64(c, 1),
        crate::abi::farg(c, 0),
    );
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[(
    0x002d_5778,
    a_avalanche_sample_history,
    "Avalanche_SampleHistory",
)];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, elf_image, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n27/gates.tsv` row `avalanche_3`).
    const GATE: u32 = DATA + 0x3cd0;
    const MAGIC: u32 = 0x5e27_0005;
    /// `Math_SinCos` (0x31be50), already owned natively; its old calls are dropped from the
    /// boundary call log.
    const MATH_SIN_COS: u32 = 0x0031_be50;

    // Private fixture range: DATA + 0x174_0000 .. DATA + 0x178_0000.
    const FIX: u32 = DATA + 0x174_0000;
    const RESULT: u32 = FIX + 0x3f000;
    const SELF: u32 = FIX + 0x1000;
    const OUT: u32 = FIX + 0x2000;
    const DATA_REC: u32 = FIX + 0x3000;
    const FRAMES: u32 = FIX + 0x4000;

    fn put8(c: &mut Cpu, a: u32, v: u8) {
        c.bus.write8(a, v);
    }

    fn put16(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
    }

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put_vec(c: &mut Cpu, a: u32, v: [u32; 4]) {
        c.bus.write128(a, words_quad(v));
    }

    // --- Gated fake callee. --------------------------------------------------------------------

    fn fake_spawn_at(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_spawn_at),
                ssx3_ee::s12::f_003717c0__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, 0x0037_17c0, ra);
    }

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s12::OVERRIDE_003717C0),
                fake_spawn_at,
                prev_cell(fake_spawn_at),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    fn prepare(c: &mut Cpu, seed: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ 0x002d_5778, 0);
        c.pc = 0x002d_5778;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        elf_image(c);
        let origin = [0u32, 0, 0, 0x3f80_0000];
        let ident = [
            0x3f80_0000u32,
            0,
            0,
            0,
            0,
            0x3f80_0000,
            0,
            0,
            0,
            0,
            0x3f80_0000,
            0,
            0,
            0,
            0,
            0x3f80_0000,
        ];
        for (i, w) in origin.into_iter().enumerate() {
            put32(c, T4VECT_ORIGIN + 4 * i as u32, w);
        }
        for (i, w) in ident.into_iter().enumerate() {
            put32(c, T4MAT_IDENTITY + 4 * i as u32, w);
        }
        put32(c, GAME_GP + GP_UPDATE_TIME_STEP, 0x3c88_8889);
        put32(c, GAME_GP + GP_PATCH_COLOUR_SCALE2, 0x3f80_0000);
        arm(c);
        r
    }

    fn old_sample(c: &mut Cpu) {
        ssx3_ee::s09::f_002d5778__generated(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn new_sample(c: &mut Cpu) {
        a_avalanche_sample_history(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn drop_sin_cos(_c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        if r[0] as u32 == MATH_SIN_COS {
            fakes::Map::Drop(0)
        } else {
            fakes::Map::Keep
        }
    }

    // --- Avalanche_SampleHistory. --------------------------------------------------------------
    // Branches reached: the time/frame clamp (fractional and integral history lengths); no replay
    // (frame == self->frame), frame 0 reset, backwards-step reset plus replay, forward replay from
    // a nonzero frame; emitting off and on (including multiple inner iterations at rates 0.25,
    // 0.5, 1, 2, 4 and the bottom inner-loop exit), zero and nonzero rotation axes in both the
    // replay and final normalisations, and the final frame-pair sample (position, colour,
    // orientation). Not reached: the emit-loop axis clamp and `ft < length` guard (the inner
    // loop's frame invariant keeps ft below length), loop back-edge event delivery (no cycles
    // charged) and callee unwind paths. The old body's Math_SinCos calls are dropped from the
    // call log (the pure core replaces them); the fixture loads the image's .lit4 constants for
    // the real generated Math_SinCos and the gp-relative scales.

    #[test]
    fn avalanche_sample_history_boundary() {
        let setup = |c: &mut Cpu, seed: u32| {
            let mut r = prepare(c, seed);
            let len = 3 + (seed % 6);
            let len_f = if seed % 5 == 4 {
                len as f32 + 0.5
            } else {
                len as f32
            };

            for i in 0..(0x300u32 / 4) {
                put32(c, SELF + 4 * i, r.next_u32());
            }
            for i in 0..(0x120u32 / 4) {
                put32(c, DATA_REC + 4 * i, r.next_u32());
            }
            put32(c, DATA_REC + AVSH_D_LENGTH, len_f.to_bits());
            let life = match seed % 4 {
                0 => 1000.0f32.to_bits(),
                1 => 0.1f32.to_bits(),
                2 => (len as f32).to_bits(),
                _ => f32::from_bits(r.f32(20.0)).abs().to_bits(),
            };
            put32(c, DATA_REC + 0x104, life);
            put32(c, DATA_REC + 0x108, r.f32(2.0));
            let mode: u16 = if seed % 3 == 0 {
                2
            } else {
                (r.next_u32() & 0xffff) as u16
            };
            put16(c, DATA_REC + 0xf0, mode);
            let rate = match seed % 5 {
                1 => 0.25f32,
                2 => 0.5f32,
                3 => 4.0f32,
                4 => 2.0f32,
                _ => 1.0f32,
            };
            put32(c, DATA_REC + AVSH_D_RATE, rate.to_bits());
            put_vec(
                c,
                DATA_REC + AVSH_D_START,
                [r.f32(5.0), r.f32(5.0), r.f32(5.0), r.f32(5.0)],
            );
            put32(c, DATA_REC + AVSH_D_FRAMES, FRAMES);
            fill(c, &mut r, FRAMES, 0x40);
            for i in 0..(len + 3) {
                let rec = FRAMES + 10 * i;
                if seed % 4 == 0 || (seed % 7 == 0 && i % 2 == 0) {
                    put8(c, rec + FRAME_AXIS_X, 0);
                    put8(c, rec + FRAME_AXIS_Y, 0);
                    put8(c, rec + FRAME_AXIS_Z, 0);
                } else if r.next_u32() % 5 == 0 {
                    put8(c, rec + FRAME_AXIS_X, 0x40);
                }
            }

            let target = (seed / 2) % (len + 2);
            let target_eff = if target + 1 >= len { len - 2 } else { target };
            let frame_now = match (seed / 3) % 5 {
                0 => target_eff,
                1 => 0,
                2 => target_eff + 1,
                3 => target_eff.saturating_sub(1),
                _ => r.next_u32() % (len + 1),
            };
            put32(c, SELF + AVSH_FRAME, frame_now);
            put32(c, SELF + AVSH_EMITTING, if seed % 3 != 1 { 1 } else { 0 });
            put_vec(
                c,
                SELF + AVSH_POS,
                [r.f32(9.0), r.f32(9.0), r.f32(9.0), r.f32(9.0)],
            );
            for i in 0..16u32 {
                put32(c, SELF + AVSH_MAT + 4 * i, r.f32(4.0));
            }
            put32(c, SELF + AVSH_FADE, r.f32(1.0));
            put32(c, SELF + AVSH_DATA, DATA_REC);
            for i in 0..(0x60u32 / 4) {
                put32(c, OUT + 4 * i, 0xdead_0000 + i);
            }

            let frac = [0.0f32, 0.25, 0.75][(seed % 3) as usize];
            c.g[A0][0] = OUT as u64;
            let high = match seed % 4 {
                0 => 0u64,
                1 => 0xdead_beef_0000_0000,
                2 => 0xffff_ffff_0000_0000,
                _ => (r.next_u32() as u64) << 32,
            };
            c.g[A1][0] = high | SELF as u64;
            c.g[A2][0] = r.next_u32() as u64;
            c.g[A3][0] = r.next_u32() as u64;
            c.f[12] = ((target as f32 + frac) / 30.0f32).to_bits();
            c.f[13] = r.edge_f32();
        };
        fakes::boundary_mapped(old_sample, new_sample, 160, &setup, drop_sin_cos, &[]);
        // And with each call in turn not coming back.
        fakes::boundary_mapped_unwinding(
            old_sample,
            new_sample,
            480,
            24,
            &setup,
            drop_sin_cos,
            &[],
        );
    }
}
