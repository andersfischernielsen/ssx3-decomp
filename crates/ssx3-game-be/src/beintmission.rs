//! `beintmission` (backend), native (`docs/plans/single-loop.md`, cluster n23, list
//! `list-n23-be-beintmission-1`): the mission interface singleton, the collectible/collected
//! counters and bit tables, the mission record lookups and flag accessors, the mission text
//! getters, the completed-mission counters and the mission table scans.
//!
//! The mission table (`0x43ee10`, 88 records of `0x24` bytes), the peak table (`0x43d950`, 22
//! records of `0x64` bytes, owner at `+0x54`), the per-section collectible bytes (`0x43fa70`)
//! and the per-profile/character collect table (`0x4a6ca8`) stay in guest RAM at their real
//! layouts through the named offsets below. Calls into code that is still register-level stay
//! `call_full` calls by address with whole 64-bit argument lanes, so the call logs match the
//! generated bodies'. The 64-bit `id`, `group`, `peak`, `owner`, `bit` and `value` lanes are
//! compared/forwarded whole where the old bodies use them whole (mission ids and peak owners
//! are compared as sign-extended `lw` words against whole registers; `IsCollected`'s `bit`
//! takes the whole-register signed branch).
//!
//! Floats: none. Kernel services: none. No function here is held.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, event
//! back-edge timing (native code charges no cycles; the 60 Hz boundary fixtures never make an
//! event due), the stale argument registers the old bodies leave for callees that do not read
//! them, and the private stack copies/restores.

use crate::abi::set_ret;
use crate::call::Unwound;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

/// `EA_MemAllocNamed(size, name, 0, 0)` (`cMemMan_alloc`).
const EA_MEM_ALLOC_NAMED: u32 = 0x0031_7d70;
const BE_GET_RIDER_PROFILE: u32 = 0x0014_a0e0;
const BE_GET_RIDER_CHARACTER: u32 = 0x0014_a080;
const FIND_MISSION: u32 = 0x0015_4240;
const IS_MISSION_COMPLETE: u32 = 0x0015_3d78;
const COUNT_MISSIONS_ON_TRACK: u32 = 0x0015_42a0;

// --- Guest data, constants and field offsets. --------------------------------------------------

/// `gp - off` singleton pointer of the mission interface (`cBEMissionInterface_instance`).
const G_MISSIONINT_INSTANCE: u32 = 0x1eb8;
const MISSIONINT_ALLOC_SIZE: u32 = 0x14;
const MISSIONINT_NAME: u32 = 0x0045_a848;
const MISSIONINT_VTABLE: u32 = 0x0045_adf8;

/// `D_005305F0`: current peak/section index.
const D_CURRENT_TRACK: u32 = 0x0053_05f0;

/// `gp - 0x848`: world pointer; `+0x8c` is the mission object whose `+4` table holds the text
/// getter fields (`delta` at `+0x20`, function pointer at `+0x24`).
const G_WORLD: u32 = 0x848;
const WORLD_MISSION_OBJ: u32 = 0x8c;
const MISSION_OBJ_TABLE: u32 = 0x04;
const MISSION_OBJ_DELTA: u32 = 0x20;
const MISSION_OBJ_GETTER: u32 = 0x24;

/// `D_0043EE10`: 88 mission records of `0x24` bytes.
const MISSION_TABLE: u32 = 0x0043_ee10;
const MISSION_COUNT: u32 = 88;
const MISSION_STRIDE: u32 = 0x24;
const MISSION_ID: u32 = 0x00;
const MISSION_TEXT1: u32 = 0x04;
const MISSION_TEXT2: u32 = 0x08;
const MISSION_TEXT3: u32 = 0x0c;
const MISSION_GROUP: u32 = 0x10;
const MISSION_FIELD18: u32 = 0x18;
const MISSION_PREREQ: u32 = 0x1c;

/// `D_0043D950`: 22 peak records of `0x64` bytes, owner word at `+0x54`.
const PEAK_TABLE: u32 = 0x0043_d950;
const PEAK_COUNT: u32 = 22;
const PEAK_STRIDE: u32 = 0x64;
const PEAK_OWNER: u32 = 0x54;

/// `D_0043FA70`: per-section collectible bytes (indexed by peak record index).
const COLLECT_TABLE: u32 = 0x0043_fa70;

/// `D_004A6CA8`: collected entries indexed by `profile * 0x9b50 + character * 0xf88`; each
/// 12-byte mission entry has its signed collected byte at `+4` and its flag word at `+8`.
const AGG_RECORDS: u32 = 0x004a_6ca8;
const AGG_PROFILE_STRIDE: u32 = 0x9b50;
const AGG_CHARACTER_STRIDE: u32 = 0xf88;
const AGG_ENTRY_STRIDE: u32 = 0x0c;
const AGG_COLLECTED: u32 = 0x04;
const AGG_FLAGS: u32 = 0x08;

/// Per-rider mission flag words at `0x4a6ca8 + 0x118 + character * 0xf88 + mission * 4`.
const RIDER_FLAG_TABLE: u32 = 0x004a_6ca8u32.wrapping_add(0x118);

// --- Helpers. ----------------------------------------------------------------------------------

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    Ok(icall(c, target, &Args::whole(&regs))?.v0)
}

fn call_rider_profile(c: &mut Cpu, rider: u64) -> R<u64> {
    call_full(c, BE_GET_RIDER_PROFILE, [rider, 0, 0, 0, 0, 0, 0, 0])
}

fn call_rider_character(c: &mut Cpu, rider: u64) -> R<u64> {
    call_full(c, BE_GET_RIDER_CHARACTER, [rider, 0, 0, 0, 0, 0, 0, 0])
}

fn call_find_mission(c: &mut Cpu, this: u64, id: u64) -> R<u64> {
    call_full(c, FIND_MISSION, [this, id, 0, 0, 0, 0, 0, 0])
}

/// `D_004A6CA8 + profile * 0x9b50 + character * 0xf88`.
fn agg_base(profile: u32, character: u32) -> u32 {
    AGG_RECORDS
        .wrapping_add(profile.wrapping_mul(AGG_PROFILE_STRIDE))
        .wrapping_add(character.wrapping_mul(AGG_CHARACTER_STRIDE))
}

/// Mission record pointer `MISSION_TABLE + index * 0x24` from a whole-register index.
fn mission_record(index: u64) -> u32 {
    MISSION_TABLE.wrapping_add((index as u32).wrapping_mul(MISSION_STRIDE))
}

/// Per-character mission flag word address for a whole-register index.
fn rider_flag_addr(index: u64, character: u64) -> u32 {
    RIDER_FLAG_TABLE
        .wrapping_add((character as u32).wrapping_mul(AGG_CHARACTER_STRIDE))
        .wrapping_add((index as u32).wrapping_shl(2))
}

// --- Singleton. --------------------------------------------------------------------------------

/// `BEMissionInt* BEMissionInt_GetInstance(void)` (0x1532a0): return the singleton at
/// `gp - 0x1eb8`, allocating 0x14 bytes with `EA_MemAllocNamed(0x14, name, 0, 0)` and storing zero
/// at `+8` and the vtable at `+0xc` when it is zero. The slot is re-read from `gp` after the
/// allocation.
pub fn be_mission_int_get_instance(c: &mut Cpu) -> R<u64> {
    let slot = (c.g[GP][0] as u32).wrapping_sub(G_MISSIONINT_INSTANCE);
    if c.lw(slot) == 0 {
        let obj = call_full(
            c,
            EA_MEM_ALLOC_NAMED,
            [
                MISSIONINT_ALLOC_SIZE as u64,
                MISSIONINT_NAME as u64,
                0,
                0,
                0,
                0,
                0,
                0,
            ],
        )?;
        let at = obj as u32;
        wr32(c, at.wrapping_add(0x8), 0);
        wr32(c, at.wrapping_add(0xc), MISSIONINT_VTABLE);
        let slot = (c.g[GP][0] as u32).wrapping_sub(G_MISSIONINT_INSTANCE);
        wr32(c, slot, at);
    }
    let slot = (c.g[GP][0] as u32).wrapping_sub(G_MISSIONINT_INSTANCE);
    Ok(c.lw(slot))
}

// --- Collectible totals and collected counts. --------------------------------------------------

/// `int BEMissionInt_GetTotalCollectibles(this, int start)` (0x153350): the signed byte at
/// `D_0043FA70 + start` (the old loop bound is a constant 0, so it runs once).
pub fn be_mission_int_get_total_collectibles(c: &mut Cpu, start: u32) -> u32 {
    c.lb(COLLECT_TABLE.wrapping_add(start)) as u32
}

/// `int BEMissionInt_GetPeakCollectibleTotal(this, int peak)` (0x153390): sum the signed
/// collectible bytes whose peak record owner matches `peak` (whole 64-bit compare); the old
/// outer loop runs once.
pub fn be_mission_int_get_peak_collectible_total(c: &mut Cpu, peak: u64) -> u32 {
    let mut sum = 0u32;
    for j in 0..PEAK_COUNT {
        let owner = c.lw(PEAK_TABLE
            .wrapping_add(PEAK_OWNER)
            .wrapping_add(j.wrapping_mul(PEAK_STRIDE)));
        if owner == peak {
            sum = sum.wrapping_add(c.lb(COLLECT_TABLE.wrapping_add(j)) as u32);
        }
    }
    sum
}

/// `char BEMissionInt_GetCollectedCount(self, rider, idx)` (0x153498): the signed collected
/// byte at `D_004A6CA8 + profile * 0x9b50 + character * 0xf88 + (idx + current) * 12 + 4`.
/// The current section word is read after both rider lookups.
pub fn be_mission_int_get_collected_count(c: &mut Cpu, rider: u64, idx: u32) -> R<u32> {
    let profile = call_rider_profile(c, rider)?;
    let character = call_rider_character(c, rider)?;
    let current = c.lw(D_CURRENT_TRACK) as u32;
    let off = idx.wrapping_add(current).wrapping_mul(AGG_ENTRY_STRIDE);
    let base = agg_base(profile as u32, character as u32);
    Ok(c.lb(base.wrapping_add(off).wrapping_add(AGG_COLLECTED)) as u32)
}

/// `int BEMissionInt_GetTrackCollectedCount(rider, a, idx)` (0x153520): the signed collected
/// byte at `D_004A6CA8 + profile * 0x9b50 + character * 0xf88 + idx * 12 + 4`. The old loop
/// runs once.
pub fn be_mission_int_get_track_collected_count(c: &mut Cpu, rider: u64, idx: u32) -> R<u32> {
    let profile = call_rider_profile(c, rider)?;
    let character = call_rider_character(c, rider)?;
    let off = idx.wrapping_mul(AGG_ENTRY_STRIDE);
    let base = agg_base(profile as u32, character as u32);
    Ok(c.lb(base.wrapping_add(off).wrapping_add(AGG_COLLECTED)) as u32)
}

