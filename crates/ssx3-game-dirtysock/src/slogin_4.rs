//! `slogin_4` (dirtysock): the memory-card request starters, native (cluster n21, list
//! `list-n21-dirtysock-slogin-4`).
//!
//! `mcReq_current` (`gp+0x1ae8`) and `mcReq_driver` (`gp+0x1aec`) stay in guest RAM at their
//! game addresses and layouts, because other areas and the register-level card-step code still
//! read them; their fields are reached through the named offsets below. Calls to every other
//! function stay `call_lanes` calls by address so the call logs match the generated bodies'
//! argument lanes (same-unit callees included).
//!
//! The two 0x60-byte copies (`SLoginMc_GetFileState`, `SLoginMc_StartClose`, `SLoginMc_StartSeek`)
//! use the same 32-byte chunks with the aligned `ld`/`sd` or unaligned `ldl`/`ldr`+`sdl`/`sdr`
//! paths as the old bodies, keeping the last chunk's words for the stale register lanes the old
//! bodies leave in `a1..a3`.
//!
//! Floats: none. Not reproduced on purpose: cycle charges, stack frames and saved registers,
//! event back-edge delivery in the 60 Hz boundary fixtures (native code charges no cycles), and
//! the stale argument lanes of callees that ignore them. Kernel services: none.

use crate::abi::{arg, arg64, set_ret};
use crate::call::{call_ptr, Unwound, JOB_RA};
use crate::events::{deliver_event_here, event_due};
use crate::guest::Addr;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const SLOGIN_MC_IS_INITIALIZED: u32 = 0x003f_9208;
const TIB_EXT_MEM_ALLOC: u32 = 0x0026_6728;
const TIB_EXT_MEM_FREE: u32 = 0x0026_6760;
const MEMSET: u32 = 0x0041_6210;
const STRLEN: u32 = 0x0041_6810;
const STRCPY: u32 = 0x0041_66f4;
const SLOGIN_MC_SET_ERROR: u32 = 0x003f_86f0;
const SLOGIN_MC_COUNT_DEVICES: u32 = 0x003f_86b8;
const SLOGIN_MC_FIRST_DEVICE: u32 = 0x003f_8550;
const SLOGIN_MC_LAST_DEVICE: u32 = 0x003f_8588;
const SLOGIN_MC_SET_BUSY: u32 = 0x003f_b2f8;
const SLOGIN_MC_GET_DATA_OFFSET: u32 = 0x003f_a6e8;

// --- Guest state and offsets. ------------------------------------------------------------------

/// `gp` words: the current card request (`mcReq_current`) and the card driver (`mcReq_driver`).
const MC_REQ_CURRENT_GP: u32 = 0x1ae8;
const MC_REQ_DRIVER_GP: u32 = 0x1aec;

/// `sMcReq` fields: operation/busy word (`+0`), state (`+4`), recorded error (`+8`), the open
/// file's handle at the start of the 0x60-byte body (`+0xc`), selected device (`+0x10`), the
/// directory name buffer (`+0x54`, up to `+0x6c`), the scan direction (`+0x6c`) and the expected
/// offset (`+0x70`).
const MC_OP: u32 = 0x0;
const MC_ST: u32 = 0x4;
#[cfg(all(test, feature = "ee-reference"))]
const MC_ERROR: u32 = 0x8;
const MC_PORT: u32 = 0xc;
const MC_DEVICE: u32 = 0x10;
const MC_DIR_NAME: u32 = 0x54;
const MC_SCAN_DIR: u32 = 0x6c;
const MC_EXPECTED: u32 = 0x70;

/// `sMcDrv` fields/callbacks: the allocated driver block at `+0x428`, the start-operation
/// callback (`+0x10`), the seek callback (`+0x34`) and the close callback (`+0x38`).
const DRV_MEMORY: u32 = 0x428;
const DRV_START_OP: u32 = 0x10;
const DRV_SEEK: u32 = 0x34;
const DRV_CLOSE: u32 = 0x38;

/// Sizes and limits used by the starters.
const DRV_BYTES: u64 = 0x42c;
const REQ_BYTES: u64 = 0x74;
const REQUEST_BODY_BYTES: u64 = 0x60;
const NAME_LIMIT: u64 = 0x18;

/// The two `.rodata` pointers stored in the driver block after the request copy.
const DRV_ROOT_A: u32 = 0x0045_1468;
const DRV_ROOT_B: u32 = 0x0045_14a0;

/// Event back-edge heads of the copy loops.
const GET_STATE_ALIGNED_HEAD: u32 = 0x003f_9660;
const GET_STATE_UNALIGNED_HEAD: u32 = 0x003f_960c;
const START_CLOSE_ALIGNED_HEAD: u32 = 0x003f_9be0;
const START_CLOSE_UNALIGNED_HEAD: u32 = 0x003f_9b88;
const START_SEEK_ALIGNED_HEAD: u32 = 0x003f_9d18;
const START_SEEK_UNALIGNED_HEAD: u32 = 0x003f_9cc4;
const INIT_DEVICE_HEAD: u32 = 0x003f_93c0;
const INIT_ALL_DEVICES_HEAD: u32 = 0x003f_9408;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn gp(c: &Cpu, off: u32) -> u32 {
    (c.g[GP][0] as u32).wrapping_add(off)
}

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// Call `target` with whole 64-bit `a0..a3` lanes and return its whole 64-bit `v0`.
fn call_lanes(c: &mut Cpu, target: u32, lanes: [u64; 4]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3].into_iter().zip(lanes) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// Copy 0x60 bytes from `src` to `dst` in 32-byte chunks, choosing the aligned or unaligned
/// access path exactly as the old loops do; returns the last chunk's first three words (the
/// stale `a1..a3` lanes the old loops leave behind). Event checks at the old loop heads keep
/// the back-edge delivery points.
fn copy_60(c: &mut Cpu, src: u32, dst: u32, aligned_head: u32, unaligned_head: u32) -> [u64; 3] {
    let aligned = ((src | dst) & 7) == 0;
    let end = src.wrapping_add(REQUEST_BODY_BYTES as u32);
    let mut s = src;
    let mut d = dst;
    let mut last: [u64; 3];
    loop {
        let (q0, q1, q2, q3) = if aligned {
            (
                c.ld(s),
                c.ld(s.wrapping_add(8)),
                c.ld(s.wrapping_add(0x10)),
                c.ld(s.wrapping_add(0x18)),
            )
        } else {
            (
                Addr(s).read_u64_unaligned(c),
                Addr(s.wrapping_add(8)).read_u64_unaligned(c),
                Addr(s.wrapping_add(0x10)).read_u64_unaligned(c),
                Addr(s.wrapping_add(0x18)).read_u64_unaligned(c),
            )
        };
        if aligned {
            c.sd(d, q0);
            c.sd(d.wrapping_add(8), q1);
            c.sd(d.wrapping_add(0x10), q2);
            c.sd(d.wrapping_add(0x18), q3);
        } else {
            Addr(d).write_u64_unaligned(c, q0);
            Addr(d.wrapping_add(8)).write_u64_unaligned(c, q1);
            Addr(d.wrapping_add(0x10)).write_u64_unaligned(c, q2);
            Addr(d.wrapping_add(0x18)).write_u64_unaligned(c, q3);
        }
        last = [q0, q1, q2];
        s = s.wrapping_add(0x20);
        d = d.wrapping_add(0x20);
        if s == end {
            break;
        }
        if event_due(c) {
            deliver_event_here(
                c,
                if aligned {
                    aligned_head
                } else {
                    unaligned_head
                },
            );
        }
    }
    last
}

// --- SLoginMc_Init. ----------------------------------------------------------------------------

