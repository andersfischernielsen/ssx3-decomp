//! `tagsunk_7` (dirtysock): `LobbyMan_SendRaceReport` (0x0025fd50).
//!
//! **Held out of `TYPED` under Rule 4.** The typed body below is kept and boundary-tested for the
//! record, but the old register-level body stays installed (the `TYPED` table is empty). The
//! function builds its `'rank'` report in a private `0x800`-byte guest-stack record at `frame+0`:
//! the typed body only writes the initial NUL byte (`sb(frame, 0)`), and the rest of the record is
//! written across ~110 legacy `TagFieldSetDate` (0x003ec7e0), `TagFieldSetString` (0x003ec180)
//! and `TagFieldSetNumber` (0x003ebe40) calls, then that same legacy-written record is passed as
//! `a3` to legacy `LobbyMan_SendRequest` (0x0025b608). That is legacy callee-written scratch passed
//! across calls (the same frontier as `LobbyMan_EditAccount` in `tagsunk`). Exact frontier: the
//! `0x800`-byte report buffer at `frame+0` (`frame` = old `sp` after the `0x900`-byte frame).
//! All other old frame words (`frame+0x800..0x858`) are private typed locals in this body, and
//! the old frame's saved registers are not reproduced.
//!
//! The `LobbyMan` object, `cGameComm` object, the player/character and DNF/score tables, and the
//! queued `online_Event`/list node stay in guest RAM at their real addresses/layouts and are
//! accessed through the named offsets below. Calls to every function outside this file stay
//! `gcall` calls by address (same-unit `LobbyMan_SendRequest` included) so the call logs match
//! the generated twin's. The queued event object is 8 bytes `{0x100, vtable}`; the 12-byte list
//! node is spliced into the head list at `self+0xf0` (`node[0]=head`, `node[4]=head->next`,
//! `*head->next=node`, `head->next=node`), returning the old body's list-head `v0` (unused by
//! the void adapter).
//!
//! Floats: the per-rider stat floats are loaded raw with `lwc1 f12` for `__fixunssfsi`
//! (0x004139f8), and the request timeout is the raw bits `0x41a00000` (20.0f) moved through
//! `mtc1`; no float arithmetic is performed here. Not reproduced on purpose: cycle charges,
//! guest stack frames/register saves, and the unreachable placement-new `node+8 == 0` skip
//! branch (only for pointer `0xfffffff8`). Kernel services: none (all calls are guest functions).

use crate::call::{gcall, Unwound};
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions called by address. --------------------------------------------------------

const BE_LIBRARY_GET_INSTANCE: u32 = 0x0014_dc80;
const BE_LIBRARY_GET_INTERFACE: u32 = 0x0014_dd58;
const BE_NEW_RACE_INT_GET_TRACK: u32 = 0x0014_4be0;
const TAG_FIELD_SET_DATE: u32 = 0x003e_c7e0;
const TAG_FIELD_SET_STRING: u32 = 0x003e_c180;
const TAG_FIELD_SET_NUMBER: u32 = 0x003e_be40;
const FLOAT_TO_UINT: u32 = 0x0041_39f8;
const LOBBY_MAN_SEND_REQUEST: u32 = 0x0025_b608;
const CMEM_ALLOC: u32 = 0x0031_7d70;

// --- Guest data and offsets. -------------------------------------------------------------------

/// `gp - 0x204`: `cGameComm_mGameComm`; `gp - 0x848`: the BE library singleton pointer.
const GP_GAME_COMM: u32 = 0x204;
const GP_BE_LIBRARY: u32 = 0x848;
const BE_INTERFACE_OBJECT: u32 = 0x78;
const BE_INTERFACE_A: u32 = 0xc0;
const IFACE_RSLTSLCK_FLAG: u32 = 0x9c;

/// `0x534b30`: player/character table (`+0x8` swap flag, `+0x328`/`+0x32c` character ids).
const PLAYER_TABLE: u32 = 0x0053_4b30;
const PLAYER_SWAP_FLAG: u32 = PLAYER_TABLE + 0x08;
const PLAYER_CHARACTER_A: u32 = PLAYER_TABLE + 0x328;
const PLAYER_CHARACTER_B: u32 = PLAYER_TABLE + 0x32c;
/// `0x535c12`: the race-event kind byte (`lb`).
const EVENT_KIND_BYTE: u32 = 0x0053_5c12;
/// `rider0`/`rider1` finish tables: DNF flags at `0x5366a8`, score/time at `0x536640`.
const DNF_TABLE: u32 = 0x0053_66a8;
const SCORE_TABLE: u32 = 0x0053_6640;

