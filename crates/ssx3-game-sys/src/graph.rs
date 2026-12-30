//! libgraph and libdev (`sceGs*`, `sceDev*`, `libdev_*`): the GS reset and path sync and the
//! VU0/VU1/VIF0 control and context save/restore helpers, as typed Rust.
//!
//! Nothing here keeps state of its own: every function reads or writes hardware (the VIF0/VIF1
//! and DMA registers through `Cpu::lw`/`sw`, which hand the machine the time; the two resets,
//! `sceDevVif0Reset` and `sceGsResetPath`, as one typed hardware call each (`Hooks::hardware`:
//! [`Hardware::ResetVif0`], [`Hardware::ResetPath`]); the COP2 control
//! registers that act on the machine, VPU-STAT, FBRST, TPC, CMSAR0/1 and `vcallms`, on
//! `c.bus.plat`), the VU0 register file as storage (the context savers copy it to and from guest
//! RAM through [`vu0_scratch`]), VU0 data memory on the bus (the VU1 register window), or the
//! graph parameter block at [`GRAPH_PARAM`] that the game reads. What each construct of the old
//! bodies becomes:
//!
//! - cycle charges and the event check at the loops' back edges: dropped (native code charges
//!   no cycles, and a loop does not deliver events);
//! - `Frame`s, saved S registers and stack buffers (`Vu1GetReg`'s 16-byte slot, the
//!   `GetCnd`/`PutCnd` temporaries): Rust locals (`[u32; 4]`, `u128`);
//! - calls between the functions of this file (`libdev_Vu0GetState`, `libdev_Vu1GetReg`, ...):
//!   direct Rust calls;
//! - `sceGsGetGParam`, `GsPutIMR`, `SetGsCrt` (the CRT syscall stays a syscall) and `scePrintf`:
//!   `gcall` by address (the old body called them as register-level callees too);
//! - `DisableIntc(2)` and `RemoveIntcHandler(2, id)` (the vsync handler teardown of
//!   `sceGsResetGraph`): `Hooks::irq_enable` / `Hooks::remove_handler`;
//! - `sqc2`/`lqc2` of the context savers: quadword stores and loads of the VF value (VF0 stays
//!   constant: `lqc2` into it loads nothing); `cfc2`/`ctc2` of VI00-VI15, status, MAC, clip, R,
//!   I and Q: [`vu0_scratch::vi`]/[`vu0_scratch::set_vi`];
//! - `Vu1GetReg`/`Vu1PutReg`'s macro-mode `lqi`/`sqi` through VI01 and VF01 (both saved and
//!   restored around the move, so neither keeps a residue): a quadword read or write of VU0 data
//!   memory at `0x11004000 + 16 * reg`, wrapped to its 4 KiB as the VU model wraps the address
//!   (the model has no VU1 register window at VU0 quadwords 0x400..);
//! - the `sceDevVu0Pause`/`sceDevVu1Pause` handler tables (`0x497850`, `0x497870`) are still read
//!   from the image and dispatched on the three arms they hold; any other target halts.
//!
//! Not reproduced on purpose: cycle charges, event delivery at loop back edges (`sceGsSyncPath`'s
//! 0x1000000-pass waits, `sceDevVu1GetCnd`/`PutCnd`'s register loops), stack garbage, register
//! garbage (the registers a leaf leaves behind).
//!
//! `sceGsSyncPath(0)` keeps the old bounded wait: one 0x1000000-pass budget shared by the five
//! stages, then the timeout message, the register dump and `-1` (a path that never drains is
//! reported exactly as before; there is nothing to await, the model drains the path at once).

use crate::abi::{arg, ret, set_ret};
use crate::call::{Unwound, gcall};
use crate::ps2f::{Vec4, vu0_scratch};
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::{Cpu, Hardware};
use ssx3_game_base::icall::{Args, Done, Out, adapt};

type R<T> = Result<T, Unwound>;

/// The graph parameter block `sceGsGetGParam` returns (`+0` dx, `+2` dy, `+4` interlace,
/// `+6` display-mode field, `+8` vsync handler present, `+0xc` its id).
pub const GRAPH_PARAM: u32 = 0x0045_1550;

// Callees that are still register-level (by address).
const SET_GS_CRT: u32 = 0x0042_39a0;
const SCE_PRINTF: u32 = 0x0042_5c60;

/// The two handler tables `sceDevVu0Pause` / `sceDevVu1Pause` dispatch through, and their arms.
const VU0_PAUSE_TABLE: u32 = 0x0049_7850;
const VU1_PAUSE_TABLE: u32 = 0x0049_7870;
const VU0_ARM_BREAK: u32 = 0x003f_e6e4;
const VU0_ARM_YES: u32 = 0x003f_e6f0;
const VU0_ARM_NO: u32 = 0x003f_e6f4;
const VU1_ARM_BREAK: u32 = 0x003f_ec14;
const VU1_ARM_YES: u32 = 0x003f_ec20;
const VU1_ARM_NO: u32 = 0x003f_ec24;

/// GS privileged CSR.
const GS_CSR: u32 = 0x1200_1000;

// VIF0 registers.
const VIF0_STAT: u32 = 0x1000_3800;
const VIF0_FBRST: u32 = 0x1000_3810;
const VIF0_ERR: u32 = 0x1000_3820;
const VIF0_MARK: u32 = 0x1000_3830;
const VIF0_CYCLE: u32 = 0x1000_3840;
const VIF0_MODE: u32 = 0x1000_3850;
const VIF0_NUM: u32 = 0x1000_3860;
const VIF0_MASK: u32 = 0x1000_3870;
const VIF0_CODE: u32 = 0x1000_3880;
const VIF0_ITOPS: u32 = 0x1000_3890;
const VIF0_ITOP: u32 = 0x1000_38d0;
const VIF0_ROW: u32 = 0x1000_3900;
const VIF0_COL: u32 = 0x1000_3940;

// VIF1 / GIF / DMA registers of the GS path.
const VIF1_STAT: u32 = 0x1000_3c00;
const GIF_STAT: u32 = 0x1000_3020;
const D1_CHCR: u32 = 0x1000_9000;
const D2_CHCR: u32 = 0x1000_a000;

/// VU0 data memory (4 KiB, 256 quadwords) as the EE sees it: where VU0's macro-mode `lqi`/`sqi`
/// land.
const VU0_DATA: u32 = 0x1100_4000;
const VU0_DATA_QWORDS: u32 = 0x100;

/// COP2 control registers: VPU-STAT (VU0 bit 0, VU1 bit 8), FBRST, TPC, CMSAR0, CMSAR1.
const C2_TPC: usize = 26;
const C2_CMSAR0: u32 = 27;
const C2_FBRST: usize = 28;
const C2_VPU_STAT: usize = 29;
const C2_CMSAR1: u32 = 31;

fn lw(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn sw(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64)
}

fn fatal(c: &mut Cpu, msg: &str) {
    let pc = c.pc;
    (c.hooks.fatal)(c, pc, msg)
}

/// VPU-STAT (hardware: the run bits of both VUs).
fn vpu_stat(c: &mut Cpu) -> u32 {
    c.bus.plat.read_ctrl(C2_VPU_STAT as u32)
}

/// FBRST |= `bits` (hardware: reset and force-break of either VU).
fn fbrst_or(c: &mut Cpu, bits: u32) {
    let v = c.bus.plat.read_ctrl(C2_FBRST as u32) | bits;
    c.bus.plat.write_ctrl(C2_FBRST as u32, v);
}

/// The guest address of VU0 data quadword `qword` (wrapped to VU0's 4 KiB).
fn vu0_data_at(qword: u32) -> u32 {
    VU0_DATA + 16 * (qword & (VU0_DATA_QWORDS - 1))
}

fn quad(w: [u32; 4]) -> u128 {
    w[0] as u128 | (w[1] as u128) << 32 | (w[2] as u128) << 64 | (w[3] as u128) << 96
}

fn words(q: u128) -> [u32; 4] {
    [
        q as u32,
        (q >> 32) as u32,
        (q >> 64) as u32,
        (q >> 96) as u32,
    ]
}

// ---------------------------------------------------------------------------------------------
// VIF0

/// `libdev_Vif0GetState` (0x3ff160): VIF0_STAT as a run state: 0 when the packet status (bits
/// 0-1) is idle, else 1 on a stall bit (0x700), 2 on a wait bit (0xc), 3 on an error bit
/// (0x3000), else 4.
pub fn libdev_vif0_get_state(c: &mut Cpu) -> u32 {
    let stat = lw(c, VIF0_STAT);
    if stat & 0x3 == 0 {
        0
    } else if stat & 0x700 != 0 {
        1
    } else if stat & 0xc != 0 {
        2
    } else if stat & 0x3000 != 0 {
        3
    } else {
        4
    }
}

/// `sceDevVif0Reset` (0x3ff060): reset VIF0 and mask its DMAtag-mismatch and VIFcode errors
/// (the old body's FBRST 1 and ERR 6 writes), one hardware call.
pub fn sce_dev_vif0_reset(c: &mut Cpu) {
    (c.hooks.hardware)(c, Hardware::ResetVif0);
}

/// `sceDevVif0Continue` (0x3ff0f0): a stall (state 1) is cleared through FBRST. Returns 1 if
/// it was cleared, else 0.
pub fn sce_dev_vif0_continue(c: &mut Cpu) -> u32 {
    if libdev_vif0_get_state(c) != 1 {
        return 0;
    }
    sw(c, VIF0_FBRST, 8);
    1
}

