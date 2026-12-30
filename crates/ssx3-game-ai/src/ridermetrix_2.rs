//! `src/ai/ridermetrix.cpp`, native (cluster n7, list `list-n7-ai-ridermetrix-2`): the trick HUD,
//! `RiderMetrix_UpdateTrickHUD` (0x117fe0).
//!
//! The function runs once per tick (called from `RiderMetrix_Update`) and moves the numbers the
//! HUD shows (`cHUDFX` slots, 0x9c bytes each, reached through `m->HUDfx` at `+0x1b0`) toward
//! their targets by at most one step: the points of the pending trick (message 1), the boost
//! meter (message 0xb), the trick-direction banner (messages 0xc..0x17, with the board's heading
//! and pitch), the boost bars (5, 6, 8, 9, 10), the totals (7), the combo (3), the bonus (2),
//! the money (0x19) and the last bar (4). Every message goes through a guest function by
//! address (`RiderMetrix_ShowHUDNumber`, `cHUDFX_ShowNumberDelayed`, `RiderMetrix_RemoveHUDMessage`,
//! `RiderMetrix_ShowHUDText`, the audio system, the board's methods): the call log of the old
//! body is kept call for call.
//!
//! Floats: all arithmetic goes through [`FpuF32`] in the old operation order (it reaches RAM, a
//! branch or a call argument). The `.lit4` constants are loaded from `gp - off` at the point the
//! old body loaded them (`L_*` below). The step entries (`1/30` banner tracking, `1/150` bar,
//! the band `1 +- step`, the `6` degree phase and the `1/1200` per-tick history gain) follow
//! the game rate exactly as the old body did: the loaded value at 60 Hz, the converted value
//! otherwise ([`step30`], [`step150`], [`band`], [`rate_step_60`]).
//!
//! What the old body left in registers and the oracle compares: `f12` (and `f13`) at every call.
//! `f12` is therefore written (`set_f12`) at exactly the points the old body wrote it, so a
//! callee that takes no float argument sees what it saw before (`-1.0` after a `ShowHUDNumber`,
//! the last bar value after a bar, ...). (The kind-4 `ShowHUDText` call's `a3 = 4` is the delay
//! slot of its `jal` at 0x118830; the old Rust port had lost it.)
//! Argument registers the old body left stale
//! for callees that take fewer arguments are not passed.
//!
//! The two out-words the board methods fill (`noHeading`, `noPitch`) are lent guest memory
//! (`scratch::lend`, zeroed first as the old body did), read into Rust right after each call.
//! Not reproduced on purpose: the stack frame and callee-saved register saves, cycle charges,
//! the FPU scratch registers and the condition bit.
//! Kernel services: none.

/// `int RiderMetrix_GetScoreTier(m, points)`.
const GET_SCORE_TIER: u32 = 0x0011_9310;
use crate::abi::arg;
use crate::call::{Unwound, gcall, gvcall};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::race::rider_handler::{SPIN_CONTROL, WIPEOUT_CONTROL, read_wipeout_control};
use ssx3_game_base::race::{HudFx, read_hud_fx, read_metrix, read_rider, with_hud_fx, with_metrix};
use ssx3_game_base::scratch::lend;
use ssx3_game_base::tick;

type R<T> = Result<T, Unwound>;

const NO_ARGS: [u32; 0] = [];

/// The value of `gp` the game runs with: `.lit4` constants are at `gp - off`.
const GP_BASE: u32 = 0x004a_30f0;

// --- The rider fields. --------------------------------------------------------------------------

/// `+0x6c0`: the board object (its vtable pointer is its first word).
const R_BOARD: u32 = 0x6c0;

/// The boost meter (`uber_timer`), level (`uber_level`), strength (`boost_power_bar`) and mode.
fn boost_meter(c: &mut Cpu, rider: u32) -> FpuF32 {
    read_rider(c, rider, |x| FpuF32::from_f32(x.uber_timer))
}

fn boost_level(c: &mut Cpu, rider: u32) -> u32 {
    read_rider(c, rider, |x| x.uber_level as u32)
}

fn boost_strength(c: &mut Cpu, rider: u32) -> FpuF32 {
    read_rider(c, rider, |x| FpuF32::from_f32(x.boost_power_bar))
}

fn boost_mode(c: &mut Cpu, rider: u32) -> u32 {
    read_rider(c, rider, |x| x.boost_mode as u32)
}

fn rider_owner(c: &mut Cpu, rider: u32) -> u32 {
    read_rider(c, rider, |x| x.rider_handler)
}

// --- The HUD slots (`cHUDFX`, 0x9c bytes). -------------------------------------------------------

const SLOT_SIZE: u32 = 0x9c;
/// `ID == 0x34` marks a free slot.
const SLOT_FREE: u32 = HudFx::NULL as u32;

// --- `.lit4` offsets (`gp - off`). ---------------------------------------------------------------

/// `6` degrees in radians (the banner's phase per frame).
const L_SIX_DEGREES: u32 = 0x7ae0;
/// `1 / 2pi` (the heading in turns) and `0.03` (the wobble's share).
const L_INV_TWO_PI: u32 = 0x7adc;
const L_WOBBLE: u32 = 0x7ad8;
/// The banner's three `1/30` steps (above, below, between).
const L_BANNER_STEP_UP: u32 = 0x7ad4;
const L_BANNER_STEP_DOWN: u32 = 0x7ad0;
const L_BANNER_STEP_MID: u32 = 0x7acc;
/// Pitch thresholds: `7pi/8`, `5pi/8`, `3pi/8`, `pi/8` and the negatives, for the arrow ids.
const L_P_7PI8: u32 = 0x7ac8;
const L_P_5PI8: u32 = 0x7ac4;
const L_P_3PI8: u32 = 0x7ac0;
const L_P_PI8: u32 = 0x7abc;
const L_N_5PI8: u32 = 0x7ab8;
const L_N_3PI8: u32 = 0x7ab4;
const L_N_PI8: u32 = 0x7ab0;
/// `1 / 2pi`, `2pi` and the grade's thresholds.
const L_INV_TWO_PI_2: u32 = 0x7aac;
const L_TWO_PI: u32 = 0x7aa8;
const L_G_7PI8: u32 = 0x7aa4;
const L_G_PI8: u32 = 0x7aa0;
const L_G_3PI8: u32 = 0x7a9c;
const L_G_5PI8: u32 = 0x7a98;
const L_D_3PI8: u32 = 0x7a94;
const L_D_PI2_A: u32 = 0x7a90;
const L_D_PI2_B: u32 = 0x7a8c;
const L_D_BLEND_B: u32 = 0x7a88;
const L_D_BLEND_A: u32 = 0x7a84;
const L_D_PI8: u32 = 0x7a80;
const L_H_PI4: u32 = 0x7a7c;
const L_H_3PI4: u32 = 0x7a78;
/// `1/1200`: the style power per grade point and tick.
const L_GRADE_GAIN: u32 = 0x7a74;
/// The bars' steps and factors.
const L_BAR5_STEP: u32 = 0x7a70;
const L_BAR6_STEP: u32 = 0x7a6c;
const L_NINTH_8: u32 = 0x7a68;
const L_BAR8_STEP: u32 = 0x7a64;
const L_NINTH_10: u32 = 0x7a60;
const L_BAR10_STEP: u32 = 0x7a5c;
const L_METER_SHARE: u32 = 0x7a58;
const L_BAR9_STEP: u32 = 0x7a54;
/// The combo (slot 3): band above, step, band below, clock factor.
const L_S3_HI: u32 = 0x7a50;
const L_S3_STEP: u32 = 0x7a4c;
const L_S3_LO: u32 = 0x7a48;
const L_S3_CLOCK: u32 = 0x7a44;
/// The bonus (slot 2).
const L_S2_HI: u32 = 0x7a40;
const L_S2_STEP: u32 = 0x7a3c;
const L_S2_LO: u32 = 0x7a38;
/// The last bar (slot 4).
const L_S4_HI: u32 = 0x7a34;
const L_S4_STEP: u32 = 0x7a30;
const L_S4_LO: u32 = 0x7a2c;

