//! `beintstat` (backend), native (`docs/plans/single-loop.md`, cluster n23, list
//! `list-n23-be-beintstat-1`): the BE library teardown, the trick-score rating query, the empty
//! debug stub, the library constructor and the character-database reload.
//!
//! The BE library's singleton pointers (`gp-0x1f3c` .. `gp-0x1e8c`), its race/rider/character/
//! option/stat-default/grab-point tables and the rating threshold table at `0x0045_a2b0` stay in
//! guest RAM at their real addresses and layouts, reached through the named offsets below. Calls
//! into code that is still register-level stay `call_full` calls by address with whole 64-bit
//! argument lanes (same-unit calls included, so the call logs match the generated bodies').
//! Floats: none.
//!
//! `BELibrary_ResetPlayerProfile` (0x00149a88) hashes the default player-name key in Rust
//! (`beintoption::str_hash`), narrows the locale's UTF-16 label into a Rust `Vec`, and formats the
//! rider name with the owned printf core (`ssx3_game_sys::printf::sprintf_bytes`, the label is
//! the format, the 1-based slot its one argument) straight into the guest profile entry. No
//! `StrHash`, `UStr_ToAscii` or `sprintf` call is made. Needs `ssx3-game-sys` in this crate's
//! `Cargo.toml` (and `ssx3-game-sys/ee-reference` in its `ee-reference` feature).
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, `mult`
//! LO/HI leftovers, stale argument registers for callees that ignore them, and event back-edge
//! delivery timing (native code charges no cycles; the 60 Hz boundary fixtures never make an
//! event due). `BELibrary_ctor`'s aligned copy loop plus its 8-byte tail reproduce the old
//! 0xa28-byte block copy (the unaligned loop is unreachable with the real 8-byte-aligned bases).
//! Kernel services: none.

use crate::abi::{arg64, ret, set_ret};
use crate::beintoption::str_hash;
use crate::call::{call_ptr, Unwound, JOB_RA};
use crate::events::{deliver_event_here, event_due};
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;
use ssx3_game_sys::printf::{sprintf_bytes, Arg};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const BENEWPLAYER_IS_SHARING_CHAR_RECORD: u32 = 0x0014_77e8;
const BECHAR_GET_OVERALL_RATING: u32 = 0x0014_8950;
const BUILTIN_DELETE: u32 = 0x0031_7e50;
const BESAVE_INT_DESTROY: u32 = 0x0015_3050;
const BELIBRARY_LOAD_CHAR_DB: u32 = 0x0014_9bb8;
const BOLTS_LOAD_DB: u32 = 0x0014_c6a0;
const REWARDS_FILE_LOAD: u32 = 0x0015_ad58;
const MEMSET: u32 = 0x0041_6210;
const MEMCPY: u32 = 0x0041_605c;
const FILE_LOAD: u32 = 0x003e_18c8;
const CMEM_FREE: u32 = 0x0031_7e98;
const PROFILE_LIB_INIT: u32 = 0x0015_67b8;
const BENEWPLAYER_INT_GET_INSTANCE: u32 = 0x0014_5970;
const BECHAR_INT_GET_INSTANCE: u32 = 0x0014_7f78;
const BEBAGT_INT_GET_INSTANCE: u32 = 0x0014_f900;

// --- Guest data, constants and field offsets. -------------------------------------------------

/// `gp - 0x848`: the world singleton pointer; its `+0x8c` is the locale object.
const WORLD_GP: u32 = 0x848;
const WORLD_LOCALE: u32 = 0x8c;
/// Locale object vtable pointer at `+4`; label slot (`delta` at `+0x20`, function at `+0x24`).
const LOCALE_VTABLE: u32 = 0x4;
const LOCALE_LABEL_DELTA: u32 = 0x20;
const LOCALE_LABEL_FN: u32 = 0x24;
/// The default player-name key hashed for the label lookup (`0x0045a268`, read-only text).
const DEFAULT_PLAYER_KEY: u32 = 0x0045_a268;
/// Interface object vtable pointer at `+0xc`; reset slot (`delta` at `+0x10`, function `+0x14`).
const IFACE_VTABLE: u32 = 0xc;
const IFACE_RESET_DELTA: u32 = 0x10;
const IFACE_RESET_FN: u32 = 0x14;

/// `D_0045A2B0` (`sLevelTable_00149778`): eleven signed rating thresholds (`0x2c` bytes).
const RATING_THRESHOLDS: u32 = 0x0045_a2b0;
const RATING_LEVELS: u32 = 11;
const RATING_LEVEL_MAX: u32 = 10;

/// The thirteen `cBELibrary` singleton slots cleared by the destructor (`gp - offset`, the
/// guest globals `D_004A11B4` .. `D_004A1264`).
const D_004A11B4: u32 = 0x1f3c;
const D_004A11C0: u32 = 0x1f30;
const D_004A1208: u32 = 0x1ee8;
const D_004A11C4: u32 = 0x1f2c;
const D_004A120C: u32 = 0x1ee4;
const D_004A1210: u32 = 0x1ee0;
const D_004A1204: u32 = 0x1eec;
const D_004A1248: u32 = 0x1ea8;
const D_004A11C8: u32 = 0x1f28;
const D_004A1238: u32 = 0x1eb8;
const D_004A1214: u32 = 0x1edc;
const D_004A124C: u32 = 0x1ea4;
const D_004A1264: u32 = 0x1e8c;

/// `BELibrary_ctor`: default data block copied from `0x0043fb28` to `0x00535c18`.
const DEFAULT_BLOCK_SRC: u32 = 0x0043_fb28;
const DEFAULT_BLOCK_DST: u32 = 0x0053_5c18;
const DEFAULT_BLOCK_BODY: u32 = 0xa20;
const CTOR_COPY_LOOP: u32 = 0x0014_98e8;

/// The fourteen interface singletons created by `BELibrary_ctor`, in order.
const SINGLETON_GETTERS: [u32; 14] = [
    0x0014_48d8, // BENewRaceInt_GetInstance
    0x0014_5970, // BENewPlayerInt_GetInstance
    0x0014_edd8, // BE_GetCharDBInterface
    0x0014_7f78, // BECharInt_GetInstance
    0x0014_f250, // BEOptionInt_GetInstance
    0x0015_2638, // BESaveInt_GetInstance
    0x0014_f900, // BEBAGTInt_GetInstance
    0x0014_e0e0, // BENetworkInt_GetInstance
    0x0015_4948, // BEScoreInt_GetInstance
    0x0014_abe0, // BEBoltInt_GetInstance
    0x0015_32a0, // BEMissionInt_GetInstance
    0x0015_08d8, // BEEconInt_GetInstance
    0x0015_5a50, // BEAggressionInt_GetInstance
    0x0015_69c0, // BERewardInt_GetInstance
];

