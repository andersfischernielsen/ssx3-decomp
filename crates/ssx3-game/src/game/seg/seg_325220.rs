//! `src/seg/seg_325220.cpp`: the RPC packet path of `sceSifBindRpc` (0x426b48) and
//! `sceSifCallRpc` (0x426d18), as typed Rust. The adapters (`game/lib/sifrpc.rs`) offer each
//! request to `Hooks::sif_rpc` first; only while the recompiled IOP serves RPCs (the hook
//! declines) the request goes out here, as a command packet through `sceSifSendCmd`.
//!
//! What the kernel services became: the reply semaphore the old bodies created, waited on and
//! deleted in synchronous mode (mode bit 0 clear) is gone (its ports halt: the kernel has no
//! semaphores). The client's semaphore word (`client + 8`) holds -1 in both modes, which the
//! reply handler `sceSifRpc_RequestEnd` reads as "no semaphore". "Wait for the reply" checks
//! that the reply handler has run (it clears the client's packet word, `client + 0`); a reply
//! that has not arrived halts with a message, since nothing can deliver it while this function
//! holds the machine. The old `CreateSema` failure (-3) no longer exists.
//!
//! Calls into code that is still register-level stay `gcall` calls by address (the boundary
//! tests' call logs match the old bodies'). Not reproduced on purpose: cycle charges, the guest
//! stack frames and saved registers, the semaphore parameter block on the stack.

use crate::call::{Unwound, gcall};
use crate::game::lib::sifrpc::{
    C_BUFF, C_COMMAND, C_END_FUNC, C_END_PARAM, C_PACKET, C_SEMA, C_SERIAL, C_SERVE, NO_SEMA,
};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::funcs::GuestFn;

type R<T> = Result<T, Unwound>;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[
    (
        0x0042_6b48,
        crate::game::lib::sifrpc::sce_sif_bind_rpc,
        "sceSifBindRpc",
    ),
    (
        0x0042_6d18,
        crate::game::lib::sifrpc::sce_sif_call_rpc,
        "sceSifCallRpc",
    ),
    (
        0x0042_6f08,
        crate::game::lib::sifrpc::sce_sif_check_stat_rpc,
        "sceSifCheckStatRpc",
    ),
];

// --- Guest functions still register-level (called through `gcall`). ---------------------------

/// `sceSifRpc_GetPacket(state)`: a free packet of the RPC state, or 0.
pub(crate) const RPC_GET_PACKET: u32 = 0x0042_65d0;
/// `sceSifRpc_FreePacket(packet)`.
pub(crate) const RPC_FREE_PACKET: u32 = 0x0042_6678;
/// `sceSifSendCmd(cid, packet, psize, src, dest, size)`: 0 when the send failed.
pub(crate) const SEND_CMD: u32 = 0x0042_61b0;
/// `sceSifWriteBackDCache(addr, size)`.
pub(crate) const WRITE_BACK_DCACHE: u32 = 0x0042_6358;

// --- Guest data and named offsets. -------------------------------------------------------------

/// The RPC state `sceSifRpc_GetPacket` takes its packets from.
const SIF_RPC_STATE: u32 = 0x0052_d680;

/// The bind and call request commands.
const CMD_BIND: u32 = 0x8000_0009;
const CMD_CALL: u32 = 0x8000_000a;
/// The size of a request packet.
const PACKET_SIZE: u32 = 0x40;

/// Mode bit 0: do not wait for the reply.
const MODE_NOWAIT: u32 = 0x1;
/// Mode bit 1: do not write the data cache back over the buffers.
const MODE_NOWBDC: u32 = 0x2;

// Request packet words (`SifRpcBindPkt_t` / `SifRpcCallPkt_t`).
/// `rec_id`: bit 0 set while the packet is in use.
pub(crate) const P_FLAGS: u32 = 0x10;
/// `pkt_addr`: the packet's own address.
const P_SELF: u32 = 0x14;
/// `rpc_id`: the packet's serial number.
pub(crate) const P_SERIAL: u32 = 0x18;
/// `client`.
pub(crate) const P_CLIENT: u32 = 0x1c;
/// `sid` of a bind, `rpc_number` of a call.
const P_RPC: u32 = 0x20;
/// `send_size`.
const P_SSIZE: u32 = 0x24;
/// `receive`.
const P_RECV: u32 = 0x28;
/// `rec_size`.
const P_RSIZE: u32 = 0x2c;
/// `rmode`: the reply handler runs (1) or the call is fire-and-forget (0).
const P_RMODE: u32 = 0x30;
/// `server`.
const P_SERVER: u32 = 0x34;

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.bus.read32(a)
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.bus.write32(a, v)
}

