//! `ai` (rider AI and physics), native (`docs/plans/single-loop.md`, cluster n7, list
//! `list-n7-ai-ai-9`): the prewind sub-state's directional animation
//! (`RiderPrewindSub_PlayDirectionalAnim`, 0x12ee30) and HUD angle (`RiderPrewindSub_GetHUDAngle`,
//! 0x12f118), the spin sub-state's spin factor, flip progress and spin progress
//! (`RiderSpinSub_GetSpinFactor`, 0x135180, `_GetFlipProgress`, 0x135cb0, `_GetSpinProgress`,
//! 0x135db0) and the wipeout sub-state's input (`RiderWipeoutSub_HandleInput`, 0x12cb68).
//!
//! `RiderSpinSub_GetFlipProgress`/`_GetSpinProgress` also have owned cores,
//! `rider_spin_sub_get_flip_progress_value`/`..._spin_progress_value` (`(done, full)` as values;
//! typed callers such as `ComputerActorRider_UpdateSpinPlan` use them); the adapters keep the
//! guest-pointer body, so two aliasing output pointers behave as before.
//!
//! The riders' named fields go through the typed `Rider` (`read_rider`); the sub-states and the
//! pad stay in guest RAM where the register-level code still reads them, through the named
//! offsets below. Calls into code that is still register-level
//! (`Math_Atan`, the animation controller, the behaviour engine, the audio system, the wipeout
//! phase updates, `Rider_HandleBoostInput`, `Rider_CheckResetPath`) are `gcall`s by address, so the
//! call logs match the old bodies'. The `.lit4` constants are read through `gp` (they are in the
//! image), the float arithmetic goes through `FpuF32` in the old operation order.
//!
//! The float registers the old bodies pass to a callee are set where they were: `f12` of
//! `Math_Atan` (the ratio), of `AnimController_GetLayerAnimId` (what the angle code left in it:
//! the stick's y, or the angle after the quadrant fix), of `AnimController_PlayAnim` (-1.0) and of
//! `SSXAudioSystem_PlayWipeoutImpactSfx` (the slide amount).
//!
//! Not reproduced on purpose: cycle charges, stack frames and the saves of `s0`/`s1`/`f20`..`f23`,
//! the leftover registers of the leaves (`f1`..`f4`, `v0`), the stale argument registers the old
//! bodies leave behind for callees that do not read them, and the quadrant fix of
//! `GetSpinFactor`'s arctangent (it tests `|x| < 0` after `abs.s`: never true). In the same
//! function the literal for `x == 0` with `y < 0` (`gp - 0x737c`) is kept although `0 <= |y|`
//! always holds, so it is never chosen.
//!
//! `RiderWipeoutSub_HandleInput` reads the phase jump table as a Rust array (the table is in the
//! read-only data and never changes).

use crate::abi::arg;
use crate::call::{Unwound, gcall};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::race::read_rider;
use ssx3_game_base::race::rider_handler::{
    SpinControl, read_spin_control, read_wipeout_control, with_wipeout_control,
};
use ssx3_game_base::vbase::vbase;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. ------------------------------------------------

/// `Math_Atan(f12)` (answers in `f0`).
const MATH_ATAN: u32 = 0x0031_c228;
const ANIM_PLAY_ANIM: u32 = 0x0031_28e8;
/// `BELibrary_GetInstance()`, `BELibrary_GetInterface(lib, 3)`,
/// `BECharInt_GetAttrib4Factor(iface, player, character)` (answers a float in `f0`).
const BE_LIBRARY_GET_INSTANCE: u32 = 0x0014_dc80;
const BE_LIBRARY_GET_INTERFACE: u32 = 0x0014_dd58;
const BE_CHAR_INT_GET_ATTRIB4_FACTOR: u32 = 0x0014_95a8;
const RIDER_CHECK_RESET_PATH: u32 = 0x0011_6120;
/// `SSXAudioSystem_GetInstance()`, `PlayWipeoutSlideSfx(audio, rider)` and
/// `PlayWipeoutImpactSfx(audio, rider)` (`f12` = the slide amount).
const AUDIO_GET_INSTANCE: u32 = 0x0028_b180;
const AUDIO_SLIDE_SFX: u32 = 0x0029_e970;
const AUDIO_IMPACT_SFX: u32 = 0x0029_e590;
/// The wipeout phase updates by phase (the jump table at 0x457f80): launch, air, ground,
/// recover, stuck. Each takes the sub-state.
const PHASE_UPDATES: [u32; 5] = [
    0x0012_cd20,
    0x0012_d4e8,
    0x0012_d160,
    0x0012_d848,
    0x0012_d9d8,
];

// --- Guest data. -------------------------------------------------------------------------------

/// The value of `gp` the game runs with (globals are addressed relative to it).
const GP_BASE: u32 = 0x004a_30f0;

/// The sub-states' `_vb$6cRider` words (the virtual base `cRider`; read once per call with
/// `vbase`, typed once the handler adopts them).
///
/// The prewind sub-state's rider (`+0`).
const PREWIND_RIDER: u32 = 0x0;
/// The `.lit4` pool of the directional animation: the quarter turn up and down, the half turn
/// added and taken, and the sector edges (back, three right, three left edges).
const L_DIR_QUARTER_NEG: i32 = -0x775c;
const L_DIR_QUARTER_POS: i32 = -0x7758;
const L_DIR_PI_ADD: i32 = -0x7754;
const L_DIR_PI_SUB: i32 = -0x7750;
const L_DIR_BACK: i32 = -0x774c;
const L_DIR_EDGES_HI: [i32; 3] = [-0x7748, -0x7744, -0x7740];
const L_DIR_EDGES_LO: [i32; 3] = [-0x773c, -0x7738, -0x7734];
/// The row (in bytes) of the animation table (five entries of four bytes per row): stick
/// centred, back, then the sectors in the order the old body tests them.
const ROW_CENTRED: u32 = 0x0;
const ROW_BACK: u32 = 0x14;
const ROWS_HI: [u32; 3] = [0x28, 0x3c, 0x50];
const ROWS_LO: [u32; 3] = [0x64, 0x78, 0x8c];
const ROW_FORWARD: u32 = 0xa0;
/// The animation layer the directional animation plays on.
const ANIM_LAYER: u32 = 2;
/// The blend `PlayAnim` gets in `f12`: -1.0.
const PLAY_BLEND: u32 = 0xbf80_0000;

