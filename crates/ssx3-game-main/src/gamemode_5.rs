//! `gamemode_5` (main loop and game modes), native (`docs/plans/single-loop.md`, cluster n24,
//! list `list-n24-main-gamemode-5`): the big-air handler's rider-finished callback and
//! standings fill, the race-handler reset, and the slope handler's rider-finished callback.
//!
//! The game-mode manager (`gp-0x480`), the world -> game -> race chain (`gp-0x848`), the
//! standings/out/place tables (`0x536640`/`0x5366a8`/`0x536730`) and the handler objects stay in
//! guest RAM at their original layouts and are reached through the named offsets below. Calls
//! into code that is still register-level go through `call_full` by address with whole 64-bit
//! argument lanes (same-unit calls included, so the call logs match the generated bodies').
//! V-table methods use the slot's signed halfword `this` adjustment (`call_virtual`).
//!
//! The rider stats struct copy (`0xac` bytes from `metrix + 0xfc` to the frame) only feeds one
//! little-endian word at stats offset `0x9c`; the typed bodies read that word bytewise from
//! `metrix + 0x198` instead of copying the struct onto the guest stack. The finish-time test
//! uses the PS2 float order (`FpuF32::ZERO.le(finish)`), and the final place factor reads the
//! two float constants from their `gp-0x515c` / `gp-0x5158` slots.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, the stale
//! argument registers and scratch values the old bodies leave for callees that ignore them, the
//! old `LO`/`HI` leftovers of `mult`, and the incidental `v0` of void paths (the adapters leave
//! the last callee result untouched). Kernel services: none. No function is held out of `TYPED`.

use crate::abi::arg64;
use crate::call::{call_ptr, Unwound, JOB_RA};
use crate::events::{deliver_event_here, event_due};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;
use ssx3_game_base::race::GameModule;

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
/// Race fields: rider pointers, the player array pointer and the last rider index.
const RACE_RIDERS: u32 = 0x28;
const RACE_PLAYERS: u32 = 0x40;
const RACE_LAST: u32 = 0x80;
/// The player object's rider pointer (`players[0] + 0x18`).
const PLAYER_RIDER: u32 = 0x18;
/// `cRider` fields: metrix pointer, finish time, did-not-finish flag, the per-rider flag at
/// `+0x100` and the final place factor at `+0x2f8`.
const RIDER_METRIX: u32 = 0x790;
const RIDER_FINISH_TIME: u32 = 0x470;
const RIDER_DNF: u32 = 0x480;
const RIDER_FLAG_100: u32 = 0x100;
const RIDER_LOSS_FACTOR: u32 = 0x2f8;
/// The copied rider stats start at `metrix + 0xfc` and the used word is at offset `0x9c`.
const METRIX_STATS: u32 = 0xfc;
const STATS_OFFSET: u32 = 0x9c;
/// The handler's per-heat time rows: row 0 at `self + 4`, row stride `0x28`.
const SELF_T_BASE: u32 = 0x04;
const T_ROW: u32 = 0x28;

/// `cGameModeMan` field offsets.
const GM_MODE: u32 = 0x00;
const GM_COUNT: u32 = 0x10;
const GM_SIM_AI: u32 = 0x14;
const GM_CHARS: u32 = 0x18;
const GM_F6C: u32 = 0x6c;
const GM_F70: u32 = 0x70;
const GM_F74: u32 = 0x74;
const GM_F78: u32 = 0x78;
const GM_F7C: u32 = 0x7c;
const GM_F80: u32 = 0x80;
const GM_F84: u32 = 0x84;
const GM_F88: u32 = 0x88;
const GM_F8C: u32 = 0x8c;
const GM_F90: u32 = 0x90;
const GM_F94: u32 = 0x94;
const GM_F98: u32 = 0x98;
const GM_F9C: u32 = 0x9c;

/// Handler v-table slot of the `void(void*)` reset callback (`vt + 0x20`).
const VT_SLOT_4: u32 = 0x20;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

