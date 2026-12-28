//! `particle_6` (renderer), native (`docs/plans/single-loop.md`, cluster n25, list
//! `list-n25-render-particle-6`): the vector add, the irradiance accumulation/scaling and light
//! vector helpers, and the bilinear texture sampler `PS2GraphicsMan_v58`.
//!
//! The vectors, irradiance tables and light records stay in guest RAM at their original layouts,
//! reached through the named offsets below. All seven functions are leaves (no guest calls):
//! floats run on [`FpuF32`] in the old `add.s`/`sub.s`/`mul.s`/`div.s`/`sqrt.s`/`cvt` order and the
//! VU0 `vmulx`/`vadd` steps of the irradiance scale and texture blend run lane by lane on
//! [`VuF32`]. The bilinear sampler keeps the texture format swizzles (32-bit, PSMT8 and PSMT4
//! with the CSM1 CLUT bit swap), the coordinate clamps, the empty-slot white result and the
//! reversed-lane scaled output of the old body.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames/saved registers and their
//! scratch buffers, GPR/FPU/VU0 register leftovers, stale argument lanes for callees that ignore
//! them, and event back-edge delivery timing (native code charges no cycles; the 60 Hz boundary
//! fixtures never make an event due, though the old loop heads are kept). Kernel services: none.

use crate::abi::{arg, arg64, farg, ret, set_ret};
use crate::events::{deliver_event_here, event_due};
use crate::irradiance_samples::Sample;
use crate::ps2f::{FpuF32, Vec4, VuF32};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::{GP, V0};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;

// --- Guest layouts and constants. --------------------------------------------------------------

/// Vec4 fields (`x`, `y`, `z`, `w`) and the ten-vector irradiance tables' stride/count.
const VEC_X: u32 = 0x00;
const VEC_Y: u32 = 0x04;
const VEC_Z: u32 = 0x08;
const VEC_W: u32 = 0x0c;
const VEC4_STRIDE: u32 = 0x10;
const VEC_COUNT: u32 = 10;

/// The light record fields read by the spot and point light helpers.
const LIGHT_MAX_DISTANCE: u32 = 0x1c;
const LIGHT_DIRECTION: u32 = 0x2c;
const LIGHT_POSITION: u32 = 0x38;

/// `PS2GraphicsMan` texture table pointer and the texture record fields.
const TEX_MANAGER_TABLE: u32 = 0x18f4;
const TEX_PSM: u32 = 0x0c;
const TEX_PIXELS: u32 = 0x1c;
const TEX_CLUT: u32 = 0x20;
const TEX0: u32 = 0x38;
/// The `gp`-relative colour scale used by the sampler blend (`gp - 0x2730`).
const GP_SAMPLE_SCALE: u32 = 0x2730;

/// Pixel storage modes handled by the sampler.
const PSM_32: u32 = 0x00;
const PSM_PSMT8: u32 = 0x0a;
const PSM_PSMT4: u32 = 0x0c;

/// Event back-edge heads of the old loops.
const ADD_SCALED_LOOP: u32 = 0x0038_95b8;
const ADD_SCALED_W_LOOP: u32 = 0x0038_9630;
const SCALE_FIRST_LOOP: u32 = 0x0038_97b0;
const SCALE_SECOND_LOOP: u32 = 0x0038_97e8;
const V58_SPIN_LOOP: u32 = 0x0038_8cb0;
const V58_TEXELS_LOOP: u32 = 0x0038_8cd8;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd_f(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(c.bus.read32(a))
}

#[inline]
fn wr_f(c: &mut Cpu, a: u32, v: FpuF32) {
    c.bus.write32(a, v.0);
}

/// A guest `Vec3` (`x`, `y`, `z` at 0, 4, 8), read in that order.
fn rd_vec3(c: &mut Cpu, a: u32) -> [FpuF32; 3] {
    [
        rd_f(c, a),
        rd_f(c, a.wrapping_add(VEC_Y)),
        rd_f(c, a.wrapping_add(VEC_Z)),
    ]
}

#[inline]
fn sra(x: u32, n: u32) -> u32 {
    (x as i32 >> n) as u32
}

// --- Vec3_AddTo (0x00389558). ------------------------------------------------------------------

/// `void Vec3_AddTo(Vec3* dst, const Vec3* src)` (0x00389558): `dst += src` component by
/// component in the original load/store order (so overlapping vectors behave identically).
pub fn vec3_add_to(c: &mut Cpu, dst: u32, src: u32) {
    let s0 = rd_f(c, src);
    let d0 = rd_f(c, dst);
    let d1 = rd_f(c, dst.wrapping_add(VEC_Y));
    let r0 = d0 + s0;
    let d2 = rd_f(c, dst.wrapping_add(VEC_Z));
    wr_f(c, dst, r0);
    let s1 = rd_f(c, src.wrapping_add(VEC_Y));
    let r1 = d1 + s1;
    wr_f(c, dst.wrapping_add(VEC_Y), r1);
    let s2 = rd_f(c, src.wrapping_add(VEC_Z));
    let r2 = d2 + s2;
    wr_f(c, dst.wrapping_add(VEC_Z), r2);
}

// --- Irradiance_AddScaled (0x00389590). --------------------------------------------------------

/// `void Irradiance_AddScaled(Vec4* dst, const Vec4* src, const Vec4* weights, float s)`
/// (0x00389590): `dst[i] += src[i] * (s * weights)` with the components rotated (x by
/// `s*w.y`, y by `s*w.z`, z by `s*w.w`, w by `s*w.x`) for ten vectors. The four scaled weights
/// are loaded before the loop, and each vector's destination lanes are loaded before its first
/// store, as the old body does.
pub fn irradiance_add_scaled(c: &mut Cpu, dst: u32, src: u32, weights: u32, scale: FpuF32) {
    let kw = scale * rd_f(c, weights.wrapping_add(VEC_W));
    let kx = scale * rd_f(c, weights.wrapping_add(VEC_X));
    let ky = scale * rd_f(c, weights.wrapping_add(VEC_Y));
    let kz = scale * rd_f(c, weights.wrapping_add(VEC_Z));
    for i in 0..VEC_COUNT {
        let base = i.wrapping_mul(VEC4_STRIDE);
        let d = dst.wrapping_add(base);
        let s = src.wrapping_add(base);
        let sx = rd_f(c, s);
        let dx = rd_f(c, d);
        let px = sx * ky;
        let dy = rd_f(c, d.wrapping_add(VEC_Y));
        let dz = rd_f(c, d.wrapping_add(VEC_Z));
        let dw = rd_f(c, d.wrapping_add(VEC_W));
        let dx = dx + px;
        wr_f(c, d, dx);
        let sy = rd_f(c, s.wrapping_add(VEC_Y));
        let dy = dy + sy * kz;
        wr_f(c, d.wrapping_add(VEC_Y), dy);
        let sz = rd_f(c, s.wrapping_add(VEC_Z));
        let dz = dz + sz * kw;
        wr_f(c, d.wrapping_add(VEC_Z), dz);
        let sw = rd_f(c, s.wrapping_add(VEC_W));
        let dw = dw + sw * kx;
        wr_f(c, d.wrapping_add(VEC_W), dw);
        if i + 1 < VEC_COUNT && event_due(c) {
            deliver_event_here(c, ADD_SCALED_LOOP);
        }
    }
}

