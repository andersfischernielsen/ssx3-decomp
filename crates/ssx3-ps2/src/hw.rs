//! Memory-mapped EE hardware: INTC, DMAC (with chain tags), timers, GIF/VIF
//! registers and FIFOs, SIF mailbox registers, and the VU memory window.
//!
//! Addresses are physical. Register layout follows the EE User's Manual (see
//! `docs/archive/ps2-bible.md`); DMA transfers complete instantly when started, like
//! ps2-web-recomp's `dmac.cpp`.

use crate::Qword;
#[cfg(feature = "emu-gs")]
use crate::gs::Gs;
use crate::ipu::{self, Ipu};
use crate::vif::Vif;
use crate::vu::Vu;
use ssx3_ee_rt::Time;

/// INTC cause bits.
pub mod int {
    pub const GS: u32 = 0;
    pub const SBUS: u32 = 1;
    pub const VBON: u32 = 2;
    pub const VBOF: u32 = 3;
    pub const VIF0: u32 = 4;
    pub const VIF1: u32 = 5;
    pub const VU0: u32 = 6;
    pub const VU1: u32 = 7;
    pub const IPU: u32 = 8;
    pub const TIM0: u32 = 9;
}

/// DMA channel indices.
pub mod ch {
    pub const VIF0: usize = 0;
    pub const VIF1: usize = 1;
    pub const GIF: usize = 2;
    pub const FROM_IPU: usize = 3;
    pub const TO_IPU: usize = 4;
    pub const SIF0: usize = 5;
    pub const SIF1: usize = 6;
    pub const SIF2: usize = 7;
    pub const FROM_SPR: usize = 8;
    pub const TO_SPR: usize = 9;
}

const CH_BASE: [u32; 10] = [
    0x1000_8000,
    0x1000_9000,
    0x1000_A000,
    0x1000_B000,
    0x1000_B400,
    0x1000_C000,
    0x1000_C400,
    0x1000_C800,
    0x1000_D000,
    0x1000_D400,
];

#[derive(Default, Clone, Copy, Debug)]
pub struct Channel {
    pub chcr: u32,
    pub madr: u32,
    pub qwc: u32,
    pub tadr: u32,
    pub asr: [u32; 2],
    pub sadr: u32,
}

#[derive(Default, Clone, Copy, Debug)]
pub struct Timer {
    pub mode: u32,
    pub comp: u32,
    pub hold: u32,
    /// Counter value at `base`.
    pub count_at_base: u32,
    pub base: Time,
    /// When the next compare/overflow interrupt fires.
    pub irq_at: Option<Time>,
}

/// One count of a timer, by its clock select (mode bits 0-1): the bus clock, the bus clock / 16,
/// the bus clock / 256, or the H-blank (15.734 kHz).
const TIMER_TICK: [Time; 4] = [
    Time::from_bus_cycles(1),
    Time::from_bus_cycles(16),
    Time::from_bus_cycles(256),
    Time::from_hz(15_734),
];

pub struct Hw {
    pub i_stat: u32,
    pub i_mask: u32,
    pub ch: [Channel; 10],
    pub d_ctrl: u32,
    pub d_stat: u32,
    pub d_pcr: u32,
    pub d_sqwc: u32,
    pub d_rbsr: u32,
    pub d_rbor: u32,
    pub d_enable: u32,
    pub timers: [Timer; 4],
    pub gif_ctrl: u32,
    pub gif_mode: u32,
    pub sif_mscom: u32,
    pub sif_smcom: u32,
    pub sif_msflg: u32,
    pub sif_smflg: u32,
    pub sif_ctrl: u32,
    pub gs: crate::gs::Mtgs,
    pub vif0: Vif,
    pub vif1: Vif,
    pub vu0: Vu,
    pub vu1: Vu,
    /// IPU (MPEG decoder); its DMA channels 3/4 are driven via `ipu::dma`.
    pub ipu: Ipu,
    /// The time, refreshed by the CPU before I/O accesses.
    pub now: Time,
    /// Set when an interrupt source changed; the CPU then services events.
    pub irq_dirty: bool,
    /// Debug output written via the SIO TX register.
    pub sio_line: Vec<u8>,
    pub log_unknown: bool,
    pub unknown: std::collections::BTreeMap<u32, u64>,
}

impl Default for Hw {
    fn default() -> Self {
        Self::new()
    }
}

