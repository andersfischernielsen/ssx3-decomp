//! `bucketman` (object system), native (`docs/plans/single-loop.md`, cluster n22, list
//! `list-n22-object-bucketman-1`): the process-list bucket manager, its linked-list getters,
//! the bucket purge/delete walks, the `ModObj` constructor and the bucket-array initializer.
//!
//! The `ProcessList`/bucket state stays in guest RAM at its real layout: `ProcessList`
//! `{ int count @ +0; sBucket* buckets @ +4 }`; each bucket is `0x44` bytes, starting with
//! `flags @ +0` and four `sBucketList` heads at `+4/+0x14/+0x24/+0x34`, each
//! `{ f0 @ +0; prev @ +4; next @ +8; vt @ +0xc }`. The bucket array allocation has the bucket
//! count at `buckets - 0x10`. Process nodes are `{ f0 @ +0; prev @ +4; next @ +8; vtable @ +0xc }`.
//! All fields are reached through the named offsets below.
//!
//! Calls into other guest functions stay `call_full` calls by address with whole 64-bit
//! argument lanes (same-unit calls included), so the call logs match the generated bodies'
//! and live argument lanes are forwarded unchanged.
//!
//! Floats: `ModObj_ctor` only stores the raw `1.0f` bits (`0x3f80_0000`) at `+0x24`; the old
//! `mtc1`/`swc1` pair is reproduced as a 32-bit store (no arithmetic). Not reproduced on
//! purpose: cycle charges, guest stack frames and saved registers, the incidental `v0` values
//! that are only register garbage (left untouched where the old body did not write `v0`), the
//! `f0`/`at`/LO/HI leftovers (the leaf `mult` address arithmetic is done as wrapping `u32`),
//! and event back-edge timing (native code charges no cycles; the
//! 60 Hz boundary fixtures never make an event due). The unreachable `n == 0` purge/delete
//! guards in the old bodies are kept as the equivalent non-null loop invariant. Kernel
//! services: none.

use crate::abi::{arg, arg64};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::events::{deliver_event_here, event_due};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::obj_node::{is_typed_node, node_flags, node_type, set_node_flags};
use ssx3_game_intersect::mod_state::ModPart;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const PROCESS_LIST_DELETE_PRIORITY: u32 = 0x0035_5118;
const PROCESS_LIST_FIRST: u32 = 0x0035_4ea8;
const PROCESS_LIST_NEXT: u32 = 0x0035_4ef8;
const GAME_PROCESS_DTOR: u32 = 0x0035_46c8;
const EA_MEM_FREE: u32 = 0x0031_7e98;
const OPERATOR_NEW_NAMED: u32 = 0x0031_7e30;
const WORLD_OBJ_CTOR: u32 = 0x0034_fb00;
const PROCESS_LIST_REMOVE: u32 = 0x0035_4e48;

// --- Guest data and offsets. -------------------------------------------------------------------

/// `ProcessList`: `count` and `buckets` pointer.
const PL_COUNT: u32 = 0x00;
const PL_BUCKETS: u32 = 0x04;

/// Bucket allocation header (`buckets - 0x10`) and element size.
const BUCKET_HEADER: u32 = 0x10;
const BUCKET_SIZE: u32 = 0x44;

/// Bucket fields: flags and four embedded list heads (`sBucket_3549E0`).
const BUCKET_FLAGS: u32 = 0x00;
const BUCKET_L0: u32 = 0x04;
const BUCKET_L1: u32 = 0x14;
const BUCKET_L2: u32 = 0x24;
const BUCKET_L3: u32 = 0x34;

/// `sBucketList` / process-node link fields.
const LIST_PREV: u32 = 0x04;
const LIST_NEXT: u32 = 0x08;
const LIST_VTABLE: u32 = 0x0c;

/// gcc 2.9x vtable slot layout: `{ i16 delta; i16; u32 fn }`.
const VSLOT_SIZE: u32 = 8;
const VSLOT_FN: u32 = 4;

/// GameProcess slots used here.
const SLOT_DTOR: u32 = 1;
const SLOT_SECTION_QUERY: u32 = 11;

/// Bucket list-head vtable installed by `ProcessList_Init`.
const BUCKET_LIST_VTABLE: u32 = 0x0049_1f00;

/// `operator new[]` tag for the bucket array (`D_004A4020`).
const BUCKET_ALLOC_TAG: u32 = 0x004a_4020;

/// `ModObj` vtable and fields.
const MOD_OBJ_VTABLE: u32 = 0x0049_1028;
const OBJ_VTABLE: u32 = 0x0c;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// `mBuckets + index * 0x44` (32-bit wrapping address arithmetic as the old bodies do).
#[inline]
fn bucket_at(c: &mut Cpu, list: u32, index: u32) -> u32 {
    let buckets = rd32(c, list.wrapping_add(PL_BUCKETS));
    buckets.wrapping_add(index.wrapping_mul(BUCKET_SIZE))
}

/// Load a link word (`lw`, sign-extended) and turn the list's sentinel address into null.
/// Also returns the difference of the two, which the originals leave in `a1`.
#[inline]
fn link_or_null(c: &mut Cpu, addr: u32, sentinel: u32) -> (u64, u64) {
    let v = c.lw(addr);
    let difference = v ^ sx(sentinel);
    (if difference == 0 { 0 } else { v }, difference)
}

// --- ProcessList_Shutdown. ---------------------------------------------------------------------

