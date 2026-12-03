//! `src/lib/sif.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::abi;
use crate::call::call_ptr;
use crate::call::guest;
use crate::call::Callee;
use crate::events::deliver_event_here;
use crate::events::event_due;
use ssx3_ee as ee;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[
    (0x0042_4180, sce_sif_set_dchain, "sceSifSetDChain"),
    (0x0042_41a0, sce_sif_set_reg, "sceSifSetReg"),
    (0x0042_41b0, sce_sif_get_reg, "sceSifGetReg"),
    (
        0x0042_5ce0,
        sce_sif_cmd_change_addr_handler,
        "sceSifCmd_ChangeAddrHandler",
    ),
    (
        0x0042_6050,
        sce_sif_remove_cmd_handler,
        "sceSifRemoveCmdHandler",
    ),
    (0x0042_61f0, isce_sif_send_cmd, "isceSifSendCmd"),
    (0x0042_6408, sce_sif_init_rpc, "sceSifInitRpc"),
    (0x0042_65a8, sce_sif_exit_rpc, "sceSifExitRpc"),
    (0x0042_6698, sce_sif_rpc_get_fpacket, "sceSifRpc_GetFPacket"),
    (
        0x0042_66c8,
        sce_sif_rpc_get_fpacket2,
        "sceSifRpc_GetFPacket2",
    ),
    (0x0042_6078, _sce_sif_send_cmd, "_sceSifSendCmd"),
    (0x0042_41d0, deci2_call, "Deci2Call"),
    (
        0x0042_6a48,
        sce_sif_rpc_search_svdata,
        "sceSifRpc_SearchSvdata",
    ),
    (
        0x0042_6a98,
        sce_sif_rpc_request_bind,
        "sceSifRpc_RequestBind",
    ),
    (
        0x0042_6c88,
        sce_sif_rpc_request_call,
        "sceSifRpc_RequestCall",
    ),
    (0x0042_6f48, sce_sif_set_rpc_queue, "sceSifSetRpcQueue"),
    (0x0042_70b0, sce_sif_remove_rpc, "sceSifRemoveRpc"),
    (
        0x0042_7148,
        sce_sif_remove_rpc_queue,
        "sceSifRemoveRpcQueue",
    ),
    (
        0x0042_71d8,
        sce_sif_get_next_request,
        "sceSifGetNextRequest",
    ),
    (0x0042_7230, sce_sif_exec_request, "sceSifExecRequest"),
];

// ---------------------------------------------------------------------------
// Shared direct-call targets (address, readable alias in the generated shard).

pub(crate) mod callee {
    use super::ee;
    use super::Callee;

    /// Memory set. (`0x0041_6210`).
    pub(crate) const MEMSET: Callee = Callee {
        addr: 0x0041_6210,
        f: ee::s15::f_00416210,
    };

    /// Start SIF DMA. (`0x0042_4160`).
    pub(crate) const SET_DMA: Callee = Callee {
        addr: 0x0042_4160,
        f: ee::s15::sceSifSetDma,
    };

    /// `isceSifSetDma` (`0x00424170`).
    pub(crate) const ISET_DMA: Callee = Callee {
        addr: 0x0042_4170,
        f: ee::s15::f_00424170,
    };

    /// Read an SIF register. (`0x0042_41b0`).
    pub(crate) const GET_REG: Callee = Callee {
        addr: 0x0042_41b0,
        f: ee::s15::sceSifGetReg,
    };

    /// Write back the data cache. (`0x0042_6358`).
    pub(crate) const WRITEBACK: Callee = Callee {
        addr: 0x0042_6358,
        f: ee::s15::sceSifWriteBackDCache,
    };

    /// Enable interrupts. (`0x0042_c0c0`).
    pub(crate) const EINTR: Callee = Callee {
        addr: 0x0042_c0c0,
        f: ee::s15::f_0042c0c0,
    };

    /// `sceSifGetSreg` (`0x0042_5cf0`).
    pub(crate) const GET_SREG: Callee = Callee {
        addr: 0x0042_5cf0,
        f: ee::s15::sceSifGetSreg,
    };

    pub(super) use crate::game::lib::cdvd::callee::ADD_CMD_HANDLER;

    /// `sceSifSendCmd` (`0x0042_61b0`).
    pub(crate) const SEND_CMD: Callee = Callee {
        addr: 0x0042_61b0,
        f: ee::s15::sceSifSendCmd,
    };

    /// `sceSifInitCmd` (`0x0042_5d38`; shared with `buddyapi`).
    pub(crate) use crate::game::dirtysock::buddyapi::callee::SCE_SIF_INIT_CMD as INIT_CMD;

    /// `sceSifExitCmd` (`0x0042_5fb8`).
    pub(crate) const EXIT_CMD: Callee = Callee {
        addr: 0x0042_5fb8,
        f: ee::s15::f_00425fb8,
    };

    /// Inner `_sceSifSendCmd` (`0x0042_6078`; `SEND_CMD` is its wrapper).
    pub(crate) const SEND_CMD_INNER: Callee = Callee {
        addr: 0x0042_6078,
        f: ee::s15::f_00426078,
    };

    /// `DisableDmac` (`0x0042_4950`).
    pub(crate) const DISABLE_DMAC: Callee = Callee {
        addr: 0x0042_4950,
        f: ee::s15::f_00424950,
    };

    /// `RemoveDmacHandler` (`0x0042_3ad0`).
    pub(crate) const REMOVE_DMAC_HANDLER: Callee = Callee {
        addr: 0x0042_3ad0,
        f: ee::s15::f_00423ad0,
    };

    /// `sceSifRpc_GetFPacket` (`0x0042_6698`).
    pub(crate) const GET_FPACKET: Callee = Callee {
        addr: 0x0042_6698,
        f: ee::s15::f_00426698,
    };

    /// `sceSifRpc_GetFPacket2` (`0x004266c8`).
    pub(crate) const GET_FPACKET2: Callee = Callee {
        addr: 0x0042_66c8,
        f: ee::s15::f_004266c8,
    };

    /// `sceSifRpc_SearchSvdata` (`0x00426a48`; same-module call).
    pub(crate) const SEARCH_SVDATA: Callee = Callee {
        addr: 0x0042_6a48,
        f: ee::s15::f_00426a48,
    };

    /// `AddDmacHandler` (`0x00423ab0`).
    pub(crate) const ADD_DMAC_HANDLER: Callee = Callee {
        addr: 0x0042_3ab0,
        f: ee::s15::f_00423ab0,
    };

    /// `EnableDmac` (`0x004249b8`, the interrupt-saving wrapper).
    pub(crate) const ENABLE_DMAC: Callee = Callee {
        addr: 0x0042_49b8,
        f: ee::s15::f_004249b8,
    };

    /// `SleepThread` (`0x0042_3cc0`; shared with `buddyapi`).
    pub(super) use crate::game::lib::cdvd::callee::DINTR;
}

/// The `syscall` trap: `pc = ret`, invoke the hook at `at`; `false` when the
/// hook unwound (a thread switch mid-syscall).
#[inline]
pub(crate) fn do_syscall(c: &mut Cpu, at: u32, ret: u32) -> bool {
    c.pc = ret;
    c.syscall(at);
    c.pc == ret
}

/// The final due-event check of a syscall wrapper (result ignored, as in the
/// compiled code).
#[inline]
pub(crate) fn event_if_due(c: &mut Cpu) {
    if event_due(c) {
        deliver_event_here(c, c.pc);
    }
}

/// One `syscall` wrapper: 4 cycles, `v1 = code`, trap at `at`, return to
/// `ret`, then a due-event check and `jr ra`.
#[inline]
pub(crate) fn syscall_wrapper(c: &mut Cpu, code: u32, at: u32, ret: u32) {
    c.cycles += 4;
    c.g[V1][0] = sx(code);
    if !do_syscall(c, at, ret) {
        return;
    }
    event_if_due(c);
    abi::ret(c);
}

// ---------------------------------------------------------------------------
// Kernel syscall wrappers.

/// `int sceSifSetDma(SifDmaTransfer* t, int len)` (0x424160): syscall 0x77.
pub fn sce_sif_set_dma(c: &mut Cpu) {
    syscall_wrapper(c, 0x77, 0x0042_4164, 0x0042_4168);
}

/// `int sceSifDmaStat(unsigned int id)` (0x424140): syscall 0x76.
pub fn sce_sif_dma_stat(c: &mut Cpu) {
    syscall_wrapper(c, 0x76, 0x0042_4144, 0x0042_4148);
}

pub(crate) mod sif_cmd {

    pub const DATA: u32 = 0x0052_bcd8;

    /// Pointer to the receive buffer (first byte: packet size).
    pub const RECV: u32 = 0x0;

    /// System command handlers (`{func, data}` pairs) and their count.
    pub const SYS_TABLE: u32 = 0xc;

    pub const SYS_COUNT: u32 = 0x10;

    /// User command handlers and their count.
    pub const USR_TABLE: u32 = 0x14;

    pub const USR_COUNT: u32 = 0x18;

    /// Packet header: the command id (bit 31: system command).
    pub const PKT_CID: u32 = 0x8;
}

// ---------------------------------------------------------------------------
// Shared SIF-RPC / memory-card RPC layout.
// ---------------------------------------------------------------------------

#[cfg(test)]
/// The RPC manager's packet pool (`libmrpc_GetPacket`): a counter, the
/// packet array and its length.
pub(crate) const MRPC_POOL: u32 = 0x0052_8fc0;

pub(crate) mod sif_cmd_table {

    /// Table pointer used for system commands (`cid < 0`, `0x0052_bce4`).
    pub(crate) const SYS_TABLE: u32 = 0x0052_bce4;

    /// Table pointer used for user commands (`cid >= 0`, `0x0052_bcec`).
    pub(crate) const USER_TABLE: u32 = 0x0052_bcec;
}

/// `int sceSifInitRpc(void)` (0x00426408): bring up SIF RPC. The first call
/// disables interrupts, runs `sceSifInitCmd`, registers the four command
/// handlers and re-enables interrupts; then it waits for the IOP side
/// (spins on SREG 0 until the peer answers) and records the SIF register.
/// Later calls return at once through the client-word early exit.
pub fn sce_sif_init_rpc(c: &mut Cpu) {
    use callee::*;
    guest(c, |c| {
        c.cycles += 10;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x40));
        c.sd((c.g[SP][0] as u32).wrapping_add(0x30), c.g[RA][0]);
        c.sd((c.g[SP][0] as u32).wrapping_add(0x20), c.g[S2][0]);
        c.sd((c.g[SP][0] as u32).wrapping_add(0x10), c.g[S1][0]);
        c.g[RA][0] = sx(0x00426420);
        c.sd(c.g[SP][0] as u32, c.g[S0][0]);
        DINTR.call(c, 0x00426420)?;
        c.g[V1][0] = 0x450000;
        c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x5180));
        c.g[S1][0] = 0x1;
        // The client word is set after the first bring-up: later calls
        // take the early exit (the `S1 = 1` runs on both paths).
        if c.g[V0][0] == 0u64 {
            c.cycles += 60;
            c.g[RA][0] = sx(0x00426450);
            c.sw((c.g[V1][0] as u32).wrapping_add(0x5180), c.g[S1][0]);
            EINTR.call(c, 0x00426450)?;
            c.g[RA][0] = sx(0x00426458);
            INIT_CMD.call(c, 0x00426458)?;
            c.g[RA][0] = sx(0x00426460);
            DINTR.call(c, 0x00426460)?;
            c.g[V1][0] = 0x530000;
            c.g[T0][0] = 0x530000;
            c.g[S2][0] = sx((c.g[V1][0] as u32).wrapping_sub(0x4180));
            c.g[A2][0] = 0x530000;
            c.g[A3][0] = 0x530000;
            c.g[S0][0] = sx((c.g[T0][0] as u32).wrapping_sub(0x2980));
            c.g[V1][0] = 0x20;
            c.g[V0][0] = 0x20000000;
            c.g[A2][0] = sx((c.g[A2][0] as u32).wrapping_sub(0x3980));
            c.g[A3][0] = sx((c.g[A3][0] as u32).wrapping_sub(0x3180));
            c.g[A2][0] = c.g[A2][0] | c.g[V0][0];
            c.g[A3][0] = c.g[A3][0] | c.g[V0][0];
            c.sw((c.g[S0][0] as u32).wrapping_add(0x20), c.g[V1][0]);
            c.g[V0][0] = c.g[S2][0] | c.g[V0][0];
            c.sw((c.g[T0][0] as u32).wrapping_sub(0x2980), c.g[S1][0]);
            c.g[A1][0] = 0x420000;
            c.sw((c.g[S0][0] as u32).wrapping_add(0x14), c.g[A2][0]);
            c.g[A0][0] = 0xffffffff80000000;
            c.sw((c.g[S0][0] as u32).wrapping_add(0x4), c.g[V0][0]);
            c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x6708));
            c.sw((c.g[S0][0] as u32).wrapping_add(0x1c), c.g[A3][0]);
            c.g[A0][0] = c.g[A0][0] | 0x8;
            c.g[A2][0] = c.g[S0][0];
            c.sw((c.g[S0][0] as u32).wrapping_add(0x8), c.g[V1][0]);
            c.sw((c.g[S0][0] as u32).wrapping_add(0xc), 0u64);
            c.sw((c.g[S0][0] as u32).wrapping_add(0x10), 0u64);
            c.sw((c.g[S0][0] as u32).wrapping_add(0x18), c.g[V1][0]);
            c.g[RA][0] = sx(0x004264d4);
            c.sw((c.g[S0][0] as u32).wrapping_add(0x24), 0u64);
            ADD_CMD_HANDLER.call(c, 0x004264d4)?;
            c.g[A1][0] = 0x420000;
            c.g[A0][0] = 0xffffffff80000000;
            c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x6a98));
            c.g[A0][0] = c.g[A0][0] | 0x9;
            c.g[RA][0] = sx(0x004264ec);
            c.g[A2][0] = c.g[S0][0];
            ADD_CMD_HANDLER.call(c, 0x004264ec)?;
            c.g[A1][0] = 0x420000;
            c.g[A0][0] = 0xffffffff80000000;
            c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x6c88));
            c.g[A0][0] = c.g[A0][0] | 0xa;
            c.g[RA][0] = sx(0x00426504);
            c.g[A2][0] = c.g[S0][0];
            ADD_CMD_HANDLER.call(c, 0x00426504)?;
            c.g[A1][0] = 0x420000;
            c.g[A0][0] = 0xffffffff80000000;
            c.g[A1][0] = sx((c.g[A1][0] as u32).wrapping_add(0x6820));
            c.g[A2][0] = c.g[S0][0];
            c.g[RA][0] = sx(0x0042651c);
            c.g[A0][0] = c.g[A0][0] | 0xc;
            ADD_CMD_HANDLER.call(c, 0x0042651c)?;
            c.g[RA][0] = sx(0x00426524);
            EINTR.call(c, 0x00426524)?;
            c.g[A0][0] = 0xffffffff80000000;
            c.g[RA][0] = sx(0x00426530);
            c.g[A0][0] = c.g[A0][0] | 0x2;
            GET_REG.call(c, 0x00426530)?;
            c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x30));
            // A live SIF register means the peer answered: restore and
            // return (the delay-slot `RA` restore runs on both paths).
            if c.g[V0][0] != 0u64 {
                c.cycles += 5;
                c.g[S2][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x20));
                c.g[S1][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x10));
                c.g[S0][0] = c.ld(c.g[SP][0] as u32);
                let t = c.g[RA][0] as u32;
                c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x40));
                c.pc = t;
                return Ok(());
            }
            // Otherwise send the init packet and wait for the peer.
            c.cycles += 10;
            c.g[A1][0] = sx((c.g[S2][0] as u32).wrapping_add(0x40));
            c.g[A0][0] = 0xffffffff80000000;
            c.sw((c.g[A1][0] as u32).wrapping_add(0xc), c.g[S1][0]);
            c.g[A0][0] = c.g[A0][0] | 0x2;
            c.g[A2][0] = 0x10;
            c.g[A3][0] = 0u64;
            c.g[T0][0] = 0u64;
            c.g[RA][0] = sx(0x0042655c);
            c.g[T1][0] = 0u64;
            SEND_CMD.call(c, 0x0042655c)?;
            loop {
                c.cycles += 4;
                c.g[RA][0] = sx(0x00426568);
                c.g[A0][0] = 0u64;
                GET_SREG.call(c, 0x00426568)?;
                let waiting = c.g[V0][0] == 0u64;
                c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x30));
                if waiting {
                    if event_due(c) {
                        deliver_event_here(c, 0x00426560);
                    }
                    continue;
                }
                break;
            }
            c.cycles += 8;
            c.g[A0][0] = 0xffffffff80000000;
            c.g[S2][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x20));
            c.g[A1][0] = 0x1;
            c.g[S1][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x10));
            c.g[A0][0] = c.g[A0][0] | 0x2;
            c.g[S0][0] = c.ld(c.g[SP][0] as u32);
            c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x40));
            // Tail call: SetReg returns straight to our caller.
            c.pc = 0x004241a0;
            (ee::s15::sceSifSetReg)(c);
            return Ok(());
        }
        c.cycles += 6;
        c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x30));
        c.g[S2][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x20));
        c.g[S1][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x10));
        c.g[S0][0] = c.ld(c.g[SP][0] as u32);
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x40));
        // Tail call: EIntr returns straight to our caller.
        c.pc = 0x0042c0c0;
        (ee::s15::EIntr)(c);
        return Ok(());
    });
}

