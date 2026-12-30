//! `beintaggression` (backend), native (`docs/plans/single-loop.md`, cluster n23, list
//! `list-n23-be-beintaggression-1`): the backend aggression records, their rider state queries,
//! mutation and per-frame decay, the backend library phase switch and the two empty hooks.
//!
//! The aggression table stays in guest RAM at its real layout: `AGGRESSION_RECORDS`
//! `0x4a6ca8`, with `profile * 0x9b50`, `character * 0xf88` and three bytes per rival character
//! `{ state @ +0, level @ +1, points @ +2 }` starting at `+0xbc1` (so the cell state base is
//! `0x4a7869`). The rider count and the race/messages byte stay at their globals (`0x5305e0`,
//! `0x5305f9`). Every field is reached through the named offsets below.
//!
//! Calls into code that is still register-level stay `call_full` calls by address with whole
//! 64-bit argument lanes (including the whole incoming `rider`/`rival`/`event` lanes that the old
//! bodies compare and forward without narrowing). Floats: none.
//!
//! Guest memory lent to callees (`scratch::lend`): `BEAggressionInt_SaveState` writes the rider
//! count into a word lent to the stream's `Write` slot (the callee reads it through the pointer)
//! and reads it back once right after the call; `BEAggressionInt_LoadState` (0x001561b0) mirrors
//! it: the count is read through the stream's virtual `Read` slot into a word lent to that one
//! call and read back once into a Rust value (the stream's out-pointer contract needs real guest
//! memory). The loop bounds are those values: the old bodies re-read their frame word after every
//! rider, which no callee has the address of by then.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, stale
//! argument registers for callees that ignore them, register scratch/LO/HI leftovers (division
//! is evaluated as signed 32-bit division for its quotient), and event back-edge timing (native
//! code charges no cycles; the 60 Hz boundary fixtures never make an event due). Kernel
//! services: none.

use crate::abi::{ret, set_ret};
use crate::call::Unwound;
use crate::events::{deliver_event_here, event_due};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_base::scratch::lend;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const BE_GET_RIDER_PROFILE: u32 = 0x0014_a0e0;
const BE_GET_RIDER_CHARACTER: u32 = 0x0014_a080;
const NEW_RACE_GET_INSTANCE: u32 = 0x0014_48d8;
const BENEW_RACE_GET_PEAK_RIVAL_CHARACTER: u32 = 0x0014_5750;
const MESSAGE_CENTER_CHECK_AGGRESSION_MESSAGE: u32 = 0x001e_2a08;
const BUILTIN_DELETE: u32 = 0x0031_7e50;

// --- Guest data, constants and field offsets. -------------------------------------------------

/// `D_004A6CA8`: profile/character/rival aggression records.
const AGGRESSION_RECORDS: u32 = 0x004a_6ca8;
/// The cell state base (`AGGRESSION_RECORDS + AGGRESSION_STATE`).
const AGGRESSION_PROFILE_LIB: u32 = 0x004a_7869;
const AGGRESSION_PROFILE_SIZE: u32 = 0x9b50;
const AGGRESSION_CHAR_SIZE: u32 = 0xf88;
const AGGRESSION_STATE: u32 = 0xbc1;
const AGGRESSION_LEVEL: u32 = 0xbc2;
const AGGRESSION_POINTS: u32 = 0xbc3;

/// `D_005305E0`: `cBELibrary_raceDB.iNumberRiders`.
const RIDER_COUNT: u32 = 0x0053_05e0;
/// `D_005305F9`: `cBELibrary_raceDB.cGamePath` / the aggression-message suppression byte.
const AGGRESSION_MESSAGES_OFF: u32 = 0x0053_05f9;
const RACE_DB_GAME_PATH: u32 = AGGRESSION_MESSAGES_OFF;

/// `D_005308A8`: the backend library phase object table.
const PHASE_TABLE: u32 = 0x0053_08a8;
/// GP-relative instance pointer (`gp - 0x1ea4`) and current phase (`gp - 0x1efc`).
const GP_AGGRESSION_INSTANCE_OFFSET: u32 = 0x1ea4;
const GP_PHASE_OFFSET: u32 = 0x1efc;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    Ok(icall(c, target, &Args::whole(&regs))?.v0)
}

/// `a0 * profile size + a1 * character size + b3 * 3` offset in the aggression table.
#[inline]
fn record_offset(profile: u64, character: u64, rival: u64) -> u32 {
    (profile as u32)
        .wrapping_mul(AGGRESSION_PROFILE_SIZE)
        .wrapping_add((character as u32).wrapping_mul(AGGRESSION_CHAR_SIZE))
        .wrapping_add((rival as u32).wrapping_mul(3))
}

// --- BEAggressionInt_GetRivalState (0x155ab0). ------------------------------------------------

/// `int BEAggressionInt_GetRivalState(BEAggressionInt* self, int rider, int rival)`
/// (0x155ab0): if the race's peak rival character equals the rider's character return 2;
/// otherwise return the rival's aggression state byte for the rider's profile. The whole
/// 64-bit `rider`/`rival` lanes are forwarded to the lookups, and the peak-rival answer is
/// compared whole 64-bit with the rider-character answer.
pub fn be_aggression_int_get_rival_state(c: &mut Cpu, rider: u64, rival: u64) -> R<u32> {
    let profile = call_full(c, BE_GET_RIDER_PROFILE, [rival, 0, 0, 0, 0, 0, 0, 0])?;
    let rider_character = call_full(c, BE_GET_RIDER_CHARACTER, [rider, 0, 0, 0, 0, 0, 0, 0])?;
    let rival_character = call_full(c, BE_GET_RIDER_CHARACTER, [rival, 0, 0, 0, 0, 0, 0, 0])?;
    let instance = call_full(c, NEW_RACE_GET_INSTANCE, [0; 8])?;
    let peak = call_full(
        c,
        BENEW_RACE_GET_PEAK_RIVAL_CHARACTER,
        [instance, 0, 0, 0, 0, 0, 0, 0],
    )?;
    if peak == rider_character {
        return Ok(2);
    }
    let addr = AGGRESSION_RECORDS
        .wrapping_add(record_offset(profile, rival_character, rider_character))
        .wrapping_add(AGGRESSION_STATE);
    Ok(c.lb(addr) as u32)
}