/// The wait for the reply, as far as it can be: the reply handler (`sceSifRpc_RequestEnd`)
/// clears the client's packet word when it has run. A reply that has not come cannot come
/// while this function holds the machine.
fn reply_arrived(c: &mut Cpu, client: u32, pc: u32, what: &str) {
    if rd32(c, client.wrapping_add(C_PACKET)) != 0 {
        (c.hooks.fatal)(c, pc, what);
    }
}

/// `int sceSifBindRpc(client *cd, int sid, int mode)` (0x426b48) when the machine does not
/// answer the bind: clears the client's command and server words, takes a packet from the RPC
/// state (-1 when none), fills it with the bind request (the server `sid`, the client) and
/// sends command 0x80000009 (-2 when the send fails: the packet is freed). Synchronous mode
/// (bit 0 clear) then expects the reply to have arrived. Returns 0.
pub fn bind_rpc_packets(c: &mut Cpu, client: u32, server: u32, mode: u32) -> R<i32> {
    wr32(c, client.wrapping_add(C_COMMAND), 0);
    wr32(c, client.wrapping_add(C_SERVE), 0);
    let pkt = gcall(c, RPC_GET_PACKET, [SIF_RPC_STATE])?;
    if pkt == 0 {
        return Ok(-1);
    }
    let serial = rd32(c, pkt.wrapping_add(P_SERIAL));
    wr32(c, client.wrapping_add(C_PACKET), pkt);
    wr32(c, client.wrapping_add(C_SERIAL), serial);
    wr32(c, pkt.wrapping_add(P_RPC), server);
    wr32(c, pkt.wrapping_add(P_SELF), pkt);
    wr32(c, pkt.wrapping_add(P_CLIENT), client);
    wr32(c, client.wrapping_add(C_SEMA), NO_SEMA);
    if gcall(c, SEND_CMD, [CMD_BIND, pkt, PACKET_SIZE, 0, 0, 0])? == 0 {
        gcall(c, RPC_FREE_PACKET, [pkt])?;
        return Ok(-2);
    }
    if mode & MODE_NOWAIT == 0 {
        reply_arrived(
            c,
            client,
            0x0042_6c18,
            "sceSifBindRpc: no reply to the bind packet (waited on a semaphore)",
        );
    }
    Ok(0)
}

/// `int sceSifCallRpc(client *cd, int fno, int mode, void *send, int ssize, void *recv,
/// int rsize, void (*end)(void *), void *end_param)` (0x426d18) when the machine does not run
/// the call: takes a packet from the RPC state (-1 when none), fills the client (end function
/// and parameter, the packet and its serial) and the packet (function, sizes, receive buffer,
/// client, server), writes the data cache back over the send and receive buffers unless mode
/// bit 1 is set (once, over the larger size, when they are the same buffer), and sends command
/// 0x8000000a with the send buffer for the server's buffer (-2 when the send fails: the packet
/// is freed). A fire-and-forget call (mode bit 0) without an end function asks for no reply;
/// synchronous mode then expects the reply to have arrived. Returns 0.
#[allow(clippy::too_many_arguments)]
pub fn call_rpc_packets(
    c: &mut Cpu,
    client: u32,
    fno: u32,
    mode: u32,
    send: u32,
    ssize: u32,
    recv: u32,
    rsize: u32,
    end_function: u32,
    end_param: u32,
) -> R<i32> {
    let pkt = gcall(c, RPC_GET_PACKET, [SIF_RPC_STATE])?;
    if pkt == 0 {
        return Ok(-1);
    }
    let serial = rd32(c, pkt.wrapping_add(P_SERIAL));
    wr32(c, client.wrapping_add(C_END_PARAM), end_param);
    wr32(c, client.wrapping_add(C_PACKET), pkt);
    wr32(c, client.wrapping_add(C_SERIAL), serial);
    wr32(c, client.wrapping_add(C_END_FUNC), end_function);
    wr32(c, pkt.wrapping_add(P_RPC), fno);
    wr32(c, pkt.wrapping_add(P_SSIZE), ssize);
    wr32(c, pkt.wrapping_add(P_RECV), recv);
    wr32(c, pkt.wrapping_add(P_RSIZE), rsize);
    wr32(c, pkt.wrapping_add(P_SELF), pkt);
    let server = rd32(c, client.wrapping_add(C_SERVE));
    wr32(c, pkt.wrapping_add(P_CLIENT), client);
    wr32(c, pkt.wrapping_add(P_SERVER), server);
    if mode & MODE_NOWBDC == 0 {
        if send == recv {
            let size = if (ssize as i32) < (rsize as i32) {
                rsize
            } else {
                ssize
            };
            gcall(c, WRITE_BACK_DCACHE, [send, size])?;
        } else {
            if ssize as i32 > 0 {
                gcall(c, WRITE_BACK_DCACHE, [send, ssize])?;
            }
            if rsize as i32 > 0 {
                gcall(c, WRITE_BACK_DCACHE, [recv, rsize])?;
            }
        }
    }
    let wait = mode & MODE_NOWAIT == 0;
    wr32(
        c,
        pkt.wrapping_add(P_RMODE),
        (wait || end_function != 0) as u32,
    );
    wr32(c, client.wrapping_add(C_SEMA), NO_SEMA);
    let dest = rd32(c, client.wrapping_add(C_BUFF));
    if gcall(c, SEND_CMD, [CMD_CALL, pkt, PACKET_SIZE, send, dest, ssize])? == 0 {
        gcall(c, RPC_FREE_PACKET, [pkt])?;
        return Ok(-2);
    }
    if wait {
        reply_arrived(
            c,
            client,
            0x0042_6ec0,
            "sceSifCallRpc: no reply to the call packet (waited on a semaphore)",
        );
    }
    Ok(0)
}