/// `int isceSifDmaStat(unsigned int id)` (0x424150): syscall -0x76 (0xffffff8a).
pub fn isce_sif_dma_stat(c: &mut Cpu) {
    syscall_wrapper(c, 0xffffff8a, 0x0042_4154, 0x0042_4158);
}

/// `int isceSifSetDma(SifDmaTransfer* t, int len)` (0x424170): syscall -0x77 (0xffffff89).
pub fn isce_sif_set_dma(c: &mut Cpu) {
    syscall_wrapper(c, 0xffffff89, 0x0042_4174, 0x0042_4178);
}

/// `int sceSifSetDChain(void)` (0x424180): syscall 0x78.
pub fn sce_sif_set_dchain(c: &mut Cpu) {
    syscall_wrapper(c, 0x78, 0x0042_4184, 0x0042_4188);
}

/// `int sceSifSetReg(int reg, unsigned int val)` (0x4241a0): syscall 0x79.
pub fn sce_sif_set_reg(c: &mut Cpu) {
    syscall_wrapper(c, 0x79, 0x0042_41a4, 0x0042_41a8);
}

/// `unsigned int sceSifGetReg(int reg)` (0x4241b0): syscall 0x7a.
pub fn sce_sif_get_reg(c: &mut Cpu) {
    syscall_wrapper(c, 0x7a, 0x0042_41b4, 0x0042_41b8);
}

/// `int Deci2Call(...)` (0x4241d0): syscall 0x7c.
pub fn deci2_call(c: &mut Cpu) {
    syscall_wrapper(c, 0x7c, 0x0042_41d4, 0x0042_41d8);
}

/// `isceSifSendCmd` (0x4261f0): repack the SIF send registers around
/// `_sceSifSendCmd` (moves `a1` into the command slot, `a2`/`a3` down one).
pub fn isce_sif_send_cmd(c: &mut Cpu) {
    use callee::*;
    guest(c, |c| {
        c.cycles += 15;
        c.g[V0][0] = c.g[A2][0];
        c.g[V1][0] = c.g[A3][0];
        c.g[T3][0] = c.g[T0][0];
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x10));
        c.g[T2][0] = c.g[T1][0];
        c.g[A2][0] = c.g[A1][0];
        c.sd(c.g[SP][0] as u32, c.g[RA][0]);
        c.g[A3][0] = c.g[V0][0];
        c.g[T0][0] = c.g[V1][0];
        c.g[T1][0] = c.g[T3][0];
        c.g[RA][0] = sx(0x00426220);
        c.g[A1][0] = 0x1;
        SEND_CMD_INNER.call(c, 0x00426220)?;
        c.g[RA][0] = c.ld(c.g[SP][0] as u32);
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x10));
        c.pc = t;
        return Ok(());
    });
}

/// `_sceSifSendCmd` (0x00426078): build the SIF send packet at the caller's
/// buffer and kick the DMA off. Sizes in `0x10..=0x70` go inline (below
/// `0x10` and above `0x70` take the early exit with 0); the length word
/// decides between the packet fill, the empty store and the early exit; the
/// `S3` flag (argument `a1`) bit 0 picks the DMA start, bit 2 the write-back.
pub fn _sce_sif_send_cmd(c: &mut Cpu) {
    use callee::*;
    guest(c, |c| {
        c.cycles += 16;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x80));
        c.sd((c.g[SP][0] as u32).wrapping_add(0x30), c.g[S1][0]);
        c.sd((c.g[SP][0] as u32).wrapping_add(0x60), c.g[S4][0]);
        c.g[S1][0] = c.g[A3][0];
        c.sd((c.g[SP][0] as u32).wrapping_add(0x50), c.g[S3][0]);
        c.g[S4][0] = c.g[A0][0];
        c.sd((c.g[SP][0] as u32).wrapping_add(0x20), c.g[S0][0]);
        c.g[V0][0] = sx((c.g[S1][0] as u32).wrapping_sub(0x10));
        c.g[S3][0] = c.g[A1][0];
        c.sd((c.g[SP][0] as u32).wrapping_add(0x70), c.g[RA][0]);
        c.sd((c.g[SP][0] as u32).wrapping_add(0x40), c.g[S2][0]);
        c.g[S0][0] = c.g[A2][0];
        c.g[A0][0] = c.g[T0][0];
        c.g[V0][0] = (c.g[V0][0] < 0x61u64) as u64;
        c.g[A1][0] = c.g[T2][0];
        // Small sizes go inline; anything bigger leaves through the early
        // exit with 0 (the delay-slot `A1 = T2` runs on both paths).
        if c.g[V0][0] == 0u64 {
            c.cycles += 2;
            c.g[V0][0] = 0u64;
            // Join `break 'b_42618c`: the shared restore below (one `RA`
            // load, matching the generated join).
            c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x70));
            c.cycles += 1;
        } else {
            if (c.g[A1][0] as i64) <= 0 {
                // Empty packet: clear the header words.
                c.cycles += 2 + 3;
                c.g[S2][0] = 0u64;
                c.g[V0][0] = c.lbu(c.g[S0][0] as u32);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x4), 0u64);
                c.sw(c.g[S0][0] as u32, c.g[V0][0]);
                // Generated `+1` block.
                c.cycles += 1;
                c.g[A1][0] = sx((c.g[S2][0] as u32) << 4);
            } else {
                // Fill the packet header.
                c.cycles += 2 + 12;
                c.g[V0][0] = c.lbu(c.g[S0][0] as u32);
                c.g[V1][0] = sx((c.g[A1][0] as u32) << 8);
                c.sw((c.g[S0][0] as u32).wrapping_add(0x4), c.g[T1][0]);
                c.g[S2][0] = 0x1;
                c.g[V0][0] = c.g[V0][0] | c.g[V1][0];
                c.sw(c.g[SP][0] as u32, c.g[A0][0]);
                c.sw(c.g[S0][0] as u32, c.g[V0][0]);
                c.g[V1][0] = c.g[S3][0] & 0x4;
                c.sw((c.g[SP][0] as u32).wrapping_add(0x4), c.g[T1][0]);
                c.sw((c.g[SP][0] as u32).wrapping_add(0x8), c.g[A1][0]);
                // (the `A1 = S2 << 4` below runs unless the write-back arm
                // takes it first; the delay-slot store runs on both).
                c.sw((c.g[SP][0] as u32).wrapping_add(0xc), 0u64);
                if c.g[V1][0] != 0u64 {
                    c.cycles += 4;
                    c.g[RA][0] = sx(0x00426100);
                    WRITEBACK.call(c, 0x00426100)?;
                    // The write-back arm rejoins past the `+1` block.
                    c.g[A1][0] = sx((c.g[S2][0] as u32) << 4);
                } else {
                    // Generated `+1` block.
                    c.cycles += 1;
                    c.g[A1][0] = sx((c.g[S2][0] as u32) << 4);
                }
            }
            // Commit the packet to the send area and kick the transfer.
            c.cycles += 23;
            c.g[V0][0] = 0x530000;
            c.g[A0][0] = c.lw((c.g[V0][0] as u32).wrapping_sub(0x4320));
            c.g[V1][0] = sx((c.g[SP][0] as u32).wrapping_add(c.g[A1][0] as u32));
            c.sw(c.g[V1][0] as u32, c.g[S0][0]);
            c.g[V0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x4));
            c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[A1][0] as u32));
            c.g[V1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x8));
            c.sw(c.g[V0][0] as u32, c.g[A0][0]);
            c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[A1][0] as u32));
            c.sw(c.g[V1][0] as u32, c.g[S1][0]);
            c.g[A0][0] = sx((c.g[SP][0] as u32).wrapping_add(0xc));
            c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_add(c.g[A1][0] as u32));
            c.sw((c.g[S0][0] as u32).wrapping_add(0x8), c.g[S4][0]);
            c.sb(c.g[S0][0] as u32, c.g[S1][0]);
            c.g[V0][0] = 0x44;
            c.sw(c.g[A0][0] as u32, c.g[V0][0]);
            c.g[A1][0] = c.g[S1][0];
            c.g[A0][0] = c.g[S0][0];
            c.g[RA][0] = sx(0x00426168);
            c.g[S2][0] = sx((c.g[S2][0] as u32).wrapping_add(0x1));
            WRITEBACK.call(c, 0x00426168)?;
            c.g[V0][0] = c.g[S3][0] & 0x1;
            c.g[A1][0] = c.g[S2][0];
            if c.g[V0][0] == 0u64 {
                c.cycles += 2;
                c.g[RA][0] = sx(0x0042618c);
                c.g[A0][0] = c.g[SP][0];
                SET_DMA.call(c, 0x0042618c)?;
                // Join `break 'b_42618c`: the shared restore below (one
                // `RA` load, matching the generated join).
                c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x70));
                c.cycles += 1;
            } else {
                c.cycles += 4;
                c.g[RA][0] = sx(0x0042617c);
                c.g[A0][0] = c.g[SP][0];
                ISET_DMA.call(c, 0x0042617c)?;
                // Joins the epilogue directly (`break 'b_426190`).
                c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x70));
            }
        }
        c.cycles += 7;
        c.g[S4][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x60));
        c.g[S3][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x50));
        c.g[S2][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x40));
        c.g[S1][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x30));
        c.g[S0][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x20));
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x80));
        c.pc = t;
        return Ok(());
    });
}

/// `int sceSifExitRpc(void)` (0x4265a8): run `sceSifExitCmd`, then clear the
/// SIF RPC client word.
pub fn sce_sif_exit_rpc(c: &mut Cpu) {
    use callee::*;
    guest(c, |c| {
        c.cycles += 9;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x10));
        c.sd(c.g[SP][0] as u32, c.g[RA][0]);
        c.g[RA][0] = sx(0x004265b8);
        EXIT_CMD.call(c, 0x004265b8)?;
        c.g[V0][0] = 0x450000;
        c.g[RA][0] = c.ld(c.g[SP][0] as u32);
        c.sw((c.g[V0][0] as u32).wrapping_add(0x5180), 0u64);
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x10));
        c.pc = t;
        return Ok(());
    });
}

/// `int sceSifRemoveCmdHandler(int cid)` (0x00426050): clear the handler
/// slot for `cid` in the user (`cid >= 0`) or system table.
pub fn sce_sif_remove_cmd_handler(c: &mut Cpu) {
    use sif_cmd_table::*;
    c.cycles += 2;
    c.g[V1][0] = sx((c.g[A0][0] as u32) << 3);
    if (c.g[A0][0] as i64) >= 0 {
        c.cycles += 2;
        c.g[V0][0] = 0x530000;
        c.g[A0][0] = c.lw(USER_TABLE);
    } else {
        c.cycles += 3;
        c.g[V0][0] = 0x530000;
        c.g[A0][0] = c.lw(SYS_TABLE);
    }
    c.cycles += 3;
    c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[A0][0] as u32));
    let t = c.g[RA][0] as u32;
    c.sw(c.g[V1][0] as u32, 0u64);
    c.pc = t;
}

