//! `gamemode_5` (main loop and game modes), native (`docs/plans/single-loop.md`, cluster n24,
//! list `list-n24-main-gamemode-5`): the big-air handler's rider-finished callback and
//! standings fill, the freeride handler's reset, and the slope handler's rider-finished callback.
//!
//! The game-mode manager (`gp-0x480`) and the Big Air handler are typed objects
//! (`ssx3_game_base::gamemode`, `docs/plans/typed-state.md`), read and changed through their
//! address-keyed helpers; a score index outside the handler's three heats or a rider slot past
//! the manager's ten (states the game never reaches) is the old raw access
//! (`gamemode_4::raw_word`). The world -> game -> race chain (`gp-0x848`), the
//! standings/out/place tables (`0x536640`/`0x5366a8`/`0x536730`) and the handlers' vtables stay in
//! guest RAM at their original layouts and are reached through the named offsets below. The
//! character clear is still the guest `memset`, run with the manager's table lent to it. Calls
//! into code that is still register-level go through `call_full` by address with whole 64-bit
//! argument lanes (same-unit calls included, so the call logs match the generated bodies').
//! V-table methods use the slot's signed halfword `this` adjustment (`call_virtual`).
//!
//! The rider stats struct copy (`0xac` bytes from `metrix + 0xfc` to the frame) only feeds one
//! word at stats offset `0x9c`, the total points; the typed bodies read it from the metrix
//! instead of copying the struct onto the guest stack. The finish-time test
//! uses the PS2 float order (`FpuF32::ZERO.le(finish)`), and the final place factor reads the
//! two float constants from their `gp-0x515c` / `gp-0x5158` slots.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, the stale
//! argument registers and scratch values the old bodies leave for callees that ignore them, the
//! old `LO`/`HI` leftovers of `mult`, and the incidental `v0` of void paths (the adapters leave
//! the last callee result untouched). Kernel services: none. No function is held out of `TYPED`.

use crate::abi::arg64;
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::events::{deliver_event_here, event_due};
use crate::gamemode_4::{RiderTable, raw_word, set_gm_rider_word, set_raw_word};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::gamemode::{
    read_big_air_handler, read_game_mode_man, with_big_air_handler, with_game_mode_man,
};
use ssx3_game_base::race::{Ai, GameModule, ai_table_word, read_metrix, read_rider, with_rider};
use ssx3_game_base::vbase::vbase;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

/// `cBE_getBE()` (0x14dc80).
const BE_GET: u32 = 0x0014_dc80;
/// `cBE_getInterface(be, kind)` (0x14dd58): 0 race, 1 player.
const BE_IFACE: u32 = 0x0014_dd58;
/// `cBENewPlayerInterface_getHumanRider(player, n)` (0x146e98).
const PLAYER_SLOT: u32 = 0x0014_6e98;
/// `cAI_isRaceFinished(race)` (0x12a250).
const RACE_ACTIVE: u32 = 0x0012_a250;
/// `GameModeMan_SortByScore(manager, n)` (0x238b70).
const SORT_BY_SCORE: u32 = 0x0023_8b70;
/// The player's character-slot helpers (0x147d20 / 0x147e18).
const PLAYER_ROUTE_A: u32 = 0x0014_7d20;
const PLAYER_ROUTE_B: u32 = 0x0014_7e18;
/// `cRider_estimateFinishScore(rider)` (0x122e50).
const RIDER_ESTIMATE_SCORE: u32 = 0x0012_2e50;
/// The player-character lookup used by the simulated riders (0x147cb8) and the race
/// threshold lookup (0x1453d0).
const PLAYER_CHAR_ID_ALT: u32 = 0x0014_7cb8;
const RACE_THRESHOLD: u32 = 0x0014_53d0;
/// `cBENewPlayerInterface_getCharacter(player, slot)` (0x147398).
const PLAYER_CHARACTER: u32 = 0x0014_7398;
/// `memset(p, c, n)` (0x416210).
const MEMSET: u32 = 0x0041_6210;

// --- Guest data, globals and layouts. ----------------------------------------------------------

/// `gp - 0x480`: the `cGameModeMan*` singleton pointer.
const GP_GAME_MODE_MAN: i32 = -0x480;
/// `gp - 0x848`: the `sApp` singleton pointer (world).
const GP_WORLD: i32 = -0x848;
/// The two place-factor float constants at `gp-0x515c` (0.7) and `gp-0x5158` (0.35).
const GP_PLACE_TWO_FLOAT: i32 = -0x515c;
const GP_PLACE_ONE_FLOAT: i32 = -0x5158;
/// `D_00535C11`: nonzero in a quick race / the race path byte.
const QUICK_RACE: u32 = 0x0053_5c11;
/// The standings table `D_00536640`, the out flags `D_005366A8` and the place table
/// `D_00536730` (ten words each).
const STANDINGS: u32 = 0x0053_6640;
const OUT_FLAGS: u32 = 0x0053_66a8;
const PLACE_TABLE: u32 = 0x0053_6730;

/// The world -> game -> race chain offsets.
const WORLD_GAME: u32 = 0x84;
/// The player object's rider pointer (`players[0] + 0x18`, the ground-motion part's virtual-base
/// pointer, read through `vbase`).
const PLAYER_RIDER: u32 = 0x18;
/// The Big Air handler's score table (`uiScore`, `self + 4`): three heats, row stride `0x28`.
const SCORE: u32 = 0x04;
const SCORE_ROW: u32 = 0x28;
const SCORE_ROWS: u32 = 3;

/// `cGameModeMan::iCharacters` (`+0x18`, ten words): the table the freeride reset clears with
/// the guest `memset`.
const GM_CHARS: u32 = 0x18;
const GM_CHARS_BYTES: u64 = 0x28;
/// `cGameModeMan` field offsets the fixtures write.
#[cfg(test)]
const GM_MODE: u32 = 0x00;
#[cfg(test)]
const GM_COUNT: u32 = 0x10;
#[cfg(test)]
const GM_SIM_AI: u32 = 0x14;

