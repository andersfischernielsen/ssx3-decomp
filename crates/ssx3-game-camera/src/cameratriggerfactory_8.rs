//! `src/camera/trigger/cameratriggerfactory.cpp`, native (cluster n32, list
//! `list-n32-camera-cameratriggerfactory-8`): `CameraBoxTrigger_ContainsPoint` (0x1728f8, the
//! reference's `cCTVolumeBox_containsPoint`) and `BoundedCameraAlgorithmBase_dtor` (0x1732b8).
//!
//! The box transform, point and slab-axis table stay in guest RAM through named offsets; the
//! axis table at `0x4c5480` and its guard `0x4a4dec` (`gp + 0x1cfc`) are written in the original
//! order on the first call. The two rotation calls to `Math_SinCos` are made by address.
//!
//! Floats: the Rodrigues rotations use [`FpuF32`] in the old FPU operation order; the matrix,
//! translation, subtraction and slab dot products use [`VuF32`] in the original VU0 instruction
//! order. The stale `f13` left by the first rotation is carried to the second `Math_SinCos` call.
//! The box's `q.w` is forced to 1.0 before the slab planes are formed.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames (the `Math_SinCos` result words are
//! lent guest memory, `scratch::lend`), VU0 register/accumulator leftovers, FCC leftovers and stale argument registers.
//! Kernel services: none.

/// `operator delete(void* p)` (the old body passes the masked delete flag in `a1` too).
const OPERATOR_DELETE: u32 = 0x0031_7e50;
use crate::call::Unwound;
use crate::call::gcall;
use crate::ps2f::{FpuF32, VuF32};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::{RA, V0};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::scratch::lend;

type R<T> = Result<T, Unwound>;
type V4 = [VuF32; 4];

// --- Guest functions still called by address. ------------------------------------------------

// --- Guest data. -------------------------------------------------------------------------------

/// `gp` as the game runs (globals are addressed relative to it).
const GP_BASE: u32 = 0x004a_30f0;
/// `D_004A4DEC`: guard of the static slab-axis table (`gp + 0x1cfc`).
const AXIS_TABLE_GUARD: u32 = GP_BASE + 0x1cfc;
/// `D_004C5480`: the three slab axes copied from the constant vectors on first call.
const AXIS_TABLE: u32 = 0x004c_5480;
const AXIS_TABLE_STRIDE: u32 = 0x10;

// The `.data` / `.lit4` vectors read by the box test.
const IDENTITY_MTX: u32 = 0x004f_f1a0;
const AXIS_X: u32 = 0x004f_f140;
const AXIS_Y: u32 = 0x004f_f150;
const AXIS_Z: u32 = 0x004f_f160;

/// A box transform (`sXform`): position at +0, Euler angles at +0xc, half extents at +0x18.
const XFORM_POS: u32 = 0x0;
const XFORM_ROT: u32 = 0xc;
const XFORM_ROT_0: u32 = XFORM_ROT;
const XFORM_ROT_1: u32 = XFORM_ROT + 4;
const XFORM_SIZE: u32 = 0x18;

/// The destructor's vtable slot (`this + 0x10`) and the base vtable word.
const VTABLE_OFFSET: u32 = 0x10;
const BASE_VTABLE: u32 = 0x0045_bde0;

/// `-1.0f` as a VU float.
const NEG_ONE: VuF32 = VuF32(0xbf80_0000);

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

