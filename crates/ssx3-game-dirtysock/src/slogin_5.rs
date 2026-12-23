//! `slogin_5` (dirtysock, cluster n21, list `list-n21-dirtysock-slogin-5`): the memory-card
//! request layer's read/write starters, poll dispatcher, port/slot decoder, icon/save
//! description setters and path builders.
//!
//! The card request record, the card driver block, the card state words and the gp-relative
//! `mcReq_current`/`mcReq_driver` pointers stay in guest RAM at their addresses and layouts,
//! accessed through the named offsets below (`docs/investigation/structs/` and the C++ in
//! `devvydont-ssx3/src/seg/seg_2F41F8.c`). Calls to every other function stay `call_full`/`gcall`
//! by address so the call logs match the old bodies' (same-unit calls included: `SLoginMc_Poll`
//! calls `SLoginMc_SplitDeviceIndex` and `SLoginMc_SetIconSys` calls `SLoginMc_CalcSaveSize` by
//! address).
//!
//! `SLoginMc_AsciiToSjis` keeps its 33-byte Shift-JIS symbol table copy in a scratch frame of the
//! old size (`0x30`) below `sp` because its indexed reads can reach past the table on out-of-range
//! characters; the copy is filled by typed code from the `.rodata` table (`0x4973b0`) and read
//! only by typed code, so Rule 4 does not apply.
//!
//! Floats: none. Not reproduced on purpose: cycle charges, stack frames and saved registers,
//! event back-edge delivery in the copy loops (native code charges no cycles, so the loop checks
//! remain in the structured loops but are not triggered by the 60 Hz boundary fixtures), and the
//! stale caller-saved registers left for argumentless callees. Kernel services: none.

use crate::abi::{arg, arg64, set_ret};
use crate::buddyapi::guest_text;
use crate::call::{call_ptr, Unwound, JOB_RA};
use crate::events::{deliver_event_here, event_due};
use crate::guest::Addr;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const SLOGIN_MC_IS_INITIALIZED: u32 = 0x003f_9208;
const SLOGIN_MC_SET_ERROR: u32 = 0x003f_86f0;
const SLOGIN_MC_CALC_SAVE_SIZE: u32 = 0x003f_a6a8;
const SLOGIN_MC_SPLIT_DEVICE_INDEX: u32 = 0x003f_a708;
const SLOGIN_MC_VALIDATE_ICON_SYS: u32 = 0x003f_b308;
const SLOGIN_MC_IS_AVAILABLE: u32 = 0x003f_b278;
const SLOGIN_MC_CALC_SAVE_SIZE_IMPL: u32 = 0x003f_b280;
const SLOGIN_MC_GET_CHECKSUM_IFACE_IMPL: u32 = 0x003f_b2c8;
const SLOGIN_MC_GET_DATA_OFFSET_IMPL: u32 = 0x003f_b300;
const SLOGIN_MC_SET_BUSY: u32 = 0x003f_b2f8;
const LIBC_MEMSET: u32 = 0x0041_6210;
const LIBC_MEMCPY: u32 = 0x0041_605c;
const LIBC_STRLEN: u32 = 0x0041_6810;

// --- Guest data and offsets. ------------------------------------------------------------------

/// `gp` word: the pending card request (`sMcReq`).
const STATE_GP: u32 = 0x1ae8;
/// `gp` word: the card driver block (`sMcDrv`).
const IFACE_GP: u32 = 0x1aec;

/// `sMcReq`: `+0` op field, `+4` state index, `+0xc` the copied 0x60-byte request body,
/// `+0x70` the expected byte count.
const REQ_OP: u32 = 0x0;
const REQ_ST: u32 = 0x4;
const REQ_BODY: u32 = 0xc;
const REQ_EXPECTED: u32 = 0x70;
const REQ_BODY_BYTES: u32 = 0x60;

/// `sMcDrv`: the sync callback at `+0x40`, the operation-handler table at `+0x48`, the
/// state-handler table at `+0x4c`, the read/write callbacks at `+0x2c`/`+0x30`, and the save
/// size/entries words at `+0x420`/`+0x424`.
const DRV_SYNC: u32 = 0x40;
const DRV_OP_HANDLERS: u32 = 0x48;
const DRV_STATE_HANDLERS: u32 = 0x4c;
const DRV_READ: u32 = 0x2c;
const DRV_WRITE: u32 = 0x30;
const DRV_SAVE_SIZE: u32 = 0x420;
const DRV_ENTRIES_NEEDED: u32 = 0x424;
const DRV_SAVE_DESC: u32 = 0x50;

/// The save description block's copied size (`0x3d0` bytes).
const SAVE_DESC_BYTES: u32 = 0x3d0;

/// The `.lit4`/`.data` tables the card layer reads: the 33-byte symbol table at `0x4973b0`
/// (copied to the stack by `SLoginMc_AsciiToSjis`), the 8-entry unit split table at
/// `0x4973e0`, the 9-byte `PSCD10088` prefix at `0x497400` and the path lead byte at `0x4a4be0`.
const SJIS_TABLE: u32 = 0x0049_73b0;
const SJIS_TABLE_BYTES: u32 = 33;
const SAVE_PREFIX: u32 = 0x0049_7400;
const SAVE_PREFIX_BYTES: u32 = 9;
const PATH_LEAD: u32 = 0x004a_4be0;
const PATH_BYTES: u32 = 0x20;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

#[inline]
fn gp(c: &Cpu, off: u32) -> u32 {
    (c.g[GP][0] as u32).wrapping_add(off)
}

/// Call `f` with all eight integer argument registers (`a0`..`a3`, `t0`..`t3`) set explicitly to
/// `regs`; return its whole 64-bit `v0`.
fn call_full(c: &mut Cpu, f: u32, regs: [u64; 8]) -> R<u64> {
    for (i, v) in regs.into_iter().enumerate() {
        c.g[A0 + i][0] = v;
    }
    call_ptr(c, f, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// Copy one `0x20`-byte chunk with aligned `ld`/`sd` (all four loads before the stores, as the
/// old body loads A1/A2/A3/T0 first).
fn copy_chunk_aligned(c: &mut Cpu, src: u32, dst: u32) {
    let q0 = c.ld(src);
    let q1 = c.ld(src.wrapping_add(8));
    let q2 = c.ld(src.wrapping_add(16));
    let q3 = c.ld(src.wrapping_add(24));
    c.sd(dst, q0);
    c.sd(dst.wrapping_add(8), q1);
    c.sd(dst.wrapping_add(16), q2);
    c.sd(dst.wrapping_add(24), q3);
}

/// Copy one `0x20`-byte chunk with the unaligned `ldl`/`ldr` + `sdl`/`sdr` pairs (loads before
/// stores).
fn copy_chunk_unaligned(c: &mut Cpu, src: u32, dst: u32) {
    let q0 = Addr(src).read_u64_unaligned(c);
    let q1 = Addr(src.wrapping_add(8)).read_u64_unaligned(c);
    let q2 = Addr(src.wrapping_add(16)).read_u64_unaligned(c);
    let q3 = Addr(src.wrapping_add(24)).read_u64_unaligned(c);
    Addr(dst).write_u64_unaligned(c, q0);
    Addr(dst.wrapping_add(8)).write_u64_unaligned(c, q1);
    Addr(dst.wrapping_add(16)).write_u64_unaligned(c, q2);
    Addr(dst.wrapping_add(24)).write_u64_unaligned(c, q3);
}

/// The `0x10`-byte tail copy (two unaligned qword pairs, loads before stores).
fn copy_tail_unaligned(c: &mut Cpu, src: u32, dst: u32) {
    let q0 = Addr(src).read_u64_unaligned(c);
    let q1 = Addr(src.wrapping_add(8)).read_u64_unaligned(c);
    Addr(dst).write_u64_unaligned(c, q0);
    Addr(dst.wrapping_add(8)).write_u64_unaligned(c, q1);
}

/// The 9-byte `PSCD10088` prefix copy: 8 unaligned bytes plus the `lb` 9th byte stored with
/// `sb` (the sign extension is dropped by the byte store).
fn copy_save_prefix(c: &mut Cpu, dst: u32) {
    let src = SAVE_PREFIX;
    let q = Addr(src).read_u64_unaligned(c);
    let tail = c.lb(src.wrapping_add(8));
    Addr(dst).write_u64_unaligned(c, q);
    c.sb(dst.wrapping_add(8), tail);
}

// --- SLoginMc_StartRead / SLoginMc_StartWrite. ------------------------------------------------

/// `int SLoginMc_StartRead(int* src, int buffer, int byteCount)` (0x3f9dc0) and
/// `SLoginMc_StartWrite` (0x3f9f00): start a card read (op 10, state 29) or write (op 9, state 28)
/// request. Shared body; `write` picks the operation/state values and the driver callback slot.
fn start_transfer(c: &mut Cpu, src: u64, buffer: u64, byte_count: u64, write: bool) -> R<u64> {
    let (op, st, cb_off, aligned_head, unaligned_head) = if write {
        (9u32, 0x1cu32, DRV_WRITE, 0x003f_9fd4u32, 0x003f_9f7cu32)
    } else {
        (10u32, 0x1du32, DRV_READ, 0x003f_9e94u32, 0x003f_9e3cu32)
    };
    let v = call_full(
        c,
        SLOGIN_MC_IS_INITIALIZED,
        [src, buffer, byte_count, 0, 0, 0, 0, 0],
    )?;
    if v == 0 {
        return Ok(2);
    }
    let state = c.lw(gp(c, STATE_GP));
    if src == 0 {
        return Ok(12);
    }
    if c.lw((state as u32).wrapping_add(REQ_OP)) != 0 {
        return Ok(13);
    }
    wr32(c, (state as u32).wrapping_add(REQ_ST), st);
    wr32(c, (state as u32).wrapping_add(REQ_OP), op);
    let _ = call_full(
        c,
        SLOGIN_MC_SET_ERROR,
        [0, state, byte_count, 0, 0, 0, 0, 0],
    )?;
    let state = c.lw(gp(c, STATE_GP));
    let src_lo = src as u32;
    let dest = (state as u32).wrapping_add(REQ_BODY);
    let aligned = ((src_lo | dest) & 7) == 0;
    let end = src_lo.wrapping_add(REQ_BODY_BYTES);
    if aligned {
        let mut a = src_lo;
        let mut d = dest;
        loop {
            copy_chunk_aligned(c, a, d);
            a = a.wrapping_add(0x20);
            d = d.wrapping_add(0x20);
            if a == end {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, aligned_head);
            }
        }
    } else {
        let mut a = src_lo;
        let mut d = dest;
        loop {
            copy_chunk_unaligned(c, a, d);
            a = a.wrapping_add(0x20);
            d = d.wrapping_add(0x20);
            if a == end {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, unaligned_head);
            }
        }
    }
    // The old body reloads the request pointer after the copy, stores the expected byte count,
    // then loads the driver, method and descriptor before the indirect callback.
    let state = c.lw(gp(c, STATE_GP));
    let driver = c.lw(gp(c, IFACE_GP));
    wr32(
        c,
        (state as u32).wrapping_add(REQ_EXPECTED),
        byte_count as u32,
    );
    let target = c.lw((driver as u32).wrapping_add(cb_off)) as u32;
    let handle = c.lw(src_lo);
    let _ = call_full(c, target, [handle, buffer, byte_count, 0, 0, 0, 0, 0])?;
    Ok(0)
}

