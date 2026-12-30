//! `src/ai/ridermetrix.cpp`, native (cluster n7, list `list-n7-ai-ridermetrix-3`): the rider
//! metrics' event handlers (`CheckScoreMilestone`, `OnRiderReset`, `OnRaceFinished`,
//! `OnKnockdownOpponent`, `RecordBestJump`, `OnSplitMarker`, `OnMissionCompleted`), the trick
//! start / finish members (`ChainUberGrind`, `StartBoardPress`, `FinishBoardPress`,
//! `SetPressSpin`, `StartHandplant`, `StartSpinTrick`), the spin and flip amounts
//! (`SetSpinAmount`, `SetFlipAmount`), `GetTrickBonus`, and `Rider_UpdateTargetSpeed`.
//!
//! The metrics object's fields go through the typed `RiderMetrix` (`read_metrix`/`with_metrix`);
//! `Rider_UpdateTargetSpeed` reads its blend weight from the typed `SurfPropCache`. The handlers return a float in `f0`
//! (the event table's convention: `0.0`, `1.0`, a callee's result or a speed), kept as the
//! result of the typed function. Floats go through [`FpuF32`] in the old operation order.
//!
//! Calls into code that is still register-level are `gcall`/`gvcall` by address, including
//! this unit's own members (`SetSpinAmount`, `ClearPeakA4`). The float argument registers the
//! old bodies set for a callee (`f12`) are set the same way (the oracle compares `f12`); the
//! sixth argument of `FinishTrick` is `t1`, the fifth `t0`.
//!
//! Not reproduced on purpose: cycle charges, stack frames, callee-saved register saves and
//! the FPU scratch the old bodies left. Kernel services: none.
//!
//! Tick rate: `Rider_UpdateTargetSpeed` smooths the target speed by a per-tick factor
//! (`.lit4` entries `gp-0x79c8`, `gp-0x79c0`: `cur += (target - cur) * a`); it is not converted
//! here (the old hand-written port did not either): a tick-rate T3 candidate.

use crate::abi::{arg, farg, ret, set_fret, set_ret};
use crate::call::{Unwound, gcall, gvcall};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::race::{
    GameModule, read_metrix, read_rider, read_surf_prop, with_metrix, with_rider,
};

pub type R<T> = Result<T, Unwound>;

pub const NO_ARGS: [u32; 0] = [];

/// The value of `gp` the game runs with: `.lit4` constants are at `gp - off`.
pub const GP_BASE: u32 = 0x004a_30f0;

// --- The rider fields read here. ----------------------------------------------------------------

/// The rider's sub-object (a polymorphic object at +0x6c0, not a named field): vtable slot 8
/// answers whether a split counts, slot 7 gives the id the game mode manager takes.
pub const R_SPLIT_SUB: u32 = 0x6c0;

// --- `.lit4` constants (`gp - off`). -----------------------------------------------------------

pub const LIT_RESET_FACTOR_ZERO: u32 = 0x7a24;
pub const LIT_RESET_FACTOR: u32 = 0x7a28;
pub const LIT_PRESS_SPIN_ADD: u32 = 0x7a0c;
pub const LIT_HANDPLANT_POWER: u32 = 0x7a04;
pub const LIT_FLIP_FACTOR: u32 = 0x7a10;
pub const LIT_SPIN_FACTOR: u32 = 0x7a14;
pub const LIT_BONUS_FACTOR: u32 = 0x7b0c;
/// `Rider_UpdateTargetSpeed`: the speed bands (3), the main-state-1 target, the two scale
/// factors, the smoothing factors, the slow-down factor.
pub const LIT_BAND_1: u32 = 0x79dc;
pub const LIT_BAND_2: u32 = 0x79d8;
pub const LIT_BAND_3: u32 = 0x79d4;
pub const LIT_TARGET_MAIN_1: u32 = 0x79d0;
pub const LIT_TARGET_SCALE: u32 = 0x79cc;
pub const LIT_SMOOTH_KEEP: u32 = 0x79c8;
pub const LIT_SLOW_FACTOR: u32 = 0x79c4;
pub const LIT_SMOOTH_FALL: u32 = 0x79c0;

/// `D_004A28A8` (a pointer to the manager block), read through `gp - 0x848`.
pub const LIT_MANAGER_PTR: u32 = 0x848;

/// The tuning table `Rider_UpdateTargetSpeed` interpolates (filled by `RiderTuning_FillTable4a6310`).
pub const TUNING_TABLE: u32 = 0x004a_6310;

/// `1.5f`, `2.5f`, `-1.0f`, `0.5f` as the old bodies load them.
const F_1_5: u32 = 0x3fc0_0000;
const F_2_5: u32 = 0x4020_0000;
const F_NEG_1: u32 = 0xbf80_0000;
const F_0_5: u32 = 0x3f00_0000;
const F_5_0: u32 = 0x40a0_0000;

// --- Guest functions called by address. -------------------------------------------------------

/// `RiderMetrix_ShowHUDNumber(m, type, value, extra)` with the scale in `f12`.
pub const SHOW_HUD_NUMBER: u32 = 0x0011_7b88;
/// `RiderMetrix_RemoveHUDMessage(m, id)`.
pub const REMOVE_HUD_MESSAGE: u32 = 0x0011_79e0;
/// `RiderMetrix_BankPendingScore(m)`.
pub const BANK_PENDING_SCORE: u32 = 0x0011_a7a8;
pub const RESET_TRICK: u32 = 0x0011_7838;
pub const RESET_COMBO: u32 = 0x0011_75f8;
pub const BANK_COMBO: u32 = 0x0011_7718;
/// `cHUDFX_ShowNumberDelayed(slot, type, value, extra)` with a delay in `f12`.
pub const HUDFX_SHOW_NUMBER_DELAYED: u32 = 0x0011_71a8;
/// `GameModeMan_HandlerV06(mgr, id, value)`.
pub const GAME_MODE_HANDLER_V06: u32 = 0x0023_8510;
pub const AUDIO_GET_INSTANCE: u32 = 0x0028_b180;
/// `SSXAudioSystem_ArcadeSay20A9(audio, rider, 1)`.
pub const AUDIO_ARCADE_SAY: u32 = 0x002a_3ce8;
/// `RiderMetrix_FinishTrick(m, 0, 0, v, t0, t1)`: six integer arguments, a float result.
pub const FINISH_TRICK: u32 = 0x0011_a228;
pub const ANNOUNCE_TRICK: u32 = 0x0011_a168;
pub const AWARD_POINTS: u32 = 0x0011_9ef8;
pub const CLEAR_PEAK_A4: u32 = 0x0011_76f8;
pub const EA_MEMSET: u32 = 0x003e_6448;
/// `RiderMetrix_SetSpinAmount(m)` with the amount in `f12`.
pub const SET_SPIN_AMOUNT: u32 = 0x0011_9898;
/// `BELibrary_GetInstance()`, `BELibrary_GetInterface(lib, 3)`, `BECharInt_GetAttrib0Factor(
/// iface, arg1, arg2)` (a float result).
pub const BE_GET_INSTANCE: u32 = 0x0014_dc80;
pub const BE_GET_INTERFACE: u32 = 0x0014_dd58;
pub const BE_ATTRIB0_FACTOR: u32 = 0x0014_94c0;
pub const RIDER_GET_MAIN_STATE: u32 = 0x0011_fe98;

// --- Memory and float helpers. ------------------------------------------------------------------

pub fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

pub fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

pub fn rdf(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(rd32(c, a))
}

pub fn wrf(c: &mut Cpu, a: u32, v: FpuF32) {
    wr32(c, a, v.0);
}

/// A `.lit4` constant at `gp - off`.
pub fn lit(c: &mut Cpu, off: u32) -> FpuF32 {
    rdf(c, GP_BASE.wrapping_sub(off))
}

