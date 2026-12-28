//! `gamemode_7` (main loop and game modes), native (`docs/plans/single-loop.md`, cluster n24,
//! list `list-n24-main-gamemode-7`): the point-handler finish callback, the debug-handler reset,
//! the handler-0 opponent pick, the race-handler finish callback, the handler-8 opponent pick
//! and the handler-1 `v07` tail return.
//!
//! The game-mode manager (`gp-0x480`) and the race handler are typed objects
//! (`ssx3_game_base::gamemode`, `docs/plans/typed-state.md`), read and changed through their
//! address-keyed helpers; a finish-time slot outside the race handler's three heats (a heat or
//! rider index the game never reaches) is the old raw access (`gamemode_4::raw_word`). The world
//! -> game -> race chain (`gp-0x848`), the standings/out/medal tables
//! (`0x536640`/`0x5366a8`/`0x536730`), the handlers' vtables and the rider/metrix chain stay in
//! guest RAM at their original layouts and are reached through the named offsets below. Calls into code that is still register-level go through `call_full` by
//! address with whole 64-bit argument lanes (same-unit calls included, so the call logs match
//! the generated bodies'). V-table methods use the slot's signed halfword `this` adjustment
//! (`call_virtual`).
//!
//! The three opponent-shuffle functions pass a guest stack array to `GameRand_Shuffle`
//! (0x23c770), whose installed native owner (`gamemode_3::game_rand_shuffle`) shuffles it in
//! place; the functions then read the shuffled array back. The array lives in a scratch frame
//! of the old frame's size (`with_stack`) and is the only guest-stack data these bodies use.
//! `gm_handler7_on_rider_finished` reads the results time word once before any call, as the old
//! body copies the 0xac-byte results block to its stack first; it never reads the rest of the
//! copied block.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, the stale
//! argument registers and scratch values the old bodies leave for callees that ignore them, the
//! old `LO`/`HI` leftovers of `mult`, and the incidental `v0` of void paths (the adapters leave
//! the last callee result untouched). Kernel services: none. No function is held out of
//! `TYPED`.

use crate::abi::{arg64, ret};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::events::{deliver_event_here, event_due};
use crate::gamemode_4::{raw_word, set_raw_word};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::gamemode::{
    read_game_mode_man, read_race_handler, with_game_mode_man, with_race_handler,
};
use ssx3_game_base::race::{Ai, GameModule, read_metrix, read_rider, with_rider};
use ssx3_game_base::vbase::vbase;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

/// `cBE_getBE()` (0x14dc80).
const BE_GET: u32 = 0x0014_dc80;
/// `cBE_getInterface(be, kind)` (0x14dd58).
const BE_IFACE: u32 = 0x0014_dd58;
/// `BENewRaceInt_GetSpecialEventField4(race, mode, field)` (0x1455d0).
const RACE_SPECIAL_FIELD: u32 = 0x0014_55d0;
/// `BENewPlayerInt_GetHumanRider(player, index)` (0x146e98).
const PLAYER_HUMAN_RIDER: u32 = 0x0014_6e98;
/// `BENewPlayerInt_GetCharacter(player, rider)` (0x147398).
const PLAYER_CHARACTER: u32 = 0x0014_7398;
/// `BENewPlayerInt_GetAltCharacter(player, rider)` (0x147410).
const PLAYER_ALT_CHARACTER: u32 = 0x0014_7410;
/// `BENewRaceInt_GetPeakRivalCharacter(race)` (0x145750).
const RACE_RIVAL: u32 = 0x0014_5750;
/// `BENewPlayerInt_RaiseDifficulty(player, enable)` (0x147d20).
const PLAYER_RAISE_DIFFICULTY: u32 = 0x0014_7d20;
/// `BENewPlayerInt_LowerDifficulty(player, enable)` (0x147e18).
const PLAYER_LOWER_DIFFICULTY: u32 = 0x0014_7e18;
/// `GameRand_Shuffle(arr, n)` (0x23c770).
const GAME_RAND_SHUFFLE: u32 = 0x0023_c770;
/// `AI_AllPlayersFinished(race)` (0x12a250).
const RACE_ACTIVE: u32 = 0x0012_a250;
/// `Rider_EstimateFinishTime(rider)` (0x122d78).
const RIDER_ESTIMATE: u32 = 0x0012_2d78;
/// `GameModeMan_SortByTime(manager, n)` (0x238bf8).
const SORT_BY_TIME: u32 = 0x0023_8bf8;

// --- Guest data, globals and layouts. ----------------------------------------------------------

/// `gp - 0x848`: the world singleton pointer.
const GP_WORLD: i32 = -0x848;
/// `gp - 0x480`: the `cGameModeMan*` singleton pointer.
const GP_GAME_MODE_MAN: i32 = -0x480;
/// `gp - 0x5154` / `gp - 0x5150`: the two boost-bar constants copied to the player's rider.
const GP_BOOST_FULL: i32 = -0x5154;
const GP_BOOST_HALF: i32 = -0x5150;
/// `D_00535C11`: the quick/net game-path byte.
const QUICK_RACE: u32 = 0x0053_5c11;
/// `D_00535C04`: the new-race AI rider count.
const AI_COUNT: u32 = 0x0053_5c04;
/// The standings scratch `D_00536640`, the out flags `D_005366A8` and the medals `D_00536730`.
const STANDINGS: u32 = 0x0053_6640;
const OUT_FLAGS: u32 = 0x0053_66a8;
const MEDALS: u32 = 0x0053_6730;

/// The world -> game -> race chain offsets.
const WORLD_GAME: u32 = 0x84;
#[cfg(test)]
const GAME_RACE: u32 = 0x0c;
/// Race fields: rider pointers, player pointers and (in the finish handler) the human rider's
/// medal-table offset stored on the old stack at `sp+0`.
#[cfg(test)]
const RACE_RIDERS: u32 = 0x28;
#[cfg(test)]
const RACE_PLAYER0: u32 = 0x40;
/// A player object's rider pointer (the ground-motion part's virtual-base pointer, read through
/// `vbase`).
const PLAYER_RIDER: u32 = 0x18;
/// The rider's embedded v-table object.
const RIDER_OBJECT: u32 = 0x6c0;
/// The finish-time table inside the race handler (`uiTime`, `self + 0x58`): three heats, row
/// stride `0x28`.
const HANDLER_TABLE: u32 = 0x58;
const HANDLER_ROW: u32 = 0x28;
const HANDLER_ROWS: u32 = 3;

/// `cGameModeMan` field offsets the fixtures write.
#[cfg(test)]
const GM_MODE: u32 = 0x00;
#[cfg(test)]
const GM_TYPE: u32 = 0x08;
#[cfg(test)]
const GM_COUNT: u32 = 0x10;
#[cfg(test)]
const GM_CHARS: u32 = 0x18;
#[cfg(test)]
const GM_CHEAT: u32 = 0x40;
#[cfg(test)]
const GM_ROUND: u32 = 0x70;
#[cfg(test)]
const GM_F74: u32 = 0x74;
#[cfg(test)]
const GM_F7C: u32 = 0x7c;
#[cfg(test)]
const GM_F84: u32 = 0x84;
#[cfg(test)]
const GM_F9C: u32 = 0x9c;

/// Handler v-table slots: `cleanRiderRanksPoints` (+0x20), and the rider's two finish queries
/// (+0x48 and +0x40).
const VT_CLEAN_RANKS: u32 = 0x20;
const RIDER_VT_FINISH_9: u32 = 0x48;
const RIDER_VT_FINISH_8: u32 = 0x40;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn gp_at(c: &Cpu, off: i32) -> u32 {
    (c.g[GP][0] as u32).wrapping_add(off as u32)
}

