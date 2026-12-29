//! libdma (`sceDma*`, `libdma_*`) and libipu (`sceIpu*`, `libipu_*`) as typed Rust
//! (`docs/plans/single-loop.md`, cluster n3).
//!
//! The channel registers, the DMAC registers and the IPU registers are hardware: they are read and
//! written through the bus in the order the old bodies used, except the DMAC reset and setup. What
//! each construct becomes:
//!
//! - `sceDmaReset`'s register writes (the channels in use zeroed, the end status acknowledged and
//!   masked, the all-zero environment, the enable bit) are one typed hardware call
//!   ([`Hardware::ResetDmac`]);
//! - `sceDmaPutEnv`'s `D_CTRL` field, `D_PCR`, `D_SQWC`, `D_RBOR` and `D_RBSR` writes are gone:
//!   nothing in the machine reads those settings (transfers complete when they start). The
//!   validation and the shadow copy the game can read stay;
//! - the register-level callees inside the unit (`libdma_PhysAddr`, `libdma_WaitChanIdle`,
//!   `libdma_WaitMadr`, `sceDmaPause`, `sceDmaPutEnv`, `libipu_SetFromChcr`, ...) are direct Rust
//!   calls; `DIntr`/`EIntr` (guest wrappers of the interrupt mask) and `scePrintf` stay `gcall`s;
//! - the scratch `sceDmaEnv` that `sceDmaReset` built on its stack is a [`DmaEnv`] value;
//! - the busy polls of the IPU (the IPU model has no clock: a busy IPU stays busy) are loops with a
//!   bound that halts with a message ([`SPINS`]); event delivery inside the loops is not
//!   reproduced (native code charges no cycles). The two DMA waits keep the old budget
//!   (`0x1000000` polls), the timeout message and the `sceDmaPause` that follows, and halt if the
//!   channel still reads busy after that.
//!
//! Not reproduced on purpose: cycle charges, stack frames, register garbage (the results of the
//! `void` functions), the DMAC environment registers `sceDmaPutEnv` wrote (above).
//! Integer arguments are taken as 32-bit values (the old bodies compared the 64-bit registers: a
//! non-canonical, not sign-extended argument would differ).

use crate::abi::{arg, ret, set_ret};
use crate::call::{Unwound, gcall};
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::{Cpu, Hardware};

type R<T> = Result<T, Unwound>;

const NO_ARGS: [u32; 0] = [];

// Guest functions that stay register-level.
const DINTR: u32 = 0x0042_c078;
const EINTR: u32 = 0x0042_c0c0;
const SCE_PRINTF: u32 = 0x0042_5c60;

// DMAC registers.
const D_CTRL: u32 = 0x1000_e000;
const D_ENABLER: u32 = 0x1000_f520;
const D_ENABLEW: u32 = 0x1000_f590;
/// `D_ENABLEW` bit: suspend every channel.
const CPND: u32 = 0x1_0000;

// Channel register offsets (`chan` is the channel's CHCR address).
const CHCR: u32 = 0x00;
const MADR: u32 = 0x10;
const QWC: u32 = 0x20;
const TADR: u32 = 0x30;
/// CHCR bit 8: the transfer runs.
const CHCR_STR: u32 = 0x100;
/// A MADR/TADR that reads all ones is left alone.
const NO_ADDR: u32 = 0xffff_ffff;

/// The channel table (`sceDmaGetChan` indexes it), the per-channel "in use" words `sceDmaReset`
/// scans, and the shadow copy of the last environment `sceDmaPutEnv` published.
const CHAN_TABLE: u32 = 0x0045_1590;
const CHAN_FLAGS: u32 = 0x0049_77f0;
const ENV_SHADOW: u32 = 0x0052_61d0;
const CHANNELS: u32 = 10;

/// How often a DMA wait polls before it prints its timeout message and pauses the channel.
const WAIT_BUDGET: u32 = 0x100_0000;
/// The timeout message of the two DMA waits.
const TIMEOUT_MSG: u32 = 0x0049_77d8;

// IPU registers and the channels around it.
const IPU_CMD: u32 = 0x1000_2000;
const IPU_CTRL: u32 = 0x1000_2010;
const IPU_BP: u32 = 0x1000_2020;
const IPU_IN_FIFO: u32 = 0x1000_7010;
/// fromIPU (channel 3) and toIPU (channel 4).
const D3_CHCR: u32 = 0x1000_b000;
const D3_MADR: u32 = 0x1000_b010;
const D3_QWC: u32 = 0x1000_b020;
const D4_CHCR: u32 = 0x1000_b400;
const D4_MADR: u32 = 0x1000_b410;
const D4_QWC: u32 = 0x1000_b420;
const D4_TADR: u32 = 0x1000_b430;
/// The IPU's quantisation and VQ tables, loaded by `sceIpuInit`.
const IPU_TABLE_IQ: u32 = 0x0045_3340;
const IPU_TABLE_VQ: u32 = 0x0045_3390;
/// How often an IPU poll reads the register before the wait halts.
const SPINS: u32 = 4096;

/// What the unit's `sceDmaEnv` holds (the 0x14 bytes at the argument of `sceDmaPutEnv`); the
/// fields are named by the register they feed.
#[derive(Default, Clone, Copy, Debug, PartialEq)]
pub struct DmaEnv {
    /// Selectors into the STS, STD and MFD tables (each below 10; `rcycle` below 7).
    pub sts: u8,
    pub std: u8,
    pub mfd: u8,
    pub rcycle: u8,
    /// `D_PCR` = `pcr_hi << 16 | pcr_lo`.
    pub pcr_hi: u16,
    pub pcr_lo: u16,
    /// `D_SQWC` = `sqwc_hi << 16 | sqwc_lo`.
    pub sqwc_lo: u16,
    pub sqwc_hi: u16,
    pub rbor: u32,
    pub rbsr: u32,
}

impl DmaEnv {
    /// The environment at `addr` in guest memory.
    pub fn read(c: &mut Cpu, addr: u32) -> DmaEnv {
        let at = |o: u32| addr.wrapping_add(o);
        DmaEnv {
            sts: c.lbu(at(0)) as u8,
            std: c.lbu(at(1)) as u8,
            mfd: c.lbu(at(2)) as u8,
            rcycle: c.lbu(at(3)) as u8,
            pcr_hi: c.lhu(at(4)) as u16,
            pcr_lo: c.lhu(at(6)) as u16,
            sqwc_lo: c.lhu(at(8)) as u16,
            sqwc_hi: c.lhu(at(0xa)) as u16,
            rbor: c.lw(at(0xc)) as u32,
            rbsr: c.lw(at(0x10)) as u32,
        }
    }

    /// The 0x14 bytes as they lie in memory.
    fn bytes(&self) -> [u8; 0x14] {
        let mut b = [0u8; 0x14];
        b[0] = self.sts;
        b[1] = self.std;
        b[2] = self.mfd;
        b[3] = self.rcycle;
        b[4..6].copy_from_slice(&self.pcr_hi.to_le_bytes());
        b[6..8].copy_from_slice(&self.pcr_lo.to_le_bytes());
        b[8..10].copy_from_slice(&self.sqwc_lo.to_le_bytes());
        b[10..12].copy_from_slice(&self.sqwc_hi.to_le_bytes());
        b[12..16].copy_from_slice(&self.rbor.to_le_bytes());
        b[16..20].copy_from_slice(&self.rbsr.to_le_bytes());
        b
    }
}

/// `u32 libdma_PhysAddr(void *p)` (0x3fdf28): scratchpad addresses (top nibble 7) become
/// `0x8000_0000 | (p & 0x0fff_ffff)` (bit 31 selects scratchpad memory for the DMAC); anything
/// else passes through.
pub fn libdma_phys_addr(p: u32) -> u32 {
    if p >> 28 == 7 {
        (p & 0x0fff_ffff) | 0x8000_0000
    } else {
        p
    }
}

