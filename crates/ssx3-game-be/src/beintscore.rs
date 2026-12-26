//! `beintscore` (backend), native (`docs/plans/single-loop.md`, cluster n23, list
//! `list-n23-be-beintscore-1`): the backend score interface (constructor/reset), the
//! high-score/top-5 table getters and updates, race-result submission and placement handling,
//! and the career highlight level.
//!
//! The `cBEScoreInterface` object at its allocation size `0x230` (`bNewHighScore` at `0x10`,
//! `mNewTrackHighScoreIndex` at `0x18`, `LastEventStats[3]` at `0x20` with stride `0xb0` and the
//! `tRiderStats` payload of `0xac` bytes), the profile/character records at `0x4a6ca8`
//! (profile stride `0x9b50`, character stride `0xf88`; best records at `+0xde4`, career
//! highlights at `+0xbb8`), the highlight threshold table at `0x440ed0` (rows of three `i16`s,
//! stride 6), the event table at `0x43d950` (stride `0x64`), the high-score slots at `0x530990`
//! (stride `0x88`), the race settings at `0x5305b0` (`event` at `+0x40`, `b48` at `+0x48`,
//! `b49` at `+0x49`), the race global at `0x535bc8` (`numHumans` at `+0x34`, `mode` at `+0x4a`)
//! and the current player name pointer at `gp - 0x1eac` (`D_004A1244`) stay in guest RAM at
//! their real addresses and layouts, reached through the named offsets below.
//!
//! Calls into code that is still register-level stay `call_full` calls by address with whole
//! 64-bit argument lanes (`a0`..`a3`, `t0`..`t3`), including the whole incoming lanes the old
//! bodies forward unchanged (`rider`, `stats`, `score`, `this` where used, and the whole high
//! registers the old bodies compare as 64-bit). Same-unit calls (`BEScoreInt_v02`,
//! `BEScoreInt_UpdateBestStats`, `BEScoreInt_CanSubmitScore`, `BEScoreInt_PlaceToMedal`) also
//! stay by address so the call logs match. Floats in `BEScoreInt_SubmitRaceResult`'s timed-score
//! scaling run on [`FpuF32`] in the old FPU operation order (`cvt.s.w` including the unsigned
//! negative-register split, `mul.s`, `cvt.w.s`). The step is the game's own ([`tick::dt`], the
//! value of the old `gp - 0x6dec` literal, 1/60 at the original rate).
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, the
//! `mult` LO/HI leftovers, the old stack temporaries in `SubmitRaceResult`/`SubmitPlacement`
//! (kept as Rust locals; none is ever handed to a callee), stale argument registers for callees
//! that ignore them (the call helper zeroes the lanes the typed body does not forward), and
//! event back-edge timing (native code charges no cycles, so the 60 Hz boundary fixtures never
//! make an event due). Void-looking old bodies leave live `v0` values; the adapters reproduce
//! them (`v02` leaves all ones, `UpdateRecordLevel` leaves `self + idx`, `UpdateBestStats` /
//! `SubmitRaceResult` / `SubmitPlacement` leave the whole `v0` of their last callee or branch
//! value). Kernel services: none.

use crate::abi::{arg, arg64, ret, set_ret};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::tick;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const BE_GET_RIDER_PROFILE: u32 = 0x0014_a0e0;
const BE_GET_RIDER_CHARACTER: u32 = 0x0014_a080;
const BELIBRARY_GET_INSTANCE: u32 = 0x0014_dc80;
const BELIBRARY_GET_INTERFACE: u32 = 0x0014_dd58;
const BE_GET_HIGH_SCORE_TABLE: u32 = 0x0014_ab20;
const BE_GET_CHAR_PROFILE_EVENT_RECORD: u32 = 0x0015_2398;
const BE_GET_CHAR_PROFILE_EVENT_RECORD_TARGET: u32 = 0x0014_56a0;
const BE_RECORD_CHAR_PROFILE_EVENT_SCORE: u32 = 0x0015_2460;
const BE_SCORE_INT_V02: u32 = 0x0015_49e8;
const BE_SCORE_INT_UPDATE_BEST_STATS: u32 = 0x0015_4a58;
const BE_SCORE_INT_PLACE_TO_MEDAL: u32 = 0x0015_5328;
const BE_SCORE_INT_UPDATE_RECORDS: u32 = 0x0015_5420;
const BE_SCORE_INT_CAN_SUBMIT_SCORE: u32 = 0x0015_57e0;
const BE_OPTION_IS_ANY_HANDICAP_SET: u32 = 0x0014_f810;
const BENEW_PLAYER_INT_GET_NAME: u32 = 0x0014_7170;
const MEM_FILL: u32 = 0x003e_6448;
const STRCPY: u32 = 0x0041_66f4;
const EVENT_RESULT_CALLBACK_A: u32 = 0x001e_25d8;
const EVENT_RESULT_CALLBACK_B: u32 = 0x001e_1eb8;
const EVENT_RESULT_CALLBACK_C: u32 = 0x001e_1550;
const BEREWARD_INT_ON_EVENT_RESULT: u32 = 0x0015_91e8;

// --- Guest data, constants and field offsets. --------------------------------------------------

const SCORE_VTABLE: u32 = 0x0045_aca8;

/// `cBEScoreInterface` fields.
const SCORE_VTABLE_OFFSET: u32 = 0x0c;
const SCORE_NEW_HIGH: u32 = 0x10;
const SCORE_NEW_TRACK_INDEX: u32 = 0x18;
const SCORE_LAST_EVENT: u32 = 0x20;
const LAST_EVENT_STRIDE: u32 = 0xb0;
const LAST_EVENT_RANK: u32 = 0xac;

/// `D_005305B0`: race settings (`event`/`D_005305F0` at `+0x40`, `b48` at `+0x48`,
/// `b49`/`D_005305F9` at `+0x49`).
const RACE_SETTINGS: u32 = 0x0053_05b0;
const RACE_EVENT: u32 = 0x40;
const RACE_B48: u32 = 0x48;
const RACE_B49: u32 = 0x49;

/// `D_00535BC8`: race global (`numHumans`/`D_00535BFC` at `+0x34`, `mode`/`D_00535C12` at `+0x4a`).
const RACE_GLOBAL: u32 = 0x0053_5bc8;
const RACE_NUM_HUMANS: u32 = 0x34;
const RACE_MODE: u32 = 0x4a;

/// `D_0043D950`: event records, stride `0x64`, `id` at `+0`.
const EVENT_TABLE: u32 = 0x0043_d950;
const EVENT_STRIDE: u32 = 0x64;
const EVENT_ID: u32 = 0x00;
const EVENT_NONE: u32 = 0x16;

/// `D_0044_0ED0`: career highlight thresholds `[idx][i]`, three `i16`s per row.
const HIGHLIGHT_LEVELS: u32 = 0x0044_0ed0;
const HIGHLIGHT_ROW_STRIDE: u32 = 6;

/// `D_004A6CA8`: per-profile/character record table.
const PROFILE_TABLE: u32 = 0x004a_6ca8;
const PROFILE_STRIDE: u32 = 0x9b50;
const CHARACTER_STRIDE: u32 = 0xf88;
const HIGHLIGHT_OFFSET: u32 = 0xbb8;
const BEST_RECORDS_OFFSET: u32 = 0xde4;

/// `D_004A1244`: default player-name pointer, `gp - 0x1eac`.
const GP_DEFAULT_NAME: u32 = 0x1eac;

/// `D_00530990`: per-character high-score owner slots (`0x88` bytes each).
const SCORE_SLOT_TABLE: u32 = 0x0053_0990;
const SCORE_SLOT_STRIDE: u32 = 0x88;

/// One `sHighScore` entry (`0x14` bytes): value, character, name[12].
const HIGH_SCORE_STRIDE: u32 = 0x14;
const HIGH_SCORE_VALUE: u32 = 0x00;
const HIGH_SCORE_CHARACTER: u32 = 0x04;
const HIGH_SCORE_NAME: u32 = 0x08;
const HIGH_SCORE_COUNT: i64 = 5;

// --- Helpers. ----------------------------------------------------------------------------------

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// The 8 bytes at unaligned `a` (the old `ldl a+7` / `ldr a` pair).
#[inline]
fn load64_unaligned(c: &mut Cpu, a: u32) -> u64 {
    let k = (a & 7) * 8;
    let aligned = a & !7;
    let lo = c.bus.read64(aligned);
    if k == 0 {
        lo
    } else {
        let hi = c.bus.read64(aligned.wrapping_add(8));
        (lo >> k) | (hi << (64 - k))
    }
}

/// Store the 8 bytes at unaligned `a` (the old `sdl a+7` / `sdr a` pair), preserving the
/// bytes outside the range in both touched aligned words.
#[inline]
fn store64_unaligned(c: &mut Cpu, a: u32, v: u64) {
    let k = (a & 7) * 8;
    let aligned = a & !7;
    if k == 0 {
        c.bus.write64(aligned, v);
    } else {
        let lo = c.bus.read64(aligned);
        let hi = c.bus.read64(aligned.wrapping_add(8));
        let mask = (1u64 << k) - 1;
        let new_hi = (hi & !mask) | (v >> (64 - k));
        let new_lo = (lo & mask) | (v << k);
        c.bus.write64(aligned.wrapping_add(8), new_hi);
        c.bus.write64(aligned, new_lo);
    }
}

/// The timed-score conversion of `BEScoreInt_SubmitRaceResult`: `score * step` (ticks to seconds,
/// 1/60 at the original rate) as the old FPU code does (`cvt.s.w` of the signed low word, or of
/// the unsigned half/double split when the whole 64-bit register is negative, then `mul.s` and
/// `cvt.w.s`), leaving the sign-extended 32-bit result.
#[inline]
fn scale_timed_score(score: u64, step: f32) -> u64 {
    let f = if (score as i64) < 0 {
        let half = ((score as u32) >> 1) | ((score as u32) & 1);
        let v = FpuF32::from_i32(half as i32);
        v + v
    } else {
        FpuF32::from_i32(score as i32)
    };
    sx((f * FpuF32::from_f32(step)).to_i32() as u32)
}

/// Copy one `sRaceStats` (`0xac` bytes) as the old `SubmitRaceResult` sequence does: five
/// `0x20`-byte chunks (`ld`/`sd` when both pointers are 8-aligned, else `ldl`/`ldr`/`sdl`/`sdr`)
/// and the 12-byte tail (unaligned qword + `lw`/`sw` word).
fn copy_rider_stats(c: &mut Cpu, stats: u32, dest: u32) {
    let aligned = ((stats | dest) & 7) == 0;
    let end = stats.wrapping_add(0xa0);
    let mut src = stats;
    let mut dst = dest;
    if aligned {
        loop {
            let w0 = c.bus.read64(src);
            let w1 = c.bus.read64(src.wrapping_add(0x08));
            let w2 = c.bus.read64(src.wrapping_add(0x10));
            let w3 = c.bus.read64(src.wrapping_add(0x18));
            c.bus.write64(dst, w0);
            c.bus.write64(dst.wrapping_add(0x08), w1);
            c.bus.write64(dst.wrapping_add(0x10), w2);
            c.bus.write64(dst.wrapping_add(0x18), w3);
            src = src.wrapping_add(0x20);
            let more = src != end;
            dst = dst.wrapping_add(0x20);
            if !more {
                break;
            }
        }
    } else {
        loop {
            let w0 = load64_unaligned(c, src);
            let w1 = load64_unaligned(c, src.wrapping_add(0x08));
            let w2 = load64_unaligned(c, src.wrapping_add(0x10));
            let w3 = load64_unaligned(c, src.wrapping_add(0x18));
            store64_unaligned(c, dst, w0);
            store64_unaligned(c, dst.wrapping_add(0x08), w1);
            store64_unaligned(c, dst.wrapping_add(0x10), w2);
            store64_unaligned(c, dst.wrapping_add(0x18), w3);
            src = src.wrapping_add(0x20);
            let more = src != end;
            dst = dst.wrapping_add(0x20);
            if !more {
                break;
            }
        }
    }
    let tail = load64_unaligned(c, stats.wrapping_add(0xa0));
    let tail_word = c.lw(stats.wrapping_add(0xa8)) as u32;
    store64_unaligned(c, dest.wrapping_add(0xa0), tail);
    c.sw(dest.wrapping_add(0xa8), tail_word as u64);
}

