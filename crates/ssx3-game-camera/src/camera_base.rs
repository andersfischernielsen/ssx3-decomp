//! The camera base class: construction, yaw and the world-to-camera matrix.
//! The matrix is [`VuF32`] math in the order of the game's VU0 code. `VU0_SaveContext` stores
//! VU0 state in memory, so the registers that code left (VF1 to VF15, ACC) are written as it left
//! them; the status and MAC flags are not reproduced.

use crate::abi;
use crate::call::{Unwound, call_ptr};
use crate::chase_view::returning;
use crate::guest::Addr;
use crate::ps2f::{FpuF32, Vec4, VuF32, madd4, mul4, vu0_scratch};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::{A1, A2, A3, AT, GP, V0, V1};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, icall};
use ssx3_game_base::race::{camera_base, read_camera_base};

const VTABLE: u32 = 0x0045_b8b0;
const VIEW: u32 = 0x40;
const VTABLE_FIELD: u32 = 0x90;

const DEFAULT_FORWARD: Addr = Addr(0x004f_f140);
/// The world (Z up) to camera axis permutation, built at boot.
const AXIS_REMAP: Addr = Addr(0x004c_53a0);

const ATAN: u32 = 0x0031_c228;
const UPDATE_MATRICES: u32 = 0x0015_d928;

/// Yaw when the ratio has no denominator, by the sign of the numerator.
const GP_YAW_NEGATIVE: u32 = 0x6cc0;
const GP_YAW_POSITIVE: u32 = 0x6cbc;
/// Quadrant corrections: added for a positive numerator, else subtracted.
const GP_TURN_POSITIVE: u32 = 0x6cb8;
const GP_TURN_NEGATIVE: u32 = 0x6cb4;

const XYZW: u8 = 0b1111;

/// A quadword as the camera's four-word field.
fn lanes(v: Vec4) -> [u32; 4] {
    [v.x.0, v.y.0, v.z.0, v.w.0]
}

/// Reset the eye, rotation and forward direction. Returns the three vectors.
fn construct(c: &mut Cpu, camera: Addr) -> [Vec4; 3] {
    let eye = Vec4::default();
    let rotation = Vec4 {
        x: VuF32::ZERO,
        y: VuF32::ONE,
        z: VuF32::ZERO,
        w: VuF32::ONE,
    };
    camera.off(VTABLE_FIELD).write_u32(c, VTABLE);
    camera_base(c, camera.0, |cam| {
        cam.eye = lanes(eye);
        cam.orientation = lanes(rotation);
    });
    // The default direction may lie inside the camera's own block: read it from guest RAM
    // as the writes above left it.
    c.release_object(camera.0);
    let forward = DEFAULT_FORWARD.read_vec4(c);
    camera_base(c, camera.0, |cam| cam.direction = lanes(forward));
    [eye, rotation, forward]
}

fn a_construct(c: &mut Cpu) {
    let camera = abi::arg64(c, 0);
    let [eye, rotation, forward] = construct(c, Addr(camera as u32));
    abi::set_reg(c, V0, camera);
    abi::set_gpr128(c, V1, forward.to_bits());
    abi::set_gpr128(c, A1, rotation.to_bits());
    abi::set_word(c, A2, DEFAULT_FORWARD.0);
    abi::set_gpr128(c, A3, eye.to_bits());
    abi::set_word(c, AT, FpuF32::ONE.0);
    abi::set_fret(c, FpuF32::ONE);
    abi::ret(c);
}

fn gp_float(c: &mut Cpu, below: u32) -> FpuF32 {
    Addr(abi::r32(c, GP).wrapping_sub(below)).read_fpu(c)
}

