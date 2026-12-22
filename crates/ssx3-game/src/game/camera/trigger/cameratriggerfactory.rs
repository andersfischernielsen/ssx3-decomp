//! `src/camera/trigger/cameratriggerfactory.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::abi::r32;

use crate::call::call_ptr;
use crate::call::guest;
use crate::call::sp;
use crate::call::Callee;
use crate::call::Flow;
use crate::call::Frame;

use crate::events::deliver_event_here;
use crate::events::event_due;

use crate::game::misc::vu0_length_vf3;

pub(crate) use crate::game::wscript::wscriptman::lw_4 as lw;

use crate::guest::Addr;
use crate::ps2f::FpuF32;
use ssx3_ee as ee;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;

use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::vu0::Src;
use ssx3_ee_rt::vu0::W;
use ssx3_ee_rt::vu0::X;
use ssx3_ee_rt::vu0::Y;
use ssx3_ee_rt::vu0::Z;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[
    (
        0x0017_7ef8,
        spoke_chase_camera_algorithm_get_focus_point,
        "SpokeChaseCameraAlgorithm_GetFocusPoint",
    ),
    (
        0x0017_7fc0,
        spoke_chase_camera_algorithm_compute_desired_eye,
        "SpokeChaseCameraAlgorithm_ComputeDesiredEye",
    ),
    (
        0x0017_8208,
        spoke_chase_camera_algorithm_update,
        "SpokeChaseCameraAlgorithm_Update",
    ),
    (
        0x0017_83e0,
        spoke_chase_camera_algorithm_reset_for_rider,
        "SpokeChaseCameraAlgorithm_ResetForRider",
    ),
    (
        0x0017_85f0,
        superpipe_chase_camera_compute_desired_eye,
        "SuperpipeChaseCameraAlgorithm_ComputeDesiredEye",
    ),
    (
        0x0017_8758,
        superpipe_chase_camera_compute_look_at,
        "SuperpipeChaseCameraAlgorithm_ComputeLookAt",
    ),
    (
        0x0017_87e0,
        superpipe_chase_camera_update,
        "SuperpipeChaseCameraAlgorithm_Update",
    ),
    (
        0x0017_89e8,
        post_race_1_chase_camera_ctor,
        "Post_Race_1ChaseCameraAlgorithm_ctor",
    ),
    (
        0x0017_a638,
        debug_menu_init_world_list,
        "DebugMenu_InitWorldList",
    ),
    (
        0x0017_a978,
        debug_menu_check_world_files,
        "DebugMenu_CheckWorldFiles",
    ),
    (
        0x0017_a378,
        debug_menu_parse_world_list_file,
        "DebugMenu_ParseWorldListFile",
    ),
];

// ---------------------------------------------------------------------------
// Callees (direct calls, same shard or cross-shard through the table).

pub(crate) mod callee {
    use super::ee;
    use super::Callee;

    pub const RESET_FOR_RIDER: Callee = Callee {
        addr: 0x0016_6c60,
        f: ee::s02::f_00166c60,
    };

    pub const INIT_FROM_RIDER: Callee = Callee {
        addr: 0x0016_6550,
        f: ee::s02::f_00166550,
    };

    pub const RIDER_GET_MAIN_STATE: Callee = Callee {
        addr: 0x0011_fe98,
        f: ee::s00::f_0011fe98,
    };

    pub const TAG_FIELD_COPY: Callee = Callee {
        addr: 0x003e_b198,
        f: ee::s14::f_003eb198,
    };

    pub const TAG_FIELD_SET_RAW: Callee = Callee {
        addr: 0x003e_b1e0,
        f: ee::s14::f_003eb1e0,
    };

    pub const LOAD_INDICATOR_RENDER: Callee = Callee {
        addr: 0x0023_1fc0,
        f: ee::s06::f_00231fc0,
    };

    pub const LOBBY_GET_ROOM_NAME: Callee = Callee {
        addr: 0x0025_f150,
        f: ee::s06::f_0025f150,
    };

    pub const SPOKE_CHASE_GET_FOCUS_POINT: Callee = Callee {
        addr: 0x0017_7ef8,
        f: ee::s02::f_00177ef8,
    };

    // Cross-shard calls the generator emitted through the function table.

    pub const LOBBY_API_SEND: u32 = 0x003e_8b10;
}

/// Cross-shard direct calls the generator emitted as `call_indirect(c, addr)`.
pub(crate) mod table {}

// ---------------------------------------------------------------------------
// VU0 matrix helpers, inlined in the two camera functions below. Every one of
// them issues the original's COP2 macro operations (same destination and
// source registers, same order), because the VU0 register file is still
// observable when the function returns.

// ---------------------------------------------------------------------------
// Camera sphere trigger.

// ---------------------------------------------------------------------------
// Camera algorithm.

// ---------------------------------------------------------------------------
// Camera object helpers.

// ---------------------------------------------------------------------------
// Chase-camera algorithms (camera/trigger/cameratriggerfactory.cpp).

// ---------------------------------------------------------------------------
// Camera algorithms.

// ---------------------------------------------------------------------------
// Address helpers.

/// `a + off` (32-bit address arithmetic).
#[inline(always)]
pub(crate) fn at(a: u32, off: u32) -> u32 {
    a.wrapping_add(off)
}

/// `a + off` sign-extended (`addiu`).
#[inline(always)]
pub(crate) fn ofs(a: u32, off: i32) -> u32 {
    a.wrapping_add(off as u32)
}

/// A `gp`-relative global address.
#[inline(always)]
pub(crate) fn gpa(c: &Cpu, off: i32) -> u32 {
    ofs(c.g[GP][0] as u32, off)
}

/// The current stack pointer.
#[inline(always)]
pub(crate) fn spv(c: &Cpu) -> u32 {
    c.g[SP][0] as u32
}

/// `addiu sp, sp, -n`.
#[inline(always)]
pub(crate) fn open(c: &mut Cpu, n: u32) {
    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(n));
}

/// `lw` of `base + off`.
#[inline(always)]
pub(crate) fn lw_at(c: &mut Cpu, base: u64, off: u32) -> u64 {
    Addr(at(base as u32, off)).lw(c)
}

/// `lh` of `base + off`.
#[inline(always)]
pub(crate) fn lh_at(c: &mut Cpu, base: u64, off: u32) -> u64 {
    Addr(at(base as u32, off)).lh(c)
}

/// `lwc1 f, addr`.
#[inline(always)]
pub(crate) fn ldf(c: &mut Cpu, f: usize, addr: u32) -> FpuF32 {
    c.lwc1(f, addr);
    FpuF32(c.f[f])
}

// ---------------------------------------------------------------------------
// Chase-camera algorithm resets.

/// Where a `<X>ChaseCameraAlgorithm_ResetForRider` gets its two distance
/// constants.
#[derive(Clone, Copy)]
pub(crate) enum BackHeight {
    /// `back = *(gp + off)`, `down = 150.0`.
    Gp(i32),
    /// Post-race: `back = down = 100.0`.
    #[allow(dead_code)]
    Hundred,
}

/// Shared body of the seven `<X>ChaseCameraAlgorithm_ResetForRider` leaves
/// (0x168f60, 0x176ce0, 0x176fe0, 0x1772e0, 0x177588, 0x178e90): the camera
/// controller at `*(this+0x30)` owns the rider at `+4`; the rider's current
/// algorithm id is asked through the `+0x6c0` vtable slot, and when it is
/// still `rider`, the algorithm is reset for that rider and re-initialised
/// from it (back distance / height), then the target's current-algorithm
/// slot is notified.
pub(crate) fn chase_reset_for_rider(c: &mut Cpu, entry: u32, variant: BackHeight) -> Flow {
    c.cycles += 16;
    open(c, 0x30);
    let sp0 = spv(c);
    c.sq(16, at(sp0, 0x20));
    c.sq(17, at(sp0, 0x10));
    let this = c.g[A0][0];
    c.g[S0][0] = this;
    let rider = c.g[A1][0];
    c.g[S1][0] = rider;
    c.sd(sp0, c.g[RA][0]);

    let target = lw_at(c, this, 0x30);
    c.g[V0][0] = target;
    let obj = lw_at(c, target, 0x4);
    c.g[A0][0] = obj;
    let vt = lw_at(c, obj, 0x6c0);
    c.g[V1][0] = vt;
    c.g[A0][0] = sx(at(obj as u32, 0x6c0));
    c.g[A1][0] = lh_at(c, vt, 0x38);
    c.g[V0][0] = lw_at(c, vt, 0x3c);
    let func = c.g[V0][0] as u32;
    c.g[A0][0] = sx(at(c.g[A0][0] as u32, c.g[A1][0] as u32));
    call_ptr(c, func, entry + 0x38)?;
    if c.g[S1][0] != c.g[V0][0] {
        c.lq(16, at(sp0, 0x20));
    } else {
        c.cycles += 14;
        c.g[A1][0] = c.g[S1][0];
        c.g[A0][0] = c.g[S0][0];
        callee::RESET_FOR_RIDER.call(c, entry + 0x4c)?;
        match variant {
            BackHeight::Gp(off) => {
                let a = gpa(c, off);
                ldf(c, 12, a);
                c.g[AT][0] = 0x4396_0000;
                c.mtc1(1, 13);
            }
            BackHeight::Hundred => {
                c.g[AT][0] = 0x42c8_0000;
                c.mtc1(1, 12);
                c.mov_s(13, 12);
            }
        }
        c.g[A0][0] = c.g[S0][0];
        callee::INIT_FROM_RIDER.call(c, entry + 0x60)?;
        let a0 = lw_at(c, c.g[S0][0], 0x10);
        c.g[V0][0] = a0;
        c.g[A0][0] = lh_at(c, a0, 0x28);
        c.g[V1][0] = lw_at(c, a0, 0x2c);
        let func = c.g[V1][0] as u32;
        c.g[A0][0] = sx(at(c.g[S0][0] as u32, c.g[A0][0] as u32));
        call_ptr(c, func, entry + 0x74)?;
        c.lq(16, at(sp0, 0x20));
    }
    c.cycles += 4;
    c.lq(17, at(sp0, 0x10));
    c.g[RA][0] = c.ld(sp0);
    let ra = c.g[RA][0] as u32;
    c.g[SP][0] = sx(at(sp0, 0x30));
    c.pc = ra;
    Ok(())
}

// ---------------------------------------------------------------------------
// Debug menu.

// ---------------------------------------------------------------------------
// `BoundedCameraAlgorithmBase_ctor` (0x173208): run the rider-camera base
// constructor, install the vtable and the bounded-camera defaults, and return
// the object.

// ---------------------------------------------------------------------------
// `DebugMenu_FindPrevItem` (0x17a2c8): walk the menu ring backwards from
// `start + count - 1`, returning the first item the dispatch callback accepts
// (or -1).

// ---------------------------------------------------------------------------
// `SuperpipeChaseCameraAlgorithm_ResetForRider` (0x178938): if the rider's
// camera target id matches, recompute the desired eye and look-at, reset the
// chase camera for the rider and initialise it with the superpipe distances.

// ---------------------------------------------------------------------------
// Camera trigger bounds.

// ---------------------------------------------------------------------------
// Camera trigger action reader.

/// `SpokeChaseCameraAlgorithm_GetFocusPoint(this, out)` (0x177ef8): the
/// focus point is 20% of the spoke's point plus 80% of the camera position,
/// both read from scaled quads through the object's vtable.
pub fn spoke_chase_camera_algorithm_get_focus_point(c: &mut Cpu) {
    c.cycles += 49;
    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x70));
    c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x60));
    c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x50));
    c.g[S0][0] = c.g[A1][0];
    c.sd((c.g[SP][0] as u32).wrapping_add(0x40), c.g[RA][0]);
    c.g[S1][0] = c.g[A0][0];
    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x30));
    c.g[A0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x4));
    c.g[V1][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x6c0));
    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x6c0));
    c.g[A1][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x28));
    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x2c));
    let t = c.g[V0][0] as u32;
    c.g[RA][0] = sx(0x00177f30);
    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(c.g[A1][0] as u32));
    if call_ptr(c, t, 0x00177f30).is_err() {
        return;
    }
    c.lwc1(0, (c.g[GP][0] as u32).wrapping_sub(0x5e0c));
    c.g[A0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x20));
    c.mfc1(3, 0);
    c.lqc2(4, c.g[V0][0] as u32);
    c.qmtc2(3, 3);
    c.vu0().mul(0b1111, 5, 4, Src::Bc(3, X));
    c.sqc2(5, (c.g[SP][0] as u32).wrapping_add(0x10));
    c.lq(2, (c.g[SP][0] as u32).wrapping_add(0x10));
    c.g[A2][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x30));
    c.sq(2, c.g[SP][0] as u32);
    c.g[V1][0] = c.lw(c.g[A2][0] as u32);
    c.g[A1][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x8));
    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0xc));
    let t = c.g[V0][0] as u32;
    c.g[RA][0] = sx(0x00177f6c);
    c.g[A1][0] = sx((c.g[A2][0] as u32).wrapping_add(c.g[A1][0] as u32));
    if call_ptr(c, t, 0x00177f6c).is_err() {
        return;
    }
    c.lwc1(0, (c.g[GP][0] as u32).wrapping_sub(0x5e08));
    c.g[V0][0] = c.g[S1][0];
    c.mfc1(4, 0);
    c.lqc2(4, (c.g[SP][0] as u32).wrapping_add(0x20));
    c.qmtc2(4, 3);
    c.vu0().mul(0b1111, 5, 4, Src::Bc(3, X));
    c.sqc2(5, (c.g[SP][0] as u32).wrapping_add(0x30));
    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x60));
    c.lq(3, (c.g[SP][0] as u32).wrapping_add(0x30));
    c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x40));
    c.sq(3, (c.g[SP][0] as u32).wrapping_add(0x10));
    c.lqc2(3, c.g[SP][0] as u32);
    c.lqc2(4, (c.g[SP][0] as u32).wrapping_add(0x10));
    c.vu0().add(0b1111, 5, 3, Src::Vec(4));
    c.sqc2(5, (c.g[SP][0] as u32).wrapping_add(0x30));
    c.lq(3, (c.g[SP][0] as u32).wrapping_add(0x30));
    c.sq(3, c.g[S1][0] as u32);
    c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x50));
    let t = c.g[RA][0] as u32;
    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x70));
    c.pc = t;
    return;
}

/// `Vec4* SpokeChaseCameraAlgorithm_ComputeDesiredEye(out, this, dir)`
/// (0x177fc0): the spoke camera's eye. The direction is the target's
/// `+0x50` vector while the rider handplants (main state 5), else `*dir`;
/// it is normalized, or, shorter than 0.01, replaced as it is by the
/// target's `+0x20` vector. The heading (`this + 0x390`) becomes the
/// normalized `0.96 * heading + 0.04 * direction` (the direction itself when
/// that is shorter than 0.02), and the eye sits 30 above the focus point
/// (the up vector at 0x4ff160) and 250 behind it along the heading. The
/// blend's two shares are a [`crate::tick::PER_TICK`] entry.
pub fn spoke_chase_camera_algorithm_compute_desired_eye(c: &mut Cpu) {
    use crate::game::camera::camera::chase;
    const RIG_RIDER: u32 = 4;
    const SPOKE_HEADING: u32 = 0x390;
    const GET_HANDPLANT_DIRECTION: u32 = 0x50;
    const GET_FORWARD: u32 = 0x20;
    const DIRECTION: u32 = 0;
    const HEADING: u32 = 0x10;
    const SAVED_RA: u32 = 0x80;
    const SAVED_OUTPUT: u32 = 0x90;
    const SAVED_DIRECTION: u32 = 0xa0;
    const SAVED_CAMERA: u32 = 0xb0;
    /// gp-0x5e04: 0.01, direction length below which the rig supplies a fallback.
    const GP_MIN_DIRECTION: u32 = 0x5e04;
    /// gp-0x5e00: 0.96, retained heading share at 60 Hz.
    const GP_HEADING_RETAINED: u32 = 0x5e00;
    /// gp-0x5dfc: 0.04000002, incoming direction share at 60 Hz.
    const GP_HEADING_INCOMING: u32 = 0x5dfc;
    /// gp-0x5df8: 0.02, blended heading length below which direction wins.
    const GP_MIN_HEADING: u32 = 0x5df8;
    // Stack +0x20..+0x70: reused VU vector-expression spills; preserve every store.
    c.cycles += 14;
    let frame = Frame::open(c, 0xc0);
    frame.save(c, S0, SAVED_CAMERA);
    frame.save(c, S1, SAVED_DIRECTION);
    c.g[S0][0] = c.g[A1][0];
    frame.save(c, S2, SAVED_OUTPUT);
    c.g[S1][0] = c.g[A2][0];
    frame.save_ra(c, SAVED_RA);
    c.g[S2][0] = c.g[A0][0];
    // The rider's main state.
    c.g[V0][0] = Addr(r32(c, S0).wrapping_add(chase::RIG)).lw(c);
    c.g[A0][0] = Addr(r32(c, V0).wrapping_add(RIG_RIDER)).lw(c);
    if call_ptr(c, callee::RIDER_GET_MAIN_STATE.addr, 0x0017_7fec).is_err() {
        return;
    }
    c.g[V1][0] = 0x5;
    if c.g[V0][0] != c.g[V1][0] {
        c.lq(2, c.g[S1][0] as u32);
        c.cycles += 1;
        c.sq(2, frame.at(c, DIRECTION));
    } else {
        // Handplant: the target's +0x50 vector.
        c.cycles += 9;
        c.g[A1][0] = Addr(r32(c, S0).wrapping_add(chase::RIG)).lw(c);
        c.g[V1][0] = Addr(r32(c, A1)).lw(c);
        c.g[A0][0] = Addr(r32(c, V1).wrapping_add(GET_HANDPLANT_DIRECTION)).lh(c);
        c.g[V0][0] = Addr(r32(c, V1).wrapping_add(GET_HANDPLANT_DIRECTION + 4)).lw(c);
        let target_method = r32(c, V0);
        c.g[A0][0] = sx(r32(c, A1).wrapping_add(r32(c, A0)));
        if call_ptr(c, target_method, 0x0017_8010).is_err() {
            return;
        }
        c.lq(3, c.g[V0][0] as u32);
        c.sq(3, frame.at(c, DIRECTION));
    }
    // Normalize the direction, or take the target's +0x20 vector.
    c.cycles += 15;
    c.lwc1(0, r32(c, GP).wrapping_sub(GP_MIN_DIRECTION));
    c.lqc2(3, frame.at(c, DIRECTION));
    vu0_length_vf3(c);
    c.cfc2(2, 22);
    c.mtc1(2, 1);
    c.c_lt_s(1, 0);
    let direction_has_length = !c.fcc();
    c.g[A0][0] = sx(frame.at(c, HEADING));
    if direction_has_length {
        c.cycles += 7;
        c.mfc1(2, 1);
        c.qmtc2(2, 3);
        c.vu0().div(0, 3, 3, 0);
        c.lqc2(4, frame.at(c, DIRECTION));
        c.vu0().waitq();
        c.vu0().mul(0b1111, 5, 4, Src::Q);
        c.sqc2(5, frame.at(c, DIRECTION));
    } else {
        c.cycles += 9;
        c.g[A2][0] = Addr(r32(c, S0).wrapping_add(chase::RIG)).lw(c);
        c.g[V0][0] = Addr(r32(c, A2)).lw(c);
        c.g[A1][0] = Addr(r32(c, V0).wrapping_add(GET_FORWARD)).lh(c);
        c.g[V1][0] = Addr(r32(c, V0).wrapping_add(GET_FORWARD + 4)).lw(c);
        let target_method = r32(c, V1);
        c.g[A1][0] = sx(r32(c, A2).wrapping_add(r32(c, A1)));
        if call_ptr(c, target_method, 0x0017_8074).is_err() {
            return;
        }
        c.lq(2, frame.at(c, HEADING));
        c.sq(2, frame.at(c, DIRECTION));
    }
    // heading = 0.96 * heading + 0.04 * direction, normalized.
    c.cycles += 37;
    c.lwc1(0, r32(c, GP).wrapping_sub(GP_HEADING_RETAINED));
    c.mfc1(2, 0);
    c.lqc2(4, r32(c, S0).wrapping_add(SPOKE_HEADING));
    c.qmtc2(2, 3);
    c.vu0().mul(0b1111, 5, 4, Src::Bc(3, X));
    c.sqc2(5, frame.at(c, 0x30));
    c.lwc1(1, r32(c, GP).wrapping_sub(GP_HEADING_INCOMING));
    c.lq(2, frame.at(c, 0x30));
    c.lwc1(0, r32(c, GP).wrapping_sub(GP_MIN_HEADING));
    c.sq(2, frame.at(c, 0x20));
    c.mfc1(3, 1);
    c.lqc2(4, frame.at(c, DIRECTION));
    c.qmtc2(3, 3);
    c.vu0().mul(0b1111, 5, 4, Src::Bc(3, X));
    c.sqc2(5, frame.at(c, 0x40));
    c.lq(2, frame.at(c, 0x40));
    c.sq(2, frame.at(c, 0x30));
    c.lqc2(3, frame.at(c, 0x20));
    c.lqc2(4, frame.at(c, 0x30));
    c.vu0().add(0b1111, 5, 3, Src::Vec(4));
    c.sqc2(5, frame.at(c, 0x40));
    c.lq(2, frame.at(c, 0x40));
    c.sq(2, frame.at(c, HEADING));
    c.lqc2(3, frame.at(c, HEADING));
    vu0_length_vf3(c);
    c.cfc2(3, 22);
    c.mtc1(3, 1);
    c.c_lt_s(1, 0);
    let heading_has_length = !c.fcc();
    c.lq(2, frame.at(c, DIRECTION));
    if heading_has_length {
        c.cycles += 7;
        c.mfc1(2, 1);
        c.qmtc2(2, 3);
        c.vu0().div(0, 3, 3, 0);
        c.lqc2(4, frame.at(c, HEADING));
        c.vu0().waitq();
        c.vu0().mul(0b1111, 5, 4, Src::Q);
        c.sqc2(5, frame.at(c, HEADING));
    } else {
        c.cycles += 2;
        c.sq(2, frame.at(c, HEADING));
    }
    // eye = focus + 30 * up - 250 * heading.
    c.cycles += 45;
    c.lq(2, frame.at(c, HEADING));
    c.g[A1][0] = c.g[S0][0];
    c.g[A0][0] = sx(frame.at(c, 0x40));
    c.sq(2, r32(c, S0).wrapping_add(SPOKE_HEADING));
    if callee::SPOKE_CHASE_GET_FOCUS_POINT
        .call(c, 0x0017_8168)
        .is_err()
    {
        return;
    }
    c.g[A0][0] = 0x50_0000;
    c.g[AT][0] = 0x41f0_0000;
    c.mtc1(1, 0);
    // 0x4ff160: world up; preserve the original split address construction.
    c.g[A0][0] = sx(r32(c, A0).wrapping_sub(0xea0));
    c.g[AT][0] = 0x437a_0000;
    c.mtc1(1, 1);
    c.mfc1(3, 0);
    c.lqc2(4, c.g[A0][0] as u32);
    c.qmtc2(3, 3);
    c.vu0().mul(0b1111, 5, 4, Src::Bc(3, X));
    c.sqc2(5, frame.at(c, 0x60));
    c.g[V0][0] = c.g[S2][0];
    c.lq(3, frame.at(c, 0x60));
    frame.restore(c, S0, SAVED_CAMERA);
    c.sq(3, frame.at(c, 0x50));
    c.lqc2(3, frame.at(c, 0x40));
    c.lqc2(4, frame.at(c, 0x50));
    c.vu0().add(0b1111, 5, 3, Src::Vec(4));
    c.sqc2(5, frame.at(c, 0x60));
    frame.restore(c, S1, SAVED_DIRECTION);
    c.lq(3, frame.at(c, 0x60));
    frame.restore_ra(c, SAVED_RA);
    c.sq(3, frame.at(c, 0x30));
    c.mfc1(4, 1);
    c.lqc2(4, frame.at(c, HEADING));
    c.qmtc2(4, 3);
    c.vu0().mul(0b1111, 5, 4, Src::Bc(3, X));
    c.sqc2(5, frame.at(c, 0x70));
    c.lq(3, frame.at(c, 0x70));
    c.sq(3, frame.at(c, 0x60));
    c.lqc2(3, frame.at(c, 0x30));
    c.lqc2(4, frame.at(c, 0x60));
    c.vu0().sub(0b1111, 5, 3, Src::Vec(4));
    c.sqc2(5, frame.at(c, 0x70));
    c.lq(3, frame.at(c, 0x70));
    c.sq(3, c.g[S2][0] as u32);
    frame.restore(c, S2, SAVED_OUTPUT);
    c.sq(3, frame.at(c, 0x20));
    frame.close(c);
}

