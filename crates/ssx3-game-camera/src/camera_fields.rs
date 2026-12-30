//! Leaf accessors and resets of the camera algorithms, controllers and triggers.

use crate::abi;
use crate::guest::Addr;
use crate::ps2f::{Vec4, VuF32};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::{A1, A2, A3, V0, V1};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::race::{read_chase, with_chase};

/// `ChaseCamController` fields.
const RESTORE_ALGORITHM: u32 = 0x24;
const ALGORITHM: u32 = 0x28;
const FLAGS: u32 = 0x30;
const OVERRIDE_BLEND_RATE: u32 = 0x34;
const SPOKE_MODE: u32 = 0x3c;
const FIELD_40: u32 = 0x40;
const OVERRIDE_ACTIVE: u64 = 1;
const SCRIPT_CAMERA: u64 = 2;
const SPOKE_ACTIVE: u64 = 4;

/// Script camera algorithm field (not a chase algorithm).
const SCRIPT_OBJECT: u32 = 0x14;

const RIDER_STATE_POSITION: u32 = 0x10;
const VIEW_ROTATION: u32 = 0x10;

/// `CameraTriggerMan` header and the list kind stored there.
const TRIGGER_KIND: u32 = 0xc;
const CAMERA_TRIGGERS: u32 = 7;

/// A chase algorithm's vector field as a quadword.
fn lanes_bits(v: [u32; 4]) -> u128 {
    Vec4 {
        x: VuF32(v[0]),
        y: VuF32(v[1]),
        z: VuF32(v[2]),
        w: VuF32(v[3]),
    }
    .to_bits()
}

/// A quadword as a chase algorithm's vector field.
fn lane_words(v: Vec4) -> [u32; 4] {
    [v.x.0, v.y.0, v.z.0, v.w.0]
}

/// Go back to the algorithm in use before an override. Returns the new flags
/// and the restored algorithm.
fn reset_state(c: &mut Cpu, controller: Addr) -> (u64, u64) {
    let flags = controller.off(FLAGS).lw(c) & !OVERRIDE_ACTIVE & !SCRIPT_CAMERA & !SPOKE_ACTIVE;
    let restored = controller.off(RESTORE_ALGORITHM).lw(c);
    controller.off(OVERRIDE_BLEND_RATE).write_u32(c, 0);
    controller.off(ALGORITHM).sw(c, restored);
    controller.off(SPOKE_MODE).write_u32(c, 0);
    controller.off(FLAGS).sw(c, flags);
    controller.off(FIELD_40).write_u32(c, 0);
    (flags, restored)
}

fn a_reset_state(c: &mut Cpu) {
    let controller = Addr(abi::arg(c, 0));
    let (flags, restored) = reset_state(c, controller);
    abi::set_reg(c, V0, flags);
    abi::set_reg(c, V1, restored);
    abi::set_reg(c, A1, !SCRIPT_CAMERA);
    abi::set_reg(c, A2, !OVERRIDE_ACTIVE);
    abi::set_reg(c, A3, !SPOKE_ACTIVE);
    abi::ret(c);
}

fn a_set_target(c: &mut Cpu) {
    adapt(c, e_set_target)
}

fn e_set_target(c: &mut Cpu, a: &Args) -> Done {
    let target = a.w(1);
    with_chase(c, a.w(0), |a| a.target = target);
    Ok(Out::VOID)
}

/// Look at the rider's position.
fn set_look_at_from_rider(c: &mut Cpu, algorithm: Addr, state: Addr) -> Vec4 {
    let position = state.off(RIDER_STATE_POSITION).read_vec4(c);
    with_chase(c, algorithm.0, |a| a.target_pos = lane_words(position));
    position
}

fn a_set_look_at_from_rider(c: &mut Cpu) {
    adapt(c, e_set_look_at_from_rider)
}

fn e_set_look_at_from_rider(c: &mut Cpu, a: &Args) -> Done {
    let algorithm = Addr(a.w(0));
    let state = Addr(a.w(1));
    let position = set_look_at_from_rider(c, algorithm, state);
    abi::set_gpr128(c, V0, position.to_bits());
    Ok(Out::VOID)
}

