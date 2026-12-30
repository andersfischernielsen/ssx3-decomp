//! `beintnewrace` (backend), native (`docs/plans/single-loop.md`, cluster n23, list
//! `list-n23-be-beintnewrace-1`): the new-race settings table, the new-race interface getters,
//! the game-mode/event-type/event setters and the special-event table queries.
//!
//! The new-race settings block (`0x0053_5bc8`, 0x4c bytes; game mode byte at `+0x48`, game-type
//! byte at `+0x49`, event-type byte at `+0x4a`, selected-track word at `+0x40`), the live copy
//! (`0x0053_05b0`), the track/section/event tables (`0x0043_d950`, `0x0043_e250`, `0x0043_e254`,
//! `0x0043_e978`, `0x0043_e700`, `0x0043_e7d0`, `0x0044_0d18`, `0x0044_0b38`) and the
//! `gp`-relative event key stay in guest RAM at their real addresses and layouts, reached
//! through the named offsets below. Calls into code that is still register-level stay
//! `call_full` calls by address with whole 64-bit argument lanes, so the call logs match the
//! generated bodies' (same-unit calls included).
//!
//! Floats: none. Kernel services: none. No function is held.
//!
//! `BENewRaceInt_SetEventType` and `BENewRaceInt_SetEvent` copy their table row onto the old
//! stack frame only to read a single field (`allowed[mode]` and the record's first word); the
//! typed bodies read those fields directly from the source row before any call (the same order
//! relative to the `SetNum*`/`SetEvent` calls and the global stores). `SetEventType` halts if
//! `mode & 0xffffffff` is outside the 0x43-byte row (the old body would read beyond the copied
//! row into its own frame). Not reproduced on purpose: cycle charges, guest stack frames and
//! saved registers, the void functions' `v0` leftovers, event back-edge delivery timing (native
//! code charges no cycles; the 60 Hz boundary fixtures never make an event due), and the
//! generated loops' resume-at-head entries for `GetEventTarget` (events are checked at the same
//! loop heads with `deliver_event_here`). `SetEventType`'s row copy and `GetEventTarget`'s loops
//! are otherwise branch-for-branch equivalents of the old bodies.

use crate::abi::{arg64, ret, set_ret};
use crate::call::{Unwound, VSlot};
use crate::events::{deliver_event_here, event_due};
use crate::guest::Addr;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const SET_NUM_HUMAN_PLAYERS: u32 = 0x0014_4aa8;
const SET_NUM_AI_RIDERS: u32 = 0x0014_4d98;
const SET_NUM_EXTRA_RIDERS: u32 = 0x0014_4af8;
const SET_EVENT: u32 = 0x0014_51e8;
const GET_PLAYER_INSTANCE: u32 = 0x0014_5970;
const SHARE_SLOT0_CHAR_RECORD: u32 = 0x0014_7828;
const IS_SHARING_CHAR_RECORD: u32 = 0x0014_77e8;
const CLEAR_SHARED_CHAR_RECORD: u32 = 0x0014_7898;
const GET_SPECIAL_EVENT_FIELD6: u32 = 0x0014_5600;
const STRCPY: u32 = 0x0041_66f4;

// --- Guest data, tables and field offsets. ----------------------------------------------------

/// `D_00535BC8`: the working new-race settings (`sRaceSettings`/`sRaceInterfaceGlobal`).
const RACE_INFO: u32 = 0x0053_5bc8;
/// `D_005305B0`: the committed copy.
const LIVE_RACE_SETTINGS: u32 = 0x0053_05b0;

const RACE_TOTAL: u32 = 0x30;
const RACE_HUMAN_COUNT: u32 = 0x34;
const RACE_EXTRA_COUNT: u32 = 0x38;
const RACE_AI_COUNT: u32 = 0x3c;
const RACE_TRACK_INDEX: u32 = 0x40;
const RACE_MODE: u32 = 0x48;
const RACE_GAME_TYPE: u32 = 0x49;
const RACE_EVENT_TYPE: u32 = 0x4a;

/// `D_0043D950`: the 23-entry race/location table, 0x64-byte entries.
const TRACK_TABLE: u32 = 0x0043_d950;
const TRACK_ENTRY_STRIDE: u32 = 0x64;
const TRACK_COUNT: u32 = 23;
const TRACK_PEAK_OFF: u32 = 0x54;
const TRACK_STATION_OFF: u32 = 0x58;
const TRACK_ID_OFF: u32 = 0x5c;
const TRACK_FIELD60_OFF: u32 = 0x60;
/// `D_0043D984`: the location-file string base (`TRACK_TABLE + 0x34`).
const TRACK_FILE_BASE: u32 = 0x0043_d984;
const TRACK_STRING_SECOND_OFF: u32 = 0x10;
const TRACK_NAME_BASE: u32 = 0x0043_d954;
const TRACK_NAME_FIXED: u32 = 0x0043_e6ec;

/// `D_0043E254`: the section-entry table, 0x18-byte entries.
const SECTION_ENTRY_TABLE: u32 = 0x0043_e254;
const SECTION_ENTRY_STRIDE: u32 = 0x18;
/// `D_0043E250`: the section table, field at `+0x14`.
const SECTION_TABLE: u32 = 0x0043_e250;
const SECTION_FIELD_OFF: u32 = 0x14;

/// `D_0043E978`: the event records, 0x54 bytes each.
const EVENT_ROWS: u32 = 0x0043_e978;
const EVENT_ROW_STRIDE: u32 = 0x54;
/// `D_0043E700`: per game-type allowed-mode rows, 0x43 bytes each.
const MODE_ROWS: u32 = 0x0043_e700;
const MODE_ROW_STRIDE: u32 = 0x43;
const MODE_ROW_BYTES: u32 = 0x43;

const EVENT_NAMES: u32 = 0x0043_e97c;
const GAME_MODE_NAMES: u32 = 0x0043_e707;
const EVENT_TYPE_NAMES: u32 = 0x0043_e7d0;
const EVENT_TYPE_NAME_STRIDE: u32 = 0x3c;

/// `D_00440D18`: the special-event table, 0x14-byte entries.
const SPECIAL_EVENTS: u32 = 0x0044_0d18;
const SPECIAL_EVENT_STRIDE: u32 = 0x14;
const SPECIAL_EVENT_FIELD4: u32 = 0x04;
const SPECIAL_EVENT_FIELD6: u32 = 0x06;
const SPECIAL_EVENT_VALUES: u32 = 0x08;
const SPECIAL_EVENT_SCORE: u32 = 0x12;

/// `D_00440B38`: the 30-entry event table, 0x10-byte entries (`key` i16 at `+0`, `kind` i16 at
/// `+2`, `value` i16 at `+0xe`).
const EVENT_TABLE: u32 = 0x0044_0b38;
const EVENT_TABLE_STRIDE: u32 = 0x10;
const EVENT_TABLE_COUNT: u32 = 30;
const EVENT_TABLE_VALUE_OFF: u32 = 0xe;
/// `gp - 0x1f34`: `D_004A11BC`, the fallback event key.
const GP_EVENT_KEY_OFFSET: u32 = 0x1f34;

/// `D_0043D8F8`: per-mode/game-type AI rider limits, 0x1c-byte rows by game type and 4-byte
/// words by mode.
const AI_LIMIT_TABLE: u32 = 0x0043_d8f8;
const AI_LIMIT_ROW_STRIDE: u32 = 0x1c;
const AI_LIMIT_MODE_STRIDE: u32 = 0x04;

// --- Loop heads and continuation addresses of the old bodies. ---------------------------------

const RACE_COPY_COMMIT_HEAD: u32 = 0x0014_4948;
const RACE_COPY_COMMIT_ALIGNED: u32 = 0x0014_499c;
const RACE_COPY_RESET_HEAD: u32 = 0x0014_4a08;
const RACE_COPY_RESET_ALIGNED: u32 = 0x0014_4a5c;
const SET_HUMANS_LOOP_HEAD: u32 = 0x0014_4ad0;
const MODE_ROW_ALIGNED_HEAD: u32 = 0x0014_4eac;
const MODE_ROW_UNALIGNED_HEAD: u32 = 0x0014_4e50;
const EVENT_ROW_ALIGNED_HEAD: u32 = 0x0014_5284;
const EVENT_ROW_UNALIGNED_HEAD: u32 = 0x0014_5224;
const EVENT_TARGET_FOUND_HEAD: u32 = 0x0014_5530;
const EVENT_TARGET_FIRST_HEAD: u32 = 0x0014_5558;
const EVENT_TARGET_SECOND_HEAD: u32 = 0x0014_5598;
const FIND_TRACK_HEAD: u32 = 0x0014_4cf0;

// --- Helpers. ----------------------------------------------------------------------------------

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    Ok(icall(c, target, &Args::whole(&regs))?.v0)
}

/// The aligned/unaligned 0x20-byte chunk copy of `copy_race_settings`, followed by the old
/// 12-byte tail (`ldl/ldr` qword + `lw`). Returns the qword the old tail leaves in `v0`.
fn copy_race_settings(
    c: &mut Cpu,
    src: u32,
    dst: u32,
    head_unaligned: u32,
    head_aligned: u32,
) -> u64 {
    let aligned = ((src | dst) & 7) == 0;
    let end = src.wrapping_add(0x40);
    let mut s = src;
    let mut d = dst;
    if aligned {
        loop {
            let w0 = c.bus.read64(s);
            let w1 = c.bus.read64(s.wrapping_add(8));
            let w2 = c.bus.read64(s.wrapping_add(0x10));
            let w3 = c.bus.read64(s.wrapping_add(0x18));
            c.bus.write64(d, w0);
            c.bus.write64(d.wrapping_add(8), w1);
            c.bus.write64(d.wrapping_add(0x10), w2);
            c.bus.write64(d.wrapping_add(0x18), w3);
            s = s.wrapping_add(0x20);
            let more = s != end;
            d = d.wrapping_add(0x20);
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, head_aligned);
            }
        }
    } else {
        loop {
            let w0 = Addr(s).read_u64_unaligned(c);
            let w1 = Addr(s.wrapping_add(8)).read_u64_unaligned(c);
            let w2 = Addr(s.wrapping_add(0x10)).read_u64_unaligned(c);
            let w3 = Addr(s.wrapping_add(0x18)).read_u64_unaligned(c);
            Addr(d).write_u64_unaligned(c, w0);
            Addr(d.wrapping_add(8)).write_u64_unaligned(c, w1);
            Addr(d.wrapping_add(0x10)).write_u64_unaligned(c, w2);
            Addr(d.wrapping_add(0x18)).write_u64_unaligned(c, w3);
            s = s.wrapping_add(0x20);
            let more = s != end;
            d = d.wrapping_add(0x20);
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, head_unaligned);
            }
        }
    }
    let tail = Addr(s).read_u64_unaligned(c);
    let tail_word = c.lw(s.wrapping_add(8));
    Addr(d).write_u64_unaligned(c, tail);
    c.sw(d.wrapping_add(8), tail_word);
    tail
}

/// `this->vtable(+0xc)` slot `{+8 delta, +0xc fn}` commit call.
fn player_commit(c: &mut Cpu, player: u64) -> R<u64> {
    let at = player as u32;
    let vt = c.lw(at.wrapping_add(0xc));
    let slot = VSlot::read(c, vt, 8);
    let target = slot.func as u32;
    let this = at.wrapping_add(slot.delta as u32);
    call_full(c, target, [sx(this), 0, 0, 0, 0, 0, 0, 0])
}

/// The byte at `RACE_INFO + offset` as the old `lb` leaves it in a `u32`.
#[inline]
fn race_lb_u32(c: &mut Cpu, off: u32) -> u32 {
    c.lb(RACE_INFO.wrapping_add(off)) as u32
}

// --- 0x00144928 BENewRaceInt_Commit. -----------------------------------------------------------

