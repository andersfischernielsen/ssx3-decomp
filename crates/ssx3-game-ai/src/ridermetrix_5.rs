//! `src/ai/ridermetrix.cpp`, native (cluster n7, list `list-n7-ai-ridermetrix-5`): the trick
//! finish and the HUD messages of the rider metrics: `CompleteTrick` (0x1197d8),
//! `Trick_LookupBonusTrick` (0x11b1a8), `ResetCombo` (0x1175f8), `GetTrickScore` (0x117990),
//! `ShowHUDText` (0x117ae8), `ShowTrickName` (0x118ff8), `BankPendingScore` (0x11a7a8),
//! `OnWipeout` (0x119b08), `GetRecoveryBoost` (0x119bb0), `ReturnZero_a0c0` (0x11a0c0) and
//! `AnnounceTrick` (0x11a168).
//!
//! The metrics object is `ssx3_game_base::race::RiderMetrix` (typed accessors). Floats go through [`FpuF32`] in the old operation order;
//! the functions that return a float (`f0`) return it as the result of the typed function.
//!
//! Calls into code that is still register-level are `gcall` by address, this unit's own
//! members included (`ResetCombo`, `BankPendingScore`, `ShowTrickName`, `LookupBonusTrick`), so
//! the call log of the old body is kept call for call. The float argument register `f12` is
//! written where the old body wrote it (`1.5` before every `ShowHUDNumber`, `3.0` before the
//! trick name's `ShowHUDText`, the caller's value around `FindHUDSlot`), because the oracle
//! compares it at every call. `AnnounceTrick` passes six integer arguments to
//! `BuildTrickDesc` (`t0` = its own `a3`, `t1` = its own `t0`).
//!
//! The buffers register-level callees fill and read are lent guest memory (`scratch::lend`):
//! `AnnounceTrick`'s trick id (0x10 bytes) and `ShowTrickName`'s name (0x100 bytes).
//!
//! Not reproduced on purpose: cycle charges, stack frames, callee-saved register saves (`s0`..,
//! `f20`) and the FPU scratch the old bodies left. `GetTrickScore` loads its divisor into `a1`
//! (10) and the old body leaves it there. Kernel services: none.
//!
//! Tick rate: nothing here depends on the game rate (the HUD message durations are in the
//! callees).

use crate::abi::{arg, arg64, farg, ret, set_fret, set_ret};
use crate::call::{Unwound, gcall};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::race::{read_metrix, read_rider, with_metrix};
use ssx3_game_base::scratch::lend;

type R<T> = Result<T, Unwound>;

const NO_ARGS: [u32; 0] = [];

/// The value of `gp` the game runs with: `.lit4` constants are at `gp - off`.
const GP_BASE: u32 = 0x004a_30f0;

// --- `cRiderMetrix` fields: `ssx3_game_base::race::RiderMetrix`. ----------------------------------

/// The HUD bank (`HUDfx`) has slots of 0x9c bytes.
const HUD_SLOT_SIZE: u32 = 0x9c;

// --- `.lit4` constants (`gp - off`). -----------------------------------------------------------

/// `GetTrickScore`'s factor, `GetRecoveryBoost`'s result, `AnnounceTrick`'s bonus factor.
const LIT_SCORE_FACTOR: u32 = 0x7b04;
const LIT_RECOVERY_BOOST: u32 = 0x7a08;
const LIT_ANNOUNCE_FACTOR: u32 = 0x79f8;

/// `1.5f`, `3.0f`, `5.0f`, `-1.0f`, `-0.25f` as the old bodies load them.
const F_1_5: u32 = 0x3fc0_0000;
const F_3_0: u32 = 0x4040_0000;
const F_5_0: u32 = 0x40a0_0000;
const F_NEG_1: u32 = 0xbf80_0000;
const F_NEG_QUARTER: u32 = 0xbe80_0000;

/// The pool pointer at `gp + 0xce8` (the script manager `WScriptMan_PostTrickEvent` takes).
const GP_SCRIPT_MAN: u32 = 0xce8;

/// The bonus-trick table (24 entries of 0x10 bytes: grade word, points word, seven field bytes).
const BONUS_TABLE: u32 = 0x0044_0000 - 0x29f8;
const BONUS_COUNT: u32 = 24;
const BONUS_SIZE: u32 = 0x10;

// --- Guest functions called by address. ---------------------------------------------------------

