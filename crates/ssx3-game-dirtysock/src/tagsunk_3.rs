//! `tagsunk_3` (dirtysock): the `BuddyMan` connection/queries, the roster/message/challenger
//! accessors, `Net_StartConnect` and the `cSetupMan` create/destroy/packet wrappers, native
//! (`docs/plans/single-loop.md`, cluster n21, list `list-n21-dirtysock-tagsunk-3`).
//!
//! The `BuddyMan` object, the `cSetupMan` object, the STL pointer vectors and the `cSetupMan`
//! singleton stay in guest RAM at their addresses and layouts, reached through the named field
//! offsets below (`include/online/buddyman.h`, `include/online/setupman.h`). Calls to every other
//! function stay `gcall`/`call_full` by address (same-unit calls included) so the call logs match
//! the old twins'; the few calls that forward the whole 64-bit index argument (`GetRosterEntry`,
//! `IsOnlineAt`, `RosterCompare`) use `call_full`, as do the comparisons of the old bodies.
//!
//! `BuddyMan_HasChallenger` (0x00263128) keeps its temporary `cBXString` as a Rust text value
//! (`bx_string_ctor_cstr_value` / `bx_string_dtor_value`, `ssx3_game_bx`), no stack object.
//!
//! Floats: none (only `Net_StartConnect`'s raw `lwc1`/`swc1` copy of a global word). Not
//! reproduced on purpose: cycle charges, stack frames and saved registers, event back-edge
//! delivery in the loops (native code charges no cycles, so the 60 Hz fixtures never make an
//! event due), stale argument lanes of callees that ignore them, and the `v0` leftovers of void
//! functions. Kernel services: none.

use crate::abi::set_ret;
use crate::buddyapi::{ENTRY_PRODUCT_TEXT, guest_text};
use crate::call::{Unwound, gcall};
use crate::events::{deliver_event_here, event_due};
use crate::tags::tag_field_find;
use crate::tags_3::string_value;
use crate::tagsunk_2::call_wide;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_bx::bxstring as bx;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const BUDDY_MAN_GET_ROSTER_COUNT: u32 = 0x0026_2598;
const BUDDY_MAN_GET_ROSTER_ENTRY: u32 = 0x0026_25c8;
const LOBBY_LIST_GET_AT: u32 = 0x003e_e560;
const STRCMP: u32 = 0x0041_65a8;
const STRCASECMP: u32 = 0x0041_aa88;
const COMM_SYSTEM_CONNECT: u32 = 0x0025_5f50;

// --- Guest state and offsets. ------------------------------------------------------------------

/// `BuddyMan` (`include/online/buddyman.h`): connect fields, the two `std::vector` headers, the
/// API/roster pointers, the error/state words and the resource string.
const BM_MI_PORT: u32 = 0x40;
const BM_M_USER_NAME: u32 = 0x44;
const BM_M_PASSWORD: u32 = 0x64;
#[cfg(test)]
const BM_MESSAGES_VECTOR: u32 = 0xa8;
const BM_MESSAGES_START: u32 = 0xac;
const BM_MESSAGES_FINISH: u32 = 0xb0;
const BM_M_CHALLENGERS_START: u32 = 0xbc;
const BM_M_CHALLENGERS_FINISH: u32 = 0xc0;
const BM_MP_BUDDY_API: u32 = 0xc8;
const BM_MP_ROSTER: u32 = 0xcc;
const BM_MI_ERROR: u32 = 0xd0;
const BM_M_STATE: u32 = 0xd8;
const BM_MB_DISCONNECTED: u32 = 0xdc;
const BM_MB_LOGGED_IN: u32 = 0xe0;
const BM_MB_ROSTER_DONE: u32 = 0xe8;
const BM_M_RESOURCE: u32 = 0xec;

/// `cChallenger`: the name string at `+0` (the first word of its `cBXString`) and the vptr at
/// `+0x3c`; its single virtual slot is the deleting destructor with the flag argument.
const CHALLENGER_NAME: u32 = 0x0;
const CHALLENGER_VPTR: u32 = 0x3c;

/// `cPrivateMessage`: the sender `cBXString` (its first word is the sender text) and the vptr.
#[cfg(test)]
const MESSAGE_SENDER: u32 = 0x0;
const MESSAGE_VPTR: u32 = 0xc;

/// Roster entry words read by `BuddyMan::isInSameGame` / `func_00263338`.
const ROSTER_ENTRY_BYTE: u32 = 0xa7;
const ROSTER_ENTRY_WORD: u32 = 0xa8;
const ROSTER_ENTRY_ONLINE_BIT: u32 = 0x0010_0000;

/// `cSetupMan` (`include/online/setupman.h`): state, packet cache, the two ring queues and the
/// three constructor arguments.
const SM_M_STATE: u32 = 0x0;
const SM_M_PACKET_CACHE: u32 = 0x4;
const SM_READ_HEAD: u32 = 0x8;
const SM_READ_TAIL: u32 = 0xc;
const SM_WRITE_HEAD: u32 = 0x90;
const SM_WRITE_TAIL: u32 = 0x94;
const SM_UNK_118: u32 = 0x118;
const SM_UNK_11C: u32 = 0x11c;
const SM_M_CHANNEL: u32 = 0x120;
const SM_M_IS_HOST: u32 = 0x124;
const SM_M_RANKED: u32 = 0x128;
const SM_QUEUE_CLEAR_DST0: u32 = 0x10;
const SM_QUEUE_CLEAR_DST1: u32 = 0x98;
const SM_QUEUE_CLEAR_BYTES: u32 = 0x80;
const SM_CTOR_SIZE: u32 = 0x12c;
const SETUP_MAN_ALLOC_TAG: u32 = 0x0048_0f08;
const SETUP_MAN_PACKET_ALLOC_TAG: u32 = 0x0048_05a8;
const SETUP_MAN_PACKET_SIZE: u32 = 0xf0;
const BUDDY_API_VERSION_STRING: u32 = 0x0048_0e58;
const BUDDY_API_CALLBACK: u32 = 0x0026_8f40;
const ALLOC_FLAGS: u32 = 0x2000_0000;

/// Globals relative to `gp`: the setup manager (`gp+0x2dc`), the lobby manager (`gp-0xc8`), the
/// comm system (`gp-0x238`) and its two start-connect float words (`gp-0x1e4`/`gp-0x1e0`).
const GP_SETUP_MAN: u32 = 0x2dc;
const GP_LOBBY_MAN: u32 = 0xc8;
const GP_COMM_SYSTEM: u32 = 0x238;
const GP_START_FLOAT_BUSY: u32 = 0x1e4;
const GP_START_FLOAT_IDLE: u32 = 0x1e0;

/// `cCommSystem` field tested by `Net_StartConnect`.
const COMM_FIELD_2C: u32 = 0x2c;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

#[inline]
fn gp_add(c: &Cpu, off: u32) -> u32 {
    (c.g[GP][0] as u32).wrapping_add(off)
}

#[inline]
fn gp_sub(c: &Cpu, off: u32) -> u32 {
    (c.g[GP][0] as u32).wrapping_sub(off)
}

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, lanes: [u64; 8]) -> R<u64> {
    Ok(icall(c, target, &Args::whole(&lanes))?.v0)
}

// --- BuddyMan connection and update. ----------------------------------------------------------

/// `void BuddyMan::reconnect()` (0x2613c8): with a valid port (>= 0) and a state that is not the
/// connecting state, hand the stored connect settings to `BuddyMan_Connect`.
pub fn buddy_man_reconnect(c: &mut Cpu, this: u32) -> R<()> {
    let port = rd32(c, this.wrapping_add(BM_MI_PORT));
    if (port as i32) < 0 {
        return Ok(());
    }
    if (rd32(c, this.wrapping_add(BM_M_STATE)) ^ 1) == 0 {
        return Ok(());
    }
    let resource = rd32(c, this.wrapping_add(BM_M_RESOURCE));
    crate::tagsunk_22::call_buddy_man_connect(
        c,
        this,
        this,
        port,
        this.wrapping_add(BM_M_USER_NAME),
        this.wrapping_add(BM_M_PASSWORD),
        resource,
    )?;
    Ok(())
}

/// `void BuddyMan::disconnect()` (0x261408): clear the presence, destroy the buddy API and clear
/// the state/error/roster words.
pub fn buddy_man_disconnect(c: &mut Cpu, this: u32) -> R<()> {
    crate::tagsunk_23::call_buddy_man_set_presence(c, this, 0, 1, 0, 0, 0)?;
    call_buddy_man_destroy_api(c, this)?;
    wr32(c, this.wrapping_add(BM_MB_ROSTER_DONE), 0);
    wr32(c, this.wrapping_add(BM_M_STATE), 0);
    wr32(c, this.wrapping_add(BM_MI_ERROR), 0);
    wr32(c, this.wrapping_add(BM_MB_DISCONNECTED), 0);
    wr32(c, this.wrapping_add(BM_MB_LOGGED_IN), 0);
    Ok(())
}

/// `int BuddyMan::isLoggedIn()` (0x261460): connected when the API exists, the state is not the
/// connecting state (1) and the logged-in flag is set.
pub fn buddy_man_is_connected(c: &mut Cpu, this: u32) -> R<u32> {
    if rd32(c, this.wrapping_add(BM_MP_BUDDY_API)) == 0 {
        return Ok(0);
    }
    if (rd32(c, this.wrapping_add(BM_M_STATE)) ^ 1) == 0 {
        return Ok(0);
    }
    Ok((rd32(c, this.wrapping_add(BM_MB_LOGGED_IN)) != 0) as u32)
}

/// `void BuddyMan::update()` (0x261490): serve the buddy API and disconnect after a lost
/// connection, clearing the disconnected flag.
pub fn buddy_man_update(c: &mut Cpu, this: u32) -> R<()> {
    let api = rd32(c, this.wrapping_add(BM_MP_BUDDY_API));
    if api == 0 {
        return Ok(());
    }
    crate::buddyapi_4::call_buddy_api_process(c, api)?;
    if rd32(c, this.wrapping_add(BM_MB_DISCONNECTED)) != 0 {
        call_buddy_man_disconnect(c, this)?;
        wr32(c, this.wrapping_add(BM_MB_DISCONNECTED), 0);
    }
    Ok(())
}

/// `void BuddyMan::createBuddyApi(void* resourceName)` (0x2614e8): create the buddy API from the
/// resource name and version string, store it and install the callbacks.
pub fn buddy_man_create_api(c: &mut Cpu, this: u32, resource: u32) -> R<()> {
    let api = crate::buddyapi::call_buddy_api_create(c, resource, BUDDY_API_VERSION_STRING)?;
    wr32(c, this.wrapping_add(BM_MP_BUDDY_API), api);
    crate::buddyapi_3::call_buddy_api_set_callback(c, api, BUDDY_API_CALLBACK, this)?;
    Ok(())
}

/// `void BuddyMan::destroyBuddyApi()` (0x261530): when the API exists, decline every pending
/// challenge (walking the vector from the end, deleting non-null challengers through their
/// virtual deleting destructor), flush and destroy the API and clear the roster/API words.
pub fn buddy_man_destroy_api(c: &mut Cpu, this: u32) -> R<()> {
    if rd32(c, this.wrapping_add(BM_MP_BUDDY_API)) == 0 {
        return Ok(());
    }
    loop {
        let begin = rd32(c, this.wrapping_add(BM_M_CHALLENGERS_START));
        let end = rd32(c, this.wrapping_add(BM_M_CHALLENGERS_FINISH));
        if begin == end {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, 0x0026_1558);
        }
        let element = rd32(c, end.wrapping_sub(4));
        let lobby_at = gp_sub(c, GP_LOBBY_MAN);
        let lobby = rd32(c, lobby_at);
        let id = rd32(c, element);
        crate::tagsunk_6::call_lobby_man_send_decline(c, lobby, id)?;
        let new_end = rd32(c, this.wrapping_add(BM_M_CHALLENGERS_FINISH)).wrapping_sub(4);
        wr32(c, this.wrapping_add(BM_M_CHALLENGERS_FINISH), new_end);
        if element != 0 {
            let vptr = rd32(c, element.wrapping_add(CHALLENGER_VPTR));
            let delta = c.lh(vptr.wrapping_add(8)) as u32;
            let target = rd32(c, vptr.wrapping_add(0xc));
            let adjusted = element.wrapping_add(delta);
            gcall(c, target, [adjusted, 3])?;
        }
    }
    let api = rd32(c, this.wrapping_add(BM_MP_BUDDY_API));
    crate::buddyapi_2::call_buddy_api_flush_roster(c, api)?;
    let api = rd32(c, this.wrapping_add(BM_MP_BUDDY_API));
    crate::buddyapi::call_buddy_api_destroy(c, api)?;
    wr32(c, this.wrapping_add(BM_MP_ROSTER), 0);
    wr32(c, this.wrapping_add(BM_MP_BUDDY_API), 0);
    Ok(())
}

// --- BuddyMan roster queries. ------------------------------------------------------------------

/// `int BuddyMan::countNonTempEntries()` (0x262280): count the roster entries whose temp bit is
/// clear, asking the roster for its count on every iteration.
pub fn buddy_man_count_permanent_entries(c: &mut Cpu, this: u32) -> R<u32> {
    let mut index = 0u32;
    let mut count = 0u32;
    loop {
        let total = call_buddy_man_get_roster_count(c, this)? as i32 as i64;
        if !((index as i32 as i64) < total) {
            return Ok(count);
        }
        if event_due(c) {
            deliver_event_here(c, 0x0026_22a8);
        }
        let temp = call_buddy_man_is_temp_at(c, this, index)?;
        index = index.wrapping_add(1);
        if temp == 0 {
            count = count.wrapping_add(1);
        }
    }
}