/// `int BEMissionInt_CountCollectedOnPeak(self, rider, peak)` (0x1535c0): sum the signed
/// collected bytes of the 22 mission entries whose peak record owner matches `peak` (whole
/// 64-bit compare); the old outer loop runs once.
pub fn be_mission_int_count_collected_on_peak(c: &mut Cpu, rider: u64, peak: u64) -> R<u32> {
    let profile = call_rider_profile(c, rider)?;
    let character = call_rider_character(c, rider)?;
    let base = agg_base(profile as u32, character as u32);
    let mut sum = 0u32;
    for j in 0..PEAK_COUNT {
        let owner = c.lw(PEAK_TABLE
            .wrapping_add(PEAK_OWNER)
            .wrapping_add(j.wrapping_mul(PEAK_STRIDE)));
        if owner == peak {
            let byte = c.lb(base
                .wrapping_add(j.wrapping_mul(AGG_ENTRY_STRIDE))
                .wrapping_add(AGG_COLLECTED));
            sum = sum.wrapping_add(byte as u32);
        }
    }
    Ok(sum)
}

/// `int BEMissionInt_CountCollectedOnPeakFor(self, profile, character, peak)` (0x153688):
/// sum the signed collected bytes of the 22 mission entries whose peak record owner matches
/// `peak`; `profile` and `character` are used directly (low 32 bits), with the old outer loop
/// running once.
pub fn be_mission_int_count_collected_on_peak_for(
    c: &mut Cpu,
    profile: u32,
    character: u32,
    peak: u64,
) -> u32 {
    let base = agg_base(profile, character);
    let mut sum = 0u32;
    for j in 0..PEAK_COUNT {
        let owner = c.lw(PEAK_TABLE
            .wrapping_add(PEAK_OWNER)
            .wrapping_add(j.wrapping_mul(PEAK_STRIDE)));
        if owner == peak {
            let byte = c.lb(base
                .wrapping_add(j.wrapping_mul(AGG_ENTRY_STRIDE))
                .wrapping_add(AGG_COLLECTED));
            sum = sum.wrapping_add(byte as u32);
        }
    }
    sum
}

/// `char* BEMissionInt_GetCollectedMask(self, rider, idx)` (0x153858): pointer to the
/// per-rider/per-section mission flag word at
/// `D_004A6CA8 + profile * 0x9b50 + character * 0xf88 + (current + idx) * 12 + 8`.
/// The current section word is read after both rider lookups.
pub fn be_mission_int_get_collected_mask(c: &mut Cpu, rider: u64, idx: u32) -> R<u32> {
    let profile = call_rider_profile(c, rider)?;
    let character = call_rider_character(c, rider)?;
    let current = c.lw(D_CURRENT_TRACK) as u32;
    let base = agg_base(profile as u32, character as u32);
    let off = current.wrapping_add(idx).wrapping_mul(AGG_ENTRY_STRIDE);
    Ok(base.wrapping_add(off).wrapping_add(AGG_FLAGS))
}

/// `bool BEMissionInt_IsCollected(self, rider, peak_or_bit, idx)` (0x1538e8): test the bit
/// `bit & 31` of the flag word at `D_004A6CA8 + 8 + profile * 0x9b50 + character * 0xf88 +
/// (current + idx) * 12 + ((bit + (bit < 0 ? 31 : 0)) >> 5) * 4`. The whole 64-bit `bit` lane
/// selects the `-1 < bit` signed branch and the shift amount; the flag word is read after the
/// rider lookups and current-section read.
pub fn be_mission_int_is_collected(c: &mut Cpu, rider: u64, bit: u64, idx: u32) -> R<u32> {
    let profile = call_rider_profile(c, rider)?;
    let character = call_rider_character(c, rider)?;
    let current = c.lw(D_CURRENT_TRACK) as u32;
    let base = agg_base(profile as u32, character as u32);
    let off = idx
        .wrapping_mul(AGG_ENTRY_STRIDE)
        .wrapping_add(current.wrapping_mul(AGG_ENTRY_STRIDE));
    let v1 = if (-1i64) < (bit as i64) {
        bit
    } else {
        sx((bit as u32).wrapping_add(0x1f))
    };
    let word_off = (((v1 as u32 as i32) >> 5) as u32).wrapping_shl(2);
    let addr = base
        .wrapping_add(AGG_FLAGS)
        .wrapping_add(off)
        .wrapping_add(word_off);
    let word = c.lw(addr);
    let mask = sx(1u32.wrapping_shl((bit as u32) & 31));
    Ok((word & mask != 0) as u32)
}

// --- Mission text getters and mission record fields. -------------------------------------------

/// Common body of the `BEMissionInt_GetMissionTextN` getters (0x153c88/0x153cd8/0x153d28):
/// look the mission up, then call the mission object table's `+0x24` getter with
/// `(missionObj + delta, record.field, record, missionObj)`.
fn mission_text(c: &mut Cpu, this: u64, id: u64, field: u32) -> R<u64> {
    let index = call_find_mission(c, this, id)?;
    let world = c.lw((c.g[GP][0] as u32).wrapping_sub(G_WORLD));
    let rec = mission_record(index);
    let mission_obj = c.lw((world as u32).wrapping_add(WORLD_MISSION_OBJ));
    let table = c.lw((mission_obj as u32).wrapping_add(MISSION_OBJ_TABLE));
    let delta = c.lh((table as u32).wrapping_add(MISSION_OBJ_DELTA));
    let target = c.lw((table as u32).wrapping_add(MISSION_OBJ_GETTER)) as u32;
    let value = c.lw(rec.wrapping_add(field));
    let a0 = sx((mission_obj as u32).wrapping_add(delta as u32));
    let a2 = sx(rec);
    call_full(c, target, [a0, value, a2, mission_obj, 0, 0, 0, 0])
}

/// `const char* BEMissionInt_GetMissionText1(self, id)` (0x153c88).
pub fn be_mission_int_get_mission_text1(c: &mut Cpu, this: u64, id: u64) -> R<u64> {
    mission_text(c, this, id, MISSION_TEXT1)
}

/// `const char* BEMissionInt_GetMissionText2(self, id)` (0x153cd8).
pub fn be_mission_int_get_mission_text2(c: &mut Cpu, this: u64, id: u64) -> R<u64> {
    mission_text(c, this, id, MISSION_TEXT2)
}

/// `const char* BEMissionInt_GetMissionText3(self, id)` (0x153d28).
pub fn be_mission_int_get_mission_text3(c: &mut Cpu, this: u64, id: u64) -> R<u64> {
    mission_text(c, this, id, MISSION_TEXT3)
}

/// Common body of the per-flag mission getters: look the mission up, get rider 0's
/// character ID, then extract bit `shift` of the mission's flag word.
fn mission_flag(c: &mut Cpu, this: u64, id: u64, shift: u32) -> R<u32> {
    let index = call_find_mission(c, this, id)?;
    let character = call_full(c, BE_GET_RIDER_CHARACTER, [0, 0, 0, 0, 0, 0, 0, 0])?;
    let addr = rider_flag_addr(index, character);
    Ok(((c.lw(addr) as u32) >> shift) & 1)
}

/// `int BEMissionInt_IsMissionComplete(self, id)` (0x153d78): bit 3.
pub fn be_mission_int_is_mission_complete(c: &mut Cpu, this: u64, id: u64) -> R<u32> {
    mission_flag(c, this, id, 3)
}

/// `int BEMissionInt_GetMissionFlag1(self, id)` (0x153dd0): bit 1.
pub fn be_mission_int_get_mission_flag1(c: &mut Cpu, this: u64, id: u64) -> R<u32> {
    mission_flag(c, this, id, 1)
}

/// `int BEMissionInt_GetMissionFlag0(self, id)` (0x153e28): bit 0.
pub fn be_mission_int_get_mission_flag0(c: &mut Cpu, this: u64, id: u64) -> R<u32> {
    mission_flag(c, this, id, 0)
}

/// `int BEMissionInt_GetMissionFlag2(self, id)` (0x153e80): bit 2.
pub fn be_mission_int_get_mission_flag2(c: &mut Cpu, this: u64, id: u64) -> R<u32> {
    mission_flag(c, this, id, 2)
}

/// `int BEMissionInt_GetMissionFlag4(self, id)` (0x153ed8): bit 4.
pub fn be_mission_int_get_mission_flag4(c: &mut Cpu, this: u64, id: u64) -> R<u32> {
    mission_flag(c, this, id, 4)
}

/// Common body of the per-flag mission setters: replace bit `shift` of the flag word with
/// `value & 1`. Returns the new word (what the old body leaves in `v0`, sign-extended).
fn set_mission_flag(c: &mut Cpu, this: u64, id: u64, value: u64, shift: u32, mask: u32) -> R<u32> {
    let index = call_find_mission(c, this, id)?;
    let character = call_full(c, BE_GET_RIDER_CHARACTER, [0, 0, 0, 0, 0, 0, 0, 0])?;
    let addr = rider_flag_addr(index, character);
    let old = c.lw(addr) as u32;
    let new = (old & mask) | (((value & 1) as u32).wrapping_shl(shift));
    wr32(c, addr, new);
    Ok(new)
}

/// `void BEMissionInt_SetMissionFlag0(self, id, value)` (0x154010): bit 0.
pub fn be_mission_int_set_mission_flag0(c: &mut Cpu, this: u64, id: u64, value: u64) -> R<u32> {
    set_mission_flag(c, this, id, value, 0, 0xffff_fffe)
}

/// `void BEMissionInt_SetMissionFlag1(self, id, value)` (0x154080): bit 1.
pub fn be_mission_int_set_mission_flag1(c: &mut Cpu, this: u64, id: u64, value: u64) -> R<u32> {
    set_mission_flag(c, this, id, value, 1, 0xffff_fffd)
}

/// `void BEMissionInt_SetMissionFlag2(self, id, value)` (0x1540f0): bit 2.
pub fn be_mission_int_set_mission_flag2(c: &mut Cpu, this: u64, id: u64, value: u64) -> R<u32> {
    set_mission_flag(c, this, id, value, 2, 0xffff_fffb)
}

/// `void BEMissionInt_SetMissionComplete(self, id, value)` (0x154160): bit 3.
pub fn be_mission_int_set_mission_complete(c: &mut Cpu, this: u64, id: u64, value: u64) -> R<u32> {
    set_mission_flag(c, this, id, value, 3, 0xffff_fff7)
}

