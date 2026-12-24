//! `tagsunk_9` (dirtysock, `src/dirtysock/tagsunk.cpp`), native (cluster n21, list
//! `list-n21-dirtysock-tagsunk-9`): the setup manager's packet-ring destructor, receive-slot
//! drain, character-message builder and character selector.
//!
//! The `cSetupMan` object stays in guest RAM at its real address and layout (`0x130` bytes):
//! state (`+0`), current/cached packet (`+4`), receive ring tail/head/slots (`+8`/`+0xc`/`+0x10`),
//! send ring tail/head/slots (`+0x90`/`+0x94`/`+0x98`), channel index (`+0x120`), host flag
//! (`+0x124`) and stats flag (`+0x128`). Fields are reached through the named offsets below.
//! Calls to every other function stay `call_ptr` calls by address (same-unit `cSetupMan_*`
//! included), passing every argument lane the old body forwards (whole 64-bit lanes for
//! forwarded pointers/results).
//!
//! Resumable dispatchers: `cSetupMan_dtor` (resume heads `0x264178` receive ring, `0x264208` send
//! ring) and `cSetupMan_ReceivePackets` (resume head `0x264a80`) keep the old frame sizes and
//! callee-saved-register interface at their event back edges, so a re-entering trampoline finds
//! the same state; the adapters accept the old head PCs and hand other PCs to `jump_out`.
//!
//! `cSetupMan_SendCharacterMsg` fills its 0x14-byte character message itself (event, rider,
//! state, seven stat bytes) in a scratch frame of the old 0x60 size and lends it to its single
//! `cSetupMan_SendPacket` call (typed-filled buffer, accepted).
//!
//! `cSetupMan_Update` (0x002642b8) is native: the popped message is a Rust value
//! ([`SetupMsg`], parsed from the owned `cSetupMan_PopPacket` core
//! `tagsunk_4::c_setup_man_pop_packet_value`), the dispatch is a `route` table, and the kind-0x10
//! peer record is built in Rust and stored into the lobby manager (`+0xcc..+0xe0`, its unwritten
//! words zero where the old body copied stale stack). Guest memory is lent only at real ABI
//! boundaries, in one `0x80`-byte frame of the old size: the `{0xf, 0, 0}` ready record for
//! `cSetupMan_SendPacket` (at `+0` before the pop, at `+0x20` for the reply) and the message
//! itself, whose name bytes (`+0xc`) the host select / client message 0 handlers read through
//! the pointer they are given. Where the old body sent or copied uninitialised stack words (the
//! tail of those records) the typed code sends zeros; a message shorter than 0x10 payload bytes
//! reads zeros past its end.
//!
//! `cSetupMan_SendPacket` (0x00264be8) builds its packet (header, length, payload) in a
//! `0x130`-byte scratch frame of the old size from Rust: the payload copy is a native byte copy,
//! and the frame is lent to `cCommSystem_ChannelSend` (accepted lend). The second copy, into the
//! allocated ring slot, is native too.
//!
//! Floats: none. Not reproduced on purpose: cycle charges, guest stack frames and saved
//! registers (apart from the resumable frames and the character-message scratch), event
//! back-edge delivery timing (native code charges no cycles; the 60 Hz boundary fixtures never
//! make an event due), and stale argument registers for callees that ignore them. Kernel
//! services: none.

use crate::abi::arg64;
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::events::{back_edge_unwinds, deliver_event_here, event_due};
use crate::tagsunk_4::c_setup_man_pop_packet_value;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const SETUP_MAN_FREE_PACKET: u32 = 0x0026_4990;
const SETUP_MAN_ALLOC_PACKET: u32 = 0x0026_4960;
const SETUP_MAN_SEND_PACKET: u32 = 0x0026_4be8;
const SETUP_MAN_FLUSH_SEND_QUEUE: u32 = 0x0026_4b20;
const SETUP_MAN_RECEIVE_PACKETS: u32 = 0x0026_4a58;
const COMM_SYSTEM_CHANNEL_SEND: u32 = 0x0025_5e00;
const SETUP_MAN_SEND_CHARACTER_MSG: u32 = 0x0026_4e50;
const SETUP_MAN_SET_LOCAL_CHARACTER: u32 = 0x0026_4cf0;
const COMM_SYSTEM_CHANNEL_RECV: u32 = 0x0025_5dc0;
const BUILTIN_DELETE: u32 = 0x0031_7e50;
const BE_LIBRARY_GET_INSTANCE: u32 = 0x0014_dc80;
const BE_LIBRARY_GET_INTERFACE: u32 = 0x0014_dd58;
const BE_CHAR_ATTRIB_1: u32 = 0x0014_8bc8;
const BE_CHAR_ATTRIB_2: u32 = 0x0014_8c68;
const BE_CHAR_ATTRIB_3: u32 = 0x0014_8b78;
const BE_CHAR_ATTRIB_4: u32 = 0x0014_8cb8;
const BE_CHAR_ATTRIB_5: u32 = 0x0014_8d58;
const BE_CHAR_ATTRIB_6: u32 = 0x0014_8d08;
const BE_CHAR_ATTRIB_7: u32 = 0x0014_8c18;

// --- Guest state and offsets. ------------------------------------------------------------------

/// `gp`-relative globals: `gp-0x238` comm system, `gp-0x848` BE library/app pointer.
const GP_COMM_SYSTEM: u32 = 0x238;
const GP_BE_LIBRARY: u32 = 0x848;

// `cSetupMan` fields.
const SETUP_STATE: u32 = 0x00;
const SETUP_CUR_PACKET: u32 = 0x04;
const SETUP_RECV_TAIL: u32 = 0x08;
const SETUP_RECV_HEAD: u32 = 0x0c;
const SETUP_RECV_SLOTS: u32 = 0x10;
const SETUP_SEND_TAIL: u32 = 0x90;
const SETUP_SEND_HEAD: u32 = 0x94;
const SETUP_SEND_SLOTS: u32 = 0x98;
const SETUP_CHANNEL: u32 = 0x120;
const SETUP_HOST_FLAG: u32 = 0x124;
const SETUP_STATS_FLAG: u32 = 0x128;

/// Resume heads and extents of the dispatcher-shaped functions.
const DTOR_ENTRY: u32 = 0x0026_4138;
const DTOR_RECV_HEAD: u32 = 0x0026_4178;
const DTOR_SEND_HEAD: u32 = 0x0026_4208;
const DTOR_END: u32 = 0x0026_42b4;
const DTOR_FRAME: u32 = 0x50;

const RECV_ENTRY: u32 = 0x0026_4a58;
const RECV_HEAD: u32 = 0x0026_4a80;
const RECV_END: u32 = 0x0026_4b20;
const RECV_FRAME: u32 = 0x40;

// `cSetupMan_Update` callees.
const SETUP_MAN_SELECT_CHARACTER: u32 = 0x0026_4f88;
const BUDDY_MAN_CREATE: u32 = 0x0026_0f80;
const BUDDY_MAN_IS_CONNECTED: u32 = 0x0026_1460;
const BUDDY_MAN_RECONNECT: u32 = 0x0026_13c8;
const BUDDY_MAN_HAS_CHALLENGER: u32 = 0x0026_3128;
const BUDDY_MAN_REMOVE_CHALLENGER: u32 = 0x0026_3018;
const LOBBY_MAN_DISCONNECT: u32 = 0x0025_b800;
const LOBBY_MAN_SETUP_EVENT: u32 = 0x0025_f740;
const MEM_ALLOC_NAMED: u32 = 0x0031_7d70;
const BE_GET_PLAYER_CHAR_ID: u32 = 0x0014_7488;

/// `gp`-relative globals of `cSetupMan_Update`: `gp+0x238` buddy manager, `gp-0xc8` lobby manager.
const GP_BUDDY_MAN: u32 = 0x238;
const GP_LOBBY_MAN: u32 = 0xc8;

/// Lobby manager fields: peer name pointer, the peer record and the event list sentinel.
const LOBBY_PEER_NAME: u32 = 0x98;
const LOBBY_PEER_RECORD: u32 = 0xcc;
const LOBBY_PEER_RECORD_WORDS: u32 = 5;
const LOBBY_EVENT_HEAD: u32 = 0xf0;

/// The `NetEvent` message (`{code, vtable}`) and its `StlBlock` list node allocations.
const ALLOC_NAME_EVENT: u32 = 0x0048_0488;
const ALLOC_NAME_NODE: u32 = 0x0048_04a8;
const ALLOC_FLAGS: u32 = 0x2000_0000;
const VT_EVENT: u32 = 0x0048_12b0;
const EVENT_SETUP_FAILED: u32 = 0xf6;

/// `cSetupMan_Update` states and message kinds.
const STATE_RANKED_WAIT: u32 = 5;
const STATE_RANKED_WAIT_HOST: u32 = 10;
const KIND_READY: u32 = 0xf;
const KIND_PEER: u32 = 0x10;
const KIND_ABORT_A: u32 = 0xf8;
const KIND_ABORT_B: u32 = 0xfa;
const UPDATE_FRAME: u32 = 0x80;
const MSG_BYTES: usize = 0x14;

/// The character-message event check head inside the stats loop.
const SEND_CHARACTER_STATS_HEAD: u32 = 0x0026_4eb0;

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

/// The compiler's signed modulo-32 index idiom scaled by 4:
/// `((v >= 0 ? v : v + 0x1f) >> 5) << 5` subtracted from `v`, then shifted left by 2.
#[inline]
fn mod32_shl2(v: u64) -> u32 {
    let lo = v as u32;
    let adj = if (v as i64) >= 0 {
        lo
    } else {
        lo.wrapping_add(0x1f)
    };
    let q = (adj as i32) >> 5;
    let rounded = (q as u32).wrapping_shl(5);
    lo.wrapping_sub(rounded).wrapping_shl(2)
}