/// Return from a function that made calls: they clobbered `ra`; a callee that unwound
/// (`pc` elsewhere) is left as it is.
pub fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// The same for a function whose result is a float (`f0`).
fn done_f(c: &mut Cpu, ra: u64, r: R<FpuF32>) {
    match r {
        Ok(v) => {
            set_fret(c, v);
            done_void(c, ra, Ok(()));
        }
        Err(e) => done_void(c, ra, Err(e)),
    }
}

// --- The functions. -----------------------------------------------------------------------------

/// `int RiderMetrix_CheckScoreMilestone(m, int *index, table, kind)` with the value `x` in `f12`
/// (0x119210): `table[*index]` is `{ threshold, mult }`. A negative threshold (the table's end)
/// or a threshold above `x` gives 0. Otherwise the index advances, the bonus `(int)(mult *
/// m->mPointsMultiplier + 0.5)` is announced (the five bonus-level HUD messages 0x1c..0x20 are
/// removed, then `ShowHUDNumber(m, kind, bonus, (int)threshold)` at scale 1.5) and returned.
pub fn check_score_milestone(
    c: &mut Cpu,
    m: u32,
    index: u32,
    table: u32,
    kind: u32,
    x: FpuF32,
) -> R<i32> {
    // `index` points at a word of the typed metrix: read and write it through a window.
    let n = c.peek_span(index, 4, |c| rd32(c, index));
    let entry = table.wrapping_add(n << 3);
    let threshold = rdf(c, entry);
    if threshold.lt(FpuF32::ZERO) {
        return Ok(0);
    }
    if !threshold.le(x) {
        return Ok(0);
    }
    let multiplier = FpuF32::from_f32(read_metrix(c, m, |x| x.points_multiplier));
    let mult = rdf(c, entry.wrapping_add(4));
    c.lend_span(index, 4, |c| wr32(c, index, n.wrapping_add(1)));
    let bonus = (mult * multiplier + FpuF32(F_0_5)).to_i32();
    for id in 0x1c..=0x20u32 {
        crate::race_state::call_rider_metrix_remove_hud_message(c, m, id)?;
    }
    c.f[12] = F_1_5;
    gcall(
        c,
        SHOW_HUD_NUMBER,
        [m, kind, bonus as u32, threshold.to_i32() as u32],
    )?;
    Ok(bonus)
}

fn a_check_score_milestone(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let x = farg(c, 0);
    let r = check_score_milestone(c, arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3), x);
    match r {
        Ok(v) => {
            set_ret(c, v as u32);
            done_void(c, ra, Ok(()));
        }
        Err(e) => done_void(c, ra, Err(e)),
    }
}

/// `float RiderMetrix_OnRiderReset(m, int flag)` (0x119368): the pending score is banked into
/// +0x1a4, the trick and the combo reset, the reset count (+0x120) up; the result is the rider's
/// speed (+0x2f8) times one of two constants (`flag == 0` takes the first).
pub fn on_rider_reset(c: &mut Cpu, m: u32, flag: u32) -> R<FpuF32> {
    let pending = crate::ridermetrix_5::call_bank_pending_score(c, m)?;
    with_metrix(c, m, |x| {
        let lost = &mut x.totals.total_points_lost_to_resets;
        *lost = lost.wrapping_add(pending as i32);
    });
    crate::rider_motion::call_reset_trick(c, m)?;
    crate::ridermetrix_5::call_reset_combo(c, m)?;
    with_metrix(c, m, |x| {
        x.totals.num_resets = x.totals.num_resets.wrapping_add(1);
    });
    let factor = if flag == 0 {
        lit(c, LIT_RESET_FACTOR_ZERO)
    } else {
        lit(c, LIT_RESET_FACTOR)
    };
    let rider = read_metrix(c, m, |x| x.rider);
    let speed = FpuF32::from_f32(read_rider(c, rider, |r| r.boost_power_bar));
    Ok(speed * factor)
}

fn a_on_rider_reset(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = on_rider_reset(c, arg(c, 0), arg(c, 1));
    done_f(c, ra, r);
}

/// `float RiderMetrix_OnRaceFinished(m)` (0x1193e0): the combo is banked; 0.0.
pub fn on_race_finished(c: &mut Cpu, m: u32) -> R<FpuF32> {
    crate::ridermetrix_4::call_bank_combo(c, m)?;
    Ok(FpuF32::ZERO)
}

fn a_on_race_finished(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = on_race_finished(c, arg(c, 0));
    done_f(c, ra, r);
}

/// `float RiderMetrix_OnKnockdownOpponent(m)` (0x119400): the knockdown count (+0x128) up and
/// the "knockdown" HUD number (type 0x2c, value 0) at scale 1.5; 1.0.
pub fn on_knockdown_opponent(c: &mut Cpu, m: u32) -> R<FpuF32> {
    with_metrix(c, m, |x| {
        x.totals.num_frags = x.totals.num_frags.wrapping_add(1);
    });
    c.f[12] = F_1_5;
    gcall(c, SHOW_HUD_NUMBER, [m, 0x2c, 0, 0])?;
    Ok(FpuF32::ONE)
}

fn a_on_knockdown_opponent(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = on_knockdown_opponent(c, arg(c, 0));
    done_f(c, ra, r);
}

/// `float RiderMetrix_RecordBestJump(m, float value)` (0x119448): the jump count (+0x130) up; with
/// a HUD bank and a best jump (+0x18) below `value`, the delayed number (type 4, `(int)value`) is
/// shown on the bank's slot at +0x270 and `value` becomes the best. 0.0.
pub fn record_best_jump(c: &mut Cpu, m: u32, value: FpuF32) -> R<FpuF32> {
    let bank = with_metrix(c, m, |x| {
        x.totals.num_multipliers = x.totals.num_multipliers.wrapping_add(1);
        x.hu_dfx
    });
    if bank != 0 {
        let best = FpuF32::from_f32(read_metrix(c, m, |x| x.cur_trick_point_mult));
        if best.lt(value) {
            ssx3_game_visualfx::hud_messages::call_show_number_delayed(
                c,
                bank.wrapping_add(0x270),
                4,
                value.to_i32() as u32,
                0,
                0,
            )?;
            with_metrix(c, m, |x| x.cur_trick_point_mult = value.to_f32());
        }
    }
    Ok(FpuF32::ZERO)
}

fn a_record_best_jump(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let value = farg(c, 0);
    let r = record_best_jump(c, arg(c, 0), value);
    done_f(c, ra, r);
}

/// `float RiderMetrix_OnSplitMarker(m, int value)` (0x1194c0): when the rider's sub-object (+0x6c0,
/// virtual slot 8) accepts, and the game mode manager (`*(D_004A28A8 + 0xc0)`, `HandlerV06`) takes
/// the id the sub-object gives (slot 7) with `value`, the "split" HUD number (type 0x29) at scale
/// 2.5 is shown; and when the rider's flag +0x874 is set and +0x87c is not zero, the audio system
/// says its line (`ArcadeSay(audio, rider, 1)`). 0.0.
pub fn on_split_marker(c: &mut Cpu, m: u32, value: u32) -> R<FpuF32> {
    let rider = read_metrix(c, m, |x| x.rider);
    let accepts = gvcall(c, rider.wrapping_add(R_SPLIT_SUB), 0, 8, &[])?;
    if accepts == 0 {
        return Ok(FpuF32::ZERO);
    }
    let block = rd32(c, GP_BASE.wrapping_sub(LIT_MANAGER_PTR));
    let rider = read_metrix(c, m, |x| x.rider);
    let mgr = rd32(c, block.wrapping_add(0xc0));
    let id = gvcall(c, rider.wrapping_add(R_SPLIT_SUB), 0, 7, &[])?;
    let taken = gcall(c, GAME_MODE_HANDLER_V06, [mgr, id, value])?;
    if taken == 0 {
        return Ok(FpuF32::ZERO);
    }
    c.f[12] = F_2_5;
    gcall(c, SHOW_HUD_NUMBER, [m, 0x29, value, 0])?;
    let rider = read_metrix(c, m, |x| x.rider);
    let (is_human, is_local) = read_rider(c, rider, |r| (r.is_human, r.is_local));
    let say = is_human != 0 && is_local != 0;
    if say {
        let audio = gcall(c, AUDIO_GET_INSTANCE, NO_ARGS)?;
        let rider = read_metrix(c, m, |x| x.rider);
        gcall(c, AUDIO_ARCADE_SAY, [audio, rider, 1])?;
    }
    Ok(FpuF32::ZERO)
}

