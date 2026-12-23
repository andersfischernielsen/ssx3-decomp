//! The lobby client of `src/dirtysock/` (`LobbyApi_*`) with the NetGame link
//! and utility layers under it (`NetGameLink*`, `NetGameUtil*`) and
//! `ProtoPing*`: hand-written replacements. The reference names no file for
//! them (they sit in the anonymous `seg_2DCAE8`), so this unit is placed by
//! hand, beside `buddyapi.rs`.

use crate::call::call_ptr;
use crate::call::guest;
use crate::call::Frame;
use crate::events::back_edge_unwinds;

use crate::guest::Addr;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[
    (0x003e_6d78, net_game_link_control, "NetGameLinkControl"),
    (0x003e_6ed8, net_game_util_reset, "NetGameUtilReset"),
    (0x003e_7038, net_game_util_status, "NetGameUtilStatus"),
    (0x003e_70b8, net_game_util_stat, "NetGameUtilStat"),
    (0x003e_71b0, net_game_util_withdraw, "NetGameUtilWithdraw"),
    (0x003e_72a0, net_game_util_query, "NetGameUtilQuery"),
    (0x003e_8368, lobby_api_select_list, "LobbyApi_SelectList"),
];

// ---------------------------------------------------------------------------
// Direct-call targets (the generated body's `c.pc = addr; Name(c)` calls).

pub(crate) mod callee {
    pub(crate) use crate::game::dirtysock::buddyapi::callee::{
        DIRTY_RPC_CALL, DIRTY_RPC_INIT_REQUEST, LOBBY_HASH_CREATE, LOBBY_HASH_DESTROY,
        LOBBY_HASH_POP_ANY, LOBBY_LIST_CREATE, LOBBY_LIST_DESTROY, LOBBY_LIST_REMOVE,
        LOBBY_MEM_FREE, PROTO_ARIES_SEND,
    };
    pub(crate) use crate::game::dirtysock::tags::callee::STRCAT;

    // This unit's own functions, called through their slots.
}

/// `lui` page of the tag keys, default strings and short formats this unit
/// reads (`0x4a4860`..`0x4a4900`).
const LOBBY_STRINGS_PAGE: u64 = 0x004a_0000;

/// `lui` page of the static RPC request blocks the link and ping calls pass to
/// `DirtyRpc_InitRequest` (`0x51ee98`..`0x51eee8`).
const RPC_REQUESTS_PAGE: u64 = 0x0052_0000;

// ---------------------------------------------------------------------------
// The `LobbyApi` object. Field names here and parameter names in the port
// docs below are provisional, read from how these functions use them.

/// `+0x00`: the ProtoAries connection (`ProtoAriesCreate`'s result).
#[cfg(test)]
pub(crate) const LOBBY_API_ARIES: u32 = 0x00;

/// `+0x0c`: connection state tag (`'offl'`, `'rdir'`, `'conn'`, `'idle'`,
/// `'auth'`, `'acct'`, `'skey'`, `'term'` seen here) (`?`).
pub(crate) const LOBBY_API_STATE_TAG: u32 = 0x0c;

/// `+0x310`: 8 list slots of 0x14 bytes: `+0` hash, `+4` list, `+8` notify
/// callback, `+0xc` its argument; this is the hash word (`?`).
pub(crate) const LOBBY_API_TABLES: u32 = 0x310;

/// `+0x314`: the list word of slot 0 (`?`).
pub(crate) const LOBBY_API_TABLES2: u32 = 0x314;

/// A list slot's size; slot `i` is at `LOBBY_API_TABLES + i * LOBBY_SLOT_SIZE`.
#[cfg(test)]
pub(crate) const LOBBY_SLOT_SIZE: u32 = 0x14;

// ---------------------------------------------------------------------------
// NetGameLink* (link-object lifecycle and ring-buffer I/O).
//
// Link-object words read by more than one port. The buffers are shared with
// the IOP and accessed through uncached (`0x2000_0000 |`) addresses. Names
// are provisional, inferred from use.

/// `long NetGameLinkControl(NetGameLink* link, long op, long arg)`
/// (0x3e6d78): issue the `gmlk/ctrl` RPC with the link word, `op` and a
/// pointer to `arg`. Returns the reply word the RPC left on the frame.
pub fn net_game_link_control(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 36;
        let frame = Frame::open(c, 0x60);
        frame.save(c, S0, 0x50);
        frame.save(c, S2, 0x30);
        c.g[S0][0] = RPC_REQUESTS_PAGE;
        frame.save(c, S1, 0x40);
        c.g[S2][0] = c.g[A1][0];
        c.sw((c.g[SP][0] as u32).wrapping_add(0x10), c.g[A2][0]);
        c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_sub(0x1128));
        c.g[S1][0] = c.g[A0][0];
        c.g[A1][0] = 0x676d0000;
        c.g[A2][0] = 0x63740000;
        frame.save_ra(c, 0x20);
        c.g[A0][0] = c.g[S0][0];
        c.g[A1][0] = c.g[A1][0] | 0x6c6b;
        c.g[A2][0] = c.g[A2][0] | 0x726c;
        callee::DIRTY_RPC_INIT_REQUEST.call(c, 0x003e_6db8)?;
        c.g[A2][0] = c.lw(c.g[S1][0] as u32);
        c.g[V0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x14));
        c.g[V1][0] = 0x1;
        c.g[A0][0] = c.g[S0][0];
        c.g[A3][0] = c.g[S2][0];
        c.sw((c.g[SP][0] as u32).wrapping_add(0x8), c.g[V0][0]);
        c.sw(c.g[SP][0] as u32, c.g[V1][0]);
        c.g[A1][0] = 0x1;
        c.g[T0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x10));
        c.g[T1][0] = 0x4;
        c.g[T2][0] = 0u64;
        c.g[T3][0] = 0u64;
        callee::DIRTY_RPC_CALL.call(c, 0x003e_6dec)?;
        c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x14));
        frame.restore(c, S0, 0x50);
        frame.restore(c, S1, 0x40);
        frame.restore(c, S2, 0x30);
        frame.restore_ra(c, 0x20);
        frame.close(c);
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// NetGameUtil* (matchmaking RPC wrappers).