/// `void sceSifCmd_ChangeAddrHandler(...)` (0x00425ce0): copy the address
/// word at `a0 + 0x10` to `a1 + 8`.
pub fn sce_sif_cmd_change_addr_handler(c: &mut Cpu) {
    c.cycles += 3;
    c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x10));
    let t = c.g[RA][0] as u32;
    c.sw((c.g[A1][0] as u32).wrapping_add(0x8), c.g[V0][0]);
    c.pc = t;
}

/// `void *sceSifRpc_GetFPacket(...)` (0x00426698): packet slot for the next
/// free packet: the remainder of the pool words + 1, scaled to a slot.
pub fn sce_sif_rpc_get_fpacket(c: &mut Cpu) {
    c.cycles += 5;
    c.g[A1][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x24));
    c.g[V1][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x18));
    c.div(0, 5, 3);
    // (both arms of the generated zero test fall through identically).
    c.cycles += 7;
    c.g[A1][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x14));
    c.g[V0][0] = c.hi[0];
    c.g[V1][0] = sx((c.g[V0][0] as u32).wrapping_add(0x1));
    c.g[V0][0] = sx((c.g[V0][0] as u32) << 6);
    c.sw((c.g[A0][0] as u32).wrapping_add(0x24), c.g[V1][0]);
    let t = c.g[RA][0] as u32;
    c.g[V0][0] = sx((c.g[A1][0] as u32).wrapping_add(c.g[V0][0] as u32));
    c.pc = t;
}

/// `void *sceSifRpc_GetFPacket2(...)` (0x004266c8): the packet at slot
/// `a1`, or the next free packet when `a1` is negative or past the count.
pub fn sce_sif_rpc_get_fpacket2(c: &mut Cpu) {
    use callee::*;
    guest(c, |c| {
        c.cycles += 3;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x10));
        let negative = (c.g[A1][0] as i64) < 0;
        c.sd(c.g[SP][0] as u32, c.g[RA][0]);
        let direct = if negative {
            true
        } else {
            c.cycles += 4;
            c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x20));
            c.g[V0][0] = ((c.g[A1][0] as i64) < (c.g[V0][0] as i64)) as u64;
            if c.g[V0][0] != 0u64 {
                c.g[V1][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x1c));
                false
            } else {
                true
            }
        };
        if direct {
            c.cycles += 4;
            c.g[RA][0] = sx(0x004266ec);
            GET_FPACKET.call(c, 0x004266ec)?;
            c.g[RA][0] = c.ld(c.g[SP][0] as u32);
        } else {
            c.cycles += 3;
            c.g[V0][0] = sx((c.g[A1][0] as u32) << 6);
            c.g[V0][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[V0][0] as u32));
            c.g[RA][0] = c.ld(c.g[SP][0] as u32);
        }
        c.cycles += 2;
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x10));
        c.pc = t;
        return Ok(());
    });
}

/// Native resume of `sce_sif_rpc_loop` (converted from the `generated` body): any entry
/// other than 0x004273f8, after an unwound callee or event.
#[allow(
    unreachable_code,
    unused_assignments,
    unused_labels,
    unused_mut,
    unused_variables
)]

/// `void *sceSifRpc_SearchSvdata(...)` (0x426a48): scan the server-data
/// buckets for the entry whose id matches `a0`; null when no bucket or no
/// entry matches. Both list walks check for due events on their back edge.
pub fn sce_sif_rpc_search_svdata(c: &mut Cpu) {
    guest(c, |c| {
        'b_426a8c: {
            c.cycles += 3;
            c.g[A1][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x28));
            let t = c.g[A1][0] == 0u64;
            if t {
                break 'b_426a8c;
            }
            c.cycles += 1;
            c.g[V1][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x8));
            'l_426a58: loop {
                'b_426a84: {
                    c.cycles += 2;
                    if c.g[V1][0] == 0u64 {
                        c.g[A1][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x14));
                        break 'b_426a84;
                    }
                    c.cycles += 2;
                    c.g[V0][0] = c.lw(c.g[V1][0] as u32);
                    'l_426a68: loop {
                        c.cycles += 2;
                        if c.g[V0][0] != c.g[A0][0] {
                            c.g[V1][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x38));
                            c.cycles += 2;
                            if c.g[V1][0] != 0u64 {
                                c.g[V0][0] = c.lw(c.g[V1][0] as u32);
                                if event_due(c) {
                                    deliver_event_here(c, 0x00426a68);
                                }
                                continue 'l_426a68;
                            }
                            c.cycles += 1;
                            c.g[A1][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x14));
                            break 'b_426a84;
                        }
                        c.cycles += 2;
                        let t = c.g[RA][0] as u32;
                        c.g[V0][0] = c.g[V1][0];
                        c.pc = t;
                        return Ok(());
                    }
                }
                c.cycles += 2;
                if c.g[A1][0] != 0u64 {
                    c.g[V1][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x8));
                    if event_due(c) {
                        deliver_event_here(c, 0x00426a58);
                    }
                    continue 'l_426a58;
                }
                break 'b_426a8c;
            }
        }
        c.cycles += 2;
        let t = c.g[RA][0] as u32;
        c.g[V0][0] = 0u64;
        c.pc = t;
        Ok(())
    })
}

/// `int sceSifRpc_RequestBind(...)` (0x426a98): allocate a bind packet
/// (`GetFPacket`), look the server data up (`SearchSvdata`) and, when
/// found, copy its words into the packet and send it (`isceSifSendCmd`,
/// tail call). Without a match, clear the server words instead.
pub fn sce_sif_rpc_request_bind(c: &mut Cpu) {
    use callee::*;
    guest(c, |c| {
        'b_426b14: {
            'b_426b04: {
                c.cycles += 23;
                c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x40));
                c.sd((c.g[SP][0] as u32).wrapping_add(0x10), c.g[S1][0]);
                c.sd(c.g[SP][0] as u32, c.g[S0][0]);
                c.g[S1][0] = c.g[A1][0];
                c.g[S0][0] = c.g[A0][0];
                c.sd((c.g[SP][0] as u32).wrapping_add(0x20), c.g[S2][0]);
                c.sd((c.g[SP][0] as u32).wrapping_add(0x30), c.g[RA][0]);
                c.g[A0][0] = c.g[S1][0];
                GET_FPACKET.call(c, 0x00426abc)?;
                c.g[S2][0] = c.g[V0][0];
                c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x1c));
                c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x14));
                c.g[V0][0] = 0xffffffff80000000;
                c.g[V0][0] = c.g[V0][0] | 0x9;
                c.sw((c.g[S2][0] as u32).wrapping_add(0x1c), c.g[A0][0]);
                c.sw((c.g[S2][0] as u32).wrapping_add(0x14), c.g[V1][0]);
                c.g[A1][0] = c.g[S1][0];
                c.sw((c.g[S2][0] as u32).wrapping_add(0x20), c.g[V0][0]);
                c.g[A0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x20));
                SEARCH_SVDATA.call(c, 0x00426ae8)?;
                c.g[V1][0] = c.g[V0][0];
                if c.g[V1][0] != 0u64 {
                    c.sw((c.g[S2][0] as u32).wrapping_add(0x24), c.g[V1][0]);
                    break 'b_426b04;
                }
                c.cycles += 4;
                c.sw((c.g[S2][0] as u32).wrapping_add(0x24), 0u64);
                c.sw((c.g[S2][0] as u32).wrapping_add(0x28), 0u64);
                let t = true;
                c.sw((c.g[S2][0] as u32).wrapping_add(0x2c), 0u64);
                if t {
                    break 'b_426b14;
                } else {
                    break 'b_426b04;
                }
            }
            c.cycles += 4;
            c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x8));
            c.sw((c.g[S2][0] as u32).wrapping_add(0x28), c.g[V0][0]);
            c.g[V1][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x14));
            c.sw((c.g[S2][0] as u32).wrapping_add(0x2c), c.g[V1][0]);
            break 'b_426b14;
        }
        c.cycles += 13;
        c.g[A1][0] = c.g[S2][0];
        c.g[A0][0] = 0xffffffff80000000;
        c.g[A0][0] = c.g[A0][0] | 0x8;
        c.g[A2][0] = 0x40;
        c.g[A3][0] = 0u64;
        c.g[S0][0] = c.ld(c.g[SP][0] as u32);
        c.g[T0][0] = 0u64;
        c.g[T1][0] = 0u64;
        c.g[S1][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x10));
        c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x30));
        c.g[S2][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x20));
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x40));
        // Tail call: `isceSifSendCmd` returns straight to our caller.
        c.pc = 0x004261f0;
        (ee::s15::f_004261f0)(c);
        Ok(())
    })
}

/// `sceSifRpc_RequestCall(void *pkt)` (0x426c88): append the server data
/// `sd = [pkt + 0x34]` to its queue `q = [sd + 0x40]` (head `q + 0xc` when
/// empty, else linked after the tail `q + 0x10`, which it becomes), copy
/// the call's words from the packet into `sd`, then wake the queue's
/// thread (`iWakeupThread`, a tail call) unless its id (`q + 0`) is
/// negative or its wake word (`q + 4`) is already set.
pub fn sce_sif_rpc_request_call(c: &mut Cpu) {
    guest(c, |c| {
        'b_426ca8: {
            'b_426ca4: {
                c.cycles += 5;
                c.g[A1][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x34));
                c.g[A2][0] = c.lw((c.g[A1][0] as u32).wrapping_add(0x40));
                c.g[V0][0] = c.lw((c.g[A2][0] as u32).wrapping_add(0xc));
                if c.g[V0][0] != 0u64 {
                    c.g[V0][0] = c.lw((c.g[A2][0] as u32).wrapping_add(0x10));
                    break 'b_426ca4;
                }
                c.cycles += 2;
                let t = true;
                c.sw((c.g[A2][0] as u32).wrapping_add(0xc), c.g[A1][0]);
                if t {
                    break 'b_426ca8;
                } else {
                    break 'b_426ca4;
                }
            }
            c.cycles += 1;
            c.sw((c.g[V0][0] as u32).wrapping_add(0x3c), c.g[A1][0]);
            break 'b_426ca8;
        }
        'b_426d0c: {
            c.cycles += 20;
            c.sw((c.g[A2][0] as u32).wrapping_add(0x10), c.g[A1][0]);
            c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x14));
            c.g[V1][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x1c));
            c.sw((c.g[A1][0] as u32).wrapping_add(0x20), c.g[V0][0]);
            c.sw((c.g[A1][0] as u32).wrapping_add(0x1c), c.g[V1][0]);
            c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x20));
            c.sw((c.g[A1][0] as u32).wrapping_add(0x24), c.g[V0][0]);
            c.g[V1][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x24));
            c.sw((c.g[A1][0] as u32).wrapping_add(0xc), c.g[V1][0]);
            c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x28));
            c.sw((c.g[A1][0] as u32).wrapping_add(0x28), c.g[V0][0]);
            c.g[V1][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x2c));
            c.sw((c.g[A1][0] as u32).wrapping_add(0x2c), c.g[V1][0]);
            c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x30));
            c.sw((c.g[A1][0] as u32).wrapping_add(0x30), c.g[V0][0]);
            c.g[V1][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x10));
            c.sw((c.g[A1][0] as u32).wrapping_add(0x34), c.g[V1][0]);
            c.g[A0][0] = c.lw(c.g[A2][0] as u32);
            let t = (c.g[A0][0] as i64) < 0;
            if t {
                break 'b_426d0c;
            }
            c.cycles += 3;
            c.g[V0][0] = c.lw((c.g[A2][0] as u32).wrapping_add(0x4));
            let t = c.g[V0][0] != 0u64;
            if t {
                break 'b_426d0c;
            }
            c.cycles += 2;
            // Tail return through `iWakeupThread` (no return check: the
            // function ends wherever the wakeup leaves `pc`).
            c.pc = 0x00424c50;
            (ee::s15::f_00424c50)(c);
            return Ok(());
        }
        c.cycles += 2;
        let t = c.g[RA][0] as u32;
        c.pc = t;
        Ok(())
    })
}

/// `int sceSifGetNextRequest(...)` (0x4271d8): under `DIntr`, take the
/// next queued request off the server entry (marking it taken), or report
/// the entry empty. The interrupt state is restored (`EIntr`) either way.
pub fn sce_sif_get_next_request(c: &mut Cpu) {
    guest(c, |c| {
        'b_427210: {
            'b_427204: {
                c.cycles += 9;
                c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x30));
                c.sd(c.g[SP][0] as u32, c.g[S0][0]);
                c.sd((c.g[SP][0] as u32).wrapping_add(0x10), c.g[S1][0]);
                c.sd((c.g[SP][0] as u32).wrapping_add(0x20), c.g[RA][0]);
                c.g[S0][0] = c.g[A0][0];
                callee::DINTR.call(c, 0x004271f0)?;
                c.g[S1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0xc));
                if c.g[S1][0] != 0u64 {
                    c.g[V1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x3c));
                    break 'b_427204;
                }
                c.cycles += 2;
                let t = true;
                c.sw((c.g[S0][0] as u32).wrapping_add(0x4), 0u64);
                if t {
                    break 'b_427210;
                } else {
                    break 'b_427204;
                }
            }
            c.cycles += 3;
            c.g[V0][0] = 0x1;
            c.sw((c.g[S0][0] as u32).wrapping_add(0x4), c.g[V0][0]);
            c.sw((c.g[S0][0] as u32).wrapping_add(0xc), c.g[V1][0]);
            break 'b_427210;
        }
        c.cycles += 8;
        callee::EINTR.call(c, 0x00427218)?;
        c.g[V0][0] = c.g[S1][0];
        c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x20));
        c.g[S1][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x10));
        c.g[S0][0] = c.ld(c.g[SP][0] as u32);
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x30));
        c.pc = t;
        Ok(())
    })
}