/// `sceDevVif0Pause` (0x3ff088): stall VIF0 unless it is idle (0) or just stalled (1) (both
/// return 0). Otherwise `mode` 0 writes 2 to FBRST and `mode` 1 writes 4 (any other mode
/// writes nothing); returns 1.
pub fn sce_dev_vif0_pause(c: &mut Cpu, mode: u32) -> u32 {
    let state = libdev_vif0_get_state(c);
    if state == 0 || state == 1 {
        return 0;
    }
    match mode {
        0 => sw(c, VIF0_FBRST, 2),
        1 => sw(c, VIF0_FBRST, 4),
        _ => {}
    }
    1
}

/// `sceDevVif0GetCnd` (0x3ff1b0): the VIF0 register context into the 0x38-byte buffer `out`
/// (rows, columns, mask, code, status, then ITOP, ITOPS, mark, num as halfwords and err, cycle
/// (cl, wl) and mode as bytes). Returns 1, or 0 while VIF0 is in state 2 or more.
pub fn sce_dev_vif0_get_cnd(c: &mut Cpu, out: u32) -> u32 {
    let cycle = lw(c, VIF0_CYCLE);
    if libdev_vif0_get_state(c) >= 2 {
        return 0;
    }
    let words = [
        (0x00, VIF0_ROW),
        (0x04, VIF0_ROW + 0x10),
        (0x08, VIF0_ROW + 0x20),
        (0x0c, VIF0_ROW + 0x30),
        (0x10, VIF0_COL),
        (0x14, VIF0_COL + 0x10),
        (0x18, VIF0_COL + 0x20),
        (0x1c, VIF0_COL + 0x30),
        (0x20, VIF0_MASK),
        (0x24, VIF0_CODE),
        (0x28, VIF0_STAT),
    ];
    for (off, reg) in words {
        let v = lw(c, reg);
        sw(c, out.wrapping_add(off), v);
    }
    let itop = lw(c, VIF0_ITOP);
    let itops = lw(c, VIF0_ITOPS);
    let mark = lw(c, VIF0_MARK);
    let num = lw(c, VIF0_NUM);
    let err = lw(c, VIF0_ERR);
    c.sh(out.wrapping_add(0x2e), itops as u64);
    c.sh(out.wrapping_add(0x2c), itop as u64);
    c.sh(out.wrapping_add(0x30), mark as u64);
    c.sh(out.wrapping_add(0x32), num as u64);
    c.sb(out.wrapping_add(0x34), err as u64);
    c.sb(out.wrapping_add(0x35), cycle as u64);
    c.sb(out.wrapping_add(0x36), (cycle >> 8) as u64);
    let mode = lw(c, VIF0_MODE);
    c.sb(out.wrapping_add(0x37), mode as u64);
    1
}

// ---------------------------------------------------------------------------------------------
// VU0

/// What `libdev_Vu0IsRunning` makes of the VPU status word: VU0's low nibble reads exactly 1.
fn vu0_running_of(stat: u32) -> bool {
    stat & 0xf == 1
}

/// What `libdev_Vu0GetState` makes of the VPU status word: bit 1 is 1, else bit 2 is 2, else
/// bit 3 is 3, else bit 0 is 4, else 0.
fn vu0_state_of(stat: u32) -> u32 {
    if stat & 0x2 != 0 {
        1
    } else if stat & 0x4 != 0 {
        2
    } else if stat & 0x8 != 0 {
        3
    } else if stat & 0x1 != 0 {
        4
    } else {
        0
    }
}

/// `libdev_Vu0IsRunning` (0x3fe678).
pub fn libdev_vu0_is_running(c: &mut Cpu) -> bool {
    let s = vpu_stat(c);
    vu0_running_of(s)
}

/// `libdev_Vu0GetState` (0x3fe7d8).
pub fn libdev_vu0_get_state(c: &mut Cpu) -> u32 {
    let s = vpu_stat(c);
    vu0_state_of(s)
}

/// `sceDevVu0Reset` (0x3fe690): FBRST bit 1.
pub fn sce_dev_vu0_reset(c: &mut Cpu) {
    fbrst_or(c, 0x2);
}

/// `sceDevVu0Exec` (0x3fe818): CMSAR0 = `tpc` (16 bits), then run the microprogram.
pub fn sce_dev_vu0_exec(c: &mut Cpu, tpc: u32) {
    c.bus.plat.write_ctrl(C2_CMSAR0, tpc & 0xffff);
    // `vcallmsr`: the microprogram at CMSAR0 (in doublewords).
    let start = c.bus.plat.read_ctrl(C2_CMSAR0) * 8;
    c.vcallms(start);
}

/// `sceDevVu0GetTpc` (0x3fe828): VU0's microprogram counter (control register 26), 16 bits.
pub fn sce_dev_vu0_get_tpc(c: &mut Cpu) -> u32 {
    c.bus.plat.read_ctrl(C2_TPC as u32) & 0xffff
}

/// `sceDevVu0Continue` for the run state `state`: states 1-3 restart the microprogram at the
/// saved TPC and return 1; idle, VU0 running (4) and anything else return 0.
fn vu0_continue_at(c: &mut Cpu, state: u32) -> u32 {
    let state = state as i32;
    if state >= 4 || state <= 0 {
        return 0;
    }
    let tpc = sce_dev_vu0_get_tpc(c);
    sce_dev_vu0_exec(c, tpc);
    1
}

/// `sceDevVu0Continue` (0x3fe708).
pub fn sce_dev_vu0_continue(c: &mut Cpu) -> u32 {
    let state = libdev_vu0_get_state(c);
    vu0_continue_at(c, state)
}

/// `sceDevVu0Pause` for the run state `state`: states 0-4 dispatch through the handler table.
/// The break arm sets FBRST bit 0 and returns 1, the "yes" arm returns 1, the "no" arm 0; a
/// state of 5 or more returns 0 without touching VU0.
fn vu0_pause_at(c: &mut Cpu, state: u32) -> u32 {
    if state >= 5 {
        return 0;
    }
    let arm = lw(c, VU0_PAUSE_TABLE.wrapping_add(4 * state));
    match arm {
        VU0_ARM_BREAK => {
            fbrst_or(c, 0x1);
            1
        }
        VU0_ARM_YES => 1,
        VU0_ARM_NO => 0,
        _ => {
            fatal(c, "sceDevVu0Pause: unknown handler arm");
            0
        }
    }
}

/// `sceDevVu0Pause` (0x3fe6a8).
pub fn sce_dev_vu0_pause(c: &mut Cpu) -> u32 {
    let state = libdev_vu0_get_state(c);
    vu0_pause_at(c, state)
}

/// COP2 control registers saved at `+0x200..0x214` (status, MAC, clip, R, I, Q), and VI00-VI15
/// as halfwords from `+0x218`.
const VU0_CTRL_WORDS: [(u32, u32); 6] = [
    (0x200, 16),
    (0x204, 17),
    (0x208, 18),
    (0x20c, 20),
    (0x210, 21),
    (0x214, 22),
];
const VU0_VI_BASE: u32 = 0x218;

/// `sceDevVu0GetCnd` (0x3fe838): VU0's context into the 0x238-byte buffer `out`: control
/// registers at `+0x200..0x214`, VI00-VI15 as halfwords at `+0x218..0x236`. The 32 `sqc2`
/// stores of VF00-VF31 use `v0` as their base, which is 0 there, so they land at guest
/// `0x0..0x1ff`, not in `out` (the compiled code does the same). Returns 1, or 0 while VU0
/// runs.
pub fn sce_dev_vu0_get_cnd(c: &mut Cpu, out: u32) -> u32 {
    if libdev_vu0_is_running(c) {
        return 0;
    }
    for i in 0..32usize {
        let v = vu0_scratch::vf(c, i);
        c.bus.write128(i as u32 * 0x10, v.to_bits());
    }
    for (off, reg) in VU0_CTRL_WORDS {
        let v = vu0_scratch::vi(c, reg);
        sw(c, out.wrapping_add(off), v);
    }
    for i in 0..16u32 {
        let v = vu0_scratch::vi(c, i);
        c.sh(out.wrapping_add(VU0_VI_BASE + 2 * i), v as u64);
    }
    1
}

/// `sceDevVu0PutCnd` (0x3fe998): restore VU0's context from the 0x238-byte buffer `inp`:
/// VF00-VF31 from `+0..0x1ff`, the control registers and VI00-VI15. Returns 1, or 0 while VU0
/// runs.
pub fn sce_dev_vu0_put_cnd(c: &mut Cpu, inp: u32) -> u32 {
    if libdev_vu0_is_running(c) {
        return 0;
    }
    for i in 0..32usize {
        let v = Vec4::from_bits(c.bus.read128(inp.wrapping_add(i as u32 * 0x10)));
        // VF00 is constant: the load into it changes nothing.
        if i != 0 {
            vu0_scratch::set_vf(c, i, 0b1111, v);
        }
    }
    for (off, reg) in VU0_CTRL_WORDS {
        let v = lw(c, inp.wrapping_add(off));
        vu0_scratch::set_vi(c, reg, v);
    }
    for i in 0..16u32 {
        let v = c.lhu(inp.wrapping_add(VU0_VI_BASE + 2 * i)) as u32;
        vu0_scratch::set_vi(c, i, v);
    }
    1
}