/// `void ProcessList_Shutdown(ProcessList* self)` (0x354b38): purge every priority bucket, then
/// destroy each bucket's four embedded list heads and free the bucket array, clearing `self`.
/// Returns the old body's `v0`: `0x44` when there was no bucket array, otherwise `EA_MemFree`'s
/// whole answer.
pub fn process_list_shutdown(c: &mut Cpu, this_full: u64) -> R<u64> {
    let this = this_full as u32;
    let count = rd32(c, this) as i32;
    if count > 0 {
        let mut i: u32 = 0;
        loop {
            call_full(
                c,
                PROCESS_LIST_DELETE_PRIORITY,
                [this_full, sx(i), 0, 0, 0, 0, 0, 0],
            )?;
            i = i.wrapping_add(1);
            let remaining = rd32(c, this) as i32;
            let more = ((i as i32) as i64) < (remaining as i64);
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, 0x0035_4b60);
            }
        }
    }

    let buckets = rd32(c, this.wrapping_add(PL_BUCKETS));
    let v0 = if buckets == 0 {
        0x44
    } else {
        let header_count = rd32(c, buckets.wrapping_sub(BUCKET_HEADER));
        let mut p = buckets.wrapping_add(header_count.wrapping_mul(BUCKET_SIZE));
        if buckets != p {
            p = p.wrapping_sub(BUCKET_SIZE);
            loop {
                for off in [0x34, 0x24, 0x14, 0x04] {
                    call_full(
                        c,
                        GAME_PROCESS_DTOR,
                        [sx(p.wrapping_add(off)), 2, 0, 0, 0, 0, 0, 0],
                    )?;
                }
                let reloaded = rd32(c, this.wrapping_add(PL_BUCKETS));
                let more = reloaded != p;
                p = p.wrapping_sub(BUCKET_SIZE);
                if !more {
                    break;
                }
                if event_due(c) {
                    deliver_event_here(c, 0x0035_4ba0);
                }
            }
        }
        let base = rd32(c, this.wrapping_add(PL_BUCKETS)).wrapping_sub(BUCKET_HEADER);
        call_full(c, EA_MEM_FREE, [sx(base), 0, 0, 0, 0, 0, 0, 0])?
    };
    c.sw(this, 0);
    c.sw(this.wrapping_add(PL_BUCKETS), 0);
    Ok(v0)
}

// --- ProcessList_Remove. -----------------------------------------------------------------------

/// `void ProcessList_Remove(ProcessList* self, void* entry)` (0x354e48): unlink a node whose
/// `prev` and `next` are both present from its doubly linked list. Returns `None` when `prev` is
/// null (the old body leaves `v0` untouched), otherwise the value the old body leaves in `v0`.
pub fn process_list_remove(c: &mut Cpu, entry: u32) -> R<Option<u64>> {
    let prev = c.lw(entry.wrapping_add(LIST_PREV));
    if prev != 0 {
        let next = c.lw(entry.wrapping_add(LIST_NEXT));
        if next != 0 {
            c.sw((next as u32).wrapping_add(LIST_PREV), prev);
            let next_again = c.lw(entry.wrapping_add(LIST_NEXT));
            let prev_again = c.lw(entry.wrapping_add(LIST_PREV));
            c.sw((prev_again as u32).wrapping_add(LIST_NEXT), next_again);
            return Ok(Some(prev_again));
        }
        return Ok(Some(next));
    }
    Ok(None)
}

// --- ProcessList_First / Last / Prev / PendingNext. --------------------------------------------

/// `void* ProcessList_First(ProcessList* list, uint index)` (0x354ea8): the active-list tail of
/// bucket `index`, or null at the `l1` sentinel.
pub fn process_list_first(c: &mut Cpu, list: u32, index: u32) -> R<u64> {
    Ok(first_link(c, list, index).0)
}

fn first_link(c: &mut Cpu, list: u32, index: u32) -> (u64, u64) {
    let slot = bucket_at(c, list, index);
    link_or_null(
        c,
        slot.wrapping_add(BUCKET_L0 + LIST_PREV),
        slot.wrapping_add(BUCKET_L1),
    )
}

/// `void* ProcessList_Last(ProcessList* list, uint index)` (0x354ed0): the active-list head of
/// bucket `index`, or null at the `l0` sentinel.
pub fn process_list_last(c: &mut Cpu, list: u32, index: u32) -> R<u64> {
    Ok(last_link(c, list, index).0)
}

fn last_link(c: &mut Cpu, list: u32, index: u32) -> (u64, u64) {
    let slot = bucket_at(c, list, index);
    link_or_null(
        c,
        slot.wrapping_add(BUCKET_L1 + LIST_NEXT),
        slot.wrapping_add(BUCKET_L0),
    )
}

/// `void* ProcessList_Prev(ProcessList* list, void* entry, uint index)` (0x354f20): the next link
/// of `entry` (0x354f20's `prev` helper reads `+8`), or null at the `l0` sentinel.
pub fn process_list_prev(c: &mut Cpu, list: u32, entry: u32, index: u32) -> R<u64> {
    let slot = bucket_at(c, list, index);
    let next = c.lw(entry.wrapping_add(LIST_NEXT));
    Ok(if next == sx(slot.wrapping_add(BUCKET_L0)) {
        0
    } else {
        next
    })
}

/// `void* ProcessList_PendingNext(ProcessList* list, void* entry, uint index)` (0x354f70): the
/// pending-list link at `entry + 4`, or null at the `l3` sentinel.
pub fn process_list_pending_next(c: &mut Cpu, list: u32, entry: u32, index: u32) -> R<u64> {
    let slot = bucket_at(c, list, index);
    let prev = c.lw(entry.wrapping_add(LIST_PREV));
    Ok(if prev == sx(slot.wrapping_add(BUCKET_L3)) {
        0
    } else {
        prev
    })
}

// --- ProcessList_SetSortedInsert. --------------------------------------------------------------

/// `void ProcessList_SetSortedInsert(ProcessList* list, uint index)` (0x355260): set bit 0 of
/// the bucket's flags word. Returns the old body's `v0` (`flags | 1`, sign-extended).
pub fn process_list_set_sorted_insert(c: &mut Cpu, list: u32, index: u32) -> R<u64> {
    let slot = bucket_at(c, list, index);
    let flags = rd32(c, slot.wrapping_add(BUCKET_FLAGS));
    let v = flags | 1;
    c.sw(slot.wrapping_add(BUCKET_FLAGS), v as u64);
    Ok(sx(v))
}

// --- ProcessList_DeletePriority (cBucketMan_purgeBucket). --------------------------------------

/// `void cBucketMan_purgeBucket(cBucketMan* self, int index)` (0x355118): for every node in the
/// bucket's active list, call the node's virtual slot 1 (`purge`/dtor) with flags 3 and the
/// slot's signed `this` delta. Returns the old body's `v0`: zero for an empty bucket, otherwise
/// the last virtual call's whole answer.
pub fn process_list_delete_priority(c: &mut Cpu, this_full: u64, index_full: u64) -> R<u64> {
    let mut v0 = call_full(
        c,
        PROCESS_LIST_FIRST,
        [this_full, index_full, 0, 0, 0, 0, 0, 0],
    )?;
    let mut node = v0;
    if node == 0 {
        return Ok(v0);
    }
    loop {
        let next = call_full(
            c,
            PROCESS_LIST_NEXT,
            [this_full, node, index_full, 0, 0, 0, 0, 0],
        )?;
        let node_lo = node as u32;
        if node != 0 {
            let vt = c.lw(node_lo.wrapping_add(LIST_VTABLE));
            let vt_lo = vt as u32;
            let slot = SLOT_DTOR * VSLOT_SIZE;
            let delta = c.lh(vt_lo.wrapping_add(slot));
            let target = rd32(c, vt_lo.wrapping_add(slot + VSLOT_FN));
            let this_arg = sx(node_lo.wrapping_add(delta as u32));
            v0 = call_full(c, target, [this_arg, 3, 0, 0, 0, 0, 0, 0])?;
        }
        node = next;
        if node == 0 {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, 0x0035_5150);
        }
    }
    Ok(v0)
}

