//! `src/dirtysock/gamecomm.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::abi::r32;

use crate::call::call_ptr;
use crate::call::guest;
use crate::call::sp;
use crate::call::Callee;

use crate::call::Frame;

use crate::guest::Addr;

use ssx3_ee as ee;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[
    (0x0025_70d8, c_game_comm_update, "cGameComm_Update"),
    (0x0025_7e98, c_game_comm_send_packet, "cGameComm_SendPacket"),
    (
        0x0025_7f98,
        c_game_comm_process_control_packets,
        "cGameComm_ProcessControlPackets",
    ),
    (
        0x0025_8cb0,
        c_game_comm_update_wait_popup,
        "cGameComm_UpdateWaitPopup",
    ),
];

// ---------------------------------------------------------------------------
// Game comm.

/// `cGameComm` fields and the game objects its peer checks read. The game's
/// names for these are unknown; each is named for how the code uses it.
mod game_comm {}

pub(crate) mod callee {
    use super::Callee;

    use super::ee;
    pub(crate) use crate::game::fe::fepopupmisc::callee::BE_LIBRARY_GET_INTERFACE_4 as BE_LIBRARY_GET_INTERFACE;

    pub(crate) use crate::game::misc::callee::C_GAME_COMM_SET_TIMEOUT_TIMER;

    pub const PROTO_PING_REQUEST: Callee = Callee {
        addr: 0x003e_7450,
        f: ee::s14::f_003e7450,
    };

    pub const PROTO_PING_RESPONSE: Callee = Callee {
        addr: 0x003e_7500,
        f: ee::s14::f_003e7500,
    };

    pub const STRNCMP: Callee = Callee {
        addr: 0x0041_6b18,
        f: ee::s15::f_00416b18,
    };

    pub const C_COMM_SYSTEM_GET_CHANNEL_LATENCY: Callee = Callee {
        addr: 0x0025_5d88,
        f: ee::s06::f_00255d88,
    };

    pub(crate) use crate::game::dirtysock::tagsunk::callee::STR_HASH;
    pub(crate) use crate::game::dirtysock::tagsunk::callee::UI_STATE_MGR_FIND_STATE;
    pub(crate) use crate::game::dirtysock::tagsunk::callee::USTR_COPY;

    /// `cGameComm_UpdateIdleKickTimer` (0x002588a8, ported in this module).
    pub(crate) const C_GAME_COMM_UPDATE_IDLE_KICK_TIMER: Callee = Callee {
        addr: 0x0025_88a8,
        f: ee::s06::cGameComm_UpdateIdleKickTimer,
    };

    pub const C_GAME_COMM_ALLOC_PACKET: Callee = Callee {
        addr: 0x0025_8188,
        f: ee::s06::f_00258188,
    };

    pub const C_COMM_SYSTEM_CHANNEL_SEND: Callee = Callee {
        addr: 0x0025_5e00,
        f: ee::s06::f_00255e00,
    };

    /// `cGameComm_SetState` (0x00257038): request a comm state change.
    pub(crate) const C_GAME_COMM_SET_STATE: Callee = Callee {
        addr: 0x0025_7038,
        f: ee::s06::cGameComm_SetState,
    };

    pub const C_GAME_COMM_TICK_COUNTDOWNS: Callee = Callee {
        addr: 0x0025_7750,
        f: ee::s06::f_00257750,
    };

    pub const C_GAME_COMM_CHECK_CONNECTION: Callee = Callee {
        addr: 0x0025_77c8,
        f: ee::s06::f_002577c8,
    };

    pub const C_GAME_COMM_RECEIVE_PACKETS: Callee = Callee {
        addr: 0x0025_7cd8,
        f: ee::s06::f_00257cd8,
    };

    pub const C_GAME_COMM_FLUSH_SEND_QUEUE: Callee = Callee {
        addr: 0x0025_7dc0,
        f: ee::s06::f_00257dc0,
    };

    pub const C_GAME_COMM_RECV_BULK_DATA: Callee = Callee {
        addr: 0x0025_81f8,
        f: ee::s06::f_002581f8,
    };

    pub const C_GAME_COMM_SEND_BULK_DATA: Callee = Callee {
        addr: 0x0025_82a0,
        f: ee::s06::f_002582a0,
    };

    pub const C_GAME_COMM_PROCESS_CONTROL_PACKETS: Callee = Callee {
        addr: 0x0025_7f98,
        f: ee::s06::f_00257f98,
    };

    pub const C_GAME_COMM_IS_TIMER_A124_IDLE: Callee = Callee {
        addr: 0x0025_81d8,
        f: ee::s06::f_002581d8,
    };

    pub const C_GAME_COMM_SET_TIMER_A124: Callee = Callee {
        addr: 0x0025_81e8,
        f: ee::s06::f_002581e8,
    };

    pub const C_GAME_COMM_IS_TIMER_B12C_IDLE: Callee = Callee {
        addr: 0x0025_8280,
        f: ee::s06::f_00258280,
    };

    pub const C_GAME_COMM_SET_TIMER_B12C: Callee = Callee {
        addr: 0x0025_8290,
        f: ee::s06::f_00258290,
    };

    pub const C_GAME_COMM_CHECK_PEER_TIMEOUT: Callee = Callee {
        addr: 0x0025_7a80,
        f: ee::s06::f_00257a80,
    };

    pub const C_GAME_COMM_UPDATE_WAIT_POPUP: Callee = Callee {
        addr: 0x0025_8cb0,
        f: ee::s06::f_00258cb0,
    };

    pub const EA_MEM_COPY: Callee = Callee {
        addr: 0x003e_6574,
        f: ee::s14::f_003e6574,
    };

    pub const BE_NETWORK_INT_PACK_PLAYER_DATA: Callee = Callee {
        addr: 0x0014_e2c8,
        f: ee::s01::f_0014e2c8,
    };

    pub const BE_NETWORK_INT_UNPACK_PLAYER_DATA: Callee = Callee {
        addr: 0x0014_e5c8,
        f: ee::s01::f_0014e5c8,
    };

    pub const C_GAME_COMM_POP_PACKET: Callee = Callee {
        addr: 0x0025_7bd8,
        f: ee::s06::f_00257bd8,
    };
}