// ---------------------------------------------------------------------------------------------
// VU1 (through VU0 macro mode: VU1's registers appear in VU0's data memory at 0x400.., which
// the VU model wraps to VU0's own 4 KiB; the old register moves went through VI01 and VF01,
// saved and restored around them, so they are plain quadword accesses of VU0 data memory)

/// What `libdev_Vu1IsRunning` makes of the VPU status word: VU0's low nibble reads 1 or the
/// VU1 bits 8-11 read exactly 0x100.
fn vu1_running_of(stat: u32) -> bool {
    stat & 0xf == 1 || stat & 0xf00 == 0x100
}

/// What `libdev_Vu1GetState` makes of the VPU status word: bit 9 is 1, else bit 10 is 2, else
/// bit 11 is 3, else bit 8 is 4, else 0.
fn vu1_state_of(stat: u32) -> u32 {
    if stat & 0x200 != 0 {
        1
    } else if stat & 0x400 != 0 {
        2
    } else if stat & 0x800 != 0 {
        3
    } else if stat & 0x100 != 0 {
        4
    } else {
        0
    }
}

/// `libdev_Vu1IsRunning` (0x3feb08).
pub fn libdev_vu1_is_running(c: &mut Cpu) -> bool {
    let s = vpu_stat(c);
    vu1_running_of(s)
}

/// `libdev_Vu1GetState` (0x3fed08).
pub fn libdev_vu1_get_state(c: &mut Cpu) -> u32 {
    let s = vpu_stat(c);
    vu1_state_of(s)
}

/// VU1 register `reg` (16 bits) as four words (`libdev_Vu1GetReg` without the store): the
/// quadword `lqi` reads at VU0 data address `reg`. VI01 and VF01, which the old body pointed and
/// loaded and then restored, keep their values.
fn vu1_reg(c: &mut Cpu, reg: u32) -> [u32; 4] {
    words(c.bus.read128(vu0_data_at(reg & 0xffff)))
}

/// Write VU1 register `reg` (16 bits) (`libdev_Vu1PutReg` with the value in hand): the quadword
/// `sqi` stores at VU0 data address `reg`. VI01 and VF01 keep their values (see [`vu1_reg`]).
fn vu1_put(c: &mut Cpu, reg: u32, v: [u32; 4]) {
    c.bus.write128(vu0_data_at(reg & 0xffff), quad(v));
}

/// `libdev_Vu1GetReg` (0x3feb78): VU1 register `reg` into the 16 bytes at `out` (two
/// doublewords). Returns `out`.
pub fn libdev_vu1_get_reg(c: &mut Cpu, out: u32, reg: u32) -> u32 {
    let q = quad(vu1_reg(c, reg));
    c.sd(out, q as u64);
    c.sd(out.wrapping_add(8), (q >> 64) as u64);
    out
}

/// `libdev_Vu1PutReg` (0x3feb38): the 16 bytes at `val` (two doublewords) into VU1 register
/// `reg`.
pub fn libdev_vu1_put_reg(c: &mut Cpu, reg: u32, val: u32) {
    let hi = c.ld(val.wrapping_add(8));
    let lo = c.ld(val);
    vu1_put(c, reg, words(lo as u128 | (hi as u128) << 64));
}

/// `sceDevVu1Reset` (0x3febc0): FBRST bit 9.
pub fn sce_dev_vu1_reset(c: &mut Cpu) {
    fbrst_or(c, 0x200);
}

/// `sceDevVu1Exec` (0x3fed50): CMSAR1 = `tpc` (16 bits): VU1 starts there.
pub fn sce_dev_vu1_exec(c: &mut Cpu, tpc: u32) {
    c.bus.plat.write_ctrl(C2_CMSAR1, tpc & 0xffff);
}

/// `sceDevVu1GetTpc` (0x3fed60): VU1's microprogram counter (its register 0x43a), 16 bits.
pub fn sce_dev_vu1_get_tpc(c: &mut Cpu) -> u32 {
    vu1_reg(c, 0x43a)[0] & 0xffff
}

/// `sceDevVu1Continue` for the run state `state` (see [`vu0_continue_at`]).
fn vu1_continue_at(c: &mut Cpu, state: u32) -> u32 {
    let state = state as i32;
    if state >= 4 || state <= 0 {
        return 0;
    }
    let tpc = sce_dev_vu1_get_tpc(c);
    sce_dev_vu1_exec(c, tpc);
    1
}

/// `sceDevVu1Continue` (0x3fec38).
pub fn sce_dev_vu1_continue(c: &mut Cpu) -> u32 {
    let state = libdev_vu1_get_state(c);
    vu1_continue_at(c, state)
}

/// `sceDevVu1Pause` for the run state `state` (see [`vu0_pause_at`]; the break arm sets FBRST
/// bit 8).
fn vu1_pause_at(c: &mut Cpu, state: u32) -> u32 {
    if state >= 5 {
        return 0;
    }
    let arm = lw(c, VU1_PAUSE_TABLE.wrapping_add(4 * state));
    match arm {
        VU1_ARM_BREAK => {
            fbrst_or(c, 0x100);
            1
        }
        VU1_ARM_YES => 1,
        VU1_ARM_NO => 0,
        _ => {
            fatal(c, "sceDevVu1Pause: unknown handler arm");
            0
        }
    }
}

/// `sceDevVu1Pause` (0x3febd8).
pub fn sce_dev_vu1_pause(c: &mut Cpu) -> u32 {
    let state = libdev_vu1_get_state(c);
    vu1_pause_at(c, state)
}

/// VU1 registers saved as words at `+0x200..0x218` (the low word of each register) and the
/// VI00-VI15 halfwords at [`VU1_VI_BASE`] (VU1 registers 0x420..0x42f).
const VU1_WORD_REGS: [(u32, u32); 7] = [
    (0x200, 0x430),
    (0x204, 0x431),
    (0x208, 0x432),
    (0x20c, 0x434),
    (0x210, 0x435),
    (0x214, 0x436),
    (0x218, 0x437),
];
const VU1_VI_BASE: u32 = 0x21c;

/// `sceDevVu1GetCnd` (0x3fed88): VU1's context into the 0x23c-byte buffer `out`: VF00-VF31 at
/// `+0..0x1ff`, seven control registers as words and VI00-VI15 as halfwords. Returns 1, or 0
/// while VU1 runs.
pub fn sce_dev_vu1_get_cnd(c: &mut Cpu, out: u32) -> u32 {
    if libdev_vu1_is_running(c) {
        return 0;
    }
    for i in 0..32u32 {
        let q = quad(vu1_reg(c, 0x400 + i));
        c.bus.write128(out.wrapping_add(16 * i), q);
    }
    for (off, reg) in VU1_WORD_REGS {
        let v = vu1_reg(c, reg)[0];
        sw(c, out.wrapping_add(off), v);
    }
    for i in 0..16u32 {
        let v = vu1_reg(c, 0x420 + i)[0];
        c.sh(out.wrapping_add(VU1_VI_BASE + 2 * i), v as u64);
    }
    1
}

/// `sceDevVu1PutCnd` (0x3fef18): restore VU1's context from the 0x23c-byte buffer `inp` (the
/// layout of [`sce_dev_vu1_get_cnd`]). Returns 1, or 0 while VU1 runs.
pub fn sce_dev_vu1_put_cnd(c: &mut Cpu, inp: u32) -> u32 {
    if libdev_vu1_is_running(c) {
        return 0;
    }
    for i in 0..32u32 {
        let q = c.bus.read128(inp.wrapping_add(16 * i));
        vu1_put(c, 0x400 + i, words(q));
    }
    for (off, reg) in VU1_WORD_REGS {
        let v = c.lwu(inp.wrapping_add(off)) as u32;
        vu1_put(c, reg, [v, 0, 0, 0]);
    }
    for i in 0..16u32 {
        let v = c.lhu(inp.wrapping_add(VU1_VI_BASE + 2 * i)) as u32;
        vu1_put(c, 0x420 + i, [v, 0, 0, 0]);
    }
    1
}

// ---------------------------------------------------------------------------------------------
// libgraph

/// `sceGsResetGraph(mode, dx, dy, inter)` (0x3fd910; the arguments are `short`s): mode 1 resets
/// the GS CSR; mode 0 publishes the display size and interlace in the graph parameter block,
/// tears the vsync handler down (if one is registered) and reprograms the CRT; mode 5
/// republishes and reprograms without the teardown; other modes do nothing. Returns what
/// `SetGsCrt` returns (the tail call), else 0.
pub fn sce_gs_reset_graph(c: &mut Cpu, mode: i32, dx: i32, dy: i32, inter: i32) -> R<u32> {
    if mode == 1 {
        c.sd(GS_CSR, 0x100);
        return Ok(0);
    }
    let set_crt = |c: &mut Cpu| {
        gcall(
            c,
            SET_GS_CRT,
            [(dx & 1) as u32, (dy & 0xff) as u32, (inter & 1) as u32],
        )
    };
    let interlaced = (inter != 0) as u64;
    if mode == 5 {
        let p = crate::frame_state::call_get_gparam(c)?;
        let csr = c.ld(GS_CSR);
        c.sh(p.wrapping_add(4), interlaced);
        c.sh(p, dx as u64);
        c.sh(p.wrapping_add(2), dy as u64);
        c.sh(p.wrapping_add(6), (csr >> 16) & 0xff);
        return set_crt(c);
    }
    if mode == 0 {
        let p = crate::frame_state::call_get_gparam(c)?;
        c.sd(GS_CSR, 0x200);
        c.sh(p, dx as u64);
        let csr = c.ld(GS_CSR);
        c.sh(p.wrapping_add(2), dy as u64);
        c.sh(p.wrapping_add(6), (csr >> 16) & 0xff);
        crate::kernel::call_gs_put_imr_a(c, 0xff00u32)?;
        let handler = lw(c, p.wrapping_add(0x8));
        c.sh(p.wrapping_add(4), interlaced);
        if handler != 0 {
            // DisableIntc(2); RemoveIntcHandler(2, id).
            (c.hooks.irq_enable)(c, false, 2, false);
            let id = lw(c, p.wrapping_add(0xc));
            (c.hooks.remove_handler)(c, false, id as i32);
            sw(c, p.wrapping_add(0xc), 0);
            sw(c, p.wrapping_add(0x8), 0);
        }
        return set_crt(c);
    }
    Ok(0)
}