/// Read one quadword from RAM or scratchpad (`spr` selects the scratchpad).
pub fn mem_q(ram: &[u8], sprm: &[u8], addr: u32, spr: bool) -> Qword {
    if spr || (addr >> 28) == 7 {
        let o = (addr & 0x3FF0) as usize;
        u128::from_le_bytes(sprm[o..o + 16].try_into().unwrap())
    } else {
        let o = (addr & 0x01FF_FFF0) as usize;
        u128::from_le_bytes(ram[o..o + 16].try_into().unwrap())
    }
}

pub fn mem_q_write(ram: &mut [u8], sprm: &mut [u8], addr: u32, spr: bool, v: Qword) {
    if spr || (addr >> 28) == 7 {
        let o = (addr & 0x3FF0) as usize;
        sprm[o..o + 16].copy_from_slice(&v.to_le_bytes());
    } else {
        let o = (addr & 0x01FF_FFF0) as usize;
        ssx3_ee_rt::bus::mark_written(o);
        ram[o..o + 16].copy_from_slice(&v.to_le_bytes());
    }
}

impl Hw {
    pub fn new() -> Self {
        Self {
            i_stat: 0,
            i_mask: 0,
            ch: [Channel::default(); 10],
            d_ctrl: 0,
            d_stat: 0,
            d_pcr: 0,
            d_sqwc: 0,
            d_rbsr: 0,
            d_rbor: 0,
            d_enable: 0x1201,
            timers: [Timer::default(); 4],
            gif_ctrl: 0,
            gif_mode: 0,
            sif_mscom: 0,
            sif_smcom: 0,
            sif_msflg: 0,
            sif_smflg: 0,
            sif_ctrl: 0,
            #[cfg(feature = "emu-gs")]
            gs: {
                // Batches may span GIF transfers; `run_frame` syncs before
                // the host looks at VRAM.
                let mut gs = Gs::new();
                gs.set_deferred(true);
                crate::gs::Mtgs::new(gs)
            },
            #[cfg(not(feature = "emu-gs"))]
            gs: crate::gs::Mtgs::new(),
            vif0: Vif::new(0),
            vif1: Vif::new(1),
            vu0: Vu::new(0),
            vu1: Vu::new(1),
            ipu: Ipu::new(),
            now: Time::ZERO,
            irq_dirty: false,
            sio_line: Vec::new(),
            log_unknown: true,
            unknown: Default::default(),
        }
    }

    /// Raise an INTC cause bit.
    pub fn raise(&mut self, bit: u32) {
        self.i_stat |= 1 << bit;
        self.irq_dirty = true;
    }

    /// INTC causes that are pending and unmasked.
    pub fn intc_pending(&self) -> u32 {
        self.i_stat & self.i_mask
    }

    /// DMAC channels whose completion interrupt is pending and unmasked.
    pub fn dmac_pending(&self) -> u32 {
        (self.d_stat & 0x3ff) & ((self.d_stat >> 16) & 0x3ff)
    }

    fn note_unknown(&mut self, p: u32) {
        if self.log_unknown {
            *self.unknown.entry(p).or_default() += 1;
        }
    }

    // ------------------------------------------------------------- timers

    fn timer_tick(mode: u32) -> Time {
        TIMER_TICK[(mode & 3) as usize]
    }

    fn timer_count(&self, i: usize) -> u32 {
        let t = &self.timers[i];
        if t.mode & 0x80 == 0 {
            return t.count_at_base;
        }
        let ticks = self.now.saturating_sub(t.base) / Self::timer_tick(t.mode);
        let mut v = t.count_at_base as u64 + ticks;
        if t.mode & 0x40 != 0 && t.comp != 0 {
            v %= t.comp as u64 + 1;
        }
        (v & 0xffff) as u32
    }

    fn timer_rebase(&mut self, i: usize) {
        let c = self.timer_count(i);
        self.timers[i].count_at_base = c;
        self.timers[i].base = self.now;
    }

    /// Compute when timer `i` next raises a compare (CMPE) or overflow (OVFE)
    /// interrupt, from the state at `self.now`.
    fn timer_schedule(&mut self, i: usize) {
        let t = self.timers[i];
        if t.mode & 0x80 == 0 || t.mode & 0x300 == 0 {
            self.timers[i].irq_at = None;
            return;
        }
        let count = self.timer_count(i) as u64;
        let mut ticks = u64::MAX;
        if t.mode & 0x100 != 0 {
            let comp = t.comp as u64;
            ticks = if comp > count {
                comp - count
            } else {
                0x1_0000 - count + comp
            };
        }
        if t.mode & 0x200 != 0 {
            ticks = ticks.min(0x1_0000 - count);
        }
        let ticks = ticks.max(1);
        self.timers[i].irq_at = Some(self.now + Self::timer_tick(t.mode) * ticks);
    }

