//! `particle_2` (renderer), native (`docs/plans/single-loop.md`, cluster n25, list
//! `list-n25-render-particle-2`): `BoaderShadow_ComputeProjection`.
//!
//! The shadow object stays in guest RAM at its game layout (`+0x00` normalised `b`,
//! `+0x0c` reference vector, `+0x18` normalised direction, `+0x24` dot, the two cross-product
//! vectors at `+0x28`/`+0x34`, the bounds at `+0x40..+0x4c`, the light basis matrix at `+0x50`,
//! the projection/view/bones output matrices at `+0x90`/`+0xd0`/`+0x110`, the depth/scale fields
//! at `+0x150..+0x16c`, the texture size at `+0x174`/`+0x178` and the six bone indices at
//! `+0x17c..+0x190`). All stack temporaries, including the three scratch matrices, are Rust
//! values: the function makes no guest calls, so none of its frame is observable.
//!
//! Floats: the FPU normalisations, dots, cross products, bounds and epilogue scale/depth
//! arithmetic use [`FpuF32`] in the old instruction order; the three matrix products use the
//! VU0 macro operation order on [`VuF32`] (`mula`/`madda`/`madda`/`madd`, product rounded before
//! each add). The matrix transposes are plain word-matrix transposes (the old MMI
//! `pextlw`/`pextuw`/`pcpyld`/`pcpyud` shuffle). The read-only constants at `0x4a431c`/`0x4a4320`
//! and the `gp`-relative `-0x27f8`/`-0x27f4`/`-0x27f0` words are read at the old points.
//!
//! Not reproduced on purpose: cycle charges, the guest stack frame and its register saves,
//! the FPU/VU/MMI register leftovers, the old `v0` frame pointer (`sp+0x90`) that callers do not
//! read, and event delivery at the loop back-edge (the 60 Hz boundary fixture never makes an
//! event due). Kernel services: none.

use crate::abi::ret;
use crate::events::{deliver_event_here, event_due};
use crate::ps2f::{FpuF32, VuF32};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::GP;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_animation::animmodel::record;
use ssx3_game_base::icall::{Args, Done, Out, adapt};

const COMPUTE_PROJECTION_ENTRY: u32 = 0x0037_4d00;

type Vec3 = [FpuF32; 3];
type Row = [VuF32; 4];
type Mat = [Row; 4];

// --- BoaderShadow field offsets. ---------------------------------------------------------------

const VEC_B: u32 = 0x00;
const VEC_A: u32 = 0x0c;
const DIR: u32 = 0x18;
const DOT: u32 = 0x24;
const MAT_B: u32 = 0x28;
const MAT_C: u32 = 0x34;
/// The four bound words written by the epilogue: `minX-70`, `maxX+70`, `maxY+70`, `minY-70`.
const BOUND_XMIN: u32 = 0x40;
const BOUND_XMAX: u32 = 0x44;
const BOUND_YMAX: u32 = 0x48;
const BOUND_YMIN: u32 = 0x4c;
const LIGHT: u32 = 0x50;
const PROJECTION: u32 = 0x90;
const VIEW: u32 = 0xd0;
const BONES: u32 = 0x110;
/// Scale vector (`width/2`, `height/2`) and depth vector (`0`, `0`).
const SCALE: u32 = 0x150;
const DEPTH: u32 = 0x158;
/// Extent vector (`2048`, `2048`, `0`, `0`).
const EXTENT: u32 = 0x160;
const TEX_WIDTH: u32 = 0x174;
const TEX_HEIGHT: u32 = 0x178;
const BONE_INDEX: u32 = 0x17c;

/// Absolute `.lit4` words read by the gather initialisers (`+/- max float`).
const BOUND_HIGH: u32 = 0x004a_431c;
const BOUND_LOW: u32 = 0x004a_4320;
/// `gp`-relative words: the `b` bias and the two depth row constants.
const GP_BIAS: u32 = 0x27f8;
const GP_DEPTH_A: u32 = 0x27f4;
const GP_DEPTH_B: u32 = 0x27f0;

/// Back-edge head of the six-iteration bone gather loop.
const GATHER_HEAD: u32 = 0x0037_5270;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn rdf(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(c.bus.read32(a))
}

#[inline]
fn wrf(c: &mut Cpu, a: u32, v: FpuF32) {
    c.bus.write32(a, v.0);
}