fn a_on_split_marker(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = on_split_marker(c, arg(c, 0), arg(c, 1));
    done_f(c, ra, r);
}

/// `float RiderMetrix_ChainUberGrind(m, int v)` (0x119958): the two counters (+0x54, +0x74) up,
/// the trick finished (`FinishTrick(m, 0, 0, 0, 0, 0)`, its float result is this function's) and
/// reset; the timers at +0x30 and +0x24 survive the reset, +0x20 and +0xc take `v`.
pub fn chain_uber_grind(c: &mut Cpu, m: u32, v: u32) -> R<FpuF32> {
    let (t30, t24) = with_metrix(c, m, |x| {
        let t = (
            FpuF32::from_f32(x.cur_trick_air_sec),
            FpuF32::from_f32(x.cur_trick_railslide_dist),
        );
        x.cur_trick_num_ubers = x.cur_trick_num_ubers.wrapping_add(1);
        x.cur_trick_num_uber_grinds = x.cur_trick_num_uber_grinds.wrapping_add(1);
        t
    });
    c.g[T0][0] = 0;
    c.g[T1][0] = 0;
    gcall(c, FINISH_TRICK, [m, 0, 0, 0])?;
    let result = FpuF32(c.f[0]);
    crate::rider_motion::call_reset_trick(c, m)?;
    with_metrix(c, m, |x| {
        x.cur_trick_air_sec = t30.to_f32();
        x.cur_trick_railslide_mode = v as i32;
        x.cur_trick_railslide_dist = t24.to_f32();
        x.init_trick_railslide_mode = v as i32;
    });
    Ok(result)
}

fn a_chain_uber_grind(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = chain_uber_grind(c, arg(c, 0), arg(c, 1));
    done_f(c, ra, r);
}

/// `float RiderMetrix_StartBoardPress(m, int kind)` (0x1199f8): +0x28 and +0x10 take `kind`, the
/// press seconds (+0x2c) are clamped at zero, the combo clock stopped (`ClearPeakA4`). 0.0.
pub fn start_board_press(c: &mut Cpu, m: u32, kind: u32) -> R<FpuF32> {
    with_metrix(c, m, |x| {
        let press = FpuF32::from_f32(x.cur_trick_press_sec);
        x.cur_trick_press_mode = kind as i32;
        x.init_trick_press_mode = kind as i32;
        x.cur_trick_press_sec = press.max(FpuF32::ZERO).to_f32();
    });
    crate::ridermetrix::call_clear_peak_a4(c, m)?;
    Ok(FpuF32::ZERO)
}

fn a_start_board_press(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = start_board_press(c, arg(c, 0), arg(c, 1));
    done_f(c, ra, r);
}

/// `float RiderMetrix_FinishBoardPress(m)` (0x119a38): like `ChainUberGrind` without the counters:
/// `FinishTrick(m, 0, 0, v, 0, flag)` with `v = +0x20` and `flag = (+0x30 >= 0)`, the trick reset,
/// then +0x30 and +0x24 restored and +0xc and +0x20 set to `v`. The result is `FinishTrick`'s.
pub fn finish_board_press(c: &mut Cpu, m: u32) -> R<FpuF32> {
    let (t30, t24, v) = read_metrix(c, m, |x| {
        (
            FpuF32::from_f32(x.cur_trick_air_sec),
            FpuF32::from_f32(x.cur_trick_railslide_dist),
            x.cur_trick_railslide_mode as u32,
        )
    });
    let flag = FpuF32::ZERO.le(t30) as u32;
    c.g[T0][0] = 0;
    c.g[T1][0] = flag as u64;
    gcall(c, FINISH_TRICK, [m, 0, 0, v])?;
    let result = FpuF32(c.f[0]);
    crate::rider_motion::call_reset_trick(c, m)?;
    with_metrix(c, m, |x| {
        x.cur_trick_air_sec = t30.to_f32();
        x.cur_trick_railslide_mode = v as i32;
        x.cur_trick_railslide_dist = t24.to_f32();
        x.init_trick_railslide_mode = v as i32;
    });
    Ok(result)
}

fn a_finish_board_press(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = finish_board_press(c, arg(c, 0));
    done_f(c, ra, r);
}

/// `float RiderMetrix_SetPressSpin(m, int kind)` (0x119ad8): +0x28 takes `kind`, then
/// `SetSpinAmount(m, +0x34 + pi)`; the result is `SetSpinAmount`'s.
pub fn set_press_spin(c: &mut Cpu, m: u32, kind: u32) -> R<FpuF32> {
    let pi = lit(c, LIT_PRESS_SPIN_ADD);
    let spin = with_metrix(c, m, |x| {
        x.cur_trick_press_mode = kind as i32;
        FpuF32::from_f32(x.cur_trick_spin_ang)
    });
    call_set_spin_amount(c, m, (spin + pi).0)?;
    Ok(FpuF32(c.f[0]))
}

fn a_set_press_spin(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = set_press_spin(c, arg(c, 0), arg(c, 1));
    done_f(c, ra, r);
}

/// `float RiderMetrix_StartHandplant(m, int kind)` (0x119bf0): the kind (+0x7c) set, the hold
/// seconds (+0x78) zero, the timer at +0x30 off (-1.0), the power (+0x14) raised by a constant,
/// the combo clock stopped. 0.0.
pub fn start_handplant(c: &mut Cpu, m: u32, kind: u32) -> R<FpuF32> {
    let step = lit(c, LIT_HANDPLANT_POWER);
    with_metrix(c, m, |x| {
        let power = FpuF32::from_f32(x.cur_trick_power);
        x.cur_trick_handplant = kind as i32;
        x.cur_trick_air_sec = FpuF32(F_NEG_1).to_f32();
        x.cur_trick_handplant_hold_sec = 0.0;
        x.cur_trick_power = (power + step).to_f32();
    });
    crate::ridermetrix::call_clear_peak_a4(c, m)?;
    Ok(FpuF32::ZERO)
}

fn a_start_handplant(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = start_handplant(c, arg(c, 0), arg(c, 1));
    done_f(c, ra, r);
}

/// `float RiderMetrix_StartSpinTrick(m, int kind)` (0x119c98): the trick is announced
/// (`AnnounceTrick(m, 0, 0, 0, 0)`); with positive power (+0x14) the spin trick starts: +0x0 takes
/// `kind`, +0x34, +0x38, +0x4, +0xc, +0x10 are cleared, +0x40 is off (-1.0), +0x8 is 1 and the
/// 0xc bytes at +0x60 are zeroed. The combo clock is stopped either way. 0.0.
pub fn start_spin_trick(c: &mut Cpu, m: u32, kind: u32) -> R<FpuF32> {
    c.g[T0][0] = 0;
    gcall(c, ANNOUNCE_TRICK, [m, 0, 0, 0])?;
    let power = FpuF32::from_f32(read_metrix(c, m, |x| x.cur_trick_power));
    if FpuF32::ZERO.lt(power) {
        with_metrix(c, m, |x| {
            x.init_trick_is_fakie = kind as i32;
            x.cur_trick_spin_ang = 0.0;
            x.cur_trick_flip_ang = 0.0;
            x.init_trick_is_pipe = 0;
            x.init_trick_railslide_mode = 0;
            x.init_trick_press_mode = 0;
            x.cur_grab_hold_sec = FpuF32(F_NEG_1).to_f32();
            x.init_trick_is_late_spin = 1;
        });
        c.lend_span(m.wrapping_add(0x60), 0xc, |c| {
            ssx3_game_libc::mem::call_ea_mem_set(c, m.wrapping_add(0x60), 0, 0xc)
        })?;
    }
    crate::ridermetrix::call_clear_peak_a4(c, m)?;
    Ok(FpuF32::ZERO)
}