/// `void SpokeChaseCameraAlgorithm_Update(Alg* self)` (0x178208):
/// gather the rider state and blend the eye toward the spoke camera's desired
/// eye. Retention falls with the focus-to-eye distance and is square-rooted
/// in handplant state 5. The focus is the target's focus point plus 37 units
/// along the world up vector. At other rates the retained share is raised to
/// the power 60/hz, so the eye keeps as much per 1/60 s as at 60 Hz.
pub fn spoke_chase_camera_algorithm_update(c: &mut Cpu) {
    use crate::game::camera::camera::{chase, chase_info};
    const RIG_RIDER: u32 = 4;
    const FOCUS: u32 = 0x20;
    const EYE: u32 = 0x40;
    const INFO_DIRECTION: u32 = chase_info::DIR;
    const SAVED_RA: u32 = 0xc0;
    const SAVED_CAMERA: u32 = 0xd0;
    const SAVED_RETENTION: u32 = 0xe0;
    const SAVED_ONE: u32 = 0xe8;
    // Stack +0x70..+0xb0: reused vector-expression and call-result spills.
    /// gp-0x5df4: 0.27136135, GatherRiderState f12 tuning argument.
    const GP_GATHER_F12: u32 = 0x5df4;
    /// gp-0x5df0: 0.9, GatherRiderState f13 tuning argument.
    const GP_GATHER_F13: u32 = 0x5df0;
    /// gp-0x5dec: 0.29420722, GatherRiderState f14 tuning argument.
    const GP_GATHER_F14: u32 = 0x5dec;
    /// gp-0x5de8: 0.851393, GatherRiderState f15 tuning argument.
    const GP_GATHER_F15: u32 = 0x5de8;
    /// gp-0x5de4: 0.85, GatherRiderState f16 tuning argument.
    const GP_GATHER_F16: u32 = 0x5de4;
    /// gp-0x5de0: 0.97, GatherRiderState f17 tuning argument.
    const GP_GATHER_F17: u32 = 0x5de0;
    /// gp-0x5ddc: 0.1, GatherRiderState f18 tuning argument.
    const GP_GATHER_F18: u32 = 0x5ddc;
    /// gp-0x5dd8: 0.6, GatherRiderState f19 tuning argument.
    const GP_GATHER_F19: u32 = 0x5dd8;
    /// gp-0x5dd4: pi/4, camera field of view.
    const GP_FOV: u32 = 0x5dd4;
    /// gp-0x5dd0: 1500, focus-to-eye distance where retention reaches zero.
    const GP_FAR_DISTANCE: u32 = 0x5dd0;
    /// gp-0x5dcc: 1350, distance interval above the 150-unit near threshold.
    const GP_DISTANCE_SPAN: u32 = 0x5dcc;
    /// gp-0x5dc8: 0.988, maximum retained eye share at 60 Hz.
    const GP_EYE_RETENTION: u32 = 0x5dc8;
    c.cycles += 39;
    let frame = Frame::open(c, 0xf0);
    c.lwc1(12, r32(c, GP).wrapping_sub(GP_GATHER_F12));
    frame.save(c, S0, SAVED_CAMERA);
    c.g[A1][0] = c.g[SP][0];
    c.g[S0][0] = c.g[A0][0];
    c.lwc1(13, r32(c, GP).wrapping_sub(GP_GATHER_F13));
    c.lwc1(14, r32(c, GP).wrapping_sub(GP_GATHER_F14));
    c.lwc1(15, r32(c, GP).wrapping_sub(GP_GATHER_F15));
    c.lwc1(16, r32(c, GP).wrapping_sub(GP_GATHER_F16));
    c.lwc1(17, r32(c, GP).wrapping_sub(GP_GATHER_F17));
    c.lwc1(18, r32(c, GP).wrapping_sub(GP_GATHER_F18));
    c.lwc1(19, r32(c, GP).wrapping_sub(GP_GATHER_F19));
    frame.save_ra(c, SAVED_RA);
    frame.save_fpr(c, 21, SAVED_ONE);
    c.g[RA][0] = sx(0x0017_8248);
    frame.save_fpr(c, 20, SAVED_RETENTION);
    if call_ptr(c, 0x0016_2568, 0x0017_8248).is_err() {
        return;
    }
    c.lwc1(0, r32(c, GP).wrapping_sub(GP_FOV));
    c.g[AT][0] = 0x4316_0000;
    c.mtc1(1, 2);
    c.swc1(0, c.g[S0][0] as u32);
    c.lqc2(3, r32(c, S0).wrapping_add(FOCUS));
    c.lqc2(4, r32(c, S0).wrapping_add(EYE));
    c.vu0().sub(0b1111, 5, 3, Src::Vec(4));
    c.sqc2(5, frame.at(c, 0x80));
    c.lq(2, frame.at(c, 0x80));
    c.sq(2, frame.at(c, 0x70));
    c.lqc2(3, frame.at(c, 0x70));
    c.vu0().add(0b1000, 6, 0, Src::Bc(0, W));
    c.vu0().mul(0b1111, 4, 3, Src::Vec(3));
    c.vu0().adda(0b1000, 4, Src::Bc(4, Y));
    c.vu0().madda(0b1000, 6, Src::Bc(4, Z));
    c.vu0().madd(0b1000, 4, 6, Src::Bc(4, W));
    c.vu0().sqrt(4, 0);
    c.vu0().waitq();
    c.cfc2(3, 22);
    c.mtc1(3, 1);
    c.c_le_s(2, 1);
    // Distance below 150 retains the full tuned share. Between 150 and
    // the far threshold it falls linearly; beyond the threshold it is zero.
    if !c.fcc() {
        c.cycles += 1;
        c.mtc1(0, 1);
    } else {
        c.cycles += 4;
        c.lwc1(0, r32(c, GP).wrapping_sub(GP_FAR_DISTANCE));
        c.c_le_s(1, 0);
        if c.fcc() {
            c.cycles += 5;
            c.sub_s(1, 1, 2);
            c.lwc1(0, r32(c, GP).wrapping_sub(GP_DISTANCE_SPAN));
            c.div_s(1, 1, 0);
        } else {
            c.cycles += 4;
            c.g[AT][0] = 0x3f80_0000;
            c.mtc1(1, 1);
        }
    }
    // Handplant (state 5) retains the square root of the effective share.
    c.cycles += 11;
    c.g[AT][0] = 0x3f80_0000;
    c.mtc1(1, 21);
    c.g[V0][0] = Addr(r32(c, S0).wrapping_add(chase::RIG)).lw(c);
    c.sub_s(1, 21, 1);
    c.lwc1(0, r32(c, GP).wrapping_sub(GP_EYE_RETENTION));
    c.g[A0][0] = Addr(r32(c, V0).wrapping_add(RIG_RIDER)).lw(c);
    c.g[RA][0] = sx(0x0017_82fc);
    c.mul_s(20, 1, 0);
    if call_ptr(c, callee::RIDER_GET_MAIN_STATE.addr, 0x0017_82fc).is_err() {
        return;
    }
    c.g[V1][0] = 0x5;
    if c.g[V0][0] == c.g[V1][0] {
        c.cycles += 1;
        c.sqrt_s(20, 20);
    }
    // Distance and handplant state shape the effective retained share first.
    // Keep the original FPU operations at 60 Hz, and preserve that share per
    // 1/60 second at other rates.
    let hz = crate::tick::rate(c);
    if hz != 60 {
        c.f[20] = f32::from_bits(c.f[20]).powf(60.0 / hz as f32).to_bits();
    }
    // Blend the old eye with ComputeDesiredEye, then raise the focus 37 units.
    c.cycles += 53;
    c.mfc1(2, 20);
    c.lqc2(4, r32(c, S0).wrapping_add(EYE));
    c.qmtc2(2, 3);
    c.vu0().mul(0b1111, 5, 4, Src::Bc(3, X));
    c.sqc2(5, frame.at(c, 0x90));
    c.g[A0][0] = sx(frame.at(c, 0xa0));
    c.lq(2, frame.at(c, 0x90));
    c.g[A1][0] = c.g[S0][0];
    c.g[A2][0] = sx(frame.at(c, INFO_DIRECTION));
    c.sub_s(20, 21, 20);
    c.g[RA][0] = sx(0x0017_833c);
    c.sq(2, frame.at(c, 0x80));
    if call_ptr(c, 0x0017_7fc0, 0x0017_833c).is_err() {
        return;
    }
    c.mfc1(2, 20);
    c.lqc2(4, frame.at(c, 0xa0));
    c.qmtc2(2, 3);
    c.vu0().mul(0b1111, 5, 4, Src::Bc(3, X));
    c.sqc2(5, frame.at(c, 0xb0));
    c.g[A1][0] = c.g[S0][0];
    c.lq(2, frame.at(c, 0xb0));
    c.g[A0][0] = sx(frame.at(c, 0x80));
    c.sq(2, frame.at(c, 0x90));
    c.lqc2(3, frame.at(c, 0x80));
    c.lqc2(4, frame.at(c, 0x90));
    c.vu0().add(0b1111, 5, 3, Src::Vec(4));
    c.sqc2(5, frame.at(c, 0xb0));
    c.lq(2, frame.at(c, 0xb0));
    c.sq(2, r32(c, S0).wrapping_add(EYE));
    c.g[RA][0] = sx(0x0017_8380);
    c.sq(2, frame.at(c, 0x70));
    if call_ptr(c, callee::SPOKE_CHASE_GET_FOCUS_POINT.addr, 0x0017_8380).is_err() {
        return;
    }
    c.g[V0][0] = 0x0050_0000;
    c.g[AT][0] = 0x4214_0000;
    c.mtc1(1, 0);
    // 0x4ff160: world up.
    c.g[V0][0] = sx(r32(c, V0).wrapping_sub(0xea0));
    frame.restore_ra(c, SAVED_RA);
    c.mfc1(3, 0);
    c.lqc2(4, c.g[V0][0] as u32);
    c.qmtc2(3, 3);
    c.vu0().mul(0b1111, 5, 4, Src::Bc(3, X));
    c.sqc2(5, frame.at(c, 0xa0));
    frame.restore_fpr(c, 21, SAVED_ONE);
    c.lq(2, frame.at(c, 0xa0));
    frame.restore_fpr(c, 20, SAVED_RETENTION);
    c.sq(2, frame.at(c, 0x90));
    c.lqc2(3, frame.at(c, 0x80));
    c.lqc2(4, frame.at(c, 0x90));
    c.vu0().add(0b1111, 5, 3, Src::Vec(4));
    c.sqc2(5, frame.at(c, 0xa0));
    c.lq(2, frame.at(c, 0xa0));
    c.sq(2, r32(c, S0).wrapping_add(FOCUS));
    frame.restore(c, S0, SAVED_CAMERA);
    c.sq(2, frame.at(c, 0x70));
    frame.close(c);
}

// ---------------------------------------------------------------------------
// Register and memory helpers.

/// `a + off`.
#[inline(always)]
pub(crate) fn p_8(a: u32, off: u32) -> u32 {
    a.wrapping_add(off)
}

// ---------------------------------------------------------------------------
// Frame slots. The first four words double as the child descriptor the
// recursion receives in `t1`, so they are written by the box tests.

// The twelve box/cell tests, in the order the original computes them:
// "the low/high half of the cell on this axis overlaps the box", then
// "the low/high half lies wholly inside the box".

use crate::events::back_edge_unwinds;

// ---------------------------------------------------------------------------
// The function.

// ---------------------------------------------------------------------------
// Default_3ChaseCameraAlgorithm_Update (0x176e10)

// ---------------------------------------------------------------------------
// CameraTrigger_ReadAction (0x001712b0)

// ---------------------------------------------------------------------------
// CameraTrigger_ReadSphereTriggerData (0x172fe0)

/// `void Default_3ChaseCameraAlgorithm_dtor(self)` (0x176da8): sets the
/// vtable (0x45ca38) at `+0x10`, then runs the base destructor
/// (`ChaseCameraAlgorithm_dtor`, 0x162458).
pub fn default_3_chase_camera_algorithm_dtor(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 10;
        let frame = Frame::open(c, 0x10);
        c.g[V0][0] = 0x46_0000;
        frame.save_ra(c, 0);
        c.g[V1][0] = c.g[A0][0];
        c.g[V0][0] = sx(r32(c, V0).wrapping_sub(0x35c8));
        Addr(r32(c, V1).wrapping_add(0x10)).sw(c, c.g[V0][0]);
        call_ptr(c, 0x0016_2458, 0x0017_6dc4)?;
        frame.restore_ra(c, 0);
        frame.close(c);
        Ok(())
    })
}

/// `$gp - k`: the address of a `$gp`-relative float constant or global.
pub(crate) fn camera_gp_slot(c: &Cpu, k: u32) -> u32 {
    (c.g[GP][0] as u32).wrapping_sub(k)
}

/// `void SpokeChaseCameraAlgorithm_ResetForRider(void* this, void* rider)`
/// (0x1783e0): the spoke chase camera's rider reset. Reads the rider's pose
/// as the bounded reset does; when it matches, it computes the desired eye
/// and focus point, scales the rider's offset through VU0, and runs the chase
/// base reset (`0x166c60`) and init (`0x166550`) before copying the offset
/// back into `this+0x20`.
pub fn spoke_chase_camera_algorithm_reset_for_rider(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 17;
        let frame = Frame::open(c, 0x80);
        frame.save(c, S1, 0x60);
        frame.save(c, S2, 0x50);
        c.g[S1][0] = c.g[A0][0];
        frame.save(c, S0, 0x70);
        c.g[S2][0] = c.g[A1][0];
        frame.save_ra(c, 0x40);
        c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x30));
        c.g[A0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x4));
        c.g[V1][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x6c0));
        c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x6c0));
        c.g[A1][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x38));
        c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x3c));
        let t = c.g[V0][0] as u32;
        c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(c.g[A1][0] as u32));
        call_ptr(c, t, 0x0017_841c)?;
        let rider_differs = c.g[S2][0] != c.g[V0][0];
        frame.restore(c, S0, 0x70);
        if !rider_differs {
            c.cycles += 58;
            c.g[A2][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x30));
            c.g[A0][0] = c.g[SP][0];
            c.g[V0][0] = c.lw(c.g[A2][0] as u32);
            c.g[A1][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x20));
            c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x24));
            let t = c.g[V1][0] as u32;
            c.g[A1][0] = sx((c.g[A2][0] as u32).wrapping_add(c.g[A1][0] as u32));
            call_ptr(c, t, 0x0017_8440)?;
            c.lq(5, frame.at(c, 0));
            c.g[S0][0] = sx(frame.at(c, 0x10));
            c.g[A2][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x30));
            c.g[A0][0] = c.g[S0][0];
            c.sq(5, (c.g[S1][0] as u32).wrapping_add(0x390));
            c.g[V0][0] = c.lw(c.g[A2][0] as u32);
            c.g[A1][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x18));
            c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x1c));
            let t = c.g[V1][0] as u32;
            c.g[A1][0] = sx((c.g[A2][0] as u32).wrapping_add(c.g[A1][0] as u32));
            call_ptr(c, t, 0x0017_8468)?;
            c.g[A0][0] = c.g[SP][0];
            c.g[A2][0] = c.g[S0][0];
            c.g[A1][0] = c.g[S1][0];
            call_ptr(c, 0x0017_7fc0, 0x0017_8478)?;
            c.lq(2, frame.at(c, 0));
            c.g[A0][0] = c.g[S0][0];
            c.g[A1][0] = c.g[S1][0];
            c.sq(2, (c.g[S1][0] as u32).wrapping_add(0x40));
            call_ptr(c, 0x0017_7ef8, 0x0017_848c)?;
            c.g[V1][0] = 0x0050_0000;
            c.g[AT][0] = 0x4214_0000;
            c.mtc1(AT, 0);
            c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_sub(0xea0));
            c.g[A1][0] = c.g[S2][0];
            c.mfc1(2, 0);
            c.lqc2(4, c.g[V1][0] as u32);
            c.qmtc2(2, 3);
            c.vu0().mul(0b1111, 5, 4, Src::Bc(3, X));
            c.sqc2(5, frame.at(c, 0x30));
            c.g[A0][0] = c.g[S1][0];
            c.lq(2, frame.at(c, 0x30));
            c.sq(2, frame.at(c, 0x20));
            c.lqc2(3, frame.at(c, 0x10));
            c.lqc2(4, frame.at(c, 0x20));
            c.vu0().add(0b1111, 5, 3, Src::Vec(4));
            c.sqc2(5, frame.at(c, 0x30));
            c.lq(2, frame.at(c, 0x30));
            c.sq(2, (c.g[S1][0] as u32).wrapping_add(0x20));
            c.sq(2, frame.at(c, 0));
            call_ptr(c, 0x0016_6c60, 0x0017_84e0)?;
            c.lwc1(12, camera_gp_slot(c, 0x5dc4));
            c.g[AT][0] = 0x4396_0000;
            c.mtc1(AT, 13);
            c.g[A0][0] = c.g[S1][0];
            call_ptr(c, 0x0016_6550, 0x0017_84f4)?;
            c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x10));
            c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x28));
            c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x2c));
            let t = c.g[V1][0] as u32;
            c.g[A0][0] = sx((c.g[S1][0] as u32).wrapping_add(c.g[A0][0] as u32));
            call_ptr(c, t, 0x0017_8508)?;
            frame.restore(c, S0, 0x70);
        }
        c.cycles += 5;
        frame.restore(c, S1, 0x60);
        frame.restore(c, S2, 0x50);
        frame.restore_ra(c, 0x40);
        frame.close(c);
        Ok(())
    })
}