// --- Irradiance_AddScaledW (0x00389620). -------------------------------------------------------

/// `void Irradiance_AddScaledW(Vec4* dst, const Vec4* src, float dt)` (0x00389620):
/// `dst[i].w += src[i].w * dt` for ten vectors.
pub fn irradiance_add_scaled_w(c: &mut Cpu, dst: u32, src: u32, dt: FpuF32) {
    for i in 0..VEC_COUNT {
        let base = i.wrapping_mul(VEC4_STRIDE);
        let sw = rd_f(c, src.wrapping_add(base).wrapping_add(VEC_W));
        let dw = rd_f(c, dst.wrapping_add(base).wrapping_add(VEC_W));
        let prod = sw * dt;
        let sum = dw + prod;
        wr_f(c, dst.wrapping_add(base).wrapping_add(VEC_W), sum);
        if i + 1 < VEC_COUNT && event_due(c) {
            deliver_event_here(c, ADD_SCALED_W_LOOP);
        }
    }
}

// --- Irradiance_Scale (0x003897a0). ------------------------------------------------------------

/// `Irradiance_Scale` as a value: every lane of the ten vectors times `scale` (`vmulx`-style
/// lane multiplies on [`VuF32`]).
pub fn irradiance_scale_value(src: &Sample, scale: FpuF32) -> Sample {
    let scalar = VuF32(scale.0);
    let mut scaled = [Vec4::default(); VEC_COUNT as usize];
    for (out, q) in scaled.iter_mut().zip(src) {
        *out = Vec4 {
            x: q.x * scalar,
            y: q.y * scalar,
            z: q.z * scalar,
            w: q.w * scalar,
        };
    }
    scaled
}

/// `sPartVec4x10 Irradiance_Scale(Vec4* out, const Vec4* in, float scale)` (0x003897a0):
/// scale ten vectors by `scale` through the old stack buffer and copy them to `out`. All ten
/// source vectors are read before `out` is written (the old body fills the buffer first).
pub fn irradiance_scale(c: &mut Cpu, out: u32, src: u32, scale: FpuF32) {
    let mut sample = [Vec4::default(); VEC_COUNT as usize];
    for i in 0..VEC_COUNT {
        let a = src.wrapping_add(i.wrapping_mul(VEC4_STRIDE));
        sample[i as usize] = Vec4 {
            x: VuF32(c.bus.read32(a)),
            y: VuF32(c.bus.read32(a.wrapping_add(VEC_Y))),
            z: VuF32(c.bus.read32(a.wrapping_add(VEC_Z))),
            w: VuF32(c.bus.read32(a.wrapping_add(VEC_W))),
        };
        if i + 1 < VEC_COUNT && event_due(c) {
            deliver_event_here(c, SCALE_FIRST_LOOP);
        }
    }
    let scaled = irradiance_scale_value(&sample, scale);
    for i in 0..VEC_COUNT / 2 {
        let base = i.wrapping_mul(2 * VEC4_STRIDE);
        for k in 0..2u32 {
            let v = scaled[(2 * i + k) as usize];
            let d = out
                .wrapping_add(base)
                .wrapping_add(k.wrapping_mul(VEC4_STRIDE));
            c.bus.write32(d, v.x.0);
            c.bus.write32(d.wrapping_add(VEC_Y), v.y.0);
            c.bus.write32(d.wrapping_add(VEC_Z), v.z.0);
            c.bus.write32(d.wrapping_add(VEC_W), v.w.0);
        }
        if i + 1 < VEC_COUNT / 2 && event_due(c) {
            deliver_event_here(c, SCALE_SECOND_LOOP);
        }
    }
}

// --- Irradiance_SpotLightVector (0x0038a530). --------------------------------------------------

/// `bool Irradiance_SpotLightVector(const Vec3* surf, Vec4* n, const Light* light,
/// float* dist, float* inv, float* plane)` (0x0038a530): normalise the light-to-surface
/// direction, return false outside the light's max distance, otherwise write the plane term,
/// length, inverse length and homogeneous normal.
pub fn irradiance_spot_light_vector(
    c: &mut Cpu,
    surf: u32,
    n: u32,
    light: u32,
    dist: u32,
    inv: u32,
    plane: u32,
) -> bool {
    let Some(v) = irradiance_spot_light_vector_value(c, surf, light) else {
        return false;
    };
    wr_f(c, plane, v.plane);
    wr_f(c, dist, v.length);
    wr_f(c, inv, v.inv);
    wr_f(c, n.wrapping_add(VEC_W), FpuF32::ONE);
    wr_f(c, n, v.dir[0]);
    wr_f(c, n.wrapping_add(VEC_Y), v.dir[1]);
    wr_f(c, n.wrapping_add(VEC_Z), v.dir[2]);
    true
}

/// What the light-vector functions compute: the unit direction (`n.xyz`; `n.w` is 1), the length
/// (`*dist`), its inverse (`*inv`) and, for the spot light, the plane term (`*plane`; the point
/// light's is `ZERO` and not stored).
#[derive(Clone, Copy)]
pub struct LightVector {
    pub dir: [FpuF32; 3],
    pub length: FpuF32,
    pub inv: FpuF32,
    pub plane: FpuF32,
}

/// [`irradiance_spot_light_vector`] as a value: `None` when the surface is outside the light's
/// maximum distance. Reads the surface point once, then calls [`irradiance_spot_light_vector_at`].
pub fn irradiance_spot_light_vector_value(
    c: &mut Cpu,
    surf: u32,
    light: u32,
) -> Option<LightVector> {
    let surf = rd_vec3(c, surf);
    irradiance_spot_light_vector_at(c, surf, light)
}