// --- cSetupMan_dtor. ---------------------------------------------------------------------------

enum DtorStage {
    RecvCheck,
    RecvHead(u64),
    SendStart,
    SendCheck,
    SendHead(u64),
}

/// `void cSetupMan_dtor(cSetupMan* self, int flags)` (0x264138): free the current packet and
/// every packet in both 32-slot rings (receive ring indices at `+0xc`/`+0x8`, slots at `+0x10`;
/// send ring indices at `+0x94`/`+0x90`, slots at `+0x98`), mark the object destroyed (`+0 = 1`)
/// and, when flags bit 0 is set, delete the object itself. Dispatcher-shaped: re-enters at
/// `0x264178` (receive-ring head) and `0x264208` (send-ring head) after an event unwind.
pub fn c_setup_man_dtor(c: &mut Cpu) -> R<()> {
    let entry_pc = c.pc;
    let (frame, self64, s3) = match entry_pc {
        DTOR_ENTRY => {
            let frame = (c.g[SP][0] as u32).wrapping_sub(DTOR_FRAME);
            c.g[SP][0] = sx(frame);
            c.sq(S0, frame.wrapping_add(0x40));
            c.sq(S1, frame.wrapping_add(0x30));
            c.sq(S2, frame.wrapping_add(0x20));
            c.sq(S3, frame.wrapping_add(0x10));
            c.sd(frame, c.g[RA][0]);
            let self64 = c.g[A0][0];
            let flags = c.g[A1][0];
            c.g[S0][0] = self64;
            c.g[S1][0] = flags;
            let s3 = flags & 1;
            c.g[S3][0] = s3;
            let self_lo = self64 as u32;
            let cur = c.lw(self_lo.wrapping_add(SETUP_CUR_PACKET));
            if cur != 0 {
                let _ = call_full(c, SETUP_MAN_FREE_PACKET, [self64, cur, 0, 0, 0, 0, 0, 0])?;
            }
            (frame, self64, s3)
        }
        DTOR_RECV_HEAD => (c.g[SP][0] as u32, c.g[S0][0], c.g[S3][0]),
        DTOR_SEND_HEAD => (c.g[SP][0] as u32, c.g[S0][0], c.g[S3][0]),
        pc => {
            c.jump_out(pc, DTOR_ENTRY, DTOR_END);
            return Ok(());
        }
    };
    let self_lo = self64 as u32;
    let mut stage = match entry_pc {
        DTOR_RECV_HEAD => DtorStage::RecvHead(c.g[A2][0]),
        DTOR_SEND_HEAD => DtorStage::SendHead(c.g[A2][0]),
        _ => DtorStage::RecvCheck,
    };
    'outer: loop {
        stage = match stage {
            DtorStage::RecvCheck => {
                let head = c.lw(self_lo.wrapping_add(SETUP_RECV_HEAD));
                let tail = c.lw(self_lo.wrapping_add(SETUP_RECV_TAIL));
                if (head as i64) < (tail as i64) {
                    let off = mod32_shl2(head);
                    let slot = self_lo.wrapping_add(off).wrapping_add(SETUP_RECV_SLOTS);
                    let packet = c.lw(slot);
                    if packet != 0 {
                        let h2 = c.lw(self_lo.wrapping_add(SETUP_RECV_HEAD));
                        c.g[A2][0] = h2;
                        if back_edge_unwinds(c, DTOR_RECV_HEAD) {
                            return Err(Unwound);
                        }
                        DtorStage::RecvHead(h2)
                    } else {
                        DtorStage::SendStart
                    }
                } else {
                    DtorStage::SendStart
                }
            }
            DtorStage::RecvHead(h) => {
                let cond = ((-1i64) < (h as i64)) as u64;
                let v0 = if cond != 0 {
                    h
                } else {
                    sx((h as u32).wrapping_add(0x1f))
                };
                let new_head = sx((h as u32).wrapping_add(1));
                let q = sx(((v0 as u32 as i32) >> 5) as u32);
                c.sw(self_lo.wrapping_add(SETUP_RECV_HEAD), new_head);
                let shifted = sx((q as u32) << 5);
                let diff = sx((h as u32).wrapping_sub(shifted as u32));
                let off = sx((diff as u32) << 2);
                let slot = self_lo
                    .wrapping_add(off as u32)
                    .wrapping_add(SETUP_RECV_SLOTS);
                let packet = c.lw(slot);
                let _ = call_full(c, SETUP_MAN_FREE_PACKET, [self64, packet, 0, 0, 0, 0, 0, 0])?;
                DtorStage::RecvCheck
            }
            DtorStage::SendStart => {
                c.g[S2][0] = u64::MAX;
                c.g[S1][0] = sx(self_lo.wrapping_add(SETUP_SEND_SLOTS));
                DtorStage::SendCheck
            }
            DtorStage::SendCheck => {
                let head = c.lw(self_lo.wrapping_add(SETUP_SEND_HEAD));
                let tail = c.lw(self_lo.wrapping_add(SETUP_SEND_TAIL));
                let packet = if (head as i64) < (tail as i64) {
                    let cond = ((c.g[S2][0] as i64) < (head as i64)) as u64;
                    let v0 = if cond != 0 {
                        head
                    } else {
                        sx((head as u32).wrapping_add(0x1f))
                    };
                    let q = sx(((v0 as u32 as i32) >> 5) as u32);
                    let shifted = sx((q as u32) << 5);
                    let diff = sx((head as u32).wrapping_sub(shifted as u32));
                    let off = sx((diff as u32) << 2);
                    let base = c.g[S1][0] as u32;
                    c.lw(base.wrapping_add(off as u32))
                } else {
                    0
                };
                if packet != 0 {
                    let h2 = c.lw(self_lo.wrapping_add(SETUP_SEND_HEAD));
                    c.g[A2][0] = h2;
                    if back_edge_unwinds(c, DTOR_SEND_HEAD) {
                        return Err(Unwound);
                    }
                    DtorStage::SendHead(h2)
                } else {
                    c.g[V0][0] = 1;
                    c.sw(self_lo.wrapping_add(SETUP_STATE), 1);
                    if s3 != 0 {
                        let _ = call_full(c, BUILTIN_DELETE, [self64, 0, 0, 0, 0, 0, 0, 0])?;
                    }
                    break 'outer;
                }
            }
            DtorStage::SendHead(h) => {
                let cond = ((c.g[S2][0] as i64) < (h as i64)) as u64;
                let v0 = if cond != 0 {
                    h
                } else {
                    sx((h as u32).wrapping_add(0x1f))
                };
                let new_head = sx((h as u32).wrapping_add(1));
                let q = sx(((v0 as u32 as i32) >> 5) as u32);
                c.sw(self_lo.wrapping_add(SETUP_SEND_HEAD), new_head);
                let shifted = sx((q as u32) << 5);
                let diff = sx((h as u32).wrapping_sub(shifted as u32));
                let off = sx((diff as u32) << 2);
                let base = c.g[S1][0] as u32;
                let packet = c.lw(base.wrapping_add(off as u32));
                let _ = call_full(c, SETUP_MAN_FREE_PACKET, [self64, packet, 0, 0, 0, 0, 0, 0])?;
                DtorStage::SendCheck
            }
        };
    }
    c.lq(S0, frame.wrapping_add(0x40));
    c.lq(S1, frame.wrapping_add(0x30));
    c.lq(S2, frame.wrapping_add(0x20));
    c.lq(S3, frame.wrapping_add(0x10));
    c.g[RA][0] = c.ld(frame);
    c.g[SP][0] = sx(frame.wrapping_add(DTOR_FRAME));
    Ok(())
}

// --- cSetupMan_ReceivePackets. -----------------------------------------------------------------

enum RecvStage {
    Check,
    Alloc,
    Head(u64),
    Done,
}

