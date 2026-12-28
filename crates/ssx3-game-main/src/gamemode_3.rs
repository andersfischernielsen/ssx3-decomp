//! `gamemode_3` (main), native (`docs/plans/single-loop.md`, cluster n24, list
//! `list-n24-main-gamemode-3`): the point-handler checkpoint event, the game RNG shuffle, the
//! game-mode manager singleton creation, the race-handler reset and the game-mode switch.
//!
//! The game-mode manager (`cGameModeMan`, at `gp-0x484`/`gp-0x480`) and the handlers are typed
//! state (`ssx3_game_base::gamemode`): `GameModeMan_GetInstance` adopts the manager right after
//! its allocation and each typed handler after its vtable store; the other functions reach them
//! through `read_*`/`with_*` keyed by address. The handler vptrs, the handler table (`0x536668`),
//! the standings tables (`0x536640`/`0x536708`/`0x536730`) and the world -> game -> race -> rider
//! -> metrix chain stay in guest RAM. A `memset` into a typed handler runs inside a `lend_span`;
//! a sort-order entry past the manager's rider arrays (never in the game) keeps its raw word
//! access. Calls into code that is still register-level (same-unit calls included) go through
//! `call_full` by address with whole 64-bit argument lanes, so the call logs match the generated
//! bodies'.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, the stale
//! argument registers and scratch values the old bodies leave for callees that ignore them
//! (including the dead `v1 = 0x64`/`v1 = 0x5` temporaries and the old `mult(0,6,2,3)` LO/HI
//! leftovers), the dead `if (s1 == 0) break; else break;` arms of the shuffle's `divu` guards,
//! and the incidental `v0` of void paths (the adapters leave the last callee result untouched).
//! `GameModeMan_GetInstance` keeps the old body's unconditional v-table stores when an
//! allocation returns null (the write lands at address 0, as the old body does). Kernel
//! services: none. No function is held out of `TYPED`.

use crate::abi::{arg64, set_ret};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::events::{deliver_event_here, event_due};
use crate::gamemode::man_word;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::gamemode::{
    adopt_big_air_handler, adopt_game_mode_man, adopt_mp_race_handler, adopt_mp_slope_handler,
    adopt_point_handler, adopt_race_handler, adopt_time_handler, read_game_mode_man,
    read_point_handler, read_race_handler, with_game_mode_man, with_point_handler,
    with_race_handler,
};
use ssx3_game_base::race::{Ai, GameModule, read_metrix, read_rider};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

/// `cBE_getBE()` (0x14dc80).
const BE_GET: u32 = 0x0014_dc80;
/// `cBE_getInterface(be, n)` (0x14dd58).
const BE_IFACE: u32 = 0x0014_dd58;
/// `func_00144BE0(iface)` (0x144be0): the current event state.
const FUNC_144BE0: u32 = 0x0014_4be0;
/// `func_00145668(iface, mode, offset, count)` (0x145668).
const FUNC_145668: u32 = 0x0014_5668;
/// `func_00145750(race)` (0x145750): the peak rival's character.
const FUNC_145750: u32 = 0x0014_5750;
/// `func_00146E98(player, index)` (0x146e98): the human rider's slot.
const FUNC_146E98: u32 = 0x0014_6e98;
/// `func_00147398(player, rider)` (0x147398): the rider's character id.
const FUNC_147398: u32 = 0x0014_7398;
/// `func_001195D8(metrix, value)` (0x1195d8): show the metrix HUD number difference.
const FUNC_1195D8: u32 = 0x0011_95d8;
/// `GMrand()` (0x237cd8).
const GAME_RAND_NEXT: u32 = 0x0023_7cd8;
/// `cGameModeMan_restartHeat(self)` (0x2382d8).
const RESET_MODE: u32 = 0x0023_82d8;
/// `GMHandler1_PickOpponents(self)` (0x23a4f0).
const PICK_OPPONENTS: u32 = 0x0023_a4f0;
/// `GMHandler1_SetupRiderSlots(self)` (0x23a668).
const SETUP_RIDER_SLOTS: u32 = 0x0023_a668;
/// `cMemMan_alloc(size, name, 0, 0)` (0x317d70).
const ALLOC: u32 = 0x0031_7d70;
/// `memset(p, c, n)` (0x416210).
const MEMSET: u32 = 0x0041_6210;

// --- Guest data, globals and layouts. ----------------------------------------------------------

/// `gp - 0x484`: the game-mode manager pointer returned by `GameModeMan_GetInstance`.
const GP_EXTRA_MAN: i32 = -0x484;
/// `gp - 0x480`: the published game-mode manager pointer used by the other entry points.
const GP_GAME_MODE_MAN: i32 = -0x480;
/// `gp - 0x848`: the world singleton pointer.
const GP_WORLD: i32 = -0x848;
/// `D_00535C11`: the network/quick-race byte (2 is the network path).
const QUICK_RACE: u32 = 0x0053_5c11;
/// `D_00535C12`: the event mode byte handed to the point-handler HUD update.
const EVENT_MODE: u32 = 0x0053_5c12;
/// `D_00536668`: the ten-entry game-mode handler table.
const HANDLER_TABLE: u32 = 0x0053_6668;
const HANDLER_TABLE_LEN: u32 = 0x28;
/// The standings table `D_00536640`, sort order `D_00536708` and time table `D_00536730`.
const STANDINGS: u32 = 0x0053_6640;
const SORT_ORDER: u32 = 0x0053_6708;
const SORT_TIME: u32 = 0x0053_6730;

/// The world -> game chain offset.
const WORLD_GAME: u32 = 0x84;

/// The point-handler fields (`track_progress`, `current_difficulty`), for the fixtures.
#[cfg(test)]
const PH_COUNT: u32 = 8;
#[cfg(test)]
const PH_OFFSET: u32 = 0x0a;

/// `cGameModeMan` fields by byte offset: the rider arrays (`characters`, `cheat_characters`) the
/// code indexes by a sort-order entry (`man_word`); the rest only for the fixtures.
#[cfg(test)]
const GM_HANDLER: u32 = 0x04;
#[cfg(test)]
const GM_F84: u32 = 0x84;
#[cfg(test)]
const GM_ROUND: u32 = 0x70;
const GM_AI_CHARS: u32 = 0x18;
const GM_NAMES: u32 = 0x40;

/// The race handler (`GMHandler1`) fields by byte offset: `lineup[1][1..]` and `lineup[2][2..]`
/// (the rows `fill_others` writes), the three `time` rows it clears, and for the fixtures the two
/// ready flags.
#[cfg(test)]
const HSELF_F8: u32 = 0x08;
#[cfg(test)]
const HSELF_FC: u32 = 0x0c;
const HSELF_ROWS_A: u32 = 0x2c;
const HSELF_ROWS_B: u32 = 0x48;
const HSELF_TBL: u32 = 0x58;
const HSELF_TBL_LEN: u32 = 0x78;
const HSELF_ROW_A: u32 = 0x80;
const HSELF_ROW_C: u32 = 0xa8;
/// The handler's virtual entry slot (`vt + 0x28` delta, `vt + 0x2c` function).
const HANDLER_ENTRY_SLOT: u32 = 0x28;

