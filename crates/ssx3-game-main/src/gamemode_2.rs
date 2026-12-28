//! `gamemode_2` (main loop and game modes), native (`docs/plans/single-loop.md`, cluster n24,
//! list `list-n24-main-gamemode-2`): the race/time handler finish/init callbacks, the handler 8
//! save/load forwarders, the time handler checkpoint callback and the handler 4/6/7 resets.
//!
//! The game-mode manager (`cGameModeMan`, the pointer at `gp-0x480`) and the time, point and
//! multiplayer race handlers are typed state (`ssx3_game_base::gamemode`), reached through
//! `read_*`/`with_*` keyed by address (`GameModeMan_GetInstance` adopts them). The handler vptrs,
//! the world -> game -> race chain (`gp-0x848`) and the standings/out/medal tables
//! (`0x536640`/`0x5366a8`/`0x536730`, executable statics) stay in guest RAM. A `memset` into the
//! manager runs inside a `lend_span`; the handler 8 save/load forwarders open a window on its
//! 0x2c bytes for the stream (`peek_span` to save, `lend_span` to load). A slot or rider index
//! past a typed table (never in the game) keeps its raw word access. Calls
//! into code that is still register-level go through `call_full` by address with whole 64-bit
//! argument lanes (same-unit calls included, so the call logs match the generated bodies').
//! V-table methods use the slot's signed halfword `this` adjustment (`call_virtual`).
//!
//! Deadline arithmetic reads the configured tick rate (`ssx3_game_base::tick::rate`, 60 before
//! the app manager exists) where the generated bodies have `li v1, 60`: the deadline is in game
//! updates, so the same wall time at another rate. The checkpoint callback's seconds conversion
//! uses the PS2 float helpers (`FpuF32`, same `cvt.s.w`/`mul.s`/`cvt.w.s` sequence as the old
//! body) and reads the `1/60` constant from its `gp-0x514c` slot. Loop back edges keep the old
//! `event_due`/`deliver_event_here` checks at the generated loop head addresses; native code
//! charges no cycles. The boundary fixtures run at 60 Hz, so both sides compute the same values.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, the stale
//! argument registers and scratch values the old bodies leave for callees that ignore them, the
//! old `LO`/`HI` leftovers of `mult`, and the incidental registers of void paths (the adapters
//! leave the last callee result untouched). Kernel services: none. No function is held out of
//! `TYPED`.

use crate::abi::{arg64, set_ret};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::events::{deliver_event_here, event_due};
use crate::gamemode::{man_count, set_man_word};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::gamemode::{
    read_game_mode_man, read_mp_race_handler, read_point_handler, read_time_handler,
    with_game_mode_man, with_mp_race_handler, with_point_handler, with_time_handler,
};
use ssx3_game_base::race::{Ai, GameModule, read_rider, with_rider};
use std::ops::Mul;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

/// `func_0012A250(race)`: whether the race is active/finished.
const RACE_ACTIVE: u32 = 0x0012_a250;
/// `func_00122D78(rider)`: the estimated finish time of a rider still racing.
const RIDER_ESTIMATE: u32 = 0x0012_2d78;
/// `GameModeMan_SortByTime(manager, n)` (0x238bf8).
const SORT_BY_TIME: u32 = 0x0023_8bf8;
/// `cBE_getBE()` (0x14dc80).
const BE_GET: u32 = 0x0014_dc80;
/// `cBE_getInterface(be, kind)` (0x14dd58).
const BE_IFACE: u32 = 0x0014_dd58;
/// `cBERaceInterface_GetModeSeconds(race, mode)` (0x1454f8).
const RACE_MODE_SECONDS: u32 = 0x0014_54f8;
/// `cBERaceInterface_GetMedalSeconds(race, mode, medal)` (0x1455d0).
const RACE_MEDAL_SECONDS: u32 = 0x0014_55d0;
/// `cBERaceInterface_GetLimitSeconds(race, mode, medal)` (0x145600).
const RACE_LIMIT_SECONDS: u32 = 0x0014_5600;
/// The race interface's state (`func_00144BE0`, 0x144be0).
const RACE_STATE: u32 = 0x0014_4be0;
/// The race interface's checkpoint result (`func_00145668`, 0x145668).
const RACE_CHECKPOINT: u32 = 0x0014_5668;
/// `func_001195A8(metrix, value)` (0x1195a8).
const METRIX_SET: u32 = 0x0011_95a8;
/// `cBEScoreInterface_GetBestMedal(score, a1, level, mode)` (0x1558f8).
const SCORE_BEST_MEDAL: u32 = 0x0015_58f8;
/// The player interface's slot, rider character and name helpers (0x146e98 / 0x147398 /
/// 0x147410).
const PLAYER_SLOT: u32 = 0x0014_6e98;
const PLAYER_CHAR_ID: u32 = 0x0014_7398;
const PLAYER_NAME: u32 = 0x0014_7410;
/// The race interface's opponent character (`func_00145750`, 0x145750).
const RACE_OPPONENT: u32 = 0x0014_5750;
/// `memset(p, c, n)` (0x416210).
const MEMSET: u32 = 0x0041_6210;

// --- Guest data, globals and layouts. ----------------------------------------------------------

/// `gp - 0x848`: the `sApp` singleton (world) pointer.
const GP_WORLD: i32 = -0x848;
/// `gp - 0x480`: the `cGameModeMan*` singleton pointer.
const GP_GAME_MODE_MAN: i32 = -0x480;
/// `gp - 0x514c`: the `1/60` step constant entry.
const GP_STEP_60: i32 = -0x514c;
/// `D_00535C11`: the quick-race player count (2 = two players).
const QUICK_RACE: u32 = 0x0053_5c11;
/// `D_00535C12`: the current event mode (signed byte).
const EVENT_MODE: u32 = 0x0053_5c12;
/// The standings scratch table `D_00536640`, the out flags `D_005366A8` and the medals
/// `D_00536730` (ten words each).
const STANDINGS: u32 = 0x0053_6640;
const OUT_FLAGS: u32 = 0x0053_66a8;
const MEDALS: u32 = 0x0053_6730;

/// The world -> game -> race chain offsets (`sApp::game` -> `sGame::race`).
const WORLD_GAME: u32 = 0x84;
#[cfg(test)]
const GAME_RACE: u32 = 0x0c;
/// Race fields: race clock (ticks) and the rider pointer array.
#[cfg(test)]
const RACE_CLOCK: u32 = 0x0c;
#[cfg(test)]
const RACE_RIDERS: u32 = 0x28;
/// The rider's primary v-table at `+0x6c0` and its `IsComputer` slot (`+0x48`).
const RIDER_VTABLE: u32 = 0x6c0;
const RIDER_VT_FINISHED: u32 = 0x48;

/// `cGameModeMan` fields by byte offset: the rider arrays (`characters`, `cheat_characters`) the
/// code indexes by slot (`crate::gamemode::man_word`); the rest only for the fixtures.
#[cfg(test)]
const GM_TYPE: u32 = 0x08;
#[cfg(test)]
const GM_COUNT: u32 = 0x10;
const GM_CHARS: u32 = 0x18;
const GM_NAMES: u32 = 0x40;
#[cfg(test)]
const GM_ROUND: u32 = 0x70;
#[cfg(test)]
const GM_DEADLINE: u32 = 0x78;
#[cfg(test)]
const GM_F7C: u32 = 0x7c;
#[cfg(test)]
const GM_F84: u32 = 0x84;
#[cfg(test)]
const GM_F9C: u32 = 0x9c;

/// Time/point handler fields by byte offset (`time_to_beat`/`score_to_beat`, `track_progress`,
/// `current_difficulty`), for the fixtures.
#[cfg(test)]
const HANDLER_TIME_LIMIT: u32 = 0x04;
#[cfg(test)]
const HANDLER_COUNTER: u32 = 0x08;
#[cfg(test)]
const HANDLER_MEDAL: u32 = 0x0a;

/// Handler v-table slots: slot 4 (`+0x20`) and slot 5 (`+0x28`).
const VT_SLOT_4: u32 = 0x20;
const VT_SLOT_5: u32 = 0x28;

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

/// The race pointer `world -> +0x84 -> +0xc` (`GetRace()`), whole lane.
#[inline]
fn race_ptr(c: &mut Cpu) -> u64 {
    let world = gp_load(c, GP_WORLD) as u32;
    let game = rd32(c, world.wrapping_add(WORLD_GAME));
    sx(c.read_object::<GameModule, _>(game, |g| g.ai))
}

/// `Ai.riders[idx_off / 4]` (`idx_off` is the sign-extended `idx << 2` the old body added to
/// the table's address); an index past the table is a state the game never reaches.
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

/// The multiplayer race handler's word at byte offset `off`: a rider's time for an offset inside
/// its table (`time[rider]` at `+4`), else the guest word (an index the game never reaches).
fn mp_race_word(c: &mut Cpu, h: u32, off: u32) -> u32 {
    let i = off.wrapping_sub(4);
    if i.is_multiple_of(4) && i < 0x28 {
        read_mp_race_handler(c, h, |m| m.time[(i / 4) as usize])
    } else {
        c.lw(h.wrapping_add(off)) as u32
    }
}

/// Set the multiplayer race handler's word at byte offset `off` ([`mp_race_word`]).
fn set_mp_race_word(c: &mut Cpu, h: u32, off: u32, v: u32) {
    let i = off.wrapping_sub(4);
    if i.is_multiple_of(4) && i < 0x28 {
        with_mp_race_handler(c, h, |m| m.time[(i / 4) as usize] = v);
    } else {
        c.sw(h.wrapping_add(off), v as u64);
    }
}