/// Yaw of the camera's rotation quaternion, in radians.
fn yaw(c: &mut Cpu, camera: Addr) -> Result<FpuF32, Unwound> {
    let q = read_camera_base(c, camera.0, |g| g.orientation);
    let [x, y, z, w] = q.map(FpuF32);
    let (xx, zz) = (x * x, z * z);
    let (wx, wz) = (w * x, w * z);
    let half = y * x - wz;
    let squares = zz + xx;
    let twice = squares + squares;
    let sine = half + half;
    let cosine = FpuF32::ONE - twice;
    let half_tilt = y * z + wx;
    let tilt = half_tilt + half_tilt;
    // The arctangent and, without it, the caller see the products.
    let products = [tilt, twice, half, z, x, wx, xx, wz, FpuF32::ONE];
    c.f[..9].copy_from_slice(&products.map(|v| v.0));
    abi::set_word(c, AT, FpuF32::ONE.0);

    if sine.eq_s(FpuF32::ZERO) {
        if cosine.eq_s(FpuF32::ZERO) {
            abi::set_fcc(c, true);
            return Ok(cosine);
        }
        let positive = FpuF32::ZERO.le(cosine);
        abi::set_fcc(c, positive);
        let constant = if positive {
            GP_YAW_POSITIVE
        } else {
            GP_YAW_NEGATIVE
        };
        return Ok(gp_float(c, constant));
    }

    abi::set_fcc(c, false);
    let atan = Args::new()
        .float(0, cosine.div(sine).0)
        .returning_to(0x0015_d834);
    let mut yaw = FpuF32(icall(c, ATAN, &atan)?.f0);
    if abi::c_lt_s(c, sine, FpuF32::ZERO) {
        yaw = if abi::c_lt_s(c, FpuF32::ZERO, cosine) {
            yaw + gp_float(c, GP_TURN_POSITIVE)
        } else {
            yaw - gp_float(c, GP_TURN_NEGATIVE)
        };
    }
    abi::set_fpr(c, 8, yaw);
    Ok(yaw)
}

fn a_yaw(c: &mut Cpu) {
    let camera = Addr(abi::arg(c, 0));
    returning(c, |c| {
        let yaw = yaw(c, camera)?;
        abi::set_fret(c, yaw);
        Ok(())
    });
}

type Lanes = [VuF32; 4];

const ZERO: VuF32 = VuF32::ZERO;
const ONE: VuF32 = VuF32::ONE;
/// The constant register VF0.
const VF0: Lanes = [ZERO, ZERO, ZERO, ONE];

/// The rotation rows of quaternion `q`, as the game's VU0 code builds them in VF10 to VF12. Their
/// w lanes are the VU's self-subtraction, +0 for every input. With VF1.xyz
/// = 1, VF5 the doubled axes, VF6 the doubled squares (`vmul`), VF7 the doubled products with w
/// and VF8 the doubled products of two axes (`vopmula`, then `vmadd` by VF0 squared), the
/// diagonal is one minus two doubled squares (`vsuba`, `vmsub`) and the rest sums and differences
/// of the products (`vadda` from VF0, `vmadd` / `vmsub`).
fn rotation_rows(q: Lanes) -> [Lanes; 3] {
    let doubled = [q[0] + q[0], q[1] + q[1], q[2] + q[2]];
    let squares = [doubled[0] * q[0], doubled[1] * q[1], doubled[2] * q[2]];
    let with_w = doubled.map(|d| d * q[3]);
    let outer = [doubled[1] * q[2], doubled[2] * q[0], doubled[0] * q[1]];
    let axes = outer.map(|a| VuF32::madd(a, ZERO, ZERO));
    let from = |a: VuF32| ZERO + a;
    [
        [
            VuF32::msub(ONE - squares[1], ONE, squares[2]),
            VuF32::madd(from(axes[2]), ONE, with_w[2]),
            VuF32::msub(from(axes[1]), ONE, with_w[1]),
            ZERO,
        ],
        [
            VuF32::msub(from(axes[2]), ONE, with_w[2]),
            VuF32::msub(ONE - squares[2], ONE, squares[0]),
            VuF32::madd(from(axes[0]), ONE, with_w[0]),
            ZERO,
        ],
        [
            VuF32::madd(from(axes[1]), ONE, with_w[1]),
            VuF32::msub(from(axes[0]), ONE, with_w[0]),
            VuF32::msub(ONE - squares[0], ONE, squares[1]),
            ZERO,
        ],
    ]
}

/// `row` times `matrix` (`vmula` / `vmadda` / `vmadda` by the broadcast lanes of `row`, then
/// `vmadd`), and the accumulator before the last step.
fn transform(matrix: &[Lanes; 4], row: Lanes) -> (Lanes, Lanes) {
    let acc = mul4(matrix[0], [row[0]; 4]);
    let acc = madd4(acc, matrix[1], [row[1]; 4]);
    let acc = madd4(acc, matrix[2], [row[2]; 4]);
    (madd4(acc, matrix[3], [row[3]; 4]), acc)
}