/// The allocator name strings for the manager and the handlers.
const NAME_GM_MAN: u32 = 0x0047_c0a8;
const NAME_GM_HANDLER: u32 = 0x0047_c0b8;
/// The game-mode handler vtables.
const VT_GM_BIG_AIR: u32 = 0x0047_cfa0;
const VT_GM_RACE: u32 = 0x0047_cf38;
const VT_GM_FREERIDE: u32 = 0x0047_ce00;
const VT_GM_RIVAL_TIME: u32 = 0x0047_cd30;
const VT_GM_TIME: u32 = 0x0047_cd98;
const VT_GM_RIVAL_POINT: u32 = 0x0047_ccc8;
const VT_GM_POINT: u32 = 0x0047_cc60;
const VT_GM_MP_RACE: u32 = 0x0047_ced0;
const VT_GM_MP_SLOPE: u32 = 0x0047_ce68;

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

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// `memset(at, value, len)` over bytes of a typed object: they are lent to the guest call.
fn memset_lent(c: &mut Cpu, at: u32, value: u64, len: u32) -> R<()> {
    c.lend_span(at, len, |c| {
        call_full(c, MEMSET, [sx(at), value, len as u64, 0, 0, 0, 0, 0])
    })?;
    Ok(())
}

/// Set the race handler's word at byte offset `off`: a `lineup` entry for an offset inside the
/// table (`lineup[heat][slot]` at `+0x10`), else the guest word (`fill_others` never leaves the
/// table).
fn set_race_word(c: &mut Cpu, h: u32, off: u32, v: u32) {
    let i = off.wrapping_sub(0x10);
    if i.is_multiple_of(4) && i < 0x48 {
        let k = (i / 4) as usize;
        with_race_handler(c, h, |r| r.lineup[k / 6][k % 6] = v as i32);
    } else {
        c.sw(h.wrapping_add(off), v as u64);
    }
}

/// Adopt the handler that `vtable` names at `at`, just after its vtable store (the freeride and
/// the two rival handlers are vptr only: nothing to adopt). A failed allocation adopts nothing.
fn adopt_handler(c: &mut Cpu, at: u32, vtable: u32) {
    if at == 0 {
        return;
    }
    match vtable {
        VT_GM_BIG_AIR => {
            adopt_big_air_handler(c, at);
        }
        VT_GM_RACE => {
            adopt_race_handler(c, at);
        }
        VT_GM_TIME => {
            adopt_time_handler(c, at);
        }
        VT_GM_POINT => {
            adopt_point_handler(c, at);
        }
        VT_GM_MP_RACE => {
            adopt_mp_race_handler(c, at);
        }
        VT_GM_MP_SLOPE => {
            adopt_mp_slope_handler(c, at);
        }
        _ => {}
    }
}

/// `divu`'s remainder as the test machine computes it (dividing by zero leaves the dividend in
/// HI). The real game never passes a zero count.
#[inline]
fn divu_rem(v: u32, d: u32) -> u32 {
    if d == 0 { v } else { v % d }
}

// --- GMHandler7_v06 (0x0023c560). --------------------------------------------------------------

/// `int GMHandler7_v06(self)` (0x23c560): when the BE's current event state is in 17..=21 (as a
/// signed 64-bit value), update the HUD number from the event mode/offset/count, subtract the
/// scaled value from the first rider's metrix score when it is nonzero, and bump the 16-bit
/// count. Always returns 1.
pub fn gm_handler7_v06(c: &mut Cpu, self_full: u64) -> R<u32> {
    let self_low = self_full as u32;
    let be = call_full(c, BE_GET, [0; 8])?;
    let iface = call_full(c, BE_IFACE, [be, 0, 0, 0, 0, 0, 0, 0])?;
    let state = call_full(c, FUNC_144BE0, [iface, 0, 0, 0, 0, 0, 0, 0])?;
    let state_i = state as i64;
    if (17..22).contains(&state_i) {
        let a1 = c.lb(EVENT_MODE);
        let (a2, a3) = read_point_handler(c, self_low, |h| {
            (h.current_difficulty as i64 as u64, h.track_progress as u64)
        });
        let show = call_full(c, FUNC_145668, [iface, a1, a2, a3, 0, 0, 0, 0])?;
        // `mult v0, v1` (100): the low word is what lands in a2.
        let d = (show as u32).wrapping_mul(100);
        let world = read_gp32(c, GP_WORLD);
        let game = rd32(c, world.wrapping_add(WORLD_GAME));
        let race = c.read_object::<GameModule, _>(game, |g| g.ai);
        let rider = c.read_object::<Ai, _>(race, |a| a.riders[0]);
        let metrix = read_rider(c, rider, |r| r.metrix);
        let score = read_metrix(c, metrix, |m| m.totals.total_points) as u32;
        if d != 0 {
            let diff = score.wrapping_sub(d);
            call_full(c, FUNC_1195D8, [sx(metrix), sx(diff), 0, 0, 0, 0, 0, 0])?;
        }
        with_point_handler(c, self_low, |h| {
            h.track_progress = h.track_progress.wrapping_add(1)
        });
    }
    Ok(1)
}

// --- GameRand_Shuffle (0x0023c770). -----------------------------------------------------------

/// `void GameRand_Shuffle(int* arr, unsigned int n)` (0x23c770): 25 rounds of two `GMrand()`
/// draws reduced modulo `n` (32-bit divide, remainder in HI), swapping `arr[first]` and
/// `arr[second]`.
pub fn game_rand_shuffle(c: &mut Cpu, arr: u32, n: u32) -> R<()> {
    for i in 0..25u32 {
        let r1 = call_full(c, GAME_RAND_NEXT, [0; 8])?;
        let first = divu_rem(r1 as u32, n);
        let r2 = call_full(c, GAME_RAND_NEXT, [0; 8])?;
        let second = divu_rem(r2 as u32, n);
        let a = arr.wrapping_add(first.wrapping_shl(2));
        let b = arr.wrapping_add(second.wrapping_shl(2));
        let va = rd32(c, a);
        let vb = rd32(c, b);
        c.sw(a, vb as u64);
        c.sw(b, va as u64);
        if i != 24 && event_due(c) {
            deliver_event_here(c, 0x0023_c798);
        }
    }
    Ok(())
}

// --- GameModeMan_GetInstance (0x00237cf8). ----------------------------------------------------

/// One allocation attempt for a handler table slot: store the returned pointer in the slot and
/// write its vtable through the returned pointer (even a null result, matching the old body).
fn alloc_once(c: &mut Cpu, slot: u32, size: u32, vtable: u32) -> R<()> {
    let v = call_full(
        c,
        ALLOC,
        [size as u64, sx(NAME_GM_HANDLER), 0, 0, 0, 0, 0, 0],
    )?;
    c.sw(slot, v);
    c.sw(v as u32, vtable as u64);
    adopt_handler(c, v as u32, vtable);
    Ok(())
}