/// `void BEMissionInt_SetMissionFlag4(self, id, value)` (0x1541d0): bit 4.
pub fn be_mission_int_set_mission_flag4(c: &mut Cpu, this: u64, id: u64, value: u64) -> R<u32> {
    set_mission_flag(c, this, id, value, 4, 0xffff_ffef)
}

/// `int BEMissionInt_GetMissionTrack(self, id)` (0x153f30): the group word at mission record
/// `+0x10`.
pub fn be_mission_int_get_mission_track(c: &mut Cpu, this: u64, id: u64) -> R<u32> {
    let index = call_find_mission(c, this, id)?;
    let rec = mission_record(index);
    Ok(c.lw(rec.wrapping_add(MISSION_GROUP)) as u32)
}

/// `int16 BEMissionInt_GetMissionField18(self, id)` (0x153fa0): the signed halfword at
/// mission record `+0x18`.
pub fn be_mission_int_get_mission_field18(c: &mut Cpu, this: u64, id: u64) -> R<u32> {
    let index = call_find_mission(c, this, id)?;
    let rec = mission_record(index);
    Ok(c.lh(rec.wrapping_add(MISSION_FIELD18)) as u32)
}

/// `uint32 BEMissionInt_GetMissionPrereq(self, id)` (0x153fd8): the word at mission record
/// `+0x1c`.
pub fn be_mission_int_get_mission_prereq(c: &mut Cpu, this: u64, id: u64) -> R<u32> {
    let index = call_find_mission(c, this, id)?;
    let rec = mission_record(index);
    Ok(c.lw(rec.wrapping_add(MISSION_PREREQ)) as u32)
}

// --- Mission table scans. ---------------------------------------------------------------------

/// `int BEMissionInt_FindMission(self, id)` (0x154240): the index of the mission record whose
/// `id` word equals the whole 64-bit `id`, or -1 after 88 records.
pub fn be_mission_int_find_mission(c: &mut Cpu, id: u64) -> u32 {
    for i in 0..MISSION_COUNT {
        let rec = MISSION_TABLE.wrapping_add(i.wrapping_mul(MISSION_STRIDE));
        if c.lw(rec) == id {
            return i;
        }
    }
    0xffff_ffff
}

/// `int BEMissionInt_CountMissionsOnCurrentTrack(self)` (0x154278): count the mission records
/// whose group equals the current section word `D_005305F0` (passed as a whole register).
pub fn be_mission_int_count_missions_on_current_track(c: &mut Cpu, this: u64) -> R<u64> {
    let track = c.lw(D_CURRENT_TRACK);
    call_full(c, COUNT_MISSIONS_ON_TRACK, [this, track, 0, 0, 0, 0, 0, 0])
}

/// `int BEMissionInt_CountMissionsOnTrack(self, group)` (0x1542a0): count the 88 mission
/// records whose `+0x10` word equals the whole 64-bit `group`.
pub fn be_mission_int_count_missions_on_track(c: &mut Cpu, group: u64) -> u32 {
    let mut n = 0u32;
    for i in 0..MISSION_COUNT {
        let rec = MISSION_TABLE.wrapping_add(i.wrapping_mul(MISSION_STRIDE));
        if c.lw(rec.wrapping_add(MISSION_GROUP)) == group {
            n = n.wrapping_add(1);
        }
    }
    n
}

/// `int BEMissionInt_CountCompletedOnTrack(self, rider)` (0x1542e0): for each mission record
/// whose `+0x10` word equals the whole 64-bit rider selector, call `BEMissionInt_IsMissionComplete`
/// with the record's id word and count the true answers.
pub fn be_mission_int_count_completed_on_track(c: &mut Cpu, this: u64, group: u64) -> R<u32> {
    let mut n = 0u32;
    for i in 0..MISSION_COUNT {
        let rec = MISSION_TABLE.wrapping_add(i.wrapping_mul(MISSION_STRIDE));
        if c.lw(rec.wrapping_add(MISSION_GROUP)) == group {
            let id = c.lw(rec.wrapping_add(MISSION_ID));
            let done = call_full(c, IS_MISSION_COMPLETE, [this, id, 0, 0, 0, 0, 0, 0])?;
            if done != 0 {
                n = n.wrapping_add(1);
            }
        }
    }
    Ok(n)
}

/// `int BEMissionInt_CountMissionsOnPeak(self, peak)` (0x154368): count every (mission, peak)
/// pair whose peak owner matches `peak` (whole 64-bit compare) and whose mission `+0x10` word
/// equals the peak index.
pub fn be_mission_int_count_missions_on_peak(c: &mut Cpu, peak: u64) -> u32 {
    let mut n = 0u32;
    for i in 0..MISSION_COUNT {
        let rec = MISSION_TABLE.wrapping_add(i.wrapping_mul(MISSION_STRIDE));
        let group = c.lw(rec.wrapping_add(MISSION_GROUP));
        for j in 0..PEAK_COUNT {
            let owner = c.lw(PEAK_TABLE
                .wrapping_add(PEAK_OWNER)
                .wrapping_add(j.wrapping_mul(PEAK_STRIDE)));
            if owner == peak && group == sx(j) {
                n = n.wrapping_add(1);
            }
        }
    }
    n
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_u32(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_be_mission_int_get_instance(c: &mut Cpu) {
    adapt(c, e_be_mission_int_get_instance)
}

fn e_be_mission_int_get_instance(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::raw(be_mission_int_get_instance(c)?))
}

fn a_be_mission_int_get_total_collectibles(c: &mut Cpu) {
    adapt(c, e_be_mission_int_get_total_collectibles)
}

fn e_be_mission_int_get_total_collectibles(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(be_mission_int_get_total_collectibles(c, a.w(1))))
}

fn a_be_mission_int_get_peak_collectible_total(c: &mut Cpu) {
    adapt(c, e_be_mission_int_get_peak_collectible_total)
}

fn e_be_mission_int_get_peak_collectible_total(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(be_mission_int_get_peak_collectible_total(
        c,
        a.d(1),
    )))
}

fn a_be_mission_int_get_collected_count(c: &mut Cpu) {
    adapt(c, e_be_mission_int_get_collected_count)
}

fn e_be_mission_int_get_collected_count(c: &mut Cpu, a: &Args) -> Done {
    let rider = a.d(1);
    let idx = a.w(2);
    Ok(Out::word(be_mission_int_get_collected_count(
        c, rider, idx,
    )?))
}

fn a_be_mission_int_get_track_collected_count(c: &mut Cpu) {
    adapt(c, e_be_mission_int_get_track_collected_count)
}

fn e_be_mission_int_get_track_collected_count(c: &mut Cpu, a: &Args) -> Done {
    let rider = a.d(1);
    let idx = a.w(2);
    Ok(Out::word(be_mission_int_get_track_collected_count(
        c, rider, idx,
    )?))
}

fn a_be_mission_int_count_collected_on_peak(c: &mut Cpu) {
    adapt(c, e_be_mission_int_count_collected_on_peak)
}

fn e_be_mission_int_count_collected_on_peak(c: &mut Cpu, a: &Args) -> Done {
    let rider = a.d(1);
    let peak = a.d(2);
    Ok(Out::word(be_mission_int_count_collected_on_peak(
        c, rider, peak,
    )?))
}

fn a_be_mission_int_count_collected_on_peak_for(c: &mut Cpu) {
    adapt(c, e_be_mission_int_count_collected_on_peak_for)
}

fn e_be_mission_int_count_collected_on_peak_for(c: &mut Cpu, a: &Args) -> Done {
    let profile = a.w(1);
    let character = a.w(2);
    let peak = a.d(3);
    Ok(Out::word(be_mission_int_count_collected_on_peak_for(
        c, profile, character, peak,
    )))
}

fn a_be_mission_int_get_collected_mask(c: &mut Cpu) {
    adapt(c, e_be_mission_int_get_collected_mask)
}

fn e_be_mission_int_get_collected_mask(c: &mut Cpu, a: &Args) -> Done {
    let rider = a.d(1);
    let idx = a.w(2);
    Ok(Out::word(be_mission_int_get_collected_mask(c, rider, idx)?))
}

fn a_be_mission_int_is_collected(c: &mut Cpu) {
    adapt(c, e_be_mission_int_is_collected)
}

fn e_be_mission_int_is_collected(c: &mut Cpu, a: &Args) -> Done {
    let rider = a.d(1);
    let bit = a.d(2);
    let idx = a.w(3);
    Ok(Out::word(be_mission_int_is_collected(c, rider, bit, idx)?))
}

fn a_be_mission_int_get_mission_text1(c: &mut Cpu) {
    adapt(c, e_be_mission_int_get_mission_text1)
}

fn e_be_mission_int_get_mission_text1(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let id = a.d(1);
    Ok(Out::raw(be_mission_int_get_mission_text1(c, this, id)?))
}

fn a_be_mission_int_get_mission_text2(c: &mut Cpu) {
    adapt(c, e_be_mission_int_get_mission_text2)
}

fn e_be_mission_int_get_mission_text2(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let id = a.d(1);
    Ok(Out::raw(be_mission_int_get_mission_text2(c, this, id)?))
}

fn a_be_mission_int_get_mission_text3(c: &mut Cpu) {
    adapt(c, e_be_mission_int_get_mission_text3)
}

fn e_be_mission_int_get_mission_text3(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let id = a.d(1);
    Ok(Out::raw(be_mission_int_get_mission_text3(c, this, id)?))
}

fn a_be_mission_int_is_mission_complete(c: &mut Cpu) {
    adapt(c, e_be_mission_int_is_mission_complete)
}

fn e_be_mission_int_is_mission_complete(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let id = a.d(1);
    Ok(Out::word(be_mission_int_is_mission_complete(c, this, id)?))
}

fn a_be_mission_int_get_mission_flag1(c: &mut Cpu) {
    adapt(c, e_be_mission_int_get_mission_flag1)
}

fn e_be_mission_int_get_mission_flag1(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let id = a.d(1);
    Ok(Out::word(be_mission_int_get_mission_flag1(c, this, id)?))
}

fn a_be_mission_int_get_mission_flag0(c: &mut Cpu) {
    adapt(c, e_be_mission_int_get_mission_flag0)
}

fn e_be_mission_int_get_mission_flag0(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let id = a.d(1);
    Ok(Out::word(be_mission_int_get_mission_flag0(c, this, id)?))
}

fn a_be_mission_int_get_mission_flag2(c: &mut Cpu) {
    adapt(c, e_be_mission_int_get_mission_flag2)
}

fn e_be_mission_int_get_mission_flag2(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let id = a.d(1);
    Ok(Out::word(be_mission_int_get_mission_flag2(c, this, id)?))
}

fn a_be_mission_int_get_mission_flag4(c: &mut Cpu) {
    adapt(c, e_be_mission_int_get_mission_flag4)
}