/// `RiderMetrix_ShowHUDNumber(m, id, int a2, int a3)` with the scale in `f12`.
const SHOW_HUD_NUMBER: u32 = 0x0011_7b88;
/// `cHUDFX_Show(slot, id, a2, a3)` with the value in `f12`.
const HUDFX_SHOW: u32 = 0x0011_7048;
/// `Trick_BuildName(char *buf, sTrickId *id, 0xff)`.
const BUILD_NAME: u32 = 0x0011_6950;
/// `RiderMetrix_ShowHUDText(m, id, text, a3)` with the value in `f12`.
const SHOW_HUD_TEXT: u32 = 0x0011_7ae8;
/// `WScriptMan_PostTrickEvent(scriptman, sTrickId *id)`.
const POST_TRICK_EVENT: u32 = 0x0030_9918;
/// `int RiderMetrix_BuildTrickDesc(m, sTrickId *out, a2, a3, t0, t1)`.
const BUILD_TRICK_DESC: u32 = 0x0011_a8c8;
const LOOKUP_BONUS_TRICK: u32 = 0x0011_b1a8;
const AUDIO_GET_INSTANCE: u32 = 0x0028_b180;
/// `SSXAudioSystem_...(audio, rider)`.
const AUDIO_TRICK_BONUS: u32 = 0x0029_b7e0;

// --- Memory and float helpers. ------------------------------------------------------------------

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

/// Return from a void function that made calls: they clobbered `ra`; a callee that unwound
/// (`pc` elsewhere) is left as it is.
fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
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

/// The same for a function whose result is an int (`v0`).
fn done_i(c: &mut Cpu, ra: u64, r: R<i32>) {
    match r {
        Ok(v) => {
            set_ret(c, v as u32);
            done_void(c, ra, Ok(()));
        }
        Err(e) => done_void(c, ra, Err(e)),
    }
}

// --- The functions. -----------------------------------------------------------------------------

/// `float RiderMetrix_CompleteTrick(m, int id)` (0x1197d8): the trick enters the history, is
/// counted as small (id below 19), medium (below 35) or big (the rider's level at least 6 also
/// counts it in +0x58); the running score (+0x40) is folded into the best (+0x48, max) and the
/// total (+0x44), reset to -1.0, the combo flag cleared. 0.0.
pub fn complete_trick(c: &mut Cpu, m: u32, id: i32) -> R<FpuF32> {
    crate::ridermetrix_4::call_add_trick_history(c, m, id as u32)?;
    if id >= 35 {
        let rider = read_metrix(c, m, |x| x.rider);
        with_metrix(c, m, |x| {
            x.cur_trick_num_ubers = x.cur_trick_num_ubers.wrapping_add(1)
        });
        let level = read_rider(c, rider, |x| x.uber_level);
        if level >= 6 {
            with_metrix(c, m, |x| {
                x.cur_trick_num_super_ubers = x.cur_trick_num_super_ubers.wrapping_add(1);
            });
        }
    } else if id < 19 {
        with_metrix(c, m, |x| {
            x.cur_trick_num_grabs = x.cur_trick_num_grabs.wrapping_add(1)
        });
    } else {
        with_metrix(c, m, |x| {
            x.cur_trick_num_tweaks = x.cur_trick_num_tweaks.wrapping_add(1)
        });
    }
    // The old names call +0x40/+0x44/+0x48 the running score, the total and the best.
    with_metrix(c, m, |x| {
        let score = FpuF32::from_f32(x.cur_grab_hold_sec);
        let total = FpuF32::from_f32(x.cur_trick_total_grab_hold_sec) + score;
        let best = score.max(FpuF32::from_f32(x.cur_trick_max_grab_hold_sec));
        x.cur_trick_is_uber = 0;
        x.cur_trick_max_grab_hold_sec = best.to_f32();
        x.cur_trick_total_grab_hold_sec = total.to_f32();
        x.cur_grab_hold_sec = f32::from_bits(F_NEG_1);
    });
    Ok(FpuF32::ZERO)
}

fn a_complete_trick(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = complete_trick(c, arg(c, 0), arg(c, 1) as i32);
    done_f(c, ra, r);
}

/// `int Trick_LookupBonusTrick(m, sTrickId *id)` (0x11b1a8): the first of the 24 table entries
/// whose seven fields equal the id's (`w0 >> 10 & 3`, `>> 12 & 0xf`, `>> 16 & 7`, `>> 19 & 7`,
/// `>> 28`; `w1 >> 3 & 0x7f`, `>> 11 & 0x7f`). On a hit the id is cleared (`memset(id, 0, 8)`),
/// its second word takes the entry's grade in the top five bits, and the entry's points are
/// returned; else 0.
pub fn lookup_bonus_trick(c: &mut Cpu, id: u32) -> R<i32> {
    for i in 0..BONUS_COUNT {
        let e = BONUS_TABLE + BONUS_SIZE * i;
        let w0 = rd32(c, id);
        if (w0 >> 10) & 3 != c.lbu(e + 8) as u32 {
            continue;
        }
        if (w0 >> 12) & 0xf != c.lbu(e + 9) as u32 {
            continue;
        }
        if (w0 >> 16) & 7 != c.lbu(e + 10) as u32 {
            continue;
        }
        if (w0 >> 19) & 7 != c.lbu(e + 11) as u32 {
            continue;
        }
        if w0 >> 28 != c.lbu(e + 12) as u32 {
            continue;
        }
        let w1 = rd32(c, id.wrapping_add(4));
        if (w1 >> 3) & 0x7f != c.lbu(e + 13) as u32 {
            continue;
        }
        if (w1 >> 11) & 0x7f != c.lbu(e + 14) as u32 {
            continue;
        }
        ssx3_game_libc::mem::call_ea_mem_set(c, id, 0, 8)?;
        let grade = rd32(c, e);
        let w1 = rd32(c, id.wrapping_add(4));
        wr32(c, id.wrapping_add(4), (w1 & 0x07ff_ffff) | (grade << 27));
        return Ok(rd32(c, e + 4) as i32);
    }
    Ok(0)
}

