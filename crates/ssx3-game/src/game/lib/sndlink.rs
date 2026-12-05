//! The sound driver's link to the IOP as typed Rust (`docs/plans/single-loop.md`, milestone
//! B): the EE's transfer queue (`SND_SifDmaStartNext`, `SND_SifSetDma`, `SND_SifDmaComplete`)
//! and the driver's user command 1 handler. The data goes to the driver straight through the
//! machine's DMA hook, the upload command is answered by the driver directly (its token comes
//! back as a queued reply the kernel delivers when interrupts are enabled), and neither a
//! command packet, a SIF DMA status poll nor the DMAC interrupt is involved. While the packets
//! are the way (`SSX3_SND=iop`, the recompiled IOP) the hooks decline and the register-level
//! library runs.

use crate::call::gcall;
use ssx3_ee_rt::Cpu;

/// The transfer queue's state block and fields.
const STATE: u32 = 0x0050_ad00;
const QUEUED: u32 = STATE + 0xcc0;
const BUSY: u32 = STATE + 0xcc2;
const ENTRIES: u32 = STATE + 0xcc8;
const ENTRY_COUNT: u32 = 28;
const SND_KICK: u32 = 0x003c_45e8;
// The handler's globals.
const TICK_OPT: u32 = 0x0050_c804;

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
