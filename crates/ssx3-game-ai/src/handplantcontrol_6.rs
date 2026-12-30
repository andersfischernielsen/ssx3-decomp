//! `src/ai/control/handplantcontrol.cpp`, native (`docs/plans/single-loop.md`, cluster n7, list
//! `list-n7-ai-handplantcontrol-6`): the ground state's `Exit`, `LoadState`, `ComputeBoostAccel`
//! and `ComputeDrag`, `Rider_InitData`, `Rider_IsComputer`, `Rider_IsControlMode3` and the
//! `Flags64` helpers (`MoveToSecond`, `Test`, `TestSecond`).
//!
//! The rider's named fields go through the typed `Rider` (`read_rider` / `with_rider`); the
//! ground state's own words go through `GroundMotion`. Calls into code that is still register-level (the
//! frame counter, the back-end library, `Math_Atan`, the animation controller, the interface
//! object's `LoadState` slot) are `gcall`s by address with the argument registers the old bodies
//! leave set (the old bodies pass `a0`..`a2` through from the previous call; the typed side passes
//! the same words so the call logs match).
//!
//! Floats: every FPU operation goes through [`FpuF32`] in the old operation order and with the old
//! PS2 compare order; the VU0 macro code (the four-lane length of the velocity) through [`VuF32`]
//! lane by lane. `ComputeBoostAccel` writes `f12` where the old body does (the arctangent's
//! argument and the fold remainder) because the oracle compares it at each call; `ComputeDrag`
//! never touches `f12` before its calls (it keeps the caller's `a`).
//!
//! Tick rate: `Exit` converts the "left the ground long ago" 500 frames with
//! `tick::ticks_from_frames60` (500 at 60 Hz). The two accelerations load their step constants
//! from `.lit4` entries, which follow the rate.
//!
//! Not reproduced on purpose: cycle charges, the stack saves of `s0`-`s2`/`f20`-`f26`, the
//! heading quadword's two stack copies in `ComputeBoostAccel` (read from the rider directly, with
//! the quadword's low four address bits ignored as `lq` does), VU0 register / accumulator / Q
//! leftovers, FPU scratch leftovers and the stale argument registers the callees do not read
//! (`a2`, `a3` of the entry are taken as zero). Kernel services: none.

use crate::abi::{ret, set_ret};
use crate::call::{Unwound, gcall, gvcall};
use crate::ps2f::{FpuF32, VuF32, lanes};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_base::race::rider_handler::{read_ground_motion, with_ground_motion};
use ssx3_game_base::race::{Rider, read_rider, with_rider};
use ssx3_game_base::tick;
use ssx3_game_base::vbase::vbase;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. ------------------------------------------------

/// `Math_Atan(x)` (`x` in `f12`, the result in `f0`).
const MATH_ATAN: u32 = 0x0031_c228;
/// `AnimController_GetLayerAnimId(ctrl, layer)` (a 64-bit result).
const ANIM_LAYER_ID: u32 = 0x0031_2aa0;

// --- Guest data. -------------------------------------------------------------------------------

/// The value of `gp` the game runs with (globals are addressed relative to it).
const GP_BASE: u32 = 0x004a_30f0;

/// `.lit4` constants at `gp - off`.
const LIT_EXIT_A: u32 = 0x6fa8;
const LIT_EXIT_B: u32 = 0x6fa4;
/// `ComputeBoostAccel`'s constants.
const LIT_BOOST_HIGH_MATERIAL: u32 = 0x70e4;
const LIT_BOOST_FADE: u32 = 0x70e0;
const LIT_BOOST_ANGLE_NEG_HALF: u32 = 0x70dc;
const LIT_BOOST_ANGLE_POS_HALF: u32 = 0x70d8;
const LIT_BOOST_ANGLE_ADD: u32 = 0x70d4;
const LIT_BOOST_ANGLE_SUB: u32 = 0x70d0;
const LIT_BOOST_TURN_SCALE: u32 = 0x70cc;
const LIT_BOOST_TURN_SPAN: u32 = 0x70c8;
const LIT_BOOST_LEAN_SCALE: u32 = 0x70c4;
const LIT_BOOST_SPEED_BOUND: u32 = 0x70c0;
const LIT_BOOST_STEEP_A: u32 = 0x70bc;
const LIT_BOOST_STEEP_B: u32 = 0x70b8;
const LIT_BOOST_STEEP_NEG: u32 = 0x70b4;
const LIT_BOOST_CAP_SCALE: u32 = 0x70b0;
const LIT_BOOST_CAP: u32 = 0x70ac;
const LIT_BOOST_POSE: u32 = 0x70a8;
const LIT_BOOST_POSE_SCALE: u32 = 0x70a4;
const LIT_BOOST_GRIP_SCALE: u32 = 0x70a0;
/// `ComputeDrag`'s constants.
const LIT_DRAG_K1: u32 = 0x709c;
const LIT_DRAG_CURVE_SCALE: u32 = 0x7098;
const LIT_DRAG_K2: u32 = 0x7094;
const LIT_DRAG_MAX: u32 = 0x7090;
const LIT_DRAG_RAMP_LO: u32 = 0x708c;
const LIT_DRAG_RAMP_HI: u32 = 0x7088;
const LIT_DRAG_LIFT: u32 = 0x7084;
const LIT_DRAG_TURN: u32 = 0x7080;
const LIT_DRAG_CLIMB: u32 = 0x707c;
const LIT_DRAG_STANCE: u32 = 0x7078;
const LIT_DRAG_STEEP: u32 = 0x7074;

/// The ground state's `_vb$6cRider` word (`+0x18`, the virtual base `cRider`): read with
/// `vbase` (a typed word once the handler adopts it).
const GS_RIDER: u32 = 0x18;

/// The control mode word (`+0x70`): the pointer is not shown to be a rider, so it stays raw.
const R_CONTROL_MODE: u32 = 0x70;
/// The tuning block `ComputeBoostAccel` reads: the acceleration (`+0x20`) and the boost (`+0x24`).
const P_ACCEL: u32 = 0x20;
const P_BOOST: u32 = 0x24;
/// The drag config's four curve points: `{x, y}` pairs from `+0x90` (`SurfData::slip_friction`).
const D_X: [u32; 4] = [0x90, 0x98, 0xa0, 0xa8];
const D_Y: [u32; 4] = [0x94, 0x9c, 0xa4, 0xac];

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn rdf(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(rd32(c, a))
}

/// A `.lit4` constant at `gp - off`.
fn lit(c: &mut Cpu, off: u32) -> FpuF32 {
    rdf(c, GP_BASE.wrapping_sub(off))
}

/// A VU result as an FPU value (the bits move through `cfc2` / `mtc1`).
fn fp(v: VuF32) -> FpuF32 {
    FpuF32(v.0)
}

/// A float field of the rider.
fn rider_f(c: &mut Cpu, rider: u32, f: impl FnOnce(&Rider) -> f32) -> FpuF32 {
    FpuF32::from_f32(read_rider(c, rider, f))
}

/// The four-lane dot product the old code builds in `vf4.x`: `vmul`, then `adda.x` (lane x plus
/// lane y), `madda.x` and `madd.x` with `vf6.x = 1` (plus lane z, plus lane w).
fn vdot(a: [VuF32; 4], b: [VuF32; 4]) -> VuF32 {
    let p = [a[0] * b[0], a[1] * b[1], a[2] * b[2], a[3] * b[3]];
    let acc = p[0] + p[1];
    let acc = VuF32::madd(acc, VuF32::ONE, p[2]);
    VuF32::madd(acc, VuF32::ONE, p[3])
}

/// `y0 + (y1 - y0) * dx / span`, the old operation order.
fn lerp(y0: FpuF32, y1: FpuF32, dx: FpuF32, span: FpuF32) -> FpuF32 {
    y0 + ((y1 - y0) * dx).div(span)
}

// --- RiderGroundState_Exit. --------------------------------------------------------------------

