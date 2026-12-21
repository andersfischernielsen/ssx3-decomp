//! `cubicspline_4` (bx): the MEM heap-class creation/removal/purge/find/link core, the heap
//! print entry points and the block validation check (`docs/plans/single-loop.md`, cluster n29,
//! list `list-n29-bx-cubicspline-4`).
//!
//! The heap-class table (`0x4d2438`) and the MEMCLASS/MEMBLOCK/FREEBLOCK records stay in guest
//! RAM at their original layouts because register-level allocator code still reads them; every
//! field is reached through the named offsets below. Calls into code that is still register-level
//! (the block header initialiser, string/memory helpers, mutex helpers, `MEM_Free`,
//! `MEM_GetBlockName`/`MEM_GetBlockTag`, CRC, the block validator and the same-unit print
//! helpers/callbacks) stay `call_full` calls by address with whole 64-bit argument lanes and
//! exact call order, so the call logs match the generated bodies'.
//!
//! The two heap builders keep their old 0x1b0/0x1a0 frames for their stack format buffer (the
//! dumper keeps its old 0xb0-byte frame for the two stack varargs of each row callback); the
//! buffers are typed-owned scratch lent to the print/header callees, never read back by typed
//! code. The validation check keeps its old 0x20-byte frame only so an unwind at the link check
//! leaves the stack as the old body did.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers (apart from
//! the scratch frames named above), stale argument registers for callees that ignore them,
//! and event back-edge delivery inside the free-list walks (native code charges no cycles, so the
//! 60 Hz boundary fixtures never make an event due). Kernel services: none.
#![allow(unused_assignments)]

use crate::abi::arg64;
use crate::call::{call_ptr, Unwound, JOB_RA};
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const SPRINTF: u32 = 0x0041_7828;
const STRCPY: u32 = 0x0041_66f4;
const STRCASECMP: u32 = 0x0041_aa88;
const EA_MEM_SET: u32 = 0x003e_6448;
const EA_MUTEX_INIT: u32 = 0x003e_5698;
const EA_MUTEX_DESTROY: u32 = 0x003e_56e0;
const EA_CRC16: u32 = 0x003e_62d0;
const MEM_INIT_BLOCK_HEADER: u32 = 0x0025_16d0;
const MEM_FREE: u32 = 0x0025_23a8;
const MEM_GET_BLOCK_NAME: u32 = 0x0025_2658;
const MEM_GET_BLOCK_TAG: u32 = 0x0025_2660;
const MEM_VALIDATE_BLOCK: u32 = 0x0025_22b0;
const MEM_IS_VALID_BLOCK_LINK: u32 = 0x0025_2248;
const MEM_DUMP_HEAP_INFO: u32 = 0x0025_2010;
const MEM_PRINT_HEAP: u32 = 0x0025_1fc8;

// --- Guest data, strings and field offsets. ----------------------------------------------------

/// The 64-entry heap-class table.
const MEM_HEAP_TABLE: u32 = 0x004d_2438;

/// `gp - 0x278`: the default heap class pointer; `gp - 0x27c`: `MEM_errorCode`.
const GP_DEFAULT_HEAP: u32 = 0x278;
const GP_MEM_ERROR_CODE: u32 = 0x27c;

/// Heap-class (`MEMCLASS`, at `mem + 0x10`) field offsets.
const CLS_BOTTOM: u32 = 0x08;
const CLS_TOP: u32 = 0x0c;
const CLS_FREE_SIGNATURE: u32 = 0x10;
const CLS_FREE_SIZE: u32 = 0x14;
const CLS_NEXTFREE: u32 = 0x20;
const CLS_PREVFREE: u32 = 0x24;
const CLS_DEFAULT_ALIGN: u32 = 0x28;
const CLS_ALIGN: u32 = 0x2c;
const CLS_INFOSIZE: u32 = 0x30;
const CLS_FLAGS: u32 = 0x34;
const CLS_HASMUTEX: u32 = 0x38;
const CLS_MUTEX: u32 = 0x3c;

/// Heap-block node field offsets (`data = node + 0x10`).
const BLK_FLAGS: u32 = 0x02;
const BLK_SIZE: u32 = 0x04;
const BLK_NEXT: u32 = 0x08;
const BLK_PREV: u32 = 0x0c;

/// Free-list link offsets inside a block (and the class free-head).
const FREE_NEXT: u32 = 0x10;
const FREE_PREV: u32 = 0x14;

/// Block tags and the big-endian end marker.
const SIG_SENTINEL: u32 = 0x4253;
const SIG_FREE: u32 = 0x4246;
const SIG_ALLOC: u32 = 0x424d;
const END_MARKER: u32 = 0x4245_4e44;

/// String constants used by the heap builders and the dumper.
const STR_LOW: u32 = 0x004a_2e38;
const STR_HIGH: u32 = 0x004a_2e40;
const STR_LINK: u32 = 0x004a_2e50;
const STR_EMPTY: u32 = 0x004a_2e58;
const STR_FREE: u32 = 0x004a_2e60;
const STR_UNKNOWN: u32 = 0x004a_2e68;
const STR_NL: u32 = 0x004a_2e70;

/// `MEM_printclass`/`MEM_DumpHeapInfo` header, row, total and state-table data.
const STR_PRINT_ROW_FMT: u32 = 0x0048_00a8;
const STR_DUMP_HEADER: u32 = 0x0048_00e0;
const STR_DUMP_DASH: u32 = 0x0048_0140;
const STR_DUMP_NOT_INIT: u32 = 0x0048_0198;
const STR_DUMP_SPACE: u32 = 0x0048_01b0;
const STR_DUMP_TOTAL: u32 = 0x0048_01c0;
const BLOCK_STATE_TABLE: u32 = 0x0048_01e8;
const MEM_DEBUG_PRINTF: u32 = 0x0025_1f68;

/// The fixed heap-builder alignment/header overhead terms.
const BUILDER_DATA_BIAS: u32 = 0x60;
const BUILDER_ALIGN_PAD: u32 = 0x2f;
const BUILDER_END_BIAS: u32 = 0x30;
const FREE_TAG_FLAG: u16 = 0x4000;

// --- Helpers. ----------------------------------------------------------------------------------

fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// Run `f` in a scratch frame of `size` bytes below `sp`; `sp` is restored on normal return and
/// left lowered on an unwind, as the old prologue/epilogue pair did.
fn with_frame<T>(c: &mut Cpu, size: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let stack = c.g[SP][0];
    let base = (stack as u32).wrapping_sub(size);
    c.g[SP][0] = sx(base);
    let r = f(c, base);
    if r.is_ok() {
        c.g[SP][0] = stack;
    }
    r
}

/// One row/total/header callback call: `regs` are a0..a3, t0..t3; `stack` carries the two stack
/// varargs (`sp+0`, `sp+8`) when present.
fn call_callback(c: &mut Cpu, target: u32, regs: [u64; 8], stack: Option<(u32, u32)>) -> R<u64> {
    if let Some((s0, s8)) = stack {
        let sp = c.g[SP][0] as u32;
        c.sw(sp, s0 as u64);
        c.sw(sp.wrapping_add(8), s8 as u64);
    }
    call_full(c, target, regs)
}

fn state_name(c: &mut Cpu, valid: u64, table: u32) -> u64 {
    let index = (valid as u32) << 2;
    let at = table.wrapping_add(index);
    c.lw(at)
}

// --- MEM_HeapCreate (0x00251718). --------------------------------------------------------------