/// Copy one `0x14`-byte high-score entry (`ldl`/`ldr` qwords + `lw`, `sdl`/`sdr` + `sw`).
fn copy_high_score_entry(c: &mut Cpu, src: u32, dst: u32) {
    let w0 = load64_unaligned(c, src);
    let w1 = load64_unaligned(c, src.wrapping_add(8));
    let word = c.lw(src.wrapping_add(0x10)) as u32;
    store64_unaligned(c, dst, w0);
    store64_unaligned(c, dst.wrapping_add(8), w1);
    c.sw(dst.wrapping_add(0x10), word as u64);
}

// --- BEScoreInt_ctor (0x1549a8). ---------------------------------------------------------------

/// `BEScoreInt* BEScoreInt_ctor(BEScoreInt* self)` (0x1549a8): install the `cBEScoreInterface`
/// vtable at `self+0xc`, call `BEScoreInt_v02(self)` (`0x1549e8`), and return `self` whole.
pub fn be_score_int_ctor(c: &mut Cpu, this: u64) -> R<u64> {
    c.sw(
        (this as u32).wrapping_add(SCORE_VTABLE_OFFSET),
        SCORE_VTABLE as u64,
    );
    let _ = call_full(c, BE_SCORE_INT_V02, [this, 0, 0, 0, 0, 0, 0, 0])?;
    Ok(this)
}

// --- BEScoreInt_v02 (0x1549e8). ----------------------------------------------------------------

/// `void BEScoreInt_v02(BEScoreInt* self)` (0x1549e8): clear `bNewHighScore[0..2]` (`+0x10`,
/// `+0x14`) and set `mNewTrackHighScoreIndex[0..2]` (`+0x18`, `+0x1c`) to -1, `MEM_fill` the
/// `0x160` bytes from `self+0x20` with zero, then set both `LastEventStats` ranks
/// (`self+0x17c`, `self+0xcc`) to -1. Leaves `v0` as sign-extended -1.
pub fn be_score_int_v02(c: &mut Cpu, this: u32) -> R<()> {
    c.sw(this.wrapping_add(SCORE_NEW_HIGH), 0);
    c.sw(this.wrapping_add(SCORE_NEW_HIGH + 4), 0);
    c.sw(this.wrapping_add(SCORE_NEW_TRACK_INDEX), u64::MAX);
    c.sw(this.wrapping_add(SCORE_NEW_TRACK_INDEX + 4), u64::MAX);
    let dst = sx(this.wrapping_add(SCORE_LAST_EVENT));
    let _ = call_full(c, MEM_FILL, [dst, 0, 0x160, 0, 0, 0, 0, 0])?;
    let mut slot = this.wrapping_add(0x17c);
    let mut v: u32 = 1;
    loop {
        c.sw(slot, u64::MAX);
        v = v.wrapping_sub(1);
        let more = (sx(v) as i64) >= 0;
        slot = slot.wrapping_sub(LAST_EVENT_STRIDE);
        if !more {
            break;
        }
    }
    Ok(())
}

// --- BEScoreInt_UpdateBestStats (0x154a58). ---------------------------------------------------

/// `void BEScoreInt_UpdateBestStats(int rider, int stats)` (0x154a58): ask the rider's profile
/// index; if `D_005305F9` (`RACE_B49`) is clear and the profile is below 2, call
/// `BEScoreInt_UpdateRecords(rider, stats, -1, -1)`. Returns the live `v0` (`0x530000` when the
/// flag is set, `0` when the profile is out of range, else the callee's whole `v0`).
pub fn be_score_int_update_best_stats(c: &mut Cpu, rider: u64, stats: u64) -> R<u64> {
    let profile = call_full(c, BE_GET_RIDER_PROFILE, [rider, 0, 0, 0, 0, 0, 0, 0])?;
    if c.lb(RACE_SETTINGS.wrapping_add(RACE_B49)) != 0 {
        return Ok(0x0053_0000);
    }
    let in_range = ((profile as i64) < 2) as u64;
    if in_range == 0 {
        return Ok(0);
    }
    let v = call_full(
        c,
        BE_SCORE_INT_UPDATE_RECORDS,
        [rider, stats, u64::MAX, u64::MAX, 0, 0, 0, 0],
    )?;
    Ok(v)
}

// --- BEScoreInt_GetHighScoreFor (0x1550e8). ---------------------------------------------------

/// `int BEScoreInt_GetHighScoreFor(void* self, int i, int a, int b)` (0x1550e8): ask
/// `BE_GetHighScoreTable(a, b)`; if present return entry `i`'s value (`lw`, sign-extended),
/// else 0.
pub fn be_score_int_get_high_score_for(c: &mut Cpu, index: u32, a: u64, b: u64) -> R<u32> {
    let table = call_full(c, BE_GET_HIGH_SCORE_TABLE, [a, b, 0, 0, 0, 0, 0, 0])?;
    if table != 0 {
        let at = index
            .wrapping_mul(HIGH_SCORE_STRIDE)
            .wrapping_add(table as u32);
        Ok(c.lw(at) as u32)
    } else {
        Ok(0)
    }
}

// --- BEScoreInt_GetHighScore (0x155130). ------------------------------------------------------

/// `int BEScoreInt_GetHighScore(void* self, int i)` (0x155130): resolve the BE interface and
/// the score table for the current event/mode (`RACE_EVENT`, `RACE_MODE`); return entry `i`'s
/// value or 0 when the table is absent.
pub fn be_score_int_get_high_score(c: &mut Cpu, index: u32) -> R<u32> {
    let be = call_full(c, BELIBRARY_GET_INSTANCE, [0; 8])?;
    let _ = call_full(c, BELIBRARY_GET_INTERFACE, [be, 0, 0, 0, 0, 0, 0, 0])?;
    let event = c.lw(RACE_SETTINGS.wrapping_add(RACE_EVENT));
    let mode = c.lb(RACE_GLOBAL.wrapping_add(RACE_MODE));
    let table = call_full(c, BE_GET_HIGH_SCORE_TABLE, [event, mode, 0, 0, 0, 0, 0, 0])?;
    if table != 0 {
        let at = index
            .wrapping_mul(HIGH_SCORE_STRIDE)
            .wrapping_add(table as u32);
        Ok(c.lw(at) as u32)
    } else {
        Ok(0)
    }
}

// --- BEScoreInt_GetHighScoreOwner (0x155190). ------------------------------------------------

/// `void* BEScoreInt_GetHighScoreOwner(void* self, int i)` (0x155190): resolve the BE interface
/// and current score table; when present return `0x530990 + table[i].idx * 0x88` (sign-extended),
/// else the default-name pointer loaded from `gp - 0x1eac`.
pub fn be_score_int_get_high_score_owner(c: &mut Cpu, index: u32) -> R<u32> {
    let be = call_full(c, BELIBRARY_GET_INSTANCE, [0; 8])?;
    let _ = call_full(c, BELIBRARY_GET_INTERFACE, [be, 0, 0, 0, 0, 0, 0, 0])?;
    let event = c.lw(RACE_SETTINGS.wrapping_add(RACE_EVENT));
    let mode = c.lb(RACE_GLOBAL.wrapping_add(RACE_MODE));
    let table = call_full(c, BE_GET_HIGH_SCORE_TABLE, [event, mode, 0, 0, 0, 0, 0, 0])?;
    if table == 0 {
        let at = (c.g[GP][0] as u32).wrapping_sub(GP_DEFAULT_NAME);
        Ok(c.lw(at) as u32)
    } else {
        let idx_at = (table as u32)
            .wrapping_add(index.wrapping_mul(HIGH_SCORE_STRIDE))
            .wrapping_add(HIGH_SCORE_CHARACTER);
        let slot = c.lw(idx_at) as u32;
        Ok(SCORE_SLOT_TABLE.wrapping_add(slot.wrapping_mul(SCORE_SLOT_STRIDE)))
    }
}

// --- BEScoreInt_GetHighScoreName (0x155208). -------------------------------------------------

/// `void* BEScoreInt_GetHighScoreName(void* self, int i)` (0x155208): resolve the BE interface
/// and current score table; when present return `&table[i].name` (`table + i*0x14 + 8`), else
/// the default-name pointer loaded from `gp - 0x1eac`.
pub fn be_score_int_get_high_score_name(c: &mut Cpu, index: u32) -> R<u32> {
    let be = call_full(c, BELIBRARY_GET_INSTANCE, [0; 8])?;
    let _ = call_full(c, BELIBRARY_GET_INTERFACE, [be, 0, 0, 0, 0, 0, 0, 0])?;
    let event = c.lw(RACE_SETTINGS.wrapping_add(RACE_EVENT));
    let mode = c.lb(RACE_GLOBAL.wrapping_add(RACE_MODE));
    let table = call_full(c, BE_GET_HIGH_SCORE_TABLE, [event, mode, 0, 0, 0, 0, 0, 0])?;
    if table != 0 {
        Ok((table as u32)
            .wrapping_add(index.wrapping_mul(HIGH_SCORE_STRIDE))
            .wrapping_add(HIGH_SCORE_NAME))
    } else {
        let at = (c.g[GP][0] as u32).wrapping_sub(GP_DEFAULT_NAME);
        Ok(c.lw(at) as u32)
    }
}

// --- BEScoreInt_GetPlayerResult (0x155270). --------------------------------------------------

/// `BEScoreResult* BEScoreInt_GetPlayerResult(BEScoreInt* self, int player)` (0x155270):
/// `self + player * 0xb0 + 0x20`.
pub fn be_score_int_get_player_result(c: &mut Cpu, this: u32, player: u32) -> u32 {
    let _ = c;
    this.wrapping_add(player.wrapping_mul(LAST_EVENT_STRIDE).wrapping_add(0x20))
}

// --- BEScoreInt_GetBestRecords (0x155288). ---------------------------------------------------

/// `BEScoreRecord* BEScoreInt_GetBestRecords(BEScoreInt* self, int rider, int character)`
/// (0x155288): `0x4a6ca8 + rider*0x9b50 + character*0xf88 + 0xde4`.
pub fn be_score_int_get_best_records(c: &mut Cpu, rider: u32, character: u32) -> u32 {
    let _ = c;
    PROFILE_TABLE
        .wrapping_add(rider.wrapping_mul(PROFILE_STRIDE))
        .wrapping_add(character.wrapping_mul(CHARACTER_STRIDE))
        .wrapping_add(BEST_RECORDS_OFFSET)
}

// --- BEScoreInt_PlaceToMedal (0x155328). -----------------------------------------------------

/// `int BEScoreInt_PlaceToMedal(void* self, int place)` (0x155328): 1st -> 2, 2nd -> 3,
/// 3rd -> 1, anything else -1; the argument is compared as a whole 64-bit register.
pub fn be_score_int_place_to_medal(c: &mut Cpu, place: u64) -> u32 {
    let _ = c;
    if place == 1 {
        2
    } else if (place as i64) < 2 {
        if place == 0 { 1 } else { u32::MAX }
    } else if place == 2 {
        3
    } else {
        u32::MAX
    }
}

// --- BEScoreInt_UpdateRecordLevel (0x155390). ------------------------------------------------

/// `void BEScoreInt_UpdateRecordLevel(void* self, int idx, int score)` (0x155390): read the
/// signed byte `rec[idx]` at `self + idx + 0xbb8`; choose the highest `i+1` (`i` 2..0) whose
/// signed `i16` threshold `D_00440ED0[idx][i]` is `<= score` (signed 64-bit compare), or 0; if
/// the current byte is lower, store the level. Returns `self + idx` sign-extended (the old
/// body's live `v0`).
pub fn bescore_int_update_record_level(c: &mut Cpu, this: u32, idx: u32, score: u64) -> u32 {
    let at = this.wrapping_add(idx).wrapping_add(HIGHLIGHT_OFFSET);
    let current = c.lb(at);
    let mut level: u32 = 0;
    let row = HIGHLIGHT_LEVELS.wrapping_add(idx.wrapping_mul(HIGHLIGHT_ROW_STRIDE));
    for i in (0..=2u32).rev() {
        let threshold = c.lh(row.wrapping_add(i.wrapping_mul(2)));
        if (score as i64) >= (threshold as i64) {
            level = i + 1;
            break;
        }
    }
    if (current as i64) < (level as i64) {
        c.sb(at, level as u64);
    }
    this.wrapping_add(idx)
}