// --- ProcessList_DeleteSectionObjects. ---------------------------------------------------------

/// `void ProcessList_DeleteSectionObjects(ProcessList* list, int index, int key)` (0x3551a8):
/// walk the bucket's active list, query each node's virtual slot 11, and delete (slot 1 with
/// flags 3) every node whose whole 64-bit answer equals `key`. Returns the old body's `v0`.
pub fn process_list_delete_section_objects(
    c: &mut Cpu,
    this_full: u64,
    index_full: u64,
    key_full: u64,
) -> R<u64> {
    let mut v0 = call_full(
        c,
        PROCESS_LIST_FIRST,
        [this_full, index_full, 0, 0, 0, 0, 0, 0],
    )?;
    let mut node = v0;
    if node == 0 {
        return Ok(v0);
    }
    loop {
        let next = call_full(
            c,
            PROCESS_LIST_NEXT,
            [this_full, node, index_full, 0, 0, 0, 0, 0],
        )?;
        let node_lo = node as u32;
        let vt = c.lw(node_lo.wrapping_add(LIST_VTABLE));
        let vt_lo = vt as u32;
        let slot = SLOT_SECTION_QUERY * VSLOT_SIZE;
        let delta = c.lh(vt_lo.wrapping_add(slot));
        let target = rd32(c, vt_lo.wrapping_add(slot + VSLOT_FN));
        let this_arg = sx(node_lo.wrapping_add(delta as u32));
        v0 = call_full(c, target, [this_arg, 0, 0, 0, 0, 0, 0, 0])?;

        if v0 != key_full {
            node = next;
        } else {
            if node != 0 {
                let vt2 = c.lw(node_lo.wrapping_add(LIST_VTABLE));
                let vt2_lo = vt2 as u32;
                let slot2 = SLOT_DTOR * VSLOT_SIZE;
                let delta2 = c.lh(vt2_lo.wrapping_add(slot2));
                let target2 = rd32(c, vt2_lo.wrapping_add(slot2 + VSLOT_FN));
                let this2 = sx(node_lo.wrapping_add(delta2 as u32));
                v0 = call_full(c, target2, [this2, 3, 0, 0, 0, 0, 0, 0])?;
            }
            node = next;
        }

        if node == 0 {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, 0x0035_51e8);
        }
    }
    Ok(v0)
}

// --- ModObj_ctor. ------------------------------------------------------------------------------

/// `ModObj* ModObj::ModObj(list, type, node)` (0x355280): run the `WorldObj` constructor with
/// all four incoming lanes, install the `ModObj` vtable, store `1.0f` at `+0x24`, set bit 0 of
/// the half-word at `+0x12`, clear `+0x1c/+0x20/+0x28`, and return `this`.
pub fn mod_obj_ctor(c: &mut Cpu, this_full: u64, a1: u64, a2: u64, a3: u64) -> R<u64> {
    let me = this_full as u32;
    call_full(c, WORLD_OBJ_CTOR, [this_full, a1, a2, a3, 0, 0, 0, 0])?;
    let flags = node_flags(c, me) | 1;
    c.sw(me.wrapping_add(OBJ_VTABLE), MOD_OBJ_VTABLE as u64);
    set_node_flags(c, me, flags);
    // A move node of a typed class owns its `ModPart` from here on; a failed allocation (null)
    // and the other classes keep the words in the block.
    if me != 0 && is_typed_node(node_type(c, me)) {
        c.object::<ModPart>(me).reset();
    } else {
        c.with_view(me, ModPart::reset);
    }
    Ok(this_full)
}

// --- ProcessList_Init. -------------------------------------------------------------------------

