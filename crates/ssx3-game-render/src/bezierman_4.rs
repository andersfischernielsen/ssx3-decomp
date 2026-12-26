//! `bezierman_4` (render), native (`docs/plans/single-loop.md`, cluster n25, list
//! `list-n25-render-bezierman-4`): the end of the Bezier terrain pass, `PS2BezierMan_v18`.
//!
//! The graphics manager, the render-state stack, the Bezier manager, the patch lists, the
//! deferred manager and the object providing the view matrix stay in guest RAM at their real
//! layouts and addresses, reached through the named offsets below. Calls into code that is still
//! register-level stay `call_guest` calls by address with whole 64-bit argument lanes, so the call
//! logs match the generated twin's; `Math_SinCos`'s two output words live in a scratch frame the
//! size of the old body's `0x320`-byte frame, at the old body's offsets (the accepted bridge to
//! the installed `Math_SinCos` owner; the boundary fixture's gated fake writes them too).
//!
//! Floats: the camera-angle reductions and the rotation-matrix entries use [`FpuF32`] in the old
//! body's operation order (the same truncating PS2 arithmetic as `mul_s`/`add_s`/`sub_s`); the
//! VU0 matrix products (`vmula`/`vmadda`/`vmadda`/`vmadd`) run lane by lane on [`VuF32`] through
//! [`row_combine`]. The matrix results are written to the Bezier manager at their real fields.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers (apart from
//! the `Math_SinCos` output words), event back-edge delivery timing (native code charges no
//! cycles, so the 60 Hz boundary fixtures never make an event due), stale argument registers for
//! callees that ignore them, the old body's FPU/VU0 scratch leftovers (the final guest call,
//! `PS2BezierMan_RenderPatchFX`, leaves the VU0 state on every path), and the incidental `v0` of
//! this void function. Kernel services: none.

use crate::abi::arg;
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::events::{deliver_event_here, event_due};
use crate::ps2f::{FpuF32, VuF32};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;

type R<T> = Result<T, Unwound>;
type V4 = [VuF32; 4];
type Mat4 = [V4; 4];

// --- Guest functions still called by address. --------------------------------------------------

const UPDATE_VIEW_MATRICES: u32 = 0x0037_d968;
const MATH_SIN_COS: u32 = 0x0031_be50;
const MARK_USED: u32 = 0x0037_4a88;
const MARK_USED_MIXED: u32 = 0x0037_4ae0;
const RELEASE_UNUSED: u32 = 0x0037_4b38;
const DEFER_FIND: u32 = 0x0039_4ed0;
const DEFER_FIND1: u32 = 0x0039_5000;
const CACHE_PATCH: u32 = 0x0037_47a0;
const BUILD_PATCH_PACKET: u32 = 0x0038_c788;
const EMIT_PATCH_TYPE1: u32 = 0x0038_ca70;
const EMIT_PATCH_TYPE2: u32 = 0x0038_ce20;
const COMPUTE_SORT_KEY: u32 = 0x0036_4240;
const APPEND_PACKET: u32 = 0x0036_2978;
const RENDER_PATCH_FX: u32 = 0x0038_d968;

// --- Guest data, layouts and constants. --------------------------------------------------------

/// Graphics-manager pointer in the `gp`-relative global slot.
const GM_PTR_GP: u32 = 0x2a90;
const GM_VIEW_INDEX: u32 = 0x274;
const GM_STATE_TOP: u32 = 0xe84;
const GM_VIEW_OBJECT: u32 = 0x10d8;
const GM_DEFER_MAN: u32 = 0x18f0;
const GM_CURSOR: u32 = 0x5a00;
const GM_MAT_VALID: u32 = 0x6b90;

/// View-object fields (the call the generated body makes through the object's slot).
const VIEW_OBJECT_DELTA: u32 = 0x118;
const VIEW_OBJECT_FN: u32 = 0x11c;

/// Bezier-manager fields.
const PATCH_CACHE: u32 = 0x10;
const SHINE_MATRIX: u32 = 0x360;
const SPARKLE_MATRIX: u32 = 0x3e0;
const SPARKLE_COLOUR: u32 = 0x420;
const SPARKLE_SIZE: u32 = 0x430;
const SPARKLE_MIN_SIZE: u32 = 0x434;
const SPARKLE_MAX_SIZE: u32 = 0x438;
const PATCH4_COUNT: u32 = 0x458;
const PATCH4: u32 = 0x45c;
const PATCH6_COUNT: u32 = 0x3c9c;
const PATCH6: u32 = 0x3ca0;
const PATCH8_COUNT: u32 = 0x4a60;
const PATCH8: u32 = 0x4a64;
const MIX_COUNT: u32 = 0x4d84;
const MIX: u32 = 0x4d88;
const MIX_EDGE_LODS: u32 = 0x10;
const MIX_STRIDE: u32 = 0x14;
const PATCH_STRIDE: u32 = 0x10;
const DEFERRED_COUNT: u32 = 0x5364;
const DEFERRED_PATCHES: u32 = 0x5368;
const DEFERRED_STRIDE: u32 = 0x10;

/// Deferred-manager fields (the sparse offsets the old body reaches through `dm`).
const DM_BUCKET_COUNT: u32 = 0x57494;
const DM_BUCKETS: u32 = 0x57498;
const DM_BUCKET_STRIDE: u32 = 0x20;
const DM_HASH: u32 = 0x678a0;
const DM_KEY_COUNT: u32 = 0x67ca4;
const DM_KEYS: u32 = 0x67ca8;
const DM_MATRIX: u32 = 0x69cc0;
const DM_MATRIX_SLOT: u32 = 0x69cc4;

/// `gp`-relative constants read by the shine/sparkle matrix setup (all in `.lit4`/nearby data).
const GP_ANGLE_FRAC: u32 = 0x26bc; // gp - 0x26bc: 1/(2*pi) style reduction scale
const GP_TWO_PI: u32 = 0x26b8; // gp - 0x26b8: 2*pi
const GP_SHINE_SCALE: u32 = 0x1350; // gp + 0x1350: D_004A4440
const GP_SPIN_SCALE: u32 = 0x1254; // gp + 0x1254: cDetailSystem_m_SpinScale
const GP_SPARKLE_SIZE: u32 = 0x125c;
const GP_SPARKLE_MIN: u32 = 0x1260;
const GP_SPARKLE_MAX: u32 = 0x1264;