// --- BEScoreInt_CanSubmitScore (0x1557e0). ---------------------------------------------------

/// `bool BEScoreInt_CanSubmitScore(void* self, int riders)` (0x1557e0): false when `riders`
/// (as a whole signed 64-bit register) is 2 or more or a handicap is set; otherwise resolve
/// the BE interface and return true when fewer than two humans are in career mode, else
/// `!IsAnyHandicapSet(0)` (whole `v0 ^ 1`).
pub fn be_score_int_can_submit_score(c: &mut Cpu, riders: u64) -> R<u64> {
    let few = ((riders as i64) < 2) as u64;
    if few == 0 {
        return Ok(0);
    }
    let handicap = call_full(c, BE_OPTION_IS_ANY_HANDICAP_SET, [0; 8])?;
    if handicap != 0 {
        return Ok(0);
    }
    let be = call_full(c, BELIBRARY_GET_INSTANCE, [0; 8])?;
    let _ = call_full(c, BELIBRARY_GET_INTERFACE, [be, 0, 0, 0, 0, 0, 0, 0])?;
    let humans = c.lw(RACE_GLOBAL.wrapping_add(RACE_NUM_HUMANS));
    if (humans as i64) < 2 {
        return Ok(1);
    }
    let again = call_full(c, BE_OPTION_IS_ANY_HANDICAP_SET, [0; 8])?;
    Ok(again ^ 1)
}

// --- BEScoreInt_GetEventBestPlace (0x1558f8). ------------------------------------------------

/// `int BEScoreInt_GetEventBestPlace(void* self, int rider, int event, int place)` (0x1558f8):
/// -1 while `RACE_B49` is set or the rider's profile index (unsigned 64-bit compare) is 3 or
/// more; otherwise look up the character's event record for `(event, place)` and return its
/// signed byte at `+1` (or -1 when absent).
pub fn bescore_int_get_event_best_place(c: &mut Cpu, rider: u64, event: u64, place: u64) -> R<u32> {
    if c.lb(RACE_SETTINGS.wrapping_add(RACE_B49)) != 0 {
        return Ok(u32::MAX);
    }
    let profile = call_full(c, BE_GET_RIDER_PROFILE, [rider, 0, 0, 0, 0, 0, 0, 0])?;
    if profile >= 3 {
        return Ok(u32::MAX);
    }
    let character = call_full(c, BE_GET_RIDER_CHARACTER, [rider, 0, 0, 0, 0, 0, 0, 0])?;
    let record = PROFILE_TABLE
        .wrapping_add((profile as u32).wrapping_mul(PROFILE_STRIDE))
        .wrapping_add((character as u32).wrapping_mul(CHARACTER_STRIDE));
    let event_record = call_full(
        c,
        BE_GET_CHAR_PROFILE_EVENT_RECORD,
        [sx(record), event, place, 0, 0, 0, 0, 0],
    )?;
    if event_record == 0 {
        return Ok(u32::MAX);
    }
    Ok(c.lb((event_record as u32).wrapping_add(1)) as u32)
}

// --- BEScoreInt_SubmitRaceResult (0x154ab8). ------------------------------------------------

/// `void BEScoreInt_SubmitRaceResult(BEScoreInt* self, int rider, tRiderStats* stats,
/// unsigned int score)` (0x154ab8): copy the `0xac`-byte rider stats into the profile slot and
/// clear its result; update best stats; insert the score into the event's top-5 table (timed
/// scores go from ticks to seconds as PS2 floats) when eligible; update records and the character's
/// event score. Returns the live `v0` (0 when the profile is out of range, `0x5305b0` when the
/// final `RACE_B49` check suppresses the score update, else the last callee's whole `v0`).
pub fn be_score_int_submit_race_result(
    c: &mut Cpu,
    this: u64,
    rider: u64,
    stats: u64,
    score: u64,
) -> R<u64> {
    let profile = call_full(c, BE_GET_RIDER_PROFILE, [rider, 0, 0, 0, 0, 0, 0, 0])?;
    if !((profile as i64) < 2) {
        return Ok(0);
    }
    let self_lo = this as u32;
    let profile_lo = profile as u32;
    let stats_lo = stats as u32;
    let dest = self_lo
        .wrapping_add(SCORE_LAST_EVENT)
        .wrapping_add(profile_lo.wrapping_mul(LAST_EVENT_STRIDE));
    copy_rider_stats(c, stats_lo, dest);
    let result_at = self_lo
        .wrapping_add(SCORE_LAST_EVENT)
        .wrapping_add(profile_lo.wrapping_mul(LAST_EVENT_STRIDE))
        .wrapping_add(LAST_EVENT_RANK);
    c.sw(result_at, u64::MAX);
    let _ = call_full(
        c,
        BE_SCORE_INT_UPDATE_BEST_STATS,
        [rider, stats, 0, 0, 0, 0, 0, 0],
    )?;
    let be = call_full(c, BELIBRARY_GET_INSTANCE, [0; 8])?;
    let _ = call_full(c, BELIBRARY_GET_INTERFACE, [be, 0, 0, 0, 0, 0, 0, 0])?;
    let char_id = call_full(c, BE_GET_RIDER_CHARACTER, [rider, 0, 0, 0, 0, 0, 0, 0])?;
    let mode_word = c.lb(RACE_GLOBAL.wrapping_add(RACE_MODE)) as u32;
    let mode_full = sx(mode_word);
    let event_index = c.lw(RACE_SETTINGS.wrapping_add(RACE_EVENT));
    let event_at = EVENT_TABLE.wrapping_add((event_index as u32).wrapping_mul(EVENT_STRIDE));
    let mut event_id = c.lw(event_at.wrapping_add(EVENT_ID));
    if event_id == EVENT_NONE as u64 {
        event_id = 0;
    }
    let char_lo = char_id as u32;
    let best_at = self_lo
        .wrapping_add(SCORE_NEW_HIGH)
        .wrapping_add(profile_lo.wrapping_mul(4));
    let rank_at = self_lo
        .wrapping_add(SCORE_NEW_TRACK_INDEX)
        .wrapping_add(profile_lo.wrapping_mul(4));
    let record = PROFILE_TABLE
        .wrapping_add(profile_lo.wrapping_mul(PROFILE_STRIDE))
        .wrapping_add(char_lo.wrapping_mul(CHARACTER_STRIDE));
    c.sw(best_at, 0);
    c.sw(rank_at, u64::MAX);
    let b48 = c.lb(RACE_SETTINGS.wrapping_add(RACE_B48));
    let timed = b48 == 0 || b48 == 5;
    let score_cur = if timed {
        scale_timed_score(score, tick::dt(c))
    } else {
        score
    };
    let can_submit = call_full(
        c,
        BE_SCORE_INT_CAN_SUBMIT_SCORE,
        [this, profile, 0, 0, 0, 0, 0, 0],
    )?;
    if can_submit != 0 {
        let table = call_full(
            c,
            BE_GET_HIGH_SCORE_TABLE,
            [event_id, mode_full, 0, 0, 0, 0, 0, 0],
        )?;
        if table != 0 {
            let table_lo = table as u32;
            let mut i: u32 = 0;
            let mut entry = table_lo;
            let mut name_entry = table_lo.wrapping_add(HIGH_SCORE_NAME);
            while (i as i64) < HIGH_SCORE_COUNT {
                let value = c.lw(entry) as u64;
                let better = if timed {
                    value < score_cur
                } else {
                    score_cur < value
                };
                if better {
                    i = i.wrapping_add(1);
                    entry = entry.wrapping_add(HIGH_SCORE_STRIDE);
                    name_entry = name_entry.wrapping_add(HIGH_SCORE_STRIDE);
                    if !((i as i64) < HIGH_SCORE_COUNT) {
                        break;
                    }
                    continue;
                }
                if (i as i64) < 4 {
                    let mut j: i32 = 4;
                    loop {
                        j -= 1;
                        let src = table_lo.wrapping_add((j as u32).wrapping_mul(HIGH_SCORE_STRIDE));
                        let dst = src.wrapping_add(HIGH_SCORE_STRIDE);
                        copy_high_score_entry(c, src, dst);
                        if !((i as i64) < (j as i64)) {
                            break;
                        }
                    }
                }
                c.sw(entry.wrapping_add(HIGH_SCORE_CHARACTER), char_id);
                c.sw(entry.wrapping_add(HIGH_SCORE_VALUE), score_cur);
                let be1 = call_full(c, BELIBRARY_GET_INSTANCE, [0; 8])?;
                let iface = call_full(c, BELIBRARY_GET_INTERFACE, [be1, 1, 0, 0, 0, 0, 0, 0])?;
                let name = call_full(
                    c,
                    BENEW_PLAYER_INT_GET_NAME,
                    [iface, rider, 0, 0, 0, 0, 0, 0],
                )?;
                let _ = call_full(c, STRCPY, [sx(name_entry), name, 0, 0, 0, 0, 0, 0])?;
                c.sw(rank_at, i as u64);
                let humans = c.lw(RACE_GLOBAL.wrapping_add(RACE_NUM_HUMANS));
                if (humans as i64) >= 2 {
                    let other_at = self_lo
                        .wrapping_add(SCORE_NEW_TRACK_INDEX)
                        .wrapping_add(1u32.wrapping_sub(profile_lo).wrapping_mul(4));
                    let other = c.lw(other_at);
                    if (other as i64) >= (i as i64) {
                        let bumped = sx((other as u32).wrapping_add(1));
                        c.sw(other_at, bumped);
                        if !((bumped as i64) < 5) {
                            c.sw(other_at, u64::MAX);
                        }
                    }
                }
                break;
            }
        }
    }
    let (a2, a3) = if timed {
        (u64::MAX, score_cur)
    } else {
        (score_cur, u64::MAX)
    };
    let _ = call_full(
        c,
        BE_SCORE_INT_UPDATE_RECORDS,
        [rider, stats, a2, a3, 0, 0, 0, 0],
    )?;
    if c.lb(RACE_SETTINGS.wrapping_add(RACE_B49)) != 0 {
        return Ok(sx(RACE_SETTINGS));
    }
    let best_v = call_full(
        c,
        BE_RECORD_CHAR_PROFILE_EVENT_SCORE,
        [sx(record), event_id, mode_full, score_cur, 0, 0, 0, 0],
    )?;
    c.sw(best_at, best_v);
    Ok(best_v)
}

// --- BEScoreInt_SubmitPlacement (0x154ee8). -------------------------------------------------

