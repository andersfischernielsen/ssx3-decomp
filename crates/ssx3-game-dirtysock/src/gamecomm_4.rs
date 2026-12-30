//! `gamecomm_4` (dirtysock, the in-race online game link, part 4), native
//! (`docs/plans/single-loop.md`, cluster n21, list `list-n21-dirtysock-gamecomm-4`): the race
//! start/end hooks, the quit-race sequence and the quit/resync/string/sync-check packet senders.
//!
//! `cGameComm` stays in guest RAM at its real address and layout, reached through the named C++
//! field offsets below. Calls to every other function stay `gcall` by address (same-file typed
//! functions included) so the call logs match the old twins'. `cGameComm_SendQuit`,
//! `cGameComm_SendResync` and `cGameComm_SendSyncCheck` build their 12-byte command record in
//! guest memory lent (`scratch::lend`) to their one `SendPacket` call. The lends keep the old
//! frame sizes: the old bodies write only some of the record's bytes, and `SendPacket` copies the
//! others as they are on the stack, so the record keeps the old address.
//!
//! `cGameComm_UpdateWaitPopup` (0x00258cb0) is typed too (cluster n47): the popup text is read
//! from the resolve slot's result into a Rust `Vec<u16>` (the old `USTR_COPY` into the frame's
//! string buffer) and written, NUL-terminated, to guest memory lent to the one UI-state virtual call
//! that shows it; the string hashes are computed in Rust.
//!
//! Floats: none. Not reproduced on purpose: cycle charges, stack frames and saved registers
//! (apart from the lent packet records and popup text), event back-edge delivery, stale argument lanes of
//! callees that ignore them, and the `v0` leftovers of void functions. Kernel services: none.

use crate::call::{Unwound, gcall};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::race::{Ai, GameModule};
use ssx3_game_base::scratch::lend;
use ssx3_game_base::script_engine::{read_script_engine, script_engine};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const BE_LIBRARY_GET_INTERFACE: u32 = 0x0014_dd58;
const BE_COPY_PROFILE: u32 = 0x0014_e9c0;
const BE_LIBRARY_GET_INSTANCE: u32 = 0x0014_dc80;
const UI_STATE_MGR_FIND_STATE: u32 = 0x0039_f9d8;

// --- Guest data, tables and offsets. -----------------------------------------------------------

/// Globals relative to `gp`: the app pointer (`gp - 0x848`), the buddy manager (`gp + 0x238`)
/// and the lobby manager (`gp - 0xc8`).
const GP_APP: u32 = 0x848;
const GP_BUDDY_MAN: u32 = 0x238;
const GP_LOBBY_MAN: u32 = 0xc8;
/// Wait-popup strings: the UI state's name, and the text keys of the peer-paused and waiting
/// popups.
const STR_WAIT_STATE: u32 = 0x004a_2ef0;
const STR_PEER_PAUSED: u32 = 0x0048_05d8;
const STR_WAITING: u32 = 0x0048_05f8;
/// `SSXApp`: the text provider (`+0x8c`); game module: its UI (`+0x48`, state manager at
/// `+0x18`) and the screen generation (`+0x214`).
const APP_TEXT_PROVIDER: u32 = 0x8c;
const UI_STATE_MANAGER: u32 = 0x18;
/// The wait-popup UI state's virtual slot 24 (show `0xe` / hide `0xf`).
const POPUP_EVENT_SHOW: u32 = 0xe;
const POPUP_EVENT_HIDE: u32 = 0xf;
/// The text buffer length the old frame holds (UTF-16 units, NUL included).
const POPUP_TEXT_UNITS: usize = 0x80;
/// UI popup-showing word at `0x530000 + 0x4b38`.
const POPUP_SHOWING: u32 = 0x0053_4b38;

/// `SSXApp` fields: timer hz (`+0x10`), timer tick (`+0x18`), BE library (`+0x78`) and game
/// module (`+0x84`).
const APP_TIMER_HZ: u32 = 0x10;
const APP_TIMER_TICK: u32 = 0x18;
const APP_BE: u32 = 0x78;
const APP_GAME_MODULE: u32 = 0x84;

/// `cGameComm` fields (C++ names from `include/online/gamecomm.h`).
#[cfg(test)]
const C_CONNECTED: u32 = 0x0;
const C_ERROR: u32 = 0x4;
const C_DESYNC: u32 = 0xc;
const C_RACE_START_TIME: u32 = 0x34;
const C_LOCAL_END_TIME: u32 = 0x38;
const C_REMOTE_END_TIME: u32 = 0x3c;
const C_SYNC_INPUT: u32 = 0x40;
/// `cGameComm_SendResync`'s field at +0x54 (named `SEQUENCE` by the old port).
const C_RESYNC_SEQUENCE: u32 = 0x54;
const C_STATE: u32 = 0x70;
const C_POPUP_RESULT: u32 = 0x60;
const C_LOCAL_PAUSED: u32 = 0x74;
const C_PEER_PAUSED: u32 = 0x78;
const C_SHOW_WAIT: u32 = 0x84;
const C_POPUP_MODE: u32 = 0x98;
const C_RESUME_GRACE: u32 = 0x3fc;
const C_RACE_IN_PROGRESS: u32 = 0x80;
const C_LINK_TIMEOUT: u32 = 0x94;
const C_CHECKSUM_SENT: u32 = 0x400;
const C_CHECKSUM_RECEIVED: u32 = 0x404;
const C_AI_TICK: u32 = 0x408;
const C_MIN_CHECK_FRAME: u32 = 0x40c;
const C_CHECKSUM_BUFFER: u32 = 0x410;
const C_PEER_CHECKSUM_BUFFER: u32 = 0x500;

/// `BuddyMan_SetPresence`'s second string argument read from the lobby manager.
const LOBBY_PRESENCE_FIELD: u32 = 0x98;
/// Lobby state values accepted by `cGameComm_SendSyncCheck`.
const RACE_STATE_RECV_SETTINGS: u32 = 3;
const RACE_STATE_RACE: u32 = 5;
/// `mCheckSumBuffer` ring length: frames are reduced modulo 60 twice.
const CHECKSUM_RING: u32 = 60;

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
fn gp_off(c: &Cpu, off: u32) -> u32 {
    (c.g[GP][0] as u32).wrapping_add(off)
}

#[inline]
fn gp_below(c: &Cpu, off: u32) -> u32 {
    (c.g[GP][0] as u32).wrapping_sub(off)
}

/// The R5900 `div` results (signed, with the hardware's divide-by-zero and `INT_MIN / -1`
/// answers): `(lo, hi)` as their low 32-bit words.
fn div_parts(n: u32, d: u32) -> (u32, u32) {
    let (n, d) = (n as i32, d as i32);
    let (q, r) = if d == 0 {
        (if n < 0 { 1 } else { -1 }, n)
    } else if n == i32::MIN && d == -1 {
        (i32::MIN, 0)
    } else {
        (n / d, n % d)
    };
    (q as u32, r as u32)
}

fn div_signed(n: u32, d: u32) -> u32 {
    div_parts(n, d).0
}

// --- cGameComm_OnRaceStart. --------------------------------------------------------------------