// --- BEAggressionInt_DestroyInstance (0x15c7e0). ---------------------------------------------

/// `void BEAggressionInt_DestroyInstance(void)` (0x15c7e0): free the singleton instance and
/// clear its GP-relative pointer. Leaves the delete call's whole `v0`.
pub fn be_aggression_int_destroy_instance(c: &mut Cpu) -> R<()> {
    let slot = (c.g[GP][0] as u32).wrapping_sub(GP_AGGRESSION_INSTANCE_OFFSET);
    let instance = c.lw(slot);
    let _ = call_full(c, BUILTIN_DELETE, [instance, 0, 0, 0, 0, 0, 0, 0])?;
    let slot = (c.g[GP][0] as u32).wrapping_sub(GP_AGGRESSION_INSTANCE_OFFSET);
    c.sw(slot, 0);
    Ok(())
}

// --- BEAggressionInt_AddAggression (0x155bf0). -----------------------------------------------

/// `void BEAggressionInt_AddAggression(BEAggressionInt* self, int rider, int rival, int event)`
/// (0x155bf0): add the event's points (events 0..3 give 1, 2, 4, 6; anything else 0) to the
/// rider's aggression row for the rival, recompute the level (points / 5) and, on a level-up,
/// queue the rider-0 message unless suppressed and apply the state's clamp rules; then store
/// the three bytes. Returns the table offset in `v0`, as the old epilogue leaves it.
pub fn be_aggression_int_add_aggression(c: &mut Cpu, rider: u64, rival: u64, event: u64) -> R<u32> {
    let profile = call_full(c, BE_GET_RIDER_PROFILE, [rider, 0, 0, 0, 0, 0, 0, 0])?;
    let rider_character = call_full(c, BE_GET_RIDER_CHARACTER, [rider, 0, 0, 0, 0, 0, 0, 0])?;
    let rival_character = call_full(c, BE_GET_RIDER_CHARACTER, [rival, 0, 0, 0, 0, 0, 0, 0])?;
    let off = record_offset(profile, rider_character, rival_character);
    let rec = AGGRESSION_RECORDS.wrapping_add(off);
    let old_level = c.lb(rec.wrapping_add(AGGRESSION_LEVEL)) as i64;
    let points_byte = c.lb(rec.wrapping_add(AGGRESSION_POINTS)) as i64;
    let mut state = c.lb(rec.wrapping_add(AGGRESSION_STATE)) as i64;
    let add: i32 = match event {
        0 => 1,
        1 => 2,
        2 => 4,
        3 => 6,
        _ => 0,
    };
    let pts32 = (points_byte as i32).wrapping_add(add);
    let mut points = pts32 as i64;
    let lv = (pts32 / 5) as i64;
    let mut level = lv;
    if old_level < lv {
        if rider == 0 && c.lb(AGGRESSION_MESSAGES_OFF) == 0 {
            let _ = call_full(
                c,
                MESSAGE_CENTER_CHECK_AGGRESSION_MESSAGE,
                [rival_character, points as u64, 0, 0, 0, 0, 0, 0],
            )?;
        }
        match state {
            0 => {
                if lv >= 3 {
                    level = 2;
                    points = 10;
                }
            }
            1 => {
                if lv >= 4 {
                    level = 2;
                    points = 10;
                    state = 3;
                }
            }
            2 => {
                if lv <= 0 {
                    level = 1;
                    points = 5;
                } else if lv >= 4 {
                    level = 3;
                    points = 15;
                }
            }
            3 => {
                if lv <= 0 {
                    level = 1;
                    points = 5;
                } else if lv >= 5 {
                    level = 4;
                    points = 20;
                }
            }
            _ => {}
        }
    }
    c.sb(rec.wrapping_add(AGGRESSION_POINTS), points as u64);
    c.sb(rec.wrapping_add(AGGRESSION_LEVEL), level as u64);
    c.sb(rec.wrapping_add(AGGRESSION_STATE), state as u64);
    Ok(off)
}

// --- BEAggressionInt_SaveState (0x1560a0). ---------------------------------------------------

/// `void BEAggressionInt::SaveState(cStream* s)` (0x1560a0): write the rider count (4 bytes)
/// and, for each rider and ten slots, the three-byte aggression entry through the stream's
/// `Write` vtable slot (`vt+0x0c`, `this = stream + lh(vt+8)`). Returns the old epilogue's `v0`:
/// `0x4a0000` when the count is not positive, otherwise the final false loop comparison (0).
pub fn be_aggression_int_save_state(c: &mut Cpu, stream: u32) -> R<u32> {
    let n = c.lw(RIDER_COUNT);
    let vt = rd32(c, stream);
    let delta = c.lh(vt.wrapping_add(8)) as u32;
    let write = c.lw(vt.wrapping_add(0xc)) as u32;
    let this = stream.wrapping_add(delta);
    // The count is lent to the stream's `Write` (it takes the address) and read back once.
    let count = lend(c, 0x10, |c, at| {
        c.sw(at, n);
        call_full(c, write, [sx(this), sx(at), 4, 0, 0, 0, 0, 0])?;
        Ok(c.lw(at))
    })?;
    if (count as i64) <= 0 {
        return Ok(0x004a_0000);
    }
    let mut i: u32 = 0;
    loop {
        let profile = call_full(c, BE_GET_RIDER_PROFILE, [sx(i), 0, 0, 0, 0, 0, 0, 0])?;
        let mut j: u32 = 0;
        loop {
            let character = call_full(c, BE_GET_RIDER_CHARACTER, [sx(i), 0, 0, 0, 0, 0, 0, 0])?;
            let entry = AGGRESSION_RECORDS
                .wrapping_add(record_offset(profile, character, 0))
                .wrapping_add(AGGRESSION_STATE)
                .wrapping_add(j.wrapping_mul(3));
            let vt = rd32(c, stream);
            let delta = c.lh(vt.wrapping_add(8)) as u32;
            let write = c.lw(vt.wrapping_add(0xc)) as u32;
            let this = stream.wrapping_add(delta);
            let _ = call_full(c, write, [sx(this), sx(entry), 3, 0, 0, 0, 0, 0])?;
            if j >= 9 {
                break;
            }
            j = j.wrapping_add(1);
            if event_due(c) {
                deliver_event_here(c, 0x0015_6130);
            }
        }
        i = i.wrapping_add(1);
        if (i as i64) < (count as i64) {
            if event_due(c) {
                deliver_event_here(c, 0x0015_6118);
            }
            continue;
        }
        return Ok(0);
    }
}

