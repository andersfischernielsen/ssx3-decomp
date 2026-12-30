//! `beintmission_2` (be), native (`docs/plans/single-loop.md`, cluster n23, list
//! `list-n23-be-beintmission-2`): the mission/session table scans, the collected-bit accessors,
//! the state save/load helpers, the singleton destroy and the two empty stubs from
//! `src/be/beintmission.cpp`.
//!
//! The mission records (`0x43ee10`, 88 × `0x24`), the peak records (`0x43d950`, 22 × `0x64`),
//! the session table (`0x440770`, 22 × `0x2c`), the profile library (`0x4a6ca8`, per-profile
//! `0x9b50`, per-character `0xf88`, mission flags at `+0x118`, collectible records `0xc` bytes:
//! total byte at `+4`, 64-bit mask at `+8`) and the stream/interface objects stay in guest RAM at
//! their real addresses through the named offsets below. Calls into code that is still
//! register-level stay `call_full`/`gcall` calls by address with whole 64-bit argument lanes
//! (same-unit calls included, so the call logs match the generated bodies'). Whole incoming
//! argument lanes the old bodies forward unchanged (`self`, `rider`, `profile`, `owner`) are
//! passed on whole. Virtual slots are read fresh at each call and called with their gcc 2.9x
//! `this` delta.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, event
//! back-edge delivery timing (native code charges no cycles; the 60 Hz boundary fixtures never
//! make an event due), stale argument registers for callees that ignore them, and the live `v0`
//! each old body leaves (`SetCollected` and `SetCollectedMask` leave the sign-extended total
//! address `PROFILE_LIB + off` the old bodies computed, the two save/load helpers leave their
//! last stream call's `v0`, and the destroy leaves its callee's `v0`; the adapters reproduce
//! those values). `GetSessionInfo` preserves the two different unaligned copy orders of the
//! generated body (matching record: four doublewords read before the first write; fallback:
//! three doublewords read and written before the remaining reads). Kernel services: none.

use crate::abi::ret;
use crate::call::{Unwound, gcall};
use crate::events::{deliver_event_here, event_due};
use crate::guest::Addr;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

/// `BEMissionInt_CountCompletedOnPeak(self, owner)` (0x1543e0).
const COUNT_COMPLETED_ON_PEAK: u32 = 0x0015_43e0;
/// `BEMissionInt_IsMissionComplete(self, id)` (0x153d78).
const IS_MISSION_COMPLETE: u32 = 0x0015_3d78;
/// `BEMissionInt_GetNthMissionOnTrack(self, n, track)` (0x1545b0).
const GET_NTH_MISSION_ON_TRACK: u32 = 0x0015_45b0;
/// `BE_GetRiderCharacter(rider)` (0x14a080).
const BE_GET_RIDER_CHARACTER: u32 = 0x0014_a080;
/// `BE_GetRiderProfile(rider)` (0x14a0e0).
const BE_GET_RIDER_PROFILE: u32 = 0x0014_a0e0;
/// `BE_FindRiderByProfile(profile)` (0x14a130).
const BE_FIND_RIDER_BY_PROFILE: u32 = 0x0014_a130;
/// `BEMissionInt_CountCollectedOnPeak(self, rider, owner)` (0x1535c0).
const COUNT_COLLECTED_ON_PEAK: u32 = 0x0015_35c0;
/// `BEMissionInt_FindMission(self, id)` (0x154240).
const FIND_MISSION: u32 = 0x0015_4240;
/// `__builtin_delete(void*)` (0x317e50).
const BUILTIN_DELETE: u32 = 0x0031_7e50;

// --- Guest data, constants and field offsets. -------------------------------------------------

/// `gp - 0x1eb8`: the `cBEMissionInterface` singleton pointer.
const MISSION_INSTANCE_PTR: u32 = 0x004a_1238;
/// `gp - 0x848`: the running game's `SSXApp` pointer.
const GAME_WORLD_PTR: u32 = 0x004a_28a8;
/// `Game + 0x84`: nonzero while a game is running.
const WORLD_RUNNING: u32 = 0x84;

/// The mission records (`0x440000 - 0x11f0`), 88 × `0x24`.
const MISSION_TABLE: u32 = 0x0043_ee10;
const MISSION_STRIDE: u32 = 0x24;
const MISSION_COUNT: u32 = 88;
const MISSION_ID: u32 = 0x00;
const MISSION_GROUP: u32 = 0x10;
const MISSION_VALUE: u32 = 0x14;
const MISSION_FIELD22: u32 = 0x22;

/// The peak records (`0x440000 - 0x26b0`), 22 × `0x64`; owner field at `+0x54`.
const PEAK_OWNER_TABLE: u32 = 0x0043_d9a4;
const PEAK_STRIDE: u32 = 0x64;
const PEAK_COUNT: u32 = 22;

/// The session records (`0x440000 + 0x770`), 22 × `0x2c`.
const SESSION_TABLE: u32 = 0x0044_0770;
const SESSION_STRIDE: u32 = 0x2c;
const SESSION_COUNT: u32 = 22;
const SESSION_ID: u32 = 0x00;
const SESSION_NAME: u32 = 0x04;
const SESSION_VALUE: u32 = 0x18;

/// The profile library (`D_004A6CA8`): profile stride `0x9b50`, character stride `0xf88`.
const PROFILE_LIB: u32 = 0x004a_6ca8;
const PROFILE_STRIDE: u32 = 0x9b50;
const CHARACTER_STRIDE: u32 = 0xf88;
/// Per-character mission flag words (88 words) inside a profile/character block.
const MISSION_FLAGS_OFFSET: u32 = 0x118;
/// Collectible records: 12 bytes each; the total byte is at `+4` from `PROFILE_LIB` and the
/// 64-bit mask at `+8` from `PROFILE_LIB`.
const COLLECTIBLE_STRIDE: u32 = 0xc;
const TOTALS_OFFSET: u32 = 4;
const MASKS_OFFSET: u32 = 8;
/// The first collectible mask word (`D_004A6CB0_raw`).
const MASK_BASE: u32 = PROFILE_LIB + MASKS_OFFSET;
/// The per-character mission records copied by the save/load helpers.
const CHAR_RECORDS: u32 = PROFILE_LIB + TOTALS_OFFSET;
const CHAR_RECORD_BLOCK_A: u32 = 0x114;
const CHAR_RECORD_BLOCK_B: u32 = 0x160;
const BEMI_STATE_OFFSET: u32 = 0x8;
const BEMI_STATE_SIZE: u32 = 4;
/// The interface's stream vtable slots (`{ i16 delta; i16; u32 fn }`).
const STREAM_READ_SLOT: u32 = 0x10;
const STREAM_WRITE_SLOT: u32 = 0x08;

