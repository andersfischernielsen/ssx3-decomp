//! `src/camera/trigger/cameratriggerman.cpp`, native (cluster n32, list
//! `list-n32-camera-cameratriggerman-6`): the remove-trigger-regions wrapper, the empty
//! stream-unresolve stub, the replay-triggers wrapper and the ellipse bound-object point clamp.
//!
//! Calls into code that is still register-level (`CameraTriggerMan_RemoveTriggerRegions`,
//! `CameraTriggerMan_UpdateTriggers`, `Math_SinCos`) stay `gcall`s by address, so the call logs
//! match the old bodies'. The `Math_SinCos` scratch pairs live in a frame of the old size
//! (`0x1f0`) at the old offsets below `sp`; `sp` is put back afterwards.
//!
//! Floats: the Rodrigues rotations, the inverse scale divisions and the sphere test use
//! [`FpuF32`] in the old FPU operation order; the matrix scaling, matrix products, translation /
//! point transforms and the normalize (`rsqrt` with `vf0.w = 1`) use [`VuF32`] in the old VU0
//! instruction order. The stale `f13` left by each rotation is carried into the next
//! `Math_SinCos` call, including into the first rotation of the forward transform.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames (except the `Math_SinCos`
//! scratch words), callee-saved spills, VU0 register/accumulator leftovers and FCC leftovers.
//! Kernel services: none.

use crate::abi::{arg, ret};
use crate::call::{gcall, Unwound};
use crate::ps2f::{FpuF32, VuF32};
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;
/// Four VU lanes (x, y, z, w).
type V4 = [VuF32; 4];

// --- Guest functions still called by address. ------------------------------------------------

/// `CameraTriggerMan_RemoveTriggerRegions(man)`.
const REMOVE_TRIGGER_REGIONS: u32 = 0x0016_ca18;
/// `CameraTriggerMan_UpdateTriggers(man, mask)`.
const UPDATE_TRIGGERS: u32 = 0x0016_cf48;
/// `Math_SinCos(float* sin, float* cos, float angle in f12)`.
const SIN_COS: u32 = 0x0031_be50;

// --- Guest data. -------------------------------------------------------------------------------

/// The identity matrix and the three rotation axes read from guest memory.
const IDENTITY_MAT: u32 = 0x004f_f1a0;
const AXIS_X: u32 = 0x004f_f140;
const AXIS_Y: u32 = 0x004f_f150;
const AXIS_Z: u32 = 0x004f_f160;

/// A bound-object transform (`sXform`): position at +0, Euler angles at +0xc, size at +0x18.
const XFORM_POS: u32 = 0x0;
const XFORM_ROT_0: u32 = 0xc;
const XFORM_ROT_1: u32 = 0x10;
const XFORM_ROT_2: u32 = 0x14;
const XFORM_SIZE: u32 = 0x18;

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

fn wrf(c: &mut Cpu, a: u32, v: FpuF32) {
    wr32(c, a, v.0);
}

/// A VU result as an FPU value (the bits move through `cfc2` / `mtc1`) and back.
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

/// `vmulx.xyzw` / `vmulq`: every lane times a scalar.
fn vscale(a: V4, s: VuF32) -> V4 {
    [a[0] * s, a[1] * s, a[2] * s, a[3] * s]
}

/// `mula` / `madda` / `madd` with the broadcast lanes of `v`: `rows[0] * v.x + rows[1] * v.y +
/// rows[2] * v.z + rows[3] * v.w`, lane by lane.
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

/// The old matrix product: each output row is a row combination of `m` weighted by the matching
/// row of `n`.
fn vu_mat_mul(m: &[V4; 4], n: &[V4; 4]) -> [V4; 4] {
    [
        vmat_row(m, n[0]),
        vmat_row(m, n[1]),
        vmat_row(m, n[2]),
        vmat_row(m, n[3]),
    ]
}

/// The four-lane dot product the old body builds in `vf4.x`: `vmul`, then `adda.x` (lane x plus
/// lane y), `madda.x` and `madd.x` with `vf6.x = 1` (plus lane z, plus lane w).
fn vdot(a: V4, b: V4) -> VuF32 {
    let p = [a[0] * b[0], a[1] * b[1], a[2] * b[2], a[3] * b[3]];
    let acc = p[0] + p[1];
    let acc = VuF32::madd(acc, VuF32::ONE, p[2]);
    VuF32::madd(acc, VuF32::ONE, p[3])
}

