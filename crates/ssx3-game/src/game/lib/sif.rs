//! `src/lib/sif.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::abi;
use crate::call::Callee;
use crate::events::deliver_event_here;
use crate::events::event_due;
use ssx3_ee as ee;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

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

pub(crate) mod sif_cmd_table {}

/// `int isceSifDmaStat(unsigned int id)` (0x424150): syscall -0x76 (0xffffff8a).
pub fn isce_sif_dma_stat(c: &mut Cpu) {
    syscall_wrapper(c, 0xffffff8a, 0x0042_4154, 0x0042_4158);
}

/// `int isceSifSetDma(SifDmaTransfer* t, int len)` (0x424170): syscall -0x77 (0xffffff89).
pub fn isce_sif_set_dma(c: &mut Cpu) {
    syscall_wrapper(c, 0xffffff89, 0x0042_4174, 0x0042_4178);
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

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

    #[test]
    fn isce_sif_dma_stat_matches() {
        syscall_test(ee::s15::f_00424150__generated, isce_sif_dma_stat, 1_321_002);
    }

    #[test]
    fn isce_sif_set_dma_matches() {
        syscall_test(ee::s15::f_00424170__generated, isce_sif_set_dma, 1_321_003);
    }
}
