//! `src/camera/camera.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::abi;
use crate::abi::r32;
use crate::call::call_ptr;
use crate::call::guest;
use crate::call::sp;
use crate::call::Callee;
use crate::call::Flow;
use crate::call::Frame;
use crate::events::deliver_event_here;
use crate::events::event_due;
pub(crate) use crate::game::camera::trigger::cameratriggerfactory::chase_reset_for_rider;
pub(crate) use crate::game::camera::trigger::cameratriggerfactory::BackHeight;
pub(crate) use crate::game::fe::feasyncfile::sw_7 as sw_2;
pub(crate) use crate::game::fe::ovstatepause::p;
pub(crate) use crate::game::render::lightman::gp_2 as gp;
pub(crate) use crate::game::ui::uivector::r;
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
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Callees and fixed addresses.

pub(crate) mod callee {
    use super::ee;
    use super::Callee;

    /// `cPS2MemCard_SetState` (0x2c48c0): the card state machine.
    pub const MEMCARD_SET_STATE: Callee = Callee {
        addr: 0x002c_48c0,
        f: ee::s08::f_002c48c0,
    };

    /// `cTransitionMan_Start` (0x2e4370).
    pub const TRANSITION_MAN_START: Callee = Callee {
        addr: 0x002e_4370,
        f: ee::s09::f_002e4370,
    };

    /// `SphereTree_ResetTransform` (0x32c540).
    pub const SPHERE_TREE_RESET_TRANSFORM: Callee = Callee {
        addr: 0x0032_c540,
        f: ee::s10::f_0032c540,
    };

    /// `ChaseCameraAlgorithm_ctor` (0x162318).
    pub const CHASE_CAMERA_ALGORITHM_CTOR: Callee = Callee {
        addr: 0x0016_2318,
        f: ee::s01::f_00162318,
    };

    /// `CameraTriggerMan_FreeTriggers` (0x16bf40).
    pub const CAMERA_TRIGGER_FREE_TRIGGERS: Callee = Callee {
        addr: 0x0016_bf40,
        f: ee::s02::f_0016bf40,
    };

    /// `UITextureSet_Find` (0x398380).
    pub const UI_TEXTURE_SET_FIND: Callee = Callee {
        addr: 0x0039_8380,
        f: ee::s13::f_00398380,
    };

    /// `UIState_ctor` (0x39e2a0).
    pub const UI_STATE_CTOR: Callee = Callee {
        addr: 0x0039_e2a0,
        f: ee::s13::f_0039e2a0,
    };

    /// `BENewPlayerInt_GetSlot` (0x147798; dispatches through its override slot).
    pub const BENEWPLAYER_GET_SLOT: Callee = Callee {
        addr: 0x0014_7798,
        f: ee::s01::f_00147798,
    };

    /// `BELibrary_ResetPlayerProfile` (0x149a88).
    pub const BE_LIBRARY_RESET_PROFILE: Callee = Callee {
        addr: 0x0014_9a88,
        f: ee::s01::f_00149a88,
    };

    /// `BEBAGTInt_ResetProfile` (0x14fc40).
    pub const BEBAGT_RESET_PROFILE: Callee = Callee {
        addr: 0x0014_fc40,
        f: ee::s01::f_0014fc40,
    };

    /// `BEOptionInt_GetMaxHandicap` (0x14f870).
    pub const BE_OPTION_GET_MAX_HANDICAP: Callee = Callee {
        addr: 0x0014_f870,
        f: ee::s01::f_0014f870,
    };

    /// `cFEStateProfileLoad_RefreshProfileList` (0x18f2b8).
    pub const FE_REFRESH_PROFILE_LIST: Callee = Callee {
        addr: 0x0018_f2b8,
        f: ee::s02::f_0018f2b8,
    };

    /// `cFEStateProfileLoad_RefreshSlots` (0x18f9d8).
    pub const FE_REFRESH_SLOTS: Callee = Callee {
        addr: 0x0018_f9d8,
        f: ee::s02::f_0018f9d8,
    };
}

/// `gp`-relative globals used here.
pub(crate) mod g {}

// ---------------------------------------------------------------------------
// The chase-camera state (`ChaseCameraAlgorithm`, a0) and its info block (a1).

pub(crate) mod st {

    /// `vec4` swing position offset.
    pub const POS: u32 = 0x20;

    /// `vec4` swing direction (velocity) offset.
    pub const VEL: u32 = 0x40;

    /// The rider/model object (its first word is the vtable).
    pub const RIG: u32 = 0x30;

    /// Swing phase accumulator (radians).
    pub const PHASE: u32 = 0x22c;

    /// Swing frequency (phase advanced per second).
    pub const FREQ: u32 = 0x230;

    /// Swing amplitude (0 = no swing, 1 = full).
    pub const AMPLITUDE: u32 = 0x234;

    /// Swing gain, stored for the animation blend.
    pub const GAIN: u32 = 0x238;

    /// Time spent in the current swing (seconds).
    pub const TIME: u32 = 0x23c;

    /// Time at which the swing reached full amplitude.
    pub const IN_TIME: u32 = 0x240;

    /// Time at which the swing starts to decay.
    pub const OUT_TIME: u32 = 0x244;

    /// Non-zero while the camera is airborne (decides the air-swing path).
    pub const AIRBORNE: u32 = 0x2d0;

    /// Non-zero while the air swing is being applied.
    pub const SWINGING: u32 = 0x2d8;

    /// Cubic-spline state object used to shape the swing.
    pub const SPLINE: u32 = 0x334;

    /// `vec4` swing axis (unit).
    pub const AXIS: u32 = 0x110;

    /// `vec4` scaled axis copy.
    pub const AXIS_SCALED: u32 = 0x120;

    /// `vec3` scale (x, y, z).
    pub const SCALE: u32 = 0x130;

    /// `vec4` basis vector A.
    pub const BASIS_A: u32 = 0x140;

    /// `vec4` basis vector B.
    pub const BASIS_B: u32 = 0x150;

    /// `vec4` basis vector C.
    pub const BASIS_C: u32 = 0x160;

    /// `vec4` previous frame's `POS - VEL`.
    pub const PREV_DELTA: u32 = 0x170;

    /// `vec4` previous frame's `POS - POS0`.
    pub const PREV_MOVE: u32 = 0x180;
}

/// Cross-shard direct calls the generator emitted as `call_indirect`.
pub(crate) mod addr {}

// ---------------------------------------------------------------------------
// Camera algorithms and triggers.

// ---------------------------------------------------------------------------
// ChaseCameraAlgorithm_SmoothPitch (0x1662a0).
//
// (The VU0 pipeline uses `Src`/`X`/`Y`/`Z`/`W`.)

/// A per-update kept share `k` (`v = k * v + (1 - k) * t`, or `v *= k`) at
/// the game's rate: `k^(60/rate)`, the same share per unit of wall-clock
/// time. Unchanged at 60.
fn keep_per_tick(c: &mut Cpu, k: FpuF32) -> FpuF32 {
    let hz = crate::tick::rate(c);
    if hz == 60 {
        k
    } else {
        FpuF32(f32::from_bits(k.0).powf(60.0 / hz as f32).to_bits())
    }
}

// ---------------------------------------------------------------------------
// Camera.

// ---------------------------------------------------------------------------
// Camera.