/// `cGameComm_Update` (0x002570d8): Run one game-comm update: ping countdown and peer ping/pong,
/// frame-time and countdown ticks, packet receive/flush/bulk/control, then the connection-state
/// machine. Fixed ping loops with event checks plus a jump-table state dispatch.
pub fn c_game_comm_update(c: &mut Cpu) {
    guest(c, |c| {
        let mut pc: u32 = c.pc;
        loop {
            match pc {
                0x002570d8 => {
                    c.cycles += 9;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x160));
                    c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x150));
                    c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x140));
                    c.g[S0][0] = c.g[A0][0];
                    c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x130));
                    c.sd((c.g[SP][0] as u32).wrapping_add(0x120), c.g[RA][0]);
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x138));
                    let t = (c.g[V0][0] as i64) <= 0;
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x1));
                    if t {
                        pc = 0x00257218;
                        continue;
                    }
                    pc = 0x002570fc;
                    continue;
                }
                0x002570fc => {
                    c.cycles += 4;
                    c.sw((c.g[S0][0] as u32).wrapping_add(0x138), c.g[V0][0]);
                    c.g[S2][0] = sx((c.g[SP][0] as u32).wrapping_add(0x110));
                    let t = true;
                    c.g[S1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x100));
                    if t {
                        pc = 0x0025718c;
                        continue;
                    }
                    pc = 0x0025710c;
                    continue;
                }
                0x0025710c => {
                    c.cycles += 1;
                    pc = 0x00257110;
                    continue;
                }
                0x00257110 => {
                    c.cycles += 7;
                    c.g[A0][0] = c.g[SP][0];
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1380));
                    c.g[RA][0] = sx(0x00257120);
                    c.g[A2][0] = 0xd;
                    callee::STRNCMP.call(c, 0x00257120)?;
                    c.g[V1][0] = c.g[V0][0];
                    let t = c.g[V1][0] != 0u64;
                    c.g[V0][0] = 0x100;
                    if t {
                        pc = 0x00257190;
                        continue;
                    }
                    pc = 0x0025712c;
                    continue;
                }
                0x0025712c => {
                    c.cycles += 5;
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0xb8));
                    c.g[A2][0] = c.g[V0][0];
                    c.g[V0][0] = ((c.g[V1][0] as i64) < (c.g[V0][0] as i64)) as u64;
                    let t = c.g[V0][0] == 0u64;
                    c.g[A1][0] = 0u64;
                    if t {
                        pc = 0x00257180;
                        continue;
                    }
                    pc = 0x00257140;
                    continue;
                }
                0x00257140 => {
                    c.cycles += 4;
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0xc4));
                    c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x108));
                    let t = c.g[V0][0] == c.g[A0][0];
                    c.g[V0][0] = 0x1;
                    if t {
                        pc = 0x00257178;
                        continue;
                    }
                    pc = 0x00257150;
                    continue;
                }
                0x00257150 => {
                    c.cycles += 2;
                    c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1));
                    pc = 0x00257158;
                    continue;
                }
                0x00257158 => {
                    c.cycles += 3;
                    c.g[V0][0] = ((c.g[A1][0] as i64) < (c.g[A2][0] as i64)) as u64;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = sx((c.g[A1][0] as u32) << 2);
                    if t {
                        pc = 0x00257180;
                        continue;
                    }
                    pc = 0x00257164;
                    continue;
                }
                0x00257164 => {
                    c.cycles += 4;
                    c.g[V0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.g[V1][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0xc4));
                    if c.g[V1][0] != c.g[A0][0] {
                        c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1));
                        if c.cycles >= c.next_event {
                            c.pc = 0x00257158;
                            if c.event() {
                                return Ok(());
                            }
                        }
                        pc = 0x00257158;
                        continue;
                    }
                    pc = 0x00257174;
                    continue;
                }
                0x00257174 => {
                    c.cycles += 1;
                    c.g[V0][0] = 0x1;
                    pc = 0x00257178;
                    continue;
                }
                0x00257178 => {
                    c.cycles += 2;
                    c.sw((c.g[S0][0] as u32).wrapping_add(0x138), 0u64);
                    c.sw((c.g[S0][0] as u32).wrapping_add(0x13c), c.g[V0][0]);
                    pc = 0x00257180;
                    continue;
                }
                0x00257180 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x138));
                    if (c.g[V0][0] as i64) <= 0 {
                        c.lwc1(0, (c.g[S0][0] as u32).wrapping_add(0xb0));
                        pc = 0x0025721c;
                        continue;
                    }
                    pc = 0x0025718c;
                    continue;
                }
                0x0025718c => {
                    c.cycles += 1;
                    c.g[V0][0] = 0x100;
                    pc = 0x00257190;
                    continue;
                }
                0x00257190 => {
                    c.cycles += 8;
                    c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x140));
                    c.sw((c.g[SP][0] as u32).wrapping_add(0x110), c.g[V0][0]);
                    c.g[A1][0] = c.g[SP][0];
                    c.g[A2][0] = c.g[S2][0];
                    c.g[RA][0] = sx(0x002571a8);
                    c.g[A3][0] = c.g[S1][0];
                    callee::PROTO_PING_RESPONSE.call(c, 0x002571a8)?;
                    let t = c.g[V0][0] != 0u64;
                    c.g[A1][0] = 0x480000;
                    if t {
                        if c.cycles >= c.next_event {
                            c.pc = 0x00257110;
                            if c.event() {
                                return Ok(());
                            }
                        }
                        pc = 0x00257110;
                        continue;
                    }
                    pc = 0x002571b0;
                    continue;
                }
                0x002571b0 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x138));
                    if (c.g[V0][0] as i64) <= 0 {
                        c.lwc1(0, (c.g[S0][0] as u32).wrapping_add(0xb0));
                        pc = 0x0025721c;
                        continue;
                    }
                    pc = 0x002571bc;
                    continue;
                }
                0x002571bc => {
                    c.cycles += 4;
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0xb8));
                    c.g[V0][0] = ((c.g[V0][0] as i64) < 4i64) as u64;
                    if c.g[V0][0] == 0u64 {
                        c.lwc1(0, (c.g[S0][0] as u32).wrapping_add(0xb0));
                        pc = 0x0025721c;
                        continue;
                    }
                    pc = 0x002571cc;
                    continue;
                }
                0x002571cc => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0xbc));
                    let t = (c.g[V0][0] as i64) <= 0;
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x1));
                    if t {
                        pc = 0x002571e0;
                        continue;
                    }
                    pc = 0x002571d8;
                    continue;
                }
                0x002571d8 => {
                    c.cycles += 2;
                    let t = true;
                    c.sw((c.g[S0][0] as u32).wrapping_add(0xbc), c.g[V0][0]);
                    if t {
                        pc = 0x00257218;
                        continue;
                    }
                    pc = 0x002571e0;
                    continue;
                }
                0x002571e0 => {
                    c.cycles += 14;
                    c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x140));
                    c.g[A2][0] = 0x480000;
                    c.g[A1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0xc0));
                    c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(0x1380));
                    c.g[RA][0] = sx(0x002571f8);
                    c.g[A3][0] = 0xe;
                    callee::PROTO_PING_REQUEST.call(c, 0x002571f8)?;
                    c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0xb8));
                    c.g[A1][0] = 0x4;
                    c.g[V1][0] = sx((c.g[A0][0] as u32) << 2);
                    c.g[V1][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[V1][0] as u32));
                    c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(0x1));
                    c.sw((c.g[V1][0] as u32).wrapping_add(0xc4), c.g[V0][0]);
                    c.sw((c.g[S0][0] as u32).wrapping_add(0xb8), c.g[A0][0]);
                    c.sw((c.g[S0][0] as u32).wrapping_add(0xbc), c.g[A1][0]);
                    pc = 0x00257218;
                    continue;
                }
                0x00257218 => {
                    c.cycles += 1;
                    c.lwc1(0, (c.g[S0][0] as u32).wrapping_add(0xb0));
                    pc = 0x0025721c;
                    continue;
                }
                0x0025721c => {
                    c.cycles += 7;
                    c.lwc1(1, (c.g[GP][0] as u32).wrapping_sub(0x4b78));
                    c.mtc1(0, 2);
                    c.sub_s(0, 0, 1);
                    c.c_lt_s(0, 2);
                    let t = !c.fcc();
                    c.swc1(0, (c.g[S0][0] as u32).wrapping_add(0xb0));
                    if t {
                        pc = 0x0025723c;
                        continue;
                    }
                    pc = 0x00257238;
                    continue;
                }
                0x00257238 => {
                    c.cycles += 1;
                    c.swc1(2, (c.g[S0][0] as u32).wrapping_add(0xb0));
                    pc = 0x0025723c;
                    continue;
                }
                0x0025723c => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x3fc));
                    let t = (c.g[V0][0] as i64) <= 0;
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x1));
                    if t {
                        pc = 0x0025724c;
                        continue;
                    }
                    pc = 0x00257248;
                    continue;
                }
                0x00257248 => {
                    c.cycles += 1;
                    c.sw((c.g[S0][0] as u32).wrapping_add(0x3fc), c.g[V0][0]);
                    pc = 0x0025724c;
                    continue;
                }
                0x0025724c => {
                    c.cycles += 8;
                    c.g[RA][0] = sx(0x00257254);
                    c.g[A0][0] = c.g[S0][0];
                    callee::C_GAME_COMM_UPDATE_WAIT_POPUP.call(c, 0x00257254)?;
                    c.g[RA][0] = sx(0x0025725c);
                    c.g[A0][0] = c.g[S0][0];
                    callee::C_GAME_COMM_TICK_COUNTDOWNS.call(c, 0x0025725c)?;
                    c.g[RA][0] = sx(0x00257264);
                    c.g[A0][0] = c.g[S0][0];
                    callee::C_GAME_COMM_CHECK_CONNECTION.call(c, 0x00257264)?;
                    if c.g[V0][0] != 0u64 {
                        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x150));
                        pc = 0x002575fc;
                        continue;
                    }
                    pc = 0x0025726c;
                    continue;
                }
                0x0025726c => {
                    c.cycles += 14;
                    c.g[RA][0] = sx(0x00257274);
                    c.g[A0][0] = c.g[S0][0];
                    callee::C_GAME_COMM_RECEIVE_PACKETS.call(c, 0x00257274)?;
                    c.g[RA][0] = sx(0x0025727c);
                    c.g[A0][0] = c.g[S0][0];
                    callee::C_GAME_COMM_FLUSH_SEND_QUEUE.call(c, 0x0025727c)?;
                    c.g[RA][0] = sx(0x00257284);
                    c.g[A0][0] = c.g[S0][0];
                    callee::C_GAME_COMM_RECV_BULK_DATA.call(c, 0x00257284)?;
                    c.g[RA][0] = sx(0x0025728c);
                    c.g[A0][0] = c.g[S0][0];
                    callee::C_GAME_COMM_SEND_BULK_DATA.call(c, 0x0025728c)?;
                    c.g[RA][0] = sx(0x00257294);
                    c.g[A0][0] = c.g[S0][0];
                    callee::C_GAME_COMM_PROCESS_CONTROL_PACKETS.call(c, 0x00257294)?;
                    c.g[RA][0] = sx(0x0025729c);
                    c.g[A0][0] = c.g[S0][0];
                    callee::C_GAME_COMM_CHECK_CONNECTION.call(c, 0x0025729c)?;
                    if c.g[V0][0] != 0u64 {
                        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x150));
                        pc = 0x002575fc;
                        continue;
                    }
                    pc = 0x002572a4;
                    continue;
                }
                0x002572a4 => {
                    c.cycles += 8;
                    c.g[V0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                    c.g[A1][0] = 0x7;
                    c.g[RA][0] = sx(0x002572b4);
                    c.g[A0][0] = c.lw((c.g[V0][0] as u32).wrapping_add(0x78));
                    callee::BE_LIBRARY_GET_INTERFACE.call(c, 0x002572b4)?;
                    c.g[S1][0] = c.g[V0][0];
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x44));
                    let t = c.g[V0][0] == 0u64;
                    c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x70));
                    if t {
                        pc = 0x002573b8;
                        continue;
                    }
                    pc = 0x002572c4;
                    continue;
                }
                0x002572c4 => {
                    c.cycles += 3;
                    c.g[V0][0] = (c.g[V1][0] < 0x10u64) as u64;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = 0x480000;
                    if t {
                        pc = 0x002575f8;
                        continue;
                    }
                    pc = 0x002572d0;
                    continue;
                }
                0x002572d0 => {
                    c.cycles += 6;
                    c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x510));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.g[A0][0] = c.lw(c.g[V1][0] as u32);
                    let t = c.g[A0][0] as u32;
                    pc = t;
                    continue;
                }
                0x002572e8 => {
                    c.cycles += 4;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[A1][0] = sx((c.g[S0][0] as u32).wrapping_add(0xd4));
                    let t = true;
                    c.g[A2][0] = 0x2c;
                    if t {
                        pc = 0x00257448;
                        continue;
                    }
                    pc = 0x002572f8;
                    continue;
                }
                0x002572f8 => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x00257300);
                    c.g[A0][0] = c.g[S0][0];
                    callee::C_GAME_COMM_IS_TIMER_B12C_IDLE.call(c, 0x00257300)?;
                    if c.g[V0][0] == 0u64 {
                        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x150));
                        pc = 0x002575fc;
                        continue;
                    }
                    pc = 0x00257308;
                    continue;
                }
                0x00257308 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A0][0] = c.g[S0][0];
                    if t {
                        pc = 0x002573e0;
                        continue;
                    }
                    pc = 0x00257310;
                    continue;
                }
                0x00257310 => {
                    c.cycles += 4;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[A1][0] = sx((c.g[S0][0] as u32).wrapping_add(0x100));
                    let t = true;
                    c.g[A2][0] = 0x14;
                    if t {
                        pc = 0x002573fc;
                        continue;
                    }
                    pc = 0x00257320;
                    continue;
                }
                0x00257320 => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x00257328);
                    c.g[A0][0] = c.g[S0][0];
                    callee::C_GAME_COMM_IS_TIMER_A124_IDLE.call(c, 0x00257328)?;
                    if c.g[V0][0] == 0u64 {
                        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x150));
                        pc = 0x002575fc;
                        continue;
                    }
                    pc = 0x00257330;
                    continue;
                }
                0x00257330 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A0][0] = c.g[S0][0];
                    if t {
                        pc = 0x002574d0;
                        continue;
                    }
                    pc = 0x00257338;
                    continue;
                }
                0x00257338 => {
                    c.cycles += 4;
                    c.g[A2][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x3ec));
                    c.g[A0][0] = c.g[S1][0];
                    let t = true;
                    c.g[A1][0] = 0u64;
                    if t {
                        pc = 0x002574ec;
                        continue;
                    }
                    pc = 0x00257348;
                    continue;
                }
                0x00257348 => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x00257350);
                    c.g[A0][0] = c.g[S0][0];
                    callee::C_GAME_COMM_IS_TIMER_A124_IDLE.call(c, 0x00257350)?;
                    if c.g[V0][0] == 0u64 {
                        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x150));
                        pc = 0x002575fc;
                        continue;
                    }
                    pc = 0x00257358;
                    continue;
                }
                0x00257358 => {
                    c.cycles += 6;
                    c.g[A2][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x3ec));
                    c.g[A0][0] = c.g[S1][0];
                    c.g[RA][0] = sx(0x00257368);
                    c.g[A1][0] = 0x1;
                    callee::BE_NETWORK_INT_UNPACK_PLAYER_DATA.call(c, 0x00257368)?;
                    let t = true;
                    c.g[A0][0] = c.g[S0][0];
                    if t {
                        pc = 0x00257574;
                        continue;
                    }
                    pc = 0x00257370;
                    continue;
                }
                0x00257370 => {
                    c.cycles += 7;
                    c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x238));
                    c.g[RA][0] = sx(0x0025737c);
                    c.g[A1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x6c));
                    callee::C_COMM_SYSTEM_GET_CHANNEL_LATENCY.call(c, 0x0025737c)?;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[A1][0] = sx((c.g[S0][0] as u32).wrapping_add(0x114));
                    let t = true;
                    c.swc1(0, (c.g[S0][0] as u32).wrapping_add(0x114));
                    if t {
                        pc = 0x0025759c;
                        continue;
                    }
                    pc = 0x0025738c;
                    continue;
                }
                0x0025738c => {
                    c.cycles += 3;
                    c.g[A0][0] = c.g[S0][0];
                    let t = true;
                    c.g[A1][0] = sx((c.g[S0][0] as u32).wrapping_add(0x118));
                    if t {
                        pc = 0x00257544;
                        continue;
                    }
                    pc = 0x00257398;
                    continue;
                }
                0x00257398 => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x002573a0);
                    c.g[A0][0] = c.g[S0][0];
                    callee::C_GAME_COMM_IS_TIMER_A124_IDLE.call(c, 0x002573a0)?;
                    let t = true;
                    if t {
                        pc = 0x002575c0;
                        continue;
                    }
                    pc = 0x002573a8;
                    continue;
                }
                0x002573a8 => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x002573b0);
                    c.g[A0][0] = c.g[S0][0];
                    callee::C_GAME_COMM_CHECK_PEER_TIMEOUT.call(c, 0x002573b0)?;
                    let t = true;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x150));
                    if t {
                        pc = 0x002575fc;
                        continue;
                    }
                    pc = 0x002573b8;
                    continue;
                }
                0x002573b8 => {
                    c.cycles += 3;
                    c.g[V0][0] = (c.g[V1][0] < 0x10u64) as u64;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = 0x480000;
                    if t {
                        pc = 0x002575f8;
                        continue;
                    }
                    pc = 0x002573c4;
                    continue;
                }
                0x002573c4 => {
                    c.cycles += 6;
                    c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x550));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.g[A0][0] = c.lw(c.g[V1][0] as u32);
                    let t = c.g[A0][0] as u32;
                    pc = t;
                    continue;
                }
                0x002573dc => {
                    c.cycles += 1;
                    c.g[A0][0] = c.g[S0][0];
                    pc = 0x002573e0;
                    continue;
                }
                0x002573e0 => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x002573e8);
                    c.g[A1][0] = 0x3;
                    callee::C_GAME_COMM_SET_STATE.call(c, 0x002573e8)?;
                    let t = true;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x150));
                    if t {
                        pc = 0x002575fc;
                        continue;
                    }
                    pc = 0x002573f0;
                    continue;
                }
                0x002573f0 => {
                    c.cycles += 3;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[A1][0] = sx((c.g[S0][0] as u32).wrapping_add(0xd4));
                    c.g[A2][0] = 0x2c;
                    pc = 0x002573fc;
                    continue;
                }
                0x002573fc => {
                    c.cycles += 7;
                    callee::C_GAME_COMM_SET_TIMER_A124.call(c, 0x00257404)?;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x00257410);
                    c.g[A1][0] = 0x4;
                    callee::C_GAME_COMM_SET_STATE.call(c, 0x00257410)?;
                    let t = true;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x150));
                    if t {
                        pc = 0x002575fc;
                        continue;
                    }
                    pc = 0x00257418;
                    continue;
                }
                0x00257418 => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x00257420);
                    c.g[A0][0] = c.g[S0][0];
                    callee::C_GAME_COMM_IS_TIMER_A124_IDLE.call(c, 0x00257420)?;
                    if c.g[V0][0] == 0u64 {
                        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x150));
                        pc = 0x002575fc;
                        continue;
                    }
                    pc = 0x00257428;
                    continue;
                }
                0x00257428 => {
                    c.cycles += 5;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x00257434);
                    c.g[A1][0] = 0x1;
                    callee::C_GAME_COMM_SET_STATE.call(c, 0x00257434)?;
                    let t = true;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x150));
                    if t {
                        pc = 0x002575fc;
                        continue;
                    }
                    pc = 0x0025743c;
                    continue;
                }
                0x0025743c => {
                    c.cycles += 3;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[A1][0] = sx((c.g[S0][0] as u32).wrapping_add(0x100));
                    c.g[A2][0] = 0x14;
                    pc = 0x00257448;
                    continue;
                }
                0x00257448 => {
                    c.cycles += 7;
                    callee::C_GAME_COMM_SET_TIMER_B12C.call(c, 0x00257450)?;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x0025745c);
                    c.g[A1][0] = 0x2;
                    callee::C_GAME_COMM_SET_STATE.call(c, 0x0025745c)?;
                    let t = true;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x150));
                    if t {
                        pc = 0x002575fc;
                        continue;
                    }
                    pc = 0x00257464;
                    continue;
                }
                0x00257464 => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x0025746c);
                    c.g[A0][0] = c.g[S0][0];
                    callee::C_GAME_COMM_IS_TIMER_B12C_IDLE.call(c, 0x0025746c)?;
                    if c.g[V0][0] == 0u64 {
                        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x150));
                        pc = 0x002575fc;
                        continue;
                    }
                    pc = 0x00257474;
                    continue;
                }
                0x00257474 => {
                    c.cycles += 5;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x00257480);
                    c.g[A1][0] = 0x7;
                    callee::C_GAME_COMM_SET_STATE.call(c, 0x00257480)?;
                    let t = true;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x150));
                    if t {
                        pc = 0x002575fc;
                        continue;
                    }
                    pc = 0x00257488;
                    continue;
                }
                0x00257488 => {
                    c.cycles += 9;
                    c.g[A1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x3ec));
                    c.g[A0][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x00257498);
                    c.g[A2][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x3f0));
                    callee::C_GAME_COMM_SET_TIMER_A124.call(c, 0x00257498)?;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x002574a4);
                    c.g[A1][0] = 0x8;
                    callee::C_GAME_COMM_SET_STATE.call(c, 0x002574a4)?;
                    let t = true;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x150));
                    if t {
                        pc = 0x002575fc;
                        continue;
                    }
                    pc = 0x002574ac;
                    continue;
                }
                0x002574ac => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x002574b4);
                    c.g[A0][0] = c.g[S0][0];
                    callee::C_GAME_COMM_IS_TIMER_A124_IDLE.call(c, 0x002574b4)?;
                    if c.g[V0][0] == 0u64 {
                        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x150));
                        pc = 0x002575fc;
                        continue;
                    }
                    pc = 0x002574bc;
                    continue;
                }
                0x002574bc => {
                    c.cycles += 5;
                    c.g[A2][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x3ec));
                    c.g[A0][0] = c.g[S1][0];
                    c.g[RA][0] = sx(0x002574cc);
                    c.g[A1][0] = 0u64;
                    callee::BE_NETWORK_INT_UNPACK_PLAYER_DATA.call(c, 0x002574cc)?;
                    c.g[A0][0] = c.g[S0][0];
                    pc = 0x002574d0;
                    continue;
                }
                0x002574d0 => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x002574d8);
                    c.g[A1][0] = 0x5;
                    callee::C_GAME_COMM_SET_STATE.call(c, 0x002574d8)?;
                    let t = true;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x150));
                    if t {
                        pc = 0x002575fc;
                        continue;
                    }
                    pc = 0x002574e0;
                    continue;
                }
                0x002574e0 => {
                    c.cycles += 3;
                    c.g[A2][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x3ec));
                    c.g[A0][0] = c.g[S1][0];
                    c.g[A1][0] = 0x1;
                    pc = 0x002574ec;
                    continue;
                }
                0x002574ec => {
                    c.cycles += 11;
                    callee::BE_NETWORK_INT_PACK_PLAYER_DATA.call(c, 0x002574f4)?;
                    c.g[A1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x3ec));
                    c.g[A0][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x00257504);
                    c.g[A2][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x3f0));
                    callee::C_GAME_COMM_SET_TIMER_B12C.call(c, 0x00257504)?;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x00257510);
                    c.g[A1][0] = 0x6;
                    callee::C_GAME_COMM_SET_STATE.call(c, 0x00257510)?;
                    let t = true;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x150));
                    if t {
                        pc = 0x002575fc;
                        continue;
                    }
                    pc = 0x00257518;
                    continue;
                }
                0x00257518 => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x00257520);
                    c.g[A0][0] = c.g[S0][0];
                    callee::C_GAME_COMM_IS_TIMER_B12C_IDLE.call(c, 0x00257520)?;
                    if c.g[V0][0] == 0u64 {
                        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x150));
                        pc = 0x002575fc;
                        continue;
                    }
                    pc = 0x00257528;
                    continue;
                }
                0x00257528 => {
                    c.cycles += 5;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x00257534);
                    c.g[A1][0] = 0xb;
                    callee::C_GAME_COMM_SET_STATE.call(c, 0x00257534)?;
                    let t = true;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x150));
                    if t {
                        pc = 0x002575fc;
                        continue;
                    }
                    pc = 0x0025753c;
                    continue;
                }
                0x0025753c => {
                    c.cycles += 2;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[A1][0] = sx((c.g[S0][0] as u32).wrapping_add(0x114));
                    pc = 0x00257544;
                    continue;
                }
                0x00257544 => {
                    c.cycles += 7;
                    c.g[RA][0] = sx(0x0025754c);
                    c.g[A2][0] = 0x4;
                    callee::C_GAME_COMM_SET_TIMER_A124.call(c, 0x0025754c)?;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x00257558);
                    c.g[A1][0] = 0xc;
                    callee::C_GAME_COMM_SET_STATE.call(c, 0x00257558)?;
                    let t = true;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x150));
                    if t {
                        pc = 0x002575fc;
                        continue;
                    }
                    pc = 0x00257560;
                    continue;
                }
                0x00257560 => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x00257568);
                    c.g[A0][0] = c.g[S0][0];
                    callee::C_GAME_COMM_IS_TIMER_A124_IDLE.call(c, 0x00257568)?;
                    if c.g[V0][0] == 0u64 {
                        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x150));
                        pc = 0x002575fc;
                        continue;
                    }
                    pc = 0x00257570;
                    continue;
                }
                0x00257570 => {
                    c.cycles += 1;
                    c.g[A0][0] = c.g[S0][0];
                    pc = 0x00257574;
                    continue;
                }
                0x00257574 => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x0025757c);
                    c.g[A1][0] = 0x9;
                    callee::C_GAME_COMM_SET_STATE.call(c, 0x0025757c)?;
                    let t = true;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x150));
                    if t {
                        pc = 0x002575fc;
                        continue;
                    }
                    pc = 0x00257584;
                    continue;
                }
                0x00257584 => {
                    c.cycles += 6;
                    c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x238));
                    c.g[RA][0] = sx(0x00257590);
                    c.g[A1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x6c));
                    callee::C_COMM_SYSTEM_GET_CHANNEL_LATENCY.call(c, 0x00257590)?;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[A1][0] = sx((c.g[S0][0] as u32).wrapping_add(0x118));
                    c.swc1(0, (c.g[S0][0] as u32).wrapping_add(0x118));
                    pc = 0x0025759c;
                    continue;
                }
                0x0025759c => {
                    c.cycles += 7;
                    c.g[RA][0] = sx(0x002575a4);
                    c.g[A2][0] = 0x4;
                    callee::C_GAME_COMM_SET_TIMER_B12C.call(c, 0x002575a4)?;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x002575b0);
                    c.g[A1][0] = 0xa;
                    callee::C_GAME_COMM_SET_STATE.call(c, 0x002575b0)?;
                    let t = true;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x150));
                    if t {
                        pc = 0x002575fc;
                        continue;
                    }
                    pc = 0x002575b8;
                    continue;
                }
                0x002575b8 => {
                    c.cycles += 2;
                    c.g[RA][0] = sx(0x002575c0);
                    c.g[A0][0] = c.g[S0][0];
                    callee::C_GAME_COMM_IS_TIMER_B12C_IDLE.call(c, 0x002575c0)?;
                    pc = 0x002575c0;
                    continue;
                }
                0x002575c0 => {
                    c.cycles += 2;
                    if c.g[V0][0] == 0u64 {
                        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x150));
                        pc = 0x002575fc;
                        continue;
                    }
                    pc = 0x002575c8;
                    continue;
                }
                0x002575c8 => {
                    c.cycles += 5;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x002575d4);
                    c.g[A1][0] = 0xd;
                    callee::C_GAME_COMM_SET_STATE.call(c, 0x002575d4)?;
                    let t = true;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x150));
                    if t {
                        pc = 0x002575fc;
                        continue;
                    }
                    pc = 0x002575dc;
                    continue;
                }
                0x002575dc => {
                    c.cycles += 5;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[RA][0] = sx(0x002575e8);
                    c.g[A1][0] = 0xe;
                    callee::C_GAME_COMM_SET_STATE.call(c, 0x002575e8)?;
                    let t = true;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x150));
                    if t {
                        pc = 0x002575fc;
                        continue;
                    }
                    pc = 0x002575f0;
                    continue;
                }
                0x002575f0 => {
                    c.cycles += 2;
                    c.g[RA][0] = sx(0x002575f8);
                    c.g[A0][0] = c.g[S0][0];
                    callee::C_GAME_COMM_CHECK_PEER_TIMEOUT.call(c, 0x002575f8)?;
                    pc = 0x002575f8;
                    continue;
                }
                0x002575f8 => {
                    c.cycles += 1;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x150));
                    pc = 0x002575fc;
                    continue;
                }
                0x002575fc => {
                    c.cycles += 5;
                    c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x140));
                    c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x130));
                    c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x120));
                    let t = c.g[RA][0] as u32;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x160));
                    c.pc = t;
                    return Ok(());
                }
                _ => {
                    c.jump_out(pc, 0x002570d8, 0x00257610);
                    return Ok(());
                }
            }
        }
    })
}

