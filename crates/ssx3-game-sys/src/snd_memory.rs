//! The SND library's own memory helpers, native: the first-fit allocator over the driver's
//! arena, the byte copy, the three-word linked list, the sorted insert into a voice's effect
//! chain, and the save half of the VU0 context switch the sound interrupt makes.
//!
//! All state stays in guest memory. The allocator keeps a header at the start of the arena
//! ([`HEAP_PTR`] points at it) and a block table that grows down from the arena's end: slot 0 is
//! the block at the lowest address, slots -1, -2 .. follow, and [`HP_LOWEST`] is the next free
//! slot, so a heap with `n` blocks holds `-n`. Links and table words are read again after every
//! store that could have changed them.
//!
//! None of these functions calls guest code. The allocator's gap `{ start, size }`, once a pair
//! of stack words lent to `SND_MemClampBlock`, is a pair of Rust values given to
//! [`mem_clamp_block_value`].
//!
//! Left out on purpose: cycle charges, event delivery inside the loops, and leftover registers
//! other than `v0`. Where a function without a result leaves a new value in `v0`, the typed
//! function returns that value; where it leaves `v0` alone, so does its adapter.

use crate::abi::{arg, arg64, ret, set_ret};
use crate::guest::Addr;
use crate::ps2f::{Vec4, VuF32, vu0_scratch};
use crate::snd::mem_clamp_block_value;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::funcs::GuestFn;

// --- Guest data. -------------------------------------------------------------------------------

/// The arena header's address, in the driver state block (`0x50a8e8 + 0x234`).
const HEAP_PTR: u32 = 0x0050_ab1c;

/// Arena header: the address block offsets count from.
const HP_BASE: u32 = 0x0;
/// The address of table slot 0.
const HP_TABLE: u32 = 0x4;
/// The offset the last block may reach: the arena's end less the table.
const HP_LIMIT: u32 = 0xc;
/// The smallest free tail there has been.
const HP_LOW_WATER: u32 = 0x10;
/// The next free table slot: minus the number of blocks.
const HP_LOWEST: u32 = 0x14;

/// Table slot: the block's offset from the arena base, then its size.
const SLOT_SIZE_WORD: u32 = 0x4;
const SLOT_BYTES: u32 = 8;
/// Block sizes are multiples of this.
const BLOCK_ALIGN: u32 = 0x10;

/// List: head, tail, count.
const LIST_HEAD: u32 = 0x0;
const LIST_TAIL: u32 = 0x4;
const LIST_COUNT: u32 = 0x8;
/// List node: the next node, then the previous one.
const NODE_NEXT: u32 = 0x0;
const NODE_PREV: u32 = 0x4;

/// Effect chain node: next, previous, and the `u16` the chain is sorted by.
const DSP_NEXT: u32 = 0x8;
const DSP_PREV: u32 = 0x10;
const DSP_PRIORITY: u32 = 0x18;

/// Copies shorter than this go byte by byte.
const COPY_BYTEWISE_BELOW: i64 = 18;
/// The quadword batch of a copy: two groups of four quadwords, each loaded before it is stored.
const COPY_BATCH: i32 = 0x80;
const COPY_GROUPS: [u32; 2] = [0, 0x40];
const COPY_QUADS: [u32; 4] = [0, 0x10, 0x20, 0x30];

/// VU0 context: vf1 to vf31 from the start, then ACC, then the MAC flags twice.
const VU_ACC: u32 = 0x1f0;
const VU_MAC: u32 = 0x200;
const VU_STATUS: u32 = 0x204;
/// VU0 control registers.
const CTRL_STATUS: u32 = 16;
const CTRL_MAC: u32 = 17;

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

fn copy_byte(c: &mut Cpu, dst: u32, src: u32) {
    let v = c.lbu(src);
    c.sb(dst, v);
}

// --- Allocator. --------------------------------------------------------------------------------

/// A word of the arena header, through the header pointer.
fn heap_word(c: &mut Cpu, field: u32) -> u32 {
    let heap = rd32(c, HEAP_PTR);
    rd32(c, heap.wrapping_add(field))
}

/// Add `delta` to a word of the arena header.
fn heap_add(c: &mut Cpu, field: u32, delta: u32) {
    let at = rd32(c, HEAP_PTR).wrapping_add(field);
    let v = rd32(c, at).wrapping_add(delta);
    wr32(c, at, v);
}

/// The address of slot `slot` of the table at `table`.
fn slot_addr(table: u32, slot: i32) -> u32 {
    table.wrapping_add((slot as u32).wrapping_mul(SLOT_BYTES))
}

/// The offset just past the block in the slot at `at`.
fn block_end(c: &mut Cpu, at: u32) -> u32 {
    let size = rd32(c, at.wrapping_add(SLOT_SIZE_WORD));
    rd32(c, at).wrapping_add(size)
}

/// Copy one table slot (the table is only word aligned).
fn copy_slot(c: &mut Cpu, dst: u32, src: u32) {
    let v = Addr(src).read_u64_unaligned(c);
    Addr(dst).write_u64_unaligned(c, v);
}

/// Whether `want` bytes fit in the gap at `start`, cut off at the arena's limit.
fn gap_fits(c: &mut Cpu, start: u32, size: u32, want: u32) -> bool {
    mem_clamp_block_value(c, start, size) as i32 >= want as i32
}

/// `void* SND_MemAlloc(int size)` (0x3b5c60): allocate `size` bytes, rounded up to 16, from the
/// driver's arena. The first gap that is large enough wins: before the first block, between two
/// blocks, then after the last one. The table stays sorted by address, so the slots after the new
/// one move down by one. The table's growth lowers the limit by 8, and the header remembers the
/// smallest free tail. Returns the block's address, 0 when nothing fits.
pub fn mem_alloc(c: &mut Cpu, size: u32) -> u32 {
    let want = size.wrapping_add(BLOCK_ALIGN - 1) & !(BLOCK_ALIGN - 1);
    let lowest = heap_word(c, HP_LOWEST) as i32;
    if lowest == 0 {
        let limit = heap_word(c, HP_LIMIT);
        if !gap_fits(c, 0, limit, want) {
            return 0;
        }
        return take_gap(c, 0, 0, want);
    }
    let mut slot = 0i32;
    let mut more = lowest < 0;
    while more {
        // The gap in front of this slot's block.
        let table = heap_word(c, HP_TABLE);
        let start = if slot == 0 {
            0
        } else {
            block_end(c, slot_addr(table, slot.wrapping_add(1)))
        };
        let room = rd32(c, slot_addr(table, slot)).wrapping_sub(start);
        if gap_fits(c, start, room, want) {
            open_slot(c, slot);
            return take_gap(c, slot, start, want);
        }
        slot = slot.wrapping_sub(1);
        more = (heap_word(c, HP_LOWEST) as i32) < slot;
    }
    // Behind the last block.
    let table = heap_word(c, HP_TABLE);
    let start = block_end(c, slot_addr(table, slot.wrapping_add(1)));
    let room = heap_word(c, HP_LIMIT).wrapping_sub(start);
    if !gap_fits(c, start, room, want) {
        return 0;
    }
    take_gap(c, slot, start, want)
}

/// Free `slot` for a new block: it and the used slots below it move down by one.
fn open_slot(c: &mut Cpu, slot: i32) {
    let mut to = heap_word(c, HP_LOWEST) as i32;
    while to < slot {
        let at = slot_addr(heap_word(c, HP_TABLE), to);
        copy_slot(c, at, at.wrapping_add(SLOT_BYTES));
        to = to.wrapping_add(1);
    }
}