/// The Rodrigues rotation matrix the old body builds from `sin` / `cos` and an axis. The
/// second result is the product the old body leaves in `f13` (`sin * axis.z`), carried into
/// the next `Math_SinCos` call.
fn axis_rotation(axis: [FpuF32; 3], sin: FpuF32, cos: FpuF32) -> ([V4; 4], FpuF32) {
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
            [vu(r00), vu(r01), vu(r02), z],
            [vu(r10), vu(r11), vu(r12), z],
            [vu(r20), vu(r21), vu(r22), z],
            [z, z, z, VuF32::ONE],
        ],
        s_az,
    )
}

/// Run `f` with a scratch frame of `size` bytes below `sp` (the buffers a register-level callee
/// reads and fills, at the offsets the old body used); `sp` is put back.
fn framed<T>(c: &mut Cpu, size: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let old = c.g[SP][0];
    let buf = (old as u32).wrapping_sub(size);
    c.g[SP][0] = sx(buf);
    let r = f(c, buf);
    c.g[SP][0] = old;
    r
}

/// `Math_SinCos` with the angle in `f12` and the (optional) stale `f13` set. The two results are
/// read back from the scratch pointers.
fn sincos_call(
    c: &mut Cpu,
    angle: FpuF32,
    f13: Option<FpuF32>,
    sin_at: u32,
    cos_at: u32,
) -> R<(FpuF32, FpuF32)> {
    c.f[12] = angle.0;
    if let Some(v) = f13 {
        c.f[13] = v.0;
    }
    gcall(c, SIN_COS, [sin_at, cos_at])?;
    Ok((rdf(c, sin_at), rdf(c, cos_at)))
}

/// One rotation of the transform: `Math_SinCos(angle)`, the axis-angle matrix about `axis_addr`,
/// and `m = m * rotation`; returns the stale `f13` product for the next call.
fn rotate_step(
    c: &mut Cpu,
    m: &mut [V4; 4],
    axis_addr: u32,
    angle: FpuF32,
    stale: Option<FpuF32>,
    sin_at: u32,
    cos_at: u32,
) -> R<FpuF32> {
    let (sin, cos) = sincos_call(c, angle, stale, sin_at, cos_at)?;
    let axis = [
        rdf(c, axis_addr),
        rdf(c, axis_addr + 4),
        rdf(c, axis_addr + 8),
    ];
    let (rot, s_az) = axis_rotation(axis, sin, cos);
    *m = vu_mat_mul(m, &rot);
    Ok(s_az)
}

// --- The trigger-manager wrappers. -------------------------------------------------------------

/// `void CameraTriggerMan_RemoveTriggerRegions_Wrapper(CameraTriggerMan* man)` (0x16cea8):
/// call `CameraTriggerMan_RemoveTriggerRegions(man)`.
pub fn camera_trigger_man_remove_trigger_regions_wrapper(c: &mut Cpu, man: u32) -> R<()> {
    gcall(c, REMOVE_TRIGGER_REGIONS, [man])?;
    Ok(())
}

/// `void CameraTriggerMan_EmptyStub()` (0x16cf40): does nothing.
pub fn camera_trigger_man_empty_stub() {}

/// `void CameraTriggerMan_UpdateTriggersMask1(CameraTriggerMan* man)` (0x16d1d8):
/// `CameraTriggerMan_UpdateTriggers(man, 1)`.
pub fn camera_trigger_man_update_triggers_mask1(c: &mut Cpu, man: u32) -> R<()> {
    gcall(c, UPDATE_TRIGGERS, [man, 1])?;
    Ok(())
}

// --- CameraEllipseBoundObj_ClampPoint. ---------------------------------------------------------