fn rdf(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(rd32(c, a))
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

/// `v * [rows]` as the VU0 `mula` / `madda` / `madd` chain builds a row: one lane at a time.
fn vmat_row(rows: &[V4; 4], v: V4) -> V4 {
    let mut out = [VuF32::ZERO; 4];
    for (l, o) in out.iter_mut().enumerate() {
        let acc = rows[0][l] * v[0];
        let acc = VuF32::madd(acc, rows[1][l], v[1]);
        let acc = VuF32::madd(acc, rows[2][l], v[2]);
        *o = VuF32::madd(acc, rows[3][l], v[3]);
    }
    out
}

/// `mul_matrix(dst, m, n)`: the old body's `n * m` (each output row is a row combination of `m`
/// weighted by the matching row of `n`).
fn vu_mat_mul(m: &[V4; 4], n: &[V4; 4]) -> [V4; 4] {
    [
        vmat_row(m, n[0]),
        vmat_row(m, n[1]),
        vmat_row(m, n[2]),
        vmat_row(m, n[3]),
    ]
}

/// The Rodrigues rotation matrix the old body builds from `sin` / `cos` and an axis, its two
/// FPU products left in `f12`/`f13` (the caller keeps them for the next call's stale lane).
fn axis_rotation(axis: [FpuF32; 3], sin: FpuF32, cos: FpuF32) -> ([V4; 4], FpuF32, FpuF32) {
    let [ax, ay, az] = axis;
    let t = FpuF32::ONE - cos;
    let t_az = t * az;
    let t_ax = t * ax;
    let t_ay = t * ay;
    let s_az = sin * az;
    let s_ax = sin * ax;
    let s_ay = sin * ay;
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
    (
        [
            [VuF32(r00.0), VuF32(r01.0), VuF32(r02.0), z],
            [VuF32(r10.0), VuF32(r11.0), VuF32(r12.0), z],
            [VuF32(r20.0), VuF32(r21.0), VuF32(r22.0), z],
            [z, z, z, VuF32::ONE],
        ],
        s_ax,
        s_az,
    )
}

/// The four-component dot product the old body builds with VU0 (`VADDA`/`VMADDA`/`VMADD`):
/// `((a.x*b.x + a.y*b.y) + 1.0*(a.z*b.z)) + 1.0*(a.w*b.w)`.
fn vu_dot(a: V4, b: V4) -> VuF32 {
    let p = [a[0] * b[0], a[1] * b[1], a[2] * b[2], a[3] * b[3]];
    let acc = p[0] + p[1];
    let acc = VuF32::madd(acc, VuF32::ONE, p[2]);
    VuF32::madd(acc, VuF32::ONE, p[3])
}

/// `Math_SinCos` with the angle in `f12` and the (optional) stale `f13` set. It writes its two
/// results through pointers: two lent guest words, read back once.
fn sincos_call(c: &mut Cpu, angle: FpuF32, f13: Option<FpuF32>) -> R<(FpuF32, FpuF32)> {
    c.f[12] = angle.0;
    if let Some(v) = f13 {
        c.f[13] = v.0;
    }
    lend(c, 0x10, |c, sin_at| -> R<(FpuF32, FpuF32)> {
        let cos_at = sin_at.wrapping_add(4);
        ssx3_game_util::math_sincos::call_sin_cos(c, sin_at, cos_at, c.f[12])?;
        Ok((rdf(c, sin_at), rdf(c, cos_at)))
    })
}

// --- CameraBoxTrigger_ContainsPoint (0x1728f8). -----------------------------------------------

/// `bool CameraBoxTrigger_ContainsPoint(const sXform* t, const t4Vector* pt)` (0x1728f8):
/// map the point into the box frame (identity rotated by `-rot[1]` about `AXIS_X` and `-rot[0]`
/// about `AXIS_Z`, translated by `-pos`), force `q.w = 1.0`, form the two slab vectors
/// `q - (-size, 1)` and `q - (size, 1)`, and reject when either dot against the three axes is
/// positive (`n = -axis` against the first, `axis` against the second). The axes are copied
/// from the constant vectors into the static table on the first call.
pub fn camera_box_trigger_contains_point(c: &mut Cpu, transform: u32, point: u32) -> R<u32> {
    let mut m = [
        rdq(c, IDENTITY_MTX),
        rdq(c, IDENTITY_MTX + 0x10),
        rdq(c, IDENTITY_MTX + 0x20),
        rdq(c, IDENTITY_MTX + 0x30),
    ];
    // -rot[1] about AXIS_X (0x4ff140).
    let angle = -rdf(c, transform + XFORM_ROT_1);
    let (sin, cos) = sincos_call(c, angle, None)?;
    let axis = [rdf(c, AXIS_X), rdf(c, AXIS_X + 4), rdf(c, AXIS_X + 8)];
    let (rot, _s_ax, s_az) = axis_rotation(axis, sin, cos);
    m = vu_mat_mul(&m, &rot);

    // -rot[0] about AXIS_Z (0x4ff160).
    let angle = -rdf(c, transform + XFORM_ROT_0);
    let (sin, cos) = sincos_call(c, angle, Some(s_az))?;
    let axis = [rdf(c, AXIS_Z), rdf(c, AXIS_Z + 4), rdf(c, AXIS_Z + 8)];
    let (rot, _s_ax, _s_az) = axis_rotation(axis, sin, cos);
    m = vu_mat_mul(&m, &rot);

    // Translate by -pos: the fourth row is M * (-pos, 1).
    let px = rdf(c, transform + XFORM_POS);
    let py = rdf(c, transform + XFORM_POS + 4);
    let pz = rdf(c, transform + XFORM_POS + 8);
    let translate = [VuF32((-px).0), VuF32((-py).0), VuF32((-pz).0), VuF32::ONE];
    m[3] = vmat_row(&m, translate);

    // q = M * point, with q.w forced to 1.0.
    let pt = c.peek_at(&[point], |c| rdq(c, point));
    let mut q = vmat_row(&m, pt);
    q[3] = VuF32::ONE;

    // dmin = q - (-size, 1).
    let sx0 = rdf(c, transform + XFORM_SIZE);
    let sy0 = rdf(c, transform + XFORM_SIZE + 4);
    let sz0 = rdf(c, transform + XFORM_SIZE + 8);
    let neg_size = [
        VuF32((-sx0).0),
        VuF32((-sy0).0),
        VuF32((-sz0).0),
        VuF32::ONE,
    ];
    let dmin = [
        q[0] - neg_size[0],
        q[1] - neg_size[1],
        q[2] - neg_size[2],
        q[3] - neg_size[3],
    ];

    // dmax = q - (size, 1); the original reloads the size triple here.
    let sx1 = rdf(c, transform + XFORM_SIZE);
    let sy1 = rdf(c, transform + XFORM_SIZE + 4);
    let sz1 = rdf(c, transform + XFORM_SIZE + 8);
    let size = [VuF32(sx1.0), VuF32(sy1.0), VuF32(sz1.0), VuF32::ONE];
    let dmax = [
        q[0] - size[0],
        q[1] - size[1],
        q[2] - size[2],
        q[3] - size[3],
    ];

    // First call copies the three constant axes into the static table.
    if rd32(c, AXIS_TABLE_GUARD) == 0 {
        let axis_x = rdq(c, AXIS_X);
        let axis_z = rdq(c, AXIS_Z);
        let axis_y = rdq(c, AXIS_Y);
        wrq(c, AXIS_TABLE + 0x20, axis_z);
        wrq(c, AXIS_TABLE, axis_x);
        wrq(c, AXIS_TABLE + 0x10, axis_y);
        wr32(c, AXIS_TABLE_GUARD, 1);
    }

    for i in 0..3u32 {
        let axis = rdq(c, AXIS_TABLE.wrapping_add(AXIS_TABLE_STRIDE * i));
        let n = [
            axis[0] * NEG_ONE,
            axis[1] * NEG_ONE,
            axis[2] * NEG_ONE,
            axis[3] * NEG_ONE,
        ];
        if FpuF32::ZERO.lt(FpuF32(vu_dot(n, dmin).0)) {
            return Ok(0);
        }
        if FpuF32::ZERO.lt(FpuF32(vu_dot(axis, dmax).0)) {
            return Ok(0);
        }
    }
    Ok(1)
}

// --- BoundedCameraAlgorithmBase_dtor (0x1732b8). ----------------------------------------------

/// `void BoundedCameraAlgorithmBase_dtor(BoundedCameraAlgorithmBase* this, uint flags)`
/// (0x1732b8): store the base vtable word at `+0x10`, leave it in `v0`, and when bit 0 of
/// `flags` is set call `operator delete(this, flags & 1)`. The whole 64-bit `v0` (the stored
/// vtable or whatever the delete call leaves) is returned.
pub fn bounded_camera_algorithm_base_dtor(c: &mut Cpu, this: u32, flags: u64) -> R<u64> {
    let delete = flags & 1;
    c.g[V0][0] = sx(BASE_VTABLE);
    wr32(c, this.wrapping_add(VTABLE_OFFSET), BASE_VTABLE);
    if delete != 0 {
        // Stays on `gcall`: a test's fake records the argument a direct call would drop.
        gcall(c, OPERATOR_DELETE, [this, delete as u32])?;
    }
    Ok(c.g[V0][0])
}

// --- Adapters. --------------------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_camera_box_trigger_contains_point(c: &mut Cpu) {
    adapt(c, e_camera_box_trigger_contains_point)
}

