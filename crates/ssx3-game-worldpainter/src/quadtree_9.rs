//! `quadtree_9` (world painter), native (`docs/plans/single-loop.md`, cluster n26, list
//! `list-n26-worldpainter-quadtree-9`): the `cPS2MemCard` newest-save scan, the remaining
//! memory-card virtual thunks and request wrappers, the base destructor, the locale string-table
//! loader/forwarder, `UStr_ToAscii`, the quadtree node allocator/insert/count helpers and the
//! remaining leaf accessors.
//!
//! The `cPS2MemCard` object keeps its guest layout (`+4` state, `+0xc` port, `+0x10` port2,
//! `+0x1c` save slot, `+0x20`/`+0x24` payload words, `+0x2c` buffer, `+0x44`/`+0x48` deferred
//! flags, `+0x1a4` save entries stride `0x78`, `+0x14e4`/`+0x14e8` seek offset/origin, vtable at
//! `+0`), the locale table fields (`+0` lang, `+4` file, `+8` count, `+0xc` header, `+0x10`
//! elements) and the quadtree node layout (`+0xc` used count, `+0x10` capacity, `+0x14` root
//! child index, `+0x20` node base, `+0x24` free head) in guest RAM at their real addresses,
//! reached through the named offsets below. Calls into code that is still register-level stay
//! `call_full` calls by address with whole 64-bit argument lanes, so the call logs match the
//! generated bodies' (same-unit calls included). `QuadTree_CountNodes` walks the tree with an
//! explicit post-order cursor (no host-stack recursion), preserving the per-child base-pointer
//! reload and the sibling event check at `0x002c_21b0`; it makes no self guest calls, so its
//! boundary test drops the generated body's recursive entries. `QuadTree_Insert` keeps its
//! `FpuF32` arithmetic in the old FPU order and publishes the old `f12`/`f13`/`f14` values at
//! the `QuadTree_InsertRecursive` call.
//!
//! `QuadTree_Compact` is native: its node count is a Rust value (the owned-count form of
//! `QuadTree_FlattenNode`, `quadtree::quad_tree_flatten_node_value`), no guest word is lent.
//! `ustr_to_ascii_bytes` is the owned form of `UStr_ToAscii` for typed callers that lend the text.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, stale
//! argument registers for callees that ignore them, `mult`/`div` LO/HI leftovers (except where a
//! call log compares an argument), `UStr_ToAscii`'s intermediate pointer register leftovers, and
//! event back-edge delivery timing (native code charges no cycles, so the 60 Hz boundary fixtures
//! never make an event due). Kernel services: none.

use crate::abi::{arg, arg64, div, farg, set_ret};
use crate::call::{call_ptr, Unwound, JOB_RA};
use crate::events::{deliver_event_here, event_due};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const SET_STATE: u32 = 0x002c_48c0;
const GET_PORT_CHANGED_FLAG: u32 = 0x002c_53c8;
const GET_FREE_SPACE_STRING: u32 = 0x002c_53e0;
const GET_PORT_ERROR: u32 = 0x002c_51d0;
const LOC_STRING_TABLE_RESOLVE: u32 = 0x002c_6dc0;
const LOC_STRING_TABLE_GET_PTR: u32 = 0x003d_bb68;
const FILE_LOAD: u32 = 0x003e_18c8;
const FILE_GET_INFO: u32 = 0x003d_b9d8;
const MEMCMP: u32 = 0x0041_6b18;
const MEM_ALLOC_317E30: u32 = 0x0031_7e30;
const MEM_CPY_41605C: u32 = 0x0041_605c;
const MEM_FREE_317E98: u32 = 0x0031_7e98;
const QUAD_TREE_INSERT_RECURSIVE: u32 = 0x002c_1a00;
const BUILTIN_DELETE_317E50: u32 = 0x0031_7e50;

// --- Guest data and offsets. -------------------------------------------------------------------

/// `cPS2MemCard` fields.
const MCU_PORT: u32 = 0x0c;
const MCU_PORT2: u32 = 0x10;
const MCU_EXPECT: u32 = 0x24;
const MCU_BUFFER: u32 = 0x2c;
const MCU_REQ_1E: u32 = 0x44;
const MCU_REQ_18: u32 = 0x48;
const MCU_ENTRIES: u32 = 0x1a4;
const MCU_ENTRY_SIZE: u32 = 0x78;
const MCU_ENTRY_USED: u32 = 0x00;
const MCU_ENTRY_INVALID: u32 = 0x04;
const MCU_ENTRY_NO_SPACE: u32 = 0x08;
const MCU_ENTRY_SEC: u32 = 0x6f;
const MCU_ENTRY_MIN: u32 = 0x70;
const MCU_ENTRY_HOUR: u32 = 0x71;
const MCU_ENTRY_DAY: u32 = 0x72;
const MCU_ENTRY_MONTH: u32 = 0x73;
const MCU_ENTRY_YEAR: u32 = 0x74;
const MCU_CHECK: u32 = 0x490;
const MCU_SEEK_OFFSET: u32 = 0x14e4;
const MCU_SEEK_ORIGIN: u32 = 0x14e8;

/// `cPS2MemCard` vtable slots.
const MCU_VT_CALC_SAVE_SIZE_KB: u32 = 0xb0;
const MCU_VT_IS_PORT_NOT_PS2_CARD: u32 = 0x180;
const MCU_VT_V50: u32 = 0x190;
const MCU_VT_V52: u32 = 0x1a0;
const MCU_VT_V55: u32 = 0x1b8;
const MCU_VT_IS_PORT_FORMATTED: u32 = 0x1c0;
const MCU_VT_V61: u32 = 0x1e8;
const MCU_VT_HAS_SLOT_NAME: u32 = 0x218;
const MCU_VT_GET_SLOT_NAME: u32 = 0x230;

/// Memory-card states written by the request wrappers.
const MC_STATE_GET_INFO_NOW: u64 = 0x03;
const MC_STATE_SEEK: u64 = 0x41;
const MC_STATE_READ: u64 = 0x43;
const MC_STATE_WRITE: u64 = 0x45;
const MC_STATE_FLUSH: u64 = 0x47;
const MC_STATE_CLOSE: u64 = 0x49;

/// The memory-card base vtable installed by the base destructor.
const MEM_CARD_BASE_VTABLE: u32 = 0x0048_71e8;

/// The locale header magic string ("LOCS" at `D_004A3978`).
const LOC_MAGIC_PTR: u32 = 0x004a_3978;

/// `QuadTree_AllocNode` growth loop back-edge head.
const QT_ALLOC_GROW_HEAD: u32 = 0x002c_1850;
/// `QuadTree_CountNodes` sibling loop back-edge head.
const QT_COUNT_CHILDREN_HEAD: u32 = 0x002c_21b0;
/// `cPS2MemCard_v17` scan loop back-edge head.
const NEWEST_SAVE_HEAD: u32 = 0x002c_6568;
/// `LocStringTable_Load` resolve loop back-edge head.
const LOC_LOAD_LOOP_HEAD: u32 = 0x002c_6f28;
/// `UStr_ToAscii` loop back-edge head.
const USTR_TO_ASCII_HEAD: u32 = 0x002c_2590;
/// `QuadTree_AllocNode` allocation tag (`D_00485F98`).
const QT_ALLOC_TAG: u32 = 0x0048_5f98;

/// `QuadTree` layout (`cQuadTree`).
const QT_USED_COUNT: u32 = 0x0c;
const QT_CAPACITY: u32 = 0x10;
const QT_ROOT_CHILD: u32 = 0x14;
const QT_BASE: u32 = 0x20;
const QT_FREE_HEAD: u32 = 0x24;

// --- Helpers. ----------------------------------------------------------------------------------

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

/// Call virtual slot `slot` of `this` with `a1` (and `a0 = sx(this + delta)`), returning the
/// callee's whole `v0`.
fn mem_card_slot_vcall(c: &mut Cpu, this: u32, slot: u32, a1_full: u64) -> R<u64> {
    let vt = c.lw(this) as u32;
    let delta = c.lh(vt.wrapping_add(slot)) as u32;
    let func = c.lw(vt.wrapping_add(slot.wrapping_add(4))) as u32;
    let a0 = sx(this.wrapping_add(delta));
    call_full(c, func, [a0, a1_full, 0, 0, 0, 0, 0, 0])
}

/// A current-port thunk (`v49`/`v51`/`v53`/`v55`/`v62` and `v23`): reads the vtable, the field
/// word passed in `a1` (`field`), the signed slot delta and the method, and calls the method with
/// `a0 = sx(this + delta)`. Returns the method's whole `v0`.
fn mem_card_field_vthunk(c: &mut Cpu, this: u32, slot: u32, field: u32) -> R<u64> {
    let vt = c.lw(this) as u32;
    let a1 = c.lw(this.wrapping_add(field));
    let delta = c.lh(vt.wrapping_add(slot)) as u32;
    let func = c.lw(vt.wrapping_add(slot.wrapping_add(4))) as u32;
    let a0 = sx(this.wrapping_add(delta));
    call_full(c, func, [a0, a1, 0, 0, 0, 0, 0, 0])
}