// --- BEAggressionInt_LoadState (0x1561b0). ---------------------------------------------------

/// Call the stream's virtual `Read` slot (`vt+0x14`, `this = stream + lh(vt+0x10)`) for `bytes`
/// bytes into `dest`.
fn stream_read(c: &mut Cpu, stream: u32, dest: u32, bytes: u64) -> R<()> {
    let vt = rd32(c, stream);
    let delta = c.lh(vt.wrapping_add(0x10)) as u32;
    let read = c.lw(vt.wrapping_add(0x14)) as u32;
    let this = stream.wrapping_add(delta);
    call_full(c, read, [sx(this), sx(dest), bytes, 0, 0, 0, 0, 0])?;
    Ok(())
}

/// `void BEAggressionInt::LoadState(cStream* s)` (0x1561b0): the mirror of `SaveState`. Reads the
/// rider count (4 bytes) and, for each rider and ten slots, the three-byte aggression entry through
/// the stream's `Read` slot. The returned value is the old epilogue's `v0` (`0x4a0000` when the
/// count is not positive, else 0).
///
/// The count is read into a word lent to that one virtual `Read` call (the stream's out-pointer
/// contract needs real guest memory) and read back once, right after it, into a Rust value; the
/// loop bound is that value (the old body re-read its frame word after every rider, which no
/// callee has the address of by then).
pub fn be_aggression_int_load_state(c: &mut Cpu, stream: u32) -> R<u32> {
    let count = lend(c, 0x10, |c, at| {
        stream_read(c, stream, at, 4)?;
        Ok(c.lw(at))
    })?;
    if (count as i64) <= 0 {
        return Ok(0x004a_0000);
    }
    let mut i: u32 = 0;
    loop {
        let profile = call_full(c, BE_GET_RIDER_PROFILE, [sx(i), 0, 0, 0, 0, 0, 0, 0])?;
        let mut j: u32 = 0;
        loop {
            let character = call_full(c, BE_GET_RIDER_CHARACTER, [sx(i), 0, 0, 0, 0, 0, 0, 0])?;
            let entry = AGGRESSION_RECORDS
                .wrapping_add(record_offset(profile, character, 0))
                .wrapping_add(AGGRESSION_STATE)
                .wrapping_add(j.wrapping_mul(3));
            stream_read(c, stream, entry, 3)?;
            if j >= 9 {
                break;
            }
            j = j.wrapping_add(1);
            if event_due(c) {
                deliver_event_here(c, 0x0015_6238);
            }
        }
        i = i.wrapping_add(1);
        if (i as i64) < (count as i64) {
            if event_due(c) {
                deliver_event_here(c, 0x0015_6220);
            }
            continue;
        }
        return Ok(0);
    }
}

// --- BEAggressionInt_DecayAll (0x155e58). ----------------------------------------------------

/// The aggression state machine of `BEAggressionInt_DecayAll`: state 0 caps at level 2
/// (10 points), state 1 turns into state 3 at level >= 4 (level 2, 10 points), state 2 raises
/// level 0 to 1 (points unchanged) and caps level >= 4 at 3 (15 points), state 3 turns level 0
/// into state 1 (level 3, 15 points) and caps level >= 5 at 4 (20 points); other states stay.
fn aggression_decay_step(st: i64, lvl: i64, pts: i64) -> (i64, i64, i64) {
    match st {
        1 if lvl >= 4 => (3, 2, 10),
        1 => (st, lvl, pts),
        0 if lvl < 3 => (st, lvl, pts),
        0 => (st, 2, 10),
        2 if lvl <= 0 => (st, 1, pts),
        2 if lvl < 4 => (st, lvl, pts),
        2 => (st, 3, 15),
        3 if lvl == 0 => (1, 3, 15),
        3 if lvl < 5 => (st, lvl, pts),
        3 => (st, 4, 20),
        _ => (st, lvl, pts),
    }
}