    /// Fire due timer interrupts (EQUF/OVFF + INTC TIMn). `self.now` must be current.
    pub fn timers_service(&mut self) {
        let now = self.now;
        for i in 0..4 {
            for _ in 0..64 {
                let Some(at) = self.timers[i].irq_at else {
                    break;
                };
                if at > now {
                    break;
                }
                // Evaluate the timer at the firing instant.
                self.now = at;
                let count = self.timer_count(i);
                let t = self.timers[i];
                let mut flag = 0;
                if t.mode & 0x100 != 0 && (count == t.comp || (t.mode & 0x40 != 0 && count == 0)) {
                    flag |= 0x400;
                }
                if t.mode & 0x200 != 0 && count == 0 && flag == 0 {
                    flag |= 0x800;
                }
                if flag == 0 {
                    flag = if t.mode & 0x100 != 0 { 0x400 } else { 0x800 };
                }
                if t.mode & flag == 0 {
                    self.raise(9 + i as u32);
                }
                self.timers[i].mode |= flag;
                // Step past the event so the next one is found.
                self.timers[i].count_at_base = count;
                self.timers[i].base = at;
                self.now = at + Self::timer_tick(t.mode);
                self.timer_schedule(i);
                self.now = now;
            }
        }
        self.now = now;
    }

    /// Earliest pending timer interrupt.
    pub fn next_timer_event(&self) -> Option<Time> {
        self.timers.iter().filter_map(|t| t.irq_at).min()
    }

    // -------------------------------------------------------------- reads

    pub fn read32(&mut self, p: u32) -> u32 {
        match p {
            0x1000_0000..=0x1000_1FFF => {
                let i = ((p >> 11) & 3) as usize;
                match p & 0x7F0 {
                    0x00 => self.timer_count(i),
                    0x10 => self.timers[i].mode,
                    0x20 => self.timers[i].comp,
                    0x30 => self.timers[i].hold,
                    _ => 0,
                }
            }
            0x1000_2000..=0x1000_2FFF => self.ipu.read32(p & 0xFFF),
            0x1000_3000 => self.gif_ctrl,
            0x1000_3010 => self.gif_mode,
            0x1000_3020 => self.gs.gif_stat() | (self.gif_mode & 4), // GIF_STAT (IMT mirrors GIF_MODE)
            0x1000_3800..=0x1000_3BFF => self.vif0.read_reg(p - 0x1000_3800),
            0x1000_3C00..=0x1000_3FFF => self.vif1.read_reg(p - 0x1000_3C00),
            0x1000_8000..=0x1000_DFFF => {
                let Some(c) = CH_BASE.iter().position(|b| p & !0xFF == *b) else {
                    return 0;
                };
                let chn = &self.ch[c];
                match p & 0xF0 {
                    0x00 => chn.chcr,
                    0x10 => chn.madr,
                    0x20 => chn.qwc,
                    0x30 => chn.tadr,
                    0x40 => chn.asr[0],
                    0x50 => chn.asr[1],
                    0x80 => chn.sadr,
                    _ => 0,
                }
            }
            0x1000_E000 => self.d_ctrl,
            0x1000_E010 => self.d_stat,
            0x1000_E020 => self.d_pcr,
            0x1000_E030 => self.d_sqwc,
            0x1000_E040 => self.d_rbsr,
            0x1000_E050 => self.d_rbor,
            0x1000_F000 => self.i_stat,
            0x1000_F010 => self.i_mask,
            0x1000_F200 => self.sif_mscom,
            0x1000_F210 => self.sif_smcom,
            0x1000_F220 => self.sif_msflg,
            0x1000_F230 => self.sif_smflg,
            0x1000_F240 => self.sif_ctrl,
            0x1000_F520 => self.d_enable,
            0x1100_0000..=0x1100_FFFF => {
                let (mem, off) = self.vu_mem(p);
                u32::from_le_bytes(mem[off..off + 4].try_into().unwrap())
            }
            0x1200_0000..=0x1200_1FFF => {
                let v = self.gs.read_priv(p & 0x1FF8 & !7);
                if p & 4 != 0 {
                    (v >> 32) as u32
                } else {
                    v as u32
                }
            }
            _ => {
                self.note_unknown(p);
                0
            }
        }
    }