/// The address `gp - off` (the generated code's `lwc1 f, -off(gp)`).
pub(crate) fn gp_minus(c: &Cpu, off: u32) -> u32 {
    (c.g[GP][0] as u32).wrapping_sub(off)
}

/// `SuperpipeChaseCameraAlgorithm_ComputeDesiredEye` (0x1785f0): the ideal eye
/// point. The chase line runs from `Point1` (+0x390) to `Point2` (+0x3a0); the
/// eye sits on it at the projection of the target's position (`GetPos`, the
/// vtable slot at self+0x30), pulled back 1500 units along the line. The
/// `t4Vector` result goes to the hidden return buffer in a0; self is in a1.
pub fn superpipe_chase_camera_compute_desired_eye(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 90;
        let frame = Frame::open(c, 0xa0);
        let at = sp(c);
        frame.save(c, 16, 0x90);
        frame.save(c, 17, 0x80);
        c.g[S0][0] = c.g[A1][0];
        frame.save_ra(c, 0x70);
        c.g[S1][0] = c.g[A0][0];
        let this = r32(c, S0);
        // dir = normalize(Point1 - Point2)
        c.lqc2(3, this.wrapping_add(0x390));
        c.lqc2(4, this.wrapping_add(0x3a0));
        c.vu0().sub(0b1111, 5, 3, Src::Vec(4));
        c.sqc2(5, at.wrapping_add(0x20));
        c.g[A0][0] = sx(at.wrapping_add(0x20));
        c.lq(2, at.wrapping_add(0x20));
        c.sq(2, at.wrapping_add(0x10));
        c.lqc2(3, at.wrapping_add(0x10));
        c.vu0().add(0b1000, 6, 0, Src::Bc(0, W));
        c.vu0().mul(0b1111, 4, 3, Src::Vec(3));
        c.vu0().adda(0b1000, 4, Src::Bc(4, Y));
        c.vu0().madda(0b1000, 6, Src::Bc(4, Z));
        c.vu0().madd(0b1000, 4, 6, Src::Bc(4, W));
        c.vu0().rsqrt(0, 3, 4, 0);
        c.vu0().waitq();
        c.vu0().mul(0b1111, 5, 3, Src::Q);
        c.sqc2(5, at.wrapping_add(0x20));
        c.lq(2, at.wrapping_add(0x20));
        // GetPos(self): the target's position, through the vtable at self+0x30.
        let obj = c.lw(this.wrapping_add(0x30));
        c.g[A2][0] = obj;
        c.sq(2, at);
        c.g[V1][0] = c.lw(obj as u32);
        c.g[A1][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x8));
        c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0xc));
        let target = c.g[V0][0] as u32;
        c.g[A1][0] = sx((obj as u32).wrapping_add(c.g[A1][0] as u32));
        call_ptr(c, target, 0x0017_866c)?;
        // rel = GetPos - Point1
        c.lqc2(3, at.wrapping_add(0x20));
        c.lqc2(4, this.wrapping_add(0x390));
        c.vu0().sub(0b1111, 5, 3, Src::Vec(4));
        c.sqc2(5, at.wrapping_add(0x30));
        c.lwc1(2, gp_minus(c, 0x5dac));
        c.lq(3, at.wrapping_add(0x30));
        c.g[V0][0] = c.g[S1][0];
        c.sq(3, at.wrapping_add(0x10));
        // t = dot(rel, dir) / dot(dir, dir)
        c.lqc2(3, at);
        c.lqc2(5, at);
        c.vu0().add(0b1000, 6, 0, Src::Bc(0, W));
        c.vu0().mul(0b1111, 4, 3, Src::Vec(5));
        c.vu0().adda(0b1000, 4, Src::Bc(4, Y));
        c.vu0().madda(0b1000, 6, Src::Bc(4, Z));
        c.vu0().madd(0b1000, 4, 6, Src::Bc(4, W));
        c.qmfc2(3, 4);
        c.mtc1(3, 1);
        c.lqc2(3, at.wrapping_add(0x10));
        c.lqc2(5, at);
        c.vu0().add(0b1000, 6, 0, Src::Bc(0, W));
        c.vu0().mul(0b1111, 4, 3, Src::Vec(5));
        c.vu0().adda(0b1000, 4, Src::Bc(4, Y));
        c.vu0().madda(0b1000, 6, Src::Bc(4, Z));
        c.vu0().madd(0b1000, 4, 6, Src::Bc(4, W));
        c.qmfc2(4, 4);
        c.mtc1(4, 0);
        c.div_s(0, 0, 1);
        c.mfc1(4, 0);
        c.lqc2(4, at);
        c.qmtc2(4, 3);
        c.vu0().mul(0b1111, 5, 4, Src::Bc(3, X));
        c.sqc2(5, at.wrapping_add(0x30));
        c.lq(3, at.wrapping_add(0x30));
        c.sq(3, at.wrapping_add(0x20));
        // off = Point1 + dir * t
        c.lqc2(3, this.wrapping_add(0x390));
        c.lqc2(4, at.wrapping_add(0x20));
        c.vu0().add(0b1111, 5, 3, Src::Vec(4));
        c.sqc2(5, at.wrapping_add(0x50));
        c.lq(3, at.wrapping_add(0x50));
        c.sq(3, at.wrapping_add(0x40));
        // eye = off - dir * 1500
        c.mfc1(4, 2);
        c.lqc2(4, at);
        c.qmtc2(4, 3);
        c.vu0().mul(0b1111, 5, 4, Src::Bc(3, X));
        c.sqc2(5, at.wrapping_add(0x60));
        c.lq(3, at.wrapping_add(0x60));
        c.sq(3, at.wrapping_add(0x50));
        c.lqc2(3, at.wrapping_add(0x40));
        c.lqc2(4, at.wrapping_add(0x50));
        c.vu0().sub(0b1111, 5, 3, Src::Vec(4));
        c.sqc2(5, at.wrapping_add(0x60));
        c.lq(3, at.wrapping_add(0x60));
        c.lq(16, at.wrapping_add(0x90));
        let s1 = r32(c, S1);
        c.sq(3, s1);
        c.lq(17, at.wrapping_add(0x80));
        c.g[RA][0] = c.ld(at.wrapping_add(0x70));
        c.sq(3, at.wrapping_add(0x30));
        frame.close(c);
        Ok(())
    })
}

/// `SuperpipeChaseCameraAlgorithm_ComputeLookAt` (0x178758): the look-at point,
/// 100 units above the target's position (`GetPos`, vtable slot at self+0x30),
/// with the hidden return buffer in a0 and self in a1.
pub fn superpipe_chase_camera_compute_look_at(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 33;
        let frame = Frame::open(c, 0x50);
        let at = sp(c);
        frame.save(c, 16, 0x40);
        frame.save_ra(c, 0x30);
        c.g[S0][0] = c.g[A0][0];
        c.g[A0][0] = c.g[SP][0];
        let obj = c.lw(r32(c, A1).wrapping_add(0x30));
        c.g[A2][0] = obj;
        c.g[V0][0] = c.lw(obj as u32);
        c.g[A1][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x8));
        c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0xc));
        let target = c.g[V1][0] as u32;
        c.g[A1][0] = sx((obj as u32).wrapping_add(c.g[A1][0] as u32));
        call_ptr(c, target, 0x0017_8784)?;
        // The up-vector scaled by -100.0 (the constant at 0x4ff160), plus the position.
        c.g[V1][0] = 0x0050_0000;
        c.g[AT][0] = 0xffff_ffff_c2c8_0000;
        c.mtc1(1, 0);
        c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_sub(0xea0));
        c.g[V0][0] = c.g[S0][0];
        c.mfc1(4, 0);
        c.lqc2(4, c.g[V1][0] as u32);
        c.qmtc2(4, 3);
        c.vu0().mul(0b1111, 5, 4, Src::Bc(3, X));
        c.sqc2(5, at.wrapping_add(0x20));
        frame.restore_ra(c, 0x30);
        c.lq(3, at.wrapping_add(0x20));
        c.sq(3, at.wrapping_add(0x10));
        c.lqc2(3, at);
        c.lqc2(4, at.wrapping_add(0x10));
        c.vu0().add(0b1111, 5, 3, Src::Vec(4));
        c.sqc2(5, at.wrapping_add(0x20));
        c.lq(3, at.wrapping_add(0x20));
        let s0 = r32(c, S0);
        c.sq(3, s0);
        frame.restore(c, 16, 0x40);
        frame.close(c);
        Ok(())
    })
}

/// `SuperpipeChaseCameraAlgorithm_Update` (0x1787e0): one frame of the
/// superpipe chase camera. Runs the base chase update, then computes the eye
/// (`ComputeDesiredEye`) and the look-at point (`ComputeLookAt`), stores both,
/// and pulls the eye toward the target when the eye-to-look distance is out of
/// range (above 600 units it is clamped; below 1 unit it is pinned).
pub fn superpipe_chase_camera_update(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 50;
        let frame = Frame::open(c, 0xd0);
        let at = sp(c);
        c.lwc1(12, gp_minus(c, 0x5da8));
        frame.save(c, 17, 0xb0);
        c.g[A1][0] = c.g[SP][0];
        c.lwc1(13, gp_minus(c, 0x5da4));
        c.lwc1(14, gp_minus(c, 0x5da0));
        c.lwc1(15, gp_minus(c, 0x5d9c));
        c.lwc1(16, gp_minus(c, 0x5d98));
        c.lwc1(17, gp_minus(c, 0x5d94));
        c.lwc1(18, gp_minus(c, 0x5d90));
        c.lwc1(19, gp_minus(c, 0x5d8c));
        frame.save(c, 16, 0xc0);
        frame.save_ra(c, 0xa0);
        c.g[S1][0] = c.g[A0][0];
        call_ptr(c, 0x0016_2568, 0x0017_881c)?;
        c.lwc1(0, gp_minus(c, 0x5d88));
        c.g[S0][0] = sx(at.wrapping_add(0x70));
        c.g[A0][0] = c.g[S0][0];
        c.g[A1][0] = c.g[S1][0];
        c.swc1(0, r32(c, S1));
        Callee {
            addr: 0x0017_85f0,
            f: ee::s02::f_001785f0,
        }
        .call(c, 0x0017_8834)?;
        c.lq(2, at.wrapping_add(0x70));
        c.g[A0][0] = c.g[S0][0];
        c.g[A1][0] = c.g[S1][0];
        c.sq(2, r32(c, S1).wrapping_add(0x40));
        Callee {
            addr: 0x0017_8758,
            f: ee::s02::f_00178758,
        }
        .call(c, 0x0017_8848)?;
        c.lq(2, at.wrapping_add(0x70));
        c.g[AT][0] = 0x3f80_0000;
        c.mtc1(1, 0);
        c.sq(2, r32(c, S1).wrapping_add(0x20));
        c.lqc2(3, r32(c, S1).wrapping_add(0x20));
        c.lqc2(4, r32(c, S1).wrapping_add(0x40));
        c.vu0().sub(0b1111, 5, 3, Src::Vec(4));
        c.sqc2(5, at.wrapping_add(0x80));
        c.lq(2, at.wrapping_add(0x80));
        c.sq(2, at.wrapping_add(0x70));
        c.lqc2(3, at.wrapping_add(0x70));
        c.vu0().add(0b1000, 6, 0, Src::Bc(0, W));
        c.vu0().mul(0b1111, 4, 3, Src::Vec(3));
        c.vu0().adda(0b1000, 4, Src::Bc(4, Y));
        c.vu0().madda(0b1000, 6, Src::Bc(4, Z));
        c.vu0().madd(0b1000, 4, 6, Src::Bc(4, W));
        c.vu0().sqrt(4, 0);
        c.vu0().waitq();
        c.cfc2(3, 22);
        c.mtc1(3, 1);
        // The distance |eye - look| against 1.0.
        'b_178924: {
            'b_17891c: {
                'b_1788d4: {
                    c.c_lt_s(1, 0);
                    let t = !c.fcc();
                    c.g[V0][0] = 0x0050_0000;
                    if t {
                        break 'b_1788d4;
                    }
                    // Distance below 1: pin the eye to a scaled up-vector.
                    c.cycles += 11;
                    c.g[AT][0] = 0x4416_0000;
                    c.mtc1(1, 0);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0xec0));
                    c.mfc1(3, 0);
                    c.lqc2(4, c.g[V0][0] as u32);
                    c.qmtc2(3, 3);
                    c.vu0().mul(0b1111, 5, 4, Src::Bc(3, X));
                    c.sqc2(5, at.wrapping_add(0x90));
                    c.lq(2, at.wrapping_add(0x90));
                    c.sq(2, at.wrapping_add(0x70));
                    break 'b_17891c;
                }
                // Distance at least 1: clamp the pull to 600 units.
                c.cycles += 6;
                c.g[AT][0] = 0x4416_0000;
                c.mtc1(1, 0);
                c.c_lt_s(0, 1);
                let t = !c.fcc();
                c.lq(16, at.wrapping_add(0xc0));
                if t {
                    break 'b_178924;
                }
                c.cycles += 12;
                c.div_s(0, 0, 1);
                c.mfc1(2, 0);
                c.lqc2(4, at.wrapping_add(0x70));
                c.qmtc2(2, 3);
                c.vu0().mul(0b1111, 5, 4, Src::Bc(3, X));
                c.sqc2(5, at.wrapping_add(0x70));
                c.lqc2(3, r32(c, S1).wrapping_add(0x20));
                c.lqc2(4, at.wrapping_add(0x70));
                c.vu0().sub(0b1111, 5, 3, Src::Vec(4));
                c.sqc2(5, at.wrapping_add(0x90));
                c.lq(2, at.wrapping_add(0x90));
                c.sq(2, r32(c, S1).wrapping_add(0x40));
                break 'b_17891c;
            }
            c.cycles += 2;
            c.sq(2, at.wrapping_add(0x80));
            c.lq(16, at.wrapping_add(0xc0));
            break 'b_178924;
        }
        c.cycles += 4;
        frame.restore(c, 17, 0xb0);
        frame.restore_ra(c, 0xa0);
        frame.close(c);
        Ok(())
    })
}

/// `Post_Race_1ChaseCameraAlgorithm_ctor` (0x1789e8): the post-race chase
/// camera's constructor. Runs the base chase constructor, sets the vtable and
/// the initial fields, then normalises the rider's direction into `+0x390`
/// (or, when the vector is degenerate, the fallback at `+0x398`).
pub fn post_race_1_chase_camera_ctor(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 37;
        let frame = Frame::open(c, 0x80);
        let at = sp(c);
        frame.save(c, 16, 0x70);
        c.g[S0][0] = c.g[A0][0];
        frame.save(c, 17, 0x60);
        frame.save(c, 18, 0x50);
        frame.save_ra(c, 0x40);
        c.g[S1][0] = c.g[A1][0];
        call_ptr(c, 0x0016_2318, 0x0017_8a08)?;
        let this = r32(c, S0);
        c.g[S2][0] = sx(this.wrapping_add(0x390));
        c.g[V1][0] = 0x0046_0000;
        c.g[V0][0] = 0x44;
        c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_sub(0x3428));
        c.sw(this.wrapping_add(0xc), c.g[V0][0]);
        c.sw(this.wrapping_add(0x10), c.g[V1][0]);
        c.g[A0][0] = sx(at.wrapping_add(0x10));
        c.sw(this.wrapping_add(0x3a0), 0);
        // First virtual call on the rider object (slot +0x18): the direction.
        c.g[V0][0] = c.lw(r32(c, S1));
        c.g[A1][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x18));
        c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x1c));
        let target = c.g[V1][0] as u32;
        c.g[A1][0] = sx(r32(c, S1).wrapping_add(c.g[A1][0] as u32));
        call_ptr(c, target, 0x0017_8a3c)?;
        c.g[AT][0] = 0x3f80_0000;
        c.mtc1(1, 1);
        c.lqc2(3, at.wrapping_add(0x10));
        c.vu0().add(0b1000, 6, 0, Src::Bc(0, W));
        c.vu0().mul(0b1111, 4, 3, Src::Vec(3));
        c.vu0().adda(0b1000, 4, Src::Bc(4, Y));
        c.vu0().madda(0b1000, 6, Src::Bc(4, Z));
        c.vu0().madd(0b1000, 4, 6, Src::Bc(4, W));
        c.vu0().sqrt(4, 0);
        c.vu0().waitq();
        c.cfc2(2, 22);
        c.mtc1(2, 0);
        c.c_lt_s(1, 0);
        let t = !c.fcc();
        c.g[A0][0] = sx(at.wrapping_add(0x20));
        'b_178adc: {
            'b_178ac4: {
                if t {
                    break 'b_178ac4;
                }
                c.cycles += 18;
                c.g[V0][0] = c.lw(r32(c, S1));
                c.g[A1][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x18));
                c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x1c));
                let target = c.g[V1][0] as u32;
                c.g[A1][0] = sx(r32(c, S1).wrapping_add(c.g[A1][0] as u32));
                call_ptr(c, target, 0x0017_8a90)?;
                c.lqc2(3, at.wrapping_add(0x20));
                c.vu0().add(0b1000, 6, 0, Src::Bc(0, W));
                c.vu0().mul(0b1111, 4, 3, Src::Vec(3));
                c.vu0().adda(0b1000, 4, Src::Bc(4, Y));
                c.vu0().madda(0b1000, 6, Src::Bc(4, Z));
                c.vu0().madd(0b1000, 4, 6, Src::Bc(4, W));
                c.vu0().rsqrt(0, 3, 4, 0);
                c.vu0().waitq();
                c.vu0().mul(0b1111, 5, 3, Src::Q);
                c.sqc2(5, at.wrapping_add(0x30));
                c.lq(2, at.wrapping_add(0x30));
                c.sq(2, at);
                break 'b_178adc;
            }
            c.cycles += 6;
            c.g[V0][0] = c.lw(r32(c, S1));
            c.g[A0][0] = c.g[SP][0];
            c.g[A1][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x20));
            c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x24));
            let target = c.g[V1][0] as u32;
            c.g[A1][0] = sx(r32(c, S1).wrapping_add(c.g[A1][0] as u32));
            call_ptr(c, target, 0x0017_8adc)?;
        }
        'b_178b58: {
            'b_178b48: {
                c.cycles += 18;
                c.lq(2, at);
                c.lwc1(0, gp_minus(c, 0x5d80));
                c.sq(2, r32(c, S2));
                c.sw(this.wrapping_add(0x398), 0);
                c.lqc2(3, this.wrapping_add(0x390));
                c.vu0().add(0b1000, 6, 0, Src::Bc(0, W));
                c.vu0().mul(0b1111, 4, 3, Src::Vec(3));
                c.vu0().adda(0b1000, 4, Src::Bc(4, Y));
                c.vu0().madda(0b1000, 6, Src::Bc(4, Z));
                c.vu0().madd(0b1000, 4, 6, Src::Bc(4, W));
                c.vu0().sqrt(4, 0);
                c.vu0().waitq();
                c.cfc2(2, 22);
                c.mtc1(2, 1);
                c.c_lt_s(0, 1);
                let t = !c.fcc();
                c.g[V0][0] = 0x0050_0000;
                if t {
                    break 'b_178b48;
                }
                c.cycles += 9;
                c.mfc1(2, 1);
                c.qmtc2(2, 3);
                c.vu0().div(0, 3, 3, 0);
                c.lqc2(4, this.wrapping_add(0x390));
                c.vu0().waitq();
                c.vu0().mul(0b1111, 5, 4, Src::Q);
                c.sqc2(5, this.wrapping_add(0x390));
                c.g[V0][0] = c.g[S0][0];
                break 'b_178b58;
            }
            c.cycles += 4;
            c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0xec0));
            c.lq(3, c.g[V0][0] as u32);
            c.sq(3, this.wrapping_add(0x390));
            c.g[V0][0] = c.g[S0][0];
        }
        c.cycles += 6;
        frame.restore(c, 17, 0x60);
        frame.restore(c, 16, 0x70);
        frame.restore(c, 18, 0x50);
        frame.restore_ra(c, 0x40);
        frame.close(c);
        Ok(())
    })
}