/// The spot light vector core: the surface point by value, the light record still in guest RAM.
pub fn irradiance_spot_light_vector_at(
    c: &mut Cpu,
    surf: [FpuF32; 3],
    light: u32,
) -> Option<LightVector> {
    let [px, py, pz] = surf;
    let lx = rd_f(c, light.wrapping_add(LIGHT_POSITION));
    let ly = rd_f(c, light.wrapping_add(LIGHT_POSITION + 4));
    let lz = rd_f(c, light.wrapping_add(LIGHT_POSITION + 8));
    let dx = lx - px;
    let dy = ly - py;
    let dz = lz - pz;
    let radius = rd_f(c, light.wrapping_add(LIGHT_MAX_DISTANCE));
    let dx2 = dx * dx;
    let dy2 = dy * dy;
    let dz2 = dz * dz;
    let radius2 = radius * radius;
    let dist_sq = (dx2 + dy2) + dz2;
    if radius2.lt(dist_sq) {
        return None;
    }
    let (length, k) = if dist_sq.eq_s(FpuF32::ZERO) {
        (FpuF32::ONE, FpuF32::ONE)
    } else {
        let length = dist_sq.sqrt();
        let k = FpuF32::ONE.div(length);
        (length, k)
    };
    let dx = dx * k;
    let dy = dy * k;
    let dz = dz * k;
    let dirx = rd_f(c, light.wrapping_add(LIGHT_DIRECTION));
    let diry = rd_f(c, light.wrapping_add(LIGHT_DIRECTION + 4));
    let dirz = rd_f(c, light.wrapping_add(LIGHT_DIRECTION + 8));
    let dot = ((dx * dirx) + (dy * diry)) + (dz * dirz);
    Some(LightVector {
        dir: [dx, dy, dz],
        length,
        inv: k,
        plane: -dot,
    })
}

// --- Irradiance_PointLightVector (0x0038a618). ------------------------------------------------

/// `bool Irradiance_PointLightVector(const Vec3* surf, Vec4* n, const Light* light,
/// float* dist, float* inv)` (0x0038a618): normalise the light-to-surface direction and return
/// false outside the light's max distance.
pub fn irradiance_point_light_vector(
    c: &mut Cpu,
    surf: u32,
    n: u32,
    light: u32,
    dist: u32,
    inv: u32,
) -> bool {
    let Some(v) = irradiance_point_light_vector_value(c, surf, light) else {
        return false;
    };
    wr_f(c, dist, v.length);
    wr_f(c, inv, v.inv);
    wr_f(c, n.wrapping_add(VEC_W), FpuF32::ONE);
    wr_f(c, n, v.dir[0]);
    wr_f(c, n.wrapping_add(VEC_Y), v.dir[1]);
    wr_f(c, n.wrapping_add(VEC_Z), v.dir[2]);
    true
}

/// [`irradiance_point_light_vector`] as a value (`plane` is `ZERO`). Reads the surface point
/// once, then calls [`irradiance_point_light_vector_at`].
pub fn irradiance_point_light_vector_value(
    c: &mut Cpu,
    surf: u32,
    light: u32,
) -> Option<LightVector> {
    let surf = rd_vec3(c, surf);
    irradiance_point_light_vector_at(c, surf, light)
}

/// The point light vector core: the surface point by value, the light record still in guest RAM.
pub fn irradiance_point_light_vector_at(
    c: &mut Cpu,
    surf: [FpuF32; 3],
    light: u32,
) -> Option<LightVector> {
    let [px, py, pz] = surf;
    let lx = rd_f(c, light.wrapping_add(LIGHT_POSITION));
    let ly = rd_f(c, light.wrapping_add(LIGHT_POSITION + 4));
    let lz = rd_f(c, light.wrapping_add(LIGHT_POSITION + 8));
    let dx = lx - px;
    let dy = ly - py;
    let dz = lz - pz;
    let radius = rd_f(c, light.wrapping_add(LIGHT_MAX_DISTANCE));
    let dx2 = dx * dx;
    let dy2 = dy * dy;
    let dz2 = dz * dz;
    let radius2 = radius * radius;
    let dist_sq = (dx2 + dy2) + dz2;
    if radius2.lt(dist_sq) {
        return None;
    }
    let length = dist_sq.sqrt();
    let k = FpuF32::ONE.div(length);
    Some(LightVector {
        dir: [dx * k, dy * k, dz * k],
        length,
        inv: k,
        plane: FpuF32::ZERO,
    })
}

// --- PS2GraphicsMan_v58 (0x003889f0). ----------------------------------------------------------

/// Clamp an integer texture coordinate to `[0, size]` with the old signed 64-bit compares.
fn clamp_index(v: i32, size_bits: u32) -> i32 {
    let size = size_bits as i32;
    if v < 0 {
        0
    } else if (size as i64) < (v as i64) {
        size
    } else {
        v
    }
}

/// The clamped texel coordinates and the two clamped floats the blend uses.
struct Coords {
    x0: i32,
    x1: i32,
    y0: i32,
    y1: i32,
    x0_f: FpuF32,
    y0_f: FpuF32,
}

/// The coordinate half of the texture sample: fractional `u*w`/`v*h` coordinates clamped to
/// `[0, width]`/`[0, height]`, then their integer parts clamped again.
fn sample_coords(width_bits: u32, height_bits: u32, u: FpuF32, v: FpuF32) -> Coords {
    let width = FpuF32::from_i32(width_bits as i32);
    let height = FpuF32::from_i32(height_bits as i32);
    let ui = u.to_i32();
    let vi = v.to_i32();
    let fu = u - FpuF32::from_i32(ui);
    let fv = v - FpuF32::from_i32(vi);
    let half = FpuF32(0x3f00_0000);
    let su = fu * width;
    let sv = fv * height;
    let u0 = su - half;
    let x0_f = if u0.lt(FpuF32::ZERO) {
        FpuF32::ZERO
    } else if width.lt(u0) {
        width
    } else {
        u0
    };
    let u1 = su + half;
    let x1_f = if u1.lt(FpuF32::ZERO) {
        FpuF32::ZERO
    } else if width.lt(u1) {
        width
    } else {
        u1
    };
    let v0 = sv - half;
    let y0_f = if v0.lt(FpuF32::ZERO) {
        FpuF32::ZERO
    } else if height.lt(v0) {
        height
    } else {
        v0
    };
    let v1 = sv + half;
    let y1_f = if v1.lt(FpuF32::ZERO) {
        FpuF32::ZERO
    } else if height.lt(v1) {
        height
    } else {
        v1
    };
    Coords {
        x0: clamp_index(x0_f.to_i32(), width_bits),
        x1: clamp_index(x1_f.to_i32(), width_bits),
        y0: clamp_index(y0_f.to_i32(), height_bits),
        y1: clamp_index(y1_f.to_i32(), height_bits),
        x0_f,
        y0_f,
    }
}