    pub fn read64(&mut self, p: u32) -> u64 {
        if (0x1200_0000..0x1200_2000).contains(&p) {
            return self.gs.read_priv(p & 0x1FF8);
        }
        self.read32(p) as u64 | (self.read32(p + 4) as u64) << 32
    }

    pub fn read128(&mut self, p: u32) -> Qword {
        match p {
            0x1000_6000 => self.gs.read_local(1).first().copied().unwrap_or(0),
            0x1000_7000 => {
                // IPU out FIFO (CPU read; no DMA attached for this access).
                let q = self
                    .ipu
                    .read_fifo(1, &mut ipu::NoDma)
                    .first()
                    .copied()
                    .unwrap_or(0);
                if self.ipu.take_irq() {
                    self.raise(int::IPU);
                }
                q
            }
            0x1100_0000..=0x1100_FFFF => {
                let (mem, off) = self.vu_mem(p);
                u128::from_le_bytes(mem[off..off + 16].try_into().unwrap())
            }
            _ => {
                let lo = self.read64(p) as u128;
                lo | (self.read64(p + 8) as u128) << 64
            }
        }
    }

    fn vu_mem(&mut self, p: u32) -> (&mut Vec<u8>, usize) {
        let off = (p & 0xFFFF) as usize;
        match off {
            0x0000..=0x3FFF => (&mut self.vu0.code, off & 0xFFF),
            0x4000..=0x7FFF => (&mut self.vu0.data, off & 0xFFF),
            0x8000..=0xBFFF => (&mut self.vu1.code, off & 0x3FFF),
            _ => (&mut self.vu1.data, off & 0x3FFF),
        }
    }

    // ------------------------------------------------------------- writes

    pub fn write8(&mut self, p: u32, v: u8, ram: &mut [u8], spr: &mut [u8]) {
        if p == 0x1000_F180 {
            self.sio_putc(v);
            return;
        }
        let cur = self.read32(p & !3);
        let sh = (p & 3) * 8;
        self.write32(p & !3, (cur & !(0xff << sh)) | ((v as u32) << sh), ram, spr);
    }

    pub fn write16(&mut self, p: u32, v: u16, ram: &mut [u8], spr: &mut [u8]) {
        let cur = self.read32(p & !3);
        let sh = (p & 2) * 8;
        self.write32(
            p & !3,
            (cur & !(0xffff << sh)) | ((v as u32) << sh),
            ram,
            spr,
        );
    }

    fn sio_putc(&mut self, v: u8) {
        if v == b'\n' {
            let s = String::from_utf8_lossy(&self.sio_line).into_owned();
            eprintln!("[ee-sio] {s}");
            self.sio_line.clear();
        } else if v != b'\r' {
            self.sio_line.push(v);
        }
    }