/// `void BENewRaceInt_Commit(void)` (0x144928): copy the working race settings (`0x535bc8`)
/// over the live copy (`0x5305b0`), 0x4c bytes. Leaves the old tail qword in `v0`.
pub fn be_new_race_int_commit(c: &mut Cpu) -> u64 {
    copy_race_settings(
        c,
        RACE_INFO,
        LIVE_RACE_SETTINGS,
        RACE_COPY_COMMIT_HEAD,
        RACE_COPY_COMMIT_ALIGNED,
    )
}

// --- 0x001449e8 BENewRaceInt_Reset. ------------------------------------------------------------

/// `void BENewRaceInt_Reset(void)` (0x1449e8): copy the live race settings (`0x5305b0`) back
/// over the working ones (`0x535bc8`), 0x4c bytes. Leaves the old tail qword in `v0`.
pub fn be_new_race_int_reset(c: &mut Cpu) -> u64 {
    copy_race_settings(
        c,
        LIVE_RACE_SETTINGS,
        RACE_INFO,
        RACE_COPY_RESET_HEAD,
        RACE_COPY_RESET_ALIGNED,
    )
}

// --- 0x00144aa8 BENewRaceInt_SetNumHumanPlayers. -----------------------------------------------

/// `void BENewRaceInt_SetNumHumanPlayers(BENewRaceInt* self, int n)` (0x144aa8): store `n` at
/// `+0x34`, total = `n + [+0x3c] + [+0x38]` at `+0x30`, then write the running counter 0..5
/// into the six rider-slot pairs at `+0..+0x14` and `+0x18..+0x2c`. Leaves `v0 = 0`.
pub fn be_new_race_int_set_num_human_players(c: &mut Cpu, n: u64) {
    let local = c.lw(RACE_INFO.wrapping_add(RACE_AI_COUNT)) as u32;
    let extra = c.lw(RACE_INFO.wrapping_add(RACE_EXTRA_COUNT)) as u32;
    let total = (n as u32).wrapping_add(local).wrapping_add(extra);
    c.sw(RACE_INFO.wrapping_add(RACE_HUMAN_COUNT), n);
    c.sw(RACE_INFO.wrapping_add(RACE_TOTAL), total as u64);
    for i in 0..6u32 {
        c.sw(RACE_INFO.wrapping_add(4 * i), i as u64);
        c.sw(RACE_INFO.wrapping_add(0x18 + 4 * i), i as u64);
        if i + 1 < 6 && event_due(c) {
            deliver_event_here(c, SET_HUMANS_LOOP_HEAD);
        }
    }
}

// --- 0x00144b20 BENewRaceInt_SetTrackStrings. --------------------------------------------------

/// `void BENewRaceInt_SetTrackStrings(void* self, const char* name)` (0x144b20): copy `name`
/// into the selected track's three string buffers (`0x43d984 + index*100`, `+0x10`, and
/// `0x43d954 + index*100`) and the fixed buffer `0x43e6ec`. The track index is re-read before
/// each of the first three `strcpy` calls. Returns the last `strcpy`'s `v0`.
pub fn be_new_race_int_set_track_strings(c: &mut Cpu, name: u64) -> R<u64> {
    let index = c.lw(RACE_INFO.wrapping_add(RACE_TRACK_INDEX)) as u32;
    let dst = TRACK_FILE_BASE.wrapping_add(index.wrapping_mul(TRACK_ENTRY_STRIDE));
    let _ = call_full(c, STRCPY, [sx(dst), name, 0, 0, 0, 0, 0, 0])?;

    let index = c.lw(RACE_INFO.wrapping_add(RACE_TRACK_INDEX)) as u32;
    let dst = TRACK_FILE_BASE
        .wrapping_add(TRACK_STRING_SECOND_OFF)
        .wrapping_add(index.wrapping_mul(TRACK_ENTRY_STRIDE));
    let _ = call_full(c, STRCPY, [sx(dst), name, 0, 0, 0, 0, 0, 0])?;

    let index = c.lw(RACE_INFO.wrapping_add(RACE_TRACK_INDEX)) as u32;
    let dst = TRACK_NAME_BASE.wrapping_add(index.wrapping_mul(TRACK_ENTRY_STRIDE));
    let _ = call_full(c, STRCPY, [sx(dst), name, 0, 0, 0, 0, 0, 0])?;

    call_full(c, STRCPY, [sx(TRACK_NAME_FIXED), name, 0, 0, 0, 0, 0, 0])
}

// --- 0x00144be0 BENewRaceInt_GetTrack. ---------------------------------------------------------

/// `BETrack* BENewRaceInt_GetTrack(void)` (0x144be0): the selected-track word at `0x535c08`.
pub fn be_new_race_int_get_track(c: &mut Cpu) -> u32 {
    c.lw(RACE_INFO.wrapping_add(RACE_TRACK_INDEX)) as u32
}

// --- 0x00144bf0 BENewRaceInt_GetTrackName. -----------------------------------------------------

/// `char* BENewRaceInt_GetTrackName(void* self, int index)` (0x144bf0): the name at
/// `0x43d954 + selectedTrack * 100` (the old body ignores its second argument and uses the
/// selected-track word at `0x535c08`).
pub fn be_new_race_int_get_track_name(c: &mut Cpu) -> u32 {
    let index = c.lw(RACE_INFO.wrapping_add(RACE_TRACK_INDEX)) as u32;
    TRACK_NAME_BASE.wrapping_add(index.wrapping_mul(TRACK_ENTRY_STRIDE))
}

// --- 0x00144c48 BENewRaceInt_GetTrackCodeByIndex. ---------------------------------------------

/// `char* BENewRaceInt_GetTrackCodeByIndex(void* self, int index)` (0x144c48): the location
/// file at `0x43d984 + index * 100`.
pub fn be_new_race_int_get_track_code_by_index(_c: &mut Cpu, index: u32) -> u32 {
    TRACK_FILE_BASE.wrapping_add(index.wrapping_mul(TRACK_ENTRY_STRIDE))
}

// --- 0x00144c60 BENewRaceInt_GetTrackNameByIndex. ---------------------------------------------

/// `char* BENewRaceInt_GetTrackNameByIndex(void* self, int index)` (0x144c60): the location
/// name at `0x43d954 + index * 100`.
pub fn be_new_race_int_get_track_name_by_index(_c: &mut Cpu, index: u32) -> u32 {
    TRACK_NAME_BASE.wrapping_add(index.wrapping_mul(TRACK_ENTRY_STRIDE))
}

// --- 0x00144c78 BENewRaceInt_GetTrackPeakByIndex. ---------------------------------------------

/// `int BENewRaceInt_GetTrackPeakByIndex(void* self, int index)` (0x144c78): the word at
/// `+0x54` of the race-table entry selected by `index`.
pub fn be_new_race_int_get_track_peak_by_index(c: &mut Cpu, index: u32) -> u32 {
    let at = TRACK_TABLE
        .wrapping_add(index.wrapping_mul(TRACK_ENTRY_STRIDE))
        .wrapping_add(TRACK_PEAK_OFF);
    c.lw(at) as u32
}

// --- 0x00144cc0 BENewRaceInt_IsStationTrackByIndex. -------------------------------------------

/// `int BENewRaceInt_IsStationTrackByIndex(void* self, int index)` (0x144cc0): the word at
/// `+0x58` of the race-table entry selected by `index`.
pub fn benewraceint_is_station_track_by_index(c: &mut Cpu, index: u32) -> u32 {
    let at = TRACK_TABLE
        .wrapping_add(index.wrapping_mul(TRACK_ENTRY_STRIDE))
        .wrapping_add(TRACK_STATION_OFF);
    c.lw(at) as u32
}

// --- 0x00144ce0 BENewRaceInt_FindTrackById. ----------------------------------------------------

/// `int BENewRaceInt_FindTrackById(int id)` (0x144ce0): scan the 23 race-table entries for the
/// one whose `+0x5c` word (whole sign-extended 64-bit value) equals the whole 64-bit `id`;
/// return its first word, else 22.
pub fn be_new_race_int_find_track_by_id(c: &mut Cpu, id: u64) -> u32 {
    let limit = TRACK_TABLE.wrapping_add(TRACK_COUNT * TRACK_ENTRY_STRIDE);
    let mut entry = TRACK_TABLE;
    let mut word = c.lw(entry.wrapping_add(TRACK_ID_OFF));
    loop {
        if word != id {
            entry = entry.wrapping_add(TRACK_ENTRY_STRIDE);
            let more = (entry as i32 as i64) < (limit as i32 as i64);
            if more {
                word = c.lw(entry.wrapping_add(TRACK_ID_OFF));
                if event_due(c) {
                    deliver_event_here(c, FIND_TRACK_HEAD);
                }
            } else {
                return TRACK_COUNT - 1;
            }
        } else {
            return c.lw(entry) as u32;
        }
    }
}

// --- 0x00144d18 BENewRaceInt_GetTrackField60. -------------------------------------------------

/// `int BENewRaceInt_GetTrackField60(void* self, int index)` (0x144d18): the word at `+0x60`
/// of the race-table entry selected by `index`.
pub fn benewraceint_get_track_field60(c: &mut Cpu, index: u32) -> u32 {
    let at = TRACK_TABLE
        .wrapping_add(index.wrapping_mul(TRACK_ENTRY_STRIDE))
        .wrapping_add(TRACK_FIELD60_OFF);
    c.lw(at) as u32
}

// --- 0x00144d38 BENewRaceInt_GetSectionEntry. -------------------------------------------------

/// `BENewRaceSection* BENewRaceInt_GetSectionEntry(void* self, int index)` (0x144d38): the
/// address `0x43e254 + index * 0x18`.
pub fn benewraceint_get_section_entry(_c: &mut Cpu, index: u32) -> u32 {
    SECTION_ENTRY_TABLE.wrapping_add(index.wrapping_mul(SECTION_ENTRY_STRIDE))
}

// --- 0x00144d50 BENewRaceInt_GetSectionField10. ------------------------------------------------

/// `int BENewRaceInt_GetSectionField10(void* self, int index)` (0x144d50): the word at `+0x14`
/// of the section-table entry selected by `index` (`0x43e250 + index * 0x18`).
pub fn benewraceint_get_section_field10(c: &mut Cpu, index: u32) -> u32 {
    let at = SECTION_TABLE
        .wrapping_add(index.wrapping_mul(SECTION_ENTRY_STRIDE))
        .wrapping_add(SECTION_FIELD_OFF);
    c.lw(at) as u32
}

// --- 0x00144d70 BENewRaceInt_SetRiderSlot. ----------------------------------------------------

/// `void BENewRaceInt_SetRiderSlot(void* self, int slot, int rider)` (0x144d70):
/// `riders[slot] = rider` at `0x535bc8 + slot*4` and `riderSlots[rider] = slot` at
/// `0x535bc8 + rider*4 + 0x18`. Leaves the first slot address in `v0`.
pub fn be_new_race_int_set_rider_slot(c: &mut Cpu, slot: u64, rider: u64) -> u32 {
    let slot32 = slot as u32;
    let rider32 = rider as u32;
    let riders = RACE_INFO.wrapping_add(slot32.wrapping_mul(4));
    let slots = RACE_INFO.wrapping_add(rider32.wrapping_mul(4));
    c.sw(riders, rider);
    c.sw(slots.wrapping_add(0x18), slot);
    riders
}

// --- 0x00144d98 BENewRaceInt_SetNumAIRiders. ---------------------------------------------------