/// `void cSetupMan_ReceivePackets(cSetupMan* self)` (0x264a58): drain the receive channel into
/// the 32-slot ring at `+0x10` (tail/head at `+0x8`/`+0xc`, current packet at `+0x4`) until the
/// channel is empty or the ring holds 31 packets; a packet that arrives when the ring is
/// checked is deleted unused. Dispatcher-shaped: re-enters at the loop head `0x264a80` after an
/// event unwind.
pub fn c_setup_man_receive_packets(c: &mut Cpu) -> R<()> {
    let entry_pc = c.pc;
    let (frame, self64) = match entry_pc {
        RECV_ENTRY => {
            let frame = (c.g[SP][0] as u32).wrapping_sub(RECV_FRAME);
            c.g[SP][0] = sx(frame);
            c.sq(S0, frame.wrapping_add(0x30));
            c.sq(S1, frame.wrapping_add(0x20));
            c.sq(S2, frame.wrapping_add(0x10));
            c.sd(frame, c.g[RA][0]);
            let self64 = c.g[A0][0];
            c.g[S0][0] = self64;
            c.g[S1][0] = sx((self64 as u32).wrapping_add(SETUP_RECV_SLOTS));
            c.g[S2][0] = u64::MAX;
            (frame, self64)
        }
        RECV_HEAD => (c.g[SP][0] as u32, c.g[S0][0]),
        pc => {
            c.jump_out(pc, RECV_ENTRY, RECV_END);
            return Ok(());
        }
    };
    let self_lo = self64 as u32;
    let mut stage = match entry_pc {
        RECV_HEAD => RecvStage::Head(c.g[A1][0]),
        _ => RecvStage::Check,
    };
    'outer: loop {
        stage = match stage {
            RecvStage::Check => {
                let cur = c.lw(self_lo.wrapping_add(SETUP_CUR_PACKET));
                if cur != 0 {
                    let tail = c.lw(self_lo.wrapping_add(SETUP_RECV_TAIL));
                    c.g[A1][0] = tail;
                    if back_edge_unwinds(c, RECV_HEAD) {
                        return Err(Unwound);
                    }
                    RecvStage::Head(tail)
                } else {
                    RecvStage::Alloc
                }
            }
            RecvStage::Alloc => {
                let pkt = call_full(c, SETUP_MAN_ALLOC_PACKET, [self64, 0, 0, 0, 0, 0, 0, 0])?;
                let gp = c.g[GP][0] as u32;
                let comm = c.lw(gp.wrapping_sub(GP_COMM_SYSTEM));
                let channel = c.lw(self_lo.wrapping_add(SETUP_CHANNEL));
                c.sw(self_lo.wrapping_add(SETUP_CUR_PACKET), pkt);
                let got = call_full(
                    c,
                    COMM_SYSTEM_CHANNEL_RECV,
                    [comm, channel, pkt, 0xf0, 0, 0, 0, 0],
                )?;
                if got != 0 {
                    let tail = c.lw(self_lo.wrapping_add(SETUP_RECV_TAIL));
                    c.g[A1][0] = tail;
                    if back_edge_unwinds(c, RECV_HEAD) {
                        return Err(Unwound);
                    }
                    RecvStage::Head(tail)
                } else {
                    let cur = c.lw(self_lo.wrapping_add(SETUP_CUR_PACKET));
                    let _ = call_full(c, BUILTIN_DELETE, [cur, 0, 0, 0, 0, 0, 0, 0])?;
                    c.sw(self_lo.wrapping_add(SETUP_CUR_PACKET), 0);
                    RecvStage::Done
                }
            }
            RecvStage::Head(tail) => {
                let head = c.lw(self_lo.wrapping_add(SETUP_RECV_HEAD));
                let diff = sx((tail as u32).wrapping_sub(head as u32));
                let full = !((diff as i64) < 31);
                if full {
                    RecvStage::Done
                } else {
                    let cond = ((c.g[S2][0] as i64) < (tail as i64)) as u64;
                    let v1 = if cond != 0 {
                        tail
                    } else {
                        sx((tail as u32).wrapping_add(0x1f))
                    };
                    let cur_pkt = c.lw(self_lo.wrapping_add(SETUP_CUR_PACKET));
                    let q = sx(((v1 as u32 as i32) >> 5) as u32);
                    let new_tail = sx((tail as u32).wrapping_add(1));
                    let shifted = sx((q as u32) << 5);
                    c.sw(self_lo.wrapping_add(SETUP_RECV_TAIL), new_tail);
                    let rem = sx((tail as u32).wrapping_sub(shifted as u32));
                    let off = sx((rem as u32) << 2);
                    let base = c.g[S1][0] as u32;
                    c.sw(base.wrapping_add(off as u32), cur_pkt);
                    c.sw(self_lo.wrapping_add(SETUP_CUR_PACKET), 0);
                    RecvStage::Check
                }
            }
            RecvStage::Done => {
                c.lq(S0, frame.wrapping_add(0x30));
                c.lq(S1, frame.wrapping_add(0x20));
                c.lq(S2, frame.wrapping_add(0x10));
                c.g[RA][0] = c.ld(frame);
                c.g[SP][0] = sx(frame.wrapping_add(RECV_FRAME));
                break 'outer;
            }
        };
    }
    Ok(())
}

// --- cSetupMan_SendCharacterMsg. ---------------------------------------------------------------

/// `void cSetupMan_SendCharacterMsg(cSetupMan* self, int event, int rider, int state)`
/// (0x264e50): build the 0x14-byte character message (event, rider, state, then seven stat
/// bytes: all `0x28` when the stats flag at `+0x128` is set, else the seven BE character
/// attribute getters) in a scratch frame of the old 0x60 size and post it through
/// `cSetupMan_SendPacket(self, frame, 0x14)`.
pub fn c_setup_man_send_character_msg(
    c: &mut Cpu,
    self_full: u64,
    event: u64,
    rider: u64,
    state: u64,
) -> R<()> {
    let stack = c.g[SP][0];
    let frame = (stack as u32).wrapping_sub(0x60);
    c.g[SP][0] = sx(frame);
    let result = (|| -> R<()> {
        c.sw(frame, event);
        c.sw(frame.wrapping_add(4), rider);
        c.sw(frame.wrapping_add(8), state);
        let self_lo = self_full as u32;
        let instance = call_full(
            c,
            BE_LIBRARY_GET_INSTANCE,
            [self_full, event, rider, state, 0, 0, 0, 0],
        )?;
        let iface = call_full(c, BE_LIBRARY_GET_INTERFACE, [instance, 3, 0, 0, 0, 0, 0, 0])?;
        let gp = c.g[GP][0] as u32;
        let global = c.lw(gp.wrapping_sub(GP_BE_LIBRARY));
        let net = c.lw((global as u32).wrapping_add(0x78));
        let _ = call_full(c, BE_LIBRARY_GET_INTERFACE, [net, 7, 0, 0, 0, 0, 0, 0])?;
        let stats = c.lw(self_lo.wrapping_add(SETUP_STATS_FLAG));
        if stats == 0 {
            const GETTERS: [(u32, u32); 7] = [
                (BE_CHAR_ATTRIB_1, 0xc),
                (BE_CHAR_ATTRIB_2, 0xd),
                (BE_CHAR_ATTRIB_3, 0xe),
                (BE_CHAR_ATTRIB_4, 0xf),
                (BE_CHAR_ATTRIB_5, 0x10),
                (BE_CHAR_ATTRIB_6, 0x11),
                (BE_CHAR_ATTRIB_7, 0x12),
            ];
            for (addr, off) in GETTERS {
                let v = call_full(c, addr, [iface, 0, rider, 0, 0, 0, 0, 0])?;
                c.sb(frame.wrapping_add(off), v);
            }
        } else {
            let mut v1: u64 = 6;
            let mut v0 = frame.wrapping_add(0x12);
            loop {
                c.sb(v0, 0x28);
                v1 = sx((v1 as u32).wrapping_sub(1));
                let more = (v1 as i64) >= 0;
                v0 = v0.wrapping_sub(1);
                if !more {
                    break;
                }
                if event_due(c) {
                    deliver_event_here(c, SEND_CHARACTER_STATS_HEAD);
                }
            }
        }
        let _ = call_full(
            c,
            SETUP_MAN_SEND_PACKET,
            [self_full, sx(frame), 0x14, 0, 0, 0, 0, 0],
        )?;
        Ok(())
    })();
    if result.is_ok() {
        c.g[SP][0] = sx(frame.wrapping_add(0x60));
    }
    result
}

// --- cSetupMan_SelectCharacter. ----------------------------------------------------------------

/// `void cSetupMan_SelectCharacter(cSetupMan* self, int rider)` (0x264f88): unless the state is
/// 12, with the host flag set advance state 1 -> 2, set the local character and send character
/// message 0; with the flag clear send character message 1 with a zero state.
pub fn c_setup_man_select_character(c: &mut Cpu, self_full: u64, rider: u64) -> R<()> {
    let self_lo = self_full as u32;
    let state = c.lw(self_lo);
    if state != 0xc {
        let host = c.lw(self_lo.wrapping_add(SETUP_HOST_FLAG));
        if host == 0 {
            let _ = call_full(
                c,
                SETUP_MAN_SEND_CHARACTER_MSG,
                [self_full, 1, rider, 0, 0, 0, 0, 0],
            )?;
        } else {
            if state == 1 {
                c.sw(self_lo, 2);
            }
            let _ = call_full(
                c,
                SETUP_MAN_SET_LOCAL_CHARACTER,
                [self_full, rider, 0, 0, 0, 0, 0, 0],
            )?;
            let now_state = c.lw(self_lo);
            let _ = call_full(
                c,
                SETUP_MAN_SEND_CHARACTER_MSG,
                [self_full, 0, rider, now_state, 0, 0, 0, 0],
            )?;
        }
    }
    Ok(())
}

