//! `gamecomm_4` (dirtysock, the in-race online game link, part 4), native
//! (`docs/plans/single-loop.md`, cluster n21, list `list-n21-dirtysock-gamecomm-4`): the race
//! start/end hooks, the quit-race sequence and the quit/resync/string/sync-check packet senders.
//!
//! `cGameComm` stays in guest RAM at its real address and layout, reached through the named C++
//! field offsets below. Calls to every other function stay `gcall` by address (same-file typed
//! functions included) so the call logs match the old twins'. `cGameComm_SendQuit`,
//! `cGameComm_SendResync` and `cGameComm_SendSyncCheck` build their small packet buffer in a
//! scratch frame of the old frame size below `sp` and lend it to their one `SendPacket` call.
//!
//! Held under Rule 4 (old body left installed, not in `TYPED`): `cGameComm_UpdateWaitPopup`
//! (0x00258cb0). Its 0x150-byte frame holds a private 0x100-byte string buffer at `sp+0` written by
//! the legacy `USTR_COPY` (0x002c2508) from the legacy virtual resolve result (`StrHash` 0x00317670
//! plus the vtable slot +0x24), and that buffer is then passed as `a2` to the UI state virtual
//! methods at the show/update/hide call sites (0x00258e3c, 0x00258e78, 0x00258efc) across calls.
//!
//! Floats: none. Not reproduced on purpose: cycle charges, stack frames and saved registers
//! (apart from the packet scratch frames), event back-edge delivery, stale argument lanes of
//! callees that ignore them, and the `v0` leftovers of void functions. Kernel services: none.

use crate::abi::arg;
use crate::call::{gcall, Unwound};
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;
use ssx3_game_base::race::{Ai, GameModule};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const BUDDYMAN_CREATE: u32 = 0x0026_0f80;
const BUDDY_MAN_IS_CONNECTED: u32 = 0x0026_1460;
const BUDDY_MAN_RECONNECT: u32 = 0x0026_13c8;
const LOBBY_MAN_DISCONNECT: u32 = 0x0025_b800;
const BUDDY_MAN_SET_PRESENCE: u32 = 0x0026_2768;
const C_GAME_COMM_SET_STATE: u32 = 0x0025_7038;
const C_GAME_COMM_SEND_QUIT: u32 = 0x0025_8bc8;
const C_GAME_COMM_ON_RACE_END: u32 = 0x0025_8a48;
const C_GAME_COMM_SEND_PACKET: u32 = 0x0025_7e98;
const BE_LIBRARY_GET_INTERFACE: u32 = 0x0014_dd58;
const BE_COPY_PROFILE: u32 = 0x0014_e9c0;
const BE_LIBRARY_GET_INSTANCE: u32 = 0x0014_dc80;
const STRLEN: u32 = 0x0041_6810;

// --- Guest data, tables and offsets. -----------------------------------------------------------

/// Globals relative to `gp`: the app pointer (`gp - 0x848`), the buddy manager (`gp + 0x238`)
/// and the lobby manager (`gp - 0xc8`).
const GP_APP: u32 = 0x848;
const GP_BUDDY_MAN: u32 = 0x238;
const GP_LOBBY_MAN: u32 = 0xc8;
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

