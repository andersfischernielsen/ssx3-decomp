//! The interrupt handlers the game installs, as typed Rust (`docs/plans/single-loop.md`,
//! milestone B): `fn(machine, cause, arg) -> result`, registered by the entry address of the
//! guest function they replace (`ssx3_ps2::kernel::register_native_handler`). The kernel runs
//! them on its interrupt stack with the interrupted code's registers saved and restored; the
//! `ei` the originals end with is the kernel's restore of the status register.

use crate::call::gcall;
use ssx3_ee_rt::Cpu;

/// A native handler: the machine, the interrupt cause and the argument the handler was
/// installed with; its result (the guest's `v0`).
pub type Handler = fn(&mut Cpu, u32, u32) -> u32;

/// `SND_VBlankHandler` (0x3c1980): one more VBlank for the sound library.
fn snd_vblank(c: &mut Cpu, _cause: u32, _arg: u32) -> u32 {
    const VBLANKS: u32 = 0x0050_a8e8 + 0x1c0;
    let n = c.lw(VBLANKS) as u32;
    c.sw(VBLANKS, n.wrapping_add(1) as u64);
    0
}

fn assert_cause(c: &mut Cpu, cause: u32, want: u32, what: &str) -> bool {
    if cause == want {
        return true;
    }
    let pc = c.pc;
    (c.hooks.fatal)(c, pc, what);
    false
}

/// `Renderer_VBlankStartIntc` (0x3825c0): the graphics manager's `handleVblank`.
fn renderer_vblank_start(c: &mut Cpu, cause: u32, man: u32) -> u32 {
    if assert_cause(
        c,
        cause,
        2,
        "Renderer_VBlankStartIntc: cause is not VBlank start",
    ) {
        let _ = gcall(c, 0x0038_25f8, [man]);
    }
    1
}

/// `Renderer_Vif1DmacHandler` (0x382650): the graphics manager's `handleVif1DmaEnd`.
fn renderer_vif1_dmac(c: &mut Cpu, cause: u32, man: u32) -> u32 {
    if assert_cause(c, cause, 1, "Renderer_Vif1DmacHandler: cause is not VIF1") {
        let _ = gcall(c, 0x0038_2688, [man]);
    }
    1
}

/// `PS2ExecMan_VBlankEndIntc` (0x31a490): call the handler it was installed with (`arg`) with
/// the cause; the interrupted code's FPU registers are the kernel's to restore.
fn exec_man_vblank_end(c: &mut Cpu, cause: u32, handler: u32) -> u32 {
    let _ = gcall(c, handler, [cause]);
    1
}

/// `IntcTable_Vif1Handler` (0x362340): acknowledge a VIF1 interrupt stall (STAT bit 10: write
/// STC to FBRST) and count the interrupt.
fn vif1_intc(c: &mut Cpu, _cause: u32, _arg: u32) -> u32 {
    const VIF1_STAT: u32 = 0x1000_3c00;
    const VIF1_FBRST: u32 = 0x1000_3c10;
    const COUNT: u32 = 0x0050_59d8 + 0x80;
    if c.lw(VIF1_STAT) & 0x400 != 0 {
        c.sw(VIF1_FBRST, 8);
    }
    let n = c.lw(COUNT) as u32;
    c.sw(COUNT, n.wrapping_add(1) as u64);
    1
}

/// `IntcTable_Vu1Handler` (0x3623a8): nothing but the registers it saves.
fn vu1_intc(_c: &mut Cpu, _cause: u32, _arg: u32) -> u32 {
    1
}

/// `EATimer_Rcnt1Handler` (0x3e4db8, `tmrint`): the library tick. Move the timer 1 compare
/// on by one period from where the count stands, restart the count, acknowledge the
/// interrupt, count the tick and run the eight timer routines that are set, flagging that a
/// timer routine is running while each does.
fn ea_timer_tick(c: &mut Cpu, _cause: u32, _arg: u32) -> u32 {
    use crate::game::misc::{
        EATIMER_CALLBACKS, EATIMER_IN_CALLBACK, EATIMER_PERIOD, EATIMER_TICKS, EATIMER_TICKS2,
        T1_COMP, T1_COUNT, T1_MODE, T1_MODE_EQUF,
    };
    let period = c.lhu(EATIMER_PERIOD) as u32;
    let compare = c.lw(T1_COMP) as u32;
    let count = c.lw(T1_COUNT) as u32;
    c.sw(
        T1_COMP,
        period.wrapping_add(compare).wrapping_sub(count) as i32 as i64 as u64,
    );
    c.sw(T1_COUNT, 0);
    let mode = c.lw(T1_MODE) | T1_MODE_EQUF;
    c.sw(T1_MODE, mode);
    for t in [EATIMER_TICKS, EATIMER_TICKS2] {
        let n = c.lw(t) as u32;
        c.sw(t, n.wrapping_add(1) as u64);
    }
    for i in 0..8 {
        let routine = c.lw(EATIMER_CALLBACKS + 4 * i) as u32;
        if routine != 0 {
            c.sw(EATIMER_IN_CALLBACK, 1);
            let _ = gcall(c, routine, []);
            c.sw(EATIMER_IN_CALLBACK, 0);
        }
    }
    0
}