/// `void RiderGroundState_Exit(RiderGroundState* this)` (0x13f410): reset three of the rider's
/// slews (channels 17, 2 and 18: the rate, then a zeroed target) and stamp the take-off
/// time (`+0x14`) from the AI frame counter. The first exit (stamp still `-1`) stores
/// `now - 500` frames ("left the ground long ago", read by `Enter`); the 500 is converted to
/// ticks at the current rate (exact at 60). The counter is called with `a0 = -1` as the old body
/// leaves it.
pub fn rider_ground_state_exit(c: &mut Cpu, this: u32) -> R<()> {
    let a = lit(c, LIT_EXIT_A);
    let b = lit(c, LIT_EXIT_B);
    // Slewed channels 17, 2 and 18: the rate cache set, the target cleared.
    let rider = vbase(c, this + GS_RIDER);
    with_rider(c, rider, |x| {
        for (i, rate) in [(17, a), (2, a), (18, b)] {
            x.slewed[i].rate = rate.to_f32();
            x.slewed[i].target = 0.0;
        }
    });
    let stamp = read_ground_motion(c, this, |g| g.ai_tick_on_lose_focus) as u32;
    let now = crate::rider_roster::call_frame_counter(c)?;
    let v = if stamp == u32::MAX {
        now.wrapping_sub(tick::ticks_from_frames60(c, 500))
    } else {
        now
    };
    with_ground_motion(c, this, |g| g.ai_tick_on_lose_focus = v as i32);
    Ok(())
}

// --- RiderGroundState_LoadState. ---------------------------------------------------------------

/// `void RiderGroundState_LoadState(State* this, Iface* iface)` (0x13f880): slot 2 of the
/// interface object: `iface->v02(this, 0x18, iface)`.
pub fn rider_ground_state_load_state(c: &mut Cpu, this: u32, iface: u32) -> R<()> {
    // The slot fills the state's first 0x18 bytes through `this`.
    c.lend_at(&[this], |c| gvcall(c, iface, 0, 2, &[this, 0x18, iface]))?;
    Ok(())
}

// --- Rider_InitData. ---------------------------------------------------------------------------

/// `Rider* Rider_InitData(Rider* rider)` (0x140738): clear the rider's 19 slewed channels
/// (`+0x1f0..=+0x2d0`), set the ground polygon id (`+0x430`) to `-1` and fill the 64 visited ids
/// (`+0x5b8`) with `-1`. Returns the rider.
pub fn rider_init_data(c: &mut Cpu, rider: u32) -> u32 {
    with_rider(c, rider, |x| {
        for ch in x.slewed.iter_mut() {
            ch.cur = 0.0;
            ch.rate = 0.0;
            ch.target = 0.0;
        }
        x.ground_poly_id = u32::MAX;
        x.visited_ids = [u32::MAX; 64];
    });
    rider
}

// --- Rider predicates. -------------------------------------------------------------------------

/// `int Rider_IsComputer(Rider* rider)` (0x140bc8): `rider->+0x874 ^ 1`.
pub fn rider_is_computer(c: &mut Cpu, rider: u32) -> u32 {
    read_rider(c, rider, |x| x.is_human) as u32 ^ 1
}

/// `bool Rider_IsControlMode3(Rider* rider)` (0x1448a8): the control mode word at `+0x70` is 3.
pub fn rider_is_control_mode3(c: &mut Cpu, rider: u32) -> bool {
    rd32(c, rider.wrapping_add(R_CONTROL_MODE)) == 3
}

// --- Flags64. ----------------------------------------------------------------------------------

/// `void Flags64_MoveToSecond(Flags64* f, int bit)` (0x144670): clear `bit` (masked to 0..63) in
/// the first 64-bit word and set it in the second word when it was set in the first.
pub fn flags64_move_to_second(c: &mut Cpu, f: u32, bit: u32) {
    let mask = 1u64 << (bit & 63);
    // The flags can be a typed object's (a sequence's events): the pair is lent for the change.
    c.lend_span(f, 0x10, |c| {
        let first = c.ld(f);
        let second = c.ld(f.wrapping_add(8));
        c.sd(f, first & !mask);
        c.sd(f.wrapping_add(8), second | (mask & first));
    })
}

/// `bool Flags64_Test(Flags64* f, int bit)` (0x1446a0): bit `bit` (masked to 0..63) of the first
/// word (read through a window: the flags can be a typed sequence's events).
pub fn flags64_test(c: &mut Cpu, f: u32, bit: u32) -> bool {
    c.peek_span(f, 8, |c| c.ld(f)) & (1u64 << (bit & 63)) != 0
}

/// `bool Flags64_TestSecond(Flags64* f, int bit)` (0x1446b8): the same on the second word.
pub fn flags64_test_second(c: &mut Cpu, f: u32, bit: u32) -> bool {
    let second = f.wrapping_add(8);
    c.peek_span(second, 8, |c| c.ld(second)) & (1u64 << (bit & 63)) != 0
}

// --- RiderGroundState_ComputeBoostAccel. -------------------------------------------------------

/// `float RiderGroundState_ComputeBoostAccel(RiderGroundState* this, const Tuning* p)`
/// (0x13c948): the forward acceleration of a riding rider this tick. 0 when the rider's `+0x214`
/// is non-zero or `+0x470` is not negative.
///
/// - `f26`: 1, or a `.lit4` factor on materials (`+0x434`) of 17 and up.
/// - The slope factor `f24`: 1 when the rider's contact flags have bit 4; else from the heading
///   (`Math_Atan` of `y / x` of the `+0x1b0` quadword, shifted by a half turn constant for a
///   negative x, or a quarter-turn constant for x = 0), relative to the fall line (`+0x4cc`),
///   folded into one turn (`floor(d * k + 0.5)` by truncation and a one-step correction), and
///   faded out beyond the `.lit4` width.
/// - `f25`: 1, or 0 when the slope factor is not positive on materials of 17 and up.
/// - The speed term `f22` from `+0x2e8` / `+0x2fc` / `+0x1f0` / `+0x3a8`.
/// - Under the cap (`+0x1e0`'s four-lane length) the back-end's acceleration query (its answer
///   is not used), the pose bonus (layer 2 anim id 0x16) and, on materials 11..13, the vertical
///   speed scale `f20`.
/// - Result: `f25 * (p[+0x24] * f22 * f26 + rider[+0x220] * k)`.
pub fn rider_ground_state_compute_boost_accel(
    c: &mut Cpu,
    this: u32,
    p: u32,
    f12_in: FpuF32,
) -> R<FpuF32> {
    let zero = FpuF32::ZERO;
    let one = FpuF32::ONE;
    let rider = vbase(c, this + GS_RIDER);
    let material = read_rider(c, rider, |x| x.ground_material);
    let high = material >= 17;
    let f26 = if high {
        lit(c, LIT_BOOST_HIGH_MATERIAL)
    } else {
        one
    };

    // Not riding (brake word set) or finished: 0.
    let brake = rider_f(c, rider, |x| x.slewed[3].cur);
    if !brake.eq_s(zero) {
        return Ok(zero);
    }
    let finish = rider_f(c, rider, |x| x.finish_time);
    if zero.le(finish) {
        return Ok(zero);
    }

    // The slope factor.
    let mut f12 = f12_in;
    let mut f24 = zero;
    if read_rider(c, rider, |x| x.surface_flags) & 0x10 != 0 {
        f24 = one;
    } else {
        let fade = lit(c, LIT_BOOST_FADE);
        let q = lanes(read_rider(c, rider, |x| x.matrix[1]));
        let (hx, hy) = (fp(q[0]), fp(q[1]));
        if !hx.eq_s(zero) {
            f12 = hy.div(hx);
            c.f[12] = f12.0;
            gcall(c, MATH_ATAN, [this, p])?;
            f12 = FpuF32(c.f[0]);
            if hx.lt(zero) {
                if zero.lt(hy) {
                    f12 = f12 + lit(c, LIT_BOOST_ANGLE_ADD);
                } else {
                    f12 = f12 - lit(c, LIT_BOOST_ANGLE_SUB);
                }
            }
        } else if hy.eq_s(zero) {
            f12 = hy;
        } else if zero.le(hy) {
            f12 = lit(c, LIT_BOOST_ANGLE_POS_HALF);
        } else {
            f12 = lit(c, LIT_BOOST_ANGLE_NEG_HALF);
        }
        let fall = rider_f(c, rider, |x| x.path_heading);
        let scale = lit(c, LIT_BOOST_TURN_SCALE);
        f12 = f12 - fall;
        let t = f12 * scale + FpuF32::from_f32(0.5);
        let mut turns = FpuF32::from_i32(t.to_i32());
        if t.lt(turns) {
            turns = turns - one;
        }
        let span = lit(c, LIT_BOOST_TURN_SPAN);
        let rem = f12 - turns * span;
        f12 = rem.abs();
        if f12.lt(fade) {
            f24 = one - f12 * one.div(fade);
        }
    }
    c.f[12] = f12.0;

    let f25 = if f24.le(zero) && high { zero } else { one };

    // The speed term.
    let (boost_a, lean) = read_rider(c, rider, |x| (x.power_up_boost_timer, x.boost_strength));
    let (boost_a, lean) = (FpuF32::from_f32(boost_a), FpuF32::from_f32(lean));
    let mut f2 = lean * lit(c, LIT_BOOST_LEAN_SCALE);
    if zero.lt(boost_a) {
        f2 = (f24 * FpuF32::from_f32(5.5)).max(f2);
    }
    let mut f22 = zero;
    if zero.lt(f2) {
        let bound = lit(c, LIT_BOOST_SPEED_BOUND) - rider_f(c, rider, |x| x.slewed[0].cur).abs();
        if zero.lt(bound) {
            let steep = rider_f(c, rider, |x| x.ground_forward[2]);
            let scaled = f2 * bound;
            let sel = if zero.le(steep) {
                steep * lit(c, LIT_BOOST_STEEP_A) + lit(c, LIT_BOOST_STEEP_B)
            } else {
                lit(c, LIT_BOOST_STEEP_NEG)
            };
            f22 = zero + scaled * sel;
        }
    }
    let accel = c.peek_at(&[p + P_ACCEL], |c| rdf(c, p + P_ACCEL));

    // The speed against the cap.
    let vel = lanes(read_rider(c, rider, |x| x.velocity));
    let len = fp(VuF32::sqrt(vdot(vel, vel)));
    let cap_scale = lit(c, LIT_BOOST_CAP_SCALE);
    let cap = lit(c, LIT_BOOST_CAP);
    let room = accel * f26 * cap_scale - len;
    let mut f20 = if room.lt(cap) { room } else { cap };

    let mut boost = c.peek_at(&[p + P_BOOST], |c| rdf(c, p + P_BOOST));
    if zero.lt(f20) {
        let _be = ssx3_game_fe::profile_support::call_get_instance_adapter(c)?;
        let _iface = ssx3_game_be::library::call_be_library_get_interface(c, 3)?;
        let (id, slot) = read_rider(c, rider, |x| (x.ai_index as u32, x.stats_index as u32));
        ssx3_game_be::rider_attributes::call_attrib1_factor(c, id, slot)?;
        let anim = read_rider(c, rider, |x| x.rider_anim);
        // `a2` still holds the slot word; the answer is compared as a 64-bit value.
        let layer = icall(c, ANIM_LAYER_ID, &Args::whole(&[sx(anim), 2, sx(slot), 0]))?;
        let pose = if layer.v0 != 0x16 {
            zero
        } else {
            lit(c, LIT_BOOST_POSE)
        };
        let m = read_rider(c, rider, |x| x.ground_material) as u32;
        if m.wrapping_sub(0xb) < 3 {
            f20 = f20 * rider_f(c, rider, |x| x.ground_normal[2]).abs();
        }
        let bonus = f24.max(pose * lit(c, LIT_BOOST_POSE_SCALE));
        f22 = f22 + bonus * f20;
        boost = c.peek_at(&[p + P_BOOST], |c| rdf(c, p + P_BOOST));
    }
    let grip = rider_f(c, rider, |x| x.slewed[4].cur) * lit(c, LIT_BOOST_GRIP_SCALE);
    Ok(f25 * (boost * f22 * f26 + grip))
}

