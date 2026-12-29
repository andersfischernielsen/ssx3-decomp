//! `src/camera/trigger/cameratriggerman.cpp`, native (cluster n32, list
//! `list-n32-camera-cameratriggerman-3`): the line bound object's world-space endpoints,
//! `CameraLineBoundObj_GetWorldStart` (0x170240) and `CameraLineBoundObj_GetWorldEnd`
//! (0x1707b0).
//!
//! The line bound object stays in guest RAM where the register-level camera code still reads
//! it, through named offsets: position (`+0`), the three Euler angles (`+0xc`, `+0x10`,
//! `+0x14`), scale (`+0x18`), and the local start / end points (`+0x2c`, `+0x38`). The identity
//! matrix and the three axis vectors at `0x4ff1a0` / `0x4ff140` / `0x4ff150` / `0x4ff160` are
//! read from guest memory. The three `Math_SinCos` calls stay `gcall`s by address, with their
//! sine / cosine output words lent guest memory (`scratch::lend`), read back once.
//!
//! Floats: FPU arithmetic goes through [`FpuF32`] in the old operation order, and the VU0
//! matrix / vector macro code (translation, the three axis rotations, the column scale and the
//! final point transform) through [`VuF32`] lane by lane in the old instruction order. `f12`
//! is written with each angle before its `Math_SinCos` call and `f12` / `f13` keep the
//! `sin * axis.x` / `sin * axis.z` products each rotation matrix build leaves behind; the
//! stale `f13` of one rotation reaches the next `Math_SinCos` call, as in the old body.
//!
//! Both functions return the whole incoming `out` pointer (all 64 bits), as the old bodies
//! move their saved `a0` into `v0`.
//!
//! Not reproduced on purpose: cycle charges, stack frames, VU0 register / accumulator leftovers, FCC leftovers, the return addresses of the trig calls,
//! and the stale argument registers (`a2` / `a3`) the callee does not read. Kernel services:
//! none.

use crate::abi::{arg, arg64};
use crate::call::{Unwound, gcall};
use crate::ps2f::{FpuF32, VuF32};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::{RA, V0};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::scratch::lend;

type R<T> = Result<T, Unwound>;

/// Four VU lanes (x, y, z, w).
type V4 = [VuF32; 4];

// --- Guest functions still called by address. ------------------------------------------------

/// `Math_SinCos(float* sin, float* cos, float angle)` (angle in `f12`).
const MATH_SIN_COS: u32 = 0x0031_be50;

// --- Guest data. -------------------------------------------------------------------------------

/// The identity matrix (`t4mat_Identity`) and the three rotation axes.
const IDENTITY_MAT: u32 = 0x004f_f1a0;
const AXIS_X: u32 = 0x004f_f140;
const AXIS_Z: u32 = 0x004f_f150;
const AXIS_Y: u32 = 0x004f_f160;

// The bound object's fields (the `cCTObject` base and the line's two local points).
const LINE_POS: u32 = 0x0;
const LINE_ROT_0: u32 = 0xc;
const LINE_ROT_1: u32 = 0x10;
const LINE_ROT_2: u32 = 0x14;
const LINE_SIZE: u32 = 0x18;
const LINE_START: u32 = 0x2c;
const LINE_END: u32 = 0x38;

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn rdf(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(rd32(c, a))
}

/// A VU result as an FPU value and back.
fn vu(f: FpuF32) -> VuF32 {
    VuF32(f.0)
}

/// A quadword (`lq` / `lqc2`: the low four address bits are ignored).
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

/// `mula` / `madda` / `madd` with the broadcast lanes of `v`: `rows[0] * v.x + rows[1] * v.y +
/// rows[2] * v.z + rows[3] * v.w`, lane by lane.
fn vecmat(rows: &[V4; 4], v: V4) -> V4 {
    let mut out = [VuF32::ZERO; 4];
    for (i, o) in out.iter_mut().enumerate() {
        let acc = rows[0][i] * v[0];
        let acc = VuF32::madd(acc, rows[1][i], v[1]);
        let acc = VuF32::madd(acc, rows[2][i], v[2]);
        *o = VuF32::madd(acc, rows[3][i], v[3]);
    }
    out
}