/// `void CameraEllipseBoundObj_ClampPoint(cCTBoundObjEllipse* src, Vec4* point)` (0x16e560):
/// map the point into the ellipsoid's local frame (identity scaled by the inverse size, rotated
/// by `-rot[0]` about `AXIS_Z`, `-rot[2]` about `AXIS_Y`, `-rot[1]` about `AXIS_X`, and
/// translated by `-pos`). If the local point's squared length is below 1.0 nothing changes.
/// Otherwise it is normalized, mapped back with the forward transform (translation, the same
/// three rotations positively in the reverse order, scale), written to `point` and `point->w`
/// is set to 1.0.
pub fn camera_ellipse_bound_obj_clamp_point(c: &mut Cpu, src: u32, point: u32) -> R<()> {
    let identity = [
        rdq(c, IDENTITY_MAT),
        rdq(c, IDENTITY_MAT + 0x10),
        rdq(c, IDENTITY_MAT + 0x20),
        rdq(c, IDENTITY_MAT + 0x30),
    ];
    let inv_x = FpuF32::ONE.div(rdf(c, src + XFORM_SIZE));
    let inv_y = FpuF32::ONE.div(rdf(c, src + XFORM_SIZE + 4));
    let inv_z = FpuF32::ONE.div(rdf(c, src + XFORM_SIZE + 8));
    let inverse_scale = [VuF32(inv_x.0), VuF32(inv_y.0), VuF32(inv_z.0), VuF32::ONE];
    let mut m = [
        vscale(identity[0], inverse_scale[0]),
        vscale(identity[1], inverse_scale[1]),
        vscale(identity[2], inverse_scale[2]),
        vscale(identity[3], inverse_scale[3]),
    ];

    framed(c, 0x1f0, |c, buf| {
        let angle = -rdf(c, src + XFORM_ROT_0);
        let mut stale = rotate_step(
            c,
            &mut m,
            AXIS_Z,
            angle,
            None,
            buf.wrapping_add(0x110),
            buf.wrapping_add(0x114),
        )?;
        let angle = -rdf(c, src + XFORM_ROT_2);
        stale = rotate_step(
            c,
            &mut m,
            AXIS_Y,
            angle,
            Some(stale),
            buf.wrapping_add(0x118),
            buf.wrapping_add(0x11c),
        )?;
        let angle = -rdf(c, src + XFORM_ROT_1);
        stale = rotate_step(
            c,
            &mut m,
            AXIS_X,
            angle,
            Some(stale),
            buf.wrapping_add(0x120),
            buf.wrapping_add(0x124),
        )?;

        // Translate by -pos in the matrix's fourth row.
        let px = rdf(c, src + XFORM_POS);
        let py = rdf(c, src + XFORM_POS + 4);
        let pz = rdf(c, src + XFORM_POS + 8);
        let translate = [VuF32((-px).0), VuF32((-py).0), VuF32((-pz).0), VuF32::ONE];
        let row = vmat_row(&m, translate);
        m[3] = row;

        let pt = rdq(c, point);
        let mut q = vmat_row(&m, pt);
        q[3] = VuF32::ZERO;

        let qx = FpuF32(q[0].0);
        let qy = FpuF32(q[1].0);
        let qz = FpuF32(q[2].0);
        let sum = (qx * qx + qy * qy) + qz * qz;
        if sum.lt(FpuF32::ONE) {
            return Ok(());
        }

        // Normalize the local point and force its w to 1.0.
        let inv = VuF32::rsqrt(VuF32::ONE, vdot(q, q));
        q = vscale(q, inv);
        q[3] = VuF32::ONE;

        // Forward transform: identity, translation by +pos, the rotations in reverse order
        // with positive angles, then the scale.
        let identity = [
            rdq(c, IDENTITY_MAT),
            rdq(c, IDENTITY_MAT + 0x10),
            rdq(c, IDENTITY_MAT + 0x20),
            rdq(c, IDENTITY_MAT + 0x30),
        ];
        let mut m = identity;
        let px = rdf(c, src + XFORM_POS);
        let py = rdf(c, src + XFORM_POS + 4);
        let pz = rdf(c, src + XFORM_POS + 8);
        let translate = [VuF32(px.0), VuF32(py.0), VuF32(pz.0), VuF32::ONE];
        let row = vmat_row(&m, translate);
        m[3] = row;

        let angle = rdf(c, src + XFORM_ROT_1);
        stale = rotate_step(
            c,
            &mut m,
            AXIS_X,
            angle,
            Some(stale),
            buf.wrapping_add(0x128),
            buf.wrapping_add(0x12c),
        )?;
        let angle = rdf(c, src + XFORM_ROT_2);
        stale = rotate_step(
            c,
            &mut m,
            AXIS_Y,
            angle,
            Some(stale),
            buf.wrapping_add(0x130),
            buf.wrapping_add(0x134),
        )?;
        let angle = rdf(c, src + XFORM_ROT_0);
        let _ = rotate_step(
            c,
            &mut m,
            AXIS_Z,
            angle,
            Some(stale),
            buf.wrapping_add(0x138),
            buf.wrapping_add(0x13c),
        )?;

        let sx = rdf(c, src + XFORM_SIZE);
        let sy = rdf(c, src + XFORM_SIZE + 4);
        let sz = rdf(c, src + XFORM_SIZE + 8);
        let scale = [VuF32(sx.0), VuF32(sy.0), VuF32(sz.0), VuF32::ONE];
        m = [
            vscale(m[0], scale[0]),
            vscale(m[1], scale[1]),
            vscale(m[2], scale[2]),
            vscale(m[3], scale[3]),
        ];

        let out = vmat_row(&m, q);
        wrq(c, point, out);
        wrf(c, point.wrapping_add(0xc), FpuF32::ONE);
        Ok(())
    })
}