/// Read a little-endian word from any (possibly 4-mod-8 but never unaligned-4) address, as the
/// old `ldl`/`ldr` struct copy preserves it.
#[inline]
fn rd32_bytes(c: &mut Cpu, a: u32) -> u32 {
    let b0 = c.bus.read8(a) as u32;
    let b1 = c.bus.read8(a.wrapping_add(1)) as u32;
    let b2 = c.bus.read8(a.wrapping_add(2)) as u32;
    let b3 = c.bus.read8(a.wrapping_add(3)) as u32;
    b0 | (b1 << 8) | (b2 << 16) | (b3 << 24)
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
    rd32(c, race.wrapping_add(RACE_RIDERS).wrapping_add(idx_off))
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

/// `dst[i] = *src` for `i = 0..count + 1`, re-reading the manager's count each pass and
/// delivering a due event at the loop's head address.
fn copy_one(c: &mut Cpu, mut src: u32, mut dst: u32, gm: u32, head: u32) {
    let limit = sx(rd32(c, gm.wrapping_add(GM_COUNT)).wrapping_add(1)) as i64;
    if limit <= 0 {
        return;
    }
    let mut counter: u64 = 0;
    loop {
        let w = rd32(c, src);
        counter = sx((counter as u32).wrapping_add(1));
        src = src.wrapping_add(4);
        c.sw(dst, w as u64);
        let limit_now = sx(rd32(c, gm.wrapping_add(GM_COUNT)).wrapping_add(1)) as i64;
        let more = (counter as i64) < limit_now;
        dst = dst.wrapping_add(4);
        if !more {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, head);
        }
    }
}

/// `dst[i] = *a + *b` for `i = 0..count + 1`, with the manager's count re-read each pass.
fn copy_sum(c: &mut Cpu, mut a: u32, mut b: u32, mut dst: u32, gm: u32, head: u32) {
    let limit = sx(rd32(c, gm.wrapping_add(GM_COUNT)).wrapping_add(1)) as i64;
    if limit <= 0 {
        return;
    }
    let mut counter: u64 = 0;
    loop {
        let va = rd32(c, a);
        counter = sx((counter as u32).wrapping_add(1));
        let vb = rd32(c, b);
        a = a.wrapping_add(4);
        b = b.wrapping_add(4);
        c.sw(dst, va.wrapping_add(vb) as u64);
        let limit_now = sx(rd32(c, gm.wrapping_add(GM_COUNT)).wrapping_add(1)) as i64;
        let more = (counter as i64) < limit_now;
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
fn set_rider_flag(c: &mut Cpu, idx_off: u32, value: u64) {
    let rider = rider_at(c, idx_off);
    c.sw(rider.wrapping_add(RIDER_FLAG_100), value);
}

// --- GMHandler0_OnRiderFinished (0x00239230). --------------------------------------------------

/// Mode 1: copy the round-1 + round-2 sums into the standings, sort, advance the restore heat,
/// copy heat 0 back, sort again when the rider is still placed at 3 or worse, and set or clear
/// the rider's flag.
fn gm0_finish_case1(c: &mut Cpu, this: u32, gm: u32, idx_off: u32) -> R<()> {
    let f70 = rd32(c, gm.wrapping_add(GM_F70));
    c.sw(gm.wrapping_add(GM_F74), f70 as u64);
    copy_sum(
        c,
        this.wrapping_add(SELF_T_BASE),
        this.wrapping_add(SELF_T_BASE + T_ROW),
        STANDINGS,
        gm,
        0x0023_9488,
    );
    let gm_now = gm_ptr(c);
    let count = rd32(c, gm_now.wrapping_add(GM_COUNT));
    sort_by_score(c, gm_now, sx(count.wrapping_add(1)))?;

    let gm_after = gm_ptr(c);
    let place_slot = PLACE_TABLE.wrapping_add(idx_off);
    let next_heat = if (c.lw(place_slot) as i64) < 3 {
        3u32
    } else {
        rd32(c, gm_after).wrapping_add(1)
    };
    c.sw(gm_after.wrapping_add(GM_F70), next_heat as u64);
    copy_one(
        c,
        this.wrapping_add(SELF_T_BASE),
        STANDINGS,
        gm_after,
        0x0023_9518,
    );

    let one = if (c.lw(place_slot) as i64) < 3 {
        true
    } else {
        let gm2 = gm_ptr(c);
        let count2 = rd32(c, gm2.wrapping_add(GM_COUNT));
        sort_by_score(c, gm2, sx(count2.wrapping_add(1)))?;
        (c.lw(place_slot) as i64) < 3
    };
    set_rider_flag(c, idx_off, if one { 1 } else { 0 });
    Ok(())
}

/// Mode 2: sums, sort, copy heat 1 into the standings, then advance the heat or fall back to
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
        this.wrapping_add(SELF_T_BASE),
        this.wrapping_add(SELF_T_BASE + T_ROW),
        STANDINGS,
        gm,
        0x0023_95d8,
    );
    let gm_now = gm_ptr(c);
    let count = rd32(c, gm_now.wrapping_add(GM_COUNT));
    sort_by_score(c, gm_now, sx(count.wrapping_add(1)))?;
    let gm2 = gm_ptr(c);
    copy_one(
        c,
        this.wrapping_add(SELF_T_BASE + T_ROW),
        STANDINGS,
        gm2,
        0x0023_9638,
    );

    let gm3 = gm_ptr(c);
    let place_slot = PLACE_TABLE.wrapping_add(idx_off);
    let f70 = rd32(c, gm3.wrapping_add(GM_F70));
    c.sw(gm3.wrapping_add(GM_F74), f70 as u64);
    let place = c.lw(place_slot);
    if (place as i64) < 3 {
        c.sw(gm3.wrapping_add(GM_F70), 3);
        set_rider_flag(c, idx_off, 1);
        if quick == 0 && place == 0 {
            let _ = call_full(c, PLAYER_ROUTE_A, [player, 0, 0, 0, 0, 0, 0, 0])?;
        }
    } else {
        c.sw(gm3.wrapping_add(GM_F70), 1);
        set_rider_flag(c, idx_off, 0);
        if quick == 0 {
            let _ = call_full(c, PLAYER_ROUTE_B, [player, 0, 0, 0, 0, 0, 0, 0])?;
        }
    }
    Ok(())
}