// --- RiderGroundState_ComputeDrag. -------------------------------------------------------------

/// The curve through four `{x, y}` points: the end point's `y` outside, the lerp inside.
fn drag_curve(c: &mut Cpu, cfg: u32, x: FpuF32) -> FpuF32 {
    let px = |c: &mut Cpu, i: usize| rdf(c, cfg + D_X[i]);
    let py = |c: &mut Cpu, i: usize| rdf(c, cfg + D_Y[i]);
    let x1 = px(c, 1);
    if x1.lt(x) {
        let x2 = px(c, 2);
        if x2.lt(x) {
            let x3 = px(c, 3);
            if x3.lt(x) {
                py(c, 3)
            } else {
                let (y2, y3) = (py(c, 2), py(c, 3));
                lerp(y2, y3, x - x2, x3 - x2)
            }
        } else {
            let (y1, y2) = (py(c, 1), py(c, 2));
            lerp(y1, y2, x - x1, x2 - x1)
        }
    } else {
        let x0 = px(c, 0);
        if x.lt(x0) {
            py(c, 0)
        } else {
            let (y0, y1) = (py(c, 0), py(c, 1));
            lerp(y0, y1, x - x0, x1 - x0)
        }
    }
}

/// `float RiderGroundState_ComputeDrag(RiderGroundState* this, DragCfg* cfg, float a /*f12*/)`
/// (0x13ccf0): the ground state's along-track drag.
///
/// - The character factors from the back-end library's interface 3 (attribute factors 0, 1 and
///   3 of the rider's id and slot): `k1 = 1 / (f1 * lit + 1)`, `k2 = f3 * lit + 1` (the
///   attribute 0 query's answer is not used). Each query repeats `GetInstance` / `GetInterface`
///   with the argument words the previous call left in `a0`..`a2`.
/// - The drag curve `y(|a| * 0.036)` through the four points of `cfg`, scaled by the blend of
///   `k1` towards 1 over `|a| / 1666.67` (clamped to 0..1).
/// - A ramp `(v - lo) / lo` of the rider's `+0x378` between `lo` and `hi` (0 below, 1 above)
///   scales the lift (`ramp * spd * 3.0004 * spd * k2`) and the turn drag (`ramp * spd * 999.96`).
/// - Materials 2, 3 and 13 scale by `0.5 - depth / this->+8`; climbing (`+0x1e8 > +0x3d8`), a
///   stance mismatch with no lean, and climbing forward on material 13 by `.lit4` factors.
/// - Result: `((-a * surface) * (curve + lift) * climb * stance - turnDrag) * f5`.
pub fn rider_ground_state_compute_drag(c: &mut Cpu, this: u32, cfg: u32, a: FpuF32) -> R<FpuF32> {
    let zero = FpuF32::ZERO;
    let one = FpuF32::ONE;
    let rider = vbase(c, this + GS_RIDER);
    let spd = rider_f(c, rider, |x| x.slewed[3].cur).abs();

    // Attribute 0 (unused answer).
    let _be = ssx3_game_fe::profile_support::call_get_instance_adapter(c)?;
    let _iface = ssx3_game_be::library::call_be_library_get_interface(c, 3)?;
    let (id, slot) = read_rider(c, rider, |x| (x.ai_index as u32, x.stats_index as u32));
    ssx3_game_be::rider_attributes::call_attrib0_factor(c, id, slot)?;

    // Attribute 1: k1.
    let _be = ssx3_game_fe::profile_support::call_get_instance_adapter(c)?;
    let _iface2 = ssx3_game_be::library::call_be_library_get_interface(c, 3)?;
    let (id2, slot2) = read_rider(c, rider, |x| (x.ai_index as u32, x.stats_index as u32));
    ssx3_game_be::rider_attributes::call_attrib1_factor(c, id2, slot2)?;
    let f0 = FpuF32(c.f[0]);
    let k1 = one.div(f0 * lit(c, LIT_DRAG_K1) + one);

    // Attribute 3: k2.
    let _be = ssx3_game_fe::profile_support::call_get_instance_adapter(c)?;
    let _iface3 = ssx3_game_be::library::call_be_library_get_interface(c, 3)?;
    let (id3, slot3) = read_rider(c, rider, |x| (x.ai_index as u32, x.stats_index as u32));
    ssx3_game_be::rider_attributes::call_attrib3_factor_148d80(c, id3, slot3)?;
    let f0 = FpuF32(c.f[0]);
    let k2 = f0 * lit(c, LIT_DRAG_K2) + one;

    // The curve.
    let x = a.abs() * lit(c, LIT_DRAG_CURVE_SCALE);
    // The config is a surface row inside the rider's cache: its slip curve is read as bytes.
    let curve = c.peek_span(cfg + D_X[0], 0x20, |c| drag_curve(c, cfg, x));

    // The blend towards k1.
    let q = a.abs().div(lit(c, LIT_DRAG_MAX));
    let t = if zero.le(q) { q.min(one) } else { zero };
    let blend = one * (k1 * (one - t) + one * t);
    let curve = curve * blend;

    // The ramp.
    let lo = lit(c, LIT_DRAG_RAMP_LO);
    let v = rider_f(c, rider, |x| x.ground_normal[2]);
    let ramp = if lo.le(v) {
        let hi = lit(c, LIT_DRAG_RAMP_HI);
        if v.le(hi) { (v - lo).div(lo) } else { one }
    } else {
        zero
    };
    let lift_term = ramp * (spd * lit(c, LIT_DRAG_LIFT)) * spd * k2;
    let turn_drag = ramp * (spd * lit(c, LIT_DRAG_TURN));

    let material = read_rider(c, rider, |x| x.surface_type) as u32;
    let mut f8 = one;
    if material.wrapping_sub(2) < 2 || material == 13 {
        let depth = rider_f(c, rider, |x| x.snow_offset);
        let size = FpuF32::from_f32(read_ground_motion(c, this, |g| g.powder_depth3_g));
        f8 = FpuF32::from_f32(0.5) - depth.div(size);
    }
    let (climb_a, climb_b, fakie, goofy, lean) = read_rider(c, rider, |x| {
        (
            FpuF32::from_f32(x.velocity[2]),
            FpuF32::from_f32(x.ground_velocity[2]),
            x.is_riding_fakie,
            x.is_goofy_stance,
            FpuF32::from_f32(x.boost_strength),
        )
    });
    let climb = climb_a - climb_b;
    let climb_factor = if zero.lt(climb) {
        lit(c, LIT_DRAG_CLIMB)
    } else {
        one
    };
    let stance = if fakie != goofy && lean.eq_s(zero) {
        lit(c, LIT_DRAG_STANCE)
    } else {
        one
    };
    let mut f5 = one;
    if zero.lt(a) && zero.lt(climb) && material == 13 {
        f5 = lit(c, LIT_DRAG_STEEP);
    }
    let r = -a * f8;
    let r = r * (curve + lift_term);
    let r = r * climb_factor;
    let r = r * stance;
    let r = r - turn_drag;
    Ok(r * f5)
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

fn done_float(c: &mut Cpu, ra: u64, r: R<FpuF32>) {
    if let Ok(v) = r {
        c.f[0] = v.0;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_rider_ground_state_exit(c: &mut Cpu) {
    adapt(c, e_rider_ground_state_exit)
}

fn e_rider_ground_state_exit(c: &mut Cpu, a: &Args) -> Done {
    rider_ground_state_exit(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_rider_ground_state_load_state(c: &mut Cpu) {
    adapt(c, e_rider_ground_state_load_state)
}

fn e_rider_ground_state_load_state(c: &mut Cpu, a: &Args) -> Done {
    rider_ground_state_load_state(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_rider_init_data(c: &mut Cpu) {
    adapt(c, e_rider_init_data)
}

fn e_rider_init_data(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(rider_init_data(c, a.w(0))))
}

fn a_rider_is_computer(c: &mut Cpu) {
    adapt(c, e_rider_is_computer)
}

fn e_rider_is_computer(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(rider_is_computer(c, a.w(0))))
}

fn a_flags64_move_to_second(c: &mut Cpu) {
    adapt(c, e_flags64_move_to_second)
}

fn e_flags64_move_to_second(c: &mut Cpu, a: &Args) -> Done {
    flags64_move_to_second(c, a.w(0), a.w(1));
    Ok(Out::VOID)
}

fn a_flags64_test(c: &mut Cpu) {
    adapt(c, e_flags64_test)
}

fn e_flags64_test(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(flags64_test(c, a.w(0), a.w(1)) as u32))
}

fn a_flags64_test_second(c: &mut Cpu) {
    adapt(c, e_flags64_test_second)
}

fn e_flags64_test_second(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(flags64_test_second(c, a.w(0), a.w(1)) as u32))
}

fn a_rider_is_control_mode3(c: &mut Cpu) {
    adapt(c, e_rider_is_control_mode3)
}

fn e_rider_is_control_mode3(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(rider_is_control_mode3(c, a.w(0)) as u32))
}

fn a_rider_ground_state_compute_boost_accel(c: &mut Cpu) {
    adapt(c, e_rider_ground_state_compute_boost_accel)
}

fn e_rider_ground_state_compute_boost_accel(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::fpu(rider_ground_state_compute_boost_accel(
        c,
        a.w(0),
        a.w(1),
        a.f(0),
    )?))
}

fn a_rider_ground_state_compute_drag(c: &mut Cpu) {
    adapt(c, e_rider_ground_state_compute_drag)
}

fn e_rider_ground_state_compute_drag(c: &mut Cpu, args: &Args) -> Done {
    let a = args.f(0);
    Ok(Out::fpu(rider_ground_state_compute_drag(
        c,
        args.w(0),
        args.w(1),
        a,
    )?))
}

/// The replacements of this unit: (address, adapter, name).
/// RiderGroundState_LoadState called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_ground_state_load_state(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0013f880;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_ground_state_load_state)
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
        let ra = c.g[RA][0];
        let r = rider_ground_state_load_state(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Rider_InitData called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_init_data(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00140738;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_init_data)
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
        let v = rider_init_data(c, x0);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Flags64_MoveToSecond called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_flags64_move_to_second(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00144670;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_flags64_move_to_second)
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
        flags64_move_to_second(c, x0, x1);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Flags64_Test called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_flags64_test(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x001446a0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_flags64_test)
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
        let v = flags64_test(c, x0, x1);
        set_ret(c, v as u32);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Flags64_TestSecond called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_flags64_test_second(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x001446b8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_flags64_test_second)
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
        let v = flags64_test_second(c, x0, x1);
        set_ret(c, v as u32);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Rider_IsControlMode3 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_is_control_mode3(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x001448a8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_is_control_mode3)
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
        let v = rider_is_control_mode3(c, x0);
        set_ret(c, v as u32);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// RiderGroundState_ComputeDrag called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_ground_state_compute_drag(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    f0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0013ccf0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_ground_state_compute_drag)
    {
        c.f[12] = f0;
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter_f(
        AT,
        [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0],
        [f0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.f[12] = f0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let a = ssx3_game_base::ps2f::FpuF32(f0);
        let r = rider_ground_state_compute_drag(c, x0, x1, a);
        done_float(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// RiderGroundState_ComputeBoostAccel called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_ground_state_compute_boost_accel(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    f0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0013c948;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_ground_state_compute_boost_accel)
    {
        c.f[12] = f0;
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter_f(
        AT,
        [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0],
        [f0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.f[12] = f0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = rider_ground_state_compute_boost_accel(c, x0, x1, ssx3_game_base::ps2f::FpuF32(f0));
        done_float(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0013_f410,
        a_rider_ground_state_exit,
        "RiderGroundState_Exit",
    ),
    (
        0x0013_f880,
        a_rider_ground_state_load_state,
        "RiderGroundState_LoadState",
    ),
    (0x0014_0738, a_rider_init_data, "Rider_InitData"),
    (0x0014_0bc8, a_rider_is_computer, "Rider_IsComputer"),
    (
        0x0014_4670,
        a_flags64_move_to_second,
        "Flags64_MoveToSecond",
    ),
    (0x0014_46a0, a_flags64_test, "Flags64_Test"),
    (0x0014_46b8, a_flags64_test_second, "Flags64_TestSecond"),
    (
        0x0014_48a8,
        a_rider_is_control_mode3,
        "Rider_IsControlMode3",
    ),
    (
        0x0013_c948,
        a_rider_ground_state_compute_boost_accel,
        "RiderGroundState_ComputeBoostAccel",
    ),
    (
        0x0013_ccf0,
        a_rider_ground_state_compute_drag,
        "RiderGroundState_ComputeDrag",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, adopt_stale, put_vec};
    use ssx3_game_base::vbase::VbPtr;
    use std::cell::RefCell;
    use std::collections::BTreeSet;

    /// The ground state's second friction word (`+8`) and last air time stamp (`+0x14`).
    const GS_FRICTION_B: u32 = 0x8;
    const GS_BEFORE: u32 = 0x14;

    /// The rider's raw offsets the fixtures write (the old bodies read them as words).
    const R_BRAKE: u32 = 0x214;
    const R_GRIP: u32 = 0x220;
    const R_HEADING: u32 = 0x1b0;
    const R_VEL: u32 = 0x1e0;
    const R_CLIMB_A: u32 = 0x1e8;
    const R_SPEED_Z: u32 = 0x1f0;
    const R_EXIT_SLEW_A: u32 = 0x2c0;
    const R_EXIT_SLEW_A2: u32 = 0x2c4;
    const R_EXIT_SLEW_B: u32 = 0x20c;
    const R_EXIT_SLEW_B2: u32 = 0x210;
    const R_EXIT_SLEW_C: u32 = 0x2cc;
    const R_EXIT_SLEW_C2: u32 = 0x2d0;
    const R_CONTACT_FLAGS: u32 = 0x2d4;
    const R_BOOST_A: u32 = 0x2e8;
    const R_LEAN: u32 = 0x2fc;
    const R_STANCE_A: u32 = 0x320;
    const R_STANCE_B: u32 = 0x324;
    const R_VERT_SPEED: u32 = 0x378;
    const R_STEEP: u32 = 0x3a8;
    const R_CLIMB_B: u32 = 0x3d8;
    const R_BOOST_MATERIAL: u32 = 0x434;
    const R_DRAG_MATERIAL: u32 = 0x438;
    const R_DEPTH: u32 = 0x454;
    const R_FINISH: u32 = 0x470;
    const R_FALL_LINE: u32 = 0x4cc;
    const R_ANIM: u32 = 0x784;
    const R_AI_ID: u32 = 0x86c;
    const R_IS_AI: u32 = 0x874;
    const R_CHAR_SLOT: u32 = 0xb34;

    /// This module's gate word and magic (other modules of the crate hook the same slots), and
    /// its fixture data in `DATA+0x10000..0x40000`.
    const GATE: u32 = DATA + 0x63b0;
    const MAGIC: u32 = 0x5e07_003b;
    const THIS: u32 = DATA + 0x1_0000;
    const RIDER: u32 = DATA + 0x1_1000;
    /// Scripts of the fakes: one answer per kind, 0x40 bytes apart (the first word after the
    /// count).
    const SCRIPT: u32 = DATA + 0x1_0100;
    const BEP: u32 = DATA + 0x1_5100;
    const IFACEP: u32 = DATA + 0x1_5200;
    /// The tuning block and the drag config.
    const PARAM: u32 = DATA + 0x1_6000;
    const CFG: u32 = DATA + 0x1_6200;
    /// The result words the wrappers store.
    const OUT: u32 = DATA + 0x1_6400;
    /// The flags struct, and the interface object with its vtable for `LoadState`.
    const FLAGS: u32 = DATA + 0x1_7000;
    const IFACE: u32 = DATA + 0x1_d000;
    const IVT: u32 = DATA + 0x1_d100;
    const FAKE_METHOD: u32 = fakes::FAKE;

    const K_FRAME: u32 = 0;
    const K_ATAN: u32 = 1;
    const K_LAYER: u32 = 2;
    const K_A1: u32 = 3;
    const K_A3: u32 = 4;

    const SEEDS: u32 = 600;

    thread_local! {
        /// (callee, a1) of every gated fake call made in this test thread.
        static HITS: RefCell<BTreeSet<(u32, u32)>> = const { RefCell::new(BTreeSet::new()) };
    }

    fn record(target: u32, a1: u32) {
        HITS.with(|h| {
            h.borrow_mut().insert((target, a1));
        });
    }

    fn pick<T: Copy>(r: &mut Rng, of: &[T]) -> T {
        of[r.next_u32() as usize % of.len()]
    }

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    /// Counts a machine's fake calls; the one numbered `fakes::LOG_UNWIND_AT` unwinds.
    fn unwinds(c: &mut Cpu) -> bool {
        let n = c.bus.read32(fakes::LOG_COUNT);
        c.bus.write32(fakes::LOG_COUNT, n + 1);
        if n == c.bus.read32(fakes::LOG_UNWIND_AT) {
            c.pc = 0xdead_0000 | n << 4;
            return true;
        }
        false
    }

    /// The scripted answer of kind `kind`.
    fn next(c: &mut Cpu, kind: u32) -> u32 {
        c.bus.read32(SCRIPT + kind * 0x40 + 4)
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident $addr:literal |$c:ident| $body:expr;)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c);
                    }
                    record($addr, $c.g[A1][0] as u32);
                    if unwinds($c) {
                        return;
                    }
                    $body
                }
            )*

            /// Hook the fakes into the override slots (once per process) and open the gate for
            /// this machine.
            fn arm(c: &mut Cpu) {
                $(hook(ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)), $name);)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_frame s00 OVERRIDE_001298C8 f_001298c8__generated 0x0012_98c8 |c| {
            let v = next(c, K_FRAME);
            answer(c, v)
        };
        // `Rider_UpdateSpeedAnims`, run by `Rider_UpdateSlewedParams` before its slews (the rate
        // test below drives that consumer).
        fake_speed_anims s00 OVERRIDE_00120378 f_00120378__generated 0x0012_0378 |c| answer(c, 0);
        fake_be s01 OVERRIDE_0014DC80 f_0014dc80__generated 0x0014_dc80 |c| answer(c, BEP);
        fake_be_interface s01 OVERRIDE_0014DD58 f_0014dd58__generated 0x0014_dd58 |c| answer(c, IFACEP);
        fake_attrib0 s01 OVERRIDE_001494C0 f_001494c0__generated 0x0014_94c0 |c| {
            c.f[0] = 0x3f80_0000;
            answer(c, 0)
        };
        fake_attrib1 s01 OVERRIDE_001493D8 f_001493d8__generated 0x0014_93d8 |c| {
            c.f[0] = next(c, K_A1);
            answer(c, 0)
        };
        fake_attrib3 s01 OVERRIDE_00148D80 f_00148d80__generated 0x0014_8d80 |c| {
            c.f[0] = next(c, K_A3);
            answer(c, 0)
        };
        fake_atan s10 OVERRIDE_0031C228 f_0031c228__generated 0x0031_c228 |c| {
            c.f[0] = next(c, K_ATAN);
            answer(c, 0)
        };
        fake_layer s10 OVERRIDE_00312AA0 f_00312aa0__generated 0x0031_2aa0 |c| {
            // 0x16, another id, and an id equal in the low word only (a 64-bit compare).
            let k = next(c, K_LAYER) as usize % 3;
            c.g[V0][0] = [0x16u64, 0x17, 0x1_0000_0016][k];
            c.pc = c.g[RA][0] as u32;
        };
    }

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn putf(c: &mut Cpu, a: u32, x: f32) {
        put32(c, a, x.to_bits());
    }

    fn put_lit(c: &mut Cpu, off: u32, x: f32) {
        put32(c, GAME_GP - off, x.to_bits());
    }

    fn put_script(c: &mut Cpu, kind: u32, v: u32) {
        put32(c, SCRIPT + kind * 0x40 + 4, v);
    }

    /// Half the seeds: the ground state's `_vb$6cRider` word is a live typed word with wrong
    /// bytes behind it (after every raw write), so a raw read of it fails the test.
    fn stale_vbase(c: &mut Cpu, r: &mut Rng) {
        if r.next_u32() % 2 == 1 {
            adopt_stale::<VbPtr>(c, THIS + GS_RIDER);
        }
    }

    /// Whether the run uses every seed (the coverage checks need them).
    fn full_run() -> bool {
        matches!(
            std::env::var("SSX3_DIFF_SEEDS").as_deref(),
            Err(_) | Ok("all")
        )
    }

    // --- Exit. ----------------------------------------------------------------------------

    fn exit_setup(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, 0x5e07_003b_0000_0000 ^ 0x13_f410, 0);
        c.pc = 0x0013_f410;
        arm(c);
        put_lit(c, LIT_EXIT_A, pick(&mut r, &[0.0f32, 0.5, -2.0]));
        put_lit(c, LIT_EXIT_B, pick(&mut r, &[1.0f32, 0.25, -3.0]));
        c.g[A0][0] = sx(THIS);
        // The old body leaves `a1`..`a3` alone for the counter.
        c.g[A1][0] = 0;
        c.g[A2][0] = 0;
        c.g[A3][0] = 0;
        put32(c, THIS + GS_RIDER, RIDER);
        for off in [
            R_EXIT_SLEW_A,
            R_EXIT_SLEW_A2,
            R_EXIT_SLEW_B,
            R_EXIT_SLEW_B2,
            R_EXIT_SLEW_C,
            R_EXIT_SLEW_C2,
        ] {
            let v = r.next_u32() | 1;
            put32(c, RIDER + off, v);
        }
        let stamp = pick(&mut r, &[u32::MAX, 0, 100, 12345, 0x8000_0000]);
        put32(c, THIS + GS_BEFORE, stamp);
        let now = pick(&mut r, &[2000u32, 3, 600, 0x4000_0000]);
        put_script(c, K_FRAME, now);
        stale_vbase(c, &mut r);
    }

    /// `Exit`: the first exit (stamp -1: `now - 500`, also when `now` is below 500) and later
    /// ones (stamp stored as is), the three slew resets with their zeroed words.
    #[test]
    fn rider_ground_state_exit_boundary() {
        fakes::boundary_mapped(
            a_rider_ground_state_exit,
            SEEDS,
            &exit_setup,
            fakes::kernel_map,
            &[],
        );
    }

    /// Typed side only: the 500 frames are 1000 ticks at 120 Hz.
    #[test]
    fn rider_ground_state_exit_rate() {
        let stamp = |hz: u32| {
            let mut c = crate::difftest::fresh();
            let _ = fakes::machine(&mut c, 0, 0x5e07_003b_0000_0000 ^ 0x13_f411, 0);
            arm(&mut c);
            put32(&mut c, THIS + GS_RIDER, RIDER);
            put32(&mut c, THIS + GS_BEFORE, u32::MAX);
            put_script(&mut c, K_FRAME, 5000);
            tick::set_for_test(&mut c, hz);
            c.g[A0][0] = sx(THIS);
            a_rider_ground_state_exit(&mut c);
            c.bus.read32(THIS + GS_BEFORE)
        };
        assert_eq!(stamp(60), 4500);
        assert_eq!(stamp(120), 4000);
    }

    /// The three slews `Exit` resets: the value slot (its rate cache is at `+4`, its target at
    /// `+8`).
    const TWIST: u32 = R_EXIT_SLEW_A - 4;
    const ROLL: u32 = R_EXIT_SLEW_B - 4;
    const KNEE: u32 = R_EXIT_SLEW_C - 4;

    /// The executable's bits of `Exit`'s two `.lit4` rates, as `tick::PER_TICK` documents them
    /// (the synthetic image holds hash words there, which `patch_per_tick` leaves alone).
    fn put_stock_exit_lits(c: &mut Cpu) {
        for entry in [GAME_GP - LIT_EXIT_A, GAME_GP - LIT_EXIT_B] {
            let row = tick::PER_TICK.iter().find(|e| e.0 == entry);
            put32(c, entry, row.expect("PER_TICK row").1);
        }
    }

    /// `Exit` through its adapter on the boundary fixture at `hz`: the game image with `Exit`'s
    /// stock `.lit4` words, rewritten by the real `tick::patch_per_tick`, the rate set the way
    /// the game holds it.
    fn exit_at_rate(hz: u32) -> Box<Cpu> {
        let mut c = crate::difftest::fresh();
        exit_setup(&mut c, 3);
        // After the fixture, which writes random pool words.
        crate::difftest::elf_image(&mut c);
        put_stock_exit_lits(&mut c);
        tick::patch_per_tick(&mut c, hz);
        tick::set_for_test(&mut c, hz);
        a_rider_ground_state_exit(&mut c);
        c
    }

    /// `Exit` caches the take-off slew rates scaled to the tick rate: the executable's bits at
    /// 60 Hz, halved at 120, quartered at 240.
    #[test]
    fn rider_ground_state_exit_caches_scaled_rates() {
        let mut image = crate::difftest::fresh();
        crate::difftest::elf_image(&mut image);
        put_stock_exit_lits(&mut image);
        assert_eq!(GAME_GP - LIT_EXIT_A, 0x0049_c148);
        assert_eq!(GAME_GP - LIT_EXIT_B, 0x0049_c14c);
        let stock_a = image.bus.read32(GAME_GP - LIT_EXIT_A);
        let stock_b = image.bus.read32(GAME_GP - LIT_EXIT_B);
        // The executable's 0.05 is 0x3d4cccce, one ULP above Rust's `0.05f32` (0x3d4ccccd), and
        // `patch_per_tick` leaves an entry alone unless it holds the exact stock bits.
        assert_eq!(stock_a, 0x3d4c_ccce, "image word 0x49c148");
        assert_eq!(stock_b, 0x3fd5_5556, "image word 0x49c14c");
        // Stock divided by hz / 60: a power of two, so exact.
        for (hz, want_a, want_b) in [
            (60u32, 0x3d4c_ccce, 0x3fd5_5556),
            (120, 0x3ccc_ccce, 0x3f55_5556),
            (240, 0x3c4c_ccce, 0x3ed5_5556),
        ] {
            let mut c = exit_at_rate(hz);
            // What Exit cached, first.
            assert_eq!(
                c.bus.read32(RIDER + R_EXIT_SLEW_A),
                want_a,
                "{hz} Hz twist rate"
            );
            assert_eq!(
                c.bus.read32(RIDER + R_EXIT_SLEW_B),
                want_a,
                "{hz} Hz roll rate"
            );
            assert_eq!(
                c.bus.read32(RIDER + R_EXIT_SLEW_C),
                want_b,
                "{hz} Hz knee rate"
            );
            // Then the table behind it.
            assert_eq!(tick::per_tick_at(hz, 0x0049_c148, stock_a), want_a);
            assert_eq!(tick::per_tick_at(hz, 0x0049_c14c, stock_b), want_b);
        }
    }

    /// Exit's cache, then one 60 Hz frame of the real `Rider_UpdateSlewedParams` (`hz / 60`
    /// updates), ends on the same value at every rate: moved by the 60 Hz rate, or on the target
    /// when it is within reach.
    #[test]
    fn rider_ground_state_exit_slew_follows_the_rate() {
        // (value slot, the 60 Hz rate, starts, tolerance).
        let cases: [(u32, f32, [f32; 4], f32); 3] = [
            (TWIST, 0.05, [-0.8, -0.01, 0.01, 0.8], 2e-6),
            (ROLL, 0.05, [-0.8, -0.01, 0.01, 0.8], 2e-6),
            (KNEE, 5.0 / 3.0, [-5.0, -0.8, 0.8, 5.0], 1e-5),
        ];
        for (slot, rate60, starts, tol) in cases {
            for start in starts {
                let got = [60u32, 120, 240].map(|hz| {
                    let mut c = exit_at_rate(hz);
                    c.bus.write32(RIDER + slot, start.to_bits());
                    for _ in 0..hz / 60 {
                        let done = crate::rider_11::rider_update_slewed_params(&mut c, RIDER);
                        assert!(done.is_ok());
                    }
                    f32::from_bits(c.bus.read32(RIDER + slot))
                });
                let want = if start.abs() <= rate60 {
                    0.0
                } else {
                    start - start.signum() * rate60
                };
                assert!(
                    got.iter().all(|v| (v - want).abs() < tol),
                    "slot {slot:#x} from {start}: 60/120/240 Hz end on {got:?}, want {want}"
                );
            }
        }
    }

    // --- LoadState. -----------------------------------------------------------------------

    /// `LoadState`: the interface's slot 2 at a random `this` delta, answered by the oracle's
    /// fake.
    #[test]
    fn rider_ground_state_load_state_boundary() {
        fakes::boundary_mapped(
            a_rider_ground_state_load_state,
            60,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x5e07_003b_0000_0000 ^ 0x13_f880, 0);
                c.pc = 0x0013_f880;
                put32(c, IFACE, IVT);
                let delta = (r.next_u32() as i16 as i32 & !3) as u32;
                c.bus.write16(IVT + 0x10, delta as u16);
                put32(c, IVT + 0x14, FAKE_METHOD);
                c.g[A0][0] = sx(DATA + 0x1_d200 + (r.next_u32() & 0xff0));
                c.g[A1][0] = sx(IFACE);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- The leaf functions. --------------------------------------------------------------

    fn store_v0(c: &mut Cpu) {
        c.bus.write32(OUT, c.g[V0][0] as u32);
        c.bus.write32(OUT + 4, (c.g[V0][0] >> 32) as u32);
    }

    macro_rules! leaf_pair {
        ($typed:ident, $adapter:ident) => {
            fn $typed(c: &mut Cpu) {
                let ra = c.g[RA][0] as u32;
                $adapter(c);
                if c.pc == ra {
                    store_v0(c);
                }
            }
        };
    }

    leaf_pair!(typed_init, a_rider_init_data);
    leaf_pair!(typed_computer, a_rider_is_computer);
    leaf_pair!(typed_mode3, a_rider_is_control_mode3);
    leaf_pair!(typed_ftest, a_flags64_test);
    leaf_pair!(typed_ftest2, a_flags64_test_second);
    // `MoveToSecond` is void: its `v0` is a register leftover (`mask & first`), not an output,
    // so nothing is stored; the oracle compares the two flag words in RAM.
    fn typed_fmove(c: &mut Cpu) {
        a_flags64_move_to_second(c);
    }

    /// `InitData`: the rider's block filled with random words first, so every store (and every
    /// word beside the cleared ranges) shows. The returned rider is stored as well.
    #[test]
    fn rider_init_data_boundary() {
        fakes::boundary_mapped(
            typed_init,
            40,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x5e07_003b_0000_0000 ^ 0x14_0738, 0);
                c.pc = 0x0014_0738;
                for i in 0..0x400 {
                    let v = r.next_u32() | 1;
                    put32(c, RIDER + 4 * i, v);
                }
                put32(c, OUT, 0xdead_beef);
                put32(c, OUT + 4, 0xdead_beef);
                c.g[A0][0] = sx(RIDER);
            },
            fakes::kernel_map,
            &[],
        );
    }

    fn rider_word_setup(c: &mut Cpu, seed: u32, entry: u32, off: u32, words: &[u32]) {
        let mut r = fakes::machine(c, seed, 0x5e07_003b_0000_0000 ^ entry as u64, 0);
        c.pc = entry;
        let w = pick(&mut r, words);
        put32(c, RIDER + off, w);
        put32(c, OUT, 0xdead_beef);
        put32(c, OUT + 4, 0xdead_beef);
        c.g[A0][0] = sx(RIDER);
    }

    /// `IsComputer`: the flag word 0, 1, 2, -1 (the xor on a sign-extended word).
    #[test]
    fn rider_is_computer_boundary() {
        fakes::boundary_mapped(
            typed_computer,
            40,
            &|c, seed| {
                rider_word_setup(
                    c,
                    seed,
                    0x0014_0bc8,
                    R_IS_AI,
                    &[0, 1, 2, u32::MAX, 0x8000_0001],
                );
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// `IsControlMode3`: the mode word 3, others, 3 with a high bit (a compare of the
    /// sign-extended word).
    #[test]
    fn rider_is_control_mode3_boundary() {
        fakes::boundary_mapped(
            typed_mode3,
            40,
            &|c, seed| {
                rider_word_setup(
                    c,
                    seed,
                    0x0014_48a8,
                    R_CONTROL_MODE,
                    &[3, 0, 1, 2, 4, u32::MAX, 0x8000_0003],
                );
            },
            fakes::kernel_map,
            &[],
        );
    }

    fn flags_setup(c: &mut Cpu, seed: u32, entry: u32) {
        let mut r = fakes::machine(c, seed, 0x5e07_003b_0000_0000 ^ entry as u64, 0);
        c.pc = entry;
        let word = |r: &mut Rng| -> u64 {
            let n = r.next_u32() % 64;
            match r.next_u32() % 4 {
                0 => 0,
                1 => u64::MAX,
                2 => 1u64 << n,
                _ => (r.next_u32() as u64) << 32 | r.next_u32() as u64,
            }
        };
        let (a, b) = (word(&mut r), word(&mut r));
        c.bus.write64(FLAGS, a);
        c.bus.write64(FLAGS + 8, b);
        put32(c, OUT, 0xdead_beef);
        put32(c, OUT + 4, 0xdead_beef);
        c.g[A0][0] = sx(FLAGS);
        // The bit index: in range, at the ends, and past 63 (masked).
        let bit = pick(
            &mut r,
            &[0u32, 1, 31, 32, 62, 63, 64, 65, 0x7f, 0xffff_ffff],
        );
        let bit = if r.next_u32() % 2 == 0 {
            r.next_u32() % 64
        } else {
            bit
        };
        c.g[A1][0] = sx(bit);
    }

    /// `Flags64_Test`: sparse, full, empty and random words; every bit index and indices past 63.
    #[test]
    fn flags64_test_boundary() {
        fakes::boundary_mapped(
            typed_ftest,
            SEEDS,
            &|c, seed| flags_setup(c, seed, 0x0014_46a0),
            fakes::kernel_map,
            &[],
        );
    }

    /// `Flags64_TestSecond`: the same on the second word.
    #[test]
    fn flags64_test_second_boundary() {
        fakes::boundary_mapped(
            typed_ftest2,
            SEEDS,
            &|c, seed| flags_setup(c, seed, 0x0014_46b8),
            fakes::kernel_map,
            &[],
        );
    }

    /// `Flags64_MoveToSecond`: the bit set and clear in the first word, the second word with the
    /// bit set and clear; both words stored.
    #[test]
    fn flags64_move_to_second_boundary() {
        fakes::boundary_mapped(
            typed_fmove,
            SEEDS,
            &|c, seed| flags_setup(c, seed, 0x0014_4670),
            fakes::kernel_map,
            &[],
        );
    }

    // --- ComputeBoostAccel. ---------------------------------------------------------------

    fn typed_boost(c: &mut Cpu) {
        let ra = c.g[RA][0] as u32;
        a_rider_ground_state_compute_boost_accel(c);
        if c.pc == ra {
            c.bus.write32(OUT, c.f[0]);
        }
    }

    fn boost_setup(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, 0x5e07_003b_0000_0000 ^ 0x13_c948, 0);
        c.pc = 0x0013_c948;
        arm(c);
        put_lit(c, LIT_BOOST_HIGH_MATERIAL, 0.7);
        put_lit(c, LIT_BOOST_FADE, 0.8);
        put_lit(c, LIT_BOOST_ANGLE_NEG_HALF, -1.5707964);
        put_lit(c, LIT_BOOST_ANGLE_POS_HALF, 1.5707964);
        put_lit(c, LIT_BOOST_ANGLE_ADD, 3.1415927);
        put_lit(c, LIT_BOOST_ANGLE_SUB, 3.1415927);
        put_lit(c, LIT_BOOST_TURN_SCALE, 0.15915494);
        put_lit(c, LIT_BOOST_TURN_SPAN, 6.2831855);
        put_lit(c, LIT_BOOST_LEAN_SCALE, 2.0);
        put_lit(c, LIT_BOOST_SPEED_BOUND, 1.0);
        put_lit(c, LIT_BOOST_STEEP_A, 0.5);
        put_lit(c, LIT_BOOST_STEEP_B, 0.75);
        put_lit(c, LIT_BOOST_STEEP_NEG, 0.4);
        put_lit(c, LIT_BOOST_CAP_SCALE, 100.0);
        put_lit(c, LIT_BOOST_CAP, 5.0);
        put_lit(c, LIT_BOOST_POSE, 2.0);
        put_lit(c, LIT_BOOST_POSE_SCALE, 0.5);
        put_lit(c, LIT_BOOST_GRIP_SCALE, 3.0);
        c.g[A0][0] = sx(THIS);
        c.g[A1][0] = sx(PARAM);
        // The old body passes the entry `a2`/`a3` through to every callee.
        c.g[A2][0] = 0;
        c.g[A3][0] = 0;
        put32(c, THIS + GS_RIDER, RIDER);
        put32(c, OUT, 0);

        // Mostly the running case; the early returns now and then.
        let brake = pick(&mut r, &[0.0f32, 0.0, 0.0, 0.0, -0.0, 1.0]);
        putf(c, RIDER + R_BRAKE, brake);
        let finish = pick(&mut r, &[-1.0f32, -1.0, -1.0, -2.0, 0.0, 1.0, -0.0]);
        putf(c, RIDER + R_FINISH, finish);
        let material = pick(&mut r, &[0u32, 5, 11, 12, 13, 14, 16, 17, 20, u32::MAX]);
        put32(c, RIDER + R_BOOST_MATERIAL, material);
        let flags = pick(&mut r, &[0u16, 0x10, 0x30, 0x8000, 0x8010, 0x0f]);
        c.bus.write16(RIDER + R_CONTACT_FLAGS, flags);
        // The heading: x zero / positive / negative, y zero / positive / negative.
        let hx = pick(&mut r, &[0.0f32, 1.0, -1.0, 2.0, -3.0, 0.5, -0.0]).to_bits();
        let hy = pick(&mut r, &[0.0f32, 1.0, -1.0, 0.5, -2.0, 3.0]).to_bits();
        put_vec(c, RIDER + R_HEADING, [hx, hy, r.next_u32(), r.next_u32()]);
        let fall = pick(&mut r, &[0.0f32, 0.5, -1.0, 3.0, 1.5, -7.0, 0.1]);
        putf(c, RIDER + R_FALL_LINE, fall);
        putf(
            c,
            RIDER + R_BOOST_A,
            pick(&mut r, &[1.0f32, 0.0, -1.0, 2.0]),
        );
        putf(
            c,
            RIDER + R_LEAN,
            pick(&mut r, &[0.0f32, 0.5, 2.0, -1.0, -0.0]),
        );
        putf(
            c,
            RIDER + R_SPEED_Z,
            pick(&mut r, &[0.0f32, 0.3, -0.5, 2.0, -3.0]),
        );
        putf(
            c,
            RIDER + R_STEEP,
            pick(&mut r, &[-1.0f32, 0.0, 1.0, 2.0, -0.0]),
        );
        let lane =
            |r: &mut Rng| pick(r, &[0.0f32, 0.5, -3.0, 20.0, -50.0, 1.0, 0.25, 3.0]).to_bits();
        put_vec(
            c,
            RIDER + R_VEL,
            [lane(&mut r), lane(&mut r), lane(&mut r), lane(&mut r)],
        );
        putf(
            c,
            RIDER + R_VERT_SPEED,
            pick(&mut r, &[-0.5f32, 0.3, 1.0, 0.0, -2.0]),
        );
        putf(c, RIDER + R_GRIP, pick(&mut r, &[0.5f32, 1.0, -1.0, 0.0]));
        put32(c, RIDER + R_ANIM, 0x1234_0000 + (r.next_u32() & 0xff0));
        put32(c, RIDER + R_AI_ID, 0x11 + (r.next_u32() & 0xff));
        put32(c, RIDER + R_CHAR_SLOT, 0x22 + (r.next_u32() & 0xff));
        let acc = pick(&mut r, &[0.5f32, 1.0, 2.0, -1.0, 0.01, 0.0]);
        putf(c, PARAM + P_ACCEL, acc);
        putf(
            c,
            PARAM + P_BOOST,
            pick(&mut r, &[0.5f32, 1.0, 2.0, -1.0, 100.0]),
        );
        // The unsteered registers the callees see.
        c.f[12] = pick(&mut r, &[0.0f32, 1.25, -7.5]).to_bits();
        c.f[13] = pick(&mut r, &[0.0f32, 2.5]).to_bits();
        put_script(
            c,
            K_ATAN,
            pick(&mut r, &[-1.2f32, 0.0, 0.7, 1.5, -0.3, 3.0, -3.0]).to_bits(),
        );
        put_script(c, K_LAYER, r.next_u32());
        put_script(c, K_A1, pick(&mut r, &[0.0f32, 1.0, 2.5]).to_bits());
        stale_vbase(c, &mut r);
    }

    /// `ComputeBoostAccel`: the early returns (`+0x214` non-zero, `+0x470` not negative), the
    /// flagged slope, the arctangent branches (x zero with y zero / positive / negative, x
    /// positive, x negative with y positive and not), the fold with and without the floor
    /// correction, inside and outside the fade; materials below 17, 17 and up, 11..13; the speed
    /// term with and without the steep bound; the cap with room and without; the pose id 0x16,
    /// another, and equal in the low word only; the result in `f0`.
    #[test]
    fn rider_ground_state_compute_boost_accel_boundary() {
        HITS.with(|h| h.borrow_mut().clear());
        // The seeds past `SEEDS` unwind at one of the five calls.
        fakes::boundary_mapped(
            typed_boost,
            SEEDS + 300,
            &|c, seed| {
                boost_setup(c, seed);
                if seed >= SEEDS {
                    c.bus.write32(fakes::LOG_UNWIND_AT, seed % 5);
                }
            },
            fakes::kernel_map,
            &[],
        );
        if !full_run() {
            return;
        }
        HITS.with(|h| {
            let h = h.borrow();
            for target in [
                0x0031_c228u32,
                0x0014_dc80,
                0x0014_dd58,
                0x0014_93d8,
                0x0031_2aa0,
            ] {
                assert!(h.iter().any(|k| k.0 == target), "{target:#x} not reached");
            }
        });
    }

    // --- ComputeDrag. ---------------------------------------------------------------------

    fn typed_drag(c: &mut Cpu) {
        let ra = c.g[RA][0] as u32;
        a_rider_ground_state_compute_drag(c);
        if c.pc == ra {
            c.bus.write32(OUT, c.f[0]);
        }
    }

    fn drag_setup(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, 0x5e07_003b_0000_0000 ^ 0x13_ccf0, 0);
        c.pc = 0x0013_ccf0;
        arm(c);
        put_lit(c, LIT_DRAG_K1, 0.31941402);
        put_lit(c, LIT_DRAG_CURVE_SCALE, 0.036);
        put_lit(c, LIT_DRAG_K2, 0.46218693);
        put_lit(c, LIT_DRAG_MAX, 1666.6667);
        put_lit(c, LIT_DRAG_RAMP_LO, 0.1);
        put_lit(c, LIT_DRAG_RAMP_HI, 0.2);
        put_lit(c, LIT_DRAG_LIFT, 3.0004208);
        put_lit(c, LIT_DRAG_TURN, 999.96);
        put_lit(c, LIT_DRAG_CLIMB, 0.5999583);
        put_lit(c, LIT_DRAG_STANCE, 1.1147289);
        put_lit(c, LIT_DRAG_STEEP, 34.841446);
        c.g[A0][0] = sx(THIS);
        c.g[A1][0] = sx(CFG);
        c.g[A2][0] = 0;
        c.g[A3][0] = 0;
        put32(c, THIS + GS_RIDER, RIDER);
        put32(c, OUT, 0);
        putf(
            c,
            THIS + GS_FRICTION_B,
            pick(&mut r, &[4.0f32, 2.0, 8.0, 0.5]),
        );
        // The curve points: x 1, 2, 3, 4 (so `|a| * 0.036` lands before p0, in each band, on the
        // joins and past p3).
        let ys = [0.2f32, 0.5, 0.9, 0.4];
        for i in 0..4 {
            putf(c, CFG + D_X[i], (i + 1) as f32);
            putf(c, CFG + D_Y[i], ys[i]);
        }
        let mag = pick(
            &mut r,
            &[
                0.0f32, 20.0, 27.777779, 40.0, 55.555557, 60.0, 80.0, 83.33333, 100.0, 111.11111,
                120.0, 2000.0,
            ],
        );
        let a = if r.next_u32() % 2 == 0 { mag } else { -mag };
        putf(c, RIDER + R_BRAKE, pick(&mut r, &[0.0f32, 1.0, -2.0, 3.0]));
        putf(
            c,
            RIDER + R_VERT_SPEED,
            pick(&mut r, &[0.0f32, 0.05, 0.1, 0.15, 0.2, 0.3, -1.0]),
        );
        put32(
            c,
            RIDER + R_DRAG_MATERIAL,
            pick(&mut r, &[2u32, 3, 13, 0, 5, 14, 1, 4]),
        );
        putf(c, RIDER + R_DEPTH, pick(&mut r, &[0.25f32, 1.0, -0.5]));
        putf(
            c,
            RIDER + R_CLIMB_A,
            pick(&mut r, &[0.0f32, 1.0, -1.0, 5.0]),
        );
        putf(
            c,
            RIDER + R_CLIMB_B,
            pick(&mut r, &[0.0f32, 1.0, -1.0, 5.0]),
        );
        put32(c, RIDER + R_STANCE_A, pick(&mut r, &[0u32, 1, 7]));
        put32(c, RIDER + R_STANCE_B, pick(&mut r, &[0u32, 1, 7]));
        putf(c, RIDER + R_LEAN, pick(&mut r, &[0.0f32, 0.0, 1.5, -0.0]));
        put32(c, RIDER + R_AI_ID, 0x11 + (r.next_u32() & 0xff));
        put32(c, RIDER + R_CHAR_SLOT, 0x22 + (r.next_u32() & 0xff));
        put_script(
            c,
            K_A1,
            pick(&mut r, &[0.0f32, 1.0, 2.5, -0.5, 10.0]).to_bits(),
        );
        put_script(
            c,
            K_A3,
            pick(&mut r, &[0.0f32, 1.0, 2.5, -0.5, 10.0]).to_bits(),
        );
        // `a` (the float argument, also the register the callees see in f12), `f13`.
        c.f[12] = a.to_bits();
        c.f[13] = pick(&mut r, &[0.0f32, 2.5]).to_bits();
        stale_vbase(c, &mut r);
    }

    /// `ComputeDrag`: `a` of both signs and zero through every band of the curve (before p0, the
    /// three bands, the joins, past p3), the blend clamped at 1; the ramp below, inside and above
    /// its limits; materials 2, 3, 13 and others; climbing or not, the stance mismatch with the
    /// lean zero and not, the climbing-forward factor on material 13; the back-end queries with
    /// the rider's id and slot words and the argument words carried over from call to call.
    #[test]
    fn rider_ground_state_compute_drag_boundary() {
        HITS.with(|h| h.borrow_mut().clear());
        fakes::boundary_mapped(typed_drag, SEEDS, &drag_setup, fakes::kernel_map, &[]);
        if !full_run() {
            return;
        }
        HITS.with(|h| {
            let h = h.borrow();
            for target in [
                0x0014_dc80u32,
                0x0014_dd58,
                0x0014_94c0,
                0x0014_93d8,
                0x0014_8d80,
            ] {
                assert!(h.iter().any(|k| k.0 == target), "{target:#x} not reached");
            }
        });
    }
}