/// `int MEM_HeapCreate(int id, const char *name, void *mem, int size, int sizeAlign, int align,
/// int hdr, int endMarker, int nameBlocks, int lock)` (0x251718): lay out the bottom sentinel,
/// aligned free block and top sentinel in `mem`, register the class record at `mem + 0x10` in
/// `memclass[id & 63]`, fill its free list and optionally initialise its mutex. Returns the
/// free block's size.
#[allow(clippy::too_many_arguments)]
pub fn mem_heap_create(
    c: &mut Cpu,
    id: u64,
    name: u64,
    mem: u64,
    size: u64,
    size_align: u64,
    align: u64,
    hdr: u64,
    end_marker: u64,
) -> R<u64> {
    let sp = c.g[SP][0] as u32;
    let name_blocks = c.lw(sp) as u32;
    let mem_low = mem as u32;
    let size_low = size as u32;
    let align_low = align as u32;
    let hdr_low = hdr as u32;
    let mut flags = id;
    if end_marker != 0 {
        flags |= 0x2000;
    }
    if name_blocks != 0 {
        flags |= 0x1000;
    }
    with_frame(c, 0x1b0, |c, frame| -> R<u64> {
        let buf = frame;
        let cls = mem_low.wrapping_add(0x10);
        let mut data = hdr_low.wrapping_add(BUILDER_DATA_BIAS);
        data = data.wrapping_add(mem_low);
        data = data.wrapping_add(align_low.wrapping_add(BUILDER_ALIGN_PAD));
        data &= 0u32.wrapping_sub(align_low);
        let end = mem_low
            .wrapping_add(size_low)
            .wrapping_sub(hdr_low.wrapping_add(BUILDER_END_BIAS));
        let blk = data.wrapping_sub(0x10);
        call_full(c, SPRINTF, [sx(buf), sx(STR_LOW), name, 0, 0, 0, 0, 0])?;
        call_full(
            c,
            MEM_INIT_BLOCK_HEADER,
            [mem, sx(buf), 0x50, hdr, flags | 0x8000, 0, sx(blk), 0],
        )?;
        call_full(
            c,
            MEM_INIT_BLOCK_HEADER,
            [
                sx(blk),
                0,
                sx(end.wrapping_sub(blk).wrapping_sub(0x10)),
                hdr,
                flags,
                mem,
                sx(end),
                0,
            ],
        )?;
        call_full(c, SPRINTF, [sx(buf), sx(STR_HIGH), name, 0, 0, 0, 0, 0])?;
        call_full(
            c,
            MEM_INIT_BLOCK_HEADER,
            [sx(end), sx(buf), 0, hdr, flags | 0x8100, sx(blk), 0, 0],
        )?;
        let slot = MEM_HEAP_TABLE.wrapping_add(((id & 0x3f) as u32) << 2);
        c.sw(slot, sx(cls));
        call_full(c, EA_MEM_SET, [sx(cls), 0, 0x50, 0, 0, 0, 0, 0])?;
        call_full(c, STRCPY, [sx(cls), name, 0, 0, 0, 0, 0, 0])?;
        c.sw(cls.wrapping_add(CLS_TOP), sx(end));
        c.sw(cls.wrapping_add(CLS_BOTTOM), sx(mem_low));
        c.sh(mem_low, SIG_SENTINEL as u64);
        c.sh(end, SIG_SENTINEL as u64);
        let freehead = cls.wrapping_add(CLS_FREE_SIGNATURE);
        c.sh(freehead, SIG_SENTINEL as u64);
        c.sw(cls.wrapping_add(CLS_FREE_SIZE), 0x7fff_ffff);
        c.sw(
            cls.wrapping_add(CLS_DEFAULT_ALIGN),
            (size_align as u32) as u64,
        );
        c.sw(cls.wrapping_add(CLS_ALIGN), align_low as u64);
        c.sw(cls.wrapping_add(CLS_INFOSIZE), hdr_low as u64);
        c.sw(cls.wrapping_add(CLS_FLAGS), (flags as u32) as u64);
        c.sw(cls.wrapping_add(CLS_HASMUTEX), 0);
        c.sw(cls.wrapping_add(CLS_NEXTFREE), sx(freehead));
        c.sw(cls.wrapping_add(CLS_PREVFREE), sx(freehead));
        let next_in_blk = c.lw(data.wrapping_sub(8)) as u32;
        let sz = next_in_blk.wrapping_sub(blk);
        let mut next_node = freehead;
        let mut prev_node = freehead;
        if (freehead as i32) < (blk as i32) {
            // Backward walk from the class head's prevfree chain.
            let mut t1 = c.lw(freehead.wrapping_add(FREE_PREV)) as u32;
            loop {
                if (blk as i32) < (t1 as i32) {
                    t1 = c.lw(t1.wrapping_add(FREE_PREV)) as u32;
                } else {
                    next_node = c.lw(t1.wrapping_add(FREE_NEXT)) as u32;
                    prev_node = t1;
                    break;
                }
            }
        } else {
            // Forward walk from the class head's nextfree chain.
            let mut t0 = c.lw(freehead.wrapping_add(FREE_NEXT)) as u32;
            loop {
                if (t0 as i32) < (blk as i32) {
                    t0 = c.lw(t0.wrapping_add(FREE_NEXT)) as u32;
                } else {
                    prev_node = c.lw(t0.wrapping_add(FREE_PREV)) as u32;
                    next_node = t0;
                    break;
                }
            }
        }
        c.sw(blk.wrapping_add(BLK_SIZE), sz as u64);
        c.sw(blk.wrapping_add(FREE_NEXT), sx(next_node));
        c.sw(blk.wrapping_add(FREE_PREV), sx(prev_node));
        c.sw(prev_node.wrapping_add(FREE_NEXT), sx(blk));
        c.sw(next_node.wrapping_add(FREE_PREV), sx(blk));
        c.sh(blk, SIG_FREE as u64);
        let ty = (c.lhu(blk.wrapping_add(BLK_FLAGS)) as u32) | FREE_TAG_FLAG as u32;
        c.sh(blk.wrapping_add(BLK_FLAGS), ty as u64);
        let lock = c.lw(sp.wrapping_add(8)) as u32;
        if lock != 0 {
            call_full(
                c,
                EA_MUTEX_INIT,
                [sx(cls.wrapping_add(CLS_MUTEX)), 0, 0, 0, 0, 0, 0, 0],
            )?;
            c.sw(cls.wrapping_add(CLS_HASMUTEX), 1);
        }
        Ok(c.lw(blk.wrapping_add(BLK_SIZE)))
    })
}

// --- MEM_HeapDestroy (0x00251998). -------------------------------------------------------------

/// `int MEM_HeapDestroy(int id)` (0x251998): remove heap `id & 63`, destroying its mutex when
/// locked and wiping its 80-byte class record. Returns 1 when a heap was registered, else 0.
pub fn mem_heap_destroy(c: &mut Cpu, id: u64) -> R<u64> {
    let slot = MEM_HEAP_TABLE.wrapping_add(((id & 0x3f) as u32) << 2);
    let cls = c.lw(slot) as u32;
    if cls == 0 {
        return Ok(0);
    }
    if c.lw(cls.wrapping_add(CLS_HASMUTEX)) != 0 {
        call_full(
            c,
            EA_MUTEX_DESTROY,
            [sx(cls.wrapping_add(CLS_MUTEX)), 0, 0, 0, 0, 0, 0, 0],
        )?;
    }
    call_full(c, EA_MEM_SET, [sx(cls), 0, 0x50, 0, 0, 0, 0, 0])?;
    c.sw(slot, 0);
    Ok(1)
}

// --- MEM_HeapFreeAll (0x00251a08). -------------------------------------------------------------

/// `void *MEM_HeapFreeAll(int id)` (0x251a08): walk heap `id & 63`'s block list and free every
/// block whose flags do not mark it free/sentinel, stopping at the first failing `MEM_Free` or
/// the end of the chain. Returns 1 when nothing failed, else the failing call's whole result.
pub fn mem_heap_free_all(c: &mut Cpu, id: u64) -> R<u64> {
    let slot = MEM_HEAP_TABLE.wrapping_add(((id & 0x3f) as u32) << 2);
    let cls = c.lw(slot) as u32;
    let mut node = c.lw(cls.wrapping_add(CLS_BOTTOM)) as u32;
    let mut result = 1u64;
    if node == 0 {
        return Ok(result);
    }
    loop {
        let flags = c.lhu(node.wrapping_add(BLK_FLAGS)) as u32;
        if flags & 0xc000 != 0 {
            node = c.lw(node.wrapping_add(BLK_NEXT)) as u32;
        } else {
            result = call_full(
                c,
                MEM_FREE,
                [sx(node.wrapping_add(0x10)), 0, 0, 0, 0, 0, 0, 0],
            )?;
            node = c.lw(node.wrapping_add(BLK_NEXT)) as u32;
        }
        if node == 0 || result == 0 {
            break;
        }
    }
    Ok(result)
}

// --- MEM_FindBlockByName (0x00251c38). ---------------------------------------------------------

/// `void *MEM_FindBlockByName(const char *name)` (0x251c38): scan all 64 heap classes and their
/// block lists for a block whose `MEM_GetBlockName` result matches `name` case-insensitively;
/// returns its data pointer, or 0.
pub fn mem_find_block_by_name(c: &mut Cpu, name: u64) -> R<u64> {
    let mut i = 0u64;
    loop {
        let masked = (i & 0x3f) as u32;
        let slot = MEM_HEAP_TABLE.wrapping_add(masked << 2);
        let cls = c.lw(slot) as u32;
        if cls != 0 {
            let mut node = c.lw(cls.wrapping_add(CLS_BOTTOM)) as u32;
            loop {
                let data = node.wrapping_add(0x10);
                let block_name = call_full(c, MEM_GET_BLOCK_NAME, [sx(data), 0, 0, 0, 0, 0, 0, 0])?;
                if block_name != 0 {
                    let cmp = call_full(c, STRCASECMP, [block_name, name, 0, 0, 0, 0, 0, 0])?;
                    if cmp == 0 {
                        return Ok(sx(data));
                    }
                }
                node = c.lw(node.wrapping_add(BLK_NEXT)) as u32;
                if node == 0 {
                    break;
                }
            }
        }
        i = i.wrapping_add(1);
        if i >= 64 {
            return Ok(0);
        }
    }
}

