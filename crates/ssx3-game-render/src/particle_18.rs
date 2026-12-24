//! `particle_18` (renderer), native (`docs/plans/single-loop.md`, cluster n25, list
//! `list-n25-render-particle-18`): `PS2GraphicsMan_ClipLineSegment`.
//!
//! The graphics manager keeps its clip box at `+0x6b70` (min xyzw) and `+0x6b80` (max xyzw);
//! the two projected points are 0x10-byte records, the two vertices are 0x30-byte records
//! (u/v at +0..+7, four colour words at +0x10..+0x1f) and the two outcodes are ints. The
//! stages run near (0x20), far (0x10), bottom (0x8), top (0x4), left (0x2), right (0x1);
//! the first four reject when the two outcodes share a bit, and re-derive the moved end's
//! outcodes as the old body does. The `x_min` stage does not refresh the union code, so
//! `x_max` still tests the union left by the previous rejecting stage (and reads the current
//! `codes[0]` when choosing the moved end), exactly like the generated body.
//!
//! Floats: scalar FPU arithmetic (`sub.s`, `mul.s`, `div.s`, `add.s`, `cvt.*.s`) runs on
//! [`FpuF32`] in the old operation order, including the compiler's unsigned-word to float
//! sequence (halve, keep the low bit, convert as signed, double). `cvt.w.s` truncation uses
//! the PS2 helper. Inputs are read and outputs stored at their original points so aliases
//! observe the same writes. No calls; kernel services: none. Not reproduced on purpose:
//! cycle charges, FPU/GPR scratch leftovers and stack frames (the function has none).

use crate::abi::{arg, set_ret};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::RA;
use ssx3_ee_rt::funcs::GuestFn;

/// `cPS2GraphicsMan` clip-box fields (`min` xyzw at `+0x6b70`, `max` xyzw at `+0x6b80`).
const GM_CLIP_MIN_X: u32 = 0x6b70;
const GM_CLIP_MIN_Y: u32 = 0x6b74;
const GM_CLIP_MIN_Z: u32 = 0x6b78;
const GM_CLIP_MIN_W: u32 = 0x6b7c;
const GM_CLIP_MAX_X: u32 = 0x6b80;
const GM_CLIP_MAX_Y: u32 = 0x6b84;
const GM_CLIP_MAX_Z: u32 = 0x6b88;
const GM_CLIP_MAX_W: u32 = 0x6b8c;

/// Projected point record (`sClipPt_3A10`): x, y, z, w.
const POINT_STRIDE: u32 = 0x10;
const POINT_X: u32 = 0x0;
const POINT_Y: u32 = 0x4;
const POINT_Z: u32 = 0x8;
const POINT_W: u32 = 0xc;

/// Vertex record (`sClipVtx_3A10`): u/v floats at +0/+4, colours at +0x10..+0x1c.
const VERT_STRIDE: u32 = 0x30;
const VERT_U: u32 = 0x0;
const VERT_V: u32 = 0x4;
const VERT_COL: u32 = 0x10;

/// Outcode bits.
const OUT_NEAR: u32 = 0x20;
const OUT_FAR: u32 = 0x10;
const OUT_Y_MIN: u32 = 0x8;
const OUT_Y_MAX: u32 = 0x4;
const OUT_X_MIN: u32 = 0x2;
const OUT_X_MAX: u32 = 0x1;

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

/// The old unsigned-word-to-float sequence: if bit 31 is set, convert `(w >> 1) | (w & 1)`
/// as a signed integer and double it; otherwise convert `w` as a signed integer.
fn word_to_fpu(w: u32) -> FpuF32 {
    if w & 0x8000_0000 != 0 {
        let half = ((w >> 1) | (w & 1)) as i32;
        let f = FpuF32::from_i32(half);
        f + f
    } else {
        FpuF32::from_i32(w as i32)
    }
}