fn a_lookup_bonus_trick(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lookup_bonus_trick(c, arg(c, 1));
    done_i(c, ra, r);
}

/// `void RiderMetrix_ResetCombo(m)` (0x1175f8): the combo's HUD message 3 removed, the count
/// (+0x9c) and points (+0xa0) cleared, the clock (+0xa4) set to -1.0.
pub fn reset_combo(c: &mut Cpu, m: u32) -> R<()> {
    crate::race_state::call_rider_metrix_remove_hud_message(c, m, 3)?;
    with_metrix(c, m, |x| {
        x.num_combos = 0;
        x.combo_reset_delay = f32::from_bits(F_NEG_1);
        x.combo_points = 0;
    });
    Ok(())
}

fn a_reset_combo(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = reset_combo(c, arg(c, 0));
    done_void(c, ra, r);
}

/// `int RiderMetrix_GetTrickScore(m)` (0x117990): `(int)(m.+0x1c4 * m.+0x18 * m.+0x14 * k + 5.0)`
/// with the remainder of a signed division by 10 taken off.
pub fn get_trick_score(c: &mut Cpu, m: u32) -> i32 {
    let (a, b, d) = read_metrix(c, m, |x| {
        (
            FpuF32::from_f32(x.points_multiplier),
            FpuF32::from_f32(x.cur_trick_point_mult),
            FpuF32::from_f32(x.cur_trick_power),
        )
    });
    let k = lit(c, LIT_SCORE_FACTOR);
    let v = (a * b * d * k + FpuF32(F_5_0)).to_i32();
    v.wrapping_sub(v.wrapping_rem(10))
}

fn a_get_trick_score(c: &mut Cpu) {
    let v = get_trick_score(c, arg(c, 0));
    set_ret(c, v as u32);
    ret(c);
}

/// `int RiderMetrix_ShowHUDText(m, id, text, a3)` with the value in `f12` (0x117ae8): without a
/// HUD bank (+0x1b0 zero) -1; else the slot `FindHUDSlot(m, id)` picks gets
/// `cHUDFX_Show(bank + 0x9c * slot, id, text, a3)` with the caller's `f12`, and the slot is
/// returned.
pub fn show_hud_text(c: &mut Cpu, m: u32, id: u32, text: u32, a3: u32, x: FpuF32) -> R<i32> {
    if read_metrix(c, m, |x| x.hu_dfx) == 0 {
        return Ok(-1);
    }
    c.f[12] = x.0;
    let slot = crate::ridermetrix::call_find_hud_slot(c, m, id)?;
    let bank = read_metrix(c, m, |x| x.hu_dfx);
    let at = bank.wrapping_add((HUD_SLOT_SIZE as i32).wrapping_mul(slot as i32) as u32);
    c.f[12] = x.0;
    gcall(c, HUDFX_SHOW, [at, id, text, a3])?;
    Ok(slot as i32)
}

fn a_show_hud_text(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let x = farg(c, 0);
    let r = show_hud_text(c, arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3), x);
    done_i(c, ra, r);
}

/// `void RiderMetrix_ShowTrickName(m, sTrickId *id, int flag)` (0x118ff8): the trick's name is
/// built into a 0x100-byte buffer, shown as HUD text 0 (scale 3.0, `flag` as the last
/// argument), and the trick is posted to the script manager (`gp + 0xce8`).
pub fn show_trick_name(c: &mut Cpu, m: u32, id: u32, flag: u32) -> R<()> {
    lend(c, 0x100, |c, buf| {
        gcall(c, BUILD_NAME, [buf, id, 0xff])?;
        c.f[12] = F_3_0;
        gcall(c, SHOW_HUD_TEXT, [m, 0, buf, flag])
    })?;
    let man = rd32(c, GP_BASE.wrapping_add(GP_SCRIPT_MAN));
    gcall(c, POST_TRICK_EVENT, [man, id])?;
    Ok(())
}