/// `SLoginMc_StartRead` (0x3f9dc0).
pub fn slogin_mc_start_read(c: &mut Cpu, src: u64, buffer: u64, byte_count: u64) -> R<u64> {
    start_transfer(c, src, buffer, byte_count, false)
}

/// `SLoginMc_StartWrite` (0x3f9f00).
pub fn slogin_mc_start_write(c: &mut Cpu, src: u64, buffer: u64, byte_count: u64) -> R<u64> {
    start_transfer(c, src, buffer, byte_count, true)
}

// --- SLoginMc_Poll. ---------------------------------------------------------------------------

/// `int SLoginMc_Poll(int* statusOut, int* resultOut)` (0x3fa040): poll the card driver's sync
/// callback and dispatch the completed state and operation handlers.
pub fn slogin_mc_poll(c: &mut Cpu, status_out: u64, result_out: u64) -> R<u64> {
    let v = call_full(
        c,
        SLOGIN_MC_IS_INITIALIZED,
        [status_out, result_out, 0, 0, 0, 0, 0, 0],
    )?;
    let driver = c.lw(gp(c, IFACE_GP));
    if v == 0 {
        return Ok(2);
    }
    let sync = c.lw((driver as u32).wrapping_add(DRV_SYNC));
    if sync == 0 {
        return Ok(13);
    }
    if status_out == 0 || result_out == 0 {
        return Ok(12);
    }
    let result = call_full(c, sync as u32, [status_out, result_out, 0, 0, 0, 0, 0, 0])?;
    let status = c.lw(status_out as u32);
    if status == 0 {
        let state = c.lw(gp(c, STATE_GP));
        if c.lw((state as u32).wrapping_add(REQ_OP)) != 0 {
            return Ok(15);
        }
    }
    let status = c.lw(status_out as u32);
    if status != 2 {
        return Ok(result);
    }
    // State handler: stateHandlers[request->st](result, 2, *resultOut).
    let state = c.lw(gp(c, STATE_GP));
    let driver = c.lw(gp(c, IFACE_GP));
    let st = c.lw((state as u32).wrapping_add(REQ_ST));
    let table = c.lw((driver as u32).wrapping_add(DRV_STATE_HANDLERS));
    let target = c.lw((st as u32).wrapping_mul(4).wrapping_add(table as u32)) as u32;
    let res_word = c.lw(result_out as u32);
    let result = call_full(c, target, [result, 2, res_word, table, 0, 0, 0, 0])?;
    if result == 10 {
        let state = c.lw(gp(c, STATE_GP));
        wr32(c, (state as u32).wrapping_add(REQ_ST), 0);
        wr32(c, (state as u32).wrapping_add(REQ_OP), 0);
        return Ok(10);
    }
    if result == 16 {
        return Ok(16);
    }
    // Operation handler: opHandlers[request->op](result, statusOut, resultOut).
    let driver = c.lw(gp(c, IFACE_GP));
    let state = c.lw(gp(c, STATE_GP));
    let op = c.lw((state as u32).wrapping_add(REQ_OP));
    let table = c.lw((driver as u32).wrapping_add(DRV_OP_HANDLERS));
    let target = c.lw((op as u32).wrapping_mul(4).wrapping_add(table as u32)) as u32;
    let result = call_full(
        c,
        target,
        [result, status_out, result_out, driver, 0, 0, 0, 0],
    )?;
    if c.lw(status_out as u32) != 2 {
        return Ok(result);
    }
    let state = c.lw(gp(c, STATE_GP));
    let finished_op = c.lw((state as u32).wrapping_add(REQ_OP));
    let current_status = c.lw(status_out as u32);
    let clear_busy = finished_op == 5
        || finished_op == current_status
        || finished_op == 7
        || finished_op == 11
        || finished_op == 12
        || finished_op == 13;
    if clear_busy {
        let _ = call_full(c, SLOGIN_MC_SET_BUSY, [0, 0, 0, 0, 0, 0, 0, 0])?;
        let state = c.lw(gp(c, STATE_GP));
        wr32(c, (state as u32).wrapping_add(REQ_ST), 0);
        wr32(c, (state as u32).wrapping_add(REQ_OP), 0);
    } else {
        let state = c.lw(gp(c, STATE_GP));
        wr32(c, (state as u32).wrapping_add(REQ_ST), 0);
        wr32(c, (state as u32).wrapping_add(REQ_OP), 0);
    }
    Ok(result)
}

// --- SLoginMc_GetPortSlot. --------------------------------------------------------------------