/// Interpolate one colour word of the moved vertex: `(int)((float)col0 +
/// factor * (float)(col1 - col0))`, with both unsigned conversions using the old
/// halve-and-double sequence and `cvt.w.s` truncation.
fn interp_colour(c: &mut Cpu, verts: u32, offset: u32, factor: FpuF32) -> u32 {
    let col0 = rd32(c, verts.wrapping_add(VERT_COL).wrapping_add(offset));
    let f0 = word_to_fpu(col0);
    let col1 = rd32(
        c,
        verts
            .wrapping_add(VERT_STRIDE)
            .wrapping_add(VERT_COL)
            .wrapping_add(offset),
    );
    let diff = col1.wrapping_sub(col0);
    let fdiff = word_to_fpu(diff);
    let scaled = factor * fdiff;
    let sum = f0 + scaled;
    sum.to_i32() as u32
}

/// Interpolate u, v and the four colour words into `dest` (`verts[k]`), storing each
/// value before the next channel is read as in the old body.
fn interp_vertex(c: &mut Cpu, verts: u32, dest: u32, factor: FpuF32) {
    let u0 = rdf(c, verts.wrapping_add(VERT_U));
    let u1 = rdf(c, verts.wrapping_add(VERT_STRIDE + VERT_U));
    let u = u0 + factor * (u1 - u0);
    wrf(c, dest.wrapping_add(VERT_U), u);

    let v0 = rdf(c, verts.wrapping_add(VERT_V));
    let v1 = rdf(c, verts.wrapping_add(VERT_STRIDE + VERT_V));
    let v = v0 + factor * (v1 - v0);
    wrf(c, dest.wrapping_add(VERT_V), v);

    for ch in 0..4u32 {
        let offset = 4 * ch;
        let value = interp_colour(c, verts, offset, factor);
        wr32(c, dest.wrapping_add(VERT_COL + offset), value);
    }
}

/// Re-derive all four bounds bits of `codes[k]` from the point just written.
fn recompute_full_outcode(c: &mut Cpu, this: u32, dst_point: u32, codes_k: u32) {
    let mut x = rdf(c, dst_point.wrapping_add(POINT_X));
    let xmin = rdf(c, this.wrapping_add(GM_CLIP_MIN_X));
    if x.lt(xmin) {
        wr32(c, codes_k, 2);
        x = rdf(c, dst_point.wrapping_add(POINT_X));
    }
    let xmax = rdf(c, this.wrapping_add(GM_CLIP_MAX_X));
    if xmax.lt(x) {
        let cur = rd32(c, codes_k);
        wr32(c, codes_k, cur | 1);
    }

    let y = rdf(c, dst_point.wrapping_add(POINT_Y));
    let ymin = rdf(c, this.wrapping_add(GM_CLIP_MIN_Y));
    if y.lt(ymin) {
        let cur = rd32(c, codes_k);
        wr32(c, codes_k, cur | 8);
    }
    let y = rdf(c, dst_point.wrapping_add(POINT_Y));
    let ymax = rdf(c, this.wrapping_add(GM_CLIP_MAX_Y));
    if ymax.lt(y) {
        let cur = rd32(c, codes_k);
        wr32(c, codes_k, cur | 4);
    }
}

/// Re-derive only the x bounds bits of `codes[k]` (the y-plane stages do this).
fn recompute_x_outcode(c: &mut Cpu, this: u32, dst_point: u32, codes_k: u32) {
    let mut x = rdf(c, dst_point.wrapping_add(POINT_X));
    let xmin = rdf(c, this.wrapping_add(GM_CLIP_MIN_X));
    if x.lt(xmin) {
        wr32(c, codes_k, 2);
        x = rdf(c, dst_point.wrapping_add(POINT_X));
    }
    let xmax = rdf(c, this.wrapping_add(GM_CLIP_MAX_X));
    if xmax.lt(x) {
        let cur = rd32(c, codes_k);
        wr32(c, codes_k, cur | 1);
    }
}