/// `int SLoginMc_Init(void* devices, void* record, int heap)` (0x3f9218): when the card driver
/// is not yet up, validate the device list (`devices` non-null, `devices[0] != -1`) and the
/// 17-word driver record (`record` non-null, no zero word in `record[0..0x44]`), allocate the
/// driver and request blocks from `heap` (returning 7 when either allocation fails), fill the
/// driver's device mask from the device-list entries (0..7 set the device bit, 9 sets all eight,
/// -1 ends the list, another value fails with 9 and over eight entries fails with 12), then copy
/// the 17-word record into the driver block and clear the request's operation/state. Returns 0
/// on success, 1 when already initialized (or one of the blocks is already present), 12 on
/// validation failure, 7 on allocation failure and 9 on a bad device entry.
pub fn slogin_mc_init(c: &mut Cpu, devices: u32, record: u32, heap: u32) -> R<u32> {
    let initialized = call_lanes(c, SLOGIN_MC_IS_INITIALIZED, [0; 4])?;
    if initialized != 0 {
        return Ok(1);
    }
    if devices == 0 {
        return Ok(12);
    }
    if c.lw(devices) == u64::MAX {
        return Ok(12);
    }
    if record == 0 {
        return Ok(12);
    }
    for i in 0..16u32 {
        if c.lw(record.wrapping_add(4 * i)) == 0 {
            return Ok(12);
        }
    }
    if c.lw(record.wrapping_add(0x40)) == 0 {
        return Ok(12);
    }
    let iface = rd32(c, gp(c, MC_REQ_DRIVER_GP));
    if iface != 0 {
        return Ok(1);
    }
    let state = rd32(c, gp(c, MC_REQ_CURRENT_GP));
    if state != 0 {
        return Ok(1);
    }
    let new_iface = (call_lanes(c, TIB_EXT_MEM_ALLOC, [sx(heap), DRV_BYTES, 4, 0])?) as u32;
    wr32(c, gp(c, MC_REQ_DRIVER_GP), new_iface);
    if new_iface == 0 {
        return Ok(7);
    }
    let new_state = (call_lanes(c, TIB_EXT_MEM_ALLOC, [sx(heap), REQ_BYTES, 4, 0])?) as u32;
    wr32(c, gp(c, MC_REQ_CURRENT_GP), new_state);
    if new_state == 0 {
        return Ok(7);
    }

    let iface0 = rd32(c, gp(c, MC_REQ_DRIVER_GP));
    wr32(c, iface0.wrapping_add(DRV_MEMORY), heap);
    c.sh(iface0, 0);
    if c.lw(devices) != u64::MAX {
        let mut ptr = devices;
        let mut count: u32 = 0;
        loop {
            let entry = c.lw(ptr);
            let in_range = entry < 8u64;
            if !in_range && entry != 9 {
                return Ok(9);
            }
            if count == 8 {
                return Ok(12);
            }
            let next;
            if entry == 9 {
                let iface_all = rd32(c, gp(c, MC_REQ_DRIVER_GP));
                for bit in 0..8u32 {
                    let v = (c.lhu(iface_all) as u32) | (1u32.wrapping_shl(bit & 31));
                    c.sh(iface_all, v as u64);
                    if bit < 7 && event_due(c) {
                        deliver_event_here(c, INIT_ALL_DEVICES_HEAD);
                    }
                }
                next = ptr.wrapping_add(4);
            } else {
                let idx = c.lhu(ptr) as u32;
                let bit = 1u32.wrapping_shl(idx & 31);
                let v = (c.lhu(iface0) as u32) | bit;
                c.sh(iface0, v as u64);
                next = ptr.wrapping_add(4);
            }
            count = (count.wrapping_add(1)) & 0xff;
            if c.lw(next) == u64::MAX {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, INIT_DEVICE_HEAD);
            }
            ptr = next;
        }
    }

    let dest = rd32(c, gp(c, MC_REQ_DRIVER_GP));
    for i in 0..17u32 {
        let word = rd32(c, record.wrapping_add(4 * i));
        wr32(c, dest.wrapping_add(4 + 4 * i), word);
    }
    let st = rd32(c, gp(c, MC_REQ_CURRENT_GP));
    wr32(c, dest.wrapping_add(0x4c), DRV_ROOT_B);
    wr32(c, dest.wrapping_add(0x48), DRV_ROOT_A);
    wr32(c, st.wrapping_add(MC_ST), 0);
    wr32(c, st.wrapping_add(MC_OP), 0);
    Ok(0)
}

// --- SLoginMc_Shutdown. ------------------------------------------------------------------------

/// `int SLoginMc_Shutdown(void)` (0x3f9530): when initialized and both blocks exist, clear the
/// driver's operation/phase/error words and the request body (leaving the driver block pointer
/// at `+0x428`), free the request block and then the driver block through `TIB_ExtMemFree`
/// (with the old argument lanes), clear both `gp` pointers and return 0; returns 2 otherwise.
pub fn slogin_mc_shutdown(c: &mut Cpu) -> R<u32> {
    let initialized = call_lanes(c, SLOGIN_MC_IS_INITIALIZED, [0; 4])?;
    if initialized == 0 {
        return Ok(2);
    }
    let iface = c.lw(gp(c, MC_REQ_DRIVER_GP));
    if iface == 0 {
        return Ok(2);
    }
    let state = c.lw(gp(c, MC_REQ_CURRENT_GP));
    if state == 0 {
        return Ok(2);
    }
    let iface_at = iface as u32;
    let state_at = state as u32;
    wr32(c, iface_at.wrapping_add(4), 0);
    wr32(c, iface_at.wrapping_add(8), 0);
    wr32(c, iface_at.wrapping_add(0xc), 0);
    for off in (0x10..=0x44).step_by(4) {
        wr32(c, iface_at.wrapping_add(off), 0);
    }
    wr32(c, state_at, 0);
    wr32(c, state_at.wrapping_add(4), 0);
    let mem = c.lw(iface_at.wrapping_add(DRV_MEMORY));
    let _ = call_lanes(c, TIB_EXT_MEM_FREE, [mem, state, REQ_BYTES, 4])?;
    let iface2 = c.lw(gp(c, MC_REQ_DRIVER_GP));
    wr32(c, gp(c, MC_REQ_CURRENT_GP), 0);
    let mem2 = c.lw((iface2 as u32).wrapping_add(DRV_MEMORY));
    let _ = call_lanes(c, TIB_EXT_MEM_FREE, [mem2, iface2, DRV_BYTES, 4])?;
    wr32(c, gp(c, MC_REQ_DRIVER_GP), 0);
    Ok(0)
}

// --- SLoginMc_GetFileState. --------------------------------------------------------------------

/// `int SLoginMc_GetFileState(void* out)` (0x3f95e8): copy the 0x60-byte request body
/// (`mcReq_current + 0xc`) into `out`, aligned or unaligned; returns 12 for a null output and
/// 0 otherwise.
pub fn slogin_mc_get_file_state(c: &mut Cpu, out: u32) -> u32 {
    let state = c.lw(gp(c, MC_REQ_CURRENT_GP));
    if out == 0 {
        return 12;
    }
    let src = (state as u32).wrapping_add(MC_PORT);
    let _ = copy_60(
        c,
        src,
        out,
        GET_STATE_ALIGNED_HEAD,
        GET_STATE_UNALIGNED_HEAD,
    );
    0
}

// --- SLoginMc_StartCreate / StartDelete / StartOpen. ------------------------------------------