/// `int SLoginMc_GetPortSlot(unsigned device, u8 out[2])` (0x3fa1d0): validate the device index
/// and split it into port/slot bytes through `SLoginMc_SplitDeviceIndex`.
pub fn slogin_mc_get_port_slot(c: &mut Cpu, device: u64, out: u64) -> R<u64> {
    if out == 0 {
        return Ok(12);
    }
    let v = call_full(c, SLOGIN_MC_IS_INITIALIZED, [device, out, 0, 0, 0, 0, 0, 0])?;
    if v == 0 {
        return Ok(2);
    }
    if device >= 8 {
        return Ok(9);
    }
    let _ = call_full(
        c,
        SLOGIN_MC_SPLIT_DEVICE_INDEX,
        [device, out, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(0)
}

// --- SLoginMc_SetIconSys. ---------------------------------------------------------------------

/// `int SLoginMc_SetIconSys(const void* icon)` (0x3fa240): copy the 0x3d0-byte save description
/// into the card driver block, compute the space a new save needs and validate the description.
pub fn slogin_mc_set_icon_sys(c: &mut Cpu, icon: u64) -> R<u64> {
    if icon == 0 {
        return Ok(12);
    }
    let v = call_full(c, SLOGIN_MC_IS_INITIALIZED, [icon, 0, 0, 0, 0, 0, 0, 0])?;
    let driver = c.lw(gp(c, IFACE_GP));
    if v == 0 {
        return Ok(2);
    }
    let dest = (driver as u32).wrapping_add(DRV_SAVE_DESC);
    let src = icon as u32;
    let end = src.wrapping_add(SAVE_DESC_BYTES - 0x10);
    let aligned = ((src | dest) & 7) == 0;
    if aligned {
        let mut a = src;
        let mut d = dest;
        loop {
            copy_chunk_aligned(c, a, d);
            a = a.wrapping_add(0x20);
            d = d.wrapping_add(0x20);
            if a == end {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, 0x003f_a2e4);
            }
        }
    } else {
        let mut a = src;
        let mut d = dest;
        loop {
            copy_chunk_unaligned(c, a, d);
            a = a.wrapping_add(0x20);
            d = d.wrapping_add(0x20);
            if a == end {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, 0x003f_a28c);
            }
        }
    }
    let tail_dst = dest.wrapping_add(SAVE_DESC_BYTES - 0x10);
    copy_tail_unaligned(c, end, tail_dst);
    let driver = c.lw(gp(c, IFACE_GP));
    let save_size = sx((driver as u32).wrapping_add(DRV_SAVE_SIZE));
    let entries = sx((driver as u32).wrapping_add(DRV_ENTRIES_NEEDED));
    let _ = call_full(
        c,
        SLOGIN_MC_CALC_SAVE_SIZE,
        [icon, save_size, entries, 0, 0, 0, 0, 0],
    )?;
    let v = call_full(
        c,
        SLOGIN_MC_VALIDATE_ICON_SYS,
        [icon, save_size, entries, 0, 0, 0, 0, 0],
    )?;
    Ok(v)
}

// --- SLoginMc_IsAvailable_Wrapper. ------------------------------------------------------------

/// `int SLoginMc_IsAvailable_Wrapper(char* name)` (0x3fa360): forward to
/// `SLoginMc_IsAvailable` (the entry name is ignored by the back end).
pub fn slogin_mc_is_available_wrapper(c: &mut Cpu, name: u32) -> R<u64> {
    call_full(c, SLOGIN_MC_IS_AVAILABLE, [sx(name), 0, 0, 0, 0, 0, 0, 0])
}

// --- SLoginMc_AsciiToSjis. --------------------------------------------------------------------

/// Sign-extend one byte through the PS2 `lbu`/`sll`/`sra` sequence and mask to 16 bits.
fn sext_char_u16(b: u8) -> u64 {
    let v = sx((b as u32) << 24);
    let v = sx(((v as u32) as i32 >> 24) as u32);
    v & 0xffff
}

/// `void SLoginMc_AsciiToSjis(char* src, unsigned short* dst)` (0x3fa380): convert ASCII text to
/// full-width Shift-JIS halfwords (byte-swapped in memory), no terminator written.
pub fn slogin_mc_ascii_to_sjis(c: &mut Cpu, src: u32, dst: u32) -> u64 {
    each_sjis_halfword(c, src, |c, count, halfword| {
        let at = dst.wrapping_add((count << 1) & 0xffff_ffff);
        c.sh(at, halfword);
    })
}

/// The text that [`slogin_mc_ascii_to_sjis`] writes for the one at `src`.
pub(crate) fn sjis_text(c: &mut Cpu, src: u32) -> Vec<u8> {
    let mut text = Vec::new();
    each_sjis_halfword(c, src, |_, _, halfword| {
        text.extend_from_slice(&(halfword as u16).to_le_bytes());
    });
    text
}

/// Convert the text at `src` and hand each halfword to `put` with its number, which wraps at 256.
fn each_sjis_halfword(c: &mut Cpu, src: u32, mut put: impl FnMut(&mut Cpu, u32, u64)) -> u64 {
    let sp = c.g[SP][0] as u32;
    let base = sp.wrapping_sub(0x30);
    let first = c.lbu(src) as u8;
    // Copy the 33-byte symbol table to the old frame location (the indexed reads can leave it).
    for i in 0..4u32 {
        let q = Addr(SJIS_TABLE.wrapping_add(8 * i)).read_u64_unaligned(c);
        Addr(base.wrapping_add(8 * i)).write_u64_unaligned(c, q);
    }
    let last = c.lb(SJIS_TABLE.wrapping_add(SJIS_TABLE_BYTES - 1));
    c.sb(base.wrapping_add(SJIS_TABLE_BYTES - 1), last);
    let mut p = src.wrapping_add(1);
    let mut a0 = sext_char_u16(first);
    let mut count: u32 = 0;
    if a0 != 0 {
        let a3: u64 = 0x8100;
        let t2: u64 = 0x8220;
        let t0: u64 = 0x821f;
        loop {
            let double_byte = sx((a0 as u32).wrapping_sub(0x81)) < 0x18;
            if double_byte {
                let next = c.lbu(p) as u8;
                p = p.wrapping_add(1);
                let v = sx((next as u32) << 24);
                let v = sx(((v as u32) as i32 >> 24) as u32);
                let v = sx((v as u32).wrapping_add((a0 as u32) << 8));
                a0 = v & 0xffff;
            } else if a0 < 0x7b {
                if a0 < 0x61 {
                    if a0 < 0x5b {
                        if a0 < 0x41 {
                            if a0 < 0x3a {
                                if a0 < 0x30 {
                                    let v1 = c.lbu(base.wrapping_add(a0 as u32).wrapping_sub(0x20));
                                    a0 = (v1 | a3) & 0xffff;
                                } else {
                                    a0 = sx((a0 as u32).wrapping_add(t0 as u32)) & 0xffff;
                                }
                            } else {
                                let v1 = c.lbu(base.wrapping_add(a0 as u32).wrapping_sub(0x2a));
                                a0 = (v1 | a3) & 0xffff;
                            }
                        } else {
                            a0 = sx((a0 as u32).wrapping_add(t0 as u32)) & 0xffff;
                        }
                    } else {
                        let v1 = c.lbu(base.wrapping_add(a0 as u32).wrapping_sub(0x44));
                        a0 = (v1 | a3) & 0xffff;
                    }
                } else {
                    a0 = sx((a0 as u32).wrapping_add(t2 as u32)) & 0xffff;
                }
            } else {
                let v1 = c.lbu(base.wrapping_add(a0 as u32).wrapping_sub(0x5e));
                a0 = (v1 | a3) & 0xffff;
            }
            let v0 = sx(((a0 & 0xff) as u32) << 8);
            let hi = sx((a0 as u32) >> 8);
            let out = hi | v0;
            put(c, count, out);
            count = count.wrapping_add(1) & 0xff;
            let next = c.lbu(p) as u8;
            a0 = sext_char_u16(next);
            let more = a0 != 0;
            p = p.wrapping_add(1);
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, 0x003f_a408);
            }
        }
    }
    0
}

// --- Tail wrappers. ---------------------------------------------------------------------------

/// `void SLoginMc_CalcSaveSize(const void* icon, int* bytes, int* files)` (0x3fa6a8).
pub fn slogin_mc_calc_save_size(c: &mut Cpu, icon: u32, bytes: u32, files: u32) -> R<u64> {
    call_full(
        c,
        SLOGIN_MC_CALC_SAVE_SIZE_IMPL,
        [sx(icon), sx(bytes), sx(files), 0, 0, 0, 0, 0],
    )
}

/// `const ChecksumIface* SLoginMc_GetChecksumIface(const ChecksumIface** out)` (0x3fa6c8).
pub fn slogin_mc_get_checksum_iface(c: &mut Cpu, out: u32) -> R<u64> {
    call_full(
        c,
        SLOGIN_MC_GET_CHECKSUM_IFACE_IMPL,
        [sx(out), 0, 0, 0, 0, 0, 0, 0],
    )
}

/// `int SLoginMc_GetDataOffset(void)` (0x3fa6e8).
pub fn slogin_mc_get_data_offset(c: &mut Cpu) -> R<u64> {
    call_full(c, SLOGIN_MC_GET_DATA_OFFSET_IMPL, [0, 0, 0, 0, 0, 0, 0, 0])
}

// --- SLoginMc_SplitDeviceIndex. ---------------------------------------------------------------