// --- Guest functions called by address. ---------------------------------------------------------

/// `RiderMetrix_ShowHUDNumber(m, id, int a2, int a3)` with the value in `f12`.
const SHOW_HUD_NUMBER: u32 = 0x0011_7b88;
/// `AI_GetFrameCounter()`.
const GET_FRAME_COUNTER: u32 = 0x0012_98c8;
/// `Math_Cos(f12)` (the banner's wobble; `f0`).
const MATH_WOBBLE: u32 = 0x0031_c040;
/// `SSXAudioSystem_GetInstance()` and the audio calls `(audio, rider)` / `(audio, rider, points)`.
const AUDIO_GET_INSTANCE: u32 = 0x0028_b180;
const AUDIO_TRICK_POINTS_TICK: u32 = 0x0029_a7d8;
const AUDIO_START_TRICK_METER: u32 = 0x0029_b0e0;
const AUDIO_STOP_TRICK_METER: u32 = 0x0029_b3c0;
const AUDIO_BOOST_METER_MESSAGE: u32 = 0x0029_9638;
const AUDIO_METER_FULL: u32 = 0x0029_97b8;
/// `BELibrary_GetInstance()`, `BELibrary_GetInterface(be, kind)`, `BEEconInt_GetRiderMoney(itf,
/// rider_money)`.
const BE_GET_INSTANCE: u32 = 0x0014_dc80;
const BE_GET_INTERFACE: u32 = 0x0014_dd58;
const BE_GET_MONEY: u32 = 0x0015_0960;

/// The banner texts (the `.rodata` strings at 0x457820, 0x457830, ...).
const TEXT_KIND_1: u32 = 0x0045_7820;
const TEXT_KIND_2: u32 = 0x0045_7830;
const TEXT_KIND_3: u32 = 0x0045_7840;
const TEXT_KIND_4: u32 = 0x0045_7850;
const TEXT_KIND_5: u32 = 0x0045_7860;

// --- Float constants. ---------------------------------------------------------------------------

const NEG_ONE: FpuF32 = FpuF32(0xbf80_0000);
const HALF: FpuF32 = FpuF32(0x3f00_0000);
const NEG_HALF: FpuF32 = FpuF32(0xbf00_0000);
const TWO: FpuF32 = FpuF32(0x4000_0000);
const THREE: FpuF32 = FpuF32(0x4040_0000);
const FIVE: FpuF32 = FpuF32(0x40a0_0000);

// --- Helpers. -----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

fn rdf(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(rd32(c, a))
}

/// A `.lit4` constant at `gp - off`.
fn lit(c: &mut Cpu, off: u32) -> FpuF32 {
    rdf(c, GP_BASE.wrapping_sub(off))
}

/// `f12` as the old body left it (the oracle compares it at every call).
fn set_f12(c: &mut Cpu, v: FpuF32) {
    c.f[12] = v.0;
}

/// An amount per 60 Hz tick as the amount per tick at the game's rate (`x * 60 / rate`); the
/// value itself at 60.
fn rate_step_60(c: &mut Cpu, x: FpuF32) -> FpuF32 {
    let hz = tick::rate(c);
    if hz == 60 {
        x
    } else {
        x * FpuF32::from_f32(60.0f32 / hz as f32)
    }
}

/// The banner's tracking step: the loaded `1/30` entry at 60 Hz, a `1/30` per 60 Hz tick
/// converted for the rate otherwise.
fn step30(c: &mut Cpu, off: u32) -> FpuF32 {
    let x = lit(c, off);
    if tick::rate(c) == 60 {
        x
    } else {
        rate_step_60(c, FpuF32::from_f32(1.0f32 / 30.0))
    }
}

/// The boost-level bar's slew step: the loaded entry at 60 Hz, `1/150` per 60 Hz tick converted
/// for the rate otherwise.
fn step150(c: &mut Cpu) -> FpuF32 {
    let x = lit(c, L_BAR8_STEP);
    if tick::rate(c) == 60 {
        x
    } else {
        rate_step_60(c, FpuF32(0x3bda_740f))
    }
}

/// The band `1 + step` (`above`) or `1 - step` around a bar's 1.0 target: the loaded entry at
/// 60 Hz, one tick wide at another rate.
fn band(c: &mut Cpu, off: u32, step: FpuF32, above: bool) -> FpuF32 {
    let x = lit(c, off);
    if tick::rate(c) == 60 {
        x
    } else if above {
        FpuF32::ONE + step
    } else {
        FpuF32::ONE - step
    }
}

/// `goal` limited to one `step` from `cur`: `cur - step` when `goal + step < cur`, `cur + step`
/// when `cur < goal - step`, else `goal`.
fn approach(goal: FpuF32, cur: FpuF32, step: FpuF32) -> FpuF32 {
    if (goal + step).lt(cur) {
        cur - step
    } else if cur.lt(goal - step) {
        cur + step
    } else {
        goal
    }
}

/// The 1.0 target inside the band `[lo, hi]`: `cur - step` above it, `cur + step` below it, else
/// 1.0 (the combo, bonus and last-bar numbers).
fn approach_band(cur: FpuF32, hi: FpuF32, lo: FpuF32, step: FpuF32) -> FpuF32 {
    if hi.lt(cur) {
        cur - step
    } else if cur.lt(lo) {
        cur + step
    } else {
        FpuF32::ONE
    }
}

/// `approach` on integers (the combo's shown points).
fn approach_i(target: i32, cur: i32, step: i32) -> i32 {
    if target.wrapping_add(step) < cur {
        cur.wrapping_sub(step)
    } else if cur < target.wrapping_sub(step) {
        cur.wrapping_add(step)
    } else {
        target
    }
}

/// The address of slot `i` in the bank at `slots`.
fn slot_ptr(slots: u32, i: u32) -> u32 {
    slots.wrapping_add(i.wrapping_mul(SLOT_SIZE))
}

fn slot_free(c: &mut Cpu, slot: u32) -> bool {
    read_hud_fx(c, slot, |f| f.id) == HudFx::NULL
}

/// The slot's current fraction: `CurDecay / MaxDecay`.
fn slot_fraction(c: &mut Cpu, slot: u32) -> FpuF32 {
    let (max, cur) = read_hud_fx(c, slot, |f| (f.max_decay, f.cur_decay));
    FpuF32::from_f32(cur).div(FpuF32::from_f32(max))
}

fn bank(c: &mut Cpu, m: u32) -> u32 {
    read_metrix(c, m, |x| x.hu_dfx)
}

fn rider_of(c: &mut Cpu, m: u32) -> u32 {
    read_metrix(c, m, |x| x.rider)
}

fn remove(c: &mut Cpu, m: u32, id: u32) -> R<()> {
    crate::race_state::call_rider_metrix_remove_hud_message(c, m, id)?;
    Ok(())
}

/// `cHUDFX_ShowNumberDelayed(slot, id, a2, a3)` with `f12` set by the caller.
/// `ShowNumberDelayed(slot, id, a2, a3)` with `f` in `f12` (its callers have just put it there).
fn show_delayed(c: &mut Cpu, slot: u32, id: u32, a2: u32, a3: u32, f: FpuF32) -> R<()> {
    ssx3_game_visualfx::hud_messages::call_show_number_delayed(c, slot, id, a2, a3, f.0)?;
    Ok(())
}

fn sub_state(c: &mut Cpu, m: u32) -> R<u32> {
    let rider = rider_of(c, m);
    crate::rider_accessors::call_get_sub_state(c, rider)
}

