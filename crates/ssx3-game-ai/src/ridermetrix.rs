//! `src/ai/ridermetrix.cpp`, native (cluster n7, list `list-n7-ai-ridermetrix-1`): the rider
//! metrics' small members and the per-frame `update`.
//!
//! Converted here: `ClearHUDMessages` (0x1173b8), `LoadState` (0x1174e8, a virtual call),
//! `SetBaseScore` (0x117520), `Reset` (0x117540), `ClearPeakA4` (0x1176f8), `UpdatePeakA4`
//! (0x117708), `GetTrickPoints` (0x117900), `GetRoundedTrickPoints` (0x117948), `FindHUDSlot`
//! (0x117a58) and `Update` (0x117c28).
//!
//! The struct offsets (`RM_*` for `cRiderMetrix`, `R_*` for the rider fields it reads, `HUDFX_*`
//! for the 0x9c-byte `cHUDFX` slots), the `.lit4` offsets (`LIT_*`, relative to `gp`), the
//! addresses of the guest functions called and the little helpers (`rd32`, `wrf`, `lit`, `rdq`,
//! `vlength`, `rate_step_60`, `smoothing_60`) are `pub` so that later lists of this unit copy them.
//!
//! Floats: the FPU arithmetic goes through [`FpuF32`] in the old operation order (it reaches
//! RAM, a branch or a call argument); the rider speed is the VU0 macro sequence (`vmul`,
//! `adda` / `madda` / `madd` with `vf6.x = 1`, `vsqrt`) lane by lane through [`VuF32`].
//!
//! The game rate (`ssx3_game_base::tick`): the hand-written port converted two things in
//! `Update`, kept here and bit-exact at 60: the grab hold's power per tick (`+0x3c`, an amount per
//! tick: `x * 60 / rate`) and the smoothing of the average speed (`avg = avg * 0.9 + speed * 0.1`
//! becomes `a' = 1 - 0.9^(60/rate)`).
//!
//! Registers of the old bodies that are not outputs are not reproduced (FCC, FPU scratch,
//! the quadword the old `Update` copied to its stack, the VU0 accumulator), nor are cycle
//! charges and the event check at loop back-edges. Argument registers the old bodies left
//! stale for callees that take fewer arguments are not passed (the callee does not read them);
//! every register that carries a real value is (`LoadState` hands `obj` on in `a3`).
//! Kernel services: none.

use crate::abi::{arg, farg, ret, set_fret, set_ret};
use crate::call::{gcall, gvcall, Unwound};
use crate::ps2f::{FpuF32, VuF32};
use ssx3_core::detmath;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;
use ssx3_game_base::tick;

pub type R<T> = Result<T, Unwound>;

pub const NO_ARGS: [u32; 0] = [];

/// The value of `gp` the game runs with: `.lit4` constants are at `gp - off`.
pub const GP_BASE: u32 = 0x004a_30f0;

// --- `cRiderMetrix` (size 0x1cc; `include/ai/ridermetrix.h`). ---------------------------------

/// `CurTrickPower` (float): the running trick score.
pub const RM_CUR_TRICK_POWER: u32 = 0x14;
/// `CurTrickStylePower` (float).
pub const RM_CUR_TRICK_STYLE_POWER: u32 = 0x1c;
/// `CurTrickRailslideDist` (float, negative when no rail slide runs).
pub const RM_CUR_RAILSLIDE_DIST: u32 = 0x24;
/// `CurTrickPressSec` (float, negative when no press runs).
pub const RM_CUR_PRESS_SEC: u32 = 0x2c;
/// `CurTrickAirSec` (float, negative when not in the air).
pub const RM_CUR_AIR_SEC: u32 = 0x30;
/// `CurGrabPowerPerTick` (float): power added per tick while a grab is held.
pub const RM_CUR_GRAB_POWER_PER_TICK: u32 = 0x3c;
/// `CurGrabHoldSec` (float, negative when no grab is held).
pub const RM_CUR_GRAB_HOLD_SEC: u32 = 0x40;
/// `CurTrickUberGrindHoldSec` (float).
pub const RM_CUR_UBER_GRIND_HOLD_SEC: u32 = 0x6c;
/// `CurTrickHandplantHoldSec` (float).
pub const RM_CUR_HANDPLANT_HOLD_SEC: u32 = 0x78;
/// `CurTrickBonusPoints` (int).
pub const RM_CUR_TRICK_BONUS_POINTS: u32 = 0x84;
/// `CurTrickBigAirBonusLevel` (int; the index `CheckScoreMilestone` advances).
pub const RM_CUR_BIG_AIR_BONUS_LEVEL: u32 = 0x88;
/// `CurTrickLongGrabBonusLevel`.
pub const RM_CUR_LONG_GRAB_BONUS_LEVEL: u32 = 0x8c;
/// `CurTrickLongPressBonusLevel`.
pub const RM_CUR_LONG_PRESS_BONUS_LEVEL: u32 = 0x90;
/// `CurTrickLongPlantBonusLevel`.
pub const RM_CUR_LONG_PLANT_BONUS_LEVEL: u32 = 0x94;
/// `CurTrickLongRailBonusLevel`.
pub const RM_CUR_LONG_RAIL_BONUS_LEVEL: u32 = 0x98;
/// `NumCombos`, `ComboPoints`.
pub const RM_NUM_COMBOS: u32 = 0x9c;
pub const RM_COMBO_POINTS: u32 = 0xa0;
/// `ComboResetDelay` (float seconds, -1.0 when the combo clock is off).
pub const RM_COMBO_RESET_DELAY: u32 = 0xa4;
/// `TrickHistory` (10 entries of 8 bytes) and its cursor.
pub const RM_TRICK_HISTORY: u32 = 0xa8;
pub const RM_TRICK_HISTORY_PTR: u32 = 0xf8;
/// `Totals.MaxSpeedCPS`, `Totals.MaxAvgSpeedCPS`, `Totals.SumSpeedCPS`, `Totals.SumTick`
/// (floats; `Totals` starts at 0xfc).
pub const RM_TOTAL_MAX_SPEED: u32 = 0x15c;
pub const RM_TOTAL_MAX_AVG_SPEED: u32 = 0x160;
pub const RM_TOTAL_SUM_SPEED: u32 = 0x164;
pub const RM_TOTAL_SUM_TICK: u32 = 0x168;
/// The running points total (`Totals`, reset to `mPointsTotalInitial`).
pub const RM_POINTS_TOTAL: u32 = 0x198;
/// `CurAvgSpeedCPS` (float).
pub const RM_CUR_AVG_SPEED: u32 = 0x1a8;
/// `Rider` (the owning `cRider*`).
pub const RM_RIDER: u32 = 0x1ac;
/// `HUDfx` (array of `cHUDFX`, 0 without a view) and `NumHUDfx`.
pub const RM_HUDFX: u32 = 0x1b0;
pub const RM_NUM_HUDFX: u32 = 0x1b4;
/// `ActiveFXListCache` (8 bytes) and `IsActiveFXListCacheInvalid`.
pub const RM_ACTIVE_FX_CACHE: u32 = 0x1b8;
pub const RM_ACTIVE_FX_CACHE_STALE: u32 = 0x1c0;
/// `mPointsMultiplier` (float) and `mPointsTotalInitial` (int).
pub const RM_POINTS_MULTIPLIER: u32 = 0x1c4;
pub const RM_POINTS_TOTAL_INITIAL: u32 = 0x1c8;