/// Near/far plane stage (`bit = 0x20`/`0x10`, plane/z/w fields of the box). Returns true
/// when the recomputed outcodes share a bit.
fn clip_w_plane(
    c: &mut Cpu,
    this: u32,
    verts: u32,
    points: u32,
    codes: u32,
    plane_off: u32,
    z_off: u32,
    bit: u32,
) -> bool {
    let codes0 = rd32(c, codes);
    let k = ((codes0 & bit) == 0) as u32;

    let w0 = rdf(c, points.wrapping_add(POINT_W));
    let plane = rdf(c, this.wrapping_add(plane_off));
    let w1 = rdf(c, points.wrapping_add(POINT_STRIDE + POINT_W));
    let numerator = w0 - plane;
    let denominator = w0 - w1;
    let x0 = rdf(c, points.wrapping_add(POINT_X));
    let x1 = rdf(c, points.wrapping_add(POINT_STRIDE + POINT_X));
    let y1 = rdf(c, points.wrapping_add(POINT_STRIDE + POINT_Y));
    let y0 = rdf(c, points.wrapping_add(POINT_Y));
    let t = numerator.div(denominator);
    let dx = x0 - x1;
    let dy = y0 - y1;

    let dst_point = points.wrapping_add(k * POINT_STRIDE);
    let dst_vert = verts.wrapping_add(k * VERT_STRIDE);
    let tdx = t * dx;
    let tdy = t * dy;
    let tw1 = t * w1;
    let new_x = x0 - tdx;
    let tt = tw1.div(plane);

    wrf(c, dst_point.wrapping_add(POINT_X), new_x);
    let y0_now = rdf(c, points.wrapping_add(POINT_Y));
    let new_y = y0_now - tdy;
    wrf(c, dst_point.wrapping_add(POINT_Y), new_y);
    let z_bound = rdf(c, this.wrapping_add(z_off));
    wrf(c, dst_point.wrapping_add(POINT_Z), z_bound);
    let w_bound = rdf(c, this.wrapping_add(plane_off));
    wrf(c, dst_point.wrapping_add(POINT_W), w_bound);

    interp_vertex(c, verts, dst_vert, tt);
    let codes_k = codes.wrapping_add(k * 4);
    wr32(c, codes_k, 0);
    recompute_full_outcode(c, this, dst_point, codes_k);
    (rd32(c, codes) & rd32(c, codes.wrapping_add(4))) != 0
}

/// Bottom/top plane stage (`bit = 8`/`4`, `plane_off = ymin/ymax`). Returns true when the
/// recomputed x outcodes share a bit.
fn clip_y_plane(
    c: &mut Cpu,
    this: u32,
    verts: u32,
    points: u32,
    codes: u32,
    plane_off: u32,
    bit: u32,
) -> bool {
    let codes0 = rd32(c, codes);
    let k = ((codes0 & bit) == 0) as u32;

    let y0 = rdf(c, points.wrapping_add(POINT_Y));
    let plane = rdf(c, this.wrapping_add(plane_off));
    let y1 = rdf(c, points.wrapping_add(POINT_STRIDE + POINT_Y));
    let numerator = y0 - plane;
    let denominator = y0 - y1;
    let x0 = rdf(c, points.wrapping_add(POINT_X));
    let x1 = rdf(c, points.wrapping_add(POINT_STRIDE + POINT_X));
    let dx = x0 - x1;
    let z0 = rdf(c, points.wrapping_add(POINT_Z));
    let t = numerator.div(denominator);
    let z1 = rdf(c, points.wrapping_add(POINT_STRIDE + POINT_Z));
    let w1 = rdf(c, points.wrapping_add(POINT_STRIDE + POINT_W));
    let w0 = rdf(c, points.wrapping_add(POINT_W));
    let dz = z0 - z1;
    let dw = w0 - w1;

    let dst_point = points.wrapping_add(k * POINT_STRIDE);
    let dst_vert = verts.wrapping_add(k * VERT_STRIDE);
    let tdx = t * dx;
    let tdz = t * dz;
    let tdw = t * dw;
    let new_x = x0 - tdx;

    wrf(c, dst_point.wrapping_add(POINT_X), new_x);
    let plane_now = rdf(c, this.wrapping_add(plane_off));
    wrf(c, dst_point.wrapping_add(POINT_Y), plane_now);
    let z0_now = rdf(c, points.wrapping_add(POINT_Z));
    let new_z = z0_now - tdz;
    wrf(c, dst_point.wrapping_add(POINT_Z), new_z);
    let w0_now = rdf(c, points.wrapping_add(POINT_W));
    let new_w = w0_now - tdw;
    wrf(c, dst_point.wrapping_add(POINT_W), new_w);

    interp_vertex(c, verts, dst_vert, t);
    let codes_k = codes.wrapping_add(k * 4);
    wr32(c, codes_k, 0);
    recompute_x_outcode(c, this, dst_point, codes_k);
    (rd32(c, codes) & rd32(c, codes.wrapping_add(4))) != 0
}