/// `void SLoginMc_SplitDeviceIndex(uint device, u8 out[2])` (0x3fa708): split a unit code 0..7
/// into port (`device / 4`, at `out[0]`) and slot (`device % 4`, at `out[1]`); other codes leave
/// `out` untouched. Returns the old body's last `v0` word (`0x490000` out of range, the table
/// base for device 0, the slot/port byte for the other arms).
pub fn slogin_mc_split_device_index(c: &mut Cpu, device: u64, out: u32) -> u64 {
    if device >= 8 {
        return 0x0049_0000;
    }
    let port = (device as u32) >> 2;
    let slot = (device as u32) & 3;
    match device {
        0 => {
            c.sb(out.wrapping_add(1), slot as u64);
            c.sb(out, port as u64);
            0x0049_73e0
        }
        1 | 2 | 3 => {
            c.sb(out, port as u64);
            c.sb(out.wrapping_add(1), slot as u64);
            slot as u64
        }
        4 => {
            c.sb(out.wrapping_add(1), slot as u64);
            c.sb(out, port as u64);
            1
        }
        5 => {
            c.sb(out.wrapping_add(1), slot as u64);
            c.sb(out, port as u64);
            1
        }
        _ => {
            c.sb(out.wrapping_add(1), slot as u64);
            c.sb(out, port as u64);
            slot as u64
        }
    }
}

// --- Path builders. ---------------------------------------------------------------------------

/// `char* SLoginMc_BuildDirPath(char* out, int, const char* name)` (0x3fa7a0): clear 32 bytes of
/// `out`, write the path lead byte followed by `name`, return the end of the copied name.
pub fn slogin_mc_build_dir_path(c: &mut Cpu, out: u32, _unused: u32, name: u32) -> R<u64> {
    let _ = call_full(
        c,
        LIBC_MEMSET,
        [sx(out), 0, PATH_BYTES as u64, 0, 0, 0, 0, 0],
    )?;
    let lead = c.lbu(PATH_LEAD);
    c.sb(out, lead);
    let len = call_full(c, LIBC_STRLEN, [sx(name), 0, 0, 0, 0, 0, 0, 0])?;
    let _ = call_full(
        c,
        LIBC_MEMCPY,
        [sx(out.wrapping_add(1)), sx(name), len, 0, 0, 0, 0, 0],
    )?;
    let len = call_full(c, LIBC_STRLEN, [sx(name), 0, 0, 0, 0, 0, 0, 0])?;
    Ok(sx(out.wrapping_add(1).wrapping_add(len as u32)))
}

/// What [`slogin_mc_build_dir_path`] writes for the name at `name`. The original copies a name of
/// any length into the 32 bytes; a longer one is cut here.
pub(crate) fn dir_path(c: &mut Cpu, name: u32) -> [u8; PATH_BYTES as usize] {
    const MAX_NAME: usize = PATH_BYTES as usize - 2;
    let mut path = [0; PATH_BYTES as usize];
    path[0] = c.lbu(PATH_LEAD) as u8;
    let name = guest_text(c, name);
    let name = &name[..name.len().min(MAX_NAME)];
    path[1..=name.len()].copy_from_slice(name);
    path
}

/// `int SLoginMc_BuildFilePaths(char* path_a, char* path_b, int, const char* name)` (0x3fa818):
/// clear both 32-byte buffers and write the product-code prefix followed by `name` in both;
/// returns the last `strlen(name)` result left in `v0` by the old body.
pub fn slogin_mc_build_file_paths(
    c: &mut Cpu,
    path_a: u32,
    path_b: u32,
    _unused: u32,
    name: u32,
) -> R<u64> {
    // memset(path_a, 0, 0x20) with the fourth argument lane still holding name.
    let _ = call_full(
        c,
        LIBC_MEMSET,
        [sx(path_a), 0, PATH_BYTES as u64, sx(name), 0, 0, 0, 0],
    )?;
    copy_save_prefix(c, path_a);
    let name_a = path_a.wrapping_add(SAVE_PREFIX_BYTES);
    let name_b = path_b.wrapping_add(SAVE_PREFIX_BYTES);
    let len = call_full(
        c,
        LIBC_STRLEN,
        [sx(name), SAVE_PREFIX as u64, 0, 0, 0, 0, 0, 0],
    )?;
    let _ = call_full(c, LIBC_MEMCPY, [sx(name_a), sx(name), len, 0, 0, 0, 0, 0])?;
    let _ = call_full(c, LIBC_STRLEN, [sx(name), 0, 0, 0, 0, 0, 0, 0])?;
    let _ = call_full(
        c,
        LIBC_MEMSET,
        [sx(path_b), 0, PATH_BYTES as u64, 0, 0, 0, 0, 0],
    )?;
    copy_save_prefix(c, path_b);
    let len = call_full(
        c,
        LIBC_STRLEN,
        [sx(name), SAVE_PREFIX as u64, 0, 0, 0, 0, 0, 0],
    )?;
    let _ = call_full(c, LIBC_MEMCPY, [sx(name_b), sx(name), len, 0, 0, 0, 0, 0])?;
    call_full(c, LIBC_STRLEN, [sx(name), 0, 0, 0, 0, 0, 0, 0])
}

// --- Adapters. --------------------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_mc_req_start_read(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = slogin_mc_start_read(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_mc_req_start_write(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = slogin_mc_start_write(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_mc_req_poll(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = slogin_mc_poll(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_mc_req_get_port_slot(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = slogin_mc_get_port_slot(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_mc_req_set_icon_sys(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = slogin_mc_set_icon_sys(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_mc_req_is_available_wrapper(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = slogin_mc_is_available_wrapper(c, arg(c, 0));
    done_u64(c, ra, r);
}

