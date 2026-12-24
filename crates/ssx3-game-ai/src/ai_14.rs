//! `ai` (rider AI and physics), native (`docs/plans/single-loop.md`, cluster n7, list
//! `list-n7-ai-ai-14`): `RiderResetSub_HandleInput`, `RiderRailslideSub_CheckAirborne`,
//! `AI_SetTrackPathsBuffer`, `RiderRailslideSub_RotateStance` and
//! `RiderRailslideSub_PlayEnterAnim`.
//!
//! The riders are the typed `Rider` (`read_rider`, `with_rider`). The sub-states (the typed `ResetControl` and
//! `RailslideControl` parts, rider pointer raw), the AI manager
//! and the animation controller stay in guest RAM where the register-level code still reads
//! them, through the named offsets below. Everything
//! the bodies call (the rider's state setters, the animation controller, the metrix, the path
//! data, the interface lookups, `Math_SinCos`, the transition manager) is still
//! register-level: `gcall` by address, so the call logs match the old bodies'.
//!
//! The FPU arithmetic that reaches RAM or a branch goes through `FpuF32` in the old operation
//! order. The float argument the old bodies leave in `f12` for a callee is set where they set
//! it: the path distance, the placement range and the boost of `RiderResetSub_HandleInput`,
//! the sine/cosine angle, `-1.0` for the animation blend and the spin angle of `RotateStance`.
//! Callees that answer a float in `f0` (`RiderMetrix_OnRiderReset`,
//! `RiderMetrix_SetGrindOrientation`) have it read back after the call and passed on in `f12`.
//!
//! The buffers a register-level callee writes through (the direction vector of
//! `Path_GetDirAtDistance`, the sine and cosine of `Math_SinCos`) live in a scratch frame of the
//! old body's size below `sp`; the rotation quaternion of `RotateStance` is built in Rust values
//! and stored once.
//!
//! Not reproduced on purpose: cycle charges, event delivery inside the loop of
//! `AI_SetTrackPathsBuffer`, stack frames and saved registers (the `f20`, `s0`..`s4` saves), the
//! stale argument registers the old bodies leave behind for callees that do not read them, the
//! FPU condition bit and leftovers (`f0`..`f5`), and `v0`/`a*` of the void functions.
//!
//! Uncertain: nothing known.

use crate::abi::{arg, set_ret};
use crate::ai::{RiderList, list_count, list_get};
use crate::call::{Unwound, gcall};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::race::rider_handler::{
    read_railslide_control, read_reset_control, with_railslide_control, with_reset_control,
};
use ssx3_game_base::race::{GameModule, read_rider, with_rider};

type R<T> = Result<T, Unwound>;

const NO_ARGS: [u32; 0] = [];

// --- Guest functions still called by address. --------------------------------------------------

/// `Rider_SnapToNearestAIPath(rider)`.
const RIDER_SNAP_TO_NEAREST_AI_PATH: u32 = 0x0011_2d58;
/// `Path_GetDirAtDistance(out, path, distance in f12)`.
const PATH_GET_DIR_AT_DISTANCE: u32 = 0x0026_a8b8;
/// `BELibrary_GetInstance()`, `BELibrary_GetInterface(be, kind)`.
const BE_GET_INSTANCE: u32 = 0x0014_dc80;
const BE_GET_INTERFACE: u32 = 0x0014_dd58;
/// `Rider_Place(rider, pos, dir, 0x11f, range in f12)`, `Rider_ResetMotion(rider, 1)`.
const RIDER_PLACE: u32 = 0x0011_d660;
const RIDER_RESET_MOTION: u32 = 0x0011_df18;
/// `RiderMetrix_OnRiderReset(metrix, flag)` (answers a float in `f0`), `Rider_AddBoost(rider, 1,
/// boost in f12)`.
const METRIX_ON_RIDER_RESET: u32 = 0x0011_9368;
const RIDER_ADD_BOOST: u32 = 0x0010_e098;
/// `RiderResetSub_IsLocalPlayer(self)`.
const RESET_SUB_IS_LOCAL_PLAYER: u32 = 0x0012_f588;
/// `GameModule_GetTransitionMan(section, camera)`, `cTransitionMan_Stop(man)`.
const GET_TRANSITION_MAN: u32 = 0x0023_0698;
const TRANSITION_STOP: u32 = 0x002e_4578;
/// `RiderMetrix_InterruptTrick(metrix, 0, 0)`.
const METRIX_INTERRUPT_TRICK: u32 = 0x0011_9e38;
/// `AnimController_GetLayerSequence(anim, layer)`, `_GetLayerAnimEntry(anim, layer)`, `_PlayAnim(
/// anim, id, 0, blend in f12)`.
const ANIM_GET_LAYER_SEQUENCE: u32 = 0x0031_1b20;
const ANIM_GET_LAYER_ANIM_ENTRY: u32 = 0x0031_1ae8;
const ANIM_PLAY_ANIM: u32 = 0x0031_28e8;
/// `Rider_SetSubState(rider, state)`, `Rider_SetMainState(rider, state)`, `Rider_GetMainState(
/// rider)`.
const RIDER_SET_SUB_STATE: u32 = 0x0011_fec8;
const RIDER_SET_MAIN_STATE: u32 = 0x0011_fe78;
const RIDER_GET_MAIN_STATE: u32 = 0x0011_fe98;
/// `Flags64_Test(flags, bit)` (a 64-bit answer), `Rider_ResetGrindOrientation(rider)`.
const FLAGS64_TEST: u32 = 0x0014_46a0;
const RIDER_RESET_GRIND_ORIENTATION: u32 = 0x0011_5640;
/// `SectionMan_FindLogicalSection(section)`, `PathData_Free(data)`, `PathData_SetBuffer(data,
/// buffer)`, `Rider_InitTrackPaths(rider, 0)`.
const SECTION_FIND_LOGICAL_SECTION: u32 = 0x0022_e0e0;
const PATH_DATA_FREE: u32 = 0x0026_af00;
const PATH_DATA_SET_BUFFER: u32 = 0x0026_ad70;
const RIDER_INIT_TRACK_PATHS: u32 = 0x0011_2180;
/// `Math_SinCos(&sin, &cos, angle in f12)`.
const MATH_SIN_COS: u32 = 0x0031_be50;
/// `RiderMetrix_SetGrindOrientation(metrix, stance, angle in f12)` (answers a float in `f0`),
/// `Rider_EmptyStanceHook(rider)`.
const METRIX_SET_GRIND_ORIENTATION: u32 = 0x0011_9918;
const RIDER_STANCE_HOOK: u32 = 0x0011_6930;