/// One byte of a texture's pixels. A sample past the texture's end reads whatever lies there,
/// which can be a typed object's bytes (a channel-cache node): read it through a peek.
fn texel_byte(c: &mut Cpu, at: u32) -> u32 {
    c.peek_span(at, 1, |c| c.bus.read8(at)) as u32
}

/// PSMT8 texel lookup: swizzled byte index then CSM1 CLUT entry.
fn texel_psmt8(c: &mut Cpu, x: i32, y: i32, width: u32, pixels: u32, tex: u32) -> u32 {
    let x = x as u32;
    let y = y as u32;
    let a0 = sra(y & 0x3c, 1).wrapping_add(y & 1);
    let a3 = y & 2;
    let v1_shifted = sra(y, 6).wrapping_shl(5);
    let t0 = y & 4;
    let t2 = v1_shifted.wrapping_add(a0);
    let prod = (t2 as i32).wrapping_mul(width as i32) as u32;
    let x_xor = ((x & 7) ^ a3.wrapping_shl(1)) ^ t0;
    let a2 = sra(x & 0x70, 1).wrapping_add(x_xor);
    let a1 = sra(x, 7).wrapping_shl(6);
    let t4 = a1.wrapping_add(a2);
    let prod_div = sra(prod.wrapping_add(prod >> 31), 1).wrapping_add(t4);
    let x8 = (x & 8).wrapping_shl(1);
    let v1 = prod_div
        .wrapping_shl(5)
        .wrapping_add(x8.wrapping_add(a3.wrapping_shl(2)));
    let byte_addr = pixels.wrapping_add(sra(v1, 3));
    let idx = texel_byte(c, byte_addr);
    let swapped = ((idx & 8) << 1) | (idx & 7) | ((idx & 0x10) >> 1) | (idx & 0xe0);
    let clut = c.bus.read32(tex.wrapping_add(TEX_CLUT));
    c.bus.read32(swapped.wrapping_shl(2).wrapping_add(clut))
}

/// PSMT4 texel lookup: swizzled nibble (high or low half) then CLUT entry.
fn texel_psmt4(c: &mut Cpu, x: i32, y: i32, width: u32, pixels: u32, tex: u32) -> u32 {
    let x = x as u32;
    let y = y as u32;
    let a0 = sra(x & 0x60, 2)
        .wrapping_add(sra(y & 0xc, 1))
        .wrapping_add(y & 1);
    let v0 = sra(y, 7).wrapping_shl(5);
    let a3 = y & 0x70;
    let t0 = (y & 2).wrapping_shl(1);
    let t1 = y & 4;
    let t2 = v0.wrapping_add(a0);
    let prod = (t2 as i32).wrapping_mul(width as i32) as u32;
    let x_xor = ((x & 7) ^ t0) ^ t1;
    let a3b = sra(a3, 1).wrapping_add(x_xor);
    let a2 = x & 0x18;
    let a1 = sra(x, 7).wrapping_shl(6);
    let t4 = a1.wrapping_add(a3b);
    let v1_mid = sra(prod.wrapping_add(prod >> 31), 1).wrapping_add(t4);
    let v1 = v1_mid.wrapping_shl(5).wrapping_add(a2.wrapping_add(t0));
    let byte_addr = pixels.wrapping_add(sra(v1, 3));
    let high = (v1 & 4) != 0;
    let byte = texel_byte(c, byte_addr);
    let nibble = if high { byte >> 4 } else { byte & 0xf };
    let clut = c.bus.read32(tex.wrapping_add(TEX_CLUT));
    c.bus.read32(nibble.wrapping_shl(2).wrapping_add(clut))
}

/// One texel lookup for the texture's storage mode; an unknown mode leaves the colour word
/// unchanged as the old body does.
fn sample_texel(
    c: &mut Cpu,
    tex: u32,
    psm: u32,
    width_bits: u32,
    pixels: u32,
    x: i32,
    y: i32,
    colour: u32,
) -> u32 {
    match psm {
        PSM_32 => {
            let index = (y.wrapping_mul(width_bits as i32)).wrapping_add(x) as u32;
            let addr = pixels.wrapping_add(index.wrapping_shl(2));
            c.bus.read32(addr)
        }
        PSM_PSMT8 => texel_psmt8(c, x, y, width_bits, pixels, tex),
        PSM_PSMT4 => texel_psmt4(c, x, y, width_bits, pixels, tex),
        _ => colour,
    }
}

/// Bilinear blend of the four texels with VU0 lanes, then scale and write the lanes in the old
/// reversed `(w, z, y, x)` order.
fn blend_and_store(c: &mut Cpu, texels: [[FpuF32; 4]; 4], out: u32, x0_f: FpuF32, y0_f: FpuF32) {
    let fx = x0_f - FpuF32::from_i32(x0_f.to_i32());
    let fy = y0_f - FpuF32::from_i32(y0_f.to_i32());
    let gx = FpuF32::ONE - fx;
    let gy = FpuF32::ONE - fy;
    let w00 = gx * gy;
    let w01 = gx * fy;
    let w10 = fx * gy;
    let w11 = fx * fy;
    let scale_addr = (c.g[GP][0] as u32).wrapping_sub(GP_SAMPLE_SCALE);
    let scale = FpuF32(c.bus.read32(scale_addr));
    let vscale = |t: [FpuF32; 4], w: FpuF32| -> [VuF32; 4] {
        let s = VuF32(w.0);
        [
            VuF32(t[0].0) * s,
            VuF32(t[1].0) * s,
            VuF32(t[2].0) * s,
            VuF32(t[3].0) * s,
        ]
    };
    let vadd = |a: [VuF32; 4], b: [VuF32; 4]| -> [VuF32; 4] {
        [a[0] + b[0], a[1] + b[1], a[2] + b[2], a[3] + b[3]]
    };
    let sum01 = vadd(vscale(texels[0], w00), vscale(texels[1], w01));
    let sum012 = vadd(sum01, vscale(texels[2], w10));
    let blended = vadd(sum012, vscale(texels[3], w11));
    let scaled_w = FpuF32(blended[3].0) * scale;
    let scaled_z = FpuF32(blended[2].0) * scale;
    let scaled_y = FpuF32(blended[1].0) * scale;
    let scaled_x = FpuF32(blended[0].0) * scale;
    c.bus.write32(out, scaled_w.0);
    c.bus.write32(out.wrapping_add(4), scaled_z.0);
    c.bus.write32(out.wrapping_add(8), scaled_y.0);
    c.bus.write32(out.wrapping_add(0xc), scaled_x.0);
}