/// The three-word vectors are stored as `sdl`/`sdr` plus `sw` in the old body; the words are
/// 4-byte aligned and disjoint, so the same twelve bytes land in the same order.
fn read_vec3(c: &mut Cpu, a: u32) -> Vec3 {
    [
        rdf(c, a),
        rdf(c, a.wrapping_add(4)),
        rdf(c, a.wrapping_add(8)),
    ]
}

fn write_vec3(c: &mut Cpu, a: u32, v: Vec3) {
    wrf(c, a, v[0]);
    wrf(c, a.wrapping_add(4), v[1]);
    wrf(c, a.wrapping_add(8), v[2]);
}

/// Normalise a three-vector as the old body does: length `sqrt(x*x + y*y + z*z)`, and the raw
/// components are kept when the length is zero.
fn normalize(v: Vec3, zero: FpuF32) -> Vec3 {
    let sq0 = v[0] * v[0];
    let sq1 = v[1] * v[1];
    let sq2 = v[2] * v[2];
    let sum = sq0 + sq1;
    let sum = sum + sq2;
    let len = sum.sqrt();
    if len.eq_s(zero) {
        v
    } else {
        let inv = FpuF32::ONE.div(len);
        let z = v[2] * inv;
        let x = v[0] * inv;
        let y = v[1] * inv;
        [x, y, z]
    }
}

/// `lq` / `sq`: the low four address bits are ignored.
fn read_row(c: &mut Cpu, at: u32) -> Row {
    let q = c.bus.read128(at);
    [
        VuF32(q as u32),
        VuF32((q >> 32) as u32),
        VuF32((q >> 64) as u32),
        VuF32((q >> 96) as u32),
    ]
}

fn write_row(c: &mut Cpu, at: u32, r: Row) {
    let q =
        (r[0].0 as u128) | (r[1].0 as u128) << 32 | (r[2].0 as u128) << 64 | (r[3].0 as u128) << 96;
    c.bus.write128(at, q);
}

fn read_mat(c: &mut Cpu, at: u32) -> Mat {
    [
        read_row(c, at),
        read_row(c, at.wrapping_add(0x10)),
        read_row(c, at.wrapping_add(0x20)),
        read_row(c, at.wrapping_add(0x30)),
    ]
}

fn write_mat(c: &mut Cpu, at: u32, m: Mat) {
    for (k, row) in m.into_iter().enumerate() {
        write_row(c, at.wrapping_add(0x10 * k as u32), row);
    }
}

/// The old `transform_matrix(a, b, out)`: each row of `b` weights the rows of `a` with the VU0
/// `mula` / `madda` / `madda` / `madd` operation order (`b * a` in row-major order).
fn row_combine(rows: Mat, v: Row) -> Row {
    std::array::from_fn(|l| {
        let acc = rows[0][l] * v[0];
        let acc = VuF32::madd(acc, rows[1][l], v[1]);
        let acc = VuF32::madd(acc, rows[2][l], v[2]);
        VuF32::madd(acc, rows[3][l], v[3])
    })
}

fn transform_matrix(a: Mat, b: Mat) -> Mat {
    std::array::from_fn(|k| row_combine(a, b[k]))
}

fn read_words(c: &mut Cpu, at: u32) -> [u32; 4] {
    let q = c.bus.read128(at);
    [
        q as u32,
        (q >> 32) as u32,
        (q >> 64) as u32,
        (q >> 96) as u32,
    ]
}

fn write_words(c: &mut Cpu, at: u32, w: [u32; 4]) {
    let q = (w[0] as u128) | (w[1] as u128) << 32 | (w[2] as u128) << 64 | (w[3] as u128) << 96;
    c.bus.write128(at, q);
}

/// Transpose a 4x4 word matrix in place, as the old MMI shuffle did (all four rows are read
/// before any is written).
fn transpose(c: &mut Cpu, at: u32) {
    let r0 = read_words(c, at);
    let r1 = read_words(c, at.wrapping_add(0x10));
    let r2 = read_words(c, at.wrapping_add(0x20));
    let r3 = read_words(c, at.wrapping_add(0x30));
    let rows = [r0, r1, r2, r3];
    let cols: [[u32; 4]; 4] =
        std::array::from_fn(|i| [rows[0][i], rows[1][i], rows[2][i], rows[3][i]]);
    for (i, col) in cols.into_iter().enumerate() {
        write_words(c, at.wrapping_add(0x10 * i as u32), col);
    }
}