#[cfg(test)]
pub(crate) mod tests {
    use crate::difftest::events::driven;

    use crate::difftest::fakes::machine;

    use crate::difftest::DATA;

    use crate::difftest::put_words;

    use ssx3_ee as ee;
    use ssx3_ee_rt::Cpu;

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

    /// fs semaphore word (-1 until `sceFs_SemaInit` creates it).
    pub(crate) const FS_SEMA: u32 = 0x0045_5214;

    /// fd-table semaphore word (-1 until `sceFs_FdSemaInit` creates it).
    pub(crate) const FS_FD_SEMA: u32 = 0x0045_5218;

    /// Nonzero once `sceFsInit` ran.
    pub(crate) const FS_INITIALISED: u32 = 0x0045_520c;

    /// "SIF RPC library initialised" word of `sceSifInitRpc`.
    pub(crate) const SIF_RPC_INITIALISED: u32 = 0x0045_5180;

    /// The fd table: 32 entries of 16 bytes, in-use word at +4.
    pub(crate) const FS_FD_TABLE: u32 = 0x0052_ec00;

    /// The RPC stamp compared by `sceFs_NeedsRebind`, and the two known ones.
    pub(crate) const FS_STAMP: u32 = 0x0052_ee28;

    pub(crate) const FS_STAMP_A: u32 = 0x0045_5164;

    pub(crate) const FS_STAMP_B: u32 = 0x0045_5220;

    /// The fs RPC client (its server word is at +0x24).
    #[allow(dead_code)]
    pub(crate) const FS_CLIENT: u32 = 0x0052_ee00;

    /// Shared fs state for the open/init fixtures: which semaphores exist,
    /// whether the fs is initialised, stamps (a rebind needed on seed % 7 == 3),
    /// a full fd table (seed % 5 == 4) and SIF packets (seed % 9 == 8).
    pub(crate) fn fs_setup(c: &mut Cpu, seed: u32) {
        c.bus
            .write32(FS_SEMA, if seed % 2 == 0 { 7 } else { u32::MAX });
        c.bus
            .write32(FS_FD_SEMA, if seed / 2 % 2 == 0 { 9 } else { u32::MAX });
        c.bus
            .write32(FS_INITIALISED, if seed % 3 == 0 { 0 } else { 1 });
        c.bus.write32(SIF_RPC_INITIALISED, 1);
        if seed % 7 == 3 {
            put_words(c, FS_STAMP, &[0x0101_0101]);
            put_words(c, FS_STAMP_A, &[0x0202_0202]);
            put_words(c, DATA + 0x40, &[0x0303_0303]);
            put_words(c, FS_STAMP_B, &[DATA + 0x40]);
        }
        for i in 0..32 {
            c.bus
                .write32(FS_FD_TABLE + 16 * i + 4, (seed % 5 == 4) as u32);
        }
        sif_packet_setup(c, seed);
    }

