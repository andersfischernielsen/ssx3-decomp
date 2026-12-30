//! `src/ai/ridermetrix.cpp`, native (cluster n7, list `list-n7-ai-ridermetrix-4`): the trick
//! scoring: `RiderMetrix_FinishTrick` (the landing commit: names, scores and banks the trick),
//! `LandTrick`, `InterruptTrick` (the takeoff), `AddTrick`, `AddTrickHistory`,
//! `CountTrickRepeats`, `AddComboPoints`, `BankCombo` and `SaveState`.
//!
//! The struct offsets are the ones of `ridermetrix.rs` / `ridermetrix_3.rs` (`cRiderMetrix`
//! fields by the C++ names; the run totals start at `+0xfc`). Floats go through [`FpuF32`] in
//! the old operation order (they reach RAM, a branch or a call). The `.lit4` constants are read
//! from `gp - off` where the old body read them.
//!
//! Calls into code that is still register-level (including this unit's own members and the
//! other units of the area) are `gcall`/`gvcall` by address, so the call log of the old body is
//! kept call for call. The register state the old bodies leave for a callee and the oracle
//! compares: `f12` is written (`c.f[12]`) exactly where the old body wrote it (the HUD scales,
//! the combo clock's 1.5 s), `t0`/`t1` are set for the six-register callees (`FinishTrick`,
//! `BuildTrickDesc`). Argument registers the old bodies leave stale for callees that take fewer
//! arguments are not passed.
//!
//! `FinishTrick` lends `BuildTrickDesc`, `LookupBonusTrick`, `CountTrickRepeats` and
//! `ShowTrickName` 0x10 bytes of guest memory (`scratch::lend`; the trick name, 8 bytes).
//!
//! Not reproduced on purpose: cycle charges, stack frames, callee-saved register saves, the
//! FPU scratch the old bodies left, `HI`/`LO`, the old `v0` leftovers of the void members.
//! Kernel services: none.
//!
//! Tick rate: none of these functions converts a tick quantity. `AddTrick` stores the grab
//! power per 60 Hz tick (`+0x3c`, `1/600000` per point); the consumer (`RiderMetrix_Update`)
//! converts it for the game's rate.

use crate::abi::{arg, set_fret, set_ret};
use crate::call::{Unwound, gcall, gvcall};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::guest_struct::GuestField;
use ssx3_game_base::race::{
    GameModule, HudFx, TrickNameDef, read_hud_fx, read_metrix, with_metrix,
};
use ssx3_game_base::scratch::lend;

type R<T> = Result<T, Unwound>;

const NO_ARGS: [u32; 0] = [];

/// The value of `gp` the game runs with: `.lit4` constants are at `gp - off`.
const GP_BASE: u32 = 0x004a_30f0;

// --- `cRiderMetrix` fields the raw code here still addresses. ----------------------------------

/// The trick history: ten 8-byte trick names (`TrickNameDef`, unnamed bytes), raw.
const M_HISTORY: u32 = 0xa8;
/// `totals.tricks_at_level` (a grade past the six counters lands on the words after them).
const T_TRICKS_AT_LEVEL: u32 = 0x16c;
/// The bytes of the metrics block `SaveState` writes.
const SAVED_BYTES: u32 = 0x1ac;

/// The HUD bank's combo slot (index 3, 0x9c bytes each): a free slot's value (id 0x34) is not
/// continued by the combo.
const HUDFX_COMBO_SLOT: u32 = 0x1d4;

// --- `.lit4` constants (`gp - off`). -----------------------------------------------------------

/// `0.05` (the combo multiplier's step) and `0.7` (the HUD scale of the total flash).
const LIT_COMBO_STEP: u32 = 0x7b14;
const LIT_FLASH_SCALE: u32 = 0x7b10;
/// `AddTrick`: the points factor (`0.0001`) and the grab rate factor (`1/600000`).
const LIT_TRICK_POINTS: u32 = 0x7a1c;
const LIT_TRICK_RATE: u32 = 0x7a18;
/// `LandTrick`'s style bonus (`0.13`).
const LIT_STYLE_BONUS: u32 = 0x7a00;
/// `FinishTrick`: the monster-trick power factor, the radians to degrees factors of the spin and
/// the flip, the 0.7 s flash scale.
const LIT_MONSTER_POWER: u32 = 0x79f4;
const LIT_SPIN_DEGREES: u32 = 0x79f0;
const LIT_FLIP_DEGREES: u32 = 0x79ec;
const LIT_TRICK_FLASH_SCALE: u32 = 0x79e8;

/// `D_004A28A8` (a pointer to the manager block), read through `gp - 0x848`.
const LIT_MANAGER_PTR: u32 = 0x848;

/// The career settings bytes: the event kind at `+0x48` (4: free ride) and the game path at
/// `+0x49` (0: the world circuit); both: a career free ride, which pays cash instead of points.
const RACE_SETTINGS: u32 = 0x0053_5bc8;

/// `10.0f`, `0.5f`, `2.0f`, `-1.0f`, `1.5f`, `2.5f` as the old bodies load them.
const F_10_0: u32 = 0x4120_0000;
const F_0_5: u32 = 0x3f00_0000;
const F_2_0: u32 = 0x4000_0000;
const F_NEG_1: u32 = 0xbf80_0000;
const F_1_5: u32 = 0x3fc0_0000;
const F_2_5: u32 = 0x4020_0000;

// --- Guest functions called by address. -------------------------------------------------------

/// `RiderMetrix_ShowHUDNumber(m, type, value, extra)` with the scale in `f12`.
const SHOW_HUD_NUMBER: u32 = 0x0011_7b88;
/// `cHUDFX_ShowNumberDelayed(slot, type, value, extra)` with a delay in `f12`.
const HUDFX_SHOW_NUMBER_DELAYED: u32 = 0x0011_71a8;
/// `RiderMetrix_UpdatePeakA4(m)` with the seconds in `f12`.
const UPDATE_PEAK_A4: u32 = 0x0011_7708;
const FINISH_TRICK: u32 = 0x0011_a228;
const GET_SCORE_TIER: u32 = 0x0011_9310;
/// `RiderMetrix_BuildTrickDesc(m, buf, stance, alternate, style, flag)`: six register arguments.
const BUILD_TRICK_DESC: u32 = 0x0011_a8c8;
/// `Trick_LookupBonusTrick(m, desc)`.
const LOOKUP_BONUS_TRICK: u32 = 0x0011_b1a8;
const AUDIO_GET_INSTANCE: u32 = 0x0028_b180;
/// `SSXAudioSystem_OnTrickLanded(audio, rider, ubers, total_ubers)`.
const AUDIO_ON_TRICK_LANDED: u32 = 0x0029_b430;
/// `SSXAudioSystem_OnBonusTrick(audio, rider)`.
const AUDIO_ON_BONUS_TRICK: u32 = 0x0029_b7e0;
/// `BELibrary_GetInstance()`, `BELibrary_GetInterface(lib, kind)`, and the trick table's
/// `BEBAGTInt_GetTrickPoints(iface, id)`, `BEBAGTInt_GetTrickPoints2(iface, id)`.
const BE_GET_INSTANCE: u32 = 0x0014_dc80;
const BE_GET_INTERFACE: u32 = 0x0014_dd58;
const BE_GET_TRICK_POINTS: u32 = 0x0015_0528;
const BE_GET_TRICK_POINTS_2: u32 = 0x0015_0540;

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

/// `div n, d` as the hardware answers: `(quotient, remainder)`; `d == 0` gives `(n < 0 ? 1 : -1,
/// n)`, `MIN / -1` gives `(MIN, 0)`.
fn sdiv(n: i32, d: i32) -> (i32, i32) {
    if d == 0 {
        (if n < 0 { 1 } else { -1 }, n)
    } else if n == i32::MIN && d == -1 {
        (i32::MIN, 0)
    } else {
        (n / d, n % d)
    }
}

/// `deg` rounded to the nearest multiple of 180 (a remainder of exactly +-90 stays down).
fn round_degrees(deg: i32) -> i32 {
    let (_, r) = sdiv(deg, 180);
    if r < -90 {
        deg.wrapping_sub(r).wrapping_sub(180)
    } else if r < 91 {
        deg.wrapping_sub(r)
    } else {
        deg.wrapping_sub(r).wrapping_add(180)
    }
}

