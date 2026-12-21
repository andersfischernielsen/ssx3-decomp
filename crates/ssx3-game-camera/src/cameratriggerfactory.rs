//! `src/camera/trigger/cameratriggerfactory.cpp`, native: the point bound volume's clamp and the
//! bound object's field getters. The object's layout is [`crate::cameratriggerman`]'s.
//!
//! Not reproduced on purpose: cycle charges, the point clamp's stack copy of the point and the
//! `v0` it leaves. Kernel services: none.

use crate::abi::{arg, arg64, ret, set_ret};
use crate::camera_6::wrq;
use crate::cameratriggerman::{point3, B_ANGLE_X, B_ANGLE_Y, B_ANGLE_Z, B_SCALE};
use crate::ps2f::VuF32;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// `void CameraPointBoundObj_ClampPoint(CameraPointBoundObj* b, Vec4* point)` (0x176808): the
/// point becomes the object's position (its first member), `w = 1.0` (one quadword store).
pub fn camera_point_bound_obj_clamp_point(c: &mut Cpu, b: u32, point: u32) {
    let v = point3(c, b, VuF32::ONE);
    wrq(c, point, v);
}

/// `float* CameraBoundObj_GetRotX(b)` (0x176448): the angle about the world Z axis.
pub fn camera_bound_obj_get_rot_x(b: u32) -> u32 {
    b.wrapping_add(B_ANGLE_Z)
}

/// `float* CameraBoundObj_GetRotY(b)` (0x176450): the angle about the world X axis.
pub fn camera_bound_obj_get_rot_y(b: u32) -> u32 {
    b.wrapping_add(B_ANGLE_X)
}

/// `float* CameraBoundObj_GetField14(b)` (0x176458): the angle about the world Y axis.
pub fn camera_bound_obj_get_field14(b: u32) -> u32 {
    b.wrapping_add(B_ANGLE_Y)
}

/// `Vec3* CameraBoundObj_GetScale(b)` (0x176460): the scale.
pub fn camera_bound_obj_get_scale(b: u32) -> u32 {
    b.wrapping_add(B_SCALE)
}

// --- Adapters. ---------------------------------------------------------------------------------

fn a_camera_point_bound_obj_clamp_point(c: &mut Cpu) {
    camera_point_bound_obj_clamp_point(c, arg(c, 0), arg(c, 1));
    ret(c);
}

/// The position is the object's first member: `v0` is the whole `a0`, as the old body moves it.
fn a_camera_bound_obj_get_position(c: &mut Cpu) {
    c.g[V0][0] = arg64(c, 0);
    ret(c);
}

macro_rules! field_adapter {
    ($name:ident, $f:ident) => {
        fn $name(c: &mut Cpu) {
            let r = $f(arg(c, 0));
            set_ret(c, r);
            ret(c);
        }
    };
}

field_adapter!(a_camera_bound_obj_get_rot_x, camera_bound_obj_get_rot_x);
field_adapter!(a_camera_bound_obj_get_rot_y, camera_bound_obj_get_rot_y);
field_adapter!(a_camera_bound_obj_get_field14, camera_bound_obj_get_field14);
field_adapter!(a_camera_bound_obj_get_scale, camera_bound_obj_get_scale);

/// Installed after `game::overrides()`: replaces the register-level bodies.
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0017_6808,
        a_camera_point_bound_obj_clamp_point,
        "CameraPointBoundObj_ClampPoint",
    ),
    (
        0x0017_6440,
        a_camera_bound_obj_get_position,
        "CameraBoundObj_GetPosition",
    ),
    (
        0x0017_6448,
        a_camera_bound_obj_get_rot_x,
        "CameraBoundObj_GetRotX",
    ),
    (
        0x0017_6450,
        a_camera_bound_obj_get_rot_y,
        "CameraBoundObj_GetRotY",
    ),
    (
        0x0017_6458,
        a_camera_bound_obj_get_field14,
        "CameraBoundObj_GetField14",
    ),
    (
        0x0017_6460,
        a_camera_bound_obj_get_scale,
        "CameraBoundObj_GetScale",
    ),
];

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::cameratriggerman::tests::{
        args, pick, put32, rf, run, with_v0, COORDS, OBJ, POINT, RESULT,
    };
    use crate::difftest::put_vec;

    /// Object words of every kind, the point at each word alignment and on the object itself.
    #[test]
    fn camera_point_bound_obj_clamp_point_boundary() {
        run(
            0x0017_6808,
            ssx3_ee::s02::f_00176808__generated,
            a_camera_point_bound_obj_clamp_point,
            &|c, r| {
                for k in 0..8 {
                    let v = rf(r, &COORDS);
                    put32(c, OBJ + 4 * k, v);
                }
                let v = [0; 4].map(|_| rf(r, &COORDS));
                put_vec(c, POINT, v);
                let point = pick(r, &[POINT, POINT + 4, POINT + 8, POINT + 0xc, OBJ]);
                args(c, r, &[OBJ, point]);
            },
        );
    }

    /// A getter against its twin, `v0` compared whole: objects anywhere, up to the top of the
    /// address space (the sum wraps; `v0` is the sign-extended word), with random upper words.
    macro_rules! getter_boundary {
        ($test:ident, $entry:expr, $old:path, $typed:ident) => {
            #[test]
            fn $test() {
                with_v0!(old, $old);
                with_v0!(typed, $typed);
                run($entry, old, typed, &|c, r| {
                    let edge = [0, 0x7fff_fff0, 0xffff_fff0, 0xffff_fffc];
                    let b = if r.next_u32() % 2 == 0 {
                        pick(r, &edge)
                    } else {
                        r.next_u32()
                    };
                    args(c, r, &[b]);
                });
            }
        };
    }

    getter_boundary!(
        camera_bound_obj_get_position_boundary,
        0x0017_6440,
        ssx3_ee::s02::f_00176440__generated,
        a_camera_bound_obj_get_position
    );
    getter_boundary!(
        camera_bound_obj_get_rot_x_boundary,
        0x0017_6448,
        ssx3_ee::s02::f_00176448__generated,
        a_camera_bound_obj_get_rot_x
    );
    getter_boundary!(
        camera_bound_obj_get_rot_y_boundary,
        0x0017_6450,
        ssx3_ee::s02::f_00176450__generated,
        a_camera_bound_obj_get_rot_y
    );
    getter_boundary!(
        camera_bound_obj_get_field14_boundary,
        0x0017_6458,
        ssx3_ee::s02::f_00176458__generated,
        a_camera_bound_obj_get_field14
    );
    getter_boundary!(
        camera_bound_obj_get_scale_boundary,
        0x0017_6460,
        ssx3_ee::s02::f_00176460__generated,
        a_camera_bound_obj_get_scale
    );
}