/// `void ProcessList_Init(ProcessList* self, int n)` (0x3549e0): allocate `n * 0x44 + 0x10`
/// bytes, store the count in the allocation header, construct every bucket (four list heads
/// with vtable `0x491f00` and zero links), store the bucket pointer and count in `self`, then
/// link each bucket's four lists to their sentinels and clear its flags. Returns the old body's
/// `v0`: the allocation pointer's whole answer for `n == 0`, otherwise zero.
pub fn process_list_init(c: &mut Cpu, this_full: u64, n_full: u64) -> R<u64> {
    let this = this_full as u32;
    let n_lo = n_full as u32;
    let size = sx(n_lo.wrapping_mul(BUCKET_SIZE).wrapping_add(BUCKET_HEADER));
    let alloc_full = call_full(
        c,
        OPERATOR_NEW_NAMED,
        [size, BUCKET_ALLOC_TAG as u64, 0, 0, 0, 0, 0, 0],
    )?;
    let alloc = alloc_full as u32;
    let bucket_base = alloc.wrapping_add(BUCKET_HEADER);
    c.sw(alloc, n_lo as u64);

    if n_full != 0 {
        let mut p = bucket_base;
        let mut remaining = n_lo;
        loop {
            c.sw(
                p.wrapping_add(BUCKET_L0 + LIST_VTABLE),
                BUCKET_LIST_VTABLE as u64,
            );
            c.sw(p.wrapping_add(BUCKET_L0 + LIST_PREV), 0);
            c.sw(p.wrapping_add(BUCKET_L0 + LIST_NEXT), 0);
            c.sw(
                p.wrapping_add(BUCKET_L1 + LIST_VTABLE),
                BUCKET_LIST_VTABLE as u64,
            );
            c.sw(p.wrapping_add(BUCKET_L1 + LIST_PREV), 0);
            c.sw(p.wrapping_add(BUCKET_L1 + LIST_NEXT), 0);
            c.sw(
                p.wrapping_add(BUCKET_L2 + LIST_VTABLE),
                BUCKET_LIST_VTABLE as u64,
            );
            c.sw(p.wrapping_add(BUCKET_L2 + LIST_PREV), 0);
            c.sw(p.wrapping_add(BUCKET_L2 + LIST_NEXT), 0);
            c.sw(
                p.wrapping_add(BUCKET_L3 + LIST_VTABLE),
                BUCKET_LIST_VTABLE as u64,
            );
            c.sw(p.wrapping_add(BUCKET_L3 + LIST_PREV), 0);
            c.sw(p.wrapping_add(BUCKET_L3 + LIST_NEXT), 0);
            remaining = remaining.wrapping_sub(1);
            p = p.wrapping_add(BUCKET_SIZE);
            if remaining == 0 {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, 0x0035_4a40);
            }
        }
    }

    c.sw(this.wrapping_add(PL_BUCKETS), sx(bucket_base));
    c.sw(this.wrapping_add(PL_COUNT), n_lo as u64);

    if (n_full as i64) > 0 {
        let mut offset: u32 = 0;
        let mut a2: u32 = 0;
        loop {
            let m = rd32(c, this.wrapping_add(PL_BUCKETS));
            a2 = a2.wrapping_add(1);
            let b = m.wrapping_add(offset);
            c.sw(
                b.wrapping_add(BUCKET_L0 + LIST_PREV),
                sx(b.wrapping_add(BUCKET_L1)),
            );

            let m = rd32(c, this.wrapping_add(PL_BUCKETS));
            let b = m.wrapping_add(offset);
            c.sw(b.wrapping_add(BUCKET_L0 + LIST_NEXT), 0);

            let m = rd32(c, this.wrapping_add(PL_BUCKETS));
            let b = m.wrapping_add(offset);
            c.sw(b.wrapping_add(BUCKET_L1 + LIST_PREV), 0);

            let m = rd32(c, this.wrapping_add(PL_BUCKETS));
            let b = m.wrapping_add(offset);
            c.sw(
                b.wrapping_add(BUCKET_L1 + LIST_NEXT),
                sx(b.wrapping_add(BUCKET_L0)),
            );

            let m = rd32(c, this.wrapping_add(PL_BUCKETS));
            let b = m.wrapping_add(offset);
            c.sw(
                b.wrapping_add(BUCKET_L2 + LIST_PREV),
                sx(b.wrapping_add(BUCKET_L3)),
            );

            let m = rd32(c, this.wrapping_add(PL_BUCKETS));
            let b = m.wrapping_add(offset);
            c.sw(b.wrapping_add(BUCKET_L2 + LIST_NEXT), 0);

            let m = rd32(c, this.wrapping_add(PL_BUCKETS));
            let b = m.wrapping_add(offset);
            c.sw(b.wrapping_add(BUCKET_L3 + LIST_PREV), 0);

            let m = rd32(c, this.wrapping_add(PL_BUCKETS));
            let b = m.wrapping_add(offset);
            c.sw(
                b.wrapping_add(BUCKET_L3 + LIST_NEXT),
                sx(b.wrapping_add(BUCKET_L2)),
            );

            let m = rd32(c, this.wrapping_add(PL_BUCKETS));
            let b = m.wrapping_add(offset);
            c.sw(b.wrapping_add(BUCKET_FLAGS), 0);

            let count = rd32(c, this.wrapping_add(PL_COUNT)) as i32 as i64;
            let more = ((a2 as i32) as i64) < count;
            offset = offset.wrapping_add(BUCKET_SIZE);
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, 0x0035_4a90);
            }
        }
    }

    Ok(if n_full == 0 { alloc_full } else { 0 })
}

// --- ProcessList_RemoveAndUnlink. --------------------------------------------------------------

