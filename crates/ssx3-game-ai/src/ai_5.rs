//! `ai` (rider AI and physics), native (`docs/plans/single-loop.md`, cluster n7, list
//! `list-n7-ai-ai-5`): `RiderSpinSub_HandleInput`, the in-air spin/flip input of the rider, once
//! per tick.
//!
//! The rider's fields go through the typed `Rider`; the sub-state object (`this`, the handler's
//! `SpinControl`) through `read_spin_control` / `with_spin_control`, and callees that read or write
//! it through the pointer run inside `lend_whole`. The rider pointer in the sub-state (virtual
//! base, unnamed), the pad words and the animation model stay in guest
//! RAM where the register-level code still reads them, through the named offsets below. Calls into
//! code that is still register-level (the reset/handplant/rail starts, the trick update, the
//! animation controller, the behaviour engine, the metrix, `Math_Atan`) are `gcall`s by address, so
//! the call logs match the old body's. Float constants are read from the `.lit4` pool (or the
//! tuning words next to it) at `gp + offset` exactly as the old body loaded them, so the
//! tick-rate entries (the `1/60` steps) follow the game rate.
//!
//! Floats go through `FpuF32` in the old operation order (they reach RAM, calls and branches);
//! comparisons use the PS2 total order (`lt`/`le`/`eq_s`), `abs.s`/`neg.s` are bit operations,
//! `min.s`/`max.s` keep the operand order of the old code.
//!
//! The stick axes the old body keeps on its stack (the `float[2]` `Input_QuantizeStickDirection`
//! rewrites) are two locals, copied to a 16-byte buffer below `sp` for that one call (the old
//! frame keeps its saved registers from `sp + 0x10` up). `f12` and `f13` are set exactly where the
//! old body set them (the quantizer, the spin direction, the arctangent sites, the metrix amounts
//! and boosts, `AnimController_PlayAnim`), and nowhere else: later callees see the stale value the
//! old body left. The two arctangent kinds differ in that: the stick angle site leaves `f12` alone
//! when `x == 0` (its result is in `f0`), the animation sites always put the angle in `f12`.
//!
//! The landing-blend table of the animation pick (the original's jump table at `0x4581a0`) is
//! the `LANDING` array, read from the image: out-of-range and "join" entries give `0x11f`.
//!
//! Not reproduced on purpose: cycle charges, the stack frame and saved registers, the stale
//! argument registers the old body leaves for callees that do not read them, the register garbage
//! (`v0`, `v1`, `a*`, `f0`..`f9`, `f20`..`f27`) after the function.
//!
//! Uncertain: the 64-bit compares of the old body (the `busy` answer, `-1` for the trick) are done
//! on 32 bits.

use crate::abi::arg;
use crate::call::{Unwound, gcall};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::anim::with_anim;
use ssx3_game_base::race::rider_handler::{SpinControl, read_spin_control, with_spin_control};
use ssx3_game_base::race::{read_air_predictor, read_rider, with_rider};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. ------------------------------------------------

/// `Rider_CheckResetPath(rider, force, 0)`, `Rider_TryStartHandplant(rider, dir)`,
/// `Rider_TryStartRailslide(rider)`, `Rider_HandleBoostInput(rider, 0, 0)`.
const RIDER_CHECK_RESET_PATH: u32 = 0x0011_6120;
const RIDER_TRY_START_HANDPLANT: u32 = 0x0010_7578;
const RIDER_TRY_START_RAILSLIDE: u32 = 0x0010_6848;
const RIDER_HANDLE_BOOST_INPUT: u32 = 0x0011_4130;
/// `RiderSpinSub_UpdateTrick(self, trick, held)` (answers whether a trick plays),
/// `RiderSpinSub_TryReverse(self)`, `RiderSpinSub_SetSpinDirection(self)` (`f12` = flip,
/// `f13` = spin).
const UPDATE_TRICK: u32 = 0x0013_52a8;
const TRY_REVERSE: u32 = 0x0013_5be0;
const SET_SPIN_DIRECTION: u32 = 0x0013_5b30;
/// `AnimController_GetLayerAnimId(model, layer)`, `GetLayerAnimEntry`, `IsLayerAnimFinished`,
/// `GetCurrentAnimLength(model, id)` (answers a float in `f0`), `PlayAnim(model, id, flags)`
/// (`f12` = blend).
const ANIM_GET_LAYER_ANIM_ID: u32 = 0x0031_2aa0;
const ANIM_GET_LAYER_ANIM_ENTRY: u32 = 0x0031_1ae8;
const ANIM_IS_LAYER_ANIM_FINISHED: u32 = 0x0031_2ae8;
const ANIM_GET_CURRENT_ANIM_LENGTH: u32 = 0x0031_2790;
const ANIM_PLAY_ANIM: u32 = 0x0031_28e8;
/// `Input_QuantizeStickDirection(rider, &flip, &spin)` (`f12`, `f13` = the angle and zero).
const INPUT_QUANTIZE_STICK_DIRECTION: u32 = 0x0011_58b8;
/// `RiderMetrix_StartSpinTrick(metrix, switched)`, `SetSpinAmount(metrix)` and
/// `SetFlipAmount(metrix)` (`f12` = amount): each answers a boost in `f0`;
/// `Rider_AddBoost(rider, 1)` takes it in `f12`.
const METRIX_START_SPIN_TRICK: u32 = 0x0011_9c98;
const METRIX_SET_SPIN_AMOUNT: u32 = 0x0011_9898;
const METRIX_SET_FLIP_AMOUNT: u32 = 0x0011_98d8;
const RIDER_ADD_BOOST: u32 = 0x0010_e098;
/// `Math_Atan(f12)` (answers in `f0`).
const MATH_ATAN: u32 = 0x0031_c228;
/// `BELibrary_GetInstance()`, `BELibrary_GetInterface(lib, 3)`,
/// `BECharInt_GetAttrib4Factor(iface, player, character)` (answers a float in `f0`).
const BE_LIBRARY_GET_INSTANCE: u32 = 0x0014_dc80;
const BE_LIBRARY_GET_INTERFACE: u32 = 0x0014_dd58;
const BE_CHAR_INT_GET_ATTRIB4_FACTOR: u32 = 0x0014_95a8;

// --- Guest data. -------------------------------------------------------------------------------

/// The value of `gp` the game runs with (globals are addressed relative to it).
const GP_BASE: u32 = 0x004a_30f0;

/// The pad words: the buttons and the packed stick fields.
const PAD_BUTTONS: u32 = 0x0;
const PAD_STICKS: u32 = 0x4;

/// The sub-state object: the hold mode (0 none, 2 hold with the stick out, 1 hold released, 3
/// parked while a trick plays), the phase (3 idle, 0 started, 1 axes moving, 2 settling), the
/// flip/spin targets and current angles, their running totals, the smoothed velocities, the
/// boost amounts, the rates, the "queued a further half turn" flag, the hold times, the stick
/// angle, the time since release and the rider.
/// The `SpinControl` fields the body uses (the hold mode, the phase, ...), as getters and setters.
type GetF = fn(&SpinControl) -> f32;
type SetF = fn(&mut SpinControl, f32);
type GetI = fn(&SpinControl) -> i32;
type SetI = fn(&mut SpinControl, i32);
const G_MODE: GetI = |s| s.air_adj_state;
const S_MODE: SetI = |s, v| s.air_adj_state = v;
const G_PHASE: GetI = |s| s.spin_state;
const S_PHASE: SetI = |s, v| s.spin_state = v;
const G_TURNED: GetI = |s| s.is_partial_late_spin;
const S_TURNED: SetI = |s, v| s.is_partial_late_spin = v;
const G_FLIP_TARGET: GetF = |s| s.des_flip;
const S_FLIP_TARGET: SetF = |s, v| s.des_flip = v;
const G_SPIN_TARGET: GetF = |s| s.des_spin;
const S_SPIN_TARGET: SetF = |s, v| s.des_spin = v;
const G_FLIP: GetF = |s| s.cur_flip;
const S_FLIP: SetF = |s, v| s.cur_flip = v;
const G_SPIN: GetF = |s| s.cur_spin;
const S_SPIN: SetF = |s, v| s.cur_spin = v;
const G_SPIN_TOTAL: GetF = |s| s.trick_spin;
const S_SPIN_TOTAL: SetF = |s, v| s.trick_spin = v;
const G_FLIP_TOTAL: GetF = |s| s.trick_flip;
const S_FLIP_TOTAL: SetF = |s, v| s.trick_flip = v;
const G_SPIN_VEL: GetF = |s| s.air_adj_spin;
const S_SPIN_VEL: SetF = |s, v| s.air_adj_spin = v;
const G_FLIP_VEL: GetF = |s| s.air_adj_flip;
const S_FLIP_VEL: SetF = |s, v| s.air_adj_flip = v;
const G_SPIN_AMOUNT: GetF = |s| s.total_spin_ang;
const S_SPIN_AMOUNT: SetF = |s, v| s.total_spin_ang = v;
const G_FLIP_AMOUNT: GetF = |s| s.total_flip_ang;
const S_FLIP_AMOUNT: SetF = |s, v| s.total_flip_ang = v;
const G_SPIN_RATE: GetF = |s| s.max_spin_ang_vel;
const S_SPIN_RATE: SetF = |s, v| s.max_spin_ang_vel = v;
const G_FLIP_RATE: GetF = |s| s.max_flip_ang_vel;
const S_FLIP_RATE: SetF = |s, v| s.max_flip_ang_vel = v;
const G_SPIN_HELD: GetF = |s| s.des_spin_input_sec;
const S_SPIN_HELD: SetF = |s, v| s.des_spin_input_sec = v;
const G_FLIP_HELD: GetF = |s| s.des_flip_input_sec;
const S_FLIP_HELD: SetF = |s, v| s.des_flip_input_sec = v;
const S_STICK_ANGLE: SetF = |s, v| s.flip_spin_input_ang = v;
const G_RELEASED: GetF = |s| s.null_flip_spin_input_sec;
const S_RELEASED: SetF = |s, v| s.null_flip_spin_input_sec = v;
const RIDER: u32 = 0x58;

/// The `.lit4` pool entries the body loads, as offsets from `gp`.
const L_PAD_SCALE_HANDPLANT: i32 = -0x7528;
const L_PAD_SCALE: i32 = -0x7524;
const L_IDLE_LIMIT: i32 = -0x7520;
const L_QUANTIZE_ANGLE: i32 = -0x751c;
const L_START_SPIN_RATE: i32 = -0x7518;
const L_START_FLIP_RATE: i32 = -0x7514;
const L_PI_NEAR: i32 = -0x7510;
const L_TWO_PI_NEAR: i32 = -0x750c;
const L_DT_IDLE: i32 = -0x7508;
const L_PI_FAR: i32 = -0x7504;
const L_TWO_PI_FAR: i32 = -0x7500;
const L_IDLE_TARGET_LIMIT: i32 = -0x74fc;
const L_DT_SPIN_HELD: i32 = -0x74f8;
const L_DT_FLIP_HELD: i32 = -0x74f4;
const L_ATTR_K1: i32 = -0x74b8;
const L_ATTR_K2: i32 = -0x74b4;
const L_NO_ANGLE: i32 = -0x74b0;
const L_SPIN_REVERSE_K: i32 = -0x749c;
const L_DEAD_ZONE: i32 = -0x7464;
const L_SPIN_SMOOTH_FLOOR: i32 = -0x7460;
const L_SPIN_SMOOTH_K: i32 = -0x745c;
const L_DT_SPIN: i32 = -0x7458;
const L_FLIP_SMOOTH_FLOOR: i32 = -0x7454;
const L_FLIP_SMOOTH_K: i32 = -0x7450;
const L_DT_FLIP: i32 = -0x744c;
const L_CHANNEL_RATE: i32 = -0x7448;
const L_POSE_ATTR_K: i32 = -0x73ec;
const L_POSE_SPEED_K: i32 = -0x73e8;
const L_LAND_SPEED_K: i32 = -0x73bc;
const L_LAND_FAST: i32 = -0x73b8;
const L_LAND_SLOW: i32 = -0x73b4;
const L_LAND_BOOST_K: i32 = -0x73b0;
const L_LAND_ATTR_K: i32 = -0x73ac;
const L_LAND_MIN_TIME: i32 = -0x73a8;
const L_GRIND_MIN_TIME: i32 = -0x73a4;