/// Absolute `.bss`/`.data` tables the old body reads (seeded by the game, zeros otherwise).
const X_AXIS: u32 = 0x004f_f140;
const Y_AXIS: u32 = 0x004f_f150;
const Z_AXIS: u32 = 0x004f_f160;
const IDENTITY_MATRIX: u32 = 0x004f_f1a0;
const SHINE_BASE_MATRIX: u32 = 0x0050_49c0;
const HP_TABLE: u32 = 0x0044_b9d0;

/// The old frame's size and the `Math_SinCos` output slots inside it.
const FRAME_SIZE: u32 = 0x320;
const COS_OUT_AY: u32 = 0x1f0;
const COS_OUT_AX: u32 = 0x1f8;
const COS_OUT_RY: u32 = 0x200;
const COS_OUT_RX: u32 = 0x208;
const COS_OUT_RZ: u32 = 0x210;
const COS_OUT_RY2: u32 = 0x218;
const COS_OUT_RX2: u32 = 0x220;
const COS_OUT_RZ2: u32 = 0x228;

/// Loop back-edge heads for event delivery.
const PATCH8_LOOP_HEAD: u32 = 0x0038_bec0;
const PATCH6_LOOP_HEAD: u32 = 0x0038_bf48;
const PATCH4_LOOP_HEAD: u32 = 0x0038_bfc8;
const MIX_LOOP_HEAD: u32 = 0x0038_c078;
const DEFERRED_LOOP_HEAD: u32 = 0x0038_c2a8;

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
fn rdf(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(rd32(c, a))
}

#[inline]
fn wrf(c: &mut Cpu, a: u32, v: FpuF32) {
    wr32(c, a, v.0);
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

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_guest(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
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

fn wrq(c: &mut Cpu, a: u32, v: V4) {
    let q =
        (v[0].0 as u128) | (v[1].0 as u128) << 32 | (v[2].0 as u128) << 64 | (v[3].0 as u128) << 96;
    c.bus.write128(a, q);
}

fn rows_at(c: &mut Cpu, a: u32) -> Mat4 {
    [
        rdq(c, a),
        rdq(c, a.wrapping_add(0x10)),
        rdq(c, a.wrapping_add(0x20)),
        rdq(c, a.wrapping_add(0x30)),
    ]
}

fn write_matrix(c: &mut Cpu, a: u32, m: Mat4) {
    for (k, row) in m.into_iter().enumerate() {
        wrq(c, a.wrapping_add(0x10 * k as u32), row);
    }
}

/// The old VU0 `mula`/`madda`/`madda`/`madd` row combination, lane by lane.
fn row_combine(rows: &Mat4, v: V4) -> V4 {
    let mut out = [VuF32::ZERO; 4];
    for l in 0..4 {
        let acc = rows[0][l] * v[0];
        let acc = VuF32::madd(acc, rows[1][l], v[1]);
        let acc = VuF32::madd(acc, rows[2][l], v[2]);
        out[l] = VuF32::madd(acc, rows[3][l], v[3]);
    }
    out
}

fn mat_mul(a: &Mat4, b: &Mat4) -> Mat4 {
    std::array::from_fn(|i| row_combine(a, b[i]))
}

fn wrap_turn(angle: FpuF32, frac_scale: FpuF32, two_pi: FpuF32) -> FpuF32 {
    let scaled = angle * frac_scale;
    let n = scaled.to_i32();
    let frac = scaled - FpuF32::from_i32(n);
    frac * two_pi
}

fn hash8(k: u32) -> u32 {
    let s = k as i32;
    let a = s.wrapping_shl(5).wrapping_add(s);
    let b = ((s >> 8).wrapping_shl(5).wrapping_add(s)) >> 8;
    let c = ((s >> 16).wrapping_shl(5).wrapping_add(s)) >> 16;
    let d = ((s >> 24).wrapping_shl(5).wrapping_add(s)) >> 24;
    ((a ^ b ^ c ^ d) as u32) & 0xff
}

fn key_transform(key: u32) -> u32 {
    let lo = (((key << 16) as i32) >> 16) as u32;
    let hi = ((key as i32 >> 16).wrapping_add(2) as u32) << 16;
    lo | hi
}

fn read_axis(c: &mut Cpu, a: u32) -> [FpuF32; 3] {
    let x = rdf(c, a);
    let y = rdf(c, a.wrapping_add(4));
    let z = rdf(c, a.wrapping_add(8));
    [x, y, z]
}

fn rotate_rows(m: &Mat4, axis: [FpuF32; 3], sin: FpuF32, cos: FpuF32) -> Mat4 {
    let t = FpuF32::ONE - cos;
    let [x, y, z] = axis;
    let tx = t * x;
    let ty = t * y;
    let tz = t * z;
    let sx = sin * x;
    let sy = sin * y;
    let sz = sin * z;
    let r00 = (tx * x) + cos;
    let r01 = (ty * x) - sz;
    let r02 = (tz * x) + sy;
    let r10 = (tx * y) + sz;
    let r11 = (ty * y) + cos;
    let r12 = (tz * y) - sx;
    let r20 = (tx * z) - sy;
    let r21 = (ty * z) + sx;
    let r22 = (tz * z) + cos;
    let r = [
        [VuF32(r00.0), VuF32(r01.0), VuF32(r02.0), VuF32::ZERO],
        [VuF32(r10.0), VuF32(r11.0), VuF32(r12.0), VuF32::ZERO],
        [VuF32(r20.0), VuF32(r21.0), VuF32(r22.0), VuF32::ZERO],
        [VuF32::ZERO, VuF32::ZERO, VuF32::ZERO, VuF32::ONE],
    ];
    mat_mul(m, &r)
}

fn sin_cos_at(c: &mut Cpu, angle: FpuF32, frame: u32, slot: u32) -> R<(FpuF32, FpuF32)> {
    c.f[12] = angle.0;
    let out_sin = frame.wrapping_add(slot);
    let out_cos = frame.wrapping_add(slot.wrapping_add(4));
    call_guest(
        c,
        MATH_SIN_COS,
        [sx(out_sin), sx(out_cos), 0, 0, 0, 0, 0, 0],
    )?;
    let s = rdf(c, out_sin);
    let co = rdf(c, out_cos);
    Ok((s, co))
}

#[allow(clippy::too_many_arguments)]
fn run_uniform_list(
    c: &mut Cpu,
    bm: u32,
    cache: u32,
    view_idx: u32,
    cursor_ptr: u32,
    count_off: u32,
    list_off: u32,
    lod: u32,
    force_normals_zero: bool,
    loop_head: u32,
) -> R<()> {
    let count = rd32(c, bm.wrapping_add(count_off)) as i32;
    if count <= 0 {
        return Ok(());
    }
    let mut entry = bm.wrapping_add(list_off);
    let mut index: i32 = 0;
    loop {
        let rec = c.lh(entry.wrapping_add(0xc)) as i16;
        if rec < 0 {
            let mp = rd32(c, entry);
            let normals = if force_normals_zero {
                false
            } else {
                (rd32(c, mp.wrapping_add(0xc)) & 0x0060_0000) != 0
            };
            let ret = call_guest(
                c,
                CACHE_PATCH,
                [
                    sx(cache),
                    sx(mp),
                    sx(lod),
                    sx(view_idx),
                    sx(normals as u32),
                    0,
                    0,
                    0,
                ],
            )?;
            let low16 = ret as u16;
            c.sh(entry.wrapping_add(0xc), low16 as u64);
            if (low16 as i16) >= 0 {
                call_guest(
                    c,
                    BUILD_PATCH_PACKET,
                    [sx(bm), sx(lod), sx(low16 as u32), 0, 0, 0, 0, 0],
                )?;
            }
        }
        index = index.wrapping_add(1);
        let rec_signed = c.lh(entry.wrapping_add(0xc)) as i64;
        call_guest(
            c,
            EMIT_PATCH_TYPE1,
            [
                sx(bm),
                sx(lod),
                rec_signed as u64,
                sx(entry),
                sx(cursor_ptr),
                0,
                0,
                0,
            ],
        )?;
        let count_now = rd32(c, bm.wrapping_add(count_off)) as i32 as i64;
        entry = entry.wrapping_add(PATCH_STRIDE);
        if !((index as i64) < count_now) {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, loop_head);
        }
    }
    Ok(())
}

fn run_mixed_list(c: &mut Cpu, bm: u32, cache: u32, view_idx: u32, cursor_ptr: u32) -> R<()> {
    let count = rd32(c, bm.wrapping_add(MIX_COUNT)) as i32;
    if count <= 0 {
        return Ok(());
    }
    let mut entry = bm.wrapping_add(MIX);
    let mut edge = bm.wrapping_add(MIX).wrapping_add(MIX_EDGE_LODS);
    let mut index: i32 = 0;
    loop {
        let rec = c.lh(entry.wrapping_add(0xc)) as i16;
        if rec < 0 {
            let mp = rd32(c, entry);
            let normals = (rd32(c, mp.wrapping_add(0xc)) & 0x0060_0000) != 0;
            let ret = call_guest(
                c,
                CACHE_PATCH,
                [
                    sx(cache),
                    sx(mp),
                    sx(2),
                    sx(view_idx),
                    sx(normals as u32),
                    0,
                    0,
                    0,
                ],
            )?;
            let low16 = ret as u16;
            c.sh(entry.wrapping_add(0xc), low16 as u64);
            if (low16 as i16) >= 0 {
                call_guest(
                    c,
                    BUILD_PATCH_PACKET,
                    [sx(bm), sx(2), sx(low16 as u32), 0, 0, 0, 0, 0],
                )?;
            }
        }
        index = index.wrapping_add(1);
        let rec_signed = c.lh(entry.wrapping_add(0xc)) as i64;
        call_guest(
            c,
            EMIT_PATCH_TYPE2,
            [
                sx(bm),
                rec_signed as u64,
                sx(entry),
                sx(edge),
                sx(cursor_ptr),
                0,
                0,
                0,
            ],
        )?;
        let count_now = rd32(c, bm.wrapping_add(MIX_COUNT)) as i32 as i64;
        edge = edge.wrapping_add(MIX_STRIDE);
        entry = entry.wrapping_add(MIX_STRIDE);
        if !((index as i64) < count_now) {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, MIX_LOOP_HEAD);
        }
    }
    Ok(())
}