/// `void DebugMenu_InitWorldList(TrackFileMan* self)` (0x17a638, the C++
/// `cTrackFileMan_scanLocations`): clears the track list (count, BAM and
/// WC-BAM start counters, the 256 location records), asks the new-race
/// interface for the 22 location file names, lets `DebugMenu_CheckWorldFiles`
/// verify them and then adds one record per name that passed: file name copy,
/// the big-file pointer (`0x4a1290`), location id, BAM flag, and the WC-BAM
/// start flag when `DebugMenu_IsTrackSelectable` agrees.
pub fn debug_menu_init_world_list(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 30;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x170));
        c.g[V0][0] = 0x8000;
        c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x150));
        c.g[A1][0] = 0u64;
        c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x160));
        c.g[S1][0] = c.g[A0][0];
        c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x140));
        c.g[V0][0] = sx((c.g[S1][0] as u32).wrapping_add(c.g[V0][0] as u32));
        c.sq(30, (c.g[SP][0] as u32).wrapping_add(0xe0));
        c.g[A0][0] = sx((c.g[S1][0] as u32).wrapping_add(0x4));
        c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x130));
        c.g[A2][0] = 0x8c00;
        c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x120));
        c.g[S2][0] = 0u64;
        c.sq(21, (c.g[SP][0] as u32).wrapping_add(0x110));
        c.sq(22, (c.g[SP][0] as u32).wrapping_add(0x100));
        c.sq(23, (c.g[SP][0] as u32).wrapping_add(0xf0));
        c.sd((c.g[SP][0] as u32).wrapping_add(0xd0), c.g[RA][0]);
        c.sw(c.g[S1][0] as u32, 0u64);
        c.sw((c.g[V0][0] as u32).wrapping_add(0xc08), 0u64);
        c.sw((c.g[V0][0] as u32).wrapping_add(0xc04), 0u64);
        call_ptr(c, 0x003e6448, 0x0017a690)?;
        call_ptr(c, 0x0014dc80, 0x0017a698)?;
        c.g[A0][0] = c.g[V0][0];
        c.g[A1][0] = 0u64;
        call_ptr(c, 0x0014dd58, 0x0017a6a4)?;
        c.g[FP][0] = c.g[V0][0];
        c.g[S0][0] = c.g[SP][0];
        'l_17a6b0: loop {
            c.cycles += 8;
            c.g[A1][0] = c.g[S2][0];
            c.g[A0][0] = c.g[FP][0];
            call_ptr(c, 0x00144c48, 0x0017a6bc)?;
            c.g[S2][0] = sx((c.g[S2][0] as u32).wrapping_add(0x1));
            c.sw(c.g[S0][0] as u32, c.g[V0][0]);
            c.g[V0][0] = ((c.g[S2][0] as i64) < 22i64) as u64;
            let t = c.g[V0][0] != 0u64;
            c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x8));
            if t {
                if event_due(c) {
                    deliver_event_here(c, 0x0017a6b0);
                }
                continue 'l_17a6b0;
            } else {
                'b_17a800: {
                    c.cycles += 8;
                    c.g[V0][0] = 0x4a0000;
                    c.g[A0][0] = c.g[S1][0];
                    c.g[A1][0] = 0x16;
                    c.g[A2][0] = c.g[SP][0];
                    c.g[A3][0] = sx((c.g[V0][0] as u32).wrapping_add(0x1290));
                    call_ptr(c, 0x0017a978, 0x0017a6e8)?;
                    let t = c.g[V0][0] == 0u64;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x160));
                    if t {
                        break 'b_17a800;
                    } else {
                        'b_17a7fc: {
                            c.cycles += 4;
                            c.g[S0][0] = c.lw(c.g[S1][0] as u32);
                            c.g[V0][0] = ((c.g[S0][0] as i64) < 256i64) as u64;
                            let t = c.g[V0][0] == 0u64;
                            c.g[S4][0] = 0u64;
                            if t {
                                break 'b_17a7fc;
                            } else {
                                c.cycles += 6;
                                c.g[V1][0] = sx((c.g[S1][0] as u32).wrapping_add(0x88));
                                c.g[S7][0] = sx((c.g[S1][0] as u32).wrapping_add(0x84));
                                c.sw((c.g[SP][0] as u32).wrapping_add(0xc0), c.g[V1][0]);
                                c.g[S5][0] = sx((c.g[SP][0] as u32).wrapping_add(0x4));
                                c.g[V0][0] = c.lw(c.g[S5][0] as u32);
                                'l_17a718: loop {
                                    'b_17a7dc: {
                                        c.cycles += 2;
                                        let t = c.g[V0][0] == 0u64;
                                        c.g[S3][0] = 0x8c;
                                        if t {
                                            break 'b_17a7dc;
                                        } else {
                                            'b_17a7d4: {
                                                c.cycles += 38;
                                                c.g[V0][0] = 0x8000;
                                                c.mult(0, 16, 16, 19);
                                                c.g[S2][0] = sx((c.g[S1][0] as u32)
                                                    .wrapping_add(c.g[V0][0] as u32));
                                                c.g[A0][0] = c.g[FP][0];
                                                c.g[A1][0] = c.g[S4][0];
                                                c.g[S6][0] = 0x1;
                                                c.g[S0][0] =
                                                    sx((c.g[S0][0] as u32).wrapping_add(0x4));
                                                c.g[S0][0] = sx((c.g[S1][0] as u32)
                                                    .wrapping_add(c.g[S0][0] as u32));
                                                call_ptr(c, 0x00144c48, 0x0017a744)?;
                                                c.g[A1][0] = c.g[V0][0];
                                                c.g[A0][0] = c.g[S0][0];
                                                call_ptr(c, 0x004166f4, 0x0017a750)?;
                                                c.g[V1][0] = c.lw(c.g[S1][0] as u32);
                                                c.g[V0][0] = 0x4a0000;
                                                c.g[A1][0] =
                                                    c.lw((c.g[V0][0] as u32).wrapping_add(0x1290));
                                                c.g[A0][0] = c.g[S1][0];
                                                c.mult(0, 2, 3, 19);
                                                c.g[V1][0] = sx((c.g[V0][0] as u32)
                                                    .wrapping_add(c.g[S1][0] as u32));
                                                c.sw(
                                                    (c.g[V1][0] as u32).wrapping_add(0x44),
                                                    c.g[A1][0],
                                                );
                                                c.g[V0][0] = c.lw(c.g[S1][0] as u32);
                                                c.mult(0, 3, 2, 19);
                                                c.g[V0][0] = sx((c.g[V1][0] as u32)
                                                    .wrapping_add(c.g[S7][0] as u32));
                                                c.sw(c.g[V0][0] as u32, c.g[S4][0]);
                                                c.g[V0][0] =
                                                    c.lw((c.g[SP][0] as u32).wrapping_add(0xc0));
                                                c.g[V1][0] = c.lw(c.g[S1][0] as u32);
                                                c.lo[0] = c.g[V0][0];
                                                c.madd(0, 3, 3, 19);
                                                c.sw(c.g[V1][0] as u32, c.g[S6][0]);
                                                c.g[V0][0] =
                                                    c.lw((c.g[S2][0] as u32).wrapping_add(0xc04));
                                                c.g[V0][0] =
                                                    sx((c.g[V0][0] as u32).wrapping_add(0x1));
                                                c.sw(
                                                    (c.g[S2][0] as u32).wrapping_add(0xc04),
                                                    c.g[V0][0],
                                                );
                                                c.g[V1][0] = c.lw(c.g[S1][0] as u32);
                                                c.mult(0, 2, 3, 19);
                                                c.g[V1][0] = sx((c.g[V0][0] as u32)
                                                    .wrapping_add(c.g[S7][0] as u32));
                                                c.g[A1][0] = c.lw(c.g[V1][0] as u32);
                                                call_ptr(c, 0x00179fc8, 0x0017a7b0)?;
                                                let t = c.g[V0][0] == 0u64;
                                                c.g[V0][0] = c.lw(c.g[S1][0] as u32);
                                                if t {
                                                    break 'b_17a7d4;
                                                } else {
                                                    c.cycles += 7;
                                                    c.mult(0, 3, 2, 19);
                                                    c.g[V0][0] = sx((c.g[V1][0] as u32)
                                                        .wrapping_add(c.g[S1][0] as u32));
                                                    c.sw(
                                                        (c.g[V0][0] as u32).wrapping_add(0x8c),
                                                        c.g[S6][0],
                                                    );
                                                    c.g[V1][0] =
                                                        c.lw(
                                                            (c.g[S2][0] as u32).wrapping_add(0xc08)
                                                        );
                                                    c.g[V1][0] =
                                                        sx((c.g[V1][0] as u32).wrapping_add(0x1));
                                                    c.sw(
                                                        (c.g[S2][0] as u32).wrapping_add(0xc08),
                                                        c.g[V1][0],
                                                    );
                                                    c.g[V0][0] = c.lw(c.g[S1][0] as u32);
                                                    break 'b_17a7d4;
                                                }
                                            }
                                            c.cycles += 2;
                                            c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x1));
                                            c.sw(c.g[S1][0] as u32, c.g[V0][0]);
                                            break 'b_17a7dc;
                                        }
                                    }
                                    c.cycles += 4;
                                    c.g[S4][0] = sx((c.g[S4][0] as u32).wrapping_add(0x1));
                                    c.g[V0][0] = ((c.g[S4][0] as i64) < 22i64) as u64;
                                    let t = c.g[V0][0] == 0u64;
                                    c.g[S5][0] = sx((c.g[S5][0] as u32).wrapping_add(0x8));
                                    if t {
                                        break 'b_17a7fc;
                                    } else {
                                        c.cycles += 4;
                                        c.g[S0][0] = c.lw(c.g[S1][0] as u32);
                                        c.g[V0][0] = ((c.g[S0][0] as i64) < 256i64) as u64;
                                        if c.g[V0][0] != 0u64 {
                                            c.g[V0][0] = c.lw(c.g[S5][0] as u32);
                                            if event_due(c) {
                                                deliver_event_here(c, 0x0017a718);
                                            }
                                            continue 'l_17a718;
                                        } else {
                                            break 'b_17a7fc;
                                        }
                                    }
                                }
                            }
                        }
                        c.cycles += 1;
                        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x160));
                        break 'b_17a800;
                    }
                }
                c.cycles += 11;
                c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x150));
                c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x140));
                c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x130));
                c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x120));
                c.lq(21, (c.g[SP][0] as u32).wrapping_add(0x110));
                c.lq(22, (c.g[SP][0] as u32).wrapping_add(0x100));
                c.lq(23, (c.g[SP][0] as u32).wrapping_add(0xf0));
                c.lq(30, (c.g[SP][0] as u32).wrapping_add(0xe0));
                c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0xd0));
                let t = c.g[RA][0] as u32;
                c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x170));
                c.pc = t;
                return Ok(());
            }
        }
    });
}

/// `int DebugMenu_CheckWorldFiles(DebugMenu* self, int n, WorldSection* names, char* tag)`
/// (0x0017a978, `cTrackFileMan_checkLocation1`): whether every one of the `n`
/// section names is already registered in the menu's location table (the
/// file/big-file name pair, compared with `strcasecmp`); if one is missing it
/// builds the world's big-file path from `tag`, opens it, asks `isValidMap`
/// (0x3a6948) which sections it holds, and clears the `bFound` flag of the
/// entries the table already knows. Returns the `isValidMap` result (0 if all
/// were known or none found). Converted from the resumable generated body.
pub fn debug_menu_check_world_files(c: &mut Cpu) {
    if c.pc != 0x0017a978 {
        return debug_menu_check_world_files_resume(c);
    }
    guest(c, |c| {
        let mut pc: u32 = 0x0017a978;
        loop {
            match pc {
                0x0017a978 => {
                    c.cycles += 18;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0xe0));
                    c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x90));
                    c.sq(22, (c.g[SP][0] as u32).wrapping_add(0x70));
                    c.g[S4][0] = c.g[A0][0];
                    c.sq(23, (c.g[SP][0] as u32).wrapping_add(0x60));
                    c.g[S6][0] = c.g[A3][0];
                    c.sq(30, (c.g[SP][0] as u32).wrapping_add(0x50));
                    c.g[S7][0] = c.g[A2][0];
                    c.sq(16, (c.g[SP][0] as u32).wrapping_add(0xd0));
                    c.g[FP][0] = c.g[A1][0];
                    c.sq(17, (c.g[SP][0] as u32).wrapping_add(0xc0));
                    c.sq(18, (c.g[SP][0] as u32).wrapping_add(0xb0));
                    c.sq(19, (c.g[SP][0] as u32).wrapping_add(0xa0));
                    c.sq(21, (c.g[SP][0] as u32).wrapping_add(0x80));
                    c.sd((c.g[SP][0] as u32).wrapping_add(0x40), c.g[RA][0]);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x34), 0u64);
                    let t = (c.g[FP][0] as i64) <= 0;
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x30), 0u64);
                    if t {
                        pc = 0x0017aa40;
                        continue;
                    }
                    pc = 0x0017a9c0;
                    continue;
                }
                0x0017a9c0 => {
                    c.cycles += 2;
                    c.g[S2][0] = c.g[S7][0];
                    pc = 0x0017a9c8;
                    continue;
                }
                0x0017a9c8 => {
                    c.cycles += 5;
                    c.g[S5][0] = 0u64;
                    c.g[S3][0] = 0u64;
                    c.g[S1][0] = sx((c.g[S4][0] as u32).wrapping_add(0x44));
                    let t = true;
                    c.g[S0][0] = sx((c.g[S4][0] as u32).wrapping_add(0x4));
                    if t {
                        pc = 0x0017a9e8;
                        continue;
                    }
                    pc = 0x0017a9dc;
                    continue;
                }
                0x0017a9dc => {
                    c.cycles += 1;
                    pc = 0x0017a9e0;
                    continue;
                }
                0x0017a9e0 => {
                    c.cycles += 2;
                    c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x8c));
                    c.g[S3][0] = sx((c.g[S3][0] as u32).wrapping_add(0x1));
                    pc = 0x0017a9e8;
                    continue;
                }
                0x0017a9e8 => {
                    c.cycles += 4;
                    c.g[V0][0] = c.lw(c.g[S4][0] as u32);
                    c.g[V0][0] = ((c.g[S3][0] as i64) < (c.g[V0][0] as i64)) as u64;
                    let t = c.g[V0][0] == 0u64;

                    if t {
                        pc = 0x0017aa24;
                        continue;
                    }
                    pc = 0x0017a9f8;
                    continue;
                }
                0x0017a9f8 => {
                    c.cycles += 5;
                    c.g[A0][0] = c.lw(c.g[S2][0] as u32);
                    c.g[RA][0] = sx(0x0017aa04);
                    c.g[A1][0] = c.g[S0][0];
                    call_ptr(c, 0x0041aa88, 0x0017aa04)?;

                    if c.g[V0][0] != 0u64 {
                        c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_add(0x8c));
                        if back_edge_unwinds(c, 0x0017a9e0) {
                            return Ok(());
                        }
                        pc = 0x0017a9e0;
                        continue;
                    }
                    pc = 0x0017aa0c;
                    continue;
                }
                0x0017aa0c => {
                    c.cycles += 5;
                    c.g[A0][0] = c.g[S6][0];
                    c.g[RA][0] = sx(0x0017aa18);
                    c.g[A1][0] = c.g[S1][0];
                    call_ptr(c, 0x0041aa88, 0x0017aa18)?;

                    if c.g[V0][0] != 0u64 {
                        c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_add(0x8c));
                        if back_edge_unwinds(c, 0x0017a9e0) {
                            return Ok(());
                        }
                        pc = 0x0017a9e0;
                        continue;
                    }
                    pc = 0x0017aa20;
                    continue;
                }
                0x0017aa20 => {
                    c.cycles += 1;
                    c.g[S5][0] = 0x1;
                    pc = 0x0017aa24;
                    continue;
                }
                0x0017aa24 => {
                    c.cycles += 2;
                    let t = c.g[S5][0] == 0u64;
                    c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x34));
                    if t {
                        pc = 0x0017aa54;
                        continue;
                    }
                    pc = 0x0017aa2c;
                    continue;
                }
                0x0017aa2c => {
                    c.cycles += 5;
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x1));
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x34), c.g[V0][0]);
                    c.g[V0][0] = ((c.g[V0][0] as i64) < (c.g[FP][0] as i64)) as u64;
                    let t = c.g[V0][0] != 0u64;
                    c.g[S2][0] = sx((c.g[S2][0] as u32).wrapping_add(0x8));
                    if t {
                        if back_edge_unwinds(c, 0x0017a9c8) {
                            return Ok(());
                        }
                        pc = 0x0017a9c8;
                        continue;
                    }
                    pc = 0x0017aa40;
                    continue;
                }
                0x0017aa40 => {
                    c.cycles += 3;
                    c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x30));
                    let t = c.g[V1][0] != 0u64;
                    c.g[S1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x10));
                    if t {
                        pc = 0x0017aa60;
                        continue;
                    }
                    pc = 0x0017aa4c;
                    continue;
                }
                0x0017aa4c => {
                    c.cycles += 2;
                    let t = true;
                    c.g[V0][0] = 0u64;
                    if t {
                        pc = 0x0017ab98;
                        continue;
                    }
                    pc = 0x0017aa54;
                    continue;
                }
                0x0017aa54 => {
                    c.cycles += 3;
                    c.g[V0][0] = 0x1;
                    let t = true;
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x30), c.g[V0][0]);
                    if t {
                        if back_edge_unwinds(c, 0x0017aa40) {
                            return Ok(());
                        }
                        pc = 0x0017aa40;
                        continue;
                    }
                    pc = 0x0017aa60;
                    continue;
                }
                0x0017aa60 => {
                    c.cycles += 31;
                    c.g[S0][0] = 0x460000;
                    c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_sub(0x31e0));
                    c.g[A0][0] = c.g[S1][0];
                    c.g[RA][0] = sx(0x0017aa74);
                    c.g[A1][0] = c.g[S6][0];
                    call_ptr(c, 0x003182d8, 0x0017aa74)?;
                    c.g[A0][0] = c.g[SP][0];
                    c.g[A2][0] = c.g[S1][0];
                    c.g[RA][0] = sx(0x0017aa84);
                    c.g[A1][0] = c.g[S0][0];
                    call_ptr(c, 0x003186d0, 0x0017aa84)?;
                    c.g[A0][0] = c.g[S1][0];
                    c.g[RA][0] = sx(0x0017aa90);
                    c.g[A1][0] = 0x2;
                    call_ptr(c, 0x00318260, 0x0017aa90)?;
                    c.g[A2][0] = 0x4a0000;
                    c.g[S0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x20));
                    c.g[A1][0] = c.g[SP][0];
                    c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(0x1298));
                    c.g[RA][0] = sx(0x0017aaa8);
                    c.g[A0][0] = c.g[S1][0];
                    call_ptr(c, 0x00318630, 0x0017aaa8)?;
                    c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x10));
                    c.g[A2][0] = 0x100;
                    c.g[RA][0] = sx(0x0017aab8);
                    c.g[A0][0] = c.g[S0][0];
                    call_ptr(c, 0x003168b0, 0x0017aab8)?;
                    c.g[A0][0] = c.g[S1][0];
                    c.g[RA][0] = sx(0x0017aac4);
                    c.g[A1][0] = 0x2;
                    call_ptr(c, 0x00318260, 0x0017aac4)?;
                    c.g[A0][0] = c.lw(c.g[SP][0] as u32);
                    c.g[A1][0] = c.g[FP][0];
                    c.g[RA][0] = sx(0x0017aad4);
                    c.g[A2][0] = c.g[S7][0];
                    call_ptr(c, 0x003a6948, 0x0017aad4)?;
                    let t = c.g[V0][0] != 0u64;
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x38), c.g[V0][0]);
                    if t {
                        pc = 0x0017aafc;
                        continue;
                    }
                    pc = 0x0017aadc;
                    continue;
                }
                0x0017aadc => {
                    c.cycles += 8;
                    c.g[A0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x20));
                    c.g[RA][0] = sx(0x0017aae8);
                    c.g[A1][0] = 0x2;
                    call_ptr(c, 0x003168e8, 0x0017aae8)?;
                    c.g[A0][0] = c.g[SP][0];
                    c.g[RA][0] = sx(0x0017aaf4);
                    c.g[A1][0] = 0x2;
                    call_ptr(c, 0x00318260, 0x0017aaf4)?;
                    let t = true;
                    c.g[V0][0] = 0u64;
                    if t {
                        pc = 0x0017ab98;
                        continue;
                    }
                    pc = 0x0017aafc;
                    continue;
                }
                0x0017aafc => {
                    c.cycles += 2;
                    let t = (c.g[FP][0] as i64) <= 0;
                    c.g[A0][0] = 0u64;
                    if t {
                        pc = 0x0017ab7c;
                        continue;
                    }
                    pc = 0x0017ab04;
                    continue;
                }
                0x0017ab04 => {
                    c.cycles += 1;
                    c.g[V1][0] = sx((c.g[A0][0] as u32) << 3);
                    pc = 0x0017ab08;
                    continue;
                }
                0x0017ab08 => {
                    c.cycles += 5;
                    c.g[S3][0] = c.g[V1][0];
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[S7][0] as u32));
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x4));
                    let t = c.g[V0][0] == 0u64;
                    c.g[S5][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1));
                    if t {
                        pc = 0x0017ab6c;
                        continue;
                    }
                    pc = 0x0017ab1c;
                    continue;
                }
                0x0017ab1c => {
                    c.cycles += 1;
                    c.g[S2][0] = 0u64;
                    pc = 0x0017ab20;
                    continue;
                }
                0x0017ab20 => {
                    c.cycles += 4;
                    c.g[V0][0] = c.lw(c.g[S4][0] as u32);
                    c.g[V0][0] = ((c.g[S2][0] as i64) < (c.g[V0][0] as i64)) as u64;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V1][0] = 0x8c;
                    if t {
                        pc = 0x0017ab6c;
                        continue;
                    }
                    pc = 0x0017ab30;
                    continue;
                }
                0x0017ab30 => {
                    c.cycles += 9;
                    c.g[S1][0] = sx((c.g[S3][0] as u32).wrapping_add(c.g[S7][0] as u32));
                    c.mult(0, 2, 18, 3);
                    c.g[A0][0] = c.lw(c.g[S1][0] as u32);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x4));
                    c.g[S0][0] = sx((c.g[S4][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.g[RA][0] = sx(0x0017ab4c);
                    c.g[A1][0] = c.g[S0][0];
                    call_ptr(c, 0x0041aa88, 0x0017ab4c)?;

                    if c.g[V0][0] != 0u64 {
                        c.g[S2][0] = sx((c.g[S2][0] as u32).wrapping_add(0x1));
                        if back_edge_unwinds(c, 0x0017ab20) {
                            return Ok(());
                        }
                        pc = 0x0017ab20;
                        continue;
                    }
                    pc = 0x0017ab54;
                    continue;
                }
                0x0017ab54 => {
                    c.cycles += 5;
                    c.g[A1][0] = sx((c.g[S0][0] as u32).wrapping_add(0x40));
                    c.g[RA][0] = sx(0x0017ab60);
                    c.g[A0][0] = c.g[S6][0];
                    call_ptr(c, 0x0041aa88, 0x0017ab60)?;

                    if c.g[V0][0] != 0u64 {
                        c.g[S2][0] = sx((c.g[S2][0] as u32).wrapping_add(0x1));
                        if back_edge_unwinds(c, 0x0017ab20) {
                            return Ok(());
                        }
                        pc = 0x0017ab20;
                        continue;
                    }
                    pc = 0x0017ab68;
                    continue;
                }
                0x0017ab68 => {
                    c.cycles += 1;
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x4), 0u64);
                    pc = 0x0017ab6c;
                    continue;
                }
                0x0017ab6c => {
                    c.cycles += 4;
                    c.g[A0][0] = c.g[S5][0];
                    c.g[V0][0] = ((c.g[A0][0] as i64) < (c.g[FP][0] as i64)) as u64;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V1][0] = sx((c.g[A0][0] as u32) << 3);
                    if t {
                        if back_edge_unwinds(c, 0x0017ab08) {
                            return Ok(());
                        }
                        pc = 0x0017ab08;
                        continue;
                    }
                    pc = 0x0017ab7c;
                    continue;
                }
                0x0017ab7c => {
                    c.cycles += 7;
                    c.g[A0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x20));
                    c.g[RA][0] = sx(0x0017ab88);
                    c.g[A1][0] = 0x2;
                    call_ptr(c, 0x003168e8, 0x0017ab88)?;
                    c.g[A0][0] = c.g[SP][0];
                    c.g[RA][0] = sx(0x0017ab94);
                    c.g[A1][0] = 0x2;
                    call_ptr(c, 0x00318260, 0x0017ab94)?;
                    c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x38));
                    pc = 0x0017ab98;
                    continue;
                }
                0x0017ab98 => {
                    c.cycles += 12;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0xd0));
                    c.lq(17, (c.g[SP][0] as u32).wrapping_add(0xc0));
                    c.lq(18, (c.g[SP][0] as u32).wrapping_add(0xb0));
                    c.lq(19, (c.g[SP][0] as u32).wrapping_add(0xa0));
                    c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x90));
                    c.lq(21, (c.g[SP][0] as u32).wrapping_add(0x80));
                    c.lq(22, (c.g[SP][0] as u32).wrapping_add(0x70));
                    c.lq(23, (c.g[SP][0] as u32).wrapping_add(0x60));
                    c.lq(30, (c.g[SP][0] as u32).wrapping_add(0x50));
                    c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x40));
                    let t = c.g[RA][0] as u32;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0xe0));
                    c.pc = t;
                    return Ok(());
                }
                _ => {
                    c.jump_out(pc, 0x0017a978, 0x0017abc8);
                    return Ok(());
                }
            }
        }
    });
}