/// The tuning words next to the pool (set at run time): the near-target tolerance, the turn
/// limit offset, the spin and flip velocity caps, the flip cap while the stick is out, the
/// half-turn queue limits and the flip velocity cap.
const D_TOLERANCE: i32 = 0x1ba0;
const D_TURN_OFFSET: i32 = 0x1ba4;
const D_SPIN_CAP: i32 = 0x1ba8;
const D_FLIP_CAP: i32 = 0x1bac;
const D_FLIP_CAP_HELD: i32 = 0x1bb0;
const D_SPIN_QUEUE_LIMIT: i32 = 0x1bb4;
const D_FLIP_QUEUE_LIMIT: i32 = 0x1bb8;
const D_FLIP_VEL_CAP: i32 = 0x1bbc;

/// The arctangent sites' constants: (-pi/2, +pi/2, pi added for `y > 0`, pi subtracted
/// otherwise) for `x == 0` and `x < 0`.
const ATAN_STICK: [i32; 4] = [-0x74ac, -0x74a8, -0x74a4, -0x74a0];
const ATAN_CHANNEL: [i32; 4] = [-0x7444, -0x7440, -0x743c, -0x7438];
const ATAN_SPIN_POSE: [i32; 4] = [-0x7418, -0x7414, -0x7410, -0x740c];
const ATAN_FLIP_POSE: [i32; 4] = [-0x73e4, -0x73e0, -0x73dc, -0x73d8];
/// The octant thresholds of each pick (2.749 for `|ang|`, then 1.963, 1.178, 0.393, -1.963,
/// -1.178, -0.393). The flip pose site has no `-0.393` compare (its last two poses are the same
/// animation), so its seventh entry repeats the sixth: that compare can not change the result.
const DIR_CHANNEL: [i32; 7] = [
    -0x7434, -0x7430, -0x742c, -0x7428, -0x7424, -0x7420, -0x741c,
];
const DIR_SPIN_POSE: [i32; 7] = [
    -0x7408, -0x7404, -0x7400, -0x73fc, -0x73f8, -0x73f4, -0x73f0,
];
const DIR_FLIP_POSE: [i32; 7] = [
    -0x73d4, -0x73d0, -0x73cc, -0x73c8, -0x73c4, -0x73c0, -0x73c0,
];

/// The landing blend for the current pose `0x10d..0x128` (the original's jump table at
/// `0x4581a0`); every other pose, and the "join" entries, give `0x11f`.
const LANDING: [u32; 28] = [
    0x132, 0x133, 0x134, 0x135, 0x136, 0x137, 0x138, 0x139, 0x11f, 0x132, 0x133, 0x135, 0x135,
    0x11f, 0x132, 0x133, 0x134, 0x135, 0x11f, 0x11f, 0x132, 0x133, 0x134, 0x135, 0x136, 0x137,
    0x138, 0x139,
];

const ZERO: FpuF32 = FpuF32::ZERO;
const ONE: FpuF32 = FpuF32::ONE;
const MINUS_ONE: FpuF32 = FpuF32(0xbf80_0000);
const HALF: FpuF32 = FpuF32(0x3f00_0000);
const TWO: FpuF32 = FpuF32(0x4000_0000);
const TEN: FpuF32 = FpuF32(0x4120_0000);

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

/// The animation controller's `FrameRateFactor`.
fn set_frame_rate(c: &mut Cpu, anim: u32, v: FpuF32) {
    with_anim(c, anim, |a| a.frame_rate_factor = v.to_f32());
}

/// A float field of the sub-state (a `SpinControl`).
fn getf(c: &mut Cpu, this: u32, g: GetF) -> FpuF32 {
    FpuF32::from_f32(read_spin_control(c, this, g))
}

fn setf(c: &mut Cpu, this: u32, s: SetF, v: FpuF32) {
    with_spin_control(c, this, |x| s(x, v.to_f32()));
}

/// A word field of the sub-state (a `SpinControl`).
fn geti(c: &mut Cpu, this: u32, g: GetI) -> u32 {
    read_spin_control(c, this, g) as u32
}

fn seti(c: &mut Cpu, this: u32, s: SetI, v: u32) {
    with_spin_control(c, this, |x| s(x, v as i32));
}

/// A register-level (or old-body) callee that reads and writes the sub-state through `this`.
fn on_spin_sub(c: &mut Cpu, this: u32, f: impl FnOnce(&mut Cpu) -> R<u32>) -> R<u32> {
    c.lend_whole(&[this], f)
}

// The rider's fields, through the typed `Rider`. Animation channel `n` is `slewed[n]`.

fn anim_model(c: &mut Cpu, rider: u32) -> u32 {
    read_rider(c, rider, |x| x.rider_anim)
}

fn air_predictor(c: &mut Cpu, rider: u32) -> u32 {
    read_rider(c, rider, |x| x.air_predictor)
}

fn metrix_of(c: &mut Cpu, rider: u32) -> u32 {
    read_rider(c, rider, |x| x.metrix)
}

fn stance(c: &mut Cpu, rider: u32) -> u32 {
    read_rider(c, rider, |x| x.is_riding_fakie as u32)
}

fn stance_takeoff(c: &mut Cpu, rider: u32) -> u32 {
    read_rider(c, rider, |x| x.is_goofy_stance as u32)
}

fn player_of(c: &mut Cpu, rider: u32) -> u32 {
    read_rider(c, rider, |x| x.ai_index as u32)
}

fn character_of(c: &mut Cpu, rider: u32) -> u32 {
    read_rider(c, rider, |x| x.stats_index as u32)
}

fn boost_scale(c: &mut Cpu, rider: u32) -> FpuF32 {
    read_rider(c, rider, |x| FpuF32::from_f32(x.power_up_trick_timer))
}

fn set_lean_dir(c: &mut Cpu, rider: u32, v: u32) {
    with_rider(c, rider, |x| x.press_mode = v as i32);
}

fn chan_cur(c: &mut Cpu, rider: u32, n: usize) -> FpuF32 {
    read_rider(c, rider, |x| FpuF32::from_f32(x.slewed[n].cur))
}

fn set_chan_rate(c: &mut Cpu, rider: u32, n: usize, v: FpuF32) {
    with_rider(c, rider, |x| x.slewed[n].rate = v.to_f32());
}

fn set_chan_target(c: &mut Cpu, rider: u32, n: usize, v: FpuF32) {
    with_rider(c, rider, |x| x.slewed[n].target = v.to_f32());
}

/// The rotation speed of the spin (`spin_rate`) or flip (`flip_rate`) axis.
fn rot_speed(c: &mut Cpu, rider: u32, spin: bool) -> FpuF32 {
    read_rider(c, rider, |x| {
        FpuF32::from_f32(if spin { x.spin_rate } else { x.flip_rate })
    })
}

fn set_speed(c: &mut Cpu, rider: u32, spin: bool, v: FpuF32) {
    with_rider(c, rider, |x| {
        if spin {
            x.spin_rate = v.to_f32();
        } else {
            x.flip_rate = v.to_f32();
        }
    });
}

/// A word at `gp + off` (a `.lit4` float or a tuning word).
fn lit(c: &mut Cpu, off: i32) -> FpuF32 {
    FpuF32(rd32(c, GP_BASE.wrapping_add(off as u32)))
}

/// Run `f` with a frame of `size` bytes below `sp` (the buffer a register-level callee fills);
/// `sp` is put back.
fn framed<T>(c: &mut Cpu, size: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let old = c.g[SP][0];
    let buf = (old as u32).wrapping_sub(size);
    c.g[SP][0] = sx(buf);
    let r = f(c, buf);
    c.g[SP][0] = old;
    r
}

/// A signed bit field: `(word << shl) >> shr` (arithmetic).
fn bits(word: u32, shl: u32, shr: u32) -> i32 {
    ((word << shl) as i32) >> shr
}

/// A stick field scaled to a float (`cvt.s.w`, `mul.s`).
fn stick(word: u32, shl: u32, shr: u32, k: FpuF32) -> FpuF32 {
    FpuF32::from_i32(bits(word, shl, shr)) * k
}

/// `BECharInt_GetAttrib4Factor` of the rider's character (through the behaviour engine).
fn attrib4(c: &mut Cpu, this: u32) -> R<FpuF32> {
    let lib = gcall(c, BE_LIBRARY_GET_INSTANCE, [0u32; 0])?;
    let iface = gcall(c, BE_LIBRARY_GET_INTERFACE, [lib, 3])?;
    let rider = rd32(c, this + RIDER);
    let character = character_of(c, rider);
    let player = player_of(c, rider);
    gcall(
        c,
        BE_CHAR_INT_GET_ATTRIB4_FACTOR,
        [iface, player, character],
    )?;
    Ok(FpuF32(c.f[0]))
}

/// The animation id of layer 2 of the rider's model.
fn layer_anim_id(c: &mut Cpu, rider: u32) -> R<u32> {
    let model = anim_model(c, rider);
    gcall(c, ANIM_GET_LAYER_ANIM_ID, [model, 2])
}

/// `atan2(y, x)` as the game computes it: `x == 0` gives zero, +-pi/2 by the sign of `y`,
/// otherwise `Math_Atan(y / x)` shifted by +-pi for `x < 0`. `f12` is set where the old body set
/// it; `axis_f12` says whether the axis cases put their result in `f12` too (the animation
/// sites) or leave it (the stick angle site).
fn atan2(c: &mut Cpu, y: FpuF32, x: FpuF32, l: &[i32; 4], axis_f12: bool) -> R<FpuF32> {
    if x.eq_s(ZERO) {
        if y.eq_s(ZERO) {
            if axis_f12 {
                c.f[12] = y.0;
            }
            return Ok(y);
        }
        let r = if ZERO.le(y) {
            lit(c, l[1])
        } else {
            lit(c, l[0])
        };
        if axis_f12 {
            c.f[12] = r.0;
        }
        return Ok(r);
    }
    c.f[12] = y.div(x).0;
    gcall(c, MATH_ATAN, [0u32; 0])?;
    let mut r = FpuF32(c.f[0]);
    c.f[12] = r.0;
    if x.lt(ZERO) {
        r = if ZERO.lt(y) {
            r + lit(c, l[2])
        } else {
            r - lit(c, l[3])
        };
        c.f[12] = r.0;
    }
    Ok(r)
}

/// The octant of `ang`: `out` = (back, right 3, right 2, right 1, left 3, left 2, left 1,
/// forward).
fn dir8(c: &mut Cpu, ang: FpuF32, l: &[i32; 7], out: [u32; 8]) -> u32 {
    if lit(c, l[0]).lt(ang.abs()) {
        return out[0];
    }
    if lit(c, l[1]).lt(ang) {
        return out[1];
    }
    if lit(c, l[2]).lt(ang) {
        return out[2];
    }
    if lit(c, l[3]).lt(ang) {
        return out[3];
    }
    if ang.lt(lit(c, l[4])) {
        return out[4];
    }
    if ang.lt(lit(c, l[5])) {
        return out[5];
    }
    if ang.lt(lit(c, l[6])) {
        return out[6];
    }
    out[7]
}

/// `-1`, `0` or `+1` as `a` is below, equal to or above `b`.
fn sign(a: FpuF32, b: FpuF32) -> FpuF32 {
    if b.le(a) {
        if b.lt(a) { ONE } else { ZERO }
    } else {
        MINUS_ONE
    }
}

/// Step `cur` toward `target` by at most `step`.
fn approach(cur: FpuF32, target: FpuF32, step: FpuF32) -> FpuF32 {
    if (target + step).lt(cur) {
        cur - step
    } else if cur.lt(target - step) {
        cur + step
    } else {
        target
    }
}

/// How far the speed ramps down: `dist * 10 / max`, kept in `[floor, 1]`.
fn turn_scale(dist: FpuF32, max: FpuF32, floor: FpuF32) -> FpuF32 {
    let v = (dist * TEN).div(max);
    if floor.le(v) { v.min(ONE) } else { floor }
}

/// The turn speed for a distance `dist` (in radians) from the target: the blend of the fast and
/// slow constants, at least `base`.
fn blend_speed(dist: FpuF32, base: FpuF32, k: FpuF32, fast: FpuF32, slow: FpuF32) -> FpuF32 {
    let t = dist * k;
    (t * fast + (ONE - t) * slow).max(base)
}