// --- BoaderShadow_ComputeProjection. -----------------------------------------------------------

/// `void BoaderShadow_ComputeProjection(void* obj, Vec3* reference, Vec3* b, Vec3* dir,
/// Mat4* bones, int f)` (0x374d00): build the shadow's orthonormal basis, transform the six
/// bone rows into it and take their x/y bounds, build the projection/view/bones matrices by
/// multiplying the light basis with three scratch transforms, transpose them and write the
/// depth/scale vectors. `bones` arrives in `t0`; the sixth argument in `t1` is overwritten by
/// `obj` in the old body and never read.
pub fn boader_shadow_compute_projection(
    c: &mut Cpu,
    obj: u32,
    reference: u32,
    b_ptr: u32,
    dir_ptr: u32,
    bones: u32,
) {
    // Normalise `b` and `dir` into their object fields.
    let b = normalize(read_vec3(c, b_ptr), FpuF32::ZERO);
    write_vec3(c, obj.wrapping_add(VEC_B), b);
    let d = normalize(read_vec3(c, dir_ptr), FpuF32::ZERO);
    write_vec3(c, obj.wrapping_add(DIR), d);

    // Copy the reference vector `a` into the object and compute `(-dir) . a`.
    let a = read_vec3(c, reference);
    write_vec3(c, obj.wrapping_add(VEC_A), a);
    let dir_at = obj.wrapping_add(DIR);
    let dir_v = read_vec3(c, dir_at);
    let neg_dir = [-dir_v[0], -dir_v[1], -dir_v[2]];
    let dot = {
        let va = read_vec3(c, obj.wrapping_add(VEC_A));
        let p0 = neg_dir[0] * va[0];
        let p1 = neg_dir[1] * va[1];
        let p2 = neg_dir[2] * va[2];
        (p0 + p1) + p2
    };
    let b_x0 = rdf(c, obj.wrapping_add(VEC_B));
    let differs = !b_x0.eq_s(dir_v[0]);
    wrf(c, obj.wrapping_add(DOT), dot);
    let mut parallel_dir = false;
    if !differs {
        let by = rdf(c, obj.wrapping_add(VEC_B + 4));
        if by.eq_s(dir_v[1]) {
            let bz = rdf(c, obj.wrapping_add(VEC_B + 8));
            if bz.eq_s(dir_v[2]) {
                parallel_dir = true;
            }
        }
    }

    // If `b` is parallel to `dir`, or to `-dir`, keep it unchanged (bias flag true); otherwise
    // test the antiparallel case and, when parallel to neither, bias `b.x` by the global.
    let mut bias_b = false;
    let mut bias_x = FpuF32::ZERO;
    if parallel_dir {
        bias_x = rdf(c, obj.wrapping_add(VEC_B));
        bias_b = true;
    } else {
        let d = read_vec3(c, dir_at);
        let neg_d = [-d[0], -d[1], -d[2]];
        let bx = rdf(c, obj.wrapping_add(VEC_B));
        let different = !bx.eq_s(neg_d[0]);
        let mut parallel_neg = false;
        if !different {
            let by = rdf(c, obj.wrapping_add(VEC_B + 4));
            if by.eq_s(neg_d[1]) {
                let bz = rdf(c, obj.wrapping_add(VEC_B + 8));
                if bz.eq_s(neg_d[2]) {
                    parallel_neg = true;
                }
            }
        }
        if parallel_neg {
            bias_x = rdf(c, obj.wrapping_add(VEC_B));
            bias_b = true;
        }
    }
    if bias_b {
        let global = rdf(c, (c.g[GP][0] as u32).wrapping_sub(GP_BIAS));
        bias_x = bias_x + global;
        wrf(c, obj.wrapping_add(VEC_B), bias_x);
    }

    // First cross product: `b x dir`, normalised into MAT_C.
    let dir_x = rdf(c, dir_at);
    let dir_y = rdf(c, dir_at.wrapping_add(4));
    let dir_z = rdf(c, obj.wrapping_add(DIR + 8));
    let b_x = rdf(c, obj.wrapping_add(VEC_B));
    let b_y = rdf(c, obj.wrapping_add(VEC_B + 4));
    let b_z = rdf(c, obj.wrapping_add(VEC_B + 8));
    let cross = [
        (b_y * dir_z) - (b_z * dir_y),
        (b_z * dir_x) - (b_x * dir_z),
        (b_x * dir_y) - (b_y * dir_x),
    ];
    let mat_c = normalize(cross, FpuF32::ZERO);
    write_vec3(c, obj.wrapping_add(MAT_C), mat_c);

    // Second cross product: `dir x MAT_C`, normalised into MAT_B.
    let c_x = rdf(c, obj.wrapping_add(MAT_C));
    let c_y = rdf(c, obj.wrapping_add(MAT_C + 4));
    let c_z = rdf(c, obj.wrapping_add(MAT_C + 8));
    let dir_x2 = rdf(c, dir_at);
    let dir_y2 = rdf(c, obj.wrapping_add(DIR + 4));
    let dir_z2 = rdf(c, obj.wrapping_add(DIR + 8));
    let cross2 = [
        (dir_y2 * c_z) - (dir_z2 * c_y),
        (dir_z2 * c_x) - (dir_x2 * c_z),
        (dir_x2 * c_y) - (dir_y2 * c_x),
    ];
    let mat_b = normalize(cross2, FpuF32::ZERO);
    write_vec3(c, obj.wrapping_add(MAT_B), mat_b);

    // Light basis rows: C, B, dir with the reference-vector dot translations.
    let a_x = rdf(c, obj.wrapping_add(VEC_A));
    let a_y = rdf(c, obj.wrapping_add(VEC_A + 4));
    let a_z = rdf(c, obj.wrapping_add(VEC_A + 8));
    let c_x2 = rdf(c, obj.wrapping_add(MAT_C));
    let c_y2 = rdf(c, obj.wrapping_add(MAT_C + 4));
    let c_z2 = rdf(c, obj.wrapping_add(MAT_C + 8));
    let b_x2 = rdf(c, obj.wrapping_add(MAT_B));
    let b_y2 = rdf(c, obj.wrapping_add(MAT_B + 4));
    let b_z2 = rdf(c, obj.wrapping_add(MAT_B + 8));
    let dir_x3 = rdf(c, obj.wrapping_add(DIR));
    let dir_y3 = rdf(c, obj.wrapping_add(DIR + 4));
    let dir_z3 = rdf(c, obj.wrapping_add(DIR + 8));
    let dot_a_c = {
        let p0 = a_x * c_x2;
        let p1 = a_y * c_y2;
        let sum = p0 + p1;
        let p2 = a_z * c_z2;
        sum + p2
    };
    let dot_a_b = {
        let p0 = a_x * b_x2;
        let p1 = a_y * b_y2;
        let sum = p0 + p1;
        let p2 = a_z * b_z2;
        sum + p2
    };
    let dot_a_dir = {
        let p0 = a_x * dir_x3;
        let p1 = a_y * dir_y3;
        let sum = p0 + p1;
        let p2 = a_z * dir_z3;
        sum + p2
    };
    wrf(c, obj.wrapping_add(LIGHT), c_x2);
    wrf(c, obj.wrapping_add(LIGHT + 0x04), c_y2);
    wrf(c, obj.wrapping_add(LIGHT + 0x08), c_z2);
    wrf(c, obj.wrapping_add(LIGHT + 0x0c), -dot_a_c);
    wrf(c, obj.wrapping_add(LIGHT + 0x10), b_x2);
    wrf(c, obj.wrapping_add(LIGHT + 0x14), b_y2);
    wrf(c, obj.wrapping_add(LIGHT + 0x18), b_z2);
    wrf(c, obj.wrapping_add(LIGHT + 0x1c), -dot_a_b);
    wrf(c, obj.wrapping_add(LIGHT + 0x20), dir_x3);
    wrf(c, obj.wrapping_add(LIGHT + 0x24), dir_y3);
    wrf(c, obj.wrapping_add(LIGHT + 0x28), dir_z3);
    wrf(c, obj.wrapping_add(LIGHT + 0x2c), -dot_a_dir);
    c.sw(obj.wrapping_add(LIGHT + 0x30), 0);
    c.sw(obj.wrapping_add(LIGHT + 0x34), 0);
    c.sw(obj.wrapping_add(LIGHT + 0x38), 0);
    wrf(c, obj.wrapping_add(LIGHT + 0x3c), FpuF32::ONE);

    // Six bone rows: transform into the basis and accumulate the x/y/z bounds.
    let bound_high = rdf(c, BOUND_HIGH);
    let bound_low = rdf(c, BOUND_LOW);
    let mut min_x = bound_high;
    let mut max_x = bound_low;
    let mut min_y = bound_high;
    let mut max_y = bound_low;
    let mut min_z = bound_high;
    let mut max_z = bound_low;
    let neg_dot_c = -dot_a_c;
    let neg_dot_b = -dot_a_b;
    let neg_dot_dir = -dot_a_dir;
    for i in 0..6u32 {
        let idx = rd32(c, obj.wrapping_add(BONE_INDEX + 4 * i));
        // Row 3 (the position) of the bone's matrix, in the typed bone matrix array.
        let row = match record::<16>(c, bones, idx) {
            Some(m) => [m[12], m[13], m[14], m[15]],
            None => {
                (c.hooks.fatal)(
                    c,
                    COMPUTE_PROJECTION_ENTRY,
                    "BoaderShadow_ComputeProjection: bone matrix array missing or bone past its block",
                );
                [0; 4]
            }
        };
        let r0 = FpuF32(row[0]);
        let r1 = FpuF32(row[1]);
        let r2 = FpuF32(row[2]);
        let r3 = FpuF32(row[3]);
        let res_x = {
            let p0 = r0 * c_x2;
            let p1 = r1 * c_y2;
            let sum = p0 + p1;
            let p2 = r2 * c_z2;
            let sum = sum + p2;
            let p3 = r3 * neg_dot_c;
            sum + p3
        };
        let res_y = {
            let p0 = r0 * b_x2;
            let p1 = r1 * b_y2;
            let sum = p0 + p1;
            let p2 = r2 * b_z2;
            let sum = sum + p2;
            let p3 = r3 * neg_dot_b;
            sum + p3
        };
        let res_z = {
            let p0 = r0 * dir_x3;
            let p1 = r1 * dir_y3;
            let sum = p0 + p1;
            let p2 = r2 * dir_z3;
            let sum = sum + p2;
            let p3 = r3 * neg_dot_dir;
            sum + p3
        };
        if res_x.lt(min_x) {
            min_x = res_x;
        }
        if max_x.lt(res_x) {
            max_x = res_x;
        }
        if res_y.lt(min_y) {
            min_y = res_y;
        }
        if max_y.lt(res_y) {
            max_y = res_y;
        }
        if res_z.lt(min_z) {
            min_z = res_z;
        }
        if max_z.lt(res_z) {
            max_z = res_z;
        }
        if i < 5 && event_due(c) {
            deliver_event_here(c, GATHER_HEAD);
        }
    }

    // Epilogue: the four bound words and the first scratch transform (projection matrix).
    let seventy = FpuF32(0x428c_0000);
    let gp = c.g[GP][0] as u32;
    let depth_a = rdf(c, gp.wrapping_sub(GP_DEPTH_A));
    let depth_b = rdf(c, gp.wrapping_sub(GP_DEPTH_B));
    let y_max70 = max_y + seventy;
    let x_min70 = min_x - seventy;
    let x_max70 = max_x + seventy;
    let y_min70 = min_y - seventy;
    wrf(c, obj.wrapping_add(BOUND_YMAX), y_max70);
    wrf(c, obj.wrapping_add(BOUND_XMAX), x_max70);
    wrf(c, obj.wrapping_add(BOUND_XMIN), x_min70);
    wrf(c, obj.wrapping_add(BOUND_YMIN), y_min70);
    let two = FpuF32(0x4000_0000);
    let one = FpuF32::ONE;
    let sum_x = x_max70 + x_min70;
    let sum_y = y_max70 + y_min70;
    let span_x = x_max70 - x_min70;
    let span_y = y_max70 - y_min70;
    let off_x = (-sum_x).div(span_x);
    let off_y = (-sum_y).div(span_y);
    let scale_x = two.div(span_x);
    let scale_y = two.div(span_y);
    let scratch1: Mat = [
        [VuF32(scale_x.0), VuF32::ZERO, VuF32::ZERO, VuF32(off_x.0)],
        [VuF32::ZERO, VuF32(scale_y.0), VuF32::ZERO, VuF32(off_y.0)],
        [VuF32::ZERO, VuF32::ZERO, VuF32(depth_a.0), VuF32(depth_b.0)],
        [VuF32::ZERO, VuF32::ZERO, VuF32::ZERO, VuF32::ONE],
    ];
    let light = read_mat(c, obj.wrapping_add(LIGHT));
    write_mat(
        c,
        obj.wrapping_add(PROJECTION),
        transform_matrix(light, scratch1),
    );

    // Second scratch transform (view matrix), built from the bound words.
    let y_min70_r = rdf(c, obj.wrapping_add(BOUND_YMIN));
    let y_max70_r = rdf(c, obj.wrapping_add(BOUND_YMAX));
    let x_min70_r = rdf(c, obj.wrapping_add(BOUND_XMIN));
    let x_max70_r = rdf(c, obj.wrapping_add(BOUND_XMAX));
    let span_y2 = y_max70_r - y_min70_r;
    let neg_x_min2 = -x_min70_r;
    let minus_one = FpuF32(0xbf80_0000);
    let span_x2 = x_max70_r - x_min70_r;
    let off_y2 = y_min70_r.div(span_y2);
    let scale_neg_y2 = minus_one.div(span_y2);
    let neg_x2 = neg_x_min2.div(span_x2);
    let scale_x2 = one.div(span_x2);
    let off_y2b = off_y2 + one;
    let scratch2: Mat = [
        [VuF32(scale_x2.0), VuF32::ZERO, VuF32::ZERO, VuF32(neg_x2.0)],
        [
            VuF32::ZERO,
            VuF32(scale_neg_y2.0),
            VuF32::ZERO,
            VuF32(off_y2b.0),
        ],
        [VuF32::ZERO, VuF32::ZERO, VuF32::ZERO, VuF32::ONE],
        [VuF32::ZERO, VuF32::ZERO, VuF32::ZERO, VuF32::ONE],
    ];
    let light2 = read_mat(c, obj.wrapping_add(LIGHT));
    write_mat(
        c,
        obj.wrapping_add(VIEW),
        transform_matrix(light2, scratch2),
    );

    // Third scratch transform (bones matrix), built from the bound words.
    let b40 = rdf(c, obj.wrapping_add(BOUND_XMIN));
    let b44 = rdf(c, obj.wrapping_add(BOUND_XMAX));
    let b48 = rdf(c, obj.wrapping_add(BOUND_YMAX));
    let b4c = rdf(c, obj.wrapping_add(BOUND_YMIN));
    let sum_x3 = b44 + b40;
    let span_x3 = b44 - b40;
    let minus_two = FpuF32(0xc000_0000);
    let sum_y3 = b48 + b4c;
    let span_y3 = b48 - b4c;
    let neg_sum_x3 = -sum_x3;
    let scale_x3 = two.div(span_x3);
    let off_y3 = sum_y3.div(span_y3);
    let off_x3 = neg_sum_x3.div(span_x3);
    let scale_y3 = minus_two.div(span_y3);
    let scratch3: Mat = [
        [VuF32(scale_x3.0), VuF32::ZERO, VuF32::ZERO, VuF32(off_x3.0)],
        [VuF32::ZERO, VuF32(scale_y3.0), VuF32::ZERO, VuF32(off_y3.0)],
        [VuF32::ZERO, VuF32::ZERO, VuF32::ZERO, VuF32::ONE],
        [VuF32::ZERO, VuF32::ZERO, VuF32::ZERO, VuF32::ONE],
    ];
    let light3 = read_mat(c, obj.wrapping_add(LIGHT));
    write_mat(
        c,
        obj.wrapping_add(BONES),
        transform_matrix(light3, scratch3),
    );

    // Texture scale/depth vectors.
    let width = FpuF32::from_i32(rd32(c, obj.wrapping_add(TEX_WIDTH)) as i32);
    let half = FpuF32(0x3f00_0000);
    let height = FpuF32::from_i32(rd32(c, obj.wrapping_add(TEX_HEIGHT)) as i32);
    let two_thousand = FpuF32(0x4500_0000);
    c.sw(obj.wrapping_add(EXTENT + 0x0c), 0);
    let width_half = width * half;
    wrf(c, obj.wrapping_add(EXTENT + 0x04), two_thousand);
    let height_half = height * half;
    c.sw(obj.wrapping_add(DEPTH), 0);
    c.sw(obj.wrapping_add(DEPTH + 0x04), 0);
    wrf(c, obj.wrapping_add(SCALE), width_half);
    wrf(c, obj.wrapping_add(SCALE + 0x04), height_half);
    wrf(c, obj.wrapping_add(EXTENT), two_thousand);
    c.sw(obj.wrapping_add(EXTENT + 0x08), 0);

    // Transpose the projection, bones and view matrices in place.
    transpose(c, obj.wrapping_add(PROJECTION));
    transpose(c, obj.wrapping_add(BONES));
    transpose(c, obj.wrapping_add(VIEW));
}