/// Print the timeout message of a DMA wait.
fn timeout_message(c: &mut Cpu) -> R<()> {
    gcall(c, SCE_PRINTF, [TIMEOUT_MSG])?;
    Ok(())
}

/// Nothing can end the wait any more: halt with `what`.
fn stuck(c: &mut Cpu, what: &str) -> R<()> {
    let pc = c.pc;
    c.fatal(pc, what);
    Err(Unwound)
}

/// `void libdma_WaitChanIdle(void *chan)` (0x3fde30): wait until the start bit (0x100) of the
/// channel's CHCR clears. After `0x1000000` polls it prints the timeout message and calls
/// `sceDmaPause(chan)` (which clears the bit), then polls again.
pub fn libdma_wait_chan_idle(c: &mut Cpu, chan: u32) -> R<()> {
    if c.lw(chan) as u32 & CHCR_STR == 0 {
        return Ok(());
    }
    let mut left = WAIT_BUDGET.wrapping_sub(1) as i32;
    let mut paused = false;
    loop {
        if left < 0 {
            if paused {
                return stuck(
                    c,
                    "libdma_WaitChanIdle: the channel stays busy after sceDmaPause",
                );
            }
            paused = true;
            timeout_message(c)?;
            sce_dma_pause(c, chan)?;
        }
        let busy = c.lw(chan) as u32 & CHCR_STR != 0;
        left = left.wrapping_sub(1);
        if !busy {
            return Ok(());
        }
    }
}

/// `void libdma_WaitMadr(void *chan, u32 pos, int count)` (0x3fdea0): wait until the channel's
/// MADR (`chan+0x10`) is no longer below `pos`; `count` (0: `0x1000000`) polls, then the timeout
/// message and `sceDmaPause(chan)`.
pub fn libdma_wait_madr(c: &mut Cpu, chan: u32, pos: u32, count: u32) -> R<()> {
    let below = |c: &mut Cpu| (c.lw(chan.wrapping_add(MADR)) as u32) < pos;
    if !below(c) {
        return Ok(());
    }
    let budget = if count != 0 { count } else { WAIT_BUDGET };
    let mut left = budget.wrapping_sub(1) as i32;
    let mut paused = false;
    loop {
        if left < 0 {
            if paused {
                return stuck(
                    c,
                    "libdma_WaitMadr: MADR stays below the target after sceDmaPause",
                );
            }
            paused = true;
            timeout_message(c)?;
            sce_dma_pause(c, chan)?;
        }
        let waiting = below(c);
        left = left.wrapping_sub(1);
        if !waiting {
            return Ok(());
        }
    }
}

/// `void libdma_ZeroBytes(void *dst, int len)` (0x3fdf50): zero `len` bytes, one at a time.
pub fn libdma_zero_bytes(c: &mut Cpu, dst: u32, len: u32) {
    for i in 0..len {
        c.sb(dst.wrapping_add(i), 0);
    }
}

/// `void *sceDmaGetChan(int id)` (0x3fdf88): the register block of DMA channel `id` (a word of
/// the table at 0x451590), or NULL when `id >= 10`.
pub fn sce_dma_get_chan(c: &mut Cpu, id: u32) -> u32 {
    if id < CHANNELS {
        c.lw(CHAN_TABLE + 4 * id) as u32
    } else {
        0
    }
}

/// `int sceDmaPause(int chan)` (0x3fe5c8): with interrupts masked, suspend every DMAC channel
/// (`D_ENABLEW` gets bit 16 when `D_ENABLER` lacks it), clear the start bit of the channel's CHCR,
/// restore `D_ENABLEW` from the saved `D_ENABLER` value and unmask interrupts again when they
/// were on. Returns the old CHCR.
pub fn sce_dma_pause(c: &mut Cpu, chan: u32) -> R<u32> {
    let was_on = gcall(c, DINTR, [chan])?;
    let enable = c.lw(D_ENABLER) as u32;
    if enable & CPND == 0 {
        c.sw(D_ENABLEW, (enable | CPND) as u64);
    }
    // (The old body read `D_CTRL` here and handed it to `EIntr`, which ignores it.)
    let _ = c.lw(D_CTRL);
    let chcr = c.lw(chan) as u32;
    c.sw(chan, (chcr & !CHCR_STR) as u64);
    c.sw(D_ENABLEW, enable as u64);
    if was_on != 0 {
        gcall(c, EINTR, NO_ARGS)?;
    }
    Ok(chcr)
}

/// `int sceDmaPutEnv(const sceDmaEnv *env)` (0x3fe090): publish the environment at `env`
/// (see [`put_env`]). Returns 0, or -1..-4 for the first bad selector byte.
pub fn sce_dma_put_env(c: &mut Cpu, env: u32) -> i32 {
    let e = DmaEnv::read(c, env);
    put_env(c, &e)
}

/// Validate the four selector bytes of `e` (each below 10, the last below 7) and keep it as the
/// shadow copy at 0x5261d0. (The old body also published it to the DMAC: `D_CTRL`'s STS, STD,
/// MFD, RELE and cycle-steal fields from the lookup tables at 0x497818.., then `D_PCR`, `D_SQWC`,
/// `D_RBOR` and `D_RBSR`; nothing in the machine reads them.)
pub fn put_env(c: &mut Cpu, e: &DmaEnv) -> i32 {
    if e.sts >= 10 {
        return -1;
    }
    if e.std >= 10 {
        return -2;
    }
    if e.mfd >= 10 {
        return -3;
    }
    if e.rcycle >= 7 {
        return -4;
    }
    for (i, b) in e.bytes().into_iter().enumerate() {
        c.sb(ENV_SHADOW + i as u32, b as u64);
    }
    0
}

/// The channels the flag words at 0x4977f0 mark as in use, as a mask (bit `i`: channel `i`; the
/// game marks 0-4, 8 and 9).
fn channels_in_use(c: &mut Cpu) -> u32 {
    let mut mask = 0;
    for i in 0..CHANNELS {
        if c.lw(CHAN_FLAGS + 4 * i) != 0 {
            mask |= 1 << i;
        }
    }
    mask
}

/// `int sceDmaReset(int flag)` (0x3fdfb0): reset the DMAC ([`Hardware::ResetDmac`]: zero the
/// registers of every channel in use, acknowledge and mask the end status, publish the all-zero
/// environment, set the enable bit when `flag` is 1) and keep that environment as the shadow
/// copy. Returns the DMAC enable bit `D_CTRL` had.
///
/// (The old body reached each channel's registers through the channel table at 0x451590, which
/// holds the channels' register blocks in channel order; the hardware call takes the channel
/// numbers.)
pub fn sce_dma_reset(c: &mut Cpu, flag: u32) -> u32 {
    let channels = channels_in_use(c);
    let was = (c.hooks.hardware)(
        c,
        Hardware::ResetDmac {
            channels,
            enable: flag == 1,
        },
    );
    put_env(c, &DmaEnv::default());
    was
}

/// Program a channel (the common tail of `sceDmaSend*`/`sceDmaRecv*`): wait for it to idle, store
/// `phys` into the register `chan + reg` of `addr` unless that reads all ones, set QWC to `qwc`,
/// then `CHCR = (CHCR & keep) | set` (the CHCR value is read before QWC is written).
fn program(
    c: &mut Cpu,
    chan: u32,
    addr: Option<(u32, u32)>,
    qwc: u32,
    keep: u32,
    set: u32,
) -> R<()> {
    libdma_wait_chan_idle(c, chan)?;
    if let Some((reg, phys)) = addr {
        let at = chan.wrapping_add(reg);
        if c.lw(at) as u32 != NO_ADDR {
            c.sw(at, phys as u64);
        }
    }
    let chcr = c.lw(chan.wrapping_add(CHCR)) as u32;
    c.sw(chan.wrapping_add(QWC), qwc as u64);
    c.sw(chan.wrapping_add(CHCR), ((chcr & keep) | set) as u64);
    Ok(())
}