// --- `cHUDFX` slots (size 0x9c). --------------------------------------------------------------

pub const HUDFX_SIZE: u32 = 0x9c;
/// `ID == 0x34` marks a free slot.
pub const HUDFX_FREE: u32 = 0x34;
pub const HUDFX_MAX_DECAY: u32 = 4;
pub const HUDFX_CUR_DECAY: u32 = 8;
/// A type below 34 is its own slot index; a type of 34 and up takes a slot from the dynamic
/// ones, which start at index 35.
pub const HUDFX_FIRST_DYNAMIC: i32 = 35;

// --- The rider fields `Update` reads. ---------------------------------------------------------

/// The quadword whose z lane (word 2) is `Rider->mMatrix.row[2].z`.
pub const R_MATRIX_ROW2: u32 = 0x1c0;
/// `mVelocity` (a quadword).
pub const R_VELOCITY: u32 = 0x1e0;
/// `mTimeScale` (float).
pub const R_TIME_SCALE: u32 = 0x300;

// --- `.lit4` constants (`gp - off`). -----------------------------------------------------------

/// 1/60 (the tick step; follows the game rate).
pub const LIT_DT_SCALE: u32 = 0x7b00;
/// `GetRoundedTrickPoints`' factor.
pub const LIT_ROUND_FACTOR: u32 = 0x7b08;
/// Rail slide: power per unit of distance, style power per unit of distance while upside down.
pub const LIT_RAIL_POWER: u32 = 0x7afc;
pub const LIT_RAIL_STYLE_POWER: u32 = 0x7af8;
/// Press, uber grind and handplant power per second.
pub const LIT_PRESS_POWER: u32 = 0x7af4;
pub const LIT_UBER_GRIND_POWER: u32 = 0x7af0;
pub const LIT_PLANT_POWER: u32 = 0x7aec;
/// The average speed's kept share (0.9) and new share (0.1).
pub const LIT_SPEED_KEEP: u32 = 0x7ae8;
pub const LIT_SPEED_NEW: u32 = 0x7ae4;

// --- The bonus tables `RiderMetrix_CheckScoreMilestone` walks, and their kinds. -----------------

pub const TABLE_BIG_AIR: u32 = 0x0045_9e00;
pub const TABLE_LONG_GRAB: u32 = 0x0045_9e20;
pub const TABLE_LONG_PRESS: u32 = 0x0045_9e40;
pub const TABLE_LONG_PLANT: u32 = 0x0045_9f08;
pub const TABLE_LONG_RAIL: u32 = 0x0045_9f68;
pub const KIND_BIG_AIR: u32 = 0x1c;
pub const KIND_LONG_RAIL: u32 = 0x1d;
pub const KIND_LONG_PRESS: u32 = 0x1e;
pub const KIND_LONG_PLANT: u32 = 0x1f;
pub const KIND_LONG_GRAB: u32 = 0x20;

// --- Guest functions still called by address. --------------------------------------------------

/// `RiderMetrix_ResetStats(m)`.
pub const RESET_STATS: u32 = 0x0011_75b8;
/// `RiderMetrix_ClearHUDMessages(m)` (this unit, called by address like any override).
pub const CLEAR_HUD_MESSAGES: u32 = 0x0011_73b8;
/// `RiderMetrix_ResetTrick(m)`, `RiderMetrix_ResetCombo(m)`.
pub const RESET_TRICK: u32 = 0x0011_7838;
pub const RESET_COMBO: u32 = 0x0011_75f8;
/// `RiderMetrix_BankCombo(m)`.
pub const BANK_COMBO: u32 = 0x0011_7718;
/// `RiderMetrix_UpdateTrickHUD(m)`.
pub const UPDATE_TRICK_HUD: u32 = 0x0011_7fe0;
/// `int RiderMetrix_CheckScoreMilestone(m, int *index, table, kind)` with the value in `f12`.
pub const CHECK_SCORE_MILESTONE: u32 = 0x0011_9210;
/// `cHUDFX_Update(slot)`.
pub const HUDFX_UPDATE: u32 = 0x0011_6fb8;
/// `Rider_GetMainState(rider)`, `Rider_GetSubState(rider)`.
pub const RIDER_GET_MAIN_STATE: u32 = 0x0011_fe98;
pub const RIDER_GET_SUB_STATE: u32 = 0x0011_fee8;
/// `EA_MemSet(dst, value, size)` (`Reset`'s) and libc `memset` (`Update`'s).
pub const EA_MEMSET: u32 = 0x003e_6448;
pub const MEMSET: u32 = 0x0041_6210;
/// `SSXAudioSystem_GetInstance()` and `SSXAudioSystem_SetPlayerTrickScore(audio, rider, f12)`.
pub const AUDIO_GET_INSTANCE: u32 = 0x0028_b180;
pub const AUDIO_SET_PLAYER_TRICK_SCORE: u32 = 0x0029_0f58;

/// The word `LoadState` hands the method of `obj` in `a2` (0x1ac, the rider's offset).
pub const LOAD_STATE_FIELD: u32 = 0x1ac;
/// The vtable slot (`{ i16 delta; i16; u32 fn }`, index 2) `LoadState` calls.
pub const LOAD_STATE_SLOT: u32 = 2;

// --- Memory and float helpers. -----------------------------------------------------------------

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

/// Four VU lanes (x, y, z, w).
pub type V4 = [VuF32; 4];

/// A quadword (`lq` / `lqc2`: the low four address bits are ignored).
pub fn rdq(c: &mut Cpu, a: u32) -> V4 {
    let q = c.bus.read128(a);
    [
        VuF32(q as u32),
        VuF32((q >> 32) as u32),
        VuF32((q >> 64) as u32),
        VuF32((q >> 96) as u32),
    ]
}

/// The four-lane dot product the old body builds in `vf4.x`: `vmul`, then `adda.x` (lane x
/// plus lane y), `madda.x` and `madd.x` with `vf6.x = 1` (plus lane z, plus lane w).
pub fn vdot(a: V4, b: V4) -> VuF32 {
    let p = [a[0] * b[0], a[1] * b[1], a[2] * b[2], a[3] * b[3]];
    let acc = p[0] + p[1];
    let acc = VuF32::madd(acc, VuF32::ONE, p[2]);
    VuF32::madd(acc, VuF32::ONE, p[3])
}