/// Run `f` in a scratch frame of `bytes` bytes below `sp`, restoring `sp` on success (an unwind
/// leaves the frame open, as the old body's early return does).
fn with_stack<T>(c: &mut Cpu, bytes: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let stack = c.g[SP][0];
    let base = (stack as u32).wrapping_sub(bytes) & !0xf;
    c.g[SP][0] = sx(base);
    let r = f(c, base);
    if r.is_ok() {
        c.g[SP][0] = stack;
    }
    r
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
            gcall(c, BUDDYMAN_CREATE, [this])?;
        }
        let buddy = rd32(c, gp_off(c, GP_BUDDY_MAN));
        gcall(c, BUDDY_MAN_IS_CONNECTED, [buddy])?;
        let connected = c.g[V0][0] != 0;
        let v0 = rd32(c, gp_off(c, GP_BUDDY_MAN));
        if !connected {
            let buddy = rd32(c, gp_off(c, GP_BUDDY_MAN));
            gcall(c, BUDDY_MAN_RECONNECT, [buddy])?;
        }
        let v0 = if connected {
            v0
        } else {
            rd32(c, gp_off(c, GP_BUDDY_MAN))
        };
        if v0 == 0 {
            let lobby = rd32(c, gp_below(c, GP_LOBBY_MAN));
            gcall(c, LOBBY_MAN_DISCONNECT, [lobby])?;
        }
        let buddy = rd32(c, gp_off(c, GP_BUDDY_MAN));
        if buddy != 0 {
            let lobby = rd32(c, gp_below(c, GP_LOBBY_MAN));
            let sz1 = rd32(c, lobby.wrapping_add(LOBBY_PRESENCE_FIELD));
            gcall(c, BUDDY_MAN_SET_PRESENCE, [buddy, 1, 9, sz1, 0, 0])?;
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
        gcall(c, C_GAME_COMM_SET_STATE, [this, 0xf])?;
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
        gcall(c, BUDDYMAN_CREATE, [this])?;
    }
    let buddy = rd32(c, gp_off(c, GP_BUDDY_MAN));
    gcall(c, BUDDY_MAN_IS_CONNECTED, [buddy])?;
    let connected = c.g[V0][0] != 0;
    let v0 = rd32(c, gp_off(c, GP_BUDDY_MAN));
    if !connected {
        let buddy = rd32(c, gp_off(c, GP_BUDDY_MAN));
        gcall(c, BUDDY_MAN_RECONNECT, [buddy])?;
    }
    let v0 = if connected {
        v0
    } else {
        rd32(c, gp_off(c, GP_BUDDY_MAN))
    };
    if v0 == 0 {
        let lobby = rd32(c, gp_below(c, GP_LOBBY_MAN));
        gcall(c, LOBBY_MAN_DISCONNECT, [lobby])?;
    }
    let buddy = rd32(c, gp_off(c, GP_BUDDY_MAN));
    if buddy != 0 {
        gcall(c, BUDDY_MAN_SET_PRESENCE, [buddy, 1, 0, 0, 0, 0])?;
    }
    gcall(c, C_GAME_COMM_SEND_QUIT, [this])?;
    gcall(c, C_GAME_COMM_ON_RACE_END, [this])?;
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
        with_stack(c, 0x20, |c, local| {
            c.sb(local, 5);
            gcall(c, C_GAME_COMM_SEND_PACKET, [this, 3, local, 0xc])?;
            Ok(())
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
        with_stack(c, 0x20, |c, local| {
            c.sb(local, 2);
            wr32(
                c,
                this.wrapping_add(C_RESYNC_SEQUENCE),
                sequence.wrapping_add(1),
            );
            gcall(c, C_GAME_COMM_SEND_PACKET, [this, 3, local, 0xc])?;
            Ok(())
        })?;
    }
    Ok(())
}

// --- cGameComm_SendString. ---------------------------------------------------------------------