/// `bool BENewRaceInt_SetNumAIRiders(BENewRaceInt* self, int count)` (0x144d98): store the AI
/// count at `+0x3c`, total = `[+0x34] + count + [+0x38]` at `+0x30`, then report whether the
/// limit selected by the game-type (`+0x49`) and game-mode (`+0x48`) bytes is at least the whole
/// 64-bit `count` (i.e. `!(limit < count)`).
pub fn be_new_race_int_set_num_ai_riders(c: &mut Cpu, count: u64) -> u32 {
    let game_type = race_lb_u32(c, RACE_GAME_TYPE);
    let mode = race_lb_u32(c, RACE_MODE);
    let scaled = game_type.wrapping_mul(AI_LIMIT_ROW_STRIDE);
    let base = c.lw(RACE_INFO.wrapping_add(RACE_HUMAN_COUNT)) as u32;
    let extra = c.lw(RACE_INFO.wrapping_add(RACE_EXTRA_COUNT)) as u32;
    let mode_offset = mode.wrapping_mul(AI_LIMIT_MODE_STRIDE);
    let total = base.wrapping_add(count as u32).wrapping_add(extra);
    c.sw(RACE_INFO.wrapping_add(RACE_AI_COUNT), count);
    c.sw(RACE_INFO.wrapping_add(RACE_TOTAL), total as u64);
    let at = AI_LIMIT_TABLE
        .wrapping_add(mode_offset)
        .wrapping_add(scaled);
    let loaded = c.lw(at);
    let less = loaded < count;
    (less as u32) ^ 1
}

// --- 0x00144df0 BENewRaceInt_SetEventType. ----------------------------------------------------

/// `bool BENewRaceInt_SetEventType(BENewRaceInt* self, int mode)` (0x144df0): if the current
/// game type's allowed-mode row admits `mode` (`allowed[mode] == 1`), switch to it and set the
/// rider counts for modes 0..6; entering/leaving mode 4 shares/un-shares player 1's character
/// record. Returns 1 when allowed, 0 otherwise.
pub fn be_new_race_int_set_event_type(c: &mut Cpu, this: u64, mode: u64) -> R<u64> {
    let game_type_row = race_lb_u32(c, RACE_GAME_TYPE);
    let row = MODE_ROWS.wrapping_add(game_type_row.wrapping_mul(MODE_ROW_STRIDE));
    let mode_low = mode as u32;
    if mode_low >= MODE_ROW_BYTES {
        c.fatal(
            0x0014_4df0,
            "BENewRaceInt_SetEventType mode outside the 0x43-byte mode row",
        );
        return Ok(0);
    }
    // The old body copies the 0x43-byte row to its frame in two 0x20 chunks plus a 3-byte
    // tail, with an event check between the chunks; keep the same read/event order in a typed
    // local row.
    let mut row_bytes = [0u8; MODE_ROW_BYTES as usize];
    for i in 0..0x20usize {
        row_bytes[i] = c.bus.read8(row.wrapping_add(i as u32));
    }
    if event_due(c) {
        let head = if (row & 7) == 0 {
            MODE_ROW_ALIGNED_HEAD
        } else {
            MODE_ROW_UNALIGNED_HEAD
        };
        deliver_event_here(c, head);
    }
    for i in 0x20..MODE_ROW_BYTES as usize {
        row_bytes[i] = c.bus.read8(row.wrapping_add(i as u32));
    }
    let allowed_byte = row_bytes[mode_low as usize];
    let game_type = c.lb(RACE_INFO.wrapping_add(RACE_GAME_TYPE));
    let (humans, ai) = if game_type == 2 {
        (2u64, 4u64)
    } else {
        (1u64, 5u64)
    };
    let allowed = allowed_byte == 1;
    if !allowed {
        return Ok(0);
    }

    if mode == 4 {
        c.sb(RACE_INFO.wrapping_add(RACE_MODE), mode);
        let _ = call_full(c, SET_NUM_HUMAN_PLAYERS, [this, 1, 0, 0, 0, 0, 0, 0])?;
        let _ = call_full(c, SET_NUM_AI_RIDERS, [this, 0, 0, 0, 0, 0, 0, 0])?;
        let _ = call_full(c, SET_NUM_EXTRA_RIDERS, [this, 1, 0, 0, 0, 0, 0, 0])?;
        let player = call_full(c, GET_PLAYER_INSTANCE, [0; 8])?;
        let _ = call_full(c, SHARE_SLOT0_CHAR_RECORD, [1, 0, 0, 0, 0, 0, 0, 0])?;
        let _ = player_commit(c, player)?;
    } else {
        let current = c.lb(RACE_INFO.wrapping_add(RACE_MODE));
        if current == 4 {
            let _ = call_full(c, SET_NUM_HUMAN_PLAYERS, [this, humans, 0, 0, 0, 0, 0, 0])?;
            let _ = call_full(c, SET_NUM_AI_RIDERS, [this, 0, 0, 0, 0, 0, 0, 0])?;
            let _ = call_full(c, SET_NUM_EXTRA_RIDERS, [this, 0, 0, 0, 0, 0, 0, 0])?;
            let player = call_full(c, GET_PLAYER_INSTANCE, [0; 8])?;
            let sharing = call_full(c, IS_SHARING_CHAR_RECORD, [1, 0, 0, 0, 0, 0, 0, 0])?;
            if sharing != 0 {
                let _ = call_full(c, CLEAR_SHARED_CHAR_RECORD, [player, 1, 0, 0, 0, 0, 0, 0])?;
                let _ = player_commit(c, player)?;
            }
        }
    }

    c.sb(RACE_INFO.wrapping_add(RACE_MODE), mode);
    let free_ride = mode == 3 || mode == 5 || mode == 6;
    if free_ride {
        let _ = call_full(c, SET_NUM_HUMAN_PLAYERS, [this, humans, 0, 0, 0, 0, 0, 0])?;
        let event = c.lbu(RACE_INFO.wrapping_add(RACE_EVENT_TYPE));
        let one_ai = if event == 4 || event == 5 {
            c.lb(RACE_INFO.wrapping_add(RACE_GAME_TYPE)) != 2
        } else {
            false
        };
        let ai_count = if one_ai { 1u64 } else { 0u64 };
        let _ = call_full(c, SET_NUM_AI_RIDERS, [this, ai_count, 0, 0, 0, 0, 0, 0])?;
        let _ = call_full(c, SET_NUM_EXTRA_RIDERS, [this, 0, 0, 0, 0, 0, 0, 0])?;
    }

    if mode == 0 {
        let _ = call_full(c, SET_NUM_HUMAN_PLAYERS, [this, humans, 0, 0, 0, 0, 0, 0])?;
        let _ = call_full(c, SET_NUM_AI_RIDERS, [this, ai, 0, 0, 0, 0, 0, 0])?;
        let _ = call_full(c, SET_NUM_EXTRA_RIDERS, [this, 0, 0, 0, 0, 0, 0, 0])?;
    }
    if mode == 1 {
        let _ = call_full(c, SET_NUM_HUMAN_PLAYERS, [this, humans, 0, 0, 0, 0, 0, 0])?;
        let _ = call_full(c, SET_NUM_AI_RIDERS, [this, 1, 0, 0, 0, 0, 0, 0])?;
        let _ = call_full(c, SET_NUM_EXTRA_RIDERS, [this, 0, 0, 0, 0, 0, 0, 0])?;
    }
    if mode == 5 {
        let _ = call_full(c, SET_EVENT, [this, 4, 0, 0, 0, 0, 0, 0])?;
    }
    Ok(1)
}

// --- 0x001451e8 BENewRaceInt_SetEvent. --------------------------------------------------------

/// `bool BENewRaceInt_SetEvent(BENewRaceInt* self, int event)` (0x1451e8): store the event type,
/// give event types 4 and 5 one AI rider (none in two-player games), and report whether the
/// event record's first word equals the current game-mode byte (both sign-extended 32-bit
/// loads, compared in 64 bits). The record word is copied before the `SetNumAIRiders` call.
pub fn be_new_race_int_set_event(c: &mut Cpu, this: u64, event: u64) -> R<u64> {
    let row = EVENT_ROWS.wrapping_add((event as u32).wrapping_mul(EVENT_ROW_STRIDE));
    let record_kind = c.lw(row);
    if event_due(c) {
        let head = if (row & 7) == 0 {
            EVENT_ROW_ALIGNED_HEAD
        } else {
            EVENT_ROW_UNALIGNED_HEAD
        };
        deliver_event_here(c, head);
    }
    c.sb(RACE_INFO.wrapping_add(RACE_EVENT_TYPE), event);
    let below6 = (event as i64) < 6;
    if below6 && (event as i64) >= 4 {
        let game_type = c.lb(RACE_INFO.wrapping_add(RACE_GAME_TYPE));
        let count = if game_type == 2 { 0u64 } else { 1u64 };
        let _ = call_full(c, SET_NUM_AI_RIDERS, [this, count, 0, 0, 0, 0, 0, 0])?;
    }
    let mode_byte = c.lb(RACE_INFO.wrapping_add(RACE_MODE));
    let same = (record_kind ^ mode_byte) < 1;
    Ok(same as u64)
}

// --- 0x00145108 BENewRaceInt_SetGameMode. -----------------------------------------------------

/// `void BENewRaceInt_SetGameMode(void* self, int mode)` (0x145108): store the mode byte at
/// `+0x49`, then for modes 0, 1 and 2 set the human/AI rider counts; mode 1 checks the AI count
/// at `+0x3c` (reloading it after a negative value's `SetNumAIRiders(0)` call).
pub fn be_new_race_int_set_game_mode(c: &mut Cpu, this: u64, mode: u64) -> R<()> {
    c.sb(RACE_INFO.wrapping_add(RACE_GAME_TYPE), mode);
    let case = if mode == 1 {
        1
    } else if (mode as i64) < 2 {
        if mode == 0 {
            0
        } else {
            return Ok(());
        }
    } else if mode == 2 {
        2
    } else {
        return Ok(());
    };
    match case {
        0 => {
            let _ = call_full(c, SET_NUM_HUMAN_PLAYERS, [this, 1, 0, 0, 0, 0, 0, 0])?;
            let _ = call_full(c, SET_NUM_AI_RIDERS, [this, 0, 0, 0, 0, 0, 0, 0])?;
        }
        1 => {
            let _ = call_full(c, SET_NUM_HUMAN_PLAYERS, [this, 1, 0, 0, 0, 0, 0, 0])?;
            let value = c.lw(RACE_INFO.wrapping_add(RACE_AI_COUNT));
            let nonnegative = (value as i64) >= 0;
            let mut below6 = (value as i64) < 6;
            if !nonnegative {
                let _ = call_full(c, SET_NUM_AI_RIDERS, [this, 0, 0, 0, 0, 0, 0, 0])?;
                let value = c.lw(RACE_INFO.wrapping_add(RACE_AI_COUNT));
                below6 = (value as i64) < 6;
            }
            if !below6 {
                let _ = call_full(c, SET_NUM_AI_RIDERS, [this, 5, 0, 0, 0, 0, 0, 0])?;
            }
        }
        _ => {
            let _ = call_full(c, SET_NUM_HUMAN_PLAYERS, [this, 2, 0, 0, 0, 0, 0, 0])?;
            let _ = call_full(c, SET_NUM_AI_RIDERS, [this, 0, 0, 0, 0, 0, 0, 0])?;
        }
    }
    Ok(())
}

// --- 0x00145340 BENewRaceInt_GetEventName. ----------------------------------------------------

/// `char* BENewRaceInt_GetEventName(void* self)` (0x145340): `0x43e97c + event * 0x54`, the
/// event-type byte at `+0x4a` sign-extended.
pub fn be_new_race_int_get_event_name(c: &mut Cpu) -> u32 {
    let event = race_lb_u32(c, RACE_EVENT_TYPE);
    EVENT_NAMES.wrapping_add(event.wrapping_mul(EVENT_ROW_STRIDE))
}

// --- 0x00145378 BENewRaceInt_GetGameModeName. --------------------------------------------------

