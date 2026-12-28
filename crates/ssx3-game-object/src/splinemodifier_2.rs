//! `splinemodifier_2` (object system), native (`docs/plans/single-loop.md`, cluster n22, list
//! `list-n22-object-splinemodifier-2`): the spline modifier's root transform update, the spatial
//! hash item removal, the spline modifier step and the multi/single spline replay-frame writers
//! and reference increment.
//!
//! The spatial-hash nodes/items and the stream vtables stay in guest
//! RAM at their real layouts, reached through the named offsets below. Calls into code that is
//! still register-level stay `call_full`/`call_at` calls by address with whole 64-bit argument
//! lanes (same-unit recursive call included), so the call logs match the generated bodies'.
//!
//! Floats: `SplineModifier_UpdateTransform` uses [`FpuF32`] for its scalar FPU arithmetic in the
//! old operation order (the object matrix, the angle quadrant fix-ups and the rotation matrix)
//! and [`VuF32`] for the VU0 normalisation and matrix multiply, in the old lane order. Its
//! `Math_SinCos` calls are replaced by the pure PS2 core [`ps2_sin_cos`] (the old leaf is dropped
//! from the boundary log); the `Math_Atan` calls stay `gcall` by address with `f12`. VU0
//! register/FMAC leftovers are not reproduced (no consumer is known; the boundary oracle
//! compares RAM and calls). `SplineModifier_Update` uses [`FpuF32`] for its scalar arithmetic.
//! `SpatialHash_Remove` keeps the old resumable frame (`ra` at `+0x10`, `s0` at `+0x20`, the child
//! key at `+0`) and accepts the old scan resume points (`0x328614`, `0x328620`) and the parent
//! continuation (`0x3285b0`); its child key is typed-filled scratch lent to the single recursive
//! call (accepted Rule 4 bridge). `MultiSplineModifier_Save` and `SplineModifier_Save` forward the
//! whole incoming stream lane to `SplineModifier_SavePath`. Not reproduced on purpose: cycle
//! charges, guest stack frames/register saves (apart from the resumable spatial-hash frame), the
//! VU0/FPU register leftovers, stale argument registers for callees that ignore them, and event
//! back-edge timing (native code charges no cycles; the 60 Hz boundary fixtures never make an
//! event due). Kernel services: none. No function is held out of `TYPED`.

use crate::abi::{arg, arg64};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::events::{back_edge_unwinds, deliver_event_here, event_due};
use crate::ps2f::{FpuF32, VuF32};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::nash::{read_cell, with_cell};
use ssx3_game_base::world_tables::table_word;
use ssx3_game_intersect::object_call_helpers::PathFollower;
use ssx3_game_intersect::transform_modifiers::MultiSplineModifier;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const EVAL_PATH_AT_DISTANCE: u32 = 0x0034_5248;
const MATH_ATAN: u32 = 0x0031_c228;
const SPATIAL_HASH_REMOVE: u32 = 0x0032_84b8;
const BUILTIN_DELETE: u32 = 0x0031_7e50;
const WORLD_GET_SECONDS_PER_TICK: u32 = 0x002d_1c70;
const SPLINE_SAVE_PATH: u32 = 0x0034_5538;

// --- Guest data, constants and field offsets. --------------------------------------------------

// SplineModifier fields (`updateRootTransform`).
const SMX_MODE: u32 = 0x34;
const SMX_SPIN: u32 = 0x38;
const SMX_DIST: u32 = 0x3c;
const SMX_DIRTY: u32 = 0x58;
const SMX_MATRIX: u32 = 0x60;
const SMX_POS: u32 = 0xa0;
const SMX_DIR: u32 = 0xb0;
const SMX_ACC: u32 = 0xc0;
const SMX_DIR_SQ: u32 = 0xd0;
const SMX_PATH: u32 = 0xd8;

/// `D_004FF160`: the world up axis (vec3) the spin rotation is about.
const SM_UP_AXIS: u32 = 0x004f_f160;

// The `.lit4` quadrant constants of the two `Atan2` calls (`gp - offset`).
const SM_YAW_LITS: [u32; 4] = [0x2a50, 0x2a4c, 0x2a48, 0x2a44];
const SM_PITCH_LITS: [u32; 4] = [0x2a40, 0x2a3c, 0x2a38, 0x2a34];

// SplineModifier fields (`SplineModifier_Update`).
const SM_MODE: u32 = 0x30;
const SM_POS: u32 = 0x3c;
const SM_ACCEL: u32 = 0x40;
const SM_ACCEL_TIME: u32 = 0x44;
const SM_SPEED: u32 = 0x48;
const SM_STOPPED: u32 = 0x50;
const SM_ACTIVE: u32 = 0x54;
const SM_DIRTY: u32 = 0x58;
const GP_END_MARGIN_STOP: u32 = 0x2a5c;
const GP_END_MARGIN_BOUNCE: u32 = 0x2a58;
const GP_END_MARGIN_STOP4: u32 = 0x2a54;

// MultiSplineModifier fields.
const MS_COUNT: u32 = 0x04;
const MS_PATH: u32 = 0x48;
const MULTI_SAVE_LOOP_HEAD: u32 = 0x0035_b618;
const SPLINE_WORD: u32 = 0x78;

// Stream virtual slots (`{ i16 delta; i16; u32 fn }`): Write at vtable `+8`, WritePtr at `+0x28`.
const STREAM_WRITE_SLOT: u32 = 0x08;
const STREAM_WRITE_PTR_SLOT: u32 = 0x28;
const SPLINE_V02_BYTES: u64 = 0x50;
const MODIFIER_HEADER_BYTES: u64 = 0x34;
const SPLINE_ENTRY_BYTES: u64 = 4;
const SPLINE_SAVE_BASE: u32 = 0x10;
const SPLINE_PATH_OFFSET: u32 = 0xd8;

// SpatialHash_Remove: node/item key and link layouts, and the old frame.
const SH_NODE_ITEMS: u32 = 0x20;
const SH_ITEM_SLOTS: i64 = 3;
const SH_LINK_NEXT: u32 = 0x00;
const SH_LINK_PREV: u32 = 0x04;
const SH_KEY_LEVEL: u32 = 0x00;
const SH_KEY_X: u32 = 0x04;
const SH_KEY_Y: u32 = 0x08;
const SH_KEY_Z: u32 = 0x0c;
const SH_REMOVE_FRAME: u32 = 0x30;
const SH_SAVED_RA: u32 = 0x10;
const SH_SAVED_S0: u32 = 0x20;
const SH_REMOVE_ENTRY: u32 = 0x0032_84b8;
const SH_REMOVE_AFTER_CHILD: u32 = 0x0032_85b0;
const SH_REMOVE_NOT_EMPTY: u32 = 0x0032_8614;
const SH_REMOVE_SCAN_ITEMS: u32 = 0x0032_8620;
const SH_REMOVE_END: u32 = 0x0032_8660;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn rdf(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(rd32(c, a))
}

#[inline]
fn wrf(c: &mut Cpu, a: u32, v: FpuF32) {
    c.sw(a, v.0 as u64);
}

#[inline]
fn gp_float(c: &mut Cpu, off: u32) -> FpuF32 {
    let a = (c.g[GP][0] as u32).wrapping_sub(off);
    rdf(c, a)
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
fn call_at(c: &mut Cpu, target: u32, ret: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, ret)?;
    Ok(c.g[V0][0])
}

fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    call_at(c, target, JOB_RA, regs)
}

// The pure `Math_SinCos` core (same operation order as the game's typed owner).
const TWO_OVER_PI: FpuF32 = FpuF32(0x3f22_f983);
const HALF_PI: FpuF32 = FpuF32(0x3fc9_0fdb);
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

fn horner3(s: FpuF32, k: &[FpuF32]) -> FpuF32 {
    (s * k[0] + k[1]) * s + k[2]
}