/// `sceGsResetPath` (0x3fdab0): reset the VIF1 and GIF path: the VU1 reset bit in the COP2
/// FBRST, then one hardware call ([`Hardware::ResetPath`]) for the rest: VIF1 reset with its
/// DMAtag-mismatch error masked, the VIF1 reset codes (the 32-byte packet the old body streamed
/// from 0x451560 into the VIF1 FIFO, which the game never changes), a GIF reset. (The old body set
/// the VU1 reset bit between the VIF1 reset and the codes; the two do not touch each other's
/// state.)
pub fn sce_gs_reset_path(c: &mut Cpu) {
    fbrst_or(c, 0x200);
    (c.hooks.hardware)(c, Hardware::ResetPath);
}

/// One pass budget `sceGsSyncPath(0)` shares between its five stages.
const SYNC_BUDGET: u32 = 0x0100_0000;

/// Whether stage `stage` of `sceGsSyncPath(0)` still sees its part of the path busy: DMA
/// channel 1, DMA channel 2, VIF1 (STAT & 0x1f000003), VU1 (VPU-STAT bit 8), the GIF
/// (STAT & 0xc00).
fn sync_busy(c: &mut Cpu, stage: usize) -> bool {
    match stage {
        0 => lw(c, D1_CHCR) & 0x100 != 0,
        1 => lw(c, D2_CHCR) & 0x100 != 0,
        2 => lw(c, VIF1_STAT) & 0x1f00_0003 != 0,
        3 => vpu_stat(c) & 0x100 != 0,
        _ => lw(c, GIF_STAT) & 0xc00 != 0,
    }
}

/// The timeout message of each stage and the register dump that follows it.
const SYNC_MESSAGES: [u32; 5] = [
    0x0049_7648,
    0x0049_7728,
    0x0049_7758,
    0x0049_7788,
    0x0049_77b0,
];
const SYNC_DUMP: [(u32, u32); 10] = [
    (0x0049_7678, D1_CHCR),
    (0x0049_7688, D1_CHCR + 0x30),
    (0x0049_7698, D1_CHCR + 0x10),
    (0x0049_76a8, D1_CHCR + 0x20),
    (0x0049_76b8, D2_CHCR),
    (0x0049_76c8, D2_CHCR + 0x30),
    (0x0049_76d8, D2_CHCR + 0x10),
    (0x0049_76e8, D2_CHCR + 0x20),
    (0x0049_76f8, VIF1_STAT),
    (0x0049_7710, GIF_STAT),
];

/// `sceGsSyncPath(mode)` (0x3fdb18): with a nonzero `mode`, the busy stages as a bitmask
/// (DMA channel 1: 1, channel 2: 2, VIF1 STAT: 4, VPU-STAT: 8, GIF STAT: 16). With `mode` 0, wait
/// for each stage in turn to go idle within a shared budget of 0x1000000 polls; on a timeout
/// print which stage and the DMA/VIF1/GIF registers (`scePrintf`) and return -1. Returns 0
/// when the path is idle.
pub fn sce_gs_sync_path(c: &mut Cpu, mode: u32) -> R<u32> {
    if mode != 0 {
        let mut mask = 0;
        let d1 = lw(c, D1_CHCR);
        let d2 = lw(c, D2_CHCR);
        let vif1 = lw(c, VIF1_STAT);
        let vpu = vpu_stat(c);
        let gif = lw(c, GIF_STAT);
        if d1 & 0x100 != 0 {
            mask |= 1;
        }
        if d2 & 0x100 != 0 {
            mask |= 2;
        }
        if vif1 & 0x1f00_0003 != 0 {
            mask |= 4;
        }
        if vpu & 0x100 != 0 {
            mask |= 8;
        }
        if gif & 0xc00 != 0 {
            mask |= 16;
        }
        return Ok(mask);
    }
    let mut polls: u32 = 0;
    for stage in 0..5 {
        if !sync_busy(c, stage) {
            continue;
        }
        loop {
            let expired = SYNC_BUDGET < polls;
            polls += 1;
            if expired {
                gcall(c, SCE_PRINTF, [SYNC_MESSAGES[stage]])?;
                for (fmt, reg) in SYNC_DUMP {
                    let v = lw(c, reg);
                    gcall(c, SCE_PRINTF, [fmt, v])?;
                }
                return Ok(u32::MAX);
            }
            if !sync_busy(c, stage) {
                break;
            }
        }
    }
    Ok(0)
}

// ---------------------------------------------------------------------------------------------
// Register adapters (the override table's entries)

/// Leave with `r` as the result, returning to `ra`; nothing when a callee unwound.
fn done(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn libdev_vif0_get_state_a(c: &mut Cpu) {
    adapt(c, libdev_vif0_get_state_a_entry)
}

fn libdev_vif0_get_state_a_entry(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(libdev_vif0_get_state(c)))
}
fn sce_dev_vif0_reset_a(c: &mut Cpu) {
    adapt(c, sce_dev_vif0_reset_a_entry)
}

fn sce_dev_vif0_reset_a_entry(c: &mut Cpu, _: &Args) -> Done {
    sce_dev_vif0_reset(c);
    Ok(Out::VOID)
}
fn sce_dev_vif0_continue_a(c: &mut Cpu) {
    adapt(c, sce_dev_vif0_continue_a_entry)
}

fn sce_dev_vif0_continue_a_entry(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(sce_dev_vif0_continue(c)))
}
fn sce_dev_vif0_pause_a(c: &mut Cpu) {
    adapt(c, sce_dev_vif0_pause_a_entry)
}

fn sce_dev_vif0_pause_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let mode = a.w(0);
    Ok(Out::word(sce_dev_vif0_pause(c, mode)))
}
fn sce_dev_vif0_get_cnd_a(c: &mut Cpu) {
    adapt(c, sce_dev_vif0_get_cnd_a_entry)
}

fn sce_dev_vif0_get_cnd_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let out = a.w(0);
    Ok(Out::word(sce_dev_vif0_get_cnd(c, out)))
}
fn libdev_vu0_is_running_a(c: &mut Cpu) {
    adapt(c, libdev_vu0_is_running_a_entry)
}

fn libdev_vu0_is_running_a_entry(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(libdev_vu0_is_running(c) as u32))
}
fn libdev_vu0_get_state_a(c: &mut Cpu) {
    adapt(c, libdev_vu0_get_state_a_entry)
}

fn libdev_vu0_get_state_a_entry(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(libdev_vu0_get_state(c)))
}
fn sce_dev_vu0_reset_a(c: &mut Cpu) {
    adapt(c, sce_dev_vu0_reset_a_entry)
}

fn sce_dev_vu0_reset_a_entry(c: &mut Cpu, _: &Args) -> Done {
    sce_dev_vu0_reset(c);
    Ok(Out::VOID)
}
fn sce_dev_vu0_exec_a(c: &mut Cpu) {
    adapt(c, sce_dev_vu0_exec_a_entry)
}

fn sce_dev_vu0_exec_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let tpc = a.w(0);
    sce_dev_vu0_exec(c, tpc);
    Ok(Out::VOID)
}
fn sce_dev_vu0_get_tpc_a(c: &mut Cpu) {
    adapt(c, sce_dev_vu0_get_tpc_a_entry)
}

fn sce_dev_vu0_get_tpc_a_entry(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(sce_dev_vu0_get_tpc(c)))
}
fn sce_dev_vu0_continue_a(c: &mut Cpu) {
    adapt(c, sce_dev_vu0_continue_a_entry)
}

fn sce_dev_vu0_continue_a_entry(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(sce_dev_vu0_continue(c)))
}
fn sce_dev_vu0_pause_a(c: &mut Cpu) {
    adapt(c, sce_dev_vu0_pause_a_entry)
}

fn sce_dev_vu0_pause_a_entry(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(sce_dev_vu0_pause(c)))
}
fn sce_dev_vu0_get_cnd_a(c: &mut Cpu) {
    adapt(c, sce_dev_vu0_get_cnd_a_entry)
}

fn sce_dev_vu0_get_cnd_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let out = a.w(0);
    Ok(Out::word(sce_dev_vu0_get_cnd(c, out)))
}
fn sce_dev_vu0_put_cnd_a(c: &mut Cpu) {
    adapt(c, sce_dev_vu0_put_cnd_a_entry)
}