fn audio_with_rider(c: &mut Cpu, m: u32, f: u32) -> R<()> {
    let audio = gcall(c, AUDIO_GET_INSTANCE, NO_ARGS)?;
    let rider = rider_of(c, m);
    gcall(c, f, [audio, rider])?;
    Ok(())
}

/// Return from a void function that made calls: they clobbered `ra`; a callee that unwound
/// (`pc` elsewhere) is left as it is.
fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

// --- The trick messages. -----------------------------------------------------------------------

/// The grade's two messages gone (`0xf`, `0xe`).
fn clear_grade(c: &mut Cpu, m: u32) -> R<()> {
    remove(c, m, 0xf)?;
    remove(c, m, 0xe)
}

/// The arrow ids for the pitch (`pitch` and `|pitch|`): the main one and the four neighbours
/// (0x34 for none), from the old compare chain.
fn arrow_ids(c: &mut Cpu, pitch: FpuF32, abs_pitch: FpuF32) -> (u32, [u32; 4]) {
    const NONE: u32 = SLOT_FREE;
    let t = lit(c, L_P_7PI8);
    if t.lt(abs_pitch) {
        return (0x10, [NONE; 4]);
    }
    let t = lit(c, L_P_5PI8);
    if t.lt(pitch) {
        return (0x17, [0x15, 0x16, 0x11, 0x10]);
    }
    let t = lit(c, L_P_3PI8);
    if t.lt(pitch) {
        return (0x16, [NONE; 4]);
    }
    let t = lit(c, L_P_PI8);
    if t.lt(pitch) {
        return (0x15, [0x17, 0x16, 0x13, 0x14]);
    }
    let t = lit(c, L_N_5PI8);
    if pitch.lt(t) {
        return (0x11, [0x13, 0x12, 0x17, 0x10]);
    }
    let t = lit(c, L_N_3PI8);
    if pitch.lt(t) {
        return (0x12, [NONE; 4]);
    }
    let t = lit(c, L_N_PI8);
    if pitch.lt(t) {
        return (0x13, [0x11, 0x12, 0x15, 0x14]);
    }
    (0x14, [NONE; 4])
}

/// The trick-direction banner: message 0xd follows the heading (the HUD angle in turns plus a
/// wobble), one step per tick toward it, with the wrap-around at 0 and 1.
fn banner(c: &mut Cpu, m: u32, heading: FpuF32) -> R<()> {
    let frame = gcall(c, GET_FRAME_COUNTER, NO_ARGS)?;
    let six = lit(c, L_SIX_DEGREES);
    let phase = rate_step_60(c, six);
    let t = FpuF32::from_i32(frame as i32) * phase;
    set_f12(c, t);
    gcall(c, MATH_WOBBLE, NO_ARGS)?;
    let wobble = FpuF32(c.f[0]);
    let k_turns = lit(c, L_INV_TWO_PI);
    let k_wobble = lit(c, L_WOBBLE);
    let mut v = heading * k_turns + wobble * k_wobble;
    if v.lt(FpuF32::ZERO) {
        v = v + FpuF32::ONE;
    }
    let slots = bank(c, m);
    let s13 = slot_ptr(slots, 13);
    if !slot_free(c, s13) {
        let cur = slot_fraction(c, s13);
        let d = cur - v;
        if HALF.lt(d) {
            let step = step30(c, L_BANNER_STEP_UP);
            v = approach(v, cur - FpuF32::ONE, step);
            if v.lt(FpuF32::ZERO) {
                v = v + FpuF32::ONE;
            }
        } else if d.lt(NEG_HALF) {
            let step = step30(c, L_BANNER_STEP_DOWN);
            v = approach(v, cur + FpuF32::ONE, step);
            if FpuF32::ONE.lt(v) {
                v = v - FpuF32::ONE;
            }
        } else {
            let step = step30(c, L_BANNER_STEP_MID);
            v = approach(v, cur, step);
        }
    }
    set_f12(c, v);
    let slots = bank(c, m);
    show_delayed(c, slot_ptr(slots, 13), 0xd, 0, 0, v)
}

/// The grade of the trick (`kind` 0 for none) from the heading, the pitch and the two blends,
/// with the banner text that goes with it (the `ShowHUDText` call is made here).
fn grade_of(
    c: &mut Cpu,
    m: u32,
    heading: FpuF32,
    pitch: FpuF32,
    abs_pitch: FpuF32,
    blend_a: FpuF32,
    blend_b: FpuF32,
) -> R<(u32, FpuF32)> {
    // `diff = pitch - heading`, wrapped into [-pi, pi]: `diff - floor(diff / 2pi + 0.5) * 2pi`.
    let diff = pitch - heading;
    let k = lit(c, L_INV_TWO_PI_2);
    let q = diff * k + HALF;
    let qi = FpuF32::from_i32(q.to_i32());
    let qi = if q.lt(qi) { qi - FpuF32::ONE } else { qi };
    let two_pi = lit(c, L_TWO_PI);
    let diff = diff - qi * two_pi;
    let abs_diff = diff.abs();
    let t7 = lit(c, L_G_7PI8);
    if t7.lt(abs_diff) {
        set_f12(c, NEG_ONE);
        crate::ridermetrix_5::call_show_hud_text(c, m, 0xe, TEXT_KIND_1, 1, NEG_ONE.0)?;
        let pi8 = lit(c, L_G_PI8);
        if t7.lt(abs_pitch) || abs_pitch.lt(pi8) {
            return Ok((1, FpuF32::ONE));
        }
        let t3 = lit(c, L_G_3PI8);
        if !t3.lt(abs_pitch) {
            return Ok((1, TWO));
        }
        let t5 = lit(c, L_G_5PI8);
        return Ok((1, if abs_pitch.lt(t5) { FIVE } else { TWO }));
    }
    let t = lit(c, L_D_3PI8);
    if t.lt(abs_diff) {
        let m_dp = diff * pitch;
        let pi2_a = lit(c, L_D_PI2_A);
        let pi2_b = lit(c, L_D_PI2_B);
        let turned = (FpuF32::ZERO.lt(m_dp) && pi2_a.lt(abs_pitch))
            || (m_dp.lt(FpuF32::ZERO) && abs_pitch.lt(pi2_b));
        if turned {
            let t = lit(c, L_D_BLEND_B);
            if t.lt(blend_b) {
                set_f12(c, NEG_ONE);
                crate::ridermetrix_5::call_show_hud_text(c, m, 0xe, TEXT_KIND_2, 2, NEG_ONE.0)?;
                return Ok((2, THREE));
            }
            return Ok((0, FpuF32::ZERO));
        }
        let t = lit(c, L_D_BLEND_A);
        if t.lt(blend_a) {
            set_f12(c, NEG_ONE);
            crate::ridermetrix_5::call_show_hud_text(c, m, 0xe, TEXT_KIND_3, 3, NEG_ONE.0)?;
            return Ok((3, TWO));
        }
        return Ok((0, FpuF32::ZERO));
    }
    let t = lit(c, L_D_PI8);
    if t.lt(abs_diff) {
        let ah = heading.abs();
        let pi4 = lit(c, L_H_PI4);
        let three_pi4 = lit(c, L_H_3PI4);
        if ah.lt(pi4) || three_pi4.lt(ah) {
            set_f12(c, NEG_ONE);
            crate::ridermetrix_5::call_show_hud_text(c, m, 0xe, TEXT_KIND_4, 4, NEG_ONE.0)?;
            return Ok((4, FpuF32::ONE));
        }
        set_f12(c, NEG_ONE);
        crate::ridermetrix_5::call_show_hud_text(c, m, 0xe, TEXT_KIND_5, 5, NEG_ONE.0)?;
        return Ok((5, TWO));
    }
    Ok((0, FpuF32::ZERO))
}

