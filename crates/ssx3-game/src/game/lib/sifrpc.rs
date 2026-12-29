//! `sceSifBindRpc`, `sceSifCallRpc` and `sceSifCheckStatRpc` as typed Rust over the machine's
//! RPC hook (`docs/plans/single-loop.md`, milestone B). The library's round trip (a call
//! packet, the data DMA, the IOP's reply packet, the DMAC interrupt, the end handler and the
//! caller's semaphore) is what the machine's servers answered at once anyway: the hook
//! (`Hooks::sif_rpc`) answers the request directly and these functions leave the client in the
//! state the end handler would have left it in. While the recompiled IOP serves RPCs the hook
//! declines and the request goes out as a command packet (`game/seg/seg_325220.rs`).
//!
//! Each function has a typed signature and one thin register adapter in the override table.
//! The boundary tests compare the adapters with the old bodies on the packet path (the hook
//! declines); the hook path has typed tests of its own.

use crate::abi;
use crate::call::{Unwound, gcall};
use crate::game::seg::seg_325220::{self as packets, P_FLAGS, P_SERIAL};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::SifRpc;
use ssx3_ee_rt::cpu::reg::{RA, SP};

type R<T> = Result<T, Unwound>;

// `sSifClient` words (`SifRpcClientData_t`).
/// `pkt_addr`: the outstanding packet (0 once the reply handler ran).
pub(crate) const C_PACKET: u32 = 0x00;
/// `rpc_id`: the outstanding packet's serial number.
pub(crate) const C_SERIAL: u32 = 0x04;
/// `sema_id`: the reply semaphore (-1: none).
pub(crate) const C_SEMA: u32 = 0x08;
/// `command`.
pub(crate) const C_COMMAND: u32 = 0x10;
/// `buff`: the server's receive buffer (IOP address).
pub(crate) const C_BUFF: u32 = 0x14;
/// `cbuff`.
const C_CBUFF: u32 = 0x18;
/// `end_function`.
pub(crate) const C_END_FUNC: u32 = 0x1c;
/// `end_param`.
pub(crate) const C_END_PARAM: u32 = 0x20;
/// `server`: the bound server (0 while unbound).
pub(crate) const C_SERVE: u32 = 0x24;

/// The semaphore word of a client without a semaphore.
pub(crate) const NO_SEMA: u32 = 0xffff_ffff;

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.bus.write32(a, v)
}

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.bus.read32(a)
}

