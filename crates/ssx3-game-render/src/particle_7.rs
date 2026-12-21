//! `particle_7` (renderer), native (`docs/plans/single-loop.md`, cluster n25, list
//! `list-n25-render-particle-7`): the irradiance lookup wrapper and the two Bezier patch
//! tessellators.
//!
//! `Irradiance_GetEntryByName` (0x0038ac20) forwards whole 64-bit `IrradianceSet*` / `char*`
//! lanes through `Irradiance_FindIndex` (0x0038ac50) and `Irradiance_GetEntry` (0x0038abf8),
//! preserving the callee's whole 64-bit `v0` into the second call and the return value.
//!
//! The two tessellators evaluate the bicubic patch with the old VU0 macro operation order on
//! [`VuF32`] (`mula`/`madda`/`madda`/`madd`), read the control points and per-row/per-point basis
//! quads at their original points (with `lqc2`'s 16-byte alignment), store each packed `Vec3`
//! with the old `sdl`/`sdr`/`sw` grouping, and in the Alt pass 2 compute the cross product and
//! normalisation with [`FpuF32`] in the original `mul_s`/`sub_s`/`add_s`/`sqrt_s`/`div_s` order.
//! The VU0 scratch registers the old bodies leave behind (`VF1`..`VF23` and `ACC`) are published
//! through `ps2f::vu0_scratch`.
//!
//! Held out of `TYPED` under Rule 4 (legacy callees write private stack scratch that the body
//! reads back and passes across calls; the old register-level body stays in `ssx3-game`):
//!
//! - `Irradiance_AddDynamicLight` (0x0038a6a8): `Irradiance_SpotLightVector` (0x0038a530) and
//!   `Irradiance_PointLightVector` (0x0038a618) write the direction vector at `frame+0x00..0x0f`
//!   and the three float outputs at `frame+0x20..0x2b` (point: `frame+0x20..0x27`); the body reads
//!   `frame+0x20`/`+0x24`/`+0x28` back and passes `frame+0x00` (direction) and
//!   `frame+0x10..0x1b` (scaled colour) as `a1`/`a2` to `Irradiance_AddDirectional` (0x00389520).
//!   Frontier: `frame+0x00..frame+0x2b`.
//!
//! Not reproduced on purpose: cycle charges; guest stack frames and saved registers; the old
//! bodies' FPU/LO/HI leftovers and incidental `v0` of the void tessellators; event back-edge
//! delivery timing (native code charges no cycles, so the 60 Hz boundary fixtures never make an
//! event due); stale argument registers for callees that ignore them. Kernel services: none.

use crate::abi::{arg, arg64, ret};
use crate::call::{call_ptr, Unwound, JOB_RA};
use crate::events::{deliver_event_here, event_due};
use crate::ps2f::{vu0_scratch, FpuF32, Vec4, VuF32};
use ssx3_ee_rt::cpu::{reg::*, Cpu};
use ssx3_ee_rt::funcs::GuestFn;

type R<T> = Result<T, Unwound>;
type V4 = [VuF32; 4];

// --- Guest functions still called by address. --------------------------------------------------

/// `Irradiance_FindIndex(IrradianceSet*, const char*)` (0x0038_ac50).
const IRRADIANCE_FIND_INDEX: u32 = 0x0038_ac50;
/// `Irradiance_GetEntry(IrradianceSet*, int)` (0x0038_abf8).
const IRRADIANCE_GET_ENTRY: u32 = 0x0038_abf8;

/// Loop back-edge heads of `BezierPatchCache_TessPositions` (0x0037_4180).
const TESS_ROW_HEAD: u32 = 0x0037_41e8;
const TESS_POINT_HEAD: u32 = 0x0037_4240;
/// Loop back-edge heads of `BezierPatchCache_TessPositionsAlt` (0x0037_4518).
const ALT_DU_ROW_HEAD: u32 = 0x0037_4590;
const ALT_DU_POINT_HEAD: u32 = 0x0037_45e8;
const ALT_DV_ROW_HEAD: u32 = 0x0037_4648;
const ALT_DV_POINT_HEAD: u32 = 0x0037_46b0;

// `BezierPatchCache` fields read by the tessellators (per LOD).
const CACHE_VALUE_BASIS: u32 = 0x190;
const CACHE_COUNT: u32 = 0x19c;
const CACHE_DERIV_BASIS: u32 = 0x310;
/// Control points start at `patch + 0x40` (16 quads).
const PATCH_CONTROL: u32 = 0x40;