/// The old body's allocation retry ladder for the 0x7c/0xc/0x8-byte handlers: up to three tries;
/// the second and third tries write the vtable before publishing the pointer in the slot.
fn alloc_retry(c: &mut Cpu, slot: u32, size: u32, vtable: u32) -> R<()> {
    let v = call_full(
        c,
        ALLOC,
        [size as u64, sx(NAME_GM_HANDLER), 0, 0, 0, 0, 0, 0],
    )?;
    c.sw(slot, v);
    c.sw(v as u32, vtable as u64);
    adopt_handler(c, v as u32, vtable);
    if v == 0 {
        let v2 = call_full(
            c,
            ALLOC,
            [size as u64, sx(NAME_GM_HANDLER), 0, 0, 0, 0, 0, 0],
        )?;
        c.sw(v2 as u32, vtable as u64);
        adopt_handler(c, v2 as u32, vtable);
        c.sw(slot, v2);
        if v2 == 0 {
            let v3 = call_full(
                c,
                ALLOC,
                [size as u64, sx(NAME_GM_HANDLER), 0, 0, 0, 0, 0, 0],
            )?;
            c.sw(slot, v3);
            c.sw(v3 as u32, vtable as u64);
            adopt_handler(c, v3 as u32, vtable);
        }
    }
    Ok(())
}