/// Copy the eye, then the rotation. `out` can overlap the algorithm's rotation.
fn get_view(c: &mut Cpu, out: Addr, algorithm: Addr) -> (Vec4, Vec4) {
    let eye = read_chase(c, algorithm.0, |a| Vec4::from_bits(lanes_bits(a.pose_p)));
    // `out` may lie inside the algorithm: the writes and the second read see one block.
    let rotation = c.lend_at(&[out.0, out.0.wrapping_add(VIEW_ROTATION)], |c| {
        out.write_vec4(c, eye);
        let rotation = read_chase(c, algorithm.0, |a| Vec4::from_bits(lanes_bits(a.pose_q)));
        out.off(VIEW_ROTATION).write_vec4(c, rotation);
        rotation
    });
    (eye, rotation)
}

fn a_get_view(c: &mut Cpu) {
    let out = abi::arg64(c, 0);
    let algorithm = Addr(abi::arg(c, 1));
    let (eye, rotation) = get_view(c, Addr(out as u32), algorithm);
    abi::set_reg(c, V0, out);
    abi::set_gpr128(c, V1, rotation.to_bits());
    abi::set_gpr128(c, A2, eye.to_bits());
    abi::ret(c);
}

fn a_set_script_object(c: &mut Cpu) {
    let object = abi::arg(c, 1);
    Addr(abi::arg(c, 0)).off(SCRIPT_OBJECT).write_u32(c, object);
    abi::ret(c);
}

fn a_get_script_object(c: &mut Cpu) {
    adapt(c, e_get_script_object)
}

fn e_get_script_object(c: &mut Cpu, a: &Args) -> Done {
    let object = Addr(a.w(0)).off(SCRIPT_OBJECT).read_u32(c);
    abi::set_ret(c, object);
    Ok(Out::VOID)
}

/// Empty the trigger list and set its kind, which is also the result.
fn reset_trigger_header(c: &mut Cpu, manager: Addr) -> u32 {
    for field in [4, 8, 0x10] {
        manager.off(field).write_u32(c, 0);
    }
    manager.off(TRIGGER_KIND).write_u32(c, CAMERA_TRIGGERS);
    CAMERA_TRIGGERS
}

fn a_reset_trigger_header(c: &mut Cpu) {
    adapt(c, e_reset_trigger_header)
}

fn e_reset_trigger_header(c: &mut Cpu, a: &Args) -> Done {
    let manager = Addr(a.w(0));
    Ok(Out::word(reset_trigger_header(c, manager)))
}