// `LobbyMan` fields.
const L_STATE: u32 = 0x00;
const L_NAME0: u32 = 0x90;
const L_NAME1: u32 = 0x94;
const L_AUTH: u32 = 0x9c;
const L_DATE: u32 = 0xa0;
const L_EVENT_HEAD: u32 = 0xf0;

// `cGameComm` fields.
const G_DESYNC: u32 = 0x0c;
const G_DIDQUIT0: u32 = 0x10;
const G_DIDQUIT1: u32 = 0x14;
const G_SCOMERR: u32 = 0x18;
const G_CERRSTAT: u32 = 0x1c;
const G_CERRFLGS: u32 = 0x20;
const G_CHEAT0: u32 = 0x24;
const G_CHEAT1: u32 = 0x28;
const G_COMMERR: u32 = 0x30;
const G_TIME_BASE: u32 = 0x34;
const G_QUIT0_END: u32 = 0x38;
const G_QUIT1_END: u32 = 0x3c;
const G_PINGRSLT: u32 = 0x9c;
const G_PLAYER0_FLAG: u32 = 0xa0;
const G_PLAYER1_FLAG: u32 = 0xa4;
const G_STALLCNT: u32 = 0xb4;

// Report tag names (strings in the game image).
const TAG_WHEN: u32 = 0x004a_2f80;
const TAG_REPT: u32 = 0x004a_3278;
const TAG_AUTH: u32 = 0x004a_2f78;
const TAG_COMMERR: u32 = 0x004a_3280;
const TAG_SCOMERR: u32 = 0x004a_3288;
const TAG_PINGRSLT: u32 = 0x0048_0920;
const TAG_STALLCNT: u32 = 0x0048_0930;
const TAG_CERRSTAT: u32 = 0x0048_0940;
const TAG_CERRFLGS: u32 = 0x0048_0950;
const TAG_DIDQUIT0: u32 = 0x0048_0960;
const TAG_DIDQUIT1: u32 = 0x0048_0970;
const TAG_RSLTSLCK: u32 = 0x0048_0980;
const TAG_RACETRA0: u32 = 0x0048_0990;
const TAG_RACEEVE0: u32 = 0x0048_09a0;
const TAG_CHARACTER0: u32 = 0x0048_09b0;
const TAG_RACETIM0: u32 = 0x0048_09c0;
const TAG_SCORE0: u32 = 0x004a_32d8;
const TAG_STATS0_BASE: u32 = 0x0048_09d0;
const TAG_POINTS0: u32 = 0x004a_32e0;
const TAG_FINISH0: u32 = 0x004a_3290;
const TAG_FINISH1: u32 = 0x004a_3298;
const TAG_DNF0: u32 = 0x004a_32a0;
const TAG_DNF1: u32 = 0x004a_32a8;
const TAG_DESYNC: u32 = 0x004a_32b0;
const TAG_NAME0: u32 = 0x004a_32b8;
const TAG_QUIT0: u32 = 0x004a_32c0;
const TAG_CHEAT0: u32 = 0x004a_32c8;
const TAG_DISC0: u32 = 0x004a_32d0;
const TAG_CHARACTER1: u32 = 0x0048_0be0;
const TAG_RACETIM1: u32 = 0x0048_0bf0;
const TAG_STATS1_BASE: u32 = 0x0048_0c00;
const TAG_SCORE1: u32 = 0x004a_32e8;
const TAG_NAME1: u32 = 0x004a_32f0;
const TAG_QUIT1: u32 = 0x004a_32f8;
const TAG_CHEAT1: u32 = 0x004a_3300;
const TAG_DISC1: u32 = 0x004a_3308;
const TAG_POINTS1: u32 = 0x004a_3310;

const REPORT_BUF_SIZE: u32 = 0x800;
const NET_EVENT_TAG: u32 = 0x0048_0488;
const NET_EVENT_NODE_NAME: u32 = 0x0048_04a8;
const NET_EVENT_VTABLE: u32 = 0x0048_12b0;
const EVENT_TAG: u32 = 0x100;
const REQ_RANK: u32 = 0x7261_6e6b;
const SEND_REQUEST_USER: u32 = 0x0026_8ef0;
const TIMEOUT_20_BITS: u32 = 0x41a0_0000;

const STAT_INT_OFFS: [u32; 14] = [
    0x00, 0x04, 0x08, 0x10, 0x14, 0x18, 0x24, 0x28, 0x2c, 0x30, 0x34, 0x38, 0x3c, 0x40,
];
const STAT_FLOAT_OFFS: [u32; 10] = [0x44, 0x48, 0x4c, 0x50, 0x54, 0x58, 0x60, 0x64, 0x68, 0x6c];
const STAT_TAIL_OFFS: [u32; 10] = [0x70, 0x74, 0x78, 0x7c, 0x80, 0x84, 0x90, 0x9c, 0xa4, 0xa8];

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn gp_minus(c: &Cpu, off: u32) -> u32 {
    (c.g[GP][0] as u32).wrapping_sub(off)
}

