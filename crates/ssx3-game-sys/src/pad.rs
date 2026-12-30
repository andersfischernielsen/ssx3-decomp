//! libpad (`scePad*`, `libpad_*`) as typed Rust (`docs/plans/single-loop.md`, milestone C3,
//! cluster n3).
//!
//! libpad keeps two kinds of state in guest RAM that register-level code (the rest of the
//! library: `scePadRead`, `scePadInit`, `libpad_sendCommandBlock`, ...) still reads, so both keep
//! their address and layout:
//! - the port table at [`PAD_PORTS`]: `0x70` bytes per port, `0x1c` per slot; word `+0` the DMA
//!   buffer, `+4` the actuator command block, `+8` and `+0xc` the command block's SIF words,
//!   `+0x10` the open flag, `+0x14`/`+0x18` two words only `libpad_InitRpc` clears;
//! - the RPC block at [`RPC_BUF`] (`0x80` bytes, request and reply in one) with the client at
//!   `CLIENT`.
//!
//! Every function here is a thin typed wrapper around `sceSifCallRpc` and the DMA buffer
//! (`libpad_GetDmaBuffer`, the newest of the two `0x80`-byte frames of a slot). The RPC layer
//! answers at once, so no kernel construct was involved and none is needed. Calls into code that
//! is still register-level, and into peers of this unit (`scePadSetReqState`,
//! `scePadGetButtonMask`, `scePadSetButtonInfo`, `libpad_GetDmaBuffer`), go through `gcall` by
//! address so an installed typed peer is reached through the override table.
//!
//! Not reproduced on purpose: cycle charges, the event check at the clear loop's back edge,
//! register garbage, the upper 32 bits of argument registers (arguments are `u32`/`i32`), the
//! stack words of the old frames.

use crate::abi;
use crate::call::{JOB_RA, Unwound, call_ptr, gcall};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::scratch::lend;

type R<T> = Result<T, Unwound>;

// ---------------------------------------------------------------------------
// State (names from the C++ reference `src/seg/seg_2FE810.c`).

/// `libpad_slots[2][4]`: `PAD_PORTS + port * PORT_STRIDE + slot * SLOT_STRIDE`.
pub const PAD_PORTS: u32 = 0x0052_6250;
const PORT_STRIDE: u32 = 0x70;
const SLOT_STRIDE: u32 = 0x1c;
/// `sPadSlot` fields.
const SLOT_DMA_BUF: u32 = 0x0;
const SLOT_ACT_BUF: u32 = 0x4;
const SLOT_F08: u32 = 0x8;
const SLOT_F0C: u32 = 0xc;
const SLOT_OPEN: u32 = 0x10;
const SLOT_F14: u32 = 0x14;
const SLOT_F18: u32 = 0x18;

/// The actuator command blocks (`0x20` bytes per slot, `0x80` per port).
const ACT_BLOCKS: u32 = 0x0052_6340;

/// `libpad_rpcBuffer`: the RPC block (function word at `+0`, arguments after, the reply in place).
pub const RPC_BUF: u32 = 0x0052_6440;
/// `libpad_clients` (the pad RPC client).
const CLIENT: u32 = 0x0052_6200;
/// `libpad_initializedFlag`.
const INITIALIZED: u32 = 0x0045_15c8;
/// `D_004515CC`: nonzero prints diagnostics.
const DEBUG: u32 = 0x0045_15cc;
/// The format strings of `scePadPortOpen`'s diagnostics.
const STR_UNALIGNED: u32 = 0x0049_7920;
const STR_ALREADY_OPEN: u32 = 0x0049_7950;

/// The DMA buffer (one `sPadFrame`) fields.
const FRAME_COUNT: u32 = 0x58;
const FRAME_LEN: u32 = 0x60;
const DMA_CFG: u32 = 0x64;
const DMA_ID: u32 = 0x65;
const DMA_F66: u32 = 0x66;
const DMA_F67: u32 = 0x67;
const DMA_NMODES: u32 = 0x68;
const DMA_MODE: u32 = 0x69;
const DMA_NACT: u32 = 0x6a;
const DMA_STATE: u32 = 0x70;
const DMA_REQ: u32 = 0x71;
const DMA_OK: u32 = 0x72;
/// Actuator table (four 4-byte entries) and mode table (four halfwords).
const DMA_ACT: u32 = 0x30;
const DMA_MODES: u32 = 0x50;
/// The button mask (four bytes).
const DMA_BUTTONS: u32 = 0x79;

// RPC function numbers.
const RPC_SET_MAIN_MODE: u32 = 6;
const RPC_SET_ACT_ALIGN: u32 = 8;
const RPC_SET_BUTTON_INFO: u32 = 10;
const RPC_SET_VREF: u32 = 11;
const RPC_GET_PORT_MAX: u32 = 12;
const RPC_GET_SLOT_MAX: u32 = 13;
const RPC_PORT_CLOSE: u32 = 14;
const RPC_PAD_END: u32 = 15;
const RPC_INIT: u32 = 16;
const RPC_GET_MOD_VERSION: u32 = 18;
const RPC_SET_WARNING_LEVEL: u32 = 20;

// Guest functions called (by address).
const PRINTF: u32 = 0x0042_5c60;
const CALL_RPC: u32 = 0x0042_6d18;
const GET_DMA_BUFFER: u32 = 0x003f_f9a8;

// ---------------------------------------------------------------------------
// Helpers.