// --- MEM_HeapAddRegion (0x00251d50). -----------------------------------------------------------

/// `int MEM_HeapAddRegion(int id, void *mem, int size)` (0x251d50): turn the class's old top
/// sentinel into a link block, lay out the new region's link/free/top blocks, update the top
/// pointer and insert the free block into the class's address-sorted free list. Always returns 1.
pub fn mem_heap_add_region(c: &mut Cpu, id: u64, mem: u64, size: u64) -> R<u64> {
    let slot = MEM_HEAP_TABLE.wrapping_add(((id & 0x3f) as u32) << 2);
    let mem_low = mem as u32;
    let size_low = size as u32;
    with_frame(c, 0x1a0, |c, frame| -> R<u64> {
        let buf = frame;
        let cls = c.lw(slot) as u32;
        let ovh = c.lw(cls.wrapping_add(CLS_INFOSIZE));
        let ovh_low = ovh as u32;
        let align = c.lw(cls.wrapping_add(CLS_ALIGN));
        let align_low = align as u32;
        let flags = c.lw(cls.wrapping_add(CLS_FLAGS));
        let last = c.lw(cls.wrapping_add(CLS_TOP));
        let last_low = last as u32;
        let end = mem_low
            .wrapping_add(size_low)
            .wrapping_sub(ovh_low.wrapping_add(BUILDER_END_BIAS));
        let data = mem_low
            .wrapping_add(ovh_low.wrapping_add(0x10))
            .wrapping_add(align_low.wrapping_add(BUILDER_ALIGN_PAD))
            & 0u32.wrapping_sub(align_low);
        let blk = data.wrapping_sub(0x10);
        let buf_ptr = sx(buf);
        call_full(c, SPRINTF, [buf_ptr, sx(STR_LINK), sx(cls), 0, 0, 0, 0, 0])?;
        let flags_hi = flags | 0x8000;
        let last_prev = c.lw(last_low.wrapping_add(BLK_PREV));
        call_full(
            c,
            MEM_INIT_BLOCK_HEADER,
            [last, buf_ptr, 0, ovh, flags_hi, last_prev, mem, 0],
        )?;
        call_full(
            c,
            MEM_INIT_BLOCK_HEADER,
            [mem, buf_ptr, 0, ovh, flags_hi, last, sx(blk), 0],
        )?;
        call_full(
            c,
            MEM_INIT_BLOCK_HEADER,
            [
                sx(blk),
                0,
                sx(end.wrapping_sub(blk).wrapping_sub(0x10)),
                ovh,
                flags,
                mem,
                sx(end),
                0,
            ],
        )?;
        call_full(c, SPRINTF, [buf_ptr, sx(STR_HIGH), sx(cls), 0, 0, 0, 0, 0])?;
        call_full(
            c,
            MEM_INIT_BLOCK_HEADER,
            [sx(end), buf_ptr, 0, ovh, flags | 0x8100, sx(blk), 0, 0],
        )?;
        let nextfree = c.lw(cls.wrapping_add(CLS_NEXTFREE));
        let prevfree = c.lw(cls.wrapping_add(CLS_PREVFREE));
        c.sw(cls.wrapping_add(CLS_TOP), sx(end));
        let diff = (prevfree as u32).wrapping_sub(nextfree as u32);
        let correction = diff >> 31;
        let sum = diff.wrapping_add(correction);
        let half = ((sum as i32) >> 1) as u32;
        let midpoint = (nextfree as u32).wrapping_add(half);
        let next_in_blk = c.lw(data.wrapping_sub(8)) as u32;
        let sz = next_in_blk.wrapping_sub(blk);
        let freehead = cls.wrapping_add(0x10);
        let mut next_node = freehead;
        let mut prev_node = freehead;
        if (midpoint as i32) < (blk as i32) {
            let mut t2 = c.lw(freehead.wrapping_add(FREE_PREV)) as u32;
            loop {
                if (blk as i32) < (t2 as i32) {
                    t2 = c.lw(t2.wrapping_add(FREE_PREV)) as u32;
                } else {
                    next_node = c.lw(t2.wrapping_add(FREE_NEXT)) as u32;
                    prev_node = t2;
                    break;
                }
            }
        } else {
            let mut t3 = c.lw(freehead.wrapping_add(FREE_NEXT)) as u32;
            loop {
                if (t3 as i32) < (blk as i32) {
                    t3 = c.lw(t3.wrapping_add(FREE_NEXT)) as u32;
                } else {
                    prev_node = c.lw(t3.wrapping_add(FREE_PREV)) as u32;
                    next_node = t3;
                    break;
                }
            }
        }
        c.sw(blk.wrapping_add(BLK_SIZE), sz as u64);
        c.sw(blk.wrapping_add(FREE_NEXT), sx(next_node));
        c.sw(blk.wrapping_add(FREE_PREV), sx(prev_node));
        c.sw(prev_node.wrapping_add(FREE_NEXT), sx(blk));
        c.sw(next_node.wrapping_add(FREE_PREV), sx(blk));
        c.sh(blk, SIG_FREE as u64);
        let ty = (c.lhu(blk.wrapping_add(BLK_FLAGS)) as u32) | FREE_TAG_FLAG as u32;
        c.sh(blk.wrapping_add(BLK_FLAGS), ty as u64);
        Ok(1)
    })
}

// --- MEM_PrintHeap (0x00251fc8). ---------------------------------------------------------------

/// `void MEM_PrintHeap(void *heap)` (0x251fc8): dump `heap` through `MEM_DumpHeapInfo` with the
/// row format `0x4800a8` and the debug printer `0x251f68`.
pub fn mem_print_heap(c: &mut Cpu, heap: u64) -> R<u64> {
    call_full(
        c,
        MEM_DUMP_HEAP_INFO,
        [
            heap,
            sx(STR_PRINT_ROW_FMT),
            sx(MEM_DEBUG_PRINTF),
            0,
            0,
            0,
            0,
            0,
        ],
    )
}

// --- MEM_DumpDefaultHeap (0x00251ff0). ---------------------------------------------------------

/// `void MEM_DumpDefaultHeap(void)` (0x251ff0): print the heap pointer at `gp - 0x278`.
pub fn mem_dump_default_heap(c: &mut Cpu) -> R<u64> {
    let gp = c.g[GP][0] as u32;
    let heap = c.lw(gp.wrapping_sub(GP_DEFAULT_HEAP));
    call_full(c, MEM_PRINT_HEAP, [heap, 0, 0, 0, 0, 0, 0, 0])
}

// --- MEM_DumpHeapInfo (0x00252010). ------------------------------------------------------------