fn a_show_trick_name(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = show_trick_name(c, arg(c, 0), arg(c, 1), arg(c, 2));
    done_void(c, ra, r);
}

/// `int RiderMetrix_BankPendingScore(m)` (0x11a7a8): the pending trick points (messages 1 and
/// 0x25), the combo points (+0xa0; messages 3 and 0x27) and the trick bonus plus +0x84 (messages
/// 2, 0x1d, 0x1c, 0x1e, 0x1f, 0x20 and 0x28) are announced when above zero (scale 1.5), then
/// message 4 is removed. Returns the trick points.
pub fn bank_pending_score(c: &mut Cpu, m: u32) -> R<i32> {
    let points = crate::ridermetrix::call_get_rounded_trick_points(c, m)? as i32;
    if points > 0 {
        crate::race_state::call_rider_metrix_remove_hud_message(c, m, 1)?;
        c.f[12] = F_1_5;
        gcall(c, SHOW_HUD_NUMBER, [m, 0x25, points as u32, 0])?;
    }
    if read_metrix(c, m, |x| x.combo_points) > 0 {
        crate::race_state::call_rider_metrix_remove_hud_message(c, m, 3)?;
        let combo = read_metrix(c, m, |x| x.combo_points) as u32;
        c.f[12] = F_1_5;
        gcall(c, SHOW_HUD_NUMBER, [m, 0x27, combo, 0])?;
    }
    let bonus = crate::ridermetrix_3::call_get_trick_bonus(c, m)? as i32;
    let total = read_metrix(c, m, |x| x.cur_trick_bonus_points).wrapping_add(bonus);
    if total > 0 {
        for id in [2u32, 0x1d, 0x1c, 0x1e, 0x1f, 0x20] {
            crate::race_state::call_rider_metrix_remove_hud_message(c, m, id)?;
        }
        c.f[12] = F_1_5;
        gcall(c, SHOW_HUD_NUMBER, [m, 0x28, total as u32, 0])?;
    }
    crate::race_state::call_rider_metrix_remove_hud_message(c, m, 4)?;
    Ok(points)
}

fn a_bank_pending_score(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = bank_pending_score(c, arg(c, 0));
    done_i(c, ra, r);
}

/// `float RiderMetrix_OnWipeout(m, int flag)` (0x119b08): a flagged wipeout counts in +0x12c and
/// shows message 0x2d (scale 1.5), else it counts in +0x124; the pending score is banked into
/// +0x1a0, the trick and the combo reset. The result is -0.25 while the trick is worth points
/// after the bank, else 0.0.
pub fn on_wipeout(c: &mut Cpu, m: u32, flag: bool) -> R<FpuF32> {
    if flag {
        with_metrix(c, m, |x| {
            x.totals.num_deaths = x.totals.num_deaths.wrapping_add(1)
        });
        c.f[12] = F_1_5;
        gcall(c, SHOW_HUD_NUMBER, [m, 0x2d, 0, 0])?;
    } else {
        with_metrix(c, m, |x| {
            x.totals.num_wipeouts = x.totals.num_wipeouts.wrapping_add(1)
        });
    }
    let banked = call_bank_pending_score(c, m)?;
    with_metrix(c, m, |x| {
        x.totals.total_points_lost_to_wipeouts = x
            .totals
            .total_points_lost_to_wipeouts
            .wrapping_add(banked as i32);
    });
    let points = crate::ridermetrix::call_get_rounded_trick_points(c, m)? as i32;
    let result = if points > 0 {
        FpuF32(F_NEG_QUARTER)
    } else {
        FpuF32::ZERO
    };
    crate::rider_motion::call_reset_trick(c, m)?;
    call_reset_combo(c, m)?;
    Ok(result)
}

fn a_on_wipeout(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let flag = arg64(c, 1) != 0;
    let r = on_wipeout(c, arg(c, 0), flag);
    done_f(c, ra, r);
}

/// `float RiderMetrix_GetRecoveryBoost(m, int flag)` (0x119bb0): with the flag, message 0x21 is
/// shown (scale 1.5) and the boost constant is returned; else 0.0.
pub fn get_recovery_boost(c: &mut Cpu, m: u32, flag: bool) -> R<FpuF32> {
    if !flag {
        return Ok(FpuF32::ZERO);
    }
    c.f[12] = F_1_5;
    gcall(c, SHOW_HUD_NUMBER, [m, 0x21, 0, 0])?;
    Ok(lit(c, LIT_RECOVERY_BOOST))
}

fn a_get_recovery_boost(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let flag = arg64(c, 1) != 0;
    let r = get_recovery_boost(c, arg(c, 0), flag);
    done_f(c, ra, r);
}

/// `float RiderMetrix_ReturnZero_a0c0()` (0x11a0c0): 0.0.
pub fn return_zero() -> FpuF32 {
    FpuF32::ZERO
}