/// `cGameComm_SendPacket` (0x00257e98): Queue one packet for sending through the channel.
/// Straight-line dispatch.
pub fn c_game_comm_send_packet(c: &mut Cpu) {
    guest(c, |c| {
        'b_257f78: {
            'b_257ed0: {
                c.cycles += 12;
                c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x140));
                c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x130));
                c.sq(17, (c.g[SP][0] as u32).wrapping_add(0x120));
                c.g[S0][0] = c.g[A3][0];
                c.sq(18, (c.g[SP][0] as u32).wrapping_add(0x110));
                c.g[S1][0] = c.g[A0][0];
                c.sq(19, (c.g[SP][0] as u32).wrapping_add(0x100));
                c.g[S2][0] = c.g[A1][0];
                c.sd((c.g[SP][0] as u32).wrapping_add(0xf0), c.g[RA][0]);
                c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x4));
                let t = c.g[V0][0] == 0u64;
                c.g[S3][0] = c.g[A2][0];
                if t {
                    break 'b_257ed0;
                } else {
                    c.cycles += 2;
                    c.g[V0][0] = 0u64;
                    break 'b_257f78;
                }
            }
            'b_257f20: {
                c.cycles += 14;
                c.g[RA][0] = sx(0x00257ed8);
                c.g[A0][0] = c.g[S1][0];
                callee::C_GAME_COMM_FLUSH_SEND_QUEUE.call(c, 0x00257ed8)?;
                c.g[V0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x4));
                c.sb(c.g[SP][0] as u32, c.g[S2][0]);
                c.sh((c.g[SP][0] as u32).wrapping_add(0x2), c.g[V0][0]);
                c.g[A1][0] = c.g[S3][0];
                c.g[A2][0] = c.g[S0][0];
                c.sb((c.g[SP][0] as u32).wrapping_add(0x1), 0u64);
                c.g[RA][0] = sx(0x00257ef8);
                c.g[A0][0] = c.g[SP][0] | 0x4;
                callee::EA_MEM_COPY.call(c, 0x00257ef8)?;
                c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x368));
                c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x364));
                let t = c.g[V1][0] != c.g[V0][0];
                c.g[A3][0] = c.lhu((c.g[SP][0] as u32).wrapping_add(0x2));
                if t {
                    break 'b_257f20;
                } else {
                    c.cycles += 6;
                    c.g[A2][0] = c.g[SP][0];
                    c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x238));
                    c.g[RA][0] = sx(0x00257f18);
                    c.g[A1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x6c));
                    callee::C_COMM_SYSTEM_CHANNEL_SEND.call(c, 0x00257f18)?;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0x1;
                    if t {
                        break 'b_257f78;
                    } else {
                        break 'b_257f20;
                    }
                }
            }
            c.cycles += 22;
            c.g[RA][0] = sx(0x00257f28);
            c.g[A0][0] = c.g[S1][0];
            callee::C_GAME_COMM_ALLOC_PACKET.call(c, 0x00257f28)?;
            c.g[S0][0] = c.g[V0][0];
            c.g[A2][0] = c.lhu((c.g[SP][0] as u32).wrapping_add(0x2));
            c.g[A0][0] = c.g[S0][0];
            c.g[RA][0] = sx(0x00257f3c);
            c.g[A1][0] = c.g[SP][0];
            callee::EA_MEM_COPY.call(c, 0x00257f3c)?;
            c.g[A2][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x364));
            c.g[A0][0] = 0xffffffffffffffff;
            c.g[V0][0] = 0x1;
            c.g[A1][0] = c.g[A2][0];
            c.g[A0][0] = ((c.g[A0][0] as i64) < (c.g[A1][0] as i64)) as u64;
            c.g[V1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x1f));
            if c.g[A0][0] != 0 {
                c.g[V1][0] = c.g[A1][0];
            }
            c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_add(0x1));
            c.g[V1][0] = sx(((c.g[V1][0] as u32) as i32 >> 5) as u32);
            c.sw((c.g[S1][0] as u32).wrapping_add(0x364), c.g[A2][0]);
            c.g[A0][0] = sx((c.g[V1][0] as u32) << 5);
            c.g[V1][0] = sx((c.g[A1][0] as u32).wrapping_sub(c.g[A0][0] as u32));
            c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
            c.g[V1][0] = sx((c.g[S1][0] as u32).wrapping_add(c.g[V1][0] as u32));
            c.sw((c.g[V1][0] as u32).wrapping_add(0x36c), c.g[S0][0]);
            break 'b_257f78;
        }
        c.cycles += 7;
        c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x130));
        c.lq(17, (c.g[SP][0] as u32).wrapping_add(0x120));
        c.lq(18, (c.g[SP][0] as u32).wrapping_add(0x110));
        c.lq(19, (c.g[SP][0] as u32).wrapping_add(0x100));
        c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0xf0));
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x140));
        c.pc = t;
        return Ok(());
    })
}