/// The game-mode manager pointer (`lw gp-0x480`).
#[inline]
fn gm_ptr(c: &mut Cpu) -> u32 {
    rd32(c, gp_at(c, GP_GAME_MODE_MAN))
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

/// Run `f` in a scratch frame of `bytes` bytes below `sp`; `sp` is restored when `f` completes
/// normally and left lowered when it unwinds (the old prologue/epilogue).
fn with_stack<T>(c: &mut Cpu, bytes: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let old = c.g[SP][0];
    let base = (old as u32).wrapping_sub(bytes);
    c.g[SP][0] = sx(base);
    let r = f(c, base);
    if r.is_ok() {
        c.g[SP][0] = old;
    }
    r
}

/// The heat and rider of the finish-time word at byte `rel` of a race handler's time table, when
/// the word is inside it.
fn time_slot(rel: u32) -> Option<(usize, usize)> {
    (rel.is_multiple_of(4) && rel < HANDLER_ROWS * HANDLER_ROW).then_some((
        (rel / HANDLER_ROW) as usize,
        (rel % HANDLER_ROW / 4) as usize,
    ))
}

/// The finish-time word at byte `rel` of the time table of the race handler at `this`. A word
/// outside the three heats is the old raw access.
fn time_word(c: &mut Cpu, this: u32, rel: u32) -> u32 {
    match time_slot(rel) {
        Some((heat, rider)) => read_race_handler(c, this, |h| h.time[heat][rider]),
        None => raw_word(c, this.wrapping_add(HANDLER_TABLE).wrapping_add(rel)) as u32,
    }
}

/// Store the low word of `v` in the finish-time word at byte `rel` of the race handler at
/// `this` ([`time_word`]'s fallback for a word outside the table).
fn set_time_word(c: &mut Cpu, this: u32, rel: u32, v: u64) {
    match time_slot(rel) {
        Some((heat, rider)) => with_race_handler(c, this, |h| h.time[heat][rider] = v as u32),
        None => set_raw_word(c, this.wrapping_add(HANDLER_TABLE).wrapping_add(rel), v),
    }
}

/// `number_ai + 1` of the manager at `gm`, as the sign-extended register the old `lw; addiu`
/// gave.
fn rider_rows(c: &mut Cpu, gm: u32) -> i64 {
    let n = read_game_mode_man(c, gm, |m| m.number_ai) as u32;
    sx(n.wrapping_add(1)) as i64
}

// --- GMHandler7_OnRiderFinished (0x0023c2d8). --------------------------------------------------

/// `Ai.riders[idx_off / 4]` (`idx_off` is the `idx << 2` the old body added to the table's
/// address); an index past the table is a state the game never reaches.
fn race_rider(c: &mut Cpu, race: u32, idx_off: u32) -> u32 {
    let index = (idx_off >> 2) as usize;
    match c.read_object::<Ai, _>(race, |a| a.riders.get(index).copied()) {
        Some(v) => v,
        None => {
            let pc = c.pc;
            c.fatal(pc, "game mode handler: AI rider index past its table");
            0
        }
    }
}

/// `void GMHandler7_OnRiderFinished(game, idx)` (0x23c2d8, `cGMPointHandler::raceFinish`):
/// rider `idx` finished. The old body copies the rider's 0xac-byte results block
/// (`metrix + 0xfc`) to its stack first, but only its points word at `+0x9c` is read
/// (snapshotted here before the calls). A DNF clears the standing, sets the manager's
/// `next_heat` and clears the rider's celebrate flag, and sets the out flag; otherwise points
/// below the manager's `point_target` store the points and clear the flag, and points at or above
/// it take the two special-event fields times 100 as the tier limits, end the event and store
/// rank 0, 1 or 2 in `D_00536730[idx]`. All paths set the manager's `are_results_locked`.
pub fn gm_handler7_on_rider_finished(c: &mut Cpu, idx_full: u64) -> R<()> {
    let idx_off = (idx_full as u32).wrapping_shl(2);
    let world = rd32(c, gp_at(c, GP_WORLD));
    let game = rd32(c, world.wrapping_add(WORLD_GAME));
    let race = c.read_object::<GameModule, _>(game, |g| g.ai);
    let rider = race_rider(c, race, idx_off);
    let metrix = read_rider(c, rider, |r| r.metrix);
    let st_time = read_metrix(c, metrix, |m| m.totals.total_points) as u32;

    let be = call_full(c, BE_GET, [0; 8])?;
    let race_iface = call_full(c, BE_IFACE, [be, 0, 0, 0, 0, 0, 0, 0])?;
    let world = rd32(c, gp_at(c, GP_WORLD));
    let game = rd32(c, world.wrapping_add(WORLD_GAME));
    let race = c.read_object::<GameModule, _>(game, |g| g.ai);
    let rider = race_rider(c, race, idx_off);
    let dnf = read_rider(c, rider, |r| r.did_not_finish);
    if dnf != 0 {
        let gm = gm_ptr(c);
        c.sw(STANDINGS.wrapping_add(idx_off), 0);
        with_game_mode_man(c, gm, |m| m.next_heat = 1);
        let world = rd32(c, gp_at(c, GP_WORLD));
        let game = rd32(c, world.wrapping_add(WORLD_GAME));
        let race = c.read_object::<GameModule, _>(game, |g| g.ai);
        let rider = race_rider(c, race, idx_off);
        with_rider(c, rider, |r| r.should_celebrate_at_finish = 0);
        c.sw(OUT_FLAGS.wrapping_add(idx_off), 1);
    } else {
        let gm = gm_ptr(c);
        let target = read_game_mode_man(c, gm, |m| m.point_target);
        if (sx(st_time) as i64) < (sx(target) as i64) {
            with_rider(c, rider, |r| r.should_celebrate_at_finish = 0);
            c.sw(STANDINGS.wrapping_add(idx_off), sx(st_time) as u64);
            with_game_mode_man(c, gm, |m| m.next_heat = 1);
            c.sw(OUT_FLAGS.wrapping_add(idx_off), 0);
        } else {
            let gm = gm_ptr(c);
            let ty = read_game_mode_man(c, gm, |m| m.current_game_event) as u32;
            let g2 = call_full(
                c,
                RACE_SPECIAL_FIELD,
                [race_iface, sx(ty), 2, 0, 0, 0, 0, 0],
            )?;
            let tier2 = sx((g2 as u32).wrapping_mul(100));
            let gm = gm_ptr(c);
            let ty = read_game_mode_man(c, gm, |m| m.current_game_event) as u32;
            let g1 = call_full(
                c,
                RACE_SPECIAL_FIELD,
                [race_iface, sx(ty), 1, 0, 0, 0, 0, 0],
            )?;
            let tier1 = sx((g1 as u32).wrapping_mul(100));
            let world = rd32(c, gp_at(c, GP_WORLD));
            let game = rd32(c, world.wrapping_add(WORLD_GAME));
            let race = c.read_object::<GameModule, _>(game, |g| g.ai);
            let rider = race_rider(c, race, idx_off);
            with_rider(c, rider, |r| r.should_celebrate_at_finish = 1);
            c.sw(STANDINGS.wrapping_add(idx_off), sx(st_time) as u64);
            let gm = gm_ptr(c);
            with_game_mode_man(c, gm, |m| m.is_event_done = 1);
            let rank = if (sx(st_time) as i64) < (sx(tier2 as u32) as i64) {
                if (sx(st_time) as i64) < (sx(tier1 as u32) as i64) {
                    2u32
                } else {
                    1
                }
            } else {
                0
            };
            c.sw(MEDALS.wrapping_add(idx_off), rank as u64);
        }
    }
    let gm = gm_ptr(c);
    with_game_mode_man(c, gm, |m| m.are_results_locked = 1);
    Ok(())
}

// --- GMHandlerUnused_Reset (0x0023c618). ------------------------------------------------------

/// `void GMHandlerUnused_Reset(self)` (0x23c618, `cGMDebugHandler::init`): the debug handler's
/// init. Sets one heat, the
/// AI count from the new race, fills a local 0..9 array, shuffles it with `GameRand_Shuffle`,
/// seats the human's character in the human seat and the shuffled characters elsewhere (skipping
/// a duplicate of the human's character by advancing twice), invokes the handler's virtual
/// `cleanRiderRanksPoints` (`vt + 0x20`) and clears the manager's round/deadline/restore fields.
pub fn gm_handler_unused_reset(c: &mut Cpu, self_full: u64) -> R<()> {
    let this = self_full as u32;
    with_stack(c, 0x70, |c, base| {
        let be = call_full(c, BE_GET, [0; 8])?;
        let _race = call_full(c, BE_IFACE, [be, 0, 0, 0, 0, 0, 0, 0])?;
        let be = call_full(c, BE_GET, [0; 8])?;
        let player = call_full(c, BE_IFACE, [be, 1, 0, 0, 0, 0, 0, 0])?;
        let gm = gm_ptr(c);
        let ai = rd32(c, AI_COUNT) as i32;
        with_game_mode_man(c, gm, |m| {
            m.is_last_heat = 1;
            m.heat_num = 1;
            m.sim_ai = 0;
            m.number_ai = ai;
        });
        let human = call_full(c, PLAYER_HUMAN_RIDER, [player, 0, 0, 0, 0, 0, 0, 0])?;
        let ch = call_full(c, PLAYER_CHARACTER, [player, human, 0, 0, 0, 0, 0, 0])?;

        let mut id: u64 = 9;
        let mut ptr = base.wrapping_add(0x24);
        loop {
            c.sw(ptr, id);
            id = sx((id as u32).wrapping_sub(1));
            let more = (id as i64) >= 0;
            ptr = ptr.wrapping_sub(4);
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, 0x0023_c6a0);
            }
        }
        call_full(c, GAME_RAND_SHUFFLE, [base as u64, 10, 0, 0, 0, 0, 0, 0])?;

        let gm = gm_ptr(c);
        let mut src = base;
        let mut j: u64 = 0;
        loop {
            let id = if j == human {
                ch
            } else {
                let mut char_id = c.lw(src);
                if char_id == ch {
                    src = src.wrapping_add(4);
                    char_id = c.lw(src);
                }
                src = src.wrapping_add(4);
                char_id
            };
            let seat = j as usize;
            with_game_mode_man(c, gm, |m| m.characters[seat] = id as u32 as i32);
            j = sx((j as u32).wrapping_add(1));
            let more = (j as i64) < 10;
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, 0x0023_c6d8);
            }
        }
        let vt = rd32(c, this);
        call_virtual(c, vt, VT_CLEAN_RANKS, this, &[])?;
        let gm = gm_ptr(c);
        with_game_mode_man(c, gm, |m| {
            m.next_location = -1;
            m.restore_heat = 1;
            m.unk_94 = 0;
            m.next_heat = 1;
            m.time_limit = 0;
            m.point_target = 0;
            m.unk_80 = 0;
            m.is_event_done = 0;
            m.is_timed_event = 0;
            m.has_point_target = 0;
            m.unk_90 = 0;
        });
        Ok(())
    })
}