/// `void cGameComm_OnRaceStart(cGameComm* self)` (0x00258988): while the session is up (state
/// below 15), bring the buddy manager up and connect/reconnect it, drop the lobby session when
/// the buddy pointer is gone, announce presence, and latch the race start time from
/// `SSXApp->TimerTick / TimerHz`, set `mRaceInProgress` and clear `mLinkTimeout`.
pub fn c_game_comm_on_race_start(c: &mut Cpu, this: u32) -> R<()> {
    let state = rd32(c, this.wrapping_add(C_STATE));
    if (state as i32 as i64) < 15 {
        if rd32(c, gp_off(c, GP_BUDDY_MAN)) == 0 {
            crate::tagsunk_2::call_buddy_man_create(c)?;
        }
        let buddy = rd32(c, gp_off(c, GP_BUDDY_MAN));
        crate::tagsunk_3::call_buddy_man_is_connected(c, buddy)?;
        let connected = c.g[V0][0] != 0;
        let v0 = rd32(c, gp_off(c, GP_BUDDY_MAN));
        if !connected {
            let buddy = rd32(c, gp_off(c, GP_BUDDY_MAN));
            crate::tagsunk_3::call_buddy_man_reconnect(c, buddy)?;
        }
        let v0 = if connected {
            v0
        } else {
            rd32(c, gp_off(c, GP_BUDDY_MAN))
        };
        if v0 == 0 {
            let lobby = rd32(c, gp_below(c, GP_LOBBY_MAN));
            crate::tagsunk::call_lobby_man_disconnect(c, lobby)?;
        }
        let buddy = rd32(c, gp_off(c, GP_BUDDY_MAN));
        if buddy != 0 {
            let lobby = rd32(c, gp_below(c, GP_LOBBY_MAN));
            let sz1 = rd32(c, lobby.wrapping_add(LOBBY_PRESENCE_FIELD));
            crate::tagsunk_23::call_buddy_man_set_presence(c, buddy, 1, 9, sz1, 0, 0)?;
        }
        let app = rd32(c, gp_below(c, GP_APP));
        let hz = rd32(c, app.wrapping_add(APP_TIMER_HZ));
        let tick = rd32(c, app.wrapping_add(APP_TIMER_TICK));
        let frame = div_signed(tick, hz);
        wr32(c, this.wrapping_add(C_RACE_IN_PROGRESS), 1);
        wr32(c, this.wrapping_add(C_LINK_TIMEOUT), 0);
        wr32(c, this.wrapping_add(C_RACE_START_TIME), frame);
    }
    Ok(())
}

// --- cGameComm_OnRaceEnd. ----------------------------------------------------------------------

/// `void cGameComm_OnRaceEnd(cGameComm* self)` (0x00258a48): clear `mRaceInProgress` and
/// `mSyncInput`, move to the game-over state (15) while the session is up, and fill the still-zero
/// local/remote end times from `SSXApp->TimerTick / TimerHz`.
pub fn c_game_comm_on_race_end(c: &mut Cpu, this: u32) -> R<()> {
    wr32(c, this.wrapping_add(C_RACE_IN_PROGRESS), 0);
    let state = rd32(c, this.wrapping_add(C_STATE));
    let down = !((state as i32 as i64) < 15);
    wr32(c, this.wrapping_add(C_SYNC_INPUT), 0);
    if !down {
        crate::gamecomm::call_c_game_comm_set_state(c, this, 0xf)?;
    }
    let end_b = if rd32(c, this.wrapping_add(C_LOCAL_END_TIME)) != 0 {
        rd32(c, this.wrapping_add(C_REMOTE_END_TIME))
    } else {
        let app = rd32(c, gp_below(c, GP_APP));
        let hz = rd32(c, app.wrapping_add(APP_TIMER_HZ));
        let tick = rd32(c, app.wrapping_add(APP_TIMER_TICK));
        let end = div_signed(tick, hz);
        wr32(c, this.wrapping_add(C_LOCAL_END_TIME), end);
        rd32(c, this.wrapping_add(C_REMOTE_END_TIME))
    };
    if end_b == 0 {
        let app = rd32(c, gp_below(c, GP_APP));
        let hz = rd32(c, app.wrapping_add(APP_TIMER_HZ));
        let tick = rd32(c, app.wrapping_add(APP_TIMER_TICK));
        let end = div_signed(tick, hz);
        wr32(c, this.wrapping_add(C_REMOTE_END_TIME), end);
    }
    Ok(())
}

// --- cGameComm_QuitRace. -----------------------------------------------------------------------

/// `void cGameComm_QuitRace(cGameComm* self)` (0x00258ae0): bring the buddy session down to the
/// lobby, send the quit packet, close the race, and when the network popup is not showing copy
/// the profile, fetch interface 3 and invoke its vtable slot at +0x10 with the adjusted `this`.
pub fn c_game_comm_quit_race(c: &mut Cpu, this: u32) -> R<()> {
    if rd32(c, gp_off(c, GP_BUDDY_MAN)) == 0 {
        crate::tagsunk_2::call_buddy_man_create(c)?;
    }
    let buddy = rd32(c, gp_off(c, GP_BUDDY_MAN));
    crate::tagsunk_3::call_buddy_man_is_connected(c, buddy)?;
    let connected = c.g[V0][0] != 0;
    let v0 = rd32(c, gp_off(c, GP_BUDDY_MAN));
    if !connected {
        let buddy = rd32(c, gp_off(c, GP_BUDDY_MAN));
        crate::tagsunk_3::call_buddy_man_reconnect(c, buddy)?;
    }
    let v0 = if connected {
        v0
    } else {
        rd32(c, gp_off(c, GP_BUDDY_MAN))
    };
    if v0 == 0 {
        let lobby = rd32(c, gp_below(c, GP_LOBBY_MAN));
        crate::tagsunk::call_lobby_man_disconnect(c, lobby)?;
    }
    let buddy = rd32(c, gp_off(c, GP_BUDDY_MAN));
    if buddy != 0 {
        crate::tagsunk_23::call_buddy_man_set_presence(c, buddy, 1, 0, 0, 0, 0)?;
    }
    call_c_game_comm_send_quit(c, this)?;
    call_c_game_comm_on_race_end(c, this)?;
    let app = rd32(c, gp_below(c, GP_APP));
    let be = rd32(c, app.wrapping_add(APP_BE));
    let iface = gcall(c, BE_LIBRARY_GET_INTERFACE, [be, 7])?;
    if rd32(c, POPUP_SHOWING) == 0 {
        gcall(c, BE_COPY_PROFILE, [iface, 1, 0])?;
        let instance = gcall(c, BE_LIBRARY_GET_INSTANCE, [])?;
        let iface = gcall(c, BE_LIBRARY_GET_INTERFACE, [instance, 3])?;
        let vt = rd32(c, iface.wrapping_add(0xc));
        let delta = c.lh(vt.wrapping_add(0x10)) as u32;
        let target = rd32(c, vt.wrapping_add(0x14));
        let adjusted = iface.wrapping_add(delta);
        gcall(c, target, [adjusted, target])?;
    }
    Ok(())
}

// --- cGameComm_SendQuit. -----------------------------------------------------------------------

/// `void cGameComm_SendQuit(cGameComm* self)` (0x00258bc8): send a type-3 packet whose first byte
/// is command 5 unless the session already has an error (closed).
pub fn c_game_comm_send_quit(c: &mut Cpu, this: u32) -> R<()> {
    if rd32(c, this.wrapping_add(C_ERROR)) == 0 {
        lend(c, 0x20, |c, record| {
            c.sb(record, 5);
            crate::gamecomm_3::call_c_game_comm_send_packet(c, this, 3, record, 0xc)
        })?;
    }
    Ok(())
}

// --- cGameComm_SendResync. ---------------------------------------------------------------------

/// `void cGameComm_SendResync(cGameComm* self)` (0x00258c00): unless closed or disconnected, bump
/// the resync sequence word and send a type-3 packet whose first byte is command 2.
pub fn c_game_comm_send_resync(c: &mut Cpu, this: u32) -> R<()> {
    if rd32(c, this.wrapping_add(C_ERROR)) == 0 && rd32(c, this) != 0 {
        let sequence = rd32(c, this.wrapping_add(C_RESYNC_SEQUENCE));
        wr32(
            c,
            this.wrapping_add(C_RESYNC_SEQUENCE),
            sequence.wrapping_add(1),
        );
        lend(c, 0x20, |c, record| {
            c.sb(record, 2);
            crate::gamecomm_3::call_c_game_comm_send_packet(c, this, 3, record, 0xc)
        })?;
    }
    Ok(())
}