fn a_start_spin_trick(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = start_spin_trick(c, arg(c, 0), arg(c, 1));
    done_f(c, ra, r);
}

/// `float RiderMetrix_OnMissionCompleted(m, int amount)` (0x11a110): the "mission" HUD number
/// (type 0x1b) at scale 1.5, then `AwardPoints(m, 4, amount)`. 0.0.
pub fn on_mission_completed(c: &mut Cpu, m: u32, amount: u32) -> R<FpuF32> {
    c.f[12] = F_1_5;
    gcall(c, SHOW_HUD_NUMBER, [m, 0x1b, amount, 0])?;
    crate::ridermetrix_7::call_award_points(c, m, 4, amount, 0)?;
    Ok(FpuF32::ZERO)
}

fn a_on_mission_completed(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = on_mission_completed(c, arg(c, 0), arg(c, 1));
    done_f(c, ra, r);
}

/// The common body of `SetSpinAmount` (+0x34, factor `.lit4` 0x7a14) and `SetFlipAmount` (+0x38,
/// 0x7a10): the old amount's `|a| * k` leaves the power (+0x14), the new one's enters, and the
/// power is kept at zero or above. The amount is stored; 0.0.
fn set_amount(c: &mut Cpu, m: u32, flip: bool, lit_off: u32, x: FpuF32) -> FpuF32 {
    let k = lit(c, lit_off);
    with_metrix(c, m, |s| {
        let amount = if flip {
            &mut s.cur_trick_flip_ang
        } else {
            &mut s.cur_trick_spin_ang
        };
        let old = FpuF32::from_f32(*amount).abs();
        *amount = x.to_f32();
        let power = FpuF32::from_f32(s.cur_trick_power);
        let old_part = old * k;
        let new_part = x.abs() * k;
        let v = (power - old_part) + new_part;
        s.cur_trick_power = v.max(FpuF32::ZERO).to_f32();
    });
    FpuF32::ZERO
}

/// `float RiderMetrix_SetSpinAmount(m, float amount)` (0x119898).
pub fn set_spin_amount(c: &mut Cpu, m: u32, x: FpuF32) -> FpuF32 {
    set_amount(c, m, false, LIT_SPIN_FACTOR, x)
}

fn a_set_spin_amount(c: &mut Cpu) {
    adapt(c, e_set_spin_amount)
}

fn e_set_spin_amount(c: &mut Cpu, a: &Args) -> Done {
    let x = a.f(0);
    Ok(Out::fpu(set_spin_amount(c, a.w(0), x)))
}

/// `float RiderMetrix_SetFlipAmount(m, float amount)` (0x1198d8).
pub fn set_flip_amount(c: &mut Cpu, m: u32, x: FpuF32) -> FpuF32 {
    set_amount(c, m, true, LIT_FLIP_FACTOR, x)
}

fn a_set_flip_amount(c: &mut Cpu) {
    adapt(c, e_set_flip_amount)
}

fn e_set_flip_amount(c: &mut Cpu, a: &Args) -> Done {
    let x = a.f(0);
    Ok(Out::fpu(set_flip_amount(c, a.w(0), x)))
}

/// `int RiderMetrix_GetTrickBonus(m)` (0x117908): `(int)(m->CurTrickStylePower * k + 5.0)` with the
/// remainder of a signed division by 10 taken off.
pub fn get_trick_bonus(c: &mut Cpu, m: u32) -> i32 {
    let power = FpuF32::from_f32(read_metrix(c, m, |x| x.cur_trick_style_power));
    let k = lit(c, LIT_BONUS_FACTOR);
    let v = (power * k + FpuF32(F_5_0)).to_i32();
    v.wrapping_sub(v.wrapping_rem(10))
}

fn a_get_trick_bonus(c: &mut Cpu) {
    adapt(c, e_get_trick_bonus)
}

fn e_get_trick_bonus(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(get_trick_bonus(c, a.w(0)) as u32))
}

/// `void Rider_UpdateTargetSpeed(rider)` (0x11b3f8): the rider's target speed (+0x2e4) from the
/// character's attribute factor and the tuning table.
///
/// `t = (attrib + 1.0) - 1.0` (the character's factor, through `BECharInt_GetAttrib0Factor`). In
/// the main state 0 the blend weights are `blend0 = tuning[index].+4` (from the manager block's
/// row table, rows of 0xb0) and `w = rider.+0x220`, else both 1.0; a `blend0` that is not above
/// zero is raised by 1.0 and picks the lower table row, else the upper (`u`). The column (0..3) is
/// picked by the speed (+0x2fc) against three bands. Two bilinear values `out[0..2]` come from
/// the 2x2 cells of `TUNING_TABLE` (columns at 8 bytes, the rows `u` and `u + 1` at 0x20, the two
/// outputs 0x60 apart). Main state 1 takes a constant as the target; otherwise the target is
/// `(t * out[1] + (1 - t) * out[0]) * scale` (times a slow-down factor when +0x320 and +0x324
/// differ and the speed is not above zero), smoothed toward the current target (+0x2e4) by one
/// of two factors (the second when the target is below it) and stored; +0x5a0 is cleared. With
/// the count at +0x2f4 above 10 and a positive speed, the stored target is at least the limit
/// at +0x30c.
pub fn update_target_speed(c: &mut Cpu, rider: u32) -> R<()> {
    let one = FpuF32::ONE;
    let zero = FpuF32::ZERO;
    let _lib = gcall(c, BE_GET_INSTANCE, NO_ARGS)?;
    let _iface = ssx3_game_be::library::call_be_library_get_interface(c, 3)?;
    let (arg1, arg2) = read_rider(c, rider, |r| (r.ai_index as u32, r.stats_index as u32));
    ssx3_game_be::rider_attributes::call_attrib0_factor(c, arg1, arg2)?;
    let attrib = FpuF32(c.f[0]);
    let tuning_index = read_rider(c, rider, |r| r.surface_type as u32);
    let block = rd32(c, GP_BASE.wrapping_sub(LIT_MANAGER_PTR));
    let module = rd32(c, block.wrapping_add(0x84));
    let rows = c.read_object::<GameModule, _>(module, |g| g.surf_prop_cache);
    let row = rows.wrapping_add((tuning_index as i32).wrapping_mul(0xb0) as u32);
    let row_index = tuning_index as i32 as usize;
    let t = (attrib + one) - one;
    crate::rider_accessors::call_get_main_state(c, rider)?;
    // The state is compared as a whole register (a 64-bit result).
    let main = c.g[V0][0];
    // The rider's fields from here on; the only stores are the cleared frame counter and the
    // target speed at the end.
    let (strength, slewed, uber_level, fakie, goofy, terminal, max_speed) =
        read_rider(c, rider, |r| {
            (
                FpuF32::from_f32(r.boost_strength),
                FpuF32::from_f32(r.slewed[4].cur),
                r.uber_level as u32,
                r.is_riding_fakie,
                r.is_goofy_stance,
                FpuF32::from_f32(r.terminal_velocity),
                FpuF32::from_f32(r.boost_max_speed),
            )
        });

    let blend0 = if main == 0 {
        // `surf_data[type].terminal_velocity` (+4); a type outside the 19 rows is read raw.
        match read_surf_prop(c, rows, |s| {
            s.surf_data.get(row_index).map(|d| d.terminal_velocity)
        }) {
            Some(v) => FpuF32::from_f32(v),
            None => rdf(c, row.wrapping_add(4)),
        }
    } else {
        one
    };
    let upper = zero.lt(blend0);
    let blend = if upper { blend0 } else { blend0 + one };
    let speed = strength;
    let l1 = lit(c, LIT_BAND_1);
    let column: u32 = if !l1.le(speed) {
        0
    } else {
        let l2 = lit(c, LIT_BAND_2);
        if !l2.le(speed) {
            1
        } else {
            let l3 = lit(c, LIT_BAND_3);
            if !speed.lt(l3) { 3 } else { 2 }
        }
    };
    let w = if main == 0 { slewed } else { one };
    let inv_w = one - w;
    let inv_blend = one - blend;
    let c_hi_w = blend * w;
    let c_hi_inv = blend * inv_w;
    let c_lo_w = inv_blend * w;
    let c_lo_inv = inv_blend * inv_w;
    let flag = upper as u32;
    let lo = TUNING_TABLE
        .wrapping_add(column << 3)
        .wrapping_add(flag << 5);
    let hi = TUNING_TABLE
        .wrapping_add(column << 3)
        .wrapping_add((flag + 1) << 5);
    let mut out = [zero; 2];
    for (i, slot) in out.iter_mut().enumerate() {
        let step = 0x60 * i as u32;
        let (a, b) = (lo.wrapping_add(step), hi.wrapping_add(step));
        let p0 = c_lo_inv * rdf(c, a);
        let p1 = c_hi_inv * rdf(c, b);
        let p2 = c_lo_w * rdf(c, a.wrapping_add(4));
        let p3 = c_hi_w * rdf(c, b.wrapping_add(4));
        *slot = ((p0 + p1) + p2) + p3;
    }

    let (result, count) = if main == 1 {
        (lit(c, LIT_TARGET_MAIN_1), uber_level)
    } else {
        let inv_t = one - t;
        let upper_part = t * out[1];
        let lower_part = inv_t * out[0];
        let scale = lit(c, LIT_TARGET_SCALE);
        let mut target = (upper_part + lower_part) * scale;
        if fakie != goofy && strength.le(zero) {
            let slow = lit(c, LIT_SLOW_FACTOR);
            target = target * slow;
        }
        let cur = terminal;
        let a = if target.lt(cur) {
            lit(c, LIT_SMOOTH_FALL)
        } else {
            lit(c, LIT_SMOOTH_KEEP)
        };
        let keep = a * cur;
        let rest = (one - a) * target;
        (rest + keep, uber_level)
    };
    let target = if (count as i32) >= 11 && zero.lt(strength) {
        max_speed.max(result)
    } else {
        result
    };
    with_rider(c, rider, |r| {
        if main != 1 {
            r.consecutive_air_frames = 0;
        }
        r.terminal_velocity = target.to_f32();
    });
    Ok(())
}