/// `BELibrary_LoadCharDB` targets and tables.
const BOLTS_DB: u32 = 0x004a_6750;
const REWARD_DB: u32 = 0x004c_3e98;
const RACE_DB: u32 = 0x0053_05b0;
const RACE_DB_CLEAR: u32 = 0x4c;
const RACE_DB_RIDER_IDS: u32 = 0x18;
const RACE_DB_COUNT: u32 = 6;
const RIDER_DB: u32 = 0x0053_5b20;
const RIDER_DB_CLEAR: u32 = 0xa8;
const RIDER_ENTRY_STRIDE: u32 = 0x1c;
const RIDER_FLAGS: u32 = 0x10;
const RIDER_CHARACTER: u32 = 0x11;
const RIDER_FLAG_BIT: u64 = 2;
const RIDER_CHARACTER_ID: u64 = 4;
const CHAR_DB_PATH: u32 = 0x0045_a2e0;
const CHAR_DB_FLAGS: u64 = 0x100;
const CHAR_DB: u32 = 0x0053_0970;
const CHAR_DB_SIZE: u64 = 0x550;
const STAT_DEFAULT: u32 = 0x0053_08d8;
const STAT_DEFAULT_STRIDE: u32 = 15;
const STAT_DEFAULT_ROWS: u32 = 10;
const STAT_DEFAULT_FIXED: u64 = 11;
const STAT_IP_CHARACTER_STATS: u32 = 0x0044_0f00;
const STAT_IP_STRIDE: u32 = 7;
const STAT_IP_ADD: u32 = 5;
const OPTION_DB: u32 = 0x0053_5898;
const OPTION_DB_CLEAR: u32 = 0x288;
const PROFILE_LIBS: u32 = 0x004a_6ca8;
const PROFILE_LIB_STRIDE: u32 = 0x9b50;
const PROFILE_LIB_COUNT: u32 = 3;
const GRAB_POINTS_DB: u32 = 0x0053_0600;
const RACE_LOOP: u32 = 0x0014_9c10;
const RIDER_LOOP: u32 = 0x0014_9c50;
const STAT_LOOP: u32 = 0x0014_9cc8;
const PROFILE_LOOP: u32 = 0x0014_9d88;

/// `D_00530600`: the grab-point score table words written by `BELibrary_LoadCharDB`
/// (`offset from 0x00530600`, value).
const GRAB_POINTS: [(u32, u32); 162] = [
    (0x0000, 0),
    (0x0070, 350),
    (0x0048, 250),
    (0x0088, 300),
    (0x008c, 400),
    (0x0004, 0),
    (0x0018, 200),
    (0x001c, 400),
    (0x0020, 200),
    (0x0024, 400),
    (0x0028, 200),
    (0x002c, 400),
    (0x0030, 200),
    (0x0034, 400),
    (0x0038, 250),
    (0x003c, 400),
    (0x0040, 250),
    (0x0044, 400),
    (0x004c, 400),
    (0x0050, 300),
    (0x0054, 400),
    (0x0058, 300),
    (0x005c, 400),
    (0x0060, 300),
    (0x0064, 400),
    (0x0068, 300),
    (0x006c, 400),
    (0x0074, 400),
    (0x0078, 300),
    (0x007c, 400),
    (0x0080, 300),
    (0x0084, 400),
    (0x0098, 200),
    (0x009c, 500),
    (0x0108, 200),
    (0x010c, 500),
    (0x00a0, 200),
    (0x00a4, 500),
    (0x00a8, 200),
    (0x00ac, 500),
    (0x00b0, 200),
    (0x00b4, 500),
    (0x00b8, 200),
    (0x00bc, 500),
    (0x00c0, 200),
    (0x00c4, 500),
    (0x00c8, 200),
    (0x00cc, 500),
    (0x00d0, 200),
    (0x00d4, 500),
    (0x00d8, 200),
    (0x00dc, 500),
    (0x00e0, 200),
    (0x00e4, 500),
    (0x00e8, 200),
    (0x00ec, 500),
    (0x00f0, 200),
    (0x00f4, 500),
    (0x00f8, 200),
    (0x00fc, 500),
    (0x0100, 200),
    (0x0104, 500),
    (0x0148, 1000),
    (0x014c, 3000),
    (0x0158, 2000),
    (0x015c, 3000),
    (0x0168, 2500),
    (0x016c, 3000),
    (0x0150, 1000),
    (0x0154, 3000),
    (0x0160, 2000),
    (0x0164, 3000),
    (0x0170, 2500),
    (0x0174, 3000),
    (0x0178, 1000),
    (0x017c, 3000),
    (0x0188, 2000),
    (0x018c, 3000),
    (0x0198, 2500),
    (0x019c, 3000),
    (0x0180, 1000),
    (0x0184, 3000),
    (0x0190, 2000),
    (0x0194, 3000),
    (0x01a0, 2500),
    (0x01a4, 3000),
    (0x01a8, 1000),
    (0x01ac, 3000),
    (0x01b8, 2000),
    (0x01bc, 3000),
    (0x01c8, 2500),
    (0x01cc, 3000),
    (0x01b0, 1000),
    (0x01b4, 3000),
    (0x01c0, 2000),
    (0x01c4, 3000),
    (0x01d0, 2500),
    (0x01d4, 3000),
    (0x0118, 1000),
    (0x011c, 3000),
    (0x0128, 2000),
    (0x012c, 3000),
    (0x01e0, 1000),
    (0x01f0, 2000),
    (0x0200, 2500),
    (0x0138, 2500),
    (0x013c, 3000),
    (0x0120, 1000),
    (0x0124, 3000),
    (0x0130, 2000),
    (0x0134, 3000),
    (0x0140, 2500),
    (0x0144, 3000),
    (0x0208, 1000),
    (0x020c, 3000),
    (0x0218, 2000),
    (0x021c, 3000),
    (0x0228, 2500),
    (0x022c, 3000),
    (0x0210, 1000),
    (0x0214, 3000),
    (0x0220, 2000),
    (0x0224, 3000),
    (0x0230, 2500),
    (0x0234, 3000),
    (0x01d8, 1000),
    (0x01dc, 3000),
    (0x01e8, 2000),
    (0x01ec, 3000),
    (0x01f8, 2500),
    (0x01fc, 3000),
    (0x01e4, 3000),
    (0x01f4, 3000),
    (0x0204, 3000),
    (0x0238, 3000),
    (0x023c, 4000),
    (0x02a4, 5000),
    (0x0280, 3000),
    (0x0284, 4000),
    (0x0240, 3000),
    (0x0244, 4000),
    (0x0248, 3000),
    (0x024c, 4000),
    (0x0250, 3000),
    (0x0254, 4000),
    (0x0258, 3000),
    (0x025c, 4000),
    (0x0260, 3000),
    (0x0264, 4000),
    (0x0268, 3000),
    (0x026c, 4000),
    (0x0270, 3000),
    (0x0274, 4000),
    (0x0278, 3000),
    (0x027c, 4000),
    (0x0288, 5000),
    (0x028c, 5000),
    (0x0290, 5000),
    (0x0294, 5000),
    (0x0298, 5000),
    (0x029c, 5000),
    (0x02a0, 5000),
];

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