    pub fn write32(&mut self, p: u32, v: u32, ram: &mut [u8], spr: &mut [u8]) {
        match p {
            0x1000_0000..=0x1000_1FFF => {
                let i = ((p >> 11) & 3) as usize;
                match p & 0x7F0 {
                    0x00 => {
                        self.timers[i].count_at_base = v & 0xffff;
                        self.timers[i].base = self.now;
                        self.timer_schedule(i);
                    }
                    0x10 => {
                        self.timer_rebase(i);
                        // Writing 1 to EQUF/OVFF clears them.
                        let flags = self.timers[i].mode & 0xC00 & !(v & 0xC00);
                        self.timers[i].mode = (v & 0x3FF) | flags;
                        self.timer_schedule(i);
                    }
                    0x20 => {
                        self.timer_rebase(i);
                        self.timers[i].comp = v & 0xffff;
                        self.timer_schedule(i);
                    }
                    0x30 => self.timers[i].hold = v & 0xffff,
                    _ => {}
                }
            }
            0x1000_2000..=0x1000_2FFF => {
                self.with_ipu(ram, spr, |ipu, dma| ipu.write32(p & 0xFFF, v, dma));
            }
            0x1000_3000 => {
                self.gif_ctrl = v & 8;
                if v & 1 != 0 {
                    self.gif_ctrl = 0;
                    self.gs.path3_reset();
                }
            }
            0x1000_3010 => {
                self.gif_mode = v;
                self.gs.set_path3_mask_reg(v & 1 != 0);
            }
            0x1000_3800..=0x1000_3BFF => {
                self.vif0.write_reg(p - 0x1000_3800, v);
                if !self.vif0.stalled() && self.vif0.pending_words() > 0 {
                    self.vif0.resume(&mut self.vu0, &mut self.gs);
                    self.vif_irq();
                }
            }
            0x1000_3C00..=0x1000_3FFF => {
                self.vif1.write_reg(p - 0x1000_3C00, v);
                if !self.vif1.stalled() && self.vif1.pending_words() > 0 {
                    self.vif1.resume(&mut self.vu1, &mut self.gs);
                    self.vif_irq();
                }
            }
            0x1000_8000..=0x1000_DFFF => {
                let Some(c) = CH_BASE.iter().position(|b| p & !0xFF == *b) else {
                    return;
                };
                match p & 0xF0 {
                    0x00 => {
                        self.ch[c].chcr = v;
                        if v & 0x100 != 0 {
                            self.dma_start(c, ram, spr);
                        }
                    }
                    0x10 => self.ch[c].madr = v,
                    0x20 => self.ch[c].qwc = v & 0xffff,
                    0x30 => self.ch[c].tadr = v,
                    0x40 => self.ch[c].asr[0] = v,
                    0x50 => self.ch[c].asr[1] = v,
                    0x80 => self.ch[c].sadr = v & 0x3FFF,
                    _ => {}
                }
            }
            0x1000_E000 => self.d_ctrl = v,
            0x1000_E010 => {
                // Low bits: write 1 clears status; high bits: write 1 toggles mask.
                let stat = self.d_stat & 0x3ff & !(v & 0x3ff);
                let mask = ((self.d_stat >> 16) ^ (v >> 16)) & 0x3ff;
                let other = self.d_stat & 0xE000_E000 & !(v & 0xE000);
                self.d_stat = stat | (mask << 16) | other;
                self.irq_dirty = true;
            }
            0x1000_E020 => self.d_pcr = v,
            0x1000_E030 => self.d_sqwc = v,
            0x1000_E040 => self.d_rbsr = v,
            0x1000_E050 => self.d_rbor = v,
            0x1000_F000 => {
                self.i_stat &= !v;
                self.irq_dirty = true;
            }
            0x1000_F010 => {
                self.i_mask ^= v & 0x7fff;
                self.irq_dirty = true;
            }
            0x1000_F180 => self.sio_putc(v as u8),
            0x1000_F200 => self.sif_mscom = v,
            0x1000_F210 => self.sif_smcom = v,
            0x1000_F220 => self.sif_msflg |= v,
            0x1000_F230 => self.sif_smflg &= !v,
            0x1000_F240 => self.sif_ctrl = v,
            0x1000_F590 => self.d_enable = v,
            0x1100_0000..=0x1100_FFFF => {
                let (mem, off) = self.vu_mem(p);
                mem[off..off + 4].copy_from_slice(&v.to_le_bytes());
            }
            0x1200_0000..=0x1200_1FFF => {
                self.gs.write_priv32(p & 0x1FF8, p & 4 != 0, v);
                self.irq_dirty = true;
            }
            _ => self.note_unknown(p),
        }
    }

    pub fn write64(&mut self, p: u32, v: u64, ram: &mut [u8], spr: &mut [u8]) {
        if (0x1200_0000..0x1200_2000).contains(&p) {
            self.gs.write_priv(p & 0x1FF8, v);
            self.irq_dirty = true;
            return;
        }
        self.write32(p, v as u32, ram, spr);
        self.write32(p + 4, (v >> 32) as u32, ram, spr);
    }

    pub fn write128(&mut self, p: u32, v: Qword, ram: &mut [u8], spr: &mut [u8]) {
        match p & !0xF {
            0x1000_4000 => {
                self.vif0.write(&[v], &mut self.vu0, &mut self.gs);
                self.vif_irq();
            }
            0x1000_5000 => {
                self.vif1.write(&[v], &mut self.vu1, &mut self.gs);
                self.vif_irq();
            }
            0x1000_6000 => {
                self.gs.gif_write(3, &[v]);
                self.irq_dirty = true;
            }
            0x1000_7010 => self.with_ipu(ram, spr, |ipu, dma| ipu.write_fifo(&[v], dma)),
            0x1100_0000..=0x1100_FFFF => {
                let (mem, off) = self.vu_mem(p);
                mem[off..off + 16].copy_from_slice(&v.to_le_bytes());
            }
            _ => {
                self.write64(p, v as u64, ram, spr);
                self.write64(p + 8, (v >> 64) as u64, ram, spr);
            }
        }
    }