/// The adapter epilogue: the result in `v0`, back to the caller (`ra` is put back: `gcall`
/// set it). An unwound callee leaves everything as it is.
fn finish(c: &mut Cpu, ra: u64, r: R<i32>) {
    if let Ok(v) = r {
        abi::set_ret(c, v as u32);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// `int sceSifBindRpc(client, rpc_number, mode)` (0x426b48): bind `client` to `server`. The
/// machine answers the bind at once: the client holds the server and buffer words of the
/// reply, no outstanding packet and no semaphore (0). Otherwise the bind packet goes out
/// ([`packets::bind_rpc_packets`]).
pub fn sif_bind_rpc(c: &mut Cpu, client: u32, server: u32, mode: u32) -> R<i32> {
    match (c.hooks.sif_rpc)(c, SifRpc::Bind { server }) {
        Some([serve, buff, cbuff]) => {
            wr32(c, client.wrapping_add(C_COMMAND), 0);
            wr32(c, client.wrapping_add(C_SERVE), serve);
            wr32(c, client.wrapping_add(C_BUFF), buff);
            wr32(c, client.wrapping_add(C_CBUFF), cbuff);
            wr32(c, client.wrapping_add(C_PACKET), 0);
            wr32(c, client.wrapping_add(C_SEMA), NO_SEMA);
            Ok(0)
        }
        None => packets::bind_rpc_packets(c, client, server, mode),
    }
}

/// The adapter of [`sif_bind_rpc`]: `a0..a2`, the result in `v0`.
pub fn sce_sif_bind_rpc(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (client, server, mode) = (abi::arg(c, 0), abi::arg(c, 1), abi::arg(c, 2));
    let r = sif_bind_rpc(c, client, server, mode);
    finish(c, ra, r);
}

/// `int sceSifCallRpc(client, fno, mode, send, ssize, recv, rsize, end_function, end_param)`
/// (0x426d18): call function `fno` of the bound server. The machine runs the call at once: the
/// server's answer is in `recv`, the client has no outstanding packet and no semaphore, and the
/// end function has run with `end_param` (0). Otherwise the call packet goes out
/// ([`packets::call_rpc_packets`]).
#[allow(clippy::too_many_arguments)]
pub fn sif_call_rpc(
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
    let serve = rd32(c, client.wrapping_add(C_SERVE));
    let op = SifRpc::Call {
        serve,
        fno,
        send,
        ssize,
        recv,
        rsize,
    };
    if (c.hooks.sif_rpc)(c, op).is_none() {
        return packets::call_rpc_packets(
            c,
            client,
            fno,
            mode,
            send,
            ssize,
            recv,
            rsize,
            end_function,
            end_param,
        );
    }
    wr32(c, client.wrapping_add(C_END_FUNC), end_function);
    wr32(c, client.wrapping_add(C_END_PARAM), end_param);
    wr32(c, client.wrapping_add(C_PACKET), 0);
    wr32(c, client.wrapping_add(C_SEMA), NO_SEMA);
    if end_function != 0 {
        // As the original hook: an unwind of the completion callback does not undo the call,
        // which still returns 0 to its caller.
        let _ = gcall(c, end_function, [end_param]);
    }
    Ok(0)
}

/// The adapter of [`sif_call_rpc`]: `a0..a3`, `t0..t3`, and the ninth argument (`end_param`)
/// at the caller's `sp + 0`; the result in `v0`.
pub fn sce_sif_call_rpc(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let a: [u32; 8] = std::array::from_fn(|i| abi::arg(c, i));
    let sp = c.g[SP][0] as u32;
    let end_param = rd32(c, sp);
    let r = sif_call_rpc(c, a[0], a[1], a[2], a[3], a[4], a[5], a[6], a[7], end_param);
    finish(c, ra, r);
}

/// `int sceSifCheckStatRpc(client)` (0x426f08): 1 while the client's call is pending (its
/// packet is still the client's, by the serial number, and still in use), else 0. A call the
/// machine answered leaves no packet: never pending.
pub fn sif_check_stat_rpc(c: &mut Cpu, client: u32) -> i32 {
    let pkt = rd32(c, client.wrapping_add(C_PACKET));
    if pkt == 0 {
        return 0;
    }
    if rd32(c, client.wrapping_add(C_SERIAL)) != rd32(c, pkt.wrapping_add(P_SERIAL)) {
        return 0;
    }
    (rd32(c, pkt.wrapping_add(P_FLAGS)) & 1) as i32
}

/// The adapter of [`sif_check_stat_rpc`]: `a0`, the result in `v0`.
pub fn sce_sif_check_stat_rpc(c: &mut Cpu) {
    let client = abi::arg(c, 0);
    let r = sif_check_stat_rpc(c, client);
    abi::set_ret(c, r as u32);
    abi::ret(c);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{
        FAKE, LOG_START, boundary_mapped, fall_back, hook, kernel_map, logged_targets, machine,
        mix, prev_cell,
    };
    use crate::difftest::{SP as STACK, fresh};
    use crate::game::seg::seg_325220::{
        P_CLIENT, RPC_FREE_PACKET, RPC_GET_PACKET, SEND_CMD, WRITE_BACK_DCACHE,
    };
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, T0, T1, T2, T3, V0};
    use ssx3_ee_rt::cpu::sx;

    // This module's gate word, magic and fixture range (0x00c4_0000..0x00c6_0000).
    const GATE: u32 = 0x00c4_0000;
    const MAGIC: u32 = 0x5346_5250;
    /// Set: the fake `sceSifSendCmd` runs the reply handler (clears the client's packet word).
    const REPLY: u32 = 0x00c4_0004;
    /// Answers pinned per callee (stored plus one: 0 is "not pinned").
    const FORCE: u32 = 0x00c4_1000;
    /// The client block, the buffers and the packet of the fixtures.
    const CLIENT: u32 = 0x00c5_0000;
    const BUF0: u32 = 0x00c5_1000;
    const BUF1: u32 = 0x00c5_2000;
    const PACKET: u32 = 0x00c5_3000;

    /// The client word the typed side writes differently: the semaphore id the old body stored
    /// in synchronous mode.
    const SKIP: [std::ops::Range<u32>; 1] = [CLIENT + C_SEMA..CLIENT + C_SEMA + 4];

    thread_local! {
        static FATAL: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    }

    fn rec_fatal(_: &mut Cpu, _: u32, _: &str) {
        FATAL.with(|f| f.set(f.get() + 1));
    }

    fn decline(_: &mut Cpu, _: SifRpc) -> Option<[u32; 3]> {
        None
    }

    /// Pin the answer of callee `addr`.
    fn force(c: &mut Cpu, addr: u32, v: u32) {
        c.bus
            .write32(FORCE + ((addr >> 2) & 0xfff) * 4, v.wrapping_add(1));
    }

    /// The packet-layer callees: a pinned answer or a pointer from the address; the send runs
    /// the reply handler when the fixture says so.
    fn fake_leaf(c: &mut Cpu, addr: u32) {
        let forced = c.bus.read32(FORCE + ((addr >> 2) & 0xfff) * 4);
        let v0 = if forced != 0 {
            forced.wrapping_sub(1)
        } else {
            0x0080_0010 + (mix(addr as u64) & 0x3fff0) as u32
        };
        if addr == SEND_CMD && c.bus.read32(REPLY) == MAGIC {
            let pkt = abi::arg(c, 1);
            let client = c.bus.read32(pkt.wrapping_add(P_CLIENT));
            c.bus.write32(client.wrapping_add(C_PACKET), 0);
        }
        c.g[V0][0] = sx(v0);
        abi::ret(c);
    }

    macro_rules! fake {
        ($name:ident, $addr:expr, $gen:ident) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c, prev_cell($name), ssx3_ee::s15::$gen);
                }
                fake_leaf(c, $addr);
            }
        };
    }

    fake!(fake_get_packet, RPC_GET_PACKET, f_004265d0__generated);
    fake!(fake_free_packet, RPC_FREE_PACKET, f_00426678__generated);
    fake!(fake_send_cmd, SEND_CMD, f_004261b0__generated);
    fake!(fake_write_back, WRITE_BACK_DCACHE, f_00426358__generated);

    fn install_fakes() {
        let slots: [(*mut fn(&mut Cpu), fn(&mut Cpu)); 4] = [
            (
                std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_004265D0),
                fake_get_packet,
            ),
            (
                std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_00426678),
                fake_free_packet,
            ),
            (
                std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_004261B0),
                fake_send_cmd,
            ),
            (
                std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_00426358),
                fake_write_back,
            ),
        ];
        for (slot, f) in slots {
            hook(slot, f, prev_cell(f));
        }
    }

    /// The packet path's machine: scrambled registers, the fake hooks (the old body's
    /// semaphore syscalls are mapped away), the RPC hook declining, halts counted, the gate on.
    fn st(c: &mut Cpu, seed: u32, pc: u32) -> crate::difftest::Rng {
        let r = machine(c, seed, pc as u64, 0);
        c.hooks.fatal = rec_fatal;
        c.hooks.sif_rpc = decline;
        c.pc = pc;
        c.bus.write32(GATE, MAGIC);
        r
    }

    fn client_setup(c: &mut Cpu, seed: u32) {
        for i in 0..16 {
            c.bus.write32(CLIENT + i * 4, 0);
        }
        c.bus.write32(CLIENT + C_SEMA, 0x1234);
        c.bus.write32(CLIENT + C_COMMAND, 0x5500 + seed);
        c.bus.write32(CLIENT + C_SERVE, 0x00f0_0000 + seed);
        c.bus.write32(CLIENT + C_BUFF, 0x0123_0000 + seed);
    }

    fn set_args(c: &mut Cpu, a: &[u32]) {
        const R: [usize; 8] = [A0, A1, A2, A3, T0, T1, T2, T3];
        for (r, v) in R.iter().zip(a) {
            c.g[*r][0] = sx(*v);
        }
    }

    // --- The hook path. -------------------------------------------------------------------

    fn hook_bind(_: &mut Cpu, op: SifRpc) -> Option<[u32; 3]> {
        match op {
            SifRpc::Bind { server } => Some([server ^ 0xacac_acac, 0xdead_bef0, 0xdead_cafe]),
            _ => None,
        }
    }

    #[test]
    fn bind_leaves_the_client_as_the_end_handler_would() {
        let mut c = fresh();
        c.hooks.sif_rpc = hook_bind;
        c.bus.write32(CLIENT + C_PACKET, 0x77);
        c.bus.write32(CLIENT + C_SEMA, 5);
        c.g[A0][0] = CLIENT as u64;
        c.g[A1][0] = 0x8000_0400;
        c.g[RA][0] = 0x1234;
        sce_sif_bind_rpc(&mut c);
        assert_eq!(c.bus.read32(CLIENT + C_SERVE), 0x8000_0400 ^ 0xacac_acac);
        assert_eq!(c.bus.read32(CLIENT + C_BUFF), 0xdead_bef0);
        assert_eq!(c.bus.read32(CLIENT + C_CBUFF), 0xdead_cafe);
        assert_eq!(c.bus.read32(CLIENT + C_PACKET), 0);
        assert_eq!(c.bus.read32(CLIENT + C_SEMA), NO_SEMA);
        assert_eq!(c.g[V0][0], 0);
        assert_eq!(c.pc, 0x1234);
    }

    fn hook_call(c: &mut Cpu, op: SifRpc) -> Option<[u32; 3]> {
        if let SifRpc::Call {
            serve,
            fno,
            send,
            ssize,
            recv,
            rsize,
        } = op
        {
            c.bus.write32(
                0x00c4_2000,
                [serve, fno, send, ssize, recv, rsize].iter().sum::<u32>(),
            );
        }
        Some([0; 3])
    }

    #[test]
    fn call_passes_the_request_and_ends_the_call() {
        let mut c = fresh();
        c.hooks.sif_rpc = hook_call;
        c.bus.write32(CLIENT + C_SERVE, 5);
        c.bus.write32(CLIENT + C_PACKET, 0x77);
        set_args(&mut c, &[CLIENT, 1, 0, 2, 3, 4, 5, 0]);
        c.g[SP][0] = 0x0070_0000;
        c.bus.write32(0x0070_0000, 0x99);
        c.g[RA][0] = 0x4321;
        sce_sif_call_rpc(&mut c);
        assert_eq!(c.bus.read32(0x00c4_2000), 5 + 1 + 2 + 3 + 4 + 5);
        assert_eq!(c.bus.read32(CLIENT + C_PACKET), 0);
        assert_eq!(c.bus.read32(CLIENT + C_SEMA), NO_SEMA);
        assert_eq!(c.bus.read32(CLIENT + C_END_FUNC), 0);
        assert_eq!(c.bus.read32(CLIENT + C_END_PARAM), 0x99);
        assert_eq!(c.g[V0][0], 0);
        assert_eq!(c.pc, 0x4321);
    }

    /// The end function runs with the ninth argument, and the caller's `ra` comes back.
    #[test]
    fn call_runs_the_end_function() {
        let mut c = fresh();
        machine(&mut c, 0, 0x0042_6d18, 0);
        c.hooks.sif_rpc = hook_call;
        set_args(&mut c, &[CLIENT, 1, 0, 2, 3, 4, 5, FAKE]);
        c.g[SP][0] = 0x0070_0000;
        c.bus.write32(0x0070_0000, 0x0abc_def0);
        c.g[RA][0] = 0x4321;
        sce_sif_call_rpc(&mut c);
        assert_eq!(logged_targets(&mut c), [FAKE]);
        assert_eq!(c.bus.read64(LOG_START + 0x10 + 16 * A0 as u32), 0x0abc_def0);
        assert_eq!(c.bus.read32(CLIENT + C_END_FUNC), FAKE);
        assert_eq!(c.g[V0][0], 0);
        assert_eq!((c.g[RA][0], c.pc), (0x4321, 0x4321));
    }

    /// A synchronous packet whose reply has not arrived halts; one whose reply arrived inside
    /// the send, or a fire-and-forget one, does not.
    #[test]
    fn packet_wait_halts_without_a_reply() {
        install_fakes();
        for (mode, reply, halts) in [(0, false, true), (0, true, false), (1, false, false)] {
            let mut c = fresh();
            st(&mut c, 0, 0x0042_6b48);
            client_setup(&mut c, 0);
            if reply {
                c.bus.write32(REPLY, MAGIC);
            }
            FATAL.with(|f| f.set(0));
            let r = sif_bind_rpc(&mut c, CLIENT, 0x2222, mode);
            assert_eq!(r.ok(), Some(0));
            assert_eq!(FATAL.with(|f| f.get()), halts as u32, "bind mode {mode}");
            FATAL.with(|f| f.set(0));
            let r = sif_call_rpc(&mut c, CLIENT, 3, mode, BUF0, 0x40, BUF1, 0x40, 0, 0);
            assert_eq!(r.ok(), Some(0));
            assert_eq!(FATAL.with(|f| f.get()), halts as u32, "call mode {mode}");
        }
    }

    // --- The packet path against the old bodies. ------------------------------------------

    /// Branches (seed % 5): no packet (-1); the send fails (-2, the packet freed); the reply
    /// arrived inside the send (0); no reply (synchronous: the typed side halts and answers 0,
    /// as the old body did once its mapped wait returned; asynchronous: 0); the same with
    /// another server. Each in synchronous and asynchronous mode, with and without mode bit 1
    /// (seed / 5 % 4). The old body's semaphore create, wait and delete are mapped away. Not
    /// reachable: the old `CreateSema` failure (-3: the kernel has no semaphores).
    #[test]
    fn sce_sif_bind_rpc_matches() {
        install_fakes();
        boundary_mapped(
            ssx3_ee::s15::f_00426b48__generated,
            sce_sif_bind_rpc,
            40,
            &|c, seed| {
                st(c, seed, 0x0042_6b48);
                client_setup(c, seed);
                match seed % 5 {
                    0 => force(c, RPC_GET_PACKET, 0),
                    1 => force(c, SEND_CMD, 0),
                    2 => c.bus.write32(REPLY, MAGIC),
                    _ => {}
                }
                set_args(c, &[CLIENT, 0x2222 + seed * 0x111, seed / 5 % 4]);
            },
            kernel_map,
            &SKIP,
        );
    }

    /// Branches (seed % 4): no packet (-1); the send fails (-2); the reply arrived (0); no
    /// reply (synchronous: halts, 0). Modes (seed / 4 % 4): synchronous or not, with or
    /// without the cache write-back. Buffers (seed / 16 % 5): distinct with positive sizes, the
    /// same buffer with the send size smaller and larger, both sizes 0, a negative send size.
    /// End function (seed / 80): none or one (the fire-and-forget packet then asks for the
    /// reply). The ninth argument is the caller's `sp + 0`. Not reachable: the `CreateSema`
    /// failure (-3).
    #[test]
    fn sce_sif_call_rpc_matches() {
        install_fakes();
        boundary_mapped(
            ssx3_ee::s15::f_00426d18__generated,
            sce_sif_call_rpc,
            160,
            &|c, seed| {
                st(c, seed, 0x0042_6d18);
                client_setup(c, seed);
                match seed % 4 {
                    0 => force(c, RPC_GET_PACKET, 0),
                    1 => force(c, SEND_CMD, 0),
                    2 => c.bus.write32(REPLY, MAGIC),
                    _ => {}
                }
                let (send, recv, ssize, rsize) = match seed / 16 % 5 {
                    0 => (BUF0, BUF1, 0x40, 0x80),
                    1 => (BUF0, BUF0, 0x40, 0x80),
                    2 => (BUF0, BUF0, 0x80, 0x40),
                    3 => (BUF0, BUF1, 0, 0),
                    _ => (BUF0, BUF1, -8i32 as u32, 0x20),
                };
                let end_function = if seed / 80 == 0 { 0 } else { 0x0041_2345 };
                set_args(
                    c,
                    &[
                        CLIENT,
                        0x200 + seed,
                        seed / 4 % 4,
                        send,
                        ssize,
                        recv,
                        rsize,
                        end_function,
                    ],
                );
                c.bus.write32(STACK, 0x00c6_0000 + seed);
            },
            kernel_map,
            &SKIP,
        );
    }

    /// No packet, another call's packet (serial mismatch), a matching packet not in use, and a
    /// matching packet in use (seed % 4), with random other flag bits.
    #[test]
    fn sce_sif_check_stat_rpc_matches() {
        boundary_mapped(
            ssx3_ee::s15::f_00426f08__generated,
            sce_sif_check_stat_rpc,
            40,
            &|c, seed| {
                let mut r = st(c, seed, 0x0042_6f08);
                client_setup(c, seed);
                let serial = r.next_u32();
                let case = seed % 4;
                c.bus
                    .write32(CLIENT + C_PACKET, if case == 0 { 0 } else { PACKET });
                c.bus.write32(
                    CLIENT + C_SERIAL,
                    if case == 1 { serial ^ 1 } else { serial },
                );
                c.bus.write32(PACKET + P_SERIAL, serial);
                c.bus
                    .write32(PACKET + P_FLAGS, r.next_u32() & !1 | (case == 3) as u32);
                c.g[A0][0] = CLIENT as u64;
            },
            kernel_map,
            &[],
        );
    }
}