/// The common queue-start section: record error 0, copy the file name to `mcReq_current+0x54`,
/// store the scan direction at `+0x6c`, mark the request busy and start the driver operation
/// through the `+0x10` callback with the selected device word from `+0x10`; then set the
/// operation word at `+4` to 1.
fn start_op(c: &mut Cpu, name: u32, index: u64) -> R<()> {
    let _ = call_lanes(c, SLOGIN_MC_SET_ERROR, [0; 4])?;
    let st = rd32(c, gp(c, MC_REQ_CURRENT_GP));
    let _ = call_lanes(
        c,
        STRCPY,
        [sx(st.wrapping_add(MC_DIR_NAME)), sx(name), 0, 0],
    )?;
    let st2 = rd32(c, gp(c, MC_REQ_CURRENT_GP));
    wr32(c, st2.wrapping_add(MC_SCAN_DIR), index as u32);
    let _ = call_lanes(c, SLOGIN_MC_SET_BUSY, [1, 0, 0, 0])?;
    let iface = rd32(c, gp(c, MC_REQ_DRIVER_GP));
    let st3 = rd32(c, gp(c, MC_REQ_CURRENT_GP));
    let target_full = c.lw(iface.wrapping_add(DRV_START_OP));
    let target = target_full as u32;
    let arg0 = c.lw(st3.wrapping_add(MC_DEVICE));
    let _ = call_lanes(c, target, [arg0, target_full, 0, 0])?;
    let st4 = rd32(c, gp(c, MC_REQ_CURRENT_GP));
    wr32(c, st4.wrapping_add(MC_ST), 1);
    Ok(())
}

/// `int SLoginMc_StartCreate(const char* name, int device, int index)` (0x3f9818): validate the
/// driver, name (non-null and shorter than 0x18 bytes through `strlen`), device index (`-1` for
/// auto or 0..7) and selected-card bit; when idle clear the request body, pick the explicit or
/// automatic device (single/first/last from the driver mask, writing the phase 4 for an
/// explicit/single device or 1 for the multi-device search, and returning 12 when an automatic
/// multi-device start has an index other than 0/1), then run the common start section. Returns 2
/// when not initialized, 12 for a null/too-long name or bad multi index, 9 for a bad device
/// index, 11 for a device not in the mask, 13 when busy, and 0 on success.
pub fn slogin_mc_start_create(c: &mut Cpu, name: u32, device: u64, index: u64) -> R<u32> {
    let initialized = call_lanes(c, SLOGIN_MC_IS_INITIALIZED, [0; 4])?;
    if initialized == 0 {
        return Ok(2);
    }
    if name == 0 {
        return Ok(12);
    }
    let len = call_lanes(c, STRLEN, [sx(name), 0, 0, 0])?;
    if !(len < NAME_LIMIT) {
        return Ok(12);
    }
    if !(sx((device as u32).wrapping_add(1)) < 9) {
        return Ok(9);
    }
    let auto_device = device == u64::MAX;
    if !auto_device {
        let iface = rd32(c, gp(c, MC_REQ_DRIVER_GP));
        let bit = sx(1u32.wrapping_shl((device as u32) & 31));
        if (c.lhu(iface) & bit) == 0 {
            return Ok(11);
        }
    }
    let state = rd32(c, gp(c, MC_REQ_CURRENT_GP));
    if c.lw(state) != 0 {
        return Ok(13);
    }
    let _ = call_lanes(
        c,
        MEMSET,
        [sx(state.wrapping_add(MC_PORT)), 0, REQUEST_BODY_BYTES, 0],
    )?;
    let state_v = rd32(c, gp(c, MC_REQ_CURRENT_GP));
    if !auto_device {
        wr32(c, state_v, 4);
        wr32(c, state_v.wrapping_add(MC_DEVICE), device as u32);
    } else {
        let iface0 = rd32(c, gp(c, MC_REQ_DRIVER_GP));
        let mask0 = c.lhu(iface0);
        let count = call_lanes(c, SLOGIN_MC_COUNT_DEVICES, [mask0, 0, 0, 0])?;
        let iface1 = rd32(c, gp(c, MC_REQ_DRIVER_GP));
        let mask1 = c.lhu(iface1);
        if count != 1 {
            if index == 0 {
                let first = call_lanes(c, SLOGIN_MC_FIRST_DEVICE, [mask1, 0, 0, 0])?;
                let st = rd32(c, gp(c, MC_REQ_CURRENT_GP));
                wr32(c, st, 1);
                wr32(c, st.wrapping_add(MC_DEVICE), first as u32);
            } else if index == 1 {
                let iface2 = rd32(c, gp(c, MC_REQ_DRIVER_GP));
                let mask2 = c.lhu(iface2);
                let last = call_lanes(c, SLOGIN_MC_LAST_DEVICE, [mask2, 0, 0, 0])?;
                let st = rd32(c, gp(c, MC_REQ_CURRENT_GP));
                wr32(c, st.wrapping_add(MC_DEVICE), last as u32);
                wr32(c, st, 1);
            } else {
                return Ok(12);
            }
        } else {
            let first = call_lanes(c, SLOGIN_MC_FIRST_DEVICE, [mask1, 0, 0, 0])?;
            let st = rd32(c, gp(c, MC_REQ_CURRENT_GP));
            wr32(c, st, 4);
            wr32(c, st.wrapping_add(MC_DEVICE), first as u32);
        }
    }
    start_op(c, name, index)?;
    Ok(0)
}

/// The shared body of `SLoginMc_StartDelete` and `SLoginMc_StartOpen`: validate the driver,
/// name (non-null), device index (`-1` for auto or 0..7) and selected-card bit, then when idle
/// clear the request body, choose the explicit device (phase 5 for delete / 6 for open) or the
/// automatic device (mask count 1: first bit, phase 5/6; index 0: first bit, phase 2/3; index 1:
/// last bit, phase 2/3; another index returns 12) and run the common start section.
fn start_named(c: &mut Cpu, name: u32, device: u64, index: u64, open: bool) -> R<u32> {
    let initialized = call_lanes(c, SLOGIN_MC_IS_INITIALIZED, [0; 4])?;
    if initialized == 0 {
        return Ok(2);
    }
    if name == 0 {
        return Ok(12);
    }
    if !(sx((device as u32).wrapping_add(1)) < 9) {
        return Ok(9);
    }
    let auto_device = device == u64::MAX;
    if !auto_device {
        let iface = rd32(c, gp(c, MC_REQ_DRIVER_GP));
        let bit = sx(1u32.wrapping_shl((device as u32) & 31));
        if (c.lhu(iface) & bit) == 0 {
            return Ok(11);
        }
    }
    let state = rd32(c, gp(c, MC_REQ_CURRENT_GP));
    if c.lw(state) != 0 {
        return Ok(13);
    }
    let _ = call_lanes(
        c,
        MEMSET,
        [sx(state.wrapping_add(MC_PORT)), 0, REQUEST_BODY_BYTES, 0],
    )?;
    let phase_single = if open { 6 } else { 5 };
    let phase_search = if open { 3 } else { 2 };
    let state_v = rd32(c, gp(c, MC_REQ_CURRENT_GP));
    if !auto_device {
        wr32(c, state_v, phase_single);
        wr32(c, state_v.wrapping_add(MC_DEVICE), device as u32);
    } else {
        let iface0 = rd32(c, gp(c, MC_REQ_DRIVER_GP));
        let mask0 = c.lhu(iface0);
        let count = call_lanes(c, SLOGIN_MC_COUNT_DEVICES, [mask0, 0, 0, 0])?;
        let iface1 = rd32(c, gp(c, MC_REQ_DRIVER_GP));
        let mask1 = c.lhu(iface1);
        if count != 1 {
            if index == 0 {
                let first = call_lanes(c, SLOGIN_MC_FIRST_DEVICE, [mask1, 0, 0, 0])?;
                let st = rd32(c, gp(c, MC_REQ_CURRENT_GP));
                wr32(c, st, phase_search);
                wr32(c, st.wrapping_add(MC_DEVICE), first as u32);
            } else if index == 1 {
                let iface2 = rd32(c, gp(c, MC_REQ_DRIVER_GP));
                let mask2 = c.lhu(iface2);
                let last = call_lanes(c, SLOGIN_MC_LAST_DEVICE, [mask2, 0, 0, 0])?;
                let st = rd32(c, gp(c, MC_REQ_CURRENT_GP));
                wr32(c, st, phase_search);
                wr32(c, st.wrapping_add(MC_DEVICE), last as u32);
            } else {
                return Ok(12);
            }
        } else {
            let first = call_lanes(c, SLOGIN_MC_FIRST_DEVICE, [mask1, 0, 0, 0])?;
            let st = rd32(c, gp(c, MC_REQ_CURRENT_GP));
            wr32(c, st, phase_single);
            wr32(c, st.wrapping_add(MC_DEVICE), first as u32);
        }
    }
    start_op(c, name, index)?;
    Ok(0)
}