/// Enter the block `{ start, want }` in `slot` and update the header; the block's address.
fn take_gap(c: &mut Cpu, slot: i32, start: u32, want: u32) -> u32 {
    let at = slot_addr(heap_word(c, HP_TABLE), slot);
    wr32(c, at, start);
    wr32(c, at.wrapping_add(SLOT_SIZE_WORD), want);
    heap_add(c, HP_LOWEST, 1u32.wrapping_neg());
    heap_add(c, HP_LIMIT, SLOT_BYTES.wrapping_neg());
    let heap = rd32(c, HEAP_PTR);
    let limit = rd32(c, heap.wrapping_add(HP_LIMIT));
    let base = rd32(c, heap.wrapping_add(HP_BASE));
    let low_water = rd32(c, heap.wrapping_add(HP_LOW_WATER));
    let tail = limit.wrapping_sub(start.wrapping_add(want));
    if (tail as i32) < low_water as i32 {
        wr32(c, heap.wrapping_add(HP_LOW_WATER), tail);
    }
    let p = base.wrapping_add(start);
    c.forget_objects(p, want);
    p
}

/// Only arena buffers follow the SND allocator's lifetime. The mixer's fast RAM
/// and external buffers supplied by a replacement allocator stay guest bytes.
pub(super) fn in_heap(c: &mut Cpu, p: u32, bytes: u32) -> bool {
    let heap = rd32(c, HEAP_PTR);
    heap != 0
        && p >= heap
        && (p - heap)
            .checked_add(bytes)
            .is_some_and(|end| end <= rd32(c, heap.wrapping_add(8)))
}

/// `void SND_MemFree(void* p)` (0x3b5e98): give back the block at `p`: the used slots below its
/// own move up by one and the limit rises by 8. An address that starts no block is ignored.
///
/// Returns what is left in `v0`: the header's address when there were no blocks at all, else 0.
pub fn mem_free(c: &mut Cpu, p: u32) -> u32 {
    let heap = rd32(c, HEAP_PTR);
    let start = p.wrapping_sub(rd32(c, heap.wrapping_add(HP_BASE)));
    if rd32(c, heap.wrapping_add(HP_LOWEST)) as i32 >= 0 {
        return heap;
    }
    let mut slot = 0i32;
    loop {
        let at = slot_addr(heap_word(c, HP_TABLE), slot);
        if rd32(c, at) == start {
            // The aligned working pointer can be inside this slot. Use its
            // extent before compaction replaces it with the next slot.
            let size = rd32(c, at.wrapping_add(SLOT_SIZE_WORD));
            c.release_range(p, size);
            break;
        }
        slot = slot.wrapping_sub(1);
        if heap_word(c, HP_LOWEST) as i32 >= slot {
            return 0;
        }
    }
    heap_add(c, HP_LOWEST, 1);
    heap_add(c, HP_LIMIT, SLOT_BYTES);
    while (heap_word(c, HP_LOWEST) as i32) < slot {
        let at = slot_addr(heap_word(c, HP_TABLE), slot);
        copy_slot(c, at, at.wrapping_sub(SLOT_BYTES));
        slot = slot.wrapping_sub(1);
    }
    0
}

// --- VU0 context. ------------------------------------------------------------------------------

/// `void SND_SaveVu0Context(Vu0Context* ctx)` (0x3c0858): store the VU0 registers the sound
/// interrupt's mixing overwrites, in the layout `SND_RestoreVu0Context` reads: vf1 to vf31, ACC
/// (`+0x1f0`) and the MAC flags, twice (`+0x200`, `+0x204`).
///
/// VU0 does not come out unchanged. The MAC flags are written to the status register, whose own
/// sticky bits are lost, and ACC can only be read by adding zero to it into vf1, which leaves ACC
/// in the live vf1 and sets the flags anew.
///
/// The mixer no longer calls it (`snd_ee::ee_thread_pass`).
///
/// A context saver: it reads and writes the register file itself. The residue is vf1 (all
/// lanes: ACC read out, one MADD per lane) and the status register's sticky bits (the MAC
/// flags). The flags the old `vmadd` set are not reproduced: nothing in the game calls this
/// function any more.
pub fn save_vu0_context(c: &mut Cpu, ctx: u32) {
    let vf_at = |vf: usize| Addr(ctx.wrapping_add((vf as u32 - 1) * 0x10));
    let mac = vu0_scratch::vi(c, CTRL_MAC);
    for vf in 1..=8 {
        let v = vu0_scratch::vf(c, vf);
        vf_at(vf).write_vec4(c, v);
    }
    wr32(c, ctx.wrapping_add(VU_MAC), mac);
    wr32(c, ctx.wrapping_add(VU_STATUS), mac);
    vu0_scratch::set_vi(c, CTRL_STATUS, mac);
    // vf0 is (0, 0, 0, 1): vf1 = ACC + vf0 * vf0.x.
    let acc = vu0_scratch::acc(c);
    let vf0 = vu0_scratch::vf(c, 0);
    let read_out = Vec4 {
        x: VuF32::madd(acc.x, vf0.x, vf0.x),
        y: VuF32::madd(acc.y, vf0.y, vf0.x),
        z: VuF32::madd(acc.z, vf0.z, vf0.x),
        w: VuF32::madd(acc.w, vf0.w, vf0.x),
    };
    vu0_scratch::set_vf(c, 1, 0b1111, read_out);
    for vf in 9..=31 {
        let v = vu0_scratch::vf(c, vf);
        vf_at(vf).write_vec4(c, v);
    }
    Addr(ctx.wrapping_add(VU_ACC)).write_vec4(c, read_out);
}

// --- Copy. -------------------------------------------------------------------------------------

/// `void SND_MemCopy(void* dst, const void* src, int n)` (0x3c51e8): copy `n` bytes upwards. From
/// 18 bytes on, bytes are copied until `dst` is 16-byte aligned; if `src` is aligned then too,
/// batches of 128 bytes and doublewords follow, and bytes finish it.
///
/// Overlapping ranges see that order: a batch loads four quadwords before it stores them.
///
/// `n` is the whole register: only the test against 18 looks at all 64 bits, the rest counts in
/// the low word. So a count with a small low word can still take the long way, and if it runs out
/// while `dst` is being aligned, the copy ends there, one byte short.
pub fn mem_copy(c: &mut Cpu, dst: u32, src: u32, n: u64) {
    let (mut dst, mut src) = (dst, src);
    let mut left = n as u32 as i32;
    if n as i64 >= COPY_BYTEWISE_BELOW {
        while dst & 0xf != 0 {
            left = left.wrapping_sub(1);
            if left <= 0 {
                return;
            }
            copy_byte(c, dst, src);
            dst = dst.wrapping_add(1);
            src = src.wrapping_add(1);
        }
        if src & 0xf == 0 {
            left = left.wrapping_sub(COPY_BATCH);
            while left >= 0 {
                for group in COPY_GROUPS {
                    let offsets = COPY_QUADS.map(|o| group + o);
                    let quads = offsets.map(|o| c.bus.read128(src.wrapping_add(o)));
                    for (o, quad) in offsets.into_iter().zip(quads) {
                        c.bus.write128(dst.wrapping_add(o), quad);
                    }
                }
                dst = dst.wrapping_add(COPY_BATCH as u32);
                src = src.wrapping_add(COPY_BATCH as u32);
                left = left.wrapping_sub(COPY_BATCH);
            }
            left = left.wrapping_add(COPY_BATCH - 8);
            while left >= 0 {
                let v = c.ld(src);
                c.sd(dst, v);
                dst = dst.wrapping_add(8);
                src = src.wrapping_add(8);
                left = left.wrapping_sub(8);
            }
            left = left.wrapping_add(8);
        }
    }
    left = left.wrapping_sub(1);
    while left >= 0 {
        copy_byte(c, dst, src);
        dst = dst.wrapping_add(1);
        src = src.wrapping_add(1);
        left = left.wrapping_sub(1);
    }
}