/// `abs` of an int as the code computes it (`0 - x` for a negative; `MIN` stays).
fn abs32(x: u32) -> u32 {
    if (x as i32) < 0 {
        0u32.wrapping_sub(x)
    } else {
        x
    }
}

/// Eight bytes from `src` to `dst` (`ldl`/`ldr` then `sdl`/`sdr`: any alignment).
fn copy8(c: &mut Cpu, src: u32, dst: u32) {
    let mut bytes = [0u8; 8];
    for (i, b) in bytes.iter_mut().enumerate() {
        *b = c.lbu(src.wrapping_add(i as u32)) as u8;
    }
    for (i, b) in bytes.iter().enumerate() {
        c.sb(dst.wrapping_add(i as u32), *b as u64);
    }
}

/// The 8-byte trick name at `a` (guest memory outside the metrix: a definition or a scratch
/// buffer).
fn name_at(c: &mut Cpu, a: u32) -> TrickNameDef {
    TrickNameDef::from_le(&c.bus.read_bytes(a, 8))
}

/// Whether the event is a career free ride (event kind 4 and game path 0: the world circuit).
fn career_free_ride(c: &mut Cpu) -> bool {
    if c.lb(RACE_SETTINGS + 0x48) != 4 {
        return false;
    }
    c.lb(RACE_SETTINGS + 0x49) == 0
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

// --- The functions. -----------------------------------------------------------------------------

/// `float RiderMetrix_FinishTrick(m, stance, alternate, style, flag, takeoff)` (0x11a228,
/// `earnNameAndPoints`): ends the trick in progress. The live trick HUD messages (1, 2, 4,
/// 0x1c..0x20) go; once every player has finished nothing more happens (0.0). Otherwise the
/// trick is named (`BuildTrickDesc` into lent memory) and, with rounded trick points above
/// zero: a named trick may earn the monster bonus (`LookupBonusTrick`: power up by `bonus * k`,
/// the bonus announced at 1.5, the audio line) and is counted in the history
/// (`CountTrickRepeats`, `ShowTrickName`); the points are divided by `1 + repeats`; the combo
/// chain grows (`AddComboPoints`), the totals take the points, the style points, the landing
/// and its grade, the best trick (with its name), the spin and flip degrees (rounded to 180),
/// the grab time and counts, the ubers (with the audio line), the air, grab, rail and handplant
/// bests and the bonus points; the HUD shows `0x23` (`0x24` for a repeat) and `0x18`, or in a
/// career free ride the cash `min(total / 500, 20)` is awarded. The result is the trick power
/// over `1 + repeats` (0.0 without points). Unless a rail or press continues the line (the
/// landing's `style` and `flag`, a takeoff's `+0x20` and `+0x28`) and while the trick power is
/// above zero or the combo clock stopped, the combo gets at least 1.5 s more (`UpdatePeakA4`).
pub fn finish_trick(
    c: &mut Cpu,
    m: u32,
    stance: u32,
    alt: u32,
    style: u32,
    flag: u32,
    takeoff: u32,
) -> R<FpuF32> {
    for id in [1u32, 2, 4, 0x1c, 0x1d, 0x1e, 0x1f, 0x20] {
        crate::race_state::call_rider_metrix_remove_hud_message(c, m, id)?;
    }
    let block = rd32(c, GP_BASE.wrapping_sub(LIT_MANAGER_PTR));
    let managers = rd32(c, block.wrapping_add(0x84));
    let ai = c.read_object::<GameModule, _>(managers, |g| g.ai);
    crate::rider_roster::call_all_players_finished(c, ai)?;
    // Compared as a whole register.
    if c.g[V0][0] != 0 {
        return Ok(FpuF32::ZERO);
    }

    // The trick name the callees fill and read.
    lend(c, 0x10, |c, buf| {
        c.g[T0][0] = sx(style);
        c.g[T1][0] = sx(flag);
        gcall(c, BUILD_TRICK_DESC, [m, buf, stance, alt])?;
        let named = c.g[V0][0] != 0;
        let mut delta = FpuF32::ZERO;
        crate::ridermetrix::call_get_rounded_trick_points(c, m)?;
        if (c.g[V0][0] as i64) > 0 {
            let mut repeats: i64 = 0;
            if named {
                gcall(c, LOOKUP_BONUS_TRICK, [m, buf])?;
                let bonus = c.g[V0][0] as i64;
                if bonus > 0 {
                    let k = lit(c, LIT_MONSTER_POWER);
                    c.f[12] = F_1_5;
                    with_metrix(c, m, |x| {
                        let power = FpuF32::from_f32(x.cur_trick_power);
                        x.cur_trick_power = (power + FpuF32::from_i32(bonus as i32) * k).to_f32();
                    });
                    gcall(c, SHOW_HUD_NUMBER, [m, 0x32, bonus as u32])?;
                    let audio = gcall(c, AUDIO_GET_INSTANCE, NO_ARGS)?;
                    let rider = read_metrix(c, m, |x| x.rider);
                    gcall(c, AUDIO_ON_BONUS_TRICK, [audio, rider])?;
                }
                call_count_trick_repeats(c, m, buf)?;
                repeats = c.g[V0][0] as i64;
                crate::ridermetrix_5::call_show_trick_name(c, m, buf, (0 < repeats) as u32)?;
            }
            let divisor = (repeats as i32).wrapping_add(1);
            let pending = crate::ridermetrix::call_get_rounded_trick_points(c, m)? as i32;
            let points = crate::ridermetrix_5::call_get_trick_score(c, m)? as i32;
            let grade = gcall(c, GET_SCORE_TIER, [m, pending as u32])?;
            let inverted = crate::ridermetrix_3::call_get_trick_bonus(c, m)?;
            let (chain_points, _) = sdiv(pending, divisor);
            call_add_combo_points(c, m, chain_points as u32)?;
            crate::ridermetrix::call_get_trick_points(c, m)?;
            let power = FpuF32(c.f[0]);
            let (per_trick, _) = sdiv(points, divisor);
            delta = power.div(FpuF32::from_i32(divisor));

            // The totals: points, style points, landings, the grade's count, the best trick,
            // the spin and flip degrees (rounded to half turns), the grab time and counts.
            let spin_k = lit(c, LIT_SPIN_DEGREES);
            let flip_k = lit(c, LIT_FLIP_DEGREES);
            let (_, tens) = sdiv(per_trick, 10);
            let points = per_trick.wrapping_sub(tens) as u32;
            let (new_best, has_ubers) = with_metrix(c, m, |x| {
                let t = &mut x.totals;
                t.total_style_points = t.total_style_points.wrapping_add(inverted as i32);
                t.num_tricks_landed = t.num_tricks_landed.wrapping_add(1);
                t.total_points = t
                    .total_points
                    .wrapping_add(points.wrapping_add(inverted) as i32);
                let mut new_best = false;
                if t.best_trick_points < pending {
                    t.best_trick_points = pending;
                    new_best = true;
                }
                let spin =
                    round_degrees((FpuF32::from_f32(x.cur_trick_spin_ang) * spin_k).to_i32());
                let flip =
                    round_degrees((FpuF32::from_f32(x.cur_trick_flip_ang) * flip_k).to_i32());
                let t = &mut x.totals;
                t.spin_degs = t.spin_degs.wrapping_add(abs32(spin as u32) as i32);
                t.flip_degs = t.flip_degs.wrapping_add(abs32(flip as u32) as i32);
                t.grab_time = (FpuF32::from_f32(t.grab_time)
                    + FpuF32::from_f32(x.cur_trick_total_grab_hold_sec))
                .to_f32();
                let t = &mut x.totals;
                t.num_grabs = t.num_grabs.wrapping_add(x.cur_trick_num_grabs);
                t.num_handplants = t.num_handplants.wrapping_add(x.cur_trick_num_handplants);
                (new_best, x.cur_trick_num_ubers > 0)
            });
            if grade < 6 {
                with_metrix(c, m, |x| {
                    let n = &mut x.totals.tricks_at_level[grade as usize];
                    *n = n.wrapping_add(1);
                });
            } else {
                // A grade outside the six counters lands on the words after them.
                let level = m.wrapping_add(T_TRICKS_AT_LEVEL).wrapping_add(grade << 2);
                c.lend_span(level, 4, |c| {
                    let n = rd32(c, level);
                    wr32(c, level, n.wrapping_add(1));
                });
            }
            if new_best {
                let name = name_at(c, buf);
                with_metrix(c, m, |x| x.totals.best_trick = name);
            }
            if has_ubers {
                let audio = gcall(c, AUDIO_GET_INSTANCE, NO_ARGS)?;
                let (rider, ubers, total_ubers) = read_metrix(c, m, |x| {
                    (
                        x.rider,
                        x.cur_trick_num_ubers as u32,
                        x.totals.num_uber_tricks as u32,
                    )
                });
                gcall(c, AUDIO_ON_TRICK_LANDED, [audio, rider, ubers, total_ubers])?;
            }

            // The uber counts, the bests and the bonus points.
            let total = with_metrix(c, m, |x| {
                let bonus_points = x.cur_trick_bonus_points as u32;
                let total = points.wrapping_add(bonus_points).wrapping_add(inverted);
                let t = &mut x.totals;
                t.num_uber_tricks = t.num_uber_tricks.wrapping_add(x.cur_trick_num_ubers);
                t.num_super_uber_tricks = t
                    .num_super_uber_tricks
                    .wrapping_add(x.cur_trick_num_super_ubers);
                t.num_uber_grind_tricks = t
                    .num_uber_grind_tricks
                    .wrapping_add(x.cur_trick_num_uber_grinds);
                let best =
                    |old: f32, new: f32| FpuF32::from_f32(new).max(FpuF32::from_f32(old)).to_f32();
                t.biggest_air_time = best(t.biggest_air_time, x.cur_trick_air_sec);
                t.biggest_grab_time = best(t.biggest_grab_time, x.cur_trick_max_grab_hold_sec);
                t.biggest_rail_dist = best(t.biggest_rail_dist, x.cur_trick_railslide_dist);
                t.biggest_handplant_time =
                    best(t.biggest_handplant_time, x.cur_trick_handplant_hold_sec);
                t.total_points = t.total_points.wrapping_add(bonus_points as i32);
                total
            });

            // Shown as points, or paid as cash in a career free ride.
            let be = gcall(c, BE_GET_INSTANCE, NO_ARGS)?;
            gcall(c, BE_GET_INTERFACE, [be, 0])?;
            if !career_free_ride(c) {
                c.f[12] = F_2_5;
                let kind = if repeats > 0 { 0x24 } else { 0x23 };
                gcall(c, SHOW_HUD_NUMBER, [m, kind, total, grade])?;
                c.f[12] = lit(c, LIT_TRICK_FLASH_SCALE).0;
                gcall(c, SHOW_HUD_NUMBER, [m, 0x18, total, 0])?;
            } else {
                let (cash, _) = sdiv(total as i32, 500);
                let amount = if cash < 21 { cash } else { 20 };
                crate::ridermetrix_7::call_award_points(c, m, 0, amount as u32, 0)?;
            }
        }

        // Unless a rail or a press goes on, the combo gets time while the trick has power.
        if takeoff == 0 {
            if style != 0 || flag != 0 {
                return Ok(delta);
            }
        } else if read_metrix(c, m, |x| {
            x.cur_trick_railslide_mode != 0 || x.cur_trick_press_mode != 0
        }) {
            return Ok(delta);
        }
        let (power, reset) = read_metrix(c, m, |x| {
            (
                FpuF32::from_f32(x.cur_trick_power),
                FpuF32::from_f32(x.combo_reset_delay),
            )
        });
        if !FpuF32::ZERO.lt(power) && !reset.lt(FpuF32::ZERO) {
            return Ok(delta);
        }
        c.f[12] = F_1_5;
        gcall(c, UPDATE_PEAK_A4, [m])?;
        Ok(delta)
    })
}

fn a_finish_trick(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = finish_trick(
        c,
        arg(c, 0),
        arg(c, 1),
        arg(c, 2),
        arg(c, 3),
        arg(c, 4),
        arg(c, 5),
    );
    done_f(c, ra, r);
}

/// `void RiderMetrix_SaveState(m, stream)` (0x1174b0, `writeToReplayFrame`): the first 0x1ac
/// bytes of the metrics go to the stream through its virtual slot 1 (`write(this, bytes)`).
pub fn save_state(c: &mut Cpu, m: u32, stream: u32) -> R<()> {
    c.peek_span(m, SAVED_BYTES, |c| {
        gvcall(c, stream, 0, 1, &[m, SAVED_BYTES])
    })?;
    Ok(())
}

fn a_save_state(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = save_state(c, arg(c, 0), arg(c, 1));
    done_void(c, ra, r);
}

/// `void RiderMetrix_BankCombo(m)` (0x117718, `earnComboChain`): a combo of at least two links
/// with positive points is banked: the points join the total (+0x198), the links the count
/// (+0x134), the best combo points (+0x188) and the longest combo (+0x184) are raised. Then, in
/// a career free ride, `AwardPoints(m, 2, min(points / 500, 20))` pays cash; else the HUD shows
/// the combo (type 0x26 at 1.5 with the link count) and the total flash (0x18 at 0.7). The combo
/// is always reset.
pub fn bank_combo(c: &mut Cpu, m: u32) -> R<()> {
    let count = read_metrix(c, m, |x| x.num_combos);
    if count >= 2 {
        let points = read_metrix(c, m, |x| x.combo_points);
        if points > 0 {
            with_metrix(c, m, |x| {
                let t = &mut x.totals;
                t.total_points = t.total_points.wrapping_add(points);
                t.num_combo_chain_links = t.num_combo_chain_links.wrapping_add(count);
                if t.best_combo_points < points {
                    t.best_combo_points = points;
                }
                if t.longest_combo < x.num_combos {
                    t.longest_combo = x.num_combos;
                }
            });
            let be = gcall(c, BE_GET_INSTANCE, NO_ARGS)?;
            gcall(c, BE_GET_INTERFACE, [be, 0])?;
            let career = career_free_ride(c);
            let points = read_metrix(c, m, |x| x.combo_points) as u32;
            if !career {
                c.f[12] = F_1_5;
                let links = read_metrix(c, m, |x| x.num_combos) as u32;
                gcall(c, SHOW_HUD_NUMBER, [m, 0x26, points, links])?;
                let points = read_metrix(c, m, |x| x.combo_points) as u32;
                c.f[12] = lit(c, LIT_FLASH_SCALE).0;
                gcall(c, SHOW_HUD_NUMBER, [m, 0x18, points, 0])?;
            } else {
                let (cash, _) = sdiv(points as i32, 500);
                let amount = if cash < 21 { cash } else { 20 };
                crate::ridermetrix_7::call_award_points(c, m, 2, amount as u32, 0)?;
            }
        }
    }
    crate::ridermetrix_5::call_reset_combo(c, m)?;
    Ok(())
}

fn a_bank_combo(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = bank_combo(c, arg(c, 0));
    done_void(c, ra, r);
}

/// `float RiderMetrix_AddTrick(m, id)` (0x119708, `evGrabHold`): the trick table's (BE
/// interface 6) points times a factor join the power (+0x14), its second value times `1/600000`
/// becomes the grab power per tick (+0x3c); a negative hold timer (+0x40) is zeroed, an uber trick
/// (`id >= 35`) sets the uber flag (+0x5c), and the combo clock stops (`ClearPeakA4`). 0.0.
pub fn add_trick(c: &mut Cpu, m: u32, id: i32) -> R<FpuF32> {
    let be = gcall(c, BE_GET_INSTANCE, NO_ARGS)?;
    let table = gcall(c, BE_GET_INTERFACE, [be, 6])?;
    let points = gcall(c, BE_GET_TRICK_POINTS, [table, id as u32])? as i32;
    let scaled = FpuF32::from_i32(points) * lit(c, LIT_TRICK_POINTS);
    let second = gcall(c, BE_GET_TRICK_POINTS_2, [table, id as u32])? as i32;
    let rate = FpuF32::from_i32(second) * lit(c, LIT_TRICK_RATE);
    with_metrix(c, m, |x| {
        let power = FpuF32::from_f32(x.cur_trick_power);
        let hold = FpuF32::from_f32(x.cur_grab_hold_sec);
        x.cur_trick_power = (power + scaled).to_f32();
        x.cur_grab_power_per_tick = rate.to_f32();
        if hold.lt(FpuF32::ZERO) {
            x.cur_grab_hold_sec = 0.0;
        }
        if id >= 35 {
            x.cur_trick_is_uber = 1;
        }
    });
    crate::ridermetrix::call_clear_peak_a4(c, m)?;
    Ok(FpuF32::ZERO)
}

fn a_add_trick(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = add_trick(c, arg(c, 0), arg(c, 1) as i32);
    done_f(c, ra, r);
}

/// `float RiderMetrix_LandTrick(m, stance, alternate, style, flag)` (0x119d40, `evLand`): a
/// styled landing with positive power adds the style bonus to it; the trick is banked
/// (`FinishTrick(m, stance, alternate, style, flag, 0)`) and reset, and the landing is
/// recorded: stance, alternate, style and flag (+0x0, +0x4, +0xc, +0x10), the style and the
/// flag also as the current ones with their timers cleared (+0x20/+0x24, +0x28/+0x2c). An
/// uber grind (+0x70) running before survives the reset and is marked active again (+0x5c,
/// timer +0x6c). The result is `FinishTrick`'s.
pub fn land_trick(c: &mut Cpu, m: u32, stance: u32, alt: u32, style: u32, flag: u32) -> R<FpuF32> {
    if style != 0 {
        let power = FpuF32::from_f32(read_metrix(c, m, |x| x.cur_trick_power));
        if FpuF32::ZERO.lt(power) {
            let bonus = lit(c, LIT_STYLE_BONUS);
            with_metrix(c, m, |x| x.cur_trick_power = (power + bonus).to_f32());
        }
    }
    let grind = read_metrix(c, m, |x| x.cur_trick_uber_grind) as u32;
    c.g[T0][0] = sx(flag);
    c.g[T1][0] = 0;
    gcall(c, FINISH_TRICK, [m, stance, alt, style])?;
    let result = FpuF32(c.f[0]);
    crate::rider_motion::call_reset_trick(c, m)?;
    with_metrix(c, m, |x| {
        x.init_trick_is_fakie = stance as i32;
        x.init_trick_is_pipe = alt as i32;
        x.init_trick_railslide_mode = style as i32;
        x.init_trick_press_mode = flag as i32;
        if style != 0 {
            x.cur_trick_railslide_mode = style as i32;
            x.cur_trick_railslide_dist = 0.0;
        }
        if flag != 0 {
            x.cur_trick_press_mode = flag as i32;
            x.cur_trick_press_sec = 0.0;
        }
        if grind != 0 {
            x.cur_trick_uber_grind = grind as i32;
            x.cur_trick_is_uber = 1;
            x.cur_trick_uber_grind_hold_sec = 0.0;
        }
    });
    Ok(result)
}

fn a_land_trick(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = land_trick(c, arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3), arg(c, 4));
    done_f(c, ra, r);
}