/// `void BEScoreInt_SubmitPlacement(BEScoreInt* self, int rider, int result, int score)`
/// (0x154ee8): store the result into the profile's LastEventStats rank, refresh the event
/// popups/hooks, and unless the replay/practice or `b48 == 4` checks suppress it, ask the new
/// race for the record target and report `(reward, profile, character, mode, event, medal)` to
/// `BERewardInt_OnEventResult`. Returns the live `v0` (0xb0 on an out-of-range profile, -1 when
/// the medal is none, the sign-extended `b49`/`b48` byte on those early exits, or the whole
/// result of the final callee).
pub fn be_score_int_submit_placement(
    c: &mut Cpu,
    this: u64,
    rider: u64,
    result: u64,
    score: u64,
) -> R<u64> {
    let profile = call_full(c, BE_GET_RIDER_PROFILE, [rider, 0, 0, 0, 0, 0, 0, 0])?;
    if !((profile as i64) < 2) {
        return Ok(0xb0);
    }
    let self_lo = this as u32;
    let profile_lo = profile as u32;
    let result_at = self_lo
        .wrapping_add(SCORE_LAST_EVENT)
        .wrapping_add(profile_lo.wrapping_mul(LAST_EVENT_STRIDE))
        .wrapping_add(LAST_EVENT_RANK);
    c.sw(result_at, result);
    let be = call_full(c, BELIBRARY_GET_INSTANCE, [0; 8])?;
    let iface = call_full(c, BELIBRARY_GET_INTERFACE, [be, 0, 0, 0, 0, 0, 0, 0])?;
    let char_id = call_full(c, BE_GET_RIDER_CHARACTER, [rider, 0, 0, 0, 0, 0, 0, 0])?;
    let mode_word = c.lb(RACE_GLOBAL.wrapping_add(RACE_MODE)) as u32;
    let mode_full = sx(mode_word);
    let event_index = c.lw(RACE_SETTINGS.wrapping_add(RACE_EVENT));
    let event_at = EVENT_TABLE.wrapping_add((event_index as u32).wrapping_mul(EVENT_STRIDE));
    let mut event_full = c.lw(event_at.wrapping_add(EVENT_ID));
    if event_full == EVENT_NONE as u64 {
        event_full = 0;
    }
    let medal_base = call_full(
        c,
        BE_SCORE_INT_PLACE_TO_MEDAL,
        [this, result, 0, 0, 0, 0, 0, 0],
    )?;
    let mode_is_timed = (sx(mode_word.wrapping_sub(4)) as u64) < 2;
    let mut medal = medal_base;
    if mode_is_timed {
        medal = if result == 0 { 1 } else { u64::MAX };
    }
    if c.lb(RACE_SETTINGS.wrapping_add(RACE_B49)) == 0 {
        let _ = call_full(
            c,
            EVENT_RESULT_CALLBACK_A,
            [mode_full, event_full, result, 0, 0, 0, 0, 0],
        )?;
    }
    if medal == u64::MAX {
        return Ok(u64::MAX);
    }
    if c.lb(RACE_SETTINGS.wrapping_add(RACE_B49)) == 0 {
        let _ = call_full(c, EVENT_RESULT_CALLBACK_B, [0; 8])?;
        let after_b = c.lb(RACE_SETTINGS.wrapping_add(RACE_B49));
        if after_b == 0 && mode_full != 4 && mode_full != 5 {
            let _ = call_full(c, EVENT_RESULT_CALLBACK_C, [0; 8])?;
        }
    }
    let be2 = call_full(c, BELIBRARY_GET_INSTANCE, [0; 8])?;
    let reward = call_full(c, BELIBRARY_GET_INTERFACE, [be2, 0xd, 0, 0, 0, 0, 0, 0])?;
    let flag_after_reward = c.lb(RACE_SETTINGS.wrapping_add(RACE_B49));
    if flag_after_reward != 0 {
        return Ok(flag_after_reward);
    }
    let b48 = c.lb(RACE_SETTINGS.wrapping_add(RACE_B48));
    if b48 == 4 {
        return Ok(b48);
    }
    let best = call_full(
        c,
        BE_GET_CHAR_PROFILE_EVENT_RECORD_TARGET,
        [iface, event_full, mode_full, 0, 0, 0, 0, 0],
    )?;
    let mut final_medal = medal;
    if best != u64::MAX {
        let condition = if mode_full == 0 || mode_full == 4 {
            // A race: the target is in seconds, `score` in ticks.
            let timed = sx((best as u32).wrapping_mul(tick::rate(c)));
            (timed as i64) < (score as i64)
        } else {
            (score as i64) < (best as i64)
        };
        if !condition {
            final_medal = 0;
        }
    }
    let v = call_full(
        c,
        BEREWARD_INT_ON_EVENT_RESULT,
        [
            reward,
            profile,
            char_id,
            mode_full,
            event_full,
            final_medal,
            0,
            0,
        ],
    )?;
    Ok(v)
}

// --- BEScoreInt_GetRecordLevel (0x1552b0). --------------------------------------------------

/// `int BEScoreInt_GetRecordLevel(void* self, int idx)` (0x1552b0): ask
/// `BE_GetRiderCharacter(0)` for the profile-0 character, then return the signed highlight
/// byte at `0x4a6ca8 + character*0xf88 + idx + 0xbb8`.
pub fn be_score_int_get_record_level(c: &mut Cpu, index: u32) -> R<u32> {
    let character = call_full(c, BE_GET_RIDER_CHARACTER, [0; 8])?;
    let at = PROFILE_TABLE
        .wrapping_add((character as u32).wrapping_mul(CHARACTER_STRIDE))
        .wrapping_add(index)
        .wrapping_add(HIGHLIGHT_OFFSET);
    Ok(c.lb(at) as u32)
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u32(c: &mut Cpu, ra: u64, value: u32) {
    set_ret(c, value);
    c.g[RA][0] = ra;
    ret(c);
}

fn done_u32_result(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(value) = r {
        done_u32(c, ra, value);
    }
}

fn done_u64(c: &mut Cpu, ra: u64, value: u64) {
    c.g[V0][0] = value;
    c.g[RA][0] = ra;
    ret(c);
}

fn done_u64_result(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(value) = r {
        done_u64(c, ra, value);
    }
}

fn a_be_score_int_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = be_score_int_ctor(c, arg64(c, 0));
    done_u64_result(c, ra, r);
}

fn a_be_score_int_v02(c: &mut Cpu) {
    let ra = c.g[RA][0];
    if be_score_int_v02(c, arg(c, 0)).is_ok() {
        c.g[V0][0] = u64::MAX;
        c.g[RA][0] = ra;
        ret(c);
    }
}

fn a_be_score_int_update_best_stats(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = be_score_int_update_best_stats(c, arg64(c, 0), arg64(c, 1));
    done_u64_result(c, ra, r);
}

fn a_be_score_int_get_high_score_for(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = be_score_int_get_high_score_for(c, arg(c, 1), arg64(c, 2), arg64(c, 3));
    done_u32_result(c, ra, r);
}

fn a_be_score_int_get_high_score(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = be_score_int_get_high_score(c, arg(c, 1));
    done_u32_result(c, ra, r);
}

fn a_be_score_int_get_high_score_owner(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = be_score_int_get_high_score_owner(c, arg(c, 1));
    done_u32_result(c, ra, r);
}

fn a_be_score_int_get_high_score_name(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = be_score_int_get_high_score_name(c, arg(c, 1));
    done_u32_result(c, ra, r);
}

fn a_be_score_int_get_player_result(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = be_score_int_get_player_result(c, arg(c, 0), arg(c, 1));
    done_u32(c, ra, v);
}

fn a_be_score_int_get_best_records(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = be_score_int_get_best_records(c, arg(c, 1), arg(c, 2));
    done_u32(c, ra, v);
}

fn a_be_score_int_place_to_medal(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = be_score_int_place_to_medal(c, arg64(c, 1));
    done_u32(c, ra, v);
}

fn a_bescore_int_update_record_level(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = bescore_int_update_record_level(c, arg(c, 0), arg(c, 1), arg64(c, 2));
    done_u32(c, ra, v);
}

fn a_be_score_int_can_submit_score(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = be_score_int_can_submit_score(c, arg64(c, 1));
    done_u64_result(c, ra, r);
}