/// `int BuddyMan::countTempEntries()` (0x2622f0): count the roster entries whose temp bit is
/// set, asking the roster for its count on every iteration.
pub fn buddy_man_count_temp_entries(c: &mut Cpu, this: u32) -> R<u32> {
    let mut index = 0u32;
    let mut count = 0u32;
    loop {
        let total = call_buddy_man_get_roster_count(c, this)? as i32 as i64;
        if !((index as i32 as i64) < total) {
            return Ok(count);
        }
        if event_due(c) {
            deliver_event_here(c, 0x0026_2318);
        }
        let temp = call_buddy_man_is_temp_at(c, this, index)?;
        index = index.wrapping_add(1);
        if temp != 0 {
            count = count.wrapping_add(1);
        }
    }
}

/// `int BuddyMan::isBuddyByName(const char* name)` (0x262360): the roster entry index for `name`
/// tested with `isBuddyAt`.
pub fn buddy_man_is_buddy(c: &mut Cpu, this: u32, name: u32) -> R<u32> {
    let index = call_buddy_man_find_roster_entry(c, this, name)?;
    crate::tagsunk_6::call_buddy_man_is_buddy_at(c, this, index)
}

/// `int BuddyMan::isBlockedByName(const char* name)` (0x2623b0): the roster entry index for
/// `name` tested with `isBlockedAt`.
pub fn buddy_man_is_blocked(c: &mut Cpu, this: u32, name: u32) -> R<u32> {
    let index = call_buddy_man_find_roster_entry(c, this, name)?;
    crate::tagsunk_6::call_buddy_man_is_blocked_at(c, this, index)
}

/// `int BuddyMan::isTempEntry(int rosterIndex)` (0x262400): bit 20 of the roster entry word at
/// `+0xa8` when the entry exists, else 0.
pub fn buddy_man_is_temp_at(c: &mut Cpu, this: u32, index: u32) -> R<u32> {
    let entry = call_buddy_man_get_roster_entry(c, this, index)?;
    if entry == 0 {
        return Ok(0);
    }
    let word = rd32(c, entry.wrapping_add(ROSTER_ENTRY_WORD));
    Ok(((word as i32 >> 20) as u32) & 1)
}

/// `int BuddyMan::isTempEntryByName(const char* name)` (0x262438): find the roster entry and test
/// it with `isTempEntry`.
pub fn buddy_man_is_temp(c: &mut Cpu, this: u32, name: u32) -> R<u32> {
    let index = call_buddy_man_find_roster_entry(c, this, name)?;
    call_buddy_man_is_temp_at(c, this, index)
}

/// `int BuddyMan::findRosterEntry(const char* name)` (0x262468): the index whose roster entry
/// names `name` (strcmp), or -1; the roster count is read once and the entry list re-read each
/// iteration.
pub fn buddy_man_find_roster_entry(c: &mut Cpu, this: u32, name: u32) -> R<u32> {
    let mut index = 0u32;
    let total = call_buddy_man_get_roster_count(c, this)? as i32 as i64;
    if total <= 0 {
        return Ok(0xffff_ffff);
    }
    loop {
        let entry = call_buddy_man_get_roster_entry(c, this, index)?;
        if entry != 0 {
            let same = ssx3_game_libc::mem::call_strcmp(c, entry, name)?;
            if same == 0 {
                return Ok(index);
            }
        }
        index = index.wrapping_add(1);
        if (index as i32 as i64) < total {
            if event_due(c) {
                deliver_event_here(c, 0x0026_24a0);
            }
            continue;
        }
        return Ok(0xffff_ffff);
    }
}

/// `int BuddyMan::getNumRosterEntries()` (0x262598): the roster list's count, or 0 when there is
/// no roster.
pub fn buddy_man_get_roster_count(c: &mut Cpu, this: u32) -> R<u32> {
    let roster = rd32(c, this.wrapping_add(BM_MP_ROSTER));
    if roster == 0 {
        return Ok(0);
    }
    crate::lobbyutil::call_lobby_list_get_count(c, roster)
}