/// The `.lit4` pool of the HUD angle: the dead zone, the quarter turns (down, up) and the half
/// turns added and taken.
const L_HUD_DEAD_ZONE: i32 = -0x7730;
const L_HUD_QUARTER_NEG: i32 = -0x772c;
const L_HUD_QUARTER_POS: i32 = -0x7728;
const L_HUD_PI_ADD: i32 = -0x7724;
const L_HUD_PI_SUB: i32 = -0x7720;

/// The spin sub-state: the rider (`+0x58`).
const SPIN_RIDER: u32 = 0x58;
/// The `.lit4` pool of the spin factor: 1/7, the atan of x == 0 (down, up), the dead zone 0.3,
/// the range 0.7, pi/4 and 1/0.7.
const L_FACTOR_SCALE: i32 = -0x7380;
const L_FACTOR_ATAN_NEG: i32 = -0x737c;
const L_FACTOR_ATAN_POS: i32 = -0x7378;
const L_FACTOR_DEAD_ZONE: i32 = -0x736c;
const L_FACTOR_RANGE: i32 = -0x7368;
const L_FACTOR_DIAGONAL: i32 = -0x7364;
const L_FACTOR_RANGE_INV: i32 = -0x7360;

/// A progress report of the spin sub-state: its start angle, current angle and rate (read from
/// the spin control), and the `.lit4` entries the report uses (the full turn, the rate slowdown
/// of a boosted rider, the attribute scale).
struct Progress {
    start: fn(&SpinControl) -> f32,
    angle: fn(&SpinControl) -> f32,
    rate: fn(&SpinControl) -> f32,
    full_turn: i32,
    boosted: i32,
    attrib_scale: i32,
}

const FLIP_PROGRESS: Progress = Progress {
    start: |s| s.des_spin,
    angle: |s| s.cur_spin,
    rate: |s| s.max_spin_ang_vel,
    full_turn: -0x7330,
    boosted: -0x732c,
    attrib_scale: -0x7328,
};
const SPIN_PROGRESS: Progress = Progress {
    start: |s| s.des_flip,
    angle: |s| s.cur_flip,
    rate: |s| s.max_flip_ang_vel,
    full_turn: -0x7324,
    boosted: -0x7320,
    attrib_scale: -0x731c,
};

/// The wipeout control's rider (`+0x80`, not a named field; the phase and the slide amount are
/// `rider_state` and `recover_percent`); the pad's slide button.
const WIPE_RIDER: u32 = 0x80;
const SLIDE_BUTTON: u32 = 0x2000;
/// The `.lit4` pool of the wipeout input: the slide decay per tick, zero, the slide rates
/// (default, kind 0, kind 2) and the tick length.
const L_WIPE_DECAY: i32 = -0x77dc;
const L_WIPE_ZERO: i32 = -0x77d8;
const L_WIPE_RATE: i32 = -0x77d4;
const L_WIPE_RATE_KIND0: i32 = -0x77d0;
const L_WIPE_RATE_KIND2: i32 = -0x77cc;
const L_WIPE_TICK: i32 = -0x77c8;

const ZERO: FpuF32 = FpuF32::ZERO;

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

/// A float of the `.lit4` pool at `gp + off`.
fn lit(c: &mut Cpu, off: i32) -> FpuF32 {
    FpuF32(rd32(c, GP_BASE.wrapping_add(off as u32)))
}

// --- RiderPrewindSub_PlayDirectionalAnim. ------------------------------------------------------

/// `void RiderPrewindSub_PlayDirectionalAnim(sub, int (*table)[5])` (0x12ee30): the stick
/// direction picks a row of the animation table (the stick angle `atan2(-y, +-x)`, x mirrored
/// when the rider rides switch; row 0 when the stick is centred, then the back sector and three
/// sectors to each side, the rider's column picks the entry); the animation is played on layer 2
/// with flags 0 and blend -1.0 when it is not the one already playing there.
pub fn rider_prewind_sub_play_directional_anim(c: &mut Cpu, sub: u32, table: u32) -> R<()> {
    let rider = vbase(c, sub + PREWIND_RIDER);
    let (x, y, switch) = read_rider(c, rider, |r| {
        (
            FpuF32::from_f32(r.slewed[15].cur),
            FpuF32::from_f32(r.slewed[16].cur),
            r.is_riding_fakie as u32,
        )
    });
    c.f[12] = y.0;
    // The stick magnitude (max norm).
    let (ax, ay) = (x.abs(), y.abs());
    let mag = if ay.lt(ax) { ax } else { ay };
    let (num, den) = if switch != 0 { (-y, -x) } else { (-y, x) };

    // The angle: `atan2(num, den)` as the game builds it (the zero denominator gives zero or
    // +-pi/2 and leaves `f12` alone).
    let angle = if !den.eq_s(ZERO) {
        c.f[12] = num.div(den).0;
        gcall(c, MATH_ATAN, [0u32; 0])?;
        let mut r = FpuF32(c.f[0]);
        c.f[12] = r.0;
        if den.lt(ZERO) {
            r = if ZERO.lt(num) {
                r + lit(c, L_DIR_PI_ADD)
            } else {
                r - lit(c, L_DIR_PI_SUB)
            };
            c.f[12] = r.0;
        }
        r
    } else if num.eq_s(ZERO) {
        num
    } else if ZERO.le(num) {
        lit(c, L_DIR_QUARTER_POS)
    } else {
        lit(c, L_DIR_QUARTER_NEG)
    };

    // The animation playing on layer 2.
    let ctl = read_rider(c, rider, |r| r.rider_anim);
    let current = ssx3_game_animation::track_blend::call_get_layer_anim_id(c, ctl, ANIM_LAYER)?;

    // The row of the table by the angle's sector.
    let row = if mag.eq_s(ZERO) {
        ROW_CENTRED
    } else if lit(c, L_DIR_BACK).lt(angle.abs()) {
        ROW_BACK
    } else if let Some(i) = (0..3).find(|&i| lit(c, L_DIR_EDGES_HI[i]).lt(angle)) {
        ROWS_HI[i]
    } else if let Some(i) = (0..3).find(|&i| angle.lt(lit(c, L_DIR_EDGES_LO[i]))) {
        ROWS_LO[i]
    } else {
        ROW_FORWARD
    };
    let column = read_rider(c, rider, |r| r.railslide_mode as u32);
    let want = rd32(c, (column << 2).wrapping_add(table).wrapping_add(row));
    if want != current {
        let ctl = read_rider(c, rider, |r| r.rider_anim);
        c.f[12] = PLAY_BLEND;
        gcall(c, ANIM_PLAY_ANIM, [ctl, want, 0])?;
    }
    Ok(())
}