/// `sqrt(dot(a, a))` through the VU's `vsqrt` (Q), moved on with `cfc2` / `mtc1`.
pub fn vlength(a: V4) -> FpuF32 {
    FpuF32(VuF32::sqrt(vdot(a, a)).0)
}

/// An amount per 60 Hz tick as the amount per tick at the game's rate (`x * 60 / rate`); the
/// value itself at 60.
pub fn rate_step_60(c: &mut Cpu, x: FpuF32) -> FpuF32 {
    let hz = tick::rate(c);
    if hz == 60 {
        x
    } else {
        x * FpuF32::from_f32(60.0f32 / hz as f32)
    }
}

/// A per-60-Hz-tick smoothing factor `a` of `x += (t - x) * a` as the factor for the game's
/// rate, `1 - (1 - a)^(60/rate)`; `a` itself at 60.
pub fn smoothing_60(c: &mut Cpu, a: FpuF32) -> FpuF32 {
    let hz = tick::rate(c);
    if hz == 60 {
        a
    } else {
        let a = a.to_f32();
        FpuF32::from_f32(1.0 - detmath::powf(1.0 - a, 60.0 / hz as f32))
    }
}

/// Return from a void function that made calls: they clobbered `ra`; a callee that unwound
/// (`pc` elsewhere) is left as it is.
pub fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

// --- The functions. ----------------------------------------------------------------------------

/// `void RiderMetrix_ClearHUDMessages(RiderMetrix* m)` (0x1173b8): marks every slot of the HUD
/// bank free (`ID = 0x34`); nothing without a bank or with no slots. The bank pointer and the
/// count are read again each round, as the old body did.
pub fn clear_hud_messages(c: &mut Cpu, m: u32) {
    if rd32(c, m + RM_HUDFX) == 0 {
        return;
    }
    if (rd32(c, m + RM_NUM_HUDFX) as i32) <= 0 {
        return;
    }
    let mut i: i32 = 0;
    let mut off: u32 = 0;
    loop {
        let bank = rd32(c, m + RM_HUDFX);
        i = i.wrapping_add(1);
        wr32(c, bank.wrapping_add(off), HUDFX_FREE);
        let n = rd32(c, m + RM_NUM_HUDFX) as i32;
        off = off.wrapping_add(HUDFX_SIZE);
        if i >= n {
            break;
        }
    }
}

fn a_clear_hud_messages(c: &mut Cpu) {
    clear_hud_messages(c, arg(c, 0));
    ret(c);
}

/// `void RiderMetrix_LoadState(RiderMetrix* m, Object* obj)` (0x1174e8): the method in slot 2 of
/// `obj`'s vtable, called as `slot(obj + delta, m, 0x1ac)` with `obj` still in `a3`.
pub fn load_state(c: &mut Cpu, m: u32, obj: u32) -> R<()> {
    gvcall(c, obj, 0, LOAD_STATE_SLOT, &[m, LOAD_STATE_FIELD, obj])?;
    Ok(())
}

fn a_load_state(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = load_state(c, arg(c, 0), arg(c, 1));
    done_void(c, ra, r);
}

/// `void RiderMetrix_SetBaseScore(RiderMetrix* m, int base)` (0x117520): the total follows the
/// change of the initial points.
pub fn set_base_score(c: &mut Cpu, m: u32, base: u32) {
    let old = rd32(c, m + RM_POINTS_TOTAL_INITIAL);
    let total = rd32(c, m + RM_POINTS_TOTAL);
    let delta = base.wrapping_sub(old);
    wr32(c, m + RM_POINTS_TOTAL_INITIAL, base);
    wr32(c, m + RM_POINTS_TOTAL, total.wrapping_add(delta));
}

fn a_set_base_score(c: &mut Cpu) {
    set_base_score(c, arg(c, 0), arg(c, 1));
    ret(c);
}

/// `void RiderMetrix_Reset(RiderMetrix* m)` (0x117540): totals, HUD messages, the trick history
/// (80 bytes at +0xa8, cursor +0xf8), the current trick, the combo, the smoothed speed, the
/// combo clock (-1.0) and the effect cache (8 bytes at +0x1b8, stale flag +0x1c0).
pub fn reset(c: &mut Cpu, m: u32) -> R<()> {
    gcall(c, RESET_STATS, [m])?;
    gcall(c, CLEAR_HUD_MESSAGES, [m])?;
    gcall(c, EA_MEMSET, [m + RM_TRICK_HISTORY, 0, 0x50])?;
    wr32(c, m + RM_TRICK_HISTORY_PTR, 0);
    gcall(c, RESET_TRICK, [m])?;
    gcall(c, RESET_COMBO, [m])?;
    wr32(c, m + RM_CUR_AVG_SPEED, 0);
    wrf(c, m + RM_COMBO_RESET_DELAY, FpuF32(0xbf80_0000));
    gcall(c, EA_MEMSET, [m + RM_ACTIVE_FX_CACHE, 0, 8])?;
    wr32(c, m + RM_ACTIVE_FX_CACHE_STALE, 1);
    Ok(())
}

fn a_reset(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = reset(c, arg(c, 0));
    done_void(c, ra, r);
}

/// `void RiderMetrix_ClearPeakA4(RiderMetrix* m)` (0x1176f8): the combo clock at +0xa4 off (-1.0).
pub fn clear_peak_a4(c: &mut Cpu, m: u32) {
    wrf(c, m + RM_COMBO_RESET_DELAY, FpuF32(0xbf80_0000));
}

fn a_clear_peak_a4(c: &mut Cpu) {
    clear_peak_a4(c, arg(c, 0));
    ret(c);
}

/// `void RiderMetrix_UpdatePeakA4(RiderMetrix* m, float seconds)` (0x117708): the combo clock
/// at +0xa4 becomes the larger of itself and `seconds` (`f12`).
pub fn update_peak_a4(c: &mut Cpu, m: u32, seconds: FpuF32) {
    let cur = rdf(c, m + RM_COMBO_RESET_DELAY);
    wrf(c, m + RM_COMBO_RESET_DELAY, cur.max(seconds));
}

fn a_update_peak_a4(c: &mut Cpu) {
    let seconds = farg(c, 0);
    update_peak_a4(c, arg(c, 0), seconds);
    ret(c);
}

/// `float RiderMetrix_GetTrickPoints(RiderMetrix* m)` (0x117900): `CurTrickPower`.
pub fn get_trick_points(c: &mut Cpu, m: u32) -> FpuF32 {
    rdf(c, m + RM_CUR_TRICK_POWER)
}

