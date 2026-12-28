//! `gamemode` (main loop and game modes), native (`docs/plans/single-loop.md`, cluster n24, list
//! `list-n24-main-gamemode-1`): the game-mode manager destructor, the handler resets and
//! deadline callbacks, the handler thunks, the two standings sorts, the handler start resets,
//! the standings clears, the handler state save/load forwarders and the race result callback.
//!
//! The game-mode manager (`cGameModeMan`, the pointer at `gp-0x480`) and the handlers are typed
//! state (`ssx3_game_base::gamemode`): reached through `read_*`/`with_*` keyed by address, never
//! adopted here (`GameModeMan_GetInstance` adopts them). The handler vptrs, the handler table
//! (`0x536668`) and the standings/order/time tables (`0x536640`/`0x536708`/`0x536730`) stay in
//! guest RAM (executable statics). A `memset` into a typed object runs inside a `lend_span`, and
//! the handler save/load forwarders open a window on the bytes the stream copies (`peek_span` to
//! save, `lend_span` to load). An index the game never reaches past a typed table keeps its raw
//! word access (`man_word`, `big_air_word`). Calls into code that is
//! still register-level go through `call_full` by address with whole 64-bit argument lanes
//! (same-unit calls included, so the call logs match the generated bodies'). V-table methods
//! use the slot's signed halfword `this` adjustment (`call_virtual`).
//!
//! Deadline arithmetic reads the configured tick rate (`ssx3_game_base::tick::rate`, 60 before
//! the app manager exists) where the generated bodies have `li v1, 60`: the deadline is in game
//! updates, so the same wall time at another rate. The boundary fixtures run at 60 Hz, so both
//! sides compute the same value. Loop back edges keep the old `event_due`/`deliver_event_here`
//! checks at the generated loop head addresses; native code charges no cycles.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, the stale
//! argument registers and scratch values the old bodies leave for callees that ignore them
//! (including the incoming high words the generated wrappers discard with `as u32`), the old
//! `LO`/`HI` leftovers of `mult`, and the incidental `v0` of void paths (the adapters leave the
//! last callee result untouched). Kernel services: none. No function is held out of `TYPED`.

use crate::abi::{arg64, ret, set_ret};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::events::{deliver_event_here, event_due};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::gamemode::{
    GameModeMan, read_big_air_handler, read_game_mode_man, read_mp_slope_handler,
    with_big_air_handler, with_game_mode_man, with_mp_slope_handler,
};
use ssx3_game_base::race::{Ai, GameModule};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

/// `operator delete(void*)` (0x317e50).
const DELETE: u32 = 0x0031_7e50;
/// `cBE_getBE()` (0x14dc80).
const BE_GET: u32 = 0x0014_dc80;
/// `cBE_getInterface(be, n)` (0x14dd58).
const BE_IFACE: u32 = 0x0014_dd58;
/// `memset(p, c, n)` (0x416210).
const MEMSET: u32 = 0x0041_6210;
/// `cBERaceInterface_GetModeSeconds(race, mode)` (0x1454f8).
const RACE_MODE_SECONDS: u32 = 0x0014_54f8;
/// `qsort(base, n, size, cmp)` (0x418ef8).
const QSORT: u32 = 0x0041_8ef8;
/// The standings comparators (`GameModeMan_CompareByScore`, `ByTime`, `Standings`).
const COMPARE_BY_SCORE: u32 = 0x0024_5e30;
const COMPARE_BY_TIME: u32 = 0x0024_5e78;
const COMPARE_STANDINGS: u32 = 0x0024_5ec0;
/// The handler callbacks called with the whole incoming handler pointer.
const PICK_OPPONENTS: u32 = 0x0023_9938;
const INIT_STANDINGS: u32 = 0x0023_9aa0;
const SORT_BY_SCORE: u32 = 0x0023_8b70;
/// The player interface's character and name helpers (0x147488 / 0x1474c8).
const PLAYER_CHAR_ID: u32 = 0x0014_7488;
const PLAYER_NAME: u32 = 0x0014_74c8;

// --- Guest data, globals and layouts. ----------------------------------------------------------

/// `gp - 0x480`: the `cGameModeMan*` singleton pointer.
const GP_GAME_MODE_MAN: i32 = -0x480;
/// `gp - 0x484`: the optional extra manager object deleted by the destructor.
const GP_EXTRA_MAN: i32 = -0x484;
/// `gp - 0x848`: the world singleton pointer.
const GP_WORLD: i32 = -0x848;
/// `D_00535C11`: nonzero in a quick race.
const QUICK_RACE: u32 = 0x0053_5c11;
/// The game-mode manager handler table `D_00536668` (ten pointers).
const HANDLER_TABLE: u32 = 0x0053_6668;
/// The standings scratch table `D_00536640`, the sorted order `D_00536708` and the time table
/// `D_00536730`.
const STANDINGS: u32 = 0x0053_6640;
const SORT_ORDER: u32 = 0x0053_6708;
const SORT_TIME: u32 = 0x0053_6730;
/// Standings clear's fourth table (`D_005366A8`, 0x28 bytes) and short table
/// (`D_005366D0`, 0x18 bytes).
const STANDINGS_A8: u32 = 0x0053_66a8;
const STANDINGS_D0: u32 = 0x0053_66d0;

/// `cGameModeMan` fields (`D_004A2C70`) by byte offset: the fixtures write the block with them
/// (`heat_num`, `current_game_event`, `number_ai`, `sim_ai`, `next_heat`, `time_limit`,
/// `is_event_done`); the code reaches the typed fields.
#[cfg(test)]
const GM_MODE: u32 = 0x00;
#[cfg(test)]
const GM_TYPE: u32 = 0x08;
#[cfg(test)]
const GM_COUNT: u32 = 0x10;
#[cfg(test)]
const GM_F14: u32 = 0x14;
/// The two ten-word rider character and cheat-character arrays (`characters`,
/// `cheat_characters`), indexed by byte offset (`man_word`).
const GM_AI_CHARS: u32 = 0x18;
const GM_NAMES: u32 = 0x40;
#[cfg(test)]
const GM_ROUND: u32 = 0x70;
#[cfg(test)]
const GM_DEADLINE: u32 = 0x78;
#[cfg(test)]
const GM_F84: u32 = 0x84;

/// The world -> game -> race chain offsets.
const WORLD_GAME: u32 = 0x84;

/// The handler v-table slot of the `void(void*)` reset callback (`vt + 0x20`/`0x24`).
const VT_RESET_SLOT: u32 = 0x20;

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

/// The size of `cGameModeMan`.
const MAN_SIZE: u32 = 0xa0;

/// The manager's word `i` (byte offset / 4) as the guest holds it.
fn man_get(m: &GameModeMan, i: u32) -> u32 {
    match i {
        0 => m.heat_num as u32,
        1 => m.curr_mode_handler as u32,
        2 => m.current_game_event as u32,
        3 => m.current_game_path as u32,
        4 => m.number_ai as u32,
        5 => m.sim_ai as u32,
        6..=15 => m.characters[(i - 6) as usize] as u32,
        16..=25 => m.cheat_characters[(i - 16) as usize] as u32,
        26 => m.location as u32,
        27 => m.next_location as u32,
        28 => m.next_heat as u32,
        29 => m.restore_heat as u32,
        30 => m.time_limit,
        31 => m.point_target,
        32 => m.unk_80 as u32,
        33 => m.is_event_done as u32,
        34 => m.is_timed_event as u32,
        35 => m.has_point_target as u32,
        36 => m.unk_90 as u32,
        37 => m.unk_94 as u32,
        38 => m.is_last_heat as u32,
        _ => m.are_results_locked as u32,
    }
}

/// Set the manager's word `i` (byte offset / 4).
fn man_set(m: &mut GameModeMan, i: u32, v: u32) {
    let s = v as i32;
    match i {
        0 => m.heat_num = s,
        1 => m.curr_mode_handler = s,
        2 => m.current_game_event = s,
        3 => m.current_game_path = s,
        4 => m.number_ai = s,
        5 => m.sim_ai = s,
        6..=15 => m.characters[(i - 6) as usize] = s,
        16..=25 => m.cheat_characters[(i - 16) as usize] = s,
        26 => m.location = s,
        27 => m.next_location = s,
        28 => m.next_heat = s,
        29 => m.restore_heat = s,
        30 => m.time_limit = v,
        31 => m.point_target = v,
        32 => m.unk_80 = s,
        33 => m.is_event_done = s,
        34 => m.is_timed_event = s,
        35 => m.has_point_target = s,
        36 => m.unk_90 = s,
        37 => m.unk_94 = s,
        38 => m.is_last_heat = s,
        _ => m.are_results_locked = s,
    }
}