// --- The phases. -------------------------------------------------------------------------------

/// Phase 0 (started): once the targets are the origin the spin ends when the angles are back
/// at it; while the angles are near their targets the phase moves on; a released stick drops
/// the targets. Answers the (possibly zeroed) stick axes.
fn phase0(c: &mut Cpu, this: u32, mut spin: FpuF32, mut flip: FpuF32) -> (FpuF32, FpuF32) {
    let des_spin = getf(c, this, G_SPIN_TARGET);
    let des_flip = getf(c, this, G_FLIP_TARGET);
    if des_spin.eq_s(ZERO) && des_flip.eq_s(ZERO) {
        spin = ZERO;
        flip = ZERO;
        if getf(c, this, G_SPIN).eq_s(ZERO) && getf(c, this, G_FLIP).eq_s(ZERO) {
            seti(c, this, S_PHASE, 3);
        }
    } else {
        let offset = lit(c, D_TURN_OFFSET);
        let cur_spin = getf(c, this, G_SPIN);
        let spin_limit = lit(c, L_PI_NEAR) - offset;
        let near_spin = (cur_spin - des_spin).abs().lt(spin_limit);
        let near_flip = near_spin && {
            let flip_limit = lit(c, L_TWO_PI_NEAR) - offset;
            let cur_flip = getf(c, this, G_FLIP);
            (cur_flip - des_flip).abs().lt(flip_limit)
        };
        if near_flip {
            seti(c, this, S_PHASE, 1);
        } else if spin.eq_s(ZERO) && flip.eq_s(ZERO) {
            setf(c, this, S_FLIP_TARGET, ZERO);
            setf(c, this, S_SPIN_TARGET, ZERO);
        }
    }
    (spin, flip)
}

/// The constants of one axis' half-turn queue (phase 1): where its angle, target, hold time and
/// rate live and the pool entries it loads.
struct Queue {
    cur: GetF,
    target: GetF,
    set_target: SetF,
    held: GetF,
    rate: GetF,
    set_rate: SetF,
    hold_min: i32,
    pos: i32,
    neg: i32,
    ext_sub: i32,
    ext_add: i32,
    limit: i32,
    slow_k: i32,
    slow_min: i32,
}

const SPIN_QUEUE: Queue = Queue {
    cur: G_SPIN,
    target: G_SPIN_TARGET,
    set_target: S_SPIN_TARGET,
    held: G_SPIN_HELD,
    rate: G_SPIN_RATE,
    set_rate: S_SPIN_RATE,
    hold_min: -0x74f0,
    pos: -0x74ec,
    neg: -0x74e8,
    ext_sub: -0x74e4,
    ext_add: -0x74e0,
    limit: D_SPIN_QUEUE_LIMIT,
    slow_k: -0x74dc,
    slow_min: -0x74d8,
};

const FLIP_QUEUE: Queue = Queue {
    cur: G_FLIP,
    target: G_FLIP_TARGET,
    set_target: S_FLIP_TARGET,
    held: G_FLIP_HELD,
    rate: G_FLIP_RATE,
    set_rate: S_FLIP_RATE,
    hold_min: -0x74d4,
    pos: -0x74d0,
    neg: -0x74cc,
    ext_sub: -0x74c8,
    ext_add: -0x74c4,
    limit: D_FLIP_QUEUE_LIMIT,
    slow_k: -0x74c0,
    slow_min: -0x74bc,
};

/// Queue one more half turn on an axis whose angle is near its target while the stick has been
/// held long enough (longer while the target is at the origin), and slow the rate once the
/// target is far out.
fn queue_half_turn(c: &mut Cpu, this: u32, q: &Queue, input: FpuF32) {
    let cur = getf(c, this, q.cur);
    let des = getf(c, this, q.target);
    let tolerance = lit(c, D_TOLERANCE);
    if !(cur - des).abs().le(tolerance) {
        return;
    }
    let threshold = if des.eq_s(ZERO) {
        lit(c, q.hold_min)
    } else {
        ZERO
    };
    if !threshold.lt(getf(c, this, q.held)) {
        return;
    }
    let next = if des.eq_s(ZERO) {
        seti(c, this, S_TURNED, 1);
        if input.lt(ZERO) {
            lit(c, q.neg)
        } else {
            lit(c, q.pos)
        }
    } else if des.lt(ZERO) {
        des - lit(c, q.ext_sub)
    } else {
        des + lit(c, q.ext_add)
    };
    setf(c, this, q.set_target, next);
    let far = getf(c, this, q.target).abs();
    let limit = lit(c, q.limit);
    if limit.lt(far) {
        let k = lit(c, q.slow_k);
        let min = lit(c, q.slow_min);
        let rate = getf(c, this, q.rate);
        setf(c, this, q.set_rate, (rate * k).max(min));
    }
}

/// Phase 1 (axes moving): released sticks let the targets settle (one turn back after the
/// idle time) and end the phase when the angles are there; a held stick resets the idle time,
/// counts the hold times and queues half turns.
fn phase1(c: &mut Cpu, this: u32, spin: FpuF32, flip: FpuF32, busy: u32) {
    if spin.eq_s(ZERO) && flip.eq_s(ZERO) {
        let dt = lit(c, L_DT_IDLE);
        let idle = getf(c, this, G_RELEASED) + dt;
        setf(c, this, S_RELEASED, idle);
        let mut des_spin = getf(c, this, G_SPIN_TARGET);
        let cur_spin = getf(c, this, G_SPIN);
        let pi = lit(c, L_PI_FAR);
        if pi.lt((des_spin - cur_spin).abs()) {
            des_spin = if des_spin.lt(ZERO) {
                des_spin + pi
            } else {
                des_spin - pi
            };
        }
        let mut des_flip = getf(c, this, G_FLIP_TARGET);
        let cur_flip = getf(c, this, G_FLIP);
        let two_pi = lit(c, L_TWO_PI_FAR);
        if two_pi.lt((des_flip - cur_flip).abs()) {
            des_flip = if des_flip.lt(ZERO) {
                des_flip + two_pi
            } else {
                des_flip - two_pi
            };
        }
        let limit = lit(c, L_IDLE_TARGET_LIMIT);
        let idle = getf(c, this, G_RELEASED);
        let mut tolerance = ZERO;
        if limit.lt(idle) {
            setf(c, this, S_SPIN_TARGET, des_spin);
            setf(c, this, S_FLIP_TARGET, des_flip);
            tolerance = lit(c, D_TOLERANCE);
        }
        let cur_spin = getf(c, this, G_SPIN);
        let near = (des_spin - cur_spin).abs().le(tolerance) && {
            let cur_flip = getf(c, this, G_FLIP);
            (des_flip - cur_flip).abs().le(tolerance)
        };
        if near {
            seti(c, this, S_PHASE, 2);
        }
    } else {
        setf(c, this, S_RELEASED, ZERO);
        if spin.eq_s(ZERO) {
            setf(c, this, S_SPIN_HELD, ZERO);
        } else {
            let dt = lit(c, L_DT_SPIN_HELD);
            let held = getf(c, this, G_SPIN_HELD) + dt;
            setf(c, this, S_SPIN_HELD, held);
        }
        if flip.eq_s(ZERO) {
            setf(c, this, S_FLIP_HELD, ZERO);
        } else {
            let dt = lit(c, L_DT_FLIP_HELD);
            let held = getf(c, this, G_FLIP_HELD) + dt;
            setf(c, this, S_FLIP_HELD, held);
        }
        queue_half_turn(c, this, &SPIN_QUEUE, spin);
        queue_half_turn(c, this, &FLIP_QUEUE, flip);
        if busy != 0 {
            seti(c, this, S_TURNED, 1);
        }
    }
}

/// Phase 2 (settling): the hold mode ends and the sticks read as released; at the targets the
/// spin is over (phase 3), otherwise a reversal may start, or the flip lean follows the angle.
/// Answers the flip lean.
fn phase2(c: &mut Cpu, this: u32, busy: u32, mut flip_adj: FpuF32) -> R<FpuF32> {
    seti(c, this, S_MODE, 0);
    let cur_spin = getf(c, this, G_SPIN);
    let des_spin = getf(c, this, G_SPIN_TARGET);
    let at_spin = cur_spin.eq_s(des_spin);
    let at_flip = at_spin && {
        let cur_flip = getf(c, this, G_FLIP);
        let des_flip = getf(c, this, G_FLIP_TARGET);
        cur_flip.eq_s(des_flip)
    };
    if at_flip {
        setf(c, this, S_SPIN, ZERO);
        seti(c, this, S_PHASE, 3);
        setf(c, this, S_SPIN_TARGET, ZERO);
        setf(c, this, S_FLIP, ZERO);
        setf(c, this, S_FLIP_TARGET, ZERO);
        seti(c, this, S_TURNED, 0);
        return Ok(flip_adj);
    }
    let mut lean = true;
    if busy == 0 {
        let rider = rd32(c, this + RIDER);
        if layer_anim_id(c, rider)? != 0x120 {
            on_spin_sub(c, this, |c| gcall(c, TRY_REVERSE, [this]))?;
            lean = false;
        }
    }
    if lean {
        let des_flip = getf(c, this, G_FLIP_TARGET);
        let cur_flip = getf(c, this, G_FLIP);
        if !des_flip.eq_s(cur_flip)
            && ((cur_flip.lt(ZERO) && ZERO.lt(flip_adj))
                || (ZERO.lt(cur_flip) && flip_adj.lt(ZERO)))
        {
            flip_adj = -flip_adj;
        }
    }
    Ok(flip_adj)
}

/// The rotation speed of one axis (rider `+0x2dc` / `+0x2e0`): zero at the target, a capped
/// reversal speed against the target, else the axis' rate (slowed down near the target while the
/// other stick axis is out), scaled by the character factor and the boost scale.
struct RateAxis {
    target: GetF,
    cur: GetF,
    rate: GetF,
    spin: bool,
    reverse_k: i32,
    k: i32,
    fast: i32,
    slow: i32,
    ramp: i32,
    ramp_add: i32,
    boost: i32,
}

const SPIN_AXIS: RateAxis = RateAxis {
    target: G_SPIN_TARGET,
    cur: G_SPIN,
    rate: G_SPIN_RATE,
    spin: true,
    reverse_k: L_SPIN_REVERSE_K,
    k: -0x7498,
    fast: -0x7494,
    slow: -0x7490,
    ramp: -0x748c,
    ramp_add: -0x7488,
    boost: -0x7484,
};

const FLIP_AXIS: RateAxis = RateAxis {
    target: G_FLIP_TARGET,
    cur: G_FLIP,
    rate: G_FLIP_RATE,
    spin: false,
    reverse_k: -0x7480,
    k: -0x747c,
    fast: -0x7478,
    slow: -0x7474,
    ramp: -0x7470,
    ramp_add: -0x746c,
    boost: -0x7468,
};

fn update_speed(
    c: &mut Cpu,
    this: u32,
    a: &RateAxis,
    own: FpuF32,
    other: FpuF32,
    k1: FpuF32,
    k2: FpuF32,
) {
    let rider = rd32(c, this + RIDER);
    let des = getf(c, this, a.target);
    let cur = getf(c, this, a.cur);
    if des.eq_s(cur) {
        set_speed(c, rider, a.spin, ZERO);
        return;
    }
    if (own * des).lt(ZERO) {
        let cap = k1 * lit(c, a.reverse_k);
        let rate = getf(c, this, a.rate);
        set_speed(c, rider, a.spin, rate.min(cap));
        return;
    }
    if !own.eq_s(ZERO) {
        let rate = getf(c, this, a.rate);
        set_speed(c, rider, a.spin, rate);
    } else {
        let diff = cur - des;
        let mut speed = getf(c, this, a.rate);
        if other.eq_s(ZERO) {
            let k = lit(c, a.k);
            let fast = lit(c, a.fast);
            let slow = lit(c, a.slow);
            speed = blend_speed(diff.abs(), speed, k, fast, slow);
        }
        let tolerance = lit(c, D_TOLERANCE);
        let ratio = diff.abs().div(tolerance);
        let v = if ratio.le(ONE) {
            let ramp = lit(c, a.ramp);
            let add = lit(c, a.ramp_add);
            speed * (ratio * ramp + add)
        } else {
            speed
        };
        set_speed(c, rider, a.spin, v);
    }
    let speed = rot_speed(c, rider, a.spin) * k2;
    set_speed(c, rider, a.spin, speed);
    if ZERO.lt(boost_scale(c, rider)) {
        let boost = lit(c, a.boost);
        let speed = rot_speed(c, rider, a.spin) * boost;
        set_speed(c, rider, a.spin, speed);
    }
}