// --- cGameComm_SendString. ---------------------------------------------------------------------

/// `void cGameComm_SendString(cGameComm* self, const char* text)` (0x00258c50): unless closed or
/// disconnected, send a type-1 packet carrying `text` with length `strlen(text) + 1`.
pub fn c_game_comm_send_string(c: &mut Cpu, this: u32, text: u32) -> R<()> {
    if rd32(c, this.wrapping_add(C_ERROR)) == 0 && rd32(c, this) != 0 {
        let len = ssx3_game_lib::memory::call_strlen_a(c, text)?;
        crate::gamecomm_3::call_c_game_comm_send_packet(c, this, 1, text, len.wrapping_add(1))?;
    }
    Ok(())
}

// --- cGameComm_SendSyncCheck. ------------------------------------------------------------------

/// `void cGameComm_SendSyncCheck(cGameComm* self, int frame, int value)` (0x00258f20): only while
/// the lobby is in game (state 5, or state 3 before the generation advances) and the session is
/// live, record this frame's check in the 60-entry ring, send it once (command 4 carries frame and
/// value), or clear the sent/replied flags on a reply, then compare the ring and peer ring at the
/// earliest frame both sides have seen and mark `mDesync` when they differ.
pub fn c_game_comm_send_sync_check(c: &mut Cpu, this: u32, frame: u32, value: u32) -> R<()> {
    let app = rd32(c, gp_below(c, GP_APP));
    let game = rd32(c, app.wrapping_add(APP_GAME_MODULE));
    let race = c.read_object::<GameModule, _>(game, |g| g.ai);
    let state = c.read_object::<Ai, _>(race, |a| a.state) as u32;
    let ok = if state == RACE_STATE_RACE {
        true
    } else if state != RACE_STATE_RECV_SETTINGS {
        false
    } else {
        c.read_object::<GameModule, _>(game, |g| g.current_state_id) as u32 == state
    };
    if !ok {
        return Ok(());
    }
    if rd32(c, this.wrapping_add(C_SYNC_INPUT)) == 0
        || rd32(c, this.wrapping_add(C_ERROR)) != 0
        || rd32(c, this) == 0
        || rd32(c, this.wrapping_add(C_DESYNC)) != 0
    {
        return Ok(());
    }

    let (quotient, _) = div_parts(frame, CHECKSUM_RING);
    let (_, slot) = div_parts(quotient, CHECKSUM_RING);
    let ring_base = this.wrapping_add(C_CHECKSUM_BUFFER);
    let offset = slot.wrapping_shl(2);
    wr32(c, ring_base.wrapping_add(offset), value);
    wr32(c, this.wrapping_add(C_AI_TICK), frame);

    let frame_no = if rd32(c, this.wrapping_add(C_CHECKSUM_SENT)) == 0 {
        lend(c, 0x40, |c, record| {
            c.sw(record.wrapping_add(4), frame as u64);
            c.sw(record.wrapping_add(8), value as u64);
            c.sb(record, 4);
            crate::gamecomm_3::call_c_game_comm_send_packet(c, this, 3, record, 0xc)
        })?;
        wr32(c, this.wrapping_add(C_CHECKSUM_SENT), 1);
        rd32(c, this.wrapping_add(C_AI_TICK))
    } else {
        if rd32(c, this.wrapping_add(C_CHECKSUM_RECEIVED)) != 0 {
            wr32(c, this.wrapping_add(C_CHECKSUM_RECEIVED), 0);
            wr32(c, this.wrapping_add(C_CHECKSUM_SENT), 0);
        }
        rd32(c, this.wrapping_add(C_AI_TICK))
    };
    if (frame_no as i32) < 0 {
        return Ok(());
    }

    let min_frame = rd32(c, this.wrapping_add(C_MIN_CHECK_FRAME));
    let min_i = min_frame as i32 as i64;
    let frame_i = frame_no as i32 as i64;
    if min_i >= 0 {
        let v1 = if min_i < frame_i { min_frame } else { frame_no };
        let (quotient, _) = div_parts(v1, CHECKSUM_RING);
        let (_, slot) = div_parts(quotient, CHECKSUM_RING);
        let offset = slot.wrapping_shl(2);
        let own = rd32(c, ring_base.wrapping_add(offset));
        let peer = rd32(
            c,
            this.wrapping_add(C_PEER_CHECKSUM_BUFFER)
                .wrapping_add(offset),
        );
        if own != peer {
            wr32(c, this.wrapping_add(C_DESYNC), 1);
        }
    }
    Ok(())
}

// --- cGameComm_UpdateWaitPopup. ----------------------------------------------------------------

/// `StrHash` (0x00317670) on a guest string: the signed-char shift/xor hash up to the NUL.
fn str_hash(c: &mut Cpu, mut string: u32) -> u32 {
    let mut hash = 0u32;
    loop {
        let character = c.lb(string) as u8 as i8;
        string = string.wrapping_add(1);
        if character == 0 {
            return hash;
        }
        hash = (hash << 4).wrapping_add(character as i32 as u32);
        let top = hash & 0xf000_0000;
        if top != 0 {
            hash ^= (top >> 23) ^ top;
        }
    }
}

/// What the wait popup does after the text lookup.
enum Popup {
    Nothing,
    /// Show with this new mode (1: peer paused, 2: waiting).
    Show(u32),
    Hide,
}

