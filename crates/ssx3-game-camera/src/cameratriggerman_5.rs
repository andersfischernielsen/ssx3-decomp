//! `src/camera/trigger/cameratriggerman.cpp`, native (cluster n32, list
//! `list-n32-camera-cameratriggerman-5`): the box bound object's point clamp and the camera
//! trigger manager's file load.
//!
//! The box bound object and the trigger manager live in guest RAM where the register-level code
//! still reads them, through named offsets. The box clamp's matrix arithmetic is the old VU0
//! macro code (`vmula` / `vmadda` / `vmadd`, the matrix-vector products and the four-lane dot
//! product built from `adda` / `madda` / `madd` with `vf6.x = 1`) lane by lane in the old
//! operation order through [`VuF32`]; the angular arithmetic (`1 - cos`, the Rodrigues products)
//! goes through [`FpuF32`] in the old operation order. `fSinCos` stays a `gcall` by address with
//! its two output words in a scratch frame at the old offsets, because both the old body and the
//! oracle compare the pointers and the angles at its calls. The trigger manager's file load
//! calls `CameraTriggerMan_LoadFile` by address with the manager and file pointer lanes (the
//! whole 64-bit registers the old body forwards) and preserves the full 64-bit result.
//!
//! Not reproduced on purpose: cycle charges, event delivery, stack frames (except the `fSinCos`
//! output buffers), VU0 register and accumulator leftovers, FCC leftovers and the scratch
//! values the old bodies left in `f13` at the `fSinCos` calls (the callee reads only `f12`).

use crate::abi::{arg, arg64};
use crate::call::{Unwound, call_ptr, gcall};
use crate::ps2f::{FpuF32, VuF32};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;

type R<T> = Result<T, Unwound>;

/// Four VU lanes (x, y, z, w).
type V4 = [VuF32; 4];

// --- Guest functions still called by address. --------------------------------------------------

/// `fSinCos(float* sin, float* cos, float x)` (`x` in `f12`).
const SIN_COS: u32 = 0x0031_be50;
/// `CameraTriggerMan_LoadFile(self, file)`.
const CAMERA_TRIGGER_MAN_LOAD_FILE: u32 = 0x0016_c170;
/// The return address the old `CameraTriggerMan_Load` leaves for `CameraTriggerMan_LoadFile`.
const LOAD_FILE_RET: u32 = 0x0016_cddc;

// --- Guest data. ---------------------------------------------------------------------------------

/// The identity matrix and the three unit axes the box clamp reads.
const IDENTITY: u32 = 0x004f_f1a0;
const X_AXIS: u32 = 0x004f_f140;
const Y_AXIS: u32 = 0x004f_f150;
const Z_AXIS: u32 = 0x004f_f160;
/// The one-time axis table (`D_004C5450`) and its flag at `gp + 0x1cf8`.
const BOX_AXES: u32 = 0x004c_5450;
const AXES_INIT_FLAG: u32 = 0x1cf8;

// The box (`sXform`): position, heading / pitch / roll, half-extents.
const BOX_POS: u32 = 0x00;
const BOX_ROT_HEADING: u32 = 0x0c;
const BOX_ROT_PITCH: u32 = 0x10;
const BOX_ROT_ROLL: u32 = 0x14;
const BOX_SIZE: u32 = 0x18;
const POINT_W: u32 = 0x0c;

// The trigger manager: the trigger list pointer at `+0`, its count at `+4`, and the cleared word
// at `+0x20` of each trigger.
const LIST_TRIGGERS: u32 = 0x00;
const LIST_COUNT: u32 = 0x04;
const TRIGGER_CLEARED: u32 = 0x20;

const ONE_BITS: u32 = 0x3f80_0000;
const NEG_ONE_BITS: u32 = 0xbf80_0000;

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.bus.read32(a)
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.bus.write32(a, v);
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

/// The bits of an FPU value as a VU value (the value moves through memory or `mtc1`).
fn vu(f: FpuF32) -> VuF32 {
    VuF32(f.0)
}

fn fp(v: VuF32) -> FpuF32 {
    FpuF32(v.0)
}