fn e_camera_box_trigger_contains_point(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(camera_box_trigger_contains_point(
        c,
        a.w(0),
        a.w(1),
    )?))
}

fn a_bounded_camera_algorithm_base_dtor(c: &mut Cpu) {
    adapt(c, e_bounded_camera_algorithm_base_dtor)
}

fn e_bounded_camera_algorithm_base_dtor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(bounded_camera_algorithm_base_dtor(
        c,
        a.w(0),
        a.d(1),
    )?))
}

/// The replacements of this unit: (address, adapter, name).
/// BoundedCameraAlgorithmBase_dtor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_bounded_camera_algorithm_base_dtor(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x001732b8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_bounded_camera_algorithm_base_dtor)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [x0 as u64, ssx3_ee_rt::cpu::sx(x1), 0, 0, 0, 0, 0, 0],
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
        let r = bounded_camera_algorithm_base_dtor(c, x0, ssx3_ee_rt::cpu::sx(x1));
        done_u64(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0017_28f8,
        a_camera_box_trigger_contains_point,
        "CameraBoxTrigger_ContainsPoint",
    ),
    (
        0x0017_32b8,
        a_bounded_camera_algorithm_base_dtor,
        "BoundedCameraAlgorithmBase_dtor",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::hold_live;
    use crate::difftest::{DATA, Rng, fill, put_vec};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, V0};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::race::Rider;

    const BOX_ENTRY: u32 = 0x0017_28f8;
    const DTOR_ENTRY: u32 = 0x0017_32b8;
    const BOX_SEEDS: u32 = 120;
    const DTOR_SEEDS: u32 = 80;
    /// This module's gate word and magic (`target/gate/native/n32/gates.tsv` row
    /// `cameratriggerfactory_8`).
    const GATE: u32 = DATA + 0x47c0;
    const MAGIC: u32 = 0x5e32_000d;
    /// Private fixture range: `DATA + 0x174_0000 .. DATA + 0x178_0000`.
    const FIX: u32 = DATA + 0x174_0000;
    const RESULT: u32 = FIX;
    const BOX: u32 = FIX + 0x1000;
    const POINT: u32 = FIX + 0x3000;
    const DTOR_OBJ: u32 = FIX + 0x2000;

    const ONE: u32 = 0x3f80_0000;

    fn w32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put_f(c: &mut Cpu, a: u32, v: f32) {
        w32(c, a, v.to_bits());
    }

    fn sym(r: &mut Rng, m: f32) -> u32 {
        (((r.next_u32() as f32 / u32::MAX as f32) * 2.0 - 1.0) * m).to_bits()
    }

    fn store_v0(c: &mut Cpu, f: fn(&mut Cpu)) {
        f(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn typed_box(c: &mut Cpu) {
        store_v0(c, a_camera_box_trigger_contains_point);
    }

    fn typed_dtor(c: &mut Cpu) {
        store_v0(c, a_bounded_camera_algorithm_base_dtor);
    }

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    /// Gated `Math_SinCos` fake: deterministic in the angle (`f12`), with an exact identity for
    /// a zero-magnitude angle and non-trivial sine/cosine otherwise.
    fn fake_sincos(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let x = FpuF32(c.f[12]);
        let zero = x.0 & 0x7fff_ffff == 0;
        let sin = if zero {
            FpuF32::ZERO
        } else {
            x * FpuF32(0x3f00_0000)
        };
        let cos = if zero {
            FpuF32::ONE
        } else {
            FpuF32::ONE - x * FpuF32(0x3e80_0000)
        };
        let sin_at = c.g[A0][0] as u32;
        let cos_at = c.g[A1][0] as u32;
        c.bus.write32(sin_at, sin.0);
        c.bus.write32(cos_at, cos.0);
        answer(c, 0);
    }

    /// Gated `operator delete` fake: answers a 64-bit value from `a0` and `a1` only.
    fn fake_delete(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let a0 = c.g[A0][0];
        let a1 = c.g[A1][0];
        c.g[V0][0] = 0x9e37_79b9_7f4a_7c15u64 ^ a0 ^ a1.rotate_left(23);
        c.pc = c.g[RA][0] as u32;
    }

    fn arm(c: &mut Cpu) {
        hook(0x0031_be50, fake_sincos);
        hook(0x0031_7e50, fake_delete);
        c.bus.write32(GATE, MAGIC);
    }

    fn seed_constants(c: &mut Cpu) {
        put_vec(c, IDENTITY_MTX, [ONE, 0, 0, 0]);
        put_vec(c, IDENTITY_MTX + 0x10, [0, ONE, 0, 0]);
        put_vec(c, IDENTITY_MTX + 0x20, [0, 0, ONE, 0]);
        put_vec(c, IDENTITY_MTX + 0x30, [0, 0, 0, ONE]);
        put_vec(c, AXIS_X, [ONE, 0, 0, 0]);
        put_vec(c, AXIS_Y, [0, ONE, 0, 0]);
        put_vec(c, AXIS_Z, [0, 0, ONE, 0]);
    }

    fn seed_axis_table(c: &mut Cpu, r: &mut Rng, initialized: bool) {
        if initialized {
            put_vec(c, AXIS_TABLE, [ONE, 0, 0, 0]);
            put_vec(c, AXIS_TABLE + 0x10, [0, ONE, 0, 0]);
            put_vec(c, AXIS_TABLE + 0x20, [0, 0, ONE, 0]);
            w32(c, AXIS_TABLE_GUARD, 1);
        } else {
            for i in 0..12u32 {
                w32(c, AXIS_TABLE + 4 * i, r.next_u32());
            }
            w32(c, AXIS_TABLE_GUARD, 0);
        }
    }

    fn set_box(c: &mut Cpu, pos: [f32; 3], rot: [f32; 3], size: [f32; 3]) {
        for k in 0..3u32 {
            put_f(c, BOX + XFORM_POS + 4 * k, pos[k as usize]);
            put_f(c, BOX + XFORM_ROT + 4 * k, rot[k as usize]);
            put_f(c, BOX + XFORM_SIZE + 4 * k, size[k as usize]);
        }
    }

    /// Scenarios 0..7 pin rotation and position to zero with basis axes, so the slab branches
    /// are deterministic: 0/4/6 exercise the axis-table init, the others the skip path; 2/3, 4/5
    /// and 6/7 exit on the first/second slab check of axes 0, 1 and 2; 0/1 return inside.
    /// Scenarios 8/9 add non-zero rotations, random boxes and a non-unit point w.
    fn prepare_box(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, MAGIC as u64 ^ BOX_ENTRY as u64, 0);
        c.pc = BOX_ENTRY;
        arm(c);
        c.bus.write64(RESULT, 0);
        seed_constants(c);
        fill(c, &mut r, BOX, 0x30 / 4);
        fill(c, &mut r, POINT, 4);
        let scenario = seed % 10;
        let initialized;
        match scenario {
            0..=7 => {
                let point: [f32; 4] = match scenario {
                    0 => [0.5, 0.5, 0.5, 1.0],
                    1 => [0.25, -0.25, 0.5, 1.0],
                    2 => [-2.0, 0.0, 0.0, 1.0],
                    3 => [2.0, 0.0, 0.0, 1.0],
                    4 => [0.0, -2.0, 0.0, 1.0],
                    5 => [0.0, 2.0, 0.0, 1.0],
                    6 => [0.0, 0.0, -2.0, 1.0],
                    _ => [0.0, 0.0, 2.0, 1.0],
                };
                set_box(c, [0.0; 3], [0.0; 3], [1.0; 3]);
                put_vec(
                    c,
                    POINT,
                    [
                        point[0].to_bits(),
                        point[1].to_bits(),
                        point[2].to_bits(),
                        point[3].to_bits(),
                    ],
                );
                initialized = !matches!(scenario, 0 | 4 | 6);
            }
            8 => {
                for k in 0..3u32 {
                    put_f(c, BOX + XFORM_POS + 4 * k, f32::from_bits(sym(&mut r, 5.0)));
                    put_f(c, BOX + XFORM_ROT + 4 * k, f32::from_bits(sym(&mut r, 2.0)));
                    let s = 0.5 + (r.next_u32() as f32 / u32::MAX as f32) * 2.5;
                    put_f(c, BOX + XFORM_SIZE + 4 * k, s);
                }
                let spread = if seed % 4 == 0 { 3.0 } else { 1.0 };
                let mut pt = [0u32; 4];
                for k in 0..3u32 {
                    let p = f32::from_bits(c.bus.read32(BOX + XFORM_POS + 4 * k));
                    pt[k as usize] = (p + f32::from_bits(sym(&mut r, spread))).to_bits();
                }
                pt[3] = 1.0f32.to_bits();
                put_vec(c, POINT, pt);
                initialized = (seed / 10) % 2 == 1;
            }
            _ => {
                for k in 0..3u32 {
                    put_f(c, BOX + XFORM_POS + 4 * k, f32::from_bits(sym(&mut r, 8.0)));
                    put_f(c, BOX + XFORM_ROT + 4 * k, f32::from_bits(sym(&mut r, 3.0)));
                    let s = 0.5 + (r.next_u32() as f32 / u32::MAX as f32) * 2.5;
                    put_f(c, BOX + XFORM_SIZE + 4 * k, s);
                }
                let spread = if seed % 3 == 0 { 5.0 } else { 1.0 };
                let mut pt = [0u32; 4];
                for k in 0..3u32 {
                    let p = f32::from_bits(c.bus.read32(BOX + XFORM_POS + 4 * k));
                    pt[k as usize] = (p + f32::from_bits(sym(&mut r, spread))).to_bits();
                }
                let ws = [0.5f32, 2.0, -1.0];
                pt[3] = ws[(seed as usize / 10 + 1) % ws.len()].to_bits();
                put_vec(c, POINT, pt);
                initialized = (seed / 10) % 2 == 0;
            }
        }
        seed_axis_table(c, &mut r, initialized);
        // The point is a row of the matrix (`+0x1d0`) of a live rider.
        hold_live::<Rider>(c, POINT - 0x1d0);
        c.g[A0][0] = sx(BOX);
        c.g[A1][0] = sx(POINT);
        c.g[A2][0] = 0;
        c.g[A3][0] = 0;
    }

    /// `CameraBoxTrigger_ContainsPoint` against the generated body.
    ///
    /// Reached: guard init (table copied from the three constants in the original store order)
    /// and guard skip; all three slab axes; early return 0 on the first and second slab test of
    /// each axis; return 1 after the loop; both `Math_SinCos` calls with zero and non-zero angles
    /// (including the stale `f13` from the first rotation); non-unit `q.w` forced to 1.0; random
    /// boxes. Not reachable: an unwind out of the fake `Math_SinCos` (both sides share the same
    /// unwind fixture, not used here).
    #[test]
    fn camera_box_trigger_contains_point_boundary() {
        fakes::boundary(typed_box, BOX_SEEDS, &|c, seed| {
            prepare_box(c, seed);
        });
    }

    fn prepare_dtor(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, MAGIC as u64 ^ DTOR_ENTRY as u64, 0);
        c.pc = DTOR_ENTRY;
        arm(c);
        c.bus.write64(RESULT, 0);
        fill(c, &mut r, DTOR_OBJ, 0x40 / 4);
        let flags = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
        let flags = (flags & !1) | (seed & 1) as u64;
        c.g[A0][0] = sx(DTOR_OBJ);
        c.g[A1][0] = flags;
        c.g[A2][0] = 0;
        c.g[A3][0] = 0;
    }

    /// `BoundedCameraAlgorithmBase_dtor` against the generated body.
    ///
    /// Reached: `flags & 1 == 0` (vtable word stored, no call, v0 = 0x45bde0) and
    /// `flags & 1 == 1` (vtable word stored, `operator delete(this, 1)` called, whole 64-bit
    /// result kept), with random upper flag bits and a garbage object.
    #[test]
    fn bounded_camera_algorithm_base_dtor_boundary() {
        fakes::boundary(typed_dtor, DTOR_SEEDS, &|c, seed| {
            prepare_dtor(c, seed);
        });
    }
}