// --- Adapters. ---------------------------------------------------------------------------------

/// Finish a void function, leaving the last callee's `v0` intact.
fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_camera_trigger_man_remove_trigger_regions_wrapper(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = camera_trigger_man_remove_trigger_regions_wrapper(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_camera_trigger_man_empty_stub(c: &mut Cpu) {
    camera_trigger_man_empty_stub();
    ret(c);
}

fn a_camera_trigger_man_update_triggers_mask1(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = camera_trigger_man_update_triggers_mask1(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_camera_ellipse_bound_obj_clamp_point(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = camera_ellipse_bound_obj_clamp_point(c, arg(c, 0), arg(c, 1));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0016_cea8,
        a_camera_trigger_man_remove_trigger_regions_wrapper,
        "CameraTriggerMan_RemoveTriggerRegions_Wrapper",
    ),
    (
        0x0016_cf40,
        a_camera_trigger_man_empty_stub,
        "CameraTriggerMan_EmptyStub",
    ),
    (
        0x0016_d1d8,
        a_camera_trigger_man_update_triggers_mask1,
        "CameraTriggerMan_UpdateTriggersMask1",
    ),
    (
        0x0016_e560,
        a_camera_ellipse_bound_obj_clamp_point,
        "CameraEllipseBoundObj_ClampPoint",
    ),
];

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, put_vec, Rng, DATA};
    use ssx3_ee_rt::cpu::sx;

    const SEEDS: u32 = 160;
    /// This module's gate word and magic (`target/gate/native/n32/gates.tsv` row
    /// `cameratriggerman_6`).
    const GATE: u32 = DATA + 0x48c0;
    const MAGIC: u32 = 0x5e32_001d;
    /// Private fixture range: `DATA + 0x174_0000 .. DATA + 0x178_0000`.
    const FIX: u32 = DATA + 0x174_0000;
    const MAN: u32 = FIX + 0x1000;
    const OBJ: u32 = FIX + 0x1000;
    const POINT: u32 = FIX + 0x1100;

    const ENTRY_REMOVE: u32 = 0x0016_cea8;
    const ENTRY_STUB: u32 = 0x0016_cf40;
    const ENTRY_UPDATE: u32 = 0x0016_d1d8;
    const ENTRY_CLAMP: u32 = 0x0016_e560;

    const ONE: u32 = 0x3f80_0000;

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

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

            /// Hook the fakes into the override slots (once per process) and open this machine's
            /// gate.
            fn arm(c: &mut Cpu) {
                $(hook(std::ptr::addr_of_mut!(ssx3_ee::$shard::$slot), $name, prev_cell($name));)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_remove_trigger_regions s02 OVERRIDE_0016CA18 f_0016ca18__generated |c| {
            answer(c, 0x1357)
        };
        fake_update_triggers s02 OVERRIDE_0016CF48 f_0016cf48__generated |c| {
            answer(c, 0x2468)
        };
        fake_sincos s10 OVERRIDE_0031BE50 f_0031be50__generated |c| {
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
            answer(c, 0)
        };
    }

    /// Boundary run: a scrambled machine at `entry` (the generated twins need `pc`), this
    /// module's fakes armed, then `fix`.
    fn run(
        old: fn(&mut Cpu),
        typed: fn(&mut Cpu),
        entry: u32,
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        fakes::boundary_mapped(
            old,
            typed,
            SEEDS,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
                c.pc = entry;
                arm(c);
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    fn put_f(c: &mut Cpu, a: u32, v: f32) {
        c.bus.write32(a, v.to_bits());
    }

    fn fix_man(c: &mut Cpu, r: &mut Rng, _seed: u32) {
        fill(c, r, MAN, 0x40 / 4);
        c.g[A0][0] = sx(MAN);
        c.g[A1][0] = 0;
        c.g[A2][0] = 0;
        c.g[A3][0] = 0;
    }

    /// Straight-line single call with `a0 = man`; the unwind branch after the call is not
    /// reached because the gated fake always returns.
    #[test]
    fn camera_trigger_man_remove_trigger_regions_wrapper_boundary() {
        run(
            ssx3_ee::s02::f_0016cea8__generated,
            a_camera_trigger_man_remove_trigger_regions_wrapper,
            ENTRY_REMOVE,
            &fix_man,
        );
    }

    /// Leaf with no calls and no branches; only `pc` leaves the function unchanged.
    #[test]
    fn camera_trigger_man_empty_stub_boundary() {
        run(
            ssx3_ee::s02::f_0016cf40__generated,
            a_camera_trigger_man_empty_stub,
            ENTRY_STUB,
            &|_, _, _| {},
        );
    }

    /// Straight-line single call with `a0 = man` and `a1 = 1`; the unwind branch after the call
    /// is not reached because the gated fake always returns.
    #[test]
    fn camera_trigger_man_update_triggers_mask1_boundary() {
        run(
            ssx3_ee::s02::f_0016d1d8__generated,
            a_camera_trigger_man_update_triggers_mask1,
            ENTRY_UPDATE,
            &fix_man,
        );
    }

    /// Point clamp fixture: identity matrix and basis axes, a transform with random position,
    /// positive sizes and either all-zero or nonzero angles, and a point offset from the
    /// position either very near (inside the unit sphere) or far away (outside). Seed parity
    /// chooses the near/far branch; `seed / 2` chooses zero/nonzero angles.
    fn fix_clamp(c: &mut Cpu, r: &mut Rng, seed: u32) {
        put_vec(c, IDENTITY_MAT, [ONE, 0, 0, 0]);
        put_vec(c, IDENTITY_MAT + 0x10, [0, ONE, 0, 0]);
        put_vec(c, IDENTITY_MAT + 0x20, [0, 0, ONE, 0]);
        put_vec(c, IDENTITY_MAT + 0x30, [0, 0, 0, ONE]);
        put_vec(c, AXIS_X, [ONE, 0, 0, 0]);
        put_vec(c, AXIS_Y, [0, ONE, 0, 0]);
        put_vec(c, AXIS_Z, [0, 0, ONE, 0]);

        let pos = [r.f32(4.0), r.f32(4.0), r.f32(4.0)];
        let sizes = [0.5f32, 1.0, 2.0];
        let nonzero = [0.25f32, -0.5, 0.75, -1.0];
        let zero_rot = (seed as usize / 2) % 2 == 0;
        for k in 0..3usize {
            c.bus.write32(OBJ + XFORM_POS + 4 * k as u32, pos[k]);
            let rot = if zero_rot {
                0.0
            } else {
                nonzero[(seed as usize / 4 + k) % nonzero.len()]
            };
            put_f(c, OBJ + XFORM_ROT_0 + 4 * k as u32, rot);
            put_f(
                c,
                OBJ + XFORM_SIZE + 4 * k as u32,
                sizes[(seed as usize / 3 + k) % sizes.len()],
            );
        }
        let delta = if seed % 2 == 0 { 0.001f32 } else { 100.0f32 };
        let x = f32::from_bits(pos[0]) + delta;
        let y = f32::from_bits(pos[1]) - delta;
        let z = f32::from_bits(pos[2]) + delta;
        let ws = [ONE, 0, 0x4000_0000, 0xbf80_0000];
        put_vec(
            c,
            POINT,
            [
                x.to_bits(),
                y.to_bits(),
                z.to_bits(),
                ws[(seed as usize / 5) % 4],
            ],
        );
        c.g[A0][0] = sx(OBJ);
        c.g[A1][0] = sx(POINT);
        c.g[A2][0] = 0;
        c.g[A3][0] = 0;
        c.f[12] = r.next_u32();
        c.f[13] = r.next_u32();
    }

    /// Reached: the early return when the local squared length is below 1.0 (even seeds,
    /// point untouched) and the normalize + forward transform + point write when it is not
    /// (odd seeds); all six `Math_SinCos` calls with the stale `f13` chain, zero and non-zero
    /// angles, and the four point `w` values. Not reached: an unwind out of a `Math_SinCos`
    /// call (the gated fake always returns).
    #[test]
    fn camera_ellipse_bound_obj_clamp_point_boundary() {
        run(
            ssx3_ee::s02::f_0016e560__generated,
            a_camera_ellipse_bound_obj_clamp_point,
            ENTRY_CLAMP,
            &fix_clamp,
        );
    }
}