/// `cGameComm_ProcessControlPackets` (0x00257f98): Drain control packets through the jump table.
/// Bounded drain loop with an event check.
pub fn c_game_comm_process_control_packets(c: &mut Cpu) {
    guest(c, |c| {
        let mut pc: u32 = c.pc;
        loop {
            match pc {
                0x00257f98 => {
                    c.cycles += 5;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x30));
                    c.sq(16, (c.g[SP][0] as u32).wrapping_add(0x20));
                    c.sd((c.g[SP][0] as u32).wrapping_add(0x10), c.g[RA][0]);
                    let t = true;
                    c.g[S0][0] = c.g[A0][0];
                    if t {
                        pc = 0x00258130;
                        continue;
                    }
                    pc = 0x00257fac;
                    continue;
                }
                0x00257fac => {
                    c.cycles += 1;
                    pc = 0x00257fb0;
                    continue;
                }
                0x00257fb0 => {
                    c.cycles += 3;
                    c.g[V0][0] = (c.g[V1][0] < 0x6u64) as u64;
                    let t = c.g[V0][0] == 0u64;
                    c.g[V0][0] = 0x480000;
                    if t {
                        pc = 0x00258130;
                        continue;
                    }
                    pc = 0x00257fbc;
                    continue;
                }
                0x00257fbc => {
                    c.cycles += 6;
                    c.g[V1][0] = sx((c.g[V1][0] as u32) << 2);
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x590));
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.g[A0][0] = c.lw(c.g[V1][0] as u32);
                    let t = c.g[A0][0] as u32;
                    pc = t;
                    continue;
                }
                0x00257fd4 => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x7c));
                    let t = c.g[V0][0] != 0u64;
                    c.g[V0][0] = 0x1;
                    if t {
                        pc = 0x00257ff8;
                        continue;
                    }
                    pc = 0x00257fe0;
                    continue;
                }
                0x00257fe0 => {
                    c.cycles += 6;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[A1][0] = 0xe4c;
                    c.g[RA][0] = sx(0x00257ff0);
                    c.g[A2][0] = 0x1;
                    callee::C_GAME_COMM_SET_TIMEOUT_TIMER.call(c, 0x00257ff0)?;
                    let t = true;
                    c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x50));
                    if t {
                        pc = 0x00258000;
                        continue;
                    }
                    pc = 0x00257ff8;
                    continue;
                }
                0x00257ff8 => {
                    c.cycles += 2;
                    c.sw((c.g[S0][0] as u32).wrapping_add(0x3f8), c.g[V0][0]);
                    c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x50));
                    pc = 0x00258000;
                    continue;
                }
                0x00258000 => {
                    c.cycles += 7;
                    c.g[V0][0] = 0x1;
                    c.sw((c.g[S0][0] as u32).wrapping_add(0x78), c.g[V0][0]);
                    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(0x1));
                    c.sw((c.g[S0][0] as u32).wrapping_add(0x5c), 0u64);
                    c.sw((c.g[S0][0] as u32).wrapping_add(0x50), c.g[V1][0]);
                    let t = true;
                    c.sw((c.g[S0][0] as u32).wrapping_add(0x3fc), 0u64);
                    if t {
                        pc = 0x00258130;
                        continue;
                    }
                    pc = 0x0025801c;
                    continue;
                }
                0x0025801c => {
                    c.cycles += 4;
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x74));
                    c.sw((c.g[S0][0] as u32).wrapping_add(0x5c), 0u64);
                    let t = c.g[V0][0] == 0u64;
                    c.sw((c.g[S0][0] as u32).wrapping_add(0x78), 0u64);
                    if t {
                        pc = 0x0025803c;
                        continue;
                    }
                    pc = 0x0025802c;
                    continue;
                }
                0x0025802c => {
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x64));
                    let t = (c.g[V0][0] as i64) <= 0;
                    c.g[V0][0] = 0x4b0;
                    if t {
                        pc = 0x0025803c;
                        continue;
                    }
                    pc = 0x00258038;
                    continue;
                }
                0x00258038 => {
                    c.cycles += 1;
                    c.sw((c.g[S0][0] as u32).wrapping_add(0x64), c.g[V0][0]);
                    pc = 0x0025803c;
                    continue;
                }
                0x0025803c => {
                    c.cycles += 5;
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x7c));
                    c.sw((c.g[S0][0] as u32).wrapping_add(0x3f8), 0u64);
                    c.sw((c.g[S0][0] as u32).wrapping_add(0x60), 0u64);
                    let t = c.g[V0][0] != 0u64;
                    c.sw((c.g[S0][0] as u32).wrapping_add(0x84), 0u64);
                    if t {
                        pc = 0x00258068;
                        continue;
                    }
                    pc = 0x00258050;
                    continue;
                }
                0x00258050 => {
                    c.cycles += 6;
                    c.g[A0][0] = c.g[S0][0];
                    c.g[A1][0] = 0x708;
                    c.g[RA][0] = sx(0x00258060);
                    c.g[A2][0] = 0u64;
                    callee::C_GAME_COMM_SET_TIMEOUT_TIMER.call(c, 0x00258060)?;
                    let t = true;
                    c.g[A0][0] = c.g[S0][0];
                    if t {
                        pc = 0x00258134;
                        continue;
                    }
                    pc = 0x00258068;
                    continue;
                }
                0x00258068 => {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x00258070);
                    c.g[A0][0] = c.g[S0][0];
                    callee::C_GAME_COMM_UPDATE_IDLE_KICK_TIMER.call(c, 0x00258070)?;
                    let t = true;
                    c.g[A0][0] = c.g[S0][0];
                    if t {
                        pc = 0x00258134;
                        continue;
                    }
                    pc = 0x00258078;
                    continue;
                }
                0x00258078 => {
                    c.cycles += 3;
                    c.g[V0][0] = 0x1;
                    let t = true;
                    c.sw((c.g[S0][0] as u32).wrapping_add(0x3f4), c.g[V0][0]);
                    if t {
                        pc = 0x00258130;
                        continue;
                    }
                    pc = 0x00258084;
                    continue;
                }
                0x00258084 => {
                    c.cycles += 4;
                    c.g[A1][0] = 0x1;
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x3c));
                    let t = c.g[V0][0] != 0u64;
                    c.sw((c.g[S0][0] as u32).wrapping_add(0x88), c.g[A1][0]);
                    if t {
                        pc = 0x002580b4;
                        continue;
                    }
                    pc = 0x00258094;
                    continue;
                }
                0x00258094 => {
                    c.cycles += 5;
                    c.g[A0][0] = c.lw((c.g[GP][0] as u32).wrapping_sub(0x848));
                    c.g[V1][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x10));
                    c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x18));
                    if c.g[V1][0] == 0u64 {
                        pc = 0x002580a8;
                        continue;
                    }
                    pc = 0x002580a8;
                    continue;
                }
                0x002580a8 => {
                    c.cycles += 3;
                    c.div(0, 2, 3);
                    c.g[V0][0] = c.lo[0];
                    c.sw((c.g[S0][0] as u32).wrapping_add(0x3c), c.g[V0][0]);
                    pc = 0x002580b4;
                    continue;
                }
                0x002580b4 => {
                    c.cycles += 5;
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x4));
                    c.sw((c.g[S0][0] as u32).wrapping_add(0x78), 0u64);
                    c.sw(c.g[S0][0] as u32, 0u64);
                    let t = c.g[V0][0] != 0u64;
                    c.sw((c.g[S0][0] as u32).wrapping_add(0x14), c.g[A1][0]);
                    if t {
                        pc = 0x00258130;
                        continue;
                    }
                    pc = 0x002580c8;
                    continue;
                }
                0x002580c8 => {
                    c.cycles += 4;
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x70));
                    c.g[V0][0] = ((c.g[V0][0] as i64) < 15i64) as u64;
                    if c.g[V0][0] != 0u64 {
                        c.sw((c.g[S0][0] as u32).wrapping_add(0x8c), c.g[A1][0]);
                        pc = 0x00258130;
                        continue;
                    }
                    pc = 0x002580d8;
                    continue;
                }
                0x002580d8 => {
                    c.cycles += 2;
                    let t = true;
                    c.g[A0][0] = c.g[S0][0];
                    if t {
                        pc = 0x00258134;
                        continue;
                    }
                    pc = 0x002580e0;
                    continue;
                }
                0x002580e0 => {
                    c.cycles += 4;
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x58));
                    c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(0x1));
                    let t = true;
                    c.sw((c.g[S0][0] as u32).wrapping_add(0x58), c.g[V0][0]);
                    if t {
                        pc = 0x00258130;
                        continue;
                    }
                    pc = 0x002580f0;
                    continue;
                }
                0x002580f0 => {
                    c.cycles += 9;
                    c.g[V0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x4));
                    c.g[V1][0] = 0x3c;
                    c.g[A0][0] = 0x1;
                    c.g[A1][0] = 0x3c;
                    c.div(0, 2, 3);
                    c.sw((c.g[S0][0] as u32).wrapping_add(0x404), c.g[A0][0]);
                    c.sw((c.g[S0][0] as u32).wrapping_add(0x40c), c.g[V0][0]);
                    if c.g[V1][0] == 0u64 {
                        pc = 0x00258114;
                        continue;
                    }
                    pc = 0x00258114;
                    continue;
                }
                0x00258114 => {
                    c.cycles += 7;
                    c.g[A0][0] = c.lw((c.g[SP][0] as u32).wrapping_add(0x8));
                    c.g[A1][0] = c.lo[0];
                    c.div(0, 5, 3);
                    c.g[V0][0] = c.hi[0];
                    c.g[V0][0] = sx((c.g[V0][0] as u32) << 2);
                    c.g[V0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    c.sw((c.g[V0][0] as u32).wrapping_add(0x500), c.g[A0][0]);
                    pc = 0x00258130;
                    continue;
                }
                0x00258130 => {
                    c.cycles += 1;
                    c.g[A0][0] = c.g[S0][0];
                    pc = 0x00258134;
                    continue;
                }
                0x00258134 => {
                    c.cycles += 6;
                    c.g[A1][0] = 0x3;
                    c.g[A2][0] = c.g[SP][0];
                    c.g[RA][0] = sx(0x00258144);
                    c.g[A3][0] = 0xc;
                    callee::C_GAME_COMM_POP_PACKET.call(c, 0x00258144)?;
                    let t = c.g[V0][0] != 0u64;
                    c.g[V1][0] = c.lbu(c.g[SP][0] as u32);
                    if t {
                        if c.cycles >= c.next_event {
                            c.pc = 0x00257fb0;
                            if c.event() {
                                return Ok(());
                            }
                        }
                        pc = 0x00257fb0;
                        continue;
                    }
                    pc = 0x0025814c;
                    continue;
                }
                0x0025814c => {
                    c.cycles += 4;
                    c.lq(16, (c.g[SP][0] as u32).wrapping_add(0x20));
                    c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x10));
                    let t = c.g[RA][0] as u32;
                    c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x30));
                    c.pc = t;
                    return Ok(());
                }
                _ => {
                    c.jump_out(pc, 0x00257f98, 0x0025815c);
                    return Ok(());
                }
            }
        }
    })
}

pub(crate) mod send_pause_state {}

pub(crate) mod update_idle_kick_timer {}

pub(crate) mod on_race_start_reset {}

pub(crate) mod on_countdown_start {}

pub(crate) mod on_race_start {}

pub(crate) mod on_race_end {}

pub(crate) mod send_resync {}

// ---------------------------------------------------------------------------
// `cGameComm_UpdateWaitPopup` (0x258cb0) constants.

/// Stack frame size of `cGameComm_UpdateWaitPopup`.
pub(crate) const WAIT_POPUP_FRAME: u32 = 0x150;

/// Frame slot holding the caller's `s3` (`self`).
pub(crate) const WAIT_POPUP_S3: u32 = 0x110;

/// Frame slot holding the caller's `s0` (UI manager + 0x18).
pub(crate) const WAIT_POPUP_S0: u32 = 0x140;

/// Frame slot holding the caller's `s1` (string object).
pub(crate) const WAIT_POPUP_S1: u32 = 0x130;

/// Frame slot holding the caller's `s2` (UI state).
pub(crate) const WAIT_POPUP_S2: u32 = 0x120;

/// Frame slot holding the return address.
pub(crate) const WAIT_POPUP_RA: u32 = 0x100;

/// `cGameComm` field: nonzero once the session has closed (clears +0x60).
pub(crate) const WAIT_POPUP_SHOW_WAIT: u32 = 0x84;

/// `cGameComm` field: cleared when the popup closes.
pub(crate) const WAIT_POPUP_RESULT: u32 = 0x60;

/// `cGameComm` field: peer pause flag (matches `game_comm`), tested to
/// pick the lobby message.
pub(crate) const WAIT_POPUP_PEER_PAUSED: u32 = 0x78;

/// `cGameComm` field: popup mode (0 hidden, 1 waiting, 2 counting down).
pub(crate) const WAIT_POPUP_MODE: u32 = 0x98;

/// `cGameComm` field: local pause flag (matches `game_comm`).
pub(crate) const WAIT_POPUP_LOCAL_PAUSED: u32 = 0x74;

/// `cGameComm` field: resume grace left.
pub(crate) const WAIT_POPUP_RESUME_GRACE: u32 = 0x3fc;