    driven!(
        sce_sif_init_iop_heap_gen_driven,
        ee::s15::f_0042ab18__generated
    );

    /// `sceFsInit`: SIF init, handlers, bind spin, fd semaphore, init RPC.
    #[allow(dead_code)]
    pub(crate) fn fs_init_setup(c: &mut Cpu, seed: u32) {
        fs_setup(c, seed);
        // SIF RPC init already ran on most seeds; the others run it for real.
        c.bus.write32(SIF_RPC_INITIALISED, (seed % 5 != 0) as u32);
        c.bus
            .write32(FS_CLIENT + 0x24, if seed % 4 < 2 { 0 } else { 0x1_0000 });
    }

    use crate::difftest::fresh;
    use crate::difftest::run_generated;

    pub(crate) use crate::game::lib::eafile::tests::oc813_cd_init_setup;

    pub(crate) use crate::game::lib::eafile::tests::oc813_hook_all;

    pub(crate) use crate::game::lib::eafile::tests::OC813_BIND_LEFT;
    pub(crate) use crate::game::lib::eafile::tests::OC813_BIND_RES;
    pub(crate) use crate::game::lib::eafile::tests::OC813_CALL_RES;

    pub(crate) use crate::game::lib::eafile::tests::OC813_DINTR_VAL;

    pub(crate) use crate::game::lib::eafile::tests::OC813_GATE;

    pub(crate) use crate::game::lib::eafile::tests::OC813_MAGIC;

    pub(crate) use crate::game::lib::eafile::tests::OC813_SEEDS;

    /// The fixture reaches the early outs, the directory-list and root-scan
    /// branches and the full init: many distinct cycle totals.
    #[test]
    fn ea_file_cd_init_paths() {
        // It counts the old body's paths outside the harness: live only (a replay has none).
        if crate::difftest::vectors::replay() {
            return;
        }
        let mut seen = std::collections::BTreeSet::new();
        for seed in 0..OC813_SEEDS {
            let mut c = fresh();
            oc813_cd_init_setup(&mut c, seed);
            let before = c.cycles;
            run_generated(&mut c, ee::s14::f_003e4040__generated);
            seen.insert(c.cycles - before);
        }
        assert!(
            seen.len() >= 12,
            "only {} distinct paths: {seen:?}",
            seen.len()
        );
    }

    /// `sceFsInit`: brings up SIF RPC, binds the fs RPC server (retrying
    /// while the server word is 0), clears the fd table, creates the fd
    /// semaphore and asks the IOP for its version (`sceSifCallRpc`).
    pub(crate) fn oc813_fs_init_setup(c: &mut Cpu, seed: u32) {
        machine(c, seed, 813_002, 12);
        oc813_hook_all();
        c.bus.write32(OC813_GATE, OC813_MAGIC);
        c.pc = 0x0042_7a90;
        // sceSifInitRpc already done (its flag), so the real callee is short.
        c.bus.write32(0x0045_5180, 1);
        c.bus.write32(OC813_DINTR_VAL, seed & 1);
        let case = (seed >> 1) % 5;
        c.bus
            .write32(OC813_BIND_RES, if case == 2 { u32::MAX } else { 0 });
        c.bus.write32(OC813_BIND_LEFT, (case == 4) as u32);
        c.bus
            .write32(OC813_CALL_RES, if case == 3 { u32::MAX } else { 0 });
        // The IOP's reply (uncached alias of 0x52e340): version word at +4.
        put_words(
            c,
            0x0052_e340,
            &[
                seed.wrapping_mul(0x9e37_79b9),
                if case == 0 { 2 } else { 3 },
            ],
        );
        c.bus.write32(0x0045_5218, 5 + seed % 3);
    }

    #[test]
    fn sce_fs_init_paths() {
        // It counts the old body's paths outside the harness: live only (a replay has none).
        if crate::difftest::vectors::replay() {
            return;
        }
        let mut seen = std::collections::BTreeSet::new();
        for seed in 0..40 {
            let mut c = fresh();
            oc813_fs_init_setup(&mut c, seed);
            let before = c.cycles;
            run_generated(&mut c, ee::s15::f_00427a90__generated);
            seen.insert(c.cycles - before);
        }
        assert!(
            seen.len() >= 6,
            "only {} distinct paths: {seen:?}",
            seen.len()
        );
    }
}