fn a_get_trick_points(c: &mut Cpu) {
    let v = get_trick_points(c, arg(c, 0));
    set_fret(c, v);
    ret(c);
}

/// `int RiderMetrix_GetRoundedTrickPoints(RiderMetrix* m)` (0x117948): `(int)(multiplier *
/// power * k + 5.0)` (the multiplier at +0x1c4, the power at +0x14, `k` from `.lit4`) with the
/// remainder of a signed division by 10 taken off.
pub fn get_rounded_trick_points(c: &mut Cpu, m: u32) -> i32 {
    let power = rdf(c, m + RM_CUR_TRICK_POWER);
    let multiplier = rdf(c, m + RM_POINTS_MULTIPLIER);
    let k = lit(c, LIT_ROUND_FACTOR);
    let biased = multiplier * power * k + FpuF32(0x40a0_0000);
    let v = biased.to_i32();
    v.wrapping_sub(v.wrapping_rem(10))
}

fn a_get_rounded_trick_points(c: &mut Cpu) {
    let v = get_rounded_trick_points(c, arg(c, 0));
    set_ret(c, v as u32);
    ret(c);
}

/// `int RiderMetrix_FindHUDSlot(RiderMetrix* m, int type)` (0x117a58): a type below 34 is its own
/// slot. Otherwise the first free slot from index 35 on; with none free, the slot whose
/// `CurDecay / MaxDecay` is smallest below 1.0 (the one closest to expiring), or -1.
pub fn find_hud_slot(c: &mut Cpu, m: u32, ty: i32) -> i32 {
    if ty < 34 {
        return ty;
    }
    let count = rd32(c, m + RM_NUM_HUDFX) as i32;
    let mut best = FpuF32::ONE;
    let mut found: i32 = -1;
    if HUDFX_FIRST_DYNAMIC < count {
        let bank = rd32(c, m + RM_HUDFX);
        let mut slot = bank.wrapping_add(HUDFX_FIRST_DYNAMIC as u32 * HUDFX_SIZE);
        let mut i = HUDFX_FIRST_DYNAMIC;
        loop {
            if rd32(c, slot) == HUDFX_FREE {
                return i;
            }
            let ratio = rdf(c, slot + HUDFX_CUR_DECAY).div(rdf(c, slot + HUDFX_MAX_DECAY));
            if ratio.lt(best) {
                best = ratio;
                found = i;
            }
            i += 1;
            slot = slot.wrapping_add(HUDFX_SIZE);
            if i >= count {
                break;
            }
        }
    }
    found
}

fn a_find_hud_slot(c: &mut Cpu) {
    let v = find_hud_slot(c, arg(c, 0), arg(c, 1) as i32);
    set_ret(c, v as u32);
    ret(c);
}

/// `m->CurTrickBonusPoints += bonus` (the value `CheckScoreMilestone` returned).
fn add_bonus(c: &mut Cpu, m: u32, bonus: u32) {
    let v = rd32(c, m + RM_CUR_TRICK_BONUS_POINTS);
    wr32(c, m + RM_CUR_TRICK_BONUS_POINTS, v.wrapping_add(bonus));
}

/// A running timer at `m + timer` (its value `t` read, non-negative): `t += dt`, power `+= dt *
/// rate`, then the milestone check on the timer (`CheckScoreMilestone(m, m + slot, table,
/// kind)` with the timer in `f12`) and its bonus into `+0x84`. The press and handplant blocks.
#[allow(clippy::too_many_arguments)]
fn timed_milestone(
    c: &mut Cpu,
    m: u32,
    timer: u32,
    t: FpuF32,
    dt: FpuF32,
    rate_off: u32,
    table: u32,
    slot: u32,
    kind: u32,
) -> R<()> {
    let rate = lit(c, rate_off);
    let t = t + dt;
    let power = rdf(c, m + RM_CUR_TRICK_POWER);
    let inc = dt * rate;
    wrf(c, m + timer, t);
    wrf(c, m + RM_CUR_TRICK_POWER, power + inc);
    c.f[12] = t.0;
    let bonus = gcall(c, CHECK_SCORE_MILESTONE, [m, m + slot, table, kind])?;
    add_bonus(c, m, bonus);
    Ok(())
}