fn a_mc_req_ascii_to_sjis(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = slogin_mc_ascii_to_sjis(c, arg(c, 0), arg(c, 1));
    set_ret(c, v as u32);
    c.g[V0][0] = v;
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn a_mc_req_calc_save_size(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = slogin_mc_calc_save_size(c, arg(c, 0), arg(c, 1), arg(c, 2));
    done_u64(c, ra, r);
}

fn a_mc_req_get_checksum_iface(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = slogin_mc_get_checksum_iface(c, arg(c, 0));
    done_u64(c, ra, r);
}

fn a_mc_req_get_data_offset(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = slogin_mc_get_data_offset(c);
    done_u64(c, ra, r);
}

fn a_mc_req_split_device_index(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = slogin_mc_split_device_index(c, arg64(c, 0), arg(c, 1));
    c.g[V0][0] = v;
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn a_mc_req_build_dir_path(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = slogin_mc_build_dir_path(c, arg(c, 0), arg(c, 1), arg(c, 2));
    done_u64(c, ra, r);
}

fn a_mc_req_build_file_paths(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = slogin_mc_build_file_paths(c, arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3));
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x003f_9dc0, a_mc_req_start_read, "SLoginMc_StartRead"),
    (0x003f_9f00, a_mc_req_start_write, "SLoginMc_StartWrite"),
    (0x003f_a040, a_mc_req_poll, "SLoginMc_Poll"),
    (0x003f_a1d0, a_mc_req_get_port_slot, "SLoginMc_GetPortSlot"),
    (0x003f_a240, a_mc_req_set_icon_sys, "SLoginMc_SetIconSys"),
    (
        0x003f_a360,
        a_mc_req_is_available_wrapper,
        "SLoginMc_IsAvailable_Wrapper",
    ),
    (0x003f_a380, a_mc_req_ascii_to_sjis, "SLoginMc_AsciiToSjis"),
    (
        0x003f_a6a8,
        a_mc_req_calc_save_size,
        "SLoginMc_CalcSaveSize",
    ),
    (
        0x003f_a6c8,
        a_mc_req_get_checksum_iface,
        "SLoginMc_GetChecksumIface",
    ),
    (
        0x003f_a6e8,
        a_mc_req_get_data_offset,
        "SLoginMc_GetDataOffset",
    ),
    (
        0x003f_a708,
        a_mc_req_split_device_index,
        "SLoginMc_SplitDeviceIndex",
    ),
    (
        0x003f_a7a0,
        a_mc_req_build_dir_path,
        "SLoginMc_BuildDirPath",
    ),
    (
        0x003f_a818,
        a_mc_req_build_file_paths,
        "SLoginMc_BuildFilePaths",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA, GAME_GP};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n21/gates.tsv` row `slogin_5`).
    const GATE: u32 = DATA + 0x28d0;
    const MAGIC: u32 = 0x5e21_001e;

    // Script/counter/result words: DATA + 0x10000 .. 0x10200.
    const RESULT: u32 = DATA + 0x10000;
    const COUNTER: u32 = DATA + 0x10004;
    const UNWIND_AT: u32 = DATA + 0x10008;

    // Private fixture objects: DATA + 0x12000 .. 0x17000.
    const IFACE: u32 = DATA + 0x12000;
    const STATE: u32 = DATA + 0x13000;
    const RECORD: u32 = DATA + 0x14000;
    const NAMEBUF: u32 = DATA + 0x14200;
    const OUTBUF: u32 = DATA + 0x14400;
    const PATHA: u32 = DATA + 0x14600;
    const PATHB: u32 = DATA + 0x14800;
    const ICON: u32 = DATA + 0x15000;
    const STATE_TABLE: u32 = DATA + 0x15800;
    const OP_TABLE: u32 = DATA + 0x15900;
    const POLL_STATUS: u32 = DATA + 0x16000;
    const POLL_RESULT: u32 = DATA + 0x16004;
    const POLL_CALLS: u32 = DATA + 0x16010;
    const POLL_SYNC_STATUS: u32 = DATA + 0x16014;
    const POLL_OP_STATUS: u32 = DATA + 0x16018;
    const POLL_RET: u32 = DATA + 0x16040;

    // Save description payload sizes rounded by `SLoginMc_CalcSaveSizeImpl`: `recordSize`
    // at `+0x3cc` and `id` at `+0x4`.
    const SAVE_DESC_RECORD_SIZE: u32 = 0x3cc;
    const SAVE_DESC_ID: u32 = 0x4;
    const SPLIT_TABLE: u32 = 0x0049_73e0;
    const SPLIT_TARGETS: [u32; 8] = [
        0x003f_a72c,
        0x003f_a738,
        0x003f_a748,
        0x003f_a750,
        0x003f_a758,
        0x003f_a768,
        0x003f_a778,
        0x003f_a784,
    ];

    const SJIS_BYTES: [u8; 33] = [
        0x40, 0x49, 0x68, 0x94, 0x90, 0x93, 0x95, 0x66, 0x69, 0x6a, 0x96, 0x7b, 0x43, 0x7c, 0x44,
        0x5e, 0x46, 0x47, 0x71, 0x81, 0x72, 0x48, 0x97, 0x6d, 0x8f, 0x6e, 0x4f, 0x51, 0x65, 0x6f,
        0x62, 0x70, 0x50,
    ];

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn base_machine(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
        c.bus.write64(RESULT, 0);
        c.bus.write32(COUNTER, 0);
        c.bus.write32(UNWIND_AT, u32::MAX);
        r
    }

    /// Consume one direct-callee call ordinal; when it is the fixture's `UNWIND_AT`, return
    /// `true` with a foreign `pc` so both the old body's return check and the typed call's
    /// `Unwound` take their early exit.
    fn direct_unwind(c: &mut Cpu) -> bool {
        let n = c.bus.read32(COUNTER);
        c.bus.write32(COUNTER, n.wrapping_add(1));
        if n == c.bus.read32(UNWIND_AT) {
            c.g[V0][0] = 0;
            c.pc = 0xdead_0000;
            true
        } else {
            false
        }
    }

    macro_rules! fallback_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident;)*) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c, prev_cell($name), ssx3_ee::$shard::$gen);
                    }
                    if direct_unwind(c) {
                        return;
                    }
                    fall_back(c, prev_cell($name), ssx3_ee::$shard::$gen);
                }
            )*

            fn hook_fallback_fakes() {
                $(hook(std::ptr::addr_of_mut!(ssx3_ee::$shard::$slot), $name, prev_cell($name));)*
            }
        };
    }

    fallback_fakes! {
        fake_is_initialized s14 OVERRIDE_003F9208 f_003f9208__generated;
        fake_set_error s14 OVERRIDE_003F86F0 f_003f86f0__generated;
        fake_split_device_index s14 OVERRIDE_003FA708 f_003fa708__generated;
        fake_validate_icon_sys s15 OVERRIDE_003FB308 f_003fb308__generated;
        fake_is_available s15 OVERRIDE_003FB278 f_003fb278__generated;
        fake_calc_save_size_impl s15 OVERRIDE_003FB280 f_003fb280__generated;
        fake_get_checksum_iface_impl s15 OVERRIDE_003FB2C8 f_003fb2c8__generated;
        fake_get_data_offset_impl s15 OVERRIDE_003FB300 f_003fb300__generated;
        fake_set_busy s15 OVERRIDE_003FB2F8 f_003fb2f8__generated;
    }

    fn fake_memset(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_memset),
                ssx3_ee::s15::f_00416210__generated,
            );
        }
        if direct_unwind(c) {
            return;
        }
        let dst = c.g[A0][0] as u32;
        let val = c.g[A1][0] as u32 as u8;
        let n = c.g[A2][0] as u32;
        for i in 0..n {
            c.sb(dst.wrapping_add(i), val as u64);
        }
        c.g[V0][0] = sx(dst);
        c.g[A1][0] = 0;
        c.g[A2][0] = 0;
        c.g[A3][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_memcpy(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_memcpy),
                ssx3_ee::s15::f_0041605c__generated,
            );
        }
        if direct_unwind(c) {
            return;
        }
        let dst = c.g[A0][0] as u32;
        let src = c.g[A1][0] as u32;
        let n = c.g[A2][0] as u32;
        for i in 0..n {
            let b = c.lbu(src.wrapping_add(i));
            c.sb(dst.wrapping_add(i), b);
        }
        c.g[V0][0] = sx(dst);
        c.g[A1][0] = 0;
        c.g[A2][0] = 0;
        c.g[A3][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_strlen(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_strlen),
                ssx3_ee::s15::f_00416810__generated,
            );
        }
        if direct_unwind(c) {
            return;
        }
        let p = c.g[A0][0] as u32;
        let mut n = 0u32;
        while n < 0x1000 && c.lbu(p.wrapping_add(n)) != 0 {
            n += 1;
        }
        c.g[V0][0] = sx(n);
        c.g[A1][0] = 0;
        c.g[A2][0] = 0;
        c.g[A3][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn ensure_hooks() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook_fallback_fakes();
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_00416210),
                fake_memset,
                prev_cell(fake_memset),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_0041605C),
                fake_memcpy,
                prev_cell(fake_memcpy),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_00416810),
                fake_strlen,
                prev_cell(fake_strlen),
            );
        });
    }

    fn arm(c: &mut Cpu) {
        ensure_hooks();
        c.bus.write32(GATE, MAGIC);
    }

    macro_rules! wrapped {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
        };
    }

    // --- StartRead / StartWrite. --------------------------------------------------------------
    // Classes `seed % 6`: not initialised, null record, busy request, aligned copy, record 1
    // byte off, record and body both 4 bytes off (unaligned copy). `(seed / 6) % 3` chooses no
    // direct-callee unwind, an unwind at IsInitialized, or at SetError; `(seed / 18) % 2` unwinds
    // the indirect read/write callback (so the branch after it is taken too). The last copied
    // qword (`src+0x50`) is zeroed in the fixture, so the old body's stale a3 at the callback is
    // zero as well.

    fn transfer_miss(c: &mut Cpu, target: u32) {
        fakes::fake_call(c, target);
        if c.bus.read32(GATE) == MAGIC && c.bus.read32(UNWIND_AT + 4) != 0 {
            c.g[V0][0] = 0;
            c.pc = 0xdead_0000;
        }
    }

    fn transfer_fixture(c: &mut Cpu, seed: u32, write: bool) {
        let entry = if write { 0x003f_9f00 } else { 0x003f_9dc0 };
        let _r = base_machine(c, seed, entry);
        c.hooks.miss = transfer_miss;
        let class = seed % 6;
        c.bus
            .write32(GAME_GP + IFACE_GP, if class == 0 { 0 } else { IFACE });
        let state = if class == 5 { STATE } else { STATE + 4 };
        c.bus.write32(GAME_GP + STATE_GP, state);
        for i in 0..0x20u32 {
            c.bus.write32(STATE + 4 * i, 0x5a5a_5a00 | (i + 1));
        }
        c.bus.write32(state, if class == 2 { 1 } else { 0 });
        c.bus.write32(
            IFACE + if write { DRV_WRITE } else { DRV_READ },
            fakes::FAKE,
        );
        let rec = match class {
            4 => RECORD + 1,
            5 => RECORD + 4,
            _ => RECORD,
        };
        c.g[A0][0] = if class == 1 { 0 } else { sx(rec) };
        c.g[A1][0] = sx(OUTBUF);
        c.g[A2][0] = sx(seed ^ 0x1234);
        c.g[A3][0] = 0;
        for i in 0..0x68u32 {
            c.bus.write8(RECORD + i, (0x10 + ((i ^ seed) % 0x60)) as u8);
        }
        for i in 0..0x10u32 {
            c.bus.write8(RECORD + 0x50 + i, 0);
        }
        let unw = match (seed / 6) % 3 {
            0 => u32::MAX,
            1 => 0,
            _ => 1,
        };
        c.bus.write32(UNWIND_AT, unw);
        c.bus.write32(UNWIND_AT + 4, ((seed / 18) % 2) as u32);
        arm(c);
    }

    wrapped!(old_start_read, ssx3_ee::s14::f_003f9dc0__generated);
    wrapped!(new_start_read, a_mc_req_start_read);
    wrapped!(old_start_write, ssx3_ee::s14::f_003f9f00__generated);
    wrapped!(new_start_write, a_mc_req_start_write);

    #[test]
    fn slogin_mc_start_read_boundary() {
        fakes::boundary(old_start_read, new_start_read, 36, &|c, seed| {
            transfer_fixture(c, seed, false);
        });
    }

    #[test]
    fn slogin_mc_start_write_boundary() {
        fakes::boundary(old_start_write, new_start_write, 36, &|c, seed| {
            transfer_fixture(c, seed, true);
        });
    }

    // --- Poll. --------------------------------------------------------------------------------
    // `seed % 13`: not initialised, no sync callback, null status pointer, null result pointer,
    // idle, idle but busy, active, completed with state-handler result 10, result 16, op handler
    // changing the status (9), op 5 (clear busy), op 0 (no clear), and op `[2,7,11,12,13]`
    // (all clear-busy arms). `(seed / 13) % 3`: no unwind / unwind at IsInitialized / at
    // SetBusy. `(seed / 39) % 5` picks the class-12 op word.

    fn poll_miss(c: &mut Cpu, target: u32) {
        let n = c.bus.read32(POLL_CALLS);
        c.bus.write32(POLL_CALLS, n.wrapping_add(1));
        fakes::fake_call(c, target);
        if c.bus.read32(GATE) != MAGIC {
            return;
        }
        match n {
            0 => {
                let status = c.bus.read32(POLL_SYNC_STATUS);
                let at = c.g[A0][0] as u32;
                c.sw(at, status as u64);
            }
            2 => {
                let st = c.bus.read32(POLL_OP_STATUS);
                if st != 0 {
                    let at = c.g[A1][0] as u32;
                    c.sw(at, st as u64);
                }
            }
            _ => {}
        }
        let v = c.bus.read32(POLL_RET + 4 * n.min(7));
        c.g[V0][0] = sx(v);
    }

    fn poll_fixture(c: &mut Cpu, seed: u32) {
        let _r = base_machine(c, seed, 0x003f_a040);
        c.hooks.miss = poll_miss;
        let class = seed % 13;
        let stage_sel = (seed / 39) % 5;
        c.bus
            .write32(GAME_GP + IFACE_GP, if class == 0 { 0 } else { IFACE });
        c.bus.write32(GAME_GP + STATE_GP, STATE);
        for i in 0..0x20u32 {
            c.bus.write32(STATE + 4 * i, 0x5a5a_5a00 | (i + 1));
        }
        let op_val = match class {
            5 | 10 => 5,
            12 => [2u32, 7, 11, 12, 13][stage_sel as usize],
            7 => 0x7a00_0000 | seed,
            _ => 0,
        };
        c.bus.write32(STATE, op_val);
        c.bus.write32(STATE + 4, 1 + seed % 7);
        for i in 0..0x110u32 {
            c.bus.write32(IFACE + 4 * i, 0xa5a5_a5a5);
        }
        c.bus
            .write32(IFACE + DRV_SYNC, if class == 1 { 0 } else { fakes::FAKE });
        c.bus.write32(IFACE + DRV_STATE_HANDLERS, STATE_TABLE);
        c.bus.write32(IFACE + DRV_OP_HANDLERS, OP_TABLE);
        for i in 0..16u32 {
            c.bus
                .write32(STATE_TABLE + 4 * i, fakes::FAKE + 0x200 + 0x10 * i);
            c.bus
                .write32(OP_TABLE + 4 * i, fakes::FAKE + 0x100 + 0x10 * i);
        }
        let status = match class {
            4 | 5 => 0,
            6 => 1,
            _ => 2,
        };
        c.bus.write32(POLL_STATUS, status);
        c.bus.write32(POLL_RESULT, seed ^ 0x44);
        c.bus.write32(POLL_CALLS, 0);
        c.bus.write32(POLL_SYNC_STATUS, status);
        c.bus
            .write32(POLL_OP_STATUS, if class == 9 { 3 } else { 0 });
        c.bus.write32(POLL_RET, 4);
        c.bus.write32(
            POLL_RET + 4,
            match class {
                7 => 10,
                8 => 16,
                _ => 5,
            },
        );
        c.bus.write32(POLL_RET + 8, 6);
        c.g[A0][0] = match class {
            2 => 0,
            _ => sx(POLL_STATUS),
        };
        c.g[A1][0] = match class {
            3 => 0,
            _ => sx(POLL_RESULT),
        };
        c.g[A2][0] = 0;
        c.g[A3][0] = 0;
        let unw = match (seed / 13) % 3 {
            0 => u32::MAX,
            1 => 0,
            _ => 1,
        };
        c.bus.write32(UNWIND_AT, unw);
        arm(c);
    }

    wrapped!(old_poll, ssx3_ee::s14::f_003fa040__generated);
    wrapped!(new_poll, a_mc_req_poll);

    #[test]
    fn slogin_mc_poll_boundary() {
        fakes::boundary(old_poll, new_poll, 195, &|c, seed| {
            poll_fixture(c, seed);
        });
    }

    // --- GetPortSlot. -------------------------------------------------------------------------
    // `seed % 4`: null output (12), not initialized (2), a 64-bit-wide device index (8, 9,
    // 1<<32|3, u64::MAX: 9), and a valid device `(seed / 4) % 8` split through the seeded table.
    // `(seed / 32) % 4` crosses no unwind / unwind at IsInitialized / at SplitDeviceIndex / none.

    fn port_slot_fixture(c: &mut Cpu, seed: u32) {
        let _r = base_machine(c, seed, 0x003f_a1d0);
        for (i, target) in SPLIT_TARGETS.iter().enumerate() {
            put32(c, SPLIT_TABLE + 4 * i as u32, *target);
        }
        let class = seed % 4;
        c.bus.write32(OUTBUF, 0xcccc_cccc);
        c.bus
            .write32(GAME_GP + IFACE_GP, if class <= 1 { 0 } else { IFACE });
        c.bus.write32(GAME_GP + STATE_GP, STATE);
        let device: u64 = if class == 2 {
            [8u64, 9, (1u64 << 32) | 3, u64::MAX][((seed / 4) % 4) as usize]
        } else {
            (seed / 4 % 8) as u64
        };
        c.g[A0][0] = device;
        c.g[A1][0] = if class == 0 { 0 } else { sx(OUTBUF) };
        c.g[A2][0] = 0;
        c.g[A3][0] = 0;
        let unw = match (seed / 32) % 4 {
            0 => u32::MAX,
            1 => 0,
            2 => 1,
            _ => u32::MAX,
        };
        c.bus.write32(UNWIND_AT, unw);
        arm(c);
    }

    wrapped!(old_port_slot, ssx3_ee::s14::f_003fa1d0__generated);
    wrapped!(new_port_slot, a_mc_req_get_port_slot);

    #[test]
    fn slogin_mc_get_port_slot_boundary() {
        fakes::boundary(old_port_slot, new_port_slot, 128, &|c, seed| {
            port_slot_fixture(c, seed);
        });
    }

    // --- SetIconSys. --------------------------------------------------------------------------
    // `seed % 7`: null icon, uninitialised card, aligned copy, icon +4 (unaligned copy), driver
    // +4 (unaligned copy), both +4, and an icon pointer whose low word is zero but whose full
    // 64 bits are set (the copy reads from RAM 0; the validation must still see a non-null
    // pointer). `(seed / 7) % 4`: no unwind / unwind at IsInitialized / at CalcSaveSizeImpl / at
    // ValidateIconSys. `(seed / 28) % 4` makes the rounded payload sizes whole or partial.

    fn set_icon_sys_fixture(c: &mut Cpu, seed: u32) {
        let _r = base_machine(c, seed, 0x003f_a240);
        let class = seed % 7;
        let icon_lo = ICON + if matches!(class, 3 | 5) { 4 } else { 0 };
        let iface = IFACE + if matches!(class, 4 | 5) { 4 } else { 0 };
        for i in 0..0x100u32 {
            c.bus.write32(
                ICON + 4 * i,
                0x1111_0000 | (i.wrapping_mul(0x9e37).wrapping_add(seed)),
            );
        }
        let round = (seed / 28) % 4;
        let first = match round {
            0 => 0x0001_2345,
            1 => 0x0000_0400,
            2 => 0x0002_0001,
            _ => 0,
        };
        let second = match round {
            0 => 0x0000_0801,
            1 => 0x0000_0800,
            2 => 0x0000_0001,
            _ => 0,
        };
        if class != 6 {
            c.bus.write32(icon_lo + SAVE_DESC_RECORD_SIZE, first);
            c.bus.write32(icon_lo + SAVE_DESC_ID, second);
            for i in 0..8u32 {
                c.bus.write8(icon_lo + 0x3b0 + i, 0);
            }
        }
        for i in 0..0x110u32 {
            c.bus.write32(iface + 4 * i, 0xa5a5_a5a5);
        }
        c.bus
            .write32(GAME_GP + IFACE_GP, if class == 1 { 0 } else { iface });
        c.bus.write32(GAME_GP + STATE_GP, STATE);
        c.g[A0][0] = match class {
            0 => 0,
            6 => 1u64 << 40,
            _ => sx(icon_lo),
        };
        c.g[A1][0] = 0;
        c.g[A2][0] = 0;
        c.g[A3][0] = 0;
        let unw = match (seed / 7) % 4 {
            0 => u32::MAX,
            1 => 0,
            2 => 1,
            _ => 2,
        };
        c.bus.write32(UNWIND_AT, unw);
        arm(c);
    }

    wrapped!(old_set_icon, ssx3_ee::s14::f_003fa240__generated);
    wrapped!(new_set_icon, a_mc_req_set_icon_sys);

    #[test]
    fn slogin_mc_set_icon_sys_boundary() {
        fakes::boundary(old_set_icon, new_set_icon, 112, &|c, seed| {
            set_icon_sys_fixture(c, seed);
        });
    }

    // --- IsAvailable_Wrapper. -----------------------------------------------------------------
    // Name pointer in a0 and zero unused lanes; `seed % 3 == 0` unwinds the forwarded call.

    fn is_available_fixture(c: &mut Cpu, seed: u32) {
        let _r = base_machine(c, seed, 0x003f_a360);
        c.g[A0][0] = sx(NAMEBUF);
        c.g[A1][0] = 0;
        c.g[A2][0] = 0;
        c.g[A3][0] = 0;
        c.bus
            .write32(UNWIND_AT, if seed % 3 == 0 { 0 } else { u32::MAX });
        arm(c);
    }

    wrapped!(old_avail_wrap, ssx3_ee::s14::f_003fa360__generated);
    wrapped!(new_avail_wrap, a_mc_req_is_available_wrapper);

    #[test]
    fn slogin_mc_is_available_wrapper_boundary() {
        fakes::boundary(old_avail_wrap, new_avail_wrap, 24, &|c, seed| {
            is_available_fixture(c, seed);
        });
    }

    // --- AsciiToSjis. -------------------------------------------------------------------------
    // 19 first characters covering every conversion branch (<0x30, digits, 0x3a..0x40,
    // uppercase, 0x5b..0x60, lowercase, 0x7b..0x7f, and the high-byte sign-extended path used by
    // 0x81/0x98/0xff) crossed with empty, one-, two- and three-character strings. The
    // double-byte 0x81..0x98 arm of the sign-extended char is unreachable from byte input (as in
    // the old body) and is implemented for completeness.

    const SJIS_INPUTS: [u8; 19] = [
        0x20, 0x21, 0x2f, 0x30, 0x39, 0x3a, 0x40, 0x41, 0x5a, 0x5b, 0x60, 0x61, 0x7a, 0x7b, 0x7e,
        0x7f, 0x81, 0x98, 0xff,
    ];

    fn sjis_fixture(c: &mut Cpu, seed: u32) {
        let _r = base_machine(c, seed, 0x003f_a380);
        for (i, b) in SJIS_BYTES.iter().enumerate() {
            c.bus.write8(SJIS_TABLE + i as u32, *b);
        }
        for i in 0..0x40u32 {
            c.bus.write8(OUTBUF + i, 0xa5);
        }
        let first = SJIS_INPUTS[(seed % 19) as usize];
        let variant = (seed / 19) % 6;
        let second = SJIS_INPUTS[((seed / 19).wrapping_mul(5).wrapping_add(3) % 19) as usize];
        let third = SJIS_INPUTS[((seed / 19).wrapping_mul(7).wrapping_add(9) % 19) as usize];
        let mut chars = [0u8; 3];
        let len = match variant {
            0 => {
                chars[0] = first;
                1
            }
            1 => {
                chars[0] = first;
                chars[1] = second;
                2
            }
            2 => {
                chars[0] = first;
                chars[1] = second;
                chars[2] = third;
                3
            }
            3 => 0,
            4 => {
                chars[0] = second;
                chars[1] = first;
                2
            }
            _ => {
                chars[0] = first;
                chars[1] = 0x30;
                chars[2] = second;
                3
            }
        };
        for i in 0..len {
            c.bus.write8(NAMEBUF + i as u32, chars[i as usize]);
        }
        c.bus.write8(NAMEBUF + len as u32, 0);
        c.g[A0][0] = sx(NAMEBUF);
        c.g[A1][0] = sx(OUTBUF);
        c.g[A2][0] = 0;
        c.g[A3][0] = 0;
    }

    wrapped!(old_sjis, ssx3_ee::s14::f_003fa380__generated);
    wrapped!(new_sjis, a_mc_req_ascii_to_sjis);

    #[test]
    fn slogin_mc_ascii_to_sjis_boundary() {
        fakes::boundary_mapped(
            old_sjis,
            new_sjis,
            114,
            &|c, seed| {
                sjis_fixture(c, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- CalcSaveSize. ------------------------------------------------------------------------
    // Whole and partial KiB payloads at both fields; `seed % 3 == 0` unwinds the forwarded call.

    fn calc_save_fixture(c: &mut Cpu, seed: u32) {
        let mut r = base_machine(c, seed, 0x003f_a6a8);
        fill(c, &mut r, ICON, 0x400 / 4);
        let kib = |r: &mut Rng, partial: bool| {
            let whole = r.next_u32() & 0x7fff_fc00;
            if partial {
                whole | (1 + (seed / 4 % 0x3ff))
            } else {
                whole
            }
        };
        let first = kib(&mut r, seed % 2 == 1);
        let second = kib(&mut r, seed / 2 % 2 == 1);
        c.bus.write32(
            ICON + SAVE_DESC_RECORD_SIZE,
            if seed % 12 == 0 { 0 } else { first },
        );
        c.bus.write32(ICON + SAVE_DESC_ID, second);
        c.bus.write32(OUTBUF, 0x1111_1111);
        c.bus.write32(OUTBUF + 4, 0x2222_2222);
        c.g[A0][0] = sx(ICON);
        c.g[A1][0] = sx(OUTBUF);
        c.g[A2][0] = sx(OUTBUF + 4);
        c.g[A3][0] = 0;
        c.bus
            .write32(UNWIND_AT, if seed % 3 == 0 { 0 } else { u32::MAX });
        arm(c);
    }

    wrapped!(old_calc_save, ssx3_ee::s14::f_003fa6a8__generated);
    wrapped!(new_calc_save, a_mc_req_calc_save_size);

    #[test]
    fn slogin_mc_calc_save_size_boundary() {
        fakes::boundary(old_calc_save, new_calc_save, 48, &|c, seed| {
            calc_save_fixture(c, seed);
        });
    }

    // --- GetChecksumIface. --------------------------------------------------------------------
    // Null and non-null output pointer; `(seed / 2) % 3 == 0` unwinds the forwarded call.

    fn checksum_fixture(c: &mut Cpu, seed: u32) {
        let _r = base_machine(c, seed, 0x003f_a6c8);
        let out = if seed % 2 == 0 { 0 } else { OUTBUF };
        c.bus.write32(OUTBUF, 0x5a5a_5a5a);
        c.g[A0][0] = sx(out);
        c.g[A1][0] = 0;
        c.g[A2][0] = 0;
        c.g[A3][0] = 0;
        c.bus
            .write32(UNWIND_AT, if (seed / 2) % 3 == 0 { 0 } else { u32::MAX });
        arm(c);
    }

    wrapped!(old_checksum, ssx3_ee::s14::f_003fa6c8__generated);
    wrapped!(new_checksum, a_mc_req_get_checksum_iface);

    #[test]
    fn slogin_mc_get_checksum_iface_boundary() {
        fakes::boundary(old_checksum, new_checksum, 24, &|c, seed| {
            checksum_fixture(c, seed);
        });
    }

    // --- GetDataOffset. -----------------------------------------------------------------------
    // Zero argument lanes; `seed % 3 == 0` unwinds the forwarded call.

    fn data_offset_fixture(c: &mut Cpu, seed: u32) {
        let _r = base_machine(c, seed, 0x003f_a6e8);
        c.g[A0][0] = 0;
        c.g[A1][0] = 0;
        c.g[A2][0] = 0;
        c.g[A3][0] = 0;
        c.bus
            .write32(UNWIND_AT, if seed % 3 == 0 { 0 } else { u32::MAX });
        arm(c);
    }

    wrapped!(old_data_offset, ssx3_ee::s14::f_003fa6e8__generated);
    wrapped!(new_data_offset, a_mc_req_get_data_offset);

    #[test]
    fn slogin_mc_get_data_offset_boundary() {
        fakes::boundary(old_data_offset, new_data_offset, 12, &|c, seed| {
            data_offset_fixture(c, seed);
        });
    }

    // --- SplitDeviceIndex. --------------------------------------------------------------------
    // Every device 0..7, out-of-range values 8..11, high-word-only out-of-range values
    // (1<<32|d, u64::MAX), and four output alignments; the output bytes start non-zero.

    fn split_fixture(c: &mut Cpu, seed: u32) {
        let _r = base_machine(c, seed, 0x003f_a708);
        for (i, target) in SPLIT_TARGETS.iter().enumerate() {
            put32(c, SPLIT_TABLE + 4 * i as u32, *target);
        }
        let d = seed % 12;
        let v = (seed / 12) % 8;
        let device: u64 = match d {
            0..=7 => d as u64,
            8 => (8 + (seed / 12 % 4)) as u64,
            9 => (1u64 << 32) | v as u64,
            10 => u64::MAX,
            _ => v as u64,
        };
        let out = OUTBUF + (seed / 48) % 4;
        c.bus.write32(OUTBUF, 0xcccc_cccc);
        c.g[A0][0] = device;
        c.g[A1][0] = sx(out);
        c.g[A2][0] = 0;
        c.g[A3][0] = 0;
    }

    wrapped!(old_split, ssx3_ee::s14::f_003fa708__generated);
    wrapped!(new_split, a_mc_req_split_device_index);

    #[test]
    fn slogin_mc_split_device_index_boundary() {
        fakes::boundary_mapped(
            old_split,
            new_split,
            144,
            &|c, seed| {
                split_fixture(c, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- BuildDirPath. ------------------------------------------------------------------------
    // Name lengths 0..21 in steps of 3 crossed with output alignments 0..3; `(seed / 32) % 5`
    // selects no unwind or an unwind at memset, strlen, memcpy or the final strlen.

    fn build_dir_fixture(c: &mut Cpu, seed: u32) {
        let _r = base_machine(c, seed, 0x003f_a7a0);
        let base = seed % 32;
        let len = (base % 8) * 3;
        let align = (base / 8) % 4;
        let out = OUTBUF + align;
        for i in 0..0x50u32 {
            c.bus.write8(OUTBUF + i, 0xa5);
        }
        for i in 0..len {
            c.bus.write8(NAMEBUF + i, b'A' + ((i + seed) % 26) as u8);
        }
        c.bus.write8(NAMEBUF + len, 0);
        c.bus.write32(NAMEBUF + len + 1, 0x7777_7777);
        c.bus
            .write8(PATH_LEAD, if (seed / 32) % 2 == 0 { b'*' } else { 0xb0 });
        c.g[A0][0] = sx(out);
        c.g[A1][0] = 0x1234;
        c.g[A2][0] = sx(NAMEBUF);
        c.g[A3][0] = 0;
        let unw = match (seed / 32) % 5 {
            0 => u32::MAX,
            1 => 0,
            2 => 1,
            3 => 2,
            _ => 3,
        };
        c.bus.write32(UNWIND_AT, unw);
        arm(c);
    }

    wrapped!(old_build_dir, ssx3_ee::s14::f_003fa7a0__generated);
    wrapped!(new_build_dir, a_mc_req_build_dir_path);

    #[test]
    fn slogin_mc_build_dir_path_boundary() {
        fakes::boundary(old_build_dir, new_build_dir, 160, &|c, seed| {
            build_dir_fixture(c, seed);
        });
    }

    #[test]
    fn dir_path_matches_pointer() {
        let mut c = crate::difftest::fresh();
        crate::difftest::elf_image(&mut c);
        let name = |c: &mut Cpu, len: u32| {
            for i in 0..len {
                c.bus.write8(NAMEBUF + i, b'A' + (i % 26) as u8);
            }
            c.bus.write8(NAMEBUF + len, 0);
        };
        for len in 0..=30 {
            name(&mut c, len);
            assert!(slogin_mc_build_dir_path(&mut c, OUTBUF, 0, NAMEBUF).is_ok());
            let copied: [u8; 32] = std::array::from_fn(|i| c.bus.read8(OUTBUF + i as u32));
            assert_eq!(dir_path(&mut c, NAMEBUF), copied);
        }
        let longest = dir_path(&mut c, NAMEBUF);
        for len in [31, 32, 60] {
            name(&mut c, len);
            assert_eq!(dir_path(&mut c, NAMEBUF), longest);
        }
    }

    #[test]
    fn sjis_text_matches_pointer() {
        let mut c = crate::difftest::fresh();
        crate::difftest::elf_image(&mut c);
        for text in [&b""[..], b"SSX 3", b"az AZ 09", b"-.!\x7f\x80\xff"] {
            for (at, &byte) in (NAMEBUF..).zip(text.iter().chain(&[0])) {
                c.bus.write8(at, byte);
            }
            for i in 0..0x40 {
                c.bus.write8(OUTBUF + i, 0xa5);
            }
            slogin_mc_ascii_to_sjis(&mut c, NAMEBUF, OUTBUF);
            let mut written: Vec<u8> = (0..0x40).map(|i| c.bus.read8(OUTBUF + i)).collect();
            while written.last() == Some(&0xa5) {
                written.pop();
            }
            assert_eq!(sjis_text(&mut c, NAMEBUF), written);
        }
    }

    // --- BuildFilePaths. ----------------------------------------------------------------------
    // Name lengths 0, 6, 15 and 21, prefix 9th-byte values 0x38 and 0xb8 (`lb` sign extension),
    // aligned/unaligned path-buffer pairs, and every one of the 8 libc call sites (plus no
    // unwind) as the direct-callee unwind ordinal.

    fn build_files_fixture(c: &mut Cpu, seed: u32) {
        let _r = base_machine(c, seed, 0x003f_a818);
        for (i, b) in b"PSCD10088".iter().enumerate() {
            c.bus.write8(SAVE_PREFIX + i as u32, *b);
        }
        let mode = seed % 9;
        let len_idx = (seed / 9) % 4;
        let prefix_variant = (seed / 36) % 2;
        let align_sel = (seed / 72) % 2;
        if prefix_variant == 1 {
            c.bus.write8(SAVE_PREFIX + 8, 0xb8);
        }
        let len = [0u32, 6, 15, 21][len_idx as usize];
        for i in 0..0x50u32 {
            c.bus.write8(PATHA + i, 0xa5);
            c.bus.write8(PATHB + i, 0x5a);
        }
        for i in 0..len {
            c.bus.write8(NAMEBUF + i, b'A' + ((i + seed) % 26) as u8);
        }
        c.bus.write8(NAMEBUF + len, 0);
        c.bus.write32(NAMEBUF + len + 1, 0x7777_7777);
        let path_a = PATHA + if align_sel == 0 { 0 } else { 3 };
        let path_b = PATHB + if align_sel == 0 { 1 } else { 0 };
        c.g[A0][0] = sx(path_a);
        c.g[A1][0] = sx(path_b);
        c.g[A2][0] = 0x1234;
        c.g[A3][0] = sx(NAMEBUF);
        c.bus
            .write32(UNWIND_AT, if mode == 0 { u32::MAX } else { mode - 1 });
        arm(c);
    }

    wrapped!(old_build_files, ssx3_ee::s14::f_003fa818__generated);
    wrapped!(new_build_files, a_mc_req_build_file_paths);

    #[test]
    fn slogin_mc_build_file_paths_boundary() {
        fakes::boundary(old_build_files, new_build_files, 144, &|c, seed| {
            build_files_fixture(c, seed);
        });
    }
}