/// `D_005305F0`: the current race/location index.
const RACE_LOCATION_IDX: u32 = 0x0053_05f0;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`)
/// and return its whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    Ok(icall(c, target, &Args::whole(&regs))?.v0)
}

/// Read a vtable slot's signed delta and function word from the stream's fresh vtable pointer.
fn stream_slot(c: &mut Cpu, stream: u32, slot: u32) -> (u32, u32) {
    let vt = c.lw(stream) as u32;
    let delta = c.lh(vt.wrapping_add(slot)) as u32;
    let func = c.lw(vt.wrapping_add(slot.wrapping_add(4))) as u32;
    (delta, func)
}

/// Copy a session record whose id matched (the generated read/write grouping).
fn copy_session_matching(c: &mut Cpu, src: u32, dst: u32) {
    let q0 = Addr(src).read_u64_unaligned(c);
    let q1 = Addr(src.wrapping_add(8)).read_u64_unaligned(c);
    let q2 = Addr(src.wrapping_add(0x10)).read_u64_unaligned(c);
    let q3 = Addr(src.wrapping_add(0x18)).read_u64_unaligned(c);
    Addr(dst).write_u64_unaligned(c, q0);
    Addr(dst.wrapping_add(8)).write_u64_unaligned(c, q1);
    Addr(dst.wrapping_add(0x10)).write_u64_unaligned(c, q2);
    Addr(dst.wrapping_add(0x18)).write_u64_unaligned(c, q3);
    let q4 = Addr(src.wrapping_add(0x20)).read_u64_unaligned(c);
    let tail = c.lw(src.wrapping_add(0x28));
    Addr(dst.wrapping_add(0x20)).write_u64_unaligned(c, q4);
    c.sw(dst.wrapping_add(0x28), tail);
}

/// Copy the first session record as the fallback (three chunks, then the rest).
fn copy_session_fallback(c: &mut Cpu, dst: u32) {
    let src = SESSION_TABLE;
    let q0 = Addr(src).read_u64_unaligned(c);
    let q1 = Addr(src.wrapping_add(8)).read_u64_unaligned(c);
    let q2 = Addr(src.wrapping_add(0x10)).read_u64_unaligned(c);
    Addr(dst).write_u64_unaligned(c, q0);
    Addr(dst.wrapping_add(8)).write_u64_unaligned(c, q1);
    Addr(dst.wrapping_add(0x10)).write_u64_unaligned(c, q2);
    let q3 = Addr(src.wrapping_add(0x18)).read_u64_unaligned(c);
    let q4 = Addr(src.wrapping_add(0x20)).read_u64_unaligned(c);
    let tail = c.lw(src.wrapping_add(0x28));
    Addr(dst.wrapping_add(0x18)).write_u64_unaligned(c, q3);
    Addr(dst.wrapping_add(0x20)).write_u64_unaligned(c, q4);
    c.sw(dst.wrapping_add(0x28), tail);
}

// --- 1. BEMissionInt_CountCompletedOnPeak (0x1543e0). -------------------------------------------

/// `int BEMissionInt_CountCompletedOnPeak(self, owner)` (0x1543e0): over the 88 mission records
/// and their 22 sub-goals, count those completed whose group matches the sub-goal index and
/// whose sub-goal owner equals `owner` (the owner compare is whole 64-bit against the loaded
/// sign-extended owner word); each candidate asks `BEMissionInt_IsMissionComplete(self, id)`.
pub fn bemissionint_count_completed_on_peak(
    c: &mut Cpu,
    self_full: u64,
    owner_full: u64,
) -> R<u64> {
    let mut count: u32 = 0;
    for i in 0..MISSION_COUNT {
        let record = MISSION_TABLE.wrapping_add(i.wrapping_mul(MISSION_STRIDE));
        let group = rd32(c, record.wrapping_add(MISSION_GROUP));
        for j in 0..PEAK_COUNT {
            if group == j {
                let owner = PEAK_OWNER_TABLE.wrapping_add(j.wrapping_mul(PEAK_STRIDE));
                if c.lw(owner) == owner_full {
                    let id = c.lw(record.wrapping_add(MISSION_ID));
                    let complete =
                        call_full(c, IS_MISSION_COMPLETE, [self_full, id, 0, 0, 0, 0, 0, 0])?;
                    if complete != 0 {
                        count = count.wrapping_add(1);
                    }
                }
            }
            if j + 1 < PEAK_COUNT && event_due(c) {
                deliver_event_here(c, 0x0015_4450);
            }
        }
        if i + 1 < MISSION_COUNT && event_due(c) {
            deliver_event_here(c, 0x0015_4428);
        }
    }
    Ok(sx(count))
}

// --- 2. BEMissionInt_CountCompletedOnPeakFor (0x1544d0). ----------------------------------------

/// `int BEMissionInt_CountCompletedOnPeakFor(self, profile, character, owner)` (0x1544d0):
/// while a game runs, forward to `CountCompletedOnPeak(self, owner)`; otherwise count
/// `(missionFlags[i] >> 3) & 1` for the missions whose peak record's owner is `owner`.
pub fn be_mission_int_count_completed_on_peak_for(
    c: &mut Cpu,
    self_full: u64,
    profile: u32,
    character: u32,
    owner_full: u64,
) -> R<u64> {
    let world = c.lw(GAME_WORLD_PTR) as u32;
    if rd32(c, world.wrapping_add(WORLD_RUNNING)) != 0 {
        return call_full(
            c,
            COUNT_COMPLETED_ON_PEAK,
            [self_full, owner_full, 0, 0, 0, 0, 0, 0],
        );
    }
    let profile_off = (profile as i32).wrapping_mul(PROFILE_STRIDE as i32) as u32;
    let character_off = (character as i32).wrapping_mul(CHARACTER_STRIDE as i32) as u32;
    let mut flags = PROFILE_LIB
        .wrapping_add(profile_off)
        .wrapping_add(character_off)
        .wrapping_add(MISSION_FLAGS_OFFSET);
    let mut cur = MISSION_TABLE;
    let mut count: u32 = 0;
    for i in 0..MISSION_COUNT {
        let group = rd32(c, cur.wrapping_add(MISSION_GROUP));
        let owner_at = PEAK_OWNER_TABLE.wrapping_add(group.wrapping_mul(PEAK_STRIDE));
        if c.lw(owner_at) == owner_full {
            let word = rd32(c, flags);
            count = count.wrapping_add((word >> 3) & 1);
        }
        cur = cur.wrapping_add(MISSION_STRIDE);
        flags = flags.wrapping_add(4);
        if i + 1 < MISSION_COUNT && event_due(c) {
            deliver_event_here(c, 0x0015_4540);
        }
    }
    Ok(sx(count))
}

// --- 3. BEMissionInt_GetNthMissionOnCurrentTrack (0x154588). ------------------------------------

/// `void* BEMissionInt_GetNthMissionOnCurrentTrack(self, n)` (0x154588): forward to
/// `GetNthMissionOnTrack(self, n, D_005305F0[0])`, keeping the whole 64-bit `v0`.
pub fn be_mission_int_get_nth_mission_on_current_track(
    c: &mut Cpu,
    self_full: u64,
    n_full: u64,
) -> R<u64> {
    let track = c.lw(RACE_LOCATION_IDX);
    call_full(
        c,
        GET_NTH_MISSION_ON_TRACK,
        [self_full, n_full, track, 0, 0, 0, 0, 0],
    )
}

// --- 4. BEMissionInt_GetNthMissionOnTrack (0x1545b0). -------------------------------------------

/// `void* BEMissionInt_GetNthMissionOnTrack(self, n, track)` (0x1545b0): the `n`-th mission
/// record (whole 64-bit count compare) whose group equals `track` (whole 64-bit compare), or 0.
pub fn be_mission_int_get_nth_mission_on_track(c: &mut Cpu, n_full: u64, track_full: u64) -> u64 {
    let end = MISSION_TABLE.wrapping_add(MISSION_COUNT.wrapping_mul(MISSION_STRIDE));
    let mut cur = MISSION_TABLE;
    let mut count: u32 = 0;
    let mut group = c.lw(cur.wrapping_add(MISSION_GROUP));
    loop {
        if group != track_full {
            cur = cur.wrapping_add(MISSION_STRIDE);
        } else {
            let not_nth = sx(count) != n_full;
            count = count.wrapping_add(1);
            if not_nth {
                cur = cur.wrapping_add(MISSION_STRIDE);
            } else {
                return c.lw(cur.wrapping_add(MISSION_ID));
            }
        }
        if (sx(cur) as i64) < (sx(end) as i64) {
            group = c.lw(cur.wrapping_add(MISSION_GROUP));
            if event_due(c) {
                deliver_event_here(c, 0x0015_45c8);
            }
        } else {
            return 0;
        }
    }
}

// --- 5. BEMissionInt_GetSessionType (0x1545f8). -------------------------------------------------

/// `int BEMissionInt_GetSessionType(self, id)` (0x1545f8): the value word (`+0x18`) of the
/// session record whose id matches (whole 64-bit compare), or 0.
pub fn be_mission_int_get_session_type(c: &mut Cpu, id_full: u64) -> u64 {
    let end = SESSION_TABLE.wrapping_add(SESSION_COUNT.wrapping_mul(SESSION_STRIDE));
    let mut cur = SESSION_TABLE;
    let mut id = c.lw(cur.wrapping_add(SESSION_ID));
    loop {
        if id != id_full {
            cur = cur.wrapping_add(SESSION_STRIDE);
            if (sx(cur) as i64) < (sx(end) as i64) {
                id = c.lw(cur.wrapping_add(SESSION_ID));
                if event_due(c) {
                    deliver_event_here(c, 0x0015_4608);
                }
            } else {
                return 0;
            }
        } else {
            return c.lw(cur.wrapping_add(SESSION_VALUE));
        }
    }
}

// --- 6. BEMissionInt_SessionTypeAtLeast (0x154630). ---------------------------------------------

/// `bool BEMissionInt_SessionTypeAtLeast(value, session_type)` (0x154630): true when a session
/// record has id `session_type` (whole 64-bit compare) and its loaded value is not signed-less
/// than `value` (signed 64-bit compare).
pub fn be_mission_int_session_type_at_least(c: &mut Cpu, value_full: u64, id_full: u64) -> u64 {
    let end = SESSION_TABLE.wrapping_add(SESSION_COUNT.wrapping_mul(SESSION_STRIDE));
    let mut cur = SESSION_TABLE;
    let mut id = c.lw(cur.wrapping_add(SESSION_ID));
    loop {
        if id != id_full {
            cur = cur.wrapping_add(SESSION_STRIDE);
        } else {
            let rec_value = c.lw(cur.wrapping_add(SESSION_VALUE)) as i64;
            let too_small = rec_value < (value_full as i64);
            cur = cur.wrapping_add(SESSION_STRIDE);
            if !too_small {
                return 1;
            }
        }
        if (sx(cur) as i64) < (sx(end) as i64) {
            id = c.lw(cur.wrapping_add(SESSION_ID));
            if event_due(c) {
                deliver_event_here(c, 0x0015_4640);
            }
        } else {
            return 0;
        }
    }
}

// --- 7. BEMissionInt_GetSessionInfo (0x154678). -------------------------------------------------

/// `void* BEMissionInt_GetSessionInfo(out, self/*unused*/, id)` (0x154678): copy the matching
/// 0x2c-byte session record to `out`, or the first record when none matches; return the whole
/// 64-bit incoming `out` register.
pub fn be_mission_int_get_session_info(c: &mut Cpu, out_full: u64, id_full: u64) -> u64 {
    let dst = out_full as u32;
    let end = SESSION_TABLE.wrapping_add(SESSION_COUNT.wrapping_mul(SESSION_STRIDE));
    let mut cur = SESSION_TABLE;
    let mut id = c.lw(cur.wrapping_add(SESSION_ID));
    loop {
        if id != id_full {
            cur = cur.wrapping_add(SESSION_STRIDE);
            if (sx(cur) as i64) < (sx(end) as i64) {
                id = c.lw(cur.wrapping_add(SESSION_ID));
                if event_due(c) {
                    deliver_event_here(c, 0x0015_4688);
                }
            } else {
                copy_session_fallback(c, dst);
                return out_full;
            }
        } else {
            copy_session_matching(c, cur, dst);
            return out_full;
        }
    }
}

// --- 8. BEMissionInt_GetSessionName (0x154760). -------------------------------------------------

/// `const char* BEMissionInt_GetSessionName(self, id)` (0x154760): pointer to the name field
/// (`+4`) of the matching session record, or 0.
pub fn be_mission_int_get_session_name(c: &mut Cpu, id_full: u64) -> u64 {
    let end = SESSION_TABLE.wrapping_add(SESSION_COUNT.wrapping_mul(SESSION_STRIDE));
    let mut cur = SESSION_TABLE;
    let mut name = SESSION_TABLE.wrapping_add(SESSION_NAME);
    loop {
        let id = c.lw(cur.wrapping_add(SESSION_ID));
        let mismatch = id != id_full;
        cur = cur.wrapping_add(SESSION_STRIDE);
        if mismatch {
            let in_table = (sx(cur) as i64) < (sx(end) as i64);
            name = name.wrapping_add(SESSION_STRIDE);
            if in_table {
                if event_due(c) {
                    deliver_event_here(c, 0x0015_4778);
                }
            } else {
                return 0;
            }
        } else {
            return sx(name);
        }
    }
}

// --- 9. BEMissionInt_GetMissionField22 (0x1547a0). ----------------------------------------------

/// `int16 BEMissionInt_GetMissionField22(self, id)` (0x1547a0): the signed halfword at `+0x22`
/// of the mission record whose id matches (whole 64-bit compare), or 0.
pub fn mission_get_field22(c: &mut Cpu, id_full: u64) -> u64 {
    let end = MISSION_TABLE.wrapping_add(MISSION_COUNT.wrapping_mul(MISSION_STRIDE));
    let mut cur = MISSION_TABLE;
    let mut id = c.lw(cur.wrapping_add(MISSION_ID));
    loop {
        if id != id_full {
            cur = cur.wrapping_add(MISSION_STRIDE);
            if (sx(cur) as i64) < (sx(end) as i64) {
                id = c.lw(cur.wrapping_add(MISSION_ID));
                if event_due(c) {
                    deliver_event_here(c, 0x0015_47b0);
                }
            } else {
                return 0;
            }
        } else {
            return c.lh(cur.wrapping_add(MISSION_FIELD22));
        }
    }
}

// --- 10. BEMissionInt_LoadState (0x154898). -----------------------------------------------------

/// `void BEMissionInt_LoadState(self, stream)` (0x154898): ask player 0's character, then read
/// that character's two record blocks and the interface's state word (+8, 4 bytes) through
/// stream vtable slot 2 (`+0x10`/`+0x14`), re-reading the v-table before each call.
pub fn bemission_int_load_state(c: &mut Cpu, self_ptr: u32, stream: u32) -> R<()> {
    let character = call_full(c, BE_GET_RIDER_CHARACTER, [0, 0, 0, 0, 0, 0, 0, 0])?;
    let off = (character as u32).wrapping_mul(CHARACTER_STRIDE);
    let records = CHAR_RECORDS.wrapping_add(off);

    let (delta, func) = stream_slot(c, stream, STREAM_READ_SLOT);
    let this = stream.wrapping_add(delta);
    let _ = gcall(c, func, [this, records, CHAR_RECORD_BLOCK_A])?;

    let (delta, func) = stream_slot(c, stream, STREAM_READ_SLOT);
    let this = stream.wrapping_add(delta);
    let data = records.wrapping_add(CHAR_RECORD_BLOCK_A);
    let _ = gcall(c, func, [this, data, CHAR_RECORD_BLOCK_B])?;

    let (delta, func) = stream_slot(c, stream, STREAM_READ_SLOT);
    let this = stream.wrapping_add(delta);
    let state = self_ptr.wrapping_add(BEMI_STATE_OFFSET);
    let _ = gcall(c, func, [this, state, BEMI_STATE_SIZE])?;
    Ok(())
}

// --- 11. BEMissionInt_DestroyInstance (0x15bcd0). -----------------------------------------------

/// `void BEMissionInt_DestroyInstance(void)` (0x15bcd0): delete the singleton passed in `a0`
/// (the sign-extended word at `gp-0x1eb8`) and clear the global word.
pub fn be_mission_int_destroy_instance(c: &mut Cpu) -> R<()> {
    let instance = c.lw(MISSION_INSTANCE_PTR);
    let _ = call_full(c, BUILTIN_DELETE, [instance, 0, 0, 0, 0, 0, 0, 0])?;
    c.sw(MISSION_INSTANCE_PTR, 0);
    Ok(())
}

// --- 12. BEMissionInt_SaveState (0x1547e8). -----------------------------------------------------

/// `void BEMissionInt_SaveState(self, stream)` (0x1547e8): ask player 0's character, then write
/// that character's two record blocks and the interface's state word (+8, 4 bytes) through
/// stream vtable slot 1 (`+0x8`/`+0xc`), re-reading the v-table before each call.
pub fn be_mission_int_save_state(c: &mut Cpu, self_ptr: u32, stream: u32) -> R<()> {
    let character = call_full(c, BE_GET_RIDER_CHARACTER, [0, 0, 0, 0, 0, 0, 0, 0])?;
    let off = (character as u32).wrapping_mul(CHARACTER_STRIDE);
    let records = CHAR_RECORDS.wrapping_add(off);

    let (delta, func) = stream_slot(c, stream, STREAM_WRITE_SLOT);
    let this = stream.wrapping_add(delta);
    let _ = gcall(c, func, [this, records, CHAR_RECORD_BLOCK_A])?;

    let (delta, func) = stream_slot(c, stream, STREAM_WRITE_SLOT);
    let this = stream.wrapping_add(delta);
    let data = records.wrapping_add(CHAR_RECORD_BLOCK_A);
    let _ = gcall(c, func, [this, data, CHAR_RECORD_BLOCK_B])?;

    let (delta, func) = stream_slot(c, stream, STREAM_WRITE_SLOT);
    let this = stream.wrapping_add(delta);
    let state = self_ptr.wrapping_add(BEMI_STATE_OFFSET);
    let _ = gcall(c, func, [this, state, BEMI_STATE_SIZE])?;
    Ok(())
}

// --- 13. BEMissionInt_CountCollectedBitsOnPeak (0x153708). --------------------------------------

/// `int BEMissionInt_CountCollectedBitsOnPeak(self, profile, character, owner)` (0x153708):
/// while a game runs, find the rider for `profile` and ask `CountCollectedOnPeak(self, rider,
/// owner)` (whole 64-bit lanes); otherwise sum the set bits of each owner-matched peak's 64-bit
/// collectible mask for the profile/character block.
pub fn be_mission_int_count_collected_bits_on_peak(
    c: &mut Cpu,
    self_full: u64,
    profile_full: u64,
    character: u32,
    owner_full: u64,
) -> R<u64> {
    let world = c.lw(GAME_WORLD_PTR) as u32;
    if rd32(c, world.wrapping_add(WORLD_RUNNING)) != 0 {
        let rider_full = call_full(
            c,
            BE_FIND_RIDER_BY_PROFILE,
            [profile_full, 0, 0, 0, 0, 0, 0, 0],
        )?;
        return call_full(
            c,
            COUNT_COLLECTED_ON_PEAK,
            [self_full, rider_full, owner_full, 0, 0, 0, 0, 0],
        );
    }
    let profile_off = (profile_full as u32).wrapping_mul(PROFILE_STRIDE);
    let character_off = character.wrapping_mul(CHARACTER_STRIDE);
    let base_off = profile_off.wrapping_add(character_off);
    let mut sum: u32 = 0;
    for j in 0..PEAK_COUNT {
        let owner_at = PEAK_OWNER_TABLE.wrapping_add(j.wrapping_mul(PEAK_STRIDE));
        if c.lw(owner_at) == owner_full {
            let mask = MASK_BASE
                .wrapping_add(base_off)
                .wrapping_add(j.wrapping_mul(COLLECTIBLE_STRIDE));
            let mut bits: u32 = 0;
            for k in 0..64u32 {
                let word = rd32(c, mask.wrapping_add((k >> 5) << 2));
                if (word & (1u32 << (k & 31))) != 0 {
                    bits = bits.wrapping_add(1);
                }
                if k + 1 < 64 && event_due(c) {
                    deliver_event_here(c, 0x0015_37e0);
                }
            }
            sum = sum.wrapping_add(bits);
        }
        if j + 1 < PEAK_COUNT && event_due(c) {
            deliver_event_here(c, 0x0015_37a8);
        }
    }
    Ok(sx(sum))
}

// --- 14. BEMissionInt_GetPeakCollectedCount (0x1533f8). -----------------------------------------

/// `int BEMissionInt_GetPeakCollectedCount(self, rider, idx)` (0x1533f8): sum the signed total
/// bytes of 17 collectible records of the rider's profile/character block starting at `idx`.
pub fn be_mission_int_get_peak_collected_count(c: &mut Cpu, rider_full: u64, idx: u32) -> R<u64> {
    let profile_full = call_full(c, BE_GET_RIDER_PROFILE, [rider_full, 0, 0, 0, 0, 0, 0, 0])?;
    let character_full = call_full(c, BE_GET_RIDER_CHARACTER, [rider_full, 0, 0, 0, 0, 0, 0, 0])?;
    let profile_off = (profile_full as u32).wrapping_mul(PROFILE_STRIDE);
    let character_off = (character_full as u32).wrapping_mul(CHARACTER_STRIDE);
    let idx_off = idx.wrapping_mul(COLLECTIBLE_STRIDE);
    let mut at = PROFILE_LIB
        .wrapping_add(profile_off)
        .wrapping_add(character_off)
        .wrapping_add(idx_off)
        .wrapping_add(TOTALS_OFFSET);
    let mut sum: u32 = 0;
    for n in 0..17u32 {
        let byte = c.lb(at) as u32;
        sum = sum.wrapping_add(byte);
        at = at.wrapping_add(COLLECTIBLE_STRIDE);
        if n + 1 < 17 && event_due(c) {
            deliver_event_here(c, 0x0015_3460);
        }
    }
    Ok(sx(sum))
}

// --- 15. BEMissionInt_SetCollected (0x153b00). --------------------------------------------------

/// `void BEMissionInt_SetCollected(self, rider, bit, idx)` (0x153b00): set `bit` in the
/// collectible mask of `(idx + D_005305F0[0])` for the rider's profile/character, then count
/// that mask's 64 set bits into the record's total byte. Returns the sign-extended total base
/// (`PROFILE_LIB + off`) the old body leaves in `v0`.
pub fn be_mission_int_set_collected(
    c: &mut Cpu,
    rider_full: u64,
    bit_full: u64,
    idx: u32,
) -> R<u64> {
    let profile_full = call_full(c, BE_GET_RIDER_PROFILE, [rider_full, 0, 0, 0, 0, 0, 0, 0])?;
    let character_full = call_full(c, BE_GET_RIDER_CHARACTER, [rider_full, 0, 0, 0, 0, 0, 0, 0])?;
    let profile_off = (profile_full as u32).wrapping_mul(PROFILE_STRIDE);
    let character_off = (character_full as u32).wrapping_mul(CHARACTER_STRIDE);
    let idx_off = idx.wrapping_mul(COLLECTIBLE_STRIDE);
    let loc1 = rd32(c, RACE_LOCATION_IDX);
    let loc_off1 = loc1.wrapping_mul(COLLECTIBLE_STRIDE);
    let off1 = profile_off
        .wrapping_add(character_off)
        .wrapping_add(idx_off)
        .wrapping_add(loc_off1);

    let nonneg = (bit_full as i64) > -1;
    let adjusted = if nonneg {
        bit_full as u32
    } else {
        (bit_full as u32).wrapping_add(0x1f)
    };
    let word_off = ((adjusted as i32 >> 5) as u32).wrapping_shl(2);
    let mask_ptr = MASK_BASE.wrapping_add(off1).wrapping_add(word_off);
    let old_word = rd32(c, mask_ptr);
    let set_word = old_word | (1u32 << (bit_full as u32 & 31));
    c.sw(mask_ptr, set_word as u64);

    let loc2 = rd32(c, RACE_LOCATION_IDX);
    let loc_off2 = loc2.wrapping_mul(COLLECTIBLE_STRIDE);
    let mask_base = MASK_BASE
        .wrapping_add(profile_off)
        .wrapping_add(character_off)
        .wrapping_add(idx_off)
        .wrapping_add(loc_off2);
    let mut count: u32 = 0;
    for k in 0..64u32 {
        let word = rd32(c, mask_base.wrapping_add((k >> 5) << 2));
        if (word & (1u32 << (k & 31))) != 0 {
            count = count.wrapping_add(1);
        }
        if k + 1 < 64 && event_due(c) {
            deliver_event_here(c, 0x0015_3be0);
        }
    }

    let loc3 = rd32(c, RACE_LOCATION_IDX);
    let loc_off3 = loc3.wrapping_mul(COLLECTIBLE_STRIDE);
    let final_off = profile_off
        .wrapping_add(character_off)
        .wrapping_add(idx_off)
        .wrapping_add(loc_off3);
    let live_v0 = sx(PROFILE_LIB.wrapping_add(final_off));
    c.sb((live_v0 as u32).wrapping_add(TOTALS_OFFSET), count as u64);
    Ok(live_v0)
}

// --- 16. BEMissionInt_GetMissionValue (0x153f68). -----------------------------------------------

/// `int BEMissionInt_GetMissionValue(self, id)` (0x153f68): the word at `+0x14` of the mission
/// record `FindMission(self, id)` selects (the low 32-bit index times `0x24`).
pub fn be_mission_int_get_mission_value(c: &mut Cpu, self_full: u64, id_full: u64) -> R<u64> {
    let index_full = call_full(c, FIND_MISSION, [self_full, id_full, 0, 0, 0, 0, 0, 0])?;
    let index = index_full as u32;
    let off = (index as i32).wrapping_mul(MISSION_STRIDE as i32) as u32;
    let record = MISSION_TABLE.wrapping_add(off);
    Ok(c.lw(record.wrapping_add(MISSION_VALUE)))
}

// --- 17. BEMissionInt_EmptyStub_47d8 (0x1547d8). ------------------------------------------------

/// `void BEMissionInt_EmptyStub_47d8(void*)` (0x1547d8): empty stub; leaves `v0` untouched.
pub fn be_mission_int_empty_stub_47d8() {}

// --- 18. BEMissionInt_EmptyStub_47e0 (0x1547e0). ------------------------------------------------

/// `void BEMissionInt_EmptyStub_47e0(void*)` (0x1547e0): empty stub; leaves `v0` untouched.
pub fn be_mission_int_empty_stub_47e0() {}

// --- 19. BEMissionInt_SetCollectedMask (0x1539a8). ----------------------------------------------

/// `void BEMissionInt_SetCollectedMask(rider, idx, src)` (0x1539a8): copy the 8-byte mask at
/// `src` into `(idx + D_005305F0[0])` of the rider's profile/character record and count its 64
/// set bits into the record's total byte. Returns the sign-extended total base the old body
/// leaves in `v0`.
pub fn be_mission_int_set_collected_mask(
    c: &mut Cpu,
    rider_full: u64,
    idx: u32,
    src: u32,
) -> R<u64> {
    let profile_full = call_full(c, BE_GET_RIDER_PROFILE, [rider_full, 0, 0, 0, 0, 0, 0, 0])?;
    let character_full = call_full(c, BE_GET_RIDER_CHARACTER, [rider_full, 0, 0, 0, 0, 0, 0, 0])?;
    let profile_off = (profile_full as u32).wrapping_mul(PROFILE_STRIDE);
    let character_off = (character_full as u32).wrapping_mul(CHARACTER_STRIDE);
    let idx_off = idx.wrapping_mul(COLLECTIBLE_STRIDE);
    let loc1 = rd32(c, RACE_LOCATION_IDX);
    let loc_off1 = loc1.wrapping_mul(COLLECTIBLE_STRIDE);
    let dst = MASK_BASE
        .wrapping_add(profile_off)
        .wrapping_add(character_off)
        .wrapping_add(idx_off)
        .wrapping_add(loc_off1);

    let mask = Addr(src).read_u64_unaligned(c);
    Addr(dst).write_u64_unaligned(c, mask);

    let mut count: u32 = 0;
    for k in 0..64u32 {
        let word = rd32(c, dst.wrapping_add((k >> 5) << 2));
        if (word & (1u32 << (k & 31))) != 0 {
            count = count.wrapping_add(1);
        }
        if k + 1 < 64 && event_due(c) {
            deliver_event_here(c, 0x0015_3a60);
        }
    }

    let loc2 = rd32(c, RACE_LOCATION_IDX);
    let loc_off2 = loc2.wrapping_mul(COLLECTIBLE_STRIDE);
    let final_off = profile_off
        .wrapping_add(character_off)
        .wrapping_add(idx_off)
        .wrapping_add(loc_off2);
    let live_v0 = sx(PROFILE_LIB.wrapping_add(final_off));
    c.sb((live_v0 as u32).wrapping_add(TOTALS_OFFSET), count as u64);
    Ok(live_v0)
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_bemissionint_count_completed_on_peak(c: &mut Cpu) {
    adapt(c, e_bemissionint_count_completed_on_peak)
}

fn e_bemissionint_count_completed_on_peak(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(bemissionint_count_completed_on_peak(
        c,
        a.d(0),
        a.d(1),
    )?))
}

fn a_be_mission_int_count_completed_on_peak_for(c: &mut Cpu) {
    adapt(c, e_be_mission_int_count_completed_on_peak_for)
}

fn e_be_mission_int_count_completed_on_peak_for(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(be_mission_int_count_completed_on_peak_for(
        c,
        a.d(0),
        a.d(1) as u32,
        a.d(2) as u32,
        a.d(3),
    )?))
}