fn a_bescore_int_get_event_best_place(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = bescore_int_get_event_best_place(c, arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_u32_result(c, ra, r);
}

fn a_be_score_int_submit_race_result(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = be_score_int_submit_race_result(c, arg64(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_u64_result(c, ra, r);
}

fn a_be_score_int_submit_placement(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = be_score_int_submit_placement(c, arg64(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_u64_result(c, ra, r);
}

fn a_be_score_int_get_record_level(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = be_score_int_get_record_level(c, arg(c, 1));
    done_u32_result(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0015_49a8, a_be_score_int_ctor, "BEScoreInt_ctor"),
    (0x0015_49e8, a_be_score_int_v02, "BEScoreInt_v02"),
    (
        0x0015_4a58,
        a_be_score_int_update_best_stats,
        "BEScoreInt_UpdateBestStats",
    ),
    (
        0x0015_50e8,
        a_be_score_int_get_high_score_for,
        "BEScoreInt_GetHighScoreFor",
    ),
    (
        0x0015_5130,
        a_be_score_int_get_high_score,
        "BEScoreInt_GetHighScore",
    ),
    (
        0x0015_5190,
        a_be_score_int_get_high_score_owner,
        "BEScoreInt_GetHighScoreOwner",
    ),
    (
        0x0015_5208,
        a_be_score_int_get_high_score_name,
        "BEScoreInt_GetHighScoreName",
    ),
    (
        0x0015_5270,
        a_be_score_int_get_player_result,
        "BEScoreInt_GetPlayerResult",
    ),
    (
        0x0015_5288,
        a_be_score_int_get_best_records,
        "BEScoreInt_GetBestRecords",
    ),
    (
        0x0015_5328,
        a_be_score_int_place_to_medal,
        "BEScoreInt_PlaceToMedal",
    ),
    (
        0x0015_5390,
        a_bescore_int_update_record_level,
        "BEScoreInt_UpdateRecordLevel",
    ),
    (
        0x0015_57e0,
        a_be_score_int_can_submit_score,
        "BEScoreInt_CanSubmitScore",
    ),
    (
        0x0015_58f8,
        a_bescore_int_get_event_best_place,
        "BEScoreInt_GetEventBestPlace",
    ),
    (
        0x0015_4ab8,
        a_be_score_int_submit_race_result,
        "BEScoreInt_SubmitRaceResult",
    ),
    (
        0x0015_4ee8,
        a_be_score_int_submit_placement,
        "BEScoreInt_SubmitPlacement",
    ),
    (
        0x0015_52b0,
        a_be_score_int_get_record_level,
        "BEScoreInt_GetRecordLevel",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, T1, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n23/gates.tsv` row `beintscore`).
    const GATE: u32 = DATA + 0x31e0;
    const MAGIC: u32 = 0x5e23_001f;

    /// Private fixture range: DATA + 0xe8_0000 .. DATA + 0xec_0000.
    const FIX: u32 = DATA + 0xe8_0000;
    const RESULT: u32 = FIX;
    const CFG: u32 = FIX + 0x100;
    const JOURNAL: u32 = FIX + 0x400;

    const CFG_PROFILE: u32 = CFG + 0x00;
    const CFG_CHAR: u32 = CFG + 0x08;
    const CFG_INSTANCE: u32 = CFG + 0x10;
    const CFG_IFACE0: u32 = CFG + 0x18;
    const CFG_IFACE1: u32 = CFG + 0x20;
    const CFG_IFACE_D: u32 = CFG + 0x28;
    const CFG_TABLE: u32 = CFG + 0x30;
    const CFG_CAN_SUBMIT: u32 = CFG + 0x38;
    const CFG_EVENT_TARGET: u32 = CFG + 0x40;
    const CFG_UPDATE_BEST_V0: u32 = CFG + 0x48;
    const CFG_UPDATE_RECORDS_V0: u32 = CFG + 0x50;
    const CFG_RECORD_V0: u32 = CFG + 0x58;
    const CFG_NAME_PTR: u32 = CFG + 0x60;
    const CFG_EVENT_RECORD: u32 = CFG + 0x68;
    const CFG_REWARD_V0: u32 = CFG + 0x70;
    const CFG_HANDICAP1: u32 = CFG + 0x78;
    const CFG_HANDICAP2: u32 = CFG + 0x80;
    const CFG_V02_SEEN: u32 = CFG + 0x88;
    const CFG_MUTATE_FLAG: u32 = CFG + 0x8c;
    const CFG_HANDICAP_CALLS: u32 = CFG + 0x90;
    const CFG_CALLS: u32 = CFG + 0x94;
    const CFG_UNWIND: u32 = CFG + 0x98;

    const SELF: u32 = FIX + 0x2000;
    const STATS: u32 = FIX + 0x3000;
    const TABLE: u32 = FIX + 0x4000;
    const NAME: u32 = FIX + 0x5000;
    const RECORD: u32 = FIX + 0x6000;

    const ENTRY_CTOR: u32 = 0x0015_49a8;
    const ENTRY_V02: u32 = 0x0015_49e8;
    const ENTRY_UPDATE_BEST_STATS: u32 = 0x0015_4a58;
    const ENTRY_GET_HIGH_SCORE_FOR: u32 = 0x0015_50e8;
    const ENTRY_GET_HIGH_SCORE: u32 = 0x0015_5130;
    const ENTRY_GET_HIGH_SCORE_OWNER: u32 = 0x0015_5190;
    const ENTRY_GET_HIGH_SCORE_NAME: u32 = 0x0015_5208;
    const ENTRY_GET_PLAYER_RESULT: u32 = 0x0015_5270;
    const ENTRY_GET_BEST_RECORDS: u32 = 0x0015_5288;
    const ENTRY_PLACE_TO_MEDAL: u32 = 0x0015_5328;
    const ENTRY_UPDATE_RECORD_LEVEL: u32 = 0x0015_5390;
    const ENTRY_CAN_SUBMIT_SCORE: u32 = 0x0015_57e0;
    const ENTRY_GET_EVENT_BEST_PLACE: u32 = 0x0015_58f8;
    const ENTRY_SUBMIT_RACE_RESULT: u32 = 0x0015_4ab8;
    const ENTRY_SUBMIT_PLACEMENT: u32 = 0x0015_4ee8;
    const ENTRY_GET_RECORD_LEVEL: u32 = 0x0015_52b0;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    fn put8(c: &mut Cpu, a: u32, v: u8) {
        c.bus.write8(a, v);
    }

    fn cfg64(c: &mut Cpu, a: u32) -> u64 {
        c.bus.read32(a) as u64 | (c.bus.read32(a + 4) as u64) << 32
    }

    fn full64(r: &mut Rng) -> u64 {
        ((r.next_u32() as u64) << 32) | r.next_u32() as u64
    }

    fn high_bits(r: &mut Rng, seed: u32) -> u64 {
        match seed % 4 {
            0 => 0,
            1 => 0xdead_beef_0000_0000,
            2 => 0xffff_ffff_0000_0000,
            _ => (r.next_u32() as u64) << 32,
        }
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    fn check_unwind(c: &mut Cpu) -> bool {
        let n = c.bus.read32(CFG_CALLS);
        c.bus.write32(CFG_CALLS, n.wrapping_add(1));
        if n == c.bus.read32(CFG_UNWIND) {
            c.pc = 0xdead_0000 | (n << 4);
            true
        } else {
            false
        }
    }

    fn fake_get_profile(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_get_profile),
                ssx3_ee::s01::f_0014a0e0__generated,
            );
        }
        if check_unwind(c) {
            return;
        }
        c.g[V0][0] = cfg64(c, CFG_PROFILE);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_get_character(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_get_character),
                ssx3_ee::s01::f_0014a080__generated,
            );
        }
        if check_unwind(c) {
            return;
        }
        c.g[V0][0] = cfg64(c, CFG_CHAR);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_get_instance(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_get_instance),
                ssx3_ee::s01::f_0014dc80__generated,
            );
        }
        if check_unwind(c) {
            return;
        }
        c.g[V0][0] = cfg64(c, CFG_INSTANCE);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_get_interface(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_get_interface),
                ssx3_ee::s01::f_0014dd58__generated,
            );
        }
        if check_unwind(c) {
            return;
        }
        let kind = c.g[A1][0] as u32;
        c.g[V0][0] = match kind {
            1 => cfg64(c, CFG_IFACE1),
            0xd => cfg64(c, CFG_IFACE_D),
            _ => cfg64(c, CFG_IFACE0),
        };
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_high_score_table(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_high_score_table),
                ssx3_ee::s01::f_0014ab20__generated,
            );
        }
        if check_unwind(c) {
            return;
        }
        c.g[V0][0] = cfg64(c, CFG_TABLE);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_update_best_stats(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_update_best_stats),
                ssx3_ee::s01::f_00154a58__generated,
            );
        }
        if check_unwind(c) {
            return;
        }
        c.g[V0][0] = cfg64(c, CFG_UPDATE_BEST_V0);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_can_submit_score(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_can_submit_score),
                ssx3_ee::s01::f_001557e0__generated,
            );
        }
        if check_unwind(c) {
            return;
        }
        c.g[V0][0] = cfg64(c, CFG_CAN_SUBMIT);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_update_records(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_update_records),
                ssx3_ee::s01::f_00155420__generated,
            );
        }
        if check_unwind(c) {
            return;
        }
        c.g[V0][0] = cfg64(c, CFG_UPDATE_RECORDS_V0);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_handicap(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_handicap),
                ssx3_ee::s01::f_0014f810__generated,
            );
        }
        if check_unwind(c) {
            return;
        }
        let n = c.bus.read32(CFG_HANDICAP_CALLS);
        c.bus.write32(CFG_HANDICAP_CALLS, n.wrapping_add(1));
        c.g[V0][0] = if n == 0 {
            cfg64(c, CFG_HANDICAP1)
        } else {
            cfg64(c, CFG_HANDICAP2)
        };
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_get_event_record(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_get_event_record),
                ssx3_ee::s01::f_00152398__generated,
            );
        }
        if check_unwind(c) {
            return;
        }
        c.g[V0][0] = cfg64(c, CFG_EVENT_RECORD);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_get_name(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_get_name),
                ssx3_ee::s01::f_00147170__generated,
            );
        }
        if check_unwind(c) {
            return;
        }
        c.g[V0][0] = cfg64(c, CFG_NAME_PTR);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_strcpy(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_strcpy),
                ssx3_ee::s15::f_004166f4__generated,
            );
        }
        if check_unwind(c) {
            return;
        }
        let dst = c.g[A0][0] as u32;
        let src = c.g[A1][0] as u32;
        for i in 0..0x40u32 {
            let b = c.bus.read8(src.wrapping_add(i));
            c.bus.write8(dst.wrapping_add(i), b);
            if b == 0 {
                break;
            }
        }
        c.g[V0][0] = c.g[A0][0];
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_record_char_profile(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_record_char_profile),
                ssx3_ee::s01::f_00152460__generated,
            );
        }
        if check_unwind(c) {
            return;
        }
        c.g[V0][0] = cfg64(c, CFG_RECORD_V0);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_event_target(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_event_target),
                ssx3_ee::s01::f_001456a0__generated,
            );
        }
        if check_unwind(c) {
            return;
        }
        c.g[V0][0] = cfg64(c, CFG_EVENT_TARGET);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_event_callback_a(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_event_callback_a),
                ssx3_ee::s04::f_001e25d8__generated,
            );
        }
        if check_unwind(c) {
            return;
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_event_callback_b(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_event_callback_b),
                ssx3_ee::s04::f_001e1eb8__generated,
            );
        }
        if check_unwind(c) {
            return;
        }
        let m = c.bus.read32(CFG_MUTATE_FLAG);
        if m != 0 {
            c.bus.write8(RACE_SETTINGS.wrapping_add(RACE_B49), m as u8);
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_event_callback_c(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_event_callback_c),
                ssx3_ee::s04::f_001e1550__generated,
            );
        }
        if check_unwind(c) {
            return;
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_on_event_result(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_on_event_result),
                ssx3_ee::s01::f_001591e8__generated,
            );
        }
        let a = [
            c.g[A0][0], c.g[A1][0], c.g[A2][0], c.g[A3][0], c.g[T0][0], c.g[T1][0],
        ];
        for (i, v) in a.into_iter().enumerate() {
            put64(c, JOURNAL + 8 * i as u32, v);
        }
        if check_unwind(c) {
            return;
        }
        c.g[V0][0] = cfg64(c, CFG_REWARD_V0);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_mem_fill(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_mem_fill),
                ssx3_ee::s14::f_003e6448__generated,
            );
        }
        if check_unwind(c) {
            return;
        }
        let at = c.g[A0][0] as u32;
        let val = c.g[A1][0] as u8;
        let size = c.g[A2][0] as u32;
        for i in 0..size {
            c.bus.write8(at.wrapping_add(i), val);
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_score_v02(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_score_v02),
                ssx3_ee::s01::f_001549e8__generated,
            );
        }
        let self_lo = c.g[A0][0] as u32;
        let seen = c.bus.read32(self_lo.wrapping_add(SCORE_VTABLE_OFFSET));
        put32(c, CFG_V02_SEEN, seen);
        if check_unwind(c) {
            return;
        }
        c.g[V0][0] = cfg64(c, CFG_PROFILE);
        c.pc = c.g[RA][0] as u32;
    }

    fn arm() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            use std::ptr::addr_of_mut;
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_001549E8),
                fake_score_v02,
                prev_cell(fake_score_v02),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003E6448),
                fake_mem_fill,
                prev_cell(fake_mem_fill),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_0014A0E0),
                fake_get_profile,
                prev_cell(fake_get_profile),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_0014A080),
                fake_get_character,
                prev_cell(fake_get_character),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_0014DC80),
                fake_get_instance,
                prev_cell(fake_get_instance),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_0014DD58),
                fake_get_interface,
                prev_cell(fake_get_interface),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_0014AB20),
                fake_high_score_table,
                prev_cell(fake_high_score_table),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00154A58),
                fake_update_best_stats,
                prev_cell(fake_update_best_stats),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_001557E0),
                fake_can_submit_score,
                prev_cell(fake_can_submit_score),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00155420),
                fake_update_records,
                prev_cell(fake_update_records),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_0014F810),
                fake_handicap,
                prev_cell(fake_handicap),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00152398),
                fake_get_event_record,
                prev_cell(fake_get_event_record),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00147170),
                fake_get_name,
                prev_cell(fake_get_name),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_004166F4),
                fake_strcpy,
                prev_cell(fake_strcpy),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00152460),
                fake_record_char_profile,
                prev_cell(fake_record_char_profile),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_001456A0),
                fake_event_target,
                prev_cell(fake_event_target),
            );
            hook(
                addr_of_mut!(ssx3_ee::s04::OVERRIDE_001E25D8),
                fake_event_callback_a,
                prev_cell(fake_event_callback_a),
            );
            hook(
                addr_of_mut!(ssx3_ee::s04::OVERRIDE_001E1EB8),
                fake_event_callback_b,
                prev_cell(fake_event_callback_b),
            );
            hook(
                addr_of_mut!(ssx3_ee::s04::OVERRIDE_001E1550),
                fake_event_callback_c,
                prev_cell(fake_event_callback_c),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_001591E8),
                fake_on_event_result,
                prev_cell(fake_on_event_result),
            );
        });
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        put64(c, RESULT, 0);
        for i in 0..0x100 / 4 {
            put32(c, CFG + 4 * i, 0);
        }
        for i in 0..0x60 / 4 {
            put32(c, JOURNAL + 4 * i, 0);
        }
        put32(c, CFG_UNWIND, u32::MAX);
        put32(c, GATE, MAGIC);
        arm();
        r
    }

    macro_rules! pair {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                if c.pc == c.g[RA][0] as u32 {
                    let v = c.g[V0][0];
                    c.bus.write64(RESULT, v);
                }
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
                if c.pc == c.g[RA][0] as u32 {
                    let v = c.g[V0][0];
                    c.bus.write64(RESULT, v);
                }
            }
        };
    }

    // --- BEScoreInt_ctor. ----------------------------------------------------------------------
    // Branches: the vtable store before the call (the fake records the word it sees at
    // self+0xc), normal and unwound v02 returns, and the whole incoming self lane returned.

    pair!(
        old_ctor,
        new_ctor,
        ssx3_ee::s01::f_001549a8__generated,
        a_be_score_int_ctor
    );

    #[test]
    fn be_score_int_ctor_boundary() {
        fakes::boundary(old_ctor, new_ctor, 24, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_CTOR);
            fill(c, &mut r, FIX + 0x2000, 0x400 / 4);
            let low = FIX + 0x2000 + 8 * (seed % 16);
            c.g[A0][0] = high_bits(&mut r, seed) | low as u64;
            put64(c, CFG_PROFILE, full64(&mut r));
            put32(c, CFG_UNWIND, if seed % 7 == 3 { 0 } else { u32::MAX });
        });
    }

    // --- BEScoreInt_v02. -----------------------------------------------------------------------
    // Branches: the four field stores, the MEM_fill call with its whole sign-extended
    // self+0x20 pointer, normal and unwound returns, the two rank stores (self+0x17c and
    // self+0xcc), and final v0 all ones.

    pair!(
        old_v02,
        new_v02,
        ssx3_ee::s01::f_001549e8__generated,
        a_be_score_int_v02
    );

    #[test]
    fn be_score_int_v02_boundary() {
        fakes::boundary(old_v02, new_v02, 24, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_V02);
            fill(c, &mut r, FIX + 0x2000, 0x1000 / 4);
            let low = FIX + 0x2000 + 8 * (seed % 16) * 4;
            c.g[A0][0] = high_bits(&mut r, seed) | low as u64;
            put32(c, CFG_UNWIND, if seed % 5 == 2 { 0 } else { u32::MAX });
        });
    }

    // --- BEScoreInt_UpdateBestStats. -----------------------------------------------------------
    // Branches: RACE_B49 nonzero (returns 0x530000), profile out of signed-64 range (returns
    // 0), in-range profile (calls UpdateRecords with both -1 lanes), and unwinds at the
    // profile lookup and at UpdateRecords; the whole callee v0 is returned.

    pair!(
        old_update_best_stats,
        new_update_best_stats,
        ssx3_ee::s01::f_00154a58__generated,
        a_be_score_int_update_best_stats
    );

    #[test]
    fn be_score_int_update_best_stats_boundary() {
        const PROFILES: [u64; 8] = [
            0,
            1,
            2,
            3,
            u64::MAX,
            0x0000_0001_0000_0000,
            0xffff_ffff_0000_0000,
            0x8000_0000_0000_0000,
        ];
        fakes::boundary(
            old_update_best_stats,
            new_update_best_stats,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_UPDATE_BEST_STATS);
                let flag = match seed % 5 {
                    0 => 0,
                    1 => 1,
                    2 => 0xff,
                    _ => (r.next_u32() & 0xff) as u8,
                };
                put8(c, RACE_SETTINGS.wrapping_add(RACE_B49), flag);
                put64(
                    c,
                    CFG_PROFILE,
                    PROFILES[(seed as usize / 5) % PROFILES.len()],
                );
                put64(c, CFG_UPDATE_RECORDS_V0, full64(&mut r));
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = full64(&mut r);
                put32(
                    c,
                    CFG_UNWIND,
                    match seed % 9 {
                        4 => 0,
                        5 => 1,
                        _ => u32::MAX,
                    },
                );
            },
        );
    }

    // --- BEScoreInt_GetHighScoreFor. -----------------------------------------------------------
    // Branches: absent table (returns 0), present table read at table + i*0x14 (values with
    // bit 31 set sign-extend), whole a/b lanes forwarded to the lookup, and unwinds.

    pair!(
        old_get_high_score_for,
        new_get_high_score_for,
        ssx3_ee::s01::f_001550e8__generated,
        a_be_score_int_get_high_score_for
    );

    #[test]
    fn be_score_int_get_high_score_for_boundary() {
        fakes::boundary(
            old_get_high_score_for,
            new_get_high_score_for,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_GET_HIGH_SCORE_FOR);
                fill(c, &mut r, TABLE - 0x40, 0x240 / 4);
                put64(c, CFG_TABLE, high_bits(&mut r, seed + 1) | (TABLE as u64));
                if seed % 6 == 0 {
                    put64(c, CFG_TABLE, 0);
                }
                let index = match seed % 5 {
                    0 => 0,
                    1 => 4,
                    2 => 7,
                    3 => u32::MAX,
                    _ => r.next_u32() & 0x0f,
                };
                c.g[A1][0] = high_bits(&mut r, seed + 2) | index as u64;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
                put32(c, CFG_UNWIND, if seed % 8 == 3 { 0 } else { u32::MAX });
            },
        );
    }

    // --- BEScoreInt_GetHighScore. --------------------------------------------------------------
    // Branches: the three calls (GetInstance/GetInterface/GetHighScoreTable), absent table
    // (returns 0) and present table with signed values, sign-extended event/mode lanes, whole
    // index low word, and unwinds at each call.

    pair!(
        old_get_high_score,
        new_get_high_score,
        ssx3_ee::s01::f_00155130__generated,
        a_be_score_int_get_high_score
    );

    #[test]
    fn be_score_int_get_high_score_boundary() {
        fakes::boundary(old_get_high_score, new_get_high_score, 72, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_GET_HIGH_SCORE);
            fill(c, &mut r, TABLE - 0x40, 0x240 / 4);
            put32(c, RACE_SETTINGS.wrapping_add(RACE_EVENT), r.next_u32());
            put8(c, RACE_GLOBAL.wrapping_add(RACE_MODE), r.next_u32() as u8);
            put8(
                c,
                RACE_GLOBAL.wrapping_add(RACE_MODE),
                (seed % 7) as u8 * 37,
            );
            put64(c, CFG_INSTANCE, full64(&mut r));
            put64(c, CFG_IFACE0, full64(&mut r));
            let table_cfg = if seed % 4 == 0 {
                0
            } else if seed % 4 == 1 {
                high_bits(&mut r, seed + 3) | TABLE as u64
            } else {
                TABLE as u64
            };
            put64(c, CFG_TABLE, table_cfg);
            let index = match seed % 4 {
                0 => 0,
                1 => 4,
                2 => u32::MAX,
                _ => r.next_u32() & 0x0f,
            };
            c.g[A1][0] = high_bits(&mut r, seed + 4) | index as u64;
            put32(
                c,
                CFG_UNWIND,
                match seed % 12 {
                    9 => 0,
                    10 => 1,
                    11 => 2,
                    _ => u32::MAX,
                },
            );
        });
    }

    // --- BEScoreInt_GetHighScoreOwner. ---------------------------------------------------------
    // Branches: absent table (default pointer loaded whole from gp-0x1eac, including bit 31),
    // present table computing 0x530990 + idx*0x88 (signed index word, low-word multiply),
    // event/mode sign-extended lanes, and unwinds at each call.

    pair!(
        old_get_high_score_owner,
        new_get_high_score_owner,
        ssx3_ee::s01::f_00155190__generated,
        a_be_score_int_get_high_score_owner
    );

    #[test]
    fn be_score_int_get_high_score_owner_boundary() {
        fakes::boundary(
            old_get_high_score_owner,
            new_get_high_score_owner,
            72,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_GET_HIGH_SCORE_OWNER);
                fill(c, &mut r, TABLE - 0x40, 0x240 / 4);
                put32(c, RACE_SETTINGS.wrapping_add(RACE_EVENT), r.next_u32());
                put8(
                    c,
                    RACE_GLOBAL.wrapping_add(RACE_MODE),
                    (seed % 7) as u8 * 37,
                );
                put32(c, GAME_GP.wrapping_sub(GP_DEFAULT_NAME), r.next_u32());
                put64(c, CFG_INSTANCE, full64(&mut r));
                put64(c, CFG_IFACE0, full64(&mut r));
                put64(
                    c,
                    CFG_TABLE,
                    if seed % 4 == 0 {
                        0
                    } else {
                        high_bits(&mut r, seed + 2) | TABLE as u64
                    },
                );
                let index = match seed % 4 {
                    0 => 0,
                    1 => 4,
                    2 => u32::MAX,
                    _ => r.next_u32() & 0x0f,
                };
                c.g[A1][0] = high_bits(&mut r, seed + 4) | index as u64;
                put32(
                    c,
                    CFG_UNWIND,
                    match seed % 12 {
                        9 => 0,
                        10 => 1,
                        11 => 2,
                        _ => u32::MAX,
                    },
                );
            },
        );
    }

    // --- BEScoreInt_GetHighScoreName. ---------------------------------------------------------
    // Branches: absent table (default pointer from gp-0x1eac), present table address
    // table + i*0x14 + 8, sign-extended event/mode lanes, and unwinds at each call.

    pair!(
        old_get_high_score_name,
        new_get_high_score_name,
        ssx3_ee::s01::f_00155208__generated,
        a_be_score_int_get_high_score_name
    );

    #[test]
    fn be_score_int_get_high_score_name_boundary() {
        fakes::boundary(
            old_get_high_score_name,
            new_get_high_score_name,
            72,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_GET_HIGH_SCORE_NAME);
                fill(c, &mut r, TABLE - 0x40, 0x240 / 4);
                put32(c, RACE_SETTINGS.wrapping_add(RACE_EVENT), r.next_u32());
                put8(
                    c,
                    RACE_GLOBAL.wrapping_add(RACE_MODE),
                    (seed % 7) as u8 * 37,
                );
                put32(c, GAME_GP.wrapping_sub(GP_DEFAULT_NAME), r.next_u32());
                put64(c, CFG_INSTANCE, full64(&mut r));
                put64(c, CFG_IFACE0, full64(&mut r));
                put64(
                    c,
                    CFG_TABLE,
                    if seed % 4 == 0 {
                        0
                    } else {
                        high_bits(&mut r, seed + 2) | TABLE as u64
                    },
                );
                let index = match seed % 4 {
                    0 => 0,
                    1 => 4,
                    2 => u32::MAX,
                    _ => r.next_u32() & 0x0f,
                };
                c.g[A1][0] = high_bits(&mut r, seed + 4) | index as u64;
                put32(
                    c,
                    CFG_UNWIND,
                    match seed % 12 {
                        9 => 0,
                        10 => 1,
                        11 => 2,
                        _ => u32::MAX,
                    },
                );
            },
        );
    }

    // --- BEScoreInt_GetPlayerResult. -----------------------------------------------------------
    // Leaf (no guest calls; boundary_mapped with the kernel map and no skipped ranges).
    // Branches: none. Wrapping player stride 0xb0 + 0x20 + self, high words ignored, sign-
    // extended 32-bit return.

    pair!(
        old_get_player_result,
        new_get_player_result,
        ssx3_ee::s01::f_00155270__generated,
        a_be_score_int_get_player_result
    );

    #[test]
    fn be_score_int_get_player_result_boundary() {
        fakes::boundary_mapped(
            old_get_player_result,
            new_get_player_result,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_GET_PLAYER_RESULT);
                c.g[A0][0] = full64(&mut r);
                let player = match seed % 5 {
                    0 => 0,
                    1 => 1,
                    2 => u32::MAX,
                    3 => 0x6000_0000u32,
                    _ => r.next_u32(),
                };
                c.g[A1][0] = ((r.next_u32() as u64) << 32) | player as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- BEScoreInt_GetBestRecords. ------------------------------------------------------------
    // Leaf (no guest calls; boundary_mapped with the kernel map and no skipped ranges).
    // Branches: none. Wrapping rider/character strides and base+0xde4, high words ignored,
    // sign-extended return.

    pair!(
        old_get_best_records,
        new_get_best_records,
        ssx3_ee::s01::f_00155288__generated,
        a_be_score_int_get_best_records
    );

    #[test]
    fn be_score_int_get_best_records_boundary() {
        fakes::boundary_mapped(
            old_get_best_records,
            new_get_best_records,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_GET_BEST_RECORDS);
                c.g[A0][0] = full64(&mut r);
                let rider = match seed % 5 {
                    0 => 0,
                    1 => 1,
                    2 => 2,
                    3 => u32::MAX,
                    _ => r.next_u32(),
                };
                let character = match (seed / 5) % 4 {
                    0 => 0,
                    1 => 1,
                    2 => u32::MAX,
                    _ => r.next_u32(),
                };
                c.g[A1][0] = ((r.next_u32() as u64) << 32) | rider as u64;
                c.g[A2][0] = ((r.next_u32() as u64) << 32) | character as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- BEScoreInt_PlaceToMedal. --------------------------------------------------------------
    // Leaf (no guest calls; boundary_mapped with the kernel map and no skipped ranges).
    // Branches: place 1 -> 2, place 2 -> 3, place 0 -> 1, negative/other low values -> -1,
    // high-word-only values and whole signed-64 comparison arms -> -1.

    pair!(
        old_place_to_medal,
        new_place_to_medal,
        ssx3_ee::s01::f_00155328__generated,
        a_be_score_int_place_to_medal
    );

    #[test]
    fn be_score_int_place_to_medal_boundary() {
        const PLACES: [u64; 12] = [
            0,
            1,
            2,
            3,
            4,
            u64::MAX,
            u64::MAX - 1,
            0x0000_0001_0000_0000,
            0x0000_0001_0000_0001,
            0x0000_0001_0000_0002,
            0x8000_0000_0000_0000,
            0xffff_ffff_0000_0001,
        ];
        fakes::boundary_mapped(
            old_place_to_medal,
            new_place_to_medal,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_PLACE_TO_MEDAL);
                let place = PLACES[(seed / 3) as usize % PLACES.len()];
                c.g[A1][0] = place;
                c.g[A0][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- BEScoreInt_UpdateRecordLevel. ---------------------------------------------------------
    // Leaf (no guest calls; boundary_mapped with the kernel map and no skipped ranges).
    // Branches: each highlighted level 0..3, every loop arm i=2,1,0, negative threshold sign
    // extension, whole signed-64 score compare including high-word-only values, cur < level
    // true/false with signed byte cur, store vs no store, and the live v0 = self+idx.

    pair!(
        old_update_record_level,
        new_update_record_level,
        ssx3_ee::s01::f_00155390__generated,
        a_bescore_int_update_record_level
    );

    #[test]
    fn bescore_int_update_record_level_boundary() {
        const SCORES: [u64; 8] = [
            0,
            1,
            50,
            100,
            0xffff_ffff_ffff_ffff,
            0xffff_ffff_0000_0000,
            0x0000_0001_0000_0000,
            0x8000_0000_0000_0000,
        ];
        const CURS: [u8; 8] = [0, 1, 2, 3, 4, 127, 128, 0xff];
        fakes::boundary_mapped(
            old_update_record_level,
            new_update_record_level,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_UPDATE_RECORD_LEVEL);
                let self_lo = FIX + 0x2000;
                let idx = (seed % 4) as u32;
                fill(c, &mut r, self_lo, 0x1000 / 4);
                // thresholds: one negative, one zero, one positive pattern per seed.
                let th = [-3i16, 0i16, 40i16, 120i16, i16::MIN, i16::MAX];
                let row = HIGHLIGHT_LEVELS.wrapping_add(idx.wrapping_mul(HIGHLIGHT_ROW_STRIDE));
                for i in 0..3u32 {
                    let v = th[((seed as usize) + i as usize * 2) % th.len()];
                    c.bus.write16(row.wrapping_add(i * 2), v as u16);
                }
                let at = self_lo.wrapping_add(idx).wrapping_add(HIGHLIGHT_OFFSET);
                put8(c, at, CURS[(seed as usize / 3) % CURS.len()]);
                c.g[A0][0] = high_bits(&mut r, seed) | self_lo as u64;
                c.g[A1][0] = high_bits(&mut r, seed + 1) | idx as u64;
                let score = if seed % 5 == 4 {
                    SCORES[(seed as usize / 5) % SCORES.len()]
                } else {
                    let base = (seed % 130) as u64;
                    if seed % 11 == 0 {
                        base | 0xffff_ffff_0000_0000
                    } else {
                        base
                    }
                };
                c.g[A2][0] = score;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- BEScoreInt_CanSubmitScore. ------------------------------------------------------------
    // Branches: riders whole-signed >= 2 (returns 0), riders < 2 with handicap set (returns
    // 0), no handicap then numHumans < 2 (returns 1) or >= 2 with second handicap lookup
    // returning its whole v0 ^ 1, and unwinds at each of the up-to-four calls.

    pair!(
        old_can_submit_score,
        new_can_submit_score,
        ssx3_ee::s01::f_001557e0__generated,
        a_be_score_int_can_submit_score
    );

    #[test]
    fn be_score_int_can_submit_score_boundary() {
        const RIDERS: [u64; 7] = [
            0,
            1,
            u64::MAX,
            0xffff_ffff_0000_0000,
            2,
            3,
            0x0000_0001_0000_0000,
        ];
        fakes::boundary(
            old_can_submit_score,
            new_can_submit_score,
            72,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_CAN_SUBMIT_SCORE);
                c.g[A1][0] = RIDERS[(seed as usize / 4) % RIDERS.len()];
                c.g[A0][0] = full64(&mut r);
                let humans = match seed % 5 {
                    0 => 0u32,
                    1 => 1,
                    2 => 2,
                    3 => 0x8000_0000,
                    _ => r.next_u32(),
                };
                put32(c, RACE_GLOBAL.wrapping_add(RACE_NUM_HUMANS), humans);
                let h1 = match seed % 4 {
                    0 => 0,
                    1 => 1,
                    2 => 0x0000_0001_0000_0000,
                    _ => full64(&mut r),
                };
                let h2 = match seed % 5 {
                    0 => 0,
                    1 => 1,
                    2 => 0x0000_0001_0000_0000,
                    3 => 0xffff_ffff_ffff_ffff,
                    _ => full64(&mut r),
                };
                put64(c, CFG_HANDICAP1, h1);
                put64(c, CFG_HANDICAP2, h2);
                put64(c, CFG_INSTANCE, full64(&mut r));
                put64(c, CFG_IFACE0, full64(&mut r));
                put32(c, CFG_HANDICAP_CALLS, 0);
                put32(
                    c,
                    CFG_UNWIND,
                    match seed % 12 {
                        8 => 0,
                        9 => 1,
                        10 => 2,
                        11 => 3,
                        _ => u32::MAX,
                    },
                );
            },
        );
    }

    // --- BEScoreInt_GetEventBestPlace. ---------------------------------------------------------
    // Branches: RACE_B49 nonzero (returns -1), profile unsigned-64 >= 3 including negative
    // and high-word values (returns -1), absent event record (returns -1), present record
    // byte +1 positive/negative (sign-extended), whole event/place lanes forwarded, and
    // unwinds at each call.

    pair!(
        old_get_event_best_place,
        new_get_event_best_place,
        ssx3_ee::s01::f_001558f8__generated,
        a_bescore_int_get_event_best_place
    );

    #[test]
    fn bescore_int_get_event_best_place_boundary() {
        const PROFILES: [u64; 8] = [
            0,
            1,
            2,
            3,
            u64::MAX,
            0x8000_0000_0000_0000,
            0x0000_0001_0000_0000,
            0x0000_0001_0000_0001,
        ];
        fakes::boundary(
            old_get_event_best_place,
            new_get_event_best_place,
            72,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_GET_EVENT_BEST_PLACE);
                fill(c, &mut r, RECORD, 0x100 / 4);
                put8(
                    c,
                    RECORD + 1,
                    match seed % 5 {
                        0 => 0,
                        1 => 1,
                        2 => 127,
                        3 => 128,
                        _ => 0xff,
                    },
                );
                put8(
                    c,
                    RACE_SETTINGS.wrapping_add(RACE_B49),
                    if seed % 6 == 0 { 1 } else { 0 },
                );
                put64(
                    c,
                    CFG_PROFILE,
                    PROFILES[(seed as usize / 6) % PROFILES.len()],
                );
                put64(c, CFG_CHAR, full64(&mut r));
                put64(
                    c,
                    CFG_EVENT_RECORD,
                    if seed % 4 == 1 {
                        0
                    } else {
                        high_bits(&mut r, seed + 2) | RECORD as u64
                    },
                );
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
                put32(
                    c,
                    CFG_UNWIND,
                    match seed % 12 {
                        9 => 0,
                        10 => 1,
                        11 => 2,
                        _ => u32::MAX,
                    },
                );
            },
        );
    }

    // --- BEScoreInt_SubmitRaceResult. ----------------------------------------------------------
    // Branches: profile out of signed-64 range (returns 0); aligned and unaligned 0xac-byte
    // stats copy including the 12-byte tail; RACE_B48 0/5 timed scaling (negative whole-register
    // unsigned conversion arm and nonnegative arm) and other values untimed; CanSubmitScore
    // zero (skip table) and nonzero; high-score table absent and present; timed/untimed compare
    // directions; insert at each top-5 index 0..4 (shift loops of 4..1 entries, and i==4 skip),
    // all-better loop exit, equality insert, whole-register unsigned value/score comparison;
    // name lookup and strcpy; rank[profile] store; numHumans <2 skip, other rank < i skip,
    // bump to <5 and bump to 5 -> -1; event id 0x16 -> 0; UpdateRecords with (-1,score) and
    // (score,-1); final RACE_B49 nonzero (returns 0x5305b0) and zero (calls
    // BE_RecordCharProfileEventScore, stores its low word in bNewHighScore and returns its
    // whole v0); unwinds at calls 0..11.

    pair!(
        old_submit_race_result,
        new_submit_race_result,
        ssx3_ee::s01::f_00154ab8__generated,
        a_be_score_int_submit_race_result
    );

    #[test]
    fn be_score_int_submit_race_result_boundary() {
        fakes::boundary(
            old_submit_race_result,
            new_submit_race_result,
            240,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_SUBMIT_RACE_RESULT);
                put32(c, GAME_GP.wrapping_sub(0x6dec), tick::STEP_60);
                fill(c, &mut r, SELF, 0x400 / 4);
                fill(c, &mut r, STATS, 0x200 / 4);
                fill(c, &mut r, TABLE - 0x40, 0x400 / 4);
                fill(c, &mut r, NAME, 0x100 / 4);

                let self_lo = SELF;
                let stats_lo = if seed % 3 == 0 { STATS + 4 } else { STATS };
                let profile = match seed % 9 {
                    0 => 2u64,
                    1 => 3,
                    2 => u64::MAX,
                    3 => 0x0000_0001_0000_0000,
                    4 => 1,
                    5 => 0xffff_ffff_0000_0000,
                    _ => 0,
                };
                put64(c, CFG_PROFILE, profile);

                let char_id = match seed % 4 {
                    0 => 0u64,
                    1 => 1,
                    2 => 2,
                    _ => 0x0000_0001_0000_0000,
                };
                put64(c, CFG_CHAR, char_id | high_bits(&mut r, seed + 1));

                let b48 = match seed % 6 {
                    0 => 0u8,
                    1 => 5,
                    2 => 1,
                    3 => 4,
                    4 => 0x85,
                    _ => (r.next_u32() & 0xff) as u8,
                };
                put8(c, RACE_SETTINGS.wrapping_add(RACE_B48), b48);
                let timed = b48 == 0 || b48 == 5;
                put8(
                    c,
                    RACE_SETTINGS.wrapping_add(RACE_B49),
                    if seed % 11 == 10 { 1 } else { 0 },
                );

                let event_index = (seed % 4) as u32;
                put32(c, RACE_SETTINGS.wrapping_add(RACE_EVENT), event_index);
                let ev_word = if seed % 7 == 0 {
                    0x16u32
                } else {
                    match seed % 5 {
                        0 => 0,
                        1 => 1,
                        2 => 0x8000_0002,
                        _ => r.next_u32(),
                    }
                };
                put32(
                    c,
                    EVENT_TABLE + event_index * EVENT_STRIDE + EVENT_ID,
                    ev_word,
                );

                let mode = match seed % 6 {
                    0 => 0u8,
                    1 => 4,
                    2 => 5,
                    3 => 0x80,
                    _ => (r.next_u32() & 0xff) as u8,
                };
                put8(c, RACE_GLOBAL.wrapping_add(RACE_MODE), mode);

                // Controlled score for table insertion on most seeds; arbitrary/negative whole
                // values for the timed unsigned conversion and unsigned comparison arms.
                let score = if seed % 5 == 4 {
                    match (seed / 5) % 4 {
                        0 => 0xffff_ffff_ffff_ffffu64,
                        1 => 0x8000_0005u64,
                        2 => 0x0000_0001_0000_0000u64,
                        _ => full64(&mut r),
                    }
                } else {
                    (600 + (seed as u64 % 1200)) as u64
                };
                let score_cur = if timed {
                    scale_timed_score(score, f32::from_bits(tick::STEP_60))
                } else {
                    score
                };

                // Table entries: force insertion at i = 0..4, or all-better (5), except arbitrary
                // score seeds where the random table is left alone.
                let table_lo = TABLE;
                let ins = (seed as usize / 10) % 6;
                if score < 0x8000_0000 {
                    for i in 0..5u32 {
                        let entry = table_lo + i * HIGH_SCORE_STRIDE;
                        let better = if timed {
                            // existing lower value is better
                            (i as usize) < ins
                        } else {
                            (i as usize) < ins
                        };
                        let value: u32 = if better {
                            if timed {
                                (score_cur as u32).wrapping_sub(1 + i)
                            } else {
                                (score_cur as u32).wrapping_add(1 + i)
                            }
                        } else if ins < 5 {
                            if timed {
                                (score_cur as u32).wrapping_add(1 + i)
                            } else {
                                (score_cur as u32).wrapping_sub(1 + i)
                            }
                        } else {
                            if timed {
                                (score_cur as u32).wrapping_sub(1 + i)
                            } else {
                                (score_cur as u32).wrapping_add(1 + i)
                            }
                        };
                        put32(c, entry + HIGH_SCORE_VALUE, value);
                    }
                }

                // Ranks of the other profile for the bump branch.
                let other_rank: u32 = match seed % 5 {
                    0 => u32::MAX,
                    1 => (ins as u32).wrapping_sub(1),
                    2 => ins as u32,
                    3 => 4,
                    _ => r.next_u32(),
                };
                put32(
                    c,
                    self_lo
                        .wrapping_add(SCORE_NEW_TRACK_INDEX)
                        .wrapping_add(1u32.wrapping_sub(profile as u32).wrapping_mul(4)),
                    other_rank,
                );
                let humans = match seed % 4 {
                    0 => 0u32,
                    1 => 1,
                    2 => 2,
                    _ => 3,
                };
                put32(c, RACE_GLOBAL.wrapping_add(RACE_NUM_HUMANS), humans);

                // Fakes configuration.
                put64(c, CFG_INSTANCE, full64(&mut r));
                put64(c, CFG_IFACE0, full64(&mut r));
                put64(c, CFG_IFACE1, full64(&mut r));
                put64(
                    c,
                    CFG_CAN_SUBMIT,
                    match seed % 4 {
                        0 => 0,
                        1 => 1,
                        2 => 0x0000_0001_0000_0000,
                        _ => full64(&mut r),
                    },
                );
                put64(
                    c,
                    CFG_TABLE,
                    match seed % 5 {
                        0 => 0,
                        1 => 0x0000_0001_0000_0000 | table_lo as u64,
                        _ => high_bits(&mut r, seed + 3) | table_lo as u64,
                    },
                );
                put64(c, CFG_UPDATE_BEST_V0, full64(&mut r));
                put64(c, CFG_UPDATE_RECORDS_V0, full64(&mut r));
                put64(c, CFG_RECORD_V0, full64(&mut r));
                put64(c, CFG_NAME_PTR, high_bits(&mut r, seed + 4) | NAME as u64);
                let slen = 3 + (seed % 5) as u32;
                for i in 0..slen {
                    put8(c, NAME + i, b'a' + (seed as u8).wrapping_add(i as u8) % 26);
                }
                put8(c, NAME + slen, 0);

                c.g[A0][0] = high_bits(&mut r, seed) | self_lo as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = high_bits(&mut r, seed + 5) | stats_lo as u64;
                c.g[A3][0] = score;
                put32(
                    c,
                    CFG_UNWIND,
                    if seed % 12 == 11 {
                        ((seed / 12) % 12) as u32
                    } else {
                        u32::MAX
                    },
                );
            },
        );
    }

    /// A race time is recorded in seconds at every rate, a score as it is.
    #[test]
    fn be_score_int_submit_race_result_records_seconds_at_every_rate() {
        const SCORE_EVENT: u8 = 1;
        let run = |event_type: u8, score: u32, hz: u32| {
            let mut c = crate::difftest::fresh();
            prepare(&mut c, 0, ENTRY_SUBMIT_RACE_RESULT);
            put64(&mut c, CFG_CAN_SUBMIT, 1);
            put64(&mut c, CFG_TABLE, TABLE as u64);
            put64(&mut c, CFG_NAME_PTR, NAME as u64);
            put8(&mut c, RACE_SETTINGS + RACE_B48, event_type);
            put8(&mut c, RACE_SETTINGS + RACE_B49, 0);
            // A board that any time and any score gets onto as number one.
            let last = if event_type == SCORE_EVENT { 0 } else { 6001 };
            for i in 0..HIGH_SCORE_COUNT as u32 {
                put32(
                    &mut c,
                    TABLE + i * HIGH_SCORE_STRIDE + HIGH_SCORE_VALUE,
                    last,
                );
            }
            tick::set_for_test(&mut c, hz);
            be_score_int_submit_race_result(&mut c, SELF as u64, 0, STATS as u64, score as u64)
                .unwrap();
            // The board's first entry, and the career's value (the last call's fourth argument).
            (c.bus.read32(TABLE + HIGH_SCORE_VALUE), c.g[A3][0] as u32)
        };
        for hz in [60u32, 120, 240] {
            for event_type in [0u8, 5] {
                for (seconds, part) in [(62, 0), (62, 59), (175, 1)] {
                    let ticks = (seconds * 60 + part) * (hz / 60);
                    let got = run(event_type, ticks, hz);
                    assert_eq!(got, (seconds, seconds), "{ticks} ticks at {hz} Hz");
                }
            }
            // A rider who is out: 6000 s in ticks. At 240 Hz a finish can have the count that this
            // is at 60 Hz: 25:00.
            assert_eq!(run(0, 6000 * hz, hz), (6000, 6000), "{hz} Hz");
            let same = 360_000 / hz;
            assert_eq!(run(0, 360_000, hz), (same, same), "{hz} Hz");
            assert_eq!(run(SCORE_EVENT, 7612, hz), (7612, 7612), "{hz} Hz");
        }
    }

    // --- BEScoreInt_SubmitPlacement. -----------------------------------------------------------
    // Branches: profile out of signed-64 range (returns 0xb0); result stored at
    // self+profile*0xb0+0xcc; mode 4/5 override (result zero -> medal 1, nonzero -> -1) and
    // other modes using PlaceToMedal (whole 64-bit rank compare); event id 0x16 -> 0;
    // RACE_B49 nonzero skips callback A, zero calls it (mode/event/result whole); medal -1
    // early return; callback B with RACE_B49 clear, its flag re-read (mutation skips C) and
    // mode 4/5 skipping callback C; reward GetInterface(0xd); RACE_B49 nonzero after reward
    // returns the sign-extended byte; RACE_B48 == 4 returns its byte; record target -1 and
    // non--1 with timed (mode 0/4, best*rate wrapping compare) and score>=best arms, both medal
    // outcomes; OnEventResult six-lane call including t0/t1 journal; unwinds at calls 0..9.

    pair!(
        old_submit_placement,
        new_submit_placement,
        ssx3_ee::s01::f_00154ee8__generated,
        a_be_score_int_submit_placement
    );

    #[test]
    fn be_score_int_submit_placement_boundary() {
        const PROFILES: [u64; 8] = [
            0,
            1,
            2,
            3,
            u64::MAX,
            0x0000_0001_0000_0000,
            0xffff_ffff_0000_0000,
            0x8000_0000_0000_0000,
        ];
        const RESULTS: [u64; 10] = [
            0,
            1,
            2,
            3,
            5,
            u64::MAX,
            0x0000_0001_0000_0000,
            0x0000_0001_0000_0001,
            0x0000_0001_0000_0002,
            0x8000_0000_0000_0000,
        ];
        fakes::boundary(
            old_submit_placement,
            new_submit_placement,
            240,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_SUBMIT_PLACEMENT);
                fill(c, &mut r, SELF, 0x400 / 4);
                let self_lo = SELF;
                let profile = PROFILES[(seed as usize / 5) % PROFILES.len()];
                put64(c, CFG_PROFILE, profile);
                put64(c, CFG_CHAR, full64(&mut r));
                put64(c, CFG_INSTANCE, full64(&mut r));
                put64(c, CFG_IFACE0, full64(&mut r));
                put64(c, CFG_IFACE_D, full64(&mut r));
                put64(
                    c,
                    CFG_EVENT_TARGET,
                    match seed % 5 {
                        0 => u64::MAX,
                        1 => 0,
                        2 => 4,
                        3 => 0x0000_0001_0000_0000,
                        _ => full64(&mut r),
                    },
                );
                put64(c, CFG_REWARD_V0, full64(&mut r));
                put32(c, CFG_MUTATE_FLAG, if seed % 13 == 12 { 0xff } else { 0 });

                let event_index = (seed % 4) as u32;
                put32(c, RACE_SETTINGS.wrapping_add(RACE_EVENT), event_index);
                let ev_word = if seed % 6 == 0 {
                    0x16u32
                } else {
                    match seed % 4 {
                        0 => 0,
                        1 => 1,
                        2 => 0x8000_0002,
                        _ => r.next_u32(),
                    }
                };
                put32(
                    c,
                    EVENT_TABLE + event_index * EVENT_STRIDE + EVENT_ID,
                    ev_word,
                );
                let mode = match seed % 7 {
                    0 => 0u8,
                    1 => 4,
                    2 => 5,
                    3 => 6,
                    4 => 0x80,
                    5 => 0xff,
                    _ => (r.next_u32() & 0xff) as u8,
                };
                put8(c, RACE_GLOBAL.wrapping_add(RACE_MODE), mode);
                put8(
                    c,
                    RACE_SETTINGS.wrapping_add(RACE_B48),
                    match seed % 5 {
                        0 => 4,
                        1 => 0,
                        2 => 5,
                        3 => 0x80,
                        _ => (r.next_u32() & 0xff) as u8,
                    },
                );
                put8(
                    c,
                    RACE_SETTINGS.wrapping_add(RACE_B49),
                    match seed % 6 {
                        0 => 1,
                        1 => 0xff,
                        _ => 0,
                    },
                );
                let result = RESULTS[(seed as usize / 7) % RESULTS.len()];
                let score = match seed % 4 {
                    0 => (seed as u64) * 100,
                    1 => 0xffff_ffff_ffff_ffff,
                    2 => 0x0000_0001_0000_0000,
                    _ => full64(&mut r),
                };
                c.g[A0][0] = high_bits(&mut r, seed) | self_lo as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = result;
                c.g[A3][0] = score;
                put32(
                    c,
                    CFG_UNWIND,
                    if seed % 12 == 11 {
                        ((seed / 12) % 10) as u32
                    } else {
                        u32::MAX
                    },
                );
            },
        );
    }

    /// The best medal goes to a time up to the target, in seconds, at every rate.
    #[test]
    fn be_score_int_submit_placement_race_target_follows_the_rate() {
        const TARGET: u32 = 100;
        let medal = |mode: u8, score: u32, hz: u32| {
            let mut c = crate::difftest::fresh();
            prepare(&mut c, 0, ENTRY_SUBMIT_PLACEMENT);
            put64(&mut c, CFG_EVENT_TARGET, TARGET as u64);
            put8(&mut c, RACE_GLOBAL + RACE_MODE, mode);
            put8(&mut c, RACE_SETTINGS + RACE_B49, 0);
            tick::set_for_test(&mut c, hz);
            be_score_int_submit_placement(&mut c, SELF as u64, 0, 0, score as u64).unwrap();
            c.bus.read32(JOURNAL + 8 * 5)
        };
        for hz in [60u32, 120, 240] {
            for mode in [0u8, 4] {
                assert_eq!(medal(mode, TARGET * hz, hz), 0, "mode {mode}, {hz} Hz");
                assert_eq!(medal(mode, TARGET * hz + 1, hz), 1, "mode {mode}, {hz} Hz");
            }
            // A score event: the target is a score.
            assert_eq!(medal(1, TARGET, hz), 0, "{hz} Hz");
            assert_eq!(medal(1, TARGET - 1, hz), 1, "{hz} Hz");
        }
    }

    // --- BEScoreInt_GetRecordLevel. ------------------------------------------------------------
    // Branches: the BE_GetRiderCharacter(0) lookup, highlight byte at
    // 0x4a6ca8 + character*0xf88 + idx + 0xbb8 returned sign-extended, high bits ignored, and
    // unwind at the lookup.

    pair!(
        old_get_record_level,
        new_get_record_level,
        ssx3_ee::s01::f_001552b0__generated,
        a_be_score_int_get_record_level
    );

    #[test]
    fn be_score_int_get_record_level_boundary() {
        fakes::boundary(
            old_get_record_level,
            new_get_record_level,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_GET_RECORD_LEVEL);
                let character = (seed % 3) as u64;
                put64(c, CFG_CHAR, high_bits(&mut r, seed) | character);
                let index = match seed % 4 {
                    0 => 0u32,
                    1 => 1,
                    2 => 7,
                    _ => r.next_u32() & 0xff,
                };
                let at = PROFILE_TABLE
                    .wrapping_add((character as u32).wrapping_mul(CHARACTER_STRIDE))
                    .wrapping_add(index)
                    .wrapping_add(HIGHLIGHT_OFFSET);
                put8(
                    c,
                    at,
                    match seed % 5 {
                        0 => 0,
                        1 => 1,
                        2 => 127,
                        3 => 128,
                        _ => 0xff,
                    },
                );
                c.g[A1][0] = high_bits(&mut r, seed + 1) | index as u64;
                c.g[A0][0] = full64(&mut r);
                put32(c, CFG_UNWIND, if seed % 8 == 3 { 0 } else { u32::MAX });
            },
        );
    }
}