/// `void MEM_DumpHeapInfo(void *heap, const char *fmt, void (*cb)(...))` (0x252010): print a heap
/// class's block table through `cb`, using the row/total/header strings and the block-state name
/// table. Returns the last callback's whole `v0`.
pub fn mem_dump_heap_info(c: &mut Cpu, thing: u64, fmt: u64, cb_full: u64) -> R<u64> {
    let cb = cb_full as u32;
    with_frame(c, 0xb0, |c, _frame| -> R<u64> {
        let mut last = 0u64;
        let mut total = 0u64;
        let mut crc = 0u64;
        last = call_callback(c, cb, [sx(STR_DUMP_HEADER), 0, 0, 0, 0, 0, 0, 0], None)?;
        last = call_callback(c, cb, [sx(STR_DUMP_DASH), 0, 0, 0, 0, 0, 0, 0], None)?;
        let id = (thing & 0x3f) as u32;
        let slot = MEM_HEAP_TABLE.wrapping_add(id << 2);
        let cls = c.lw(slot) as u32;
        if cls == 0 {
            last = call_callback(c, cb, [sx(STR_DUMP_NOT_INIT), 0, 0, 0, 0, 0, 0, 0], None)?;
            return Ok(last);
        }
        let mut node = c.lw(cls.wrapping_add(CLS_BOTTOM)) as u32;
        if node != 0 {
            loop {
                let data = node.wrapping_add(0x10);
                let name_v = call_full(c, MEM_GET_BLOCK_NAME, [sx(data), 0, 0, 0, 0, 0, 0, 0])?;
                let block_name = if name_v != 0 { name_v } else { sx(STR_EMPTY) };
                let tag_v = call_full(c, MEM_GET_BLOCK_TAG, [sx(data), 0, 0, 0, 0, 0, 0, 0])?;
                let flags = c.lhu(node.wrapping_add(BLK_FLAGS)) as u32;
                let comment = if tag_v != 0 { tag_v } else { sx(STR_EMPTY) };
                if flags & 0x4000 == 0 {
                    let size = c.lw(node.wrapping_add(BLK_SIZE));
                    crc = 0;
                    if size != 0 && flags & 0x8000 == 0 {
                        crc = call_full(c, EA_CRC16, [sx(data), size, 0xfbea, 0, 0, 0, 0, 0])?;
                    }
                    let valid = call_full(c, MEM_VALIDATE_BLOCK, [sx(node), 0, 0, 0, 0, 0, 0, 0])?;
                    let next_raw = c.lw(node.wrapping_add(BLK_NEXT));
                    let span = sx((next_raw as u32).wrapping_sub(node));
                    let flags2 = c.lhu(node.wrapping_add(BLK_FLAGS)) as u64;
                    let state = state_name(c, valid, BLOCK_STATE_TABLE);
                    let size2 = c.lw(node.wrapping_add(BLK_SIZE));
                    last = call_callback(
                        c,
                        cb,
                        [
                            fmt,
                            sx(STR_UNKNOWN),
                            block_name,
                            sx(data),
                            size2,
                            span,
                            flags2,
                            crc,
                        ],
                        Some((state as u32, comment as u32)),
                    )?;
                } else {
                    let size = c.lw(node.wrapping_add(BLK_SIZE));
                    if (size as i64) >= 17 && flags & 0x8000 == 0 {
                        let crc_ptr = sx(node.wrapping_add(0x18));
                        let crc_len = sx((size as u32).wrapping_sub(0x18));
                        crc = call_full(c, EA_CRC16, [crc_ptr, crc_len, 0xfbea, 0, 0, 0, 0, 0])?;
                    }
                    total = sx((total as u32).wrapping_add(size as u32));
                    let valid = call_full(c, MEM_VALIDATE_BLOCK, [sx(node), 0, 0, 0, 0, 0, 0, 0])?;
                    let next_raw = c.lw(node.wrapping_add(BLK_NEXT));
                    let span = sx((next_raw as u32).wrapping_sub(node));
                    let flags2 = c.lhu(node.wrapping_add(BLK_FLAGS)) as u64;
                    let state = state_name(c, valid, BLOCK_STATE_TABLE);
                    last = call_callback(
                        c,
                        cb,
                        [
                            fmt,
                            sx(STR_FREE),
                            sx(STR_DUMP_SPACE),
                            sx(data),
                            size,
                            span,
                            flags2,
                            crc,
                        ],
                        Some((state as u32, STR_EMPTY)),
                    )?;
                }
                last = call_callback(c, cb, [sx(STR_NL), 0, 0, 0, 0, 0, 0, 0], None)?;
                node = c.lw(node.wrapping_add(BLK_NEXT)) as u32;
                if node == 0 {
                    break;
                }
            }
        }
        last = call_callback(
            c,
            cb,
            [sx(STR_DUMP_TOTAL), total, total, 0, 0, 0, 0, 0],
            None,
        )?;
        last = call_callback(c, cb, [sx(STR_DUMP_DASH), 0, 0, 0, 0, 0, 0, 0], None)?;
        Ok(last)
    })
}

// --- MEM_ValidateBlock (0x002522b0). -----------------------------------------------------------