fn a_return_zero(c: &mut Cpu) {
    set_fret(c, return_zero());
    ret(c);
}

/// `void RiderMetrix_AnnounceTrick(m, a1, a2, a3, t0)` (0x11a168): `BuildTrickDesc(m, out, a1,
/// a2, a3, t0)` fills a trick id (a 0x10-byte buffer) and answers whether there is one. Then the
/// bonus-trick table is searched: a bonus above zero adds `bonus * k` to the trick power
/// (+0x14), shows message 0x32 (scale 1.5) and tells the audio system. The repeat count of the
/// trick decides the flag (above zero) `ShowTrickName` gets.
pub fn announce_trick(c: &mut Cpu, m: u32, a1: u32, a2: u32, a3: u32, t0: u32) -> R<()> {
    lend(c, 0x10, |c, buf| {
        c.g[T0][0] = sx(a3);
        c.g[T1][0] = sx(t0);
        let has = gcall(c, BUILD_TRICK_DESC, [m, buf, a1, a2])?;
        if has == 0 {
            return Ok(());
        }
        let bonus = gcall(c, LOOKUP_BONUS_TRICK, [m, buf])? as i32;
        if bonus > 0 {
            let k = lit(c, LIT_ANNOUNCE_FACTOR);
            let add = FpuF32::from_i32(bonus) * k;
            with_metrix(c, m, |x| {
                x.cur_trick_power = (FpuF32::from_f32(x.cur_trick_power) + add).to_f32();
            });
            c.f[12] = F_1_5;
            gcall(c, SHOW_HUD_NUMBER, [m, 0x32, bonus as u32, 0])?;
            let audio = gcall(c, AUDIO_GET_INSTANCE, NO_ARGS)?;
            let rider = read_metrix(c, m, |x| x.rider);
            gcall(c, AUDIO_TRICK_BONUS, [audio, rider])?;
        }
        let repeats = crate::ridermetrix_4::call_count_trick_repeats(c, m, buf)? as i32;
        call_show_trick_name(c, m, buf, (repeats > 0) as u32)?;
        Ok(())
    })
}