/// The animation pick of the trick layer (only while no trick plays and the layer is not on
/// `0x120`): the lean poses while the velocities are out, the spin poses of the stick direction,
/// the standing pose, the turn poses, the landing blends and the grind poses. Answers the
/// animation to play and sets the model's playback speed where the pick does.
fn pick_anim(c: &mut Cpu, this: u32, cur: u32, state0: u32, spin: FpuF32, flip: FpuF32) -> R<u32> {
    let mut anim = cur;
    let spin_vel = getf(c, this, G_SPIN_VEL);
    let moving = !spin_vel.eq_s(ZERO) || !getf(c, this, G_FLIP_VEL).eq_s(ZERO);
    let phase = geti(c, this, G_PHASE);
    if moving {
        let rider = rd32(c, this + RIDER);
        let model = anim_model(c, rider);
        if gcall(c, ANIM_GET_LAYER_ANIM_ENTRY, [model, 2])? != 9 {
            let rider = rd32(c, this + RIDER);
            let mut x = chan_cur(c, rider, 14);
            if stance(c, rider) != 0 {
                x = -x;
            }
            let y = chan_cur(c, rider, 13);
            let ang = atan2(c, y, x, &ATAN_CHANNEL, true)?;
            anim = dir8(
                c,
                ang,
                &DIR_CHANNEL,
                [0x129, 0x12a, 0x12b, 0x12c, 0x130, 0x12f, 0x12e, 0x12d],
            );
        }
    } else if state0 == 3 && phase < 2 {
        let rider = rd32(c, this + RIDER);
        let x = if stance(c, rider) != 0 { -spin } else { spin };
        let ang = atan2(c, flip, x, &ATAN_SPIN_POSE, true)?;
        anim = dir8(
            c,
            ang,
            &DIR_SPIN_POSE,
            [0x10e, 0x112, 0x110, 0x111, 0x114, 0x10f, 0x113, 0x10d],
        );
        let factor = attrib4(c, this)?;
        let rider = rd32(c, this + RIDER);
        let k = lit(c, L_POSE_ATTR_K);
        let flip_speed = rot_speed(c, rider, false);
        let spin_speed = rot_speed(c, rider, true);
        let scale = lit(c, L_POSE_SPEED_K);
        let speed = (factor * k + ONE) * flip_speed.max(spin_speed) * scale;
        let model = anim_model(c, rider);
        set_frame_rate(c, model, speed);
    } else if phase == 0
        && getf(c, this, G_SPIN_TARGET).eq_s(ZERO)
        && getf(c, this, G_FLIP_TARGET).eq_s(ZERO)
    {
        anim = 0x11f;
    } else if phase == 1 {
        if geti(c, this, G_TURNED) != 0 {
            let rider = rd32(c, this + RIDER);
            let model = anim_model(c, rider);
            if gcall(c, ANIM_GET_LAYER_ANIM_ENTRY, [model, 2])? == 2 {
                let at_spin = getf(c, this, G_SPIN).eq_s(getf(c, this, G_SPIN_TARGET));
                let at_target = at_spin && getf(c, this, G_FLIP).eq_s(getf(c, this, G_FLIP_TARGET));
                if !at_target {
                    let rider = rd32(c, this + RIDER);
                    let model = anim_model(c, rider);
                    let finished = gcall(c, ANIM_IS_LAYER_ANIM_FINISHED, [model, 2])?;
                    if finished != 0 || anim == 0x11f {
                        let des_flip = getf(c, this, G_FLIP_TARGET);
                        let cur_flip = getf(c, this, G_FLIP);
                        let y = sign(des_flip, cur_flip);
                        let des_spin = getf(c, this, G_SPIN_TARGET);
                        let cur_spin = getf(c, this, G_SPIN);
                        let x = sign(des_spin, cur_spin);
                        let rider = rd32(c, this + RIDER);
                        let x = if stance(c, rider) != 0 { -x } else { x };
                        let ang = atan2(c, y, x, &ATAN_FLIP_POSE, true)?;
                        anim = dir8(
                            c,
                            ang,
                            &DIR_FLIP_POSE,
                            [0x126, 0x126, 0x125, 0x125, 0x128, 0x128, 0x127, 0x127],
                        );
                    }
                }
            }
        }
    } else if state0 != 2 && phase == 2 {
        let idx = anim.wrapping_sub(0x10d);
        anim = if idx < LANDING.len() as u32 {
            LANDING[idx as usize]
        } else {
            0x11f
        };
        if anim != cur {
            let rider = rd32(c, this + RIDER);
            let model = anim_model(c, rider);
            gcall(c, ANIM_GET_CURRENT_ANIM_LENGTH, [model, anim])?;
            let len = FpuF32(c.f[0]);
            let spin_dist = (getf(c, this, G_SPIN) - getf(c, this, G_SPIN_TARGET)).abs();
            let flip_dist = (getf(c, this, G_FLIP) - getf(c, this, G_FLIP_TARGET)).abs();
            let k = lit(c, L_LAND_SPEED_K);
            let fast = lit(c, L_LAND_FAST);
            let slow = lit(c, L_LAND_SLOW);
            let spin_rate = getf(c, this, G_SPIN_RATE);
            let flip_rate = getf(c, this, G_FLIP_RATE);
            let spin_speed = blend_speed(spin_dist, spin_rate, k, fast, slow);
            let flip_speed = blend_speed(flip_dist, flip_rate, k, fast, slow);
            let flip_time = flip_dist.div(flip_speed);
            let mut time = spin_dist.div(spin_speed);
            if time.lt(flip_time) {
                time = flip_time;
            }
            let rider = rd32(c, this + RIDER);
            if ZERO.lt(boost_scale(c, rider)) {
                time = time * lit(c, L_LAND_BOOST_K);
            }
            let factor = attrib4(c, this)?;
            let k = lit(c, L_LAND_ATTR_K);
            let min_time = lit(c, L_LAND_MIN_TIME);
            time = time * ONE.div(factor * k + ONE);
            let rider = rd32(c, this + RIDER);
            let rate = if min_time.lt(time) {
                len.div(time)
            } else {
                TWO
            };
            let model = anim_model(c, rider);
            set_frame_rate(c, model, rate.min(TWO));
        }
    } else {
        let rider = rd32(c, this + RIDER);
        let state = air_predictor(c, rider);
        let (kind, end, pos) = read_air_predictor(c, state, |a| {
            (
                a.sim_state,
                FpuF32::from_f32(a.total_air_time),
                FpuF32::from_f32(a.cur_air_time),
            )
        });
        if kind == 1 || kind == 3 {
            let remaining = end - pos;
            let model = anim_model(c, rider);
            gcall(c, ANIM_GET_CURRENT_ANIM_LENGTH, [model, 0x131])?;
            let len = FpuF32(c.f[0]);
            if anim == 0x11f {
                if remaining.le(len) {
                    let min_time = lit(c, L_GRIND_MIN_TIME);
                    let rider = rd32(c, this + RIDER);
                    let r = if min_time.lt(remaining) {
                        len.div(remaining)
                    } else {
                        ONE
                    };
                    anim = 0x131;
                    let model = anim_model(c, rider);
                    set_frame_rate(c, model, r.min(TWO));
                }
            } else if anim == 0x131 && len.lt(remaining) {
                anim = 0x11f;
            }
        }
    }
    Ok(anim)
}

// --- RiderSpinSub_HandleInput. -----------------------------------------------------------------