/// The shared shape of the camera-algorithm constructors: 15 cycles, a `0x20`
/// frame saving `s0` and `ra`, the base constructor, then the algorithm tag at
/// `+0xc` and the class vtable at `+0x10`; returns `self`.
pub(crate) fn camera_algorithm_ctor(c: &mut Cpu, base: Callee, tag: u64, vtable: u32, ret: u32) {
    guest(c, |c| {
        c.cycles += 15;
        let frame = Frame::open(c, 0x20);
        frame.save(c, S0, 0x10);
        frame.save_ra(c, 0);
        let this = c.g[A0][0];
        c.g[S0][0] = this;
        base.call(c, ret)?;
        c.g[V0][0] = tag;
        c.g[V1][0] = 0x0046_0000;
        c.sw((this as u32).wrapping_add(0xc), tag);
        c.g[V1][0] = sx(vtable);
        let vt = c.g[V1][0];
        c.sw((this as u32).wrapping_add(0x10), vt);
        c.g[V0][0] = this;
        frame.restore(c, S0, 0x10);
        frame.restore_ra(c, 0);
        frame.close(c);
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// ChaseCamController_ExitSpokeMode.

/// `void ChaseCamController_ExitSpokeMode(this)` (0x162218): clear the
/// spoke-mode bits 0 and 1 of the flags at `+0x30`; when neither was set,
/// blend back to the stored algorithm `+0x24` over one 150th of a second.
/// A camera blend rate authored as a per-60-Hz-tick step, as the step per tick
/// at the game's rate: `60 / rate` (exactly the authored value at 60, where
/// nothing changes). A rate of 1.0 ("instant") is left alone by the callers.
#[inline]
#[cfg(test)]
pub(crate) fn blend_rate_60(c: &mut Cpu, raw: FpuF32) -> FpuF32 {
    let r = crate::tick::rate(c);
    if r == 60 || raw == FpuF32::ONE {
        raw
    } else {
        raw * FpuF32::from_f32(60.0f32 / r as f32)
    }
}

// ---------------------------------------------------------------------------
// Chunk (camera/misc) updates.

// ---------------------------------------------------------------------------
// Camera controller.

// ---------------------------------------------------------------------------
// Camera.

// ---------------------------------------------------------------------------
// Camera getters.

/// A `gp_4`-relative global.
#[inline(always)]
pub(crate) fn gp_4(c: &Cpu, off: i32) -> u32 {
    r(c, GP).wrapping_add(off as u32)
}

// ---------------------------------------------------------------------------
// Camera tuning blocks.

/// The four tuning floats and the `1` flag block at `gp_4 + base`:
/// `y, x, w, z` in address order, written to `out + 4, 0, 0xc, 8`, plus the
/// `1` at `out + 0x10`.
pub(crate) fn write_tuning(c: &mut Cpu, out: u32, base: i32) {
    c.cycles += 11;
    c.lwc1(3, gp_4(c, base));
    c.g[V0][0] = 1;
    c.lwc1(2, gp_4(c, base + 4));
    c.lwc1(0, gp_4(c, base + 8));
    c.lwc1(1, gp_4(c, base + 0xc));
    c.sw(p(out, 0x10), 1);
    c.swc1(3, p(out, 4));
    c.swc1(2, out);
    c.swc1(0, p(out, 0xc));
    c.swc1(1, p(out, 8));
    abi::ret(c);
}

// ---------------------------------------------------------------------------
// Camera.

// ---------------------------------------------------------------------------
// Camera and memory card.

/// `0x0016_8150`: the chase camera's placement update, called at the end.
pub(crate) const CAMERA_UPDATE: u32 = 0x0016_8150;

/// `vec3`/`vec4` dot product of `src` with itself, left in VF4 (x) and Q, as
/// the original's `lqc2; add; mul; adda; madda; madd` sequence does.
#[inline(always)]
pub(crate) fn v_dot(c: &mut Cpu, src: u32) {
    c.lqc2(3, src);
    c.vu0().add(0b1000, 6, 0, Src::Bc(0, W));
    c.vu0().mul(0b1111, 4, 3, Src::Vec(3));
    c.vu0().adda(0b1000, 4, Src::Bc(4, Y));
    c.vu0().madda(0b1000, 6, Src::Bc(4, Z));
    c.vu0().madd(0b1000, 4, 6, Src::Bc(4, W));
}

/// Dot product of two vectors: VF4 (x) and Q hold `a · b`.
#[inline(always)]
pub(crate) fn v_dot2(c: &mut Cpu, a: u32, b: u32) {
    c.lqc2(3, a);
    c.lqc2(5, b);
    c.vu0().add(0b1000, 6, 0, Src::Bc(0, W));
    c.vu0().mul(0b1111, 4, 3, Src::Vec(5));
    c.vu0().adda(0b1000, 4, Src::Bc(4, Y));
    c.vu0().madda(0b1000, 6, Src::Bc(4, Z));
    c.vu0().madd(0b1000, 4, 6, Src::Bc(4, W));
}

/// [`v_dot`], then `sqrt`, `waitq`, `cfc2 rt, 22` and `mtc1 rt, fs`: the
/// length of `src` in FPU register `fs`.
#[inline(always)]
pub(crate) fn v_length(c: &mut Cpu, src: u32, rt: usize, fs: usize) {
    v_dot(c, src);
    c.vu0().sqrt(4, 0);
    c.vu0().waitq();
    c.cfc2(rt, 22);
    c.mtc1(rt, fs);
}

/// The original's `opmula/opmsub/sub` cross product: `dst = a × b`, then its
/// `x` lane is zeroed by the `sub(mask 1)`.
#[inline(always)]
pub(crate) fn v_cross(c: &mut Cpu, a: u32, b: u32, dst: u32) {
    c.lqc2(4, a);
    c.lqc2(5, b);
    c.vu0().opmula(4, 5);
    c.vu0().opmsub(6, 5, 4);
    c.vu0().sub(0b0001, 6, 6, Src::Vec(6));
    c.sqc2(6, dst);
}

/// `lq 2, src; sq 2, dst`.
#[inline(always)]
pub(crate) fn qcopy(c: &mut Cpu, src: u32, dst: u32) {
    c.lq(2, src);
    c.sq(2, dst);
}

/// `ChaseCameraAlgorithm_ApplyAirSwing` (`0x164878`).
///
/// `void apply_air_swing(ChaseCameraAlgorithm* this, AirSwingInfo* info, float dt)`
///
/// `info+0x10` is a `vec4` offset, `info+0x20` a `vec4` direction.
pub fn chase_camera_apply_air_swing(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 21;
        let frame = Frame::open(c, 0xf0);
        // "air swing applied this frame" flag.
        Addr(gp(c, -0x1e64)).sw(c, 0);
        frame.save(c, 17, 0xc0);
        frame.save(c, 18, 0xb0);
        c.g[S1][0] = c.g[A0][0];
        frame.save_fpr(c, 20, 0xe0);
        c.g[S2][0] = c.g[A1][0];
        frame.save(c, 16, 0xd0);
        c.mov_s(20, 12);
        frame.save_ra(c, 0xa0);
        frame.save_fpr(c, 21, 0xe8);
        let me = c.g[S1][0] as u32;
        let info = c.g[S2][0] as u32;

        // The frame's travel direction, kept for the tail.
        c.lqc2(3, p(me, st::POS));
        c.lqc2(4, p(me, st::VEL));
        c.vu0().sub(0b1111, 5, 3, Src::Vec(4));
        c.sqc2(5, frame.at(c, 0x10));
        c.lq(2, frame.at(c, 0x10));
        c.lq(3, p(me, st::VEL));
        c.g[A0][0] = c.lw(p(me, st::AIRBORNE));
        c.sq(2, frame.at(c, 0));
        let airborne = c.g[A0][0] != 0;
        c.sq(3, frame.at(c, 0x10));
        // Set by the two `break 'b_16531c` paths: they jump past the tail's
        // `cycles += 1` and `v0 = lw(this+0x2d0)`.
        let mut skip_tail = false;
        // The second `break 'b_16531c` (from 0x100485) also jumps past the
        // whole `0x1650a4`/`0x1650f8`/`0x100596` region.
        let mut skip_496 = false;
        // `this->swinging` at entry: its path breaks 'b_164fb0 straight to
        // `0x1650a4`, skipping the `0x100485` block.
        let swinging: bool;

        if airborne {
            // Airborne: keep the swing, or advance it while it is running.
            c.cycles += 3;
            c.g[V0][0] = c.lw(p(me, st::SWINGING));
            swinging = c.g[V0][0] != 0;
            if swinging {
                c.lwc1(1, p(me, st::AMPLITUDE));
            } else {
                // Not swinging yet: advance the phase and ask the rig for its
                // swing amount (vtable slot +0x9c).
                c.cycles += 12;
                c.lwc1(0, p(me, st::PHASE));
                c.lwc1(1, gp(c, -0x6920));
                c.g[A1][0] = c.lw(p(me, st::RIG));
                c.add_s(0, 0, 1);
                c.swc1(0, p(me, st::PHASE));
                c.g[V1][0] = c.lw(c.g[A1][0] as u32);
                c.g[A0][0] = c.lh(p(c.g[V1][0] as u32, 0x98));
                c.g[V0][0] = c.lw(p(c.g[V1][0] as u32, 0x9c));
                let target = c.g[V0][0] as u32;
                c.g[A0][0] = sx((c.g[A1][0] as u32).wrapping_add(c.g[A0][0] as u32));
                call_ptr(c, target, 0x0016_4900)?;
                if c.g[V0][0] == 0 {
                    c.g[V0][0] = c.lw(p(me, st::SWINGING));
                } else {
                    // 0x1649a4: normalize the travel direction, project the
                    // rig's lean onto it and clamp the swing amount.
                    c.cycles += 31;
                    c.lqc2(3, p(me, st::POS));
                    c.lqc2(4, p(me, st::VEL));
                    c.vu0().sub(0b1111, 5, 3, Src::Vec(4));
                    c.sqc2(5, frame.at(c, 0x30));
                    c.g[S0][0] = sx(p(me, st::FREQ));
                    c.lq(2, frame.at(c, 0x30));
                    c.g[A1][0] = c.lw(p(me, st::RIG));
                    c.sq(2, p(me, st::AXIS));
                    c.sq(2, frame.at(c, 0x20));
                    v_length(c, p(me, st::AXIS), 3, 21);
                    c.g[V0][0] = c.lw(c.g[A1][0] as u32);
                    c.g[A0][0] = c.lh(p(c.g[V0][0] as u32, 0x60));
                    c.g[V1][0] = c.lw(p(c.g[V0][0] as u32, 0x64));
                    let target = c.g[V1][0] as u32;
                    c.g[A0][0] = sx((c.g[A1][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, target, 0x0016_4968)?;
                    c.lwc1(1, p(me, st::PHASE));
                    c.lwc1(2, gp(c, -0x691c));
                    c.sub_s(0, 0, 1);
                    c.c_le_s(2, 0);
                    if !c.fcc() {
                        c.mov_s(0, 2);
                    } else {
                        // Past the limit: ask the rig for the other limit.
                        c.cycles += 8;
                        c.g[A1][0] = c.lw(p(me, st::RIG));
                        c.g[V0][0] = c.lw(c.g[A1][0] as u32);
                        c.g[A0][0] = c.lh(p(c.g[V0][0] as u32, 0x60));
                        c.g[V1][0] = c.lw(p(c.g[V0][0] as u32, 0x64));
                        let target = c.g[V1][0] as u32;
                        c.g[A0][0] = sx((c.g[A1][0] as u32).wrapping_add(c.g[A0][0] as u32));
                        call_ptr(c, target, 0x0016_499c)?;
                        c.lwc1(1, p(me, st::PHASE));
                        c.sub_s(0, 0, 1);
                    }

                    // 0x164a88: restart the swing from the lean direction:
                    // cross(travel_dir, one), normalized, dotted with the
                    // rig's forward direction.
                    c.cycles += 50;
                    c.swc1(0, c.g[S0][0] as u32);
                    c.swc1(20, p(me, st::TIME));
                    c.sw(p(me, st::AMPLITUDE), 0);
                    c.g[A1][0] = c.lw(p(me, st::RIG));
                    c.g[V1][0] = c.lw(c.g[A1][0] as u32);
                    c.g[A0][0] = c.lh(p(c.g[V1][0] as u32, 0x80));
                    c.g[V0][0] = c.lw(p(c.g[V1][0] as u32, 0x84));
                    let target = c.g[V0][0] as u32;
                    c.g[A0][0] = sx((c.g[A1][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, target, 0x0016_49c8)?;
                    c.g[A0][0] = c.g[V0][0];
                    c.g[A2][0] = 0x500000;
                    v_cross(
                        c,
                        p(c.g[A2][0] as u32, 0) - 0xea0,
                        c.g[A0][0] as u32,
                        frame.at(c, 0x30),
                    );
                    c.mtc1(0, 3);
                    qcopy(c, frame.at(c, 0x30), frame.at(c, 0x20));
                    c.g[A1][0] = c.g[A0][0];
                    v_length(c, frame.at(c, 0x20), 3, 0);
                    c.mfc1(2, 0);
                    c.qmtc2(2, 3);
                    c.vu0().div(0, 3, 3, 0);
                    c.lqc2(4, frame.at(c, 0x20));
                    c.vu0().waitq();
                    c.vu0().mul(0b1111, 5, 4, Src::Q);
                    c.sqc2(5, frame.at(c, 0x20));
                    // How far the swing axis has to lean towards the info
                    // direction.
                    v_dot2(c, frame.at(c, 0x20), p(info, 0x20));
                    c.qmfc2(3, 4);
                    c.mtc1(3, 1);
                    c.c_lt_s(1, 3);
                    if c.fcc() {
                        c.cycles += 7;
                        c.g[AT][0] = 0xffff_ffff_bf80_0000;
                        c.mtc1(1, 0);
                        c.mfc1(2, 0);
                        c.lqc2(4, frame.at(c, 0x20));
                        c.qmtc2(2, 3);
                        c.vu0().mul(0b1111, 5, 4, Src::Bc(3, X));
                        c.sqc2(5, frame.at(c, 0x20));
                    }

                    // 0x164bb4: build the swing basis (axis scaled by the
                    // swing amount, rotated by 90 degrees, and the travel
                    // direction projected onto it).
                    c.cycles += 74;
                    v_length(c, frame.at(c, 0x20), 2, 0);
                    c.g[AT][0] = 0x40000000;
                    c.mtc1(1, 2);
                    c.div_s(0, 21, 0);
                    c.mfc1(2, 0);
                    c.lqc2(4, frame.at(c, 0x20));
                    c.qmtc2(2, 3);
                    c.vu0().mul(0b1111, 5, 4, Src::Bc(3, X));
                    c.sqc2(5, frame.at(c, 0x20));
                    let a0 = c.g[A0][0] as u32;
                    c.lqc2(3, a0);
                    c.lqc2(5, a0);
                    c.vu0().add(0b1000, 6, 0, Src::Bc(0, W));
                    c.vu0().mul(0b1111, 4, 3, Src::Vec(5));
                    c.vu0().adda(0b1000, 4, Src::Bc(4, Y));
                    c.vu0().madda(0b1000, 6, Src::Bc(4, Z));
                    c.vu0().madd(0b1000, 4, 6, Src::Bc(4, W));
                    c.qmfc2(2, 4);
                    c.mtc1(2, 0);
                    c.lqc2(3, p(me, st::AXIS));
                    c.lqc2(5, a0);
                    c.vu0().add(0b1000, 6, 0, Src::Bc(0, W));
                    c.vu0().mul(0b1111, 4, 3, Src::Vec(5));
                    c.vu0().adda(0b1000, 4, Src::Bc(4, Y));
                    c.vu0().madda(0b1000, 6, Src::Bc(4, Z));
                    c.vu0().madd(0b1000, 4, 6, Src::Bc(4, W));
                    c.qmfc2(3, 4);
                    c.mtc1(3, 1);
                    c.div_s(1, 1, 0);
                    c.mfc1(3, 1);
                    c.lqc2(4, a0);
                    c.qmtc2(3, 3);
                    c.vu0().mul(0b1111, 5, 4, Src::Bc(3, X));
                    c.sqc2(5, frame.at(c, 0x60));
                    qcopy(c, frame.at(c, 0x60), frame.at(c, 0x50));
                    c.mfc1(3, 2);
                    c.lqc2(4, frame.at(c, 0x50));
                    c.qmtc2(3, 3);
                    c.vu0().mul(0b1111, 5, 4, Src::Bc(3, X));
                    c.sqc2(5, frame.at(c, 0x60));
                    qcopy(c, frame.at(c, 0x60), frame.at(c, 0x40));
                    c.lqc2(3, p(me, st::AXIS));
                    c.lqc2(4, frame.at(c, 0x40));
                    c.vu0().sub(0b1111, 5, 3, Src::Vec(4));
                    c.sqc2(5, frame.at(c, 0x60));
                    c.lq(2, frame.at(c, 0x60));
                    c.sq(2, p(me, st::AXIS_SCALED));
                    c.sq(2, frame.at(c, 0x30));
                    c.lwc1(0, p(me, st::AXIS_SCALED + 8));
                    c.neg_s(0, 0);
                    c.swc1(0, p(me, st::AXIS_SCALED + 8));
                    c.lqc2(3, p(me, st::AXIS_SCALED));
                    c.lqc2(5, p(me, st::AXIS_SCALED));
                    c.vu0().add(0b1000, 6, 0, Src::Bc(0, W));
                    c.vu0().mul(0b1111, 4, 3, Src::Vec(5));
                    c.vu0().adda(0b1000, 4, Src::Bc(4, Y));
                    c.vu0().madda(0b1000, 6, Src::Bc(4, Z));
                    c.vu0().madd(0b1000, 4, 6, Src::Bc(4, W));
                    c.qmfc2(2, 4);
                    c.mtc1(2, 1);
                    c.c_le_s(1, 3);
                    let skip = !c.fcc();
                    c.lq(2, frame.at(c, 0x20));
                    if !skip {
                        c.cycles += 1;
                        c.sq(2, p(me, st::AXIS_SCALED));
                    }

                    // 0x164d98: second-order damping of the swing basis:
                    // blend the axis towards the scaled axis by the elapsed
                    // time, then clamp its length to [0, 200].
                    c.cycles += 80;
                    c.lwc1(0, gp(c, -0x6918));
                    c.mfc1(2, 0);
                    c.lqc2(4, p(me, st::AXIS_SCALED));
                    c.qmtc2(2, 3);
                    c.vu0().mul(0b1111, 5, 4, Src::Bc(3, X));
                    c.sqc2(5, p(me, st::AXIS_SCALED));
                    c.lwc1(1, gp(c, -0x6914));
                    c.mfc1(2, 1);
                    c.lqc2(4, frame.at(c, 0x20));
                    c.qmtc2(2, 3);
                    c.vu0().mul(0b1111, 5, 4, Src::Bc(3, X));
                    c.sqc2(5, frame.at(c, 0x40));
                    c.lwc1(2, gp(c, -0x6910));
                    qcopy(c, frame.at(c, 0x40), frame.at(c, 0x30));
                    c.lqc2(3, p(me, st::AXIS_SCALED));
                    c.lqc2(4, frame.at(c, 0x30));
                    c.vu0().add(0b1111, 5, 3, Src::Vec(4));
                    c.sqc2(5, p(me, st::AXIS_SCALED));
                    v_length(c, p(me, st::AXIS_SCALED), 2, 0);
                    c.div_s(0, 21, 0);
                    c.mfc1(2, 0);
                    c.lqc2(4, p(me, st::AXIS_SCALED));
                    c.qmtc2(2, 3);
                    c.vu0().mul(0b1111, 5, 4, Src::Bc(3, X));
                    c.sqc2(5, p(me, st::AXIS_SCALED));
                    let a1 = c.g[A1][0] as u32;
                    c.lqc2(3, a1);
                    c.lqc2(5, a1);
                    c.vu0().add(0b1000, 6, 0, Src::Bc(0, W));
                    c.vu0().mul(0b1111, 4, 3, Src::Vec(5));
                    c.vu0().adda(0b1000, 4, Src::Bc(4, Y));
                    c.vu0().madda(0b1000, 6, Src::Bc(4, Z));
                    c.vu0().madd(0b1000, 4, 6, Src::Bc(4, W));
                    c.qmfc2(2, 4);
                    c.mtc1(2, 0);
                    c.lqc2(3, p(me, st::AXIS_SCALED));
                    c.lqc2(5, a1);
                    c.vu0().add(0b1000, 6, 0, Src::Bc(0, W));
                    c.vu0().mul(0b1111, 4, 3, Src::Vec(5));
                    c.vu0().adda(0b1000, 4, Src::Bc(4, Y));
                    c.vu0().madda(0b1000, 6, Src::Bc(4, Z));
                    c.vu0().madd(0b1000, 4, 6, Src::Bc(4, W));
                    c.qmfc2(3, 4);
                    c.mtc1(3, 1);
                    c.div_s(1, 1, 0);
                    c.mfc1(3, 1);
                    c.lqc2(4, a1);
                    c.qmtc2(3, 3);
                    c.vu0().mul(0b1111, 5, 4, Src::Bc(3, X));
                    c.sqc2(5, frame.at(c, 0x40));
                    qcopy(c, frame.at(c, 0x40), frame.at(c, 0x30));
                    c.sq(2, p(me, st::BASIS_B));
                    c.lqc2(3, p(me, st::AXIS_SCALED));
                    c.lqc2(4, p(me, st::BASIS_B));
                    c.vu0().sub(0b1111, 5, 3, Src::Vec(4));
                    c.sqc2(5, frame.at(c, 0x40));
                    qcopy(c, frame.at(c, 0x40), frame.at(c, 0x30));
                    c.lqc2(3, frame.at(c, 0x30));
                    c.lqc2(5, frame.at(c, 0x30));
                    c.vu0().add(0b1000, 6, 0, Src::Bc(0, W));
                    c.vu0().mul(0b1111, 4, 3, Src::Vec(5));
                    c.vu0().adda(0b1000, 4, Src::Bc(4, Y));
                    c.vu0().madda(0b1000, 6, Src::Bc(4, Z));
                    c.vu0().madd(0b1000, 4, 6, Src::Bc(4, W));
                    c.qmfc2(3, 4);
                    c.mtc1(3, 0);
                    c.c_lt_s(0, 2);
                    if c.fcc() {
                        c.cycles += 16;
                        c.swc1(3, frame.at(c, 0x38));
                        c.g[AT][0] = 0x3f800000;
                        c.mtc1(1, 0);
                        v_length(c, frame.at(c, 0x30), 2, 2);
                        c.c_lt_s(0, 2);
                        if c.fcc() {
                            c.cycles += 25;
                            c.g[AT][0] = 0x43480000;
                            c.mtc1(1, 0);
                            c.g[AT][0] = 0x42c80000;
                            c.mtc1(1, 1);
                            c.div_s(0, 0, 2);
                            c.mfc1(2, 0);
                            c.lqc2(4, frame.at(c, 0x30));
                            c.qmtc2(2, 3);
                            c.vu0().mul(0b1111, 5, 4, Src::Bc(3, X));
                            c.sqc2(5, frame.at(c, 0x30));
                            c.lqc2(3, p(me, st::AXIS_SCALED));
                            c.lqc2(4, frame.at(c, 0x30));
                            c.vu0().add(0b1111, 5, 3, Src::Vec(4));
                            c.sqc2(5, p(me, st::AXIS_SCALED));
                            c.mfc1(3, 1);
                            c.lqc2(4, p(c.g[A2][0] as u32, 0) - 0xea0);
                            c.qmtc2(3, 3);
                            c.vu0().mul(0b1111, 5, 4, Src::Bc(3, X));
                            c.sqc2(5, frame.at(c, 0x50));
                            qcopy(c, frame.at(c, 0x50), frame.at(c, 0x40));
                            c.lqc2(3, p(me, st::AXIS_SCALED));
                            c.lqc2(4, frame.at(c, 0x40));
                            c.vu0().sub(0b1111, 5, 3, Src::Vec(4));
                            c.sqc2(5, p(me, st::AXIS_SCALED));
                        }
                    }

                    // 0x164ec8: the spline path — scale the axis to the
                    // swing's unit length and, if it is degenerate, fall back
                    // through asin() of the sine of the swing angle.
                    c.cycles += 50;
                    v_cross(
                        c,
                        p(me, st::AXIS),
                        p(me, st::AXIS_SCALED),
                        frame.at(c, 0x50),
                    );
                    c.lwc1(2, gp(c, -0x690c));
                    qcopy(c, frame.at(c, 0x50), p(me, st::SCALE));
                    c.sq(2, frame.at(c, 0x40));
                    v_length(c, p(me, st::SCALE), 3, 0);
                    c.mfc1(2, 0);
                    c.qmtc2(2, 3);
                    c.vu0().div(0, 3, 3, 0);
                    c.lqc2(4, p(me, st::SCALE));
                    c.vu0().waitq();
                    c.vu0().mul(0b1111, 5, 4, Src::Q);
                    c.sqc2(5, p(me, st::SCALE));
                    c.lqc2(3, p(me, st::AXIS));
                    c.lqc2(5, p(me, st::AXIS));
                    c.vu0().add(0b1000, 6, 0, Src::Bc(0, W));
                    c.vu0().mul(0b1111, 4, 3, Src::Vec(5));
                    c.vu0().adda(0b1000, 4, Src::Bc(4, Y));
                    c.vu0().madda(0b1000, 6, Src::Bc(4, Z));
                    c.vu0().madd(0b1000, 4, 6, Src::Bc(4, W));
                    c.qmfc2(3, 4);
                    c.mtc1(3, 1);
                    c.lqc2(3, p(me, st::AXIS_SCALED));
                    c.lqc2(5, p(me, st::AXIS_SCALED));
                    c.vu0().add(0b1000, 6, 0, Src::Bc(0, W));
                    c.vu0().mul(0b1111, 4, 3, Src::Vec(5));
                    c.vu0().adda(0b1000, 4, Src::Bc(4, Y));
                    c.vu0().madda(0b1000, 6, Src::Bc(4, Z));
                    c.vu0().madd(0b1000, 4, 6, Src::Bc(4, W));
                    c.qmfc2(2, 4);
                    c.mtc1(2, 0);
                    c.mul_s(1, 1, 0);
                    c.sqrt_s(1, 1);
                    c.c_lt_s(1, 2);
                    if c.fcc() {
                        c.cycles += 3;
                        c.mtc1(0, 1);
                    } else {
                        // 0x164eb8: asin of the swing angle, stored as the
                        // swing gain.
                        c.cycles += 16;
                        c.lqc2(3, p(me, st::AXIS));
                        c.lqc2(5, p(me, st::AXIS_SCALED));
                        c.vu0().add(0b1000, 6, 0, Src::Bc(0, W));
                        c.vu0().mul(0b1111, 4, 3, Src::Vec(5));
                        c.vu0().adda(0b1000, 4, Src::Bc(4, Y));
                        c.vu0().madda(0b1000, 6, Src::Bc(4, Z));
                        c.vu0().madd(0b1000, 4, 6, Src::Bc(4, W));
                        c.qmfc2(2, 4);
                        c.mtc1(2, 0);
                        c.g[AT][0] = 0xffff_ffff_bf80_0000;
                        c.mtc1(1, 2);
                        c.div_s(12, 0, 1);
                        c.c_le_s(2, 12);
                        if !c.fcc() {
                            c.mov_s(12, 2);
                        } else {
                            c.cycles += 3;
                            c.g[AT][0] = 0x3f800000;
                            c.mtc1(1, 0);
                            c.min_s(12, 12, 0);
                        }
                        c.cycles += 4;
                        call_ptr(c, 0x0031_c128, 0x0016_4ec0)?;
                        c.lwc1(1, gp(c, -0x6908));
                        c.sub_s(1, 1, 0);
                    }

                    // 0x164ee8: store the swing gain and push the spline
                    // through its eight keys.
                    c.cycles += 55;
                    c.mtc1(0, 20);
                    c.g[S0][0] = sx(p(me, st::SPLINE));
                    c.swc1(1, p(me, st::GAIN));
                    c.g[A1][0] = 0x9;
                    c.g[A0][0] = c.g[S0][0];
                    c.mov_s(12, 20);
                    c.mov_s(13, 20);
                    call_ptr(c, 0x0031_d738, 0x0016_4ee8)?;
                    c.mov_s(12, 20);
                    c.g[A0][0] = c.g[S0][0];
                    c.mov_s(13, 12);
                    call_ptr(c, 0x0031_d7e0, 0x0016_4ef8)?;
                    c.g[AT][0] = 0x3e000000;
                    c.mtc1(1, 12);
                    c.lwc1(13, gp(c, -0x6904));
                    c.g[A0][0] = c.g[S0][0];
                    call_ptr(c, 0x0031_d7e0, 0x0016_4f0c)?;
                    c.g[AT][0] = 0x3e800000;
                    c.mtc1(1, 12);
                    c.lwc1(13, gp(c, -0x6900));
                    c.g[A0][0] = c.g[S0][0];
                    call_ptr(c, 0x0031_d7e0, 0x0016_4f20)?;
                    c.g[AT][0] = 0x3ec00000;
                    c.mtc1(1, 12);
                    c.lwc1(13, gp(c, -0x68fc));
                    c.g[A0][0] = c.g[S0][0];
                    call_ptr(c, 0x0031_d7e0, 0x0016_4f34)?;
                    c.g[AT][0] = 0x3f000000;
                    c.mtc1(1, 12);
                    c.lwc1(13, gp(c, -0x68f8));
                    c.g[A0][0] = c.g[S0][0];
                    call_ptr(c, 0x0031_d7e0, 0x0016_4f48)?;
                    c.g[AT][0] = 0x3f200000;
                    c.mtc1(1, 12);
                    c.lwc1(13, gp(c, -0x68f4));
                    c.g[A0][0] = c.g[S0][0];
                    call_ptr(c, 0x0031_d7e0, 0x0016_4f5c)?;
                    c.g[AT][0] = 0x3f400000;
                    c.mtc1(1, 12);
                    c.lwc1(13, gp(c, -0x68f0));
                    c.g[A0][0] = c.g[S0][0];
                    call_ptr(c, 0x0031_d7e0, 0x0016_4f70)?;
                    c.g[AT][0] = 0x3f600000;
                    c.mtc1(1, 12);
                    c.lwc1(13, gp(c, -0x68ec));
                    c.g[A0][0] = c.g[S0][0];
                    call_ptr(c, 0x0031_d7e0, 0x0016_4f84)?;
                    c.g[AT][0] = 0x3f800000;
                    c.mtc1(1, 12);
                    c.g[A0][0] = c.g[S0][0];
                    c.mov_s(13, 12);
                    call_ptr(c, 0x0031_d7e0, 0x0016_4f98)?;
                    c.g[V0][0] = 0x1;
                    c.sw(p(me, st::SWINGING), c.g[V0][0]);
                    c.g[V0][0] = c.lw(p(me, st::SWINGING));
                }
            }

            // 100485: the swing path is done (V0 from the spline calls). The
            // `SWINGING != 0` path broke 'b_164fb0 and skips this block.
            if !swinging {
                c.cycles += 2;
                if c.g[V0][0] == 0 {
                    // `break 'b_16531c`: past the tail's charge, the reload and
                    // the whole 0x1650a4 region.
                    c.g[V0][0] = c.lw(p(me, st::AIRBORNE));
                    skip_tail = true;
                    skip_496 = true;
                } else {
                    c.cycles += 1;
                    c.lwc1(1, p(me, st::AMPLITUDE));
                }
            }

            // 100496: ramp the amplitude up to the frequency; once it is
            // there, re-seed the spline and blend the frame.
            if !skip_496 {
                c.cycles += 7;
                c.lwc1(0, gp(c, -0x68e8));
                c.lwc1(2, p(me, st::FREQ));
                c.add_s(1, 1, 0);
                c.c_lt_s(1, 2);
                let ramping = !c.fcc();
                c.swc1(1, p(me, st::AMPLITUDE));
                if !ramping {
                    c.cycles += 54;
                    c.div_s(12, 1, 2);
                    c.g[V1][0] = sx(p(me, st::SPLINE));
                    c.g[V0][0] = 0x1;
                    c.g[A0][0] = c.g[V1][0];
                    c.sw(gp(c, -0x1e64), c.g[V0][0]);
                    c.sw(gp(c, 0x1cf0), c.g[V1][0]);
                    call_ptr(c, 0x0031_dee0, 0x0016_4fe8)?;
                    c.lwc1(12, p(me, st::GAIN));
                    c.mov_s(20, 0);
                    c.g[AT][0] = 0x3f000000;
                    c.mtc1(1, 0);
                    c.g[A0][0] = sx(p(sp(c), 0x90));
                    c.mul_s(12, 20, 12);
                    c.g[A1][0] = sx(p(sp(c), 0x94));
                    c.mul_s(12, 12, 0);
                    call_ptr(c, 0x0031_be50, 0x0016_500c)?;
                    // Scale the swing offset by the per-axis model scale.
                    c.lwc1(1, p(me, st::SCALE));
                    c.lwc1(2, p(me, st::SCALE + 4));
                    c.lwc1(0, frame.at(c, 0x90));
                    c.lwc1(4, p(me, st::SCALE + 8));
                    c.mul_s(1, 0, 1);
                    c.lwc1(3, frame.at(c, 0x94));
                    c.mul_s(2, 0, 2);
                    c.mul_s(0, 0, 4);
                    c.swc1(3, frame.at(c, 0x3c));
                    c.swc1(1, frame.at(c, 0x30));
                    c.swc1(2, frame.at(c, 0x34));
                    c.swc1(0, frame.at(c, 0x38));
                    qcopy(c, frame.at(c, 0x30), frame.at(c, 0x20));
                    // Rotate the offset about the swing axis (a quaternion
                    // product with the axis and its square).
                    c.lqc2(4, frame.at(c, 0x20));
                    c.lqc2(5, p(me, st::AXIS));
                    c.vu0().sub(0b0001, 8, 8, Src::Vec(8));
                    c.vu0().opmula(4, 5);
                    c.vu0().opmsub(6, 5, 4);
                    c.vu0().opmula(4, 6);
                    c.vu0().opmsub(7, 6, 4);
                    c.vu0().mula(0b1110, 5, Src::Bc(0, W));
                    c.vu0().madda(0b1110, 6, Src::Bc(4, W));
                    c.vu0().madda(0b1110, 6, Src::Bc(4, W));
                    c.vu0().madda(0b1110, 7, Src::Bc(0, W));
                    c.vu0().madd(0b1110, 8, 7, Src::Bc(0, W));
                    c.sqc2(8, frame.at(c, 0x40));
                    qcopy(c, frame.at(c, 0x40), p(me, st::BASIS_A));
                    c.sq(2, frame.at(c, 0x30));
                    c.mfc1(3, 20);
                    c.lqc2(4, p(me, st::BASIS_B));
                    c.qmtc2(3, 3);
                    c.vu0().mul(0b1111, 5, 4, Src::Bc(3, X));
                    c.sqc2(5, frame.at(c, 0x40));
                    qcopy(c, frame.at(c, 0x40), p(me, st::BASIS_C));
                    c.sq(2, frame.at(c, 0x30));
                }

                // 100569: smooth-step the amplitude and blend the frame towards
                // the info position/direction.
                c.cycles += 21;
                c.lwc1(1, gp(c, -0x68e4));
                c.lwc1(0, p(me, st::FREQ));
                c.lwc1(2, p(me, st::AMPLITUDE));
                c.mul_s(0, 0, 1);
                c.g[AT][0] = 0x3f800000;
                c.mtc1(1, 4);
                c.mtc1(0, 1);
                c.g[AT][0] = 0x40400000;
                c.mtc1(1, 3);
                c.div_s(2, 2, 0);
                c.min_s(2, 2, 4);
                c.max_s(2, 2, 1);
                c.mul_s(0, 2, 2);
                c.add_s(1, 0, 0);
                c.mul_s(0, 0, 3);
                c.mul_s(1, 1, 2);
                c.sub_s(0, 0, 1);
                c.c_lt_s(4, 0);
                if c.fcc() {
                    c.mov_s(0, 4);
                }

                // 100596: frame = frame * (1 - t) + info * t, then rebuild the
                // travel direction and the deltas.
                c.cycles += 37;
                c.mov_s(2, 0);
                c.sub_s(0, 4, 2);
                c.mfc1(3, 0);
                c.lqc2(4, p(me, st::POS));
                c.qmtc2(3, 3);
                c.vu0().mul(0b1111, 5, 4, Src::Bc(3, X));
                c.sqc2(5, frame.at(c, 0x40));
                c.lq(2, frame.at(c, 0x40));
                c.sq(2, frame.at(c, 0x30));
                c.mfc1(3, 2);
                c.lqc2(4, p(info, 0x10));
                c.qmtc2(3, 3);
                c.vu0().mul(0b1111, 5, 4, Src::Bc(3, X));
                c.sqc2(5, frame.at(c, 0x50));
                c.lq(2, frame.at(c, 0x50));
                c.sq(2, frame.at(c, 0x40));
                c.lqc2(3, frame.at(c, 0x30));
                c.lqc2(4, frame.at(c, 0x40));
                c.vu0().add(0b1111, 5, 3, Src::Vec(4));
                c.sqc2(5, frame.at(c, 0x50));
                c.lq(2, frame.at(c, 0x50));
                c.sq(2, p(me, st::POS));
                c.sq(2, frame.at(c, 0x20));
                c.lqc2(3, p(me, st::POS));
                c.lqc2(4, p(me, st::BASIS_A));
                c.vu0().sub(0b1111, 5, 3, Src::Vec(4));
                c.sqc2(5, frame.at(c, 0x40));
                c.lq(2, frame.at(c, 0x40));
                c.sq(2, frame.at(c, 0x30));
                c.lqc2(3, frame.at(c, 0x30));
                c.lqc2(4, p(me, st::BASIS_C));
                c.vu0().add(0b1111, 5, 3, Src::Vec(4));
                c.sqc2(5, frame.at(c, 0x40));
                c.lq(2, frame.at(c, 0x40));
                c.sq(2, p(me, st::VEL));
                c.sq(2, frame.at(c, 0x20));
            }
        } // if airborne

        // 100641: not airborne — run the swing out (or in) on the elapsed
        // time and blend the frame with the spline keys.
        if !airborne {
            c.cycles += 6;
            c.lwc1(3, p(me, st::TIME));
            c.mtc1(0, 1);
            c.c_lt_s(1, 3);
            if c.fcc() {
                c.cycles += 18;
                c.lwc1(0, gp(c, -0x68e0));
                c.g[AT][0] = 0x40400000;
                c.mtc1(1, 2);
                c.sub_s(0, 3, 0);
                c.g[AT][0] = 0x3f800000;
                c.mtc1(1, 3);
                c.max_s(0, 0, 1);
                c.div_s(12, 0, 20);
                c.swc1(0, p(me, st::TIME));
                c.mul_s(1, 12, 12);
                c.add_s(0, 1, 1);
                c.mul_s(1, 1, 2);
                c.mul_s(0, 0, 12);
                c.sub_s(0, 1, 0);
                c.c_lt_s(3, 0);
                if c.fcc() {
                    c.mov_s(0, 3);
                }

                // 100673: blend towards the stored swing offset.
                c.cycles += 75;
                c.lq(2, p(me, st::POS));
                c.mov_s(12, 0);
                c.sub_s(0, 3, 12);
                c.sq(2, frame.at(c, 0x20));
                c.mfc1(3, 0);
                c.lqc2(4, p(me, st::POS));
                c.qmtc2(3, 3);
                c.vu0().mul(0b1111, 5, 4, Src::Bc(3, X));
                c.sqc2(5, frame.at(c, 0x50));
                c.lq(2, frame.at(c, 0x50));
                c.sq(2, frame.at(c, 0x40));
                c.mfc1(3, 12);
                c.lqc2(4, p(info, 0x10));
                c.qmtc2(3, 3);
                c.vu0().mul(0b1111, 5, 4, Src::Bc(3, X));
                c.sqc2(5, frame.at(c, 0x60));
                c.lq(2, frame.at(c, 0x60));
                c.sq(2, frame.at(c, 0x50));
                c.lqc2(3, frame.at(c, 0x40));
                c.lqc2(4, frame.at(c, 0x50));
                c.vu0().add(0b1111, 5, 3, Src::Vec(4));
                c.sqc2(5, frame.at(c, 0x60));
                c.lq(2, frame.at(c, 0x60));
                c.sq(2, p(me, st::POS));
                c.sq(2, frame.at(c, 0x30));
                c.mfc1(3, 0);
                c.lqc2(4, p(me, st::VEL));
                c.qmtc2(3, 3);
                c.vu0().mul(0b1111, 5, 4, Src::Bc(3, X));
                c.sqc2(5, frame.at(c, 0x50));
                c.lq(2, frame.at(c, 0x50));
                c.sq(2, frame.at(c, 0x40));
                c.lqc2(3, p(info, 0x10));
                c.lqc2(4, p(me, st::BASIS_A));
                c.vu0().sub(0b1111, 5, 3, Src::Vec(4));
                c.sqc2(5, frame.at(c, 0x80));
                c.lq(2, frame.at(c, 0x80));
                c.sq(2, frame.at(c, 0x70));
                c.lqc2(3, frame.at(c, 0x70));
                c.lqc2(4, p(me, st::BASIS_C));
                c.vu0().add(0b1111, 5, 3, Src::Vec(4));
                c.sqc2(5, frame.at(c, 0x80));
                c.lq(2, frame.at(c, 0x80));
                c.sq(2, frame.at(c, 0x60));
                c.mfc1(3, 12);
                c.lqc2(4, frame.at(c, 0x60));
                c.qmtc2(3, 3);
                c.vu0().mul(0b1111, 5, 4, Src::Bc(3, X));
                c.sqc2(5, frame.at(c, 0x80));
                c.lq(2, frame.at(c, 0x80));
                c.sq(2, frame.at(c, 0x50));
                c.lqc2(3, frame.at(c, 0x40));
                c.lqc2(4, frame.at(c, 0x50));
                c.vu0().add(0b1111, 5, 3, Src::Vec(4));
                c.sqc2(5, frame.at(c, 0x80));
                c.lq(2, frame.at(c, 0x80));
                c.sq(2, p(me, st::VEL));
                c.sq(2, frame.at(c, 0x30));
                c.lqc2(3, p(me, st::POS));
                c.lqc2(4, p(me, st::VEL));
                c.vu0().sub(0b1111, 5, 3, Src::Vec(4));
                c.sqc2(5, frame.at(c, 0x40));
                c.lq(2, frame.at(c, 0x40));
                c.sq(2, p(me, st::PREV_DELTA));
                c.sq(2, frame.at(c, 0x30));
                c.lqc2(3, p(me, st::POS));
                c.lqc2(4, frame.at(c, 0x20));
                c.vu0().sub(0b1111, 5, 3, Src::Vec(4));
                c.sqc2(5, frame.at(c, 0x40));
                c.lq(2, frame.at(c, 0x40));
                c.lwc1(0, p(me, st::TIME));
                c.sq(2, p(me, st::PREV_MOVE));
                c.sq(2, frame.at(c, 0x30));
                c.swc1(0, p(me, st::IN_TIME));
                c.swc1(0, p(me, st::OUT_TIME));
            } else {
                // `break 'b_16531c`: past the tail's charge and reload.
                c.g[V0][0] = c.lw(p(me, st::AIRBORNE));
                skip_tail = true;
            }
        }

        // 100752: the tail shared by every path (the `break 'b_16531c` paths
        // skip the charge and the V0 reload).
        if !skip_tail {
            c.cycles += 1;
            c.g[V0][0] = c.lw(p(me, st::AIRBORNE));
        }

        // 0x165448: while the swing is inside its in/out window, settle the
        // frame back onto the stored offsets.
        c.cycles += 2;
        if c.g[V0][0] != 0 {
            c.cycles += 5;
            c.lwc1(4, p(me, st::IN_TIME));
            c.mtc1(0, 3);
            c.c_lt_s(3, 4);
            if c.fcc() {
                c.cycles += 4;
                c.lwc1(1, p(me, st::OUT_TIME));
                c.c_lt_s(3, 1);
                if c.fcc() {
                    c.cycles += 18;
                    c.lwc1(0, gp(c, -0x68dc));
                    c.g[AT][0] = 0x40400000;
                    c.mtc1(1, 2);
                    c.sub_s(0, 4, 0);
                    c.g[AT][0] = 0x3f800000;
                    c.mtc1(1, 4);
                    c.max_s(0, 0, 3);
                    c.div_s(3, 0, 1);
                    c.swc1(0, p(me, st::IN_TIME));
                    c.mul_s(1, 3, 3);
                    c.add_s(0, 1, 1);
                    c.mul_s(1, 1, 2);
                    c.mul_s(0, 0, 3);
                    c.sub_s(0, 1, 0);
                    c.c_lt_s(4, 0);
                    if c.fcc() {
                        c.mov_s(0, 4);
                    }

                    // 100804: settle towards the stored deltas.
                    c.cycles += 46;
                    c.lqc2(3, p(me, st::POS));
                    c.lqc2(4, p(me, st::VEL));
                    c.vu0().sub(0b1111, 5, 3, Src::Vec(4));
                    c.sqc2(5, frame.at(c, 0x30));
                    c.mov_s(3, 0);
                    c.lq(2, frame.at(c, 0x30));
                    c.sub_s(0, 4, 3);
                    c.sq(2, frame.at(c, 0x20));
                    c.mfc1(3, 3);
                    c.lqc2(4, p(me, st::PREV_DELTA));
                    c.qmtc2(3, 3);
                    c.vu0().mul(0b1111, 5, 4, Src::Bc(3, X));
                    c.sqc2(5, frame.at(c, 0x50));
                    c.lq(2, frame.at(c, 0x50));
                    c.sq(2, frame.at(c, 0x40));
                    c.mfc1(3, 0);
                    c.lqc2(4, frame.at(c, 0x20));
                    c.qmtc2(3, 3);
                    c.vu0().mul(0b1111, 5, 4, Src::Bc(3, X));
                    c.sqc2(5, frame.at(c, 0x60));
                    c.lq(2, frame.at(c, 0x60));
                    c.sq(2, frame.at(c, 0x50));
                    c.lqc2(3, frame.at(c, 0x40));
                    c.lqc2(4, frame.at(c, 0x50));
                    c.vu0().add(0b1111, 5, 3, Src::Vec(4));
                    c.sqc2(5, frame.at(c, 0x60));
                    c.lq(2, frame.at(c, 0x60));
                    c.sq(2, frame.at(c, 0x30));
                    c.mfc1(3, 3);
                    c.lqc2(4, p(me, st::PREV_MOVE));
                    c.qmtc2(3, 3);
                    c.vu0().mul(0b1111, 5, 4, Src::Bc(3, X));
                    c.sqc2(5, frame.at(c, 0x50));
                    c.lq(2, frame.at(c, 0x50));
                    c.sq(2, frame.at(c, 0x40));
                    c.lqc2(3, p(me, st::POS));
                    c.lqc2(4, frame.at(c, 0x40));
                    c.vu0().add(0b1111, 5, 3, Src::Vec(4));
                    c.sqc2(5, p(me, st::POS));
                    c.lqc2(3, p(me, st::POS));
                    c.lqc2(4, frame.at(c, 0x30));
                    c.vu0().sub(0b1111, 5, 3, Src::Vec(4));
                    c.sqc2(5, frame.at(c, 0x50));
                    c.lq(2, frame.at(c, 0x50));
                    c.sq(2, p(me, st::VEL));
                    c.sq(2, frame.at(c, 0x40));
                }
            }
        }

        // 0x165518: damp the velocity towards `POS - POS0` so the camera
        // does not overshoot when the swing unwinds.
        c.cycles += 31;
        c.lqc2(3, p(me, st::POS));
        c.lqc2(4, p(me, st::VEL));
        c.vu0().sub(0b1111, 5, 3, Src::Vec(4));
        c.sqc2(5, frame.at(c, 0x30));
        c.lwc1(1, gp(c, -0x68d8));
        qcopy(c, frame.at(c, 0x30), frame.at(c, 0x20));
        v_length(c, frame.at(c, 0), 2, 0);
        v_length(c, frame.at(c, 0x20), 3, 2);
        c.mul_s(1, 0, 1);
        c.c_lt_s(2, 1);
        if c.fcc() {
            c.cycles += 6;
            c.g[AT][0] = 0x3f800000;
            c.mtc1(1, 0);
            c.c_lt_s(0, 2);
            let skip = !c.fcc();
            c.lq(2, frame.at(c, 0x10));
            if skip {
                c.cycles += 1;
                c.sq(2, p(me, st::VEL));
            } else {
                c.cycles += 14;
                c.div_s(0, 1, 2);
                c.mfc1(2, 0);
                c.lqc2(4, frame.at(c, 0x20));
                c.qmtc2(2, 3);
                c.vu0().mul(0b1111, 5, 4, Src::Bc(3, X));
                c.sqc2(5, frame.at(c, 0x20));
                c.lqc2(3, p(me, st::POS));
                c.lqc2(4, frame.at(c, 0x20));
                c.vu0().sub(0b1111, 5, 3, Src::Vec(4));
                c.sqc2(5, frame.at(c, 0x40));
                c.lq(2, frame.at(c, 0x40));
                c.sq(2, p(me, st::VEL));
                c.sq(2, frame.at(c, 0x30));
            }
        }

        // 100929: let the camera place itself, then return.
        c.cycles += 10;
        c.g[A0][0] = c.g[S1][0];
        call_ptr(c, CAMERA_UPDATE, 0x0016_5520)?;
        frame.restore(c, 16, 0xd0);
        frame.restore(c, 17, 0xc0);
        frame.restore(c, 18, 0xb0);
        frame.restore_ra(c, 0xa0);
        frame.restore_fpr(c, 21, 0xe8);
        frame.restore_fpr(c, 20, 0xe0);
        frame.close(c);
        Ok(())
    });
}

/// The current stack pointer plus `off`.
#[inline(always)]
pub(crate) fn sp_at(c: &Cpu, off: u32) -> u32 {
    sp(c).wrapping_add(off)
}

/// A `gp_7`-relative global or `.lit4` constant.
#[inline(always)]
pub(crate) fn gp_7(c: &Cpu, off: i32) -> u32 {
    r32(c, GP).wrapping_add(off as u32)
}

/// `lui at, bits; mtc1 at, f`: a float constant through `at`.
#[inline(always)]
pub(crate) fn fconst(c: &mut Cpu, f: usize, bits: u32) {
    c.g[AT][0] = sx(bits);
    c.f[f] = bits;
}

/// `mfc1 gpr, f; lqc2 vf4, v; qmtc2 gpr, vf3; vmul.xyzw vf5, vf4, vf3x;
/// sqc2 vf5, out`: the quadword at `v` scaled by the float in `f`.
#[inline(always)]
pub(crate) fn vscale_q(c: &mut Cpu, gpr: usize, f: usize, v: u32, out: u32) {
    c.mfc1(gpr, f);
    c.lqc2(4, v);
    c.qmtc2(gpr, 3);
    c.vu0().mul(0b1111, 5, 4, Src::Bc(3, X));
    c.sqc2(5, out);
}

// ---------------------------------------------------------------------------
// Callees (real game code, so both machines take the same path and the same
// cycle cost through them).

/// `lqc2 vf3, a; lqc2 vf4, b; vadd.xyzw vf5, vf3, vf4; sqc2 vf5, out`.
#[inline(always)]
fn v_add_to(c: &mut Cpu, a: u32, b: u32, out: u32) {
    c.lqc2(3, a);
    c.lqc2(4, b);
    c.vu0().add(0b1111, 5, 3, Src::Vec(4));
    c.sqc2(5, out);
}

/// `lqc2 vf3, a; lqc2 vf4, b; vsub.xyzw vf5, vf3, vf4; sqc2 vf5, out`.
#[inline(always)]
fn v_sub_to(c: &mut Cpu, a: u32, b: u32, out: u32) {
    c.lqc2(3, a);
    c.lqc2(4, b);
    c.vu0().sub(0b1111, 5, 3, Src::Vec(4));
    c.sqc2(5, out);
}

/// World up (`0x4ff160`) and the side axis next to it (`0x4ff140`), the
/// statics the camera code addresses as `0x500000 - 0xea0 / - 0xec0`.
const AVOID_UP: u32 = 0x004f_f160;
const AVOID_SIDE: u32 = 0x004f_f140;
/// `CollSegment_ctor(seg, start, end, kind)` (0x32e100) and
/// `Nash_FindClosestContact(world, seg, out, ignore)` (0x336850).
const COLL_SEGMENT_CTOR: u32 = 0x0032_e100;
const NASH_FIND_CLOSEST_CONTACT: u32 = 0x0033_6850;
/// `GameCamera` fields of the collision avoidance.
const CAM_LOOK_AT: u32 = 0xe0;
const CAM_EYE: u32 = 0x100;
const CAM_CONTROLLER: u32 = 0xa8;
/// The collision lift along world up (f32), decayed per update.
const CAM_LIFT: u32 = 0x460;
/// The last contact's normal (vec4).
const CAM_CONTACT_NORMAL: u32 = 0x470;
const CAM_IGNORE: u32 = 0x480;
/// The script camera's last clear eye (vec4) and its two flags.
const CAM_SCRIPT_EYE: u32 = 0x490;
const CAM_SCRIPT_BLOCKED: u32 = 0x4a0;
const CAM_SCRIPT_RESET: u32 = 0x4a4;

/// `void GameCamera_AvoidCollision(GameCamera* cam)` (0x15ee00): keep the
/// eye out of the world.
///
/// The eye lifted by the collision lift (+0x460) is swept by a vertical
/// segment `±300 / s` along world up (s: the sine of the eye's elevation
/// seen from the look-at point, at least `gp-0x6c58`), pushed 50 to the
/// side of the view (the side opposite the last contact normal +0x470). On a
/// contact at fraction x (side d: the record's +0x18) the lift is corrected
/// with `e = 300/s · |2x − 1|`: by `max(0, 50/s − e)` when the half of the
/// segment and the side agree, else by `e + 50/s` (0 beyond 150); added
/// for d > 0, subtracted otherwise. The eye is then lifted, put back at
/// its distance from the look-at point, and the lift decays by
/// `gp-0x6c54` (0.97) per update.
///
/// With a script camera active (the controller at +0xa8), a segment from
/// the eye to 100 above the look-at point is tested too: on a hit the eye
/// goes back to the last clear one (+0x490) or, when +0x4a4 is set, to
/// 180 above and beside the look-at point; on the first blocked update it
/// moves 50 along the contact normal; when it ends up within 2 of the
/// look-at point or (nearly) straight above it, it is reset to 150 up and
/// 100 to the side. The eye is saved at +0x490 and +0x4a4 cleared.
///
/// Frame 0x400: the vector scratch at +0x00..+0x360 (the contact records
/// at +0x00 and +0x2a0, the segments at +0x110 and +0x1f0), `ra` at +0x370,
/// s0..s4 at +0x3c0, +0x3b0, +0x3a0, +0x390, +0x380, f20..f25 at +0x3d0..
pub fn game_camera_avoid_collision(c: &mut Cpu) {
    guest(c, |c| {
        // Block 0x15ee00: the sweep segment's geometry.
        c.cycles += 148;
        let frame = Frame::open(c, 0x400);
        c.g[A1][0] = c.lw(gp_7(c, -0x848));
        frame.save(c, S1, 0x3b0);
        c.g[V1][0] = 0x50_0000;
        frame.save(c, S2, 0x3a0);
        c.g[S1][0] = c.g[A0][0];
        frame.save_fpr(c, 25, 0x3f8);
        c.g[S2][0] = c.g[V1][0];
        frame.save_fpr(c, 23, 0x3e8);
        frame.save_fpr(c, 22, 0x3e0);
        frame.save_fpr(c, 21, 0x3d8);
        frame.save_fpr(c, 20, 0x3d0);
        frame.save(c, S0, 0x3c0);
        frame.save(c, S3, 0x390);
        frame.save(c, S4, 0x380);
        frame.save_ra(c, 0x370);
        frame.save_fpr(c, 24, 0x3f0);
        c.mtc1(0, 22); // f22 = 0
        let cam = r32(c, S1);
        c.g[V0][0] = c.lw(r32(c, A1).wrapping_add(0x84));
        c.lwc1(0, cam + CAM_LIFT);
        // s3: the collision world.
        c.g[S3][0] = c.lw(r32(c, V0).wrapping_add(0x20));
        vscale_q(c, A0, 0, AVOID_UP, sp_at(c, 0xa0));
        c.lwc1(3, gp_7(c, -0x6c58)); // the least elevation sine
        qcopy(c, sp_at(c, 0xa0), sp_at(c, 0x90));
        fconst(c, 23, 0x3f80_0000); // f23 = 1
                                    // The lifted eye, and the look-at point seen from it (+0x90).
        v_add_to(c, cam + CAM_EYE, sp_at(c, 0x90), sp_at(c, 0xa0));
        fconst(c, 4, 0x4396_0000); // 300
        qcopy(c, sp_at(c, 0xa0), sp_at(c, 0x80));
        c.mov_s(6, 23);
        // 50: the sideways push and the 50/s clearance, distances (not a
        // step; the tick-rate scan's 50.0 at 0x15ee9c).
        fconst(c, 5, 0x4248_0000); // 50
        v_sub_to(c, cam + CAM_LOOK_AT, sp_at(c, 0x80), sp_at(c, 0xa0));
        qcopy(c, sp_at(c, 0xa0), sp_at(c, 0x90));
        // Its length, and its horizontal length (z zeroed): the sine.
        v_length(c, sp_at(c, 0x90), A0, 0);
        c.swc1(22, sp_at(c, 0xa8));
        c.mul_s(0, 0, 0);
        v_length(c, sp_at(c, 0xa0), V0, 1);
        c.mul_s(2, 1, 1);
        v_sub_to(c, cam + CAM_LOOK_AT, cam + CAM_EYE, sp_at(c, 0xc0));
        c.lq(2, sp_at(c, 0xc0));
        c.add_s(2, 2, 0);
        c.sq(2, sp_at(c, 0xb0));
        c.sqrt_s(2, 2);
        // f25: the eye's distance from the look-at point.
        v_length(c, sp_at(c, 0xb0), V0, 25);
        c.div_s(1, 1, 2);
        c.lwc1(0, cam + CAM_LIFT);
        vscale_q(c, A0, 0, AVOID_UP, sp_at(c, 0xd0));
        qcopy(c, sp_at(c, 0xd0), sp_at(c, 0xc0));
        v_add_to(c, cam + CAM_EYE, sp_at(c, 0xc0), sp_at(c, 0xd0));
        c.max_s(1, 1, 3);
        qcopy(c, sp_at(c, 0xd0), sp_at(c, 0xb0));
        c.div_s(1, 23, 1);
        // f21 = 300 / s (half the segment), f20 = 50 / s.
        c.mul_s(21, 1, 4);
        vscale_q(c, A0, 21, AVOID_UP, sp_at(c, 0xd0));
        c.mul_s(20, 1, 5);
        qcopy(c, sp_at(c, 0xd0), sp_at(c, 0xc0));
        v_sub_to(c, sp_at(c, 0xb0), sp_at(c, 0xc0), sp_at(c, 0xe0));
        qcopy(c, sp_at(c, 0xe0), sp_at(c, 0xd0));
        v_add_to(c, sp_at(c, 0xb0), sp_at(c, 0xc0), sp_at(c, 0xf0));
        qcopy(c, sp_at(c, 0xf0), sp_at(c, 0xe0));
        // The side of the view, towards the last contact normal.
        v_cross(c, sp_at(c, 0x90), AVOID_UP, sp_at(c, 0x100));
        qcopy(c, sp_at(c, 0x100), sp_at(c, 0xf0));
        v_dot2(c, cam + CAM_CONTACT_NORMAL, sp_at(c, 0xf0));
        c.qmfc2(3, 4);
        c.mtc1(3, 0);
        c.c_lt_s(22, 0);
        if c.fcc() {
            c.cycles += 3;
            fconst(c, 6, 0xbf80_0000); // f6 = -1
        }
        c.mul_s(0, 6, 5);

        // Block 0x15f05c: build the segment and sweep it.
        c.cycles += 47;
        v_length(c, sp_at(c, 0xf0), V0, 1);
        fconst(c, 24, 0x3f00_0000); // 0.5
        c.g[S0][0] = sx(sp_at(c, 0x110));
        c.g[A2][0] = sx(sp_at(c, 0x1c0));
        c.g[A1][0] = sx(sp_at(c, 0x100));
        c.div_s(0, 0, 1);
        c.g[S4][0] = c.g[A2][0];
        vscale_q(c, V0, 0, sp_at(c, 0xf0), sp_at(c, 0xf0));
        c.g[A0][0] = c.g[S0][0];
        v_add_to(c, sp_at(c, 0xe0), sp_at(c, 0xf0), sp_at(c, 0x1c0));
        c.mov_s(12, 24);
        c.lq(2, sp_at(c, 0x1c0));
        c.g[A3][0] = 2;
        c.sq(2, sp_at(c, 0x100));
        v_add_to(c, sp_at(c, 0xd0), sp_at(c, 0xf0), sp_at(c, 0x1d0));
        qcopy(c, sp_at(c, 0x1d0), sp_at(c, 0x1c0));
        call_ptr(c, COLL_SEGMENT_CTOR, 0x0015_f0f4)?;
        c.g[A0][0] = c.g[S3][0];
        c.g[A1][0] = c.g[S0][0];
        c.g[A2][0] = c.g[SP][0];
        c.g[A3][0] = sx(cam + CAM_IGNORE);
        call_ptr(c, NASH_FIND_CLOSEST_CONTACT, 0x0015_f108)?;
        // f0: the contact's fraction along the segment (-1: none).
        c.c_lt_s(22, 0);
        if !c.fcc() {
            c.lwc1(0, cam + CAM_LIFT);
        } else {
            avoid_collision_correct_lift(c, cam);
        }

        // Block 0x15f1e8: lift the eye, keep its distance, decay the lift.
        c.cycles += 48;
        vscale_q(c, V0, 0, AVOID_UP, sp_at(c, 0x1c0));
        c.lwc1(1, gp_7(c, -0x6c54)); // 0.97
                                     // The lift decays by this factor per update: at another rate the
                                     // same share per unit of wall-clock time (`k^(60/rate)`); unchanged
                                     // at 60.
        if crate::tick::rate(c) != 60 {
            let k = keep_per_tick(c, FpuF32(c.f[1]));
            c.f[1] = k.0;
        }
        qcopy(c, sp_at(c, 0x1c0), sp_at(c, 0x100));
        v_add_to(c, cam + CAM_EYE, sp_at(c, 0x100), cam + CAM_EYE);
        v_sub_to(c, cam + CAM_LOOK_AT, cam + CAM_EYE, sp_at(c, 0x1c0));
        qcopy(c, sp_at(c, 0x1c0), sp_at(c, 0x100));
        v_length(c, sp_at(c, 0x100), V1, 0);
        c.div_s(0, 25, 0);
        vscale_q(c, V0, 0, sp_at(c, 0x100), sp_at(c, 0x100));
        v_sub_to(c, cam + CAM_LOOK_AT, sp_at(c, 0x100), sp_at(c, 0x1d0));
        c.lwc1(0, cam + CAM_LIFT);
        c.lq(2, sp_at(c, 0x1d0));
        c.mul_s(0, 0, 1);
        c.g[A0][0] = c.lw(cam + CAM_CONTROLLER);
        c.sq(2, cam + CAM_EYE);
        c.sq(2, sp_at(c, 0x1c0));
        c.swc1(0, cam + CAM_LIFT);
        Callee {
            addr: 0x0015_d020,
            f: ee::s01::ChaseCamController_IsScriptCameraActive,
        }
        .call(c, 0x0015_f2a0)?;
        c.g[S0][0] = sx(sp_at(c, 0x1f0));
        if c.g[V0][0] == 0 {
            c.cycles += 1;
            c.sw(cam + CAM_SCRIPT_BLOCKED, 0);
        } else {
            avoid_collision_script(c, cam)?;
        }

        // Block 0x15f52c.
        c.cycles += 15;
        c.sw(cam + CAM_SCRIPT_RESET, 0);
        frame.restore(c, S0, 0x3c0);
        frame.restore(c, S1, 0x3b0);
        frame.restore(c, S2, 0x3a0);
        frame.restore(c, S3, 0x390);
        frame.restore(c, S4, 0x380);
        frame.restore_ra(c, 0x370);
        frame.restore_fpr(c, 25, 0x3f8);
        frame.restore_fpr(c, 24, 0x3f0);
        frame.restore_fpr(c, 23, 0x3e8);
        frame.restore_fpr(c, 22, 0x3e0);
        frame.restore_fpr(c, 21, 0x3d8);
        frame.restore_fpr(c, 20, 0x3d0);
        frame.close(c);
        Ok(())
    })
}

/// [`game_camera_avoid_collision`]'s lift correction on a contact (blocks
/// 0x15f114..0x15f1d8): f0 the fraction x, f1 = the contact record's +0x18
/// (which side), f21 = 300/s, f20 = 50/s, f22 = 0, f23 = 1, f24 = 0.5.
/// Stores the lift and the contact normal; leaves the lift in f0.
fn avoid_collision_correct_lift(c: &mut Cpu, cam: u32) {
    c.cycles += 4;
    c.c_lt_s(24, 0);
    let far_half = c.fcc(); // 0.5 < x
    c.lwc1(1, sp_at(c, 0x18));
    c.cycles += 5;
    c.add_s(0, 0, 0);
    c.c_lt_s(22, 1);
    if far_half {
        c.sub_s(0, 0, 23); // 2x - 1
    } else {
        c.sub_s(0, 23, 0); // 1 - 2x
    }
    let positive = c.fcc(); // 0 < side
    c.mul_s(0, 21, 0); // e
                       // The amount: max(0, 50/s - e) when the half and the side agree (far
                       // half and positive side, or near half and the other), else e + 50/s
                       // (0 beyond 150). Added on the positive side, subtracted on the other.
    let raise_rest = far_half == positive;
    let raise = positive;
    if raise_rest {
        c.cycles += 4;
        c.c_lt_s(0, 20);
        let short = c.fcc();
        c.mov_s(1, 22);
        if short {
            c.cycles += 1;
            c.sub_s(1, 20, 0);
        }
    } else {
        c.cycles += 7;
        c.add_s(1, 0, 20);
        fconst(c, 0, 0x4316_0000); // 150
        c.c_lt_s(0, 1);
        let beyond = c.fcc();
        if beyond {
            c.mov_s(1, 22);
        }
        if !raise && !beyond {
            // (the far-half drop loads the lift in its own block)
            c.cycles += 1;
        }
    }
    if raise {
        c.cycles += 3;
        c.lwc1(0, cam + CAM_LIFT);
        c.add_s(0, 0, 1);
    } else {
        c.cycles += 1;
        c.lwc1(0, cam + CAM_LIFT);
        c.cycles += 1;
        c.sub_s(0, 0, 1);
    }
    c.cycles += 4;
    c.swc1(0, cam + CAM_LIFT);
    c.lq(2, sp_at(c, 0x10));
    c.sq(2, cam + CAM_CONTACT_NORMAL);
    c.lwc1(0, cam + CAM_LIFT);
}

/// [`game_camera_avoid_collision`] with a script camera active (blocks
/// 0x15f2b0..0x15f528): keep the eye clear of the line to the look-at point.
fn avoid_collision_script(c: &mut Cpu, cam: u32) -> Flow {
    c.cycles += 36;
    fconst(c, 0, 0x42c8_0000); // 100
    vscale_q(c, V0, 0, AVOID_UP, sp_at(c, 0x1e0));
    fconst(c, 12, 0x3f00_0000);
    c.lq(2, sp_at(c, 0x1e0));
    c.g[A2][0] = sx(sp_at(c, 0x1d0));
    c.g[A1][0] = c.g[S4][0];
    c.g[A0][0] = c.g[S0][0];
    c.sq(2, sp_at(c, 0x1d0));
    c.g[A3][0] = 2;
    v_add_to(c, cam + CAM_LOOK_AT, sp_at(c, 0x1d0), sp_at(c, 0x1e0));
    c.lq(V1, cam + CAM_EYE);
    c.lq(2, sp_at(c, 0x1e0));
    c.sq(V1, sp_at(c, 0x1d0));
    c.sq(2, sp_at(c, 0x1c0));
    call_ptr(c, COLL_SEGMENT_CTOR, 0x0015_f308)?;
    c.g[V1][0] = c.lw(gp_7(c, -0x848));
    c.g[A1][0] = c.g[S0][0];
    c.g[A2][0] = sx(sp_at(c, 0x2a0));
    c.g[A3][0] = 0;
    c.g[V0][0] = c.lw(r32(c, V1).wrapping_add(0x84));
    c.g[A0][0] = c.lw(r32(c, V0).wrapping_add(0x20));
    call_ptr(c, NASH_FIND_CLOSEST_CONTACT, 0x0015_f324)?;
    c.mtc1(0, 1);
    c.c_lt_s(1, 0);
    // Whether the closing `lq v0, eye` is still to come (+1 cycle).
    let mut load_eye = true;
    if !c.fcc() {
        c.sw(cam + CAM_SCRIPT_BLOCKED, 0);
    } else {
        // Blocked: back to the last clear eye, or above and beside the
        // look-at point.
        c.cycles += 3;
        c.g[V0][0] = c.lw(cam + CAM_SCRIPT_RESET);
        if c.g[V0][0] == 0 {
            c.lq(2, cam + CAM_SCRIPT_EYE);
            c.cycles += 1;
            c.sq(2, cam + CAM_EYE);
        } else {
            c.cycles += 32;
            fconst(c, 0, 0x4334_0000); // 180
            vscale_q(c, V1, 0, AVOID_UP, sp_at(c, 0x340));
            qcopy(c, sp_at(c, 0x340), sp_at(c, 0x330));
            v_add_to(c, cam + CAM_LOOK_AT, sp_at(c, 0x330), sp_at(c, 0x340));
            qcopy(c, sp_at(c, 0x340), sp_at(c, 0x320));
            c.g[V0][0] = sx(AVOID_SIDE);
            vscale_q(c, V1, 0, AVOID_SIDE, sp_at(c, 0x350));
            qcopy(c, sp_at(c, 0x350), sp_at(c, 0x340));
            v_add_to(c, sp_at(c, 0x320), sp_at(c, 0x340), sp_at(c, 0x350));
            c.lq(2, sp_at(c, 0x350));
            c.sq(2, cam + CAM_EYE);
            c.sq(2, sp_at(c, 0x1e0));
        }
        // The first blocked update moves 50 along the contact normal.
        c.cycles += 3;
        let was_blocked = c.lw(cam + CAM_SCRIPT_BLOCKED);
        c.g[V0][0] = 1;
        if was_blocked == 0 {
            c.cycles += 14;
            // 50 units along the contact normal, once on the first blocked
            // update: a distance, not a step (0x15f3d4).
            fconst(c, 0, 0x4248_0000); // 50
            vscale_q(c, V1, 0, sp_at(c, 0x2b0), sp_at(c, 0x320));
            qcopy(c, sp_at(c, 0x320), sp_at(c, 0x1e0));
            v_add_to(c, cam + CAM_EYE, sp_at(c, 0x1e0), cam + CAM_EYE);
            c.g[V0][0] = 1;
        }
        c.cycles += 23;
        fconst(c, 1, 0x4000_0000); // 2
        c.sw(cam + CAM_SCRIPT_BLOCKED, c.g[V0][0]);
        v_sub_to(c, cam + CAM_LOOK_AT, cam + CAM_EYE, sp_at(c, 0x320));
        qcopy(c, sp_at(c, 0x320), sp_at(c, 0x1e0));
        v_length(c, sp_at(c, 0x1e0), V1, 0);
        c.c_lt_s(0, 1);
        let too_close = c.fcc();
        c.lwc1(0, sp_at(c, 0x1e0));
        let reset = too_close || {
            c.cycles += 7;
            fconst(c, 1, 0x3f80_0000);
            c.abs_s(0, 0);
            c.c_lt_s(0, 1);
            let x_small = c.fcc();
            c.lwc1(0, sp_at(c, 0x1e4));
            x_small && {
                c.cycles += 5;
                c.abs_s(0, 0);
                c.c_lt_s(0, 1);
                if !c.fcc() {
                    c.lq(2, cam + CAM_EYE);
                    load_eye = false;
                }
                c.fcc()
            }
        };
        if reset {
            // 150 above and 100 beside the look-at point.
            c.cycles += 33;
            fconst(c, 0, 0x4316_0000); // 150
            vscale_q(c, V0, 0, AVOID_UP, sp_at(c, 0x350));
            fconst(c, 1, 0x42c8_0000); // 100
            qcopy(c, sp_at(c, 0x350), sp_at(c, 0x340));
            v_add_to(c, cam + CAM_LOOK_AT, sp_at(c, 0x340), sp_at(c, 0x350));
            qcopy(c, sp_at(c, 0x350), sp_at(c, 0x330));
            c.g[V0][0] = sx(AVOID_SIDE);
            vscale_q(c, V1, 1, AVOID_SIDE, sp_at(c, 0x360));
            qcopy(c, sp_at(c, 0x360), sp_at(c, 0x350));
            v_add_to(c, sp_at(c, 0x330), sp_at(c, 0x350), sp_at(c, 0x360));
            c.lq(2, sp_at(c, 0x360));
            c.sq(2, cam + CAM_EYE);
            c.sq(2, sp_at(c, 0x320));
        }
    }
    if load_eye {
        c.cycles += 1;
        c.lq(2, cam + CAM_EYE);
    }
    c.cycles += 2;
    c.sq(2, cam + CAM_SCRIPT_EYE);
    Ok(())
}

// ---------------------------------------------------------------------------
// Chase-camera algorithms.

/// `void MidLeftChaseCameraAlgorithm_ResetForRider(algo, int rider)` (0x168f60).
pub fn mid_left_chase_camera_reset_for_rider(c: &mut Cpu) {
    guest(c, |c| {
        chase_reset_for_rider(c, 0x0016_8f60, BackHeight::Gp(-0x654c))
    })
}

// ---------------------------------------------------------------------------
// Chase camera.

// ---------------------------------------------------------------------------
// `ChaseCamController_BeginScriptCamera` (0x00161fa0).
//
// `void ChaseCamController::BeginScriptCamera(self, int state)`: latch the
// new script-camera state and install the matching algorithm.

// ---------------------------------------------------------------------------
// Camera.

// ---------------------------------------------------------------------------
// Cameras, codec and audio.

/// `GameCamera_ctor(self, owner)` (0x0015dc70): build the in-race camera: a
/// camera base, the default 3-chase algorithm, a manual camera controller, a
/// chase-cam controller and a script-cam controller, and reset the state.
pub fn game_camera_ctor(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 69;
        let frame = Frame::open(c, 0x30);
        frame.save(c, S0, 0x20);
        c.g[S0][0] = c.g[A0][0];
        frame.save(c, S1, 0x10);
        frame.save_ra(c, 0);
        let this = c.g[S0][0];
        c.g[S1][0] = c.g[A1][0];

        c.g[A1][0] = c.g[S1][0];
        Callee {
            addr: 0x0015_d698,
            f: ee::s01::CameraBase_ctor,
        }
        .call(c, 0x0015_dc8c)?;

        // The camera's default algorithm.
        c.g[A0][0] = sx((this as u32).wrapping_add(0xc0));
        c.g[V1][0] = sx(0x0045_b888);
        sw_2(c, this, 0x90, c.g[V1][0]);
        call_ptr(c, 0x0017_6d68, 0x0015_dca0)?;

        // A manual controller.
        c.g[A0][0] = 0x20;
        c.g[A1][0] = sx(0x0045_b748);
        c.g[A2][0] = 0;
        c.g[A3][0] = 0;
        call_ptr(c, 0x0031_7d70, 0x0015_dcb8)?;
        c.g[A0][0] = c.g[V0][0];
        c.g[A1][0] = this;
        Callee {
            addr: 0x0015_cd80,
            f: ee::s01::ManualCamController_ctor,
        }
        .call(c, 0x0015_dcc4)?;
        c.g[A0][0] = 0x44;
        c.g[A1][0] = sx(0x0045_b760);
        c.g[A2][0] = 0;
        c.g[A3][0] = 0;
        sw_2(c, this, 0xa4, c.g[V0][0]);
        call_ptr(c, 0x0031_7d70, 0x0015_dce0)?;

        // A chase-cam controller.
        c.g[A0][0] = c.g[V0][0];
        c.g[A1][0] = c.g[S1][0];
        c.g[A2][0] = this;
        Callee {
            addr: 0x0016_19a8,
            f: ee::s01::ChaseCamController_ctor,
        }
        .call(c, 0x0015_dcf0)?;
        c.g[A0][0] = 0x20;
        c.g[A1][0] = sx(0x0045_b778);
        c.g[A2][0] = 0;
        c.g[A3][0] = 0;
        sw_2(c, this, 0xa8, c.g[V0][0]);
        call_ptr(c, 0x0031_7d70, 0x0015_dd0c)?;

        // A script-cam controller.
        c.g[A0][0] = c.g[V0][0];
        c.g[A1][0] = c.g[S1][0];
        c.g[A2][0] = this;
        call_ptr(c, 0x0016_8fe8, 0x0015_dd1c)?;

        c.g[V1][0] = 0xffff_ffff_ffff_ffff;
        sw_2(c, this, 0xac, c.g[V0][0]);
        sw_2(c, this, 0xb0, c.g[V1][0]);
        sw_2(c, this, 0xb4, 0);
        sw_2(c, this, 0x454, 0);
        sw_2(c, this, 0x458, 0);
        sw_2(c, this, 0x45c, 0);
        sw_2(c, this, 0x450, 0);
        c.g[V0][0] = this;
        sw_2(c, this, 0x460, 0);
        c.g[A0][0] = sx(0x004f_f160);
        c.g[A1][0] = sx(0x004f_f130);
        c.g[A2][0] = 1;
        frame.restore(c, S1, 0x10);
        c.lq(3, c.g[A0][0] as u32);
        frame.restore_ra(c, 0);
        c.sq(3, (this as u32).wrapping_add(0x470));
        c.lq(4, c.g[A1][0] as u32);
        sw_2(c, this, 0x4a4, c.g[A2][0]);
        c.sq(4, (this as u32).wrapping_add(0x490));
        sw_2(c, this, 0x4a0, 0);
        frame.restore(c, S0, 0x20);
        frame.close(c);
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// Camera shake.

pub(crate) mod chase_view {}

pub(crate) mod shake {}

// ---------------------------------------- ChaseCameraAlgorithm_RotateByPitch

// ---------------------------------------------------------------------------
// ChaseCameraAlgorithm_ApplyShake

// ---------------------------------------------------------------------------
// ChaseCameraAlgorithm_GatherRiderState (0x162568).

/// `vf4.w = vf3 . vf(b)` (xyz), the compiler's VU0 dot-product idiom
/// (`vf6.w` as the 1.0 multiplier through ACC).
#[inline]
pub(crate) fn vu0_dot3(c: &mut Cpu, b: u8) {
    c.vu0().add(0b1000, 6, 0, Src::Bc(0, W));
    c.vu0().mul(0b1111, 4, 3, Src::Vec(b));
    c.vu0().adda(0b1000, 4, Src::Bc(4, Y));
    c.vu0().madda(0b1000, 6, Src::Bc(4, Z));
    c.vu0().madd(0b1000, 4, 6, Src::Bc(4, W));
}

/// `|v|` of the vector at `addr` into Q (`sqrt Q, vf4.w`), then `cfc2 rt, Q`
/// and `mtc1 rt, f`.
#[inline]
pub(crate) fn vu0_length(c: &mut Cpu, addr: u32, f: usize) {
    c.lqc2(3, addr);
    vu0_dot3(c, 3);
    c.vu0().sqrt(4, 0);
    c.vu0().waitq();
    c.cfc2(2, 22);
    c.mtc1(2, f);
}

// ---------------------------------------------------------------------------
// ChaseCameraAlgorithm_UpdateChaseHeading (0x162c78).

pub(crate) mod chase {

    /// The rider/model object (first word the vtable; +4 the rider).
    pub const RIG: u32 = 0x30;

    /// `vec4` smoothed chase heading.
    pub const HEADING: u32 = 0x80;

    /// `vec4` last valid look direction from the rig.
    pub const LAST_DIR: u32 = 0x1c0;

    /// The heading-angle PID filter (`sHist`): `a[5]` measured angles,
    /// `b[5]` filtered values (+0x14), `c[5]` errors (+0x28), `idx` (+0x3c),
    /// gains `k0`, `k1`, `k2` (+0x40/+0x44/+0x48).
    pub const HIST: u32 = 0x340;

    pub const H_B: u32 = 0x14;

    pub const H_C: u32 = 0x28;

    pub const H_IDX: u32 = 0x3c;

    pub const H_K0: u32 = 0x40;

    pub const H_K1: u32 = 0x44;

    pub const H_K2: u32 = 0x48;

    /// Rider state word (in the rider at rig+4); states 0xb..0xd slow the
    /// heading follow (double square root of the blend).
    pub const RIDER_STATE: u32 = 0x434;
}

pub(crate) mod chase_info {

    /// `vec4` travel direction (scaled by 1/speed).
    pub const DIR: u32 = 0x20;

    /// `vec4` output: the normalised heading.
    pub const OUT: u32 = 0x30;

    /// Speed (m/s).
    pub const SPEED: u32 = 0x44;
}

pub(crate) mod chase_lit {

    /// 27.78 m/s (100 km/h): below this the heading is left alone.
    pub const MIN_SPEED: i32 = -0x6ae0;

    /// 0.001: shorter vector products give an angle of 0.
    pub const MIN_LEN: i32 = -0x6adc;

    /// pi/2 (acos = pi/2 - asin).
    pub const HALF_PI: i32 = -0x6ad8;

    /// 0.1908 rad dead zone subtracted from the heading error.
    pub const DEAD_ZONE: i32 = -0x6ad4;

    /// 2.52: scale of the filtered angle before clamping to [0, 1].
    pub const ANGLE_SCALE: i32 = -0x6ad0;

    /// Blend `s = (1 - clamp) * 0.0395 + 0.9555`.
    pub const BLEND_RANGE: i32 = -0x6acc;

    pub const BLEND_BASE: i32 = -0x6ac8;
}

/// gp-relative address `gp + off`.
#[inline(always)]
pub(crate) fn gp_at(c: &Cpu, off: i32) -> u32 {
    r32(c, GP).wrapping_add(off as u32)
}

/// `vf4.x = a . b` (four lanes) as the original's VU0 macro sequence
/// leaves it: vf3 = a, vf5 = b, vf6.x = 1, ACC.x scratch.
pub(crate) fn vu_dot4(c: &mut Cpu, a: u32, b: u32) {
    c.lqc2(3, a);
    c.lqc2(5, b);
    vu_dot4_regs(c, 5);
}

/// The dot product of vf3 with vf`b` into vf4.x.
pub(crate) fn vu_dot4_regs(c: &mut Cpu, b: u8) {
    c.vu0().add(0b1000, 6, 0, Src::Bc(0, W));
    c.vu0().mul(0b1111, 4, 3, Src::Vec(b));
    c.vu0().adda(0b1000, 4, Src::Bc(4, Y));
    c.vu0().madda(0b1000, 6, Src::Bc(4, Z));
    c.vu0().madd(0b1000, 4, 6, Src::Bc(4, W));
}

/// `vf5 = vf4 * s` with `s` from FPU register `f` (through v1/vf3), stored
/// to `tmp` and copied (via v0) to `dst`, as the original's inlined
/// vector-scale does.
pub(crate) fn vu_scale_to(c: &mut Cpu, f: usize, src: u32, tmp: u32, dst: u32) {
    c.mfc1(3, f);
    c.lqc2(4, src);
    c.qmtc2(3, 3);
    c.vu0().mul(0b1111, 5, 4, Src::Bc(3, X));
    c.sqc2(5, tmp);
    c.lq(2, tmp);
    c.sq(2, dst);
}

/// `void ChaseCameraAlgorithm_UpdateChaseHeading(ChaseCameraAlgorithm *this,
/// ChaseInfo *info)` (0x162c78): above 100 km/h, measure the angle between
/// the smoothed heading and the rig's look direction (virtual call at
/// vtable +0x18; a near-zero direction keeps the last one), run it through
/// the heading PID filter (5-entry history at +0x340), and blend the heading
/// toward the travel direction by the filtered blend factor (slower in rider
/// states 0xb..0xd). Always writes the normalised heading to `info->out`.
pub fn chase_camera_update_chase_heading(c: &mut Cpu) {
    use chase::*;
    use chase_info::*;
    use chase_lit::*;
    guest(c, |c| {
        c.cycles += 11;
        let frame = Frame::open(c, 0xb0);
        c.lwc1(1, gp_at(c, MIN_SPEED));
        frame.save(c, S0, 0xa0);
        frame.save(c, S1, 0x90);
        frame.save_ra(c, 0x80);
        c.g[S1][0] = c.g[A1][0];
        let info = r32(c, S1);
        c.lwc1(0, info.wrapping_add(SPEED));
        c.c_lt_s(1, 0);
        let fast = c.fcc();
        c.g[S0][0] = c.g[A0][0];
        let this = r32(c, S0);
        if !fast {
            // Slow: keep the heading as it is.
            c.cycles += 1;
            c.lq(2, this.wrapping_add(HEADING));
        } else {
            update_heading(c, frame, this, info)?;
        }

        // Normalise the heading (v0) into info->out.
        c.cycles += 25;
        let tmp = frame.at(c, 0);
        c.sq(2, tmp);
        c.lqc2(3, tmp);
        vu_dot4_regs(c, 3);
        c.vu0().sqrt(4, 0);
        c.vu0().waitq();
        c.cfc2(2, 22);
        c.mtc1(2, 0);
        frame.restore(c, S0, 0xa0);
        c.mfc1(3, 0);
        c.qmtc2(3, 3);
        c.vu0().div(0, 3, 3, 0);
        let tmp = frame.at(c, 0);
        c.lqc2(4, tmp);
        c.vu0().waitq();
        c.vu0().mul(0b1111, 5, 4, Src::Q);
        c.sqc2(5, tmp);
        frame.restore_ra(c, 0x80);
        c.lq(2, tmp);
        c.sq(2, info.wrapping_add(OUT));
        frame.restore(c, S1, 0x90);
        frame.close(c);
        Ok(())
    })
}

/// The fast path of [`chase_camera_update_chase_heading`]: leaves the new
/// heading in v0 (and at `this->heading`).
pub(crate) fn update_heading(c: &mut Cpu, frame: Frame, this: u32, info: u32) -> crate::call::Flow {
    use chase::*;
    use chase_info::*;
    use chase_lit::*;
    // The rig's look direction (virtual, vtable slot +0x18) into sp+0x10.
    c.cycles += 22;
    let rig = Addr(this.wrapping_add(RIG)).lw(c);
    c.g[A2][0] = rig;
    c.g[A0][0] = sx(frame.at(c, 0x10));
    c.g[V0][0] = Addr(rig as u32).lw(c);
    let vt = c.g[V0][0] as u32;
    c.g[A1][0] = Addr(vt.wrapping_add(0x18)).lh(c);
    c.g[V1][0] = Addr(vt.wrapping_add(0x1c)).lw(c);
    c.g[A1][0] = sx((rig as u32).wrapping_add(c.g[A1][0] as u32));
    let method = c.g[V1][0] as u32;
    call_ptr(c, method, 0x0016_2cc0)?;
    c.g[AT][0] = 0x3f80_0000;
    c.mtc1(1, 4);
    let dir = frame.at(c, 0x10);
    vu_dot4(c, dir, dir);
    c.qmfc2(2, 4);
    c.mtc1(2, 0);
    c.c_lt_s(0, 4);
    let short = c.fcc();
    c.lq(2, dir);
    if short {
        // A near-zero direction: reuse the last one.
        c.cycles += 3;
        c.lq(2, this.wrapping_add(LAST_DIR));
        c.sq(2, dir);
        c.lq(2, dir);
    }

    // The angle between the heading and the direction (acos via pi/2 - asin).
    c.cycles += 25;
    c.lwc1(2, gp_at(c, MIN_LEN));
    c.sq(2, this.wrapping_add(LAST_DIR));
    vu_dot4(c, this.wrapping_add(HEADING), this.wrapping_add(HEADING));
    c.qmfc2(3, 4);
    c.mtc1(3, 0);
    vu_dot4(c, this.wrapping_add(LAST_DIR), this.wrapping_add(LAST_DIR));
    c.qmfc2(2, 4);
    c.mtc1(2, 1);
    c.mul_s(0, 0, 1);
    c.sqrt_s(3, 0);
    c.c_lt_s(3, 2);
    if c.fcc() {
        c.cycles += 3;
        c.mtc1(0, 7);
    } else {
        c.cycles += 16;
        vu_dot4(c, this.wrapping_add(HEADING), this.wrapping_add(LAST_DIR));
        c.qmfc2(2, 4);
        c.mtc1(2, 0);
        c.g[AT][0] = 0xffff_ffff_bf80_0000;
        c.mtc1(1, 1);
        c.div_s(0, 0, 3);
        c.c_le_s(1, 0);
        let in_range = c.fcc();
        c.mov_s(12, 1);
        if in_range {
            c.cycles += 1;
            c.min_s(12, 0, 4);
        }
        c.cycles += 5;
        call_ptr(c, 0x0031_c128, 0x0016_2dc4)?; // Math_Asin(clamped cos)
        c.lwc1(1, gp_at(c, HALF_PI));
        c.sub_s(7, 1, 0);
    }
    c.g[V0][0] = Addr(this.wrapping_add(HIST + H_IDX)).lw(c);

    // ang = max(ang - dead zone, 0); prev = b[(idx + 4) % 5].
    c.cycles += 4;
    c.g[V1][0] = 5;
    c.lwc1(1, gp_at(c, DEAD_ZONE));
    c.cycles += 16;
    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(4));
    c.mtc1(0, 0);
    c.div(0, V0, V1);
    c.sub_s(7, 7, 1);
    c.g[V0][0] = 5;
    let errs = this.wrapping_add(HIST + H_C);
    c.g[T0][0] = sx(errs);
    c.mov_s(2, 0);
    c.max_s(7, 7, 0);
    let hist = this.wrapping_add(HIST);
    c.g[A3][0] = sx(hist);
    c.g[V0][0] = c.g[T0][0];
    c.g[V1][0] = 4;
    c.g[A0][0] = sx(this.wrapping_add((c.hi[0] as u32) << 2));
    c.lwc1(4, (c.g[A0][0] as u32).wrapping_add(HIST + H_B));
    c.sub_s(3, 7, 4);

    // sum = c[0] + ... + c[4] (f2).
    loop {
        c.cycles += 7;
        c.lwc1(0, c.g[V0][0] as u32);
        c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_sub(1));
        c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(4));
        let more = (c.g[V1][0] as i64) >= 0;
        c.add_s(2, 2, 0);
        if !more {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, 0x0016_2e20);
        }
    }

    // val = prev + d*k0 + sum*k1 + (a[p2] - ang)*k2; store a/b/c[idx];
    // idx = (idx + 1) % 5; blend s from val.
    c.cycles += 4;
    c.g[A0][0] = Addr(hist.wrapping_add(H_IDX)).lw(c);
    c.g[A1][0] = 5;
    c.cycles += 52;
    c.g[A2][0] = 5;
    c.g[V0][0] = sx((c.g[A0][0] as u32).wrapping_add(4));
    c.lwc1(0, hist.wrapping_add(H_K0));
    c.div(0, V0, A1);
    c.lwc1(1, hist.wrapping_add(H_K1));
    c.mul_s(0, 3, 0);
    c.g[A0][0] = sx((c.g[A0][0] as u32) << 2);
    c.mul_s(1, 2, 1);
    c.lwc1(3, hist.wrapping_add(H_K2));
    c.g[A0][0] = sx(hist.wrapping_add(c.g[A0][0] as u32));
    c.lwc1(6, gp_at(c, ANGLE_SCALE));
    c.add_s(0, 4, 0);
    c.g[AT][0] = 0x3f80_0000;
    c.mtc1(1, 8);
    c.mtc1(0, 2);
    c.lwc1(4, gp_at(c, BLEND_RANGE));
    c.add_s(0, 0, 1);
    c.lwc1(5, gp_at(c, BLEND_BASE));
    c.g[V1][0] = sx(hist.wrapping_add((c.hi[0] as u32) << 2));
    c.lwc1(1, c.g[V1][0] as u32);
    c.swc1(7, c.g[A0][0] as u32);
    c.sub_s(1, 1, 7);
    c.g[V0][0] = Addr(hist.wrapping_add(H_IDX)).lw(c);
    c.mul_s(1, 1, 3);
    c.g[V0][0] = sx(hist.wrapping_add((c.g[V0][0] as u32) << 2));
    c.add_s(0, 0, 1);
    c.swc1(0, (c.g[V0][0] as u32).wrapping_add(H_B));
    c.sub_s(1, 7, 0);
    c.mul_s(0, 0, 6);
    c.g[V0][0] = Addr(hist.wrapping_add(H_IDX)).lw(c);
    c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
    c.min_s(0, 0, 8);
    c.g[V0][0] = sx(errs.wrapping_add(c.g[V0][0] as u32));
    c.max_s(0, 0, 2);
    c.swc1(1, c.g[V0][0] as u32);
    c.sub_s(0, 8, 0);
    c.g[V0][0] = Addr(hist.wrapping_add(H_IDX)).lw(c);
    c.mul_s(0, 0, 4);
    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(1));
    c.div(0, V0, A1);
    c.g[A0][0] = c.hi[0];
    Addr(hist.wrapping_add(H_IDX)).sw(c, c.g[A0][0]);
    c.g[V1][0] = Addr(this.wrapping_add(RIG)).lw(c);
    c.g[A0][0] = Addr((c.g[V1][0] as u32).wrapping_add(4)).lw(c);
    c.g[V0][0] = Addr((c.g[A0][0] as u32).wrapping_add(RIDER_STATE)).lw(c);
    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0xb));
    c.g[V0][0] = (c.g[V0][0] < 3) as u64;
    let slow_state = c.g[V0][0] != 0;
    c.add_s(2, 0, 5);
    if slow_state {
        c.cycles += 2;
        c.sqrt_s(0, 2);
        c.sqrt_s(2, 0);
    }

    // The filter and state-specific fourth root determine the final retained
    // share. Preserve the original FPU sequence at 60; at other rates keep
    // that effective retention per 1/60 second.
    let hz = crate::tick::rate(c);
    if hz != 60 {
        c.f[2] = f32::from_bits(c.f[2]).powf(60.0 / hz as f32).to_bits();
    }

    // heading = dir * (1/speed) * (1 - s) + heading * s.
    c.cycles += 32;
    c.lwc1(0, info.wrapping_add(SPEED));
    c.sub_s(1, 8, 2);
    c.div_s(0, 8, 0);
    let (t20, t30) = (frame.at(c, 0x20), frame.at(c, 0x30));
    vu_scale_to(c, 0, info.wrapping_add(DIR), t30, t20);
    let (t50, t60, t70) = (frame.at(c, 0x50), frame.at(c, 0x60), frame.at(c, 0x70));
    vu_scale_to(c, 2, this.wrapping_add(HEADING), t60, t50);
    vu_scale_to(c, 1, t20, t70, t60);
    c.lqc2(3, t50);
    c.lqc2(4, t60);
    c.vu0().add(0b1111, 5, 3, Src::Vec(4));
    c.sqc2(5, t70);
    c.lq(2, t70);
    c.sq(2, this.wrapping_add(HEADING));
    let t40 = frame.at(c, 0x40);
    c.sq(2, t40);
    Ok(())
}