/// `void ProcessList_RemoveAndUnlink(ProcessList* list, GameProcess* p)` (0x354e78): call
/// `ProcessList_Remove` with both incoming lanes, then clear `p`'s next and prev links. Returns
/// the callee's whole `v0`.
pub fn process_list_remove_and_unlink(c: &mut Cpu, this_full: u64, node_full: u64) -> R<u64> {
    let v0 = call_full(
        c,
        PROCESS_LIST_REMOVE,
        [this_full, node_full, 0, 0, 0, 0, 0, 0],
    )?;
    let p = node_full as u32;
    c.sw(p.wrapping_add(LIST_NEXT), 0);
    c.sw(p.wrapping_add(LIST_PREV), 0);
    Ok(v0)
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_opt_u64(c: &mut Cpu, ra: u64, r: R<Option<u64>>) {
    if let Ok(v) = r {
        if let Some(x) = v {
            c.g[V0][0] = x;
        }
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_process_list_shutdown(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = process_list_shutdown(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_process_list_remove(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = process_list_remove(c, arg(c, 1));
    done_opt_u64(c, ra, r);
}

/// Return a link, with the difference in `a1`: the next callee can see it.
fn done_link(c: &mut Cpu, ra: u64, (link, difference): (u64, u64)) {
    c.g[A1][0] = difference;
    done_u64(c, ra, Ok(link));
}

fn a_process_list_first(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = first_link(c, arg(c, 0), arg(c, 1));
    done_link(c, ra, r);
}

fn a_process_list_last(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = last_link(c, arg(c, 0), arg(c, 1));
    done_link(c, ra, r);
}

/// The original works out the bucket's offset in `a2`, and the next callee can see it.
fn leave_bucket_offset(c: &mut Cpu, index: u32) {
    c.g[A2][0] = sx(index.wrapping_mul(BUCKET_SIZE));
}

fn a_process_list_prev(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let index = arg(c, 2);
    let r = process_list_prev(c, arg(c, 0), arg(c, 1), index);
    leave_bucket_offset(c, index);
    done_u64(c, ra, r);
}

fn a_process_list_pending_next(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let index = arg(c, 2);
    let r = process_list_pending_next(c, arg(c, 0), arg(c, 1), index);
    leave_bucket_offset(c, index);
    done_u64(c, ra, r);
}

fn a_process_list_delete_priority(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = process_list_delete_priority(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_process_list_delete_section_objects(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = process_list_delete_section_objects(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_process_list_set_sorted_insert(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = process_list_set_sorted_insert(c, arg(c, 0), arg(c, 1));
    done_u64(c, ra, r);
}

fn a_mod_obj_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = mod_obj_ctor(c, arg64(c, 0), arg64(c, 1), arg64(c, 2), arg64(c, 3));
    done_u64(c, ra, r);
}

fn a_process_list_init(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = process_list_init(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_process_list_remove_and_unlink(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = process_list_remove_and_unlink(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0035_4b38, a_process_list_shutdown, "ProcessList_Shutdown"),
    (0x0035_4e48, a_process_list_remove, "ProcessList_Remove"),
    (0x0035_4ea8, a_process_list_first, "ProcessList_First"),
    (0x0035_4ed0, a_process_list_last, "ProcessList_Last"),
    (0x0035_4f20, a_process_list_prev, "ProcessList_Prev"),
    (
        0x0035_4f70,
        a_process_list_pending_next,
        "ProcessList_PendingNext",
    ),
    (
        0x0035_5118,
        a_process_list_delete_priority,
        "ProcessList_DeletePriority",
    ),
    (
        0x0035_51a8,
        a_process_list_delete_section_objects,
        "ProcessList_DeleteSectionObjects",
    ),
    (
        0x0035_5260,
        a_process_list_set_sorted_insert,
        "ProcessList_SetSortedInsert",
    ),
    (0x0035_5280, a_mod_obj_ctor, "ModObj_ctor"),
    (0x0035_49e0, a_process_list_init, "ProcessList_Init"),
    (
        0x0035_4e78,
        a_process_list_remove_and_unlink,
        "ProcessList_RemoveAndUnlink",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::maybe_stale;
    use crate::difftest::{DATA, Rng, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};
    use ssx3_ee_rt::cpu::sx;

    /// The typed words as the guest lays them out.
    const MOD_FIELD_1C: u32 = 0x1c;
    const MOD_FIELD_20: u32 = 0x20;
    const MOD_SCALE: u32 = 0x24;
    const MOD_FIELD_28: u32 = 0x28;

    /// This module's gate word and magic (`target/gate/native/n22/gates.tsv` row `bucketman`).
    const GATE: u32 = DATA + 0x2b10;
    const MAGIC: u32 = 0x5e22_0002;

    /// `v0` result word and fake configuration.
    const RESULT: u32 = DATA + 0x50000;
    const CFG: u32 = DATA + 0x50100;
    const CFG_FREE_RET: u32 = CFG;
    const CFG_ALLOC_RET: u32 = CFG + 8;
    const CFG_FLAGS: u32 = CFG + 0x10;
    const CFG_WORLD_RET: u32 = CFG + 0x18;
    const CFG_REMOVE_RET: u32 = CFG + 0x20;

    // Fixture objects: DATA + 0x40000 .. 0x4ffff.
    const PL: u32 = DATA + 0x40000;
    const BUCKETS: u32 = DATA + 0x41000;
    const NODE_A: u32 = DATA + 0x42000;
    const NODE_B: u32 = DATA + 0x42100;
    const NODE_C: u32 = DATA + 0x42200;
    const VT: u32 = DATA + 0x43000;
    const ALLOC: u32 = DATA + 0x44000;
    const SELF: u32 = DATA + 0x45000;
    const NODE_REMOVE: u32 = DATA + 0x45100;

    /// Synthetic vtable targets (miss hook); kept outside all translated code.
    const Q_TARGET: u32 = DATA + 0x35000;
    const P_TARGET: u32 = DATA + 0x35040;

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

    /// What `fake_det` answers on its `n`th miss at synthetic `target`.
    fn miss_answer(n: u64, target: u32) -> u64 {
        DATA as u64 + (fakes::mix((n << 32) ^ target as u64) & 0x3fff0)
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write64(RESULT, 0);
        for i in 0..0x40u32 {
            c.bus.write32(CFG + 4 * i, 0);
        }
        arm(c);
        r
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident |$c:ident| $body:expr;)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c, prev_cell($name), ssx3_ee::$shard::$gen);
                    }
                    $body
                }
            )*

            fn arm(c: &mut Cpu) {
                static ONCE: std::sync::Once = std::sync::Once::new();
                ONCE.call_once(|| {
                    $(
                        hook(
                            std::ptr::addr_of_mut!(ssx3_ee::$shard::$slot),
                            $name,
                            prev_cell($name),
                        );
                    )*
                });
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_process_list_delete_priority s11 OVERRIDE_00355118 f_00355118__generated |c| {
            c.g[V0][0] = 0;
            c.pc = c.g[RA][0] as u32;
        };
        fake_game_process_dtor s11 OVERRIDE_003546C8 f_003546c8__generated |c| {
            c.g[V0][0] = 0;
            c.pc = c.g[RA][0] as u32;
        };
        fake_ea_mem_free s10 OVERRIDE_00317E98 f_00317e98__generated |c| {
            c.g[V0][0] = c.bus.read64(CFG + CFG_FREE_RET);
            c.pc = c.g[RA][0] as u32;
        };
        fake_operator_new_named s10 OVERRIDE_00317E30 f_00317e30__generated |c| {
            c.g[V0][0] = c.bus.read64(CFG + CFG_ALLOC_RET);
            c.pc = c.g[RA][0] as u32;
        };
        fake_world_obj_ctor s11 OVERRIDE_0034FB00 f_0034fb00__generated |c| {
            let me = c.g[A0][0] as u32;
            let flags = c.bus.read32(CFG + CFG_FLAGS) as u16;
            c.bus.write16(me.wrapping_add(0x12), flags);
            c.bus.write32(me.wrapping_add(OBJ_VTABLE), 0xdead_0000);
            // The words of a part that a test left live: written behind its back.
            c.bus.set_ram_u32(me.wrapping_add(MOD_SCALE), 0xdead_0001);
            c.bus.set_ram_u32(me.wrapping_add(MOD_FIELD_1C), 0xdead_0002);
            c.bus.set_ram_u32(me.wrapping_add(MOD_FIELD_20), 0xdead_0003);
            c.bus.set_ram_u32(me.wrapping_add(MOD_FIELD_28), 0xdead_0004);
            c.g[V0][0] = c.bus.read64(CFG + CFG_WORLD_RET);
            c.pc = c.g[RA][0] as u32;
        };
        fake_process_list_remove s11 OVERRIDE_00354E48 f_00354e48__generated |c| {
            c.g[V0][0] = c.bus.read64(CFG + CFG_REMOVE_RET);
            c.pc = c.g[RA][0] as u32;
        };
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

    /// [`pair!`] for the getters, which also leave something in `a1` or `a2`.
    macro_rules! getter_pair {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                journal_getter(c);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
                journal_getter(c);
            }
        };
    }

    fn journal_getter(c: &mut Cpu) {
        for (i, r) in (0..).zip([V0, A1, A2]) {
            let v = c.g[r][0];
            c.bus.write64(RESULT + 8 * i, v);
        }
    }

    fn setup_bucket(c: &mut Cpu, r: &mut Rng, index: u32) -> u32 {
        fill(c, r, PL, 8);
        fill(c, r, BUCKETS, (4 * BUCKET_SIZE) / 4);
        put32(c, PL + PL_BUCKETS, BUCKETS);
        BUCKETS.wrapping_add(index * BUCKET_SIZE)
    }

    // --- ProcessList_Shutdown. ----------------------------------------------------------------
    // Branches: count negative/zero (skip purge loop), positive counts (1..3 purge calls with
    // the i argument), no bucket array (v0 = 0x44) and bucket arrays of 0..3 buckets (all four
    // GameProcess_dtor calls per bucket at +0x34/+0x24/+0x14/+0x04 in order, then EA_MemFree of
    // buckets - 0x10 with its whole return), self pointer high bits forwarded whole.

    pair!(
        old_shutdown,
        new_shutdown,
        ssx3_ee::s11::f_00354b38__generated,
        a_process_list_shutdown
    );

    #[test]
    fn process_list_shutdown_boundary() {
        fakes::boundary(old_shutdown, new_shutdown, 60, &|c, seed| {
            let mut r = prepare(c, seed, 0x0035_4b38);
            fill(c, &mut r, PL, 8);
            let count = match seed % 6 {
                0 => -1i32,
                1 => 0,
                2 => 1,
                3 => 2,
                4 => 3,
                _ => (r.next_u32() % 4) as i32,
            };
            put32(c, PL + PL_COUNT, count as u32);
            if seed % 5 == 0 {
                put32(c, PL + PL_BUCKETS, 0);
            } else {
                let header = (seed / 5) % 4;
                put32(c, BUCKETS.wrapping_sub(BUCKET_HEADER), header);
                fill(c, &mut r, BUCKETS, (4 * BUCKET_SIZE) / 4);
                put32(c, PL + PL_BUCKETS, BUCKETS);
            }
            let free_ret = match seed % 4 {
                0 => 0,
                1 => u64::MAX,
                2 => 0x1234_5678_9abc_def0,
                _ => full64(&mut r),
            };
            put64(c, CFG + CFG_FREE_RET, free_ret);
            c.g[A0][0] = high_bits(&mut r, seed) | PL as u64;
        });
    }

    // --- ProcessList_Remove. ------------------------------------------------------------------
    // Branches: prev null (v0 untouched), prev present/next null (v0 = 0), both present (both
    // link stores and v0 = prev), and a next pointer aliasing entry + 4 so the old body's reload
    // of entry + 8/+4 sees the first store.

    pair!(
        old_remove,
        new_remove,
        ssx3_ee::s11::f_00354e48__generated,
        a_process_list_remove
    );

    #[test]
    fn process_list_remove_boundary() {
        fakes::boundary_mapped(
            old_remove,
            new_remove,
            40,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0035_4e48);
                fill(c, &mut r, NODE_A, 0x20 / 4);
                fill(c, &mut r, NODE_B, 0x20 / 4);
                fill(c, &mut r, NODE_C, 0x20 / 4);
                let (prev, next) = match seed % 5 {
                    0 => (0, if seed % 2 == 0 { 0 } else { NODE_C }),
                    1 => (NODE_B, 0),
                    2 => (NODE_B, NODE_C),
                    3 => (NODE_C, NODE_B),
                    _ => (NODE_B, NODE_A + 4),
                };
                put32(c, NODE_A + LIST_PREV, prev);
                put32(c, NODE_A + LIST_NEXT, next);
                c.g[A1][0] = high_bits(&mut r, seed) | NODE_A as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- ProcessList_First. -------------------------------------------------------------------
    // Branches: head == l1 sentinel (returns 0), head != sentinel (returns the sign-extended
    // loaded word, including a negative-looking pointer).

    getter_pair!(
        old_first,
        new_first,
        ssx3_ee::s11::f_00354ea8__generated,
        a_process_list_first
    );

    #[test]
    fn process_list_first_boundary() {
        fakes::boundary_mapped(
            old_first,
            new_first,
            40,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0035_4ea8);
                let index = (seed % 4) as u32;
                let slot = setup_bucket(c, &mut r, index);
                let sentinel = slot + BUCKET_L1;
                let v = match seed % 5 {
                    0 => sentinel,
                    4 => 0,
                    1 => 0x8000_0000 | (NODE_B & 0xffff),
                    2 => NODE_C,
                    _ => r.next_u32(),
                };
                put32(c, slot + BUCKET_L0 + LIST_PREV, v);
                c.g[A0][0] = high_bits(&mut r, seed) | PL as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | index as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- ProcessList_Last. --------------------------------------------------------------------
    // Branches: tail == l0 sentinel (returns 0), tail != sentinel (sign-extended word).

    getter_pair!(
        old_last,
        new_last,
        ssx3_ee::s11::f_00354ed0__generated,
        a_process_list_last
    );

    #[test]
    fn process_list_last_boundary() {
        fakes::boundary_mapped(
            old_last,
            new_last,
            40,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0035_4ed0);
                let index = (seed % 4) as u32;
                let slot = setup_bucket(c, &mut r, index);
                let sentinel = slot + BUCKET_L0;
                let v = match seed % 5 {
                    0 => sentinel,
                    4 => 0,
                    1 => 0xffff_ffff,
                    2 => NODE_B,
                    _ => r.next_u32(),
                };
                put32(c, slot + BUCKET_L1 + LIST_NEXT, v);
                c.g[A0][0] = high_bits(&mut r, seed) | PL as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | index as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- ProcessList_Prev. --------------------------------------------------------------------
    // Branches: node + 8 == l0 sentinel (returns 0), otherwise sign-extended node + 8.

    getter_pair!(
        old_prev,
        new_prev,
        ssx3_ee::s11::f_00354f20__generated,
        a_process_list_prev
    );

    #[test]
    fn process_list_prev_boundary() {
        fakes::boundary_mapped(
            old_prev,
            new_prev,
            40,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0035_4f20);
                let index = (seed % 4) as u32;
                let slot = setup_bucket(c, &mut r, index);
                let sentinel = slot + BUCKET_L0;
                fill(c, &mut r, NODE_A, 0x10 / 4);
                let v = match seed % 4 {
                    0 => sentinel,
                    1 => 0x8000_0000,
                    2 => NODE_B,
                    _ => r.next_u32(),
                };
                put32(c, NODE_A + LIST_NEXT, v);
                c.g[A0][0] = high_bits(&mut r, seed) | PL as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 3) | NODE_A as u64;
                c.g[A2][0] = high_bits(&mut r, seed / 2) | index as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- ProcessList_PendingNext. -------------------------------------------------------------
    // Branches: node + 4 == l3 sentinel (returns 0), otherwise the sign-extended node + 4.

    getter_pair!(
        old_pending_next,
        new_pending_next,
        ssx3_ee::s11::f_00354f70__generated,
        a_process_list_pending_next
    );

    #[test]
    fn process_list_pending_next_boundary() {
        fakes::boundary_mapped(
            old_pending_next,
            new_pending_next,
            40,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0035_4f70);
                let index = (seed % 4) as u32;
                let slot = setup_bucket(c, &mut r, index);
                let sentinel = slot + BUCKET_L3;
                fill(c, &mut r, NODE_A, 0x10 / 4);
                let v = match seed % 4 {
                    0 => sentinel,
                    1 => 0xffff_ffff,
                    2 => NODE_C,
                    _ => r.next_u32(),
                };
                put32(c, NODE_A + LIST_PREV, v);
                c.g[A0][0] = high_bits(&mut r, seed) | PL as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 3) | NODE_A as u64;
                c.g[A2][0] = high_bits(&mut r, seed / 2) | index as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// Only the adapters touch the argument registers, so Rust callers keep theirs.
    #[test]
    fn getters_leave_the_argument_registers_alone() {
        let getters: [fn(&mut Cpu) -> R<u64>; 4] = [
            |c| process_list_first(c, PL, 1),
            |c| process_list_last(c, PL, 1),
            |c| process_list_prev(c, PL, NODE_A, 1),
            |c| process_list_pending_next(c, PL, NODE_A, 1),
        ];
        for (seed, getter) in (0..).zip(getters) {
            let mut c = crate::difftest::fresh();
            let mut r = prepare(&mut c, seed, 0x0035_4ea8);
            setup_bucket(&mut c, &mut r, 1);
            let before = c.g;
            assert!(getter(&mut c).is_ok());
            assert!(before == c.g, "getter {seed}");
        }
    }

    // --- ProcessList_DeletePriority. ----------------------------------------------------------
    // Branches: empty bucket (First returns 0, no virtual call), 1..3 nodes, slot delta 0/+/-/
    // boundaries, virtual target synthetic miss, whole self/index lanes forwarded through
    // First/Next and v0 = last virtual answer. The old non-null guard before the purge call is
    // always true for nodes yielded by the loop.

    pair!(
        old_delete_priority,
        new_delete_priority,
        ssx3_ee::s11::f_00355118__generated,
        a_process_list_delete_priority
    );

    #[test]
    fn process_list_delete_priority_boundary() {
        fakes::boundary(old_delete_priority, new_delete_priority, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x0035_5118);
            fill(c, &mut r, PL, 8);
            fill(c, &mut r, VT, 0x20 / 4);
            fill(c, &mut r, NODE_A, 0x20 / 4);
            fill(c, &mut r, NODE_B, 0x20 / 4);
            fill(c, &mut r, NODE_C, 0x20 / 4);
            let index = (seed % 4) as u32;
            let slot = setup_bucket(c, &mut r, index);
            let sentinel = slot + BUCKET_L1;
            let delta = match (seed / 4) % 6 {
                0 => 0i16,
                1 => 4,
                2 => -4,
                3 => 0x7ffc,
                4 => i16::MIN,
                _ => (r.next_u32() as i16) & !3,
            };
            put16(c, VT + SLOT_DTOR as u32 * VSLOT_SIZE, delta as u16);
            put32(
                c,
                VT + SLOT_DTOR as u32 * VSLOT_SIZE + VSLOT_FN,
                fakes::FAKE,
            );
            let count = ((seed / 3) % 4) as u32;
            let nodes = [NODE_A, NODE_B, NODE_C];
            for n in 0..count {
                put32(c, nodes[n as usize] + LIST_VTABLE, VT);
            }
            if count == 0 {
                put32(c, slot + BUCKET_L0 + LIST_PREV, sentinel);
            } else {
                put32(c, slot + BUCKET_L0 + LIST_PREV, nodes[0]);
                for n in 0..count {
                    let next = if n + 1 < count {
                        nodes[(n + 1) as usize]
                    } else {
                        sentinel
                    };
                    put32(c, nodes[n as usize] + LIST_PREV, next);
                }
            }
            c.g[A0][0] = high_bits(&mut r, seed) | PL as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | index as u64;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- ProcessList_DeleteSectionObjects. ----------------------------------------------------
    // Branches: empty list; single mismatch; first node matches (purge slot 1 with flags 3) and
    // second mismatches; two mismatches; first mismatches and second matches; whole 64-bit key
    // comparison where only the high word differs (no purge). Slot deltas cover 0/+/−/bounds.

    pair!(
        old_delete_section_objects,
        new_delete_section_objects,
        ssx3_ee::s11::f_003551a8__generated,
        a_process_list_delete_section_objects
    );

    #[test]
    fn process_list_delete_section_objects_boundary() {
        fakes::boundary(
            old_delete_section_objects,
            new_delete_section_objects,
            96,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0035_51a8);
                fill(c, &mut r, PL, 8);
                fill(c, &mut r, VT, 0x70 / 4);
                fill(c, &mut r, NODE_A, 0x20 / 4);
                fill(c, &mut r, NODE_B, 0x20 / 4);
                fill(c, &mut r, NODE_C, 0x20 / 4);
                let index = (seed % 4) as u32;
                let slot = setup_bucket(c, &mut r, index);
                let sentinel = slot + BUCKET_L1;
                let delta_q = match (seed / 2) % 5 {
                    0 => 0i16,
                    1 => 4,
                    2 => -4,
                    3 => 0x7ffc,
                    _ => i16::MIN,
                };
                let delta_p = match (seed / 3) % 4 {
                    0 => 0i16,
                    1 => -8,
                    2 => 0x7ffc,
                    _ => i16::MIN,
                };
                put16(
                    c,
                    VT + SLOT_SECTION_QUERY as u32 * VSLOT_SIZE,
                    delta_q as u16,
                );
                put32(
                    c,
                    VT + SLOT_SECTION_QUERY as u32 * VSLOT_SIZE + VSLOT_FN,
                    Q_TARGET,
                );
                put16(c, VT + SLOT_DTOR as u32 * VSLOT_SIZE, delta_p as u16);
                put32(c, VT + SLOT_DTOR as u32 * VSLOT_SIZE + VSLOT_FN, P_TARGET);
                let (count, key) = match seed % 6 {
                    0 => (0u32, 0u64),
                    1 => (1, 1),
                    2 => (2, miss_answer(0, Q_TARGET)),
                    3 => (2, 1),
                    4 => (2, miss_answer(1, Q_TARGET)),
                    _ => (1, miss_answer(0, Q_TARGET) | 0x0000_0001_0000_0000),
                };
                let nodes = [NODE_A, NODE_B, NODE_C];
                for n in 0..count {
                    put32(c, nodes[n as usize] + LIST_VTABLE, VT);
                }
                if count == 0 {
                    put32(c, slot + BUCKET_L0 + LIST_PREV, sentinel);
                } else {
                    put32(c, slot + BUCKET_L0 + LIST_PREV, nodes[0]);
                    for n in 0..count {
                        let next = if n + 1 < count {
                            nodes[(n + 1) as usize]
                        } else {
                            sentinel
                        };
                        put32(c, nodes[n as usize] + LIST_PREV, next);
                    }
                }
                c.g[A0][0] = high_bits(&mut r, seed) | PL as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | index as u64;
                c.g[A2][0] = key;
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- ProcessList_SetSortedInsert. ---------------------------------------------------------
    // Straight-line: flags bit 0 clear/set and sign-bit set; returns sign-extended flags | 1.

    pair!(
        old_set_sorted_insert,
        new_set_sorted_insert,
        ssx3_ee::s11::f_00355260__generated,
        a_process_list_set_sorted_insert
    );

    #[test]
    fn process_list_set_sorted_insert_boundary() {
        fakes::boundary_mapped(
            old_set_sorted_insert,
            new_set_sorted_insert,
            40,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0035_5260);
                let index = (seed % 4) as u32;
                let slot = setup_bucket(c, &mut r, index);
                let flags = match seed % 5 {
                    0 => 0,
                    1 => 1,
                    2 => 0xffff_fffe,
                    3 => 0x8000_0000,
                    _ => r.next_u32(),
                };
                put32(c, slot + BUCKET_FLAGS, flags);
                c.g[A0][0] = high_bits(&mut r, seed) | PL as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | index as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- ModObj_ctor. -------------------------------------------------------------------------
    // Straight-line: WorldObj_ctor gets all four whole incoming lanes; the fake mutates the
    // target fields after the call, then ModObj_ctor installs the vtable, 1.0f bits, ORs bit 0
    // into the post-call half-word flags and clears the three zero fields; returns this whole.

    pair!(
        old_mod_obj_ctor,
        new_mod_obj_ctor,
        ssx3_ee::s11::f_00355280__generated,
        a_mod_obj_ctor
    );

    #[test]
    fn mod_obj_ctor_boundary() {
        fakes::boundary(old_mod_obj_ctor, new_mod_obj_ctor, 48, &|c, seed| {
            let mut r = prepare(c, seed, 0x0035_5280);
            fill(c, &mut r, SELF, 0x40 / 4);
            let flags = match seed % 5 {
                0 => 0u32,
                1 => 1,
                2 => 0xfffe,
                3 => 0x8000,
                _ => r.next_u32() & 0xffff,
            };
            put32(c, CFG + CFG_FLAGS, flags);
            put64(c, CFG + CFG_WORLD_RET, full64(&mut r));
            c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
            maybe_stale::<ModPart>(c, &mut r, SELF);
        });
    }

    /// An allocation that failed: the words land at address zero as before, and no object does.
    #[test]
    fn a_null_mod_obj_is_not_adopted() {
        let mut c = crate::difftest::fresh();
        prepare(&mut c, 0, 0x0035_5280);
        for at in [0x1c, 0x20, 0x28] {
            put32(&mut c, at, 5);
        }
        mod_obj_ctor(&mut c, 0, 0, 0, 0).unwrap();
        let words = [0x1c, 0x20, 0x24, 0x28].map(|at| c.bus.read32(at));
        assert_eq!(words, [0, 0, 1.0f32.to_bits(), 0]);
        assert!(c.live_object::<ModPart>(0).is_none());
    }

    // --- ProcessList_Init. --------------------------------------------------------------------
    // Branches: n = 0..4 buckets (empty allocation header only; constructor loop of n buckets;
    // link loop of n buckets); allocation return high bits only surface in v0 for n == 0;
    // operator_new_named's size/tag arguments match the generated body.

    pair!(
        old_init,
        new_init,
        ssx3_ee::s11::f_003549e0__generated,
        a_process_list_init
    );

    #[test]
    fn process_list_init_boundary() {
        fakes::boundary(old_init, new_init, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x0035_49e0);
            fill(c, &mut r, PL, 8);
            fill(c, &mut r, ALLOC, 0x200 / 4);
            let n = (seed % 5) as u64;
            let alloc = (full64(&mut r) & 0xffff_ffff_0000_0000) | ALLOC as u64;
            put64(c, CFG + CFG_ALLOC_RET, alloc);
            c.g[A0][0] = high_bits(&mut r, seed) | PL as u64;
            c.g[A1][0] = n;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- ProcessList_RemoveAndUnlink. ---------------------------------------------------------
    // Straight-line: Remove gets both whole incoming lanes; its whole v0 passes through; the
    // node's next (+8) then prev (+4) links are cleared.

    pair!(
        old_remove_and_unlink,
        new_remove_and_unlink,
        ssx3_ee::s11::f_00354e78__generated,
        a_process_list_remove_and_unlink
    );

    #[test]
    fn process_list_remove_and_unlink_boundary() {
        fakes::boundary(
            old_remove_and_unlink,
            new_remove_and_unlink,
            40,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0035_4e78);
                fill(c, &mut r, PL, 8);
                fill(c, &mut r, NODE_REMOVE, 0x20 / 4);
                let ret = match seed % 5 {
                    0 => 0,
                    1 => 1,
                    2 => u64::MAX,
                    3 => 0x0000_0001_0000_0000,
                    _ => full64(&mut r),
                };
                put64(c, CFG + CFG_REMOVE_RET, ret);
                c.g[A0][0] = high_bits(&mut r, seed) | PL as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | NODE_REMOVE as u64;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }
}
