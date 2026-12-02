//! The sound driver's link to the IOP as typed Rust (`docs/plans/single-loop.md`, milestone
//! B): the EE's transfer queue (`SND_SifDmaStartNext`, `SND_SifSetDma`, `SND_SifDmaComplete`)
//! and the driver's user command 1 handler. The data goes to the driver straight through the
//! machine's DMA hook, the upload command is answered by the driver directly (its token comes
//! back as a queued reply the kernel delivers when interrupts are enabled), and neither a
//! command packet, a SIF DMA status poll nor the DMAC interrupt is involved. While the packets
//! are the way (`SSX3_SND=iop`, the recompiled IOP) the hooks decline and the register-level
//! library runs.

use crate::abi::ret;
use crate::call::gcall;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::{sx, SifRpc};
use ssx3_ee_rt::Cpu;

/// The transfer queue's state block and fields.
const STATE: u32 = 0x0050_ad00;
const QUEUED: u32 = STATE + 0xcc0;
const CHOSEN: u32 = STATE + 0xcc1;
const BUSY: u32 = STATE + 0xcc2;
const STARTED: u32 = STATE + 0xcc4;
const ENTRIES: u32 = STATE + 0xcc8;
const ENTRY_COUNT: u32 = 28;
const IOP_DEST: u32 = STATE + 0xe8c;
/// The audio tick counter.
const TICK: u32 = 0x0050_aa68;
/// The id of the last SIF DMA (`SND_SifSetDma`'s record).
const LAST_DMA: u32 = 0x0044_e178;
/// The command packet `SND_SifDmaStartNext` sends.
const PACKET: u32 = 0x0051_5780;
const SND_KICK: u32 = 0x003c_45e8;
const SND_SET_DMA: u32 = 0x003c_43c0;
const SEND_CMD: u32 = 0x0042_61b0;
const ISEND_CMD: u32 = 0x0042_61f0;
// The handler's globals.
const TICK_OPT: u32 = 0x0050_c804;
const TICK_SEMA: u32 = 0x0050_c7a4;

/// `SND_SifSetDma`'s body: one transfer to the IOP, its id recorded. `false` when the machine
/// does not take the DMA directly.
fn set_dma(c: &mut Cpu, src: u32, dst: u32, size: u32) -> bool {
    match (c.hooks.sif_rpc)(c, SifRpc::Dma { src, dst, size }) {
        Some([id, ..]) => {
            c.sw(LAST_DMA, id as u64);
            c.g[V0][0] = sx(id);
            true
        }
        None => false,
    }
}

/// `int SND_SifSetDma(src, dst, size, nonblocking)` (0x3c43c0): start one SIF transfer. The
/// direct DMA is over when it returns: no interrupt disabling or cache flush, no wait for the
/// previous transfer.
pub fn snd_sif_set_dma(c: &mut Cpu) {
    let (src, dst, size) = (c.g[A0][0] as u32, c.g[A1][0] as u32, c.g[A2][0] as u32);
    if set_dma(c, src, dst, size) {
        ret(c);
    } else {
        crate::game::lib::snd::snd_sif_set_dma(c);
    }
}

/// `void SND_SifDmaStartNext(int nonblocking)` (0x3c4450, `SNDDRV_startNextTransfer`): pick the
/// queued transfer with the highest priority (the smallest key among equals), send its data
/// and the upload command that tells the driver where it went.
pub fn snd_sif_dma_start_next(c: &mut Cpu) {
    let nonblocking = c.g[A0][0] != 0;
    let queued = c.lbu(QUEUED) as i8 as i32;
    let mut chosen = c.lbu(CHOSEN) as u32;
    let (mut seen, mut best_key, mut best_pri) = (0i32, u32::MAX, 0u32);
    for i in 0..ENTRY_COUNT {
        let entry = ENTRIES + 16 * i;
        let key = c.lw(entry) as u32;
        if key == 0 {
            continue;
        }
        seen += 1;
        let pri = c.lbu(entry + 0xe) as u32;
        if best_pri < pri || (pri == best_pri && key < best_key) {
            best_key = key;
            best_pri = pri;
            chosen = i;
        }
        if queued <= seen {
            break;
        }
    }
    c.sb(CHOSEN, chosen as u64);
    let tick = c.lw(TICK);
    c.sw(STARTED, tick);
    let entry = ENTRIES + 16 * (chosen & 0xff);
    let (src, size) = (c.lw(entry + 4) as u32, c.lhu(entry + 0xc) as u32);
    let dest = c.lw(IOP_DEST) as u32;
    let ra = c.g[RA][0];
    let direct = set_dma(c, src, dest, size);
    if !direct && gcall(c, SND_SET_DMA, [src, dest, size, nonblocking as u32]).is_err() {
        return;
    }
    c.sb(BUSY, 1);
    // The command packet: size, command 0 (user), upload (1), the key, where it went, the
    // third word, the size and the priority.
    let key = c.lw(entry);
    let third = c.lw(entry + 8);
    let pri = c.lbu(entry + 0xe);
    c.sw(PACKET, 0x30);
    c.sw(PACKET + 4, 0);
    c.sw(PACKET + 8, 0);
    c.sw(PACKET + 0x10, 1);
    c.sw(PACKET + 0x14, key);
    c.sw(PACKET + 0x18, dest as u64);
    c.sw(PACKET + 0x1c, third);
    c.sh(PACKET + 0x20, size as u64);
    c.sh(PACKET + 0x22, pri);
    let answered = (c.hooks.sif_rpc)(c, SifRpc::UserCmd { packet: PACKET }).is_some();
    if !answered {
        let send = if nonblocking { ISEND_CMD } else { SEND_CMD };
        if gcall(c, send, [0, PACKET, 0x30]).is_err() {
            return;
        }
    }
    c.g[RA][0] = ra;
    ret(c);
}