/// `sceSifCmdIntrHandler` (0x426230): the SIF DMA interrupt. If a command packet arrived (its
/// size byte, at the start of the receive buffer, is not zero), copy it (rounded up to
/// quadwords) to a buffer on the interrupt stack, clear the size byte, re-arm the receive chain
/// (`isceSifSetDChain`) and call the handler registered for its command id (bit 31: the system
/// table, else the user table) as `handler(packet, data)`.
fn sif_cmd_intr(c: &mut Cpu, _cause: u32, _arg: u32) -> u32 {
    const DATA: u32 = 0x0052_bcd8;
    /// Pointer to the receive buffer (first byte: packet size).
    const RECV: u32 = 0x0;
    /// System command handlers (`{func, data}` pairs) and their count.
    const SYS_TABLE: u32 = 0xc;
    const SYS_COUNT: u32 = 0x10;
    /// User command handlers and their count.
    const USR_TABLE: u32 = 0x14;
    const USR_COUNT: u32 = 0x18;
    /// Packet header: the command id (bit 31: system command).
    const PKT_CID: u32 = 0x8;
    let recv = c.lw(DATA + RECV) as u32;
    let size = c.lbu(recv) as u32;
    if size == 0 {
        return 0;
    }
    c.sb(recv, 0);
    let packet = (c.g[29][0] as u32).wrapping_sub(0x100) & !0xf;
    for q in 0..size.div_ceil(16) {
        c.lq(2, recv + 16 * q);
        c.sq(2, packet + 16 * q);
    }
    let _ = gcall(c, 0x0042_4190, []); // isceSifSetDChain
    let cid = c.lw(packet + PKT_CID) as u32;
    let (table, count, id) = if cid & 0x8000_0000 != 0 {
        (SYS_TABLE, SYS_COUNT, cid & 0x7fff_ffff)
    } else {
        (USR_TABLE, USR_COUNT, cid)
    };
    if (id as i32) < c.lw(DATA + count) as i32 {
        let entry = (c.lw(DATA + table) as u32).wrapping_add(id << 3);
        let func = c.lw(entry) as u32;
        if func != 0 {
            let data = c.lw(entry + 4) as u32;
            let _ = gcall(c, func, [packet, data]);
        }
    }
    0
}

/// The handlers, by the entry address of the guest function each replaces.
pub const HANDLERS: &[(u32, Handler)] = &[
    (0x003c_1980, snd_vblank),
    (0x0038_25c0, renderer_vblank_start),
    (0x0038_2650, renderer_vif1_dmac),
    (0x0031_a490, exec_man_vblank_end),
    (0x0036_2340, vif1_intc),
    (0x0036_23a8, vu1_intc),
    (0x003e_4db8, ea_timer_tick),
    (0x0042_6230, sif_cmd_intr),
    (0x0040_8fb0, ssx3_game_sys::mpeg::ipu_to_dma_handler), // libmpeg_IpuToDmaHandler
    (
        0x003c_1578, // SND_SifCmdHandler (`ssx3_ps2::snd_native::USER_CMD1_HANDLER`)
        crate::game::lib::sndlink::snd_user_cmd,
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fresh;

    #[test]
    fn snd_vblank_counts() {
        let mut c = fresh();
        c.sw(0x0050_aaa8, 41);
        assert_eq!(snd_vblank(&mut c, 2, 0), 0);
        assert_eq!(c.lw(0x0050_aaa8) as u32, 42);
    }

    #[test]
    fn vif1_intc_counts_and_acknowledges_a_stall() {
        let mut c = fresh();
        c.sw(0x0050_5a58, 9);
        assert_eq!(vif1_intc(&mut c, 5, 0), 1);
        assert_eq!(c.lw(0x0050_5a58) as u32, 10);
    }

    #[test]
    fn ea_timer_tick_counts_and_restarts_the_count() {
        use crate::game::misc::{EATIMER_TICKS, EATIMER_TICKS2};
        let mut c = fresh();
        c.sw(EATIMER_TICKS, 7);
        c.sw(EATIMER_TICKS2, 70);
        assert_eq!(ea_timer_tick(&mut c, 10, 0), 0);
        assert_eq!(c.lw(EATIMER_TICKS) as u32, 8);
        assert_eq!(c.lw(EATIMER_TICKS2) as u32, 71);
    }

    #[test]
    fn handlers_are_registered_once_each() {
        let mut a: Vec<u32> = HANDLERS.iter().map(|h| h.0).collect();
        a.sort();
        a.dedup();
        assert_eq!(a.len(), HANDLERS.len());
    }
}
