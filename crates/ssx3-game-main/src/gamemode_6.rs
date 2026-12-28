//! `gamemode_6` (main loop and game modes), native (`docs/plans/single-loop.md`, cluster n24,
//! list `list-n24-main-gamemode-6`): the rival time handler's reset and finish callback, the
//! rival point handler's finish callback and the handler 8 reset.
//!
//! The game-mode manager (`gp-0x480`) and the multiplayer race handler are typed objects
//! (`ssx3_game_base::gamemode`, `docs/plans/typed-state.md`), read and changed through their
//! address-keyed helpers; a rider slot past the manager's ten (a state the game never reaches) is
//! the old raw access (`gamemode_4::set_gm_rider_word`). The two table clears stay the guest
//! `memset`, run with the typed table lent to it. The world -> game -> race chain (`gp-0x848`),
//! the standings/time/out tables (`0x536640`/`0x536730`/`0x5366a8`), the handlers' vtables and
//! the rider objects stay in guest RAM at their original layouts and are reached through the named
//! offsets below. Calls into code that is still register-level go through `call_full` by address
//! with whole 64-bit argument lanes (same-unit calls included, so the call logs match the
//! generated bodies'). V-table methods use the slot's signed halfword `this` adjustment
//! (`call_virtual`).
//!
//! Floats: the rider finish-time test (`mFinishTime >= 0.0f`) is a PS2 float compare (total-order
//! key, denormals read as zero), so it goes through [`FpuF32`]. Loop back edges keep the old
//! `event_due`/`deliver_event_here` checks at the generated loop head addresses; native code
//! charges no cycles.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers (including
//! the private `0xa0`-byte rider stats copy in `GMHandler6_OnRiderFinished`, whose source bytes
//! are folded into the one word the function reads back out of it), the stale argument registers
//! and scratch values the old bodies leave for callees that ignore them, and the incidental `v0`
//! of void paths (the adapters leave the last callee result untouched). Kernel services: none.
//! No function is held out of `TYPED`.

use crate::abi::arg64;
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::events::{deliver_event_here, event_due};
use crate::gamemode_4::{RiderTable, set_gm_rider_word};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::gamemode::{read_game_mode_man, with_game_mode_man};
use ssx3_game_base::race::{GameModule, ai_table_word, read_metrix, read_rider, with_rider};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

/// `BELibrary_GetInstance()` (0x14dc80).
const BE_GET: u32 = 0x0014_dc80;
/// `BELibrary_GetInterface(be, kind)` (0x14dd58).
const BE_IFACE: u32 = 0x0014_dd58;
/// `BENewPlayerInt_GetHumanRider(player, slot)` (0x146e98).
const GET_HUMAN_RIDER: u32 = 0x0014_6e98;
/// `BENewPlayerInt_GetCharacter(player, slot)` (0x147398).
const GET_CHARACTER: u32 = 0x0014_7398;
/// `BENewPlayerInt_GetAltCharacter(player, slot)` (0x147410).
const GET_ALT_CHARACTER: u32 = 0x0014_7410;
/// `BENewPlayerInt_GetCharacterBySlot(player, slot)` (0x147488).
const GET_CHARACTER_BY_SLOT: u32 = 0x0014_7488;
/// `BENewPlayerInt_GetAltCharacterBySlot(player, slot)` (0x1474c8).
const GET_ALT_CHARACTER_BY_SLOT: u32 = 0x0014_74c8;
/// `BENewRaceInt_GetPeakRivalCharacter(race)` (0x145750).
const GET_PEAK_RIVAL_CHARACTER: u32 = 0x0014_5750;
/// `AI_AllPlayersFinished(race)` (0x12a250).
const AI_ALL_PLAYERS_FINISHED: u32 = 0x0012_a250;
/// `Rider_EstimateFinishTime(rider)` (0x122d78).
const RIDER_ESTIMATE_TICK: u32 = 0x0012_2d78;
/// `Rider_EstimateFinalScore(rider)` (0x122e50).
const RIDER_ESTIMATE_SCORE: u32 = 0x0012_2e50;
/// `GameModeMan_SortByTime(manager, count)` (0x238bf8).
const SORT_BY_TIME: u32 = 0x0023_8bf8;
/// `GameModeMan_SortByScore(manager, count)` (0x238b70).
const SORT_BY_SCORE: u32 = 0x0023_8b70;
/// `GMHandler8_PickOpponents(self)` (0x23b0a8).
const PICK_OPPONENTS: u32 = 0x0023_b0a8;
/// `memset(p, c, n)` (0x416210).
const MEMSET: u32 = 0x0041_6210;

// --- Guest data, globals and layouts. ----------------------------------------------------------

/// `gp - 0x480`: the `cGameModeMan*` singleton pointer.
const GP_GAME_MODE_MAN: i32 = -0x480;
/// `gp - 0x848`: the world singleton pointer.
const GP_WORLD: i32 = -0x848;
/// `D_00534B30`: profile/online word checked by the handler 8 reset.
const PROFILE_FLAG: u32 = 0x0053_4b30;
/// `D_00535C04`: the interface word copied into the manager's player count when profiling.
const PROFILE_COUNT: u32 = 0x0053_5c04;
/// `D_00535C11`: the quick-race flag (`2` = two players).
const QUICK_RACE: u32 = 0x0053_5c11;
/// The standings time/point table `D_00536640`, the out/DNF flag table `D_005366A8` and the
/// sorted order/medal table `D_00536730`.
const STANDINGS: u32 = 0x0053_6640;
const OUT_FLAGS: u32 = 0x0053_66a8;
const SORTED: u32 = 0x0053_6730;

/// World -> game -> race chain offsets and the race's rider pointer table.
const WORLD_GAME: u32 = 0x84;

/// `cRider`'s embedded state object.
const RIDER_STATE: u32 = 0x6c0;
/// `cRider`'s state v-table slots (`isActive` at `+0x40`, `isFinished` at `+0x48`).
const RIDER_VT_ACTIVE: u32 = 0x40;
const RIDER_VT_FINISHED: u32 = 0x48;
/// The handler reset slot (`vt + 0x28`).
const HANDLER_VT_RESET: u32 = 0x28;

/// `cGameModeMan::iCharacters` (`+0x18`, ten words): the table the rival time reset clears with
/// the guest `memset`; and the multiplayer race handler's time table (`uiTime`, `self + 4`, ten
/// words) its reset clears the same way.
const GM_CHARS: u32 = 0x18;
const GM_CHARS_BYTES: u64 = 0x28;
const MP_TIME: u32 = 0x04;
const MP_TIME_BYTES: u64 = 0x28;
/// `cGameModeMan` field offsets the fixtures write.
#[cfg(test)]
const GM_COUNT: u32 = 0x10;
#[cfg(test)]
const GM_ROUND: u32 = 0x70;
#[cfg(test)]
const GM_F74: u32 = 0x74;
#[cfg(test)]
const GM_F84: u32 = 0x84;
#[cfg(test)]
const GM_F9C: u32 = 0x9c;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn gp_at(c: &Cpu, off: i32) -> u32 {
    (c.g[GP][0] as u32).wrapping_add(off as u32)
}

/// A `lw` from a gp-relative global, whole (sign-extended) 64-bit lane.
#[inline]
fn gp_load(c: &mut Cpu, off: i32) -> u64 {
    let a = gp_at(c, off);
    c.lw(a)
}

/// The game-mode manager pointer (`lw gp-0x480`), whole lane.
#[inline]
fn gm_ptr(c: &mut Cpu) -> u64 {
    gp_load(c, GP_GAME_MODE_MAN)
}

/// The world pointer (`lw gp-0x848`), whole lane.
#[inline]
fn world_ptr(c: &mut Cpu) -> u64 {
    gp_load(c, GP_WORLD)
}

