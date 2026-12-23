//! `src/camera/camera.cpp`, native (cluster n6, list `list-n6-camera-camera-8`): the camera
//! algorithms' empty virtual methods (`Reset`, `Update`, `GetTuning`, `PostUpdate`, `v10`), the
//! base and chase `GetResetFlag`s, the controller's empty `Update`, and the lazy and look-back
//! chase cameras' `GetEyeDrop` (0.0) and `GetTuning` (clears `out->+0x10`).
//!
//! All twelve are straight-line leaves: no calls, no locals. The typed bodies take the arguments
//! the C++ methods take (`this`, `out`); the adapters read them from `a0`/`a1`.
//! Not reproduced on purpose: cycle charges. Kernel services: none.

use crate::abi::{arg, ret, set_fret, set_ret};
use crate::chase_post::{store_tuning, ChaseTuning};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// `ChaseCameraAlgorithm::mResetFlag`.
const CHASE_RESET_FLAG: u32 = 0x2f0;
/// The word `GetTuning` clears in the tuning block (the fixtures read it).
#[cfg(test)]
const TUNING_CLEARED: u32 = 0x10;

/// `CameraAlgorithm_Reset`: empty.
fn camera_algorithm_reset() {}

fn a_camera_algorithm_reset(c: &mut Cpu) {
    camera_algorithm_reset();
    ret(c);
}

/// `CameraAlgorithm_Update`: empty.
fn camera_algorithm_update() {}

fn a_camera_algorithm_update(c: &mut Cpu) {
    camera_algorithm_update();
    ret(c);
}

/// `CameraAlgorithm_GetTuning`: empty.
fn camera_algorithm_get_tuning() {}

fn a_camera_algorithm_get_tuning(c: &mut Cpu) {
    camera_algorithm_get_tuning();
    ret(c);
}

/// `CameraAlgorithm_PostUpdate`: empty.
fn camera_algorithm_post_update() {}

fn a_camera_algorithm_post_update(c: &mut Cpu) {
    camera_algorithm_post_update();
    ret(c);
}

/// `CameraAlgorithm_v10_Empty`: empty.
fn camera_algorithm_v10_empty() {}

fn a_camera_algorithm_v10_empty(c: &mut Cpu) {
    camera_algorithm_v10_empty();
    ret(c);
}

/// `CameraAlgorithm_GetResetFlag`: always 0.
fn camera_algorithm_get_reset_flag() -> u32 {
    0
}

fn a_camera_algorithm_get_reset_flag(c: &mut Cpu) {
    let v = camera_algorithm_get_reset_flag();
    set_ret(c, v);
    ret(c);
}

/// `ChaseCameraAlgorithm_GetResetFlag`: `this->mResetFlag`.
fn chase_camera_algorithm_get_reset_flag(c: &mut Cpu, this: u32) -> u32 {
    c.lw(this.wrapping_add(CHASE_RESET_FLAG)) as u32
}

fn a_chase_camera_algorithm_get_reset_flag(c: &mut Cpu) {
    let this = arg(c, 0);
    let v = chase_camera_algorithm_get_reset_flag(c, this);
    set_ret(c, v);
    ret(c);
}

/// `CamController_Update`: empty.
fn cam_controller_update() {}

fn a_cam_controller_update(c: &mut Cpu) {
    cam_controller_update();
    ret(c);
}

/// `LazyChaseCameraAlgorithm_GetEyeDrop`: 0.0.
fn lazy_chase_camera_algorithm_get_eye_drop() -> f32 {
    0.0
}

fn a_lazy_chase_camera_algorithm_get_eye_drop(c: &mut Cpu) {
    let v = lazy_chase_camera_algorithm_get_eye_drop();
    set_fret(c, FpuF32(v.to_bits()));
    ret(c);
}

/// `LazyChaseCameraAlgorithm_GetTuning`: clears the word at `out + 0x10`.
fn lazy_chase_camera_algorithm_get_tuning(c: &mut Cpu, out: u32) {
    store_tuning(c, out, lazy_chase_camera_algorithm_get_tuning_value());
}

/// The owned core of the lazy getter (`ChaseCameraAlgorithm_PostUpdate` calls it directly): no
/// tuning.
pub fn lazy_chase_camera_algorithm_get_tuning_value() -> ChaseTuning {
    None
}