/// Mode 3: mark the event done, estimate the missing scores of the riders, copy heat 2 into
/// the standings, sort, lock the event or reset the heat, and update the rider's flag and
/// single-player callback.
fn gm0_finish_case3(
    c: &mut Cpu,
    this: u32,
    gm: u32,
    idx_off: u32,
    quick: u64,
    player: u64,
) -> R<()> {
    c.sw(gm.wrapping_add(GM_F9C), 1);
    let race = race_ptr(c);
    let last_plus = rd32(c, race.wrapping_add(RACE_LAST)).wrapping_add(1);
    let bound = sx(last_plus) as i64;
    if bound > 0 {
        let mut i: u64 = 0;
        let mut dest = this.wrapping_add(SELF_T_BASE + 2 * T_ROW);
        loop {
            let race_i = race_ptr(c);
            let idx_i = (i as u32).wrapping_shl(2);
            let rider = rd32(c, race_i.wrapping_add(RACE_RIDERS).wrapping_add(idx_i));
            let bits = rd32(c, rider.wrapping_add(RIDER_FINISH_TIME));
            let done = FpuF32::ZERO.le(FpuF32(bits));
            i = sx((i as u32).wrapping_add(1));
            if !done {
                let score = call_full(c, RIDER_ESTIMATE_SCORE, [sx(rider), 0, 0, 0, 0, 0, 0, 0])?;
                c.sw(dest, score);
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
        this.wrapping_add(SELF_T_BASE + 2 * T_ROW),
        STANDINGS,
        gm_copy,
        0x0023_9780,
    );
    let gm_sort = gm_ptr(c);
    let count = rd32(c, gm_sort.wrapping_add(GM_COUNT));
    sort_by_score(c, gm_sort, sx(count.wrapping_add(1)))?;

    let gm2 = gm_ptr(c);
    let old_f70 = rd32(c, gm2.wrapping_add(GM_F70));
    c.sw(gm2.wrapping_add(GM_F74), old_f70 as u64);
    let lost = !((c.lw(PLACE_TABLE.wrapping_add(idx_off)) as i64) < 3);
    if quick != 0 || lost {
        c.sw(gm2.wrapping_add(GM_F70), 3);
    } else {
        c.sw(gm2.wrapping_add(GM_F74), 0);
        c.sw(gm2.wrapping_add(GM_F70), 0);
    }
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

/// `void GMHandler0_OnRiderFinished(self, int idx)` (0x239230): record rider `idx`'s finish
/// time (or 0 for a DNF, with the out flag) in the handler's time row and out table, then,
/// once the race is active, run the mode-specific standings update and place factor.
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
    let rider0 = rd32(c, race0.wrapping_add(RACE_RIDERS).wrapping_add(idx_off));
    let metrix = rd32(c, rider0.wrapping_add(RIDER_METRIX));
    let stats_time = rd32_bytes(
        c,
        metrix.wrapping_add(METRIX_STATS).wrapping_add(STATS_OFFSET),
    );

    let dnf_rider = rider_at(c, idx_off);
    let dnf = rd32(c, dnf_rider.wrapping_add(RIDER_DNF));
    let gm = gm_ptr(c);
    let heat = rd32(c, gm.wrapping_add(GM_MODE)).wrapping_sub(1);
    let row = this
        .wrapping_add(SELF_T_BASE)
        .wrapping_add(heat.wrapping_mul(T_ROW))
        .wrapping_add(idx_off);
    if dnf != 0 {
        c.sw(row, 0);
        c.sw(OUT_FLAGS.wrapping_add(idx_off), 1);
    } else {
        c.sw(row, stats_time as u64);
        c.sw(OUT_FLAGS.wrapping_add(idx_off), 0);
    }

    let __race = race_ptr(c);
    let active = call_full(c, RACE_ACTIVE, [sx(__race), 0, 0, 0, 0, 0, 0, 0])?;
    if active == 0 {
        return Ok(());
    }
    let gm = gm_ptr(c);
    let mode = rd32(c, gm.wrapping_add(GM_MODE));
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
    let player0 = rd32(c, race.wrapping_add(RACE_PLAYERS));
    let factor_rider = rd32(c, player0.wrapping_add(PLAYER_RIDER));
    c.sw(factor_rider.wrapping_add(RIDER_LOSS_FACTOR), bits as u64);
    Ok(())
}

// --- GMHandler2_Reset (0x0023b170). ------------------------------------------------------------

/// `void GMHandler2_Reset(self)` (0x23b170): start a new single-heat event: set the manager
/// fields, clear the character table to -1, seat the human rider's character at the slot from
/// the player interface, call the handler's virtual reset slot (`vt + 0x20`), then set the
/// remaining manager flags and limits.
pub fn gm_handler2_reset(c: &mut Cpu, self_full: u64) -> R<()> {
    let this = self_full as u32;
    let be = call_full(c, BE_GET, [0; 8])?;
    let player = call_full(c, BE_IFACE, [be, 1, 0, 0, 0, 0, 0, 0])?;

    let gm = gm_ptr(c);
    c.sw(gm, 1);
    c.sw(gm.wrapping_add(GM_F98), 1);
    c.sw(gm.wrapping_add(GM_COUNT), 0);
    c.sw(gm.wrapping_add(GM_SIM_AI), 0);
    let _ = call_full(
        c,
        MEMSET,
        [sx(gm.wrapping_add(GM_CHARS)), u64::MAX, 0x28, 0, 0, 0, 0, 0],
    )?;
    let slot = call_full(c, PLAYER_SLOT, [player, 0, 0, 0, 0, 0, 0, 0])?;
    let rider = call_full(c, PLAYER_SLOT, [player, 0, 0, 0, 0, 0, 0, 0])?;
    let char_id = call_full(c, PLAYER_CHARACTER, [player, rider, 0, 0, 0, 0, 0, 0])?;
    let gm = gm_ptr(c);
    let slot_off = (slot as u32).wrapping_shl(2);
    c.sw(
        gm.wrapping_add(GM_CHARS).wrapping_add(slot_off),
        (char_id as u32) as u64,
    );

    let vt = rd32(c, this);
    let _ = call_virtual(c, vt, VT_SLOT_4, this, &[])?;

    let gm = gm_ptr(c);
    c.sw(gm.wrapping_add(GM_F9C), 1);
    c.sw(gm.wrapping_add(GM_F70), 1);
    c.sw(gm.wrapping_add(GM_F74), 1);
    c.sw(gm.wrapping_add(GM_F6C), 0xffff_ffff);
    for off in [
        GM_F78, GM_F7C, GM_F80, GM_F84, GM_F88, GM_F8C, GM_F90, GM_F94,
    ] {
        c.sw(gm.wrapping_add(off), 0);
    }
    Ok(())
}

// --- GMHandler0_InitStandings (0x00239aa0). ----------------------------------------------------

/// `void GMHandler0_InitStandings(self)` (0x239aa0): fill the big-air standings. The
/// non-simulated rows get rank `5 - i` and zeroed heat scores; each simulated rider gets three
/// heat thresholds (heats 1 and 2 repeat heat 0 unless the race path byte is clear), a ranking
/// and a standings score; finally sort by score with `nA + nB` rows.
pub fn gm_handler0_init_standings(c: &mut Cpu, self_full: u64) -> R<()> {
    let this = self_full as u32;
    let be = call_full(c, BE_GET, [0; 8])?;
    let race = call_full(c, BE_IFACE, [be, 0, 0, 0, 0, 0, 0, 0])?;
    let be2 = call_full(c, BE_GET, [0; 8])?;
    let player = call_full(c, BE_IFACE, [be2, 1, 0, 0, 0, 0, 0, 0])?;
    let race = sx(race as u32);
    let player = sx(player as u32);

    let gm = gm_ptr(c);
    let sim_ai = rd32(c, gm.wrapping_add(GM_SIM_AI));
    let num_ai = rd32(c, gm.wrapping_add(GM_COUNT));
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
            let mut cell = this
                .wrapping_add(SELF_T_BASE + 2 * T_ROW)
                .wrapping_add(idx_off);
            loop {
                c.sw(cell, 0);
                h = h.wrapping_sub(1);
                let more = (h as i32 as i64) >= 0;
                cell = cell.wrapping_sub(T_ROW);
                if !more {
                    break;
                }
                if event_due(c) {
                    deliver_event_here(c, 0x0023_9b68);
                }
            }

            let score = rd32(c, this.wrapping_add(SELF_T_BASE).wrapping_add(idx_off));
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
            let row0_ptr = this.wrapping_add(SELF_T_BASE).wrapping_add(row_off);
            let mut heat: u32 = 0;
            loop {
                let path = c.lb(QUICK_RACE);
                let fresh = heat == 0 || path == 0;
                let heat_plus = heat.wrapping_add(1);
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
                    let slot = this
                        .wrapping_add(SELF_T_BASE)
                        .wrapping_add(heat.wrapping_mul(T_ROW))
                        .wrapping_add(row_off);
                    c.sw(slot, score);
                } else {
                    let cur = rd32(c, row0_ptr);
                    let slot = this
                        .wrapping_add(SELF_T_BASE)
                        .wrapping_add(heat.wrapping_mul(T_ROW))
                        .wrapping_add(row_off);
                    c.sw(slot, cur as u64);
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
            let score = rd32(c, row0_ptr);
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

/// `void GMHandler9_OnRiderFinished(int idx)` (0x239ec8): record rider `idx`'s score in the
/// standings (or 0 and the out flag for a DNF); once the race is over, lock the event, sort two
/// rows and clear the flag of the rider whose place is positive.
pub fn gm_handler9_on_rider_finished(c: &mut Cpu, idx_full: u64) -> R<()> {
    let idx_off = (idx_full as u32).wrapping_shl(2);
    let race = race_ptr(c);
    let rider = rd32(c, race.wrapping_add(RACE_RIDERS).wrapping_add(idx_off));
    let metrix = rd32(c, rider.wrapping_add(RIDER_METRIX));
    let score = rd32_bytes(
        c,
        metrix.wrapping_add(METRIX_STATS).wrapping_add(STATS_OFFSET),
    );

    let dnf_rider = rider_at(c, idx_off);
    let dnf = rd32(c, dnf_rider.wrapping_add(RIDER_DNF));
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
        c.sw(gm.wrapping_add(GM_F9C), 1);
        c.sw(gm.wrapping_add(GM_F84), 1);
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

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA, GAME_GP};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, GP, RA, V0};
    use ssx3_ee_rt::cpu::sx;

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
    const RIDER_STRIDE: u32 = 0x900;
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
                }
                fill(c, &mut r, PLAYER0, 0x20);
                put32(c, PLAYER0.wrapping_add(PLAYER_RIDER), RIDERS);
                put32(c, race.wrapping_add(RACE_PLAYERS), PLAYER0);
                put32(c, GAME_GP.wrapping_sub(0x515c), 0x3f33_3333);
                put32(c, GAME_GP.wrapping_sub(0x5158), 0x3eb3_3333);

                c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
                c.g[A1][0] = high_bits(&mut r, seed + 1) | idx as u64;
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
                }
                c.g[A1][0] = high_bits(&mut r, seed) | idx as u64;
            },
        );
    }
}