// --- GMHandler0_PickOpponents (0x00239938). ---------------------------------------------------

/// `void GMHandler0_PickOpponents(void)` (0x239938, `buildRaceCharacterLineup`): build the 0..9 character list without the
/// human's character and the rival's, shuffle it with `GameRand_Shuffle`, and fill the manager's
/// character (`+0x18`) and cheat-character (`+0x40`) tables: human character, rival, then at most
/// eight shuffled characters; on the game path (`D_00535C11 != 0`) the rival seat is replaced by
/// the last list entry.
pub fn gm_handler0_pick_opponents(c: &mut Cpu) -> R<()> {
    with_stack(c, 0x90, |c, base| {
        let be = call_full(c, BE_GET, [0; 8])?;
        let player = call_full(c, BE_IFACE, [be, 1, 0, 0, 0, 0, 0, 0])?;
        let be = call_full(c, BE_GET, [0; 8])?;
        let race = call_full(c, BE_IFACE, [be, 0, 0, 0, 0, 0, 0, 0])?;
        let human = call_full(c, PLAYER_HUMAN_RIDER, [player, 0, 0, 0, 0, 0, 0, 0])?;
        let char_a = call_full(c, PLAYER_CHARACTER, [player, human, 0, 0, 0, 0, 0, 0])?;
        let char_b = call_full(c, RACE_RIVAL, [race, 0, 0, 0, 0, 0, 0, 0])?;

        let mut list_ptr = base;
        let mut i: u64 = 0;
        let mut n: u64 = 0;
        loop {
            if i == char_a {
                i = sx((i as u32).wrapping_add(1));
            } else if i == char_b {
                i = sx((i as u32).wrapping_add(1));
            } else {
                c.sw(list_ptr, i);
                n = sx((n as u32).wrapping_add(1));
                list_ptr = list_ptr.wrapping_add(4);
                i = sx((i as u32).wrapping_add(1));
            }
            let more = (i as i64) < 10;
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, 0x0023_99b8);
            }
        }
        call_full(c, GAME_RAND_SHUFFLE, [base as u64, n, 0, 0, 0, 0, 0, 0])?;

        let word32 = |v: u64| v as u32 as i32;
        let gm = gm_ptr(c);
        with_game_mode_man(c, gm, |m| m.characters[0] = word32(char_a));
        let cheat0 = call_full(c, PLAYER_ALT_CHARACTER, [player, human, 0, 0, 0, 0, 0, 0])?;
        let gm = gm_ptr(c);
        with_game_mode_man(c, gm, |m| {
            m.cheat_characters[0] = word32(cheat0);
            m.characters[1] = word32(char_b);
            m.cheat_characters[1] = 0;
        });
        if (n as i64) > 0 {
            // Seats 2.. (at most 9: the loop stops once `next + 2` reaches 10).
            let mut next: u64 = 0;
            let mut src = base;
            let mut word = c.lw(src);
            loop {
                let seat = next as usize + 2;
                next = sx((next as u32).wrapping_add(1));
                src = src.wrapping_add(4);
                with_game_mode_man(c, gm, |m| {
                    m.cheat_characters[seat] = 0;
                    m.characters[seat] = word32(word);
                });
                let more = (next as i64) < (n as i64);
                if !more {
                    break;
                }
                let limit = sx((next as u32).wrapping_add(2));
                if !((limit as i64) < 10) {
                    break;
                }
                word = c.lw(src);
                if event_due(c) {
                    deliver_event_here(c, 0x0023_9a28);
                }
            }
        }
        if c.lb(QUICK_RACE) as i64 != 0 {
            let gm = gm_ptr(c);
            let last = (n as u32).wrapping_sub(1);
            let word = c.lw(base.wrapping_add(last.wrapping_shl(2)));
            with_game_mode_man(c, gm, |m| m.characters[1] = word32(word));
        }
        Ok(())
    })
}

// --- GMHandler1_OnRiderFinished (0x0023a760). --------------------------------------------------

/// Whether winning heat `heat` by `lead` ticks takes the player a step towards harder races: by
/// more than 10 s in the first heat, 5 s in the second and 3 s in the third. The compare is
/// unsigned, as the original's.
fn lead_raises_difficulty(c: &mut Cpu, heat: i32, lead: u32) -> bool {
    let frames = match heat {
        ..=1 => 600,
        2 => 300,
        3 => 180,
        _ => return false,
    };
    lead > ssx3_game_base::tick::ticks_from_frames60(c, frames)
}