// ---------------------------------------------- GameCamera_UpdateStreamView

// ---------------------------------------------------------------------------
// cWorldCache_StreamerSetView (0x3a9658)

// -- 0x00166530 ChaseCameraAlgorithm_CheckDistanceReset_Wrapper --------------

// ---------------------------------------------------------------------------
// RiderCameraTarget_v23 (0x15f780)

// -------------------------------------------------- GameCamera_ComputeView

// ----------------------------------------------- CameraWobble_UpdateTarget

#[allow(
    unreachable_code,
    unused_assignments,
    unused_labels,
    unused_mut,
    unused_variables
)]
// At install the orchestrator switches this to the generated twin; until
// then the unwind form (not built for staging) has no name for it.

// The store tables below copy the generated body's stores in the order it
// makes them, with the registers it leaves; `CsiLoc` and `CsiSrc` are the
// address and value forms.

// Stores before the call (CSI_PRE) and after it (CSI_POST), in order.

// ---------------------------------------------------------------------------
// The chase camera algorithm destructors (0x160478, 0x1607a0, 0x160bb8,
// 0x1616e8). Each stores its own vtable at `+0x10` of `self`, then runs the
// base `ChaseCameraAlgorithm_dtor(self, flags)` with `flags` passed through.

// ---------------------------------------------------------------------------
// The camera algorithm base destructors (0x167de8 `CameraAlgorithm_dtor`,
// 0x167ea0 `ManualCamAlgoBase_dtor`). Store the base vtable at `+0x10`, then
// `delete self` (operator_delete) when bit 0 of `flags` is set.