#[cfg(all(test, feature = "ee-reference"))]
fn fc(x: f32) -> FpuF32 {
    FpuF32::from_f32(x)
}

/// `vsub.xyzw`.
fn vsub(a: V4, b: V4) -> V4 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2], a[3] - b[3]]
}

/// `vmulx.xyzw` / `vmulq`: every lane times a scalar.
fn vscale(a: V4, s: VuF32) -> V4 {
    [a[0] * s, a[1] * s, a[2] * s, a[3] * s]
}

/// The four-lane dot product the old bodies build in `vf4.x`: `vmul`, then `adda.x` (lane x plus
/// lane y), `madda.x` and `madd.x` with `vf6.x = 1` (plus lane z, plus lane w).
fn vdot(a: V4, b: V4) -> VuF32 {
    let p = [a[0] * b[0], a[1] * b[1], a[2] * b[2], a[3] * b[3]];
    let acc = p[0] + p[1];
    let acc = VuF32::madd(acc, VuF32::ONE, p[2]);
    VuF32::madd(acc, VuF32::ONE, p[3])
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

/// The axis-angle rotation matrix the old bodies build from `fSinCos`, in the old operation
/// order: row 0 is `(t x x + cos, t y x - s z, t z x + s y)`, row 1 `(t x y + s z, t y y + cos,
/// t z y - s x)`, row 2 `(t x z - s y, t y z + s x, t z z + cos)`, row 3 `(0, 0, 0, 1)` with
/// `t = 1 - cos`; the w lanes are zero.
fn rotation_matrix(sin: FpuF32, cos: FpuF32, ax: FpuF32, ay: FpuF32, az: FpuF32) -> [V4; 4] {
    let t = FpuF32::ONE - cos;
    let tz = t * az;
    let tx = t * ax;
    let ty = t * ay;
    let sz = sin * az;
    let sx_ = sin * ax;
    let tzz = tz * az;
    let txz = tx * az;
    let tzx = tz * ax;
    let txx = tx * ax;
    let tyz = ty * az;
    let tyx = ty * ax;
    let sy = sin * ay;
    let tzy = tz * ay;
    let txy = tx * ay;
    let tyy = ty * ay;
    let w = |f: FpuF32| vu(f);
    let z = VuF32::ZERO;
    [
        [w(txx + cos), w(tyx - sz), w(tzx + sy), z],
        [w(txy + sz), w(tyy + cos), w(tzy - sx_), z],
        [w(txz - sy), w(tyz + sx_), w(tzz + cos), z],
        [z, z, z, VuF32::ONE],
    ]
}

/// The rows of `m` transformed by every row of `rot` (the matrix product the old body builds with
/// `mula` / `madda` / `madd`).
fn rotate_matrix(m: &[V4; 4], rot: &[V4; 4]) -> [V4; 4] {
    [
        vecmat(m, rot[0]),
        vecmat(m, rot[1]),
        vecmat(m, rot[2]),
        vecmat(m, rot[3]),
    ]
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

/// `ROT_F068`: `fSinCos` of `angle` into the scratch pair at `buf + off` / `buf + off + 4`, then
/// the Rodrigues rotation about the axis at `axis` read after the call.
fn rotation(c: &mut Cpu, buf: u32, off: u32, axis: u32, angle: FpuF32) -> R<[V4; 4]> {
    c.f[12] = angle.0;
    gcall(c, SIN_COS, [buf + off, buf + off + 4])?;
    let sin = rdf(c, buf + off);
    let cos = rdf(c, buf + off + 4);
    let ax = rdf(c, axis);
    let ay = rdf(c, axis + 4);
    let az = rdf(c, axis + 8);
    Ok(rotation_matrix(sin, cos, ax, ay, az))
}

// --- CameraBoxBoundObj_ClampPoint. -------------------------------------------------------------

/// `void CameraBoxBoundObj_ClampPoint(box, point)` (0x16f068): maps `point` into the box's
/// local frame (rotations about Z by `-heading`, Y by `-roll`, X by `-pitch`, then translation by
/// `-pos`), clamps it on each of the three cached box axes (first the minimum plane against
/// `-size`, then the maximum plane against `+size`), maps it back (translation by `pos`,
/// rotations about X by `pitch`, Y by `roll`, Z by `heading`) and stores it with `w = 1`.
pub fn camera_box_bound_obj_clamp_point(c: &mut Cpu, bound: u32, point: u32) -> R<()> {
    framed(c, 0x1d0, |c, buf| {
        let mut xform = [
            rdq(c, IDENTITY),
            rdq(c, IDENTITY + 0x10),
            rdq(c, IDENTITY + 0x20),
            rdq(c, IDENTITY + 0x30),
        ];
        let ang = -rdf(c, bound + BOX_ROT_HEADING);
        let r = rotation(c, buf, 0xe0, Z_AXIS, ang)?;
        xform = rotate_matrix(&xform, &r);
        let ang = -rdf(c, bound + BOX_ROT_ROLL);
        let r = rotation(c, buf, 0xe8, Y_AXIS, ang)?;
        xform = rotate_matrix(&xform, &r);
        let ang = -rdf(c, bound + BOX_ROT_PITCH);
        let r = rotation(c, buf, 0xf0, X_AXIS, ang)?;
        xform = rotate_matrix(&xform, &r);
        // The last row translated by `(-pos.x, -pos.y, -pos.z, 1)`.
        let neg_pos = [
            vu(-rdf(c, bound + BOX_POS)),
            vu(-rdf(c, bound + BOX_POS + 4)),
            vu(-rdf(c, bound + BOX_POS + 8)),
            VuF32::ONE,
        ];
        xform[3] = vecmat(&xform, neg_pos);
        let mut local = vecmat(&xform, rdq(c, point));
        local[3] = VuF32::ONE;
        let size_minus = [
            vu(-rdf(c, bound + BOX_SIZE)),
            vu(-rdf(c, bound + BOX_SIZE + 4)),
            vu(-rdf(c, bound + BOX_SIZE + 8)),
            VuF32::ONE,
        ];
        let dmin = vsub(local, size_minus);
        let size_plus = [
            vu(rdf(c, bound + BOX_SIZE)),
            vu(rdf(c, bound + BOX_SIZE + 4)),
            vu(rdf(c, bound + BOX_SIZE + 8)),
            VuF32::ONE,
        ];
        let dmax = vsub(local, size_plus);
        let gp = c.g[GP][0] as u32;
        if rd32(c, gp.wrapping_add(AXES_INIT_FLAG)) == 0 {
            let x = rdq(c, X_AXIS);
            let y = rdq(c, Y_AXIS);
            let z = rdq(c, Z_AXIS);
            wrq(c, BOX_AXES, x);
            wrq(c, BOX_AXES + 0x20, z);
            wrq(c, BOX_AXES + 0x10, y);
            wr32(c, gp.wrapping_add(AXES_INIT_FLAG), 1);
        }
        for i in 0..3u32 {
            let axis = rdq(c, BOX_AXES + 0x10 * i);
            let n = vscale(axis, VuF32(NEG_ONE_BITS));
            let plane_dist = vdot(n, dmin);
            if FpuF32::ZERO.lt(fp(plane_dist)) {
                let scaled = vscale(n, plane_dist);
                local = vsub(local, scaled);
            }
            let plane_dist = vdot(axis, dmax);
            if FpuF32::ZERO.lt(fp(plane_dist)) {
                let scaled = vscale(axis, plane_dist);
                local = vsub(local, scaled);
            }
        }
        let mut xform = [
            rdq(c, IDENTITY),
            rdq(c, IDENTITY + 0x10),
            rdq(c, IDENTITY + 0x20),
            rdq(c, IDENTITY + 0x30),
        ];
        let pos = [
            vu(rdf(c, bound + BOX_POS)),
            vu(rdf(c, bound + BOX_POS + 4)),
            vu(rdf(c, bound + BOX_POS + 8)),
            VuF32::ONE,
        ];
        xform[3] = vecmat(&xform, pos);
        let ang = rdf(c, bound + BOX_ROT_PITCH);
        let r = rotation(c, buf, 0xf8, X_AXIS, ang)?;
        xform = rotate_matrix(&xform, &r);
        let ang = rdf(c, bound + BOX_ROT_ROLL);
        let r = rotation(c, buf, 0x100, Y_AXIS, ang)?;
        xform = rotate_matrix(&xform, &r);
        let ang = rdf(c, bound + BOX_ROT_HEADING);
        let r = rotation(c, buf, 0x108, Z_AXIS, ang)?;
        xform = rotate_matrix(&xform, &r);
        let out = vecmat(&xform, local);
        wrq(c, point, out);
        wr32(c, point.wrapping_add(POINT_W), ONE_BITS);
        Ok(())
    })
}

// --- CameraTriggerMan_Load. --------------------------------------------------------------------

/// `int CameraTriggerMan_Load(this, file)` (0x16cdc8): loads the trigger file; when that returns
/// zero, clears the `+0x20` word of each trigger region in the list at `this + 0` (`count` at
/// `this + 4`), and returns zero. Nonzero returns are the callee's whole 64-bit answer.
pub fn camera_trigger_man_load(c: &mut Cpu, this: u64, file: u64) -> R<u64> {
    c.g[A0][0] = this;
    c.g[A1][0] = file;
    call_ptr(c, CAMERA_TRIGGER_MAN_LOAD_FILE, LOAD_FILE_RET)?;
    let err = c.g[V0][0];
    if err != 0 {
        return Ok(err);
    }
    let this = this as u32;
    let count = rd32(c, this + LIST_COUNT) as i32;
    if count > 0 {
        let mut i: i32 = 0;
        loop {
            let ptrs = rd32(c, this + LIST_TRIGGERS);
            let idx = (i as u32).wrapping_shl(2);
            let trigger = rd32(c, ptrs.wrapping_add(idx));
            wr32(c, trigger.wrapping_add(TRIGGER_CLEARED), 0);
            i = i.wrapping_add(1);
            let count = rd32(c, this + LIST_COUNT) as i32;
            if (i as i64) < (count as i64) {
                continue;
            }
            break;
        }
    }
    Ok(0)
}

// --- Adapters. ---------------------------------------------------------------------------------

/// Finish a function that made calls: put the caller's return address back (nothing if a callee
/// unwound).
fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// Finish a function returning a whole 64-bit `v0`.
fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_camera_box_bound_obj_clamp_point(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = camera_box_bound_obj_clamp_point(c, arg(c, 0), arg(c, 1));
    done_void(c, ra, r);
}

fn a_camera_trigger_man_load(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = camera_trigger_man_load(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0016_f068,
        a_camera_box_bound_obj_clamp_point,
        "CameraBoxBoundObj_ClampPoint",
    ),
    (
        0x0016_cdc8,
        a_camera_trigger_man_load,
        "CameraTriggerMan_Load",
    ),
];

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, Map, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, fill, put_vec};

    const SEEDS: u32 = 200;
    const GATE: u32 = DATA + 0x48b0;
    const MAGIC: u32 = 0x5e32_001c;
    /// The private fixture range of this list.
    const FIX: u32 = DATA + 0x174_0000;

    // Fixture of the box clamp.
    const BOX: u32 = FIX;
    const POINT: u32 = FIX + 0x100;
    const ONE: u32 = 0x3f80_0000;

    // Fixture of the trigger manager's load.
    const LOAD_FIX: u32 = FIX + 0x8000;
    const LOAD_ERR: u32 = LOAD_FIX;
    const LOAD_RES: u32 = LOAD_FIX + 8;
    const LOAD_FILE: u32 = LOAD_FIX + 0x20;
    const LOAD_LIST: u32 = LOAD_FIX + 0x100;
    const LOAD_PTRS: u32 = LOAD_FIX + 0x200;
    const LOAD_TRIG: u32 = LOAD_FIX + 0x1000;
    const LOAD_TRIGGERS: u32 = 8;

    fn arm(c: &mut Cpu) {
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s10::OVERRIDE_0031BE50),
            fake_sincos,
            prev_cell(fake_sincos),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s02::OVERRIDE_0016C170),
            fake_load_file,
            prev_cell(fake_load_file),
        );
        c.bus.write32(GATE, MAGIC);
    }

    fn fake_sincos(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_sincos),
                ssx3_ee::s10::f_0031be50__generated,
            );
        }
        let x = FpuF32(c.f[12]);
        let sp = c.g[A0][0] as u32;
        let cp = c.g[A1][0] as u32;
        c.bus.write32(sp, (x * fc(0.75) - fc(0.125)).0);
        c.bus.write32(cp, (x * fc(0.5) + fc(0.25)).0);
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_load_file(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_load_file),
                ssx3_ee::s02::f_0016c170__generated,
            );
        }
        c.g[V0][0] = c.bus.read64(LOAD_ERR);
        c.pc = c.g[RA][0] as u32;
    }

    /// `fSinCos` reads only `f12`; the old bodies leave their own scratch in `f13`.
    fn box_map(c: &mut Cpu, rec: &[u64; 7]) -> Map {
        match fakes::kernel_map(c, rec) {
            Map::Keep => {}
            other => return other,
        }
        if rec[0] as u32 == SIN_COS {
            let mut x = *rec;
            x[6] = 0;
            return Map::As(x);
        }
        Map::Keep
    }

    fn bits(x: f32) -> u32 {
        x.to_bits()
    }

    /// A float in `[-range, range)`; ordinary values only.
    fn sym(r: &mut Rng, range: f32) -> f32 {
        let u = r.next_u32() as f32 / u32::MAX as f32;
        (u * 2.0 - 1.0) * range
    }

    fn put_box(c: &mut Cpu, r: &mut Rng, seed: u32) {
        let standard = seed % 7 != 0;
        if standard {
            put_vec(c, X_AXIS, [ONE, 0, 0, 0]);
            put_vec(c, Y_AXIS, [0, ONE, 0, 0]);
            put_vec(c, Z_AXIS, [0, 0, ONE, 0]);
        } else {
            // Unit axes with all three components exercised.
            put_vec(c, X_AXIS, [bits(0.6), bits(0.8), 0, 0]);
            put_vec(c, Y_AXIS, [0, bits(0.6), bits(0.8), 0]);
            put_vec(c, Z_AXIS, [bits(0.8), 0, bits(0.6), 0]);
        }
        if seed % 13 == 0 {
            // Non-identity start matrix: the function reads it from memory.
            for (i, row) in [
                [bits(1.25), bits(0.25), 0, 0],
                [0, bits(1.25), bits(0.25), 0],
                [bits(0.25), 0, bits(1.25), 0],
                [0, 0, 0, ONE],
            ]
            .iter()
            .enumerate()
            {
                put_vec(c, IDENTITY + 0x10 * i as u32, *row);
            }
        } else {
            for (i, row) in [
                [ONE, 0, 0, 0],
                [0, ONE, 0, 0],
                [0, 0, ONE, 0],
                [0, 0, 0, ONE],
            ]
            .iter()
            .enumerate()
            {
                put_vec(c, IDENTITY + 0x10 * i as u32, *row);
            }
        }
        let pos = [sym(r, 80.0), sym(r, 80.0), sym(r, 80.0)];
        let size = [
            0.5 + (r.next_u32() % 500) as f32 / 100.0,
            0.5 + (r.next_u32() % 500) as f32 / 100.0,
            0.5 + (r.next_u32() % 500) as f32 / 100.0,
        ];
        let mut rot = [sym(r, 3.2), sym(r, 3.2), sym(r, 3.2)];
        if seed % 5 == 4 {
            rot = [0.0, 0.0, 0.0];
        }
        for i in 0..3 {
            put32(c, BOX + BOX_POS + 4 * i as u32, bits(pos[i]));
            put32(c, BOX + BOX_ROT_HEADING + 4 * i as u32, bits(rot[i]));
            put32(c, BOX + BOX_SIZE + 4 * i as u32, bits(size[i]));
        }
        let k = 1000.0f32;
        let off = match seed % 5 {
            0 => [0.0, 0.0, 0.0],
            1 => [k, k, k],
            2 => [k, -k, k],
            3 => [-k, -k, -k],
            _ => [k, -k, k],
        };
        let pt = [
            bits(pos[0] + off[0]),
            bits(pos[1] + off[1]),
            bits(pos[2] + off[2]),
            ONE,
        ];
        put_vec(c, POINT, pt);
        // Both sides of the one-time axis cache. With the flag set the table must already be
        // there (a different basis from the rotation axes, so skipping the copy is visible).
        let flag = seed % 2;
        if flag == 0 {
            fill(c, r, BOX_AXES, 0xc);
        } else {
            put_vec(c, BOX_AXES, [0, ONE, 0, 0]);
            put_vec(c, BOX_AXES + 0x10, [0, 0, ONE, 0]);
            put_vec(c, BOX_AXES + 0x20, [ONE, 0, 0, 0]);
        }
        put32(c, GAME_GP + AXES_INIT_FLAG, flag);
    }

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put_ptr(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    /// Fixture branches: the axis cache initialized (`flag == 0`) and skipped (`flag == 1`);
    /// each of the three minimum-plane checks (`dmin`) taken and skipped; each of the three
    /// maximum-plane checks (`dmax`) taken and skipped; all six `fSinCos` calls; standard and
    /// non-standard axes and identity / non-identity start matrices. Unreached: none.
    #[test]
    fn camera_box_bound_obj_clamp_point_boundary() {
        fakes::boundary_mapped(
            ssx3_ee::s02::f_0016f068__generated,
            a_camera_box_bound_obj_clamp_point,
            SEEDS,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x5e32_001c_0001, 0);
                c.pc = 0x0016_f068;
                arm(c);
                put_box(c, &mut r, seed);
                c.g[A0][0] = sx(BOX);
                c.g[A1][0] = sx(POINT);
            },
            box_map,
            &[],
        );
    }

    fn old_load(c: &mut Cpu) {
        ssx3_ee::s02::f_0016cdc8__generated(c);
        let v = c.g[V0][0];
        c.bus.write64(LOAD_RES, v);
    }

    fn typed_load(c: &mut Cpu) {
        a_camera_trigger_man_load(c);
        let v = c.g[V0][0];
        c.bus.write64(LOAD_RES, v);
    }

    /// Fixture branches: nonzero `LoadFile` answers (ordinary, high-word-only and negative;
    /// returned whole) and zero; negative / zero counts skipping the loop; positive counts
    /// entering it; the loop continuing and exiting. Unreached: none.
    #[test]
    fn camera_trigger_man_load_boundary() {
        fakes::boundary(old_load, typed_load, SEEDS, &|c, seed| {
            let mut r = fakes::machine(c, seed, 0x5e32_001c_0002, 0);
            c.pc = 0x0016_cdc8;
            arm(c);
            c.g[A0][0] = sx(LOAD_LIST);
            c.g[A1][0] = sx(LOAD_FILE);
            // Nonzero answers: an ordinary value, a high-word-only value (the whole 64-bit
            // v0 is observable) and a negative one. Zero enters the clearing loop.
            let err: u64 = match seed % 8 {
                0 => 0xdead_beef_0000_0000,
                1 => 0x0000_0000_0000_0001,
                2 => 0xffff_ffff_ffff_ffff,
                3 => 0x0000_0001_0000_0000,
                _ => 0,
            };
            c.bus.write64(LOAD_ERR, err);
            let count: i32 = match seed % 6 {
                0 => -3,
                1 => 0,
                2 => 1,
                3 => 3,
                4 => 7,
                _ => 2,
            };
            put_ptr(c, LOAD_LIST, LOAD_PTRS);
            put_ptr(c, LOAD_LIST + 4, count as u32);
            fill(c, &mut r, LOAD_TRIG, LOAD_TRIGGERS * 0x40 / 4);
            for i in 0..LOAD_TRIGGERS {
                put_ptr(c, LOAD_PTRS + 4 * i, LOAD_TRIG + 0x40 * i);
            }
        });
    }
}