/// `m = m * rot`, each result row `vecmat(m, rot[row])`.
fn rotate_matrix(m: &[V4; 4], rot: &[V4; 4]) -> [V4; 4] {
    [
        vecmat(m, rot[0]),
        vecmat(m, rot[1]),
        vecmat(m, rot[2]),
        vecmat(m, rot[3]),
    ]
}

/// The Rodrigues matrix of an axis and `sin` / `cos`, with the `f12` / `f13` products the old
/// rotation matrix build leaves behind (`sin * ax`, `sin * az`).
struct Rotation {
    rows: [V4; 4],
    f12: FpuF32,
    f13: FpuF32,
}

fn axis_angle_rows(axis: [FpuF32; 3], sin: FpuF32, cos: FpuF32) -> Rotation {
    let [ax, ay, az] = axis;
    let t = FpuF32::ONE - cos;
    let t_ax = t * ax;
    let t_ay = t * ay;
    let t_az = t * az;
    let s_ax = sin * ax;
    let s_ay = sin * ay;
    let s_az = sin * az;
    let r00 = t_ax * ax + cos;
    let r01 = t_ay * ax - s_az;
    let r02 = t_az * ax + s_ay;
    let r10 = t_ax * ay + s_az;
    let r11 = t_ay * ay + cos;
    let r12 = t_az * ay - s_ax;
    let r20 = t_ax * az - s_ay;
    let r21 = t_ay * az + s_ax;
    let r22 = t_az * az + cos;
    let z = VuF32::ZERO;
    Rotation {
        rows: [
            [vu(r00), vu(r01), vu(r02), z],
            [vu(r10), vu(r11), vu(r12), z],
            [vu(r20), vu(r21), vu(r22), z],
            [z, z, z, VuF32::ONE],
        ],
        f12: s_ax,
        f13: s_az,
    }
}

/// One rotation step: `Math_SinCos` of the bound angle at `bound + angle_off` (its sine and
/// cosine come back through two lent guest words, read once), the axis-angle matrix about
/// `axis_addr`, and `m = m * rot`.
fn rotate_axis(c: &mut Cpu, m: &mut [V4; 4], bound: u32, angle_off: u32, axis_addr: u32) -> R<()> {
    let angle = rdf(c, bound + angle_off);
    c.f[12] = angle.0;
    let (sin, cos) = lend(c, 0x10, |c, at| -> R<(FpuF32, FpuF32)> {
        gcall(c, MATH_SIN_COS, [at, at + 4])?;
        Ok((rdf(c, at), rdf(c, at + 4)))
    })?;
    let axis = [
        rdf(c, axis_addr),
        rdf(c, axis_addr + 4),
        rdf(c, axis_addr + 8),
    ];
    let rot = axis_angle_rows(axis, sin, cos);
    c.f[12] = rot.f12.0;
    c.f[13] = rot.f13.0;
    let updated = rotate_matrix(m, &rot.rows);
    *m = updated;
    Ok(())
}