// --- Guest data. -------------------------------------------------------------------------------

/// The value of `gp` the game runs with (globals are addressed relative to it).
const GP_BASE: u32 = 0x004a_30f0;
/// `gp - 0x848`: the app (its `+0x84` is the game module, the typed `GameModule`: `section_man`
/// the logical section, `ai` the AI manager).
const G_WORLD: i32 = -0x848;
const WORLD_SECTION: u32 = 0x84;
#[cfg(all(test, feature = "ee-reference"))]
const SECTION_LOGICAL: u32 = 0x78;
#[cfg(all(test, feature = "ee-reference"))]
const SECTION_AI: u32 = 0xc;
/// The new-race interface (the bytes `+0x48` and `+0x4a` decide the path modes), the byte of
/// the reset range flag and the path data global `AI_SetTrackPathsBuffer` purges and refills.
const BE_NEW_RACE: u32 = 0x0053_5bc8;
const BE_NEW_RACE_MODE_A: u32 = 0x48;
const BE_NEW_RACE_MODE_B: u32 = 0x4a;
const BE_RESET_RANGE_FLAG: u32 = 0x0053_5c12;
const PATH_DATA: u32 = 0x004d_33a0;
/// The data-segment vectors the rail spin quaternion is built from: the rotation base copied to
/// the anim's `+0x30` and the spin axis.
const ROT_BASE: u32 = 0x004f_f130;
const ROT_AXIS: u32 = 0x004f_f160;

/// `.lit4` constants, as offsets from `gp`: the reset fade step per speed; the quarter turn
/// subtracted or added by `RotateStance`; the stick scale of `CheckAirborne`.
const LIT_RESET_STEP: i32 = -0x771c;
const LIT_ANGLE_STEP_NEG: i32 = -0x7590;
const LIT_ANGLE_STEP_POS: i32 = -0x7580;
const LIT_STICK_SCALE: i32 = -0x7570;

/// The reset sub-state is the `ResetControl` part (`is_auto_reset`, `fade_percent`); the rider
/// (virtual base pointer) is at `+8`. The railslide sub-state is the `RailslideControl` part
/// (`r_spin_angle`) with the rider at `+8`.
const RS_RIDER: u32 = 0x8;
const RAIL_RIDER: u32 = 0x8;
/// The AI manager's rider array (`+0x28`) and its count (`+0x78`) are the typed `Ai`'s roster.
#[cfg(all(test, feature = "ee-reference"))]
const AI_RIDERS: u32 = 0x28;
#[cfg(all(test, feature = "ee-reference"))]
const AI_NUM_RIDERS: u32 = 0x78;

/// The rider's reset position (`+0x490`, `path_pos`): its address is passed to `Rider_Place`.
const R_RESET_POS: u32 = 0x490;
/// The animation controller's flip word (`+0x18`), rotation base (`+0x30`) and quaternion
/// (`+0x40`); a layer sequence's blend (`+0x90`) and flag words (`+0xb0`).
const ANIM_FLIP: u32 = 0x18;
const ANIM_ROT_BASE: u32 = 0x30;
const ANIM_ROT_QUAT: u32 = 0x40;
const SEQ_BLEND: u32 = 0x90;
const SEQ_FLAGS: u32 = 0xb0;

const HALF: FpuF32 = FpuF32(0x3f00_0000);
const ONE: FpuF32 = FpuF32(0x3f80_0000);
const MINUS_ONE_BITS: u32 = 0xbf80_0000;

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

/// A word at `gp + off`.
fn gp_word(c: &mut Cpu, off: i32) -> u32 {
    rd32(c, GP_BASE.wrapping_add(off as u32))
}

/// A float of the `.lit4` pool at `gp + off`.
fn lit(c: &mut Cpu, off: i32) -> FpuF32 {
    FpuF32(gp_word(c, off))
}

/// A call whose answer the old body tests as the full 64-bit `v0`.
fn gcall64(c: &mut Cpu, f: u32, a: &[u32]) -> R<u64> {
    gcall(c, f, a)?;
    Ok(c.g[V0][0])
}

/// A quadword copy (`lq` then `sq`).
fn copy_quad(c: &mut Cpu, from: u32, to: u32) {
    let q = c.bus.read128(from);
    c.bus.write128(to, q);
}

/// Run `f` with a scratch frame of `size` bytes below `sp` (the buffers a register-level callee
/// writes, at the offsets the old body used); `sp` is put back.
fn framed<T>(c: &mut Cpu, size: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let old = c.g[SP][0];
    let buf = (old as u32).wrapping_sub(size);
    c.g[SP][0] = sx(buf);
    let r = f(c, buf);
    c.g[SP][0] = old;
    r
}

// --- RiderResetSub_HandleInput. ----------------------------------------------------------------