/// The clamped rating level from `BECharInt_GetOverallRating`'s answer: `rating - 1` as a
/// signed 32-bit value clamped to `0..=10`.
fn rating_level(rating: u64) -> u32 {
    let n = sx((rating as u32).wrapping_sub(1));
    if (n as i64) < 0 {
        0
    } else if (RATING_LEVEL_MAX as i64) < (n as i64) {
        RATING_LEVEL_MAX
    } else {
        n as u32
    }
}

// --- BECharInt_IsTrickScoreAboveRating (0x149778). --------------------------------------------

/// `int BECharInt_IsTrickScoreAboveRating(void* self, void* rider, int value)` (0x149778):
/// when the rider is not sharing a character record, look up the rider's overall rating level
/// (clamped to `0..=10`), take the threshold from `D_0045A2B0`, and return whether the whole
/// 64-bit `value` is at least that signed threshold.
pub fn bechar_int_is_trick_score_above_rating(
    c: &mut Cpu,
    self_full: u64,
    rider_full: u64,
    value_full: u64,
) -> R<u32> {
    let shared = call_full(
        c,
        BENEWPLAYER_IS_SHARING_CHAR_RECORD,
        [rider_full, 0, 0, 0, 0, 0, 0, 0],
    )?;
    if shared != 0 {
        return Ok(0);
    }
    // Snapshot the table before the rating call, as the old stack copy did.
    let mut thresholds = [0u64; RATING_LEVELS as usize];
    for (i, slot) in thresholds.iter_mut().enumerate() {
        *slot = c.lw(RATING_THRESHOLDS.wrapping_add(4 * i as u32));
    }
    let rating = call_full(
        c,
        BECHAR_GET_OVERALL_RATING,
        [self_full, rider_full, 0, 0, 0, 0, 0, 0],
    )?;
    let level = rating_level(rating) as usize;
    let threshold = thresholds[level];
    Ok(!((value_full as i64) < (threshold as i64)) as u32)
}

// --- BELibrary_dtor (0x1499a8). ----------------------------------------------------------------

/// `void BELibrary_dtor(BELibrary* self, int flags)` (0x1499a8): delete each of the thirteen
/// singleton pointers in order (clearing each slot after its object's call returns), run
/// `BESaveInt_Destroy` between the fifth and sixth slots with the fifth pointer still live in
/// `a0`, and delete `self` when the whole 64-bit `flags` has bit 0 set.
pub fn belibrary_dtor(c: &mut Cpu, self_full: u64, flags_full: u64) -> R<()> {
    let gp = c.g[GP][0] as u32;
    let slot = |off: u32| gp.wrapping_sub(off);
    let delete = |c: &mut Cpu, ptr: u64| -> R<()> {
        call_full(c, BUILTIN_DELETE, [ptr, 0, 0, 0, 0, 0, 0, 0])?;
        Ok(())
    };

    let mut pending = c.lw(slot(D_004A11B4));
    delete(c, pending)?;
    let mut prev = D_004A11B4;
    for off in [D_004A11C0, D_004A1208, D_004A11C4, D_004A120C] {
        let next = c.lw(slot(off));
        c.sw(slot(prev), 0);
        delete(c, next)?;
        pending = next;
        prev = off;
    }
    c.sw(slot(prev), 0);
    let _ = call_full(c, BESAVE_INT_DESTROY, [pending, 0, 0, 0, 0, 0, 0, 0])?;

    let first_after_destroy = c.lw(slot(D_004A1210));
    delete(c, first_after_destroy)?;
    prev = D_004A1210;
    for off in [
        D_004A1204, D_004A1248, D_004A11C8, D_004A1238, D_004A1214, D_004A124C, D_004A1264,
    ] {
        let next = c.lw(slot(off));
        c.sw(slot(prev), 0);
        delete(c, next)?;
        prev = off;
    }
    c.sw(slot(prev), 0);
    if (flags_full & 1) != 0 {
        delete(c, self_full)?;
    }
    Ok(())
}

// --- BE_EmptyStub_a078 (0x14a078). ------------------------------------------------------------

/// `void BE_EmptyStub_a078(void)` (0x14a078): does nothing.
pub fn be_empty_stub_a078() {}

// --- BELibrary_ctor (0x149860). ---------------------------------------------------------------

/// `BELibrary* BELibrary_ctor(BELibrary* self)` (0x149860): load the character DB, copy the
/// `0xa28`-byte default block from `0x0043fb28` to `0x00535c18`, create the fourteen interface
/// singletons in order, and return the whole incoming `self`.
pub fn be_library_ctor(c: &mut Cpu, self_full: u64) -> R<u64> {
    let _ = call_full(c, BELIBRARY_LOAD_CHAR_DB, [self_full, 0, 0, 0, 0, 0, 0, 0])?;

    let end = DEFAULT_BLOCK_SRC.wrapping_add(DEFAULT_BLOCK_BODY);
    let mut src = DEFAULT_BLOCK_SRC;
    let mut dst = DEFAULT_BLOCK_DST;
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
        dst = dst.wrapping_add(0x20);
        if src == end {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, CTOR_COPY_LOOP);
        }
    }
    let tail = c.bus.read64(src);
    c.bus.write64(dst, tail);

    for target in SINGLETON_GETTERS {
        let _ = call_full(c, target, [0; 8])?;
    }
    Ok(self_full)
}

// --- BELibrary_LoadCharDB (0x149bb8). ---------------------------------------------------------