/// The texture body used when the slot is present.
fn sample_texture(c: &mut Cpu, tex: u32, out: u32, u: FpuF32, v: FpuF32) {
    let tex0 = c.bus.read64(tex.wrapping_add(TEX0));
    let tw = ((tex0 >> 26) & 0xf) as u32;
    let th = ((tex0 >> 30) & 0xf) as u32;
    let width_bits = 1u32 << (tw & 31);
    let height_bits = 1u32 << (th & 31);
    let coords = sample_coords(width_bits, height_bits, u, v);
    let psm = c.bus.read32(tex.wrapping_add(TEX_PSM));
    let pixels = c.bus.read32(tex.wrapping_add(TEX_PIXELS));
    let mut colour = 0x7fff_ffffu32;
    // The empty counting loop of the old body (four passes; the final pass exits before the
    // event check).
    for round in 0..4u32 {
        if round < 3 && event_due(c) {
            deliver_event_here(c, V58_SPIN_LOOP);
        }
    }
    let mut texels = [[FpuF32::ZERO; 4]; 4];
    for i in 0..4u32 {
        let x = if i < 2 { coords.x0 } else { coords.x1 };
        let y = if i & 1 == 0 { coords.y0 } else { coords.y1 };
        colour = sample_texel(c, tex, psm, width_bits, pixels, x, y, colour);
        let b0 = FpuF32::from_i32(((colour >> 16) & 0xff) as i32);
        let b1 = FpuF32::from_i32(((colour >> 8) & 0xff) as i32);
        let b2 = FpuF32::from_i32((colour & 0xff) as i32);
        let b3 = FpuF32::from_i32((colour >> 24) as i32);
        texels[i as usize] = [b0, b1, b2, b3];
        if i + 1 < 4 && event_due(c) {
            deliver_event_here(c, V58_TEXELS_LOOP);
        }
    }
    blend_and_store(c, texels, out, coords.x0_f, coords.y0_f);
}

/// `Colour* PS2GraphicsMan_v58(Colour* out, PS2GraphicsMan* gm, int tex, float u, float v)`
/// (0x003889f0): bilinear sample of texture slot `tex` at `(u, v)`, returning `out`; when the
/// slot holds no texture, write the white fallback `(1, 1, 0, 1)`.
pub fn ps2_graphics_man_v58(c: &mut Cpu, out: u32, gm: u32, index: u32, u: FpuF32, v: FpuF32) {
    let table = c.bus.read32(gm.wrapping_add(TEX_MANAGER_TABLE));
    let tex_addr = table.wrapping_add(index.wrapping_shl(2)).wrapping_add(8);
    let tex = c.bus.read32(tex_addr);
    if tex == 0 {
        let one = FpuF32::ONE;
        c.sw(out.wrapping_add(8), 0);
        c.bus.write32(out.wrapping_add(0xc), one.0);
        c.bus.write32(out, one.0);
        c.bus.write32(out.wrapping_add(4), one.0);
    } else {
        sample_texture(c, tex, out, u, v);
    }
}

// --- Adapters. ---------------------------------------------------------------------------------

fn a_vec3_add_to(c: &mut Cpu) {
    vec3_add_to(c, arg(c, 0), arg(c, 1));
    ret(c);
}

fn a_irradiance_add_scaled(c: &mut Cpu) {
    irradiance_add_scaled(c, arg(c, 0), arg(c, 1), arg(c, 2), farg(c, 0));
    c.g[V0][0] = sx(0xffff_ffff);
    ret(c);
}

fn a_irradiance_add_scaled_w(c: &mut Cpu) {
    irradiance_add_scaled_w(c, arg(c, 0), arg(c, 1), farg(c, 0));
    c.g[V0][0] = sx(0xffff_ffff);
    ret(c);
}

fn a_irradiance_scale(c: &mut Cpu) {
    let out = arg64(c, 0);
    irradiance_scale(c, out as u32, arg(c, 1), farg(c, 0));
    c.g[V0][0] = out;
    ret(c);
}

fn a_irradiance_spot_light_vector(c: &mut Cpu) {
    let ok = irradiance_spot_light_vector(
        c,
        arg(c, 0),
        arg(c, 1),
        arg(c, 2),
        arg(c, 3),
        arg(c, 4),
        arg(c, 5),
    );
    set_ret(c, ok as u32);
    ret(c);
}

fn a_irradiance_point_light_vector(c: &mut Cpu) {
    let ok =
        irradiance_point_light_vector(c, arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3), arg(c, 4));
    set_ret(c, ok as u32);
    ret(c);
}