/// Left/right plane stage (`bit = 2`/`1`, `plane_off = xmin/xmax`). Clears the moved end's
/// outcode and does not reject or refresh the union code.
fn clip_x_plane(
    c: &mut Cpu,
    this: u32,
    verts: u32,
    points: u32,
    codes: u32,
    plane_off: u32,
    bit: u32,
) {
    let codes0 = rd32(c, codes);
    let k = ((codes0 & bit) == 0) as u32;

    let x0 = rdf(c, points.wrapping_add(POINT_X));
    let plane = rdf(c, this.wrapping_add(plane_off));
    let x1 = rdf(c, points.wrapping_add(POINT_STRIDE + POINT_X));
    let numerator = x0 - plane;
    let denominator = x0 - x1;
    let y0 = rdf(c, points.wrapping_add(POINT_Y));
    let y1 = rdf(c, points.wrapping_add(POINT_STRIDE + POINT_Y));
    let z0 = rdf(c, points.wrapping_add(POINT_Z));
    let t = numerator.div(denominator);
    let dy = y0 - y1;
    let z1 = rdf(c, points.wrapping_add(POINT_STRIDE + POINT_Z));
    let w0 = rdf(c, points.wrapping_add(POINT_W));
    let w1 = rdf(c, points.wrapping_add(POINT_STRIDE + POINT_W));
    let dz = z0 - z1;
    let dw = w0 - w1;

    let dst_point = points.wrapping_add(k * POINT_STRIDE);
    let dst_vert = verts.wrapping_add(k * VERT_STRIDE);
    wrf(c, dst_point.wrapping_add(POINT_X), plane);
    let tdy = t * dy;
    let y0_now = rdf(c, points.wrapping_add(POINT_Y));
    let tdz = t * dz;
    let new_y = y0_now - tdy;
    let tdw = t * dw;
    wrf(c, dst_point.wrapping_add(POINT_Y), new_y);
    let z0_now = rdf(c, points.wrapping_add(POINT_Z));
    let new_z = z0_now - tdz;
    wrf(c, dst_point.wrapping_add(POINT_Z), new_z);
    let w0_now = rdf(c, points.wrapping_add(POINT_W));
    let new_w = w0_now - tdw;
    wrf(c, dst_point.wrapping_add(POINT_W), new_w);

    interp_vertex(c, verts, dst_vert, t);
    wr32(c, codes.wrapping_add(k * 4), 0);
}