/// Native resume of `debug_menu_check_world_files` (converted from the `generated` body): any entry
/// other than 0x0017a978, after an unwound callee or event.
#[allow(
    unreachable_code,
    unused_assignments,
    unused_labels,
    unused_mut,
    unused_variables
)]
fn debug_menu_check_world_files_resume(c: &mut Cpu) {
    guest(c, |c| {
        let mut pc: u32 = c.pc;
        loop {
            match pc {
                0x0017a978 => {
                    c.cycles += 18;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0xe0));
                    c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x90));
                    c.sq(22, (c.g[SP][0] as u32).wrapping_add(0x70));
                    c.g[S4][0] = c.g[A0][0];
                    c.sq(23, (c.g[SP][0] as u32).wrapping_add(0x60));
                    c.g[S6][0] = c.g[A3][0];
                    c.sq(30, (c.g[SP][0] as u32).wrapping_add(0x50));
                    c.g[S7][0] = c.g[A2][0];
                    c.sq(16, (c.g[SP][0] as u32).wrapping_add(0xd0));
                    c.g[FP][0] = c.g[A1][0];
                    c.sq(17, (c.g[SP][0] as u32).wrapping_add(0xc0));
                    c.sq(18, (c.g[SP][0] as u32).wrapping_add(0xb0));
                    c.sq(19, (c.g[SP][0] as u32).wrapping_add(0xa0));
                    c.sq(21, (c.g[SP][0] as u32).wrapping_add(0x80));
                    c.sd((c.g[SP][0] as u32).wrapping_add(0x40), c.g[RA][0]);
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x34), 0u64);
                    let t = (c.g[FP][0] as i64) <= 0;
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x30), 0u64);
                    if t {
                        pc = 0x0017aa40;
                        continue;
                    }
                    pc = 0x0017a9c0;
                    continue;
                }
                0x0017a9c0 => {
                    c.cycles += 2;
                    c.g[S2][0] = c.g[S7][0];
                    pc = 0x0017a9c8;
                    continue;
                }
                0x0017a9c8 => {
                    c.cycles += 5;
                    c.g[S5][0] = 0u64;
                    c.g[S3][0] = 0u64;
                    c.g[S1][0] = sx((c.g[S4][0] as u32).wrapping_add(0x44));
                    let t = true;
                    c.g[S0][0] = sx((c.g[S4][0] as u32).wrapping_add(0x4));
                    if t {
                        pc = 0x0017a9e8;
                        continue;
                    }
                    pc = 0x0017a9dc;
                    continue;
                }
                0x0017a9dc => {
                    c.cycles += 1;
                    pc = 0x0017a9e0;
                    continue;
                }
                0x0017a9e0 => {
                    c.cycles += 2;
                    c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x8c));
                    c.g[S3][0] = sx((c.g[S3][0] as u32).wrapping_add(0x1));
                    pc = 0x0017a9e8;
                    continue;
                }
                0x0017a9e8 => {
                    c.cycles += 4;
                    c.g[V0][0] = c.lw(c.g[S4][0] as u32);
                    c.g[V0][0] = ((c.g[S3][0] as i64) < (c.g[V0][0] as i64)) as u64;
                    let t = c.g[V0][0] == 0u64;

                    if t {
                        pc = 0x0017aa24;
                        continue;
                    }
                    pc = 0x0017a9f8;
                    continue;
                }
                0x0017a9f8 => {
                    c.cycles += 5;
                    c.g[A0][0] = c.lw(c.g[S2][0] as u32);
                    c.g[RA][0] = sx(0x0017aa04);
                    c.g[A1][0] = c.g[S0][0];
                    call_ptr(c, 0x0041aa88, 0x0017aa04)?;

                    if c.g[V0][0] != 0u64 {
                        c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_add(0x8c));
                        if back_edge_unwinds(c, 0x0017a9e0) {
                            return Ok(());
                        }
                        pc = 0x0017a9e0;
                        continue;
                    }
                    pc = 0x0017aa0c;
                    continue;
                }
                0x0017aa0c => {
                    c.cycles += 5;
                    c.g[A0][0] = c.g[S6][0];
                    c.g[RA][0] = sx(0x0017aa18);
                    c.g[A1][0] = c.g[S1][0];
                    call_ptr(c, 0x0041aa88, 0x0017aa18)?;

                    if c.g[V0][0] != 0u64 {
                        c.g[S1][0] = sx((c.g[S1][0] as u32).wrapping_add(0x8c));
                        if back_edge_unwinds(c, 0x0017a9e0) {
                            return Ok(());
                        }
                        pc = 0x0017a9e0;
                        continue;
                    }
                    pc = 0x0017aa20;
                    continue;
                }
                0x0017aa20 => {
                    c.cycles += 1;
                    c.g[S5][0] = 0x1;
                    pc = 0x0017aa24;
                    continue;
                }
                0x0017aa24 => {
                    c.cycles += 2;
                    let t = c.g[S5][0] == 0u64;
                    c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x34));
                    if t {
                        pc = 0x0017aa54;
                        continue;
                    }
                    pc = 0x0017aa2c;
                    continue;
                }
                0x0017aa2c => {
                    c.cycles += 5;
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x1));
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x34), c.g[V0][0]);
                    c.g[V0][0] = ((c.g[V0][0] as i64) < (c.g[FP][0] as i64)) as u64;
                    let t = c.g[V0][0] != 0u64;
                    c.g[S2][0] = sx((c.g[S2][0] as u32).wrapping_add(0x8));
                    if t {
                        if back_edge_unwinds(c, 0x0017a9c8) {
                            return Ok(());
                        }
                        pc = 0x0017a9c8;
                        continue;
                    }
                    pc = 0x0017aa40;
                    continue;
                }
                0x0017aa40 => {
                    c.cycles += 3;
                    c.g[V1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x30));
                    let t = c.g[V1][0] != 0u64;
                    c.g[S1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x10));
                    if t {
                        pc = 0x0017aa60;
                        continue;
                    }
                    pc = 0x0017aa4c;
                    continue;
                }
                0x0017aa4c => {
                    c.cycles += 2;
                    let t = true;
                    c.g[V0][0] = 0u64;
                    if t {
                        pc = 0x0017ab98;
                        continue;
                    }
                    pc = 0x0017aa54;
                    continue;
                }
                0x0017aa54 => {
                    c.cycles += 3;
                    c.g[V0][0] = 0x1;
                    let t = true;
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x30), c.g[V0][0]);
                    if t {
                        if back_edge_unwinds(c, 0x0017aa40) {
                            return Ok(());
                        }
                        pc = 0x0017aa40;
                        continue;
                    }
                    pc = 0x0017aa60;
                    continue;
                }
                0x0017aa60 => {
                    c.cycles += 31;
                    c.g[S0][0] = 0x460000;
                    c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_sub(0x31e0));
                    c.g[A0][0] = c.g[S1][0];
                    c.g[RA][0] = sx(0x0017aa74);
                    c.g[A1][0] = c.g[S6][0];
                    call_ptr(c, 0x003182d8, 0x0017aa74)?;
                    c.g[A0][0] = c.g[SP][0];
                    c.g[A2][0] = c.g[S1][0];
                    c.g[RA][0] = sx(0x0017aa84);
                    c.g[A1][0] = c.g[S0][0];
                    call_ptr(c, 0x003186d0, 0x0017aa84)?;
                    c.g[A0][0] = c.g[S1][0];
                    c.g[RA][0] = sx(0x0017aa90);
                    c.g[A1][0] = 0x2;
                    call_ptr(c, 0x00318260, 0x0017aa90)?;
                    c.g[A2][0] = 0x4a0000;
                    c.g[S0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x20));
                    c.g[A1][0] = c.g[SP][0];
                    c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(0x1298));
                    c.g[RA][0] = sx(0x0017aaa8);
                    c.g[A0][0] = c.g[S1][0];
                    call_ptr(c, 0x00318630, 0x0017aaa8)?;
                    c.g[A1][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x10));
                    c.g[A2][0] = 0x100;
                    c.g[RA][0] = sx(0x0017aab8);
                    c.g[A0][0] = c.g[S0][0];
                    call_ptr(c, 0x003168b0, 0x0017aab8)?;
                    c.g[A0][0] = c.g[S1][0];
                    c.g[RA][0] = sx(0x0017aac4);
                    c.g[A1][0] = 0x2;
                    call_ptr(c, 0x00318260, 0x0017aac4)?;
                    c.g[A0][0] = c.lw(c.g[SP][0] as u32);
                    c.g[A1][0] = c.g[FP][0];
                    c.g[RA][0] = sx(0x0017aad4);
                    c.g[A2][0] = c.g[S7][0];
                    call_ptr(c, 0x003a6948, 0x0017aad4)?;
                    let t = c.g[V0][0] != 0u64;
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x38), c.g[V0][0]);
                    if t {
                        pc = 0x0017aafc;
                        continue;
                    }
                    pc = 0x0017aadc;
                    continue;
                }
                0x0017aadc => {
                    c.cycles += 8;
                    c.g[A0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x20));
                    c.g[RA][0] = sx(0x0017aae8);
                    c.g[A1][0] = 0x2;
                    call_ptr(c, 0x003168e8, 0x0017aae8)?;
                    c.g[A0][0] = c.g[SP][0];
                    c.g[RA][0] = sx(0x0017aaf4);
                    c.g[A1][0] = 0x2;
                    call_ptr(c, 0x00318260, 0x0017aaf4)?;
                    let t = true;
                    c.g[V0][0] = 0u64;
                    if t {
                        pc = 0x0017ab98;
                        continue;
                    }
                    pc = 0x0017aafc;
                    continue;
                }
                0x0017aafc => {
                    c.cycles += 2;
                    let t = (c.g[FP][0] as i64) <= 0;
                    c.g[A0][0] = 0u64;
                    if t {
                        pc = 0x0017ab7c;
                        continue;
                    }
                    pc = 0x0017ab04;
                    continue;
                }
                0x0017ab04 => {
                    c.cycles += 1;
                    c.g[V1][0] = sx((c.g[A0][0] as u32) << 3);
                    pc = 0x0017ab08;
                    continue;
                }
                0x0017ab08 => {
                    c.cycles += 5;
                    c.g[S3][0] = c.g[V1][0];
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[S7][0] as u32));
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x4));
                    let t = c.g[V0][0] == 0u64;
                    c.g[S5][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1));
                    if t {
                        pc = 0x0017ab6c;
                        continue;
                    }
                    pc = 0x0017ab1c;
                    continue;
                }
                0x0017ab1c => {
                    c.cycles += 1;
                    c.g[S2][0] = 0u64;
                    pc = 0x0017ab20;
                    continue;
                }
                0x0017ab20 => {
                    c.cycles += 4;
                    c.g[V0][0] = c.lw(c.g[S4][0] as u32);
                    c.g[V0][0] = ((c.g[S2][0] as i64) < (c.g[V0][0] as i64)) as u64;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V1][0] = 0x8c;
                    if t {
                        pc = 0x0017ab6c;
                        continue;
                    }
                    pc = 0x0017ab30;
                    continue;
                }
                0x0017ab30 => {
                    c.cycles += 9;
                    c.g[S1][0] = sx((c.g[S3][0] as u32).wrapping_add(c.g[S7][0] as u32));
                    c.mult(0, 2, 18, 3);
                    c.g[A0][0] = c.lw(c.g[S1][0] as u32);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x4));
                    c.g[S0][0] = sx((c.g[S4][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.g[RA][0] = sx(0x0017ab4c);
                    c.g[A1][0] = c.g[S0][0];
                    call_ptr(c, 0x0041aa88, 0x0017ab4c)?;

                    if c.g[V0][0] != 0u64 {
                        c.g[S2][0] = sx((c.g[S2][0] as u32).wrapping_add(0x1));
                        if back_edge_unwinds(c, 0x0017ab20) {
                            return Ok(());
                        }
                        pc = 0x0017ab20;
                        continue;
                    }
                    pc = 0x0017ab54;
                    continue;
                }
                0x0017ab54 => {
                    c.cycles += 5;
                    c.g[A1][0] = sx((c.g[S0][0] as u32).wrapping_add(0x40));
                    c.g[RA][0] = sx(0x0017ab60);
                    c.g[A0][0] = c.g[S6][0];
                    call_ptr(c, 0x0041aa88, 0x0017ab60)?;

                    if c.g[V0][0] != 0u64 {
                        c.g[S2][0] = sx((c.g[S2][0] as u32).wrapping_add(0x1));
                        if back_edge_unwinds(c, 0x0017ab20) {
                            return Ok(());
                        }
                        pc = 0x0017ab20;
                        continue;
                    }
                    pc = 0x0017ab68;
                    continue;
                }
                0x0017ab68 => {
                    c.cycles += 1;
                    c.sw((c.g[S1][0] as u32).wrapping_add(0x4), 0u64);
                    pc = 0x0017ab6c;
                    continue;
                }
                0x0017ab6c => {
                    c.cycles += 4;
                    c.g[A0][0] = c.g[S5][0];
                    c.g[V0][0] = ((c.g[A0][0] as i64) < (c.g[FP][0] as i64)) as u64;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V1][0] = sx((c.g[A0][0] as u32) << 3);
                    if t {
                        if back_edge_unwinds(c, 0x0017ab08) {
                            return Ok(());
                        }
                        pc = 0x0017ab08;
                        continue;
                    }
                    pc = 0x0017ab7c;
                    continue;
                }
                0x0017ab7c => {
                    c.cycles += 7;
                    c.g[A0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x20));
                    c.g[RA][0] = sx(0x0017ab88);
                    c.g[A1][0] = 0x2;
                    call_ptr(c, 0x003168e8, 0x0017ab88)?;
                    c.g[A0][0] = c.g[SP][0];
                    c.g[RA][0] = sx(0x0017ab94);
                    c.g[A1][0] = 0x2;
                    call_ptr(c, 0x00318260, 0x0017ab94)?;
                    c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x38));
                    pc = 0x0017ab98;
                    continue;
                }
                0x0017ab98 => {
                    c.cycles += 12;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0xd0));
                    c.lq(17, (c.g[SP][0] as u32).wrapping_add(0xc0));
                    c.lq(18, (c.g[SP][0] as u32).wrapping_add(0xb0));
                    c.lq(19, (c.g[SP][0] as u32).wrapping_add(0xa0));
                    c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x90));
                    c.lq(21, (c.g[SP][0] as u32).wrapping_add(0x80));
                    c.lq(22, (c.g[SP][0] as u32).wrapping_add(0x70));
                    c.lq(23, (c.g[SP][0] as u32).wrapping_add(0x60));
                    c.lq(30, (c.g[SP][0] as u32).wrapping_add(0x50));
                    c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x40));
                    let t = c.g[RA][0] as u32;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0xe0));
                    c.pc = t;
                    return Ok(());
                }
                _ => {
                    c.jump_out(pc, 0x0017a978, 0x0017abc8);
                    return Ok(());
                }
            }
        }
    });
}