    /// Run an IPU access with DMA channels 3/4 attached, then post channel
    /// completions (D_STAT) and the IPU command-done interrupt (INTC 8).
    fn with_ipu<T>(
        &mut self,
        ram: &mut [u8],
        spr: &mut [u8],
        f: impl FnOnce(&mut Ipu, &mut dyn ipu::IpuDma) -> T,
    ) -> T {
        let (r, done) = ipu::dma::run(&mut self.ipu, &mut self.ch, ram, spr, f);
        if done != 0 {
            self.d_stat |= done;
            self.irq_dirty = true;
        }
        if self.ipu.take_irq() {
            self.raise(int::IPU);
        }
        r
    }

    fn vif_irq(&mut self) {
        if self.vif0.take_irq() {
            self.raise(int::VIF0);
        }
        if self.vif1.take_irq() {
            self.raise(int::VIF1);
        }
    }

    // ---------------------------------------------------------------- DMA

    /// Run a DMA transfer to completion.
    fn dma_start(&mut self, c: usize, ram: &mut [u8], spr: &mut [u8]) {
        let chcr = self.ch[c].chcr;
        if crate::trace_path3() && (c == ch::GIF || c == ch::VIF1) {
            eprintln!(
                "[p3] dma start ch{c} chcr {chcr:#x} madr {:#x} tadr {:#x} qwc {} gif_mode {:#x} d_ctrl {:#x}",
                self.ch[c].madr, self.ch[c].tadr, self.ch[c].qwc, self.gif_mode, self.d_ctrl
            );
        }
        let mode = (chcr >> 2) & 3;
        let to_mem = chcr & 1 == 0;
        match c {
            ch::SIF0 | ch::SIF1 | ch::SIF2 => {
                // SIF channels are driven by the IOP HLE (see `sif.rs`); the
                // EE only arms them. Leave STR set so the IOP side can see it.
                return;
            }
            ch::FROM_IPU | ch::TO_IPU => {
                // The IPU pulls from toIPU / pushes into fromIPU as it decodes;
                // the channels complete (STR clear, D_STAT) from `with_ipu`.
                let done = ipu::dma::started(&mut self.ipu, &mut self.ch, c);
                self.d_stat |= done;
                self.irq_dirty = true;
                self.with_ipu(ram, spr, |ipu, dma| ipu.step(dma));
                return;
            }
            ch::FROM_SPR => {
                // SPR → RAM, normal mode (chain/dest-chain treated as normal).
                let n = self.ch[c].qwc;
                for i in 0..n {
                    let v = mem_q(ram, spr, self.ch[c].sadr + i * 16, true);
                    let madr = self.ch[c].madr;
                    mem_q_write(ram, spr, madr + i * 16, madr & 0x8000_0000 != 0, v);
                }
                self.ch[c].madr += n * 16;
                self.ch[c].sadr = (self.ch[c].sadr + n * 16) & 0x3FFF;
                self.ch[c].qwc = 0;
            }
            _ if c == ch::VIF1 && to_mem && mode == 0 => {
                // VIF1 → memory: the GS download path (a local→host
                // TRXDIR=1 transfer fills the GS readback FIFO; the game
                // DMAs it out through VIF1, e.g. to measure how much of the
                // sun is visible). Short reads leave the rest of the
                // destination untouched, as the FIFO would stall.
                let n = self.ch[c].qwc;
                let madr = self.ch[c].madr;
                let data = self.gs.read_local(n as usize);
                for (i, v) in data.iter().enumerate() {
                    mem_q_write(ram, spr, madr + i as u32 * 16, madr & 0x8000_0000 != 0, *v);
                }
                if ssx3_core::config::var_os("SSX3_TRACE_DOWNLOAD").is_some() {
                    let nz = data.iter().filter(|q| **q != 0).count();
                    eprintln!(
                        "[vif1-download] qwc {n} -> {madr:#x}: got {} qwords, {nz} non-zero",
                        data.len()
                    );
                }
                self.ch[c].madr += n * 16;
                self.ch[c].qwc = 0;
            }
            _ => {
                if mode == 1
                    && (c == ch::VIF1 || c == ch::GIF)
                    && crate::frame_sink::skip_chain(c == ch::VIF1, self.ch[c].tadr)
                {
                    // Native: the frame was drawn by the host renderer.
                } else if mode == 1 {
                    self.dma_chain(c, ram, spr);
                } else {
                    let n = self.ch[c].qwc;
                    let madr = self.ch[c].madr;
                    let data: Vec<Qword> = (0..n)
                        .map(|i| mem_q(ram, spr, madr + i * 16, madr & 0x8000_0000 != 0))
                        .collect();
                    self.ch[c].madr += n * 16;
                    self.ch[c].qwc = 0;
                    self.dma_sink(c, &data, ram, spr);
                }
            }
        }
        if c == ch::VIF1 {
            // The VIF1 stream ended: an unmasked PATH3 drains.
            self.gs.path3_flow();
        }
        self.ch[c].chcr &= !0x100;
        self.d_stat |= 1 << c;
        self.irq_dirty = true;
    }