// --- RiderPrewindSub_GetHUDAngle. --------------------------------------------------------------

/// `float RiderPrewindSub_GetHUDAngle(sub, int* centred)` (0x12f118): the stick direction for
/// the prewind HUD. Each stick axis under the dead zone counts as 0; with both 0 `*centred = 1`
/// and 0 is returned. Otherwise `*centred = 0` and the angle is `atan2(y, x)` built from
/// `Math_Atan(y / x)` with the quadrant fix (x == 0: the quarter turn up or down by the sign
/// of y).
pub fn rider_prewind_sub_get_hud_angle(c: &mut Cpu, sub: u32, centred: u32) -> R<FpuF32> {
    let rider = vbase(c, sub + PREWIND_RIDER);
    let dead = lit(c, L_HUD_DEAD_ZONE);
    let (stick_x, stick_y) = read_rider(c, rider, |r| {
        (
            FpuF32::from_f32(r.slewed[15].cur),
            FpuF32::from_f32(r.slewed[16].cur),
        )
    });
    let mut y = stick_y;
    if y.abs().lt(dead) {
        y = ZERO;
    }
    let mut x = stick_x;
    if x.abs().lt(dead) {
        x = ZERO;
    }
    let is_centred = y.eq_s(ZERO) && x.eq_s(ZERO);
    wr32(c, centred, is_centred as u32);
    if is_centred {
        return Ok(ZERO);
    }
    if x.eq_s(ZERO) {
        if y.eq_s(ZERO) {
            return Ok(y);
        }
        return Ok(if ZERO.le(y) {
            lit(c, L_HUD_QUARTER_POS)
        } else {
            lit(c, L_HUD_QUARTER_NEG)
        });
    }
    c.f[12] = y.div(x).0;
    gcall(c, MATH_ATAN, [0u32; 0])?;
    let mut r = FpuF32(c.f[0]);
    if x.lt(ZERO) {
        r = if ZERO.lt(y) {
            r + lit(c, L_HUD_PI_ADD)
        } else {
            r - lit(c, L_HUD_PI_SUB)
        };
    }
    Ok(r)
}

// --- RiderSpinSub_GetSpinFactor. ---------------------------------------------------------------

/// `float RiderSpinSub_GetSpinFactor(sub)` (0x135180): how far the rider's stick is pushed along
/// the diagonal: `clamp(|stick| / 7 - 0.3, 0, 0.7) / 0.7 * (1 - |atan2(|y|, |x|) - pi/4| /
/// (pi/4))`.
pub fn rider_spin_sub_get_spin_factor(c: &mut Cpu, sub: u32) -> R<FpuF32> {
    let scale = lit(c, L_FACTOR_SCALE);
    let rider = vbase(c, sub + SPIN_RIDER);
    let (x, y) = read_rider(c, rider, |r| {
        (FpuF32::from_f32(r.spin_rate), FpuF32::from_f32(r.flip_rate))
    });
    let (ax, ay) = (x.abs(), y.abs());
    let magnitude = (x * x + y * y).sqrt() * scale;

    // `atan2(|y|, |x|)`; `|x| < 0` never holds, so there is no quadrant fix.
    let angle = if ax.eq_s(ZERO) {
        if ay.eq_s(ZERO) {
            ay
        } else if ZERO.le(ay) {
            lit(c, L_FACTOR_ATAN_POS)
        } else {
            lit(c, L_FACTOR_ATAN_NEG)
        }
    } else {
        c.f[12] = ay.div(ax).0;
        gcall(c, MATH_ATAN, [0u32; 0])?;
        let r = FpuF32(c.f[0]);
        c.f[12] = r.0;
        r
    };

    // The dead zone and the range.
    let over = magnitude - lit(c, L_FACTOR_DEAD_ZONE);
    let clamped = if ZERO.le(over) {
        let range = lit(c, L_FACTOR_RANGE);
        over.min(range)
    } else {
        ZERO
    };
    let diagonal = lit(c, L_FACTOR_DIAGONAL);
    let range_inv = lit(c, L_FACTOR_RANGE_INV);
    let off = (angle - diagonal).abs();
    let scaled = clamped * range_inv;
    let tilt = off.div(diagonal);
    Ok(scaled * (FpuF32::ONE - tilt))
}

// --- RiderSpinSub_GetFlipProgress / GetSpinProgress. -------------------------------------------

/// `BECharInt_GetAttrib4Factor` of the rider's character (through the behaviour engine).
fn attrib4(c: &mut Cpu, rider: u32) -> R<FpuF32> {
    let lib = gcall(c, BE_LIBRARY_GET_INSTANCE, [0u32; 0])?;
    let iface = gcall(c, BE_LIBRARY_GET_INTERFACE, [lib, 3])?;
    let (player, character) = read_rider(c, rider, |r| (r.ai_index as u32, r.stats_index as u32));
    gcall(
        c,
        BE_CHAR_INT_GET_ATTRIB4_FACTOR,
        [iface, player, character],
    )?;
    Ok(FpuF32(c.f[0]))
}