/// `float RiderMetrix_InterruptTrick(m, stance, alternate)` (0x119e38, `evTakeoff`): the rail
/// mode (+0x20) and the press (+0x28) the trick leaves from become the initial ones (+0xc,
/// +0x10). During an uber grind (+0x70 set) only the spin angle (+0x34) is cleared, the rail
/// distance (+0x24) set to -1 and the rail mode cleared; else the trick is banked
/// (`FinishTrick(m, 0, 0, 0, 0, 1)`) and reset, and the result is its. The takeoff's stance
/// (+0x0) and pipe flag (+0x4) are stored and the air time (+0x30) cleared. 0.0 during a grind.
pub fn interrupt_trick(c: &mut Cpu, m: u32, stance: u32, alt: u32) -> R<FpuF32> {
    let mut result = FpuF32::ZERO;
    let (grind, rail_mode, press_mode) = read_metrix(c, m, |x| {
        (
            x.cur_trick_uber_grind,
            x.cur_trick_railslide_mode,
            x.cur_trick_press_mode,
        )
    });
    if grind != 0 {
        with_metrix(c, m, |x| {
            x.cur_trick_spin_ang = 0.0;
            x.cur_trick_railslide_dist = FpuF32(F_NEG_1).to_f32();
            x.cur_trick_railslide_mode = 0;
        });
    } else {
        c.g[T0][0] = 0;
        c.g[T1][0] = 1;
        gcall(c, FINISH_TRICK, [m, 0, 0, 0])?;
        result = FpuF32(c.f[0]);
        crate::rider_motion::call_reset_trick(c, m)?;
    }
    with_metrix(c, m, |x| {
        x.init_trick_railslide_mode = rail_mode;
        x.init_trick_press_mode = press_mode;
        x.init_trick_is_pipe = alt as i32;
        x.init_trick_is_fakie = stance as i32;
        x.cur_trick_air_sec = 0.0;
    });
    Ok(result)
}