/// The `end - base` rider delta (`lw(g+end) == 0` stays 0 without reading the base).
fn quit_delta(c: &mut Cpu, gamecomm: u32, end_off: u32) -> u32 {
    let end = rd32(c, gamecomm.wrapping_add(end_off));
    if end == 0 {
        0
    } else {
        let base = rd32(c, gamecomm.wrapping_add(G_TIME_BASE));
        end.wrapping_sub(base)
    }
}

fn set_date(c: &mut Cpu, buf: u32, tag: u32, date: u32) -> R<()> {
    let _ = gcall(c, TAG_FIELD_SET_DATE, [buf, REPORT_BUF_SIZE, tag, date])?;
    Ok(())
}

fn set_string(c: &mut Cpu, buf: u32, tag: u32, text: u32) -> R<()> {
    let _ = gcall(c, TAG_FIELD_SET_STRING, [buf, REPORT_BUF_SIZE, tag, text])?;
    Ok(())
}

fn set_number(c: &mut Cpu, buf: u32, tag: u32, value: u32) -> R<()> {
    let _ = gcall(c, TAG_FIELD_SET_NUMBER, [buf, REPORT_BUF_SIZE, tag, value])?;
    Ok(())
}

/// One rider's stat block: 14 integer fields, 10 raw-float fields converted with
/// `__fixunssfsi`, then 10 tail integer fields (the `+0x9c` field takes `points_tag`).
fn report_rider_stats(c: &mut Cpu, buf: u32, stats: u32, base_tag: u32, points_tag: u32) -> R<()> {
    for (i, &off) in STAT_INT_OFFS.iter().enumerate() {
        let value = rd32(c, stats.wrapping_add(off));
        set_number(c, buf, base_tag.wrapping_add(0x10 * i as u32), value)?;
    }
    for (i, &off) in STAT_FLOAT_OFFS.iter().enumerate() {
        let tag = base_tag.wrapping_add(0x10 * (14 + i) as u32);
        c.lwc1(12, stats.wrapping_add(off));
        let whole = gcall(c, FLOAT_TO_UINT, [])?;
        set_number(c, buf, tag, whole)?;
    }
    for (i, &off) in STAT_TAIL_OFFS.iter().enumerate() {
        let tag = if i == 7 {
            points_tag
        } else if i < 7 {
            base_tag.wrapping_add(0x10 * (24 + i) as u32)
        } else {
            base_tag.wrapping_add(0x10 * (23 + i) as u32)
        };
        let value = rd32(c, stats.wrapping_add(off));
        set_number(c, buf, tag, value)?;
    }
    Ok(())
}

// --- LobbyMan_SendRaceReport. ------------------------------------------------------------------