/// The progress of the current turn in ticks (`done`: `|angle - start|`, less a full turn when
/// past one, over the rate) and the ticks a full turn takes (`full`: the turn over the rate);
/// both slowed by the boost scale when positive; then both divided by `1 + attribute * scale`
/// of the character's spin attribute. Returned as `(done, full)`.
fn progress(c: &mut Cpu, sub: u32, p: &Progress) -> R<(FpuF32, FpuF32)> {
    let turn = lit(c, p.full_turn);
    let (start, angle, rate) = read_spin_control(c, sub, |s| {
        (
            FpuF32::from_f32((p.start)(s)),
            FpuF32::from_f32((p.angle)(s)),
            FpuF32::from_f32((p.rate)(s)),
        )
    });
    let mut turned = (angle - start).abs();
    if turn.lt(turned) {
        turned = turned - turn;
    }
    let mut done = turned.div(rate);
    let mut full = turn.div(rate);
    let rider = vbase(c, sub + SPIN_RIDER);
    let boost = read_rider(c, rider, |r| FpuF32::from_f32(r.power_up_trick_timer));
    if ZERO.lt(boost) {
        let slow = lit(c, p.boosted);
        full = full * slow;
        done = done * slow;
    }

    // The character's spin attribute.
    let attrib = attrib4(c, rider)?;
    let scale = lit(c, p.attrib_scale);
    let divisor = attrib * scale + FpuF32::ONE;
    let k = FpuF32::ONE.div(divisor);
    full = full * k;
    done = done * k;
    Ok((done, full))
}

/// The register-level shape of [`progress`], for the adapters: the old body, which writes `*done`
/// and `*full` at its original points and reads them back, so two output pointers that alias
/// behave as before. Same arithmetic as [`progress`].
fn progress_to_guest(c: &mut Cpu, sub: u32, done: u32, full: u32, p: &Progress) -> R<()> {
    // The two output words are the caller's: raw writes through them are lent.
    c.lend_at(&[done, full], |c| {
        progress_to_guest_lent(c, sub, done, full, p)
    })
}

fn progress_to_guest_lent(c: &mut Cpu, sub: u32, done: u32, full: u32, p: &Progress) -> R<()> {
    let turn = lit(c, p.full_turn);
    let (start, angle) = read_spin_control(c, sub, |s| {
        (
            FpuF32::from_f32((p.start)(s)),
            FpuF32::from_f32((p.angle)(s)),
        )
    });
    let mut turned = (angle - start).abs();
    if turn.lt(turned) {
        turned = turned - turn;
    }
    let rate = read_spin_control(c, sub, |s| FpuF32::from_f32((p.rate)(s)));
    wr32(c, done, turned.div(rate).0);
    let rate = read_spin_control(c, sub, |s| FpuF32::from_f32((p.rate)(s)));
    let per_turn = turn.div(rate);
    wr32(c, full, per_turn.0);
    let rider = vbase(c, sub + SPIN_RIDER);
    let boost = read_rider(c, rider, |r| FpuF32::from_f32(r.power_up_trick_timer));
    if ZERO.lt(boost) {
        let slow = lit(c, p.boosted);
        wr32(c, full, (per_turn * slow).0);
        let d = rdf(c, done) * slow;
        wr32(c, done, d.0);
    }

    // The character's spin attribute.
    let attrib = attrib4(c, rider)?;
    let scale = lit(c, p.attrib_scale);
    let divisor = attrib * scale + FpuF32::ONE;
    let k = FpuF32::ONE.div(divisor);
    let f = rdf(c, full) * k;
    wr32(c, full, f.0);
    let d = rdf(c, done) * k;
    wr32(c, done, d.0);
    Ok(())
}

/// The owned core of `RiderSpinSub_GetFlipProgress`: `(done, full)` (what the adapter stores at
/// `*done` and `*full` when they do not alias).
pub fn rider_spin_sub_get_flip_progress_value(c: &mut Cpu, sub: u32) -> R<(FpuF32, FpuF32)> {
    progress(c, sub, &FLIP_PROGRESS)
}

/// The owned core of `RiderSpinSub_GetSpinProgress`: `(done, full)`.
pub fn rider_spin_sub_get_spin_progress_value(c: &mut Cpu, sub: u32) -> R<(FpuF32, FpuF32)> {
    progress(c, sub, &SPIN_PROGRESS)
}

/// `void RiderSpinSub_GetFlipProgress(sub, float* done, float* full)` (0x135cb0).
pub fn rider_spin_sub_get_flip_progress(c: &mut Cpu, sub: u32, done: u32, full: u32) -> R<()> {
    progress_to_guest(c, sub, done, full, &FLIP_PROGRESS)
}

/// `void RiderSpinSub_GetSpinProgress(sub, float* done, float* full)` (0x135db0).
pub fn rider_spin_sub_get_spin_progress(c: &mut Cpu, sub: u32, done: u32, full: u32) -> R<()> {
    progress_to_guest(c, sub, done, full, &SPIN_PROGRESS)
}

// --- RiderWipeoutSub_HandleInput. --------------------------------------------------------------