/// The fade crossed the middle: put the rider back on the path. Snap it to the AI path, place
/// it at the path's direction (a range of 200, or 1000 when the new-race interface exists and
/// flags it), reset the motion, report to the metrix and boost by what it answers.
fn put_rider_back(c: &mut Cpu, this: u32) -> R<()> {
    let rider = rd32(c, this + RS_RIDER);
    gcall(c, RIDER_SNAP_TO_NEAREST_AI_PATH, [rider])?;
    let rider = rd32(c, this + RS_RIDER);
    framed(c, 0x50, |c, buf| {
        let (path, distance) = read_rider(c, rider, |r| (r.ai_path, r.path_param.to_bits()));
        c.f[12] = distance;
        gcall(c, PATH_GET_DIR_AT_DISTANCE, [buf, path])?;
        let be = gcall(c, BE_GET_INSTANCE, NO_ARGS)?;
        let iface = gcall64(c, BE_GET_INTERFACE, &[be, 0])?;
        let mut range = 0x4348_0000u32; // 200.0
        if iface != 0 && c.lb(BE_RESET_RANGE_FLAG) as u8 == 2 {
            range = 0x447a_0000; // 1000.0
        }
        let rider = rd32(c, this + RS_RIDER);
        c.f[12] = range;
        gcall(c, RIDER_PLACE, [rider, rider + R_RESET_POS, buf, 0x11f])?;
        let rider = rd32(c, this + RS_RIDER);
        gcall(c, RIDER_RESET_MOTION, [rider, 1])?;
        let flag = read_reset_control(c, this, |s| s.is_auto_reset) as u32;
        let rider = rd32(c, this + RS_RIDER);
        let metrix = read_rider(c, rider, |r| r.metrix);
        gcall(c, METRIX_ON_RIDER_RESET, [metrix, (flag == 0) as u32])?;
        let rider = rd32(c, this + RS_RIDER);
        c.f[12] = c.f[0];
        gcall(c, RIDER_ADD_BOOST, [rider, 1])?;
        Ok(())
    })
}

/// `void RiderResetSub_HandleInput(ResetSub* self)` (0x12f398): move the fade percentage
/// (`+4`) towards 1.0 by `rider.speed * 0.025`; when it crosses 0.5 put the rider back on the
/// reset path; when it reaches 1.0 finish the transition (stop the transition manager of a
/// local player's camera, end the trick, reset the animation blend, set the sub and main
/// states).
pub fn rider_reset_sub_handle_input(c: &mut Cpu, this: u32) -> R<()> {
    let k = lit(c, LIT_RESET_STEP);
    let t = FpuF32::from_f32(read_reset_control(c, this, |s| s.fade_percent));
    let rider = rd32(c, this + RS_RIDER);
    let step = FpuF32::from_f32(read_rider(c, rider, |r| r.time_scale)) * k;
    let n = if (step + ONE).lt(t) {
        t - step
    } else if t.lt(ONE - step) {
        t + step
    } else {
        ONE
    };
    with_reset_control(c, this, |s| s.fade_percent = n.to_f32());

    if t.le(HALF) && HALF.lt(n) {
        put_rider_back(c, this)?;
    }

    // Arrived (the fade is read again: the callees may have touched it).
    let fade = FpuF32::from_f32(read_reset_control(c, this, |s| s.fade_percent));
    if fade.eq_s(ONE) {
        if c.peek_at(&[this], |c| gcall64(c, RESET_SUB_IS_LOCAL_PLAYER, &[this]))? != 0 {
            let world = gp_word(c, G_WORLD);
            let rider = rd32(c, this + RS_RIDER);
            let section = rd32(c, world + WORLD_SECTION);
            let camera = read_rider(c, rider, |r| r.view_index) as u32;
            let man = gcall(c, GET_TRANSITION_MAN, [section, camera])?;
            gcall(c, TRANSITION_STOP, [man])?;
        }
        let rider = rd32(c, this + RS_RIDER);
        let metrix = read_rider(c, rider, |r| r.metrix);
        gcall(c, METRIX_INTERRUPT_TRICK, [metrix, 0, 0])?;
        let rider = rd32(c, this + RS_RIDER);
        let anim = read_rider(c, rider, |r| r.rider_anim);
        let seq = gcall(c, ANIM_GET_LAYER_SEQUENCE, [anim, 2])?;
        wr32(c, seq.wrapping_add(SEQ_BLEND), ONE.0);
        let rider = rd32(c, this + RS_RIDER);
        gcall(c, RIDER_SET_SUB_STATE, [rider, 4])?;
        let rider = rd32(c, this + RS_RIDER);
        gcall(c, RIDER_SET_MAIN_STATE, [rider, 1])?;
    }
    Ok(())
}

// --- RiderRailslideSub_CheckAirborne. ----------------------------------------------------------

/// `bool RiderRailslideSub_CheckAirborne(RailslideSub* self, const PadIn* in)` (0x132770): a
/// rider in the rail state (main state 1) whose layer-2 animation is not the grind loop 0xe (or
/// whose sequence has bit 0 of its flags set) leaves the rail: reset the grind orientation and
/// go to sub state 5 (stick x nonzero) or 4; answers whether it did. The stick x is the signed
/// 6-bit field of the pad word at `+4`.
pub fn rider_railslide_sub_check_airborne(c: &mut Cpu, this: u32, input: u32) -> R<u32> {
    let rider = rd32(c, this + RAIL_RIDER);
    if gcall(c, RIDER_GET_MAIN_STATE, [rider])? != 1 {
        return Ok(0);
    }
    let rider = rd32(c, this + RAIL_RIDER);
    let anim = read_rider(c, rider, |r| r.rider_anim);
    if gcall(c, ANIM_GET_LAYER_ANIM_ENTRY, [anim, 2])? == 0xe {
        let rider = rd32(c, this + RAIL_RIDER);
        let anim = read_rider(c, rider, |r| r.rider_anim);
        let seq = gcall(c, ANIM_GET_LAYER_SEQUENCE, [anim, 2])?;
        if gcall64(c, FLAGS64_TEST, &[seq.wrapping_add(SEQ_FLAGS), 0])? == 0 {
            return Ok(0);
        }
    }
    let rider = rd32(c, this + RAIL_RIDER);
    gcall(c, RIDER_RESET_GRIND_ORIENTATION, [rider])?;
    let word = rd32(c, input + 4);
    let stick = ((word << 26) as i32) >> 26;
    let scale = lit(c, LIT_STICK_SCALE);
    let straight = (FpuF32::from_i32(stick) * scale).eq_s(FpuF32::ZERO);
    let rider = rd32(c, this + RAIL_RIDER);
    gcall(
        c,
        RIDER_SET_SUB_STATE,
        [rider, if straight { 4 } else { 5 }],
    )?;
    Ok(1)
}