fn a_lazy_chase_camera_algorithm_get_tuning(c: &mut Cpu) {
    let out = arg(c, 1);
    lazy_chase_camera_algorithm_get_tuning(c, out);
    ret(c);
}

/// `LookBackChaseCameraAlgorithm_GetEyeDrop`: 0.0.
fn look_back_chase_camera_algorithm_get_eye_drop() -> f32 {
    0.0
}

fn a_look_back_chase_camera_algorithm_get_eye_drop(c: &mut Cpu) {
    let v = look_back_chase_camera_algorithm_get_eye_drop();
    set_fret(c, FpuF32(v.to_bits()));
    ret(c);
}

/// `LookBackChaseCameraAlgorithm_GetTuning`: clears the word at `out + 0x10`.
fn look_back_chase_camera_algorithm_get_tuning(c: &mut Cpu, out: u32) {
    store_tuning(c, out, look_back_chase_camera_algorithm_get_tuning_value());
}

/// The owned core of the look-back getter (`ChaseCameraAlgorithm_PostUpdate` calls it
/// directly): no tuning.
pub fn look_back_chase_camera_algorithm_get_tuning_value() -> ChaseTuning {
    None
}

fn a_look_back_chase_camera_algorithm_get_tuning(c: &mut Cpu) {
    let out = arg(c, 1);
    look_back_chase_camera_algorithm_get_tuning(c, out);
    ret(c);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0016_7e20,
        a_camera_algorithm_reset,
        "CameraAlgorithm_Reset",
    ),
    (
        0x0016_7e28,
        a_camera_algorithm_update,
        "CameraAlgorithm_Update",
    ),
    (
        0x0016_7e58,
        a_camera_algorithm_get_tuning,
        "CameraAlgorithm_GetTuning",
    ),
    (
        0x0016_7e60,
        a_camera_algorithm_post_update,
        "CameraAlgorithm_PostUpdate",
    ),
    (
        0x0016_7e90,
        a_camera_algorithm_v10_empty,
        "CameraAlgorithm_v10_Empty",
    ),
    (
        0x0016_7e98,
        a_camera_algorithm_get_reset_flag,
        "CameraAlgorithm_GetResetFlag",
    ),
    (
        0x0016_7fb0,
        a_chase_camera_algorithm_get_reset_flag,
        "ChaseCameraAlgorithm_GetResetFlag",
    ),
    (0x0016_7fb8, a_cam_controller_update, "CamController_Update"),
    (
        0x0016_8320,
        a_lazy_chase_camera_algorithm_get_eye_drop,
        "LazyChaseCameraAlgorithm_GetEyeDrop",
    ),
    (
        0x0016_8330,
        a_lazy_chase_camera_algorithm_get_tuning,
        "LazyChaseCameraAlgorithm_GetTuning",
    ),
    (
        0x0016_86b8,
        a_look_back_chase_camera_algorithm_get_eye_drop,
        "LookBackChaseCameraAlgorithm_GetEyeDrop",
    ),
    (
        0x0016_86c8,
        a_look_back_chase_camera_algorithm_get_tuning,
        "LookBackChaseCameraAlgorithm_GetTuning",
    ),
];

#[cfg(test)]
mod tests {
    /// The boundary oracle for functions that call nothing (no minimum call count).
    fn boundary_leaf(
        old: fn(&mut ssx3_ee_rt::Cpu),
        typed: fn(&mut ssx3_ee_rt::Cpu),
        seeds: u32,
        setup: &dyn Fn(&mut ssx3_ee_rt::Cpu, u32),
    ) {
        crate::difftest::fakes::boundary_mapped(
            old,
            typed,
            seeds,
            setup,
            crate::difftest::fakes::kernel_map,
            &[],
        )
    }

    use super::*;
    use crate::difftest::fakes;
    use crate::difftest::{fill, Rng, DATA};
    use ssx3_ee_rt::cpu::reg::*;
    use ssx3_ee_rt::cpu::sx;

    const SEEDS: u32 = 120;
    /// Where the wrappers store `v0` (both halves) and `f0`. This unit's fixture data lives in
    /// `DATA+0xf810..0x10800`; the leaves make no calls, so no fakes (and no gate word at
    /// `DATA+0xf800`) are needed.
    const RES: u32 = DATA + 0xf810;
    const RESF: u32 = DATA + 0xf818;
    /// The object (`this`) and the tuning block.
    const OBJ: u32 = DATA + 0xfa00;
    const OUT: u32 = DATA + 0x10000;