/// `sceSifExecRequest(void *sd)` (0x427230): run an RPC request: call the
/// server function (`sd + 4`) with the caches written back around it, take
/// a reply packet (`GetFPacket2` when the flag word's bit 2 is set, else
/// `GetFPacket`), then answer: with a reply count (`sd + 0x30`) through
/// `sceSifSendCmd`, retried until it succeeds; without one by
/// `sceSifSetDma` of the reply descriptors, waiting out a 0x100000-step
/// countdown and retrying while the start fails. Both retry loops check
/// for due events on their back edges.
pub fn sce_sif_exec_request(c: &mut Cpu) {
    use callee::*;
    guest(c, |c| {
        // 0x427274: run the queued request's handler below.
        c.cycles += 17;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x80));
        c.sd((c.g[SP][0] as u32).wrapping_add(0x60), c.g[S4][0]);
        c.sd((c.g[SP][0] as u32).wrapping_add(0x40), c.g[S2][0]);
        c.g[S4][0] = 0u64;
        c.sd((c.g[SP][0] as u32).wrapping_add(0x30), c.g[S1][0]);
        c.sd((c.g[SP][0] as u32).wrapping_add(0x70), c.g[RA][0]);
        c.g[S1][0] = c.g[A0][0];
        c.sd((c.g[SP][0] as u32).wrapping_add(0x50), c.g[S3][0]);
        c.sd((c.g[SP][0] as u32).wrapping_add(0x20), c.g[S0][0]);
        c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x4));
        c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x24));
        c.g[A1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
        let t = c.g[V0][0] as u32;
        c.g[A2][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xc));
        call_ptr(c, t, 0x00427268)?;
        c.g[S2][0] = c.g[V0][0];
        if c.g[S2][0] != 0u64 {
            c.g[S4][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x2c));
        }
        // 0x427288: flush a pending writeback below.
        c.cycles += 3;
        c.g[A1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0xc));
        if (c.g[A1][0] as i64) > 0 {
            c.cycles += 2;
            c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x8));
            WRITEBACK.call(c, 0x00427288)?;
        }
        // 0x427298: flush a pending second writeback below.
        c.cycles += 2;
        let t = (c.g[S4][0] as i64) <= 0;
        c.g[A0][0] = c.g[S2][0];
        if !t {
            c.cycles += 2;
            c.g[A1][0] = c.g[S4][0];
            WRITEBACK.call(c, 0x00427298)?;
        }
        // 0x4272d4 / 0x4272c4: take a free packet; a fragment pickup
        // uses the second-slot call below.
        c.cycles += 6;
        DINTR.call(c, 0x004272a0)?;
        c.g[A1][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x34));
        c.g[V0][0] = c.g[A1][0] & 0x4;
        let t = c.g[V0][0] == 0u64;
        c.g[A1][0] = sx(c.g[A1][0] as u32 >> 16);
        if t {
            c.cycles += 4;
            c.g[A0][0] = 0x530000;
            c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x2980));
            GET_FPACKET.call(c, 0x004272d0)?;
            c.g[S0][0] = c.g[V0][0];
        } else {
            c.cycles += 5;
            c.g[A0][0] = 0x530000;
            c.g[A0][0] = sx((c.g[A0][0] as u32).wrapping_sub(0x2980));
            GET_FPACKET2.call(c, 0x004272bc)?;
            c.g[S0][0] = c.g[V0][0];
        }
        // 0x4273dc / 0x427330 / 0x427300: send the command; a reply
        // already present runs the receive below, otherwise the send
        // loops above and rejoins at the tail below.
        let mut receive = false;
        c.cycles += 10;
        EINTR.call(c, 0x004272dc)?;
        c.g[V1][0] = 0xffffffff80000000;
        c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x1c));
        c.g[V1][0] = c.g[V1][0] | 0xa;
        c.sw((c.g[S0][0] as u32).wrapping_add(0x20), c.g[V1][0]);
        c.sw((c.g[S0][0] as u32).wrapping_add(0x1c), c.g[A0][0]);
        c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x30));
        if c.g[V0][0] == 0u64 {
            c.sw((c.g[S0][0] as u32).wrapping_add(0x18), 0u64);
            receive = true;
        } else {
            c.cycles += 1;
            loop {
                c.cycles += 10;
                c.g[A0][0] = 0xffffffff80000000;
                c.g[T0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x28));
                c.g[A0][0] = c.g[A0][0] | 0x8;
                c.g[A1][0] = c.g[S0][0];
                c.g[A2][0] = 0x40;
                c.g[A3][0] = c.g[S2][0];
                c.g[T1][0] = c.g[S4][0];
                SEND_CMD.call(c, 0x00427320)?;
                let t = c.g[V0][0] == 0u64;
                c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x70));
                if t {
                    if event_due(c) {
                        deliver_event_here(c, 0x00427300);
                    }
                    continue;
                }
                c.cycles += 2;
                c.g[S4][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x60));
                break;
            }
        }
        // 0x427354: stage the receive buffer below.
        if receive {
            c.cycles += 3;
            c.g[S3][0] = 0u64;
            let t = (c.g[S4][0] as i64) <= 0;
            c.sw((c.g[S0][0] as u32).wrapping_add(0x10), 0u64);
            if !t {
                c.cycles += 6;
                c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x28));
                c.g[S3][0] = 0x1;
                c.sw(c.g[SP][0] as u32, c.g[S2][0]);
                c.sw((c.g[SP][0] as u32).wrapping_add(0x4), c.g[V0][0]);
                c.sw((c.g[SP][0] as u32).wrapping_add(0x8), c.g[S4][0]);
                c.sw((c.g[SP][0] as u32).wrapping_add(0xc), 0u64);
            }
            c.cycles += 17;
            c.g[A1][0] = sx((c.g[S3][0] as u32) << 4);
            c.g[A0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x20));
            c.g[V1][0] = sx((c.g[SP][0] as u32).wrapping_add(c.g[A1][0] as u32));
            c.g[V0][0] = sx((c.g[SP][0] as u32).wrapping_add(0x4));
            c.sw(c.g[V1][0] as u32, c.g[S0][0]);
            c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[A1][0] as u32));
            c.sw(c.g[V0][0] as u32, c.g[A0][0]);
            c.g[V1][0] = sx((c.g[SP][0] as u32).wrapping_add(0x8));
            c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_add(c.g[A1][0] as u32));
            c.g[A0][0] = 0x40;
            c.g[V0][0] = sx((c.g[SP][0] as u32).wrapping_add(0xc));
            c.sw(c.g[V1][0] as u32, c.g[A0][0]);
            c.g[V0][0] = sx((c.g[V0][0] as u32).wrapping_add(c.g[A1][0] as u32));
            c.g[S3][0] = sx((c.g[S3][0] as u32).wrapping_add(0x1));
            c.sw(c.g[V0][0] as u32, 0u64);
            c.g[A0][0] = c.g[SP][0];
            // 0x427398 / 0x4273d8 / 0x4273b0: poll for the DMA reply;
            // an incomplete reply rearms the DMA above.
            loop {
                let mut retry_dma = false;
                c.cycles += 4;
                c.g[A1][0] = c.g[S3][0];
                SET_DMA.call(c, 0x004273a0)?;
                let t = c.g[V0][0] != 0u64;
                c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x70));
                if !t {
                    c.cycles += 2;
                    c.g[V1][0] = 0x100000;
                    c.g[A0][0] = 0xffffffffffffffff;
                    loop {
                        c.cycles += 7;
                        c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_sub(0x1));
                        let t = c.g[V1][0] != c.g[A0][0];
                        if t {
                            if event_due(c) {
                                deliver_event_here(c, 0x004273b0);
                            }
                            continue;
                        }
                        c.cycles += 2;
                        if c.g[V0][0] == 0u64 {
                            c.g[A0][0] = c.g[SP][0];
                            if event_due(c) {
                                deliver_event_here(c, 0x00427398);
                            }
                            retry_dma = true;
                            break;
                        }
                        c.cycles += 1;
                        c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x70));
                        break;
                    }
                    if retry_dma {
                        continue;
                    }
                }
                c.cycles += 1;
                c.g[S4][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x60));
                break;
            }
        }
        c.cycles += 6;
        c.g[S3][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x50));
        c.g[S2][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x40));
        c.g[S1][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x30));
        c.g[S0][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x20));
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x80));
        c.pc = t;
        Ok(())
    })
}

/// `int sceSifSetRpcQueue(...)` (0x426f48): under `DIntr`, park the queue
/// `a0` in the SIF pool (fixed head word): empty head takes it directly,
/// otherwise append after the last queued entry (the walk checks for due
/// events). The interrupt state is restored by the `EIntr` tail call.
pub fn sce_sif_set_rpc_queue(c: &mut Cpu) {
    guest(c, |c| {
        'b_426fc8: {
            'b_426f94: {
                c.cycles += 17;
                c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x30));
                c.sd((c.g[SP][0] as u32).wrapping_add(0x10), c.g[S1][0]);
                c.sd(c.g[SP][0] as u32, c.g[S0][0]);
                c.g[S1][0] = c.g[A0][0];
                c.sd((c.g[SP][0] as u32).wrapping_add(0x20), c.g[RA][0]);
                c.g[S0][0] = c.g[A1][0];
                callee::DINTR.call(c, 0x00426f64)?;
                c.g[V1][0] = 0x530000;
                c.sw(c.g[S1][0] as u32, c.g[S0][0]);
                c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_sub(0x2980));
                c.sw((c.g[S1][0] as u32).wrapping_add(0x4), 0u64);
                c.g[V0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x28));
                c.sw((c.g[S1][0] as u32).wrapping_add(0x8), 0u64);
                c.sw((c.g[S1][0] as u32).wrapping_add(0xc), 0u64);
                c.sw((c.g[S1][0] as u32).wrapping_add(0x10), 0u64);
                let t = c.g[V0][0] != 0u64;
                c.sw((c.g[S1][0] as u32).wrapping_add(0x14), 0u64);
                if t {
                    break 'b_426f94;
                }
                c.cycles += 2;
                let t = true;
                c.sw((c.g[V1][0] as u32).wrapping_add(0x28), c.g[S1][0]);
                if t {
                    break 'b_426fc8;
                } else {
                    break 'b_426f94;
                }
            }
            c.cycles += 4;
            c.g[A0][0] = c.g[V0][0];
            c.g[V1][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x14));
            if c.g[V1][0] == 0u64 {
                c.sw((c.g[A0][0] as u32).wrapping_add(0x14), c.g[S1][0]);
                break 'b_426fc8;
            }
            c.cycles += 1;
            'l_426fa8: loop {
                c.cycles += 7;
                c.g[A0][0] = c.g[V1][0];
                c.g[V0][0] = c.lw((c.g[A0][0] as u32).wrapping_add(0x14));
                c.g[V1][0] = c.g[V0][0];
                let t = c.g[V0][0] != 0u64;
                if t {
                    if event_due(c) {
                        deliver_event_here(c, 0x00426fa8);
                    }
                    continue 'l_426fa8;
                }
                c.cycles += 1;
                c.sw((c.g[A0][0] as u32).wrapping_add(0x14), c.g[S1][0]);
                break 'b_426fc8;
            }
        }
        c.cycles += 5;
        c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x20));
        c.g[S1][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x10));
        c.g[S0][0] = c.ld(c.g[SP][0] as u32);
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x30));
        // Tail call: `EIntr` returns straight to our caller.
        c.pc = 0x0042c0c0;
        (ee::s15::f_0042c0c0)(c);
        Ok(())
    })
}

/// `int sceSifRemoveRpc(...)` (0x4270b0): under `DIntr`, unlink the RPC
/// entry `a0` from its server's list: a head match drops it directly,
/// otherwise the list is walked (due events checked) for the entry whose
/// successor is `a0`, and the successor is skipped over.
pub fn sce_sif_remove_rpc(c: &mut Cpu) {
    guest(c, |c| {
        'b_427120: {
            'b_4270e8: {
                c.cycles += 11;
                c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x40));
                c.sd((c.g[SP][0] as u32).wrapping_add(0x20), c.g[S2][0]);
                c.sd((c.g[SP][0] as u32).wrapping_add(0x10), c.g[S1][0]);
                c.g[S2][0] = c.g[A1][0];
                c.sd(c.g[SP][0] as u32, c.g[S0][0]);
                c.sd((c.g[SP][0] as u32).wrapping_add(0x30), c.g[RA][0]);
                c.g[S1][0] = c.g[A0][0];
                callee::DINTR.call(c, 0x004270d0)?;
                c.g[S0][0] = c.lw((c.g[S2][0] as u32).wrapping_add(0x8));
                let t = c.g[S0][0] != c.g[S1][0];
                if t {
                    break 'b_4270e8;
                }
                c.cycles += 3;
                c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x38));
                let t = true;
                c.sw((c.g[S2][0] as u32).wrapping_add(0x8), c.g[V0][0]);
                if t {
                    break 'b_427120;
                } else {
                    break 'b_4270e8;
                }
            }
            c.cycles += 2;
            let t = c.g[S0][0] == 0u64;
            if t {
                break 'b_427120;
            }
            'b_42711c: {
                c.cycles += 3;
                c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x38));
                if c.g[V1][0] == c.g[S1][0] {
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x38));
                    break 'b_42711c;
                }
                c.cycles += 1;
                'l_427100: loop {
                    c.cycles += 3;
                    c.g[S0][0] = c.g[V1][0];
                    let t = c.g[S0][0] == 0u64;
                    if t {
                        break 'b_427120;
                    }
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x38));
                    let t = c.g[V0][0] != c.g[S1][0];
                    c.g[V1][0] = c.g[V0][0];
                    if t {
                        if event_due(c) {
                            deliver_event_here(c, 0x00427100);
                        }
                        continue 'l_427100;
                    }
                    c.cycles += 1;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x38));
                    break 'b_42711c;
                }
            }
            c.cycles += 1;
            c.sw((c.g[S0][0] as u32).wrapping_add(0x38), c.g[V0][0]);
            break 'b_427120;
        }
        c.cycles += 9;
        callee::EINTR.call(c, 0x00427128)?;
        c.g[V0][0] = c.g[S0][0];
        c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x30));
        c.g[S2][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x20));
        c.g[S1][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x10));
        c.g[S0][0] = c.ld(c.g[SP][0] as u32);
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x40));
        c.pc = t;
        Ok(())
    })
}