fn a_be_mission_int_get_nth_mission_on_current_track(c: &mut Cpu) {
    adapt(c, e_be_mission_int_get_nth_mission_on_current_track)
}

fn e_be_mission_int_get_nth_mission_on_current_track(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(be_mission_int_get_nth_mission_on_current_track(
        c,
        a.d(0),
        a.d(1),
    )?))
}

fn a_be_mission_int_get_nth_mission_on_track(c: &mut Cpu) {
    adapt(c, e_be_mission_int_get_nth_mission_on_track)
}

fn e_be_mission_int_get_nth_mission_on_track(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(be_mission_int_get_nth_mission_on_track(
        c,
        a.d(1),
        a.d(2),
    )))
}

fn a_be_mission_int_get_session_type(c: &mut Cpu) {
    adapt(c, e_be_mission_int_get_session_type)
}

fn e_be_mission_int_get_session_type(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(be_mission_int_get_session_type(c, a.d(1))))
}

fn a_be_mission_int_session_type_at_least(c: &mut Cpu) {
    adapt(c, e_be_mission_int_session_type_at_least)
}

fn e_be_mission_int_session_type_at_least(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(be_mission_int_session_type_at_least(
        c,
        a.d(1),
        a.d(2),
    )))
}

fn a_be_mission_int_get_session_info(c: &mut Cpu) {
    adapt(c, e_be_mission_int_get_session_info)
}