// --- AI_SetTrackPathsBuffer. -------------------------------------------------------------------

/// `bool AI_SetTrackPathsBuffer(AI* self, int, int mode, void* data)` (0x12a340): installs the AI
/// path buffer `data` for the current section. The level id (`SectionMan` lookup) picks which
/// modes are valid: on levels 17..21 the new-race interface selects mode 1 (flag bytes `+0x48`
/// == 5 or `+0x4a` == 11) or mode 2 (`+0x48` == 6); on the other levels modes 1 and 2 are
/// refused. On levels below 22 the global path data is purged, filled from `data`, and (when
/// the AI manager exists) every allocated rider re-initialises its track paths. Answers whether
/// the buffer was taken.
/// `a1` is not used here but is passed on, with `mode` and `data`, to the section lookup, which
/// reads it (the old body leaves the entry registers untouched for that call).
pub fn ai_set_track_paths_buffer(c: &mut Cpu, this: u32, a1: u32, mode: u32, data: u32) -> R<u32> {
    let world = gp_word(c, G_WORLD);
    let section = rd32(c, world + WORLD_SECTION);
    let logical = c.read_object::<GameModule, _>(section, |g| g.section_man);
    let level = gcall(c, SECTION_FIND_LOGICAL_SECTION, [logical, a1, mode, data])? as i32;
    let be = gcall(c, BE_GET_INSTANCE, NO_ARGS)?;
    gcall(c, BE_GET_INTERFACE, [be, 0])?;

    // Is the mode accepted? Levels 17..21: the interface picks mode 1 or 2; otherwise modes 1
    // and 2 are refused.
    let not_1_or_2 = mode.wrapping_sub(1) >= 2;
    let accepted = if (level.wrapping_sub(0x11) as u32) < 5 {
        let a = c.lb(BE_NEW_RACE + BE_NEW_RACE_MODE_A) as u8;
        let mode_one = a == 5 || c.lb(BE_NEW_RACE + BE_NEW_RACE_MODE_B) as u8 == 0xb;
        if mode_one {
            mode == 1
        } else if a == 6 {
            mode == 2
        } else {
            not_1_or_2
        }
    } else {
        not_1_or_2
    };
    if !accepted || level >= 22 {
        return Ok(0);
    }

    gcall(c, PATH_DATA_FREE, [PATH_DATA])?;
    gcall(c, PATH_DATA_SET_BUFFER, [PATH_DATA, data])?;
    let world = gp_word(c, G_WORLD);
    let section = rd32(c, world + WORLD_SECTION);
    if c.read_object::<GameModule, _>(section, |g| g.ai) != 0
        && list_count(c, this, RiderList::Roster) > 0
    {
        // The count is read again after every rider.
        let mut i = 0u32;
        loop {
            let rider = list_get(c, this, RiderList::Roster, i);
            gcall(c, RIDER_INIT_TRACK_PATHS, [rider, 0])?;
            i += 1;
            if (i as i32) >= list_count(c, this, RiderList::Roster) {
                break;
            }
        }
    }
    Ok(1)
}

// --- RiderRailslideSub_RotateStance. -----------------------------------------------------------

/// How a case builds the animation's rotation: the base is always copied to the anim's `+0x30`;
/// the spin angle comes from a `.lit4` constant (`Plain`), from a constant with the flip flag
/// set to 0 or 1 and the model's two flip floats negated (`Flip`), or is `-0.0` (`Zero`).
#[derive(Clone, Copy)]
enum Spin {
    Plain(i32),
    Flip(u32, i32),
    Zero,
}

/// One case of the stance switch: the spin, the offset of the sine/cosine pair in the frame, the
/// animation to play and the stance to step to.
struct Case {
    spin: Spin,
    out: u32,
    anim_id: u32,
    next: u32,
}

/// The case of stance `stance` (1..4) for the turn direction `neg`, or `None`.
fn stance_case(neg: bool, stance: i32) -> Option<Case> {
    let (spin, out, anim_id, next) = if neg {
        match stance {
            1 => (Spin::Plain(-0x758c), 0x10, 0x31, 3),
            2 => (Spin::Flip(0, -0x7588), 0x18, 0x35, 4),
            3 => (Spin::Flip(1, -0x7584), 0x20, 0x33, 2),
            4 => (Spin::Zero, 0x28, 0x36, 1),
            _ => return None,
        }
    } else {
        match stance {
            1 => (Spin::Plain(-0x757c), 0x30, 0x32, 4),
            2 => (Spin::Flip(0, -0x7578), 0x38, 0x34, 3),
            3 => (Spin::Zero, 0x40, 0x33, 1),
            4 => (Spin::Flip(1, -0x7574), 0x48, 0x36, 2),
            _ => return None,
        }
    };
    Some(Case {
        spin,
        out,
        anim_id,
        next,
    })
}