/// The messages `0x10..=0x17`, the banner (`0xc`, `0xd`), the arrows, the grade (`0xe`, `0xf`)
/// and the style power.
fn trick_messages(c: &mut Cpu, m: u32) -> R<()> {
    for id in 0x10..=0x17 {
        remove(c, m, id)?;
    }
    // Sub-state 2 (prewind) or 5 (spin): the messages are live, otherwise cleared.
    let mut st = sub_state(c, m)?;
    if st != 2 {
        st = sub_state(c, m)?;
        if st != 5 {
            remove(c, m, 0xc)?;
            remove(c, m, 0xd)?;
            return clear_grade(c, m);
        }
    }
    // `noHeading`: the out-word the angle method fills, zero unless it sets it.
    let no_heading = lend(c, 0x10, |c, out| {
        wr32(c, out, 0);
        let st = sub_state(c, m)?;
        let rider = rider_of(c, m);
        let owner = rider_owner(c, rider);
        if st == 2 {
            c.peek_at(&[owner + 0x1f0], |c| {
                crate::ai_9::call_rider_prewind_sub_get_hud_angle(c, owner + 0x1f0, out)
            })?;
        } else {
            c.peek_at(&[owner + SPIN_CONTROL], |c| {
                crate::rider_transitions::call_rider_spin_sub_get_hud_angle(
                    c,
                    owner + SPIN_CONTROL,
                    out,
                )
            })?;
        }
        Ok::<_, Unwound>(rd32(c, out) != 0)
    })?;
    let heading = FpuF32(c.f[0]);
    if no_heading {
        remove(c, m, 0xd)?;
    } else {
        banner(c, m, heading)?;
    }
    // Sub-state 2: message 0xc follows the angle; sub-state 5: the pitch drives the rest.
    let st = sub_state(c, m)?;
    if st == 2 {
        if no_heading {
            remove(c, m, 0xc)?;
        } else {
            set_f12(c, NEG_ONE);
            gcall(c, SHOW_HUD_NUMBER, [m, 0xc, 0, 0])?;
        }
        return Ok(());
    }
    // `noPitch`, the same way.
    let no_pitch = lend(c, 0x10, |c, out| {
        wr32(c, out, 0);
        let rider = rider_of(c, m);
        let owner = rider_owner(c, rider);
        c.peek_at(&[owner + SPIN_CONTROL], |c| {
            crate::ai_4::call_rider_spin_sub_get_hud_dir_angle(c, owner + SPIN_CONTROL, out)
        })?;
        Ok::<_, Unwound>(rd32(c, out) != 0)
    })?;
    let pitch = FpuF32(c.f[0]);
    if no_pitch {
        remove(c, m, 0xc)?;
        remove(c, m, 0xd)?;
        return clear_grade(c, m);
    }
    set_f12(c, NEG_ONE);
    gcall(c, SHOW_HUD_NUMBER, [m, 0xc, 0, 0])?;
    let abs_pitch = pitch.abs();
    let (id, near) = arrow_ids(c, pitch, abs_pitch);
    let rider = rider_of(c, m);
    let owner = rider_owner(c, rider);
    c.peek_at(&[owner + SPIN_CONTROL], |c| {
        crate::ai_4::call_rider_spin_sub_get_spin_hud_blend(c, owner + SPIN_CONTROL)
    })?;
    let blend_a = FpuF32(c.f[0]);
    let rider = rider_of(c, m);
    let owner = rider_owner(c, rider);
    c.peek_at(&[owner + SPIN_CONTROL], |c| {
        crate::ai_16::call_rider_spin_sub_get_flip_hud_blend(c, owner + SPIN_CONTROL)
    })?;
    let blend_b = FpuF32(c.f[0]);
    // The arrows: the main one full, the neighbours by the blends.
    let slots = bank(c, m);
    set_f12(c, FpuF32::ONE);
    show_delayed(c, slot_ptr(slots, id), id, 0, 0, FpuF32::ONE)?;
    for (i, n) in near.into_iter().enumerate() {
        if n != SLOT_FREE {
            let slots = bank(c, m);
            let (value, a3) = if i < 2 { (blend_a, 1) } else { (blend_b, 2) };
            set_f12(c, value);
            show_delayed(c, slot_ptr(slots, n), n, 0, a3, value)?;
        }
    }
    // The grade message the arrows had last time (slot 14's argument).
    let slots = bank(c, m);
    let s14 = slot_ptr(slots, 14);
    let prev = if slot_free(c, s14) {
        0
    } else {
        read_hud_fx(c, s14, |f| f.data as u32)
    };
    if no_heading {
        return Ok(());
    }
    let (kind, grade) = grade_of(c, m, heading, pitch, abs_pitch, blend_a, blend_b)?;
    if grade.eq_s(FpuF32::ZERO) {
        return clear_grade(c, m);
    }
    set_f12(c, NEG_ONE);
    gcall(c, SHOW_HUD_NUMBER, [m, 0xf, grade.to_i32() as u32, 0])?;
    // The style power gains `grade / 1200` per 60 Hz tick.
    let k = lit(c, L_GRADE_GAIN);
    let gain = rate_step_60(c, grade * k);
    let style = FpuF32::from_f32(read_metrix(c, m, |x| x.cur_trick_style_power));
    let style = (style + gain).to_f32();
    with_metrix(c, m, |x| x.cur_trick_style_power = style);
    if kind != prev {
        let n = crate::ridermetrix_3::call_get_trick_bonus(c, m)?;
        let bonus = read_metrix(c, m, |x| x.cur_trick_bonus_points) as u32;
        let slots = bank(c, m);
        set_f12(c, FpuF32::ZERO);
        show_delayed(
            c,
            slot_ptr(slots, 2),
            2,
            bonus.wrapping_add(n),
            n,
            FpuF32::ZERO,
        )?;
    }
    Ok(())
}

// --- The function. -----------------------------------------------------------------------------