/// `char* BENewRaceInt_GetGameModeName(void* self)` (0x145378): `0x43e707 + mode * 0x43`, the
/// mode byte at `+0x49` sign-extended.
pub fn be_new_race_int_get_game_mode_name(c: &mut Cpu) -> u32 {
    let mode = race_lb_u32(c, RACE_GAME_TYPE);
    GAME_MODE_NAMES.wrapping_add(mode.wrapping_mul(MODE_ROW_STRIDE))
}

// --- 0x00145398 BENewRaceInt_GetEventTypeName. -------------------------------------------------

/// `char* BENewRaceInt_GetEventTypeName(void* self)` (0x145398): `0x43e7d0 + mode * 0x3c`, the
/// byte at `+0x48` sign-extended.
pub fn be_new_race_int_get_event_type_name(c: &mut Cpu) -> u32 {
    let mode = race_lb_u32(c, RACE_MODE);
    EVENT_TYPE_NAMES.wrapping_add(mode.wrapping_mul(EVENT_TYPE_NAME_STRIDE))
}

// --- 0x001453b8 BENewRaceInt_GetEventTypeNameByIndex. -----------------------------------------

/// `char* BENewRaceInt_GetEventTypeNameByIndex(void* self, int index)` (0x1453b8):
/// `0x43e7d0 + index * 0x3c`.
pub fn be_new_race_int_get_event_type_name_by_index(_c: &mut Cpu, index: u32) -> u32 {
    EVENT_TYPE_NAMES.wrapping_add(index.wrapping_mul(EVENT_TYPE_NAME_STRIDE))
}

// --- 0x001454f8 BENewRaceInt_GetEventTarget. ---------------------------------------------------

/// `int BENewRaceInt_GetEventTarget(BENewRaceInt* self, int kind)` (0x1454f8): for event types
/// 6..11 return `GetSpecialEventField6(self, (int8)event, kind)`; otherwise scan the 30-entry
/// event table for the current key (`[self+0x40]`, sign-extended) and kind (0 becomes 1),
/// returning the entry's `+0xe` halfword, then scan it for the `gp - 0x1f34` key; else -1.
pub fn benewraceint_get_event_target(c: &mut Cpu, this: u64, kind: u64) -> R<u64> {
    let event = c.lbu(RACE_INFO.wrapping_add(RACE_EVENT_TYPE));
    if (6..=11).contains(&event) {
        let event_arg = (event as u8 as i8 as i64) as u64;
        return call_full(
            c,
            GET_SPECIAL_EVENT_FIELD6,
            [this, event_arg, kind, RACE_INFO as u64, 0, 0, 0, 0],
        );
    }
    let key = c.lw(RACE_INFO.wrapping_add(RACE_TRACK_INDEX));
    let kind = if kind == 0 { 1 } else { kind };
    for i in 0..EVENT_TABLE_COUNT {
        let entry = EVENT_TABLE.wrapping_add(i.wrapping_mul(EVENT_TABLE_STRIDE));
        if c.lh(entry) == key && c.lh(entry.wrapping_add(2)) == kind {
            if event_due(c) {
                deliver_event_here(c, EVENT_TARGET_FOUND_HEAD);
            }
            return Ok(c.lh(entry.wrapping_add(EVENT_TABLE_VALUE_OFF)));
        }
        if i + 1 < EVENT_TABLE_COUNT && event_due(c) {
            deliver_event_here(c, EVENT_TARGET_FIRST_HEAD);
        }
    }
    let gp = c.g[GP][0] as u32;
    let fallback_key = c.lw(gp.wrapping_sub(GP_EVENT_KEY_OFFSET));
    for i in 0..EVENT_TABLE_COUNT {
        let entry = EVENT_TABLE.wrapping_add(i.wrapping_mul(EVENT_TABLE_STRIDE));
        if c.lh(entry) == fallback_key && c.lh(entry.wrapping_add(2)) == kind {
            if event_due(c) {
                deliver_event_here(c, EVENT_TARGET_FOUND_HEAD);
            }
            return Ok(c.lh(entry.wrapping_add(EVENT_TABLE_VALUE_OFF)));
        }
        if i + 1 < EVENT_TABLE_COUNT && event_due(c) {
            deliver_event_here(c, EVENT_TARGET_SECOND_HEAD);
        }
    }
    Ok(u64::MAX)
}

// --- 0x001455d0 BENewRaceInt_GetSpecialEventField4. -------------------------------------------

/// `unsigned short BENewRaceInt_GetSpecialEventField4(void* self, int event, int index)`
/// (0x1455d0): the u16 at `+4` of `D_00440D18[index + (event - 6) * 3]`.
pub fn benew_race_int_get_special_event_field4(c: &mut Cpu, event: u32, index: u32) -> u32 {
    let e = event.wrapping_sub(6);
    let idx = index.wrapping_add(e.wrapping_mul(3));
    let at = SPECIAL_EVENTS
        .wrapping_add(idx.wrapping_mul(SPECIAL_EVENT_STRIDE))
        .wrapping_add(SPECIAL_EVENT_FIELD4);
    c.lhu(at) as u32
}

// --- 0x00145600 BENewRaceInt_GetSpecialEventField6. -------------------------------------------

/// `unsigned short BENewRaceInt_GetSpecialEventField6(void* self, int event, int index)`
/// (0x145600): the u16 at `+6` of `D_00440D18[index + (event - 6) * 3]`.
pub fn benew_race_int_get_special_event_field6(c: &mut Cpu, event: u32, index: u32) -> u32 {
    let e = event.wrapping_sub(6);
    let idx = index.wrapping_add(e.wrapping_mul(3));
    let at = SPECIAL_EVENTS
        .wrapping_add(idx.wrapping_mul(SPECIAL_EVENT_STRIDE))
        .wrapping_add(SPECIAL_EVENT_FIELD6);
    c.lhu(at) as u32
}

// --- 0x00145630 BENewRaceInt_GetSpecialEventScore. -------------------------------------------

/// `int BENewRaceInt_GetSpecialEventScore(void* self, int event, int index)` (0x145630):
/// `D_00440D18[index + (event - 6) * 3].+0x12 * 100` (low 32 bits, sign-extended).
pub fn be_new_race_int_get_special_event_score(c: &mut Cpu, event: u32, index: u32) -> u32 {
    let e = event.wrapping_sub(6);
    let idx = index.wrapping_add(e.wrapping_mul(3));
    let at = SPECIAL_EVENTS
        .wrapping_add(idx.wrapping_mul(SPECIAL_EVENT_STRIDE))
        .wrapping_add(SPECIAL_EVENT_SCORE);
    let score = c.lhu(at) as u32;
    score.wrapping_mul(100)
}

// --- 0x00145668 BENewRaceInt_GetSpecialEventValue. --------------------------------------------

/// `int BENewRaceInt_GetSpecialEventValue(void* self, int event, int index, int k)`
/// (0x145668): the u16 `k` of `D_00440D18[index + (event - 6) * 3].+0x8[k]`.
pub fn be_new_race_int_get_special_event_value(c: &mut Cpu, event: u32, index: u32, k: u32) -> u32 {
    let e = event.wrapping_sub(6);
    let idx = index.wrapping_add(e.wrapping_mul(3));
    let at = SPECIAL_EVENTS
        .wrapping_add(idx.wrapping_mul(SPECIAL_EVENT_STRIDE))
        .wrapping_add(SPECIAL_EVENT_VALUES)
        .wrapping_add(k.wrapping_mul(2));
    c.lhu(at) as u32
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_be_new_race_int_commit(c: &mut Cpu) {
    adapt(c, e_be_new_race_int_commit)
}

fn e_be_new_race_int_commit(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::raw(be_new_race_int_commit(c)))
}

fn a_be_new_race_int_reset(c: &mut Cpu) {
    adapt(c, e_be_new_race_int_reset)
}

fn e_be_new_race_int_reset(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::raw(be_new_race_int_reset(c)))
}

fn a_be_new_race_int_set_num_human_players(c: &mut Cpu) {
    be_new_race_int_set_num_human_players(c, arg64(c, 1));
    set_ret(c, 0);
    ret(c);
}

fn a_be_new_race_int_set_track_strings(c: &mut Cpu) {
    adapt(c, e_be_new_race_int_set_track_strings)
}

fn e_be_new_race_int_set_track_strings(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(be_new_race_int_set_track_strings(c, a.d(1))?))
}

fn a_be_new_race_int_get_track(c: &mut Cpu) {
    adapt(c, e_be_new_race_int_get_track)
}

fn e_be_new_race_int_get_track(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(be_new_race_int_get_track(c)))
}

fn a_be_new_race_int_get_track_name(c: &mut Cpu) {
    adapt(c, e_be_new_race_int_get_track_name)
}

fn e_be_new_race_int_get_track_name(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(be_new_race_int_get_track_name(c)))
}

fn a_be_new_race_int_get_track_code_by_index(c: &mut Cpu) {
    adapt(c, e_be_new_race_int_get_track_code_by_index)
}

fn e_be_new_race_int_get_track_code_by_index(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(be_new_race_int_get_track_code_by_index(
        c,
        a.w(1),
    )))
}

fn a_be_new_race_int_get_track_name_by_index(c: &mut Cpu) {
    adapt(c, e_be_new_race_int_get_track_name_by_index)
}

fn e_be_new_race_int_get_track_name_by_index(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(be_new_race_int_get_track_name_by_index(
        c,
        a.w(1),
    )))
}

fn a_be_new_race_int_get_track_peak_by_index(c: &mut Cpu) {
    adapt(c, e_be_new_race_int_get_track_peak_by_index)
}

fn e_be_new_race_int_get_track_peak_by_index(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(be_new_race_int_get_track_peak_by_index(
        c,
        a.w(1),
    )))
}

fn a_benewraceint_is_station_track_by_index(c: &mut Cpu) {
    adapt(c, e_benewraceint_is_station_track_by_index)
}

fn e_benewraceint_is_station_track_by_index(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(benewraceint_is_station_track_by_index(c, a.w(1))))
}

fn a_be_new_race_int_find_track_by_id(c: &mut Cpu) {
    adapt(c, e_be_new_race_int_find_track_by_id)
}

fn e_be_new_race_int_find_track_by_id(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(be_new_race_int_find_track_by_id(c, a.d(1))))
}

fn a_benewraceint_get_track_field60(c: &mut Cpu) {
    adapt(c, e_benewraceint_get_track_field60)
}

fn e_benewraceint_get_track_field60(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(benewraceint_get_track_field60(c, a.w(1))))
}

fn a_benewraceint_get_section_entry(c: &mut Cpu) {
    adapt(c, e_benewraceint_get_section_entry)
}

fn e_benewraceint_get_section_entry(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(benewraceint_get_section_entry(c, a.w(1))))
}

fn a_benewraceint_get_section_field10(c: &mut Cpu) {
    adapt(c, e_benewraceint_get_section_field10)
}

fn e_benewraceint_get_section_field10(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(benewraceint_get_section_field10(c, a.w(1))))
}

fn a_be_new_race_int_set_rider_slot(c: &mut Cpu) {
    adapt(c, e_be_new_race_int_set_rider_slot)
}

fn e_be_new_race_int_set_rider_slot(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(be_new_race_int_set_rider_slot(c, a.d(1), a.d(2))))
}

fn a_be_new_race_int_set_num_ai_riders(c: &mut Cpu) {
    adapt(c, e_be_new_race_int_set_num_ai_riders)
}

fn e_be_new_race_int_set_num_ai_riders(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(be_new_race_int_set_num_ai_riders(c, a.d(1))))
}

fn a_be_new_race_int_set_event_type(c: &mut Cpu) {
    adapt(c, e_be_new_race_int_set_event_type)
}

fn e_be_new_race_int_set_event_type(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(be_new_race_int_set_event_type(c, a.d(0), a.d(1))?))
}

fn a_be_new_race_int_set_event(c: &mut Cpu) {
    adapt(c, e_be_new_race_int_set_event)
}