/// Build the rotation of a case into the rider's animation controller: copy the base quad, get
/// the sine and cosine of the spin angle from `Math_SinCos`, and store the quaternion
/// `(sin * axis, cos)` at the anim's `+0x40`.
fn build_spin(c: &mut Cpu, buf: u32, this: u32, rider: u32, case: &Case) -> R<()> {
    let anim = match case.spin {
        Spin::Plain(off) => {
            let anim = read_rider(c, rider, |r| r.rider_anim);
            copy_quad(c, ROT_BASE, anim + ANIM_ROT_BASE);
            c.f[12] = gp_word(c, off);
            anim
        }
        Spin::Flip(flip, off) => {
            with_rider(c, rider, |x| x.is_riding_fakie = flip as i32);
            c.f[12] = gp_word(c, off);
            let r = rd32(c, this + RAIL_RIDER);
            let anim = read_rider(c, r, |x| x.rider_anim);
            wr32(c, anim + ANIM_FLIP, flip);
            let r = rd32(c, this + RAIL_RIDER);
            with_rider(c, r, |x| {
                for v in [&mut x.slewed[6].cur, &mut x.slewed[6].target] {
                    *v = f32::from_bits(v.to_bits() ^ 0x8000_0000);
                }
            });
            let r = rd32(c, this + RAIL_RIDER);
            let anim = read_rider(c, r, |x| x.rider_anim);
            copy_quad(c, ROT_BASE, anim + ANIM_ROT_BASE);
            anim
        }
        Spin::Zero => {
            c.f[12] = 0x8000_0000;
            let anim = read_rider(c, rider, |r| r.rider_anim);
            copy_quad(c, ROT_BASE, anim + ANIM_ROT_BASE);
            anim
        }
    };
    gcall(c, MATH_SIN_COS, [buf + case.out, buf + case.out + 4])?;
    let sin = rdf(c, buf + case.out);
    let cos = rdf(c, buf + case.out + 4);
    let ax = rdf(c, ROT_AXIS);
    let ay = rdf(c, ROT_AXIS + 4);
    let az = rdf(c, ROT_AXIS + 8);
    let quat = [sin * ax, sin * ay, sin * az, cos];
    let q = (quat[0].0 as u128)
        | (quat[1].0 as u128) << 32
        | (quat[2].0 as u128) << 64
        | (quat[3].0 as u128) << 96;
    c.bus.write128(anim + ANIM_ROT_QUAT, q);
    Ok(())
}

/// `void RiderRailslideSub_RotateStance(RailslideSub* self, int neg)` (0x132060): turn the rail
/// spin a quarter (`neg`: the other way, which also decides the flip): the angle moves by a
/// `.lit4` constant, the rider's stance (1..4) steps to its neighbour, the matching spin
/// animation (49..54) is started with a rotation quaternion from `Math_SinCos`, and the
/// rail spin is reported to the metrix (which answers a boost for `Rider_AddBoost`).
pub fn rider_railslide_sub_rotate_stance(c: &mut Cpu, this: u32, neg: u32) -> R<()> {
    framed(c, 0xb0, |c, buf| {
        let neg = neg != 0;
        let angle = FpuF32::from_f32(read_railslide_control(c, this, |s| s.r_spin_angle));
        let off = if neg {
            LIT_ANGLE_STEP_NEG
        } else {
            LIT_ANGLE_STEP_POS
        };
        let step = lit(c, off);
        let angle = if neg { angle - step } else { angle + step };
        with_railslide_control(c, this, |s| s.r_spin_angle = angle.to_f32());
        let rider = rd32(c, this + RAIL_RIDER);
        let stance = read_rider(c, rider, |r| r.railslide_mode);
        if let Some(case) = stance_case(neg, stance) {
            build_spin(c, buf, this, rider, &case)?;
            // Play the spin animation (blend -1.0) and step the stance.
            let r = rd32(c, this + RAIL_RIDER);
            let anim = read_rider(c, r, |x| x.rider_anim);
            c.f[12] = MINUS_ONE_BITS;
            gcall(c, ANIM_PLAY_ANIM, [anim, case.anim_id, 0])?;
            let r = rd32(c, this + RAIL_RIDER);
            with_rider(c, r, |x| x.railslide_mode = case.next as i32);
        }
        // Report the spin.
        let rider = rd32(c, this + RAIL_RIDER);
        c.f[12] = read_railslide_control(c, this, |s| s.r_spin_angle).to_bits();
        let (stance, metrix) = read_rider(c, rider, |r| (r.railslide_mode as u32, r.metrix));
        gcall(c, METRIX_SET_GRIND_ORIENTATION, [metrix, stance])?;
        let rider = rd32(c, this + RAIL_RIDER);
        c.f[12] = c.f[0];
        gcall(c, RIDER_ADD_BOOST, [rider, 1])?;
        let rider = rd32(c, this + RAIL_RIDER);
        gcall(c, RIDER_STANCE_HOOK, [rider])?;
        Ok(())
    })
}

// --- RiderRailslideSub_PlayEnterAnim. ----------------------------------------------------------

/// `void RiderRailslideSub_PlayEnterAnim(RailslideSub* self, int alt)` (0x1326c8): play the
/// rail-grind enter animation on the rider's animation controller with blend -1.0
/// (`AnimController_PlayAnim(anim, id, 0, -1.0f)`), the id picked by the rail style
/// (`rider + 0x328`) and `alt`: style 4: 20 (alt: 69); style 3: 19 (alt: 70); otherwise 18
/// (alt: 68).
pub fn rider_railslide_sub_play_enter_anim(c: &mut Cpu, this: u32, alt: u32) -> R<()> {
    let rider = rd32(c, this + RAIL_RIDER);
    let (stance, anim) = read_rider(c, rider, |r| (r.railslide_mode, r.rider_anim));
    let (main, other) = match stance {
        4 => (0x14, 0x45),
        3 => (0x13, 0x46),
        _ => (0x12, 0x44),
    };
    let id = if alt == 0 { main } else { other };
    c.f[12] = MINUS_ONE_BITS;
    gcall(c, ANIM_PLAY_ANIM, [anim, id, 0])?;
    Ok(())
}

// --- Adapters. ---------------------------------------------------------------------------------