/// Handler v-table slot of the `void(void*)` reset callback (`vt + 0x20`).
const VT_SLOT_4: u32 = 0x20;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn gp_at(c: &Cpu, off: i32) -> u32 {
    (c.g[GP][0] as u32).wrapping_add(off as u32)
}

#[inline]
fn read_gp32(c: &mut Cpu, off: i32) -> u32 {
    let a = gp_at(c, off);
    rd32(c, a)
}

/// The game-mode manager pointer (`lw gp-0x480`).
#[inline]
fn gm_ptr(c: &mut Cpu) -> u32 {
    read_gp32(c, GP_GAME_MODE_MAN)
}

/// The race pointer `world -> +0x84 -> +0xc` (`GetRace()`).
#[inline]
fn race_ptr(c: &mut Cpu) -> u32 {
    let world = read_gp32(c, GP_WORLD);
    let game = rd32(c, world.wrapping_add(WORLD_GAME));
    c.read_object::<GameModule, _>(game, |g| g.ai)
}

/// `GetRider(idx)->mMetrix`, with `idx_off = idx * 4`.
#[inline]
fn rider_at(c: &mut Cpu, idx_off: u32) -> u32 {
    let race = race_ptr(c);
    ai_table_word(c, race, idx_off / 4)
}

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// Call a guest v-table slot (`{ i16 delta; i16; u32 fn }` at `vtable + slot`) with the
/// adjusted `this` and up to seven extra whole arguments.
fn call_virtual(c: &mut Cpu, vtable: u32, slot: u32, object: u32, extra: &[u64]) -> R<u64> {
    let at = vtable.wrapping_add(slot);
    let delta = c.lh(at) as u32;
    let method = c.lw(at.wrapping_add(4)) as u32;
    let mut regs = [0u64; 8];
    regs[0] = sx(object.wrapping_add(delta));
    for (i, v) in extra.iter().enumerate() {
        regs[1 + i] = *v;
    }
    call_full(c, method, regs)
}