/// `void cGameComm_SendString(cGameComm* self, const char* text)` (0x00258c50): unless closed or
/// disconnected, send a type-1 packet carrying `text` with length `strlen(text) + 1`.
pub fn c_game_comm_send_string(c: &mut Cpu, this: u32, text: u32) -> R<()> {
    if rd32(c, this.wrapping_add(C_ERROR)) == 0 && rd32(c, this) != 0 {
        let len = gcall(c, STRLEN, [text])?;
        gcall(
            c,
            C_GAME_COMM_SEND_PACKET,
            [this, 1, text, len.wrapping_add(1)],
        )?;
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

    let frame_no;
    if rd32(c, this.wrapping_add(C_CHECKSUM_SENT)) == 0 {
        with_stack(c, 0x40, |c, local| {
            c.sw(local.wrapping_add(4), frame as u64);
            c.sw(local.wrapping_add(8), value as u64);
            c.sb(local, 4);
            gcall(c, C_GAME_COMM_SEND_PACKET, [this, 3, local, 0xc])?;
            Ok(())
        })?;
        wr32(c, this.wrapping_add(C_CHECKSUM_SENT), 1);
        frame_no = rd32(c, this.wrapping_add(C_AI_TICK));
    } else {
        if rd32(c, this.wrapping_add(C_CHECKSUM_RECEIVED)) != 0 {
            wr32(c, this.wrapping_add(C_CHECKSUM_RECEIVED), 0);
            wr32(c, this.wrapping_add(C_CHECKSUM_SENT), 0);
        }
        frame_no = rd32(c, this.wrapping_add(C_AI_TICK));
    }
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

// --- Adapters. ---------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_c_game_comm_on_race_start(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_game_comm_on_race_start(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_c_game_comm_on_race_end(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_game_comm_on_race_end(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_c_game_comm_quit_race(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_game_comm_quit_race(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_c_game_comm_send_quit(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_game_comm_send_quit(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_c_game_comm_send_resync(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_game_comm_send_resync(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_c_game_comm_send_string(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_game_comm_send_string(c, arg(c, 0), arg(c, 1));
    done_void(c, ra, r);
}

fn a_c_game_comm_send_sync_check(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_game_comm_send_sync_check(c, arg(c, 0), arg(c, 1), arg(c, 2));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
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
        0x0025_8f20,
        a_c_game_comm_send_sync_check,
        "cGameComm_SendSyncCheck",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA, GAME_GP};
    use crate::ssx3_ee;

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

    const J_SETPRES_T0: u32 = 0x40;
    const J_SETPRES_T1: u32 = 0x48;
    const J_PACKET: u32 = 0x80;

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
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident |$c:ident| $body:expr;)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c, prev_cell($name), ssx3_ee::$shard::$gen);
                    }
                    $body
                }
            )*

            fn arm(c: &mut Cpu) {
                $(hook(std::ptr::addr_of_mut!(ssx3_ee::$shard::$slot), $name, prev_cell($name));)*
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
        old: fn(&mut Cpu),
        typed: fn(&mut Cpu),
        entry: u32,
        seeds: u32,
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        fakes::boundary(old, typed, seeds, &|c, seed| {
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
            ssx3_ee::s06::f_00258988__generated,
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
            ssx3_ee::s06::f_00258a48__generated,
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
        run_calls(
            ssx3_ee::s06::f_00258ae0__generated,
            a_c_game_comm_quit_race,
            0x0025_8ae0,
            256,
            &|c, r, seed| {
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
            },
        );
    }

    // --- cGameComm_SendQuit. -------------------------------------------------------------------
    // Branches: mError nonzero (nothing), mError zero (type-3 command-5 packet, 0xc bytes); the
    // packet bytes are journaled by the SendPacket fake.

    #[test]
    fn c_game_comm_send_quit_boundary() {
        run_calls(
            ssx3_ee::s06::f_00258bc8__generated,
            a_c_game_comm_send_quit,
            0x0025_8bc8,
            64,
            &|c, r, seed| {
                fill(c, r, OBJ, 0x100 / 4);
                let error = if seed % 4 == 0 { r.next_u32() | 1 } else { 0 };
                put32(c, OBJ + C_ERROR, error);
                c.g[A0][0] = sx(OBJ);
            },
        );
    }

    // --- cGameComm_SendResync. -----------------------------------------------------------------
    // Branches: mError nonzero (nothing), mError zero with mConnected zero (nothing), both clear
    // (type-3 command-2 packet and the +0x54 sequence increment including 0xffff_ffff wrap).

    #[test]
    fn c_game_comm_send_resync_boundary() {
        run_calls(
            ssx3_ee::s06::f_00258c00__generated,
            a_c_game_comm_send_resync,
            0x0025_8c00,
            96,
            &|c, r, seed| {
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
            },
        );
    }

    // --- cGameComm_SendString. -----------------------------------------------------------------
    // Branches: mError nonzero, mError zero and mConnected zero (both silent), both clear
    // (strlen then type-1 SendPacket with a3 = len + 1 including 0xffff_ffff wrapping to 0).

    #[test]
    fn c_game_comm_send_string_boundary() {
        run_calls(
            ssx3_ee::s06::f_00258c50__generated,
            a_c_game_comm_send_string,
            0x0025_8c50,
            96,
            &|c, r, seed| {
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
            },
        );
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
            ssx3_ee::s06::f_00258f20__generated,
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
}
