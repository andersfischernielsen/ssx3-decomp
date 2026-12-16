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
//! Held out of `TYPED` under Rule 4 (the old register-level bodies stay in `ssx3-game`; no typed
//! bodies are installed for them):
//! - `cSetupMan_Update` (0x002642b8): its old 0x80-byte frame holds the popped-message
//!   out-record at `frame+0..frame+0x13` written by legacy `cSetupMan_PopPacket` (0x002649b0)
//!   and read back by the typed dispatch (`lw(frame)` kind, `lw(frame+4)` sender,
//!   `lw(frame+8)` argument); the kind-0x10 arm also copies the 0x14-byte peer record at
//!   `frame+0x20..frame+0x33` (only its first word at `+0x20` is written by typed code) into the
//!   lobby manager. Frontier: `frame+0..0x34` (PopPacket out-record plus the stack peer record).
//! - `cSetupMan_SendPacket` (0x00264be8): its old 0x130-byte frame holds the packet buffer at
//!   `frame+0..frame+4+size`: typed header bytes at `+0`/`+1`, the length u16 at `+2` and the
//!   payload at `+4` written by legacy `EA_MEM_COPY` (0x003e6574), then passed as `a2` to legacy
//!   `cCommSystem_ChannelSend` (0x00255e00) and, on failure, copied by a second legacy
//!   `EA_MEM_COPY` into the allocated ring slot. Frontier: `frame+0..frame+4+size`.
//!
//! Floats: none. Not reproduced on purpose: cycle charges, guest stack frames and saved
//! registers (apart from the resumable frames and the character-message scratch), event
//! back-edge delivery timing (native code charges no cycles; the 60 Hz boundary fixtures never
//! make an event due), and stale argument registers for callees that ignore them. Kernel
//! services: none.

use crate::abi::arg64;
use crate::call::{call_ptr, Unwound, JOB_RA};
use crate::events::{back_edge_unwinds, deliver_event_here, event_due};
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const SETUP_MAN_FREE_PACKET: u32 = 0x0026_4990;
const SETUP_MAN_ALLOC_PACKET: u32 = 0x0026_4960;
const SETUP_MAN_SEND_PACKET: u32 = 0x0026_4be8;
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

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0026_4138, a_c_setup_man_dtor, "cSetupMan_dtor"),
    // 0x002642b8 cSetupMan_Update: held under Rule 4 (legacy cSetupMan_PopPacket writes the
    // private popped-message out-record at frame+0..0x13 that typed code reads back; the
    // kind-0x10 arm also copies the 0x14-byte stack peer record at frame+0x20..0x33).
    (
        0x0026_4a58,
        a_c_setup_man_receive_packets,
        "cSetupMan_ReceivePackets",
    ),
    // 0x00264be8 cSetupMan_SendPacket: held under Rule 4 (legacy EA_MEM_COPY writes the
    // private stack packet payload at frame+4 that ChannelSend / a second EA_MEM_COPY read).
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
        });
        c.bus.write32(GATE, MAGIC);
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
}