/// `GetRace()`: `world -> +0x84 -> +0xc`, whole lane.
#[inline]
fn race_ptr(c: &mut Cpu) -> u64 {
    let world = world_ptr(c) as u32;
    let game = rd32(c, world.wrapping_add(WORLD_GAME));
    sx(c.read_object::<GameModule, _>(game, |g| g.ai))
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

/// Call a guest v-table slot (`{ i16 delta; i16; u32 fn }` at `vtable + slot`) with the adjusted
/// `this` and up to seven extra whole arguments.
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

/// The rider at `race + 0x28 + idx_off` (the caller's `idx << 2`), reading the full world chain
/// fresh from `gp`.
fn rider_at(c: &mut Cpu, idx_off: u32) -> u32 {
    let world = world_ptr(c) as u32;
    let game = rd32(c, world.wrapping_add(WORLD_GAME));
    let race = c.read_object::<GameModule, _>(game, |g| g.ai);
    ai_table_word(c, race, idx_off / 4)
}

/// The rider at `race + 0x28 + idx_off` from an already loaded `world` pointer.
fn rider_in_world(c: &mut Cpu, world: u32, idx_off: u32) -> u32 {
    let game = rd32(c, world.wrapping_add(WORLD_GAME));
    let race = c.read_object::<GameModule, _>(game, |g| g.ai);
    ai_table_word(c, race, idx_off / 4)
}

/// The rider's `isFinished`/`isActive` virtual query on the embedded state object at
/// `rider + 0x6c0`, returning the whole 64-bit result.
fn rider_state_call(c: &mut Cpu, rider: u32, slot: u32) -> R<u64> {
    let object = rider.wrapping_add(RIDER_STATE);
    let vt = rd32(c, object);
    call_virtual(c, vt, slot, object, &[])
}

/// Whether the rider's finish timer is non-negative in PS2 float order (`0.0f <= timer`, the old
/// `mtc1 f20, 0; c.le.s f20, f0`). Denormals read as zero and `-0.0` is non-negative.
fn finish_time_nonnegative(bits: u32) -> bool {
    FpuF32::ZERO.key() <= FpuF32(bits).key()
}

/// `number_ai + 1` of the manager at `gm`, as the sign-extended register the old `lw; addiu`
/// gave.
fn rider_rows(c: &mut Cpu, gm: u32) -> u64 {
    let n = read_game_mode_man(c, gm, |m| m.number_ai) as u32;
    sx(n.wrapping_add(1))
}

/// The two finish-time estimate loops (points/time handlers): for `i` in `0..=manager->count`,
/// write `estimator(rider_i)` into the 32-bit table entry when rider `i`'s finish time is not
/// yet non-negative; the manager and world chain are re-read each pass, and the old event check
/// stays at the loop's head.
fn estimate_times(c: &mut Cpu, table: u32, estimator: u32, head: u32) -> R<()> {
    let gm = gm_ptr(c) as u32;
    let bound = rider_rows(c, gm);
    if (bound as i64) <= 0 {
        return Ok(());
    }
    let mut i: u32 = 0;
    let mut entry = table;
    loop {
        let rider = rider_at(c, sx(i << 2) as u32);
        let bits = read_rider(c, rider, |r| r.finish_time.to_bits());
        let done = finish_time_nonnegative(bits);
        if !done {
            let estimate = call_full(c, estimator, [sx(rider), 0, 0, 0, 0, 0, 0, 0])?;
            c.sw(entry, estimate);
        }
        let gm = gm_ptr(c) as u32;
        i = i.wrapping_add(1);
        let limit = rider_rows(c, gm);
        let more = (sx(i) as i64) < (limit as i64);
        entry = entry.wrapping_add(4);
        if !more {
            return Ok(());
        }
        if event_due(c) {
            deliver_event_here(c, head);
        }
    }
}

// --- GMHandler8_Reset (0x0023ac88). ------------------------------------------------------------

/// `void GMHandler8_Reset(self)` (0x23ac88, `cGMMPRaceHandler::init`): initialise the
/// race-mode manager fields, copy the profile count when the profile word is set, clear the
/// handler's time table (`memset(self + 4, 9, 0x28)`, the table lent to the guest call),
/// dispatch the handler reset slot (`vt + 0x28`), copy the two character and alt-character ids
/// of the player interface into the manager and pick opponents when the event is done, then
/// clear the manager's event-done flag.
pub fn gm_handler8_reset(c: &mut Cpu, self_full: u64) -> R<()> {
    let self_low = self_full as u32;
    let be = call_full(c, BE_GET, [0; 8])?;
    let player = call_full(c, BE_IFACE, [be, 1, 0, 0, 0, 0, 0, 0])?;

    let gm = gm_ptr(c) as u32;
    with_game_mode_man(c, gm, |m| m.number_ai = 4);
    let world = world_ptr(c) as u32;
    with_game_mode_man(c, gm, |m| {
        m.current_game_path = 2;
        m.restore_heat = 3;
        m.next_location = -1;
        m.unk_94 = 0;
        m.unk_90 = 0;
        m.are_results_locked = 0;
        m.is_last_heat = 1;
        m.is_timed_event = 0;
        m.current_game_event = 0;
        m.heat_num = 3;
        m.next_heat = 3;
    });

    let world_iface = rd32(c, world.wrapping_add(0x78));
    call_full(c, BE_IFACE, [sx(world_iface), 7, 0, 0, 0, 0, 0, 0])?;

    let profile = rd32(c, PROFILE_FLAG);
    if profile != 0 {
        let be2 = call_full(c, BE_GET, [0; 8])?;
        let _ = call_full(c, BE_IFACE, [be2, 0, 0, 0, 0, 0, 0, 0])?;
        let gm = gm_ptr(c) as u32;
        let count = rd32(c, PROFILE_COUNT) as i32;
        with_game_mode_man(c, gm, |m| m.number_ai = count);
    }

    let clear = self_low.wrapping_add(MP_TIME);
    let gm = gm_ptr(c) as u32;
    with_game_mode_man(c, gm, |m| {
        m.has_point_target = 0;
        m.sim_ai = 0;
        m.unk_80 = 0;
        m.time_limit = 0;
        m.point_target = 0;
    });
    c.lend_span(clear, MP_TIME_BYTES as u32, |c| {
        call_full(c, MEMSET, [sx(clear), 9, MP_TIME_BYTES, 0, 0, 0, 0, 0])
    })?;

    let vt = rd32(c, self_low);
    call_virtual(c, vt, HANDLER_VT_RESET, self_low, &[])?;

    let word = |v: u64| v as u32 as i32;
    let char0 = call_full(c, GET_CHARACTER_BY_SLOT, [player, 0, 0, 0, 0, 0, 0, 0])?;
    let gm = gm_ptr(c) as u32;
    with_game_mode_man(c, gm, |m| m.characters[0] = word(char0));
    let char1 = call_full(c, GET_CHARACTER_BY_SLOT, [player, 1, 0, 0, 0, 0, 0, 0])?;
    let gm = gm_ptr(c) as u32;
    with_game_mode_man(c, gm, |m| m.characters[1] = word(char1));
    let alt0 = call_full(c, GET_ALT_CHARACTER_BY_SLOT, [player, 0, 0, 0, 0, 0, 0, 0])?;
    let gm = gm_ptr(c) as u32;
    with_game_mode_man(c, gm, |m| m.cheat_characters[0] = word(alt0));
    let alt1 = call_full(c, GET_ALT_CHARACTER_BY_SLOT, [player, 1, 0, 0, 0, 0, 0, 0])?;
    let gm = gm_ptr(c) as u32;
    let done = with_game_mode_man(c, gm, |m| {
        m.cheat_characters[1] = word(alt1);
        m.is_event_done
    });
    if done == 1 {
        call_full(c, PICK_OPPONENTS, [self_full, 0, 0, 0, 0, 0, 0, 0])?;
    }
    let gm = gm_ptr(c) as u32;
    with_game_mode_man(c, gm, |m| m.is_event_done = 0);
    Ok(())
}

// --- GMHandler5_Reset (0x0023b6c0). ------------------------------------------------------------

/// `void GMHandler5_Reset(self)` (0x23b6c0, `cGMRivalTimeHandler::init`): the rival time
/// handler's reset. Clear the manager's race fields, dispatch the handler reset slot
/// (`vt + 0x28`) and fill the character tables: when the quick-race flag is 2, from the two human
/// riders' slots and characters; otherwise clear the characters to -1 (the guest `memset`, with
/// the table lent to it) and fill the player's and the race opponent's slots.
pub fn gm_handler5_reset(c: &mut Cpu, self_full: u64) -> R<()> {
    let self_low = self_full as u32;
    let be = call_full(c, BE_GET, [0; 8])?;
    let player = call_full(c, BE_IFACE, [be, 1, 0, 0, 0, 0, 0, 0])?;
    let be2 = call_full(c, BE_GET, [0; 8])?;
    let race = call_full(c, BE_IFACE, [be2, 0, 0, 0, 0, 0, 0, 0])?;

    let gm = gm_ptr(c) as u32;
    with_game_mode_man(c, gm, |m| {
        m.next_location = -1;
        m.is_last_heat = 1;
        m.are_results_locked = 0;
        m.heat_num = 1;
        m.number_ai = 1;
        m.sim_ai = 0;
        m.location = -1;
        m.next_heat = 1;
        m.restore_heat = 1;
        m.time_limit = 0;
        m.point_target = 0;
        m.unk_80 = 0;
        m.is_event_done = 0;
        m.is_timed_event = 0;
        m.has_point_target = 0;
        m.unk_90 = 0;
        m.unk_94 = 0;
    });

    let vt = rd32(c, self_low);
    call_virtual(c, vt, HANDLER_VT_RESET, self_low, &[])?;

    use RiderTable::{Characters, CheatCharacters};
    if c.lb(QUICK_RACE) == 2 {
        let gm = gm_ptr(c) as u32;
        with_game_mode_man(c, gm, |m| m.number_ai = 0);
        let p0 = call_full(c, GET_HUMAN_RIDER, [player, 0, 0, 0, 0, 0, 0, 0])?;
        let p1 = call_full(c, GET_HUMAN_RIDER, [player, 1, 0, 0, 0, 0, 0, 0])?;
        let off0 = (p0 as u32).wrapping_shl(2);
        let off1 = (p1 as u32).wrapping_shl(2);

        let char0 = call_full(c, GET_CHARACTER, [player, p0, 0, 0, 0, 0, 0, 0])?;
        let gm = gm_ptr(c) as u32;
        set_gm_rider_word(c, gm, Characters, off0, char0);
        let alt0 = call_full(c, GET_ALT_CHARACTER, [player, p0, 0, 0, 0, 0, 0, 0])?;
        let gm = gm_ptr(c) as u32;
        set_gm_rider_word(c, gm, CheatCharacters, off0, alt0);

        let char1 = call_full(c, GET_CHARACTER, [player, p1, 0, 0, 0, 0, 0, 0])?;
        let gm = gm_ptr(c) as u32;
        set_gm_rider_word(c, gm, Characters, off1, char1);
        let alt1 = call_full(c, GET_ALT_CHARACTER, [player, p1, 0, 0, 0, 0, 0, 0])?;
        let gm = gm_ptr(c) as u32;
        set_gm_rider_word(c, gm, CheatCharacters, off1, alt1);
    } else {
        let gm = gm_ptr(c) as u32;
        let chars = gm.wrapping_add(GM_CHARS);
        c.lend_span(chars, GM_CHARS_BYTES as u32, |c| {
            call_full(
                c,
                MEMSET,
                [sx(chars), u64::MAX, GM_CHARS_BYTES, 0, 0, 0, 0, 0],
            )
        })?;
        let p = call_full(c, GET_HUMAN_RIDER, [player, 0, 0, 0, 0, 0, 0, 0])?;
        let second = call_full(c, GET_HUMAN_RIDER, [player, 0, 0, 0, 0, 0, 0, 0])?;
        let character = call_full(c, GET_CHARACTER, [player, second, 0, 0, 0, 0, 0, 0])?;
        let gm = gm_ptr(c) as u32;
        let off = (p as u32).wrapping_shl(2);
        set_gm_rider_word(c, gm, Characters, off, character);

        let p2 = call_full(c, GET_HUMAN_RIDER, [player, 0, 0, 0, 0, 0, 0, 0])?;
        let opponent = call_full(c, GET_PEAK_RIVAL_CHARACTER, [race, 0, 0, 0, 0, 0, 0, 0])?;
        let gm = gm_ptr(c) as u32;
        let opp_off = (p2 as u32).wrapping_add(1).wrapping_shl(2);
        set_gm_rider_word(c, gm, Characters, opp_off, opponent);

        let p3 = call_full(c, GET_HUMAN_RIDER, [player, 0, 0, 0, 0, 0, 0, 0])?;
        let gm = gm_ptr(c) as u32;
        let alt_off = (p3 as u32).wrapping_add(1).wrapping_shl(2);
        set_gm_rider_word(c, gm, CheatCharacters, alt_off, 0);
    }
    Ok(())
}

// --- GMHandler5_OnRiderFinished (0x0023b8c8). --------------------------------------------------

/// `void GMHandler5_OnRiderFinished(self, int idx)` (0x23b8c8, `cGMRivalTimeHandler::
/// raceFinish`): the rival time handler's finish
/// step. Record the rider's finish tick (or the DNF tick/flag) in the time and out tables unless
/// the race is finished and the rider's state reports finished; once the race has finished and
/// the rider is active, sort by time and either clear the rider's marker or, when the player has
/// not taken the free slot, mark the rider and advance the round.
pub fn gm_handler5_on_rider_finished(c: &mut Cpu, idx_full: u64) -> R<()> {
    let idx_off = (idx_full as u32).wrapping_shl(2);
    let race = race_ptr(c);
    let first_finished = call_full(c, AI_ALL_PLAYERS_FINISHED, [race, 0, 0, 0, 0, 0, 0, 0])?;
    let world = world_ptr(c) as u32;
    let skip_update = if first_finished == 0 {
        false
    } else {
        let rider = rider_in_world(c, world, idx_off);
        rider_state_call(c, rider, RIDER_VT_FINISHED)? != 0
    };
    if !skip_update {
        let rider = rider_at(c, idx_off);
        let dnf = read_rider(c, rider, |r| r.did_not_finish) != 0;
        if dnf {
            let time = crate::gamemode::out_time(c);
            c.sw(STANDINGS.wrapping_add(idx_off), time as u64);
            c.sw(OUT_FLAGS.wrapping_add(idx_off), 1);
        } else {
            let tick = read_rider(c, rider, |r| r.finish_tick) as u32;
            c.sw(STANDINGS.wrapping_add(idx_off), tick as u64);
            c.sw(OUT_FLAGS.wrapping_add(idx_off), 0);
        }
    }

    let world = world_ptr(c) as u32;
    let race2 = {
        let game = rd32(c, world.wrapping_add(WORLD_GAME));
        c.read_object::<GameModule, _>(game, |g| g.ai)
    };
    let second_finished = call_full(c, AI_ALL_PLAYERS_FINISHED, [sx(race2), 0, 0, 0, 0, 0, 0, 0])?;
    let world = world_ptr(c) as u32;
    if second_finished == 0 {
        return Ok(());
    }
    let rider = rider_in_world(c, world, idx_off);
    let active = rider_state_call(c, rider, RIDER_VT_ACTIVE)?;
    if active == 0 {
        return Ok(());
    }

    let be = call_full(c, BE_GET, [0; 8])?;
    let _ = call_full(c, BE_IFACE, [be, 0, 0, 0, 0, 0, 0, 0])?;
    if c.lb(QUICK_RACE) == 2 {
        let gm = gm_ptr(c);
        let _ = call_full(c, SORT_BY_TIME, [gm, 10, 0, 0, 0, 0, 0, 0])?;
        let gm = gm_ptr(c) as u32;
        with_game_mode_man(c, gm, |m| m.are_results_locked = 1);
        let t0 = c.lw(STANDINGS);
        let t1 = c.lw(STANDINGS + 4);
        let mut winner: u64 = 1;
        if t0 < t1 {
            winner = 0;
        }
        let world = world_ptr(c) as u32;
        if idx_full == winner {
            return Ok(());
        }
        let rider = rider_in_world(c, world, idx_off);
        with_rider(c, rider, |r| r.should_celebrate_at_finish = 0);
    } else {
        estimate_times(c, STANDINGS, RIDER_ESTIMATE_TICK, 0x0023_ba78)?;

        let be = call_full(c, BE_GET, [0; 8])?;
        let player = call_full(c, BE_IFACE, [be, 1, 0, 0, 0, 0, 0, 0])?;
        let human = call_full(c, GET_HUMAN_RIDER, [player, 0, 0, 0, 0, 0, 0, 0])?;
        let gm = gm_ptr(c);
        with_game_mode_man(c, gm as u32, |m| m.are_results_locked = 1);
        let _ = call_full(c, SORT_BY_TIME, [gm, 10, 0, 0, 0, 0, 0, 0])?;
        let slot_off = (human as u32).wrapping_shl(2);
        let slot_taken = rd32(c, SORTED.wrapping_add(slot_off)) != 0;
        let world = world_ptr(c) as u32;
        if slot_taken {
            let rider = rider_in_world(c, world, idx_off);
            with_rider(c, rider, |r| r.should_celebrate_at_finish = 0);
            return Ok(());
        }
        let rider = rider_in_world(c, world, idx_off);
        let dnf = read_rider(c, rider, |r| r.did_not_finish) != 0;
        let world = world_ptr(c) as u32;
        if dnf {
            let rider = rider_in_world(c, world, idx_off);
            with_rider(c, rider, |r| r.should_celebrate_at_finish = 0);
            return Ok(());
        }
        with_rider(c, rider, |r| r.should_celebrate_at_finish = 1);
        let gm = gm_ptr(c) as u32;
        with_game_mode_man(c, gm, |m| {
            m.is_event_done = 1;
            m.restore_heat = m.next_heat;
            m.next_heat = 0;
        });
    }
    Ok(())
}

// --- GMHandler6_OnRiderFinished (0x0023bdb8). --------------------------------------------------

/// `void GMHandler6_OnRiderFinished(self, int idx)` (0x23bdb8, `cGMRivalPointHandler::
/// raceFinish`): the rival point handler's finish
/// step. Record the rider's score (or DNF flag) in the standings/out tables; once the race has
/// finished, sort by score and either clear the rider's marker or, when the player has not taken
/// the free slot, mark the rider and advance the round.
pub fn gm_handler6_on_rider_finished(c: &mut Cpu, idx_full: u64) -> R<()> {
    let idx_off = (idx_full as u32).wrapping_shl(2);
    let world = world_ptr(c) as u32;
    let rider = rider_in_world(c, world, idx_off);
    let dnf = read_rider(c, rider, |r| r.did_not_finish) != 0;
    if dnf {
        c.sw(STANDINGS.wrapping_add(idx_off), 0);
        c.sw(OUT_FLAGS.wrapping_add(idx_off), 1);
    } else {
        // The old body copies the whole 0xac-byte stats block and reads back only this word.
        let metrix = read_rider(c, rider, |r| r.metrix);
        let time = read_metrix(c, metrix, |m| m.totals.total_points) as u32;
        c.sw(OUT_FLAGS.wrapping_add(idx_off), 0);
        c.sw(STANDINGS.wrapping_add(idx_off), time as u64);
    }

    let world = world_ptr(c) as u32;
    let race = {
        let game = rd32(c, world.wrapping_add(WORLD_GAME));
        c.read_object::<GameModule, _>(game, |g| g.ai)
    };
    let finished = call_full(c, AI_ALL_PLAYERS_FINISHED, [sx(race), 0, 0, 0, 0, 0, 0, 0])?;
    if finished == 0 {
        return Ok(());
    }

    let be = call_full(c, BE_GET, [0; 8])?;
    let _ = call_full(c, BE_IFACE, [be, 0, 0, 0, 0, 0, 0, 0])?;
    if c.lb(QUICK_RACE) == 2 {
        let gm = gm_ptr(c);
        let _ = call_full(c, SORT_BY_SCORE, [gm, 2, 0, 0, 0, 0, 0, 0])?;
        let gm = gm_ptr(c) as u32;
        with_game_mode_man(c, gm, |m| m.are_results_locked = 1);
        let t0 = c.lw(STANDINGS);
        let t1 = c.lw(STANDINGS + 4);
        let winner: u64 = if t1 < t0 { 0 } else { 1 };
        let world = world_ptr(c) as u32;
        if idx_full == winner {
            return Ok(());
        }
        let rider = rider_in_world(c, world, idx_off);
        with_rider(c, rider, |r| r.should_celebrate_at_finish = 0);
    } else {
        estimate_times(c, STANDINGS, RIDER_ESTIMATE_SCORE, 0x0023_bfb0)?;

        let be = call_full(c, BE_GET, [0; 8])?;
        let player = call_full(c, BE_IFACE, [be, 1, 0, 0, 0, 0, 0, 0])?;
        let human = call_full(c, GET_HUMAN_RIDER, [player, 0, 0, 0, 0, 0, 0, 0])?;
        let gm = gm_ptr(c);
        with_game_mode_man(c, gm as u32, |m| m.are_results_locked = 1);
        let _ = call_full(c, SORT_BY_SCORE, [gm, 2, 0, 0, 0, 0, 0, 0])?;
        let slot_off = (human as u32).wrapping_shl(2);
        let slot_taken = rd32(c, SORTED.wrapping_add(slot_off)) != 0;
        let world = world_ptr(c) as u32;
        if slot_taken {
            let rider = rider_in_world(c, world, idx_off);
            with_rider(c, rider, |r| r.should_celebrate_at_finish = 0);
            return Ok(());
        }
        let rider = rider_in_world(c, world, idx_off);
        let dnf = read_rider(c, rider, |r| r.did_not_finish) != 0;
        let world = world_ptr(c) as u32;
        if dnf {
            let rider = rider_in_world(c, world, idx_off);
            with_rider(c, rider, |r| r.should_celebrate_at_finish = 0);
            return Ok(());
        }
        with_rider(c, rider, |r| r.should_celebrate_at_finish = 1);
        let gm = gm_ptr(c) as u32;
        with_game_mode_man(c, gm, |m| {
            m.is_event_done = 1;
            m.restore_heat = m.next_heat;
            m.next_heat = 0;
        });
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

fn a_gm_handler8_reset(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = gm_handler8_reset(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_gm_handler5_reset(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = gm_handler5_reset(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_gm_handler5_on_rider_finished(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = gm_handler5_on_rider_finished(c, arg64(c, 1));
    done_void(c, ra, r);
}

fn a_gm_handler6_on_rider_finished(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = gm_handler6_on_rider_finished(c, arg64(c, 1));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0023_ac88, a_gm_handler8_reset, "GMHandler8_Reset"),
    (0x0023_b6c0, a_gm_handler5_reset, "GMHandler5_Reset"),
    (
        0x0023_b8c8,
        a_gm_handler5_on_rider_finished,
        "GMHandler5_OnRiderFinished",
    ),
    (
        0x0023_bdb8,
        a_gm_handler6_on_rider_finished,
        "GMHandler6_OnRiderFinished",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::hold_live;
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, GP, RA, V0};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::gamemode::{GameModeMan, MpRaceHandler};
    use ssx3_game_base::race::{Rider, RiderMetrix};

    // The offsets of typed fields, to fill the block.
    const RIDER_FINISH_TIME: u32 = 0x470;
    const RIDER_FINISH_TICK: u32 = 0x478;
    const RIDER_DID_NOT_FINISH: u32 = 0x480;
    const RIDER_FLAG_100: u32 = 0x100;
    const RIDER_METRIX: u32 = 0x790;

    const GAME_RACE: u32 = 0x0c;
    const RACE_RIDERS: u32 = 0x28;

    /// This module's gate word and magic.
    const GATE: u32 = DATA + 0x34e0;
    const MAGIC: u32 = 0x5e24_001f;

    /// This module's private fixture range: DATA + 0xe8_0000 .. DATA + 0xec_0000.
    const F: u32 = DATA + 0xe8_0000;
    const CFG: u32 = F + 0x100;
    const SELF: u32 = F + 0x1000;
    const VT: u32 = F + 0x2000;
    const STATE_VT: u32 = F + 0x2100;
    const GM: u32 = F + 0x3000;
    const WORLD: u32 = F + 0x4000;
    const GAME: u32 = F + 0x4100;
    const RACE: u32 = F + 0x4200;
    const RIDERS: u32 = F + 0x8000;
    const METRIX: u32 = F + 0x1_0000;
    const IFACE_BASE: u32 = F + 0x2_0000;
    /// The real leaf used as every virtual method target (`reads a0` only).
    const LEAF_TARGET: u32 = 0x002c_c098;
    const JOURNAL_OFF: u32 = 0x200;
    const UNWOUND: u32 = 0xdead_0000;

    // Config words (CFG + offset).
    const CFG_UNWIND_AT: u32 = 0x000;
    const CFG_CALL_INDEX: u32 = 0x004;
    const CFG_BE: u32 = 0x008;
    const CFG_IFACE: u32 = 0x010;
    const CFG_CHAR_ID_BASE: u32 = 0x060;
    const CFG_ALT_BASE: u32 = 0x068;
    const CFG_CHAR_BASE: u32 = 0x070;
    const CFG_NAME_BASE: u32 = 0x078;
    const CFG_HUMAN_IDX: u32 = 0x080;
    const CFG_HUMAN_SEQ: u32 = 0x088;
    const CFG_RACE_FLAG_IDX: u32 = 0x0c8;
    const CFG_RACE_FLAG_SEQ: u32 = 0x0d0;
    const CFG_LEAF_IDX: u32 = 0x0e0;
    const CFG_LEAF_SEQ: u32 = 0x0e8;
    const CFG_ESTIMATE: u32 = 0x108;
    const CFG_ESTIMATE_SCORE: u32 = 0x110;
    const CFG_SORT_RET: u32 = 0x118;
    const CFG_OPPONENT_RET: u32 = 0x120;

    fn put8(c: &mut Cpu, a: u32, v: u8) {
        c.bus.write8(a, v);
    }

    fn put16(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
    }

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    fn full64(r: &mut Rng) -> u64 {
        ((r.next_u32() as u64) << 32) | r.next_u32() as u64
    }

    fn high_bits(r: &mut Rng, seed: u32) -> u64 {
        match seed % 4 {
            0 => 0,
            1 => 0xdead_beef_0000_0000,
            2 => 0xffff_ffff_0000_0000,
            _ => full64(r) & 0xffff_ffff_0000_0000,
        }
    }

    fn next_call(c: &mut Cpu) -> u32 {
        let n = c.bus.read32(CFG + CFG_CALL_INDEX);
        c.bus.write32(CFG + CFG_CALL_INDEX, n.wrapping_add(1));
        n
    }

    fn finish(c: &mut Cpu, n: u32, v0: u64) {
        c.g[V0][0] = v0;
        let unwind = c.bus.read32(CFG + CFG_UNWIND_AT);
        c.pc = if n == unwind {
            UNWOUND
        } else {
            c.g[RA][0] as u32
        };
    }

    fn journal(c: &mut Cpu, n: u32, vals: &[u64]) {
        assert!(n < 32, "journal overflow");
        let at = CFG + JOURNAL_OFF + 0x40 * n;
        for (i, v) in vals.iter().enumerate() {
            c.bus.write64(at + 8 * i as u32, *v);
        }
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    macro_rules! gated {
        ($name:ident, $shard:ident, $generated:ident, |$c:ident, $n:ident| $body:block) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c, prev_cell($name), ssx3_ee::$shard::$generated);
                }
                let $n = next_call(c);
                let $c = c;
                let v0: u64 = $body;
                finish($c, $n, v0);
            }
        };
    }

    gated!(fake_be_get, s01, f_0014dc80__generated, |c, _n| {
        c.bus.read64(CFG + CFG_BE)
    });

    gated!(fake_be_iface, s01, f_0014dd58__generated, |c, n| {
        journal(c, n, &[c.g[A0][0], c.g[A1][0]]);
        let kind = c.g[A1][0] as u32;
        assert!(kind < 10, "interface kind {kind}");
        c.bus.read64(CFG + CFG_IFACE + 8 * kind)
    });

    gated!(fake_human_rider, s01, f_00146e98__generated, |c, n| {
        journal(c, n, &[c.g[A0][0], c.g[A1][0]]);
        let idx = c.bus.read32(CFG + CFG_HUMAN_IDX);
        c.bus.write32(CFG + CFG_HUMAN_IDX, idx.wrapping_add(1));
        c.bus.read64(CFG + CFG_HUMAN_SEQ + 8 * (idx % 8))
    });

    gated!(fake_character, s01, f_00147398__generated, |c, n| {
        journal(c, n, &[c.g[A0][0], c.g[A1][0]]);
        c.bus
            .read64(CFG + CFG_CHAR_BASE)
            .wrapping_add(c.g[A1][0].rotate_left(17))
    });

    gated!(fake_alt_character, s01, f_00147410__generated, |c, n| {
        journal(c, n, &[c.g[A0][0], c.g[A1][0]]);
        c.bus.read64(CFG + CFG_NAME_BASE) ^ c.g[A1][0].rotate_left(13)
    });

    gated!(
        fake_character_by_slot,
        s01,
        f_00147488__generated,
        |c, n| {
            journal(c, n, &[c.g[A0][0], c.g[A1][0]]);
            c.bus
                .read64(CFG + CFG_CHAR_ID_BASE)
                .wrapping_add(c.g[A1][0].rotate_left(11))
        }
    );

    gated!(fake_alt_by_slot, s01, f_001474c8__generated, |c, n| {
        journal(c, n, &[c.g[A0][0], c.g[A1][0]]);
        c.bus.read64(CFG + CFG_ALT_BASE) ^ c.g[A1][0].rotate_left(7)
    });

    gated!(fake_rival_character, s01, f_00145750__generated, |c, n| {
        journal(c, n, &[c.g[A0][0]]);
        c.bus.read64(CFG + CFG_OPPONENT_RET)
    });

    gated!(fake_race_flag, s00, f_0012a250__generated, |c, n| {
        journal(c, n, &[c.g[A0][0]]);
        let idx = c.bus.read32(CFG + CFG_RACE_FLAG_IDX);
        c.bus.write32(CFG + CFG_RACE_FLAG_IDX, idx.wrapping_add(1));
        c.bus.read64(CFG + CFG_RACE_FLAG_SEQ + 8 * (idx % 2))
    });

    gated!(fake_estimate_tick, s00, f_00122d78__generated, |c, n| {
        journal(c, n, &[c.g[A0][0]]);
        c.bus.read64(CFG + CFG_ESTIMATE)
    });

    gated!(fake_estimate_score, s00, f_00122e50__generated, |c, n| {
        journal(c, n, &[c.g[A0][0]]);
        c.bus.read64(CFG + CFG_ESTIMATE_SCORE)
    });

    gated!(fake_sort_time, s06, f_00238bf8__generated, |c, n| {
        journal(c, n, &[c.g[A0][0], c.g[A1][0]]);
        c.bus.read64(CFG + CFG_SORT_RET)
    });

    gated!(fake_sort_score, s06, f_00238b70__generated, |c, n| {
        journal(c, n, &[c.g[A0][0], c.g[A1][0]]);
        c.bus.read64(CFG + CFG_SORT_RET)
    });

    gated!(fake_pick_opponents, s06, f_0023b0a8__generated, |c, n| {
        journal(c, n, &[c.g[A0][0]]);
        0
    });

    gated!(fake_memset, s15, f_00416210__generated, |c, n| {
        journal(c, n, &[c.g[A0][0], c.g[A1][0], c.g[A2][0]]);
        let dst = c.g[A0][0] as u32;
        let val = c.g[A1][0] as u8;
        let len = c.g[A2][0] as u32;
        assert!(len <= 0x100, "memset length {len}");
        for i in 0..len {
            c.bus.write8(dst.wrapping_add(i), val);
        }
        dst as u64
    });

    gated!(fake_leaf, s09, f_002cc098__generated, |c, n| {
        journal(c, n, &[c.g[A0][0]]);
        let idx = c.bus.read32(CFG + CFG_LEAF_IDX);
        c.bus.write32(CFG + CFG_LEAF_IDX, idx.wrapping_add(1));
        c.bus.read64(CFG + CFG_LEAF_SEQ + 8 * (idx % 4))
    });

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
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00146E98),
                fake_human_rider,
                prev_cell(fake_human_rider),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00147398),
                fake_character,
                prev_cell(fake_character),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00147410),
                fake_alt_character,
                prev_cell(fake_alt_character),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00147488),
                fake_character_by_slot,
                prev_cell(fake_character_by_slot),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_001474C8),
                fake_alt_by_slot,
                prev_cell(fake_alt_by_slot),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00145750),
                fake_rival_character,
                prev_cell(fake_rival_character),
            );
            hook(
                addr_of_mut!(ssx3_ee::s00::OVERRIDE_0012A250),
                fake_race_flag,
                prev_cell(fake_race_flag),
            );
            hook(
                addr_of_mut!(ssx3_ee::s00::OVERRIDE_00122D78),
                fake_estimate_tick,
                prev_cell(fake_estimate_tick),
            );
            hook(
                addr_of_mut!(ssx3_ee::s00::OVERRIDE_00122E50),
                fake_estimate_score,
                prev_cell(fake_estimate_score),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_00238BF8),
                fake_sort_time,
                prev_cell(fake_sort_time),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_00238B70),
                fake_sort_score,
                prev_cell(fake_sort_score),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_0023B0A8),
                fake_pick_opponents,
                prev_cell(fake_pick_opponents),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_00416210),
                fake_memset,
                prev_cell(fake_memset),
            );
            hook(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002CC098),
                fake_leaf,
                prev_cell(fake_leaf),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[GP][0] = GAME_GP as u64;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write32(CFG + CFG_CALL_INDEX, 0);
        c.bus.write32(CFG + CFG_UNWIND_AT, u32::MAX);
        c.bus.write32(CFG + CFG_HUMAN_IDX, 0);
        c.bus.write32(CFG + CFG_RACE_FLAG_IDX, 0);
        c.bus.write32(CFG + CFG_LEAF_IDX, 0);
        for i in 0..0x800 / 8 {
            c.bus.write64(CFG + JOURNAL_OFF + 8 * i, 0);
        }
        arm(c);
        r
    }

    fn world_chain(c: &mut Cpu) {
        put32(c, GAME_GP.wrapping_sub(0x848), WORLD);
        put32(c, WORLD + WORLD_GAME, GAME);
        put32(c, GAME + GAME_RACE, RACE);
    }

    /// Half the seeds, spread over the scenarios and the unwind runs: the fixture ends with the
    /// manager (and the handler, where it is typed) adopted, their blocks stale.
    fn typed_seed(seed: u32) -> bool {
        (seed + seed / 4) % 2 == 1
    }

    fn base_fixture(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let mut r = prepare(c, seed, entry);
        world_chain(c);
        put32(c, GAME_GP.wrapping_sub(0x480), GM);
        fill(c, &mut r, GM, 0xa0 / 4);
        fill(c, &mut r, SELF, 0x80 / 4);
        put32(c, SELF, VT);
        let delta = (r.next_u32() % 0x80) as i16 - 0x40;
        put16(c, VT + HANDLER_VT_RESET, delta as u16);
        put32(c, VT + HANDLER_VT_RESET + 4, LEAF_TARGET);
        fill(c, &mut r, STATE_VT, 0x80 / 4);
        put16(c, STATE_VT + RIDER_VT_ACTIVE, (-0x20i16) as u16);
        put32(c, STATE_VT + RIDER_VT_ACTIVE + 4, LEAF_TARGET);
        put16(c, STATE_VT + RIDER_VT_FINISHED, 0x10);
        put32(c, STATE_VT + RIDER_VT_FINISHED + 4, LEAF_TARGET);
        put64(
            c,
            CFG + CFG_BE,
            high_bits(&mut r, seed) | (IFACE_BASE + 0x300) as u64,
        );
        for kind in 0..10u32 {
            put64(
                c,
                CFG + CFG_IFACE + 8 * kind,
                high_bits(&mut r, seed + kind) | (IFACE_BASE + 0x100 * kind) as u64,
            );
        }
        put64(c, CFG + CFG_CHAR_ID_BASE, full64(&mut r));
        put64(c, CFG + CFG_ALT_BASE, full64(&mut r));
        put64(c, CFG + CFG_CHAR_BASE, full64(&mut r));
        put64(c, CFG + CFG_NAME_BASE, full64(&mut r));
        put64(c, CFG + CFG_ESTIMATE, full64(&mut r));
        put64(c, CFG + CFG_ESTIMATE_SCORE, full64(&mut r));
        put64(c, CFG + CFG_SORT_RET, full64(&mut r));
        put64(c, CFG + CFG_OPPONENT_RET, full64(&mut r));
        for i in 0..4u32 {
            let rider = RIDERS + 0x1000 * i;
            put32(c, RACE + RACE_RIDERS + 4 * i, rider);
            put32(c, rider + RIDER_STATE, STATE_VT);
            put32(c, rider + RIDER_FLAG_100, 0x1111_1111);
        }
        r
    }

    // --- GMHandler8_Reset (0x23ac88). ---------------------------------------------------------
    // Branches: profile word zero vs nonzero (plain and high-bit `0x8000_0000`); manager mode == 1
    // (PickOpponents called) vs 0, 2 and -1; both quick-race and profile interface kinds; the
    // reset vtable call through the real leaf with signed deltas; the whole-self forwarding to
    // PickOpponents; fake-call unwinds on the later seeds. Not reached: event delivery (events
    // are never due).

    fn gm8_fixture(c: &mut Cpu, seed: u32) {
        const N: u32 = 8;
        let s = seed % N;
        let mut r = base_fixture(c, seed, 0x0023_ac88);
        let profile = match s % 4 {
            0 => 0,
            1 => 1,
            2 => 0xffff_ffff,
            _ => 0x8000_0000,
        };
        put32(c, PROFILE_FLAG, profile);
        put32(c, PROFILE_COUNT, 0x100 + s * 7);
        let mode = match (s / 4) % 4 {
            0 => 0,
            1 => 1,
            2 => 2,
            _ => 0xffff_ffff,
        };
        put32(c, GM + GM_F84, mode);
        for i in 0..4 {
            put64(c, CFG + CFG_LEAF_SEQ + 8 * i, full64(&mut r));
        }
        if seed >= N {
            put32(c, CFG + CFG_UNWIND_AT, (seed - N) % 10);
        }
        c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
        c.g[A1][0] = full64(&mut r);
        c.g[A2][0] = full64(&mut r);
        c.g[A3][0] = full64(&mut r);
        if typed_seed(seed) {
            hold_live::<GameModeMan>(c, GM);
            hold_live::<MpRaceHandler>(c, SELF);
        }
    }

    #[test]
    fn gm_handler8_reset_boundary() {
        fakes::boundary(
            ssx3_ee::s06::f_0023ac88__generated,
            a_gm_handler8_reset,
            16,
            &gm8_fixture,
        );
    }

    // --- GMHandler5_Reset (0x23b6c0). ---------------------------------------------------------
    // Branches: quick-race byte == 2 vs 0 and -1 (signed `lb`), both table-fill arms, the reset
    // vtable call through the real leaf, whole 64-bit returned rider indices forwarded to the
    // character helpers, and fake-call unwinds on the later seeds. Not reached: event delivery.

    fn gm5_reset_fixture(c: &mut Cpu, seed: u32) {
        const N: u32 = 8;
        let s = seed % N;
        let mut r = base_fixture(c, seed, 0x0023_b6c0);
        let flag = match s % 4 {
            0 => 2,
            1 => 2,
            2 => 0,
            _ => 0xff,
        };
        put8(c, QUICK_RACE, flag);
        for i in 0..8u32 {
            let n = (i + s) % 4;
            put64(
                c,
                CFG + CFG_HUMAN_SEQ + 8 * i,
                high_bits(&mut r, seed + i) | n as u64,
            );
        }
        for i in 0..4 {
            put64(c, CFG + CFG_LEAF_SEQ + 8 * i, full64(&mut r));
        }
        if seed >= N {
            put32(c, CFG + CFG_UNWIND_AT, (seed - N) % 12);
        }
        c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
        c.g[A1][0] = full64(&mut r);
        c.g[A2][0] = full64(&mut r);
        c.g[A3][0] = full64(&mut r);
        if typed_seed(seed) {
            hold_live::<GameModeMan>(c, GM);
        }
    }

    #[test]
    fn gm_handler5_reset_boundary() {
        fakes::boundary(
            ssx3_ee::s06::f_0023b6c0__generated,
            a_gm_handler5_reset,
            16,
            &gm5_reset_fixture,
        );
    }

    // --- GMHandler5_OnRiderFinished (0x23b8c8). -----------------------------------------------
    // Scenarios 0..17 cover: first race check zero vs nonzero (plain, high-word-only and with
    // the rider state's `isFinished` zero/nonzero/high-word-only); DNF vs finish-tick store;
    // second race check zero vs nonzero (plain/high-word-only); `isActive` zero vs nonzero
    // (plain/high-word-only); quick-race == 2 vs other; table ordering `t0 < t1` true vs false
    // and whole-64-bit `idx == winner` match/mismatch (including high-word-only idx); loop
    // bound -2/-1 (skip), 0 (one pass), 1 (two) and 2 (three); per-rider PS2 finish-time
    // comparisons (positive, zero, -0, denormals, negative) with the estimate call on the
    // unfinished entries; slot-taken and DNF tail clear vs the `flag_100 = 1` round advance;
    // fake-call unwinds on the later seeds. Not reached: event delivery.

    fn gm5_finish_fixture(c: &mut Cpu, seed: u32) {
        const N: u32 = 18;
        let s = seed % N;
        let two_players = matches!(s, 7..=11 | 16 | 17);
        let mut r = base_fixture(c, seed, 0x0023_b8c8);
        let mut ai0: u64 = 1;
        let mut fin: u64 = 0;
        let mut ai1: u64 = 1;
        let mut act: u64 = 1;
        let idx_low: u32;
        let mut dnf: u32 = 0;
        let mut ai_n: u32 = 0;
        let mut timer_mode: u32 = 0;
        let mut slot_taken = false;
        let mut table0: u32 = 0x200;
        let mut table1: u32 = 0x100;
        let mut tick0 = 0x1000u32;
        let mut tick1 = 0x1100u32;
        match s {
            0 => {
                ai0 = 0;
                ai1 = 0;
                dnf = 1;
                idx_low = 0;
            }
            1 => {
                ai0 = 0;
                ai1 = 0x1_0000_0000;
                act = 0;
                idx_low = 1;
            }
            2 => {
                ai0 = 0;
                idx_low = 0;
                ai_n = 0xffff_fffe;
                slot_taken = false;
            }
            3 => {
                ai0 = 0;
                idx_low = 1;
                ai_n = 0xffff_ffff;
                slot_taken = true;
            }
            4 => {
                ai0 = 1;
                fin = 1;
                act = 0x1_0000_0000;
                idx_low = 2;
                ai_n = 2;
                timer_mode = 1;
                slot_taken = false;
            }
            5 => {
                ai0 = 0x1_0000_0000;
                fin = 0;
                idx_low = 0;
                ai_n = 0;
                timer_mode = 0;
                slot_taken = false;
            }
            6 => {
                ai0 = 0;
                dnf = 1;
                idx_low = 3;
                ai_n = 1;
                timer_mode = 2;
                slot_taken = false;
            }
            7 => {
                fin = 0;
                idx_low = 0;
                tick0 = 0x200;
                table1 = 0x300;
            }
            8 => {
                fin = 1;
                idx_low = 1;
                table0 = 0x200;
                table1 = 0x100;
            }
            9 => {
                ai0 = 0;
                idx_low = 2;
                table0 = 0x100;
                table1 = 0x200;
            }
            10 => {
                ai0 = 0;
                idx_low = 2;
                table0 = 0x200;
                table1 = 0x100;
            }
            11 => {
                ai0 = 0;
                dnf = 1;
                idx_low = 3;
                table0 = 0x100;
                table1 = 0x200;
            }
            12 => {
                ai0 = 0;
                idx_low = 3;
                ai_n = 2;
                timer_mode = 3;
                slot_taken = false;
            }
            13 => {
                ai0 = 1;
                fin = 0x1_0000_0000;
                idx_low = 1;
                ai_n = 0xffff_fffe;
                slot_taken = true;
            }
            14 => {
                ai0 = 1;
                fin = 0;
                dnf = 1;
                idx_low = 0;
                ai_n = 0;
                timer_mode = 0;
                slot_taken = false;
            }
            15 => {
                ai0 = 1;
                fin = 0;
                idx_low = 1;
                ai_n = 1;
                timer_mode = 1;
                slot_taken = false;
            }
            16 => {
                ai0 = 1;
                fin = 0;
                idx_low = 1;
                tick1 = 0x200;
                table0 = 0x300;
            }
            _ => {
                ai0 = 0;
                idx_low = 0;
                tick0 = 0x200;
                table1 = 0x300;
            }
        }
        // Two players: the loser's marker is cleared.
        put8(c, QUICK_RACE, if two_players { 2 } else { 0 });
        put32(c, GM + GM_COUNT, ai_n);
        put32(c, GM + GM_F9C, 0x7777_7777);
        put32(c, GM + GM_ROUND, 0x1234_0000 + s);
        put32(c, GM + GM_F74, 0x5678_0000 + s);
        put32(c, GM + GM_F84, 0x9abc_0000 + s);
        let timers = match timer_mode {
            0 => [0x3f80_0000u32, 0x0000_0000, 0x8000_0000, 0x0000_0001],
            1 => [0xbf80_0000, 0x8080_0000, 0xc000_0000, 0xff7f_ffff],
            2 => [0xbf80_0000, 0x3f80_0000, 0xbf80_0000, 0x4080_0000],
            _ => [0xbf80_0000, 0x8000_0001, 0x8000_0000, 0x007f_ffff],
        };
        for i in 0..4u32 {
            let rider = RIDERS + 0x1000 * i;
            let tick = match i {
                0 => tick0,
                1 => tick1,
                _ => 0x1200 + 0x100 * i,
            };
            put32(c, rider + RIDER_FINISH_TICK, tick);
            put32(
                c,
                rider + RIDER_DID_NOT_FINISH,
                if i == idx_low { dnf } else { 0 },
            );
            put32(c, rider + RIDER_FINISH_TIME, timers[i as usize]);
            put32(c, rider + RIDER_FLAG_100, 0x1111_0000 + i);
            hold_live::<Rider>(c, rider);
        }
        for i in 0..10u32 {
            put32(c, STANDINGS + 4 * i, 0x7777_0000 + i);
            put32(c, OUT_FLAGS + 4 * i, 0x8888_0000 + i);
            put32(
                c,
                SORTED + 4 * i,
                if slot_taken { 0x1010_0000 + i } else { 0 },
            );
        }
        put32(c, STANDINGS, table0);
        put32(c, STANDINGS + 4, table1);
        put64(c, CFG + CFG_RACE_FLAG_SEQ, ai0);
        put64(c, CFG + CFG_RACE_FLAG_SEQ + 8, ai1);
        let mut seq = [0x5555u64; 4];
        let mut k = 0usize;
        if ai0 != 0 {
            seq[k] = fin;
            k += 1;
        }
        if ai1 != 0 {
            seq[k] = act;
        }
        for i in 0..4 {
            put64(c, CFG + CFG_LEAF_SEQ + 8 * i as u32, seq[i]);
        }
        let n = if slot_taken { 1u64 } else { 0u64 };
        for i in 0..8u32 {
            put64(
                c,
                CFG + CFG_HUMAN_SEQ + 8 * i,
                high_bits(&mut r, seed + i) | n,
            );
        }
        if seed >= N {
            put32(c, CFG + CFG_UNWIND_AT, (seed - N) % 12);
        }
        let hb = if s == 7 || s == 8 {
            0
        } else if s == 16 || s == 17 {
            0xdead_beef_0000_0000
        } else {
            high_bits(&mut r, seed)
        };
        c.g[A0][0] = full64(&mut r);
        c.g[A1][0] = hb | idx_low as u64;
        c.g[A2][0] = full64(&mut r);
        c.g[A3][0] = full64(&mut r);
        if typed_seed(seed) {
            hold_live::<GameModeMan>(c, GM);
        }
    }

    #[test]
    fn gm_handler5_on_rider_finished_boundary() {
        fakes::boundary(
            ssx3_ee::s06::f_0023b8c8__generated,
            a_gm_handler5_on_rider_finished,
            36,
            &gm5_finish_fixture,
        );
    }

    /// A rider who is out has 6000 s at every rate; one who finishes keeps the finish tick, also
    /// where it is the same number.
    #[test]
    fn gm_handler5_out_time_follows_the_rate() {
        // The first check says that the race is not finished; the rider is number 2.
        const SEED: u32 = 9;
        for hz in [60u32, 120, 240] {
            for (out, time) in [(1, 6000 * hz), (0, 360_000)] {
                let mut c = crate::difftest::fresh();
                gm5_finish_fixture(&mut c, SEED);
                put32(&mut c, CFG + CFG_UNWIND_AT, u32::MAX);
                ssx3_game_base::tick::set_for_test(&mut c, hz);
                with_rider(&mut c, RIDERS + 0x2000, |r| {
                    r.did_not_finish = out;
                    r.finish_tick = 360_000;
                });
                gm_handler5_on_rider_finished(&mut c, 2).unwrap();
                let got = (c.bus.read32(STANDINGS + 8), c.bus.read32(OUT_FLAGS + 8));
                assert_eq!(got, (time, out as u32), "{hz} Hz");
            }
        }
    }

    // --- GMHandler6_OnRiderFinished (0x23bdb8). -----------------------------------------------
    // Scenarios 0..17 cover: DNF vs copied stats word; the aligned `ld/sd` vs unaligned
    // `ldl/ldr` copy paths (selected by the metrix address's 8-byte alignment); second race
    // check zero vs nonzero (plain and high-word-only); quick-race == 2 vs other; table order
    // `t1 < t0` true/false and whole-64-bit `idx == winner` match/mismatch (including high-word
    // idx); loop bound -2/-1 (skip), 0 (one pass), 1 (two) and 2 (three); per-rider PS2
    // finish-time comparisons with estimate-score calls on unfinished entries; slot-taken and
    // DNF tail clear vs the `flag_100 = 1` round advance; fake-call unwinds on later seeds. Not
    // reached: event delivery.

    fn gm6_finish_fixture(c: &mut Cpu, seed: u32) {
        const N: u32 = 18;
        let s = seed % N;
        let two_players = matches!(s, 8..=12 | 17);
        let mut r = base_fixture(c, seed, 0x0023_bdb8);
        let dnf: u32;
        let idx_low: u32;
        let mut align = true;
        let mut ai1: u64 = 1;
        let mut ai_n: u32 = 0;
        let mut timer_mode: u32 = 0;
        let mut slot_taken = false;
        let mut table0: u32 = 0x300;
        let mut table1: u32 = 0x100;
        let mut stats_override: Option<(u32, u32)> = None;
        match s {
            0 => {
                dnf = 1;
                idx_low = 0;
                ai1 = 0;
            }
            1 => {
                dnf = 0;
                align = true;
                idx_low = 1;
                ai1 = 0;
            }
            2 => {
                dnf = 0;
                align = false;
                idx_low = 2;
                ai_n = 0xffff_fffe;
                slot_taken = false;
            }
            3 => {
                dnf = 1;
                idx_low = 1;
                ai_n = 0xffff_ffff;
                slot_taken = false;
            }
            4 => {
                dnf = 0;
                align = true;
                idx_low = 0;
                ai_n = 0;
                timer_mode = 0;
                slot_taken = true;
            }
            5 => {
                dnf = 0;
                align = false;
                idx_low = 3;
                ai_n = 2;
                timer_mode = 1;
                slot_taken = false;
            }
            6 => {
                dnf = 0;
                align = true;
                idx_low = 0;
                ai_n = 1;
                timer_mode = 2;
                slot_taken = false;
            }
            7 => {
                dnf = 0;
                align = false;
                idx_low = 2;
                ai_n = 2;
                timer_mode = 3;
                slot_taken = false;
            }
            8 => {
                dnf = 0;
                align = true;
                idx_low = 0;
                table1 = 0x100;
                stats_override = Some((0, 0x200));
            }
            9 => {
                dnf = 1;
                idx_low = 1;
                table0 = 0;
            }
            10 => {
                dnf = 0;
                align = false;
                idx_low = 2;
                table0 = 0x300;
                table1 = 0x100;
            }
            11 => {
                dnf = 0;
                align = true;
                idx_low = 2;
                table0 = 0x100;
                table1 = 0x300;
            }
            12 => {
                dnf = 0;
                align = false;
                idx_low = 1;
                table0 = 0x100;
                stats_override = Some((1, 0x200));
            }
            13 => {
                dnf = 0;
                align = false;
                idx_low = 0;
                ai_n = 0xffff_ffff;
                slot_taken = true;
            }
            14 => {
                dnf = 1;
                idx_low = 0;
                ai_n = 0;
                timer_mode = 0;
                slot_taken = false;
            }
            15 => {
                dnf = 0;
                align = true;
                idx_low = 3;
                ai_n = 1;
                timer_mode = 1;
                slot_taken = false;
            }
            16 => {
                dnf = 0;
                align = true;
                idx_low = 2;
                ai1 = 0x1_0000_0000;
                ai_n = 0xffff_fffe;
                slot_taken = false;
            }
            _ => {
                dnf = 0;
                align = true;
                idx_low = 0;
                table1 = 0x100;
                stats_override = Some((0, 0x200));
            }
        }
        // Two players: the loser's marker is cleared.
        put8(c, QUICK_RACE, if two_players { 2 } else { 0 });
        put32(c, GM + GM_COUNT, ai_n);
        put32(c, GM + GM_F9C, 0x7777_7777);
        put32(c, GM + GM_ROUND, 0x1234_0000 + s);
        put32(c, GM + GM_F74, 0x5678_0000 + s);
        put32(c, GM + GM_F84, 0x9abc_0000 + s);
        let timers = match timer_mode {
            0 => [0x3f80_0000u32, 0x0000_0000, 0x8000_0000, 0x0000_0001],
            1 => [0xbf80_0000, 0x8080_0000, 0xc000_0000, 0xff7f_ffff],
            2 => [0xbf80_0000, 0x3f80_0000, 0xbf80_0000, 0x4080_0000],
            _ => [0xbf80_0000, 0x8000_0001, 0x8000_0000, 0x007f_ffff],
        };
        for i in 0..4u32 {
            let rider = RIDERS + 0x1000 * i;
            let metrix = METRIX + 0x400 * i + if align { 4 } else { 0 };
            for k in 0..0x1ac / 4 {
                put32(c, metrix + 4 * k, 0x6000_0000 + 0x100 * i + k + seed % 0x20);
            }
            let mut stats = 0x2100 + 0x100 * i + seed % 0x80;
            if let Some((ri, v)) = stats_override {
                if ri == i {
                    stats = v;
                }
            }
            put32(c, metrix + 0xfc + 0x9c, stats);
            put32(c, rider + RIDER_METRIX, metrix);
            put32(
                c,
                rider + RIDER_FINISH_TICK,
                0x3000 + 0x100 * i + seed % 0x40,
            );
            put32(
                c,
                rider + RIDER_DID_NOT_FINISH,
                if i == idx_low { dnf } else { 0 },
            );
            put32(c, rider + RIDER_FINISH_TIME, timers[i as usize]);
            put32(c, rider + RIDER_FLAG_100, 0x1111_0000 + i);
            hold_live::<Rider>(c, rider);
            hold_live::<RiderMetrix>(c, metrix);
        }
        for i in 0..10u32 {
            put32(c, STANDINGS + 4 * i, 0x7777_0000 + i);
            put32(c, OUT_FLAGS + 4 * i, 0x8888_0000 + i);
            put32(
                c,
                SORTED + 4 * i,
                if slot_taken { 0x1010_0000 + i } else { 0 },
            );
        }
        put32(c, STANDINGS, table0);
        put32(c, STANDINGS + 4, table1);
        put64(c, CFG + CFG_RACE_FLAG_SEQ, ai1);
        put64(c, CFG + CFG_RACE_FLAG_SEQ + 8, ai1);
        for i in 0..4 {
            put64(c, CFG + CFG_LEAF_SEQ + 8 * i, full64(&mut r));
        }
        let n = if slot_taken { 1u64 } else { 0u64 };
        for i in 0..8u32 {
            put64(
                c,
                CFG + CFG_HUMAN_SEQ + 8 * i,
                high_bits(&mut r, seed + i) | n,
            );
        }
        if seed >= N {
            put32(c, CFG + CFG_UNWIND_AT, (seed - N) % 12);
        }
        let hb = if s == 8 || s == 9 || s == 12 {
            0
        } else if s == 17 {
            0xdead_beef_0000_0000
        } else {
            high_bits(&mut r, seed)
        };
        c.g[A0][0] = full64(&mut r);
        c.g[A1][0] = hb | idx_low as u64;
        c.g[A2][0] = full64(&mut r);
        c.g[A3][0] = full64(&mut r);
        if typed_seed(seed) {
            hold_live::<GameModeMan>(c, GM);
        }
    }

    #[test]
    fn gm_handler6_on_rider_finished_boundary() {
        fakes::boundary(
            ssx3_ee::s06::f_0023bdb8__generated,
            a_gm_handler6_on_rider_finished,
            36,
            &gm6_finish_fixture,
        );
    }
}