/// `void sceDmaSend(int chan, void *addr)` (0x3fe2b8): chain send from the tag at `addr`:
/// TADR, QWC 0, CHCR `(old & ~0xc) | 0x105`.
pub fn sce_dma_send(c: &mut Cpu, chan: u32, addr: u32) -> R<()> {
    let phys = libdma_phys_addr(addr);
    program(c, chan, Some((TADR, phys)), 0, !0xc, 0x105)
}

/// `void sceDmaSendN(int chan, void *addr, int size)` (0x3fe320): normal send: MADR, QWC `size`,
/// CHCR `(old & ~0xc) | 0x101`.
pub fn sce_dma_send_n(c: &mut Cpu, chan: u32, addr: u32, size: u32) -> R<()> {
    let phys = libdma_phys_addr(addr);
    program(c, chan, Some((MADR, phys)), size, !0xc, 0x101)
}

/// `void sceDmaSendI(int chan, void *addr, int size)` (0x3fe398): interrupting send: MADR, QWC
/// `size`, CHCR `(old & ~0xc) | 0x109`.
pub fn sce_dma_send_i(c: &mut Cpu, chan: u32, addr: u32, size: u32) -> R<()> {
    let phys = libdma_phys_addr(addr);
    program(c, chan, Some((MADR, phys)), size, !0xc, 0x109)
}

/// `void sceDmaRecv(int chan)` (0x3fe410): kick a receive with no new address: QWC 0, CHCR
/// `(old & ~0xd) | 0x104`.
pub fn sce_dma_recv(c: &mut Cpu, chan: u32) -> R<()> {
    program(c, chan, None, 0, !0xd, 0x104)
}

/// `void sceDmaRecvN(int chan, void *addr, int size)` (0x3fe458): normal receive: MADR, QWC
/// `size`, CHCR `(old & ~0xd) | 0x100`.
pub fn sce_dma_recv_n(c: &mut Cpu, chan: u32, addr: u32, size: u32) -> R<()> {
    let phys = libdma_phys_addr(addr);
    program(c, chan, Some((MADR, phys)), size, !0xd, 0x100)
}

/// `void sceDmaRecvI(int chan, void *addr, int size)` (0x3fe4d8): interrupting receive: MADR, QWC
/// `size`, CHCR `(old & ~0xd) | 0x108`.
pub fn sce_dma_recv_i(c: &mut Cpu, chan: u32, addr: u32, size: u32) -> R<()> {
    let phys = libdma_phys_addr(addr);
    program(c, chan, Some((MADR, phys)), size, !0xd, 0x108)
}

/// `int sceDmaSync(int chan, int mode)` (0x3fe558): mode 1 returns the channel's start bit at
/// once; any other mode waits for the channel to idle and returns 0.
pub fn sce_dma_sync(c: &mut Cpu, chan: u32, mode: u32) -> R<u32> {
    if mode == 1 {
        Ok((c.lw(chan) as u32 >> 8) & 1)
    } else {
        libdma_wait_chan_idle(c, chan)?;
        Ok(0)
    }
}

/// `int sceDmaWatch(int chan, int pos, int mode, int size)` (0x3fe590): mode 1 returns whether
/// the channel's MADR is below `pos`; any other mode waits for it (`size` polls, 0: the default)
/// and returns 0.
pub fn sce_dma_watch(c: &mut Cpu, chan: u32, pos: u32, mode: u32, size: u32) -> R<u32> {
    if mode == 1 {
        Ok(((c.lw(chan.wrapping_add(MADR)) as u32) < pos) as u32)
    } else {
        libdma_wait_madr(c, chan, pos, size)?;
        Ok(0)
    }
}

// ---------------------------------------------------------------------------
// libipu

/// Wait for the IPU to stop being busy (`IPU_CTRL` bit 31); halts if it never does.
fn wait_ipu_idle(c: &mut Cpu) -> R<()> {
    for _ in 0..SPINS {
        if (c.lw(IPU_CTRL) as u32 as i32) >= 0 {
            return Ok(());
        }
    }
    stuck(
        c,
        "libipu: the IPU stays busy (no event can clear it any more)",
    )
}

/// Write `value` to the DMA channel register `reg` with every DMAC channel suspended, interrupts
/// masked around it. `EIntr` follows when interrupts were on, or always with `eintr_always`.
fn write_suspended(c: &mut Cpu, reg: u32, value: u32, eintr_always: bool) -> R<()> {
    let was_on = gcall(c, DINTR, NO_ARGS)?;
    let enable = c.lw(D_ENABLER) as u32;
    c.sw(D_ENABLEW, (enable | CPND) as u64);
    c.sw(reg, value as u64);
    let enable = c.lw(D_ENABLER) as u32;
    c.sw(D_ENABLEW, (enable & !CPND) as u64);
    if eintr_always || was_on != 0 {
        gcall(c, EINTR, NO_ARGS)?;
    }
    Ok(())
}

/// `void libipu_InitToChcr(unsigned int chcr)` (0x4096a0): `toIPU CHCR = chcr` with the channels
/// suspended, then `EIntr` unconditionally.
pub fn libipu_init_to_chcr(c: &mut Cpu, chcr: u32) -> R<()> {
    write_suspended(c, D4_CHCR, chcr, true)
}

/// `void libipu_SetFromChcr(unsigned int chcr)` (0x409310): `fromIPU CHCR = chcr` with the
/// channels suspended; `EIntr` when `DIntr` found interrupts on.
pub fn libipu_set_from_chcr(c: &mut Cpu, chcr: u32) -> R<()> {
    write_suspended(c, D3_CHCR, chcr, false)
}

/// `void libipu_SetToChcr(unsigned int chcr)` (0x409388): `toIPU CHCR = chcr` with the channels
/// suspended; `EIntr` when `DIntr` found interrupts on.
pub fn libipu_set_to_chcr(c: &mut Cpu, chcr: u32) -> R<()> {
    write_suspended(c, D4_CHCR, chcr, false)
}

/// Queue the quadwords at `at + 16 * off` (for each `off`, in this order) into the IPU's input
/// FIFO.
fn feed(c: &mut Cpu, at: u32, offsets: &[u32]) {
    for off in offsets {
        let q = c.bus.read128(at.wrapping_add(16 * off));
        c.bus.write128(IPU_IN_FIFO, q);
    }
}

/// Issue an IPU command and wait for it.
fn ipu_command(c: &mut Cpu, cmd: u32) -> R<()> {
    c.sw(IPU_CMD, cmd as u64);
    wait_ipu_idle(c)
}

/// `void sceIpuInit(void)` (0x409708): stop the toIPU channel, reset the IPU (`IPU_CTRL` RST,
/// then a zero command), load the quantisation matrices (SETIQ intra `0x50000000`, non-intra
/// `0x58000000`: the eight quadwords the old body queued, the last four being the same one), the
/// VQ colour table (SETVQ `0x60000000`) and the thresholds (SETTH `0x90000000`), and reset again.
pub fn sce_ipu_init(c: &mut Cpu) -> R<()> {
    libipu_init_to_chcr(c, 1)?;
    c.sw(IPU_CTRL, 0x4000_0000);
    wait_ipu_idle(c)?;
    ipu_command(c, 0)?;
    feed(c, IPU_TABLE_IQ, &[0, 1, 2, 3, 4, 4, 4, 4]);
    ipu_command(c, 0x5000_0000)?;
    ipu_command(c, 0x5800_0000)?;
    feed(c, IPU_TABLE_VQ, &[0, 1]);
    ipu_command(c, 0x6000_0000)?;
    ipu_command(c, 0x9000_0000)?;
    c.sw(IPU_CTRL, 0x4000_0000);
    wait_ipu_idle(c)?;
    ipu_command(c, 0)?;
    Ok(())
}