/// `void cGameComm_UpdateWaitPopup(cGameComm *self)` (0x258cb0): refresh the
/// net lobby's wait popup. When the session closed, clear the result and
/// hide the popup; otherwise look up the wait UI state and show, update or
/// hide the popup from the pause flags and the popup mode.
pub fn c_game_comm_update_wait_popup(c: &mut Cpu) {
    guest(c, |c| {
        c.cycles += 10;
        let frame = Frame::open(c, WAIT_POPUP_FRAME);
        frame.save(c, S3, WAIT_POPUP_S3);
        frame.save(c, S0, WAIT_POPUP_S0);
        frame.save(c, S1, WAIT_POPUP_S1);
        frame.save(c, S2, WAIT_POPUP_S2);
        frame.save_ra(c, WAIT_POPUP_RA);
        c.g[S3][0] = c.g[A0][0];
        let comm = Addr(r32(c, S3));
        c.g[V0][0] = comm.off(WAIT_POPUP_SHOW_WAIT).lw(c);
        if c.g[V0][0] != 0 {
            comm.off(WAIT_POPUP_RESULT).sw(c, 0);
        }
        'b_258f04: {
            'b_258f00: {
                c.cycles += 5;
                let app = Addr((c.g[GP][0] as u32).wrapping_sub(0x848)).lw(c);
                c.g[V0][0] = app;
                c.g[V1][0] = Addr(app as u32).off(0x84).lw(c);
                // The game module is typed state: this reads it from its block.
                c.release_object(c.g[V1][0] as u32);
                c.g[S0][0] = Addr(c.g[V1][0] as u32).off(0x48).lw(c);
                let no_ui = c.g[S0][0] == 0u64;
                c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(0x18));
                if no_ui {
                    break 'b_258f00;
                }
                c.cycles += 9;
                c.g[A0][0] = sx(0x004a_2ef0);
                callee::STR_HASH.call(c, 0x0025_8cf8)?;
                c.g[A0][0] = c.g[S0][0];
                c.g[A1][0] = c.g[V0][0];
                callee::UI_STATE_MGR_FIND_STATE.call(c, 0x0025_8d04)?;
                c.g[S2][0] = c.g[V0][0];
                if c.g[S2][0] == 0u64 {
                    frame.restore(c, S0, WAIT_POPUP_S0);
                    break 'b_258f04;
                }
                'b_258d98: {
                    'b_258d5c: {
                        c.cycles += 3;
                        c.g[V0][0] = comm.off(WAIT_POPUP_PEER_PAUSED).lw(c);
                        let waiting = c.g[V0][0] == 0u64;
                        c.g[V0][0] = Addr((c.g[GP][0] as u32).wrapping_sub(0x848)).lw(c);
                        if waiting {
                            break 'b_258d5c;
                        }
                        c.cycles += 16;
                        c.g[A0][0] = sx(0x0048_05d8);
                        c.g[S0][0] = Addr(c.g[V0][0] as u32).off(0x8c).lw(c);
                        c.g[S1][0] = Addr(c.g[S0][0] as u32).off(0x4).lw(c);
                        c.g[V0][0] = Addr(c.g[S1][0] as u32).off(0x20).lh(c);
                        c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[V0][0] as u32));
                        callee::STR_HASH.call(c, 0x0025_8d38)?;
                        c.g[V1][0] = Addr(c.g[S1][0] as u32).off(0x24).lw(c);
                        c.g[A0][0] = c.g[S0][0];
                        let resolve = c.g[V1][0] as u32;
                        c.g[A1][0] = c.g[V0][0];
                        call_ptr(c, resolve, 0x0025_8d48)?;
                        c.g[A1][0] = c.g[V0][0];
                        c.g[A0][0] = sx(sp(c));
                        callee::USTR_COPY.call(c, 0x0025_8d54)?;
                        c.g[V1][0] = comm.off(WAIT_POPUP_MODE).lw(c);
                        break 'b_258d98;
                    }
                    c.cycles += 15;
                    c.g[A0][0] = sx(0x0048_05f8);
                    c.g[S0][0] = Addr(c.g[V0][0] as u32).off(0x8c).lw(c);
                    c.g[S1][0] = Addr(c.g[S0][0] as u32).off(0x4).lw(c);
                    c.g[V0][0] = Addr(c.g[S1][0] as u32).off(0x20).lh(c);
                    c.g[S0][0] = sx((c.g[S0][0] as u32).wrapping_add(c.g[V0][0] as u32));
                    callee::STR_HASH.call(c, 0x0025_8d78)?;
                    c.g[V1][0] = Addr(c.g[S1][0] as u32).off(0x24).lw(c);
                    c.g[A0][0] = c.g[S0][0];
                    let resolve = c.g[V1][0] as u32;
                    c.g[A1][0] = c.g[V0][0];
                    call_ptr(c, resolve, 0x0025_8d88)?;
                    c.g[A1][0] = c.g[V0][0];
                    c.g[A0][0] = sx(sp(c));
                    callee::USTR_COPY.call(c, 0x0025_8d94)?;
                    c.g[V1][0] = comm.off(WAIT_POPUP_MODE).lw(c);
                }
                'b_258ee4: {
                    'b_258e9c: {
                        c.cycles += 3;
                        c.g[S0][0] = 0x1;
                        let is_waiting = c.g[V1][0] == c.g[S0][0];
                        c.g[V0][0] = ((c.g[V1][0] as i64) < 2i64) as u64;
                        if is_waiting {
                            break 'b_258e9c;
                        }
                        'b_258e80: {
                            'b_258e60: {
                                'b_258e48: {
                                    'b_258dcc: {
                                        'b_258dbc: {
                                            c.cycles += 2;
                                            let at_least_two = c.g[V0][0] == 0u64;
                                            c.g[V0][0] = 0x2;
                                            if at_least_two {
                                                break 'b_258dbc;
                                            }
                                            c.cycles += 2;
                                            if c.g[V1][0] == 0 {
                                                c.g[V0][0] =
                                                    comm.off(WAIT_POPUP_LOCAL_PAUSED).lw(c);
                                                break 'b_258dcc;
                                            }
                                            c.cycles += 2;
                                            c.g[V1][0] = Addr(c.g[S2][0] as u32).off(0x8).lw(c);
                                            break 'b_258ee4;
                                        }
                                        c.cycles += 2;
                                        if c.g[V1][0] == c.g[V0][0] {
                                            c.g[V0][0] = comm.off(WAIT_POPUP_LOCAL_PAUSED).lw(c);
                                            break 'b_258e48;
                                        }
                                        c.cycles += 2;
                                        c.g[V1][0] = Addr(c.g[S2][0] as u32).off(0x8).lw(c);
                                        break 'b_258ee4;
                                    }
                                    c.cycles += 2;
                                    if c.g[V0][0] != 0u64 {
                                        frame.restore(c, S0, WAIT_POPUP_S0);
                                        break 'b_258f04;
                                    }
                                    'b_258e18: {
                                        c.cycles += 3;
                                        c.g[V0][0] = comm.off(WAIT_POPUP_PEER_PAUSED).lw(c);
                                        let waiting = c.g[V0][0] == 0u64;
                                        c.g[V0][0] =
                                            Addr((c.g[GP][0] as u32).wrapping_sub(0x848)).lw(c);
                                        if waiting {
                                            break 'b_258e18;
                                        }
                                        c.cycles += 7;
                                        c.g[V1][0] = Addr(c.g[V0][0] as u32).off(0x84).lw(c);
                                        c.release_object(c.g[V1][0] as u32);
                                        c.g[A0][0] = Addr(c.g[V1][0] as u32).off(0xc).lw(c);
                                        // The AI is typed state: this reads it from its block.
                                        c.release_object(c.g[A0][0] as u32);
                                        c.g[V0][0] = Addr(c.g[A0][0] as u32).lw(c);
                                        c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_sub(0x4));
                                        c.g[V0][0] = (c.g[V0][0] < 0x2u64) as u64;
                                        if c.g[V0][0] != 0u64 {
                                            c.g[V1][0] = Addr(c.g[S2][0] as u32).off(0x8).lw(c);
                                            break 'b_258e60;
                                        }
                                        c.cycles += 5;
                                        c.g[V1][0] =
                                            Addr((c.g[GP][0] as u32).wrapping_sub(0x84c)).lw(c);
                                        c.g[V0][0] = Addr(c.g[V1][0] as u32).off(0x550).lw(c);
                                        c.g[V0][0] = c.g[V0][0] ^ 0x2;
                                        if c.g[V0][0] == 0u64 {
                                            frame.restore(c, S0, WAIT_POPUP_S0);
                                            break 'b_258f04;
                                        }
                                        c.cycles += 2;
                                        c.g[V1][0] = Addr(c.g[S2][0] as u32).off(0x8).lw(c);
                                        break 'b_258e60;
                                    }
                                    c.cycles += 3;
                                    c.g[V0][0] = comm.off(WAIT_POPUP_SHOW_WAIT).lw(c);
                                    let hidden = c.g[V0][0] == 0u64;
                                    c.g[A1][0] = 0xe;
                                    if hidden {
                                        break 'b_258f00;
                                    }
                                    c.cycles += 9;
                                    c.g[V1][0] = Addr(c.g[S2][0] as u32).off(0x8).lw(c);
                                    c.g[A2][0] = sx(sp(c));
                                    c.g[A0][0] = Addr(c.g[V1][0] as u32).off(0xc0).lh(c);
                                    c.g[V0][0] = Addr(c.g[V1][0] as u32).off(0xc4).lw(c);
                                    let show = c.g[V0][0] as u32;
                                    c.g[A0][0] =
                                        sx((c.g[S2][0] as u32).wrapping_add(c.g[A0][0] as u32));
                                    call_ptr(c, show, 0x0025_8e3c)?;
                                    c.g[V1][0] = 0x2;
                                    comm.off(WAIT_POPUP_MODE).sw(c, c.g[V1][0]);
                                    break 'b_258f00;
                                }
                                c.cycles += 2;
                                if c.g[V0][0] != 0u64 {
                                    c.g[V1][0] = Addr(c.g[S2][0] as u32).off(0x8).lw(c);
                                    break 'b_258ee4;
                                }
                                c.cycles += 3;
                                c.g[V0][0] = comm.off(WAIT_POPUP_PEER_PAUSED).lw(c);
                                if c.g[V0][0] == 0u64 {
                                    c.g[V0][0] = comm.off(WAIT_POPUP_SHOW_WAIT).lw(c);
                                    break 'b_258e80;
                                }
                                c.cycles += 1;
                                c.g[V1][0] = Addr(c.g[S2][0] as u32).off(0x8).lw(c);
                                break 'b_258e60;
                            }
                            c.cycles += 8;
                            c.g[A1][0] = 0xe;
                            c.g[A2][0] = sx(sp(c));
                            c.g[A0][0] = Addr(c.g[V1][0] as u32).off(0xc0).lh(c);
                            c.g[V0][0] = Addr(c.g[V1][0] as u32).off(0xc4).lw(c);
                            let show = c.g[V0][0] as u32;
                            c.g[A0][0] = sx((c.g[S2][0] as u32).wrapping_add(c.g[A0][0] as u32));
                            call_ptr(c, show, 0x0025_8e78)?;
                            comm.off(WAIT_POPUP_MODE).sw(c, c.g[S0][0]);
                            break 'b_258f00;
                        }
                        c.cycles += 2;
                        if c.g[V0][0] == 0u64 {
                            c.g[V1][0] = Addr(c.g[S2][0] as u32).off(0x8).lw(c);
                            break 'b_258ee4;
                        }
                        // Resume grace, not the peer flag: an expired (signed <= 0)
                        // grace returns without the tail below; a live grace
                        // goes to the hide tail.
                        c.cycles += 3;
                        c.g[V0][0] = comm.off(WAIT_POPUP_RESUME_GRACE).lw(c);
                        let expired = (c.g[V0][0] as i64) <= 0;
                        frame.restore(c, S0, WAIT_POPUP_S0);
                        if expired {
                            break 'b_258f04;
                        }
                        c.cycles += 2;
                        c.g[V1][0] = Addr(c.g[S2][0] as u32).off(0x8).lw(c);
                        break 'b_258ee4;
                    }
                    'b_258ecc: {
                        c.cycles += 6;
                        c.g[A0][0] = Addr((c.g[GP][0] as u32).wrapping_sub(0x848)).lw(c);
                        c.g[A1][0] = 0x2;
                        c.g[V0][0] = Addr(c.g[A0][0] as u32).off(0x84).lw(c);
                        c.release_object(c.g[V0][0] as u32);
                        c.g[V1][0] = Addr(c.g[V0][0] as u32).off(0x214).lw(c);
                        if c.g[V1][0] != c.g[A1][0] {
                            c.g[V0][0] = comm.off(WAIT_POPUP_PEER_PAUSED).lw(c);
                            break 'b_258ecc;
                        }
                        c.cycles += 5;
                        c.g[V1][0] = Addr((c.g[GP][0] as u32).wrapping_sub(0x84c)).lw(c);
                        c.g[V0][0] = Addr(c.g[V1][0] as u32).off(0x550).lw(c);
                        c.g[V0][0] = c.g[V0][0] ^ 0x2;
                        if c.g[V0][0] == 0u64 {
                            c.g[V1][0] = Addr(c.g[S2][0] as u32).off(0x8).lw(c);
                            break 'b_258ee4;
                        }
                        c.cycles += 1;
                        c.g[V0][0] = comm.off(WAIT_POPUP_PEER_PAUSED).lw(c);
                        break 'b_258ecc;
                    }
                    c.cycles += 2;
                    if c.g[V0][0] == 0u64 {
                        c.g[V1][0] = Addr(c.g[S2][0] as u32).off(0x8).lw(c);
                        break 'b_258ee4;
                    }
                    c.cycles += 3;
                    c.g[V0][0] = comm.off(WAIT_POPUP_LOCAL_PAUSED).lw(c);
                    let peer_quiet = c.g[V0][0] == 0u64;
                    frame.restore(c, S0, WAIT_POPUP_S0);
                    if peer_quiet {
                        break 'b_258f04;
                    }
                    c.cycles += 1;
                    c.g[V1][0] = Addr(c.g[S2][0] as u32).off(0x8).lw(c);
                    break 'b_258ee4;
                }
                c.cycles += 7;
                c.g[A1][0] = 0xf;
                c.g[A2][0] = 0u64;
                c.g[A0][0] = Addr(c.g[V1][0] as u32).off(0xc0).lh(c);
                c.g[V0][0] = Addr(c.g[V1][0] as u32).off(0xc4).lw(c);
                let hide = c.g[V0][0] as u32;
                c.g[A0][0] = sx((c.g[S2][0] as u32).wrapping_add(c.g[A0][0] as u32));
                call_ptr(c, hide, 0x0025_8efc)?;
                comm.off(WAIT_POPUP_MODE).sw(c, 0u64);
                break 'b_258f00;
            }
            c.cycles += 1;
            frame.restore(c, S0, WAIT_POPUP_S0);
            break 'b_258f04;
        }
        c.cycles += 6;
        frame.restore(c, S1, WAIT_POPUP_S1);
        frame.restore(c, S2, WAIT_POPUP_S2);
        frame.restore(c, S3, WAIT_POPUP_S3);
        frame.restore_ra(c, WAIT_POPUP_RA);
        frame.close(c);
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// `cGameComm_SendSyncCheck` (0x258f20) constants.

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    use crate::difftest::check_paths;

    use crate::difftest::Rng;
    use crate::difftest::DATA;
    use crate::difftest::GAME_GP;

    use crate::difftest::elf_image;
    use crate::difftest::events::check_events;
    use crate::difftest::events::driven;
    use crate::difftest::events::schedule;
    use crate::difftest::events::Events;
    use crate::difftest::fakes;
    use crate::difftest::RA as SENTINEL_RA;
    pub(crate) use crate::game::fe::debugfe::tests::SELF;
    pub(crate) use crate::game::fe::fepopupmisc::tests::base_machine_cleared as base;
    pub(crate) use crate::game::fe::fepopupmisc::tests::clear_words;
    pub(crate) use crate::game::fe::fepopupmisc::tests::comms_2 as comms;
    pub(crate) use crate::game::fe::fepopupmisc::tests::COMMS_A;
    pub(crate) use crate::game::fe::fepopupmisc::tests::COMMS_B;
    pub(crate) use crate::game::fe::fepopupmisc::tests::FAKE_CTRL;
    pub(crate) use crate::game::fe::fepopupmisc::tests::FIX;
    pub(crate) use crate::game::fe::fepopupmisc::tests::LOBBY;
    pub(crate) use crate::game::fe::fepopupmisc::tests::SEEDS_13 as SEEDS;
    pub(crate) use crate::game::misc::tests::alloc;

    use ssx3_ee_rt::cpu::sx;

    pub(crate) const FAKE_MAGIC9: u32 = 0x0c11_8901;

    pub(crate) fn gate_2(
        c: &mut Cpu,
        slot: u32,
        prev: &'static std::sync::atomic::AtomicUsize,
        generated: fn(&mut Cpu),
    ) -> bool {
        if c.bus.read32(FAKE_CTRL) != FAKE_MAGIC9 {
            fakes::fall_back(c, prev, generated);
            return false;
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, slot, ra);
        true
    }

    /// `CGameComm_CheckPeerTimeout` logging the call and returning: the
    /// caller ignores the result (always continues to SetState).
    pub(crate) fn check_peer_timeout_fake(c: &mut Cpu) {
        gate_2(
            c,
            0x0025_7a80,
            fakes::prev_cell(check_peer_timeout_fake),
            ee::s06::f_00257a80__generated,
        );
    }

    /// `DirtyRpc_Call` / `DirtyRpc_InitRequest` logging the call and
    /// returning: the real call waits on a live peer (socket/file
    /// queue) via `EAFile_AllocRequest`, which never completes
    /// in-test. Reached through the real `ProtoPingRequest` on the
    /// no-response path (which has no override slot). The caller
    /// ignores the result.
    pub(crate) fn dirty_rpc_call_fake(c: &mut Cpu) {
        gate_2(
            c,
            0x003f_4c68,
            fakes::prev_cell(dirty_rpc_call_fake),
            ee::s14::f_003f4c68__generated,
        );
    }

    pub(crate) fn dirty_rpc_init_fake(c: &mut Cpu) {
        gate_2(
            c,
            0x003f_4c98,
            fakes::prev_cell(dirty_rpc_init_fake),
            ee::s14::f_003f4c98__generated,
        );
    }

    /// Twins of the DirtyRpc fakes gating on `FAKE_MAGIC1` (the bare
    /// names gate on `FAKE_MAGIC9`): identical bodies, for fixtures
    /// that arm the MAGIC1 gate.
    pub(crate) fn dirty_rpc_call_fake_1(c: &mut Cpu) {
        gate_4(
            c,
            0x003f_4c68,
            fakes::prev_cell(dirty_rpc_call_fake_1),
            ee::s14::f_003f4c68__generated,
        );
    }

    pub(crate) fn dirty_rpc_init_fake_1(c: &mut Cpu) {
        gate_4(
            c,
            0x003f_4c98,
            fakes::prev_cell(dirty_rpc_init_fake_1),
            ee::s14::f_003f4c98__generated,
        );
    }

    /// Twins of the file-queue fakes gating on `FAKE_MAGIC9`:
    /// identical bodies, for fixtures that arm the MAGIC9 gate.
    pub(crate) fn bolts_read_fake_9(c: &mut Cpu) {
        gate_2(
            c,
            0x0014_be70,
            fakes::prev_cell(bolts_read_fake_9),
            ee::s01::f_0014be70__generated,
        );
    }

    pub(crate) fn queue_open_fake_9(c: &mut Cpu) {
        gate_2(
            c,
            0x003d_d4e8,
            fakes::prev_cell(queue_open_fake_9),
            ee::s14::f_003dd4e8__generated,
        );
    }

    /// Twins of the file-queue fakes gating on `FAKE_MAGIC1` (same reason).
    pub(crate) fn bolts_read_fake_1(c: &mut Cpu) {
        gate_4(
            c,
            0x0014_be70,
            fakes::prev_cell(bolts_read_fake_1),
            ee::s01::f_0014be70__generated,
        );
    }

    pub(crate) fn queue_open_fake_1(c: &mut Cpu) {
        gate_4(
            c,
            0x003d_d4e8,
            fakes::prev_cell(queue_open_fake_1),
            ee::s14::f_003dd4e8__generated,
        );
    }

    pub(crate) fn install_fakes_2() {
        fakes::hook(
            std::ptr::addr_of_mut!(ee::s06::OVERRIDE_00257A80),
            check_peer_timeout_fake,
            fakes::prev_cell(check_peer_timeout_fake),
        );
        fakes::hook(
            std::ptr::addr_of_mut!(ee::s14::OVERRIDE_003F4C68),
            dirty_rpc_call_fake,
            fakes::prev_cell(dirty_rpc_call_fake),
        );
        fakes::hook(
            std::ptr::addr_of_mut!(ee::s14::OVERRIDE_003F4C98),
            dirty_rpc_init_fake,
            fakes::prev_cell(dirty_rpc_init_fake),
        );
        fakes::hook(
            std::ptr::addr_of_mut!(ee::s01::OVERRIDE_0014BE70),
            bolts_read_fake_9,
            fakes::prev_cell(bolts_read_fake_9),
        );
        fakes::hook(
            std::ptr::addr_of_mut!(ee::s14::OVERRIDE_003DD4E8),
            queue_open_fake_9,
            fakes::prev_cell(queue_open_fake_9),
        );
    }

    /// `Update` fixture: the cleared game-comm block; the countdown,
    /// state (all sixteen arms plus out-of-range), switch selector and
    /// A-timer idle word are seed-steered (fully crossed); the B-timer
    /// stays idle and the econ words are fixed. The channel array
    /// behind the comms block routes vtable calls to the miss-hook
    /// fake. Seeds 128+ steer the ping section: a planted ping reply
    /// (response with or without a room-name match), the ping-loop bound
    /// and the countdown words. Seeds 0-127 keep the cleared block, so
    /// every previously pinned path total stays covered; the new seeds
    /// only add totals.
    pub(crate) fn update_fixture(c: &mut Cpu, seed: u32) {
        // Installed here (not in the events wrapper) so every test
        // using this fixture sees the same slot, regardless of test
        // thread order; the per-machine flag gates the behavior.
        fakes::hook(
            std::ptr::addr_of_mut!(ee::s15::OVERRIDE_00416B18),
            strncmp_scan_fake,
            fakes::prev_cell(strncmp_scan_fake),
        );
        let _r = base(c, seed, 0x0025_70d8);
        elf_image(c);
        install_fakes_2();
        comms(c);
        clear_words(c, COMMS_A, 0x100);
        clear_words(c, COMMS_B, 0x100);
        clear_words(c, LOBBY, 0x100);
        c.bus.write32(FAKE_CTRL, FAKE_MAGIC9);
        let arr = COMMS_B;
        clear_words(c, arr, 0x10);
        for i in 0..3u32 {
            let item = FIX + 0x3100 + i * 0x40;
            clear_words(c, item, 0x10);
            let vt = FIX + 0x3300 + i * 0x40;
            clear_words(c, vt, 0x10);
            c.bus.write32(item + 8, vt);
            c.bus.write16(vt + 0x28, 0);
            c.bus.write32(vt + 0x2c, fakes::FAKE);
            c.bus.write32(arr + i * 4, item);
        }
        c.g[A0][0] = SELF as u64;
        c.bus.write32(SELF + 0x138, (seed % 3) as u32);
        c.bus.write32(SELF + 0x70, (seed / 3 % 18) as u32);
        c.bus.write32(SELF + 0x44, (seed / 54 % 2) as u32);
        c.bus.write32(SELF + 0x6c, 0);
        c.bus.write32(SELF + 0x124, (seed / 108 % 2) as u32);
        c.bus.write32(SELF + 0x3ec, 0x10);
        c.bus.write32(SELF + 0x3f0, 0x20);
        // Ping-section steering (a sparse seed subset, so every previously
        // pinned path total stays covered): the countdown word, the
        // ping-loop bound, and a planted ping reply. The reply struct
        // points at a header (word 0 nonzero = response) whose payload
        // after it is copied onto the stack, so STRNCMP compares the
        // payload against the ELF room table (zeros and pointers).
        // Match seeds copy that table (and steer the loop-match word
        // to the header's word 2); the re-arm flag stays set so no
        // RPC fires. One match seed also zeroes the loop bound for the
        // boundary mutant.
        if seed % 16 == 4 {
            let sg = seed / 16 % 5;
            if sg == 0 {
                c.bus.write32(SELF + 0xbc, 7);
            } else if sg == 1 {
                c.bus.write32(SELF + 0xb8, 4);
            } else if sg == 2 {
                c.bus.write32(SELF + 0xb8, 2);
            } else if sg >= 3 {
                const REPLY: u32 = FIX + 0x3600;
                const HDR: u32 = FIX + 0x3700;
                clear_words(c, REPLY, 0x10);
                clear_words(c, HDR, 0x10);
                c.bus.write32(REPLY, 0x20);
                c.bus.write32(REPLY + 4, 1);
                c.bus.write32(REPLY + 0x10, HDR);
                if sg == 4 {
                    c.bus
                        .write32(SELF + 0xb8, if seed % 3 == 1 { 0 } else { 5 });
                    c.bus.write32(HDR, 1);
                    c.bus.write32(HDR + 4, 0);
                    c.bus.write32(HDR + 8, 0x42);
                    c.bus.write32(HDR + 12, 0);
                    c.bus.write32(HDR + 16, 0x5058_5353);
                    c.bus.write32(HDR + 20, 0x5367_6e69);
                    c.bus.write32(HDR + 24, 0x6572_7665);
                    c.bus.write32(HDR + 28, 0x0000_0072);
                    c.bus.write32(SELF + 0xd0, 0x42);
                } else {
                    c.bus.write32(HDR, 1);
                }
                c.bus.write32(SELF + 0x140, REPLY);
            }
        }
        // Ping-match scan steering (the 0x25712c-0x257180 scan and the
        // 0x257158 unwind; old seeds keep scrambled A1 and never
        // match): S == 1 matches on the second slot, S == 2 runs to
        // the bound. A1 points at a match string so STRNCMP hits
        // zero; the S0+0xc4 array and the SP+0x108 word steer the
        // scan length; +0xb8 bounds it. Only the four scan seeds
        // below reach the check.
        // The +0x3fc countdown is steered positive on its own digit.
        // Scan seeds are four purpose-built Unwind seeds (planted
        // ring, clear flag): 34/46 match at k=1, 70/82 run to the
        // bound. Nothing else is repurposed, so the pinned path
        // totals below do not move. (Scan skips the 0x257110 unwind
        // via the fixture flag below so the VBlank reaches 0x257158;
        // the reply-steered %16==4 seeds keep proving 0x257110.)
        let scan = if seed == 34 || seed == 46 {
            1
        } else if seed == 70 || seed == 82 {
            2
        } else {
            0
        };
        // Positive countdown rides on two of the repurposed scan
        // seeds (no additional path totals move).
        if seed == 34 {
            c.bus.write32(SELF + 0x3fc, 1);
        } else if seed == 46 {
            c.bus.write32(SELF + 0x3fc, 5);
        }
        // The ping countdown at +0x138 starts at 2 on the matching
        // seeds, so the 0x2570fc decrement leaves 1 and the 0x257178
        // clear changes the word.
        if scan == 1 {
            c.bus.write32(SELF + 0x138, 2);
        }
        if scan != 0 {
            // The scan runs only when the ping response is nonzero,
            // so plant the reply/header pair too (sg==3 style).
            const REPLY: u32 = FIX + 0x3600;
            const HDR: u32 = FIX + 0x3700;
            clear_words(c, REPLY, 0x10);
            clear_words(c, HDR, 0x10);
            c.bus.write32(REPLY, 0x20);
            c.bus.write32(REPLY + 4, 1);
            c.bus.write32(REPLY + 0x10, HDR);
            c.bus.write32(HDR, 1);
            c.bus.write32(SELF + 0x140, REPLY);
            // The compare itself is faked to zero on scan seeds (see
            // the hook below): the real stack buffer is wiped after
            // the fixture and the response clobbers entry A1, so no
            // planted input can steer the real compare; the scan arms
            // (the actual test target) run identically either way.
            let sp = c.g[SP][0] as u32;
            let sbuf = sp.wrapping_sub(0x160);
            for (i, &b) in b"SSXPingServer".iter().enumerate() {
                c.bus.write8(sbuf + i as u32, b);
            }
            c.bus.write8(sbuf + 13, 0);
            const M: u32 = 0x5001;
            for i in 0..4u32 {
                c.bus.write32(
                    SELF + 0xc4 + i * 4,
                    if scan == 1 && i == 1 { M } else { 0x5000 + i },
                );
            }
            // The ping response copies the 16-byte header to `sp + 0x100`,
            // so the scan's `sp + 0x108` word is `HDR + 8`.
            c.bus.write32(HDR + 8, if scan == 1 { M } else { 0x6000 });
            c.bus.write32(SELF + 0xb8, 4);
            // Tell the event hook to skip the 0x257110 unwind on
            // scan seeds so the VBlank reaches the scan instead.
            c.bus.write32(FIX + 0x3a00, SCAN_SEED);
        } else {
            c.bus.write32(FIX + 0x3a00, 0);
        }
        // (+0x3fc countdown lives on scan seeds above.)
        c.g[RA][0] = SENTINEL_RA as u64;
        c.pc = 0x0025_70d8;
    }

    #[test]
    fn c_game_comm_update_matches() {
        // Pinned totals after the scan/countdown steering (scan seeds
        // 34/46 match at k=1, 70/82 run to the bound; countdown on
        // 34/46): the dropped totals' arms are re-proven by the
        // mutation sweep, not by cycle counts.
        const PATHS: &[u64] = &[
            13493, 13504, 13505, 13526, 13527, 13528, 13533, 13540, 13541, 13542, 13552, 13553,
            13562, 13568, 13574, 13576, 13578, 13579, 13601, 13602, 13603, 13608, 13615, 13616,
            13625, 13627, 13629, 13696, 13729, 13752, 13757, 13802, 13811, 13892, 15664, 15670,
            15677, 15682, 15703, 15704, 15705, 15710, 15717, 15718, 15719, 15729, 15730, 15732,
            15738, 15744, 15746, 15747, 15771, 15772, 15773, 15778, 15779, 15785, 15786, 15792,
            15794, 15796, 15797, 15798, 15803, 15810, 15831, 15832, 15833, 15838, 15845, 15846,
            15847, 15853, 15857, 15859, 15865, 15871, 15873, 15876, 15877, 15898, 15899, 15900,
            15905, 15912, 15913, 15924, 15925, 19030, 19031, 19105, 19106, 19234, 21207, 21275,
            21276, 21335, 21336, 21402, 21403, 515001, 517113, 517173, 517292, 517332,
        ];
        check_paths(
            ee::s06::f_002570d8__generated,
            c_game_comm_update,
            SEEDS,
            PATHS,
            &update_fixture,
        );
    }

    driven!(c_game_comm_update_generated, ee::s06::f_002570d8__generated);

    driven!(c_game_comm_update_hand, c_game_comm_update);

    /// Marks an `Update` scan seed at `FIX + 0x3a00`. A magic word, not
    /// just nonzero: other fixtures (`ExchangeSetupData` runs the real
    /// `Update`) leave data there and must keep the real `STRNCMP`.
    pub(crate) const SCAN_SEED: u32 = 0x5ca2_5eed;

    /// `STRNCMP` returning zero on scan seeds: the real stack buffer
    /// is wiped after the fixture and the ping response clobbers the
    /// entry A1, so no planted input can steer the real compare; the
    /// scan arms under test run identically with a zero result.
    /// Other seeds fall back to the real body.
    pub(crate) fn strncmp_scan_fake(c: &mut Cpu) {
        if c.bus.read32(FIX + 0x3a00) != SCAN_SEED {
            return fakes::fall_back(
                c,
                fakes::prev_cell(strncmp_scan_fake),
                ee::s15::f_00416b18__generated,
            );
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    /// Event hook for the `Update` test: service only the two
    /// back-edge heads (`0x257110`, `0x257158`); every other check
    /// reports no event without servicing, so nested loops can
    /// neither consume the VBlank nor unwind first. Scan seeds skip
    /// the `0x257110` unwind (fixture flag) so the VBlank survives
    /// to the scan's own `0x257158` check.
    pub(crate) fn update_rerun_event(c: &mut Cpu) -> bool {
        if c.pc != 0x0025_7110 && c.pc != 0x0025_7158 {
            return false;
        }
        if c.pc == 0x0025_7110 && c.bus.read32(FIX + 0x3a00) == SCAN_SEED {
            return false;
        }
        if c.cycles >= crate::difftest::CYCLE_BUDGET {
            panic!(
                "cycle budget exceeded ({} cycles, pc {:#x}): runaway on test data",
                c.cycles, c.pc
            );
        }
        (ssx3_ps2::platform::HOOKS.event)(c)
    }

    /// `Update` event test: the ping-response unwind at `0x257110`
    /// and the ping-match scan unwind at `0x257158` must both fire;
    /// the resume map is recorded for the branch table. The schedule
    /// lives in this wrapper (not the shared fixture) so the
    /// `check_paths` totals above stay on deterministic cycles. The
    /// pc-gated hook services events only at the two heads: nested
    /// checks report "no event" without servicing, so no nested
    /// unwind can re-enter the top hand at a nested pc.
    #[test]
    fn c_game_comm_update_events_matches() {
        let resumes = check_events(
            c_game_comm_update_generated,
            c_game_comm_update_hand,
            SEEDS,
            &|c, seed| {
                update_fixture(c, seed);
                let mut r = Rng(0x9e37_79b9_7f4a_7c15 ^ (seed as u64) << 8 ^ 0x257108);
                let mode = schedule(c, &mut r, seed, 0x0025_70d8);
                if mode == Events::Unwind {
                    c.next_event = c.cycles;
                    ssx3_ps2::platform::machine_of(&mut c.bus.plat)
                        .sched
                        .next_vblank = c.cycles;
                    c.hooks.event = update_rerun_event;
                }
                mode
            },
        );
        for head in [0x0025_7110, 0x0025_7158] {
            assert!(
                resumes.get(&head).copied().unwrap_or(0) > 0,
                "no unwind at head {head:#x} (resumes {resumes:x?})",
            );
        }
    }

    pub(crate) const FAKE_MAGIC1: u32 = 0x0c11_9101;

    pub(crate) const FAKE_UIMODE: u32 = FIX + 0xC08;

    pub(crate) fn comms_2(c: &mut Cpu) {
        c.bus.write32(GAME_GP.wrapping_sub(0x848), COMMS_A);
        c.bus.write32(GAME_GP.wrapping_sub(0x238), COMMS_B);
        c.bus.write32(GAME_GP.wrapping_sub(0xc8), LOBBY);
        c.bus.write32(GAME_GP.wrapping_add(0x304), 0);
        c.bus.write32(FIX + 0x3d0, 0);
        // DirtySock already started: the real `NetConn*` calls would
        // otherwise issue an RPC `Call` that never completes in-test.
        c.bus.write32(GAME_GP.wrapping_add(0x1ab0), 1);
    }

    pub(crate) fn gate_4(
        c: &mut Cpu,
        slot: u32,
        prev: &'static std::sync::atomic::AtomicUsize,
        generated: fn(&mut Cpu),
    ) -> bool {
        if c.bus.read32(FAKE_CTRL) != FAKE_MAGIC1 {
            fakes::fall_back(c, prev, generated);
            return false;
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, slot, ra);
        true
    }

    /// Bounded-progress counter for the channel fakes below: while
    /// nonzero, the fake reports a packet (V0 nonzero) and decrements;
    /// at zero it reports empty (V0 zero), so receive/send loops make
    /// progress and then terminate. Fixtures that never set it keep
    /// the historical always-empty behavior exactly.
    pub(crate) const FAKE_PROGRESS: u32 = FIX + 0x3D0;

    /// `cCommSystem_ChannelRecv` returning empty: the vtable fake never
    /// returns 0, which would spin every packet loop forever in-test
    /// (needs a live peer). The real channel path is covered by its
    /// own test; here the empty reply terminates each loop.
    /// With `FAKE_PROGRESS` set, reports a packet that many times first.
    pub(crate) fn channel_recv_zero_fake(c: &mut Cpu) {
        if !gate_4(
            c,
            0x0025_5dc0,
            fakes::prev_cell(channel_recv_zero_fake),
            ee::s06::f_00255dc0__generated,
        ) {
            return;
        }
        if c.pc == c.g[RA][0] as u32 {
            let n = c.bus.read32(FAKE_PROGRESS);
            if n > 0 {
                c.bus.write32(FAKE_PROGRESS, n - 1);
                c.g[V0][0] = 1;
            } else {
                c.g[V0][0] = 0;
            }
        }
    }

    /// `cCommSystem_ChannelSend` reporting nothing sent: same live-peer
    /// reasoning as the receive fake; terminates every send loop.
    /// With `FAKE_PROGRESS` set, reports progress that many times first.
    pub(crate) fn channel_send_zero_fake(c: &mut Cpu) {
        if !gate_4(
            c,
            0x0025_5e00,
            fakes::prev_cell(channel_send_zero_fake),
            ee::s06::f_00255e00__generated,
        ) {
            return;
        }
        if c.pc == c.g[RA][0] as u32 {
            let n = c.bus.read32(FAKE_PROGRESS);
            if n > 0 {
                c.bus.write32(FAKE_PROGRESS, n - 1);
                c.g[V0][0] = 1;
            } else {
                c.g[V0][0] = 0;
            }
        }
    }

    /// `UIStateMgr_GetActiveState` returning an empty (0) or a live
    /// state block: the real walk needs live UI state, which never
    /// exists in-test. Mode 0 falls back to the real body (empty list
    /// on the fixture); modes 1/2 return the scratch block with the
    /// challenge byte forced / cleared, exercising the countdown.
    pub(crate) fn ui_active_fake(c: &mut Cpu) {
        if c.bus.read32(FAKE_UIMODE) == 0 {
            return fakes::fall_back(
                c,
                fakes::prev_cell(ui_active_fake),
                ee::s13::f_0039fa88__generated,
            );
        }
        if !gate_4(
            c,
            0x0039_fa88,
            fakes::prev_cell(ui_active_fake),
            ee::s13::f_0039fa88__generated,
        ) {
            return;
        }
        if c.pc == c.g[RA][0] as u32 {
            let blk = FIX + 0x3E00;
            let challenge = c.bus.read32(FAKE_UIMODE) == 1;
            c.bus.write8(blk + 0x1d, if challenge { 5 } else { 0 });
            c.g[V0][0] = blk as u64;
        }
    }

    pub(crate) fn install_fakes_4() {
        fakes::hook(
            std::ptr::addr_of_mut!(ee::s14::OVERRIDE_003F4C68),
            dirty_rpc_call_fake_1,
            fakes::prev_cell(dirty_rpc_call_fake_1),
        );
        fakes::hook(
            std::ptr::addr_of_mut!(ee::s14::OVERRIDE_003F4C98),
            dirty_rpc_init_fake_1,
            fakes::prev_cell(dirty_rpc_init_fake_1),
        );
        fakes::hook(
            std::ptr::addr_of_mut!(ee::s01::OVERRIDE_0014BE70),
            bolts_read_fake_1,
            fakes::prev_cell(bolts_read_fake_1),
        );
        fakes::hook(
            std::ptr::addr_of_mut!(ee::s14::OVERRIDE_003DD4E8),
            queue_open_fake_1,
            fakes::prev_cell(queue_open_fake_1),
        );
        fakes::hook(
            std::ptr::addr_of_mut!(ee::s06::OVERRIDE_00255DC0),
            channel_recv_zero_fake,
            fakes::prev_cell(channel_recv_zero_fake),
        );
        fakes::hook(
            std::ptr::addr_of_mut!(ee::s06::OVERRIDE_00255E00),
            channel_send_zero_fake,
            fakes::prev_cell(channel_send_zero_fake),
        );
        fakes::hook(
            std::ptr::addr_of_mut!(ee::s13::OVERRIDE_0039FA88),
            ui_active_fake,
            fakes::prev_cell(ui_active_fake),
        );
    }

    driven!(
        c_game_comm_receive_packets_generated,
        ee::s06::f_00257cd8__generated
    );

    driven!(
        c_game_comm_process_control_packets_generated,
        ee::s06::f_00257f98__generated
    );

    driven!(
        c_game_comm_process_control_packets_hand,
        c_game_comm_process_control_packets
    );

    driven!(
        c_game_comm_recv_bulk_data_generated,
        ee::s06::f_002581f8__generated
    );

    /// Ring plant helper: one packet in the ring slot for `s3`, so the
    /// pop path copies exactly once and the next pop sees an empty
    /// ring (tail = head + 1, head = tail - 1 before the copy). The
    /// first copied payload byte is the control type `ty`, which is
    /// what `ProcessControlPackets` dispatches on.
    pub(crate) fn plant_packet(c: &mut Cpu, this: u32, s3: u32, ty: u8) {
        let slot = this + s3 * 0x88 + 0x144;
        let pkt = alloc(c, 0x40);
        c.bus.write16(pkt + 2, 12);
        c.bus.write8(pkt + 4, ty);
        c.bus.write32(slot, 2);
        c.bus.write32(slot + 4, 1);
        c.bus.write32(slot + 12, pkt);
    }

    /// `SendPacket` fixture: the queued flag, the flag byte, a mapped
    /// source and a short length; queue heads stay equal so the
    /// re-flush loop never runs (needs a live peer).
    pub(crate) fn send_packet_fixture(c: &mut Cpu, seed: u32) {
        let _r = base(c, seed, 0x0025_7e98);
        elf_image(c);
        install_fakes_4();
        comms_2(c);
        c.bus.write32(FAKE_CTRL, FAKE_MAGIC1);
        let this = FIX + 0x3400;
        clear_words(c, this, 0x180);
        let src = alloc(c, 0x40);
        c.bus.write32(this + 0x4, (seed % 2) as u32);
        c.bus.write32(this + 0x6c, 0);
        // Seeds seed%64==0 steer 32-unaligned queue heads (33): the
        // rounding erases the vint difference on aligned heads, so
        // 3396/3398 need A1 unaligned and 3404/3406 need A1 >= 32.
        // Heads stay equal, so the pre-check still passes. (Even seeds:
        // [S1+4]==0 proceeds past the first gate; odd seeds exit early.)
        // Seed 64 steers heads -1/-1: the 3396 `<=` boundary (-1<A1 vs
        // -1<=A1 differ only at A1==-1).
        if seed == 64 {
            c.bus.write32(this + 0x364, 0xffffffff);
            c.bus.write32(this + 0x368, 0xffffffff);
        } else if seed % 64 == 0 {
            c.bus.write32(this + 0x364, 33);
            c.bus.write32(this + 0x368, 33);
        }
        c.g[A0][0] = this as u64;
        c.g[A1][0] = (seed / 2 % 2) as u64;
        c.g[A2][0] = src as u64;
        c.g[A3][0] = 16u64;
        c.g[RA][0] = SENTINEL_RA as u64;
        c.pc = 0x0025_7e98;
    }

    #[test]
    fn c_game_comm_send_packet_matches() {
        const PATHS: &[u64] = &[21, 586];
        check_paths(
            ee::s06::f_00257e98__generated,
            c_game_comm_send_packet,
            SEEDS,
            PATHS,
            &send_packet_fixture,
        );
    }

    /// `ProcessControlPackets` fixture: the receive flag plus an empty
    /// or planted ring (single packet, so the drain loop terminates).
    /// The dispatch index is the saved-register low byte (zero on the
    /// fresh stack); steer it over the table arms (0-5) plus the
    /// skip-dispatch value (6) on empty-ring seeds. The arm-condition
    /// words ride free seed digits (`+0x74`, `+0x64`, `+0x3c`, `+0x4`,
    /// `+0x70` to the 15 boundary); the two `0x58094`/`0x580e0`-style
    /// unconditional jumps stay untouched (both sides dead).
    /// Index 4 also steers the div-path stack word nonzero.
    pub(crate) fn process_control_fixture(c: &mut Cpu, seed: u32) -> Events {
        let mut r = base(c, seed, 0x0025_7f98);
        elf_image(c);
        install_fakes_4();
        comms_2(c);
        c.bus.write32(FAKE_CTRL, FAKE_MAGIC1);
        let this = FIX + 0x3400;
        clear_words(c, this, 0x180);
        c.bus.write32(this + 0x4, (seed % 2) as u32);
        if seed / 2 % 2 == 1 {
            // The planted type steers the dispatch: 0-5 run the six
            // handler chains, 6 takes the `< 6` bound exit; each
            // crosses the arm-condition words below.
            plant_packet(c, this, 3, (seed / 4 % 7) as u8);
        } else {
            c.bus
                .write8(crate::difftest::SP - 0x30, (seed / 4 % 7) as u8);
            if seed / 4 % 7 == 4 {
                c.bus.write8(crate::difftest::SP - 0x30 + 4, 0x79);
            }
        }
        c.bus.write32(this + 0x74, (seed / 8 % 2) as u32);
        c.bus.write32(this + 0x64, (seed / 16 % 2) as u32 * 5);
        c.bus.write32(this + 0x3c, (seed / 32 % 2) as u32);
        c.bus.write32(this + 0x70, (seed / 128 % 2) as u32 * 15);
        // Word the 0x257fd4/0x25803c gates test: nonzero takes the
        // 0x257ff8/0x258068 arms (kills their delete mutants, which
        // would otherwise exit early).
        c.bus.write32(this + 0x7c, 1);
        c.g[A0][0] = this as u64;
        c.g[RA][0] = SENTINEL_RA as u64;
        let mode = schedule(c, &mut r, seed, 0x0025_7f98);
        if mode == Events::Unwind {
            // Service events only at the drain back edge
            // (`0x257fb0`, which the test asserts resumes): nested
            // deliver-style checks would otherwise consume the VBlank
            // and reschedule past the check. Non-head calls return
            // "no event" without servicing, so the pre-check path —
            // type-independent — needs no calibration.
            c.next_event = c.cycles;
            ssx3_ps2::platform::machine_of(&mut c.bus.plat)
                .sched
                .next_vblank = c.cycles;
            c.hooks.event = process_control_rerun_event;
        }
        mode
    }

    /// Event hook for the `ProcessControlPackets` drain-back-edge
    /// resume proof: only the `0x257fb0` check is serviced (so its
    /// unwind lands exactly there); every other check reports no
    /// event without servicing.
    pub(crate) fn process_control_rerun_event(c: &mut Cpu) -> bool {
        if c.pc != 0x0025_7fb0 {
            return false;
        }
        if c.cycles >= crate::difftest::CYCLE_BUDGET {
            panic!(
                "cycle budget exceeded ({} cycles, pc {:#x}): runaway on test data",
                c.cycles, c.pc
            );
        }
        (ssx3_ps2::platform::HOOKS.event)(c)
    }

    #[test]
    fn c_game_comm_process_control_packets_matches() {
        let resumes = check_events(
            c_game_comm_process_control_packets_generated,
            c_game_comm_process_control_packets_hand,
            SEEDS,
            &|c, seed| process_control_fixture(c, seed),
        );
        // The drain loop's event check must unwind: the planted
        // packets of every type keep the loop running past the
        // first pop.
        assert!(
            resumes.get(&0x0025_7fb0).copied().unwrap_or(0) > 0,
            "no unwind at drain head 0x257fb0 (resumes {resumes:x?})",
        );
    }

    driven!(c_game_comm_ctor_generated, ee::s06::f_00256c78__generated);

    driven!(c_game_comm_dtor_generated, ee::s06::f_00256ee0__generated);

    use crate::difftest::fakes::machine;
    pub(crate) use crate::game::dirtysock::tagsunk::tests::lobbyrig_arm;
    pub(crate) use crate::game::dirtysock::tagsunk::tests::lobbyrig_mail;

    driven!(wait_ready_gen, ee::s06::f_002586b0__generated);

    /// A scrambled machine with this module's fakes armed and no unwinds.
    pub(crate) fn machine_box(salt: u64) -> Box<Cpu> {
        let mut c = crate::difftest::fresh();
        machine(&mut c, 0, salt, 0);
        lobbyrig_arm(&mut c);
        c
    }

    // ------------------------------------------------------------------
    // `cGameComm_UpdateWaitPopup` (0x258cb0).

    pub(crate) const WAIT_POPUP_COMM: u32 = DATA + 0x1000;

    pub(crate) const WAIT_POPUP_APP: u32 = DATA + 0x2000;

    pub(crate) const WAIT_POPUP_MGR: u32 = DATA + 0x3000;

    pub(crate) const WAIT_POPUP_UIMGR: u32 = DATA + 0x4000;

    pub(crate) const WAIT_POPUP_STATE: u32 = DATA + 0x5000;

    pub(crate) const WAIT_POPUP_POPUP: u32 = DATA + 0x6000;

    pub(crate) const WAIT_POPUP_STROBJ: u32 = DATA + 0x7000;

    pub(crate) const WAIT_POPUP_STRS1: u32 = DATA + 0x7100;

    pub(crate) const WAIT_POPUP_Y: u32 = DATA + 0x8000;

    pub(crate) const WAIT_POPUP_W: u32 = DATA + 0x8100;

    pub(crate) fn wait_popup_setup(c: &mut Cpu, seed: u32) {
        machine(c, seed, 0x258c_b0, 4);
        lobbyrig_arm(c);
        c.g[A0][0] = sx(WAIT_POPUP_COMM);
        c.bus.write32(WAIT_POPUP_COMM + WAIT_POPUP_RESULT, 7);
        c.bus.write32(
            WAIT_POPUP_COMM + WAIT_POPUP_SHOW_WAIT,
            (seed % 3 == 0) as u32,
        );
        c.bus.write32(
            WAIT_POPUP_COMM + WAIT_POPUP_MODE,
            [0, 1, 2, 3, 7][seed as usize / 8 % 5],
        );
        c.bus
            .write32(WAIT_POPUP_COMM + WAIT_POPUP_LOCAL_PAUSED, seed / 40 % 2);
        c.bus
            .write32(WAIT_POPUP_COMM + WAIT_POPUP_PEER_PAUSED, seed / 80 % 2);
        c.bus.write32(
            WAIT_POPUP_COMM + WAIT_POPUP_RESUME_GRACE,
            [1, 0, 0xffff_ffffu32][seed as usize / 7 % 3],
        );
        c.bus.write32(GAME_GP - 0x848, WAIT_POPUP_APP);
        c.bus.write32(GAME_GP - 0x84c, WAIT_POPUP_Y);
        c.bus.write32(WAIT_POPUP_APP + 0x84, WAIT_POPUP_MGR);
        c.bus.write32(WAIT_POPUP_APP + 0x8c, WAIT_POPUP_STROBJ);
        c.bus.write32(
            WAIT_POPUP_MGR + 0x48,
            if seed % 8 == 0 { 0 } else { WAIT_POPUP_UIMGR },
        );
        c.bus
            .write32(WAIT_POPUP_MGR + 0x214, [1, 2, 3][seed as usize / 3 % 3]);
        c.bus.write32(WAIT_POPUP_MGR + 0xc, WAIT_POPUP_W);
        c.bus
            .write32(WAIT_POPUP_W, [0, 4, 5, 6][seed as usize / 11 % 4]);
        c.bus
            .write32(WAIT_POPUP_Y + 0x550, [0, 1, 2, 3][seed as usize / 5 % 4]);
        c.bus.write32(WAIT_POPUP_STROBJ + 0x4, WAIT_POPUP_STRS1);
        c.bus.write16(WAIT_POPUP_STRS1 + 0x20, 0);
        c.bus.write32(WAIT_POPUP_STRS1 + 0x24, fakes::FAKE + 0x10);
        c.bus.write32(
            lobbyrig_mail(0x0039_f9d8),
            if seed % 8 == 1 { 0 } else { WAIT_POPUP_STATE },
        );
        c.bus.write32(WAIT_POPUP_STATE + 0x8, WAIT_POPUP_POPUP);
        c.bus.write16(WAIT_POPUP_POPUP + 0xc0, 0);
        c.bus.write32(WAIT_POPUP_POPUP + 0xc4, fakes::FAKE + 0x20);
    }

    /// The wait popup refreshes, shows and hides the net lobby notice:
    /// early exits leave the mode alone, the show tails set it to 1 or 2
    /// and the hide tail clears it.
    #[test]
    fn c_game_comm_update_wait_popup_matches() {
        fakes::covered(
            ee::s06::f_00258cb0__generated,
            c_game_comm_update_wait_popup,
            300,
            &wait_popup_setup,
        );
    }

    /// Every arm total of the wait popup refresh over the matches seeds:
    /// the no-UI and no-state exits, then the mode/peer/grace tails.
    #[test]
    fn c_game_comm_update_wait_popup_paths() {
        crate::difftest::require_paths(
            ee::s06::f_00258cb0__generated,
            300,
            &[
                22, // no UI manager (every seed % 8 == 0)
                46, // mode/peer early tail (seeds 25, 27, 29, ...)
                52, // state mail missing (35 of 38 seed % 8 == 1)
                83, 87, 89, // peer/peer-paused variants
                94, 102, 108, 109, 110, 111, // show/hide tails
                114, 115, 116, 117, 118, 120, // mode 1/0 tails
                123, 124, 125, 126, 127, // countdown/live tails
                131, 132, 133, 135, 142, // grace/peer-quiet tails
            ],
            &wait_popup_setup,
        );
    }

    /// Each tail writes the mode the popup ends in (hide 0, show-waiting 1,
    /// show-countdown 2, untouched 9).
    #[test]
    fn c_game_comm_update_wait_popup_arms() {
        use crate::difftest::run_generated;
        // (show, ui_null, found_null, mode, local, peer, w, want_mode)
        let rows: [(u32, u32, u32, u32, u32, u32, u32, u32); 4] = [
            // Mode 7 hides through the tail: 0.
            (1, 0, 0, 7, 0, 0, 5, 0),
            // Hidden, then shown counting down: 2.
            (1, 0, 0, 0, 0, 0, 5, 2),
            // Peer pause picks the other message, still shows waiting: 1.
            (1, 0, 0, 0, 0, 1, 5, 1),
            // No UI manager: the mode is untouched.
            (1, 1, 0, 9, 0, 0, 5, 9),
        ];
        for (show, ui_null, found_null, mode, local, peer, w, want) in rows {
            for hand in [false, true] {
                let mut c = machine_box(0x258c_b0);
                c.g[A0][0] = sx(WAIT_POPUP_COMM);
                c.bus.write32(WAIT_POPUP_COMM + WAIT_POPUP_RESULT, 7);
                c.bus.write32(WAIT_POPUP_COMM + WAIT_POPUP_SHOW_WAIT, show);
                c.bus.write32(WAIT_POPUP_COMM + WAIT_POPUP_MODE, mode);
                c.bus
                    .write32(WAIT_POPUP_COMM + WAIT_POPUP_LOCAL_PAUSED, local);
                c.bus
                    .write32(WAIT_POPUP_COMM + WAIT_POPUP_PEER_PAUSED, peer);
                c.bus.write32(WAIT_POPUP_COMM + WAIT_POPUP_RESUME_GRACE, 1);
                c.bus.write32(GAME_GP - 0x848, WAIT_POPUP_APP);
                c.bus.write32(GAME_GP - 0x84c, WAIT_POPUP_Y);
                c.bus.write32(WAIT_POPUP_APP + 0x84, WAIT_POPUP_MGR);
                c.bus.write32(WAIT_POPUP_APP + 0x8c, WAIT_POPUP_STROBJ);
                c.bus.write32(
                    WAIT_POPUP_MGR + 0x48,
                    if ui_null != 0 { 0 } else { WAIT_POPUP_UIMGR },
                );
                c.bus.write32(WAIT_POPUP_MGR + 0x214, 3);
                c.bus.write32(WAIT_POPUP_MGR + 0xc, WAIT_POPUP_W);
                c.bus.write32(WAIT_POPUP_W, w);
                c.bus.write32(WAIT_POPUP_Y + 0x550, 0);
                c.bus.write32(WAIT_POPUP_STROBJ + 0x4, WAIT_POPUP_STRS1);
                c.bus.write16(WAIT_POPUP_STRS1 + 0x20, 0);
                c.bus.write32(WAIT_POPUP_STRS1 + 0x24, fakes::FAKE + 0x10);
                c.bus.write32(
                    lobbyrig_mail(0x0039_f9d8),
                    if found_null != 0 { 0 } else { WAIT_POPUP_STATE },
                );
                c.bus.write32(WAIT_POPUP_STATE + 0x8, WAIT_POPUP_POPUP);
                c.bus.write16(WAIT_POPUP_POPUP + 0xc0, 0);
                c.bus.write32(WAIT_POPUP_POPUP + 0xc4, fakes::FAKE + 0x20);
                if hand {
                    run_generated(&mut c, c_game_comm_update_wait_popup);
                } else {
                    run_generated(&mut c, ee::s06::f_00258cb0__generated);
                }
                assert_eq!(c.bus.read32(WAIT_POPUP_COMM + WAIT_POPUP_MODE), want);
            }
        }
    }

    /// The negative mode arm and the mode-0 / countdown-2 exit: the first
    /// hides (mode 0), the second leaves the mode untouched (where the
    /// show tail would set 2).
    #[test]
    fn c_game_comm_update_wait_popup_arms2() {
        use crate::difftest::run_generated;
        // (mode, local, peer, w, y, want_mode)
        let rows: [(u32, u32, u32, u32, u32, u32); 2] = [
            // Negative mode takes the hide tail: 0.
            (0xffff_ffff, 0, 0, 5, 0, 0),
            // Mode 0, local clear, peer set, W past the window, countdown
            // at 2: the early exit leaves the mode alone.
            (0, 0, 1, 6, 2, 0),
        ];
        for (mode, local, peer, w, y, want) in rows {
            for hand in [false, true] {
                let mut c = machine_box(0x258c_b0);
                c.g[A0][0] = sx(WAIT_POPUP_COMM);
                c.bus.write32(WAIT_POPUP_COMM + WAIT_POPUP_RESULT, 7);
                c.bus.write32(WAIT_POPUP_COMM + WAIT_POPUP_SHOW_WAIT, 1);
                c.bus.write32(WAIT_POPUP_COMM + WAIT_POPUP_MODE, mode);
                c.bus
                    .write32(WAIT_POPUP_COMM + WAIT_POPUP_LOCAL_PAUSED, local);
                c.bus
                    .write32(WAIT_POPUP_COMM + WAIT_POPUP_PEER_PAUSED, peer);
                c.bus.write32(WAIT_POPUP_COMM + WAIT_POPUP_RESUME_GRACE, 1);
                c.bus.write32(GAME_GP - 0x848, WAIT_POPUP_APP);
                c.bus.write32(GAME_GP - 0x84c, WAIT_POPUP_Y);
                c.bus.write32(WAIT_POPUP_APP + 0x84, WAIT_POPUP_MGR);
                c.bus.write32(WAIT_POPUP_APP + 0x8c, WAIT_POPUP_STROBJ);
                c.bus.write32(WAIT_POPUP_MGR + 0x48, WAIT_POPUP_UIMGR);
                c.bus.write32(WAIT_POPUP_MGR + 0x214, 3);
                c.bus.write32(WAIT_POPUP_MGR + 0xc, WAIT_POPUP_W);
                c.bus.write32(WAIT_POPUP_W, w);
                c.bus.write32(WAIT_POPUP_Y + 0x550, y);
                c.bus.write32(WAIT_POPUP_STROBJ + 0x4, WAIT_POPUP_STRS1);
                c.bus.write16(WAIT_POPUP_STRS1 + 0x20, 0);
                c.bus.write32(WAIT_POPUP_STRS1 + 0x24, fakes::FAKE + 0x10);
                c.bus.write32(lobbyrig_mail(0x0039_f9d8), WAIT_POPUP_STATE);
                c.bus.write32(WAIT_POPUP_STATE + 0x8, WAIT_POPUP_POPUP);
                c.bus.write16(WAIT_POPUP_POPUP + 0xc0, 0);
                c.bus.write32(WAIT_POPUP_POPUP + 0xc4, fakes::FAKE + 0x20);
                if hand {
                    run_generated(&mut c, c_game_comm_update_wait_popup);
                } else {
                    run_generated(&mut c, ee::s06::f_00258cb0__generated);
                }
                assert_eq!(c.bus.read32(WAIT_POPUP_COMM + WAIT_POPUP_MODE), want);
            }
        }
    }

    // ------------------------------------------------------------------
    // `cGameComm_SendSyncCheck` (0x258f20).
}