/// `void RiderMetrix_UpdateTrickHUD(RiderMetrix* m)` (0x117fe0).
pub fn update_trick_hud(c: &mut Cpu, m: u32) -> R<()> {
    if bank(c, m) == 0 {
        return Ok(());
    }

    // The pending trick's points and the score tier.
    let pts = crate::ridermetrix::call_get_rounded_trick_points(c, m)?;
    if (pts as i32) > 0 {
        let tier = gcall(c, GET_SCORE_TIER, [m, pts])?;
        set_f12(c, NEG_ONE);
        gcall(c, SHOW_HUD_NUMBER, [m, 1, pts, tier])?;
        let audio = gcall(c, AUDIO_GET_INSTANCE, NO_ARGS)?;
        let rider = rider_of(c, m);
        gcall(c, AUDIO_TRICK_POINTS_TICK, [audio, rider, pts])?;
    }

    // The boost meter's number (message 0xb) in the boost sub-state, unless the owner is in mode 3.
    let mut shown = false;
    if sub_state(c, m)? == 8 {
        let rider = rider_of(c, m);
        let owner = rider_owner(c, rider);
        let (mode, meter) = read_wipeout_control(c, owner + WIPEOUT_CONTROL, |w| {
            (w.rider_state as u32, FpuF32::from_f32(w.recover_percent))
        });
        if mode ^ 3 != 0 {
            let f = meter.min(FpuF32::ONE);
            set_f12(c, f);
            let slots = bank(c, m);
            show_delayed(c, slot_ptr(slots, 11), 0xb, 0, 0, f)?;
            shown = true;
        }
    }
    if !shown {
        remove(c, m, 0xb)?;
    }

    // The trick messages.
    trick_messages(c, m)?;

    // The boost bars 5 and 6: the strength (plus the trick boost outside mode 3) steps toward the
    // slot's own progress.
    let slots = bank(c, m);
    let s5 = slot_ptr(slots, 5);
    let rider = rider_of(c, m);
    let bar5 = if slot_free(c, s5) {
        boost_strength(c, rider)
    } else {
        let mode = boost_mode(c, rider);
        let strength = boost_strength(c, rider);
        let goal = if mode == 3 {
            strength
        } else {
            let boost = FpuF32::from_f32(read_metrix(c, m, |x| x.cur_trick_power));
            strength + boost
        };
        let cur = slot_fraction(c, s5);
        let step = lit(c, L_BAR5_STEP);
        approach(goal.min(FpuF32::ONE), cur, step)
    };
    let s6 = slot_ptr(slots, 6);
    let bar6 = if slot_free(c, s6) {
        let rider = rider_of(c, m);
        boost_strength(c, rider)
    } else {
        let cur = slot_fraction(c, s6);
        let rider = rider_of(c, m);
        let goal = boost_strength(c, rider);
        let step = lit(c, L_BAR6_STEP);
        approach(goal, cur, step)
    };
    let slots = bank(c, m);
    set_f12(c, bar5);
    show_delayed(c, slot_ptr(slots, 5), 5, 0, 0, bar5)?;
    let slots = bank(c, m);
    set_f12(c, bar6);
    show_delayed(c, slot_ptr(slots, 6), 6, 0, 0, bar6)?;

    // Bar 8 (the boost level as a fraction of ten), or gone without a level.
    let rider = rider_of(c, m);
    if boost_level(c, rider) == 0 {
        remove(c, m, 8)?;
    } else {
        let slots = bank(c, m);
        let s8 = slot_ptr(slots, 8);
        if slot_free(c, s8) {
            set_f12(c, FpuF32::ZERO);
            show_delayed(c, s8, 8, 0, 0, FpuF32::ZERO)?;
        }
        let rider = rider_of(c, m);
        let slots = bank(c, m);
        let s8 = slot_ptr(slots, 8);
        let level = boost_level(c, rider) as i32;
        let n = (if level < 11 { level } else { 10 }).wrapping_sub(1);
        let cur = slot_fraction(c, s8);
        let ninth = lit(c, L_NINTH_8);
        let goal = (FpuF32::from_i32(n) * ninth).min(FpuF32::ONE);
        let step = step150(c);
        let f = approach(goal, cur, step);
        set_f12(c, f);
        show_delayed(c, s8, 8, 0, n as u32, f)?;
    }

    // Bar 10 (the pending tricks, limited by the room the level leaves): appears with the sound.
    let rider = rider_of(c, m);
    let (flag, count) = read_metrix(c, m, |x| {
        (x.cur_trick_is_uber as u32, x.cur_trick_num_ubers as u32)
    });
    let level = boost_level(c, rider) as i32;
    let room = 10i32.wrapping_sub(if level < 11 { level } else { 10 });
    if (flag != 0 || count != 0) && room > 0 {
        let count = read_metrix(c, m, |x| x.cur_trick_num_ubers);
        let slots = bank(c, m);
        let s10 = slot_ptr(slots, 10);
        let mut n = if flag != 0 {
            count.wrapping_add(1)
        } else {
            count
        };
        if room < n {
            n = room;
        }
        if slot_free(c, s10) {
            set_f12(c, FpuF32::ZERO);
            show_delayed(c, s10, 0xa, 0, 0, FpuF32::ZERO)?;
            audio_with_rider(c, m, AUDIO_START_TRICK_METER)?;
        }
        let slots = bank(c, m);
        let s10 = slot_ptr(slots, 10);
        let ninth = lit(c, L_NINTH_10);
        let goal = (FpuF32::from_i32(n) * ninth).min(FpuF32::ONE);
        let cur = slot_fraction(c, s10);
        let step = lit(c, L_BAR10_STEP);
        let f = approach(goal, cur, step);
        set_f12(c, f);
        show_delayed(c, s10, 0xa, 0, n as u32, f)?;
    } else {
        let slots = bank(c, m);
        if !slot_free(c, slot_ptr(slots, 10)) {
            audio_with_rider(c, m, AUDIO_STOP_TRICK_METER)?;
        }
        remove(c, m, 0xa)?;
    }

    // Bar 9 (the boost meter): appears with the meter, disappears when full and drained.
    let slots = bank(c, m);
    let s9 = slot_ptr(slots, 9);
    if slot_free(c, s9) {
        let rider = rider_of(c, m);
        set_f12(c, FpuF32::ZERO);
        let meter = boost_meter(c, rider);
        if FpuF32::ZERO.lt(meter) {
            show_delayed(c, s9, 9, 0, 0, FpuF32::ZERO)?;
            audio_with_rider(c, m, AUDIO_BOOST_METER_MESSAGE)?;
        }
    } else {
        let cur = slot_fraction(c, s9);
        let rider = rider_of(c, m);
        let meter = boost_meter(c, rider);
        if cur.eq_s(FpuF32::ONE) && meter.eq_s(FpuF32::ZERO) {
            remove(c, m, 9)?;
            audio_with_rider(c, m, AUDIO_METER_FULL)?;
        } else {
            let share = lit(c, L_METER_SHARE);
            let goal = FpuF32::ONE - meter * share;
            let slots = bank(c, m);
            let step = lit(c, L_BAR9_STEP);
            let f = approach(goal, cur, step);
            set_f12(c, f);
            let level = boost_level(c, rider) as i32;
            let a3 = if level < 12 { level } else { 11 };
            show_delayed(c, slot_ptr(slots, 9), 9, 0, a3 as u32, f)?;
        }
    }

    // Slot 7: the points total.
    let slots = bank(c, m);
    let total = read_metrix(c, m, |x| x.totals.total_points) as u32;
    set_f12(c, FpuF32::ZERO);
    show_delayed(c, slot_ptr(slots, 7), 7, total, 0, FpuF32::ZERO)?;

    // Slot 3: the combo points count toward their target by 70 per tick, the number by a step.
    let slots = bank(c, m);
    let s3 = slot_ptr(slots, 3);
    if !slot_free(c, s3) {
        let target = read_metrix(c, m, |x| x.combo_points);
        let shown = read_hud_fx(c, s3, |f| f.display_int);
        let cur = slot_fraction(c, s3);
        let points = approach_i(target, shown, 70);
        let step = lit(c, L_S3_STEP);
        let hi = band(c, L_S3_HI, step, true);
        let lo = band(c, L_S3_LO, step, false);
        let f = approach_band(cur, hi, lo, step);
        set_f12(c, f);
        let count = read_metrix(c, m, |x| x.num_combos) as u32;
        show_delayed(c, s3, 3, points as u32, count, f)?;
        // The clock tag: 4 while the clock is off, else the seconds in 3.27 steps.
        let clock = FpuF32::from_f32(read_metrix(c, m, |x| x.combo_reset_delay));
        let slots = bank(c, m);
        let tag = if clock.lt(FpuF32::ZERO) {
            4
        } else {
            let k = lit(c, L_S3_CLOCK);
            (clock * k).to_i32() as u32
        };
        with_hud_fx(c, slot_ptr(slots, 3), |f| f.additional_data = tag as i32);
    }

    // Slot 2: the bonus the combo would bank; the number shows the new total.
    let n = crate::ridermetrix_3::call_get_trick_bonus(c, m)?;
    let slots = bank(c, m);
    let points = read_metrix(c, m, |x| x.cur_trick_bonus_points) as u32;
    let sum = points.wrapping_add(n);
    let s2 = slot_ptr(slots, 2);
    if !slot_free(c, s2) {
        let (value, arg) = read_hud_fx(c, s2, |f| (f.display_int as u32, f.data as u32));
        let f = if value.wrapping_sub(arg) != points {
            FpuF32::ZERO
        } else {
            let cur = slot_fraction(c, s2);
            let step = lit(c, L_S2_STEP);
            let hi = band(c, L_S2_HI, step, true);
            let lo = band(c, L_S2_LO, step, false);
            approach_band(cur, hi, lo, step)
        };
        set_f12(c, f);
        show_delayed(c, s2, 2, sum, n, f)?;
    } else if (sum as i32) > 0 {
        set_f12(c, FpuF32::ZERO);
        show_delayed(c, s2, 2, sum, n, FpuF32::ZERO)?;
    }

    // Slot 25: the rider's money (the BE interface's answer for the board's value); slot 4: the
    // fraction stays.
    let be = gcall(c, BE_GET_INSTANCE, NO_ARGS)?;
    let itf = gcall(c, BE_GET_INTERFACE, [be, 0xb])?;
    let rider = rider_of(c, m);
    let value = gvcall(c, rider.wrapping_add(R_BOARD), 0, 7, &[])?;
    let money = gcall(c, BE_GET_MONEY, [itf, value])?;
    let slots = bank(c, m);
    set_f12(c, FpuF32::ZERO);
    show_delayed(c, slot_ptr(slots, 25), 0x19, money, 0, FpuF32::ZERO)?;
    let slots = bank(c, m);
    let s4 = slot_ptr(slots, 4);
    if !slot_free(c, s4) {
        let cur = slot_fraction(c, s4);
        let step = lit(c, L_S4_STEP);
        let hi = band(c, L_S4_HI, step, true);
        let lo = band(c, L_S4_LO, step, false);
        let shown = read_hud_fx(c, s4, |f| f.display_int as u32);
        let f = approach_band(cur, hi, lo, step);
        set_f12(c, f);
        show_delayed(c, s4, 4, shown, 0, f)?;
    }
    Ok(())
}