/// `int MEM_ValidateBlock(MEMBLOCK *blk)` (0x2522b0): check the block's tag and flags and record
/// a failure kind (2 sentinel, 3 end-marker, 4 unknown tag) at `gp - 0x27c`. Returns 1 when the
/// block is usable, else 0 (or the second free-link check's whole result).
pub fn mem_validate_block(c: &mut Cpu, blk: u64) -> R<u64> {
    let blk_low = blk as u32;
    with_frame(c, 0x20, |c, _frame| -> R<u64> {
        let gp = c.g[GP][0] as u32;
        let tag = c.lhu(blk_low) as u32;
        let flags = c.lhu(blk_low.wrapping_add(BLK_FLAGS)) as u32;
        if tag == SIG_SENTINEL {
            if flags & 0x8000 != 0 {
                return Ok(1);
            }
            c.sw(gp.wrapping_sub(GP_MEM_ERROR_CODE), 2);
            return Ok(0);
        }
        if tag == SIG_FREE {
            if flags & 0x4000 == 0 {
                return Ok(0);
            }
            let forward = c.lw(blk_low.wrapping_add(FREE_NEXT));
            let r1 = call_full(c, MEM_IS_VALID_BLOCK_LINK, [forward, 0, 0, 0, 0, 0, 0, 0])?;
            if r1 == 0 {
                return Ok(0);
            }
            let backward = c.lw(blk_low.wrapping_add(FREE_PREV));
            let r2 = call_full(c, MEM_IS_VALID_BLOCK_LINK, [backward, 0, 0, 0, 0, 0, 0, 0])?;
            return Ok(r2);
        }
        if tag == SIG_ALLOC {
            if flags & 0x2000 != 0 {
                let size = c.lw(blk_low.wrapping_add(BLK_SIZE));
                let at = (size as u32).wrapping_add(blk_low).wrapping_add(0x10);
                let b0 = c.lbu(at) as u32;
                let b1 = c.lbu(at.wrapping_add(1)) as u32;
                let b2 = c.lbu(at.wrapping_add(2)) as u32;
                let b3 = c.lbu(at.wrapping_add(3)) as u32;
                let marker = (b0 << 24) | (b1 << 16) | (b2 << 8) | b3;
                if marker != END_MARKER {
                    c.sw(gp.wrapping_sub(GP_MEM_ERROR_CODE), 3);
                    return Ok(0);
                }
            }
            return Ok(1);
        }
        c.sw(gp.wrapping_sub(GP_MEM_ERROR_CODE), 4);
        Ok(0)
    })
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_mem_heap_create(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let a0 = arg64(c, 0);
    let a1 = arg64(c, 1);
    let a2 = arg64(c, 2);
    let a3 = arg64(c, 3);
    let a4 = arg64(c, 4);
    let a5 = arg64(c, 5);
    let a6 = arg64(c, 6);
    let a7 = arg64(c, 7);
    let r = mem_heap_create(c, a0, a1, a2, a3, a4, a5, a6, a7);
    done(c, ra, r);
}

fn a_mem_heap_destroy(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let a0 = arg64(c, 0);
    let r = mem_heap_destroy(c, a0);
    done(c, ra, r);
}

fn a_mem_heap_free_all(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let a0 = arg64(c, 0);
    let r = mem_heap_free_all(c, a0);
    done(c, ra, r);
}

fn a_mem_find_block_by_name(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let a0 = arg64(c, 0);
    let r = mem_find_block_by_name(c, a0);
    done(c, ra, r);
}

fn a_mem_heap_add_region(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let a0 = arg64(c, 0);
    let a1 = arg64(c, 1);
    let a2 = arg64(c, 2);
    let r = mem_heap_add_region(c, a0, a1, a2);
    done(c, ra, r);
}

fn a_mem_print_heap(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let a0 = arg64(c, 0);
    let r = mem_print_heap(c, a0);
    done(c, ra, r);
}

fn a_mem_dump_default_heap(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = mem_dump_default_heap(c);
    done(c, ra, r);
}

fn a_mem_dump_heap_info(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let a0 = arg64(c, 0);
    let a1 = arg64(c, 1);
    let a2 = arg64(c, 2);
    let r = mem_dump_heap_info(c, a0, a1, a2);
    done(c, ra, r);
}

fn a_mem_validate_block(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let a0 = arg64(c, 0);
    let r = mem_validate_block(c, a0);
    done(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0025_1718, a_mem_heap_create, "MEM_HeapCreate"),
    (0x0025_1998, a_mem_heap_destroy, "MEM_HeapDestroy"),
    (0x0025_1a08, a_mem_heap_free_all, "MEM_HeapFreeAll"),
    (0x0025_1c38, a_mem_find_block_by_name, "MEM_FindBlockByName"),
    (0x0025_1d50, a_mem_heap_add_region, "MEM_HeapAddRegion"),
    (0x0025_1fc8, a_mem_print_heap, "MEM_PrintHeap"),
    (0x0025_1ff0, a_mem_dump_default_heap, "MEM_DumpDefaultHeap"),
    (0x0025_2010, a_mem_dump_heap_info, "MEM_DumpHeapInfo"),
    (0x0025_22b0, a_mem_validate_block, "MEM_ValidateBlock"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, GP, RA, SP, T0, T1, T2, T3, V0, V1};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n29/gates.tsv`, row
    /// `cubicspline_4`).
    const GATE: u32 = DATA + 0x4220;
    const MAGIC: u32 = 0x5e29_000e;

    /// Private fixture range: `DATA + 0x174_0000 .. DATA + 0x178_0000`.
    const PRIV: u32 = DATA + 0x0174_0000;
    const RESULT: u32 = PRIV;
    const CFG: u32 = PRIV + 0x100;
    const CFG_RET: u32 = CFG;
    const CFG_FREE_IDX: u32 = CFG + 0x008;
    const CFG_FREE_TABLE: u32 = CFG + 0x010;
    const CFG_CRC_IDX: u32 = CFG + 0x050;
    const CFG_CRC_TABLE: u32 = CFG + 0x058;
    const CFG_VAL_IDX: u32 = CFG + 0x098;
    const CFG_VAL_TABLE: u32 = CFG + 0x0a0;
    const CFG_LINK_IDX: u32 = CFG + 0x0e0;
    const CFG_LINK_TABLE: u32 = CFG + 0x0e8;
    const CFG_CB_COUNT: u32 = CFG + 0x128;
    const CFG_CB_TABLE: u32 = CFG + 0x130;
    const CFG_CB_JOURNAL: u32 = CFG + 0x180;

    const CLS: u32 = PRIV + 0x2000;
    const NAMES: u32 = PRIV + 0x2800;
    const LAST: u32 = PRIV + 0x3000;
    const HEAP: u32 = PRIV + 0x10000;
    const BLOCKS: u32 = PRIV + 0x1c000;

    const FAKE_NAME_OFF: u32 = 0x20;
    const FAKE_TAG_OFF: u32 = 0x28;

    fn put16(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
    }

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    fn put_cstr(c: &mut Cpu, a: u32, s: &[u8]) {
        for (i, b) in s.iter().enumerate() {
            c.bus.write8(a + i as u32, *b);
        }
        c.bus.write8(a + s.len() as u32, 0);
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

    fn set_table(c: &mut Cpu, base: u32, vals: &[u64]) {
        for (i, &v) in vals.iter().enumerate() {
            put64(c, base + 8 * i as u32, v);
        }
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        put32(c, GATE, MAGIC);
        put64(c, RESULT, 0);
        r
    }

    fn finish(c: &mut Cpu, ra: u32, v0: u64) {
        c.g[V0][0] = v0;
        c.pc = ra;
        for r in [A0, A1, A2, A3, T0, T1, T2, T3, V1] {
            c.g[r][0] = 0;
        }
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    fn fake_sprintf(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_sprintf),
                ssx3_ee::s15::f_00417828__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        finish(c, ra, 0);
    }

    fn fake_init_block_header(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_init_block_header),
                ssx3_ee::s06::f_002516d0__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        let a0 = c.g[A0][0] as u32;
        let a2 = c.g[A2][0];
        let t0 = c.g[T0][0];
        let t1 = c.g[T1][0];
        let t2 = c.g[T2][0];
        c.sw(a0.wrapping_add(0x0c), t1);
        c.sh(a0, 0x424d);
        c.sw(a0.wrapping_add(0x08), t2);
        c.sw(a0.wrapping_add(0x04), a2);
        c.sh(a0.wrapping_add(0x02), t0);
        let v = sx((a2 as u32).wrapping_add(0x10));
        finish(c, ra, v);
    }

    fn fake_mem_set(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_mem_set),
                ssx3_ee::s14::f_003e6448__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        let dst = c.g[A0][0] as u32;
        let val = c.g[A1][0] as u8;
        let n = (c.g[A2][0] as u32).min(0x100);
        for i in 0..n {
            c.bus.write8(dst.wrapping_add(i), val);
        }
        finish(c, ra, 0);
    }

    fn fake_strcpy(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_strcpy),
                ssx3_ee::s15::f_004166f4__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        let dst = c.g[A0][0] as u32;
        let src = c.g[A1][0] as u32;
        for i in 0..64u32 {
            let b = c.bus.read8(src.wrapping_add(i));
            c.bus.write8(dst.wrapping_add(i), b);
            if b == 0 {
                break;
            }
        }
        let v = sx(dst);
        finish(c, ra, v);
    }

    fn fake_mutex_init(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_mutex_init),
                ssx3_ee::s14::f_003e5698__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        finish(c, ra, 0);
    }

    fn fake_mutex_destroy(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_mutex_destroy),
                ssx3_ee::s14::f_003e56e0__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        finish(c, ra, 0);
    }

    fn fake_mem_free(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_mem_free),
                ssx3_ee::s06::f_002523a8__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        let n = c.bus.read32(CFG_FREE_IDX);
        c.bus.write32(CFG_FREE_IDX, n.wrapping_add(1));
        let v = c.bus.read64(CFG_FREE_TABLE + ((n & 7) << 3));
        finish(c, ra, v);
    }

    fn fake_get_block_name(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_get_block_name),
                ssx3_ee::s06::f_00252658__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        let a0 = c.g[A0][0] as u32;
        let v = c.bus.read64(a0.wrapping_add(FAKE_NAME_OFF));
        finish(c, ra, v);
    }

    fn fake_get_block_tag(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_get_block_tag),
                ssx3_ee::s06::f_00252660__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        let a0 = c.g[A0][0] as u32;
        let v = c.bus.read64(a0.wrapping_add(FAKE_TAG_OFF));
        finish(c, ra, v);
    }

    fn fake_strcasecmp(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_strcasecmp),
                ssx3_ee::s15::f_0041aa88__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        let p1 = c.g[A0][0] as u32;
        let p2 = c.g[A1][0] as u32;
        let mut res = 0u64;
        for i in 0..64u32 {
            let b1 = c.bus.read8(p1.wrapping_add(i));
            let b2 = c.bus.read8(p2.wrapping_add(i));
            if b1.to_ascii_lowercase() != b2.to_ascii_lowercase() {
                res = 1;
                break;
            }
            if b1 == 0 {
                break;
            }
        }
        finish(c, ra, res);
    }

    fn fake_crc16(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_crc16),
                ssx3_ee::s14::f_003e62d0__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        let n = c.bus.read32(CFG_CRC_IDX);
        c.bus.write32(CFG_CRC_IDX, n.wrapping_add(1));
        let v = c.bus.read64(CFG_CRC_TABLE + ((n & 7) << 3));
        finish(c, ra, v);
    }

    fn fake_is_valid_block_link(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_is_valid_block_link),
                ssx3_ee::s06::f_00252248__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        let n = c.bus.read32(CFG_LINK_IDX);
        c.bus.write32(CFG_LINK_IDX, n.wrapping_add(1));
        let v = c.bus.read64(CFG_LINK_TABLE + ((n & 7) << 3));
        finish(c, ra, v);
    }

    fn fake_validate_block(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_validate_block),
                ssx3_ee::s06::f_002522b0__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        let n = c.bus.read32(CFG_VAL_IDX);
        c.bus.write32(CFG_VAL_IDX, n.wrapping_add(1));
        let v = c.bus.read64(CFG_VAL_TABLE + ((n & 7) << 3));
        finish(c, ra, v);
    }

    fn fake_dump_heap_info(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_dump_heap_info),
                ssx3_ee::s06::f_00252010__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        let v = c.bus.read64(CFG_RET);
        finish(c, ra, v);
    }

    fn fake_print_heap(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_print_heap),
                ssx3_ee::s06::f_00251fc8__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        let v = c.bus.read64(CFG_RET);
        finish(c, ra, v);
    }

    fn fake_callback(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_callback),
                ssx3_ee::s06::f_00251f68__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        let n = c.bus.read32(CFG_CB_COUNT);
        c.bus.write32(CFG_CB_COUNT, n.wrapping_add(1));
        let a0 = c.g[A0][0];
        if a0 as u32 == STR_PRINT_ROW_FMT {
            let sp = c.g[SP][0] as u32;
            let s0 = c.bus.read32(sp) as u64;
            let s8 = c.bus.read32(sp.wrapping_add(8)) as u64;
            let base = CFG_CB_JOURNAL + (n & 15) * 0x50;
            put64(c, base, a0);
            put64(c, base + 0x08, c.g[A1][0]);
            put64(c, base + 0x10, c.g[A2][0]);
            put64(c, base + 0x18, c.g[A3][0]);
            put64(c, base + 0x20, c.g[T0][0]);
            put64(c, base + 0x28, c.g[T1][0]);
            put64(c, base + 0x30, c.g[T2][0]);
            put64(c, base + 0x38, c.g[T3][0]);
            put64(c, base + 0x40, s0);
            put64(c, base + 0x48, s8);
        }
        let v = c.bus.read64(CFG_CB_TABLE + ((n & 7) << 3));
        finish(c, ra, v);
    }

    fn arm() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            use std::ptr::addr_of_mut;
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_00417828),
                fake_sprintf,
                prev_cell(fake_sprintf),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_002516D0),
                fake_init_block_header,
                prev_cell(fake_init_block_header),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003E6448),
                fake_mem_set,
                prev_cell(fake_mem_set),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_004166F4),
                fake_strcpy,
                prev_cell(fake_strcpy),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003E5698),
                fake_mutex_init,
                prev_cell(fake_mutex_init),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003E56E0),
                fake_mutex_destroy,
                prev_cell(fake_mutex_destroy),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_002523A8),
                fake_mem_free,
                prev_cell(fake_mem_free),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_00252658),
                fake_get_block_name,
                prev_cell(fake_get_block_name),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_00252660),
                fake_get_block_tag,
                prev_cell(fake_get_block_tag),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_0041AA88),
                fake_strcasecmp,
                prev_cell(fake_strcasecmp),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003E62D0),
                fake_crc16,
                prev_cell(fake_crc16),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_00252248),
                fake_is_valid_block_link,
                prev_cell(fake_is_valid_block_link),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_002522B0),
                fake_validate_block,
                prev_cell(fake_validate_block),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_00252010),
                fake_dump_heap_info,
                prev_cell(fake_dump_heap_info),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_00251FC8),
                fake_print_heap,
                prev_cell(fake_print_heap),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_00251F68),
                fake_callback,
                prev_cell(fake_callback),
            );
        });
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

    // --- 1. MEM_HeapCreate. --------------------------------------------------------------------
    // Branches: header-size alignment that puts the free block above the class head (backward
    // free-list walk) or at/below it (forward walk); endMarker zero, low nonzero and 64-bit high
    // only; nameBlocks low stack slot zero/nonzero; lock zero/nonzero; id low-6-bit masking and
    // high flag bits; all three block header initialisations, both sprintf calls, class fill,
    // name copy and optional mutex init, with whole 64-bit call lanes. The walk back edges are
    // unreachable here: the class head links to itself just before the walk and the chosen
    // direction already puts the head on the exit side of the block.

    pair!(
        old_mem_heap_create,
        new_mem_heap_create,
        ssx3_ee::s06::f_00251718__generated,
        a_mem_heap_create
    );

    #[test]
    fn mem_heap_create_boundary() {
        arm();
        fakes::boundary(old_mem_heap_create, new_mem_heap_create, 96, &|c, seed| {
            let mut r = prepare(c, seed, 0x0025_1718);
            let at_head = seed % 2 == 0;
            let align = if at_head {
                16u32
            } else {
                [16u32, 32, 64, 128][(seed / 2 % 4) as usize]
            };
            let hdr = if at_head {
                0xffff_ffa0u32
            } else {
                [0x10u32, 0x30][(seed / 4 % 2) as usize]
            };
            let size = 0x4000u32;
            let mem = HEAP + (seed % 4) * 0x80;
            fill(c, &mut r, mem.wrapping_sub(0x100), (size + 0x300) / 4);
            let name = NAMES;
            let mut name_b = [b'H', b'e', b'a', b'p', b'0', b'0', b'0', b'0', 0];
            name_b[7] = b'0' + (seed % 10) as u8;
            put_cstr(c, name, &name_b[..8]);
            let id_low = (seed % 6) as u32 | ((seed / 6 % 2) as u32) * 0xc140;
            let id_high = if seed % 5 == 0 {
                0xdead_beef_0000_0000
            } else {
                0
            };
            let id_arg = id_low as u64 | id_high;
            let slot = MEM_HEAP_TABLE + ((id_low & 0x3f) << 2);
            put32(c, slot, 0xdead_beef);
            let end_marker = match seed % 4 {
                0 => 0u64,
                1 => 1u64,
                2 => 0x0000_0001_0000_0000u64,
                _ => 0x0f0fu64,
            };
            let name_blocks = (seed / 8 % 2) as u32;
            let lock = (seed / 16 % 2) as u32;
            let sp = c.g[SP][0] as u32;
            put32(c, sp, name_blocks);
            put32(c, sp.wrapping_add(8), lock);
            c.g[A0][0] = id_arg;
            c.g[A1][0] = name as u64;
            c.g[A2][0] = mem as u64;
            c.g[A3][0] = size as u64;
            c.g[T0][0] = 0x40;
            c.g[T1][0] = align as u64;
            c.g[T2][0] = hdr as u64;
            c.g[T3][0] = end_marker;
        });
    }

    // --- 2. MEM_HeapDestroy. -------------------------------------------------------------------
    // Branches: empty class-table slot (returns 0, no call); registered unlocked class (fill,
    // clear slot, returns 1); registered locked class (mutex destroy, fill, clear slot, returns
    // 1); id low-6-bit masking and high bits in the class pointer.

    pair!(
        old_mem_heap_destroy,
        new_mem_heap_destroy,
        ssx3_ee::s06::f_00251998__generated,
        a_mem_heap_destroy
    );

    #[test]
    fn mem_heap_destroy_boundary() {
        arm();
        fakes::boundary(
            old_mem_heap_destroy,
            new_mem_heap_destroy,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0025_1998);
                let id = (seed % 4) as u32 | ((seed / 4 % 2) as u32) * 0x40;
                let slot = MEM_HEAP_TABLE + ((id & 0x3f) << 2);
                match seed % 3 {
                    0 => put32(c, slot, 0),
                    shape => {
                        let cls = CLS + (seed % 4) * 0x80;
                        put32(c, slot, cls);
                        fill(c, &mut r, cls, 0x50 / 4);
                        put32(c, cls + CLS_HASMUTEX, if shape == 2 { 1 } else { 0 });
                        put32(c, cls + CLS_MUTEX, PRIV + 0x3000);
                    }
                }
                c.g[A0][0] = high_bits(&mut r, seed) | id as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- 3. MEM_HeapFreeAll. -------------------------------------------------------------------
    // Branches: empty slot / empty list (returns 1); skipped free/sentinel blocks; allocated
    // block calls MEM_Free and continues on any full 64-bit nonzero (including high-word-only),
    // stops on zero, and returns the whole 64-bit result of the last free (or 1 when none);

    pair!(
        old_mem_heap_free_all,
        new_mem_heap_free_all,
        ssx3_ee::s06::f_00251a08__generated,
        a_mem_heap_free_all
    );

    #[test]
    fn mem_heap_free_all_boundary() {
        arm();
        fakes::boundary(
            old_mem_heap_free_all,
            new_mem_heap_free_all,
            72,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0025_1a08);
                let id = (seed % 4) as u32 | ((seed / 4 % 2) as u32) * 0x40;
                let slot = MEM_HEAP_TABLE + ((id & 0x3f) << 2);
                put32(c, CFG_FREE_IDX, 0);
                let shape = seed % 6;
                if shape == 0 {
                    put32(c, slot, 0);
                    put32(c, 8, 0);
                } else {
                    let cls = CLS + (seed % 4) * 0x80;
                    put32(c, slot, cls);
                    let b1 = BLOCKS + (seed / 6 % 4) * 0x200;
                    let b2 = b1 + 0x40;
                    let b3 = b1 + 0x80;
                    fill(c, &mut r, b1, 0x100 / 4);
                    if shape == 1 {
                        put32(c, cls + CLS_BOTTOM, 0);
                    } else if shape == 2 {
                        put32(c, cls + CLS_BOTTOM, b1);
                        put16(c, b1 + BLK_FLAGS, 0x4000);
                        put32(c, b1 + BLK_NEXT, b2);
                        put16(c, b2 + BLK_FLAGS, 0x8000);
                        put32(c, b2 + BLK_NEXT, b3);
                        put16(c, b3 + BLK_FLAGS, 0x0001);
                        put32(c, b3 + BLK_NEXT, 0);
                        set_table(
                            c,
                            CFG_FREE_TABLE,
                            &[0x1111_2222_3333_4444, 0, 0, 0, 0, 0, 0, 0],
                        );
                    } else if shape == 3 {
                        put32(c, cls + CLS_BOTTOM, b1);
                        put16(c, b1 + BLK_FLAGS, 0);
                        put32(c, b1 + BLK_NEXT, b2);
                        put16(c, b2 + BLK_FLAGS, 0);
                        put32(c, b2 + BLK_NEXT, 0);
                        set_table(
                            c,
                            CFG_FREE_TABLE,
                            &[0x2222_3333_4444_5555, 0, 0, 0, 0, 0, 0, 0],
                        );
                    } else if shape == 4 {
                        put32(c, cls + CLS_BOTTOM, b1);
                        put16(c, b1 + BLK_FLAGS, 0);
                        put32(c, b1 + BLK_NEXT, b2);
                        put16(c, b2 + BLK_FLAGS, 0);
                        put32(c, b2 + BLK_NEXT, 0);
                        set_table(
                            c,
                            CFG_FREE_TABLE,
                            &[0xdead_beef_0000_0000, 0, 0, 0, 0, 0, 0, 0],
                        );
                    } else {
                        put32(c, cls + CLS_BOTTOM, b1);
                        put16(c, b1 + BLK_FLAGS, 0);
                        put32(c, b1 + BLK_NEXT, b2);
                        put16(c, b2 + BLK_FLAGS, 0x4000);
                        put32(c, b2 + BLK_NEXT, b3);
                        put16(c, b3 + BLK_FLAGS, 0);
                        put32(c, b3 + BLK_NEXT, 0);
                        set_table(
                            c,
                            CFG_FREE_TABLE,
                            &[
                                0x0000_0001_0000_0001,
                                0x8000_0000_0000_0000,
                                0,
                                0,
                                0,
                                0,
                                0,
                                0,
                            ],
                        );
                    }
                }
                c.g[A0][0] = high_bits(&mut r, seed) | id as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- 4. MEM_FindBlockByName. ---------------------------------------------------------------
    // Branches: all table slots empty (scans 64, returns 0); class with null bottom block (one
    // do-while lookup on 0x10); unnamed blocks; named non-matching blocks; matching block
    // (case-insensitive, returns its data pointer); match in a later class; whole 64-bit name
    // pointer forwarding.

    pair!(
        old_mem_find_block_by_name,
        new_mem_find_block_by_name,
        ssx3_ee::s06::f_00251c38__generated,
        a_mem_find_block_by_name
    );

    #[test]
    fn mem_find_block_by_name_boundary() {
        arm();
        fakes::boundary(
            old_mem_find_block_by_name,
            new_mem_find_block_by_name,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0025_1c38);
                let want = NAMES;
                let other = NAMES + 0x40;
                let same = NAMES + 0x80;
                put_cstr(c, want, b"Rider");
                put_cstr(c, other, b"Riders");
                put_cstr(c, same, b"RIDER");
                let shape = seed % 8;
                let write_chain = |c: &mut Cpu, slot: u32, names: &[u32]| {
                    let cls = CLS + slot * 0x80;
                    let base = BLOCKS + slot * 0x400;
                    put32(c, MEM_HEAP_TABLE + slot * 4, cls);
                    put32(c, cls + CLS_BOTTOM, base);
                    for (i, &nm) in names.iter().enumerate() {
                        let node = base + i as u32 * 0x80;
                        let next = if i + 1 == names.len() { 0 } else { node + 0x80 };
                        put32(c, node + BLK_NEXT, next);
                        put64(c, node + 0x10 + FAKE_NAME_OFF, nm as u64);
                    }
                };
                match shape {
                    0 => {}
                    1 => {
                        let cls = CLS;
                        put32(c, MEM_HEAP_TABLE, cls);
                        put32(c, cls + CLS_BOTTOM, 0);
                        put64(c, 0x30, 0);
                        put32(c, 8, 0);
                    }
                    2 => write_chain(c, (seed / 8 % 3) as u32, &[0, 0, 0]),
                    3 => write_chain(c, 1, &[other, other, other]),
                    4 => write_chain(c, 1, &[other, same, other]),
                    5 => write_chain(c, 2, &[0, other, same]),
                    6 => {
                        write_chain(c, 0, &[other, other, 0]);
                        write_chain(c, 1, &[other, same, 0]);
                    }
                    _ => {
                        let cls = CLS;
                        put32(c, MEM_HEAP_TABLE, cls);
                        put32(c, cls + CLS_BOTTOM, 0);
                        put64(c, 0x30, 0);
                        put32(c, 8, 0);
                        write_chain(c, 1, &[other, same]);
                    }
                }
                c.g[A0][0] = high_bits(&mut r, seed) | want as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- 5. MEM_HeapAddRegion. -----------------------------------------------------------------
    // Branches: free-list midpoint above the new block (forward walk, immediate or one step) and
    // below it (backward walk, immediate or one step); several alignments/infosize/flags/id
    // values; link/free/top block re-initialisation, both sprintf calls, top pointer update and
    // full 64-bit call lanes.

    pair!(
        old_mem_heap_add_region,
        new_mem_heap_add_region,
        ssx3_ee::s06::f_00251d50__generated,
        a_mem_heap_add_region
    );

    #[test]
    fn mem_heap_add_region_boundary() {
        arm();
        fakes::boundary(
            old_mem_heap_add_region,
            new_mem_heap_add_region,
            96,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0025_1d50);
                let align = [0x10u32, 0x20, 0x40, 0x10][(seed / 4 % 4) as usize];
                let ovh = [0x10u32, 0x20][(seed / 2 % 2) as usize];
                let size = 0x4000u32;
                let mem = HEAP + (seed % 4) * 0x80;
                fill(c, &mut r, mem.wrapping_sub(0x100), (size + 0x400) / 4);
                let cls = CLS;
                fill(c, &mut r, cls, 0x50 / 4);
                let low1 = PRIV + 0x4000;
                let prev_hi = PRIV + 0x1a000;
                let node_hi = PRIV + 0x18000;
                let forward = (seed / 8 % 2) == 0;
                let immediate = (seed / 16 % 2) == 0;
                let flags = ((seed as u32).wrapping_mul(0x9e37) & 0x7fff) | 0x8000;
                let id_low = (seed % 4) as u32 | ((seed / 12 % 2) as u32) * 0xc0;
                let slot = MEM_HEAP_TABLE + ((id_low & 0x3f) << 2);
                put32(c, slot, cls);
                put32(c, cls + CLS_BOTTOM, PRIV + 0x2200);
                put32(c, cls + CLS_TOP, LAST);
                put32(c, cls + CLS_ALIGN, align);
                put32(c, cls + CLS_INFOSIZE, ovh);
                put32(c, cls + CLS_FLAGS, flags);
                if forward {
                    // midpoint >= blk: forward walk, immediate or one back-edge step.
                    put32(
                        c,
                        cls + CLS_NEXTFREE,
                        if immediate { node_hi } else { low1 },
                    );
                    put32(c, cls + CLS_PREVFREE, PRIV + 0x3a000);
                    put32(c, low1 + FREE_NEXT, node_hi);
                    put32(c, low1 + FREE_PREV, prev_hi);
                    put32(c, node_hi + FREE_PREV, prev_hi);
                    put32(c, node_hi + FREE_NEXT, PRIV + 0x5000);
                } else {
                    // midpoint < blk: backward walk, immediate or one back-edge step.
                    let low2 = PRIV + 0x4800;
                    let next_lo = PRIV + 0x6000;
                    put32(c, cls + CLS_NEXTFREE, low1);
                    put32(
                        c,
                        cls + CLS_PREVFREE,
                        if immediate { low2 } else { node_hi },
                    );
                    put32(c, node_hi + FREE_PREV, low2);
                    put32(c, node_hi + FREE_NEXT, next_lo);
                    put32(c, low2 + FREE_NEXT, next_lo);
                    put32(c, low2 + FREE_PREV, prev_hi);
                }
                fill(c, &mut r, LAST, 0x10 / 4);
                put32(c, LAST + BLK_PREV, PRIV + 0x3100);
                let id_arg = high_bits(&mut r, seed) | id_low as u64;
                let mem_arg = high_bits(&mut r, seed) | mem as u64;
                c.g[A0][0] = id_arg;
                c.g[A1][0] = mem_arg;
                c.g[A2][0] = size as u64;
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- 6. MEM_PrintHeap. ---------------------------------------------------------------------
    // Straight line: MEM_DumpHeapInfo(heap, 0x4800a8, 0x251f68); whole 64-bit heap pointer and
    // whole 64-bit returned callback result (via the fake callee).

    pair!(
        old_mem_print_heap,
        new_mem_print_heap,
        ssx3_ee::s06::f_00251fc8__generated,
        a_mem_print_heap
    );

    #[test]
    fn mem_print_heap_boundary() {
        arm();
        fakes::boundary(old_mem_print_heap, new_mem_print_heap, 48, &|c, seed| {
            let mut r = prepare(c, seed, 0x0025_1fc8);
            put64(c, CFG_RET, full64(&mut r));
            let heap = PRIV + 0x2000 + (seed % 4) * 0x40;
            c.g[A0][0] = high_bits(&mut r, seed) | heap as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- 7. MEM_DumpDefaultHeap. ---------------------------------------------------------------
    // Straight line: MEM_PrintHeap(*(gp - 0x278)); nonzero/zero heap pointer, incoming stale
    // argument lanes, and the whole 64-bit result returned through the fake printer.

    pair!(
        old_mem_dump_default_heap,
        new_mem_dump_default_heap,
        ssx3_ee::s06::f_00251ff0__generated,
        a_mem_dump_default_heap
    );

    #[test]
    fn mem_dump_default_heap_boundary() {
        arm();
        fakes::boundary(
            old_mem_dump_default_heap,
            new_mem_dump_default_heap,
            40,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0025_1ff0);
                put64(c, CFG_RET, full64(&mut r));
                let gp = c.g[GP][0] as u32;
                let heap = PRIV + 0x2000 + (seed % 4) * 0x40;
                put32(c, gp.wrapping_sub(GP_DEFAULT_HEAP), heap);
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- 8. MEM_DumpHeapInfo. ------------------------------------------------------------------
    // Branches: missing class (not-initialized callback and return); class with no blocks
    // (totals); free blocks with CRC updated/skipped for tiny size and top-sentinel flag (CRC
    // persists); allocated blocks with zero size, top flag, and CRC updated (CRC resets); both
    // callback row formats with all eight register arguments and both stack varargs; block-state
    // name lookup with full 64-bit validate results; multi-block chains and last-callback return.

    pair!(
        old_mem_dump_heap_info,
        new_mem_dump_heap_info,
        ssx3_ee::s06::f_00252010__generated,
        a_mem_dump_heap_info
    );

    #[test]
    fn mem_dump_heap_info_boundary() {
        arm();
        fakes::boundary(
            old_mem_dump_heap_info,
            new_mem_dump_heap_info,
            80,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0025_2010);
                put32(c, CFG_CB_COUNT, 0);
                put32(c, CFG_CRC_IDX, 0);
                put32(c, CFG_VAL_IDX, 0);
                for i in 0..0x140u32 {
                    put32(c, CFG_CB_JOURNAL + i * 4, 0);
                }
                set_table(
                    c,
                    CFG_CB_TABLE,
                    &[
                        0x1111_1111_1111_1111,
                        0x0000_0000_8000_0001,
                        0xdead_beef_0000_0002,
                        0xffff_ffff_ffff_fffe,
                        0x0000_0001_0000_0003,
                        0x7777_8888_9999_aaaa,
                        0x0000_0000_0000_0004,
                        0x8000_0000_0000_0005,
                    ],
                );
                set_table(
                    c,
                    CFG_CRC_TABLE,
                    &[
                        0x0000_0000_0000_00a1,
                        0xdead_beef_0000_00b2,
                        0xffff_ffff_0000_00c3,
                        0x0000_0001_0000_00d4,
                        0x0000_0000_0000_00e5,
                        0x0000_0000_0000_00f6,
                        0x0000_0000_0000_0107,
                        0x0000_0000_0000_0118,
                    ],
                );
                set_table(
                    c,
                    CFG_VAL_TABLE,
                    &[
                        1,
                        0,
                        0xdead_beef_0000_0001,
                        0xffff_ffff_0000_0000,
                        0,
                        1,
                        0,
                        1,
                    ],
                );
                put32(c, BLOCK_STATE_TABLE, PRIV + 0x3000);
                put32(c, BLOCK_STATE_TABLE + 4, PRIV + 0x3010);
                let shape = seed % 5;
                let id = (seed / 5 % 4) as u32;
                let cls = CLS + id * 0x80;
                let slot = MEM_HEAP_TABLE + (id << 2);
                if shape != 0 {
                    if shape == 1 {
                        put32(c, slot, cls);
                        put32(c, cls + CLS_BOTTOM, 0);
                    } else {
                        let base = BLOCKS + (seed / 20 % 4) * 0x400;
                        let b2 = [(0x4000u16, 0x24u32), (0x4000, 0x10), (0x0000, 0x20)];
                        let b3 = [
                            (0xc000u16, 0x30u32),
                            (0x8000, 0x18),
                            (0x0000, 0x00),
                            (0x4000, 0x20),
                        ];
                        let b4 = [(0x4000u16, 0x30u32), (0xc000, 0x20), (0x0000, 0x20)];
                        let blocks: &[(u16, u32)] = match shape {
                            2 => &b2[..],
                            3 => &b3[..],
                            _ => &b4[..],
                        };
                        put32(c, slot, cls);
                        fill(c, &mut r, cls, 0x50 / 4);
                        put32(c, cls + CLS_BOTTOM, base);
                        for (i, &(flags, size)) in blocks.iter().enumerate() {
                            let node = base + i as u32 * 0x80;
                            fill(c, &mut r, node, 0x20);
                            put64(c, node + 0x10 + FAKE_NAME_OFF, 0);
                            put64(c, node + 0x10 + FAKE_TAG_OFF, 0);
                            let next = if i + 1 == blocks.len() {
                                0
                            } else {
                                node + 0x80
                            };
                            put16(c, node, 0x4246);
                            put16(c, node + BLK_FLAGS, flags);
                            put32(c, node + BLK_SIZE, size);
                            put32(c, node + BLK_NEXT, next);
                            if i % 2 == 0 {
                                put64(
                                    c,
                                    node + 0x10 + FAKE_NAME_OFF,
                                    (PRIV + 0x3100 + i as u32 * 0x10) as u64,
                                );
                            }
                            if i % 3 != 0 {
                                put64(
                                    c,
                                    node + 0x10 + FAKE_TAG_OFF,
                                    (PRIV + 0x3200 + i as u32 * 0x10) as u64,
                                );
                            }
                        }
                    }
                }
                let fmt_high = if seed % 3 == 0 {
                    high_bits(&mut r, seed)
                } else {
                    0
                };
                let cb_high = if seed % 5 == 0 {
                    high_bits(&mut r, seed)
                } else {
                    0
                };
                let cb_arg = (MEM_DEBUG_PRINTF as u64) | cb_high;
                c.g[A0][0] = high_bits(&mut r, seed) | ((id | (shape * 0x40)) as u64);
                c.g[A1][0] = fmt_high | STR_PRINT_ROW_FMT as u64;
                c.g[A2][0] = cb_arg;
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- 9. MEM_ValidateBlock. -----------------------------------------------------------------
    // Branches: sentinel with/without 0x8000 (error 2); free tag without 0x4000 (returns 0, no
    // error write); free tag with 0x4000 and first/second link failing or returning full 64-bit
    // values (including high-word-only nonzero); allocated tag without 0x2000, with matching
    // "BEND" trailer, and with a mismatched trailer (error 3); unknown tag (error 4).

    pair!(
        old_mem_validate_block,
        new_mem_validate_block,
        ssx3_ee::s06::f_002522b0__generated,
        a_mem_validate_block
    );

    #[test]
    fn mem_validate_block_boundary() {
        arm();
        fakes::boundary(
            old_mem_validate_block,
            new_mem_validate_block,
            96,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0025_22b0);
                let gp = c.g[GP][0] as u32;
                put32(c, gp.wrapping_sub(GP_MEM_ERROR_CODE), 0xdead_beef);
                put32(c, CFG_LINK_IDX, 0);
                let blk = PRIV + 0x2800 + (seed % 8) * 0x40;
                fill(c, &mut r, blk, 0x100 / 4);
                let shape = seed % 12;
                let tag: u16 = match shape {
                    0 | 1 => 0x4253,
                    2..=5 | 11 => 0x4246,
                    6 | 7 | 8 => 0x424d,
                    9 => 0x0000,
                    _ => 0x4242,
                };
                let flags: u16 = match shape {
                    0 => 0xc001,
                    1 => 0x0001,
                    2 => 0x0001,
                    3 | 4 | 5 | 11 => 0x4001,
                    6 => 0x0001,
                    7 | 8 => 0x2001,
                    _ => 0x0001,
                };
                put32(c, blk + BLK_SIZE, 0x40);
                put32(c, blk + FREE_NEXT, PRIV + 0x3800);
                put32(c, blk + FREE_PREV, PRIV + 0x3810);
                let marker = blk + 0x40 + 0x10;
                put16(c, blk, tag);
                put16(c, blk + BLK_FLAGS, flags);
                if tag == 0x424d {
                    let bytes = if shape == 8 {
                        [b'B', b'E', b'N', b'X']
                    } else {
                        [b'B', b'E', b'N', b'D']
                    };
                    for (i, &b) in bytes.iter().enumerate() {
                        c.bus.write8(marker + i as u32, b);
                    }
                }
                match shape {
                    3 => set_table(c, CFG_LINK_TABLE, &[0, 0, 0, 0, 0, 0, 0, 0]),
                    4 => set_table(
                        c,
                        CFG_LINK_TABLE,
                        &[0xdead_beef_0000_0000, 1, 0, 0, 0, 0, 0, 0],
                    ),
                    5 => set_table(
                        c,
                        CFG_LINK_TABLE,
                        &[1, 0x8000_0000_0000_0007, 0, 0, 0, 0, 0, 0],
                    ),
                    11 => set_table(c, CFG_LINK_TABLE, &[1, 0, 0, 0, 0, 0, 0, 0]),
                    _ => set_table(c, CFG_LINK_TABLE, &[0; 8]),
                }
                c.g[A0][0] = high_bits(&mut r, seed) | blk as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }
}