// ---------------------------------------------------------------------------
// `ChaseCamController_RestoreDefaultAlgorithm` (0x162290).
//
// `void ChaseCamController_RestoreDefaultAlgorithm(Ctrl* c)`: set the
// controller's algorithm back to the one stored at `+0x24`, immediately.

// ---------------------------------------------------------------------------
// `ChaseCamController_EndScriptCamera` (0x161f50).
//
// `void ChaseCamController_EndScriptCamera(Ctrl* c)`: clear the script-camera
// bits (0 and 1) of the flag word at `+0x30`; unless bit 2 was set, switch to
// the algorithm at `+0x24`, otherwise to the fixed one (0x42). The new
// algorithm's argument comes from `+0x34`.

/// `operator delete` (`__builtin_delete`, 0x317e50).
pub(crate) const OPERATOR_DELETE: u32 = 0x0031_7e50;

/// The vtable word of the camera classes: `0x460000` minus the offset of the
/// class's vtable inside the image.
pub(crate) const VTABLE_BASE: u32 = 0x0046_0000;

/// The deleting tail of a destructor: `a1 &= 1; if (a1) operator
/// delete(this)`, the call returning to `ret`. Two cycles are charged only
/// when it frees.
pub(crate) fn delete_when_flagged(c: &mut Cpu, ret: u32) -> Flow {
    c.g[A1][0] = c.g[A1][0] & 0x1;
    if c.g[A1][0] != 0 {
        c.cycles += 2;
        call_ptr(c, OPERATOR_DELETE, ret)?;
    }
    Ok(())
}