/// `void sceIpuRestartDMA(void *params)` (0x4094e8): restart the IPU DMA from the parameter
/// block `params` (words: +0 and +8 the two counters the resume point is computed from, +4 the
/// to-channel TADR, +0xc its CHCR, +0x10 and +0x14 the from-channel address and size, +0x18 its
/// CHCR, +0x1c the command word: bits 0-6 the IPU command, 8-11 and 16-17 the quadwords already
/// consumed). Re-arms the from-channel when its address and size are set, waits for the IPU,
/// issues the command, and re-arms the to-channel when anything is left.
pub fn sce_ipu_restart_dma(c: &mut Cpu, params: u32) -> R<()> {
    let at = |o: u32| params.wrapping_add(o);
    let word = c.lw(at(0x1c)) as u32;
    let base = c.lw(at(8)) as u32;
    let consumed = ((word >> 16) & 3).wrapping_add((word >> 8) & 0xf);
    let command = word & 0x7f;
    let count = c.lw(at(0)) as u32;
    let from_addr = c.lw(at(0x10)) as u32;
    let to_qwc = base.wrapping_add(consumed);
    let to_addr = count.wrapping_sub(consumed << 4);
    if from_addr != 0 && c.lw(at(0x14)) as u32 != 0 {
        c.sw(D3_MADR, from_addr as u64);
        let size = c.lw(at(0x14)) as u32;
        c.sw(D3_QWC, size as u64);
        let chcr = c.lw(at(0x18)) as u32;
        libipu_set_from_chcr(c, chcr | 0x100)?;
    }
    wait_ipu_idle(c)?;
    c.sw(IPU_CMD, command as u64);
    wait_ipu_idle(c)?;
    if to_addr != 0 && to_qwc != 0 {
        c.sw(D4_MADR, to_addr as u64);
        let tadr = c.lw(at(4)) as u32;
        c.sw(D4_TADR, tadr as u64);
        c.sw(D4_QWC, to_qwc as u64);
        let chcr = c.lw(at(0xc)) as u32;
        libipu_set_to_chcr(c, chcr | 0x100)?;
    }
    Ok(())
}

/// `void sceIpuStopDMA(void *dump)` (0x409400): stop the toIPU channel, dump its MADR, TADR, QWC
/// and CHCR to `dump[0..4]`, wait until the IPU's output FIFO has drained (`IPU_CTRL` bits 4-7),
/// stop the fromIPU channel and dump its MADR, QWC and CHCR, `IPU_BP` and `IPU_CTRL` to
/// `dump[4..9]`.
pub fn sce_ipu_stop_dma(c: &mut Cpu, dump: u32) -> R<()> {
    libipu_set_to_chcr(c, 1)?;
    for (i, reg) in [D4_MADR, D4_TADR, D4_QWC, D4_CHCR].into_iter().enumerate() {
        let v = c.lw(reg) as u32;
        c.sw(dump.wrapping_add(4 * i as u32), v as u64);
    }
    let mut drained = false;
    for _ in 0..SPINS {
        if c.lw(IPU_CTRL) as u32 & 0xf0 == 0 {
            drained = true;
            break;
        }
    }
    if !drained {
        return stuck(c, "sceIpuStopDMA: the IPU output never drains");
    }
    libipu_set_from_chcr(c, 0)?;
    for (i, reg) in [D3_MADR, D3_QWC, D3_CHCR, IPU_BP, IPU_CTRL]
        .into_iter()
        .enumerate()
    {
        let v = c.lw(reg) as u32;
        c.sw(dump.wrapping_add(0x10 + 4 * i as u32), v as u64);
    }
    Ok(())
}

/// `int sceIpuSync(int mode)` (0x409638): mode 0 waits for the IPU and returns 0; mode 1 returns
/// the busy bit (`IPU_CTRL` bit 31); anything else returns 0.
pub fn sce_ipu_sync(c: &mut Cpu, mode: u32) -> R<u32> {
    match mode {
        0 => {
            wait_ipu_idle(c)?;
            Ok(0)
        }
        1 => Ok(c.lw(IPU_CTRL) as u32 >> 31),
        _ => Ok(0),
    }
}

// ---------------------------------------------------------------------------
// Register adapters.

/// Leave with `r` as the result, returning to `ra`; nothing when a callee unwound.
fn done(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        ret(c);
    }
}

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    done(c, ra, r.map(|()| 0));
}

fn a_phys_addr(c: &mut Cpu) {
    let v = libdma_phys_addr(arg(c, 0));
    set_ret(c, v);
    ret(c);
}

fn a_wait_chan_idle(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let a0 = arg(c, 0);
    let r = libdma_wait_chan_idle(c, a0);
    done_void(c, ra, r);
}

fn a_wait_madr(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (chan, pos, count) = (arg(c, 0), arg(c, 1), arg(c, 2));
    let r = libdma_wait_madr(c, chan, pos, count);
    done_void(c, ra, r);
}

fn a_zero_bytes(c: &mut Cpu) {
    let (dst, len) = (arg(c, 0), arg(c, 1));
    libdma_zero_bytes(c, dst, len);
    ret(c);
}

fn a_get_chan(c: &mut Cpu) {
    let a0 = arg(c, 0);
    let v = sce_dma_get_chan(c, a0);
    set_ret(c, v);
    ret(c);
}

fn a_reset(c: &mut Cpu) {
    let a0 = arg(c, 0);
    let v = sce_dma_reset(c, a0);
    set_ret(c, v);
    ret(c);
}

fn a_put_env(c: &mut Cpu) {
    let a0 = arg(c, 0);
    let v = sce_dma_put_env(c, a0);
    set_ret(c, v as u32);
    ret(c);
}

fn a_send(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (chan, addr) = (arg(c, 0), arg(c, 1));
    let r = sce_dma_send(c, chan, addr);
    done_void(c, ra, r);
}

fn a_send_n(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (chan, addr, size) = (arg(c, 0), arg(c, 1), arg(c, 2));
    let r = sce_dma_send_n(c, chan, addr, size);
    done_void(c, ra, r);
}

fn a_send_i(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (chan, addr, size) = (arg(c, 0), arg(c, 1), arg(c, 2));
    let r = sce_dma_send_i(c, chan, addr, size);
    done_void(c, ra, r);
}

fn a_recv(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let a0 = arg(c, 0);
    let r = sce_dma_recv(c, a0);
    done_void(c, ra, r);
}

fn a_recv_n(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (chan, addr, size) = (arg(c, 0), arg(c, 1), arg(c, 2));
    let r = sce_dma_recv_n(c, chan, addr, size);
    done_void(c, ra, r);
}

fn a_recv_i(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (chan, addr, size) = (arg(c, 0), arg(c, 1), arg(c, 2));
    let r = sce_dma_recv_i(c, chan, addr, size);
    done_void(c, ra, r);
}

fn a_sync(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (chan, mode) = (arg(c, 0), arg(c, 1));
    let r = sce_dma_sync(c, chan, mode);
    done(c, ra, r);
}

fn a_watch(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (chan, pos, mode, size) = (arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3));
    let r = sce_dma_watch(c, chan, pos, mode, size);
    done(c, ra, r);
}

fn a_pause(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let a0 = arg(c, 0);
    let r = sce_dma_pause(c, a0);
    done(c, ra, r);
}

fn a_set_from_chcr(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let a0 = arg(c, 0);
    let r = libipu_set_from_chcr(c, a0);
    done_void(c, ra, r);
}

fn a_set_to_chcr(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let a0 = arg(c, 0);
    let r = libipu_set_to_chcr(c, a0);
    done_void(c, ra, r);
}

fn a_stop_dma(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let a0 = arg(c, 0);
    let r = sce_ipu_stop_dma(c, a0);
    done_void(c, ra, r);
}

fn a_restart_dma(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let a0 = arg(c, 0);
    let r = sce_ipu_restart_dma(c, a0);
    done_void(c, ra, r);
}