fn a_interrupt_trick(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = interrupt_trick(c, arg(c, 0), arg(c, 1), arg(c, 2));
    done_f(c, ra, r);
}

/// `void RiderMetrix_AddComboPoints(m, points)` (0x117638, `addToComboChain`): for `points > 0`
/// the combo count (+0x9c) goes up, the points are scaled by `clamp((count + 10) * 0.05, 0.5, 2)`
/// and added to the combo points (+0xa0), the reset delay (+0xa4) is set to -1; with a HUD bank
/// the combo slot (index 3) is updated (`ShowNumberDelayed(slot, 3, shown, count)` at 0.0, the
/// shown value 0 when the slot's id is 0x34).
pub fn add_combo_points(c: &mut Cpu, m: u32, points: i32) -> R<()> {
    if points <= 0 {
        return Ok(());
    }
    let step = lit(c, LIT_COMBO_STEP);
    let (n, bank) = with_metrix(c, m, |x| {
        let n = (x.num_combos as u32).wrapping_add(1);
        let raw = (FpuF32::from_i32(n as i32) + FpuF32(F_10_0)) * step;
        x.num_combos = n as i32;
        let lo = FpuF32(F_0_5);
        let k = if lo.le(raw) {
            raw.min(FpuF32(F_2_0))
        } else {
            lo
        };
        x.combo_reset_delay = FpuF32(F_NEG_1).to_f32();
        let gain = (FpuF32::from_i32(points) * k).to_i32();
        x.combo_points = x.combo_points.wrapping_add(gain);
        (n, x.hu_dfx)
    });
    if bank == 0 {
        return Ok(());
    }
    let slot = bank.wrapping_add(HUDFX_COMBO_SLOT);
    let shown = read_hud_fx(c, slot, |f| {
        if f.id == HudFx::NULL {
            0
        } else {
            f.display_int as u32
        }
    });
    c.f[12] = 0;
    gcall(c, HUDFX_SHOW_NUMBER_DELAYED, [slot, 3, shown, n])?;
    Ok(())
}

fn a_add_combo_points(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = add_combo_points(c, arg(c, 0), arg(c, 1) as i32);
    done_void(c, ra, r);
}

/// `void RiderMetrix_AddTrickHistory(m, id)` (0x119068, `addGrab`): `id` is put in the first free
/// slot of the three grabs at +0x60 (a slot already holding `id` followed by a free one is
/// rewritten with it); nothing happens when all three are taken.
pub fn add_trick_history(c: &mut Cpu, m: u32, id: u32) {
    with_metrix(c, m, |x| {
        let grabs = &mut x.cur_trick_grab_list;
        let id = id as i32;
        if grabs[0] == 0 {
            grabs[0] = id;
            return;
        }
        let mut i = 0usize;
        loop {
            let next = i + 1;
            if grabs[i] == id && i < 2 && grabs[next] == 0 {
                grabs[i] = id;
                return;
            }
            if next >= 3 {
                return;
            }
            if grabs[next] != 0 {
                i = next;
                continue;
            }
            grabs[next] = id;
            return;
        }
    });
}