fn e_be_mission_int_get_session_info(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(be_mission_int_get_session_info(c, a.d(0), a.d(2))))
}

fn a_be_mission_int_get_session_name(c: &mut Cpu) {
    adapt(c, e_be_mission_int_get_session_name)
}

fn e_be_mission_int_get_session_name(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(be_mission_int_get_session_name(c, a.d(1))))
}

fn a_mission_get_field22(c: &mut Cpu) {
    adapt(c, e_mission_get_field22)
}

fn e_mission_get_field22(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(mission_get_field22(c, a.d(1))))
}

fn a_bemission_int_load_state(c: &mut Cpu) {
    adapt(c, e_bemission_int_load_state)
}

fn e_bemission_int_load_state(c: &mut Cpu, a: &Args) -> Done {
    bemission_int_load_state(c, a.d(0) as u32, a.d(1) as u32)?;
    Ok(Out::VOID)
}

fn a_be_mission_int_destroy_instance(c: &mut Cpu) {
    adapt(c, e_be_mission_int_destroy_instance)
}

fn e_be_mission_int_destroy_instance(c: &mut Cpu, _: &Args) -> Done {
    be_mission_int_destroy_instance(c)?;
    Ok(Out::VOID)
}

fn a_be_mission_int_save_state(c: &mut Cpu) {
    adapt(c, e_be_mission_int_save_state)
}

fn e_be_mission_int_save_state(c: &mut Cpu, a: &Args) -> Done {
    be_mission_int_save_state(c, a.d(0) as u32, a.d(1) as u32)?;
    Ok(Out::VOID)
}

fn a_be_mission_int_count_collected_bits_on_peak(c: &mut Cpu) {
    adapt(c, e_be_mission_int_count_collected_bits_on_peak)
}

fn e_be_mission_int_count_collected_bits_on_peak(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(be_mission_int_count_collected_bits_on_peak(
        c,
        a.d(0),
        a.d(1),
        a.d(2) as u32,
        a.d(3),
    )?))
}

fn a_be_mission_int_get_peak_collected_count(c: &mut Cpu) {
    adapt(c, e_be_mission_int_get_peak_collected_count)
}

fn e_be_mission_int_get_peak_collected_count(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(be_mission_int_get_peak_collected_count(
        c,
        a.d(1),
        a.d(2) as u32,
    )?))
}

fn a_be_mission_int_set_collected(c: &mut Cpu) {
    adapt(c, e_be_mission_int_set_collected)
}

fn e_be_mission_int_set_collected(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(be_mission_int_set_collected(
        c,
        a.d(1),
        a.d(2),
        a.d(3) as u32,
    )?))
}

fn a_be_mission_int_get_mission_value(c: &mut Cpu) {
    adapt(c, e_be_mission_int_get_mission_value)
}

fn e_be_mission_int_get_mission_value(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(be_mission_int_get_mission_value(
        c,
        a.d(0),
        a.d(1),
    )?))
}

fn a_be_mission_int_empty_stub_47d8(c: &mut Cpu) {
    be_mission_int_empty_stub_47d8();
    ret(c);
}

fn a_be_mission_int_empty_stub_47e0(c: &mut Cpu) {
    be_mission_int_empty_stub_47e0();
    ret(c);
}

fn a_be_mission_int_set_collected_mask(c: &mut Cpu) {
    adapt(c, e_be_mission_int_set_collected_mask)
}

fn e_be_mission_int_set_collected_mask(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(be_mission_int_set_collected_mask(
        c,
        a.d(1),
        a.d(2) as u32,
        a.d(3) as u32,
    )?))
}