/// `void* BuddyMan::getRosterEntry(int idx)` (0x2625c8): the roster entry at `idx` when `idx` is
/// non-negative and not past the count, else 0.
pub fn buddy_man_get_roster_entry(c: &mut Cpu, this: u32, index: i64) -> R<u32> {
    if index < 0 {
        return Ok(0);
    }
    let count = call_buddy_man_get_roster_count(c, this)? as i32 as i64;
    if count < index {
        return Ok(0);
    }
    let roster = rd32(c, this.wrapping_add(BM_MP_ROSTER));
    let value = call_full(
        c,
        LOBBY_LIST_GET_AT,
        [sx(roster) as u64, index as u64, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(value as u32)
}

/// `int BuddyMan::checkPresenceState(int sel)` (0x2628c0): map selection 0..3 to 0..3, else -1;
/// -1 when the buddy API is gone.
pub fn buddy_man_map_presence_state_2(c: &mut Cpu, this: u32, state: i64) -> R<u32> {
    if rd32(c, this.wrapping_add(BM_MP_BUDDY_API)) == 0 {
        return Ok(0xffff_ffff);
    }
    match state {
        0 => Ok(0),
        1 => Ok(1),
        2 => Ok(2),
        3 => Ok(3),
        _ => Ok(0xffff_ffff),
    }
}

// --- BuddyMan messages and challenges. --------------------------------------------------------

/// `int BuddyMan::getNumMessages()` (0x262938): `(mMessages._M_finish - mMessages._M_start) / 4`
/// as a signed arithmetic shift.
pub fn buddy_man_get_message_count(c: &mut Cpu, this: u32) -> R<u32> {
    let begin = rd32(c, this.wrapping_add(BM_MESSAGES_START));
    let end = rd32(c, this.wrapping_add(BM_MESSAGES_FINISH));
    Ok(((end.wrapping_sub(begin)) as i32 >> 2) as u32)
}

/// `int BuddyMan::countMessagesFromName(const char* name)` (0x262a08): find the roster entry and
/// count its messages.
pub fn buddy_man_count_messages_from(c: &mut Cpu, this: u32, name: u32) -> R<u32> {
    let index = call_buddy_man_find_roster_entry(c, this, name)?;
    crate::tagsunk_24::call_buddy_man_count_messages_from_at(c, this, index)
}

/// `bool BuddyMan::hasMessageFrom(const char* name)` (0x262a38): walk the message vector and
/// return 1 when any sender string compares equal to `name`.
pub fn buddy_man_has_message_from(c: &mut Cpu, this: u32, name: u32) -> R<u32> {
    let mut slot = rd32(c, this.wrapping_add(BM_MESSAGES_START));
    let end = rd32(c, this.wrapping_add(BM_MESSAGES_FINISH));
    if slot == end {
        return Ok(0);
    }
    let mut message = rd32(c, slot);
    loop {
        let sender = rd32(c, message);
        let same = ssx3_game_libc::mem::call_strcmp(c, sender, name)?;
        if same == 0 {
            return Ok(1);
        }
        let end_now = rd32(c, this.wrapping_add(BM_MESSAGES_FINISH));
        slot = slot.wrapping_add(4);
        if slot == end_now {
            return Ok(0);
        }
        message = rd32(c, slot);
        if event_due(c) {
            deliver_event_here(c, 0x0026_2a68);
        }
    }
}

/// `int BuddyMan::findChallenge(const char* name)` (0x262e20): the challenger vector index whose
/// name matches `name` (strcasecmp), or -1; null vector slots are skipped.
pub fn buddy_man_find_challenger_index(c: &mut Cpu, this: u32, name: u32) -> R<u32> {
    let end = rd32(c, this.wrapping_add(BM_M_CHALLENGERS_FINISH));
    let start = rd32(c, this.wrapping_add(BM_M_CHALLENGERS_START));
    let count = (end.wrapping_sub(start)) as i32 >> 2;
    if count == 0 {
        return Ok(0xffff_ffff);
    }
    let mut base = rd32(c, this.wrapping_add(BM_M_CHALLENGERS_START));
    let mut index = 0u32;
    loop {
        let slot = base.wrapping_add(index.wrapping_shl(2));
        let challenger = rd32(c, slot);

        let end_now = if challenger == 0 {
            rd32(c, this.wrapping_add(BM_M_CHALLENGERS_FINISH))
        } else {
            let entry_name = rd32(c, challenger.wrapping_add(CHALLENGER_NAME));
            let same = gcall(c, STRCASECMP, [entry_name, name])?;
            if same == 0 {
                return Ok(index);
            }
            rd32(c, this.wrapping_add(BM_M_CHALLENGERS_FINISH))
        };
        index = index.wrapping_add(1);
        let start_now = rd32(c, this.wrapping_add(BM_M_CHALLENGERS_START));
        let total = ((end_now.wrapping_sub(start_now)) as i32 >> 2) as i64;
        if ((index as i32 as i64) as u64) < (total as u64) {
            base = rd32(c, this.wrapping_add(BM_M_CHALLENGERS_START));
            if event_due(c) {
                deliver_event_here(c, 0x0026_2e58);
            }
            continue;
        }
        return Ok(0xffff_ffff);
    }
}

/// `void* BuddyMan::getChallenge(unsigned int i)` (0x263308): the challenger vector element at
/// `i`, or 0.
pub fn buddy_man_get_challenger(c: &mut Cpu, this: u32, index: u64) -> R<u32> {
    let begin = rd32(c, this.wrapping_add(BM_M_CHALLENGERS_START));
    let end = rd32(c, this.wrapping_add(BM_M_CHALLENGERS_FINISH));
    let count = (((end.wrapping_sub(begin)) as i32) >> 2) as i64;
    let count = count as u64;
    if index < count {
        let slot = begin.wrapping_add((index as u32).wrapping_shl(2));
        Ok(rd32(c, slot))
    } else {
        Ok(0)
    }
}

/// `int BuddyMan::hasChallengeFrom(const char* name)` (0x263128): 1 when some challenger's name
/// text equals `name` (strcmp), else 0. Each probe builds a temporary `cBXString` copy of `name`
/// (a Rust text value here) that is released again before the next probe or the return.
pub fn buddy_man_has_challenger(c: &mut Cpu, this: u32, name_full: u64) -> R<u32> {
    let start = rd32(c, this.wrapping_add(BM_M_CHALLENGERS_START));
    let end = rd32(c, this.wrapping_add(BM_M_CHALLENGERS_FINISH));
    if ((end.wrapping_sub(start)) as i32 >> 2) == 0 {
        return Ok(0);
    }
    let mut it = start;
    if it == end {
        return Ok(0);
    }
    loop {
        let challenger = rd32(c, it);
        let temp = bx::bx_string_ctor_cstr_value(c, name_full)?;
        let entry_name = c.lw(challenger);
        let same = call_full(c, STRCMP, [entry_name, name_full, 0, 0, 0, 0, 0, 0])?;
        bx::bx_string_dtor_value(c, temp)?;
        if same == 0 {
            return Ok(1);
        }
        it = it.wrapping_add(4);
        if it == rd32(c, this.wrapping_add(BM_M_CHALLENGERS_FINISH)) {
            return Ok(0);
        }
        if event_due(c) {
            deliver_event_here(c, 0x0026_3188);
        }
    }
}

/// `int BuddyMan::func_00263338(int idx)` (0x263338): query the roster entry at `idx` and test
/// its byte `+0xa7` bit 0 or its word `+0xa8` bit 20.
pub fn buddy_man_is_online_at(c: &mut Cpu, this: u32, index: i64) -> R<u32> {
    if index < 0 {
        return Ok(0);
    }
    let count = call_buddy_man_get_roster_count(c, this)? as i32 as i64;
    if count < index {
        return Ok(0);
    }
    let entry = call_full(
        c,
        BUDDY_MAN_GET_ROSTER_ENTRY,
        [sx(this) as u64, index as u64, 0, 0, 0, 0, 0, 0],
    )? as u32;
    if entry == 0 {
        return Ok(0);
    }
    let byte = c.lbu(entry.wrapping_add(ROSTER_ENTRY_BYTE)) as u32;
    if byte & 1 != 0 {
        return Ok(1);
    }
    let word = rd32(c, entry.wrapping_add(ROSTER_ENTRY_WORD));
    Ok(((word & ROSTER_ENTRY_ONLINE_BIT) != 0) as u32)
}

/// `int BuddyMan::func_002633c8(const char* name)` (0x2633c8): find the roster entry and test
/// `isOnlineAt`.
pub fn buddy_man_is_online(c: &mut Cpu, this: u32, name: u32) -> R<u32> {
    let index = call_buddy_man_find_roster_entry(c, this, name)?;
    call_buddy_man_is_online_at(c, this, index)
}

/// `int BuddyMan_IsSameProductAt(BuddyMan* self, int index)` (0x2633f8): whether a player's
/// presence names this game.
pub fn buddy_man_is_same_product_at(c: &mut Cpu, this: u64, index: u64) -> R<u64> {
    const KEY_PRODUCT: u32 = 0x004a_31f8; // "S"
    const NO_TEXT: u32 = 0x004a_2f40;
    const PRODUCT_SIZE: i64 = 0x10;
    if (index as i64) < 0 {
        return Ok(0);
    }
    let count = call_wide(c, BUDDY_MAN_GET_ROSTER_COUNT, [this])?;
    c.g[V0][0] = 0;
    if (count as i64) < index as i64 {
        return Ok(0);
    }
    let entry = call_wide(c, BUDDY_MAN_GET_ROSTER_ENTRY, [this, index])? as u32;
    if entry == 0 {
        return Ok(0);
    }
    let field = tag_field_find(c, entry.wrapping_add(ENTRY_PRODUCT_TEXT), KEY_PRODUCT);
    let theirs = string_value(c, field, PRODUCT_SIZE, NO_TEXT);
    let ours = c.lw((this as u32).wrapping_add(BM_M_RESOURCE)) as u32;
    Ok((guest_text(c, ours) == theirs.text()).into())
}

/// `int BuddyMan::isInSameGameByName(const char* name)` (0x263490): find the roster entry and
/// test `isSameProductAt`.
pub fn buddy_man_is_same_product(c: &mut Cpu, this: u32, name: u32) -> R<u32> {
    let index = call_buddy_man_find_roster_entry(c, this, name)?;
    call_buddy_man_is_same_product_at(c, this, index)
}

/// `int BuddyMan::rosterCompare(void* key, void* value, char* a, char* b)` (0x2634c0): order two
/// names with `strcasecmp`; null `a` sorts by `b != 0`, null `b` sorts first.
pub fn buddy_man_roster_compare(c: &mut Cpu, a: u64, b: u64) -> R<u32> {
    if a == 0 {
        return Ok((0u64 < b) as u32);
    }
    if b == 0 {
        return Ok(0xffff_ffff);
    }
    let value = call_full(c, STRCASECMP, [a, b, 0, 0, 0, 0, 0, 0])?;
    Ok(value as u32)
}

/// `void BuddyMan::removeMessageAt(int idx)` (0x2635a8): remove message `idx` from the vector
/// (shifting the tail down with `memmove`) and delete the non-null message through its virtual
/// deleting destructor.
pub fn buddy_man_delete_message_at(c: &mut Cpu, this: u32, index: u32) -> R<()> {
    let offset = index.wrapping_shl(2);
    let begin = rd32(c, this.wrapping_add(BM_MESSAGES_START));
    let end = rd32(c, this.wrapping_add(BM_MESSAGES_FINISH));
    let slot = begin.wrapping_add(offset);
    let next = slot.wrapping_add(4);
    let item = rd32(c, slot);
    if next != end {
        let end_now = rd32(c, this.wrapping_add(BM_MESSAGES_FINISH));
        let count = ((end_now.wrapping_sub(next)) as i32 >> 2) as u32;
        let bytes = count.wrapping_shl(2);
        ssx3_game_sys::string::call_memmove(c, slot, next, bytes)?;
    }
    let end_now = rd32(c, this.wrapping_add(BM_MESSAGES_FINISH));
    let new_end = end_now.wrapping_sub(4);
    let item_zero = item == 0;
    wr32(c, this.wrapping_add(BM_MESSAGES_FINISH), new_end);
    if !item_zero {
        let vptr = rd32(c, item.wrapping_add(MESSAGE_VPTR));
        let delta = c.lh(vptr.wrapping_add(8)) as u32;
        let target = rd32(c, vptr.wrapping_add(0xc));
        let adjusted = item.wrapping_add(delta);
        gcall(c, target, [adjusted, 3])?;
    }
    Ok(())
}

/// `void* BuddyMan::getMessage(unsigned int i)` (0x263630): the message vector element at `i`,
/// or 0.
pub fn buddy_man_get_message(c: &mut Cpu, this: u32, index: u64) -> R<u32> {
    let begin = rd32(c, this.wrapping_add(BM_MESSAGES_START));
    let end = rd32(c, this.wrapping_add(BM_MESSAGES_FINISH));
    let count = (((end.wrapping_sub(begin)) as i32) >> 2) as i64;
    let count = count as u64;
    if index < count {
        let slot = begin.wrapping_add((index as u32).wrapping_shl(2));
        Ok(rd32(c, slot))
    } else {
        Ok(0)
    }
}

// --- Net_StartConnect. ------------------------------------------------------------------------

/// `void Net_StartConnect(NetStart* self)` (0x2636a8): connect the comm system, then copy the
/// busy/idle timeout float from the globals into `self+4` and mark `self` started.
pub fn net_start_connect(c: &mut Cpu, this: u32, a1: u64) -> R<u32> {
    let comm_at = gp_sub(c, GP_COMM_SYSTEM);
    let comm = rd32(c, comm_at);
    call_full(c, COMM_SYSTEM_CONNECT, [sx(comm), a1, 0, 0, 0, 0, 0, 0])?;
    let comm_at = gp_sub(c, GP_COMM_SYSTEM);
    let comm = rd32(c, comm_at);
    let busy = rd32(c, comm.wrapping_add(COMM_FIELD_2C)) != 0;
    let src = if busy {
        gp_sub(c, GP_START_FLOAT_BUSY)
    } else {
        gp_sub(c, GP_START_FLOAT_IDLE)
    };
    let bits = rd32(c, src);
    wr32(c, this.wrapping_add(4), bits);
    wr32(c, this, 1);
    Ok(1)
}

// --- cSetupMan create/destroy/constructor/packets. --------------------------------------------

/// `cSetupMan* cSetupMan_createInstance(int channel, int isHost, int ranked)` (0x264030):
/// allocate the object, construct it and store the singleton pointer at `gp+0x2dc`; returns it.
pub fn c_setup_man_create(c: &mut Cpu, a0: u32, a1: u32, a2: u32) -> R<u32> {
    let mem = ssx3_game_mem::allocate::call_ea_mem_alloc_named_a(
        c,
        SM_CTOR_SIZE,
        SETUP_MAN_ALLOC_TAG,
        ALLOC_FLAGS,
        0,
    )?;
    let this = call_c_setup_man_ctor(c, mem, a0, a1, a2)?;
    let slot = gp_add(c, GP_SETUP_MAN);
    wr32(c, slot, this);
    Ok(this)
}

/// `void cSetupMan_destroyInstance()` (0x264098): destroy the singleton with delete flags 3 and
/// clear its pointer.
pub fn c_setup_man_destroy(c: &mut Cpu) -> R<()> {
    let slot = gp_add(c, GP_SETUP_MAN);
    let this = rd32(c, slot);
    if this == 0 {
        return Ok(());
    }
    crate::tagsunk_9::call_c_setup_man_dtor(c, this, 3)?;
    let slot = gp_add(c, GP_SETUP_MAN);
    wr32(c, slot, 0);
    Ok(())
}

/// `cSetupMan::cSetupMan(int channel, int isHost, int ranked)` (0x2640c0): initialise the
/// fields, clear both packet queues with `EA_MemSet` and return `this`.
pub fn c_setup_man_ctor(c: &mut Cpu, this: u32, a1: u32, a2: u32, a3: u32) -> R<u32> {
    wr32(c, this.wrapping_add(SM_M_CHANNEL), a1);
    wr32(c, this.wrapping_add(SM_M_IS_HOST), a2);
    wr32(c, this.wrapping_add(SM_M_PACKET_CACHE), 0);
    wr32(c, this.wrapping_add(SM_UNK_118), 0);
    wr32(c, this.wrapping_add(SM_UNK_11C), 0);
    wr32(c, this.wrapping_add(SM_READ_HEAD), 0);
    wr32(c, this.wrapping_add(SM_READ_TAIL), 0);
    wr32(c, this.wrapping_add(SM_M_RANKED), a3);
    wr32(c, this.wrapping_add(SM_M_STATE), 1);
    ssx3_game_libc::mem::call_ea_mem_set(
        c,
        this.wrapping_add(SM_QUEUE_CLEAR_DST0),
        0,
        SM_QUEUE_CLEAR_BYTES,
    )?;
    wr32(c, this.wrapping_add(SM_WRITE_HEAD), 0);
    wr32(c, this.wrapping_add(SM_WRITE_TAIL), 0);
    ssx3_game_libc::mem::call_ea_mem_set(
        c,
        this.wrapping_add(SM_QUEUE_CLEAR_DST1),
        0,
        SM_QUEUE_CLEAR_BYTES,
    )?;
    Ok(this)
}

/// `tGameCommPacket* cSetupMan_allocPacket()` (0x264960): allocate one 0xf0-byte packet.
pub fn c_setup_man_alloc_packet(c: &mut Cpu) -> R<u32> {
    ssx3_game_mem::allocate::call_ea_mem_alloc_named_a(
        c,
        SETUP_MAN_PACKET_SIZE,
        SETUP_MAN_PACKET_ALLOC_TAG,
        ALLOC_FLAGS,
        0,
    )
}

/// `void cSetupMan_freePacket(tGameCommPacket* packet)` (0x264990): free the packet passed in
/// the second argument lane (`a1`, as the old wrapper moves `a1` into `a0`).
pub fn c_setup_man_free_packet(c: &mut Cpu, packet: u32) -> R<()> {
    ssx3_game_mem::delete::call_builtin_delete_a(c, packet)?;
    Ok(())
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

fn a_buddy_man_reconnect(c: &mut Cpu) {
    adapt(c, e_buddy_man_reconnect)
}

fn e_buddy_man_reconnect(c: &mut Cpu, a: &Args) -> Done {
    buddy_man_reconnect(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_buddy_man_disconnect(c: &mut Cpu) {
    adapt(c, e_buddy_man_disconnect)
}

fn e_buddy_man_disconnect(c: &mut Cpu, a: &Args) -> Done {
    buddy_man_disconnect(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_buddy_man_is_connected(c: &mut Cpu) {
    adapt(c, e_buddy_man_is_connected)
}

fn e_buddy_man_is_connected(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(buddy_man_is_connected(c, a.w(0))?))
}

fn a_buddy_man_update(c: &mut Cpu) {
    adapt(c, e_buddy_man_update)
}

fn e_buddy_man_update(c: &mut Cpu, a: &Args) -> Done {
    buddy_man_update(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_buddy_man_create_api(c: &mut Cpu) {
    adapt(c, e_buddy_man_create_api)
}

fn e_buddy_man_create_api(c: &mut Cpu, a: &Args) -> Done {
    buddy_man_create_api(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_buddy_man_destroy_api(c: &mut Cpu) {
    adapt(c, e_buddy_man_destroy_api)
}

fn e_buddy_man_destroy_api(c: &mut Cpu, a: &Args) -> Done {
    buddy_man_destroy_api(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_buddy_man_count_permanent_entries(c: &mut Cpu) {
    adapt(c, e_buddy_man_count_permanent_entries)
}

fn e_buddy_man_count_permanent_entries(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(buddy_man_count_permanent_entries(c, a.w(0))?))
}

fn a_buddy_man_count_temp_entries(c: &mut Cpu) {
    adapt(c, e_buddy_man_count_temp_entries)
}

fn e_buddy_man_count_temp_entries(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(buddy_man_count_temp_entries(c, a.w(0))?))
}

fn a_buddy_man_is_buddy(c: &mut Cpu) {
    adapt(c, e_buddy_man_is_buddy)
}

fn e_buddy_man_is_buddy(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(buddy_man_is_buddy(c, a.w(0), a.w(1))?))
}

fn a_buddy_man_is_blocked(c: &mut Cpu) {
    adapt(c, e_buddy_man_is_blocked)
}

fn e_buddy_man_is_blocked(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(buddy_man_is_blocked(c, a.w(0), a.w(1))?))
}

fn a_buddy_man_is_temp_at(c: &mut Cpu) {
    adapt(c, e_buddy_man_is_temp_at)
}

fn e_buddy_man_is_temp_at(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(buddy_man_is_temp_at(c, a.w(0), a.w(1))?))
}

fn a_buddy_man_is_temp(c: &mut Cpu) {
    adapt(c, e_buddy_man_is_temp)
}

fn e_buddy_man_is_temp(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(buddy_man_is_temp(c, a.w(0), a.w(1))?))
}

fn a_buddy_man_find_roster_entry(c: &mut Cpu) {
    adapt(c, e_buddy_man_find_roster_entry)
}

fn e_buddy_man_find_roster_entry(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(buddy_man_find_roster_entry(c, a.w(0), a.w(1))?))
}

fn a_buddy_man_get_roster_count(c: &mut Cpu) {
    adapt(c, e_buddy_man_get_roster_count)
}

fn e_buddy_man_get_roster_count(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(buddy_man_get_roster_count(c, a.w(0))?))
}

fn a_buddy_man_get_roster_entry(c: &mut Cpu) {
    adapt(c, e_buddy_man_get_roster_entry)
}

fn e_buddy_man_get_roster_entry(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(buddy_man_get_roster_entry(
        c,
        a.w(0),
        a.d(1) as i64,
    )?))
}

fn a_buddy_man_map_presence_state_2(c: &mut Cpu) {
    adapt(c, e_buddy_man_map_presence_state_2)
}

fn e_buddy_man_map_presence_state_2(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(buddy_man_map_presence_state_2(
        c,
        a.w(0),
        a.d(1) as i64,
    )?))
}

fn a_buddy_man_get_message_count(c: &mut Cpu) {
    adapt(c, e_buddy_man_get_message_count)
}

fn e_buddy_man_get_message_count(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(buddy_man_get_message_count(c, a.w(0))?))
}

fn a_buddy_man_count_messages_from(c: &mut Cpu) {
    adapt(c, e_buddy_man_count_messages_from)
}

fn e_buddy_man_count_messages_from(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(buddy_man_count_messages_from(c, a.w(0), a.w(1))?))
}

fn a_buddy_man_has_message_from(c: &mut Cpu) {
    adapt(c, e_buddy_man_has_message_from)
}

fn e_buddy_man_has_message_from(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(buddy_man_has_message_from(c, a.w(0), a.w(1))?))
}

fn a_buddy_man_find_challenger_index(c: &mut Cpu) {
    adapt(c, e_buddy_man_find_challenger_index)
}

fn e_buddy_man_find_challenger_index(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(buddy_man_find_challenger_index(
        c,
        a.w(0),
        a.w(1),
    )?))
}

fn a_buddy_man_has_challenger(c: &mut Cpu) {
    adapt(c, e_buddy_man_has_challenger)
}

fn e_buddy_man_has_challenger(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(buddy_man_has_challenger(c, a.w(0), a.d(1))?))
}

fn a_buddy_man_get_challenger(c: &mut Cpu) {
    adapt(c, e_buddy_man_get_challenger)
}

fn e_buddy_man_get_challenger(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(buddy_man_get_challenger(c, a.w(0), a.d(1))?))
}

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_buddy_man_is_same_product_at(c: &mut Cpu) {
    adapt(c, e_buddy_man_is_same_product_at)
}

fn e_buddy_man_is_same_product_at(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(buddy_man_is_same_product_at(c, a.d(0), a.d(1))?))
}

fn a_buddy_man_is_online_at(c: &mut Cpu) {
    adapt(c, e_buddy_man_is_online_at)
}

fn e_buddy_man_is_online_at(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(buddy_man_is_online_at(c, a.w(0), a.d(1) as i64)?))
}

fn a_buddy_man_is_online(c: &mut Cpu) {
    adapt(c, e_buddy_man_is_online)
}

