//! `lobbyutil` (dirtysock): lobby lists and hash tables, native (`docs/plans/single-loop.md`,
//! cluster n21, list `list-n21-dirtysock-lobbyutil-1`).
//!
//! The lobby `List` and `Hash` headers, their heap chunks, entry arrays and entry records stay
//! in guest RAM at their addresses and layouts, accessed through the named offsets below. Calls
//! to every other function (same-unit ones included) stay `gcall`/`call_full` by address so the
//! call logs match the old bodies'. The list partition's hidden entries are temporarily copied
//! into the second half of the list's index allocation (immediately after the `entry_count`
//! pointers) and copied back, as the old body does.
//!
//! No function of this list has private guest-stack scratch written by a legacy callee and read
//! back (Rule 4): the only stack use is the old frame's register saves, which the typed bodies do
//! not need. Floats: none. Not reproduced on purpose: cycle charges, stack frames and saved
//! registers, event delivery back edges (the native bodies keep the checks; native code charges
//! no cycles, so the 60 Hz fixtures never make an event due), stale argument registers for callees
//! that ignore them. Kernel services: none.

use crate::abi::{arg, arg64, set_ret};
use crate::call::{call_ptr, gcall, Unwound, JOB_RA};
use crate::events::{deliver_event_here, event_due};
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const LOBBY_MEM_ALLOC: u32 = 0x0025_91e8;
const LOBBY_MEM_FREE: u32 = 0x0025_9210;
const MEMSET: u32 = 0x0041_6210;
const MEMCPY: u32 = 0x0041_605c;
const LOBBY_LIST_GROW: u32 = 0x003e_e028;
const LOBBY_HASH_STRING: u32 = 0x003e_ea48;
const LOBBY_HASH_GROW_POOL: u32 = 0x003e_e900;
const LOBBY_MERGE_SORT: u32 = 0x003e_f210;
const LIST_COMPARE_THUNK: u32 = 0x003e_e1b0;

// --- List header and entry layout. -------------------------------------------------------------

const LIST_INITIAL_SIZE: u32 = 0x00;
const LIST_GROW_PERCENT: u32 = 0x04;
const LIST_SORT_DIRTY: u32 = 0x08;
const LIST_NOTIFY_DIRTY: u32 = 0x0c;
const LIST_FREE_COUNT: u32 = 0x10;
const LIST_VISIBLE_COUNT: u32 = 0x14;
const LIST_ENTRY_COUNT: u32 = 0x18;
const LIST_FILTER_ARG1: u32 = 0x1c;
const LIST_FILTER_ARG0: u32 = 0x20;
const LIST_FILTER: u32 = 0x24;
const LIST_SORT_ARG1: u32 = 0x28;
const LIST_SORT_ARG0: u32 = 0x2c;
const LIST_COMPARE: u32 = 0x30;
const LIST_HASH: u32 = 0x34;
const LIST_FREE_HEAD: u32 = 0x38;
const LIST_CHUNKS: u32 = 0x3c;
const LIST_ENTRIES: u32 = 0x40;
const LIST_HEADER_BYTES: u32 = 0x44;
const LIST_ENTRY_BYTES: u32 = 4;

// --- Hash table and entry layout. --------------------------------------------------------------

const HASH_ENTRY_COUNT: u32 = 0x00;
const HASH_POP_BUCKET: u32 = 0x04;
const HASH_BUCKET_COUNT: u32 = 0x10;
const HASH_BUCKETS: u32 = 0x14;
const HASH_POOL_BLOCKS: u32 = 0x18;
const HASH_FREE_HEAD: u32 = 0x1c;
const HASH_COMPARE: u32 = 0x20;
const HASH_HEADER_BYTES: u32 = 0x24;
#[cfg(all(test, feature = "ee-reference"))]
const HASH_ENTRY_NEXT: u32 = 0x00;
const HASH_ENTRY_VALUE: u32 = 0x04;
const HASH_ENTRY_KEY: u32 = 0x08;
const HASH_ENTRY_BYTES: u32 = 12;
#[cfg(all(test, feature = "ee-reference"))]
const HASH_STR_CMP_NO_CASE: u32 = 0x003e_eab8;
const HASH_STRING_MULTIPLIER: i32 = 131;
const HASH_STRING_CASE_MASK: u32 = 0x5f;
const HASH_STRING_NONNEGATIVE: u32 = 0x7fff_ffff;
const HASH_GROW_BASE: u32 = 10;
const HASH_MIN_BUCKETS: u64 = 16;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

#[inline]
fn sx64(v: u32) -> u64 {
    sx(v)
}