/// ChaseCameraAlgorithm_SetLookAtFromRider called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_set_look_at_from_rider(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00162b80;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_set_look_at_from_rider)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let algorithm = Addr(x0);
        let state = Addr(x1);
        let position = set_look_at_from_rider(c, algorithm, state);
        abi::set_gpr128(c, V0, position.to_bits());
        abi::ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptCameraAlgo_GetScriptObj called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_get_script_object(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x001694b0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_get_script_object)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let object = Addr(x0).off(SCRIPT_OBJECT).read_u32(c);
        abi::set_ret(c, object);
        abi::ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// CameraTriggerMan_ResetHeader called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_reset_trigger_header(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0016c390;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_reset_trigger_header)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let manager = Addr(x0);
        let kind = reset_trigger_header(c, manager);
        abi::set_ret(c, kind);
        abi::ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ChaseCamController_ResetState called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_reset_state(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00162138;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_reset_state)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let controller = Addr(x0);
        let (flags, restored) = reset_state(c, controller);
        abi::set_reg(c, V0, flags);
        abi::set_reg(c, V1, restored);
        abi::set_reg(c, A1, !SCRIPT_CAMERA);
        abi::set_reg(c, A2, !OVERRIDE_ACTIVE);
        abi::set_reg(c, A3, !SPOKE_ACTIVE);
        abi::ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// RiderCameraAlgorithm_SetTarget called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_set_target(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00162310;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_set_target)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let target = x1;
        with_chase(c, x0, |a| a.target = target);
        abi::ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ChaseCameraAlgorithm_GetView called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_get_view(c: &mut Cpu, x0: u32, x1: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x001673a0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_get_view)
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
        let out = ssx3_ee_rt::cpu::sx(x0);
        let algorithm = Addr(x1);
        let (eye, rotation) = get_view(c, Addr(out as u32), algorithm);
        abi::set_reg(c, V0, out);
        abi::set_gpr128(c, V1, rotation.to_bits());
        abi::set_gpr128(c, A2, eye.to_bits());
        abi::ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// ScriptCameraAlgo_SetScriptObj called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_set_script_object(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x001694a8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_set_script_object)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let object = x1;
        Addr(x0).off(SCRIPT_OBJECT).write_u32(c, object);
        abi::ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0016_2138, a_reset_state, "ChaseCamController_ResetState"),
    (0x0016_2310, a_set_target, "RiderCameraAlgorithm_SetTarget"),
    (
        0x0016_2b80,
        a_set_look_at_from_rider,
        "ChaseCameraAlgorithm_SetLookAtFromRider",
    ),
    (0x0016_73a0, a_get_view, "ChaseCameraAlgorithm_GetView"),
    (
        0x0016_94a8,
        a_set_script_object,
        "ScriptCameraAlgo_SetScriptObj",
    ),
    (
        0x0016_94b0,
        a_get_script_object,
        "ScriptCameraAlgo_GetScriptObj",
    ),
    (
        0x0016_c390,
        a_reset_trigger_header,
        "CameraTriggerMan_ResetHeader",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::camera_dispatch::tests::{run, setup};
    use crate::difftest::{DATA, fakes, fill};

    use ssx3_ee_rt::cpu::reg::A0;

    const OBJECT: u32 = DATA + 0x5000;
    const OTHER: u32 = DATA + 0x5200;

    /// Compare a leaf on random memory around both objects. `$object` picks a0
    /// from the seed, so the two can overlap.
    macro_rules! check_leaf {
        ($entry:literal, $shard:ident::$old:ident, $typed:ident, $object:expr $(,)?) => {
            fakes::boundary_mapped(
                |c| run(c, $typed),
                20,
                &|c, seed| {
                    let mut r = setup(c, $entry, seed);
                    fill(c, &mut r, OBJECT - 0x40, 0x100);
                    let objects: &[u32] = &$object;
                    let object = objects[seed as usize % objects.len()];
                    c.g[A0][0] = u64::from(r.next_u32()) << 32 | u64::from(object);
                    c.g[A1][0] = u64::from(r.next_u32()) << 32 | u64::from(OTHER);
                },
                fakes::kernel_map,
                &[],
            )
        };
    }

    #[test]
    fn chase_cam_controller_reset_state_boundary() {
        check_leaf!(
            0x0016_2138,
            s01::f_00162138__generated,
            a_reset_state,
            [OBJECT]
        );
    }

    #[test]
    fn rider_camera_algorithm_set_target_boundary() {
        check_leaf!(
            0x0016_2310,
            s01::f_00162310__generated,
            a_set_target,
            [OBJECT]
        );
    }

    #[test]
    fn chase_camera_algorithm_set_look_at_from_rider_boundary() {
        // A chase algorithm is 16-byte aligned: a typed field has no `sq` rounding of an
        // unaligned one to reproduce.
        check_leaf!(
            0x0016_2b80,
            s01::f_00162b80__generated,
            a_set_look_at_from_rider,
            [OBJECT, OTHER - 0x10],
        );
    }

    // The eye can land on the rotation before that is read, and the rotation on
    // the eye. Unaligned pointers lose their low bits.
    #[test]
    fn chase_camera_algorithm_get_view_boundary() {
        check_leaf!(
            0x0016_73a0,
            s02::f_001673a0__generated,
            a_get_view,
            [OBJECT, OTHER + 0x70, OTHER + 0x50, OTHER + 0x60, OBJECT + 8]
        );
    }

    #[test]
    fn script_camera_algo_set_script_obj_boundary() {
        check_leaf!(
            0x0016_94a8,
            s02::f_001694a8__generated,
            a_set_script_object,
            [OBJECT],
        );
    }

    #[test]
    fn script_camera_algo_get_script_obj_boundary() {
        check_leaf!(
            0x0016_94b0,
            s02::f_001694b0__generated,
            a_get_script_object,
            [OBJECT],
        );
    }

    #[test]
    fn camera_trigger_man_reset_header_boundary() {
        check_leaf!(
            0x0016_c390,
            s02::f_0016c390__generated,
            a_reset_trigger_header,
            [OBJECT],
        );
    }
}
