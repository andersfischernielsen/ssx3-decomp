//! `sceSifBindRpc`, `sceSifCallRpc` and `sceSifCheckStatRpc` as typed Rust over the machine's
//! RPC hook (`docs/plans/single-loop.md`, milestone B). The library's round trip (a call
//! packet, the data DMA, the IOP's reply packet, the DMAC interrupt, the end handler and the
//! caller's semaphore) is what the machine's servers answered at once anyway: the hook
//! (`Hooks::sif_rpc`) answers the request directly and these functions leave the client in the
//! state the end handler would have left it in. While the recompiled IOP serves RPCs the hook
//! declines and the register-level library (the packets) runs.

use crate::game::lib::sif;
use crate::game::seg::seg_325220 as packets;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::{sx, SifRpc};
use ssx3_ee_rt::Cpu;

// `sSifClient` words.
const PACKET: u32 = 0x00;
const SEMA: u32 = 0x08;
const COMMAND: u32 = 0x10;
const BUFF: u32 = 0x14;
const CBUFF: u32 = 0x18;
const END_FUNC: u32 = 0x1c;
const END_PARAM: u32 = 0x20;
const SERVE: u32 = 0x24;

fn ret(c: &mut Cpu, v: u32) {
    c.g[V0][0] = sx(v);
    c.pc = c.g[RA][0] as u32;
}

/// `int sceSifBindRpc(client, rpc_number, mode)` (0x426b48): the bind reply's effect on the client.
pub fn sce_sif_bind_rpc(c: &mut Cpu) {
    let (client, server) = (c.g[A0][0] as u32, c.g[A1][0] as u32);
    match (c.hooks.sif_rpc)(c, SifRpc::Bind { server }) {
        Some([serve, buff, cbuff]) => {
            c.sw(client + COMMAND, 0);
            c.sw(client + SERVE, serve as u64);
            c.sw(client + BUFF, buff as u64);
            c.sw(client + CBUFF, cbuff as u64);
            c.sw(client + PACKET, 0);
            c.sw(client + SEMA, 0xffff_ffff);
            ret(c, 0);
        }
        None => packets::sce_sif_bind_rpc(c),
    }
}

/// `int sceSifCallRpc(client, fno, mode, send, ssize, recv, rsize, end_function, end_param)`
/// (0x426d18): the server answers into `recv`, the end function runs, the call is over. With
/// the EE's eight argument registers the ninth argument, `end_param`, is the caller's `sp[0]`.
pub fn sce_sif_call_rpc(c: &mut Cpu) {
    let client = c.g[A0][0] as u32;
    let (fno, send, ssize) = (c.g[A1][0] as u32, c.g[A3][0] as u32, c.g[T0][0] as u32);
    let (recv, rsize, end_function) = (c.g[T1][0] as u32, c.g[T2][0] as u32, c.g[T3][0] as u32);
    let end_param = c.lw(c.g[SP][0] as u32) as u32;
    let serve = c.lw(client + SERVE) as u32;
    let op = SifRpc::Call {
        serve,
        fno,
        send,
        ssize,
        recv,
        rsize,
    };
    if (c.hooks.sif_rpc)(c, op).is_none() {
        return packets::sce_sif_call_rpc(c);
    }
    c.sw(client + END_FUNC, end_function as u64);
    c.sw(client + END_PARAM, end_param as u64);
    c.sw(client + PACKET, 0);
    c.sw(client + SEMA, 0xffff_ffff);
    let ra = c.g[RA][0];
    if end_function != 0 {
        let _ = crate::call::gcall(c, end_function, [end_param]);
    }
    c.g[RA][0] = ra;
    ret(c, 0);
}

/// The machine takes a DMA or status request itself (`Hooks::sif_rpc`); `v0` is its answer.
fn dma_request(c: &mut Cpu, op: SifRpc) -> bool {
    match (c.hooks.sif_rpc)(c, op) {
        Some([r, ..]) => {
            ret(c, r);
            true
        }
        None => false,
    }
}

/// `int sceSifSetDma(transfers, count)` (0x424160): the transfers happen at once.
pub fn sce_sif_set_dma(c: &mut Cpu) {
    let op = SifRpc::SetDma {
        transfers: c.g[A0][0] as u32,
        count: c.g[A1][0] as u32,
    };
    if !dma_request(c, op) {
        sif::sce_sif_set_dma(c);
    }
}

/// `int isceSifSetDma(transfers, count)` (0x424170).
pub fn isce_sif_set_dma(c: &mut Cpu) {
    let op = SifRpc::SetDma {
        transfers: c.g[A0][0] as u32,
        count: c.g[A1][0] as u32,
    };
    if !dma_request(c, op) {
        sif::isce_sif_set_dma(c);
    }
}

/// `int sceSifDmaStat(id)` (0x424140).
pub fn sce_sif_dma_stat(c: &mut Cpu) {
    let op = SifRpc::DmaStat {
        id: c.g[A0][0] as u32,
    };
    if !dma_request(c, op) {
        sif::sce_sif_dma_stat(c);
    }
}

/// `int isceSifDmaStat(id)` (0x424150).
pub fn isce_sif_dma_stat(c: &mut Cpu) {
    let op = SifRpc::DmaStat {
        id: c.g[A0][0] as u32,
    };
    if !dma_request(c, op) {
        sif::isce_sif_dma_stat(c);
    }
}

/// `int sceSifCheckStatRpc(client)` (0x426f08): no call is ever pending.
pub fn sce_sif_check_stat_rpc(c: &mut Cpu) {
    ret(c, 0);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fresh;

    const CLIENT: u32 = 0x0060_0000;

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
        c.g[A0][0] = CLIENT as u64;
        c.g[A1][0] = 0x8000_0400;
        c.g[RA][0] = 0x1234;
        sce_sif_bind_rpc(&mut c);
        assert_eq!(c.lw(CLIENT + SERVE) as u32, 0x8000_0400 ^ 0xacac_acac);
        assert_eq!(c.lw(CLIENT + BUFF) as u32, 0xdead_bef0);
        assert_eq!(c.lw(CLIENT + CBUFF) as u32, 0xdead_cafe);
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
            c.sw(
                0x0060_1000,
                [serve, fno, send, ssize, recv, rsize].iter().sum::<u32>() as u64,
            );
        }
        Some([0; 3])
    }

    #[test]
    fn call_passes_the_request_and_ends_the_call() {
        let mut c = fresh();
        c.hooks.sif_rpc = hook_call;
        c.sw(CLIENT + SERVE, 5);
        c.sw(CLIENT + PACKET, 0x77);
        c.g[A0][0] = CLIENT as u64;
        c.g[A1][0] = 1;
        c.g[A2][0] = 0;
        c.g[A3][0] = 2;
        c.g[T0][0] = 3;
        c.g[T1][0] = 4;
        c.g[T2][0] = 5;
        c.g[T3][0] = 0;
        c.g[SP][0] = 0x0070_0000;
        c.sw(0x0070_0000, 0);
        c.g[RA][0] = 0x4321;
        sce_sif_call_rpc(&mut c);
        assert_eq!(c.lw(0x0060_1000) as u32, 5 + 1 + 2 + 3 + 4 + 5);
        assert_eq!(c.lw(CLIENT + PACKET) as u32, 0);
        assert_eq!(c.g[V0][0], 0);
        assert_eq!(c.pc, 0x4321);
    }

    #[test]
    fn check_stat_is_never_pending() {
        let mut c = fresh();
        c.g[RA][0] = 9;
        sce_sif_check_stat_rpc(&mut c);
        assert_eq!((c.g[V0][0], c.pc), (0, 9));
    }
}