fn a_update_trick_hud(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = update_trick_hud(c, arg(c, 0));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
/// RiderMetrix_UpdateTrickHUD called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_update_trick_hud(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00117fe0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_update_trick_hud)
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
        let r = update_trick_hud(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[(
    0x0011_7fe0,
    a_update_trick_hud,
    "RiderMetrix_UpdateTrickHUD",
)];

#[cfg(test)]
mod tests {
    use super::*;
    use ssx3_ee_rt::cpu::sx;

    /// The fixture's slot offsets: `MaxDecay`, `CurDecay`, `Data`, `AdditionalData`, `DisplayInt`.
    const SLOT_ELAPSED: u32 = 4;
    const SLOT_DURATION: u32 = 8;
    const SLOT_ARG: u32 = 0xc;
    const SLOT_VALUE: u32 = 0x14;

    /// The owner's wipeout control: the mode (`+0x2c0`) and the meter (`+0x330`) the fixture writes raw.
    const O_MODE: u32 = WIPEOUT_CONTROL;
    const O_METER: u32 = WIPEOUT_CONTROL + 0x70;

    /// `+0x14`: the trick boost added to the boost strength.
    const M_TRICK_BOOST: u32 = 0x14;
    /// `+0x1c`: the style power the grade adds to.
    const M_STYLE_POWER: u32 = 0x1c;
    /// `+0x54`: the running trick counter, `+0x5c`: the "a trick landed" flag.
    const M_TRICK_COUNT: u32 = 0x54;
    const M_TRICK_FLAG: u32 = 0x5c;
    /// `+0x84`: the bonus points.
    const M_BONUS: u32 = 0x84;
    /// `+0x9c` combo count, `+0xa0` combo points, `+0xa4` combo clock.
    const M_COMBO_COUNT: u32 = 0x9c;
    const M_COMBO_POINTS: u32 = 0xa0;
    const M_COMBO_CLOCK: u32 = 0xa4;
    /// `+0x198`: the points total.
    const M_POINTS_TOTAL: u32 = 0x198;
    /// `+0x1ac`: the rider, `+0x1b0`: the HUD slot bank.
    const M_RIDER: u32 = 0x1ac;
    const M_SLOTS: u32 = 0x1b0;

    const R_BOOST_METER: u32 = 0x2f0;
    const R_BOOST_LEVEL: u32 = 0x2f4;
    const R_BOOST_STRENGTH: u32 = 0x2f8;
    const R_BOOST_MODE: u32 = 0x304;
    const R_OWNER: u32 = 0x77c;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};

    const SEEDS: u32 = 600;
    /// This module's gate word and magic (other modules of the crate hook the same slots).
    const GATE: u32 = DATA + 0x65b0;
    const MAGIC: u32 = 0x5e07_005b;
    /// Fixture data (`DATA+0x10000..0x40000`): the unwind index and call counter, the per-fake
    /// call counters, the scripted answers (eight words per fake: `v0` or `f0`) and the words
    /// the out-parameter fakes write.
    const UNWIND: u32 = DATA + 0x1_0000;
    const TOTAL: u32 = DATA + 0x1_0004;
    const CNT: u32 = DATA + 0x1_0010;
    const ANS: u32 = DATA + 0x1_0100;
    const OUTW: u32 = DATA + 0x1_0500;
    /// The metrics object, the HUD bank (30 slots), the rider, its owner and the board's vtable.
    const M: u32 = DATA + 0x2_0000;
    const BANK: u32 = DATA + 0x2_1000;
    const RIDER: u32 = DATA + 0x2_5000;
    const OWNER: u32 = DATA + 0x2_6000;
    const VT: u32 = DATA + 0x2_7000;
    const SLOTS_N: u32 = 30;
    /// Where a fake that unwinds leaves `pc` (not the return address).
    const UNWOUND_PC: u32 = 0xdead_ff00;

    /// One scripted fake: the index into the tables, whether it writes an out-word through
    /// `a1`, and whether it answers in `f0` (else `v0`).
    fn fake_body(c: &mut Cpu, i: u32, out: bool, float: bool) {
        let total = c.bus.read32(TOTAL);
        c.bus.write32(TOTAL, total + 1);
        if c.bus.read32(UNWIND) == total {
            c.pc = UNWOUND_PC;
            return;
        }
        let n = c.bus.read32(CNT + 4 * i);
        c.bus.write32(CNT + 4 * i, n + 1);
        let v = c.bus.read32(ANS + 0x20 * i + 4 * (n % 8));
        if out {
            let w = c.bus.read32(OUTW + 0x20 * i + 4 * (n % 8));
            let p = c.g[A1][0] as u32;
            c.bus.write32(p, w);
        }
        if float {
            c.f[0] = v;
        } else {
            c.g[V0][0] = sx(v);
        }
        c.pc = c.g[RA][0] as u32;
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident $idx:expr, $out:expr, $float:expr;)*) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c);
                    }
                    fake_body(c, $idx, $out, $float);
                }
            )*

            /// Hook the fakes into the override slots (once per process) and open the gate for
            /// this machine (no unwind unless the fixture sets one).
            fn arm(c: &mut Cpu) {
                $(hook(ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)), $name);)*
                c.bus.write32(GATE, MAGIC);
                c.bus.write32(UNWIND, u32::MAX);
            }
        };
    }

    gated_fakes! {
        fake_rounded s00 OVERRIDE_00117948 f_00117948__generated 0, false, false;
        fake_tier s00 OVERRIDE_00119310 f_00119310__generated 1, false, false;
        fake_show_number s00 OVERRIDE_00117B88 f_00117b88__generated 2, false, false;
        fake_audio s07 OVERRIDE_0028B180 f_0028b180__generated 3, false, false;
        fake_tick s08 OVERRIDE_0029A7D8 f_0029a7d8__generated 4, false, false;
        fake_sub_state s00 OVERRIDE_0011FEE8 f_0011fee8__generated 5, false, false;
        fake_show_delayed s00 OVERRIDE_001171A8 f_001171a8__generated 6, false, false;
        fake_remove s00 OVERRIDE_001179E0 f_001179e0__generated 7, false, false;
        fake_angle s00 OVERRIDE_0012F118 f_0012f118__generated 8, true, true;
        fake_board_angle s01 OVERRIDE_001360C8 f_001360c8__generated 9, true, true;
        fake_board_pitch s01 OVERRIDE_00135F70 f_00135f70__generated 10, true, true;
        fake_blend_a s01 OVERRIDE_00136100 f_00136100__generated 11, false, true;
        fake_blend_b s01 OVERRIDE_00136168 f_00136168__generated 12, false, true;
        fake_frame s00 OVERRIDE_001298C8 f_001298c8__generated 13, false, false;
        fake_wobble s10 OVERRIDE_0031C040 f_0031c040__generated 14, false, true;
        fake_text s00 OVERRIDE_00117AE8 f_00117ae8__generated 15, false, false;
        fake_bonus s00 OVERRIDE_00117908 f_00117908__generated 16, false, false;
        fake_meter_start s08 OVERRIDE_0029B0E0 f_0029b0e0__generated 17, false, false;
        fake_meter_stop s08 OVERRIDE_0029B3C0 f_0029b3c0__generated 18, false, false;
        fake_boost_msg s08 OVERRIDE_00299638 f_00299638__generated 19, false, false;
        fake_meter_full s08 OVERRIDE_002997B8 f_002997b8__generated 20, false, false;
        fake_be s01 OVERRIDE_0014DC80 f_0014dc80__generated 21, false, false;
        fake_be_interface s01 OVERRIDE_0014DD58 f_0014dd58__generated 22, false, false;
        fake_money s01 OVERRIDE_00150960 f_00150960__generated 23, false, false;
    }

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn pick<T: Copy>(r: &mut Rng, of: &[T]) -> T {
        of[r.next_u32() as usize % of.len()]
    }

    fn pf(r: &mut Rng, of: &[f32]) -> u32 {
        pick(r, of).to_bits()
    }

    /// Angles around every threshold of the arrows and the grade.
    const ANGLES: [f32; 26] = [
        -3.1, -2.9, -2.5, -2.0, -1.5, -1.0, -0.5, -0.3, 0.0, 0.3, 0.5, 0.8, 1.0, 1.5, 2.0, 2.5,
        2.9, 3.1, 0.7, -0.7, 2.4, -2.4, 0.4, 1.2, 1.9, -1.2,
    ];

    /// The `.lit4` pool of the HUD (`gp - off`).
    fn lits(c: &mut Cpu) {
        const PI: f32 = std::f32::consts::PI;
        let sixtieth = 1.0f32 / 60.0;
        let table: [(u32, f32); 46] = [
            (L_SIX_DEGREES, 0.10471976),
            (L_INV_TWO_PI, 0.15915494),
            (L_WOBBLE, 0.03),
            (L_BANNER_STEP_UP, 1.0 / 30.0),
            (L_BANNER_STEP_DOWN, 1.0 / 30.0),
            (L_BANNER_STEP_MID, 1.0 / 30.0),
            (L_P_7PI8, PI * 7.0 / 8.0),
            (L_P_5PI8, PI * 5.0 / 8.0),
            (L_P_3PI8, PI * 3.0 / 8.0),
            (L_P_PI8, PI / 8.0),
            (L_N_5PI8, -PI * 5.0 / 8.0),
            (L_N_3PI8, -PI * 3.0 / 8.0),
            (L_N_PI8, -PI / 8.0),
            (L_INV_TWO_PI_2, 0.15915494),
            (L_TWO_PI, 2.0 * PI),
            (L_G_7PI8, PI * 7.0 / 8.0),
            (L_G_PI8, PI / 8.0),
            (L_G_3PI8, PI * 3.0 / 8.0),
            (L_G_5PI8, PI * 5.0 / 8.0),
            (L_D_3PI8, PI * 3.0 / 8.0),
            (L_D_PI2_A, PI / 2.0),
            (L_D_PI2_B, PI / 2.0),
            (L_D_BLEND_B, 0.1),
            (L_D_BLEND_A, 0.1),
            (L_D_PI8, PI / 8.0),
            (L_H_PI4, PI / 4.0),
            (L_H_3PI4, PI * 3.0 / 4.0),
            (L_GRADE_GAIN, 1.0 / 1200.0),
            (L_BAR5_STEP, sixtieth),
            (L_BAR6_STEP, sixtieth),
            (L_NINTH_8, 1.0 / 9.0),
            (L_BAR8_STEP, 1.0 / 150.0),
            (L_NINTH_10, 1.0 / 9.0),
            (L_BAR10_STEP, sixtieth),
            (L_METER_SHARE, 0.05),
            (L_BAR9_STEP, sixtieth),
            (L_S3_HI, 1.0 + sixtieth),
            (L_S3_STEP, sixtieth),
            (L_S3_LO, 1.0 - sixtieth),
            (L_S3_CLOCK, 3.2666667),
            (L_S2_HI, 1.0 + sixtieth),
            (L_S2_STEP, sixtieth),
            (L_S2_LO, 1.0 - sixtieth),
            (L_S4_HI, 1.0 + sixtieth),
            (L_S4_STEP, sixtieth),
            (L_S4_LO, 1.0 - sixtieth),
        ];
        for (off, v) in table {
            put32(c, GAME_GP - off, v.to_bits());
        }
    }

    /// The scripted answers: eight per fake.
    fn script(c: &mut Cpu, r: &mut Rng) {
        for i in 0..24u32 {
            for n in 0..8u32 {
                let v = match i {
                    0 => pick(r, &[-5i32, 0, 10, 123, 7, -1]) as u32,
                    1 => r.next_u32() % 6,
                    3 | 21 | 22 => r.next_u32() | 1,
                    5 => pick(r, &[8u32, 2, 5, 0, 2, 5, 2, 1, 8]),
                    8..=10 => pf(r, &ANGLES),
                    11 | 12 => pf(r, &[0.0, 0.05, 0.1, 0.11, 0.5, 1.0]),
                    13 => r.next_u32() % 5000,
                    14 => pf(r, &[-1.0, -0.5, 0.0, 0.3, 1.0, 0.99]),
                    16 => pick(r, &[-100i32, 0, 40, 100, 7, 1]) as u32,
                    23 => r.next_u32() % 1000,
                    _ => 0,
                };
                put32(c, ANS + 0x20 * i + 4 * n, v);
                let w = pick(r, &[0u32, 0, 0, 1]);
                put32(c, OUTW + 0x20 * i + 4 * n, w);
            }
        }
    }

    /// The fixture: the metrics object, a bank of 30 slots (free or live, with fractions around
    /// one), the rider and its owner, the literal pool, the scripts.
    fn setup(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, 0x5e07_005b ^ 0x11_7fe0, 0);
        c.pc = 0x0011_7fe0;
        arm(c);
        c.g[A0][0] = sx(M);
        // Nothing stale on the stack: the old frame's words read as zero on both sides.
        for a in (crate::difftest::SP - 0x400..crate::difftest::SP).step_by(4) {
            put32(c, a, 0);
        }
        lits(c);
        script(c, &mut r);
        if seed % 5 == 0 {
            put32(c, UNWIND, r.next_u32() % 48);
        }

        fill(c, &mut r, M, 0x74);
        put32(
            c,
            M + M_TRICK_BOOST,
            pf(&mut r, &[0.0, 0.5, 1.0, 2.0, -1.0]),
        );
        put32(c, M + M_STYLE_POWER, r.f32(2.0));
        put32(c, M + M_TRICK_COUNT, r.next_u32() % 4);
        put32(c, M + M_TRICK_FLAG, (r.next_u32() % 3 == 0) as u32);
        let bonus = pick(&mut r, &[0i32, 0, 5, 100, 5000, -300]);
        put32(c, M + M_BONUS, bonus as u32);
        put32(c, M + M_COMBO_COUNT, r.next_u32() % 5);
        let combo = pick(&mut r, &[0u32, 100, 8000, 69, 70, 71, 140]);
        put32(c, M + M_COMBO_POINTS, combo);
        put32(
            c,
            M + M_COMBO_CLOCK,
            pf(&mut r, &[-1.0, 0.0, 0.5, 1.0, 3.0, -0.01]),
        );
        put32(c, M + M_POINTS_TOTAL, r.next_u32() % 5000);
        put32(c, M + M_RIDER, RIDER);
        put32(c, M + M_SLOTS, BANK);

        // The HUD slots: free (a third) or live; the two floats give fractions around 1.0.
        for i in 0..SLOTS_N {
            let rec = BANK + i * SLOT_SIZE;
            fill(c, &mut r, rec, SLOT_SIZE / 4);
            let id = if r.next_u32() % 3 == 0 { SLOT_FREE } else { i };
            put32(c, rec, id);
            let el = pf(&mut r, &[0.0, 0.5, 1.0, 2.0, 1.0, 1.0, 0.25]);
            put32(c, rec + SLOT_ELAPSED, el);
            let dur = if i == 9 && r.next_u32() % 2 == 0 {
                el
            } else {
                pf(
                    &mut r,
                    &[0.0, 0.5, 1.0, 1.0, 1.0166, 0.9833, 1.0083, 0.99, 1.5, 0.2],
                )
            };
            put32(c, rec + SLOT_DURATION, dur);
            let arg = r.next_u32() % 10;
            put32(c, rec + SLOT_ARG, arg);
            let value = match i {
                2 if r.next_u32() % 2 == 0 => arg.wrapping_add(bonus as u32),
                3 => {
                    let d = pick(&mut r, &[0i32, 50, -50, 70, -70, 71, -71, 200, -200]);
                    combo.wrapping_add(d as u32)
                }
                _ => r.next_u32() % 1000,
            };
            put32(c, rec + SLOT_VALUE, value);
        }

        // The rider, its owner and the board's vtable (slot 7 is a method the oracle's fake
        // answers).
        put32(
            c,
            RIDER + R_BOOST_METER,
            pf(&mut r, &[0.0, 0.0, 0.3, 1.0, 5.0, -1.0]),
        );
        let level = pick(&mut r, &[0i32, 0, 1, 5, 9, 10, 11, 12, 13, -1, 3]);
        put32(c, RIDER + R_BOOST_LEVEL, level as u32);
        put32(
            c,
            RIDER + R_BOOST_STRENGTH,
            pf(&mut r, &[0.0, 0.3, 0.9, 1.0, 1.2]),
        );
        put32(c, RIDER + R_BOOST_MODE, pick(&mut r, &[3u32, 3, 0, 1, 2]));
        put32(c, RIDER + R_BOARD, VT);
        put32(c, RIDER + R_OWNER, OWNER);
        put32(c, OWNER + O_MODE, pick(&mut r, &[3u32, 3, 0, 1, 2, 7]));
        put32(c, OWNER + O_METER, pf(&mut r, &[0.0, 0.5, 1.0, 1.5, -0.5]));
        let delta = (r.next_u32() as i16 as i32 & !3) as u32;
        c.bus.write16(VT + 0x38, delta as u16);
        put32(c, VT + 0x3c, fakes::FAKE + 0x10);
    }

    /// `UpdateTrickHUD`, with scripted callees: no bank (the early return, one seed in 17); the
    /// points (negative, zero, positive with a tier); the boost sub-state with and without owner
    /// mode 3; the state decision (2 straight, 5 after a miss, neither: the cleared messages);
    /// the heading from the prewind angle (state 2) and the board (else) with and without the
    /// no-heading word; the banner's wobble, wrap-around and the three tracking branches (above
    /// half a turn, below minus half, between) with a free and a live slot 13; state 2's 0xc
    /// number or its removal; the pitch with and without the no-pitch word; all eight arrow ids
    /// and their neighbours; the grade (kinds 1-5 with their texts, none), `kind == prev` and
    /// not, free and live slot 14; the boost bars 5/6 (free and live, mode 3 and not), bar 8
    /// (level 0, free slot, level below and above ten), bar 10 (the pending-trick count and
    /// flag, the room, a free and live slot, with and without the sounds), bar 9 (free with and
    /// without meter, live at fraction 1 with and without meter, live stepping), the total, the
    /// combo (target above, below and within 70, the three bands, the clock tag), the bonus
    /// (free with a positive and non-positive sum, live with the matching value or not, the
    /// three bands), the money, bar 4 (free and live); and unwinds at a call (one seed in
    /// five). Not reached on purpose: none known; the narrow bands (a fraction within one step
    /// of 1.0) are reached by the picks around 1.0166 and 0.9833 and depend on the random pairs.
    #[test]
    fn update_trick_hud_boundary() {
        fakes::boundary_mapped(
            a_update_trick_hud,
            SEEDS,
            &|c, seed| {
                setup(c, seed);
                if seed % 17 == 3 {
                    put32(c, M + M_SLOTS, 0);
                }
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// Typed only: the steps follow the game rate. `n` ticks at `hz` cover what one 60 Hz tick
    /// does (the banner's 1/30, the bar's 1/150, the 6 degree phase, the band one tick wide).
    #[test]
    fn steps_follow_the_rate() {
        let mut c = crate::difftest::fresh();
        put32(
            &mut c,
            GAME_GP - L_BANNER_STEP_MID,
            (1.0f32 / 30.0).to_bits(),
        );
        put32(&mut c, GAME_GP - L_BAR8_STEP, 0x3bda_740f);
        put32(&mut c, GAME_GP - L_S3_STEP, (1.0f32 / 60.0).to_bits());
        put32(&mut c, GAME_GP - L_S3_HI, (1.0f32 + 1.0 / 60.0).to_bits());
        put32(&mut c, GAME_GP - L_S3_LO, (1.0f32 - 1.0 / 60.0).to_bits());
        put32(&mut c, GAME_GP - L_SIX_DEGREES, 0.10471976f32.to_bits());
        tick::set_for_test(&mut c, 60);
        assert_eq!(step30(&mut c, L_BANNER_STEP_MID).to_f32(), 1.0f32 / 30.0);
        assert_eq!(step150(&mut c), FpuF32(0x3bda_740f));
        let step = lit(&mut c, L_S3_STEP);
        assert_eq!(
            band(&mut c, L_S3_HI, step, true).to_f32(),
            1.0f32 + 1.0 / 60.0
        );
        for hz in [120u32, 240] {
            tick::set_for_test(&mut c, hz);
            let n = (hz / 60) as f32;
            let s = step30(&mut c, L_BANNER_STEP_MID).to_f32() * n;
            assert!((s - 1.0 / 30.0).abs() < 1e-8, "{hz}: banner step {s}");
            let s = step150(&mut c).to_f32() * n;
            let want = FpuF32(0x3bda_740f).to_f32();
            assert!((s - want).abs() < 1e-9, "{hz}: bar step {s}");
            let six = lit(&mut c, L_SIX_DEGREES);
            let s = rate_step_60(&mut c, six).to_f32() * n;
            assert!((s - 0.10471976).abs() < 1e-7, "{hz}: phase {s}");
            let one_tick = FpuF32::from_f32(1.0 / hz as f32);
            let hi = band(&mut c, L_S3_HI, one_tick, true).to_f32();
            let lo = band(&mut c, L_S3_LO, one_tick, false).to_f32();
            assert!((hi - (1.0 + 1.0 / hz as f32)).abs() < 1e-6, "{hz}: hi {hi}");
            assert!((lo - (1.0 - 1.0 / hz as f32)).abs() < 1e-6, "{hz}: lo {lo}");
        }
    }
}