/// A deleting destructor of a camera algorithm: stores `vtable` at
/// `this + field`, then frees `this` when the delete flag is set.
pub(crate) fn vtable_deleting_dtor(c: &mut Cpu, vtable: u32, field: u32, ret: u32) -> Flow {
    c.cycles += 7;
    let frame = Frame::open(c, 0x10);
    c.g[V0][0] = sx(vtable);
    frame.save_ra(c, 0);
    let vt = c.g[V0][0];
    Addr(r32(c, A0).wrapping_add(field)).sw(c, vt);
    delete_when_flagged(c, ret)?;
    c.cycles += 3;
    frame.restore_ra(c, 0);
    frame.close(c);
    Ok(())
}

/// `ManualCamAlgo::~ManualCamAlgo` (0x167f10): vtable at +0x10, then the
/// deleting tail.
pub fn manual_cam_algo_dtor(c: &mut Cpu) {
    guest(c, |c| {
        vtable_deleting_dtor(c, VTABLE_BASE - 0x4220, 0x10, 0x0016_7f34)
    })
}

/// Fixed unit vector the game keeps at `gp-0xec0` (0x4ff140), read by
/// `ChaseCameraAlgorithm_ApplyFixedDirection`.
#[allow(dead_code)]
pub(crate) const APPLY_FIXED_DIR_AXIS: u32 = 0x004f_f140;