fn rd(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

fn rd8(c: &mut Cpu, a: u32) -> u32 {
    c.lbu(a) as u32
}

fn wr8(c: &mut Cpu, a: u32, v: u32) {
    c.sb(a, (v & 0xff) as u64);
}

/// The table entry of a port/slot.
fn slot_entry(port: u32, slot: u32) -> u32 {
    PAD_PORTS
        .wrapping_add(port.wrapping_mul(PORT_STRIDE))
        .wrapping_add(slot.wrapping_mul(SLOT_STRIDE))
}

/// Whether the port/slot is open (nonzero open word).
fn is_open(c: &mut Cpu, port: u32, slot: u32) -> bool {
    rd(c, slot_entry(port, slot).wrapping_add(SLOT_OPEN)) != 0
}

/// `libpad_GetDmaBuffer(port, slot)`: the newest frame.
fn dma_buffer(c: &mut Cpu, port: u32, slot: u32) -> R<u32> {
    gcall(c, GET_DMA_BUFFER, [port, slot])
}

/// `sceSifCallRpc(libpad_clients, 1, 0, buf, 0x80, buf, 0x80, 0, 0)` on the RPC block: whether it
/// succeeded (a non-negative result). The ninth argument travels at the callee's `sp[0]`.
fn call_rpc(c: &mut Cpu) -> R<bool> {
    let regs = [A0, A1, A2, A3, T0, T1, T2, T3];
    let vals = [CLIENT, 1, 0, RPC_BUF, 0x80, RPC_BUF, 0x80, 0];
    for (reg, v) in regs.into_iter().zip(vals) {
        c.g[reg][0] = sx(v);
    }
    lend(c, 0x10, |c, frame| -> R<bool> {
        c.sw(frame, 0);
        call_ptr(c, CALL_RPC, JOB_RA)?;
        Ok((c.g[V0][0] as i64) >= 0)
    })
}

/// A reply word that is 1 sets the request state BUSY (`scePadSetReqState(port, slot, 2)`); the
/// reply word (re-read) is the result.
fn finish_request(c: &mut Cpu, port: u32, slot: u32, reply: u32) -> R<u32> {
    let r = rd(c, RPC_BUF + reply);
    if r == 1 {
        call_set_req_state(c, port, slot, 2)?;
        return Ok(rd(c, RPC_BUF + reply));
    }
    Ok(r)
}

// ---------------------------------------------------------------------------
// The functions.

/// `int libpad_InitRpc(int)` (0x3ff5e8; C++ `libpad_initDriver`): mark every port/slot closed
/// and clear its two words, then RPC 16. The reply word `+0xc`, or 0 when the RPC fails.
pub fn libpad_init_rpc(c: &mut Cpu) -> R<u32> {
    for slot in 0..4 {
        for port in 0..2 {
            let e = slot_entry(port, slot);
            wr(c, e + SLOT_OPEN, 0);
            wr(c, e + SLOT_F18, 0);
            wr(c, e + SLOT_F14, 0);
        }
    }
    wr(c, RPC_BUF, RPC_INIT);
    wr(c, RPC_BUF + 0x10, 0);
    if !call_rpc(c)? {
        return Ok(0);
    }
    Ok(rd(c, RPC_BUF + 0xc))
}

/// `int scePadEnd(void)` (0x3ff688): RPC 15; a reply of 1 clears the initialised flag. The reply
/// word `+0xc`, or 0 when the RPC fails.
pub fn sce_pad_end(c: &mut Cpu) -> R<u32> {
    wr(c, RPC_BUF, RPC_PAD_END);
    if !call_rpc(c)? {
        return Ok(0);
    }
    let r = rd(c, RPC_BUF + 0xc);
    if r == 1 {
        wr(c, INITIALIZED, 0);
    }
    Ok(r)
}

/// `int scePadPortOpen(int port, int slot, void *buf)` (0x3ff708): open `port`/`slot` with the
/// DMA buffer `buf`. 0 when `buf` is not 64-byte aligned or the slot is already open (its open
/// word reads 1), printing first when the debug word is set. Otherwise both `0x80`-byte frames
/// of `buf` are initialised, RPC 1 is sent (`buf` at `+0x10`) and, when it succeeds, the slot is
/// recorded (open, `buf`, its command block, the reply's word 5) and the reply word `+0xc`
/// returned; 0 when the RPC fails.
pub fn sce_pad_port_open(c: &mut Cpu, port: u32, slot: u32, buf: u32) -> R<u32> {
    if buf & 0x3f != 0 {
        if rd(c, DEBUG) != 0 {
            gcall(c, PRINTF, [STR_UNALIGNED, buf])?;
        }
        return Ok(0);
    }
    let entry = slot_entry(port, slot);
    if rd(c, entry + SLOT_OPEN) == 1 {
        if rd(c, DEBUG) != 0 {
            gcall(c, PRINTF, [STR_ALREADY_OPEN, port, slot])?;
        }
        return Ok(0);
    }
    for i in 0..2 {
        let frame = buf.wrapping_add(0x80 * i);
        wr(c, frame + FRAME_COUNT, 0);
        wr8(c, frame + DMA_STATE, 5);
        wr8(c, frame + DMA_REQ, 2);
        wr8(c, frame + DMA_F67, 0);
        ssx3_game_libc::mem::call_memset(c, frame, 0xff, 0x20)?;
        wr(c, frame + FRAME_LEN, 0);
    }
    wr(c, RPC_BUF, 1);
    wr(c, RPC_BUF + 4, port);
    wr(c, RPC_BUF + 8, slot);
    wr(c, RPC_BUF + 0x10, buf);
    if !call_rpc(c)? {
        return Ok(0);
    }
    let act = ACT_BLOCKS.wrapping_add(slot << 5).wrapping_add(port << 7);
    let geometry = rd(c, RPC_BUF + 0x14);
    wr(c, entry + SLOT_OPEN, 1);
    wr(c, act, 0);
    wr(c, entry + SLOT_F0C, 0);
    wr(c, entry + SLOT_F08, geometry);
    wr(c, entry + SLOT_DMA_BUF, buf);
    wr(c, entry + SLOT_ACT_BUF, act);
    Ok(rd(c, RPC_BUF + 0xc))
}

/// `int scePadPortClose(int port, int slot)` (0x3ff8f0): 0 on a closed port; else RPC 14 and,
/// when it succeeds, the open word cleared and the reply word `+0xc` returned (0 when it fails,
/// the port stays open).
pub fn sce_pad_port_close(c: &mut Cpu, port: u32, slot: u32) -> R<u32> {
    if !is_open(c, port, slot) {
        return Ok(0);
    }
    wr(c, RPC_BUF, RPC_PORT_CLOSE);
    wr(c, RPC_BUF + 4, port);
    wr(c, RPC_BUF + 8, slot);
    wr(c, RPC_BUF + 0x10, 1);
    if !call_rpc(c)? {
        return Ok(0);
    }
    wr(c, slot_entry(port, slot) + SLOT_OPEN, 0);
    Ok(rd(c, RPC_BUF + 0xc))
}

/// `int scePadSetReqState(int port, int slot, int state)` (0x3ffc70): 0 on a closed port, else
/// the DMA buffer's request-state byte (`+0x71`) set and 1.
pub fn sce_pad_set_req_state(c: &mut Cpu, port: u32, slot: u32, state: u32) -> R<u32> {
    if !is_open(c, port, slot) {
        return Ok(0);
    }
    let buf = dma_buffer(c, port, slot)?;
    wr8(c, buf.wrapping_add(DMA_REQ), state);
    Ok(1)
}

/// `int scePadGetReqState(int port, int slot)` (0x3ffcd8): 0 on a closed port, else the request
/// state byte (`+0x71`).
pub fn sce_pad_get_req_state(c: &mut Cpu, port: u32, slot: u32) -> R<u32> {
    if !is_open(c, port, slot) {
        return Ok(0);
    }
    let buf = dma_buffer(c, port, slot)?;
    Ok(rd8(c, buf.wrapping_add(DMA_REQ)))
}

/// `int scePadInfoAct(int port, int slot, int id, int kind)` (0x3ffd60): 0 unless the port is
/// open, the frame valid (`+0x72 == 1`) and in a multi-actuator mode (`+0x64 >= 2`), and for an
/// `id` at or past the actuator count (`+0x6a`, signed); `id` -1 gives the count; otherwise
/// `kind` 1..4 gives byte 0..3 of actuator `id`'s word, any other `kind` 0.
pub fn sce_pad_info_act(c: &mut Cpu, port: u32, slot: u32, id: i32, kind: i32) -> R<u32> {
    if !is_open(c, port, slot) {
        return Ok(0);
    }
    let buf = dma_buffer(c, port, slot)?;
    if rd8(c, buf.wrapping_add(DMA_OK)) != 1 {
        return Ok(0);
    }
    if rd8(c, buf.wrapping_add(DMA_CFG)) < 2 {
        return Ok(0);
    }
    let count = rd8(c, buf.wrapping_add(DMA_NACT));
    if id >= count as i32 {
        return Ok(0);
    }
    if id == -1 {
        return Ok(count);
    }
    if !(1..=4).contains(&kind) {
        return Ok(0);
    }
    let at = buf
        .wrapping_add((id as u32) << 2)
        .wrapping_add(DMA_ACT)
        .wrapping_add(kind as u32 - 1);
    Ok(rd8(c, at))
}

/// `int scePadInfoMode(int port, int slot, int term, int offs)` (0x3fffa0): 0 unless the port is
/// open, the frame valid (`+0x72 == 1`) and no request busy (`+0x71 != 2`); then by `term`:
/// 1 the controller id (`+0x65 >> 4`, 0 for 0xf3); 2 the current mode's id (halfword table at
/// `+0x50` indexed by `+0x69`), 3 the current mode index (`+0x69`), 4 the mode count (`+0x68`)
/// for `offs` -1 or mode `offs`'s id (0 past the count); terms 2 to 4 give 0 when `+0x64` is 1.
pub fn sce_pad_info_mode(c: &mut Cpu, port: u32, slot: u32, term: i32, offs: i32) -> R<u32> {
    if !is_open(c, port, slot) {
        return Ok(0);
    }
    let buf = dma_buffer(c, port, slot)?;
    if rd8(c, buf.wrapping_add(DMA_OK)) != 1 {
        return Ok(0);
    }
    if rd8(c, buf.wrapping_add(DMA_REQ)) == 2 {
        return Ok(0);
    }
    let single = |c: &mut Cpu| rd8(c, buf.wrapping_add(DMA_CFG)) == 1;
    Ok(match term {
        1 => {
            let id = rd8(c, buf.wrapping_add(DMA_ID));
            if id == 0xf3 { 0 } else { id >> 4 }
        }
        2 => {
            if single(c) {
                0
            } else {
                let mode = rd8(c, buf.wrapping_add(DMA_MODE));
                let at = buf.wrapping_add(mode << 1).wrapping_add(DMA_MODES);
                c.lhu(at) as u32
            }
        }
        3 => {
            if single(c) {
                0
            } else {
                rd8(c, buf.wrapping_add(DMA_MODE))
            }
        }
        4 => {
            if single(c) {
                0
            } else if offs == -1 {
                rd8(c, buf.wrapping_add(DMA_NMODES))
            } else if offs < rd8(c, buf.wrapping_add(DMA_NMODES)) as i32 {
                let at = buf.wrapping_add((offs as u32) << 1).wrapping_add(DMA_MODES);
                c.lhu(at) as u32
            } else {
                0
            }
        }
        _ => 0,
    })
}

/// `int scePadSetMainMode(int port, int slot, int mode, int lock)` (0x4000d8): RPC 6 with the
/// mode and lock words; the reply word `+0x14` (0 when the RPC fails), after a reply of 1 has
/// set the request BUSY.
pub fn sce_pad_set_main_mode(c: &mut Cpu, port: u32, slot: u32, mode: u32, lock: u32) -> R<u32> {
    wr(c, RPC_BUF + 0xc, mode);
    wr(c, RPC_BUF + 0x10, lock);
    wr(c, RPC_BUF, RPC_SET_MAIN_MODE);
    wr(c, RPC_BUF + 4, port);
    wr(c, RPC_BUF + 8, slot);
    if !call_rpc(c)? {
        return Ok(0);
    }
    finish_request(c, port, slot, 0x14)
}

/// `int scePadSetActAlign(int port, int slot, const unsigned char *align)` (0x400250): RPC 8
/// with the 6 alignment bytes (copied forwards, byte by byte); the reply word `+0x14` (0 when
/// the RPC fails), after a reply of 1 has set the request BUSY.
pub fn sce_pad_set_act_align(c: &mut Cpu, port: u32, slot: u32, align: u32) -> R<u32> {
    wr(c, RPC_BUF, RPC_SET_ACT_ALIGN);
    wr(c, RPC_BUF + 4, port);
    wr(c, RPC_BUF + 8, slot);
    for i in 0..6 {
        let b = rd8(c, align.wrapping_add(i));
        wr8(c, RPC_BUF + 0xc + i, b);
    }
    if !call_rpc(c)? {
        return Ok(0);
    }
    finish_request(c, port, slot, 0x14)
}

/// `int scePadGetButtonMask(int port, int slot)` (0x400328): 0 unless the port is open, the
/// frame valid (`+0x72 == 1`) and in a button mode (`+0x64 >= 2`, `+0x66 >= 2`); then the
/// little-endian word at `+0x79`.
pub fn sce_pad_get_button_mask(c: &mut Cpu, port: u32, slot: u32) -> R<u32> {
    if !is_open(c, port, slot) {
        return Ok(0);
    }
    let buf = dma_buffer(c, port, slot)?;
    if rd8(c, buf.wrapping_add(DMA_OK)) != 1 {
        return Ok(0);
    }
    if rd8(c, buf.wrapping_add(DMA_CFG)) < 2 {
        return Ok(0);
    }
    if rd8(c, buf.wrapping_add(DMA_F66)) < 2 {
        return Ok(0);
    }
    let mut bytes = [0u8; 4];
    for (i, b) in bytes.iter_mut().enumerate() {
        *b = rd8(c, buf.wrapping_add(DMA_BUTTONS + i as u32)) as u8;
    }
    Ok(u32::from_le_bytes(bytes))
}

/// `int scePadSetButtonInfo(int port, int slot, int info)` (0x4003e0): RPC 10 with the mask;
/// the reply word `+0x10` (0 when the RPC fails), after a reply of 1 has set the request BUSY.
pub fn sce_pad_set_button_info(c: &mut Cpu, port: u32, slot: u32, info: u32) -> R<u32> {
    wr(c, RPC_BUF + 0xc, info);
    wr(c, RPC_BUF, RPC_SET_BUTTON_INFO);
    wr(c, RPC_BUF + 4, port);
    wr(c, RPC_BUF + 8, slot);
    if !call_rpc(c)? {
        return Ok(0);
    }
    finish_request(c, port, slot, 0x10)
}

/// `int scePadInfoPressMode(int port, int slot)` (0x400490): 1 when the port is open and
/// `scePadGetButtonMask` is 0x3ffff, else 0.
pub fn sce_pad_info_press_mode(c: &mut Cpu, port: u32, slot: u32) -> R<u32> {
    if !is_open(c, port, slot) {
        return Ok(0);
    }
    let mask = call_get_button_mask(c, port, slot)?;
    Ok((mask == 0x3_ffff) as u32)
}

/// `int scePadEnterPressMode(int port, int slot)` (0x4004f0): on an open port
/// `scePadSetButtonInfo(port, slot, 0xfff)`; otherwise 0.
pub fn sce_pad_enter_press_mode(c: &mut Cpu, port: u32, slot: u32) -> R<u32> {
    if !is_open(c, port, slot) {
        return Ok(0);
    }
    call_set_button_info(c, port, slot, 0xfff)
}

/// `int scePadSetVrefParam(int port, int slot, const unsigned char *param)` (0x4005a0): RPC 11
/// with the 12 bytes of `param` (read whole before they are stored); the reply word `+0x1c`
/// (0 when the RPC fails), after a reply of 1 has set the request BUSY.
pub fn sce_pad_set_vref_param(c: &mut Cpu, port: u32, slot: u32, param: u32) -> R<u32> {
    wr(c, RPC_BUF + 4, port);
    wr(c, RPC_BUF, RPC_SET_VREF);
    wr(c, RPC_BUF + 8, slot);
    let mut bytes = [0u8; 12];
    for (i, b) in bytes.iter_mut().enumerate() {
        *b = rd8(c, param.wrapping_add(i as u32)) as u8;
    }
    for (i, b) in bytes.into_iter().enumerate() {
        wr8(c, RPC_BUF + 0xc + i as u32, b as u32);
    }
    if !call_rpc(c)? {
        return Ok(0);
    }
    finish_request(c, port, slot, 0x1c)
}

/// `int scePadGetPortMax(void)` (0x400670): RPC 12; the reply word `+0xc`, 0 when it fails.
pub fn sce_pad_get_port_max(c: &mut Cpu) -> R<u32> {
    wr(c, RPC_BUF, RPC_GET_PORT_MAX);
    if !call_rpc(c)? {
        return Ok(0);
    }
    Ok(rd(c, RPC_BUF + 0xc))
}

/// `int scePadGetSlotMax(int port)` (0x4006d8): RPC 13 with the port; the reply word `+0xc`,
/// 0 when it fails.
pub fn sce_pad_get_slot_max(c: &mut Cpu, port: u32) -> R<u32> {
    wr(c, RPC_BUF + 4, port);
    wr(c, RPC_BUF, RPC_GET_SLOT_MAX);
    if !call_rpc(c)? {
        return Ok(0);
    }
    Ok(rd(c, RPC_BUF + 0xc))
}

/// `int scePadGetModVersion(void)` (0x400740): RPC 18; the reply word `+0xc`, 0 when it fails.
pub fn sce_pad_get_mod_version(c: &mut Cpu) -> R<u32> {
    wr(c, RPC_BUF, RPC_GET_MOD_VERSION);
    if !call_rpc(c)? {
        return Ok(0);
    }
    Ok(rd(c, RPC_BUF + 0xc))
}

/// `int scePadSetWarningLevel(int level)` (0x4007a8): RPC 20 with the level; the reply word
/// `+8`, 0 when it fails.
pub fn sce_pad_set_warning_level(c: &mut Cpu, level: u32) -> R<u32> {
    wr(c, RPC_BUF + 4, level);
    wr(c, RPC_BUF, RPC_SET_WARNING_LEVEL);
    if !call_rpc(c)? {
        return Ok(0);
    }
    Ok(rd(c, RPC_BUF + 8))
}

// ---------------------------------------------------------------------------
// Register adapters.

/// Run a typed function as a guest function: `ra` survives the calls it makes, the result goes to
/// `v0`, `pc` returns to the caller. An unwound call (a halt) ends it at once.
fn run(c: &mut Cpu, f: impl FnOnce(&mut Cpu) -> R<u32>) {
    let ra = c.g[RA][0];
    if let Ok(v) = f(c) {
        abi::set_ret(c, v);
        c.g[RA][0] = ra;
        abi::ret(c);
    }
}

fn a_init_rpc(c: &mut Cpu) {
    run(c, libpad_init_rpc)
}

fn a_end(c: &mut Cpu) {
    run(c, sce_pad_end)
}

fn a_port_open(c: &mut Cpu) {
    let (port, slot, buf) = (abi::arg(c, 0), abi::arg(c, 1), abi::arg(c, 2));
    run(c, |c| sce_pad_port_open(c, port, slot, buf))
}

fn a_port_close(c: &mut Cpu) {
    let (port, slot) = (abi::arg(c, 0), abi::arg(c, 1));
    run(c, |c| sce_pad_port_close(c, port, slot))
}

fn a_set_req_state(c: &mut Cpu) {
    let (port, slot, state) = (abi::arg(c, 0), abi::arg(c, 1), abi::arg(c, 2));
    run(c, |c| sce_pad_set_req_state(c, port, slot, state))
}

fn a_get_req_state(c: &mut Cpu) {
    let (port, slot) = (abi::arg(c, 0), abi::arg(c, 1));
    run(c, |c| sce_pad_get_req_state(c, port, slot))
}

fn a_info_act(c: &mut Cpu) {
    let (port, slot) = (abi::arg(c, 0), abi::arg(c, 1));
    let (id, kind) = (abi::arg(c, 2) as i32, abi::arg(c, 3) as i32);
    run(c, |c| sce_pad_info_act(c, port, slot, id, kind))
}

fn a_info_mode(c: &mut Cpu) {
    let (port, slot) = (abi::arg(c, 0), abi::arg(c, 1));
    let (term, offs) = (abi::arg(c, 2) as i32, abi::arg(c, 3) as i32);
    run(c, |c| sce_pad_info_mode(c, port, slot, term, offs))
}

fn a_set_main_mode(c: &mut Cpu) {
    let (port, slot) = (abi::arg(c, 0), abi::arg(c, 1));
    let (mode, lock) = (abi::arg(c, 2), abi::arg(c, 3));
    run(c, |c| sce_pad_set_main_mode(c, port, slot, mode, lock))
}

fn a_set_act_align(c: &mut Cpu) {
    let (port, slot, align) = (abi::arg(c, 0), abi::arg(c, 1), abi::arg(c, 2));
    run(c, |c| sce_pad_set_act_align(c, port, slot, align))
}

fn a_get_button_mask(c: &mut Cpu) {
    let (port, slot) = (abi::arg(c, 0), abi::arg(c, 1));
    run(c, |c| sce_pad_get_button_mask(c, port, slot))
}

fn a_set_button_info(c: &mut Cpu) {
    let (port, slot, info) = (abi::arg(c, 0), abi::arg(c, 1), abi::arg(c, 2));
    run(c, |c| sce_pad_set_button_info(c, port, slot, info))
}

fn a_info_press_mode(c: &mut Cpu) {
    let (port, slot) = (abi::arg(c, 0), abi::arg(c, 1));
    run(c, |c| sce_pad_info_press_mode(c, port, slot))
}

fn a_enter_press_mode(c: &mut Cpu) {
    let (port, slot) = (abi::arg(c, 0), abi::arg(c, 1));
    run(c, |c| sce_pad_enter_press_mode(c, port, slot))
}

fn a_set_vref_param(c: &mut Cpu) {
    let (port, slot, param) = (abi::arg(c, 0), abi::arg(c, 1), abi::arg(c, 2));
    run(c, |c| sce_pad_set_vref_param(c, port, slot, param))
}

fn a_get_port_max(c: &mut Cpu) {
    run(c, sce_pad_get_port_max)
}

fn a_get_slot_max(c: &mut Cpu) {
    let port = abi::arg(c, 0);
    run(c, |c| sce_pad_get_slot_max(c, port))
}

fn a_get_mod_version(c: &mut Cpu) {
    run(c, sce_pad_get_mod_version)
}

fn a_set_warning_level(c: &mut Cpu) {
    let level = abi::arg(c, 0);
    run(c, |c| sce_pad_set_warning_level(c, level))
}

/// The replacements of this unit: (address, register adapter, name).
/// scePadSetReqState called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_set_req_state(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003ffc70;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_set_req_state)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, x2 as u64, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let (port, slot, state) = (x0, x1, x2);
        run(c, |c| sce_pad_set_req_state(c, port, slot, state))
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// scePadGetButtonMask called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_get_button_mask(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00400328;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_get_button_mask)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let (port, slot) = (x0, x1);
        run(c, |c| sce_pad_get_button_mask(c, port, slot))
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// scePadSetButtonInfo called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_set_button_info(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x004003e0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_set_button_info)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, x2 as u64, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let (port, slot, info) = (x0, x1, x2);
        run(c, |c| sce_pad_set_button_info(c, port, slot, info))
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// libpad_InitRpc called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_init_rpc(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003ff5e8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_init_rpc)
    {
        return ssx3_game_base::call::gcall(c, AT, []);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [0, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| run(c, libpad_init_rpc))(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// scePadGetModVersion called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_get_mod_version(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00400740;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_get_mod_version)
    {
        return ssx3_game_base::call::gcall(c, AT, []);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [0, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| run(c, sce_pad_get_mod_version))(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x003f_f5e8, a_init_rpc, "libpad_InitRpc"),
    (0x003f_f688, a_end, "scePadEnd"),
    (0x003f_f708, a_port_open, "scePadPortOpen"),
    (0x003f_f8f0, a_port_close, "scePadPortClose"),
    (0x003f_fc70, a_set_req_state, "scePadSetReqState"),
    (0x003f_fcd8, a_get_req_state, "scePadGetReqState"),
    (0x003f_fd60, a_info_act, "scePadInfoAct"),
    (0x003f_ffa0, a_info_mode, "scePadInfoMode"),
    (0x0040_00d8, a_set_main_mode, "scePadSetMainMode"),
    (0x0040_0250, a_set_act_align, "scePadSetActAlign"),
    (0x0040_0328, a_get_button_mask, "scePadGetButtonMask"),
    (0x0040_03e0, a_set_button_info, "scePadSetButtonInfo"),
    (0x0040_0490, a_info_press_mode, "scePadInfoPressMode"),
    (0x0040_04f0, a_enter_press_mode, "scePadEnterPressMode"),
    (0x0040_05a0, a_set_vref_param, "scePadSetVrefParam"),
    (0x0040_0670, a_get_port_max, "scePadGetPortMax"),
    (0x0040_06d8, a_get_slot_max, "scePadGetSlotMax"),
    (0x0040_0740, a_get_mod_version, "scePadGetModVersion"),
    (0x0040_07a8, a_set_warning_level, "scePadSetWarningLevel"),
];

// ---------------------------------------------------------------------------
// Boundary tests against the generated bodies (`fakes::boundary_mapped`).
//
// The callees that would run kernel-facing code are gated fakes in their override slots
// (`sceSifCallRpc`, `scePrintf`) or a deterministic stand-in (`libpad_GetDmaBuffer`: the frame
// of the slot's index in a table of eight buffers); both sides call them the same way. The RPC
// fake records t0..t3 and the stack argument in RAM, so the nine arguments are compared. The
// peers of this unit (`scePadSetReqState`, `scePadGetButtonMask`, `scePadSetButtonInfo`) and
// `memset` run for real. The fixture features come from the seed through different moduli, so
// 32 seeds cover each branch: the table's open flag (0, 1, 2, 1 by `seed / 8 % 4`), port and
// slot (`seed & 7`), a failing RPC (`seed % 7 == 3`), a reply word of 1 or not (`seed % 3`),
// the debug word (`seed % 5 < 2`), and the frame bytes.

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, boundary_mapped, kernel_map};
    use crate::difftest::{DATA, Rng};

    const MB: u32 = DATA + 0x1d_0000;
    const MB_GATE: u32 = MB;
    const MB_RPC_RESULT: u32 = MB + 4;
    /// t0..t3 and the stack argument of the last `sceSifCallRpc`.
    const MB_REC: u32 = MB + 0x40;
    const MAGIC: u32 = 0x5041_4421;
    /// Eight frames, `0x100` bytes apart.
    const FRAMES: u32 = DATA + 0x1d_1000;
    /// Buffers and parameters the arguments point at.
    const BUF: u32 = DATA + 0x1d_2000;
    const PARAM: u32 = DATA + 0x1d_3000;
    const RESULT: u32 = DATA + 0x1d_4000;

    fn fake_rpc(c: &mut Cpu) {
        if c.bus.read32(MB_GATE) != MAGIC {
            return fakes::fall_back(c);
        }
        let sp = c.g[SP][0] as u32;
        let t3 = c.g[T3][0] as u32;
        let rec = [c.g[T0][0] as u32, c.g[T1][0] as u32, c.g[T2][0] as u32, t3];
        for (i, w) in rec.into_iter().enumerate() {
            c.bus.write32(MB_REC + 4 * i as u32, w);
        }
        let stack = c.bus.read32(sp);
        c.bus.write32(MB_REC + 0x10, stack);
        let res = c.bus.read32(MB_RPC_RESULT);
        fakes::fake_call(c, CALL_RPC);
        c.g[V0][0] = sx(res);
    }

    fn fake_dma(c: &mut Cpu) {
        if c.bus.read32(MB_GATE) != MAGIC {
            return fakes::fall_back(c);
        }
        let index = (c.g[A0][0] as u32 & 1) * 4 + (c.g[A1][0] as u32 & 3);
        fakes::fake_call(c, GET_DMA_BUFFER);
        c.g[V0][0] = sx(FRAMES + 0x100 * index);
    }

    fn fake_printf(c: &mut Cpu) {
        if c.bus.read32(MB_GATE) != MAGIC {
            return fakes::fall_back(c);
        }
        fakes::fake_call(c, PRINTF);
    }

    fn install() {
        fakes::hook(0x0042_6d18, fake_rpc);
        fakes::hook(0x003f_f9a8, fake_dma);
        fakes::hook(0x0042_5c60, fake_printf);
    }

    /// The result in `v0` goes to RAM, so the oracle compares it.
    fn keep_result(c: &mut Cpu) {
        let v = c.g[V0][0] as u32;
        c.bus.write32(RESULT, v);
    }

    /// The port and slot of a seed (all eight table entries are reached).
    fn port_slot(seed: u32) -> (u32, u32) {
        (seed & 1, (seed >> 1) & 3)
    }

    /// The common fixture: fakes on, the table (flags by `seed / 8 % 4`), the frames, the RPC
    /// block (every word 1 when `seed % 3 != 0`, else random), the RPC result, the debug word.
    fn fx(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        install();
        let mut r = fakes::machine(c, seed, entry as u64, 0);
        c.pc = entry;
        let b = &mut c.bus;
        b.write32(MB_GATE, MAGIC);
        b.write32(
            MB_RPC_RESULT,
            if seed % 7 == 3 { u32::MAX } else { seed % 3 },
        );
        b.write32(DEBUG, (seed % 5 < 2) as u32);
        b.write32(INITIALIZED, 1 + seed % 2);
        let flag = [0, 1, 2, 1][((seed >> 3) & 3) as usize];
        for i in 0..8 {
            let e = PAD_PORTS + i * SLOT_STRIDE;
            for w in 0..7 {
                b.write32(e + 4 * w, r.next_u32());
            }
            b.write32(e + SLOT_OPEN, flag);
        }
        for w in 0..0x40 {
            b.write32(ACT_BLOCKS + 4 * w, r.next_u32());
        }
        for n in 0..8u32 {
            let f = FRAMES + 0x100 * n;
            for w in 0..0x40 {
                b.write32(f + 4 * w, r.next_u32());
            }
            let ok = if (seed + n) % 9 == 4 { 0 } else { 1 };
            b.write8(f + DMA_OK, ok);
            b.write8(f + DMA_CFG, ((seed / 2 + n) % 4) as u8);
            b.write8(f + DMA_F66, ((seed / 3 + n) % 4) as u8);
            b.write8(f + DMA_REQ, ((seed + n) % 3) as u8);
            if (seed / 5 + n) % 4 == 0 {
                b.write8(f + DMA_ID, 0xf3);
            }
            b.write8(f + DMA_MODE, ((seed + n) % 5) as u8);
            b.write8(f + DMA_NMODES, ((seed / 2 + n) % 5) as u8);
            b.write8(f + DMA_NACT, ((seed / 3 + n) % 5) as u8);
        }
        for w in 0..0x20 {
            let v = if seed % 3 != 0 { 1 } else { r.next_u32() };
            b.write32(RPC_BUF + 4 * w, v);
        }
        for w in 0..0x80 {
            b.write32(BUF + 4 * w, r.next_u32());
            b.write32(PARAM + 4 * w, r.next_u32());
        }
        r
    }

    fn set(c: &mut Cpu, regs: &[(usize, u32)]) {
        for &(reg, v) in regs {
            c.g[reg][0] = sx(v);
        }
    }

    /// One test: the typed adapter against the generated body over 32 seeds; `$args` sets the
    /// argument registers from the seed.
    macro_rules! pad_test {
        ($test:ident, $old:ident, $typed:ident, $entry:expr, $args:expr) => {
            #[test]
            fn $test() {
                fn typed(c: &mut Cpu) {
                    $typed(c);
                    keep_result(c);
                }
                boundary_mapped(
                    typed,
                    32,
                    &|c, seed| {
                        let mut r = fx(c, seed, $entry);
                        let args: fn(&mut Cpu, u32, &mut Rng) = $args;
                        args(c, seed, &mut r);
                    },
                    kernel_map,
                    &[],
                );
            }
        };
    }

    // libpad_InitRpc: every seed (the RPC succeeds or fails: `seed % 7 == 3`).
    pad_test!(
        init_rpc_matches,
        f_003ff5e8__generated,
        a_init_rpc,
        0x003f_f5e8,
        |_, _, _| {}
    );

    // scePadEnd: RPC fails, reply 1 (clears the flag), reply other.
    pad_test!(
        end_matches,
        f_003ff688__generated,
        a_end,
        0x003f_f688,
        |_, _, _| {}
    );

    // scePadPortOpen: unaligned buffer with and without the debug word (`seed % 4 == 3`), slot
    // already open (flag 1) with and without debug, the open path with the RPC failing or
    // succeeding.
    pad_test!(
        port_open_matches,
        f_003ff708__generated,
        a_port_open,
        0x003f_f708,
        |c, seed, _| {
            let (port, slot) = port_slot(seed);
            let buf = if seed % 4 == 3 { BUF + 4 } else { BUF };
            set(c, &[(A0, port), (A1, slot), (A2, buf)]);
        }
    );

    // scePadPortClose: closed (flag 0), open with the RPC failing or succeeding.
    pad_test!(
        port_close_matches,
        f_003ff8f0__generated,
        a_port_close,
        0x003f_f8f0,
        |c, seed, _| {
            let (port, slot) = port_slot(seed);
            set(c, &[(A0, port), (A1, slot)]);
        }
    );

    // scePadSetReqState: closed, open with different states.
    pad_test!(
        set_req_state_matches,
        f_003ffc70__generated,
        a_set_req_state,
        0x003f_fc70,
        |c, seed, r| {
            let (port, slot) = port_slot(seed);
            set(c, &[(A0, port), (A1, slot), (A2, r.next_u32())]);
        }
    );

    // scePadGetReqState: closed, open.
    pad_test!(
        get_req_state_matches,
        f_003ffcd8__generated,
        a_get_req_state,
        0x003f_fcd8,
        |c, seed, _| {
            let (port, slot) = port_slot(seed);
            set(c, &[(A0, port), (A1, slot)]);
        }
    );

    // scePadInfoAct: closed, invalid frame, single-actuator mode, id past the count, id -1,
    // each kind 1..4 and kinds outside.
    pad_test!(
        info_act_matches,
        f_003ffd60__generated,
        a_info_act,
        0x003f_fd60,
        |c, seed, _| {
            let (port, slot) = port_slot(seed);
            let id = [-1i32, 0, 1, 2, 3, 4, -2][(seed % 7) as usize];
            let kind = [1i32, 2, 3, 4, 0, 5][((seed / 3) % 6) as usize];
            set(
                c,
                &[(A0, port), (A1, slot), (A2, id as u32), (A3, kind as u32)],
            );
        }
    );

    // scePadInfoMode: closed, invalid frame, busy request, terms 0..5, the single mode,
    // offs -1, inside and past the count.
    pad_test!(
        info_mode_matches,
        f_003fffa0__generated,
        a_info_mode,
        0x003f_ffa0,
        |c, seed, _| {
            let (port, slot) = port_slot(seed);
            let term = (seed % 6) as i32;
            let offs = [-1i32, 0, 1, 2, 3, 5][((seed / 6) % 6) as usize];
            set(
                c,
                &[(A0, port), (A1, slot), (A2, term as u32), (A3, offs as u32)],
            );
        }
    );

    // scePadSetMainMode: RPC fails, reply 1 (request BUSY), reply other.
    pad_test!(
        set_main_mode_matches,
        f_004000d8__generated,
        a_set_main_mode,
        0x0040_00d8,
        |c, seed, r| {
            let (port, slot) = port_slot(seed);
            set(
                c,
                &[
                    (A0, port),
                    (A1, slot),
                    (A2, r.next_u32()),
                    (A3, r.next_u32()),
                ],
            );
        }
    );

    // scePadSetActAlign: as SetMainMode, and some seeds whose align bytes overlap the RPC block.
    pad_test!(
        set_act_align_matches,
        f_00400250__generated,
        a_set_act_align,
        0x0040_0250,
        |c, seed, _| {
            let (port, slot) = port_slot(seed);
            let align = if seed % 11 == 4 {
                RPC_BUF + 0xa
            } else {
                PARAM + 3
            };
            set(c, &[(A0, port), (A1, slot), (A2, align)]);
        }
    );

    // scePadGetButtonMask: closed, invalid frame, mode below 2 (+0x64 and +0x66), the mask.
    pad_test!(
        get_button_mask_matches,
        f_00400328__generated,
        a_get_button_mask,
        0x0040_0328,
        |c, seed, _| {
            let (port, slot) = port_slot(seed);
            set(c, &[(A0, port), (A1, slot)]);
        }
    );

    // scePadSetButtonInfo: as SetMainMode.
    pad_test!(
        set_button_info_matches,
        f_004003e0__generated,
        a_set_button_info,
        0x0040_03e0,
        |c, seed, r| {
            let (port, slot) = port_slot(seed);
            set(c, &[(A0, port), (A1, slot), (A2, r.next_u32())]);
        }
    );

    // scePadInfoPressMode: closed, mask 0x3ffff (the frames are made valid with that mask on
    // every fourth seed) or not.
    pad_test!(
        info_press_mode_matches,
        f_00400490__generated,
        a_info_press_mode,
        0x0040_0490,
        |c, seed, _| {
            let (port, slot) = port_slot(seed);
            if seed % 4 == 0 {
                for n in 0..8u32 {
                    let f = FRAMES + 0x100 * n;
                    c.bus.write8(f + DMA_OK, 1);
                    c.bus.write8(f + DMA_CFG, 2);
                    c.bus.write8(f + DMA_F66, 2);
                    c.bus.write32(f + DMA_BUTTONS, 0x3_ffff);
                }
            }
            set(c, &[(A0, port), (A1, slot)]);
        }
    );

    // scePadEnterPressMode: closed, open (SetButtonInfo 0xfff).
    pad_test!(
        enter_press_mode_matches,
        f_004004f0__generated,
        a_enter_press_mode,
        0x0040_04f0,
        |c, seed, _| {
            let (port, slot) = port_slot(seed);
            set(c, &[(A0, port), (A1, slot)]);
        }
    );

    // scePadSetVrefParam: as SetMainMode, and some seeds whose parameter overlaps the RPC block.
    pad_test!(
        set_vref_param_matches,
        f_004005a0__generated,
        a_set_vref_param,
        0x0040_05a0,
        |c, seed, _| {
            let (port, slot) = port_slot(seed);
            let param = if seed % 11 == 4 {
                RPC_BUF + 0x6
            } else {
                PARAM + 1
            };
            set(c, &[(A0, port), (A1, slot), (A2, param)]);
        }
    );

    // scePadGetPortMax: RPC fails, succeeds.
    pad_test!(
        get_port_max_matches,
        f_00400670__generated,
        a_get_port_max,
        0x0040_0670,
        |_, _, _| {}
    );

    // scePadGetSlotMax: RPC fails, succeeds (the old body has entries: pc is its start).
    pad_test!(
        get_slot_max_matches,
        f_004006d8__generated,
        a_get_slot_max,
        0x0040_06d8,
        |c, seed, _| set(c, &[(A0, seed)])
    );

    // scePadGetModVersion: RPC fails, succeeds.
    pad_test!(
        get_mod_version_matches,
        f_00400740__generated,
        a_get_mod_version,
        0x0040_0740,
        |_, _, _| {}
    );

    // scePadSetWarningLevel: RPC fails, succeeds.
    pad_test!(
        set_warning_level_matches,
        f_004007a8__generated,
        a_set_warning_level,
        0x0040_07a8,
        |c, seed, _| set(c, &[(A0, seed)])
    );
}