fn race_report_body(
    c: &mut Cpu,
    buf: u32,
    this: u32,
    auth: u32,
    player0: u32,
    player1: u32,
    stats0: u32,
    stats1: u32,
) -> R<()> {
    let state = rd32(c, this.wrapping_add(L_STATE));
    if state == 0 {
        return Ok(());
    }

    let instance = gcall(c, BE_LIBRARY_GET_INSTANCE, [this, auth, player0, player1])?;
    let interface_b = gcall(c, BE_LIBRARY_GET_INTERFACE, [instance, 0])?;
    let be_lib = rd32(c, gp_minus(c, GP_BE_LIBRARY));
    let be_obj = rd32(c, be_lib.wrapping_add(BE_INTERFACE_OBJECT));
    let _ = gcall(c, BE_LIBRARY_GET_INTERFACE, [be_obj, 7])?;
    let be_lib = rd32(c, gp_minus(c, GP_BE_LIBRARY));
    let interface_a = rd32(c, be_lib.wrapping_add(BE_INTERFACE_A));

    let g = rd32(c, gp_minus(c, GP_GAME_COMM));
    let mut t3 = false;
    let mut t4 = false;
    if rd32(c, g.wrapping_add(G_SCOMERR)) != 0 {
        if rd32(c, g.wrapping_add(G_PINGRSLT)) != 0 {
            t3 = true;
        } else {
            t4 = true;
        }
    }

    let g = rd32(c, gp_minus(c, GP_GAME_COMM));
    let p0_flag = rd32(c, g.wrapping_add(G_PLAYER0_FLAG));
    let p1_flag = rd32(c, g.wrapping_add(G_PLAYER1_FLAG));
    let swapped = rd32(c, PLAYER_SWAP_FLAG) == 0;

    let p_rider0;
    let p_rider1;
    let name_rept;
    let quit0;
    let disc0;
    let quit1;
    let disc1;
    let cheat0;
    let cheat1;
    let character1;
    let didquit0;
    let didquit1;
    let finish0;
    let finish1;
    let stats_r0;
    let stats_r1;
    if !swapped {
        p_rider0 = player0;
        p_rider1 = player1;
        name_rept = rd32(c, this.wrapping_add(L_NAME0));
        quit0 = if p0_flag != 0 {
            0
        } else {
            quit_delta(c, g, G_QUIT0_END)
        };
        disc0 = if t4 { quit_delta(c, g, G_QUIT0_END) } else { 0 };
        didquit0 = rd32(c, g.wrapping_add(G_DIDQUIT0)) != 0;
        finish0 = p0_flag != 0;
        character1 = rd32(c, PLAYER_CHARACTER_B);
        cheat0 = rd32(c, g.wrapping_add(G_CHEAT0));
        quit1 = if p1_flag != 0 {
            0
        } else {
            quit_delta(c, g, G_QUIT1_END)
        };
        disc1 = if t3 { quit_delta(c, g, G_QUIT1_END) } else { 0 };
        finish1 = p1_flag != 0;
        didquit1 = rd32(c, g.wrapping_add(G_DIDQUIT1)) != 0;
        cheat1 = rd32(c, g.wrapping_add(G_CHEAT1));
        stats_r0 = stats0;
        stats_r1 = stats1;
    } else {
        p_rider0 = player1;
        p_rider1 = player0;
        name_rept = rd32(c, this.wrapping_add(L_NAME1));
        quit0 = if p1_flag != 0 {
            0
        } else {
            quit_delta(c, g, G_QUIT1_END)
        };
        disc0 = if t3 { quit_delta(c, g, G_QUIT1_END) } else { 0 };
        didquit0 = rd32(c, g.wrapping_add(G_DIDQUIT1)) != 0;
        finish0 = p1_flag != 0;
        character1 = rd32(c, PLAYER_CHARACTER_A);
        cheat0 = rd32(c, g.wrapping_add(G_CHEAT1));
        quit1 = if p0_flag != 0 {
            0
        } else {
            quit_delta(c, g, G_QUIT0_END)
        };
        disc1 = if t4 { quit_delta(c, g, G_QUIT0_END) } else { 0 };
        finish1 = p0_flag != 0;
        didquit1 = rd32(c, g.wrapping_add(G_DIDQUIT0)) != 0;
        cheat1 = rd32(c, g.wrapping_add(G_CHEAT0));
        stats_r0 = stats1;
        stats_r1 = stats0;
    }

    let date = rd32(c, this.wrapping_add(L_DATE));
    c.sb(buf, 0);
    set_date(c, buf, TAG_WHEN, date)?;
    set_string(c, buf, TAG_REPT, name_rept)?;
    if auth != 0 {
        let auth_text = rd32(c, this.wrapping_add(L_AUTH));
        set_string(c, buf, TAG_AUTH, auth_text)?;
    }

    let slot0_off = p_rider0.wrapping_shl(2);
    let slot1_off = p_rider1.wrapping_shl(2);

    let g = rd32(c, gp_minus(c, GP_GAME_COMM));
    let v = rd32(c, g.wrapping_add(G_COMMERR));
    set_number(c, buf, TAG_COMMERR, v)?;
    let g = rd32(c, gp_minus(c, GP_GAME_COMM));
    let v = rd32(c, g.wrapping_add(G_SCOMERR));
    set_number(c, buf, TAG_SCOMERR, v)?;
    let g = rd32(c, gp_minus(c, GP_GAME_COMM));
    let v = rd32(c, g.wrapping_add(G_PINGRSLT));
    set_number(c, buf, TAG_PINGRSLT, v)?;
    let g = rd32(c, gp_minus(c, GP_GAME_COMM));
    let v = rd32(c, g.wrapping_add(G_STALLCNT));
    set_number(c, buf, TAG_STALLCNT, v)?;
    let g = rd32(c, gp_minus(c, GP_GAME_COMM));
    let v = rd32(c, g.wrapping_add(G_CERRSTAT));
    set_number(c, buf, TAG_CERRSTAT, v)?;
    let g = rd32(c, gp_minus(c, GP_GAME_COMM));
    let v = rd32(c, g.wrapping_add(G_CERRFLGS));
    set_number(c, buf, TAG_CERRFLGS, v)?;
    set_number(c, buf, TAG_DIDQUIT0, didquit0 as u32)?;
    set_number(c, buf, TAG_DIDQUIT1, didquit1 as u32)?;
    set_number(c, buf, TAG_FINISH0, finish0 as u32)?;
    set_number(c, buf, TAG_FINISH1, finish1 as u32)?;

    let dnf0 = rd32(c, DNF_TABLE.wrapping_add(slot0_off));
    set_number(c, buf, TAG_DNF0, if dnf0 != 0 { 1 } else { 0 })?;
    let dnf1 = rd32(c, DNF_TABLE.wrapping_add(slot1_off));
    set_number(c, buf, TAG_DNF1, if dnf1 != 0 { 1 } else { 0 })?;
    let slock = rd32(c, interface_a.wrapping_add(IFACE_RSLTSLCK_FLAG));
    set_number(c, buf, TAG_RSLTSLCK, if slock != 0 { 1 } else { 0 })?;

    let track = gcall(c, BE_NEW_RACE_INT_GET_TRACK, [interface_b])?;
    set_number(c, buf, TAG_RACETRA0, track)?;
    let track_off = track.wrapping_sub(0x0e);
    let in_range = track_off < 3;
    let kind = c.lb(EVENT_KIND_BYTE) as u32;
    let event_flag = if !in_range {
        kind
    } else if kind != 4 {
        1
    } else {
        0
    };

    set_number(c, buf, TAG_RACEEVE0, event_flag)?;
    let g = rd32(c, gp_minus(c, GP_GAME_COMM));
    let v = rd32(c, g.wrapping_add(G_DESYNC));
    set_number(c, buf, TAG_DESYNC, v)?;
    let name0 = rd32(c, this.wrapping_add(L_NAME0));
    set_string(c, buf, TAG_NAME0, name0)?;
    set_number(c, buf, TAG_QUIT0, quit0)?;
    set_number(c, buf, TAG_CHEAT0, cheat0)?;
    set_number(c, buf, TAG_DISC0, disc0)?;
    let character0 = rd32(c, PLAYER_CHARACTER_A);
    set_number(c, buf, TAG_CHARACTER0, character0)?;

    let score0 = rd32(c, SCORE_TABLE.wrapping_add(slot0_off));
    if event_flag != 0 {
        set_number(c, buf, TAG_SCORE0, score0)?;
    } else {
        set_number(c, buf, TAG_RACETIM0, score0)?;
    }
    report_rider_stats(c, buf, stats_r0, TAG_STATS0_BASE, TAG_POINTS0)?;

    set_number(c, buf, TAG_CHARACTER1, character1)?;
    let score1 = rd32(c, SCORE_TABLE.wrapping_add(slot1_off));
    if event_flag != 0 {
        set_number(c, buf, TAG_SCORE1, score1)?;
    } else {
        set_number(c, buf, TAG_RACETIM1, score1)?;
    }
    let name1 = rd32(c, this.wrapping_add(L_NAME1));
    set_string(c, buf, TAG_NAME1, name1)?;
    set_number(c, buf, TAG_QUIT1, quit1)?;
    set_number(c, buf, TAG_CHEAT1, cheat1)?;
    set_number(c, buf, TAG_DISC1, disc1)?;
    report_rider_stats(c, buf, stats_r1, TAG_STATS1_BASE, TAG_POINTS1)?;

    c.f[12] = TIMEOUT_20_BITS;
    let state_now = rd32(c, this.wrapping_add(L_STATE));
    let _ = gcall(
        c,
        LOBBY_MAN_SEND_REQUEST,
        [this, state_now, REQ_RANK, buf, SEND_REQUEST_USER],
    )?;

    let event = gcall(c, CMEM_ALLOC, [8, NET_EVENT_TAG, 0x2000_0000, 0])?;
    let head = rd32(c, this.wrapping_add(L_EVENT_HEAD));
    c.sw(event, EVENT_TAG as u64);
    c.sw(event.wrapping_add(4), NET_EVENT_VTABLE as u64);
    let node = gcall(c, CMEM_ALLOC, [0x0c, NET_EVENT_NODE_NAME, 0x2000_0000, 0])?;
    let probe = node.wrapping_add(8);
    if probe != 0 {
        c.sw(probe, event as u64);
    }
    c.sw(node, head as u64);
    let next = rd32(c, head.wrapping_add(4));
    c.sw(node.wrapping_add(4), next as u64);
    let tail = rd32(c, head.wrapping_add(4));
    c.sw(tail, node as u64);
    c.sw(head.wrapping_add(4), node as u64);
    Ok(())
}