/// Rotation data the game keeps at `gp-0xea0` (0x4ff160): the words at +0 and
/// +4 and +8 scale the sine and cosine of the half angle.
#[allow(dead_code)]
pub(crate) const APPLY_FIXED_DIR_ROT: u32 = 0x004f_f160;

/// `off(sp)` as an address (read from `sp` each time, as the generated code does).
#[inline(always)]
pub(crate) fn camera_frame_at(c: &Cpu, off: u32) -> u32 {
    sp(c).wrapping_add(off)
}

/// The address `GP - off` (the game's gp-relative data).
#[inline(always)]
pub(crate) fn camera_gp_addr(c: &Cpu, off: u32) -> u32 {
    (c.g[GP][0] as u32).wrapping_sub(off)
}

/// `lwc1 f<reg>, GP - off`: a float constant or global from the gp data.
#[inline(always)]
pub(crate) fn camera_gp_f32(c: &mut Cpu, reg: usize, off: u32) {
    let a = camera_gp_addr(c, off);
    c.lwc1(reg, a);
}

/// `ManualChaseCameraAlgorithm_ResetForRider` (0x001606d8): the normal entry, converted from the generated body
/// (a `match pc` / labelled-block body: every register, cycle and call kept).
/// Any other `pc` (a resume after an unwound callee or event) runs the
/// generated body (at install: its `__generated` alias).
pub fn manual_chase_camera_algorithm_reset_for_rider(c: &mut Cpu) {
    if c.pc != 0x001606d8 {
        return manual_chase_camera_algorithm_reset_for_rider_resume(c);
    }
    guest(c, |c| {
        'b_160750: {
            c.cycles += 16;
            c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x30));
            c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x20));
            c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x10));
            c.g[S0][0] = c.g[A0][0];
            c.sd(c.g[SP][0] as u32, c.g[RA][0]);
            c.g[S1][0] = c.g[A1][0];
            c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x30));
            c.g[A0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x4));
            c.g[V1][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x6c0));
            c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x6c0));
            c.g[A1][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x38));
            c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x3c));
            let t = c.g[V0][0] as u32;
            c.g[RA][0] = sx(0x00160710);
            c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(c.g[A1][0] as u32));
            call_ptr(c, t, 0x00160710)?;
            if c.g[S1][0] != c.g[V0][0] {
                c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x20));
                break 'b_160750;
            } else {
                c.cycles += 14;
                c.g[A1][0] = c.g[S1][0];
                c.g[RA][0] = sx(0x00160724);
                c.g[A0][0] = c.g[S0][0];
                call_ptr(c, 0x00166c60, 0x00160724)?;
                c.g[AT][0] = 0x42c80000;
                c.mtc1(1, 12);
                c.g[A0][0] = c.g[S0][0];
                c.g[RA][0] = sx(0x00160738);
                c.mov_s(13, 12);
                call_ptr(c, 0x00166550, 0x00160738)?;
                c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x10));
                c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x28));
                c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x2c));
                let t = c.g[V1][0] as u32;
                c.g[RA][0] = sx(0x0016074c);
                c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                call_ptr(c, t, 0x0016074c)?;
                c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x20));
                break 'b_160750;
            }
        }
        c.cycles += 4;
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x10));
        c.g[RA][0] = c.ld(c.g[SP][0] as u32);
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x30));
        c.pc = t;
        return Ok(());
    });
}