/// `void BELibrary_LoadCharDB(void)` (0x149bb8): clear the race DB and rider slots, load
/// `data/be/charDB.dbl` into the character DB, build the ten rows of the stat-default table
/// from `cBELibrary_IPCharacterStats` + 5, clear the option DB, initialise the three profile
/// libraries, and fill the grab-point score table.
pub fn belibrary_load_char_db(c: &mut Cpu) -> R<()> {
    let _ = call_full(c, BOLTS_LOAD_DB, [BOLTS_DB as u64, 0, 0, 0, 0, 0, 0, 0])?;
    let _ = call_full(
        c,
        REWARDS_FILE_LOAD,
        [REWARD_DB as u64, 0, 0, 0, 0, 0, 0, 0],
    )?;

    let _ = call_full(
        c,
        MEMSET,
        [RACE_DB as u64, 0, RACE_DB_CLEAR as u64, 0, 0, 0, 0, 0],
    )?;
    for i in 0..RACE_DB_COUNT {
        let offset = 4 * i as u32;
        c.sw(RACE_DB.wrapping_add(offset), i as u64);
        c.sw(
            RACE_DB.wrapping_add(RACE_DB_RIDER_IDS).wrapping_add(offset),
            i as u64,
        );
        if i + 1 < RACE_DB_COUNT && event_due(c) {
            deliver_event_here(c, RACE_LOOP);
        }
    }

    let _ = call_full(
        c,
        MEMSET,
        [RIDER_DB as u64, 0, RIDER_DB_CLEAR as u64, 0, 0, 0, 0, 0],
    )?;
    let rider_end = RIDER_DB.wrapping_add(RIDER_DB_CLEAR);
    let mut rider = RIDER_DB;
    let mut flags = c.lw(rider.wrapping_add(RIDER_FLAGS));
    loop {
        c.sb(rider, 0);
        flags |= RIDER_FLAG_BIT;
        c.sw(rider.wrapping_add(RIDER_FLAGS), flags);
        c.sb(rider.wrapping_add(RIDER_CHARACTER), RIDER_CHARACTER_ID);
        rider = rider.wrapping_add(RIDER_ENTRY_STRIDE);
        let more = (sx(rider) as i64) < (sx(rider_end) as i64);
        if !more {
            break;
        }
        flags = c.lw(rider.wrapping_add(RIDER_FLAGS));
        if event_due(c) {
            deliver_event_here(c, RIDER_LOOP);
        }
    }

    let buf = call_full(
        c,
        FILE_LOAD,
        [CHAR_DB_PATH as u64, CHAR_DB_FLAGS, 0, 0, 0, 0, 0, 0],
    )?;
    let _ = call_full(
        c,
        MEMCPY,
        [CHAR_DB as u64, buf, CHAR_DB_SIZE, 0, 0, 0, 0, 0],
    )?;
    if buf != 0 {
        let _ = call_full(c, CMEM_FREE, [buf, 0, 0, 0, 0, 0, 0, 0])?;
    }

    for row in 0..STAT_DEFAULT_ROWS {
        let dst = STAT_DEFAULT.wrapping_add(row * STAT_DEFAULT_STRIDE);
        let src = STAT_IP_CHARACTER_STATS.wrapping_add(row * STAT_IP_STRIDE);
        c.sb(dst, row as u64);
        for j in 0..STAT_IP_STRIDE {
            let v = (c.lbu(src.wrapping_add(j)) as u32).wrapping_add(STAT_IP_ADD);
            c.sb(dst.wrapping_add(1 + j), v as u64);
        }
        for off in 8..STAT_DEFAULT_STRIDE {
            c.sb(dst.wrapping_add(off), STAT_DEFAULT_FIXED);
        }
        if row + 1 < STAT_DEFAULT_ROWS && event_due(c) {
            deliver_event_here(c, STAT_LOOP);
        }
    }

    let _ = call_full(
        c,
        MEMSET,
        [OPTION_DB as u64, 0, OPTION_DB_CLEAR as u64, 0, 0, 0, 0, 0],
    )?;

    for i in 0..PROFILE_LIB_COUNT {
        let profile = PROFILE_LIBS.wrapping_add(i * PROFILE_LIB_STRIDE);
        let _ = call_full(c, PROFILE_LIB_INIT, [profile as u64, 1, 0, 0, 0, 0, 0, 0])?;
        if i + 1 < PROFILE_LIB_COUNT && event_due(c) {
            deliver_event_here(c, PROFILE_LOOP);
        }
    }

    for (offset, value) in GRAB_POINTS {
        c.sw(GRAB_POINTS_DB.wrapping_add(offset), value as u64);
    }
    Ok(())
}

// --- BELibrary_ResetPlayerProfile (0x00149a88). -----------------------------------------------

/// The bytes of the NUL-terminated string at `at`.
fn guest_cstring(c: &mut Cpu, mut at: u32) -> Vec<u8> {
    let mut bytes = Vec::new();
    loop {
        let b = c.lbu(at) as u8;
        if b == 0 {
            return bytes;
        }
        bytes.push(b);
        at = at.wrapping_add(1);
    }
}

/// The low byte of each unit of the zero-terminated UTF-16 string at `at` (`UStr_ToAscii`
/// without a destination buffer).
fn narrow_utf16(c: &mut Cpu, mut at: u32) -> Vec<u8> {
    let mut bytes = Vec::new();
    while c.lhu(at) != 0 {
        bytes.push(c.lbu(at) as u8);
        at = at.wrapping_add(2);
    }
    bytes
}