fn mem_card_request_store(
    c: &mut Cpu,
    this: u32,
    fields: &[(u32, u32)],
    state: u64,
    this_full: u64,
) -> R<()> {
    for &(off, value) in fields {
        wr32(c, this.wrapping_add(off), value);
    }
    call_full(c, SET_STATE, [this_full, state, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

// --- cPS2MemCard_v17 (0x2c64f8). ---------------------------------------------------------------

/// `int cPS2MemCard_v17(cPS2MemCard* self)` (0x2c64f8): the save slot with the latest timestamp
/// among slots whose used/invalid/no-space words are clear and whose name query is true, or -1
/// when the current port's card is not formatted (slot `v55`). Compares year, month, day, then
/// `hour * 3600 + min * 60 + best.sec` (both sides add the best slot's seconds), keeping the
/// current best on equal times.
pub fn c_ps2_mem_card_v17(c: &mut Cpu, this: u32) -> R<i64> {
    let formatted = mem_card_slot_vcall(c, this, MCU_VT_V55, 0)?;
    if formatted == 0 {
        return Ok(-1);
    }
    let mut best: i64 = -1;
    let mut slot: u32 = 0;
    while (slot as i64) < 6 {
        let entry = this
            .wrapping_add(MCU_ENTRIES)
            .wrapping_add(slot.wrapping_mul(MCU_ENTRY_SIZE));
        if rd32(c, entry.wrapping_add(MCU_ENTRY_USED)) == 0
            && rd32(c, entry.wrapping_add(MCU_ENTRY_INVALID)) == 0
        {
            let named = mem_card_slot_vcall(c, this, MCU_VT_HAS_SLOT_NAME, sx(slot))?;
            if named != 0 && rd32(c, entry.wrapping_add(MCU_ENTRY_NO_SPACE)) == 0 {
                if best == -1 {
                    best = slot as i64;
                } else {
                    let best_off = (best as u32).wrapping_mul(MCU_ENTRY_SIZE);
                    let best_entry = this.wrapping_add(best_off).wrapping_add(MCU_ENTRIES);
                    let cand_time = (c.lbu(entry.wrapping_add(MCU_ENTRY_HOUR)) as u32)
                        .wrapping_mul(3600)
                        .wrapping_add(
                            (c.lbu(entry.wrapping_add(MCU_ENTRY_MIN)) as u32).wrapping_mul(60),
                        )
                        .wrapping_add(c.lbu(best_entry.wrapping_add(MCU_ENTRY_SEC)) as u32);
                    let best_time = (c.lbu(best_entry.wrapping_add(MCU_ENTRY_HOUR)) as u32)
                        .wrapping_mul(3600)
                        .wrapping_add(
                            (c.lbu(best_entry.wrapping_add(MCU_ENTRY_MIN)) as u32).wrapping_mul(60),
                        )
                        .wrapping_add(c.lbu(best_entry.wrapping_add(MCU_ENTRY_SEC)) as u32);
                    let cand_year = c.lhu(entry.wrapping_add(MCU_ENTRY_YEAR));
                    let best_year = c.lhu(best_entry.wrapping_add(MCU_ENTRY_YEAR));
                    let cand_month = c.lbu(entry.wrapping_add(MCU_ENTRY_MONTH)) as u32;
                    let best_month = c.lbu(best_entry.wrapping_add(MCU_ENTRY_MONTH)) as u32;
                    let cand_day = c.lbu(entry.wrapping_add(MCU_ENTRY_DAY)) as u32;
                    let best_day = c.lbu(best_entry.wrapping_add(MCU_ENTRY_DAY)) as u32;
                    let cand_time = cand_time as u64;
                    let best_time = best_time as u64;
                    let cand_better = if best_year < cand_year {
                        true
                    } else if cand_year < best_year {
                        false
                    } else if best_month < cand_month {
                        true
                    } else if cand_month < best_month {
                        false
                    } else if best_day < cand_day {
                        true
                    } else if cand_day < best_day {
                        false
                    } else {
                        best_time < cand_time
                    };
                    if cand_better {
                        best = slot as i64;
                    }
                }
            }
        }
        slot = slot.wrapping_add(1);
        if (slot as i64) < 6 {
            if event_due(c) {
                deliver_event_here(c, NEWEST_SAVE_HEAD);
            }
        }
    }
    Ok(best)
}

// --- cPS2MemCard_v62 (0x2c6718). ---------------------------------------------------------------

/// `int cPS2MemCard::v62()` (0x2c6718): current port's `v61(port)` (virtual slot `0x1e8`).
pub fn c_ps2_mem_card_v62(c: &mut Cpu, this: u32) -> R<u64> {
    mem_card_field_vthunk(c, this, MCU_VT_V61, MCU_PORT)
}

// --- cPS2MemCard_v23 (0x2c6778). ---------------------------------------------------------------

/// `int cPS2MemCard::v23()` (0x2c6778): `CalcSaveSizeKB(this->expect)` (virtual slot `0xb0`,
/// `a1` = word at `+0x24`).
pub fn c_ps2_mem_card_v23(c: &mut Cpu, this: u32) -> R<u64> {
    mem_card_field_vthunk(c, this, MCU_VT_CALC_SAVE_SIZE_KB, MCU_EXPECT)
}

// --- cPS2MemCard_v51 (0x2c67b0). ---------------------------------------------------------------

/// `int cPS2MemCard::v51()` (0x2c67b0): current port's `v50(port)` (virtual slot `0x190`).
pub fn c_ps2_mem_card_v51(c: &mut Cpu, this: u32) -> R<u64> {
    mem_card_field_vthunk(c, this, MCU_VT_V50, MCU_PORT)
}

// --- cPS2MemCard_RequestGetInfoNow (0x2c67e8). -------------------------------------------------

/// `void* cPS2MemCard_RequestGetInfoNow(cPS2MemCard* this, int port)` (0x2c67e8): store `port` at
/// `+0x10` then `+0xc` and request state 3 (`SetState` with the whole incoming `this` lane).
pub fn c_ps2_mem_card_request_get_info_now(c: &mut Cpu, this_full: u64, port_full: u64) -> R<()> {
    let this = this_full as u32;
    let port = port_full as u32;
    mem_card_request_store(
        c,
        this,
        &[(MCU_PORT2, port), (MCU_PORT, port)],
        MC_STATE_GET_INFO_NOW,
        this_full,
    )
}

// --- cPS2MemCard_RequestClose (0x2c6a08). ------------------------------------------------------

/// `void cPS2MemCard_RequestClose(cPS2MemCard* this)` (0x2c6a08): request state `0x49`
/// (`SetState` with the whole incoming `this` lane).
pub fn c_ps2_mem_card_request_close(c: &mut Cpu, this_full: u64) -> R<()> {
    mem_card_request_store(c, this_full as u32, &[], MC_STATE_CLOSE, this_full)
}

// --- cPS2MemCard_RequestSeek (0x2c6a60). -------------------------------------------------------

/// `void* cPS2MemCard_RequestSeek(cPS2MemCard* this, int offset, int origin)` (0x2c6a60): store
/// the offset at `+0x14e4`, the origin at `+0x14e8`, request state `0x41`.
pub fn c_ps2_mem_card_request_seek(
    c: &mut Cpu,
    this_full: u64,
    offset_full: u64,
    origin_full: u64,
) -> R<()> {
    mem_card_request_store(
        c,
        this_full as u32,
        &[
            (MCU_SEEK_OFFSET, offset_full as u32),
            (MCU_SEEK_ORIGIN, origin_full as u32),
        ],
        MC_STATE_SEEK,
        this_full,
    )
}

// --- cPS2MemCard_RequestFlush (0x2c6ae0). ------------------------------------------------------

/// `void cPS2MemCard_RequestFlush(cPS2MemCard* this)` (0x2c6ae0): request state `0x47`.
pub fn c_ps2_mem_card_request_flush(c: &mut Cpu, this_full: u64) -> R<()> {
    mem_card_request_store(c, this_full as u32, &[], MC_STATE_FLUSH, this_full)
}

// --- cPS2MemCard_RequestRead (0x2c6b50). -------------------------------------------------------

/// `void* cPS2MemCard_RequestRead(cPS2MemCard* this, void* buffer, int size)` (0x2c6b50): store
/// `buffer` at `+0x2c`, `size` at `+0x24`, request state `0x43`.
pub fn c_ps2_mem_card_request_read(
    c: &mut Cpu,
    this_full: u64,
    buffer_full: u64,
    size_full: u64,
) -> R<()> {
    mem_card_request_store(
        c,
        this_full as u32,
        &[
            (MCU_BUFFER, buffer_full as u32),
            (MCU_EXPECT, size_full as u32),
        ],
        MC_STATE_READ,
        this_full,
    )
}

// --- cPS2MemCard_RequestWrite (0x2c6bd0). ------------------------------------------------------

/// `void* cPS2MemCard_RequestWrite(cPS2MemCard* this, void* buffer, int size)` (0x2c6bd0): store
/// `buffer` at `+0x2c`, `size` at `+0x24`, request state `0x45`.
pub fn c_ps2_mem_card_request_write(
    c: &mut Cpu,
    this_full: u64,
    buffer_full: u64,
    size_full: u64,
) -> R<()> {
    mem_card_request_store(
        c,
        this_full as u32,
        &[
            (MCU_BUFFER, buffer_full as u32),
            (MCU_EXPECT, size_full as u32),
        ],
        MC_STATE_WRITE,
        this_full,
    )
}

// --- cPS2MemCard_BaseDtor (0x2d3788). ----------------------------------------------------------

/// `void cPS2MemCard_BaseDtor(cPS2MemCard* this, int flags)` (0x2d3788): install the base vtable
/// at `this+0`; when the low bit of the whole `flags` lane is set call `operator delete` with the
/// whole incoming `this` lane and `a1 = flags & 1`.
pub fn c_ps2_mem_card_base_dtor(c: &mut Cpu, this_full: u64, flags_full: u64) -> R<()> {
    wr32(c, this_full as u32, MEM_CARD_BASE_VTABLE);
    let flags = flags_full & 1;
    if flags != 0 {
        call_full(
            c,
            BUILTIN_DELETE_317E50,
            [this_full, flags, 0, 0, 0, 0, 0, 0],
        )?;
    }
    Ok(())
}

// --- cPS2MemCard_v49 (0x2d37e0). ---------------------------------------------------------------

/// `bool cPS2MemCard::v49()` (0x2d37e0): current port's `IsPortNotPS2Card(port)` (slot `0x180`).
pub fn c_ps2_mem_card_v49(c: &mut Cpu, this: u32) -> R<u64> {
    mem_card_field_vthunk(c, this, MCU_VT_IS_PORT_NOT_PS2_CARD, MCU_PORT)
}

// --- cPS2MemCard_v53 (0x2d3810). ---------------------------------------------------------------

/// `bool cPS2MemCard::v53()` (0x2d3810): current port's `v52(port)` (slot `0x1a0`).
pub fn c_ps2_mem_card_v53(c: &mut Cpu, this: u32) -> R<u64> {
    mem_card_field_vthunk(c, this, MCU_VT_V52, MCU_PORT)
}

// --- cPS2MemCard_v54 (0x2d3840). ---------------------------------------------------------------

/// `bool cPS2MemCard::v54(cPS2MemCard* self, int port)` (0x2d3840): whether the card in `port`
/// is usable: not a non-PS2 card (`slot 0x180`), `v50` false (`0x190`), formatted (`0x1c0`), and
/// `v52` (`0x1a0`) greater than zero in the whole 64-bit comparison. Each call receives the whole
/// incoming `port` lane in `a1`.
pub fn c_ps2_mem_card_v54(c: &mut Cpu, this: u32, port_full: u64) -> R<u32> {
    if mem_card_slot_vcall(c, this, MCU_VT_IS_PORT_NOT_PS2_CARD, port_full)? != 0 {
        return Ok(0);
    }
    if mem_card_slot_vcall(c, this, MCU_VT_V50, port_full)? != 0 {
        return Ok(0);
    }
    if mem_card_slot_vcall(c, this, MCU_VT_IS_PORT_FORMATTED, port_full)? == 0 {
        return Ok(0);
    }
    let v = mem_card_slot_vcall(c, this, MCU_VT_V52, port_full)?;
    Ok((0u64 < v) as u32)
}

// --- cPS2MemCard_v55 (0x2d38f0). ---------------------------------------------------------------

/// `bool cPS2MemCard::v55()` (0x2d38f0): current port's `IsPortFormatted(port)` (slot `0x1c0`).
pub fn c_ps2_mem_card_v55(c: &mut Cpu, this: u32) -> R<u64> {
    mem_card_field_vthunk(c, this, MCU_VT_IS_PORT_FORMATTED, MCU_PORT)
}

// --- cPS2MemCard_v63 (0x2d3930). ---------------------------------------------------------------

/// `bool cPS2MemCard::v63()` (0x2d3930): current port changed flag
/// (`GetPortChangedFlag(this, this->port)`); `this` and the port lane are forwarded whole.
pub fn c_ps2_mem_card_v63(c: &mut Cpu, this_full: u64) -> R<u64> {
    let port = c.lw((this_full as u32).wrapping_add(MCU_PORT));
    call_full(
        c,
        GET_PORT_CHANGED_FLAG,
        [this_full, port, 0, 0, 0, 0, 0, 0],
    )
}

// --- cPS2MemCard_v64 (0x2d3950). ---------------------------------------------------------------

/// `void cPS2MemCard::v64(wchar_t* dst)` (0x2d3950): write the current port's free-space label
/// (`GetFreeSpaceString(this, this->port, dst)`), forwarding the whole incoming `dst` lane in `a2`.
pub fn c_ps2_mem_card_v64(c: &mut Cpu, this_full: u64, dst_full: u64) -> R<()> {
    let port = c.lw((this_full as u32).wrapping_add(MCU_PORT));
    call_full(
        c,
        GET_FREE_SPACE_STRING,
        [this_full, port, dst_full, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

// --- cPS2MemCard_v71 (0x2d3980). ---------------------------------------------------------------

/// `void cPS2MemCard::v71(a1, a2, a3)` (0x2d3980): forward to `GetSlotName(this, a1, a2, a3)`
/// (slot `0x230`) with every lane unchanged.
pub fn c_ps2_mem_card_v71(
    c: &mut Cpu,
    this: u32,
    a1_full: u64,
    a2_full: u64,
    a3_full: u64,
) -> R<u64> {
    let vt = c.lw(this) as u32;
    let delta = c.lh(vt.wrapping_add(MCU_VT_GET_SLOT_NAME)) as u32;
    let func = c.lw(vt.wrapping_add(MCU_VT_GET_SLOT_NAME + 4)) as u32;
    let a0 = sx(this.wrapping_add(delta));
    call_full(c, func, [a0, a1_full, a2_full, a3_full, 0, 0, 0, 0])
}

// --- cPS2MemCard_GetCurrentPortError (0x2d39b8). -----------------------------------------------

/// `int cPS2MemCard::GetCurrentPortError()` (0x2d39b8): `GetPortError(this, this->port)` with
/// the whole incoming `this` lane and the port lane.
pub fn c_ps2_mem_card_get_current_port_error(c: &mut Cpu, this_full: u64) -> R<u64> {
    let port = c.lw((this_full as u32).wrapping_add(MCU_PORT));
    call_full(c, GET_PORT_ERROR, [this_full, port, 0, 0, 0, 0, 0, 0])
}

// --- LocStringTable_ResolveString (0x2c6dc0). --------------------------------------------------

/// `void* LocStringTable_ResolveString(LocStringTable* t, ...)` (0x2c6dc0): forwarder to
/// `LocStringTable_GetStringPtr(t->table, a1, a2, a3)` (0x3dbb68) with `a0 = lw(t+4)` and the
/// incoming `a1`..`a3` lanes unchanged; returns the callee's whole `v0`.
pub fn loc_string_table_resolve_string(
    c: &mut Cpu,
    this: u32,
    a1_full: u64,
    a2_full: u64,
    a3_full: u64,
) -> R<u64> {
    let table = c.lw(this.wrapping_add(4));
    call_full(
        c,
        LOC_STRING_TABLE_GET_PTR,
        [table, a1_full, a2_full, a3_full, 0, 0, 0, 0],
    )
}

// --- UStr_ToAscii (0x2c2580). ------------------------------------------------------------------

/// `char* UStr_ToAscii(char* dst, const u16* src)` (0x2c2580): narrow a zero-terminated UTF-16
/// string to bytes (the low byte of each unit), advance until a zero unit, store the terminator
/// and return the whole incoming `dst` lane. Leaf: no calls.
pub fn ustr_to_ascii(c: &mut Cpu, dst_full: u64, src_full: u64) -> u64 {
    let mut dst = dst_full as u32;
    let mut src = src_full as u32;
    if c.lhu(src) != 0 {
        loop {
            let b = c.lbu(src);
            src = sx(src.wrapping_add(2)) as u32;
            c.sb(dst, b);
            let more = c.lhu(src) != 0;
            dst = sx(dst.wrapping_add(1)) as u32;
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, USTR_TO_ASCII_HEAD);
            }
        }
    }
    c.sb(dst, 0);
    dst_full
}

/// The text `UStr_ToAscii` writes for the zero-terminated UTF-16 string at `src`, as an owned
/// value (the low byte of each unit, without the terminator and without a destination buffer).
pub fn ustr_to_ascii_bytes(c: &mut Cpu, src_full: u64) -> Vec<u8> {
    let mut src = src_full as u32;
    let mut text = Vec::new();
    while c.lhu(src) != 0 {
        text.push(c.lbu(src) as u8);
        src = src.wrapping_add(2);
    }
    text
}

// --- LocStringTable_Load (0x2c6e98). -----------------------------------------------------------

/// `void LocStringTable_Load(LocStringTable* t, const char* name, signed char lang)`
/// (0x2c6e98): store `lang` at `+0`, load the file (`EAFile_LoadFileEx` 0x3e18c8) into `+4`,
/// ask its string count (`LocStringTable_GetInfo` 0x3db9d8 with index 2) into `+8`, compute the
/// header at `file + lw(file+4)` into `+0xc`, compare its first four bytes with the magic at
/// `0x004a3978` (`memcmp` 0x416b18); on mismatch clear `+0xc` and return, else compute the
/// table at `header + lw(header+4)` into `+0x10` and resolve every 8-byte entry's id (`+4`)
/// in place through `LocStringTable_ResolveString` (0x2c6dc0).
pub fn loc_string_table_load(c: &mut Cpu, this_full: u64, name_full: u64, lang_full: u64) -> R<()> {
    let this = this_full as u32;
    c.sb(this, lang_full);
    let file = call_full(c, FILE_LOAD, [name_full, 0, 0, 0, 0, 0, 0, 0])?;
    wr32(c, this.wrapping_add(4), file as u32);
    let count = call_full(c, FILE_GET_INFO, [file, 2, 0, 0, 0, 0, 0, 0])?;
    wr32(c, this.wrapping_add(8), count as u32);

    let file_lane = c.lw(this.wrapping_add(4));
    let file_off = c.lw((file_lane as u32).wrapping_add(4));
    let header = sx((file_lane as u32).wrapping_add(file_off as u32));
    wr32(c, this.wrapping_add(0x0c), header as u32);
    let cmp = call_full(c, MEMCMP, [header, sx(LOC_MAGIC_PTR), 4, 0, 0, 0, 0, 0])?;
    if cmp != 0 {
        wr32(c, this.wrapping_add(0x0c), 0);
        return Ok(());
    }

    let header_lane = c.lw(this.wrapping_add(0x0c));
    let header_off = c.lw((header_lane as u32).wrapping_add(4));
    let elems = sx((header_lane as u32).wrapping_add(header_off as u32));
    wr32(c, this.wrapping_add(0x10), elems as u32);

    let count_lane = c.lw(this.wrapping_add(8));
    if count_lane != 0 {
        let mut s2: u32 = 0;
        let mut elems_lane = c.lw(this.wrapping_add(0x10));
        loop {
            let s0 = sx(s2.wrapping_shl(3));
            s2 = sx(s2.wrapping_add(1)) as u32;
            let elem = (s0 as u32).wrapping_add(elems_lane as u32);
            let id = c.lw(elem.wrapping_add(4));
            let result = call_full(
                c,
                LOC_STRING_TABLE_RESOLVE,
                [this_full, id, 0, 0, 0, 0, 0, 0],
            )?;
            let base = c.lw(this.wrapping_add(0x10));
            let store_at = (s0 as u32).wrapping_add(base as u32).wrapping_add(4);
            c.sw(store_at, result);
            let count_now = c.lw(this.wrapping_add(8));
            let s2_lane = sx(s2);
            if s2_lane < count_now {
                elems_lane = c.lw(this.wrapping_add(0x10));
                if event_due(c) {
                    deliver_event_here(c, LOC_LOAD_LOOP_HEAD);
                }
                continue;
            }
            break;
        }
    }
    Ok(())
}

// --- QuadTree_AllocNode (0x2c17d0). ------------------------------------------------------------

/// `cQuadTreeNode* QuadTree_AllocNode(QuadTree* tree)` (0x2c17d0): pop the free-list head; when
/// it equals the node base, allocate a new array `((capacity + 0x400) * 8)` (tag `0x00485f98`),
/// copy the old `capacity * 8` bytes, link the `0x400` new slots into the free list (re-reading
/// the tree base), free the old array, publish the new base, then return the allocated node index
/// `((head - base) >> 3) & 0xffff` and advance the free head by the node's link word.
pub fn quad_tree_alloc_node(c: &mut Cpu, tree: u32) -> R<u32> {
    let mut head = c.lw(tree.wrapping_add(QT_FREE_HEAD));
    let base_now = c.lw(tree.wrapping_add(QT_BASE));
    if head == base_now {
        let count = c.lw(tree.wrapping_add(QT_CAPACITY));
        let size = sx((count as u32).wrapping_add(0x400)) as u64;
        let size = sx(size as u32) as u64;
        let size = sx((size as u32).wrapping_shl(3));
        let new_ptr = call_full(
            c,
            MEM_ALLOC_317E30,
            [size, sx(QT_ALLOC_TAG), 0, 0, 0, 0, 0, 0],
        )?;
        let old_base = c.lw(tree.wrapping_add(QT_BASE));
        if old_base != 0 {
            let cap_now = c.lw(tree.wrapping_add(QT_CAPACITY));
            let len = sx((cap_now as u32).wrapping_shl(3));
            call_full(c, MEM_CPY_41605C, [new_ptr, old_base, len, 0, 0, 0, 0, 0])?;
        }
        let mut v1 = c.lw(tree.wrapping_add(QT_CAPACITY));
        let limit = sx((v1 as u32).wrapping_add(0x3ff));
        let grow = (v1 as i64) < (limit as i64);
        if grow {
            let mut a0 = sx((v1 as u32).wrapping_shl(3));
            a0 = sx((a0 as u32).wrapping_add(new_ptr as u32));
            loop {
                let v0 = sx((v1 as u32).wrapping_add(1));
                c.sh(a0 as u32, v0);
                v1 = v0;
                let more = (v1 as i64) < (limit as i64);
                a0 = sx((a0 as u32).wrapping_add(8));
                if more {
                    if event_due(c) {
                        deliver_event_here(c, QT_ALLOC_GROW_HEAD);
                    }
                    continue;
                }
                break;
            }
        }
        let count2 = c.lw(tree.wrapping_add(QT_CAPACITY));
        let old_base2 = c.lw(tree.wrapping_add(QT_BASE));
        let v1_off = sx((count2 as u32).wrapping_shl(3));
        let new_head = sx((new_ptr as u32).wrapping_add(v1_off as u32));
        let new_cap = sx((count2 as u32).wrapping_add(0x400));
        let v1_ptr = sx((v1_off as u32).wrapping_add(new_ptr as u32));
        c.sh((v1_ptr as u32).wrapping_add(0x1ff8), 0);
        wr32(c, tree.wrapping_add(QT_FREE_HEAD), new_head as u32);
        wr32(c, tree.wrapping_add(QT_CAPACITY), new_cap as u32);
        if old_base2 != 0 {
            call_full(c, MEM_FREE_317E98, [old_base2, 0, 0, 0, 0, 0, 0, 0])?;
        }
        wr32(c, tree.wrapping_add(QT_BASE), new_ptr as u32);
        head = c.lw(tree.wrapping_add(QT_FREE_HEAD));
    }
    let base = c.lw(tree.wrapping_add(QT_BASE));
    let link = c.lhu(head as u32);
    let used = c.lw(tree.wrapping_add(QT_USED_COUNT));
    let diff = head.wrapping_sub(base) as u32;
    let shifted = (diff >> 3) as u64;
    let next_head = sx((base as u32).wrapping_add((link as u32).wrapping_shl(3)));
    let used_next = sx((used as u32).wrapping_add(1));
    wr32(c, tree.wrapping_add(QT_USED_COUNT), used_next as u32);
    let index = shifted & 0xffff;
    wr32(c, tree.wrapping_add(QT_FREE_HEAD), next_head as u32);
    Ok(index as u32)
}

// --- QuadTree_Insert (0x2c1950). ---------------------------------------------------------------

/// `void QuadTree_Insert(QuadTree* self, int a1, int a2, float fx, float fz, float fsize)`
/// (0x2c1950): scale the point and size by the node's bound (`self+0`, `+4`, `+8`) with PS2 FPU
/// operations, reject coordinates whose truncated values exceed `0x7fff` (including negatives),
/// compute the split cell `0x8000 / (int)size` and call `QuadTree_InsertRecursive` with the whole
/// incoming `a0`/`a1`/`a2` lanes, the child pointer, the 16-bit cell coordinates and the size,
/// publishing the old `f12`/`f13`/`f14` values at the call.
pub fn quad_tree_insert(
    c: &mut Cpu,
    node_full: u64,
    a1_full: u64,
    a2_full: u64,
    fx: FpuF32,
    fz: FpuF32,
    fsize: FpuF32,
) -> R<()> {
    let node = node_full as u32;
    let f4 = FpuF32(c.bus.read32(node.wrapping_add(4)));
    let f8 = FpuF32(c.bus.read32(node.wrapping_add(8)));
    let scale = FpuF32(c.bus.read32(node));
    let xf = (fx - f4) * scale;
    let zf = (fz - f8) * scale;
    let sf = fsize * scale;
    c.f[12] = xf.0;
    c.f[13] = zf.0;
    c.f[14] = sf.0;
    let x = xf.to_i32();
    let z = zf.to_i32();
    c.f[0] = z as u32;
    if (x as u32) > 0x7fff {
        return Ok(());
    }
    if (z as u32) > 0x7fff {
        return Ok(());
    }
    let denom = sf.to_i32() as u32;
    c.f[0] = denom;
    let (quot, _) = div(c, 0x8000, denom);
    let size = sx(quot);
    let child_index = c.lhu(node.wrapping_add(QT_ROOT_CHILD)) as u32;
    let base = c.lw(node.wrapping_add(QT_BASE)) as u32;
    let child_ptr = sx(base.wrapping_add(child_index.wrapping_shl(3)));
    let a2 = (((x as u32) << 1) & 0xfffe) as u64;
    let a3 = (((z as u32) << 1) & 0xfffe) as u64;
    call_full(
        c,
        QUAD_TREE_INSERT_RECURSIVE,
        [node_full, child_ptr, a2, a3, size, a1_full, a2_full, 0],
    )?;
    Ok(())
}

// --- QuadTree_Compact (0x2c1da8). --------------------------------------------------------------

/// `QuadTree_SetChildren` (`QuadTreeNode_SetChildren`).
const QT_NODE_SET_CHILDREN: u32 = 0x002c_16b8;
/// The allocation tags of the compact map and the compact image (`D_00485FB0`, `D_00485FC8`).
const QT_COMPACT_MAP_TAG: u64 = 0x0048_5fb0;
const QT_COMPACT_IMAGE_TAG: u64 = 0x0048_5fc8;
/// `memset(dst, fill, size)`.
const MEMSET: u32 = 0x0041_6210;
/// Loop back-edge heads of the map fill and the node renumber loop.
const QT_COMPACT_FILL_HEAD: u32 = 0x002c_1e38;
const QT_COMPACT_NODES_HEAD: u32 = 0x002c_1f18;
/// The compact image header: the first `0x28` bytes of the tree, the flat node array behind it.
const QT_COMPACT_HEADER: u32 = 0x28;

/// Copy eight bytes from `src` to `dst` (the old body's unaligned `ldl/ldr`/`sdl/sdr` pairs).
fn copy8(c: &mut Cpu, src: u32, dst: u32) {
    let mut bytes = [0u8; 8];
    for (i, b) in bytes.iter_mut().enumerate() {
        *b = c.lbu(src.wrapping_add(i as u32)) as u8;
    }
    for (i, b) in bytes.iter().enumerate() {
        c.sb(dst.wrapping_add(i as u32), *b as u64);
    }
}

/// `void QuadTree_Compact(QuadTree* self, void** out, int* size, void* ctx, float (*fix_f)(float,
/// void*), int (*fix_w)(int, void*), u16 (*fix_h)(u16, void*))` (0x2c1da8,
/// `cQuadTree::exportTree`): build the flat image of the tree. `*size = used * 8 + 0x28`; a map of
/// `capacity` words (filled with -1) is allocated, the image (`*size` bytes, filled `0xdeadbeef`)
/// is allocated and stored at `*out`, the `0x28`-byte header copied, `QuadTree_FlattenNode` flattens
/// the tree behind it (the node count is a Rust value), every internal node gets its children
/// remapped through the map (`QuadTreeNode_SetChildren`) and each halfword fixed by `fix_h`, every
/// leaf its two words fixed by `fix_w`; then the header's counters are cleared and its words and
/// floats fixed (`fix_w` at `+0x1c`, `+0x18`, `+0xc`; `fix_f` at `+0`, `+4`, `+8`).
#[allow(clippy::too_many_arguments)]
pub fn quad_tree_compact(
    c: &mut Cpu,
    this_full: u64,
    out_full: u64,
    size_full: u64,
    ctx_full: u64,
    fix_f_full: u64,
    fix_w_full: u64,
    fix_h_full: u64,
) -> R<()> {
    let this = this_full as u32;
    let out_ptr = out_full as u32;
    let size_ptr = size_full as u32;
    let fix_f = fix_f_full as u32;
    let fix_w = fix_w_full as u32;
    let fix_h = fix_h_full as u32;

    // The image size, then the map of one word per node slot, every word -1.
    let used = c.lw(this.wrapping_add(QT_USED_COUNT)) as u32;
    c.sw(
        size_ptr,
        sx(used.wrapping_shl(3).wrapping_add(QT_COMPACT_HEADER)),
    );
    let capacity = c.lw(this.wrapping_add(QT_CAPACITY));
    let map_full = call_full(
        c,
        MEM_ALLOC_317E30,
        [
            sx((capacity as u32).wrapping_shl(2)),
            QT_COMPACT_MAP_TAG,
            0,
            0,
            0,
            0,
            0,
            0,
        ],
    )?;
    let map = map_full as u32;
    let count = c.lw(this.wrapping_add(QT_CAPACITY));
    if (count as i64) > 0 {
        let mut left = count as u32;
        let mut at = map;
        loop {
            c.sw(at, u64::MAX);
            left = left.wrapping_sub(1);
            at = at.wrapping_add(4);
            if left == 0 {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, QT_COMPACT_FILL_HEAD);
            }
        }
    }

    // The image: allocate, store its address at `*out`, fill, copy the header.
    let size = c.lw(size_ptr);
    let image_full = call_full(
        c,
        MEM_ALLOC_317E30,
        [size, QT_COMPACT_IMAGE_TAG, 0, 0, 0, 0, 0, 0],
    )?;
    c.sw(out_ptr, image_full);
    let size = c.lw(size_ptr);
    call_full(
        c,
        MEMSET,
        [image_full, 0xffff_ffff_dead_beef, size, 0, 0, 0, 0, 0],
    )?;
    let image = c.lw(out_ptr) as u32;
    for i in 0..4u32 {
        copy8(c, this.wrapping_add(8 * i), image.wrapping_add(8 * i));
    }
    copy8(c, this.wrapping_add(0x20), image.wrapping_add(0x20));

    // Flatten the tree behind the header.
    let nodes = image.wrapping_add(QT_COMPACT_HEADER);
    let root_index = c.lhu(this.wrapping_add(QT_ROOT_CHILD)) as u32;
    let base = c.lw(this.wrapping_add(QT_BASE)) as u32;
    let root = base.wrapping_add(root_index.wrapping_shl(3));
    let node_count = crate::quadtree::quad_tree_flatten_node_value(c, this, nodes, map, root, 0);
    // The node count as the old body read it back: a signed 32-bit word.
    let total = node_count as i32 as i64;
    if total <= 0 {
        c.sw(image.wrapping_add(0x10), 0);
    } else {
        let mut node = nodes;
        let mut i: i64 = 0;
        loop {
            let first = c.lhu(node) as u32;
            if first & 1 != 0 {
                let w1 = c.lhu(node.wrapping_add(2)) as u32;
                let w2 = c.lhu(node.wrapping_add(4)) as u32;
                let w3 = c.lhu(node.wrapping_add(6)) as u32;
                let slot = |w: u32| map.wrapping_add((w >> 1).wrapping_shl(2));
                let m0 = c.lhu(slot(first));
                let m1 = c.lhu(slot(w1));
                let m2 = c.lhu(slot(w2));
                let m3 = c.lhu(slot(w3));
                call_full(c, QT_NODE_SET_CHILDREN, [sx(node), m0, m1, m2, m3, 0, 0, 0])?;
                for k in 0..4u32 {
                    let half = c.lhu(node.wrapping_add(2 * k));
                    let fixed = call_full(c, fix_h, [half, ctx_full, 0, 0, 0, 0, 0, 0])?;
                    c.sh(node.wrapping_add(2 * k), fixed);
                }
            } else {
                let w0 = c.lw(node);
                let fixed0 = call_full(c, fix_w, [w0, ctx_full, 0, 0, 0, 0, 0, 0])?;
                let w1 = c.lw(node.wrapping_add(4));
                c.sw(node, fixed0);
                let fixed1 = call_full(c, fix_w, [w1, ctx_full, 0, 0, 0, 0, 0, 0])?;
                c.sw(node.wrapping_add(4), fixed1);
            }
            i += 1;
            node = node.wrapping_add(8);
            if i < total {
                if event_due(c) {
                    deliver_event_here(c, QT_COMPACT_NODES_HEAD);
                }
            } else {
                c.sw(image.wrapping_add(0x10), 0);
                break;
            }
        }
    }

    // The header's counters and fixed-up words and floats.
    c.sw(image.wrapping_add(0x24), 0);
    let w = c.lw(this.wrapping_add(0x1c));
    let fixed = call_full(c, fix_w, [w, ctx_full, 0, 0, 0, 0, 0, 0])?;
    c.sw(image.wrapping_add(0x1c), fixed);
    let w = c.lw(this.wrapping_add(0x18));
    let fixed = call_full(c, fix_w, [w, ctx_full, 0, 0, 0, 0, 0, 0])?;
    c.sw(image.wrapping_add(0x18), fixed);
    for off in [0u32, 4, 8] {
        c.lwc1(12, image.wrapping_add(off));
        call_full(c, fix_f, [ctx_full, 0, 0, 0, 0, 0, 0, 0])?;
        c.swc1(0, image.wrapping_add(off));
    }
    let w = c.lw(image.wrapping_add(0xc));
    let fixed = call_full(c, fix_w, [w, ctx_full, 0, 0, 0, 0, 0, 0])?;
    c.sw(image.wrapping_add(0xc), fixed);
    Ok(())
}

// --- QuadTree_CountNodes (0x2c2178). -----------------------------------------------------------

/// `int QuadTree_CountNodes(QuadTree* self, QuadTreeNode* node)` (0x2c2178): count `node` and
/// every descendant (a node itself counts 1; when its first halfword has bit 0 set, count its
/// four children at `base + (sibling_word >> 1) * 8`). Iterative explicit-stack walk (no host
/// recursion), re-reading `self+0x20` before each child and delivering the sibling back-edge event
/// at `0x002c21b0` before the second and later children of every internal node.
pub fn quad_tree_count_nodes(c: &mut Cpu, this: u32, node_full: u64) -> u32 {
    let mut total: u32 = 1;
    if node_full == 0 {
        return total;
    }
    let root = node_full as u32;
    if (c.lhu(root) & 1) == 0 {
        return total;
    }
    let mut stack: Vec<(u32, u32)> = vec![(root, 0)];
    while !stack.is_empty() {
        let last = stack.len() - 1;
        let (node, i) = stack[last];
        if i >= 4 {
            stack.pop();
            continue;
        }
        if i > 0 && event_due(c) {
            deliver_event_here(c, QT_COUNT_CHILDREN_HEAD);
        }
        stack[last].1 = i + 1;
        let word = c.lhu(node.wrapping_add(i.wrapping_mul(2))) as u32;
        let base = c.lw(this.wrapping_add(QT_BASE)) as u32;
        let child = base.wrapping_add((word >> 1).wrapping_shl(3));
        total = total.wrapping_add(1);
        if child != 0 && (c.lhu(child) & 1) != 0 {
            stack.push((child, 0));
        }
    }
    total
}

// --- GameModule_UnloadStub (0x2c3fa0). ---------------------------------------------------------

/// `void GameModule_UnloadStub()` (0x2c3fa0): empty unload hook; leaf.
pub fn game_module_unload_stub(_c: &mut Cpu) {}

// --- cPS2MemCard_Get490 (0x2c4400). ------------------------------------------------------------

/// `int cPS2MemCard_Get490(cPS2MemCard* self)` (0x2c4400): return the word at `self+0x490`.
pub fn ps2_mem_card_get_490(c: &mut Cpu, this: u32) -> u32 {
    c.lw(this.wrapping_add(MCU_CHECK)) as u32
}

// --- cPS2MemCard_Set24 (0x2c4408). -------------------------------------------------------------

/// `void cPS2MemCard_Set24(cPS2MemCard* self, int v)` (0x2c4408): store `v` at `self+0x24`.
pub fn ps2_mem_card_set_24(c: &mut Cpu, this: u32, value: u32) {
    wr32(c, this.wrapping_add(MCU_EXPECT), value);
}

// --- cPS2MemCard_DeferState18 (0x2c4758). ------------------------------------------------------

/// `int cPS2MemCard_DeferState18(cPS2MemCard* self)` (0x2c4758): set `self+0x48 = 1`, return 1.
pub fn ps2_mem_card_defer_state_18(c: &mut Cpu, this: u32) -> u32 {
    wr32(c, this.wrapping_add(MCU_REQ_18), 1);
    1
}

// --- cPS2MemCard_DeferState1E (0x2c4890). ------------------------------------------------------

/// `int cPS2MemCard_DeferState1E(cPS2MemCard* self)` (0x2c4890): set `self+0x44 = 1`, return 1.
pub fn ps2_mem_card_defer_state_1e(c: &mut Cpu, this: u32) -> u32 {
    wr32(c, this.wrapping_add(MCU_REQ_1E), 1);
    1
}

// --- cPS2MemCard_v46 (0x2c5520). ---------------------------------------------------------------

/// `void cPS2MemCard_v46(cPS2MemCard* self)` (0x2c5520): empty virtual slot; leaf.
pub fn ps2_mem_card_v46(_c: &mut Cpu) {}

// --- cPS2MemCard_v57 (0x2c6700). ---------------------------------------------------------------

/// `int cPS2MemCard_v57(cPS2MemCard* self)` (0x2c6700): returns 1.
pub fn ps2_mem_card_v57(_c: &mut Cpu) -> u32 {
    1
}

// --- cPS2MemCard_v58 (0x2c6708). ---------------------------------------------------------------

/// `int cPS2MemCard_v58(cPS2MemCard* self)` (0x2c6708): returns 1.
pub fn ps2_mem_card_v58(_c: &mut Cpu) -> u32 {
    1
}

// --- cPS2MemCard_v61 (0x2c6710). ---------------------------------------------------------------

/// `int cPS2MemCard_v61(cPS2MemCard* self)` (0x2c6710): returns 1.
pub fn ps2_mem_card_v61(_c: &mut Cpu) -> u32 {
    1
}

// --- cPS2MemCard_GetBlockSize (0x2c6748). ------------------------------------------------------

/// `int cPS2MemCard_GetBlockSize(cPS2MemCard* self)` (0x2c6748): returns `0x4000`.
pub fn ps2_mem_card_get_block_size(_c: &mut Cpu) -> u32 {
    0x4000
}

// --- cPS2MemCard_v21 (0x2c6750). ---------------------------------------------------------------

/// `int cPS2MemCard_v21(cPS2MemCard* self)` (0x2c6750): returns -1.
pub fn ps2_mem_card_v21(_c: &mut Cpu) -> u32 {
    0xffff_ffff
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_u32(c: &mut Cpu, ra: u64, v: u32) {
    set_ret(c, v);
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn a_c_ps2_mem_card_v17(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_ps2_mem_card_v17(c, arg(c, 0));
    if let Ok(v) = r {
        c.g[V0][0] = v as u64;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_c_ps2_mem_card_v62(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_ps2_mem_card_v62(c, arg(c, 0));
    done_u64(c, ra, r);
}

fn a_c_ps2_mem_card_v23(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_ps2_mem_card_v23(c, arg(c, 0));
    done_u64(c, ra, r);
}

fn a_c_ps2_mem_card_v51(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_ps2_mem_card_v51(c, arg(c, 0));
    done_u64(c, ra, r);
}

fn a_c_ps2_mem_card_request_get_info_now(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_ps2_mem_card_request_get_info_now(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_c_ps2_mem_card_request_close(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_ps2_mem_card_request_close(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_c_ps2_mem_card_request_seek(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_ps2_mem_card_request_seek(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_void(c, ra, r);
}

fn a_c_ps2_mem_card_request_flush(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_ps2_mem_card_request_flush(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_c_ps2_mem_card_request_read(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_ps2_mem_card_request_read(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_void(c, ra, r);
}

fn a_c_ps2_mem_card_request_write(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_ps2_mem_card_request_write(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_void(c, ra, r);
}

fn a_c_ps2_mem_card_base_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_ps2_mem_card_base_dtor(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_c_ps2_mem_card_v49(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_ps2_mem_card_v49(c, arg(c, 0));
    done_u64(c, ra, r);
}

fn a_c_ps2_mem_card_v53(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_ps2_mem_card_v53(c, arg(c, 0));
    done_u64(c, ra, r);
}

fn a_c_ps2_mem_card_v54(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_ps2_mem_card_v54(c, arg(c, 0), arg64(c, 1));
    if let Ok(v) = r {
        done_u32(c, ra, v);
    }
}

fn a_c_ps2_mem_card_v55(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_ps2_mem_card_v55(c, arg(c, 0));
    done_u64(c, ra, r);
}

fn a_c_ps2_mem_card_v63(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_ps2_mem_card_v63(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_c_ps2_mem_card_v64(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_ps2_mem_card_v64(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_c_ps2_mem_card_v71(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_ps2_mem_card_v71(c, arg(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_u64(c, ra, r);
}

fn a_c_ps2_mem_card_get_current_port_error(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_ps2_mem_card_get_current_port_error(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_loc_string_table_resolve_string(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = loc_string_table_resolve_string(c, arg(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_u64(c, ra, r);
}

fn a_ustr_to_ascii(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = ustr_to_ascii(c, arg64(c, 0), arg64(c, 1));
    c.g[V0][0] = v;
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn a_loc_string_table_load(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = loc_string_table_load(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_void(c, ra, r);
}

fn a_quad_tree_alloc_node(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = quad_tree_alloc_node(c, arg(c, 0));
    if let Ok(v) = r {
        done_u32(c, ra, v);
    }
}

fn a_quad_tree_insert(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = quad_tree_insert(
        c,
        arg64(c, 0),
        arg64(c, 1),
        arg64(c, 2),
        farg(c, 0),
        farg(c, 1),
        farg(c, 2),
    );
    done_void(c, ra, r);
}

fn a_quad_tree_compact(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = quad_tree_compact(
        c,
        arg64(c, 0),
        arg64(c, 1),
        arg64(c, 2),
        arg64(c, 3),
        arg64(c, 4),
        arg64(c, 5),
        arg64(c, 6),
    );
    done_void(c, ra, r);
}

fn a_quad_tree_count_nodes(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = quad_tree_count_nodes(c, arg(c, 0), arg64(c, 1));
    done_u32(c, ra, v);
}

fn a_game_module_unload_stub(c: &mut Cpu) {
    let ra = c.g[RA][0];
    game_module_unload_stub(c);
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn a_ps2_mem_card_get_490(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = ps2_mem_card_get_490(c, arg(c, 0));
    done_u32(c, ra, v);
}

fn a_ps2_mem_card_set_24(c: &mut Cpu) {
    let ra = c.g[RA][0];
    ps2_mem_card_set_24(c, arg(c, 0), arg(c, 1));
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn a_ps2_mem_card_defer_state_18(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = ps2_mem_card_defer_state_18(c, arg(c, 0));
    done_u32(c, ra, v);
}

fn a_ps2_mem_card_defer_state_1e(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = ps2_mem_card_defer_state_1e(c, arg(c, 0));
    done_u32(c, ra, v);
}

fn a_ps2_mem_card_v46(c: &mut Cpu) {
    let ra = c.g[RA][0];
    ps2_mem_card_v46(c);
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn a_ps2_mem_card_v57(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = ps2_mem_card_v57(c);
    done_u32(c, ra, v);
}

fn a_ps2_mem_card_v58(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = ps2_mem_card_v58(c);
    done_u32(c, ra, v);
}

fn a_ps2_mem_card_v61(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = ps2_mem_card_v61(c);
    done_u32(c, ra, v);
}

fn a_ps2_mem_card_get_block_size(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = ps2_mem_card_get_block_size(c);
    done_u32(c, ra, v);
}

fn a_ps2_mem_card_v21(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = ps2_mem_card_v21(c);
    done_u32(c, ra, v);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x002c_64f8, a_c_ps2_mem_card_v17, "cPS2MemCard_v17"),
    (0x002c_6718, a_c_ps2_mem_card_v62, "cPS2MemCard_v62"),
    (0x002c_6778, a_c_ps2_mem_card_v23, "cPS2MemCard_v23"),
    (0x002c_67b0, a_c_ps2_mem_card_v51, "cPS2MemCard_v51"),
    (
        0x002c_67e8,
        a_c_ps2_mem_card_request_get_info_now,
        "cPS2MemCard_RequestGetInfoNow",
    ),
    (
        0x002c_6a08,
        a_c_ps2_mem_card_request_close,
        "cPS2MemCard_RequestClose",
    ),
    (
        0x002c_6a60,
        a_c_ps2_mem_card_request_seek,
        "cPS2MemCard_RequestSeek",
    ),
    (
        0x002c_6ae0,
        a_c_ps2_mem_card_request_flush,
        "cPS2MemCard_RequestFlush",
    ),
    (
        0x002c_6b50,
        a_c_ps2_mem_card_request_read,
        "cPS2MemCard_RequestRead",
    ),
    (
        0x002c_6bd0,
        a_c_ps2_mem_card_request_write,
        "cPS2MemCard_RequestWrite",
    ),
    (
        0x002d_3788,
        a_c_ps2_mem_card_base_dtor,
        "cPS2MemCard_BaseDtor",
    ),
    (0x002d_37e0, a_c_ps2_mem_card_v49, "cPS2MemCard_v49"),
    (0x002d_3810, a_c_ps2_mem_card_v53, "cPS2MemCard_v53"),
    (0x002d_3840, a_c_ps2_mem_card_v54, "cPS2MemCard_v54"),
    (0x002d_38f0, a_c_ps2_mem_card_v55, "cPS2MemCard_v55"),
    (0x002d_3930, a_c_ps2_mem_card_v63, "cPS2MemCard_v63"),
    (0x002d_3950, a_c_ps2_mem_card_v64, "cPS2MemCard_v64"),
    (0x002d_3980, a_c_ps2_mem_card_v71, "cPS2MemCard_v71"),
    (
        0x002d_39b8,
        a_c_ps2_mem_card_get_current_port_error,
        "cPS2MemCard_GetCurrentPortError",
    ),
    (
        0x002c_6dc0,
        a_loc_string_table_resolve_string,
        "LocStringTable_ResolveString",
    ),
    (0x002c_2580, a_ustr_to_ascii, "UStr_ToAscii"),
    (0x002c_6e98, a_loc_string_table_load, "LocStringTable_Load"),
    (0x002c_17d0, a_quad_tree_alloc_node, "QuadTree_AllocNode"),
    (0x002c_1950, a_quad_tree_insert, "QuadTree_Insert"),
    (0x002c_2178, a_quad_tree_count_nodes, "QuadTree_CountNodes"),
    (0x002c_1da8, a_quad_tree_compact, "QuadTree_Compact"),
    (
        0x002c_3fa0,
        a_game_module_unload_stub,
        "GameModule_UnloadStub",
    ),
    (0x002c_4400, a_ps2_mem_card_get_490, "cPS2MemCard_Get490"),
    (0x002c_4408, a_ps2_mem_card_set_24, "cPS2MemCard_Set24"),
    (
        0x002c_4758,
        a_ps2_mem_card_defer_state_18,
        "cPS2MemCard_DeferState18",
    ),
    (
        0x002c_4890,
        a_ps2_mem_card_defer_state_1e,
        "cPS2MemCard_DeferState1E",
    ),
    (0x002c_5520, a_ps2_mem_card_v46, "cPS2MemCard_v46"),
    (0x002c_6700, a_ps2_mem_card_v57, "cPS2MemCard_v57"),
    (0x002c_6708, a_ps2_mem_card_v58, "cPS2MemCard_v58"),
    (0x002c_6710, a_ps2_mem_card_v61, "cPS2MemCard_v61"),
    (
        0x002c_6748,
        a_ps2_mem_card_get_block_size,
        "cPS2MemCard_GetBlockSize",
    ),
    (0x002c_6750, a_ps2_mem_card_v21, "cPS2MemCard_v21"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, T1, T2, V0};
    use ssx3_ee_rt::cpu::sx as sx_test;

    /// This module's gate word and magic (`target/gate/native/n26/gates.tsv` row `quadtree_9`).
    const GATE: u32 = DATA + 0x3bb0;
    const MAGIC: u32 = 0x5e26_0009;

    /// Private fixture range: `DATA + 0x174_0000 .. DATA + 0x178_0000`.
    const F: u32 = DATA + 0x174_0000;
    const RESULT: u32 = F;
    const CFG: u32 = F + 0x100;
    const CALL_INDEX: u32 = CFG;
    const UNWIND_AT: u32 = CFG + 4;
    const RECORD_MASK: u32 = CFG + 8;
    const MAIL: u32 = F + 0x200;
    const JOURNAL: u32 = F + 0x800;
    const SELF: u32 = F + 0x2000;
    const VT: u32 = F + 0x4000;
    const BUF: u32 = F + 0x6000;
    const TREE: u32 = F + 0x8000;
    const FILE: u32 = F + 0x10000;
    const NEW_NODES: u32 = F + 0x20000;
    const UNWIND_PC: u32 = 0x00de_ad00;

    // Mailbox slots, one per role fake.
    const M_SET_STATE: u32 = MAIL;
    const M_DELETE: u32 = MAIL + 0x08;
    const M_CHANGED: u32 = MAIL + 0x10;
    const M_FREE_SPACE_STR: u32 = MAIL + 0x18;
    const M_PORT_ERROR: u32 = MAIL + 0x20;
    const M_RESOLVE: u32 = MAIL + 0x28;
    const M_GET_PTR: u32 = MAIL + 0x30;
    const M_FILE_LOAD: u32 = MAIL + 0x38;
    const M_GET_INFO: u32 = MAIL + 0x40;
    const M_COMPARE: u32 = MAIL + 0x48;
    const M_ALLOC: u32 = MAIL + 0x50;
    const M_MEMCPY: u32 = MAIL + 0x58;
    const M_FREE: u32 = MAIL + 0x60;
    const M_INSERT_REC: u32 = MAIL + 0x68;
    const M_V55: u32 = MAIL + 0x70;
    const M_HAS_NAME: u32 = MAIL + 0x78;
    const M_NOT_PS2: u32 = MAIL + 0x80;
    const M_V50: u32 = MAIL + 0x88;
    const M_FORMATTED: u32 = MAIL + 0x90;
    const M_V52: u32 = MAIL + 0x98;
    const M_V23: u32 = MAIL + 0xa0;
    const M_V62: u32 = MAIL + 0xa8;
    const M_V51: u32 = MAIL + 0xb0;
    const M_GET_SLOT_NAME: u32 = MAIL + 0xb8;
    const M_ALLOC_STEP: u32 = MAIL + 0xc0;

    fn put8(c: &mut Cpu, a: u32, v: u8) {
        c.bus.write8(a, v);
    }

    fn put16(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
    }

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    fn full64(r: &mut Rng) -> u64 {
        ((r.next_u32() as u64) << 32) | r.next_u32() as u64
    }

    fn high_bits(r: &mut Rng, seed: u32) -> u64 {
        match seed % 4 {
            0 => 0,
            1 => 0xdead_beef_0000_0000,
            2 => 0xffff_ffff_0000_0000,
            _ => full64(r) & 0xffff_ffff_0000_0000,
        }
    }

    fn ptr_hi(ptr: u32, high: u64) -> u64 {
        (high & 0xffff_ffff_0000_0000) | ptr as u64
    }

    fn delta_for(seed: u32, r: &mut Rng) -> i16 {
        match seed % 6 {
            0 => 0,
            1 => 4,
            2 => -4,
            3 => 0x0ff0,
            4 => -0x0ff0,
            _ => ((r.next_u32() % 0x1000) as i16) - 0x0800,
        }
    }

    const REC_A0: u32 = 1 << 0;
    const REC_A1: u32 = 1 << 1;
    const REC_A2: u32 = 1 << 2;
    const REC_A3: u32 = 1 << 3;
    const REC_T0: u32 = 1 << 4;
    const REC_T1: u32 = 1 << 5;
    const REC_T2: u32 = 1 << 6;
    const REC_F12: u32 = 1 << 8;
    const REC_F13: u32 = 1 << 9;

    fn record(c: &mut Cpu, n: u32, mask: u32) {
        let at = JOURNAL + (n % 16) * 0x80;
        let regs = [A0, A1, A2, A3, T0, T1, T2];
        for (i, r) in regs.into_iter().enumerate() {
            if mask & (1 << i) != 0 {
                c.bus.write64(at + 8 * i as u32, c.g[r][0]);
            }
        }
        if mask & REC_F12 != 0 {
            c.bus.write32(at + 64, c.f[12]);
        }
        if mask & REC_F13 != 0 {
            c.bus.write32(at + 68, c.f[13]);
        }
    }

    fn begin_fake(c: &mut Cpu) -> (u32, bool) {
        let n = c.bus.read32(CALL_INDEX);
        c.bus.write32(CALL_INDEX, n.wrapping_add(1));
        (n, c.bus.read32(UNWIND_AT) == n)
    }

    fn end_fake(c: &mut Cpu, n: u32, unwind: bool, v0: u64) {
        let mask = c.bus.read32(RECORD_MASK);
        record(c, n, mask);
        c.g[V0][0] = v0;
        if unwind {
            c.pc = UNWIND_PC;
        }
    }

    macro_rules! gated_fake {
        ($name:ident, $target:expr, $mail:expr, $gen:path) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c, prev_cell($name), $gen);
                }
                let (n, unwind) = begin_fake(c);
                fakes::fake_call(c, $target);
                let v0 = c.bus.read64($mail);
                end_fake(c, n, unwind, v0);
            }
        };
    }

    gated_fake!(
        fake_set_state,
        SET_STATE,
        M_SET_STATE,
        ssx3_ee::s08::f_002c48c0__generated
    );
    gated_fake!(
        fake_delete,
        BUILTIN_DELETE_317E50,
        M_DELETE,
        ssx3_ee::s10::f_00317e50__generated
    );
    gated_fake!(
        fake_changed,
        GET_PORT_CHANGED_FLAG,
        M_CHANGED,
        ssx3_ee::s08::f_002c53c8__generated
    );
    gated_fake!(
        fake_free_space_str,
        GET_FREE_SPACE_STRING,
        M_FREE_SPACE_STR,
        ssx3_ee::s08::f_002c53e0__generated
    );
    gated_fake!(
        fake_port_error,
        GET_PORT_ERROR,
        M_PORT_ERROR,
        ssx3_ee::s08::f_002c51d0__generated
    );
    gated_fake!(
        fake_resolve,
        LOC_STRING_TABLE_RESOLVE,
        M_RESOLVE,
        ssx3_ee::s08::f_002c6dc0__generated
    );
    gated_fake!(
        fake_get_ptr,
        LOC_STRING_TABLE_GET_PTR,
        M_GET_PTR,
        ssx3_ee::s14::f_003dbb68__generated
    );
    gated_fake!(
        fake_file_load,
        FILE_LOAD,
        M_FILE_LOAD,
        ssx3_ee::s14::f_003e18c8__generated
    );
    gated_fake!(
        fake_get_info,
        FILE_GET_INFO,
        M_GET_INFO,
        ssx3_ee::s14::f_003db9d8__generated
    );
    gated_fake!(
        fake_compare,
        MEMCMP,
        M_COMPARE,
        ssx3_ee::s15::f_00416b18__generated
    );
    /// `operator new` (named): answers `M_ALLOC`, then advances it by `M_ALLOC_STEP` (zero for
    /// every test but `QuadTree_Compact`'s, which allocates two blocks).
    fn fake_alloc(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_alloc),
                ssx3_ee::s10::f_00317e30__generated,
            );
        }
        let (n, unwind) = begin_fake(c);
        fakes::fake_call(c, MEM_ALLOC_317E30);
        let v0 = c.bus.read64(M_ALLOC);
        let step = c.bus.read64(M_ALLOC_STEP);
        c.bus.write64(M_ALLOC, v0.wrapping_add(step));
        end_fake(c, n, unwind, v0);
    }

    /// The three function pointers `QuadTree_Compact` is given (fix float, word, halfword): real
    /// function addresses whose slots are hooked here; each answers from the call index (the
    /// float from its argument bits, as a callee that returns a float must).
    fn fake_fix_f(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_fix_f),
                ssx3_ee::s08::f_002c4748__generated,
            );
        }
        fakes::fake_call(c, 0x002c_4748);
        c.f[0] = c.f[12] ^ 0x1234_5678 ^ (c.g[A0][0] as u32);
    }

    fn fake_fix_w(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_fix_w),
                ssx3_ee::s08::f_002c4858__generated,
            );
        }
        fakes::fake_call(c, 0x002c_4858);
        c.g[V0][0] = sx_test((c.g[A0][0] as u32) ^ 0x5a5a_5a5a);
    }

    fn fake_fix_h(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_fix_h),
                ssx3_ee::s08::f_002c4720__generated,
            );
        }
        fakes::fake_call(c, 0x002c_4720);
        c.g[V0][0] = sx_test((c.g[A0][0] as u32) ^ 0x1357);
    }
    gated_fake!(
        fake_memcpy,
        MEM_CPY_41605C,
        M_MEMCPY,
        ssx3_ee::s15::f_0041605c__generated
    );
    gated_fake!(
        fake_free,
        MEM_FREE_317E98,
        M_FREE,
        ssx3_ee::s10::f_00317e98__generated
    );
    gated_fake!(
        fake_insert_rec,
        QUAD_TREE_INSERT_RECURSIVE,
        M_INSERT_REC,
        ssx3_ee::s08::f_002c1a00__generated
    );

    // Virtual-method role fakes, placed at real function addresses so their override slots
    // exist; each returns its mailbox word.
    gated_fake!(
        fake_v55,
        0x002c_6700,
        M_V55,
        ssx3_ee::s08::f_002c6700__generated
    );
    gated_fake!(
        fake_v23,
        0x002c_4400,
        M_V23,
        ssx3_ee::s08::f_002c4400__generated
    );
    gated_fake!(
        fake_v62,
        0x002c_4408,
        M_V62,
        ssx3_ee::s08::f_002c4408__generated
    );
    gated_fake!(
        fake_v51,
        0x002c_4758,
        M_V51,
        ssx3_ee::s08::f_002c4758__generated
    );
    gated_fake!(
        fake_v52,
        0x002c_3fa0,
        M_V52,
        ssx3_ee::s08::f_002c3fa0__generated
    );
    gated_fake!(
        fake_not_ps2,
        0x002c_6710,
        M_NOT_PS2,
        ssx3_ee::s08::f_002c6710__generated
    );
    gated_fake!(
        fake_v50,
        0x002c_6748,
        M_V50,
        ssx3_ee::s08::f_002c6748__generated
    );
    gated_fake!(
        fake_formatted,
        0x002c_6750,
        M_FORMATTED,
        ssx3_ee::s08::f_002c6750__generated
    );
    gated_fake!(
        fake_slot_name,
        0x002c_4890,
        M_GET_SLOT_NAME,
        ssx3_ee::s08::f_002c4890__generated
    );

    fn fake_has_name(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_has_name),
                ssx3_ee::s08::f_002c6708__generated,
            );
        }
        let (n, unwind) = begin_fake(c);
        fakes::fake_call(c, 0x002c_6708);
        let mask = c.bus.read64(M_HAS_NAME);
        let slot = c.g[A1][0] as u32;
        let bit = if slot < 64 { (mask >> slot) & 1 } else { 0 };
        end_fake(c, n, unwind, bit);
    }

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            use std::ptr::addr_of_mut;
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002C48C0),
                fake_set_state,
                prev_cell(fake_set_state),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E50),
                fake_delete,
                prev_cell(fake_delete),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002C53C8),
                fake_changed,
                prev_cell(fake_changed),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002C53E0),
                fake_free_space_str,
                prev_cell(fake_free_space_str),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002C51D0),
                fake_port_error,
                prev_cell(fake_port_error),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002C6DC0),
                fake_resolve,
                prev_cell(fake_resolve),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003DBB68),
                fake_get_ptr,
                prev_cell(fake_get_ptr),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003E18C8),
                fake_file_load,
                prev_cell(fake_file_load),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003DB9D8),
                fake_get_info,
                prev_cell(fake_get_info),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_00416B18),
                fake_compare,
                prev_cell(fake_compare),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E30),
                fake_alloc,
                prev_cell(fake_alloc),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_0041605C),
                fake_memcpy,
                prev_cell(fake_memcpy),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E98),
                fake_free,
                prev_cell(fake_free),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002C1A00),
                fake_insert_rec,
                prev_cell(fake_insert_rec),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002C6700),
                fake_v55,
                prev_cell(fake_v55),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002C4400),
                fake_v23,
                prev_cell(fake_v23),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002C4408),
                fake_v62,
                prev_cell(fake_v62),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002C4758),
                fake_v51,
                prev_cell(fake_v51),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002C3FA0),
                fake_v52,
                prev_cell(fake_v52),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002C6710),
                fake_not_ps2,
                prev_cell(fake_not_ps2),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002C6748),
                fake_v50,
                prev_cell(fake_v50),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002C6750),
                fake_formatted,
                prev_cell(fake_formatted),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002C6708),
                fake_has_name,
                prev_cell(fake_has_name),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002C4890),
                fake_slot_name,
                prev_cell(fake_slot_name),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002C4748),
                fake_fix_f,
                prev_cell(fake_fix_f),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002C4858),
                fake_fix_w,
                prev_cell(fake_fix_w),
            );
            hook(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002C4720),
                fake_fix_h,
                prev_cell(fake_fix_h),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx_test(0x0040_0000u32.wrapping_add(8 * seed));
        put32(c, CALL_INDEX, 0);
        put32(c, UNWIND_AT, u32::MAX);
        put32(c, RECORD_MASK, REC_A0);
        for i in 0..0x20u32 {
            put64(c, MAIL + 8 * i, 0);
        }
        put64(c, RESULT, 0);
        arm(c);
        r
    }

    macro_rules! pair {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
        };
    }

    macro_rules! pair_void {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
            }
        };
    }

    fn put_units(c: &mut Cpu, at: u32, units: &[u16]) {
        for (i, &u) in units.iter().enumerate() {
            c.bus.write16(at + 2 * i as u32, u);
        }
        c.bus.write16(at + 2 * units.len() as u32, 0);
    }

    fn set_slot(c: &mut Cpu, vt: u32, slot: u32, delta: i16, target: u32) {
        put16(c, vt + slot, delta as u16);
        put16(c, vt + slot + 2, 0x55aa);
        put32(c, vt + slot + 4, target);
    }

    fn put_date(c: &mut Cpu, entry: u32, date: [u32; 6]) {
        for (off, v) in [
            (MCU_ENTRY_SEC, date[0]),
            (MCU_ENTRY_MIN, date[1]),
            (MCU_ENTRY_HOUR, date[2]),
            (MCU_ENTRY_DAY, date[3]),
            (MCU_ENTRY_MONTH, date[4]),
        ] {
            put8(c, entry + off, v as u8);
        }
        put16(c, entry + MCU_ENTRY_YEAR, date[5] as u16);
    }

    fn slot_entry(card: u32, slot: u32) -> u32 {
        card + MCU_ENTRIES + slot * MCU_ENTRY_SIZE
    }

    fn qt_node(c: &mut Cpu, base: u32, idx: u32, kids: [u32; 4], bits: u32) {
        let at = base + 8 * idx;
        for (k, kid) in kids.into_iter().enumerate() {
            let low_bit = if k == 0 { 1 } else { (bits >> k) & 1 };
            put16(c, at + 2 * k as u32, ((kid << 1) | low_bit) as u16);
        }
    }

    // --- cPS2MemCard_v17. ----------------------------------------------------------------------
    // Branches: v55 false -> -1; v55 true with no candidate -> -1; used/invalid/no-name/no-space
    // skips; first candidate; older/newer year, month, day, time; equal time keeps best; slot 5
    // candidate after five skipped slots; signed slot deltas; unwind at the v55 and name calls.

    pair!(
        old_newest,
        new_newest,
        ssx3_ee::s08::f_002c64f8__generated,
        a_c_ps2_mem_card_v17
    );

    #[test]
    fn c_ps2_mem_card_v17_boundary() {
        fakes::boundary(old_newest, new_newest, 160, &|c, seed| {
            let mut r = prepare(c, seed, 0x002c_64f8);
            let card = SELF;
            let vt = VT;
            fill(c, &mut r, card, 0x480 / 4);
            put32(c, card, vt);
            let arm_no = seed % 16;
            let d0 = delta_for(seed, &mut r);
            let d1 = delta_for(seed / 3, &mut r);
            set_slot(c, vt, MCU_VT_V55, d0, 0x002c_6700);
            set_slot(c, vt, MCU_VT_HAS_SLOT_NAME, d1, 0x002c_6708);
            put64(c, M_V55, if arm_no == 0 { 0 } else { 1 });
            let mut name_mask: u64 = 0x3f;
            let best_date = [30u32, 10, 5, 10, 5, 2020];
            for s in 0..6u32 {
                let e = slot_entry(card, s);
                put32(
                    c,
                    e + MCU_ENTRY_USED,
                    if arm_no == 15 && s < 5 {
                        1
                    } else if arm_no == 1 {
                        1
                    } else {
                        0
                    },
                );
                put32(c, e + MCU_ENTRY_INVALID, 0);
                put32(c, e + MCU_ENTRY_NO_SPACE, 0);
                put_date(c, e, best_date);
            }
            let e1 = slot_entry(card, 1);
            match arm_no {
                0 | 1 => {}
                2 => put32(c, e1 + MCU_ENTRY_USED, 7),
                3 => put32(c, e1 + MCU_ENTRY_INVALID, 9),
                4 => name_mask &= !(1u64 << 1),
                5 => put32(c, e1 + MCU_ENTRY_NO_SPACE, 3),
                6 => put_date(c, e1, [30, 10, 5, 10, 5, 2019]),
                7 => put_date(c, e1, [30, 10, 5, 10, 5, 2021]),
                8 => put_date(c, e1, [30, 10, 5, 10, 4, 2020]),
                9 => put_date(c, e1, [30, 10, 5, 10, 6, 2020]),
                10 => put_date(c, e1, [30, 10, 5, 9, 5, 2020]),
                11 => put_date(c, e1, [30, 10, 5, 11, 5, 2020]),
                12 => put_date(c, e1, [30, 10, 4, 10, 5, 2020]),
                13 => put_date(c, e1, [30, 10, 6, 10, 5, 2020]),
                14 => put_date(c, e1, [0, 10, 5, 10, 5, 2020]),
                _ => {
                    put32(c, slot_entry(card, 5) + MCU_ENTRY_USED, 0);
                    put_date(c, slot_entry(card, 5), [1, 2, 3, 4, 5, 2022]);
                }
            }
            put64(c, M_HAS_NAME, name_mask);
            let sel = (seed / 32) % 5;
            put32(
                c,
                UNWIND_AT,
                match sel {
                    3 => 0,
                    4 => 1,
                    _ => u32::MAX,
                },
            );
            c.g[A0][0] = ptr_hi(card, high_bits(&mut r, seed));
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- Virtual thunks. -----------------------------------------------------------------------
    // Branches: each slot with distinct signed deltas, whole v0 result, and unwind at the call;
    // `v23` reads `+0x24`, `v62`/`v49`/`v51`/`v53`/`v55` read the current port `+0xc` (with its
    // high word sign-extended), `v71` forwards all four argument lanes whole.

    macro_rules! thunk_boundary {
        ($test_name:ident, $old:ident, $new:ident, $oldf:expr, $adm:ident, $entry:expr, $slot:expr, $field:expr, $target:expr, $mail:expr, $seeds:expr, $mask:expr) => {
            pair!($old, $new, $oldf, $adm);
            #[test]
            fn $test_name() {
                fakes::boundary($old, $new, $seeds, &|c, seed| {
                    let mut r = prepare(c, seed, $entry);
                    let card = SELF;
                    let vt = VT;
                    put32(c, RECORD_MASK, $mask);
                    fill(c, &mut r, card, 0x40 / 4);
                    put32(c, card, vt);
                    put32(c, card + 0xc, r.next_u32() | 0x8000_0000);
                    put32(c, card + 0x24, r.next_u32() | 0x8000_0000);
                    let delta = delta_for(seed, &mut r);
                    set_slot(c, vt, $slot, delta, $target);
                    put64(c, $mail, full64(&mut r));
                    if seed % 7 == 0 {
                        put32(c, UNWIND_AT, 0);
                    }
                    c.g[A0][0] = ptr_hi(card, high_bits(&mut r, seed));
                    c.g[A1][0] = full64(&mut r);
                    c.g[A2][0] = full64(&mut r);
                    c.g[A3][0] = full64(&mut r);
                });
            }
        };
    }

    // v62: slot 0x1e8, a1 = port (+0xc).
    thunk_boundary!(
        c_ps2_mem_card_v62_boundary,
        old_v62,
        new_v62,
        ssx3_ee::s08::f_002c6718__generated,
        a_c_ps2_mem_card_v62,
        0x002c_6718,
        MCU_VT_V61,
        MCU_PORT,
        0x002c_4408,
        M_V62,
        32,
        REC_A0 | REC_A1
    );

    // v23: slot 0xb0, a1 = +0x24.
    thunk_boundary!(
        c_ps2_mem_card_v23_boundary,
        old_v23,
        new_v23,
        ssx3_ee::s08::f_002c6778__generated,
        a_c_ps2_mem_card_v23,
        0x002c_6778,
        MCU_VT_CALC_SAVE_SIZE_KB,
        MCU_PORT,
        0x002c_4400,
        M_V23,
        32,
        REC_A0 | REC_A1
    );

    // v51: slot 0x190, a1 = port.
    thunk_boundary!(
        c_ps2_mem_card_v51_boundary,
        old_v51,
        new_v51,
        ssx3_ee::s08::f_002c67b0__generated,
        a_c_ps2_mem_card_v51,
        0x002c_67b0,
        MCU_VT_V50,
        MCU_PORT,
        0x002c_4758,
        M_V51,
        32,
        REC_A0 | REC_A1
    );

    // v49: slot 0x180, a1 = port.
    thunk_boundary!(
        c_ps2_mem_card_v49_boundary,
        old_v49,
        new_v49,
        ssx3_ee::s09::f_002d37e0__generated,
        a_c_ps2_mem_card_v49,
        0x002d_37e0,
        MCU_VT_IS_PORT_NOT_PS2_CARD,
        MCU_PORT,
        0x002c_6710,
        M_NOT_PS2,
        32,
        REC_A0 | REC_A1
    );

    // v53: slot 0x1a0, a1 = port.
    thunk_boundary!(
        c_ps2_mem_card_v53_boundary,
        old_v53,
        new_v53,
        ssx3_ee::s09::f_002d3810__generated,
        a_c_ps2_mem_card_v53,
        0x002d_3810,
        MCU_VT_V52,
        MCU_PORT,
        0x002c_3fa0,
        M_V52,
        32,
        REC_A0 | REC_A1
    );

    // v55: slot 0x1c0, a1 = port.
    thunk_boundary!(
        c_ps2_mem_card_v55_boundary,
        old_v55,
        new_v55,
        ssx3_ee::s09::f_002d38f0__generated,
        a_c_ps2_mem_card_v55,
        0x002d_38f0,
        MCU_VT_IS_PORT_FORMATTED,
        MCU_PORT,
        0x002c_6750,
        M_FORMATTED,
        32,
        REC_A0 | REC_A1
    );

    // v71: slot 0x230, forwards a1/a2/a3 whole.
    thunk_boundary!(
        c_ps2_mem_card_v71_boundary,
        old_v71,
        new_v71,
        ssx3_ee::s09::f_002d3980__generated,
        a_c_ps2_mem_card_v71,
        0x002d_3980,
        MCU_VT_GET_SLOT_NAME,
        MCU_PORT,
        0x002c_4890,
        M_GET_SLOT_NAME,
        32,
        REC_A0 | REC_A1 | REC_A2 | REC_A3
    );

    // --- cPS2MemCard_Request* and BaseDtor. ---------------------------------------------------
    // Branches: each wrapper's field stores (low word only, in order), port whole lane forwarded
    // to SetState; BaseDtor installs the base vtable and calls delete only when the whole flags
    // lane's bit 0 is set; unwind at the call.

    macro_rules! request_boundary {
        ($test_name:ident, $old:ident, $new:ident, $oldf:expr, $adm:ident, $entry:expr, $writes:expr) => {
            pair_void!($old, $new, $oldf, $adm);
            #[test]
            fn $test_name() {
                fakes::boundary($old, $new, 32, &|c, seed| {
                    let mut r = prepare(c, seed, $entry);
                    put32(c, RECORD_MASK, REC_A0 | REC_A1);
                    let card = SELF;
                    fill(c, &mut r, card, 0x1500 / 4);
                    put64(c, M_SET_STATE, full64(&mut r));
                    if seed % 6 == 0 {
                        put32(c, UNWIND_AT, 0);
                    }
                    c.g[A0][0] = ptr_hi(card, high_bits(&mut r, seed));
                    c.g[A1][0] = full64(&mut r);
                    c.g[A2][0] = full64(&mut r);
                    c.g[A3][0] = full64(&mut r);
                    let _ = $writes;
                });
            }
        };
    }

    request_boundary!(
        c_ps2_mem_card_request_get_info_now_boundary,
        old_req_info_now,
        new_req_info_now,
        ssx3_ee::s08::f_002c67e8__generated,
        a_c_ps2_mem_card_request_get_info_now,
        0x002c_67e8,
        ()
    );
    request_boundary!(
        c_ps2_mem_card_request_close_boundary,
        old_req_close,
        new_req_close,
        ssx3_ee::s08::f_002c6a08__generated,
        a_c_ps2_mem_card_request_close,
        0x002c_6a08,
        ()
    );
    request_boundary!(
        c_ps2_mem_card_request_seek_boundary,
        old_req_seek,
        new_req_seek,
        ssx3_ee::s08::f_002c6a60__generated,
        a_c_ps2_mem_card_request_seek,
        0x002c_6a60,
        ()
    );
    request_boundary!(
        c_ps2_mem_card_request_flush_boundary,
        old_req_flush,
        new_req_flush,
        ssx3_ee::s08::f_002c6ae0__generated,
        a_c_ps2_mem_card_request_flush,
        0x002c_6ae0,
        ()
    );
    request_boundary!(
        c_ps2_mem_card_request_read_boundary,
        old_req_read,
        new_req_read,
        ssx3_ee::s08::f_002c6b50__generated,
        a_c_ps2_mem_card_request_read,
        0x002c_6b50,
        ()
    );
    request_boundary!(
        c_ps2_mem_card_request_write_boundary,
        old_req_write,
        new_req_write,
        ssx3_ee::s08::f_002c6bd0__generated,
        a_c_ps2_mem_card_request_write,
        0x002c_6bd0,
        ()
    );

    pair_void!(
        old_base_dtor,
        new_base_dtor,
        ssx3_ee::s09::f_002d3788__generated,
        a_c_ps2_mem_card_base_dtor
    );

    #[test]
    fn c_ps2_mem_card_base_dtor_boundary() {
        fakes::boundary(old_base_dtor, new_base_dtor, 32, &|c, seed| {
            let mut r = prepare(c, seed, 0x002d_3788);
            put32(c, RECORD_MASK, REC_A0 | REC_A1);
            let card = SELF;
            fill(c, &mut r, card, 0x20 / 4);
            put64(c, M_DELETE, full64(&mut r));
            if seed % 7 == 0 {
                put32(c, UNWIND_AT, 0);
            }
            c.g[A0][0] = ptr_hi(card, high_bits(&mut r, seed));
            let flags = match seed % 4 {
                0 => 0u64,
                1 => full64(&mut r) & !1,
                2 => full64(&mut r) | 1,
                _ => 0xffff_ffff_ffff_ffff,
            };
            c.g[A1][0] = flags;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- cPS2MemCard_v54. ----------------------------------------------------------------------
    // Branches: not a PS2 card (1 call), v50 true (2 calls), not formatted (3 calls), v52 <= 0
    // (4 calls -> 0), v52 > 0 (4 calls -> 1, including values nonzero in the high word), each call
    // receiving the whole port lane; unwind at each call index.

    pair!(
        old_v54,
        new_v54,
        ssx3_ee::s09::f_002d3840__generated,
        a_c_ps2_mem_card_v54
    );

    #[test]
    fn c_ps2_mem_card_v54_boundary() {
        fakes::boundary(old_v54, new_v54, 80, &|c, seed| {
            let mut r = prepare(c, seed, 0x002d_3840);
            put32(c, RECORD_MASK, REC_A0 | REC_A1);
            let card = SELF;
            let vt = VT;
            fill(c, &mut r, card, 0x40 / 4);
            put32(c, card, vt);
            for (slot, target) in [
                (MCU_VT_IS_PORT_NOT_PS2_CARD, 0x002c_6710),
                (MCU_VT_V50, 0x002c_6748),
                (MCU_VT_IS_PORT_FORMATTED, 0x002c_6750),
                (MCU_VT_V52, 0x002c_3fa0),
            ] {
                set_slot(c, vt, slot, delta_for(seed + slot, &mut r), target);
            }
            let arm_no = seed % 6;
            put64(c, M_NOT_PS2, if arm_no == 0 { 1 } else { 0 });
            put64(c, M_V50, if arm_no == 1 { 1 } else { 0 });
            put64(c, M_FORMATTED, if arm_no == 2 { 0 } else { 1 });
            let v52 = match arm_no {
                3 | 4 => 0u64,
                5 => match (seed / 6) % 3 {
                    0 => 1,
                    1 => 0x0012_3457,
                    _ => 0xffff_ffff_8000_0001,
                },
                _ => 0,
            };
            put64(c, M_V52, v52);
            let sel = seed / 6;
            if sel % 5 < 4 {
                put32(c, UNWIND_AT, sel % 5);
            }
            c.g[A0][0] = ptr_hi(card, high_bits(&mut r, seed));
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- cPS2MemCard_v63 / v64 / GetCurrentPortError. ------------------------------------------
    // Branches: direct call with whole `this`; port read from +0xc sign-extended; v64 forwards the
    // whole dst lane in a2; unwind at the call.

    pair!(
        old_v63,
        new_v63,
        ssx3_ee::s09::f_002d3930__generated,
        a_c_ps2_mem_card_v63
    );

    #[test]
    fn c_ps2_mem_card_v63_boundary() {
        fakes::boundary(old_v63, new_v63, 24, &|c, seed| {
            let mut r = prepare(c, seed, 0x002d_3930);
            put32(c, RECORD_MASK, REC_A0 | REC_A1);
            let card = SELF;
            fill(c, &mut r, card, 0x40 / 4);
            put32(c, card + 0xc, r.next_u32() | 0x8000_0000);
            put64(c, M_CHANGED, full64(&mut r));
            if seed % 6 == 0 {
                put32(c, UNWIND_AT, 0);
            }
            c.g[A0][0] = ptr_hi(card, high_bits(&mut r, seed));
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    pair_void!(
        old_v64,
        new_v64,
        ssx3_ee::s09::f_002d3950__generated,
        a_c_ps2_mem_card_v64
    );

    #[test]
    fn c_ps2_mem_card_v64_boundary() {
        fakes::boundary(old_v64, new_v64, 24, &|c, seed| {
            let mut r = prepare(c, seed, 0x002d_3950);
            put32(c, RECORD_MASK, REC_A0 | REC_A1 | REC_A2);
            let card = SELF;
            fill(c, &mut r, card, 0x40 / 4);
            put32(c, card + 0xc, r.next_u32() | 0x8000_0000);
            put64(c, M_FREE_SPACE_STR, full64(&mut r));
            if seed % 6 == 0 {
                put32(c, UNWIND_AT, 0);
            }
            c.g[A0][0] = ptr_hi(card, high_bits(&mut r, seed));
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    pair!(
        old_port_error_now,
        new_port_error_now,
        ssx3_ee::s09::f_002d39b8__generated,
        a_c_ps2_mem_card_get_current_port_error
    );

    #[test]
    fn c_ps2_mem_card_get_current_port_error_boundary() {
        fakes::boundary(old_port_error_now, new_port_error_now, 24, &|c, seed| {
            let mut r = prepare(c, seed, 0x002d_39b8);
            put32(c, RECORD_MASK, REC_A0 | REC_A1);
            let card = SELF;
            fill(c, &mut r, card, 0x40 / 4);
            put32(c, card + 0xc, r.next_u32() | 0x8000_0000);
            put64(c, M_PORT_ERROR, full64(&mut r));
            if seed % 6 == 0 {
                put32(c, UNWIND_AT, 0);
            }
            c.g[A0][0] = ptr_hi(card, high_bits(&mut r, seed));
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- LocStringTable_ResolveString. ---------------------------------------------------------
    // Branches: a0 = lw(t+4) sign-extended, a1/a2/a3 forwarded whole, whole v0 returned, unwind.

    pair!(
        old_resolve_string,
        new_resolve_string,
        ssx3_ee::s08::f_002c6dc0__generated,
        a_loc_string_table_resolve_string
    );

    #[test]
    fn loc_string_table_resolve_string_boundary() {
        fakes::boundary(old_resolve_string, new_resolve_string, 24, &|c, seed| {
            let mut r = prepare(c, seed, 0x002c_6dc0);
            put32(c, RECORD_MASK, REC_A0 | REC_A1 | REC_A2 | REC_A3);
            let table = F + 0x3000;
            fill(c, &mut r, table, 0x20 / 4);
            put32(c, table + 4, 0xdead_8000 | (seed & 0xff));
            put64(c, M_GET_PTR, full64(&mut r));
            if seed % 6 == 0 {
                put32(c, UNWIND_AT, 0);
            }
            c.g[A0][0] = ptr_hi(table, high_bits(&mut r, seed));
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- UStr_ToAscii. -------------------------------------------------------------------------
    // Leaf. Branches: empty source; lengths 1..9 with high-byte units including low byte 0;
    // source/dest with high bits in a0 (returned whole) and a1 (ignored).

    pair!(
        old_ustr_to_ascii,
        new_ustr_to_ascii,
        ssx3_ee::s08::f_002c2580__generated,
        a_ustr_to_ascii
    );

    #[test]
    fn ustr_to_ascii_boundary() {
        fakes::boundary_mapped(
            old_ustr_to_ascii,
            new_ustr_to_ascii,
            40,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002c_2580);
                let dst = BUF + 0x1000;
                let src = BUF + 0x2000;
                fill(c, &mut r, dst, 0x80 / 4);
                fill(c, &mut r, src, 0x80 / 4);
                let n = (seed % 10) as usize;
                let mut units = Vec::new();
                for i in 0..n {
                    let u = match (seed as usize + i) % 6 {
                        0 => 0x0100,
                        1 => 0x4100,
                        2 => ((i + 1) * 0x100 + 0x41) as u16,
                        3 => 0xff41,
                        4 => 0x00ff,
                        _ => r.next_u32() as u16,
                    };
                    units.push(if u == 0 { 1 } else { u });
                }
                put_units(c, src, &units);
                c.g[A0][0] = ptr_hi(dst, high_bits(&mut r, seed));
                c.g[A1][0] = ptr_hi(src, high_bits(&mut r, seed / 2));
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- LocStringTable_Load. -----------------------------------------------------------------
    // Branches: lang stored before the load; whole file pointer forwarded to GetInfo and its low
    // word stored; header offset; magic match vs mismatch (clears header, leaves +0x10 random);
    // count 0..3; each entry's id resolved and stored at +4; reload of count each round; unwind
    // at every call index.

    pair_void!(
        old_loc_load,
        new_loc_load,
        ssx3_ee::s08::f_002c6e98__generated,
        a_loc_string_table_load
    );

    #[test]
    fn loc_string_table_load_boundary() {
        fakes::boundary(old_loc_load, new_loc_load, 96, &|c, seed| {
            let mut r = prepare(c, seed, 0x002c_6e98);
            put32(c, RECORD_MASK, REC_A0 | REC_A1);
            let table = F + 0x3000;
            fill(c, &mut r, table, 0x40 / 4);
            fill(c, &mut r, FILE, 0x200 / 4);
            put32(c, FILE + 4, 0x40);
            put32(c, FILE + 0x40 + 4, 0x100);
            let count = seed % 4;
            put32(
                c,
                FILE + 0x40 + 0,
                if seed % 5 == 0 { 0x5858 } else { 0x434f4c },
            );
            for i in 0..count {
                put32(
                    c,
                    FILE + 0x140 + 8 * i + 4,
                    0x8000_0000 | (seed.wrapping_mul(17).wrapping_add(i)),
                );
            }
            put64(c, M_FILE_LOAD, ptr_hi(FILE, high_bits(&mut r, seed)));
            put64(c, M_GET_INFO, count as u64);
            put64(
                c,
                M_COMPARE,
                if seed % 5 == 0 { full64(&mut r) | 1 } else { 0 },
            );
            put64(c, M_RESOLVE, full64(&mut r));
            let sel = (seed / 4) % 8;
            if sel < 7 {
                put32(c, UNWIND_AT, sel as u32);
            }
            c.g[A0][0] = ptr_hi(table, high_bits(&mut r, seed));
            c.g[A1][0] = ptr_hi(FILE, high_bits(&mut r, seed / 2));
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- QuadTree_AllocNode. ------------------------------------------------------------------
    // Branches: free list non-empty (returns existing index, updates count/head); free list empty
    // with old array (alloc, memcpy, link fill, free, publish, return index); empty with no old
    // array (no memcpy/free); growth loop link fill; unwind at alloc/memcpy/free.

    pair!(
        old_alloc_node,
        new_alloc_node,
        ssx3_ee::s08::f_002c17d0__generated,
        a_quad_tree_alloc_node
    );

    #[test]
    fn quad_tree_alloc_node_boundary() {
        fakes::boundary(old_alloc_node, new_alloc_node, 90, &|c, seed| {
            let mut r = prepare(c, seed, 0x002c_17d0);
            let tree = TREE;
            let base_area = F + 0xc000;
            fill(c, &mut r, tree, 0x40 / 4);
            fill(c, &mut r, base_area, 0x200 / 4);
            fill(c, &mut r, NEW_NODES, 0x400 / 4);
            let mode = seed % 3;
            let old_count = (seed / 3) % 5;
            put32(c, tree + QT_CAPACITY, old_count);
            put32(c, tree + QT_USED_COUNT, seed);
            if mode == 0 {
                let base = base_area;
                let head = base + 8;
                put32(c, tree + QT_BASE, base);
                put32(c, tree + QT_FREE_HEAD, head);
                put16(c, head, (2 + (seed % 6)) as u16);
            } else {
                put32(c, tree + QT_BASE, if mode == 1 { base_area } else { 0 });
                put32(
                    c,
                    tree + QT_FREE_HEAD,
                    if mode == 1 { base_area } else { 0 },
                );
            }
            put64(c, M_ALLOC, ptr_hi(NEW_NODES, high_bits(&mut r, seed)));
            put64(c, M_MEMCPY, 0);
            put64(c, M_FREE, 0);
            let sel = (seed / 15) % 5;
            if sel == 4 {
                put32(c, UNWIND_AT, 0);
            } else if sel == 3 && mode == 1 {
                put32(c, UNWIND_AT, 1);
            } else if sel == 2 && mode == 1 {
                put32(c, UNWIND_AT, 2);
            }
            c.g[A0][0] = ptr_hi(tree, high_bits(&mut r, seed));
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- QuadTree_Insert. ---------------------------------------------------------------------
    // Branches: x out of range (negative / > 0x7fff) and z out of range, both in range; PS2 FPU
    // scaling order; size denominator positive, negative and zero (div special quotient); child
    // pointer from +0x14/+0x20; whole a0/a1/a2 lanes; old f12/f13/f14 published at the call;
    // unwind at the recursive call.

    pair_void!(
        old_insert,
        new_insert,
        ssx3_ee::s08::f_002c1950__generated,
        a_quad_tree_insert
    );

    #[test]
    fn quad_tree_insert_boundary() {
        fakes::boundary(old_insert, new_insert, 80, &|c, seed| {
            let mut r = prepare(c, seed, 0x002c_1950);
            put32(
                c,
                RECORD_MASK,
                REC_A0 | REC_A1 | REC_A2 | REC_A3 | REC_T0 | REC_T1 | REC_T2 | REC_F12 | REC_F13,
            );
            let node = TREE;
            fill(c, &mut r, node, 0x40 / 4);
            let scale = match (seed / 8) % 4 {
                0 => 1.0f32,
                1 => 2.0f32,
                2 => 0.5f32,
                _ => f32::from_bits(r.f32(4.0)),
            };
            let off_x = if seed % 2 == 0 { 0.0f32 } else { 0.25f32 };
            let off_z = if seed % 3 == 0 { 0.0f32 } else { -0.5f32 };
            put32(c, node, scale.to_bits());
            put32(c, node + 4, off_x.to_bits());
            put32(c, node + 8, off_z.to_bits());
            put16(c, node + QT_ROOT_CHILD, (seed % 7) as u16);
            let child_base = F + 0xc000;
            fill(c, &mut r, child_base, 0x100 / 4);
            put32(c, node + QT_BASE, child_base);
            let (fx, fz, fs) = match seed % 8 {
                0 => (-1.5f32, 100.0f32, 2.0f32),
                1 => (100.0f32, -1.5f32, 2.0f32),
                2 => (32768.0f32, 10.0f32, 2.0f32),
                3 => (100.0f32, 32768.0f32, 2.0f32),
                4 => (100.9f32, 200.1f32, 0.5f32),
                5 => (100.9f32, 200.1f32, 1.0f32),
                6 => (100.9f32, 200.1f32, -2.0f32),
                _ => (
                    f32::from_bits(r.f32(400.0)),
                    f32::from_bits(r.f32(400.0)),
                    f32::from_bits(r.f32(4.0)),
                ),
            };
            put64(c, M_INSERT_REC, 0);
            if (seed / 8) % 5 == 4 {
                put32(c, UNWIND_AT, 0);
            }
            c.g[A0][0] = ptr_hi(node, high_bits(&mut r, seed));
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
            c.f[12] = fx.to_bits();
            c.f[13] = fz.to_bits();
            c.f[14] = fs.to_bits();
        });
    }

    // --- QuadTree_CountNodes. -----------------------------------------------------------------
    // Branches: null root; leaf root; internal root with four leaf children; depth-2; shared and
    // duplicate children; depth-3 chain; odd/even sibling bits. Recursive self entries of the
    // generated body are dropped from the log (typed walk is iterative); RAM/return compared.

    fn drop_self_count(c: &mut Cpu, call: &[u64; 7]) -> fakes::Map {
        if call[0] as u32 == 0x002c_2178 {
            fakes::Map::Drop(0)
        } else {
            fakes::kernel_map(c, call)
        }
    }

    pair!(
        old_count_nodes,
        new_count_nodes,
        ssx3_ee::s08::f_002c2178__generated,
        a_quad_tree_count_nodes
    );

    #[test]
    fn quad_tree_count_nodes_boundary() {
        fakes::boundary_mapped(
            old_count_nodes,
            new_count_nodes,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002c_2178);
                let tree = TREE;
                let base = F + 0x10000;
                fill(c, &mut r, tree, 0x40 / 4);
                fill(c, &mut r, base, 0x400 / 4);
                put32(c, tree + QT_BASE, base);
                for i in 0..8u32 * 8u32 {
                    // make every node a leaf first
                    put16(c, base + 8 * i, 0);
                }
                let shape = seed % 8;
                let root = base;
                match shape {
                    0 => {}
                    1 => put16(c, root, 0),
                    2 => qt_node(c, base, 0, [1, 2, 3, 4], 0),
                    3 => {
                        qt_node(c, base, 0, [1, 2, 3, 4], 0);
                        qt_node(c, base, 2, [5, 6, 7, 8], 0);
                    }
                    4 => {
                        qt_node(c, base, 0, [1, 1, 2, 3], 0);
                        qt_node(c, base, 1, [4, 5, 6, 7], 0);
                    }
                    5 => qt_node(c, base, 0, [4, 4, 4, 4], 0),
                    6 => {
                        qt_node(c, base, 0, [1, 2, 3, 4], 0b1110);
                        qt_node(c, base, 1, [5, 6, 7, 9], 0b1010);
                        qt_node(c, base, 5, [10, 11, 12, 13], 0);
                    }
                    _ => {
                        qt_node(c, base, 0, [1, 2, 3, 4], 0);
                        for idx in 1u32..=4 {
                            qt_node(c, base, idx, [8 + idx, 9 + idx, 10 + idx, 11 + idx], 0);
                        }
                    }
                }
                let node_arg = if shape == 0 {
                    0u64
                } else {
                    ptr_hi(root, high_bits(&mut r, seed))
                };
                c.g[A0][0] = ptr_hi(tree, high_bits(&mut r, seed / 2));
                c.g[A1][0] = node_arg;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            drop_self_count,
            &[],
        );
    }

    // --- QuadTree_Compact. --------------------------------------------------------------------
    // Branches: null/leaf root and internal roots with four leaf children, depth-2, shared and
    // duplicate children; map capacity 16, 0 and negative (no fill) and 32; a root index of 0..2;
    // whole a0..a3/t0..t2 lanes (the three function pointers are the hooked fakes above); every
    // leaf and internal node remapped. The real generated `QuadTree_FlattenNode` runs on the old
    // side and its records are dropped (the typed side keeps the node count as a Rust value);
    // `operator new` answers two consecutive blocks.

    fn drop_self_flatten9(c: &mut Cpu, call: &[u64; 7]) -> fakes::Map {
        if call[0] as u32 == 0x002c_2088 {
            fakes::Map::Drop(0)
        } else {
            fakes::kernel_map(c, call)
        }
    }

    pair_void!(
        old_compact,
        new_compact,
        ssx3_ee::s08::f_002c1da8__generated,
        a_quad_tree_compact
    );

    #[test]
    fn quad_tree_compact_boundary() {
        fakes::boundary_mapped(
            old_compact,
            new_compact,
            96,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002c_1da8);
                let tree = TREE;
                let base = F + 0x10000;
                let size_word = F + 0x60;
                let out_word = F + 0x68;
                fill(c, &mut r, tree, 0x40 / 4);
                fill(c, &mut r, base, 0x400 / 4);
                for i in 0..64u32 {
                    let w = r.next_u32() as u16 & 0xfffe;
                    put16(c, base + 8 * i, w);
                }
                put32(c, tree + QT_BASE, base);
                put32(c, tree + QT_USED_COUNT, 16);
                let cap = [16u32, 0, 0xffff_ffff, 32][((seed / 6) % 4) as usize];
                put32(c, tree + QT_CAPACITY, cap);
                let root = (seed / 24) % 3;
                put16(c, tree + QT_ROOT_CHILD, root as u16);
                match seed % 6 {
                    0 => {}
                    // Children after the root, never the root itself (a cycle recurses forever).
                    1 => qt_node(c, base, root, [root + 1, root + 2, root + 3, root + 4], 0),
                    2 => {
                        qt_node(c, base, root, [root + 1, root + 2, root + 3, root + 4], 0);
                        qt_node(
                            c,
                            base,
                            root + 2,
                            [root + 5, root + 6, root + 7, root + 8],
                            0,
                        );
                    }
                    3 => {
                        qt_node(c, base, root, [root + 1, root + 1, root + 2, root + 3], 0);
                        qt_node(
                            c,
                            base,
                            root + 1,
                            [root + 4, root + 5, root + 6, root + 7],
                            0,
                        );
                    }
                    4 => qt_node(
                        c,
                        base,
                        root,
                        [root + 4, root + 4, root + 4, root + 4],
                        0b1110,
                    ),
                    _ => {
                        qt_node(
                            c,
                            base,
                            root,
                            [root + 1, root + 2, root + 3, root + 4],
                            0b0110,
                        );
                        for idx in 1u32..=4 {
                            qt_node(
                                c,
                                base,
                                root + idx,
                                [8 + idx, 9 + idx, 10 + idx, 11 + idx],
                                0,
                            );
                        }
                    }
                }
                if seed % 6 == 0 {
                    // A leaf root: its first halfword stays even.
                    put16(c, base + 8 * root, 0x0002);
                }
                put32(c, size_word, 0);
                put32(c, out_word, 0);
                put64(c, M_ALLOC, (F + 0x30000) as u64);
                put64(c, M_ALLOC_STEP, 0x1000);
                c.g[A0][0] = ptr_hi(tree, high_bits(&mut r, seed));
                c.g[A1][0] = ptr_hi(out_word, high_bits(&mut r, seed / 2));
                c.g[A2][0] = ptr_hi(size_word, high_bits(&mut r, seed / 3));
                c.g[A3][0] = full64(&mut r);
                c.g[T0][0] = 0x002c_4748 | (high_bits(&mut r, seed / 5) & 0xffff_ffff_0000_0000);
                c.g[T1][0] = 0x002c_4858 | (high_bits(&mut r, seed / 7) & 0xffff_ffff_0000_0000);
                c.g[T2][0] = 0x002c_4720 | (high_bits(&mut r, seed / 11) & 0xffff_ffff_0000_0000);
            },
            drop_self_flatten9,
            &[],
        );
    }

    // --- Leaf functions. ----------------------------------------------------------------------
    // Each leaf is checked with boundary_mapped (kernel map, no calls). Returning leaves compare
    // the whole returned v0 in RESULT; stored leaves compare RAM; the two empty stubs are void.

    macro_rules! leaf_value {
        ($test_name:ident, $old:ident, $new:ident, $oldf:expr, $adm:ident, $entry:expr, $setup:expr) => {
            pair!($old, $new, $oldf, $adm);
            #[test]
            fn $test_name() {
                fakes::boundary_mapped(
                    $old,
                    $new,
                    16,
                    &|c, seed| {
                        let mut r = prepare(c, seed, $entry);
                        c.g[A0][0] = ptr_hi(SELF, high_bits(&mut r, seed));
                        c.g[A1][0] = full64(&mut r);
                        c.g[A2][0] = full64(&mut r);
                        c.g[A3][0] = full64(&mut r);
                        fill(c, &mut r, SELF, 0x500 / 4);
                        let f: fn(&mut Cpu, &mut Rng, u32) = $setup;
                        f(c, &mut r, seed);
                    },
                    fakes::kernel_map,
                    &[],
                );
            }
        };
    }

    fn no_setup(_c: &mut Cpu, _r: &mut Rng, _seed: u32) {}

    fn set_check_word(c: &mut Cpu, r: &mut Rng, _seed: u32) {
        put32(c, SELF + MCU_CHECK, r.next_u32() | 0x8000_0000);
    }

    leaf_value!(
        game_module_unload_stub_boundary,
        old_unload_stub,
        new_unload_stub,
        ssx3_ee::s08::f_002c3fa0__generated,
        a_game_module_unload_stub,
        0x002c_3fa0,
        no_setup
    );

    leaf_value!(
        c_ps2_mem_card_get_490_boundary,
        old_get_490,
        new_get_490,
        ssx3_ee::s08::f_002c4400__generated,
        a_ps2_mem_card_get_490,
        0x002c_4400,
        set_check_word
    );

    leaf_value!(
        c_ps2_mem_card_set_24_boundary,
        old_set_24,
        new_set_24,
        ssx3_ee::s08::f_002c4408__generated,
        a_ps2_mem_card_set_24,
        0x002c_4408,
        no_setup
    );

    fn set_marker(c: &mut Cpu, _r: &mut Rng, _seed: u32) {
        put32(c, SELF + MCU_REQ_18, 0);
        put32(c, SELF + MCU_REQ_1E, 0);
    }

    leaf_value!(
        c_ps2_mem_card_defer_state_18_boundary,
        old_defer_18,
        new_defer_18,
        ssx3_ee::s08::f_002c4758__generated,
        a_ps2_mem_card_defer_state_18,
        0x002c_4758,
        set_marker
    );

    leaf_value!(
        c_ps2_mem_card_defer_state_1e_boundary,
        old_defer_1e,
        new_defer_1e,
        ssx3_ee::s08::f_002c4890__generated,
        a_ps2_mem_card_defer_state_1e,
        0x002c_4890,
        set_marker
    );

    leaf_value!(
        c_ps2_mem_card_v46_boundary,
        old_v46,
        new_v46,
        ssx3_ee::s08::f_002c5520__generated,
        a_ps2_mem_card_v46,
        0x002c_5520,
        no_setup
    );

    leaf_value!(
        c_ps2_mem_card_v57_boundary,
        old_v57,
        new_v57,
        ssx3_ee::s08::f_002c6700__generated,
        a_ps2_mem_card_v57,
        0x002c_6700,
        no_setup
    );

    leaf_value!(
        c_ps2_mem_card_v58_boundary,
        old_v58,
        new_v58,
        ssx3_ee::s08::f_002c6708__generated,
        a_ps2_mem_card_v58,
        0x002c_6708,
        no_setup
    );

    leaf_value!(
        c_ps2_mem_card_v61_boundary,
        old_v61,
        new_v61,
        ssx3_ee::s08::f_002c6710__generated,
        a_ps2_mem_card_v61,
        0x002c_6710,
        no_setup
    );

    leaf_value!(
        c_ps2_mem_card_get_block_size_boundary,
        old_block_size,
        new_block_size,
        ssx3_ee::s08::f_002c6748__generated,
        a_ps2_mem_card_get_block_size,
        0x002c_6748,
        no_setup
    );

    leaf_value!(
        c_ps2_mem_card_v21_boundary,
        old_v21,
        new_v21,
        ssx3_ee::s08::f_002c6750__generated,
        a_ps2_mem_card_v21,
        0x002c_6750,
        no_setup
    );
}