fn e_buddy_man_is_online(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(buddy_man_is_online(c, a.w(0), a.w(1))?))
}

fn a_buddy_man_is_same_product(c: &mut Cpu) {
    adapt(c, e_buddy_man_is_same_product)
}

fn e_buddy_man_is_same_product(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(buddy_man_is_same_product(c, a.w(0), a.w(1))?))
}

fn a_buddy_man_roster_compare(c: &mut Cpu) {
    adapt(c, e_buddy_man_roster_compare)
}

fn e_buddy_man_roster_compare(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(buddy_man_roster_compare(c, a.d(2), a.d(3))?))
}

fn a_buddy_man_delete_message_at(c: &mut Cpu) {
    adapt(c, e_buddy_man_delete_message_at)
}

fn e_buddy_man_delete_message_at(c: &mut Cpu, a: &Args) -> Done {
    buddy_man_delete_message_at(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_buddy_man_get_message(c: &mut Cpu) {
    adapt(c, e_buddy_man_get_message)
}

fn e_buddy_man_get_message(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(buddy_man_get_message(c, a.w(0), a.d(1))?))
}

fn a_net_start_connect(c: &mut Cpu) {
    adapt(c, e_net_start_connect)
}

fn e_net_start_connect(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(net_start_connect(c, a.w(0), a.d(1))?))
}

fn a_c_setup_man_create(c: &mut Cpu) {
    adapt(c, e_c_setup_man_create)
}

fn e_c_setup_man_create(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(c_setup_man_create(c, a.w(0), a.w(1), a.w(2))?))
}

fn a_c_setup_man_destroy(c: &mut Cpu) {
    adapt(c, e_c_setup_man_destroy)
}

fn e_c_setup_man_destroy(c: &mut Cpu, _: &Args) -> Done {
    c_setup_man_destroy(c)?;
    Ok(Out::VOID)
}

fn a_c_setup_man_ctor(c: &mut Cpu) {
    adapt(c, e_c_setup_man_ctor)
}

fn e_c_setup_man_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(c_setup_man_ctor(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
        a.w(3),
    )?))
}

fn a_c_setup_man_alloc_packet(c: &mut Cpu) {
    adapt(c, e_c_setup_man_alloc_packet)
}

fn e_c_setup_man_alloc_packet(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(c_setup_man_alloc_packet(c)?))
}

fn a_c_setup_man_free_packet(c: &mut Cpu) {
    adapt(c, e_c_setup_man_free_packet)
}