/// `GameModeMan_SortByScore(manager, count)`.
fn sort_by_score(c: &mut Cpu, gm: u32, count: u64) -> R<()> {
    let _ = call_full(c, SORT_BY_SCORE, [sx(gm), count, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

/// `number_ai + 1` of the manager at `gm`: the riders the copy loops walk, as the signed
/// register the old `lw; addiu` gave.
fn rider_rows(c: &mut Cpu, gm: u32) -> i64 {
    let n = read_game_mode_man(c, gm, |m| m.number_ai) as u32;
    sx(n.wrapping_add(1)) as i64
}

/// The heat and rider of the score word at byte `off` of a Big Air handler, when the word is
/// inside its score table.
fn score_slot(off: u32) -> Option<(usize, usize)> {
    let rel = off.wrapping_sub(SCORE);
    (rel.is_multiple_of(4) && rel < SCORE_ROWS * SCORE_ROW)
        .then_some(((rel / SCORE_ROW) as usize, (rel % SCORE_ROW / 4) as usize))
}

/// The score word at byte `off` of the Big Air handler at `this`. A word outside the three heats
/// (a heat or rider index the game never reaches) is the old raw access.
fn score_word(c: &mut Cpu, this: u32, off: u32) -> u32 {
    match score_slot(off) {
        Some((heat, rider)) => read_big_air_handler(c, this, |h| h.score[heat][rider]),
        None => raw_word(c, this.wrapping_add(off)) as u32,
    }
}

/// Store `v` in the score word at byte `off` of the Big Air handler at `this` ([`score_word`]'s
/// fallback for a word outside the table).
fn set_score_word(c: &mut Cpu, this: u32, off: u32, v: u32) {
    match score_slot(off) {
        Some((heat, rider)) => with_big_air_handler(c, this, |h| h.score[heat][rider] = v),
        None => set_raw_word(c, this.wrapping_add(off), v as u64),
    }
}

/// `dst[i] = score[src + 4i]` for `i = 0..number_ai + 1` (`src` a byte offset in the handler at
/// `this`), re-reading the manager's count each pass and delivering a due event at the loop's
/// head address.
fn copy_one(c: &mut Cpu, this: u32, mut src: u32, mut dst: u32, gm: u32, head: u32) {
    if rider_rows(c, gm) <= 0 {
        return;
    }
    let mut counter: u64 = 0;
    loop {
        let w = score_word(c, this, src);
        counter = sx((counter as u32).wrapping_add(1));
        src = src.wrapping_add(4);
        c.sw(dst, w as u64);
        let more = (counter as i64) < rider_rows(c, gm);
        dst = dst.wrapping_add(4);
        if !more {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, head);
        }
    }
}

/// `dst[i] = score[a + 4i] + score[b + 4i]` for `i = 0..number_ai + 1`, with the manager's count
/// re-read each pass.
fn copy_sum(c: &mut Cpu, this: u32, mut a: u32, mut b: u32, mut dst: u32, gm: u32, head: u32) {
    if rider_rows(c, gm) <= 0 {
        return;
    }
    let mut counter: u64 = 0;
    loop {
        let va = score_word(c, this, a);
        counter = sx((counter as u32).wrapping_add(1));
        let vb = score_word(c, this, b);
        a = a.wrapping_add(4);
        b = b.wrapping_add(4);
        c.sw(dst, va.wrapping_add(vb) as u64);
        let more = (counter as i64) < rider_rows(c, gm);
        dst = dst.wrapping_add(4);
        if !more {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, head);
        }
    }
}

/// The per-rider flag helper of the finish callback's mode branches.
fn set_rider_flag(c: &mut Cpu, idx_off: u32, value: i32) {
    let rider = rider_at(c, idx_off);
    with_rider(c, rider, |r| r.should_celebrate_at_finish = value);
}

// --- GMHandler0_OnRiderFinished (0x00239230). --------------------------------------------------

/// Mode 1: copy the heat-1 + heat-2 sums into the standings, sort, advance the restore heat,
/// copy heat 1 back, sort again when the rider is still placed at 3 or worse, and set or clear
/// the rider's flag.
fn gm0_finish_case1(c: &mut Cpu, this: u32, gm: u32, idx_off: u32) -> R<()> {
    with_game_mode_man(c, gm, |m| m.restore_heat = m.next_heat);
    copy_sum(
        c,
        this,
        SCORE,
        SCORE + SCORE_ROW,
        STANDINGS,
        gm,
        0x0023_9488,
    );
    let gm_now = gm_ptr(c);
    let count = read_game_mode_man(c, gm_now, |m| m.number_ai) as u32;
    sort_by_score(c, gm_now, sx(count.wrapping_add(1)))?;

    let gm_after = gm_ptr(c);
    let place_slot = PLACE_TABLE.wrapping_add(idx_off);
    let placed = (c.lw(place_slot) as i64) < 3;
    with_game_mode_man(c, gm_after, |m| {
        m.next_heat = if placed {
            3
        } else {
            m.heat_num.wrapping_add(1)
        };
    });
    copy_one(c, this, SCORE, STANDINGS, gm_after, 0x0023_9518);

    let one = if (c.lw(place_slot) as i64) < 3 {
        true
    } else {
        let gm2 = gm_ptr(c);
        let count2 = read_game_mode_man(c, gm2, |m| m.number_ai) as u32;
        sort_by_score(c, gm2, sx(count2.wrapping_add(1)))?;
        (c.lw(place_slot) as i64) < 3
    };
    set_rider_flag(c, idx_off, if one { 1 } else { 0 });
    Ok(())
}

/// Mode 2: sums, sort, copy heat 2 into the standings, then advance the heat or fall back to
/// heat 1 according to the rider's place, with the single-player callbacks.
fn gm0_finish_case2(
    c: &mut Cpu,
    this: u32,
    gm: u32,
    idx_off: u32,
    quick: u64,
    player: u64,
) -> R<()> {
    copy_sum(
        c,
        this,
        SCORE,
        SCORE + SCORE_ROW,
        STANDINGS,
        gm,
        0x0023_95d8,
    );
    let gm_now = gm_ptr(c);
    let count = read_game_mode_man(c, gm_now, |m| m.number_ai) as u32;
    sort_by_score(c, gm_now, sx(count.wrapping_add(1)))?;
    let gm2 = gm_ptr(c);
    copy_one(c, this, SCORE + SCORE_ROW, STANDINGS, gm2, 0x0023_9638);

    let gm3 = gm_ptr(c);
    let place = c.lw(PLACE_TABLE.wrapping_add(idx_off));
    let placed = (place as i64) < 3;
    with_game_mode_man(c, gm3, |m| {
        m.restore_heat = m.next_heat;
        m.next_heat = if placed { 3 } else { 1 };
    });
    if placed {
        set_rider_flag(c, idx_off, 1);
        if quick == 0 && place == 0 {
            let _ = call_full(c, PLAYER_ROUTE_A, [player, 0, 0, 0, 0, 0, 0, 0])?;
        }
    } else {
        set_rider_flag(c, idx_off, 0);
        if quick == 0 {
            let _ = call_full(c, PLAYER_ROUTE_B, [player, 0, 0, 0, 0, 0, 0, 0])?;
        }
    }
    Ok(())
}

/// Mode 3: lock the results, estimate the missing scores of the riders, copy the final into
/// the standings, sort, end the event or reset the heat, and update the rider's flag and
/// single-player callback.
fn gm0_finish_case3(
    c: &mut Cpu,
    this: u32,
    gm: u32,
    idx_off: u32,
    quick: u64,
    player: u64,
) -> R<()> {
    with_game_mode_man(c, gm, |m| m.are_results_locked = 1);
    let race = race_ptr(c);
    let last_plus =
        (c.read_object::<Ai, _>(race, |a| a.computers_allocated) as u32).wrapping_add(1);
    let bound = sx(last_plus) as i64;
    if bound > 0 {
        let mut i: u64 = 0;
        let mut dest = SCORE + 2 * SCORE_ROW;
        loop {
            let race_i = race_ptr(c);
            let rider = ai_table_word(c, race_i, i as u32);
            let bits = read_rider(c, rider, |r| r.finish_time.to_bits());
            let done = FpuF32::ZERO.le(FpuF32(bits));
            i = sx((i as u32).wrapping_add(1));
            if !done {
                let score = call_full(c, RIDER_ESTIMATE_SCORE, [sx(rider), 0, 0, 0, 0, 0, 0, 0])?;
                set_score_word(c, this, dest, score as u32);
            }
            let more = (i as i64) < bound;
            dest = dest.wrapping_add(4);
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, 0x0023_9710);
            }
        }
    }

    let gm_copy = gm_ptr(c);
    copy_one(
        c,
        this,
        SCORE + 2 * SCORE_ROW,
        STANDINGS,
        gm_copy,
        0x0023_9780,
    );
    let gm_sort = gm_ptr(c);
    let count = read_game_mode_man(c, gm_sort, |m| m.number_ai) as u32;
    sort_by_score(c, gm_sort, sx(count.wrapping_add(1)))?;

    let gm2 = gm_ptr(c);
    let lost = !((c.lw(PLACE_TABLE.wrapping_add(idx_off)) as i64) < 3);
    with_game_mode_man(c, gm2, |m| {
        m.restore_heat = m.next_heat;
        if quick != 0 || lost {
            m.next_heat = 3;
        } else {
            m.restore_heat = 0;
            m.next_heat = 0;
        }
    });
    if lost {
        set_rider_flag(c, idx_off, 0);
        if quick == 0 {
            let _ = call_full(c, PLAYER_ROUTE_B, [player, 0, 0, 0, 0, 0, 0, 0])?;
        }
    } else {
        set_rider_flag(c, idx_off, 1);
        if quick == 0 {
            let _ = call_full(c, PLAYER_ROUTE_A, [player, 0, 0, 0, 0, 0, 0, 0])?;
        }
    }
    Ok(())
}