/// Shared body of the two endpoints: build the bound's transform (translation, then rotations
/// about X, Z and Y, then a non-uniform scale) and transform the local point at `point` into
/// world space at `out`. Returns `out` whole (all 64 bits).
fn camera_line_bound_world(c: &mut Cpu, out: u64, bound: u32, point: u32) -> R<u64> {
    let mut m = [
        rdq(c, IDENTITY_MAT),
        rdq(c, IDENTITY_MAT + 0x10),
        rdq(c, IDENTITY_MAT + 0x20),
        rdq(c, IDENTITY_MAT + 0x30),
    ];

    // Translation: (x, y, z, 1) from the bound's first three words.
    let translation = [
        VuF32(rd32(c, bound + LINE_POS)),
        VuF32(rd32(c, bound + LINE_POS + 4)),
        VuF32(rd32(c, bound + LINE_POS + 8)),
        VuF32::ONE,
    ];
    m[3] = vecmat(&m, translation);

    rotate_axis(c, &mut m, bound, LINE_ROT_1, AXIS_X)?;
    rotate_axis(c, &mut m, bound, LINE_ROT_2, AXIS_Z)?;
    rotate_axis(c, &mut m, bound, LINE_ROT_0, AXIS_Y)?;

    // Scale: (sx, sy, sz, 1) multiplies the matrix columns.
    let scale = [
        VuF32(rd32(c, bound + LINE_SIZE)),
        VuF32(rd32(c, bound + LINE_SIZE + 4)),
        VuF32(rd32(c, bound + LINE_SIZE + 8)),
        VuF32::ONE,
    ];
    for (i, row) in m.iter_mut().enumerate() {
        let s = scale[i];
        for lane in row.iter_mut() {
            *lane = *lane * s;
        }
    }

    // Transform the local point (x, y, z, 1) and write the result to `out`.
    let local = [
        VuF32(rd32(c, bound + point)),
        VuF32(rd32(c, bound + point + 4)),
        VuF32(rd32(c, bound + point + 8)),
        VuF32::ONE,
    ];
    let world = vecmat(&m, local);
    wrq(c, out as u32, world);
    Ok(out)
}

// --- CameraLineBoundObj_GetWorldStart / _GetWorldEnd. -----------------------------------------

/// `void CameraLineBoundObj_GetWorldStart(vec4* out, LineBound* bound)` (0x170240): the bound's
/// world-space start point (`bound + 0x2c`). Returns `out` whole.
pub fn camera_line_bound_world_start(c: &mut Cpu, out: u64, bound: u32) -> R<u64> {
    camera_line_bound_world(c, out, bound, LINE_START)
}