/// `cGameModeMan* GameModeMan_GetInstance()` (0x237cf8): return the existing instance at
/// `gp-0x484`; otherwise allocate the 0xa0-byte manager (adopted at once as typed state), zero
/// the ten-entry handler table and fill each empty slot with its handler object and vtable
/// (retrying slots 0, 4, 7 and 9 up to three times; each typed handler is adopted after its
/// vtable store), publish the manager at `gp-0x480`, reset its event/type/handler state and
/// return it.
pub fn game_mode_man_get_instance(c: &mut Cpu) -> R<u32> {
    let existing = read_gp32(c, GP_EXTRA_MAN);
    if existing != 0 {
        return Ok(existing);
    }
    let mgr = call_full(c, ALLOC, [0xa0, sx(NAME_GM_MAN), 0, 0, 0, 0, 0, 0])?;
    if mgr as u32 != 0 {
        adopt_game_mode_man(c, mgr as u32);
    }
    c.sw(gp_at(c, GP_EXTRA_MAN), mgr);
    call_full(
        c,
        MEMSET,
        [
            sx(HANDLER_TABLE),
            0,
            HANDLER_TABLE_LEN as u64,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;

    if rd32(c, HANDLER_TABLE) == 0 {
        alloc_retry(c, HANDLER_TABLE, 0x7c, VT_GM_BIG_AIR)?;
    }
    if rd32(c, HANDLER_TABLE.wrapping_add(4)) == 0 {
        alloc_once(c, HANDLER_TABLE.wrapping_add(4), 0xd0, VT_GM_RACE)?;
    }
    if rd32(c, HANDLER_TABLE.wrapping_add(8)) == 0 {
        alloc_once(c, HANDLER_TABLE.wrapping_add(8), 4, VT_GM_FREERIDE)?;
    }
    if rd32(c, HANDLER_TABLE.wrapping_add(0x14)) == 0 {
        alloc_once(c, HANDLER_TABLE.wrapping_add(0x14), 4, VT_GM_RIVAL_TIME)?;
    }
    if rd32(c, HANDLER_TABLE.wrapping_add(0x10)) == 0 {
        alloc_retry(c, HANDLER_TABLE.wrapping_add(0x10), 0x0c, VT_GM_TIME)?;
    }
    if rd32(c, HANDLER_TABLE.wrapping_add(0x18)) == 0 {
        alloc_once(c, HANDLER_TABLE.wrapping_add(0x18), 4, VT_GM_RIVAL_POINT)?;
    }
    if rd32(c, HANDLER_TABLE.wrapping_add(0x1c)) == 0 {
        alloc_retry(c, HANDLER_TABLE.wrapping_add(0x1c), 0x0c, VT_GM_POINT)?;
    }
    if rd32(c, HANDLER_TABLE.wrapping_add(0x20)) == 0 {
        alloc_once(c, HANDLER_TABLE.wrapping_add(0x20), 0x2c, VT_GM_MP_RACE)?;
    }
    if rd32(c, HANDLER_TABLE.wrapping_add(0x24)) == 0 {
        alloc_retry(c, HANDLER_TABLE.wrapping_add(0x24), 8, VT_GM_MP_SLOPE)?;
    }
    // The two single-attempt slots that failed in the first pass are tried once more at the end.
    if rd32(c, HANDLER_TABLE.wrapping_add(0x14)) == 0 {
        alloc_once(c, HANDLER_TABLE.wrapping_add(0x14), 4, VT_GM_RIVAL_TIME)?;
    }
    if rd32(c, HANDLER_TABLE.wrapping_add(0x18)) == 0 {
        alloc_once(c, HANDLER_TABLE.wrapping_add(0x18), 4, VT_GM_RIVAL_POINT)?;
    }

    let manager = read_gp32(c, GP_EXTRA_MAN);
    c.sw(gp_at(c, GP_GAME_MODE_MAN), manager as u64);
    with_game_mode_man(c, manager, |m| {
        m.current_game_event = -1;
        m.unk_80 = 0;
        m.heat_num = 0;
        m.curr_mode_handler = 0;
    });
    Ok(read_gp32(c, GP_EXTRA_MAN))
}

// --- GMHandler1_Reset (0x0023a108). -----------------------------------------------------------

/// Fill the next characters of a handler row from the sort order, skipping the rider's own
/// character: for three entries, if the sort-order entry differs from `rider`, copy
/// `gm->cheat_characters[idx]` (or `gm->characters[idx]` when zero) to the race handler's word at
/// byte offset `dst` (a `lineup` row), advancing `dst`, then call `SetupRiderSlots(self)`.
fn fill_others(c: &mut Cpu, self_full: u64, mut dst: u32, rider: u64, head: u32) -> R<()> {
    let self_low = self_full as u32;
    let mut entry_addr = SORT_ORDER;
    let mut count: u64 = 2;
    loop {
        let entry = c.lw(entry_addr);
        let gm = gm_ptr(c);
        if entry != rider {
            let idx = (entry as u32).wrapping_shl(2);
            let v = man_word(c, gm, GM_NAMES.wrapping_add(idx));
            let v = if v != 0 {
                v
            } else {
                man_word(c, gm, GM_AI_CHARS.wrapping_add(idx))
            };
            set_race_word(c, self_low, dst, v);
            dst = dst.wrapping_add(4);
        }
        count = sx((count as u32).wrapping_sub(1));
        let more = (count as i64) >= 0;
        entry_addr = entry_addr.wrapping_add(4);
        if !more {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, head);
        }
    }
    call_full(c, SETUP_RIDER_SLOTS, [self_full, 0, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

/// The handler's virtual entry method (`vt + 0x28`) with the adjusted `this`.
fn entry_vcall(c: &mut Cpu, self_low: u32) -> R<()> {
    let vt = rd32(c, self_low);
    let delta = c.lh(vt.wrapping_add(HANDLER_ENTRY_SLOT)) as u32;
    let method = rd32(c, vt.wrapping_add(HANDLER_ENTRY_SLOT + 4));
    call_full(
        c,
        method,
        [sx(self_low.wrapping_add(delta)), 0, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

/// The manager fields a heat start clears (`unk_94`, `time_limit`, `unk_80`, `is_event_done`,
/// `is_timed_event`, `unk_90`).
fn clear_heat_fields(c: &mut Cpu) {
    let gm = gm_ptr(c);
    with_game_mode_man(c, gm, |m| {
        m.unk_94 = 0;
        m.time_limit = 0;
        m.unk_80 = 0;
        m.is_event_done = 0;
        m.is_timed_event = 0;
        m.unk_90 = 0;
    });
}

/// `void GMHandler1_Reset(GMHandler1* self)` (0x23a108): reset the single-player race handler
/// for the heat in `gm->next_heat`; quick-race runs force the heat to 3; dispatch heat 0/1, 2, 3
/// (and negative or >3 do nothing), rebuild the line-ups, clear the standings/order/time tables
/// and update the manager fields.
pub fn gm_handler1_reset(c: &mut Cpu, self_full: u64) -> R<()> {
    let self_low = self_full as u32;
    let gm = gm_ptr(c);
    with_game_mode_man(c, gm, |m| {
        m.are_results_locked = 0;
        m.heat_num = m.next_heat;
    });

    let be1 = call_full(c, BE_GET, [0; 8])?;
    let player = call_full(c, BE_IFACE, [be1, 1, 0, 0, 0, 0, 0, 0])?;
    let be2 = call_full(c, BE_GET, [0; 8])?;
    let race = call_full(c, BE_IFACE, [be2, 0, 0, 0, 0, 0, 0, 0])?;

    let quick = c.lb(QUICK_RACE) != 0;
    let gm = gm_ptr(c);
    if quick && read_game_mode_man(c, gm, |m| m.heat_num) != 3 {
        with_game_mode_man(c, gm, |m| m.heat_num = 3);
        with_race_handler(c, self_low, |h| h.heat3_ready = 0);
    }
    let gm = gm_ptr(c);
    let state = with_game_mode_man(c, gm, |m| {
        let state = m.heat_num as i64;
        m.point_target = 0;
        m.has_point_target = 0;
        state
    });

    if state == 2 {
        with_game_mode_man(c, gm, |m| {
            m.sim_ai = 0;
            m.number_ai = 5;
            m.is_last_heat = 0;
        });
        if read_race_handler(c, self_low, |h| h.heat2_ready) == 0 {
            let rider = call_full(c, FUNC_146E98, [player, 0, 0, 0, 0, 0, 0, 0])?;
            let ch = call_full(c, FUNC_147398, [player, rider, 0, 0, 0, 0, 0, 0])?;
            with_race_handler(c, self_low, |h| h.lineup[1][0] = ch as i32);
            fill_others(c, self_full, HSELF_ROWS_A, rider, 0x0023_a2a8)?;
        }
        let gm = gm_ptr(c);
        with_game_mode_man(c, gm, |m| {
            m.next_location = -1;
            m.restore_heat = 2;
            m.next_heat = 2;
        });
        call_full(c, MEMSET, [sx(STANDINGS), 9, 0x28, 0, 0, 0, 0, 0])?;
        call_full(c, MEMSET, [sx(SORT_TIME), 0, 0x28, 0, 0, 0, 0, 0])?;
        memset_lent(c, self_low.wrapping_add(HSELF_ROW_A), 9, 0x28)?;
        clear_heat_fields(c);
        with_race_handler(c, self_low, |h| {
            h.heat2_ready = 1;
            h.heat3_ready = 0;
        });
    } else if state < 3 {
        if state < 0 {
            return Ok(());
        }
        let gm = gm_ptr(c);
        let pick = with_game_mode_man(c, gm, |m| {
            let pick = m.is_event_done == 1;
            m.is_last_heat = 0;
            m.number_ai = 5;
            m.heat_num = 1;
            m.sim_ai = 0;
            pick
        });
        if pick {
            call_full(c, PICK_OPPONENTS, [self_full, 0, 0, 0, 0, 0, 0, 0])?;
            call_full(c, SETUP_RIDER_SLOTS, [self_full, 0, 0, 0, 0, 0, 0, 0])?;
        }
        memset_lent(c, self_low.wrapping_add(HSELF_TBL), 9, HSELF_TBL_LEN)?;
        entry_vcall(c, self_low)?;
        let gm = gm_ptr(c);
        with_game_mode_man(c, gm, |m| {
            m.next_location = -1;
            m.unk_90 = 1;
            m.unk_94 = 0;
            m.next_heat = 1;
            m.restore_heat = 1;
            m.time_limit = 0;
            m.unk_80 = 0;
            m.is_event_done = 0;
            m.is_timed_event = 0;
        });
        with_race_handler(c, self_low, |h| {
            h.heat3_ready = 0;
            h.heat2_ready = 0;
        });
    } else if state == 3 {
        with_game_mode_man(c, gm, |m| {
            m.number_ai = 5;
            m.is_last_heat = 1;
            m.sim_ai = 0;
        });
        if read_race_handler(c, self_low, |h| h.heat3_ready) == 0 {
            if quick {
                call_full(c, PICK_OPPONENTS, [self_full, 0, 0, 0, 0, 0, 0, 0])?;
                let gm = gm_ptr(c);
                with_game_mode_man(c, gm, |m| m.heat_num = 1);
                call_full(c, SETUP_RIDER_SLOTS, [self_full, 0, 0, 0, 0, 0, 0, 0])?;
                let gm = gm_ptr(c);
                with_game_mode_man(c, gm, |m| m.heat_num = 3);
                memset_lent(c, self_low.wrapping_add(HSELF_TBL), 9, HSELF_TBL_LEN)?;
                entry_vcall(c, self_low)?;
            } else {
                let rider = call_full(c, FUNC_146E98, [player, 0, 0, 0, 0, 0, 0, 0])?;
                let ch = call_full(c, FUNC_147398, [player, rider, 0, 0, 0, 0, 0, 0])?;
                with_race_handler(c, self_low, |h| h.lineup[2][0] = ch as i32);
                let rival = call_full(c, FUNC_145750, [race, 0, 0, 0, 0, 0, 0, 0])?;
                with_race_handler(c, self_low, |h| h.lineup[2][1] = rival as i32);
                fill_others(c, self_full, HSELF_ROWS_B, rider, 0x0023_a410)?;
            }
        }
        let gm = gm_ptr(c);
        with_game_mode_man(c, gm, |m| {
            m.next_location = -1;
            m.restore_heat = 3;
            m.next_heat = 3;
        });
        call_full(c, MEMSET, [sx(STANDINGS), 9, 0x28, 0, 0, 0, 0, 0])?;
        call_full(c, MEMSET, [sx(SORT_TIME), 9, 0x28, 0, 0, 0, 0, 0])?;
        memset_lent(c, self_low.wrapping_add(HSELF_ROW_C), 9, 0x28)?;
        clear_heat_fields(c);
        with_race_handler(c, self_low, |h| {
            h.heat3_ready = 1;
            h.heat2_ready = 0;
        });
    }
    Ok(())
}

// --- GameModeMan_StartMode (0x00238160). ------------------------------------------------------

/// `void GameModeMan_StartMode(self, int type)` (0x238160): call the current handler's virtual
/// entry method (vtable slot 3 at `+0x18`), store the event type and the network byte (as the
/// game path), pick the new handler index from the network or offline table (network out of
/// range maps to 8; offline out of range leaves the handler unchanged), set the restart flag and
/// call `GameModeMan_ResetMode(self)`.
pub fn game_mode_man_start_mode(c: &mut Cpu, self_full: u64, type_full: u64) -> R<()> {
    let self_low = self_full as u32;
    let be = call_full(c, BE_GET, [0; 8])?;
    call_full(c, BE_IFACE, [be, 0, 0, 0, 0, 0, 0, 0])?;

    let idx = read_game_mode_man(c, self_low, |m| m.curr_mode_handler as u32);
    let handler = rd32(c, HANDLER_TABLE.wrapping_add(idx.wrapping_shl(2)));
    let vt = rd32(c, handler);
    let delta = c.lh(vt.wrapping_add(0x18)) as u32;
    let method = rd32(c, vt.wrapping_add(0x1c));
    call_full(
        c,
        method,
        [sx(handler.wrapping_add(delta)), 0, 0, 0, 0, 0, 0, 0],
    )?;

    let net = c.lb(QUICK_RACE);
    let next_handler = if net == 2 {
        Some(if type_full < 6 {
            match type_full as u32 {
                0 => 8,
                1..=3 => 9,
                4 => 5,
                5 => 6,
                _ => 8,
            }
        } else {
            8
        })
    } else if type_full < 0xd {
        Some(match type_full as u32 {
            0 => 1,
            1..=3 => 0,
            4 => 5,
            5 => 6,
            6..=8 => 4,
            9..=11 => 7,
            _ => 2,
        })
    } else {
        None
    };
    with_game_mode_man(c, self_low, |m| {
        m.current_game_event = type_full as u32 as i32;
        m.current_game_path = net as u32 as i32;
        if let Some(h) = next_handler {
            m.curr_mode_handler = h;
        }
        m.is_event_done = 1;
    });
    call_full(c, RESET_MODE, [self_full, 0, 0, 0, 0, 0, 0, 0])?;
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

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_gm_handler7_v06(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = gm_handler7_v06(c, arg64(c, 0));
    done_u32(c, ra, r);
}

fn a_game_rand_shuffle(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = game_rand_shuffle(c, arg64(c, 0) as u32, arg64(c, 1) as u32);
    done_void(c, ra, r);
}

fn a_game_mode_man_get_instance(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = game_mode_man_get_instance(c);
    done_u32(c, ra, r);
}

fn a_gm_handler1_reset(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = gm_handler1_reset(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_game_mode_man_start_mode(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = game_mode_man_start_mode(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0023_c560, a_gm_handler7_v06, "GMHandler7_v06"),
    (0x0023_c770, a_game_rand_shuffle, "GameRand_Shuffle"),
    (
        0x0023_7cf8,
        a_game_mode_man_get_instance,
        "GameModeMan_GetInstance",
    ),
    (0x0023_a108, a_gm_handler1_reset, "GMHandler1_Reset"),
    (
        0x0023_8160,
        a_game_mode_man_start_mode,
        "GameModeMan_StartMode",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, Map, fall_back, hook, prev_cell};
    use crate::difftest::hold_live;
    use crate::difftest::{DATA, GAME_GP, Rng, fill, maybe_stale};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, GP, RA, V0};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::gamemode::{GameModeMan, PointHandler, RaceHandler};
    use ssx3_game_base::race::{Rider, RiderMetrix};

    // The offsets of typed fields, to fill the block.
    const RIDER_METRIX: u32 = 0x790;
    const METRIX_SCORE: u32 = 0x198;

    const RACE_RIDER0: u32 = 0x28;

    const GAME_RACE: u32 = 0x0c;

    /// This module's gate word and magic (`target/gate/native/n24/gates.tsv` row `gamemode_3`).
    const GATE: u32 = DATA + 0x3490;
    const MAGIC: u32 = 0x5e24_001a;

    /// This module's private fixture range: `DATA + 0xd4_0000 .. DATA + 0xd8_0000`.
    const F: u32 = DATA + 0xd4_0000;
    const RESULT: u32 = F;
    const CFG: u32 = F + 0x100;
    const SELF: u32 = F + 0x1000;
    const GM: u32 = F + 0x2000;
    const VT: u32 = F + 0x3000;
    const WORLD: u32 = F + 0x5000;
    const GAME: u32 = F + 0x5100;
    const RACE: u32 = F + 0x5200;
    const RIDER: u32 = F + 0x6000;
    const METRIX: u32 = F + 0x7000;
    const ARR: u32 = F + 0x8000;

    /// Fixture-controlled callee results (64-bit unless noted).
    const CFG_BE: u32 = 0x00;
    const CFG_PLAYER: u32 = 0x08;
    const CFG_RACE: u32 = 0x10;
    const CFG_STATE: u32 = 0x18;
    const CFG_SHOW: u32 = 0x20;
    const CFG_RIDER: u32 = 0x28;
    const CFG_CHAR: u32 = 0x30;
    const CFG_RIVAL: u32 = 0x38;
    /// Allocation fault-injection mask (bit n: the n-th alloc call returns 0) and call counter.
    const CFG_ALLOC_ZERO: u32 = 0x40;
    const CFG_ALLOC_COUNT: u32 = 0x44;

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

    gated_fake!(fake_be_get, 0x0014_dc80, s01, f_0014dc80__generated);
    gated_fake!(fake_be_iface, 0x0014_dd58, s01, f_0014dd58__generated);
    gated_fake!(fake_func_144be0, 0x0014_4be0, s01, f_00144be0__generated);
    gated_fake!(fake_func_145668, 0x0014_5668, s01, f_00145668__generated);
    gated_fake!(fake_func_145750, 0x0014_5750, s01, f_00145750__generated);
    gated_fake!(fake_func_146e98, 0x0014_6e98, s01, f_00146e98__generated);
    gated_fake!(fake_func_147398, 0x0014_7398, s01, f_00147398__generated);
    gated_fake!(fake_func_1195d8, 0x0011_95d8, s00, f_001195d8__generated);
    gated_fake!(fake_game_rand_next, 0x0023_7cd8, s06, f_00237cd8__generated);
    gated_fake!(fake_reset_mode, 0x0023_82d8, s06, f_002382d8__generated);
    gated_fake!(fake_pick_opponents, 0x0023_a4f0, s06, f_0023a4f0__generated);
    gated_fake!(
        fake_setup_rider_slots,
        0x0023_a668,
        s06,
        f_0023a668__generated
    );
    gated_fake!(fake_alloc, 0x0031_7d70, s10, f_00317d70__generated);
    gated_fake!(fake_memset, 0x0041_6210, s15, f_00416210__generated);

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
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00144BE0),
                fake_func_144be0,
                prev_cell(fake_func_144be0),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00145668),
                fake_func_145668,
                prev_cell(fake_func_145668),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00145750),
                fake_func_145750,
                prev_cell(fake_func_145750),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00146E98),
                fake_func_146e98,
                prev_cell(fake_func_146e98),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00147398),
                fake_func_147398,
                prev_cell(fake_func_147398),
            );
            hook(
                addr_of_mut!(ssx3_ee::s00::OVERRIDE_001195D8),
                fake_func_1195d8,
                prev_cell(fake_func_1195d8),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_00237CD8),
                fake_game_rand_next,
                prev_cell(fake_game_rand_next),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_002382D8),
                fake_reset_mode,
                prev_cell(fake_reset_mode),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_0023A4F0),
                fake_pick_opponents,
                prev_cell(fake_pick_opponents),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_0023A668),
                fake_setup_rider_slots,
                prev_cell(fake_setup_rider_slots),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317D70),
                fake_alloc,
                prev_cell(fake_alloc),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_00416210),
                fake_memset,
                prev_cell(fake_memset),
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

    /// The shared boundary map for the two callees whose fixture-controlled answers drive
    /// branches: BE and BE-interface answers come from CFG (the player interface for a1 == 1,
    /// the race/other interface otherwise); the event state, HUD value, human rider, character
    /// and peak rival answers also come from CFG. Everything else is the deterministic fake.
    fn answer_map(c: &mut Cpu, r: &[u64; 7]) -> Map {
        match r[0] as u32 {
            BE_GET => Map::AsWith(*r, c.bus.read64(CFG + CFG_BE)),
            BE_IFACE => {
                let v = if r[2] as u32 == 1 {
                    c.bus.read64(CFG + CFG_PLAYER)
                } else {
                    c.bus.read64(CFG + CFG_RACE)
                };
                Map::AsWith(*r, v)
            }
            FUNC_144BE0 => Map::AsWith(*r, c.bus.read64(CFG + CFG_STATE)),
            FUNC_145668 => Map::AsWith(*r, c.bus.read64(CFG + CFG_SHOW)),
            FUNC_146E98 => Map::AsWith(*r, c.bus.read64(CFG + CFG_RIDER)),
            FUNC_147398 => Map::AsWith(*r, c.bus.read64(CFG + CFG_CHAR)),
            FUNC_145750 => Map::AsWith(*r, c.bus.read64(CFG + CFG_RIVAL)),
            _ => fakes::kernel_map(c, r),
        }
    }

    /// Allocation fault injection for the singleton fixture: the allocator answers null for the
    /// call indices whose bit is set in CFG_ALLOC_ZERO; the call sequence is counted in RAM so
    /// both sides see the same pattern.
    fn alloc_map(c: &mut Cpu, r: &[u64; 7]) -> Map {
        if r[0] as u32 == ALLOC {
            let n = c.bus.read32(CFG + CFG_ALLOC_COUNT);
            c.bus.write32(CFG + CFG_ALLOC_COUNT, n + 1);
            if n < 32 && (c.bus.read32(CFG + CFG_ALLOC_ZERO) >> n) & 1 != 0 {
                return Map::AsWith(*r, 0);
            }
        }
        Map::Keep
    }

    // --- GMHandler7_v06. ----------------------------------------------------------------------
    // Branches: event state signed-64-bit in 17..=21 vs out of range (16, 22, negative,
    // noncanonical high word), the event-mode byte's sign, signed 16-bit offset zero vs
    // nonzero, the event count's 16-bit wrap (0xffff + 1), the HUD value zero vs nonzero
    // (including low-word-zero/high-word-nonzero and negative products), and the first rider's
    // metrix subtraction. The generated twin's unwind returns are not reached (`fake_det`
    // always returns to `ra`).

    pair_u64!(
        old_gm_handler7_v06,
        new_gm_handler7_v06,
        ssx3_ee::s06::f_0023c560__generated,
        a_gm_handler7_v06
    );

    #[test]
    fn gm_handler7_v06_boundary() {
        fakes::boundary_mapped(
            old_gm_handler7_v06,
            new_gm_handler7_v06,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0023_c560);
                put64(c, CFG + CFG_BE, full64(&mut r));
                put64(c, CFG + CFG_RACE, full64(&mut r));
                let state = match seed % 8 {
                    0 => 16u64,
                    1 => 17,
                    2 => 21,
                    3 => 22,
                    4 => 0xffff_ffff_ffff_fff1,
                    5 => 0x0000_0001_0000_0011,
                    6 => 0xffff_ffff_0000_0011,
                    _ => ((seed % 30) as u64).wrapping_sub(5),
                };
                put64(c, CFG + CFG_STATE, state);
                let show = match (seed / 8) % 6 {
                    0 => 0u64,
                    1 => 1,
                    2 => 0x0100_0000,
                    3 => 0x8000_0001,
                    4 => 0xffff_ffff_0000_0000,
                    _ => full64(&mut r),
                };
                put64(c, CFG + CFG_SHOW, show);
                let count = match (seed / 3) % 4 {
                    0 => 0u16,
                    1 => 1,
                    2 => 0xffff,
                    _ => r.next_u32() as u16,
                };
                let offset = match (seed / 5) % 4 {
                    0 => 0u16,
                    1 => 7,
                    2 => 0xffff,
                    _ => 0x8000u16,
                };
                put16(c, SELF + PH_COUNT, count);
                put16(c, SELF + PH_OFFSET, offset);
                put8(
                    c,
                    0x0053_5c12,
                    match seed % 6 {
                        0 => 0,
                        1 => 1,
                        2 => 0x80,
                        3 => 0xff,
                        _ => r.next_u32() as u8,
                    },
                );
                put32(c, GAME_GP.wrapping_sub(0x848), WORLD);
                put32(c, WORLD + WORLD_GAME, GAME);
                put32(c, GAME + GAME_RACE, RACE);
                put32(c, RACE + RACE_RIDER0, RIDER);
                put32(c, RIDER + RIDER_METRIX, METRIX);
                put32(c, METRIX + METRIX_SCORE, r.next_u32());
                hold_live::<Rider>(c, RIDER);
                hold_live::<RiderMetrix>(c, METRIX);
                c.g[A0][0] = ptr_hi(SELF, high_bits(&mut r, seed));
                maybe_stale::<PointHandler>(c, &mut r, SELF);
            },
            answer_map,
            &[],
        );
    }

    // --- GameRand_Shuffle. --------------------------------------------------------------------
    // Branches: every one of the 25 rounds, two GMrand draws and the modulo-n remainder for
    // n in {1, 2, 3, 5, 7, 10, 16, 25}; array pointer with/without high bits; swaps including
    // equal indices. Event delivery (cycle-driven) is never due in the fixture; the twin's
    // `if (s1 == 0)` guards have identical arms (no observable branch) and a zero count is not
    // passed (it would use the dividend as index); typed-only `divu_rem` handles it as the
    // test CPU's `divu` does.

    pair_void!(
        old_game_rand_shuffle,
        new_game_rand_shuffle,
        ssx3_ee::s06::f_0023c770__generated,
        a_game_rand_shuffle
    );

    #[test]
    fn game_rand_shuffle_boundary() {
        fakes::boundary(
            old_game_rand_shuffle,
            new_game_rand_shuffle,
            24,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0023_c770);
                for i in 0..25u32 {
                    put32(c, ARR + 4 * i, r.next_u32() ^ seed);
                }
                c.g[A0][0] = ptr_hi(ARR, high_bits(&mut r, seed));
                let n = [1u64, 2, 3, 5, 7, 10, 16, 25][(seed % 8) as usize];
                c.g[A1][0] = if seed % 2 == 0 {
                    n
                } else {
                    n | 0x1234_5678_0000_0000
                };
            },
        );
    }

    // --- GameModeMan_GetInstance. -------------------------------------------------------------
    // Branches: existing instance; manager null vs non-null; every handler slot's
    // empty-vs-taken check; single-attempt slots 1, 2, 5, 6, 8; retry slots 0, 4, 7, 9 with first,
    // second and third attempt succeeding or all failing; the second-pass allocation for slots
    // 5 and 6 (skipped when present, retried when absent, failing again or succeeding). The
    // fake allocator never returns null unless the fault-injection map forces it.

    pair_u64!(
        old_game_mode_man_get_instance,
        new_game_mode_man_get_instance,
        ssx3_ee::s06::f_00237cf8__generated,
        a_game_mode_man_get_instance
    );

    #[test]
    fn game_mode_man_get_instance_boundary() {
        fakes::boundary_mapped(
            old_game_mode_man_get_instance,
            new_game_mode_man_get_instance,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0023_7cf8);
                put32(c, CFG + CFG_ALLOC_COUNT, 0);
                let existing = seed == 0;
                put32(
                    c,
                    GAME_GP.wrapping_sub(0x484),
                    if existing { 0x8000_1000 } else { 0 },
                );
                put32(c, GAME_GP.wrapping_sub(0x480), r.next_u32());
                let mask: u32 = match seed {
                    1 => 0,
                    2 => 0x000f_ffff,                     // every allocation fails
                    3 => 1 << 0,                          // manager allocation fails
                    4 => 1 << 1,                          // slot 0 attempt 2 succeeds
                    5 => (1 << 1) | (1 << 2),             // slot 0 attempt 3 succeeds
                    6 => (1 << 1) | (1 << 2) | (1 << 3),  // slot 0 fails all three
                    7 => 1 << 2,                          // slot 1 fails
                    8 => 1 << 3,                          // slot 2 fails
                    9 => 1 << 4,  // slot 5 first pass fails, second succeeds
                    10 => 1 << 5, // slot 4 attempt 2 succeeds
                    11 => (1 << 5) | (1 << 6), // slot 4 attempt 3 succeeds
                    12 => (1 << 5) | (1 << 6) | (1 << 7), // slot 4 fails all three
                    13 => 1 << 6, // slot 6 first pass fails, second succeeds
                    14 => 1 << 7, // slot 7 attempt 2 succeeds
                    15 => (1 << 7) | (1 << 8), // slot 7 attempt 3 succeeds
                    16 => (1 << 7) | (1 << 8) | (1 << 9), // slot 7 fails all three
                    17 => 1 << 8, // slot 8 fails
                    18 => 1 << 9, // slot 9 attempt 2 succeeds
                    19 => (1 << 9) | (1 << 10), // slot 9 attempt 3 succeeds
                    20 => (1 << 9) | (1 << 10) | (1 << 11), // slot 9 fails all three
                    21 => (1 << 4) | (1 << 10), // slot 5 fails both passes
                    22 => (1 << 6) | (1 << 10), // slot 6 fails both passes
                    _ => 0,
                };
                put32(c, CFG + CFG_ALLOC_ZERO, mask);
                // The table is not cleared by the fake memset: seed every handler slot as taken
                // on the skip seeds, empty on the allocation-focus seeds, and mixed otherwise.
                for slot in 0..10u32 {
                    let v = if (23..=31).contains(&seed) {
                        if (seed >> slot) & 1 != 0 {
                            F + 0x9000 + 0x40 * slot
                        } else {
                            0
                        }
                    } else {
                        0
                    };
                    put32(c, HANDLER_TABLE + 4 * slot, v);
                }
            },
            alloc_map,
            &[],
        );
    }

    // --- GMHandler1_Reset. --------------------------------------------------------------------
    // Branches: the heat copy and the quick-race force to state 3; state < 0, 0/1, 2, 3 and >3;
    // gm->f84 == 1 vs not (PickOpponents/SetupRiderSlots); self+0x8 and self+0xc zero vs nonzero
    // in states 2 and 3; the quick and non-quick state-3 rebuild; the three-entry fill loop's
    // skip (rider equals the sort-order entry), names-nonzero and fallback-to-aiChars paths for
    // both states; the vtable entry call with positive/negative deltas; all three sets of
    // memsets and the manager field stores. Event back edges and unwind returns are not
    // reached (events never due, `fake_det` always returns).

    pair_void!(
        old_gm_handler1_reset,
        new_gm_handler1_reset,
        ssx3_ee::s06::f_0023a108__generated,
        a_gm_handler1_reset
    );

    #[test]
    fn gm_handler1_reset_boundary() {
        fakes::boundary_mapped(
            old_gm_handler1_reset,
            new_gm_handler1_reset,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0023_a108);
                fill(c, &mut r, SELF, 0x40);
                fill(c, &mut r, GM, 0x40);
                put32(c, SELF, VT);
                let delta = ((r.next_u32() % 0x20) as i16 - 0x10) * 4;
                put16(c, VT + 0x28, delta as u16);
                put16(c, VT + 0x2a, 0);
                put32(c, VT + 0x2c, fakes::FAKE);
                put32(c, GAME_GP.wrapping_sub(0x480), GM);
                put32(c, GAME_GP.wrapping_sub(0x848), WORLD);
                put32(c, WORLD + WORLD_GAME, GAME);
                put32(c, GAME + GAME_RACE, RACE);

                let case = seed % 24;
                let (quick, heat, pick, self8, selfc) = match case {
                    0 => (0u8, 0u32, 0u32, 0u32, 0u32),
                    1 => (0, 1, 1, 0, 0),
                    2 => (0, 2, 0, 0, 0),
                    3 => (0, 2, 0, 1, 1),
                    4 => (0, 2, 0, 0, 0),
                    5 => (0, 3, 0, 0, 1),
                    6 => (0, 3, 0, 0, 0),
                    7 => (0, 3, 0, 0, 0),
                    8 => (1, 0, 0, 0, 0),
                    9 => (1, 3, 0, 0, 1),
                    10 => (0, 4, 0, 0, 0),
                    11 => (0, u32::MAX, 0, 0, 0),
                    12 => (0, 0x8000_0000, 0, 0, 0),
                    13 => (0, 2, 0, 0, 0),
                    14 => (1, 0, 0, 0, 1),
                    15 => (0, 1, 2, 0, 0),
                    16 => (0, 0, 1, 0, 0),
                    17 => (0, 2, 0, 0, 0),
                    18 => (0, 3, 0, 0, 0),
                    19 => (2, 1, 0, 0, 0),
                    20 => (0x80, 0, 0, 0, 0),
                    21 => (0, 0x7fff_ffff, 0, 0, 0),
                    22 => (0, 0xffff_fffe, 0, 0, 0),
                    _ => (0, 2, 0, 0, 0),
                };
                put8(c, QUICK_RACE, quick);
                put32(c, GM + GM_ROUND, heat);
                put32(c, GM, r.next_u32());
                put32(c, GM + GM_F84, pick);
                put32(c, SELF + HSELF_F8, self8);
                put32(c, SELF + HSELF_FC, selfc);
                // Manager character lookup tables: random with selected zero names slots to
                // reach the aiChars fallback.
                for i in 0..10u32 {
                    put32(c, GM + GM_NAMES + 4 * i, r.next_u32() | 1);
                    put32(c, GM + GM_AI_CHARS + 4 * i, r.next_u32() | 1);
                }
                let mixed = matches!(case, 17 | 18);
                for i in 0..10u32 {
                    if mixed && i % 2 == 0 || matches!(case, 4 | 7) {
                        put32(c, GM + GM_NAMES + 4 * i, 0);
                    }
                    if mixed && i % 3 == 1 {
                        put32(c, GM + GM_AI_CHARS + 4 * i, 0);
                    }
                }
                // Sort-order entries 0..2 (0..9 so the indexes stay inside the character tables).
                let skip_entry = matches!(case, 2 | 6 | 13);
                put32(c, SORT_ORDER, if skip_entry { 3 } else { 0 });
                put32(c, SORT_ORDER + 4, if mixed { 5 } else { 1 });
                put32(c, SORT_ORDER + 8, if mixed { 4 } else { 2 });
                // Fixture-controlled callee answers.
                put64(c, CFG + CFG_BE, full64(&mut r));
                put64(
                    c,
                    CFG + CFG_PLAYER,
                    ptr_hi(F + 0x5000, high_bits(&mut r, seed)),
                );
                put64(
                    c,
                    CFG + CFG_RACE,
                    ptr_hi(F + 0x5100, high_bits(&mut r, seed / 2)),
                );
                let rider = if skip_entry || matches!(case, 2 | 6) {
                    3u64
                } else if matches!(case, 4 | 7) {
                    0x0000_0001_0000_0007 // noncanonical: never equals a sign-extended lw entry
                } else {
                    full64(&mut r)
                };
                put64(c, CFG + CFG_RIDER, rider);
                put64(c, CFG + CFG_CHAR, full64(&mut r));
                put64(c, CFG + CFG_RIVAL, full64(&mut r));
                c.g[A0][0] = ptr_hi(SELF, high_bits(&mut r, seed));
                maybe_stale::<GameModeMan>(c, &mut r, GM);
                maybe_stale::<RaceHandler>(c, &mut r, SELF);
            },
            answer_map,
            &[],
        );
    }

    // --- GameModeMan_StartMode. ---------------------------------------------------------------
    // Branches: network byte 2 vs other values (0, 1, 3, 0x80, 0xff; sign-extended store at
    // self+0xc); the unsigned 64-bit type range check on both tables (every network target 0..5
    // and offline target 0..12, plus out-of-range types 6/13, negative, and noncanonical high
    // words); the current handler's vtable slot 3 with positive and negative deltas; the
    // out-of-range offline path leaving self+4 untouched; the whole incoming self forwarded to
    // ResetMode. The jump tables are written from the original image's `.rodata`.

    pair_void!(
        old_game_mode_man_start_mode,
        new_game_mode_man_start_mode,
        ssx3_ee::s06::f_00238160__generated,
        a_game_mode_man_start_mode
    );

    #[test]
    fn game_mode_man_start_mode_boundary() {
        const NET_TABLE: [u32; 6] = [
            0x0023_81f0,
            0x0023_81f8,
            0x0023_8208,
            0x0023_8200,
            0x0023_8210,
            0x0023_8218,
        ];
        const OFFLINE_TABLE: [u32; 13] = [
            0x0023_8254,
            0x0023_824c,
            0x0023_824c,
            0x0023_824c,
            0x0023_8264,
            0x0023_8284,
            0x0023_826c,
            0x0023_8274,
            0x0023_827c,
            0x0023_828c,
            0x0023_828c,
            0x0023_828c,
            0x0023_825c,
        ];
        fakes::boundary(
            old_game_mode_man_start_mode,
            new_game_mode_man_start_mode,
            108,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0023_8160);
                for (i, v) in NET_TABLE.iter().enumerate() {
                    put32(c, 0x0047_c0d0 + 4 * i as u32, *v);
                }
                for (i, v) in OFFLINE_TABLE.iter().enumerate() {
                    put32(c, 0x0047_c0f0 + 4 * i as u32, *v);
                }
                let idx = r.next_u32() % 10;
                let handler = F + 0x4000 + 0x100 * idx;
                put32(c, SELF, VT);
                put32(c, SELF + GM_HANDLER, idx);
                put32(c, HANDLER_TABLE + 4 * idx, handler);
                put32(c, handler, VT);
                let delta = ((r.next_u32() % 0x20) as i16 - 0x10) * 4;
                put16(c, VT + 0x18, delta as u16);
                put16(c, VT + 0x1a, 0);
                put32(c, VT + 0x1c, fakes::FAKE);
                let net = [0u8, 1, 2, 3, 0x80, 0xff][(seed % 6) as usize];
                put8(c, QUICK_RACE, net);
                let ty = if net == 2 {
                    match ((seed / 6) % 12) as usize {
                        n @ 0..=5 => n as u64,
                        6 => 6,
                        7 => 13,
                        8 => 0xffff_ffff_ffff_ffff,
                        9 => 0x0000_0001_0000_0003,
                        10 => 0x8000_0000,
                        _ => full64(&mut r),
                    }
                } else {
                    match ((seed / 6) % 18) as usize {
                        n @ 0..=12 => n as u64,
                        13 => 13,
                        14 => 0xffff_ffff_ffff_ffff,
                        15 => 0x0000_0001_0000_0004,
                        16 => 0xffff_ffff_0000_0004,
                        _ => full64(&mut r),
                    }
                };
                c.g[A0][0] = ptr_hi(SELF, high_bits(&mut r, seed));
                c.g[A1][0] = ty;
                // `self` is the manager.
                maybe_stale::<GameModeMan>(c, &mut r, SELF);
            },
        );
    }
}