/// `memset(at, value, len)` over bytes of a typed object: they are lent to the guest call.
fn memset_lent(c: &mut Cpu, at: u32, value: u64, len: u32) -> R<()> {
    c.lend_span(at, len, |c| {
        call_full(c, MEMSET, [sx(at), value, len as u64, 0, 0, 0, 0, 0])
    })?;
    Ok(())
}

/// The configured game rate in updates per second (the old `li v1, 60`).
#[inline]
fn updates_per_second(c: &mut Cpu) -> u32 {
    ssx3_game_base::tick::rate(c)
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

/// The handler reset's rider seating: clear the ten character slots, ask the player interface
/// for slot 0 twice (the first result selects the slot, the second is forwarded to the character
/// lookup), then store the character at `manager->a18[slot]`.
fn seat_player(c: &mut Cpu, player_full: u64) -> R<()> {
    let gm = gm_ptr(c) as u32;
    memset_lent(c, gm.wrapping_add(GM_CHARS), u64::MAX, 0x28)?;
    let p = call_full(c, PLAYER_SLOT, [player_full, 0, 0, 0, 0, 0, 0, 0])?;
    let second = call_full(c, PLAYER_SLOT, [player_full, 0, 0, 0, 0, 0, 0, 0])?;
    let char_id = call_full(c, PLAYER_CHAR_ID, [player_full, second, 0, 0, 0, 0, 0, 0])?;
    let gm = gm_ptr(c) as u32;
    let slot = (p as u32) << 2;
    set_man_word(c, gm, slot.wrapping_add(GM_CHARS), char_id as u32);
    Ok(())
}

/// The common handler 8 save/load forwarder: call the stream's virtual method at `slot` with
/// `(stream + delta, self, 0x2c)`; `self` is forwarded whole. The window over the handler's
/// bytes is the caller's.
fn gm_handler8_forward(c: &mut Cpu, self_full: u64, stream_full: u64, slot: u32) -> R<()> {
    let stream = stream_full as u32;
    let vt = rd32(c, stream);
    call_virtual(c, vt, slot, stream, &[self_full, 0x2c])?;
    Ok(())
}

// --- GMHandler8_OnRiderFinished (0x0023ae00). --------------------------------------------------

/// `void GMHandler8_OnRiderFinished(self, int idx)` (0x23ae00): store rider `idx`'s finish time
/// (or [`crate::gamemode::out_time`] for a DNF) into `self->times[idx]` and the standings/out tables; when the race is
/// active, estimate the missing finish times of the other riders, copy the times into the
/// standings, sort them by time and clear the winner flag when the medal is not bronze-or-worse
/// (`D_00536730[idx] >= 3`), then mark the manager at `+0x9c`. Returns the live `v0` (1 when the
/// final block ran, 0 when the race was inactive).
pub fn gm_handler8_on_rider_finished(c: &mut Cpu, self_full: u64, idx_full: u64) -> R<u32> {
    let this = self_full as u32;
    let idx_off = sx((idx_full as u32) << 2) as u32;
    let race = race_ptr(c);
    let active = call_full(c, RACE_ACTIVE, [race, 0, 0, 0, 0, 0, 0, 0])?;
    let update = if active == 0 {
        true
    } else {
        let rider = race_rider(c, race as u32, idx_off);
        let object = rider.wrapping_add(RIDER_VTABLE);
        let vt = rd32(c, object);
        let sub_active = call_virtual(c, vt, RIDER_VT_FINISHED, object, &[])?;
        sub_active == 0
    };
    if update {
        let race2 = race_ptr(c) as u32;
        let rider = race_rider(c, race2, idx_off);
        let dnf = read_rider(c, rider, |r| r.did_not_finish);
        if dnf != 0 {
            let time = crate::gamemode::out_time(c);
            set_mp_race_word(c, this, idx_off.wrapping_add(4), time);
            c.sw(STANDINGS.wrapping_add(idx_off), u64::from(time));
            c.sw(OUT_FLAGS.wrapping_add(idx_off), 1);
        } else {
            let finish_rider = race_rider(c, race as u32, idx_off);
            let finish = read_rider(c, finish_rider, |r| r.finish_tick);
            set_mp_race_word(c, this, idx_off.wrapping_add(4), finish as u32);
            c.sw(STANDINGS.wrapping_add(idx_off), (finish as u32) as u64);
            c.sw(OUT_FLAGS.wrapping_add(idx_off), 0);
        }
    }
    let active2 = call_full(c, RACE_ACTIVE, [race, 0, 0, 0, 0, 0, 0, 0])?;
    if active2 == 0 {
        return Ok(0);
    }
    let gm = gm_ptr(c) as u32;
    let bound = sx(man_count(c, gm).wrapping_add(2)) as i32 as i64;
    if bound > 0 {
        let mut i: i64 = 0;
        // `time[i]`, by byte offset in the handler.
        let mut times_off = 4u32;
        let mut standings_ptr = STANDINGS;
        loop {
            let rider = sx(race_rider(c, race as u32, (i as u32) << 2));
            let timer = FpuF32(read_rider(c, rider as u32, |r| r.finish_time.to_bits()));
            let finished = FpuF32::ZERO.le(timer);
            if !finished && (i as u64) != idx_full {
                let estimate = call_full(c, RIDER_ESTIMATE, [rider, 0, 0, 0, 0, 0, 0, 0])?;
                set_mp_race_word(c, this, times_off, estimate as u32);
            }
            let current = mp_race_word(c, this, times_off);
            c.sw(standings_ptr, current as u64);
            i = sx((i as u32).wrapping_add(1)) as i32 as i64;
            times_off = times_off.wrapping_add(4);
            standings_ptr = standings_ptr.wrapping_add(4);
            let gm_now = gm_ptr(c) as u32;
            let limit = sx(man_count(c, gm_now).wrapping_add(2)) as i32 as i64;
            if !(i < limit) {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, 0x0023_af48);
            }
        }
    }
    let gm = gm_ptr(c);
    call_full(c, SORT_BY_TIME, [gm, 10, 0, 0, 0, 0, 0, 0])?;
    let medal = c.lw(MEDALS.wrapping_add(idx_off));
    if !((medal as i64) < 3) {
        let race_after = race_ptr(c) as u32;
        let rider = race_rider(c, race_after, idx_off);
        with_rider(c, rider, |r| r.should_celebrate_at_finish = 0);
    }
    let gm = gm_ptr(c) as u32;
    with_game_mode_man(c, gm, |m| m.are_results_locked = 1);
    Ok(1)
}

// --- GMHandler8_SaveState / LoadState (0x0023b038 / 0x0023b070). -------------------------------

/// `void GMHandler8_SaveState(self, stream)` (0x23b038): stream slot `+8` (`v01`), 0x2c bytes;
/// the stream reads the handler's bytes, written back from the typed object first.
pub fn gm_handler8_save_state(c: &mut Cpu, self_full: u64, stream_full: u64) -> R<()> {
    c.peek_span(self_full as u32, 0x2c, |c| {
        gm_handler8_forward(c, self_full, stream_full, 0x08)
    })
}

/// `void GMHandler8_LoadState(self, stream)` (0x23b070): stream slot `+0x10` (`v02`), 0x2c
/// bytes; the handler's bytes are lent to the stream, which writes them.
pub fn gm_handler8_load_state(c: &mut Cpu, self_full: u64, stream_full: u64) -> R<()> {
    c.lend_span(self_full as u32, 0x2c, |c| {
        gm_handler8_forward(c, self_full, stream_full, 0x10)
    })
}

// --- GMHandler4_Reset (0x0023b268). ------------------------------------------------------------