/// `void BEAggressionInt_DecayAll(BEAggressionInt* self)` (0x155e58): for every player of the
/// race and each of ten slots of the rider's profile/character row, subtract 3 from the points
/// (floor 0), tell the HUD (`0x1e2a08(j, pts)`) unless the race byte at `0x5305f9` is set,
/// apply [`aggression_decay_step`] and write state, points and level back. Returns the old
/// epilogue's `v0` (the signed rider count when it is not positive, otherwise 0).
pub fn be_aggression_int_decay_all(c: &mut Cpu) -> R<u32> {
    let count = c.lw(RIDER_COUNT);
    if (count as i64) <= 0 {
        return Ok(count as u32);
    }
    let mut i: i32 = 0;
    loop {
        let profile = call_full(c, BE_GET_RIDER_PROFILE, [sx(i as u32), 0, 0, 0, 0, 0, 0, 0])?;
        let profile_base = (profile as u32).wrapping_mul(AGGRESSION_PROFILE_SIZE);
        let mut j: i32 = 0;
        loop {
            let character = call_full(
                c,
                BE_GET_RIDER_CHARACTER,
                [sx(i as u32), 0, 0, 0, 0, 0, 0, 0],
            )?;
            let cell = AGGRESSION_PROFILE_LIB
                .wrapping_add(profile_base)
                .wrapping_add((character as u32).wrapping_mul(AGGRESSION_CHAR_SIZE))
                .wrapping_add((j as u32).wrapping_mul(3));
            let state = c.lb(cell) as i64;
            let points_byte = c.lb(cell.wrapping_add(2)) as i64;
            let pts = (points_byte - 3).max(0);
            let lvl = (pts as i32 / 5) as i64;
            if c.lb(RACE_DB_GAME_PATH) == 0 {
                let _ = call_full(
                    c,
                    MESSAGE_CENTER_CHECK_AGGRESSION_MESSAGE,
                    [sx(j as u32), pts as u64, 0, 0, 0, 0, 0, 0],
                )?;
            }
            let (new_state, new_lvl, new_pts) = aggression_decay_step(state, lvl, pts);
            c.sb(cell, new_state as u64);
            c.sb(cell.wrapping_add(2), new_pts as u64);
            c.sb(cell.wrapping_add(1), new_lvl as u64);
            j = j.wrapping_add(1);
            if (j as i64) < 10 {
                if event_due(c) {
                    deliver_event_here(c, 0x0015_5ec0);
                }
                continue;
            }
            break;
        }
        i = i.wrapping_add(1);
        let count_now = c.lw(RIDER_COUNT);
        if (i as i64) < (count_now as i64) {
            if event_due(c) {
                deliver_event_here(c, 0x0015_5ea0);
            }
            continue;
        }
        return Ok(0);
    }
}

// --- BELibrary_SwitchPhase (0x1562b8). --------------------------------------------------------