fn e_be_mission_int_get_mission_flag4(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let id = a.d(1);
    Ok(Out::word(be_mission_int_get_mission_flag4(c, this, id)?))
}

fn a_be_mission_int_get_mission_track(c: &mut Cpu) {
    adapt(c, e_be_mission_int_get_mission_track)
}

fn e_be_mission_int_get_mission_track(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let id = a.d(1);
    Ok(Out::word(be_mission_int_get_mission_track(c, this, id)?))
}

fn a_be_mission_int_get_mission_field18(c: &mut Cpu) {
    adapt(c, e_be_mission_int_get_mission_field18)
}

fn e_be_mission_int_get_mission_field18(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let id = a.d(1);
    Ok(Out::word(be_mission_int_get_mission_field18(c, this, id)?))
}

fn a_be_mission_int_get_mission_prereq(c: &mut Cpu) {
    adapt(c, e_be_mission_int_get_mission_prereq)
}

fn e_be_mission_int_get_mission_prereq(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let id = a.d(1);
    Ok(Out::word(be_mission_int_get_mission_prereq(c, this, id)?))
}

fn a_be_mission_int_set_mission_flag0(c: &mut Cpu) {
    adapt(c, e_be_mission_int_set_mission_flag0)
}

fn e_be_mission_int_set_mission_flag0(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let id = a.d(1);
    let value = a.d(2);
    Ok(Out::word(be_mission_int_set_mission_flag0(
        c, this, id, value,
    )?))
}

fn a_be_mission_int_set_mission_flag1(c: &mut Cpu) {
    adapt(c, e_be_mission_int_set_mission_flag1)
}

fn e_be_mission_int_set_mission_flag1(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let id = a.d(1);
    let value = a.d(2);
    Ok(Out::word(be_mission_int_set_mission_flag1(
        c, this, id, value,
    )?))
}

fn a_be_mission_int_set_mission_flag2(c: &mut Cpu) {
    adapt(c, e_be_mission_int_set_mission_flag2)
}

fn e_be_mission_int_set_mission_flag2(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let id = a.d(1);
    let value = a.d(2);
    Ok(Out::word(be_mission_int_set_mission_flag2(
        c, this, id, value,
    )?))
}

fn a_be_mission_int_set_mission_complete(c: &mut Cpu) {
    adapt(c, e_be_mission_int_set_mission_complete)
}

fn e_be_mission_int_set_mission_complete(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let id = a.d(1);
    let value = a.d(2);
    Ok(Out::word(be_mission_int_set_mission_complete(
        c, this, id, value,
    )?))
}

fn a_be_mission_int_set_mission_flag4(c: &mut Cpu) {
    adapt(c, e_be_mission_int_set_mission_flag4)
}

fn e_be_mission_int_set_mission_flag4(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let id = a.d(1);
    let value = a.d(2);
    Ok(Out::word(be_mission_int_set_mission_flag4(
        c, this, id, value,
    )?))
}

fn a_be_mission_int_find_mission(c: &mut Cpu) {
    adapt(c, e_be_mission_int_find_mission)
}

fn e_be_mission_int_find_mission(c: &mut Cpu, a: &Args) -> Done {
    let id = a.d(1);
    Ok(Out::word(be_mission_int_find_mission(c, id)))
}

fn a_be_mission_int_count_missions_on_current_track(c: &mut Cpu) {
    adapt(c, e_be_mission_int_count_missions_on_current_track)
}

fn e_be_mission_int_count_missions_on_current_track(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    Ok(Out::raw(be_mission_int_count_missions_on_current_track(
        c, this,
    )?))
}

fn a_be_mission_int_count_missions_on_track(c: &mut Cpu) {
    adapt(c, e_be_mission_int_count_missions_on_track)
}

fn e_be_mission_int_count_missions_on_track(c: &mut Cpu, a: &Args) -> Done {
    let group = a.d(1);
    Ok(Out::word(be_mission_int_count_missions_on_track(c, group)))
}

fn a_be_mission_int_count_completed_on_track(c: &mut Cpu) {
    adapt(c, e_be_mission_int_count_completed_on_track)
}

fn e_be_mission_int_count_completed_on_track(c: &mut Cpu, a: &Args) -> Done {
    let this = a.d(0);
    let group = a.d(1);
    Ok(Out::word(be_mission_int_count_completed_on_track(
        c, this, group,
    )?))
}

fn a_be_mission_int_count_missions_on_peak(c: &mut Cpu) {
    adapt(c, e_be_mission_int_count_missions_on_peak)
}

fn e_be_mission_int_count_missions_on_peak(c: &mut Cpu, a: &Args) -> Done {
    let peak = a.d(1);
    Ok(Out::word(be_mission_int_count_missions_on_peak(c, peak)))
}