// --- Linked lists. -----------------------------------------------------------------------------

/// Add `delta` to the count of `list`; the new count.
fn count_add(c: &mut Cpu, list: u32, delta: u32) -> u32 {
    let at = list.wrapping_add(LIST_COUNT);
    let count = rd32(c, at).wrapping_add(delta);
    wr32(c, at, count);
    count
}

/// `void SND_ListInit(SndList* list)` (0x3c6278): make `list` empty.
pub fn list_init(c: &mut Cpu, list: u32) {
    wr32(c, list.wrapping_add(LIST_COUNT), 0);
    wr32(c, list.wrapping_add(LIST_HEAD), 0);
    wr32(c, list.wrapping_add(LIST_TAIL), 0);
}

/// `void SND_ListPushFront(SndList* list, SndNode* node)` (0x3c6288): put `node` at the head of
/// `list`. Returns the new count, which is left in `v0`.
pub fn list_push_front(c: &mut Cpu, list: u32, node: u32) -> u32 {
    let head_at = list.wrapping_add(LIST_HEAD);
    let head = rd32(c, head_at);
    wr32(c, node.wrapping_add(NODE_PREV), 0);
    wr32(c, node.wrapping_add(NODE_NEXT), head);
    let head = rd32(c, head_at);
    if head == 0 {
        wr32(c, list.wrapping_add(LIST_TAIL), node);
    } else {
        wr32(c, head.wrapping_add(NODE_PREV), node);
    }
    let count_at = list.wrapping_add(LIST_COUNT);
    let count = rd32(c, count_at).wrapping_add(1);
    wr32(c, head_at, node);
    wr32(c, count_at, count);
    count
}

/// `void SND_ListPushBack(SndList* list, SndNode* node)` (0x3c62b8): put `node` at the tail of
/// `list`. Returns the new count, which is left in `v0`.
pub fn list_push_back(c: &mut Cpu, list: u32, node: u32) -> u32 {
    let tail_at = list.wrapping_add(LIST_TAIL);
    wr32(c, node.wrapping_add(NODE_NEXT), 0);
    let tail = rd32(c, tail_at);
    wr32(c, node.wrapping_add(NODE_PREV), tail);
    let tail = rd32(c, tail_at);
    if tail == 0 {
        wr32(c, list.wrapping_add(LIST_HEAD), node);
    } else {
        wr32(c, tail.wrapping_add(NODE_NEXT), node);
    }
    let count_at = list.wrapping_add(LIST_COUNT);
    let count = rd32(c, count_at).wrapping_add(1);
    wr32(c, tail_at, node);
    wr32(c, count_at, count);
    count
}

/// `SndNode* SND_ListPopFront(SndList* list)` (0x3c62e8): take the head node off `list` and
/// return it, 0 when the list is empty. The node keeps its own links.
pub fn list_pop_front(c: &mut Cpu, list: u32) -> u32 {
    let node = rd32(c, list.wrapping_add(LIST_HEAD));
    if node != 0 {
        let next = rd32(c, node.wrapping_add(NODE_NEXT));
        wr32(c, list.wrapping_add(LIST_HEAD), next);
        if next == 0 {
            wr32(c, list.wrapping_add(LIST_TAIL), 0);
        } else {
            wr32(c, next.wrapping_add(NODE_PREV), 0);
        }
        count_add(c, list, 1u32.wrapping_neg());
    }
    node
}

/// `void SND_ListRemove(SndList* list, SndNode* node)` (0x3c6320): take `node` out of `list`. It
/// is not checked that the node is in the list (the count goes down all the same), and the node
/// keeps its own links. Returns the new count, which is left in `v0`.
///
/// `node` is the whole register, which is what the head and the tail are compared with.
pub fn list_remove(c: &mut Cpu, list: u32, node: u64) -> u32 {
    let next_at = (node as u32).wrapping_add(NODE_NEXT);
    let prev_at = (node as u32).wrapping_add(NODE_PREV);
    if node == c.lw(list.wrapping_add(LIST_HEAD)) {
        let next = rd32(c, next_at);
        wr32(c, list.wrapping_add(LIST_HEAD), next);
    }
    if node == c.lw(list.wrapping_add(LIST_TAIL)) {
        let prev = rd32(c, prev_at);
        wr32(c, list.wrapping_add(LIST_TAIL), prev);
    }
    let prev = rd32(c, prev_at);
    if prev != 0 {
        let next = rd32(c, next_at);
        wr32(c, prev.wrapping_add(NODE_NEXT), next);
    }
    let next = rd32(c, next_at);
    if next != 0 {
        let prev = rd32(c, prev_at);
        wr32(c, next.wrapping_add(NODE_PREV), prev);
    }
    count_add(c, list, 1u32.wrapping_neg())
}

// --- Effect chains. ----------------------------------------------------------------------------

/// `void SND_DspInsertSorted(DspNode** head, DspNode* node)` (0x3c8f48): link `node` into the
/// effect chain at `*head`, which is sorted by rising priority, in front of the first node whose
/// priority is not below its own. A node that becomes the first one keeps its old previous link.
///
/// Returns what is left in `v0`: whether the last node looked at has a lower priority, `None`
/// (`v0` untouched) when the chain is empty.
pub fn dsp_insert_sorted(c: &mut Cpu, head: u32, node: u32) -> Option<bool> {
    let mut prev = 0;
    let mut next = rd32(c, head);
    let mut below = None;
    if next != 0 {
        let priority = c.lhu(node.wrapping_add(DSP_PRIORITY));
        while next != 0 {
            let lower = c.lhu(next.wrapping_add(DSP_PRIORITY)) < priority;
            below = Some(lower);
            if !lower {
                break;
            }
            prev = next;
            next = rd32(c, prev.wrapping_add(DSP_NEXT));
        }
    }
    wr32(c, node.wrapping_add(DSP_NEXT), next);
    if next != 0 {
        wr32(c, next.wrapping_add(DSP_PREV), node);
    }
    if prev == 0 {
        wr32(c, head, node);
    } else {
        wr32(c, prev.wrapping_add(DSP_NEXT), node);
        wr32(c, node.wrapping_add(DSP_PREV), prev);
    }
    below
}

// --- Register adapters. ------------------------------------------------------------------------

fn a_mem_alloc(c: &mut Cpu) {
    let v = mem_alloc(c, arg(c, 0));
    set_ret(c, v);
    ret(c);
}

fn a_mem_free(c: &mut Cpu) {
    let v = mem_free(c, arg(c, 0));
    set_ret(c, v);
    ret(c);
}

fn a_save_vu0_context(c: &mut Cpu) {
    save_vu0_context(c, arg(c, 0));
    ret(c);
}

fn a_mem_copy(c: &mut Cpu) {
    mem_copy(c, arg(c, 0), arg(c, 1), arg64(c, 2));
    ret(c);
}

fn a_list_init(c: &mut Cpu) {
    list_init(c, arg(c, 0));
    ret(c);
}

fn a_list_push_front(c: &mut Cpu) {
    let v = list_push_front(c, arg(c, 0), arg(c, 1));
    set_ret(c, v);
    ret(c);
}

fn a_list_push_back(c: &mut Cpu) {
    let v = list_push_back(c, arg(c, 0), arg(c, 1));
    set_ret(c, v);
    ret(c);
}

fn a_list_pop_front(c: &mut Cpu) {
    let v = list_pop_front(c, arg(c, 0));
    set_ret(c, v);
    ret(c);
}

fn a_list_remove(c: &mut Cpu) {
    let v = list_remove(c, arg(c, 0), arg64(c, 1));
    set_ret(c, v);
    ret(c);
}