/// `void GMHandler0_OnRiderFinished(self, int idx)` (0x239230, `cGMBigAirHandler::raceFinish`):
/// record rider `idx`'s points (or 0 for a DNF, with the out flag) in the handler's score row of
/// heat `heat_num - 1` and the out table, then, once the race is active, run the heat-specific
/// standings update and place factor.
pub fn gm_handler0_on_rider_finished(c: &mut Cpu, self_full: u64, idx_full: u64) -> R<()> {
    let this = self_full as u32;
    let idx = idx_full as u32;
    let idx_off = idx.wrapping_shl(2);

    let be = call_full(c, BE_GET, [0; 8])?;
    let _race_iface = call_full(c, BE_IFACE, [be, 0, 0, 0, 0, 0, 0, 0])?;
    let be2 = call_full(c, BE_GET, [0; 8])?;
    let player = call_full(c, BE_IFACE, [be2, 1, 0, 0, 0, 0, 0, 0])?;
    let quick = c.lb(QUICK_RACE);
    let n = call_full(c, PLAYER_SLOT, [player, 0, 0, 0, 0, 0, 0, 0])?;

    let race0 = race_ptr(c);
    let rider0 = ai_table_word(c, race0, idx_full as u32);
    let metrix = read_rider(c, rider0, |r| r.metrix);
    let stats_time = read_metrix(c, metrix, |m| m.totals.total_points) as u32;

    let dnf_rider = rider_at(c, idx_off);
    let dnf = read_rider(c, dnf_rider, |r| r.did_not_finish);
    let gm = gm_ptr(c);
    let heat = (read_game_mode_man(c, gm, |m| m.heat_num) as u32).wrapping_sub(1);
    let cell = SCORE
        .wrapping_add(heat.wrapping_mul(SCORE_ROW))
        .wrapping_add(idx_off);
    if dnf != 0 {
        set_score_word(c, this, cell, 0);
        c.sw(OUT_FLAGS.wrapping_add(idx_off), 1);
    } else {
        set_score_word(c, this, cell, stats_time);
        c.sw(OUT_FLAGS.wrapping_add(idx_off), 0);
    }

    let __race = race_ptr(c);
    let active = call_full(c, RACE_ACTIVE, [sx(__race), 0, 0, 0, 0, 0, 0, 0])?;
    if active == 0 {
        return Ok(());
    }
    let gm = gm_ptr(c);
    let mode = read_game_mode_man(c, gm, |m| m.heat_num);
    let n_off = (n as u32).wrapping_shl(2);
    match mode {
        1 => gm0_finish_case1(c, this, gm, idx_off)?,
        2 => gm0_finish_case2(c, this, gm, idx_off, quick, player)?,
        3 => gm0_finish_case3(c, this, gm, idx_off, quick, player)?,
        _ => {}
    }

    let place = c.lw(PLACE_TABLE.wrapping_add(n_off)) as i64;
    let bits = if place == 0 {
        c.lw(gp_at(c, GP_PLACE_TWO_FLOAT)) as u32
    } else if place == 1 {
        c.lw(gp_at(c, GP_PLACE_ONE_FLOAT)) as u32
    } else {
        0
    };
    let world = read_gp32(c, GP_WORLD);
    let game = rd32(c, world.wrapping_add(WORLD_GAME));
    let race = c.read_object::<GameModule, _>(game, |g| g.ai);
    let player0 = c.read_object::<Ai, _>(race, |a| a.players[0]);
    let factor_rider = vbase(c, player0.wrapping_add(PLAYER_RIDER));
    with_rider(c, factor_rider, |r| {
        r.boost_power_bar = f32::from_bits(bits)
    });
    Ok(())
}

// --- GMHandler2_Reset (0x0023b170). ------------------------------------------------------------

/// `void GMHandler2_Reset(self)` (0x23b170, `cGMFreerideHandler::init`): start a new single-heat
/// event: set the manager fields, clear the character table to -1 (the guest `memset`, with the
/// table lent to it), seat the human rider's character at the slot from the player interface,
/// call the handler's virtual reset slot (`vt + 0x20`), then set the remaining manager flags and
/// limits.
pub fn gm_handler2_reset(c: &mut Cpu, self_full: u64) -> R<()> {
    let this = self_full as u32;
    let be = call_full(c, BE_GET, [0; 8])?;
    let player = call_full(c, BE_IFACE, [be, 1, 0, 0, 0, 0, 0, 0])?;

    let gm = gm_ptr(c);
    with_game_mode_man(c, gm, |m| {
        m.heat_num = 1;
        m.is_last_heat = 1;
        m.number_ai = 0;
        m.sim_ai = 0;
    });
    let chars = gm.wrapping_add(GM_CHARS);
    c.lend_span(chars, GM_CHARS_BYTES as u32, |c| {
        call_full(
            c,
            MEMSET,
            [sx(chars), u64::MAX, GM_CHARS_BYTES, 0, 0, 0, 0, 0],
        )
    })?;
    let slot = call_full(c, PLAYER_SLOT, [player, 0, 0, 0, 0, 0, 0, 0])?;
    let rider = call_full(c, PLAYER_SLOT, [player, 0, 0, 0, 0, 0, 0, 0])?;
    let char_id = call_full(c, PLAYER_CHARACTER, [player, rider, 0, 0, 0, 0, 0, 0])?;
    let gm = gm_ptr(c);
    let slot_off = (slot as u32).wrapping_shl(2);
    set_gm_rider_word(c, gm, RiderTable::Characters, slot_off, char_id);

    let vt = rd32(c, this);
    let _ = call_virtual(c, vt, VT_SLOT_4, this, &[])?;

    let gm = gm_ptr(c);
    with_game_mode_man(c, gm, |m| {
        m.are_results_locked = 1;
        m.next_heat = 1;
        m.restore_heat = 1;
        m.next_location = -1;
        m.time_limit = 0;
        m.point_target = 0;
        m.unk_80 = 0;
        m.is_event_done = 0;
        m.is_timed_event = 0;
        m.has_point_target = 0;
        m.unk_90 = 0;
        m.unk_94 = 0;
    });
    Ok(())
}

// --- GMHandler0_InitStandings (0x00239aa0). ----------------------------------------------------