fn a_ipu_sync(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let a0 = arg(c, 0);
    let r = sce_ipu_sync(c, a0);
    done(c, ra, r);
}

fn a_init_to_chcr(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let a0 = arg(c, 0);
    let r = libipu_init_to_chcr(c, a0);
    done_void(c, ra, r);
}

fn a_ipu_init(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = sce_ipu_init(c);
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, register adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x003f_de30, a_wait_chan_idle, "libdma_WaitChanIdle"),
    (0x003f_dea0, a_wait_madr, "libdma_WaitMadr"),
    (0x003f_df28, a_phys_addr, "libdma_PhysAddr"),
    (0x003f_df50, a_zero_bytes, "libdma_ZeroBytes"),
    (0x003f_df88, a_get_chan, "sceDmaGetChan"),
    (0x003f_dfb0, a_reset, "sceDmaReset"),
    (0x003f_e090, a_put_env, "sceDmaPutEnv"),
    (0x003f_e2b8, a_send, "sceDmaSend"),
    (0x003f_e320, a_send_n, "sceDmaSendN"),
    (0x003f_e398, a_send_i, "sceDmaSendI"),
    (0x003f_e410, a_recv, "sceDmaRecv"),
    (0x003f_e458, a_recv_n, "sceDmaRecvN"),
    (0x003f_e4d8, a_recv_i, "sceDmaRecvI"),
    (0x003f_e558, a_sync, "sceDmaSync"),
    (0x003f_e590, a_watch, "sceDmaWatch"),
    (0x003f_e5c8, a_pause, "sceDmaPause"),
    (0x0040_9310, a_set_from_chcr, "libipu_SetFromChcr"),
    (0x0040_9388, a_set_to_chcr, "libipu_SetToChcr"),
    (0x0040_9400, a_stop_dma, "sceIpuStopDMA"),
    (0x0040_94e8, a_restart_dma, "sceIpuRestartDMA"),
    (0x0040_9638, a_ipu_sync, "sceIpuSync"),
    (0x0040_96a0, a_init_to_chcr, "libipu_InitToChcr"),
    (0x0040_9708, a_ipu_init, "sceIpuInit"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, Map, boundary_mapped, kernel_map};
    use crate::difftest::{DATA, Rng, fill};
    use ssx3_ee::s15 as g;
    use ssx3_ee_rt::cpu::sx;
    use ssx3_ps2::platform::machine_of;

    const DMA_CHAN: u32 = DATA + 0x800;
    const ZERO_BUF: u32 = DATA + 0x400;
    const ENV_BUF: u32 = DATA + 0x1000;
    /// The `ResetDmac` the `reset` fixture expects: the channel mask and the enable flag.
    const RESET_WANT: u32 = DATA + 0x2000;
    /// The channel table as the game holds it (the register block of each channel, in channel
    /// order): what the old `sceDmaReset` reached the channels through.
    const GAME_CHAN_TABLE: [u32; 10] = [
        0x1000_8000,
        0x1000_9000,
        0x1000_a000,
        0x1000_b000,
        0x1000_b400,
        0x1000_c000,
        0x1000_c400,
        0x1000_c800,
        0x1000_d000,
        0x1000_d400,
    ];
    /// The channels the game marks as in use (the flag words at 0x4977f0).
    const GAME_CHANNELS: u32 = 0x31f;
    /// The fake `scePrintf`: gate, call counter, and a word it sets (address, value).
    const PRINTF_GATE: u32 = DATA + 0x3000;
    const PRINTF_COUNT: u32 = DATA + 0x3004;
    const PRINTF_SET_AT: u32 = DATA + 0x3008;
    const PRINTF_SET_TO: u32 = DATA + 0x300c;
    const PRINTF_MAGIC: u32 = 0x5052_4e54;
    /// IPU fixtures.
    const DUMP: u32 = DATA + 0x5000;
    const PARAMS: u32 = DATA + 0x6000;
    /// What the observed wrappers record after the run (result, DMAC and IPU state).
    const OBS: u32 = DATA + 0x7000;

    /// The generated twins and their typed adapters are compared through these wrappers: after the
    /// run, `v0` (when the function returns something) and the DMAC, IPU and channel state are
    /// written to RAM, where the boundary oracle compares them.
    fn observe(c: &mut Cpu, v0: bool) {
        if v0 {
            let v = c.g[V0][0] as u32;
            c.bus.write32(OBS, v);
        }
        let (dmac, cmds) = {
            let h = &machine_of(&mut c.bus.plat).hw;
            (
                [
                    h.d_ctrl, h.d_stat, h.d_pcr, h.d_sqwc, h.d_rbsr, h.d_rbor, h.d_enable,
                ],
                h.ipu.stats.commands,
            )
        };
        for (i, r) in dmac.into_iter().enumerate() {
            c.bus.write32(OBS + 4 + 4 * i as u32, r);
        }
        for (i, n) in cmds.into_iter().enumerate() {
            c.bus.write32(OBS + 0x30 + 4 * i as u32, n as u32);
        }
        for (i, reg) in [
            IPU_CTRL, IPU_BP, D3_CHCR, D3_MADR, D3_QWC, D4_CHCR, D4_MADR, D4_QWC, D4_TADR,
        ]
        .into_iter()
        .enumerate()
        {
            let v = c.lw(reg) as u32;
            c.bus.write32(OBS + 0x80 + 4 * i as u32, v);
        }
    }

    macro_rules! observed {
        ($old:ident, $new:ident, $gen:path, $adapter:path, $v0:expr) => {
            fn $old(c: &mut Cpu) {
                $gen(c);
                observe(c, $v0);
            }
            fn $new(c: &mut Cpu) {
                $adapter(c);
                observe(c, $v0);
            }
        };
    }

    observed!(o_phys, n_phys, g::f_003fdf28__generated, a_phys_addr, true);
    observed!(
        o_wait_idle,
        n_wait_idle,
        g::f_003fde30__generated,
        a_wait_chan_idle,
        false
    );
    observed!(
        o_wait_madr,
        n_wait_madr,
        g::f_003fdea0__generated,
        a_wait_madr,
        false
    );
    observed!(
        o_zero,
        n_zero,
        g::f_003fdf50__generated,
        a_zero_bytes,
        false
    );
    observed!(
        o_get_chan,
        n_get_chan,
        g::f_003fdf88__generated,
        a_get_chan,
        true
    );
    /// `sceDmaReset`'s observation: the result, every channel's registers, `D_STAT` and the
    /// enable bit of `D_CTRL` (its other fields and the environment registers are no longer
    /// written, see [`put_env`]).
    fn observe_reset(c: &mut Cpu) {
        let mut w = vec![c.g[V0][0] as u32];
        let h = &machine_of(&mut c.bus.plat).hw;
        for ch in &h.ch {
            w.extend([
                ch.chcr, ch.madr, ch.qwc, ch.tadr, ch.asr[0], ch.asr[1], ch.sadr,
            ]);
        }
        w.extend([h.d_stat, h.d_ctrl & 1]);
        for (i, x) in w.into_iter().enumerate() {
            c.bus.write32(OBS + 4 * i as u32, x);
        }
    }

    fn o_reset(c: &mut Cpu) {
        g::f_003fdfb0__generated(c);
        observe_reset(c);
    }

    /// The typed side, with its one hardware call checked against the fixture's [`RESET_WANT`].
    fn n_reset(c: &mut Cpu) {
        let want = Hardware::ResetDmac {
            channels: c.bus.read32(RESET_WANT),
            enable: c.bus.read32(RESET_WANT + 4) != 0,
        };
        fakes::record_hardware(c);
        a_reset(c);
        assert_eq!(fakes::take_hardware(), [want]);
        observe_reset(c);
    }

    /// `sceDmaPutEnv`'s observation: only the result (the shadow copy is in RAM; the DMAC
    /// registers are no longer written).
    fn o_put_env(c: &mut Cpu) {
        g::f_003fe090__generated(c);
        let v = c.g[V0][0] as u32;
        c.bus.write32(OBS, v);
    }
    fn n_put_env(c: &mut Cpu) {
        a_put_env(c);
        let v = c.g[V0][0] as u32;
        c.bus.write32(OBS, v);
    }
    observed!(o_send, n_send, g::f_003fe2b8__generated, a_send, false);
    observed!(
        o_send_n,
        n_send_n,
        g::f_003fe320__generated,
        a_send_n,
        false
    );
    observed!(
        o_send_i,
        n_send_i,
        g::f_003fe398__generated,
        a_send_i,
        false
    );
    observed!(o_recv, n_recv, g::f_003fe410__generated, a_recv, false);
    observed!(
        o_recv_n,
        n_recv_n,
        g::f_003fe458__generated,
        a_recv_n,
        false
    );
    observed!(
        o_recv_i,
        n_recv_i,
        g::f_003fe4d8__generated,
        a_recv_i,
        false
    );
    observed!(o_sync, n_sync, g::f_003fe558__generated, a_sync, true);
    observed!(o_watch, n_watch, g::f_003fe590__generated, a_watch, true);
    observed!(o_pause, n_pause, g::f_003fe5c8__generated, a_pause, true);
    observed!(
        o_set_from,
        n_set_from,
        g::f_00409310__generated,
        a_set_from_chcr,
        false
    );
    observed!(
        o_set_to,
        n_set_to,
        g::f_00409388__generated,
        a_set_to_chcr,
        false
    );
    observed!(o_stop, n_stop, g::f_00409400__generated, a_stop_dma, false);
    observed!(
        o_restart,
        n_restart,
        g::f_004094e8__generated,
        a_restart_dma,
        false
    );
    observed!(
        o_ipu_sync,
        n_ipu_sync,
        g::f_00409638__generated,
        a_ipu_sync,
        true
    );
    observed!(
        o_init_to,
        n_init_to,
        g::f_004096a0__generated,
        a_init_to_chcr,
        false
    );
    observed!(
        o_ipu_init,
        n_ipu_init,
        g::f_00409708__generated,
        a_ipu_init,
        false
    );

    /// The old body's calls as the typed side makes them: the unit's own functions are direct
    /// Rust calls now (not compared), the kernel map for the rest.
    fn map(c: &mut Cpu, r: &[u64; 7]) -> Map {
        match r[0] as u32 {
            0x003f_de30 | 0x003f_dea0 | 0x003f_df28 | 0x003f_df50 | 0x003f_e090 | 0x003f_e5c8
            | 0x0040_9310 | 0x0040_9388 | 0x0040_96a0 => Map::Drop(0),
            _ => kernel_map(c, r),
        }
    }

    /// Machine with the entry `pc` and `Status.EIE` set from `eie` (steers `DIntr`/`EIntr`).
    fn setup(c: &mut Cpu, seed: u32, salt: u64, entry: u32, eie: bool) -> Rng {
        let r = fakes::machine(c, seed, salt, 0);
        c.pc = entry;
        if eie {
            c.cop0[12] |= 0x1_0000;
        } else {
            c.cop0[12] &= !0x1_0000;
        }
        r
    }

    fn run(old: fn(&mut Cpu), new: fn(&mut Cpu), seeds: u32, setup: &dyn Fn(&mut Cpu, u32)) {
        boundary_mapped(old, new, seeds, setup, map, &[]);
    }

    /// The fake `scePrintf`: while its gate is set it counts the call and stores one word (the
    /// fixture's way to end a wait: MADR reaching its target), else the real function.
    fn fake_printf(c: &mut Cpu) {
        if c.bus.read32(PRINTF_GATE) != PRINTF_MAGIC {
            return fakes::fall_back(c, fakes::prev_cell(fake_printf), g::f_00425c60__generated);
        }
        let n = c.bus.read32(PRINTF_COUNT);
        c.bus.write32(PRINTF_COUNT, n + 1);
        let at = c.bus.read32(PRINTF_SET_AT);
        if at != 0 {
            let v = c.bus.read32(PRINTF_SET_TO);
            c.bus.write32(at, v);
        }
        c.g[V0][0] = 0;
        ret(c);
    }

    fn hook_printf(c: &mut Cpu, set_at: u32, set_to: u32) {
        fakes::hook(
            std::ptr::addr_of_mut!(g::OVERRIDE_00425C60),
            fake_printf,
            fakes::prev_cell(fake_printf),
        );
        c.bus.write32(PRINTF_GATE, PRINTF_MAGIC);
        c.bus.write32(PRINTF_COUNT, 0);
        c.bus.write32(PRINTF_SET_AT, set_at);
        c.bus.write32(PRINTF_SET_TO, set_to);
    }

    fn random_dmac(c: &mut Cpu, r: &mut Rng) {
        let h = &mut machine_of(&mut c.bus.plat).hw;
        for reg in [
            &mut h.d_ctrl,
            &mut h.d_stat,
            &mut h.d_pcr,
            &mut h.d_sqwc,
            &mut h.d_rbsr,
            &mut h.d_rbor,
        ] {
            *reg = r.next_u32();
        }
    }

    /// Branches: the scratchpad fold (top nibble 7: always the fold, any low bits) and the
    /// pass-through (other nibbles, including 0x8 and 0xf).
    #[test]
    fn phys_addr() {
        run(o_phys, n_phys, 64, &|c, seed| {
            let mut r = setup(c, seed, 0x3f_df28, 0x003f_df28, false);
            let top = [7u32, 7, 0, 8, 0xf, 1][seed as usize % 6];
            c.g[A0][0] = sx(top << 28 | (r.next_u32() & 0x0fff_ffff));
        });
    }

    /// Branches: the channel is idle at the first poll (the whole function). Not reached by the
    /// oracle: the busy wait and the timeout (they need time to pass; see
    /// `wait_chan_idle_timeout`).
    #[test]
    fn wait_chan_idle() {
        run(o_wait_idle, n_wait_idle, 32, &|c, seed| {
            let mut r = setup(c, seed, 0x3f_de30, 0x003f_de30, seed % 2 == 0);
            c.g[A0][0] = DMA_CHAN as u64;
            c.bus.write32(DMA_CHAN, r.next_u32() & !CHCR_STR);
        });
    }

    /// The timeout arm, typed only (the old body needs 0x1000000 polls): the channel stays busy,
    /// the message prints once, `sceDmaPause` clears the start bit and the wait ends.
    #[test]
    fn wait_chan_idle_timeout() {
        let mut c = crate::difftest::fresh();
        let mut r = fakes::machine(&mut c, 3, 0x3f_de31, 0);
        hook_printf(&mut c, 0, 0);
        c.bus.write32(DMA_CHAN, r.next_u32() | CHCR_STR);
        c.g[A0][0] = DMA_CHAN as u64;
        c.g[RA][0] = 0x1234_5670;
        a_wait_chan_idle(&mut c);
        assert_eq!(c.pc, 0x1234_5670);
        assert_eq!(c.bus.read32(PRINTF_COUNT), 1);
        assert_eq!(c.bus.read32(DMA_CHAN) & CHCR_STR, 0);
    }

    /// Branches: MADR already at or past `pos` (default and explicit budget), nothing else.
    #[test]
    fn wait_madr() {
        run(o_wait_madr, n_wait_madr, 64, &|c, seed| {
            let mut r = setup(c, seed, 0x3f_dea0, 0x003f_dea0, seed % 2 == 0);
            c.g[A0][0] = DMA_CHAN as u64;
            let pos = 1 + seed % 5;
            c.g[A1][0] = pos as u64;
            c.g[A2][0] = if seed % 3 == 0 {
                0
            } else {
                r.next_u32() as u64
            };
            let madr = if seed / 2 % 2 == 0 { 0xffff_ffff } else { pos };
            c.bus.write32(DMA_CHAN + MADR, madr);
        });
    }

    /// The timeout arm: MADR below `pos`, a budget of 1-4 polls; the message prints (the fake
    /// `scePrintf` moves MADR to `pos`), the channel is paused, the wait ends. Both pause legs
    /// (`D_ENABLER` bit 16 set and clear, interrupts on and off) run.
    #[test]
    fn wait_madr_timeout() {
        run(o_wait_madr, n_wait_madr, 64, &|c, seed| {
            let mut r = setup(c, seed, 0x3f_dea1, 0x003f_dea0, seed % 2 == 0);
            let pos = 0x0010_0000 + 0x10 * (seed % 7);
            c.g[A0][0] = DMA_CHAN as u64;
            c.g[A1][0] = pos as u64;
            c.g[A2][0] = (1 + seed % 4) as u64;
            c.bus.write32(DMA_CHAN, r.next_u32() | CHCR_STR);
            c.bus
                .write32(DMA_CHAN + MADR, pos - 0x10 * (1 + seed / 7 % 3));
            let m = machine_of(&mut c.bus.plat);
            if seed / 2 % 2 == 0 {
                m.hw.d_enable |= CPND;
            } else {
                m.hw.d_enable &= !CPND;
            }
            hook_printf(c, DMA_CHAN + MADR, pos);
        });
    }

    /// Branches: length 0 (nothing written) and 1-64 (exactly `len` bytes zeroed, at an odd
    /// address too).
    #[test]
    fn zero_bytes() {
        run(o_zero, n_zero, 130, &|c, seed| {
            setup(c, seed, 0x3f_df50, 0x003f_df50, false);
            c.g[A0][0] = (ZERO_BUF + seed / 65) as u64;
            c.g[A1][0] = (seed % 65) as u64;
            for i in 0..80 {
                c.bus.write8(ZERO_BUF + i, (i as u8).wrapping_add(1));
            }
        });
    }

    /// Branches: ids 0-9 (the table word) and 10, 11, 0x7fffffff, -1, -0x8000_0000 (NULL).
    #[test]
    fn get_chan() {
        run(o_get_chan, n_get_chan, 40, &|c, seed| {
            let mut r = setup(c, seed, 0x3f_df88, 0x003f_df88, false);
            for i in 0..10 {
                c.bus.write32(CHAN_TABLE + 4 * i, r.next_u32());
            }
            let ids = [
                0u32,
                1,
                5,
                9,
                10,
                11,
                0x7fff_ffff,
                0xffff_ffff,
                0x8000_0000,
                8,
            ];
            c.g[A0][0] = sx(ids[seed as usize % 10]);
        });
    }

    /// Branches: the stall bit of `D_ENABLER` set (no write) and clear (write), interrupts on
    /// (`EIntr`) and off, random CHCR with the start bit set and clear. The DMAC registers and
    /// the result (the old CHCR) are compared.
    #[test]
    fn pause() {
        run(o_pause, n_pause, 64, &|c, seed| {
            let mut r = setup(c, seed, 0x3f_e5c8, 0x003f_e5c8, seed % 2 == 0);
            c.g[A0][0] = DMA_CHAN as u64;
            c.bus.write32(DMA_CHAN, r.next_u32());
            let m = machine_of(&mut c.bus.plat);
            m.hw.d_ctrl = r.next_u32();
            if seed / 2 % 2 == 0 {
                m.hw.d_enable |= CPND;
            } else {
                m.hw.d_enable &= !CPND;
            }
        });
    }

    /// Branches: each selector byte rejected in turn (-1 to -4, with values at and above the
    /// limit), and the accepted environment with `rcycle` 0 and 1-6. The result and the shadow
    /// copy are compared (the old body's DMAC register writes are not: the typed side no longer
    /// makes them).
    #[test]
    fn put_env() {
        run(o_put_env, n_put_env, 100, &|c, seed| {
            let mut r = setup(c, seed, 0x3f_e090, 0x003f_e090, false);
            random_dmac(c, &mut r);
            c.g[A0][0] = ENV_BUF as u64;
            let bad = (seed % 5) as usize;
            let limits = [10u8, 10, 10, 7];
            let mut b = [0u8; 4];
            for (i, v) in b.iter_mut().enumerate() {
                *v = (r.next_u32() % limits[i] as u32) as u8;
            }
            if bad < 4 {
                b[bad] = limits[bad] + (seed / 5 % 3) as u8 * 40;
            } else if seed / 5 % 2 == 0 {
                b[3] = 0;
            }
            for (i, v) in b.iter().enumerate() {
                c.bus.write8(ENV_BUF + i as u32, *v);
            }
            for i in 0..4 {
                c.bus.write16(ENV_BUF + 4 + 2 * i, r.next_u32() as u16);
            }
            c.bus.write32(ENV_BUF + 0xc, r.next_u32());
            c.bus.write32(ENV_BUF + 0x10, r.next_u32());
        });
    }

    /// Channels in use: none, one, the game's set (0-4, 8, 9) and a random set (flag words random
    /// non-zero values); every channel's registers random, so the zeroing shows; `flag` 0, 1 and
    /// 2 (1 sets the enable bit); `D_CTRL` and `D_STAT` random (the enable bit both ways). The
    /// fixture writes the game's channel table (the old body reaches the channels through it).
    /// Every channel's registers, `D_STAT`, the enable bit and the result are dumped into RAM
    /// after the run ([`observe_reset`]), and the typed side's `ResetDmac` is checked.
    #[test]
    fn reset() {
        run(o_reset, n_reset, 96, &|c, seed| {
            let mut r = setup(c, seed, 0x3f_dfb0, 0x003f_dfb0, false);
            random_dmac(c, &mut r);
            let flag = seed % 3;
            let channels = match seed / 3 % 4 {
                0 => 0,
                1 => 1 << (r.next_u32() % 10),
                2 => GAME_CHANNELS,
                _ => r.next_u32() & 0x3ff,
            };
            for (i, base) in GAME_CHAN_TABLE.into_iter().enumerate() {
                let i = i as u32;
                let in_use = (channels >> i) & 1 != 0;
                let word = if in_use { r.next_u32() | 1 } else { 0 };
                c.bus.write32(CHAN_FLAGS + 4 * i, word);
                c.bus.write32(CHAN_TABLE + 4 * i, base);
            }
            c.bus.write32(RESET_WANT, channels);
            c.bus.write32(RESET_WANT + 4, (flag == 1) as u32);
            let m = machine_of(&mut c.bus.plat);
            for ch in m.hw.ch.iter_mut() {
                ch.chcr = r.next_u32() & !CHCR_STR;
                ch.madr = r.next_u32();
                ch.qwc = r.next_u32() & 0xffff;
                ch.tadr = r.next_u32();
                ch.asr = [r.next_u32(), r.next_u32()];
                ch.sadr = r.next_u32() & 0x3fff;
            }
            if seed / 12 % 2 == 0 {
                m.hw.d_ctrl |= 1;
            } else {
                m.hw.d_ctrl &= !1;
            }
            c.g[A0][0] = flag as u64;
        });
    }

    /// Address and CHCR fixture of the send/recv family: MADR/TADR holding the address, a random
    /// word, all ones or 0; CHCR random with the start bit clear (the wait returns at once; the
    /// busy wait is `wait_chan_idle_timeout`). `addr` rotates through the scratchpad fold.
    fn channel(c: &mut Cpu, seed: u32, salt: u64, entry: u32, reg: u32) {
        let mut r = setup(c, seed, salt, entry, false);
        c.g[A0][0] = DMA_CHAN as u64;
        c.g[A1][0] = [DATA, 0x7000_1230, DATA + 0x40, 0x7fff_fff0][seed as usize / 4 % 4] as u64;
        c.g[A2][0] = r.next_u32() as u64;
        c.bus.write32(DMA_CHAN, r.next_u32() & !CHCR_STR);
        let addr = [DATA, r.next_u32(), 0xffff_ffff, 0][seed as usize % 4];
        c.bus.write32(DMA_CHAN + reg, addr);
    }

    #[test]
    fn send() {
        run(o_send, n_send, 64, &|c, seed| {
            channel(c, seed, 0x3f_e2b8, 0x003f_e2b8, TADR)
        });
    }

    #[test]
    fn send_n() {
        run(o_send_n, n_send_n, 64, &|c, seed| {
            channel(c, seed, 0x3f_e320, 0x003f_e320, MADR)
        });
    }

    #[test]
    fn send_i() {
        run(o_send_i, n_send_i, 64, &|c, seed| {
            channel(c, seed, 0x3f_e398, 0x003f_e398, MADR)
        });
    }

    #[test]
    fn recv() {
        run(o_recv, n_recv, 64, &|c, seed| {
            channel(c, seed, 0x3f_e410, 0x003f_e410, MADR)
        });
    }

    #[test]
    fn recv_n() {
        run(o_recv_n, n_recv_n, 64, &|c, seed| {
            channel(c, seed, 0x3f_e458, 0x003f_e458, MADR)
        });
    }

    #[test]
    fn recv_i() {
        run(o_recv_i, n_recv_i, 64, &|c, seed| {
            channel(c, seed, 0x3f_e4d8, 0x003f_e4d8, MADR)
        });
    }

    /// Branches: mode 1 (the start bit read set and clear) and modes 0, 2, -1 (the wait on an
    /// idle channel, result 0).
    #[test]
    fn sync() {
        run(o_sync, n_sync, 64, &|c, seed| {
            let mut r = setup(c, seed, 0x3f_e558, 0x003f_e558, false);
            c.g[A0][0] = DMA_CHAN as u64;
            let mode = [1u32, 0, 1, 2, 1, 0xffff_ffff][seed as usize % 6];
            c.g[A1][0] = sx(mode);
            let bit = if mode == 1 { seed / 6 % 2 } else { 0 };
            c.bus
                .write32(DMA_CHAN, r.next_u32() & !CHCR_STR | (bit << 8));
        });
    }

    /// Branches: mode 1 (MADR below, at and past `pos`) and other modes (the wait with MADR
    /// already at or past `pos`, `size` 0 or random).
    #[test]
    fn watch() {
        run(o_watch, n_watch, 64, &|c, seed| {
            let mut r = setup(c, seed, 0x3f_e590, 0x003f_e590, false);
            c.g[A0][0] = DMA_CHAN as u64;
            let pos = 1 + seed % 5;
            c.g[A1][0] = pos as u64;
            let mode = [1u32, 0, 1, 2][seed as usize % 4];
            c.g[A2][0] = mode as u64;
            c.g[A3][0] = r.next_u32() as u64;
            let madr = if mode == 1 {
                [0, pos, 0xffff_ffff][seed as usize / 4 % 3]
            } else {
                [pos, 0xffff_ffff][seed as usize / 4 % 2]
            };
            c.bus.write32(DMA_CHAN + MADR, madr);
        });
    }

    /// Value fixtures of the IPU channel writers: `chcr` values, interrupts on and off (with
    /// `libipu_InitToChcr` the `EIntr` always follows), the DMAC registers random.
    fn chcr_fixture(c: &mut Cpu, seed: u32, salt: u64, entry: u32) {
        let mut r = setup(c, seed, salt, entry, seed % 2 == 0);
        random_dmac(c, &mut r);
        c.g[A0][0] = sx([0x100u32, 0x104, 0x110, 0x1ff][seed as usize / 2 % 4]);
    }

    #[test]
    fn init_to_chcr() {
        run(o_init_to, n_init_to, 32, &|c, seed| {
            chcr_fixture(c, seed, 0x40_96a0, 0x0040_96a0)
        });
    }

    #[test]
    fn set_from_chcr() {
        run(o_set_from, n_set_from, 32, &|c, seed| {
            chcr_fixture(c, seed, 0x40_9310, 0x0040_9310)
        });
    }

    #[test]
    fn set_to_chcr() {
        run(o_set_to, n_set_to, 32, &|c, seed| {
            chcr_fixture(c, seed, 0x40_9388, 0x0040_9388)
        });
    }

    /// The whole function (idle IPU: every poll exits at once); the table words are random, so
    /// the FIFO feed (offsets, order) shows in the IPU command counts and the IPU state.
    #[test]
    fn ipu_init() {
        run(o_ipu_init, n_ipu_init, 16, &|c, seed| {
            let mut r = setup(c, seed, 0x40_9708, 0x0040_9708, seed % 2 == 0);
            random_dmac(c, &mut r);
            fill(c, &mut r, IPU_TABLE_IQ, 0x80);
            c.bus.write32(0, 0x8000_0000);
        });
    }

    /// The dump: channel registers random, interrupts on and off; the drain poll exits at once on
    /// the idle IPU. Not reached: the output FIFO that stays queued (typed: halts).
    #[test]
    fn stop_dma() {
        run(o_stop, n_stop, 32, &|c, seed| {
            let mut r = setup(c, seed, 0x40_9400, 0x0040_9400, seed % 2 == 0);
            fill(c, &mut r, DUMP, 9);
            c.g[A0][0] = DUMP as u64;
            for reg in [D4_MADR, D4_QWC, D4_TADR, D3_MADR, D3_QWC] {
                c.bus.write32(reg, r.next_u32() & 0xfffff);
            }
        });
    }

    /// Branches (the legs of the old test): from-channel skipped (address or size 0) and re-armed;
    /// nothing left (to-address 0), nothing to send (qwc 0), the full re-arm; command word counts
    /// in bits 8-11 and 16-17, high bits the 7-bit command mask drops; `IPU_CTRL` bit 23 set.
    #[test]
    fn restart_dma() {
        run(o_restart, n_restart, 120, &|c, seed| {
            let mut r = setup(c, seed, 0x40_94e8, 0x0040_94e8, seed % 2 == 0);
            random_dmac(c, &mut r);
            let leg = seed / 12 % 5;
            c.bus.write32(PARAMS + 0x04, 0x100 + seed);
            c.bus
                .write32(PARAMS + 0x08, if seed % 4 == 1 { 0 } else { 0x20 });
            c.bus.write32(PARAMS + 0x0c, 0x110);
            c.bus.write32(PARAMS + 0x18, 0x104);
            let flags = match leg {
                1 => 0x100,
                2 => 0x1_0000,
                3 => 0x1000_0000 | seed % 4,
                _ => seed % 4,
            };
            c.bus.write32(PARAMS + 0x1c, flags);
            if leg == 4 {
                c.bus.write32(IPU_CTRL, 0x0080_0000);
            }
            c.bus
                .write32(PARAMS + 0x10, if seed % 3 == 0 { 0 } else { DATA + 0x7100 });
            c.bus
                .write32(PARAMS + 0x14, if seed % 3 == 1 { 0 } else { 8 });
            c.bus.write32(
                PARAMS,
                match (leg, seed % 4) {
                    (1 | 2, _) => 0x10,
                    (_, 0) => 0,
                    (_, 1) => 0x10,
                    _ => DATA + 0x7000,
                },
            );
            c.g[A0][0] = PARAMS as u64;
        });
    }

    /// Branches: mode 0 (idle IPU: returns 0), mode 1 (the busy bit), other modes. Not reached:
    /// the busy wait (typed: halts).
    #[test]
    fn ipu_sync() {
        run(o_ipu_sync, n_ipu_sync, 32, &|c, seed| {
            setup(c, seed, 0x40_9638, 0x0040_9638, false);
            c.g[A0][0] = sx([0u32, 1, 2, 0xffff_ffff][seed as usize % 4]);
        });
    }
}