    /// Deliver source data to the channel's peripheral.
    fn dma_sink(&mut self, c: usize, data: &[Qword], ram: &mut [u8], spr: &mut [u8]) {
        if let Some(want) = watch_qword() {
            for (k, q) in data.iter().enumerate() {
                if (*q as u64) == want || ((*q >> 64) as u64) == want || ((*q >> 32) as u64) == want
                {
                    eprintln!(
                        "[dma-watch] ch{c} qword {k}/{} = {q:#034x} madr {:#x} tadr {:#x}",
                        data.len(),
                        self.ch[c].madr,
                        self.ch[c].tadr
                    );
                }
            }
        }
        match c {
            ch::VIF0 => {
                self.vif0.write(data, &mut self.vu0, &mut self.gs);
                self.vif_irq();
            }
            ch::VIF1 => {
                self.vif1.write(data, &mut self.vu1, &mut self.gs);
                self.vif_irq();
            }
            ch::GIF => self.gs.path3_dma(data),
            ch::TO_SPR => {
                for (i, v) in data.iter().enumerate() {
                    let a = (self.ch[c].sadr + i as u32 * 16) & 0x3FFF;
                    mem_q_write(ram, spr, a, true, *v);
                }
                self.ch[c].sadr = (self.ch[c].sadr + data.len() as u32 * 16) & 0x3FFF;
            }
            _ => {}
        }
    }