/// `void GMHandler1_OnRiderFinished(self, idx)` (0x23a760, `cGMRaceHandler::raceFinish`): record
/// rider `idx`'s finish time (or [`crate::gamemode::out_time`] for a DNF) in
/// `self->time[heat_num - 1][idx]` and the out flags unless the first
/// `AI_AllPlayersFinished`/rider-query check says it is already recorded; when the race is active
/// and the rider's second query passes, estimate the still-running riders, copy the heat table
/// to `D_00536640`, sort by time, update the heat/round state from the human rider's medal place
/// (raise/lower difficulty on the place thresholds), and copy the boost-bar constant matching
/// the place to the player's rider (`players[0]->rider->+0x2f8`).
pub fn gm_handler1_on_rider_finished(c: &mut Cpu, self_full: u64, idx_full: u64) -> R<()> {
    let this = self_full as u32;
    let idx_off = (idx_full as u32).wrapping_shl(2);
    let be = call_full(c, BE_GET, [0; 8])?;
    let player = call_full(c, BE_IFACE, [be, 1, 0, 0, 0, 0, 0, 0])?;
    let be = call_full(c, BE_GET, [0; 8])?;
    let _race = call_full(c, BE_IFACE, [be, 0, 0, 0, 0, 0, 0, 0])?;
    let human_full = call_full(c, PLAYER_HUMAN_RIDER, [player, 0, 0, 0, 0, 0, 0, 0])?;

    let gm = gm_ptr(c);
    let world = rd32(c, gp_at(c, GP_WORLD));
    let f0 = read_game_mode_man(c, gm, |m| m.heat_num) as u32;
    let game = rd32(c, world.wrapping_add(WORLD_GAME));
    let heat_prev = sx(f0.wrapping_sub(1));
    let race = c.read_object::<GameModule, _>(game, |g| g.ai);
    let active1 = call_full(c, RACE_ACTIVE, [sx(race), 0, 0, 0, 0, 0, 0, 0])?;
    let store = if active1 == 0 {
        true
    } else {
        let world = rd32(c, gp_at(c, GP_WORLD));
        let game = rd32(c, world.wrapping_add(WORLD_GAME));
        let race = c.read_object::<GameModule, _>(game, |g| g.ai);
        let rider = race_rider(c, race, idx_off);
        let obj = rider.wrapping_add(RIDER_OBJECT);
        let vt = rd32(c, obj);
        call_virtual(c, vt, RIDER_VT_FINISH_9, obj, &[])? == 0
    };
    if store {
        let world = rd32(c, gp_at(c, GP_WORLD));
        let game = rd32(c, world.wrapping_add(WORLD_GAME));
        let race_saved = race;
        let saved_rider = race_rider(c, race_saved, idx_off);
        let race_now = c.read_object::<GameModule, _>(game, |g| g.ai);
        let fresh_rider = race_rider(c, race_now, idx_off);
        let dnf = read_rider(c, fresh_rider, |r| r.did_not_finish);
        let finish_tick = read_rider(c, saved_rider, |r| r.finish_tick) as u32;
        let slot = (heat_prev as u32)
            .wrapping_mul(HANDLER_ROW)
            .wrapping_add(idx_off);
        if dnf != 0 {
            let time = crate::gamemode::out_time(c);
            set_time_word(c, this, slot, time as u64);
            c.sw(OUT_FLAGS.wrapping_add(idx_off), 1);
        } else {
            set_time_word(c, this, slot, finish_tick as u64);
            c.sw(OUT_FLAGS.wrapping_add(idx_off), 0);
        }
    }

    let active2 = call_full(c, RACE_ACTIVE, [sx(race), 0, 0, 0, 0, 0, 0, 0])?;
    if active2 == 0 {
        return Ok(());
    }
    let world = rd32(c, gp_at(c, GP_WORLD));
    let game = rd32(c, world.wrapping_add(WORLD_GAME));
    let race_now = c.read_object::<GameModule, _>(game, |g| g.ai);
    let rider = race_rider(c, race_now, idx_off);
    let obj = rider.wrapping_add(RIDER_OBJECT);
    let vt = rd32(c, obj);
    let human_off = (human_full as u32).wrapping_shl(2);
    if call_virtual(c, vt, RIDER_VT_FINISH_8, obj, &[])? == 0 {
        return Ok(());
    }

    let gm = gm_ptr(c);
    let mut i: u64 = 0;
    if rider_rows(c, gm) > 0 {
        let mut heat_off = (heat_prev as u32).wrapping_mul(HANDLER_ROW);
        let mut standings_ptr = STANDINGS;
        loop {
            let rider = race_rider(c, race, (i as u32) << 2);
            let timer = FpuF32(read_rider(c, rider, |r| r.finish_time.to_bits()));
            if !FpuF32::ZERO.le(timer) {
                let estimate = call_full(c, RIDER_ESTIMATE, [sx(rider), 0, 0, 0, 0, 0, 0, 0])?;
                set_time_word(c, this, heat_off, estimate);
            }
            let gm = gm_ptr(c);
            let value = time_word(c, this, heat_off);
            c.sw(standings_ptr, value as u64);
            i = sx((i as u32).wrapping_add(1));
            heat_off = heat_off.wrapping_add(4);
            standings_ptr = standings_ptr.wrapping_add(4);
            let more = (i as i64) < rider_rows(c, gm);
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, 0x0023_a930);
            }
        }
    }

    let gm = gm_ptr(c);
    call_full(c, SORT_BY_TIME, [sx(gm), 10, 0, 0, 0, 0, 0, 0])?;
    let gm = gm_ptr(c);
    with_game_mode_man(c, gm, |m| m.restore_heat = m.next_heat);
    let place = rd32(c, MEDALS.wrapping_add(human_off));
    let heat_num = |c: &mut Cpu| read_game_mode_man(c, gm, |m| m.heat_num) as u32;
    if (sx(place) as i64) < 3 {
        let f0 = heat_num(c);
        let world = rd32(c, gp_at(c, GP_WORLD));
        with_game_mode_man(c, gm, |m| m.next_heat = f0.wrapping_add(1) as i32);
        let game = rd32(c, world.wrapping_add(WORLD_GAME));
        let race_now = c.read_object::<GameModule, _>(game, |g| g.ai);
        let rider = race_rider(c, race_now, idx_off);
        with_rider(c, rider, |r| r.should_celebrate_at_finish = 1);
        if heat_num(c) == 3 {
            with_game_mode_man(c, gm, |m| {
                m.is_event_done = 1;
                m.next_heat = 3;
            });
        }
        if c.lb(QUICK_RACE) as i64 == 0 {
            if place == 0 {
                let f0 = heat_num(c);
                // Slots 1 and 0 of the times as they are (the sort above orders indices only), so
                // slot 1 need not be second and a gap below 0 wraps to a large one.
                let lead = rd32(c, STANDINGS.wrapping_add(4)).wrapping_sub(rd32(c, STANDINGS));
                if lead_raises_difficulty(c, f0 as i32, lead) {
                    call_full(c, PLAYER_RAISE_DIFFICULTY, [player, 1, 0, 0, 0, 0, 0, 0])?;
                }
            }
            let gm = gm_ptr(c);
            with_game_mode_man(c, gm, |m| {
                if m.heat_num == 3 {
                    m.restore_heat = 0;
                    m.next_heat = 0;
                }
            });
        }
    } else {
        let f0 = heat_num(c);
        let world = rd32(c, gp_at(c, GP_WORLD));
        with_game_mode_man(c, gm, |m| m.next_heat = f0 as i32);
        with_race_handler(c, this, |h| {
            h.heat3_ready = 1;
            h.heat2_ready = 1;
        });
        let game = rd32(c, world.wrapping_add(WORLD_GAME));
        let race_now = c.read_object::<GameModule, _>(game, |g| g.ai);
        let rider = race_rider(c, race_now, idx_off);
        with_rider(c, rider, |r| r.should_celebrate_at_finish = 0);
        if c.lb(QUICK_RACE) as i64 == 0 {
            let f0 = heat_num(c);
            let call = (sx(f0) as i64) < 2
                || (f0 == 2 && (sx(place) as i64) >= 4)
                || (f0 == 3 && place == 5);
            if call {
                call_full(c, PLAYER_LOWER_DIFFICULTY, [player, 1, 0, 0, 0, 0, 0, 0])?;
            }
        }
    }
    let gm = gm_ptr(c);
    with_game_mode_man(c, gm, |m| {
        if m.heat_num == 3 {
            m.are_results_locked = 1;
        }
    });

    let place = rd32(c, MEDALS.wrapping_add(human_off));
    let bits = if place == 0 {
        rd32(c, gp_at(c, GP_BOOST_FULL))
    } else if place == 1 {
        rd32(c, gp_at(c, GP_BOOST_HALF))
    } else {
        0
    };
    let world = rd32(c, gp_at(c, GP_WORLD));
    let game = rd32(c, world.wrapping_add(WORLD_GAME));
    let race_now = c.read_object::<GameModule, _>(game, |g| g.ai);
    let player0 = c.read_object::<Ai, _>(race_now, |a| a.players[0]);
    let rider0 = vbase(c, player0.wrapping_add(PLAYER_RIDER));
    with_rider(c, rider0, |r| r.boost_power_bar = f32::from_bits(bits));
    Ok(())
}

// --- GMHandler8_PickOpponents (0x0023b0a8). ---------------------------------------------------

/// `void GMHandler8_PickOpponents(void)` (0x23b0a8, `cGMMPRaceHandler` opponent pick): fill a 0..9 array, shuffle it with
/// `GameRand_Shuffle`, then scan it: characters equal to the manager's first two entries are
/// skipped, the rest are appended from slot 2 down, with the cheat entries cleared, until 10
/// slots are filled or the scan ends.
pub fn gm_handler8_pick_opponents(c: &mut Cpu) -> R<()> {
    with_stack(c, 0x40, |c, base| {
        let mut value: u64 = 9;
        let mut ptr = base.wrapping_add(0x24);
        loop {
            c.sw(ptr, value);
            value = sx((value as u32).wrapping_sub(1));
            let more = (value as i64) >= 0;
            ptr = ptr.wrapping_sub(4);
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, 0x0023_b0b8);
            }
        }
        call_full(c, GAME_RAND_SHUFFLE, [base as u64, 10, 0, 0, 0, 0, 0, 0])?;

        let gm = gm_ptr(c);
        let mut n: u64 = 2;
        let mut j: u64 = 0;
        let mut candidate = c.lw(base);
        loop {
            if (j as i64) >= 10 {
                break;
            }
            let chars0 = sx(read_game_mode_man(c, gm, |m| m.characters[0]) as u32);
            if candidate == chars0 {
                if j != 0 && event_due(c) {
                    deliver_event_here(c, 0x0023_b12c);
                }
                j = sx((j as u32).wrapping_add(1));
                if (j as i64) >= 10 {
                    break;
                }
                candidate = c.lw(base.wrapping_add((j as u32).wrapping_shl(2)));
                continue;
            }
            let chars1 = sx(read_game_mode_man(c, gm, |m| m.characters[1]) as u32);
            if candidate == chars1 {
                if j != 0 && event_due(c) {
                    deliver_event_here(c, 0x0023_b12c);
                }
                j = sx((j as u32).wrapping_add(1));
                if (j as i64) >= 10 {
                    break;
                }
                candidate = c.lw(base.wrapping_add((j as u32).wrapping_shl(2)));
                continue;
            }
            if (n as i64) >= 10 {
                break;
            }
            if j != 0 && event_due(c) {
                deliver_event_here(c, 0x0023_b118);
            }
            // Seats 2..=9 (the scan stops once `n` reaches 10).
            let seat = n as usize;
            with_game_mode_man(c, gm, |m| {
                m.characters[seat] = candidate as u32 as i32;
                m.cheat_characters[seat] = 0;
            });
            n = sx((n as u32).wrapping_add(1));
            j = sx((j as u32).wrapping_add(1));
            if (j as i64) >= 10 {
                break;
            }
            candidate = c.lw(base.wrapping_add((j as u32).wrapping_shl(2)));
        }
        Ok(())
    })
}

// --- GMHandler1_v07 (0x0023ac10). --------------------------------------------------------------