fn a_update_target_speed(c: &mut Cpu) {
    adapt(c, e_update_target_speed)
}

fn e_update_target_speed(c: &mut Cpu, a: &Args) -> Done {
    update_target_speed(c, a.w(0))?;
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, adapter, name).
/// RiderMetrix_GetTrickBonus called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_get_trick_bonus(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00117908;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_get_trick_bonus)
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
        let v = get_trick_bonus(c, x0);
        set_ret(c, v as u32);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// RiderMetrix_OnRiderReset called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_on_rider_reset(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00119368;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_on_rider_reset)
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
        let r = on_rider_reset(c, x0, x1);
        done_f(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// RiderMetrix_OnRaceFinished called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_on_race_finished(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x001193e0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_on_race_finished)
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
        let r = on_race_finished(c, x0);
        done_f(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// RiderMetrix_StartBoardPress called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_start_board_press(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x001199f8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_start_board_press)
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
        let r = start_board_press(c, x0, x1);
        done_f(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// RiderMetrix_StartHandplant called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_start_handplant(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00119bf0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_start_handplant)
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
        let r = start_handplant(c, x0, x1);
        done_f(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Rider_UpdateTargetSpeed called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_update_target_speed(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0011b3f8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_update_target_speed)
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
        let r = update_target_speed(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// RiderMetrix_OnKnockdownOpponent called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_on_knockdown_opponent(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00119400;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_on_knockdown_opponent)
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
        let r = on_knockdown_opponent(c, x0);
        done_f(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// RiderMetrix_OnSplitMarker called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_on_split_marker(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x001194c0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_on_split_marker)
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
        let r = on_split_marker(c, x0, x1);
        done_f(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// RiderMetrix_ChainUberGrind called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_chain_uber_grind(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00119958;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_chain_uber_grind)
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
        let r = chain_uber_grind(c, x0, x1);
        done_f(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// RiderMetrix_FinishBoardPress called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_finish_board_press(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00119a38;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_finish_board_press)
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
        let r = finish_board_press(c, x0);
        done_f(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// RiderMetrix_SetPressSpin called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_set_press_spin(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00119ad8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_set_press_spin)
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
        let r = set_press_spin(c, x0, x1);
        done_f(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// RiderMetrix_OnMissionCompleted called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_on_mission_completed(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0011a110;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_on_mission_completed)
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
        let r = on_mission_completed(c, x0, x1);
        done_f(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// RiderMetrix_CheckScoreMilestone called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_check_score_milestone(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
    f0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00119210;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_check_score_milestone)
    {
        c.f[12] = f0;
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3]);
    }
    let _call = ssx3_game_base::ports::Direct::enter_f(
        AT,
        [x0 as u64, x1 as u64, x2 as u64, x3 as u64, 0, 0, 0, 0],
        [f0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.f[12] = f0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let x = ssx3_game_base::ps2f::FpuF32(f0);
        let r = check_score_milestone(c, x0, x1, x2, x3, x);
        match r {
            Ok(v) => {
                set_ret(c, v as u32);
                done_void(c, ra, Ok(()));
            }
            Err(e) => done_void(c, ra, Err(e)),
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// RiderMetrix_RecordBestJump called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_record_best_jump(
    c: &mut Cpu,
    x0: u32,
    f0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00119448;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_record_best_jump)
    {
        c.f[12] = f0;
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter_f(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0], [f0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.f[12] = f0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let value = ssx3_game_base::ps2f::FpuF32(f0);
        let r = record_best_jump(c, x0, value);
        done_f(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// RiderMetrix_SetSpinAmount called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_set_spin_amount(
    c: &mut Cpu,
    x0: u32,
    f0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00119898;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_set_spin_amount)
    {
        c.f[12] = f0;
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter_f(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0], [f0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.f[12] = f0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let x = ssx3_game_base::ps2f::FpuF32(f0);
        let v = set_spin_amount(c, x0, x);
        set_fret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// RiderMetrix_SetFlipAmount called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_set_flip_amount(
    c: &mut Cpu,
    x0: u32,
    f0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x001198d8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_set_flip_amount)
    {
        c.f[12] = f0;
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter_f(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0], [f0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.f[12] = f0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let x = ssx3_game_base::ps2f::FpuF32(f0);
        let v = set_flip_amount(c, x0, x);
        set_fret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// RiderMetrix_StartSpinTrick called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_start_spin_trick(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00119c98;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_start_spin_trick)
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
        let r = start_spin_trick(c, x0, x1);
        done_f(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0011_9210,
        a_check_score_milestone,
        "RiderMetrix_CheckScoreMilestone",
    ),
    (0x0011_9368, a_on_rider_reset, "RiderMetrix_OnRiderReset"),
    (
        0x0011_93e0,
        a_on_race_finished,
        "RiderMetrix_OnRaceFinished",
    ),
    (
        0x0011_9400,
        a_on_knockdown_opponent,
        "RiderMetrix_OnKnockdownOpponent",
    ),
    (
        0x0011_9448,
        a_record_best_jump,
        "RiderMetrix_RecordBestJump",
    ),
    (0x0011_94c0, a_on_split_marker, "RiderMetrix_OnSplitMarker"),
    (
        0x0011_9958,
        a_chain_uber_grind,
        "RiderMetrix_ChainUberGrind",
    ),
    (
        0x0011_99f8,
        a_start_board_press,
        "RiderMetrix_StartBoardPress",
    ),
    (
        0x0011_9a38,
        a_finish_board_press,
        "RiderMetrix_FinishBoardPress",
    ),
    (0x0011_9ad8, a_set_press_spin, "RiderMetrix_SetPressSpin"),
    (0x0011_9bf0, a_start_handplant, "RiderMetrix_StartHandplant"),
    (
        0x0011_9c98,
        a_start_spin_trick,
        "RiderMetrix_StartSpinTrick",
    ),
    (
        0x0011_a110,
        a_on_mission_completed,
        "RiderMetrix_OnMissionCompleted",
    ),
    (
        0x0011_b3f8,
        a_update_target_speed,
        "Rider_UpdateTargetSpeed",
    ),
    (0x0011_98d8, a_set_flip_amount, "RiderMetrix_SetFlipAmount"),
    (0x0011_7908, a_get_trick_bonus, "RiderMetrix_GetTrickBonus"),
    (0x0011_9898, a_set_spin_amount, "RiderMetrix_SetSpinAmount"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use ssx3_ee_rt::cpu::sx;

    // `cRiderMetrix` offsets the fixtures write raw.
    const RM_CUR_TRICK_POWER: u32 = 0x14;
    const RM_BEST_JUMP: u32 = 0x18;
    const RM_CUR_TRICK_STYLE_POWER: u32 = 0x1c;
    const RM_SPIN_AMOUNT: u32 = 0x34;
    const RM_FLIP_AMOUNT: u32 = 0x38;
    const RM_TRICK_30: u32 = 0x30;
    const RM_CUR_PRESS_SEC: u32 = 0x2c;
    const RM_RIDER: u32 = 0x1ac;
    const RM_HUDFX: u32 = 0x1b0;
    const RM_POINTS_MULTIPLIER: u32 = 0x1c4;

    const SEEDS: u32 = 200;
    const R_FLAG_874: u32 = 0x874;
    const R_FLAG_87C: u32 = 0x87c;
    const R_TUNING_INDEX: u32 = 0x438;
    const R_SPEED: u32 = 0x2fc;
    const R_BLEND: u32 = 0x220;
    const R_TARGET_SPEED: u32 = 0x2e4;
    const R_COUNT_2F4: u32 = 0x2f4;
    const R_SPEED_LIMIT: u32 = 0x30c;
    const R_STATE_320: u32 = 0x320;
    const R_STATE_324: u32 = 0x324;
    const R_RESET_SPEED: u32 = 0x2f8;
    /// This module's gate word and magic (other modules of the crate hook the same slots).
    const GATE: u32 = DATA + 0x65c0;
    const MAGIC: u32 = 0x5e07_005c;
    /// Fixture data (`DATA+0x10000..`): the unwind index and call counter of the fakes, the
    /// per-fake call counters, their scripted answers (0x20 bytes per fake: eight words of `v0`,
    /// and eight of `f0`), the stored results.
    const UNWIND: u32 = DATA + 0x10000;
    const TOTAL: u32 = DATA + 0x10004;
    const CNT: u32 = DATA + 0x10010;
    const ANS: u32 = DATA + 0x10100;
    const ANSF: u32 = DATA + 0x10500;
    const RES: u32 = DATA + 0x10800;
    const RESF: u32 = DATA + 0x10808;
    /// The metrics object, the rider's method table, the HUD bank, the rider, the manager block,
    /// the bonus table and its index, the tuning rows.
    const M: u32 = DATA + 0x11000;
    const VT: u32 = DATA + 0x12400;
    const HUD: u32 = DATA + 0x13000;
    const RIDER: u32 = DATA + 0x15000;
    const MGR: u32 = DATA + 0x17000;
    const TBL: u32 = DATA + 0x17100;
    const IDX: u32 = DATA + 0x17300;
    const P1: u32 = DATA + 0x18000;
    const P2: u32 = DATA + 0x18200;
    const P3: u32 = DATA + 0x18400;
    /// Where a fake that unwinds leaves `pc` (not the return address).
    const UNWOUND_PC: u32 = 0xdead_ff00;

    // --- Fake callees (gated by `GATE`: the real bodies run when it is off). --------------------

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    /// A fake's answer: the call may unwind (the call number is `UNWIND`), else `v0` is word
    /// `n % 8` of the fake's scripted answers and `f0` the matching float, `n` being how often
    /// it has been called.
    fn fake_body(c: &mut Cpu, i: u32) {
        let total = c.bus.read32(TOTAL);
        c.bus.write32(TOTAL, total + 1);
        if c.bus.read32(UNWIND) == total {
            c.pc = UNWOUND_PC;
            return;
        }
        let n = c.bus.read32(CNT + 4 * i);
        c.bus.write32(CNT + 4 * i, n + 1);
        let v = c.bus.read32(ANS + 0x20 * i + 4 * (n % 8));
        c.f[0] = c.bus.read32(ANSF + 0x20 * i + 4 * (n % 8));
        answer(c, v);
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident $idx:expr;)*) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c);
                    }
                    fake_body(c, $idx);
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
        fake_get_main_state s00 OVERRIDE_0011FE98 f_0011fe98__generated 0;
        fake_show_hud_number s00 OVERRIDE_00117B88 f_00117b88__generated 1;
        fake_remove_hud_message s00 OVERRIDE_001179E0 f_001179e0__generated 2;
        fake_bank_pending_score s00 OVERRIDE_0011A7A8 f_0011a7a8__generated 3;
        fake_reset_trick s00 OVERRIDE_00117838 f_00117838__generated 4;
        fake_reset_combo s00 OVERRIDE_001175F8 f_001175f8__generated 5;
        fake_bank_combo s00 OVERRIDE_00117718 f_00117718__generated 6;
        fake_show_delayed s00 OVERRIDE_001171A8 f_001171a8__generated 7;
        fake_mode_handler s06 OVERRIDE_00238510 f_00238510__generated 8;
        fake_audio_instance s07 OVERRIDE_0028B180 f_0028b180__generated 9;
        fake_arcade_say s08 OVERRIDE_002A3CE8 f_002a3ce8__generated 10;
        fake_finish_trick s00 OVERRIDE_0011A228 f_0011a228__generated 11;
        fake_announce_trick s00 OVERRIDE_0011A168 f_0011a168__generated 12;
        fake_award_points s00 OVERRIDE_00119EF8 f_00119ef8__generated 13;
        fake_clear_peak s00 OVERRIDE_001176F8 f_001176f8__generated 14;
        fake_ea_memset s14 OVERRIDE_003E6448 f_003e6448__generated 15;
        fake_set_spin s00 OVERRIDE_00119898 f_00119898__generated 16;
        fake_be_instance s01 OVERRIDE_0014DC80 f_0014dc80__generated 17;
        fake_be_interface s01 OVERRIDE_0014DD58 f_0014dd58__generated 18;
        fake_be_attrib s01 OVERRIDE_001494C0 f_001494c0__generated 19;
    }

    /// Boundary run: a scrambled machine at `entry`, the fakes armed, then `fix`.
    fn run(typed: fn(&mut Cpu), entry: u32, seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x5e07_005c ^ entry as u64, 0);
                c.pc = entry;
                arm(c);
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// Store `v0` after the call (not when a callee unwound): the functions that return an int.
    macro_rules! store_v0 {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                let ra = c.g[RA][0] as u32;
                ($f)(c);
                if c.pc == ra {
                    let v = c.g[V0][0] as u32;
                    c.bus.write32(RES, v);
                }
            }
        };
    }

    /// Store `f0` after the call (not when a callee unwound): the functions that return a float.
    macro_rules! store_f0 {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                let ra = c.g[RA][0] as u32;
                ($f)(c);
                if c.pc == ra {
                    let v = c.f[0];
                    c.bus.write32(RESF, v);
                }
            }
        };
    }

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn seta(c: &mut Cpu, i: usize, v: u32) {
        c.g[A0 + i][0] = sx(v);
    }

    /// The scripted answers: the main state 0..2, the bonus-style ints small, the rest random
    /// words; every `f0` a float in (-2, 2).
    fn answers(c: &mut Cpu, r: &mut Rng) {
        for i in 0..20u32 {
            for n in 0..8u32 {
                let v = match i {
                    0 => r.next_u32() % 3,
                    2 | 8 => r.next_u32() % 2,
                    3 => (r.next_u32() % 200).wrapping_sub(100),
                    _ => r.next_u32(),
                };
                put32(c, ANS + 0x20 * i + 4 * n, v);
                put32(c, ANSF + 0x20 * i + 4 * n, r.f32(2.0));
            }
        }
    }

    /// The metrics object with random words, its rider, the answers; `a0 = m`.
    fn base(c: &mut Cpu, r: &mut Rng) {
        fill(c, r, M, 0x74);
        fill(c, r, RIDER, 0x300);
        answers(c, r);
        put32(c, M + RM_RIDER, RIDER);
        seta(c, 0, M);
    }

    /// Seeds divisible by `every` make the call numbered below `calls` unwind.
    fn unwinds(c: &mut Cpu, r: &mut Rng, seed: u32, every: u32, calls: u32) {
        if seed % every == 0 {
            put32(c, UNWIND, r.next_u32() % calls);
        }
    }

    fn lit_put(c: &mut Cpu, off: u32, v: u32) {
        put32(c, GAME_GP - off, v);
    }

    // `CheckScoreMilestone`: the table end (a negative threshold), a threshold above the value, a
    // threshold equal to and below it; random indices, multipliers, kinds; unwinds at the five
    // removals and the number.
    store_v0!(milestone_new, a_check_score_milestone);
    #[test]
    fn check_score_milestone_boundary() {
        run(milestone_new, 0x0011_9210, SEEDS, &|c, r, seed| {
            base(c, r);
            let n = r.next_u32() % 4;
            put32(c, IDX, n);
            for k in 0..5u32 {
                let thr = if (seed + k) % 6 == 0 {
                    (-1.0f32 - (r.next_u32() % 5) as f32).to_bits()
                } else {
                    (k as f32 * 3.0 + (r.next_u32() % 100) as f32 * 0.01).to_bits()
                };
                put32(c, TBL + 8 * k, thr);
                put32(c, TBL + 8 * k + 4, r.f32(100.0));
            }
            let thr = f32::from_bits(c.bus.read32(TBL + 8 * n));
            c.f[12] = match seed % 4 {
                0 => thr.to_bits(),
                1 => (thr + 1.0).to_bits(),
                2 => (thr - 1.0).to_bits(),
                _ => r.edge_f32(),
            };
            put32(c, M + RM_POINTS_MULTIPLIER, r.f32(3.0));
            put32(c, RES, 0);
            seta(c, 1, IDX);
            seta(c, 2, TBL);
            seta(c, 3, r.next_u32() % 0x30);
            unwinds(c, r, seed, 3, 7);
        });
    }

    // `OnRiderReset`: the flag zero and not, random pending score, speed and constants; unwinds
    // at the three calls.
    store_f0!(reset_new, a_on_rider_reset);
    #[test]
    fn on_rider_reset_boundary() {
        run(reset_new, 0x0011_9368, SEEDS, &|c, r, seed| {
            base(c, r);
            seta(c, 1, if seed % 2 == 0 { 0 } else { r.next_u32() | 1 });
            lit_put(c, LIT_RESET_FACTOR_ZERO, r.edge_f32());
            lit_put(c, LIT_RESET_FACTOR, r.edge_f32());
            put32(c, RIDER + R_RESET_SPEED, r.edge_f32());
            put32(c, RESF, 0);
            unwinds(c, r, seed, 3, 3);
        });
    }

    // `OnRaceFinished`: the combo bank, and an unwind in it.
    store_f0!(finished_new, a_on_race_finished);
    #[test]
    fn on_race_finished_boundary() {
        run(finished_new, 0x0011_93e0, SEEDS, &|c, r, seed| {
            base(c, r);
            put32(c, RESF, 0);
            unwinds(c, r, seed, 3, 1);
        });
    }

    // `OnKnockdownOpponent`: a random count, and an unwind in the HUD call.
    store_f0!(knockdown_new, a_on_knockdown_opponent);
    #[test]
    fn on_knockdown_opponent_boundary() {
        run(knockdown_new, 0x0011_9400, SEEDS, &|c, r, seed| {
            base(c, r);
            put32(c, RESF, 0);
            unwinds(c, r, seed, 3, 1);
        });
    }

    // `RecordBestJump`: no bank; a bank with the best above, below and equal to the jump, edge
    // floats; an unwind in the delayed number.
    store_f0!(jump_new, a_record_best_jump);
    #[test]
    fn record_best_jump_boundary() {
        run(jump_new, 0x0011_9448, SEEDS, &|c, r, seed| {
            base(c, r);
            put32(c, M + RM_HUDFX, if seed % 4 == 0 { 0 } else { HUD });
            let best = r.f32(50.0);
            put32(c, M + RM_BEST_JUMP, best);
            let b = f32::from_bits(best);
            c.f[12] = match seed % 5 {
                0 => (b + 1.0).to_bits(),
                1 => (b - 1.0).to_bits(),
                2 => best,
                3 => r.edge_f32(),
                _ => r.f32(80.0),
            };
            put32(c, RESF, 0);
            unwinds(c, r, seed, 4, 1);
        });
    }

    // `OnSplitMarker`: the sub-object's vtable (slots 7 and 8 point at fakes), accept and
    // refuse, the manager taking and refusing, the two rider flags in every combination;
    // unwinds at each call.
    store_f0!(split_new, a_on_split_marker);
    #[test]
    fn on_split_marker_boundary() {
        run(split_new, 0x0011_94c0, 400, &|c, r, seed| {
            base(c, r);
            put32(c, RIDER + R_SPLIT_SUB, VT);
            let d7 = (r.next_u32() as i16 & !3) as u16;
            let d8 = (r.next_u32() as i16 & !3) as u16;
            c.bus.write16(VT + 0x38, d7);
            put32(c, VT + 0x3c, REMOVE_HUD_MESSAGE);
            c.bus.write16(VT + 0x40, d8);
            put32(c, VT + 0x44, RIDER_GET_MAIN_STATE);
            put32(c, GAME_GP - LIT_MANAGER_PTR, MGR);
            put32(c, MGR + 0xc0, r.next_u32());
            let flag = |r: &mut Rng, on: bool| if on { r.next_u32() | 1 } else { 0 };
            put32(c, RIDER + R_FLAG_874, flag(r, seed & 1 != 0));
            put32(c, RIDER + R_FLAG_87C, flag(r, seed & 2 != 0));
            seta(c, 1, r.next_u32());
            put32(c, RESF, 0);
            unwinds(c, r, seed, 5, 7);
        });
    }

    // `ChainUberGrind`: random counters and timers; unwinds at `FinishTrick` and `ResetTrick`.
    store_f0!(uber_new, a_chain_uber_grind);
    #[test]
    fn chain_uber_grind_boundary() {
        run(uber_new, 0x0011_9958, SEEDS, &|c, r, seed| {
            base(c, r);
            seta(c, 1, r.next_u32());
            put32(c, RESF, 0);
            unwinds(c, r, seed, 3, 3);
        });
    }

    // `StartBoardPress`: the press seconds negative, zero and positive; an unwind in the clear.
    store_f0!(press_new, a_start_board_press);
    #[test]
    fn start_board_press_boundary() {
        run(press_new, 0x0011_99f8, SEEDS, &|c, r, seed| {
            base(c, r);
            put32(c, M + RM_CUR_PRESS_SEC, r.edge_f32());
            seta(c, 1, r.next_u32());
            put32(c, RESF, 0);
            unwinds(c, r, seed, 4, 1);
        });
    }

    // `FinishBoardPress`: the +0x30 timer negative, zero and positive (the sixth argument);
    // unwinds at both calls.
    store_f0!(finish_new, a_finish_board_press);
    #[test]
    fn finish_board_press_boundary() {
        run(finish_new, 0x0011_9a38, SEEDS, &|c, r, seed| {
            base(c, r);
            put32(c, M + RM_TRICK_30, r.edge_f32());
            put32(c, RESF, 0);
            unwinds(c, r, seed, 3, 3);
        });
    }

    // `SetPressSpin`: edge spin amounts and constants; an unwind in `SetSpinAmount`.
    store_f0!(press_spin_new, a_set_press_spin);
    #[test]
    fn set_press_spin_boundary() {
        run(press_spin_new, 0x0011_9ad8, SEEDS, &|c, r, seed| {
            base(c, r);
            put32(c, M + RM_SPIN_AMOUNT, r.edge_f32());
            lit_put(c, LIT_PRESS_SPIN_ADD, r.edge_f32());
            seta(c, 1, r.next_u32());
            put32(c, RESF, 0);
            unwinds(c, r, seed, 4, 1);
        });
    }

    // `StartHandplant`: edge powers and steps; an unwind in the clear.
    store_f0!(plant_new, a_start_handplant);
    #[test]
    fn start_handplant_boundary() {
        run(plant_new, 0x0011_9bf0, SEEDS, &|c, r, seed| {
            base(c, r);
            put32(c, M + RM_CUR_TRICK_POWER, r.edge_f32());
            lit_put(c, LIT_HANDPLANT_POWER, r.edge_f32());
            seta(c, 1, r.next_u32());
            put32(c, RESF, 0);
            unwinds(c, r, seed, 4, 1);
        });
    }

    // `StartSpinTrick`: the power negative, zero and positive (the block that starts the spin
    // and the memset only run for a positive one); unwinds at the announce, memset and clear.
    store_f0!(spin_trick_new, a_start_spin_trick);
    #[test]
    fn start_spin_trick_boundary() {
        run(spin_trick_new, 0x0011_9c98, SEEDS, &|c, r, seed| {
            base(c, r);
            let p = match seed % 3 {
                0 => r.edge_f32(),
                1 => r.f32(5.0) & 0x7fff_ffff,
                _ => 0,
            };
            put32(c, M + RM_CUR_TRICK_POWER, p);
            seta(c, 1, r.next_u32());
            put32(c, RESF, 0);
            unwinds(c, r, seed, 4, 4);
        });
    }

    // `OnMissionCompleted`: a random amount; unwinds at both calls.
    store_f0!(mission_new, a_on_mission_completed);
    #[test]
    fn on_mission_completed_boundary() {
        run(mission_new, 0x0011_a110, SEEDS, &|c, r, seed| {
            base(c, r);
            seta(c, 1, r.next_u32());
            put32(c, RESF, 0);
            unwinds(c, r, seed, 3, 2);
        });
    }

    /// `SetSpinAmount` / `SetFlipAmount`: edge amounts, powers and factors (the power kept at
    /// zero when it would go negative).
    fn amount(c: &mut Cpu, r: &mut Rng, field: u32, lit_off: u32) {
        base(c, r);
        put32(c, M + field, r.edge_f32());
        put32(c, M + RM_CUR_TRICK_POWER, r.edge_f32());
        c.f[12] = r.edge_f32();
        lit_put(c, lit_off, r.edge_f32());
        put32(c, RESF, 0);
    }

    store_f0!(spin_new, a_set_spin_amount);
    #[test]
    fn set_spin_amount_boundary() {
        run(spin_new, 0x0011_9898, SEEDS, &|c, r, _| {
            amount(c, r, RM_SPIN_AMOUNT, LIT_SPIN_FACTOR)
        });
    }

    store_f0!(flip_new, a_set_flip_amount);
    #[test]
    fn set_flip_amount_boundary() {
        run(flip_new, 0x0011_98d8, SEEDS, &|c, r, _| {
            amount(c, r, RM_FLIP_AMOUNT, LIT_FLIP_FACTOR)
        });
    }

    // `GetTrickBonus`: edge floats for the power and the factor (saturating conversions,
    // negative values, values below and above a multiple of ten).
    store_v0!(bonus_new, a_get_trick_bonus);
    #[test]
    fn get_trick_bonus_boundary() {
        run(bonus_new, 0x0011_7908, SEEDS, &|c, r, seed| {
            base(c, r);
            put32(c, M + RM_CUR_TRICK_STYLE_POWER, r.edge_f32());
            let k = match seed % 3 {
                0 => 0x461c_4000,
                1 => r.f32(20000.0),
                _ => r.edge_f32(),
            };
            lit_put(c, LIT_BONUS_FACTOR, k);
            put32(c, RES, 0);
        });
    }

    /// `Rider_UpdateTargetSpeed`: the main state 0, 1 and 2 (the first answer of the fake),
    /// the four speed columns (and a negative speed), both smoothing factors (the target above
    /// and below the current one), the slow-down (states +0x320 and +0x324 equal or not, speed
    /// not above zero), the speed limit (count above and below 10); unwinds at the four calls.
    #[test]
    fn rider_update_target_speed_boundary() {
        run(a_update_target_speed, 0x0011_b3f8, 400, &|c, r, seed| {
            base(c, r);
            put32(c, GAME_GP - LIT_MANAGER_PTR, P1);
            put32(c, P1 + 0x84, P2);
            put32(c, P2 + 0x44, P3);
            for i in 0..0x180u32 {
                put32(c, P3 + 4 * i, r.f32(2.0));
            }
            for i in 0..0x80u32 {
                put32(c, TUNING_TABLE + 4 * i, r.f32(3.0));
            }
            put32(c, RIDER + R_TUNING_INDEX, r.next_u32() % 4);
            let speed = match seed % 6 {
                0 => r.f32(5.0) | 0x8000_0000,
                _ => ((r.next_u32() % 45) as f32 + (r.next_u32() % 100) as f32 * 0.01).to_bits(),
            };
            put32(c, RIDER + R_SPEED, speed);
            lit_put(
                c,
                LIT_BAND_1,
                (5.0f32 + (r.next_u32() % 10) as f32 * 0.1).to_bits(),
            );
            lit_put(
                c,
                LIT_BAND_2,
                (15.0f32 + (r.next_u32() % 10) as f32 * 0.1).to_bits(),
            );
            lit_put(
                c,
                LIT_BAND_3,
                (30.0f32 + (r.next_u32() % 10) as f32 * 0.1).to_bits(),
            );
            lit_put(c, LIT_TARGET_MAIN_1, r.f32(30.0));
            lit_put(c, LIT_TARGET_SCALE, r.f32(2.0));
            lit_put(c, LIT_SMOOTH_KEEP, r.f32(1.0));
            lit_put(c, LIT_SMOOTH_FALL, r.f32(1.0));
            lit_put(c, LIT_SLOW_FACTOR, r.f32(1.0));
            put32(c, RIDER + R_BLEND, r.f32(1.0));
            put32(c, RIDER + R_TARGET_SPEED, r.f32(30.0));
            put32(c, RIDER + R_SPEED_LIMIT, r.f32(30.0));
            put32(c, RIDER + R_COUNT_2F4, r.next_u32() % 20);
            if seed % 2 == 0 {
                let s = c.bus.read32(RIDER + R_STATE_320);
                put32(c, RIDER + R_STATE_324, s);
            }
            unwinds(c, r, seed, 5, 4);
        });
    }
}