/// `void RiderWipeoutSub_HandleInput(sub, pad)` (0x12cb68): per-tick input of a wiped-out
/// rider. Handles the boost input (none), lets the reset button (pad bit 12) reset the rider onto
/// the path (then nothing else happens), otherwise, unless recovering (phase 3), decays the slide
/// amount toward 0 by a step and, while the slide button is held, pushes it up at the wipeout
/// kind's rate and plays the slide sound (once it reaches 1) or the impact sound; finally runs
/// the current phase's update.
pub fn rider_wipeout_sub_handle_input(c: &mut Cpu, sub: u32, pad: u32) -> R<()> {
    let rider = vbase(c, sub + WIPE_RIDER);
    crate::rider_13::call_rider_handle_boost_input(c, rider, 0, 0)?;
    let word = rd32(c, pad);
    let reset = gcall(
        c,
        RIDER_CHECK_RESET_PATH,
        [rider, ((word as i32) >> 12) as u32 & 1, 0],
    )?;
    if reset != 0 {
        return Ok(());
    }
    if read_wipeout_control(c, sub, |w| w.rider_state) != 3 {
        // The slide amount eases toward 0 by one step.
        let slide = read_wipeout_control(c, sub, |w| FpuF32::from_f32(w.recover_percent));
        let step = lit(c, L_WIPE_DECAY);
        let decayed = if step.lt(slide) {
            slide - step
        } else if slide.lt(lit(c, L_WIPE_ZERO)) {
            slide + step
        } else {
            ZERO
        };
        with_wipeout_control(c, sub, |w| w.recover_percent = decayed.to_f32());
        if rd32(c, pad) & SLIDE_BUTTON != 0 {
            // The slide button pushes it up at the wipeout kind's rate.
            let kind = read_rider(c, rider, |r| r.wipeout_recovery_mode as u32);
            let rate = if kind == 0 {
                lit(c, L_WIPE_RATE_KIND0)
            } else if kind == 2 {
                lit(c, L_WIPE_RATE_KIND2)
            } else {
                lit(c, L_WIPE_RATE)
            };
            let tick = lit(c, L_WIPE_TICK);
            let slide = read_wipeout_control(c, sub, |w| FpuF32::from_f32(w.recover_percent));
            let pushed = slide + rate * tick;
            with_wipeout_control(c, sub, |w| w.recover_percent = pushed.to_f32());
            if FpuF32::ONE.le(pushed) {
                let audio = gcall(c, AUDIO_GET_INSTANCE, [0u32; 0])?;
                gcall(c, AUDIO_SLIDE_SFX, [audio, rider])?;
            } else {
                let audio = gcall(c, AUDIO_GET_INSTANCE, [0u32; 0])?;
                c.f[12] = read_wipeout_control(c, sub, |w| w.recover_percent.to_bits());
                gcall(c, AUDIO_IMPACT_SFX, [audio, rider])?;
            }
        }
    }
    // The current phase's update.
    let phase = read_wipeout_control(c, sub, |w| w.rider_state as u32);
    if let Some(&update) = PHASE_UPDATES.get(phase as usize) {
        // The phase update reads and changes the control through the pointer.
        c.lend_at(&[sub], |c| gcall(c, update, [sub]))?;
    }
    Ok(())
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

/// Finish a function that answers a float in `f0`.
fn done_float(c: &mut Cpu, ra: u64, r: R<FpuF32>) {
    if let Ok(v) = r {
        c.f[0] = v.0;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_rider_prewind_sub_play_directional_anim(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (sub, table) = (arg(c, 0), arg(c, 1));
    let r = rider_prewind_sub_play_directional_anim(c, sub, table);
    done_void(c, ra, r);
}

fn a_rider_prewind_sub_get_hud_angle(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (sub, centred) = (arg(c, 0), arg(c, 1));
    let r = rider_prewind_sub_get_hud_angle(c, sub, centred);
    done_float(c, ra, r);
}

fn a_rider_spin_sub_get_spin_factor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let sub = arg(c, 0);
    let r = rider_spin_sub_get_spin_factor(c, sub);
    done_float(c, ra, r);
}

fn a_rider_spin_sub_get_flip_progress(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (sub, done, full) = (arg(c, 0), arg(c, 1), arg(c, 2));
    let r = rider_spin_sub_get_flip_progress(c, sub, done, full);
    done_void(c, ra, r);
}

fn a_rider_spin_sub_get_spin_progress(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (sub, done, full) = (arg(c, 0), arg(c, 1), arg(c, 2));
    let r = rider_spin_sub_get_spin_progress(c, sub, done, full);
    done_void(c, ra, r);
}

fn a_rider_wipeout_sub_handle_input(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (sub, pad) = (arg(c, 0), arg(c, 1));
    let r = rider_wipeout_sub_handle_input(c, sub, pad);
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
/// RiderPrewindSub_PlayDirectionalAnim called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_prewind_sub_play_directional_anim(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0012ee30;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_prewind_sub_play_directional_anim)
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
        let (sub, table) = (x0, x1);
        let r = rider_prewind_sub_play_directional_anim(c, sub, table);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// RiderPrewindSub_GetHUDAngle called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_prewind_sub_get_hud_angle(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0012f118;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_prewind_sub_get_hud_angle)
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
        let (sub, centred) = (x0, x1);
        let r = rider_prewind_sub_get_hud_angle(c, sub, centred);
        done_float(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// RiderSpinSub_GetSpinFactor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_spin_sub_get_spin_factor(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00135180;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_spin_sub_get_spin_factor)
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
        let ra = c.g[RA][0];
        let sub = x0;
        let r = rider_spin_sub_get_spin_factor(c, sub);
        done_float(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0012_ee30,
        a_rider_prewind_sub_play_directional_anim,
        "RiderPrewindSub_PlayDirectionalAnim",
    ),
    (
        0x0013_5180,
        a_rider_spin_sub_get_spin_factor,
        "RiderSpinSub_GetSpinFactor",
    ),
    (
        0x0012_f118,
        a_rider_prewind_sub_get_hud_angle,
        "RiderPrewindSub_GetHUDAngle",
    ),
    (
        0x0013_5cb0,
        a_rider_spin_sub_get_flip_progress,
        "RiderSpinSub_GetFlipProgress",
    ),
    (
        0x0013_5db0,
        a_rider_spin_sub_get_spin_progress,
        "RiderSpinSub_GetSpinProgress",
    ),
    (
        0x0012_cb68,
        a_rider_wipeout_sub_handle_input,
        "RiderWipeoutSub_HandleInput",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use ssx3_game_base::difftest::Portable as _;

    // Rider offsets the fixtures write raw (the layout the old body reads).
    const R_STICK_X: u32 = 0x2a4;
    const R_STICK_Y: u32 = 0x2b0;
    const R_SWITCH: u32 = 0x320;
    const R_ANIM_COLUMN: u32 = 0x328;
    const R_SPIN_SPEED: u32 = 0x2dc;
    const R_FLIP_SPEED: u32 = 0x2e0;
    const R_BOOST_SCALE: u32 = 0x2ec;
    const R_WIPEOUT_KIND: u32 = 0xb20;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, Rng, adopt_stale, elf_image, fill};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::vbase::VbPtr;

    const SEEDS: u32 = 600;
    /// The gate word of the fakes (the real bodies run when it is off) and its magic.
    const GATE: u32 = DATA + 0x6230;
    const MAGIC: u32 = 0x5e07_0023;
    /// The call counter, the answer of `GetLayerAnimId`, the word the float results are stored
    /// in, the "centred" and the two progress words, and the script of random words the
    /// scripted callees answer from.
    const COUNTER: u32 = DATA + 0x10f00;
    const ANS_ANIM_ID: u32 = DATA + 0x10f20;
    const RESULT: u32 = DATA + 0x10f24;
    const CENTRED: u32 = DATA + 0x10f28;
    const DONE: u32 = DATA + 0x10f30;
    const FULL: u32 = DATA + 0x10f34;
    const SCRIPT: u32 = DATA + 0x10f40;
    /// Fixture data: the sub-state, the rider, the animation table and the pad.
    const SELF: u32 = DATA + 0x11000;
    // The wipeout control's phase and slide amount, written raw by the fixture.
    const WIPE_PHASE: u32 = 0x0;
    const WIPE_SLIDE: u32 = 0x70;
    const RIDER: u32 = DATA + 0x12000;
    const TABLE: u32 = DATA + 0x14000;
    const PAD: u32 = DATA + 0x15000;

    const PI: f32 = std::f32::consts::PI;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    /// Half the seeds: the sub-state's `_vb$6cRider` word at `at` is a live typed word with wrong
    /// bytes behind it (after every raw write), so a raw read of it fails the test.
    fn stale_vbase(c: &mut Cpu, r: &mut Rng, at: u32) {
        if r.next_u32() % 2 == 1 {
            adopt_stale::<VbPtr>(c, at);
        }
    }

    fn pick(r: &mut Rng, of: &[u32]) -> u32 {
        of[r.next_u32() as usize % of.len()]
    }

    /// A float: mostly one of the given values, sometimes an edge case.
    fn fpick(r: &mut Rng, of: &[f32]) -> u32 {
        match r.next_u32() % 10 {
            0 => r.edge_f32(),
            _ => of[r.next_u32() as usize % of.len()].to_bits(),
        }
    }

    // --- Fake callees (gated by `GATE`: the real bodies run when it is off). --------------------

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    /// The next word of the script.
    fn scripted(c: &mut Cpu) -> u32 {
        let n = c.bus.read32(COUNTER);
        c.bus.write32(COUNTER, n + 1);
        c.bus.read32(SCRIPT + 4 * (n % 16))
    }

    /// A normal float from a word (sign and fraction of the word, exponent 0).
    fn normal(w: u32) -> u32 {
        0x3f00_0000 | (w & 0x8000_0000) | (w & 0x007f_ffff)
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident $ans:expr;)*) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c, prev_cell($name));
                    }
                    let f: fn(&mut Cpu) -> u32 = $ans;
                    let v = f(c);
                    answer(c, v)
                }
            )*

            /// Hook the fakes into the override slots (once per process) and open the gate for
            /// this machine.
            fn arm(c: &mut Cpu) {
                $(hook(ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)), $name, prev_cell($name));)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        // The host arctangent of f12 (depends on the ratio the caller passed).
        fake_atan s10 OVERRIDE_0031C228 f_0031c228__generated |c| {
            c.f[0] = f32::from_bits(c.f[12]).patan().to_bits();
            0
        };
        fake_anim_id s10 OVERRIDE_00312AA0 f_00312aa0__generated |c| c.bus.read32(ANS_ANIM_ID);
        fake_play_anim s10 OVERRIDE_003128E8 f_003128e8__generated scripted;
        fake_instance s01 OVERRIDE_0014DC80 f_0014dc80__generated scripted;
        fake_interface s01 OVERRIDE_0014DD58 f_0014dd58__generated scripted;
        // The attribute depends on the player and character ids the caller passed.
        fake_attrib s01 OVERRIDE_001495A8 f_001495a8__generated |c| {
            let w = (c.g[A1][0] as u32).wrapping_mul(0x9e37_79b1)
                ^ (c.g[A2][0] as u32).rotate_left(11)
                ^ scripted(c);
            c.f[0] = normal(w);
            0
        };
        fake_boost_input s00 OVERRIDE_00114130 f_00114130__generated scripted;
        fake_check_reset s00 OVERRIDE_00116120 f_00116120__generated |c| {
            (scripted(c) % 5 == 0) as u32
        };
        fake_audio s07 OVERRIDE_0028B180 f_0028b180__generated scripted;
        fake_slide_sfx s08 OVERRIDE_0029E970 f_0029e970__generated scripted;
        fake_impact_sfx s08 OVERRIDE_0029E590 f_0029e590__generated scripted;
        fake_phase0 s00 OVERRIDE_0012CD20 f_0012cd20__generated scripted;
        fake_phase1 s00 OVERRIDE_0012D4E8 f_0012d4e8__generated scripted;
        fake_phase2 s00 OVERRIDE_0012D160 f_0012d160__generated scripted;
        fake_recover s00 OVERRIDE_0012D848 f_0012d848__generated scripted;
        fake_phase4 s00 OVERRIDE_0012D9D8 f_0012d9d8__generated scripted;
    }

    /// A scrambled machine at `entry`, the image loaded (the `.lit4` pool, the jump table), the
    /// fakes armed with a script of random words, the stack window zeroed (the old body reads
    /// stack words it never wrote), then `fix`.
    fn run(typed: fn(&mut Cpu), entry: u32, seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng)) {
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x5e07_0023 ^ entry as u64, 0);
                c.pc = entry;
                arm(c);
                elf_image(c);
                for off in (0..0x400).step_by(4) {
                    put32(c, crate::difftest::SP - 0x400 + off, 0);
                }
                put32(c, COUNTER, 0);
                put32(c, RESULT, 0);
                for i in 0..16 {
                    let w = r.next_u32();
                    put32(c, SCRIPT + 4 * i, w);
                }
                fix(c, &mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    fn arg_regs(c: &mut Cpu, a: &[u32]) {
        for (i, v) in a.iter().enumerate() {
            c.g[[A0, A1, A2, A3][i]][0] = sx(*v);
        }
    }

    fn typed_spin_factor(c: &mut Cpu) {
        a_rider_spin_sub_get_spin_factor(c);
        let f0 = c.f[0];
        c.bus.write32(RESULT, f0);
    }

    fn typed_hud_angle(c: &mut Cpu) {
        a_rider_prewind_sub_get_hud_angle(c);
        let f0 = c.f[0];
        c.bus.write32(RESULT, f0);
    }

    // --- The stick floats. ---------------------------------------------------------------------

    /// A stick axis of the prewind (the dead zone is 0.1).
    fn stick(r: &mut Rng) -> u32 {
        fpick(
            r,
            &[
                0.0, -0.0, 0.05, -0.09, 0.11, -0.11, 0.5, -0.5, 1.0, -1.0, 0.3, -0.7, 0.9, 1e-40,
            ],
        )
    }

    /// The rider's stick: x and y, with an axis (or both) zero some of the time.
    fn put_stick(c: &mut Cpu, r: &mut Rng) {
        for off in [R_STICK_X, R_STICK_Y] {
            let w = stick(r);
            put32(c, RIDER + off, w);
        }
        match r.next_u32() % 6 {
            0 => put32(c, RIDER + R_STICK_X, 0),
            1 => put32(c, RIDER + R_STICK_Y, 0),
            2 => {
                put32(c, RIDER + R_STICK_X, 0);
                put32(c, RIDER + R_STICK_Y, 0);
            }
            _ => {}
        }
    }

    // --- Directional animation. ----------------------------------------------------------------

    /// The fixture: the sub-state pointing at the rider (stick, switch flag, table column,
    /// controller), the animation table (nine rows of five words), and the animation the layer
    /// plays (an entry of the table or not).
    fn dir_fixture(c: &mut Cpu, r: &mut Rng) {
        fill(c, r, SELF, 4);
        fill(c, r, RIDER, 0x300);
        put32(c, SELF, RIDER);
        put_stick(c, r);
        let switch = pick(r, &[0, 1, 5, 0]);
        put32(c, RIDER + R_SWITCH, switch);
        let column = r.next_u32() % 6;
        put32(c, RIDER + R_ANIM_COLUMN, column);
        fill(c, r, TABLE, 0x48);
        let current = if r.next_u32() % 2 == 0 {
            // The entry of some row of this column.
            let row = r.next_u32() % 9;
            c.bus.read32(TABLE + 0x14 * row + 4 * column)
        } else {
            r.next_u32()
        };
        put32(c, ANS_ANIM_ID, current);
        stale_vbase(c, r, SELF + PREWIND_RIDER);
        arg_regs(c, &[SELF, TABLE]);
    }

    // Branches: both stances; the zero denominator (the stick's x, mirrored for switch) with a
    // zero numerator (centred), and with the numerator of either sign (+-pi/2); the arctangent
    // with the quadrant fix for a negative denominator in both numerator signs; the table rows:
    // centred, back, the three sectors above and the three below, forward; the animation
    // already playing (no play) and not.
    #[test]
    fn rider_prewind_sub_play_directional_anim_boundary() {
        run(
            a_rider_prewind_sub_play_directional_anim,
            0x0012_ee30,
            SEEDS,
            &|c, r| dir_fixture(c, r),
        );
    }

    // --- HUD angle. ----------------------------------------------------------------------------

    fn hud_fixture(c: &mut Cpu, r: &mut Rng) {
        fill(c, r, RIDER, 0x300);
        put32(c, SELF, RIDER);
        put_stick(c, r);
        put32(c, CENTRED, 0xdead_beef);
        stale_vbase(c, r, SELF + PREWIND_RIDER);
        arg_regs(c, &[SELF, CENTRED]);
    }

    // Branches: the dead zone zeroing each axis (above, below, exactly zero, a denormal); both
    // axes zero (centred, answers 0); x zero with y of either sign (+-pi/2); the arctangent
    // with the quadrant fix for x < 0 in both y signs and none for x > 0. The float result is
    // compared through RAM.
    #[test]
    fn rider_prewind_sub_get_hud_angle_boundary() {
        run(typed_hud_angle, 0x0012_f118, SEEDS, &|c, r| {
            hud_fixture(c, r)
        });
    }

    // --- Spin factor. --------------------------------------------------------------------------

    fn factor_fixture(c: &mut Cpu, r: &mut Rng) {
        fill(c, r, SELF, 0x18);
        fill(c, r, RIDER, 0x300);
        put32(c, SELF + SPIN_RIDER, RIDER);
        let pool = [
            0.0, -0.0, 1.0, -1.0, 3.0, -3.0, 5.0, -5.0, 7.0, -7.0, 10.0, -0.5, 0.5, 0.1, 2.1, -9.9,
            1e-40,
        ];
        let x = fpick(r, &pool);
        let y = fpick(r, &pool);
        put32(c, RIDER + R_SPIN_SPEED, x);
        put32(c, RIDER + R_FLIP_SPEED, y);
        match r.next_u32() % 8 {
            0 => put32(c, RIDER + R_SPIN_SPEED, 0),
            1 => {
                put32(c, RIDER + R_SPIN_SPEED, 0);
                put32(c, RIDER + R_FLIP_SPEED, 0);
            }
            _ => {}
        }
        stale_vbase(c, r, SELF + SPIN_RIDER);
        arg_regs(c, &[SELF]);
    }

    // Branches: x zero with y zero and nonzero (the up literal; the down literal needs
    // `0 <= |y|` false, which cannot happen: unreached); the arctangent of |y| / |x|; the
    // magnitude below the dead zone (0), inside the range, and over it (the minimum with the
    // range); the float result is compared through RAM.
    #[test]
    fn rider_spin_sub_get_spin_factor_boundary() {
        run(typed_spin_factor, 0x0013_5180, SEEDS, &|c, r| {
            factor_fixture(c, r)
        });
    }

    // --- Flip and spin progress. ---------------------------------------------------------------

    fn progress_fixture(c: &mut Cpu, r: &mut Rng) {
        fill(c, r, SELF, 0x18);
        fill(c, r, RIDER, 0x300);
        put32(c, SELF + SPIN_RIDER, RIDER);
        let angles = [
            0.0,
            1.0,
            -1.0,
            3.0,
            6.5,
            -6.5,
            7.0,
            0.5,
            4.0,
            PI,
            -PI,
            2.0 * PI,
            -4.0,
        ];
        let rates = [0.0, 0.5, 1.0, 2.0, -1.0, 30.0, 1e-40];
        for off in [0x10, 0x14, 0x18, 0x1c] {
            let w = fpick(r, &angles);
            put32(c, SELF + off, w);
        }
        for off in [0x38, 0x3c] {
            let w = fpick(r, &rates);
            put32(c, SELF + off, w);
        }
        let boost = fpick(r, &[0.0, -0.0, 1.0, -1.0, 0.5, 1e-40]);
        put32(c, RIDER + R_BOOST_SCALE, boost);
        put32(c, DONE, 0x1234_5678);
        put32(c, FULL, 0x8765_4321);
        // Sometimes both results go to the same word.
        let full = if r.next_u32() % 8 == 0 { DONE } else { FULL };
        stale_vbase(c, r, SELF + SPIN_RIDER);
        arg_regs(c, &[SELF, DONE, full]);
    }

    // Branches: the turn over a full turn (taken off) and under; the boost scale positive (both
    // results slowed) and not (zero, negative, denormal); division by a zero rate; the attribute
    // divisor; both results to one word.
    #[test]
    fn rider_spin_sub_get_flip_progress_boundary() {
        run(
            a_rider_spin_sub_get_flip_progress,
            0x0013_5cb0,
            SEEDS,
            &|c, r| progress_fixture(c, r),
        );
    }

    // Branches: as the flip progress (other offsets and literals).
    #[test]
    fn rider_spin_sub_get_spin_progress_boundary() {
        run(
            a_rider_spin_sub_get_spin_progress,
            0x0013_5db0,
            SEEDS,
            &|c, r| progress_fixture(c, r),
        );
    }

    // The owned cores: "core, then store `done` and `full`" must leave what the old body left
    // when the two output pointers differ (the same fixture without the aliasing seeds).
    fn distinct_outputs(c: &mut Cpu, r: &mut Rng) {
        progress_fixture(c, r);
        arg_regs(c, &[SELF, DONE, FULL]);
    }

    fn store_pair(c: &mut Cpu, pair: R<(FpuF32, FpuF32)>) {
        if let Ok((d, f)) = pair {
            wr32(c, DONE, d.0);
            wr32(c, FULL, f.0);
            c.pc = crate::difftest::RA;
        }
    }

    fn a_flip_value(c: &mut Cpu) {
        let r = rider_spin_sub_get_flip_progress_value(c, arg(c, 0));
        store_pair(c, r);
    }

    fn a_spin_value(c: &mut Cpu) {
        let r = rider_spin_sub_get_spin_progress_value(c, arg(c, 0));
        store_pair(c, r);
    }

    // Branches: as the flip and spin progress adapters, without the aliasing outputs.
    #[test]
    fn rider_spin_sub_get_flip_progress_value_boundary() {
        run(a_flip_value, 0x0013_5cb0, SEEDS, &|c, r| {
            distinct_outputs(c, r)
        });
    }

    #[test]
    fn rider_spin_sub_get_spin_progress_value_boundary() {
        run(a_spin_value, 0x0013_5db0, SEEDS, &|c, r| {
            distinct_outputs(c, r)
        });
    }

    // --- Wipeout input. ------------------------------------------------------------------------

    fn wipe_fixture(c: &mut Cpu, r: &mut Rng) {
        fill(c, r, SELF, 0x40);
        fill(c, r, RIDER, 0x300);
        put32(c, SELF + WIPE_RIDER, RIDER);
        let phase = pick(r, &[0, 1, 2, 3, 4, 3, 5, 7, 0xffff_ffff, 1, 2]);
        put32(c, SELF + WIPE_PHASE, phase);
        let slide = fpick(
            r,
            &[
                0.0, 0.003, -0.003, 0.5, 0.9, 1.0, -0.2, 0.75, 0.8, 0.01, -0.01,
            ],
        );
        put32(c, SELF + WIPE_SLIDE, slide);
        let kind = pick(r, &[0, 2, 1, 5, 0, 2]);
        put32(c, RIDER + R_WIPEOUT_KIND, kind);
        // The pad word: the reset button (bit 12) and the slide button (bit 13) at random.
        let mut word = r.next_u32();
        if r.next_u32() % 3 != 0 {
            word &= !0x1000;
        }
        if r.next_u32() % 3 == 0 {
            word &= !SLIDE_BUTTON;
        } else {
            word |= SLIDE_BUTTON;
        }
        put32(c, PAD, word);
        stale_vbase(c, r, SELF + WIPE_RIDER);
        arg_regs(c, &[SELF, PAD]);
    }

    // Branches: the reset path taking over (the callee answers 1 for one call in five); phase 3
    // (no slide handling); the decay down, up, and to zero; the slide button held or not; the
    // rate by kind 0, 2 and other; the slide reaching 1 (slide sound) and not (impact sound
    // with f12); every phase's update (0..4) and a phase out of range (none).
    #[test]
    fn rider_wipeout_sub_handle_input_boundary() {
        run(
            a_rider_wipeout_sub_handle_input,
            0x0012_cb68,
            SEEDS,
            &|c, r| wipe_fixture(c, r),
        );
    }
}