/// `int SLoginMc_StartDelete(const char* name, int device, int index)` (0x3f9698): queue
/// deletion of a named card file (see [`start_named`]).
pub fn slogin_mc_start_delete(c: &mut Cpu, name: u32, device: u64, index: u64) -> R<u32> {
    start_named(c, name, device, index, false)
}

/// `int SLoginMc_StartOpen(const char* name, int device, int index)` (0x3f99b8): queue opening
/// a named card file (see [`start_named`]).
pub fn slogin_mc_start_open(c: &mut Cpu, name: u32, device: u64, index: u64) -> R<u32> {
    start_named(c, name, device, index, true)
}

// --- SLoginMc_StartClose. ----------------------------------------------------------------------

/// `int SLoginMc_StartClose(void* file)` (0x3f9b38): when initialized and idle, copy the
/// 0x60-byte open file record into `mcReq_current+0xc`, set operation 7 and state 0x18 and call
/// the driver's close callback (`sMcDrv+0x38`) with the file handle; returns 0 (2 when not
/// initialized or no state block exists, 12 for a null file, 13 when busy).
pub fn slogin_mc_start_close(c: &mut Cpu, file: u32) -> R<u32> {
    let initialized = call_lanes(c, SLOGIN_MC_IS_INITIALIZED, [0; 4])?;
    if initialized == 0 {
        return Ok(2);
    }
    let state = c.lw(gp(c, MC_REQ_CURRENT_GP));
    if file == 0 {
        return Ok(12);
    }
    if c.lw(state as u32) != 0 {
        return Ok(13);
    }
    let tail = copy_60(
        c,
        file,
        (state as u32).wrapping_add(MC_PORT),
        START_CLOSE_ALIGNED_HEAD,
        START_CLOSE_UNALIGNED_HEAD,
    );
    let st = rd32(c, gp(c, MC_REQ_CURRENT_GP));
    let iface = rd32(c, gp(c, MC_REQ_DRIVER_GP));
    wr32(c, st.wrapping_add(MC_ST), 0x18);
    wr32(c, st.wrapping_add(MC_OP), 7);
    let target = rd32(c, iface.wrapping_add(DRV_CLOSE));
    let handle = c.lw(file);
    let _ = call_lanes(c, target, [handle, 7, tail[1], tail[2]])?;
    Ok(0)
}

// --- SLoginMc_StartSeek. -----------------------------------------------------------------------