fn a_add_trick_history(c: &mut Cpu) {
    add_trick_history(c, arg(c, 0), arg(c, 1));
    c.pc = c.g[RA][0] as u32;
}

/// `int RiderMetrix_CountTrickRepeats(m, def)` (0x1190f0, `addToHistory`): only while no trick
/// is running (+0x8, +0x20, +0x70, +0x7c, +0x28 all zero). Unless the name's flags mark it as
/// excluded (`def[1] & 0x3f800 == 0x800`, `def[0] & 0xfc00000 == 0x400000`), the 8-byte name
/// is compared with the ten history entries (+0xa8); the result is the number of equal
/// entries. The name is then written into the history at the position (+0xf8), which advances
/// modulo 10. 0 (and nothing written) while a trick runs.
pub fn count_trick_repeats(c: &mut Cpu, m: u32, def: u32) -> u32 {
    let (busy, position) = read_metrix(c, m, |x| {
        let busy = x.init_trick_is_late_spin != 0
            || x.cur_trick_railslide_mode != 0
            || x.cur_trick_uber_grind != 0
            || x.cur_trick_handplant != 0
            || x.cur_trick_press_mode != 0;
        (busy, x.trick_history_ptr as u32)
    });
    if busy {
        return 0;
    }
    let flags = rd32(c, def.wrapping_add(4)) & 0x3_f800;
    let name = name_at(c, def);
    let counted = flags != 0x800 && rd32(c, def) & 0x0fc0_0000 != 0x0040_0000;
    let repeats = if counted {
        read_metrix(c, m, |x| {
            x.trick_history.iter().filter(|&&e| e == name).count() as u32
        })
    } else {
        0
    };
    // The position is kept modulo 10; an out-of-range one (never seen) writes where the old body
    // did, outside the history.
    let in_range = (position as usize) < 10;
    if !in_range {
        let at = m.wrapping_add(position << 3).wrapping_add(M_HISTORY);
        copy8(c, def, at);
    }
    with_metrix(c, m, |x| {
        if in_range {
            x.trick_history[position as usize] = name;
        }
        let next = (x.trick_history_ptr as u32).wrapping_add(1);
        let (_, rem) = sdiv(next as i32, 10);
        x.trick_history_ptr = rem;
    });
    repeats
}

fn a_count_trick_repeats(c: &mut Cpu) {
    let v = count_trick_repeats(c, arg(c, 0), arg(c, 1));
    set_ret(c, v);
    c.pc = c.g[RA][0] as u32;
}