/// `void RiderSpinSub_HandleInput(RiderSpinSub* this, Pad* pad)` (0x133308): the rider's in-air
/// spin/flip input, once per tick.
///
/// - Reset (`Rider_CheckResetPath`, pad bit 12), handplant (bit 13 while idle) and a rail jump
///   (`Rider_TryStartRailslide`) take over and end the function when they start.
/// - The stick axes (6-bit signed fields scaled by a `.lit4` constant) and the spin-hold bit
///   update the hold mode; `RiderSpinSub_UpdateTrick` runs (it answers non-zero while a trick
///   plays); the lean direction goes to the rider; `Rider_HandleBoostInput`.
/// - Phase 3 (idle): a stick push starts a spin (unless the layer plays `0x120` or
///   `RiderSpinSub_TryReverse` takes it): quantized stick direction, the spin direction, the start
///   rates and the metrix boost.
/// - Phases 0..2 move the targets by half turns while the stick is held, count the hold times and
///   end the spin once the rotation reached its targets with the stick released.
/// - The rotation speeds come from the rates, the distance to the target and the character's
///   attribute factor; the lean velocities are smoothed; the rotation steps toward its targets;
///   the amounts go to the metrix (boost).
/// - Finally the trick-layer animation is picked and played when it changed.
pub fn rider_spin_sub_handle_input(c: &mut Cpu, this: u32, pad: u32) -> R<()> {
    // Reset, handplant and rail jump take over.
    let buttons = rd32(c, pad + PAD_BUTTONS);
    let rider = rd32(c, this + RIDER);
    let force = ((buttons as i32) >> 12) as u32 & 1;
    if gcall(c, RIDER_CHECK_RESET_PATH, [rider, force, 0])? != 0 {
        return Ok(());
    }
    if (rd32(c, pad + PAD_BUTTONS) & 0x2000) != 0 && geti(c, this, G_PHASE) == 3 {
        let sticks = rd32(c, pad + PAD_STICKS);
        let k = lit(c, L_PAD_SCALE_HANDPLANT);
        let lean = stick(sticks, 20, 26, k);
        let rider = rd32(c, this + RIDER);
        if gcall(c, RIDER_TRY_START_HANDPLANT, [rider, HALF.lt(lean) as u32])? != 0 {
            return Ok(());
        }
    }
    let rider = rd32(c, this + RIDER);
    if gcall(c, RIDER_TRY_START_RAILSLIDE, [rider])? != 0 {
        return Ok(());
    }

    // The stick axes: the flip and spin of the stick, and the adjusts of the lean fields.
    let sticks = rd32(c, pad + PAD_STICKS);
    let buttons = rd32(c, pad + PAD_BUTTONS);
    let k = lit(c, L_PAD_SCALE);
    let mut flip = stick(sticks, 26, 26, k);
    let mut spin = stick(buttons, 2, 26, k);
    let mut flip_adj = stick(sticks, 20, 26, k);
    let mut spin_adj = stick(sticks, 14, 26, k);
    let mut trick = c.lb(pad + PAD_BUTTONS + 2) as u32;

    // The hold mode.
    let mode = geti(c, this, G_MODE);
    if mode == 0 {
        if (buttons & 0x8000) != 0 && (!spin_adj.eq_s(ZERO) || !flip_adj.eq_s(ZERO)) {
            seti(c, this, S_MODE, 2);
        }
    } else if !spin.eq_s(ZERO) || !flip.eq_s(ZERO) {
        seti(c, this, S_MODE, 0);
    }
    if geti(c, this, G_MODE) == 2 {
        if (rd32(c, pad + PAD_BUTTONS) & 0x8000) != 0 {
            trick = 0xffff_ffff;
        } else {
            seti(c, this, S_MODE, 1);
        }
    }
    if geti(c, this, G_MODE).wrapping_sub(1) < 2 {
        if spin_adj.eq_s(ZERO) && flip_adj.eq_s(ZERO) {
            let limit = lit(c, L_IDLE_LIMIT);
            if limit.lt(getf(c, this, G_RELEASED)) {
                seti(c, this, S_MODE, 0);
            }
        }
        if spin.eq_s(ZERO) {
            spin = spin_adj;
        }
        if flip.eq_s(ZERO) {
            flip = flip_adj;
        }
        spin_adj = ZERO;
        flip_adj = ZERO;
    }

    // The trick update; a parked hold mode ends once no trick plays.
    let held = ((rd32(c, pad + PAD_BUTTONS) as i32) >> 14) as u32 & 1;
    let busy = on_spin_sub(c, this, |c| gcall(c, UPDATE_TRICK, [this, trick, held]))?;
    if busy == 0 && geti(c, this, G_MODE) == 3 {
        seti(c, this, S_MODE, 0);
    }

    // The lean direction from the stick, and the lean cap.
    let rider = rd32(c, this + RIDER);
    set_lean_dir(c, rider, 0);
    let dir = bits(rd32(c, pad + PAD_STICKS), 12, 30);
    let mut max_flip = lit(c, D_FLIP_CAP);
    let push = if dir == -1 {
        MINUS_ONE
    } else if dir == 1 {
        ONE
    } else {
        ZERO
    };
    if !push.eq_s(ZERO) {
        flip_adj = push;
        let vel = getf(c, this, G_FLIP_VEL);
        max_flip = lit(c, D_FLIP_CAP_HELD);
        let lean = if vel.lt(ZERO) || (vel.eq_s(ZERO) && flip_adj.lt(ZERO)) {
            2
        } else {
            1
        };
        let rider = rd32(c, this + RIDER);
        set_lean_dir(c, rider, lean);
    }
    let rider = rd32(c, this + RIDER);
    gcall(c, RIDER_HANDLE_BOOST_INPUT, [rider, 0, 0])?;

    // A running trick parks the hold mode; an idle spin starts on a stick push.
    let state0 = geti(c, this, G_PHASE);
    if busy != 0 {
        spin_adj = ZERO;
        flip_adj = ZERO;
        if geti(c, this, G_MODE) == 0 {
            seti(c, this, S_MODE, 3);
        }
    } else if state0 == 3 {
        let rider = rd32(c, this + RIDER);
        if layer_anim_id(c, rider)? != 0x120
            && on_spin_sub(c, this, |c| gcall(c, TRY_REVERSE, [this]))? == 0
            && (!spin.eq_s(ZERO) || !flip.eq_s(ZERO))
        {
            let rider = rd32(c, this + RIDER);
            c.f[12] = lit(c, L_QUANTIZE_ANGLE).0;
            c.f[13] = ZERO.0;
            (flip, spin) = framed(c, 0x10, |c, buf| {
                wrf(c, buf, flip);
                wrf(c, buf + 4, spin);
                gcall(c, INPUT_QUANTIZE_STICK_DIRECTION, [rider, buf, buf + 4])?;
                Ok((rdf(c, buf), rdf(c, buf + 4)))
            })?;
            c.f[12] = flip.0;
            c.f[13] = spin.0;
            on_spin_sub(c, this, |c| gcall(c, SET_SPIN_DIRECTION, [this]))?;
            let start_spin = lit(c, L_START_SPIN_RATE);
            let rider = rd32(c, this + RIDER);
            setf(c, this, S_FLIP_AMOUNT, ZERO);
            setf(c, this, S_SPIN_AMOUNT, ZERO);
            setf(c, this, S_SPIN_RATE, start_spin);
            set_speed(c, rider, true, start_spin);
            let start_flip = lit(c, L_START_FLIP_RATE);
            let rider = rd32(c, this + RIDER);
            setf(c, this, S_FLIP_RATE, start_flip);
            set_speed(c, rider, false, start_flip);
            seti(c, this, S_PHASE, 0);
            let rider = rd32(c, this + RIDER);
            let stance = stance(c, rider);
            let takeoff = stance_takeoff(c, rider);
            let metrix = metrix_of(c, rider);
            gcall(
                c,
                METRIX_START_SPIN_TRICK,
                [metrix, (stance != takeoff) as u32],
            )?;
            let rider = rd32(c, this + RIDER);
            c.f[12] = c.f[0];
            gcall(c, RIDER_ADD_BOOST, [rider, 1])?;
        }
    }

    // The phases.
    match geti(c, this, G_PHASE) {
        0 => (spin, flip) = phase0(c, this, spin, flip),
        1 => phase1(c, this, spin, flip, busy),
        2 => {
            (spin, flip) = (ZERO, ZERO);
            flip_adj = phase2(c, this, busy, flip_adj)?;
        }
        _ => {}
    }

    // The character factor, the stick angle and the rotation speeds.
    let factor = attrib4(c, this)?;
    let k1 = ONE.div(factor * lit(c, L_ATTR_K1) + ONE);
    let factor = attrib4(c, this)?;
    let k2 = factor * lit(c, L_ATTR_K2) + ONE;
    let angle = if flip.eq_s(ZERO) && spin.eq_s(ZERO) {
        lit(c, L_NO_ANGLE)
    } else {
        atan2(c, flip, spin, &ATAN_STICK, false)?
    };
    setf(c, this, S_STICK_ANGLE, angle);
    update_speed(c, this, &SPIN_AXIS, spin, flip, k1, k2);
    update_speed(c, this, &FLIP_AXIS, flip, spin, k1, k2);

    // The lean adjusts: a dead zone, then the smoothed velocities and the rotation steps.
    let dead = lit(c, L_DEAD_ZONE);
    if spin_adj.abs().lt(dead) {
        spin_adj = ZERO;
    }
    if flip_adj.abs().lt(dead) {
        flip_adj = ZERO;
    }
    let spin0 = getf(c, this, G_SPIN);
    let flip0 = getf(c, this, G_FLIP);
    let rider = rd32(c, this + RIDER);

    let spin_cap = lit(c, D_SPIN_CAP);
    let vel = getf(c, this, G_SPIN_VEL);
    let target = if spin_adj.lt(ZERO) {
        -spin_cap
    } else if spin_adj.le(ZERO) {
        vel
    } else {
        spin_cap
    };
    let floor = lit(c, L_SPIN_SMOOTH_FLOOR);
    let scale = turn_scale((target - vel).abs(), spin_cap, floor);
    let smooth = lit(c, L_SPIN_SMOOTH_K);
    let step = (spin_adj.abs() * HALF + HALF) * (scale * smooth);
    let new_vel = approach(vel, target, step);
    setf(c, this, S_SPIN_VEL, new_vel);
    let cur = getf(c, this, G_SPIN);
    let des = getf(c, this, G_SPIN_TARGET);
    if cur.lt(des) {
        setf(c, this, S_SPIN, des.min(cur + new_vel - vel));
    } else if des.lt(cur) {
        setf(c, this, S_SPIN, des.max(cur + new_vel - vel));
    }
    let dt = lit(c, L_DT_SPIN);
    let speed = rot_speed(c, rider, true);
    let des = getf(c, this, G_SPIN_TARGET);
    let old = getf(c, this, G_SPIN);
    let next = approach(old, des, speed * dt);
    setf(c, this, S_SPIN, next);
    let total = getf(c, this, G_SPIN_TOTAL) + (next - old);
    setf(c, this, S_SPIN_TOTAL, total);

    let flip_cap = lit(c, D_FLIP_CAP);
    let vel = getf(c, this, G_FLIP_VEL);
    let mut target = if flip_adj.lt(ZERO) {
        -max_flip
    } else if flip_adj.le(ZERO) {
        vel
    } else {
        max_flip
    };
    if ZERO.lt(target) {
        target = lit(c, D_FLIP_VEL_CAP).min(target);
    }
    let floor = lit(c, L_FLIP_SMOOTH_FLOOR);
    let scale = turn_scale((target - vel).abs(), flip_cap, floor);
    let smooth = lit(c, L_FLIP_SMOOTH_K);
    let step = (flip_adj.abs() * HALF + HALF) * (scale * smooth);
    let new_vel = approach(vel, target, step);
    setf(c, this, S_FLIP_VEL, new_vel);
    let cur = getf(c, this, G_FLIP);
    let des = getf(c, this, G_FLIP_TARGET);
    if cur.lt(des) {
        setf(c, this, S_FLIP, des.min(cur + new_vel - vel));
    } else if des.lt(cur) {
        setf(c, this, S_FLIP, des.max(cur + new_vel - vel));
    }
    let dt = lit(c, L_DT_FLIP);
    let speed = rot_speed(c, rider, false);
    let des = getf(c, this, G_FLIP_TARGET);
    let old = getf(c, this, G_FLIP);
    let next = approach(old, des, speed * dt);
    let spin_now = getf(c, this, G_SPIN);
    let flip_total = getf(c, this, G_FLIP_TOTAL) + (next - old);
    let spin_amount = getf(c, this, G_SPIN_AMOUNT);
    let flip_amount = getf(c, this, G_FLIP_AMOUNT);
    setf(c, this, S_FLIP, next);
    setf(c, this, S_FLIP_TOTAL, flip_total);
    setf(c, this, S_SPIN_AMOUNT, spin_amount + (spin_now - spin0));
    setf(c, this, S_FLIP_AMOUNT, flip_amount + (next - flip0));

    // The amounts go to the metrix, which answers boost.
    let rider = rd32(c, this + RIDER);
    let mut amount = getf(c, this, G_SPIN_AMOUNT);
    if stance_takeoff(c, rider) != 0 {
        amount = -amount;
    }
    let metrix = metrix_of(c, rider);
    c.f[12] = amount.0;
    gcall(c, METRIX_SET_SPIN_AMOUNT, [metrix])?;
    let rider = rd32(c, this + RIDER);
    c.f[12] = c.f[0];
    gcall(c, RIDER_ADD_BOOST, [rider, 1])?;
    let rider = rd32(c, this + RIDER);
    c.f[12] = getf(c, this, G_FLIP_AMOUNT).0;
    let metrix = metrix_of(c, rider);
    gcall(c, METRIX_SET_FLIP_AMOUNT, [metrix])?;
    let rider = rd32(c, this + RIDER);
    c.f[12] = c.f[0];
    gcall(c, RIDER_ADD_BOOST, [rider, 1])?;

    // The animation channels follow the velocities, then the trick layer picks its animation.
    let rider = rd32(c, this + RIDER);
    let cur = layer_anim_id(c, rider)?;
    let inv_spin = ONE.div(lit(c, D_SPIN_CAP));
    let inv_flip = ONE.div(lit(c, D_FLIP_CAP));
    let blend = lit(c, L_CHANNEL_RATE);
    let rider = rd32(c, this + RIDER);
    let spin_vel = getf(c, this, G_SPIN_VEL);
    set_chan_rate(c, rider, 14, blend);
    set_chan_target(c, rider, 14, spin_vel * inv_spin);
    let flip_vel = getf(c, this, G_FLIP_VEL);
    set_chan_rate(c, rider, 13, blend);
    set_chan_target(c, rider, 13, flip_vel * inv_flip);

    let mut anim = cur;
    if busy == 0 && cur != 0x120 {
        anim = pick_anim(c, this, cur, state0, spin, flip)?;
    }
    if anim != cur {
        let rider = rd32(c, this + RIDER);
        let model = anim_model(c, rider);
        c.f[12] = MINUS_ONE.0;
        gcall(c, ANIM_PLAY_ANIM, [model, anim, 0])?;
        let rider = rd32(c, this + RIDER);
        let model = anim_model(c, rider);
        set_frame_rate(c, model, ONE);
    }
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

fn a_rider_spin_sub_handle_input(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = rider_spin_sub_handle_input(c, arg(c, 0), arg(c, 1));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[(
    0x0013_3308,
    a_rider_spin_sub_handle_input,
    "RiderSpinSub_HandleInput",
)];

#[cfg(test)]
mod tests {
    use super::*;
    use ssx3_game_base::difftest::Portable as _;

    const MODE: u32 = 0x0;
    const PHASE: u32 = 0xc;
    const FLIP_TARGET: u32 = 0x10;
    const SPIN_TARGET: u32 = 0x14;
    const FLIP: u32 = 0x18;
    const SPIN: u32 = 0x1c;
    const SPIN_TOTAL: u32 = 0x20;
    const FLIP_TOTAL: u32 = 0x24;
    const SPIN_VEL: u32 = 0x28;
    const FLIP_VEL: u32 = 0x2c;
    const SPIN_AMOUNT: u32 = 0x30;
    const FLIP_AMOUNT: u32 = 0x34;
    const SPIN_RATE: u32 = 0x38;
    const FLIP_RATE: u32 = 0x3c;
    const TURNED: u32 = 0x44;
    const SPIN_HELD: u32 = 0x48;
    const FLIP_HELD: u32 = 0x4c;
    const STICK_ANGLE: u32 = 0x50;
    const RELEASED: u32 = 0x54;
    const R_CH13_CUR: u32 = 0x28c;
    const R_CH14_CUR: u32 = 0x298;
    const R_SPIN_SPEED: u32 = 0x2dc;
    const R_FLIP_SPEED: u32 = 0x2e0;
    const R_BOOST_SCALE: u32 = 0x2ec;
    const R_STANCE: u32 = 0x320;
    const R_STANCE_TAKEOFF: u32 = 0x324;
    const R_ANIM: u32 = 0x784;
    const R_ANIM_STATE: u32 = 0x788;
    const R_METRIX: u32 = 0x790;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, elf_image, fill, put_equal_floats, put_floats};

    const SEEDS: u32 = 1500;
    /// The gate word of the fakes (the real bodies run when it is off) and its magic.
    const GATE: u32 = DATA + 0x61f0;
    const MAGIC: u32 = 0x5e07_001f;
    /// The call counter, and the words the fakes answer from: the animation id and entry of
    /// layer 2, the answers of the reset/handplant/rail/trick/reverse/finished callees and the
    /// quantizer's output.
    const COUNTER: u32 = DATA + 0x61e0;
    const ANSWERS: u32 = DATA + 0x6180;
    const ANS_ANIM_ID: u32 = ANSWERS;
    const ANS_ANIM_ENTRY: u32 = ANSWERS + 4;
    const ANS_RESET: u32 = ANSWERS + 8;
    const ANS_HANDPLANT: u32 = ANSWERS + 12;
    const ANS_RAIL: u32 = ANSWERS + 16;
    const ANS_BUSY: u32 = ANSWERS + 20;
    const ANS_REVERSE: u32 = ANSWERS + 24;
    const ANS_FINISHED: u32 = ANSWERS + 28;
    const ANS_QUANT_ON: u32 = ANSWERS + 32;
    const ANS_QUANT_FLIP: u32 = ANSWERS + 36;
    const ANS_QUANT_SPIN: u32 = ANSWERS + 40;
    /// The animation controller's `frame_rate_factor`.
    const MODEL_SPEED: u32 = 0x1c;
    /// The model's speed when its animation was last played.
    const PLAYED_SPEED: u32 = ANSWERS + 44;
    /// The scripts of integer and float results the scripted callees answer from.
    const SCRIPT: u32 = DATA + 0x30000;
    const FSCRIPT: u32 = DATA + 0x30100;
    /// Fixture data: the sub-state object, the rider, the animation model, the animation
    /// state, the metrix and the pad.
    const SELF: u32 = DATA + 0x10000;
    const RIDER_AT: u32 = DATA + 0x12000;
    const MODEL: u32 = DATA + 0x14000;
    const ASTATE: u32 = DATA + 0x15000;
    const ASTATE_KIND: u32 = 0xac;
    const ASTATE_END: u32 = 0x98;
    const ASTATE_POS: u32 = 0xa0;
    const METRIX: u32 = DATA + 0x16000;
    const PAD: u32 = DATA + 0x17000;

    const PI: f32 = std::f32::consts::PI;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn pick(r: &mut Rng, of: &[u32]) -> u32 {
        let i = r.next_u32() as usize % of.len();
        of[i]
    }

    /// A float from the values the body compares against: zeros of both signs, a denormal, the
    /// angles it queues and trims, the idle and hold thresholds, halves and ones.
    fn fpool(r: &mut Rng) -> u32 {
        if r.next_u32() % 8 == 0 {
            return r.edge_f32();
        }
        let v = [
            0.0f32,
            -0.0,
            1.0,
            -1.0,
            0.5,
            -0.5,
            PI,
            -PI,
            2.0 * PI,
            -2.0 * PI,
            0.3,
            0.2,
            1.5,
            -1.5,
            3.0,
            4.0,
            -4.0,
            0.01,
            -0.01,
            0.31,
            0.19,
            7.0,
            -7.0,
            9.4,
            1e-3,
        ];
        let i = r.next_u32() as usize % v.len();
        if i == 0 && r.next_u32() % 2 == 0 {
            1e-40f32.to_bits()
        } else {
            v[i].to_bits()
        }
    }

    // --- Fake callees (gated by `GATE`: the real bodies run when it is off). --------------------

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    /// The next word of the integer script.
    fn scripted(c: &mut Cpu) -> u32 {
        let n = c.bus.read32(COUNTER);
        c.bus.write32(COUNTER, n + 1);
        c.bus.read32(SCRIPT + 4 * (n % 16))
    }

    /// The next word of the integer script and of the float script (`f0`).
    fn scripted_f(c: &mut Cpu) -> u32 {
        let n = c.bus.read32(COUNTER);
        c.bus.write32(COUNTER, n + 1);
        c.f[0] = c.bus.read32(FSCRIPT + 4 * (n % 16));
        c.bus.read32(SCRIPT + 4 * (n % 16))
    }

    /// `Math_Atan`: the host arctangent of `f12`, in `f0`.
    fn atan(c: &mut Cpu) -> u32 {
        c.f[0] = f32::from_bits(c.f[12]).patan().to_bits();
        0
    }

    /// `Input_QuantizeStickDirection(rider, &flip, &spin)`: when the fixture says so, store
    /// the fixture's two floats through the pointers.
    fn quantize(c: &mut Cpu) -> u32 {
        if c.bus.read32(ANS_QUANT_ON) != 0 {
            let (p, q) = (c.g[A1][0] as u32, c.g[A2][0] as u32);
            let (x, y) = (c.bus.read32(ANS_QUANT_FLIP), c.bus.read32(ANS_QUANT_SPIN));
            c.bus.write32(p, x);
            c.bus.write32(q, y);
        }
        0
    }

    /// `Anim_PlayAnim(model, ..)`: keeps the speed the model has then, which the caller writes over
    /// afterwards.
    fn play(c: &mut Cpu) -> u32 {
        let speed = c.bus.read32(c.g[A0][0] as u32 + MODEL_SPEED);
        c.bus.write32(PLAYED_SPEED, speed);
        scripted(c)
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

            /// Hook the fakes into the override slots (once per process) and open the gate for
            /// this machine.
            fn arm(c: &mut Cpu) {
                $(hook(std::ptr::addr_of_mut!(ssx3_ee::$shard::$slot), $name, prev_cell($name));)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_reset s00 OVERRIDE_00116120 f_00116120__generated |c| c.bus.read32(ANS_RESET);
        fake_handplant s00 OVERRIDE_00107578 f_00107578__generated |c| c.bus.read32(ANS_HANDPLANT);
        fake_rail s00 OVERRIDE_00106848 f_00106848__generated |c| c.bus.read32(ANS_RAIL);
        fake_boost_input s00 OVERRIDE_00114130 f_00114130__generated scripted;
        fake_update_trick s01 OVERRIDE_001352A8 f_001352a8__generated |c| c.bus.read32(ANS_BUSY);
        fake_try_reverse s01 OVERRIDE_00135BE0 f_00135be0__generated |c| c.bus.read32(ANS_REVERSE);
        fake_set_dir s01 OVERRIDE_00135B30 f_00135b30__generated scripted;
        fake_anim_id s10 OVERRIDE_00312AA0 f_00312aa0__generated |c| c.bus.read32(ANS_ANIM_ID);
        fake_anim_entry s10 OVERRIDE_00311AE8 f_00311ae8__generated |c| c.bus.read32(ANS_ANIM_ENTRY);
        fake_finished s10 OVERRIDE_00312AE8 f_00312ae8__generated |c| c.bus.read32(ANS_FINISHED);
        fake_length s10 OVERRIDE_00312790 f_00312790__generated scripted_f;
        fake_play s10 OVERRIDE_003128E8 f_003128e8__generated play;
        fake_quantize s00 OVERRIDE_001158B8 f_001158b8__generated quantize;
        fake_start_trick s00 OVERRIDE_00119C98 f_00119c98__generated scripted_f;
        fake_set_spin s00 OVERRIDE_00119898 f_00119898__generated scripted_f;
        fake_set_flip s00 OVERRIDE_001198D8 f_001198d8__generated scripted_f;
        fake_add_boost s00 OVERRIDE_0010E098 f_0010e098__generated scripted;
        fake_atan s10 OVERRIDE_0031C228 f_0031c228__generated atan;
        fake_instance s01 OVERRIDE_0014DC80 f_0014dc80__generated scripted;
        fake_interface s01 OVERRIDE_0014DD58 f_0014dd58__generated scripted;
        fake_attrib s01 OVERRIDE_001495A8 f_001495a8__generated scripted_f;
    }

    /// Every constant the function reads. The turns it adds and the limits it compares them with
    /// are equal, as in the game, in every other block of 128 seeds.
    fn literals(c: &mut Cpu, seed: u32) {
        let pi = std::f32::consts::PI;
        let mut table = vec![
            // `Math_Atan2` of the stick: straight up, the half turn taken off, its dead zone.
            (-0x7b64, pi / 2.0),
            (-0x7b5c, pi),
            (-0x7b58, 0.001),
            (L_PAD_SCALE_HANDPLANT, 1.0 / 31.0),
            (L_PAD_SCALE, 1.0 / 31.0),
            (L_IDLE_LIMIT, 0.3),
            (L_QUANTIZE_ANGLE, pi / 4.0),
            (L_START_SPIN_RATE, 4.5),
            (L_START_FLIP_RATE, 3.0),
            (L_PI_NEAR, pi),
            (L_TWO_PI_NEAR, 2.0 * pi),
            (L_DT_IDLE, 1.0 / 60.0),
            (L_PI_FAR, pi),
            (L_TWO_PI_FAR, 2.0 * pi),
            (L_IDLE_TARGET_LIMIT, 0.3),
            (L_DT_SPIN_HELD, 1.0 / 60.0),
            (L_DT_FLIP_HELD, 1.0 / 60.0),
            (L_ATTR_K1, 0.35),
            (L_ATTR_K2, 0.5),
            (L_NO_ANGLE, 1e30),
            (L_DEAD_ZONE, 0.2),
            (L_SPIN_SMOOTH_FLOOR, 0.1),
            (L_SPIN_SMOOTH_K, 0.05),
            (L_DT_SPIN, 1.0 / 60.0),
            (L_FLIP_SMOOTH_FLOOR, 0.1),
            (L_FLIP_SMOOTH_K, 0.05),
            (L_DT_FLIP, 1.0 / 60.0),
            (L_CHANNEL_RATE, 1.0 / 6.0),
            (L_POSE_ATTR_K, 0.5),
            (L_POSE_SPEED_K, 1.0 / 7.0),
            (L_LAND_SPEED_K, 0.5 / pi),
            (L_LAND_FAST, 5.0),
            (L_LAND_SLOW, 7.5),
            (L_LAND_BOOST_K, 0.5),
            (L_LAND_ATTR_K, 0.5),
            (L_LAND_MIN_TIME, 0.001),
            (L_GRIND_MIN_TIME, 0.001),
        ];
        for (q, turn, slow_k) in [(&SPIN_QUEUE, pi, 0.8), (&FLIP_QUEUE, 2.0 * pi, 0.64)] {
            table.extend([
                (q.hold_min, 0.2),
                (q.pos, turn),
                (q.neg, -turn),
                (q.ext_sub, turn),
                (q.ext_add, turn),
                (q.slow_k, slow_k),
                (q.slow_min, 3.0),
            ]);
        }
        for axis in [&SPIN_AXIS, &FLIP_AXIS] {
            table.extend([
                (axis.reverse_k, 2.0),
                (axis.k, 0.5 / pi),
                (axis.fast, 5.0),
                (axis.slow, 7.5),
                (axis.ramp, 0.8),
                (axis.ramp_add, 0.2),
                (axis.boost, 2.0),
            ]);
        }
        for site in [ATAN_STICK, ATAN_CHANNEL, ATAN_SPIN_POSE, ATAN_FLIP_POSE] {
            table.extend(site.into_iter().zip([-pi / 2.0, pi / 2.0, pi, pi]));
        }
        for octants in [&DIR_CHANNEL[..], &DIR_SPIN_POSE, &DIR_FLIP_POSE[..6]] {
            let eighths = [7.0, 5.0, 3.0, 1.0, -5.0, -3.0, -1.0].map(|n| n * pi / 8.0);
            table.extend(octants.iter().copied().zip(eighths));
        }
        let at = |(offset, value): (i32, f32)| (GAME_GP.wrapping_add_signed(offset), value);
        let table = table.into_iter().map(at).collect::<Vec<_>>();
        if (seed / 128).is_multiple_of(2) {
            put_equal_floats(c, &table);
        } else {
            put_floats(c, &table);
        }
    }

    /// The pad, the object and the rider of one seed. Branches reached across the seeds: the
    /// reset, handplant (buttons bit 13 with phase 3 and the lean field) and rail starts ending
    /// the call; the hold modes 0..3 (button 15, adjust fields, release time), the trick byte
    /// and -1; busy or not; the lean direction -1/0/1 with the flip velocity below, at and
    /// above zero; phase 3 starting a spin (reverse taken or not, anim 0x120 or not, sticks
    /// zero or not, quantized or kept, stance equal or not); phases 0, 1 (idle release with
    /// and without the idle limit, a held stick queueing half turns on each axis from zero and
    /// from a turn, both signs, the rate slowdown, busy) and 2 (at the target, reverse, the
    /// lean flip); the rate updates (at target, against the target, own stick held, other stick
    /// held, the ramp, the boost scale); the dead zone and both smoothing directions (all three
    /// target kinds, cap on the flip velocity); the stance take-off negation; the animation
    /// picks: the lean poses (entry 9 or not, both stances), the spin poses, the standing pose,
    /// the turn poses (every octant, both stances, finished or not, the anim 0x11f), the
    /// landing blends (every pose of the table and out of range, boost scale, time over and
    /// under the floor), the grind poses (kind 1/3/other, both transitions, the duration over
    /// and under the floor) and the final play. Not reached on purpose: none known; every
    /// branch depends on the random floats and answers, so rare ones (a grind transition with
    /// the exact animation ids) are reached by few seeds only.
    fn fixture(c: &mut Cpu, r: &mut Rng, seed: u32) {
        // The image first: the pool, the jump table and the tuning words' initial values.
        elf_image(c);
        literals(c, seed);
        for off in (0..0x400).step_by(4) {
            put32(c, crate::difftest::SP - 0x400 + off, 0);
        }
        // The pad: bits 12..15 of the buttons, the trick byte, the stick fields.
        let mut buttons = r.next_u32();
        let mut sticks = r.next_u32();
        if r.next_u32() % 2 == 0 {
            buttons &= !(0x3f << 24);
        }
        if r.next_u32() % 3 == 0 {
            buttons &= !0x00ff_0000;
        }
        if r.next_u32() % 4 != 0 {
            buttons &= !0x1000;
        }
        for shift in [0u32, 6, 12] {
            if r.next_u32() % 5 < 2 {
                sticks &= !(0x3f << shift);
            }
        }
        if r.next_u32() % 3 == 0 {
            sticks &= !(3 << 18);
        }
        put32(c, PAD, buttons);
        put32(c, PAD + 4, sticks);

        // The object and the rider.
        fill(c, r, SELF, 0x18);
        fill(c, r, RIDER_AT, 0x2e0);
        fill(c, r, MODEL, 0x40);
        fill(c, r, ASTATE, 0x40);
        fill(c, r, METRIX, 0x40);
        put32(c, SELF + RIDER, RIDER_AT);
        put32(c, RIDER_AT + R_ANIM, MODEL);
        put32(c, RIDER_AT + R_ANIM_STATE, ASTATE);
        put32(c, RIDER_AT + R_METRIX, METRIX);
        put32(c, SELF + MODE, r.next_u32() % 4);
        put32(
            c,
            SELF + PHASE,
            [3, 3, 0, 1, 1, 2][r.next_u32() as usize % 6],
        );
        // The angles: the current one sometimes equal to its target.
        for (cur, tgt) in [(SPIN, SPIN_TARGET), (FLIP, FLIP_TARGET)] {
            let v = fpool(r);
            put32(c, SELF + cur, v);
            let t = match r.next_u32() % 4 {
                0 => v,
                1 => 0,
                _ => fpool(r),
            };
            put32(c, SELF + tgt, t);
        }
        for off in [
            SPIN_TOTAL,
            FLIP_TOTAL,
            SPIN_VEL,
            FLIP_VEL,
            SPIN_AMOUNT,
            FLIP_AMOUNT,
            SPIN_RATE,
            FLIP_RATE,
            SPIN_HELD,
            FLIP_HELD,
            RELEASED,
            STICK_ANGLE,
        ] {
            let v = fpool(r);
            put32(c, SELF + off, v);
        }
        put32(c, SELF + TURNED, r.next_u32() % 2);
        for off in [
            R_SPIN_SPEED,
            R_FLIP_SPEED,
            R_BOOST_SCALE,
            R_CH13_CUR,
            R_CH14_CUR,
        ] {
            let v = fpool(r);
            put32(c, RIDER_AT + off, v);
        }
        put32(c, RIDER_AT + R_STANCE, r.next_u32() % 3);
        put32(c, RIDER_AT + R_STANCE_TAKEOFF, r.next_u32() % 3);
        put32(
            c,
            ASTATE + ASTATE_KIND,
            [1, 3, 2, 0][r.next_u32() as usize % 4],
        );
        for off in [ASTATE_END, ASTATE_POS] {
            let v = fpool(r);
            put32(c, ASTATE + off, v);
        }

        // The tuning words next to the pool.
        let tuning = [
            (
                D_TOLERANCE,
                [0.5f32, 0.2, 1.0, 3.0][r.next_u32() as usize % 4],
            ),
            (D_TURN_OFFSET, [0.5f32, 0.0, 1.0][r.next_u32() as usize % 3]),
            (D_SPIN_CAP, [1.0f32, 2.0, 0.5][r.next_u32() as usize % 3]),
            (D_FLIP_CAP, [1.0f32, 2.0, 0.5][r.next_u32() as usize % 3]),
            (
                D_FLIP_CAP_HELD,
                [1.5f32, 3.0, 0.25][r.next_u32() as usize % 3],
            ),
            (
                D_SPIN_QUEUE_LIMIT,
                [PI, 7.0, 20.0][r.next_u32() as usize % 3],
            ),
            (
                D_FLIP_QUEUE_LIMIT,
                [2.0 * PI, 3.0, 20.0][r.next_u32() as usize % 3],
            ),
            (
                D_FLIP_VEL_CAP,
                [0.5f32, 0.1, 2.0][r.next_u32() as usize % 3],
            ),
        ];
        for (off, v) in tuning {
            put32(c, GAME_GP.wrapping_add(off as u32), v.to_bits());
        }

        // The answers of the callees: most of the time the call goes on.
        let ids: Vec<u32> = std::iter::once(0x120u32)
            .chain(0x10b..0x12b)
            .chain([0x131, 0x11f, 0x132, 0x100, 0x120, 0x11f, 0x11f])
            .collect();
        let anim = ids[(seed as usize / 3 + r.next_u32() as usize) % ids.len()];
        put32(c, ANS_ANIM_ID, anim);
        put32(c, ANS_ANIM_ENTRY, pick(r, &[9, 2, 2, 0, 5]));
        put32(c, ANS_RESET, (r.next_u32() % 12 == 0) as u32);
        put32(c, ANS_HANDPLANT, (r.next_u32() % 8 == 0) as u32);
        put32(c, ANS_RAIL, (r.next_u32() % 12 == 0) as u32);
        put32(c, ANS_BUSY, (r.next_u32() % 5 == 0) as u32);
        put32(c, ANS_REVERSE, (r.next_u32() % 4 == 0) as u32);
        put32(c, ANS_FINISHED, r.next_u32() % 2);
        put32(c, ANS_QUANT_ON, r.next_u32() % 2);
        let (qf, qs) = (fpool(r), fpool(r));
        put32(c, ANS_QUANT_FLIP, qf);
        put32(c, ANS_QUANT_SPIN, qs);
        for i in 0..16 {
            let v = if r.next_u32() % 2 == 0 {
                0
            } else {
                pick(r, &[1, 2, 0xffff_ffff, 3, 0x8000_0000, 7])
            };
            put32(c, SCRIPT + 4 * i, v);
            let f = [
                0.0f32, 1.0, 0.5, 2.0, 0.3, 1e-3, 5.0, -1.0, -0.5, 0.25, 0.0005, 3.0, 0.7, 1.2,
                8.0, 0.1,
            ][r.next_u32() as usize % 16];
            put32(c, FSCRIPT + 4 * i, f.to_bits());
        }
        if seed % 4 == 0 {
            choose_a_pose(c, seed / 4);
        }
    }

    /// On top of the random state: no trick, no lean, and the pose of a spin that starts, turns or
    /// lands, in each direction, or of a rider about to touch down.
    fn choose_a_pose(c: &mut Cpu, n: u32) {
        let set = |c: &mut Cpu, at: u32, v: f32| put32(c, at, v.to_bits());
        for answer in [ANS_RESET, ANS_HANDPLANT, ANS_RAIL, ANS_BUSY, ANS_REVERSE] {
            put32(c, answer, 0);
        }
        put32(c, PAD, 0);
        put32(c, PAD + 4, 0);
        for off in [MODE, SPIN_VEL, FLIP_VEL] {
            put32(c, SELF + off, 0);
        }
        put32(c, ANS_ANIM_ID, 0x11f);
        put32(c, ANS_ANIM_ENTRY, 2);
        // Spin and flip of the eight directions.
        let (spin, flip) = [
            (1.0, 0.0),
            (1.0, 1.0),
            (0.0, 1.0),
            (-1.0, 1.0),
            (-1.0, 0.0),
            (-1.0, -1.0),
            (0.0, -1.0),
            (1.0, -1.0),
        ][(n / 4 % 8) as usize];
        match n % 4 {
            // The stick is pushed.
            0 => {
                put32(c, SELF + PHASE, 3);
                put32(c, PAD, 0x10 << 24);
                put32(c, ANS_QUANT_ON, 1);
                set(c, ANS_QUANT_FLIP, flip);
                set(c, ANS_QUANT_SPIN, spin);
            }
            // The rider turns toward a target.
            1 => {
                put32(c, SELF + PHASE, 1);
                put32(c, SELF + TURNED, 1);
                put32(c, SELF + RELEASED, 0);
                for (cur, target, side) in [(SPIN, SPIN_TARGET, spin), (FLIP, FLIP_TARGET, flip)] {
                    set(c, SELF + cur, 1.0);
                    set(c, SELF + target, 1.0 + 2.0 * side);
                }
            }
            // The end of the jump is closer than the animation is long.
            2 => {
                put32(c, SELF + PHASE, 3);
                put32(c, ASTATE + ASTATE_KIND, 1);
                let remaining = [0.0005, 0.005, 0.05, 0.2][(n / 4 % 4) as usize];
                set(c, ASTATE + ASTATE_END, 1.0 + remaining);
                set(c, ASTATE + ASTATE_POS, 1.0);
                for i in 0..16 {
                    set(c, FSCRIPT + 4 * i, 0.25);
                }
            }
            // The rider is at the target, or almost, and lands.
            _ => {
                put32(c, SELF + PHASE, 1);
                set(c, SELF + RELEASED, 10.0);
                for (cur, target, k) in [(SPIN, SPIN_TARGET, 5), (FLIP, FLIP_TARGET, 7)] {
                    let away = (n * k % 11) as f32 * 0.04;
                    set(c, SELF + cur, PI - away);
                    set(c, SELF + target, PI);
                }
                set(c, SELF + SPIN_RATE, 0.1);
                set(c, SELF + FLIP_RATE, 0.1);
                put32(c, ANS_ANIM_ID, 0x10d + n / 4 % 0x1c);
            }
        }
    }

    pub(crate) mod spin_input {
        use super::*;
        use crate::difftest::fakes::{FAKE, fake_call, machine};
        use crate::difftest::{DATA, GAME_GP, Rng, elf_image, put_vec};

        /// The objects (zeroed RAM except the fields written below).
        const THIS: u32 = DATA + 0x5_0000;
        const PAD: u32 = DATA + 0x5_0100;
        const RIDER: u32 = DATA + 0x5_1000;
        const STATE: u32 = DATA + 0x5_2000;
        const CTRL: u32 = DATA + 0x5_3000;
        const CTRL_VT: u32 = DATA + 0x5_3100;
        const SEQ_LISTS: u32 = DATA + 0x5_3200;
        const SEQ: u32 = DATA + 0x5_3300;
        const ANIM_STATE: u32 = DATA + 0x5_4000;
        const METRIX: u32 = DATA + 0x5_5000;
        const OVERLAPS: u32 = DATA + 0x5_6000;
        const BE_LIBRARY: u32 = DATA + 0x5_7000;
        const BE_OBJ: u32 = DATA + 0x5_7100;
        const BE_VT: u32 = DATA + 0x5_7200;
        const WORLD: u32 = DATA + 0x5_8000;
        const WORLD_84: u32 = DATA + 0x5_8100;
        const WORLD_TABLE: u32 = DATA + 0x5_8200;
        /// The static animation table (28-byte entries; `+0` the entry kind
        /// `AnimController_GetLayerAnimEntry` returns).
        const ANIM_TABLE: u32 = 0x0044_6990;
        /// The behaviour library's interface objects (`BELibrary_GetInterface`).
        const BE_INTERFACES: u32 = 0x0053_08a8;
        /// Fake methods: the behaviour interface getter, and the controller's
        /// "current animation kind" (answers 0x207: `PlayAnim` and
        /// `GetCurrentAnimLength` stop there).
        const FAKE_BE: u32 = FAKE;
        const FAKE_ANIM_KIND: u32 = FAKE + 0x10;

        fn f(x: f32) -> u32 {
            x.to_bits()
        }

        /// The fake hook: the animation-kind method answers 0x207.
        fn miss(c: &mut Cpu, target: u32) {
            fake_call(c, target);
            if target == FAKE_ANIM_KIND {
                c.g[V0][0] = 0x207;
            }
        }

        /// A 6-bit signed stick field: centred half of the time.
        fn axis(r: &mut Rng) -> u32 {
            if r.next_u32() % 2 == 0 {
                0
            } else {
                r.next_u32() & 0x3f
            }
        }

        /// An angle-like float: 0, a half / whole turn, or random.
        fn angle(r: &mut Rng) -> u32 {
            match r.next_u32() % 6 {
                0 | 1 => 0,
                2 => f(std::f32::consts::PI),
                3 => f(-std::f32::consts::PI),
                4 => f(2.0 * std::f32::consts::PI),
                _ => r.f32(7.0),
            }
        }

        fn setup(c: &mut Cpu, seed: u32) {
            let mut r = machine(c, seed, 0x0013_3308, 6);
            let r = &mut r;
            c.hooks.miss = miss;
            elf_image(c);
            literals(c, seed);
            let w = |c: &mut Cpu, a: u32, v: u32| c.bus.write32(a, v);
            // Runtime-computed globals past the image (gp+0x1ba0..): half
            // turn, epsilon, lean limits, gains, full turns, clamp.
            for (off, v) in [
                (0x1ba0, std::f32::consts::PI),
                (0x1ba4, 0.01),
                (0x1ba8, 0.6),
                (0x1bac, 0.5),
                (0x1bb0, 0.3),
                (0x1bb4, 2.0 * std::f32::consts::PI),
                (0x1bb8, 2.0 * std::f32::consts::PI),
                (0x1bbc, 1.0),
            ] {
                w(c, GAME_GP + off, f(v));
            }
            // The behaviour library: the singleton exists, interface 0 is an
            // object whose getter is a fake; the character tables give a
            // divisor (character 0 of player 0).
            w(c, GAME_GP - 0x1f04, BE_LIBRARY);
            w(c, GAME_GP - 0x1efc, 0);
            w(c, BE_INTERFACES, BE_OBJ);
            w(c, BE_OBJ + 4, BE_VT);
            w(c, BE_VT + 0xc, FAKE_BE);
            c.bus.write8(0x0053_08e2, 10);
            c.bus.write8(0x0053_08e4, 10);
            // The world chain `Rider_TryAirReverse` reads (entry 0: zero).
            w(c, GAME_GP - 0x848, WORLD);
            w(c, WORLD + 0x84, WORLD_84);
            w(c, WORLD_84 + 0x44, WORLD_TABLE);

            // The pad: never the reset bit (12); the other buttons, the
            // trick byte and the axes at random, centred often. Every third
            // seed has no lean input at all (and no lean): the animation
            // choice at the end runs only then.
            let calm = seed % 3 == 0;
            let buttons = (r.next_u32() & !0x3f00_1000) | axis(r) << 24;
            let mut sticks = axis(r) | axis(r) << 6 | axis(r) << 12 | (r.next_u32() & 3) << 18;
            sticks |= r.next_u32() & 0xfff0_0000;
            if calm {
                sticks &= !0x000f_ffc0;
            }
            w(c, PAD, buttons);
            w(c, PAD + 4, sticks);

            // The spin sub-state.
            w(c, THIS + 0x0, r.next_u32() % 5); // MODE
            w(c, THIS + 0x4, 6); // trick state: `UpdateTrick` only reads the layer
            w(c, THIS + 0x8, r.next_u32());
            w(c, THIS + 0xc, r.next_u32() % 5); // PHASE
            let spin_target = angle(r);
            let flip_target = angle(r);
            w(c, THIS + 0x10, flip_target);
            w(c, THIS + 0x14, spin_target);
            w(
                c,
                THIS + 0x18,
                if r.next_u32() % 2 == 0 {
                    flip_target
                } else {
                    angle(r)
                },
            );
            w(
                c,
                THIS + 0x1c,
                if r.next_u32() % 2 == 0 {
                    spin_target
                } else {
                    angle(r)
                },
            );
            for off in [0x20, 0x24, 0x30, 0x34] {
                w(c, THIS + off, r.f32(10.0));
            }
            let (lean_x, lean_y) = if calm { (0, 0) } else { (angle(r), angle(r)) };
            w(c, THIS + 0x28, lean_x);
            w(c, THIS + 0x2c, lean_y);
            w(c, THIS + 0x38, r.f32(8.0));
            w(c, THIS + 0x3c, r.f32(8.0));
            w(c, THIS + 0x44, r.next_u32() % 2);
            for off in [0x48, 0x4c, 0x50, 0x54] {
                w(
                    c,
                    THIS + off,
                    if r.next_u32() % 3 == 0 { 0 } else { r.f32(1.0) },
                );
            }
            w(c, THIS + 0x58, RIDER);

            // The rider: in the air (main state 2: no rail or handplant
            // search), no boost (`Rider_AddBoost` returns at once).
            w(c, RIDER + 0x77c, STATE);
            w(c, STATE + 0xde0, 2);
            w(c, RIDER + 0x784, CTRL);
            w(c, RIDER + 0x788, ANIM_STATE);
            w(c, RIDER + 0x790, METRIX);
            w(c, RIDER + 0x860, OVERLAPS);
            w(c, RIDER + 0x304, 3);
            w(c, RIDER + 0x2f4, r.next_u32() % 10);
            w(c, RIDER + 0x86c, 0);
            w(c, RIDER + 0xb34, 1 + r.next_u32() % 5);
            w(c, RIDER + 0x2dc, r.f32(5.0));
            w(c, RIDER + 0x2e0, r.f32(5.0));
            w(
                c,
                RIDER + 0x2ec,
                if r.next_u32() % 2 == 0 { 0 } else { r.f32(1.0) },
            );
            w(c, RIDER + 0x320, r.next_u32() % 2);
            w(c, RIDER + 0x324, r.next_u32() % 2);
            w(
                c,
                RIDER + 0x28c,
                if r.next_u32() % 3 == 0 { 0 } else { r.f32(1.0) },
            );
            w(
                c,
                RIDER + 0x298,
                if r.next_u32() % 3 == 0 { 0 } else { r.f32(1.0) },
            );
            // `Rider_TryAirReverse` (anim kinds 1 and 3) gives up: the
            // rider's up vector points against the reference.
            put_vec(c, RIDER + 0x180, [f(1.0), 0, 0, 0]);
            put_vec(c, ANIM_STATE + 0x20, [f(-1.0), 0, 0, 0]);
            w(c, ANIM_STATE + 0xac, r.next_u32() % 4);
            w(c, ANIM_STATE + 0x98, r.f32(2.0));
            w(c, ANIM_STATE + 0xa0, r.f32(2.0));
            // The metrix: zeroed (no trick to announce); the spin flag.
            w(c, METRIX + 0x14, r.f32(1.0));

            // The animation controller: layer 2 plays `id` (spin poses
            // 0x10d..0x128, 0x11f, 0x120, 0x131, tweaks, "none"), whose
            // table kind is a trick (0x12..0x14), 2, 9 or other.
            const IDS: [u32; 6] = [0x11f, 0x120, 0x131, 0x129, 0x1b6, 0x200];
            let id = if r.next_u32() % 2 == 0 {
                0x10d + r.next_u32() % 0x1c
            } else {
                IDS[(r.next_u32() % 6) as usize]
            };
            const KINDS: [u32; 7] = [0x12, 0x13, 0x14, 2, 2, 9, 0];
            w(
                c,
                ANIM_TABLE + id * 0x1c,
                KINDS[(r.next_u32() % 7) as usize],
            );
            w(c, CTRL + 8, id);
            w(c, CTRL + 0x1c, f(1.0));
            w(c, CTRL + 0x50, SEQ_LISTS);
            w(c, CTRL + 0x58, CTRL_VT);
            w(c, CTRL_VT + 0x24, FAKE_ANIM_KIND);
            w(c, SEQ_LISTS + 0x14, SEQ);
            w(c, SEQ + 0xc0, r.next_u32() % 2);

            // Rare paths made common (on top of the random state, all with
            // no lean and no trick on the layer):
            match seed % 9 {
                // The spin settles this tick (phase 1 → 2, stick centred,
                // rotation at its targets): the landing-blend jump table on
                // a spin pose (or the default).
                3 => {
                    w(c, THIS + 0xc, 1);
                    w(c, PAD, buttons & !0x3f00_0000);
                    w(c, PAD + 4, sticks & !0x3f);
                    w(c, THIS + 0x18, flip_target);
                    w(c, THIS + 0x1c, spin_target);
                    w(c, THIS + 0x54, f(10.0));
                    let id = if seed % 2 == 0 {
                        0x10d + r.next_u32() % 0x1c
                    } else {
                        0x200
                    };
                    w(c, CTRL + 8, id);
                    w(c, ANIM_TABLE + id * 0x1c, if seed % 4 == 1 { 0 } else { 2 });
                }
                // A further half turn queued in phase 1 with the layer on a
                // kind-2 entry: the flip-pose choice.
                6 => {
                    w(c, THIS + 0xc, 1);
                    w(c, THIS + 0x44, 1);
                    let id = 0x10d + r.next_u32() % 0x1c;
                    w(c, CTRL + 8, id);
                    w(c, ANIM_TABLE + id * 0x1c, 2);
                }
                // The lean almost at its limits: it slows down.
                7 => {
                    w(c, PAD + 4, sticks & !0x000f_ffc0 | 10 << 6 | 10 << 12);
                    w(c, THIS, 0);
                    w(c, THIS + 0x28, f(0.6 - 0.0055));
                    w(c, THIS + 0x2c, f(0.5 - 0.0045));
                }
                _ => {}
            }

            c.g[A0][0] = sx(THIS);
            c.g[A1][0] = sx(PAD);
            // The generated body (no override slot yet) dispatches on `pc`:
            // enter at the start.
            c.pc = 0x0013_3308;
        }

        /// `RiderSpinSub_HandleInput`: every hold mode and spin phase,
        /// centred and pushed stick axes, targets reached or not, with and
        /// without a trick on the layer, the animation choices (including
        /// the landing-blend jump table) and fake callees that unwind.
        #[test]
        fn rider_spin_sub_handle_input_moved_fixture() {
            crate::difftest::fakes::boundary_unwinding(
                ssx3_ee::s01::f_00133308__generated,
                a_rider_spin_sub_handle_input,
                300,
                &setup,
            );
        }
    }

    #[test]
    fn rider_spin_sub_handle_input_boundary() {
        fakes::boundary_mapped(
            ssx3_ee::s01::f_00133308__generated,
            a_rider_spin_sub_handle_input,
            SEEDS,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x5e07_001f ^ 0x13_3308, 0);
                c.pc = 0x0013_3308;
                arm(c);
                fixture(c, &mut r, seed);
                c.g[A0][0] = sx(SELF);
                c.g[A1][0] = sx(PAD);
            },
            fakes::kernel_map,
            &[],
        );
    }
}