/// `int SLoginMc_StartSeek(void* file, int offset, int mode)` (0x3f9c48): when initialized and
/// idle, copy the open file record into `mcReq_current+0xc`, set operation 8 and state 0x1b,
/// record error 0, then call the driver's seek callback (`sMcDrv+0x34`): for mode 0 ("from data
/// start") the data offset from `SLoginMc_GetDataOffset` is added to the offset, the request's
/// expected offset (`+0x70`) is updated and the callback gets the sum with mode 0; otherwise the
/// expected offset is the raw offset and the callback gets the whole offset/mode lanes. Returns
/// 0 (2 when not initialized, 12 for a null file, 13 when busy).
pub fn slogin_mc_start_seek(c: &mut Cpu, file: u32, offset: u64, mode: u64) -> R<u32> {
    let initialized = call_lanes(c, SLOGIN_MC_IS_INITIALIZED, [0; 4])?;
    if initialized == 0 {
        return Ok(2);
    }
    let state = c.lw(gp(c, MC_REQ_CURRENT_GP));
    if file == 0 {
        return Ok(12);
    }
    if c.lw(state as u32) != 0 {
        return Ok(13);
    }
    wr32(c, (state as u32).wrapping_add(MC_ST), 0x1b);
    wr32(c, (state as u32).wrapping_add(MC_OP), 8);
    let _ = call_lanes(c, SLOGIN_MC_SET_ERROR, [0, state, mode, 0])?;
    let state_copy = c.lw(gp(c, MC_REQ_CURRENT_GP));
    let tail = copy_60(
        c,
        file,
        (state_copy as u32).wrapping_add(MC_PORT),
        START_SEEK_ALIGNED_HEAD,
        START_SEEK_UNALIGNED_HEAD,
    );
    let state_before = c.lw(gp(c, MC_REQ_CURRENT_GP));
    let seek_args = [
        sx(file.wrapping_add(REQUEST_BODY_BYTES as u32)),
        tail[0],
        tail[1],
        tail[2],
    ];
    if mode == 0 {
        let off1 = call_lanes(c, SLOGIN_MC_GET_DATA_OFFSET, seek_args)?;
        let state_a = c.lw(gp(c, MC_REQ_CURRENT_GP));
        let sum1 = sx((offset as u32).wrapping_add(off1 as u32));
        let iface_a = c.lw(gp(c, MC_REQ_DRIVER_GP));
        wr32(c, (state_a as u32).wrapping_add(MC_EXPECTED), sum1 as u32);
        let off2 = call_lanes(c, SLOGIN_MC_GET_DATA_OFFSET, seek_args)?;
        let sum2 = sx((offset as u32).wrapping_add(off2 as u32));
        let target = rd32(c, (iface_a as u32).wrapping_add(DRV_SEEK));
        let handle = c.lw((state_a as u32).wrapping_add(MC_PORT));
        let _ = call_lanes(c, target, [handle, sum2, 0, tail[2]])?;
    } else {
        let iface = c.lw(gp(c, MC_REQ_DRIVER_GP));
        wr32(
            c,
            (state_before as u32).wrapping_add(MC_EXPECTED),
            offset as u32,
        );
        let target = rd32(c, (iface as u32).wrapping_add(DRV_SEEK));
        let handle = c.lw((state_before as u32).wrapping_add(MC_PORT));
        let _ = call_lanes(c, target, [handle, offset, mode, iface])?;
    }
    Ok(0)
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u32(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_slogin_mc_init(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = slogin_mc_init(c, arg(c, 0), arg(c, 1), arg(c, 2));
    done_u32(c, ra, r);
}

fn a_slogin_mc_shutdown(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = slogin_mc_shutdown(c);
    done_u32(c, ra, r);
}

fn a_slogin_mc_get_file_state(c: &mut Cpu) {
    let v = slogin_mc_get_file_state(c, arg(c, 0));
    set_ret(c, v);
    c.pc = c.g[RA][0] as u32;
}

fn a_slogin_mc_start_create(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = slogin_mc_start_create(c, arg(c, 0), arg64(c, 1), arg64(c, 2));
    done_u32(c, ra, r);
}

fn a_slogin_mc_start_delete(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = slogin_mc_start_delete(c, arg(c, 0), arg64(c, 1), arg64(c, 2));
    done_u32(c, ra, r);
}

fn a_slogin_mc_start_open(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = slogin_mc_start_open(c, arg(c, 0), arg64(c, 1), arg64(c, 2));
    done_u32(c, ra, r);
}

fn a_slogin_mc_start_close(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = slogin_mc_start_close(c, arg(c, 0));
    done_u32(c, ra, r);
}

fn a_slogin_mc_start_seek(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = slogin_mc_start_seek(c, arg(c, 0), arg64(c, 1), arg64(c, 2));
    done_u32(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x003f_9218, a_slogin_mc_init, "SLoginMc_Init"),
    (0x003f_9530, a_slogin_mc_shutdown, "SLoginMc_Shutdown"),
    (
        0x003f_95e8,
        a_slogin_mc_get_file_state,
        "SLoginMc_GetFileState",
    ),
    (
        0x003f_9698,
        a_slogin_mc_start_delete,
        "SLoginMc_StartDelete",
    ),
    (
        0x003f_9818,
        a_slogin_mc_start_create,
        "SLoginMc_StartCreate",
    ),
    (0x003f_99b8, a_slogin_mc_start_open, "SLoginMc_StartOpen"),
    (0x003f_9b38, a_slogin_mc_start_close, "SLoginMc_StartClose"),
    (0x003f_9c48, a_slogin_mc_start_seek, "SLoginMc_StartSeek"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell, FAKE};
    use crate::difftest::{fill, Rng, DATA, GAME_GP};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, GP, RA, V0};
    use ssx3_ee_rt::cpu::sx;
    use std::sync::Once;

    /// This module's gate word and magic (`target/gate/native/n21/gates.tsv` row `slogin_4`).
    const GATE: u32 = DATA + 0x28c0;
    const MAGIC: u32 = 0x5e21_001d;

    const RESULT: u32 = DATA + 0x10400;
    const CFG: u32 = DATA + 0x10000;
    const CFG_INIT: u32 = 0x00;
    const CFG_ALLOC_N: u32 = 0x04;
    const CFG_ALLOC_SCRIPT: u32 = 0x10;
    const CFG_GETOFF: u32 = 0x24;

    const RECORD: u32 = DATA + 0x20000;
    const DESC: u32 = DATA + 0x21000;
    const IFACE: u32 = DATA + 0x22000;
    const STATE_REGION: u32 = DATA + 0x23000;
    const STATE_ALIGNED: u32 = DATA + 0x23004;
    const STATE_UNALIGNED: u32 = DATA + 0x23000;
    const FILE_REGION: u32 = DATA + 0x24000;
    const FILE_ALIGNED: u32 = DATA + 0x24000;
    const FILE_UNALIGNED: u32 = DATA + 0x24004;
    const NAME: u32 = DATA + 0x25000;
    const OUT: u32 = DATA + 0x26000;
    const OUT_UNALIGNED: u32 = DATA + 0x26004;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn gp_word(c: &mut Cpu, off: u32, v: u32) {
        c.bus.write32(GAME_GP.wrapping_add(off), v);
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    macro_rules! gated {
        ($name:ident, $module:ident, $gen:ident |$c:ident| $body:block) => {
            fn $name($c: &mut Cpu) {
                if $c.bus.read32(GATE) != MAGIC {
                    return fall_back($c, prev_cell($name), ssx3_ee::$module::$gen);
                }
                $body
            }
        };
    }

    gated!(
        fake_is_initialized,
        s14,
        f_003f9208__generated | c | {
            let v = c.bus.read32(CFG + CFG_INIT);
            c.g[V0][0] = sx(v);
            c.pc = c.g[RA][0] as u32;
        }
    );

    gated!(
        fake_alloc,
        s07,
        f_00266728__generated | c | {
            let n = c.bus.read32(CFG + CFG_ALLOC_N);
            c.bus.write32(CFG + CFG_ALLOC_N, n.wrapping_add(1));
            let v = c.bus.read32(CFG + CFG_ALLOC_SCRIPT + 4 * (n & 3));
            c.g[V0][0] = sx(v);
            c.pc = c.g[RA][0] as u32;
        }
    );

    gated!(
        fake_free,
        s07,
        f_00266760__generated | c | {
            c.g[V0][0] = 0;
            c.pc = c.g[RA][0] as u32;
        }
    );

    gated!(
        fake_memset,
        s15,
        f_00416210__generated | c | {
            let dst = c.g[A0][0] as u32;
            let byte = c.g[A1][0] as u8;
            let n = c.g[A2][0] as u32;
            for i in 0..n.min(0x1000) {
                c.bus.write8(dst.wrapping_add(i), byte);
            }
            c.g[V0][0] = 0;
            c.pc = c.g[RA][0] as u32;
        }
    );

    gated!(
        fake_strcpy,
        s15,
        f_004166f4__generated | c | {
            let dst = c.g[A0][0] as u32;
            let src = c.g[A1][0] as u32;
            let mut i: u32 = 0;
            while i < 0x80 {
                let b = c.bus.read8(src.wrapping_add(i));
                c.bus.write8(dst.wrapping_add(i), b);
                if b == 0 {
                    break;
                }
                i += 1;
            }
            c.g[V0][0] = sx(dst);
            c.pc = c.g[RA][0] as u32;
        }
    );

    gated!(
        fake_strlen,
        s15,
        f_00416810__generated | c | {
            let src = c.g[A0][0] as u32;
            let mut n: u32 = 0;
            while n < 0x100 && c.bus.read8(src.wrapping_add(n)) != 0 {
                n += 1;
            }
            c.g[V0][0] = n as u64;
            c.pc = c.g[RA][0] as u32;
        }
    );

    gated!(
        fake_set_error,
        s14,
        f_003f86f0__generated | c | {
            let gp = c.g[GP][0] as u32;
            let state = c.bus.read32(gp.wrapping_add(MC_REQ_CURRENT_GP));
            let op = c.bus.read32(state) as u32;
            let suppressed = sx(op.wrapping_sub(0xb)) < 3u64;
            if !suppressed {
                let err = c.g[A0][0] as u32;
                c.bus.write32(state.wrapping_add(MC_ERROR), err);
            }
            c.g[V0][0] = suppressed as u64;
            c.pc = c.g[RA][0] as u32;
        }
    );

    gated!(
        fake_count_devices,
        s14,
        f_003f86b8__generated | c | {
            let mask = c.g[A0][0] as u32 & 0xffff;
            let mut count: u32 = 0;
            for i in 0..8u32 {
                if (mask & (1u32 << i)) != 0 {
                    count += 1;
                }
            }
            c.g[V0][0] = count as u64;
            c.pc = c.g[RA][0] as u32;
        }
    );

    gated!(
        fake_first_device,
        s14,
        f_003f8550__generated | c | {
            let mask = c.g[A0][0] as u32 & 0xffff;
            let mut v: u32 = 8;
            for i in 0..8u32 {
                if (mask & (1u32 << i)) != 0 {
                    v = i;
                    break;
                }
            }
            c.g[V0][0] = sx(v);
            c.pc = c.g[RA][0] as u32;
        }
    );

    gated!(
        fake_last_device,
        s14,
        f_003f8588__generated | c | {
            let mask = c.g[A0][0] as u32 & 0xffff;
            let mut v: i32 = -1;
            for i in (0..8u32).rev() {
                if (mask & (1u32 << i)) != 0 {
                    v = i as i32;
                    break;
                }
            }
            c.g[V0][0] = sx(v as u32);
            c.pc = c.g[RA][0] as u32;
        }
    );

    gated!(
        fake_set_busy,
        s15,
        f_003fb2f8__generated | c | {
            c.pc = c.g[RA][0] as u32;
        }
    );

    gated!(
        fake_get_data_offset,
        s14,
        f_003fa6e8__generated | c | {
            let v = c.bus.read32(CFG + CFG_GETOFF);
            c.g[V0][0] = sx(v);
            c.pc = c.g[RA][0] as u32;
        }
    );

    fn arm(c: &mut Cpu) {
        static ONCE: Once = Once::new();
        ONCE.call_once(|| {
            use std::ptr::addr_of_mut;
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003F9208),
                fake_is_initialized,
                prev_cell(fake_is_initialized),
            );
            hook(
                addr_of_mut!(ssx3_ee::s07::OVERRIDE_00266728),
                fake_alloc,
                prev_cell(fake_alloc),
            );
            hook(
                addr_of_mut!(ssx3_ee::s07::OVERRIDE_00266760),
                fake_free,
                prev_cell(fake_free),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_00416210),
                fake_memset,
                prev_cell(fake_memset),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_004166F4),
                fake_strcpy,
                prev_cell(fake_strcpy),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_00416810),
                fake_strlen,
                prev_cell(fake_strlen),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003F86F0),
                fake_set_error,
                prev_cell(fake_set_error),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003F86B8),
                fake_count_devices,
                prev_cell(fake_count_devices),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003F8550),
                fake_first_device,
                prev_cell(fake_first_device),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003F8588),
                fake_last_device,
                prev_cell(fake_last_device),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_003FB2F8),
                fake_set_busy,
                prev_cell(fake_set_busy),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003FA6E8),
                fake_get_data_offset,
                prev_cell(fake_get_data_offset),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    // --- Fixtures. -----------------------------------------------------------------------------

    fn base(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
        c.bus.write64(RESULT, 0);
        for i in 0..16u32 {
            c.bus.write32(CFG + 4 * i, 0);
        }
        arm(c);
        r
    }

    fn write_cstr(c: &mut Cpu, base: u32, len: u32) {
        for i in 0..len {
            let b = b'a' + (i % 26) as u8;
            c.bus.write8(base.wrapping_add(i), b);
        }
        c.bus.write8(base.wrapping_add(len), 0);
    }

    fn setup_init(c: &mut Cpu, seed: u32) {
        let mut r = base(c, seed, 0x003f_9218);
        fill(c, &mut r, RECORD, 0x80 / 4);
        fill(c, &mut r, DESC, 0x80 / 4);
        fill(c, &mut r, IFACE, 0x440 / 4);
        fill(c, &mut r, STATE_REGION, 0x100 / 4);
        for i in 0..17u32 {
            if c.bus.read32(DESC + 4 * i) == 0 {
                put32(c, DESC + 4 * i, 0x11 * (i + 1));
            }
            if c.bus.read32(RECORD + 4 * i) == 0 {
                put32(c, RECORD + 4 * i, 1 + (i % 7));
            }
        }
        if c.bus.read32(RECORD) == 0xffff_ffff {
            put32(c, RECORD, 1);
        }
        if c.bus.read32(DESC) == 0xffff_ffff {
            put32(c, DESC, 0x101);
        }
        let case = seed % 24;
        let mut devices = RECORD;
        let mut record_ptr = DESC;
        let heap = r.next_u32();
        let mut iface = 0u32;
        let mut state = 0u32;
        let mut script = [IFACE, STATE_ALIGNED, 0u32, 0u32];
        put32(c, CFG + CFG_INIT, 0);
        put32(c, CFG + CFG_ALLOC_N, 0);
        match case {
            0 => {
                let v = if (seed / 24) % 2 == 0 { 0x8000_0000 } else { 1 };
                put32(c, CFG + CFG_INIT, v);
            }
            1 => devices = 0,
            2 => put32(c, RECORD, 0xffff_ffff),
            3 => record_ptr = 0,
            4 => {
                let w = (seed / 24) % 16;
                put32(c, DESC + 4 * w, 0);
            }
            5 => put32(c, DESC + 0x40, 0),
            6 => iface = IFACE,
            7 => state = STATE_ALIGNED,
            8 => script = [0, STATE_ALIGNED, 0, 0],
            9 => script = [IFACE, 0, 0, 0],
            10 => {
                put32(c, RECORD, 9);
                put32(c, RECORD + 4, 0xffff_ffff);
            }
            11 => {
                put32(c, RECORD, 1);
                put32(c, RECORD + 4, 2);
                put32(c, RECORD + 8, 0xffff_ffff);
            }
            12 => {
                // Nine valid entries: count reaches 8 and the next valid entry returns 12.
                for i in 0..9u32 {
                    put32(c, RECORD + 4 * i, 1);
                }
            }
            13 => put32(c, RECORD, 10),
            14 => {
                put32(c, RECORD, 1);
                put32(c, RECORD + 4, 10);
            }
            15 => {
                let k = 1 + ((seed / 24) % 7) as u32;
                put32(c, RECORD, k);
                put32(c, RECORD + 4, 0xffff_ffff);
            }
            16 => {
                // Eight entries followed by the terminator: success with a full count.
                for i in 0..8u32 {
                    put32(c, RECORD + 4 * i, 1 + (i % 7));
                }
                put32(c, RECORD + 8 * 4, 0xffff_ffff);
            }
            17 => {
                put32(c, RECORD, 1);
                put32(c, RECORD + 4, 9);
                put32(c, RECORD + 8, 7);
                put32(c, RECORD + 0xc, 0xffff_ffff);
            }
            18 => {
                put32(c, RECORD, 0);
                put32(c, RECORD + 4, 0xffff_ffff);
            }
            19 => {
                put32(c, RECORD, 9);
                put32(c, RECORD + 4, 0xffff_ffff);
            }
            _ => {
                // Valid auto list, both allocations succeed.
                put32(c, RECORD, 1 + ((seed / 24) % 7) as u32);
                put32(c, RECORD + 4, 0xffff_ffff);
            }
        }
        gp_word(c, MC_REQ_DRIVER_GP, iface);
        gp_word(c, MC_REQ_CURRENT_GP, state);
        put32(c, CFG + CFG_ALLOC_SCRIPT, script[0]);
        put32(c, CFG + CFG_ALLOC_SCRIPT + 4, script[1]);
        c.g[A0][0] = sx(devices);
        c.g[A1][0] = sx(record_ptr);
        c.g[A2][0] = sx(heap);
    }

    fn setup_shutdown(c: &mut Cpu, seed: u32) {
        let mut r = base(c, seed, 0x003f_9530);
        fill(c, &mut r, IFACE, 0x440 / 4);
        fill(c, &mut r, STATE_REGION, 0x100 / 4);
        put32(
            c,
            CFG + CFG_INIT,
            if (seed % 8) == 0 { 0x8000_0000 } else { 1 },
        );
        let case = seed % 4;
        if case == 0 {
            put32(c, CFG + CFG_INIT, 0);
            gp_word(c, MC_REQ_DRIVER_GP, IFACE);
            gp_word(c, MC_REQ_CURRENT_GP, STATE_ALIGNED);
        } else if case == 1 {
            gp_word(c, MC_REQ_DRIVER_GP, 0);
            gp_word(c, MC_REQ_CURRENT_GP, STATE_ALIGNED);
        } else if case == 2 {
            gp_word(c, MC_REQ_DRIVER_GP, IFACE);
            gp_word(c, MC_REQ_CURRENT_GP, 0);
        } else {
            gp_word(c, MC_REQ_DRIVER_GP, IFACE);
            gp_word(c, MC_REQ_CURRENT_GP, STATE_ALIGNED);
        }
    }

    fn setup_get_file_state(c: &mut Cpu, seed: u32) {
        let mut r = base(c, seed, 0x003f_95e8);
        fill(c, &mut r, STATE_REGION, 0x100 / 4);
        fill(c, &mut r, OUT, 0x80 / 4);
        let state = if seed & 1 == 0 {
            STATE_ALIGNED
        } else {
            STATE_UNALIGNED
        };
        let out = if seed % 13 == 0 {
            0
        } else {
            match (seed / 2) % 3 {
                0 => OUT,
                1 => OUT_UNALIGNED,
                _ => OUT,
            }
        };
        gp_word(c, MC_REQ_CURRENT_GP, state);
        c.g[A0][0] = sx(out);
    }

    fn setup_named(c: &mut Cpu, seed: u32, entry: u32) {
        let mut r = base(c, seed, entry);
        fill(c, &mut r, IFACE, 0x440 / 4);
        fill(c, &mut r, STATE_REGION, 0x100 / 4);
        fill(c, &mut r, NAME, 0x40 / 4);
        let mask: u32 = match seed % 8 {
            0 => 0,
            1 => 1,
            2 => 0x80,
            3 => 1 << (1 + ((seed / 8) % 6)),
            4 => 0x0f,
            5 => 0xff,
            6 => 0x100,
            _ => r.next_u32() & 0xffff,
        };
        let mask_word = (c.bus.read32(IFACE) & 0xffff_0000) | (mask & 0xffff);
        put32(c, IFACE, mask_word);
        put32(c, IFACE + DRV_START_OP, FAKE);
        let state = if seed & 1 == 0 {
            STATE_ALIGNED
        } else {
            STATE_UNALIGNED
        };
        gp_word(c, MC_REQ_DRIVER_GP, IFACE);
        gp_word(c, MC_REQ_CURRENT_GP, state);
        put32(c, CFG + CFG_INIT, if seed % 8 == 0 { 0 } else { 1 });
        let name_ptr = if seed % 11 == 0 { 0 } else { NAME };
        write_cstr(c, NAME, (seed % 12) as u32);
        let occupied = (seed / 6) % 5;
        let allowed_slot = {
            let mut v = 0u32;
            for i in 0..8u32 {
                if (mask & (1u32 << i)) != 0 {
                    v = i;
                    break;
                }
            }
            v
        };
        let denied_slot = {
            let mut v = 3u32;
            for i in 0..8u32 {
                if (mask & (1u32 << i)) == 0 {
                    v = i;
                    break;
                }
            }
            v
        };
        let device: u64 = match occupied {
            0 => u64::MAX,
            1 => 0x0000_0001_ffff_ffff,
            2 => 8,
            3 => 0xffff_ffff_ffff_fffe,
            _ => match (seed / 30) % 8 {
                0 => 0,
                1 => allowed_slot as u64,
                2 => 7,
                3 => denied_slot as u64,
                4 => 0x0000_0002_0000_0001,
                5 => (r.next_u32() & 7) as u64,
                6 => 0x0000_0000_ffff_ffff,
                _ => (r.next_u32() & 7) as u64,
            },
        };
        let index: u64 = match seed % 7 {
            0 => 0,
            1 => 1,
            2 => 2,
            3 => 0x0000_0001_0000_0000,
            4 => 1,
            5 => 0,
            _ => (r.next_u32() & 3) as u64,
        };
        let busy = if seed % 6 == 0 { 1 } else { 0 };
        put32(c, state, busy);
        c.g[A0][0] = sx(name_ptr);
        c.g[A1][0] = device;
        c.g[A2][0] = index;
    }

    fn setup_start_create(c: &mut Cpu, seed: u32) {
        let mut r = base(c, seed, 0x003f_9818);
        fill(c, &mut r, IFACE, 0x440 / 4);
        fill(c, &mut r, STATE_REGION, 0x100 / 4);
        fill(c, &mut r, NAME, 0x40 / 4);
        let mask: u32 = match seed % 8 {
            0 => 0,
            1 => 1,
            2 => 0x80,
            3 => 1 << (1 + ((seed / 8) % 6)),
            4 => 0x0f,
            5 => 0xff,
            6 => 0x100,
            _ => r.next_u32() & 0xffff,
        };
        let mask_word = (c.bus.read32(IFACE) & 0xffff_0000) | (mask & 0xffff);
        put32(c, IFACE, mask_word);
        put32(c, IFACE + DRV_START_OP, FAKE);
        let state = if seed & 1 == 0 {
            STATE_ALIGNED
        } else {
            STATE_UNALIGNED
        };
        gp_word(c, MC_REQ_DRIVER_GP, IFACE);
        gp_word(c, MC_REQ_CURRENT_GP, state);
        put32(
            c,
            CFG + CFG_INIT,
            match seed % 8 {
                0 => 0,
                1 => 0x8000_0000,
                _ => 1,
            },
        );
        let name_ptr = if seed % 13 == 5 { 0 } else { NAME };
        let name_len = match seed % 12 {
            0 => 0,
            1 => 23,
            2 => 24,
            3 => 31,
            4 => 40,
            _ => 1 + ((seed / 12) % 22) as u32,
        };
        write_cstr(c, NAME, name_len);
        let occupied = (seed / 12) % 5;
        let allowed_slot = {
            let mut v = 0u32;
            for i in 0..8u32 {
                if (mask & (1u32 << i)) != 0 {
                    v = i;
                    break;
                }
            }
            v
        };
        let denied_slot = {
            let mut v = 3u32;
            for i in 0..8u32 {
                if (mask & (1u32 << i)) == 0 {
                    v = i;
                    break;
                }
            }
            v
        };
        let device: u64 = match occupied {
            0 => u64::MAX,
            1 => 0x0000_0001_ffff_ffff,
            2 => 8,
            3 => 0xffff_ffff_ffff_fffe,
            _ => match (seed / 60) % 8 {
                0 => 0,
                1 => allowed_slot as u64,
                2 => 7,
                3 => denied_slot as u64,
                4 => 0x0000_0002_0000_0001,
                5 => (r.next_u32() & 7) as u64,
                6 => 0x0000_0000_ffff_ffff,
                _ => (r.next_u32() & 7) as u64,
            },
        };
        let index: u64 = match seed % 7 {
            0 => 0,
            1 => 1,
            2 => 2,
            3 => 0x0000_0001_0000_0000,
            4 => 1,
            5 => 0,
            _ => (r.next_u32() & 3) as u64,
        };
        let busy = if seed % 6 == 0 { 1 } else { 0 };
        put32(c, state, busy);
        c.g[A0][0] = sx(name_ptr);
        c.g[A1][0] = device;
        c.g[A2][0] = index;
    }

    fn setup_start_close(c: &mut Cpu, seed: u32) {
        let mut r = base(c, seed, 0x003f_9b38);
        fill(c, &mut r, IFACE, 0x440 / 4);
        fill(c, &mut r, STATE_REGION, 0x100 / 4);
        fill(c, &mut r, FILE_REGION, 0x100 / 4);
        put32(c, IFACE + DRV_CLOSE, FAKE);
        let state = match (seed / 2) % 2 {
            0 => STATE_ALIGNED,
            _ => STATE_UNALIGNED,
        };
        let file = match seed % 2 {
            0 => FILE_ALIGNED,
            _ => FILE_UNALIGNED,
        };
        gp_word(c, MC_REQ_DRIVER_GP, IFACE);
        gp_word(c, MC_REQ_CURRENT_GP, state);
        put32(
            c,
            CFG + CFG_INIT,
            match seed % 10 {
                0 => 0,
                1 => 0x8000_0000,
                _ => 1,
            },
        );
        let handle = if seed % 7 == 0 { 0 } else { r.next_u32() };
        put32(c, file, handle);
        let busy = if seed % 6 == 0 { 1 } else { 0 };
        put32(c, state, busy);
        let file_arg = if seed % 11 == 0 { 0 } else { file };
        c.g[A0][0] = sx(file_arg);
    }

    fn setup_start_seek(c: &mut Cpu, seed: u32) {
        let mut r = base(c, seed, 0x003f_9c48);
        fill(c, &mut r, IFACE, 0x440 / 4);
        fill(c, &mut r, STATE_REGION, 0x100 / 4);
        fill(c, &mut r, FILE_REGION, 0x100 / 4);
        put32(c, IFACE + DRV_SEEK, FAKE);
        let state = match (seed / 2) % 2 {
            0 => STATE_ALIGNED,
            _ => STATE_UNALIGNED,
        };
        let file = match seed % 2 {
            0 => FILE_ALIGNED,
            _ => FILE_UNALIGNED,
        };
        gp_word(c, MC_REQ_DRIVER_GP, IFACE);
        gp_word(c, MC_REQ_CURRENT_GP, state);
        put32(
            c,
            CFG + CFG_INIT,
            match seed % 10 {
                0 => 0,
                1 => 0x8000_0000,
                _ => 1,
            },
        );
        put32(
            c,
            CFG + CFG_GETOFF,
            match (seed / 10) % 4 {
                0 => 0,
                1 => 0x1234,
                2 => 0xffff_ffff,
                _ => r.next_u32(),
            },
        );
        let handle = if seed % 7 == 0 { 0 } else { r.next_u32() };
        put32(c, file, handle);
        let busy = if seed % 6 == 0 { 1 } else { 0 };
        put32(c, state, busy);
        let offset: u64 = match seed % 6 {
            0 => 0,
            1 => 0x1234,
            2 => 0xffff_ffff_ffff_ffff,
            3 => 0x0000_0001_0000_0002,
            4 => r.next_u32() as u64,
            _ => (r.next_u32() as u64) | (1u64 << 40),
        };
        let mode: u64 = match (seed / 6) % 4 {
            0 => 0,
            1 => 1,
            2 => 0x0000_0001_0000_0000,
            _ => r.next_u32() as u64,
        };
        let file_arg = if seed % 11 == 0 { 0 } else { file };
        c.g[A0][0] = sx(file_arg);
        c.g[A1][0] = offset;
        c.g[A2][0] = mode;
    }

    // --- Boundary tests. -----------------------------------------------------------------------

    macro_rules! result_pair {
        ($old:ident, $new:ident, $oldf:path, $newf:path $(,)?) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
            fn $new(c: &mut Cpu) {
                ($newf)(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
        };
    }

    fn run(old: fn(&mut Cpu), typed: fn(&mut Cpu), seeds: u32, fix: &dyn Fn(&mut Cpu, u32)) {
        fakes::boundary(old, typed, seeds, &|c, seed| fix(c, seed));
    }

    // --- SLoginMc_Init. ------------------------------------------------------------------------
    // Branches: already initialized (0/1 and high-word nonzero); null device list / list[0] == -1 /
    // null 17-word record / each record word zero / record[0x40] zero (12); pre-existing driver or
    // request block (1); first or second allocation failure (7); copy path with list terminator
    // immediately, single/multiple device bits, all-devices entry 9, a full eight-entry list, a
    // bad entry (>7, !=9) in first or later position and a ninth valid entry (9/12); successful
    // copy and request clear (0).

    result_pair!(
        old_init,
        new_init,
        ssx3_ee::s14::f_003f9218__generated,
        a_slogin_mc_init,
    );

    #[test]
    fn slogin_mc_init_boundary() {
        run(old_init, new_init, 240, &setup_init);
    }

    // --- SLoginMc_Shutdown. --------------------------------------------------------------------
    // Branches: not initialized (2); initialized with null driver or null request (2); cleanup
    // (driver+request cleared, both TIB_ExtMemFree calls with the old argument lanes, both gp
    // words cleared, 0).

    result_pair!(
        old_shutdown,
        new_shutdown,
        ssx3_ee::s14::f_003f9530__generated,
        a_slogin_mc_shutdown,
    );

    #[test]
    fn slogin_mc_shutdown_boundary() {
        run(old_shutdown, new_shutdown, 160, &setup_shutdown);
    }

    // --- SLoginMc_GetFileState. ----------------------------------------------------------------
    // Leaf: null output (12); aligned and unaligned copies from both aligned and unaligned
    // request bodies, returning 0.

    result_pair!(
        old_get_file_state,
        new_get_file_state,
        ssx3_ee::s14::f_003f95e8__generated,
        a_slogin_mc_get_file_state,
    );

    #[test]
    fn slogin_mc_get_file_state_boundary() {
        fakes::boundary_mapped(
            old_get_file_state,
            new_get_file_state,
            120,
            &|c, seed| setup_get_file_state(c, seed),
            fakes::kernel_map,
            &[],
        );
    }

    // --- SLoginMc_StartDelete / StartCreate / StartOpen. --------------------------------------
    // Branches: not initialized (2); null name (12); null/too-long name for create via strlen
    // (12); bad device index 8/-2 (9); auto device whole -1 vs noncanonical low -1; explicit
    // device allowed/denied in the mask (11); busy request (13); memset; automatic single-card
    // start, multi-card first (index 0), last (index 1) and bad index with high word (12);
    // explicit-device phase 5/6/4; automatic phases; the common start section (SetError, StrCpy,
    // direction word, SetBusy, driver start callback with the device word, operation 1) and
    // return 0.

    result_pair!(
        old_start_delete,
        new_start_delete,
        ssx3_ee::s14::f_003f9698__generated,
        a_slogin_mc_start_delete,
    );

    result_pair!(
        old_start_create,
        new_start_create,
        ssx3_ee::s14::f_003f9818__generated,
        a_slogin_mc_start_create,
    );

    result_pair!(
        old_start_open,
        new_start_open,
        ssx3_ee::s14::f_003f99b8__generated,
        a_slogin_mc_start_open,
    );

    #[test]
    fn slogin_mc_start_delete_boundary() {
        run(old_start_delete, new_start_delete, 240, &|c, seed| {
            setup_named(c, seed, 0x003f_9698)
        });
    }

    #[test]
    fn slogin_mc_start_create_boundary() {
        run(old_start_create, new_start_create, 240, &setup_start_create);
    }

    #[test]
    fn slogin_mc_start_open_boundary() {
        run(old_start_open, new_start_open, 240, &|c, seed| {
            setup_named(c, seed, 0x003f_99b8)
        });
    }

    // --- SLoginMc_StartClose. ------------------------------------------------------------------
    // Branches: not initialized (2); null file (12); busy request (13); aligned and unaligned
    // file copy; operation 7/state 0x18 writes; driver close callback with the file handle and
    // its old argument lanes; return 0.

    result_pair!(
        old_start_close,
        new_start_close,
        ssx3_ee::s14::f_003f9b38__generated,
        a_slogin_mc_start_close,
    );

    #[test]
    fn slogin_mc_start_close_boundary() {
        run(old_start_close, new_start_close, 200, &setup_start_close);
    }

    // --- SLoginMc_StartSeek. -------------------------------------------------------------------
    // Branches: not initialized (2); null file (12); busy request (13); aligned and unaligned
    // file copy; operation 8/state 0x1b and SetError; mode 0 (two GetDataOffset calls, expected
    // offset sum, seek callback with offset sum/mode 0) and non-zero mode including a high-word
    // only lane (expected offset raw offset, seek callback with the whole offset/mode lanes);
    // return 0.

    result_pair!(
        old_start_seek,
        new_start_seek,
        ssx3_ee::s14::f_003f9c48__generated,
        a_slogin_mc_start_seek,
    );

    #[test]
    fn slogin_mc_start_seek_boundary() {
        run(old_start_seek, new_start_seek, 240, &setup_start_seek);
    }
}