/// `int sceSifRemoveRpcQueue(...)` (0x427148): under `DIntr`, drop the
/// queue `a0` from the SIF pool's queue list (head or walked-to entry,
/// with due-event checks); the interrupt state is restored after.
pub fn sce_sif_remove_rpc_queue(c: &mut Cpu) {
    guest(c, |c| {
        'b_4271b8: {
            'b_427180: {
                c.cycles += 11;
                c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_sub(0x30));
                c.sd((c.g[SP][0] as u32).wrapping_add(0x10), c.g[S1][0]);
                c.sd(c.g[SP][0] as u32, c.g[S0][0]);
                c.sd((c.g[SP][0] as u32).wrapping_add(0x20), c.g[RA][0]);
                c.g[S1][0] = c.g[A0][0];
                callee::DINTR.call(c, 0x00427160)?;
                c.g[V1][0] = 0x530000;
                c.g[V1][0] = sx((c.g[V1][0] as u32).wrapping_sub(0x2980));
                c.g[S0][0] = c.lw((c.g[V1][0] as u32).wrapping_add(0x28));
                let t = c.g[S0][0] != c.g[S1][0];
                if t {
                    break 'b_427180;
                }
                c.cycles += 3;
                c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x14));
                let t = true;
                c.sw((c.g[V1][0] as u32).wrapping_add(0x28), c.g[V0][0]);
                if t {
                    break 'b_4271b8;
                } else {
                    break 'b_427180;
                }
            }
            c.cycles += 2;
            let t = c.g[S0][0] == 0u64;
            if t {
                break 'b_4271b8;
            }
            'b_4271b4: {
                c.cycles += 3;
                c.g[V1][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x14));
                if c.g[V1][0] == c.g[S1][0] {
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x14));
                    break 'b_4271b4;
                }
                c.cycles += 1;
                'l_427198: loop {
                    c.cycles += 3;
                    c.g[S0][0] = c.g[V1][0];
                    let t = c.g[S0][0] == 0u64;
                    if t {
                        break 'b_4271b8;
                    }
                    c.cycles += 3;
                    c.g[V0][0] = c.lw((c.g[S0][0] as u32).wrapping_add(0x14));
                    let t = c.g[V0][0] != c.g[S1][0];
                    c.g[V1][0] = c.g[V0][0];
                    if t {
                        if event_due(c) {
                            deliver_event_here(c, 0x00427198);
                        }
                        continue 'l_427198;
                    }
                    c.cycles += 1;
                    c.g[V0][0] = c.lw((c.g[S1][0] as u32).wrapping_add(0x14));
                    break 'b_4271b4;
                }
            }
            c.cycles += 1;
            c.sw((c.g[S0][0] as u32).wrapping_add(0x14), c.g[V0][0]);
            break 'b_4271b8;
        }
        c.cycles += 8;
        callee::EINTR.call(c, 0x004271c0)?;
        c.g[V0][0] = c.g[S0][0];
        c.g[RA][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x20));
        c.g[S1][0] = c.ld((c.g[SP][0] as u32).wrapping_add(0x10));
        c.g[S0][0] = c.ld(c.g[SP][0] as u32);
        let t = c.g[RA][0] as u32;
        c.g[SP][0] = sx((c.g[SP][0] as u32).wrapping_add(0x30));
        c.pc = t;
        Ok(())
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::difftest::events::driven;

    /// The SIF RPC packet pool `sceSifCallRpc` and `sceSifBindRpc` take packets
    /// from (`sceSifRpc_GetPacket`): a counter, the packet array and its length.
    pub(crate) const SIF_RPC_POOL: u32 = 0x0052_d680;

    /// [`SIF_RPC_POOL`]'s length (0 in a test machine: the calls fail at once).
    pub(crate) const SIF_RPC_POOL_COUNT: u32 = 0x0052_d688;

    use crate::difftest::elf_image;
    use crate::difftest::fakes::covered;
    use crate::difftest::fakes::machine;
    use crate::difftest::Rng;
    use crate::difftest::GAME_GP;

    use crate::difftest::scramble;

    use crate::difftest::DATA;

    pub(crate) const SEEDS: u32 = 200;

    pub(crate) fn syscall_test(gen: GuestFn, hand: GuestFn, salt: u64) {
        let setup = |c: &mut Cpu, seed: u32| {
            let mut r = machine(c, seed, salt, 1);
            for i in 0..4 {
                c.g[[A0, A1, A2, A3][i]][0] = (DATA + (r.next_u32() & 0xff0)) as u64;
            }
        };
        covered(gen, hand, SEEDS, &setup);
    }

    // ------------------------------------------------------------ syscalls

    #[test]
    fn sce_sif_set_dma_matches() {
        syscall_test(ssx3_ee::s15::f_00424160__generated, sce_sif_set_dma, 34);
    }

    #[test]
    fn sce_sif_dma_stat_matches() {
        syscall_test(ssx3_ee::s15::f_00424140__generated, sce_sif_dma_stat, 38);
    }

    use crate::difftest::check;
    use crate::difftest::events::check_events;
    use crate::difftest::events::schedule;
    use crate::difftest::require_paths;

    /// Free SIF RPC packet table at 0x52d680 so BIND_RPC and CALL_RPC can
    /// succeed headless: GetPacket reads the packet count at +8 and the
    /// first packet at +4, then claims a packet whose [pkt+0x10] bit0 is
    /// clear. Four free packets cover one BIND plus one CALL per side.
    /// Gated on `seed % 9 == 8`: other seeds keep count 0 (bind/call fail,
    /// old paths preserved). A free packet gates success the way the
    /// hardware does; exhausted/absent tables fail exactly as before.
    pub(crate) fn sif_packet_setup(c: &mut Cpu, seed: u32) {
        if seed % 9 == 8 {
            for i in 0..4u32 {
                c.bus.write32(DATA + 0x700 + 0x40 * i + 0x10, 0);
            }
            c.bus.write32(0x0052_d680, 0);
            c.bus.write32(0x0052_d684, DATA + 0x700);
            c.bus.write32(0x0052_d688, 4);
        } else {
            c.bus.write32(0x0052_d688, 0);
        }
    }

    use super::ee;

    /// Client struct for the SIF manager tests (`sceSifMCallRpc` et al.).
    pub(crate) const SIF_CLIENT: u32 = DATA + 0x100;

    const GATE_MAGIC: u32 = 0x4d42_4e44;

    /// Request-owner struct for the `libmrpc_RequestEnd` test.
    pub(crate) const RPC_OWNER: u32 = DATA + 0x300;

    /// Freed packet for the `libmrpc_RequestEnd` tail.
    pub(crate) const RPC_PACKET: u32 = DATA + 0x500;

    /// Request struct for the `libmrpc_RequestEnd` test.
    pub(crate) const RPC_REQUEST: u32 = DATA + 0x200;

    /// Scratch packet used to back crafted `libmrpc_GetPacket` pools.
    pub(crate) const SIF_PACKET: u32 = DATA + 0x400;

    /// Write `len` bytes of packet slots at `base` (stride 0x40), with
    /// the used/free flag of slot `i` from `used(i)`.
    pub(crate) fn packet_slots(c: &mut Cpu, base: u32, len: u32, used: &dyn Fn(u32) -> bool) {
        for i in 0..len {
            for w in 0..16 {
                c.bus.write32(base + i * 0x40 + w * 4, 0);
            }
            if used(i) {
                c.bus.write32(base + i * 0x40 + 0x10, 1);
            }
            c.bus.write32(base + i * 0x40 + 0x18, 0x1000 + i);
        }
    }

    /// Common fixture: ELF image (format strings, tables), scrambled
    /// registers, game-like gp, the SIF RPC pool drained (the real
    /// `sceSifCallRpc` fails fast with -1), the MC client down, and the
    /// SIF packet pool zeroed. Each test raises what its seeds need.
    pub(crate) fn mrpc_setup(c: &mut Cpu, seed: u32, salt: u64) -> Rng {
        let mut r = Rng(0x0040_b6d0 ^ (seed as u64) << 12 ^ salt);
        elf_image(c);
        scramble(c, &mut r);
        c.g[GP][0] = GAME_GP as u64;
        c.bus.write32(SIF_RPC_POOL_COUNT, 0);
        c.bus.write32(crate::game::lib::mc::LIBMC_CLIENT + 0x24, 0);
        c.bus.write32(MRPC_POOL, 0);
        c.bus.write32(MRPC_POOL + 4, 0);
        c.bus.write32(MRPC_POOL + 8, 0);
        r
    }

    // sceSifMInitRpc (0x40b130): no events test; the SREG 1 wait at
    // 0x40b1d0 cannot loop and still end in the harness (see the table).
    use super::sif_cmd_table::SYS_TABLE;
    use super::sif_cmd_table::USER_TABLE;
    use crate::difftest::check_lohi;
    use crate::difftest::check_paths;

    /// Client word (`0x0045_5180`, RAM: the early exit is testable) and the
    /// SREG polled words (`0x0052_be00`, RAM but zeroed by `sceSifInitCmd`
    /// during bring-up, so the poll loop always spins in-harness).
    pub(crate) const SIF_CLIENT_WORD: u32 = 0x0045_5180;

    /// Common bring-up fixture: game-like machine, client word steered by
    /// `seed % 2` (nonzero: the early exit; zero: the full bring-up, which
    /// leaves with the peer live since the register read comes back
    /// nonzero). The send path needs the register fake (see
    /// `init_rpc_send_setup`).
    pub(crate) fn init_rpc_setup(c: &mut Cpu, seed: u32) -> Rng {
        let r = machine(c, seed, 0x0042_6408, 4);
        c.pc = 0x0042_6408;
        c.bus
            .write32(SIF_CLIENT_WORD, if seed % 2 == 0 { 0x77 } else { 0 });
        r
    }

    /// `sceSifInitRpc`: the early exit and the live-peer bring-up.
    #[test]
    fn sce_sif_init_rpc_matches() {
        covered(
            ee::s15::f_00426408__generated,
            sce_sif_init_rpc,
            SEEDS,
            &|c, seed| {
                init_rpc_setup(c, seed);
            },
        );
    }

    driven!(sce_sif_init_rpc_send_driven, sce_sif_init_rpc);
    driven!(
        sce_sif_init_rpc_send_generated_driven,
        ee::s15::f_00426408__generated
    );

    /// `sceSifInitRpc` send path with events due: deliveries in the
    /// bring-up and the SREG poll unwind and re-enter identically on both
    /// sides, and the loop still exits when the peer answers.
    #[test]
    fn sce_sif_init_rpc_send_events() {
        check_events(
            sce_sif_init_rpc_send_generated_driven,
            sce_sif_init_rpc_send_driven,
            SEEDS,
            &|c, seed| {
                let mut r = init_rpc_send_setup(c, seed);
                c.bus
                    .write32(crate::difftest::fakes::LOG_UNWIND_AT, u32::MAX);
                schedule(c, &mut r, seed, 0x0042_6408)
            },
        );
    }

    /// Gate + countdown for the send-path fakes (per-machine words; other
    /// tests' machines read 0 here, so their runs fall back to the slot body).
    pub(crate) const SEND_GATE: u32 = DATA + 0x6230;
    pub(crate) const SEND_SREG_N: u32 = DATA + 0x6234;

    /// `sceSifGetReg` with the gate set and `ra` at the bring-up read
    /// (`0x0042_6530`): the peer has not answered yet, so the init packet
    /// is sent. Anywhere else (or with the gate clear): the slot body.
    fn fake_get_reg_send(c: &mut Cpu) {
        if c.bus.read32(SEND_GATE) != GATE_MAGIC || c.g[RA][0] as u32 != 0x0042_6530 {
            return crate::difftest::fakes::fall_back(
                c,
                crate::difftest::fakes::prev_cell(fake_get_reg_send),
                ee::s15::f_004241b0__generated,
            );
        }
        c.g[V0][0] = 0;
        c.cycles += 4;
        crate::abi::ret(c);
    }

    /// `sceSifGetSreg` with the gate set: 0 while polls remain, then
    /// nonzero (the peer answers). The count lives in the machine's RAM,
    /// so both sides poll the same number of times.
    fn fake_get_sreg_answer(c: &mut Cpu) {
        if c.bus.read32(SEND_GATE) != GATE_MAGIC {
            return crate::difftest::fakes::fall_back(
                c,
                crate::difftest::fakes::prev_cell(fake_get_sreg_answer),
                ee::s15::f_00425cf0__generated,
            );
        }
        let n = c.bus.read32(SEND_SREG_N);
        if n > 0 {
            c.bus.write32(SEND_SREG_N, n - 1);
            c.g[V0][0] = 0;
        } else {
            c.g[V0][0] = 1;
        }
        c.cycles += 6;
        crate::abi::ret(c);
    }

    /// Send-path bring-up: like [`init_rpc_setup`] but the client word is
    /// always clear and the register/sreg fakes steer into the send, poll
    /// the SREG loop `1 + seed % 3` times, then let the peer answer.
    pub(crate) fn init_rpc_send_setup(c: &mut Cpu, seed: u32) -> Rng {
        let r = init_rpc_setup(c, seed);
        c.bus.write32(SIF_CLIENT_WORD, 0);
        crate::difftest::fakes::hook(
            std::ptr::addr_of_mut!(ee::s15::OVERRIDE_004241B0),
            fake_get_reg_send,
            crate::difftest::fakes::prev_cell(fake_get_reg_send),
        );
        crate::difftest::fakes::hook(
            std::ptr::addr_of_mut!(ee::s15::OVERRIDE_00425CF0),
            fake_get_sreg_answer,
            crate::difftest::fakes::prev_cell(fake_get_sreg_answer),
        );
        c.bus.write32(SEND_GATE, GATE_MAGIC);
        c.bus.write32(SEND_SREG_N, 1 + seed % 3);
        r
    }

    /// `sceSifInitRpc` through the send path: the init packet goes out,
    /// the SREG loop spins until the peer answers, and the `SetReg` tail
    /// call returns to the caller.
    #[test]
    fn sce_sif_init_rpc_send_matches() {
        check(
            ee::s15::f_00426408__generated,
            sce_sif_init_rpc,
            SEEDS,
            &|c, seed| {
                init_rpc_send_setup(c, seed);
            },
        );
        require_paths(
            ee::s15::f_00426408__generated,
            SEEDS,
            // Three SREG poll counts (1-3 zero polls) crossed with the
            // syscall fake's per-seed charge in the real bring-up callees.
            &[624, 642, 665, 706, 1063, 1074, 1090],
            &|c, seed| {
                init_rpc_send_setup(c, seed);
            },
        );
    }

    #[test]
    fn isce_sif_dma_stat_matches() {
        syscall_test(ee::s15::f_00424150__generated, isce_sif_dma_stat, 1_321_002);
    }

    #[test]
    fn isce_sif_set_dma_matches() {
        syscall_test(ee::s15::f_00424170__generated, isce_sif_set_dma, 1_321_003);
    }

    #[test]
    fn sce_sif_set_dchain_matches() {
        syscall_test(
            ee::s15::f_00424180__generated,
            sce_sif_set_dchain,
            1_321_004,
        );
    }

    #[test]
    fn sce_sif_set_reg_matches() {
        syscall_test(ee::s15::f_004241a0__generated, sce_sif_set_reg, 1_321_005);
    }

    #[test]
    fn sce_sif_get_reg_matches() {
        syscall_test(ee::s15::f_004241b0__generated, sce_sif_get_reg, 1_321_006);
    }

    #[test]
    fn deci2_call_matches() {
        syscall_test(ee::s15::f_004241d0__generated, deci2_call, 1_321_007);
    }

    /// `isceSifSendCmd`: repack the registers, run `_sceSifSendCmd`, restore.
    /// The wrapper moves `a1` into the command slot and `a2`/`a3` down one,
    /// and copies `t1` into the length slot (`t2`); the callee's length is
    /// the steered `t1`, while `t2` is scratch overwritten before the call.
    /// `A0` and `A3` name different buffers (nonzero low bytes), so an
    /// `A0`/`A3` mix-up in the repack shows. Arms: size below/equal/above
    /// the 0x71 limit; length positive, zero (empty arm) and a huge length
    /// (packet arm). The wrapper forces `a1 = 1`, so the write-back arm
    /// stays unreachable here (covered by the direct test).
    #[test]
    fn isce_sif_send_cmd_matches() {
        covered(
            ee::s15::f_004261f0__generated,
            isce_sif_send_cmd,
            SEEDS,
            &|c, seed| {
                machine(c, seed, 1_321_009, 2);
                c.pc = 0x0042_61f0;
                c.g[A0][0] = (DATA + 0x310) as u64;
                c.g[A1][0] = (DATA + 0x100) as u64;
                // Size digit: 0x10 and 0x70 take the packet body, 0x71 and
                // 0x1000 take the early exit.
                c.g[A2][0] = [0x10, 0x70, 0x71, 0x1000][seed as usize % 4] as u64;
                c.g[A3][0] = (DATA + 0x320) as u64;
                c.g[T0][0] = (seed.wrapping_mul(0x9e37_79b9) | 0x0101_0100) as u64;
                // Length digit (what the callee sees): 12 and 8 build a
                // packet, 0 takes the empty arm, 0x00000000fffffffc is a
                // huge positive length (packet arm, not -1: only a properly
                // sign-extended -1 would be negative).
                c.g[T1][0] = [12, 8, 0, 0xffff_fffcu64][seed as usize / 4 % 4];
                // Scratch length slot: overwritten before the call, so a
                // missed copy would show as a different length.
                c.g[T2][0] = (seed.wrapping_mul(0x5bd1_e995) | 0x0202_0200) as u64;
                for i in 0..32 {
                    c.bus.write32(DATA + 0x100 + 4 * i, 0x0101_0100 + seed);
                }
            },
        );
    }

    /// `_sceSifSendCmd`: size classes around the 0x71 inline limit; length
    /// classes (empty via 0 and a sign-extended -4, plain, write-back
    /// length); the
    /// `S3` flag (argument `a1`) bit 0 picks the DMA start, bit 2 the
    /// write-back. Every steering value from an independent digit: `A0`
    /// and `T0` name different buffers, and the flag (`A1`) can equal the
    /// length (`T2`) (both may be zero). (A zero-extended
    /// `0x00000000fffffffc` would be a huge positive length and explode
    /// the write-back range; only a properly sign-extended -4 takes the
    /// empty arm.)
    #[test]
    fn _sce_sif_send_cmd_matches() {
        let setup = |c: &mut Cpu, seed: u32| {
            machine(c, seed, 1_320_001, 4);
            c.pc = 0x0042_6078;
            // Size digit: packet body (0x10, 0x70), early exit (0x71,
            // 0x1000). Length digit on `T2`: empty (0 and sign-extended
            // -1), plain (8), write-back length (12). Flag digit on `A1`:
            // bit 0 (DMA start) crossed with bit 2 (write-back).
            c.g[A3][0] = [0x10, 0x70, 0x71, 0x1000][seed as usize % 4] as u64;
            c.g[T2][0] = [0, 0xffff_ffff_fffffffcu64, 8, 12][seed as usize / 4 % 4];
            c.g[A1][0] = [0, 1, 4, 5][seed as usize / 16 % 4] as u64;
            // Packet pointer and data: real buffers, nonzero fill.
            c.g[A2][0] = (DATA + 0x100) as u64;
            c.g[A0][0] = (DATA + 0x300) as u64;
            c.g[T0][0] = (DATA + 0x340) as u64;
            c.g[T1][0] = (seed.wrapping_mul(0x9e37_79b9) | 0x0101_0100) as u64;
            for i in 0..64 {
                c.bus.write32(DATA + 0x100 + 4 * i, 0x0101_0100 + seed);
            }
        };
        covered(
            ee::s15::f_00426078__generated,
            _sce_sif_send_cmd,
            SEEDS,
            &setup,
        );
        // Path totals (generated cycles): 26 early exit; 85 empty via the
        // sign-extended -4; 88/93 empty with/without the DMA-start flag;
        // 96/97 packet with/without it; 89 write-back length; 124/127 the
        // write-back flag without/with DMA start; 99/106/107 the 0x70 size
        // class (empty, DMA start, plain).
        require_paths(
            ee::s15::f_00426078__generated,
            SEEDS,
            &[26, 85, 88, 89, 93, 96, 97, 99, 106, 107, 124, 127],
            &setup,
        );
    }

    /// `_sceSifSendCmd`: the `S3` flag (argument `a1`) bit 0 picks the DMA
    /// start and bit 2 the write-back, on seeds where the packet path runs.
    #[test]
    fn _sce_sif_send_cmd_s1_flag_matches() {
        let setup = |c: &mut Cpu, seed: u32| {
            machine(c, seed, 1_320_002, 4);
            c.pc = 0x0042_6078;
            c.g[A3][0] = 0x20;
            // Flag digit: bit 0 (syscall vs inline DMA start) crossed with
            // bit 2 (write-back off vs on); the length stays a plain 8.
            c.g[A1][0] = [0, 1, 4, 5][seed as usize % 4] as u64;
            c.g[T2][0] = 8;
            c.g[A2][0] = (DATA + 0x100) as u64;
            c.g[A0][0] = (DATA + 0x300) as u64;
            c.g[T0][0] = (DATA + 0x340) as u64;
            c.g[T1][0] = (seed.wrapping_mul(0x9e37_79b9) | 0x0101_0100) as u64;
            for i in 0..64 {
                c.bus.write32(DATA + 0x100 + 4 * i, 0x0101_0100 + seed);
            }
        };
        covered(
            ee::s15::f_00426078__generated,
            _sce_sif_send_cmd,
            SEEDS,
            &setup,
        );
        // Path totals (generated cycles), one per flag setting on the
        // packet path: 97/96 bit 0 (DMA start) off/on, 124/127 bit 2
        // (write-back) on with bit 0 off/on.
        require_paths(
            ee::s15::f_00426078__generated,
            SEEDS,
            &[96, 97, 124, 127],
            &setup,
        );
    }

    /// `sceSifExitRpc`: run `sceSifExitCmd`, clear the RPC client word.
    #[test]
    fn sce_sif_exit_rpc_matches() {
        covered(
            ee::s15::f_004265a8__generated,
            sce_sif_exit_rpc,
            SEEDS,
            &|c, seed| {
                machine(c, seed, 1_321_010, 2);
                c.pc = 0x0042_65a8;
                c.bus
                    .write32(SIF_CLIENT_WORD, seed.wrapping_mul(0x9e37_79b9) | 1);
            },
        );
    }

    /// `sceSifRemoveCmdHandler`: negative (system table) and non-negative
    /// (user table) cids, crossing the table words.
    #[test]
    fn sce_sif_remove_cmd_handler_matches() {
        let setup = |c: &mut Cpu, seed: u32| {
            machine(c, seed, 1_322_001, 0);
            c.pc = 0x0042_6050;
            // cid digit: negative, zero, small, large (index words differ).
            c.g[A0][0] = [-4, 0, 3, 0x1_0000i64][seed as usize % 4] as u64;
            c.bus.write32(SYS_TABLE, 0x0101_0100 + seed);
            c.bus.write32(USER_TABLE, 0x0202_0200 + seed);
            c.bus.write32(SYS_TABLE + 0x18, 0x0303_0300 + seed);
            c.bus.write32(USER_TABLE + 0x18, 0x0404_0400 + seed);
        };
        check_paths(
            ee::s15::f_00426050__generated,
            sce_sif_remove_cmd_handler,
            SEEDS,
            &[7, 8],
            &setup,
        );
    }

    /// `sceSifCmd_ChangeAddrHandler`: copy `a0 + 0x10` to `a1 + 8`.
    #[test]
    fn sce_sif_cmd_change_addr_handler_matches() {
        let setup = |c: &mut Cpu, seed: u32| {
            machine(c, seed, 1_322_002, 0);
            c.pc = 0x0042_5ce0;
            c.g[A0][0] = (DATA + 0x100) as u64;
            c.g[A1][0] = (DATA + 0x200) as u64;
            c.bus
                .write32(DATA + 0x110, seed.wrapping_mul(0x9e37_79b9) | 1);
            c.bus
                .write32(DATA + 0x208, seed.wrapping_mul(0x5bd1_e995) | 1);
        };
        check_paths(
            ee::s15::f_00425ce0__generated,
            sce_sif_cmd_change_addr_handler,
            SEEDS,
            &[3],
            &setup,
        );
    }

    /// `sceSifRpc_GetFPacket`: divisor/dividend classes, including 0, with
    /// LO/HI compared (the `div` writes both).
    #[test]
    fn sce_sif_rpc_get_fpacket_matches() {
        let setup = |c: &mut Cpu, seed: u32| {
            machine(c, seed, 1_322_004, 0);
            c.pc = 0x0042_6698;
            c.g[A0][0] = (DATA + 0x100) as u64;
            // Divisor digit: 0, 1, 7. Dividend digit: 0, 0x40, -5.
            c.bus.write32(DATA + 0x118, [0, 1, 7][seed as usize % 3]);
            c.bus
                .write32(DATA + 0x124, [0, 0x40, 0xffff_fffb][seed as usize / 3 % 3]);
            c.bus
                .write32(DATA + 0x114, seed.wrapping_mul(0x9e37_79b9) | 1);
        };
        check_lohi(
            ee::s15::f_00426698__generated,
            sce_sif_rpc_get_fpacket,
            SEEDS,
            &setup,
        );
        require_paths(ee::s15::f_00426698__generated, SEEDS, &[12], &setup);
    }

    /// `sceSifRpc_GetFPacket2`: negative, in-range, and at/past-the-count
    /// indexes (index == count takes the free-packet arm); the struct
    /// words vary independently.
    #[test]
    fn sce_sif_rpc_get_fpacket2_matches() {
        let setup = |c: &mut Cpu, seed: u32| {
            machine(c, seed, 1_322_005, 0);
            c.pc = 0x0042_66c8;
            c.g[A0][0] = (DATA + 0x100) as u64;
            // Index digit: negative (direct), 0 and 2 in range of the
            // count word, 3 equal to it (direct), 9 past it (direct).
            c.g[A1][0] = [-1, 0, 2, 3, 9i64][seed as usize % 5] as u64;
            c.bus.write32(DATA + 0x120, 3);
            c.bus
                .write32(DATA + 0x11c, seed.wrapping_mul(0x9e37_79b9) | 1);
            c.bus
                .write32(DATA + 0x114, seed.wrapping_mul(0x5bd1_e995) | 1);
            c.bus.write32(DATA + 0x118, (seed & 0x7f) + 1);
            c.bus.write32(DATA + 0x124, seed | 1);
        };
        check_paths(
            ee::s15::f_004266c8__generated,
            sce_sif_rpc_get_fpacket2,
            SEEDS,
            &[12, 21, 25],
            &setup,
        );
    }

    use crate::difftest::fakes;
    use crate::difftest::fresh;
    use crate::difftest::run_generated;

    /// Gate + forced result for the send-command fakes below (per-machine
    /// words; other tests' machines read 0 here, so their runs fall back
    /// to the slot bodies).
    pub(crate) const SEND_CMD_GATE: u32 = DATA + 0x6400;

    pub(crate) const SEND_RESULT: u32 = DATA + 0x6404;

    /// `isceSifSendCmd`/`sceSifSendCmd` with the gate set: report the
    /// forced result without sending. Anywhere else (or with the gate
    /// clear): the slot body.
    pub(crate) fn fake_send_zero(c: &mut Cpu) {
        if c.bus.read32(SEND_CMD_GATE) != GATE_MAGIC {
            return fakes::fall_back(
                c,
                fakes::prev_cell(fake_send_zero),
                ee::s15::f_004261f0__generated,
            );
        }
        c.g[V0][0] = c.bus.read32(SEND_RESULT) as u64;
        c.cycles += 4;
        crate::abi::ret(c);
    }

    /// `sceSifSendCmd` with the gate set: fail the next `SEND_N` sends
    /// (`u32::MAX` fails them all), then the slot body. Anywhere else
    /// (or with the gate clear): the slot body.
    pub(crate) const SEND_N: u32 = DATA + 0x641c;

    pub(crate) fn fake_send_cmd_zero(c: &mut Cpu) {
        if c.bus.read32(SEND_CMD_GATE) != GATE_MAGIC {
            return fakes::fall_back(
                c,
                fakes::prev_cell(fake_send_cmd_zero),
                ee::s15::f_004261b0__generated,
            );
        }
        let n = c.bus.read32(SEND_N);
        if n == 0 {
            return fakes::fall_back(
                c,
                fakes::prev_cell(fake_send_cmd_zero),
                ee::s15::f_004261b0__generated,
            );
        }
        if n != u32::MAX {
            c.bus.write32(SEND_N, n - 1);
        }
        c.g[V0][0] = 0;
        c.cycles += 4;
        crate::abi::ret(c);
    }

    pub(crate) fn hook_send_fakes() {
        fakes::hook(
            std::ptr::addr_of_mut!(ee::s15::OVERRIDE_004261F0),
            fake_send_zero,
            fakes::prev_cell(fake_send_zero),
        );
        fakes::hook(
            std::ptr::addr_of_mut!(ee::s15::OVERRIDE_004261B0),
            fake_send_cmd_zero,
            fakes::prev_cell(fake_send_cmd_zero),
        );
    }

    /// Real packets for the packet pool at `pool`: free packets at `DATA +
    /// 0x1000` (four of 0x40 bytes; the next one from `seed`), fixed
    /// packets at `DATA + 0x2000` (three), every packet word nonzero so the
    /// stores into them show.
    pub(crate) fn real_pool(c: &mut Cpu, pool: u32, seed: u32) {
        c.bus.write32(pool + 0x14, DATA + 0x1000);
        c.bus.write32(pool + 0x18, 4);
        c.bus.write32(pool + 0x1c, DATA + 0x2000);
        c.bus.write32(pool + 0x20, 3);
        c.bus.write32(pool + 0x24, seed % 7);
        for i in 0..0x40u32 {
            c.bus.write32(DATA + 0x1000 + 4 * i, 0x5a5a_0000 + 4 * i);
        }
        for i in 0..0x30u32 {
            c.bus.write32(DATA + 0x2000 + 4 * i, 0x6b6b_0000 + 4 * i);
        }
    }

    /// Bucket list for `SearchSvdata`: two buckets, three entries then
    /// two; every id word nonzero with a nonzero low byte.
    pub(crate) fn search_buckets(
        c: &mut Cpu,
        seed: u32,
        null_list: bool,
        absent: bool,
        target_slot: u32,
    ) -> u32 {
        let ids = [
            0x0b0b_0b01 + seed,
            0x0b0b_0b02 + seed,
            0x0b0b_0b03 + seed,
            0x0c0c_0c01 + seed,
            0x0c0c_0c02 + seed,
        ];
        if null_list {
            c.bus.write32(DATA + 0x328, 0);
            return 0x0d0d_0d00 + seed;
        }
        c.bus.write32(DATA + 0x328, DATA + 0x400);
        // Bucket 0 (entries 0-2) -> bucket 1 (entries 3-4) -> null.
        c.bus.write32(DATA + 0x400, 0);
        c.bus.write32(DATA + 0x408, DATA + 0x500);
        c.bus.write32(DATA + 0x414, DATA + 0x480);
        c.bus.write32(DATA + 0x480, 0);
        c.bus.write32(DATA + 0x488, DATA + 0x5c0);
        c.bus.write32(DATA + 0x494, 0);
        // Entries: ids then null-terminated chains.
        for (i, base) in [0x500u32, 0x540, 0x580, 0x5c0, 0x600].iter().enumerate() {
            c.bus.write32(DATA + *base, ids[i]);
            c.bus.write32(
                DATA + *base + 0x38,
                if i == 2 || i == 4 {
                    0
                } else {
                    DATA + base + 0x40
                },
            );
        }
        if absent {
            0x0e0e_0e00 + seed
        } else {
            ids[target_slot as usize % ids.len()]
        }
    }

    /// `sceSifRpc_SearchSvdata`: empty list, id found in the first entry,
    /// id found in the last entry, id absent. No calls on any path, so
    /// the four totals pin every arm.
    #[test]
    fn search_svdata_matches() {
        let setup = &|c: &mut Cpu, seed: u32| {
            machine(c, seed, 1_361_007, 0);
            c.pc = 0x0042_6a48;
            // Mode digit: null list / found first / found last / absent.
            let mode = seed % 4;
            let target = search_buckets(c, seed, mode == 0, mode == 3, 4);
            c.g[A0][0] = (if mode == 1 {
                0x0b0b_0b01 + seed
            } else {
                target
            }) as u64;
            c.g[A1][0] = (DATA + 0x300) as u64;
        };
        check(
            ee::s15::f_00426a48__generated,
            sce_sif_rpc_search_svdata,
            SEEDS,
            setup,
        );
        let mut seen = std::collections::BTreeSet::new();
        for seed in 0..SEEDS {
            let mut c = fresh();
            setup(&mut c, seed);
            let before = c.cycles;
            run_generated(&mut c, ee::s15::f_00426a48__generated);
            seen.insert(c.cycles - before);
        }
        // Four modes, four totals: one arm per total.
        assert_eq!(seen.len(), 4, "paths seen: {seen:?}");
    }

    driven!(search_svdata_driven, sce_sif_rpc_search_svdata);

    driven!(
        search_svdata_generated_driven,
        ee::s15::f_00426a48__generated
    );

    /// `sceSifRpc_SearchSvdata` with events due: deliveries on both list
    /// walks deliver inline on both sides; the loop still finds the id.
    /// Two buckets: the first one's six misses run the inner head
    /// (0x426a68), the hop to the second (entries at `DATA + 0x700`, apart
    /// from the first's) the outer head (0x426a58).
    #[test]
    fn search_svdata_events() {
        check_events(
            search_svdata_generated_driven,
            search_svdata_driven,
            SEEDS,
            &|c, seed| {
                let mut r = machine(c, seed, 1_361_008, 0);
                c.bus.write32(DATA + 0x328, DATA + 0x400);
                c.bus.write32(DATA + 0x408, DATA + 0x500);
                c.bus.write32(DATA + 0x414, DATA + 0x480);
                c.bus.write32(DATA + 0x488, DATA + 0x700);
                c.bus.write32(DATA + 0x494, 0);
                // Bucket 1: six misses; bucket 2: miss then the target.
                for i in 0..6u32 {
                    c.bus
                        .write32(DATA + 0x500 + 0x40 * i, 0x0b0b_0c00 + seed + i);
                    c.bus.write32(
                        DATA + 0x500 + 0x40 * i + 0x38,
                        if i == 5 {
                            0
                        } else {
                            DATA + 0x500 + 0x40 * (i + 1)
                        },
                    );
                }
                c.bus.write32(DATA + 0x700, 0x0b0b_0d00 + seed);
                c.bus.write32(DATA + 0x738, DATA + 0x740);
                c.bus.write32(DATA + 0x740, 0x0b0b_0b00 + seed);
                c.bus.write32(DATA + 0x778, 0);
                c.g[A0][0] = (0x0b0b_0b00 + seed) as u64;
                c.g[A1][0] = (DATA + 0x300) as u64;
                schedule(c, &mut r, seed, 0x0042_6a48)
            },
        );
    }

    /// Bucket list like [`search_buckets`] but rooted at `holder` with
    /// buckets/entries at `base`: for callees whose holder is not the
    /// DATA+0x300 request struct.
    pub(crate) fn search_buckets_at(
        c: &mut Cpu,
        seed: u32,
        holder: u32,
        base: u32,
        absent: bool,
    ) -> u32 {
        let ids = [
            0x0b0b_0b01 + seed,
            0x0b0b_0b02 + seed,
            0x0b0b_0b03 + seed,
            0x0c0c_0c01 + seed,
            0x0c0c_0c02 + seed,
        ];
        c.bus.write32(holder + 0x28, base);
        c.bus.write32(base, 0);
        c.bus.write32(base + 0x8, base + 0x100);
        c.bus.write32(base + 0x14, base + 0x80);
        c.bus.write32(base + 0x80, 0);
        c.bus.write32(base + 0x88, base + 0x1c0);
        c.bus.write32(base + 0x94, 0);
        for (i, off) in [0x100u32, 0x140, 0x180, 0x1c0, 0x200].iter().enumerate() {
            c.bus.write32(base + off, ids[i]);
            c.bus.write32(
                base + off + 0x38,
                if i == 2 || i == 4 {
                    0
                } else {
                    base + off + 0x40
                },
            );
        }
        if absent {
            0x0e0e_0e00 + seed
        } else {
            ids[4]
        }
    }

    /// `sceSifRpc_RequestBind`: with the id present in the server data
    /// the packet takes the found words, otherwise zeros; either way it
    /// goes out through the real `isceSifSendCmd`.
    #[test]
    fn request_bind_matches() {
        check(
            ee::s15::f_00426a98__generated,
            sce_sif_rpc_request_bind,
            SEEDS,
            &|c, seed| {
                machine(c, seed, 1_361_009, 1);
                c.pc = 0x0042_6a98;
                c.g[A0][0] = (DATA + 0x300) as u64;
                c.g[A1][0] = (DATA + 0x400) as u64;
                // GetFPacket inputs: the packet at `DATA + 0x700` (index
                // 0 of the pool's free packets), its words nonzero.
                c.bus.write32(DATA + 0x400, 0x2323_2300 + seed);
                c.bus.write32(DATA + 0x414, DATA + 0x700);
                c.bus.write32(DATA + 0x418, 0x2424_2400 + seed);
                c.bus.write32(DATA + 0x424, 0);
                for i in 0..0x30u32 {
                    c.bus.write32(DATA + 0x700 + 4 * i, 0x7c7c_0000 + 4 * i);
                }
                // Found vs missing server entry; the found one (at `DATA +
                // 0x640`) has nonzero words for the packet (`+0x8`, `+0x14`).
                let absent = seed % 2 == 0;
                let target = search_buckets_at(c, seed, DATA + 0x400, DATA + 0x440, absent);
                c.bus.write32(DATA + 0x648, 0x2626_2600 + seed);
                c.bus.write32(DATA + 0x654, 0x2727_2700 + seed);
                c.bus.write32(DATA + 0x31c, target);
                c.bus.write32(DATA + 0x314, 0x2525_2500 + seed);
                c.bus.write32(DATA + 0x320, target);
            },
        );
    }

    /// `sceSifRpc_RequestCall`: the request packet starts the server
    /// entry's queue (empty) or is appended at its tail, the call words are
    /// copied into the entry, and the server thread is woken unless its id
    /// is negative or its wake word is already set (real `iWakeupThread`).
    /// The four totals without the wakeup (which makes syscalls) pin the
    /// empty/append and the two no-wake arms.
    #[test]
    fn request_call_matches() {
        let setup = &|c: &mut Cpu, seed: u32| {
            machine(c, seed, 1_361_010, 0);
            c.pc = 0x0042_6c88;
            c.g[A0][0] = (DATA + 0x300) as u64;
            c.bus.write32(DATA + 0x334, DATA + 0x400);
            c.bus.write32(DATA + 0x440, DATA + 0x500);
            for (i, off) in [0x14u32, 0x1c, 0x20, 0x24, 0x28, 0x2c, 0x30, 0x10]
                .iter()
                .enumerate()
            {
                c.bus.write32(
                    DATA + 0x300 + off,
                    0x3131_3100
                        + seed
                            .wrapping_mul(0xabcd_1234)
                            .wrapping_add(i as u32 * 0x101),
                );
            }
            // The entry words the copies overwrite start nonzero.
            for i in 0..12u32 {
                c.bus.write32(DATA + 0x40c + 4 * i, 0x3838_0000 + 4 * i);
            }
            // Queue digit: empty, or a queued packet whose tail (at `DATA
            // + 0x640`) takes the append.
            let queued = seed % 2 == 1;
            c.bus
                .write32(DATA + 0x50c, if queued { DATA + 0x600 } else { 0 });
            c.bus.write32(
                DATA + 0x510,
                if queued {
                    DATA + 0x640
                } else {
                    0x4343_4300 + seed
                },
            );
            c.bus.write32(DATA + 0x67c, 0x4444_4400 + seed);
            // Thread digit: id negative, wake word set, a wakeup, or id
            // zero (the `< 0` mutant would skip the wake word check).
            let mode = seed / 2 % 4;
            c.bus.write32(
                DATA + 0x500,
                if mode == 0 {
                    0xffff_ffff
                } else if mode == 3 {
                    0
                } else {
                    0x4545_4500 + seed
                },
            );
            c.bus
                .write32(DATA + 0x504, if mode == 2 { 0 } else { 0x4646_4600 + seed });
        };
        check_paths(
            ee::s15::f_00426c88__generated,
            sce_sif_rpc_request_call,
            SEEDS,
            &[28, 29, 31, 32],
            setup,
        );
    }

    /// `sceSifGetNextRequest`: a queued request is taken off the server
    /// entry (marked taken), otherwise the entry is reported empty; the
    /// interrupt state is restored either way.
    #[test]
    fn get_next_request_matches() {
        let setup = &|c: &mut Cpu, seed: u32| {
            machine(c, seed, 1_361_011, 0);
            c.pc = 0x0042_71d8;
            c.g[A0][0] = (DATA + 0x300) as u64;
            // The taken word both arms store, nonzero before.
            c.bus.write32(DATA + 0x304, 0x5252_5200 + seed);
            // Queue digit: empty, a request with another behind it, the
            // last request.
            match seed % 3 {
                0 => c.bus.write32(DATA + 0x30c, 0),
                1 => {
                    c.bus.write32(DATA + 0x30c, DATA + 0x400);
                    c.bus.write32(DATA + 0x43c, 0x5151_5100 + seed);
                }
                _ => {
                    c.bus.write32(DATA + 0x30c, DATA + 0x400);
                    c.bus.write32(DATA + 0x43c, 0);
                }
            }
        };
        check(
            ee::s15::f_004271d8__generated,
            sce_sif_get_next_request,
            SEEDS,
            setup,
        );
        let mut seen = std::collections::BTreeSet::new();
        for seed in 0..SEEDS {
            let mut c = fresh();
            setup(&mut c, seed);
            let before = c.cycles;
            run_generated(&mut c, ee::s15::f_004271d8__generated);
            seen.insert(c.cycles - before);
        }
        assert_eq!(seen.len(), 2, "paths seen: {seen:?}");
    }

    /// Gate + countdown for the `SetDma` fake below.
    pub(crate) const SET_DMA_GATE: u32 = DATA + 0x6414;

    pub(crate) const DMA_FAIL_N: u32 = DATA + 0x6418;

    /// `sceSifSetDma` with the gate set: fail the next `DMA_FAIL_N` starts
    /// (the wait loop spins), then fall back to the slot body. Anywhere
    /// else (or with the gate clear): the slot body.
    pub(crate) fn fake_set_dma_zero(c: &mut Cpu) {
        if c.bus.read32(SET_DMA_GATE) != GATE_MAGIC {
            return fakes::fall_back(
                c,
                fakes::prev_cell(fake_set_dma_zero),
                ee::s15::f_00424160__generated,
            );
        }
        let n = c.bus.read32(DMA_FAIL_N);
        if n > 0 {
            c.bus.write32(DMA_FAIL_N, n - 1);
            c.g[V0][0] = 0;
            c.cycles += 4;
            crate::abi::ret(c);
            return;
        }
        fakes::fall_back(
            c,
            fakes::prev_cell(fake_set_dma_zero),
            ee::s15::f_00424160__generated,
        );
    }

    pub(crate) fn hook_dma_fakes() {
        fakes::hook(
            std::ptr::addr_of_mut!(ee::s15::OVERRIDE_00424160),
            fake_set_dma_zero,
            fakes::prev_cell(fake_set_dma_zero),
        );
    }

    /// Request struct for `ExecRequest`: every steering word from an
    /// independent digit (server address/kind, cache sizes, pool flag,
    /// reply count), and real packets in the SIF pool at `0x52d680`.
    pub(crate) fn exec_setup(c: &mut Cpu, seed: u32) {
        c.pc = 0x0042_7230;
        real_pool(c, 0x0052_d680, seed);
        c.g[A0][0] = (DATA + 0x300) as u64;
        // Server digit: the real zero leaf (no reply) vs an unmapped
        // address (the miss-hook fake answers nonzero).
        c.bus.write32(
            DATA + 0x304,
            if seed % 2 == 0 {
                0x0014_06c0
            } else {
                DATA + 0x700
            },
        );
        for (i, off) in [0x8u32, 0x24, 0x1c, 0x20, 0x28].iter().enumerate() {
            c.bus.write32(
                DATA + 0x300 + off,
                0x6161_6100
                    + seed
                        .wrapping_mul(0x789a_bcde)
                        .wrapping_add(i as u32 * 0x111),
            );
        }
        // Cache-size digits: writeback or skip, each.
        c.bus.write32(
            DATA + 0x30c,
            if seed / 2 % 2 == 0 { 0xffff_fff0 } else { 0x10 },
        );
        c.bus.write32(
            DATA + 0x32c,
            if seed / 4 % 2 == 0 { 0xffff_fff0 } else { 0x10 },
        );
        // Pool flag digit: plain packet vs free-pool packet; in-range index.
        c.bus.write32(
            DATA + 0x334,
            (((seed / 8 % 2) * 2) << 16) | ((seed / 8 % 2) * 4) | 0x0101,
        );
        // Reply-count digit: skip the send loop or run it once.
        c.bus
            .write32(DATA + 0x330, if seed / 16 % 2 == 0 { 0 } else { 5 });
    }

    /// `sceSifExecRequest`: the server answer picks the reply shape, the
    /// cache sizes pick the writebacks, the pool flag picks the packet
    /// and the reply count runs or skips the send loop; the real `SendCmd`
    /// succeeds first try.
    #[test]
    fn exec_request_matches() {
        covered(
            ee::s15::f_00427230__generated,
            sce_sif_exec_request,
            SEEDS,
            &|c, seed| {
                machine(c, seed, 1_361_012, 1);
                exec_setup(c, seed);
            },
        );
    }

    /// `sceSifExecRequest` on the DMA path (no reply count) with the first
    /// DMA start failing: the countdown (0x4273b0) and the retry
    /// (0x427398) run once, then the real start goes through. Few seeds:
    /// each run spins about 7.3 M cycles.
    #[test]
    fn exec_request_dma_wait_matches() {
        hook_dma_fakes();
        check_paths(
            ee::s15::f_00427230__generated,
            sce_sif_exec_request,
            8,
            &[7340220, 7340222, 7340227, 7340228, 7340230],
            &|c, seed| {
                machine(c, seed, 1_361_013, 0);
                exec_setup(c, seed * 16 + 15);
                // Nonsense server answer, no reply count (the DMA path).
                c.bus.write32(DATA + 0x304, DATA + 0x700);
                c.bus.write32(DATA + 0x330, 0);
                c.bus.write32(SET_DMA_GATE, GATE_MAGIC);
                c.bus.write32(DMA_FAIL_N, 1);
            },
        );
    }

    driven!(exec_request_driven, sce_sif_exec_request);

    driven!(
        exec_request_generated_driven,
        ee::s15::f_00427230__generated
    );

    /// `sceSifExecRequest` with events due and the first send failing
    /// once: the send loop delivers inline on both sides, then the
    /// real send breaks it out.
    #[test]
    fn exec_request_events() {
        hook_dma_fakes();
        hook_send_fakes();
        check_events(
            exec_request_generated_driven,
            exec_request_driven,
            24,
            &|c, seed| {
                let mut r = machine(c, seed, 1_361_014, 0);
                exec_setup(c, seed * 16 + 15);
                c.bus.write32(DATA + 0x304, DATA + 0x700);
                c.bus.write32(DATA + 0x330, 5);
                c.bus.write32(SEND_CMD_GATE, GATE_MAGIC);
                c.bus.write32(SEND_N, 1);
                schedule(c, &mut r, seed, 0x0042_7230)
            },
        );
    }

    /// Queue links in the fixed SIF pool head (`0x52d680 + 0x28`): a chain
    /// of `len` entries at `base`, linked through `+0x14`.
    pub(crate) fn pool_chain(c: &mut Cpu, len: u32, base: u32) {
        c.bus
            .write32(0x0052_d680 + 0x28, if len == 0 { 0 } else { base });
        for i in 0..len {
            c.bus.write32(
                base + 0x40 * i + 0x14,
                if i + 1 == len {
                    0
                } else {
                    base + 0x40 * (i + 1)
                },
            );
            c.bus.write32(base + 0x40 * i, 0x7171_7100 + i);
        }
    }

    /// `sceSifSetRpcQueue`: empty head, one queued entry, three queued
    /// entries. No traps on any path, so the totals pin every arm.
    #[test]
    fn set_rpc_queue_matches() {
        let setup = &|c: &mut Cpu, seed: u32| {
            machine(c, seed, 1_362_001, 0);
            c.pc = 0x0042_6f48;
            c.g[A0][0] = (DATA + 0x300) as u64;
            c.g[A1][0] = 0x7272_7200 + seed as u64;
            // The queue struct's words, which the setup zeroes, start
            // nonzero.
            for i in 0..7u32 {
                c.bus.write32(DATA + 0x300 + 4 * i, 0x7373_7300 + i);
            }
            pool_chain(c, [0, 1, 3][seed as usize % 3], 0x0052_d000);
        };
        check(
            ee::s15::f_00426f48__generated,
            sce_sif_set_rpc_queue,
            SEEDS,
            setup,
        );
        let mut seen = std::collections::BTreeSet::new();
        for seed in 0..SEEDS {
            let mut c = fresh();
            setup(&mut c, seed);
            let before = c.cycles;
            run_generated(&mut c, ee::s15::f_00426f48__generated);
            seen.insert(c.cycles - before);
        }
        assert_eq!(seen.len(), 3, "paths seen: {seen:?}");
    }

    driven!(set_rpc_queue_driven, sce_sif_set_rpc_queue);

    driven!(
        set_rpc_queue_generated_driven,
        ee::s15::f_00426f48__generated
    );

    /// `sceSifSetRpcQueue` with events due: the append walk unwinds and
    /// re-enters identically.
    #[test]
    fn set_rpc_queue_events() {
        check_events(
            set_rpc_queue_generated_driven,
            set_rpc_queue_driven,
            SEEDS,
            &|c, seed| {
                let mut r = machine(c, seed, 1_362_002, 0);
                c.pc = 0x0042_6f48;
                c.g[A0][0] = (DATA + 0x300) as u64;
                c.g[A1][0] = 0x7272_7200 + seed as u64;
                pool_chain(c, 8, 0x0052_d000);
                schedule(c, &mut r, seed, 0x0042_6f48)
            },
        );
    }

    /// Server entry (`+0x8` head) with a chain of `len` RPC entries at
    /// `base`, linked through `+0x38`; returns the entry addresses.
    pub(crate) fn rpc_chain(c: &mut Cpu, server: u32, base: u32, len: u32) -> Vec<u32> {
        c.bus.write32(server + 0x8, if len == 0 { 0 } else { base });
        let mut out = Vec::new();
        for i in 0..len {
            let e = base + 0x40 * i;
            out.push(e);
            c.bus.write32(e, 0x8181_8100 + i);
            c.bus.write32(
                e + 0x38,
                if i + 1 == len {
                    0
                } else {
                    base + 0x40 * (i + 1)
                },
            );
        }
        out
    }

    /// `sceSifRemoveRpc`: the head drops directly, the second entry and a
    /// later one unlink by skipping, an empty list and an absent entry
    /// report null. No traps on any path, so the five totals are the five
    /// exits.
    #[test]
    fn remove_rpc_matches() {
        let setup = &|c: &mut Cpu, seed: u32| {
            machine(c, seed, 1_362_003, 0);
            c.pc = 0x0042_70b0;
            // Mode digit: head match, empty list, second-entry match, walk
            // match, absent.
            let mode = seed % 5;
            let entries = rpc_chain(c, DATA + 0x400, DATA + 0x500, if mode == 1 { 0 } else { 4 });
            c.g[A0][0] = match mode {
                0 => entries[0],
                1 => DATA + 0x500,
                2 => entries[1],
                3 => entries[2],
                _ => DATA + 0x700,
            } as u64;
            c.g[A1][0] = (DATA + 0x400) as u64;
        };
        check(
            ee::s15::f_004270b0__generated,
            sce_sif_remove_rpc,
            SEEDS,
            setup,
        );
        let mut seen = std::collections::BTreeSet::new();
        for seed in 0..SEEDS {
            let mut c = fresh();
            setup(&mut c, seed);
            let before = c.cycles;
            run_generated(&mut c, ee::s15::f_004270b0__generated);
            seen.insert(c.cycles - before);
        }
        assert_eq!(seen.len(), 5, "paths seen: {seen:?}");
    }

    driven!(remove_rpc_driven, sce_sif_remove_rpc);

    driven!(remove_rpc_generated_driven, ee::s15::f_004270b0__generated);

    /// `sceSifRemoveRpc` with events due: the unlink walk unwinds and
    /// re-enters identically.
    #[test]
    fn remove_rpc_events() {
        check_events(
            remove_rpc_generated_driven,
            remove_rpc_driven,
            SEEDS,
            &|c, seed| {
                let mut r = machine(c, seed, 1_362_004, 0);
                let entries = rpc_chain(c, DATA + 0x400, DATA + 0x500, 8);
                c.g[A0][0] = entries[7] as u64;
                c.g[A1][0] = (DATA + 0x400) as u64;
                schedule(c, &mut r, seed, 0x0042_70b0)
            },
        );
    }

    /// `sceSifRemoveRpcQueue`: the head drops directly, the second queue
    /// and a later one unlink by skipping, an empty list and an absent
    /// queue report null. No traps on any path, so the five totals are
    /// the five exits.
    #[test]
    fn remove_rpc_queue_matches() {
        let setup = &|c: &mut Cpu, seed: u32| {
            machine(c, seed, 1_362_005, 0);
            c.pc = 0x0042_7148;
            // Mode digit: head match, empty list, second-queue match, walk
            // match, absent.
            let mode = seed % 5;
            pool_chain(c, if mode == 1 { 0 } else { 4 }, DATA + 0x500);
            c.g[A0][0] = [
                DATA + 0x500,
                DATA + 0x500,
                DATA + 0x540,
                DATA + 0x580,
                DATA + 0x700,
            ][mode as usize] as u64;
        };
        check(
            ee::s15::f_00427148__generated,
            sce_sif_remove_rpc_queue,
            SEEDS,
            setup,
        );
        let mut seen = std::collections::BTreeSet::new();
        for seed in 0..SEEDS {
            let mut c = fresh();
            setup(&mut c, seed);
            let before = c.cycles;
            run_generated(&mut c, ee::s15::f_00427148__generated);
            seen.insert(c.cycles - before);
        }
        assert_eq!(seen.len(), 5, "paths seen: {seen:?}");
    }

    driven!(remove_rpc_queue_driven, sce_sif_remove_rpc_queue);

    driven!(
        remove_rpc_queue_generated_driven,
        ee::s15::f_00427148__generated
    );

    /// `sceSifRemoveRpcQueue` with events due: the unlink walk unwinds
    /// and re-enters identically.
    #[test]
    fn remove_rpc_queue_events() {
        check_events(
            remove_rpc_queue_generated_driven,
            remove_rpc_queue_driven,
            SEEDS,
            &|c, seed| {
                let mut r = machine(c, seed, 1_362_006, 0);
                pool_chain(c, 8, DATA + 0x500);
                c.g[A0][0] = (DATA + 0x500 + 0x40 * 7) as u64;
                schedule(c, &mut r, seed, 0x0042_7148)
            },
        );
    }
}