/// `void GMHandler4_Reset(self)` (0x23b268): a timed event: set the manager's heat/type fields
/// and the level/medal pair for modes 6..8, take the best medal from the score interface into
/// `self + 0xa`, set the handler's time limit (`self + 4`) and the manager deadlines to the
/// medal time in game updates, dispatch the reset slot (`vt + 0x28`), and seat the player.
pub fn gm_handler4_reset(c: &mut Cpu, self_full: u64) -> R<()> {
    let this = self_full as u32;
    let be = call_full(c, BE_GET, [0; 8])?;
    let race = call_full(c, BE_IFACE, [be, 0, 0, 0, 0, 0, 0, 0])?;
    let be2 = call_full(c, BE_GET, [0; 8])?;
    let player = call_full(c, BE_IFACE, [be2, 1, 0, 0, 0, 0, 0, 0])?;
    let be3 = call_full(c, BE_GET, [0; 8])?;
    let score = call_full(c, BE_IFACE, [be3, 8, 0, 0, 0, 0, 0, 0])?;
    let gm = gm_ptr(c) as u32;
    let mode = c.lb(EVENT_MODE);
    with_game_mode_man(c, gm, |m| {
        m.heat_num = 1;
        m.number_ai = 0;
        m.current_game_event = mode as u32 as i32;
        m.sim_ai = 0;
        m.has_point_target = 0;
        let (next, location) = match mode {
            6 => (0, 14),
            7 => (3, 15),
            8 => (4, 16),
            _ => return,
        };
        m.next_location = next;
        m.location = location;
    });
    let gm = gm_ptr(c) as u32;
    let (level_arg, type_arg) = read_game_mode_man(c, gm, |m| {
        (sx(m.location as u32), sx(m.current_game_event as u32))
    });
    let r = call_full(
        c,
        SCORE_BEST_MEDAL,
        [score, 0, level_arg, type_arg, 0, 0, 0, 0],
    )?;
    let level2 = (r as u32).wrapping_sub(1) < 2;
    let level = if level2 {
        2
    } else if r == 3 {
        1
    } else {
        0
    };
    with_time_handler(c, this, |h| h.current_difficulty = level);
    let gm = gm_ptr(c) as u32;
    let mode_arg = read_game_mode_man(c, gm, |m| sx(m.current_game_event as u32));
    let medal_arg = read_time_handler(c, this, |h| h.current_difficulty as i64 as u64);
    let seconds = call_full(
        c,
        RACE_MEDAL_SECONDS,
        [race, mode_arg, medal_arg, 0, 0, 0, 0, 0],
    )?;
    let rate = updates_per_second(c);
    let limit = (seconds as u32).wrapping_mul(rate);
    let gm = gm_ptr(c) as u32;
    with_time_handler(c, this, |h| h.time_to_beat = limit);
    with_game_mode_man(c, gm, |m| {
        m.is_timed_event = 1;
        m.time_limit = limit;
        m.restore_heat = 2;
        m.next_heat = 2;
        m.point_target = limit;
    });
    let vt = rd32(c, this);
    call_virtual(c, vt, VT_SLOT_5, this, &[])?;
    seat_player(c, player)?;
    let gm = gm_ptr(c) as u32;
    with_game_mode_man(c, gm, |m| {
        m.are_results_locked = 0;
        m.unk_80 = 0;
        m.is_event_done = 0;
        m.unk_90 = 0;
        m.unk_94 = 0;
        m.is_last_heat = 0;
    });
    with_time_handler(c, this, |h| h.track_progress = 0);
    Ok(())
}

// --- GMHandler4_OnRiderFinished (0x0023b468). --------------------------------------------------

/// `void GMHandler4_OnRiderFinished(self, int p)` (0x23b468): store rider `p`'s finish tick in
/// the standings; a DNF stores [`crate::gamemode::out_time`] and the out flag, a finish past the handler's time limit
/// clears the rider's flag and stores the out flag 0, otherwise the rider's flag is set and the
/// medal comes from the gold/silver medal times (scaled by the game rate). Leaves the address
/// of the written table entry in `v0`.
pub fn gm_handler4_on_rider_finished(c: &mut Cpu, self_full: u64, idx_full: u64) -> R<u32> {
    let this = self_full as u32;
    let idx_off = sx((idx_full as u32) << 2) as u32;
    let be = call_full(c, BE_GET, [0; 8])?;
    let race_iface = call_full(c, BE_IFACE, [be, 0, 0, 0, 0, 0, 0, 0])?;
    let gm = gm_ptr(c);
    let g = gm as u32;
    let race = race_ptr(c) as u32;
    let rider = race_rider(c, race, idx_off);
    let finish = read_rider(c, rider, |r| r.finish_tick);
    c.sw(STANDINGS.wrapping_add(idx_off), (finish as u32) as u64);
    with_game_mode_man(c, g, |m| m.are_results_locked = 1);
    let race2 = race_ptr(c) as u32;
    let rider2 = race_rider(c, race2, idx_off);
    let dnf = read_rider(c, rider2, |r| r.did_not_finish);
    if dnf != 0 {
        let time = u64::from(crate::gamemode::out_time(c));
        c.sw(STANDINGS.wrapping_add(idx_off), time);
        let race3 = race_ptr(c) as u32;
        let rider3 = race_rider(c, race3, idx_off);
        with_rider(c, rider3, |r| r.should_celebrate_at_finish = 0);
        with_game_mode_man(c, g, |m| m.next_heat = 1);
        c.sw(OUT_FLAGS.wrapping_add(idx_off), 1);
        return Ok(sx(race2.wrapping_add(idx_off)) as u32);
    }
    // Both words sign-extended, compared as unsigned 64-bit values (`sltu` of two `lw`s).
    let limit = read_time_handler(c, this, |h| sx(h.time_to_beat));
    let finish_now = c.lw(STANDINGS.wrapping_add(idx_off));
    if limit < finish_now {
        with_rider(c, rider2, |r| r.should_celebrate_at_finish = 0);
        with_game_mode_man(c, g, |m| m.next_heat = 1);
        c.sw(OUT_FLAGS.wrapping_add(idx_off), 0);
        return Ok(sx(OUT_FLAGS.wrapping_add(idx_off)) as u32);
    }
    with_rider(c, rider2, |r| r.should_celebrate_at_finish = 1);
    let type_arg = with_game_mode_man(c, g, |m| {
        m.is_event_done = 1;
        sx(m.current_game_event as u32)
    });
    let rate = updates_per_second(c);
    let gold_secs = call_full(
        c,
        RACE_MEDAL_SECONDS,
        [race_iface, type_arg, 2, 0, 0, 0, 0, 0],
    )?;
    let gm2 = gm_ptr(c) as u32;
    let gold = sx((gold_secs as u32).wrapping_mul(rate));
    let type_arg2 = read_game_mode_man(c, gm2, |m| sx(m.current_game_event as u32));
    let silver_secs = call_full(
        c,
        RACE_MEDAL_SECONDS,
        [race_iface, type_arg2, 1, 0, 0, 0, 0, 0],
    )?;
    let silver = sx((silver_secs as u32).wrapping_mul(rate));
    let finish_lw = c.lw(STANDINGS.wrapping_add(idx_off));
    let past_gold = gold < finish_lw;
    let past_silver = silver < finish_lw;
    let medal_addr = MEDALS.wrapping_add(idx_off);
    if !past_gold {
        c.sw(medal_addr, 0);
    } else if past_silver {
        c.sw(medal_addr, 2);
    } else {
        c.sw(medal_addr, 1);
    }
    Ok(sx(medal_addr) as u32)
}

// --- GMHandler4_v06 (0x0023b5f8). --------------------------------------------------------------

/// `int GMHandler4_v06(self)` (0x23b5f8): when the race state is 17..21, submit the checkpoint
/// `(event mode, handler medal, handler counter)`, subtract the returned offset from the race
/// clock in seconds (`(int)(clock * 1/60)` through PS2 float arithmetic) and apply it to rider
/// 0's metrix when nonzero, then increment the 16-bit checkpoint counter. Returns 1.
pub fn gm_handler4_v06(c: &mut Cpu, self_full: u64) -> R<u32> {
    let this = self_full as u32;
    let be = call_full(c, BE_GET, [0; 8])?;
    let iface = call_full(c, BE_IFACE, [be, 0, 0, 0, 0, 0, 0, 0])?;
    let state = call_full(c, RACE_STATE, [iface, 0, 0, 0, 0, 0, 0, 0])?;
    let ok = !((state as i64) < 17) && (state as i64) < 22;
    if ok {
        let event_mode = c.lb(EVENT_MODE);
        let (medal, counter) = read_time_handler(c, this, |h| {
            (h.current_difficulty as i64 as u64, h.track_progress as u64)
        });
        let d = call_full(
            c,
            RACE_CHECKPOINT,
            [iface, event_mode, medal, counter, 0, 0, 0, 0],
        )?;
        let world = gp_load(c, GP_WORLD) as u32;
        let step_bits = c.lw(gp_at(c, GP_STEP_60)) as u32;
        let game = rd32(c, world.wrapping_add(WORLD_GAME));
        let race = c.read_object::<GameModule, _>(game, |g| g.ai);
        let raw = c.read_object::<Ai, _>(race, |a| a.event_timer_tick) as u32;
        let secs = FpuF32::from_i32(raw as i32).mul(FpuF32(step_bits)).to_i32() as u32;
        let delta = sx(secs.wrapping_sub(d as u32));
        if d != 0 {
            let rider0 = sx(race_rider(c, race, 0));
            let metrix = sx(read_rider(c, rider0 as u32, |r| r.metrix));
            let _ = call_full(c, METRIX_SET, [metrix, delta as u64, 0, 0, 0, 0, 0, 0])?;
        }
        with_time_handler(c, this, |h| {
            h.track_progress = h.track_progress.wrapping_add(1)
        });
    }
    Ok(1)
}

// --- GMHandler6_Reset (0x0023bb98). -----------------------------------------------------------