/// Native resume of `manual_chase_camera_algorithm_reset_for_rider` (converted from the `entries` body): any entry
/// other than 0x001606d8, after an unwound callee or event.
#[allow(
    unreachable_code,
    unused_assignments,
    unused_labels,
    unused_mut,
    unused_variables
)]
fn manual_chase_camera_algorithm_reset_for_rider_resume(c: &mut Cpu) {
    guest(c, |c| {
        let mut pc: u32 = c.pc;
        loop {
            match pc {
                0x001606d8 => {
                    c.cycles += 10;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x30));
                    c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x20));
                    c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x10));
                    c.g[S0][0] = c.g[A0][0];
                    c.sd(c.g[SP][0] as u32, c.g[RA][0]);
                    c.g[S1][0] = c.g[A1][0];
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x30));
                    c.g[A0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x4));
                    c.g[V1][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x6c0));
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x6c0));
                    pc = 0x00160700;
                    continue;
                }
                0x00160700 => {
                    c.cycles += 6;
                    c.g[A1][0] = c.lh((c.g[V1][0] as u32).wrapping_add(0x38));
                    c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x3c));
                    let t = c.g[V0][0] as u32;
                    c.g[RA][0] = sx(0x00160710);
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(c.g[A1][0] as u32));
                    call_ptr(c, t, 0x00160710)?;

                    if c.g[S1][0] != c.g[V0][0] {
                        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x20));
                        pc = 0x00160750;
                        continue;
                    }
                    pc = 0x00160718;
                    continue;
                }
                0x00160718 => {
                    c.cycles += 14;
                    c.g[A1][0] = c.g[S1][0];
                    c.g[RA][0] = sx(0x00160724);
                    c.g[A0][0] = c.g[S0][0];
                    call_ptr(c, 0x00166c60, 0x00160724)?;
                    c.g[AT][0] = 0x42c80000;
                    c.mtc1(1, 12);
                    c.g[A0][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x00160738);
                    c.mov_s(13, 12);
                    call_ptr(c, 0x00166550, 0x00160738)?;
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x10));
                    c.g[A0][0] = c.lh((c.g[V0][0] as u32).wrapping_add(0x28));
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x2c));
                    let t = c.g[V1][0] as u32;
                    c.g[RA][0] = sx(0x0016074c);
                    c.g[A0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[A0][0] as u32));
                    call_ptr(c, t, 0x0016074c)?;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x20));
                    pc = 0x00160750;
                    continue;
                }
                0x00160750 => {
                    c.cycles += 4;
                    c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x10));
                    c.g[RA][0] = c.ld(c.g[SP][0] as u32);
                    let t = c.g[RA][0] as u32;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x30));
                    c.pc = t;
                    return Ok(());
                }
                _ => {
                    c.jump_out(pc, 0x001606d8, 0x00160760);
                    return Ok(());
                }
            }
        }
    });
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    use crate::difftest::fakes;

    use crate::difftest::fakes::machine;

    use crate::difftest::scramble;

    use crate::difftest::Rng;
    use crate::difftest::DATA;
    use crate::difftest::GAME_GP;

    use crate::difftest::RA as SENTINEL;

    pub(crate) use crate::game::fe::feasyncfile::tests::check_all_2 as check_all;

    use ssx3_ee as ee;

    use ssx3_ee_rt::funcs::GuestFn;

    // --------------------------------------------------------------- input VM

    /// The input VM's opcode dispatch table and the interpreter's `stop`
    /// opcode handler. The handler is a label inside the interpreter itself,
    /// so the dispatcher continues there instead of tail-calling a separate
    /// function: one operand word ends the run.
    pub(crate) const INPUT_VM_TABLE: u32 = 0x0048_e330;

    pub(crate) const INPUT_VM_STOP: u32 = 0x0032_5ef8;

    pub(crate) const STOP_OPCODE: u32 = 0x20;

    /// `InputMap`: `+4` is the per-binding int array (indices into `+0x14`,
    /// the operand array). Every operand word stops the VM at once.
    pub(crate) fn input_map(c: &mut Cpu, map: u32) {
        c.bus.write32(map + 0x4, map + 0x80);
        c.bus.write32(map + 0x14, map + 0x100);
        for i in 0..4 {
            c.bus.write32(map + 0x80 + 4 * i, i); // operand offset in words
            c.bus.write32(map + 0x100 + 4 * i, STOP_OPCODE);
        }
        c.bus
            .write32(INPUT_VM_TABLE + 4 * STOP_OPCODE, INPUT_VM_STOP);
    }

    // ---------------------------------------------------------- camera vtable

    // -----------------------------------------------------------------
    // Camera.

    // ------------------------------------------------------------------
    // Camera.

    /// A camera blend rate authored per 60 Hz tick is `60/rate` of it per
    /// tick at another rate, so the blend takes the same time; a rate of 1.0
    /// ("instant") is never scaled.
    ///
    /// The two converted callers pass this value to
    /// `ChaseCamController_SetAlgorithm`, which is still generated and whose
    /// body writes the node rate, so the end-to-end observation would need
    /// that port first (the fixture cannot reach its push on test data).
    #[test]
    fn blend_rate_60_scales_per_tick_steps() {
        let mut c = crate::difftest::fresh();
        let raw = FpuF32::from_f32(0.016_793_4);
        crate::tick::set_for_test(&mut c, 60);
        assert_eq!(blend_rate_60(&mut c, raw), raw, "60 Hz unchanged");
        for hz in [120u32, 240] {
            crate::tick::set_for_test(&mut c, hz);
            let r = blend_rate_60(&mut c, raw).to_f32();
            assert!(
                (r * hz as f32 - raw.to_f32() * 60.0).abs() < 1e-7,
                "{hz} Hz: {r} per tick"
            );
            assert_eq!(blend_rate_60(&mut c, FpuF32::ONE), FpuF32::ONE, "instant");
        }
    }

    /// A zeroed algorithm object at `DATA`; all the vtable slots the base
    /// constructors reach are real functions.
    pub(crate) fn algo_setup(c: &mut Cpu, seed: u32, salt: u64) {
        let mut r = machine(c, seed, salt, 0);
        c.g[A0][0] = DATA as u64;
        for i in 0..0x100u32 {
            c.bus.write32(DATA + i * 4, r.next_u32());
        }
        for i in 0..0x100u32 {
            c.bus.write32(DATA + 0x400 + i * 4, r.next_u32());
        }
    }

    // -----------------------------------------------------------------------
    // ChaseCamController_ExitSpokeMode.

    // -----------------------------------------------------------------------
    // 0x161a10 ChaseCamController_dtor.

    // ------------------------------------------------------ camera controller

    // ------------------------------------------------------------- camera

    pub(crate) fn camera_chain(c: &mut Cpu, seed: u32) {
        let world = DATA + 0x100;
        let cam = DATA + 0x200;
        let chase = DATA + 0x300;
        let (o1, ctrl1) = (DATA + 0x400, DATA + 0x500);
        let (o2, ctrl2) = (DATA + 0x600, DATA + 0x700);
        let have = seed % 4 != 0;
        c.bus.write32(GAME_GP - 0x848, world);
        c.bus.write32(world + 0x84, cam);
        c.bus.write32(cam + 0x84, if have { chase } else { 0 });
        c.bus.write32(chase + 4, o1);
        c.bus.write32(o1 + 0xa8, ctrl1);
        c.bus.write32(chase + 8, o2);
        c.bus.write32(o2 + 0xa8, ctrl2);
        c.bus.write32(
            chase,
            match seed % 3 {
                0 => 1,
                1 => 2,
                _ => 0,
            },
        );
    }

    // ------------------------------------------------------ camera tuning

    // -------------------------------------------------- camera and memcard

    // The chase-camera state, its info block and the rider/model object (whose
    // first word is the vtable) live high enough that `fakes::ptr` (below
    // `DATA + 0x10_0000`) and the fake results can never overwrite them.

    // ------------------------------------------------------------------
    // Chase-camera algorithms.

    /// The test world / race manager / BE_5 singleton live high in `DATA`
    /// (below `DATA + 0x40000`, where the allocator arena starts).
    pub(crate) const W_2: u32 = DATA + 0x10_0000;

    pub(crate) const RM: u32 = DATA + 0x10_0100;

    pub(crate) const BE_5: u32 = DATA + 0x10_2000;

    /// The main heap's dlmalloc arena.
    pub(crate) const MEM_HEAP: u32 = 0x004f_f250;

    pub(crate) fn run(c: &mut Cpu, addr: u32, f: GuestFn, args: &[u64]) -> u64 {
        for (i, a) in args.iter().enumerate() {
            c.g[[A0, A1, A2, A3, T0, T1][i]][0] = *a;
        }
        c.g[RA][0] = SENTINEL as u64;
        c.pc = addr;
        f(c);
        assert_eq!(c.pc, SENTINEL, "setup call {addr:#x} did not return");
        c.g[V0][0]
    }

    pub(crate) fn heap_init(c: &mut Cpu) {
        run(
            c,
            0x0031_ff60,
            ee::s10::DLHeap_InitArena,
            &[MEM_HEAP as u64, (DATA + 0x4_0000) as u64, 0x4_0000],
        );
    }

    /// The engine's size-class pool allocator, enabled through `gp+0xdd8`.
    pub(crate) fn pool_allocator_3(c: &mut Cpu) {
        c.bus.write32(GAME_GP + 0xdd8, 1);
        const POOLS: [(u32, u32, u32); 7] = [
            (0x2a70, 0x800, 8),
            (0x2a60, 0x2000, 0x10),
            (0x2a6c, 0x32000, 0x20),
            (0x2a7c, 0x25800, 0x40),
            (0x2a84, 0x25800, 0x80),
            (0x2a78, 0x20000, 0x100),
            (0x2a68, 0x20000, 0x200),
        ];
        let mut nodes = DATA + 0x24_000;
        for (i, (slot, head, block)) in POOLS.into_iter().enumerate() {
            let pool = DATA + 0x20_000 + 0x100 * i as u32;
            let base = nodes;
            for n in 0..16u32 {
                let node = base + block * n;
                c.bus.write32(node, if n == 15 { 0 } else { node + block });
            }
            c.bus.write32(pool + head, base);
            c.bus.write32(GAME_GP + slot, pool);
            nodes += block * 16;
        }
    }

    /// A machine with a plausible game `gp`, the world singleton and a
    /// working pool + dlmalloc allocator.
    pub(crate) fn alloc_base(c: &mut Cpu, seed: u32, salt: u64) -> Rng {
        let r = machine(c, seed, salt, 0);
        c.bus.write32(GAME_GP - 0x1f04, BE_5);
        c.bus.write32(GAME_GP - 0x848, W_2);
        c.bus.write32(W_2 + 0x84, RM);
        c.bus.write32(RM + 0x7c, 0);
        c.bus.write32(RM + 0x64, 0);
        c.bus.write32(RM + 0x84, 0);
        pool_allocator_3(c);
        heap_init(c);
        r
    }

    #[test]
    fn game_camera_ctor_matches() {
        check_all(ee::s01::f_0015dc70, game_camera_ctor, 40, &|c, seed| {
            let _r = alloc_base(c, seed, 0x15dc);
            c.g[A0][0] = DATA as u64;
            c.g[A1][0] = BE_5 as u64;
        });
    }

    /// `GameCamera_AvoidCollision` (0x15ee00) against its generated body.
    mod avoid_collision {}

    // ------------------------------------------------ ChaseCameraAlgorithm_BuildOutputView

    // -- 0x001668b8 ChaseCameraAlgorithm_RotateByPitch ------------------------

    pub(crate) fn f(x: f32) -> u32 {
        x.to_bits()
    }

    // ---------------------------------------------- GameCamera_UpdateStreamView

    // --------------------------------------------- cWorldCache_StreamerSetView

    // -- 0x00166530 ChaseCameraAlgorithm_CheckDistanceReset_Wrapper ------------

    use std::sync::atomic::AtomicUsize;

    // -------------------------------------------- CameraWobble_UpdateTarget

    pub(crate) const SEEDS_5: u32 = 200;

    use std::ptr::addr_of_mut;

    /// Gate word: the fakes below answer only when this is in the machine's
    /// RAM, so other tests in the process see the real callees.
    pub(crate) const OC492_CTRL: u32 = DATA + 0x20_0000;

    pub(crate) const OC492_MAGIC: u32 = 0x0492_0492;

    pub(crate) static OC492_PREV_FREE: AtomicUsize = AtomicUsize::new(0);

    pub(crate) static OC492_PREV_BASE: AtomicUsize = AtomicUsize::new(0);

    pub(crate) static OC492_PREV_LOAD_FILE: AtomicUsize = AtomicUsize::new(0);

    /// `operator delete` with the gate on: return at once, nothing freed.
    pub(crate) fn oc492_free_fake(c: &mut Cpu) {
        if c.bus.read32(OC492_CTRL) != OC492_MAGIC {
            return fakes::fall_back(c, &OC492_PREV_FREE, ee::s10::f_00317e50__generated);
        }
        c.pc = c.g[RA][0] as u32;
    }

    /// The chase base destructor with the gate on: return at once.
    pub(crate) fn oc492_base_fake(c: &mut Cpu) {
        if c.bus.read32(OC492_CTRL) != OC492_MAGIC {
            return fakes::fall_back(c, &OC492_PREV_BASE, ee::s01::f_00162458__generated);
        }
        c.pc = c.g[RA][0] as u32;
    }

    /// `CameraTriggerMan_LoadFile` with the gate on: returns the result the
    /// setup wrote at `OC492_CTRL + 4`.
    pub(crate) fn oc492_load_file_fake(c: &mut Cpu) {
        if c.bus.read32(OC492_CTRL) != OC492_MAGIC {
            return fakes::fall_back(c, &OC492_PREV_LOAD_FILE, ee::s02::f_0016c170__generated);
        }
        c.g[V0][0] = c.bus.read32(OC492_CTRL + 4) as u64;
        c.pc = c.g[RA][0] as u32;
    }

    pub(crate) fn oc492_hooks() {
        fakes::hook(
            addr_of_mut!(ee::s10::OVERRIDE_00317E50),
            oc492_free_fake,
            &OC492_PREV_FREE,
        );
        fakes::hook(
            addr_of_mut!(ee::s01::OVERRIDE_00162458),
            oc492_base_fake,
            &OC492_PREV_BASE,
        );
        fakes::hook(
            addr_of_mut!(ee::s02::OVERRIDE_0016C170),
            oc492_load_file_fake,
            &OC492_PREV_LOAD_FILE,
        );
    }

    /// Destructor fixture: `this` at DATA, the delete flag from the seed's
    /// low bit (the other bits random), the gate on.
    pub(crate) fn oc492_dtor_setup(c: &mut Cpu, seed: u32, entry: u32) {
        let mut r = Rng(0x492_0000 ^ seed as u64);
        scramble(c, &mut r);
        c.pc = entry;
        c.bus.write32(OC492_CTRL, OC492_MAGIC);
        c.g[A0][0] = sx(DATA);
        c.g[A1][0] = (r.next_u32() as u64 & !1) | (seed as u64 & 1);
    }

    /// Gate word in the machine's RAM: the oc678 callee fakes act only when it
    /// holds [`OC678_MAGIC`] (other units' tests run the real callees).
    pub(crate) const OC678_CTRL: u32 = DATA + 0x7_0100;

    pub(crate) const OC678_MAGIC: u32 = 0x0678_0a11;

    /// 16 float results of the `InputBinding_EvalFloat` fake, by call index.
    pub(crate) const OC678_VALUES: u32 = OC678_CTRL + 0x40;

    /// 16 sin/cos results of the `Math_SinCos` fake (a pair per call).
    pub(crate) const OC678_SINCOS: u32 = OC678_CTRL + 0x80;

    /// The 16 words the `GatherRiderState` fake writes into the info struct.
    pub(crate) const OC678_INFO: u32 = OC678_CTRL + 0xc0;

    /// Gated logging fakes for callees with an override slot: with the gate
    /// off they run what the slot held before.
    macro_rules! oc678_plain_fakes {
        ($(($name:ident, $prev:ident, $addr:expr, $gen:expr, $slot:expr)),* $(,)?) => {
            $(
                static $prev: AtomicUsize = AtomicUsize::new(0);
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(OC678_CTRL) != OC678_MAGIC {
                        return fakes::fall_back(c, &$prev, $gen);
                    }
                    fakes::fake_call(c, $addr);
                }
            )*
            fn oc678_install_plain() {
                $( fakes::hook(addr_of_mut!($slot), $name, &$prev); )*
            }
        };
    }

    oc678_plain_fakes! {
        (oc678_fake_0015ad58, OC678_PREV_0015AD58, 0x0015_ad58, ee::s01::f_0015ad58__generated, ee::s01::OVERRIDE_0015AD58),
        (oc678_fake_00162998, OC678_PREV_00162998, 0x0016_2998, ee::s01::f_00162998__generated, ee::s01::OVERRIDE_00162998),
        (oc678_fake_00162a20, OC678_PREV_00162A20, 0x0016_2a20, ee::s01::f_00162a20__generated, ee::s01::OVERRIDE_00162A20),
        (oc678_fake_00162b80, OC678_PREV_00162B80, 0x0016_2b80, ee::s01::f_00162b80__generated, ee::s01::OVERRIDE_00162B80),
        (oc678_fake_00162b90, OC678_PREV_00162B90, 0x0016_2b90, ee::s01::f_00162b90__generated, ee::s01::OVERRIDE_00162B90),
        (oc678_fake_00162c78, OC678_PREV_00162C78, 0x0016_2c78, ee::s01::f_00162c78__generated, ee::s01::OVERRIDE_00162C78),
        (oc678_fake_00163010, OC678_PREV_00163010, 0x0016_3010, ee::s01::f_00163010__generated, ee::s01::OVERRIDE_00163010),
        (oc678_fake_00163158, OC678_PREV_00163158, 0x0016_3158, ee::s01::f_00163158__generated, ee::s01::OVERRIDE_00163158),
        (oc678_fake_00163270, OC678_PREV_00163270, 0x0016_3270, ee::s01::f_00163270__generated, ee::s01::OVERRIDE_00163270),
        (oc678_fake_001633b0, OC678_PREV_001633B0, 0x0016_33b0, ee::s01::f_001633b0__generated, ee::s01::OVERRIDE_001633B0),
        (oc678_fake_00163450, OC678_PREV_00163450, 0x0016_3450, ee::s01::f_00163450__generated, ee::s01::OVERRIDE_00163450),
        (oc678_fake_001635f8, OC678_PREV_001635F8, 0x0016_35f8, ee::s01::f_001635f8__generated, ee::s01::OVERRIDE_001635F8),
        (oc678_fake_001641c0, OC678_PREV_001641C0, 0x0016_41c0, ee::s01::f_001641c0__generated, ee::s01::OVERRIDE_001641C0),
        (oc678_fake_001643a8, OC678_PREV_001643A8, 0x0016_43a8, ee::s01::f_001643a8__generated, ee::s01::OVERRIDE_001643A8),
        (oc678_fake_001646a0, OC678_PREV_001646A0, 0x0016_46a0, ee::s01::f_001646a0__generated, ee::s01::OVERRIDE_001646A0),
        (oc678_fake_00164878, OC678_PREV_00164878, 0x0016_4878, ee::s01::f_00164878__generated, ee::s01::OVERRIDE_00164878),
        (oc678_fake_00166c60, OC678_PREV_00166C60, 0x0016_6c60, ee::s02::f_00166c60__generated, ee::s02::OVERRIDE_00166C60),
        (oc678_fake_00166550, OC678_PREV_00166550, 0x0016_6550, ee::s02::f_00166550__generated, ee::s02::OVERRIDE_00166550),
        (oc678_fake_0031b748, OC678_PREV_0031B748, 0x0031_b748, ee::s10::f_0031b748__generated, ee::s10::OVERRIDE_0031B748),
    }

    pub(crate) static OC678_PREV_GATHER: AtomicUsize = AtomicUsize::new(0);

    /// `ChaseCameraAlgorithm_GatherRiderState(this, info)`: logs the call and
    /// writes the 16 words at [`OC678_INFO`] into `info` (a1).
    pub(crate) fn oc678_fake_gather(c: &mut Cpu) {
        if c.bus.read32(OC678_CTRL) != OC678_MAGIC {
            return fakes::fall_back(c, &OC678_PREV_GATHER, ee::s01::f_00162568__generated);
        }
        let info = c.g[A1][0] as u32;
        fakes::fake_call(c, 0x0016_2568);
        if c.pc >> 16 != 0xdead {
            for i in 0..16 {
                let w = c.bus.read32(OC678_INFO + 4 * i);
                c.bus.write32(info + 4 * i, w);
            }
        }
    }

    pub(crate) static OC678_PREV_INPUT: AtomicUsize = AtomicUsize::new(0);

    /// `InputBinding_EvalFloat(pad, id)`: logs the call and returns
    /// `OC678_VALUES[call index]` in f0.
    pub(crate) fn oc678_fake_input(c: &mut Cpu) {
        if c.bus.read32(OC678_CTRL) != OC678_MAGIC {
            return fakes::fall_back(c, &OC678_PREV_INPUT, ee::s10::f_00320bf0__generated);
        }
        let n = c.bus.read32(fakes::LOG_COUNT);
        fakes::fake_call(c, 0x0032_0bf0);
        if c.pc >> 16 != 0xdead {
            c.f[0] = c.bus.read32(OC678_VALUES + 4 * (n & 15));
        }
    }

    pub(crate) static OC678_PREV_SINCOS: AtomicUsize = AtomicUsize::new(0);

    /// `Math_SinCos(angle, &sin, &cos)`-shaped call (a0, a1 are the output
    /// pointers): logs the call and writes `OC678_SINCOS[2n..2n+2]`.
    pub(crate) fn oc678_fake_sincos(c: &mut Cpu) {
        if c.bus.read32(OC678_CTRL) != OC678_MAGIC {
            return fakes::fall_back(c, &OC678_PREV_SINCOS, ee::s10::f_0031be50__generated);
        }
        let (sin_at, cos_at) = (c.g[A0][0] as u32, c.g[A1][0] as u32);
        let n = c.bus.read32(fakes::LOG_COUNT);
        fakes::fake_call(c, 0x0031_be50);
        if c.pc >> 16 != 0xdead {
            let s = c.bus.read32(OC678_SINCOS + 8 * (n & 7));
            let k = c.bus.read32(OC678_SINCOS + 8 * (n & 7) + 4);
            c.bus.write32(sin_at, s);
            c.bus.write32(cos_at, k);
        }
    }

    /// Hooks every oc678 fake into its callee's override slot (once per
    /// process; with the gate clear they run what the slots held before).
    pub(crate) fn oc678_install() {
        oc678_install_plain();
        fakes::hook(
            addr_of_mut!(ee::s01::OVERRIDE_00162568),
            oc678_fake_gather,
            &OC678_PREV_GATHER,
        );
        fakes::hook(
            addr_of_mut!(ee::s10::OVERRIDE_00320BF0),
            oc678_fake_input,
            &OC678_PREV_INPUT,
        );
        fakes::hook(
            addr_of_mut!(ee::s10::OVERRIDE_0031BE50),
            oc678_fake_sincos,
            &OC678_PREV_SINCOS,
        );
    }

    /// Fill `size` bytes at `start` with zero / small / random words, or, when
    /// `chase` is set, with pointers (16-byte aligned) into `ptr_lo..ptr_lo + 0x200`.
    #[allow(dead_code)]
    pub(crate) fn leaf_fill(
        c: &mut Cpu,
        r: &mut Rng,
        start: u32,
        size: u32,
        chase: bool,
        ptr_lo: u32,
    ) {
        for i in 0..size / 4 {
            let w = if chase {
                ptr_lo + 16 * (r.next_u32() % 32)
            } else {
                match r.next_u32() % 4 {
                    0 => 0,
                    1 => r.next_u32() % 16,
                    _ => r.next_u32(),
                }
            };
            c.bus.write32(start + 4 * i, w);
        }
    }

    /// An edge-case 64-bit register value (0, 1, -1, small, random).
    #[allow(dead_code)]
    pub(crate) fn leaf_val(r: &mut Rng) -> u64 {
        match r.next_u32() % 8 {
            0 => 0,
            1 => 1,
            2 => u64::MAX,
            3 => (r.next_u32() % 64) as u64,
            4 => sx(r.next_u32()),
            5 => r.next_u32() as u64,
            6 => 0x8000_0000,
            _ => (r.next_u32() as u64) << 32 | r.next_u32() as u64,
        }
    }
}