/// `SND_SifDmaComplete(key)` (0x3c4918): the transfer `key` is done. Free its entry, clear the
/// busy flag, drop the queued count and start the next one.
pub fn dma_complete(c: &mut Cpu, key: u32) {
    if free_entry(c, key) {
        let _ = gcall(c, SND_KICK, [1]);
    }
}

/// The bookkeeping of [`dma_complete`] before the kick; false when no entry has `key`.
fn free_entry(c: &mut Cpu, key: u32) -> bool {
    for i in 0..ENTRY_COUNT {
        let entry = ENTRIES + 16 * i;
        if c.lw(entry) as u32 == key {
            c.sb(BUSY, 0);
            let n = c.lbu(QUEUED) as u32;
            c.sb(QUEUED, n.wrapping_sub(1) as u64);
            c.sw(entry, 0);
            return true;
        }
    }
    false
}

/// `SND_SifCmdHandler` (0x3c1578): the driver's user command 1, as `(opt, kind)` of its packet.
/// Kind 0 is the tick: remember the buffer it names and wake the sound thread. Kind 2: an upload
/// finished.
pub fn snd_user_cmd(c: &mut Cpu, opt: u32, kind: u32) -> u32 {
    match kind {
        0 => {
            c.sw(TICK_OPT, opt as u64);
            c.state::<ssx3_game_sys::kernel::SndSync>().signals += 1;
            c.wake();
        }
        2 => dma_complete(c, opt),
        _ => {}
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fresh;

    fn entry(c: &mut Cpu, i: u32, key: u32, src: u32, third: u32, size: u16, pri: u8) {
        let e = ENTRIES + 16 * i;
        c.sw(e, key as u64);
        c.sw(e + 4, src as u64);
        c.sw(e + 8, third as u64);
        c.sh(e + 0xc, size as u64);
        c.sb(e + 0xe, pri as u64);
    }

    fn hook(c: &mut Cpu, op: SifRpc) -> Option<[u32; 3]> {
        match op {
            SifRpc::Dma { src, dst, size } => {
                c.sw(0x0060_0000, src as u64);
                c.sw(0x0060_0004, dst as u64);
                c.sw(0x0060_0008, size as u64);
                Some([7, 0, 0])
            }
            SifRpc::UserCmd { .. } => {
                let n = c.lw(0x0060_0010) as u32;
                c.sw(0x0060_0010, n as u64 + 1);
                Some([0; 3])
            }
            _ => None,
        }
    }

    #[test]
    fn start_next_takes_the_highest_priority_then_the_smallest_key() {
        let mut c = fresh();
        c.hooks.sif_rpc = hook;
        c.sb(QUEUED, 3);
        c.sw(IOP_DEST, 0x1_0000);
        c.sw(TICK, 99);
        entry(&mut c, 2, 50, 0x2000, 11, 0x40, 2);
        entry(&mut c, 5, 40, 0x3000, 12, 0x80, 2);
        entry(&mut c, 9, 90, 0x4000, 13, 0xc0, 1);
        c.g[A0][0] = 1;
        c.g[RA][0] = 0x1234;
        snd_sif_dma_start_next(&mut c);
        assert_eq!(c.pc, 0x1234);
        assert_eq!(c.lbu(CHOSEN), 5);
        assert_eq!(c.lbu(BUSY), 1);
        assert_eq!(c.lw(STARTED) as u32, 99);
        assert_eq!(c.lw(LAST_DMA) as u32, 7);
        assert_eq!(c.lw(0x0060_0000) as u32, 0x3000);
        assert_eq!(c.lw(0x0060_0004) as u32, 0x1_0000);
        assert_eq!(c.lw(0x0060_0008) as u32, 0x80);
        assert_eq!(c.lw(0x0060_0010) as u32, 1, "one command, no guest send");
        assert_eq!(c.lw(PACKET + 0x14) as u32, 40);
        assert_eq!(c.lw(PACKET + 0x1c) as u32, 12);
        assert_eq!(c.lhu(PACKET + 0x20) as u32, 0x80);
        assert_eq!(c.lhu(PACKET + 0x22) as u32, 2);
        assert_eq!(c.lw(PACKET) as u32, 0x30);
    }

    #[test]
    fn complete_frees_the_entry_and_drops_the_count() {
        let mut c = fresh();
        c.sb(QUEUED, 1);
        c.sb(BUSY, 1);
        entry(&mut c, 3, 77, 0x2000, 0, 0x40, 1);
        entry(&mut c, 4, 78, 0x2000, 0, 0x40, 1);
        assert!(free_entry(&mut c, 77));
        assert!(!free_entry(&mut c, 12345));
        assert_eq!(c.lw(ENTRIES + 16 * 3) as u32, 0);
        assert_eq!(c.lw(ENTRIES + 16 * 4) as u32, 78);
        assert_eq!(c.lbu(BUSY), 0);
        assert_eq!(c.lbu(QUEUED), 0);
    }

    #[test]
    fn user_cmd_tick_records_the_buffer() {
        let mut c = fresh();
        assert_eq!(snd_user_cmd(&mut c, 0x3b3c4, 0), 0);
        assert_eq!(c.lw(TICK_OPT) as u32, 0x3b3c4);
    }
}