/// The body of the `NetGameUtil*` calls that issue `gmut/<tag>` for `ctx` (`a0`)
/// and read no reply; `entry` is the port's address.
fn net_game_util_ctx_rpc(c: &mut Cpu, entry: u32, tag: u32) {
    guest(c, |c| {
        c.cycles += 26;
        let frame = Frame::open(c, 0x40);
        c.g[A1][0] = 0x676d0000;
        frame.save(c, S0, 0x30);
        c.g[A2][0] = u64::from(tag & 0xffff_0000);
        c.g[S0][0] = c.g[A0][0];
        frame.save_ra(c, 0x20);
        c.g[A0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x10));
        c.g[A1][0] = c.g[A1][0] | 0x7574;
        c.g[A2][0] = c.g[A2][0] | u64::from(tag & 0xffff);
        callee::DIRTY_RPC_INIT_REQUEST.call(c, entry + 0x28)?;
        c.g[V1][0] = 0x1;
        c.g[A2][0] = c.g[S0][0];
        c.sw(c.g[SP][0] as u32, c.g[V1][0]);
        c.g[A0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x10));
        c.sw((c.g[SP][0] as u32).wrapping_add(0x8), 0u64);
        c.g[A1][0] = 0x1;
        c.g[A3][0] = 0u64;
        c.g[T0][0] = 0u64;
        c.g[T1][0] = 0u64;
        c.g[T2][0] = 0u64;
        c.g[T3][0] = 0u64;
        callee::DIRTY_RPC_CALL.call(c, entry + 0x58)?;
        frame.restore(c, S0, 0x30);
        frame.restore_ra(c, 0x20);
        frame.close(c);
        Ok(())
    })
}

/// `void NetGameUtilReset(long ctx)` (0x3e6ed8): issue the `gmut/rset`
/// RPC for `ctx`.
pub fn net_game_util_reset(c: &mut Cpu) {
    net_game_util_ctx_rpc(c, 0x003e_6ed8, u32::from_be_bytes(*b"rset"));
}

/// `long NetGameUtilStatus(long ctx, long arg)` (0x3e7038): issue the
/// `gmut/stat` RPC with `ctx` and `arg`. Returns the reply word the RPC left
/// on the frame.
pub fn net_game_util_status(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 31;
        let frame = Frame::open(c, 0x60);
        c.g[A2][0] = 0x73740000;
        frame.save(c, S1, 0x40);
        c.g[A2][0] = c.g[A2][0] | 0x6174;
        frame.save(c, S0, 0x50);
        c.g[S1][0] = c.g[A1][0];
        c.g[S0][0] = c.g[A0][0];
        c.g[A1][0] = 0x676d0000;
        frame.save_ra(c, 0x30);
        c.g[A0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x10));
        c.g[A1][0] = c.g[A1][0] | 0x7574;
        callee::DIRTY_RPC_INIT_REQUEST.call(c, 0x003e_7068)?;
        c.g[V1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x20));
        c.g[V0][0] = 0x1;
        c.g[A2][0] = c.g[S0][0];
        c.g[A3][0] = c.g[S1][0];
        c.sw(c.g[SP][0] as u32, c.g[V0][0]);
        c.g[A0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x10));
        c.sw((c.g[SP][0] as u32).wrapping_add(0x8), c.g[V1][0]);
        c.g[A1][0] = 0x1;
        c.g[T0][0] = 0u64;
        c.g[T1][0] = 0u64;
        c.g[T2][0] = 0u64;
        c.g[T3][0] = 0u64;
        callee::DIRTY_RPC_CALL.call(c, 0x003e_709c)?;
        c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x20));
        frame.restore(c, S0, 0x50);
        frame.restore(c, S1, 0x40);
        frame.restore_ra(c, 0x30);
        frame.close(c);
        Ok(())
    })
}

/// `void NetGameUtilStat(long ctx)` (0x3e70b8): issue the `gmut/stat` RPC
/// for `ctx` (no reply read back).
pub fn net_game_util_stat(c: &mut Cpu) {
    net_game_util_ctx_rpc(c, 0x003e_70b8, u32::from_be_bytes(*b"stat"));
}

/// `void NetGameUtilWithdraw(long ctx)` (0x3e71b0): issue the `gmut/with`
/// RPC for `ctx`.
pub fn net_game_util_withdraw(c: &mut Cpu) {
    net_game_util_ctx_rpc(c, 0x003e_71b0, u32::from_be_bytes(*b"with"));
}