    /// Source-chain mode: walk DMAtags.
    fn dma_chain(&mut self, c: usize, ram: &mut [u8], spr: &mut [u8]) {
        let tte = self.ch[c].chcr & 0x40 != 0;
        let tie = self.ch[c].chcr & 0x80 != 0;
        let mut asp = (self.ch[c].chcr >> 4) & 3;
        if c == ch::VIF1 && crate::render_verify::enabled() {
            let n = self.ch[c].qwc;
            let madr = self.ch[c].madr;
            let pending: Vec<Qword> = (0..n)
                .map(|i| mem_q(ram, spr, madr + i * 16, madr & 0x8000_0000 != 0))
                .collect();
            let id = (self.ch[c].chcr >> 28) & 7;
            if n > 0 && (id == 0 || id == 7) {
                crate::render_verify::chain_start(
                    &self.vif1, ram, spr, &pending, 0, false, false, 0, [0; 2],
                );
            } else {
                let asr = [self.ch[c].asr[0], self.ch[c].asr[1]];
                crate::render_verify::chain_start(
                    &self.vif1,
                    ram,
                    spr,
                    &pending,
                    self.ch[c].tadr,
                    tte,
                    tie,
                    asp,
                    asr,
                );
            }
        }
        // If QWC is non-zero the channel first finishes the pending data.
        if self.ch[c].qwc > 0 {
            let n = self.ch[c].qwc;
            let madr = self.ch[c].madr;
            let data: Vec<Qword> = (0..n)
                .map(|i| mem_q(ram, spr, madr + i * 16, madr & 0x8000_0000 != 0))
                .collect();
            self.ch[c].qwc = 0;
            self.dma_sink(c, &data, ram, spr);
            let id = (self.ch[c].chcr >> 28) & 7;
            if id == 0 || id == 7 {
                return;
            }
        }
        for _ in 0..1_000_000 {
            let tadr = self.ch[c].tadr;
            let tag = mem_q(ram, spr, tadr, tadr & 0x8000_0000 != 0);
            let qwc = (tag & 0xffff) as u32;
            let id = ((tag >> 28) & 7) as u32;
            let irq = (tag >> 31) & 1 != 0;
            let addr = ((tag >> 32) & 0x7fff_fff0) as u32;
            let tag_spr = (tag >> 63) & 1 != 0;
            self.ch[c].chcr = (self.ch[c].chcr & 0xffff) | (((tag as u32) >> 16) << 16);
            if crate::trace_path3() && c == ch::GIF {
                eprintln!(
                    "[p3] gif dmatag {:#x}: id {id} qwc {qwc} addr {addr:#x} irq {irq}",
                    tadr
                );
            }
            if tte && (c == ch::VIF0 || c == ch::VIF1) {
                // The upper 64 bits of the tag are VIFcodes.
                let t = tag & !0xffff_ffff_ffff_ffffu128;
                self.dma_sink(c, &[t], ram, spr);
            }
            let (data_addr, data_spr, mut next, mut end) = match id {
                0 => (addr, tag_spr, tadr, true), // refe
                1 => (
                    tadr + 16,
                    tadr & 0x8000_0000 != 0,
                    tadr + 16 + qwc * 16,
                    false,
                ), // cnt
                2 => (tadr + 16, tadr & 0x8000_0000 != 0, addr, false), // next
                3 | 4 => (addr, tag_spr, tadr + 16, false), // ref/refs
                5 => {
                    // call
                    let ret = tadr + 16 + qwc * 16;
                    if asp < 2 {
                        self.ch[c].asr[asp as usize] = ret;
                        asp += 1;
                    }
                    (tadr + 16, tadr & 0x8000_0000 != 0, addr, false)
                }
                6 => {
                    // ret
                    if asp > 0 {
                        asp -= 1;
                        let r = self.ch[c].asr[asp as usize];
                        (tadr + 16, tadr & 0x8000_0000 != 0, r, false)
                    } else {
                        (tadr + 16, tadr & 0x8000_0000 != 0, tadr, true)
                    }
                }
                _ => (tadr + 16, tadr & 0x8000_0000 != 0, tadr, true), // end
            };
            let data: Vec<Qword> = (0..qwc)
                .map(|i| mem_q(ram, spr, data_addr + i * 16, data_spr))
                .collect();
            self.dma_sink(c, &data, ram, spr);
            self.ch[c].madr = data_addr + qwc * 16;
            if irq && tie {
                end = true;
            }
            if id == 0 {
                next = tadr + 16;
            }
            self.ch[c].tadr = next;
            if end {
                break;
            }
        }
        self.ch[c].chcr = (self.ch[c].chcr & !0x30) | (asp << 4);
        self.ch[c].qwc = 0;
    }
}

/// Debug: `SSX3_WATCH_QWORD=<hex low64>` logs DMA'd qwords with that low half.
fn watch_qword() -> Option<u64> {
    static W: std::sync::OnceLock<Option<u64>> = std::sync::OnceLock::new();
    *W.get_or_init(|| {
        ssx3_core::config::var("SSX3_WATCH_QWORD")
            .and_then(|v| u64::from_str_radix(v.trim_start_matches("0x"), 16).ok())
    })
}

pub fn watch_qword_pub() -> Option<u64> {
    watch_qword()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `EATimer_Init`'s library tick: timer 1 counting the bus clock / 256 up to the compare
    /// value 9600, with its interrupt: 60 times a second of machine time, at every game rate.
    #[test]
    fn the_ea_timer_interrupts_at_60_hz() {
        let period = Time::from_bus_cycles(256) * 9600;
        assert_eq!(period, Time::from_hz(60));
        assert_eq!(period.cycles(), 4_915_200);
        let mut hw = Hw::new();
        let (mut ram, mut spr) = (vec![0u8; 0x100], vec![0u8; 0x100]);
        hw.now = Time::from_cycles(1000);
        hw.write32(0x1000_0800, 0, &mut ram, &mut spr);
        hw.write32(0x1000_0820, 9600, &mut ram, &mut spr);
        hw.write32(0x1000_0810, 2 | 0x180, &mut ram, &mut spr);
        assert_eq!(hw.next_timer_event(), Some(hw.now + period));
        hw.now += period;
        assert_eq!(hw.read32(0x1000_0800), 9600);
    }

    #[test]
    fn the_timer_clocks_are_the_machines() {
        let cycles = TIMER_TICK.map(Time::cycles);
        assert_eq!(cycles, [2, 32, 512, 18_743]);
    }
}