/// The manager's word at byte offset `off` (a rider array indexed by a slot or a sort-order
/// entry): the typed field for an aligned offset inside it, else the guest word (an index the
/// game never reaches).
pub(crate) fn man_word(c: &mut Cpu, gm: u32, off: u32) -> u32 {
    if off.is_multiple_of(4) && off < MAN_SIZE {
        read_game_mode_man(c, gm, |m| man_get(m, off / 4))
    } else {
        c.lw(gm.wrapping_add(off)) as u32
    }
}

/// Set the manager's word at byte offset `off` (`man_word`).
pub(crate) fn set_man_word(c: &mut Cpu, gm: u32, off: u32, v: u32) {
    if off.is_multiple_of(4) && off < MAN_SIZE {
        with_game_mode_man(c, gm, |m| man_set(m, off / 4, v));
    } else {
        c.sw(gm.wrapping_add(off), v as u64);
    }
}

/// The manager's rider count (`iNumberAI`).
pub(crate) fn man_count(c: &mut Cpu, gm: u32) -> u32 {
    read_game_mode_man(c, gm, |m| m.number_ai as u32)
}

/// The Big Air handler's word at byte offset `off`: a score for an offset inside its table
/// (`score[heat][rider]` at `+4`), else the guest word (an index the game never reaches).
fn big_air_word(c: &mut Cpu, h: u32, off: u32) -> u32 {
    let i = off.wrapping_sub(4);
    if i.is_multiple_of(4) && i < 0x78 {
        let k = (i / 4) as usize;
        read_big_air_handler(c, h, |b| b.score[k / 10][k % 10])
    } else {
        c.lw(h.wrapping_add(off)) as u32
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

/// The time the game gives a rider who is out: 6000 seconds, in ticks like every finish time
/// (the old 360000 at 60 Hz). A rider who finishes can have the same count at a higher rate, so
/// it goes with the out flag, not with the number.
pub(crate) fn out_time(c: &mut Cpu) -> u32 {
    ssx3_game_base::tick::ticks_from_frames60(c, 360_000)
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

/// The common handler save/load forwarder: call the handler's virtual method at `slot` with
/// `(handler + delta, data_ptr, size)`; `data_ptr` and `handler` are forwarded as the caller's
/// generated body forwards them.
fn gm_handler_forward(
    c: &mut Cpu,
    data_ptr: u64,
    handler_full: u64,
    slot: u32,
    size: u64,
) -> R<()> {
    let handler = handler_full as u32;
    let vt = rd32(c, handler);
    let at = vt.wrapping_add(slot);
    let delta = c.lh(at) as u32;
    let method = c.lw(at.wrapping_add(4)) as u32;
    call_full(
        c,
        method,
        [
            sx(handler.wrapping_add(delta)),
            data_ptr,
            size,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    Ok(())
}

/// Whether the manager has at least one standings entry (`1 < count + 1`, both low words
/// sign-extended for the 64-bit compare, as the old loop entry tests do).
fn gm_any(c: &mut Cpu, gm: u32) -> bool {
    let count = man_count(c, gm);
    (sx(count.wrapping_add(1)) as i64) > 1
}

/// The standings copy loop: `dst[i] = handler word at off + 4 * (i - 1)` for `i = 1..=count`
/// (the Big Air handler `h`), re-reading the manager's count each pass (`gm` points at the
/// manager) and delivering a due event at `head`.
fn gm_copy_loop(c: &mut Cpu, h: u32, mut off: u32, mut dst: u32, gm: u32, head: u32) {
    let mut t1: u64 = 1;
    loop {
        let word = big_air_word(c, h, off);
        t1 = sx((t1 as u32).wrapping_add(1));
        off = off.wrapping_add(4);
        c.sw(dst, word as u64);
        let limit = sx(man_count(c, gm).wrapping_add(1)) as i64;
        let more = (t1 as i64) < limit;
        dst = dst.wrapping_add(4);
        if !more {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, head);
        }
    }
}

/// `GameModeMan_SortByScore(manager, manager->count + 1)`.
fn gm_sort(c: &mut Cpu) -> R<()> {
    let gm = gm_ptr(c);
    let count = man_count(c, gm);
    call_full(
        c,
        SORT_BY_SCORE,
        [sx(gm), sx(count.wrapping_add(1)), 0, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

/// `self->vt[4](self)` (slot `+0x20`), with the signed halfword `this` delta.
fn reset_vcall(c: &mut Cpu, self_full: u64) -> R<u64> {
    let self_low = self_full as u32;
    let vt = rd32(c, self_low);
    call_virtual(c, vt, VT_RESET_SLOT, self_low, &[])
}

// --- GameModeMan_Destroy (0x002380e8). ---------------------------------------------------------

/// `void GameModeMan_Destroy()` (0x2380e8): delete the ten handler objects (non-null entries of
/// `D_00536668` through their v-table slot `+8` with flags 3), then delete the optional extra
/// manager at `gp-0x484` and clear its pointer.
pub fn game_mode_man_destroy(c: &mut Cpu) -> R<()> {
    for i in 0..10u32 {
        let obj = rd32(c, HANDLER_TABLE.wrapping_add(4 * i));
        if obj != 0 {
            let vt = rd32(c, obj);
            call_virtual(c, vt, 0x08, obj, &[3])?;
        }
        if i != 9 && event_due(c) {
            deliver_event_here(c, 0x0023_8108);
        }
    }
    let extra = read_gp32(c, GP_EXTRA_MAN);
    if extra != 0 {
        call_full(c, DELETE, [sx(extra), 3, 0, 0, 0, 0, 0, 0])?;
    }
    let slot = gp_at(c, GP_EXTRA_MAN);
    c.sw(slot, 0);
    Ok(())
}

// --- GMHandler0_Reset (0x00238e20). ------------------------------------------------------------

/// Round 0/1 of the handler reset: clear the times and standings, pick opponents when asked,
/// copy the round-3 times, sort, write the two front riders' characters and the round-1 times,
/// sort again and clear the pick flag.
fn gm0_round1(c: &mut Cpu, self_full: u64) -> R<()> {
    let self_low = self_full as u32;
    let g = gm_ptr(c);
    let pick = with_game_mode_man(c, g, |m| {
        m.sim_ai = 5;
        m.next_location = -1;
        m.heat_num = 1;
        m.next_heat = 1;
        m.restore_heat = 1;
        m.number_ai = 5;
        m.is_timed_event = 1;
        m.unk_90 = 0;
        m.are_results_locked = 0;
        m.is_last_heat = 0;
        m.unk_80 = 0;
        m.is_event_done == 1
    });
    with_big_air_handler(c, self_low, |h| {
        h.score[0][0] = 0;
        h.score[1][0] = 0;
        h.score[2][0] = 0;
    });

    if pick {
        memset_lent(c, self_low.wrapping_add(4), 0, 0x78)?;
        reset_vcall(c, self_full)?;
        call_full(c, PICK_OPPONENTS, [self_full, 0, 0, 0, 0, 0, 0, 0])?;
        call_full(c, INIT_STANDINGS, [self_full, 0, 0, 0, 0, 0, 0, 0])?;
    }

    let gm = gm_ptr(c);
    c.sw(STANDINGS, 0);
    if gm_any(c, gm) {
        gm_copy_loop(
            c,
            self_low,
            0x58,
            STANDINGS.wrapping_add(4),
            gm,
            0x0023_9030,
        );
    }
    gm_sort(c)?;

    let gm2 = gm_ptr(c);
    let world = read_gp32(c, GP_WORLD);
    let game = rd32(c, world.wrapping_add(WORLD_GAME));
    let race = c.read_object::<GameModule, _>(game, |g| g.ai);
    let order0 = rd32(c, SORT_ORDER);
    let char0 = man_word(c, gm2, GM_AI_CHARS.wrapping_add(order0.wrapping_shl(2)));
    c.object::<Ai>(race).podium_actors[0] = char0;
    let order1 = rd32(c, SORT_ORDER.wrapping_add(4));
    let char1 = man_word(c, gm2, GM_AI_CHARS.wrapping_add(order1.wrapping_shl(2)));
    let game2 = rd32(c, world.wrapping_add(WORLD_GAME));
    let race2 = c.read_object::<GameModule, _>(game2, |g| g.ai);
    c.object::<Ai>(race2).podium_actors[1] = char1;

    if gm_any(c, gm2) {
        gm_copy_loop(c, self_low, 8, STANDINGS.wrapping_add(4), gm2, 0x0023_90d8);
    }
    gm_sort(c)?;
    let gm3 = gm_ptr(c);
    with_game_mode_man(c, gm3, |m| m.is_event_done = 0);
    Ok(())
}

/// Round 2 of the handler reset: standings become the sum of the round-1 and round-2 times.
fn gm0_round2(c: &mut Cpu, self_low: u32) -> R<()> {
    let gm = gm_ptr(c);
    with_game_mode_man(c, gm, |m| {
        m.are_results_locked = 0;
        m.restore_heat = 1;
        m.next_heat = 1;
        m.is_last_heat = 0;
    });
    c.sw(STANDINGS, 0);
    if gm_any(c, gm) {
        // `score[0][1..]` and `score[1][1..]`, by byte offset in the handler.
        let mut off = 8u32;
        let mut a1 = STANDINGS.wrapping_add(4);
        let mut t1: u64 = 1;
        loop {
            let v0 = big_air_word(c, self_low, off.wrapping_add(0x28));
            t1 = sx((t1 as u32).wrapping_add(1));
            let v1 = big_air_word(c, self_low, off);
            off = off.wrapping_add(4);
            c.sw(a1, v0.wrapping_add(v1) as u64);
            let limit = sx(man_count(c, gm).wrapping_add(1)) as i64;
            let more = (t1 as i64) < limit;
            a1 = a1.wrapping_add(4);
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, 0x0023_9158);
            }
        }
    }
    gm_sort(c)
}

/// Round 3 of the handler reset: the final standings from the round-3 times.
fn gm0_round3(c: &mut Cpu, self_low: u32) -> R<()> {
    let gm = gm_ptr(c);
    with_game_mode_man(c, gm, |m| {
        m.restore_heat = 3;
        m.is_timed_event = 1;
        m.is_last_heat = 1;
        m.next_heat = 3;
        m.are_results_locked = 0;
        m.is_event_done = 0;
    });
    c.sw(STANDINGS, 0);
    if gm_any(c, gm) {
        gm_copy_loop(
            c,
            self_low,
            0x58,
            STANDINGS.wrapping_add(4),
            gm,
            0x0023_91e0,
        );
    }
    gm_sort(c)
}

/// `void GMHandler0_Reset(GMHandler0* self)` (0x238e20): in a quick race, reset the opponent
/// count and time tables and re-seat the handler; set the deadline to the mode time times the
/// tick rate; then start round 0/1, 2 or 3, filling the standings and sorting them by score.
pub fn gm_handler0_reset(c: &mut Cpu, self_full: u64) -> R<()> {
    let self_low = self_full as u32;
    let be = call_full(c, BE_GET, [0; 8])?;
    let race = call_full(c, BE_IFACE, [be, 0, 0, 0, 0, 0, 0, 0])?;

    let gm = gm_ptr(c);
    with_game_mode_man(c, gm, |m| {
        m.has_point_target = 0;
        m.point_target = 0;
    });
    let quick = c.lb(QUICK_RACE) as i8;
    if quick != 0 {
        let gm = gm_ptr(c);
        with_game_mode_man(c, gm, |m| {
            let ty = m.current_game_event;
            m.number_ai = 5;
            m.sim_ai = if ty == 1 { 4 } else { 5 };
            m.next_location = -1;
            m.unk_90 = 0;
            m.unk_94 = if ty == 1 { 1 } else { 0 };
        });
        memset_lent(c, self_low.wrapping_add(4), 0, 0x78)?;
        reset_vcall(c, self_full)?;
        let gm = gm_ptr(c);
        let pick = read_game_mode_man(c, gm, |m| m.is_event_done) == 1;
        if pick {
            call_full(c, PICK_OPPONENTS, [self_full, 0, 0, 0, 0, 0, 0, 0])?;
        }
        let gm = gm_ptr(c);
        with_game_mode_man(c, gm, |m| {
            m.restore_heat = 3;
            m.next_heat = 3;
        });
        call_full(c, INIT_STANDINGS, [self_full, 0, 0, 0, 0, 0, 0, 0])?;
    }

    let gm = gm_ptr(c);
    let mode = read_game_mode_man(c, gm, |m| sx(m.heat_num as u32));
    let seconds = call_full(c, RACE_MODE_SECONDS, [race, mode, 0, 0, 0, 0, 0, 0])?;
    let rate = updates_per_second(c);
    let deadline = (seconds as u32).wrapping_mul(rate);
    let gm = gm_ptr(c);
    let round = with_game_mode_man(c, gm, |m| {
        let ty = m.current_game_event;
        m.time_limit = deadline;
        m.unk_94 = if ty == 2 { 0 } else { 1 };
        let round = m.next_heat;
        m.heat_num = round;
        round as i64
    });
    if round == 2 {
        gm0_round2(c, self_low)?;
    } else if round < 3 {
        if round >= 0 {
            gm0_round1(c, self_full)?;
        }
    } else if round == 3 {
        gm0_round3(c, self_low)?;
    }
    Ok(())
}

// --- GMHandler0_v06 (0x002398e8). --------------------------------------------------------------

/// `int GMHandler0_v06(GMHandler0* self, int player, int seconds)` (0x2398e8): when the manager
/// type is 1, extend the deadline (`manager + 0x78`) by `seconds * rate` and return 0 while it
/// is still before the AI update counter (`world -> +0x84 -> +0xc -> +0x8`), else 1; any other
/// manager type returns 1 without touching the deadline.
pub fn gm_handler0_v06(c: &mut Cpu, seconds_full: u64) -> u32 {
    let gm = gm_ptr(c);
    let (ty, deadline) = read_game_mode_man(c, gm, |m| (m.current_game_event, m.time_limit));
    if ty != 1 {
        return 1;
    }
    let world = read_gp32(c, GP_WORLD);
    let rate = updates_per_second(c);
    let delta = (seconds_full as u32).wrapping_mul(rate);
    let game = rd32(c, world.wrapping_add(WORLD_GAME));
    let race = c.read_object::<GameModule, _>(game, |g| g.ai);
    let new_deadline = deadline.wrapping_add(delta);
    let limit = c.read_object::<Ai, _>(race, |a| a.tick) as u32;
    with_game_mode_man(c, gm, |m| m.time_limit = new_deadline);
    if new_deadline < limit { 0 } else { 1 }
}

// --- GameModeMan_HandlerV06 / V07 / V09 (0x00238510 / 0x00238550 / 0x00238590). --------------

/// The common `GameModeMan_HandlerV*` thunk: index the handler table by the manager's
/// `curr_mode_handler`, read the handler's v-table and call the slot at `slot` with the adjusted
/// handler and the incoming `a1`/`a2` lanes.
fn game_mode_handler(c: &mut Cpu, self_full: u64, a1: u64, a2: u64, slot: u32) -> R<u64> {
    let self_low = self_full as u32;
    let mode = read_game_mode_man(c, self_low, |m| m.curr_mode_handler as u32);
    let slot_addr = HANDLER_TABLE.wrapping_add(mode.wrapping_shl(2));
    let obj = rd32(c, slot_addr);
    let vt = rd32(c, obj);
    call_virtual(c, vt, slot, obj, &[a1, a2])
}

/// `int GameModeMan_HandlerV06(self, a, b)` (0x238510): v-table slot `+0x30`.
pub fn game_mode_man_handler_v06(c: &mut Cpu, self_full: u64, a1: u64, a2: u64) -> R<u64> {
    game_mode_handler(c, self_full, a1, a2, 0x30)
}

/// `void GameModeMan_HandlerV07(self, a, b)` (0x238550): v-table slot `+0x38`.
pub fn game_mode_man_handler_v07(c: &mut Cpu, self_full: u64, a1: u64, a2: u64) -> R<u64> {
    game_mode_handler(c, self_full, a1, a2, 0x38)
}

/// `void GameModeMan_HandlerV09(self, a, b)` (0x238590): v-table slot `+0x48`.
pub fn game_mode_man_handler_v09(c: &mut Cpu, self_full: u64, a1: u64, a2: u64) -> R<u64> {
    game_mode_handler(c, self_full, a1, a2, 0x48)
}

// --- GameModeMan_SortByScore / SortByTime (0x00238b70 / 0x00238bf8). --------------------------

/// The shared standings sort: initialise the ten order and time entries to 0..9, then call
/// `qsort(order, count, 4, cmp)` and `qsort(time, count, 4, CompareStandings)`. The count is
/// forwarded as the whole incoming `a1`.
fn game_mode_man_sort(c: &mut Cpu, count_full: u64, compare: u32, head: u32) -> R<()> {
    for i in 0..10u32 {
        c.sw(SORT_TIME.wrapping_add(4 * i), i as u64);
        c.sw(SORT_ORDER.wrapping_add(4 * i), i as u64);
        if i != 9 && event_due(c) {
            deliver_event_here(c, head);
        }
    }
    call_full(
        c,
        QSORT,
        [SORT_ORDER as u64, count_full, 4, compare as u64, 0, 0, 0, 0],
    )?;
    call_full(
        c,
        QSORT,
        [
            SORT_TIME as u64,
            count_full,
            4,
            COMPARE_STANDINGS as u64,
            0,
            0,
            0,
            0,
        ],
    )?;
    Ok(())
}

/// `void GameModeMan_SortByScore(self, n)` (0x238b70): sort the order table by score, then the
/// time table by standings, both with size 4.
pub fn game_mode_man_sort_by_score(c: &mut Cpu, count_full: u64) -> R<()> {
    game_mode_man_sort(c, count_full, COMPARE_BY_SCORE, 0x0023_8b98)
}

/// `void GameModeMan_SortByTime(self, n)` (0x238bf8): sort the order table by time, then the
/// time table by standings.
pub fn game_mode_man_sort_by_time(c: &mut Cpu, count_full: u64) -> R<()> {
    game_mode_man_sort(c, count_full, COMPARE_BY_TIME, 0x0023_8c20)
}

// --- GMHandler_Start (0x00238c80). -------------------------------------------------------------

/// `void GMHandler_Start(self)` (0x238c80): reset the manager fields and its two ten-word
/// tables, then dispatch the handler's entry slot (`vt + 0x28`) with the adjusted `this`.
pub fn gm_handler_start(c: &mut Cpu, self_full: u64) -> R<()> {
    let self_low = self_full as u32;
    let gm = gm_ptr(c);
    with_game_mode_man(c, gm, |m| {
        m.is_event_done = 1;
        m.current_game_event = -1;
        m.curr_mode_handler = -1;
        m.location = -1;
        m.next_location = -1;
        m.is_last_heat = 0;
        m.heat_num = 0;
        m.next_heat = 0;
        m.restore_heat = 0;
        m.number_ai = 0;
        m.sim_ai = 0;
        m.time_limit = 0;
        m.point_target = 0;
        m.unk_80 = 0;
        m.is_timed_event = 0;
        m.has_point_target = 0;
        m.unk_90 = 0;
        m.unk_94 = 0;
    });
    memset_lent(c, gm.wrapping_add(GM_AI_CHARS), 0, 0x28)?;
    let gm = gm_ptr(c);
    memset_lent(c, gm.wrapping_add(GM_NAMES), 0, 0x28)?;
    let vt = rd32(c, self_low);
    call_virtual(c, vt, 0x28, self_low, &[])?;
    Ok(())
}

// --- GMHandler_ClearStandings / ClearStandings2 (0x00238d30 / 0x00238da8). --------------------

/// The shared standings clear: five `memset` calls over the time table (`0x536730`, byte 9),
/// order table (`0x536708`, 0), standings (`0x536640`, `third`), `0x5366a8` (0) and `0x5366d0`
/// (0, 0x18 bytes).
fn clear_standings_tables(c: &mut Cpu, third: u64) -> R<()> {
    call_full(c, MEMSET, [SORT_TIME as u64, 9, 0x28, 0, 0, 0, 0, 0])?;
    call_full(c, MEMSET, [SORT_ORDER as u64, 0, 0x28, 0, 0, 0, 0, 0])?;
    call_full(c, MEMSET, [STANDINGS as u64, third, 0x28, 0, 0, 0, 0, 0])?;
    call_full(c, MEMSET, [STANDINGS_A8 as u64, 0, 0x28, 0, 0, 0, 0, 0])?;
    call_full(c, MEMSET, [STANDINGS_D0 as u64, 0, 0x18, 0, 0, 0, 0, 0])?;
    Ok(())
}

/// `void GMHandler_ClearStandings()` (0x238d30): clear the five standing tables, the standings
/// table filled with 0.
pub fn gm_handler_clear_standings(c: &mut Cpu) -> R<()> {
    clear_standings_tables(c, 0)
}

/// `void GMHandler_ClearStandings2()` (0x238da8): same, but the standings table is filled with
/// 9.
pub fn gm_handler_clear_standings2(c: &mut Cpu) -> R<()> {
    clear_standings_tables(c, 9)
}

// --- GMHandler0_v09 (0x00239ce0). --------------------------------------------------------------

/// `int GMHandler0_v09(self, int col, int row)` (0x239ce0): return 0 when the manager's heat
/// (`heat_num`, sign-extended) is below the whole 64-bit `row`; otherwise return
/// `score[row][col]` (the word at `self + row*0x28 + col*4 + 4`).
pub fn gm_handler0_v09(c: &mut Cpu, self_full: u64, col_full: u64, row_full: u64) -> i32 {
    let gm = gm_ptr(c);
    let count = read_game_mode_man(c, gm, |m| m.heat_num) as i64;
    if count < (row_full as i64) {
        return 0;
    }
    let row = row_full as u32;
    let col = col_full as u32;
    let offset = row.wrapping_mul(0x28).wrapping_add(col.wrapping_shl(2));
    big_air_word(c, self_full as u32, offset.wrapping_add(4)) as i32
}

// --- Game-mode save/load forwarders (0x00239d18 / 0x00239d50 / 0x0023ac18 / 0x0023ac50). ------

/// `void GMHandler0_SaveState(self, handler)` (0x239d18, `cGMBigAirHandler::writeToReplayFrame`):
/// call the stream's save slot (`+8`) with `(stream + delta, self + 4, 0xa0)`. The stream reads
/// the 0xa0 bytes through the pointer (past the handler's 0x7c, as the old body does): they are
/// written back from the typed objects first.
pub fn gm_handler0_save_state(c: &mut Cpu, self_full: u64, handler_full: u64) -> R<()> {
    let at = (self_full as u32).wrapping_add(4);
    c.peek_span(at, 0xa0, |c| {
        gm_handler_forward(c, sx(at), handler_full, 0x08, 0xa0)
    })
}

/// `void GMHandler0_LoadState(self, handler)` (0x239d50): call the stream's load slot (`+0x10`)
/// with `(stream + delta, self + 4, 0xa0)`; the bytes it writes are lent to it.
pub fn gm_handler0_load_state(c: &mut Cpu, self_full: u64, handler_full: u64) -> R<()> {
    let at = (self_full as u32).wrapping_add(4);
    c.lend_span(at, 0xa0, |c| {
        gm_handler_forward(c, sx(at), handler_full, 0x10, 0xa0)
    })
}

/// `void GMHandler1_SaveState(self, handler)` (0x23ac18): call the stream's save slot with
/// `(stream + delta, self, 0xd0)`; the whole incoming `self` lane is forwarded and the race
/// handler's bytes are written back for the stream to read.
pub fn gm_handler1_save_state(c: &mut Cpu, self_full: u64, handler_full: u64) -> R<()> {
    c.peek_span(self_full as u32, 0xd0, |c| {
        gm_handler_forward(c, self_full, handler_full, 0x08, 0xd0)
    })
}

/// `void GMHandler1_LoadState(self, handler)` (0x23ac50): call the stream's load slot with
/// `(stream + delta, self, 0xd0)`; the whole incoming `self` lane is forwarded and the bytes the
/// stream writes are lent to it.
pub fn gm_handler1_load_state(c: &mut Cpu, self_full: u64, handler_full: u64) -> R<()> {
    c.lend_span(self_full as u32, 0xd0, |c| {
        gm_handler_forward(c, self_full, handler_full, 0x10, 0xd0)
    })
}

// --- GMHandler9_Reset (0x00239d88). ------------------------------------------------------------

/// `void GMHandler9_Reset(self)` (0x239d88): reset the manager's race fields, seat the race and
/// player interfaces, set the deadline to mode 3's time times the tick rate, clear the rider
/// arrays, dispatch the handler's reset slot (`vt + 0x20`) and copy the two characters and names
/// of both player slots; finally clear the handler's two halfword flags at `+4` and `+6`.
pub fn gm_handler9_reset(c: &mut Cpu, self_full: u64) -> R<()> {
    let self_low = self_full as u32;
    let be = call_full(c, BE_GET, [0; 8])?;
    let race = call_full(c, BE_IFACE, [be, 0, 0, 0, 0, 0, 0, 0])?;
    let be2 = call_full(c, BE_GET, [0; 8])?;
    let player = call_full(c, BE_IFACE, [be2, 1, 0, 0, 0, 0, 0, 0])?;

    let gm = gm_ptr(c);
    with_game_mode_man(c, gm, |m| {
        m.next_location = -1;
        m.location = -1;
        m.is_timed_event = 1;
        m.restore_heat = 3;
        m.is_last_heat = 1;
        m.heat_num = 3;
        m.next_heat = 3;
        m.unk_80 = 0;
        m.is_event_done = 0;
        m.unk_94 = 0;
        m.unk_90 = 0;
        m.are_results_locked = 0;
        m.number_ai = 0;
        m.sim_ai = 0;
    });

    let seconds = call_full(c, RACE_MODE_SECONDS, [race, 3, 0, 0, 0, 0, 0, 0])?;
    let rate = updates_per_second(c);
    let deadline = (seconds as u32).wrapping_mul(rate);
    let gm = gm_ptr(c);
    with_game_mode_man(c, gm, |m| {
        m.point_target = 0;
        m.has_point_target = 0;
        m.time_limit = deadline;
    });
    memset_lent(c, gm.wrapping_add(GM_AI_CHARS), u64::MAX, 0x28)?;

    let vt = rd32(c, self_low);
    call_virtual(c, vt, VT_RESET_SLOT, self_low, &[])?;

    let char0 = call_full(c, PLAYER_CHAR_ID, [player, 0, 0, 0, 0, 0, 0, 0])?;
    let gm = gm_ptr(c);
    with_game_mode_man(c, gm, |m| m.characters[0] = char0 as i32);
    let char1 = call_full(c, PLAYER_CHAR_ID, [player, 1, 0, 0, 0, 0, 0, 0])?;
    let gm = gm_ptr(c);
    with_game_mode_man(c, gm, |m| m.characters[1] = char1 as i32);
    let name0 = call_full(c, PLAYER_NAME, [player, 0, 0, 0, 0, 0, 0, 0])?;
    let gm = gm_ptr(c);
    with_game_mode_man(c, gm, |m| m.cheat_characters[0] = name0 as i32);
    let name1 = call_full(c, PLAYER_NAME, [player, 1, 0, 0, 0, 0, 0, 0])?;
    let gm = gm_ptr(c);
    with_game_mode_man(c, gm, |m| m.cheat_characters[1] = name1 as i32);
    with_mp_slope_handler(c, self_low, |h| h.last_checkpoint_hit = [0, 0]);
    Ok(())
}

// --- GMHandler9_v06 (0x0023a070). --------------------------------------------------------------

/// `int GMHandler9_v06(self, int player, int other)` (0x23a070): bump the 16-bit score of
/// `player` (whole 64-bit test for player 0), return 0 unless it is now strictly greater than
/// the other player's signed 16-bit score; if the manager type is 1 and the deadline is past
/// the race limit (or equal), return 1 without extending, otherwise extend the deadline by
/// `other * rate` and return 1.
pub fn gm_handler9_v06(c: &mut Cpu, self_full: u64, player_full: u64, other_full: u64) -> u32 {
    let self_low = self_full as u32;
    // `last_checkpoint_hit[player]`: the halfword at `self + 4 + player * 2`; a player whose
    // halfword lies outside the pair (never in the game) keeps the raw access.
    let mine_off = (player_full as u32).wrapping_shl(1);
    let other = if player_full == 0 { 1 } else { 0 };
    let (mine_score, other_score) = if mine_off < 4 {
        let mine = (mine_off / 2) as usize;
        with_mp_slope_handler(c, self_low, |h| {
            let new = h.last_checkpoint_hit[mine].wrapping_add(1);
            h.last_checkpoint_hit[mine] = new;
            (new, h.last_checkpoint_hit[other])
        })
    } else {
        let at = self_low.wrapping_add(4).wrapping_add(mine_off);
        let new = (c.lhu(at) as u16).wrapping_add(1);
        c.sh(at, new as u64);
        let theirs = read_mp_slope_handler(c, self_low, |h| h.last_checkpoint_hit[other]);
        (new as i16, theirs)
    };
    if other_score >= mine_score {
        return 0;
    }

    let gm = gm_ptr(c);
    let (ty, deadline) = read_game_mode_man(c, gm, |m| (m.current_game_event, m.time_limit));
    if ty != 1 {
        return 1;
    }
    let world = read_gp32(c, GP_WORLD);
    let game = rd32(c, world.wrapping_add(WORLD_GAME));
    let race = c.read_object::<GameModule, _>(game, |g| g.ai);
    let limit = c.read_object::<Ai, _>(race, |a| a.tick) as u32;
    if deadline < limit {
        return 0;
    }
    let rate = updates_per_second(c);
    let delta = (other_full as u32).wrapping_mul(rate);
    let new_deadline = deadline.wrapping_add(delta);
    with_game_mode_man(c, gm, |m| m.time_limit = new_deadline);
    1
}

// --- Adapters. ---------------------------------------------------------------------------------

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

fn a_game_mode_man_destroy(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = game_mode_man_destroy(c);
    done_void(c, ra, r);
}

fn a_gm_handler0_reset(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = gm_handler0_reset(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_gm_handler0_v06(c: &mut Cpu) {
    let v = gm_handler0_v06(c, arg64(c, 2));
    set_ret(c, v);
    ret(c);
}

fn a_game_mode_man_handler_v06(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = game_mode_man_handler_v06(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_game_mode_man_handler_v07(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = game_mode_man_handler_v07(c, arg64(c, 0), arg64(c, 1), arg64(c, 2)).map(|_| ());
    done_void(c, ra, r);
}

fn a_game_mode_man_handler_v09(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = game_mode_man_handler_v09(c, arg64(c, 0), arg64(c, 1), arg64(c, 2)).map(|_| ());
    done_void(c, ra, r);
}

fn a_game_mode_man_sort_by_score(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = game_mode_man_sort_by_score(c, arg64(c, 1));
    done_void(c, ra, r);
}

fn a_game_mode_man_sort_by_time(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = game_mode_man_sort_by_time(c, arg64(c, 1));
    done_void(c, ra, r);
}

fn a_gm_handler_start(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = gm_handler_start(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_gm_handler_clear_standings(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = gm_handler_clear_standings(c);
    done_void(c, ra, r);
}

fn a_gm_handler_clear_standings2(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = gm_handler_clear_standings2(c);
    done_void(c, ra, r);
}

fn a_gm_handler0_v09(c: &mut Cpu) {
    let v = gm_handler0_v09(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    set_ret(c, v as u32);
    ret(c);
}

fn a_gm_handler0_save_state(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = gm_handler0_save_state(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_gm_handler0_load_state(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = gm_handler0_load_state(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_gm_handler9_reset(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = gm_handler9_reset(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_gm_handler9_v06(c: &mut Cpu) {
    let v = gm_handler9_v06(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    set_ret(c, v);
    ret(c);
}

fn a_gm_handler1_save_state(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = gm_handler1_save_state(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_gm_handler1_load_state(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = gm_handler1_load_state(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0023_80e8, a_game_mode_man_destroy, "GameModeMan_Destroy"),
    (0x0023_8e20, a_gm_handler0_reset, "GMHandler0_Reset"),
    (0x0023_98e8, a_gm_handler0_v06, "GMHandler0_v06"),
    (
        0x0023_8510,
        a_game_mode_man_handler_v06,
        "GameModeMan_HandlerV06",
    ),
    (
        0x0023_8550,
        a_game_mode_man_handler_v07,
        "GameModeMan_HandlerV07",
    ),
    (
        0x0023_8590,
        a_game_mode_man_handler_v09,
        "GameModeMan_HandlerV09",
    ),
    (
        0x0023_8b70,
        a_game_mode_man_sort_by_score,
        "GameModeMan_SortByScore",
    ),
    (
        0x0023_8bf8,
        a_game_mode_man_sort_by_time,
        "GameModeMan_SortByTime",
    ),
    (0x0023_8c80, a_gm_handler_start, "GMHandler_Start"),
    (
        0x0023_8d30,
        a_gm_handler_clear_standings,
        "GMHandler_ClearStandings",
    ),
    (
        0x0023_8da8,
        a_gm_handler_clear_standings2,
        "GMHandler_ClearStandings2",
    ),
    (0x0023_9ce0, a_gm_handler0_v09, "GMHandler0_v09"),
    (
        0x0023_9d18,
        a_gm_handler0_save_state,
        "GMHandler0_SaveState",
    ),
    (
        0x0023_9d50,
        a_gm_handler0_load_state,
        "GMHandler0_LoadState",
    ),
    (0x0023_9d88, a_gm_handler9_reset, "GMHandler9_Reset"),
    (0x0023_a070, a_gm_handler9_v06, "GMHandler9_v06"),
    (
        0x0023_ac18,
        a_gm_handler1_save_state,
        "GMHandler1_SaveState",
    ),
    (
        0x0023_ac50,
        a_gm_handler1_load_state,
        "GMHandler1_LoadState",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, fill, maybe_stale};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::gamemode::{BigAirHandler, MpSlopeHandler, RaceHandler};

    /// The race field the AI update counter / frame limit lives in.
    const RACE_LIMIT: u32 = 0x08;

    const GAME_RACE: u32 = 0x0c;

    /// This module's gate word and magic (`target/gate/native/n24/gates.tsv`).
    const GATE: u32 = DATA + 0x3470;
    const MAGIC: u32 = 0x5e24_0018;

    /// This module's private fixture range: DATA + 0xcc_0000 .. DATA + 0xd0_0000.
    const F: u32 = DATA + 0xcc_0000;
    const RESULT: u32 = F;
    const SELF: u32 = F + 0x1000;
    const OBJ: u32 = F + 0x8000;
    const VT: u32 = F + 0x2000;
    const GM: u32 = F + 0x3000;
    const WORLD: u32 = F + 0x4000;
    const GAME: u32 = F + 0x4100;
    const RACE: u32 = F + 0x4200;
    const HANDLER: u32 = F + 0x5000;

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

    gated_fake!(fake_delete, 0x0031_7e50, s10, f_00317e50__generated);
    gated_fake!(fake_be_get, 0x0014_dc80, s01, f_0014dc80__generated);
    gated_fake!(fake_be_iface, 0x0014_dd58, s01, f_0014dd58__generated);
    gated_fake!(fake_memset, 0x0041_6210, s15, f_00416210__generated);
    gated_fake!(fake_race_mode, 0x0014_54f8, s01, f_001454f8__generated);
    gated_fake!(fake_qsort, 0x0041_8ef8, s15, f_00418ef8__generated);
    gated_fake!(fake_pick, 0x0023_9938, s06, f_00239938__generated);
    gated_fake!(fake_init, 0x0023_9aa0, s06, f_00239aa0__generated);
    gated_fake!(fake_sort_score, 0x0023_8b70, s06, f_00238b70__generated);
    gated_fake!(fake_player_char, 0x0014_7488, s01, f_00147488__generated);
    gated_fake!(fake_player_name, 0x0014_74c8, s01, f_001474c8__generated);

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            use std::ptr::addr_of_mut;
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E50),
                fake_delete,
                prev_cell(fake_delete),
            );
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
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_00416210),
                fake_memset,
                prev_cell(fake_memset),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_001454F8),
                fake_race_mode,
                prev_cell(fake_race_mode),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_00418EF8),
                fake_qsort,
                prev_cell(fake_qsort),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_00239938),
                fake_pick,
                prev_cell(fake_pick),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_00239AA0),
                fake_init,
                prev_cell(fake_init),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_00238B70),
                fake_sort_score,
                prev_cell(fake_sort_score),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00147488),
                fake_player_char,
                prev_cell(fake_player_char),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_001474C8),
                fake_player_name,
                prev_cell(fake_player_name),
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

    macro_rules! pair_u64 {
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

    fn world_chain(c: &mut Cpu) {
        put32(c, GAME_GP.wrapping_sub(0x848), WORLD);
        put32(c, WORLD + WORLD_GAME, GAME);
        put32(c, GAME + GAME_RACE, RACE);
    }

    // --- GameModeMan_Destroy. -----------------------------------------------------------------
    // Branches: a null table entry (no call), a non-null entry (virtual slot +8 with flags 3),
    // the loop back edge (never due at the fixture's event budget), the extra manager null vs
    // non-null (operator delete with flags 3), and clearing gp-0x484. The generated body's
    // event-delivery and unwind returns are not reached (events are never due; `fake_det`
    // always returns to `ra`).

    pair_void!(
        old_game_mode_man_destroy,
        new_game_mode_man_destroy,
        ssx3_ee::s06::f_002380e8__generated,
        a_game_mode_man_destroy
    );

    #[test]
    fn game_mode_man_destroy_boundary() {
        fakes::boundary(
            old_game_mode_man_destroy,
            new_game_mode_man_destroy,
            24,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0023_80e8);
                let vt = F + 0x3000;
                for i in 0..10u32 {
                    let p = OBJ + 0x100 * i;
                    let present = (seed >> i) & 1 != 0;
                    put32(c, HANDLER_TABLE + 4 * i, if present { p } else { 0 });
                    if present {
                        put32(c, p, vt);
                        let delta = (r.next_u32() % 0x40) as i16 - 0x20;
                        put16(c, vt + 0x08, delta as u16);
                        put32(c, vt + 0x0c, fakes::FAKE);
                    }
                }
                let extra = if seed % 2 == 0 { 0 } else { F + 0x6000 };
                put32(c, GAME_GP.wrapping_sub(0x484), extra);
            },
        );
    }

    // --- GMHandler0_Reset. --------------------------------------------------------------------
    // Branches: quick flag zero vs nonzero; type == 1 vs other for f14 and f94; pick flag
    // (+0x84) 0 vs 1 (skipping or calling PickOpponents/InitStandings); round 0, 1, 2, 3,
    // negative (-1) and >3 (4), with counts 0..5 (empty and non-empty standings copy loops and
    // the second copy after the front-rider stores). Event back edges and unwind returns are
    // not reached (events never due; `fake_det` always returns). Deadline uses the fixture's
    // 60 Hz rate, matching the generated `li v1, 60`; non-60 Hz rates are typed-only.

    pair_void!(
        old_gm_handler0_reset,
        new_gm_handler0_reset,
        ssx3_ee::s06::f_00238e20__generated,
        a_gm_handler0_reset
    );

    #[test]
    fn gm_handler0_reset_boundary() {
        fakes::boundary(
            old_gm_handler0_reset,
            new_gm_handler0_reset,
            120,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0023_8e20);
                fill(c, &mut r, SELF, 0x100);
                fill(c, &mut r, GM, 0x100);
                put32(c, SELF, VT);
                let delta = (r.next_u32() % 0x40) as i16 - 0x20;
                put16(c, VT + 0x20, delta as u16);
                put32(c, VT + 0x24, fakes::FAKE);
                put32(c, GM + GM_MODE, r.next_u32());
                put32(c, GM + GM_TYPE, [1, 2, 3][((seed / 3) % 3) as usize]);
                put32(
                    c,
                    GM + GM_COUNT,
                    [0, 1, 2, 3, 5][((seed / 11) % 5) as usize],
                );
                put32(c, GM + GM_F14, r.next_u32());
                put32(c, GM + GM_F84, [0, 1][((seed / 5) % 2) as usize]);
                put32(
                    c,
                    GM + GM_ROUND,
                    [0, 1, 2, 3, u32::MAX, 4][((seed / 7) % 6) as usize],
                );
                put8(c, QUICK_RACE, if seed % 2 == 0 { 0 } else { 1 });
                put32(c, GAME_GP.wrapping_sub(0x480), GM);
                world_chain(c);
                put32(c, SORT_ORDER, r.next_u32() % 4);
                put32(c, SORT_ORDER + 4, r.next_u32() % 4);
                c.g[A0][0] = ptr_hi(SELF, high_bits(&mut r, seed));
                maybe_stale::<GameModeMan>(c, &mut r, GM);
                maybe_stale::<BigAirHandler>(c, &mut r, SELF);
            },
        );
    }

    /// The two riders ahead of the player reach the typed AI, not only its block.
    #[test]
    fn round_one_names_the_podium_in_the_typed_ai() {
        let mut c = crate::difftest::fresh();
        prepare(&mut c, 0, 0x0023_8e20);
        world_chain(&mut c);
        put32(&mut c, GAME_GP.wrapping_sub(0x480), GM);
        put32(&mut c, SELF, VT);
        put32(&mut c, VT + 0x24, fakes::FAKE);
        put32(&mut c, GM + GM_ROUND, 1);
        put32(&mut c, SORT_ORDER, 2);
        put32(&mut c, SORT_ORDER + 4, 1);
        put32(&mut c, GM + GM_AI_CHARS + 4, 11);
        put32(&mut c, GM + GM_AI_CHARS + 8, 22);
        c.object::<Ai>(RACE).podium_actors = Default::default();
        c.g[A0][0] = sx(SELF);
        a_gm_handler0_reset(&mut c);
        assert_eq!(
            c.read_object::<Ai, _>(RACE, |a| a.podium_actors)[..2],
            [22, 11]
        );
    }

    // --- GMHandler0_v06. ----------------------------------------------------------------------
    // Leaf (no guest calls; boundary_mapped with the kernel map and no skip). Branches: manager
    // type != 1 (return 1 untouched), type == 1 with new deadline still below the AI counter
    // (return 0) vs at/above it (return 1), including 32-bit wrap and the 0x8000_0000 ordering.

    pair_u64!(
        old_gm_handler0_v06,
        new_gm_handler0_v06,
        ssx3_ee::s06::f_002398e8__generated,
        a_gm_handler0_v06
    );

    #[test]
    fn gm_handler0_v06_boundary() {
        fakes::boundary_mapped(
            old_gm_handler0_v06,
            new_gm_handler0_v06,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0023_98e8);
                put32(c, GAME_GP.wrapping_sub(0x480), GM);
                world_chain(c);
                let case = seed % 8;
                let ty = if case < 4 {
                    1
                } else {
                    [2, 0, 3, 5][(case - 4) as usize]
                };
                let (deadline, limit, secs) = match case {
                    0 => (10u32, 1000u32, 5u32),
                    1 => (990, 1000, 5),
                    2 => (0xffff_ff00, 1000, 0),
                    3 => (0xffff_fff0, 1000, 1),
                    4 => (100, 1000, 5),
                    5 => (0x8000_0000, 0x7fff_ffff, 0),
                    6 => (0, 0, 7),
                    _ => (r.next_u32(), r.next_u32(), r.next_u32() % 100),
                };
                put32(c, GM + GM_TYPE, ty);
                put32(c, GM + GM_DEADLINE, deadline);
                put32(c, RACE + RACE_LIMIT, limit);
                c.g[A1][0] = full64(&mut r);
                let hi = if seed % 3 == 0 {
                    0xffff_ffff_0000_0000
                } else {
                    0
                };
                c.g[A2][0] = hi | secs as u64;
                maybe_stale::<GameModeMan>(c, &mut r, GM);
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// The deadline is held against the typed AI's update counter, not its block's old one.
    #[test]
    fn deadline_is_checked_against_the_typed_ai() {
        let mut c = crate::difftest::fresh();
        prepare(&mut c, 0, 0x0023_98e8);
        world_chain(&mut c);
        put32(&mut c, GAME_GP.wrapping_sub(0x480), GM);
        put32(&mut c, GM + GM_TYPE, 1);
        put32(&mut c, GM + GM_DEADLINE, 1000);
        put32(&mut c, RACE + RACE_LIMIT, 990);
        c.object::<Ai>(RACE).tick = 1010;
        assert_eq!(gm_handler0_v06(&mut c, 0), 0);
    }

    // --- GameModeMan_HandlerV06 / V07 / V09. --------------------------------------------------
    // Branches: the four handler-table indices; no data-dependent branch beyond the table
    // lookup. Whole incoming a1/a2 are forwarded and the callee's whole v0 is returned by V06.

    pair_u64!(
        old_game_mode_man_handler_v06,
        new_game_mode_man_handler_v06,
        ssx3_ee::s06::f_00238510__generated,
        a_game_mode_man_handler_v06
    );

    pair_void!(
        old_game_mode_man_handler_v07,
        new_game_mode_man_handler_v07,
        ssx3_ee::s06::f_00238550__generated,
        a_game_mode_man_handler_v07
    );

    pair_void!(
        old_game_mode_man_handler_v09,
        new_game_mode_man_handler_v09,
        ssx3_ee::s06::f_00238590__generated,
        a_game_mode_man_handler_v09
    );

    fn handler_fixture(c: &mut Cpu, seed: u32, entry: u32, slot: u32) {
        let mut r = prepare(c, seed, entry);
        fill(c, &mut r, SELF, 0x40);
        let index = seed % 4;
        put32(c, HANDLER_TABLE + 4 * index, OBJ);
        put32(c, OBJ, VT);
        let delta = (r.next_u32() % 0x40) as i16 - 0x20;
        put16(c, VT + slot, delta as u16);
        put32(c, VT + slot + 4, fakes::FAKE);
        put32(c, SELF + 4, index);
        c.g[A0][0] = ptr_hi(SELF, high_bits(&mut r, seed));
        c.g[A1][0] = full64(&mut r);
        c.g[A2][0] = full64(&mut r);
        // `self` is the manager.
        maybe_stale::<GameModeMan>(c, &mut r, SELF);
    }

    #[test]
    fn game_mode_man_handler_v06_boundary() {
        fakes::boundary(
            old_game_mode_man_handler_v06,
            new_game_mode_man_handler_v06,
            24,
            &|c, seed| handler_fixture(c, seed, 0x0023_8510, 0x30),
        );
    }

    #[test]
    fn game_mode_man_handler_v07_boundary() {
        fakes::boundary(
            old_game_mode_man_handler_v07,
            new_game_mode_man_handler_v07,
            24,
            &|c, seed| handler_fixture(c, seed, 0x0023_8550, 0x38),
        );
    }

    #[test]
    fn game_mode_man_handler_v09_boundary() {
        fakes::boundary(
            old_game_mode_man_handler_v09,
            new_game_mode_man_handler_v09,
            24,
            &|c, seed| handler_fixture(c, seed, 0x0023_8590, 0x48),
        );
    }

    // --- GameModeMan_SortByScore / SortByTime. ------------------------------------------------
    // Branches: ten-entry init loop (event back edge never due); two qsort calls with the
    // whole incoming a1 count (0, small, high-word and random) and the score/time comparators.

    pair_void!(
        old_game_mode_man_sort_by_score,
        new_game_mode_man_sort_by_score,
        ssx3_ee::s06::f_00238b70__generated,
        a_game_mode_man_sort_by_score
    );

    pair_void!(
        old_game_mode_man_sort_by_time,
        new_game_mode_man_sort_by_time,
        ssx3_ee::s06::f_00238bf8__generated,
        a_game_mode_man_sort_by_time
    );

    fn sort_fixture(c: &mut Cpu, seed: u32, entry: u32) {
        let mut r = prepare(c, seed, entry);
        for i in 0..10u32 {
            put32(c, SORT_ORDER + 4 * i, r.next_u32());
            put32(c, SORT_TIME + 4 * i, r.next_u32());
        }
        let count = match seed % 5 {
            0 => 0u64,
            1 => 1,
            2 => 4,
            3 => 0xffff_ffff_0000_0004,
            _ => full64(&mut r),
        };
        c.g[A1][0] = count;
    }

    #[test]
    fn game_mode_man_sort_by_score_boundary() {
        fakes::boundary(
            old_game_mode_man_sort_by_score,
            new_game_mode_man_sort_by_score,
            16,
            &|c, seed| sort_fixture(c, seed, 0x0023_8b70),
        );
    }

    #[test]
    fn game_mode_man_sort_by_time_boundary() {
        fakes::boundary(
            old_game_mode_man_sort_by_time,
            new_game_mode_man_sort_by_time,
            16,
            &|c, seed| sort_fixture(c, seed, 0x0023_8bf8),
        );
    }

    // --- GMHandler_Start. ---------------------------------------------------------------------
    // Straight-line apart from the two memset calls and the final vtable call; the fixture
    // covers random field/table contents and positive/negative vtable deltas. Event/unwind
    // paths are not reached.

    pair_void!(
        old_gm_handler_start,
        new_gm_handler_start,
        ssx3_ee::s06::f_00238c80__generated,
        a_gm_handler_start
    );

    #[test]
    fn gm_handler_start_boundary() {
        fakes::boundary(
            old_gm_handler_start,
            new_gm_handler_start,
            24,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0023_8c80);
                fill(c, &mut r, SELF, 0x40);
                fill(c, &mut r, GM, 0x100);
                put32(c, SELF, VT);
                let delta = (r.next_u32() % 0x40) as i16 - 0x20;
                put16(c, VT + 0x28, delta as u16);
                put32(c, VT + 0x2c, fakes::FAKE);
                put32(c, GAME_GP.wrapping_sub(0x480), GM);
                c.g[A0][0] = ptr_hi(SELF, high_bits(&mut r, seed));
                maybe_stale::<GameModeMan>(c, &mut r, GM);
            },
        );
    }

    // --- GMHandler_ClearStandings / ClearStandings2. -------------------------------------------
    // Straight line: five memset calls with (table, value, size); the five tables are seeded
    // random so the fixture covers arbitrary prior contents. No branches.

    pair_void!(
        old_gm_handler_clear_standings,
        new_gm_handler_clear_standings,
        ssx3_ee::s06::f_00238d30__generated,
        a_gm_handler_clear_standings
    );

    pair_void!(
        old_gm_handler_clear_standings2,
        new_gm_handler_clear_standings2,
        ssx3_ee::s06::f_00238da8__generated,
        a_gm_handler_clear_standings2
    );

    fn clear_fixture(c: &mut Cpu, seed: u32, entry: u32) {
        let _ = prepare(c, seed, entry);
        for i in 0..0x40u32 {
            put32(c, 0x0053_6640 + 4 * i, seed ^ i);
        }
    }

    #[test]
    fn gm_handler_clear_standings_boundary() {
        fakes::boundary(
            old_gm_handler_clear_standings,
            new_gm_handler_clear_standings,
            8,
            &|c, seed| clear_fixture(c, seed, 0x0023_8d30),
        );
    }

    #[test]
    fn gm_handler_clear_standings2_boundary() {
        fakes::boundary(
            old_gm_handler_clear_standings2,
            new_gm_handler_clear_standings2,
            8,
            &|c, seed| clear_fixture(c, seed, 0x0023_8da8),
        );
    }

    // --- GMHandler0_v09. ----------------------------------------------------------------------
    // Leaf (boundary_mapped, kernel map, no skip). Branches: count < row (return 0) vs table
    // lookup; whole 64-bit row compare (negative/high-word rows), 32-bit column shift, row
    // stride 0x28 and +4 base; returned word sign-extended.

    pair_u64!(
        old_gm_handler0_v09,
        new_gm_handler0_v09,
        ssx3_ee::s06::f_00239ce0__generated,
        a_gm_handler0_v09
    );

    #[test]
    fn gm_handler0_v09_boundary() {
        fakes::boundary_mapped(
            old_gm_handler0_v09,
            new_gm_handler0_v09,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0023_9ce0);
                fill(c, &mut r, F + 0x0e00, 0x200);
                let count = [3u32, 0, 5, 1][(seed % 4) as usize];
                put32(c, GM, count);
                put32(c, GAME_GP.wrapping_sub(0x480), GM);
                let col = [0u32, 1, 3, 0x8000_0002, 0xffff_ffff][(seed as usize / 4) % 5];
                let row = match ((seed / 4) % 8) as usize {
                    0 => 0u64,
                    1 => 1,
                    2 => 2,
                    3 => 3,
                    4 => 4,
                    5 => 0xffff_ffff_0000_0000,
                    6 => 0x0000_0001_0000_0002,
                    _ => 0xffff_ffff_ffff_fffe,
                };
                c.g[A0][0] = ptr_hi(SELF, high_bits(&mut r, seed));
                let col_hi = if seed % 2 == 0 {
                    0
                } else {
                    full64(&mut r) & 0xffff_ffff_0000_0000
                };
                c.g[A1][0] = col_hi | col as u64;
                c.g[A2][0] = row;
                maybe_stale::<GameModeMan>(c, &mut r, GM);
                maybe_stale::<BigAirHandler>(c, &mut r, SELF);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Game-mode save/load forwarders. ------------------------------------------------------
    // Branches: none (one vtable call each with positive/negative delta); whole 64-bit handler
    // and self lanes varied, the handler0 data pointer truncating to self+4 and the handler1
    // data pointer forwarding the whole incoming self.

    /// `adopt`: the handler class at `self`, typed on about half the seeds.
    fn save_fixture(
        c: &mut Cpu,
        seed: u32,
        entry: u32,
        slot: u32,
        adopt: fn(&mut Cpu, &mut Rng, u32),
    ) {
        let mut r = prepare(c, seed, entry);
        fill(c, &mut r, SELF, 0x40);
        fill(c, &mut r, HANDLER, 0x20);
        put32(c, HANDLER, VT);
        let delta = (r.next_u32() % 0x40) as i16 - 0x20;
        put16(c, VT + slot, delta as u16);
        put32(c, VT + slot + 4, fakes::FAKE);
        c.g[A0][0] = ptr_hi(SELF, high_bits(&mut r, seed));
        c.g[A1][0] = ptr_hi(HANDLER, high_bits(&mut r, seed / 2));
        adopt(c, &mut r, SELF);
    }

    pair_void!(
        old_gm_handler0_save_state,
        new_gm_handler0_save_state,
        ssx3_ee::s06::f_00239d18__generated,
        a_gm_handler0_save_state
    );

    pair_void!(
        old_gm_handler0_load_state,
        new_gm_handler0_load_state,
        ssx3_ee::s06::f_00239d50__generated,
        a_gm_handler0_load_state
    );

    #[test]
    fn gm_handler0_save_state_boundary() {
        fakes::boundary(
            old_gm_handler0_save_state,
            new_gm_handler0_save_state,
            16,
            &|c, seed| save_fixture(c, seed, 0x0023_9d18, 0x08, maybe_stale::<BigAirHandler>),
        );
    }

    #[test]
    fn gm_handler0_load_state_boundary() {
        fakes::boundary(
            old_gm_handler0_load_state,
            new_gm_handler0_load_state,
            16,
            &|c, seed| save_fixture(c, seed, 0x0023_9d50, 0x10, maybe_stale::<BigAirHandler>),
        );
    }

    // --- GMHandler9_Reset. --------------------------------------------------------------------
    // Straight line apart from the vtable call (random signed delta), the two BE gets/interfaces,
    // the mode-seconds call, memset and the four player helpers; all fields of the manager are
    // seeded random so the stores, deadline (60 Hz rate), arrays and halfword clears are compared.
    // No data-dependent branches; event/unwind paths are not reached.

    pair_void!(
        old_gm_handler9_reset,
        new_gm_handler9_reset,
        ssx3_ee::s06::f_00239d88__generated,
        a_gm_handler9_reset
    );

    #[test]
    fn gm_handler9_reset_boundary() {
        fakes::boundary(
            old_gm_handler9_reset,
            new_gm_handler9_reset,
            24,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0023_9d88);
                fill(c, &mut r, SELF, 0x40);
                fill(c, &mut r, GM, 0x100);
                put32(c, SELF, VT);
                let delta = (r.next_u32() % 0x40) as i16 - 0x20;
                put16(c, VT + 0x20, delta as u16);
                put32(c, VT + 0x24, fakes::FAKE);
                put32(c, GAME_GP.wrapping_sub(0x480), GM);
                c.g[A0][0] = ptr_hi(SELF, high_bits(&mut r, seed));
                maybe_stale::<GameModeMan>(c, &mut r, GM);
                maybe_stale::<MpSlopeHandler>(c, &mut r, SELF);
            },
        );
    }

    // --- GMHandler9_v06. ----------------------------------------------------------------------
    // Leaf (boundary_mapped, kernel map, no skip). Branches: not ahead (return 0), ahead with
    // non-type-1 manager (return 1), ahead/type 1 with deadline below the limit (return 0) vs
    // at/above the limit (extend by other*60 and return 1, including 32-bit wrap); whole 64-bit
    // player-zero test with noncanonical high words; signed 16-bit score compare and bump wrap.

    pair_u64!(
        old_gm_handler9_v06,
        new_gm_handler9_v06,
        ssx3_ee::s06::f_0023a070__generated,
        a_gm_handler9_v06
    );

    /// The generated body reads the AI's block: it is written back first.
    fn old_gm_handler9_v06_written_back(c: &mut Cpu) {
        c.release_object(RACE);
        old_gm_handler9_v06(c)
    }

    #[test]
    fn gm_handler9_v06_boundary() {
        fakes::boundary_mapped(
            old_gm_handler9_v06_written_back,
            new_gm_handler9_v06,
            96,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0023_a070);
                fill(c, &mut r, SELF, 0x20);
                fill(c, &mut r, GM, 0x100);
                put32(c, GAME_GP.wrapping_sub(0x480), GM);
                world_chain(c);
                let player = match seed % 6 {
                    0 => 0u64,
                    1 => 1,
                    2 => 0x0000_0001_0000_0000,
                    3 => 0xffff_ffff_0000_0001,
                    4 => 0xdead_beef_0000_0000,
                    _ => full64(&mut r) & 0xffff_ffff_0000_0001,
                };
                let (s0, s1) = match ((seed / 6) % 7) as usize {
                    0 => (4u16, 5u16),     // bumped to 5, tie -> 0
                    1 => (5, 2),           // ahead
                    2 => (0, 0),           // ahead
                    3 => (0x7fff, 0),      // wraps to negative -> not ahead
                    4 => (0x7ffe, 0),      // 0x7fff -> ahead
                    5 => (0xfffe, 0xfffe), // -1 vs -2 -> ahead
                    _ => (0xfffe, 0xffff), // -1 tie -> not ahead
                };
                put16(c, SELF + 4, s0);
                put16(c, SELF + 6, s1);
                let ty = [1u32, 1, 2, 0, 3, 1][(seed % 6) as usize];
                put32(c, GM + GM_TYPE, ty);
                let (deadline, limit, other) = match ((seed / 12) % 4) as usize {
                    0 => (100u32, 1000u32, 5u32),
                    1 => (900, 1000, 5),
                    2 => (0xffff_fff0, 1000, 1),
                    _ => (0x8000_0000, 0x7fff_ffff, 0),
                };
                put32(c, GM + GM_DEADLINE, deadline);
                put32(c, RACE + RACE_LIMIT, limit);
                // The AI is live; its block puts the deadline on the other side.
                c.object::<Ai>(RACE);
                let old_limit = if deadline < limit { 0 } else { u32::MAX };
                put32(c, RACE + RACE_LIMIT, old_limit);
                c.g[A0][0] = ptr_hi(SELF, high_bits(&mut r, seed));
                c.g[A1][0] = player;
                c.g[A2][0] = if seed % 2 == 0 {
                    other as u64
                } else {
                    (r.next_u32() as u64) << 32 | other as u64
                };
                maybe_stale::<GameModeMan>(c, &mut r, GM);
                maybe_stale::<MpSlopeHandler>(c, &mut r, SELF);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- GMHandler1_SaveState / LoadState. ----------------------------------------------------
    // Branches: none (one vtable call each with positive/negative delta); the whole incoming
    // self and handler lanes are varied (including nonzero high words).

    pair_void!(
        old_gm_handler1_save_state,
        new_gm_handler1_save_state,
        ssx3_ee::s06::f_0023ac18__generated,
        a_gm_handler1_save_state
    );

    pair_void!(
        old_gm_handler1_load_state,
        new_gm_handler1_load_state,
        ssx3_ee::s06::f_0023ac50__generated,
        a_gm_handler1_load_state
    );

    #[test]
    fn gm_handler1_save_state_boundary() {
        fakes::boundary(
            old_gm_handler1_save_state,
            new_gm_handler1_save_state,
            16,
            &|c, seed| save_fixture(c, seed, 0x0023_ac18, 0x08, maybe_stale::<RaceHandler>),
        );
    }

    #[test]
    fn gm_handler1_load_state_boundary() {
        fakes::boundary(
            old_gm_handler1_load_state,
            new_gm_handler1_load_state,
            16,
            &|c, seed| save_fixture(c, seed, 0x0023_ac50, 0x10, maybe_stale::<RaceHandler>),
        );
    }
}