    macro_rules! wrap {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                let v = c.g[V0][0];
                c.bus.write64(RES, v);
                let f = c.f[0];
                c.bus.write32(RESF, f);
            }
        };
    }

    fn run(old: fn(&mut Cpu), typed: fn(&mut Cpu), entry: u32, fix: &dyn Fn(&mut Cpu, u32)) {
        boundary_leaf(old, typed, SEEDS, &|c, seed| {
            let _r = fakes::machine(c, seed, 0xca36_0008 ^ entry as u64, 0);
            c.pc = entry;
            c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            // The wrappers' result words start identical on both sides.
            c.bus.write64(RES, 0);
            c.bus.write32(RESF, 0);
            fix(c, seed);
        });
    }

    fn none(_: &mut Cpu, _: u32) {}

    fn this_with_flag(c: &mut Cpu, seed: u32) {
        let mut r = Rng(seed as u64 + 77);
        fill(c, &mut r, OBJ, 0x100);
        c.g[A0][0] = sx(OBJ);
        // Alternate zero, small, negative-looking and arbitrary flag words.
        let v = match seed % 4 {
            0 => 0,
            1 => 1,
            2 => 0x8000_0001,
            _ => r.next_u32(),
        };
        c.bus.write32(OBJ + CHASE_RESET_FLAG, v);
    }

    fn out_block(c: &mut Cpu, seed: u32) {
        let mut r = Rng(seed as u64 + 99);
        fill(c, &mut r, OUT, 0x40);
        // The word cleared is nonzero on most seeds, zero on some.
        let v = if seed % 5 == 0 { 0 } else { r.next_u32() | 1 };
        c.bus.write32(OUT + TUNING_CLEARED, v);
        c.g[A1][0] = sx(OUT);
    }

    wrap!(
        old_camera_algorithm_reset,
        ssx3_ee::s02::f_00167e20__generated
    );
    wrap!(new_camera_algorithm_reset, a_camera_algorithm_reset);

    /// `CameraAlgorithm_Reset` against the generated body.
    #[test]
    fn camera_algorithm_reset_boundary() {
        run(
            old_camera_algorithm_reset,
            new_camera_algorithm_reset,
            0x0016_7e20,
            &none,
        );
    }

    wrap!(
        old_camera_algorithm_update,
        ssx3_ee::s02::f_00167e28__generated
    );
    wrap!(new_camera_algorithm_update, a_camera_algorithm_update);

    /// `CameraAlgorithm_Update` against the generated body.
    #[test]
    fn camera_algorithm_update_boundary() {
        run(
            old_camera_algorithm_update,
            new_camera_algorithm_update,
            0x0016_7e28,
            &none,
        );
    }

    wrap!(
        old_camera_algorithm_get_tuning,
        ssx3_ee::s02::f_00167e58__generated
    );
    wrap!(
        new_camera_algorithm_get_tuning,
        a_camera_algorithm_get_tuning
    );

    /// `CameraAlgorithm_GetTuning` against the generated body.
    #[test]
    fn camera_algorithm_get_tuning_boundary() {
        run(
            old_camera_algorithm_get_tuning,
            new_camera_algorithm_get_tuning,
            0x0016_7e58,
            &none,
        );
    }

    wrap!(
        old_camera_algorithm_post_update,
        ssx3_ee::s02::f_00167e60__generated
    );
    wrap!(
        new_camera_algorithm_post_update,
        a_camera_algorithm_post_update
    );

    /// `CameraAlgorithm_PostUpdate` against the generated body.
    #[test]
    fn camera_algorithm_post_update_boundary() {
        run(
            old_camera_algorithm_post_update,
            new_camera_algorithm_post_update,
            0x0016_7e60,
            &none,
        );
    }

    wrap!(
        old_camera_algorithm_v10_empty,
        ssx3_ee::s02::f_00167e90__generated
    );
    wrap!(new_camera_algorithm_v10_empty, a_camera_algorithm_v10_empty);

    /// `CameraAlgorithm_v10_Empty` against the generated body.
    #[test]
    fn camera_algorithm_v10_empty_boundary() {
        run(
            old_camera_algorithm_v10_empty,
            new_camera_algorithm_v10_empty,
            0x0016_7e90,
            &none,
        );
    }

    wrap!(
        old_camera_algorithm_get_reset_flag,
        ssx3_ee::s02::f_00167e98__generated
    );
    wrap!(
        new_camera_algorithm_get_reset_flag,
        a_camera_algorithm_get_reset_flag
    );

    /// `CameraAlgorithm_GetResetFlag` against the generated body.
    #[test]
    fn camera_algorithm_get_reset_flag_boundary() {
        run(
            old_camera_algorithm_get_reset_flag,
            new_camera_algorithm_get_reset_flag,
            0x0016_7e98,
            &none,
        );
    }

    wrap!(
        old_chase_camera_algorithm_get_reset_flag,
        ssx3_ee::s02::f_00167fb0__generated
    );
    wrap!(
        new_chase_camera_algorithm_get_reset_flag,
        a_chase_camera_algorithm_get_reset_flag
    );

    /// `ChaseCameraAlgorithm_GetResetFlag` against the generated body.
    #[test]
    fn chase_camera_algorithm_get_reset_flag_boundary() {
        run(
            old_chase_camera_algorithm_get_reset_flag,
            new_chase_camera_algorithm_get_reset_flag,
            0x0016_7fb0,
            &this_with_flag,
        );
    }

    wrap!(
        old_cam_controller_update,
        ssx3_ee::s02::f_00167fb8__generated
    );
    wrap!(new_cam_controller_update, a_cam_controller_update);

    /// `CamController_Update` against the generated body.
    #[test]
    fn cam_controller_update_boundary() {
        run(
            old_cam_controller_update,
            new_cam_controller_update,
            0x0016_7fb8,
            &none,
        );
    }

    wrap!(
        old_lazy_chase_camera_algorithm_get_eye_drop,
        ssx3_ee::s02::f_00168320__generated
    );
    wrap!(
        new_lazy_chase_camera_algorithm_get_eye_drop,
        a_lazy_chase_camera_algorithm_get_eye_drop
    );

    /// `LazyChaseCameraAlgorithm_GetEyeDrop` against the generated body.
    #[test]
    fn lazy_chase_camera_algorithm_get_eye_drop_boundary() {
        run(
            old_lazy_chase_camera_algorithm_get_eye_drop,
            new_lazy_chase_camera_algorithm_get_eye_drop,
            0x0016_8320,
            &none,
        );
    }

    wrap!(
        old_lazy_chase_camera_algorithm_get_tuning,
        ssx3_ee::s02::f_00168330__generated
    );
    wrap!(
        new_lazy_chase_camera_algorithm_get_tuning,
        a_lazy_chase_camera_algorithm_get_tuning
    );

    /// `LazyChaseCameraAlgorithm_GetTuning` against the generated body.
    #[test]
    fn lazy_chase_camera_algorithm_get_tuning_boundary() {
        run(
            old_lazy_chase_camera_algorithm_get_tuning,
            new_lazy_chase_camera_algorithm_get_tuning,
            0x0016_8330,
            &out_block,
        );
    }

    wrap!(
        old_look_back_chase_camera_algorithm_get_eye_drop,
        ssx3_ee::s02::f_001686b8__generated
    );
    wrap!(
        new_look_back_chase_camera_algorithm_get_eye_drop,
        a_look_back_chase_camera_algorithm_get_eye_drop
    );

    /// `LookBackChaseCameraAlgorithm_GetEyeDrop` against the generated body.
    #[test]
    fn look_back_chase_camera_algorithm_get_eye_drop_boundary() {
        run(
            old_look_back_chase_camera_algorithm_get_eye_drop,
            new_look_back_chase_camera_algorithm_get_eye_drop,
            0x0016_86b8,
            &none,
        );
    }

    wrap!(
        old_look_back_chase_camera_algorithm_get_tuning,
        ssx3_ee::s02::f_001686c8__generated
    );
    wrap!(
        new_look_back_chase_camera_algorithm_get_tuning,
        a_look_back_chase_camera_algorithm_get_tuning
    );

    /// `LookBackChaseCameraAlgorithm_GetTuning` against the generated body.
    #[test]
    fn look_back_chase_camera_algorithm_get_tuning_boundary() {
        run(
            old_look_back_chase_camera_algorithm_get_tuning,
            new_look_back_chase_camera_algorithm_get_tuning,
            0x0016_86c8,
            &out_block,
        );
    }
}