/// `DebugMenu_ParseWorldListFile(DebugMenu* self, const char* path)` (0x17a378): loads the text file `path`
/// (`FILE_loadsizez`, 0x100 alignment), and scans it for file-name tokens (letters, digits, `_ - . /`, optionally
/// quoted, a `\` or `:` restarts the token after it, the extension is cut at the first `.`). Each token becomes an
/// `sStr`; if `DebugMenu_AddWorldIfMissing` accepts it, the name and tag are copied into
/// `self->entries[count]` (`0x8c` bytes at `+4`: name `+0`, tag `+0x40`, id `+0x80` = 0x16, flag `+0x84` = 0) and
/// `count` (`self+0`) is bumped. Frees the buffer afterwards.
#[allow(unreachable_code, unused_labels)]
pub fn debug_menu_parse_world_list_file(c: &mut Cpu) {
    guest(c, |c| {
        'b_17a614: {
            c.cycles += 16;
            c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x90));
            c.g[A2][0] = 0x100;
            c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x70));
            c.g[S1][0] = c.g[A0][0];
            c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x60));
            c.g[A0][0] = c.g[A1][0];
            c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x80));
            c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x50));
            c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x40));
            c.sq(21, (c.g[SP][0] as u32).wrapping_add(0x30));
            c.sd((c.g[SP][0] as u32).wrapping_add(0x20), c.g[RA][0]);
            c.g[RA][0] = sx(0x0017a3ac);
            c.g[A1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x10));
            call_ptr(c, 0x003e1a70, 0x0017a3ac)?;
            c.g[S2][0] = c.g[V0][0];
            let t = c.g[S2][0] == 0u64;
            c.g[S0][0] = c.g[S2][0];
            if t {
                break 'b_17a614;
            } else {
                c.cycles += 4;
                c.g[S5][0] = 0x22;
                c.g[S4][0] = 0x27;
                c.g[S3][0] = 0x8c;
                c.g[A2][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x10));
                'l_17a3c8: loop {
                    'b_17a60c: {
                        c.cycles += 4;
                        c.g[V0][0] = sx((c.g[S2][0] as u32).wrapping_add(c.g[A2][0] as u32));
                        c.g[V0][0] = (c.g[S0][0] < c.g[V0][0]) as u64;
                        let t = c.g[V0][0] == 0u64;
                        c.g[A1][0] = 0u64;
                        if t {
                            break 'b_17a60c;
                        } else {
                            'b_17a408: {
                                'b_17a404: {
                                    c.cycles += 4;
                                    c.g[V1][0] = c.lb(c.g[S0][0] as u32);
                                    c.g[V0][0] = 0x20;
                                    let t = c.g[V1][0] == c.g[V0][0];
                                    c.g[A0][0] = c.lbu(c.g[S0][0] as u32);
                                    if t {
                                        break 'b_17a404;
                                    } else {
                                        c.cycles += 3;
                                        c.g[V0][0] = 0x9;
                                        let t = c.g[V1][0] == c.g[V0][0];
                                        c.g[V0][0] = 0xa;
                                        if t {
                                            break 'b_17a404;
                                        } else {
                                            c.cycles += 2;
                                            let t = c.g[V1][0] == c.g[V0][0];
                                            c.g[V0][0] = 0xd;
                                            if t {
                                                break 'b_17a404;
                                            } else {
                                                c.cycles += 2;
                                                let t = c.g[V1][0] != c.g[V0][0];

                                                if t {
                                                    break 'b_17a408;
                                                } else {
                                                    break 'b_17a404;
                                                }
                                            }
                                        }
                                    }
                                }
                                c.cycles += 1;
                                c.g[A1][0] = 0x1;
                                break 'b_17a408;
                            }
                            c.cycles += 2;
                            if c.g[A1][0] != 0u64 {
                                c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x1));
                                if event_due(c) {
                                    deliver_event_here(c, 0x0017a3c8);
                                }
                                continue 'l_17a3c8;
                            } else {
                                c.cycles += 4;
                                c.g[V0][0] =
                                    sx((c.g[S2][0] as u32).wrapping_add(c.g[A2][0] as u32));
                                c.g[V0][0] = (c.g[S0][0] < c.g[V0][0]) as u64;
                                let t = c.g[V0][0] == 0u64;
                                c.g[V0][0] = sx((c.g[A0][0] as u32) << 24);
                                if t {
                                    break 'b_17a60c;
                                } else {
                                    'b_17a43c: {
                                        'b_17a438: {
                                            c.cycles += 3;
                                            c.g[V0][0] =
                                                sx(((c.g[V0][0] as u32) as i32 >> 24) as u32);
                                            if c.g[V0][0] == c.g[S5][0] {
                                                c.g[S0][0] =
                                                    sx((c.g[S0][0] as u32).wrapping_add(0x1));
                                                break 'b_17a438;
                                            } else {
                                                c.cycles += 2;
                                                let t = c.g[V0][0] != c.g[S4][0];
                                                c.g[V1][0] = sx((c.g[S2][0] as u32)
                                                    .wrapping_add(c.g[A2][0] as u32));
                                                if t {
                                                    break 'b_17a43c;
                                                } else {
                                                    c.cycles += 1;
                                                    c.g[S0][0] =
                                                        sx((c.g[S0][0] as u32).wrapping_add(0x1));
                                                    break 'b_17a438;
                                                }
                                            }
                                        }
                                        c.cycles += 1;
                                        c.g[V1][0] =
                                            sx((c.g[S2][0] as u32).wrapping_add(c.g[A2][0] as u32));
                                        break 'b_17a43c;
                                    }
                                    c.cycles += 3;
                                    c.g[V0][0] = (c.g[S0][0] < c.g[V1][0]) as u64;
                                    let t = c.g[V0][0] == 0u64;
                                    c.g[T5][0] = c.g[A2][0];
                                    if t {
                                        break 'b_17a60c;
                                    } else {
                                        c.cycles += 6;
                                        c.g[T0][0] = c.g[V1][0];
                                        c.g[A1][0] = c.g[S0][0];
                                        c.g[A2][0] = 0u64;
                                        c.g[T7][0] = 0x5c;
                                        c.g[T6][0] = 0x3a;
                                        'l_17a460: loop {
                                            'b_17a548: {
                                                'b_17a53c: {
                                                    'b_17a528: {
                                                        c.cycles += 3;
                                                        c.g[V0][0] =
                                                            (c.g[S0][0] < c.g[T0][0]) as u64;
                                                        let t = c.g[V0][0] == 0u64;
                                                        c.g[A0][0] = c.lbu(c.g[S0][0] as u32);
                                                        if t {
                                                            break 'b_17a528;
                                                        } else {
                                                            c.cycles += 7;
                                                            c.g[T4][0] = 0x5f;
                                                            c.g[T3][0] = 0x2e;
                                                            c.g[T2][0] = 0x2d;
                                                            c.g[T1][0] = 0x2f;
                                                            c.g[A3][0] = sx((c.g[S2][0] as u32)
                                                                .wrapping_add(c.g[T5][0] as u32));
                                                            c.g[V1][0] = c.lb(c.g[S0][0] as u32);
                                                            'l_17a488: loop {
                                                                'b_17a4dc: {
                                                                    'b_17a4d8: {
                                                                        c.cycles += 4;
                                                                        c.g[V0][0] =
                                                                            sx((c.g[V1][0] as u32)
                                                                                .wrapping_sub(
                                                                                    0x61,
                                                                                ));
                                                                        c.g[V0][0] = (c.g[V0][0]
                                                                            < 0x1au64)
                                                                            as u64;
                                                                        let t = c.g[V0][0] != 0u64;
                                                                        c.g[A0][0] = 0u64;
                                                                        if t {
                                                                            break 'b_17a4d8;
                                                                        } else {
                                                                            c.cycles += 4;
                                                                            c.g[V0][0] =
                                                                                sx((c.g[V1][0]
                                                                                    as u32)
                                                                                    .wrapping_sub(
                                                                                        0x41,
                                                                                    ));
                                                                            c.g[V0][0] = (c.g[V0]
                                                                                [0]
                                                                                < 0x1au64)
                                                                                as u64;
                                                                            if c.g[V0][0] != 0u64 {
                                                                                c.g[A0][0] = 0x1;
                                                                                break 'b_17a4dc;
                                                                            } else {
                                                                                c.cycles += 4;
                                                                                c.g[V0][0] = sx((c.g[V1][0] as u32).wrapping_sub(0x30));
                                                                                c.g[V0][0] = (c.g
                                                                                    [V0][0]
                                                                                    < 0xau64)
                                                                                    as u64;
                                                                                if c.g[V0][0]
                                                                                    != 0u64
                                                                                {
                                                                                    c.g[A0][0] =
                                                                                        0x1;
                                                                                    break 'b_17a4dc;
                                                                                } else {
                                                                                    c.cycles += 2;
                                                                                    if c.g[V1][0]
                                                                                        == c.g[T4]
                                                                                            [0]
                                                                                    {
                                                                                        c.g[A0]
                                                                                            [0] =
                                                                                            0x1;
                                                                                        break 'b_17a4dc;
                                                                                    } else {
                                                                                        c.cycles +=
                                                                                            2;
                                                                                        if c.g[V1]
                                                                                            [0]
                                                                                            == c.g
                                                                                                [T3]
                                                                                                [0]
                                                                                        {
                                                                                            c.g[A0][0] = 0x1;
                                                                                            break 'b_17a4dc;
                                                                                        } else {
                                                                                            c.cycles += 2;
                                                                                            if c.g[V1][0] == c.g[T2][0] {
c.g[A0][0] = 0x1;
break 'b_17a4dc;
} else {
c.cycles += 2;
let t = c.g[V1][0] != c.g[T1][0];

if t {
break 'b_17a4dc;
} else {
break 'b_17a4d8;
}
}
                                                                                        }
                                                                                    }
                                                                                }
                                                                            }
                                                                        }
                                                                    }
                                                                    c.cycles += 1;
                                                                    c.g[A0][0] = 0x1;
                                                                    break 'b_17a4dc;
                                                                }
                                                                'b_17a510: {
                                                                    c.cycles += 2;
                                                                    let t = c.g[A0][0] == 0u64;
                                                                    c.g[V0][0] = (c.g[S0][0]
                                                                        < c.g[T0][0])
                                                                        as u64;
                                                                    if t {
                                                                        break 'b_17a510;
                                                                    } else {
                                                                        'b_17a500: {
                                                                            c.cycles += 2;
                                                                            if c.g[A2][0] != 0u64 {
                                                                                c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x1));
                                                                                break 'b_17a500;
                                                                            } else {
                                                                                c.cycles += 5;
                                                                                c.g[V0][0] = c
                                                                                    .lb(c.g[S0][0]
                                                                                        as u32);
                                                                                c.g[A2][0] =
                                                                                    c.g[S0][0];
                                                                                c.g[V0][0] = c.g
                                                                                    [V0][0]
                                                                                    ^ 0x2e;
                                                                                if c.g[V0][0] != 0 {
                                                                                    c.g[A2][0] =
                                                                                        0u64;
                                                                                }
                                                                                c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x1));
                                                                                break 'b_17a500;
                                                                            }
                                                                        }
                                                                        c.cycles += 3;
                                                                        c.g[V0][0] = (c.g[S0][0]
                                                                            < c.g[A3][0])
                                                                            as u64;
                                                                        if c.g[V0][0] != 0u64 {
                                                                            c.g[V1][0] = c
                                                                                .lb(c.g[S0][0]
                                                                                    as u32);
                                                                            if event_due(c) {
                                                                                deliver_event_here(
                                                                                    c, 0x0017a488,
                                                                                );
                                                                            }
                                                                            continue 'l_17a488;
                                                                        } else {
                                                                            c.cycles += 1;
                                                                            c.g[V0][0] = (c.g[S0]
                                                                                [0]
                                                                                < c.g[T0][0])
                                                                                as u64;
                                                                            break 'b_17a510;
                                                                        }
                                                                    }
                                                                }
                                                                c.cycles += 2;
                                                                let t = c.g[V0][0] == 0u64;
                                                                c.g[A0][0] =
                                                                    c.lbu(c.g[S0][0] as u32);
                                                                if t {
                                                                    break 'b_17a528;
                                                                } else {
                                                                    c.cycles += 4;
                                                                    c.g[V0][0] = sx((c.g[A0][0]
                                                                        as u32)
                                                                        << 24);
                                                                    c.g[V0][0] = sx(((c.g[V0][0]
                                                                        as u32)
                                                                        as i32
                                                                        >> 24)
                                                                        as u32);
                                                                    if c.g[V0][0] == c.g[T7][0] {
                                                                        c.g[A1][0] =
                                                                            sx((c.g[S0][0] as u32)
                                                                                .wrapping_add(0x1));
                                                                        break 'b_17a53c;
                                                                    } else {
                                                                        break 'b_17a528;
                                                                    }
                                                                }
                                                            }
                                                        }
                                                    }
                                                    c.cycles += 4;
                                                    c.g[V0][0] = sx((c.g[A0][0] as u32) << 24);
                                                    c.g[V0][0] = sx(((c.g[V0][0] as u32) as i32
                                                        >> 24)
                                                        as u32);
                                                    let t = c.g[V0][0] != c.g[T6][0];
                                                    c.g[V0][0] = c
                                                        .lw((c.g[SP][0] as u32).wrapping_add(0x10));
                                                    if t {
                                                        break 'b_17a548;
                                                    } else {
                                                        c.cycles += 1;
                                                        c.g[A1][0] =
                                                            sx((c.g[S0][0] as u32)
                                                                .wrapping_add(0x1));
                                                        break 'b_17a53c;
                                                    }
                                                }
                                                c.cycles += 3;
                                                c.g[A2][0] = 0u64;
                                                let t = true;
                                                c.g[S0][0] = c.g[A1][0];
                                                if t {
                                                    if event_due(c) {
                                                        deliver_event_here(c, 0x0017a460);
                                                    }
                                                    continue 'l_17a460;
                                                } else {
                                                    break 'b_17a548;
                                                }
                                            }
                                            'b_17a570: {
                                                c.cycles += 4;
                                                c.g[V0][0] = sx((c.g[S2][0] as u32)
                                                    .wrapping_add(c.g[V0][0] as u32));
                                                c.g[V0][0] = (c.g[S0][0] < c.g[V0][0]) as u64;
                                                let t = c.g[V0][0] == 0u64;
                                                if c.g[A2][0] == 0 {
                                                    c.g[A2][0] = c.g[S0][0];
                                                }
                                                if t {
                                                    break 'b_17a570;
                                                } else {
                                                    c.cycles += 4;
                                                    c.g[V0][0] = sx((c.g[A0][0] as u32) << 24);
                                                    c.g[V0][0] = sx(((c.g[V0][0] as u32) as i32
                                                        >> 24)
                                                        as u32);
                                                    if c.g[V0][0] == c.g[S5][0] {
                                                        c.g[S0][0] =
                                                            sx((c.g[S0][0] as u32)
                                                                .wrapping_add(0x1));
                                                        break 'b_17a570;
                                                    } else {
                                                        c.cycles += 2;
                                                        if c.g[V0][0] == c.g[S4][0] {
                                                            c.g[S0][0] = sx((c.g[S0][0] as u32)
                                                                .wrapping_add(0x1));
                                                            break 'b_17a570;
                                                        } else {
                                                            break 'b_17a570;
                                                        }
                                                    }
                                                }
                                            }
                                            c.cycles += 2;
                                            if c.g[A2][0] == c.g[A1][0] {
                                                c.g[A2][0] =
                                                    c.lw((c.g[SP][0] as u32).wrapping_add(0x10));
                                                if event_due(c) {
                                                    deliver_event_here(c, 0x0017a3c8);
                                                }
                                                continue 'l_17a3c8;
                                            } else {
                                                'b_17a5f8: {
                                                    c.cycles += 9;
                                                    c.g[A2][0] = sx((c.g[A2][0] as u32)
                                                        .wrapping_sub(c.g[A1][0] as u32));
                                                    c.g[RA][0] = sx(0x0017a584);
                                                    c.g[A0][0] = c.g[SP][0];
                                                    call_ptr(c, 0x00318350, 0x0017a584)?;
                                                    c.g[A1][0] = c.lw(c.g[SP][0] as u32);
                                                    c.g[A0][0] = c.g[S1][0];
                                                    c.g[RA][0] = sx(0x0017a594);
                                                    c.g[A2][0] = c.g[A1][0];
                                                    call_ptr(c, 0x0017a830, 0x0017a594)?;
                                                    let t = c.g[V0][0] == 0u64;
                                                    c.g[A1][0] = c.lw(c.g[SP][0] as u32);
                                                    if t {
                                                        break 'b_17a5f8;
                                                    } else {
                                                        c.cycles += 23;
                                                        c.g[A0][0] = c.lw(c.g[S1][0] as u32);
                                                        c.mult(0, 4, 4, 19);
                                                        c.g[A0][0] =
                                                            sx((c.g[A0][0] as u32)
                                                                .wrapping_add(0x4));
                                                        c.g[RA][0] = sx(0x0017a5b0);
                                                        c.g[A0][0] = sx((c.g[S1][0] as u32)
                                                            .wrapping_add(c.g[A0][0] as u32));
                                                        call_ptr(c, 0x004166f4, 0x0017a5b0)?;
                                                        c.g[A0][0] = c.lw(c.g[S1][0] as u32);
                                                        c.g[A1][0] = c.lw(c.g[SP][0] as u32);
                                                        c.mult(0, 2, 4, 19);
                                                        c.g[A0][0] = sx((c.g[V0][0] as u32)
                                                            .wrapping_add(c.g[S1][0] as u32));
                                                        c.g[RA][0] = sx(0x0017a5c8);
                                                        c.g[A0][0] =
                                                            sx((c.g[A0][0] as u32)
                                                                .wrapping_add(0x44));
                                                        call_ptr(c, 0x004166f4, 0x0017a5c8)?;
                                                        c.g[V1][0] = c.lw(c.g[S1][0] as u32);
                                                        c.g[A0][0] = 0x16;
                                                        c.mult(0, 2, 3, 19);
                                                        c.g[V1][0] = sx((c.g[V0][0] as u32)
                                                            .wrapping_add(c.g[S1][0] as u32));
                                                        c.sw(
                                                            (c.g[V1][0] as u32).wrapping_add(0x84),
                                                            c.g[A0][0],
                                                        );
                                                        c.g[V0][0] = c.lw(c.g[S1][0] as u32);
                                                        c.mult(0, 3, 2, 19);
                                                        c.g[V0][0] = sx((c.g[V1][0] as u32)
                                                            .wrapping_add(c.g[S1][0] as u32));
                                                        c.sw(
                                                            (c.g[V0][0] as u32).wrapping_add(0x88),
                                                            0u64,
                                                        );
                                                        c.g[V1][0] = c.lw(c.g[S1][0] as u32);
                                                        c.g[V1][0] =
                                                            sx((c.g[V1][0] as u32)
                                                                .wrapping_add(0x1));
                                                        c.sw(c.g[S1][0] as u32, c.g[V1][0]);
                                                        break 'b_17a5f8;
                                                    }
                                                }
                                                c.cycles += 5;
                                                c.g[A0][0] = c.g[SP][0];
                                                c.g[RA][0] = sx(0x0017a604);
                                                c.g[A1][0] = 0x2;
                                                call_ptr(c, 0x00318260, 0x0017a604)?;
                                                let t = true;
                                                c.g[A2][0] =
                                                    c.lw((c.g[SP][0] as u32).wrapping_add(0x10));
                                                if t {
                                                    if event_due(c) {
                                                        deliver_event_here(c, 0x0017a3c8);
                                                    }
                                                    continue 'l_17a3c8;
                                                } else {
                                                    break 'b_17a60c;
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                    c.cycles += 2;
                    c.g[RA][0] = sx(0x0017a614);
                    c.g[A0][0] = c.g[S2][0];
                    call_ptr(c, 0x002523a8, 0x0017a614)?;
                    break 'b_17a614;
                }
            }
        }
        c.cycles += 9;
        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x80));
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x70));
        c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x60));
        c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x50));
        c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x40));
        c.lq(21, (c.g[SP][0] as u32).wrapping_add(0x30));
        c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x20));
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x90));
        c.pc = t;
        Ok(())
    })
}

#[cfg(test)]
pub(crate) mod tests {
    #[allow(unused_imports)]
    use crate::game::be::belibrary::tests::oc1528_hooks;

    use super::*;
    use crate::difftest::check;

    pub(crate) use crate::game::fe::ovstates::tests::oc800_install_fakes;
    pub(crate) use crate::game::main::loadscreens::tests::oc736_install_fakes;

    use crate::difftest::elf_image;

    use crate::difftest::fakes;
    use crate::difftest::fakes::covered;

    use crate::difftest::fakes::machine;

    use crate::difftest::fakes::vtable;
    use crate::difftest::fakes::FAKE;
    use crate::difftest::fakes::LOG_RESULTS;
    use crate::difftest::fill;
    use crate::difftest::put_vec;

    use crate::difftest::Rng;
    use crate::difftest::DATA;
    use crate::difftest::GAME_GP;
    use crate::difftest::RA as TEST_RA;

    pub(crate) use crate::game::camera::camera::mid_left_chase_camera_reset_for_rider;

    pub(crate) use crate::game::fe::feasyncfile::tests::check_all;

    pub(crate) use crate::game::fe::feasyncfile::tests::game_globals;

    pub(crate) use crate::game::fe::feasyncfile::tests::SEEDS_16 as SEEDS_8;

    pub(crate) use crate::game::main::loadscreens_prestart::c_pre_fe_load_screen_render;
    pub(crate) use crate::game::main::loadscreens_prestart::c_pre_game_load_screen_render;
    pub(crate) use crate::game::main::loadscreens_prestart::init_load_screen_render;
    pub(crate) use crate::game::main::loadscreens_prestart::pre_start_screen_render;

    pub(crate) use crate::game::wscript::wscriptman::tests::w;

    use ssx3_ee as ee;

    // ------------------------------------------------------- camera objects

    // ------------------------------------------------------------------
    // Chase cameras.

    /// `gp-0x848` -> a dummy world_2.
    pub(crate) fn world_2(c: &mut Cpu, w: u32) {
        c.bus.write32(GAME_GP.wrapping_sub(0x848), w);
    }