/// Call `f` with all eight whole 64-bit register arguments and return the full `v0`.
fn call_full(c: &mut Cpu, f: u32, regs: [u64; 8]) -> R<u64> {
    for (i, v) in regs.into_iter().enumerate() {
        c.g[A0 + i][0] = v;
    }
    call_ptr(c, f, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// `gcall` returning the full `v0` the callee left.
fn call_v(c: &mut Cpu, f: u32, args: &[u32]) -> R<u64> {
    gcall(c, f, args)?;
    Ok(c.g[V0][0])
}

/// The 32-bit signed division pairs `Cpu::div` leaves in LO/HI.
fn sdiv_parts(n: i32, d: i32) -> (i32, i32) {
    if d == 0 {
        (if n < 0 { 1 } else { -1 }, n)
    } else if n == i32::MIN && d == -1 {
        (i32::MIN, 0)
    } else {
        (n / d, n % d)
    }
}

fn sdiv_q(n: i32, d: i32) -> i32 {
    sdiv_parts(n, d).0
}

fn sdiv_rem(n: i32, d: i32) -> i32 {
    sdiv_parts(n, d).1
}

// --- Lists. ------------------------------------------------------------------------------------

/// `void Lobby_ListGrow(List* list)` (0x3ee028): allocate a new chunk of entries, link its
/// slots into the free list, grow the index array, copying and freeing the old one; returns the
/// number of new free entries (or 0 when the chunk allocation fails).
pub fn lobby_list_grow(c: &mut Cpu, list: u32) -> R<u32> {
    let grow_percent = rd32(c, list.wrapping_add(LIST_GROW_PERCENT));
    let mut s1: u32;
    if (grow_percent as i32) > 0 {
        let initial = rd32(c, list.wrapping_add(LIST_INITIAL_SIZE));
        let entry_count = rd32(c, list.wrapping_add(LIST_ENTRY_COUNT));
        let product = (entry_count as i32).wrapping_mul(100) as u32;
        let quotient = sdiv_q(product as i32, grow_percent as i32) as u32;
        if initial != 0 {
            let sum = initial.wrapping_add(quotient);
            let sign = sum >> 31;
            let adjusted = sum.wrapping_add(sign);
            s1 = ((adjusted as i32) >> 1) as u32;
        } else {
            s1 = quotient;
        }
    } else {
        let initial = rd32(c, list.wrapping_add(LIST_INITIAL_SIZE));
        s1 = if (initial as i32) > 0 { initial } else { 1 };
    }
    if !(1i64 < (s1 as i32 as i64)) {
        s1 = 2;
    }
    s1 = s1.wrapping_add(2);
    let chunk_bytes = s1.wrapping_shl(2);
    let chunk_full = call_v(c, LOBBY_MEM_ALLOC, &[chunk_bytes])?;
    if chunk_full == 0 {
        return Ok(0);
    }
    let chunk = chunk_full as u32;
    call_full(c, MEMSET, [chunk_full, 0, sx64(chunk_bytes), 0, 0, 0, 0, 0])?;
    let old_head = rd32(c, list.wrapping_add(LIST_CHUNKS));
    let chunk_end = chunk_bytes.wrapping_add(chunk);
    wr32(c, chunk, old_head);
    wr32(c, chunk_end.wrapping_sub(4), 0xffff_ffff);
    wr32(c, list.wrapping_add(LIST_CHUNKS), chunk);
    let first_next = rd32(c, chunk.wrapping_add(4));
    let mut free_linked: u32 = 1;
    if first_next == 0 {
        let mut at = chunk.wrapping_add(4);
        loop {
            let free_head = rd32(c, list.wrapping_add(LIST_FREE_HEAD));
            wr32(c, at, free_head);
            wr32(c, list.wrapping_add(LIST_FREE_HEAD), at);
            at = at.wrapping_add(4);
            let next = rd32(c, at);
            free_linked = free_linked.wrapping_add(1);
            if next != 0 {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, 0x003e_e128);
            }
        }
    }
    let free_count = rd32(c, list.wrapping_add(LIST_FREE_COUNT));
    let entry_count = rd32(c, list.wrapping_add(LIST_ENTRY_COUNT));
    let free_new = free_count.wrapping_sub(1).wrapping_add(free_linked);
    let entries_bytes = entry_count.wrapping_add(free_new).wrapping_shl(3);
    wr32(c, list.wrapping_add(LIST_FREE_COUNT), free_new);
    let new_entries_full = call_v(c, LOBBY_MEM_ALLOC, &[entries_bytes])?;
    let new_entries = new_entries_full as u32;
    let old_entries = rd32(c, list.wrapping_add(LIST_ENTRIES));
    if old_entries != 0 {
        let copy_bytes = rd32(c, list.wrapping_add(LIST_ENTRY_COUNT)).wrapping_shl(2);
        call_full(
            c,
            MEMCPY,
            [
                new_entries_full,
                sx64(old_entries),
                sx64(copy_bytes),
                0,
                0,
                0,
                0,
                0,
            ],
        )?;
        let old_ptr = rd32(c, list.wrapping_add(LIST_ENTRIES));
        call_full(c, LOBBY_MEM_FREE, [sx64(old_ptr), 0, 0, 0, 0, 0, 0, 0])?;
    }
    wr32(c, list.wrapping_add(LIST_ENTRIES), new_entries);
    Ok(free_linked.wrapping_sub(1))
}

/// `int Lobby_ListCompareThunk(List* list, void* a, void* b)` (0x3ee1b0): pass the two entry
/// data values and the stored sort arguments to the list's comparator and return its full `v0`.
pub fn lobby_list_compare_thunk(c: &mut Cpu, list: u32, a1: u32, a2: u32) -> R<u64> {
    let v0 = rd32(c, a2);
    let v1 = rd32(c, a1);
    let a3 = rd32(c, v0);
    let arg1 = rd32(c, list.wrapping_add(LIST_SORT_ARG1));
    let comparator = rd32(c, list.wrapping_add(LIST_COMPARE));
    let a2_arg = rd32(c, v1);
    let a0_arg = rd32(c, list.wrapping_add(LIST_SORT_ARG0));
    gcall(c, comparator, [a0_arg, arg1, a2_arg, a3])?;
    Ok(c.g[V0][0])
}

/// `List* Lobby_ListCreate(int a0, int a1, int a2)` (0x3ee1e8): allocate and clear a list header,
/// seed its first chunk through `Lobby_ListGrow`, then store the two caller arguments.
pub fn lobby_list_create(c: &mut Cpu, a0: u32, a1: u32, a2: u32) -> R<u64> {
    let obj_full = call_v(c, LOBBY_MEM_ALLOC, &[LIST_HEADER_BYTES])?;
    let obj = obj_full as u32;
    call_full(
        c,
        MEMSET,
        [obj_full, 0, sx64(LIST_HEADER_BYTES), 0, 0, 0, 0, 0],
    )?;
    wr32(c, obj, a0);
    call_full(c, LOBBY_LIST_GROW, [obj_full, 0, 0, 0, 0, 0, 0, 0])?;
    wr32(c, obj, a1);
    wr32(c, obj.wrapping_add(LIST_GROW_PERCENT), a2);
    Ok(obj_full)
}

/// `void Lobby_ListDestroy(List* list)` (0x3ee260): free every chunk, the index array and the
/// header.
pub fn lobby_list_destroy(c: &mut Cpu, list: u32) -> R<()> {
    let mut chunks = rd32(c, list.wrapping_add(LIST_CHUNKS));
    if chunks != 0 {
        loop {
            let next = rd32(c, chunks);
            wr32(c, list.wrapping_add(LIST_CHUNKS), next);
            gcall(c, LOBBY_MEM_FREE, [chunks])?;
            let current = rd32(c, list.wrapping_add(LIST_CHUNKS));
            if current == 0 {
                break;
            }
            chunks = current;
            if event_due(c) {
                deliver_event_here(c, 0x003e_e280);
            }
        }
    }
    let entries = rd32(c, list.wrapping_add(LIST_ENTRIES));
    gcall(c, LOBBY_MEM_FREE, [entries])?;
    gcall(c, LOBBY_MEM_FREE, [list])?;
    Ok(())
}

/// `void* Lobby_ListAdd(List* list, void* data)` (0x3ee320): take a free entry (growing the list
/// when the free list is empty), store its data and index it; the filter decides whether the
/// sort dirty counter is incremented. Returns the entry pointer, or 0 on grow failure.
pub fn lobby_list_add(c: &mut Cpu, list: u32, data: u32) -> R<u32> {
    let free_head = rd32(c, list.wrapping_add(LIST_FREE_HEAD));
    if free_head == 0 {
        gcall(c, LOBBY_LIST_GROW, [list])?;
        if (c.g[V0][0] as i64) <= 0 {
            return Ok(0);
        }
    }
    let entry = rd32(c, list.wrapping_add(LIST_FREE_HEAD));
    let next = rd32(c, entry);
    wr32(c, list.wrapping_add(LIST_FREE_HEAD), next);
    wr32(c, entry, data);
    let count = rd32(c, list.wrapping_add(LIST_ENTRY_COUNT));
    let entries = rd32(c, list.wrapping_add(LIST_ENTRIES));
    let slot = entries.wrapping_add(count.wrapping_shl(2));
    wr32(c, slot, entry);
    let count_new = rd32(c, list.wrapping_add(LIST_ENTRY_COUNT)).wrapping_add(1);
    let free_new = rd32(c, list.wrapping_add(LIST_FREE_COUNT)).wrapping_sub(1);
    let filter = rd32(c, list.wrapping_add(LIST_FILTER));
    wr32(c, list.wrapping_add(LIST_ENTRY_COUNT), count_new);
    wr32(c, list.wrapping_add(LIST_FREE_COUNT), free_new);
    let mark = if filter == 0 {
        true
    } else {
        let arg0 = rd32(c, list.wrapping_add(LIST_FILTER_ARG0));
        let arg1 = rd32(c, list.wrapping_add(LIST_FILTER_ARG1));
        let d = rd32(c, entry);
        gcall(c, filter, [arg0, arg1, d])?;
        let visible = (c.g[V0][0] as i64) > 0;
        c.g[V0][0] = sx(entry);
        visible
    };
    if mark {
        let dirty = rd32(c, list.wrapping_add(LIST_SORT_DIRTY));
        let dirty = dirty.wrapping_add(1);
        wr32(c, list.wrapping_add(LIST_SORT_DIRTY), dirty);
        c.g[V0][0] = sx(entry);
    }
    Ok(entry)
}

/// `void Lobby_ListUpdate(List* list, void* entry, void* data)` (0x3ee3e0): replace the entry's
/// data and mark the sort dirty when either filter call accepts it; returns the dirty counter
/// (mark path, sign-extended) or the second filter answer (no-mark path) as the old epilogue.
pub fn lobby_list_update(c: &mut Cpu, list: u32, entry: u32, new_data: u64) -> R<u64> {
    let filter = rd32(c, list.wrapping_add(LIST_FILTER));
    if filter != 0 {
        let arg0 = rd32(c, list.wrapping_add(LIST_FILTER_ARG0));
        let arg1 = rd32(c, list.wrapping_add(LIST_FILTER_ARG1));
        let old = rd32(c, entry);
        call_full(
            c,
            filter,
            [sx64(arg0), sx64(arg1), sx64(old), 0, 0, 0, 0, 0],
        )?;
        let first_v = c.g[V0][0];
        if (first_v as i64) <= 0 {
            let filter2 = rd32(c, list.wrapping_add(LIST_FILTER));
            let arg0b = rd32(c, list.wrapping_add(LIST_FILTER_ARG0));
            let arg1b = rd32(c, list.wrapping_add(LIST_FILTER_ARG1));
            let r = call_full(
                c,
                filter2,
                [sx64(arg0b), sx64(arg1b), new_data, 0, 0, 0, 0, 0],
            )?;
            if (r as i64) <= 0 {
                wr32(c, entry, new_data as u32);
                return Ok(r);
            }
        }
    }
    let dirty = rd32(c, list.wrapping_add(LIST_SORT_DIRTY));
    let inc = dirty.wrapping_add(1);
    wr32(c, list.wrapping_add(LIST_SORT_DIRTY), inc);
    wr32(c, entry, new_data as u32);
    Ok(sx(inc) as u64)
}

/// `void* Lobby_ListGetData(void* entry)` (0x3ee468): the entry's data word, or 0 for a null
/// entry (a full 64-bit null check in the old body).
pub fn lobby_list_get_data(c: &mut Cpu, entry: u64) -> u32 {
    if entry == 0 {
        0
    } else {
        rd32(c, entry as u32)
    }
}

/// `void* Lobby_ListRemove(List* list, void* entry)` (0x3ee480): unlink `entry`, adjust the
/// visible count and dirty flag, shift the index array down and recycle the entry at the free
/// list head; returns the entry's data (or 0 when it is not in the list).
pub fn lobby_list_remove(c: &mut Cpu, list: u32, entry: u64) -> u32 {
    let count = rd32(c, list.wrapping_add(LIST_ENTRY_COUNT));
    let mut idx: u32 = 0;
    if (count as i32) > 0 {
        let mut slot = rd32(c, list.wrapping_add(LIST_ENTRIES));
        if (rd32(c, slot) as u64) != entry {
            idx = 1;
            loop {
                let less = (idx as i32) < (count as i32);
                slot = slot.wrapping_add(LIST_ENTRY_BYTES);
                if !less {
                    break;
                }
                let v = rd32(c, slot);
                if (v as u64) != entry {
                    idx = idx.wrapping_add(1);
                    if event_due(c) {
                        deliver_event_here(c, 0x003e_e4a8);
                    }
                    continue;
                }
                break;
            }
        }
    }
    let count_now = rd32(c, list.wrapping_add(LIST_ENTRY_COUNT));
    if idx == count_now {
        return 0;
    }
    let visible = rd32(c, list.wrapping_add(LIST_VISIBLE_COUNT));
    if (idx as i32) < (visible as i32) {
        let new_visible = visible.wrapping_sub(1);
        let dirty = rd32(c, list.wrapping_add(LIST_SORT_DIRTY));
        wr32(c, list.wrapping_add(LIST_VISIBLE_COUNT), new_visible);
        let dirty = dirty.wrapping_add(1);
        wr32(c, list.wrapping_add(LIST_SORT_DIRTY), dirty);
    }
    let count_new = count_now.wrapping_sub(1);
    let need_shift = (idx as i32) < (count_new as i32);
    wr32(c, list.wrapping_add(LIST_ENTRY_COUNT), count_new);
    if need_shift {
        let mut entries = rd32(c, list.wrapping_add(LIST_ENTRIES));
        loop {
            let at = entries.wrapping_add(idx.wrapping_shl(2));
            idx = idx.wrapping_add(1);
            let next = rd32(c, at.wrapping_add(LIST_ENTRY_BYTES));
            wr32(c, at, next);
            let cur_count = rd32(c, list.wrapping_add(LIST_ENTRY_COUNT));
            if !((idx as i32) < (cur_count as i32)) {
                break;
            }
            entries = rd32(c, list.wrapping_add(LIST_ENTRIES));
            if event_due(c) {
                deliver_event_here(c, 0x003e_e508);
            }
        }
    }
    let free_head = rd32(c, list.wrapping_add(LIST_FREE_HEAD));
    let old_data = rd32(c, entry as u32);
    wr32(c, entry as u32, free_head);
    wr32(c, list.wrapping_add(LIST_FREE_HEAD), entry as u32);
    let free_count = rd32(c, list.wrapping_add(LIST_FREE_COUNT));
    let free_new = free_count.wrapping_add(1);
    wr32(c, list.wrapping_add(LIST_FREE_COUNT), free_new);
    old_data
}

/// `int Lobby_ListGetCount(List* list)` (0x3ee550): the header's entry count.
pub fn lobby_list_get_count(c: &mut Cpu, list: u32) -> u32 {
    rd32(c, list.wrapping_add(LIST_ENTRY_COUNT))
}

/// `int Lobby_ListGetVisibleCount(List* list)` (0x3ee558): the header's visible count.
pub fn lobby_list_get_visible_count(c: &mut Cpu, list: u32) -> u32 {
    rd32(c, list.wrapping_add(LIST_VISIBLE_COUNT))
}

/// `void* Lobby_ListGetAt(List* list, int index)` (0x3ee560): the data of a valid index, or 0.
pub fn lobby_list_get_at(c: &mut Cpu, list: u64, index: u64) -> u32 {
    if list == 0 {
        return 0;
    }
    if (index as i64) < 0 {
        return 0;
    }
    let list32 = list as u32;
    let count = rd32(c, list32.wrapping_add(LIST_ENTRY_COUNT));
    if !((index as i64) < (count as i32 as i64)) {
        return 0;
    }
    let entries = rd32(c, list32.wrapping_add(LIST_ENTRIES));
    let slot = entries.wrapping_add((index as u32).wrapping_shl(2));
    let entry = rd32(c, slot);
    rd32(c, entry)
}

/// `int Lobby_ListSetSort(List* list, void* arg0, void* arg1, int (*compare)())`
/// (0x3ee5a0): store the comparator and sort arguments, marking the list sort dirty when it has
/// entries; leaves 1 in `v0`.
pub fn lobby_list_set_sort(c: &mut Cpu, list: u32, arg0: u32, arg1: u32, compare: u32) -> u32 {
    let count = rd32(c, list.wrapping_add(LIST_ENTRY_COUNT));
    if (count as i32) > 0 {
        wr32(c, list.wrapping_add(LIST_SORT_DIRTY), 1);
    }
    wr32(c, list.wrapping_add(LIST_COMPARE), compare);
    wr32(c, list.wrapping_add(LIST_SORT_ARG0), arg0);
    wr32(c, list.wrapping_add(LIST_SORT_ARG1), arg1);
    1
}

/// `int Lobby_ListMarkDirty(List* list, int mark)` (0x3ee600): optionally increment the notify
/// counter and return whether it is positive.
pub fn lobby_list_mark_dirty(c: &mut Cpu, list: u32, mark: u64) -> u32 {
    let mut notify = rd32(c, list.wrapping_add(LIST_NOTIFY_DIRTY));
    if mark != 0 {
        let inc = notify.wrapping_add(1);
        wr32(c, list.wrapping_add(LIST_NOTIFY_DIRTY), inc);
        notify = rd32(c, list.wrapping_add(LIST_NOTIFY_DIRTY));
    }
    if (notify as i32) > 0 {
        1
    } else {
        0
    }
}

/// `int Lobby_ListSort(List* list)` (0x3ee620): partition entries into visible and hidden (the
/// hidden ones temporarily in the second half of the index allocation), copy the hidden ones
/// after the visible ones, then sort through `Lobby_MergeSort` when a comparator is set; returns
/// 0 (not dirty), 1 (notify-only) or 2 (sorted).
pub fn lobby_list_sort(c: &mut Cpu, list: u32) -> R<u32> {
    let sort_dirty = rd32(c, list.wrapping_add(LIST_SORT_DIRTY));
    let notify_dirty = rd32(c, list.wrapping_add(LIST_NOTIFY_DIRTY));
    let sum = sx(sort_dirty.wrapping_add(notify_dirty));
    if sum == 0 {
        return Ok(0);
    }
    if sort_dirty == 0 {
        wr32(c, list.wrapping_add(LIST_NOTIFY_DIRTY), 0);
        return Ok(1);
    }
    let count = rd32(c, list.wrapping_add(LIST_ENTRY_COUNT));
    let entries = rd32(c, list.wrapping_add(LIST_ENTRIES));
    let end = entries.wrapping_add(count.wrapping_shl(2));
    let mut dst = entries;
    let mut scratch_end = end;
    let mut src = entries;
    let mut a0 = entries;
    if entries != end {
        loop {
            let filter = rd32(c, list.wrapping_add(LIST_FILTER));
            let mut entry = rd32(c, src);
            let visible;
            if filter == 0 {
                visible = true;
            } else {
                let arg0 = rd32(c, list.wrapping_add(LIST_FILTER_ARG0));
                let data = rd32(c, entry);
                let arg1 = rd32(c, list.wrapping_add(LIST_FILTER_ARG1));
                let ret = call_v(c, filter, &[arg0, arg1, data])?;
                visible = (ret as i64) > 0;
                entry = rd32(c, src);
            }
            if visible {
                wr32(c, dst, entry);
                dst = dst.wrapping_add(LIST_ENTRY_BYTES);
            } else {
                wr32(c, scratch_end, entry);
                scratch_end = scratch_end.wrapping_add(LIST_ENTRY_BYTES);
            }
            let cur_count = rd32(c, list.wrapping_add(LIST_ENTRY_COUNT));
            src = src.wrapping_add(LIST_ENTRY_BYTES);
            let cur_entries = rd32(c, list.wrapping_add(LIST_ENTRIES));
            let limit = cur_entries.wrapping_add(cur_count.wrapping_shl(2));
            a0 = cur_entries;
            if src == limit {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, 0x003e_e680);
            }
        }
    }
    let count2 = rd32(c, list.wrapping_add(LIST_ENTRY_COUNT));
    let visible_bytes = dst.wrapping_sub(a0);
    let visible_count = ((visible_bytes as i32) >> 2) as u32;
    let scratch_start = a0.wrapping_add(count2.wrapping_shl(2));
    wr32(c, list.wrapping_add(LIST_VISIBLE_COUNT), visible_count);
    if scratch_start != scratch_end {
        let mut s0 = scratch_start;
        loop {
            let v = rd32(c, s0);
            s0 = s0.wrapping_add(LIST_ENTRY_BYTES);
            wr32(c, dst, v);
            let more = s0 != scratch_end;
            dst = dst.wrapping_add(LIST_ENTRY_BYTES);
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, 0x003e_e6f0);
            }
        }
    }
    let entries_now = rd32(c, list.wrapping_add(LIST_ENTRIES));
    let compare = rd32(c, list.wrapping_add(LIST_COMPARE));
    let total_count = ((dst.wrapping_sub(entries_now) as i32) >> 2) as u32;
    wr32(c, list.wrapping_add(LIST_ENTRY_COUNT), total_count);
    if compare != 0 {
        let visible = rd32(c, list.wrapping_add(LIST_VISIBLE_COUNT));
        gcall(
            c,
            LOBBY_MERGE_SORT,
            [
                list,
                entries_now,
                visible,
                LIST_ENTRY_BYTES,
                LIST_COMPARE_THUNK,
            ],
        )?;
    }
    wr32(c, list.wrapping_add(LIST_NOTIFY_DIRTY), 0);
    wr32(c, list.wrapping_add(LIST_SORT_DIRTY), 0);
    Ok(2)
}