fn sce_dev_vu0_put_cnd_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let inp = a.w(0);
    Ok(Out::word(sce_dev_vu0_put_cnd(c, inp)))
}
fn libdev_vu1_is_running_a(c: &mut Cpu) {
    adapt(c, libdev_vu1_is_running_a_entry)
}

fn libdev_vu1_is_running_a_entry(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(libdev_vu1_is_running(c) as u32))
}
fn libdev_vu1_put_reg_a(c: &mut Cpu) {
    let (reg, val) = (arg(c, 0), arg(c, 1));
    libdev_vu1_put_reg(c, reg, val);
    ret(c);
}
fn libdev_vu1_get_reg_a(c: &mut Cpu) {
    let (out, reg) = (arg(c, 0), arg(c, 1));
    let r = libdev_vu1_get_reg(c, out, reg);
    set_ret(c, r);
    ret(c);
}
fn sce_dev_vu1_reset_a(c: &mut Cpu) {
    adapt(c, sce_dev_vu1_reset_a_entry)
}

fn sce_dev_vu1_reset_a_entry(c: &mut Cpu, _: &Args) -> Done {
    sce_dev_vu1_reset(c);
    Ok(Out::VOID)
}
fn sce_dev_vu1_pause_a(c: &mut Cpu) {
    adapt(c, sce_dev_vu1_pause_a_entry)
}

fn sce_dev_vu1_pause_a_entry(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(sce_dev_vu1_pause(c)))
}
fn sce_dev_vu1_continue_a(c: &mut Cpu) {
    adapt(c, sce_dev_vu1_continue_a_entry)
}

fn sce_dev_vu1_continue_a_entry(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(sce_dev_vu1_continue(c)))
}
fn libdev_vu1_get_state_a(c: &mut Cpu) {
    adapt(c, libdev_vu1_get_state_a_entry)
}

fn libdev_vu1_get_state_a_entry(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(libdev_vu1_get_state(c)))
}
fn sce_dev_vu1_exec_a(c: &mut Cpu) {
    adapt(c, sce_dev_vu1_exec_a_entry)
}

fn sce_dev_vu1_exec_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let tpc = a.w(0);
    sce_dev_vu1_exec(c, tpc);
    Ok(Out::VOID)
}
fn sce_dev_vu1_get_tpc_a(c: &mut Cpu) {
    adapt(c, sce_dev_vu1_get_tpc_a_entry)
}

fn sce_dev_vu1_get_tpc_a_entry(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(sce_dev_vu1_get_tpc(c)))
}
fn sce_dev_vu1_get_cnd_a(c: &mut Cpu) {
    adapt(c, sce_dev_vu1_get_cnd_a_entry)
}

fn sce_dev_vu1_get_cnd_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let out = a.w(0);
    Ok(Out::word(sce_dev_vu1_get_cnd(c, out)))
}
fn sce_dev_vu1_put_cnd_a(c: &mut Cpu) {
    adapt(c, sce_dev_vu1_put_cnd_a_entry)
}

fn sce_dev_vu1_put_cnd_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let inp = a.w(0);
    Ok(Out::word(sce_dev_vu1_put_cnd(c, inp)))
}
fn sce_gs_reset_graph_a(c: &mut Cpu) {
    // The four arguments are `short`s: only their low halfwords count.
    let h = |c: &Cpu, i: usize| arg(c, i) as u16 as i16 as i32;
    let (mode, dx, dy, inter) = (h(c, 0), h(c, 1), h(c, 2), h(c, 3));
    let ra = c.g[RA][0];
    let r = sce_gs_reset_graph(c, mode, dx, dy, inter);
    done(c, ra, r);
}
fn sce_gs_reset_path_a(c: &mut Cpu) {
    adapt(c, sce_gs_reset_path_a_entry)
}

fn sce_gs_reset_path_a_entry(c: &mut Cpu, _: &Args) -> Done {
    sce_gs_reset_path(c);
    Ok(Out::VOID)
}
fn sce_gs_sync_path_a(c: &mut Cpu) {
    adapt(c, sce_gs_sync_path_a_entry)
}

fn sce_gs_sync_path_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let mode = a.w(0);
    Ok(Out::word(sce_gs_sync_path(c, mode)?))
}

/// The replacements of this unit: (address, register adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x003f_d910, sce_gs_reset_graph_a, "sceGsResetGraph"),
    (0x003f_dab0, sce_gs_reset_path_a, "sceGsResetPath"),
    (0x003f_db18, sce_gs_sync_path_a, "sceGsSyncPath"),
    (0x003f_e678, libdev_vu0_is_running_a, "libdev_Vu0IsRunning"),
    (0x003f_e690, sce_dev_vu0_reset_a, "sceDevVu0Reset"),
    (0x003f_e6a8, sce_dev_vu0_pause_a, "sceDevVu0Pause"),
    (0x003f_e708, sce_dev_vu0_continue_a, "sceDevVu0Continue"),
    (0x003f_e7d8, libdev_vu0_get_state_a, "libdev_Vu0GetState"),
    (0x003f_e818, sce_dev_vu0_exec_a, "sceDevVu0Exec"),
    (0x003f_e828, sce_dev_vu0_get_tpc_a, "sceDevVu0GetTpc"),
    (0x003f_e838, sce_dev_vu0_get_cnd_a, "sceDevVu0GetCnd"),
    (0x003f_e998, sce_dev_vu0_put_cnd_a, "sceDevVu0PutCnd"),
    (0x003f_eb08, libdev_vu1_is_running_a, "libdev_Vu1IsRunning"),
    (0x003f_eb38, libdev_vu1_put_reg_a, "libdev_Vu1PutReg"),
    (0x003f_eb78, libdev_vu1_get_reg_a, "libdev_Vu1GetReg"),
    (0x003f_ebc0, sce_dev_vu1_reset_a, "sceDevVu1Reset"),
    (0x003f_ebd8, sce_dev_vu1_pause_a, "sceDevVu1Pause"),
    (0x003f_ec38, sce_dev_vu1_continue_a, "sceDevVu1Continue"),
    (0x003f_ed08, libdev_vu1_get_state_a, "libdev_Vu1GetState"),
    (0x003f_ed50, sce_dev_vu1_exec_a, "sceDevVu1Exec"),
    (0x003f_ed60, sce_dev_vu1_get_tpc_a, "sceDevVu1GetTpc"),
    (0x003f_ed88, sce_dev_vu1_get_cnd_a, "sceDevVu1GetCnd"),
    (0x003f_ef18, sce_dev_vu1_put_cnd_a, "sceDevVu1PutCnd"),
    (0x003f_f060, sce_dev_vif0_reset_a, "sceDevVif0Reset"),
    (0x003f_f088, sce_dev_vif0_pause_a, "sceDevVif0Pause"),
    (0x003f_f0f0, sce_dev_vif0_continue_a, "sceDevVif0Continue"),
    (0x003f_f160, libdev_vif0_get_state_a, "libdev_Vif0GetState"),
    (0x003f_f1b0, sce_dev_vif0_get_cnd_a, "sceDevVif0GetCnd"),
];