/// `void CameraLineBoundObj_GetWorldEnd(vec4* out, LineBound* bound)` (0x1707b0): the bound's
/// world-space end point (`bound + 0x38`). Returns `out` whole.
pub fn camera_line_bound_world_end(c: &mut Cpu, out: u64, bound: u32) -> R<u64> {
    camera_line_bound_world(c, out, bound, LINE_END)
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_camera_line_bound_world_start(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = camera_line_bound_world_start(c, arg64(c, 0), arg(c, 1));
    done_u64(c, ra, r);
}

fn a_camera_line_bound_world_end(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = camera_line_bound_world_end(c, arg64(c, 0), arg(c, 1));
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
/// CameraLineBoundObj_GetWorldStart called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_camera_line_bound_world_start(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00170240;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_camera_line_bound_world_start)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [ssx3_ee_rt::cpu::sx(x0), x1 as u64, 0, 0, 0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = camera_line_bound_world_start(c, ssx3_ee_rt::cpu::sx(x0), x1);
        done_u64(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// CameraLineBoundObj_GetWorldEnd called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_camera_line_bound_world_end(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x001707b0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_camera_line_bound_world_end)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [ssx3_ee_rt::cpu::sx(x0), x1 as u64, 0, 0, 0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = camera_line_bound_world_end(c, ssx3_ee_rt::cpu::sx(x0), x1);
        done_u64(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0017_0240,
        a_camera_line_bound_world_start,
        "CameraLineBoundObj_GetWorldStart",
    ),
    (
        0x0017_07b0,
        a_camera_line_bound_world_end,
        "CameraLineBoundObj_GetWorldEnd",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, Rng, put_vec};
    use ssx3_ee_rt::cpu::reg::{A0, A1};
    use ssx3_ee_rt::cpu::sx;

    const SEEDS: u32 = 64;
    /// This module's gate word and magic (`target/gate/native/n32/gates.tsv` row
    /// `cameratriggerman_3`).
    const GATE: u32 = DATA + 0x4890;
    const MAGIC: u32 = 0x5e32_001a;
    /// Private fixture range: `DATA + 0x174_0000 .. DATA + 0x178_0000`.
    const FIX: u32 = DATA + 0x174_0000;
    const RESULT: u32 = FIX;
    const BOUND: u32 = FIX + 0x100;
    const OUT: u32 = FIX + 0x200;

    const ENTRY_START: u32 = 0x0017_0240;
    const ENTRY_END: u32 = 0x0017_07b0;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn rf(r: &mut Rng) -> u32 {
        const V: [f32; 12] = [
            0.0, 0.5, 1.0, -1.0, 2.0, 100.0, -50.0, 0.25, 3.5, 300.0, 0.0078125, 127.0,
        ];
        V[(r.next_u32() as usize) % V.len()].to_bits()
    }

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    /// Gated fake for `Math_SinCos`: writes a deterministic sine / cosine pair derived from the
    /// angle in `f12`, and otherwise falls back to the real body.
    fn fake_math_sin_cos(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_math_sin_cos));
        }
        let x = FpuF32(c.f[12]);
        let sin = x * FpuF32(0x3f00_0000);
        let cos = x * FpuF32(0x3f00_0000) + FpuF32(0x3e80_0000);
        let s = c.g[A0][0] as u32;
        let co = c.g[A1][0] as u32;
        c.bus.write32(s, sin.0);
        c.bus.write32(co, cos.0);
        answer(c, 0);
    }

    fn arm(c: &mut Cpu) {
        hook(0x0031_be50, fake_math_sin_cos, prev_cell(fake_math_sin_cos));
        c.bus.write32(GATE, MAGIC);
    }

    fn store_v0(c: &mut Cpu) {
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn typed_start(c: &mut Cpu) {
        a_camera_line_bound_world_start(c);
        store_v0(c);
    }

    fn typed_end(c: &mut Cpu) {
        a_camera_line_bound_world_end(c);
        store_v0(c);
    }

    fn run(typed: fn(&mut Cpu), entry: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        fakes::boundary_mapped(
            typed,
            SEEDS,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
                c.pc = entry;
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// Fixture for both endpoints: random identity matrix, random axes (so every `f13`
    /// carry is nonzero), random bound fields (including both points), a random output quad,
    /// and random incoming `f12` / `f13`. `a0` carries a noncanonical high word to check the
    /// whole 64-bit return; `a1` is the bound.
    fn fixture(c: &mut Cpu, r: &mut Rng, seed: u32) {
        arm(c);
        for i in 0..4u32 {
            put_vec(c, IDENTITY_MAT + 0x10 * i, [rf(r), rf(r), rf(r), rf(r)]);
        }
        for base in [AXIS_X, AXIS_Z, AXIS_Y] {
            for i in 0..4u32 {
                put32(c, base + 4 * i, rf(r));
            }
        }
        for i in 0..0x44 / 4u32 {
            put32(c, BOUND + 4 * i, rf(r));
        }
        for i in 0..4u32 {
            put32(c, OUT + 4 * i, rf(r));
        }
        c.f[12] = rf(r);
        c.f[13] = rf(r);
        c.g[A0][0] = ((seed as u64 + 1) << 32) | OUT as u64;
        c.g[A1][0] = sx(BOUND);
    }

    /// `CameraLineBoundObj_GetWorldStart` against the generated body.
    ///
    /// Straight-line: translation, the three `Math_SinCos` rotations about `0x4ff140`,
    /// `0x4ff150` and `0x4ff160` (each rotation leaves `f12` / `f13` for the next call), the
    /// non-uniform scale, and the start point at `bound + 0x2c`. Branches reached: none.
    /// Unreached: the unwind checks after the three calls (the fake always returns).
    #[test]
    fn camera_line_bound_world_start_boundary() {
        run(typed_start, ENTRY_START, &|c, r, seed| fixture(c, r, seed));
    }

    /// `CameraLineBoundObj_GetWorldEnd` against the generated body.
    ///
    /// Straight-line: the same translation, three rotations and scale as the start point, and
    /// the end point at `bound + 0x38`. Branches reached: none. Unreached: the unwind checks
    /// after the three calls (the fake always returns).
    #[test]
    fn camera_line_bound_world_end_boundary() {
        run(typed_end, ENTRY_END, &|c, r, seed| fixture(c, r, seed));
    }
}