fn a_dsp_insert_sorted(c: &mut Cpu) {
    if let Some(below) = dsp_insert_sorted(c, arg(c, 0), arg(c, 1)) {
        set_ret(c, below as u32);
    }
    ret(c);
}

/// The replacements of this unit: (address, function, name).
/// SND_MemAlloc called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_mem_alloc(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003b5c60;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_mem_alloc)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let v = mem_alloc(c, x0);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_MemFree called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_mem_free(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003b5e98;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_mem_free)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let v = mem_free(c, x0);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_MemCopy called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_mem_copy(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003c51e8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_mem_copy)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [x0 as u64, x1 as u64, ssx3_ee_rt::cpu::sx(x2), 0, 0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        mem_copy(c, x0, x1, ssx3_ee_rt::cpu::sx(x2));
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_ListInit called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_list_init(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003c6278;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_list_init)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        list_init(c, x0);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_ListPushFront called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_list_push_front(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003c6288;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_list_push_front)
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
        let v = list_push_front(c, x0, x1);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_ListPushBack called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_list_push_back(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003c62b8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_list_push_back)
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
        let v = list_push_back(c, x0, x1);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_ListPopFront called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_list_pop_front(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003c62e8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_list_pop_front)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let v = list_pop_front(c, x0);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_ListRemove called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_list_remove(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003c6320;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_list_remove)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [x0 as u64, ssx3_ee_rt::cpu::sx(x1), 0, 0, 0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let v = list_remove(c, x0, ssx3_ee_rt::cpu::sx(x1));
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SND_DspInsertSorted called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_dsp_insert_sorted(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003c8f48;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_dsp_insert_sorted)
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
        if let Some(below) = dsp_insert_sorted(c, x0, x1) {
            set_ret(c, below as u32);
        }
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x003b_5c60, a_mem_alloc, "SND_MemAlloc"),
    (0x003b_5e98, a_mem_free, "SND_MemFree"),
    (0x003c_0858, a_save_vu0_context, "SND_SaveVu0Context"),
    (0x003c_51e8, a_mem_copy, "SND_MemCopy"),
    (0x003c_6278, a_list_init, "SND_ListInit"),
    (0x003c_6288, a_list_push_front, "SND_ListPushFront"),
    (0x003c_62b8, a_list_push_back, "SND_ListPushBack"),
    (0x003c_62e8, a_list_pop_front, "SND_ListPopFront"),
    (0x003c_6320, a_list_remove, "SND_ListRemove"),
    (0x003c_8f48, a_dsp_insert_sorted, "SND_DspInsertSorted"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, mix};
    use crate::difftest::{DATA, Rng, fill};
    use ssx3_ee_rt::cpu::{reg::*, sx};
    use ssx3_ee_rt::vu0::Src;

    const SEEDS: u32 = 480;
    /// Salt of this module's fixtures. No function here calls out, so there are no fakes to gate.
    const MAGIC: u32 = 0x5d10_0002;

    /// The fixture range (`DATA + 0x61_8000` .. `+ 0x62_0000`).
    const BASE: u32 = DATA + 0x61_8000;
    /// What the function left: `v0`, `pc`, `sp`.
    const RESULT: u32 = BASE + 0x10;
    /// The fixture's own choice, for the coverage probes.
    const CASE: u32 = BASE + 0x40;
    const HEAP: u32 = BASE + 0x1000;
    const TABLE: u32 = BASE + 0x1400;
    const TABLE_B: u32 = BASE + 0x1800;
    const ARENA: u32 = BASE + 0x4000;
    const LIST: u32 = BASE + 0x2000;
    const NODES: [u32; 4] = [BASE + 0x2100, BASE + 0x2140, BASE + 0x2180, BASE + 0x21c0];
    const NEW: u32 = BASE + 0x2200;
    const CHAIN: u32 = BASE + 0x2800;
    const DSP: u32 = BASE + 0x2900;
    const DSP_NEW: u32 = BASE + 0x2c00;
    const COPY: u32 = BASE + 0x5000;
    const SUMS: u32 = BASE + 0x6000;
    const CTX: u32 = BASE + 0x6a00;
    const VU: u32 = BASE + 0x7000;

    /// The heap header that has its limit word on top of the header pointer.
    const HEAP_ON_PTR: u32 = HEAP_PTR - HP_LIMIT;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn get32(c: &mut Cpu, a: u32) -> u32 {
        c.bus.read32(a)
    }

    fn pick<T: Copy>(r: &mut Rng, of: &[T]) -> T {
        of[r.next_u32() as usize % of.len()]
    }

    /// The arguments, one in four with a random upper word.
    fn args(c: &mut Cpu, r: &mut Rng, a: &[u32]) {
        for (i, v) in a.iter().enumerate() {
            let junk = r.next_u32();
            c.g[[A0, A1, A2, A3][i]][0] = if r.next_u32() % 4 == 0 {
                (junk as u64) << 32 | *v as u64
            } else {
                sx(*v)
            };
        }
    }

    type Fix = dyn Fn(&mut Cpu, &mut Rng, u32);

    fn setup(c: &mut Cpu, seed: u32, entry: u32, fix: &Fix) {
        let mut r = fakes::machine(c, seed, (MAGIC ^ entry) as u64, 0);
        c.pc = entry;
        fix(c, &mut r, seed);
    }

    fn run(entry: u32, typed: GuestFn, seeds: u32, fix: &Fix) {
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| setup(c, seed, entry, fix),
            fakes::kernel_map,
            &[],
        );
    }

    /// Every decision the probe reports (`None`: not reached on that seed) goes both ways over
    /// the seeds. The probe gets the fixture and may run the old body on it.
    fn reaches(entry: u32, seeds: u32, fix: &Fix, probe: &dyn Fn(&mut Cpu) -> Vec<Option<bool>>) {
        let mut seen: Vec<[u32; 2]> = Vec::new();
        for seed in 0..seeds {
            let mut c = crate::difftest::fresh();
            setup(&mut c, seed, entry, fix);
            for (i, d) in probe(&mut c).into_iter().enumerate() {
                if seen.len() <= i {
                    seen.push([0, 0]);
                }
                if let Some(yes) = d {
                    seen[i][yes as usize] += 1;
                }
            }
        }
        for (i, [no, yes]) in seen.iter().enumerate() {
            assert!(*no > 0 && *yes > 0, "decision {i}: no {no}, yes {yes}");
        }
    }

    /// `v0` (whole), `pc` and `sp` as the function leaves them, in RAM. The fixture's `v0` is
    /// random, so a function that leaves it alone is told from one that sets it.
    fn store_exit(c: &mut Cpu) {
        let (v0, pc, sp) = (c.g[V0][0], c.pc, c.g[SP][0]);
        c.bus.write64(RESULT, v0);
        c.bus.write32(RESULT + 8, pc);
        c.bus.write64(RESULT + 0x10, sp);
    }

    macro_rules! with_exit {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                store_exit(c);
            }
        };
    }

    // --- Allocator. ---------------------------------------------------------------------------

    /// The arena header at `heap` and the pointer to it.
    fn put_heap(c: &mut Cpu, heap: u32, base: u32, table: u32, limit: u32, lowest: u32) {
        put32(c, HEAP_PTR, heap);
        put32(c, heap + HP_BASE, base);
        put32(c, heap + HP_TABLE, table);
        put32(c, heap + HP_LOWEST, lowest);
        put32(c, heap + HP_LIMIT, limit);
    }

    /// `CASE` values: the plain table, and the ones whose words overlap the header.
    const PLAIN: u32 = 0;
    const OVERLAP: u32 = 1;

    /// Seed % 8 picks the heap, the other digits the rest:
    /// 0: no blocks; the arena below, at and above the size wanted; the new slot also on top of
    ///    the header's words or of the header pointer (each later access reloads the pointer).
    /// 1: a positive slot number (straight to the gap behind the last block).
    /// 2: the header's limit word is the header pointer itself: lowering it moves the header.
    /// 3: the table ends in the header, so opening a slot replaces the table address.
    /// 4 to 7: one to six blocks and a gap that fits in front of each of them or behind the last,
    ///    the gaps before it 1 or 0x10 short, it itself 0, 1 or 0x10 over; one time in three
    ///    the limit cuts the fitting gap to a byte below, at or above the size (the clamp), after
    ///    which nothing later fits. The table at both word alignments.
    /// The low-water mark is below, at and above the new tail, also with the other sign.
    fn alloc_fix(c: &mut Cpu, r: &mut Rng, seed: u32) {
        let digit = seed / 8;
        fill(c, r, HEAP - 0x40, 0x40);
        fill(c, r, TABLE - 0x40, 0x20);
        fill(c, r, TABLE_B - 0x40, 0x20);
        let size = pick(
            r,
            &[
                1u32,
                0xf,
                0x10,
                0x11,
                0x20,
                0x31,
                0x100,
                0x1000,
                0,
                0x8000_0000,
                0xffff_fff1,
            ],
        );
        let want = size.wrapping_add(0xf) & !0xf;
        args(c, r, &[size]);
        let near = pick(r, &[0xffff_fff0, 0xffff_ffff, 0, 1, 0x10]);
        let base = pick(r, &[ARENA, 0x8000_0010]);
        put32(c, CASE, PLAIN);
        let (heap, start, limit) = match seed % 8 {
            0 => {
                let table = [TABLE, HEAP, HEAP + 8, HEAP + 0x10, HEAP_PTR][digit as usize % 5];
                let limit = want.wrapping_add(near);
                put_heap(c, HEAP, base, table, limit, 0);
                (HEAP, 0, limit)
            }
            1 => {
                let (at, len) = (r.next_u32() % 0x1000, r.next_u32() % 0x1000);
                put32(c, TABLE + 8, at);
                put32(c, TABLE + 12, len);
                let limit = (at + len).wrapping_add(want).wrapping_add(near);
                put_heap(c, HEAP, base, TABLE, limit, pick(r, &[1, 2, 0x7fff_ffff]));
                (HEAP, at + len, limit)
            }
            2 => {
                fill(c, r, HEAP_ON_PTR - 0x10, 0x10);
                put_heap(c, HEAP_ON_PTR, base, TABLE, HEAP_ON_PTR, 0);
                put32(c, CASE, OVERLAP);
                return;
            }
            3 => {
                put_heap(c, HEAP, base, HEAP + 0x10, TABLE_B, 2u32.wrapping_neg());
                let first = want.wrapping_add(pick(r, &[0, 1, 0x10]));
                put32(c, HEAP + HP_LOW_WATER, first);
                put32(c, CASE, OVERLAP);
                return;
            }
            _ => {
                let blocks = 1 + digit % 6;
                let target = digit / 6 % (blocks + 1);
                let table = TABLE + 4 * (r.next_u32() % 2);
                let mut end = 0u32;
                let mut start = 0;
                for i in 0..blocks {
                    let gap = if i < target {
                        want.wrapping_sub(pick(r, &[1, 0x10]))
                    } else if i == target {
                        start = end;
                        want.wrapping_add(pick(r, &[0, 1, 0x10]))
                    } else {
                        r.next_u32() % 0x40
                    };
                    let at = end.wrapping_add(gap);
                    let len = pick(r, &[1, 0x10, 0x20, 0x41]);
                    put32(c, table - 8 * i, at);
                    put32(c, table - 8 * i + 4, len);
                    end = at.wrapping_add(len);
                }
                let limit = if target == blocks {
                    start = end;
                    end.wrapping_add(want).wrapping_add(near)
                } else if r.next_u32() % 3 == 0 {
                    start.wrapping_add(want).wrapping_add(near)
                } else {
                    end.wrapping_add(0x100)
                };
                put_heap(c, HEAP, base, table, limit, blocks.wrapping_neg());
                (HEAP, start, limit)
            }
        };
        let tail = limit.wrapping_sub(8).wrapping_sub(start.wrapping_add(want));
        let low = pick(
            r,
            &[
                tail,
                tail.wrapping_sub(1),
                tail.wrapping_add(1),
                tail.wrapping_add(0x100),
                0,
                0x8000_0000,
                0x7fff_ffff,
            ],
        );
        if seed % 8 != 0 || digit % 5 == 0 {
            put32(c, heap + HP_LOW_WATER, low);
        }
        if seed % 8 != 0 {
            // The header word next to the limit, which would leave no room if it were read.
            put32(c, heap + 8, start);
        }
    }

    /// The real `SND_MemClampBlock` runs on the old side; only its call is left out of the log.
    fn alloc_map(c: &mut Cpu, call: &[u64; 7]) -> fakes::Map {
        match call[0] as u32 {
            0x003b_5ba0 => fakes::Map::Drop(0),
            _ => fakes::kernel_map(c, call),
        }
    }

    /// Every exit: no blocks and too small, no blocks and taken, behind the last block taken and
    /// refused, a gap in front of the first block and in front of a later one. No guest call is
    /// left, so there is nothing to unwind from.
    #[test]
    fn mem_alloc_boundary() {
        const ENTRY: u32 = 0x003b_5c60;
        with_exit!(t, a_mem_alloc);
        fakes::boundary_mapped(
            t,
            SEEDS,
            &|c, seed| setup(c, seed, ENTRY, &alloc_fix),
            alloc_map,
            &[],
        );
        reaches(ENTRY, SEEDS, &alloc_fix, &|c| {
            if get32(c, CASE) != PLAIN {
                return vec![None; 7];
            }
            let lowest = get32(c, HEAP + HP_LOWEST) as i32;
            let base = get32(c, HEAP + HP_BASE);
            let table = get32(c, HEAP + HP_TABLE);
            let low = get32(c, HEAP + HP_LOW_WATER);
            // The typed body in a replay, which has no old one (both leave the same `v0` and RAM).
            {
                a_mem_alloc(c);
            }
            let taken = c.g[V0][0] != 0;
            let start = (c.g[V0][0] as u32).wrapping_sub(base);
            let listed = lowest < 0 && taken;
            let last = get32(c, slot_addr(table, lowest)) == start;
            let first = get32(c, table) == start;
            let lowered = get32(c, HEAP + HP_LOW_WATER) != low;
            vec![
                (lowest == 0 && table == TABLE).then_some(taken),
                (lowest > 0).then_some(taken),
                (lowest < 0).then_some(taken),
                listed.then_some(last),
                (listed && !last).then_some(first),
                listed.then_some(lowered),
                (lowest < 0).then_some(table & 7 != 0),
            ]
        });
    }

    /// Seed % 8 picks the heap:
    /// 0: no block (0 and positive slot numbers): `v0` keeps the header's address.
    /// 1: the header's limit word is the header pointer itself, so raising it moves the header 8
    ///    bytes up, where the next slot number is 0 or -1.
    /// 2: the table ends in the header: closing the gap replaces the slot number (the limit words
    ///    end the loop after one, two and three moves) and then the table address.
    /// 3 to 7: one to six blocks, freeing each of them (the last one moves nothing), an address
    ///    that starts none, and a start two slots share (the first one goes).
    fn free_fix(c: &mut Cpu, r: &mut Rng, seed: u32) {
        let digit = seed / 8;
        fill(c, r, HEAP - 0x40, 0x40);
        fill(c, r, TABLE - 0x40, 0x20);
        fill(c, r, TABLE_B - 0x40, 0x20);
        let base = pick(r, &[ARENA, 0x8000_0010, 0xffff_ff00]);
        put32(c, CASE, PLAIN);
        let start = match seed % 8 {
            0 => {
                let lowest = pick(r, &[0, 1, 0x7fff_ffff]);
                put_heap(c, HEAP, base, TABLE, 0x100, lowest);
                get32(c, TABLE)
            }
            1 => {
                fill(c, r, HEAP_ON_PTR - 0x10, 0x10);
                let table = TABLE;
                let blocks = 1 + digit % 3;
                put_heap(
                    c,
                    HEAP_ON_PTR,
                    base,
                    table,
                    HEAP_ON_PTR,
                    blocks.wrapping_neg(),
                );
                put32(c, HEAP_ON_PTR + 8 + HP_LOWEST, pick(r, &[0, 0xffff_ffff]));
                // The header the pointer names once the moved slot has replaced it.
                put32(c, table + HP_LOWEST, 0);
                put32(c, CASE, OVERLAP);
                let slot = digit / 3 % blocks;
                get32(c, table - 8 * slot)
            }
            2 => {
                let limit = [5, 0xffff_fff7, 0xffff_fff6, 0xffff_fff5, 0xffff_fff4];
                let limit = limit[digit as usize % 5];
                put_heap(c, HEAP, base, HEAP + 0x10, limit, 2u32.wrapping_neg());
                put32(c, HEAP - 4, TABLE_B);
                put32(c, CASE, OVERLAP);
                get32(c, HEAP + 0x10)
            }
            _ => {
                let blocks = 1 + digit % 6;
                let table = TABLE + 4 * (r.next_u32() % 2);
                for i in 0..blocks {
                    let at = 0x80 * i + 0x10 * (r.next_u32() % 8);
                    let len = 0x10 * (1 + r.next_u32() % 4);
                    put32(c, table - 8 * i, at);
                    put32(c, table - 8 * i + 4, len);
                }
                put_heap(c, HEAP, base, table, r.next_u32(), blocks.wrapping_neg());
                let target = digit / 6 % (blocks + 2);
                if target < blocks {
                    get32(c, table - 8 * target)
                } else if target == blocks {
                    // Between two blocks, or the start of a slot that is not in use: the next free
                    // one, or one past the table's upper end.
                    let unused = get32(c, table - 8 * blocks);
                    let above = 0x7770;
                    put32(c, table + 8 * (1 + r.next_u32() % 4), above);
                    pick(r, &[1, 0xffff_ffff, unused, above, above])
                } else {
                    let twice = get32(c, table - 8 * (r.next_u32() % blocks));
                    put32(c, table - 8 * (blocks - 1), twice);
                    twice
                }
            }
        };
        args(c, r, &[base.wrapping_add(start)]);
    }

    /// Exits: no blocks (`v0` the header's address), not found, found with nothing to move, found
    /// with one and with several moves (`v0` 0).
    #[test]
    fn mem_free_boundary() {
        const ENTRY: u32 = 0x003b_5e98;
        with_exit!(t, a_mem_free);
        run(ENTRY, t, SEEDS, &free_fix);
        reaches(ENTRY, SEEDS, &free_fix, &|c| {
            if get32(c, CASE) != PLAIN {
                return vec![None; 5];
            }
            let lowest = get32(c, HEAP + HP_LOWEST) as i32;
            let table = get32(c, HEAP + HP_TABLE);
            let start = arg(c, 0).wrapping_sub(get32(c, HEAP + HP_BASE));
            let at = (0..-(lowest.min(0) as i64))
                .position(|i| get32(c, slot_addr(table, -(i as i32))) == start);
            // The typed body in a replay, which has no old one (both leave the same `v0` and RAM).
            {
                a_mem_free(c);
            }
            let left = -(lowest.min(0)) as usize;
            vec![
                Some(lowest < 0),
                Some(c.g[V0][0] == 0),
                (lowest < 0).then_some(at.is_some()),
                at.map(|i| i + 1 < left),
                at.map(|i| i + 2 < left),
            ]
        });
    }

    // --- Copy. --------------------------------------------------------------------------------

    /// Seed digits: 16 alignments of `dst`; `src` aligned alike or not; the count's kind: below
    /// 18 (and 0), 17 to 19, around the 128-byte batch and the doublewords once `dst` is aligned,
    /// any up to 0x20f, a positive upper word over a small or negative low word (runs out while
    /// `dst` is aligned, or goes on), a negative upper word over a low word that would take the
    /// long way (byte by byte), a negative count, any again. The ranges are apart, equal, or
    /// overlap either way, 1 to 0x8f bytes from each other, so the order of the loads and stores
    /// shows. (17 to 19 only shows that the two ways agree there: aligning `dst` takes 15 at most.)
    fn copy_fix(c: &mut Cpu, r: &mut Rng, seed: u32) {
        fill(c, r, COPY, 0x400);
        let skew = seed % 16;
        let alike = seed / 16 % 2 == 0;
        let dst = COPY + 0x800 + skew;
        let to_align = (16 - skew) % 16;
        let any = r.next_u32() % 0x210;
        let n = match seed / 32 % 8 {
            0 => (r.next_u32() % 18) as u64,
            1 => pick(r, &[17, 18, 19]),
            2 => {
                let edge = [
                    0x7f, 0x80, 0x81, 0x87, 0x88, 0x8f, 0xff, 0x100, 0x107, 0x108, 0x10f,
                ];
                to_align as u64 + pick(r, &edge)
            }
            4 => {
                let low = pick(r, &[0u64, 1, 2, 3, 0xf, 0x10, 0x80, 0x90, 0xffff_fff0]);
                pick(r, &[1u64, 0x7fff_ffff]) << 32 | low
            }
            5 => pick(r, &[0xffff_ffffu64, 0x8000_0000]) << 32 | any as u64,
            6 => pick(r, &[u64::MAX, 0xffff_ffff_ffff_ff80]),
            _ => any as u64,
        };
        let sixteens = if seed / 32 % 8 == 7 { 10 } else { 13 };
        let delta = 0x10 * pick(r, &DELTAS[..sixteens]);
        let delta = if alike {
            delta
        } else {
            delta + 1 + (r.next_u32() % 15) as i32
        };
        args(c, r, &[dst, dst.wrapping_sub(delta as u32)]);
        c.g[A2][0] = n;
    }

    /// `dst - src` in sixteens; the last three keep the ranges apart or on top of each other.
    const DELTAS: [i32; 13] = [1, 2, 3, 4, 5, 7, 8, -1, -3, -5, 0, 0x3f, -0x40];

    /// The branches: below 18 or not, `dst` aligned or not, the count running out while it is
    /// aligned, `src` aligned then or not, with and without batches, doublewords and tail bytes.
    /// `v0` is not touched.
    #[test]
    fn mem_copy_boundary() {
        const ENTRY: u32 = 0x003c_51e8;
        const COPY_SEEDS: u32 = 1280;
        with_exit!(t, a_mem_copy);
        run(ENTRY, t, COPY_SEEDS, &copy_fix);
        reaches(ENTRY, COPY_SEEDS, &copy_fix, &|c| {
            let (dst, src, n) = (arg(c, 0), arg(c, 1), arg64(c, 2));
            let long = n as i64 >= 18;
            let to_align = (dst.wrapping_neg() & 0xf) as i32;
            let low = n as i32;
            let ends = long && to_align != 0 && low <= to_align;
            let left = low.wrapping_sub(to_align);
            let quads = long && !ends && (src ^ dst) & 0xf == 0;
            vec![
                Some(long),
                Some(low <= 0),
                long.then_some(to_align != 0),
                (long && to_align != 0).then_some(ends),
                (long && !ends).then_some(quads),
                quads.then_some(left >= 0x80),
                quads.then_some(left >= 0x100),
                quads.then_some(left & 0x78 != 0),
                quads.then_some(left & 7 != 0),
            ]
        });
    }

    /// The bytes the sweep watches around `dst`.
    const SWEEP_SPAN: u32 = 0x140;
    /// The sweep's longest copy.
    const SWEEP_MAX: u32 = 0x110;

    /// Copy every length from 0 to `SWEEP_MAX`, over fresh bytes each time, and keep a hash of
    /// the destination's surroundings for each.
    fn sweep(c: &mut Cpu, copy: GuestFn) {
        let (dst, src) = (c.g[A0][0], c.g[A1][0]);
        let mut sum = 0;
        for n in 0..=SWEEP_MAX {
            for i in 0..SWEEP_SPAN / 4 {
                put32(c, COPY + 4 * i, mix((n << 16 | i) as u64) as u32);
            }
            c.g[A0][0] = dst;
            c.g[A1][0] = src;
            c.g[A2][0] = n as u64;
            c.pc = 0x003c_51e8;
            copy(c);
            for i in 0..SWEEP_SPAN / 4 {
                sum = mix(sum ^ get32(c, COPY + 4 * i) as u64);
            }
            c.bus.write64(SUMS + 8 * n, sum);
        }
        store_exit(c);
    }

    /// Every length from 0 to 0x110 at every alignment of `dst`, with `src` aligned alike (seed
    /// digit 0) and at other offsets, the ranges apart.
    #[test]
    fn mem_copy_every_length() {
        fn t(c: &mut Cpu) {
            sweep(c, a_mem_copy);
        }
        run(0x003c_51e8, t, 48, &|c, r, seed| {
            fill(c, r, COPY + 0x800, 0x60);
            let skew = seed % 16;
            let off = if seed / 16 == 0 {
                0
            } else {
                1 + r.next_u32() % 15
            };
            args(
                c,
                r,
                &[COPY + 0x10 + skew, COPY + 0x810 + (skew + off) % 16],
            );
        });
    }

    // --- Linked lists. ------------------------------------------------------------------------

    /// Even seeds: a proper list of 0 to 4 nodes (seed digit), the argument a node outside it for
    /// the pushes, each of its nodes in turn for the removal (one outside it when it is empty).
    /// Odd seeds: the list's words, every link and the argument picked from the same few
    /// addresses, also ones a word before and after the list's own, so that the stores hit words
    /// the function reads again or writes twice. The count at 0, at the sign change and at -1.
    fn list_fix(c: &mut Cpu, r: &mut Rng, seed: u32, member: bool) {
        let pool = [
            0,
            LIST - 8,
            LIST - 4,
            LIST,
            LIST + 4,
            LIST + 8,
            NODES[0],
            NODES[1],
            NODES[2],
            NODES[3],
            NEW,
        ];
        for i in 0..0x10 {
            let v = pick(r, &pool);
            put32(c, LIST - 0x10 + 4 * i, v);
        }
        for node in NODES.into_iter().chain([NEW]) {
            for i in 0..4 {
                let v = pick(r, &pool);
                put32(c, node + 4 * i, v);
            }
        }
        if seed % 2 == 1 {
            let node = pick(r, &pool[1..]);
            args(c, r, &[LIST, node]);
            return;
        }
        let len = seed / 2 % 5;
        let link = |i: u32| if i < len { NODES[i as usize] } else { 0 };
        for i in 0..len {
            put32(c, link(i) + NODE_NEXT, link(i + 1));
            put32(c, link(i) + NODE_PREV, link(i.wrapping_sub(1)));
        }
        put32(c, LIST + LIST_HEAD, link(0));
        put32(c, LIST + LIST_TAIL, link(len.wrapping_sub(1)));
        let count = pick(r, &[len, 0, 0x7fff_ffff, 0x8000_0000, 0xffff_ffff]);
        put32(c, LIST + LIST_COUNT, count);
        let node = if member && len != 0 {
            link(seed / 10 % len)
        } else {
            NEW
        };
        args(c, r, &[LIST, node]);
    }

    /// Whether the list is empty, on the proper lists.
    fn list_is_empty(c: &mut Cpu) -> Vec<Option<bool>> {
        vec![Some(get32(c, LIST + LIST_HEAD) == 0)]
    }

    /// The three words over random ones; `v0` is not touched.
    #[test]
    fn list_init_boundary() {
        with_exit!(t, a_list_init);
        run(0x003c_6278, t, 60, &|c, r, _| {
            fill(c, r, LIST - 0x10, 0x10);
            args(c, r, &[LIST]);
        });
    }

    /// Empty (the node becomes the tail) and not; `v0` the new count.
    #[test]
    fn list_push_front_boundary() {
        const ENTRY: u32 = 0x003c_6288;
        with_exit!(t, a_list_push_front);
        let fix = |c: &mut Cpu, r: &mut Rng, seed: u32| list_fix(c, r, seed, false);
        run(ENTRY, t, 600, &fix);
        reaches(ENTRY, 600, &fix, &list_is_empty);
    }

    /// Empty (the node becomes the head) and not; `v0` the new count.
    #[test]
    fn list_push_back_boundary() {
        const ENTRY: u32 = 0x003c_62b8;
        with_exit!(t, a_list_push_back);
        let fix = |c: &mut Cpu, r: &mut Rng, seed: u32| list_fix(c, r, seed, false);
        run(ENTRY, t, 600, &fix);
        reaches(ENTRY, 600, &fix, &list_is_empty);
    }

    /// Empty (`v0` 0, nothing stored), the last node, one of several.
    #[test]
    fn list_pop_front_boundary() {
        const ENTRY: u32 = 0x003c_62e8;
        with_exit!(t, a_list_pop_front);
        let fix = |c: &mut Cpu, r: &mut Rng, seed: u32| list_fix(c, r, seed, false);
        run(ENTRY, t, 600, &fix);
        reaches(ENTRY, 600, &fix, &|c| {
            let head = get32(c, LIST + LIST_HEAD);
            let next = get32(c, head + NODE_NEXT);
            vec![Some(head == 0), (head != 0).then_some(next == 0)]
        });
    }

    /// The head, a middle node, the tail and the only node; a node outside; and a node whose
    /// register holds other bits above the address, which is never taken for the head or tail.
    #[test]
    fn list_remove_boundary() {
        const ENTRY: u32 = 0x003c_6320;
        with_exit!(t, a_list_remove);
        let fix = |c: &mut Cpu, r: &mut Rng, seed: u32| list_fix(c, r, seed, true);
        run(ENTRY, t, 1200, &fix);
        reaches(ENTRY, 1200, &fix, &|c| {
            let (node, low) = (arg64(c, 1), arg(c, 1));
            let head = get32(c, LIST + LIST_HEAD);
            let tail = get32(c, LIST + LIST_TAIL);
            let next = get32(c, low + NODE_NEXT);
            let prev = get32(c, low + NODE_PREV);
            vec![
                Some(node == sx(head)),
                Some(node == sx(tail)),
                (low == head).then_some(node == sx(head)),
                (low == tail).then_some(node == sx(tail)),
                (node == sx(head)).then_some(node == sx(tail)),
                Some(prev == 0),
                Some(next == 0),
            ]
        });
    }

    // --- Effect chains. -----------------------------------------------------------------------

    fn dsp_node(i: u32) -> u32 {
        DSP + 0x40 * i
    }

    /// Seed digits: 0 to 5 nodes; where the words overlap: nowhere, the head word is the new
    /// node's next link, or the first node's previous link; the new node is one of the chain, or
    /// starts 8 bytes before the last node or 8 bytes after the first (its links share a word
    /// with the neighbour's, so the order of the stores shows). The priorities rise by 0 to 2
    /// around 0x10, 0x8000 and 0xffff, and the new one is one below, at or one above one of them.
    fn insert_fix(c: &mut Cpu, r: &mut Rng, seed: u32) {
        let len = seed % 6;
        let overlap = if len == 0 { 0 } else { seed / 6 % 6 };
        fill(c, r, DSP, 0x60);
        fill(c, r, DSP_NEW, 0x10);
        let mut priority = pick(r, &[0x10u32, 0x7ffc, 0xfff5]);
        let mut priorities = vec![priority];
        for i in 0..len {
            let node = dsp_node(i);
            let next = if i + 1 < len { dsp_node(i + 1) } else { 0 };
            let prev = if i > 0 { dsp_node(i - 1) } else { 0 };
            put32(c, node + DSP_NEXT, next);
            put32(c, node + DSP_PREV, prev);
            c.bus.write16(node + DSP_PRIORITY, priority as u16);
            priorities.push(priority);
            priority += r.next_u32() % 3;
        }
        let new = (pick(r, &priorities) + r.next_u32() % 3 - 1) as u16;
        let member = dsp_node(r.next_u32() % len.max(1));
        let (head, node) = match overlap {
            1 => (DSP_NEW + DSP_NEXT, DSP_NEW),
            2 => (dsp_node(0) + DSP_PREV, DSP_NEW),
            3 => (CHAIN, member),
            4 => (CHAIN, dsp_node(len - 1) - 8),
            5 => (CHAIN, dsp_node(0) + 8),
            _ => (CHAIN, DSP_NEW),
        };
        put32(c, head, if len == 0 { 0 } else { dsp_node(0) });
        if overlap != 3 {
            c.bus.write16(node + DSP_PRIORITY, new);
        }
        args(c, r, &[head, node]);
    }

    /// An empty chain (`v0` untouched), in front (`v0` 0), in the middle (0) and at the end (1).
    #[test]
    fn dsp_insert_sorted_boundary() {
        const ENTRY: u32 = 0x003c_8f48;
        with_exit!(t, a_dsp_insert_sorted);
        run(ENTRY, t, 1080, &insert_fix);
        reaches(ENTRY, 1080, &insert_fix, &|c| {
            let (head, node) = (arg(c, 0), arg(c, 1));
            let first = get32(c, head);
            let priority = c.bus.read16(node + DSP_PRIORITY);
            let (mut at, mut walked, mut tie) = (first, 0, false);
            while at != 0 {
                let p = c.bus.read16(at + DSP_PRIORITY);
                tie |= p == priority;
                if p >= priority {
                    break;
                }
                walked += 1;
                at = get32(c, at + DSP_NEXT);
            }
            let some = first != 0;
            vec![
                Some(some),
                some.then_some(walked > 0),
                some.then_some(walked > 1),
                some.then_some(at == 0),
                some.then_some(tie),
            ]
        });
    }

    // --- VU0 context. -------------------------------------------------------------------------

    /// VF0 to VF31, ACC and the control registers but the flags (VI, R, I and Q), in RAM.
    fn store_vu(c: &mut Cpu) {
        for vf in 0..32 {
            let v = c.vu0().vf(vf);
            for (k, w) in v.into_iter().enumerate() {
                put32(c, VU + 0x10 * vf as u32 + 4 * k as u32, w);
            }
        }
        let acc = c.vu0().acc();
        for (k, w) in acc.into_iter().enumerate() {
            put32(c, VU + 0x200 + 4 * k as u32, w);
        }
        // Not the flags (status, MAC, clip: 16..=18), which are not reproduced.
        for reg in (0..=15).chain(19..=22) {
            let v = c.vu0().read_ctrl(reg);
            put32(c, VU + 0x210 + 4 * reg, v);
        }
    }

    /// A VU0 with something in every register: MAC flags from a product that is zero, negative,
    /// too large, too small or none of these in each lane, then random registers and `acc`.
    fn fill_vu(c: &mut Cpu, r: &mut Rng, acc: [u32; 4]) {
        const F: [u32; 6] = [
            0,
            0x8000_0000,
            0x3f80_0000,
            0xbf80_0000,
            0x7149_f2ca,
            0x0da2_4260,
        ];
        let a = [pick(r, &F), pick(r, &F), pick(r, &F), pick(r, &F)];
        let b = [pick(r, &F), pick(r, &F), pick(r, &F), pick(r, &F)];
        c.vu0().set_vf(1, a);
        c.vu0().set_vf(2, b);
        c.vu0().mul(0b1111, 1, 1, Src::Vec(2));
        for vf in 1..32 {
            let v = [r.next_u32(), r.next_u32(), r.next_u32(), r.next_u32()];
            c.vu0().set_vf(vf, v);
        }
        c.vu0().set_acc(acc);
        for reg in (1..=16).chain([18, 20, 21, 22]) {
            c.vu0().write_ctrl(reg, r.next_u32());
        }
    }

    /// Random registers, ACC with zeros, denormals and the largest exponent too, and every kind
    /// of MAC flag; the context and the words around it start random. The VU0 state but the
    /// flags is compared after it (vf1 changes, everything else stays); `v0` is not touched.
    #[test]
    fn save_vu0_context_boundary() {
        fn t(c: &mut Cpu) {
            a_save_vu0_context(c);
            store_exit(c);
            store_vu(c);
        }
        run(0x003c_0858, t, 300, &|c, r, _| {
            let acc = [r.edge_f32(), r.edge_f32(), r.edge_f32(), r.edge_f32()];
            fill_vu(c, r, acc);
            fill(c, r, CTX - 0x10, 0xa0);
            let ctx = CTX + 0x10 * (r.next_u32() % 4);
            args(c, r, &[ctx]);
        });
    }

    /// Everything the sound interrupt may overwrite, overwritten.
    fn clobber_vu(c: &mut Cpu) {
        fill_vu(c, &mut Rng(0x5d10_0002_0000_0001), [0x4120_0000; 4]);
    }

    /// ACC lanes an addition of zero does not change.
    fn plain_acc(r: &mut Rng) -> [u32; 4] {
        [(); 4].map(|_| pick(r, &[0u32, 0x8000_0000]) | 0x3f80_0000 | r.next_u32() >> 9)
    }

    /// What a save and a restore bring back: the VF registers and ACC (the flags are not
    /// reproduced).
    fn kept(c: &mut Cpu) -> (Vec<[u32; 4]>, [u32; 4]) {
        let mut vf = Vec::new();
        for i in 0..32 {
            vf.push(c.vu0().vf(i));
        }
        (vf, c.vu0().acc())
    }

    /// Save, overwrite, restore: against the old pair, and the registers come back: vf1 to vf31
    /// and ACC. The flags (status, MAC, clip) are not reproduced and not compared.
    #[test]
    fn vu0_context_round_trip() {
        const ENTRY: u32 = 0x003c_0858;
        fn t(c: &mut Cpu) {
            let ctx = arg(c, 0);
            a_save_vu0_context(c);
            clobber_vu(c);
            crate::snd::restore_vu0_context(c, ctx).expect("no unwind");
            store_vu(c);
            c.pc = crate::difftest::RA;
        }
        let fix = |c: &mut Cpu, r: &mut Rng, _: u32| {
            let acc = plain_acc(r);
            fill_vu(c, r, acc);
            fill(c, r, CTX - 0x10, 0xa0);
            args(c, r, &[CTX]);
        };
        run(ENTRY, t, 200, &fix);
        for seed in 0..200 {
            let mut c = crate::difftest::fresh();
            setup(&mut c, seed, ENTRY, &fix);
            let before = kept(&mut c);
            t(&mut c);
            assert_eq!(kept(&mut c), before, "seed {seed}");
        }
    }
}