fn a_ps2_graphics_man_v58(c: &mut Cpu) {
    let out = arg64(c, 0);
    ps2_graphics_man_v58(c, out as u32, arg(c, 1), arg(c, 2), farg(c, 0), farg(c, 1));
    c.g[V0][0] = out;
    ret(c);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0038_89f0, a_ps2_graphics_man_v58, "PS2GraphicsMan_v58"),
    (0x0038_9558, a_vec3_add_to, "Vec3_AddTo"),
    (0x0038_9590, a_irradiance_add_scaled, "Irradiance_AddScaled"),
    (
        0x0038_9620,
        a_irradiance_add_scaled_w,
        "Irradiance_AddScaledW",
    ),
    (0x0038_97a0, a_irradiance_scale, "Irradiance_Scale"),
    (
        0x0038_a530,
        a_irradiance_spot_light_vector,
        "Irradiance_SpotLightVector",
    ),
    (
        0x0038_a618,
        a_irradiance_point_light_vector,
        "Irradiance_PointLightVector",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes;
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::Cpu;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, T1, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n25/gates.tsv` row `particle_6`).
    const GATE: u32 = DATA + 0x38f0;
    const MAGIC: u32 = 0x5e25_0020;

    /// Private fixture range: `DATA + 0xec_0000 .. DATA + 0xf0_0000`.
    const FIX: u32 = DATA + 0xec_0000;
    const RESULT: u32 = FIX + 0x3_ff00;

    const VEC3_DST: u32 = FIX + 0x100;
    const VEC3_SRC: u32 = FIX + 0x200;

    const ADD_DST: u32 = FIX + 0x1000;
    const ADD_SRC: u32 = FIX + 0x2000;
    const ADD_WEIGHTS: u32 = FIX + 0x3000;

    const ADDW_DST: u32 = FIX + 0x4000;
    const ADDW_SRC: u32 = FIX + 0x5000;

    const SCALE_OUT: u32 = FIX + 0x6000;
    const SCALE_SRC: u32 = FIX + 0x7000;

    const SURF: u32 = FIX + 0x8000;
    const NOUT: u32 = FIX + 0x8100;
    const LIGHT: u32 = FIX + 0x8200;
    const DIST: u32 = FIX + 0x8300;
    const INV: u32 = FIX + 0x8310;
    const PLANE: u32 = FIX + 0x8320;

    const V58_OUT: u32 = FIX + 0x1_0000;
    const V58_GM: u32 = FIX + 0x1_0100;
    const V58_TABLE: u32 = FIX + 0x1_1000;
    const V58_TEX: u32 = FIX + 0x1_2000;
    const V58_PIXELS: u32 = FIX + 0x1_4000;
    const V58_CLUT: u32 = FIX + 0x1_8000;

    const ENTRY_V58: u32 = 0x0038_89f0;
    const ENTRY_VEC3: u32 = 0x0038_9558;
    const ENTRY_ADD_SCALED: u32 = 0x0038_9590;
    const ENTRY_ADD_SCALED_W: u32 = 0x0038_9620;
    const ENTRY_SCALE: u32 = 0x0038_97a0;
    const ENTRY_SPOT: u32 = 0x0038_a530;
    const ENTRY_POINT: u32 = 0x0038_a618;

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write64(RESULT, 0);
        c.bus.write32(GATE, MAGIC);
        r
    }

    fn high_bits(r: &mut Rng, seed: u32) -> u64 {
        match seed % 4 {
            0 => 0,
            1 => 0xdead_beef_0000_0000,
            2 => 0xffff_ffff_0000_0000,
            _ => (r.next_u32() as u64) << 32,
        }
    }

    fn put_f(c: &mut Cpu, a: u32, v: f32) {
        c.bus.write32(a, v.to_bits());
    }

    fn old_vec3(c: &mut Cpu) {
        ssx3_ee::s12::f_00389558__generated(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn new_vec3(c: &mut Cpu) {
        a_vec3_add_to(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn old_add_scaled(c: &mut Cpu) {
        ssx3_ee::s12::f_00389590__generated(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn new_add_scaled(c: &mut Cpu) {
        a_irradiance_add_scaled(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn old_add_scaled_w(c: &mut Cpu) {
        ssx3_ee::s12::f_00389620__generated(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn new_add_scaled_w(c: &mut Cpu) {
        a_irradiance_add_scaled_w(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn old_scale(c: &mut Cpu) {
        ssx3_ee::s12::f_003897a0__generated(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn new_scale(c: &mut Cpu) {
        a_irradiance_scale(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn old_spot(c: &mut Cpu) {
        ssx3_ee::s12::f_0038a530__generated(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn new_spot(c: &mut Cpu) {
        a_irradiance_spot_light_vector(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn old_point(c: &mut Cpu) {
        ssx3_ee::s12::f_0038a618__generated(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn new_point(c: &mut Cpu) {
        a_irradiance_point_light_vector(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn old_v58(c: &mut Cpu) {
        ssx3_ee::s12::f_003889f0__generated(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn new_v58(c: &mut Cpu) {
        a_ps2_graphics_man_v58(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    /// Branches reached over 240 seeds: distinct, exact-alias, +4 and +8 overlapping vectors
    /// (the interleaved load/store order of the three components).
    #[test]
    fn vec3_add_to_boundary() {
        fakes::boundary_mapped(
            old_vec3,
            new_vec3,
            240,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_VEC3);
                fill(c, &mut r, FIX, 0x200);
                let dst = VEC3_DST;
                let src = match seed % 4 {
                    0 => dst,
                    1 => dst + 4,
                    2 => dst + 8,
                    _ => VEC3_SRC,
                };
                for i in 0..3 {
                    c.bus.write32(dst + i * 4, r.edge_f32());
                    c.bus.write32(src + i * 4, r.edge_f32());
                }
                let h = high_bits(&mut r, seed);
                c.g[A0][0] = h | dst as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | src as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// Branches reached over 240 seeds: the ten-vector loop, distinct pointers, dst==src,
    /// dst==weights (weights read before the loop), src==dst+4 (interleaved lane order), zero,
    /// negative, normal and edge float scale factors, and both loop-back branches (last
    /// iteration no event check; event never due at 60 Hz).
    #[test]
    fn irradiance_add_scaled_boundary() {
        fakes::boundary_mapped(
            old_add_scaled,
            new_add_scaled,
            240,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_ADD_SCALED);
                fill(c, &mut r, FIX + 0xf80, 0x100);
                fill(c, &mut r, FIX + 0x2000, 0x100);
                fill(c, &mut r, FIX + 0x3000, 0x100);
                let (dst, src, weights) = match seed % 4 {
                    0 => (ADD_DST, ADD_SRC, ADD_WEIGHTS),
                    1 => (ADD_DST, ADD_DST, ADD_WEIGHTS),
                    2 => (ADD_DST, ADD_SRC, ADD_DST),
                    _ => (ADD_DST, ADD_DST + 4, ADD_WEIGHTS),
                };
                let scale = match seed % 4 {
                    0 => 0.0f32,
                    1 => -1.5f32,
                    2 => f32::from_bits(r.edge_f32()),
                    _ => f32::from_bits(r.f32(2.0)),
                };
                c.f[12] = scale.to_bits();
                c.g[A0][0] = high_bits(&mut r, seed) | dst as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 3) | src as u64;
                c.g[A2][0] = high_bits(&mut r, seed / 5) | weights as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// Branches reached over 240 seeds: ten-vector w-lane loop, distinct and aliased
    /// dst==src / src==dst+4 pointers, zero/negative/normal/edge dt, and both loop-back arms.
    #[test]
    fn irradiance_add_scaled_w_boundary() {
        fakes::boundary_mapped(
            old_add_scaled_w,
            new_add_scaled_w,
            240,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_ADD_SCALED_W);
                fill(c, &mut r, FIX + 0x3f80, 0x100);
                fill(c, &mut r, FIX + 0x4f80, 0x100);
                let (dst, src) = match seed % 3 {
                    0 => (ADDW_DST, ADDW_SRC),
                    1 => (ADDW_DST, ADDW_DST),
                    _ => (ADDW_DST, ADDW_DST + 4),
                };
                let dt = match seed % 4 {
                    0 => 0.0f32,
                    1 => -2.0f32,
                    2 => f32::from_bits(r.edge_f32()),
                    _ => f32::from_bits(r.f32(1.5)),
                };
                c.f[12] = dt.to_bits();
                c.g[A0][0] = high_bits(&mut r, seed) | dst as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 3) | src as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// Branches reached over 240 seeds: the two copy loops of the old stack-buffer body
    /// (10 scaling reads then five 2-vector copies), distinct out/src, out==src and
    /// out==src-0x20 overlaps (all source read before any output write), and zero/negative/
    /// normal/edge scale factors; a non-canonical high word in `a0` is returned intact in `v0`.
    #[test]
    fn irradiance_scale_boundary() {
        fakes::boundary_mapped(
            old_scale,
            new_scale,
            240,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_SCALE);
                fill(c, &mut r, FIX + 0x5f80, 0x100);
                fill(c, &mut r, FIX + 0x6f80, 0x100);
                let (out, src) = match seed % 3 {
                    0 => (SCALE_OUT, SCALE_SRC),
                    1 => (SCALE_OUT, SCALE_OUT),
                    _ => (SCALE_OUT, SCALE_OUT + 0x20),
                };
                for i in 0..10u32 {
                    for k in 0..4u32 {
                        c.bus.write32(src + i * 0x10 + k * 4, r.edge_f32());
                    }
                }
                let scale = match seed % 4 {
                    0 => 0.0f32,
                    1 => -1.5f32,
                    2 => f32::from_bits(r.edge_f32()),
                    _ => f32::from_bits(r.f32(3.0)),
                };
                c.f[12] = scale.to_bits();
                c.g[A0][0] = high_bits(&mut r, seed) | out as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 3) | src as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// The owned-result core stores the bytes the adapter stores.
    #[test]
    fn irradiance_scale_value_matches_adapter() {
        for seed in 0..32u32 {
            let mut c = crate::difftest::fresh();
            let mut r = prepare(&mut c, seed, ENTRY_SCALE);
            let mut sample = [Vec4::default(); 10];
            for (i, q) in sample.iter_mut().enumerate() {
                let w = |c: &mut Cpu, r: &mut Rng, k: u32| {
                    let bits = if seed % 2 == 0 {
                        r.f32(4.0)
                    } else {
                        r.edge_f32()
                    };
                    c.bus.write32(SCALE_SRC + i as u32 * 0x10 + k * 4, bits);
                    VuF32(bits)
                };
                *q = Vec4 {
                    x: w(&mut c, &mut r, 0),
                    y: w(&mut c, &mut r, 1),
                    z: w(&mut c, &mut r, 2),
                    w: w(&mut c, &mut r, 3),
                };
            }
            let scale = FpuF32(if seed % 3 == 0 {
                r.edge_f32()
            } else {
                r.f32(3.0)
            });
            c.f[12] = scale.0;
            c.g[A0][0] = u64::from(SCALE_OUT);
            c.g[A1][0] = u64::from(SCALE_SRC);
            a_irradiance_scale(&mut c);
            let mut stored = [Vec4::default(); 10];
            for (i, q) in stored.iter_mut().enumerate() {
                *q = Vec4::from_bits(c.bus.read128(SCALE_OUT + i as u32 * 0x10));
            }
            assert_eq!(
                irradiance_scale_value(&sample, scale),
                stored,
                "seed {seed}"
            );
        }
    }

    fn spot_setup(c: &mut Cpu, r: &mut Rng, seed: u32, aliased: bool) {
        let cls = seed % 6;
        let (surf, light_pos, radius) = match cls {
            0 => ([0.0f32; 3], [10.0f32, 0.0, 0.0], 1.0f32),
            1 => ([1.0f32, 2.0, 3.0], [1.0f32, 2.0, 3.0], 0.0f32),
            2 => ([1.0f32, 2.0, 3.0], [1.0f32, 2.0, 3.0], 5.0f32),
            3 => {
                let sx = f32::from_bits(r.f32(2.0));
                let sy = f32::from_bits(r.f32(2.0));
                let sz = f32::from_bits(r.f32(2.0));
                let s = [sx, sy, sz];
                (s, [sx + 0.5, sy + 0.25, sz - 0.75], 10.0f32)
            }
            4 => ([0.0f32; 3], [1.0f32, 0.0, 0.0], 1.0f32),
            _ => {
                let s = [
                    f32::from_bits(r.edge_f32()),
                    f32::from_bits(r.edge_f32()),
                    f32::from_bits(r.edge_f32()),
                ];
                let l = [
                    f32::from_bits(r.edge_f32()),
                    f32::from_bits(r.edge_f32()),
                    f32::from_bits(r.edge_f32()),
                ];
                (s, l, f32::from_bits(r.edge_f32()))
            }
        };
        for k in 0..3 {
            put_f(c, SURF + 4 * k, surf[k as usize]);
            put_f(c, LIGHT + LIGHT_POSITION + 4 * k, light_pos[k as usize]);
            put_f(
                c,
                LIGHT + LIGHT_DIRECTION + 4 * k,
                f32::from_bits(r.edge_f32()),
            );
        }
        put_f(c, LIGHT + LIGHT_MAX_DISTANCE, radius);
        if aliased {
            c.g[A1][0] = high_bits(r, seed) | NOUT as u64;
            c.g[A3][0] = high_bits(r, seed + 1) | NOUT as u64;
            c.g[T0][0] = high_bits(r, seed + 2) | NOUT as u64;
            c.g[T1][0] = high_bits(r, seed + 3) | NOUT as u64;
        } else {
            c.g[A1][0] = high_bits(r, seed) | NOUT as u64;
            c.g[A3][0] = high_bits(r, seed + 1) | DIST as u64;
            c.g[T0][0] = high_bits(r, seed + 2) | INV as u64;
            c.g[T1][0] = high_bits(r, seed + 3) | PLANE as u64;
        }
    }

    /// Branches reached over 240 seeds: outside max distance (early false), distSq == 0 with
    /// zero and non-zero radius, inside non-zero distance, radius^2 == distSq boundary, random
    /// edge floats, and separate/aliased output pointers (write order checked).
    #[test]
    fn irradiance_spot_light_vector_boundary() {
        fakes::boundary_mapped(
            old_spot,
            new_spot,
            240,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_SPOT);
                fill(c, &mut r, FIX + 0x8000, 0x100);
                c.g[A0][0] = high_bits(&mut r, seed) | SURF as u64;
                c.g[A2][0] = high_bits(&mut r, seed / 2) | LIGHT as u64;
                spot_setup(c, &mut r, seed, (seed / 6) % 2 == 1);
            },
            fakes::kernel_map,
            &[],
        );
    }

    fn point_setup(c: &mut Cpu, r: &mut Rng, seed: u32, aliased: bool) {
        let cls = seed % 6;
        let (surf, light_pos, radius) = match cls {
            0 => ([0.0f32; 3], [10.0f32, 0.0, 0.0], 1.0f32),
            1 => {
                let sx = f32::from_bits(r.f32(2.0));
                let sy = f32::from_bits(r.f32(2.0));
                let sz = f32::from_bits(r.f32(2.0));
                let s = [sx, sy, sz];
                (s, [sx + 0.5, sy + 0.25, sz - 0.75], 10.0f32)
            }
            2 => ([0.0f32; 3], [1.0f32, 0.0, 0.0], 1.0f32),
            3 => ([1.0f32, 2.0, 3.0], [1.0f32, 2.0, 3.0], 0.0f32),
            4 => ([1.0f32, 2.0, 3.0], [1.0f32, 2.0, 3.0], 5.0f32),
            _ => {
                let s = [
                    f32::from_bits(r.edge_f32()),
                    f32::from_bits(r.edge_f32()),
                    f32::from_bits(r.edge_f32()),
                ];
                let l = [
                    f32::from_bits(r.edge_f32()),
                    f32::from_bits(r.edge_f32()),
                    f32::from_bits(r.edge_f32()),
                ];
                (s, l, f32::from_bits(r.edge_f32()))
            }
        };
        for k in 0..3 {
            put_f(c, SURF + 4 * k, surf[k as usize]);
            put_f(c, LIGHT + LIGHT_POSITION + 4 * k, light_pos[k as usize]);
        }
        put_f(c, LIGHT + LIGHT_MAX_DISTANCE, radius);
        if aliased {
            c.g[A1][0] = high_bits(r, seed) | NOUT as u64;
            c.g[A3][0] = high_bits(r, seed + 1) | NOUT as u64;
            c.g[T0][0] = high_bits(r, seed + 2) | NOUT as u64;
        } else {
            c.g[A1][0] = high_bits(r, seed) | NOUT as u64;
            c.g[A3][0] = high_bits(r, seed + 1) | DIST as u64;
            c.g[T0][0] = high_bits(r, seed + 2) | INV as u64;
        }
    }

    /// Branches reached over 240 seeds: outside max distance (early false), inside non-zero
    /// distance, radius^2 == distSq, distSq == 0 with zero radius (divide by zero path) and
    /// non-zero radius, random edge floats, and separate/aliased output pointers.
    #[test]
    fn irradiance_point_light_vector_boundary() {
        fakes::boundary_mapped(
            old_point,
            new_point,
            240,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_POINT);
                fill(c, &mut r, FIX + 0x8000, 0x100);
                c.g[A0][0] = high_bits(&mut r, seed) | SURF as u64;
                c.g[A2][0] = high_bits(&mut r, seed / 2) | LIGHT as u64;
                point_setup(c, &mut r, seed, (seed / 6) % 2 == 1);
            },
            fakes::kernel_map,
            &[],
        );
    }

    fn coord_for(cat: u32, dim: u32) -> f32 {
        let d = dim as f32;
        match cat {
            0 => -0.5,
            1 => 0.1 / d,
            2 => 1.0 - 0.1 / d,
            _ => 0.5,
        }
    }

    /// Branches reached over 288 seeds (32 blocks x 9): empty texture slot (every ninth seed);
    /// all four table indices; PSM 0 (32-bit), PSMT8 and PSMT4 (both high and low nibble halves
    /// via the y bit-1 swizzle), unknown PSM early return; all reachable coordinate clamps
    /// (x0 negative, x1 negative, x1 above width, y0 negative, y1 negative, y1 above height,
    /// plus interior arms) and all nine tw/th texture sizes; the empty spin loop, four texel
    /// iterations, CSM1 CLUT swizzle, bilinear blend and reversed scaled output; the old
    /// loop-back event checks are never due at 60 Hz. Unreachable: the x0-above-width and
    /// y0-above-height float clamps and the integer `clamp_index` adjust branches (the prior
    /// clamps already keep the values in range).
    #[test]
    fn ps2_graphics_man_v58_boundary() {
        fakes::boundary_mapped(
            old_v58,
            new_v58,
            288,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_V58);
                let block = seed / 9;
                let rem = seed % 9;
                let null_slot = rem == 0;
                let idx = ((block / 4) % 4) as u32;
                let tw = 1 + (block % 3) as u32;
                let th = 1 + ((block / 3) % 3) as u32;
                let width_bits = 1u32 << tw;
                let height_bits = 1u32 << th;
                let psm = [PSM_32, PSM_PSMT8, PSM_PSMT4, 0x13][(block % 4) as usize];
                let (u_cat, v_cat) = if rem == 0 {
                    (3u32, 3u32)
                } else {
                    let rc = rem - 1;
                    ((rc % 4) as u32, ((rc / 4) * 2 + ((block / 4) % 2)) as u32)
                };

                fill(c, &mut r, V58_OUT, 8);
                fill(c, &mut r, V58_GM + 0x18e0, 8);
                c.bus.write32(V58_GM + TEX_MANAGER_TABLE, V58_TABLE);
                fill(c, &mut r, V58_TABLE, 0x40 / 4);
                let entry = if null_slot { 0 } else { V58_TEX };
                c.bus.write32(V58_TABLE.wrapping_add(8 + 4 * idx), entry);
                fill(c, &mut r, V58_TEX, 0x40 / 4);
                let tex0 = (r.next_u32() as u64 & 0x03ff_ffff)
                    | ((tw as u64) << 26)
                    | ((th as u64) << 30)
                    | ((r.next_u32() as u64) << 34);
                c.bus.write32(V58_TEX + TEX_PSM, psm);
                c.bus.write32(V58_TEX + TEX_PIXELS, V58_PIXELS);
                c.bus.write32(V58_TEX + TEX_CLUT, V58_CLUT);
                c.bus.write64(V58_TEX + TEX0, tex0);
                fill(c, &mut r, V58_PIXELS, 0x1000 / 4);
                fill(c, &mut r, V58_CLUT, 0x400 / 4);
                let sample_scale = match seed % 4 {
                    0 => 0.0f32,
                    1 => f32::from_bits(r.edge_f32()),
                    2 => 1.0f32,
                    _ => f32::from_bits(r.f32(2.0)),
                };
                c.bus.write32(
                    GAME_GP.wrapping_sub(GP_SAMPLE_SCALE),
                    sample_scale.to_bits(),
                );
                c.f[12] = coord_for(u_cat, width_bits).to_bits();
                c.f[13] = coord_for(v_cat, height_bits).to_bits();
                c.g[A0][0] = high_bits(&mut r, seed) | V58_OUT as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | V58_GM as u64;
                c.g[A2][0] = high_bits(&mut r, seed / 3) | idx as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }
}