/// `void GMHandler6_Reset(self)` (0x23bb98): one round: clear the manager fields, set the
/// deadline to mode 1's time times the game rate, dispatch the reset slot (`vt + 0x20`), then
/// seat both players when `QUICK_RACE == 2` (slots 0 and 1, characters and names) or the player
/// and the race's opponent (four slot queries, opponent at `slot + 1`). Returns the live `v0`:
/// the last name when two players, else `(last slot + 1) * 4`.
pub fn gm_handler6_reset(c: &mut Cpu, self_full: u64) -> R<u64> {
    let this = self_full as u32;
    let be = call_full(c, BE_GET, [0; 8])?;
    let player = call_full(c, BE_IFACE, [be, 1, 0, 0, 0, 0, 0, 0])?;
    let be2 = call_full(c, BE_GET, [0; 8])?;
    let race = call_full(c, BE_IFACE, [be2, 0, 0, 0, 0, 0, 0, 0])?;
    let gm = gm_ptr(c) as u32;
    with_game_mode_man(c, gm, |m| {
        m.next_location = -1;
        m.location = -1;
        m.restore_heat = 1;
        m.heat_num = 1;
        m.number_ai = 1;
        m.sim_ai = 0;
        m.next_heat = 1;
    });
    let seconds = call_full(c, RACE_MODE_SECONDS, [race, 1, 0, 0, 0, 0, 0, 0])?;
    let rate = updates_per_second(c);
    let deadline = (seconds as u32).wrapping_mul(rate);
    let gm = gm_ptr(c) as u32;
    with_game_mode_man(c, gm, |m| {
        m.is_last_heat = 1;
        m.are_results_locked = 0;
        m.point_target = 0;
        m.time_limit = deadline;
        m.unk_80 = 0;
        m.is_event_done = 0;
        m.is_timed_event = 1;
        m.has_point_target = 0;
        m.unk_90 = 0;
        m.unk_94 = 0;
    });
    let vt = rd32(c, this);
    call_virtual(c, vt, VT_SLOT_4, this, &[])?;
    let quick = c.lb(QUICK_RACE);
    if quick == 2 {
        let gm = gm_ptr(c) as u32;
        with_game_mode_man(c, gm, |m| m.number_ai = 0);
        let p0 = call_full(c, PLAYER_SLOT, [player, 0, 0, 0, 0, 0, 0, 0])?;
        let p1 = call_full(c, PLAYER_SLOT, [player, 1, 0, 0, 0, 0, 0, 0])?;
        let off0 = (p0 as u32) << 2;
        let off1 = (p1 as u32) << 2;
        let char0 = call_full(c, PLAYER_CHAR_ID, [player, p0, 0, 0, 0, 0, 0, 0])?;
        let gm = gm_ptr(c) as u32;
        set_man_word(c, gm, off0.wrapping_add(GM_CHARS), char0 as u32);
        let name0 = call_full(c, PLAYER_NAME, [player, p0, 0, 0, 0, 0, 0, 0])?;
        let gm = gm_ptr(c) as u32;
        set_man_word(c, gm, off0.wrapping_add(GM_NAMES), name0 as u32);
        let char1 = call_full(c, PLAYER_CHAR_ID, [player, p1, 0, 0, 0, 0, 0, 0])?;
        let gm = gm_ptr(c) as u32;
        set_man_word(c, gm, off1.wrapping_add(GM_CHARS), char1 as u32);
        let name1 = call_full(c, PLAYER_NAME, [player, p1, 0, 0, 0, 0, 0, 0])?;
        let gm = gm_ptr(c) as u32;
        set_man_word(c, gm, off1.wrapping_add(GM_NAMES), name1 as u32);
        Ok(name1)
    } else {
        let gm = gm_ptr(c) as u32;
        memset_lent(c, gm.wrapping_add(GM_CHARS), u64::MAX, 0x28)?;
        let p0 = call_full(c, PLAYER_SLOT, [player, 0, 0, 0, 0, 0, 0, 0])?;
        let second = call_full(c, PLAYER_SLOT, [player, 0, 0, 0, 0, 0, 0, 0])?;
        let char_id = call_full(c, PLAYER_CHAR_ID, [player, second, 0, 0, 0, 0, 0, 0])?;
        let gm = gm_ptr(c) as u32;
        let off0 = (p0 as u32) << 2;
        set_man_word(c, gm, off0.wrapping_add(GM_CHARS), char_id as u32);
        let p2 = call_full(c, PLAYER_SLOT, [player, 0, 0, 0, 0, 0, 0, 0])?;
        let opponent = call_full(c, RACE_OPPONENT, [race, 0, 0, 0, 0, 0, 0, 0])?;
        let gm = gm_ptr(c) as u32;
        let opp_off = (p2 as u32).wrapping_add(1).wrapping_shl(2);
        set_man_word(c, gm, opp_off.wrapping_add(GM_CHARS), opponent as u32);
        let p4 = call_full(c, PLAYER_SLOT, [player, 0, 0, 0, 0, 0, 0, 0])?;
        let gm = gm_ptr(c) as u32;
        let final_v0 = (p4 as u32).wrapping_add(1).wrapping_shl(2);
        set_man_word(c, gm, final_v0.wrapping_add(GM_NAMES), 0);
        Ok(sx(final_v0))
    }
}

// --- GMHandler7_Reset (0x0023c0d0). -----------------------------------------------------------