    /// The shared camera-algorithm fixture: `this` at DATA, the rider target at
    /// DATA+0x100, the rider object at DATA+0x200 and the notify object at
    /// DATA+0x300, all slots pointing at the fake. `equal` picks the branch
    /// where the rider's current algorithm id still answers `rider`.
    pub(crate) fn camera_case(c: &mut Cpu, r: &mut Rng, equal: bool, rider: u64) {
        c.g[A0][0] = sx(DATA);
        c.g[A1][0] = rider;
        let vt_target = vtable(c, r, &[0x20]);
        let vt_rider = vtable(c, r, &[0x38]);
        c.bus.write32(DATA + 0x30, DATA + 0x100);
        c.bus.write32(DATA + 0x100, vt_target);
        c.bus.write32(DATA + 0x104, DATA + 0x200);
        c.bus.write32(DATA + 0x200 + 0x6c0, vt_rider);
        c.bus.write32(DATA + 0x10, DATA + 0x300);
        c.bus.write16(DATA + 0x300 + 0x28, 0);
        c.bus.write32(DATA + 0x300 + 0x2c, FAKE);
        c.bus.write32(
            LOG_RESULTS,
            if equal {
                rider as u32
            } else {
                rider as u32 ^ 1
            },
        );
        // ResetForRider's own current-id check answers a different id, so it
        // bails out before touching the rider.
        c.bus.write32(LOG_RESULTS + 4, 0x55);
    }

    macro_rules! camera_test {
        ($name:ident, $generated:path, $hand:path, $salt:expr) => {
            #[test]
            fn $name() {
                check($generated, $hand, 40, &|c, seed| {
                    let mut r = machine(c, seed, $salt, 4);
                    camera_case(c, &mut r, seed % 2 == 0, 3);
                });
            }
        };
    }

    camera_test!(
        mid_left_chase_camera_reset_for_rider_matches,
        ee::s02::f_00168f60__generated,
        mid_left_chase_camera_reset_for_rider,
        0x168f60
    );

    /// `gp-0x854` -> a dummy FE manager and `gp-0x848` -> a dummy world_2, with
    /// the slots the render helpers read pointed at the fake.
    pub(crate) fn fe_render_fixture(c: &mut Cpu, r: &mut Rng) -> u32 {
        let m = DATA + 0x1000;
        let o = DATA + 0x1100;
        c.bus.write32(GAME_GP.wrapping_sub(0x854), m);
        c.bus.write32(m + 0x10d8, o);
        for off in [0x78u32, 0x88, 0xa0, 0xa8, 0xf8] {
            c.bus.write16(o + off, 0);
            c.bus.write32(o + off + 4, FAKE);
        }
        c.bus.write32(m + 0xe84, DATA + 0x1200);
        let w = DATA + 0x1300;
        world_2(c, w);
        c.bus.write32(w + 0xa4, DATA + 0x1400);
        let _ = r;
        o
    }

    macro_rules! render_test {
        ($name:ident, $generated:path, $hand:path, $salt:expr) => {
            #[test]
            fn $name() {
                check($generated, $hand, 40, &|c, seed| {
                    let mut r = machine(c, seed, $salt, 4);
                    fe_render_fixture(c, &mut r);
                    // Active screen only every fourth seed.
                    c.bus
                        .write32(LOG_RESULTS, if seed % 4 == 0 { 0x11 } else { 0 });
                });
            }
        };
    }

    render_test!(
        pre_start_screen_render_matches,
        ee::s06::f_00232488__generated,
        pre_start_screen_render,
        0x232488
    );

    render_test!(
        init_load_screen_render_matches,
        ee::s06::f_00232650__generated,
        init_load_screen_render,
        0x232650
    );

    render_test!(
        c_pre_game_load_screen_render_matches,
        ee::s06::f_00232820__generated,
        c_pre_game_load_screen_render,
        0x232820
    );

    render_test!(
        c_pre_fe_load_screen_render_matches,
        ee::s06::f_002328a8__generated,
        c_pre_fe_load_screen_render,
        0x2328a8
    );

    // ------------------------------------------------------------ debug menu

    // ----------------------------------------------------------- debug menu

    #[test]
    fn spoke_chase_camera_algorithm_get_focus_point_matches() {
        check_all(
            ee::s02::f_00177ef8__generated,
            spoke_chase_camera_algorithm_get_focus_point,
            SEEDS_8,
            &|c, seed| {
                let mut r = machine(c, seed, 0x177e, 4);
                game_globals(c);
                let out = DATA + 0x2000;
                let this = DATA;
                c.g[A0][0] = out as u64;
                c.g[A1][0] = this as u64;
                c.bus.write32(GAME_GP - 0x5e0c, 0.2f32.to_bits());
                c.bus.write32(GAME_GP - 0x5e08, 0.8f32.to_bits());
                let o = DATA + 0x2400;
                c.bus.write32(this + 0x30, o);
                let o2 = DATA + 0x2800;
                c.bus.write32(o + 4, o2);
                let vt1 = vtable(c, &mut r, &[0x28]);
                c.bus.write32(o2 + 0x6c0, vt1);
                let vt2 = vtable(c, &mut r, &[8]);
                c.bus.write32(o, vt2);
            },
        );
    }

    /// The spoke camera (`this`), its target (`+0x30`), the target's rider
    /// (`+4`) and that rider's owner. Fixed addresses and vtable deltas keep
    /// each path's cost (fake calls included) the same over seeds.
    const SPOKE: u32 = DATA + 0x4_0000;

    const SPOKE_TARGET: u32 = SPOKE + 0x400;

    const SPOKE_RIDER: u32 = SPOKE + 0x1000;

    const SPOKE_OWNER: u32 = SPOKE + 0x2000;

    /// `dir`, the vector the handplant virtual returns, and `out`.
    const SPOKE_DIR: u32 = SPOKE + 0x700;

    const SPOKE_HAND: u32 = SPOKE + 0x710;

    const SPOKE_OUT: u32 = SPOKE + 0x720;

    /// Where the target's `+0x20` virtual writes its vector (`sp + 0x10`).
    const SPOKE_FALLBACK: u32 = crate::difftest::SP - 0xb0;

    /// A vector of four-lane length `len`.
    fn spoke_vec(r: &mut Rng, len: f64) -> [f64; 4] {
        let v = [0; 4].map(|_| f32::from_bits(r.f32(1.0)) as f64 + 0.01);
        let n = v.iter().map(|x| x * x).sum::<f64>().sqrt();
        v.map(|x| x * len / n)
    }

    /// Writes `v` at `at` as four f32s.
    fn spoke_put(c: &mut Cpu, at: u32, v: [f64; 4]) {
        put_vec(c, at, v.map(|x| (x as f32).to_bits()));
    }

    /// Real `Rider_GetMainState` and `SpokeChaseCameraAlgorithm_GetFocusPoint`;
    /// the target's and the rider's virtual methods are fakes. The camera's
    /// up vector (0x4ff160) is set; every pool constant is the game's.
    fn spoke_eye_objects(c: &mut Cpu, main_state: u32) {
        let w16 = |c: &mut Cpu, at: u32, v: u16| c.bus.write16(at, v);
        c.bus.write32(SPOKE + 0x30, SPOKE_TARGET);
        let vt = SPOKE + 0x500;
        c.bus.write32(SPOKE_TARGET, vt);
        c.bus.write32(SPOKE_TARGET + 4, SPOKE_RIDER);
        for (i, (slot, delta)) in [(8u32, 0x18u16), (0x20, 0xffc0), (0x50, 0x30)]
            .into_iter()
            .enumerate()
        {
            w16(c, vt + slot, delta);
            c.bus.write32(vt + slot + 4, FAKE + 0x10 * i as u32);
        }
        let vt_rider = SPOKE + 0x600;
        c.bus.write32(SPOKE_RIDER + 0x6c0, vt_rider);
        w16(c, vt_rider + 0x28, 8);
        c.bus.write32(vt_rider + 0x2c, FAKE + 0x30);
        c.bus.write32(SPOKE_RIDER + 0x77c, SPOKE_OWNER);
        c.bus.write32(SPOKE_OWNER + 0xde0, main_state);
        put_vec(c, 0x004f_f160, [0, 1.0f32.to_bits(), 0, 0]);
        for (neg, bits) in [
            (0x5e0c, 0x3e4c_cccc),
            (0x5e08, 0x3f4c_cccd),
            (0x5e04, 0x3c23_d70a),
            (0x5e00, 0x3f75_c28f),
            (0x5dfc, 0x3d23_d710),
            (0x5df8, 0x3ca3_d70a),
        ] {
            c.bus.write32(GAME_GP - neg, bits);
        }
        c.g[A0][0] = SPOKE_OUT as u64;
        c.g[A1][0] = SPOKE as u64;
        c.g[A2][0] = SPOKE_DIR as u64;
    }

    /// Seed bits 0 to 2: handplant (main state 5), a direction shorter than
    /// the 0.01 floor (the `+0x20` fallback), and a blend shorter than 0.02.
    /// Every pool slot this function and its focus point read takes one of
    /// three values.
    fn spoke_eye_setup(c: &mut Cpu, seed: u32) {
        let mut r = machine(c, seed, 0x177fc0, 4);
        let (hand, short, degenerate) = (seed & 1 != 0, seed & 2 != 0, seed & 4 != 0);
        let states = [0, 1, 2, 3, 4, 6];
        let state = if hand {
            5
        } else {
            states[(r.next_u32() % 6) as usize]
        };
        spoke_eye_objects(c, state);
        let pick = |r: &mut Rng, v: [f32; 3]| v[(r.next_u32() % 3) as usize];
        let floor = pick(&mut r, [0.01, 0.005, 0.03]);
        let keep = pick(&mut r, [0.96, 0.9, 0.98]);
        let add = pick(&mut r, [0.04, 0.1, 0.02]);
        for (neg, v) in [
            (0x5e0c, pick(&mut r, [0.2, 0.3, 0.6])),
            (0x5e08, pick(&mut r, [0.8, 0.7, 0.4])),
            (0x5e04, floor),
            (0x5e00, keep),
            (0x5dfc, add),
            (0x5df8, pick(&mut r, [0.02, 0.015, 0.05])),
        ] {
            c.bus.write32(GAME_GP - neg, v.to_bits());
        }
        let up = spoke_vec(&mut r, 1.0);
        spoke_put(c, 0x004f_f160, up);
        // Long directions are 0.5 to 50; short ones under 0.004, below
        // every floor.
        let len = if short {
            0.004 * (0.05 + 0.9 * (r.next_u32() % 1000) as f64 / 1000.0)
        } else {
            0.5 + (r.next_u32() % 1000) as f64 / 20.0
        };
        let d = spoke_vec(&mut r, len);
        let other = spoke_vec(&mut r, 3.0);
        let (at_dir, at_hand) = if hand { (other, d) } else { (d, other) };
        spoke_put(c, SPOKE_DIR, at_dir);
        spoke_put(c, SPOKE_HAND, at_hand);
        if hand {
            c.bus.write32(LOG_RESULTS, SPOKE_HAND);
        }
        let fallback = spoke_vec(&mut r, if degenerate { 0.003 } else { 1.5 });
        spoke_put(c, SPOKE_FALLBACK, fallback);
        // A blend shorter than every 0.02 variant: the heading cancels the
        // normalized direction (or both are tiny); otherwise a unit heading.
        let heading = if !degenerate {
            spoke_vec(&mut r, 1.0)
        } else if short {
            spoke_vec(&mut r, 0.003)
        } else {
            let (k, b) = (keep as f64, add as f64);
            let noise = spoke_vec(&mut r, 0.002);
            [0, 1, 2, 3].map(|i| -b / k * d[i] / len + noise[i])
        };
        spoke_put(c, SPOKE + 0x390, heading);
    }

    /// Three distance branches crossed with state 5 / other, retaining real
    /// GatherRiderState, GetMainState, ComputeDesiredEye and GetFocusPoint.
    /// Only the target and rider virtual methods use the logging fakes.
    fn spoke_update_setup(c: &mut Cpu, seed: u32) {
        let mut r = machine(c, seed, 0x178208, 10);
        elf_image(c);
        c.bus.write32(crate::tick::APPMAN_PTR, 0);
        spoke_eye_objects(c, if seed % 2 == 0 { 0 } else { 5 });
        c.g[A0][0] = SPOKE as u64;
        c.pc = 0x0017_8208;
        let vt = SPOKE + 0x500;
        for (i, slot) in [0x18u32, 0xa0, 0x88, 0x90].into_iter().enumerate() {
            c.bus.write16(vt + slot, i as u16 * 0x10);
            c.bus.write32(vt + slot + 4, FAKE + 0x40 + i as u32 * 0x10);
        }
        c.bus.write32(LOG_RESULTS + 4, 4);
        c.bus.write32(LOG_RESULTS + 5 * 4, SPOKE_HAND);
        c.bus.write32(
            fakes::LOG_UNWIND_AT,
            if seed < 6 || seed % 3 != 0 {
                u32::MAX
            } else {
                (seed / 3) % 10
            },
        );
        for neg in (0x5dc8..=0x5e0c).step_by(4).chain([0x6af8, 0x6afc]) {
            let at = GAME_GP - neg;
            let v = f32::from_bits(c.bus.read32(at));
            let scale = [0.8f32, 1.0, 1.2][(r.next_u32() % 3) as usize];
            c.bus.write32(at, (v * scale).to_bits());
        }
        let vector = |x: f32, y: f32, z: f32| [x.to_bits(), y.to_bits(), z.to_bits(), 0];
        let velocity = vector(60.0, 0.0, 0.0);
        put_vec(c, crate::difftest::SP - 0x200, velocity);
        put_vec(c, SPOKE + 0x1b0, velocity);
        put_vec(c, SPOKE + 0x100, velocity);
        put_vec(c, SPOKE_HAND, velocity);
        put_vec(c, SPOKE + 0x390, vector(1.0, 0.0, 0.0));
        put_vec(c, SPOKE + 0x20, [0; 4]);
        let distance = [100.0, 500.0, 2000.0][(seed / 2 % 3) as usize];
        put_vec(c, SPOKE + 0x40, vector(distance, 0.0, 0.0));
        put_vec(c, 0x004f_f160, vector(0.0, 0.0, 1.0));
        put_vec(c, 0x004f_f120, vector(0.0, 0.0, 1.0));
    }

    /// Stable virtual outputs for the rate test; the real gather, main-state,
    /// desired-eye and focus-point callees execute without replacing any slot.
    fn spoke_rate_target(c: &mut Cpu, target: u32) {
        let out = c.g[A0][0] as u32;
        match target {
            FAKE => put_vec(c, out, [0; 4]),
            x if x == FAKE + 0x10 || x == FAKE + 0x40 => {
                put_vec(c, out, [60.0f32.to_bits(), 0, 0, 0]);
            }
            x if x == FAKE + 0x20 => c.g[V0][0] = SPOKE_HAND as u64,
            x if x == FAKE + 0x30 => c.g[V0][0] = SPOKE_OUT as u64,
            x if x == FAKE + 0x50 => c.g[V0][0] = 4,
            x if x == FAKE + 0x60 || x == FAKE + 0x70 => c.f[0] = 0,
            _ => panic!("unexpected spoke target {target:#x}"),
        }
        c.pc = c.g[RA][0] as u32;
    }