/// `void Lobby_ListSetHash(List* list, Hash* hash)` (0x3ee768): attach a hash table.
pub fn lobby_list_set_hash(c: &mut Cpu, list: u32, hash: u32) {
    wr32(c, list.wrapping_add(LIST_HASH), hash);
}

/// `Hash* Lobby_ListGetHash(List* list)` (0x3ee770): the attached hash table.
pub fn lobby_list_get_hash(c: &mut Cpu, list: u32) -> u32 {
    rd32(c, list.wrapping_add(LIST_HASH))
}

// --- Hash tables. ------------------------------------------------------------------------------

/// `Hash* Lobby_HashCreate(int entries, int buckets)` (0x3ee778): allocate and clear the header
/// and bucket array, install the case-insensitive string comparator, seed a pool through
/// `Lobby_HashGrowPool`; returns the header.
pub fn lobby_hash_create(c: &mut Cpu, entries: u64, buckets: u64) -> R<u64> {
    let entry_count = if (entries as i64) > 0 { entries } else { 1 };
    let bucket_count = if (buckets as i64) > (HASH_MIN_BUCKETS as i64 - 1) {
        buckets
    } else {
        HASH_MIN_BUCKETS
    };
    let header_full = call_v(c, LOBBY_MEM_ALLOC, &[HASH_HEADER_BYTES])?;
    let header = header_full as u32;
    call_full(
        c,
        MEMSET,
        [header_full, 0, sx64(HASH_HEADER_BYTES), 0, 0, 0, 0, 0],
    )?;
    wr32(
        c,
        header.wrapping_add(HASH_BUCKET_COUNT),
        bucket_count as u32,
    );
    let bucket_bytes = (bucket_count as u32).wrapping_shl(2);
    let buckets_full = call_v(c, LOBBY_MEM_ALLOC, &[bucket_bytes])?;
    let stored_count = rd32(c, header.wrapping_add(HASH_BUCKET_COUNT));
    wr32(c, header.wrapping_add(HASH_BUCKETS), buckets_full as u32);
    let clear_bytes = stored_count.wrapping_shl(2);
    call_full(
        c,
        MEMSET,
        [buckets_full, 0, sx64(clear_bytes), 0, 0, 0, 0, 0],
    )?;
    let compare = 0x3f_0000u32.wrapping_sub(0x1548);
    wr32(c, header.wrapping_add(HASH_COMPARE), compare);
    if (entry_count as i64) > 0 {
        call_full(
            c,
            LOBBY_HASH_GROW_POOL,
            [header_full, entry_count, 0, 0, 0, 0, 0, 0],
        )?;
    }
    Ok(header_full)
}

/// `void Lobby_HashDestroy(Hash* hash)` (0x3ee820): free every pool block, the bucket array and
/// the header.
pub fn lobby_hash_destroy(c: &mut Cpu, hash: u32) -> R<()> {
    let mut blocks = rd32(c, hash.wrapping_add(HASH_POOL_BLOCKS));
    if blocks != 0 {
        loop {
            let next = rd32(c, blocks);
            wr32(c, hash.wrapping_add(HASH_POOL_BLOCKS), next);
            gcall(c, LOBBY_MEM_FREE, [blocks])?;
            let current = rd32(c, hash.wrapping_add(HASH_POOL_BLOCKS));
            if current == 0 {
                break;
            }
            blocks = current;
            if event_due(c) {
                deliver_event_here(c, 0x003e_e840);
            }
        }
    }
    let buckets = rd32(c, hash.wrapping_add(HASH_BUCKETS));
    gcall(c, LOBBY_MEM_FREE, [buckets])?;
    gcall(c, LOBBY_MEM_FREE, [hash])?;
    Ok(())
}

/// `int Lobby_HashGrowPool(Hash* hash, int count)` (0x3ee900): allocate a pool block of
/// `count + 1` entries (at least two) and link it into the free list; returns the entry count
/// (sign-extended) or -1 (all 64 bits) when allocation fails.
pub fn lobby_hash_grow_pool(c: &mut Cpu, hash: u32, count: u64) -> R<u64> {
    let s1_base = if (count as i64) > 0 { count } else { 1 };
    let s1 = (s1_base as u32).wrapping_add(1);
    let bytes = (s1 as i32).wrapping_mul(HASH_ENTRY_BYTES as i32) as u32;
    let block_full = call_v(c, LOBBY_MEM_ALLOC, &[bytes])?;
    if block_full == 0 {
        return Ok(u64::MAX);
    }
    let block = block_full as u32;
    let old_head = rd32(c, hash.wrapping_add(HASH_POOL_BLOCKS));
    let end = block.wrapping_add(bytes);
    let ret = s1.wrapping_sub(1);
    let mut v1 = block.wrapping_add(0xc);
    wr32(c, block, old_head);
    wr32(c, hash.wrapping_add(HASH_POOL_BLOCKS), block);
    if v1 != end {
        let mut free_head = rd32(c, hash.wrapping_add(HASH_FREE_HEAD));
        loop {
            wr32(c, v1, free_head);
            wr32(c, hash.wrapping_add(HASH_FREE_HEAD), v1);
            v1 = v1.wrapping_add(HASH_ENTRY_BYTES);
            if v1 == end {
                break;
            }
            free_head = rd32(c, hash.wrapping_add(HASH_FREE_HEAD));
            if event_due(c) {
                deliver_event_here(c, 0x003e_e968);
            }
        }
    }
    Ok(sx(ret) as u64)
}

/// `int Lobby_HashPopAny(Hash* hash)` (0x3ee9a0): remove the head entry of the first occupied
/// bucket at or after the cursor (wrapping), recycle it and return its value (or 0 when empty).
pub fn lobby_hash_pop_any(c: &mut Cpu, hash: u32) -> u32 {
    let count = rd32(c, hash.wrapping_add(HASH_ENTRY_COUNT));
    if count == 0 {
        return 0;
    }
    let mut cursor = rd32(c, hash.wrapping_add(HASH_POP_BUCKET));
    let buckets = rd32(c, hash.wrapping_add(HASH_BUCKETS));
    let slot = buckets.wrapping_add(cursor.wrapping_shl(2));
    let head = rd32(c, slot);
    cursor = rd32(c, hash.wrapping_add(HASH_POP_BUCKET));
    if head == 0 {
        let bucket_count = rd32(c, hash.wrapping_add(HASH_BUCKET_COUNT));
        let base = buckets;
        loop {
            let next_cursor = cursor.wrapping_add(1);
            let rem = sdiv_rem(next_cursor as i32, bucket_count as i32) as u32;
            let slot2 = base.wrapping_add(rem.wrapping_shl(2));
            wr32(c, hash.wrapping_add(HASH_POP_BUCKET), rem);
            let occupied = rd32(c, slot2) != 0;
            cursor = rd32(c, hash.wrapping_add(HASH_POP_BUCKET));
            if occupied {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, 0x003e_e9e0);
            }
        }
    }
    let buckets = rd32(c, hash.wrapping_add(HASH_BUCKETS));
    let slot = buckets.wrapping_add(cursor.wrapping_shl(2));
    let entry = rd32(c, slot);
    let next = rd32(c, entry);
    wr32(c, slot, next);
    let free_head = rd32(c, hash.wrapping_add(HASH_FREE_HEAD));
    wr32(c, entry, free_head);
    wr32(c, hash.wrapping_add(HASH_FREE_HEAD), entry);
    let count = rd32(c, hash.wrapping_add(HASH_ENTRY_COUNT));
    let count_new = count.wrapping_sub(1);
    wr32(c, hash.wrapping_add(HASH_ENTRY_COUNT), count_new);
    rd32(c, entry.wrapping_add(HASH_ENTRY_VALUE))
}

/// `int Lobby_HashString(Hash* hash, const char* s)` (0x3eea48): fold significant characters
/// (signed byte >= '!') into `h = h * 131 + (c & 0x5f)`, mask to 31 bits and return the signed
/// remainder by the bucket count.
pub fn lobby_hash_string(c: &mut Cpu, hash: u32, text: u32) -> u32 {
    let mut a3: u32 = 0;
    let mut ptr = text;
    let empty = c.lb(text) == 0;
    let mut a2 = c.lbu(text) as u32;
    if !empty {
        loop {
            let signed = (a2 as u8 as i8) as i32;
            let skip = (signed as i64) < ('!' as i64);
            ptr = ptr.wrapping_add(1);
            if !skip {
                let product = a3.wrapping_mul(HASH_STRING_MULTIPLIER as u32);
                let folded = a2 & HASH_STRING_CASE_MASK;
                a3 = product.wrapping_add(folded);
            }
            let more = c.lb(ptr) != 0;
            a2 = c.lbu(ptr) as u32;
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, 0x003e_ea60);
            }
        }
    }
    a3 &= HASH_STRING_NONNEGATIVE;
    let bucket_count = rd32(c, hash.wrapping_add(HASH_BUCKET_COUNT));
    sdiv_rem(a3 as i32, bucket_count as i32) as u32
}

/// `int Lobby_HashAddStr(Hash* hash, const char* key, int value)` (0x3eeb30): insert a string
/// key at the head of its bucket, growing the pool when the free list is empty; returns 1 (or
/// -1 in all 64 bits when growing fails).
pub fn lobby_hash_add_str(c: &mut Cpu, hash: u32, key: u32, value: u32) -> R<u64> {
    gcall(c, LOBBY_HASH_STRING, [hash, key])?;
    let index = c.g[V0][0] as u32;
    let mut entry = rd32(c, hash.wrapping_add(HASH_FREE_HEAD));
    if entry == 0 {
        let count = rd32(c, hash.wrapping_add(HASH_ENTRY_COUNT));
        let scaled = count
            .wrapping_shl(1)
            .wrapping_add(count)
            .wrapping_add(HASH_GROW_BASE);
        let sign = scaled >> 31;
        let requested = ((scaled.wrapping_add(sign) as i32) >> 1) as u32;
        let grown = call_v(c, LOBBY_HASH_GROW_POOL, &[hash, requested])?;
        if (grown as i64) <= 0 {
            return Ok(u64::MAX);
        }
        entry = rd32(c, hash.wrapping_add(HASH_FREE_HEAD));
    }
    let bucket_offset = index.wrapping_shl(2);
    let next = rd32(c, entry);
    wr32(c, hash.wrapping_add(HASH_FREE_HEAD), next);
    wr32(c, entry.wrapping_add(HASH_ENTRY_KEY), key);
    wr32(c, entry.wrapping_add(HASH_ENTRY_VALUE), value);
    let buckets = rd32(c, hash.wrapping_add(HASH_BUCKETS));
    let slot = buckets.wrapping_add(bucket_offset);
    let head = rd32(c, slot);
    wr32(c, entry, head);
    let buckets2 = rd32(c, hash.wrapping_add(HASH_BUCKETS));
    let slot2 = buckets2.wrapping_add(bucket_offset);
    wr32(c, slot2, entry);
    let count = rd32(c, hash.wrapping_add(HASH_ENTRY_COUNT));
    let count_new = count.wrapping_add(1);
    wr32(c, hash.wrapping_add(HASH_ENTRY_COUNT), count_new);
    Ok(1)
}

/// `int Lobby_HashReplaceStr(Hash* hash, const char* key, int value)` (0x3eebf8): find a string
/// key through the compare callback and replace its value; returns the old value or 0.
pub fn lobby_hash_replace_str(c: &mut Cpu, hash: u32, key: u32, value: u32) -> R<u32> {
    gcall(c, LOBBY_HASH_STRING, [hash, key])?;
    let index = c.g[V0][0] as u32;
    let buckets = rd32(c, hash.wrapping_add(HASH_BUCKETS));
    let slot = buckets.wrapping_add(index.wrapping_shl(2));
    let mut entry = rd32(c, slot);
    if entry == 0 {
        return Ok(0);
    }
    let mut compare = rd32(c, hash.wrapping_add(HASH_COMPARE));
    loop {
        let entry_key = rd32(c, entry.wrapping_add(HASH_ENTRY_KEY));
        gcall(c, compare, [entry_key, key])?;
        if c.g[V0][0] != 0 {
            entry = rd32(c, entry);
            if entry != 0 {
                compare = rd32(c, hash.wrapping_add(HASH_COMPARE));
                if event_due(c) {
                    deliver_event_here(c, 0x003e_ec40);
                }
                continue;
            }
            return Ok(0);
        }
        let old_value = rd32(c, entry.wrapping_add(HASH_ENTRY_VALUE));
        wr32(c, entry.wrapping_add(HASH_ENTRY_VALUE), value);
        return Ok(old_value);
    }
}

/// `int Lobby_HashFindStr(Hash* hash, const char* key)` (0x3eec88): find a string key through
/// the compare callback; returns its value or 0.
pub fn lobby_hash_find_str(c: &mut Cpu, hash: u32, key: u32) -> R<u32> {
    gcall(c, LOBBY_HASH_STRING, [hash, key])?;
    let index = c.g[V0][0] as u32;
    let buckets = rd32(c, hash.wrapping_add(HASH_BUCKETS));
    let slot = buckets.wrapping_add(index.wrapping_shl(2));
    let mut entry = rd32(c, slot);
    if entry == 0 {
        return Ok(0);
    }
    let mut compare = rd32(c, hash.wrapping_add(HASH_COMPARE));
    loop {
        let entry_key = rd32(c, entry.wrapping_add(HASH_ENTRY_KEY));
        gcall(c, compare, [entry_key, key])?;
        if c.g[V0][0] != 0 {
            entry = rd32(c, entry);
            if entry != 0 {
                compare = rd32(c, hash.wrapping_add(HASH_COMPARE));
                if event_due(c) {
                    deliver_event_here(c, 0x003e_ecc8);
                }
                continue;
            }
            return Ok(0);
        }
        return Ok(rd32(c, entry.wrapping_add(HASH_ENTRY_VALUE)));
    }
}