// --- Helpers. ----------------------------------------------------------------------------------

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_guest(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

// --- Irradiance_GetEntryByName (0x0038ac20). --------------------------------------------------

/// `IrradianceEntry* Irradiance_GetEntryByName(IrradianceSet* s, char* name)` (0x0038ac20):
/// `Irradiance_GetEntry(s, Irradiance_FindIndex(s, name))`. Whole 64-bit argument lanes and the
/// whole 64-bit `v0` pass through unchanged.
pub fn irradiance_get_entry_by_name(c: &mut Cpu, s: u64, name: u64) -> R<u64> {
    let index = call_guest(c, IRRADIANCE_FIND_INDEX, [s, name, 0, 0, 0, 0, 0, 0])?;
    call_guest(c, IRRADIANCE_GET_ENTRY, [s, index, 0, 0, 0, 0, 0, 0])
}

// --- Bezier patch tessellation helpers. -------------------------------------------------------

/// `lqc2`: a 16-byte quadword with the low address bits ignored.
fn read_quad(c: &mut Cpu, a: u32) -> V4 {
    let q = c.bus.read128(a);
    [
        VuF32(q as u32),
        VuF32((q >> 32) as u32),
        VuF32((q >> 64) as u32),
        VuF32((q >> 96) as u32),
    ]
}

fn as_vec4(v: V4) -> Vec4 {
    Vec4 {
        x: v[0],
        y: v[1],
        z: v[2],
        w: v[3],
    }
}

fn publish_vf(c: &mut Cpu, reg: usize, v: V4) {
    vu0_scratch::set_vf(c, reg, 0b1111, as_vec4(v));
}

fn publish_acc(c: &mut Cpu, v: V4) {
    vu0_scratch::set_acc(c, 0b1111, as_vec4(v));
}

/// The old `sdl`/`sdr`/`sw` copy of a packed `Vec3` (x, y, z) to `out`, keeping the
/// read-modify-write grouping and 4-byte-aligned `sw` of the original stores.
fn store_vec3(c: &mut Cpu, out: u32, x: u32, y: u32, z: u32) {
    let rt = (x as u64) | ((y as u64) << 32);
    let a = out.wrapping_add(7);
    let s = (a & 7) as u32;
    let mem = c.bus.read64(a);
    let mask = if s == 7 { 0 } else { u64::MAX << ((s + 1) * 8) };
    let v = (mem & mask) | (rt >> (56 - s * 8));
    c.bus.write64(a & !7, v);
    let a = out;
    let s = (a & 7) as u32;
    let mem = c.bus.read64(a);
    let mask = if s == 0 { 0 } else { u64::MAX >> ((8 - s) * 8) };
    let v = (mem & mask) | (rt << (s * 8));
    c.bus.write64(a & !7, v);
    c.sw(out.wrapping_add(8), z as u64);
}

/// The `basis_row` VU0 sequence: the basis `w` weights the four columns of each group of
/// four control points into `VF18`..`VF21`. Returns the four rows and the final `ACC` (the
/// three-term accumulator left by the last `madd`).
fn basis_row(control: &[V4; 16], w: V4) -> ([V4; 4], V4) {
    let mut rows = [[VuF32::ZERO; 4]; 4];
    let mut acc_last = [VuF32::ZERO; 4];
    for k in 0..4 {
        let base = 4 * k;
        for l in 0..4 {
            let a0 = control[base][l] * w[0];
            let a1 = VuF32::madd(a0, control[base + 1][l], w[1]);
            let a2 = VuF32::madd(a1, control[base + 2][l], w[2]);
            rows[k][l] = VuF32::madd(a2, control[base + 3][l], w[3]);
            if k == 3 {
                acc_last[l] = a2;
            }
        }
    }
    (rows, acc_last)
}

/// The `curve_point` VU0 sequence: the basis `w` weights the four curve rows into `VF23`.
/// Returns the point and the final `ACC` (three terms).
fn curve_point(rows: &[V4; 4], w: V4) -> (V4, V4) {
    let mut point = [VuF32::ZERO; 4];
    let mut acc_last = [VuF32::ZERO; 4];
    for l in 0..4 {
        let a0 = rows[0][l] * w[0];
        let a1 = VuF32::madd(a0, rows[1][l], w[1]);
        let a2 = VuF32::madd(a1, rows[2][l], w[2]);
        point[l] = VuF32::madd(a2, rows[3][l], w[3]);
        acc_last[l] = a2;
    }
    (point, acc_last)
}

/// Pass 2 of `TessPositionsAlt` at one grid entry: `a = out[i]` (d/du), `b = d/dv`, then
/// `b x a / |b x a|` (or the raw cross product when its length is zero). FPU operations run in
/// the old `mul_s`/`sub_s`/`add_s`/`sqrt_s`/`div_s` order on [`FpuF32`].
fn normal_at(a: [FpuF32; 3], b: [FpuF32; 3]) -> [FpuF32; 3] {
    let ax = a[0];
    let ay = a[1];
    let az = a[2];
    let bx = b[0];
    let by = b[1];
    let bz = b[2];
    let f7 = by * az;
    let f5 = bz * ax;
    let f0 = bz * ay;
    let f1 = bx * az;
    let f2 = bx * ay;
    let nx = f7 - f0;
    let ny = f5 - f1;
    let f4 = by * ax;
    let sq0 = nx * nx;
    let sq1 = ny * ny;
    let nz = f2 - f4;
    let sum0 = sq0 + sq1;
    let sq2 = nz * nz;
    let sum = sum0 + sq2;
    let len = sum.sqrt();
    if len.eq_s(FpuF32::ZERO) {
        [nx, ny, nz]
    } else {
        let inv = FpuF32::ONE.div(len);
        let rz = nz * inv;
        let rx = nx * inv;
        let ry = ny * inv;
        [rx, ry, rz]
    }
}

// --- BezierPatchCache_TessPositions (0x00374180). ---------------------------------------------

/// `void BezierPatchCache_TessPositions(BezierPatchCache* cache, BezierPatch* patch, Vec3* out,
/// int lod)` (0x00374180): evaluate the bicubic patch on the LOD's `n x n` parameter grid and
/// write the packed positions row by row.
pub fn bezier_patch_cache_tess_positions(
    c: &mut Cpu,
    cache: u32,
    patch: u32,
    mut out: u32,
    lod: u32,
) {
    let slot = cache.wrapping_add(lod.wrapping_mul(4));
    let basis_ptr = c.lw(slot.wrapping_add(CACHE_VALUE_BASIS)) as u32;
    let n = c.lw(slot.wrapping_add(CACHE_COUNT)) as i64;
    let cp_addr = patch.wrapping_add(PATCH_CONTROL);
    let mut control: [V4; 16] = [[VuF32::ZERO; 4]; 16];
    for k in 0..16u32 {
        control[k as usize] = read_quad(c, cp_addr.wrapping_add(k * 0x10));
    }

    let mut last_row_w = [VuF32::ZERO; 4];
    let mut last_curve = [[VuF32::ZERO; 4]; 4];
    let mut last_point_w = [VuF32::ZERO; 4];
    let mut last_point = [VuF32::ZERO; 4];
    let mut last_acc = [VuF32::ZERO; 4];
    let mut any = false;

    let mut row = 0i64;
    while row < n {
        let row_w = read_quad(c, basis_ptr.wrapping_add((row as u32).wrapping_mul(0x10)));
        let (curve, _) = basis_row(&control, row_w);
        let mut j = 0i64;
        let mut point_ptr = basis_ptr;
        while j < n {
            let point_w = read_quad(c, point_ptr);
            let (point, acc) = curve_point(&curve, point_w);
            store_vec3(c, out, point[0].0, point[1].0, point[2].0);
            out = out.wrapping_add(0xc);
            point_ptr = point_ptr.wrapping_add(0x10);
            last_row_w = row_w;
            last_curve = curve;
            last_point_w = point_w;
            last_point = point;
            last_acc = acc;
            any = true;
            j += 1;
            if j < n && event_due(c) {
                deliver_event_here(c, TESS_POINT_HEAD);
            }
        }
        row += 1;
        if row < n && event_due(c) {
            deliver_event_here(c, TESS_ROW_HEAD);
        }
    }

    for (k, cp) in control.into_iter().enumerate() {
        publish_vf(c, 1 + k, cp);
    }
    if any {
        publish_vf(c, 17, last_row_w);
        for k in 0..4 {
            publish_vf(c, 18 + k, last_curve[k]);
        }
        publish_vf(c, 22, last_point_w);
        publish_vf(c, 23, last_point);
        publish_acc(c, last_acc);
    }
}

// --- BezierPatchCache_TessPositionsAlt (0x00374518). ------------------------------------------

/// `void BezierPatchCache_TessPositionsAlt(BezierPatchCache* cache, BezierPatch* patch,
/// Vec3* out, int lod)` (0x00374518): pass 1 writes d/du to `out`; pass 2 evaluates d/dv and
/// replaces each entry with the normalised cross product (raw when zero length).
pub fn bezier_patch_cache_tess_positions_alt(
    c: &mut Cpu,
    cache: u32,
    patch: u32,
    out: u32,
    lod: u32,
) {
    let slot = cache.wrapping_add(lod.wrapping_mul(4));
    let dbasis_ptr = c.lw(slot.wrapping_add(CACHE_DERIV_BASIS)) as u32;
    let n = c.lw(slot.wrapping_add(CACHE_COUNT)) as i64;
    let basis_ptr = c.lw(slot.wrapping_add(CACHE_VALUE_BASIS)) as u32;
    let cp_addr = patch.wrapping_add(PATCH_CONTROL);
    let mut control: [V4; 16] = [[VuF32::ZERO; 4]; 16];
    for k in 0..16u32 {
        control[k as usize] = read_quad(c, cp_addr.wrapping_add(k * 0x10));
    }

    // Pass 1: d/du into out.
    let mut out_du = out;
    let mut row = 0i64;
    while row < n {
        let row_w = read_quad(c, dbasis_ptr.wrapping_add((row as u32).wrapping_mul(0x10)));
        let (curve, _) = basis_row(&control, row_w);
        let mut j = 0i64;
        let mut point_ptr = basis_ptr;
        while j < n {
            let point_w = read_quad(c, point_ptr);
            let (point, _) = curve_point(&curve, point_w);
            store_vec3(c, out_du, point[0].0, point[1].0, point[2].0);
            out_du = out_du.wrapping_add(0xc);
            point_ptr = point_ptr.wrapping_add(0x10);
            j += 1;
            if j < n && event_due(c) {
                deliver_event_here(c, ALT_DU_POINT_HEAD);
            }
        }
        row += 1;
        if row < n && event_due(c) {
            deliver_event_here(c, ALT_DU_ROW_HEAD);
        }
    }

    // Pass 2: d/dv crossed with d/du, normalised.
    let mut out_dv = out;
    let mut last_row_w = [VuF32::ZERO; 4];
    let mut last_curve = [[VuF32::ZERO; 4]; 4];
    let mut last_point_w = [VuF32::ZERO; 4];
    let mut last_point = [VuF32::ZERO; 4];
    let mut last_acc = [VuF32::ZERO; 4];
    let mut any = false;
    row = 0i64;
    while row < n {
        let row_w = read_quad(c, basis_ptr.wrapping_add((row as u32).wrapping_mul(0x10)));
        let (curve, _) = basis_row(&control, row_w);
        let mut j = 0i64;
        let mut point_ptr = dbasis_ptr;
        while j < n {
            let point_w = read_quad(c, point_ptr);
            let (dv, acc) = curve_point(&curve, point_w);
            let a = [
                FpuF32(c.bus.read32(out_dv)),
                FpuF32(c.bus.read32(out_dv.wrapping_add(4))),
                FpuF32(c.bus.read32(out_dv.wrapping_add(8))),
            ];
            let b = [FpuF32(dv[0].0), FpuF32(dv[1].0), FpuF32(dv[2].0)];
            let nrm = normal_at(a, b);
            store_vec3(c, out_dv, nrm[0].0, nrm[1].0, nrm[2].0);
            out_dv = out_dv.wrapping_add(0xc);
            point_ptr = point_ptr.wrapping_add(0x10);
            last_row_w = row_w;
            last_curve = curve;
            last_point_w = point_w;
            last_point = dv;
            last_acc = acc;
            any = true;
            j += 1;
            if j < n && event_due(c) {
                deliver_event_here(c, ALT_DV_POINT_HEAD);
            }
        }
        row += 1;
        if row < n && event_due(c) {
            deliver_event_here(c, ALT_DV_ROW_HEAD);
        }
    }

    for (k, cp) in control.into_iter().enumerate() {
        publish_vf(c, 1 + k, cp);
    }
    if any {
        publish_vf(c, 17, last_row_w);
        for k in 0..4 {
            publish_vf(c, 18 + k, last_curve[k]);
        }
        publish_vf(c, 22, last_point_w);
        publish_vf(c, 23, last_point);
        publish_acc(c, last_acc);
    }
}

// --- Adapters. ---------------------------------------------------------------------------------

fn a_irradiance_get_entry_by_name(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = irradiance_get_entry_by_name(c, arg64(c, 0), arg64(c, 1));
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_bezier_patch_cache_tess_positions(c: &mut Cpu) {
    bezier_patch_cache_tess_positions(c, arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3));
    ret(c);
}

fn a_bezier_patch_cache_tess_positions_alt(c: &mut Cpu) {
    bezier_patch_cache_tess_positions_alt(c, arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3));
    ret(c);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0038_ac20,
        a_irradiance_get_entry_by_name,
        "Irradiance_GetEntryByName",
    ),
    (
        0x0037_4180,
        a_bezier_patch_cache_tess_positions,
        "BezierPatchCache_TessPositions",
    ),
    (
        0x0037_4518,
        a_bezier_patch_cache_tess_positions_alt,
        "BezierPatchCache_TessPositionsAlt",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};

    /// This module's gate word and magic (`target/gate/native/n25/gates.tsv` row `particle_7`).
    const GATE: u32 = DATA + 0x3900;
    const MAGIC: u32 = 0x5e25_0021;

    /// Private fixture range `DATA + 0xf0_0000 .. DATA + 0xf4_0000`.
    const F: u32 = DATA + 0xf0_0000;
    const RESULT: u32 = F;
    const CFG: u32 = F + 0x10;
    const JOURNAL: u32 = F + 0x100;
    const SET: u32 = F + 0x200;
    const NAME: u32 = F + 0x280;
    const CACHE: u32 = F + 0x400;
    const PATCH: u32 = F + 0x1000;
    const VALUE: u32 = F + 0x2000;
    const DERIV: u32 = F + 0x3000;
    const OUT: u32 = F + 0x8000;

    // CFG words of the Irradiance_GetEntryByName fixture.
    const CFG_FIND_ANS: u32 = CFG;
    const CFG_GET_ANS: u32 = CFG + 8;
    const CFG_FIND_UNWIND: u32 = CFG + 0x10;
    const CFG_GET_UNWIND: u32 = CFG + 0x14;
    const UNWOUND_PC: u32 = 0x00de_ad00;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    fn full64(r: &mut Rng) -> u64 {
        ((r.next_u32() as u64) << 32) | r.next_u32() as u64
    }

    fn high_word(r: &mut Rng, seed: u32) -> u64 {
        match seed % 4 {
            0 => 0,
            1 => 0xdead_beef_0000_0000,
            2 => 0xffff_ffff_0000_0000,
            _ => (r.next_u32() as u64) << 32,
        }
    }

    fn pick_answer(r: &mut Rng, seed: u32) -> u64 {
        match seed % 4 {
            0 => 0,
            1 => 0xdead_beef_1234_5678,
            2 => 0x8000_0000_0000_0001,
            _ => full64(r),
        }
    }

    // --- Irradiance_GetEntryByName. -----------------------------------------------------------
    // Branches: FindIndex and GetEntry normal return with full 64-bit values; FindIndex unwind
    // (no GetEntry call); GetEntry unwind; noncanonical high words on both arguments and the
    // forwarded index; the two fake journals record the full 64-bit supplied arguments.

    fn fake_find_index(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_find_index),
                ssx3_ee::s12::f_0038ac50__generated,
            );
        }
        let s = c.g[A0][0];
        let name = c.g[A1][0];
        put64(c, JOURNAL, s);
        put64(c, JOURNAL + 8, name);
        let key = c.bus.read64(CFG_FIND_ANS);
        c.g[V0][0] = key ^ s.rotate_left(17) ^ name.rotate_left(41);
        c.pc = if c.bus.read32(CFG_FIND_UNWIND) != 0 {
            UNWOUND_PC
        } else {
            c.g[RA][0] as u32
        };
    }

    fn fake_get_entry(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_get_entry),
                ssx3_ee::s12::f_0038abf8__generated,
            );
        }
        let s = c.g[A0][0];
        let index = c.g[A1][0];
        put64(c, JOURNAL + 0x10, s);
        put64(c, JOURNAL + 0x18, index);
        let key = c.bus.read64(CFG_GET_ANS);
        c.g[V0][0] = key ^ s.rotate_right(11) ^ index.rotate_left(29);
        c.pc = if c.bus.read32(CFG_GET_UNWIND) != 0 {
            UNWOUND_PC
        } else {
            c.g[RA][0] as u32
        };
    }

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s12::OVERRIDE_0038AC50),
                fake_find_index,
                prev_cell(fake_find_index),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s12::OVERRIDE_0038ABF8),
                fake_get_entry,
                prev_cell(fake_get_entry),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    fn old_get_entry_by_name(c: &mut Cpu) {
        ssx3_ee::s12::f_0038ac20__generated(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn new_get_entry_by_name(c: &mut Cpu) {
        a_irradiance_get_entry_by_name(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    #[test]
    fn irradiance_get_entry_by_name_boundary() {
        fakes::boundary(
            old_get_entry_by_name,
            new_get_entry_by_name,
            48,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x0038_ac20, 0);
                c.pc = 0x0038_ac20;
                put64(c, RESULT, 0);
                for i in 0..(0x40 / 4) {
                    put32(c, JOURNAL + 4 * i, 0);
                }
                put64(c, CFG_FIND_ANS, pick_answer(&mut r, seed));
                put64(c, CFG_GET_ANS, pick_answer(&mut r, seed / 2));
                put32(c, CFG_FIND_UNWIND, (seed % 8 == 0) as u32);
                put32(c, CFG_GET_UNWIND, (seed % 8 == 1) as u32);
                c.g[A0][0] = high_word(&mut r, seed) | SET as u64;
                c.g[A1][0] = high_word(&mut r, seed / 3) | NAME as u64;
                arm(c);
            },
        );
    }

    // --- Bezier patch tessellators. -----------------------------------------------------------

    fn tess_fixture(c: &mut Cpu, r: &mut Rng, seed: u32) {
        let n = match (seed / 4) % 6 {
            0 => 0u32,
            1 => 0xffff_fffe,
            2 => 1,
            3 => 2,
            4 => 3,
            _ => 4,
        };
        let lod = (r.next_u32() % 3) as u32;
        fill(c, r, CACHE, 0x340 / 4);
        for l in 0..3u32 {
            put32(c, CACHE + 0x190 + 4 * l, VALUE + 0x100 * l);
            put32(c, CACHE + 0x310 + 4 * l, DERIV + 0x100 * l);
            put32(c, CACHE + 0x19c + 4 * l, n);
        }
        for i in 0..(0x300 / 4) as u32 {
            let v = if i % 17 == 0 {
                r.edge_f32()
            } else {
                r.f32(2.0)
            };
            put32(c, VALUE + 4 * i, v);
            let v = if i % 19 == 0 {
                r.edge_f32()
            } else {
                r.f32(2.0)
            };
            put32(c, DERIV + 4 * i, v);
        }
        fill(c, r, PATCH, 0x200 / 4);
        if seed % 8 == 0 {
            for i in 0..64u32 {
                put32(c, PATCH + 0x40 + 4 * i, 0);
            }
        } else {
            for i in 0..64u32 {
                let v = if i % 7 == 0 {
                    r.edge_f32()
                } else {
                    r.f32(50.0)
                };
                put32(c, PATCH + 0x40 + 4 * i, v);
            }
        }
        fill(c, r, OUT, 0x200 / 4);
        c.g[A0][0] = high_word(r, seed) | CACHE as u64;
        c.g[A1][0] = high_word(r, seed / 2) | PATCH as u64;
        c.g[A2][0] = high_word(r, seed / 3) | OUT as u64;
        c.g[A3][0] = high_word(r, seed / 4) | lod as u64;
    }

    /// `BezierPatchCache_TessPositions` boundary. The 96 seeds cover: `n = 0` and negative
    /// (skip loops), positive `n = 1..4` (row and point loops), zero and nonzero control points,
    /// edge floats in the basis tables, all three LOD slots, and nonzero high halves of the
    /// arguments. The event back-edge checks are not reached at 60 Hz (cycles stay far below the
    /// budget's `next_event`).
    #[test]
    fn bezier_patch_cache_tess_positions_boundary() {
        fakes::boundary_mapped(
            ssx3_ee::s12::f_00374180__generated,
            a_bezier_patch_cache_tess_positions,
            96,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x0037_4180, 0);
                c.pc = 0x0037_4180;
                tess_fixture(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// `BezierPatchCache_TessPositionsAlt` boundary. The 96 seeds cover the same `n` and LOD
    /// classes; all-zero control points take the zero-length cross-product branch of the
    /// normalisation while nonzero control points take the normalised branch. The pass 1 and
    /// pass 2 row/point event back edges are not reached at 60 Hz.
    #[test]
    fn bezier_patch_cache_tess_positions_alt_boundary() {
        fakes::boundary_mapped(
            ssx3_ee::s12::f_00374518__generated,
            a_bezier_patch_cache_tess_positions_alt,
            96,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x0037_4518, 0);
                c.pc = 0x0037_4518;
                tess_fixture(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }
}