/// `bool PS2GraphicsMan_ClipLineSegment(PS2GraphicsMan* self, Vtx* verts, Pt* points,
/// int* codes)` (0x383a10): clip a projected segment to the guard box, returning 0 when
/// both ends end up outside the same plane and 1 otherwise.
pub fn ps2_graphics_man_clip_line_segment(
    c: &mut Cpu,
    this: u32,
    verts: u32,
    points: u32,
    codes: u32,
) -> u32 {
    let mut union = rd32(c, codes) | rd32(c, codes.wrapping_add(4));

    if union & OUT_NEAR != 0 {
        if clip_w_plane(
            c,
            this,
            verts,
            points,
            codes,
            GM_CLIP_MIN_W,
            GM_CLIP_MIN_Z,
            OUT_NEAR,
        ) {
            return 0;
        }
        union = rd32(c, codes) | rd32(c, codes.wrapping_add(4));
    }
    if union & OUT_FAR != 0 {
        if clip_w_plane(
            c,
            this,
            verts,
            points,
            codes,
            GM_CLIP_MAX_W,
            GM_CLIP_MAX_Z,
            OUT_FAR,
        ) {
            return 0;
        }
        union = rd32(c, codes) | rd32(c, codes.wrapping_add(4));
    }
    if union & OUT_Y_MIN != 0 {
        if clip_y_plane(c, this, verts, points, codes, GM_CLIP_MIN_Y, OUT_Y_MIN) {
            return 0;
        }
        union = rd32(c, codes) | rd32(c, codes.wrapping_add(4));
    }
    if union & OUT_Y_MAX != 0 {
        if clip_y_plane(c, this, verts, points, codes, GM_CLIP_MAX_Y, OUT_Y_MAX) {
            return 0;
        }
        union = rd32(c, codes) | rd32(c, codes.wrapping_add(4));
    }
    // The old body does not refresh `union` after the left stage, so the right stage
    // tests the union left by the last rejecting stage.
    if union & OUT_X_MIN != 0 {
        clip_x_plane(c, this, verts, points, codes, GM_CLIP_MIN_X, OUT_X_MIN);
    }
    if union & OUT_X_MAX != 0 {
        clip_x_plane(c, this, verts, points, codes, GM_CLIP_MAX_X, OUT_X_MAX);
    }
    1
}