/// `void GMHandler0_InitStandings(self)` (0x239aa0, `cGMBigAirHandler::fillScoreTable`): fill
/// the big-air standings. The non-simulated rows get rank `5 - i` and zeroed heat scores; each
/// simulated rider gets three heat thresholds (heats 2 and 3 repeat heat 1 unless the race path
/// byte is clear), a ranking and a standings score; finally sort by score with `nA + nB` rows.
pub fn gm_handler0_init_standings(c: &mut Cpu, self_full: u64) -> R<()> {
    let this = self_full as u32;
    let be = call_full(c, BE_GET, [0; 8])?;
    let race = call_full(c, BE_IFACE, [be, 0, 0, 0, 0, 0, 0, 0])?;
    let be2 = call_full(c, BE_GET, [0; 8])?;
    let player = call_full(c, BE_IFACE, [be2, 1, 0, 0, 0, 0, 0, 0])?;
    let race = sx(race as u32);
    let player = sx(player as u32);

    let gm = gm_ptr(c);
    let (sim_ai, num_ai) = read_game_mode_man(c, gm, |m| (m.sim_ai as u32, m.number_ai as u32));
    let diff = num_ai.wrapping_sub(sim_ai);
    let rows = diff.wrapping_add(1);
    let rows_signed = sx(rows) as i64;

    let mut k: u32 = 0;
    if rows_signed > 0 {
        let mut i: u64 = 0;
        loop {
            let i_lo = i as u32;
            let idx_off = i_lo.wrapping_shl(2);
            c.sw(
                PLACE_TABLE.wrapping_add(idx_off),
                (5u32.wrapping_sub(i_lo)) as u64,
            );

            let mut h: u32 = 2;
            let mut cell = (SCORE + 2 * SCORE_ROW).wrapping_add(idx_off);
            loop {
                set_score_word(c, this, cell, 0);
                h = h.wrapping_sub(1);
                let more = (h as i32 as i64) >= 0;
                cell = cell.wrapping_sub(SCORE_ROW);
                if !more {
                    break;
                }
                if event_due(c) {
                    deliver_event_here(c, 0x0023_9b68);
                }
            }

            let score = score_word(c, this, SCORE.wrapping_add(idx_off));
            c.sw(STANDINGS.wrapping_add(idx_off), score as u64);
            k = k.wrapping_add(1);
            i = sx((i as u32).wrapping_add(1));
            let more = (i as i64) < rows_signed;
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, 0x0023_9b40);
            }
        }
    }

    let n_a = diff.wrapping_add(1);
    let sim_signed = sx(sim_ai) as i64;
    let mut sim_rider: u64 = 0;
    if sim_signed > 0 {
        loop {
            let row_off = k.wrapping_shl(2);
            let next_k = k.wrapping_add(1);
            let next_sim = sx((sim_rider as u32).wrapping_add(1));
            let row0 = SCORE.wrapping_add(row_off);
            let mut heat: u32 = 0;
            loop {
                let path = c.lb(QUICK_RACE);
                let fresh = heat == 0 || path == 0;
                let heat_plus = heat.wrapping_add(1);
                let cell = SCORE
                    .wrapping_add(heat.wrapping_mul(SCORE_ROW))
                    .wrapping_add(row_off);
                if fresh {
                    let char_id = call_full(c, PLAYER_CHAR_ID_ALT, [player, 0, 0, 0, 0, 0, 0, 0])?;
                    let score = call_full(
                        c,
                        RACE_THRESHOLD,
                        [
                            race,
                            sx(heat_plus),
                            sx(sim_rider as u32),
                            char_id,
                            0,
                            0,
                            0,
                            0,
                        ],
                    )?;
                    set_score_word(c, this, cell, score as u32);
                } else {
                    let cur = score_word(c, this, row0);
                    set_score_word(c, this, cell, cur);
                }
                heat = heat_plus;
                let more_heats = (sx(heat) as i64) < 3;
                if !more_heats {
                    break;
                }
                if event_due(c) {
                    deliver_event_here(c, 0x0023_9be0);
                }
            }
            let score = score_word(c, this, row0);
            c.sw(PLACE_TABLE.wrapping_add(row_off), (sim_rider as u32) as u64);
            c.sw(STANDINGS.wrapping_add(row_off), score as u64);
            sim_rider = next_sim;
            k = next_k;
            let more_sims = (sim_rider as i64) < sim_signed;
            if !more_sims {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, 0x0023_9bc0);
            }
        }
    }

    let total = sx(n_a.wrapping_add(sim_ai));
    let gm = gm_ptr(c);
    sort_by_score(c, gm, total)?;
    Ok(())
}

// --- GMHandler9_OnRiderFinished (0x00239ec8). --------------------------------------------------