/// Finish a function that made calls and has no result: put the caller's return address back
/// (nothing if a callee unwound).
fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// The same with a result in `v0`.
fn done(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

macro_rules! void_adapter {
    ($name:ident, $f:ident, $($i:expr),*) => {
        fn $name(c: &mut Cpu) {
            let ra = c.g[RA][0];
            let r = $f(c, $(arg(c, $i)),*);
            done_void(c, ra, r);
        }
    };
}

macro_rules! value_adapter {
    ($name:ident, $f:ident, $($i:expr),*) => {
        fn $name(c: &mut Cpu) {
            let ra = c.g[RA][0];
            let r = $f(c, $(arg(c, $i)),*);
            done(c, ra, r);
        }
    };
}

void_adapter!(
    a_rider_reset_sub_handle_input,
    rider_reset_sub_handle_input,
    0
);
value_adapter!(
    a_rider_railslide_sub_check_airborne,
    rider_railslide_sub_check_airborne,
    0,
    1
);
value_adapter!(
    a_ai_set_track_paths_buffer,
    ai_set_track_paths_buffer,
    0,
    1,
    2,
    3
);
void_adapter!(
    a_rider_railslide_sub_rotate_stance,
    rider_railslide_sub_rotate_stance,
    0,
    1
);
void_adapter!(
    a_rider_railslide_sub_play_enter_anim,
    rider_railslide_sub_play_enter_anim,
    0,
    1
);

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0012_f398,
        a_rider_reset_sub_handle_input,
        "RiderResetSub_HandleInput",
    ),
    (
        0x0013_2770,
        a_rider_railslide_sub_check_airborne,
        "RiderRailslideSub_CheckAirborne",
    ),
    (
        0x0012_a340,
        a_ai_set_track_paths_buffer,
        "AI_SetTrackPathsBuffer",
    ),
    (
        0x0013_2060,
        a_rider_railslide_sub_rotate_stance,
        "RiderRailslideSub_RotateStance",
    ),
    (
        0x0013_26c8,
        a_rider_railslide_sub_play_enter_anim,
        "RiderRailslideSub_PlayEnterAnim",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};

    const SEEDS: u32 = 300;
    /// The sub-state words the fixtures write raw: the reset flag and fade, the rail spin angle.
    const RS_FLAG: u32 = 0x0;
    const RS_FADE: u32 = 0x4;
    const RAIL_ANGLE: u32 = 0x0;
    /// Rider offsets the fixtures write raw.
    const R_SPEED: u32 = 0x300;
    const R_STANCE: u32 = 0x328;
    const R_FLIP_X: u32 = 0x238;
    const R_FLIP_Y: u32 = 0x240;
    const R_PATH_DISTANCE: u32 = 0x4c4;
    const R_ANIM: u32 = 0x784;
    const R_METRIX: u32 = 0x790;
    /// The gate word of the fakes (the real bodies run when it is off) and its magic.
    const GATE: u32 = DATA + 0x6140;
    const MAGIC: u32 = 0x5e07_0014;
    /// The call counter, the script of answers the scripted callees read, and where the
    /// wrappers store `v0` for the oracle.
    const COUNTER: u32 = DATA + 0x10f00;
    const SCRIPT: u32 = DATA + 0x10f40;
    const RESULT: u32 = DATA + 0x10ff0;
    /// Fixture data.
    const SELF: u32 = DATA + 0x20000;
    const RIDER: u32 = DATA + 0x21000;
    const ANIM: u32 = DATA + 0x23000;
    const SEQ: u32 = DATA + 0x23200;
    const WORLD: u32 = DATA + 0x24000;
    const SECTION: u32 = DATA + 0x24100;
    const AIMAN: u32 = DATA + 0x24200;
    const RIDERS: u32 = DATA + 0x25000;
    const PAD: u32 = DATA + 0x26000;
    const METRIX: u32 = DATA + 0x26100;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn pick(r: &mut Rng, of: &[u32]) -> u32 {
        let i = r.next_u32() as usize % of.len();
        of[i]
    }

    /// A float: mostly one of the given values, sometimes an edge case.
    fn fpick(r: &mut Rng, of: &[f32]) -> u32 {
        match r.next_u32() % 8 {
            0 => r.edge_f32(),
            _ => of[r.next_u32() as usize % of.len()].to_bits(),
        }
    }

    // --- Fake callees (gated by `GATE`: the real bodies run when it is off). --------------------

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    /// The next word of the 16-entry script.
    fn scripted(c: &mut Cpu) -> u32 {
        let n = c.bus.read32(COUNTER);
        c.bus.write32(COUNTER, n + 1);
        c.bus.read32(SCRIPT + 4 * (n % 16))
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident $ans:expr;)*) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c, prev_cell($name), ssx3_ee::$shard::$gen);
                    }
                    let f: fn(&mut Cpu) -> u32 = $ans;
                    let v = f(c);
                    answer(c, v)
                }
            )*

            // Hook the fakes into the override slots (once per process) and open the gate for
            // this machine.
            fn arm(c: &mut Cpu) {
                $(hook(std::ptr::addr_of_mut!(ssx3_ee::$shard::$slot), $name, prev_cell($name));)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_snap s00 OVERRIDE_00112D58 f_00112d58__generated |_| 0;
        fake_path_dir s07 OVERRIDE_0026A8B8 f_0026a8b8__generated |_| 0;
        fake_be_instance s01 OVERRIDE_0014DC80 f_0014dc80__generated |_| 0x0080_1230;
        fake_be_interface s01 OVERRIDE_0014DD58 f_0014dd58__generated |c| scripted(c);
        fake_place s00 OVERRIDE_0011D660 f_0011d660__generated |_| 0;
        fake_reset_motion s00 OVERRIDE_0011DF18 f_0011df18__generated |_| 0;
        fake_metrix_reset s00 OVERRIDE_00119368 f_00119368__generated |c| {
            c.f[0] = 0x3e00_0000 ^ ((c.g[A1][0] as u32) << 12);
            0
        };
        fake_add_boost s00 OVERRIDE_0010E098 f_0010e098__generated |_| 0;
        fake_is_local s00 OVERRIDE_0012F588 f_0012f588__generated |c| scripted(c);
        fake_transition_man s06 OVERRIDE_00230698 f_00230698__generated |_| 0x0080_1500;
        fake_transition_stop s09 OVERRIDE_002E4578 f_002e4578__generated |_| 0;
        fake_interrupt_trick s00 OVERRIDE_00119E38 f_00119e38__generated |_| 0;
        fake_layer_seq s10 OVERRIDE_00311B20 f_00311b20__generated |_| SEQ;
        fake_layer_entry s10 OVERRIDE_00311AE8 f_00311ae8__generated |c| scripted(c);
        fake_play_anim s10 OVERRIDE_003128E8 f_003128e8__generated |_| 0;
        fake_set_sub_state s00 OVERRIDE_0011FEC8 f_0011fec8__generated |_| 0;
        fake_set_main_state s00 OVERRIDE_0011FE78 f_0011fe78__generated |_| 0;
        fake_get_main_state s00 OVERRIDE_0011FE98 f_0011fe98__generated |c| scripted(c);
        fake_flags64 s01 OVERRIDE_001446A0 f_001446a0__generated |c| scripted(c);
        fake_grind_orientation s00 OVERRIDE_00115640 f_00115640__generated |_| 0;
        fake_find_section s05 OVERRIDE_0022E0E0 f_0022e0e0__generated |c| scripted(c);
        fake_path_free s07 OVERRIDE_0026AF00 f_0026af00__generated |_| 0;
        fake_path_set_buffer s07 OVERRIDE_0026AD70 f_0026ad70__generated |_| 0;
        fake_init_track_paths s00 OVERRIDE_00112180 f_00112180__generated |_| 0;
        fake_sin_cos s10 OVERRIDE_0031BE50 f_0031be50__generated |c| {
            // Write the sine and cosine through the pointers, from the angle.
            let (s, k) = (c.g[A0][0] as u32, c.g[A1][0] as u32);
            let angle = c.f[12];
            c.bus.write32(s, angle ^ 0x0012_3456);
            c.bus.write32(k, angle.wrapping_add(0x0100_0000));
            0
        };
        fake_set_grind s00 OVERRIDE_00119918 f_00119918__generated |c| {
            c.f[0] = c.f[12] ^ (c.g[A1][0] as u32).wrapping_mul(0x0001_0001);
            0
        };
        fake_stance_hook s00 OVERRIDE_00116930 f_00116930__generated |_| 0;
    }

    /// A scrambled machine at `entry`, the fakes armed, the stack window zeroed, the script
    /// counter reset, then `fix`.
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
                let mut r = fakes::machine(c, seed, 0x5e07_0014 ^ entry as u64, 0);
                c.pc = entry;
                arm(c);
                for off in (0..0x400).step_by(4) {
                    put32(c, crate::difftest::SP - 0x400 + off, 0);
                }
                put32(c, COUNTER, 0);
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// Wrappers that store `v0` for the oracle (the old body leaves its answer there).
    macro_rules! wrapped {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                let v = c.g[V0][0] as u32;
                c.bus.write32(RESULT, v);
            }
        };
    }

    fn args(c: &mut Cpu, a: &[u32]) {
        for (i, v) in a.iter().enumerate() {
            c.g[[A0, A1, A2, A3][i]][0] = sx(*v);
        }
    }

    wrapped!(old_check_airborne, ssx3_ee::s01::f_00132770__generated);
    wrapped!(typed_check_airborne, a_rider_railslide_sub_check_airborne);

    // Branches: the main state not 1 (answer 0); the layer-2 animation 0xe with the flag test
    // zero (answer 0) or not, or another animation; the stick field of the pad word zero (also
    // with the constant zero: sub state 4) or not (5).
    #[test]
    fn rider_railslide_sub_check_airborne_boundary() {
        run(
            old_check_airborne,
            typed_check_airborne,
            0x0013_2770,
            &|c, r, seed| {
                fill(c, r, SELF, 4);
                put32(c, SELF + RAIL_RIDER, RIDER);
                fill(c, r, RIDER, 0x40);
                put32(c, RIDER + R_ANIM, ANIM);
                // The script: main state, layer animation, flag test.
                let main = pick(r, &[1, 1, 1, 0, 2]);
                put32(c, SCRIPT, main);
                let entry = pick(r, &[0xe, 0xe, 0xe, 3, 0]);
                put32(c, SCRIPT + 4, entry);
                let flag = pick(r, &[0, 1, 1]);
                put32(c, SCRIPT + 8, flag);
                // The pad word: the low six bits are the stick.
                let word = match r.next_u32() % 4 {
                    0 => r.next_u32() & !0x3f,
                    1 => r.next_u32() | 0x20,
                    _ => r.next_u32(),
                };
                put32(c, PAD + 4, word);
                let scale = if seed % 9 == 0 {
                    0
                } else {
                    0.032258063554763794f32.to_bits()
                };
                put32(c, GAME_GP.wrapping_sub(0x7570), scale);
                args(c, &[SELF, PAD]);
            },
        );
    }

    // Branches: style 4, style 3 and the other styles (0, 1, 2, 5, negative), each with `alt`
    // zero and nonzero.
    #[test]
    fn rider_railslide_sub_play_enter_anim_boundary() {
        run(
            ssx3_ee::s01::f_001326c8__generated,
            a_rider_railslide_sub_play_enter_anim,
            0x0013_26c8,
            &|c, r, _seed| {
                fill(c, r, SELF, 4);
                put32(c, SELF + RAIL_RIDER, RIDER);
                fill(c, r, RIDER, 0x400);
                let style = pick(r, &[0, 1, 2, 3, 4, 5, u32::MAX, 3, 4]);
                put32(c, RIDER + R_STANCE, style);
                put32(c, RIDER + R_ANIM, ANIM);
                let alt = pick(r, &[0, 0, 1, 7, u32::MAX]);
                args(c, &[SELF, alt]);
            },
        );
    }

    wrapped!(old_set_paths, ssx3_ee::s00::f_0012a340__generated);
    wrapped!(typed_set_paths, a_ai_set_track_paths_buffer);

    // Branches: the level (script word 0) outside 17..21 or inside it; the interface bytes
    // choosing mode 1 (byte A 5, or byte B 11), mode 2 (byte A 6) or neither; the mode 0, 1, 2,
    // 3 or negative; the level below or at/above 22; the AI manager missing, with no riders
    // (zero or negative) or some (the loop re-reads the count).
    #[test]
    fn ai_set_track_paths_buffer_boundary() {
        run(
            old_set_paths,
            typed_set_paths,
            0x0012_a340,
            &|c, r, _seed| {
                fill(c, r, AIMAN, 0x40);
                let level = pick(
                    r,
                    &[
                        0,
                        0x10,
                        0x11,
                        0x13,
                        0x15,
                        0x16,
                        21,
                        22,
                        23,
                        30,
                        u32::MAX - 4,
                    ],
                );
                put32(c, SCRIPT, level);
                let ignored = r.next_u32();
                put32(c, SCRIPT + 4, ignored);
                let a = pick(r, &[5, 6, 0, 1, 5, 6, 0xff]);
                c.bus.write8(BE_NEW_RACE + BE_NEW_RACE_MODE_A, a as u8);
                let b = pick(r, &[0xb, 0, 0xb, 2]);
                c.bus.write8(BE_NEW_RACE + BE_NEW_RACE_MODE_B, b as u8);
                put32(c, GAME_GP.wrapping_sub(0x848), WORLD);
                put32(c, WORLD + WORLD_SECTION, SECTION);
                let logical = r.next_u32();
                put32(c, SECTION + SECTION_LOGICAL, logical);
                let ai = pick(r, &[0, AIMAN, AIMAN]);
                put32(c, SECTION + SECTION_AI, ai);
                let count = pick(r, &[0, u32::MAX, 1, 2, 4, 3]);
                put32(c, AIMAN + AI_NUM_RIDERS, count);
                for i in 0..4 {
                    let rider = RIDERS + 0x100 * i;
                    put32(c, AIMAN + AI_RIDERS + 4 * i, rider);
                }
                let mode = pick(r, &[0, 1, 2, 3, u32::MAX, 1, 2]);
                let data = DATA + 0x27000 + 0x10 * (r.next_u32() % 8);
                let second = r.next_u32();
                args(c, &[AIMAN, second, mode, data]);
            },
        );
    }

    // Branches: every stance (0, 5, negative: no case; 1..4) in both directions (the plain, the
    // flip with the flag 0 and 1, and the zero spins), the model flips and the angle varied.
    #[test]
    fn rider_railslide_sub_rotate_stance_boundary() {
        run(
            ssx3_ee::s01::f_00132060__generated,
            a_rider_railslide_sub_rotate_stance,
            0x0013_2060,
            &|c, r, seed| {
                fill(c, r, SELF, 4);
                let angle = fpick(r, &[0.0, 1.0, -1.5, 3.0]);
                put32(c, SELF + RAIL_ANGLE, angle);
                put32(c, SELF + RAIL_RIDER, RIDER);
                fill(c, r, RIDER, 0x400);
                let stance = pick(r, &[1, 2, 3, 4, 1, 2, 3, 4, 0, 5, u32::MAX]);
                put32(c, RIDER + R_STANCE, stance);
                put32(c, RIDER + R_ANIM, ANIM);
                put32(c, RIDER + R_METRIX, METRIX);
                for off in [R_FLIP_X, R_FLIP_Y] {
                    let v = fpick(r, &[0.0, 1.0, -2.5, 0.5]);
                    put32(c, RIDER + off, v);
                }
                fill(c, r, ANIM, 0x40);
                // The data-segment vectors and the constants (all different).
                fill(c, r, ROT_BASE, 4);
                for (i, v) in [0.25f32, -1.0, 0.75].into_iter().enumerate() {
                    put32(c, ROT_AXIS + 4 * i as u32, v.to_bits());
                }
                for (off, v) in [
                    (0x7590u32, 1.5707964f32),
                    (0x7580, 1.5707964),
                    (0x758c, -0.785),
                    (0x7588, 0.78),
                    (0x7584, 1.57),
                    (0x757c, 0.79),
                    (0x7578, -0.77),
                    (0x7574, 1.56),
                ] {
                    put32(c, GAME_GP.wrapping_sub(off), v.to_bits());
                }
                let neg = seed % 2;
                args(c, &[SELF, neg]);
            },
        );
    }

    // Branches: the fade above, inside and below the step window (towards 1.0 from either side
    // or clamped); crossing 0.5 or not (the interface answering zero or not, the range byte 2
    // or not; the flag of the second reset zero or not); arriving at 1.0 (a local player or
    // not).
    #[test]
    fn rider_reset_sub_handle_input_boundary() {
        run(
            ssx3_ee::s00::f_0012f398__generated,
            a_rider_reset_sub_handle_input,
            0x0012_f398,
            &|c, r, _seed| {
                fill(c, r, SELF, 4);
                let fade = fpick(
                    r,
                    &[
                        0.0, 0.2, 0.45, 0.5, 0.6, 0.9, 0.99, 1.0, 1.01, 1.5, 2.0, -1.0,
                    ],
                );
                put32(c, SELF + RS_FADE, fade);
                put32(c, SELF + RS_RIDER, RIDER);
                let flag = pick(r, &[0, 1, 5]);
                put32(c, SELF + RS_FLAG, flag);
                fill(c, r, RIDER, 0x400);
                let speed = fpick(r, &[0.0, 1.0, 4.0, 10.0, 20.0, 25.0, 40.0, -4.0, 100.0]);
                put32(c, RIDER + R_SPEED, speed);
                put32(c, RIDER + R_ANIM, ANIM);
                put32(c, RIDER + R_METRIX, METRIX);
                let distance = fpick(r, &[0.0, 12.5, 300.0]);
                put32(c, RIDER + R_PATH_DISTANCE, distance);
                put32(c, GAME_GP.wrapping_sub(0x771c), 0.025f32.to_bits());
                put32(c, GAME_GP.wrapping_sub(0x848), WORLD);
                put32(c, WORLD + WORLD_SECTION, SECTION);
                let range = pick(r, &[2, 2, 0, 1]);
                c.bus.write8(BE_RESET_RANGE_FLAG, range as u8);
                // The script: the interface (zero or not) and the local-player answer (read
                // second when the fade crossed, first otherwise).
                let iface = pick(r, &[0, 1, 1]);
                put32(c, SCRIPT, iface);
                let local = pick(r, &[0, 1, 1]);
                put32(c, SCRIPT + 4, local);
                args(c, &[SELF]);
            },
        );
    }
}