/// `void GMHandler7_Reset(self)` (0x23c0d0): a points event: set the manager's heat/type fields
/// and the level/medal pair for modes 9..11, take the best medal into `self + 0xa`, set the
/// target time (`self + 4` and manager `+0x7c`) to the medal time in 1/100 s, the deadline
/// (`manager + 0x78`) to the time limit in game updates, dispatch the reset slot (`vt + 0x20`),
/// and seat the player.
pub fn gm_handler7_reset(c: &mut Cpu, self_full: u64) -> R<()> {
    let this = self_full as u32;
    let be = call_full(c, BE_GET, [0; 8])?;
    let race = call_full(c, BE_IFACE, [be, 0, 0, 0, 0, 0, 0, 0])?;
    let be2 = call_full(c, BE_GET, [0; 8])?;
    let player = call_full(c, BE_IFACE, [be2, 1, 0, 0, 0, 0, 0, 0])?;
    let be3 = call_full(c, BE_GET, [0; 8])?;
    let score = call_full(c, BE_IFACE, [be3, 8, 0, 0, 0, 0, 0, 0])?;
    let gm = gm_ptr(c) as u32;
    let mode = c.lb(EVENT_MODE);
    with_game_mode_man(c, gm, |m| {
        m.heat_num = 1;
        m.number_ai = 0;
        m.current_game_event = mode as u32 as i32;
        m.sim_ai = 0;
        let (next, location) = match mode {
            9 => (5, 14),
            10 => (6, 15),
            11 => (4, 16),
            _ => return,
        };
        m.next_location = next;
        m.location = location;
    });
    let gm = gm_ptr(c) as u32;
    let (level_arg, type_arg) = read_game_mode_man(c, gm, |m| {
        (sx(m.location as u32), sx(m.current_game_event as u32))
    });
    let r = call_full(
        c,
        SCORE_BEST_MEDAL,
        [score, 0, level_arg, type_arg, 0, 0, 0, 0],
    )?;
    let level = if r < 3 {
        2
    } else if r == 3 {
        1
    } else {
        0
    };
    with_point_handler(c, this, |h| h.current_difficulty = level);
    let gm = gm_ptr(c) as u32;
    let mode_arg = read_game_mode_man(c, gm, |m| sx(m.current_game_event as u32));
    let medal_arg = read_point_handler(c, this, |h| h.current_difficulty as i64 as u64);
    let seconds = call_full(
        c,
        RACE_MEDAL_SECONDS,
        [race, mode_arg, medal_arg, 0, 0, 0, 0, 0],
    )?;
    let gm = gm_ptr(c) as u32;
    let target = (seconds as u32).wrapping_mul(100);
    with_point_handler(c, this, |h| h.score_to_beat = target as i32);
    let type_arg2 = with_game_mode_man(c, gm, |m| {
        m.point_target = target;
        sx(m.current_game_event as u32)
    });
    let medal_arg2 = read_point_handler(c, this, |h| h.current_difficulty as i64 as u64);
    let limit_secs = call_full(
        c,
        RACE_LIMIT_SECONDS,
        [race, type_arg2, medal_arg2, 0, 0, 0, 0, 0],
    )?;
    let rate = updates_per_second(c);
    let deadline = (limit_secs as u32).wrapping_mul(rate);
    let gm = gm_ptr(c) as u32;
    with_game_mode_man(c, gm, |m| {
        m.restore_heat = 2;
        m.next_heat = 2;
        m.time_limit = deadline;
    });
    let vt = rd32(c, this);
    call_virtual(c, vt, VT_SLOT_4, this, &[])?;
    seat_player(c, player)?;
    let gm = gm_ptr(c) as u32;
    with_game_mode_man(c, gm, |m| {
        m.has_point_target = 1;
        m.are_results_locked = 0;
        m.unk_80 = 0;
        m.is_event_done = 0;
        m.is_timed_event = 1;
        m.unk_90 = 0;
        m.unk_94 = 0;
        m.is_last_heat = 0;
    });
    with_point_handler(c, this, |h| h.track_progress = 0);
    Ok(())
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u32(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_gm_handler8_on_rider_finished(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = gm_handler8_on_rider_finished(c, arg64(c, 0), arg64(c, 1));
    done_u32(c, ra, r);
}

fn a_gm_handler8_save_state(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = gm_handler8_save_state(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_gm_handler8_load_state(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = gm_handler8_load_state(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_gm_handler4_reset(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = gm_handler4_reset(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_gm_handler4_on_rider_finished(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = gm_handler4_on_rider_finished(c, arg64(c, 0), arg64(c, 1));
    done_u32(c, ra, r);
}

fn a_gm_handler4_v06(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = gm_handler4_v06(c, arg64(c, 0));
    done_u32(c, ra, r);
}

fn a_gm_handler6_reset(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = gm_handler6_reset(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_gm_handler7_reset(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = gm_handler7_reset(c, arg64(c, 0));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0023_ae00,
        a_gm_handler8_on_rider_finished,
        "GMHandler8_OnRiderFinished",
    ),
    (
        0x0023_b038,
        a_gm_handler8_save_state,
        "GMHandler8_SaveState",
    ),
    (
        0x0023_b070,
        a_gm_handler8_load_state,
        "GMHandler8_LoadState",
    ),
    (0x0023_b268, a_gm_handler4_reset, "GMHandler4_Reset"),
    (
        0x0023_b468,
        a_gm_handler4_on_rider_finished,
        "GMHandler4_OnRiderFinished",
    ),
    (0x0023_b5f8, a_gm_handler4_v06, "GMHandler4_v06"),
    (0x0023_bb98, a_gm_handler6_reset, "GMHandler6_Reset"),
    (0x0023_c0d0, a_gm_handler7_reset, "GMHandler7_Reset"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, fill, maybe_stale};
    use crate::difftest::{hold_live, hold_live_at};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, GP, RA, V0};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::gamemode::{GameModeMan, MpRaceHandler, PointHandler, TimeHandler};
    use ssx3_game_base::race::Rider;

    // The offsets of typed fields, to fill the block.
    const RIDER_FINISH_TIMER: u32 = 0x470;
    const RIDER_FINISH_TICK: u32 = 0x478;
    const RIDER_DID_NOT_FINISH: u32 = 0x480;
    const RIDER_FLAG_100: u32 = 0x100;
    const RIDER_METRIX: u32 = 0x790;

    /// This module's gate word and magic (`target/gate/native/n24/gates.tsv`).
    const GATE: u32 = DATA + 0x3480;
    const MAGIC: u32 = 0x5e24_0019;

    /// This module's private fixture range: DATA + 0xd0_0000 .. DATA + 0xd4_0000.
    const F: u32 = DATA + 0xd0_0000;
    const RESULT: u32 = F;
    const CFG: u32 = F + 0x100;
    const SELF: u32 = F + 0x1000;
    const VT: u32 = F + 0x2000;
    const GM: u32 = F + 0x3000;
    const WORLD: u32 = F + 0x4000;
    const GAME: u32 = F + 0x4100;
    const RACE: u32 = F + 0x4200;
    const STREAM: u32 = F + 0x5000;
    const STREAM_VT: u32 = F + 0x5100;
    const RIDERS: u32 = F + 0x8000;
    const IFACE_BASE: u32 = F + 0x1_0000;
    const JOURNAL_OFF: u32 = 0x200;
    const UNWOUND: u32 = 0xdead_0000;
    const RIDER_IS_COMPUTER: u32 = 0x874;

    // Config words (CFG + offset).
    const CFG_UNWIND_AT: u32 = 0x000;
    const CFG_CALL_INDEX: u32 = 0x004;
    const CFG_BE: u32 = 0x008;
    const CFG_IFACE: u32 = 0x010;
    const CFG_SCORE_RET: u32 = 0x060;
    const CFG_MEDAL_SECS: u32 = 0x068;
    const CFG_LIMIT_SECS: u32 = 0x088;
    const CFG_MODE_SECS: u32 = 0x0a8;
    const CFG_STATE: u32 = 0x0b0;
    const CFG_CHECKPOINT_D: u32 = 0x0b8;
    const CFG_RACE_FLAG_SEQ: u32 = 0x0c0;
    const CFG_RACE_FLAG_IDX: u32 = 0x0d0;
    const CFG_ESTIMATE: u32 = 0x0d8;
    const CFG_SORT_RET: u32 = 0x0e0;
    const CFG_SLOT_SEQ: u32 = 0x0e8;
    const CFG_SLOT_IDX: u32 = 0x128;
    const CFG_CHAR_BASE: u32 = 0x130;
    const CFG_NAME_BASE: u32 = 0x138;
    const CFG_OPPONENT_RET: u32 = 0x140;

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

    gated!(fake_race_flag, s00, f_0012a250__generated, |c, n| {
        journal(c, n, &[c.g[A0][0]]);
        let idx = c.bus.read32(CFG + CFG_RACE_FLAG_IDX);
        c.bus.write32(CFG + CFG_RACE_FLAG_IDX, idx.wrapping_add(1));
        c.bus.read64(CFG + CFG_RACE_FLAG_SEQ + 8 * (idx % 2))
    });

    gated!(fake_estimate, s00, f_00122d78__generated, |c, n| {
        journal(c, n, &[c.g[A0][0]]);
        c.bus.read64(CFG + CFG_ESTIMATE)
    });

    gated!(fake_sort_time, s06, f_00238bf8__generated, |c, n| {
        journal(c, n, &[c.g[A0][0], c.g[A1][0]]);
        c.bus.read64(CFG + CFG_SORT_RET)
    });

    gated!(fake_score_best_medal, s01, f_001558f8__generated, |c, n| {
        journal(c, n, &[c.g[A0][0], c.g[A1][0], c.g[A2][0], c.g[A3][0]]);
        c.bus.read64(CFG + CFG_SCORE_RET)
    });

    gated!(fake_mode_seconds, s01, f_001454f8__generated, |c, n| {
        journal(c, n, &[c.g[A0][0], c.g[A1][0]]);
        c.bus.read64(CFG + CFG_MODE_SECS)
    });

    gated!(fake_medal_seconds, s01, f_001455d0__generated, |c, n| {
        journal(c, n, &[c.g[A0][0], c.g[A1][0], c.g[A2][0]]);
        let medal = (c.g[A2][0] as u32) & 3;
        c.bus.read64(CFG + CFG_MEDAL_SECS + 8 * medal)
    });

    gated!(fake_limit_seconds, s01, f_00145600__generated, |c, n| {
        journal(c, n, &[c.g[A0][0], c.g[A1][0], c.g[A2][0]]);
        let medal = ((c.g[A2][0] as u32) & 3).min(3);
        c.bus.read64(CFG + CFG_LIMIT_SECS + 8 * medal)
    });

    gated!(fake_player_slot, s01, f_00146e98__generated, |c, n| {
        journal(c, n, &[c.g[A0][0], c.g[A1][0]]);
        let idx = c.bus.read32(CFG + CFG_SLOT_IDX);
        c.bus.write32(CFG + CFG_SLOT_IDX, idx.wrapping_add(1));
        c.bus.read64(CFG + CFG_SLOT_SEQ + 8 * (idx % 8))
    });

    gated!(fake_player_char_id, s01, f_00147398__generated, |c, n| {
        journal(c, n, &[c.g[A0][0], c.g[A1][0]]);
        c.bus
            .read64(CFG + CFG_CHAR_BASE)
            .wrapping_add(c.g[A1][0].rotate_left(17))
    });

    gated!(fake_player_name, s01, f_00147410__generated, |c, n| {
        journal(c, n, &[c.g[A0][0], c.g[A1][0]]);
        c.bus.read64(CFG + CFG_NAME_BASE) ^ c.g[A1][0].rotate_left(13)
    });

    gated!(fake_race_opponent, s01, f_00145750__generated, |c, n| {
        journal(c, n, &[c.g[A0][0]]);
        c.bus.read64(CFG + CFG_OPPONENT_RET)
    });

    gated!(fake_race_state, s01, f_00144be0__generated, |c, n| {
        journal(c, n, &[c.g[A0][0]]);
        c.bus.read64(CFG + CFG_STATE)
    });

    gated!(fake_checkpoint, s01, f_00145668__generated, |c, n| {
        journal(c, n, &[c.g[A0][0], c.g[A1][0], c.g[A2][0], c.g[A3][0]]);
        c.bus.read64(CFG + CFG_CHECKPOINT_D)
    });

    gated!(fake_metrix, s00, f_001195a8__generated, |c, n| {
        journal(c, n, &[c.g[A0][0], c.g[A1][0]]);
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
                addr_of_mut!(ssx3_ee::s00::OVERRIDE_0012A250),
                fake_race_flag,
                prev_cell(fake_race_flag),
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
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_001558F8),
                fake_score_best_medal,
                prev_cell(fake_score_best_medal),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_001454F8),
                fake_mode_seconds,
                prev_cell(fake_mode_seconds),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_001455D0),
                fake_medal_seconds,
                prev_cell(fake_medal_seconds),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00145600),
                fake_limit_seconds,
                prev_cell(fake_limit_seconds),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00146E98),
                fake_player_slot,
                prev_cell(fake_player_slot),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00147398),
                fake_player_char_id,
                prev_cell(fake_player_char_id),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00147410),
                fake_player_name,
                prev_cell(fake_player_name),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00145750),
                fake_race_opponent,
                prev_cell(fake_race_opponent),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00144BE0),
                fake_race_state,
                prev_cell(fake_race_state),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00145668),
                fake_checkpoint,
                prev_cell(fake_checkpoint),
            );
            hook(
                addr_of_mut!(ssx3_ee::s00::OVERRIDE_001195A8),
                fake_metrix,
                prev_cell(fake_metrix),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[GP][0] = GAME_GP as u64;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write64(RESULT, 0);
        c.bus.write32(CFG + CFG_CALL_INDEX, 0);
        c.bus.write32(CFG + CFG_UNWIND_AT, u32::MAX);
        c.bus.write32(CFG + CFG_RACE_FLAG_IDX, 0);
        c.bus.write32(CFG + CFG_SLOT_IDX, 0);
        arm(c);
        r
    }

    macro_rules! pair {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                let v = c.g[V0][0];
                put64(c, RESULT, v);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
                let v = c.g[V0][0];
                put64(c, RESULT, v);
            }
        };
    }

    /// Write every typed object back and drop it: the typed-only rate tests then read and write
    /// the fixture's blocks raw.
    fn released(c: &mut Cpu) {
        c.flush_objects();
        c.forget_objects(0, u32::MAX);
    }

    fn world_chain(c: &mut Cpu) {
        put32(c, GAME_GP.wrapping_sub(0x848), WORLD);
        put32(c, WORLD + WORLD_GAME, GAME);
        put32(c, GAME + GAME_RACE, RACE);
    }

    fn reset_base(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let mut r = prepare(c, seed, entry);
        world_chain(c);
        put32(c, GAME_GP.wrapping_sub(0x480), GM);
        fill(c, &mut r, GM, 0xa0 / 4);
        fill(c, &mut r, SELF, 0x80 / 4);
        put32(c, SELF, VT);
        let delta = (r.next_u32() % 0x80) as i16 - 0x40;
        put16(c, VT + 0x20, delta as u16);
        put32(c, VT + 0x24, 0x0014_0c68);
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
        r
    }

    // --- GMHandler8_OnRiderFinished (0x23ae00). -----------------------------------------------

    pair!(
        old_gm_handler8_on_rider_finished,
        new_gm_handler8_on_rider_finished,
        ssx3_ee::s06::f_0023ae00__generated,
        a_gm_handler8_on_rider_finished
    );

    fn gm8_finished_fixture(c: &mut Cpu, seed: u32) {
        let mut r = prepare(c, seed, 0x0023_ae00);
        world_chain(c);
        put32(c, GAME_GP.wrapping_sub(0x480), GM);
        fill(c, &mut r, GM, 0xa0 / 4);
        fill(c, &mut r, SELF, 0x80 / 4);
        let vt_rider = VT + 0x80;
        put16(c, vt_rider + RIDER_VT_FINISHED, (-0x6c0i16) as u16);
        put32(c, vt_rider + RIDER_VT_FINISHED + 4, 0x0014_0bc8);
        for i in 0..6u32 {
            let rider = RIDERS + 0x1000 * i;
            put32(c, RACE + RACE_RIDERS + 4 * i, rider);
            put32(c, rider + RIDER_VTABLE, vt_rider);
            put32(
                c,
                rider + RIDER_FINISH_TIMER,
                match (seed + i) % 3 {
                    0 => 0xbf80_0000,
                    1 => 0x0000_0000,
                    _ => 0x3f80_0000,
                },
            );
            put32(c, rider + RIDER_FINISH_TICK, 1000 + 100 * i + seed % 50);
            put32(
                c,
                rider + RIDER_DID_NOT_FINISH,
                if (seed + i) % 2 == 0 { 1 } else { 0 },
            );
            put32(c, rider + RIDER_FLAG_100, 0x1111_1111);
        }
        let idx_low = seed % 3;
        let idx_full = if seed % 4 == 0 {
            (0xdead_beefu64 << 32) | idx_low as u64
        } else {
            idx_low as u64
        };
        let first = [0u64, 1, 0x1_0000_0000][((seed / 3) % 3) as usize];
        let sub_active = ((seed / 9) % 2) == 0;
        let second = [0u64, 1, 0x1_0000_0000][((seed / 18) % 3) as usize];
        put64(c, CFG + CFG_RACE_FLAG_SEQ, first);
        put64(c, CFG + CFG_RACE_FLAG_SEQ + 8, second);
        put64(c, CFG + CFG_ESTIMATE, full64(&mut r));
        put64(c, CFG + CFG_SORT_RET, full64(&mut r));
        let count = match (seed / 54) % 4 {
            0 => u32::MAX - 1,
            1 => 0,
            2 => 1,
            _ => 2,
        };
        put32(c, GM + GM_COUNT, count);
        put32(c, GM + GM_F9C, 0x7777_7777);
        for i in 0..10u32 {
            put32(c, STANDINGS + 4 * i, 0x7777_0000 + i);
            put32(c, OUT_FLAGS + 4 * i, 0x7777_0000 + i);
            put32(
                c,
                MEDALS + 4 * i,
                [0u32, 2, 3, 4, 0xffff_ffff][((seed + i) % 5) as usize],
            );
        }
        put32(
            c,
            RIDERS + 0x1000 * idx_low + RIDER_IS_COMPUTER,
            if sub_active { 0 } else { 1 },
        );
        for i in 0..6u32 {
            hold_live_at::<Rider>(
                c,
                RIDERS + 0x1000 * i,
                &[
                    RIDER_FINISH_TIMER,
                    RIDER_FINISH_TICK,
                    RIDER_DID_NOT_FINISH,
                    RIDER_FLAG_100,
                ],
            );
        }
        if seed % 11 == 0 {
            put32(c, CFG + CFG_UNWIND_AT, ((seed / 11) % 6) as u32);
        }
        c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
        c.g[A1][0] = idx_full;
        maybe_stale::<GameModeMan>(c, &mut r, GM);
        maybe_stale::<MpRaceHandler>(c, &mut r, SELF);
    }

    // Branches: first active check 0 vs nonzero (including high-word-only nonzero); the rider
    // `IsComputer` virtual call through the real leaf 0x140bc8 (slot 0x48, delta -0x6c0)
    // returning 0 vs 1; DNF vs finish-tick store; second active check 0 vs nonzero; loop bound
    // <= 0 (-2), 0, 1 and 2 (empty and 2..4 iterations); each rider's `finishTimer >= 0` skip vs
    // unfinished estimate call; `i == idx` whole-64-bit match vs high-word mismatch; estimate
    // and sort call; medal < 3 signed vs >= 3 (including the negative sentinel) rider-flag
    // clear. Fake-call unwinds are placed on selected seeds. Not reached: event delivery at the
    // loop back edge (events are never due).
    #[test]
    fn gm_handler8_on_rider_finished_boundary() {
        fakes::boundary(
            old_gm_handler8_on_rider_finished,
            new_gm_handler8_on_rider_finished,
            216,
            &gm8_finished_fixture,
        );
    }

    // --- GMHandler8_SaveState / LoadState (0x23b038 / 0x23b070). -------------------------------

    pair!(
        old_gm_handler8_save_state,
        new_gm_handler8_save_state,
        ssx3_ee::s06::f_0023b038__generated,
        a_gm_handler8_save_state
    );

    pair!(
        old_gm_handler8_load_state,
        new_gm_handler8_load_state,
        ssx3_ee::s06::f_0023b070__generated,
        a_gm_handler8_load_state
    );

    fn gm8_stream_fixture(c: &mut Cpu, seed: u32, entry: u32, slot: u32) {
        let mut r = prepare(c, seed, entry);
        fill(c, &mut r, SELF, 0x80 / 4);
        fill(c, &mut r, STREAM, 0x20 / 4);
        put32(c, STREAM, STREAM_VT);
        let delta = match seed % 4 {
            0 => 0u16,
            1 => 0x20,
            2 => (-0x20i16) as u16,
            _ => (r.next_u32() % 0x100) as u16,
        };
        put16(c, STREAM_VT + slot, delta);
        put32(c, STREAM_VT + slot + 4, fakes::FAKE);
        c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
        c.g[A1][0] = high_bits(&mut r, seed + 1) | STREAM as u64;
        maybe_stale::<MpRaceHandler>(c, &mut r, SELF);
    }

    // Branches: straight line. One virtual call through slot +8 (`v01`) on the stream object
    // with whole incoming `self` in a1, 0x2c in a2 and the signed-delta-adjusted stream `this`;
    // the fixture target is the miss-hook stand-in (logs the call and returns a hashed v0 that
    // survives as the live return value). No unwinds are reachable through the stand-in.
    #[test]
    fn gm_handler8_save_state_boundary() {
        fakes::boundary(
            old_gm_handler8_save_state,
            new_gm_handler8_save_state,
            48,
            &|c, seed| gm8_stream_fixture(c, seed, 0x0023_b038, 0x08),
        );
    }

    // Branches: same straight-line call as SaveState but through slot +0x10 (`v02`); same whole
    // `self`, size and adjusted-this checks. No unwinds through the stand-in.
    #[test]
    fn gm_handler8_load_state_boundary() {
        fakes::boundary(
            old_gm_handler8_load_state,
            new_gm_handler8_load_state,
            48,
            &|c, seed| gm8_stream_fixture(c, seed, 0x0023_b070, 0x10),
        );
    }

    // --- GMHandler4_Reset (0x23b268). ---------------------------------------------------------

    pair!(
        old_gm_handler4_reset,
        new_gm_handler4_reset,
        ssx3_ee::s06::f_0023b268__generated,
        a_gm_handler4_reset
    );

    fn gm4_reset_fixture(c: &mut Cpu, seed: u32) {
        let mut r = reset_base(c, seed, 0x0023_b268);
        let delta5 = (r.next_u32() % 0x80) as i16 - 0x40;
        put16(c, VT + 0x28, delta5 as u16);
        put32(c, VT + 0x2c, 0x0014_0c68);
        let mode = [6u8, 7, 8, 9, 5, 10][(seed % 6) as usize];
        put8(c, EVENT_MODE, mode);
        let rvals = [0u64, 1, 2, 3, 4, 0x1_0000_0003, u64::MAX][((seed / 6) % 7) as usize];
        put64(c, CFG + CFG_SCORE_RET, rvals);
        for i in 0..4u32 {
            put64(
                c,
                CFG + CFG_MEDAL_SECS + 8 * i,
                (r.next_u32() % 100_000) as u64 + i as u64,
            );
        }
        let p = (seed / 7) % 10;
        put64(c, CFG + CFG_SLOT_SEQ, p as u64);
        put64(
            c,
            CFG + CFG_SLOT_SEQ + 8,
            high_bits(&mut r, seed) | ((p + 3) % 10) as u64,
        );
        put64(c, CFG + CFG_CHAR_BASE, full64(&mut r));
        if seed % 5 == 0 {
            put32(c, CFG + CFG_UNWIND_AT, ((seed / 5) % 12) as u32);
        }
        c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
        maybe_stale::<GameModeMan>(c, &mut r, GM);
        maybe_stale::<TimeHandler>(c, &mut r, SELF);
    }

    // Branches: three BE_GET/BE_IFACE pairs (kinds 0, 1, 8 with whole lanes); event modes
    // 6/7/8 (level+medal table entries) and 9/5/10 (no entries); score lookup results 0, 1, 2,
    // 3, 4, noncanonical high-word 3 and all-ones (level 2, 1 and none, including whole-64-bit
    // `r == 3`); medal level 0/1/2 forwarded to the medal-seconds lookup; slot-5 virtual call
    // through the real leaf 0x140c68; real memset; two slot-0 queries with distinct results
    // and the character id stored at the first slot; handler counter reset; fake-call unwinds
    // on selected seeds (indices 0..10). Not reached: event delivery (no loops).
    #[test]
    fn gm_handler4_reset_boundary() {
        fakes::boundary(
            old_gm_handler4_reset,
            new_gm_handler4_reset,
            120,
            &gm4_reset_fixture,
        );
    }

    // --- GMHandler4_OnRiderFinished (0x23b468). -----------------------------------------------

    pair!(
        old_gm_handler4_on_rider_finished,
        new_gm_handler4_on_rider_finished,
        ssx3_ee::s06::f_0023b468__generated,
        a_gm_handler4_on_rider_finished
    );

    fn gm4_finished_fixture(c: &mut Cpu, seed: u32) {
        let mut r = prepare(c, seed, 0x0023_b468);
        world_chain(c);
        put32(c, GAME_GP.wrapping_sub(0x480), GM);
        fill(c, &mut r, GM, 0xa0 / 4);
        fill(c, &mut r, SELF, 0x40 / 4);
        put64(
            c,
            CFG + CFG_BE,
            high_bits(&mut r, seed) | (IFACE_BASE + 0x300) as u64,
        );
        put64(
            c,
            CFG + CFG_IFACE,
            high_bits(&mut r, seed + 7) | IFACE_BASE as u64,
        );
        let idx = (seed / 5) % 6;
        let idx_off = idx * 4;
        let case = seed % 5;
        let variation = (seed / 5) % 8;
        let gold_secs = 10 + variation;
        let silver_secs = gold_secs + 5 + variation;
        put64(c, CFG + CFG_MEDAL_SECS + 16, gold_secs as u64);
        put64(c, CFG + CFG_MEDAL_SECS + 8, silver_secs as u64);
        put64(c, CFG + CFG_MEDAL_SECS + 24, 99);
        let gold = gold_secs * 60;
        let silver = silver_secs * 60;
        let rider = RIDERS + 0x1000 * idx;
        let (finish, limit, dnf) = match case {
            0 => (5000 + variation, 5000 + variation + 1000, 0x1234_5678u32),
            1 => {
                let limit = 1000 + variation;
                (limit + 1 + variation, limit, 0)
            }
            2 => {
                let finish = if variation % 3 == 0 {
                    gold
                } else {
                    gold.saturating_sub(variation + 1)
                };
                let limit = if variation % 4 == 0 {
                    finish
                } else {
                    finish + 500
                };
                (finish, limit, 0)
            }
            3 => {
                let finish = if variation % 3 == 0 {
                    silver
                } else {
                    gold + 1 + variation
                };
                (finish, finish + 500, 0)
            }
            _ => (silver + 1 + variation, silver + 1 + variation + 500, 0),
        };
        put32(c, SELF + HANDLER_TIME_LIMIT, limit);
        put32(c, rider + RIDER_FINISH_TICK, finish);
        put32(c, rider + RIDER_DID_NOT_FINISH, dnf);
        put32(c, rider + RIDER_FLAG_100, 0x7777_7777);
        hold_live::<Rider>(c, rider);
        put32(c, RACE + RACE_RIDERS + idx_off, rider);
        for i in 0..10u32 {
            put32(c, STANDINGS + 4 * i, 0x7777_0000 + i);
            put32(c, OUT_FLAGS + 4 * i, 0x7777_0000 + i);
            put32(c, MEDALS + 4 * i, 0x7777_0000 + i);
        }
        put32(c, GM + GM_TYPE, [6u32, 7, 8][(seed % 3) as usize]);
        put32(c, GM + GM_F9C, 0x7777_7777);
        put32(c, GM + GM_ROUND, 0x7777_7777);
        put32(c, GM + GM_F84, 0x7777_7777);
        if seed % 6 == 0 {
            put32(c, CFG + CFG_UNWIND_AT, ((seed / 6) % 4) as u32);
        }
        c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
        c.g[A1][0] = high_bits(&mut r, seed + 1) | idx as u64;
        maybe_stale::<GameModeMan>(c, &mut r, GM);
        maybe_stale::<TimeHandler>(c, &mut r, SELF);
    }

    // Branches: DNF (360000 + out flag 1), over the handler's time limit (out flag 0), gold
    // (including finish == gold and limit == finish), silver (including finish == silver) and
    // bronze, with whole-64-bit limit/finish and gold/silver comparisons; both medal-time
    // lookups with the manager type reloaded after the first call; live v0 = race+4*idx on DNF
    // and the written table address on the other paths; unwinds on selected seeds (indices
    // 0..3). Not reached: event delivery (no loops).
    #[test]
    fn gm_handler4_on_rider_finished_boundary() {
        fakes::boundary(
            old_gm_handler4_on_rider_finished,
            new_gm_handler4_on_rider_finished,
            120,
            &gm4_finished_fixture,
        );
    }

    // --- GMHandler4_v06 (0x23b5f8). -----------------------------------------------------------

    pair!(
        old_gm_handler4_v06,
        new_gm_handler4_v06,
        ssx3_ee::s06::f_0023b5f8__generated,
        a_gm_handler4_v06
    );

    fn gm4_v06_fixture(c: &mut Cpu, seed: u32) {
        let mut r = reset_base(c, seed, 0x0023_b5f8);
        put32(c, GAME_GP.wrapping_sub(0x514c), 0x3c88_8889);
        let state = [16u64, 17, 21, 22, 0, 25, 0x1_0000_0011, u64::MAX][((seed / 5) % 8) as usize];
        put64(c, CFG + CFG_STATE, state);
        let dvals = [
            0u64,
            1,
            0xffff_ffff,
            0x1_0000_0000,
            0xdead_beef_0000_0005,
            42,
        ][((seed / 4) % 6) as usize];
        put64(c, CFG + CFG_CHECKPOINT_D, dvals);
        let ticks =
            [0u32, 1, 59, 60, 61, 100_000, 0x7fff_ffff, 0xffff_ffff][((seed / 3) % 8) as usize];
        put32(c, RACE + RACE_CLOCK, ticks);
        let rider0 = RIDERS;
        let metrix = if seed % 2 == 0 {
            IFACE_BASE + 0x880
        } else {
            0x80ff_1234
        };
        put32(c, rider0 + RIDER_METRIX, metrix);
        hold_live::<Rider>(c, rider0);
        put32(c, RACE + RACE_RIDERS, rider0);
        let mode = [0u8, 6, 7, 8, 9, 200, 255][((seed / 2) % 7) as usize];
        put8(c, EVENT_MODE, mode);
        put16(
            c,
            SELF + HANDLER_MEDAL,
            ((seed as i32 * 37) & 0xffff) as u16,
        );
        put16(
            c,
            SELF + HANDLER_COUNTER,
            if seed % 3 == 0 {
                0xffff
            } else {
                (seed % 500) as u16
            },
        );
        if seed % 7 == 0 {
            put32(c, CFG + CFG_UNWIND_AT, ((seed / 7) % 5) as u32);
        }
        c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
        maybe_stale::<TimeHandler>(c, &mut r, SELF);
    }

    // Branches: race state below 17, inside 17..21, at/above 22 and noncanonical high-word
    // values (ok false vs true); checkpoint result zero vs nonzero including low-word-zero
    // high-word-only values and negative/whole values; PS2 float seconds conversion of signed
    // 32-bit race clocks (0, 1, 59, 60, 61, 100000, max, -1) against the gp-0x514c 1/60 step;
    // sign-extended metrix pointer and counter 16-bit wrap; unwinds on selected seeds. Not
    // reached: event delivery (no loops).
    #[test]
    fn gm_handler4_v06_boundary() {
        fakes::boundary(
            old_gm_handler4_v06,
            new_gm_handler4_v06,
            96,
            &gm4_v06_fixture,
        );
    }

    // --- GMHandler6_Reset (0x23bb98). --------------------------------------------------------

    pair!(
        old_gm_handler6_reset,
        new_gm_handler6_reset,
        ssx3_ee::s06::f_0023bb98__generated,
        a_gm_handler6_reset
    );

    fn gm6_reset_fixture(c: &mut Cpu, seed: u32) {
        let mut r = reset_base(c, seed, 0x0023_bb98);
        let quick = [2u8, 0, 1, 3][(seed % 4) as usize];
        put8(c, QUICK_RACE, quick);
        put64(c, CFG + CFG_MODE_SECS, (r.next_u32() % 1000) as u64);
        put64(
            c,
            CFG + CFG_CHAR_BASE,
            high_bits(&mut r, seed) | ((seed as u64) << 4),
        );
        put64(c, CFG + CFG_NAME_BASE, full64(&mut r));
        put64(c, CFG + CFG_OPPONENT_RET, full64(&mut r));
        for i in 0..8u32 {
            let low = ((seed / 3 + i) % 8) as u64;
            let hi = if i % 2 == 1 {
                high_bits(&mut r, seed + i)
            } else {
                0
            };
            put64(c, CFG + CFG_SLOT_SEQ + 8 * i, hi | low);
        }
        if seed % 7 == 0 {
            put32(c, CFG + CFG_UNWIND_AT, ((seed / 7) % 11) as u32);
        }
        c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
        maybe_stale::<GameModeMan>(c, &mut r, GM);
    }

    // Branches: QUICK_RACE == 2 (two-player: two slot queries, characters and names at both
    // slots) and 0/1/3 (one-player: real memset, four slot-0 queries with distinct results,
    // character at the first slot, opponent at third+1, cleared name at fourth+1); whole high
    // bits on slot results; live v0 = last name (two-player) vs (last slot+1)*4 (one-player);
    // slot-4 virtual call through the real leaf 0x140c68; unwinds on selected seeds in both
    // branches. Not reached: event delivery (no loops).
    #[test]
    fn gm_handler6_reset_boundary() {
        fakes::boundary(
            old_gm_handler6_reset,
            new_gm_handler6_reset,
            180,
            &gm6_reset_fixture,
        );
    }

    // --- GMHandler7_Reset (0x23c0d0). --------------------------------------------------------

    pair!(
        old_gm_handler7_reset,
        new_gm_handler7_reset,
        ssx3_ee::s06::f_0023c0d0__generated,
        a_gm_handler7_reset
    );

    fn gm7_reset_fixture(c: &mut Cpu, seed: u32) {
        let mut r = reset_base(c, seed, 0x0023_c0d0);
        let mode = [9u8, 10, 11, 12, 8, 0, 255][((seed / 3) % 7) as usize];
        put8(c, EVENT_MODE, mode);
        let rvals =
            [0u64, 1, 2, 3, 4, 0x1_0000_0001, 0x1_0000_0003, u64::MAX][((seed / 5) % 8) as usize];
        put64(c, CFG + CFG_SCORE_RET, rvals);
        for i in 0..4u32 {
            put64(
                c,
                CFG + CFG_MEDAL_SECS + 8 * i,
                (r.next_u32() % 1000) as u64,
            );
            put64(
                c,
                CFG + CFG_LIMIT_SECS + 8 * i,
                (r.next_u32() % 10_000) as u64,
            );
        }
        let p = (seed / 7) % 10;
        put64(c, CFG + CFG_SLOT_SEQ, p as u64);
        put64(
            c,
            CFG + CFG_SLOT_SEQ + 8,
            high_bits(&mut r, seed) | ((p + 3) % 10) as u64,
        );
        put64(c, CFG + CFG_CHAR_BASE, full64(&mut r));
        if seed % 7 == 0 {
            put32(c, CFG + CFG_UNWIND_AT, ((seed / 7) % 12) as u32);
        }
        c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
        maybe_stale::<GameModeMan>(c, &mut r, GM);
        maybe_stale::<PointHandler>(c, &mut r, SELF);
    }

    // Branches: event modes 9/10/11 (level+medal entries) and 12/8/0/255 (no entries); score
    // results below 3, 3, above 3, high-word-only 1 and 3, all-ones (whole-64-bit compare;
    // levels 2, 1 and none); target time in 1/100 s for every medal level; limit seconds and
    // deadline; slot-4 virtual call through the real leaf 0x140c68; real memset and two slot-0
    // queries with the character stored at the first slot; fake-call unwinds on selected seeds
    // (indices 0..11). Not reached: event delivery (no loops).
    #[test]
    fn gm_handler7_reset_boundary() {
        fakes::boundary(
            old_gm_handler7_reset,
            new_gm_handler7_reset,
            168,
            &gm7_reset_fixture,
        );
    }

    // --- Rate tests (typed only; boundary runs at 60 Hz). ------------------------------------

    #[test]
    fn gm_handler4_reset_deadline_follows_the_rate() {
        let run = |hz: u32| {
            let mut c = crate::difftest::fresh();
            gm4_reset_fixture(&mut c, 0);
            released(&mut c);
            put32(&mut c, CFG + CFG_UNWIND_AT, u32::MAX);
            ssx3_game_base::tick::set_for_test(&mut c, hz);
            gm_handler4_reset(&mut c, SELF as u64).unwrap();
            c.flush_objects();
            (c.bus.read32(SELF + 4), c.bus.read32(GM + GM_DEADLINE))
        };
        let (limit60, deadline60) = run(60);
        for hz in [120u32, 240] {
            let (limit, deadline) = run(hz);
            assert_eq!(limit, limit60.wrapping_mul(hz / 60));
            assert_eq!(deadline, deadline60.wrapping_mul(hz / 60));
            assert_eq!(deadline, limit);
        }
    }

    /// A rider who is out has 6000 s at every rate; one who finishes keeps the finish tick, also
    /// where it is the same number.
    #[test]
    fn a_rider_who_is_out_has_the_same_seconds_at_every_rate() {
        type Finished = fn(&mut Cpu, u64, u64) -> R<u32>;
        let handlers: [(fn(&mut Cpu, u32), Finished); 2] = [
            (gm4_finished_fixture, gm_handler4_on_rider_finished),
            (gm8_finished_fixture, gm_handler8_on_rider_finished),
        ];
        for (fixture, finished) in handlers {
            for hz in [60u32, 120, 240] {
                for (out, time) in [(1, 6000 * hz), (0, 360_000)] {
                    let mut c = crate::difftest::fresh();
                    fixture(&mut c, 0);
                    released(&mut c);
                    put32(&mut c, CFG + CFG_UNWIND_AT, u32::MAX);
                    ssx3_game_base::tick::set_for_test(&mut c, hz);
                    with_rider(&mut c, RIDERS, |r| {
                        r.did_not_finish = out;
                        r.finish_tick = 360_000;
                    });
                    finished(&mut c, SELF as u64, 0).unwrap();
                    let got = (c.bus.read32(STANDINGS), c.bus.read32(OUT_FLAGS));
                    assert_eq!(got, (time, out as u32), "{hz} Hz");
                }
            }
        }
    }

    #[test]
    fn gm_handler4_on_rider_finished_medal_follows_the_rate() {
        let run = |seed: u32, hz: u32| {
            let mut c = crate::difftest::fresh();
            gm4_finished_fixture(&mut c, seed);
            released(&mut c);
            put32(&mut c, CFG + CFG_UNWIND_AT, u32::MAX);
            let idx = (seed / 5) % 6;
            let k = hz / 60;
            with_rider(&mut c, RIDERS + 0x1000 * idx, |r| {
                r.finish_tick = r.finish_tick.wrapping_mul(k as _)
            });
            let limit = c.bus.read32(SELF + 4);
            put32(&mut c, SELF + 4, limit.wrapping_mul(k));
            ssx3_game_base::tick::set_for_test(&mut c, hz);
            gm_handler4_on_rider_finished(&mut c, SELF as u64, idx as u64).unwrap();
            c.bus.read32(MEDALS + 4 * idx)
        };
        for seed in [2u32, 3, 4, 7, 8, 9] {
            let m60 = run(seed, 60);
            for hz in [120u32, 240] {
                assert_eq!(run(seed, hz), m60, "seed {seed}, {hz} Hz");
            }
        }
    }

    #[test]
    fn gm_handler6_reset_deadline_follows_the_rate() {
        let run = |seed: u32, hz: u32| {
            let mut c = crate::difftest::fresh();
            gm6_reset_fixture(&mut c, seed);
            released(&mut c);
            put32(&mut c, CFG + CFG_UNWIND_AT, u32::MAX);
            ssx3_game_base::tick::set_for_test(&mut c, hz);
            gm_handler6_reset(&mut c, SELF as u64).unwrap();
            c.flush_objects();
            c.bus.read32(GM + GM_DEADLINE)
        };
        for seed in [0u32, 1] {
            let d60 = run(seed, 60);
            for hz in [120u32, 240] {
                assert_eq!(run(seed, hz), d60.wrapping_mul(hz / 60));
            }
        }
    }

    #[test]
    fn gm_handler7_reset_deadline_follows_the_rate() {
        let run = |seed: u32, hz: u32| {
            let mut c = crate::difftest::fresh();
            gm7_reset_fixture(&mut c, seed);
            released(&mut c);
            put32(&mut c, CFG + CFG_UNWIND_AT, u32::MAX);
            ssx3_game_base::tick::set_for_test(&mut c, hz);
            gm_handler7_reset(&mut c, SELF as u64).unwrap();
            c.flush_objects();
            (
                c.bus.read32(GM + GM_DEADLINE),
                c.bus.read32(SELF + 4),
                c.bus.read32(GM + GM_F7C),
            )
        };
        for seed in [0u32, 1, 2] {
            let (d60, target60, gm_target60) = run(seed, 60);
            for hz in [120u32, 240] {
                let (d, target, gm_target) = run(seed, hz);
                assert_eq!(d, d60.wrapping_mul(hz / 60));
                assert_eq!(target, target60);
                assert_eq!(gm_target, gm_target60);
            }
        }
    }
}