fn vec4([x, y, z, w]: Lanes) -> Vec4 {
    Vec4 { x, y, z, w }
}

/// Rebuild the view matrix: the rotation times the axis permutation, then the
/// negated eye transformed by that for the translation. Returns the eye.
fn update_matrices(c: &mut Cpu, camera: Addr) -> [FpuF32; 3] {
    let remap: [[u32; 4]; 4] = std::array::from_fn(|i| {
        let row = AXIS_REMAP.off(16 * i as u32);
        [0, 4, 8, 12].map(|lane| row.off(lane).read_u32(c))
    });
    let orientation = camera_base(c, camera.0, |cam| {
        for (i, row) in remap.iter().enumerate() {
            cam.view_matrix[4 * i..4 * i + 4].copy_from_slice(row);
        }
        cam.orientation
    });
    let remap = remap.map(|row| row.map(VuF32));
    let rotation = rotation_rows(orientation.map(VuF32));
    // The rows and the constant VF0 as the last row, times the permutation.
    let rows = [rotation[0], rotation[1], rotation[2], VF0];
    let view: [Lanes; 4] = rows.map(|row| transform(&remap, row).0);
    let eye = camera_base(c, camera.0, |cam| {
        for (i, row) in view.iter().enumerate() {
            cam.view_matrix[4 * i..4 * i + 4].copy_from_slice(&row.map(|v| v.0));
        }
        let [x, y, z, _] = cam.eye;
        [x, y, z].map(FpuF32)
    });

    let [x, y, z] = eye.map(|v| VuF32((-v).0));
    let back = [x, y, z, ONE];
    let (translation, acc) = transform(&view, back);
    camera_base(c, camera.0, |cam| {
        cam.view_matrix[12..16].copy_from_slice(&translation.map(|v| v.0))
    });

    // What the game's code leaves: VF1.xyz one over the permutation's first row, its next two
    // rows in VF2 and VF3, the view rows in VF4 to VF7 and VF13 to VF15, the negated eye in VF8,
    // the last rotation rows and VF0 in VF9 to VF11, the translation in VF12.
    let one = [ONE, ONE, ONE, remap[0][3]];
    let left = [
        one,
        remap[1],
        remap[2],
        view[0],
        view[1],
        view[2],
        view[3],
        back,
        rows[1],
        rows[2],
        rows[3],
        translation,
        view[1],
        view[2],
        view[3],
    ];
    for (i, v) in left.into_iter().enumerate() {
        vu0_scratch::set_vf(c, 1 + i, XYZW, vec4(v));
    }
    vu0_scratch::set_acc(c, XYZW, vec4(acc));
    eye
}

fn a_update_matrices(c: &mut Cpu) {
    let camera = Addr(abi::arg(c, 0));
    let [x, y, z] = update_matrices(c, camera);
    let left = [x, FpuF32::ONE, -y, y, -x, z, -z];
    c.f[..7].copy_from_slice(&left.map(|v| v.0));
    abi::set_word(c, V0, AXIS_REMAP.0);
    abi::set_word(c, V1, camera.off(VIEW).0);
    abi::set_word(c, AT, FpuF32::ONE.0);
    abi::ret(c);
}

/// The base class update only rebuilds the matrices.
fn a_update(c: &mut Cpu) {
    returning(c, |c| call_ptr(c, UPDATE_MATRICES, 0x0016_8070));
}