fn ps2_sin_cos(rad: FpuF32) -> (FpuF32, FpuF32) {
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

/// `Atan2_9830(y, x)` with the game's quadrant fixes: `atan(y / x)` plus/minus the
/// `gp - lits[2/3]` pi when `x < 0`, or `gp - lits[1]` / `lits[0]` (+-pi/2) when `x == 0` and
/// `y` is non-zero, or `y` when both are zero. Returns the angle in `f0` semantics.
fn sm_atan2(c: &mut Cpu, x: FpuF32, y: FpuF32, lits: [u32; 4]) -> R<FpuF32> {
    if x.eq_s(FpuF32::ZERO) {
        return Ok(if y.eq_s(FpuF32::ZERO) {
            y
        } else if FpuF32::ZERO.le(y) {
            gp_float(c, lits[1])
        } else {
            gp_float(c, lits[0])
        });
    }
    let ratio = y.div(x);
    c.f[12] = ratio.0;
    call_full(c, MATH_ATAN, [0; 8])?;
    let at = FpuF32(c.f[0]);
    Ok(if x.lt(FpuF32::ZERO) {
        if FpuF32::ZERO.lt(y) {
            at + gp_float(c, lits[2])
        } else {
            at - gp_float(c, lits[3])
        }
    } else {
        at
    })
}

// --- SplineModifier_UpdateTransform (0x00359830). --------------------------------------------

/// `void SplineModifier_UpdateTransform(SplineModifier* self)` (0x359830): evaluate the path at
/// `self->dist`, publish the squared direction x/y, read the normalised direction, derive the
/// yaw and pitch angles by mode, write the object matrix (roll 0, pitch, yaw; translation the
/// path position) and, when the spin angle is non-zero, multiply it by the rotation about
/// `SM_UP_AXIS`; clear the dirty flag.
pub fn spline_modifier_update_transform(c: &mut Cpu, this: u32) -> R<()> {
    let dist = rdf(c, this.wrapping_add(SMX_DIST));
    c.f[12] = dist.0;
    call_full(
        c,
        EVAL_PATH_AT_DISTANCE,
        [
            sx(this.wrapping_add(SMX_PATH)) as u64,
            sx(this.wrapping_add(SMX_POS)) as u64,
            sx(this.wrapping_add(SMX_DIR)) as u64,
            sx(this.wrapping_add(SMX_ACC)) as u64,
            0,
            0,
            0,
            0,
        ],
    )?;

    let dir_x = rdf(c, this.wrapping_add(SMX_DIR));
    let dir_y = rdf(c, this.wrapping_add(SMX_DIR + 4));
    let dir_x_sq = dir_x * dir_x;
    let dir_y_sq = dir_y * dir_y;
    wrf(c, this.wrapping_add(SMX_DIR_SQ), dir_x_sq);
    wrf(c, this.wrapping_add(SMX_DIR_SQ + 4), dir_y_sq);

    // VU0 normalize(self->dir): q = 1/sqrt(x^2+y^2+z^2+w^2), n = dir * q.
    let dir = rdq(c, this.wrapping_add(SMX_DIR));
    let sq = [
        dir[0] * dir[0],
        dir[1] * dir[1],
        dir[2] * dir[2],
        dir[3] * dir[3],
    ];
    let acc = sq[0] + sq[1];
    let acc = VuF32::madd(acc, VuF32::ONE, sq[2]);
    let sum = VuF32::madd(acc, VuF32::ONE, sq[3]);
    let q = VuF32::rsqrt(VuF32::ONE, sum);
    let norm = [dir[0] * q, dir[1] * q, dir[2] * q, dir[3] * q];

    let mode = rd32(c, this.wrapping_add(SMX_MODE));
    let mut pitch = FpuF32::ZERO;
    let mut yaw = FpuF32::ZERO;
    if mode.wrapping_sub(2) < 2 {
        let angle = sm_atan2(c, FpuF32(norm[0].0), FpuF32(norm[1].0), SM_YAW_LITS)?;
        yaw = pitch - angle;
    }

    let mode = rd32(c, this.wrapping_add(SMX_MODE));
    if mode == 1 || mode == 3 {
        let dx2 = rdf(c, this.wrapping_add(SMX_DIR_SQ));
        let dy2 = rdf(c, this.wrapping_add(SMX_DIR_SQ + 4));
        let z = rdf(c, this.wrapping_add(SMX_DIR + 8));
        let x = (dx2 + dy2).sqrt();
        let angle = sm_atan2(c, x, z, SM_PITCH_LITS)?;
        pitch = pitch + angle;
    }

    let pos_x = rdf(c, this.wrapping_add(SMX_POS));
    let pos_y = rdf(c, this.wrapping_add(SMX_POS + 4));
    let pos_z = rdf(c, this.wrapping_add(SMX_POS + 8));

    let (sx_roll, cx_roll) = ps2_sin_cos(FpuF32::ZERO);
    let (sy_pitch, cy_pitch) = ps2_sin_cos(pitch);
    let (sz_yaw, cz_yaw) = ps2_sin_cos(yaw);

    // Object matrix (old FPU operation order).
    let m = this.wrapping_add(SMX_MATRIX);
    let f0 = sx_roll;
    let f9 = sy_pitch;
    let f6 = cx_roll;
    let f14 = -f0;
    let f10 = sz_yaw;
    let f7 = f0 * f9;
    let f8 = cz_yaw;
    let f2 = f6 * f9;
    let f17 = f6 * f10;
    let f3 = cy_pitch;
    let f15 = f0 * f8;
    c.sw(m.wrapping_add(0x0c), 0);
    let f16 = f7 * f10;
    let spin = rdf(c, this.wrapping_add(SMX_SPIN));
    let f5 = -f3;
    let f20 = rdf(c, m.wrapping_add(0x0c));
    let f1 = f6 * f8;
    let f11 = pos_x;
    let f4 = f17 * f9;
    let f12 = pos_y;
    let f0b = f0 * f10;
    let f13 = pos_z;
    let f2b = f2 * f8;
    wrf(c, m.wrapping_add(0x30), f11);
    let f7b = f7 * f8;
    wrf(c, m.wrapping_add(0x34), f12);
    let f6b = f6 * f3;
    wrf(c, m.wrapping_add(0x38), f13);
    let f14b = f14 * f3;
    wrf(c, m.wrapping_add(0x08), f9);
    let f0c = f0b - f2b;
    c.sw(m.wrapping_add(0x1c), 0);
    let f4b = f4 + f15;
    wrf(c, m.wrapping_add(0x28), f6b);
    let f1b = f1 - f16;
    wrf(c, m.wrapping_add(0x18), f14b);
    let f5b = f5 * f10;
    wrf(c, m.wrapping_add(0x20), f0c);
    let f7c = f7b + f17;
    wrf(c, m.wrapping_add(0x24), f4b);
    let f3b = f3 * f8;
    wrf(c, m.wrapping_add(0x14), f1b);
    let spin_is_zero = spin.eq_s(f20);
    wrf(c, m.wrapping_add(0x04), f5b);
    wrf(c, m.wrapping_add(0x10), f7c);
    wrf(c, m.wrapping_add(0x00), f3b);
    c.sw(m.wrapping_add(0x2c), 0);
    wrf(c, m.wrapping_add(0x3c), FpuF32::ONE);

    if !spin_is_zero {
        let spin_angle = rdf(c, this.wrapping_add(SMX_SPIN));
        let (sin_s, cos_s) = ps2_sin_cos(spin_angle);
        let ux = rdf(c, SM_UP_AXIS);
        let uy = rdf(c, SM_UP_AXIS + 4);
        let uz = rdf(c, SM_UP_AXIS + 8);

        // Rotation about the up axis (old FPU operation order).
        let k = FpuF32::ONE - cos_s;
        let k_uz = k * uz;
        let k_ux = k * ux;
        let k_uy = k * uy;
        let s_uz = sin_s * uz;
        let s_ux = sin_s * ux;
        let k_uz_z = k_uz * uz;
        let k_ux_z = k_ux * uz;
        let k_uz_x = k_uz * ux;
        let k_ux_x = k_ux * ux;
        let k_uy_z = k_uy * uz;
        let k_uy_x = k_uy * ux;
        let s_uy = sin_s * uy;
        let k_uz_y = k_uz * uy;
        let k_ux_y = k_ux * uy;
        let k_uy_y = k_uy * uy;
        let r0c = k_uz_x + s_uy;
        let r0b = k_uy_x - s_uz;
        let r1c = k_uz_y - s_ux;
        let r2c = k_uz_z + cos_s;
        let r0a = k_ux_x + cos_s;
        let r1a = k_ux_y + s_uz;
        let r2a = k_ux_z - s_uy;
        let r1b = k_uy_y + cos_s;
        let r2b = k_uy_z + s_ux;
        let r_rows = [
            [r0a, r0b, r0c, FpuF32::ZERO],
            [r1a, r1b, r1c, FpuF32::ZERO],
            [r2a, r2b, r2c, FpuF32::ZERO],
            [FpuF32::ZERO, FpuF32::ZERO, FpuF32::ZERO, FpuF32::ONE],
        ];
        let r_rows: [[VuF32; 4]; 4] =
            std::array::from_fn(|r| std::array::from_fn(|l| VuF32(r_rows[r][l].0)));

        // VU0 matrix multiply: result row r = sum_k R[r][k] * M row k.
        let m_rows = [
            rdq(c, m),
            rdq(c, m.wrapping_add(0x10)),
            rdq(c, m.wrapping_add(0x20)),
            rdq(c, m.wrapping_add(0x30)),
        ];
        let mut out = [[VuF32::ZERO; 4]; 4];
        for row in 0..4 {
            let rr = r_rows[row];
            for l in 0..4 {
                let acc = m_rows[0][l] * rr[0];
                let acc = VuF32::madd(acc, m_rows[1][l], rr[1]);
                let acc = VuF32::madd(acc, m_rows[2][l], rr[2]);
                out[row][l] = VuF32::madd(acc, m_rows[3][l], rr[3]);
            }
        }
        for row in 0..4 {
            wrq(c, m.wrapping_add(0x10 * row as u32), out[row]);
        }
    }

    c.sw(this.wrapping_add(SMX_DIRTY), 0);
    Ok(())
}

// --- SpatialHash_Remove (0x003284b8). ---------------------------------------------------------

fn spatial_hash_epilogue(c: &mut Cpu, frame: u32) {
    c.lq(S0, frame.wrapping_add(SH_SAVED_S0));
    let ra = c.ld(frame.wrapping_add(SH_SAVED_RA));
    c.g[RA][0] = ra;
    c.g[SP][0] = sx(frame.wrapping_add(SH_REMOVE_FRAME));
    c.pc = ra as u32;
}

fn spatial_hash_finish_no_delete(c: &mut Cpu, frame: u32) {
    c.g[V0][0] = 0;
    spatial_hash_epilogue(c, frame);
}

/// The index of the word at `slot` among a cell's child slots (`node + 0 .. 0x20`), when it is
/// one.
fn child_index(node: u32, slot: u32) -> Option<usize> {
    let off = slot.wrapping_sub(node);
    (off < 0x20 && off % 4 == 0).then_some((off / 4) as usize)
}

/// The child pointer in the cell slot at `slot` of `node`.
fn read_child(c: &mut Cpu, node: u32, slot: u32) -> u32 {
    match child_index(node, slot) {
        Some(i) => read_cell(c, node, |n| n.children[i]),
        None => c.lw(slot) as u32,
    }
}

fn write_child(c: &mut Cpu, node: u32, slot: u32, v: u32) {
    match child_index(node, slot) {
        Some(i) => with_cell(c, node, |n| n.children[i] = v),
        None => c.sw(slot, v as u64),
    }
}

fn spatial_hash_delete(c: &mut Cpu, frame: u32, node: u32, child_slot: u32) -> R<()> {
    let child = sx(read_child(c, node, child_slot));
    call_at(c, BUILTIN_DELETE, JOB_RA, [child, 0, 0, 0, 0, 0, 0, 0])?;
    write_child(c, node, child_slot, 0);
    spatial_hash_epilogue(c, frame);
    Ok(())
}

/// Scan the three item lists of `child` (the slot pointer is `child + 0x20 + 4 * seen`).
fn spatial_hash_scan_loop(
    c: &mut Cpu,
    frame: u32,
    node: u32,
    child_slot: u32,
    child: u32,
    mut seen: u32,
) -> R<()> {
    loop {
        let slot_ptr = child.wrapping_add(SH_NODE_ITEMS).wrapping_add(4 * seen);
        c.g[S0][0] = sx(child_slot);
        let v = read_cell(c, child, |n| n.lists.get(seen as usize).copied()).unwrap_or(0);
        c.g[V0][0] = sx(v);
        c.g[V1][0] = sx(slot_ptr);
        seen = seen.wrapping_add(1);
        c.g[A0][0] = sx(seen);
        if v != 0 {
            if back_edge_unwinds(c, SH_REMOVE_NOT_EMPTY) {
                return Err(Unwound);
            }
            spatial_hash_finish_no_delete(c, frame);
            return Ok(());
        }
        let more = (seen as i32 as i64) < SH_ITEM_SLOTS;
        let next_slot_ptr = slot_ptr.wrapping_add(4);
        c.g[V0][0] = more as u64;
        c.g[V1][0] = sx(next_slot_ptr);
        if more {
            if back_edge_unwinds(c, SH_REMOVE_SCAN_ITEMS) {
                return Err(Unwound);
            }
            continue;
        }
        c.g[V0][0] = 1;
        spatial_hash_delete(c, frame, node, child_slot)?;
        return Ok(());
    }
}

fn spatial_hash_scan_child(c: &mut Cpu, frame: u32, node: u32, child_slot: u32) -> R<()> {
    c.g[S0][0] = sx(child_slot);
    let child = read_child(c, node, child_slot);
    c.g[V1][0] = sx(child);
    let cell_children = read_cell(c, child, |n| n.children);
    for v in cell_children {
        c.g[V0][0] = sx(v);
        if v != 0 {
            spatial_hash_finish_no_delete(c, frame);
            return Ok(());
        }
    }
    let slot_ptr = child.wrapping_add(SH_NODE_ITEMS);
    c.g[V1][0] = sx(slot_ptr);
    c.g[A0][0] = 0;
    spatial_hash_scan_loop(c, frame, node, child_slot, child, 0)
}

/// `void SpatialHash_Remove(Node* node, int slot, Link* link, Key* item, Key* at)`
/// (0x3284b8): remove `link` from the node at `item`'s level (the unlink path), recursing down
/// from the root while the current key is above the item's level, and on the way back delete any
/// child that has no children and no items left.
pub fn spatial_hash_remove(
    c: &mut Cpu,
    node_full: u64,
    slot_full: u64,
    link_full: u64,
    item_full: u64,
    at_full: u64,
) -> R<()> {
    let frame = (c.g[SP][0] as u32).wrapping_sub(SH_REMOVE_FRAME);
    c.g[SP][0] = sx(frame);
    c.sq(S0, frame.wrapping_add(SH_SAVED_S0));
    let ra = c.g[RA][0];
    c.sd(frame.wrapping_add(SH_SAVED_RA), ra);

    let node = node_full as u32;
    let item = item_full as u32;
    let at = at_full as u32;
    let item_level = c.lw(item);
    // The key may be one of the hash's roots (raw words the hash holds).
    let level = c.peek_at(&[at], |c| c.lw(at));

    if item_level != level {
        let level_u = level as u32;
        let item_level_u = item_level as u32;
        let shift = level_u.wrapping_sub(item_level_u).wrapping_sub(1);
        let sh = shift & 31;
        let [at_x2, at_y2, at_z2] = c.peek_at(&[at], |c| {
            [SH_KEY_X, SH_KEY_Y, SH_KEY_Z].map(|o| (c.lw(at.wrapping_add(o)) as u32) << 1)
        });
        let ix = ((c.lw(item.wrapping_add(SH_KEY_X)) as u32) as i32 >> sh) as u32;
        let iy = ((c.lw(item.wrapping_add(SH_KEY_Y)) as u32) as i32 >> sh) as u32;
        let iz = ((c.lw(item.wrapping_add(SH_KEY_Z)) as u32) as i32 >> sh) as u32;
        let bx = ix.wrapping_sub(at_x2);
        let by = iy.wrapping_sub(at_y2);
        let bz = iz.wrapping_sub(at_z2);
        let cx = at_x2.wrapping_add(bx);
        let cy = at_y2.wrapping_add(by);
        let cz = at_z2.wrapping_add(bz);
        let child_level = level_u.wrapping_sub(1);
        let child_slot = node
            .wrapping_add(bx.wrapping_shl(4))
            .wrapping_add(by.wrapping_shl(3))
            .wrapping_add(bz.wrapping_shl(2));

        c.sw(frame.wrapping_add(SH_KEY_X), sx(cx));
        c.sw(frame.wrapping_add(SH_KEY_Y), sx(cy));
        c.sw(frame.wrapping_add(SH_KEY_Z), sx(cz));
        c.g[S0][0] = sx(child_slot);
        c.sw(frame.wrapping_add(SH_KEY_LEVEL), sx(child_level));

        let child = sx(read_child(c, node, child_slot));
        call_at(
            c,
            SPATIAL_HASH_REMOVE,
            SH_REMOVE_AFTER_CHILD,
            [child, slot_full, link_full, item_full, sx(frame), 0, 0, 0],
        )?;
        return spatial_hash_scan_child(c, frame, node, child_slot);
    }

    let link = link_full as u32;
    let list = slot_full as u32;
    let next = c.lw(link.wrapping_add(SH_LINK_NEXT));
    if next != 0 {
        let prev = c.lw(link.wrapping_add(SH_LINK_PREV));
        c.sw((next as u32).wrapping_add(SH_LINK_PREV), prev);
    }
    let prev = c.lw(link.wrapping_add(SH_LINK_PREV));
    let next = c.lw(link.wrapping_add(SH_LINK_NEXT));
    c.g[V0][0] = next;
    if prev != 0 {
        c.sw(prev as u32, next);
    } else if list < 3 {
        with_cell(c, node, |n| n.lists[list as usize] = next as u32);
    } else {
        // A list index past the three heads: the raw word.
        let head = node
            .wrapping_add(list.wrapping_shl(2))
            .wrapping_add(SH_NODE_ITEMS);
        c.sw(head, next);
    }
    spatial_hash_epilogue(c, frame);
    Ok(())
}

// --- SplineModifier_Update (0x00359698). -----------------------------------------------------

/// `void SplineModifier_Update(SplineModifier* self)` (0x359698): consume a tick of acceleration
/// time (speed += accel * dt), advance the position by speed * dt when active and not stopped,
/// apply the end behaviour (stop/reverse, bounce or wrap), mark dirty and return the old `v0`
/// (0 inactive, the stopped word, or 1).
pub fn spline_modifier_update(c: &mut Cpu, this: u32) -> R<u64> {
    let accel_time = rdf(c, this.wrapping_add(SM_ACCEL_TIME));
    if FpuF32::ZERO.lt(accel_time) {
        call_full(c, WORLD_GET_SECONDS_PER_TICK, [0; 8])?;
        let dt1 = FpuF32(c.f[0]);
        let accel_time = rdf(c, this.wrapping_add(SM_ACCEL_TIME));
        let accel_time = accel_time - dt1;
        wrf(c, this.wrapping_add(SM_ACCEL_TIME), accel_time);
        call_full(c, WORLD_GET_SECONDS_PER_TICK, [0; 8])?;
        let dt2 = FpuF32(c.f[0]);
        let accel = rdf(c, this.wrapping_add(SM_ACCEL));
        let speed = rdf(c, this.wrapping_add(SM_SPEED));
        let delta = accel * dt2;
        let speed = speed + delta;
        wrf(c, this.wrapping_add(SM_SPEED), speed);
    }

    let active = c.lw(this.wrapping_add(SM_ACTIVE));
    if active == 0 {
        return Ok(active);
    }
    let stopped = c.lw(this.wrapping_add(SM_STOPPED));
    if stopped != 0 {
        return Ok(stopped);
    }

    call_full(c, WORLD_GET_SECONDS_PER_TICK, [0; 8])?;
    let dt = FpuF32(c.f[0]);
    let speed = rdf(c, this.wrapping_add(SM_SPEED));
    let pos = rdf(c, this.wrapping_add(SM_POS));
    let step = speed * dt;
    let new_pos = pos + step;
    let before_start = new_pos.lt(FpuF32::ZERO);
    wrf(c, this.wrapping_add(SM_POS), new_pos);

    let mut stop = false;
    let mut store_pos = false;
    let mut pos_out = new_pos;
    if before_start {
        let mode = rd32(c, this.wrapping_add(SM_MODE));
        if mode == 0 {
            stop = true;
        } else if mode == 2 {
            let neg_speed = -speed;
            let neg_pos = -new_pos;
            wrf(c, this.wrapping_add(SM_SPEED), neg_speed);
            wrf(c, this.wrapping_add(SM_POS), neg_pos);
        } else if mode != 4 {
            let length = c.read_object(this.wrapping_add(SMX_PATH), PathFollower::length);
            pos_out = new_pos + length;
            store_pos = true;
        } else {
            stop = true;
        }
        if stop {
            let neg_speed = -speed;
            wrf(c, this.wrapping_add(SM_POS), FpuF32::ZERO);
            c.sw(this.wrapping_add(SM_STOPPED), 1);
            wrf(c, this.wrapping_add(SM_SPEED), neg_speed);
            c.sw(this.wrapping_add(SM_ACTIVE), 0);
        }
    } else {
        let length = c.read_object(this.wrapping_add(SMX_PATH), PathFollower::length);
        let past_end = length.le(new_pos);
        if past_end {
            let mode = rd32(c, this.wrapping_add(SM_MODE));
            store_pos = true;
            if mode == 0 {
                let margin = gp_float(c, GP_END_MARGIN_STOP);
                let neg_speed = -speed;
                c.sw(this.wrapping_add(SM_ACTIVE), 0);
                pos_out = length - margin;
                c.sw(this.wrapping_add(SM_STOPPED), 1);
                wrf(c, this.wrapping_add(SM_SPEED), neg_speed);
            } else if mode == 2 {
                let margin = gp_float(c, GP_END_MARGIN_BOUNCE);
                let neg_speed = -speed;
                let tmp = length - margin;
                wrf(c, this.wrapping_add(SM_SPEED), neg_speed);
                let x1 = new_pos - tmp;
                pos_out = new_pos - x1;
            } else if mode != 4 {
                pos_out = new_pos - length;
            } else {
                let margin = gp_float(c, GP_END_MARGIN_STOP4);
                let neg_speed = -speed;
                c.sw(this.wrapping_add(SM_ACTIVE), 0);
                pos_out = length - margin;
                c.sw(this.wrapping_add(SM_STOPPED), 1);
                wrf(c, this.wrapping_add(SM_SPEED), neg_speed);
            }
        }
    }
    if store_pos {
        wrf(c, this.wrapping_add(SM_POS), pos_out);
    }
    c.sw(this.wrapping_add(SM_DIRTY), 1);
    Ok(1)
}

// --- MultiSplineModifier_Save (0x0035b5a8). ---------------------------------------------------

/// `void MultiSplineModifier::Save(cStream* s)` (0x35b5a8): write the 0x34-byte header at
/// `self + 4`, the path at `self + 0x48`, the pointer at `self + 0x40` through the stream's
/// Write/WritePtr slots, then for each of `count` splines the word at `+0x78`. Returns the old
/// final `v0` (`count` when no loop runs, else 0).
pub fn multi_spline_modifier_save(c: &mut Cpu, this_full: u64, stream_full: u64) -> R<u64> {
    let this = this_full as u32;
    c.release_object(this);
    let stream = stream_full as u32;

    // s->Write(&self->count, 0x34)
    let vt = rd32(c, stream);
    let delta = c.lh(vt.wrapping_add(STREAM_WRITE_SLOT)) as u32;
    let target = rd32(c, vt.wrapping_add(STREAM_WRITE_SLOT + 4));
    let receiver = sx(stream.wrapping_add(delta));
    call_full(
        c,
        target,
        [
            receiver as u64,
            sx(this.wrapping_add(MS_COUNT)) as u64,
            MODIFIER_HEADER_BYTES,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;

    // SplineModifier_SavePath(&self->path, s)
    call_full(
        c,
        SPLINE_SAVE_PATH,
        [
            sx(this.wrapping_add(MS_PATH)) as u64,
            stream_full,
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;

    // s->WritePtr(self->owner)
    let vt = rd32(c, stream);
    let delta = c.lh(vt.wrapping_add(STREAM_WRITE_PTR_SLOT)) as u32;
    let target = rd32(c, vt.wrapping_add(STREAM_WRITE_PTR_SLOT + 4));
    let owner = sx(c.read_object(this, |m: &MultiSplineModifier| m.instance));
    let receiver = sx(stream.wrapping_add(delta));
    call_full(c, target, [receiver as u64, owner, 0, 0, 0, 0, 0, 0])?;

    let count = sx(c.read_object(this, |m: &MultiSplineModifier| m.count) as u32);
    if (count as i64) <= 0 {
        return Ok(count);
    }
    let mut splines = c.read_object(this, |m: &MultiSplineModifier| m.node_instances);
    let mut i: u32 = 0;
    loop {
        let at = (i << 2).wrapping_add(splines);
        let vt = rd32(c, stream);
        i = i.wrapping_add(1);
        let spline = table_word(c, at);
        let delta = c.lh(vt.wrapping_add(STREAM_WRITE_SLOT)) as u32;
        let target = rd32(c, vt.wrapping_add(STREAM_WRITE_SLOT + 4));
        let receiver = sx(stream.wrapping_add(delta));
        call_full(
            c,
            target,
            [
                receiver as u64,
                sx(spline.wrapping_add(SPLINE_WORD)) as u64,
                SPLINE_ENTRY_BYTES,
                0,
                0,
                0,
                0,
                0,
            ],
        )?;
        let count = sx(c.read_object(this, |m: &MultiSplineModifier| m.count) as u32);
        if !((sx(i) as i64) < (count as i64)) {
            return Ok(0);
        }
        splines = c.read_object(this, |m: &MultiSplineModifier| m.node_instances);
        if event_due(c) {
            deliver_event_here(c, MULTI_SAVE_LOOP_HEAD);
        }
    }
}

// --- SplineModifier_Save (0x00359f30). -------------------------------------------------------

/// `void SplineModifier::writeToReplayFrame(cBxReplayFrame* data)` (0x359f30): write `self + 0x10`
/// (0x50 bytes) through the stream's second virtual slot (`vt + 8`), then the path at
/// `self + 0xd8` via `SplineModifier_SavePath`.
pub fn spline_modifier_save(c: &mut Cpu, this_full: u64, stream_full: u64) -> R<()> {
    let this = this_full as u32;
    let stream = stream_full as u32;
    let vt = rd32(c, stream);
    let delta = c.lh(vt.wrapping_add(STREAM_WRITE_SLOT)) as u32;
    let target = rd32(c, vt.wrapping_add(STREAM_WRITE_SLOT + 4));
    let receiver = sx(stream.wrapping_add(delta));
    call_full(
        c,
        target,
        [
            receiver as u64,
            sx(this.wrapping_add(SPLINE_SAVE_BASE)) as u64,
            SPLINE_V02_BYTES,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    call_full(
        c,
        SPLINE_SAVE_PATH,
        [
            sx(this.wrapping_add(SPLINE_PATH_OFFSET)) as u64,
            stream_full,
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    Ok(())
}

// --- MultiSplineModifier_AddRef (0x0035aad0). ------------------------------------------------

/// `int MultiSplineModifier_AddRef(MultiSplineModifier* m)` (0x35aad0): increment the reference
/// count at `+0x34` and return the sign-extended new value.
pub fn multi_spline_modifier_add_ref(c: &mut Cpu, this: u32) -> u64 {
    c.with_view(this, |m: &mut MultiSplineModifier| {
        m.focus_count = m.focus_count.wrapping_add(1);
        sx(m.focus_count)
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

fn a_spline_modifier_update_transform(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = spline_modifier_update_transform(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_spatial_hash_remove(c: &mut Cpu) {
    let pc = c.pc;
    match pc {
        SH_REMOVE_ENTRY => {
            let _ = spatial_hash_remove(
                c,
                arg64(c, 0),
                arg64(c, 1),
                arg64(c, 2),
                arg64(c, 3),
                arg64(c, 4),
            );
        }
        SH_REMOVE_NOT_EMPTY => {
            let frame = c.g[SP][0] as u32;
            spatial_hash_finish_no_delete(c, frame);
        }
        SH_REMOVE_SCAN_ITEMS => {
            let frame = c.g[SP][0] as u32;
            let child_slot = c.g[S0][0] as u32;
            let seen = c.g[A0][0] as u32;
            let slot_ptr = c.g[V1][0] as u32;
            // The cell the slot is in: its own block (a fixture's has none: the raw word).
            let node = c.block_start(child_slot).unwrap_or(child_slot);
            let child = slot_ptr.wrapping_sub(SH_NODE_ITEMS).wrapping_sub(4 * seen);
            let _ = spatial_hash_scan_loop(c, frame, node, child_slot, child, seen);
        }
        SH_REMOVE_AFTER_CHILD => {
            let frame = c.g[SP][0] as u32;
            let child_slot = c.g[S0][0] as u32;
            let node = c.block_start(child_slot).unwrap_or(child_slot);
            let _ = spatial_hash_scan_child(c, frame, node, child_slot);
        }
        pc => c.jump_out(pc, SH_REMOVE_ENTRY, SH_REMOVE_END),
    }
}

fn a_spline_modifier_update(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = spline_modifier_update(c, arg(c, 0));
    done_u64(c, ra, r);
}

fn a_multi_spline_modifier_save(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = multi_spline_modifier_save(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_spline_modifier_save(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = spline_modifier_save(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_multi_spline_modifier_add_ref(c: &mut Cpu) {
    let v = multi_spline_modifier_add_ref(c, arg(c, 0));
    c.g[V0][0] = v;
    c.pc = c.g[RA][0] as u32;
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0035_9830,
        a_spline_modifier_update_transform,
        "SplineModifier_UpdateTransform",
    ),
    (0x0032_84b8, a_spatial_hash_remove, "SpatialHash_Remove"),
    (
        0x0035_9698,
        a_spline_modifier_update,
        "SplineModifier_Update",
    ),
    (
        0x0035_b5a8,
        a_multi_spline_modifier_save,
        "MultiSplineModifier_Save",
    ),
    (0x0035_9f30, a_spline_modifier_save, "SplineModifier_Save"),
    (
        0x0035_aad0,
        a_multi_spline_modifier_add_ref,
        "MultiSplineModifier_AddRef",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, Rng, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, GP, RA, T0, V0};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_intersect::object_call_helpers::make_follower_live;

    const MS_REFS: u32 = 0x34;
    const MS_OWNER: u32 = 0x40;
    const MS_SPLINES: u32 = 0x44;

    /// This module's gate word and magic (`target/gate/native/n22/gates.tsv` row `splinemodifier_2`).
    const GATE: u32 = DATA + 0x2e50;
    const MAGIC: u32 = 0x5e22_0036;

    const RESULT: u32 = DATA + 0x60000;
    const CFG: u32 = DATA + 0x60100;
    const CFG_SIZE: u32 = 0x200;
    const CFG_TICK_CNT: u32 = 0x00;
    const CFG_TICK_VALS: u32 = 0x10;
    const CFG_EVAL_POS: u32 = 0x40;
    const CFG_EVAL_DIR: u32 = 0x50;
    const CFG_EVAL_ACC: u32 = 0x60;

    const MATH_SIN_COS: u32 = 0x0031_be50;

    // Fixture objects (DATA + 0x50000 .. 0x55fff).
    const SELF_UT: u32 = DATA + 0x50000;
    const NODE_BASE: u32 = DATA + 0x50200;
    const ITEM_KEY_SH: u32 = DATA + 0x51000;
    const AT_KEY_SH: u32 = DATA + 0x51010;
    const LINK_SH: u32 = DATA + 0x51100;
    const NEXT_SH: u32 = DATA + 0x51200;
    const PREV_SH: u32 = DATA + 0x51300;
    const HEAD_SH: u32 = DATA + 0x51400;
    const SELF_UPD: u32 = DATA + 0x52000;
    const SELF_MSV: u32 = DATA + 0x53000;
    const STREAM_MSV: u32 = DATA + 0x53200;
    const VT_MSV: u32 = DATA + 0x53400;
    const SPLINES_MSV: u32 = DATA + 0x53600;
    const SELF_SV: u32 = DATA + 0x54000;
    const STREAM_SV: u32 = DATA + 0x54200;
    const VT_SV: u32 = DATA + 0x54400;
    const SELF_ADD: u32 = DATA + 0x55000;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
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
        fake_eval_path_at_distance s11 OVERRIDE_00345248 f_00345248__generated |c| {
            let pos = c.g[A1][0] as u32;
            let dir = c.g[A2][0] as u32;
            let acc = c.g[A3][0] as u32;
            for i in 0..4u32 {
                let v = c.bus.read32(CFG + CFG_EVAL_POS + 4 * i);
                c.sw(pos.wrapping_add(4 * i), v as u64);
                let v = c.bus.read32(CFG + CFG_EVAL_DIR + 4 * i);
                c.sw(dir.wrapping_add(4 * i), v as u64);
                let v = c.bus.read32(CFG + CFG_EVAL_ACC + 4 * i);
                c.sw(acc.wrapping_add(4 * i), v as u64);
            }
            c.g[V0][0] = 0;
            c.pc = c.g[RA][0] as u32;
        };
        fake_math_atan s10 OVERRIDE_0031C228 f_0031c228__generated |c| {
            let x = FpuF32(c.f[12]);
            let out = x * FpuF32::from_f32(0.25) + FpuF32::from_f32(0.125);
            c.f[0] = out.0;
            c.g[V0][0] = 0;
            c.pc = c.g[RA][0] as u32;
        };
        fake_math_sin_cos s10 OVERRIDE_0031BE50 f_0031be50__generated |c| {
            let (sin, cos) = ps2_sin_cos(FpuF32(c.f[12]));
            let a0 = c.g[A0][0] as u32;
            let a1 = c.g[A1][0] as u32;
            c.sw(a0, sin.0 as u64);
            c.sw(a1, cos.0 as u64);
            c.g[V0][0] = 0;
            c.pc = c.g[RA][0] as u32;
        };
        fake_builtin_delete s10 OVERRIDE_00317E50 f_00317e50__generated |c| {
            c.g[V0][0] = 0x0bad_f00d;
            c.pc = c.g[RA][0] as u32;
        };
        fake_world_get_seconds_per_tick s09 OVERRIDE_002D1C70 f_002d1c70__generated |c| {
            let n = c.bus.read32(CFG + CFG_TICK_CNT);
            c.bus.write32(CFG + CFG_TICK_CNT, n.wrapping_add(1));
            c.f[0] = c.bus.read32(CFG + CFG_TICK_VALS + 4 * (n % 8));
            c.g[V0][0] = 0;
            c.pc = c.g[RA][0] as u32;
        };
        fake_spline_save_path s11 OVERRIDE_00345538 f_00345538__generated |c| {
            c.g[V0][0] = 0x1234_5678;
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

    // --- SplineModifier_UpdateTransform. ------------------------------------------------------
    // Branches: modes 0..4 (yaw modes 2/3, pitch modes 1/3), yaw x<0 with y>0/y<0 quadrants, yaw
    // x==0 with y zero/positive/negative, pitch x==0 and y signs, normalised direction (all zero,
    // negative components, w term), spin zero / +0 / -0 / non-zero with rotation-matrix multiply,
    // path position translation, literal constants from gp and up axis from D_004FF160. The old
    // body's four Math_SinCos calls are dropped from the log; the typed body uses the pure core.

    fn drop_sin_cos(c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        let _ = c;
        if r[0] as u32 == MATH_SIN_COS {
            fakes::Map::Drop(0)
        } else {
            fakes::Map::Keep
        }
    }

    pair_void!(
        old_spline_modifier_update_transform,
        new_spline_modifier_update_transform,
        ssx3_ee::s11::f_00359830__generated,
        a_spline_modifier_update_transform
    );

    #[test]
    fn spline_modifier_update_transform_boundary() {
        const ENTRY: u32 = 0x0035_9830;
        fakes::boundary_mapped(
            old_spline_modifier_update_transform,
            new_spline_modifier_update_transform,
            160,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                fill(c, &mut r, SELF_UT, 0x100 / 4);
                put32(c, SELF_UT + SMX_MODE, (seed % 5) as u32);
                let spin = match seed % 6 {
                    0 => 0.0f32.to_bits(),
                    1 => 0x8000_0000,
                    _ => r.f32(3.0) | 1,
                };
                put32(c, SELF_UT + SMX_SPIN, spin);
                put32(c, SELF_UT + SMX_DIST, r.f32(5.0));
                put32(c, SELF_UT + SMX_DIRTY, 1);

                for i in 0..4u32 {
                    put32(c, CFG + CFG_EVAL_POS + 4 * i, r.f32(4.0));
                    put32(c, CFG + CFG_EVAL_ACC + 4 * i, r.f32(4.0));
                }
                let dir = match seed % 10 {
                    0 => [0.0f32, 0.0, 0.0, 0.0],
                    1 => [0.0, 1.0, 0.0, 1.0],
                    2 => [0.0, -1.0, 0.25, 1.0],
                    3 => [-2.0, 1.0, 0.5, 1.0],
                    4 => [-2.0, -1.0, -0.5, 0.0],
                    5 => [2.0, -1.0, 0.5, 1.0],
                    6 => [1.0, 0.0, 0.0, 0.0],
                    7 => [0.0, 0.0, 1.0, 0.0],
                    8 => [0.5, -0.5, -1.0, 0.25],
                    _ => [
                        f32::from_bits(r.f32(4.0)),
                        f32::from_bits(r.f32(4.0)),
                        f32::from_bits(r.f32(4.0)),
                        f32::from_bits(r.f32(4.0)),
                    ],
                };
                for (i, v) in dir.iter().enumerate() {
                    put32(c, CFG + CFG_EVAL_DIR + 4 * i as u32, v.to_bits());
                }

                let gp = c.g[GP][0] as u32;
                let lits = [
                    (0x2a50u32, 0.25f32),
                    (0x2a4c, -0.5),
                    (0x2a48, 1.25),
                    (0x2a44, -2.0),
                    (0x2a40, 0.75),
                    (0x2a3c, -1.5),
                    (0x2a38, 2.25),
                    (0x2a34, -0.25),
                ];
                for (off, v) in lits {
                    put32(c, gp.wrapping_sub(off), v.to_bits());
                }
                let up = match seed % 3 {
                    0 => [0.0f32, 0.0, 1.0, 0.0],
                    1 => [1.0, 0.0, 0.0, 0.0],
                    _ => [
                        f32::from_bits(r.f32(2.0)),
                        f32::from_bits(r.f32(2.0)),
                        f32::from_bits(r.f32(2.0)),
                        0.0,
                    ],
                };
                for (i, v) in up.iter().enumerate() {
                    put32(c, SM_UP_AXIS + 4 * i as u32, v.to_bits());
                }
                c.g[A0][0] = high_bits(&mut r, seed) | SELF_UT as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            drop_sin_cos,
            &[],
        );
    }

    // --- SpatialHash_Remove. ------------------------------------------------------------------
    // Branches: leaf at the root (no recursion), descents of 1..4 levels, item level 0..top, all
    // 8 link next/prev combinations (including next==0/prev==0), unlink as head/tail/middle,
    // child deletion cascading up, kept by a non-empty child pointer, kept by an extra item in a
    // node slot, and item scans starting at each of the 3 slots. Event back-edge delivery is not
    // reached in the 60 Hz fixtures.

    pair!(
        old_spatial_hash_remove,
        new_spatial_hash_remove,
        ssx3_ee::s10::f_003284b8__generated,
        a_spatial_hash_remove
    );

    #[test]
    fn spatial_hash_remove_boundary() {
        const ENTRY: u32 = 0x0032_84b8;
        fakes::boundary(
            old_spatial_hash_remove,
            new_spatial_hash_remove,
            200,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                for i in 0..(5 * 0x100 / 4) {
                    put32(c, NODE_BASE + 4 * i, 0);
                }
                fill(c, &mut r, LINK_SH, 0x20 / 4);
                fill(c, &mut r, NEXT_SH, 0x20 / 4);
                fill(c, &mut r, PREV_SH, 0x20 / 4);
                fill(c, &mut r, HEAD_SH, 0x20 / 4);

                let top = 1 + (seed % 4);
                let item_level = (seed / 4) % (top + 1);
                let span = 1u32 << top;
                let x = r.next_u32() % span;
                let y = r.next_u32() % span;
                let z = r.next_u32() % span;
                put32(c, ITEM_KEY_SH, item_level);
                put32(c, ITEM_KEY_SH + 4, x);
                put32(c, ITEM_KEY_SH + 8, y);
                put32(c, ITEM_KEY_SH + 0xc, z);
                put32(c, AT_KEY_SH, top);
                put32(c, AT_KEY_SH + 4, 0);
                put32(c, AT_KEY_SH + 8, 0);
                put32(c, AT_KEY_SH + 0xc, 0);

                let chain = (top - item_level) as usize;
                for k in 0..chain {
                    let parent_level = top - k as u32;
                    let shift = parent_level - item_level - 1;
                    let bx = (x >> shift) & 1;
                    let by = (y >> shift) & 1;
                    let bz = (z >> shift) & 1;
                    let parent = NODE_BASE + 0x100 * k as u32;
                    let child = parent + 0x100;
                    let slot_at = parent + (bx << 4) + (by << 3) + (bz << 2);
                    put32(c, slot_at, child);
                }
                let leaf_node = NODE_BASE + 0x100 * chain as u32;

                let slot = r.next_u32() % 3;
                let (next, prev) = match seed % 5 {
                    0 => (0u32, 0u32),
                    1 => (NEXT_SH, 0),
                    2 => (0, PREV_SH),
                    3 => (NEXT_SH, PREV_SH),
                    _ => (PREV_SH, NEXT_SH),
                };
                put32(c, LINK_SH + SH_LINK_NEXT, next);
                put32(c, LINK_SH + SH_LINK_PREV, prev);
                put32(c, HEAD_SH, 0xdead_beef);
                if prev == 0 {
                    put32(c, leaf_node + SH_NODE_ITEMS + 4 * slot, LINK_SH);
                } else {
                    put32(c, leaf_node + SH_NODE_ITEMS + 4 * slot, HEAD_SH);
                }

                match seed % 4 {
                    1 => {
                        // Extra item in the leaf node (another slot).
                        let j = (slot + 1 + (seed / 4) % 2) % 3;
                        put32(c, leaf_node + SH_NODE_ITEMS + 4 * j, HEAD_SH);
                    }
                    2 => {
                        // Extra item at a middle/root node stops the delete cascade.
                        let k = if chain == 0 {
                            0
                        } else {
                            (seed / 4) as usize % (chain + 1)
                        };
                        let node = NODE_BASE + 0x100 * k as u32;
                        let j = r.next_u32() % 3;
                        put32(c, node + SH_NODE_ITEMS + 4 * j, HEAD_SH);
                    }
                    3 if chain > 0 => {
                        // Non-empty child pointer in the leaf node keeps it.
                        let child_idx = seed % 8;
                        put32(c, leaf_node + 4 * child_idx, NEXT_SH);
                    }
                    _ => {}
                }

                c.g[A0][0] = high_bits(&mut r, seed) | NODE_BASE as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | slot as u64;
                c.g[A2][0] = high_bits(&mut r, seed / 3) | LINK_SH as u64;
                c.g[A3][0] = high_bits(&mut r, seed / 4) | ITEM_KEY_SH as u64;
                c.g[T0][0] = high_bits(&mut r, seed / 5) | AT_KEY_SH as u64;
            },
        );
    }

    // --- SplineModifier_Update. ---------------------------------------------------------------
    // Branches: accel_time <= 0 and > 0; active==0 and stopped!=0 early returns; before-start,
    // past-end and inside positions across all five modes (0 stop, 2 bounce, 4 stop, 1/3 wrap);
    // margins from the gp literals; the three World_GetSecondsPerTick calls; v0 (0, the stopped
    // word, or 1) and dirty flag retained/cleared.

    pair!(
        old_spline_modifier_update,
        new_spline_modifier_update,
        |c: &mut Cpu| {
            c.release_object(SELF_UPD + SMX_PATH);
            ssx3_ee::s11::f_00359698__generated(c);
        },
        a_spline_modifier_update
    );

    #[test]
    fn spline_modifier_update_boundary() {
        const ENTRY: u32 = 0x0035_9698;
        fakes::boundary(
            old_spline_modifier_update,
            new_spline_modifier_update,
            144,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                fill(c, &mut r, SELF_UPD, 0x100 / 4);
                let case = seed % 18;
                let mut active = 1u32;
                let mut stopped = 0u32;
                let mode: u32;
                let pos: f32;
                let speed: f32;
                let dt: f32;
                let length: f32;
                let mut accel = 0.0f32;
                let mut accel_time: f32;
                if case < 15 {
                    let boundary = case / 5;
                    mode = case % 5;
                    pos = match boundary {
                        0 => -60.0,
                        1 => 5.0,
                        _ => -49.0,
                    };
                    speed = 100.0;
                    dt = 0.5;
                    length = 10.0;
                } else if case == 15 {
                    active = 0;
                    mode = r.next_u32() % 5;
                    pos = f32::from_bits(r.f32(4.0));
                    speed = f32::from_bits(r.f32(8.0));
                    dt = f32::from_bits(r.f32(1.0));
                    length = f32::from_bits(r.f32(5.0));
                } else if case == 16 {
                    active = 3;
                    stopped = 0x8000_0000;
                    mode = r.next_u32() % 5;
                    pos = f32::from_bits(r.f32(4.0));
                    speed = f32::from_bits(r.f32(8.0));
                    dt = f32::from_bits(r.f32(1.0));
                    length = f32::from_bits(r.f32(5.0));
                } else {
                    active = r.next_u32() | 1;
                    stopped = if seed % 2 == 0 { 0 } else { r.next_u32() | 1 };
                    mode = r.next_u32() % 6;
                    pos = f32::from_bits(r.f32(8.0));
                    speed = f32::from_bits(r.f32(40.0));
                    dt = f32::from_bits(r.f32(0.5));
                    length = f32::from_bits(r.f32(4.0));
                    accel = f32::from_bits(r.f32(3.0));
                }
                match (seed / 18) % 3 {
                    0 => accel_time = 0.0,
                    1 => accel_time = -0.5,
                    _ => accel_time = 2.0,
                }
                if case == 17 {
                    accel_time = if seed % 2 == 0 { 1.25 } else { -0.25 };
                }
                put32(c, SELF_UPD + SM_ACCEL_TIME, accel_time.to_bits());
                put32(c, SELF_UPD + SM_ACCEL, accel.to_bits());
                put32(c, SELF_UPD + SM_SPEED, speed.to_bits());
                put32(c, SELF_UPD + SM_POS, pos.to_bits());
                put32(c, SELF_UPD + SMX_PATH + 0xc, length.to_bits());
                if r.next_u32() % 2 == 0 {
                    make_follower_live(c, SELF_UPD + SMX_PATH);
                }
                put32(c, SELF_UPD + SM_MODE, mode);
                put32(c, SELF_UPD + SM_ACTIVE, active);
                put32(c, SELF_UPD + SM_STOPPED, stopped);
                put32(c, SELF_UPD + SM_DIRTY, 0x1111_1111);
                for i in 0..8u32 {
                    put32(c, CFG + CFG_TICK_VALS + 4 * i, dt.to_bits());
                }
                let gp = c.g[GP][0] as u32;
                put32(c, gp.wrapping_sub(GP_END_MARGIN_STOP), 0.1f32.to_bits());
                put32(c, gp.wrapping_sub(GP_END_MARGIN_BOUNCE), 0.25f32.to_bits());
                put32(c, gp.wrapping_sub(GP_END_MARGIN_STOP4), 0.05f32.to_bits());
                c.g[A0][0] = high_bits(&mut r, seed) | SELF_UPD as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- MultiSplineModifier_Save. ------------------------------------------------------------
    // Branches: count <= 0 (no loop; v0 = count) and loop counts 1..4; stream Write/WritePtr
    // virtual slots with varied deltas and fake targets; the SavePath call forwarding the whole
    // 64-bit stream lane; the loop re-reading count and spline array, writing each +0x78 word.

    pair!(
        old_multi_spline_modifier_save,
        new_multi_spline_modifier_save,
        ssx3_ee::s11::f_0035b5a8__generated,
        a_multi_spline_modifier_save
    );

    #[test]
    fn multi_spline_modifier_save_boundary() {
        const ENTRY: u32 = 0x0035_b5a8;
        fakes::boundary_mapped(
            old_multi_spline_modifier_save,
            new_multi_spline_modifier_save,
            96,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                fill(c, &mut r, SELF_MSV, 0x80 / 4);
                fill(c, &mut r, STREAM_MSV, 0x40 / 4);
                fill(c, &mut r, VT_MSV, 0x60 / 4);
                fill(c, &mut r, SPLINES_MSV, 0x20 / 4);
                let count: i32 = match seed % 7 {
                    0 => -1,
                    1 => 0,
                    2 => 1,
                    3 => 2,
                    4 => 3,
                    5 => 4,
                    _ => -5,
                };
                put32(c, SELF_MSV + MS_COUNT, count as u32);
                put32(c, SELF_MSV + MS_OWNER, r.next_u32());
                put32(c, SELF_MSV + MS_SPLINES, SPLINES_MSV);
                for i in 0..4u32 {
                    put32(c, SPLINES_MSV + 4 * i, DATA + 0x56000 + 0x40 * i);
                }
                put32(c, STREAM_MSV, VT_MSV);
                let delta_write = match seed % 6 {
                    0 => 0i16,
                    1 => 4,
                    2 => -4,
                    3 => 0x7ffc,
                    4 => i16::MIN,
                    _ => (r.next_u32() as i16) & !3,
                };
                let delta_ptr = match (seed / 3) % 5 {
                    0 => 0i16,
                    1 => 8,
                    2 => -8,
                    3 => 0x7ff8,
                    _ => i16::MAX & !3,
                };
                c.bus
                    .write16(VT_MSV + STREAM_WRITE_SLOT as u32, delta_write as u16);
                c.bus.write32(VT_MSV + STREAM_WRITE_SLOT + 4, fakes::FAKE);
                c.bus
                    .write16(VT_MSV + STREAM_WRITE_PTR_SLOT, delta_ptr as u16);
                c.bus
                    .write32(VT_MSV + STREAM_WRITE_PTR_SLOT + 4, fakes::FAKE + 0x10);
                c.g[A0][0] = high_bits(&mut r, seed) | SELF_MSV as u64;
                crate::difftest::adopt_stale::<MultiSplineModifier>(c, SELF_MSV);
                c.g[A1][0] = high_bits(&mut r, seed / 2) | STREAM_MSV as u64;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            |c, args| {
                if args[2] as u32 == SELF_MSV + 4 {
                    assert!(c.live_object::<MultiSplineModifier>(SELF_MSV).is_none());
                }
                fakes::Map::Keep
            },
            &[],
        );
    }

    // --- SplineModifier_Save. -----------------------------------------------------------------
    // Branches: virtual stream slot +8 (varied delta) writing self+0x10 (0x50 bytes), then
    // SavePath(self+0xd8, whole stream lane); returns the SavePath callee's v0.

    pair!(
        old_spline_modifier_save,
        new_spline_modifier_save,
        ssx3_ee::s11::f_00359f30__generated,
        a_spline_modifier_save
    );

    #[test]
    fn spline_modifier_save_boundary() {
        const ENTRY: u32 = 0x0035_9f30;
        fakes::boundary(
            old_spline_modifier_save,
            new_spline_modifier_save,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                fill(c, &mut r, SELF_SV, 0x100 / 4);
                fill(c, &mut r, STREAM_SV, 0x40 / 4);
                fill(c, &mut r, VT_SV, 0x20 / 4);
                put32(c, STREAM_SV, VT_SV);
                let delta = match seed % 5 {
                    0 => 0i16,
                    1 => 4,
                    2 => -4,
                    3 => 0x7ffc,
                    _ => i16::MIN,
                };
                c.bus.write16(VT_SV + STREAM_WRITE_SLOT, delta as u16);
                c.bus.write32(VT_SV + STREAM_WRITE_SLOT + 4, fakes::FAKE);
                c.g[A0][0] = high_bits(&mut r, seed) | SELF_SV as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | STREAM_SV as u64;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- MultiSplineModifier_AddRef. ----------------------------------------------------------
    // Leaf: increment +0x34, sign-extended result and wrapped store around 0, -1, 0x80000000 and
    // 0x7fffffff.

    pair!(
        old_multi_spline_modifier_add_ref,
        new_multi_spline_modifier_add_ref,
        ssx3_ee::s11::f_0035aad0__generated,
        a_multi_spline_modifier_add_ref
    );

    #[test]
    fn multi_spline_modifier_add_ref_boundary() {
        const ENTRY: u32 = 0x0035_aad0;
        fakes::boundary_mapped(
            old_multi_spline_modifier_add_ref,
            new_multi_spline_modifier_add_ref,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                fill(c, &mut r, SELF_ADD, 0x40 / 4);
                let refs = match seed % 6 {
                    0 => 0u32,
                    1 => 1,
                    2 => 0x8000_0000,
                    3 => 0x7fff_ffff,
                    4 => 0xffff_ffff,
                    _ => r.next_u32(),
                };
                put32(c, SELF_ADD + MS_REFS, refs);
                c.g[A0][0] = high_bits(&mut r, seed) | SELF_ADD as u64;
                crate::difftest::adopt_stale::<MultiSplineModifier>(c, SELF_ADD);
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }
}