/// `void GMHandler1_v07(self)` (0x23ac10): an empty tail return to `ra`.
pub fn gm_handler1_v07_0023ac10(c: &mut Cpu) {
    ret(c);
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_gm_handler7_on_rider_finished(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = gm_handler7_on_rider_finished(c, arg64(c, 1));
    done_void(c, ra, r);
}

fn a_gm_handler_unused_reset(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = gm_handler_unused_reset(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_gm_handler0_pick_opponents(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = gm_handler0_pick_opponents(c);
    done_void(c, ra, r);
}

fn a_gm_handler1_on_rider_finished(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = gm_handler1_on_rider_finished(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_gm_handler8_pick_opponents(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = gm_handler8_pick_opponents(c);
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0023_c2d8,
        a_gm_handler7_on_rider_finished,
        "GMHandler7_OnRiderFinished",
    ),
    (
        0x0023_c618,
        a_gm_handler_unused_reset,
        "GMHandlerUnused_Reset",
    ),
    (
        0x0023_9938,
        a_gm_handler0_pick_opponents,
        "GMHandler0_PickOpponents",
    ),
    (
        0x0023_a760,
        a_gm_handler1_on_rider_finished,
        "GMHandler1_OnRiderFinished",
    ),
    (
        0x0023_b0a8,
        a_gm_handler8_pick_opponents,
        "GMHandler8_PickOpponents",
    ),
    (0x0023_ac10, gm_handler1_v07_0023ac10, "GMHandler1_v07"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::hold_live;
    use crate::difftest::{DATA, GAME_GP, Rng, fill, maybe_stale};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, GP, RA, V0};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::gamemode::{GameModeMan, RaceHandler};
    use ssx3_game_base::race::{Rider, RiderMetrix};
    use ssx3_game_base::vbase::VbPtr;

    // The offsets of typed fields, to fill the block.
    const RIDER_FINISH_TIMER: u32 = 0x470;
    const RIDER_FINISH_TICK: u32 = 0x478;
    const RIDER_DID_NOT_FINISH: u32 = 0x480;
    const RIDER_FLAG_100: u32 = 0x100;
    const RIDER_METRIX: u32 = 0x790;
    const RIDER_BOOST: u32 = 0x2f8;
    const STATS_TIME: u32 = 0xfc + 0x9c;

    /// This module's gate word and magic (`target/gate/native/n24/gates.tsv`).
    const GATE: u32 = DATA + 0x34f0;
    const MAGIC: u32 = 0x5e24_0020;

    /// This module's private fixture range: DATA + 0xec_0000 .. DATA + 0xf0_0000.
    const F: u32 = DATA + 0xec_0000;
    const CFG: u32 = F + 0x100;
    const SELF: u32 = F + 0x1000;
    const VT: u32 = F + 0x2000;
    const GM: u32 = F + 0x4000;
    const WORLD: u32 = F + 0x5000;
    const GAME: u32 = F + 0x5100;
    const RACE: u32 = F + 0x5200;
    const PLAYER0: u32 = F + 0x5300;
    const METRIX: u32 = F + 0x1_0000;
    const RIDERS: u32 = F + 0x2_0000;
    const RIDER_STRIDE: u32 = 0x1000;
    const RIDER_COUNT: u32 = 12;

    const CFG_BE: u32 = 0x000;
    const CFG_IFACE: u32 = 0x010;
    const CFG_HUMAN: u32 = 0x030;
    const CFG_CHAR: u32 = 0x038;
    const CFG_RIVAL: u32 = 0x040;
    const CFG_CHEAT: u32 = 0x048;
    const CFG_MEDAL: u32 = 0x050;
    const CFG_ESTIMATE: u32 = 0x080;
    const CFG_VTABLE_SEQ: u32 = 0x090;
    const CFG_VTABLE_IDX: u32 = 0x0d0;
    const CFG_ACTIVE_SEQ: u32 = 0x0e0;
    const CFG_ACTIVE_IDX: u32 = 0x120;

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

    fn ptr_hi(ptr: u32, high: u64) -> u64 {
        (high & 0xffff_ffff_0000_0000) | ptr as u64
    }

    fn finish(c: &mut Cpu, v0: u64) {
        c.g[V0][0] = v0;
        c.pc = c.g[RA][0] as u32;
    }

    // --- Gated fake callees. ------------------------------------------------------------------

    macro_rules! gated {
        ($name:ident, $shard:ident, $generated:ident, |$c:ident| $body:block) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c, prev_cell($name), ssx3_ee::$shard::$generated);
                }
                let $c = c;
                let v0: u64 = $body;
                finish($c, v0);
            }
        };
    }

    gated!(fake_be_get, s01, f_0014dc80__generated, |c| {
        c.bus.read64(CFG + CFG_BE)
    });

    gated!(fake_be_iface, s01, f_0014dd58__generated, |c| {
        let kind = c.g[A1][0] as u32 & 1;
        c.bus.read64(CFG + CFG_IFACE + 8 * kind)
    });

    gated!(fake_special_field, s01, f_001455d0__generated, |c| {
        let field = c.g[A2][0] as u32 & 3;
        c.bus.read64(CFG + CFG_MEDAL + 8 * field)
    });

    gated!(fake_human_rider, s01, f_00146e98__generated, |c| {
        c.bus.read64(CFG + CFG_HUMAN)
    });

    gated!(fake_character, s01, f_00147398__generated, |c| {
        c.bus.read64(CFG + CFG_CHAR)
    });

    gated!(fake_alt_character, s01, f_00147410__generated, |c| {
        c.bus.read64(CFG + CFG_CHEAT)
    });

    gated!(fake_rival, s01, f_00145750__generated, |c| {
        c.bus.read64(CFG + CFG_RIVAL)
    });

    std::thread_local! {
        /// The calls of `fake_raise_difficulty` on this thread.
        static RAISES: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    }

    gated!(fake_raise_difficulty, s01, f_00147d20__generated, |c| {
        RAISES.set(RAISES.get() + 1);
        0
    });

    gated!(fake_lower_difficulty, s01, f_00147e18__generated, |c| { 0 });

    gated!(fake_vtable, s01, f_00140c68__generated, |c| {
        let idx = c.bus.read32(CFG + CFG_VTABLE_IDX);
        c.bus.write32(CFG + CFG_VTABLE_IDX, idx.wrapping_add(1));
        c.bus.read64(CFG + CFG_VTABLE_SEQ + 8 * (idx % 8))
    });

    gated!(fake_race_active, s00, f_0012a250__generated, |c| {
        let idx = c.bus.read32(CFG + CFG_ACTIVE_IDX);
        c.bus.write32(CFG + CFG_ACTIVE_IDX, idx.wrapping_add(1));
        c.bus.read64(CFG + CFG_ACTIVE_SEQ + 8 * (idx % 8))
    });

    gated!(fake_estimate, s00, f_00122d78__generated, |c| {
        c.bus.read64(CFG + CFG_ESTIMATE)
    });

    gated!(fake_sort_time, s06, f_00238bf8__generated, |c| { 0 });

    gated!(fake_shuffle, s06, f_0023c770__generated, |c| {
        let ptr = c.g[A0][0] as u32;
        let n = c.g[A1][0] as u32 as usize;
        for i in 0..n / 2 {
            let a = c.bus.read32(ptr.wrapping_add(4 * i as u32));
            let b = c.bus.read32(ptr.wrapping_add(4 * (n - 1 - i) as u32));
            c.bus.write32(ptr.wrapping_add(4 * i as u32), b);
            c.bus.write32(ptr.wrapping_add(4 * (n - 1 - i) as u32), a);
        }
        0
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
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_001455D0),
                fake_special_field,
                prev_cell(fake_special_field),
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
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00145750),
                fake_rival,
                prev_cell(fake_rival),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00147D20),
                fake_raise_difficulty,
                prev_cell(fake_raise_difficulty),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00147E18),
                fake_lower_difficulty,
                prev_cell(fake_lower_difficulty),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00140C68),
                fake_vtable,
                prev_cell(fake_vtable),
            );
            hook(
                addr_of_mut!(ssx3_ee::s00::OVERRIDE_0012A250),
                fake_race_active,
                prev_cell(fake_race_active),
            );
            hook(
                addr_of_mut!(ssx3_ee::s00::OVERRIDE_00122D78),
                fake_estimate,
                prev_cell(fake_estimate),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_00238BF8),
                fake_sort_time,
                prev_cell(fake_sort_time),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_0023C770),
                fake_shuffle,
                prev_cell(fake_shuffle),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[GP][0] = GAME_GP as u64;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        // Zero the old stack window so any stack word the twin reads before writing is the same
        // on both sides (the twins' frames differ from the typed scratch frames).
        let sp = crate::difftest::SP;
        for a in (sp - 0x400..sp).step_by(4) {
            c.bus.write32(a, 0);
        }
        put32(c, CFG + CFG_VTABLE_IDX, 0);
        put32(c, CFG + CFG_ACTIVE_IDX, 0);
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

    fn world_chain(c: &mut Cpu, riders: u32) {
        put32(c, GAME_GP.wrapping_sub(0x848), WORLD);
        put32(c, WORLD + WORLD_GAME, GAME);
        put32(c, GAME + GAME_RACE, RACE);
        for i in 0..RIDER_COUNT {
            let rider = RIDERS + RIDER_STRIDE * i;
            put32(c, RACE + RACE_RIDERS + 4 * i, rider);
        }
        let _ = riders;
    }

    // --- GMHandler7_OnRiderFinished (0x0023c2d8). ---------------------------------------------
    // Branches: the stats pointer aligned vs misaligned (the old copy's two loops; the typed body
    // only snapshots the time); DNF vs ranked; below the target (including a negative time) vs
    // at/above; rank 0, 1 and 2 against the two field*100 limits (with equality); the two call
    // argument lanes for the special-event fields. Event back edges are never due in the
    // fixture; unwind returns are not reached.

    pair_void!(
        old_gm_handler7_on_rider_finished,
        new_gm_handler7_on_rider_finished,
        ssx3_ee::s06::f_0023c2d8__generated,
        a_gm_handler7_on_rider_finished
    );

    fn gm7_finished_fixture(c: &mut Cpu, seed: u32) {
        let mut r = prepare(c, seed, 0x0023_c2d8);
        put32(c, GAME_GP.wrapping_sub(0x480), GM);
        fill(c, &mut r, GM, 0x40);
        fill(c, &mut r, RACE, 0x60 / 4);
        world_chain(c, 0);
        let idx = seed % 4;
        let idx_full = if seed % 5 == 0 {
            (0xdead_beefu64 << 32) | idx as u64
        } else {
            idx as u64
        };
        c.g[A0][0] = ptr_hi(SELF, high_bits(&mut r, seed));
        c.g[A1][0] = idx_full;
        let phase = (seed / 4) % 8;
        let (dnf, st_time, target, tier2, tier1) = match phase {
            0 => (1u32, 500u32, 1000u32, 20u32, 10u32),
            1 => (0, 1500, 2000, 20, 10),
            2 => (0, 0xffff_fffb, 0, 20, 10),
            3 => (0, 3000, 1000, 20, 10),
            4 => (0, 1500, 1000, 20, 10),
            5 => (0, 500, 1000, 20, 10),
            6 => (0, 2000, 1000, 20, 10),
            _ => (0, 1000, 1000, 20, 10),
        };
        put32(c, GM + GM_F7C, target);
        put32(c, GM + GM_TYPE, (seed % 7) as u32);
        put32(c, GM + GM_F84, 0x7777_7777);
        put32(c, GM + GM_F9C, 0x7777_7777);
        put32(c, GM + GM_ROUND, 0x7777_7777);
        for k in 0..RIDER_COUNT {
            let rider = RIDERS + RIDER_STRIDE * k;
            let shift = if k % 2 == 0 { 4 } else { 0 };
            let metrix = METRIX + RIDER_STRIDE * k + shift;
            fill(c, &mut r, rider, 0x40 / 4);
            fill(c, &mut r, metrix, 0x1b0 / 4);
            put32(c, rider + RIDER_METRIX, metrix);
            // The other riders finished if this one did not, and the other way round.
            put32(
                c,
                rider + RIDER_DID_NOT_FINISH,
                if k == idx { dnf } else { 1 - dnf },
            );
            put32(c, rider + RIDER_FLAG_100, 0x7777_7777);
            // Their points lead to another rank.
            let others = if st_time == 3000 { 500 } else { 3000 };
            put32(
                c,
                metrix + STATS_TIME,
                if k == idx { st_time } else { others },
            );
            hold_live::<Rider>(c, rider);
            hold_live::<RiderMetrix>(c, metrix);
        }
        for i in 0..10u32 {
            put32(c, STANDINGS + 4 * i, 0x7777_0000 + i);
            put32(c, OUT_FLAGS + 4 * i, 0x7777_0000 + i);
            put32(c, MEDALS + 4 * i, 0x7777_0000 + i);
        }
        put64(c, CFG + CFG_BE, full64(&mut r));
        for kind in 0..2u32 {
            put64(
                c,
                CFG + CFG_IFACE + 8 * kind,
                high_bits(&mut r, seed + kind) | (F + 0x9000 + 0x100 * kind) as u64,
            );
        }
        put64(c, CFG + CFG_MEDAL + 8 * 2, tier2 as u64);
        put64(c, CFG + CFG_MEDAL + 8 * 1, tier1 as u64);
        // Every other run of the eight phases: the manager is typed (its block stale).
        if (seed / 32) % 2 == 1 {
            hold_live::<GameModeMan>(c, GM);
        }
    }

    #[test]
    fn gm_handler7_on_rider_finished_boundary() {
        fakes::boundary(
            old_gm_handler7_on_rider_finished,
            new_gm_handler7_on_rider_finished,
            160,
            &gm7_finished_fixture,
        );
    }

    // --- GMHandlerUnused_Reset (0x0023c618). -------------------------------------------------
    // Branches: the human rider equal to a seat (j == human) vs not (out of range/noncanonical);
    // the shuffled character equal to the human's character (advance twice) vs not; the vtable
    // delta positive/negative; every store in the final manager clear. Event back edges are
    // never due; unwind returns are not reached.

    pair_void!(
        old_gm_handler_unused_reset,
        new_gm_handler_unused_reset,
        ssx3_ee::s06::f_0023c618__generated,
        a_gm_handler_unused_reset
    );

    fn c618_reset_fixture(c: &mut Cpu, seed: u32) {
        let mut r = prepare(c, seed, 0x0023_c618);
        fill(c, &mut r, SELF, 0x40);
        fill(c, &mut r, VT, 0x40);
        fill(c, &mut r, GM, 0x40);
        put32(c, SELF, VT);
        let delta = ((r.next_u32() % 0x80) as i16) - 0x40;
        put16(c, VT + VT_CLEAN_RANKS, delta as u16);
        put32(c, VT + VT_CLEAN_RANKS + 4, 0x0014_0c68);
        put32(c, GAME_GP.wrapping_sub(0x480), GM);
        put32(c, AI_COUNT, (seed % 9) as u32);
        put64(c, CFG + CFG_BE, full64(&mut r));
        put64(
            c,
            CFG + CFG_IFACE + 8 * 0,
            high_bits(&mut r, seed) | (F + 0x9000) as u64,
        );
        put64(
            c,
            CFG + CFG_IFACE + 8 * 1,
            high_bits(&mut r, seed + 1) | (F + 0x9100) as u64,
        );
        let phase = (seed / 3) % 6;
        let human = match phase {
            0 => 0u64,
            1 => 5,
            2 => 9,
            3 => 10,
            4 => (0xdead_beefu64 << 32) | 3,
            _ => 3,
        };
        let ch = match (seed / 7) % 5 {
            0 => 0u64,
            1 => 5,
            2 => 9,
            3 => 12,
            _ => (0x1_0000_0000u64) | 4,
        };
        put64(c, CFG + CFG_HUMAN, human);
        put64(c, CFG + CFG_CHAR, ch);
        put64(c, CFG + CFG_VTABLE_SEQ, full64(&mut r));
        c.g[A0][0] = ptr_hi(SELF, high_bits(&mut r, seed));
        // The second half of the seeds: the manager is typed (its block stale).
        if seed >= 90 {
            hold_live::<GameModeMan>(c, GM);
        }
    }

    #[test]
    fn gm_handler_unused_reset_boundary() {
        fakes::boundary(
            old_gm_handler_unused_reset,
            new_gm_handler_unused_reset,
            180,
            &c618_reset_fixture,
        );
    }

    // --- GMHandler0_PickOpponents (0x00239938). ----------------------------------------------
    // Branches: human/rival characters distinct, equal, outside 0..9 and noncanonical; the list
    // build's skip-both/skip-one/keep arms and 8, 9, 10 list lengths; the fill loop's n and
    // slot-limit exits; the game-path byte zero/nonzero/negative. Event back edges never due;
    // unwind returns not reached. The n <= 0 fill guard is unreachable (at most two of 0..9 are
    // excluded, so n is 8..10).

    pair_void!(
        old_gm_handler0_pick_opponents,
        new_gm_handler0_pick_opponents,
        ssx3_ee::s06::f_00239938__generated,
        a_gm_handler0_pick_opponents
    );

    fn pick_fixture(c: &mut Cpu, seed: u32) {
        let mut r = prepare(c, seed, 0x0023_9938);
        world_chain(c, 0);
        fill(c, &mut r, GM, 0x80 / 4);
        put32(c, GAME_GP.wrapping_sub(0x480), GM);
        put64(c, CFG + CFG_BE, full64(&mut r));
        for kind in 0..2u32 {
            put64(
                c,
                CFG + CFG_IFACE + 8 * kind,
                high_bits(&mut r, seed + kind) | (F + 0x9000 + 0x100 * kind) as u64,
            );
        }
        put64(c, CFG + CFG_HUMAN, full64(&mut r));
        put64(c, CFG + CFG_CHEAT, full64(&mut r));
        let phase = (seed / 3) % 8;
        let (char_a, char_b) = match phase {
            0 => (2u64, 5u64),
            1 => (2, 2),
            2 => (12, 13),
            3 => (0, 9),
            4 => (9, 0),
            5 => ((0xdead_beefu64 << 32) | 4, 6),
            6 => (4, (0x1_0000_0000u64) | 6),
            _ => (7, 1),
        };
        put64(c, CFG + CFG_CHAR, char_a);
        put64(c, CFG + CFG_RIVAL, char_b);
        let quick = match (seed / 5) % 4 {
            0 => 0u8,
            1 => 1,
            2 => 0xff,
            _ => 2,
        };
        put8(c, QUICK_RACE, quick);
        // The second half of the seeds: the manager is typed (its block stale).
        if seed >= 120 {
            hold_live::<GameModeMan>(c, GM);
        }
    }

    #[test]
    fn gm_handler0_pick_opponents_boundary() {
        fakes::boundary(
            old_gm_handler0_pick_opponents,
            new_gm_handler0_pick_opponents,
            240,
            &pick_fixture,
        );
    }

    // --- GMHandler1_OnRiderFinished (0x0023a760). --------------------------------------------
    // Branches: first/second active checks and both rider v-table query results (including
    // high-bit noncanonical nonzero); DNF vs finish-tick table store; skip/run estimate loop with
    // counts -2/-1/0/2 (0/1/3 iterations), finished vs not-finished timer comparisons; sorting;
    // medal place <3 (0, 1, 2) vs >=3 (3, 4, 5, negative); quick byte zero/nonzero/negative;
    // raise-difficulty thresholds for f0 <2, ==2, ==3, other (including negative f0 and negative
    // standings difference); lower-difficulty triggers for f0 <2, f0 ==2 & place>=4, f0 ==3 &
    // place==5; f0 ==3 common lock; boost place 0/1/other. Event back edges never due; unwind
    // returns not reached.

    pair_void!(
        old_gm_handler1_on_rider_finished,
        new_gm_handler1_on_rider_finished,
        ssx3_ee::s06::f_0023a760__generated,
        a_gm_handler1_on_rider_finished
    );

    fn a760_fixture(c: &mut Cpu, seed: u32) {
        let mut r = prepare(c, seed, 0x0023_a760);
        world_chain(c, 0);
        fill(c, &mut r, SELF, 0x200 / 4);
        fill(c, &mut r, GM, 0x40);
        put32(c, GAME_GP.wrapping_sub(0x480), GM);
        put32(c, RACE + RACE_PLAYER0, PLAYER0);
        put32(c, PLAYER0 + PLAYER_RIDER, RIDERS);
        let idx = seed % 4;
        c.g[A0][0] = ptr_hi(SELF, high_bits(&mut r, seed));
        c.g[A1][0] = if seed % 6 == 0 {
            (0xdead_beefu64 << 32) | idx as u64
        } else {
            idx as u64
        };
        let case = seed % 40;
        // (active1, active2, v48, v40, dnf, count, timer_mode, place, f0, quick, diff)
        let (a1, a2, v48, v40, dnf, count, mode, place, f0, quick, diff) = match case {
            0 => (
                0u64, 0u64, 0u64, 0u64, 0u32, 0i32, 0u32, 1u32, 1u32, 0u8, 0u32,
            ),
            1 => (0, 0, 0, 0, 1, 2, 2, 2, 2, 0, 0),
            2 => (0, 1, 0, 0, 0, 0, 0, 2, 2, 0, 0),
            3 => (1, 0, 1, 0, 0, 0, 0, 1, 2, 0, 0),
            4 => (1, 0, 0, 0, 1, 0, 1, 2, 3, 0, 0),
            5 => (1, 1, 0, 0, 0, 0, 0, 1, 2, 0, 0),
            6 => (1, 1, 0, 1, 0, -1, 0, 2, 2, 0, 0),
            7 => (1, 1, 0, 1, 0, -2, 0, 0, 0, 0, 601),
            8 => (1, 1, 0, 1, 0, -1, 0, 0, 0, 0, 600),
            9 => (1, 1, 0, 1, 0, 0, 1, 1, 3, 0, 1000),
            10 => (1, 1, 0, 1, 1, 0, 0, 2, 3, 1, 1000),
            11 => (1, 1, 0, 1, 0, 2, 2, 1, 2, 0, 1000),
            12 => (1, 1, 0, 1, 1, 2, 2, 3, 2, 0, 0),
            13 => (1, 1, 0, 1, 0, -1, 0, 4, 2, 0, 0),
            14 => (1, 1, 0, 1, 0, -1, 0, 3, 3, 0, 0),
            15 => (1, 1, 0, 1, 0, -1, 0, 5, 3, 0, 0),
            16 => (1, 1, 0, 1, 0, -1, 0, 4, 0, 0, 0),
            17 => (1, 1, 0, 1, 0, -1, 0, 3, 0xffff_ffff, 0, 0),
            18 => (1, 1, 0, 1, 0, -1, 0, 5, 4, 0, 0),
            19 => (1, 1, 0, 1, 0, -1, 0, 3, 3, 1, 0),
            20 => (1, 1, 0, 1, 0, -1, 0, 0, 2, 0, 301),
            21 => (1, 1, 0, 1, 0, -1, 0, 0, 2, 0, 300),
            22 => (1, 1, 0, 1, 0, -1, 0, 0, 3, 0, 181),
            23 => (1, 1, 0, 1, 0, -1, 0, 0, 3, 0, 180),
            24 => (1, 1, 0, 1, 0, -1, 0, 0, 0, 0, 0xffff_ffff),
            25 => (1, 1, 0, 1, 0, -1, 0, 0, 0xffff_ffff, 0, 601),
            26 => (1, 1, 0, 1, 0, -1, 0, 0, 4, 0, 10_000),
            27 => (1, 1, 0, 1, 0, -1, 0, 0, 0, 1, 10_000),
            28 => (1, 1, 0, 1, 0, -1, 0, 0xffff_ffff, 3, 0, 0),
            29 => (1, 1, 0, 1, 0, 0, 1, 0, 3, 0, 601),
            30 => (1, 1, 1, 1, 0, 0, 1, 0, 3, 0, 601),
            31 => (1, 1, 0, 1, 0, 0, 0, 1, 0, 0, 0),
            32 => (0, 1, 0, 1, 1, 2, 2, 4, 2, 0, 0),
            33 => (0, 1, 0, 1, 0, 1, 2, 0, 1, 0, 601),
            34 => (1, 1, 0, 1, 0, 1, 0, 0, 0, 0, 601),
            35 => (1, 1, 0, 1, 0, -1, 0, 0, 0, 0xff, 10_000),
            36 => (
                0x1_0000_0000,
                0x1_0000_0000,
                0,
                0x1_0000_0000,
                0,
                -1,
                0,
                0,
                0,
                0,
                601,
            ),
            37 => (1, 1, 0, 0x1_0000_0000, 0, -1, 0, 1, 0, 0, 0),
            38 => (1, 1, 0x1_0000_0000, 0x1_0000_0000, 0, 0, 1, 2, 0, 0, 0),
            _ => (1, 1, 0, 1, 0, 0, 3, 1, 1, 0, 0),
        };
        put32(c, GM + GM_MODE, f0);
        put32(c, GM + GM_TYPE, (seed % 5) as u32);
        put32(c, GM + GM_COUNT, count as u32);
        put32(c, GM + GM_ROUND, 0x7777_7777);
        put32(c, GM + GM_F74, 0x7777_7777);
        put32(c, GM + GM_F84, 0x7777_7777);
        put32(c, GM + GM_F9C, 0x7777_7777);
        put32(c, STANDINGS, (seed % 1000) as u32);
        put32(c, STANDINGS + 4, (seed % 1000).wrapping_add(diff));
        for i in 0..10u32 {
            put32(c, STANDINGS + 4 * i, 0x7777_0000 + i);
            put32(c, OUT_FLAGS + 4 * i, 0x7777_0000 + i);
            put32(
                c,
                MEDALS + 4 * i,
                place.wrapping_add(i.wrapping_mul(0x1000)),
            );
        }
        put32(c, STANDINGS, (seed % 1000) as u32);
        put32(c, STANDINGS + 4, (seed % 1000).wrapping_add(diff));
        // The human's medal place lives at MEDALS[human_off]; use human slot 0 so it is the
        // value above, and vary the high bits of the returned rider index.
        let human = if seed % 4 == 0 {
            (0xdead_beefu64 << 32) | 0
        } else {
            0
        };
        put64(c, CFG + CFG_HUMAN, human);
        put64(c, CFG + CFG_BE, full64(&mut r));
        for kind in 0..2u32 {
            put64(
                c,
                CFG + CFG_IFACE + 8 * kind,
                high_bits(&mut r, seed + kind) | (F + 0x9000 + 0x100 * kind) as u64,
            );
        }
        put64(c, CFG + CFG_ESTIMATE, full64(&mut r));
        put64(c, CFG + CFG_ACTIVE_SEQ, a1);
        put64(c, CFG + CFG_ACTIVE_SEQ + 8, a2);
        let seq = if a1 != 0 { [v48, v40] } else { [v40, v40] };
        for i in 0..8u32 {
            put64(c, CFG + CFG_VTABLE_SEQ + 8 * i, seq[(i % 2) as usize]);
        }
        // The human place table entry: keep MEDALS[0] = place for the human slot 0.
        put32(c, MEDALS, place);
        put32(
            c,
            GAME_GP.wrapping_sub(0x5154),
            0x4120_0000u32 ^ (seed & 0xffff),
        );
        put32(
            c,
            GAME_GP.wrapping_sub(0x5150),
            0x4080_0000u32 ^ (seed & 0xffff),
        );
        put8(c, QUICK_RACE, quick);
        for i in 0..RIDER_COUNT {
            let rider = RIDERS + RIDER_STRIDE * i;
            fill(c, &mut r, rider, 0x400 / 4);
            put32(c, rider + RIDER_BOOST, 0x7777_7777);
            let timer_bits = match mode {
                0 => 0x3f80_0000u32,
                1 => {
                    if i == 0 {
                        0xbf80_0000
                    } else {
                        0x0000_0000
                    }
                }
                2 => {
                    if i % 2 == 0 {
                        0xbf80_0000
                    } else {
                        0x3f80_0000
                    }
                }
                _ => 0x0000_0000,
            };
            put32(c, rider + RIDER_FINISH_TIMER, timer_bits);
            put32(c, rider + RIDER_FINISH_TICK, 1000 + i + seed);
            put32(c, rider + RIDER_DID_NOT_FINISH, dnf);
            put32(c, rider + RIDER_FLAG_100, 0x7777_7777);
            let vt_rider = VT + 0x80;
            put32(c, rider + RIDER_OBJECT, vt_rider);
            put16(
                c,
                vt_rider + RIDER_VT_FINISH_9,
                ((seed as i16 * 3) % 0x40) as u16,
            );
            put32(c, vt_rider + RIDER_VT_FINISH_9 + 4, 0x0014_0c68);
            put16(
                c,
                vt_rider + RIDER_VT_FINISH_8,
                ((seed as i16 * 5) % 0x40) as u16,
            );
            put32(c, vt_rider + RIDER_VT_FINISH_8 + 4, 0x0014_0c68);
            hold_live::<Rider>(c, rider);
            // Heat table row for heat_prev = f0 - 1 (small rows), and the loop's copy.
            for j in 0..4 {
                let off = (HANDLER_TABLE as i32
                    + (f0 as i32 - 1) * HANDLER_ROW as i32
                    + 4 * j as i32) as u32;
                if off < 0x1000 {
                    put32(c, SELF.wrapping_add(off), 0x7777_0000 + j);
                }
            }
        }
        // Every other run of the forty cases (not seeds 0 and 20, which the rate tests read
        // raw): the manager and the race handler are typed (blocks stale; heat 0 stores into
        // the line-up and heats past 3 behind the handler, both through the raw fallback).
        if (seed / 40) % 2 == 1 {
            hold_live::<GameModeMan>(c, GM);
            hold_live::<RaceHandler>(c, SELF);
        }
        // Half the seeds: the player's rider word is a live typed virtual-base pointer.
        maybe_stale::<VbPtr>(c, &mut r, PLAYER0 + PLAYER_RIDER);
    }

    #[test]
    fn gm_handler1_on_rider_finished_boundary() {
        fakes::boundary(
            old_gm_handler1_on_rider_finished,
            new_gm_handler1_on_rider_finished,
            200,
            &a760_fixture,
        );
    }

    /// A rider who is out has 6000 s at every rate; one who finishes keeps the finish tick, also
    /// where it is the same number.
    #[test]
    fn gm_handler1_out_time_follows_the_rate() {
        for hz in [60u32, 120, 240] {
            for (out, time) in [(1, 6000 * hz), (0, 360_000)] {
                let mut c = crate::difftest::fresh();
                // The race is not finished: the first heat's time of rider 0 is stored.
                a760_fixture(&mut c, 0);
                ssx3_game_base::tick::set_for_test(&mut c, hz);
                with_rider(&mut c, RIDERS, |r| {
                    r.did_not_finish = out;
                    r.finish_tick = 360_000;
                });
                gm_handler1_on_rider_finished(&mut c, SELF as u64, 0).unwrap();
                let got = (c.bus.read32(SELF + HANDLER_TABLE), c.bus.read32(OUT_FLAGS));
                assert_eq!(got, (time, out as u32), "{hz} Hz");
            }
        }
    }

    // --- GMHandler8_PickOpponents (0x0023b0a8). ----------------------------------------------
    // Branches: the 0..9 init loop (event back edge never due), the shuffle call with n = 10,
    // the scan's matches against both manager character entries, the append arm and the
    // 10-slot full exit (characters in 0..9 vs out of range); the last-candidate scan exit.

    pair_void!(
        old_gm_handler8_pick_opponents,
        new_gm_handler8_pick_opponents,
        ssx3_ee::s06::f_0023b0a8__generated,
        a_gm_handler8_pick_opponents
    );

    fn b0a8_fixture(c: &mut Cpu, seed: u32) {
        let mut r = prepare(c, seed, 0x0023_b0a8);
        fill(c, &mut r, GM, 0x80 / 4);
        put32(c, GAME_GP.wrapping_sub(0x480), GM);
        let phase = seed % 5;
        let (c0, c1) = match phase {
            0 => (0u32, 1u32),
            1 => (9, 5),
            2 => (12, 13),
            3 => (3, 3),
            _ => (4, 20),
        };
        put32(c, GM + GM_CHARS, c0);
        put32(c, GM + GM_CHARS + 4, c1);
        for i in 0..10u32 {
            put32(
                c,
                GM + GM_CHARS + 4 * i,
                if i == 0 {
                    c0
                } else if i == 1 {
                    c1
                } else {
                    0
                },
            );
            put32(c, GM + GM_CHEAT + 4 * i, 0x7777_0000 + i);
        }
        put32(c, GM + GM_CHARS, c0);
        put32(c, GM + GM_CHARS + 4, c1);
        // Every other run of the five phases: the manager is typed (its block stale).
        if (seed / 5) % 2 == 1 {
            hold_live::<GameModeMan>(c, GM);
        }
    }

    #[test]
    fn gm_handler8_pick_opponents_boundary() {
        fakes::boundary(
            old_gm_handler8_pick_opponents,
            new_gm_handler8_pick_opponents,
            120,
            &b0a8_fixture,
        );
    }

    // --- GMHandler1_v07 (0x0023ac10). --------------------------------------------------------
    // Leaf (no guest calls; boundary_mapped with the kernel map and no skip). The only path is
    // the tail return to `ra`; the incoming `ra` varies with the seed.

    pair_void!(
        old_gm_handler1_v07_0023ac10,
        new_gm_handler1_v07_0023ac10,
        ssx3_ee::s06::f_0023ac10__generated,
        gm_handler1_v07_0023ac10
    );

    #[test]
    fn gm_handler1_v07_0023ac10_boundary() {
        fakes::boundary_mapped(
            old_gm_handler1_v07_0023ac10,
            new_gm_handler1_v07_0023ac10,
            16,
            &|c, seed| {
                let _r = prepare(c, seed, 0x0023_ac10);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// The lead that counts towards harder races is the same time at every rate.
    #[test]
    fn heat_lead_follows_the_rate() {
        let raises = |hz: u32, heat: u32, lead: u32| {
            let mut c = crate::difftest::fresh();
            // The player wins the heat and no rider is left to estimate.
            a760_fixture(&mut c, 20);
            ssx3_game_base::tick::set_for_test(&mut c, hz);
            put32(&mut c, GM + GM_MODE, heat);
            put32(&mut c, STANDINGS, 5000);
            put32(&mut c, STANDINGS + 4, 5000u32.wrapping_add(lead));
            RAISES.set(0);
            a_gm_handler1_on_rider_finished(&mut c);
            RAISES.get()
        };
        for hz in [60u32, 120, 240] {
            for (heat, seconds) in [(1, 10), (2, 5), (3, 3)] {
                let lead = seconds * hz;
                assert_eq!(raises(hz, heat, lead), 0, "{hz} Hz, heat {heat}");
                assert_eq!(raises(hz, heat, lead + 1), 1, "{hz} Hz, heat {heat}");
                // Behind slot 1: the gap wraps, as in the original.
                assert_eq!(
                    raises(hz, heat, 1u32.wrapping_neg()),
                    1,
                    "{hz} Hz, heat {heat}"
                );
            }
        }
    }
}