fn e_c_setup_man_free_packet(c: &mut Cpu, a: &Args) -> Done {
    c_setup_man_free_packet(c, a.w(1))?;
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, adapter, name).
/// BuddyMan_GetRosterEntry called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_buddy_man_get_roster_entry(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002625c8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_buddy_man_get_roster_entry)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [x0 as u64, ssx3_ee_rt::cpu::sx(x1), 0, 0, 0, 0, 0, 0],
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
        let r = buddy_man_get_roster_entry(c, x0, ssx3_ee_rt::cpu::sx(x1) as i64);
        done_u32(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// BuddyMan_Reconnect called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_buddy_man_reconnect(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002613c8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_buddy_man_reconnect)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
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
        let r = buddy_man_reconnect(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// BuddyMan_Disconnect called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_buddy_man_disconnect(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00261408;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_buddy_man_disconnect)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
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
        let r = buddy_man_disconnect(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// BuddyMan_IsConnected called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_buddy_man_is_connected(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00261460;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_buddy_man_is_connected)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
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
        let r = buddy_man_is_connected(c, x0);
        done_u32(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// BuddyMan_DestroyApi called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_buddy_man_destroy_api(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00261530;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_buddy_man_destroy_api)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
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
        let r = buddy_man_destroy_api(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// BuddyMan_IsTempAt called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_buddy_man_is_temp_at(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00262400;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_buddy_man_is_temp_at)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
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
        let r = buddy_man_is_temp_at(c, x0, x1);
        done_u32(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// BuddyMan_FindRosterEntry called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_buddy_man_find_roster_entry(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00262468;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_buddy_man_find_roster_entry)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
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
        let r = buddy_man_find_roster_entry(c, x0, x1);
        done_u32(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// BuddyMan_GetRosterCount called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_buddy_man_get_roster_count(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00262598;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_buddy_man_get_roster_count)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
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
        let r = buddy_man_get_roster_count(c, x0);
        done_u32(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// BuddyMan_IsOnlineAt called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_buddy_man_is_online_at(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00263338;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_buddy_man_is_online_at)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [x0 as u64, ssx3_ee_rt::cpu::sx(x1), 0, 0, 0, 0, 0, 0],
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
        let r = buddy_man_is_online_at(c, x0, ssx3_ee_rt::cpu::sx(x1) as i64);
        done_u32(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// BuddyMan_IsSameProductAt called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_buddy_man_is_same_product_at(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002633f8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_buddy_man_is_same_product_at)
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
        let r = buddy_man_is_same_product_at(c, ssx3_ee_rt::cpu::sx(x0), ssx3_ee_rt::cpu::sx(x1));
        done_u64(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// cSetupMan_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_c_setup_man_ctor(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002640c0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_c_setup_man_ctor)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [x0 as u64, x1 as u64, x2 as u64, x3 as u64, 0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = c_setup_man_ctor(c, x0, x1, x2, x3);
        done_u32(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0026_13c8, a_buddy_man_reconnect, "BuddyMan_Reconnect"),
    (0x0026_1408, a_buddy_man_disconnect, "BuddyMan_Disconnect"),
    (
        0x0026_1460,
        a_buddy_man_is_connected,
        "BuddyMan_IsConnected",
    ),
    (0x0026_1490, a_buddy_man_update, "BuddyMan_Update"),
    (0x0026_14e8, a_buddy_man_create_api, "BuddyMan_CreateApi"),
    (0x0026_1530, a_buddy_man_destroy_api, "BuddyMan_DestroyApi"),
    (
        0x0026_2280,
        a_buddy_man_count_permanent_entries,
        "BuddyMan_CountPermanentEntries",
    ),
    (
        0x0026_22f0,
        a_buddy_man_count_temp_entries,
        "BuddyMan_CountTempEntries",
    ),
    (0x0026_2360, a_buddy_man_is_buddy, "BuddyMan_IsBuddy"),
    (0x0026_23b0, a_buddy_man_is_blocked, "BuddyMan_IsBlocked"),
    (0x0026_2400, a_buddy_man_is_temp_at, "BuddyMan_IsTempAt"),
    (0x0026_2438, a_buddy_man_is_temp, "BuddyMan_IsTemp"),
    (
        0x0026_2468,
        a_buddy_man_find_roster_entry,
        "BuddyMan_FindRosterEntry",
    ),
    (
        0x0026_2598,
        a_buddy_man_get_roster_count,
        "BuddyMan_GetRosterCount",
    ),
    (
        0x0026_25c8,
        a_buddy_man_get_roster_entry,
        "BuddyMan_GetRosterEntry",
    ),
    (
        0x0026_28c0,
        a_buddy_man_map_presence_state_2,
        "BuddyMan_MapPresenceState",
    ),
    (
        0x0026_2938,
        a_buddy_man_get_message_count,
        "BuddyMan_GetMessageCount",
    ),
    (
        0x0026_2a08,
        a_buddy_man_count_messages_from,
        "BuddyMan_CountMessagesFrom",
    ),
    (
        0x0026_2a38,
        a_buddy_man_has_message_from,
        "BuddyMan_HasMessageFrom",
    ),
    (
        0x0026_2e20,
        a_buddy_man_find_challenger_index,
        "BuddyMan_FindChallengerIndex",
    ),
    (
        0x0026_3308,
        a_buddy_man_get_challenger,
        "BuddyMan_GetChallenger",
    ),
    (
        0x0026_3128,
        a_buddy_man_has_challenger,
        "BuddyMan_HasChallenger",
    ),
    (0x0026_3338, a_buddy_man_is_online_at, "BuddyMan_IsOnlineAt"),
    (0x0026_33c8, a_buddy_man_is_online, "BuddyMan_IsOnline"),
    (
        0x0026_33f8,
        a_buddy_man_is_same_product_at,
        "BuddyMan_IsSameProductAt",
    ),
    (
        0x0026_3490,
        a_buddy_man_is_same_product,
        "BuddyMan_IsSameProduct",
    ),
    (
        0x0026_34c0,
        a_buddy_man_roster_compare,
        "BuddyMan_RosterCompare",
    ),
    (
        0x0026_35a8,
        a_buddy_man_delete_message_at,
        "BuddyMan_DeleteMessageAt",
    ),
    (0x0026_3630, a_buddy_man_get_message, "BuddyMan_GetMessage"),
    (0x0026_36a8, a_net_start_connect, "Net_StartConnect"),
    (0x0026_4030, a_c_setup_man_create, "cSetupMan_Create"),
    (0x0026_4098, a_c_setup_man_destroy, "cSetupMan_Destroy"),
    (0x0026_40c0, a_c_setup_man_ctor, "cSetupMan_ctor"),
    (
        0x0026_4960,
        a_c_setup_man_alloc_packet,
        "cSetupMan_AllocPacket",
    ),
    (
        0x0026_4990,
        a_c_setup_man_free_packet,
        "cSetupMan_FreePacket",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, Map, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};

    /// This module's gate word and magic (`target/gate/native/n21/gates.tsv` row `tagsunk_3`).
    const GATE: u32 = DATA + 0x2a70;
    const MAGIC: u32 = 0x5e21_0038;

    const RESULT: u32 = DATA + 0x10000;
    const CFG: u32 = DATA + 0x10100;
    const JOURNAL: u32 = DATA + 0x13000;

    // Fixture ranges (all inside DATA+0x10000..0x40000).
    const OBJ: u32 = DATA + 0x20000;
    const SETUP_OBJ: u32 = DATA + 0x20400;
    const COMM: u32 = DATA + 0x20600;
    const COMM2: u32 = DATA + 0x20700;
    const API: u32 = DATA + 0x20800;
    const LOBBY: u32 = DATA + 0x20900;
    const LIST: u32 = DATA + 0x21000;
    const ELEM_BASE: u32 = DATA + 0x23000;
    const VT: u32 = DATA + 0x24000;
    const STR: u32 = DATA + 0x25000;
    const ENTRIES: u32 = DATA + 0x26000;
    const NAME: u32 = DATA + 0x27000;
    const MESSAGE_OBJ: u32 = DATA + 0x28000;
    const MESSAGES_ARR: u32 = DATA + 0x29000;
    const CHALLENGER_OBJ: u32 = DATA + 0x2a000;
    const CHALLENGERS_ARR: u32 = DATA + 0x2b000;
    const ROSTER_ENTRY: u32 = DATA + 0x2c000;

    const CFG_CREATE_PTR: u32 = 0x00;
    const CFG_ALLOC_PTR: u32 = 0x04;
    const CFG_RCOUNT: u32 = 0x08;
    const CFG_FOUND_INDEX: u32 = 0x0c;
    const CFG_ISTEMP_PATTERN: u32 = 0x10;
    const CFG_AT_ANSWER: u32 = 0x14;
    const CFG_COUNT_ANSWER: u32 = 0x1c;
    const CFG_ENTRY_MODE: u32 = 0x20;
    const CFG_ENTRY_PTR: u32 = 0x24;
    const CFG_ENTRY_COUNT: u32 = 0x28;
    const CFG_ENTRY_BASE: u32 = 0x2c;
    const CFG_ENTRY_NULL_MASK: u32 = 0x30;
    const CFG_STRCMP_MATCH: u32 = 0x38;
    const CFG_STRCASECMP_MATCH: u32 = 0x40;
    const CFG_COMM_AFTER: u32 = 0x48;
    const CFG_COMM_NEW_PTR: u32 = 0x4c;
    const CFG_LIST_GET_AT_PTR: u32 = 0x50;

    const J_CONNECT_T0: u32 = 0x00;
    const J_CONNECT_T1: u32 = 0x08;
    const J_SETPRES_T0: u32 = 0x10;
    const J_SETPRES_T1: u32 = 0x18;

    /// A real method implementation used as the fixture's virtual target (`cGameComm` slot).
    const VTABLE_TARGET: u32 = 0x0025_8cb0;

    fn put32(c: &mut Cpu, at: u32, v: u32) {
        c.bus.write32(at, v);
    }

    fn cfg(c: &mut Cpu, off: u32) -> u32 {
        c.bus.read32(CFG + off)
    }

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    fn save_result(c: &mut Cpu) {
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    macro_rules! wrapped {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                save_result(c);
            }
        };
    }

    // --- Gated fake callees. -------------------------------------------------------------------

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
                $(hook(ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)), $name);)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_buddy_man_connect s06 OVERRIDE_00261248 f_00261248__generated |c| {
            c.bus.write64(JOURNAL + J_CONNECT_T0, c.g[T0][0]);
            c.bus.write64(JOURNAL + J_CONNECT_T1, c.g[T1][0]);
            answer(c, 0)
        };
        fake_buddy_man_set_presence s07 OVERRIDE_00262768 f_00262768__generated |c| {
            c.bus.write64(JOURNAL + J_SETPRES_T0, c.g[T0][0]);
            c.bus.write64(JOURNAL + J_SETPRES_T1, c.g[T1][0]);
            answer(c, 0)
        };
        fake_buddy_man_destroy_api s06 OVERRIDE_00261530 f_00261530__generated |c| answer(c, 0);
        fake_buddy_api_process s14 OVERRIDE_003F17D8 f_003f17d8__generated |c| answer(c, 0);
        fake_buddy_man_disconnect s06 OVERRIDE_00261408 f_00261408__generated |c| answer(c, 0);
        fake_buddy_api_create s14 OVERRIDE_003F0710 f_003f0710__generated |c| {
            let v = cfg(c, CFG_CREATE_PTR);
            answer(c, v)
        };
        fake_buddy_api_set_callback s14 OVERRIDE_003F17C8 f_003f17c8__generated |c| answer(c, 0);
        fake_buddy_api_destroy s14 OVERRIDE_003F07A0 f_003f07a0__generated |c| answer(c, 0);
        fake_buddy_api_flush_roster s14 OVERRIDE_003F0BE0 f_003f0be0__generated |c| answer(c, 0);
        fake_lobby_man_send_decline s06 OVERRIDE_0025FC28 f_0025fc28__generated |c| answer(c, 0);
        fake_buddy_man_get_roster_count s07 OVERRIDE_00262598 f_00262598__generated |c| {
            let v = cfg(c, CFG_RCOUNT);
            answer(c, v)
        };
        fake_buddy_man_get_roster_entry s07 OVERRIDE_002625C8 f_002625c8__generated |c| {
            let index = c.g[A1][0] as u32;
            let mode = cfg(c, CFG_ENTRY_MODE);
            let ptr = if mode == 0 {
                cfg(c, CFG_ENTRY_PTR)
            } else if index >= cfg(c, CFG_ENTRY_COUNT) {
                0
            } else if (cfg(c, CFG_ENTRY_NULL_MASK) >> (index & 31)) & 1 != 0 {
                0
            } else {
                cfg(c, CFG_ENTRY_BASE).wrapping_add(index.wrapping_mul(0x20))
            };
            answer(c, ptr)
        };
        fake_buddy_man_find_roster_entry s07 OVERRIDE_00262468 f_00262468__generated |c| {
            let v = cfg(c, CFG_FOUND_INDEX);
            answer(c, v)
        };
        fake_buddy_man_is_buddy_at s07 OVERRIDE_00262390 f_00262390__generated |c| {
            let v = cfg(c, CFG_AT_ANSWER);
            answer(c, v)
        };
        fake_buddy_man_is_blocked_at s07 OVERRIDE_002623E0 f_002623e0__generated |c| {
            let v = cfg(c, CFG_AT_ANSWER);
            answer(c, v)
        };
        fake_buddy_man_is_temp_at s07 OVERRIDE_00262400 f_00262400__generated |c| {
            let index = c.g[A1][0] as u32;
            let bit = (cfg(c, CFG_ISTEMP_PATTERN) >> (index & 31)) & 1;
            answer(c, bit)
        };
        fake_buddy_man_count_messages_from_at s07 OVERRIDE_00262950 f_00262950__generated |c| {
            let v = cfg(c, CFG_COUNT_ANSWER);
            answer(c, v)
        };
        fake_buddy_man_is_online_at s07 OVERRIDE_00263338 f_00263338__generated |c| {
            let v = cfg(c, CFG_AT_ANSWER);
            answer(c, v)
        };
        fake_buddy_man_is_same_product_at s07 OVERRIDE_002633F8 f_002633f8__generated |c| {
            let v = cfg(c, CFG_AT_ANSWER);
            answer(c, v)
        };
        fake_lobby_list_get_count s14 OVERRIDE_003EE550 f_003ee550__generated |c| {
            let v = cfg(c, CFG_RCOUNT);
            answer(c, v)
        };
        fake_lobby_list_get_at s14 OVERRIDE_003EE560 f_003ee560__generated |c| {
            let v = cfg(c, CFG_LIST_GET_AT_PTR);
            answer(c, v)
        };
        fake_strcmp s15 OVERRIDE_004165A8 f_004165a8__generated |c| {
            let a = c.g[A0][0];
            let m = c.bus.read64(CFG + CFG_STRCMP_MATCH);
            answer(c, if a == m { 0 } else { 1 })
        };
        fake_strcasecmp s15 OVERRIDE_0041AA88 f_0041aa88__generated |c| {
            let a = c.g[A0][0];
            let m = c.bus.read64(CFG + CFG_STRCASECMP_MATCH);
            answer(c, if a == m { 0 } else { 7 })
        };
        fake_memmove s15 OVERRIDE_0041610C f_0041610c__generated |c| answer(c, 0);
        fake_comm_system_connect s06 OVERRIDE_00255F50 f_00255f50__generated |c| {
            let comm = c.g[A0][0] as u32;
            let after = cfg(c, CFG_COMM_AFTER);
            if comm != 0 {
                c.bus.write32(comm.wrapping_add(COMM_FIELD_2C), after);
            }
            let newp = cfg(c, CFG_COMM_NEW_PTR);
            if newp != 0 {
                c.bus.write32(GAME_GP.wrapping_sub(GP_COMM_SYSTEM), newp);
            }
            answer(c, 0)
        };
        fake_ea_mem_alloc_named s10 OVERRIDE_00317D70 f_00317d70__generated |c| {
            let v = cfg(c, CFG_ALLOC_PTR);
            answer(c, v)
        };
        fake_builtin_delete s10 OVERRIDE_00317E50 f_00317e50__generated |c| answer(c, 0);
        fake_ea_mem_free s10 OVERRIDE_00317E98 f_00317e98__generated |c| answer(c, 0);
        fake_ea_memset s14 OVERRIDE_003E6448 f_003e6448__generated |c| answer(c, 0);
        fake_c_setup_man_dtor s07 OVERRIDE_00264138 f_00264138__generated |c| answer(c, 0);
        fake_c_setup_man_ctor s07 OVERRIDE_002640C0 f_002640c0__generated |c| {
            let this = c.g[A0][0] as u32;
            answer(c, this)
        };
        fake_vtable_target s06 OVERRIDE_00258CB0 f_00258cb0__generated |c| answer(c, 0);
    }

    fn start(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
        c.bus.write64(RESULT, 0);
        for i in 0..0x80u32 / 4 {
            c.bus.write32(CFG + 4 * i, 0);
        }
        for i in 0..0x40u32 / 4 {
            c.bus.write32(JOURNAL + 4 * i, 0);
        }
        r
    }

    fn run_calls(
        typed: fn(&mut Cpu),
        entry: u32,
        seeds: u32,
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        fakes::boundary(typed, seeds, &|c, seed| {
            let mut r = start(c, seed, entry);
            fix(c, &mut r, seed);
            arm(c);
        });
    }

    fn run_leaf(
        typed: fn(&mut Cpu),
        entry: u32,
        seeds: u32,
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| {
                let mut r = start(c, seed, entry);
                fix(c, &mut r, seed);
                arm(c);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- BuddyMan_Reconnect. --------------------------------------------------------------------
    // Branches: port negative (0x80000000, -1) -> return; port >= 0 with state 1 (connecting)
    // -> return without calling; port 0 / positive / 0x7fffffff with state != 1 -> Connect with
    // the stored port, user name, password and resource string (t0/t1 journaled).

    #[test]
    fn buddy_man_reconnect_boundary() {
        run_calls(a_buddy_man_reconnect, 0x0026_13c8, 64, &|c, r, seed| {
            fill(c, r, OBJ, 0x100 / 4);
            let sel = seed % 8;
            let port = match sel {
                0 => 0x8000_0000,
                1 => 0,
                2 => 0,
                3 => 0x7fff_ffff,
                _ => r.next_u32() & 0x7fff_ffff,
            };
            put32(c, OBJ + BM_MI_PORT, port);
            if sel == 1 {
                put32(c, OBJ + BM_M_STATE, 1);
            } else if sel == 3 {
                put32(c, OBJ + BM_M_STATE, 0xffff_ffff);
            } else {
                put32(c, OBJ + BM_M_STATE, r.next_u32() & !1);
            }
            c.g[A0][0] = sx(OBJ);
        });
    }

    // --- BuddyMan_Disconnect. -------------------------------------------------------------------
    // Branches: none (always clears presence with (0,1,0,0,0,0), destroys the API and stores
    // zero at +0xe8/+0xd8/+0xd0/+0xdc/+0xe0).

    #[test]
    fn buddy_man_disconnect_boundary() {
        run_calls(a_buddy_man_disconnect, 0x0026_1408, 32, &|c, r, _seed| {
            fill(c, r, OBJ, 0x100 / 4);
            for off in [
                BM_MB_ROSTER_DONE,
                BM_M_STATE,
                BM_MI_ERROR,
                BM_MB_DISCONNECTED,
                BM_MB_LOGGED_IN,
            ] {
                put32(c, OBJ + off, r.next_u32() | 1);
            }
            c.g[A0][0] = sx(OBJ);
        });
    }

    // --- BuddyMan_IsConnected. ------------------------------------------------------------------
    // Branches: no buddy API -> 0; API present with state 1 -> 0; logged-in flag 0 vs any nonzero
    // (including signs/other bits) -> 0 / 1.

    wrapped!(new_is_connected, a_buddy_man_is_connected);

    #[test]
    fn buddy_man_is_connected_boundary() {
        run_leaf(new_is_connected, 0x0026_1460, 64, &|c, r, seed| {
            fill(c, r, OBJ, 0x40 / 4);
            let sel = seed % 4;
            match sel {
                0 => put32(c, OBJ + BM_MP_BUDDY_API, 0),
                1 => {
                    put32(c, OBJ + BM_MP_BUDDY_API, API);
                    put32(c, OBJ + BM_M_STATE, 1);
                }
                2 => {
                    put32(c, OBJ + BM_MP_BUDDY_API, API);
                    put32(c, OBJ + BM_M_STATE, r.next_u32() & !1);
                    put32(c, OBJ + BM_MB_LOGGED_IN, 0);
                }
                _ => {
                    put32(c, OBJ + BM_MP_BUDDY_API, API);
                    put32(c, OBJ + BM_M_STATE, r.next_u32() & !1);
                    let v = match seed / 4 % 4 {
                        0 => 1,
                        1 => 2,
                        2 => 0x8000_0000,
                        _ => r.next_u32() | 1,
                    };
                    put32(c, OBJ + BM_MB_LOGGED_IN, v);
                }
            }
            c.g[A0][0] = sx(OBJ);
        });
    }

    // --- BuddyMan_Update. -----------------------------------------------------------------------
    // Branches: no API -> return; API with disconnected flag 0 -> only Process; API with
    // disconnected flag nonzero (1, high bit, random) -> Process, Disconnect, clear flag.

    #[test]
    fn buddy_man_update_boundary() {
        run_calls(a_buddy_man_update, 0x0026_1490, 48, &|c, r, seed| {
            fill(c, r, OBJ, 0x100 / 4);
            let sel = seed % 4;
            if sel == 0 {
                put32(c, OBJ + BM_MP_BUDDY_API, 0);
            } else {
                put32(c, OBJ + BM_MP_BUDDY_API, API);
                if sel >= 2 {
                    put32(c, OBJ + BM_MB_DISCONNECTED, r.next_u32() | 1);
                } else {
                    put32(c, OBJ + BM_MB_DISCONNECTED, 0);
                }
            }
            c.g[A0][0] = sx(OBJ);
        });
    }

    // --- BuddyMan_CreateApi. --------------------------------------------------------------------
    // Branches: none (BuddyApi_Create(resource, 0x480e58), store the pointer at +0xc8, then
    // BuddyApi_SetCallback(api, 0x268f40, this)).

    #[test]
    fn buddy_man_create_api_boundary() {
        run_calls(a_buddy_man_create_api, 0x0026_14e8, 32, &|c, r, seed| {
            fill(c, r, OBJ, 0x100 / 4);
            put32(c, CFG + CFG_CREATE_PTR, API + 0x100 * ((seed % 4) as u32));
            c.g[A0][0] = sx(OBJ);
            c.g[A1][0] = sx(NAME + 0x10 * ((seed % 5) as u32));
        });
    }

    // --- BuddyMan_DestroyApi. -------------------------------------------------------------------
    // Branches: no API -> nothing (no writes); API with empty challenger vector -> Flush + Destroy
    // and clear +0xcc/+0xc8; vector length 1..3 walked from the end with null slots (skip the
    // virtual delete) and non-null slots (virtual deleting destructor with positive/zero/negative
    // vtable delta), every slot sending a decline.

    #[test]
    fn buddy_man_destroy_api_boundary() {
        run_calls(a_buddy_man_destroy_api, 0x0026_1530, 96, &|c, r, seed| {
            fill(c, r, OBJ, 0x100 / 4);
            fill(c, r, LIST, 0x100 / 4);
            fill(c, r, ELEM_BASE, 0x200 / 4);
            put32(c, GAME_GP.wrapping_sub(GP_LOBBY_MAN), LOBBY);
            let sel = seed % 12;
            if sel == 0 {
                put32(c, OBJ + BM_MP_BUDDY_API, 0);
                put32(c, OBJ + BM_MP_ROSTER, 0x1234_5678);
            } else {
                put32(c, OBJ + BM_MP_BUDDY_API, API);
                put32(c, OBJ + BM_MP_ROSTER, 0x1234_5678);
                let n = match (seed / 12) % 5 {
                    0 => 0u32,
                    1 => 1,
                    2 => 2,
                    3 => 3,
                    _ => 4,
                };
                for i in 0..n {
                    let elem = ELEM_BASE + 0x40 * i;
                    put32(c, elem + 0, 0x1000 + i);
                    put32(c, elem + CHALLENGER_VPTR, VT);
                    let null_slot = ((seed.wrapping_add(i * 3)) % 4) == 0;
                    put32(c, LIST + 4 * i, if null_slot { 0 } else { elem });
                }
                put32(c, OBJ + BM_M_CHALLENGERS_START, LIST);
                put32(c, OBJ + BM_M_CHALLENGERS_FINISH, LIST + 4 * n);
                let delta: i32 = match seed % 3 {
                    0 => -0x10,
                    1 => 0,
                    _ => 8,
                };
                c.bus.write16(VT + 8, delta as u16);
                put32(c, VT + 0xc, VTABLE_TARGET);
            }
            c.g[A0][0] = sx(OBJ);
        });
    }

    // --- BuddyMan_CountPermanentEntries. --------------------------------------------------------
    // Branches: count <= 0 (-1, 0) -> 0 without iteration calls; count 1..5 looping, with the
    // IsTempAt answers mixed (zero/nonzero patterns) counting the zero entries.

    wrapped!(new_count_permanent, a_buddy_man_count_permanent_entries);

    #[test]
    fn buddy_man_count_permanent_entries_boundary() {
        run_calls(new_count_permanent, 0x0026_2280, 64, &|c, r, seed| {
            fill(c, r, OBJ, 0x100 / 4);
            let counts = [-1i32, 0, 1, 2, 4, 5];
            put32(c, CFG + CFG_RCOUNT, counts[(seed % 6) as usize] as u32);
            let patterns = [0u32, 0xffff_ffff, 0x0000_000a, 0x0000_0005, 0xaaaa_aaaa];
            put32(
                c,
                CFG + CFG_ISTEMP_PATTERN,
                patterns[((seed / 6) % 5) as usize],
            );
            c.g[A0][0] = sx(OBJ);
        });
    }

    // --- BuddyMan_CountTempEntries. -------------------------------------------------------------
    // Branches: count <= 0 (-1, 0) -> 0; count 1..5 looping with mixed IsTempAt answers counting
    // the nonzero entries.

    wrapped!(new_count_temp, a_buddy_man_count_temp_entries);

    #[test]
    fn buddy_man_count_temp_entries_boundary() {
        run_calls(new_count_temp, 0x0026_22f0, 64, &|c, r, seed| {
            fill(c, r, OBJ, 0x100 / 4);
            let counts = [-1i32, 0, 1, 2, 4, 5];
            put32(c, CFG + CFG_RCOUNT, counts[(seed % 6) as usize] as u32);
            let patterns = [0u32, 0xffff_ffff, 0x0000_000a, 0x0000_0005, 0x5555_5555];
            put32(
                c,
                CFG + CFG_ISTEMP_PATTERN,
                patterns[((seed / 6) % 5) as usize],
            );
            c.g[A0][0] = sx(OBJ);
        });
    }

    // --- BuddyMan_IsBuddy. ----------------------------------------------------------------------
    // Branches: none in the wrapper; FindRosterEntry returns -1 / 0 / positive / 0x80000000-style
    // indices (sign-extended into a1) and IsBuddyAt answers 0 or nonzero; the name pointer is
    // forwarded in a1 (0, NAME, NAME+...).

    wrapped!(new_is_buddy, a_buddy_man_is_buddy);

    #[test]
    fn buddy_man_is_buddy_boundary() {
        run_calls(new_is_buddy, 0x0026_2360, 32, &|c, r, seed| {
            fill(c, r, OBJ, 0x100 / 4);
            let idxs = [0xffff_ffffu32, 0, 1, 0x7fff_ffff, 0x8000_0000];
            put32(c, CFG + CFG_FOUND_INDEX, idxs[(seed % 5) as usize]);
            put32(
                c,
                CFG + CFG_AT_ANSWER,
                if (seed / 5) % 2 == 0 {
                    0
                } else {
                    r.next_u32() | 1
                },
            );
            c.g[A0][0] = sx(OBJ);
            c.g[A1][0] = match seed % 3 {
                0 => 0,
                1 => sx(NAME),
                _ => sx(NAME + 0x10 * (seed % 4)),
            };
        });
    }

    // --- BuddyMan_IsBlocked. --------------------------------------------------------------------
    // Branches: as IsBuddy, forwarding the name and testing the found index with IsBlockedAt.

    wrapped!(new_is_blocked, a_buddy_man_is_blocked);

    #[test]
    fn buddy_man_is_blocked_boundary() {
        run_calls(new_is_blocked, 0x0026_23b0, 32, &|c, r, seed| {
            fill(c, r, OBJ, 0x100 / 4);
            let idxs = [0xffff_ffffu32, 0, 1, 0x7fff_ffff, 0x8000_0000];
            put32(c, CFG + CFG_FOUND_INDEX, idxs[(seed % 5) as usize]);
            put32(
                c,
                CFG + CFG_AT_ANSWER,
                if (seed / 5) % 2 == 0 {
                    0
                } else {
                    r.next_u32() | 1
                },
            );
            c.g[A0][0] = sx(OBJ);
            c.g[A1][0] = match seed % 3 {
                0 => 0,
                1 => sx(NAME),
                _ => sx(NAME + 0x10 * (seed % 4)),
            };
        });
    }

    // --- BuddyMan_IsTempAt. ---------------------------------------------------------------------
    // Branches: GetRosterEntry returns null -> 0 without reading +0xa8; nonzero entry with word
    // +0xa8 values covering bit 20 clear/set, bit 21 only (masked by &1), zero and random.

    wrapped!(new_is_temp_at, a_buddy_man_is_temp_at);

    #[test]
    fn buddy_man_is_temp_at_boundary() {
        run_calls(new_is_temp_at, 0x0026_2400, 64, &|c, r, seed| {
            fill(c, r, OBJ, 0x100 / 4);
            put32(c, CFG + CFG_ENTRY_MODE, 0);
            if seed % 4 == 0 {
                put32(c, CFG + CFG_ENTRY_PTR, 0);
            } else {
                put32(c, CFG + CFG_ENTRY_PTR, ROSTER_ENTRY);
                let word = match seed % 6 {
                    0 => 0u32,
                    1 => 0x0010_0000,
                    2 => 0x0020_0000,
                    3 => 0x000f_ffff,
                    4 => 0xffff_ffff,
                    _ => r.next_u32(),
                };
                put32(c, ROSTER_ENTRY + ROSTER_ENTRY_WORD, word);
            }
            c.g[A0][0] = sx(OBJ);
            c.g[A1][0] = sx(seed % 7);
        });
    }

    // --- BuddyMan_IsTemp. -----------------------------------------------------------------------
    // Branches: none in the wrapper; FindRosterEntry returns -1/0/1/2/0x80000000 and IsTempAt
    // answers the pattern bit for that index.

    wrapped!(new_is_temp, a_buddy_man_is_temp);

    #[test]
    fn buddy_man_is_temp_boundary() {
        run_calls(new_is_temp, 0x0026_2438, 32, &|c, r, seed| {
            fill(c, r, OBJ, 0x100 / 4);
            let idxs = [0xffff_ffffu32, 0, 1, 2, 0x8000_0000];
            put32(c, CFG + CFG_FOUND_INDEX, idxs[(seed % 5) as usize]);
            put32(
                c,
                CFG + CFG_ISTEMP_PATTERN,
                [0u32, 1, 0xffff_ffff, 0xaaaa_aaaa][((seed / 5) % 4) as usize],
            );
            c.g[A0][0] = sx(OBJ);
            c.g[A1][0] = sx(NAME + 8 * (seed % 4));
        });
    }

    // --- BuddyMan_FindRosterEntry. --------------------------------------------------------------
    // Branches: count -1 / 0 -> -1 without loop; count 1..4 with null entries skipped and strcmp
    // invoked on non-null entries; match at index 0, middle, last -> index; no match or match
    // only on a null entry -> -1. The name pointer is compared by the strcmp fake.

    wrapped!(new_find_roster_entry, a_buddy_man_find_roster_entry);

    #[test]
    fn buddy_man_find_roster_entry_boundary() {
        run_calls(new_find_roster_entry, 0x0026_2468, 96, &|c, r, seed| {
            fill(c, r, OBJ, 0x100 / 4);
            fill(c, r, ENTRIES, 0x100 / 4);
            let count = match seed % 6 {
                0 => -1i32,
                1 => 0,
                2 => 1,
                3 => 2,
                4 => 3,
                _ => 4,
            };
            put32(c, CFG + CFG_RCOUNT, count as u32);
            let table_count = if count > 0 { count as u32 } else { 4 };
            put32(c, CFG + CFG_ENTRY_MODE, 1);
            put32(c, CFG + CFG_ENTRY_COUNT, table_count);
            put32(c, CFG + CFG_ENTRY_BASE, ENTRIES);
            let all_mask = if table_count >= 32 {
                u32::MAX
            } else {
                (1u32 << table_count) - 1
            };
            let mask = match (seed / 6) % 4 {
                0 => 0u32,
                1 => 1,
                2 => 0b10,
                _ => 0b101,
            } & all_mask;
            put32(c, CFG + CFG_ENTRY_NULL_MASK, mask);
            let choice = (seed / 24) % 6;
            let match_ptr = if choice < table_count as u32 && (mask >> choice) & 1 == 0 {
                ENTRIES + 0x20 * choice
            } else {
                NAME
            };
            c.bus.write64(CFG + CFG_STRCMP_MATCH, match_ptr as u64);
            c.g[A0][0] = sx(OBJ);
            c.g[A1][0] = sx(NAME);
        });
    }

    // --- BuddyMan_GetRosterCount. ---------------------------------------------------------------
    // Branches: no roster (+0xcc = 0) -> 0 without call; roster set -> Lobby_ListGetCount result
    // (0, positive, negative sign-extended, random).

    wrapped!(new_get_roster_count, a_buddy_man_get_roster_count);

    #[test]
    fn buddy_man_get_roster_count_boundary() {
        run_calls(new_get_roster_count, 0x0026_2598, 32, &|c, r, seed| {
            fill(c, r, OBJ, 0x100 / 4);
            if seed % 2 == 0 {
                put32(c, OBJ + BM_MP_ROSTER, 0);
            } else {
                put32(c, OBJ + BM_MP_ROSTER, LIST);
                let v = match seed % 8 {
                    1 => 0u32,
                    2 => 1,
                    3 => 0xffff_ffff,
                    4 => 0x8000_0000,
                    5 => 0x7fff_ffff,
                    _ => r.next_u32(),
                };
                put32(c, CFG + CFG_RCOUNT, v);
            }
            c.g[A0][0] = sx(OBJ);
        });
    }

    // --- BuddyMan_GetRosterEntry. ---------------------------------------------------------------
    // Branches: negative index (-1, INT_MIN) -> 0 without calls; count < index -> 0 after the
    // count call; index == count (old uses count < index, so equal still calls GetAt); index <
    // count -> Lobby_ListGetAt(roster, index) with the full index lane forwarded; noncanonical
    // high words in a1 are compared whole (64-bit) and forwarded whole.

    wrapped!(new_get_roster_entry, a_buddy_man_get_roster_entry);

    #[test]
    fn buddy_man_get_roster_entry_boundary() {
        run_calls(new_get_roster_entry, 0x0026_25c8, 96, &|c, r, seed| {
            fill(c, r, OBJ, 0x100 / 4);
            put32(c, OBJ + BM_MP_ROSTER, LIST);
            let count = match (seed / 8) % 5 {
                0 => -1i32,
                1 => 0,
                2 => 1,
                3 => 3,
                _ => 5,
            };
            put32(c, CFG + CFG_RCOUNT, count as u32);
            let ptrs = [0u32, LIST + 0x20, 0xffff_8000, 0x8000_0000];
            put32(c, CFG + CFG_LIST_GET_AT_PTR, ptrs[(seed / 2) as usize % 4]);
            let index_full: u64 = match seed % 8 {
                0 => 0xffff_ffff_ffff_ffff,
                1 => 0x8000_0000_0000_0000,
                2 => 0,
                3 => 1,
                4 => 3,
                5 => 5,
                6 => 0x0000_0001_0000_0002,
                _ => 0xffff_ffff_0000_0000,
            };
            c.g[A0][0] = sx(OBJ);
            c.g[A1][0] = index_full;
        });
    }

    // --- BuddyMan_MapPresenceState. -------------------------------------------------------------
    // Branches: no buddy API -> -1; API present with state 0/1/2/3/4/-1/INT_MIN/noncanonical high
    // words -> 0/1/2/3/-1 respectively; whole 64-bit a1 comparisons.

    wrapped!(new_map_presence, a_buddy_man_map_presence_state_2);

    #[test]
    fn buddy_man_map_presence_state_boundary() {
        run_leaf(new_map_presence, 0x0026_28c0, 64, &|c, _r, seed| {
            let mut rr = Rng(seed as u64 + 7);
            fill(c, &mut rr, OBJ, 0x40 / 4);
            if seed % 5 == 0 {
                put32(c, OBJ + BM_MP_BUDDY_API, 0);
            } else {
                put32(c, OBJ + BM_MP_BUDDY_API, API);
            }
            let states = [
                0u64,
                1,
                2,
                3,
                4,
                0xffff_ffff_ffff_ffff,
                0x8000_0000_0000_0000,
                0x0000_0001_0000_0001,
                0x0000_0001_0000_0002,
            ];
            c.g[A0][0] = sx(OBJ);
            c.g[A1][0] = states[(seed % 9) as usize];
        });
    }

    // --- BuddyMan_GetMessageCount. --------------------------------------------------------------
    // Branches: none; random begin/end words covering positive, zero and negative signed
    // differences (arithmetic shift by 2).

    wrapped!(new_get_message_count, a_buddy_man_get_message_count);

    #[test]
    fn buddy_man_get_message_count_boundary() {
        run_leaf(new_get_message_count, 0x0026_2938, 64, &|c, r, seed| {
            fill(c, r, OBJ, 0x40 / 4);
            let begin = match seed % 4 {
                0 => LIST,
                1 => LIST + 0x40,
                2 => r.next_u32(),
                _ => 0xffff_ff00,
            };
            let end = match (seed / 4) % 4 {
                0 => begin,
                1 => begin.wrapping_add(0x40),
                2 => begin.wrapping_sub(0x40),
                _ => r.next_u32(),
            };
            put32(c, OBJ + BM_MESSAGES_START, begin);
            put32(c, OBJ + BM_MESSAGES_FINISH, end);
            c.g[A0][0] = sx(OBJ);
        });
    }

    // --- BuddyMan_CountMessagesFrom. ------------------------------------------------------------
    // Branches: none in the wrapper; FindRosterEntry returns -1/0/1/0x80000000 and
    // CountMessagesFromAt answers 0/positive/negative/random, forwarded in a1 and returned.

    wrapped!(new_count_messages_from, a_buddy_man_count_messages_from);

    #[test]
    fn buddy_man_count_messages_from_boundary() {
        run_calls(new_count_messages_from, 0x0026_2a08, 32, &|c, r, seed| {
            fill(c, r, OBJ, 0x100 / 4);
            let idxs = [0xffff_ffffu32, 0, 1, 2, 0x8000_0000];
            put32(c, CFG + CFG_FOUND_INDEX, idxs[(seed % 5) as usize]);
            let ans = [0u32, 1, 0xffff_ffff, 0x8000_0000, r.next_u32()];
            put32(c, CFG + CFG_COUNT_ANSWER, ans[((seed / 5) % 5) as usize]);
            c.g[A0][0] = sx(OBJ);
            c.g[A1][0] = sx(NAME + 8 * (seed % 4));
        });
    }

    // --- BuddyMan_HasMessageFrom. ---------------------------------------------------------------
    // Branches: empty vector -> 0 without call; nonempty vector with first / middle / last
    // message sender equal to the searched name -> 1; no sender equal -> 0; null/other message
    // slots are valid pointers. The sender and name are compared by the strcmp fake.

    wrapped!(new_has_message_from, a_buddy_man_has_message_from);

    #[test]
    fn buddy_man_has_message_from_boundary() {
        run_calls(new_has_message_from, 0x0026_2a38, 64, &|c, r, seed| {
            fill(c, r, OBJ, 0x100 / 4);
            fill(c, r, MESSAGE_OBJ, 0x100 / 4);
            fill(c, r, MESSAGES_ARR, 0x40 / 4);
            let n = match (seed / 8) % 5 {
                0 => 0u32,
                1 => 1,
                2 => 2,
                3 => 3,
                _ => 4,
            };
            let mut senders = [0u32; 4];
            for i in 0..n {
                let msg = MESSAGE_OBJ + 0x10 * i;
                let sender = STR + 0x10 * i;
                senders[i as usize] = sender;
                put32(c, msg + MESSAGE_SENDER, sender);
                put32(c, MESSAGES_ARR + 4 * i, msg);
            }
            put32(c, OBJ + BM_MESSAGES_START, MESSAGES_ARR);
            put32(c, OBJ + BM_MESSAGES_FINISH, MESSAGES_ARR + 4 * n);
            let match_ptr = match (seed / 2) % 6 {
                0 => STR + 0x40, // no match
                1 => senders[(n.saturating_sub(1)) as usize],
                2 => senders[0],
                3 => senders[(n / 2) as usize],
                4 => 0,
                _ => STR + 0x80,
            };
            c.bus.write64(CFG + CFG_STRCMP_MATCH, match_ptr as u64);
            c.g[A0][0] = sx(OBJ);
            c.g[A1][0] = sx(NAME);
        });
    }

    // --- BuddyMan_FindChallengerIndex. ----------------------------------------------------------
    // Branches: empty vector -> -1 without calls; nonempty vector with null slots skipped and
    // strcasecmp on non-null slots; match at first/middle/last -> index; no match -> -1; null
    // slot before the match exercises the skip; the strcasecmp name argument is forwarded.

    wrapped!(new_find_challenger_index, a_buddy_man_find_challenger_index);

    #[test]
    fn buddy_man_find_challenger_index_boundary() {
        run_calls(new_find_challenger_index, 0x0026_2e20, 96, &|c, r, seed| {
            fill(c, r, OBJ, 0x100 / 4);
            fill(c, r, CHALLENGERS_ARR, 0x40 / 4);
            fill(c, r, CHALLENGER_OBJ, 0x200 / 4);
            let n = match (seed / 8) % 5 {
                0 => 0u32,
                1 => 1,
                2 => 2,
                3 => 3,
                _ => 4,
            };
            let mut names = [0u32; 4];
            for i in 0..n {
                let slot = CHALLENGERS_ARR + 4 * i;
                let null_slot = ((seed.wrapping_add(i * 5)) % 4) == 0 && n > 1;
                if null_slot {
                    put32(c, slot, 0);
                    names[i as usize] = 0;
                } else {
                    let chall = CHALLENGER_OBJ + 0x40 * i;
                    let entry_name = STR + 0x10 * i;
                    names[i as usize] = entry_name;
                    put32(c, chall + CHALLENGER_NAME, entry_name);
                    put32(c, slot, chall);
                }
            }
            put32(c, OBJ + BM_M_CHALLENGERS_START, CHALLENGERS_ARR);
            put32(c, OBJ + BM_M_CHALLENGERS_FINISH, CHALLENGERS_ARR + 4 * n);
            let choice = (seed / 2) % 6;
            let match_name = if choice == 0 || n == 0 {
                STR + 0x80
            } else if choice == 1 {
                names[0]
            } else if choice == 2 {
                names[(n / 2) as usize]
            } else if choice == 3 {
                names[(n - 1) as usize]
            } else {
                STR + 0x20 * (choice as u32)
            };
            c.bus.write64(CFG + CFG_STRCASECMP_MATCH, match_name as u64);
            c.g[A0][0] = sx(OBJ);
            c.g[A1][0] = sx(NAME);
        });
    }

    // --- BuddyMan_HasChallenger. ----------------------------------------------------------------
    // Branches: empty vector -> 0 without calls; one to four slots with strcmp matching the
    // first/middle/last entry -> 1 (temp released first), no match -> 0; a short vector whose end
    // spans three bytes (zero count by the shift); an empty name (shared empty
    // string, nothing allocated) and a nonempty name (new buffer, copy, free). The temporary's
    // construct/destruct entries are folded into the typed side's `bx` cores: dropped from the old
    // call list (their callees, strlen/new/memcpy/free, run on both sides).

    fn has_challenger_map(_c: &mut Cpu, r: &[u64; 7]) -> Map {
        match r[0] as u32 {
            0x0031_82d8 | 0x0031_8260 | 0x0031_8040 => Map::Drop(0),
            _ => Map::Keep,
        }
    }

    wrapped!(new_has_challenger, a_buddy_man_has_challenger);

    #[test]
    fn buddy_man_has_challenger_boundary() {
        fakes::boundary_mapped(
            new_has_challenger,
            128,
            &|c, seed| {
                let mut r = start(c, seed, 0x0026_3128);
                fill(c, &mut r, OBJ, 0x100 / 4);
                fill(c, &mut r, CHALLENGERS_ARR, 0x40 / 4);
                fill(c, &mut r, CHALLENGER_OBJ, 0x200 / 4);
                put32(c, GAME_GP.wrapping_add(0xda0), 0x0048_dcd4);
                put32(c, CFG + CFG_ALLOC_PTR, STR + 0x400);
                let n = (seed / 4) % 5;
                let mut names = [0u32; 4];
                for i in 0..n.min(4) {
                    let chall = CHALLENGER_OBJ + 0x40 * i;
                    let entry_name = STR + 0x10 * i;
                    names[i as usize] = entry_name;
                    put32(c, chall + CHALLENGER_NAME, entry_name);
                    put32(c, CHALLENGERS_ARR + 4 * i, chall);
                }
                put32(c, OBJ + BM_M_CHALLENGERS_START, CHALLENGERS_ARR);
                if seed % 16 == 15 {
                    // a span of three bytes: the shifted count is zero.
                    put32(c, OBJ + BM_M_CHALLENGERS_FINISH, CHALLENGERS_ARR + 3);
                } else {
                    put32(
                        c,
                        OBJ + BM_M_CHALLENGERS_FINISH,
                        CHALLENGERS_ARR + 4 * n.min(4),
                    );
                }
                let name_text: &[u8] = if seed % 2 == 0 { b"\0" } else { b"abcdef\0" };
                for (i, b) in name_text.iter().enumerate() {
                    c.bus.write8(NAME + i as u32, *b);
                }
                let choice = (seed / 2) % 5;
                let m = match choice {
                    0 => 0,
                    1 if n > 0 => names[0],
                    2 if n > 0 => names[(n.min(4) / 2) as usize],
                    3 if n > 0 => names[(n.min(4) - 1) as usize],
                    _ => STR + 0x80,
                };
                c.bus.write64(CFG + CFG_STRCMP_MATCH, m as u64);
                c.g[A0][0] = sx(OBJ);
                c.g[A1][0] = sx(NAME);
                arm(c);
            },
            has_challenger_map,
            &[],
        );
    }

    // --- BuddyMan_GetChallenger. ----------------------------------------------------------------
    // Branches: vector count 0, positive, negative (end before begin); index below / equal /
    // above the sign-extended count; noncanonical high index words compared whole (64-bit);
    // slot words with sign bit set are sign-extended on return.

    wrapped!(new_get_challenger, a_buddy_man_get_challenger);

    #[test]
    fn buddy_man_get_challenger_boundary() {
        run_leaf(new_get_challenger, 0x0026_3308, 96, &|c, r, seed| {
            fill(c, r, OBJ, 0x100 / 4);
            fill(c, r, LIST, 0x40 / 4);
            let count = match (seed / 8) % 5 {
                0 => 0i32,
                1 => 1,
                2 => 3,
                3 => 5,
                _ => -1,
            };
            put32(c, OBJ + BM_M_CHALLENGERS_START, LIST);
            put32(
                c,
                OBJ + BM_M_CHALLENGERS_FINISH,
                LIST.wrapping_add((count as u32).wrapping_mul(4)),
            );
            for i in 0..8u32 {
                let w = match i % 4 {
                    0 => 0,
                    1 => 0x8000_0000 | i,
                    2 => 0x7fff_ffff,
                    _ => r.next_u32(),
                };
                put32(c, LIST + 4 * i, w);
            }
            let index_full: u64 = match seed % 8 {
                0 => 0,
                1 => 1,
                2 => 2,
                3 => 0xffff_ffff_ffff_ffff,
                4 => 0x8000_0000_0000_0000,
                5 => 0x0000_0001_0000_0000,
                6 => 0x0000_0000_ffff_ffff,
                _ => ((seed / 8) % 6) as u64,
            };
            c.g[A0][0] = sx(OBJ);
            c.g[A1][0] = index_full;
        });
    }

    // --- BuddyMan_IsOnlineAt. -------------------------------------------------------------------
    // Branches: negative index -> 0 without calls; count < index -> 0 after the count call;
    // index <= count calls GetRosterEntry with the whole 64-bit index forwarded; null entry ->
    // 0; non-null entry with byte +0xa7 bit0 set/clear and word +0xa8 bit20 set/clear -> 0/1.

    wrapped!(new_is_online_at, a_buddy_man_is_online_at);

    #[test]
    fn buddy_man_is_online_at_boundary() {
        run_calls(new_is_online_at, 0x0026_3338, 96, &|c, r, seed| {
            fill(c, r, OBJ, 0x100 / 4);
            let count = match (seed / 8) % 5 {
                0 => -1i32,
                1 => 0,
                2 => 2,
                3 => 4,
                _ => 7,
            };
            put32(c, CFG + CFG_RCOUNT, count as u32);
            put32(c, CFG + CFG_ENTRY_MODE, 0);
            if (seed / 2) % 3 == 0 {
                put32(c, CFG + CFG_ENTRY_PTR, 0);
            } else {
                put32(c, CFG + CFG_ENTRY_PTR, ROSTER_ENTRY);
                let byte = match (seed / 4) % 4 {
                    0 => 0u8,
                    1 => 1,
                    2 => 0xfe,
                    _ => r.next_u32() as u8,
                };
                let word = match (seed / 16) % 4 {
                    0 => 0u32,
                    1 => 0x0010_0000,
                    2 => 0x8000_0000,
                    _ => r.next_u32(),
                };
                c.bus.write8(ROSTER_ENTRY + ROSTER_ENTRY_BYTE, byte);
                put32(c, ROSTER_ENTRY + ROSTER_ENTRY_WORD, word);
            }
            let index_full: u64 = match seed % 8 {
                0 => 0xffff_ffff_ffff_ffff,
                1 => 0x8000_0000_0000_0000,
                2 => 0,
                3 => 1,
                4 => 2,
                5 => 4,
                6 => 0x0000_0001_0000_0002,
                _ => 7,
            };
            c.g[A0][0] = sx(OBJ);
            c.g[A1][0] = index_full;
        });
    }

    // --- BuddyMan_IsOnline. ---------------------------------------------------------------------
    // Branches: none in the wrapper; FindRosterEntry returns -1/0/1/0x80000000 and IsOnlineAt
    // answers 0 or nonzero; the name and the found index are forwarded.

    wrapped!(new_is_online, a_buddy_man_is_online);

    #[test]
    fn buddy_man_is_online_boundary() {
        run_calls(new_is_online, 0x0026_33c8, 32, &|c, r, seed| {
            fill(c, r, OBJ, 0x100 / 4);
            let idxs = [0xffff_ffffu32, 0, 1, 2, 0x8000_0000];
            put32(c, CFG + CFG_FOUND_INDEX, idxs[(seed % 5) as usize]);
            put32(
                c,
                CFG + CFG_AT_ANSWER,
                if (seed / 5) % 2 == 0 {
                    0
                } else {
                    r.next_u32() | 1
                },
            );
            c.g[A0][0] = sx(OBJ);
            c.g[A1][0] = sx(NAME + 8 * (seed % 4));
        });
    }

    // --- BuddyMan_IsSameProduct. ----------------------------------------------------------------
    // Branches: none in the wrapper; FindRosterEntry returns -1/0/1/0x80000000 and
    // IsSameProductAt answers 0 or nonzero; name and index are forwarded.

    wrapped!(new_is_same_product, a_buddy_man_is_same_product);

    #[test]
    fn buddy_man_is_same_product_boundary() {
        run_calls(new_is_same_product, 0x0026_3490, 32, &|c, r, seed| {
            fill(c, r, OBJ, 0x100 / 4);
            let idxs = [0xffff_ffffu32, 0, 1, 2, 0x8000_0000];
            put32(c, CFG + CFG_FOUND_INDEX, idxs[(seed % 5) as usize]);
            put32(
                c,
                CFG + CFG_AT_ANSWER,
                if (seed / 5) % 2 == 0 {
                    0
                } else {
                    r.next_u32() | 1
                },
            );
            c.g[A0][0] = sx(OBJ);
            c.g[A1][0] = sx(NAME + 8 * (seed % 4));
        });
    }

    // --- BuddyMan_RosterCompare. ----------------------------------------------------------------
    // Branches: a2 == 0 with a3 zero/nonzero -> 0/1 (no call); a2 != 0 with a3 == 0 -> -1 (no
    // call); both nonzero -> strcasecmp(a2, a3) with the whole 64-bit lanes forwarded and its
    // result 0 or 7 returned; noncanonical high words are compared whole and forwarded whole.

    wrapped!(new_roster_compare, a_buddy_man_roster_compare);

    #[test]
    fn buddy_man_roster_compare_boundary() {
        run_calls(new_roster_compare, 0x0026_34c0, 64, &|c, _r, seed| {
            let values = [0u64, 1, 0x0000_0001_0000_0000, 0xffff_ffff_ffff_ffff];
            let a = match seed % 4 {
                0 => 0,
                1 => 0,
                2 => values[(seed / 4) as usize % 4],
                _ => 0x0000_0001_0000_0010,
            };
            let b = match (seed / 4) % 4 {
                0 => 0,
                1 => 1,
                2 => 0xffff_ffff_ffff_ffff,
                _ => 0x1234_5678_9abc_def0,
            };
            let match_a = if (seed / 16) % 2 == 0 { a } else { a ^ 1 };
            c.bus.write64(CFG + CFG_STRCASECMP_MATCH, match_a);
            c.g[A2][0] = a;
            c.g[A3][0] = b;
        });
    }

    // --- BuddyMan_DeleteMessageAt. --------------------------------------------------------------
    // Branches: slot is last (next == end -> no memmove) vs not last (memmove(slot, next,
    // ((end-next)>>2)<<2)); removed message null (skip destructor) vs non-null (virtual deleting
    // destructor through vptr at +0xc with positive/zero/negative delta); end always decremented.

    #[test]
    fn buddy_man_delete_message_at_boundary() {
        run_calls(
            a_buddy_man_delete_message_at,
            0x0026_35a8,
            64,
            &|c, r, seed| {
                fill(c, r, OBJ, 0x100 / 4);
                fill(c, r, LIST, 0x40 / 4);
                fill(c, r, ELEM_BASE, 0x100 / 4);
                let n = 1 + (seed % 4);
                let index = match (seed / 4) % 4 {
                    0 => 0,
                    1 => n - 1,
                    2 => n / 2,
                    _ => seed % n,
                };
                for i in 0..n {
                    let is_null = ((seed / 16) % 3 == 0) && i == n - 1;
                    let item = if is_null {
                        0
                    } else {
                        let elem = ELEM_BASE + 0x40 * i;
                        put32(c, elem + MESSAGE_VPTR, VT);
                        elem
                    };
                    put32(c, LIST + 4 * i, item);
                }
                put32(c, OBJ + BM_MESSAGES_START, LIST);
                put32(c, OBJ + BM_MESSAGES_FINISH, LIST + 4 * n);
                put32(c, OBJ + BM_MESSAGES_VECTOR, r.next_u32());
                let delta: i32 = match seed % 3 {
                    0 => -8,
                    1 => 0,
                    _ => 16,
                };
                c.bus.write16(VT + 8, delta as u16);
                put32(c, VT + 0xc, VTABLE_TARGET);
                c.g[A0][0] = sx(OBJ);
                c.g[A1][0] = sx(index);
            },
        );
    }

    // --- BuddyMan_GetMessage. -------------------------------------------------------------------
    // Branches: message vector count 0, positive, negative; index below / equal / above the
    // sign-extended count; noncanonical high index words compared whole; slot words with sign
    // bit set sign-extended on return.

    wrapped!(new_get_message, a_buddy_man_get_message);

    #[test]
    fn buddy_man_get_message_boundary() {
        run_leaf(new_get_message, 0x0026_3630, 96, &|c, r, seed| {
            fill(c, r, OBJ, 0x100 / 4);
            fill(c, r, LIST, 0x40 / 4);
            let count = match (seed / 8) % 5 {
                0 => 0i32,
                1 => 1,
                2 => 3,
                3 => 5,
                _ => -1,
            };
            put32(c, OBJ + BM_MESSAGES_START, LIST);
            put32(
                c,
                OBJ + BM_MESSAGES_FINISH,
                LIST.wrapping_add((count as u32).wrapping_mul(4)),
            );
            for i in 0..8u32 {
                let w = match i % 4 {
                    0 => 0,
                    1 => 0x8000_0000 | i,
                    2 => 0x7fff_ffff,
                    _ => r.next_u32(),
                };
                put32(c, LIST + 4 * i, w);
            }
            let index_full: u64 = match seed % 8 {
                0 => 0,
                1 => 1,
                2 => 2,
                3 => 0xffff_ffff_ffff_ffff,
                4 => 0x8000_0000_0000_0000,
                5 => 0x0000_0001_0000_0000,
                6 => 0x0000_0000_ffff_ffff,
                _ => ((seed / 8) % 6) as u64,
            };
            c.g[A0][0] = sx(OBJ);
            c.g[A1][0] = index_full;
        });
    }

    // --- Net_StartConnect. ----------------------------------------------------------------------
    // Branches: comm field +0x2c after cCommSystem_Connect nonzero (copies gp-0x1e4 float word) vs
    // zero (copies gp-0x1e0 float word); the global comm pointer re-read after the call (fake
    // optionally repoints it); stores 1 at +0, the float word at +4, returns 1.

    wrapped!(new_net_start_connect, a_net_start_connect);

    #[test]
    fn net_start_connect_boundary() {
        run_calls(new_net_start_connect, 0x0026_36a8, 64, &|c, r, seed| {
            fill(c, r, OBJ, 0x40 / 4);
            fill(c, r, COMM, 0x40 / 4);
            fill(c, r, COMM2, 0x40 / 4);
            let float_a = 0x3f80_0000u32 ^ (r.next_u32() & 0x007f_ffff);
            let mut float_b = 0x4000_0000u32 ^ r.next_u32();
            if float_b == float_a {
                float_b ^= 1;
            }
            put32(c, GAME_GP.wrapping_sub(GP_START_FLOAT_BUSY), float_a);
            put32(c, GAME_GP.wrapping_sub(GP_START_FLOAT_IDLE), float_b);
            put32(c, GAME_GP.wrapping_sub(GP_COMM_SYSTEM), COMM);
            put32(c, COMM + COMM_FIELD_2C, r.next_u32());
            put32(
                c,
                COMM2 + COMM_FIELD_2C,
                if seed % 4 == 0 { 0 } else { 0x55aa_0001 },
            );
            put32(
                c,
                CFG + CFG_COMM_AFTER,
                if seed % 2 == 0 { 0 } else { r.next_u32() | 1 },
            );
            if seed % 4 == 1 {
                put32(c, CFG + CFG_COMM_NEW_PTR, COMM2);
            } else {
                put32(c, CFG + CFG_COMM_NEW_PTR, 0);
            }
            c.g[A0][0] = sx(OBJ);
            c.g[A1][0] = ((r.next_u32() as u64) << 32) | (r.next_u32() | 1) as u64;
        });
    }

    // --- cSetupMan_Create. ----------------------------------------------------------------------
    // Branches: none; EA_MemAllocNamed(0x12c, 0x480f08, 0x20000000, 0) -> mem, ctor(mem, a0, a1,
    // a2) -> this, store this at gp+0x2dc and return it.

    wrapped!(new_setup_create, a_c_setup_man_create);

    #[test]
    fn c_setup_man_create_boundary() {
        run_calls(new_setup_create, 0x0026_4030, 32, &|c, r, seed| {
            put32(c, GAME_GP + GP_SETUP_MAN, 0xdead_beef);
            put32(
                c,
                CFG + CFG_ALLOC_PTR,
                SETUP_OBJ + 0x40 * ((seed % 4) as u32),
            );
            let vals = [r.next_u32(), r.next_u32() | 1, 0, 0x8000_0000];
            c.g[A0][0] = sx(vals[(seed % 4) as usize]);
            c.g[A1][0] = sx(vals[((seed / 4) % 4) as usize]);
            c.g[A2][0] = sx(vals[((seed / 8) % 4) as usize]);
        });
    }

    // --- cSetupMan_Destroy. ---------------------------------------------------------------------
    // Branches: singleton pointer zero -> no call, no store; singleton pointer set -> dtor(ptr, 3)
    // and store zero at gp+0x2dc.

    #[test]
    fn c_setup_man_destroy_boundary() {
        run_calls(a_c_setup_man_destroy, 0x0026_4098, 32, &|c, _r, seed| {
            if seed % 2 == 0 {
                put32(c, GAME_GP + GP_SETUP_MAN, 0);
            } else {
                put32(c, GAME_GP + GP_SETUP_MAN, SETUP_OBJ + 0x10 * (seed % 4));
            }
        });
    }

    // --- cSetupMan_ctor. ------------------------------------------------------------------------
    // Branches: none; stores the fields in the twin's order, calls EA_MemSet twice with
    // (this+0x10, 0, 0x80) and (this+0x98, 0, 0x80), returns this.

    wrapped!(new_setup_ctor, a_c_setup_man_ctor);

    #[test]
    fn c_setup_man_ctor_boundary() {
        run_calls(new_setup_ctor, 0x0026_40c0, 32, &|c, r, seed| {
            fill(c, r, SETUP_OBJ, 0x200 / 4);
            c.g[A0][0] = sx(SETUP_OBJ);
            c.g[A1][0] = sx(match seed % 4 {
                0 => 0,
                1 => 1,
                2 => 0xffff_ffff,
                _ => r.next_u32(),
            });
            c.g[A2][0] = sx(r.next_u32());
            c.g[A3][0] = sx(match seed % 4 {
                0 => 0,
                1 => 0x8000_0000,
                _ => r.next_u32() | 1,
            });
        });
    }

    // --- cSetupMan_AllocPacket. -----------------------------------------------------------------
    // Branches: none; EA_MemAllocNamed(0xf0, 0x4805a8, 0x20000000, 0) result returned whole.

    wrapped!(new_setup_alloc_packet, a_c_setup_man_alloc_packet);

    #[test]
    fn c_setup_man_alloc_packet_boundary() {
        run_calls(new_setup_alloc_packet, 0x0026_4960, 32, &|c, r, seed| {
            let vals = [SETUP_OBJ, 0, 0xffff_8000, r.next_u32()];
            put32(c, CFG + CFG_ALLOC_PTR, vals[(seed % 4) as usize]);
        });
    }

    // --- cSetupMan_FreePacket. ------------------------------------------------------------------
    // Branches: none; the packet is in a1 (a0 is ignored) and passed to builtin_delete as a0
    // (and a1, matching the old call's stale lane).

    #[test]
    fn c_setup_man_free_packet_boundary() {
        run_calls(a_c_setup_man_free_packet, 0x0026_4990, 32, &|c, r, seed| {
            let packet = match seed % 4 {
                0 => 0u32,
                1 => ELEM_BASE,
                2 => 0xffff_8000,
                _ => r.next_u32(),
            };
            let hi = r.next_u32() as u64;
            let lo = r.next_u32() as u64;
            c.g[A0][0] = (hi << 32) | lo;
            c.g[A1][0] = sx(packet);
        });
    }
}

#[cfg(test)]
mod product_tests {
    use super::*;
    use crate::buddy_fakes::*;
    use crate::difftest::Rng;

    fn same_product(c: &mut Cpu, r: &mut Rng, s: &mut Script, seed: u32) {
        const OURS: &[u8] = b"PS2/ssx3";
        // The field, this game's product, and whether they are the same.
        let presences: [(&[u8], &[u8]); 8] = [
            (b"S=PS2/ssx3\nLOCID=2", OURS),
            (b"LOCID=2\nS=PS2%2fssx3", OURS),
            (b"S=PS2/ssx", OURS),
            (b"S=PS2/ssx3x", OURS),
            (b"LOCID=2", OURS),
            (b"", b""),
            // Both are cut at 15 characters.
            (b"S=abcdefghijklmnopq", b"abcdefghijklmno"),
            (b"S=abcdefghijklmnopq", b"abcdefghijklmnop"),
        ];
        let (theirs, ours) = presences[seed as usize % 8];
        // The game data the lookup reads: the tag tables, the field name "S" (0x4a31f8), the
        // empty default text (0x4a2f40) and the hex digit tables of the escapes.
        crate::tags::tests::write_tag_tables(c);
        crate::difftest::put_c_str(c, 0x004a_31f8, "S");
        crate::difftest::put_c_str(c, 0x004a_2f40, "");
        for i in 0..256u32 {
            let digit = (i as u8 as char).to_digit(16).unwrap_or(0) as u8;
            c.bus.write8(0x0049_61c0 + i, digit << 4);
            c.bus.write8(0x0049_62c0 + i, digit);
        }
        put_text(c, OTHER + ENTRY_PRODUCT_TEXT, theirs);
        // A null entry has no product.
        put_text(c, ENTRY_PRODUCT_TEXT, theirs);
        let ours = text(c, 0, ours);
        c.bus.write32(OBJECT + BM_M_RESOURCE, ours);
        let index = match seed / 8 {
            0 => 3,
            1 => -1i64 as u64,
            2 => 5,
            4 => 0,
            _ => 4,
        };
        s.always(BUDDY_MAN_GET_ROSTER_COUNT, 4);
        let entry = if seed >= 40 { 0 } else { sx(OTHER) };
        s.always(BUDDY_MAN_GET_ROSTER_ENTRY, entry);
        let words = [pointer(r, OBJECT), index];
        args(c, &words);
    }

    #[test]
    fn buddy_man_is_same_product_at_boundary() {
        const COUNT: u32 = BUDDY_MAN_GET_ROSTER_COUNT;
        const ENTRY: u32 = BUDDY_MAN_GET_ROSTER_ENTRY;
        check(Row {
            entry: 0x0026_33f8,
            table: TYPED,
            seeds: 48,
            fixture: same_product,
            exits: &[
                (&[], Some(0)),
                (&[COUNT], Some(0)),
                (&[COUNT, ENTRY], Some(0)),
                (&[COUNT, ENTRY], Some(1)),
            ],
        });
    }
}