/// `void GMHandler9_OnRiderFinished(int idx)` (0x239ec8, `cGMMPSlopeHandler::raceFinish`):
/// record rider `idx`'s score in the standings (or 0 and the out flag for a DNF); once the race
/// is over, lock the results, end the event, sort two rows and clear the flag of the rider whose
/// place is positive.
pub fn gm_handler9_on_rider_finished(c: &mut Cpu, idx_full: u64) -> R<()> {
    let idx_off = (idx_full as u32).wrapping_shl(2);
    let race = race_ptr(c);
    let rider = ai_table_word(c, race, idx_full as u32);
    let metrix = read_rider(c, rider, |r| r.metrix);
    let score = read_metrix(c, metrix, |m| m.totals.total_points) as u32;

    let dnf_rider = rider_at(c, idx_off);
    let dnf = read_rider(c, dnf_rider, |r| r.did_not_finish);
    if dnf == 0 {
        c.sw(STANDINGS.wrapping_add(idx_off), score as u64);
        c.sw(OUT_FLAGS.wrapping_add(idx_off), 0);
    } else {
        c.sw(STANDINGS.wrapping_add(idx_off), 0);
        c.sw(OUT_FLAGS.wrapping_add(idx_off), 1);
    }

    let over = call_full(c, RACE_ACTIVE, [sx(race), 0, 0, 0, 0, 0, 0, 0])?;
    if over != 0 {
        let gm = gm_ptr(c);
        with_game_mode_man(c, gm, |m| {
            m.are_results_locked = 1;
            m.is_event_done = 1;
        });
        sort_by_score(c, gm, 2)?;
        let place_slot = PLACE_TABLE.wrapping_add(idx_off);
        let ranked = (c.lw(place_slot) as i64) > 0;
        if ranked {
            set_rider_flag(c, idx_off, 0);
        }
    }
    Ok(())
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_gm_handler0_on_rider_finished(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = gm_handler0_on_rider_finished(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_gm_handler2_reset(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = gm_handler2_reset(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_gm_handler0_init_standings(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = gm_handler0_init_standings(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_gm_handler9_on_rider_finished(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = gm_handler9_on_rider_finished(c, arg64(c, 1));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0023_9230,
        a_gm_handler0_on_rider_finished,
        "GMHandler0_OnRiderFinished",
    ),
    (0x0023_b170, a_gm_handler2_reset, "GMHandler2_Reset"),
    (
        0x0023_9aa0,
        a_gm_handler0_init_standings,
        "GMHandler0_InitStandings",
    ),
    (
        0x0023_9ec8,
        a_gm_handler9_on_rider_finished,
        "GMHandler9_OnRiderFinished",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::hold_live;
    use crate::difftest::{DATA, GAME_GP, Rng, fill, maybe_stale};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, GP, RA, V0};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::gamemode::{BigAirHandler, GameModeMan};
    use ssx3_game_base::race::{Rider, RiderMetrix};
    use ssx3_game_base::vbase::VbPtr;

    // The offsets of typed fields, to fill the block.
    const RIDER_METRIX: u32 = 0x790;
    const RIDER_FINISH_TIME: u32 = 0x470;
    const RIDER_DNF: u32 = 0x480;
    const METRIX_STATS: u32 = 0xfc;
    const STATS_OFFSET: u32 = 0x9c;

    const RACE_RIDERS: u32 = 0x28;
    const RACE_PLAYERS: u32 = 0x40;
    const RACE_LAST: u32 = 0x80;

    const GAME_RACE: u32 = 0x0c;

    /// This module's gate word and magic (`target/gate/native/n24/gates.tsv`).
    const GATE: u32 = DATA + 0x34b0;
    const MAGIC: u32 = 0x5e24_001c;

    /// This module's private fixture range: DATA + 0xdc_0000 .. DATA + 0xe0_0000.
    const F: u32 = DATA + 0xdc_0000;
    const SELF: u32 = F + 0x1000;
    const GM: u32 = F + 0x2000;
    const VT: u32 = F + 0x3000;
    const WORLD: u32 = F + 0x3800;
    const GAME: u32 = F + 0x3900;
    const RACE_A: u32 = F + 0x4000;
    const RACE_B: u32 = F + 0x4100;
    const RIDERS: u32 = F + 0x5000;
    const RIDER_STRIDE: u32 = 0xc00;
    const METRIX: u32 = F + 0xa000;
    const METRIX_STRIDE: u32 = 0x480;
    const PLAYER0: u32 = F + 0xc000;

    fn put8(c: &mut Cpu, a: u32, v: u8) {
        c.bus.write8(a, v);
    }

    fn put16(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
    }

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn high_bits(r: &mut Rng, seed: u32) -> u64 {
        match seed % 4 {
            0 => 0,
            1 => 0xdead_beef_0000_0000,
            2 => 0xffff_ffff_0000_0000,
            _ => (r.next_u32() as u64) << 32,
        }
    }

    // --- Gated fake callees. ------------------------------------------------------------------

    macro_rules! gated_fake {
        ($fake:ident, $target:expr, $shard:ident, $generated:ident) => {
            fn $fake(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c, prev_cell($fake), ssx3_ee::$shard::$generated);
                }
                let ra = c.g[RA][0] as u32;
                fakes::fake(c, $target, ra);
            }
        };
    }

    gated_fake!(fake_be_get, 0x0014_dc80, s01, f_0014dc80__generated);
    gated_fake!(fake_be_iface, 0x0014_dd58, s01, f_0014dd58__generated);
    gated_fake!(fake_sort_score, 0x0023_8b70, s06, f_00238b70__generated);
    gated_fake!(fake_route_a, 0x0014_7d20, s01, f_00147d20__generated);
    gated_fake!(fake_route_b, 0x0014_7e18, s01, f_00147e18__generated);
    gated_fake!(fake_estimate, 0x0012_2e50, s00, f_00122e50__generated);
    gated_fake!(fake_memset, 0x0041_6210, s15, f_00416210__generated);
    gated_fake!(fake_player_char, 0x0014_7398, s01, f_00147398__generated);
    gated_fake!(fake_char_alt, 0x0014_7cb8, s01, f_00147cb8__generated);
    gated_fake!(fake_race_threshold, 0x0014_53d0, s01, f_001453d0__generated);

    /// Player-slot lookup: the real game returns a 0..9 rider index; keep the fake answer in
    /// that range so it can index the manager's character table.
    fn fake_player_slot(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_player_slot),
                ssx3_ee::s01::f_00146e98__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, 0x0014_6e98, ra);
        c.g[V0][0] = (c.g[V0][0] >> 4) & 3;
    }

    /// Race-active query: answer 0 when the fixture selects the inactive race address, else
    /// the deterministic hash (nonzero).
    fn fake_race_active(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_race_active),
                ssx3_ee::s00::f_0012a250__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, 0x0012_a250, ra);
        if (c.g[A0][0] as u32) == RACE_B {
            c.g[V0][0] = 0;
        }
    }

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            use std::ptr::addr_of_mut;
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_0014DC80),
                fake_be_get,
                prev_cell(fake_be_get),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_0014DD58),
                fake_be_iface,
                prev_cell(fake_be_iface),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_00238B70),
                fake_sort_score,
                prev_cell(fake_sort_score),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00147D20),
                fake_route_a,
                prev_cell(fake_route_a),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00147E18),
                fake_route_b,
                prev_cell(fake_route_b),
            );
            hook(
                addr_of_mut!(ssx3_ee::s00::OVERRIDE_00122E50),
                fake_estimate,
                prev_cell(fake_estimate),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_00416210),
                fake_memset,
                prev_cell(fake_memset),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00147398),
                fake_player_char,
                prev_cell(fake_player_char),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00147CB8),
                fake_char_alt,
                prev_cell(fake_char_alt),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_001453D0),
                fake_race_threshold,
                prev_cell(fake_race_threshold),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00146E98),
                fake_player_slot,
                prev_cell(fake_player_slot),
            );
            hook(
                addr_of_mut!(ssx3_ee::s00::OVERRIDE_0012A250),
                fake_race_active,
                prev_cell(fake_race_active),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[GP][0] = GAME_GP as u64;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        arm(c);
        r
    }

    macro_rules! pair_void {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
            }
        };
    }

    // --- GMHandler0_OnRiderFinished. ----------------------------------------------------------
    // Branches: both stats alignment paths (even/odd metrix offsets), DNF 0/1, inactive vs
    // active race, modes 1/2/3/0/4, empty and non-empty copy/sum loops (negative, zero and
    // positive AI counts), place < 3 / >= 3, quick-race 0/1, first and second sorts, case 2
    // place 0/1/2 vs >= 3 with the 0x147d20/0x147e18 callbacks, case 3 loop skip/run, done vs
    // unfinished riders (with 0x122e50 calls), lost vs kept with both callbacks, and final
    // place 0/1/other writes (0.7, 0.35, 0.0). Not reached: event delivery (no event is due),
    // unwind returns (`fake_det` always returns to `ra`).

    pair_void!(
        old_gm_handler0_on_rider_finished,
        new_gm_handler0_on_rider_finished,
        ssx3_ee::s06::f_00239230__generated,
        a_gm_handler0_on_rider_finished
    );

    #[test]
    fn gm_handler0_on_rider_finished_boundary() {
        fakes::boundary(
            old_gm_handler0_on_rider_finished,
            new_gm_handler0_on_rider_finished,
            120,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0023_9230);
                fill(c, &mut r, SELF.wrapping_sub(0x100), 0x80);
                fill(c, &mut r, GM, 0x40);
                let race = if seed % 6 == 0 { RACE_B } else { RACE_A };
                fill(c, &mut r, race, 0x40);
                put32(c, GAME_GP.wrapping_sub(0x848), WORLD);
                put32(c, WORLD.wrapping_add(WORLD_GAME), GAME);
                put32(c, GAME.wrapping_add(GAME_RACE), race);
                put32(c, GAME_GP.wrapping_sub(0x480), GM);

                let idx = (seed / 5) % 5;
                let quick_zero = ((seed / 25) % 2) == 0;
                put8(c, QUICK_RACE, if quick_zero { 0 } else { 1 });
                put32(
                    c,
                    GM.wrapping_add(GM_MODE),
                    [1u32, 2, 3, 0, 4][(seed % 5) as usize],
                );
                let count = [0u32, 1, 2, 4, 0xffff_fffe, 5][((seed / 7) % 6) as usize];
                put32(c, GM.wrapping_add(GM_COUNT), count);
                let last = match (seed / 5) % 4 {
                    0 => u32::MAX,
                    1 => 0,
                    2 => 1,
                    _ => 2,
                };
                put32(c, race.wrapping_add(RACE_LAST), last);

                let vals = [0u32, 1, 2, 3, 4, 0xffff_ffff];
                let place_kind = ((seed / 7) % 6) as u32;
                for i in 0..10u32 {
                    put32(c, STANDINGS.wrapping_add(4 * i), r.next_u32());
                    put32(c, OUT_FLAGS.wrapping_add(4 * i), r.next_u32());
                    put32(
                        c,
                        PLACE_TABLE.wrapping_add(4 * i),
                        vals[((place_kind + i) % 6) as usize],
                    );
                }
                for i in 0..6u32 {
                    let rider = RIDERS.wrapping_add(i * RIDER_STRIDE);
                    fill(c, &mut r, rider, 0x200);
                    let metrix = METRIX
                        .wrapping_add(i * METRIX_STRIDE)
                        .wrapping_add(if i % 2 == 1 { 4 } else { 0 });
                    fill(c, &mut r, metrix, 0x100);
                    put32(c, rider.wrapping_add(RIDER_METRIX), metrix);
                    let dnf = ((seed / 3) + i) & 1;
                    put32(c, rider.wrapping_add(RIDER_DNF), dnf);
                    let fin = [0u32, 0x3f80_0000, 0xbf80_0000, 0x8000_0001]
                        [(((seed / 7) + i) % 4) as usize];
                    put32(c, rider.wrapping_add(RIDER_FINISH_TIME), fin);
                    put32(
                        c,
                        metrix.wrapping_add(METRIX_STATS).wrapping_add(STATS_OFFSET),
                        r.next_u32(),
                    );
                    put32(c, race.wrapping_add(RACE_RIDERS).wrapping_add(4 * i), rider);
                    hold_live::<Rider>(c, rider);
                    hold_live::<RiderMetrix>(c, metrix);
                }
                fill(c, &mut r, PLAYER0, 0x20);
                put32(c, PLAYER0.wrapping_add(PLAYER_RIDER), RIDERS);
                put32(c, race.wrapping_add(RACE_PLAYERS), PLAYER0);
                put32(c, GAME_GP.wrapping_sub(0x515c), 0x3f33_3333);
                put32(c, GAME_GP.wrapping_sub(0x5158), 0x3eb3_3333);

                c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
                c.g[A1][0] = high_bits(&mut r, seed + 1) | idx as u64;
                // Half the seeds: the manager and the handler are typed (blocks stale; heats 0
                // and 4 write outside the score table through the raw fallback).
                if (seed / 60) % 2 == 1 {
                    hold_live::<GameModeMan>(c, GM);
                    hold_live::<BigAirHandler>(c, SELF);
                }
                // Half the seeds: the player's rider word is a live typed virtual-base pointer.
                maybe_stale::<VbPtr>(c, &mut r, PLAYER0 + PLAYER_RIDER);
            },
        );
    }

    // --- GMHandler2_Reset. -------------------------------------------------------------------
    // Branches: the single path through BE_GET/BE_IFACE(1), the manager fields and character
    // clear, two player-slot queries and the character lookup, the virtual reset slot
    // (`vt + 0x20` with a signed delta) and the trailing manager flags. Not reached: unwind
    // returns (`fake_det` always returns to `ra`); no data-dependent branches.

    pair_void!(
        old_gm_handler2_reset,
        new_gm_handler2_reset,
        ssx3_ee::s06::f_0023b170__generated,
        a_gm_handler2_reset
    );

    #[test]
    fn gm_handler2_reset_boundary() {
        fakes::boundary(
            old_gm_handler2_reset,
            new_gm_handler2_reset,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0023_b170);
                fill(c, &mut r, SELF, 0x20);
                fill(c, &mut r, GM, 0x40);
                fill(c, &mut r, VT, 0x20);
                put32(c, SELF, VT);
                let delta = (r.next_u32() % 0x40) as i16 - 0x20;
                put16(c, VT.wrapping_add(0x20), delta as u16);
                put32(c, VT.wrapping_add(0x24), fakes::FAKE);
                put32(c, GAME_GP.wrapping_sub(0x480), GM);
                c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
                // Half the seeds: the manager is typed (its block stale).
                if seed % 2 == 1 {
                    hold_live::<GameModeMan>(c, GM);
                }
            },
        );
    }

    // --- GMHandler0_InitStandings. -----------------------------------------------------------
    // Branches: non-simulated rows skipped (nA <= 0) vs executed (1..6 rows), simulated loop
    // skipped (nB 0) vs executed (1 or 2 riders), race path byte clear vs nonzero (fresh vs
    // repeated heat thresholds in heats 1 and 2), and the final score sort with nA + nB rows.
    // Not reached: event delivery (no event is due), unwind returns (`fake_det` always returns
    // to `ra`).

    pair_void!(
        old_gm_handler0_init_standings,
        new_gm_handler0_init_standings,
        ssx3_ee::s06::f_00239aa0__generated,
        a_gm_handler0_init_standings
    );

    #[test]
    fn gm_handler0_init_standings_boundary() {
        fakes::boundary(
            old_gm_handler0_init_standings,
            new_gm_handler0_init_standings,
            120,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0023_9aa0);
                fill(c, &mut r, SELF, 0x100);
                fill(c, &mut r, GM, 0x40);
                put32(c, GAME_GP.wrapping_sub(0x480), GM);
                let num = ((seed / 3) % 6) as u32;
                let sim = (seed % 3) as u32;
                put32(c, GM.wrapping_add(GM_COUNT), num);
                put32(c, GM.wrapping_add(GM_SIM_AI), sim);
                put8(c, QUICK_RACE, if (seed / 9) % 2 == 0 { 0 } else { 1 });
                for i in 0..10u32 {
                    put32(c, STANDINGS.wrapping_add(4 * i), r.next_u32());
                    put32(c, PLACE_TABLE.wrapping_add(4 * i), r.next_u32());
                    put32(c, OUT_FLAGS.wrapping_add(4 * i), r.next_u32());
                }
                c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
                // Half the seeds: the manager and the handler are typed (blocks stale).
                if (seed / 36) % 2 == 1 {
                    hold_live::<GameModeMan>(c, GM);
                    hold_live::<BigAirHandler>(c, SELF);
                }
            },
        );
    }

    // --- GMHandler9_OnRiderFinished. ---------------------------------------------------------
    // Branches: both stats alignment paths, DNF 0/1, inactive vs active race, the over path's
    // two-row sort, and ranked (place > 0) vs unranked (place <= 0, including negative values)
    // rider flag clears. Not reached: event delivery in the copy loop (no event is due),
    // unwind returns (`fake_det` always returns to `ra`).

    pair_void!(
        old_gm_handler9_on_rider_finished,
        new_gm_handler9_on_rider_finished,
        ssx3_ee::s06::f_00239ec8__generated,
        a_gm_handler9_on_rider_finished
    );

    #[test]
    fn gm_handler9_on_rider_finished_boundary() {
        fakes::boundary(
            old_gm_handler9_on_rider_finished,
            new_gm_handler9_on_rider_finished,
            120,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0023_9ec8);
                fill(c, &mut r, GM, 0x40);
                let race = if seed % 7 == 0 { RACE_B } else { RACE_A };
                fill(c, &mut r, race, 0x40);
                put32(c, GAME_GP.wrapping_sub(0x848), WORLD);
                put32(c, WORLD.wrapping_add(WORLD_GAME), GAME);
                put32(c, GAME.wrapping_add(GAME_RACE), race);
                put32(c, GAME_GP.wrapping_sub(0x480), GM);

                let idx = seed % 5;
                let dnf = (seed / 5) & 1;
                let ranks = [0u32, 1, 5, 0xffff_ffff, 0x8000_0000];
                let rank_kind = ((seed / 7) % 5) as u32;
                for i in 0..10u32 {
                    put32(c, STANDINGS.wrapping_add(4 * i), r.next_u32());
                    put32(c, OUT_FLAGS.wrapping_add(4 * i), r.next_u32());
                    put32(
                        c,
                        PLACE_TABLE.wrapping_add(4 * i),
                        ranks[((rank_kind + i) % 5) as usize],
                    );
                }
                for i in 0..6u32 {
                    let rider = RIDERS.wrapping_add(i * RIDER_STRIDE);
                    fill(c, &mut r, rider, 0x200);
                    let metrix = METRIX
                        .wrapping_add(i * METRIX_STRIDE)
                        .wrapping_add(if i % 2 == 1 { 4 } else { 0 });
                    fill(c, &mut r, metrix, 0x100);
                    put32(c, rider.wrapping_add(RIDER_METRIX), metrix);
                    put32(c, rider.wrapping_add(RIDER_DNF), dnf);
                    put32(
                        c,
                        metrix.wrapping_add(METRIX_STATS).wrapping_add(STATS_OFFSET),
                        r.next_u32(),
                    );
                    put32(c, race.wrapping_add(RACE_RIDERS).wrapping_add(4 * i), rider);
                    hold_live::<Rider>(c, rider);
                    hold_live::<RiderMetrix>(c, metrix);
                }
                c.g[A1][0] = high_bits(&mut r, seed) | idx as u64;
                // Half the seeds: the manager is typed (its block stale).
                if (seed / 60) % 2 == 1 {
                    hold_live::<GameModeMan>(c, GM);
                }
            },
        );
    }
}