// ---------------------------------------------------------------------------------------------
// Tests: the boundary oracle against the generated bodies (`--features ee-reference`). Every
// function runs under `bt!`: both sides finish with `dump`, which writes the result (for the
// functions that return one) and the hardware state the RAM compare cannot see (VU0 and VU1
// registers, VU0 data memory, VIF0/VIF1 and DMA state) into RAM, so the boundary compare covers
// it. The generated bodies' calls to the other functions of this file are dropped from the
// compared calls (the typed side calls them directly).
#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, Map};
    use crate::difftest::{DATA, fill};
    use ssx3_ps2::platform::machine_of;

    const SEEDS: u32 = 200;
    /// Scratch buffers: random words, the VU context buffer (0x23c bytes), the VIF0 context
    /// buffer (0x38 bytes) and the state dump.
    const BUF: u32 = DATA + 0x100;
    const CND_BUF: u32 = DATA + 0x400;
    const VIF_CND_BUF: u32 = DATA + 0x700;
    const OUT: u32 = DATA + 0x8000;

    const VIF1_FBRST: u32 = 0x1000_3c10;
    const VIF1_FIFO: u32 = 0x1000_5000;
    /// The 32-byte reset packet the old `sceGsResetPath` streamed into the VIF1 FIFO, and the
    /// codes the game holds there (STCYCL 4/4, STMASK 0, STMOD 0, MSKPATH3 0, BASE 0, OFFSET 0,
    /// ITOP 0), which [`Hardware::ResetPath`] sends.
    const RESET_PACKET: u32 = 0x0045_1560;
    const RESET_CODES: [u32; 8] = [
        0x0100_0404,
        0x2000_0000,
        0,
        0x0500_0000,
        0x0600_0000,
        0x0300_0000,
        0x0200_0000,
        0x0400_0000,
    ];

    /// The typed side of a function that makes hardware calls: run `f` with the calls recorded,
    /// and check they are exactly `want`.
    fn with_ops(c: &mut Cpu, f: fn(&mut Cpu), want: &[Hardware]) {
        fakes::record_hardware(c);
        f(c);
        assert_eq!(fakes::take_hardware(), want);
    }

    /// The functions of this file the generated bodies call: not compared as calls.
    const UNIT: [u32; 11] = [
        0x003f_e678,
        0x003f_e7d8,
        0x003f_e818,
        0x003f_e828,
        0x003f_eb08,
        0x003f_eb38,
        0x003f_eb78,
        0x003f_ed08,
        0x003f_ed50,
        0x003f_ed60,
        0x003f_f160,
    ];

    fn unit_map(c: &mut Cpu, r: &[u64; 7]) -> Map {
        if UNIT.contains(&(r[0] as u32)) {
            return Map::Drop(0);
        }
        fakes::kernel_map(c, r)
    }

    /// The result (low word of `v0`, when `with_v0`) and the hardware state, into RAM at [`OUT`].
    fn dump(c: &mut Cpu, with_v0: bool) {
        let mut w: Vec<u64> = vec![if with_v0 { c.g[V0][0] as u32 as u64 } else { 0 }];
        for i in 0..32 {
            let v = c.vu0().vf(i);
            w.extend(v.iter().map(|&x| x as u64));
        }
        for reg in (0..=18).chain(20..=22).chain(26..=29) {
            w.push(c.vu0().read_ctrl(reg) as u64);
        }
        let hash = |d: &[u8]| {
            d.iter()
                .fold(0u64, |h, &b| h.wrapping_mul(131).wrapping_add(b as u64))
        };
        let m = machine_of(&mut c.bus.plat);
        let (v0, v1) = (&m.hw.vu0, &m.hw.vu1);
        w.extend([
            v0.fbrst as u64,
            v0.running as u64,
            v0.peer_running as u64,
            v0.cmsar0 as u64,
            v0.tpc as u64,
            v0.cmsar1_request.map_or(u64::MAX, |v| v as u64),
            hash(&v0.data),
            v1.fbrst as u64,
            v1.running as u64,
            v1.tpc as u64,
            v1.cmsar0 as u64,
        ]);
        for v in [&m.hw.vif0, &m.hw.vif1] {
            w.extend(
                [
                    v.stat, v.err, v.mark, v.cycle, v.mode, v.num, v.mask, v.code, v.itops, v.itop,
                    v.base, v.ofst, v.tops, v.top,
                ]
                .map(|x| x as u64),
            );
            w.extend(v.row.iter().chain(v.col.iter()).map(|&x| x as u64));
        }
        w.extend([m.hw.ch[1].chcr, m.hw.ch[2].chcr, m.hw.gif_ctrl].map(|x| x as u64));
        for (i, x) in w.iter().enumerate() {
            c.bus.write64(OUT + 8 * i as u32, *x);
        }
    }

    /// The boundary test of one function: `$gen` the generated twin, `$typed` the adapter (or a
    /// test adapter), `$v0` whether the result is compared.
    macro_rules! bt {
        ($gen:path, $typed:path, $v0:expr, $seeds:expr, $setup:expr) => {{
            fn new(c: &mut Cpu) {
                $typed(c);
                dump(c, $v0);
            }
            fakes::boundary_mapped(new, $seeds, $setup, unit_map, &[]);
        }};
    }

    fn ram0(c: &mut Cpu) {
        c.bus.write32(0, 0x5a5a_a5a5);
    }

    fn running(c: &mut Cpu, vu0: bool, vu1: bool) {
        let m = machine_of(&mut c.bus.plat);
        m.hw.vu0.running = vu0;
        m.hw.vu0.peer_running = vu1;
    }

    /// Both flags from `seed % 4`: none, VU0, VU1, both.
    fn running_of(c: &mut Cpu, seed: u32) {
        let (a, b) = match seed % 4 {
            1 => (true, false),
            2 => (false, true),
            3 => (true, true),
            _ => (false, false),
        };
        running(c, a, b);
    }

    /// VIF0 in the run state `state` (0 idle; otherwise stalled with a NOP qword in the FIFO
    /// and a stall (1), wait (2), error (3) or no (4) bit in STAT, picked by `pick`).
    fn vif0_in_state(c: &mut Cpu, state: u32, pick: u32) {
        if state == 0 {
            return;
        }
        c.bus.write32(VIF0_FBRST, 4);
        c.bus.write128(0x1000_4000, 0);
        let stat = match state {
            1 => [0x100, 0x200, 0x400][pick as usize % 3],
            2 => [0x4, 0x8][pick as usize % 2],
            3 => [0x1000, 0x2000][pick as usize % 2],
            _ => 0,
        };
        machine_of(&mut c.bus.plat).hw.vif0.stat = stat;
    }

    fn vif1_fifo_stalled(c: &mut Cpu, q: u128) {
        c.bus.write32(VIF1_FBRST, 4);
        c.bus.write128(VIF1_FIFO, q);
    }

    fn at(c: &mut Cpu, seed: u32, salt: u64, pc: u32) -> crate::difftest::Rng {
        let r = fakes::machine(c, seed, salt, 0);
        c.pc = pc;
        r
    }

    // ---- states forced through the generated callee's override slot (the machine's VPU status
    // only ever reports idle and "running"), and the typed side given the same state ----

    const STATE_GATE: u32 = DATA + 0x6000;
    const STATE_MAGIC: u32 = 0x5653_5441;
    const FORCED_STATE: u32 = DATA + 0x6004;

    fn fake_vu0_get_state(c: &mut Cpu) {
        if c.bus.read32(STATE_GATE) != STATE_MAGIC {
            return fakes::fall_back(c);
        }
        c.g[V0][0] = c.bus.read32(FORCED_STATE) as u64;
        ret(c);
    }

    fn fake_vu1_get_state(c: &mut Cpu) {
        if c.bus.read32(STATE_GATE) != STATE_MAGIC {
            return fakes::fall_back(c);
        }
        c.g[V0][0] = c.bus.read32(FORCED_STATE) as u64;
        ret(c);
    }

    fn forced_vu_state(c: &mut Cpu, state: Option<u32>) {
        fakes::hook(0x003f_e7d8, fake_vu0_get_state);
        fakes::hook(0x003f_ed08, fake_vu1_get_state);
        if let Some(state) = state {
            c.bus.write32(STATE_GATE, STATE_MAGIC);
            c.bus.write32(FORCED_STATE, state);
        }
    }

    fn forced(c: &mut Cpu) -> Option<u32> {
        (c.bus.read32(STATE_GATE) == STATE_MAGIC).then(|| c.bus.read32(FORCED_STATE))
    }

    fn vu0_continue_f(c: &mut Cpu) {
        let r = match forced(c) {
            Some(s) => vu0_continue_at(c, s),
            None => sce_dev_vu0_continue(c),
        };
        set_ret(c, r);
        ret(c);
    }
    fn vu0_pause_f(c: &mut Cpu) {
        let r = match forced(c) {
            Some(s) => vu0_pause_at(c, s),
            None => sce_dev_vu0_pause(c),
        };
        set_ret(c, r);
        ret(c);
    }
    fn vu1_continue_f(c: &mut Cpu) {
        let r = match forced(c) {
            Some(s) => vu1_continue_at(c, s),
            None => sce_dev_vu1_continue(c),
        };
        set_ret(c, r);
        ret(c);
    }
    fn vu1_pause_f(c: &mut Cpu) {
        let r = match forced(c) {
            Some(s) => vu1_pause_at(c, s),
            None => sce_dev_vu1_pause(c),
        };
        set_ret(c, r);
        ret(c);
    }

    // ---- VIF0 ----

    /// States 0-4 (`seed % 5`), every STAT bit variant. Reaches all five results.
    #[test]
    fn vif0_get_state() {
        bt!(
            ssx3_game_base::difftest::fakes::deleted_body,
            libdev_vif0_get_state_a,
            true,
            60,
            &|c, seed| {
                at(c, seed, 0x1248_000f, 0x003f_f160);
                ram0(c);
                vif0_in_state(c, seed % 5, seed / 5);
            }
        );
    }

    /// Idle, stalled (state 1: FBRST gets 8, returns 1), other states (0).
    #[test]
    fn vif0_continue() {
        bt!(
            ssx3_game_base::difftest::fakes::deleted_body,
            sce_dev_vif0_continue_a,
            true,
            60,
            &|c, seed| {
                at(c, seed, 0x1248_000e, 0x003f_f0f0);
                vif0_in_state(c, seed % 5, seed / 5);
            }
        );
    }

    /// States 0-4 with registers zero or random and a pre-filled buffer: the full capture
    /// (states 0, 1) and the early 0 (states 2-4).
    #[test]
    fn vif0_get_cnd() {
        bt!(
            ssx3_game_base::difftest::fakes::deleted_body,
            sce_dev_vif0_get_cnd_a,
            true,
            SEEDS,
            &|c, seed| {
                let mut r = at(c, seed, 0x1248_0010, 0x003f_f1b0);
                c.g[A0][0] = VIF_CND_BUF as u64;
                fill(c, &mut r, VIF_CND_BUF, 14);
                ram0(c);
                vif0_in_state(c, seed % 5, seed / 5);
                if seed / 10 % 2 == 1 {
                    let v = &mut machine_of(&mut c.bus.plat).hw.vif0;
                    for (i, w) in v.row.iter_mut().chain(v.col.iter_mut()).enumerate() {
                        *w = r.next_u32() ^ i as u32;
                    }
                    for w in [&mut v.mask, &mut v.code, &mut v.itops, &mut v.mark] {
                        *w = r.next_u32();
                    }
                    for w in [&mut v.num, &mut v.err, &mut v.mode, &mut v.itop] {
                        *w = r.next_u32();
                    }
                    v.cycle = r.next_u32() | 0x100;
                }
            }
        );
    }

    /// States 0-4 times modes 0, 1, 2, 5: idle and just stalled (0), the FBRST writes of modes
    /// 0 and 1, no write for other modes (1).
    #[test]
    fn vif0_pause() {
        bt!(
            ssx3_game_base::difftest::fakes::deleted_body,
            sce_dev_vif0_pause_a,
            true,
            SEEDS,
            &|c, seed| {
                at(c, seed, 0x1248_000d, 0x003f_f088);
                c.g[A0][0] = [0, 1, 2, 5][seed as usize % 4] as u64;
                ram0(c);
                vif0_in_state(c, seed / 4 % 5, seed / 20);
            }
        );
    }

    /// No arguments, no branches: one `ResetVif0`; VIF0 (FBRST, ERR) is in the dump. VIF0 starts
    /// in each run state, so the reset has something to clear.
    #[test]
    fn vif0_reset() {
        fn typed(c: &mut Cpu) {
            with_ops(c, sce_dev_vif0_reset_a, &[Hardware::ResetVif0]);
        }
        bt!(
            ssx3_game_base::difftest::fakes::deleted_body,
            typed,
            false,
            10,
            &|c, seed| {
                at(c, seed, 0x1248_000c, 0x003f_f060);
                vif0_in_state(c, seed % 5, seed / 5);
            }
        );
    }

    // ---- VU0 ----

    /// VU0/VU1 running flags (the VPU status reports idle and running; the other states are
    /// checked through `status_decoders`).
    #[test]
    fn vu0_get_state() {
        bt!(
            ssx3_game_base::difftest::fakes::deleted_body,
            libdev_vu0_get_state_a,
            true,
            12,
            &|c, seed| {
                at(c, seed, 0x1249_0005, 0x003f_e7d8);
                running(c, seed % 3 == 1, seed % 2 == 1);
            }
        );
    }

    #[test]
    fn vu0_is_running() {
        bt!(
            ssx3_game_base::difftest::fakes::deleted_body,
            libdev_vu0_is_running_a,
            true,
            12,
            &|c, seed| {
                at(c, seed, 0x1249_0009, 0x003f_e678);
                running_of(c, seed);
            }
        );
    }

    /// The decoders of the VPU status word over every value of its low 12 bits, against the old
    /// bodies' bit tests written out: the machine only ever reports 0, 1, 0x100 and 0x101, so
    /// the other states are checked here.
    #[test]
    fn status_decoders() {
        for s in 0..0x1000u32 {
            let b = |bit: u32| s & (1 << bit) != 0;
            // libdev_Vu0GetState: bit 1, then bit 2, then bit 3, then bit 0 shifted up.
            let v0 = if b(1) {
                1
            } else if b(2) {
                2
            } else if b(3) {
                3
            } else {
                (s & 1) << 2
            };
            assert_eq!(vu0_state_of(s), v0, "vu0 state {s:#x}");
            // libdev_Vu1GetState: bit 9, bit 10, bit 11, then bit 8.
            let v1 = if b(9) {
                1
            } else if b(10) {
                2
            } else if b(11) {
                3
            } else if b(8) {
                4
            } else {
                0
            };
            assert_eq!(vu1_state_of(s), v1, "vu1 state {s:#x}");
            // libdev_Vu0IsRunning: `((s & 0xf) ^ 1) < 1`; libdev_Vu1IsRunning: low nibble 1, or
            // `((s & 0xf00) ^ 0x100) == 0`.
            assert_eq!(vu0_running_of(s), ((s & 0xf) ^ 1) < 1);
            assert_eq!(
                vu1_running_of(s),
                (s & 0xf) == 1 || ((s & 0xf00) ^ 0x100) == 0
            );
        }
    }

    /// `seed % 2`: VU0 running (state 4: 0); not running with the forced states 1-3 (the
    /// GetTpc/Exec leg restarts VU0, returns 1), 0 and 4-6 (0). CMSAR0 and TPC are in the dump.
    #[test]
    fn vu0_continue() {
        bt!(
            ssx3_game_base::difftest::fakes::deleted_body,
            vu0_continue_f,
            true,
            SEEDS,
            &|c, seed| {
                at(c, seed, 0x1249_0006, 0x003f_e708);
                running(c, seed % 2 == 1, false);
                forced_vu_state(
                    c,
                    (seed / 2 % 2 == 1).then_some([1, 2, 3, 0, 5][seed as usize / 4 % 5]),
                );
            }
        );
    }

    /// Zero and random TPCs: CMSAR0 and the (instantly finished) microprogram run.
    #[test]
    fn vu0_exec() {
        bt!(
            ssx3_game_base::difftest::fakes::deleted_body,
            sce_dev_vu0_exec_a,
            false,
            60,
            &|c, seed| {
                let mut r = at(c, seed, 0x1249_0004, 0x003f_e818);
                c.g[A0][0] = if seed % 3 == 0 {
                    0
                } else {
                    r.next_u32() as u64
                };
            }
        );
    }

    /// VU0 running or not, VU1 flag on or off: the early 0 and the full capture (the VF stores
    /// at guest 0..0x1ff, the control words and VI halfwords into the buffer).
    #[test]
    fn vu0_get_cnd() {
        bt!(
            ssx3_game_base::difftest::fakes::deleted_body,
            sce_dev_vu0_get_cnd_a,
            true,
            100,
            &|c, seed| {
                at(c, seed, 0x1249_0002, 0x003f_e838);
                c.g[A0][0] = CND_BUF as u64;
                running_of(c, seed);
            }
        );
    }

    #[test]
    fn vu0_get_tpc() {
        bt!(
            ssx3_game_base::difftest::fakes::deleted_body,
            sce_dev_vu0_get_tpc_a,
            true,
            12,
            &|c, seed| {
                at(c, seed, 0x1249_0003, 0x003f_e828);
            }
        );
    }

    /// Running flag and forced states 1-3 (the table's arms, random per state), 0, 4, 5-6:
    /// every arm (break: FBRST bit 0, yes, no) and the states past the table.
    #[test]
    fn vu0_pause() {
        const ARMS: [u32; 3] = [VU0_ARM_BREAK, VU0_ARM_YES, VU0_ARM_NO];
        bt!(
            ssx3_game_base::difftest::fakes::deleted_body,
            vu0_pause_f,
            true,
            SEEDS,
            &|c, seed| {
                at(c, seed, 0x1249_0007, 0x003f_e6a8);
                running(c, seed / 5 % 2 == 1, false);
                forced_vu_state(
                    c,
                    (seed / 10 % 4 == 3).then_some([1, 2, 3, 5, 6][seed as usize / 40 % 5]),
                );
                for s in 0..6u32 {
                    c.bus
                        .write32(VU0_PAUSE_TABLE + 4 * s, ARMS[(seed + s) as usize % 3]);
                }
            }
        );
    }

    /// VU0 running (flags `seed % 4`): early 0 or the full restore from random words.
    #[test]
    fn vu0_put_cnd() {
        bt!(
            ssx3_game_base::difftest::fakes::deleted_body,
            sce_dev_vu0_put_cnd_a,
            true,
            100,
            &|c, seed| {
                let mut r = at(c, seed, 0x1249_0001, 0x003f_e998);
                c.g[A0][0] = CND_BUF as u64;
                fill(c, &mut r, CND_BUF, 0x8e);
                running_of(c, seed);
            }
        );
    }

    #[test]
    fn vu0_reset() {
        bt!(
            ssx3_game_base::difftest::fakes::deleted_body,
            sce_dev_vu0_reset_a,
            false,
            8,
            &|c, seed| {
                at(c, seed, 0x1249_0008, 0x003f_e690);
            }
        );
    }

    // ---- VU1 ----

    /// Register indices across the VU1 range into a scratch buffer, VU0 data memory random.
    #[test]
    fn vu1_get_reg() {
        const REGS: [u32; 8] = [0, 0x400, 0x420, 0x430, 0x431, 0x437, 0x43a, 0xffff];
        bt!(
            ssx3_game_base::difftest::fakes::deleted_body,
            libdev_vu1_get_reg_a,
            true,
            64,
            &|c, seed| {
                let mut r = at(c, seed, 0x1248_0003, 0x003f_eb78);
                c.g[A1][0] = REGS[seed as usize % REGS.len()] as u64;
                c.g[A0][0] = BUF as u64;
                for w in c.bus.vu0_data.chunks_mut(4) {
                    w.copy_from_slice(&r.next_u32().to_le_bytes());
                }
            }
        );
    }

    /// Register indices across the range, random 16-byte values; VU0 data memory (in the dump)
    /// must match.
    #[test]
    fn vu1_put_reg() {
        const REGS: [u32; 8] = [0, 1, 0x42, 0x3ff, 0x400, 0x420, 0x430, 0x437];
        bt!(
            ssx3_game_base::difftest::fakes::deleted_body,
            libdev_vu1_put_reg_a,
            false,
            64,
            &|c, seed| {
                let mut r = at(c, seed, 0x1248_0002, 0x003f_eb38);
                c.g[A0][0] = REGS[seed as usize % REGS.len()] as u64;
                c.g[A1][0] = BUF as u64;
                fill(c, &mut r, BUF, 4);
            }
        );
    }

    #[test]
    fn vu1_get_state() {
        bt!(
            ssx3_game_base::difftest::fakes::deleted_body,
            libdev_vu1_get_state_a,
            true,
            12,
            &|c, seed| {
                at(c, seed, 0x1248_0007, 0x003f_ed08);
                running(c, seed % 3 == 1, seed % 2 == 1);
            }
        );
    }

    #[test]
    fn vu1_is_running() {
        bt!(
            ssx3_game_base::difftest::fakes::deleted_body,
            libdev_vu1_is_running_a,
            true,
            12,
            &|c, seed| {
                at(c, seed, 0x1248_0001, 0x003f_eb08);
                running_of(c, seed);
            }
        );
    }

    /// As `vu0_continue`; the VU1 start request (CMSAR1) is in the dump.
    #[test]
    fn vu1_continue() {
        bt!(
            ssx3_game_base::difftest::fakes::deleted_body,
            vu1_continue_f,
            true,
            SEEDS,
            &|c, seed| {
                at(c, seed, 0x1248_0006, 0x003f_ec38);
                running(c, false, seed % 2 == 1);
                forced_vu_state(
                    c,
                    (seed / 2 % 2 == 1).then_some([1, 2, 3, 0, 5][seed as usize / 4 % 5]),
                );
            }
        );
    }

    #[test]
    fn vu1_exec() {
        bt!(
            ssx3_game_base::difftest::fakes::deleted_body,
            sce_dev_vu1_exec_a,
            false,
            60,
            &|c, seed| {
                let mut r = at(c, seed, 0x1248_0008, 0x003f_ed50);
                c.g[A0][0] = if seed % 3 == 0 {
                    0
                } else {
                    r.next_u32() as u64
                };
            }
        );
    }

    /// VU1 running or not (VU0 flag, VU1 peer flag): the early 0 and the full capture.
    #[test]
    fn vu1_get_cnd() {
        bt!(
            ssx3_game_base::difftest::fakes::deleted_body,
            sce_dev_vu1_get_cnd_a,
            true,
            100,
            &|c, seed| {
                let mut r = at(c, seed, 0x1248_000a, 0x003f_ed88);
                c.g[A0][0] = CND_BUF as u64;
                for w in c.bus.vu0_data.chunks_mut(4) {
                    w.copy_from_slice(&r.next_u32().to_le_bytes());
                }
                running(c, seed % 5 == 1, seed % 2 == 1);
            }
        );
    }

    #[test]
    fn vu1_get_tpc() {
        bt!(
            ssx3_game_base::difftest::fakes::deleted_body,
            sce_dev_vu1_get_tpc_a,
            true,
            16,
            &|c, seed| {
                let mut r = at(c, seed, 0x1248_0009, 0x003f_ed60);
                for w in c.bus.vu0_data.chunks_mut(4) {
                    w.copy_from_slice(&r.next_u32().to_le_bytes());
                }
            }
        );
    }

    #[test]
    fn vu1_pause() {
        const ARMS: [u32; 3] = [VU1_ARM_BREAK, VU1_ARM_YES, VU1_ARM_NO];
        bt!(
            ssx3_game_base::difftest::fakes::deleted_body,
            vu1_pause_f,
            true,
            SEEDS,
            &|c, seed| {
                at(c, seed, 0x1248_0005, 0x003f_ebd8);
                running(c, false, seed / 5 % 2 == 1);
                forced_vu_state(
                    c,
                    (seed / 10 % 4 == 3).then_some([1, 2, 3, 5, 6][seed as usize / 40 % 5]),
                );
                for s in 0..6u32 {
                    c.bus
                        .write32(VU1_PAUSE_TABLE + 4 * s, ARMS[(seed + s) as usize % 3]);
                }
            }
        );
    }

    /// VU1 running (VU0 flag, or the peer flag): early 0 or the full restore from random words;
    /// VU0 data memory is in the dump.
    #[test]
    fn vu1_put_cnd() {
        bt!(
            ssx3_game_base::difftest::fakes::deleted_body,
            sce_dev_vu1_put_cnd_a,
            true,
            100,
            &|c, seed| {
                let mut r = at(c, seed, 0x1248_000b, 0x003f_ef18);
                c.g[A0][0] = CND_BUF as u64;
                fill(c, &mut r, CND_BUF, 0x8f);
                running_of(c, seed);
            }
        );
    }

    #[test]
    fn vu1_reset() {
        bt!(
            ssx3_game_base::difftest::fakes::deleted_body,
            sce_dev_vu1_reset_a,
            false,
            8,
            &|c, seed| {
                at(c, seed, 0x1248_0004, 0x003f_ebc0);
            }
        );
    }

    // ---- libgraph ----

    /// Modes 1 (CSR), 0 (publish, optional vsync teardown, `SetGsCrt`), 5 (publish and
    /// `SetGsCrt`), 2, -1 and 7 (nothing); the interlace argument's low halfword is zero on half
    /// the seeds; `seed % 2 == 0` registers a vsync handler (the teardown arm: `DisableIntc`,
    /// `RemoveIntcHandler`).
    #[test]
    fn gs_reset_graph() {
        bt!(
            ssx3_game_base::difftest::fakes::deleted_body,
            sce_gs_reset_graph_a,
            false,
            SEEDS,
            &|c, seed| {
                let mut r = at(c, seed, 0x1250_0008, 0x003f_d910);
                let mode = [1i32, 0, 5, 2, -1, 7][seed as usize % 6];
                c.g[A0][0] = (mode as u32) as u64;
                c.g[A1][0] = r.next_u32() as u64;
                c.g[A2][0] = r.next_u32() as u64;
                let inter = r.next_u32();
                c.g[A3][0] = if seed / 6 % 2 == 0 {
                    inter & 0xffff_0000
                } else {
                    inter
                } as u64;
                for i in 0..8 {
                    c.bus.write32(GRAPH_PARAM + 4 * i, 0);
                }
                if seed % 2 == 0 {
                    c.bus.write32(GRAPH_PARAM + 0x8, 1);
                    c.bus.write32(GRAPH_PARAM + 0xc, 0x1234);
                }
            }
        );
    }

    /// No arguments, no branches: the COP2 FBRST bit and one `ResetPath`. The old body read
    /// its packet from RAM, so the fixture writes the game's reset codes there ([`RESET_CODES`],
    /// what `ResetPath` sends). FBRST and the VIF/GIF state are in the dump.
    #[test]
    fn gs_reset_path() {
        fn typed(c: &mut Cpu) {
            with_ops(c, sce_gs_reset_path_a, &[Hardware::ResetPath]);
        }
        bt!(
            ssx3_game_base::difftest::fakes::deleted_body,
            typed,
            false,
            40,
            &|c, seed| {
                at(c, seed, 0x1250_0007, 0x003f_dab0);
                for (i, w) in RESET_CODES.into_iter().enumerate() {
                    c.bus.write32(RESET_PACKET + 4 * i as u32, w);
                }
            }
        );
    }

    /// Mode 0 with an idle path (0, no spin, no prints) and nonzero modes with each stage busy
    /// or not (the mask). Not reached here: a wait that ends (a stage busy at the first poll and
    /// idle later needs the hardware to change while the loop polls; the old test reached it with
    /// scheduled events, which native code does not deliver); the timeout is in
    /// `gs_sync_path_timeout`.
    #[test]
    fn gs_sync_path() {
        bt!(
            ssx3_game_base::difftest::fakes::deleted_body,
            sce_gs_sync_path_a,
            true,
            SEEDS,
            &|c, seed| {
                let mut r = at(c, seed, 0x1250_0006, 0x003f_db18);
                ram0(c);
                if seed % 2 == 1 && seed / 2 % 7 == 0 {
                    vif1_fifo_stalled(c, (r.next_u32() as u128) << 64 | 0x0123_4567);
                }
                let m = machine_of(&mut c.bus.plat);
                if seed % 2 == 0 {
                    c.g[A0][0] = 0;
                } else {
                    c.g[A0][0] = 1 + (r.next_u32() % 3) as u64;
                    if seed / 2 % 2 == 0 {
                        m.hw.ch[1].chcr |= 0x100;
                    }
                    if seed / 2 % 3 == 0 {
                        m.hw.ch[2].chcr |= 0x100;
                    }
                    if seed / 2 % 5 == 0 {
                        m.hw.vu0.peer_running = true;
                    }
                }
            }
        );
    }

    /// Mode 0 with one stage busy for good (DMA channel 1, channel 2, a stalled VIF1 FIFO, VU1
    /// running), no cycle budget: the shared 0x1000000-poll budget runs out, the timeout message
    /// and the register dump are printed and -1 is returned. Two seeds per stage (the generated
    /// body takes about 117M cycles per run).
    #[test]
    fn gs_sync_path_timeout() {
        bt!(
            ssx3_game_base::difftest::fakes::deleted_body,
            sce_gs_sync_path_a,
            true,
            8,
            &|c, seed| {
                let mut r = at(c, seed, 0x1250_0026, 0x003f_db18);
                c.g[A0][0] = 0;
                c.next_event = u64::MAX;
                ram0(c);
                match seed % 4 {
                    0 => machine_of(&mut c.bus.plat).hw.ch[1].chcr |= 0x100,
                    1 => machine_of(&mut c.bus.plat).hw.ch[2].chcr |= 0x100,
                    2 => vif1_fifo_stalled(c, (r.next_u32() as u128) << 96 | 0x0123_4567_89ab_cdef),
                    _ => running(c, false, true),
                }
            }
        );
    }
}