fn a_ps2_graphics_man_clip_line_segment(c: &mut Cpu) {
    let v = ps2_graphics_man_clip_line_segment(c, arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3));
    set_ret(c, v);
    c.pc = c.g[RA][0] as u32;
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[(
    0x0038_3a10,
    a_ps2_graphics_man_clip_line_segment,
    "PS2GraphicsMan_ClipLineSegment",
)];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes;
    use crate::difftest::{DATA, Rng, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::*;
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n25/gates.tsv` row `particle_18`).
    const GATE: u32 = DATA + 0x39b0;
    const MAGIC: u32 = 0x5e25_002c;
    /// This module's private fixture block, inside `DATA + 0x11c_0000 .. DATA + 0x120_0000`.
    const FIX: u32 = DATA + 0x11c_0000;
    const RESULT: u32 = FIX;
    const GM: u32 = FIX + 0x1000;
    const VERT: u32 = FIX + 0x1_0000;
    const PTS: u32 = FIX + 0x1_1000;
    const CODES: u32 = FIX + 0x1_2000;

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let mut r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write64(RESULT, 0);
        c.bus.write32(GATE, 0);
        fill(c, &mut r, FIX + 0x10, 0x10);
        fill(c, &mut r, GM + 0x6b60, 0x20);
        fill(c, &mut r, VERT, 0x40);
        fill(c, &mut r, PTS, 0x20);
        fill(c, &mut r, CODES, 0x20);
        r
    }

    fn put_point(c: &mut Cpu, base: u32, k: u32, p: [f32; 4]) {
        let at = base.wrapping_add(k * POINT_STRIDE);
        for (i, v) in p.into_iter().enumerate() {
            c.bus.write32(at.wrapping_add(4 * i as u32), v.to_bits());
        }
    }

    /// Vertex u/v are random/edge floats; the colour channels are given four fixed sign
    /// patterns covering both branches of the unsigned-word conversion for col0 and for
    /// `col1 - col0` in every run.
    fn put_vertex(c: &mut Cpu, r: &mut Rng, base: u32, k: u32) {
        let at = base.wrapping_add(k * VERT_STRIDE);
        c.bus.write32(at.wrapping_add(VERT_U), r.edge_f32());
        c.bus.write32(at.wrapping_add(VERT_V), r.edge_f32());
        for ch in 0..4u32 {
            let lo = r.next_u32() & 0x0fff;
            let (col0, col1) = match ch {
                0 => (0x0000_1000 | lo, 0x0000_4000 | lo),
                1 => (0x0000_1000 | lo, 0xffff_0000 | lo),
                2 => (0xffff_0000 | lo, 0x0000_1000 | lo),
                _ => (0xffff_0000 | lo, 0x8000_0000 | lo),
            };
            c.bus.write32(
                at.wrapping_add(VERT_COL + 4 * ch),
                if k == 0 { col0 } else { col1 },
            );
        }
    }

    fn setup_clip(c: &mut Cpu, seed: u32) -> Rng {
        let mut r = prepare(c, seed, 0x0038_3a10);
        let min = [-1.0f32, -1.0, 0.0, 0.5];
        let max = [1.0f32, 1.0, 1.0, 100.0];
        for i in 0..4u32 {
            c.bus
                .write32(GM + GM_CLIP_MIN_X + 4 * i, min[i as usize].to_bits());
            c.bus
                .write32(GM + GM_CLIP_MAX_X + 4 * i, max[i as usize].to_bits());
        }

        let class = seed % 24;
        let (p0, p1, oc0, oc1): ([f32; 4], [f32; 4], u32, u32) = match class {
            // No outcode bits: every stage guard takes its false branch.
            0 => ([0.0, 0.0, 0.5, 10.0], [0.5, 0.5, 0.6, 20.0], 0, 0),
            // Near active: k=0 / k=1, moved end inside (all recomputed bits clear).
            1 => ([0.0, 0.0, 0.2, 0.25], [0.4, 0.4, 0.4, 1.25], 0x20, 0),
            2 => ([0.4, 0.4, 0.4, 1.25], [0.0, 0.0, 0.2, 0.25], 0, 0x20),
            // Near reject via right / top / bottom / left shared bit.
            3 => ([2.0, 0.0, 0.2, 0.25], [2.0, 0.4, 0.4, 1.25], 0x20, 0x01),
            4 => ([0.0, 2.0, 0.4, 1.25], [0.4, 2.0, 0.2, 0.25], 0x04, 0x20),
            5 => ([0.0, -2.0, 0.2, 0.25], [0.4, -2.0, 0.4, 1.25], 0x20, 0x08),
            6 => ([-2.0, 0.0, 0.2, 0.25], [-2.0, 0.4, 0.4, 1.25], 0x20, 0x02),
            // Far active inside, k=0 / k=1.
            7 => ([0.0, 0.0, 0.5, 200.0], [0.3, 0.3, 0.6, 50.0], 0x10, 0),
            8 => ([0.3, 0.3, 0.6, 50.0], [0.0, 0.0, 0.5, 200.0], 0, 0x10),
            // Far reject via right / bottom / left / top.
            9 => ([2.0, 0.0, 0.5, 200.0], [2.0, 0.3, 0.6, 50.0], 0x10, 0x01),
            10 => ([0.0, -2.0, 0.6, 50.0], [0.3, -2.0, 0.5, 200.0], 0x08, 0x10),
            21 => ([-2.0, 0.0, 0.5, 200.0], [-2.0, 0.3, 0.6, 50.0], 0x10, 0x02),
            22 => ([0.0, 2.0, 0.6, 50.0], [0.3, 2.0, 0.5, 200.0], 0x04, 0x10),
            // Bottom active: k=0 inside, k=1 right bit, k=0 left reject.
            11 => ([0.0, -2.0, 0.2, 10.0], [0.4, 0.0, 0.4, 20.0], 0x08, 0),
            12 => ([2.0, 0.0, 0.2, 10.0], [1.5, -2.0, 0.4, 20.0], 0, 0x08),
            13 => ([-2.0, -2.0, 0.2, 10.0], [-2.0, 0.0, 0.4, 20.0], 0x08, 0x02),
            // Top active: k=0 left reject, k=1 right bit.
            14 => ([-2.0, 3.0, 0.2, 10.0], [-2.0, 0.0, 0.4, 20.0], 0x04, 0x02),
            15 => ([2.0, 0.0, 0.2, 10.0], [1.5, 3.0, 0.4, 20.0], 0, 0x04),
            // Left active k=0 / k=1; right active k=0 / k=1.
            16 => ([-2.0, 0.0, 0.2, 10.0], [0.0, 0.4, 0.4, 20.0], 0x02, 0),
            17 => ([0.0, 0.4, 0.4, 20.0], [-2.0, 0.0, 0.2, 10.0], 0, 0x02),
            18 => ([2.0, 0.2, 0.2, 10.0], [0.0, 0.4, 0.4, 20.0], 0x01, 0),
            19 => ([0.0, 0.4, 0.4, 20.0], [2.0, 0.2, 0.2, 10.0], 0, 0x01),
            // Both x stages active: left clears codes[0]; right still runs from the
            // stale union and chooses k from the cleared codes[0].
            20 => ([-2.0, 0.0, 0.2, 10.0], [2.0, 0.4, 0.4, 20.0], 0x03, 0),
            // Random fuzz: points across the box and random outcodes.
            _ => {
                let x0 = f32::from_bits(r.f32(3.0));
                let y0 = f32::from_bits(r.f32(3.0));
                let z0 = f32::from_bits(r.f32(2.0));
                let x1 = f32::from_bits(r.f32(3.0));
                let y1 = f32::from_bits(r.f32(3.0));
                let z1 = f32::from_bits(r.f32(2.0));
                let w_base = [0.1f32, 0.4, 5.0, 50.0, 120.0, 200.0, 0.3, 0.7];
                let w0 = w_base[(r.next_u32() % 8) as usize] + f32::from_bits(r.f32(0.2)).abs();
                let w1 = w_base[(r.next_u32() % 8) as usize] + f32::from_bits(r.f32(0.2)).abs();
                (
                    [x0, y0, z0, w0],
                    [x1, y1, z1, w1],
                    r.next_u32() & 0x3f,
                    r.next_u32() & 0x3f,
                )
            }
        };

        put_point(c, PTS, 0, p0);
        put_point(c, PTS, 1, p1);
        put_vertex(c, &mut r, VERT, 0);
        put_vertex(c, &mut r, VERT, 1);
        c.bus.write32(CODES, oc0);
        c.bus.write32(CODES + 4, oc1);

        c.g[A0][0] = ((r.next_u32() as u64) << 32) | GM as u64;
        c.g[A1][0] = ((r.next_u32() as u64) << 32) | VERT as u64;
        c.g[A2][0] = ((r.next_u32() as u64) << 32) | PTS as u64;
        c.g[A3][0] = ((r.next_u32() as u64) << 32) | CODES as u64;
        r
    }

    fn old_clip(c: &mut Cpu) {
        ssx3_ee::s12::f_00383a10__generated(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    fn new_clip(c: &mut Cpu) {
        a_ps2_graphics_man_clip_line_segment(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    /// `PS2GraphicsMan_ClipLineSegment`: classes 0..23 cover every stage guard (taken and
    /// skipped), every stage's active branch with k=0 and k=1, reject after near/far via
    /// every recomputed shared bit (left/right/bottom/top) and after bottom/top via the left
    /// bit (their right-bit set branch is in classes 12/15), the accept path, all four bounds
    /// recomputations (xmin/xmax/ymin/ymax) in the near/far stages and xmin/xmax in the y
    /// stages, the stale union after the left stage, and all four unsigned-word conversion
    /// branches through the four colour channels. Class 23 fuzzes random points/outcodes.
    /// No branch of the function is unreachable.
    #[test]
    fn ps2_graphics_man_clip_line_segment_boundary() {
        fakes::boundary_mapped(
            old_clip,
            new_clip,
            600,
            &|c, seed| {
                setup_clip(c, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }
}