fn e_be_new_race_int_set_event(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(be_new_race_int_set_event(c, a.d(0), a.d(1))?))
}

fn a_be_new_race_int_set_game_mode(c: &mut Cpu) {
    adapt(c, e_be_new_race_int_set_game_mode)
}

fn e_be_new_race_int_set_game_mode(c: &mut Cpu, a: &Args) -> Done {
    be_new_race_int_set_game_mode(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_be_new_race_int_get_event_name(c: &mut Cpu) {
    adapt(c, e_be_new_race_int_get_event_name)
}

fn e_be_new_race_int_get_event_name(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(be_new_race_int_get_event_name(c)))
}

fn a_be_new_race_int_get_game_mode_name(c: &mut Cpu) {
    adapt(c, e_be_new_race_int_get_game_mode_name)
}

fn e_be_new_race_int_get_game_mode_name(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(be_new_race_int_get_game_mode_name(c)))
}

fn a_be_new_race_int_get_event_type_name(c: &mut Cpu) {
    adapt(c, e_be_new_race_int_get_event_type_name)
}

fn e_be_new_race_int_get_event_type_name(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(be_new_race_int_get_event_type_name(c)))
}

fn a_be_new_race_int_get_event_type_name_by_index(c: &mut Cpu) {
    adapt(c, e_be_new_race_int_get_event_type_name_by_index)
}

fn e_be_new_race_int_get_event_type_name_by_index(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(be_new_race_int_get_event_type_name_by_index(
        c,
        a.w(1),
    )))
}

fn a_benewraceint_get_event_target(c: &mut Cpu) {
    adapt(c, e_benewraceint_get_event_target)
}

fn e_benewraceint_get_event_target(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(benewraceint_get_event_target(c, a.d(0), a.d(1))?))
}

fn a_benew_race_int_get_special_event_field4(c: &mut Cpu) {
    adapt(c, e_benew_race_int_get_special_event_field4)
}

fn e_benew_race_int_get_special_event_field4(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(
        benew_race_int_get_special_event_field4(c, a.w(1), a.w(2)) as u64,
    ))
}

fn a_benew_race_int_get_special_event_field6(c: &mut Cpu) {
    adapt(c, e_benew_race_int_get_special_event_field6)
}

fn e_benew_race_int_get_special_event_field6(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(
        benew_race_int_get_special_event_field6(c, a.w(1), a.w(2)) as u64,
    ))
}

fn a_be_new_race_int_get_special_event_score(c: &mut Cpu) {
    adapt(c, e_be_new_race_int_get_special_event_score)
}

fn e_be_new_race_int_get_special_event_score(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(be_new_race_int_get_special_event_score(
        c,
        a.w(1),
        a.w(2),
    )))
}

fn a_be_new_race_int_get_special_event_value(c: &mut Cpu) {
    adapt(c, e_be_new_race_int_get_special_event_value)
}

fn e_be_new_race_int_get_special_event_value(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(
        be_new_race_int_get_special_event_value(c, a.w(1), a.w(2), a.w(3)) as u64,
    ))
}

