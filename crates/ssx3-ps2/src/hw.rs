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

// Register bits the typed operations use.
const GIF_CTRL_RST: u32 = 1;
const GIF_CTRL_PSE: u32 = 8;
const GIF_MODE_M3R: u32 = 1;
const GIF_MODE_IMT: u32 = 4;
const CHCR_FROM_MEMORY: u32 = 1;
/// MOD 1: source chain.
const CHCR_CHAIN: u32 = 1 << 2;
const CHCR_STR: u32 = 0x100;
const D_CTRL_DMAE: u32 = 1;
/// The `D_CTRL` fields `sceDmaPutEnv` sets: RELE, MFD, STS and STD.
const D_CTRL_ENV: u32 = 0xfe;
/// Channels 0-4/8/9 and SIS, MEIS, BEIS (`sceDmaReset`'s `D_STAT` write).
const D_STAT_RESET: u32 = 0xff1f;
/// VIFn register offsets and bits.
const VIF_FBRST: u32 = 0x10;
const VIF_ERR: u32 = 0x20;
const VIF_FBRST_RST: u32 = 1;
const VIF_ERR_ME0: u32 = 2;
const VIF_ERR_ME1: u32 = 4;
/// `MSKPATH3 0` and three NOPs (`Dma_SendGifNormal`'s quadword at 0x44b430).
const VIF1_PATH3_UNMASK: Qword = 0x0600_0000;
/// `sceGsResetPath`'s packet at 0x451560: `STCYCL 4,4`, `STMASK 0`, `STMOD 0`, `MSKPATH3 0`,
/// `BASE 0`, `OFFSET 0`, `ITOP 0`.
const VIF1_RESET_CODES: [Qword; 2] = [
    0x0500_0000_0000_0000_2000_0000_0100_0404,
    0x0400_0000_0200_0000_0300_0000_0600_0000,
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
            0x1000_3000 => self.write_gif_ctrl(v),
            0x1000_3010 => self.write_gif_mode(v),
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
            0x1000_E010 => self.write_d_stat(v),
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

    /// `GIF_CTRL`: RST (bit 0) resets PATH3; PSE (bit 3) is kept.
    fn write_gif_ctrl(&mut self, v: u32) {
        self.gif_ctrl = v & GIF_CTRL_PSE;
        if v & GIF_CTRL_RST != 0 {
            self.gif_ctrl = 0;
            self.gs.path3_reset();
        }
    }

    /// `GIF_MODE`: M3R (bit 0) masks PATH3; IMT (bit 2) only shows in `GIF_STAT`.
    fn write_gif_mode(&mut self, v: u32) {
        self.gif_mode = v;
        self.gs.set_path3_mask_reg(v & GIF_MODE_M3R != 0);
    }

    /// `D_STAT`: low bits, write 1 clears the status; high bits, write 1 toggles the mask.
    fn write_d_stat(&mut self, v: u32) {
        let stat = self.d_stat & 0x3ff & !(v & 0x3ff);
        let mask = ((self.d_stat >> 16) ^ (v >> 16)) & 0x3ff;
        let other = self.d_stat & 0xE000_E000 & !(v & 0xE000);
        self.d_stat = stat | (mask << 16) | other;
        self.irq_dirty = true;
    }

    // ---------------------------------------------------------- typed operations
    //
    // What the game's libraries did with register write sequences ([`ssx3_ee_rt::Hardware`],
    // `machine::hardware`). Each does to the model exactly what its sequence did (the tests
    // below run the sequence on a second `Hw`); each DMA completes on return.

    /// `Dma_SendGifNormal`: `MSKPATH3 0` through the VIF1 FIFO, `GIF_MODE` = IMT (PATH3 not
    /// masked), then `qwc` qwords at `madr` (bit 31: scratchpad) by DMA channel 2 in normal mode.
    pub fn gif_send(&mut self, madr: u32, qwc: u32, ram: &mut [u8], spr: &mut [u8]) {
        self.vif1
            .write(&[VIF1_PATH3_UNMASK], &mut self.vu1, &mut self.gs);
        self.vif_irq();
        self.write_gif_mode(GIF_MODE_IMT);
        let gif = &mut self.ch[ch::GIF];
        gif.madr = madr;
        gif.qwc = qwc & 0xffff;
        gif.chcr = CHCR_STR | CHCR_FROM_MEMORY;
        self.dma_start(ch::GIF, ram, spr);
    }

    /// `Vu0_UploadMicrocodeA/B`: the source chain at `tadr` through VIF0 (DMA channel 0). VU0
    /// data memory must be lent to `self.vu0` for the call.
    pub fn vif0_chain(&mut self, tadr: u32, ram: &mut [u8], spr: &mut [u8]) {
        let vif0 = &mut self.ch[ch::VIF0];
        vif0.tadr = tadr;
        vif0.qwc = 0;
        vif0.chcr = CHCR_STR | CHCR_CHAIN;
        self.dma_start(ch::VIF0, ram, spr);
    }

    /// `sceGsResetPath`: VIF1 reset with its DMAtag-mismatch error masked, the VIF1 reset codes,
    /// then a GIF (PATH3) reset.
    pub fn reset_path(&mut self) {
        self.vif1.write_reg(VIF_FBRST, VIF_FBRST_RST);
        self.vif1.write_reg(VIF_ERR, VIF_ERR_ME0);
        self.vif1
            .write(&VIF1_RESET_CODES, &mut self.vu1, &mut self.gs);
        self.vif_irq();
        self.write_gif_ctrl(GIF_CTRL_RST);
    }

    /// `sceDevVif0Reset`: VIF0 reset with its DMAtag-mismatch and VIFcode errors masked.
    pub fn reset_vif0(&mut self) {
        self.vif0.write_reg(VIF_FBRST, VIF_FBRST_RST);
        self.vif0.write_reg(VIF_ERR, VIF_ERR_ME0 | VIF_ERR_ME1);
    }

    /// `sceDmaReset`: zero SADR, CHCR, TADR, MADR, ASR1 and ASR0 (not QWC) of each channel in
    /// `channels` (bit per channel), clear the end status of channels 0-4/8/9 and SIS/MEIS/BEIS,
    /// then mask what of those was unmasked, publish the all-zero DMA environment (the
    /// RELE/MFD/STS/STD fields of `D_CTRL`, `D_PCR`, `D_SQWC`, `D_RBOR`, `D_RBSR`: the game's
    /// tables give 0 for selector 0), and set DMAE when `enable`. Returns the old DMAE.
    pub fn dmac_reset(&mut self, channels: u32, enable: bool) -> u32 {
        let was = self.d_ctrl & D_CTRL_DMAE;
        for (i, chn) in self.ch.iter_mut().enumerate() {
            if channels & (1 << i) != 0 {
                *chn = Channel {
                    qwc: chn.qwc,
                    ..Channel::default()
                };
            }
        }
        self.write_d_stat(D_STAT_RESET);
        self.write_d_stat(self.d_stat & (D_STAT_RESET << 16));
        self.d_ctrl &= !D_CTRL_ENV;
        self.d_pcr = 0;
        self.d_sqwc = 0;
        self.d_rbor = 0;
        self.d_rbsr = 0;
        if enable {
            self.d_ctrl |= D_CTRL_DMAE;
        }
        was
    }

    /// Clear the pending end status of the DMAC `channels` (bit per channel); returns the bits
    /// that were set (nothing is written when none were).
    pub fn dmac_ack(&mut self, channels: u32) -> u32 {
        let set = self.d_stat & channels & 0x3ff;
        if set != 0 {
            self.write_d_stat(set);
        }
        set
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

    // The typed operations against the register write sequences the game made: the sequence on
    // one `Hw`, the operation on another, then every piece of model state they can touch.

    fn vif_state(v: &Vif) -> String {
        format!(
            "{:x?}",
            (
                (
                    v.stat, v.err, v.mark, v.cycle, v.mode, v.num, v.mask, v.code
                ),
                (v.itops, v.base, v.ofst, v.tops, v.itop, v.top, v.row, v.col),
                (
                    v.dbf,
                    v.path3_masked,
                    v.errors,
                    v.pending_words(),
                    v.stalled()
                ),
                (v.read_reg(0), v.commands),
            )
        )
    }

    fn snapshot(hw: &mut Hw) -> (String, Vec<u8>, Vec<u8>, Vec<u8>, Vec<u8>) {
        let csr = hw.gs.read_priv(0x1000);
        let siglblid = hw.gs.read_priv(0x1080);
        let regs = format!(
            "{:x?}",
            (
                (hw.i_stat, hw.i_mask, hw.ch),
                (
                    hw.d_ctrl, hw.d_stat, hw.d_pcr, hw.d_sqwc, hw.d_rbsr, hw.d_rbor
                ),
                (hw.d_enable, hw.gif_ctrl, hw.gif_mode, hw.irq_dirty),
                (hw.gs.gif_stat(), hw.gs.path3_pending(), csr, siglblid),
                vif_state(&hw.vif0),
                vif_state(&hw.vif1),
            )
        );
        (
            regs,
            hw.vu0.data.clone(),
            hw.vu0.code.clone(),
            hw.vu1.data.clone(),
            hw.vu1.code.clone(),
        )
    }

    fn memory() -> (Vec<u8>, Vec<u8>) {
        (vec![0u8; 0x1_0000], vec![0u8; 0x4000])
    }

    fn put_q(mem: &mut [u8], at: u32, q: Qword) {
        mem[at as usize..at as usize + 16].copy_from_slice(&q.to_le_bytes());
    }

    fn quad(w: [u32; 4]) -> Qword {
        w.iter()
            .enumerate()
            .fold(0, |q, (i, &x)| q | (x as Qword) << (32 * i))
    }

    /// A GIF packet: a tag (two A+D qwords, EOP) writing SIGNAL and FINISH.
    fn gif_packet(mem: &mut [u8], at: u32, id: u32) {
        let tag = 2 | 1 << 15 | 1u128 << 60 | 0xeu128 << 64;
        put_q(mem, at, tag);
        put_q(
            mem,
            at + 16,
            (0xffffu128 << 32 | id as u128) | 0x60u128 << 64,
        );
        put_q(mem, at + 32, 0x61u128 << 64);
    }

    /// Both machines start masked (`MSKPATH3 1`, `GIF_MODE` M3R) with a packet waiting.
    fn masked_path3(hw: &mut Hw, ram: &mut [u8], spr: &mut [u8]) {
        hw.write128(0x1000_5000, 0x0600_8000, ram, spr);
        hw.write32(0x1000_3010, 1, ram, spr);
        gif_packet(ram, 0x400, 0x1234);
        hw.write32(0x1000_a010, 0x400, ram, spr);
        hw.write32(0x1000_a020, 3, ram, spr);
        hw.write32(0x1000_a000, 0x101, ram, spr);
        hw.irq_dirty = false;
    }

    #[test]
    fn gif_send_is_dma_send_gif_normal() {
        for (madr, qwc) in [(0x200u32, 3u32), (0x8000_0100, 0xabcd_0003)] {
            let (mut ram, mut spr) = memory();
            gif_packet(&mut ram, 0x200, 0x5a5a);
            gif_packet(&mut spr, 0x100, 0xa5a5);
            let (mut old, mut new) = (Hw::new(), Hw::new());
            masked_path3(&mut old, &mut ram, &mut spr);
            masked_path3(&mut new, &mut ram, &mut spr);
            let (mut ram_new, mut spr_new) = (ram.clone(), spr.clone());

            old.write128(0x1000_5000, VIF1_PATH3_UNMASK, &mut ram, &mut spr);
            old.write32(0x1000_3010, 4, &mut ram, &mut spr);
            old.write32(0x1000_a010, madr, &mut ram, &mut spr);
            old.write32(0x1000_a020, qwc, &mut ram, &mut spr);
            old.write32(0x1000_a000, 0x101, &mut ram, &mut spr);

            new.gif_send(madr, qwc, &mut ram_new, &mut spr_new);
            assert_eq!(snapshot(&mut old), snapshot(&mut new), "madr {madr:#x}");
            assert_eq!((ram, spr), (ram_new, spr_new));
            assert_eq!(new.ch[ch::GIF].chcr & CHCR_STR, 0);
        }
    }

    #[test]
    fn vif0_chain_is_vu0_upload_microcode() {
        let (mut ram, mut spr) = memory();
        // cnt (two qwords): STCYCL 1,1, NOPs, UNPACK V4-32 of one qword to VU0 quadword 5;
        // then end.
        put_q(&mut ram, 0x100, 1 << 28 | 2);
        put_q(&mut ram, 0x110, quad([0x0100_0101, 0, 0, 0x6c01_0005]));
        put_q(
            &mut ram,
            0x120,
            quad([0x1111_1111, 0x2222_2222, 0x3333_3333, 0x4444_4444]),
        );
        put_q(&mut ram, 0x130, 7 << 28);
        let (mut old, mut new) = (Hw::new(), Hw::new());
        for hw in [&mut old, &mut new] {
            hw.ch[ch::VIF0].qwc = 9;
            hw.d_stat = 0x0001_0000;
        }
        let (mut ram_new, mut spr_new) = (ram.clone(), spr.clone());

        old.write32(0x1000_8030, 0x100, &mut ram, &mut spr);
        old.write32(0x1000_8020, 0, &mut ram, &mut spr);
        old.write32(0x1000_8000, 0x104, &mut ram, &mut spr);

        new.vif0_chain(0x100, &mut ram_new, &mut spr_new);
        assert_eq!(snapshot(&mut old), snapshot(&mut new));
        assert_eq!(&new.vu0.data[0x50..0x54], &0x1111_1111u32.to_le_bytes());
        assert_eq!(new.d_stat & 1, 1);
    }

    #[test]
    fn reset_path_is_sce_gs_reset_path() {
        let (mut ram, mut spr) = memory();
        let (mut old, mut new) = (Hw::new(), Hw::new());
        for hw in [&mut old, &mut new] {
            masked_path3(hw, &mut ram, &mut spr);
            // STCYCL 2,1, STMOD 1, BASE 0x20, OFFSET 0x40 and an UNPACK waiting for its data.
            let q = quad([0x0100_0102, 0x0500_0001, 0x0300_0020, 0x0200_0040]);
            hw.write128(0x1000_5000, q, &mut ram, &mut spr);
            hw.write128(
                0x1000_5000,
                quad([0, 0, 0, 0x6c04_0000]),
                &mut ram,
                &mut spr,
            );
            hw.write32(0x1000_3c20, 7, &mut ram, &mut spr);
            hw.gif_ctrl = 8;
            hw.irq_dirty = false;
        }
        assert!(old.vif1.pending_words() > 0);

        old.write32(0x1000_3c10, 1, &mut ram, &mut spr);
        old.write32(0x1000_3c20, 2, &mut ram, &mut spr);
        old.write128(0x1000_5000, VIF1_RESET_CODES[0], &mut ram, &mut spr);
        old.write128(0x1000_5000, VIF1_RESET_CODES[1], &mut ram, &mut spr);
        old.write32(0x1000_3000, 1, &mut ram, &mut spr);

        new.reset_path();
        assert_eq!(snapshot(&mut old), snapshot(&mut new));
        assert_eq!(
            (new.vif1.cycle, new.vif1.err, new.gs.path3_pending()),
            (0x404, 2, 0)
        );
    }

    #[test]
    fn reset_vif0_is_sce_dev_vif0_reset() {
        let (mut ram, mut spr) = memory();
        let (mut old, mut new) = (Hw::new(), Hw::new());
        for hw in [&mut old, &mut new] {
            let q = quad([0x0100_0102, 0x0500_0001, 0x0300_0020, 0x6c04_0000]);
            hw.write128(0x1000_4000, q, &mut ram, &mut spr);
            hw.write32(0x1000_3820, 1, &mut ram, &mut spr);
        }

        old.write32(0x1000_3810, 1, &mut ram, &mut spr);
        old.write32(0x1000_3820, 6, &mut ram, &mut spr);

        new.reset_vif0();
        assert_eq!(snapshot(&mut old), snapshot(&mut new));
        assert_eq!((new.vif0.err, new.vif0.pending_words()), (6, 0));
    }

    /// The register blocks `sceDmaReset` zeroes, in its order (the table at 0x451590 holds
    /// `CH_BASE`).
    const RESET_OFFSETS: [u32; 6] = [0x80, 0x0, 0x30, 0x10, 0x50, 0x40];

    fn busy_dmac(hw: &mut Hw) {
        for (i, chn) in hw.ch.iter_mut().enumerate() {
            let k = i as u32 + 1;
            *chn = Channel {
                chcr: 0x0105_0045 * k,
                madr: 0x1000 * k,
                qwc: 3 * k,
                tadr: 0x2000 * k,
                asr: [0x3000 * k, 0x4000 * k],
                sadr: 0x10 * k,
            };
        }
        hw.d_ctrl = 0x7ff;
        hw.d_stat = 0xe3ff_e3ff;
        hw.d_pcr = 0x1234_5678;
        hw.d_sqwc = 0x0101_0202;
        hw.d_rbor = 0x0010_0000;
        hw.d_rbsr = 0x0000_fff0;
    }

    #[test]
    fn dmac_reset_is_sce_dma_reset() {
        for (channels, enable, ctrl) in [
            (0x1f, true, 0x7ff),
            (0x1f, false, 0x7fe),
            (0x3ff, true, 0x100),
            (0, false, 0x701),
        ] {
            let (mut ram, mut spr) = memory();
            let (mut old, mut new) = (Hw::new(), Hw::new());
            for hw in [&mut old, &mut new] {
                busy_dmac(hw);
                hw.d_ctrl = ctrl;
            }

            let was_old = old.read32(0x1000_e000) & 1;
            for (i, base) in CH_BASE.iter().enumerate() {
                if channels & (1 << i) != 0 {
                    for off in RESET_OFFSETS {
                        old.write32(base + off, 0, &mut ram, &mut spr);
                    }
                }
            }
            old.write32(0x1000_e010, 0xff1f, &mut ram, &mut spr);
            let stat = old.read32(0x1000_e010);
            old.write32(0x1000_e010, stat & 0xff1f_0000, &mut ram, &mut spr);
            // sceDmaPutEnv of the zero environment: the STS, STD and MFD tables (0x497818,
            // 0x497828, 0x497838) give 0 for selector 0; RCYC 0 clears RELE.
            let ctrl = old.read32(0x1000_e000) & !0x30 & !0xc0 & !0xc & !0x2;
            old.write32(0x1000_e000, ctrl, &mut ram, &mut spr);
            for reg in [0x1000_e020, 0x1000_e030, 0x1000_e050, 0x1000_e040] {
                old.write32(reg, 0, &mut ram, &mut spr);
            }
            if enable {
                let ctrl = old.read32(0x1000_e000);
                old.write32(0x1000_e000, ctrl | 1, &mut ram, &mut spr);
            }

            let was_new = new.dmac_reset(channels, enable);
            assert_eq!(was_old, was_new, "channels {channels:#x}");
            assert_eq!(
                snapshot(&mut old),
                snapshot(&mut new),
                "channels {channels:#x}"
            );
        }
    }

    #[test]
    fn dmac_ack_is_the_sif0_status_ack() {
        for stat in [0u32, 0x20, 0x0020_0020, 0xe3ff_e3df, 0xe3ff_e3ff] {
            let (mut ram, mut spr) = memory();
            let (mut old, mut new) = (Hw::new(), Hw::new());
            for hw in [&mut old, &mut new] {
                hw.d_stat = stat;
            }

            let set_old = old.read32(0x1000_e010) & 0x20;
            if set_old != 0 {
                old.write32(0x1000_e010, 0x20, &mut ram, &mut spr);
            }

            let set_new = new.dmac_ack(0x20);
            assert_eq!(set_old, set_new, "D_STAT {stat:#x}");
            assert_eq!(snapshot(&mut old), snapshot(&mut new), "D_STAT {stat:#x}");
        }
    }
}