/// `void cGameComm_UpdateWaitPopup(cGameComm* self)` (0x00258cb0): clear the popup result while
/// the wait is shown; look up the wait UI state; resolve the popup text for the peer-paused or
/// waiting message through the text provider's virtual slot; then show it (UI-state event `0xe`
/// with the text, mode 1 or 2), hide it (event `0xf`, mode 0) or leave it, from the current
/// mode, the pause flags, the resume grace and the script engine's `mPlayingNISList`.
///
/// The old frame's 0x100-byte string buffer (`USTR_COPY` of the resolved text) is a Rust copy,
/// lent (`scratch::lend`) to the show call only; at most `POPUP_TEXT_UNITS - 1` units are
/// copied (the old copy is unbounded and would overrun the frame).
pub fn c_game_comm_update_wait_popup(c: &mut Cpu, this: u32) -> R<()> {
    if rd32(c, this.wrapping_add(C_SHOW_WAIT)) != 0 {
        wr32(c, this.wrapping_add(C_POPUP_RESULT), 0);
    }
    let app = rd32(c, gp_below(c, GP_APP));
    let game = rd32(c, app.wrapping_add(APP_GAME_MODULE));
    let ui = c.read_object::<GameModule, _>(game, |g| g.ui_engine);
    if ui == 0 {
        return Ok(());
    }
    let name = str_hash(c, STR_WAIT_STATE);
    let state = gcall(
        c,
        UI_STATE_MGR_FIND_STATE,
        [ui.wrapping_add(UI_STATE_MANAGER), name],
    )?;
    if state == 0 {
        return Ok(());
    }
    let key = if rd32(c, this.wrapping_add(C_PEER_PAUSED)) != 0 {
        STR_PEER_PAUSED
    } else {
        STR_WAITING
    };
    let app = rd32(c, gp_below(c, GP_APP));
    let provider = rd32(c, app.wrapping_add(APP_TEXT_PROVIDER));
    let table = rd32(c, provider.wrapping_add(4));
    let delta = c.lh(table.wrapping_add(0x20)) as u32;
    let resolve = rd32(c, table.wrapping_add(0x24));
    let hash = str_hash(c, key);
    let text = gcall(c, resolve, [provider.wrapping_add(delta), hash])?;
    let mut units: Vec<u16> = Vec::new();
    while units.len() < POPUP_TEXT_UNITS - 1 {
        let unit = c.lhu(text.wrapping_add(2 * units.len() as u32)) as u16;
        if unit == 0 {
            break;
        }
        units.push(unit);
    }
    let mode = rd32(c, this.wrapping_add(C_POPUP_MODE)) as i32;
    let local = |c: &mut Cpu| rd32(c, this.wrapping_add(C_LOCAL_PAUSED)) != 0;
    let peer = |c: &mut Cpu| rd32(c, this.wrapping_add(C_PEER_PAUSED)) != 0;
    let show_wait = |c: &mut Cpu| rd32(c, this.wrapping_add(C_SHOW_WAIT)) != 0;
    // Peer paused: shown in race states 4 and 5, else only while the engine's playing NIS
    // list is not 2.
    let peer_view = |c: &mut Cpu| {
        let app = rd32(c, gp_below(c, GP_APP));
        let game = rd32(c, app.wrapping_add(APP_GAME_MODULE));
        let race = c.read_object::<GameModule, _>(game, |g| g.ai);
        let kind = (c.read_object::<Ai, _>(race, |a| a.state) as u32).wrapping_sub(4);
        let engine = script_engine(c);
        kind < 2 || read_script_engine(c, engine, |e| e.playing_nis_list) != 2
    };
    let action = match mode {
        0 => {
            if local(c) {
                Popup::Nothing
            } else if peer(c) {
                if peer_view(c) {
                    Popup::Show(1)
                } else {
                    Popup::Nothing
                }
            } else if show_wait(c) {
                Popup::Show(2)
            } else {
                Popup::Nothing
            }
        }
        1 => {
            let app = rd32(c, gp_below(c, GP_APP));
            let game = rd32(c, app.wrapping_add(APP_GAME_MODULE));
            let generation = c.read_object::<GameModule, _>(game, |g| g.current_state_id) as u32;
            let hidden_by_lobby = generation == 2 && {
                let engine = script_engine(c);
                read_script_engine(c, engine, |e| e.playing_nis_list) == 2
            };
            if hidden_by_lobby || !peer(c) {
                Popup::Hide
            } else if !local(c) {
                Popup::Nothing
            } else {
                Popup::Hide
            }
        }
        2 => {
            if local(c) {
                Popup::Hide
            } else if peer(c) {
                Popup::Show(1)
            } else if !show_wait(c) {
                Popup::Hide
            } else if (rd32(c, this.wrapping_add(C_RESUME_GRACE)) as i32) <= 0 {
                Popup::Nothing
            } else {
                Popup::Hide
            }
        }
        _ => Popup::Hide,
    };
    let table = rd32(c, state.wrapping_add(8));
    let delta = c.lh(table.wrapping_add(0xc0)) as u32;
    let slot = rd32(c, table.wrapping_add(0xc4));
    match action {
        Popup::Nothing => {}
        Popup::Show(new_mode) => {
            // The text, NUL-terminated, lent to the show call.
            lend(c, 2 * POPUP_TEXT_UNITS as u32, |c, buffer| {
                for (i, unit) in units.iter().enumerate() {
                    c.sh(buffer.wrapping_add(2 * i as u32), *unit as u64);
                }
                c.sh(buffer.wrapping_add(2 * units.len() as u32), 0);
                gcall(
                    c,
                    slot,
                    [state.wrapping_add(delta), POPUP_EVENT_SHOW, buffer],
                )
            })?;
            wr32(c, this.wrapping_add(C_POPUP_MODE), new_mode);
        }
        Popup::Hide => {
            gcall(c, slot, [state.wrapping_add(delta), POPUP_EVENT_HIDE, 0])?;
            wr32(c, this.wrapping_add(C_POPUP_MODE), 0);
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

fn a_c_game_comm_on_race_start(c: &mut Cpu) {
    adapt(c, e_c_game_comm_on_race_start)
}

fn e_c_game_comm_on_race_start(c: &mut Cpu, a: &Args) -> Done {
    c_game_comm_on_race_start(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_c_game_comm_on_race_end(c: &mut Cpu) {
    adapt(c, e_c_game_comm_on_race_end)
}

fn e_c_game_comm_on_race_end(c: &mut Cpu, a: &Args) -> Done {
    c_game_comm_on_race_end(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_c_game_comm_quit_race(c: &mut Cpu) {
    adapt(c, e_c_game_comm_quit_race)
}

fn e_c_game_comm_quit_race(c: &mut Cpu, a: &Args) -> Done {
    c_game_comm_quit_race(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_c_game_comm_send_quit(c: &mut Cpu) {
    adapt(c, e_c_game_comm_send_quit)
}

fn e_c_game_comm_send_quit(c: &mut Cpu, a: &Args) -> Done {
    c_game_comm_send_quit(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_c_game_comm_send_resync(c: &mut Cpu) {
    adapt(c, e_c_game_comm_send_resync)
}

fn e_c_game_comm_send_resync(c: &mut Cpu, a: &Args) -> Done {
    c_game_comm_send_resync(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_c_game_comm_send_string(c: &mut Cpu) {
    adapt(c, e_c_game_comm_send_string)
}

fn e_c_game_comm_send_string(c: &mut Cpu, a: &Args) -> Done {
    c_game_comm_send_string(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_c_game_comm_update_wait_popup(c: &mut Cpu) {
    adapt(c, e_c_game_comm_update_wait_popup)
}

fn e_c_game_comm_update_wait_popup(c: &mut Cpu, a: &Args) -> Done {
    c_game_comm_update_wait_popup(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_c_game_comm_send_sync_check(c: &mut Cpu) {
    adapt(c, e_c_game_comm_send_sync_check)
}

fn e_c_game_comm_send_sync_check(c: &mut Cpu, a: &Args) -> Done {
    c_game_comm_send_sync_check(c, a.w(0), a.w(1), a.w(2))?;
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, adapter, name).
/// cGameComm_OnRaceStart called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_c_game_comm_on_race_start(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00258988;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_c_game_comm_on_race_start)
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
        let r = c_game_comm_on_race_start(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// cGameComm_OnRaceEnd called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_c_game_comm_on_race_end(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00258a48;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_c_game_comm_on_race_end)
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
        let r = c_game_comm_on_race_end(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// cGameComm_QuitRace called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_c_game_comm_quit_race(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00258ae0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_c_game_comm_quit_race)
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
        let r = c_game_comm_quit_race(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// cGameComm_SendQuit called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_c_game_comm_send_quit(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00258bc8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_c_game_comm_send_quit)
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
        let r = c_game_comm_send_quit(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// cGameComm_UpdateWaitPopup called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_c_game_comm_update_wait_popup(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00258cb0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_c_game_comm_update_wait_popup)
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
        let r = c_game_comm_update_wait_popup(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// cGameComm_SendSyncCheck called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_c_game_comm_send_sync_check(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00258f20;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_c_game_comm_send_sync_check)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, x2 as u64, 0, 0, 0, 0, 0]);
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
        let r = c_game_comm_send_sync_check(c, x0, x1, x2);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0025_8988,
        a_c_game_comm_on_race_start,
        "cGameComm_OnRaceStart",
    ),
    (
        0x0025_8a48,
        a_c_game_comm_on_race_end,
        "cGameComm_OnRaceEnd",
    ),
    (0x0025_8ae0, a_c_game_comm_quit_race, "cGameComm_QuitRace"),
    (0x0025_8bc8, a_c_game_comm_send_quit, "cGameComm_SendQuit"),
    (
        0x0025_8c00,
        a_c_game_comm_send_resync,
        "cGameComm_SendResync",
    ),
    (
        0x0025_8c50,
        a_c_game_comm_send_string,
        "cGameComm_SendString",
    ),
    (
        0x0025_8cb0,
        a_c_game_comm_update_wait_popup,
        "cGameComm_UpdateWaitPopup",
    ),
    (
        0x0025_8f20,
        a_c_game_comm_send_sync_check,
        "cGameComm_SendSyncCheck",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use ssx3_ee_rt::cpu::sx;

    const GAME_MODULE_UI: u32 = 0x48;
    const GAME_MODULE_RACE_MGR: u32 = 0xc;
    const GAME_MODULE_GENERATION: u32 = 0x214;

    /// This module's gate word and magic (`target/gate/native/n21/gates.tsv` row `gamecomm_4`).
    const GATE: u32 = DATA + 0x27b0;
    const MAGIC: u32 = 0x5e21_000c;

    const RESULT: u32 = DATA + 0x10000;
    const CFG: u32 = DATA + 0x10100;
    const JOURNAL: u32 = DATA + 0x13000;

    const CFG_CREATE_STORE: u32 = 0x00;
    const CFG_CONNECTED: u32 = 0x04;
    const CFG_ISCONN_STORE_FLAG: u32 = 0x08;
    const CFG_ISCONN_STORE_VALUE: u32 = 0x0c;
    const CFG_RECON_STORE_FLAG: u32 = 0x10;
    const CFG_RECON_STORE_VALUE: u32 = 0x14;
    const CFG_DISCONNECT_STORE_FLAG: u32 = 0x18;
    const CFG_DISCONNECT_STORE_VALUE: u32 = 0x1c;
    const CFG_IFACE7: u32 = 0x20;
    const CFG_IFACE3: u32 = 0x24;
    const CFG_INSTANCE: u32 = 0x28;
    const CFG_STR_LEN: u32 = 0x2c;
    const CFG_STATE: u32 = 0x30;
    const CFG_TEXT: u32 = 0x34;

    const J_SETPRES_T0: u32 = 0x40;
    const J_SETPRES_T1: u32 = 0x48;
    const J_PACKET: u32 = 0x80;
    const J_POPUP_COUNT: u32 = 0x100;
    const J_POPUP: u32 = 0x110;

    const OBJ: u32 = DATA + 0x20000;
    const LOBBY: u32 = DATA + 0x21000;
    const APP: u32 = DATA + 0x22000;
    const IFACE7: u32 = DATA + 0x23000;
    const IFACE3: u32 = DATA + 0x23100;
    const INSTANCE: u32 = DATA + 0x23200;
    const BE_OBJ: u32 = DATA + 0x23300;
    const VT: u32 = DATA + 0x23400;
    const TEXT: u32 = DATA + 0x23600;
    const GAME_MODULE: u32 = DATA + 0x23800;
    const RACE_OBJ: u32 = DATA + 0x23900;
    const BUDDY: u32 = DATA + 0x24000;
    const BUDDY2: u32 = DATA + 0x24100;

    /// A real no-argument method implementation used as the fixture's virtual target.
    const VTABLE_TARGET: u32 = 0x0025_8cb0;

    fn put32(c: &mut Cpu, at: u32, v: u32) {
        c.bus.write32(at, v);
    }

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
        fakes::may_unwind(c);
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
        fake_buddy_create s06 OVERRIDE_00260F80 f_00260f80__generated |c| {
            let v = c.bus.read32(CFG + CFG_CREATE_STORE);
            if v != 0 {
                c.bus.write32(GAME_GP + GP_BUDDY_MAN, v);
            }
            answer(c, 0)
        };
        fake_buddy_connected s06 OVERRIDE_00261460 f_00261460__generated |c| {
            if c.bus.read32(CFG + CFG_ISCONN_STORE_FLAG) != 0 {
                let v = c.bus.read32(CFG + CFG_ISCONN_STORE_VALUE);
                c.bus.write32(GAME_GP + GP_BUDDY_MAN, v);
            }
            let ans = c.bus.read32(CFG + CFG_CONNECTED);
            answer(c, ans)
        };
        fake_buddy_reconnect s06 OVERRIDE_002613C8 f_002613c8__generated |c| {
            if c.bus.read32(CFG + CFG_RECON_STORE_FLAG) != 0 {
                let v = c.bus.read32(CFG + CFG_RECON_STORE_VALUE);
                c.bus.write32(GAME_GP + GP_BUDDY_MAN, v);
            }
            answer(c, 0)
        };
        fake_lobby_disconnect s06 OVERRIDE_0025B800 f_0025b800__generated |c| {
            if c.bus.read32(CFG + CFG_DISCONNECT_STORE_FLAG) != 0 {
                let v = c.bus.read32(CFG + CFG_DISCONNECT_STORE_VALUE);
                c.bus.write32(GAME_GP + GP_BUDDY_MAN, v);
            }
            answer(c, 0)
        };
        fake_set_presence s07 OVERRIDE_00262768 f_00262768__generated |c| {
            c.bus.write64(JOURNAL + J_SETPRES_T0, c.g[T0][0]);
            c.bus.write64(JOURNAL + J_SETPRES_T1, c.g[T1][0]);
            answer(c, 0)
        };
        fake_set_state s06 OVERRIDE_00257038 f_00257038__generated |c| answer(c, 0);
        fake_send_quit s06 OVERRIDE_00258BC8 f_00258bc8__generated |c| answer(c, 0);
        fake_on_race_end s06 OVERRIDE_00258A48 f_00258a48__generated |c| answer(c, 0);
        fake_send_packet s06 OVERRIDE_00257E98 f_00257e98__generated |c| {
            let p = c.g[A2][0] as u32;
            let w0 = c.bus.read32(p);
            let w1 = c.bus.read32(p.wrapping_add(4));
            let w2 = c.bus.read32(p.wrapping_add(8));
            c.bus.write32(JOURNAL + J_PACKET, w0);
            c.bus.write32(JOURNAL + J_PACKET + 4, w1);
            c.bus.write32(JOURNAL + J_PACKET + 8, w2);
            answer(c, 0)
        };
        fake_vtable_target s06 OVERRIDE_00258CB0 f_00258cb0__generated |c| answer(c, 0);
        fake_find_state s13 OVERRIDE_0039F9D8 f_0039f9d8__generated |c| {
            let v = c.bus.read32(CFG + CFG_STATE);
            answer(c, v)
        };
        fake_text_resolve s06 OVERRIDE_00258C50 f_00258c50__generated |c| {
            let v = c.bus.read32(CFG + CFG_TEXT);
            answer(c, v)
        };
        fake_popup_event s06 OVERRIDE_00258C00 f_00258c00__generated |c| {
            // Journal: event code, then the shown text as a position-weighted sum and its length.
            let n = c.bus.read32(JOURNAL + J_POPUP_COUNT);
            c.bus.write32(JOURNAL + J_POPUP_COUNT, n.wrapping_add(1));
            let at = JOURNAL + J_POPUP + 0x10 * (n & 7);
            let event = c.g[A1][0] as u32;
            let mut sum = 0u32;
            let mut length = 0u32;
            if event == 0xe {
                let text = c.g[A2][0] as u32;
                loop {
                    let unit = c.lhu(text.wrapping_add(2 * length)) as u32;
                    if unit == 0 || length >= 0x200 {
                        break;
                    }
                    length += 1;
                    sum = sum.wrapping_add(unit.wrapping_mul(length));
                }
            }
            c.bus.write32(at, event);
            c.bus.write32(at + 4, sum);
            c.bus.write32(at + 8, length);
            answer(c, 0)
        };
        fake_get_interface s01 OVERRIDE_0014DD58 f_0014dd58__generated |c| {
            let a1 = c.g[A1][0] as u32;
            let v = match a1 {
                7 => c.bus.read32(CFG + CFG_IFACE7),
                3 => c.bus.read32(CFG + CFG_IFACE3),
                _ => 0,
            };
            answer(c, v)
        };
        fake_copy_profile s01 OVERRIDE_0014E9C0 f_0014e9c0__generated |c| answer(c, 0);
        fake_get_instance s01 OVERRIDE_0014DC80 f_0014dc80__generated |c| {
            let v = c.bus.read32(CFG + CFG_INSTANCE);
            answer(c, v)
        };
        fake_strlen s15 OVERRIDE_00416810 f_00416810__generated |c| {
            let v = c.bus.read32(CFG + CFG_STR_LEN);
            answer(c, v)
        };
    }

    fn clear_words(c: &mut Cpu, base: u32, words: u32) {
        for i in 0..words {
            c.bus.write32(base + 4 * i, 0);
        }
    }

    fn start(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
        c.bus.write64(RESULT, 0);
        clear_words(c, CFG, 0x40);
        clear_words(c, JOURNAL, 0x40);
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

    fn set_buddy_cfg(c: &mut Cpu, p: u32) -> u32 {
        let initial = if p & 1 != 0 { BUDDY } else { 0 };
        let create_store = if p & 2 != 0 { BUDDY2 } else { 0 };
        let connected = (p >> 2) & 1;
        let store_flag = (p >> 3) & 1;
        let val_hi = (p >> 4) & 1;
        put32(c, CFG + CFG_CREATE_STORE, create_store);
        put32(c, CFG + CFG_CONNECTED, connected);
        put32(c, CFG + CFG_ISCONN_STORE_FLAG, store_flag);
        put32(
            c,
            CFG + CFG_ISCONN_STORE_VALUE,
            if val_hi != 0 { 0 } else { BUDDY },
        );
        put32(c, CFG + CFG_RECON_STORE_FLAG, store_flag);
        put32(
            c,
            CFG + CFG_RECON_STORE_VALUE,
            if val_hi != 0 { BUDDY } else { 0 },
        );
        put32(c, CFG + CFG_DISCONNECT_STORE_FLAG, val_hi);
        put32(
            c,
            CFG + CFG_DISCONNECT_STORE_VALUE,
            if store_flag != 0 { BUDDY } else { 0 },
        );
        initial
    }

    // --- cGameComm_OnRaceStart. ----------------------------------------------------------------
    // Branches: session state below 15 (0..14), exactly 15 / 100 (down, no work) and negative
    // (0xffff_ffff, 0x8000_0000, still up); buddy pointer zero (Create) or set; after Create the
    // manager pointer stored or not; IsConnected true/false (Reconnect), with an optional global
    // pointer store after either; lobby disconnect when the post-connect pointer is zero vs
    // skipped, with the disconnect fake optionally restoring the buddy pointer for presence;
    // presence called with the lobby +0x98 string or skipped for a zero pointer; the clock
    // division covers positive, negative, zero divisor, INT_MIN/-1, and wraps.

    #[test]
    fn c_game_comm_on_race_start_boundary() {
        run_calls(
            a_c_game_comm_on_race_start,
            0x0025_8988,
            256,
            &|c, r, seed| {
                let state =
                    [0u32, 14, 15, 100, 0xffff_ffff, 0x8000_0000, 3, 13][(seed % 8) as usize];
                let p = (seed / 8) % 32;
                let initial = set_buddy_cfg(c, p);
                fill(c, r, OBJ, 0x100 / 4);
                put32(c, OBJ + C_STATE, state);
                fill(c, r, LOBBY, 0x100 / 4);
                fill(c, r, APP, 0x100 / 4);
                put32(c, GAME_GP + GP_BUDDY_MAN, initial);
                put32(c, GAME_GP - GP_LOBBY_MAN, LOBBY);
                put32(c, GAME_GP - GP_APP, APP);
                let hz = match (seed / 8) % 8 {
                    0 => 0u32,
                    1 => (-7i32) as u32,
                    2 => 7,
                    3 => i32::MAX as u32,
                    _ => (r.next_u32() % 97) + 1,
                };
                let tick = match (seed / 8) % 6 {
                    0 => 0u32,
                    1 => 0x8000_0000,
                    2 => (-100i32) as u32,
                    3 => 0xffff_ffff,
                    _ => r.next_u32(),
                };
                put32(c, APP + APP_TIMER_HZ, hz);
                put32(c, APP + APP_TIMER_TICK, tick);
                c.g[A0][0] = sx(OBJ);
            },
        );
    }

    // --- cGameComm_OnRaceEnd. ------------------------------------------------------------------
    // Branches: state below 15 (SetState 15) vs down/negative (no call); mRaceInProgress and
    // mSyncInput cleared; local end time already set (remote checked) vs zero (clock division),
    // and remote end time zero (second division) vs set; division edge cases (zero divisor,
    // negatives, INT_MIN/-1, random wrap).

    #[test]
    fn c_game_comm_on_race_end_boundary() {
        run_calls(
            a_c_game_comm_on_race_end,
            0x0025_8a48,
            192,
            &|c, r, seed| {
                let state =
                    [0u32, 14, 15, 100, 0xffff_ffff, 0x8000_0000, 3, 13][(seed % 8) as usize];
                fill(c, r, OBJ, 0x100 / 4);
                put32(c, OBJ + C_STATE, state);
                let len_a = match (seed / 8) % 4 {
                    0 => 0,
                    1 => r.next_u32() | 1,
                    2 => 0xffff_ffff,
                    _ => r.next_u32(),
                };
                let len_b = match (seed / 32) % 4 {
                    0 => 0,
                    1 => r.next_u32() | 1,
                    2 => 0x8000_0000,
                    _ => r.next_u32(),
                };
                put32(c, OBJ + C_LOCAL_END_TIME, len_a);
                put32(c, OBJ + C_REMOTE_END_TIME, len_b);
                fill(c, r, APP, 0x100 / 4);
                put32(c, GAME_GP - GP_APP, APP);
                let hz = match (seed / 4) % 6 {
                    0 => 0u32,
                    1 => (-7i32) as u32,
                    2 => 7,
                    3 => i32::MAX as u32,
                    _ => r.next_u32(),
                };
                let tick = match (seed / 5) % 6 {
                    0 => 0u32,
                    1 => 0x8000_0000,
                    2 => (-100i32) as u32,
                    3 => 0xffff_ffff,
                    _ => r.next_u32(),
                };
                put32(c, APP + APP_TIMER_HZ, hz);
                put32(c, APP + APP_TIMER_TICK, tick);
                c.g[A0][0] = sx(OBJ);
            },
        );
    }

    // --- cGameComm_QuitRace. -------------------------------------------------------------------
    // Branches: buddy Create / pointer set; IsConnected true/false with optional pointer stores;
    // lobby disconnect vs skip and its optional buddy restore driving presence called/skipped;
    // SendQuit and OnRaceEnd always; popup showing (skip) or hidden (BE_CopyProfile, GetInstance,
    // interface 3, vtable slot +0x10 with a positive/negative/zero delta adjusting `this`).

    #[test]
    fn c_game_comm_quit_race_boundary() {
        run_calls(a_c_game_comm_quit_race, 0x0025_8ae0, 256, &|c, r, seed| {
            let p = (seed / 8) % 32;
            let initial = set_buddy_cfg(c, p);
            fill(c, r, OBJ, 0x100 / 4);
            fill(c, r, LOBBY, 0x100 / 4);
            fill(c, r, APP, 0x100 / 4);
            put32(c, GAME_GP + GP_BUDDY_MAN, initial);
            put32(c, GAME_GP - GP_LOBBY_MAN, LOBBY);
            put32(c, GAME_GP - GP_APP, APP);
            put32(c, APP + APP_BE, BE_OBJ);
            put32(c, POPUP_SHOWING, if seed % 3 == 0 { 1 } else { 0 });
            put32(c, CFG + CFG_IFACE7, IFACE7);
            put32(c, CFG + CFG_IFACE3, IFACE3);
            put32(c, CFG + CFG_INSTANCE, INSTANCE);
            fill(c, r, IFACE7, 0x40 / 4);
            fill(c, r, IFACE3, 0x40 / 4);
            fill(c, r, INSTANCE, 0x40 / 4);
            fill(c, r, BE_OBJ, 0x20 / 4);
            fill(c, r, VT, 0x20 / 4);
            put32(c, IFACE3 + 0xc, VT);
            let delta = match (seed / 32) % 5 {
                0 => 0u16,
                1 => 0x10,
                2 => 0x8000,
                3 => 0x7fff,
                _ => (-0x10i32) as u16,
            };
            c.bus.write16(VT + 0x10, delta);
            put32(c, VT + 0x14, VTABLE_TARGET);
            c.g[A0][0] = sx(OBJ);
        });
    }

    // --- cGameComm_SendQuit. -------------------------------------------------------------------
    // Branches: mError nonzero (nothing), mError zero (type-3 command-5 packet, 0xc bytes); the
    // packet bytes are journaled by the SendPacket fake.

    #[test]
    fn c_game_comm_send_quit_boundary() {
        run_calls(a_c_game_comm_send_quit, 0x0025_8bc8, 64, &|c, r, seed| {
            fill(c, r, OBJ, 0x100 / 4);
            let error = if seed % 4 == 0 { r.next_u32() | 1 } else { 0 };
            put32(c, OBJ + C_ERROR, error);
            c.g[A0][0] = sx(OBJ);
        });
    }

    // --- cGameComm_SendResync. -----------------------------------------------------------------
    // Branches: mError nonzero (nothing), mError zero with mConnected zero (nothing), both clear
    // (type-3 command-2 packet and the +0x54 sequence increment including 0xffff_ffff wrap).

    #[test]
    fn c_game_comm_send_resync_boundary() {
        run_calls(a_c_game_comm_send_resync, 0x0025_8c00, 96, &|c, r, seed| {
            fill(c, r, OBJ, 0x100 / 4);
            let error = if seed % 4 == 0 { r.next_u32() | 1 } else { 0 };
            let connected = if seed % 3 == 0 { 0 } else { r.next_u32() | 1 };
            let sequence = match (seed / 4) % 4 {
                0 => 0xffff_ffff,
                1 => 0x7fff_ffff,
                2 => 0,
                _ => r.next_u32(),
            };
            put32(c, OBJ + C_ERROR, error);
            put32(c, OBJ + C_CONNECTED, connected);
            put32(c, OBJ + C_RESYNC_SEQUENCE, sequence);
            c.g[A0][0] = sx(OBJ);
        });
    }

    // --- cGameComm_SendString. -----------------------------------------------------------------
    // Branches: mError nonzero, mError zero and mConnected zero (both silent), both clear
    // (strlen then type-1 SendPacket with a3 = len + 1 including 0xffff_ffff wrapping to 0).

    #[test]
    fn c_game_comm_send_string_boundary() {
        run_calls(a_c_game_comm_send_string, 0x0025_8c50, 96, &|c, r, seed| {
            fill(c, r, OBJ, 0x100 / 4);
            let error = if seed % 4 == 0 { r.next_u32() | 1 } else { 0 };
            let connected = if seed % 3 == 0 { 0 } else { r.next_u32() | 1 };
            let len = match (seed / 4) % 5 {
                0 => 0,
                1 => 1,
                2 => 0xffff_ffff,
                3 => 0x7fff_ffff,
                _ => r.next_u32(),
            };
            put32(c, OBJ + C_ERROR, error);
            put32(c, OBJ + C_CONNECTED, connected);
            put32(c, CFG + CFG_STR_LEN, len);
            fill(c, r, TEXT, 0x40 / 4);
            c.g[A0][0] = sx(OBJ);
            c.g[A1][0] = sx(TEXT);
        });
    }

    // --- cGameComm_SendSyncCheck. --------------------------------------------------------------
    // Branches: state 5 (proceed), state 3 with generation 3 (proceed) and 7 (exit), states 4/0/
    // negative (exit); each liveness guard failing in turn (+0x40 zero, +0x4 error set, +0x0
    // disconnected, +0xc desynced) and all clear; ring slot signed division for positive frames
    // from 0 to 12345 and negative frames (-1, -60, INT_MIN, whose negative slot offsets still
    // store and wrap into the object); sent==0 sends command-4 packet and sets sent; sent!=0 with
    // replied==0 (no flags change) and replied!=0 (clears both); negative stored frame exits after
    // the packet; min frame pending (negative) skips compare, min>=0 uses min(min, frame) and
    // compares own/peer rings at that slot (equal leaves +0xc, unequal sets it).

    #[test]
    fn c_game_comm_send_sync_check_boundary() {
        run_calls(
            a_c_game_comm_send_sync_check,
            0x0025_8f20,
            320,
            &|c, r, seed| {
                fill(c, r, OBJ, 0x600 / 4);
                let state = match seed % 10 {
                    0..=4 => RACE_STATE_RACE,
                    5 => RACE_STATE_RECV_SETTINGS,
                    6 => RACE_STATE_RECV_SETTINGS,
                    7 => 4,
                    8 => 0,
                    _ => 0xffff_ffff,
                };
                let generation = if seed % 10 == 5 { 3 } else { 7 };
                put32(c, RACE_OBJ, state);
                put32(c, GAME_MODULE + GAME_MODULE_GENERATION, generation);
                put32(c, GAME_MODULE + GAME_MODULE_RACE_MGR, RACE_OBJ);
                fill(c, r, APP, 0x100 / 4);
                put32(c, APP + APP_GAME_MODULE, GAME_MODULE);
                put32(c, GAME_GP - GP_APP, APP);

                let m = (seed / 10) % 16;
                let guard_fail = match m {
                    0 => 1u32,
                    1 => 2,
                    2 => 4,
                    3 => 8,
                    _ => 0,
                };
                let sync_input = if guard_fail & 1 != 0 {
                    0
                } else {
                    1 + (r.next_u32() & 0xffff)
                };
                let error = if guard_fail & 2 != 0 {
                    1 + (r.next_u32() & 0xff)
                } else {
                    0
                };
                let connected = if guard_fail & 4 != 0 {
                    0
                } else {
                    1 + (r.next_u32() & 0xff)
                };
                let desync = if guard_fail & 8 != 0 {
                    1 + (r.next_u32() & 0xff)
                } else {
                    0
                };
                put32(c, OBJ + C_SYNC_INPUT, sync_input);
                put32(c, OBJ + C_ERROR, error);
                put32(c, OBJ + C_CONNECTED, connected);
                put32(c, OBJ + C_DESYNC, desync);

                let sub = if m >= 4 { m - 4 } else { 0 };
                let frame = if m >= 4 {
                    match sub {
                        0 => 0u32,
                        1 => 60,
                        2 => 3601,
                        3 => 0xffff_ffff,
                        4 => 61,
                        5 => 12345,
                        6 => 0,
                        7 => (-60i32) as u32,
                        8 => 120,
                        9 => 121,
                        10 => 0x8000_0000,
                        _ => 59,
                    }
                } else {
                    r.next_u32()
                };
                let min_frame = if m >= 4 {
                    match sub {
                        0 => 0xffff_ffffu32,
                        1 => 59,
                        2 => 0,
                        3 => 0,
                        4 => 100,
                        5 => 0x7fff,
                        6 => 0x8000_0000,
                        7 => 0,
                        8 => 60,
                        9 => 120,
                        10 => 5,
                        _ => 59,
                    }
                } else {
                    r.next_u32()
                };
                let (sent, replied) = if m >= 4 {
                    match sub {
                        0..=3 => (0u32, r.next_u32()),
                        4 | 5 => (1u32, 0u32),
                        6 | 7 => (1u32, 1 + (r.next_u32() & 0xff)),
                        _ => (0u32, r.next_u32()),
                    }
                } else {
                    (0u32, 0u32)
                };
                let value = match (seed / 160) % 4 {
                    0 => 0,
                    1 => 0xffff_ffff,
                    2 => r.next_u32() | 1,
                    _ => r.next_u32(),
                };
                put32(c, OBJ + C_AI_TICK, 0xdead_0000);
                put32(c, OBJ + C_AI_TICK, frame);
                put32(c, OBJ + C_MIN_CHECK_FRAME, min_frame);
                put32(c, OBJ + C_CHECKSUM_SENT, sent);
                put32(c, OBJ + C_CHECKSUM_RECEIVED, replied);

                let frame_i = frame as i32;
                if frame_i >= 0 {
                    let q1 = frame_i / (CHECKSUM_RING as i32);
                    let frame_slot = (q1 % CHECKSUM_RING as i32) as u32;
                    let min_i = min_frame as i32;
                    if min_i >= 0 {
                        let v1 = if min_i < frame_i { min_i } else { frame_i };
                        let q = v1 / CHECKSUM_RING as i32;
                        let comp_slot = (q % CHECKSUM_RING as i32) as u32;
                        let final_own = if comp_slot == frame_slot {
                            value
                        } else {
                            c.bus.read32(OBJ + C_CHECKSUM_BUFFER + 4 * comp_slot)
                        };
                        let peer = if (seed / 10) % 2 == 0 {
                            final_own
                        } else {
                            final_own ^ 0x40
                        };
                        put32(c, OBJ + C_PEER_CHECKSUM_BUFFER + 4 * comp_slot, peer);
                    }
                }
                c.g[A0][0] = sx(OBJ);
                c.g[A1][0] = sx(frame);
                c.g[A2][0] = sx(value);
                c.g[A3][0] = 0;
            },
        );
    }

    // --- cGameComm_UpdateWaitPopup. ------------------------------------------------------------
    // Branches (random per seed, mode forced by `seed % 5` over 0, 1, 2, 3, -1): the show-wait
    // flag clearing the result; no UI (return); UI state not found (return); peer-paused or
    // waiting text key; mode 0: local pause (nothing), peer paused with race kind below 6 and
    // not (show 1), kind above and engine NIS list 2 (nothing) or not (show 1), no peer with
    // show-wait (show 2) or not; mode 1: screen generation 2 with engine NIS list 2 (hide), no peer
    // (hide), peer with local pause (hide) or without (nothing); mode 2: local pause (hide),
    // peer (show 1), no show-wait (hide), grace <= 0 (nothing) or > 0 (hide); other modes (hide).
    // The shown text is journaled by the popup fake (sum and length); texts of 0, 1, 5 and 60
    // units. The old body's `StrHash`s and `USTR_COPY` are Rust on the typed side: dropped.

    const POPUP_STATE: u32 = DATA + 0x25200;
    const POPUP_STATE_VT: u32 = DATA + 0x25300;
    const ENGINE: u32 = DATA + 0x26000;
    const UI_OBJ: u32 = DATA + 0x25100;
    const TEXT_PROVIDER: u32 = DATA + 0x25400;
    const TEXT_PROVIDER_VT: u32 = DATA + 0x25500;
    const WAIT_TARGET: u32 = 0x0025_8c00;
    const RESOLVE_TARGET: u32 = 0x0025_8c50;
    const KEY_STRINGS: [(u32, &[u8]); 3] = [
        (0x004a_2ef0, b"WaitPopup\0"),
        (0x0048_05d8, b"PEER_PAUSED_TEXT\0"),
        (0x0048_05f8, b"WAITING_FOR_PLAYERS\0"),
    ];

    fn update_wait_popup_fixture(c: &mut Cpu, seed: u32) {
        let mut r = start(c, seed, 0x0025_8cb0);
        fill(c, &mut r, OBJ, 0x400 / 4);
        for (at, bytes) in KEY_STRINGS {
            for (i, b) in bytes.iter().enumerate() {
                c.sb(at + i as u32, *b as u64);
            }
        }
        let mut pick = |n: u32| r.next_u32() % n;
        let mode = [0u32, 1, 2, 3, 0xffff_ffff][(seed % 5) as usize];
        put32(c, OBJ + C_POPUP_MODE, mode);
        put32(c, OBJ + C_PEER_PAUSED, pick(2));
        put32(c, OBJ + C_LOCAL_PAUSED, pick(2));
        put32(c, OBJ + C_SHOW_WAIT, pick(2));
        put32(c, OBJ + C_POPUP_RESULT, 0xabcd);
        put32(
            c,
            OBJ + C_RESUME_GRACE,
            [0u32, 5, 0xffff_fffe][pick(3) as usize],
        );
        let no_ui = pick(12) == 0;
        let no_state = pick(12) == 0;
        put32(c, GAME_GP - GP_APP, APP);
        put32(
            c,
            GAME_GP - ssx3_game_base::script_engine::GP_SCRIPT_ENGINE,
            ENGINE,
        );
        put32(c, APP + APP_GAME_MODULE, GAME_MODULE);
        put32(c, APP + APP_TEXT_PROVIDER, TEXT_PROVIDER);
        put32(
            c,
            GAME_MODULE + GAME_MODULE_UI,
            if no_ui { 0 } else { UI_OBJ },
        );
        put32(c, GAME_MODULE + GAME_MODULE_RACE_MGR, RACE_OBJ);
        put32(
            c,
            GAME_MODULE + GAME_MODULE_GENERATION,
            [2u32, 3][pick(2) as usize],
        );
        put32(c, RACE_OBJ, [0u32, 4, 5, 6, 9][pick(5) as usize]);
        put32(c, ENGINE + 0x550, [2u32, 0][pick(2) as usize]);
        put32(c, CFG + CFG_STATE, if no_state { 0 } else { POPUP_STATE });
        put32(c, POPUP_STATE + 8, POPUP_STATE_VT);
        let delta = [0u16, 0x10, 0xfff0][pick(3) as usize];
        c.bus.write16(POPUP_STATE_VT + 0xc0, delta);
        put32(c, POPUP_STATE_VT + 0xc4, WAIT_TARGET);
        put32(c, TEXT_PROVIDER + 4, TEXT_PROVIDER_VT);
        c.bus
            .write16(TEXT_PROVIDER_VT + 0x20, [0u16, 8][pick(2) as usize]);
        put32(c, TEXT_PROVIDER_VT + 0x24, RESOLVE_TARGET);
        let units = [0u32, 1, 5, 60][pick(4) as usize];
        for i in 0..units {
            c.bus.write16(TEXT + 2 * i, 0x41 + (i * 7) as u16);
        }
        c.bus.write16(TEXT + 2 * units, 0);
        put32(c, CFG + CFG_TEXT, TEXT);
        c.g[A0][0] = sx(OBJ);
        // The game module and the AI are live; their blocks say something else.
        c.object::<GameModule>(GAME_MODULE);
        c.object::<Ai>(RACE_OBJ);
        let ui_block = c.bus.read32(GAME_MODULE + GAME_MODULE_UI);
        put32(
            c,
            GAME_MODULE + GAME_MODULE_UI,
            if ui_block == 0 { UI_OBJ } else { 0 },
        );
        let generation = c.bus.read32(GAME_MODULE + GAME_MODULE_GENERATION);
        put32(c, GAME_MODULE + GAME_MODULE_GENERATION, 5 - generation);
        let state = c.bus.read32(RACE_OBJ);
        put32(c, RACE_OBJ, if state.wrapping_sub(4) < 2 { 9 } else { 4 });
        // The script engine is live in half the seeds (its bytes then say something else).
        crate::difftest::maybe_stale::<ssx3_game_base::script_engine::ScriptEngine>(
            c, &mut r, ENGINE,
        );
    }

    fn update_wait_popup_map(_c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        match r[0] as u32 {
            0x0031_7670 | 0x0031_7618 | 0x002c_2508 => fakes::Map::Drop(0),
            _ => fakes::Map::Keep,
        }
    }

    #[test]
    fn c_game_comm_update_wait_popup_boundary() {
        let setup = |c: &mut Cpu, seed: u32| {
            update_wait_popup_fixture(c, seed);
            arm(c);
        };
        fakes::boundary_mapped(
            a_c_game_comm_update_wait_popup,
            1500,
            &setup,
            update_wait_popup_map,
            &[],
        );
        // And with each call in turn not coming back.
        fakes::boundary_mapped_unwinding(
            a_c_game_comm_update_wait_popup,
            1500,
            24,
            &setup,
            update_wait_popup_map,
            &[],
        );
    }
}