// --- PS2BezierMan_v18 (0x0038b370). ------------------------------------------------------------

/// `void PS2BezierMan_v18(PS2BezierMan* self)` (0x38b370): end the terrain pass.
pub fn ps2_bezier_man_v18(c: &mut Cpu, bm: u32) -> R<()> {
    with_frame(c, FRAME_SIZE, |c, frame| {
        let gp = c.g[GP][0] as u32;
        let gm = rd32(c, gp.wrapping_add(GM_PTR_GP));
        let cursor_ptr = gm.wrapping_add(GM_CURSOR);

        wr32(c, bm.wrapping_add(DEFERRED_COUNT), 0);
        let top = rd32(c, gm.wrapping_add(GM_STATE_TOP));
        let f0 = rd32(c, top) & !0xc;
        wr32(c, top, f0);
        let top = rd32(c, gm.wrapping_add(GM_STATE_TOP));
        let f0 = rd32(c, top) | 0x30;
        wr32(c, top, f0);
        let dm = rd32(c, gm.wrapping_add(GM_DEFER_MAN));
        if rd32(c, gm.wrapping_add(GM_MAT_VALID)) == 0 {
            call_guest(c, UPDATE_VIEW_MATRICES, [sx(gm), 0, 0, 0, 0, 0, 0, 0])?;
        }

        // --- View matrix, its orthonormal inverse, and the shine matrix. ---
        let matrix = rd32(c, dm.wrapping_add(DM_MATRIX));
        let obj = rd32(c, gm.wrapping_add(GM_VIEW_OBJECT));
        let delta = c.lh(obj.wrapping_add(VIEW_OBJECT_DELTA)) as u32;
        let view_target = rd32(c, obj.wrapping_add(VIEW_OBJECT_FN));
        let view_ptr = call_guest(
            c,
            view_target,
            [sx(gm.wrapping_add(delta)), 0, 0, 0, 0, 0, 0, 0],
        )? as u32;
        let view = rows_at(c, view_ptr);
        let view_idx = rd32(c, gm.wrapping_add(GM_VIEW_INDEX));

        let mut t = view;
        t[0][1] = view[1][0];
        t[1][0] = view[0][1];
        t[0][2] = view[2][0];
        t[2][0] = view[0][2];
        t[1][2] = view[2][1];
        t[2][1] = view[1][2];

        let neg_one = VuF32(0xbf80_0000);
        let p_vec = [
            view[3][0] * neg_one,
            view[3][1] * neg_one,
            view[3][2] * neg_one,
            VuF32::ZERO,
        ];
        let inv = row_combine(&t, p_vec);
        t[3] = [inv[0], inv[1], inv[2], VuF32::ONE];

        let frac_scale = rdf(c, gp.wrapping_sub(GP_ANGLE_FRAC));
        let two_pi = rdf(c, gp.wrapping_sub(GP_TWO_PI));
        let shine_scale = rdf(c, gp.wrapping_add(GP_SHINE_SCALE));
        let cam_x = FpuF32(t[3][0].0);
        let cam_y = FpuF32(t[3][1].0);
        let cam_z = FpuF32(t[3][2].0);

        let ay = wrap_turn(cam_y * shine_scale, frac_scale, two_pi);
        let ax = wrap_turn(cam_x * shine_scale, frac_scale, two_pi);
        let (sin1, cos1) = sin_cos_at(c, ay, frame, COS_OUT_AY)?;
        let (sin2, cos2) = sin_cos_at(c, ax, frame, COS_OUT_AX)?;

        let one = VuF32::ONE;
        let zero = VuF32::ZERO;
        let a: Mat4 = [
            [one, zero, zero, zero],
            [zero, VuF32(sin1.0), VuF32(cos1.0), zero],
            [zero, VuF32((-cos1).0), VuF32(sin1.0), zero],
            [zero, zero, zero, one],
        ];
        let b: Mat4 = [
            [VuF32(sin2.0), zero, VuF32((-cos2).0), zero],
            [zero, one, zero, zero],
            [VuF32(cos2.0), zero, VuF32(sin2.0), zero],
            [zero, zero, zero, one],
        ];
        let rot = mat_mul(&a, &b);
        let shine_base = rows_at(c, SHINE_BASE_MATRIX);
        let shine = mat_mul(&shine_base, &rot);
        write_matrix(c, bm.wrapping_add(SHINE_MATRIX), shine);

        // --- Sparkle rotation matrix (three axis rotations). ---
        let spin = rdf(c, gp.wrapping_add(GP_SPIN_SCALE));
        let ry = wrap_turn(cam_y * spin, frac_scale, two_pi);
        let rx = wrap_turn(cam_x * spin, frac_scale, two_pi);
        let rz = wrap_turn(cam_z * spin, frac_scale, two_pi);
        // The old body computes these three (unused) sine/cosine pairs before the rotations.
        let _ = sin_cos_at(c, ry, frame, COS_OUT_RY)?;
        let _ = sin_cos_at(c, rx, frame, COS_OUT_RX)?;
        let _ = sin_cos_at(c, rz, frame, COS_OUT_RZ)?;

        let identity = rows_at(c, IDENTITY_MATRIX);
        write_matrix(c, bm.wrapping_add(SPARKLE_MATRIX), identity);
        let mut sparkle = identity;
        let (s, co) = sin_cos_at(c, ry, frame, COS_OUT_RY2)?;
        let axis = read_axis(c, X_AXIS);
        sparkle = rotate_rows(&sparkle, axis, s, co);
        write_matrix(c, bm.wrapping_add(SPARKLE_MATRIX), sparkle);
        c.f[12] = (s * axis[0]).0;
        c.f[13] = (s * axis[2]).0;

        let (s, co) = sin_cos_at(c, rx, frame, COS_OUT_RX2)?;
        let axis = read_axis(c, Y_AXIS);
        sparkle = rotate_rows(&sparkle, axis, s, co);
        write_matrix(c, bm.wrapping_add(SPARKLE_MATRIX), sparkle);
        c.f[12] = (s * axis[0]).0;
        c.f[13] = (s * axis[2]).0;

        let (s, co) = sin_cos_at(c, rz, frame, COS_OUT_RZ2)?;
        let axis = read_axis(c, Z_AXIS);
        sparkle = rotate_rows(&sparkle, axis, s, co);
        write_matrix(c, bm.wrapping_add(SPARKLE_MATRIX), sparkle);
        c.f[12] = (s * axis[0]).0;
        c.f[13] = (s * axis[2]).0;

        let colour = [VuF32(0x4300_0000); 4];
        wrq(c, bm.wrapping_add(SPARKLE_COLOUR), colour);
        let size = rdf(c, gp.wrapping_add(GP_SPARKLE_SIZE));
        wrf(c, bm.wrapping_add(SPARKLE_SIZE), size);
        let min_size = rdf(c, gp.wrapping_add(GP_SPARKLE_MIN));
        wrf(c, bm.wrapping_add(SPARKLE_MIN_SIZE), min_size);
        let max_size = rdf(c, gp.wrapping_add(GP_SPARKLE_MAX));
        wrf(c, bm.wrapping_add(SPARKLE_MAX_SIZE), max_size);

        // --- Push a copy of the render-state entry and set this pass's state words. ---
        let old_top = rd32(c, gm.wrapping_add(GM_STATE_TOP));
        let new_top = old_top.wrapping_add(0x14);
        let mut bytes = [0u8; 0x14];
        for (i, b) in bytes.iter_mut().enumerate() {
            *b = c.bus.read8(old_top.wrapping_add(i as u32));
        }
        for (i, b) in bytes.into_iter().enumerate() {
            c.bus.write8(new_top.wrapping_add(i as u32), b);
        }
        wr32(c, gm.wrapping_add(GM_STATE_TOP), new_top);
        let v = (rd32(c, new_top.wrapping_add(8)) & !0x3e0) | 0x40;
        wr32(c, new_top.wrapping_add(8), v);
        let v = rd32(c, new_top.wrapping_add(4)) & !3;
        wr32(c, new_top.wrapping_add(4), v);
        let v = rd32(c, new_top.wrapping_add(8)) & 0xe000_03ff;
        wr32(c, new_top.wrapping_add(8), v);
        let v = (rd32(c, new_top.wrapping_add(4)) & 0xfe7f_ffff) | 0x0080_0000;
        wr32(c, new_top.wrapping_add(4), v);
        let v = rd32(c, new_top.wrapping_add(4)) & 0xffcf_ffff;
        wr32(c, new_top.wrapping_add(4), v);
        let v = (rd32(c, new_top.wrapping_add(4)) & 0xfff0_0fff) | 0x0001_4000;
        wr32(c, new_top.wrapping_add(4), v);
        let v = (rd32(c, new_top.wrapping_add(4)) & !0x7c) | 4;
        wr32(c, new_top.wrapping_add(4), v);
        let v = (rd32(c, new_top.wrapping_add(4)) & !0xf80) | 0x400;
        wr32(c, new_top.wrapping_add(4), v);

        let cache = bm.wrapping_add(PATCH_CACHE);
        let count4 = rd32(c, bm.wrapping_add(PATCH4_COUNT));
        call_guest(
            c,
            MARK_USED,
            [
                sx(cache),
                sx(count4),
                sx(bm.wrapping_add(PATCH4)),
                sx(0),
                sx(view_idx),
                0,
                0,
                0,
            ],
        )?;
        let count6 = rd32(c, bm.wrapping_add(PATCH6_COUNT));
        call_guest(
            c,
            MARK_USED,
            [
                sx(cache),
                sx(count6),
                sx(bm.wrapping_add(PATCH6)),
                sx(1),
                sx(view_idx),
                0,
                0,
                0,
            ],
        )?;
        let count8 = rd32(c, bm.wrapping_add(PATCH8_COUNT));
        call_guest(
            c,
            MARK_USED,
            [
                sx(cache),
                sx(count8),
                sx(bm.wrapping_add(PATCH8)),
                sx(2),
                sx(view_idx),
                0,
                0,
                0,
            ],
        )?;
        let count_mix = rd32(c, bm.wrapping_add(MIX_COUNT));
        call_guest(
            c,
            MARK_USED_MIXED,
            [
                sx(cache),
                sx(count_mix),
                sx(bm.wrapping_add(MIX)),
                sx(2),
                sx(view_idx),
                0,
                0,
                0,
            ],
        )?;
        if view_idx == 0 {
            call_guest(c, RELEASE_UNUSED, [sx(cache), 0, 0, 0, 0, 0, 0, 0])?;
        }

        // --- Defer-manager base bucket and the four patch lists. ---
        let top = rd32(c, gm.wrapping_add(GM_STATE_TOP));
        let v = (rd32(c, top) & !0x3c0) | 0x40;
        wr32(c, top, v);
        let top = rd32(c, gm.wrapping_add(GM_STATE_TOP));
        let v = rd32(c, top.wrapping_add(0xc)) & 0xc000_0000;
        wr32(c, top.wrapping_add(0xc), v);
        let top = rd32(c, gm.wrapping_add(GM_STATE_TOP));
        let slot_bits = rd32(c, dm.wrapping_add(DM_MATRIX_SLOT)) & 0x1f;
        let v = (rd32(c, top.wrapping_add(8)) & !0x1f) | slot_bits;
        wr32(c, top.wrapping_add(8), v);
        let top = rd32(c, gm.wrapping_add(GM_STATE_TOP));
        let k = rd32(c, top)
            ^ rd32(c, top.wrapping_add(4))
            ^ rd32(c, top.wrapping_add(8))
            ^ rd32(c, top.wrapping_add(0xc));
        let h = hash8(k);
        let base = call_guest(c, DEFER_FIND, [sx(dm), sx(top), sx(h), 0, 0, 0, 0, 0])? as u32;

        run_uniform_list(
            c,
            bm,
            cache,
            view_idx,
            cursor_ptr,
            PATCH8_COUNT,
            PATCH8,
            2,
            false,
            PATCH8_LOOP_HEAD,
        )?;
        run_uniform_list(
            c,
            bm,
            cache,
            view_idx,
            cursor_ptr,
            PATCH6_COUNT,
            PATCH6,
            1,
            false,
            PATCH6_LOOP_HEAD,
        )?;
        run_uniform_list(
            c,
            bm,
            cache,
            view_idx,
            cursor_ptr,
            PATCH4_COUNT,
            PATCH4,
            0,
            true,
            PATCH4_LOOP_HEAD,
        )?;

        let top = rd32(c, gm.wrapping_add(GM_STATE_TOP));
        let v = (rd32(c, top) & !0x3c0) | 0x80;
        wr32(c, top, v);
        let top = rd32(c, gm.wrapping_add(GM_STATE_TOP));
        let v = rd32(c, top.wrapping_add(0xc)) & 0xc000_0000;
        wr32(c, top.wrapping_add(0xc), v);
        run_mixed_list(c, bm, cache, view_idx, cursor_ptr)?;

        // --- Deferred patches, grouped into defer-manager buckets by texture key. ---
        if rd32(c, bm.wrapping_add(DEFERRED_COUNT)) != 0 {
            let mut key = rd32(c, bm.wrapping_add(DEFERRED_PATCHES));
            let mut bucket: u32;
            let first_top = rd32(c, gm.wrapping_add(GM_STATE_TOP));
            let tex0 = c.lh(bm.wrapping_add(DEFERRED_PATCHES));
            c.sh(first_top.wrapping_add(0x10), tex0);
            let tex1 = c.lh(bm.wrapping_add(DEFERRED_PATCHES).wrapping_add(2));
            let top = rd32(c, gm.wrapping_add(GM_STATE_TOP));
            c.sh(top.wrapping_add(0x12), tex1);

            let kt = key_transform(key);
            let hash = hash8(base ^ kt);
            let top = rd32(c, gm.wrapping_add(GM_STATE_TOP));
            let v = rd32(c, top) & !0xc;
            wr32(c, top, v);
            let top = rd32(c, gm.wrapping_add(GM_STATE_TOP));
            let v = rd32(c, top) | 0x30;
            wr32(c, top, v);

            let ret = call_guest(
                c,
                DEFER_FIND1,
                [sx(dm), sx(base), sx(key), sx(hash), sx(matrix), 0, 0, 0],
            )?;
            if ret != 0 {
                bucket = ret as u32;
            } else {
                let n = rd32(c, dm.wrapping_add(DM_BUCKET_COUNT));
                let nb = dm
                    .wrapping_add(DM_BUCKETS)
                    .wrapping_add(n.wrapping_mul(DM_BUCKET_STRIDE));
                wr32(c, dm.wrapping_add(DM_BUCKET_COUNT), n.wrapping_add(1));
                wr32(c, nb, base);
                wr32(c, nb.wrapping_add(4), key);
                wr32(c, nb.wrapping_add(8), matrix);
                wr32(c, nb.wrapping_add(0xc), 0);
                wr32(c, nb.wrapping_add(0x14), 0);
                wr32(c, nb.wrapping_add(0x18), 0);
                let sk = call_guest(c, COMPUTE_SORT_KEY, [sx(base), sx(key), 0, 0, 0, 0, 0, 0])?;
                let slot = dm.wrapping_add(DM_HASH).wrapping_add(hash.wrapping_mul(4));
                let next = rd32(c, slot);
                wr32(c, nb.wrapping_add(0x1c), next);
                wr32(c, slot, nb);
                let nk = rd32(c, dm.wrapping_add(DM_KEY_COUNT));
                wr32(
                    c,
                    dm.wrapping_add(DM_KEYS).wrapping_add(nk.wrapping_mul(8)),
                    sk as u32,
                );
                wr32(
                    c,
                    dm.wrapping_add(DM_KEYS)
                        .wrapping_add(nk.wrapping_mul(8))
                        .wrapping_add(4),
                    nb,
                );
                wr32(c, dm.wrapping_add(DM_KEY_COUNT), nk.wrapping_add(1));
                bucket = nb;
            }

            let mut start = rd32(c, cursor_ptr);
            let mut p = start | 0x3000_0000;
            let mut entry = bm.wrapping_add(DEFERRED_PATCHES);
            let count = rd32(c, bm.wrapping_add(DEFERRED_COUNT)) as i32;
            if count > 0 {
                let mut j: i32 = 0;
                loop {
                    let key2 = rd32(c, entry);
                    if key2 != key {
                        let end = p & 0x0fff_ffff;
                        wr32(c, cursor_ptr, end);
                        call_guest(
                            c,
                            APPEND_PACKET,
                            [sx(bucket), sx(start), sx(end), 0, 0, 0, 0, 0],
                        )?;
                        let cur = rd32(c, cursor_ptr).wrapping_add(0x10);
                        wr32(c, cursor_ptr, cur);
                        let kt = key_transform(key2);
                        let hash = hash8(base ^ kt);
                        let top = rd32(c, gm.wrapping_add(GM_STATE_TOP));
                        let tex0 = c.lh(entry);
                        c.sh(top.wrapping_add(0x10), tex0);
                        let top = rd32(c, gm.wrapping_add(GM_STATE_TOP));
                        let tex1 = c.lh(entry.wrapping_add(2));
                        c.sh(top.wrapping_add(0x12), tex1);
                        start = cur;
                        p = start | 0x3000_0000;
                        let ret = call_guest(
                            c,
                            DEFER_FIND1,
                            [sx(dm), sx(base), sx(key2), sx(hash), sx(matrix), 0, 0, 0],
                        )?;
                        if ret != 0 {
                            bucket = ret as u32;
                        } else {
                            let n = rd32(c, dm.wrapping_add(DM_BUCKET_COUNT));
                            let nb = dm
                                .wrapping_add(DM_BUCKETS)
                                .wrapping_add(n.wrapping_mul(DM_BUCKET_STRIDE));
                            wr32(c, dm.wrapping_add(DM_BUCKET_COUNT), n.wrapping_add(1));
                            wr32(c, nb, base);
                            wr32(c, nb.wrapping_add(4), key2);
                            wr32(c, nb.wrapping_add(8), matrix);
                            wr32(c, nb.wrapping_add(0xc), 0);
                            wr32(c, nb.wrapping_add(0x14), 0);
                            wr32(c, nb.wrapping_add(0x18), 0);
                            let sk = call_guest(
                                c,
                                COMPUTE_SORT_KEY,
                                [sx(base), sx(key2), 0, 0, 0, 0, 0, 0],
                            )?;
                            let slot = dm.wrapping_add(DM_HASH).wrapping_add(hash.wrapping_mul(4));
                            let next = rd32(c, slot);
                            wr32(c, nb.wrapping_add(0x1c), next);
                            wr32(c, slot, nb);
                            let nk = rd32(c, dm.wrapping_add(DM_KEY_COUNT));
                            wr32(
                                c,
                                dm.wrapping_add(DM_KEYS).wrapping_add(nk.wrapping_mul(8)),
                                sk as u32,
                            );
                            wr32(
                                c,
                                dm.wrapping_add(DM_KEYS)
                                    .wrapping_add(nk.wrapping_mul(8))
                                    .wrapping_add(4),
                                nb,
                            );
                            wr32(c, dm.wrapping_add(DM_KEY_COUNT), nk.wrapping_add(1));
                            bucket = nb;
                        }
                        key = key2;
                    }
                    let vif = c.lwu(entry.wrapping_add(8)) as u32;
                    c.sd(p.wrapping_add(0x8), 0);
                    c.sd(p.wrapping_add(0x10), 0x1000_0001);
                    c.sd(p.wrapping_add(0x18), 0);
                    c.sd(p, ((vif as u64) << 32) | 0x5000_0000);
                    j = j.wrapping_add(1);
                    let field4 = rd32(c, entry.wrapping_add(4));
                    let mp_entry = rd32(c, entry.wrapping_add(0xc));
                    let tbl = rd32(c, HP_TABLE.wrapping_add(field4.wrapping_shl(2)));
                    let extra = rd32(c, mp_entry.wrapping_add(4));
                    let word = rd32(
                        c,
                        tbl.wrapping_add(extra.wrapping_shl(3)).wrapping_add(0x10),
                    );
                    c.sd(p.wrapping_add(0x20), 0);
                    c.sd(p.wrapping_add(0x28), ((word | 0x1400_0000) as u64) << 32);
                    entry = entry.wrapping_add(DEFERRED_STRIDE);
                    let count_now = rd32(c, bm.wrapping_add(DEFERRED_COUNT)) as i32 as i64;
                    p = p.wrapping_add(0x30);
                    if !((j as i64) < count_now) {
                        break;
                    }
                    if event_due(c) {
                        deliver_event_here(c, DEFERRED_LOOP_HEAD);
                    }
                }
            }
            let end = p & 0x0fff_ffff;
            wr32(c, cursor_ptr, end);
            call_guest(
                c,
                APPEND_PACKET,
                [sx(bucket), sx(start), sx(end), 0, 0, 0, 0, 0],
            )?;
            let cur = rd32(c, cursor_ptr).wrapping_add(0x10);
            wr32(c, cursor_ptr, cur);
        }

        // --- Pop the render state and draw the snow sparkles. ---
        let top = rd32(c, gm.wrapping_add(GM_STATE_TOP));
        let popped = top.wrapping_sub(0x14);
        wr32(c, gm.wrapping_add(GM_STATE_TOP), popped);
        c.sh(top.wrapping_sub(4), 0xffff);
        let top = rd32(c, gm.wrapping_add(GM_STATE_TOP));
        c.sh(top.wrapping_add(0x12), 0xffff);
        let top = rd32(c, gm.wrapping_add(GM_STATE_TOP));
        let v = rd32(c, top) & !0x3c0;
        wr32(c, top, v);
        let top = rd32(c, gm.wrapping_add(GM_STATE_TOP));
        let v = rd32(c, top.wrapping_add(0xc)) & 0xc000_0000;
        wr32(c, top.wrapping_add(0xc), v);
        call_guest(
            c,
            RENDER_PATCH_FX,
            [sx(bm), sx(cursor_ptr), 0, 0, 0, 0, 0, 0],
        )?;
        Ok(())
    })
}