    #[test]
    fn spoke_chase_camera_eye_follows_the_rate() {
        for state in [0u32, 5] {
            // The distance-dependent coefficient is recomputed each tick.
            // Crossing the ramp remains approximate (1 unit); a start in the
            // ramp is closer (0.3); beyond the far limit every rate snaps.
            for (start, tolerance) in [(-80.0f32, 1.0f32), (-200.0, 0.3), (-2000.0, 0.001)] {
                let sample = |hz: u32| {
                    let mut c = crate::difftest::fresh();
                    spoke_update_setup(&mut c, u32::from(state == 5));
                    elf_image(&mut c);
                    crate::tick::set_for_test(&mut c, hz);
                    for (at, bits) in crate::tick::per_tick_values(hz) {
                        c.bus.write32(at, bits);
                    }
                    c.hooks.miss = spoke_rate_target;
                    put_vec(&mut c, SPOKE_OUT, [0; 4]);
                    put_vec(&mut c, SPOKE + 0x20, [0, 0, 37.0f32.to_bits(), 0]);
                    put_vec(
                        &mut c,
                        SPOKE + 0x40,
                        [start.to_bits(), 0, 30.0f32.to_bits(), 0],
                    );
                    let mut out = Vec::new();
                    for n in 1..=hz {
                        c.g[A0][0] = SPOKE as u64;
                        c.g[RA][0] = crate::difftest::RA as u64;
                        c.g[ssx3_ee_rt::cpu::reg::SP][0] = crate::difftest::SP as u64;
                        spoke_chase_camera_algorithm_update(&mut c);
                        assert_eq!(c.pc, crate::difftest::RA);
                        assert_eq!(c.g[ssx3_ee_rt::cpu::reg::SP][0], crate::difftest::SP as u64);
                        assert_eq!(c.bus.read32(SPOKE_OWNER + 0xde0), state);
                        let heading = f32::from_bits(c.bus.read32(SPOKE + 0x390));
                        assert!((heading - 1.0).abs() < 0.00001);
                        if n % (hz / 4) == 0 {
                            let eye: [f32; 3] = std::array::from_fn(|i| {
                                f32::from_bits(c.bus.read32(SPOKE + 0x40 + i as u32 * 4))
                            });
                            out.push(eye);
                        }
                    }
                    out
                };
                let stock = sample(60);
                for hz in [120, 240] {
                    let actual = sample(hz);
                    for (n, (a, b)) in actual.iter().zip(&stock).enumerate() {
                        for axis in 0..3 {
                            assert!((a[axis] - b[axis]).abs() < tolerance,
                                "state {state}, start {start}, {hz} Hz checkpoint {n}: {a:?} vs {b:?}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn spoke_chase_camera_algorithm_update_matches() {
        covered(
            ee::s02::f_00178208__generated,
            spoke_chase_camera_algorithm_update,
            240,
            &spoke_update_setup,
        );
        // Exact thresholds and their adjacent representable distances, crossed
        // with ordinary/state-5 behavior. The far threshold is the loaded,
        // seed-varied pool value, not an assumed stock constant.
        crate::difftest::check(
            ee::s02::f_00178208__generated,
            spoke_chase_camera_algorithm_update,
            12,
            &|c, seed| {
                spoke_update_setup(c, seed);
                c.bus.write32(fakes::LOG_UNWIND_AT, u32::MAX);
                let boundary = if seed / 6 == 0 {
                    150.0f32.to_bits()
                } else {
                    c.bus.read32(GAME_GP - 0x5dd0)
                };
                let distance = match seed / 2 % 3 {
                    0 => boundary - 1,
                    1 => boundary,
                    _ => boundary + 1,
                };
                put_vec(c, SPOKE + 0x40, [distance, 0, 0, 0]);
            },
        );
        // Three distance branches crossed with normal/handplant state. Some
        // paths share a cost because ComputeDesiredEye also branches.
        crate::difftest::require_paths(
            ee::s02::f_00178208__generated,
            240,
            &[629, 639, 637, 650],
            &spoke_update_setup,
        );
        for seed in 0..6 {
            let mut c = crate::difftest::fresh();
            spoke_update_setup(&mut c, seed);
            let distance = f32::from_bits(c.bus.read32(SPOKE + 0x40));
            let far = f32::from_bits(c.bus.read32(GAME_GP - 0x5dd0));
            let branch = if distance < 150.0 {
                0
            } else if distance <= far {
                1
            } else {
                2
            };
            assert_eq!(branch, seed / 2, "seed {seed}");
            assert_eq!(
                c.bus.read32(SPOKE_OWNER + 0xde0),
                if seed % 2 == 0 { 0 } else { 5 }
            );
            crate::difftest::run_generated(&mut c, ee::s02::f_00178208__generated);
            assert_eq!(c.pc, TEST_RA);
            let calls = c.bus.read32(fakes::LOG_COUNT);
            assert_eq!(calls, 9 + seed % 2, "seed {seed}");
            let hand =
                (0..calls).any(|n| c.bus.read32(fakes::LOG_START + 0x220 * n) == FAKE + 0x20);
            assert_eq!(hand, seed % 2 != 0, "seed {seed}");
        }
    }

    #[test]
    fn spoke_chase_camera_algorithm_compute_desired_eye_matches() {
        covered(
            ee::s02::f_00177fc0__generated,
            spoke_chase_camera_algorithm_compute_desired_eye,
            192,
            &spoke_eye_setup,
        );
        // Seeds 0 to 7 take the eight branch combinations without an unwind;
        // seeds 0 and 4, which differ only in the blend floor, share a cost.
        const PATHS: &[u64] = &[186, 208, 200, 218, 207, 196, 209];
        crate::difftest::require_paths(
            ee::s02::f_00177fc0__generated,
            192,
            PATHS,
            &spoke_eye_setup,
        );
        // So the branches are also read from the generated body's outputs: the
        // fakes called (the target's +0x50 and +0x20 virtuals) and whether the
        // heading is the direction itself (the frame's `sp + 0`).
        let mut seen = [false; 8];
        for seed in 0..192 {
            let mut c = crate::difftest::fresh();
            spoke_eye_setup(&mut c, seed);
            crate::difftest::run_generated(&mut c, ee::s02::f_00177fc0__generated);
            if c.pc != TEST_RA {
                continue;
            }
            let calls = c.bus.read32(fakes::LOG_COUNT);
            let called = |c: &mut Cpu, f: u32| {
                (0..calls).any(|n| c.bus.read32(fakes::LOG_START + 0x220 * n) == f)
            };
            let hand = called(&mut c, FAKE + 0x20);
            let short = called(&mut c, FAKE + 0x10);
            let dir = c.bus.read128(crate::difftest::SP - 0xc0);
            let degenerate = c.bus.read128(SPOKE + 0x390) == dir;
            let taken = hand as usize | (short as usize) << 1 | (degenerate as usize) << 2;
            assert_eq!(taken, (seed & 7) as usize, "seed {seed}");
            seen[taken] = true;
        }
        assert!(seen.iter().all(|&s| s), "{seen:?}");
    }

    /// The heading turns toward the direction the same way per game time at
    /// any rate. The per-update normalize makes it approximate: within 0.5
    /// degrees over the first second from 10, 45 and 90 degrees off.
    #[test]
    fn spoke_chase_camera_heading_follows_the_rate() {
        const KEEP: u32 = 0x0049_d2f0;
        const ADD: u32 = 0x0049_d2f4;
        /// The executable's shares: 0.96 kept, 0.04 added.
        const KEEP_STOCK: u32 = 0x3f75_c28f;
        const ADD_STOCK: u32 = 0x3d23_d710;
        for start in [10.0f64, 45.0, 90.0] {
            let angles = [60u32, 120, 240].map(|hz| {
                // An entry the rewrite leaves alone keeps its executable bits.
                let add = crate::tick::per_tick_values(hz)
                    .into_iter()
                    .find(|e| e.0 == ADD)
                    .map_or(ADD_STOCK, |e| e.1);
                let mut c = crate::difftest::fresh();
                let _ = machine(&mut c, 0, 0x177fc0, 0);
                spoke_eye_objects(&mut c, 0);
                c.bus
                    .write32(KEEP, crate::tick::per_tick_at(hz, KEEP, KEEP_STOCK));
                c.bus.write32(ADD, add);
                put_vec(&mut c, SPOKE_DIR, [1.0f32.to_bits(), 0, 0, 0]);
                let (s, co) = start.to_radians().sin_cos();
                put_vec(
                    &mut c,
                    SPOKE + 0x390,
                    [(co as f32).to_bits(), (s as f32).to_bits(), 0, 0],
                );
                let mut out = Vec::new();
                for n in 1..=hz {
                    c.g[A0][0] = SPOKE_OUT as u64;
                    c.g[A1][0] = SPOKE as u64;
                    c.g[A2][0] = SPOKE_DIR as u64;
                    spoke_chase_camera_algorithm_compute_desired_eye(&mut c);
                    assert_eq!(c.pc, TEST_RA);
                    if n % (hz / 4) == 0 {
                        let x = f32::from_bits(c.bus.read32(SPOKE + 0x390)) as f64;
                        let y = f32::from_bits(c.bus.read32(SPOKE + 0x394)) as f64;
                        out.push(y.atan2(x).to_degrees());
                    }
                }
                out
            });
            for (hz, got) in [(120, &angles[1]), (240, &angles[2])] {
                for (i, (a, b)) in got.iter().zip(&angles[0]).enumerate() {
                    assert!(
                        (a - b).abs() < 0.5,
                        "from {start} deg, {hz} Hz at {} s: {a} vs {b} at 60",
                        0.25 * (i + 1) as f64
                    );
                }
            }
        }
        // At 60 both entries keep the executable's bits.
        let at60 = crate::tick::per_tick_values(60);
        assert!(at60.contains(&(KEEP, KEEP_STOCK)), "keep share");
        assert!(at60.contains(&(ADD, ADD_STOCK)), "added share");
    }

    /// The `BELibrary` singleton (`gp - 0x1f04`) and the world (`gp - 0x848`).
    pub(crate) fn globals_3(c: &mut Cpu) {
        let be = DATA + 0x3_0000;
        let world = DATA + 0x8_0000;
        w(c, GAME_GP.wrapping_sub(0x1f04), be);
        w(c, GAME_GP.wrapping_sub(0x848), world);
        let game = world + 0x1000;
        w(c, world + 0x84, game);
        let race = world + 0x2000;
        w(c, game + 0xc, race);
        w(c, race + 0x7c, 0);
    }

    /// The engine's size-class pool_4 allocator behind `gp + 0xdd8`.
    pub(crate) fn pool_4(c: &mut Cpu) {
        const POOLS: [(u32, u32); 7] = [
            (0x2a70, 0x800),
            (0x2a60, 0x2000),
            (0x2a6c, 0x32000),
            (0x2a7c, 0x25800),
            (0x2a84, 0x25800),
            (0x2a78, 0x20000),
            (0x2a68, 0x20000),
        ];
        w(c, GAME_GP.wrapping_add(0xdd8), 1);
        let nodes = DATA + 0x28_000;
        for (i, (slot, head)) in POOLS.into_iter().enumerate() {
            let pool_4 = DATA + 0x20_000 + 0x100 * i as u32;
            let base_6 = nodes + 0x400 * i as u32;
            for n in 0..8u32 {
                let node = base_6 + 0x40 * n;
                w(c, node, if n == 7 { 0 } else { node + 0x40 });
            }
            w(c, pool_4 + head, base_6);
            w(c, GAME_GP + slot, pool_4);
        }
    }

    /// Scrambled state, the fake call hooks, `gp`, the globals_3 and the pools.
    pub(crate) fn base_6(c: &mut Cpu, seed: u32, salt: u64, calls: u32) -> Rng {
        let r = machine(c, seed, salt, calls);
        globals_3(c);
        pool_4(c);
        r
    }

    // --- ChaseCameraAlgorithm_GatherRiderState ----------------------------

    use ssx3_ee_rt::Cpu;

    // ----------------------------------------------------------------------
    // CameraTrigger_ReadSphereTriggerData

    use std::ptr::addr_of_mut;
    use std::sync::atomic::AtomicUsize;

    use crate::difftest::SP;

    /// The object the tests point `a0` at, clear of the random vtables
    /// `vtable` draws from (`DATA..DATA+0xfffff`).
    pub(crate) const OBJ_2: u32 = DATA + 0x20_0000;

    /// Zero the first `words` words of the test object.
    pub(crate) fn zero_object(c: &mut Cpu, words: u32) {
        for i in 0..words {
            c.bus.write32(OBJ_2 + 4 * i, 0);
        }
    }

    /// The reset fixture: `a1` is the rider. The first fake call (the rider's
    /// pose query, `call 0`) returns the rider on even seeds (the equal
    /// branch) and something else on odd ones.
    pub(crate) fn reset_fixture(c: &mut Cpu, seed: u32) {
        zero_object(c, 0x40);
        let rider = OBJ_2 + 0x400;
        c.g[A0][0] = OBJ_2 as u64;
        c.g[A1][0] = rider as u64;
        let forced = if seed % 2 == 0 { rider } else { rider + 0x10 };
        c.bus.write32(crate::difftest::fakes::LOG_RESULTS, forced);
    }

    #[test]
    fn spoke_chase_camera_algorithm_reset_for_rider_matches() {
        check(
            ee::s02::f_001783e0__generated,
            spoke_chase_camera_algorithm_reset_for_rider,
            100,
            &|c, seed| {
                let _ = machine(c, seed, 0x1783e0, 3);
                reset_fixture(c, seed);
            },
        );
    }

    /// The gate word the fakes below check in the machine's RAM.
    pub(crate) const OC504_CTRL: u32 = DATA + 0x20_0000;

    pub(crate) const OC504_MAGIC: u32 = 0x0504_0504;

    pub(crate) static OC504_PREV_CHASE_CTOR: AtomicUsize = AtomicUsize::new(0);

    pub(crate) static OC504_PREV_CHASE_DTOR: AtomicUsize = AtomicUsize::new(0);

    pub(crate) static OC504_PREV_CHASE_GATHER: AtomicUsize = AtomicUsize::new(0);

    /// The base chase constructor, gated: with the gate on it only returns.
    pub(crate) fn oc504_fake_chase_ctor(c: &mut Cpu) {
        if c.bus.read32(OC504_CTRL) != OC504_MAGIC {
            return fakes::fall_back(c, &OC504_PREV_CHASE_CTOR, ee::s01::f_00162318__generated);
        }
        c.pc = c.g[RA][0] as u32;
    }

    /// The base chase destructor, gated: with the gate on it only returns.
    pub(crate) fn oc504_fake_chase_dtor(c: &mut Cpu) {
        if c.bus.read32(OC504_CTRL) != OC504_MAGIC {
            return fakes::fall_back(c, &OC504_PREV_CHASE_DTOR, ee::s01::f_00162458__generated);
        }
        c.pc = c.g[RA][0] as u32;
    }

    /// `ChaseCameraAlgorithm_GatherRiderState`, gated: with the gate on it only returns.
    pub(crate) fn oc504_fake_gather(c: &mut Cpu) {
        if c.bus.read32(OC504_CTRL) != OC504_MAGIC {
            return fakes::fall_back(c, &OC504_PREV_CHASE_GATHER, ee::s01::f_00162568__generated);
        }
        c.pc = c.g[RA][0] as u32;
    }

    pub(crate) fn oc504_install_fakes() {
        fakes::hook(
            addr_of_mut!(ee::s01::OVERRIDE_00162318),
            oc504_fake_chase_ctor,
            &OC504_PREV_CHASE_CTOR,
        );
        fakes::hook(
            addr_of_mut!(ee::s01::OVERRIDE_00162458),
            oc504_fake_chase_dtor,
            &OC504_PREV_CHASE_DTOR,
        );
        fakes::hook(
            addr_of_mut!(ee::s01::OVERRIDE_00162568),
            oc504_fake_gather,
            &OC504_PREV_CHASE_GATHER,
        );
    }

    /// A chase object at `this`: Point1 and Point2 random, the target object
    /// at +0x30 with a vtable whose slots (+0x18, +0x20, +0x8) call FAKE.
    pub(crate) fn chase_setup(c: &mut Cpu, r: &mut Rng, this: u32, obj: u32, vt: u32) {
        put_vec(
            c,
            this + 0x390,
            [r.f32(900.0), r.f32(900.0), r.f32(900.0), 0x3f80_0000],
        );
        put_vec(
            c,
            this + 0x3a0,
            [r.f32(900.0), r.f32(900.0), r.f32(900.0), 0x3f80_0000],
        );
        c.bus.write32(this + 0x30, obj);
        c.bus.write32(obj, vt);
        for off in [0x8u32, 0x18, 0x20] {
            let delta = (r.next_u32() as i16 as i32 & !3) as u32;
            c.bus.write16(vt + off, delta as u16);
            c.bus.write32(vt + off + 4, FAKE);
        }
    }

    #[test]
    fn superpipe_compute_desired_eye_matches() {
        fakes::covered(
            ee::s02::f_001785f0__generated,
            superpipe_chase_camera_compute_desired_eye,
            200,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x504_1, 1);
                c.pc = 0x0017_85f0;
                c.bus
                    .write32(GAME_GP.wrapping_sub(0x5dac), 1500.0f32.to_bits());
                c.g[A0][0] = (DATA + 0x1000) as u64;
                c.g[A1][0] = (DATA + 0x2000) as u64;
                chase_setup(c, &mut r, DATA + 0x2000, DATA + 0x3000, DATA + 0x4000);
            },
        );
    }

    #[test]
    fn superpipe_compute_look_at_matches() {
        fakes::covered(
            ee::s02::f_00178758__generated,
            superpipe_chase_camera_compute_look_at,
            200,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x504_2, 1);
                c.pc = 0x0017_8758;
                c.g[A0][0] = (DATA + 0x1000) as u64;
                c.g[A1][0] = (DATA + 0x2000) as u64;
                chase_setup(c, &mut r, DATA + 0x2000, DATA + 0x3000, DATA + 0x4000);
            },
        );
    }

    #[test]
    fn superpipe_chase_camera_update_matches() {
        oc504_install_fakes();
        check(
            ee::s02::f_001787e0__generated,
            superpipe_chase_camera_update,
            300,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x504_3, 3);
                c.bus.write32(OC504_CTRL, OC504_MAGIC);
                c.pc = 0x0017_87e0;
                c.g[A0][0] = (DATA + 0x2000) as u64;
                for off in [
                    0x5da8u32, 0x5da4, 0x5da0, 0x5d9c, 0x5d98, 0x5d94, 0x5d90, 0x5d8c, 0x5d88,
                ] {
                    c.bus.write32(GAME_GP.wrapping_sub(off), r.f32(2000.0));
                }
                c.bus
                    .write32(GAME_GP.wrapping_sub(0x5dac), 1500.0f32.to_bits());
                chase_setup(c, &mut r, DATA + 0x2000, DATA + 0x3000, DATA + 0x4000);
            },
        );
    }

    #[test]
    fn post_race_1_chase_camera_ctor_matches() {
        oc504_install_fakes();
        check(
            ee::s02::f_001789e8__generated,
            post_race_1_chase_camera_ctor,
            300,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x504_4, 2);
                c.bus.write32(OC504_CTRL, OC504_MAGIC);
                c.pc = 0x0017_89e8;
                c.g[A0][0] = (DATA + 0x1000) as u64;
                c.g[A1][0] = (DATA + 0x2000) as u64;
                let this = DATA + 0x1000;
                put_vec(
                    c,
                    this + 0x390,
                    [r.f32(4.0), r.f32(4.0), r.f32(4.0), 0x3f80_0000],
                );
                // The temporary the first call's result lands in (the fake leaves it alone).
                // (The frame is 0x80 below SP, so this is its +0x10 slot.)
                put_vec(c, SP - 0x70, [r.f32(4.0), r.f32(4.0), r.f32(4.0), 0]);
                // Rider object at A1 with the vtable slots +0x18 and +0x20.
                let vt = DATA + 0x4000;
                c.bus.write32(DATA + 0x2000, vt);
                for off in [0x18u32, 0x20] {
                    let delta = (r.next_u32() as i16 as i32 & !3) as u32;
                    c.bus.write16(vt + off, delta as u16);
                    c.bus.write32(vt + off + 4, FAKE);
                }
            },
        );
    }

    pub(crate) use crate::game::main::loadscreens::tests::oc736_fixture;

    pub(crate) use crate::game::main::loadscreens::tests::oc736_world_scan;

    pub(crate) use crate::game::main::loadscreens::tests::FX_SELF;

    /// `DebugMenu_InitWorldList`: failing and passing file checks, records
    /// accepted by 50 % of the junk `ok` words, selectable and not.
    #[test]
    fn debug_menu_init_world_list_matches() {
        oc736_install_fakes();
        fakes::covered(
            ee::s02::f_0017a638__generated,
            debug_menu_init_world_list,
            250,
            &|c, seed| {
                let mut r = oc736_fixture(c, seed, 0x0017_a638, 120);
                oc736_world_scan(c, seed);
                fill(c, &mut r, FX_SELF, 0x40);
                c.g[A0][0] = sx(FX_SELF);
                c.pc = 0x0017_a638;
            },
        );
    }

    use crate::game::main::loadscreens::tests::oc736_force_zero;

    // Fixture objects (clear of the fakes' log at DATA+0x100000, of the oc736
    // fixture objects at DATA+0x200000.. and of the pointers the fakes return).
    pub(crate) const OC800_CTRL: u32 = DATA + 0x20_0100;

    pub(crate) const OC800_MAGIC: u32 = 0x4f43_3830;

    /// Per-callee call sequence: `{mask, counter}` at `OC800_SEQ + 8 * slot`.
    pub(crate) const OC800_SEQ: u32 = DATA + 0x20_1000;

    pub(crate) const OC800_SELF: u32 = DATA + 0x2a_0000;

    pub(crate) const OC800_NAMES: u32 = DATA + 0x2e_0000;

    /// The mask word of callee `addr`: call n returns its fake result when bit
    /// `n % 32` is set and 0 when it is clear (0 = no mask).
    pub(crate) fn oc800_mask(c: &mut Cpu, addr: u32, mask: u32) {
        c.bus.write32(OC800_SEQ + ((addr >> 2) & 0x3ff) * 8, mask);
    }

    /// Scrambled machine with the oc736 fakes (gate `FX_CTRL`) and the oc800
    /// fakes (gate `OC800_CTRL`) on: the callees of the ported menu handlers
    /// are fake calls that log their registers.
    pub(crate) fn oc800_machine(c: &mut Cpu, seed: u32, salt: u64, calls: u32) -> Rng {
        oc736_install_fakes();
        oc800_install_fakes();
        let r = oc736_fixture(c, seed, salt, calls);
        c.bus.write32(OC800_CTRL, OC800_MAGIC);
        r
    }

    /// `DebugMenu_CheckWorldFiles`: names already in the location table or
    /// not (the `strcasecmp` fake answers by a per-seed bit mask: all equal,
    /// all different, mixed), `n` of 0 to 3 names with random `bFound`
    /// flags, and `isValidMap` answering 0 or a pointer.
    #[test]
    fn debug_menu_check_world_files_matches() {
        check(
            ee::s02::f_0017a978__generated,
            debug_menu_check_world_files,
            300,
            &|c, seed| {
                let mut r = oc800_machine(c, seed, 0x0017_a978, 24);
                let mask = match seed % 4 {
                    0 => 0x8000_0000,
                    1 => 0xffff_ffff,
                    _ => r.next_u32() | 0x8000_0000,
                };
                oc800_mask(c, 0x0041_aa88, mask);
                if seed % 3 == 0 {
                    oc736_force_zero(c, 0x003a_6948);
                }
                c.bus.write32(OC800_SELF, (seed / 4) % 4);
                let n = (seed / 16) % 4;
                for i in 0..4u32 {
                    c.bus.write32(OC800_NAMES + 8 * i, r.next_u32());
                    c.bus.write32(OC800_NAMES + 8 * i + 4, r.next_u32() & 1);
                }
                c.g[A0][0] = sx(OC800_SELF);
                c.g[A1][0] = sx(n);
                c.g[A2][0] = sx(OC800_NAMES);
                c.pc = 0x0017_a978;
            },
        );
    }

    pub(crate) use crate::game::be::belibrary::tests::OC1528_BASE;
    pub(crate) use crate::game::be::belibrary::tests::OC1528_BUF;
    pub(crate) use crate::game::be::belibrary::tests::OC1528_CTRL;
    pub(crate) use crate::game::be::belibrary::tests::OC1528_MAGIC;
    pub(crate) use crate::game::be::belibrary::tests::OC1528_SIZE;
    pub(crate) use crate::game::be::belibrary::tests::OC1528_ZERO;

    /// `fakes::machine` plus the gated fakes, the gate word and the result mask.
    pub(crate) fn oc1528_machine(c: &mut Cpu, seed: u32, salt: u64, calls: u32) -> Rng {
        let mut r = fakes::machine(c, seed, salt, calls);
        oc1528_hooks();
        c.bus.write32(OC1528_CTRL, OC1528_MAGIC);
        c.bus.write32(OC1528_ZERO, r.next_u32());
        r
    }

    // ---- DebugMenu_ParseWorldListFile ------------------------------------

    /// Characters of the world list: file-name characters, quotes, separators
    /// and white space (no other character: such a byte makes the scanner
    /// spin forever in the original).
    pub(crate) const OC1528_WORLD_CHARS: &[u8] = b"abcXYZ019_-./ \t\r\n\"'\\:";

    /// `DebugMenu_ParseWorldListFile`: the file loader, the string
    /// constructor/destructor, `strcpy`, `AddWorldIfMissing` and the free are
    /// gated fakes; the text is random over the scanner's character classes.
    #[test]
    fn debug_menu_parse_world_list_file_matches() {
        fakes::check_reaching(
            ee::s02::f_0017a378__generated,
            debug_menu_parse_world_list_file,
            300,
            &[0x0017_a5b0, 0x0017_a604, 0x0017_a614],
            &|c, seed| {
                let mut r = oc1528_machine(c, seed, 0x17a378, 16);
                let obj = OC1528_BASE;
                let text = OC1528_BASE + 0x4000;
                let len = if seed % 13 == 0 {
                    0
                } else {
                    1 + r.next_u32() % 80
                };
                for i in 0..len {
                    let ch = OC1528_WORLD_CHARS[r.next_u32() as usize % OC1528_WORLD_CHARS.len()];
                    c.bus.write8(text + i, ch);
                }
                c.bus.write32(OC1528_SIZE, len);
                c.bus
                    .write32(OC1528_BUF, if seed % 11 == 0 { 0 } else { text });
                c.bus.write32(obj, seed % 4);
                c.pc = 0x0017_a378;
                c.g[A0][0] = sx(obj);
                c.g[A1][0] = sx(OC1528_BASE + 0x800);
            },
        );
    }
}