/// The replacements of this unit: (address, adapter, name).
/// BENewRaceInt_SetEventType called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_be_new_race_int_set_event_type(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00144df0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_be_new_race_int_set_event_type)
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
        let r = be_new_race_int_set_event_type(c, ssx3_ee_rt::cpu::sx(x0), ssx3_ee_rt::cpu::sx(x1));
        done_u64(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// BENewRaceInt_SetEvent called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_be_new_race_int_set_event(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x001451e8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_be_new_race_int_set_event)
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
        let r = be_new_race_int_set_event(c, ssx3_ee_rt::cpu::sx(x0), ssx3_ee_rt::cpu::sx(x1));
        done_u64(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// BENewRaceInt_SetTrackStrings called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_be_new_race_int_set_track_strings(
    c: &mut Cpu,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00144b20;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_be_new_race_int_set_track_strings)
    {
        return ssx3_game_base::call::gcall(c, AT, [0, x1]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [0, ssx3_ee_rt::cpu::sx(x1), 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = be_new_race_int_set_track_strings(c, ssx3_ee_rt::cpu::sx(x1));
        done_u64(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// BENewRaceInt_GetTrack called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_be_new_race_int_get_track(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00144be0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_be_new_race_int_get_track)
    {
        return ssx3_game_base::call::gcall(c, AT, []);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [0, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let v = be_new_race_int_get_track(c);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// BENewRaceInt_SetRiderSlot called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_be_new_race_int_set_rider_slot(
    c: &mut Cpu,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00144d70;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_be_new_race_int_set_rider_slot)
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
        let v = be_new_race_int_set_rider_slot(c, ssx3_ee_rt::cpu::sx(x1), ssx3_ee_rt::cpu::sx(x2));
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// BENewRaceInt_SetNumAIRiders called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_be_new_race_int_set_num_ai_riders(
    c: &mut Cpu,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00144d98;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_be_new_race_int_set_num_ai_riders)
    {
        return ssx3_game_base::call::gcall(c, AT, [0, x1]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [0, ssx3_ee_rt::cpu::sx(x1), 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let v = be_new_race_int_set_num_ai_riders(c, ssx3_ee_rt::cpu::sx(x1));
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0014_4928, a_be_new_race_int_commit, "BENewRaceInt_Commit"),
    (0x0014_49e8, a_be_new_race_int_reset, "BENewRaceInt_Reset"),
    (
        0x0014_4aa8,
        a_be_new_race_int_set_num_human_players,
        "BENewRaceInt_SetNumHumanPlayers",
    ),
    (
        0x0014_4b20,
        a_be_new_race_int_set_track_strings,
        "BENewRaceInt_SetTrackStrings",
    ),
    (
        0x0014_4be0,
        a_be_new_race_int_get_track,
        "BENewRaceInt_GetTrack",
    ),
    (
        0x0014_4bf0,
        a_be_new_race_int_get_track_name,
        "BENewRaceInt_GetTrackName",
    ),
    (
        0x0014_4c48,
        a_be_new_race_int_get_track_code_by_index,
        "BENewRaceInt_GetTrackCodeByIndex",
    ),
    (
        0x0014_4c60,
        a_be_new_race_int_get_track_name_by_index,
        "BENewRaceInt_GetTrackNameByIndex",
    ),
    (
        0x0014_4c78,
        a_be_new_race_int_get_track_peak_by_index,
        "BENewRaceInt_GetTrackPeakByIndex",
    ),
    (
        0x0014_4cc0,
        a_benewraceint_is_station_track_by_index,
        "BENewRaceInt_IsStationTrackByIndex",
    ),
    (
        0x0014_4ce0,
        a_be_new_race_int_find_track_by_id,
        "BENewRaceInt_FindTrackById",
    ),
    (
        0x0014_4d18,
        a_benewraceint_get_track_field60,
        "BENewRaceInt_GetTrackField60",
    ),
    (
        0x0014_4d38,
        a_benewraceint_get_section_entry,
        "BENewRaceInt_GetSectionEntry",
    ),
    (
        0x0014_4d50,
        a_benewraceint_get_section_field10,
        "BENewRaceInt_GetSectionField10",
    ),
    (
        0x0014_4d70,
        a_be_new_race_int_set_rider_slot,
        "BENewRaceInt_SetRiderSlot",
    ),
    (
        0x0014_4d98,
        a_be_new_race_int_set_num_ai_riders,
        "BENewRaceInt_SetNumAIRiders",
    ),
    (
        0x0014_4df0,
        a_be_new_race_int_set_event_type,
        "BENewRaceInt_SetEventType",
    ),
    (
        0x0014_51e8,
        a_be_new_race_int_set_event,
        "BENewRaceInt_SetEvent",
    ),
    (
        0x0014_5108,
        a_be_new_race_int_set_game_mode,
        "BENewRaceInt_SetGameMode",
    ),
    (
        0x0014_5340,
        a_be_new_race_int_get_event_name,
        "BENewRaceInt_GetEventName",
    ),
    (
        0x0014_5378,
        a_be_new_race_int_get_game_mode_name,
        "BENewRaceInt_GetGameModeName",
    ),
    (
        0x0014_5398,
        a_be_new_race_int_get_event_type_name,
        "BENewRaceInt_GetEventTypeName",
    ),
    (
        0x0014_53b8,
        a_be_new_race_int_get_event_type_name_by_index,
        "BENewRaceInt_GetEventTypeNameByIndex",
    ),
    (
        0x0014_54f8,
        a_benewraceint_get_event_target,
        "BENewRaceInt_GetEventTarget",
    ),
    (
        0x0014_55d0,
        a_benew_race_int_get_special_event_field4,
        "BENewRaceInt_GetSpecialEventField4",
    ),
    (
        0x0014_5600,
        a_benew_race_int_get_special_event_field6,
        "BENewRaceInt_GetSpecialEventField6",
    ),
    (
        0x0014_5630,
        a_be_new_race_int_get_special_event_score,
        "BENewRaceInt_GetSpecialEventScore",
    ),
    (
        0x0014_5668,
        a_be_new_race_int_get_special_event_value,
        "BENewRaceInt_GetSpecialEventValue",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng};
    use ssx3_ee_rt::cpu::sx;

    /// Gate word and magic for this module (`target/gate/native/n23/gates.tsv` row
    /// `beintnewrace`).
    const GATE: u32 = DATA + 0x3100;
    const MAGIC: u32 = 0x5e23_0011;

    /// Private fixture range: DATA + 0xb0_0000 .. DATA + 0xb4_0000.
    const FIX: u32 = DATA + 0xb0_0000;
    const RESULT: u32 = FIX;
    const CFG: u32 = FIX + 0x100;
    const CFG_PLAYER: u32 = CFG;
    const CFG_SHARING: u32 = CFG + 0x08;
    const CFG_AI_MUTATE_FLAG: u32 = CFG + 0x10;
    const CFG_AI_MUTATE_VALUE: u32 = CFG + 0x14;
    const CFG_TRACK_MUTATE_FLAG: u32 = CFG + 0x18;
    const CFG_TRACK_NEXT: u32 = CFG + 0x1c;
    const PLAYER: u32 = FIX + 0x1000;
    const PLAYER_VT: u32 = FIX + 0x1200;
    const NAME: u32 = FIX + 0x1400;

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

    fn clear(c: &mut Cpu, at: u32, words: u32) {
        for i in 0..words {
            put32(c, at.wrapping_add(4 * i), 0);
        }
    }

    fn full64(r: &mut Rng) -> u64 {
        ((r.next_u32() as u64) << 32) | r.next_u32() as u64
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        put64(c, RESULT, 0);
        clear(c, CFG, 0x20);
        clear(c, PLAYER, 0x100);
        clear(c, PLAYER_VT, 0x20);
        arm(c);
        r
    }

    // --- Gated fake callees. ------------------------------------------------------------------

    fn fake_strcpy(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let a0 = c.g[A0][0];
        if c.bus.read32(CFG_TRACK_MUTATE_FLAG) != 0 {
            let next = c.bus.read32(CFG_TRACK_NEXT);
            put32(c, RACE_INFO + RACE_TRACK_INDEX, next);
        }
        c.g[V0][0] = sx(a0 as u32);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_set_num_human(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        c.g[V0][0] = fakes::mix(c.g[A0][0] ^ c.g[A1][0]);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_set_num_ai(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        if c.bus.read32(CFG_AI_MUTATE_FLAG) != 0 {
            let value = c.bus.read32(CFG_AI_MUTATE_VALUE);
            put32(c, RACE_INFO + RACE_AI_COUNT, value);
        }
        c.g[V0][0] = fakes::mix(c.g[A0][0] ^ c.g[A1][0]);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_set_num_extra(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        c.g[V0][0] = fakes::mix(c.g[A0][0] ^ c.g[A1][0]);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_get_player(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        c.g[V0][0] = c.bus.read64(CFG_PLAYER);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_share(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        c.g[V0][0] = fakes::mix(c.g[A0][0]);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_is_sharing(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        c.g[V0][0] = c.bus.read64(CFG_SHARING);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_clear_shared(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        c.g[V0][0] = fakes::mix(c.g[A0][0] ^ c.g[A1][0]);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_set_event(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        c.g[V0][0] = fakes::mix(c.g[A0][0] ^ c.g[A1][0]);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_get_special_field6(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        c.g[V0][0] = fakes::mix(c.g[A1][0] ^ c.g[A2][0].wrapping_shl(1));
        c.pc = c.g[RA][0] as u32;
    }

    fn install_fakes() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(0x0041_66f4, fake_strcpy);
            hook(0x0014_4aa8, fake_set_num_human);
            hook(0x0014_4d98, fake_set_num_ai);
            hook(0x0014_4af8, fake_set_num_extra);
            hook(0x0014_5970, fake_get_player);
            hook(0x0014_7828, fake_share);
            hook(0x0014_77e8, fake_is_sharing);
            hook(0x0014_7898, fake_clear_shared);
            hook(0x0014_51e8, fake_set_event);
            hook(0x0014_5600, fake_get_special_field6);
        });
    }

    fn arm(c: &mut Cpu) {
        install_fakes();
        c.bus.write32(GATE, MAGIC);
    }

    macro_rules! pair_result {
        ($new:ident, $adm:ident) => {
            fn $new(c: &mut Cpu) {
                $adm(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
        };
    }

    macro_rules! pair_void {
        ($new:ident, $adm:ident) => {
            fn $new(c: &mut Cpu) {
                $adm(c);
            }
        };
    }

    // --- Commit / Reset (0x144928 / 0x1449e8). ------------------------------------------------
    // Branches: the aligned copy loop (both callers use 8-aligned fixed addresses, so the
    // unaligned branch is unreachable here), both 0x20 halves, the 12-byte tail, random source
    // and destination words, and the tail qword left in v0. No guest calls.

    pair_result!(new_commit, a_be_new_race_int_commit);

    #[test]
    fn be_new_race_int_commit_boundary() {
        fakes::boundary_mapped(
            new_commit,
            60,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0014_4928);
                for i in 0..0x18u32 {
                    put32(c, LIVE_RACE_SETTINGS + 4 * i, r.next_u32());
                    put32(c, RACE_INFO + 4 * i, r.next_u32());
                }
            },
            fakes::kernel_map,
            &[],
        );
    }

    pair_result!(new_reset, a_be_new_race_int_reset);

    #[test]
    fn be_new_race_int_reset_boundary() {
        fakes::boundary_mapped(
            new_reset,
            60,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0014_49e8);
                for i in 0..0x18u32 {
                    put32(c, LIVE_RACE_SETTINGS + 4 * i, r.next_u32());
                    put32(c, RACE_INFO + 4 * i, r.next_u32());
                }
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- SetNumHumanPlayers (0x144aa8). ------------------------------------------------------
    // Branches: six-iteration counter loop (both slot regions), total wrap from +0x3c/+0x38 and
    // low-word n with nonzero high bits, v0 = 0. No guest calls.

    pair_result!(new_set_humans, a_be_new_race_int_set_num_human_players);

    #[test]
    fn be_new_race_int_set_num_human_players_boundary() {
        fakes::boundary_mapped(
            new_set_humans,
            80,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0014_4aa8);
                for i in 0..0x20u32 {
                    put32(c, RACE_INFO + 4 * i, r.next_u32());
                }
                let n = match seed % 4 {
                    0 => (seed % 8) as u64,
                    1 => (r.next_u32() as u64) | 0x0000_0001_0000_0000,
                    2 => full64(&mut r),
                    _ => 0xffff_ffff_8000_0000,
                };
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = n;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- SetTrackStrings (0x144b20). ---------------------------------------------------------
    // Branches: all four strcpy destinations, index re-read before call 2 and call 3 (the
    // fake strcpy changes RACE_INFO+0x40 when CFG_TRACK_MUTATE_FLAG is set), nonzero high bits
    // of the name pointer forwarded whole, signed/random index, last call's v0 returned.

    pair_result!(new_set_track_strings, a_be_new_race_int_set_track_strings);

    #[test]
    fn be_new_race_int_set_track_strings_boundary() {
        fakes::boundary(new_set_track_strings, 100, &|c, seed| {
            let mut r = prepare(c, seed, 0x0014_4b20);
            let index = match seed % 4 {
                0 => (seed % 8) as u32,
                1 => 0xffff_ffff,
                2 => 0x8000_0000 | (seed % 16),
                _ => r.next_u32(),
            };
            put32(c, RACE_INFO + RACE_TRACK_INDEX, index);
            if seed % 3 == 0 {
                put32(c, CFG_TRACK_MUTATE_FLAG, 1);
                put32(
                    c,
                    CFG_TRACK_NEXT,
                    match (seed / 3) % 3 {
                        0 => 1,
                        1 => 0xffff_fffd,
                        _ => r.next_u32(),
                    },
                );
            }
            c.g[A0][0] = full64(&mut r);
            c.g[A1][0] = (NAME as u64)
                | if seed % 2 == 0 {
                    0xdead_beef_0000_0000
                } else {
                    0
                };
        });
    }

    // --- GetTrack (0x144be0). ---------------------------------------------------------------
    // Branchless: sign-extended lw of the selected-track word at 0x535c08 (positive, negative,
    // zero, random).

    pair_result!(new_get_track, a_be_new_race_int_get_track);

    #[test]
    fn be_new_race_int_get_track_boundary() {
        fakes::boundary_mapped(
            new_get_track,
            40,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0014_4be0);
                let word = match seed % 4 {
                    0 => 0,
                    1 => 0xffff_ffff,
                    2 => r.next_u32(),
                    _ => 0x8000_0001,
                };
                put32(c, RACE_INFO + RACE_TRACK_INDEX, word);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- GetTrackName (0x144bf0). -----------------------------------------------------------
    // Branchless: selected-track word sign-extended then *100 low word added to 0x43d954; tests
    // positive, negative, wrapping and random indices.

    pair_result!(new_get_track_name, a_be_new_race_int_get_track_name);

    #[test]
    fn be_new_race_int_get_track_name_boundary() {
        fakes::boundary_mapped(
            new_get_track_name,
            60,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0014_4bf0);
                let word = match seed % 4 {
                    0 => (seed % 8) as u32,
                    1 => 0xffff_ffff,
                    2 => 0x8000_0000 | (seed % 16),
                    _ => r.next_u32(),
                };
                put32(c, RACE_INFO + RACE_TRACK_INDEX, word);
                c.g[A1][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- GetTrackCodeByIndex (0x144c48). ----------------------------------------------------
    // Branchless: index low word *100 added to 0x43d984; nonzero high bits ignored.

    pair_result!(
        new_get_track_code,
        a_be_new_race_int_get_track_code_by_index
    );

    #[test]
    fn be_new_race_int_get_track_code_by_index_boundary() {
        fakes::boundary_mapped(
            new_get_track_code,
            60,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0014_4c48);
                let index = match seed % 4 {
                    0 => (seed % 32) as u64,
                    1 => 0xffff_ffff,
                    2 => 0x8000_0000 | (seed as u64 % 64),
                    _ => r.next_u32() as u64,
                };
                c.g[A1][0] = index | (full64(&mut r) & 0xffff_ffff_0000_0000);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- GetTrackNameByIndex (0x144c60). ----------------------------------------------------
    // Branchless: index low word *100 added to 0x43d954; nonzero high bits ignored.

    pair_result!(
        new_get_track_name_by_index,
        a_be_new_race_int_get_track_name_by_index
    );

    #[test]
    fn be_new_race_int_get_track_name_by_index_boundary() {
        fakes::boundary_mapped(
            new_get_track_name_by_index,
            60,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0014_4c60);
                let index = match seed % 4 {
                    0 => (seed % 32) as u64,
                    1 => 0xffff_ffff,
                    2 => 0x8000_0000 | (seed as u64 % 64),
                    _ => r.next_u32() as u64,
                };
                c.g[A1][0] = index | (full64(&mut r) & 0xffff_ffff_0000_0000);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- GetTrackPeakByIndex (0x144c78). ----------------------------------------------------
    // Branchless: table word at +0x54 for indices 0..7; sign-extended lw.

    pair_result!(
        new_get_track_peak,
        a_be_new_race_int_get_track_peak_by_index
    );

    #[test]
    fn be_new_race_int_get_track_peak_by_index_boundary() {
        fakes::boundary_mapped(
            new_get_track_peak,
            60,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0014_4c78);
                let index = (seed % 8) as u32;
                put32(
                    c,
                    TRACK_TABLE + index * TRACK_ENTRY_STRIDE + TRACK_PEAK_OFF,
                    r.next_u32(),
                );
                c.g[A1][0] = (index as u64) | (full64(&mut r) & 0xffff_ffff_0000_0000);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- IsStationTrackByIndex (0x144cc0). --------------------------------------------------
    // Branchless: table word at +0x58 for indices 0..7; sign-extended lw.

    pair_result!(new_is_station, a_benewraceint_is_station_track_by_index);

    #[test]
    fn benewraceint_is_station_track_by_index_boundary() {
        fakes::boundary_mapped(
            new_is_station,
            60,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0014_4cc0);
                let index = (seed % 8) as u32;
                put32(
                    c,
                    TRACK_TABLE + index * TRACK_ENTRY_STRIDE + TRACK_STATION_OFF,
                    r.next_u32(),
                );
                c.g[A1][0] = (index as u64) | (full64(&mut r) & 0xffff_ffff_0000_0000);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- FindTrackById (0x144ce0). ----------------------------------------------------------
    // Branches: found at entry 0, at entry 7, at the last entry 22 (loop limit), not found
    // (return 22), negative id word matched by its sign-extended 64-bit value, negative word
    // not matched by a zero-extended id, high-word-only id without match.

    pair_result!(new_find_track, a_be_new_race_int_find_track_by_id);

    #[test]
    fn be_new_race_int_find_track_by_id_boundary() {
        fakes::boundary_mapped(
            new_find_track,
            120,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0014_4ce0);
                let scenario = seed % 6;
                for i in 0..TRACK_COUNT {
                    let entry = TRACK_TABLE + i * TRACK_ENTRY_STRIDE;
                    put32(c, entry, r.next_u32());
                    put32(c, entry + TRACK_ID_OFF, 0x1000 + i);
                }
                let id = match scenario {
                    0 => {
                        put32(c, TRACK_TABLE + TRACK_ID_OFF, 0x1234);
                        0x1234u64
                    }
                    1 => {
                        let entry = TRACK_TABLE + 7 * TRACK_ENTRY_STRIDE;
                        put32(c, entry + TRACK_ID_OFF, 0xffff_fff0);
                        sx(0xffff_fff0)
                    }
                    2 => {
                        let entry = TRACK_TABLE + 22 * TRACK_ENTRY_STRIDE;
                        put32(c, entry + TRACK_ID_OFF, 0x7abc);
                        0x7abcu64
                    }
                    3 => {
                        let entry = TRACK_TABLE + 3 * TRACK_ENTRY_STRIDE;
                        put32(c, entry + TRACK_ID_OFF, 0xffff_fff0);
                        0xffff_fff0u64
                    }
                    4 => {
                        let entry = TRACK_TABLE + 5 * TRACK_ENTRY_STRIDE;
                        put32(c, entry + TRACK_ID_OFF, 0x4321);
                        0x0000_0001_0000_4321u64
                    }
                    _ => 0x9999u64,
                };
                c.g[A1][0] = id;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- GetTrackField60 (0x144d18). --------------------------------------------------------
    // Branchless: table word at +0x60 for indices 0..7; sign-extended lw.

    pair_result!(new_get_track_field60, a_benewraceint_get_track_field60);

    #[test]
    fn benewraceint_get_track_field60_boundary() {
        fakes::boundary_mapped(
            new_get_track_field60,
            60,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0014_4d18);
                let index = (seed % 8) as u32;
                put32(
                    c,
                    TRACK_TABLE + index * TRACK_ENTRY_STRIDE + TRACK_FIELD60_OFF,
                    r.next_u32(),
                );
                c.g[A1][0] = (index as u64) | (full64(&mut r) & 0xffff_ffff_0000_0000);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- GetSectionEntry (0x144d38). --------------------------------------------------------
    // Branchless: 0x43e254 + index * 0x18, wrapping, sign-extended address.

    pair_result!(new_get_section_entry, a_benewraceint_get_section_entry);

    #[test]
    fn benewraceint_get_section_entry_boundary() {
        fakes::boundary_mapped(
            new_get_section_entry,
            60,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0014_4d38);
                let index = match seed % 4 {
                    0 => (seed % 16) as u64,
                    1 => 0xffff_ffff,
                    2 => 0x8000_0000 | (seed as u64 % 32),
                    _ => r.next_u32() as u64,
                };
                c.g[A1][0] = index | (full64(&mut r) & 0xffff_ffff_0000_0000);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- GetSectionField10 (0x144d50). ------------------------------------------------------
    // Branchless: section-table word at +0x14 for indices 0..7; sign-extended lw.

    pair_result!(new_get_section_field10, a_benewraceint_get_section_field10);

    #[test]
    fn benewraceint_get_section_field10_boundary() {
        fakes::boundary_mapped(
            new_get_section_field10,
            60,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0014_4d50);
                let index = (seed % 8) as u32;
                put32(
                    c,
                    SECTION_TABLE + index * SECTION_ENTRY_STRIDE + SECTION_FIELD_OFF,
                    r.next_u32(),
                );
                c.g[A1][0] = (index as u64) | (full64(&mut r) & 0xffff_ffff_0000_0000);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- SetRiderSlot (0x144d70). -----------------------------------------------------------
    // Branchless: both slot/riders stores at low-32 slot/rider with nonzero high bits ignored,
    // random initial table words, v0 = base + slot*4 sign-extended.

    pair_result!(new_set_rider_slot, a_be_new_race_int_set_rider_slot);

    #[test]
    fn be_new_race_int_set_rider_slot_boundary() {
        fakes::boundary_mapped(
            new_set_rider_slot,
            80,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0014_4d70);
                for i in 0..0x20u32 {
                    put32(c, RACE_INFO + 4 * i, r.next_u32());
                }
                let slot = (seed % 8) as u64;
                let rider = ((seed / 8) % 8) as u64;
                c.g[A1][0] = slot
                    | if seed % 2 == 0 {
                        0xdead_beef_0000_0000
                    } else {
                        0
                    };
                c.g[A2][0] = rider
                    | if seed % 3 == 0 {
                        0xffff_ffff_0000_0000
                    } else {
                        0
                    };
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- SetNumAIRiders (0x144d98). ---------------------------------------------------------
    // Branches: total wrap from +0x34/+0x38 and low count; game-type and mode bytes including
    // negative signs; table limit word sign-extended compared unsigned 64-bit against count
    // (0, +1, -1, equal, high-word-only, random) -> 0 and 1.

    pair_result!(new_set_num_ai, a_be_new_race_int_set_num_ai_riders);

    #[test]
    fn be_new_race_int_set_num_ai_riders_boundary() {
        fakes::boundary_mapped(
            new_set_num_ai,
            120,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0014_4d98);
                for i in 0..0x14u32 {
                    put32(c, RACE_INFO + 4 * i, r.next_u32());
                }
                let mode_b = match seed % 4 {
                    0 => 0,
                    1 => 1,
                    2 => 0x80,
                    _ => (r.next_u32() % 8) as u8,
                };
                let gt_b = match (seed / 4) % 4 {
                    0 => 0,
                    1 => 2,
                    2 => 0xff,
                    _ => (r.next_u32() % 8) as u8,
                };
                put8(c, RACE_INFO + RACE_MODE, mode_b);
                put8(c, RACE_INFO + RACE_GAME_TYPE, gt_b);
                let mode_offset = (mode_b as i8 as i32 as u32) << 2;
                let scaled = (gt_b as i8 as i32 as u32).wrapping_mul(AI_LIMIT_ROW_STRIDE);
                let at = AI_LIMIT_TABLE
                    .wrapping_add(mode_offset)
                    .wrapping_add(scaled);
                let word = match seed % 4 {
                    0 => r.next_u32() & 0x7fff_ffff,
                    1 => r.next_u32() | 0x8000_0000,
                    _ => r.next_u32(),
                };
                put32(c, at, word);
                let loaded = sx(word);
                let count = match (seed / 4) % 6 {
                    0 => loaded.wrapping_add(1),
                    1 => loaded.wrapping_sub(1),
                    2 => loaded,
                    3 => 0,
                    4 => 0x0000_0001_0000_0000,
                    _ => full64(&mut r),
                };
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = count;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- SetEventType (0x144df0). -----------------------------------------------------------
    // Branches: allowed=0; allowed=1 with mode 4 entering (calls SetNum*, GetPlayer, Share,
    // vtable commit); leaving mode 4 with sharing 0/1 (Clear + commit); free-ride modes 3/5/6
    // with event 4/5 and other, game-type 2 and non-2 (one AI rider vs none), mode 5's
    // SetEvent(4); modes 0,1,2; leaving mode 4 combined with mode 0; high-word-only modes with
    // low 0 and 4 (whole-64 compares); aligned/unaligned allowed-mode rows (game types 0,1,2,8
    // and negative 0x80); high bits of self and player forwarded whole; vtable delta sign.
    // Every allowed path's final v0 = 1, not allowed = 0.

    pair_result!(new_set_event_type, a_be_new_race_int_set_event_type);

    #[test]
    fn be_new_race_int_set_event_type_boundary() {
        fakes::boundary(new_set_event_type, 240, &|c, seed| {
            let mut r = prepare(c, seed, 0x0014_4df0);
            let sc = seed % 16;
            let gt_b: u8 = match (seed / 16) % 5 {
                0 => 0,
                1 => 1,
                2 => 2,
                3 => 8,
                _ => 0x80,
            };
            put8(c, RACE_INFO + RACE_GAME_TYPE, gt_b);
            let row =
                MODE_ROWS.wrapping_add((gt_b as i8 as i32 as u32).wrapping_mul(MODE_ROW_STRIDE));
            for i in 0..MODE_ROW_BYTES {
                put8(c, row.wrapping_add(i), (r.next_u32() & 0xff) as u8);
            }
            let mode: u64 = match sc {
                0 => 0,
                1 | 2 => 4,
                3 | 4 => 2,
                5 => 3,
                6 => 3,
                7 => 3,
                8 => 5,
                9 => 6,
                10 => 0,
                11 => 1,
                12 => 2,
                13 => 0,
                14 => 0x0000_0001_0000_0000,
                _ => 0x0000_0001_0000_0004,
            };
            let allowed = sc != 0;
            let mode_low = mode as u32;
            if mode_low < MODE_ROW_BYTES {
                put8(c, row.wrapping_add(mode_low), if allowed { 1 } else { 0 });
            } else {
                // high-word-only mode with low 0 in the scenarios above; still mark row[0]
                // according to allowed.
                put8(c, row, if allowed { 1 } else { 0 });
            }
            let current_mode: u8 = match sc {
                3 | 4 | 13 => 4,
                _ => match seed % 3 {
                    0 => 0,
                    1 => 2,
                    _ => 3,
                },
            };
            put8(c, RACE_INFO + RACE_MODE, current_mode);
            put8(
                c,
                RACE_INFO + RACE_EVENT_TYPE,
                match sc {
                    5 | 8 | 13 => 4,
                    6 => 5,
                    7 => 7,
                    9 => 6,
                    _ => (r.next_u32() % 8) as u8,
                },
            );
            let this = (FIX + 0x2000) as u64
                | if seed % 2 == 0 {
                    0xdead_beef_0000_0000
                } else {
                    0
                };
            let player = (PLAYER as u64)
                | if seed % 3 == 0 {
                    0xffff_ffff_0000_0000
                } else {
                    0
                };
            put64(c, CFG_PLAYER, player);
            put64(c, CFG_SHARING, if matches!(sc, 3 | 13) { 1 } else { 0 });
            put32(c, PLAYER + 0xc, PLAYER_VT);
            let delta: u16 = if seed % 2 == 0 {
                0xfffc
            } else {
                ((seed % 16) as u16) * 4
            };
            put16(c, PLAYER_VT + 8, delta);
            put32(c, PLAYER_VT + 0xc, fakes::FAKE);
            c.g[A0][0] = this;
            c.g[A1][0] = mode;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- SetEvent (0x1451e8). ---------------------------------------------------------------
    // Branches: event types 0..3 and 6/negative/high-word-only (no AI call); types 4 and 5
    // with game-type 2 (AI count 0) and other game types (AI count 1); record first word equal
    // to the current mode byte (sign-extended both) and mismatches including 0x80 high-bit
    // asymmetry; record word captured before the AI call; self forwarded whole; result 0/1.

    pair_result!(new_set_event, a_be_new_race_int_set_event);

    #[test]
    fn be_new_race_int_set_event_boundary() {
        fakes::boundary(new_set_event, 200, &|c, seed| {
            let mut r = prepare(c, seed, 0x0014_51e8);
            let event: u64 = match seed % 8 {
                0 => 4,
                1 => 5,
                2 => 0,
                3 => 3,
                4 => 6,
                5 => u64::MAX,
                6 => 0x0000_0001_0000_0004,
                _ => 0x0000_0001_0000_0005,
            };
            let row = EVENT_ROWS.wrapping_add((event as u32).wrapping_mul(EVENT_ROW_STRIDE));
            for i in 0..0x54u32 {
                put8(c, row.wrapping_add(i), (r.next_u32() & 0xff) as u8);
            }
            let mode_b: u8 = match seed % 4 {
                0 => 0,
                1 => 1,
                2 => 0x80,
                _ => (r.next_u32() & 0xff) as u8,
            };
            put8(c, RACE_INFO + RACE_MODE, mode_b);
            let kind_word = match (seed / 4) % 4 {
                0 => mode_b as i8 as i32 as u32,
                1 => 0x0000_0080,
                2 => 0xffff_ff80,
                _ => r.next_u32(),
            };
            put32(c, row, kind_word);
            let gt_b: u8 = match (seed / 8) % 4 {
                0 => 2,
                1 => 0,
                2 => 0x80,
                _ => (r.next_u32() % 8) as u8,
            };
            put8(c, RACE_INFO + RACE_GAME_TYPE, gt_b);
            c.g[A0][0] = (FIX + 0x2000) as u64
                | if seed % 2 == 0 {
                    0xdead_beef_0000_0000
                } else {
                    0
                };
            c.g[A1][0] = event;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- SetGameMode (0x145108). ------------------------------------------------------------
    // Branches: mode 1 (case 1), mode 0 (case 0), mode 2 (case 2), other / negative / high-word
    // noncanonical (early return); mode byte written every time; case 1 AI count at +0x3c
    // negative (AI(0) call, reload after fake mutates it to 7 -> AI(5)), 0..5 (no AI call),
    // >=6 (AI(5)); self forwarded whole.

    pair_void!(new_set_game_mode, a_be_new_race_int_set_game_mode);

    #[test]
    fn be_new_race_int_set_game_mode_boundary() {
        fakes::boundary(new_set_game_mode, 140, &|c, seed| {
            let mut r = prepare(c, seed, 0x0014_5108);
            for i in 0..0x14u32 {
                put32(c, RACE_INFO + 4 * i, r.next_u32());
            }
            let mode: u64 = match seed % 8 {
                0 | 4 => 0,
                1 | 5 => 1,
                2 => 2,
                3 | 6 => 3,
                _ => match (seed / 8) % 4 {
                    0 => u64::MAX,
                    1 => 0x0000_0001_0000_0001,
                    2 => 0x0000_0001_0000_0000,
                    _ => 0xffff_ffff_0000_0002,
                },
            };
            put8(c, RACE_INFO + RACE_GAME_TYPE, (r.next_u32() & 0xff) as u8);
            let ctr = match (seed / 4) % 5 {
                0 => 0x8000_0000,
                1 => 0,
                2 => 5,
                3 => 6,
                _ => r.next_u32(),
            };
            put32(c, RACE_INFO + RACE_AI_COUNT, ctr);
            if mode == 1 && ctr == 0x8000_0000 && seed % 3 == 0 {
                put32(c, CFG_AI_MUTATE_FLAG, 1);
                put32(c, CFG_AI_MUTATE_VALUE, 7);
            } else {
                put32(c, CFG_AI_MUTATE_FLAG, 0);
            }
            c.g[A0][0] = (FIX + 0x2000) as u64
                | if seed % 2 == 0 {
                    0xdead_beef_0000_0000
                } else {
                    0
                };
            c.g[A1][0] = mode;
        });
    }

    // --- Event / mode / event-type name getters. ---------------------------------------------
    // Each is branchless: signed byte index (0, 0x7f, 0x80, 0xff, random) * stride + base, address
    // sign-extended; by-index variant uses low-32 index with nonzero high bits ignored.

    pair_result!(new_get_event_name, a_be_new_race_int_get_event_name);

    #[test]
    fn be_new_race_int_get_event_name_boundary() {
        fakes::boundary_mapped(
            new_get_event_name,
            60,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0014_5340);
                let b = match seed % 5 {
                    0 => 0,
                    1 => 0x7f,
                    2 => 0x80,
                    3 => 0xff,
                    _ => (r.next_u32() & 0xff) as u8,
                };
                put8(c, RACE_INFO + RACE_EVENT_TYPE, b);
            },
            fakes::kernel_map,
            &[],
        );
    }

    pair_result!(new_get_game_mode_name, a_be_new_race_int_get_game_mode_name);

    #[test]
    fn be_new_race_int_get_game_mode_name_boundary() {
        fakes::boundary_mapped(
            new_get_game_mode_name,
            60,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0014_5378);
                let b = match seed % 5 {
                    0 => 0,
                    1 => 0x7f,
                    2 => 0x80,
                    3 => 0xff,
                    _ => (r.next_u32() & 0xff) as u8,
                };
                put8(c, RACE_INFO + RACE_GAME_TYPE, b);
            },
            fakes::kernel_map,
            &[],
        );
    }

    pair_result!(
        new_get_event_type_name,
        a_be_new_race_int_get_event_type_name
    );

    #[test]
    fn be_new_race_int_get_event_type_name_boundary() {
        fakes::boundary_mapped(
            new_get_event_type_name,
            60,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0014_5398);
                let b = match seed % 5 {
                    0 => 0,
                    1 => 0x7f,
                    2 => 0x80,
                    3 => 0xff,
                    _ => (r.next_u32() & 0xff) as u8,
                };
                put8(c, RACE_INFO + RACE_MODE, b);
            },
            fakes::kernel_map,
            &[],
        );
    }

    pair_result!(
        new_get_event_type_name_by_index,
        a_be_new_race_int_get_event_type_name_by_index
    );

    #[test]
    fn be_new_race_int_get_event_type_name_by_index_boundary() {
        fakes::boundary_mapped(
            new_get_event_type_name_by_index,
            60,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0014_53b8);
                let index = match seed % 4 {
                    0 => (seed % 16) as u64,
                    1 => 0xffff_ffff,
                    2 => 0x8000_0000 | (seed as u64 % 32),
                    _ => r.next_u32() as u64,
                };
                c.g[A1][0] = index | (full64(&mut r) & 0xffff_ffff_0000_0000);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- GetEventTarget (0x1454f8). ---------------------------------------------------------
    // Branches: special event 6..11 calls GetSpecialEventField6 with self, sign-extended event
    // byte, whole kind and the RACE_INFO a3 lane; non-special search returns first-loop match
    // at entry 0 and 7, skips a kind mismatch then matches at entry 15, kind 0 normalized to 1,
    // negative key/kind sign-extended comparisons, negative value halfword, high-word-only kind
    // and id without match, second-loop gp-key match at the last entry 29, and no match (-1).

    pair_result!(new_get_event_target, a_benewraceint_get_event_target);

    #[test]
    fn benewraceint_get_event_target_boundary() {
        fakes::boundary(new_get_event_target, 200, &|c, seed| {
            let mut r = prepare(c, seed, 0x0014_54f8);
            if seed % 2 == 0 {
                let event = 6 + ((seed / 2) % 6) as u8;
                put8(c, RACE_INFO + RACE_EVENT_TYPE, event);
                c.g[A0][0] = (FIX + 0x2000) as u64
                    | if seed % 4 == 0 {
                        0xdead_beef_0000_0000
                    } else {
                        0
                    };
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
                return;
            }
            let variant = ((seed / 2) % 6) as u8;
            let event = match variant {
                0 => 0,
                1 => 5,
                2 => 12,
                3 => 128,
                _ => 255,
            };
            put8(c, RACE_INFO + RACE_EVENT_TYPE, event);
            let key_cur: i16 = [-5, 0x1234, 0x2000, 0x3333, 0x4444, 0x5555][variant as usize];
            let key_gp: i16 = [-7, 0x5555, 0x2001, 0x3334, 0x4445, 0x5556][variant as usize];
            put32(c, RACE_INFO + RACE_TRACK_INDEX, key_cur as i32 as u32);
            put32(
                c,
                GAME_GP.wrapping_sub(GP_EVENT_KEY_OFFSET),
                key_gp as i32 as u32,
            );
            let kind: u64 = match variant {
                0 => 0,
                1 => sx(0xffff_fffe),
                2 => 5,
                3 => 0x0000_0001_0000_0001,
                4 => 5,
                _ => 5,
            };
            for i in 0..EVENT_TABLE_COUNT {
                let entry = EVENT_TABLE + i * EVENT_TABLE_STRIDE;
                put16(c, entry, 0x7777);
                put16(c, entry + 2, 0x7777);
                put16(c, entry + EVENT_TABLE_VALUE_OFF, r.next_u32() as u16);
            }
            match variant {
                0 => {
                    put16(c, EVENT_TABLE, key_cur as u16);
                    put16(c, EVENT_TABLE + 2, 1);
                }
                1 => {
                    let entry = EVENT_TABLE + 7 * EVENT_TABLE_STRIDE;
                    put16(c, entry, key_cur as u16);
                    put16(c, entry + 2, 0xffff_fffeu32 as u16);
                }
                2 => {
                    let e3 = EVENT_TABLE + 3 * EVENT_TABLE_STRIDE;
                    put16(c, e3, key_cur as u16);
                    put16(c, e3 + 2, 1);
                    let e15 = EVENT_TABLE + 15 * EVENT_TABLE_STRIDE;
                    put16(c, e15, key_cur as u16);
                    put16(c, e15 + 2, 5);
                }
                3 => {
                    let e2 = EVENT_TABLE + 2 * EVENT_TABLE_STRIDE;
                    put16(c, e2, key_cur as u16);
                    put16(c, e2 + 2, 1);
                    let e4 = EVENT_TABLE + 4 * EVENT_TABLE_STRIDE;
                    put16(c, e4, key_gp as u16);
                    put16(c, e4 + 2, 1);
                }
                4 => {
                    let e29 = EVENT_TABLE + 29 * EVENT_TABLE_STRIDE;
                    put16(c, e29, key_gp as u16);
                    put16(c, e29 + 2, 5);
                }
                _ => {}
            }
            c.g[A0][0] = (FIX + 0x2000) as u64
                | if seed % 4 == 0 {
                    0xdead_beef_0000_0000
                } else {
                    0
                };
            c.g[A1][0] = kind;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- Special-event table getters. -------------------------------------------------------
    // Field4 (0x1455d0) and Field6 (0x145600): lhu at entry +4/+6, zero-extended; event (0..9,
    // including negative wraparound (event-6)) and index 0..3 with high bits ignored. Score
    // (0x145630): u16 at +0x12 * 100 low word sign-extended. Value (0x145668): u16 at
    // +0x8[k<<1], zero-extended, k 0..7. No branches besides the table arithmetic.

    pair_result!(
        new_special_field4,
        a_benew_race_int_get_special_event_field4
    );

    #[test]
    fn benew_race_int_get_special_event_field4_boundary() {
        fakes::boundary_mapped(
            new_special_field4,
            90,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0014_55d0);
                for i in 0..0x500u32 {
                    put8(c, 0x0044_0a00 + i, (r.next_u32() & 0xff) as u8);
                }
                let event = (seed % 10) as u32;
                let index = (seed / 10 % 4) as u32;
                c.g[A1][0] = (event as u64) | (full64(&mut r) & 0xffff_ffff_0000_0000);
                c.g[A2][0] = (index as u64) | (full64(&mut r) & 0xffff_ffff_0000_0000);
            },
            fakes::kernel_map,
            &[],
        );
    }

    pair_result!(
        new_special_field6,
        a_benew_race_int_get_special_event_field6
    );

    #[test]
    fn benew_race_int_get_special_event_field6_boundary() {
        fakes::boundary_mapped(
            new_special_field6,
            90,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0014_5600);
                for i in 0..0x500u32 {
                    put8(c, 0x0044_0a00 + i, (r.next_u32() & 0xff) as u8);
                }
                let event = (seed % 10) as u32;
                let index = (seed / 10 % 4) as u32;
                c.g[A1][0] = (event as u64) | (full64(&mut r) & 0xffff_ffff_0000_0000);
                c.g[A2][0] = (index as u64) | (full64(&mut r) & 0xffff_ffff_0000_0000);
            },
            fakes::kernel_map,
            &[],
        );
    }

    pair_result!(new_special_score, a_be_new_race_int_get_special_event_score);

    #[test]
    fn be_new_race_int_get_special_event_score_boundary() {
        fakes::boundary_mapped(
            new_special_score,
            90,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0014_5630);
                for i in 0..0x500u32 {
                    put8(c, 0x0044_0a00 + i, (r.next_u32() & 0xff) as u8);
                }
                let event = (seed % 10) as u32;
                let index = (seed / 10 % 4) as u32;
                c.g[A1][0] = (event as u64) | (full64(&mut r) & 0xffff_ffff_0000_0000);
                c.g[A2][0] = (index as u64) | (full64(&mut r) & 0xffff_ffff_0000_0000);
            },
            fakes::kernel_map,
            &[],
        );
    }

    pair_result!(new_special_value, a_be_new_race_int_get_special_event_value);

    #[test]
    fn be_new_race_int_get_special_event_value_boundary() {
        fakes::boundary_mapped(
            new_special_value,
            90,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0014_5668);
                for i in 0..0x500u32 {
                    put8(c, 0x0044_0a00 + i, (r.next_u32() & 0xff) as u8);
                }
                let event = (seed % 10) as u32;
                let index = (seed / 10 % 4) as u32;
                let k = ((seed / 4) % 8) as u32;
                c.g[A1][0] = (event as u64) | (full64(&mut r) & 0xffff_ffff_0000_0000);
                c.g[A2][0] = (index as u64) | (full64(&mut r) & 0xffff_ffff_0000_0000);
                c.g[A3][0] = (k as u64) | (full64(&mut r) & 0xffff_ffff_0000_0000);
            },
            fakes::kernel_map,
            &[],
        );
    }
}