/// `void BELibrary_SwitchPhase(int* next)` (0x1562b8): run the current phase object's exit
/// slot (`vt+0x1c`, `this = obj + lh(vt+0x18)`), read the next phase from `*next` after the
/// call, store it in the GP-relative phase word and run the incoming phase's enter slot
/// (`vt+0x24`, `this = obj + lh(vt+0x20)`). Leaves the enter call's whole `v0`.
pub fn be_library_switch_phase(c: &mut Cpu, next_phase: u32) -> R<()> {
    let slot = (c.g[GP][0] as u32).wrapping_sub(GP_PHASE_OFFSET);
    let old_phase = rd32(c, slot);
    let obj = rd32(c, PHASE_TABLE.wrapping_add(old_phase.wrapping_mul(4)));
    let vt = rd32(c, obj.wrapping_add(4));
    let delta = c.lh(vt.wrapping_add(0x18)) as u32;
    let target = c.lw(vt.wrapping_add(0x1c)) as u32;
    let this = obj.wrapping_add(delta);
    let _ = call_full(c, target, [sx(this), 0, 0, 0, 0, 0, 0, 0])?;

    let next = rd32(c, next_phase);
    let slot = (c.g[GP][0] as u32).wrapping_sub(GP_PHASE_OFFSET);
    c.sw(slot, next as u64);
    let obj = rd32(c, PHASE_TABLE.wrapping_add(next.wrapping_mul(4)));
    let vt = rd32(c, obj.wrapping_add(4));
    let delta = c.lh(vt.wrapping_add(0x20)) as u32;
    let target = c.lw(vt.wrapping_add(0x24)) as u32;
    let this = obj.wrapping_add(delta);
    let _ = call_full(c, target, [sx(this), 0, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

// --- BEAggressionInt_Commit / Reset (0x155aa0 / 0x155aa8). ------------------------------------

/// `BEAggressionInt_Commit` (0x00155aa0): straight-line leaf, returns with `v0` untouched.
pub fn be_aggression_int_commit_00155aa0() {}

/// `BEAggressionInt_Reset` (0x00155aa8): straight-line leaf, returns with `v0` untouched.
pub fn be_aggression_int_reset_00155aa8() {}

// --- Adapters. ---------------------------------------------------------------------------------

fn a_be_aggression_int_get_rival_state(c: &mut Cpu) {
    adapt(c, e_be_aggression_int_get_rival_state)
}

fn e_be_aggression_int_get_rival_state(c: &mut Cpu, a: &Args) -> Done {
    let rider = a.d(1);
    let rival = a.d(2);
    Ok(Out::word(be_aggression_int_get_rival_state(
        c, rider, rival,
    )?))
}

fn a_be_aggression_int_destroy_instance(c: &mut Cpu) {
    adapt(c, e_be_aggression_int_destroy_instance)
}

fn e_be_aggression_int_destroy_instance(c: &mut Cpu, _: &Args) -> Done {
    be_aggression_int_destroy_instance(c)?;
    Ok(Out::VOID)
}

fn a_be_aggression_int_add_aggression(c: &mut Cpu) {
    adapt(c, e_be_aggression_int_add_aggression)
}

fn e_be_aggression_int_add_aggression(c: &mut Cpu, a: &Args) -> Done {
    let rider = a.d(1);
    let rival = a.d(2);
    let event = a.d(3);
    Ok(Out::word(be_aggression_int_add_aggression(
        c, rider, rival, event,
    )?))
}

fn a_be_aggression_int_save_state(c: &mut Cpu) {
    adapt(c, e_be_aggression_int_save_state)
}

fn e_be_aggression_int_save_state(c: &mut Cpu, a: &Args) -> Done {
    let stream = a.w(1);
    Ok(Out::word(be_aggression_int_save_state(c, stream)?))
}

fn a_be_aggression_int_load_state(c: &mut Cpu) {
    adapt(c, e_be_aggression_int_load_state)
}

fn e_be_aggression_int_load_state(c: &mut Cpu, a: &Args) -> Done {
    let stream = a.w(1);
    Ok(Out::word(be_aggression_int_load_state(c, stream)?))
}

fn a_be_aggression_int_decay_all(c: &mut Cpu) {
    adapt(c, e_be_aggression_int_decay_all)
}

fn e_be_aggression_int_decay_all(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(be_aggression_int_decay_all(c)?))
}

fn a_be_library_switch_phase(c: &mut Cpu) {
    adapt(c, e_be_library_switch_phase)
}

fn e_be_library_switch_phase(c: &mut Cpu, a: &Args) -> Done {
    let next_phase = a.w(0);
    be_library_switch_phase(c, next_phase)?;
    Ok(Out::VOID)
}

fn a_be_aggression_int_commit_00155aa0(c: &mut Cpu) {
    be_aggression_int_commit_00155aa0();
    ret(c);
}

fn a_be_aggression_int_reset_00155aa8(c: &mut Cpu) {
    be_aggression_int_reset_00155aa8();
    ret(c);
}

/// The replacements of this unit: (address, adapter, name).
/// BEAggressionInt_GetRivalState called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_be_aggression_int_get_rival_state(
    c: &mut Cpu,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00155ab0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_be_aggression_int_get_rival_state)
    {
        return ssx3_game_base::call::gcall(c, AT, [0, x1, x2]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            0,
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
            0,
            0,
            0,
            0,
            0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let rider = ssx3_ee_rt::cpu::sx(x1);
        let rival = ssx3_ee_rt::cpu::sx(x2);
        if let Ok(v) = be_aggression_int_get_rival_state(c, rider, rival) {
            set_ret(c, v);
            c.g[RA][0] = ra;
            c.pc = ra as u32;
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// BEAggressionInt_AddAggression called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_be_aggression_int_add_aggression(
    c: &mut Cpu,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00155bf0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_be_aggression_int_add_aggression)
    {
        return ssx3_game_base::call::gcall(c, AT, [0, x1, x2, x3]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            0,
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
            ssx3_ee_rt::cpu::sx(x3),
            0,
            0,
            0,
            0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let rider = ssx3_ee_rt::cpu::sx(x1);
        let rival = ssx3_ee_rt::cpu::sx(x2);
        let event = ssx3_ee_rt::cpu::sx(x3);
        if let Ok(off) = be_aggression_int_add_aggression(c, rider, rival, event) {
            set_ret(c, off);
            c.g[RA][0] = ra;
            c.pc = ra as u32;
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0015_5ab0,
        a_be_aggression_int_get_rival_state,
        "BEAggressionInt_GetRivalState",
    ),
    (
        0x0015_c7e0,
        a_be_aggression_int_destroy_instance,
        "BEAggressionInt_DestroyInstance",
    ),
    (
        0x0015_5bf0,
        a_be_aggression_int_add_aggression,
        "BEAggressionInt_AddAggression",
    ),
    (
        0x0015_60a0,
        a_be_aggression_int_save_state,
        "BEAggressionInt_SaveState",
    ),
    (
        0x0015_61b0,
        a_be_aggression_int_load_state,
        "BEAggressionInt_LoadState",
    ),
    (
        0x0015_5e58,
        a_be_aggression_int_decay_all,
        "BEAggressionInt_DecayAll",
    ),
    (
        0x0015_62b8,
        a_be_library_switch_phase,
        "BELibrary_SwitchPhase",
    ),
    (
        0x0015_5aa0,
        a_be_aggression_int_commit_00155aa0,
        "BEAggressionInt_Commit",
    ),
    (
        0x0015_5aa8,
        a_be_aggression_int_reset_00155aa8,
        "BEAggressionInt_Reset",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng};

    /// Gate word and magic for this module (`target/gate/native/n23/gates.tsv` row
    /// `beintaggression`).
    const GATE: u32 = DATA + 0x3050;
    const MAGIC: u32 = 0x5e23_0006;

    /// Private fixture range: DATA + 0x84_0000 .. DATA + 0x88_0000.
    const FIX: u32 = DATA + 0x84_0000;
    const RESULT: u32 = FIX + 0x00;
    const CFG: u32 = FIX + 0x100;
    const PROFILE_ANS: u32 = CFG + 0x40;
    const CHAR_ANS: u32 = CFG + 0x80;
    const CFG_NR_INSTANCE: u32 = CFG + 0xc0;
    const CFG_PEAK_RIVAL: u32 = CFG + 0xc8;
    const JOURNAL_PROFILE: u32 = FIX + 0x600;
    const JOURNAL_CHAR: u32 = FIX + 0x640;
    const JOURNAL_MSG: u32 = FIX + 0x680;
    const JOURNAL_PEAK: u32 = FIX + 0x800;
    const JOURNAL_DELETE: u32 = FIX + 0x810;

    const STREAM: u32 = FIX + 0x2000;
    const STREAM_VT: u32 = FIX + 0x2100;
    const OBJ_BASE: u32 = FIX + 0x2400;
    const VT_BASE: u32 = FIX + 0x2800;
    const PHASE_PTR: u32 = FIX + 0x3000;

    fn put16(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
    }

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    fn put8(c: &mut Cpu, a: u32, v: u8) {
        c.bus.write8(a, v);
    }

    fn full64(r: &mut Rng) -> u64 {
        ((r.next_u32() as u64) << 32) | r.next_u32() as u64
    }

    fn zero_fixture(c: &mut Cpu) {
        for i in 0..0x1000u32 {
            put32(c, FIX + 4 * i, 0);
        }
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32, with_fakes: bool) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        zero_fixture(c);
        if with_fakes {
            arm(c);
        } else {
            put32(c, GATE, 0);
        }
        r
    }

    // --- Gated fake callees. ------------------------------------------------------------------

    fn fake_get_profile(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let a0 = c.g[A0][0];
        let idx = (a0 as u32) & 7;
        c.bus.write64(JOURNAL_PROFILE + 8 * idx, a0);
        let ans = c.bus.read32(PROFILE_ANS + 4 * idx);
        c.g[V0][0] = sx(ans);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_get_character(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let a0 = c.g[A0][0];
        let idx = (a0 as u32) & 7;
        c.bus.write64(JOURNAL_CHAR + 8 * idx, a0);
        let ans = c.bus.read32(CHAR_ANS + 4 * idx);
        c.g[V0][0] = sx(ans);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_new_race_get_instance(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        c.g[V0][0] = c.bus.read64(CFG_NR_INSTANCE);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_get_peak_rival_character(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let a0 = c.g[A0][0];
        c.bus.write64(JOURNAL_PEAK, a0);
        c.g[V0][0] = c.bus.read64(CFG_PEAK_RIVAL);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_message_center(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let a0 = c.g[A0][0];
        let a1 = c.g[A1][0];
        let idx = (a0 as u32) & 0xf;
        c.bus.write64(JOURNAL_MSG + 16 * idx, a0);
        c.bus.write64(JOURNAL_MSG + 16 * idx + 8, a1);
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_operator_delete(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let a0 = c.g[A0][0];
        c.bus.write64(JOURNAL_DELETE, a0);
        c.g[V0][0] = fakes::mix(a0);
        c.pc = c.g[RA][0] as u32;
    }

    fn install_fakes() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(0x0014_a0e0, fake_get_profile);
            hook(0x0014_a080, fake_get_character);
            hook(0x0014_48d8, fake_new_race_get_instance);
            hook(0x0014_5750, fake_get_peak_rival_character);
            hook(0x001e_2a08, fake_message_center);
            hook(0x0031_7e50, fake_operator_delete);
        });
    }

    fn arm(c: &mut Cpu) {
        install_fakes();
        c.bus.write32(GATE, MAGIC);
    }

    macro_rules! pair {
        ($new:ident, $adm:ident) => {
            fn $new(c: &mut Cpu) {
                $adm(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
        };
    }

    /// Profile/character lookups use small ids keyed by the low three bits of the argument;
    /// rotate the answer tables with the seed so every profile (0..2) and character (0..4)
    /// value is reached.
    fn seed_tables(c: &mut Cpu, seed: u32) {
        const PROFILES: [u32; 8] = [0, 1, 2, 0, 1, 2, 0, 1];
        const CHARS: [u32; 8] = [0, 1, 2, 3, 4, 0, 1, 2];
        let rot = (seed as usize) % 8;
        for i in 0..8u32 {
            put32(c, PROFILE_ANS + 4 * i, PROFILES[(i as usize + rot) % 8]);
            put32(c, CHAR_ANS + 4 * i, CHARS[(i as usize * 3 + rot) % 8]);
        }
    }

    /// Seed every reachable aggression cell in the real table: profiles 0..2, character stride
    /// index 0..4 and rival/step index 0..9 (state, level and points around every clamp,
    /// including negative signed bytes).
    fn seed_records(c: &mut Cpu, r: &mut Rng) {
        const STATES: [i8; 6] = [-1, 0, 1, 2, 3, 4];
        const LEVELS: [i8; 8] = [-1, 0, 1, 2, 3, 4, 5, 6];
        const POINTS: [i8; 18] = [
            -5, -1, 0, 1, 2, 3, 4, 5, 9, 10, 14, 15, 19, 20, 24, 25, 29, 40,
        ];
        for p in 0..3u32 {
            for ca in 0..5u32 {
                for idx3 in 0..10u32 {
                    let cell = AGGRESSION_RECORDS
                        + p * AGGRESSION_PROFILE_SIZE
                        + ca * AGGRESSION_CHAR_SIZE
                        + idx3 * 3
                        + AGGRESSION_STATE;
                    let s = STATES[(r.next_u32() as usize) % STATES.len()] as u8;
                    let l = LEVELS[(r.next_u32() as usize) % LEVELS.len()] as u8;
                    let pt = POINTS[(r.next_u32() as usize) % POINTS.len()] as u8;
                    put8(c, cell, s);
                    put8(c, cell + 1, l);
                    put8(c, cell + 2, pt);
                }
            }
        }
    }

    // --- BEAggressionInt_GetRivalState. -------------------------------------------------------
    // Branches: peak == rider character (whole 64-bit compare, return 2) and peak != rider
    // character (whole compare fails even when only the upper word differs, read the table
    // state byte, including negative); profile/character lookups with whole rider/rival lanes
    // carrying nonzero upper garbage; the no-argument instance call and the whole instance
    // forwarded to the peak-rival call.

    pair!(new_get_rival_state, a_be_aggression_int_get_rival_state);

    #[test]
    fn be_aggression_int_get_rival_state_boundary() {
        fakes::boundary(new_get_rival_state, 120, &|c, seed| {
            let mut r = prepare(c, seed, 0x0015_5ab0, true);
            seed_tables(c, seed);
            seed_records(c, &mut r);
            let instance = match seed % 5 {
                0 => 0,
                1 => u64::MAX,
                2 => 0x0000_0001_0000_0000,
                _ => full64(&mut r),
            };
            put64(c, CFG_NR_INSTANCE, instance);
            let rider_idx = (seed % 8) as u32;
            let rival_idx = ((seed / 8) % 8) as u32;
            let hi = if seed % 4 == 0 {
                0xdead_beef_0000_0000u64
            } else if seed % 4 == 1 {
                full64(&mut r) & 0xffff_ffff_0000_0000
            } else {
                0
            };
            let rider = (rider_idx as u64) | if seed % 5 == 0 { 0 } else { hi };
            let rival = (rival_idx as u64)
                | if seed % 6 == 0 {
                    0
                } else {
                    full64(&mut r) & 0xffff_ffff_0000_0000
                };
            let char_rider = sx(c.bus.read32(CHAR_ANS + 4 * (rider_idx & 7)));
            let peak = match seed % 3 {
                0 => char_rider,
                1 => char_rider ^ (1u64 << 32),
                _ => full64(&mut r),
            };
            put64(c, CFG_PEAK_RIVAL, peak);
            c.g[A0][0] = full64(&mut r);
            c.g[A1][0] = rider;
            c.g[A2][0] = rival;
        });
    }

    // --- BEAggressionInt_DestroyInstance. ----------------------------------------------------
    // Branches: the GP-relative instance pointer zero, a data pointer, a sign-extended negative
    // low word (whole 64-bit lane forwarded to delete), and -1/random; the pointer global is
    // cleared after the call; the delete answer is the function's whole `v0`.

    pair!(new_destroy_instance, a_be_aggression_int_destroy_instance);

    #[test]
    fn be_aggression_int_destroy_instance_boundary() {
        fakes::boundary(new_destroy_instance, 80, &|c, seed| {
            let mut r = prepare(c, seed, 0x0015_c7e0, true);
            let word = match seed % 5 {
                0 => 0,
                1 => FIX + 0x1234,
                2 => 0x8000_1234,
                3 => u32::MAX,
                _ => r.next_u32(),
            };
            put32(c, GAME_GP.wrapping_sub(GP_AGGRESSION_INSTANCE_OFFSET), word);
        });
    }

    // --- BEAggressionInt_AddAggression. ------------------------------------------------------
    // Branches: events 0..3 and other/negative/upper-word values (add 1, 2, 4, 6, 0); rider 0
    // whole-zero with the message byte 0/nonzero and low-zero/nonzero-upper rider; level-up and
    // no-level-up; every state rule (0..3, negative, >3) with levels on both sides of the
    // clamps; signed-byte points and levels (negative points, truncating division); message call
    // arguments (whole rival character, sign-extended points).

    pair!(new_add_aggression, a_be_aggression_int_add_aggression);

    #[test]
    fn be_aggression_int_add_aggression_boundary() {
        fakes::boundary(new_add_aggression, 240, &|c, seed| {
            let mut r = prepare(c, seed, 0x0015_5bf0, true);
            seed_tables(c, seed);
            seed_records(c, &mut r);
            put8(c, AGGRESSION_MESSAGES_OFF, ((seed / 3) % 4) as u8);
            let rider = match seed % 12 {
                0 => 0,
                1 => 1u64 << 32,
                2 => (seed % 8) as u64 | 0x8000_0000_1234_0000,
                _ => (seed % 8) as u64 | (full64(&mut r) & 0xffff_ffff_0000_0000),
            };
            let rival = ((seed / 8) % 8) as u64 | (full64(&mut r) & 0xffff_ffff_0000_0000);
            const EVENTS: [u64; 8] = [
                0,
                1,
                2,
                3,
                4,
                u64::MAX,
                0x0000_0001_0000_0000,
                0x0000_0001_0000_0001,
            ];
            let event = EVENTS[((seed as usize) / 2) % EVENTS.len()];
            c.g[A0][0] = full64(&mut r);
            c.g[A1][0] = rider;
            c.g[A2][0] = rival;
            c.g[A3][0] = event;
        });
    }

    // --- BEAggressionInt_SaveState. ----------------------------------------------------------
    // Branches: rider count -1/0 (write the count call, then skip the loops with v0 0x4a0000)
    // and 1..4 (outer loop over riders, inner 10 Write calls per rider with v0 0); the stream
    // vtable delta sign-extended and reloaded each inner call; profile/character lookup answer
    // tables rotating through every id. The stream Write vtable target is the synthetic FAKE
    // (miss hook), which logs the arguments and never writes through the source pointer.

    pair!(new_save_state, a_be_aggression_int_save_state);

    #[test]
    fn be_aggression_int_save_state_boundary() {
        fakes::boundary(new_save_state, 160, &|c, seed| {
            let mut r = prepare(c, seed, 0x0015_60a0, true);
            seed_tables(c, seed);
            put32(c, STREAM, STREAM_VT);
            let delta = (r.next_u32() as i16 as i32 & !3) as u16;
            put16(c, STREAM_VT + 8, delta);
            put32(c, STREAM_VT + 12, fakes::FAKE);
            let n = match seed % 7 {
                0 => -1i32,
                1 => 0,
                2 => 1,
                3 => 2,
                4 => 3,
                5 => 4,
                _ => (r.next_u32() % 5) as i32 - 1,
            };
            put32(c, RIDER_COUNT, n as u32);
            c.g[A0][0] = full64(&mut r);
            c.g[A1][0] = (STREAM as u64)
                | if seed % 4 == 0 {
                    0xdead_beef_0000_0000
                } else {
                    0
                };
        });
    }

    // --- BEAggressionInt_LoadState. -----------------------------------------------------------
    // Branches: stream with random delta; rider count (stack residue at the lent word, the fake
    // `Read` writes nothing) negative/zero (early return) and positive (the loop bound is the
    // residue, so counts of 1.. are reached by seeding the stack word), profile/character lookups
    // per rider and slot, event back-edges are not due at 60 Hz fixtures.

    pair!(new_load_state, a_be_aggression_int_load_state);

    #[test]
    fn be_aggression_int_load_state_boundary() {
        fakes::boundary(new_load_state, 160, &|c, seed| {
            let mut r = prepare(c, seed, 0x0015_61b0, true);
            seed_tables(c, seed);
            put32(c, STREAM, STREAM_VT);
            let delta = (r.next_u32() as i16 as i32 & !3) as u16;
            put16(c, STREAM_VT + 0x10, delta);
            put32(c, STREAM_VT + 0x14, fakes::FAKE);
            let n = match seed % 7 {
                0 => -1i32,
                1 => 0,
                2 => 1,
                3 => 2,
                4 => 3,
                5 => 4,
                _ => (r.next_u32() % 5) as i32 - 1,
            };
            // The uninitialised out-word is what the (fake) stream leaves there: at sp-0xb0 in the
            // old frame, at sp-0x10 where the typed side lends it (below the old body's saves).
            let sp = c.g[SP][0] as u32;
            put32(c, sp.wrapping_sub(0xb0), n as u32);
            put32(c, sp.wrapping_sub(0x10), n as u32);
            c.g[A0][0] = full64(&mut r);
            c.g[A1][0] = (STREAM as u64)
                | if seed % 4 == 0 {
                    0xdead_beef_0000_0000
                } else {
                    0
                };
        });
    }

    // --- BEAggressionInt_DecayAll. ------------------------------------------------------------
    // Branches: rider count -1/0 (skip everything, v0 is the signed count) and 1..4; the race
    // game-path byte 0 (HUD call per slot with j and clamped points) and nonzero (skip); every
    // aggression state (negative, 0..3, >3) and level/points threshold in the step (both sides of
    // 3/4/5, level <= 0), points after the -3 floor; outer and inner loops; profile/character
    // lookup ids rotated through the tables.

    pair!(new_decay_all, a_be_aggression_int_decay_all);

    /// The state machine against a plain restatement of the C++ switch, over every state and
    /// level (and states outside).
    #[test]
    fn aggression_decay_step_matches_the_switch() {
        for st in -2..6i64 {
            for lvl in 0..8i64 {
                let (mut state, mut level, mut points) = (st, lvl, 7);
                match st {
                    0 if lvl >= 3 => (level, points) = (2, 10),
                    1 if lvl >= 4 => (state, level, points) = (3, 2, 10),
                    2 if lvl <= 0 => level = 1,
                    2 if lvl >= 4 => (level, points) = (3, 15),
                    3 if lvl == 0 => (state, level, points) = (1, 3, 15),
                    3 if lvl >= 5 => (level, points) = (4, 20),
                    _ => {}
                }
                assert_eq!(
                    aggression_decay_step(st, lvl, 7),
                    (state, level, points),
                    "state {st} level {lvl}"
                );
            }
        }
    }

    #[test]
    fn be_aggression_int_decay_all_boundary() {
        fakes::boundary(new_decay_all, 240, &|c, seed| {
            let mut r = prepare(c, seed, 0x0015_5e58, true);
            seed_tables(c, seed);
            seed_records(c, &mut r);
            let count = match seed % 7 {
                0 => -1i32,
                1 => 0,
                2 => 1,
                3 => 2,
                4 => 3,
                5 => 4,
                _ => (r.next_u32() % 5) as i32,
            };
            put32(c, RIDER_COUNT, count as u32);
            put8(c, RACE_DB_GAME_PATH, ((seed / 3) % 3) as u8);
            c.g[A0][0] = full64(&mut r);
        });
    }

    // --- BELibrary_SwitchPhase. ---------------------------------------------------------------
    // Branches: all four current phases (0..3) and all four next phases (0..3), exit and enter
    // virtual slots at delta +0x18/+0x20 with nonzero and negative (sign-extended i16) deltas,
    // the next phase re-read from *next after the exit call and stored in the GP-relative word,
    // and the enter call's whole answer left in v0.

    pair!(new_switch_phase, a_be_library_switch_phase);

    #[test]
    fn be_library_switch_phase_boundary() {
        fakes::boundary(new_switch_phase, 120, &|c, seed| {
            let mut r = prepare(c, seed, 0x0015_62b8, false);
            for k in 0..4u32 {
                let obj = OBJ_BASE + 0x40 * k;
                let vt = VT_BASE + 0x40 * k;
                put32(c, obj + 4, vt);
                put32(c, PHASE_TABLE + 4 * k, obj);
                let d_exit = (r.next_u32() as i16 as i32 & !3) as u16;
                let d_enter = (r.next_u32() as i16 as i32 & !3) as u16;
                put16(c, vt + 0x18, d_exit);
                put32(c, vt + 0x1c, fakes::FAKE + 0x10 * (2 * k));
                put16(c, vt + 0x20, d_enter);
                put32(c, vt + 0x24, fakes::FAKE + 0x10 * (2 * k + 1));
            }
            put32(c, GAME_GP.wrapping_sub(GP_PHASE_OFFSET), seed % 4);
            put32(c, PHASE_PTR, (seed / 4) % 4);
            c.g[A0][0] = (PHASE_PTR as u64)
                | if seed % 3 == 0 {
                    0xdead_beef_0000_0000
                } else {
                    0
                };
        });
    }

    // --- BEAggressionInt_Commit / Reset. ---------------------------------------------------
    // Straight-line leaves: no calls, only the return to ra (pc = ra low word) and the untouched
    // v0; checked through boundary_mapped (no fake calls) with a fresh RA and scrambled v0.

    pair!(new_commit, a_be_aggression_int_commit_00155aa0);

    #[test]
    fn be_aggression_int_commit_00155aa0_boundary() {
        fakes::boundary_mapped(
            new_commit,
            40,
            &|c, seed| {
                let _r = prepare(c, seed, 0x0015_5aa0, false);
                c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
            },
            fakes::kernel_map,
            &[],
        );
    }

    pair!(new_reset, a_be_aggression_int_reset_00155aa8);

    #[test]
    fn be_aggression_int_reset_00155aa8_boundary() {
        fakes::boundary_mapped(
            new_reset,
            40,
            &|c, seed| {
                let _r = prepare(c, seed, 0x0015_5aa8, false);
                c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
            },
            fakes::kernel_map,
            &[],
        );
    }
}