/// `void BELibrary_ResetPlayerProfile(self, int idx)` (0x00149a88): clear rider slot
/// `playerDB[idx]` (`0x1c` bytes), mark it as character 4 (flag bit 2), format its name from the
/// locale's player-name label (`sprintf(entry, label, idx + 1)`), reset that rider's profile
/// library (`0x1567b8`) and then the player, character and BAGT interfaces' per-rider state
/// through their virtual reset slot. `idx` is the signed low byte of the incoming lane. Returns
/// the last reset call's whole `v0` (the old body leaves it).
pub fn be_library_reset_player_profile(c: &mut Cpu, index: u64) -> R<u64> {
    let idx = index as u8 as i8 as i32 as u32;
    let entry = RIDER_DB.wrapping_add(idx.wrapping_mul(RIDER_ENTRY_STRIDE));
    call_full(
        c,
        MEMSET,
        [sx(entry), 0, RIDER_ENTRY_STRIDE as u64, 0, 0, 0, 0, 0],
    )?;
    let flags = c.lw(entry.wrapping_add(RIDER_FLAGS));
    c.sw(entry.wrapping_add(RIDER_FLAGS), flags | RIDER_FLAG_BIT);
    c.sb(entry.wrapping_add(RIDER_CHARACTER), RIDER_CHARACTER_ID);

    let gp = c.g[GP][0] as u32;
    let world = c.lw(gp.wrapping_sub(WORLD_GP)) as u32;
    let locale = c.lw(world.wrapping_add(WORLD_LOCALE)) as u32;
    let vtable = c.lw(locale.wrapping_add(LOCALE_VTABLE)) as u32;
    let delta = c.lh(vtable.wrapping_add(LOCALE_LABEL_DELTA)) as u32;
    let key = guest_cstring(c, DEFAULT_PLAYER_KEY);
    let hash = str_hash(&key);
    let label_fn = c.lw(vtable.wrapping_add(LOCALE_LABEL_FN)) as u32;
    let label = call_full(
        c,
        label_fn,
        [sx(locale.wrapping_add(delta)), sx(hash), 0, 0, 0, 0, 0, 0],
    )?;
    // The label is the `sprintf` format, the one argument is the 1-based slot; the owned printf
    // core formats it and the bytes (and the NUL) land in the entry's name field.
    let format = narrow_utf16(c, label as u32);
    let name = sprintf_bytes(c, &format, &[Arg::Int(sx(idx.wrapping_add(1)))]);
    for (i, b) in name.iter().enumerate() {
        c.sb(entry.wrapping_add(i as u32), *b as u64);
    }
    c.sb(entry.wrapping_add(name.len() as u32), 0);

    let profile = PROFILE_LIBS.wrapping_add(idx.wrapping_mul(PROFILE_LIB_STRIDE));
    call_full(c, PROFILE_LIB_INIT, [sx(profile), 1, 0, 0, 0, 0, 0, 0])?;

    let mut last = 0;
    for getter in [
        BENEWPLAYER_INT_GET_INSTANCE,
        BECHAR_INT_GET_INSTANCE,
        BEBAGT_INT_GET_INSTANCE,
    ] {
        let object = call_full(c, getter, [0; 8])?;
        let vtable = c.lw((object as u32).wrapping_add(IFACE_VTABLE)) as u32;
        let delta = c.lh(vtable.wrapping_add(IFACE_RESET_DELTA)) as u32;
        let reset = c.lw(vtable.wrapping_add(IFACE_RESET_FN)) as u32;
        last = call_full(
            c,
            reset,
            [sx((object as u32).wrapping_add(delta)), 0, 0, 0, 0, 0, 0, 0],
        )?;
    }
    Ok(last)
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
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

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_bechar_int_is_trick_score_above_rating(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = bechar_int_is_trick_score_above_rating(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u32(c, ra, r);
}

fn a_belibrary_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = belibrary_dtor(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_be_empty_stub_a078(c: &mut Cpu) {
    be_empty_stub_a078();
    ret(c);
}

fn a_be_library_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = be_library_ctor(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_be_library_reset_player_profile(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = be_library_reset_player_profile(c, arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_belibrary_load_char_db(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = belibrary_load_char_db(c);
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0014_9778,
        a_bechar_int_is_trick_score_above_rating,
        "BECharInt_IsTrickScoreAboveRating",
    ),
    (0x0014_99a8, a_belibrary_dtor, "BELibrary_dtor"),
    (0x0014_a078, a_be_empty_stub_a078, "BE_EmptyStub_a078"),
    (0x0014_9860, a_be_library_ctor, "BELibrary_ctor"),
    (
        0x0014_9a88,
        a_be_library_reset_player_profile,
        "BELibrary_ResetPlayerProfile",
    ),
    (
        0x0014_9bb8,
        a_belibrary_load_char_db,
        "BELibrary_LoadCharDB",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA, GAME_GP};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n23/gates.tsv` row `beintstat`).
    const GATE: u32 = DATA + 0x3200;
    const MAGIC: u32 = 0x5e23_0021;

    /// Private fixture range: DATA + 0xf00000 .. DATA + 0xf40000.
    const F: u32 = DATA + 0xf0_0000;
    const RESULT: u32 = F + 0x200;
    const CFG: u32 = F + 0x400;
    const CFG_CALLS: u32 = 0x00;
    const CFG_UNWIND: u32 = 0x04;
    const CFG_SHARE_RET: u32 = 0x08;
    const CFG_RATING_RET: u32 = 0x10;
    const CFG_FILE_RET: u32 = 0x18;
    const CFG_LABEL_RET: u32 = 0x20;
    const CFG_METHOD0: u32 = 0x28;
    const CFG_METHOD1: u32 = 0x30;
    const CFG_METHOD2: u32 = 0x38;
    const CFG_PLAYER_OBJ: u32 = 0x40;
    const CFG_CHAR_OBJ: u32 = 0x48;
    const CFG_BAGT_OBJ: u32 = 0x50;
    const NEVER: u32 = 0xffff_ffff;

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
        ($($name:ident $shard:ident $slot:ident $gen:ident |$c:ident| $body:block;)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c, prev_cell($name), ssx3_ee::$shard::$gen);
                    }
                    // Inside a folded producer (`GATE + 8`) the leaves run real code: they
                    // neither count nor unwind, and keep their effects (the typed side does
                    // the producer's work in Rust).
                    if $c.bus.read32(GATE + 8) != 0 {
                        return fall_back($c, prev_cell($name), ssx3_ee::$shard::$gen);
                    }
                    let n = $c.bus.read32(CFG + CFG_CALLS);
                    $c.bus.write32(CFG + CFG_CALLS, n.wrapping_add(1));
                    if n == $c.bus.read32(CFG + CFG_UNWIND) {
                        $c.pc = 0xdead_0000 | (n << 4);
                        return;
                    }
                    $body
                    $c.pc = $c.g[RA][0] as u32;
                }
            )*

            fn arm(c: &mut Cpu) {
                $(
                    hook(
                        std::ptr::addr_of_mut!(ssx3_ee::$shard::$slot),
                        $name,
                        prev_cell($name),
                    );
                )*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_share s01 OVERRIDE_001477E8 f_001477e8__generated |c| {
            c.g[V0][0] = c.bus.read64(CFG + CFG_SHARE_RET);
        };
        fake_rating s01 OVERRIDE_00148950 f_00148950__generated |c| {
            c.g[V0][0] = c.bus.read64(CFG + CFG_RATING_RET);
        };
        fake_delete s10 OVERRIDE_00317E50 f_00317e50__generated |c| {
            c.g[V0][0] = 0;
        };
        fake_save_destroy s01 OVERRIDE_00153050 f_00153050__generated |c| {
            c.g[V0][0] = 0;
        };
        fake_load_char_db s01 OVERRIDE_00149BB8 f_00149bb8__generated |c| {
            c.g[V0][0] = 0;
        };
        fake_new_race_get s01 OVERRIDE_001448D8 f_001448d8__generated |c| {
            c.g[V0][0] = 0;
        };
        fake_new_player_get s01 OVERRIDE_00145970 f_00145970__generated |c| {
            c.g[V0][0] = c.bus.read64(CFG + CFG_PLAYER_OBJ);
        };
        fake_char_db_get s01 OVERRIDE_0014EDD8 f_0014edd8__generated |c| {
            c.g[V0][0] = 0;
        };
        fake_char_get s01 OVERRIDE_00147F78 f_00147f78__generated |c| {
            c.g[V0][0] = c.bus.read64(CFG + CFG_CHAR_OBJ);
        };
        fake_option_get s01 OVERRIDE_0014F250 f_0014f250__generated |c| {
            c.g[V0][0] = 0;
        };
        fake_save_get s01 OVERRIDE_00152638 f_00152638__generated |c| {
            c.g[V0][0] = 0;
        };
        fake_bagt_get s01 OVERRIDE_0014F900 f_0014f900__generated |c| {
            c.g[V0][0] = c.bus.read64(CFG + CFG_BAGT_OBJ);
        };
        fake_network_get s01 OVERRIDE_0014E0E0 f_0014e0e0__generated |c| {
            c.g[V0][0] = 0;
        };
        fake_score_get s01 OVERRIDE_00154948 f_00154948__generated |c| {
            c.g[V0][0] = 0;
        };
        fake_bolt_get s01 OVERRIDE_0014ABE0 f_0014abe0__generated |c| {
            c.g[V0][0] = 0;
        };
        fake_mission_get s01 OVERRIDE_001532A0 f_001532a0__generated |c| {
            c.g[V0][0] = 0;
        };
        fake_econ_get s01 OVERRIDE_001508D8 f_001508d8__generated |c| {
            c.g[V0][0] = 0;
        };
        fake_aggression_get s01 OVERRIDE_00155A50 f_00155a50__generated |c| {
            c.g[V0][0] = 0;
        };
        fake_reward_get s01 OVERRIDE_001569C0 f_001569c0__generated |c| {
            c.g[V0][0] = 0;
        };
        fake_bolts_load s01 OVERRIDE_0014C6A0 f_0014c6a0__generated |c| {
            c.g[V0][0] = 0;
        };
        fake_rewards_load s01 OVERRIDE_0015AD58 f_0015ad58__generated |c| {
            c.g[V0][0] = 0;
        };
        fake_memset s15 OVERRIDE_00416210 f_00416210__generated |c| {
            c.g[V0][0] = c.g[A0][0];
        };
        fake_memcpy s15 OVERRIDE_0041605C f_0041605c__generated |c| {
            c.g[V0][0] = c.g[A0][0];
        };
        fake_file_load s14 OVERRIDE_003E18C8 f_003e18c8__generated |c| {
            c.g[V0][0] = c.bus.read64(CFG + CFG_FILE_RET);
        };
        fake_free s10 OVERRIDE_00317E98 f_00317e98__generated |c| {
            c.g[V0][0] = 0;
        };
        fake_profile_init s01 OVERRIDE_001567B8 f_001567b8__generated |c| {
            c.g[V0][0] = 0;
        };
        fake_label s01 OVERRIDE_00145750 f_00145750__generated |c| {
            c.g[V0][0] = c.bus.read64(CFG + CFG_LABEL_RET);
        };
        fake_method0 s04 OVERRIDE_001E2A08 f_001e2a08__generated |c| {
            c.g[V0][0] = c.bus.read64(CFG + CFG_METHOD0);
        };
        fake_method1 s01 OVERRIDE_0014A0E0 f_0014a0e0__generated |c| {
            c.g[V0][0] = c.bus.read64(CFG + CFG_METHOD1);
        };
        fake_method2 s01 OVERRIDE_0014A080 f_0014a080__generated |c| {
            c.g[V0][0] = c.bus.read64(CFG + CFG_METHOD2);
        };
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        put64(c, RESULT, 0);
        put32(c, CFG + CFG_CALLS, 0);
        put32(c, CFG + CFG_UNWIND, NEVER);
        put64(c, CFG + CFG_SHARE_RET, 0);
        put64(c, CFG + CFG_RATING_RET, 0);
        put64(c, CFG + CFG_FILE_RET, 0);
        for off in [
            CFG_LABEL_RET,
            CFG_METHOD0,
            CFG_METHOD1,
            CFG_METHOD2,
            CFG_PLAYER_OBJ,
            CFG_CHAR_OBJ,
            CFG_BAGT_OBJ,
        ] {
            put64(c, CFG + off, 0);
        }
        arm(c);
        r
    }

    /// `StrHash` and `UStr_ToAscii` of the old `ResetPlayerProfile`, folded: their real bodies run
    /// unrecorded (the typed side hashes and narrows in Rust). Active only while `GATE + 4`
    /// holds the magic.
    fn fold_str_hash(c: &mut Cpu) {
        if c.bus.read32(GATE + 4) != MAGIC {
            return fall_back(
                c,
                prev_cell(fold_str_hash),
                ssx3_ee::s10::f_00317670__generated,
            );
        }
        put32(c, GATE + 8, 1);
        fakes::fold(c, ssx3_ee::s10::f_00317670__generated);
        put32(c, GATE + 8, 0);
    }

    fn fold_to_ascii(c: &mut Cpu) {
        if c.bus.read32(GATE + 4) != MAGIC {
            return fall_back(
                c,
                prev_cell(fold_to_ascii),
                ssx3_ee::s08::f_002c2580__generated,
            );
        }
        put32(c, GATE + 8, 1);
        fakes::fold(c, ssx3_ee::s08::f_002c2580__generated);
        put32(c, GATE + 8, 0);
    }

    fn fold_sprintf(c: &mut Cpu) {
        if c.bus.read32(GATE + 4) != MAGIC {
            return fall_back(
                c,
                prev_cell(fold_sprintf),
                ssx3_ee::s15::f_00417828__generated,
            );
        }
        put32(c, GATE + 8, 1);
        fakes::fold(c, ssx3_ee::s15::f_00417828__generated);
        put32(c, GATE + 8, 0);
    }

    fn install_folds() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317670),
                fold_str_hash,
                prev_cell(fold_str_hash),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s08::OVERRIDE_002C2580),
                fold_to_ascii,
                prev_cell(fold_to_ascii),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_00417828),
                fold_sprintf,
                prev_cell(fold_sprintf),
            );
        });
    }

    // --- BECharInt_IsTrickScoreAboveRating. -----------------------------------------------------------------
    // Branches reached: sharing test whole-16/64-bit nonzero (returns 0) vs zero; rating result
    // 0/1/2/5/10/11/12/0x8000_0000/0xffff_ffff/0x7fff_ffff/random (level clamp below 0, 0..10
    // and above 10); signed threshold table values 0/1/0x7fff_ffff/0x8000_0000/0xffff_ffff/random;
    // whole-64 `value` below, equal to, above, high-word-positive, negative high bit, and
    // low-word-only matches; unwind at the sharing and rating calls. Not reached: unaligned
    // stack copy (folded into a direct threshold read).

    fn old_trick(c: &mut Cpu) {
        let ret = c.g[RA][0] as u32;
        ssx3_ee::s01::f_00149778__generated(c);
        if c.pc == ret {
            let v = c.g[V0][0];
            c.bus.write64(RESULT, v);
        }
    }

    fn new_trick(c: &mut Cpu) {
        let ret = c.g[RA][0] as u32;
        a_bechar_int_is_trick_score_above_rating(c);
        if c.pc == ret {
            let v = c.g[V0][0];
            c.bus.write64(RESULT, v);
        }
    }

    #[test]
    fn bechar_int_is_trick_score_above_rating_boundary() {
        fakes::boundary(old_trick, new_trick, 96, &|c, seed| {
            let mut r = prepare(c, seed, 0x0014_9778);
            let mut table = [0i32; RATING_LEVELS as usize];
            for (i, slot) in table.iter_mut().enumerate() {
                let v = match (seed as usize + i) % 6 {
                    0 => 0,
                    1 => 1,
                    2 => 0x7fff_ffff,
                    3 => 0x8000_0000,
                    4 => 0xffff_ffff,
                    _ => r.next_u32(),
                };
                *slot = v as i32;
                put32(c, RATING_THRESHOLDS.wrapping_add(4 * i as u32), v);
            }
            let shared = match seed % 8 {
                0 => 1,
                1 => 1u64 << 32,
                2 => u64::MAX,
                3 => full64(&mut r),
                _ => 0,
            };
            put64(c, CFG + CFG_SHARE_RET, shared);
            let rating_low = match (seed / 8) % 12 {
                0 => 0,
                1 => 1,
                2 => 2,
                3 => 5,
                4 => 10,
                5 => 11,
                6 => 12,
                7 => 0x8000_0000,
                8 => 0xffff_ffff,
                9 => 0x7fff_ffff,
                _ => r.next_u32(),
            };
            let rating_full = (high_bits(&mut r, seed) & 0xffff_ffff_0000_0000) | rating_low as u64;
            put64(c, CFG + CFG_RATING_RET, rating_full);
            let n = (rating_low.wrapping_sub(1) as i32) as i64;
            let level = if n < 0 {
                0
            } else if 10 < n {
                10
            } else {
                n as usize
            };
            let threshold = table[level] as i64;
            let value_full = match (seed / 4) % 8 {
                0 => (threshold - 1) as u64,
                1 => threshold as u64,
                2 => (threshold + 1) as u64,
                3 => 0x0000_0001_0000_0000,
                4 => 0x8000_0000_0000_0000,
                5 => (1u64 << 32) | (threshold as u32 as u64),
                6 => 0xffff_ffff_0000_0000 | (threshold as u32 as u64),
                _ => full64(&mut r),
            };
            let unwind = match seed % 40 {
                7 => 0,
                13 => 1,
                _ => NEVER,
            };
            put32(c, CFG + CFG_UNWIND, unwind);
            c.g[A0][0] = high_bits(&mut r, seed) | (F + 0x1000) as u64;
            c.g[A1][0] = high_bits(&mut r, seed.wrapping_add(1)) | (F + 0x1100) as u64;
            c.g[A2][0] = value_full;
        });
    }

    // --- BELibrary_ResetPlayerProfile. ----------------------------------------------------------
    // The old body's `StrHash` and `UStr_ToAscii` run for real, folded (unrecorded); `memset`,
    // the label slot, `sprintf`, `cBEProfileLib_init`, the three interface getters and their
    // reset slots are fakes compared by target and arguments (the buffer is a stack pointer,
    // equal on both sides by the stack normalisation). Branches reached: rider index 0..5 and
    // negative (signed low byte, high-garbage lane), slot delta zero / positive / negative on the
    // locale and the three interfaces, a label of 0..9 units (empty included), the name key text
    // random, the entry's old flag word random (bit 2 set), and unwind at each of the ten fake
    // calls.

    fn old_reset_player(c: &mut Cpu) {
        let ret = c.g[RA][0] as u32;
        ssx3_ee::s01::f_00149a88__generated(c);
        if c.pc == ret {
            let v = c.g[V0][0];
            c.bus.write64(RESULT, v);
        }
    }

    fn new_reset_player(c: &mut Cpu) {
        let ret = c.g[RA][0] as u32;
        a_be_library_reset_player_profile(c);
        if c.pc == ret {
            let v = c.g[V0][0];
            c.bus.write64(RESULT, v);
        }
    }

    #[test]
    fn be_library_reset_player_profile_boundary() {
        const WORLD: u32 = F + 0x3_0000;
        const LOCALE: u32 = F + 0x3_0100;
        const LOCALE_VT: u32 = F + 0x3_0200;
        const LABEL: u32 = F + 0x3_0400;
        const OBJ: [u32; 3] = [F + 0x3_0600, F + 0x3_0800, F + 0x3_0a00];
        const VT: [u32; 3] = [F + 0x3_0700, F + 0x3_0900, F + 0x3_0b00];
        const METHODS: [u32; 3] = [0x001e_2a08, 0x0014_a0e0, 0x0014_a080];
        const LABEL_FN: u32 = 0x0014_5750;
        fakes::boundary(old_reset_player, new_reset_player, 240, &|c, seed| {
            let mut r = prepare(c, seed, 0x0014_9a88);
            // The real `sprintf` (folded on the old side) reads libc state: the reent behind
            // `_impure_ptr`, its locale name and `MB_CUR_MAX`. The typed side's owned printf
            // reads the same words.
            crate::difftest::elf_image(c);
            install_folds();
            put32(c, GATE + 4, MAGIC);
            put32(c, GAME_GP.wrapping_sub(WORLD_GP), WORLD);
            put32(c, WORLD + WORLD_LOCALE, LOCALE);
            put32(c, LOCALE + LOCALE_VTABLE, LOCALE_VT);
            let delta = |k: u32| -> u16 { [0u16, 8, 0xfff8, 0x10][((seed / 3 + k) % 4) as usize] };
            c.bus.write16(LOCALE_VT + LOCALE_LABEL_DELTA, delta(0));
            put32(c, LOCALE_VT + LOCALE_LABEL_FN, LABEL_FN);
            // The name key text (read-only data in the real image).
            for i in 0..8u32 {
                c.bus
                    .write8(DEFAULT_PLAYER_KEY + i, 0x41 + (r.next_u32() % 26) as u8);
            }
            c.bus.write8(DEFAULT_PLAYER_KEY + 8, 0);
            let units = (seed / 7) % 10;
            for i in 0..units {
                // Plain text without `%`; every third seed puts a `%d` first.
                let ch = 0x20 + (r.next_u32() % 0x5f) as u16;
                c.bus
                    .write16(LABEL + 2 * i, if ch == 0x25 { 0x24 } else { ch });
            }
            if units >= 2 && seed % 3 == 0 {
                c.bus.write16(LABEL, 0x25);
                c.bus.write16(LABEL + 2, 0x64);
            }
            c.bus.write16(LABEL + 2 * units, 0);
            put64(
                c,
                CFG + CFG_LABEL_RET,
                LABEL as u64 | high_bits(&mut r, seed / 2),
            );
            let cfgs = [CFG_PLAYER_OBJ, CFG_CHAR_OBJ, CFG_BAGT_OBJ];
            let methods = [CFG_METHOD0, CFG_METHOD1, CFG_METHOD2];
            for k in 0..3usize {
                put32(c, OBJ[k] + IFACE_VTABLE, VT[k]);
                c.bus
                    .write16(VT[k] + IFACE_RESET_DELTA, delta(k as u32 + 1));
                put32(c, VT[k] + IFACE_RESET_FN, METHODS[k]);
                put64(
                    c,
                    CFG + cfgs[k],
                    OBJ[k] as u64 | high_bits(&mut r, seed / 5 + k as u32),
                );
                put64(c, CFG + methods[k], full64(&mut r));
            }
            let idx = [0u64, 1, 2, 3, 4, 5, 0xff, 0x80][(seed % 8) as usize];
            let entry = RIDER_DB.wrapping_add((idx as u8 as i8 as i32 as u32).wrapping_mul(0x1c));
            put32(c, entry + RIDER_FLAGS, r.next_u32());
            put32(
                c,
                CFG + CFG_UNWIND,
                if seed % 5 == 4 {
                    (seed / 5) % 10
                } else {
                    NEVER
                },
            );
            c.g[A0][0] = full64(&mut r);
            c.g[A1][0] = idx | (high_bits(&mut r, seed / 11) & !0xff);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- BELibrary_dtor. -----------------------------------------------------------------------------------
    // Branches reached: each of the thirteen slots holding zero/nonzero/sign-bit values,
    // clearing each slot after its delete call, the BESaveInt_Destroy call between slots 5 and
    // 6 with the fifth pointer live, flags bit 0 clear/set with high bits present, and unwind
    // at every call position (first delete, before/at Destroy, after Destroy, last slot and
    // the conditional delete of self). Not reached: none.

    fn old_dtor(c: &mut Cpu) {
        ssx3_ee::s01::f_001499a8__generated(c);
    }

    fn new_dtor(c: &mut Cpu) {
        a_belibrary_dtor(c);
    }

    #[test]
    fn belibrary_dtor_boundary() {
        fakes::boundary(old_dtor, new_dtor, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x0014_99a8);
            for (i, off) in [
                D_004A11B4, D_004A11C0, D_004A1208, D_004A11C4, D_004A120C, D_004A1210, D_004A1204,
                D_004A1248, D_004A11C8, D_004A1238, D_004A1214, D_004A124C, D_004A1264,
            ]
            .into_iter()
            .enumerate()
            {
                let value = match (seed as usize + i) % 5 {
                    0 => 0,
                    1 => 1,
                    2 => 0x8000_0000,
                    3 => 0xffff_ffff,
                    _ => r.next_u32(),
                };
                put32(c, GAME_GP.wrapping_sub(off), value);
            }
            let unwind = match seed % 32 {
                3 => 0,
                7 => 4,
                11 => 5,
                15 => 6,
                19 => 13,
                23 => 14,
                27 => 1,
                31 => 7,
                _ => NEVER,
            };
            let mut flags = match seed % 6 {
                0 => 0,
                1 => 1,
                2 => 2,
                3 => 0xffff_ffff_ffff_fffe,
                4 => 1u64 << 32,
                _ => full64(&mut r),
            };
            if unwind == 14 {
                flags |= 1;
            }
            put32(c, CFG + CFG_UNWIND, unwind);
            c.g[A0][0] = high_bits(&mut r, seed) | (F + 0x2000) as u64;
            c.g[A1][0] = flags;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- BE_EmptyStub_a078. --------------------------------------------------------------------------------
    // Leaf (no calls; boundary_mapped with the kernel map and no skipped ranges). Branches:
    // none. The adapter returns to `ra` and leaves `v0` unchanged; fixture `v0` and return
    // register are written to RESULT.

    fn old_stub_a078(c: &mut Cpu) {
        ssx3_ee::s01::f_0014a078__generated(c);
        let v = c.g[V0][0];
        put64(c, RESULT, v);
        put64(c, RESULT + 8, c.pc as u64);
    }

    fn new_stub_a078(c: &mut Cpu) {
        a_be_empty_stub_a078(c);
        let v = c.g[V0][0];
        put64(c, RESULT, v);
        put64(c, RESULT + 8, c.pc as u64);
    }

    #[test]
    fn be_empty_stub_a078_boundary() {
        fakes::boundary_mapped(
            old_stub_a078,
            new_stub_a078,
            16,
            &|c, seed| {
                let _r = prepare(c, seed, 0x0014_a078);
                put64(c, RESULT, full64(&mut Rng(seed as u64 ^ 0xa078)));
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- BELibrary_ctor. -----------------------------------------------------------------------------------
    // Branches reached: the LoadCharDB call, the 81 aligned 0x20-byte copies and the 8-byte
    // tail (source/destination prefilled with different data), all fourteen singleton getter
    // calls, whole-64 self forwarded and returned (noncanonical high halves), unwind at the
    // load and at early/middle/last getter calls. Not reached: the unaligned copy loop (both
    // real bases are 8-byte aligned).

    fn old_ctor(c: &mut Cpu) {
        let ret = c.g[RA][0] as u32;
        ssx3_ee::s01::f_00149860__generated(c);
        if c.pc == ret {
            let v = c.g[V0][0];
            put64(c, RESULT, v);
        }
    }

    fn new_ctor(c: &mut Cpu) {
        let ret = c.g[RA][0] as u32;
        a_be_library_ctor(c);
        if c.pc == ret {
            let v = c.g[V0][0];
            put64(c, RESULT, v);
        }
    }

    #[test]
    fn be_library_ctor_boundary() {
        fakes::boundary(old_ctor, new_ctor, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x0014_9860);
            fill(c, &mut r, DEFAULT_BLOCK_SRC, 0xa28 / 4);
            fill(c, &mut r, DEFAULT_BLOCK_DST, 0xa28 / 4);
            let unwind = match seed % 32 {
                5 => 0,
                11 => 1,
                17 => 7,
                23 => 14,
                29 => 3,
                _ => NEVER,
            };
            put32(c, CFG + CFG_UNWIND, unwind);
            c.g[A0][0] = high_bits(&mut r, seed) | (F + 0x20000) as u64;
        });
    }

    // --- BELibrary_LoadCharDB. -----------------------------------------------------------------------------
    // Branches reached: Bolts_LoadDB, RewardsFile_Load, the race-DB memset and six-pair loop,
    // the rider-DB memset and six-entry loop (including sign-extended flags OR and seeded
    // entry carry words), FILE_load zero/nonzero (low-word zero with high word set), memcpy,
    // free skipped vs called, the ten stat-default rows (all 7 source bytes + 5 and the seven
    // fixed 11 bytes), option-DB memset, all three profile-library resets, every grab-point
    // store, and unwind at each of the eleven fake-call positions. Not reached: none.

    fn old_load_char_db(c: &mut Cpu) {
        ssx3_ee::s01::f_00149bb8__generated(c);
    }

    fn new_load_char_db(c: &mut Cpu) {
        a_belibrary_load_char_db(c);
    }

    #[test]
    fn belibrary_load_char_db_boundary() {
        fakes::boundary(old_load_char_db, new_load_char_db, 80, &|c, seed| {
            let mut r = prepare(c, seed, 0x0014_9bb8);
            for i in 0..0x46u32 {
                c.bus.write8(0x0044_0f00 + i, r.next_u32() as u8);
            }
            for i in 0..0x2au32 {
                put32(c, 0x0053_5b20 + 4 * i, r.next_u32());
            }
            for i in 0..0x13u32 {
                put32(c, 0x0053_05b0 + 4 * i, r.next_u32());
            }
            for i in 0..0xa2u32 {
                put32(c, 0x0053_5898 + 4 * i, r.next_u32());
            }
            for i in 0..0x154u32 {
                put32(c, 0x0053_0970 + 4 * i, r.next_u32());
            }
            for i in 0..0x96u32 {
                c.bus.write8(0x0053_08d8 + i, r.next_u32() as u8);
            }
            fill(c, &mut r, GRAB_POINTS_DB, 0x2a8 / 4);
            let file_ret = match seed % 6 {
                0 => 0,
                1 => (F + 0x10000) as u64,
                2 => 1u64 << 32,
                3 => 0xdead_beef_0000_0000u64 | (F + 0x10000) as u64,
                _ => full64(&mut r),
            };
            put64(c, CFG + CFG_FILE_RET, file_ret);
            let unwind = match seed % 40 {
                8 => 0,
                14 => 1,
                20 => 2,
                26 => 3,
                32 => 4,
                9 => 5,
                15 => 6,
                21 => 7,
                27 => 8,
                33 => 9,
                39 => 10,
                _ => NEVER,
            };
            put32(c, CFG + CFG_UNWIND, unwind);
        });
    }
}