/// `void LobbyMan_SendRaceReport(LobbyMan* self, int auth, int player0, int player1,
/// void* stats0, void* stats1)` (0x0025fd50). Held under Rule 4: the old body stays installed;
/// this typed body keeps the old `0x900`-byte frame so the legacy-built report record lives at
/// the same `frame+0` address and is passed to the legacy tag setters and `LobbyMan_SendRequest`.
pub fn lobby_man_send_race_report(
    c: &mut Cpu,
    this: u32,
    auth: u32,
    player0: u32,
    player1: u32,
    stats0: u32,
    stats1: u32,
) -> R<()> {
    let stack = c.g[SP][0];
    let frame = (stack as u32).wrapping_sub(0x900);
    c.g[SP][0] = sx(frame);
    let r = race_report_body(c, frame, this, auth, player0, player1, stats0, stats1);
    if r.is_ok() {
        c.g[SP][0] = stack;
    }
    r
}

/// Adapter of the held `LobbyMan_SendRaceReport` (Rule 4); used by the boundary test only.
#[cfg(all(test, feature = "ee-reference"))]
fn a_lobby_man_send_race_report(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_man_send_race_report(
        c,
        crate::abi::arg(c, 0),
        crate::abi::arg(c, 1),
        crate::abi::arg(c, 2),
        crate::abi::arg(c, 3),
        crate::abi::arg(c, 4),
        crate::abi::arg(c, 5),
    );
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// The replacements of this unit: (address, adapter, name).
///
/// `LobbyMan_SendRaceReport` (0x0025fd50) is held out under Rule 4 (the legacy-built report
/// record in the private guest frame; see the module header); its old body stays installed.
pub const TYPED: &[(u32, GuestFn, &str)] = &[];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, DATA, GAME_GP};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, T1, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n21/gates.tsv` row `tagsunk_7`).
    const GATE: u32 = DATA + 0x2ab0;
    const MAGIC: u32 = 0x5e21_003c;
    const ENTRY: u32 = 0x0025_fd50;

    // Private fixture/journals: DATA + 0x10000 .. 0x40000.
    const CFG: u32 = DATA + 0x10000; // +0x00: track id returned by BENewRaceInt_GetTrack
    const JOURNAL: u32 = DATA + 0x10100; // +0x00: t0 passed to LobbyMan_SendRequest
    const SELF: u32 = DATA + 0x11000; // LobbyMan object (0x100 bytes)
    const GAMECOMM: u32 = DATA + 0x11200; // cGameComm object (0x100 bytes)
    const BE_GLOBAL: u32 = DATA + 0x11400; // gp-0x848 singleton (+0x78, +0xc0)
    const BE_OBJ: u32 = DATA + 0x11600;
    const IFACE_A: u32 = DATA + 0x11700; // +0x9c RSLTSLCK flag
    const IFACE_B: u32 = DATA + 0x11800;
    const IFACE7: u32 = DATA + 0x11900;
    const INSTANCE: u32 = DATA + 0x11a00;
    const EVENT_OBJ: u32 = DATA + 0x11b00;
    const NODE_OBJ: u32 = DATA + 0x11c00;
    const HEAD: u32 = DATA + 0x11d00; // list head sentinel (+0, +4)
    const STATS0: u32 = DATA + 0x12000; // 0x100-byte stat block
    const STATS1: u32 = DATA + 0x12100;
    const NAME0_STR: u32 = DATA + 0x12200;
    const NAME1_STR: u32 = DATA + 0x12240;
    const AUTH_STR: u32 = DATA + 0x12280;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put8(c: &mut Cpu, a: u32, v: u8) {
        c.bus.write8(a, v);
    }

    fn put_cstr(c: &mut Cpu, a: u32, bytes: &[u8]) {
        for (i, b) in bytes.iter().enumerate() {
            c.bus.write8(a.wrapping_add(i as u32), *b);
        }
        c.bus.write8(a.wrapping_add(bytes.len() as u32), 0);
    }

    fn answer(c: &mut Cpu, v: u64) {
        c.g[V0][0] = v;
        c.pc = c.g[RA][0] as u32;
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    fn fake_get_instance(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_get_instance),
                ssx3_ee::s01::f_0014dc80__generated,
            );
        }
        answer(c, sx(INSTANCE));
    }

    fn fake_get_interface(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_get_interface),
                ssx3_ee::s01::f_0014dd58__generated,
            );
        }
        let slot = c.g[A1][0] as u32;
        let v = if slot == 0 { IFACE_B } else { IFACE7 };
        answer(c, sx(v));
    }

    fn fake_get_track(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_get_track),
                ssx3_ee::s01::f_00144be0__generated,
            );
        }
        let track = c.bus.read32(CFG);
        answer(c, sx(track));
    }

    fn fake_set_date(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_set_date),
                ssx3_ee::s14::f_003ec7e0__generated,
            );
        }
        answer(c, 0);
    }

    fn fake_set_string(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_set_string),
                ssx3_ee::s14::f_003ec180__generated,
            );
        }
        answer(c, 0);
    }

    fn fake_set_number(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_set_number),
                ssx3_ee::s14::f_003ebe40__generated,
            );
        }
        answer(c, 0);
    }

    fn fake_float_to_uint(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_float_to_uint),
                ssx3_ee::s15::f_004139f8__generated,
            );
        }
        let f = f32::from_bits(c.f[12]);
        let v = if f > 0.0 { f as u32 } else { 0 };
        answer(c, sx(v));
    }

    fn fake_send_request(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_send_request),
                ssx3_ee::s06::f_0025b608__generated,
            );
        }
        c.bus.write64(JOURNAL, c.g[T0][0]);
        answer(c, 0);
    }

    fn fake_alloc(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_alloc),
                ssx3_ee::s10::f_00317d70__generated,
            );
        }
        let size = c.g[A0][0] as u32;
        let p = if size == 8 {
            EVENT_OBJ
        } else if size == 0x0c {
            NODE_OBJ
        } else {
            0
        };
        answer(c, sx(p));
    }

    fn arm(c: &mut Cpu) {
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s01::OVERRIDE_0014DC80),
            fake_get_instance,
            prev_cell(fake_get_instance),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s01::OVERRIDE_0014DD58),
            fake_get_interface,
            prev_cell(fake_get_interface),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s01::OVERRIDE_00144BE0),
            fake_get_track,
            prev_cell(fake_get_track),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s14::OVERRIDE_003EC7E0),
            fake_set_date,
            prev_cell(fake_set_date),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s14::OVERRIDE_003EC180),
            fake_set_string,
            prev_cell(fake_set_string),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s14::OVERRIDE_003EBE40),
            fake_set_number,
            prev_cell(fake_set_number),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_004139F8),
            fake_float_to_uint,
            prev_cell(fake_float_to_uint),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s06::OVERRIDE_0025B608),
            fake_send_request,
            prev_cell(fake_send_request),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317D70),
            fake_alloc,
            prev_cell(fake_alloc),
        );
        c.bus.write32(GATE, MAGIC);
    }

    // --- Fixture. ------------------------------------------------------------------------------

    fn setup(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, MAGIC as u64 ^ ENTRY as u64, 0);
        let mode = seed % 6;
        let combo = (seed / 6) % 32;
        let swapped = (combo & 1) == 0;
        let g18 = (combo & 2) != 0;
        let g9c = (combo & 4) != 0;
        let p0_flag = (combo & 8) != 0;
        let p1_flag = (combo & 16) != 0;
        let g38 = (mode & 1) != 0;
        let g3c = (mode & 2) != 0;
        let g10 = (mode & 4) != 0;
        let g14 = ((mode + combo) & 1) != 0;
        let auth = mode >= 3;

        c.pc = ENTRY;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write64(JOURNAL, 0);

        // Real game globals and tables the function reads.
        put32(c, GAME_GP.wrapping_sub(GP_GAME_COMM), GAMECOMM);
        put32(c, GAME_GP.wrapping_sub(GP_BE_LIBRARY), BE_GLOBAL);
        put32(
            c,
            PLAYER_SWAP_FLAG,
            if swapped { 0 } else { r.next_u32() | 1 },
        );
        put32(c, PLAYER_CHARACTER_A, r.next_u32());
        put32(c, PLAYER_CHARACTER_B, r.next_u32());
        let kind: u8 = match mode {
            0 => 4,
            1 => 7,
            2 => 0,
            3 => 1,
            4 => 0x80,
            _ => 4,
        };
        put8(c, EVENT_KIND_BYTE, kind);
        let track = match mode {
            0 | 1 => 14 + (combo % 3),
            2 => 17,
            3 => 17,
            4 => 0,
            _ => 0xffff_fff0,
        };
        put32(c, CFG, track);
        for i in 0..4u32 {
            let on = (((combo >> i) & 1) != 0) ^ ((mode & 1) != 0);
            put32(c, DNF_TABLE + 4 * i, if on { r.next_u32() | 1 } else { 0 });
            put32(c, SCORE_TABLE + 4 * i, r.next_u32());
        }

        // LobbyMan object.
        fill(c, &mut r, SELF, 0x40);
        let state_zero = mode == 5 && combo == 0;
        put32(
            c,
            SELF + L_STATE,
            if state_zero { 0 } else { r.next_u32() | 1 },
        );
        put32(c, SELF + L_NAME0, NAME0_STR);
        put32(c, SELF + L_NAME1, NAME1_STR);
        put32(c, SELF + L_AUTH, AUTH_STR);
        put32(c, SELF + L_DATE, r.next_u32());
        put32(c, SELF + L_EVENT_HEAD, HEAD);

        // cGameComm object.
        fill(c, &mut r, GAMECOMM, 0x40);
        put32(c, GAMECOMM + G_DESYNC, r.next_u32());
        put32(
            c,
            GAMECOMM + G_DIDQUIT0,
            if g10 { r.next_u32() | 1 } else { 0 },
        );
        put32(
            c,
            GAMECOMM + G_DIDQUIT1,
            if g14 { r.next_u32() | 1 } else { 0 },
        );
        put32(
            c,
            GAMECOMM + G_SCOMERR,
            if g18 { r.next_u32() | 1 } else { 0 },
        );
        put32(c, GAMECOMM + G_CERRSTAT, r.next_u32());
        put32(c, GAMECOMM + G_CERRFLGS, r.next_u32());
        put32(c, GAMECOMM + G_CHEAT0, r.next_u32());
        put32(c, GAMECOMM + G_CHEAT1, r.next_u32());
        put32(c, GAMECOMM + G_COMMERR, r.next_u32());
        put32(c, GAMECOMM + G_TIME_BASE, r.next_u32());
        put32(
            c,
            GAMECOMM + G_QUIT0_END,
            if g38 { r.next_u32() | 1 } else { 0 },
        );
        put32(
            c,
            GAMECOMM + G_QUIT1_END,
            if g3c { r.next_u32() | 1 } else { 0 },
        );
        put32(
            c,
            GAMECOMM + G_PINGRSLT,
            if g9c { r.next_u32() | 1 } else { 0 },
        );
        put32(
            c,
            GAMECOMM + G_PLAYER0_FLAG,
            if p0_flag { r.next_u32() | 1 } else { 0 },
        );
        put32(
            c,
            GAMECOMM + G_PLAYER1_FLAG,
            if p1_flag { r.next_u32() | 1 } else { 0 },
        );
        put32(c, GAMECOMM + G_STALLCNT, r.next_u32());

        // BE library singleton and interface objects.
        fill(c, &mut r, BE_GLOBAL, 0x40);
        put32(c, BE_GLOBAL + BE_INTERFACE_OBJECT, BE_OBJ);
        put32(c, BE_GLOBAL + BE_INTERFACE_A, IFACE_A);
        fill(c, &mut r, IFACE_A, 0x40);
        let slock = ((mode + combo) & 1) != 0;
        put32(
            c,
            IFACE_A + IFACE_RSLTSLCK_FLAG,
            if slock { r.next_u32() | 1 } else { 0 },
        );
        fill(c, &mut r, IFACE_B, 0x40);

        // Queued event/list objects.
        fill(c, &mut r, EVENT_OBJ, 0x20);
        fill(c, &mut r, NODE_OBJ, 0x20);
        fill(c, &mut r, HEAD, 0x20);
        put32(c, HEAD + 4, HEAD);

        // Stat blocks and strings.
        fill(c, &mut r, STATS0, 0x40);
        fill(c, &mut r, STATS1, 0x40);
        put_cstr(c, NAME0_STR, b"rider0");
        put_cstr(c, NAME1_STR, b"rider1");
        put_cstr(c, AUTH_STR, b"auth");

        let player0 = r.next_u32() % 4;
        let player1 = r.next_u32() % 4;
        let stats0 = STATS0;
        let stats1 = STATS1;
        let auth_val = if auth { r.next_u32() | 1 } else { 0 };
        c.g[A0][0] = sx(SELF);
        c.g[A1][0] = sx(auth_val);
        c.g[A2][0] = sx(player0);
        c.g[A3][0] = sx(player1);
        c.g[T0][0] = sx(stats0);
        c.g[T1][0] = sx(stats1);

        arm(c);
    }

    // --- Boundary. -----------------------------------------------------------------------------
    // Reached fixture branches (192 seeds = 6 track-kind modes x 32 flag combinations; one seed
    // with `*self == 0` for the early return):
    // - early return `*self == 0`; auth argument 0 vs nonzero;
    // - both player-order branches (`*(0x534b38) == 0` swapped / nonzero);
    // - every combination of gamecomm+0x18 zero/nonzero, +0x9c zero/nonzero (t3/t4),
    //   +0xa0/+0xa4 zero/nonzero (quit/finish flags);
    // - quit/disc delta with end word zero and nonzero across both order branches;
    // - track out of {14,15,16} with kind byte 0/1/negative, track in range (14/15/16) with
    //   kind byte 4 (timing tags) and !=4 (score tags), and negative track sign check;
    // - DNF0/DNF1 table entries zero/nonzero, RSLTSLCK interface flag zero/nonzero;
    // - both `LobbyMan_SendRequest` and both 8/0xc `EA_MemAllocNamed` calls, node/event/list
    //   head writes. Unreachable: placement-new `node+8 == 0` (only for pointer 0xfffffff8).

    #[test]
    fn lobby_man_send_race_report_boundary() {
        fakes::boundary(
            ssx3_ee::s06::f_0025fd50__generated,
            a_lobby_man_send_race_report,
            192,
            &setup,
        );
    }
}