/// CameraBase_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_construct(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const START: u32 = 0x0015d698;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(START))
        .rehooked(a_construct)
    {
        return ssx3_game_base::call::gcall(c, START, [x0]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(START, [ssx3_ee_rt::cpu::sx(x0), 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = START;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let camera = ssx3_ee_rt::cpu::sx(x0);
        let [eye, rotation, forward] = construct(c, Addr(camera as u32));
        abi::set_reg(c, V0, camera);
        abi::set_gpr128(c, V1, forward.to_bits());
        abi::set_gpr128(c, A1, rotation.to_bits());
        abi::set_word(c, A2, DEFAULT_FORWARD.0);
        abi::set_gpr128(c, A3, eye.to_bits());
        abi::set_word(c, AT, FpuF32::ONE.0);
        abi::set_fret(c, FpuF32::ONE);
        abi::ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0015_d698, a_construct, "CameraBase_ctor"),
    (0x0015_d780, a_yaw, "CameraBase_GetYaw"),
    (0x0015_d928, a_update_matrices, "CameraBase_UpdateMatrices"),
    (0x0016_8060, a_update, "CameraBase_Update"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::camera_dispatch::tests::{
        GATE, MAGIC, callee, camera_fakes, run, setup, variants, wide,
    };
    use crate::difftest::{DATA, GAME_GP, Rng, fakes, fill, put_vec};

    use ssx3_ee_rt::cpu::reg::A0;
    use ssx3_ee_rt::vu0::{Src, Vu0, W, X, Y, Z};

    const CAMERA: u32 = DATA + 0x5000;

    camera_fakes! {
        fake_atan s10 OVERRIDE_0031C228 f_0031c228__generated 0x0031_c228 |_, _| {};
        fake_matrices s01 OVERRIDE_0015D928 f_0015d928__generated 0x0015_d928 |_, _| {};
    }

    // The default direction is read last: a camera over it sees its own rotation
    // or vtable pointer there.
    #[test]
    fn camera_base_ctor_boundary() {
        fakes::boundary_mapped(
            |c| run(c, a_construct),
            12,
            &|c, seed| {
                let mut r = setup(c, 0x0015_d698, seed);
                let camera = [CAMERA, 0x004f_f110, 0x004f_f0b0][(seed % 3) as usize];
                fill(c, &mut r, camera, 0x30);
                fill(c, &mut r, DEFAULT_FORWARD.0, 4);
                c.g[A0][0] = wide(&mut r, camera);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // Both constants and the zero for a zero sine, then the arctangent with each
    // sign of the sine and cosine.
    #[test]
    fn camera_base_get_yaw_boundary() {
        hook_fakes();
        const DIRECT: [[f32; 4]; 6] = [
            [0.0, 0.0, 0.0, 1.0],
            [1.0, 0.0, 0.0, 0.0],
            [0.5, 0.5, 0.5, 0.5],
            [0.5, 0.0, 0.5, 0.0],
            [0.0, 0.7, 0.8, 0.0],
            [0.6, 0.0, 0.0, 0.8],
        ];
        const THROUGH_ATAN: [[f32; 4]; 7] = [
            [0.25, 0.75, 0.125, 0.5],
            [0.25, -0.75, 0.125, 0.5],
            [0.75, 0.5, 0.5, -0.25],
            [0.75, -0.5, 0.5, 0.25],
            [0.5, 0.0, 0.5, 0.75],
            [0.5, 0.75, 0.5, 0.0],
            [3.0, -2.0, 0.0, 7.0],
        ];
        fakes::boundary_mapped(
            |c| run(c, a_yaw),
            12 + 5 * 14,
            &|c, seed| {
                let mut r = setup(c, 0x0015_d780, seed);
                let q = if seed < 12 {
                    DIRECT[(seed % 6) as usize].map(f32::to_bits)
                } else {
                    let shape = variants(c, seed - 12, 1);
                    if shape < 7 {
                        THROUGH_ATAN[shape as usize].map(f32::to_bits)
                    } else {
                        [(); 4].map(|()| r.f32(1.0))
                    }
                };
                put_vec(c, CAMERA + 0x30, q);
                for (i, at) in [0x6cc0, 0x6cbc, 0x6cb8, 0x6cb4].into_iter().enumerate() {
                    c.bus
                        .write32(GAME_GP - at, (1.25 + 0.5 * i as f32).to_bits());
                }
                c.g[A0][0] = wide(&mut r, CAMERA);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // Arbitrary rotations, extreme values, the game's permutation and
    // arbitrary matrices, and a view matrix that overlaps the permutation.
    #[test]
    fn camera_base_update_matrices_boundary() {
        fakes::boundary_mapped(
            |c| run(c, a_update_matrices),
            60,
            &|c, seed| {
                let mut r = setup(c, 0x0015_d928, seed);
                let camera = if seed % 5 == 4 { 0x004c_5370 } else { CAMERA };
                fill(c, &mut r, camera, 0x30);
                let word = |r: &mut Rng| match seed / 15 {
                    0 | 1 => r.f32(1.0),
                    2 => r.edge_f32(),
                    _ => r.next_u32(),
                };
                for i in 0..8 {
                    let bits = word(&mut r);
                    c.bus.write32(camera + 0x20 + 4 * i, bits);
                }
                for i in 0..16u32 {
                    let bits = if seed < 15 {
                        [0, 0x3f80_0000][usize::from([1, 6, 8, 15].contains(&i))]
                    } else {
                        word(&mut r)
                    };
                    c.bus.write32(AXIS_REMAP.0 + 4 * i, bits);
                }
                c.g[A0][0] = wide(&mut r, camera);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // Lanes the masks leave alone: the w lanes of VF10 to VF12 (each subtracted from itself, +0,
    // then a row's w), VF5.w and ACC.w, zero, negative or edge values. The flags are not
    // reproduced (the game's own operations set the sticky zero flag).
    #[test]
    fn camera_base_update_matrices_masked_lanes_boundary() {
        fakes::boundary_mapped(
            |c| run(c, a_update_matrices),
            12,
            &|c, seed| {
                let mut r = setup(c, 0x0015_d928, seed);
                let rotation = [[0x3f00_0000; 4], [0, 0, 0, 0x7f7f_ffff]][seed as usize % 2];
                put_vec(c, CAMERA + 0x20, [(-1.0f32).to_bits(); 4]);
                put_vec(c, CAMERA + 0x30, rotation);
                for i in 0..16u32 {
                    let one = [1, 6, 8, 15].contains(&i);
                    c.bus
                        .write32(AXIS_REMAP.0 + 4 * i, u32::from(one) * 0x3f80_0000);
                }
                let rows: [[u32; 4]; 3] = if seed < 2 {
                    [[0; 4]; 3]
                } else {
                    std::array::from_fn(|_| [(); 4].map(|()| r.edge_f32()))
                };
                let mut vu = c.vu0();
                for (row, lanes) in (10..13).zip(rows) {
                    vu.set_vf(row, lanes);
                }
                vu.set_vf(5, [0, 0, 0, (-1.0f32).to_bits()]);
                vu.set_acc([0, 0, 0, (-2.0f32).to_bits()]);
                vu.write_ctrl(16, 0);
                drop(vu);
                c.g[A0][0] = wide(&mut r, CAMERA);
            },
            fakes::kernel_map,
            &[],
        );
    }

    const ONLY_X: u8 = 0b1000;
    const ONLY_Y: u8 = 0b0100;
    const ONLY_Z: u8 = 0b0010;
    const ONLY_W: u8 = 0b0001;
    const XYZ: u8 = 0b1110;

    /// The game's VU0 code for the rotation rows (quaternion in VF4, rows into VF10 to VF12),
    /// as the old body ran it.
    fn vu_rotation_rows(vu: &mut dyn Vu0) {
        vu.add(XYZ, 1, 0, Src::Bc(0, W));
        vu.add(XYZ, 5, 4, Src::Vec(4));
        for row in 10..13 {
            vu.sub(ONLY_W, row, row, Src::Vec(row));
        }
        vu.mul(XYZ, 6, 5, Src::Vec(4));
        vu.mul(XYZ, 7, 5, Src::Bc(4, W));
        vu.opmula(5, 4);
        vu.madd(XYZ, 8, 0, Src::Vec(0));
        vu.suba(ONLY_X, 1, Src::Bc(6, Y));
        vu.msub(ONLY_X, 10, 1, Src::Bc(6, Z));
        vu.suba(ONLY_Y, 1, Src::Bc(6, Z));
        vu.msub(ONLY_Y, 11, 1, Src::Bc(6, X));
        vu.suba(ONLY_Z, 1, Src::Bc(6, X));
        vu.msub(ONLY_Z, 12, 1, Src::Bc(6, Y));
        vu.adda(ONLY_Y, 0, Src::Bc(8, Z));
        vu.madd(ONLY_Y, 10, 1, Src::Bc(7, Z));
        vu.adda(ONLY_Z, 0, Src::Bc(8, X));
        vu.madd(ONLY_Z, 11, 1, Src::Bc(7, X));
        vu.adda(ONLY_Y, 0, Src::Bc(8, X));
        vu.msub(ONLY_Y, 12, 1, Src::Bc(7, X));
        vu.adda(ONLY_Z, 0, Src::Bc(8, Y));
        vu.msub(ONLY_Z, 10, 1, Src::Bc(7, Y));
        vu.adda(ONLY_X, 0, Src::Bc(8, Z));
        vu.msub(ONLY_X, 11, 1, Src::Bc(7, Z));
        vu.adda(ONLY_X, 0, Src::Bc(8, Y));
        vu.madd(ONLY_X, 12, 1, Src::Bc(7, Y));
    }

    /// VF`out` = VF`row` times the matrix in VF4 to VF7.
    fn vu_transform(vu: &mut dyn Vu0, out: u8, row: u8) {
        vu.mula(XYZW, 4, Src::Bc(row, X));
        vu.madda(XYZW, 5, Src::Bc(row, Y));
        vu.madda(XYZW, 6, Src::Bc(row, Z));
        vu.madd(XYZW, out, 7, Src::Bc(row, W));
    }

    fn edge_lanes(r: &mut Rng) -> [u32; 4] {
        [(); 4].map(|()| r.edge_f32())
    }

    fn bits(v: Lanes) -> [u32; 4] {
        v.map(|x| x.0)
    }

    /// The rotation rows and both transforms against the game's VU0 code on the VU model, over
    /// edge-valued quaternions, permutations, eyes and masked lanes.
    #[test]
    fn matrix_math_matches_the_vu0_code() {
        let mut c = crate::difftest::fresh();
        let mut r = Rng(0x0410_15d9_28ca_3e01);
        for case in 0..20_000 {
            let remap: [[u32; 4]; 4] = std::array::from_fn(|_| edge_lanes(&mut r));
            let q = edge_lanes(&mut r);
            let eye = edge_lanes(&mut r);
            let start: [[u32; 4]; 32] = std::array::from_fn(|_| edge_lanes(&mut r));
            let acc = edge_lanes(&mut r);
            let mut vu = c.vu0();
            for (reg, v) in start.iter().enumerate().skip(1) {
                vu.set_vf(reg, *v);
            }
            vu.set_acc(acc);
            for (i, row) in remap.iter().enumerate() {
                vu.set_vf(1 + i, *row);
            }
            vu.set_vf(4, q);
            vu_rotation_rows(&mut *vu);
            let rows = [10, 11, 12].map(|reg| vu.vf(reg));
            for (i, row) in remap.iter().enumerate() {
                vu.set_vf(4 + i, *row);
            }
            let moved = [10, 11, 12, 0].map(|reg| vu.vf(reg));
            for (i, row) in moved.into_iter().enumerate() {
                vu.set_vf(8 + i, row);
            }
            for i in 0..4 {
                vu_transform(&mut *vu, 12 + i, 8 + i);
            }
            let view: [[u32; 4]; 4] = std::array::from_fn(|i| vu.vf(12 + i));
            for (i, row) in view.iter().enumerate() {
                vu.set_vf(4 + i, *row);
            }
            let back = [eye[0], eye[1], eye[2]].map(|v| (-FpuF32(v)).0);
            vu.set_vf(8, [back[0], back[1], back[2], FpuF32::ONE.0]);
            vu_transform(&mut *vu, 12, 8);
            let (translation, last) = (vu.vf(12), vu.acc());

            let rotation = rotation_rows(q.map(VuF32));
            assert_eq!(rotation.map(bits), rows, "case {case}: rows");
            let remap = remap.map(|row| row.map(VuF32));
            let native = [rotation[0], rotation[1], rotation[2], VF0];
            let native_view = native.map(|row| transform(&remap, row).0);
            assert_eq!(native_view.map(bits), view, "case {case}: view");
            let back = [back[0], back[1], back[2], FpuF32::ONE.0].map(VuF32);
            let (moved, acc) = transform(&native_view, back);
            assert_eq!((bits(moved), bits(acc)), (translation, last), "case {case}");
        }
    }

    #[test]
    fn camera_base_update_boundary() {
        hook_fakes();
        fakes::boundary_mapped(
            |c| run(c, a_update),
            10,
            &|c, seed| {
                let mut r = setup(c, 0x0016_8060, seed);
                variants(c, seed, 1);
                c.g[A0][0] = wide(&mut r, CAMERA);
            },
            fakes::kernel_map,
            &[],
        );
    }
}