fn a_announce_trick(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = announce_trick(c, arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3), arg(c, 4));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
/// RiderMetrix_ResetCombo called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_reset_combo(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x001175f8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_reset_combo)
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
        let r = reset_combo(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// RiderMetrix_GetTrickScore called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_get_trick_score(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00117990;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_get_trick_score)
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
        let v = get_trick_score(c, x0);
        set_ret(c, v as u32);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// RiderMetrix_ShowTrickName called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_show_trick_name(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00118ff8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_show_trick_name)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, x2 as u64, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = show_trick_name(c, x0, x1, x2);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// RiderMetrix_OnWipeout called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_on_wipeout(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00119b08;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_on_wipeout)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [x0 as u64, ssx3_ee_rt::cpu::sx(x1), 0, 0, 0, 0, 0, 0],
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
        let ra = c.g[RA][0];
        let flag = ssx3_ee_rt::cpu::sx(x1) != 0;
        let r = on_wipeout(c, x0, flag);
        done_f(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// RiderMetrix_GetRecoveryBoost called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_get_recovery_boost(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00119bb0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_get_recovery_boost)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [x0 as u64, ssx3_ee_rt::cpu::sx(x1), 0, 0, 0, 0, 0, 0],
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
        let ra = c.g[RA][0];
        let flag = ssx3_ee_rt::cpu::sx(x1) != 0;
        let r = get_recovery_boost(c, x0, flag);
        done_f(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// RiderMetrix_BankPendingScore called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_bank_pending_score(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0011a7a8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_bank_pending_score)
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
        let r = bank_pending_score(c, x0);
        done_i(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// RiderMetrix_ShowHUDText called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_show_hud_text(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
    f0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00117ae8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_show_hud_text)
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
        let r = show_hud_text(c, x0, x1, x2, x3, x);
        done_i(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// RiderMetrix_ReturnZero_a0c0 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_return_zero(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0011a0c0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_return_zero)
    {
        return ssx3_game_base::call::gcall(c, AT, []);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [0, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        set_fret(c, return_zero());
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// RiderMetrix_AnnounceTrick called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_announce_trick(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
    x4: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0011a168;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_announce_trick)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3, x4]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            x0 as u64, x1 as u64, x2 as u64, x3 as u64, x4 as u64, 0, 0, 0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::T0][0] = ssx3_ee_rt::cpu::sx(x4);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = announce_trick(c, x0, x1, x2, x3, x4);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Trick_LookupBonusTrick called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_lookup_bonus_trick(c: &mut Cpu, x1: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0011b1a8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_lookup_bonus_trick)
    {
        return ssx3_game_base::call::gcall(c, AT, [0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [0, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = lookup_bonus_trick(c, x1);
        done_i(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0011_97d8, a_complete_trick, "RiderMetrix_CompleteTrick"),
    (0x0011_b1a8, a_lookup_bonus_trick, "Trick_LookupBonusTrick"),
    (0x0011_75f8, a_reset_combo, "RiderMetrix_ResetCombo"),
    (0x0011_7990, a_get_trick_score, "RiderMetrix_GetTrickScore"),
    (0x0011_7ae8, a_show_hud_text, "RiderMetrix_ShowHUDText"),
    (0x0011_8ff8, a_show_trick_name, "RiderMetrix_ShowTrickName"),
    (
        0x0011_a7a8,
        a_bank_pending_score,
        "RiderMetrix_BankPendingScore",
    ),
    (0x0011_9b08, a_on_wipeout, "RiderMetrix_OnWipeout"),
    (
        0x0011_9bb0,
        a_get_recovery_boost,
        "RiderMetrix_GetRecoveryBoost",
    ),
    (0x0011_a0c0, a_return_zero, "RiderMetrix_ReturnZero_a0c0"),
    (0x0011_a168, a_announce_trick, "RiderMetrix_AnnounceTrick"),
];

#[cfg(test)]
mod tests {
    const R_LEVEL: u32 = 0x2f4;
    use super::*;
    const RM_CUR_TRICK_POWER: u32 = 0x14;
    const RM_TRICK_SCORE: u32 = 0x40;
    const RM_SCORE_TOTAL: u32 = 0x44;
    const RM_BEST_SCORE: u32 = 0x48;
    const RM_BONUS: u32 = 0x84;
    const RM_COMBO_POINTS: u32 = 0xa0;
    const RM_RIDER: u32 = 0x1ac;
    const RM_HUDFX: u32 = 0x1b0;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};

    const SEEDS: u32 = 200;
    /// This module's gate word and magic (other modules of the crate hook the same slots).
    const GATE: u32 = DATA + 0x65e0;
    const MAGIC: u32 = 0x5e07_005e;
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
    /// The metrics object, the rider, the HUD bank, the trick id.
    const M: u32 = DATA + 0x11000;
    const RIDER: u32 = DATA + 0x15000;
    const HUD: u32 = DATA + 0x16000;
    const ID: u32 = DATA + 0x18000;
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
        fake_remove_hud_message s00 OVERRIDE_001179E0 f_001179e0__generated 0;
        fake_show_hud_number s00 OVERRIDE_00117B88 f_00117b88__generated 1;
        fake_add_trick_history s00 OVERRIDE_00119068 f_00119068__generated 2;
        fake_find_hud_slot s00 OVERRIDE_00117A58 f_00117a58__generated 3;
        fake_hudfx_show s00 OVERRIDE_00117048 f_00117048__generated 4;
        fake_build_name s00 OVERRIDE_00116950 f_00116950__generated 5;
        fake_show_hud_text s00 OVERRIDE_00117AE8 f_00117ae8__generated 6;
        fake_post_trick_event s10 OVERRIDE_00309918 f_00309918__generated 7;
        fake_rounded_points s00 OVERRIDE_00117948 f_00117948__generated 8;
        fake_trick_bonus s00 OVERRIDE_00117908 f_00117908__generated 9;
        fake_bank_pending s00 OVERRIDE_0011A7A8 f_0011a7a8__generated 10;
        fake_reset_trick s00 OVERRIDE_00117838 f_00117838__generated 11;
        fake_reset_combo s00 OVERRIDE_001175F8 f_001175f8__generated 12;
        fake_build_trick_desc s00 OVERRIDE_0011A8C8 f_0011a8c8__generated 13;
        fake_lookup_bonus s00 OVERRIDE_0011B1A8 f_0011b1a8__generated 14;
        fake_audio_instance s07 OVERRIDE_0028B180 f_0028b180__generated 15;
        fake_audio_bonus s08 OVERRIDE_0029B7E0 f_0029b7e0__generated 16;
        fake_count_repeats s00 OVERRIDE_001190F0 f_001190f0__generated 17;
        fake_show_trick_name s00 OVERRIDE_00118FF8 f_00118ff8__generated 18;
        fake_ea_memset s14 OVERRIDE_003E6448 f_003e6448__generated 19;
    }

    /// Boundary run: a scrambled machine at `entry`, the fakes armed, then `fix`.
    fn run(typed: fn(&mut Cpu), entry: u32, seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x5e07_005e ^ entry as u64, 0);
                c.pc = entry;
                arm(c);
                // Nothing stale on the stack: the old frame's words read as zero on both sides.
                for a in (crate::difftest::SP - 0x400..crate::difftest::SP).step_by(4) {
                    c.bus.write32(a, 0);
                }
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

    fn pick(r: &mut Rng, of: &[i32]) -> u32 {
        of[r.next_u32() as usize % of.len()] as u32
    }

    /// The scripted answers: slot numbers small, point values around zero (negative, zero,
    /// positive), the bool-like answers 0 or 1, the rest random words; every `f0` a float in
    /// (-2, 2).
    fn answers(c: &mut Cpu, r: &mut Rng) {
        for i in 0..20u32 {
            for n in 0..8u32 {
                let v = match i {
                    3 => (r.next_u32() % 45).wrapping_sub(5),
                    8 | 9 => pick(r, &[-5, 0, 0, 3, 100, 7, -1]),
                    10 => pick(r, &[-50, 0, 20, 4000, 7, -1]),
                    13 => r.next_u32() % 2,
                    14 => pick(r, &[-3, 0, 0, 25, 100, 7, -1]),
                    17 => pick(r, &[-1, 0, 0, 1, 2, 5]),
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

    // `CompleteTrick`: the ids below 19, in 19..35 and from 35 (also negative), the rider's
    // level below and from 6, edge floats for the score, total and best (the maximum both
    // ways); unwind in the history call.
    store_f0!(complete_new, a_complete_trick);
    #[test]
    fn complete_trick_boundary() {
        run(complete_new, 0x0011_97d8, SEEDS, &|c, r, seed| {
            base(c, r);
            let id = match seed % 6 {
                0 => pick(r, &[-3, 0, 18]),
                1 => pick(r, &[19, 25, 34]),
                2 => pick(r, &[35, 36, 100]),
                3 => pick(r, &[35, 40]),
                4 => pick(r, &[18, 19, 34, 35]),
                _ => r.next_u32(),
            };
            seta(c, 1, id);
            put32(c, RIDER + R_LEVEL, pick(r, &[-2, 0, 5, 6, 7, 11]));
            put32(c, M + RM_TRICK_SCORE, r.edge_f32());
            put32(c, M + RM_SCORE_TOTAL, r.edge_f32());
            put32(c, M + RM_BEST_SCORE, r.edge_f32());
            put32(c, RESF, 0);
            unwinds(c, r, seed, 5, 1);
        });
    }

    // `LookupBonusTrick`: an id and a table whose entries agree with it up to a random field
    // (so every comparison of the chain is the failing one for some entry), one entry that
    // matches completely (seeds 0..23 mod 26; the other seeds find none: 24 rounds, 0), random
    // grades and points; unwind in the `memset`.
    store_v0!(lookup_new, a_lookup_bonus_trick);
    #[test]
    fn lookup_bonus_trick_boundary() {
        run(lookup_new, 0x0011_b1a8, SEEDS, &|c, r, seed| {
            base(c, r);
            let w0 = r.next_u32();
            let w1 = r.next_u32();
            put32(c, ID, w0);
            put32(c, ID + 4, w1);
            let f = [
                (w0 >> 10) & 3,
                (w0 >> 12) & 0xf,
                (w0 >> 16) & 7,
                (w0 >> 19) & 7,
                w0 >> 28,
                (w1 >> 3) & 0x7f,
                (w1 >> 11) & 0x7f,
            ];
            let hit = seed % 26;
            for i in 0..BONUS_COUNT {
                let e = BONUS_TABLE + BONUS_SIZE * i;
                let miss = (r.next_u32() % 7) as usize;
                let mut bytes = f;
                if i != hit {
                    bytes[miss] ^= if r.next_u32() % 4 == 0 { 0x80 } else { 1 };
                }
                put32(c, e, r.next_u32());
                put32(c, e + 4, r.next_u32());
                for (k, b) in bytes.iter().enumerate() {
                    c.bus.write8(e + 8 + k as u32, *b as u8);
                }
                c.bus.write8(e + 15, r.next_u32() as u8);
            }
            put32(c, RES, 0);
            seta(c, 1, ID);
            unwinds(c, r, seed, 5, 1);
        });
    }

    // `ResetCombo`: random combo words (overwritten); unwind in the removal.
    #[test]
    fn reset_combo_boundary() {
        run(a_reset_combo, 0x0011_75f8, SEEDS, &|c, r, seed| {
            base(c, r);
            unwinds(c, r, seed, 3, 1);
        });
    }

    // `GetTrickScore`: edge floats for the four factors (saturating conversions, negative
    // values, values below and above a multiple of ten).
    store_v0!(score_new, a_get_trick_score);
    #[test]
    fn get_trick_score_boundary() {
        run(score_new, 0x0011_7990, SEEDS, &|c, r, seed| {
            base(c, r);
            put32(c, M + 0x1c4, r.edge_f32());
            put32(c, M + 0x18, r.edge_f32());
            put32(c, M + RM_CUR_TRICK_POWER, r.edge_f32());
            let k = match seed % 3 {
                0 => 0x3f80_0000,
                1 => r.f32(2000.0),
                _ => r.edge_f32(),
            };
            lit_put(c, LIT_SCORE_FACTOR, k);
            put32(c, RES, 0);
        });
    }

    // `ShowHUDText`: no HUD bank (zero: -1) and a bank; slot numbers from -5 to 39; a random
    // `f12` and `a3`; unwind in either call.
    store_v0!(text_new, a_show_hud_text);
    #[test]
    fn show_hud_text_boundary() {
        run(text_new, 0x0011_7ae8, SEEDS, &|c, r, seed| {
            base(c, r);
            put32(c, M + RM_HUDFX, if seed % 4 == 0 { 0 } else { HUD });
            seta(c, 1, r.next_u32() % 60);
            seta(c, 2, r.next_u32());
            seta(c, 3, r.next_u32());
            c.f[12] = r.edge_f32();
            put32(c, RES, 0);
            unwinds(c, r, seed, 4, 2);
        });
    }

    // `ShowTrickName`: a random flag, id and script manager pointer; unwind in any of the
    // three calls.
    #[test]
    fn show_trick_name_boundary() {
        run(a_show_trick_name, 0x0011_8ff8, SEEDS, &|c, r, seed| {
            base(c, r);
            seta(c, 1, ID);
            seta(c, 2, r.next_u32());
            seta(c, 3, r.next_u32());
            put32(c, ID, r.next_u32());
            put32(c, ID + 4, r.next_u32());
            put32(c, GAME_GP + GP_SCRIPT_MAN, r.next_u32());
            unwinds(c, r, seed, 4, 3);
        });
    }

    // `BankPendingScore`: trick points, combo points (+0xa0) and bonus plus +0x84 each below,
    // at and above zero; unwind in any of the up to fifteen calls.
    store_v0!(bank_new, a_bank_pending_score);
    #[test]
    fn bank_pending_score_boundary() {
        run(bank_new, 0x0011_a7a8, 400, &|c, r, seed| {
            base(c, r);
            put32(c, M + RM_COMBO_POINTS, pick(r, &[-9, 0, 0, 1, 700, -1]));
            put32(c, M + RM_BONUS, pick(r, &[-100, 0, 3, 20, -7, 50]));
            put32(c, RES, 0);
            unwinds(c, r, seed, 3, 15);
        });
    }

    // `OnWipeout`: the flag zero and not (the registers are sign-extended words, so the 64-bit
    // test of the old body is the 32-bit one); random counters; the result -0.25 or 0.0 by the
    // rounded points after the bank; unwind in any of the up to six calls.
    store_f0!(wipeout_new, a_on_wipeout);
    #[test]
    fn on_wipeout_boundary() {
        run(wipeout_new, 0x0011_9b08, 400, &|c, r, seed| {
            base(c, r);
            seta(c, 1, if seed % 2 == 0 { 0 } else { r.next_u32() | 1 });
            put32(c, RESF, 0);
            unwinds(c, r, seed, 3, 6);
        });
    }

    // `GetRecoveryBoost`: the flag zero and not, a random constant; unwind in the HUD call.
    store_f0!(boost_new, a_get_recovery_boost);
    #[test]
    fn get_recovery_boost_boundary() {
        run(boost_new, 0x0011_9bb0, SEEDS, &|c, r, seed| {
            base(c, r);
            seta(c, 1, if seed % 2 == 0 { 0 } else { r.next_u32() | 1 });
            lit_put(c, LIT_RECOVERY_BOOST, r.edge_f32());
            put32(c, RESF, 0);
            unwinds(c, r, seed, 3, 1);
        });
    }

    // `ReturnZero_a0c0`: 0.0 (the register file starts scrambled, so a stale `f0` shows).
    store_f0!(zero_new, a_return_zero);
    #[test]
    fn return_zero_boundary() {
        run(zero_new, 0x0011_a0c0, 40, &|c, _r, _seed| {
            put32(c, RESF, 0xdead_beef);
        });
    }

    // `AnnounceTrick`: no trick id (the description call answers 0), a trick with no bonus
    // (the lookup answers 0 or less) and with one (up to 100; the power and the factor are
    // edge floats), repeat counts below, at and above zero, random `a1`..`t0`; unwind in any
    // of the up to eight calls.
    #[test]
    fn announce_trick_boundary() {
        run(a_announce_trick, 0x0011_a168, 400, &|c, r, seed| {
            base(c, r);
            for i in 1..4 {
                seta(c, i, r.next_u32());
            }
            c.g[T0][0] = sx(r.next_u32());
            c.g[T1][0] = sx(r.next_u32());
            put32(c, M + RM_CUR_TRICK_POWER, r.edge_f32());
            lit_put(c, LIT_ANNOUNCE_FACTOR, r.edge_f32());
            unwinds(c, r, seed, 4, 8);
        });
    }
}