/// `int cSetupMan_SendPacket(cSetupMan* self, const void* src, int len)` (0x264be8): flush the
/// send queue, build a packet of type 0 for player 0 holding `len` bytes of `src` and send it on
/// the setup channel; when the channel refuses it, queue a copy of it in the send ring. Returns 1.
pub fn c_setup_man_send_packet(
    c: &mut Cpu,
    this_full: u64,
    src_full: u64,
    len_full: u64,
) -> R<u64> {
    let stack = c.g[SP][0];
    let frame = (stack as u32).wrapping_sub(0x130);
    c.g[SP][0] = sx(frame);
    let result = (|| -> R<u64> {
        let this = this_full as u32;
        call_full(
            c,
            SETUP_MAN_FLUSH_SEND_QUEUE,
            [this_full, src_full, len_full, 0, 0, 0, 0, 0],
        )?;
        let len = len_full as u32;
        let size = len.wrapping_add(4) as u16;
        c.sh(frame.wrapping_add(2), u64::from(size));
        c.sb(frame, 0);
        c.sb(frame.wrapping_add(1), 0);
        copy_bytes(c, frame.wrapping_add(4), src_full as u32, len);
        let gp = c.g[GP][0] as u32;
        let comm = c.lw(gp.wrapping_sub(GP_COMM_SYSTEM));
        let channel = c.lw(this.wrapping_add(SETUP_CHANNEL));
        let sent = call_full(
            c,
            COMM_SYSTEM_CHANNEL_SEND,
            [comm, channel, sx(frame), u64::from(size), 0, 0, 0, 0],
        )?;
        if sent != 0 {
            return Ok(1);
        }
        let packet = call_full(c, SETUP_MAN_ALLOC_PACKET, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
        copy_bytes(c, packet as u32, frame, u32::from(size));
        // The producer index (`+0x90`, the ring's tail) advances; `+0x94` is the consumer's.
        let head = c.lw(this.wrapping_add(SETUP_SEND_TAIL)) as u32;
        c.sw(this.wrapping_add(SETUP_SEND_TAIL), sx(head.wrapping_add(1)));
        // The ring index is the signed remainder, as the old body computes it.
        let slot = (head as i32).wrapping_rem(32);
        let at = this
            .wrapping_add((slot as u32).wrapping_mul(4))
            .wrapping_add(SETUP_SEND_SLOTS);
        c.sw(at, packet);
        Ok(1)
    })();
    if result.is_ok() {
        c.g[SP][0] = stack;
    }
    result
}

/// Copy `len` bytes in guest memory, front to back.
fn copy_bytes(c: &mut Cpu, dst: u32, src: u32, len: u32) {
    for i in 0..len {
        let byte = c.lbu(src.wrapping_add(i));
        c.sb(dst.wrapping_add(i), byte);
    }
}

// --- cSetupMan_Update. -------------------------------------------------------------------------

/// A setup message popped off the read queue: `{kind, a, b, name[8]}` in its first 0x14 payload
/// bytes (zero-filled past a shorter payload).
struct SetupMsg {
    kind: u32,
    a: u32,
    b: u32,
    raw: [u8; MSG_BYTES],
}

impl SetupMsg {
    fn parse(payload: &[u8]) -> SetupMsg {
        let mut raw = [0u8; MSG_BYTES];
        let n = payload.len().min(MSG_BYTES);
        raw[..n].copy_from_slice(&payload[..n]);
        let word = |at: usize| u32::from_le_bytes([raw[at], raw[at + 1], raw[at + 2], raw[at + 3]]);
        SetupMsg {
            kind: word(0),
            a: word(4),
            b: word(8),
            raw,
        }
    }
}

/// A message handler call: the target and its `a1..a3` lanes (`a0` is always the manager).
enum Route {
    Abort,
    Call(u32, [u64; 3]),
}

/// Which handler a message goes to, by role (host or client) and phase (state below 7 or not).
/// `name` is the lane of the pointer to the message's name bytes.
fn route(host: bool, early: bool, msg: &SetupMsg, name: u64) -> Option<Route> {
    let (a, b) = (sx(msg.a), sx(msg.b));
    if msg.kind == KIND_ABORT_A || msg.kind == KIND_ABORT_B {
        return Some(Route::Abort);
    }
    let (target, lanes) = match (host, early, msg.kind) {
        (true, true, 1) => (0x0026_5190, [a, name, 0]),
        (true, true, 3) => (0x0026_5290, [a, 0, 0]),
        (true, true, 5) => (0x0026_5398, [0, 0, 0]),
        (true, false, 7) => (0x0026_9478, [a, 0, 0]),
        (true, false, 9) => (0x0026_9538, [a, b, 0]),
        (true, false, 0xb) => (0x0026_9608, [0, 0, 0]),
        (true, false, 0xd) => (0x0026_96f8, [0, 0, 0]),
        (false, true, 0) => (0x0026_9240, [a, b, name]),
        (false, true, 1) => (0x0026_9008, [a, b, 0]),
        (false, true, 2) => (0x0026_9300, [a, b, 0]),
        (false, true, 3) => (0x0026_90c8, [a, b, 0]),
        (false, true, 4) => (0x0026_93c0, [b, 0, 0]),
        (false, true, 5) => (0x0026_9188, [b, 0, 0]),
        (false, false, 6) => (0x0026_97d0, [a, 0, 0]),
        (false, false, 7) => (0x0026_9890, [a, 0, 0]),
        (false, false, 8) => (0x0026_9948, [a, b, 0]),
        (false, false, 9) => (0x0026_9a18, [a, b, 0]),
        (false, false, 0xa) => (0x0026_9ae0, [a, 0, 0]),
        (false, false, 0xb) => (0x0026_9b90, [a, 0, 0]),
        (false, false, 0xc) => (0x0026_9c40, [a, 0, 0]),
        (false, false, 0xd) => (0x0026_9cf0, [a, 0, 0]),
        _ => return None,
    };
    Some(Route::Call(target, lanes))
}

/// Run `f` in a scratch frame of `bytes` bytes below `sp`, restoring `sp` on normal return.
fn with_stack<T>(c: &mut Cpu, bytes: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let stack = c.g[SP][0];
    let base = (stack as u32).wrapping_sub(bytes);
    c.g[SP][0] = sx(base);
    let r = f(c, base);
    if r.is_ok() {
        c.g[SP][0] = stack;
    }
    r
}

fn rd32(c: &mut Cpu, at: u32) -> u32 {
    c.lw(at) as u32
}

fn gp_minus(c: &Cpu, off: u32) -> u32 {
    (c.g[GP][0] as u32).wrapping_sub(off)
}

fn gp_plus(c: &Cpu, off: u32) -> u32 {
    (c.g[GP][0] as u32).wrapping_add(off)
}

/// `EA_MemAllocNamed(size, name, 0x20000000, 0)`; the low 32-bit pointer.
fn alloc_named(c: &mut Cpu, size: u32, name: u32) -> R<u32> {
    let v = call_full(
        c,
        MEM_ALLOC_NAMED,
        [size.into(), name.into(), ALLOC_FLAGS.into(), 0, 0, 0, 0, 0],
    )?;
    Ok(v as u32)
}

/// The inlined `postMsg(lobbyman, code)`: an 8-byte `{code, VT_EVENT}` message in a 12-byte list
/// node linked at the tail of the lobby manager's event list.
fn post_lobby_event(c: &mut Cpu, code: u32) -> R<()> {
    let lobby_at = gp_minus(c, GP_LOBBY_MAN);
    let lobby = rd32(c, lobby_at);
    let msg = alloc_named(c, 8, ALLOC_NAME_EVENT)?;
    let sentinel = rd32(c, lobby.wrapping_add(LOBBY_EVENT_HEAD));
    c.sw(msg, code.into());
    c.sw(msg.wrapping_add(4), VT_EVENT.into());
    let node = alloc_named(c, 0xc, ALLOC_NAME_NODE)?;
    if sx(node.wrapping_add(8)) != 0 {
        c.sw(node.wrapping_add(8), msg.into());
    }
    // Link before the sentinel, with the old snapshot and reload order.
    c.sw(node, sentinel.into());
    let prev = rd32(c, sentinel.wrapping_add(4));
    c.sw(node.wrapping_add(4), prev.into());
    let prev_again = rd32(c, sentinel.wrapping_add(4));
    c.sw(prev_again, node.into());
    c.sw(sentinel.wrapping_add(4), node.into());
    Ok(())
}

/// The buddy manager, as the original inlines it each time it needs one: made when missing,
/// reconnected when it is not connected, and the lobby disconnected when there is still none.
fn buddy_manager(c: &mut Cpu) -> R<()> {
    let slot = gp_plus(c, GP_BUDDY_MAN);
    if rd32(c, slot) == 0 {
        call_full(c, BUDDY_MAN_CREATE, [0; 8])?;
    }
    let manager = rd32(c, slot);
    let connected = call_full(
        c,
        BUDDY_MAN_IS_CONNECTED,
        [sx(manager), 0, 0, 0, 0, 0, 0, 0],
    )?;
    if connected == 0 {
        let manager = rd32(c, slot);
        call_full(c, BUDDY_MAN_RECONNECT, [sx(manager), 0, 0, 0, 0, 0, 0, 0])?;
    }
    if rd32(c, slot) == 0 {
        let lobby_at = gp_minus(c, GP_LOBBY_MAN);
        let lobby = rd32(c, lobby_at);
        call_full(c, LOBBY_MAN_DISCONNECT, [sx(lobby), 0, 0, 0, 0, 0, 0, 0])?;
    }
    Ok(())
}

/// The buddy manager and the lobby manager's peer name, as the two lanes the challenger calls take.
fn challenger_args(c: &mut Cpu) -> [u64; 2] {
    let lobby_at = gp_minus(c, GP_LOBBY_MAN);
    let lobby = rd32(c, lobby_at);
    let slot = gp_plus(c, GP_BUDDY_MAN);
    let manager = rd32(c, slot);
    let name = rd32(c, lobby.wrapping_add(LOBBY_PEER_NAME));
    [sx(manager), sx(name)]
}

/// The abort messages (0xf8/0xfa): state 0xb, drop the peer from the buddy manager's challenger
/// list when it is there, and tell the lobby manager.
fn abort_setup(c: &mut Cpu, state_at: u32, kind: u32) -> R<()> {
    c.sw(state_at, 0xb);
    buddy_manager(c)?;
    let [manager, name] = challenger_args(c);
    let has = call_full(
        c,
        BUDDY_MAN_HAS_CHALLENGER,
        [manager, name, 0, 0, 0, 0, 0, 0],
    )?;
    if has != 0 {
        buddy_manager(c)?;
        let [manager, name] = challenger_args(c);
        call_full(
            c,
            BUDDY_MAN_REMOVE_CHALLENGER,
            [manager, name, 0, 0, 0, 0, 0, 0],
        )?;
    }
    let lobby_at = gp_minus(c, GP_LOBBY_MAN);
    let lobby = rd32(c, lobby_at);
    call_full(
        c,
        LOBBY_MAN_SETUP_EVENT,
        [sx(lobby), sx(kind), 0, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

/// Lend the `{0xf, 0, 0}` ready record (zero past its third word) at `at` to one
/// `cSetupMan_SendPacket(self, at, 0x14)`.
fn send_ready(c: &mut Cpu, self_full: u64, at: u32) -> R<()> {
    for i in 0..(MSG_BYTES as u32 / 4) {
        c.sw(
            at.wrapping_add(4 * i),
            if i == 0 { KIND_READY.into() } else { 0 },
        );
    }
    call_full(
        c,
        SETUP_MAN_SEND_PACKET,
        [self_full, sx(at), MSG_BYTES as u64, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

/// `void cSetupMan_Update(cSetupMan* self)` (0x002642b8): pump the channel and the send queue,
/// advance the ranked-wait states (5 and 10: send the ready record as host, or enter state 7 and
/// post the failure event), then pop one setup message and hand it to the host or client
/// handler for the current phase (state below 7 or not). A ready message answers once and moves
/// to state 0xd; a peer message stores the peer record and selects the local character; the two
/// abort messages leave the session.
pub fn c_setup_man_update(c: &mut Cpu, self_full: u64) -> R<()> {
    with_stack(c, UPDATE_FRAME, |c, frame| {
        let this = self_full as u32;
        call_full(
            c,
            SETUP_MAN_RECEIVE_PACKETS,
            [self_full, 0, 0, 0, 0, 0, 0, 0],
        )?;
        call_full(
            c,
            SETUP_MAN_FLUSH_SEND_QUEUE,
            [self_full, 0, 0, 0, 0, 0, 0, 0],
        )?;
        let state = rd32(c, this.wrapping_add(SETUP_STATE));
        if state == STATE_RANKED_WAIT || state == STATE_RANKED_WAIT_HOST {
            let ranked = rd32(c, this.wrapping_add(SETUP_STATS_FLAG)) != 0;
            if ranked || state == STATE_RANKED_WAIT_HOST {
                if rd32(c, this.wrapping_add(SETUP_HOST_FLAG)) != 0 {
                    c.sw(this.wrapping_add(SETUP_STATE), 0xc);
                    send_ready(c, self_full, frame)?;
                }
            } else {
                c.sw(this.wrapping_add(SETUP_STATE), 7);
                post_lobby_event(c, EVENT_SETUP_FAILED)?;
            }
        }
        let Some(popped) = c_setup_man_pop_packet_value(c, self_full, sx(frame))? else {
            return Ok(());
        };
        let msg = SetupMsg::parse(&popped.payload);
        let host = rd32(c, this.wrapping_add(SETUP_HOST_FLAG)) != 0;
        if msg.kind == KIND_READY {
            if !host {
                c.sw(this.wrapping_add(SETUP_STATE), 0xc);
                send_ready(c, self_full, frame.wrapping_add(0x20))?;
            }
            c.sw(this.wrapping_add(SETUP_STATE), 0xd);
            return Ok(());
        }
        if msg.kind == KIND_PEER {
            let lobby_at = gp_minus(c, GP_LOBBY_MAN);
            let lobby = rd32(c, lobby_at);
            let record = lobby.wrapping_add(LOBBY_PEER_RECORD);
            c.sw(record, msg.a.into());
            for i in 1..LOBBY_PEER_RECORD_WORDS {
                c.sw(record.wrapping_add(4 * i), 0);
            }
            let app_at = gp_minus(c, GP_BE_LIBRARY);
            let app = rd32(c, app_at);
            let net = rd32(c, app.wrapping_add(0x78));
            let iface = call_full(c, BE_LIBRARY_GET_INTERFACE, [sx(net), 1, 0, 0, 0, 0, 0, 0])?;
            let rider = call_full(c, BE_GET_PLAYER_CHAR_ID, [iface, 0, 0, 0, 0, 0, 0, 0])?;
            call_full(
                c,
                SETUP_MAN_SELECT_CHARACTER,
                [self_full, rider, 0, 0, 0, 0, 0, 0],
            )?;
            return Ok(());
        }
        // The message lent to the handlers that read its name bytes through a pointer
        // (a real ABI boundary: `cSetupMan_HostRecvSelect`, `cSetupMan_ClientRecvMsg0`).
        for (i, byte) in msg.raw.iter().enumerate() {
            c.sb(frame.wrapping_add(i as u32), (*byte).into());
        }
        let early = (rd32(c, this.wrapping_add(SETUP_STATE)) as i32) < 7;
        match route(host, early, &msg, sx(frame | 0xc)) {
            Some(Route::Abort) => abort_setup(c, this.wrapping_add(SETUP_STATE), msg.kind),
            Some(Route::Call(target, [a1, a2, a3])) => {
                call_full(c, target, [self_full, a1, a2, a3, 0, 0, 0, 0]).map(|_| ())
            }
            None => Ok(()),
        }
    })
}

// --- Adapters. ---------------------------------------------------------------------------------

/// Run a typed body and finish like the old epilogue (`pc = ra`); an unwound body leaves `pc`
/// and `ra` as the unwinding callee set them.
fn finish_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_c_setup_man_dtor(c: &mut Cpu) {
    match c.pc {
        DTOR_ENTRY | DTOR_RECV_HEAD | DTOR_SEND_HEAD => {
            if c_setup_man_dtor(c).is_ok() {
                c.pc = c.g[RA][0] as u32;
            }
        }
        pc => c.jump_out(pc, DTOR_ENTRY, DTOR_END),
    }
}

fn a_c_setup_man_receive_packets(c: &mut Cpu) {
    match c.pc {
        RECV_ENTRY | RECV_HEAD => {
            if c_setup_man_receive_packets(c).is_ok() {
                c.pc = c.g[RA][0] as u32;
            }
        }
        pc => c.jump_out(pc, RECV_ENTRY, RECV_END),
    }
}

fn a_c_setup_man_send_packet(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_setup_man_send_packet(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_c_setup_man_send_character_msg(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_setup_man_send_character_msg(c, arg64(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    finish_void(c, ra, r);
}

fn a_c_setup_man_select_character(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_setup_man_select_character(c, arg64(c, 0), arg64(c, 1));
    finish_void(c, ra, r);
}

fn a_c_setup_man_update(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_setup_man_update(c, arg64(c, 0));
    finish_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0026_4138, a_c_setup_man_dtor, "cSetupMan_dtor"),
    (0x0026_42b8, a_c_setup_man_update, "cSetupMan_Update"),
    (
        0x0026_4a58,
        a_c_setup_man_receive_packets,
        "cSetupMan_ReceivePackets",
    ),
    (
        0x0026_4be8,
        a_c_setup_man_send_packet,
        "cSetupMan_SendPacket",
    ),
    (
        0x0026_4e50,
        a_c_setup_man_send_character_msg,
        "cSetupMan_SendCharacterMsg",
    ),
    (
        0x0026_4f88,
        a_c_setup_man_select_character,
        "cSetupMan_SelectCharacter",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n21/gates.tsv` row `tagsunk_9`).
    const GATE: u32 = DATA + 0x2ad0;
    const MAGIC: u32 = 0x5e21_003e;

    // Fixture/journals: DATA + 0x10000 .. 0x40000.
    const CFG: u32 = DATA + 0x10000;
    const CFG_RECV_LIMIT: u32 = 0x00;
    const CFG_RECV_COUNT: u32 = 0x04;
    const CFG_ALLOC_COUNT: u32 = 0x08;
    const CFG_CHANNEL_SENDS: u32 = 0x0c;
    const CFG_CHANNEL_ANSWER: u32 = 0x10;
    const PAYLOAD: u32 = DATA + 0x37000;
    const JOURNAL: u32 = DATA + 0x11000;

    const SELF: u32 = DATA + 0x20000;
    const COMM: u32 = DATA + 0x23000;
    const PACKET_CUR: u32 = DATA + 0x31000;
    const RING_RECV: u32 = DATA + 0x32000;
    const RING_SEND: u32 = DATA + 0x33000;
    const ALLOC_BASE: u32 = DATA + 0x34000;
    const BE_INSTANCE: u32 = DATA + 0x36000;
    const BE_IFACE: u32 = DATA + 0x36100;
    const BE_GLOBAL: u32 = DATA + 0x36200;
    const BE_GLOBAL_APP: u32 = DATA + 0x36300;

    fn clear_region(c: &mut Cpu, addr: u32, bytes: u32) {
        for i in (0..bytes).step_by(4) {
            c.bus.write32(addr.wrapping_add(i), 0);
        }
    }

    fn base(c: &mut Cpu, seed: u32, entry: u32) {
        let _r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(seed.wrapping_mul(8)));
        for r in [A0, A1, A2, A3, T0] {
            c.g[r][0] = 0;
        }
        for i in 0..(0x100u32 / 4) {
            c.bus.write32(CFG.wrapping_add(4 * i), 0);
        }
        clear_region(c, JOURNAL, 0x100);
    }

    // --- Gated fakes. -------------------------------------------------------------------------

    fn ret(c: &mut Cpu) {
        c.pc = c.g[RA][0] as u32;
    }

    macro_rules! plain_fake {
        ($name:ident $shard:ident $gen:ident |$c:ident| $body:block) => {
            fn $name($c: &mut Cpu) {
                if $c.bus.read32(GATE) != MAGIC {
                    return fall_back($c, prev_cell($name), ssx3_ee::$shard::$gen);
                }
                $body
            }
        };
    }

    plain_fake!(fake_free_packet s07 f_00264990__generated |c| {
        ret(c);
    });
    plain_fake!(fake_delete s10 f_00317e50__generated |c| {
        ret(c);
    });
    plain_fake!(fake_alloc_packet s07 f_00264960__generated |c| {
        let n = c.bus.read32(CFG + CFG_ALLOC_COUNT);
        c.bus.write32(CFG + CFG_ALLOC_COUNT, n.wrapping_add(1));
        let ptr = ALLOC_BASE.wrapping_add((n & 7) * 0x20);
        let v = if n & 1 != 0 {
            0x5a5a_0000_0000_0000u64 | ptr as u64
        } else {
            ptr as u64
        };
        c.g[V0][0] = v;
        ret(c);
    });
    plain_fake!(fake_channel_recv s06 f_00255dc0__generated |c| {
        let limit = c.bus.read32(CFG + CFG_RECV_LIMIT);
        let n = c.bus.read32(CFG + CFG_RECV_COUNT);
        c.bus.write32(CFG + CFG_RECV_COUNT, n.wrapping_add(1));
        c.g[V0][0] = (n < limit) as u64;
        ret(c);
    });
    plain_fake!(fake_set_local s07 f_00264cf0__generated |c| {
        c.g[V0][0] = sx(BE_IFACE);
        ret(c);
    });
    plain_fake!(fake_send_character_msg s07 f_00264e50__generated |c| {
        c.g[V0][0] = 0;
        ret(c);
    });
    plain_fake!(fake_get_instance s01 f_0014dc80__generated |c| {
        c.g[V0][0] = sx(BE_INSTANCE);
        ret(c);
    });
    plain_fake!(fake_get_interface s01 f_0014dd58__generated |c| {
        c.g[V0][0] = sx(BE_IFACE);
        ret(c);
    });
    plain_fake!(fake_send_packet s07 f_00264be8__generated |c| {
        let src = c.g[A1][0] as u32;
        for i in 0..0x13u32 {
            let b = c.bus.read8(src.wrapping_add(i));
            c.bus.write8(JOURNAL.wrapping_add(i), b);
        }
        c.g[V0][0] = 1;
        ret(c);
    });

    plain_fake!(fake_flush_send_queue s07 f_00264b20__generated |c| {
        ret(c);
    });
    plain_fake!(fake_channel_send s06 f_00255e00__generated |c| {
        let n = c.bus.read32(CFG + CFG_CHANNEL_SENDS);
        c.bus.write32(CFG + CFG_CHANNEL_SENDS, n.wrapping_add(1));
        // The packet as the channel is given it.
        let packet = c.g[A2][0] as u32;
        let size = c.g[A3][0] as u32 & 0xffff;
        for i in 0..size.min(0x120) {
            let b = c.bus.read8(packet.wrapping_add(i));
            c.bus.write8(JOURNAL.wrapping_add(0x40 + i), b);
        }
        c.g[V0][0] = c.bus.read64(CFG + CFG_CHANNEL_ANSWER);
        ret(c);
    });
    plain_fake!(fake_mem_copy s14 f_003e6574__generated |c| {
        // A plain copy: the typed side copies natively and these entries are left out.
        let (dst, src, n) = (c.g[A0][0] as u32, c.g[A1][0] as u32, c.g[A2][0] as u32);
        for i in 0..n.min(0x200) {
            let b = c.bus.read8(src.wrapping_add(i));
            c.bus.write8(dst.wrapping_add(i), b);
        }
        c.g[V0][0] = sx(dst);
        ret(c);
    });

    macro_rules! attr_fake {
        ($name:ident $gen:ident $val:expr) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c, prev_cell($name), ssx3_ee::s01::$gen);
                }
                c.g[V0][0] = $val as u64;
                ret(c);
            }
        };
    }
    attr_fake!(fake_attr_1 f_00148b78__generated 0x31);
    attr_fake!(fake_attr_2 f_00148bc8__generated 0x32);
    attr_fake!(fake_attr_3 f_00148c18__generated 0x33);
    attr_fake!(fake_attr_4 f_00148c68__generated 0x34);
    attr_fake!(fake_attr_5 f_00148cb8__generated 0x35);
    attr_fake!(fake_attr_6 f_00148d08__generated 0x36);
    attr_fake!(fake_attr_7 f_00148d58__generated 0x37);

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            use std::ptr::addr_of_mut;
            hook(
                addr_of_mut!(ssx3_ee::s07::OVERRIDE_00264990),
                fake_free_packet,
                prev_cell(fake_free_packet),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E50),
                fake_delete,
                prev_cell(fake_delete),
            );
            hook(
                addr_of_mut!(ssx3_ee::s07::OVERRIDE_00264960),
                fake_alloc_packet,
                prev_cell(fake_alloc_packet),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_00255DC0),
                fake_channel_recv,
                prev_cell(fake_channel_recv),
            );
            hook(
                addr_of_mut!(ssx3_ee::s07::OVERRIDE_00264CF0),
                fake_set_local,
                prev_cell(fake_set_local),
            );
            hook(
                addr_of_mut!(ssx3_ee::s07::OVERRIDE_00264E50),
                fake_send_character_msg,
                prev_cell(fake_send_character_msg),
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
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00148B78),
                fake_attr_1,
                prev_cell(fake_attr_1),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00148BC8),
                fake_attr_2,
                prev_cell(fake_attr_2),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00148C18),
                fake_attr_3,
                prev_cell(fake_attr_3),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00148C68),
                fake_attr_4,
                prev_cell(fake_attr_4),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00148CB8),
                fake_attr_5,
                prev_cell(fake_attr_5),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00148D08),
                fake_attr_6,
                prev_cell(fake_attr_6),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_00148D58),
                fake_attr_7,
                prev_cell(fake_attr_7),
            );
            hook(
                addr_of_mut!(ssx3_ee::s07::OVERRIDE_00264BE8),
                fake_send_packet,
                prev_cell(fake_send_packet),
            );
            hook(
                addr_of_mut!(ssx3_ee::s07::OVERRIDE_00264B20),
                fake_flush_send_queue,
                prev_cell(fake_flush_send_queue),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_00255E00),
                fake_channel_send,
                prev_cell(fake_channel_send),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003E6574),
                fake_mem_copy,
                prev_cell(fake_mem_copy),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    // --- cSetupMan_SendPacket. ------------------------------------------------------------------
    // Branches: the channel accepts the packet (returns 1 at once) or refuses it with a zero word
    // (the packet is copied into an allocated ring slot, the head advanced); heads 0, 5, 31, 32
    // and -1 / -33 (the signed remainder); payloads of 0, 1, 7 and 0x40 bytes; a channel answer
    // that is nonzero only in its upper half (counts as accepted); whole 64-bit lanes in `self`.
    // The old copies run for a plain fake (their entries are left out of the comparison).

    fn send_packet_map(_c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        match r[0] as u32 {
            0x003e_6574 => fakes::Map::Drop(0),
            _ => fakes::Map::Keep,
        }
    }

    #[test]
    fn c_setup_man_send_packet_boundary() {
        fakes::boundary_mapped(
            ssx3_ee::s07::f_00264be8__generated,
            a_c_setup_man_send_packet,
            60,
            &|c, seed| {
                base(c, seed, 0x0026_4be8);
                arm(c);
                clear_region(c, SELF, 0x140);
                c.bus.write32(SELF + SETUP_CHANNEL, 3 + seed % 4);
                c.bus.write32(GAME_GP.wrapping_sub(GP_COMM_SYSTEM), COMM);
                let heads = [0u32, 5, 31, 32, u32::MAX, (-33i32) as u32];
                c.bus
                    .write32(SELF + SETUP_SEND_TAIL, heads[(seed % 6) as usize]);
                let len = [0u32, 1, 7, 0x40][((seed / 6) % 4) as usize];
                for i in 0..0x41u32 {
                    c.bus.write8(PAYLOAD + i, 0x10 + i as u8);
                }
                let answer = [0u64, 1, 0x1_0000_0000][((seed / 24) % 3) as usize];
                c.bus.write64(CFG + CFG_CHANNEL_ANSWER, answer);
                c.g[A0][0] = if seed % 5 == 0 {
                    0xdead_beef_0000_0000u64 | SELF as u64
                } else {
                    sx(SELF)
                };
                c.g[A1][0] = sx(PAYLOAD);
                c.g[A2][0] = len.into();
            },
            send_packet_map,
            &[],
        );
    }

    // --- cSetupMan_dtor. ----------------------------------------------------------------------
    // Branches: current packet present/absent; receive ring empty, part-full, wrap past slot 31
    // and negative head -1 (slot at the head word), holes stopping the walk early; send ring the
    // same; flags bit 0 clear/set (object kept/deleted). The two event resume heads are not taken
    // in the 60 Hz boundary fixtures.

    #[test]
    fn c_setup_man_dtor_boundary() {
        fakes::boundary(
            ssx3_ee::s07::f_00264138__generated,
            a_c_setup_man_dtor,
            240,
            &|c, seed| {
                base(c, seed, DTOR_ENTRY);
                arm(c);
                clear_region(c, SELF, 0x140);
                if seed / 60 % 2 == 0 {
                    c.bus.write32(SELF + SETUP_CUR_PACKET, PACKET_CUR);
                }
                let (head, tail) =
                    [(0u32, 0u32), (0, 2), (2, 2), (31, 33), (u32::MAX, 1)][(seed % 5) as usize];
                let (shead, stail) = [
                    (0u32, 0u32),
                    (0, 1),
                    (3, 3),
                    (31, 33),
                    (u32::MAX, 1),
                    (1, 3),
                ][((seed / 5) % 6) as usize];
                let holes = (seed / 30) % 2 == 1;
                c.bus.write32(SELF + SETUP_RECV_HEAD, head);
                c.bus.write32(SELF + SETUP_RECV_TAIL, tail);
                c.bus.write32(SELF + SETUP_SEND_HEAD, shead);
                c.bus.write32(SELF + SETUP_SEND_TAIL, stail);
                for i in 0..32u32 {
                    let empty = holes && (i == 1 || i == 31);
                    let packet = |base: u32| if empty { 0 } else { base + i * 0x10 };
                    c.bus
                        .write32(SELF + SETUP_RECV_SLOTS + i * 4, packet(RING_RECV));
                    c.bus
                        .write32(SELF + SETUP_SEND_SLOTS + i * 4, packet(RING_SEND));
                }
                c.g[A0][0] = if seed % 7 == 0 {
                    0x5a5a_0000_0000_0000u64 | SELF as u64
                } else {
                    sx(SELF)
                };
                let bit = (seed / 120) % 2;
                c.g[A1][0] = if seed % 3 == 0 {
                    0xdead_beef_0000_0000u64 | bit as u64
                } else {
                    bit as u64
                };
            },
        );
    }

    // --- cSetupMan_ReceivePackets. ------------------------------------------------------------
    // Branches: current packet present/absent (Check), Alloc + ChannelRecv answer nonzero (ring
    // store) / zero (delete and clear), ring full (tail-head >= 31) ending without consuming,
    // ring head/tail wrap and negative values (tail -1 stores on the head word), channel index
    // sign-extended, whole 64-bit AllocPacket result forwarded in `a2` (fake alternates upper
    // bits). The event resume head is not taken in the 60 Hz boundary fixture.

    #[test]
    fn c_setup_man_receive_packets_boundary() {
        fakes::boundary(
            ssx3_ee::s07::f_00264a58__generated,
            a_c_setup_man_receive_packets,
            240,
            &|c, seed| {
                base(c, seed, RECV_ENTRY);
                arm(c);
                clear_region(c, SELF, 0x140);
                c.g[A0][0] = if seed % 7 == 0 {
                    0xdead_beef_0000_0000u64 | SELF as u64
                } else {
                    sx(SELF)
                };
                c.bus.write32(GAME_GP.wrapping_sub(GP_COMM_SYSTEM), COMM);
                c.bus.write32(
                    SELF + SETUP_CHANNEL,
                    [0u32, 1, 0x10, 0xffff_ffff][((seed / 2) % 4) as usize],
                );
                if seed % 3 != 0 {
                    c.bus.write32(SELF + SETUP_CUR_PACKET, PACKET_CUR);
                }
                let (head, tail) = [
                    (0u32, 0u32),
                    (0, 5),
                    (0, 31),
                    (0, 40),
                    (20, 40),
                    (0xffff_fffd, 0xffff_ffff),
                    (0xffff_ffff, 1),
                ][((seed / 3) % 7) as usize];
                c.bus.write32(SELF + SETUP_RECV_HEAD, head);
                c.bus.write32(SELF + SETUP_RECV_TAIL, tail);
                c.bus.write32(CFG + CFG_RECV_LIMIT, (seed / 21) % 4);
            },
        );
    }

    // --- cSetupMan_SendCharacterMsg. ----------------------------------------------------------
    // Branches: stats flag clear (two GET_INTERFACE calls + seven attribute getters, each byte
    // at frame+0xc..0x12) and set (the seven 0x28 bytes descending from frame+0x12); all message
    // fields (event/rider/state low words, whole 64-bit self/instance/interface/rider lanes)
    // forwarded; the SendPacket fake journals the 19 message bytes to compare them. The stats
    // loop's event check is not due in the 60 Hz boundary fixture.

    #[test]
    fn c_setup_man_send_character_msg_boundary() {
        fakes::boundary(
            ssx3_ee::s07::f_00264e50__generated,
            a_c_setup_man_send_character_msg,
            48,
            &|c, seed| {
                base(c, seed, 0x0026_4e50);
                arm(c);
                clear_region(c, SELF, 0x140);
                let stats = seed % 2 == 1;
                c.bus.write32(SELF + SETUP_STATS_FLAG, stats as u32);
                c.g[A0][0] = if seed % 5 == 0 {
                    0xdead_beef_0000_0000u64 | SELF as u64
                } else {
                    sx(SELF)
                };
                c.g[A1][0] = match (seed / 2) % 4 {
                    0 => sx(3),
                    1 => 0x0000_0001_0000_0002u64,
                    2 => 0xdead_beef_cafe_babeu64,
                    _ => sx(seed.wrapping_mul(0x9e37)),
                };
                c.g[A2][0] = match (seed / 8) % 4 {
                    0 => 0,
                    1 => sx(3),
                    2 => 0x5555_aaaa_1234_5678u64,
                    _ => sx(seed),
                };
                c.g[A3][0] = match (seed / 32) % 4 {
                    0 => 0,
                    1 => u64::MAX,
                    2 => 0x0000_0000_8000_0001u64,
                    _ => sx(seed),
                };
                c.bus
                    .write32(GAME_GP.wrapping_sub(GP_BE_LIBRARY), BE_GLOBAL);
                c.bus.write32(BE_GLOBAL.wrapping_add(0x78), BE_GLOBAL_APP);
            },
        );
    }

    // --- cSetupMan_SelectCharacter. -----------------------------------------------------------
    // Branches: state 12 (no calls); state other with host flag clear (SendCharacterMsg(1, rider,
    // 0)); host flag set with state 1 (advance state to 2, SetLocalCharacter, SendCharacterMsg
    // with the new state) and with other states including -1 (no state change, sign-extended
    // state forwarded as a3). Whole 64-bit self/rider lanes forwarded.

    #[test]
    fn c_setup_man_select_character_boundary() {
        fakes::boundary(
            ssx3_ee::s07::f_00264f88__generated,
            a_c_setup_man_select_character,
            48,
            &|c, seed| {
                base(c, seed, 0x0026_4f88);
                arm(c);
                clear_region(c, SELF, 0x140);
                let state = [12u32, 1, 0, 5, 0xffff_ffff][(seed % 5) as usize];
                let host = (seed / 5) % 2;
                c.bus.write32(SELF + SETUP_STATE, state);
                c.bus.write32(SELF + SETUP_HOST_FLAG, host);
                c.g[A0][0] = if seed % 3 == 0 {
                    0xdead_beef_0000_0000u64 | SELF as u64
                } else {
                    sx(SELF)
                };
                c.g[A1][0] = match (seed / 10) % 4 {
                    0 => 0,
                    1 => sx(3),
                    2 => 0x1234_5678_9abc_def0u64,
                    _ => sx(seed.wrapping_mul(0x1021)),
                };
            },
        );
    }

    // --- cSetupMan_Update. --------------------------------------------------------------------
    // Branches (seed = state x host x ranked x message kind, 21 kinds including an empty read
    // queue): the ranked-wait states 5 / 10 with the ranked flag clear/set and the host flag
    // clear/set (ready record sent, or state 7 and the failure event linked into the lobby event
    // list); an empty queue; ready (0xf) as host and as client (reply sent, state 0xd); the peer
    // message (0x10: peer record stored, interface/character lookup, SelectCharacter with the
    // whole 64-bit lane); every handler of the four role/phase tables with its argument lanes
    // (including the name pointer into the lent message frame); unknown kinds; the abort
    // messages with the buddy manager present/missing/created/reconnected/disconnected and a
    // challenger answer zero/non-zero/high-word-only.
    // Not compared on purpose: stack words the old body sent or copied uninitialised (the tail of
    // the ready records and the peer record), so the fixture clears the stack below `sp`, never
    // combines the postMsg path with the ready reply / peer record (it leaves words there), and
    // uses payloads of at least 0x10 bytes. The EA_MemCopy of the old PopPacket and the PopPacket
    // entry itself are dropped (the typed side reads the payload natively and calls its core);
    // the stale argument lanes of callees that ignore them are normalised.

    const LOBBY: u32 = DATA + 0x38000;
    const SENTINEL: u32 = DATA + 0x38400;
    const BUDDY: u32 = DATA + 0x38800;
    const HEAP: u32 = DATA + 0x39000;
    const POPPED: u32 = DATA + 0x3a000;

    const CFG_HAS_CHALLENGER: u32 = 0x20;
    const CFG_CONNECTED: u32 = 0x28;
    const CFG_CREATE_SETS: u32 = 0x30;
    const CFG_RECONNECT_SETS: u32 = 0x34;
    const CFG_HEAP_COUNT: u32 = 0x38;

    fn ans_none(c: &mut Cpu) {
        ret(c);
    }
    fn ans_has_challenger(c: &mut Cpu) {
        c.g[V0][0] = c.bus.read64(CFG + CFG_HAS_CHALLENGER);
        ret(c);
    }
    fn ans_connected(c: &mut Cpu) {
        c.g[V0][0] = c.bus.read64(CFG + CFG_CONNECTED);
        ret(c);
    }
    fn ans_create(c: &mut Cpu) {
        if c.bus.read32(CFG + CFG_CREATE_SETS) != 0 {
            c.bus.write32(GAME_GP.wrapping_add(0x238), BUDDY);
        }
        ret(c);
    }
    fn ans_reconnect(c: &mut Cpu) {
        if c.bus.read32(CFG + CFG_RECONNECT_SETS) != 0 {
            c.bus.write32(GAME_GP.wrapping_add(0x238), BUDDY);
        }
        ret(c);
    }
    fn ans_heap(c: &mut Cpu) {
        let n = c.bus.read32(CFG + CFG_HEAP_COUNT);
        c.bus.write32(CFG + CFG_HEAP_COUNT, n.wrapping_add(1));
        c.g[V0][0] = sx(HEAP.wrapping_add(n * 0x20));
        ret(c);
    }
    fn ans_char_id(c: &mut Cpu) {
        c.g[V0][0] = 0x1234_5678_0000_0007;
        ret(c);
    }

    macro_rules! stub_fakes {
        ($($name:ident $shard:ident $ovr:ident $gen:ident $ans:ident;)*) => {
            $( plain_fake!($name $shard $gen |c| { $ans(c); }); )*
            fn arm_update(c: &mut Cpu) {
                arm(c);
                static ONCE: std::sync::Once = std::sync::Once::new();
                ONCE.call_once(|| {
                    use std::ptr::addr_of_mut;
                    $( hook(addr_of_mut!(ssx3_ee::$shard::$ovr), $name, prev_cell($name)); )*
                });
            }
        };
    }

    stub_fakes! {
        fake_u_select s07 OVERRIDE_00264F88 f_00264f88__generated ans_none;
        fake_u_host_select s07 OVERRIDE_00265190 f_00265190__generated ans_none;
        fake_u_host_confirm s07 OVERRIDE_00265290 f_00265290__generated ans_none;
        fake_u_host_cancel s07 OVERRIDE_00265398 f_00265398__generated ans_none;
        fake_u_has_challenger s07 OVERRIDE_00263128 f_00263128__generated ans_has_challenger;
        fake_u_remove_challenger s07 OVERRIDE_00263018 f_00263018__generated ans_none;
        fake_u_setup_event s06 OVERRIDE_0025F740 f_0025f740__generated ans_none;
        fake_u_h_msg7 s07 OVERRIDE_00269478 f_00269478__generated ans_none;
        fake_u_h_msg9 s07 OVERRIDE_00269538 f_00269538__generated ans_none;
        fake_u_h_msg11 s07 OVERRIDE_00269608 f_00269608__generated ans_none;
        fake_u_h_msg13 s07 OVERRIDE_002696F8 f_002696f8__generated ans_none;
        fake_u_c_msg1 s07 OVERRIDE_00269008 f_00269008__generated ans_none;
        fake_u_c_msg3 s07 OVERRIDE_002690C8 f_002690c8__generated ans_none;
        fake_u_c_msg5 s07 OVERRIDE_00269188 f_00269188__generated ans_none;
        fake_u_c_msg0 s07 OVERRIDE_00269240 f_00269240__generated ans_none;
        fake_u_c_msg2 s07 OVERRIDE_00269300 f_00269300__generated ans_none;
        fake_u_c_msg4 s07 OVERRIDE_002693C0 f_002693c0__generated ans_none;
        fake_u_c_msg6 s07 OVERRIDE_002697D0 f_002697d0__generated ans_none;
        fake_u_c_msg7 s07 OVERRIDE_00269890 f_00269890__generated ans_none;
        fake_u_c_msg8 s07 OVERRIDE_00269948 f_00269948__generated ans_none;
        fake_u_c_msg9 s07 OVERRIDE_00269A18 f_00269a18__generated ans_none;
        fake_u_c_msg10 s07 OVERRIDE_00269AE0 f_00269ae0__generated ans_none;
        fake_u_c_msg11 s07 OVERRIDE_00269B90 f_00269b90__generated ans_none;
        fake_u_c_msg12 s07 OVERRIDE_00269C40 f_00269c40__generated ans_none;
        fake_u_c_msg13 s07 OVERRIDE_00269CF0 f_00269cf0__generated ans_none;
        fake_u_create s06 OVERRIDE_00260F80 f_00260f80__generated ans_create;
        fake_u_connected s06 OVERRIDE_00261460 f_00261460__generated ans_connected;
        fake_u_reconnect s06 OVERRIDE_002613C8 f_002613c8__generated ans_reconnect;
        fake_u_disconnect s06 OVERRIDE_0025B800 f_0025b800__generated ans_none;
        fake_u_heap s10 OVERRIDE_00317D70 f_00317d70__generated ans_heap;
        fake_u_char_id s01 OVERRIDE_00147488 f_00147488__generated ans_char_id;
    }

    /// Callees that read only their first `n` argument lanes (the old body leaves stale values
    /// in the others).
    fn update_arity(target: u32) -> Option<usize> {
        Some(match target {
            0x0026_4a58 | 0x0026_4b20 | 0x0026_5398 | 0x0026_9608 | 0x0026_96f8 | 0x0026_0f80
            | 0x0026_1460 | 0x0026_13c8 | 0x0025_b800 => 1,
            0x0026_4990 | 0x0026_4f88 | 0x0026_5290 | 0x0026_3128 | 0x0026_3018 | 0x0025_f740
            | 0x0026_9478 | 0x0026_9188 | 0x0026_93c0 | 0x0026_97d0 | 0x0026_9890 | 0x0026_9ae0
            | 0x0026_9b90 | 0x0026_9c40 | 0x0026_9cf0 | 0x0014_dd58 | 0x0014_7488 => 2,
            0x0026_4be8 | 0x0026_5190 | 0x0026_9538 | 0x0026_9008 | 0x0026_90c8 | 0x0026_9300
            | 0x0026_9948 | 0x0026_9a18 => 3,
            0x0026_9240 => 4,
            _ => return None,
        })
    }

    fn update_map(_c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        match r[0] as u32 {
            0x003e_6574 | 0x0026_49b0 => fakes::Map::Drop(0),
            t => match update_arity(t) {
                Some(n) => {
                    let mut a = *r;
                    for lane in a.iter_mut().take(5).skip(1 + n) {
                        *lane = 0;
                    }
                    fakes::Map::As(a)
                }
                None => fakes::Map::Keep,
            },
        }
    }

    #[test]
    fn c_setup_man_update_boundary() {
        const STATES: [u32; 8] = [5, 10, 0, 3, 6, 7, 11, 13];
        const KINDS: [u32; 20] = [
            0,
            1,
            2,
            3,
            4,
            5,
            6,
            7,
            8,
            9,
            0xa,
            0xb,
            0xc,
            0xd,
            0xf,
            0x10,
            0xf8,
            0xfa,
            0x20,
            0x8000_0001,
        ];
        fakes::boundary_mapped(
            ssx3_ee::s07::f_002642b8__generated,
            a_c_setup_man_update,
            21 * 32,
            &|c, seed| {
                base(c, seed, 0x0026_42b8);
                arm_update(c);
                let sp = c.g[SP][0] as u32;
                clear_region(c, sp.wrapping_sub(0x100), 0x100);
                clear_region(c, SELF, 0x140);
                clear_region(c, LOBBY, 0x200);
                clear_region(c, SENTINEL, 0x10);
                let state = STATES[(seed % 8) as usize];
                let host = (seed / 8) % 2 == 1;
                let mut ranked = (seed / 16) % 2 == 1;
                let k = ((seed / 32) % 21) as usize;
                let empty = k == 20;
                let kind = if empty { 0 } else { KINDS[k] };
                if (kind == 0xf || kind == 0x10) && state == 5 {
                    // The postMsg path leaves stack words the ready record / peer record copy.
                    ranked = true;
                }
                c.bus.write32(SELF + SETUP_STATE, state);
                c.bus.write32(SELF + SETUP_HOST_FLAG, host as u32);
                c.bus.write32(SELF + SETUP_STATS_FLAG, ranked as u32);
                c.bus.write32(SELF + SETUP_CHANNEL, 3);
                c.bus.write32(GAME_GP.wrapping_sub(GP_COMM_SYSTEM), COMM);
                c.bus.write32(GAME_GP.wrapping_sub(0xc8), LOBBY);
                c.bus
                    .write32(GAME_GP.wrapping_sub(GP_BE_LIBRARY), BE_GLOBAL);
                c.bus.write32(BE_GLOBAL.wrapping_add(0x78), BE_GLOBAL_APP);
                c.bus.write32(LOBBY + LOBBY_EVENT_HEAD, SENTINEL);
                c.bus.write32(SENTINEL, SENTINEL);
                c.bus.write32(SENTINEL + 4, SENTINEL);
                c.bus.write32(LOBBY + LOBBY_PEER_NAME, 0x1000 + seed);
                // Buddy manager scenario.
                let h = seed.wrapping_mul(0x9e37_79b1) >> 28;
                c.bus.write32(
                    GAME_GP.wrapping_add(0x238),
                    if h & 1 == 0 { BUDDY } else { 0 },
                );
                c.bus.write64(
                    CFG + CFG_CONNECTED,
                    [1u64, 0, 1 << 32, 0][((h >> 1) & 3) as usize],
                );
                c.bus.write32(CFG + CFG_CREATE_SETS, (h >> 3) & 1);
                c.bus.write32(CFG + CFG_RECONNECT_SETS, (seed >> 5) & 1);
                c.bus.write64(
                    CFG + CFG_HAS_CHALLENGER,
                    [0u64, 1, 1 << 32][((seed / 7) % 3) as usize],
                );
                // The popped message: one packet in the read ring.
                if !empty {
                    let idx = [0u32, 5, 31, 32][((seed / 3) % 4) as usize];
                    c.bus.write32(SELF + SETUP_RECV_HEAD, idx);
                    c.bus.write32(SELF + SETUP_RECV_TAIL, idx + 1);
                    c.bus
                        .write32(SELF + SETUP_RECV_SLOTS + 4 * (idx % 32), POPPED);
                    let len = if seed % 3 == 0 { 0x10u32 } else { 0x14 };
                    c.bus.write16(POPPED + 2, (len + 4) as u16);
                    let a = if seed % 7 == 0 {
                        0xffff_fff0
                    } else {
                        0x100 + seed
                    };
                    c.bus.write32(POPPED + 4, kind);
                    c.bus.write32(POPPED + 8, a);
                    c.bus.write32(POPPED + 12, 0x2000 + seed);
                    for i in 0..(len - 12) {
                        c.bus.write8(POPPED + 16 + i, b'A' + (i as u8));
                    }
                }
                c.g[A0][0] = if seed % 5 == 0 {
                    0xdead_beef_0000_0000u64 | SELF as u64
                } else {
                    sx(SELF)
                };
            },
            update_map,
            &[],
        );
    }
}