/// The replacements of this unit: (address, adapter, name).
/// BEMissionInt_IsMissionComplete called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_be_mission_int_is_mission_complete(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00153d78;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_be_mission_int_is_mission_complete)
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
        let this = ssx3_ee_rt::cpu::sx(x0);
        let id = ssx3_ee_rt::cpu::sx(x1);
        let r = be_mission_int_is_mission_complete(c, this, id);
        done_u32(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// BEMissionInt_GetMissionFlag0 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_be_mission_int_get_mission_flag0(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00153e28;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_be_mission_int_get_mission_flag0)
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
        let this = ssx3_ee_rt::cpu::sx(x0);
        let id = ssx3_ee_rt::cpu::sx(x1);
        let r = be_mission_int_get_mission_flag0(c, this, id);
        done_u32(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// BEMissionInt_GetMissionFlag2 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_be_mission_int_get_mission_flag2(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00153e80;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_be_mission_int_get_mission_flag2)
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
        let this = ssx3_ee_rt::cpu::sx(x0);
        let id = ssx3_ee_rt::cpu::sx(x1);
        let r = be_mission_int_get_mission_flag2(c, this, id);
        done_u32(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// BEMissionInt_GetMissionFlag4 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_be_mission_int_get_mission_flag4(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00153ed8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_be_mission_int_get_mission_flag4)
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
        let this = ssx3_ee_rt::cpu::sx(x0);
        let id = ssx3_ee_rt::cpu::sx(x1);
        let r = be_mission_int_get_mission_flag4(c, this, id);
        done_u32(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// BEMissionInt_GetMissionField18 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_be_mission_int_get_mission_field18(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00153fa0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_be_mission_int_get_mission_field18)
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
        let this = ssx3_ee_rt::cpu::sx(x0);
        let id = ssx3_ee_rt::cpu::sx(x1);
        let r = be_mission_int_get_mission_field18(c, this, id);
        done_u32(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// BEMissionInt_GetMissionPrereq called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_be_mission_int_get_mission_prereq(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00153fd8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_be_mission_int_get_mission_prereq)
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
        let this = ssx3_ee_rt::cpu::sx(x0);
        let id = ssx3_ee_rt::cpu::sx(x1);
        let r = be_mission_int_get_mission_prereq(c, this, id);
        done_u32(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// BEMissionInt_SetMissionFlag0 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_be_mission_int_set_mission_flag0(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00154010;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_be_mission_int_set_mission_flag0)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            ssx3_ee_rt::cpu::sx(x0),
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
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let this = ssx3_ee_rt::cpu::sx(x0);
        let id = ssx3_ee_rt::cpu::sx(x1);
        let value = ssx3_ee_rt::cpu::sx(x2);
        let r = be_mission_int_set_mission_flag0(c, this, id, value);
        done_u32(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// BEMissionInt_SetMissionFlag1 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_be_mission_int_set_mission_flag1(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00154080;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_be_mission_int_set_mission_flag1)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            ssx3_ee_rt::cpu::sx(x0),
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
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let this = ssx3_ee_rt::cpu::sx(x0);
        let id = ssx3_ee_rt::cpu::sx(x1);
        let value = ssx3_ee_rt::cpu::sx(x2);
        let r = be_mission_int_set_mission_flag1(c, this, id, value);
        done_u32(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// BEMissionInt_SetMissionFlag2 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_be_mission_int_set_mission_flag2(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x001540f0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_be_mission_int_set_mission_flag2)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            ssx3_ee_rt::cpu::sx(x0),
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
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let this = ssx3_ee_rt::cpu::sx(x0);
        let id = ssx3_ee_rt::cpu::sx(x1);
        let value = ssx3_ee_rt::cpu::sx(x2);
        let r = be_mission_int_set_mission_flag2(c, this, id, value);
        done_u32(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// BEMissionInt_SetMissionComplete called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_be_mission_int_set_mission_complete(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00154160;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_be_mission_int_set_mission_complete)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            ssx3_ee_rt::cpu::sx(x0),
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
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let this = ssx3_ee_rt::cpu::sx(x0);
        let id = ssx3_ee_rt::cpu::sx(x1);
        let value = ssx3_ee_rt::cpu::sx(x2);
        let r = be_mission_int_set_mission_complete(c, this, id, value);
        done_u32(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// BEMissionInt_SetMissionFlag4 called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_be_mission_int_set_mission_flag4(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x001541d0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_be_mission_int_set_mission_flag4)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            ssx3_ee_rt::cpu::sx(x0),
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
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let this = ssx3_ee_rt::cpu::sx(x0);
        let id = ssx3_ee_rt::cpu::sx(x1);
        let value = ssx3_ee_rt::cpu::sx(x2);
        let r = be_mission_int_set_mission_flag4(c, this, id, value);
        done_u32(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// BEMissionInt_CountMissionsOnCurrentTrack called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_be_mission_int_count_missions_on_current_track(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00154278;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_be_mission_int_count_missions_on_current_track)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [ssx3_ee_rt::cpu::sx(x0), 0, 0, 0, 0, 0, 0, 0]);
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
        let this = ssx3_ee_rt::cpu::sx(x0);
        let r = be_mission_int_count_missions_on_current_track(c, this);
        done_u64(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// BEMissionInt_GetCollectedCount called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_be_mission_int_get_collected_count(
    c: &mut Cpu,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00153498;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_be_mission_int_get_collected_count)
    {
        return ssx3_game_base::call::gcall(c, AT, [0, x1, x2]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [0, ssx3_ee_rt::cpu::sx(x1), x2 as u64, 0, 0, 0, 0, 0],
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
        let idx = x2;
        let r = be_mission_int_get_collected_count(c, rider, idx);
        done_u32(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// BEMissionInt_IsCollected called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_be_mission_int_is_collected(
    c: &mut Cpu,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x001538e8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_be_mission_int_is_collected)
    {
        return ssx3_game_base::call::gcall(c, AT, [0, x1, x2, x3]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            0,
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
            x3 as u64,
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
        let bit = ssx3_ee_rt::cpu::sx(x2);
        let idx = x3;
        let r = be_mission_int_is_collected(c, rider, bit, idx);
        done_u32(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0015_32a0,
        a_be_mission_int_get_instance,
        "BEMissionInt_GetInstance",
    ),
    (
        0x0015_3350,
        a_be_mission_int_get_total_collectibles,
        "BEMissionInt_GetTotalCollectibles",
    ),
    (
        0x0015_3390,
        a_be_mission_int_get_peak_collectible_total,
        "BEMissionInt_GetPeakCollectibleTotal",
    ),
    (
        0x0015_3498,
        a_be_mission_int_get_collected_count,
        "BEMissionInt_GetCollectedCount",
    ),
    (
        0x0015_3520,
        a_be_mission_int_get_track_collected_count,
        "BEMissionInt_GetTrackCollectedCount",
    ),
    (
        0x0015_35c0,
        a_be_mission_int_count_collected_on_peak,
        "BEMissionInt_CountCollectedOnPeak",
    ),
    (
        0x0015_3688,
        a_be_mission_int_count_collected_on_peak_for,
        "BEMissionInt_CountCollectedOnPeakFor",
    ),
    (
        0x0015_3858,
        a_be_mission_int_get_collected_mask,
        "BEMissionInt_GetCollectedMask",
    ),
    (
        0x0015_38e8,
        a_be_mission_int_is_collected,
        "BEMissionInt_IsCollected",
    ),
    (
        0x0015_3c88,
        a_be_mission_int_get_mission_text1,
        "BEMissionInt_GetMissionText1",
    ),
    (
        0x0015_3cd8,
        a_be_mission_int_get_mission_text2,
        "BEMissionInt_GetMissionText2",
    ),
    (
        0x0015_3d28,
        a_be_mission_int_get_mission_text3,
        "BEMissionInt_GetMissionText3",
    ),
    (
        0x0015_3d78,
        a_be_mission_int_is_mission_complete,
        "BEMissionInt_IsMissionComplete",
    ),
    (
        0x0015_3dd0,
        a_be_mission_int_get_mission_flag1,
        "BEMissionInt_GetMissionFlag1",
    ),
    (
        0x0015_3e28,
        a_be_mission_int_get_mission_flag0,
        "BEMissionInt_GetMissionFlag0",
    ),
    (
        0x0015_3e80,
        a_be_mission_int_get_mission_flag2,
        "BEMissionInt_GetMissionFlag2",
    ),
    (
        0x0015_3ed8,
        a_be_mission_int_get_mission_flag4,
        "BEMissionInt_GetMissionFlag4",
    ),
    (
        0x0015_3f30,
        a_be_mission_int_get_mission_track,
        "BEMissionInt_GetMissionTrack",
    ),
    (
        0x0015_3fa0,
        a_be_mission_int_get_mission_field18,
        "BEMissionInt_GetMissionField18",
    ),
    (
        0x0015_3fd8,
        a_be_mission_int_get_mission_prereq,
        "BEMissionInt_GetMissionPrereq",
    ),
    (
        0x0015_4010,
        a_be_mission_int_set_mission_flag0,
        "BEMissionInt_SetMissionFlag0",
    ),
    (
        0x0015_4080,
        a_be_mission_int_set_mission_flag1,
        "BEMissionInt_SetMissionFlag1",
    ),
    (
        0x0015_40f0,
        a_be_mission_int_set_mission_flag2,
        "BEMissionInt_SetMissionFlag2",
    ),
    (
        0x0015_4160,
        a_be_mission_int_set_mission_complete,
        "BEMissionInt_SetMissionComplete",
    ),
    (
        0x0015_41d0,
        a_be_mission_int_set_mission_flag4,
        "BEMissionInt_SetMissionFlag4",
    ),
    (
        0x0015_4240,
        a_be_mission_int_find_mission,
        "BEMissionInt_FindMission",
    ),
    (
        0x0015_4278,
        a_be_mission_int_count_missions_on_current_track,
        "BEMissionInt_CountMissionsOnCurrentTrack",
    ),
    (
        0x0015_42a0,
        a_be_mission_int_count_missions_on_track,
        "BEMissionInt_CountMissionsOnTrack",
    ),
    (
        0x0015_42e0,
        a_be_mission_int_count_completed_on_track,
        "BEMissionInt_CountCompletedOnTrack",
    ),
    (
        0x0015_4368,
        a_be_mission_int_count_missions_on_peak,
        "BEMissionInt_CountMissionsOnPeak",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};

    /// This module's gate word and magic (`target/gate/native/n23/gates.tsv` row
    /// `beintmission`).
    const GATE: u32 = DATA + 0x30c0;
    const MAGIC: u32 = 0x5e23_000d;

    /// Private fixture range: DATA + 0xa00000 .. DATA + 0xa40000.
    const FIX: u32 = DATA + 0xa0_0000;
    const RESULT: u32 = FIX;
    const CFG: u32 = FIX + 0x100;
    const CFG_ALLOC: u32 = CFG;
    const CFG_PROFILE: u32 = CFG + 0x08;
    const CFG_CHAR: u32 = CFG + 0x10;
    const CFG_FIND: u32 = CFG + 0x18;
    const CFG_ANSWER: u32 = CFG + 0x20;
    const CFG_COUNT: u32 = CFG + 0x28;
    const CFG_MASK: u32 = CFG + 0x30;
    const CFG_MUTATE: u32 = CFG + 0x38;
    const CFG_CURRENT_NEW: u32 = CFG + 0x3c;
    const OBJ: u32 = FIX + 0xa000;
    const WORLD: u32 = FIX + 0xb000;
    const MISSION_OBJ: u32 = FIX + 0xb100;
    const VTABLE_OBJ: u32 = FIX + 0xb200;

    fn put16(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
    }

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    fn clear(c: &mut Cpu, at: u32, words: u32) {
        for i in 0..words {
            put32(c, at.wrapping_add(4 * i), 0);
        }
    }

    fn high_bits(r: &mut Rng, seed: u32) -> u64 {
        match seed % 4 {
            0 => 0,
            1 => 0xdead_beef_0000_0000,
            2 => 0xffff_ffff_0000_0000,
            _ => (r.next_u32() as u64) << 32,
        }
    }

    fn full64(r: &mut Rng) -> u64 {
        ((r.next_u32() as u64) << 32) | r.next_u32() as u64
    }

    fn answer(c: &mut Cpu, v: u64) {
        c.g[V0][0] = v;
        c.pc = c.g[RA][0] as u32;
    }

    // --- Gated fake callees (the real bodies run when the gate is off). -------------------------

    fn fake_memman_alloc(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let __v = c.bus.read64(CFG_ALLOC);
        answer(c, __v);
    }

    fn fake_profile(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let __v = c.bus.read64(CFG_PROFILE);
        answer(c, __v);
    }

    fn fake_character(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let v = c.bus.read64(CFG_CHAR);
        if c.bus.read32(CFG_MUTATE) != 0 {
            let new = c.bus.read32(CFG_CURRENT_NEW);
            c.bus.write32(D_CURRENT_TRACK, new);
        }
        answer(c, v);
    }

    fn fake_find_mission(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let __v = c.bus.read64(CFG_FIND);
        answer(c, __v);
    }

    fn fake_is_mission_complete(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let n = c.bus.read32(CFG_COUNT);
        c.bus.write32(CFG_COUNT, n.wrapping_add(1));
        let mask = c.bus.read32(CFG_MASK);
        answer(c, ((mask >> (n & 31)) & 1) as u64);
    }

    fn fake_count_missions_on_track(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let __v = c.bus.read64(CFG_ANSWER);
        answer(c, __v);
    }

    fn arm(c: &mut Cpu) {
        hook(0x0031_7d70, fake_memman_alloc);
        hook(0x0014_a0e0, fake_profile);
        hook(0x0014_a080, fake_character);
        hook(0x0015_4240, fake_find_mission);
        hook(0x0015_3d78, fake_is_mission_complete);
        hook(0x0015_42a0, fake_count_missions_on_track);
        c.bus.write32(GATE, MAGIC);
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        put64(c, RESULT, 0);
        clear(c, CFG, 0x20);
        arm(c);
        r
    }

    fn seed_agg(c: &mut Cpu, r: &mut Rng, base: u32, entries: u32) {
        for k in 0..entries {
            let at = base.wrapping_add(k.wrapping_mul(AGG_ENTRY_STRIDE));
            put32(c, at, r.next_u32());
            put32(c, at.wrapping_add(AGG_COLLECTED), r.next_u32());
            put32(c, at.wrapping_add(AGG_FLAGS), r.next_u32());
        }
    }

    fn seed_peak_owners(c: &mut Cpu, owners: &[u32]) {
        for j in 0..PEAK_COUNT {
            let at = PEAK_TABLE
                .wrapping_add(PEAK_OWNER)
                .wrapping_add(j.wrapping_mul(PEAK_STRIDE));
            put32(c, at, owners[(j as usize) % owners.len()]);
        }
    }

    fn seed_mission_table(c: &mut Cpu, r: &mut Rng) {
        fill(c, r, MISSION_TABLE, MISSION_COUNT * MISSION_STRIDE / 4);
    }

    macro_rules! pair_u64 {
        ($new:ident, $adm:ident) => {
            fn $new(c: &mut Cpu) {
                $adm(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
        };
    }

    // --- BEMissionInt_GetInstance (0x1532a0). --------------------------------------------------
    // Branches: existing singleton non-zero (0x80001234, OBJ) skips the allocation; zero calls
    // EA_MemAllocNamed(0x14, name, 0, 0), writes +8 = 0, +0xc = vtable, stores the object in
    // gp - 0x1eb8 and returns the slot word (including sign-extended existing pointers).

    pair_u64!(
        new_be_mission_int_get_instance,
        a_be_mission_int_get_instance
    );

    #[test]
    fn be_mission_int_get_instance_boundary() {
        fakes::boundary(new_be_mission_int_get_instance, 64, &|c, seed| {
            let _ = prepare(c, seed, 0x0015_32a0);
            let slot = GAME_GP.wrapping_sub(G_MISSIONINT_INSTANCE);
            let existing = match seed % 4 {
                0 => 0x8000_1234u32,
                1 => 0,
                2 => OBJ,
                _ => 0,
            };
            put32(c, slot, existing);
            put64(c, CFG_ALLOC, OBJ as u64);
            clear(c, OBJ, 8);
        });
    }

    // --- BEMissionInt_GetTotalCollectibles (0x153350). ----------------------------------------
    // Leaf (boundary_mapped with the kernel map). Loop runs once; start takes 0, 0x15, 0x80 and
    // random bytes with non-zero high halves; the collectible byte ranges over positive and
    // negative signed values.

    pair_u64!(
        new_be_mission_int_get_total_collectibles,
        a_be_mission_int_get_total_collectibles
    );

    #[test]
    fn be_mission_int_get_total_collectibles_boundary() {
        fakes::boundary_mapped(
            new_be_mission_int_get_total_collectibles,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0015_3350);
                fill(c, &mut r, COLLECT_TABLE, 0x100 / 4);
                let start = match seed % 4 {
                    0 => 0u32,
                    1 => 0x15,
                    2 => 0x80,
                    _ => r.next_u32() & 0xff,
                };
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = high_bits(&mut r, seed) | start as u64;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- BEMissionInt_GetPeakCollectibleTotal (0x153390). -------------------------------------
    // Leaf (boundary_mapped). Peak owners cycle through 0, 1, 2, 0x80000000; the peak argument
    // takes matching sign-extended words and a high-half non-matching value, covering owner
    // match, no match, and signed-byte summation over the 22 records.

    pair_u64!(
        new_be_mission_int_get_peak_collectible_total,
        a_be_mission_int_get_peak_collectible_total
    );

    #[test]
    fn be_mission_int_get_peak_collectible_total_boundary() {
        fakes::boundary_mapped(
            new_be_mission_int_get_peak_collectible_total,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0015_3390);
                fill(c, &mut r, PEAK_TABLE, PEAK_COUNT * PEAK_STRIDE / 4);
                fill(c, &mut r, COLLECT_TABLE, 0x40 / 4);
                seed_peak_owners(c, &[0, 1, 2, 0x8000_0000]);
                let peak = match seed % 5 {
                    0 => 0u64,
                    1 => 1,
                    2 => sx(2),
                    3 => sx(0x8000_0000),
                    _ => 0xdead_beef_0000_0001u64,
                };
                c.g[A1][0] = peak;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- BEMissionInt_GetCollectedCount (0x153498). -------------------------------------------
    // Calls BE_GetRiderProfile(rider) then BE_GetRiderCharacter(rider) with whole 64-bit rider;
    // profile/character answers have non-zero high halves (low 32 used); the current section
    // word is read after the calls and sometimes mutated by the character fake (catching a
    // hoisted read); idx takes high-half garbage. Collected byte is signed.

    pair_u64!(
        new_be_mission_int_get_collected_count,
        a_be_mission_int_get_collected_count
    );

    #[test]
    fn be_mission_int_get_collected_count_boundary() {
        fakes::boundary(new_be_mission_int_get_collected_count, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x0015_3498);
            let profile_low = seed % 2;
            let char_low = (seed / 2) % 3;
            put64(c, CFG_PROFILE, high_bits(&mut r, seed) | profile_low as u64);
            put64(c, CFG_CHAR, high_bits(&mut r, seed + 1) | char_low as u64);
            let current = ((seed / 3) % 6) as u32;
            let idx = ((seed / 4) % 7) as u32;
            let mutate = seed % 3 == 0;
            let new_cur = ((seed / 5) % 6) as u32;
            put32(c, CFG_MUTATE, mutate as u32);
            put32(c, CFG_CURRENT_NEW, new_cur);
            put32(c, D_CURRENT_TRACK, current);
            let base = agg_base(profile_low, char_low);
            seed_agg(c, &mut r, base, 24);
            let rider = full64(&mut r);
            c.g[A0][0] = full64(&mut r);
            c.g[A1][0] = rider;
            c.g[A2][0] = high_bits(&mut r, seed + 2) | idx as u64;
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- BEMissionInt_GetTrackCollectedCount (0x153520). --------------------------------------
    // Calls BE_GetRiderProfile(rider) then BE_GetRiderCharacter(rider); the old loop runs once
    // and reads the signed collected byte at idx * 12 + 4 (idx high-half garbage ignored).

    pair_u64!(
        new_be_mission_int_get_track_collected_count,
        a_be_mission_int_get_track_collected_count
    );

    #[test]
    fn be_mission_int_get_track_collected_count_boundary() {
        fakes::boundary(
            new_be_mission_int_get_track_collected_count,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0015_3520);
                let profile_low = seed % 2;
                let char_low = (seed / 2) % 3;
                put64(c, CFG_PROFILE, high_bits(&mut r, seed) | profile_low as u64);
                put64(c, CFG_CHAR, high_bits(&mut r, seed + 1) | char_low as u64);
                let idx = ((seed / 3) % 7) as u32;
                let base = agg_base(profile_low, char_low);
                seed_agg(c, &mut r, base, 16);
                let rider = full64(&mut r);
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = rider;
                c.g[A2][0] = high_bits(&mut r, seed + 2) | idx as u64;
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- BEMissionInt_CountCollectedOnPeak (0x1535c0). ----------------------------------------
    // Calls BE_GetRiderProfile and BE_GetRiderCharacter; peak owners cycle through 0, 1, 2,
    // 0x80000000 and the owner argument covers matching sign-extended words and a non-matching
    // high-half word. Sums the signed collected bytes of matching entries.

    pair_u64!(
        new_be_mission_int_count_collected_on_peak,
        a_be_mission_int_count_collected_on_peak
    );

    #[test]
    fn be_mission_int_count_collected_on_peak_boundary() {
        fakes::boundary(
            new_be_mission_int_count_collected_on_peak,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0015_35c0);
                let profile_low = seed % 2;
                let char_low = (seed / 2) % 3;
                put64(c, CFG_PROFILE, high_bits(&mut r, seed) | profile_low as u64);
                put64(c, CFG_CHAR, high_bits(&mut r, seed + 1) | char_low as u64);
                let base = agg_base(profile_low, char_low);
                seed_agg(c, &mut r, base, PEAK_COUNT + 2);
                seed_peak_owners(c, &[0, 1, 2, 0x8000_0000]);
                let owner = match seed % 5 {
                    0 => 0u64,
                    1 => 1,
                    2 => sx(2),
                    3 => sx(0x8000_0000),
                    _ => 0xdead_beef_0000_0001u64,
                };
                let rider = full64(&mut r);
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = rider;
                c.g[A2][0] = owner;
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- BEMissionInt_CountCollectedOnPeakFor (0x153688). -------------------------------------
    // Leaf (boundary_mapped). Profile and character are low-32-bit scaled with high halves set;
    // peak owners and matching/non-matching owner words as above; sums signed collected bytes.

    pair_u64!(
        new_be_mission_int_count_collected_on_peak_for,
        a_be_mission_int_count_collected_on_peak_for
    );

    #[test]
    fn be_mission_int_count_collected_on_peak_for_boundary() {
        fakes::boundary_mapped(
            new_be_mission_int_count_collected_on_peak_for,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0015_3688);
                let profile_low = seed % 2;
                let char_low = (seed / 2) % 3;
                let base = agg_base(profile_low, char_low);
                seed_agg(c, &mut r, base, PEAK_COUNT + 2);
                seed_peak_owners(c, &[0, 1, 2, 0x8000_0000]);
                let owner = match seed % 5 {
                    0 => 0u64,
                    1 => 1,
                    2 => sx(2),
                    3 => sx(0x8000_0000),
                    _ => 0xdead_beef_0000_0001u64,
                };
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = high_bits(&mut r, seed + 1) | profile_low as u64;
                c.g[A2][0] = high_bits(&mut r, seed + 2) | char_low as u64;
                c.g[A3][0] = owner;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- BEMissionInt_GetCollectedMask (0x153858). --------------------------------------------
    // Calls BE_GetRiderProfile and BE_GetRiderCharacter; returns the pointer
    // base + (current + idx) * 12 + 8 with the current section word read after the calls and
    // sometimes mutated by the character fake; idx has high-half garbage.

    pair_u64!(
        new_be_mission_int_get_collected_mask,
        a_be_mission_int_get_collected_mask
    );

    #[test]
    fn be_mission_int_get_collected_mask_boundary() {
        fakes::boundary(new_be_mission_int_get_collected_mask, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x0015_3858);
            let profile_low = seed % 2;
            let char_low = (seed / 2) % 3;
            put64(c, CFG_PROFILE, high_bits(&mut r, seed) | profile_low as u64);
            put64(c, CFG_CHAR, high_bits(&mut r, seed + 1) | char_low as u64);
            let current = ((seed / 3) % 6) as u32;
            let idx = ((seed / 4) % 7) as u32;
            let mutate = seed % 3 == 0;
            let new_cur = ((seed / 5) % 6) as u32;
            put32(c, CFG_MUTATE, mutate as u32);
            put32(c, CFG_CURRENT_NEW, new_cur);
            put32(c, D_CURRENT_TRACK, current);
            let rider = full64(&mut r);
            c.g[A0][0] = full64(&mut r);
            c.g[A1][0] = rider;
            c.g[A2][0] = high_bits(&mut r, seed + 2) | idx as u64;
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- BEMissionInt_IsCollected (0x1538e8). -------------------------------------------------
    // Calls BE_GetRiderProfile and BE_GetRiderCharacter; current read after the calls (optionally
    // mutated); bit covers 0, 1, 31, 32, 63, 64, 101, -1, -2, -33, -100 and a high-half word
    // (both sides of the `-1 < bit` signed branch and positive/negative word offsets); word data
    // covers zero and bit-set values at the computed address with sentinels at neighbours.

    pair_u64!(
        new_be_mission_int_is_collected,
        a_be_mission_int_is_collected
    );

    #[test]
    fn be_mission_int_is_collected_boundary() {
        fakes::boundary(new_be_mission_int_is_collected, 96, &|c, seed| {
            let mut r = prepare(c, seed, 0x0015_38e8);
            let profile_low = seed % 2;
            let char_low = (seed / 2) % 3;
            put64(c, CFG_PROFILE, high_bits(&mut r, seed) | profile_low as u64);
            put64(c, CFG_CHAR, high_bits(&mut r, seed + 1) | char_low as u64);
            let current = ((seed / 3) % 6) as u32;
            let idx = ((seed / 4) % 5) as u32;
            let mutate = seed % 3 == 0;
            let new_cur = ((seed / 5) % 6) as u32;
            put32(c, CFG_MUTATE, mutate as u32);
            put32(c, CFG_CURRENT_NEW, new_cur);
            put32(c, D_CURRENT_TRACK, current);
            let bit: u64 = match seed % 12 {
                0 => 0,
                1 => 1,
                2 => 31,
                3 => 32,
                4 => 63,
                5 => 64,
                6 => (-1i64) as u64,
                7 => (-2i64) as u64,
                8 => (-33i64) as u64,
                9 => (-100i64) as u64,
                10 => 0xdead_beef_0000_0005u64,
                _ => 101,
            };
            let used_current = if mutate { new_cur } else { current };
            let base = agg_base(profile_low, char_low);
            let v1 = if (-1i64) < (bit as i64) {
                bit
            } else {
                sx((bit as u32).wrapping_add(0x1f))
            };
            let word_off = (((v1 as u32 as i32) >> 5) as u32).wrapping_shl(2);
            let addr = base
                .wrapping_add(AGG_FLAGS)
                .wrapping_add(idx.wrapping_mul(AGG_ENTRY_STRIDE))
                .wrapping_add(used_current.wrapping_mul(AGG_ENTRY_STRIDE))
                .wrapping_add(word_off);
            for d in -2i32..=2 {
                let at = addr.wrapping_add((d * 4) as u32);
                put32(c, at, r.next_u32());
            }
            let word = if seed % 2 == 0 {
                0u32
            } else {
                r.next_u32() | 0x8000_0001
            };
            put32(c, addr, word);
            let rider = full64(&mut r);
            c.g[A0][0] = full64(&mut r);
            c.g[A1][0] = rider;
            c.g[A2][0] = bit;
            c.g[A3][0] = high_bits(&mut r, seed + 2) | idx as u64;
        });
    }

    // --- BEMissionInt_GetMissionText1/2/3 (0x153c88/0x153cd8/0x153d28). ----------------------
    // Calls FindMission(self, id) with whole 64-bit lanes, then the mission object table's
    // +0x24 getter with (obj + delta, record field at +4/+8/+0xc, record, obj) including a
    // negative delta and a sign-extended field word; the virtual target is a fixture FAKE
    // address answered by the boundary miss hook. FindMission answers cover records 0, 5, 42,
    // 87, -1 (wraps before the table) and a high-half index.

    macro_rules! mission_text_fixture {
        ($field:expr) => {
            &|c: &mut Cpu, seed: u32| {
                let mut r = prepare(c, seed, 0x0015_3c88);
                fill(
                    c,
                    &mut r,
                    MISSION_TABLE.wrapping_sub(MISSION_STRIDE),
                    (MISSION_COUNT * MISSION_STRIDE + MISSION_STRIDE) / 4,
                );
                let index = match seed % 6 {
                    0 => 0u64,
                    1 => 5,
                    2 => 42,
                    3 => 87,
                    4 => 0xffff_ffff_ffff_ffffu64,
                    _ => 0x1234_5678_0000_0005u64,
                };
                put64(c, CFG_FIND, index);
                let rec = mission_record(index);
                put32(c, rec.wrapping_add($field), r.next_u32());
                put32(c, GAME_GP.wrapping_sub(G_WORLD), WORLD);
                put32(c, WORLD.wrapping_add(WORLD_MISSION_OBJ), MISSION_OBJ);
                put32(c, MISSION_OBJ.wrapping_add(MISSION_OBJ_TABLE), VTABLE_OBJ);
                put16(
                    c,
                    VTABLE_OBJ.wrapping_add(MISSION_OBJ_DELTA),
                    if seed % 2 == 0 { 0x40 } else { 0xfff0 },
                );
                put32(c, VTABLE_OBJ.wrapping_add(MISSION_OBJ_GETTER), fakes::FAKE);
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            }
        };
    }

    pair_u64!(
        new_be_mission_int_get_mission_text1,
        a_be_mission_int_get_mission_text1
    );

    #[test]
    fn be_mission_int_get_mission_text1_boundary() {
        fakes::boundary(
            new_be_mission_int_get_mission_text1,
            64,
            mission_text_fixture!(MISSION_TEXT1),
        );
    }

    pair_u64!(
        new_be_mission_int_get_mission_text2,
        a_be_mission_int_get_mission_text2
    );

    #[test]
    fn be_mission_int_get_mission_text2_boundary() {
        fakes::boundary(new_be_mission_int_get_mission_text2, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x0015_3cd8);
            fill(
                c,
                &mut r,
                MISSION_TABLE.wrapping_sub(MISSION_STRIDE),
                (MISSION_COUNT * MISSION_STRIDE + MISSION_STRIDE) / 4,
            );
            let index = match seed % 6 {
                0 => 0u64,
                1 => 5,
                2 => 42,
                3 => 87,
                4 => 0xffff_ffff_ffff_ffffu64,
                _ => 0x1234_5678_0000_0005u64,
            };
            put64(c, CFG_FIND, index);
            let rec = mission_record(index);
            put32(c, rec.wrapping_add(MISSION_TEXT2), r.next_u32());
            put32(c, GAME_GP.wrapping_sub(G_WORLD), WORLD);
            put32(c, WORLD.wrapping_add(WORLD_MISSION_OBJ), MISSION_OBJ);
            put32(c, MISSION_OBJ.wrapping_add(MISSION_OBJ_TABLE), VTABLE_OBJ);
            put16(
                c,
                VTABLE_OBJ.wrapping_add(MISSION_OBJ_DELTA),
                if seed % 2 == 0 { 0x40 } else { 0xfff0 },
            );
            put32(c, VTABLE_OBJ.wrapping_add(MISSION_OBJ_GETTER), fakes::FAKE);
            c.g[A0][0] = full64(&mut r);
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    pair_u64!(
        new_be_mission_int_get_mission_text3,
        a_be_mission_int_get_mission_text3
    );

    #[test]
    fn be_mission_int_get_mission_text3_boundary() {
        fakes::boundary(new_be_mission_int_get_mission_text3, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x0015_3d28);
            fill(
                c,
                &mut r,
                MISSION_TABLE.wrapping_sub(MISSION_STRIDE),
                (MISSION_COUNT * MISSION_STRIDE + MISSION_STRIDE) / 4,
            );
            let index = match seed % 6 {
                0 => 0u64,
                1 => 5,
                2 => 42,
                3 => 87,
                4 => 0xffff_ffff_ffff_ffffu64,
                _ => 0x1234_5678_0000_0005u64,
            };
            put64(c, CFG_FIND, index);
            let rec = mission_record(index);
            put32(c, rec.wrapping_add(MISSION_TEXT3), r.next_u32());
            put32(c, GAME_GP.wrapping_sub(G_WORLD), WORLD);
            put32(c, WORLD.wrapping_add(WORLD_MISSION_OBJ), MISSION_OBJ);
            put32(c, MISSION_OBJ.wrapping_add(MISSION_OBJ_TABLE), VTABLE_OBJ);
            put16(
                c,
                VTABLE_OBJ.wrapping_add(MISSION_OBJ_DELTA),
                if seed % 2 == 0 { 0x40 } else { 0xfff0 },
            );
            put32(c, VTABLE_OBJ.wrapping_add(MISSION_OBJ_GETTER), fakes::FAKE);
            c.g[A0][0] = full64(&mut r);
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- Mission flag getters (0x153d78/0x153dd0/0x153e28/0x153e80/0x153ed8). ----------------
    // Calls FindMission(self, id), then BE_GetRiderCharacter(0); flag words are seeded with the
    // selected bit clear and set while other bits are random; the character answer has
    // non-zero high halves; FindMission answers include -1 and a high-half index.

    fn flag_get_fixture(c: &mut Cpu, seed: u32, entry: u32, shift: u32) {
        let mut r = prepare(c, seed, entry);
        let index = match seed % 6 {
            0 => 0u64,
            1 => 5,
            2 => 42,
            3 => 87,
            4 => 0xffff_ffff_ffff_ffffu64,
            _ => 0x1234_5678_0000_0005u64,
        };
        put64(c, CFG_FIND, index);
        let char_low = (seed / 2) % 3;
        put64(c, CFG_CHAR, high_bits(&mut r, seed + 1) | char_low as u64);
        let addr = rider_flag_addr(index, char_low as u64);
        for d in -1i32..=1 {
            put32(c, addr.wrapping_add((d * 4) as u32), r.next_u32());
        }
        let bit = if seed % 2 == 0 { 0u32 } else { 1u32 << shift };
        let word = (r.next_u32() & !(1u32 << shift)) | bit;
        put32(c, addr, word);
        c.g[A0][0] = full64(&mut r);
        c.g[A1][0] = full64(&mut r);
        c.g[A2][0] = full64(&mut r);
        c.g[A3][0] = full64(&mut r);
    }

    macro_rules! flag_get_boundary {
        ($test:ident, $new:ident, $adm:ident, $entry:expr, $shift:expr) => {
            pair_u64!($new, $adm);

            #[test]
            fn $test() {
                fakes::boundary($new, 64, &|c, seed| {
                    flag_get_fixture(c, seed, $entry, $shift);
                });
            }
        };
    }

    flag_get_boundary!(
        be_mission_int_is_mission_complete_boundary,
        new_be_mission_int_is_mission_complete,
        a_be_mission_int_is_mission_complete,
        0x0015_3d78,
        3
    );
    flag_get_boundary!(
        be_mission_int_get_mission_flag1_boundary,
        new_be_mission_int_get_mission_flag1,
        a_be_mission_int_get_mission_flag1,
        0x0015_3dd0,
        1
    );
    flag_get_boundary!(
        be_mission_int_get_mission_flag0_boundary,
        new_be_mission_int_get_mission_flag0,
        a_be_mission_int_get_mission_flag0,
        0x0015_3e28,
        0
    );
    flag_get_boundary!(
        be_mission_int_get_mission_flag2_boundary,
        new_be_mission_int_get_mission_flag2,
        a_be_mission_int_get_mission_flag2,
        0x0015_3e80,
        2
    );
    flag_get_boundary!(
        be_mission_int_get_mission_flag4_boundary,
        new_be_mission_int_get_mission_flag4,
        a_be_mission_int_get_mission_flag4,
        0x0015_3ed8,
        4
    );

    // --- Mission record getters (0x153f30/0x153fa0/0x153fd8). ---------------------------------
    // Calls FindMission(self, id); the mission table (plus the 0x24 bytes before it, reached by
    // the -1 index) is random-filled; fields at +0x10 (word), +0x18 (signed halfword) and +0x1c
    // (word) are returned sign-extended.

    macro_rules! mission_field_boundary {
        ($test:ident, $new:ident, $adm:ident, $entry:expr) => {
            pair_u64!($new, $adm);

            #[test]
            fn $test() {
                fakes::boundary($new, 64, &|c, seed| {
                    let mut r = prepare(c, seed, $entry);
                    fill(
                        c,
                        &mut r,
                        MISSION_TABLE.wrapping_sub(MISSION_STRIDE),
                        (MISSION_COUNT * MISSION_STRIDE + MISSION_STRIDE) / 4,
                    );
                    let index = match seed % 6 {
                        0 => 0u64,
                        1 => 5,
                        2 => 42,
                        3 => 87,
                        4 => 0xffff_ffff_ffff_ffffu64,
                        _ => 0x1234_5678_0000_0005u64,
                    };
                    put64(c, CFG_FIND, index);
                    c.g[A0][0] = full64(&mut r);
                    c.g[A1][0] = full64(&mut r);
                    c.g[A2][0] = full64(&mut r);
                    c.g[A3][0] = full64(&mut r);
                });
            }
        };
    }

    mission_field_boundary!(
        be_mission_int_get_mission_track_boundary,
        new_be_mission_int_get_mission_track,
        a_be_mission_int_get_mission_track,
        0x0015_3f30
    );
    mission_field_boundary!(
        be_mission_int_get_mission_field18_boundary,
        new_be_mission_int_get_mission_field18,
        a_be_mission_int_get_mission_field18,
        0x0015_3fa0
    );
    mission_field_boundary!(
        be_mission_int_get_mission_prereq_boundary,
        new_be_mission_int_get_mission_prereq,
        a_be_mission_int_get_mission_prereq,
        0x0015_3fd8
    );

    // --- Mission flag setters (0x154010/0x154080/0x1540f0/0x154160/0x1541d0). -----------------
    // Calls FindMission(self, id), then BE_GetRiderCharacter(0); writes (old & ~(1 << shift)) |
    // ((value & 1) << shift) to the flag word and leaves the new word sign-extended in v0.
    // Value has low bit clear/set with non-zero high halves; flag words include sign-bit and
    // neighbour sentinels.

    fn flag_set_fixture(c: &mut Cpu, seed: u32, entry: u32, _shift: u32) {
        let mut r = prepare(c, seed, entry);
        let index = match seed % 6 {
            0 => 0u64,
            1 => 5,
            2 => 42,
            3 => 87,
            4 => 0xffff_ffff_ffff_ffffu64,
            _ => 0x1234_5678_0000_0005u64,
        };
        put64(c, CFG_FIND, index);
        let char_low = (seed / 2) % 3;
        put64(c, CFG_CHAR, high_bits(&mut r, seed + 1) | char_low as u64);
        let addr = rider_flag_addr(index, char_low as u64);
        for d in -1i32..=1 {
            put32(c, addr.wrapping_add((d * 4) as u32), r.next_u32());
        }
        let old_word = match seed % 4 {
            0 => 0x8000_0000u32,
            1 => 0xffff_ffff,
            2 => 0,
            _ => r.next_u32(),
        };
        put32(c, addr, old_word);
        let value = (full64(&mut r) & !1) | ((seed % 2) as u64);
        c.g[A0][0] = full64(&mut r);
        c.g[A1][0] = full64(&mut r);
        c.g[A2][0] = value;
        c.g[A3][0] = full64(&mut r);
    }

    macro_rules! flag_set_boundary {
        ($test:ident, $new:ident, $adm:ident, $entry:expr, $shift:expr) => {
            pair_u64!($new, $adm);

            #[test]
            fn $test() {
                fakes::boundary($new, 64, &|c, seed| {
                    flag_set_fixture(c, seed, $entry, $shift);
                });
            }
        };
    }

    flag_set_boundary!(
        be_mission_int_set_mission_flag0_boundary,
        new_be_mission_int_set_mission_flag0,
        a_be_mission_int_set_mission_flag0,
        0x0015_4010,
        0
    );
    flag_set_boundary!(
        be_mission_int_set_mission_flag1_boundary,
        new_be_mission_int_set_mission_flag1,
        a_be_mission_int_set_mission_flag1,
        0x0015_4080,
        1
    );
    flag_set_boundary!(
        be_mission_int_set_mission_flag2_boundary,
        new_be_mission_int_set_mission_flag2,
        a_be_mission_int_set_mission_flag2,
        0x0015_40f0,
        2
    );
    flag_set_boundary!(
        be_mission_int_set_mission_complete_boundary,
        new_be_mission_int_set_mission_complete,
        a_be_mission_int_set_mission_complete,
        0x0015_4160,
        3
    );
    flag_set_boundary!(
        be_mission_int_set_mission_flag4_boundary,
        new_be_mission_int_set_mission_flag4,
        a_be_mission_int_set_mission_flag4,
        0x0015_41d0,
        4
    );

    // --- BEMissionInt_FindMission (0x154240). -------------------------------------------------
    // Leaf (boundary_mapped). Finds records at index 0, 42 and 87; does not find a missing id;
    // tests a sign-extended negative id word and a non-sign-extended high-half id (64-bit
    // compare, returns -1).

    pair_u64!(
        new_be_mission_int_find_mission,
        a_be_mission_int_find_mission
    );

    #[test]
    fn be_mission_int_find_mission_boundary() {
        fakes::boundary_mapped(
            new_be_mission_int_find_mission,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0015_4240);
                seed_mission_table(c, &mut r);
                let target = match seed % 5 {
                    0 => 0x1234_5678u32,
                    1 => 0x8000_0000,
                    2 => 0,
                    3 => r.next_u32() | 1,
                    _ => 0xffff_ffff,
                };
                for i in 0..MISSION_COUNT {
                    let rec = MISSION_TABLE.wrapping_add(i.wrapping_mul(MISSION_STRIDE));
                    put32(c, rec, target.wrapping_add(i.wrapping_add(1)));
                }
                let find_at = match seed % 4 {
                    0 => Some(0usize),
                    1 => Some(42),
                    2 => Some(87),
                    _ => None,
                };
                let arg = if let Some(i) = find_at {
                    let rec = MISSION_TABLE.wrapping_add((i as u32).wrapping_mul(MISSION_STRIDE));
                    put32(c, rec, target);
                    sx(target)
                } else {
                    sx(target)
                };
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = if seed % 8 == 7 {
                    0xdead_beef_0000_0001u64
                } else {
                    arg
                };
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- BEMissionInt_CountMissionsOnCurrentTrack (0x154278). --------------------------------
    // Reads D_005305F0 (sign-extended word) and forwards (self, track) as whole 64-bit lanes to
    // BEMissionInt_CountMissionsOnTrack; the fake answer is arbitrary 64-bit and returned whole.

    pair_u64!(
        new_be_mission_int_count_missions_on_current_track,
        a_be_mission_int_count_missions_on_current_track
    );

    #[test]
    fn be_mission_int_count_missions_on_current_track_boundary() {
        fakes::boundary(
            new_be_mission_int_count_missions_on_current_track,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0015_4278);
                let current = match seed % 4 {
                    0 => 0u32,
                    1 => 1,
                    2 => 5,
                    _ => 0x8000_0000,
                };
                put32(c, D_CURRENT_TRACK, current);
                put64(c, CFG_ANSWER, full64(&mut r));
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- BEMissionInt_CountMissionsOnTrack (0x1542a0). ----------------------------------------
    // Leaf (boundary_mapped). Group words cycle through 0, 1, 2, 3, 0x80000000, 0xffffffff; the
    // group argument matches some signs/values and uses a high-half non-match, covering zero,
    // single, multiple and negative-record matches over all 88 records.

    pair_u64!(
        new_be_mission_int_count_missions_on_track,
        a_be_mission_int_count_missions_on_track
    );

    #[test]
    fn be_mission_int_count_missions_on_track_boundary() {
        fakes::boundary_mapped(
            new_be_mission_int_count_missions_on_track,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0015_42a0);
                seed_mission_table(c, &mut r);
                let words = [0u32, 1, 2, 3, 0x8000_0000, 0xffff_ffff];
                for i in 0..MISSION_COUNT {
                    let rec = MISSION_TABLE.wrapping_add(i.wrapping_mul(MISSION_STRIDE));
                    put32(
                        c,
                        rec.wrapping_add(MISSION_GROUP),
                        words[((i as usize) + seed as usize) % words.len()],
                    );
                }
                let pick = words[(seed as usize * 3 + 1) % words.len()];
                let group = if seed % 7 == 6 {
                    0xdead_beef_0000_0001u64
                } else {
                    sx(pick)
                };
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = group;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- BEMissionInt_CountCompletedOnTrack (0x1542e0). ---------------------------------------
    // Scans all 88 records; eight records per seed carry the selector group, the remaining
    // records differ; one in eight seeds uses a high-half selector with no matching records.
    // Each match calls BEMissionInt_IsMissionComplete(self, id) with the record's id word
    // sign-extended; the fake answers 0/1 from a per-call bit mask, covering count increment and
    // non-increment.

    pair_u64!(
        new_be_mission_int_count_completed_on_track,
        a_be_mission_int_count_completed_on_track
    );

    #[test]
    fn be_mission_int_count_completed_on_track_boundary() {
        fakes::boundary(
            new_be_mission_int_count_completed_on_track,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0015_42e0);
                seed_mission_table(c, &mut r);
                let group_word = match seed % 5 {
                    0 => 0u32,
                    1 => 1,
                    2 => 2,
                    3 => 0x8000_0000,
                    _ => 0xffff_ffff,
                };
                let group = if seed % 8 == 7 {
                    0xdead_beef_0000_0001u64
                } else {
                    sx(group_word)
                };
                for i in 0..MISSION_COUNT {
                    let rec = MISSION_TABLE.wrapping_add(i.wrapping_mul(MISSION_STRIDE));
                    put32(
                        c,
                        rec.wrapping_add(MISSION_GROUP),
                        if (i as u32 % 11) == 0 {
                            group_word
                        } else {
                            group_word.wrapping_add((i as u32 % 7) + 1)
                        },
                    );
                    put32(c, rec.wrapping_add(MISSION_ID), r.next_u32() | 0x0000_0004);
                }
                put32(c, CFG_MASK, r.next_u32());
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = group;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- BEMissionInt_CountMissionsOnPeak (0x154368). -----------------------------------------
    // Leaf (boundary_mapped). Peak owners cycle through 0, 1, 2, 0x80000000 (so matching owners
    // repeat across several peak indices); mission groups cycle through 0..24 (matching some
    // peak indices and missing the rest); the peak argument covers matching sign-extended words
    // and a non-matching high-half word, exercising double counting and zero matches.

    pair_u64!(
        new_be_mission_int_count_missions_on_peak,
        a_be_mission_int_count_missions_on_peak
    );

    #[test]
    fn be_mission_int_count_missions_on_peak_boundary() {
        fakes::boundary_mapped(
            new_be_mission_int_count_missions_on_peak,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0015_4368);
                seed_mission_table(c, &mut r);
                fill(c, &mut r, PEAK_TABLE, PEAK_COUNT * PEAK_STRIDE / 4);
                seed_peak_owners(c, &[0, 1, 2, 0x8000_0000]);
                for i in 0..MISSION_COUNT {
                    let rec = MISSION_TABLE.wrapping_add(i.wrapping_mul(MISSION_STRIDE));
                    put32(
                        c,
                        rec.wrapping_add(MISSION_GROUP),
                        ((i as u32).wrapping_add(seed) % 25) as u32,
                    );
                }
                let peak = match seed % 5 {
                    0 => 0u64,
                    1 => 1,
                    2 => sx(2),
                    3 => sx(0x8000_0000),
                    _ => 0xdead_beef_0000_0001u64,
                };
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = peak;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }
}