/// `int Lobby_HashDelStr(Hash* hash, const char* key)` (0x3eed08): find and unlink a string key
/// through the compare callback, recycle its entry and return its value (or 0).
pub fn lobby_hash_del_str(c: &mut Cpu, hash: u32, key: u32) -> R<u32> {
    gcall(c, LOBBY_HASH_STRING, [hash, key])?;
    let index = c.g[V0][0] as u32;
    let buckets = rd32(c, hash.wrapping_add(HASH_BUCKETS));
    let mut link = buckets.wrapping_add(index.wrapping_shl(2));
    loop {
        let entry = rd32(c, link);
        if entry == 0 {
            return Ok(0);
        }
        let compare = rd32(c, hash.wrapping_add(HASH_COMPARE));
        let entry_key = rd32(c, entry.wrapping_add(HASH_ENTRY_KEY));
        gcall(c, compare, [entry_key, key])?;
        if c.g[V0][0] != 0 {
            let l = link;
            link = rd32(c, l);
            if event_due(c) {
                deliver_event_here(c, 0x003e_ed38);
            }
            continue;
        }
        let next = rd32(c, entry);
        wr32(c, link, next);
        let free_head = rd32(c, hash.wrapping_add(HASH_FREE_HEAD));
        wr32(c, entry, free_head);
        wr32(c, hash.wrapping_add(HASH_FREE_HEAD), entry);
        let count = rd32(c, hash.wrapping_add(HASH_ENTRY_COUNT));
        let count_new = count.wrapping_sub(1);
        wr32(c, hash.wrapping_add(HASH_ENTRY_COUNT), count_new);
        return Ok(rd32(c, entry.wrapping_add(HASH_ENTRY_VALUE)));
    }
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_u32(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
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

fn a_lobby_list_grow(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_list_grow(c, arg(c, 0));
    done_u32(c, ra, r);
}

fn a_lobby_list_compare_thunk(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_list_compare_thunk(c, arg(c, 0), arg(c, 1), arg(c, 2));
    done_u64(c, ra, r);
}

fn a_lobby_list_create(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_list_create(c, arg(c, 0), arg(c, 1), arg(c, 2));
    done_u64(c, ra, r);
}

fn a_lobby_list_destroy(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_list_destroy(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_lobby_list_add(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_list_add(c, arg(c, 0), arg(c, 1));
    done_u32(c, ra, r);
}

fn a_lobby_list_update(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_list_update(c, arg(c, 0), arg(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_lobby_list_get_data(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = lobby_list_get_data(c, arg64(c, 1));
    set_ret(c, v);
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn a_lobby_list_remove(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = lobby_list_remove(c, arg(c, 0), arg64(c, 1));
    set_ret(c, v);
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn a_lobby_list_get_count(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = lobby_list_get_count(c, arg(c, 0));
    set_ret(c, v);
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn a_lobby_list_get_visible_count(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = lobby_list_get_visible_count(c, arg(c, 0));
    set_ret(c, v);
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn a_lobby_list_get_at(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = lobby_list_get_at(c, arg64(c, 0), arg64(c, 1));
    set_ret(c, v);
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn a_lobby_list_set_sort(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = lobby_list_set_sort(c, arg(c, 0), arg(c, 1), arg(c, 2), arg(c, 3));
    set_ret(c, v);
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn a_lobby_list_mark_dirty(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = lobby_list_mark_dirty(c, arg(c, 0), arg64(c, 1));
    set_ret(c, v);
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn a_lobby_list_sort(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_list_sort(c, arg(c, 0));
    done_u32(c, ra, r);
}

fn a_lobby_list_set_hash(c: &mut Cpu) {
    let ra = c.g[RA][0];
    lobby_list_set_hash(c, arg(c, 0), arg(c, 1));
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn a_lobby_list_get_hash(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = lobby_list_get_hash(c, arg(c, 0));
    set_ret(c, v);
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn a_lobby_hash_create(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_hash_create(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_lobby_hash_destroy(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_hash_destroy(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_lobby_hash_grow_pool(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_hash_grow_pool(c, arg(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_lobby_hash_pop_any(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = lobby_hash_pop_any(c, arg(c, 0));
    set_ret(c, v);
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn a_lobby_hash_string(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = lobby_hash_string(c, arg(c, 0), arg(c, 1));
    set_ret(c, v);
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn a_lobby_hash_add_str(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_hash_add_str(c, arg(c, 0), arg(c, 1), arg(c, 2));
    done_u64(c, ra, r);
}

fn a_lobby_hash_replace_str(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_hash_replace_str(c, arg(c, 0), arg(c, 1), arg(c, 2));
    done_u32(c, ra, r);
}

fn a_lobby_hash_find_str(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_hash_find_str(c, arg(c, 0), arg(c, 1));
    done_u32(c, ra, r);
}

fn a_lobby_hash_del_str(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lobby_hash_del_str(c, arg(c, 0), arg(c, 1));
    done_u32(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x003e_e028, a_lobby_list_grow, "Lobby_ListGrow"),
    (
        0x003e_e1b0,
        a_lobby_list_compare_thunk,
        "Lobby_ListCompareThunk",
    ),
    (0x003e_e1e8, a_lobby_list_create, "Lobby_ListCreate"),
    (0x003e_e260, a_lobby_list_destroy, "Lobby_ListDestroy"),
    (0x003e_e320, a_lobby_list_add, "Lobby_ListAdd"),
    (0x003e_e3e0, a_lobby_list_update, "Lobby_ListUpdate"),
    (0x003e_e468, a_lobby_list_get_data, "Lobby_ListGetData"),
    (0x003e_e480, a_lobby_list_remove, "Lobby_ListRemove"),
    (0x003e_e550, a_lobby_list_get_count, "Lobby_ListGetCount"),
    (
        0x003e_e558,
        a_lobby_list_get_visible_count,
        "Lobby_ListGetVisibleCount",
    ),
    (0x003e_e560, a_lobby_list_get_at, "Lobby_ListGetAt"),
    (0x003e_e5a0, a_lobby_list_set_sort, "Lobby_ListSetSort"),
    (0x003e_e600, a_lobby_list_mark_dirty, "Lobby_ListMarkDirty"),
    (0x003e_e620, a_lobby_list_sort, "Lobby_ListSort"),
    (0x003e_e768, a_lobby_list_set_hash, "Lobby_ListSetHash"),
    (0x003e_e770, a_lobby_list_get_hash, "Lobby_ListGetHash"),
    (0x003e_e778, a_lobby_hash_create, "Lobby_HashCreate"),
    (0x003e_e820, a_lobby_hash_destroy, "Lobby_HashDestroy"),
    (0x003e_e900, a_lobby_hash_grow_pool, "Lobby_HashGrowPool"),
    (0x003e_e9a0, a_lobby_hash_pop_any, "Lobby_HashPopAny"),
    (0x003e_ea48, a_lobby_hash_string, "Lobby_HashString"),
    (0x003e_eb30, a_lobby_hash_add_str, "Lobby_HashAddStr"),
    (
        0x003e_ebf8,
        a_lobby_hash_replace_str,
        "Lobby_HashReplaceStr",
    ),
    (0x003e_ec88, a_lobby_hash_find_str, "Lobby_HashFindStr"),
    (0x003e_ed08, a_lobby_hash_del_str, "Lobby_HashDelStr"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA};
    use crate::ssx3_ee;

    const GATE: u32 = DATA + 0x2820;
    const MAGIC: u32 = 0x5e21_0013;

    const RESULT: u32 = DATA + 0x10000;
    const CFG: u32 = DATA + 0x10100;
    const JOURNAL: u32 = DATA + 0x10400;

    const CFG_ALLOC_COUNT: u32 = 0x00;
    const CFG_ALLOC_PTRS: u32 = 0x10;
    const CFG_MEMSET_NOOP: u32 = 0x30;
    const CFG_GROW_RET: u32 = 0x40;
    const CFG_GROW_FREE: u32 = 0x44;
    const CFG_HASH_INDEX: u32 = 0x48;
    const CFG_HASH_GROW_RET: u32 = 0x4c;
    const CFG_HASH_GROW_FREE: u32 = 0x50;
    const CFG_FILTER_COUNT: u32 = 0x60;
    const CFG_FILTER_RESULT: u32 = 0x64;
    const CFG_COMPARE_COUNT: u32 = 0x90;
    const CFG_COMPARE_RESULT: u32 = 0x94;

    fn put32(c: &mut Cpu, at: u32, v: u32) {
        c.bus.write32(at, v);
    }

    fn put_cstr(c: &mut Cpu, at: u32, s: &[u8]) {
        for (i, b) in s.iter().enumerate() {
            c.bus.write8(at + i as u32, *b);
        }
        c.bus.write8(at + s.len() as u32, 0);
    }

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    fn set_alloc_script(c: &mut Cpu, ptrs: &[u32]) {
        put32(c, CFG + CFG_ALLOC_COUNT, 0);
        for (i, p) in ptrs.iter().enumerate() {
            put32(c, CFG + CFG_ALLOC_PTRS + 4 * i as u32, *p);
        }
    }

    fn set_filter_script(c: &mut Cpu, vals: &[u32]) {
        put32(c, CFG + CFG_FILTER_COUNT, 0);
        for i in 0..8u32 {
            let v = vals
                .get(i as usize % vals.len().max(1))
                .copied()
                .unwrap_or(0);
            put32(c, CFG + CFG_FILTER_RESULT + 4 * i, v);
        }
    }

    fn set_compare_script(c: &mut Cpu, vals: &[u32]) {
        put32(c, CFG + CFG_COMPARE_COUNT, 0);
        for i in 0..8u32 {
            let v = vals
                .get(i as usize % vals.len().max(1))
                .copied()
                .unwrap_or(1);
            put32(c, CFG + CFG_COMPARE_RESULT + 4 * i, v);
        }
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    fn fake_mem_alloc(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_mem_alloc),
                ssx3_ee::s06::f_002591e8__generated,
            );
        }
        let n = c.bus.read32(CFG + CFG_ALLOC_COUNT);
        c.bus.write32(CFG + CFG_ALLOC_COUNT, n.wrapping_add(1));
        let slot = n.min(3);
        let v = c.bus.read32(CFG + CFG_ALLOC_PTRS + 4 * slot);
        answer(c, v);
    }

    fn fake_mem_free(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_mem_free),
                ssx3_ee::s06::f_00259210__generated,
            );
        }
        answer(c, 0);
    }

    fn fake_memset(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_memset),
                ssx3_ee::s15::f_00416210__generated,
            );
        }
        let dst_full = c.g[A0][0];
        let dst = dst_full as u32;
        let val = c.g[A1][0] as u8;
        let n = (c.g[A2][0] as u32).min(0x4000);
        if c.bus.read32(CFG + CFG_MEMSET_NOOP) == 0 {
            for i in 0..n {
                c.bus.write8(dst.wrapping_add(i), val);
            }
        }
        answer(c, dst);
    }

    fn fake_memcpy(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_memcpy),
                ssx3_ee::s15::f_0041605c__generated,
            );
        }
        let dst = c.g[A0][0] as u32;
        let src = c.g[A1][0] as u32;
        let n = (c.g[A2][0] as u32).min(0x4000);
        for i in 0..n {
            let b = c.bus.read8(src.wrapping_add(i));
            c.bus.write8(dst.wrapping_add(i), b);
        }
        answer(c, dst);
    }

    fn fake_list_grow(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_list_grow),
                ssx3_ee::s14::f_003ee028__generated,
            );
        }
        let ret = c.bus.read32(CFG + CFG_GROW_RET);
        if (ret as i32) > 0 {
            let list = c.g[A0][0] as u32;
            let entry = c.bus.read32(CFG + CFG_GROW_FREE);
            c.bus.write32(list.wrapping_add(LIST_FREE_HEAD), entry);
        }
        answer(c, ret);
    }

    fn fake_hash_string(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_hash_string),
                ssx3_ee::s14::f_003eea48__generated,
            );
        }
        let v = c.bus.read32(CFG + CFG_HASH_INDEX);
        answer(c, v);
    }

    fn fake_hash_grow_pool(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_hash_grow_pool),
                ssx3_ee::s14::f_003ee900__generated,
            );
        }
        c.bus.write64(JOURNAL + 0x10, c.g[A1][0]);
        let ret = c.bus.read32(CFG + CFG_HASH_GROW_RET);
        if (ret as i32) > 0 {
            let hash = c.g[A0][0] as u32;
            let entry = c.bus.read32(CFG + CFG_HASH_GROW_FREE);
            c.bus.write32(hash.wrapping_add(HASH_FREE_HEAD), entry);
        }
        answer(c, ret);
    }

    fn fake_merge_sort(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_merge_sort),
                ssx3_ee::s14::f_003ef210__generated,
            );
        }
        c.bus.write64(JOURNAL, c.g[T0][0]);
        answer(c, 0);
    }

    fn fake_filter(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_filter),
                ssx3_ee::s14::f_003ee3e0__generated,
            );
        }
        c.bus.write64(JOURNAL + 0x20, c.g[A2][0]);
        let n = c.bus.read32(CFG + CFG_FILTER_COUNT);
        c.bus.write32(CFG + CFG_FILTER_COUNT, n.wrapping_add(1));
        let v = c.bus.read32(CFG + CFG_FILTER_RESULT + 4 * (n & 7));
        answer(c, v);
    }

    fn fake_compare(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_compare),
                ssx3_ee::s14::f_003eeab8__generated,
            );
        }
        let n = c.bus.read32(CFG + CFG_COMPARE_COUNT);
        c.bus.write32(CFG + CFG_COMPARE_COUNT, n.wrapping_add(1));
        let v = c.bus.read32(CFG + CFG_COMPARE_RESULT + 4 * (n & 7));
        answer(c, v);
    }

    fn arm(c: &mut Cpu) {
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s06::OVERRIDE_002591E8),
            fake_mem_alloc,
            prev_cell(fake_mem_alloc),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s06::OVERRIDE_00259210),
            fake_mem_free,
            prev_cell(fake_mem_free),
        );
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
            std::ptr::addr_of_mut!(ssx3_ee::s14::OVERRIDE_003EE028),
            fake_list_grow,
            prev_cell(fake_list_grow),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s14::OVERRIDE_003EEA48),
            fake_hash_string,
            prev_cell(fake_hash_string),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s14::OVERRIDE_003EE900),
            fake_hash_grow_pool,
            prev_cell(fake_hash_grow_pool),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s14::OVERRIDE_003EF210),
            fake_merge_sort,
            prev_cell(fake_merge_sort),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s14::OVERRIDE_003EE3E0),
            fake_filter,
            prev_cell(fake_filter),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s14::OVERRIDE_003EEAB8),
            fake_compare,
            prev_cell(fake_compare),
        );
        c.bus.write32(GATE, MAGIC);
    }

    fn reset(c: &mut Cpu) {
        c.bus.write64(RESULT, 0);
        for i in 0..0x200u32 {
            c.bus.write32(CFG + 4 * i, 0);
        }
        for i in 0..0x100u32 {
            c.bus.write32(JOURNAL + 4 * i, 0);
        }
    }

    macro_rules! result_pair {
        ($old:ident, $new:ident, $oldf:path, $newf:path) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                c.bus.write64(RESULT, c.g[V0][0]);
            }
            fn $new(c: &mut Cpu) {
                ($newf)(c);
                c.bus.write64(RESULT, c.g[V0][0]);
            }
        };
    }

    fn run(
        old: fn(&mut Cpu),
        typed: fn(&mut Cpu),
        entry: u32,
        seeds: u32,
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        fakes::boundary(old, typed, seeds, &|c, seed| {
            let mut r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
            c.pc = entry;
            c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            reset(c);
            arm(c);
            fix(c, &mut r, seed);
        });
    }

    fn run_leaf(
        old: fn(&mut Cpu),
        typed: fn(&mut Cpu),
        entry: u32,
        seeds: u32,
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        fakes::boundary_mapped(
            old,
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
                c.pc = entry;
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
                reset(c);
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- Lobby_ListGrow. -----------------------------------------------------------------------
    // Branches: grow_percent <=0 with positive/zero/negative initial_size; grow_percent >0 with
    // zero and nonzero initial size, entry_count positive/negative; the forced minimum of two;
    // first MemAlloc failure, normal allocation, MemSet noop (first slot nonzero skips the free
    // linking loop), zeroed chunk (links one or more entries until the -1 sentinel); old entries
    // zero (copy/free skipped) or nonzero (MemCpy + MemFree); free_count wrap and return value.

    result_pair!(
        old_list_grow,
        new_list_grow,
        ssx3_ee::s14::f_003ee028__generated,
        a_lobby_list_grow
    );

    #[test]
    fn lobby_list_grow_boundary() {
        const LIST: u32 = DATA + 0x11000;
        const CHUNK: u32 = DATA + 0x28000;
        const OLD_ENTRIES: u32 = DATA + 0x20000;
        const NEW_ENTRIES: u32 = DATA + 0x30000;
        run(
            old_list_grow,
            new_list_grow,
            0x003e_e028,
            200,
            &|c, r, seed| {
                fill(c, r, LIST, 0x80 / 4);
                fill(c, r, CHUNK, 0x100 / 4);
                fill(c, r, OLD_ENTRIES, 0x40 / 4);
                fill(c, r, NEW_ENTRIES, 0x40 / 4);
                let variant = seed % 16;
                let (grow, initial, count, noop, fail_first, old_entries_ptr) = match variant {
                    0 => (0i32, 0i32, 0i32, false, false, OLD_ENTRIES),
                    1 => (-1, -3, 2, false, false, 0),
                    2 => (0, 1, 1, false, false, OLD_ENTRIES),
                    3 => (-5, 4, 3, false, false, OLD_ENTRIES),
                    4 => (100, 0, 0, false, false, OLD_ENTRIES),
                    5 => (200, 0, 2, false, false, OLD_ENTRIES),
                    6 => (50, 3, 1, false, false, 0),
                    7 => (150, 8, 5, false, false, OLD_ENTRIES),
                    8 => (100, 0, 2, false, true, OLD_ENTRIES),
                    9 => (100, 3, 3, true, false, OLD_ENTRIES),
                    10 => (100, 5, 3, false, false, 0),
                    11 => (100, 6, 2, false, false, OLD_ENTRIES),
                    12 => (-5, 0x8000_0000u32 as i32, 1, false, false, OLD_ENTRIES),
                    13 => (100, 5, 0x8000_0000u32 as i32, false, false, OLD_ENTRIES),
                    _ => (
                        75 + (r.next_u32() % 100) as i32,
                        (r.next_u32() % 6) as i32,
                        (r.next_u32() % 5) as i32,
                        false,
                        false,
                        if seed % 3 == 0 { 0 } else { OLD_ENTRIES },
                    ),
                };
                put32(c, LIST + LIST_GROW_PERCENT, grow as u32);
                put32(c, LIST + LIST_INITIAL_SIZE, initial as u32);
                put32(c, LIST + LIST_ENTRY_COUNT, count as u32);
                let free_count = if seed % 7 == 0 {
                    0u32
                } else {
                    (r.next_u32() & 0xff) as u32
                };
                put32(c, LIST + LIST_FREE_COUNT, free_count);
                put32(c, LIST + LIST_ENTRIES, old_entries_ptr);
                put32(
                    c,
                    LIST + LIST_CHUNKS,
                    if seed % 2 == 0 { 0 } else { DATA + 0x13000 },
                );
                put32(c, LIST + LIST_FREE_HEAD, r.next_u32());
                put32(c, CFG + CFG_MEMSET_NOOP, noop as u32);
                if noop {
                    put32(c, CHUNK + 4, 0x1234_5678);
                }
                let first = if fail_first { 0 } else { CHUNK };
                let second = if variant == 10 { 0 } else { NEW_ENTRIES };
                put32(c, CFG + CFG_GROW_RET, 0);
                set_alloc_script(c, &[first, second, NEW_ENTRIES, NEW_ENTRIES]);
                c.g[A0][0] = sx(LIST);
                c.g[A1][0] = 0;
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
            },
        );
    }

    // --- Lobby_ListCompareThunk. ---------------------------------------------------------------
    // Branches: comparator called with the stored sort arg0/arg1 and the two entry data words;
    // its full result is returned. The fixture varies the two entries and sort arguments.

    result_pair!(
        old_list_compare_thunk,
        new_list_compare_thunk,
        ssx3_ee::s14::f_003ee1b0__generated,
        a_lobby_list_compare_thunk
    );

    #[test]
    fn lobby_list_compare_thunk_boundary() {
        const LIST: u32 = DATA + 0x11000;
        const SLOT1: u32 = DATA + 0x12000;
        const SLOT2: u32 = DATA + 0x12100;
        const DATA1: u32 = DATA + 0x12200;
        const DATA2: u32 = DATA + 0x12300;
        run(
            old_list_compare_thunk,
            new_list_compare_thunk,
            0x003e_e1b0,
            64,
            &|c, r, _seed| {
                fill(c, r, LIST, 0x80 / 4);
                fill(c, r, DATA1, 0x10 / 4);
                fill(c, r, DATA2, 0x10 / 4);
                put32(c, SLOT1, DATA1);
                put32(c, SLOT2, DATA2);
                put32(c, LIST + LIST_SORT_ARG0, r.next_u32());
                put32(c, LIST + LIST_SORT_ARG1, r.next_u32());
                put32(c, LIST + LIST_COMPARE, HASH_STR_CMP_NO_CASE);
                set_compare_script(c, &[r.next_u32() | 1]);
                c.g[A0][0] = sx(LIST);
                c.g[A1][0] = sx(SLOT1);
                c.g[A2][0] = sx(SLOT2);
                c.g[A3][0] = 0;
            },
        );
    }

    // --- Lobby_ListCreate. ---------------------------------------------------------------------
    // Branches: allocation, clear, grow call (the grow callback answer is varied, ignored by
    // the function), then the two trailing stores and full pointer return.

    result_pair!(
        old_list_create,
        new_list_create,
        ssx3_ee::s14::f_003ee1e8__generated,
        a_lobby_list_create
    );

    #[test]
    fn lobby_list_create_boundary() {
        const OBJ: u32 = DATA + 0x11000;
        const FREE: u32 = DATA + 0x11500;
        run(
            old_list_create,
            new_list_create,
            0x003e_e1e8,
            64,
            &|c, r, seed| {
                fill(c, r, OBJ, 0x80 / 4);
                fill(c, r, FREE, 0x10 / 4);
                set_alloc_script(c, &[OBJ]);
                put32(c, CFG + CFG_GROW_RET, (seed % 2) as u32);
                put32(c, CFG + CFG_GROW_FREE, FREE);
                c.g[A0][0] = sx((r.next_u32() % 16) as u32) | ((r.next_u32() as u64) << 32);
                c.g[A1][0] = sx(r.next_u32() & 0xff);
                c.g[A2][0] = sx(r.next_u32() & 0xff);
                c.g[A3][0] = 0;
            },
        );
    }

    // --- Lobby_ListDestroy. --------------------------------------------------------------------
    // Branches: no chunks; 1, 2 and 3 chunks in the chain (each freed with its next stored into
    // the header); the entry array and header always freed; old v0 is the last free's answer.

    result_pair!(
        old_list_destroy,
        new_list_destroy,
        ssx3_ee::s14::f_003ee260__generated,
        a_lobby_list_destroy
    );

    #[test]
    fn lobby_list_destroy_boundary() {
        const LIST: u32 = DATA + 0x11000;
        const CHUNK1: u32 = DATA + 0x12000;
        const CHUNK2: u32 = DATA + 0x12100;
        const CHUNK3: u32 = DATA + 0x12200;
        const ENTRIES: u32 = DATA + 0x13000;
        run(
            old_list_destroy,
            new_list_destroy,
            0x003e_e260,
            120,
            &|c, r, seed| {
                fill(c, r, LIST, 0x48 / 4);
                put32(
                    c,
                    LIST + LIST_ENTRIES,
                    if seed % 5 == 0 { 0 } else { ENTRIES },
                );
                put32(c, CHUNK1, CHUNK2);
                put32(c, CHUNK2, CHUNK3);
                put32(c, CHUNK3, 0);
                match seed % 4 {
                    0 => put32(c, LIST + LIST_CHUNKS, 0),
                    1 => {
                        put32(c, CHUNK1, 0);
                        put32(c, LIST + LIST_CHUNKS, CHUNK1);
                    }
                    2 => {
                        put32(c, CHUNK2, 0);
                        put32(c, LIST + LIST_CHUNKS, CHUNK1);
                    }
                    _ => put32(c, LIST + LIST_CHUNKS, CHUNK1),
                }
                c.g[A0][0] = sx(LIST);
                c.g[A1][0] = 0;
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
            },
        );
    }

    // --- Lobby_ListAdd. ------------------------------------------------------------------------
    // Branches: free entry available vs empty (grow answer <=0 returns 0, >0 continues after the
    // fake repopulates the free head); filter absent (marks), filter present returning >0
    // (marks) or <=0 (no mark); sort_dirty wraps; returns the entry pointer.

    result_pair!(
        old_list_add,
        new_list_add,
        ssx3_ee::s14::f_003ee320__generated,
        a_lobby_list_add
    );

    #[test]
    fn lobby_list_add_boundary() {
        const LIST: u32 = DATA + 0x11000;
        const ENTRIES: u32 = DATA + 0x12000;
        const ENTRY: u32 = DATA + 0x13000;
        const NEXT: u32 = DATA + 0x13100;
        run(
            old_list_add,
            new_list_add,
            0x003e_e320,
            200,
            &|c, r, seed| {
                fill(c, r, LIST, 0x48 / 4);
                fill(c, r, ENTRIES, 0x80 / 4);
                fill(c, r, ENTRY, 0x10 / 4);
                let use_grow = seed % 3 == 0;
                let filter_zero = (seed / 3) % 4 == 0;
                let ret: i32 = match (seed / 5) % 4 {
                    0 => 0,
                    1 => -1,
                    _ => 1 + (seed % 3) as i32,
                };
                put32(c, LIST + LIST_ENTRY_COUNT, (seed % 5) as u32);
                put32(c, LIST + LIST_FREE_COUNT, (r.next_u32() & 0xff) as u32);
                put32(c, LIST + LIST_ENTRIES, ENTRIES);
                put32(c, LIST + LIST_FREE_HEAD, if use_grow { 0 } else { ENTRY });
                put32(
                    c,
                    LIST + LIST_FILTER,
                    if filter_zero { 0 } else { 0x003e_e3e0 },
                );
                put32(c, LIST + LIST_FILTER_ARG0, r.next_u32());
                put32(c, LIST + LIST_FILTER_ARG1, r.next_u32());
                put32(
                    c,
                    LIST + LIST_SORT_DIRTY,
                    if seed % 11 == 0 {
                        0x7fff_ffff
                    } else {
                        r.next_u32()
                    },
                );
                put32(c, ENTRY, NEXT);
                put32(c, NEXT, 0);
                put32(c, CFG + CFG_GROW_RET, ret as u32);
                put32(c, CFG + CFG_GROW_FREE, ENTRY);
                let fr = [1u32, 0, 0xffff_ffff, 3][((seed / 7) % 4) as usize];
                set_filter_script(c, &[fr, fr, fr, fr]);
                let data = r.next_u32();
                c.g[A0][0] = sx(LIST);
                c.g[A1][0] = sx(data);
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
            },
        );
    }

    // --- Lobby_ListUpdate. ---------------------------------------------------------------------
    // Branches: no filter (marks); filter first answer >0 (marks); first <=0 and second >0
    // (marks); both <=0 (stores data without mark and returns the filter answer); dirty counter
    // wrap; new data full 64-bit lane forwarded to the second filter call.

    result_pair!(
        old_list_update,
        new_list_update,
        ssx3_ee::s14::f_003ee3e0__generated,
        a_lobby_list_update
    );

    #[test]
    fn lobby_list_update_boundary() {
        const LIST: u32 = DATA + 0x11000;
        const ENTRY: u32 = DATA + 0x12000;
        run(
            old_list_update,
            new_list_update,
            0x003e_e3e0,
            200,
            &|c, r, seed| {
                fill(c, r, LIST, 0x48 / 4);
                fill(c, r, ENTRY, 0x10 / 4);
                let variant = seed % 10;
                put32(
                    c,
                    LIST + LIST_FILTER,
                    if variant == 0 { 0 } else { 0x003e_e3e0 },
                );
                put32(c, LIST + LIST_FILTER_ARG0, r.next_u32());
                put32(c, LIST + LIST_FILTER_ARG1, r.next_u32());
                put32(
                    c,
                    LIST + LIST_SORT_DIRTY,
                    if variant == 9 {
                        0x7fff_ffff
                    } else {
                        r.next_u32()
                    },
                );
                let (first, second): (u32, u32) = match variant {
                    1 | 2 | 3 | 9 => (1 + (seed % 4) as u32, 0),
                    4 => (0, 1),
                    5 => (0xffff_ffff, 5),
                    6 => (0x8000_0000, 1),
                    7 => (0, 0),
                    8 => (0xffff_ffff, 0xffff_ffff),
                    _ => (0xffff_ffff, 0),
                };
                set_filter_script(c, &[first, second]);
                let new_data = if seed % 3 == 0 {
                    ((r.next_u32() as u64) << 32) | r.next_u32() as u64
                } else {
                    sx(r.next_u32()) as u64
                };
                c.g[A0][0] = sx(LIST);
                c.g[A1][0] = sx(ENTRY);
                c.g[A2][0] = new_data;
                c.g[A3][0] = 0;
            },
        );
    }

    // --- Lobby_ListGetData. --------------------------------------------------------------------
    // Branches: null entry (full 64-bit zero) returns 0; nonzero entry returns its data word.

    result_pair!(
        old_list_get_data,
        new_list_get_data,
        ssx3_ee::s14::f_003ee468__generated,
        a_lobby_list_get_data
    );

    #[test]
    fn lobby_list_get_data_boundary() {
        const ENTRY: u32 = DATA + 0x11000;
        run_leaf(
            old_list_get_data,
            new_list_get_data,
            0x003e_e468,
            64,
            &|c, r, seed| {
                fill(c, r, ENTRY, 0x10 / 4);
                c.g[A0][0] = sx(DATA + 0x12000);
                c.g[A1][0] = match seed % 4 {
                    0 => 0u64,
                    1 => sx(ENTRY) as u64,
                    2 => ((r.next_u32() as u64) << 32) | sx(ENTRY) as u64,
                    _ => sx(ENTRY) as u64,
                };
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
            },
        );
    }

    // --- Lobby_ListRemove. ---------------------------------------------------------------------
    // Branches: nonpositive count; nonempty list first hit; hit at later index; miss in search
    // loop (exhaustion); found vs not found index; visible-count update vs not; entry shift loop
    // (with continue/end) vs last entry; free list push and old value return; full 64-bit entry
    // pointer comparison with a noncanonical high word miss.

    result_pair!(
        old_list_remove,
        new_list_remove,
        ssx3_ee::s14::f_003ee480__generated,
        a_lobby_list_remove
    );

    #[test]
    fn lobby_list_remove_boundary() {
        const LIST: u32 = DATA + 0x11000;
        const ENTRIES: u32 = DATA + 0x12000;
        const POOL: u32 = DATA + 0x13000;
        const MISSING: u32 = DATA + 0x14000;
        run_leaf(
            old_list_remove,
            new_list_remove,
            0x003e_e480,
            320,
            &|c, r, seed| {
                fill(c, r, LIST, 0x48 / 4);
                fill(c, r, ENTRIES, 0x40 / 4);
                fill(c, r, POOL, 0x80 / 4);
                let variant = seed % 10;
                let count: i32 = match variant {
                    0 => 0,
                    1 => -1,
                    2 => 1,
                    3 => 2,
                    4 => 3,
                    5 => 4,
                    6 => 5,
                    7 => 3,
                    8 => 4,
                    _ => (r.next_u32() % 6) as i32,
                };
                let n = count.max(0) as u32;
                for i in 0..n.min(8) {
                    put32(c, ENTRIES + 4 * i, POOL + 0x10 * i);
                }
                let visible = match seed % 5 {
                    0 => 0,
                    1 => count.max(0) as u32,
                    2 => 1,
                    3 => (r.next_u32() % 8) as u32,
                    _ => count.max(0) as u32 + 2,
                };
                put32(c, LIST + LIST_ENTRY_COUNT, count as u32);
                put32(c, LIST + LIST_VISIBLE_COUNT, visible);
                put32(c, LIST + LIST_SORT_DIRTY, r.next_u32());
                put32(c, LIST + LIST_FREE_COUNT, r.next_u32() & 0xff);
                put32(
                    c,
                    LIST + LIST_FREE_HEAD,
                    if seed % 3 == 0 { 0 } else { POOL + 0x70 },
                );
                put32(c, LIST + LIST_ENTRIES, ENTRIES);
                let target: u64 = if n == 0 {
                    sx(MISSING) as u64
                } else {
                    match variant {
                        2 | 6 => sx(POOL + 0x10 * (seed % n)) as u64,
                        7 => sx(MISSING) as u64,
                        8 => {
                            ((r.next_u32() | 1) as u64) << 32 | sx(POOL + 0x10 * (seed % n)) as u64
                        }
                        _ => {
                            let idx = match seed / 7 % 4 {
                                0 => 0,
                                1 => n - 1,
                                2 => n / 2,
                                _ => n,
                            };
                            if idx < n {
                                sx(POOL + 0x10 * idx) as u64
                            } else {
                                sx(MISSING) as u64
                            }
                        }
                    }
                };
                c.g[A0][0] = sx(LIST);
                c.g[A1][0] = target;
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
            },
        );
    }

    // --- Lobby_ListGetCount. -------------------------------------------------------------------

    result_pair!(
        old_list_get_count,
        new_list_get_count,
        ssx3_ee::s14::f_003ee550__generated,
        a_lobby_list_get_count
    );

    #[test]
    fn lobby_list_get_count_boundary() {
        const LIST: u32 = DATA + 0x11000;
        run_leaf(
            old_list_get_count,
            new_list_get_count,
            0x003e_e550,
            40,
            &|c, r, _seed| {
                fill(c, r, LIST, 0x48 / 4);
                c.g[A0][0] = sx(LIST);
                c.g[A1][0] = 0;
            },
        );
    }

    // --- Lobby_ListGetVisibleCount. ------------------------------------------------------------

    result_pair!(
        old_list_get_visible_count,
        new_list_get_visible_count,
        ssx3_ee::s14::f_003ee558__generated,
        a_lobby_list_get_visible_count
    );

    #[test]
    fn lobby_list_get_visible_count_boundary() {
        const LIST: u32 = DATA + 0x11000;
        run_leaf(
            old_list_get_visible_count,
            new_list_get_visible_count,
            0x003e_e558,
            40,
            &|c, r, _seed| {
                fill(c, r, LIST, 0x48 / 4);
                c.g[A0][0] = sx(LIST);
                c.g[A1][0] = 0;
            },
        );
    }

    // --- Lobby_ListGetAt. ----------------------------------------------------------------------
    // Branches: null list (full zero); negative index (full 64-bit, including high-word
    // negative); count negative; index in bounds vs out of bounds; data word return.

    result_pair!(
        old_list_get_at,
        new_list_get_at,
        ssx3_ee::s14::f_003ee560__generated,
        a_lobby_list_get_at
    );

    #[test]
    fn lobby_list_get_at_boundary() {
        const LIST: u32 = DATA + 0x11000;
        const ENTRIES: u32 = DATA + 0x12000;
        const POOL: u32 = DATA + 0x13000;
        run_leaf(
            old_list_get_at,
            new_list_get_at,
            0x003e_e560,
            160,
            &|c, r, seed| {
                fill(c, r, LIST, 0x48 / 4);
                fill(c, r, ENTRIES, 0x40 / 4);
                fill(c, r, POOL, 0x80 / 4);
                let count = match seed % 6 {
                    0 => 0u32,
                    1 => 1,
                    2 => 2,
                    3 => 4,
                    4 => 0xffff_ffff,
                    _ => (r.next_u32() % 6) as u32,
                };
                for i in 0..4u32 {
                    put32(c, ENTRIES + 4 * i, POOL + 0x10 * i);
                }
                put32(c, LIST + LIST_ENTRY_COUNT, count);
                put32(c, LIST + LIST_ENTRIES, ENTRIES);
                let list = match seed % 8 {
                    0 => 0u64,
                    1 => ((r.next_u32() as u64) << 32) | sx(LIST) as u64,
                    _ => sx(LIST) as u64,
                };
                let index = match seed % 9 {
                    0 => 0u64,
                    1 => 1,
                    2 => 2,
                    3 => 3,
                    4 => 4,
                    5 => 0xffff_ffff_ffff_ffffu64,
                    6 => 0x0000_0000_ffff_ffffu64,
                    7 => 0xffff_ffff_0000_0001u64,
                    _ => 0x0000_0001_0000_0000u64,
                };
                c.g[A0][0] = list;
                c.g[A1][0] = index;
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
            },
        );
    }

    // --- Lobby_ListSetSort. --------------------------------------------------------------------
    // Branches: entry count <=0 (does not set sort dirty) and >0 (sets it); always stores the
    // comparator and the two sort arguments and returns 1.

    result_pair!(
        old_list_set_sort,
        new_list_set_sort,
        ssx3_ee::s14::f_003ee5a0__generated,
        a_lobby_list_set_sort
    );

    #[test]
    fn lobby_list_set_sort_boundary() {
        const LIST: u32 = DATA + 0x11000;
        run_leaf(
            old_list_set_sort,
            new_list_set_sort,
            0x003e_e5a0,
            64,
            &|c, r, seed| {
                fill(c, r, LIST, 0x48 / 4);
                let count = match seed % 5 {
                    0 => 0u32,
                    1 => 0xffff_ffff,
                    2 => 0x8000_0000,
                    3 => 1,
                    _ => r.next_u32(),
                };
                put32(c, LIST + LIST_ENTRY_COUNT, count);
                put32(c, LIST + LIST_SORT_DIRTY, r.next_u32());
                c.g[A0][0] = sx(LIST);
                c.g[A1][0] = sx(r.next_u32());
                c.g[A2][0] = sx(r.next_u32());
                c.g[A3][0] = sx(r.next_u32());
            },
        );
    }

    // --- Lobby_ListMarkDirty. ------------------------------------------------------------------
    // Branches: mark is zero / nonzero (including a high-word-only nonzero full register);
    // notify counter wraps to negative and to zero; returns positive check.

    result_pair!(
        old_list_mark_dirty,
        new_list_mark_dirty,
        ssx3_ee::s14::f_003ee600__generated,
        a_lobby_list_mark_dirty
    );

    #[test]
    fn lobby_list_mark_dirty_boundary() {
        const LIST: u32 = DATA + 0x11000;
        run_leaf(
            old_list_mark_dirty,
            new_list_mark_dirty,
            0x003e_e600,
            120,
            &|c, r, seed| {
                fill(c, r, LIST, 0x48 / 4);
                let notify =
                    [0u32, 1, 5, 0x7fff_ffff, 0xffff_ffff, 0x8000_0000][(seed % 6) as usize];
                put32(c, LIST + LIST_NOTIFY_DIRTY, notify);
                let mark = match seed % 7 {
                    0 => 0u64,
                    1 => 1,
                    2 => 0x0000_0001_0000_0000u64,
                    3 => u64::MAX,
                    4 => 0,
                    _ => (r.next_u32() as u64) << 32 | r.next_u32() as u64,
                };
                c.g[A0][0] = sx(LIST);
                c.g[A1][0] = mark;
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
            },
        );
    }

    // --- Lobby_ListSort. -----------------------------------------------------------------------
    // Branches: both dirty counters zero (and their 32-bit sum wrapping to zero); notify-only
    // path; sort path with zero entries (partition skipped) and nonzero entries; filter absent
    // (visible) or present with all visible / all hidden / mixed scripts (hidden scratch append
    // loop skipped, one and several copies); comparator absent or present (MergeSort called and
    // its t0 thunk journaled); both dirty flags cleared.

    result_pair!(
        old_list_sort,
        new_list_sort,
        ssx3_ee::s14::f_003ee620__generated,
        a_lobby_list_sort
    );

    #[test]
    fn lobby_list_sort_boundary() {
        const LIST: u32 = DATA + 0x11000;
        const ENTRIES: u32 = DATA + 0x12000;
        const POOL: u32 = DATA + 0x14000;
        run(
            old_list_sort,
            new_list_sort,
            0x003e_e620,
            320,
            &|c, r, seed| {
                fill(c, r, LIST, 0x48 / 4);
                fill(c, r, ENTRIES, 0x100 / 4);
                fill(c, r, POOL, 0x100 / 4);
                let variant = seed % 16;
                let (sort_dirty, notify_dirty, count, filter, compare, script): (
                    u32,
                    u32,
                    u32,
                    u32,
                    u32,
                    &[u32],
                ) = match variant {
                    0 => (0, 0, 2, 0, 0, &[0]),
                    1 => (0, 7, 2, 0, 0, &[0]),
                    2 => (1, 0, 0, 0, 0, &[0]),
                    3 => (1, 0, 0, 0, HASH_STR_CMP_NO_CASE, &[0]),
                    4 => (1, 0, 3, 0, 0, &[0]),
                    5 => (1, 0, 3, 0, HASH_STR_CMP_NO_CASE, &[0]),
                    6 => (1, 0, 4, 0x003e_e3e0, HASH_STR_CMP_NO_CASE, &[1, 1, 1, 1]),
                    7 => (1, 0, 4, 0x003e_e3e0, HASH_STR_CMP_NO_CASE, &[0, 0, 0, 0]),
                    8 => (1, 0, 4, 0x003e_e3e0, HASH_STR_CMP_NO_CASE, &[1, 0, 1, 0]),
                    9 => (1, 0, 5, 0x003e_e3e0, 0, &[0, 0, 1, 0xffff_ffff, 1]),
                    10 => (1, 5, 2, 0x003e_e3e0, HASH_STR_CMP_NO_CASE, &[1, 0]),
                    11 => (0x8000_0000, 0x8000_0000, 1, 0, 0, &[0]),
                    12 => (0x8000_0000, 0, 1, 0, 0, &[0]),
                    13 => (1, 0, 1, 0x003e_e3e0, 0, &[0]),
                    14 => (1, 0, 2, 0x003e_e3e0, 0, &[1, 1]),
                    _ => (1, 0, 3, 0x003e_e3e0, 0, &[0, 0, 0]),
                };
                put32(c, LIST + LIST_SORT_DIRTY, sort_dirty);
                put32(c, LIST + LIST_NOTIFY_DIRTY, notify_dirty);
                put32(c, LIST + LIST_ENTRY_COUNT, count);
                put32(c, LIST + LIST_VISIBLE_COUNT, r.next_u32());
                put32(c, LIST + LIST_ENTRIES, ENTRIES);
                put32(c, LIST + LIST_FILTER, filter);
                put32(c, LIST + LIST_FILTER_ARG0, r.next_u32());
                put32(c, LIST + LIST_FILTER_ARG1, r.next_u32());
                put32(c, LIST + LIST_COMPARE, compare);
                for i in 0..count.min(8) {
                    put32(c, ENTRIES + 4 * i, POOL + 0x10 * i);
                }
                set_filter_script(c, script);
                set_compare_script(c, &[1]);
                c.g[A0][0] = sx(LIST);
                c.g[A1][0] = 0;
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
            },
        );
    }

    // --- Lobby_ListSetHash. --------------------------------------------------------------------

    result_pair!(
        old_list_set_hash,
        new_list_set_hash,
        ssx3_ee::s14::f_003ee768__generated,
        a_lobby_list_set_hash
    );

    #[test]
    fn lobby_list_set_hash_boundary() {
        const LIST: u32 = DATA + 0x11000;
        run_leaf(
            old_list_set_hash,
            new_list_set_hash,
            0x003e_e768,
            48,
            &|c, r, _seed| {
                fill(c, r, LIST, 0x48 / 4);
                c.g[A0][0] = sx(LIST);
                c.g[A1][0] = sx(r.next_u32());
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
            },
        );
    }

    // --- Lobby_ListGetHash. --------------------------------------------------------------------

    result_pair!(
        old_list_get_hash,
        new_list_get_hash,
        ssx3_ee::s14::f_003ee770__generated,
        a_lobby_list_get_hash
    );

    #[test]
    fn lobby_list_get_hash_boundary() {
        const LIST: u32 = DATA + 0x11000;
        run_leaf(
            old_list_get_hash,
            new_list_get_hash,
            0x003e_e770,
            48,
            &|c, r, _seed| {
                fill(c, r, LIST, 0x48 / 4);
                c.g[A0][0] = sx(LIST);
                c.g[A1][0] = 0;
            },
        );
    }

    // --- Lobby_HashCreate. ---------------------------------------------------------------------
    // Branches: entry argument positive/negative/zero/full high word (choosing the returned and
    // forwarded full lane); bucket argument <=15/positive/noncanonical positive (stored low word
    // drives the bucket array size); header clear, bucket count store, bucket allocation and
    // clear, comparator store and the grow-pool call. (The `S2 <= 0` skip-grow branch is
    // unreachable: the effective entry count is 1 when the input is nonpositive and the input
    // itself when positive.)

    result_pair!(
        old_hash_create,
        new_hash_create,
        ssx3_ee::s14::f_003ee778__generated,
        a_lobby_hash_create
    );

    #[test]
    fn lobby_hash_create_boundary() {
        const HEADER: u32 = DATA + 0x11000;
        const BUCKETS: u32 = DATA + 0x12000;
        const GROW_FREE: u32 = DATA + 0x13000;
        run(
            old_hash_create,
            new_hash_create,
            0x003e_e778,
            100,
            &|c, r, seed| {
                fill(c, r, HEADER, 0x24 / 4);
                fill(c, r, BUCKETS, 0x100 / 4);
                set_alloc_script(c, &[HEADER, BUCKETS]);
                put32(c, CFG + CFG_HASH_GROW_RET, 0);
                put32(c, CFG + CFG_HASH_GROW_FREE, GROW_FREE);
                let entries = match seed % 6 {
                    0 => 0u64,
                    1 => u64::MAX,
                    2 => 1,
                    3 => 5,
                    4 => 0x0000_0002_0000_0003u64,
                    _ => sx(r.next_u32() & 0xff) as u64,
                };
                let buckets = match seed % 7 {
                    0 => 0u64,
                    1 => 15,
                    2 => 16,
                    3 => 20,
                    4 => u64::MAX,
                    5 => 0x0000_0001_0000_0008u64,
                    _ => 0x8000_0000_0000_0000u64,
                };
                c.g[A0][0] = entries;
                c.g[A1][0] = buckets;
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
            },
        );
    }

    // --- Lobby_HashDestroy. --------------------------------------------------------------------
    // Branches: no pool blocks; chains of one to three blocks; bucket array and header freed;
    // old v0 is the last free's answer.

    result_pair!(
        old_hash_destroy,
        new_hash_destroy,
        ssx3_ee::s14::f_003ee820__generated,
        a_lobby_hash_destroy
    );

    #[test]
    fn lobby_hash_destroy_boundary() {
        const HASH: u32 = DATA + 0x11000;
        const BUCKETS: u32 = DATA + 0x12000;
        const BLOCK1: u32 = DATA + 0x13000;
        const BLOCK2: u32 = DATA + 0x13100;
        const BLOCK3: u32 = DATA + 0x13200;
        run(
            old_hash_destroy,
            new_hash_destroy,
            0x003e_e820,
            120,
            &|c, r, seed| {
                fill(c, r, HASH, 0x24 / 4);
                put32(
                    c,
                    HASH + HASH_BUCKETS,
                    if seed % 5 == 0 { 0 } else { BUCKETS },
                );
                put32(c, BLOCK1, BLOCK2);
                put32(c, BLOCK2, BLOCK3);
                put32(c, BLOCK3, 0);
                match seed % 4 {
                    0 => put32(c, HASH + HASH_POOL_BLOCKS, 0),
                    1 => {
                        put32(c, BLOCK1, 0);
                        put32(c, HASH + HASH_POOL_BLOCKS, BLOCK1);
                    }
                    2 => {
                        put32(c, BLOCK2, 0);
                        put32(c, HASH + HASH_POOL_BLOCKS, BLOCK1);
                    }
                    _ => put32(c, HASH + HASH_POOL_BLOCKS, BLOCK1),
                }
                c.g[A0][0] = sx(HASH);
                c.g[A1][0] = 0;
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
            },
        );
    }

    // --- Lobby_HashGrowPool. -------------------------------------------------------------------
    // Branches: count nonpositive (uses one, returning one sign-extended), positive, full
    // positive with zero low word (allocates one entry and skips the link loop because the first
    // entry pointer equals the end); positive small values linking one or several entries (loop
    // continue and exit); MemAlloc failure returning all-ones in v0; pool block next and header
    // pool/free head updates.

    result_pair!(
        old_hash_grow_pool,
        new_hash_grow_pool,
        ssx3_ee::s14::f_003ee900__generated,
        a_lobby_hash_grow_pool
    );

    #[test]
    fn lobby_hash_grow_pool_boundary() {
        const HASH: u32 = DATA + 0x11000;
        const BLOCK: u32 = DATA + 0x30000;
        run(
            old_hash_grow_pool,
            new_hash_grow_pool,
            0x003e_e900,
            160,
            &|c, r, seed| {
                fill(c, r, HASH, 0x24 / 4);
                fill(c, r, BLOCK, 0x100 / 4);
                put32(
                    c,
                    HASH + HASH_POOL_BLOCKS,
                    if seed % 3 == 0 { 0 } else { r.next_u32() },
                );
                put32(
                    c,
                    HASH + HASH_FREE_HEAD,
                    if seed % 4 == 0 { 0 } else { r.next_u32() },
                );
                let count: u64 = match seed % 10 {
                    0 => 0,
                    1 => u64::MAX,
                    2 => 1,
                    3 => 2,
                    4 => 3,
                    5 => 8,
                    6 => 0x0000_0001_0000_0000u64,
                    7 => 0x0000_0001_0000_0003u64,
                    8 => 0xffff_ffff_ffff_fffeu64,
                    _ => (r.next_u32() % 10) as u64,
                };
                let fail = seed % 7 == 0;
                set_alloc_script(c, &[if fail { 0 } else { BLOCK }, BLOCK, BLOCK, BLOCK]);
                c.g[A0][0] = sx(HASH);
                c.g[A1][0] = count;
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
            },
        );
    }

    // --- Lobby_HashPopAny. ---------------------------------------------------------------------
    // Branches: empty table; occupied cursor bucket; empty cursor bucket scanning forward
    // (several empty buckets and wrap-around); bucket_count zero with the increment landing on
    // an occupied bucket; unlink, free-list push, count decrement and value return.

    result_pair!(
        old_hash_pop_any,
        new_hash_pop_any,
        ssx3_ee::s14::f_003ee9a0__generated,
        a_lobby_hash_pop_any
    );

    #[test]
    fn lobby_hash_pop_any_boundary() {
        const HASH: u32 = DATA + 0x11000;
        const BUCKETS: u32 = DATA + 0x12000;
        const POOL: u32 = DATA + 0x13000;
        run_leaf(
            old_hash_pop_any,
            new_hash_pop_any,
            0x003e_e9a0,
            180,
            &|c, r, seed| {
                fill(c, r, HASH, 0x24 / 4);
                fill(c, r, BUCKETS, 0x40 / 4);
                fill(c, r, POOL, 0x80 / 4);
                for i in 0..10u32 {
                    put32(c, BUCKETS + 4 * i, 0);
                }
                for i in 0..4u32 {
                    let e = POOL + 0x10 * i;
                    put32(c, e + HASH_ENTRY_NEXT, 0);
                }
                let variant = seed % 12;
                if variant == 0 {
                    put32(c, HASH + HASH_ENTRY_COUNT, 0);
                } else {
                    let (bucket_count, cursor, occupied_bucket, chain) = match variant {
                        1 => (4u32, 0u32, 0u32, 1u32),
                        2 => (4, 1, 3, 1),
                        3 => (5, 4, 0, 1),
                        4 => (3, 2, 2, 2),
                        5 => (1, 0, 0, 2),
                        6 => (7, 2, 6, 1),
                        7 => (0, 0, 1, 1),
                        8 => (5, 3, 1, 2),
                        9 => (4, 1, 2, 0),
                        10 => (2, 0, 0, 0),
                        _ => (6, 5, 0, 1),
                    };
                    // Variant 7 uses bucket_count 0 with an empty cursor bucket 0 and bucket 1 occupied.
                    let head_entry = POOL;
                    if chain == 2 {
                        put32(c, head_entry + HASH_ENTRY_NEXT, POOL + 0x10);
                    }
                    put32(c, BUCKETS + 4 * occupied_bucket, head_entry);
                    put32(c, HASH + HASH_BUCKET_COUNT, bucket_count);
                    put32(c, HASH + HASH_POP_BUCKET, cursor);
                    put32(c, HASH + HASH_BUCKETS, BUCKETS);
                    put32(c, HASH + HASH_ENTRY_COUNT, 1 + (seed % 3) as u32);
                    put32(
                        c,
                        HASH + HASH_FREE_HEAD,
                        if seed % 4 == 0 { 0 } else { POOL + 0x30 },
                    );
                }
                c.g[A0][0] = sx(HASH);
                c.g[A1][0] = 0;
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
            },
        );
    }

    // --- Lobby_HashString. ---------------------------------------------------------------------
    // Branches: empty string; nonempty strings skipping chars below '!' (controls, space, high
    // bytes) and folding chars >= '!', including lowercase masking; terminator loop; 31-bit mask;
    // positive, zero, negative and one bucket counts (signed remainder helper).

    result_pair!(
        old_hash_string,
        new_hash_string,
        ssx3_ee::s14::f_003eea48__generated,
        a_lobby_hash_string
    );

    #[test]
    fn lobby_hash_string_boundary() {
        const HASH: u32 = DATA + 0x11000;
        const TEXT: u32 = DATA + 0x12000;
        run_leaf(
            old_hash_string,
            new_hash_string,
            0x003e_ea48,
            220,
            &|c, r, seed| {
                fill(c, r, HASH, 0x24 / 4);
                fill(c, r, TEXT, 0x40 / 4);
                let texts: [&[u8]; 12] = [
                    b"",
                    b"a",
                    b"ABC",
                    b"abc",
                    b"Hello World!",
                    b"123",
                    b"!",
                    b" ",
                    b"\x01abc",
                    b"\x80abc",
                    b"A~z0",
                    b"\x01\x02\x03",
                ];
                put_cstr(c, TEXT, texts[seed as usize % texts.len()]);
                let bucket_count =
                    [1u32, 3, 16, 7, 0, 0xffff_ffff, 0x8000_0000, 31][((seed / 12) % 8) as usize];
                put32(c, HASH + HASH_BUCKET_COUNT, bucket_count);
                c.g[A0][0] = sx(HASH);
                c.g[A1][0] = sx(TEXT);
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
            },
        );
    }

    // --- Lobby_HashAddStr. ---------------------------------------------------------------------
    // Branches: free entry present; empty free list growing successfully (fake repopulates the
    // free head) or failing (returns all-ones in v0); grow request arithmetic for small and
    // wrapping entry counts; bucket head chain update and entry count increment.

    result_pair!(
        old_hash_add_str,
        new_hash_add_str,
        ssx3_ee::s14::f_003eeb30__generated,
        a_lobby_hash_add_str
    );

    #[test]
    fn lobby_hash_add_str_boundary() {
        const HASH: u32 = DATA + 0x11000;
        const BUCKETS: u32 = DATA + 0x12000;
        const ENTRY: u32 = DATA + 0x13000;
        const KEY: u32 = DATA + 0x14000;
        run(
            old_hash_add_str,
            new_hash_add_str,
            0x003e_eb30,
            180,
            &|c, r, seed| {
                fill(c, r, HASH, 0x24 / 4);
                fill(c, r, BUCKETS, 0x40 / 4);
                fill(c, r, ENTRY, 0x10 / 4);
                for i in 0..8u32 {
                    put32(c, BUCKETS + 4 * i, 0);
                }
                put_cstr(c, KEY, b"rider@ea");
                let variant = seed % 6;
                let (entry_count, free_head, grow_ret) = match variant {
                    0 => ((seed % 4) as u32, ENTRY, 0i32),
                    1 => ((seed % 4) as u32, 0, 0),
                    2 => ((seed % 4) as u32, 0, -1),
                    3 => (0x7fff_ffff, 0, 1),
                    4 => (r.next_u32(), 0, 1),
                    _ => (r.next_u32(), ENTRY, 0),
                };
                put32(c, HASH + HASH_ENTRY_COUNT, entry_count);
                put32(c, HASH + HASH_FREE_HEAD, free_head);
                put32(c, HASH + HASH_BUCKETS, BUCKETS);
                put32(c, CFG + CFG_HASH_INDEX, (seed % 8) as u32);
                put32(c, CFG + CFG_HASH_GROW_RET, grow_ret as u32);
                put32(c, CFG + CFG_HASH_GROW_FREE, ENTRY);
                c.g[A0][0] = sx(HASH);
                c.g[A1][0] = sx(KEY);
                c.g[A2][0] = sx(r.next_u32());
                c.g[A3][0] = 0;
            },
        );
    }

    // --- Lobby_HashReplaceStr. -----------------------------------------------------------------
    // Branches: empty bucket; match on the first entry; match after one/two chain steps;
    // exhausted chain (returns 0); old value sign-extended and replaced; new value low store.

    result_pair!(
        old_hash_replace_str,
        new_hash_replace_str,
        ssx3_ee::s14::f_003eebf8__generated,
        a_lobby_hash_replace_str
    );

    #[test]
    fn lobby_hash_replace_str_boundary() {
        const HASH: u32 = DATA + 0x11000;
        const BUCKETS: u32 = DATA + 0x12000;
        const POOL: u32 = DATA + 0x13000;
        const KEYS: u32 = DATA + 0x14000;
        run(
            old_hash_replace_str,
            new_hash_replace_str,
            0x003e_ebf8,
            160,
            &|c, r, seed| {
                fill(c, r, HASH, 0x24 / 4);
                fill(c, r, BUCKETS, 0x40 / 4);
                fill(c, r, POOL, 0x60 / 4);
                for i in 0..4u32 {
                    put32(c, BUCKETS + 4 * i, 0);
                    put32(c, KEYS + 0x20 * i, 0x4141_0000 + i);
                }
                let chain = match seed % 5 {
                    0 => 0usize,
                    1 => 1,
                    2 => 2,
                    3 => 3,
                    _ => 1 + (r.next_u32() % 3) as usize,
                };
                let head = if chain == 0 { 0 } else { POOL };
                put32(c, BUCKETS + 4 * (seed % 4), head);
                for i in 0..chain {
                    let e = POOL + 0x10 * i as u32;
                    let next = if i + 1 < chain {
                        POOL + 0x10 * (i + 1) as u32
                    } else {
                        0
                    };
                    put32(c, e + HASH_ENTRY_NEXT, next);
                    put32(c, e + HASH_ENTRY_VALUE, r.next_u32());
                    put32(c, e + HASH_ENTRY_KEY, KEYS + 0x20 * i as u32);
                }
                let found_at: Option<usize> = match seed % 4 {
                    0 => {
                        if chain >= 1 {
                            Some(0)
                        } else {
                            None
                        }
                    }
                    1 => {
                        if chain >= 2 {
                            Some(1)
                        } else {
                            None
                        }
                    }
                    2 => {
                        if chain >= 3 {
                            Some(2)
                        } else {
                            None
                        }
                    }
                    _ => None,
                };
                let mut script = [1u32; 8];
                if let Some(k) = found_at {
                    script[k.min(7)] = 0;
                }
                set_compare_script(c, &script);
                put32(c, HASH + HASH_BUCKETS, BUCKETS);
                put32(c, HASH + HASH_COMPARE, HASH_STR_CMP_NO_CASE);
                put32(c, HASH + HASH_ENTRY_COUNT, chain as u32);
                put32(c, CFG + CFG_HASH_INDEX, (seed % 4) as u32);
                c.g[A0][0] = sx(HASH);
                c.g[A1][0] = sx(KEYS + 0x40);
                c.g[A2][0] = sx(r.next_u32());
                c.g[A3][0] = 0;
            },
        );
    }

    // --- Lobby_HashFindStr. --------------------------------------------------------------------

    result_pair!(
        old_hash_find_str,
        new_hash_find_str,
        ssx3_ee::s14::f_003eec88__generated,
        a_lobby_hash_find_str
    );

    #[test]
    fn lobby_hash_find_str_boundary() {
        const HASH: u32 = DATA + 0x11000;
        const BUCKETS: u32 = DATA + 0x12000;
        const POOL: u32 = DATA + 0x13000;
        const KEYS: u32 = DATA + 0x14000;
        run(
            old_hash_find_str,
            new_hash_find_str,
            0x003e_ec88,
            160,
            &|c, r, seed| {
                fill(c, r, HASH, 0x24 / 4);
                fill(c, r, BUCKETS, 0x40 / 4);
                fill(c, r, POOL, 0x60 / 4);
                for i in 0..4u32 {
                    put32(c, BUCKETS + 4 * i, 0);
                    put32(c, KEYS + 0x20 * i, 0x4141_0000 + i);
                }
                let chain = match seed % 5 {
                    0 => 0usize,
                    1 => 1,
                    2 => 2,
                    3 => 3,
                    _ => 1 + (r.next_u32() % 3) as usize,
                };
                let head = if chain == 0 { 0 } else { POOL };
                put32(c, BUCKETS + 4 * (seed % 4), head);
                for i in 0..chain {
                    let e = POOL + 0x10 * i as u32;
                    let next = if i + 1 < chain {
                        POOL + 0x10 * (i + 1) as u32
                    } else {
                        0
                    };
                    put32(c, e + HASH_ENTRY_NEXT, next);
                    put32(c, e + HASH_ENTRY_VALUE, r.next_u32());
                    put32(c, e + HASH_ENTRY_KEY, KEYS + 0x20 * i as u32);
                }
                let found_at: Option<usize> = match seed % 4 {
                    0 => {
                        if chain >= 1 {
                            Some(0)
                        } else {
                            None
                        }
                    }
                    1 => {
                        if chain >= 2 {
                            Some(1)
                        } else {
                            None
                        }
                    }
                    2 => {
                        if chain >= 3 {
                            Some(2)
                        } else {
                            None
                        }
                    }
                    _ => None,
                };
                let mut script = [1u32; 8];
                if let Some(k) = found_at {
                    script[k.min(7)] = 0;
                }
                set_compare_script(c, &script);
                put32(c, HASH + HASH_BUCKETS, BUCKETS);
                put32(c, HASH + HASH_COMPARE, HASH_STR_CMP_NO_CASE);
                put32(c, HASH + HASH_ENTRY_COUNT, chain as u32);
                put32(c, CFG + CFG_HASH_INDEX, (seed % 4) as u32);
                c.g[A0][0] = sx(HASH);
                c.g[A1][0] = sx(KEYS + 0x40);
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
            },
        );
    }

    // --- Lobby_HashDelStr. ---------------------------------------------------------------------
    // Branches: empty bucket; found on first/middle/last entry; compare mismatch walks the chain
    // (link updated to the entry), exhausted chain returns 0; unlink updates bucket or previous
    // entry, recycles the entry at the free head, decrements the count and returns old value.

    result_pair!(
        old_hash_del_str,
        new_hash_del_str,
        ssx3_ee::s14::f_003eed08__generated,
        a_lobby_hash_del_str
    );

    #[test]
    fn lobby_hash_del_str_boundary() {
        const HASH: u32 = DATA + 0x11000;
        const BUCKETS: u32 = DATA + 0x12000;
        const POOL: u32 = DATA + 0x13000;
        const KEYS: u32 = DATA + 0x14000;
        run(
            old_hash_del_str,
            new_hash_del_str,
            0x003e_ed08,
            200,
            &|c, r, seed| {
                fill(c, r, HASH, 0x24 / 4);
                fill(c, r, BUCKETS, 0x40 / 4);
                fill(c, r, POOL, 0x60 / 4);
                for i in 0..9u32 {
                    put32(c, BUCKETS + 4 * i, 0);
                }
                for i in 0..5u32 {
                    put32(c, KEYS + 0x20 * i, 0x4242_0000 + i);
                }
                let chain = match seed % 5 {
                    0 => 0usize,
                    1 => 1,
                    2 => 2,
                    3 => 3,
                    _ => 1 + (r.next_u32() % 3) as usize,
                };
                let head = if chain == 0 { 0 } else { POOL };
                put32(c, BUCKETS + 4 * (seed % 4), head);
                for i in 0..chain {
                    let e = POOL + 0x10 * i as u32;
                    let next = if i + 1 < chain {
                        POOL + 0x10 * (i + 1) as u32
                    } else {
                        0
                    };
                    put32(c, e + HASH_ENTRY_NEXT, next);
                    put32(c, e + HASH_ENTRY_VALUE, r.next_u32());
                    put32(c, e + HASH_ENTRY_KEY, KEYS + 0x20 * i as u32);
                }
                let found_at: Option<usize> = match seed % 5 {
                    0 => {
                        if chain >= 1 {
                            Some(0)
                        } else {
                            None
                        }
                    }
                    1 => {
                        if chain >= 2 {
                            Some(1)
                        } else {
                            None
                        }
                    }
                    2 => {
                        if chain >= 3 {
                            Some(2)
                        } else {
                            None
                        }
                    }
                    3 => None,
                    _ => {
                        if chain >= 1 {
                            Some(chain - 1)
                        } else {
                            None
                        }
                    }
                };
                let mut script = [1u32; 8];
                if let Some(k) = found_at {
                    script[k.min(7)] = 0;
                }
                set_compare_script(c, &script);
                put32(c, HASH + HASH_BUCKETS, BUCKETS);
                put32(c, HASH + HASH_COMPARE, HASH_STR_CMP_NO_CASE);
                put32(c, HASH + HASH_ENTRY_COUNT, chain as u32);
                put32(
                    c,
                    HASH + HASH_FREE_HEAD,
                    if seed % 3 == 0 { 0 } else { POOL + 0x50 },
                );
                put32(c, CFG + CFG_HASH_INDEX, (seed % 4) as u32);
                c.g[A0][0] = sx(HASH);
                c.g[A1][0] = sx(KEYS + 0x60);
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
            },
        );
    }
}