/// The replacements of this unit: (address, adapter, name).
/// RiderMetrix_AddTrickHistory called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_add_trick_history(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00119068;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_add_trick_history)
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
        add_trick_history(c, x0, x1);
        c.pc = c.g[RA][0] as u32;
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// RiderMetrix_CountTrickRepeats called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_count_trick_repeats(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x001190f0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_count_trick_repeats)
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
        let v = count_trick_repeats(c, x0, x1);
        set_ret(c, v);
        c.pc = c.g[RA][0] as u32;
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// RiderMetrix_AddComboPoints called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_add_combo_points(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00117638;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_add_combo_points)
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
        let r = add_combo_points(c, x0, x1 as i32);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// RiderMetrix_BankCombo called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_bank_combo(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00117718;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_bank_combo)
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
        let r = bank_combo(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// RiderMetrix_InterruptTrick called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_interrupt_trick(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00119e38;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_interrupt_trick)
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
        let r = interrupt_trick(c, x0, x1, x2);
        done_f(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// RiderMetrix_LandTrick called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_land_trick(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
    x4: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00119d40;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_land_trick)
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
        let r = land_trick(c, x0, x1, x2, x3, x4);
        done_f(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// RiderMetrix_FinishTrick called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_finish_trick(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
    x4: u32,
    x5: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0011a228;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_finish_trick)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3, x4, x5]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            x0 as u64, x1 as u64, x2 as u64, x3 as u64, x4 as u64, x5 as u64, 0, 0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::T0][0] = ssx3_ee_rt::cpu::sx(x4);
    c.g[ssx3_ee_rt::cpu::reg::T1][0] = ssx3_ee_rt::cpu::sx(x5);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = finish_trick(c, x0, x1, x2, x3, x4, x5);
        done_f(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0011_a228, a_finish_trick, "RiderMetrix_FinishTrick"),
    (0x0011_74b0, a_save_state, "RiderMetrix_SaveState"),
    (0x0011_7718, a_bank_combo, "RiderMetrix_BankCombo"),
    (0x0011_9708, a_add_trick, "RiderMetrix_AddTrick"),
    (0x0011_9d40, a_land_trick, "RiderMetrix_LandTrick"),
    (0x0011_9e38, a_interrupt_trick, "RiderMetrix_InterruptTrick"),
    (
        0x0011_7638,
        a_add_combo_points,
        "RiderMetrix_AddComboPoints",
    ),
    (
        0x0011_9068,
        a_add_trick_history,
        "RiderMetrix_AddTrickHistory",
    ),
    (
        0x0011_90f0,
        a_count_trick_repeats,
        "RiderMetrix_CountTrickRepeats",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};

    // `cRiderMetrix` offsets the fixtures write raw.
    const M_CUR_TRICK_POWER: u32 = 0x14;
    const M_CUR_RAIL_MODE: u32 = 0x20;
    const M_CUR_RAIL_DIST: u32 = 0x24;
    const M_CUR_PRESS_MODE: u32 = 0x28;
    const M_CUR_AIR_SEC: u32 = 0x30;
    const M_CUR_SPIN_ANG: u32 = 0x34;
    const M_CUR_FLIP_ANG: u32 = 0x38;
    const M_CUR_GRAB_HOLD_SEC: u32 = 0x40;
    const M_TOTAL_GRAB_HOLD: u32 = 0x44;
    const M_MAX_GRAB_HOLD: u32 = 0x48;
    const M_NUM_GRABS: u32 = 0x4c;
    const M_NUM_UBERS: u32 = 0x54;
    const M_NUM_SUPER_UBERS: u32 = 0x58;
    const M_IS_UBER: u32 = 0x5c;
    const M_GRABS: u32 = 0x60;
    const M_UBER_GRIND: u32 = 0x70;
    const M_NUM_UBER_GRINDS: u32 = 0x74;
    const M_HANDPLANT_HOLD: u32 = 0x78;
    const M_NUM_HANDPLANTS: u32 = 0x80;
    const M_BONUS_POINTS: u32 = 0x84;
    const M_NUM_COMBOS: u32 = 0x9c;
    const M_COMBO_POINTS: u32 = 0xa0;
    const M_COMBO_RESET_DELAY: u32 = 0xa4;
    const M_HISTORY_POS: u32 = 0xf8;
    const T_GRAB_TIME: u32 = 0x144;
    const T_BIGGEST_AIR: u32 = 0x14c;
    const T_BIGGEST_GRAB: u32 = 0x150;
    const T_BIGGEST_RAIL: u32 = 0x154;
    const T_BIGGEST_HANDPLANT: u32 = 0x158;
    const T_LONGEST_COMBO: u32 = 0x184;
    const T_BEST_COMBO_POINTS: u32 = 0x188;
    const T_BEST_TRICK_POINTS: u32 = 0x18c;
    const M_RIDER: u32 = 0x1ac;
    const M_HUDFX: u32 = 0x1b0;

    const SEEDS: u32 = 300;
    /// This module's gate word and magic (other modules of the crate hook the same slots).
    const GATE: u32 = DATA + 0x65d0;
    const MAGIC: u32 = 0x5e07_005d;
    /// Fixture data (`DATA+0x10000..0x40000`): the unwind index and call counter of the fakes,
    /// the per-fake call counters, their scripted answers (0x20 bytes per fake: eight words),
    /// the stored results.
    const UNWIND: u32 = DATA + 0x1_0000;
    const TOTAL: u32 = DATA + 0x1_0004;
    const CNT: u32 = DATA + 0x1_0010;
    const ANS: u32 = DATA + 0x1_0100;
    const RES: u32 = DATA + 0x1_0800;
    const RESF: u32 = DATA + 0x1_0808;
    /// The metrics object, the HUD bank, the trick name, the stream object with its method
    /// table, the manager blocks `AI_AllPlayersFinished`'s argument comes from, the rider.
    const M: u32 = DATA + 0x2_0000;
    const BANK: u32 = DATA + 0x2_1000;
    const DEF: u32 = DATA + 0x2_2000;
    const OBJ: u32 = DATA + 0x2_3000;
    const VT: u32 = DATA + 0x2_3400;
    const MGR: u32 = DATA + 0x2_5000;
    const MGR2: u32 = DATA + 0x2_5100;
    const RIDER: u32 = DATA + 0x2_6000;
    /// Where a fake that unwinds leaves `pc` (not the return address).
    const UNWOUND_PC: u32 = 0xdead_ff00;

    const NFAKES: u32 = 27;
    const F_BE: u32 = 0;
    const F_IFACE: u32 = 1;
    const F_POINTS: u32 = 2;
    const F_POINTS_2: u32 = 3;
    const F_SHOW: u32 = 4;
    const F_DELAYED: u32 = 5;
    const F_REMOVE: u32 = 6;
    const F_RESET_TRICK: u32 = 7;
    const F_RESET_COMBO: u32 = 8;
    const F_AWARD: u32 = 9;
    const F_ALL_FINISHED: u32 = 10;
    const F_BUILD: u32 = 11;
    const F_ROUNDED: u32 = 12;
    const F_LOOKUP: u32 = 13;
    const F_AUDIO: u32 = 14;
    const F_BONUS_SOUND: u32 = 15;
    const F_LANDED_SOUND: u32 = 16;
    const F_REPEATS: u32 = 17;
    const F_TRICK_NAME: u32 = 18;
    const F_SCORE: u32 = 19;
    const F_TIER: u32 = 20;
    const F_BONUS: u32 = 21;
    const F_ADD_COMBO: u32 = 22;
    const F_POWER: u32 = 23;
    const F_PEAK: u32 = 24;
    const F_CLEAR_PEAK: u32 = 25;
    const F_FINISH: u32 = 26;

    // --- Fake callees (gated by `GATE`: the real bodies run when it is off). --------------------

    /// A fake's answer: the call may unwind (the call number is `UNWIND`), else `v0` (or `f0`
    /// for a float fake) is word `n % 8` of the fake's scripted answers, `n` being how often
    /// it has been called.
    fn fake_body(c: &mut Cpu, i: u32, float: bool) {
        let total = c.bus.read32(TOTAL);
        c.bus.write32(TOTAL, total + 1);
        if c.bus.read32(UNWIND) == total {
            c.pc = UNWOUND_PC;
            return;
        }
        let n = c.bus.read32(CNT + 4 * i);
        c.bus.write32(CNT + 4 * i, n + 1);
        let v = c.bus.read32(ANS + 0x20 * i + 4 * (n % 8));
        if float {
            c.f[0] = v;
        } else {
            c.g[V0][0] = sx(v);
        }
        c.pc = c.g[RA][0] as u32;
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident $idx:expr, $float:expr;)*) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c);
                    }
                    fake_body(c, $idx, $float);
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
        fake_be s01 OVERRIDE_0014DC80 f_0014dc80__generated F_BE, false;
        fake_iface s01 OVERRIDE_0014DD58 f_0014dd58__generated F_IFACE, false;
        fake_points s01 OVERRIDE_00150528 f_00150528__generated F_POINTS, false;
        fake_points_2 s01 OVERRIDE_00150540 f_00150540__generated F_POINTS_2, false;
        fake_show s00 OVERRIDE_00117B88 f_00117b88__generated F_SHOW, false;
        fake_delayed s00 OVERRIDE_001171A8 f_001171a8__generated F_DELAYED, false;
        fake_remove s00 OVERRIDE_001179E0 f_001179e0__generated F_REMOVE, false;
        fake_reset_trick s00 OVERRIDE_00117838 f_00117838__generated F_RESET_TRICK, false;
        fake_reset_combo s00 OVERRIDE_001175F8 f_001175f8__generated F_RESET_COMBO, false;
        fake_award s00 OVERRIDE_00119EF8 f_00119ef8__generated F_AWARD, false;
        fake_all_finished s00 OVERRIDE_0012A250 f_0012a250__generated F_ALL_FINISHED, false;
        fake_build s00 OVERRIDE_0011A8C8 f_0011a8c8__generated F_BUILD, false;
        fake_rounded s00 OVERRIDE_00117948 f_00117948__generated F_ROUNDED, false;
        fake_lookup s00 OVERRIDE_0011B1A8 f_0011b1a8__generated F_LOOKUP, false;
        fake_audio s07 OVERRIDE_0028B180 f_0028b180__generated F_AUDIO, false;
        fake_bonus_sound s08 OVERRIDE_0029B7E0 f_0029b7e0__generated F_BONUS_SOUND, false;
        fake_landed_sound s08 OVERRIDE_0029B430 f_0029b430__generated F_LANDED_SOUND, false;
        fake_repeats s00 OVERRIDE_001190F0 f_001190f0__generated F_REPEATS, false;
        fake_trick_name s00 OVERRIDE_00118FF8 f_00118ff8__generated F_TRICK_NAME, false;
        fake_score s00 OVERRIDE_00117990 f_00117990__generated F_SCORE, false;
        fake_tier s00 OVERRIDE_00119310 f_00119310__generated F_TIER, false;
        fake_bonus s00 OVERRIDE_00117908 f_00117908__generated F_BONUS, false;
        fake_add_combo s00 OVERRIDE_00117638 f_00117638__generated F_ADD_COMBO, false;
        fake_power s00 OVERRIDE_00117900 f_00117900__generated F_POWER, true;
        fake_peak s00 OVERRIDE_00117708 f_00117708__generated F_PEAK, false;
        fake_clear_peak s00 OVERRIDE_001176F8 f_001176f8__generated F_CLEAR_PEAK, false;
        fake_finish s00 OVERRIDE_0011A228 f_0011a228__generated F_FINISH, true;
    }

    // --- Fixture helpers. -----------------------------------------------------------------------

    const ARG_REGS: [usize; 8] = [A0, A1, A2, A3, T0, T1, T2, T3];

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn pick<T: Copy>(r: &mut Rng, of: &[T]) -> T {
        of[r.next_u32() as usize % of.len()]
    }

    fn pf(r: &mut Rng, of: &[f32]) -> u32 {
        pick(r, of).to_bits()
    }

    fn set_args(c: &mut Cpu, a: &[u32]) {
        for (i, v) in a.iter().enumerate() {
            c.g[ARG_REGS[i]][0] = sx(*v);
        }
    }

    /// Scripted integer answers of fake `i`: eight words picked from `of`.
    fn ans(c: &mut Cpu, r: &mut Rng, i: u32, of: &[i32]) {
        for n in 0..8u32 {
            let v = pick(r, of) as u32;
            put32(c, ANS + 0x20 * i + 4 * n, v);
        }
    }

    /// Scripted float answers of fake `i`.
    fn ansf(c: &mut Cpu, r: &mut Rng, i: u32, of: &[f32]) {
        for n in 0..8u32 {
            let v = pf(r, of);
            put32(c, ANS + 0x20 * i + 4 * n, v);
        }
    }

    fn unwind_at(c: &mut Cpu, r: &mut Rng, seed: u32, every: u32, calls: u32) {
        if seed % every == 0 {
            put32(c, UNWIND, r.next_u32() % calls);
        }
    }

    /// The `.lit4` pool, the manager chain, the stack window (zeroed: the old frame's words read
    /// as zero on both sides) and random scripted answers for every fake.
    fn base(c: &mut Cpu, r: &mut Rng) {
        for a in (crate::difftest::SP - 0x400..crate::difftest::SP).step_by(4) {
            put32(c, a, 0);
        }
        let table: [(u32, f32); 9] = [
            (LIT_COMBO_STEP, 0.05),
            (LIT_FLASH_SCALE, 0.7),
            (LIT_TRICK_POINTS, 0.0001),
            (LIT_TRICK_RATE, 1.0 / 600_000.0),
            (LIT_STYLE_BONUS, 0.13),
            (LIT_MONSTER_POWER, 0.0001),
            (LIT_SPIN_DEGREES, 57.295776),
            (LIT_FLIP_DEGREES, 57.295776),
            (LIT_TRICK_FLASH_SCALE, 0.7),
        ];
        for (off, v) in table {
            put32(c, GAME_GP - off, v.to_bits());
        }
        put32(c, GAME_GP - LIT_MANAGER_PTR, MGR);
        put32(c, MGR + 0x84, MGR2);
        put32(c, MGR2 + 0xc, 0x0012_3450);
        for i in 0..NFAKES {
            for n in 0..8u32 {
                let v = r.next_u32() | 1;
                put32(c, ANS + 0x20 * i + 4 * n, v);
            }
        }
    }

    /// Boundary run: a scrambled machine at `entry`, the fakes armed, then `fix`.
    fn run(typed: fn(&mut Cpu), entry: u32, seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x5e07_005d ^ entry as u64, 0);
                c.pc = entry;
                arm(c);
                base(c, &mut r);
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// Store `v0` / `f0` after the call (not after an unwind: the registers are then leftovers).
    macro_rules! store_v0 {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                if c.pc != UNWOUND_PC {
                    let v = c.g[V0][0] as u32;
                    c.bus.write32(RES, v);
                }
            }
        };
    }

    macro_rules! store_f0 {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                if c.pc != UNWOUND_PC {
                    let v = c.f[0];
                    c.bus.write32(RESF, v);
                }
            }
        };
    }

    /// The metrics object with random words.
    fn metrix(c: &mut Cpu, r: &mut Rng) {
        fill(c, r, M, 0x74);
        put32(c, M + M_RIDER, RIDER);
    }

    /// The career settings bytes: free ride and world circuit (a career free ride) often,
    /// else one of them off.
    fn career(c: &mut Cpu, r: &mut Rng) {
        let kind = pick(r, &[4u32, 4, 4, 3, 0]);
        let path = pick(r, &[0u32, 0, 0, 1, 0x80]);
        c.sb(RACE_SETTINGS + 0x48, kind as u64);
        c.sb(RACE_SETTINGS + 0x49, path as u64);
    }

    // --- The tests. -----------------------------------------------------------------------------

    /// `SaveState`: a random stream object with a method table whose slot 1 is a fake; random
    /// delta (the receiver is `stream + delta`).
    #[test]
    fn save_state_boundary() {
        run(a_save_state, 0x0011_74b0, SEEDS, &|c, r, _| {
            metrix(c, r);
            let delta = (r.next_u32() as i16 as i32 & !3) as u32;
            c.bus.write16(VT + 8, delta as u16);
            c.bus.write32(VT + 0xc, fakes::FAKE + 0x10);
            c.bus.write32(OBJ, VT);
            set_args(c, &[M, OBJ]);
        });
    }

    /// `AddComboPoints`: points not above zero and positive (small, large, saturating); the
    /// count below and above the clamp ends (the multiplier under 0.5, between, above 2.0); no
    /// bank and a bank whose combo slot has the money id (0x34) or another.
    #[test]
    fn add_combo_points_boundary() {
        run(a_add_combo_points, 0x0011_7638, SEEDS, &|c, r, seed| {
            metrix(c, r);
            let n = pick(
                r,
                &[
                    -20i32, -11, -10, -5, 0, 1, 5, 9, 10, 11, 20, 29, 30, 31, 50, 1000,
                ],
            );
            put32(c, M + M_NUM_COMBOS, n as u32);
            let held = pick(r, &[0i32, 100, -100, 50_000, i32::MAX - 5]);
            put32(c, M + M_COMBO_POINTS, held as u32);
            let bank = if seed % 4 == 0 { 0 } else { BANK };
            put32(c, M + M_HUDFX, bank);
            if bank != 0 {
                fill(c, r, BANK, 0x1f0 / 4);
                let id = pick(r, &[0x34u32, 0x34, 3, 0, 7]);
                put32(c, BANK + HUDFX_COMBO_SLOT, id);
            }
            let points = pick(
                r,
                &[
                    -3i32,
                    0,
                    1,
                    2,
                    7,
                    100,
                    12_345,
                    1_000_000,
                    i32::MAX,
                    0x4000_0000,
                ],
            );
            set_args(c, &[M, points as u32]);
        });
    }

    /// `BankCombo`: counts below and above two, points not above zero and positive; the best
    /// and the longest combo below, equal and above; a career free ride and the HUD path, the
    /// cash below and above the clamp of 20; unwinds at one of the calls.
    #[test]
    fn bank_combo_boundary() {
        run(a_bank_combo, 0x0011_7718, SEEDS, &|c, r, seed| {
            metrix(c, r);
            let n = pick(r, &[-1i32, 0, 1, 2, 2, 3, 5, 40]);
            let points = pick(
                r,
                &[
                    -5i32,
                    0,
                    1,
                    100,
                    499,
                    500,
                    999,
                    10_000,
                    10_001,
                    1_000_000,
                    i32::MAX,
                ],
            );
            put32(c, M + M_NUM_COMBOS, n as u32);
            put32(c, M + M_COMBO_POINTS, points as u32);
            let best = pick(
                r,
                &[points.wrapping_sub(1), points, points.wrapping_add(1), 7],
            );
            put32(c, M + T_BEST_COMBO_POINTS, best as u32);
            let longest = pick(r, &[n - 1, n, n + 1, 0]);
            put32(c, M + T_LONGEST_COMBO, longest as u32);
            career(c, r);
            unwind_at(c, r, seed, 5, 6);
            set_args(c, &[M]);
        });
    }

    /// `AddTrickHistory`: the three grabs empty, filled in all patterns of small ids; an id
    /// equal to the first or second slot, with the next slot free or not; all three taken.
    #[test]
    fn add_trick_history_boundary() {
        run(a_add_trick_history, 0x0011_9068, SEEDS, &|c, r, seed| {
            metrix(c, r);
            for i in 0..3u32 {
                let v = pick(r, &[0u32, 1, 2, 3]);
                put32(c, M + M_GRABS + 4 * i, v);
            }
            if seed % 5 == 0 {
                put32(c, M + M_GRABS, 0);
            }
            let id = pick(r, &[1u32, 2, 3, 4]);
            set_args(c, &[M, id]);
        });
    }

    // `CountTrickRepeats`: the result.
    store_v0!(repeats_new, a_count_trick_repeats);

    /// `CountTrickRepeats`: a running trick (each of the five words in turn); the two excluded
    /// kinds (no search) and a searched name; histories with equal, nearly equal and different
    /// entries; the write position 0..=11 (10 and 11 reach the position word itself).
    #[test]
    fn count_trick_repeats_boundary() {
        run(repeats_new, 0x0011_90f0, SEEDS, &|c, r, seed| {
            metrix(c, r);
            for off in [0x8u32, 0x20, 0x70, 0x7c, 0x28] {
                put32(c, M + off, 0);
            }
            if seed % 4 == 0 {
                let off = pick(r, &[0x8u32, 0x20, 0x70, 0x7c, 0x28]);
                put32(c, M + off, 1 + r.next_u32() % 3);
            }
            let def = if seed % 2 == 0 { DEF } else { DEF + 4 };
            let mut w0 = r.next_u32();
            let mut w1 = r.next_u32();
            match seed % 3 {
                // Excluded by the flag word.
                0 => w1 = (w1 & !0x3_f800) | 0x800,
                // Excluded by the kind bits.
                1 => {
                    w0 = (w0 & !0x0fc0_0000) | 0x0040_0000;
                    w1 = (w1 & !0x3_f800) | 0x1000;
                }
                // Searched.
                _ => {
                    w0 &= !0x0fc0_0000;
                    w1 = (w1 & !0x3_f800) | 0x1000;
                }
            }
            put32(c, def, w0);
            put32(c, def + 4, w1);
            for i in 0..10u32 {
                let at = M + M_HISTORY + 8 * i;
                match r.next_u32() % 4 {
                    0 | 1 => {
                        put32(c, at, w0);
                        put32(c, at + 4, w1);
                    }
                    2 => {
                        // Equal but for the last byte.
                        put32(c, at, w0);
                        put32(c, at + 4, w1 ^ 0x8000_0000);
                    }
                    _ => {}
                }
            }
            let pos = r.next_u32() % 12;
            put32(c, M + M_HISTORY_POS, pos);
            set_args(c, &[M, def]);
        });
    }

    // `AddTrick`, `LandTrick`, `InterruptTrick`, `FinishTrick`: the float result.
    store_f0!(add_trick_new, a_add_trick);
    store_f0!(land_new, a_land_trick);
    store_f0!(interrupt_new, a_interrupt_trick);
    store_f0!(finish_new, a_finish_trick);

    /// `AddTrick`: ids below, at and above the uber threshold (35), negative; the power and the
    /// timer (negative, zero, negative zero, positive); points and second values positive,
    /// zero and negative; unwinds at one of the five calls.
    #[test]
    fn add_trick_boundary() {
        run(add_trick_new, 0x0011_9708, SEEDS, &|c, r, seed| {
            metrix(c, r);
            let power = r.f32(5.0);
            put32(c, M + M_CUR_TRICK_POWER, power);
            let timer = pf(r, &[-1.0, -0.5, 0.0, -0.0, 0.5, 2.0]);
            put32(c, M + M_CUR_GRAB_HOLD_SEC, timer);
            put32(c, M + M_IS_UBER, r.next_u32() % 2);
            ans(c, r, F_POINTS, &[-7, 0, 1, 13, 5000, 100_000]);
            ans(c, r, F_POINTS_2, &[-7, 0, 1, 13, 5000, 100_000]);
            let id = pick(r, &[-1i32, 0, 5, 34, 35, 36, 60]);
            unwind_at(c, r, seed, 5, 5);
            set_args(c, &[M, id as u32]);
        });
    }

    /// `LandTrick`: styled and unstyled landings; the power positive, zero, negative, negative
    /// zero; flags set and clear; an uber grind running or not; unwinds at the two calls.
    #[test]
    fn land_trick_boundary() {
        run(land_new, 0x0011_9d40, SEEDS, &|c, r, seed| {
            metrix(c, r);
            let power = pf(r, &[-1.0, 0.0, -0.0, 0.5, 3.0]);
            put32(c, M + M_CUR_TRICK_POWER, power);
            let grind = pick(r, &[0u32, 0, 1, 9]);
            put32(c, M + M_UBER_GRIND, grind);
            ansf(c, r, F_FINISH, &[0.0, 1.5, -2.0, 0.25, 7.0]);
            unwind_at(c, r, seed, 4, 2);
            let stance = pick(r, &[0u32, 1, 2]);
            let alt = pick(r, &[0u32, 1]);
            let style = pick(r, &[0u32, 0, 3, 7]);
            let flag = pick(r, &[0u32, 0, 1, 5]);
            set_args(c, &[M, stance, alt, style, flag]);
        });
    }

    /// `InterruptTrick`: an uber grind running (no calls) or not (`FinishTrick` and the reset);
    /// random rail, press, stance and pipe words; unwinds at the two calls.
    #[test]
    fn interrupt_trick_boundary() {
        run(interrupt_new, 0x0011_9e38, SEEDS, &|c, r, seed| {
            metrix(c, r);
            let grind = pick(r, &[0u32, 0, 1, 5]);
            put32(c, M + M_UBER_GRIND, grind);
            ansf(c, r, F_FINISH, &[0.0, 1.5, -2.0, 0.25, 7.0]);
            unwind_at(c, r, seed, 4, 2);
            let stance = pick(r, &[0u32, 1, 2]);
            let alt = pick(r, &[0u32, 1]);
            set_args(c, &[M, stance, alt]);
        });
    }

    /// `FinishTrick`: players finished (one in five: 0.0); a named and an unnamed trick;
    /// rounded points not above zero and positive; the monster bonus (none, positive: the
    /// announce and the audio line); repeats 0..3 (the 0x23 and 0x24 messages); grades 0..5;
    /// spin and flip angles over several turns (all three rounding cases of the half turn);
    /// a better and a worse best trick; ubers with and without the audio line; the bests above
    /// and below the totals; a career free ride (cash below and above the clamp) and the HUD
    /// path; the takeoff and landing tails (style, flag, rail mode and press set or not, the
    /// power above zero or the combo clock stopped or neither); unwinds at one of the calls.
    #[test]
    fn finish_trick_boundary() {
        run(finish_new, 0x0011_a228, 400, &|c, r, seed| {
            metrix(c, r);
            let small = [0u32, 0, 1, 2, 3];
            put32(
                c,
                M + M_CUR_TRICK_POWER,
                pf(r, &[0.0, 0.5, 2.0, -1.0, 0.0001]),
            );
            put32(c, M + M_CUR_RAIL_DIST, pf(r, &[-1.0, 0.0, 3.5, 10.0]));
            put32(c, M + M_CUR_AIR_SEC, pf(r, &[-1.0, 0.0, 1.2, 4.0]));
            put32(c, M + M_CUR_SPIN_ANG, r.f32(25.0));
            put32(c, M + M_CUR_FLIP_ANG, r.f32(25.0));
            put32(c, M + M_TOTAL_GRAB_HOLD, r.f32(6.0));
            put32(c, M + M_MAX_GRAB_HOLD, r.f32(6.0));
            put32(c, M + M_HANDPLANT_HOLD, r.f32(6.0));
            put32(c, M + T_GRAB_TIME, r.f32(100.0));
            for off in [
                T_BIGGEST_AIR,
                T_BIGGEST_GRAB,
                T_BIGGEST_RAIL,
                T_BIGGEST_HANDPLANT,
            ] {
                let v = if r.next_u32() % 5 == 0 {
                    r.edge_f32()
                } else {
                    r.f32(8.0)
                };
                put32(c, M + off, v);
            }
            put32(c, M + M_COMBO_RESET_DELAY, pf(r, &[-1.0, 0.0, 0.5, 2.0]));
            put32(c, M + M_CUR_RAIL_MODE, pick(r, &small));
            put32(c, M + M_CUR_PRESS_MODE, pick(r, &small));
            put32(c, M + M_NUM_UBERS, pick(r, &small));
            put32(c, M + M_NUM_SUPER_UBERS, pick(r, &small));
            put32(c, M + M_NUM_GRABS, pick(r, &small));
            put32(c, M + M_NUM_UBER_GRINDS, pick(r, &small));
            put32(c, M + M_NUM_HANDPLANTS, pick(r, &small));
            let bonus = pick(r, &[0i32, 0, 50, -20, 1000]);
            put32(c, M + M_BONUS_POINTS, bonus as u32);
            let best = pick(r, &[-1i32, 0, 100, 1_000_000]);
            put32(c, M + T_BEST_TRICK_POINTS, best as u32);
            career(c, r);
            ans(c, r, F_ALL_FINISHED, &[0, 0, 0, 0, 1]);
            ans(c, r, F_BUILD, &[0, 1, 1, 1]);
            ans(c, r, F_ROUNDED, &[-3, 0, 1, 40, 1500, 100_000]);
            ans(c, r, F_LOOKUP, &[-2, 0, 7, 300]);
            ans(c, r, F_REPEATS, &[0, 0, 1, 3]);
            ans(c, r, F_SCORE, &[-100, 0, 25, 1234, 90_000]);
            ans(c, r, F_TIER, &[0, 1, 2, 3, 4, 5]);
            ans(c, r, F_BONUS, &[-10, 0, 5, 15, 200]);
            ansf(c, r, F_POWER, &[0.0, 0.5, 2.0, -3.0, 10.0]);
            unwind_at(c, r, seed, 6, 40);
            let stance = pick(r, &[0u32, 1]);
            let alt = pick(r, &[0u32, 1]);
            let style = pick(r, &[0u32, 0, 2]);
            let flag = pick(r, &[0u32, 0, 1]);
            let takeoff = pick(r, &[0u32, 0, 1]);
            set_args(c, &[M, stance, alt, style, flag, takeoff]);
        });
    }
}