/// `long NetGameUtilQuery(long ctx, const char* name, long a, long b)`
/// (0x3e72a0): issue the `gmut/quer` RPC; a null `name` falls back to the
/// default string. Returns the reply word the RPC left on the frame.
pub fn net_game_util_query(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 11;
        let frame = Frame::open(c, 0x80);
        frame.save(c, S0, 0x70);
        frame.save(c, S1, 0x60);
        c.g[S0][0] = c.g[A1][0];
        frame.save(c, S2, 0x50);
        c.g[S1][0] = c.g[A0][0];
        frame.save(c, S3, 0x40);
        c.g[S2][0] = c.g[A2][0];
        frame.save_ra(c, 0x30);
        let have_name = c.g[S0][0] != 0;
        c.g[S3][0] = c.g[A3][0];
        if !have_name {
            c.cycles += 2;
            c.g[V0][0] = LOBBY_STRINGS_PAGE;
            c.g[S0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x4868));
        }
        c.cycles += 27;
        c.g[A1][0] = 0x676d0000;
        c.g[A2][0] = 0x71750000;
        c.g[A0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x10));
        c.g[A1][0] = c.g[A1][0] | 0x7574;
        c.g[A2][0] = c.g[A2][0] | 0x6572;
        callee::DIRTY_RPC_INIT_REQUEST.call(c, 0x003e_72ec)?;
        c.g[V1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x20));
        c.g[V0][0] = 0x1;
        c.g[A2][0] = c.g[S1][0];
        c.g[T0][0] = c.g[S0][0];
        c.g[T2][0] = c.g[S2][0];
        c.g[T3][0] = c.g[S3][0];
        c.sw(c.g[SP][0] as u32, c.g[V0][0]);
        c.g[A0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x10));
        c.sw((c.g[SP][0] as u32).wrapping_add(0x8), c.g[V1][0]);
        c.g[A1][0] = 0x5;
        c.g[A3][0] = 0u64;
        c.g[T1][0] = 0xffffffffffffffff;
        callee::DIRTY_RPC_CALL.call(c, 0x003e_7320)?;
        c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x20));
        frame.restore(c, S0, 0x70);
        frame.restore(c, S1, 0x60);
        frame.restore(c, S2, 0x50);
        frame.restore(c, S3, 0x40);
        frame.restore_ra(c, 0x30);
        frame.close(c);
        Ok(())
    })
}