// --- Adapter. ----------------------------------------------------------------------------------

fn a_boader_shadow_compute_projection(c: &mut Cpu) {
    adapt(c, e_boader_shadow_compute_projection)
}

fn e_boader_shadow_compute_projection(c: &mut Cpu, a: &Args) -> Done {
    boader_shadow_compute_projection(c, a.w(0), a.w(1), a.w(2), a.w(3), a.w(4));
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, adapter, name).
/// BoaderShadow_ComputeProjection called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_boader_shadow_compute_projection(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
    x4: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00374d00;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_boader_shadow_compute_projection)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3, x4]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            x0 as u64, x1 as u64, x2 as u64, x3 as u64, x4 as u64, 0, 0, 0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::T0][0] = ssx3_ee_rt::cpu::sx(x4);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        boader_shadow_compute_projection(c, x0, x1, x2, x3, x4);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[(
    0x0037_4d00,
    a_boader_shadow_compute_projection,
    "BoaderShadow_ComputeProjection",
)];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes;
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n25/gates.tsv` row `particle_2`).
    const GATE: u32 = DATA + 0x38b0;
    const MAGIC: u32 = 0x5e25_001c;

    /// Private fixture range: `DATA + 0xdc_0000 .. DATA + 0xe0_0000`.
    const BASE: u32 = DATA + 0xdc_0000;
    const OBJ: u32 = BASE;
    const REF: u32 = BASE + 0x1000;
    const B_VEC: u32 = BASE + 0x1100;
    const DIR_VEC: u32 = BASE + 0x1200;
    const BONE_TABLE: u32 = BASE + 0x2000;

    const ONE: u32 = 0x3f80_0000;
    const NEG_ONE: u32 = 0xbf80_0000;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put_vec3(c: &mut Cpu, a: u32, v: [u32; 3]) {
        for (i, w) in v.into_iter().enumerate() {
            put32(c, a.wrapping_add(4 * i as u32), w);
        }
    }

    fn high_bits(r: &mut Rng, seed: u32) -> u64 {
        match seed % 4 {
            0 => 0,
            1 => 0xdead_beef_0000_0000,
            2 => 0xffff_ffff_0000_0000,
            _ => ((r.next_u32() as u64) << 32) & 0xffff_ffff_0000_0000,
        }
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write32(GATE, MAGIC);
        // Read-only constants the old body loads by absolute / gp-relative address.
        put32(c, BOUND_HIGH, 0x7f7f_ffff);
        put32(c, BOUND_LOW, 0xff7f_ffff);
        put32(c, GAME_GP.wrapping_sub(GP_BIAS), 0x3c23_d70a);
        put32(c, GAME_GP.wrapping_sub(GP_DEPTH_A), 0x3a2e_d229);
        put32(c, GAME_GP.wrapping_sub(GP_DEPTH_B), 0xbf80_15da);
        r
    }

    /// `BoaderShadow_ComputeProjection` boundary. The 16 seed classes cover: zero-length `b`
    /// and `dir` normalisations; `b == dir` (x differ, x equal/y differ, x/y equal/z differ, all
    /// equal -> v0 set); `b == -dir` (x differ, x equal/y differ, x/y equal/z differ, all equal
    /// -> v0 set); the bias path (`gp-0x27f8` added to `b.x`) and its skip; zero and non-zero
    /// first/second cross products; and both outcomes of all six min/max comparisons (class 1
    /// uses `a = 0`, `b = +x`, `dir = +y`, which makes the gather output each bone row's own
    /// components, with rows 0, 5, -5, 5, -5, 0 so every min/max update and skip is reached).
    /// Class 15 varies all inputs with `edge_f32`. The loop back-edge event check is not reached
    /// at 60 Hz (cycle budget far above one call).
    #[test]
    fn boader_shadow_compute_projection_boundary() {
        fakes::boundary_mapped(
            a_boader_shadow_compute_projection,
            192,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0037_4d00);
                fill(c, &mut r, OBJ, 0x1a0 / 4);
                // Six bone indices in the object, pointing into the fixture table.
                for i in 0..6u32 {
                    put32(c, OBJ + BONE_INDEX + 4 * i, i);
                }
                let kind = seed % 16;
                let (a_v, b_v, d_v) = match kind {
                    0 => ([0, 0, 0], [0, 0, 0], [0, 0, 0]),
                    1 => ([0, 0, 0], [ONE, 0, 0], [0, ONE, 0]),
                    2 => (
                        [r.edge_f32(), r.edge_f32(), r.edge_f32()],
                        [ONE, 0, 0],
                        [ONE, 0, 0],
                    ),
                    3 => (
                        [r.edge_f32(), r.edge_f32(), r.edge_f32()],
                        [NEG_ONE, 0, 0],
                        [ONE, 0, 0],
                    ),
                    4 => (
                        [r.edge_f32(), r.edge_f32(), r.edge_f32()],
                        [ONE, ONE, 0],
                        [ONE, 0, ONE],
                    ),
                    5 => (
                        [r.edge_f32(), r.edge_f32(), r.edge_f32()],
                        [ONE, ONE, ONE],
                        [ONE, ONE, NEG_ONE],
                    ),
                    6 => (
                        [r.edge_f32(), r.edge_f32(), r.edge_f32()],
                        [ONE, ONE, 0],
                        [NEG_ONE, 0, ONE],
                    ),
                    7 => (
                        [r.edge_f32(), r.edge_f32(), r.edge_f32()],
                        [ONE, ONE, ONE],
                        [NEG_ONE, NEG_ONE, ONE],
                    ),
                    8 => (
                        [r.edge_f32(), r.edge_f32(), r.edge_f32()],
                        [0, 0, 0],
                        [ONE, 0, 0],
                    ),
                    9 => (
                        [r.edge_f32(), r.edge_f32(), r.edge_f32()],
                        [ONE, 0, 0],
                        [0, 0, 0],
                    ),
                    10 => (
                        [r.edge_f32(), r.edge_f32(), r.edge_f32()],
                        [0, ONE, 0],
                        [0, ONE, 0],
                    ),
                    11 => (
                        [r.edge_f32(), r.edge_f32(), r.edge_f32()],
                        [0, ONE, 0],
                        [0, 0, ONE],
                    ),
                    _ => (
                        [r.edge_f32(), r.edge_f32(), r.edge_f32()],
                        [r.edge_f32(), r.edge_f32(), r.edge_f32()],
                        [r.edge_f32(), r.edge_f32(), r.edge_f32()],
                    ),
                };
                put_vec3(c, REF, a_v);
                put_vec3(c, B_VEC, b_v);
                put_vec3(c, DIR_VEC, d_v);

                // Bone rows (read at entry + 0x30): the table is the model's bone matrix array.
                c.note_block(BONE_TABLE, 6 * 0x40);
                if kind == 1 {
                    const ROW: [f32; 6] = [0.0, 5.0, -5.0, 5.0, -5.0, 0.0];
                    for (i, t) in ROW.into_iter().enumerate() {
                        let bits = t.to_bits();
                        let row = BONE_TABLE + i as u32 * 0x40 + 0x30;
                        put32(c, row, bits);
                        put32(c, row + 4, bits);
                        put32(c, row + 8, bits);
                        put32(c, row + 12, 0);
                    }
                } else {
                    for i in 0..6u32 {
                        let row = BONE_TABLE + i * 0x40 + 0x30;
                        for j in 0..4u32 {
                            put32(c, row + 4 * j, r.edge_f32());
                        }
                    }
                }

                // Texture size inputs at +0x174/+0x178.
                let width = match seed % 4 {
                    0 => 0x80,
                    1 => 0x8000_0000,
                    2 => 0xffff_ffff,
                    _ => r.next_u32(),
                };
                let height = match (seed / 4) % 4 {
                    0 => 0x80,
                    1 => 0x8000_0000,
                    2 => 0xffff_ffff,
                    _ => r.next_u32(),
                };
                put32(c, OBJ + TEX_WIDTH, width);
                put32(c, OBJ + TEX_HEIGHT, height);

                c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | REF as u64;
                c.g[A2][0] = high_bits(&mut r, seed / 3) | B_VEC as u64;
                c.g[A3][0] = high_bits(&mut r, seed / 4) | DIR_VEC as u64;
                c.g[T0][0] = high_bits(&mut r, seed / 5) | BONE_TABLE as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }
}