/// The replacements of this unit: (address, adapter, name).
/// BEMissionInt_GetNthMissionOnCurrentTrack called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_be_mission_int_get_nth_mission_on_current_track(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00154588;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_be_mission_int_get_nth_mission_on_current_track)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            0,
            0,
            0,
            0,
            0,
            0,
        ],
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
        let r = be_mission_int_get_nth_mission_on_current_track(
            c,
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
        );
        done_u64(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// BEMissionInt_SetCollected called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_be_mission_int_set_collected(
    c: &mut Cpu,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00153b00;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_be_mission_int_set_collected)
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
        let r = be_mission_int_set_collected(
            c,
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
            ssx3_ee_rt::cpu::sx(x3) as u32,
        );
        done_u64(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0015_43e0,
        a_bemissionint_count_completed_on_peak,
        "BEMissionInt_CountCompletedOnPeak",
    ),
    (
        0x0015_44d0,
        a_be_mission_int_count_completed_on_peak_for,
        "BEMissionInt_CountCompletedOnPeakFor",
    ),
    (
        0x0015_4588,
        a_be_mission_int_get_nth_mission_on_current_track,
        "BEMissionInt_GetNthMissionOnCurrentTrack",
    ),
    (
        0x0015_45b0,
        a_be_mission_int_get_nth_mission_on_track,
        "BEMissionInt_GetNthMissionOnTrack",
    ),
    (
        0x0015_45f8,
        a_be_mission_int_get_session_type,
        "BEMissionInt_GetSessionType",
    ),
    (
        0x0015_4630,
        a_be_mission_int_session_type_at_least,
        "BEMissionInt_SessionTypeAtLeast",
    ),
    (
        0x0015_4678,
        a_be_mission_int_get_session_info,
        "BEMissionInt_GetSessionInfo",
    ),
    (
        0x0015_4760,
        a_be_mission_int_get_session_name,
        "BEMissionInt_GetSessionName",
    ),
    (
        0x0015_47a0,
        a_mission_get_field22,
        "BEMissionInt_GetMissionField22",
    ),
    (
        0x0015_4898,
        a_bemission_int_load_state,
        "BEMissionInt_LoadState",
    ),
    (
        0x0015_bcd0,
        a_be_mission_int_destroy_instance,
        "BEMissionInt_DestroyInstance",
    ),
    (
        0x0015_47e8,
        a_be_mission_int_save_state,
        "BEMissionInt_SaveState",
    ),
    (
        0x0015_3708,
        a_be_mission_int_count_collected_bits_on_peak,
        "BEMissionInt_CountCollectedBitsOnPeak",
    ),
    (
        0x0015_33f8,
        a_be_mission_int_get_peak_collected_count,
        "BEMissionInt_GetPeakCollectedCount",
    ),
    (
        0x0015_3b00,
        a_be_mission_int_set_collected,
        "BEMissionInt_SetCollected",
    ),
    (
        0x0015_3f68,
        a_be_mission_int_get_mission_value,
        "BEMissionInt_GetMissionValue",
    ),
    (
        0x0015_47d8,
        a_be_mission_int_empty_stub_47d8,
        "BEMissionInt_EmptyStub_47d8",
    ),
    (
        0x0015_47e0,
        a_be_mission_int_empty_stub_47e0,
        "BEMissionInt_EmptyStub_47e0",
    ),
    (
        0x0015_39a8,
        a_be_mission_int_set_collected_mask,
        "BEMissionInt_SetCollectedMask",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, Rng, fill};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n23/gates.tsv`
    /// row `beintmission_2`).
    const GATE: u32 = DATA + 0x30d0;
    const MAGIC: u32 = 0x5e23_000e;

    // Fixture range: DATA + 0xa4_0000 .. DATA + 0xa8_0000.
    const FIX: u32 = DATA + 0xa4_0000;
    const RESULT: u32 = FIX;
    const CFG: u32 = FIX + 0x100;
    const JOURNAL: u32 = FIX + 0x400;

    // CFG words (64-bit answers).
    const CFG_RET_CHAR: u32 = 0x00;
    const CFG_RET_PROFILE: u32 = 0x08;
    const CFG_RET_RIDER: u32 = 0x10;
    const CFG_RET_MISSION: u32 = 0x18;
    const CFG_RET_COUNT: u32 = 0x20;
    const CFG_RET_DELETE: u32 = 0x28;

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

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident |$c:ident| $body:expr;)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c);
                    }
                    $body
                }
            )*

            fn arm(c: &mut Cpu) {
                $(
                    hook(
                        ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)),
                        $name);
                )*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_is_mission_complete s01 OVERRIDE_00153D78 f_00153d78__generated |c| {
            let id = c.g[A1][0] as u32;
            let v = (id.wrapping_mul(0x9e37_79b9) >> 7) & 1;
            c.g[V0][0] = sx(v);
            c.pc = c.g[RA][0] as u32;
        };
        fake_count_completed_on_peak s01 OVERRIDE_001543E0 f_001543e0__generated |c| {
            let a0 = c.g[A0][0];
            let a1 = c.g[A1][0];
            put64(c, JOURNAL + 0x10, a0);
            put64(c, JOURNAL + 0x18, a1);
            c.g[V0][0] = c.bus.read64(CFG + CFG_RET_COUNT);
            c.pc = c.g[RA][0] as u32;
        };
        fake_get_nth_mission_on_track s01 OVERRIDE_001545B0 f_001545b0__generated |c| {
            let a0 = c.g[A0][0];
            let a1 = c.g[A1][0];
            let a2 = c.g[A2][0];
            put64(c, JOURNAL + 0x20, a0);
            put64(c, JOURNAL + 0x28, a1);
            put64(c, JOURNAL + 0x30, a2);
            c.g[V0][0] = 0xdead_beef_0000_0000u64 ^ a0.rotate_left(5) ^ a1 ^ a2.rotate_left(13);
            c.pc = c.g[RA][0] as u32;
        };
        fake_be_get_rider_character s01 OVERRIDE_0014A080 f_0014a080__generated |c| {
            let a0 = c.g[A0][0];
            put64(c, JOURNAL + 0x40, a0);
            c.g[V0][0] = c.bus.read64(CFG + CFG_RET_CHAR);
            c.pc = c.g[RA][0] as u32;
        };
        fake_be_get_rider_profile s01 OVERRIDE_0014A0E0 f_0014a0e0__generated |c| {
            let a0 = c.g[A0][0];
            put64(c, JOURNAL + 0x48, a0);
            c.g[V0][0] = c.bus.read64(CFG + CFG_RET_PROFILE);
            c.pc = c.g[RA][0] as u32;
        };
        fake_be_find_rider_by_profile s01 OVERRIDE_0014A130 f_0014a130__generated |c| {
            let a0 = c.g[A0][0];
            put64(c, JOURNAL + 0x50, a0);
            c.g[V0][0] = c.bus.read64(CFG + CFG_RET_RIDER);
            c.pc = c.g[RA][0] as u32;
        };
        fake_count_collected_on_peak s01 OVERRIDE_001535C0 f_001535c0__generated |c| {
            let a0 = c.g[A0][0];
            let a1 = c.g[A1][0];
            let a2 = c.g[A2][0];
            put64(c, JOURNAL + 0x58, a0);
            put64(c, JOURNAL + 0x60, a1);
            put64(c, JOURNAL + 0x68, a2);
            c.g[V0][0] =
                a0.rotate_left(17) ^ a1.rotate_left(3) ^ a2 ^ 0xdead_beef_dead_beefu64;
            c.pc = c.g[RA][0] as u32;
        };
        fake_builtin_delete s10 OVERRIDE_00317E50 f_00317e50__generated |c| {
            let a0 = c.g[A0][0];
            put64(c, JOURNAL + 0x70, a0);
            c.g[V0][0] = c.bus.read64(CFG + CFG_RET_DELETE);
            c.pc = c.g[RA][0] as u32;
        };
        fake_find_mission s01 OVERRIDE_00154240 f_00154240__generated |c| {
            let a0 = c.g[A0][0];
            let a1 = c.g[A1][0];
            put64(c, JOURNAL + 0x78, a0);
            put64(c, JOURNAL + 0x80, a1);
            c.g[V0][0] = c.bus.read64(CFG + CFG_RET_MISSION);
            c.pc = c.g[RA][0] as u32;
        };
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        put64(c, RESULT, 0);
        for i in 0..(0x100u32 / 4) {
            put32(c, CFG + 4 * i, 0);
        }
        arm(c);
        r
    }

    macro_rules! result_wrappers {
        ($new:ident, $adapter:ident) => {
            fn $new(c: &mut Cpu) {
                $adapter(c);
                let v = c.g[V0][0];
                put64(c, RESULT, v);
            }
        };
    }

    // --- 1. BEMissionInt_CountCompletedOnPeak. -------------------------------------------------
    // Branches reached: 88×22 scan; group == j and group != j; owner match and mismatch (whole
    // 64-bit owner compare, including noncanonical high words); IsMissionComplete 0 and nonzero;
    // unwind out of IsMissionComplete. Not reached: event back-edge delivery, the outer peak
    // group test beyond the 22 sub-goals (always false).

    result_wrappers!(new_count_on_peak, a_bemissionint_count_completed_on_peak);

    #[test]
    fn bemissionint_count_completed_on_peak_boundary() {
        const ENTRY: u32 = 0x0015_43e0;
        fakes::boundary(new_count_on_peak, 48, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            let owner = 1 + (seed % 3);
            let owner_full = if seed % 9 == 0 {
                0xdead_beef_0000_0000u64 | owner as u64
            } else {
                sx(owner)
            };
            for i in 0..88u32 {
                let rec = MISSION_TABLE.wrapping_add(i.wrapping_mul(MISSION_STRIDE));
                put32(c, rec.wrapping_add(MISSION_ID), 0x1000 + i);
                put32(c, rec.wrapping_add(MISSION_GROUP), i % 22);
                put32(c, rec.wrapping_add(MISSION_VALUE), r.next_u32());
            }
            for j in 0..22u32 {
                let own = if (j + seed) % 3 == 0 {
                    owner
                } else {
                    owner + 100
                };
                put32(
                    c,
                    PEAK_OWNER_TABLE.wrapping_add(j.wrapping_mul(PEAK_STRIDE)),
                    own,
                );
            }
            c.g[A0][0] = high_bits(&mut r, seed) | (FIX + 0x1000) as u64;
            c.g[A1][0] = owner_full;
        });
    }

    // --- 2. BEMissionInt_CountCompletedOnPeakFor. ----------------------------------------------
    // Branches reached: running game (forward `CountCompletedOnPeak` with whole self/owner
    // lanes and whole 64-bit return) and not running (88-record scan, peak-owner match/mismatch
    // with whole 64-bit compare, mission-flag bit 3 set/clear, signed profile/character offsets).
    // Not reached: event back-edge delivery.

    result_wrappers!(
        new_count_on_peak_for,
        a_be_mission_int_count_completed_on_peak_for
    );

    #[test]
    fn be_mission_int_count_completed_on_peak_for_boundary() {
        const ENTRY: u32 = 0x0015_44d0;
        fakes::boundary(new_count_on_peak_for, 48, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            let world = FIX + 0x2000;
            put32(c, GAME_WORLD_PTR, world);
            let forward = seed % 3 != 0;
            put32(
                c,
                world.wrapping_add(WORLD_RUNNING),
                if forward { 1 } else { 0 },
            );
            let profile = seed % 3;
            let character = (seed / 3) % 4;
            let owner_low = 1 + (seed % 4);
            let owner_full = if seed % 5 == 0 {
                high_bits(&mut r, seed) | owner_low as u64
            } else {
                sx(owner_low)
            };
            put64(
                c,
                CFG + CFG_RET_COUNT,
                0xdead_beef_0000_0000u64 ^ ((seed as u64) << 32) ^ 0x1234_5678,
            );
            for i in 0..88u32 {
                let rec = MISSION_TABLE.wrapping_add(i.wrapping_mul(MISSION_STRIDE));
                put32(c, rec.wrapping_add(MISSION_ID), 0x1000 + i);
                put32(c, rec.wrapping_add(MISSION_GROUP), i % 22);
                put32(c, rec.wrapping_add(MISSION_VALUE), r.next_u32());
            }
            for j in 0..22u32 {
                let own = if (j + seed) % 4 == 0 {
                    owner_low
                } else {
                    owner_low + 50 + j
                };
                put32(
                    c,
                    PEAK_OWNER_TABLE.wrapping_add(j.wrapping_mul(PEAK_STRIDE)),
                    own,
                );
            }
            let flags_base = PROFILE_LIB
                .wrapping_add(profile.wrapping_mul(PROFILE_STRIDE))
                .wrapping_add(character.wrapping_mul(CHARACTER_STRIDE))
                .wrapping_add(MISSION_FLAGS_OFFSET);
            for i in 0..88u32 {
                let w = if (i + seed) % 5 == 0 {
                    8
                } else if (i + seed) % 3 == 0 {
                    0xffff_fff7
                } else {
                    r.next_u32()
                };
                put32(c, flags_base.wrapping_add(4 * i), w);
            }
            c.g[A0][0] = high_bits(&mut r, seed.wrapping_add(1)) | (FIX + 0x3000) as u64;
            c.g[A1][0] = high_bits(&mut r, seed.wrapping_add(2)) | profile as u64;
            c.g[A2][0] = high_bits(&mut r, seed.wrapping_add(3)) | character as u64;
            c.g[A3][0] = owner_full;
        });
    }

    // --- 3. BEMissionInt_GetNthMissionOnCurrentTrack. ------------------------------------------
    // Branches reached: straight line; whole 64-bit self/n forwarded to GetNthMissionOnTrack,
    // the current track word loaded sign-extended as a whole 64-bit third lane; whole 64-bit
    // callee result passed through. Not reached: none.

    result_wrappers!(
        new_nth_current,
        a_be_mission_int_get_nth_mission_on_current_track
    );

    #[test]
    fn be_mission_int_get_nth_mission_on_current_track_boundary() {
        const ENTRY: u32 = 0x0015_4588;
        fakes::boundary(new_nth_current, 24, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            let track = match seed % 4 {
                0 => 0u32,
                1 => 1,
                2 => 0xffff_fff0,
                _ => r.next_u32(),
            };
            put32(c, RACE_LOCATION_IDX, track);
            c.g[A0][0] = high_bits(&mut r, seed) | (FIX + 0x3000) as u64;
            c.g[A1][0] = high_bits(&mut r, seed.wrapping_add(1)) | (seed as u64 % 7);
        });
    }

    // --- 4. BEMissionInt_GetNthMissionOnTrack. -------------------------------------------------
    // Branches reached: group match/mismatch; n-th count match and mismatch; high-bit/noncanonical
    // n or track (whole 64-bit compare); track not present; n past the track's count; end of table.
    // Not reached: event back-edge delivery.

    result_wrappers!(new_nth_track, a_be_mission_int_get_nth_mission_on_track);

    #[test]
    fn be_mission_int_get_nth_mission_on_track_boundary() {
        const ENTRY: u32 = 0x0015_45b0;
        fakes::boundary_mapped(
            new_nth_track,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                for i in 0..88u32 {
                    let rec = MISSION_TABLE.wrapping_add(i.wrapping_mul(MISSION_STRIDE));
                    put32(c, rec, 0x1000 + i);
                    put32(c, rec.wrapping_add(MISSION_GROUP), i % 3);
                    put32(c, rec.wrapping_add(MISSION_VALUE), r.next_u32());
                }
                let track_low = match seed % 6 {
                    0 => 7,
                    1 => 0,
                    2 => 1,
                    3 => 2,
                    4 => 1,
                    _ => 2,
                };
                let n_low = match seed % 8 {
                    0 => 0,
                    1 => 1,
                    2 => 2,
                    3 => 37,
                    4 => 29,
                    5 => 30,
                    6 => 40,
                    _ => seed % 15,
                };
                let track_full = if seed % 9 == 0 {
                    high_bits(&mut r, seed) | track_low as u64
                } else {
                    sx(track_low)
                };
                let n_full = if seed % 13 == 0 {
                    high_bits(&mut r, seed.wrapping_add(1)) | n_low as u64
                } else {
                    sx(n_low)
                };
                c.g[A0][0] = high_bits(&mut r, seed.wrapping_add(2)) | 0x1234_0000;
                c.g[A1][0] = n_full;
                c.g[A2][0] = track_full;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- 5. BEMissionInt_GetSessionType. -------------------------------------------------------
    // Branches reached: id match (returns values with sign extension, including high-bit words);
    // no match (scan to end returns 0); noncanonical id high word no match. Not reached: event
    // back-edge delivery.

    result_wrappers!(new_session_type, a_be_mission_int_get_session_type);

    #[test]
    fn be_mission_int_get_session_type_boundary() {
        const ENTRY: u32 = 0x0015_45f8;
        fakes::boundary_mapped(
            new_session_type,
            40,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                for i in 0..22u32 {
                    let rec = SESSION_TABLE.wrapping_add(i.wrapping_mul(SESSION_STRIDE));
                    for k in 0..SESSION_STRIDE / 4 {
                        put32(c, rec.wrapping_add(4 * k), r.next_u32());
                    }
                    put32(c, rec.wrapping_add(SESSION_ID), 0x2000 + i);
                    let val = match (i + seed) % 4 {
                        0 => 0x8000_0000u32,
                        1 => 0xffff_ffff,
                        _ => r.next_u32(),
                    };
                    put32(c, rec.wrapping_add(SESSION_VALUE), val);
                }
                let idx = seed % 23;
                let id_low = if idx < 22 { 0x2000 + idx } else { 0x9999 };
                let id_full = if seed % 7 == 0 {
                    high_bits(&mut r, seed) | id_low as u64
                } else {
                    sx(id_low)
                };
                c.g[A0][0] = high_bits(&mut r, seed.wrapping_add(1)) | 0x1111_0000;
                c.g[A1][0] = id_full;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- 6. BEMissionInt_SessionTypeAtLeast. ---------------------------------------------------
    // Branches reached: id match/ mismatch; matched value >= threshold returns 1; matched value
    // < threshold continues scanning and returns 0; signed 64-bit threshold including -1,
    // i64::MIN, positive huge and noncanonical high words; no match; noncanonical id high word.
    // Not reached: event back-edge delivery.

    result_wrappers!(new_at_least, a_be_mission_int_session_type_at_least);

    #[test]
    fn be_mission_int_session_type_at_least_boundary() {
        const ENTRY: u32 = 0x0015_4630;
        fakes::boundary_mapped(
            new_at_least,
            80,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                for i in 0..22u32 {
                    let rec = SESSION_TABLE.wrapping_add(i.wrapping_mul(SESSION_STRIDE));
                    for k in 0..SESSION_STRIDE / 4 {
                        put32(c, rec.wrapping_add(4 * k), r.next_u32());
                    }
                    put32(c, rec.wrapping_add(SESSION_ID), 0x3000 + i);
                    let val = match (i + seed) % 5 {
                        0 => 0u32,
                        1 => 0xffff_ffff,
                        2 => r.next_u32() & 0x7fff,
                        3 => r.next_u32() | 0x8000_0000,
                        _ => r.next_u32(),
                    };
                    put32(c, rec.wrapping_add(SESSION_VALUE), val);
                }
                let idx = seed % 25;
                let id_low = if idx < 22 { 0x3000 + idx } else { 0x9999 };
                let id_full = if seed % 9 == 0 {
                    high_bits(&mut r, seed) | id_low as u64
                } else {
                    sx(id_low)
                };
                let value_full: u64 = match seed % 7 {
                    0 => 0,
                    1 => 0xffff_ffff_ffff_ffff,
                    2 => 0x8000_0000_0000_0000,
                    3 => 0x7fff_ffff_ffff_ffff,
                    4 => high_bits(&mut r, seed) | 0x8000_0000u64,
                    _ => sx((r.next_u32() % 100) as u32),
                };
                c.g[A1][0] = value_full;
                c.g[A2][0] = id_full;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- 7. BEMissionInt_GetSessionInfo. -------------------------------------------------------
    // Branches reached: id match copy, no-match fallback copy, noncanonical id no match; unaligned
    // destination (all 4..8 alignments), destination aliasing the source record (+4) for both
    // copy orders; whole 64-bit out pointer returned unchanged. Not reached: event back-edge.

    result_wrappers!(new_session_info, a_be_mission_int_get_session_info);

    #[test]
    fn be_mission_int_get_session_info_boundary() {
        const ENTRY: u32 = 0x0015_4678;
        fakes::boundary_mapped(
            new_session_info,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                for i in 0..22u32 {
                    let rec = SESSION_TABLE.wrapping_add(i.wrapping_mul(SESSION_STRIDE));
                    for k in 0..SESSION_STRIDE / 4 {
                        put32(c, rec.wrapping_add(4 * k), r.next_u32());
                    }
                    put32(c, rec.wrapping_add(SESSION_ID), 0x2000 + i);
                }
                let idx = seed % 24;
                let id_low = if idx < 22 { 0x2000 + idx } else { 0x9999 };
                let matched = idx < 22 && seed % 8 != 0;
                let id_full = if seed % 8 == 0 {
                    0xdead_beef_0000_0000u64 | id_low as u64
                } else {
                    sx(id_low)
                };
                let out_low = if seed % 13 == 0 {
                    if matched {
                        SESSION_TABLE
                            .wrapping_add(idx.wrapping_mul(SESSION_STRIDE))
                            .wrapping_add(4)
                    } else {
                        SESSION_TABLE.wrapping_add(4)
                    }
                } else {
                    FIX + 0x3000 + (seed % 8)
                };
                c.g[A0][0] = high_bits(&mut r, seed.wrapping_add(1)) | out_low as u64;
                c.g[A2][0] = id_full;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- 8. BEMissionInt_GetSessionName. -------------------------------------------------------
    // Branches reached: id match (returns record+4 pointer), no match (0), noncanonical id high
    // word. Not reached: event back-edge delivery.

    result_wrappers!(new_session_name, a_be_mission_int_get_session_name);

    #[test]
    fn be_mission_int_get_session_name_boundary() {
        const ENTRY: u32 = 0x0015_4760;
        fakes::boundary_mapped(
            new_session_name,
            40,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                for i in 0..22u32 {
                    let rec = SESSION_TABLE.wrapping_add(i.wrapping_mul(SESSION_STRIDE));
                    for k in 0..SESSION_STRIDE / 4 {
                        put32(c, rec.wrapping_add(4 * k), r.next_u32());
                    }
                    put32(c, rec.wrapping_add(SESSION_ID), 0x2000 + i);
                }
                let idx = seed % 23;
                let id_low = if idx < 22 { 0x2000 + idx } else { 0x9999 };
                let id_full = if seed % 7 == 0 {
                    high_bits(&mut r, seed) | id_low as u64
                } else {
                    sx(id_low)
                };
                c.g[A0][0] = high_bits(&mut r, seed.wrapping_add(1)) | 0x2222_0000;
                c.g[A1][0] = id_full;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- 9. BEMissionInt_GetMissionField22. ----------------------------------------------------
    // Branches reached: id match (signed halfword returned, including negative and 0xffff),
    // no match (0), noncanonical id high word. Not reached: event back-edge delivery.

    result_wrappers!(new_field22, a_mission_get_field22);

    #[test]
    fn mission_get_field22_boundary() {
        const ENTRY: u32 = 0x0015_47a0;
        fakes::boundary_mapped(
            new_field22,
            40,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                for i in 0..88u32 {
                    let rec = MISSION_TABLE.wrapping_add(i.wrapping_mul(MISSION_STRIDE));
                    for k in 0..9u32 {
                        put32(c, rec.wrapping_add(4 * k), r.next_u32());
                    }
                    put32(c, rec.wrapping_add(MISSION_ID), 0x1000 + i);
                    let f = match (i + seed) % 5 {
                        0 => 0x8000u32,
                        1 => 0xffff,
                        2 => 0,
                        _ => r.next_u32(),
                    };
                    put16(c, rec.wrapping_add(MISSION_FIELD22), f as u16);
                }
                let idx = seed % 89;
                let id_low = if idx < 88 { 0x1000 + idx } else { 0x9999 };
                let id_full = if seed % 7 == 0 {
                    0xdead_beef_0000_0000u64 | id_low as u64
                } else {
                    sx(id_low)
                };
                c.g[A1][0] = id_full;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- 10. BEMissionInt_LoadState. -----------------------------------------------------------
    // Branches reached: BE_GetRiderCharacter(0) whole result (positive/negative/wrapped character
    // offsets); three virtual slot-2 reads, each with a fresh v-table read and positive/negative
    // signed delta; record block A/base, block B/+0x114 and state/+8,4 arguments. Not reached:
    // unwind from a vtable slot (the fake returns to ra).

    result_wrappers!(new_load_state, a_bemission_int_load_state);

    #[test]
    fn bemission_int_load_state_boundary() {
        const ENTRY: u32 = 0x0015_4898;
        fakes::boundary(new_load_state, 48, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            let char_low = match seed % 8 {
                0 => 0u32,
                1 => 1,
                2 => 2,
                3 => 3,
                4 => 0xff,
                _ => (seed % 12) as u32,
            };
            let char_full = match seed % 3 {
                0 => 0xdead_beef_0000_0000u64 | char_low as u64,
                1 => 0xffff_ffff_0000_0000u64 | char_low as u64,
                _ => sx(char_low),
            };
            put64(c, CFG + CFG_RET_CHAR, char_full);
            let stream = FIX + 0x2000;
            let vt = FIX + 0x3000;
            let selfp = FIX + 0x1000;
            fill(c, &mut r, selfp, 0x30 / 4);
            fill(c, &mut r, stream, 0x20 / 4);
            fill(c, &mut r, vt, 0x40 / 4);
            put32(c, stream, vt);
            let delta = match seed % 5 {
                0 => 0u32,
                1 => 4,
                2 => (-4i32) as u32,
                3 => 0x7ffc,
                _ => (r.next_u32() as i16 as i32 & !3) as u32,
            };
            put16(c, vt + 0x10, delta as u16);
            put32(c, vt + 0x14, fakes::FAKE);
            c.g[A0][0] = high_bits(&mut r, seed) | selfp as u64;
            c.g[A1][0] = high_bits(&mut r, seed.wrapping_add(1)) | stream as u64;
        });
    }

    // --- 11. BEMissionInt_DestroyInstance. -----------------------------------------------------
    // Branches reached: singleton word zero, normal pointer, and sign-bit pointer (whole 64-bit
    // sign-extended a0 forwarded to __builtin_delete); callee v0 left live; global word cleared.
    // Not reached: unwind from the delete call.

    result_wrappers!(new_destroy, a_be_mission_int_destroy_instance);

    #[test]
    fn be_mission_int_destroy_instance_boundary() {
        const ENTRY: u32 = 0x0015_bcd0;
        fakes::boundary(new_destroy, 24, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            let ptr = match seed % 4 {
                0 => 0u32,
                1 => FIX + 0x1800,
                2 => 0x8000_0000 | (FIX + 0x1800),
                _ => r.next_u32() | 0x8000_0000,
            };
            put32(c, MISSION_INSTANCE_PTR, ptr);
            put64(
                c,
                CFG + CFG_RET_DELETE,
                0xdead_0000_0000_0000u64 ^ ((seed as u64) << 8) ^ 0x55aa,
            );
            c.g[A0][0] = high_bits(&mut r, seed) | (FIX + 0x1800) as u64;
        });
    }

    // --- 12. BEMissionInt_SaveState. -----------------------------------------------------------
    // Branches reached: BE_GetRiderCharacter(0) whole result (positive/negative/wrapped character
    // offsets); three virtual slot-1 writes, each with a fresh v-table read and positive/negative
    // signed delta; block A/base, block B/+0x114 and state/+8,4 arguments. Not reached: unwind from
    // a vtable slot.

    result_wrappers!(new_save_state, a_be_mission_int_save_state);

    #[test]
    fn be_mission_int_save_state_boundary() {
        const ENTRY: u32 = 0x0015_47e8;
        fakes::boundary(new_save_state, 48, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            let char_low = match seed % 8 {
                0 => 0u32,
                1 => 1,
                2 => 2,
                3 => 3,
                4 => 0xff,
                _ => (seed % 12) as u32,
            };
            let char_full = match seed % 3 {
                0 => 0xdead_beef_0000_0000u64 | char_low as u64,
                1 => 0xffff_ffff_0000_0000u64 | char_low as u64,
                _ => sx(char_low),
            };
            put64(c, CFG + CFG_RET_CHAR, char_full);
            let stream = FIX + 0x2000;
            let vt = FIX + 0x3000;
            let selfp = FIX + 0x1000;
            fill(c, &mut r, selfp, 0x30 / 4);
            fill(c, &mut r, stream, 0x20 / 4);
            fill(c, &mut r, vt, 0x40 / 4);
            put32(c, stream, vt);
            let delta = match seed % 5 {
                0 => 0u32,
                1 => 4,
                2 => (-4i32) as u32,
                3 => 0x7ffc,
                _ => (r.next_u32() as i16 as i32 & !3) as u32,
            };
            put16(c, vt + 0x8, delta as u16);
            put32(c, vt + 0xc, fakes::FAKE);
            c.g[A0][0] = high_bits(&mut r, seed) | selfp as u64;
            c.g[A1][0] = high_bits(&mut r, seed.wrapping_add(1)) | stream as u64;
        });
    }

    // --- 13. BEMissionInt_CountCollectedBitsOnPeak. --------------------------------------------
    // Branches reached: running game forwards whole profile to BE_FindRiderByProfile and whole
    // self/rider/owner to CountCollectedOnPeak (whole 64-bit result); fallback owner match and
    // mismatch (whole 64-bit owner compare), bit set and clear, 22 peaks, 64-bit popcount. Not
    // reached: event back-edge delivery, the outer one-iteration loop's unreachable back edge.

    result_wrappers!(
        new_bits_on_peak,
        a_be_mission_int_count_collected_bits_on_peak
    );

    #[test]
    fn be_mission_int_count_collected_bits_on_peak_boundary() {
        const ENTRY: u32 = 0x0015_3708;
        fakes::boundary(new_bits_on_peak, 48, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            let world = FIX + 0x2000;
            put32(c, GAME_WORLD_PTR, world);
            let forward = seed % 3 == 0;
            put32(
                c,
                world.wrapping_add(WORLD_RUNNING),
                if forward { 1 } else { 0 },
            );
            let self_full = high_bits(&mut r, seed) | (FIX + 0x3000) as u64;
            let profile = (seed % 3) as u32;
            let profile_full = high_bits(&mut r, seed.wrapping_add(1)) | profile as u64;
            let character = (seed / 3) % 4;
            let owner_low = 1 + ((seed / 2) % 3);
            let owner_full = if seed % 7 == 0 {
                high_bits(&mut r, seed.wrapping_add(2)) | owner_low as u64
            } else {
                sx(owner_low)
            };
            put64(
                c,
                CFG + CFG_RET_RIDER,
                0xface_0000_0000_0000u64 ^ ((seed as u64) << 40) ^ 0x1234_5678,
            );
            if !forward {
                for j in 0..22u32 {
                    let own = if (j + seed) % 3 == 0 {
                        owner_low
                    } else {
                        owner_low + 10
                    };
                    put32(
                        c,
                        PEAK_OWNER_TABLE.wrapping_add(j.wrapping_mul(PEAK_STRIDE)),
                        own,
                    );
                }
                for slot in 0..22u32 {
                    let mask = MASK_BASE
                        .wrapping_add(profile.wrapping_mul(PROFILE_STRIDE))
                        .wrapping_add(character.wrapping_mul(CHARACTER_STRIDE))
                        .wrapping_add(slot.wrapping_mul(COLLECTIBLE_STRIDE));
                    put32(c, mask, r.next_u32());
                    put32(c, mask.wrapping_add(4), r.next_u32());
                }
            }
            c.g[A0][0] = self_full;
            c.g[A1][0] = profile_full;
            c.g[A2][0] = high_bits(&mut r, seed.wrapping_add(3)) | character as u64;
            c.g[A3][0] = owner_full;
        });
    }

    // --- 14. BEMissionInt_GetPeakCollectedCount. -----------------------------------------------
    // Branches reached: two getter calls (whole rider forwarded to each, noncanonical results used
    // by low word), signed byte sums with negative and positive values, 17 iterations, all index
    // alignments. Not reached: event back-edge delivery.

    result_wrappers!(
        new_peak_collected,
        a_be_mission_int_get_peak_collected_count
    );

    #[test]
    fn be_mission_int_get_peak_collected_count_boundary() {
        const ENTRY: u32 = 0x0015_33f8;
        fakes::boundary(new_peak_collected, 40, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            let profile = (seed % 3) as u32;
            let character = ((seed / 3) % 4) as u32;
            let profile_full = match seed % 3 {
                0 => 0xdead_beef_0000_0000u64 | profile as u64,
                1 => 0xffff_ffff_0000_0000u64 | profile as u64,
                _ => sx(profile),
            };
            let char_full = match (seed / 3) % 3 {
                0 => 0xdead_beef_0000_0000u64 | character as u64,
                1 => 0xffff_ffff_0000_0000u64 | character as u64,
                _ => sx(character),
            };
            put64(c, CFG + CFG_RET_PROFILE, profile_full);
            put64(c, CFG + CFG_RET_CHAR, char_full);
            let idx = (seed / 5) % 6;
            let base = PROFILE_LIB
                .wrapping_add(profile.wrapping_mul(PROFILE_STRIDE))
                .wrapping_add(character.wrapping_mul(CHARACTER_STRIDE))
                .wrapping_add(idx.wrapping_mul(COLLECTIBLE_STRIDE));
            for n in 0..17u32 {
                let rec = base.wrapping_add(n.wrapping_mul(COLLECTIBLE_STRIDE));
                for k in 0..3u32 {
                    put32(c, rec.wrapping_add(4 * k), r.next_u32());
                }
                let byte = match (n + seed) % 6 {
                    0 => 0x80u32,
                    1 => 0xff,
                    2 => 0x7f,
                    _ => r.next_u32() & 0xff,
                };
                c.bus.write8(rec.wrapping_add(TOTALS_OFFSET), byte as u8);
            }
            c.g[A0][0] = high_bits(&mut r, seed) | (FIX + 0x1000) as u64;
            c.g[A1][0] = high_bits(&mut r, seed.wrapping_add(1)) | (seed as u64 % 8);
            c.g[A2][0] = high_bits(&mut r, seed.wrapping_add(2)) | idx as u64;
        });
    }

    // --- 15. BEMissionInt_SetCollected. --------------------------------------------------------
    // Branches reached: two getter calls (whole rider forwarded, noncanonical results used by low
    // word), bit nonnegative/negative whole-64-bit branch, bit word 0/1 and bit 0/31/63, bit
    // already set/clear, 64-bit popcount, total byte store, live v0 pointer, three reads of
    // D_005305F0 at their original points. Not reached: event back-edge delivery.

    result_wrappers!(new_set_collected, a_be_mission_int_set_collected);

    #[test]
    fn be_mission_int_set_collected_boundary() {
        const ENTRY: u32 = 0x0015_3b00;
        fakes::boundary(new_set_collected, 48, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            let profile = (seed % 3) as u32;
            let character = ((seed / 3) % 4) as u32;
            let profile_full = match seed % 3 {
                0 => 0xdead_beef_0000_0000u64 | profile as u64,
                1 => 0xffff_ffff_0000_0000u64 | profile as u64,
                _ => sx(profile),
            };
            let char_full = match (seed / 3) % 3 {
                0 => 0xdead_beef_0000_0000u64 | character as u64,
                1 => 0xffff_ffff_0000_0000u64 | character as u64,
                _ => sx(character),
            };
            put64(c, CFG + CFG_RET_PROFILE, profile_full);
            put64(c, CFG + CFG_RET_CHAR, char_full);
            let loc = (seed / 5) % 4;
            put32(c, RACE_LOCATION_IDX, loc);
            let idx = (seed / 11) % 16;
            let bit_full: u64 = match seed % 10 {
                0 => 0,
                1 => 31,
                2 => 32,
                3 => 63,
                4 => 0x0000_0001_0000_0005,
                5 => 0xffff_ffff_0000_0005,
                _ => ((seed.wrapping_mul(7) + 3) % 64) as u64,
            };
            let base_off = profile
                .wrapping_mul(PROFILE_STRIDE)
                .wrapping_add(character.wrapping_mul(CHARACTER_STRIDE));
            for t in 0..22u32 {
                let rec = PROFILE_LIB
                    .wrapping_add(TOTALS_OFFSET)
                    .wrapping_add(base_off)
                    .wrapping_add(t.wrapping_mul(COLLECTIBLE_STRIDE));
                put32(c, rec, r.next_u32());
                let w0 = match (t + seed) % 5 {
                    0 => 0,
                    1 => 0xffff_ffff,
                    2 => 0x8000_0000,
                    _ => r.next_u32(),
                };
                put32(c, rec.wrapping_add(4), w0);
                put32(c, rec.wrapping_add(8), r.next_u32());
            }
            c.g[A0][0] = high_bits(&mut r, seed) | (FIX + 0x2000) as u64;
            c.g[A1][0] = high_bits(&mut r, seed.wrapping_add(1)) | (seed as u64 % 8);
            c.g[A2][0] = bit_full;
            c.g[A3][0] = high_bits(&mut r, seed.wrapping_add(2)) | idx as u64;
        });
    }

    // --- 16. BEMissionInt_GetMissionValue. -----------------------------------------------------
    // Branches reached: FindMission returns a valid index, 0, 87, -1 (wrapped record address) and
    // noncanonical high words (low word used); whole self/id forwarded and journalled; lw result
    // sign-extended. Not reached: unwind from FindMission.

    result_wrappers!(new_mission_value, a_be_mission_int_get_mission_value);

    #[test]
    fn be_mission_int_get_mission_value_boundary() {
        const ENTRY: u32 = 0x0015_3f68;
        fakes::boundary(new_mission_value, 40, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            fill(c, &mut r, MISSION_TABLE.wrapping_sub(0x100), 0x100 / 4);
            for i in 0..88u32 {
                let rec = MISSION_TABLE.wrapping_add(i.wrapping_mul(MISSION_STRIDE));
                put32(c, rec, 0x1000 + i);
                let val = match (i + seed) % 6 {
                    0 => 0u32,
                    1 => 0x8000_0000,
                    2 => 0xffff_ffff,
                    _ => r.next_u32(),
                };
                put32(c, rec.wrapping_add(MISSION_VALUE), val);
                put32(c, rec.wrapping_add(MISSION_GROUP), r.next_u32());
            }
            let idx_low = match seed % 5 {
                0 => 0xffff_ffffu32,
                1 => 0,
                2 => 87,
                _ => (seed % 88) as u32,
            };
            let ret_full = match seed % 3 {
                0 => 0xdead_beef_0000_0000u64 | idx_low as u64,
                1 => 0xffff_ffff_0000_0000u64 | idx_low as u64,
                _ => sx(idx_low),
            };
            put64(c, CFG + CFG_RET_MISSION, ret_full);
            c.g[A0][0] = high_bits(&mut r, seed) | (FIX + 0x1000) as u64;
            c.g[A1][0] = high_bits(&mut r, seed.wrapping_add(1)) | (0x1000 + (seed % 88)) as u64;
        });
    }

    // --- 17. BEMissionInt_EmptyStub_47d8. ------------------------------------------------------
    // Leaf (no calls; boundary_mapped with the kernel map and no skipped ranges): returns to ra
    // without touching RAM or the incoming v0.

    result_wrappers!(new_stub_47d8, a_be_mission_int_empty_stub_47d8);

    #[test]
    fn be_mission_int_empty_stub_47d8_boundary() {
        const ENTRY: u32 = 0x0015_47d8;
        fakes::boundary_mapped(
            new_stub_47d8,
            8,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
                c.g[V0][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- 18. BEMissionInt_EmptyStub_47e0. ------------------------------------------------------
    // Leaf (no calls; boundary_mapped with the kernel map and no skipped ranges): returns to ra
    // without touching RAM or the incoming v0.

    result_wrappers!(new_stub_47e0, a_be_mission_int_empty_stub_47e0);

    #[test]
    fn be_mission_int_empty_stub_47e0_boundary() {
        const ENTRY: u32 = 0x0015_47e0;
        fakes::boundary_mapped(
            new_stub_47e0,
            8,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
                c.g[V0][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- 19. BEMissionInt_SetCollectedMask. ----------------------------------------------------
    // Branches reached: two getter calls (whole rider forwarded, noncanonical results used by low
    // word), unaligned 8-byte source copy (aligned and all unaligned alignments), source aliasing
    // the destination record (read-before-write order), bit set and clear, 64-bit popcount, total
    // byte store, live v0 pointer, D_005305F0 read before the copy and again after the count loop.
    // Not reached: event back-edge delivery.

    result_wrappers!(new_set_mask, a_be_mission_int_set_collected_mask);

    #[test]
    fn be_mission_int_set_collected_mask_boundary() {
        const ENTRY: u32 = 0x0015_39a8;
        fakes::boundary(new_set_mask, 48, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            let profile = (seed % 3) as u32;
            let character = ((seed / 3) % 4) as u32;
            let profile_full = match seed % 3 {
                0 => 0xdead_beef_0000_0000u64 | profile as u64,
                1 => 0xffff_ffff_0000_0000u64 | profile as u64,
                _ => sx(profile),
            };
            let char_full = match (seed / 3) % 3 {
                0 => 0xdead_beef_0000_0000u64 | character as u64,
                1 => 0xffff_ffff_0000_0000u64 | character as u64,
                _ => sx(character),
            };
            put64(c, CFG + CFG_RET_PROFILE, profile_full);
            put64(c, CFG + CFG_RET_CHAR, char_full);
            let loc = (seed / 5) % 4;
            put32(c, RACE_LOCATION_IDX, loc);
            let idx = (seed / 11) % 8;
            let base_off = profile
                .wrapping_mul(PROFILE_STRIDE)
                .wrapping_add(character.wrapping_mul(CHARACTER_STRIDE));
            for t in 0..22u32 {
                let rec = PROFILE_LIB
                    .wrapping_add(TOTALS_OFFSET)
                    .wrapping_add(base_off)
                    .wrapping_add(t.wrapping_mul(COLLECTIBLE_STRIDE));
                put32(c, rec, r.next_u32());
                put32(c, rec.wrapping_add(4), r.next_u32());
                put32(c, rec.wrapping_add(8), r.next_u32());
            }
            fill(c, &mut r, FIX + 0x4000, 0x20 / 4);
            let slot = idx.wrapping_add(loc);
            let dst = MASK_BASE
                .wrapping_add(base_off)
                .wrapping_add(slot.wrapping_mul(COLLECTIBLE_STRIDE));
            let src = if seed % 13 == 0 {
                dst.wrapping_sub(4)
            } else {
                FIX + 0x4000 + (seed % 8)
            };
            c.g[A0][0] = high_bits(&mut r, seed) | (FIX + 0x5000) as u64;
            c.g[A1][0] = high_bits(&mut r, seed.wrapping_add(1)) | (seed as u64 % 8);
            c.g[A2][0] = high_bits(&mut r, seed.wrapping_add(2)) | idx as u64;
            c.g[A3][0] = high_bits(&mut r, seed.wrapping_add(3)) | src as u64;
        });
    }
}
