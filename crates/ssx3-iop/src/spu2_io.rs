pub use ssx3_snd::spu2::*;

use crate::Iop;
use crate::hw::LINE_SPU2;
use crate::kernel::Timed;

fn flush_irq(c: &mut Iop) {
    if c.spu.raise_irq {
        c.spu.raise_irq = false;
        if c.spu.trace {
            eprintln!("[spu2] irq at {}", c.cycles);
        }
        c.hw.raise(LINE_SPU2);
    }
}

/// Register write (`p` is the physical address, 16-bit value).
pub fn write_reg(c: &mut Iop, p: u32, value: u32) {
    c.spu.write_reg16(p, value);
    flush_irq(c);
}

/// IOP DMA channel 4 (core 0) / 7 (core 1).
pub fn dma(c: &mut Iop, core: usize, madr: u32, words: u32, to_spu: bool, channel: u32) {
    let s = &mut c.spu;
    if s.trace {
        eprintln!(
            "[spu2] dma core {core} {} madr {madr:#x} words {words:#x} tsa {:#x} admas {:#x}",
            if to_spu { "write" } else { "read" },
            s.cores[core].tsa,
            s.cores[core].admas
        );
    }
    if to_spu && s.cores[core].admas & (1 << core) != 0 {
        s.cores[core].transfers.push_back(Transfer {
            madr,
            bytes: words * 4,
            channel,
        });
        let mut done = Vec::new();
        s.feed_input(core, &c.ram, &mut done);
        for ch in done {
            let at = c.cycles + 32;
            c.k.schedule(at, Timed::DmaDone(ch));
        }
        return;
    }
    let halfwords = words * 2;
    let tsa = s.cores[core].tsa;
    if to_spu {
        s.check_irq(tsa, halfwords);
    }
    for i in 0..halfwords {
        let sa = ((tsa + i) & RAM_MASK) as usize;
        let ia = ((madr + i * 2) & 0x1F_FFFF) as usize;
        if to_spu {
            s.ram[sa] = u16::from_le_bytes([c.ram[ia], c.ram[ia + 1]]);
        } else {
            c.ram[ia..ia + 2].copy_from_slice(&s.ram[sa].to_le_bytes());
        }
    }
    s.cores[core].tsa = (tsa + halfwords) & RAM_MASK;
    let at = c.cycles + 64 + words as u64 / 4;
    c.k.schedule(at, Timed::DmaDone(channel));
    flush_irq(c);
}

/// Produce one batch of output samples.
pub fn tick(c: &mut Iop) {
    c.spu.render_batch();
    let s = &mut c.spu;
    let mut done = Vec::new();
    s.feed_input(0, &c.ram, &mut done);
    s.feed_input(1, &c.ram, &mut done);
    s.ticks += 1;
    s.next_tick += BATCH as u64 * CYCLES_PER_SAMPLE;
    for ch in done {
        let at = c.cycles + 32;
        c.k.schedule(at, Timed::DmaDone(ch));
    }
    flush_irq(c);
}