/// `void RiderMetrix_Update(RiderMetrix* m)` (0x117c28): the per-frame scoring of the rider at
/// `+0x1ac`. With `dt = rider.mTimeScale * 1/60` and the rider's speed (the length of its
/// velocity): the combo clock `+0xa4` runs down unless the rider is in a main state or sub-state
/// 1 (`BankCombo` at expiry); the running timers (`+0x30` air, `+0x40` grab, `+0x24` rail slide,
/// `+0x2c` press, `+0x6c` uber grind, `+0x78` handplant) advance while non-negative, feed the
/// power `+0x14` and (but the uber grind) report their bonus level (`CheckScoreMilestone`);
/// the smoothed speed and the totals; the trick HUD, every HUD slot's `Update`, the effect
/// cache cleared; the power goes to the audio system.
pub fn update(c: &mut Cpu, m: u32) -> R<()> {
    let dt_scale = lit(c, LIT_DT_SCALE);
    let rider = rd32(c, m + RM_RIDER);
    let bank = rdf(c, m + RM_COMBO_RESET_DELAY);
    let velocity = rdq(c, rider.wrapping_add(R_VELOCITY));
    let speed = vlength(velocity);
    let frame_dt = rdf(c, rider.wrapping_add(R_TIME_SCALE));
    let zero = FpuF32::ZERO;
    let dt = frame_dt * dt_scale;

    // The combo clock.
    if zero.le(bank) {
        let main = gcall(c, RIDER_GET_MAIN_STATE, [rider])?;
        if main == 0 {
            let r = rd32(c, m + RM_RIDER);
            let sub = gcall(c, RIDER_GET_SUB_STATE, [r])?;
            if sub != 1 {
                let left = rdf(c, m + RM_COMBO_RESET_DELAY) - dt;
                wrf(c, m + RM_COMBO_RESET_DELAY, left);
                if left.le(zero) {
                    gcall(c, BANK_COMBO, [m])?;
                }
            }
        }
    }

    // Air time.
    let air = rdf(c, m + RM_CUR_AIR_SEC);
    if zero.le(air) {
        let air = air + dt;
        wrf(c, m + RM_CUR_AIR_SEC, air);
        c.f[12] = air.0;
        let bonus = gcall(
            c,
            CHECK_SCORE_MILESTONE,
            [
                m,
                m + RM_CUR_BIG_AIR_BONUS_LEVEL,
                TABLE_BIG_AIR,
                KIND_BIG_AIR,
            ],
        )?;
        add_bonus(c, m, bonus);
    }

    // Grab hold: the power per tick (an amount per tick, converted for the game rate).
    let t = rdf(c, m + RM_CUR_GRAB_HOLD_SEC);
    if zero.le(t) {
        let power = rdf(c, m + RM_CUR_TRICK_POWER);
        let t = t + dt;
        let per_tick = rdf(c, m + RM_CUR_GRAB_POWER_PER_TICK);
        let per_tick = rate_step_60(c, per_tick);
        wrf(c, m + RM_CUR_GRAB_HOLD_SEC, t);
        wrf(c, m + RM_CUR_TRICK_POWER, power + per_tick);
        c.f[12] = t.0;
        let bonus = gcall(
            c,
            CHECK_SCORE_MILESTONE,
            [
                m,
                m + RM_CUR_LONG_GRAB_BONUS_LEVEL,
                TABLE_LONG_GRAB,
                KIND_LONG_GRAB,
            ],
        )?;
        add_bonus(c, m, bonus);
    }

    // Rail slide: distance (speed * dt), power per unit of distance, style power while the
    // rider's matrix row 2 points down.
    let t = rdf(c, m + RM_CUR_RAILSLIDE_DIST);
    if zero.le(t) {
        let step = speed * dt;
        let rate = lit(c, LIT_RAIL_POWER);
        let power = rdf(c, m + RM_CUR_TRICK_POWER);
        let rider = rd32(c, m + RM_RIDER);
        let inc = step * rate;
        let t = t + step;
        let power = power + inc;
        wrf(c, m + RM_CUR_RAILSLIDE_DIST, t);
        wrf(c, m + RM_CUR_TRICK_POWER, power);
        // The z lane of the quadword at rider + 0x1c0.
        let row = rider.wrapping_add(R_MATRIX_ROW2) & !15;
        let up_z = rdf(c, row + 8);
        if up_z.lt(zero) {
            let style_rate = lit(c, LIT_RAIL_STYLE_POWER);
            let style = rdf(c, m + RM_CUR_TRICK_STYLE_POWER);
            let style_inc = step * style_rate;
            wrf(c, m + RM_CUR_TRICK_STYLE_POWER, style + style_inc);
        }
        let dist = rdf(c, m + RM_CUR_RAILSLIDE_DIST);
        c.f[12] = dist.0;
        let bonus = gcall(
            c,
            CHECK_SCORE_MILESTONE,
            [
                m,
                m + RM_CUR_LONG_RAIL_BONUS_LEVEL,
                TABLE_LONG_RAIL,
                KIND_LONG_RAIL,
            ],
        )?;
        add_bonus(c, m, bonus);
    }

    // Press.
    let t = rdf(c, m + RM_CUR_PRESS_SEC);
    if zero.le(t) {
        timed_milestone(
            c,
            m,
            RM_CUR_PRESS_SEC,
            t,
            dt,
            LIT_PRESS_POWER,
            TABLE_LONG_PRESS,
            RM_CUR_LONG_PRESS_BONUS_LEVEL,
            KIND_LONG_PRESS,
        )?;
    }

    // Uber grind: time and power only.
    let t = rdf(c, m + RM_CUR_UBER_GRIND_HOLD_SEC);
    if zero.le(t) {
        let rate = lit(c, LIT_UBER_GRIND_POWER);
        let t = t + dt;
        let power = rdf(c, m + RM_CUR_TRICK_POWER);
        let inc = dt * rate;
        wrf(c, m + RM_CUR_UBER_GRIND_HOLD_SEC, t);
        wrf(c, m + RM_CUR_TRICK_POWER, power + inc);
    }

    // Handplant.
    let t = rdf(c, m + RM_CUR_HANDPLANT_HOLD_SEC);
    if zero.le(t) {
        timed_milestone(
            c,
            m,
            RM_CUR_HANDPLANT_HOLD_SEC,
            t,
            dt,
            LIT_PLANT_POWER,
            TABLE_LONG_PLANT,
            RM_CUR_LONG_PLANT_BONUS_LEVEL,
            KIND_LONG_PLANT,
        )?;
    }

    // The smoothed speed (`avg = avg * 0.9 + speed * 0.1` per tick: a smoothing filter, so at
    // another rate both shares follow from `a' = smoothing_60(a)`) and the totals.
    let avg = rdf(c, m + RM_CUR_AVG_SPEED);
    let keep = lit(c, LIT_SPEED_KEEP);
    let new = lit(c, LIT_SPEED_NEW);
    let (keep, new) = if tick::rate(c) == 60 {
        (keep, new)
    } else {
        let a = smoothing_60(c, new);
        (FpuF32::ONE - a, a)
    };
    let avg = avg * keep;
    let sum = rdf(c, m + RM_TOTAL_SUM_SPEED);
    let add = speed * new;
    let ticks = rdf(c, m + RM_TOTAL_SUM_TICK);
    let sum = sum + speed;
    let max_avg = rdf(c, m + RM_TOTAL_MAX_AVG_SPEED);
    let avg = avg + add;
    let ticks = ticks + FpuF32::ONE;
    wrf(c, m + RM_TOTAL_SUM_SPEED, sum);
    wrf(c, m + RM_CUR_AVG_SPEED, avg);
    wrf(c, m + RM_TOTAL_SUM_TICK, ticks);
    if max_avg.lt(avg) {
        wrf(c, m + RM_TOTAL_MAX_AVG_SPEED, avg);
    }
    let max_speed = rdf(c, m + RM_TOTAL_MAX_SPEED);
    if max_speed.lt(speed) {
        wrf(c, m + RM_TOTAL_MAX_SPEED, speed);
    }

    // The HUD: the trick HUD, then every message slot (the bank and the count are read each
    // round).
    gcall(c, UPDATE_TRICK_HUD, [m])?;
    if rd32(c, m + RM_HUDFX) != 0 && (rd32(c, m + RM_NUM_HUDFX) as i32) > 0 {
        let mut i: i32 = 0;
        let mut off: u32 = 0;
        loop {
            let bank = rd32(c, m + RM_HUDFX);
            i = i.wrapping_add(1);
            gcall(c, HUDFX_UPDATE, [bank.wrapping_add(off)])?;
            let n = rd32(c, m + RM_NUM_HUDFX) as i32;
            off = off.wrapping_add(HUDFX_SIZE);
            if i >= n {
                break;
            }
        }
    }

    // The effect cache is stale; the power goes to the audio system.
    gcall(c, MEMSET, [m + RM_ACTIVE_FX_CACHE, 0, 8])?;
    wr32(c, m + RM_ACTIVE_FX_CACHE_STALE, 1);
    let audio = gcall(c, AUDIO_GET_INSTANCE, NO_ARGS)?;
    c.f[12] = rd32(c, m + RM_CUR_TRICK_POWER);
    let rider = rd32(c, m + RM_RIDER);
    gcall(c, AUDIO_SET_PLAYER_TRICK_SCORE, [audio, rider])?;
    Ok(())
}