/// `void* LobbyApi_SelectList(api, i, select)` (0x3e8368): for slot `i`
/// (0-7; slots 0-2 have names): with `select` set and no hash yet, create
/// its hash and list; with it clear and a hash present, empty and destroy
/// them. After either change, unless the state is `'offl'`, `'rdir'` or
/// `'conn'`, announce a named slot in a `'sele'` packet. Returns the slot's list word, 0 for
/// `i` of 8 or more. A dispatcher: it resumes at every block the original
/// can unwind at.
pub fn lobby_api_select_list(c: &mut Cpu) {
    guest(c, |c| {
        let mut pc: u32 = c.pc;
        loop {
            match pc {
                0x003e_8368 => {
                    c.cycles += 14;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x180));
                    c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x150));
                    c.sq(20, (c.g[SP][0] as u32).wrapping_add(0x130));
                    c.g[S2][0] = c.g[A1][0];
                    c.sq(22, (c.g[SP][0] as u32).wrapping_add(0x110));
                    c.g[S4][0] = c.g[A0][0];
                    c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x170));
                    c.g[S6][0] = c.g[A2][0];
                    c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x160));
                    c.g[V0][0] = (c.g[S2][0] < 0x8u64) as u64;
                    c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x140));
                    c.sq(21, (c.g[SP][0] as u32).wrapping_add(0x120));
                    let in_range = c.g[V0][0] != 0;
                    c.sd((c.g[SP][0] as u32).wrapping_add(0x100), c.g[RA][0]);
                    if in_range {
                        pc = 0x003e_83a8;
                    } else {
                        pc = 0x003e_83a0;
                    }
                    continue;
                }
                0x003e_83a0 => {
                    c.cycles += 2;
                    c.g[V0][0] = 0;
                    pc = 0x003e_8584;
                    continue;
                }
                0x003e_83a8 => {
                    c.cycles += 2;
                    let nonzero = c.g[S2][0] != 0;
                    c.g[V0][0] = 0x2;
                    if nonzero {
                        pc = 0x003e_83c0;
                    } else {
                        pc = 0x003e_83b0;
                    }
                    continue;
                }
                0x003e_83b0 => {
                    c.cycles += 4;
                    c.g[V0][0] = LOBBY_STRINGS_PAGE;
                    c.g[V1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x48b0));
                    c.g[A0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x48b0));
                    pc = 0x003e_83ec;
                    continue;
                }
                0x003e_83c0 => {
                    c.cycles += 2;
                    let not_two = c.g[S2][0] != c.g[V0][0];
                    c.g[V0][0] = 0x1;
                    if not_two {
                        pc = 0x003e_83d8;
                    } else {
                        pc = 0x003e_83c8;
                    }
                    continue;
                }
                0x003e_83c8 => {
                    c.cycles += 4;
                    c.g[V0][0] = LOBBY_STRINGS_PAGE;
                    c.g[V1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x48b8));
                    c.g[A0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x48b8));
                    pc = 0x003e_83ec;
                    continue;
                }
                0x003e_83d8 => {
                    c.cycles += 2;
                    if c.g[S2][0] != c.g[V0][0] {
                        c.sb(c.g[SP][0] as u32, 0u64);
                        pc = 0x003e_8400;
                    } else {
                        pc = 0x003e_83e0;
                    }
                    continue;
                }
                0x003e_83e0 => {
                    c.cycles += 3;
                    c.g[V0][0] = LOBBY_STRINGS_PAGE;
                    c.g[V1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x48c0));
                    c.g[A0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x48c0));
                    pc = 0x003e_83ec;
                    continue;
                }
                0x003e_83ec => {
                    c.cycles += 5;
                    c.g[A1][0] = c.lbu((c.g[V1][0] as u32).wrapping_add(0x6));
                    c.g[V0][0] = c.lhu((c.g[V1][0] as u32).wrapping_add(0x4));
                    c.sw(c.g[SP][0] as u32, c.g[A0][0]);
                    c.sh((c.g[SP][0] as u32).wrapping_add(0x4), c.g[V0][0]);
                    c.sb((c.g[SP][0] as u32).wrapping_add(0x6), c.g[A1][0]);
                    pc = 0x003e_8400;
                    continue;
                }
                0x003e_8400 => {
                    c.cycles += 3;
                    c.g[S3][0] = sx((c.g[S4][0] as u32).wrapping_add(LOBBY_API_TABLES));
                    let deselect = c.g[S6][0] == 0;
                    c.g[S5][0] = sx((c.g[S4][0] as u32).wrapping_add(LOBBY_API_TABLES2));
                    if deselect {
                        pc = 0x003e_84ac;
                    } else {
                        pc = 0x003e_840c;
                    }
                    continue;
                }
                0x003e_840c => {
                    c.cycles += 6;
                    c.g[V0][0] = 0x14;
                    c.mult(0, 17, 18, 2);
                    c.g[S0][0] = sx((c.g[S3][0] as u32).wrapping_add(c.g[S1][0] as u32));
                    c.g[V0][0] = Addr(c.g[S0][0] as u32).lw(c);
                    let exists = c.g[V0][0] != 0;
                    c.g[A0][0] = 0x3e8;
                    if exists {
                        pc = 0x003e_84a4;
                    } else {
                        pc = 0x003e_8424;
                    }
                    continue;
                }
                0x003e_8424 => {
                    c.cycles += 14;
                    c.g[A1][0] = 0x7d0;
                    callee::LOBBY_HASH_CREATE.call(c, 0x003e_842c)?;
                    c.g[A0][0] = 0x64;
                    c.sw(c.g[S0][0] as u32, c.g[V0][0]);
                    c.g[A1][0] = 0x64;
                    c.g[A2][0] = 0;
                    callee::LOBBY_LIST_CREATE.call(c, 0x003e_8440)?;
                    c.g[A0][0] = sx((c.g[S5][0] as u32).wrapping_add(c.g[S1][0] as u32));
                    c.g[V1][0] = 0x6f66_0000;
                    c.sw(c.g[A0][0] as u32, c.g[V0][0]);
                    c.g[V1][0] |= 0x666c;
                    c.g[A0][0] = Addr((c.g[S4][0] as u32).wrapping_add(LOBBY_API_STATE_TAG)).lw(c);
                    let offline = c.g[A0][0] == c.g[V1][0];
                    c.g[V0][0] = 0x7264_0000;
                    if offline {
                        pc = 0x003e_84a4;
                    } else {
                        pc = 0x003e_845c;
                    }
                    continue;
                }
                0x003e_845c => {
                    c.cycles += 3;
                    c.g[V0][0] |= 0x6972;
                    let redir = c.g[A0][0] == c.g[V0][0];
                    c.g[V0][0] = 0x636f_0000;
                    if redir {
                        pc = 0x003e_84a4;
                    } else {
                        pc = 0x003e_8468;
                    }
                    continue;
                }
                0x003e_8468 => {
                    c.cycles += 3;
                    c.g[V0][0] |= 0x6e6e;
                    let conn = c.g[A0][0] == c.g[V0][0];
                    c.g[V0][0] = c.lb(c.g[SP][0] as u32);
                    if conn {
                        pc = 0x003e_84a4;
                    } else {
                        pc = 0x003e_8474;
                    }
                    continue;
                }
                0x003e_8474 => {
                    c.cycles += 2;
                    let unnamed = c.g[V0][0] == 0;
                    c.g[A1][0] = LOBBY_STRINGS_PAGE;
                    if unnamed {
                        pc = 0x003e_84a4;
                    } else {
                        pc = 0x003e_847c;
                    }
                    continue;
                }
                0x003e_847c => {
                    c.cycles += 10;
                    c.g[A0][0] = c.g[SP][0];
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x48c8));
                    call_ptr(c, callee::STRCAT.addr, 0x003e_8488)?;
                    c.g[A1][0] = 0x7365_0000;
                    c.g[A0][0] = Addr(c.g[S4][0] as u32).lw(c);
                    c.g[A1][0] |= 0x6c65;
                    c.g[A2][0] = 0;
                    c.g[A3][0] = c.g[SP][0];
                    c.g[T0][0] = 0xffff_ffff_ffff_ffff;
                    callee::PROTO_ARIES_SEND.call(c, 0x003e_84a4)?;
                    pc = 0x003e_84a4;
                    continue;
                }
                0x003e_84a4 => {
                    c.cycles += 2;
                    let select = c.g[S6][0] != 0;
                    c.g[V1][0] = 0x14;
                    if select {
                        pc = 0x003e_8578;
                    } else {
                        pc = 0x003e_84ac;
                    }
                    continue;
                }
                0x003e_84ac => {
                    c.cycles += 6;
                    c.g[V0][0] = 0x14;
                    c.mult(0, 3, 18, 2);
                    c.g[A0][0] = sx((c.g[S3][0] as u32).wrapping_add(c.g[V1][0] as u32));
                    c.g[V0][0] = Addr(c.g[A0][0] as u32).lw(c);
                    let empty = c.g[V0][0] == 0;
                    c.g[S1][0] = c.g[A0][0];
                    if empty {
                        pc = 0x003e_8574;
                    } else {
                        pc = 0x003e_84c4;
                    }
                    continue;
                }
                0x003e_84c4 => {
                    c.cycles += 2;
                    c.g[S0][0] = sx((c.g[S5][0] as u32).wrapping_add(c.g[V1][0] as u32));
                    pc = 0x003e_84e0;
                    continue;
                }
                0x003e_84cc => {
                    c.cycles += 1;
                    pc = 0x003e_84d0;
                    continue;
                }
                0x003e_84d0 => {
                    c.cycles += 4;
                    c.g[A1][0] = c.g[V0][0];
                    callee::LOBBY_LIST_REMOVE.call(c, 0x003e_84d8)?;
                    c.g[A0][0] = c.g[V0][0];
                    call_ptr(c, callee::LOBBY_MEM_FREE.addr, 0x003e_84e0)?;
                    pc = 0x003e_84e0;
                    continue;
                }
                0x003e_84e0 => {
                    c.cycles += 4;
                    c.g[A0][0] = Addr(c.g[S1][0] as u32).lw(c);
                    callee::LOBBY_HASH_POP_ANY.call(c, 0x003e_84e8)?;
                    if c.g[V0][0] != 0 {
                        c.g[A0][0] = Addr(c.g[S0][0] as u32).lw(c);
                        if back_edge_unwinds(c, 0x003e_84d0) {
                            return Ok(());
                        }
                        pc = 0x003e_84d0;
                    } else {
                        pc = 0x003e_84f0;
                    }
                    continue;
                }
                0x003e_84f0 => {
                    c.cycles += 15;
                    c.g[S0][0] = 0x14;
                    c.mult(0, 16, 18, 16);
                    c.g[S1][0] = sx((c.g[S3][0] as u32).wrapping_add(c.g[S0][0] as u32));
                    c.g[A0][0] = Addr(c.g[S1][0] as u32).lw(c);
                    c.g[S0][0] = sx((c.g[S5][0] as u32).wrapping_add(c.g[S0][0] as u32));
                    callee::LOBBY_HASH_DESTROY.call(c, 0x003e_8508)?;
                    c.sw(c.g[S1][0] as u32, 0u64);
                    c.g[A0][0] = Addr(c.g[S0][0] as u32).lw(c);
                    callee::LOBBY_LIST_DESTROY.call(c, 0x003e_8514)?;
                    c.sw(c.g[S0][0] as u32, 0u64);
                    c.g[V0][0] = 0x6f66_0000;
                    c.g[V0][0] |= 0x666c;
                    c.g[V1][0] = Addr((c.g[S4][0] as u32).wrapping_add(LOBBY_API_STATE_TAG)).lw(c);
                    let offline = c.g[V1][0] == c.g[V0][0];
                    c.g[V0][0] = 0x7264_0000;
                    if offline {
                        pc = 0x003e_8574;
                    } else {
                        pc = 0x003e_852c;
                    }
                    continue;
                }
                0x003e_852c => {
                    c.cycles += 3;
                    c.g[V0][0] |= 0x6972;
                    let redir = c.g[V1][0] == c.g[V0][0];
                    c.g[V0][0] = 0x636f_0000;
                    if redir {
                        pc = 0x003e_8574;
                    } else {
                        pc = 0x003e_8538;
                    }
                    continue;
                }
                0x003e_8538 => {
                    c.cycles += 3;
                    c.g[V0][0] |= 0x6e6e;
                    let conn = c.g[V1][0] == c.g[V0][0];
                    c.g[V0][0] = c.lb(c.g[SP][0] as u32);
                    if conn {
                        pc = 0x003e_8574;
                    } else {
                        pc = 0x003e_8544;
                    }
                    continue;
                }
                0x003e_8544 => {
                    c.cycles += 2;
                    let unnamed = c.g[V0][0] == 0;
                    c.g[A1][0] = LOBBY_STRINGS_PAGE;
                    if unnamed {
                        pc = 0x003e_8574;
                    } else {
                        pc = 0x003e_854c;
                    }
                    continue;
                }
                0x003e_854c => {
                    c.cycles += 10;
                    c.g[A0][0] = c.g[SP][0];
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x48d0));
                    call_ptr(c, callee::STRCAT.addr, 0x003e_8558)?;
                    c.g[A1][0] = 0x7365_0000;
                    c.g[A0][0] = Addr(c.g[S4][0] as u32).lw(c);
                    c.g[A1][0] |= 0x6c65;
                    c.g[A2][0] = 0;
                    c.g[A3][0] = c.g[SP][0];
                    c.g[T0][0] = 0xffff_ffff_ffff_ffff;
                    callee::PROTO_ARIES_SEND.call(c, 0x003e_8574)?;
                    pc = 0x003e_8574;
                    continue;
                }
                0x003e_8574 => {
                    c.cycles += 1;
                    c.g[V1][0] = 0x14;
                    pc = 0x003e_8578;
                    continue;
                }
                0x003e_8578 => {
                    c.cycles += 3;
                    c.mult(0, 2, 18, 3);
                    c.g[V1][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[S5][0] as u32));
                    c.g[V0][0] = Addr(c.g[V1][0] as u32).lw(c);
                    pc = 0x003e_8584;
                    continue;
                }
                0x003e_8584 => {
                    c.cycles += 10;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x170));
                    c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x160));
                    c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x150));
                    c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x140));
                    c.lq(20, (c.g[SP][0] as u32).wrapping_add(0x130));
                    c.lq(21, (c.g[SP][0] as u32).wrapping_add(0x120));
                    c.lq(22, (c.g[SP][0] as u32).wrapping_add(0x110));
                    c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x100));
                    let t = c.g[RA][0] as u32;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x180));
                    c.pc = t;
                    return Ok(());
                }
                _ => {
                    c.jump_out(pc, 0x003e_8368, 0x003e_85ac);
                    return Ok(());
                }
            }
        }
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::difftest::check;
    use crate::difftest::check_lohi;
    use crate::difftest::check_paths;

    use crate::difftest::elf_image;
    use crate::difftest::events::{check_events, driven, schedule, Events};
    use crate::difftest::fakes;
    use crate::difftest::fakes::machine;
    use crate::difftest::Rng;
    use crate::difftest::DATA;
    use ssx3_ee as ee;
    use ssx3_ee_rt::funcs::GuestFn;
    use std::ptr::addr_of_mut;
    use std::sync::atomic::AtomicUsize;

    #[test]
    fn net_game_link_control_matches() {
        check(
            ee::s14::f_003e6d78__generated,
            net_game_link_control,
            24,
            &|c, seed| {
                let mut r = machine(c, seed, 0x3e6d78, 0);
                c.pc = 0x003e_6d78;
                let link = DATA + 0x100;
                for i in 0..8u32 {
                    c.bus.write32(link + 4 * i, r.next_u32() | 0x0606_0606);
                }
                c.bus.write32(link, 0x4444_0000 + seed);
                // The reply word slot on the frame: pre-filled non-zero so
                // a missing load changes RAM.
                c.bus
                    .write32(crate::difftest::SP - 0x60 + 0x14, 0x1234_0000 + seed);
                c.g[A0][0] = link as u64;
                c.g[A1][0] = (0x1000 + seed) as u64;
                c.g[A2][0] = (0x2000 + seed) as u64;
            },
        );
    }

    #[test]
    fn net_game_util_reset_matches() {
        check(
            ee::s14::f_003e6ed8__generated,
            net_game_util_reset,
            16,
            &|c, seed| {
                machine(c, seed, 0x3e6ed8, 0);
                c.pc = 0x003e_6ed8;
                if seed % 2 == 0 {
                    c.bus.write32(DATA + 0x100, 0x8888_0000 + seed);
                    c.g[A0][0] = (DATA + 0x100) as u64;
                } else {
                    c.g[A0][0] = 0;
                }
            },
        );
    }

    #[test]
    fn net_game_util_status_matches() {
        check(
            ee::s14::f_003e7038__generated,
            net_game_util_status,
            24,
            &|c, seed| {
                machine(c, seed, 0x3e7038, 0);
                c.pc = 0x003e_7038;
                c.bus.write32(DATA + 0x100, 0xBBBB_0000 + seed);
                c.g[A0][0] = (DATA + 0x100) as u64;
                c.g[A1][0] = (seed % 5) as u64;
                c.bus
                    .write32(crate::difftest::SP - 0x60 + 0x20, 0x5678_0000 + seed);
            },
        );
    }

    #[test]
    fn net_game_util_stat_matches() {
        check(
            ee::s14::f_003e70b8__generated,
            net_game_util_stat,
            16,
            &|c, seed| {
                machine(c, seed, 0x3e70b8, 0);
                c.pc = 0x003e_70b8;
                if seed % 2 == 0 {
                    c.bus.write32(DATA + 0x100, 0xCCCC_0000 + seed);
                    c.g[A0][0] = (DATA + 0x100) as u64;
                } else {
                    c.g[A0][0] = 0;
                }
            },
        );
    }

    #[test]
    fn net_game_util_withdraw_matches() {
        check(
            ee::s14::f_003e71b0__generated,
            net_game_util_withdraw,
            16,
            &|c, seed| {
                machine(c, seed, 0x3e71b0, 0);
                c.pc = 0x003e_71b0;
                if seed % 2 == 0 {
                    c.bus.write32(DATA + 0x100, 0xEEEE_0000 + seed);
                    c.g[A0][0] = (DATA + 0x100) as u64;
                } else {
                    c.g[A0][0] = 0;
                }
            },
        );
    }

    // Totals: default name 101, given name 99.

    // Totals: default name 107, given name 105.
    #[test]
    fn net_game_util_query_matches() {
        check_paths(
            ee::s14::f_003e72a0__generated,
            net_game_util_query,
            32,
            &[105, 107],
            &|c, seed| {
                machine(c, seed, 0x3e72a0, 0);
                c.pc = 0x003e_72a0;
                c.bus.write32(DATA + 0x100, 0x1212_0000 + seed);
                c.g[A0][0] = (DATA + 0x100) as u64;
                if seed % 2 == 0 {
                    c.g[A1][0] = 0;
                } else {
                    lobby_str(c, DATA + 0x500, b"query-x");
                    c.g[A1][0] = (DATA + 0x500) as u64;
                }
                c.g[A2][0] = (0x5000 + seed / 2 % 0x100) as u64;
                c.g[A3][0] = (0x6000 + seed / 4 % 0x100) as u64;
                c.bus
                    .write32(crate::difftest::SP - 0x80 + 0x20, 0x789A_0000 + seed);
            },
        );
    }

    // -----------------------------------------------------------------------
    // The lobby fixtures: one `LobbyApi` object, the game's image, and gated
    // fakes for the heap and the tick.

    // Fixture regions (clear of the logging fake's pointers at 0x800000-
    // 0x83fff0 below and its call log at 0x900000 above).
    pub(crate) const LOBBY: u32 = DATA + 0x41_000;

    pub(crate) const LOBBY_BUF: u32 = DATA + 0x42_000;

    pub(crate) const LOBBY_TAB: u32 = DATA + 0x45_000;

    /// The `LobbyApi` object's size in words (the fixtures clear it).
    pub(crate) const LOBBY_WORDS: u32 = 0x180;

    /// The fakes' gate: they are on while it holds [`LOBBY_ALLOC_MAGIC`].
    pub(crate) const LOBBY_ALLOC_CTRL: u32 = DATA + 0x40_000;

    pub(crate) const LOBBY_ALLOC_MAGIC: u32 = 0x10B1_0C01;

    thread_local! {
        /// Re-entries of a hand body at each resume head ([`counted!`]);
        /// `drive`'s own count pools both sides.
        static HAND_RESUMES: std::cell::RefCell<std::collections::BTreeMap<u32, u32>> =
            const { std::cell::RefCell::new(std::collections::BTreeMap::new()) };
    }

    /// Count a hand body's re-entries: every call with `pc` other than the
    /// function's entry is a resume at a loop head.
    pub(crate) fn count_resume(c: &Cpu, entry: u32) {
        if c.pc != entry {
            HAND_RESUMES.with(|r| *r.borrow_mut().entry(c.pc).or_default() += 1);
        }
    }

    /// A hand body wrapped in [`count_resume`].
    macro_rules! counted {
        ($name:ident, $f:path, $entry:expr) => {
            fn $name(c: &mut Cpu) {
                count_resume(c, $entry);
                $f(c);
            }
        };
    }

    /// `check_events`, then require that the hand side itself was re-entered
    /// at each of `heads` (pass a [`counted!`] hand).
    pub(crate) fn check_resumes(
        name: &str,
        generated: GuestFn,
        hand: GuestFn,
        seeds: u32,
        heads: &[u32],
        setup: &dyn Fn(&mut Cpu, u32) -> Events,
    ) {
        HAND_RESUMES.with(|r| r.borrow_mut().clear());
        check_events(generated, hand, seeds, setup);
        let got = HAND_RESUMES.with(|r| std::mem::take(&mut *r.borrow_mut()));
        for h in heads {
            assert!(
                got.get(h).copied().unwrap_or(0) > 0,
                "{name}: the hand side never resumed at {h:#x} ({got:x?})"
            );
        }
    }

    pub(crate) static LOBBY_PREV_NEW: AtomicUsize = AtomicUsize::new(0);

    pub(crate) static LOBBY_PREV_FREE: AtomicUsize = AtomicUsize::new(0);

    /// `operator_new_named` (0x317e30, under `Lobby_MemAlloc`) for the lobby
    /// tests, behind the gate: the logging fake (`fakes::fake`: a pointer from
    /// a hash or the forced result, unwinding at the chosen call).
    pub(crate) fn lobby_fake_new(c: &mut Cpu) {
        if c.bus.read32(LOBBY_ALLOC_CTRL) != LOBBY_ALLOC_MAGIC {
            return fakes::fall_back(c, &LOBBY_PREV_NEW, ee::s10::f_00317e30__generated);
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, 0x0031_7e30, ra);
    }

    /// `EA_MemFree` (0x317e98, under `Lobby_MemFree`) for the lobby tests,
    /// behind the gate: the logging fake.
    pub(crate) fn lobby_fake_free(c: &mut Cpu) {
        if c.bus.read32(LOBBY_ALLOC_CTRL) != LOBBY_ALLOC_MAGIC {
            return fakes::fall_back(c, &LOBBY_PREV_FREE, ee::s10::f_00317e98__generated);
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, 0x0031_7e98, ra);
    }

    pub(crate) fn lobby_install_fakes() {
        fakes::hook(
            addr_of_mut!(ee::s10::OVERRIDE_00317E30),
            lobby_fake_new,
            &LOBBY_PREV_NEW,
        );
        fakes::hook(
            addr_of_mut!(ee::s10::OVERRIDE_00317E98),
            lobby_fake_free,
            &LOBBY_PREV_FREE,
        );
    }

    /// Scrambled machine with the game's image and the gated fakes.
    pub(crate) fn lobby_base(c: &mut Cpu, seed: u32, salt: u64, calls: u32) -> Rng {
        let r = machine(c, seed, salt, calls);
        elf_image(c);
        lobby_install_fakes();
        c.bus.write32(LOBBY_ALLOC_CTRL, LOBBY_ALLOC_MAGIC);
        r
    }

    /// A cleared `LobbyApi` object at [`LOBBY`], in `a0`.
    pub(crate) fn lobby_object(c: &mut Cpu) {
        lobby_zero(c, LOBBY, LOBBY_WORDS);
        c.g[A0][0] = sx(LOBBY);
    }

    pub(crate) fn lobby_zero(c: &mut Cpu, at: u32, words: u32) {
        for i in 0..words {
            c.bus.write32(at + 4 * i, 0);
        }
    }

    /// Write `s` and a terminating NUL at `at`.
    pub(crate) fn lobby_str(c: &mut Cpu, at: u32, s: &[u8]) {
        for (i, b) in s.iter().enumerate() {
            c.bus.write8(at + i as u32, *b);
        }
        c.bus.write8(at + s.len() as u32, 0);
    }

    /// A `Lobby_List` at `a` with `n` entries: `+0x14` visible count,
    /// `+0x18` count, `+0x40` entry array, `+0x38` grow flag, `+0x24`
    /// callback guard (0 skips the sort callback).
    pub(crate) fn make_list(c: &mut Cpu, a: u32, n: u32, array: u32) {
        c.bus.write32(a + 0x8, 0);
        c.bus.write32(a + 0xc, 0);
        c.bus.write32(a + 0x10, 0);
        c.bus.write32(a + 0x14, n);
        c.bus.write32(a + 0x18, n);
        c.bus.write32(a + 0x24, 0);
        c.bus.write32(a + 0x38, 1);
        c.bus.write32(a + 0x3c, 0);
        c.bus.write32(a + 0x40, array);
    }

    /// A `Lobby_Hash` at `a` with one bucket holding `head`: `+0x10`
    /// bucket count 1, `+0x14` buckets, `+0x20` `strcmp` compare.
    pub(crate) fn make_hash(c: &mut Cpu, a: u32, buckets: u32, head: u32, count: u32, free: u32) {
        c.bus.write32(a, count);
        c.bus.write32(a + 4, 0);
        c.bus.write32(a + 0x10, 1);
        c.bus.write32(a + 0x14, buckets);
        c.bus.write32(a + 0x18, 0);
        c.bus.write32(a + 0x1c, free);
        c.bus.write32(a + 0x20, 0x0041_65a8);
        c.bus.write32(buckets, head);
    }

    /// A hash at `hash` (one bucket) holding `n` entries whose values are
    /// listed in the list at `list` (array at `list + 0x80`, entries from
    /// `list + 0x100`), so a pop / remove / free loop drains both.
    pub(crate) fn lobby_hash_list(c: &mut Cpu, hash: u32, list: u32, n: u32) {
        let array = list + 0x80;
        let entry = |i: u32| list + 0x100 + i * 0x40;
        for i in 0..n {
            c.bus
                .write32(entry(i), if i + 1 < n { entry(i + 1) } else { 0 });
            c.bus.write32(entry(i) + 4, 0x1111 * (i + 1));
            c.bus.write32(array + 4 * i, 0x1111 * (i + 1));
        }
        make_hash(
            c,
            hash,
            hash + 0x40,
            if n == 0 { 0 } else { entry(0) },
            n,
            0,
        );
        make_list(c, list, n, array);
    }

    /// `LobbyApi_SelectList`'s fixture: index (seed % 5: out of range, the
    /// three named lists, another), on/off (seed / 5 % 2), connection tag
    /// (seed / 10 % 4: `'offl'`, other, `'rdir'`, `'conn'`: steers the
    /// announce sends), and the slot (seed / 40 % 3: empty, an empty hash and
    /// list, a hash and list of two entries the off path drains).
    pub(crate) fn lobby_select_list_setup(c: &mut Cpu, seed: u32, salt: u64, calls: u32) -> Rng {
        let r = lobby_base(c, seed, salt, calls);
        lobby_object(c);
        let a = LOBBY_BUF + 0x40;
        lobby_zero(c, a, 8);
        c.bus.write32(LOBBY + LOBBY_API_ARIES, a);
        let index = match seed % 5 {
            0 => 8 + seed % 3,
            1 => 0,
            2 => 1,
            3 => 2,
            _ => 3 + seed % 5,
        };
        if index < 8 && seed / 40 % 3 != 0 {
            let (hash, list) = (LOBBY_TAB, LOBBY_TAB + 0x100);
            lobby_hash_list(c, hash, list, 2 * (seed / 40 % 3 - 1));
            c.bus
                .write32(LOBBY + LOBBY_API_TABLES + index * LOBBY_SLOT_SIZE, hash);
            c.bus
                .write32(LOBBY + LOBBY_API_TABLES2 + index * LOBBY_SLOT_SIZE, list);
        }
        c.bus.write32(
            LOBBY + LOBBY_API_STATE_TAG,
            [0x6f66_666c, 0x1234_5678, 0x7264_6972, 0x636f_6e6e][(seed / 10 % 4) as usize],
        );
        c.g[A0][0] = sx(LOBBY);
        c.g[A1][0] = index as u64;
        c.g[A2][0] = (seed / 5 % 2) as u64;
        c.pc = 0x003e_8368;
        r
    }

    #[test]
    fn lobby_api_select_list_matches() {
        let setup = |c: &mut Cpu, seed: u32| {
            lobby_select_list_setup(c, seed, 0x3e83_68, 2);
        };
        check_lohi(
            ee::s14::f_003e8368__generated,
            lobby_api_select_list,
            120,
            &setup,
        );
    }

    counted!(select_list_counted, lobby_api_select_list, 0x003e_8368);

    driven!(select_list_gen, ee::s14::f_003e8368__generated);

    driven!(select_list_hand, select_list_counted);

    /// `LobbyApi_SelectList` for the events test: fixture seed 94 (index 7
    /// switched off, a two-entry slot), the event falling due `k` cycles in.
    pub(crate) fn lobby_select_list_events_setup(c: &mut Cpu, seed: u32, k: u64) -> Events {
        let mut r = lobby_select_list_setup(c, 94, 0x3e83_69, 0);
        let regs = (c.g[A1], c.g[A2]);
        let mode = schedule(c, &mut r, seed, 0x003e_8368);
        (c.g[A1], c.g[A2]) = regs;
        if mode != Events::Off {
            c.next_event = c.cycles + k;
        }
        mode
    }

    /// The drain loop's head 0x3e84d0 takes the first unwind (any delay up
    /// to 137 cycles, as measured: the earlier blocks have no event check).
    #[test]
    fn lobby_api_select_list_events() {
        check_resumes(
            "LobbyApi_SelectList",
            select_list_gen,
            select_list_hand,
            48,
            &[0x003e_84d0],
            &|c, seed| lobby_select_list_events_setup(c, seed, (seed / 3 % 8 * 17) as u64),
        );
    }

    use ssx3_ee_rt::Cpu;
}