// --- Adapter. ----------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_ps2_bezier_man_v18(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ps2_bezier_man_v18(c, arg(c, 0));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] =
    &[(0x0038_b370, a_ps2_bezier_man_v18, "PS2BezierMan_v18")];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, FAKE, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, elf_image, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, GP, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n25/gates.tsv`, row `bezierman_4`).
    const GATE: u32 = DATA + 0x3730;
    const MAGIC: u32 = 0x5e25_0004;

    /// Private fixture range `DATA + 0x7c_0000 .. DATA + 0x80_0000`.
    const F: u32 = DATA + 0x7c_0000;
    const BM: u32 = F;
    const GM: u32 = F + 0x6000;
    const STATE: u32 = F + 0xd000;
    const OBJ: u32 = F + 0xd100;
    const PTRS: u32 = F + 0xd300;
    const PACKETS: u32 = F + 0xd710;
    const VIEW: u32 = F + 0xe000;
    const CTRL_STEER: u32 = F + 0xe200;
    const CTRL_SERIAL: u32 = F + 0xe204;
    const BUCKET_ALT: u32 = F + 0xe210;
    /// The cache slot (a2) of every `BuildPatchPacket` call, by call serial.
    const BUILD_SLOTS: u32 = F + 0x2_0000;

    /// Deferred-manager fields sit at large offsets; this base puts its accessed words inside
    /// the private range (offsets `0x57490..0x69cc8` -> `F + 0x2b490..F + 0x3dcc8`).
    const DM: u32 = F.wrapping_sub(0x2c000);

    fn bump_serial(c: &mut Cpu) -> u32 {
        let n = c.bus.read32(CTRL_SERIAL).wrapping_add(1);
        c.bus.write32(CTRL_SERIAL, n);
        n
    }

    fn after_fake(c: &mut Cpu, target: u32, serial: u32) {
        let steer = c.bus.read32(CTRL_STEER);
        match target {
            CACHE_PATCH => {
                let negative = (steer >> (serial % 32)) & 1 != 0;
                // A slot of its own for each patch, so that a wrong one shows.
                c.g[V0][0] = sx(if negative { 0xffff_8000 } else { serial });
            }
            DEFER_FIND1 => {
                let missing = (steer >> ((serial + 7) % 32)) & 1 != 0;
                c.g[V0][0] = if missing { 0 } else { sx(BUCKET_ALT) };
            }
            // The body clears the deferred count itself: the emitters are what fills it.
            EMIT_PATCH_TYPE1 | EMIT_PATCH_TYPE2 => {
                let bits = steer >> ((serial + 5) % 28);
                if bits & 1 != 0 {
                    c.bus.write32(BM + DEFERRED_COUNT, 1 + (bits >> 1) % 3);
                }
            }
            _ => {}
        }
    }

    macro_rules! gated_fake {
        ($name:ident, $addr:expr, $slot:path, $gen:path;) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c, prev_cell($name), $gen);
                }
                let serial = bump_serial(c);
                fakes::fake_call(c, $addr);
                after_fake(c, $addr, serial);
            }
        };
    }

    fn fake_build_packet(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_build_packet),
                ssx3_ee::s12::f_0038c788__generated,
            );
        }
        let serial = bump_serial(c);
        c.bus.write64(BUILD_SLOTS + 8 * serial, c.g[A2][0]);
        fakes::fake_call(c, BUILD_PATCH_PACKET);
    }

    fn fake_sin_cos(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_sin_cos),
                ssx3_ee::s10::f_0031be50__generated,
            );
        }
        let serial = bump_serial(c);
        let out_sin = c.g[A0][0] as u32;
        let out_cos = c.g[A1][0] as u32;
        let angle = c.f[12];
        fakes::fake_call(c, MATH_SIN_COS);
        const SINS: [u32; 8] = [
            0x3f00_0000,
            0xbe80_0000,
            0x3f40_0000,
            0xbf80_0000,
            0x0000_0000,
            0x3f80_0000,
            0xbf00_0000,
            0x3e80_0000,
        ];
        const COSES: [u32; 8] = [
            0x3f40_0000,
            0x3f00_0000,
            0xbe80_0000,
            0x0000_0000,
            0x3f80_0000,
            0xbf80_0000,
            0x3e00_0000,
            0xbf40_0000,
        ];
        let idx = (serial as usize) & 7;
        let mantissa = angle & 0x000f_ffff;
        c.bus.write32(out_sin, SINS[idx] ^ mantissa);
        c.bus.write32(out_cos, COSES[idx] ^ mantissa);
    }

    gated_fake!(fake_update_view, UPDATE_VIEW_MATRICES, ssx3_ee::s12::OVERRIDE_0037D968, ssx3_ee::s12::f_0037d968__generated;);
    gated_fake!(fake_mark_used, MARK_USED, ssx3_ee::s12::OVERRIDE_00374A88, ssx3_ee::s12::f_00374a88__generated;);
    gated_fake!(fake_mark_used_mixed, MARK_USED_MIXED, ssx3_ee::s12::OVERRIDE_00374AE0, ssx3_ee::s12::f_00374ae0__generated;);
    gated_fake!(fake_release_unused, RELEASE_UNUSED, ssx3_ee::s12::OVERRIDE_00374B38, ssx3_ee::s12::f_00374b38__generated;);
    gated_fake!(fake_defer_find, DEFER_FIND, ssx3_ee::s13::OVERRIDE_00394ED0, ssx3_ee::s13::f_00394ed0__generated;);
    gated_fake!(fake_defer_find1, DEFER_FIND1, ssx3_ee::s13::OVERRIDE_00395000, ssx3_ee::s13::f_00395000__generated;);
    gated_fake!(fake_cache_patch, CACHE_PATCH, ssx3_ee::s12::OVERRIDE_003747A0, ssx3_ee::s12::f_003747a0__generated;);
    gated_fake!(fake_emit_type1, EMIT_PATCH_TYPE1, ssx3_ee::s12::OVERRIDE_0038CA70, ssx3_ee::s12::f_0038ca70__generated;);
    gated_fake!(fake_emit_type2, EMIT_PATCH_TYPE2, ssx3_ee::s12::OVERRIDE_0038CE20, ssx3_ee::s12::f_0038ce20__generated;);
    gated_fake!(fake_compute_sort, COMPUTE_SORT_KEY, ssx3_ee::s12::OVERRIDE_00364240, ssx3_ee::s12::f_00364240__generated;);
    gated_fake!(fake_append_packet, APPEND_PACKET, ssx3_ee::s12::OVERRIDE_00362978, ssx3_ee::s12::f_00362978__generated;);
    gated_fake!(fake_render_patch_fx, RENDER_PATCH_FX, ssx3_ee::s12::OVERRIDE_0038D968, ssx3_ee::s12::f_0038d968__generated;);

    fn install_fakes() {
        use std::ptr::addr_of_mut;
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_0037D968),
                fake_update_view,
                prev_cell(fake_update_view),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_0031BE50),
                fake_sin_cos,
                prev_cell(fake_sin_cos),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_00374A88),
                fake_mark_used,
                prev_cell(fake_mark_used),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_00374AE0),
                fake_mark_used_mixed,
                prev_cell(fake_mark_used_mixed),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_00374B38),
                fake_release_unused,
                prev_cell(fake_release_unused),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_00394ED0),
                fake_defer_find,
                prev_cell(fake_defer_find),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_00395000),
                fake_defer_find1,
                prev_cell(fake_defer_find1),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_003747A0),
                fake_cache_patch,
                prev_cell(fake_cache_patch),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_0038C788),
                fake_build_packet,
                prev_cell(fake_build_packet),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_0038CA70),
                fake_emit_type1,
                prev_cell(fake_emit_type1),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_0038CE20),
                fake_emit_type2,
                prev_cell(fake_emit_type2),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_00364240),
                fake_compute_sort,
                prev_cell(fake_compute_sort),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_00362978),
                fake_append_packet,
                prev_cell(fake_append_packet),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_0038D968),
                fake_render_patch_fx,
                prev_cell(fake_render_patch_fx),
            );
        });
    }

    /// The view-get call in the generated body goes through the object field and misses the
    /// function table; log it as the oracle expects and answer a pointer into the fixture.
    fn miss_view(c: &mut Cpu, target: u32) {
        fakes::fake_call(c, target);
        if target == FAKE {
            c.g[V0][0] = sx(VIEW);
        }
    }

    fn v18_setup(c: &mut Cpu, seed: u32) {
        install_fakes();
        let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x18, 0);
        elf_image(c);
        let w = |c: &mut Cpu, a: u32, v: u32| c.bus.write32(a, v);

        // Actual globals/tables the function reads (ELF/BSS state, not fixture objects).
        for (i, v) in [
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
        ]
        .into_iter()
        .enumerate()
        {
            w(c, IDENTITY_MATRIX + 4 * i as u32, v);
        }
        for base in [X_AXIS, Y_AXIS, Z_AXIS] {
            for k in 0..3u32 {
                w(c, base + 4 * k, r.f32(1.0));
            }
            w(c, base + 0xc, 0);
        }
        for k in 0..16u32 {
            w(c, SHINE_BASE_MATRIX + 4 * k, r.f32(1.0));
        }

        w(c, GATE, MAGIC);
        w(c, CTRL_STEER, r.next_u32());
        w(c, CTRL_SERIAL, 0);

        w(c, GAME_GP + 0x2a90, GM);
        w(c, GM + 0xe84, STATE);
        w(c, GM + 0x18f0, DM);
        w(c, GM + 0x6b90, r.next_u32() & 1);
        w(c, GM + 0x274, r.next_u32() & 1);
        w(c, GM + 0x10d8, OBJ);
        w(c, GM + 0x5a00, PACKETS);
        w(c, OBJ + 0x118, 0x100);
        w(c, OBJ + 0x11c, FAKE);
        for k in 0..5u32 {
            w(c, STATE + 4 * k, r.next_u32());
        }
        for k in 0..16u32 {
            w(c, VIEW + 4 * k, r.f32(1.0));
        }
        fill(c, &mut r, PTRS, 0x100);
        for k in 0..64u32 {
            // `mpEntry->mClip` indexes a table by 8-byte rows; keep it small.
            w(c, PTRS + 0x10 * k + 4, r.next_u32() % 4);
        }
        for k in 0..0x100u32 {
            w(c, DM + 0x678a0 + 4 * k, BUCKET_ALT);
        }
        w(c, DM + 0x57494, 0);
        w(c, DM + 0x67ca4, 0);
        w(c, DM + 0x69cc0, r.next_u32());
        w(c, DM + 0x69cc4, r.next_u32());

        for (q, step, first_off) in [
            (0x458u32, 0x10u32, 4u32),
            (0x3c9cu32, 0x10, 4),
            (0x4a60u32, 0x10, 4),
            (0x4d84u32, 0x14, 4),
            (0x5364u32, 0x10, 4),
        ] {
            let n = r.next_u32() % 5;
            w(c, BM + q, n.wrapping_sub(1));
            let first = if q == 0x5364 { 0x5368 } else { q + first_off };
            for i in 0..4u32 {
                let e = BM + first + step * i;
                let w0 = if q == 0x5364 {
                    0x0003_0000 | (r.next_u32() % 3)
                } else {
                    PTRS + (r.next_u32() & 0x3f0)
                };
                w(c, e, w0);
                w(c, e + 4, r.next_u32() & 3);
                w(c, e + 8, r.next_u32());
                w(
                    c,
                    e + 0xc,
                    if q == 0x5364 {
                        PTRS + (r.next_u32() & 0x3f0)
                    } else {
                        r.next_u32()
                    },
                );
            }
        }
        c.hooks.miss = miss_view;
        c.g[A0][0] = sx(BM);
        c.g[GP][0] = GAME_GP as u64;
        c.pc = 0x0038_b370;
    }

    /// `PS2BezierMan_v18` against the generated body over the terrain-end fixture:
    /// - `gm->matValid` 0 (calls UpdateViewMatrices) and non-zero;
    /// - `gm->view` 0 (calls ReleaseUnused) and non-zero;
    /// - each of the four patch lists count <= 0 and 1..3, entries already cached and
    ///   uncached (CachePatch answer negative -> no BuildPatchPacket, and non-negative ->
    ///   BuildPatchPacket), all three uniform lods and the mixed list;
    /// - deferred count 0, negative (no packet loop) and 1..3 with same-key and key-change
    ///   runs, Find1 absent and present (new bucket + sort key + hash/keys arrays), packet
    ///   writes and both AppendPacket flushes;
    /// - all eight Math_SinCos calls (two camera angles, three unused sparkle pairs and the
    ///   three rotation pairs), both shine and all three sparkle rotations, and RenderPatchFX.
    /// Unreachable in this fixture: none of the converted body's branches are left out.
    #[test]
    fn ps2_bezier_man_v18_boundary() {
        fakes::boundary(
            ssx3_ee::s12::f_0038b370__generated,
            a_ps2_bezier_man_v18,
            300,
            &v18_setup,
        );
        // And with each call in turn not coming back.
        fakes::boundary_mapped_unwinding(
            ssx3_ee::s12::f_0038b370__generated,
            a_ps2_bezier_man_v18,
            1200,
            60,
            &v18_setup,
            |_, _| fakes::Map::Keep,
            &[],
        );
    }
}