fn a_update(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = update(c, arg(c, 0));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0011_73b8,
        a_clear_hud_messages,
        "RiderMetrix_ClearHUDMessages",
    ),
    (0x0011_74e8, a_load_state, "RiderMetrix_LoadState"),
    (0x0011_7520, a_set_base_score, "RiderMetrix_SetBaseScore"),
    (0x0011_7540, a_reset, "RiderMetrix_Reset"),
    (0x0011_76f8, a_clear_peak_a4, "RiderMetrix_ClearPeakA4"),
    (0x0011_7708, a_update_peak_a4, "RiderMetrix_UpdatePeakA4"),
    (
        0x0011_7900,
        a_get_trick_points,
        "RiderMetrix_GetTrickPoints",
    ),
    (
        0x0011_7948,
        a_get_rounded_trick_points,
        "RiderMetrix_GetRoundedTrickPoints",
    ),
    (0x0011_7a58, a_find_hud_slot, "RiderMetrix_FindHUDSlot"),
    (0x0011_7c28, a_update, "RiderMetrix_Update"),
];

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA, GAME_GP};
    use ssx3_ee_rt::cpu::sx;

    const SEEDS: u32 = 200;
    /// This module's gate word and magic (other modules of the crate hook the same slots).
    const GATE: u32 = DATA + 0x6040;
    const MAGIC: u32 = 0x5e07_0004;
    /// Fixture data (`DATA+0x10000..`): the unwind index and call counter of the fakes, the
    /// per-fake call counters, their scripted answers (0x20 bytes per fake: eight words), the
    /// stored results.
    const UNWIND: u32 = DATA + 0x10000;
    const TOTAL: u32 = DATA + 0x10004;
    const CNT: u32 = DATA + 0x10010;
    const ANS: u32 = DATA + 0x10100;
    const RES: u32 = DATA + 0x10400;
    const RESF: u32 = DATA + 0x10408;
    /// The metrics object, a stand-in object and its method table, the HUD bank, the rider.
    const M: u32 = DATA + 0x11000;
    const OBJ: u32 = DATA + 0x12000;
    const VT: u32 = DATA + 0x12400;
    const HUD: u32 = DATA + 0x13000;
    const RIDER: u32 = DATA + 0x15000;
    /// Where a fake that unwinds leaves `pc` (not the return address).
    const UNWOUND_PC: u32 = 0x0010_0100;

    // --- Fake callees (gated by `GATE`: the real bodies run when it is off). --------------------

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    /// A fake's answer: the call may unwind (the call number is `UNWIND`), else `v0` is word
    /// `n % 8` of the fake's scripted answers, `n` being how often it has been called.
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
        answer(c, v);
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident $idx:expr;)*) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c, prev_cell($name), ssx3_ee::$shard::$gen);
                    }
                    fake_body(c, $idx);
                }
            )*

            /// Hook the fakes into the override slots (once per process) and open the gate for
            /// this machine (no unwind unless the fixture sets one).
            fn arm(c: &mut Cpu) {
                $(hook(std::ptr::addr_of_mut!(ssx3_ee::$shard::$slot), $name, prev_cell($name));)*
                c.bus.write32(GATE, MAGIC);
                c.bus.write32(UNWIND, u32::MAX);
            }
        };
    }

    gated_fakes! {
        fake_get_main_state s00 OVERRIDE_0011FE98 f_0011fe98__generated 0;
        fake_get_sub_state s00 OVERRIDE_0011FEE8 f_0011fee8__generated 1;
        fake_bank_combo s00 OVERRIDE_00117718 f_00117718__generated 2;
        fake_check_milestone s00 OVERRIDE_00119210 f_00119210__generated 3;
        fake_trick_hud s00 OVERRIDE_00117FE0 f_00117fe0__generated 4;
        fake_hudfx_update s00 OVERRIDE_00116FB8 f_00116fb8__generated 5;
        fake_memset s15 OVERRIDE_00416210 f_00416210__generated 6;
        fake_audio_instance s07 OVERRIDE_0028B180 f_0028b180__generated 7;
        fake_set_trick_score s07 OVERRIDE_00290F58 f_00290f58__generated 8;
        fake_reset_stats s00 OVERRIDE_001175B8 f_001175b8__generated 9;
        fake_clear_hud s00 OVERRIDE_001173B8 f_001173b8__generated 10;
        fake_reset_trick s00 OVERRIDE_00117838 f_00117838__generated 11;
        fake_reset_combo s00 OVERRIDE_001175F8 f_001175f8__generated 12;
        fake_ea_memset s14 OVERRIDE_003E6448 f_003e6448__generated 13;
    }

    /// Boundary run: a scrambled machine at `entry`, the fakes armed, then `fix`.
    fn run(
        old: fn(&mut Cpu),
        typed: fn(&mut Cpu),
        entry: u32,
        seeds: u32,
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        fakes::boundary_mapped(
            old,
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x5e07_0004 ^ entry as u64, 0);
                c.pc = entry;
                arm(c);
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// Store `v0` / `f0` after the call: the wrappers of the functions that return a value.
    macro_rules! store_v0 {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                let v = c.g[V0][0] as u32;
                c.bus.write32(RES, v);
            }
        };
    }

    macro_rules! store_f0 {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                let v = c.f[0];
                c.bus.write32(RESF, v);
            }
        };
    }

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn set_a0(c: &mut Cpu, v: u32) {
        c.g[A0][0] = sx(v);
    }

    /// The metrics object with random words.
    fn metrix(c: &mut Cpu, r: &mut Rng) {
        fill(c, r, M, 0x74);
        set_a0(c, M);
    }

    /// A HUD bank of `n` slots with random words.
    fn bank(c: &mut Cpu, r: &mut Rng, n: u32) {
        fill(c, r, HUD, n * HUDFX_SIZE / 4);
        put32(c, M + RM_HUDFX, HUD);
        put32(c, M + RM_NUM_HUDFX, n);
    }

    /// `ClearHUDMessages`: no bank; a bank with no slots, a negative count, one slot, several
    /// and the full 44; random contents.
    #[test]
    fn clear_hud_messages_boundary() {
        run(
            ssx3_ee::s00::f_001173b8__generated,
            a_clear_hud_messages,
            0x0011_73b8,
            SEEDS,
            &|c, r, seed| {
                metrix(c, r);
                match seed % 7 {
                    0 => put32(c, M + RM_HUDFX, 0),
                    1 => bank(c, r, 0),
                    2 => {
                        bank(c, r, 1);
                        put32(c, M + RM_NUM_HUDFX, (-(seed as i32)) as u32);
                    }
                    3 => bank(c, r, 1),
                    4 => bank(c, r, 5),
                    5 => bank(c, r, 44),
                    _ => bank(c, r, 1 + seed % 40),
                }
            },
        );
    }

    /// `LoadState`: a random object with a method table whose slot 2 is a fake; random delta.
    #[test]
    fn load_state_boundary() {
        run(
            ssx3_ee::s00::f_001174e8__generated,
            a_load_state,
            0x0011_74e8,
            SEEDS,
            &|c, r, _| {
                metrix(c, r);
                let delta = (r.next_u32() as i16 as i32 & !3) as u32;
                c.bus.write16(VT + 0x10, delta as u16);
                c.bus.write32(VT + 0x14, fakes::FAKE + 0x10);
                c.bus.write32(OBJ, VT);
                c.g[A1][0] = sx(OBJ);
            },
        );
    }

    /// `SetBaseScore`: random totals and bases (zero, equal, any).
    #[test]
    fn set_base_score_boundary() {
        run(
            ssx3_ee::s00::f_00117520__generated,
            a_set_base_score,
            0x0011_7520,
            SEEDS,
            &|c, r, seed| {
                metrix(c, r);
                let base = match seed % 4 {
                    0 => 0,
                    1 => c.bus.read32(M + RM_POINTS_TOTAL_INITIAL),
                    _ => r.next_u32(),
                };
                c.g[A1][0] = sx(base);
            },
        );
    }

    /// `Reset`: all six calls (the fakes), and the seeds that unwind at one of them.
    #[test]
    fn reset_boundary() {
        run(
            ssx3_ee::s00::f_00117540__generated,
            a_reset,
            0x0011_7540,
            SEEDS,
            &|c, r, seed| {
                metrix(c, r);
                if seed % 3 == 0 {
                    put32(c, UNWIND, r.next_u32() % 6);
                }
            },
        );
    }

    /// `ClearPeakA4`: random contents.
    #[test]
    fn clear_peak_a4_boundary() {
        run(
            ssx3_ee::s00::f_001176f8__generated,
            a_clear_peak_a4,
            0x0011_76f8,
            SEEDS,
            &|c, r, _| metrix(c, r),
        );
    }

    /// `UpdatePeakA4`: the clock above, below, equal to and at edge values of `seconds`.
    #[test]
    fn update_peak_a4_boundary() {
        run(
            ssx3_ee::s00::f_00117708__generated,
            a_update_peak_a4,
            0x0011_7708,
            SEEDS,
            &|c, r, seed| {
                metrix(c, r);
                let cur = r.edge_f32();
                put32(c, M + RM_COMBO_RESET_DELAY, cur);
                c.f[12] = match seed % 3 {
                    0 => cur,
                    1 => r.edge_f32(),
                    _ => r.f32(5.0),
                };
            },
        );
    }

    // `GetTrickPoints`: any float.
    store_f0!(trick_points_old, ssx3_ee::s00::f_00117900__generated);
    store_f0!(trick_points_new, a_get_trick_points);
    #[test]
    fn get_trick_points_boundary() {
        run(
            trick_points_old,
            trick_points_new,
            0x0011_7900,
            SEEDS,
            &|c, r, _| {
                metrix(c, r);
                let v = r.edge_f32();
                put32(c, M + RM_CUR_TRICK_POWER, v);
                c.bus.write32(RESF, 0);
            },
        );
    }

    // `GetRoundedTrickPoints`: edge floats for the two factors and the constant (saturating
    // conversions, negative values, values below and above a multiple of ten).
    store_v0!(rounded_old, ssx3_ee::s00::f_00117948__generated);
    store_v0!(rounded_new, a_get_rounded_trick_points);
    #[test]
    fn get_rounded_trick_points_boundary() {
        run(
            rounded_old,
            rounded_new,
            0x0011_7948,
            SEEDS,
            &|c, r, seed| {
                metrix(c, r);
                put32(c, M + RM_CUR_TRICK_POWER, r.edge_f32());
                put32(c, M + RM_POINTS_MULTIPLIER, r.edge_f32());
                let k = match seed % 3 {
                    0 => 0x3f80_0000,
                    1 => r.f32(20.0),
                    _ => r.edge_f32(),
                };
                put32(c, GAME_GP - LIT_ROUND_FACTOR, k);
            },
        );
    }

    // `FindHUDSlot`: a type below 34, a type from 34 up with the count at most 35, a free slot
    // among the dynamic ones, and none free (the ratio search, with edge decays).
    store_v0!(find_old, ssx3_ee::s00::f_00117a58__generated);
    store_v0!(find_new, a_find_hud_slot);
    #[test]
    fn find_hud_slot_boundary() {
        run(find_old, find_new, 0x0011_7a58, SEEDS, &|c, r, seed| {
            metrix(c, r);
            let n = match seed % 5 {
                0 => 30,
                1 => 35,
                2 => 36,
                _ => 44,
            };
            bank(c, r, n);
            for i in 0..n {
                let slot = HUD + i * HUDFX_SIZE;
                // Nothing free but, on some seeds, one dynamic slot.
                let free = seed % 3 == 0 && i == 35 + (seed / 3) % 9;
                put32(c, slot, if free { HUDFX_FREE } else { 0x10 + i });
                if seed % 2 == 0 {
                    let (max, cur) = (r.f32(5.0) & 0x7fff_ffff, r.f32(5.0) & 0x7fff_ffff);
                    put32(c, slot + HUDFX_MAX_DECAY, max);
                    put32(c, slot + HUDFX_CUR_DECAY, cur);
                } else {
                    let (max, cur) = (r.edge_f32(), r.edge_f32());
                    put32(c, slot + HUDFX_MAX_DECAY, max);
                    put32(c, slot + HUDFX_CUR_DECAY, cur);
                }
            }
            let ty: i32 = if seed % 4 == 0 {
                (r.next_u32() % 134) as i32 - 100
            } else {
                34 + (r.next_u32() % 30) as i32
            };
            c.g[A1][0] = sx(ty as u32);
        });
    }

    /// The rider: random words, a velocity, and a time scale (1.0 to 2.0).
    fn rider(c: &mut Cpu, r: &mut Rng) {
        fill(c, r, RIDER, 0x100);
        put32(c, RIDER + R_VELOCITY, r.f32(30.0));
        put32(c, RIDER + R_VELOCITY + 4, r.f32(30.0));
        put32(c, RIDER + R_VELOCITY + 8, r.f32(30.0));
        put32(c, RIDER + R_VELOCITY + 12, r.f32(2.0));
        let scale = 1.0f32 + (r.next_u32() % 100) as f32 / 100.0;
        put32(c, RIDER + R_TIME_SCALE, scale.to_bits());
    }

    /// A timer: active (a small non-negative value, sometimes exactly zero) or off (negative).
    fn timer(r: &mut Rng, on: bool) -> u32 {
        if on {
            match r.next_u32() % 4 {
                0 => 0,
                _ => ((r.next_u32() % 300) as f32 * 0.01).to_bits(),
            }
        } else if r.next_u32() % 2 == 0 {
            0xbf80_0000
        } else {
            (-((1 + r.next_u32() % 5) as f32)).to_bits()
        }
    }

    /// The `.lit4` constants `Update` loads.
    fn update_constants(c: &mut Cpu, r: &mut Rng) {
        put32(c, GAME_GP - LIT_DT_SCALE, tick::step_bits(60));
        for off in [
            LIT_RAIL_POWER,
            LIT_RAIL_STYLE_POWER,
            LIT_PRESS_POWER,
            LIT_UBER_GRIND_POWER,
            LIT_PLANT_POWER,
        ] {
            put32(c, GAME_GP - off, r.f32(1.0));
        }
        put32(c, GAME_GP - LIT_SPEED_KEEP, 0x3f66_6666);
        put32(c, GAME_GP - LIT_SPEED_NEW, 0x3dcc_cccd);
    }

    /// The scripted answers: the main state and sub-state alternate, the milestone bonus is a
    /// small signed integer, the rest random words.
    fn update_answers(c: &mut Cpu, r: &mut Rng) {
        for i in 0..16u32 {
            for n in 0..8u32 {
                let v = match i {
                    0 => r.next_u32() % 2,
                    1 => r.next_u32() % 3,
                    3 => (r.next_u32() % 200).wrapping_sub(100),
                    _ => r.next_u32(),
                };
                put32(c, ANS + 0x20 * i + 4 * n, v);
            }
        }
    }

    /// The metrics object of `Update`: `seed` bits 0..5 switch the timers (air, grab, rail slide,
    /// press, uber grind, handplant) on, bit 6 the combo clock, bit 7 the HUD bank (a few slots).
    fn update_fixture(c: &mut Cpu, r: &mut Rng, seed: u32) {
        metrix(c, r);
        rider(c, r);
        update_constants(c, r);
        update_answers(c, r);
        let bit = |n: u32| seed >> n & 1 != 0;
        put32(c, M + RM_RIDER, RIDER);
        put32(c, M + RM_CUR_AIR_SEC, timer(r, bit(0)));
        put32(c, M + RM_CUR_GRAB_HOLD_SEC, timer(r, bit(1)));
        put32(c, M + RM_CUR_RAILSLIDE_DIST, timer(r, bit(2)));
        put32(c, M + RM_CUR_PRESS_SEC, timer(r, bit(3)));
        put32(c, M + RM_CUR_UBER_GRIND_HOLD_SEC, timer(r, bit(4)));
        put32(c, M + RM_CUR_HANDPLANT_HOLD_SEC, timer(r, bit(5)));
        // The combo clock: off, about to expire (below one step) or running.
        let clock = if bit(6) {
            match r.next_u32() % 3 {
                0 => 0,
                1 => 0.005f32.to_bits(),
                _ => ((r.next_u32() % 200) as f32 * 0.01).to_bits(),
            }
        } else {
            0xbf80_0000
        };
        put32(c, M + RM_COMBO_RESET_DELAY, clock);
        put32(c, M + RM_CUR_GRAB_POWER_PER_TICK, r.f32(0.1));
        // Row 2 of the rider's matrix points down on some seeds.
        put32(c, RIDER + R_MATRIX_ROW2 + 8, r.f32(1.0));
        if bit(7) {
            let slots = 1 + r.next_u32() % 5;
            bank(c, r, slots);
        } else {
            put32(c, M + RM_HUDFX, 0);
        }
        if seed % 3 == 0 {
            put32(c, UNWIND, r.next_u32() % 12);
        }
    }

    /// `Update`: the timers, the combo clock (the main-state, sub-state and expiry branches by
    /// the scripted answers), the style power, the totals' maxima by the random values, the bank
    /// with and without slots, and unwinds at calls.
    #[test]
    fn update_boundary() {
        run(
            ssx3_ee::s00::f_00117c28__generated,
            a_update,
            0x0011_7c28,
            256,
            &update_fixture,
        );
    }

    /// Typed only: at 120 Hz two updates give what one gives at 60: the grab's power per tick
    /// halves and the smoothed speed keeps its time constant.
    #[test]
    fn update_keeps_its_time_constants_at_120() {
        let run_ticks = |hz: u32, ticks: u32| -> (f32, f32) {
            let mut c = crate::difftest::fresh();
            arm(&mut c);
            if hz != 60 {
                tick::set_for_test(&mut c, hz);
            }
            put32(&mut c, GAME_GP - LIT_DT_SCALE, tick::step_bits(hz));
            put32(&mut c, GAME_GP - LIT_SPEED_KEEP, 0x3f66_6666);
            put32(&mut c, GAME_GP - LIT_SPEED_NEW, 0x3dcc_cccd);
            put32(&mut c, M + RM_RIDER, RIDER);
            // Speed 5 (3, 4, 0); no timer but the grab; the power per tick 0.01.
            put32(&mut c, RIDER + R_VELOCITY, 3.0f32.to_bits());
            put32(&mut c, RIDER + R_VELOCITY + 4, 4.0f32.to_bits());
            put32(&mut c, RIDER + R_TIME_SCALE, 1.0f32.to_bits());
            for off in [
                RM_CUR_AIR_SEC,
                RM_CUR_RAILSLIDE_DIST,
                RM_CUR_PRESS_SEC,
                RM_CUR_UBER_GRIND_HOLD_SEC,
                RM_CUR_HANDPLANT_HOLD_SEC,
                RM_COMBO_RESET_DELAY,
            ] {
                put32(&mut c, M + off, 0xbf80_0000);
            }
            put32(&mut c, M + RM_CUR_GRAB_HOLD_SEC, 0);
            put32(&mut c, M + RM_CUR_GRAB_POWER_PER_TICK, 0.01f32.to_bits());
            for _ in 0..ticks {
                set_a0(&mut c, M);
                a_update(&mut c);
            }
            (
                f32::from_bits(c.bus.read32(M + RM_CUR_AVG_SPEED)),
                f32::from_bits(c.bus.read32(M + RM_CUR_TRICK_POWER)),
            )
        };
        let (avg60, power60) = run_ticks(60, 1);
        let (avg120, power120) = run_ticks(120, 2);
        assert!((avg60 - 0.5).abs() < 1e-3, "avg at 60: {avg60}");
        assert!((avg120 - avg60).abs() < 1e-3, "avg {avg120} vs {avg60}");
        assert!((power60 - 0.01).abs() < 1e-5, "power at 60: {power60}");
        assert!(
            (power120 - power60).abs() < 1e-5,
            "power {power120} vs {power60}"
        );
    }
}
