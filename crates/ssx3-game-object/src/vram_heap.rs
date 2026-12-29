//! The VRAM heap, native: the block allocator that places textures in GS memory, with its spare
//! node chain, its size-class lists and the eviction of the cheapest block.
//!
//! All state stays in guest memory. A block of GS memory is a node, named by its index in the
//! node array. Nodes are linked twice: by address, and in the list of its size class. There are
//! 17 classes, each with a list of used blocks and one of free blocks. A backward link that names a list head instead of a node is
//! negative and tagged with the table it means ([`TAG_USED`], [`TAG_FREE`]). The head of the
//! address list is laid out like an 18th free list.
//!
//! The functions of the heap call each other as Rust, so a replacement installed for one of them
//! is not seen by the others. The one call by address is
//! `VramHeap_EvictRange`, which frees blocks itself and can unwind; it takes no stack memory.
//!
//! Sizes, owners and levels that arrive in registers are compared as whole signed 64-bit values,
//! while the size class comes from the low word alone.
//!
//! Left out on purpose: cycle charges, event delivery inside the loops, and leftover registers.
//! The functions without a result leave `v0` alone (the originals leave addresses and flags there,
//! which no caller reads).

use crate::abi::{arg, arg64, ret, set_ret};
use crate::call::{JOB_RA, Unwound, call_ptr};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;

// --- Guest functions still called by address. --------------------------------------------------

/// `VramHeap_EvictRange(heap, size, keep_a, keep_b, level)`.
const EVICT_RANGE: u32 = 0x0036_69f0;

// --- Guest data. -------------------------------------------------------------------------------

/// Heap: the node array, then the two tables of list heads (each head is laid out as a node).
const NODES: u32 = 0x1ff0;
const USED_LISTS: u32 = 0x1ff8;
const FREE_LISTS: u32 = 0x21d4;
/// The first node of the spare chain (linked through [`NEXT`]).
const SPARE: u32 = 0x23dc;
/// The array of owner record pointers.
const OWNERS: u32 = 0x23e8;
/// Size classes: blocks of 0x40 to 0x7f bytes are class 0, each class doubles the size.
const CLASSES: i32 = 17;
/// The highest bit of a size in class 0.
const CLASS_0_BIT: i32 = 6;

/// Node: the block's address with its flags in the low bits, size and owner, the address-order
/// links, the size-list links.
const WORD: u32 = 0x0;
const SIZE: u32 = 0x4;
const OWNER: u32 = 0x8;
const PREV: u32 = 0xc;
const NEXT: u32 = 0x10;
const SIZE_PREV: u32 = 0x14;
const SIZE_NEXT: u32 = 0x18;
const NODE_BYTES: u32 = 0x1c;

/// [`WORD`] flags: in use, never evicted, and which pair of owner record fields names the block.
const USED: i32 = 1;
const LOCKED: i32 = 2;
const SECOND_PAIR: i32 = 4;
const FLAGS: i32 = 0x3f;

/// The end of a list.
const NONE: i32 = -1;
/// A tagged link: the table it means, and the class.
const TAG_USED: i32 = 0x9000_0000_u32 as i32;
const TAG_FREE: i32 = 0xa000_0000_u32 as i32;
const TAG_TABLE: i32 = 0x7000_0000;
const TAG_CLASS: i32 = 0x0fff_ffff;

/// The owner of a block nobody has to be told about.
const NO_OWNER: i32 = 0x7fff_ffff;
/// Owner record: the two pairs of words that name the owner's block.
const RECORD_FIRST_PAIR: [u32; 2] = [0x30, 0x28];
const RECORD_SECOND_PAIR: [u32; 2] = [0x34, 0x2c];

/// Per owner: the level it was last used at, and what a byte of it costs to load again.
const OWNER_STATS: u32 = 0x0053_ab80;
const STATS_WEIGHT: u32 = 0x4;
const STATS_BYTES: u32 = 8;
/// A block is evicted only when it costs less than this.
const COST_LIMIT: i32 = 0x7fff_ffff;

/// Allocations are at least this large; page-aligned ones are whole 8 KiB pages.
const MIN_BLOCK: i64 = 0x100;
const PAGE_MASK: i32 = 0x1fff;

// --- Nodes. ------------------------------------------------------------------------------------

/// A node or a list head, by guest address.
#[derive(Clone, Copy)]
struct Node(u32);

impl Node {
    fn get(self, c: &mut Cpu, field: u32) -> i32 {
        c.lw(self.0.wrapping_add(field)) as i32
    }

    fn set(self, c: &mut Cpu, field: u32, v: i32) {
        c.sw(self.0.wrapping_add(field), v as u32 as u64);
    }

    fn has(self, c: &mut Cpu, flag: i32) -> bool {
        self.get(c, WORD) & flag != 0
    }
}

/// The address of entry `index` of an array of nodes.
fn node_at(base: u32, index: i32) -> Node {
    Node(base.wrapping_add((index as u32).wrapping_mul(NODE_BYTES)))
}

/// The size class of a block: `floor(log2(size)) - 6`. A size without any significant bit (0 and
/// -1) is class -7, and a negative one counts by its complement.
fn size_class(size: i32) -> i32 {
    let magnitude = if size < 0 { !size } else { size };
    let highest_bit = 31 - magnitude.leading_zeros() as i32;
    highest_bit - CLASS_0_BIT
}

// --- The heap. ---------------------------------------------------------------------------------

/// A VRAM heap in guest memory. It holds the whole register the caller passed, which
/// `VramHeap_EvictRange` gets again; the address is the low word.
#[derive(Clone, Copy)]
struct VramHeap(u64);

impl VramHeap {
    fn field(self, offset: u32) -> u32 {
        (self.0 as u32).wrapping_add(offset)
    }

    fn word(self, c: &mut Cpu, offset: u32) -> i32 {
        c.lw(self.field(offset)) as i32
    }

    fn node(self, c: &mut Cpu, index: i32) -> Node {
        node_at(self.word(c, NODES) as u32, index)
    }

    /// The head of a size list. The class is not checked: the callers read past the tables for a
    /// class out of range, as the game does.
    fn list_head(self, table: u32, class: i32) -> Node {
        node_at(self.field(table), class)
    }

    /// What a backward link names: a node, or a list head.
    fn linked(self, c: &mut Cpu, link: i32) -> Node {
        if link >= 0 {
            return self.node(c, link);
        }
        let table = if link & TAG_TABLE == TAG_USED & TAG_TABLE {
            USED_LISTS
        } else {
            FREE_LISTS
        };
        self.list_head(table, link & TAG_CLASS)
    }

    /// Take a node out of the list that runs through its fields `prev` and `next`. The node
    /// keeps its own links.
    fn unlink(self, c: &mut Cpu, index: i32, prev: u32, next: u32) {
        let node = self.node(c, index);
        let before = node.get(c, prev);
        let after = node.get(c, next);
        self.linked(c, before).set(c, next, after);
        if after >= 0 {
            self.node(c, after).set(c, prev, before);
        }
    }

    /// `int VramHeap_PopSpareNode(VramHeap* h)` (0x365fe8): take the first node of the spare
    /// chain. The caller has checked that there is one.
    fn pop_spare_node(self, c: &mut Cpu) -> i32 {
        let index = self.word(c, SPARE);
        let next = self.node(c, index).get(c, NEXT);
        c.sw(self.field(SPARE), next as u32 as u64);
        index
    }

    /// `void VramHeap_RemoveNode(VramHeap* h, int index)` (0x366008): take a node out of the
    /// address list and put it at the front of the spare chain.
    fn remove_node(self, c: &mut Cpu, index: i32) {
        self.unlink(c, index, PREV, NEXT);
        let spare = self.word(c, SPARE);
        self.node(c, index).set(c, NEXT, spare);
        c.sw(self.field(SPARE), index as u32 as u64);
    }

    /// `void VramHeap_LinkFreeBlock(VramHeap* h, int index)` (0x3660a8): put a block, used or
    /// free, into the list of its size class. Used lists run from low addresses to high, free
    /// lists from small blocks to large. The last node of a list is not compared: a block that
    /// gets that far goes behind it, even if it belongs in front.
    fn link_block(self, c: &mut Cpu, index: i32) {
        let node = self.node(c, index);
        let word = node.get(c, WORD);
        let size = node.get(c, SIZE);
        let used = word & USED != 0;
        let (table, tag) = if used {
            (USED_LISTS, TAG_USED)
        } else {
            (FREE_LISTS, TAG_FREE)
        };
        let class = size_class(size);
        let head = self.list_head(table, class);
        let mut at = head.get(c, SIZE_NEXT);
        if at == NONE {
            head.set(c, SIZE_NEXT, index);
            node.set(c, SIZE_NEXT, NONE);
            node.set(c, SIZE_PREV, class | tag);
            return;
        }
        while at >= 0 {
            let current = self.node(c, at);
            let next = current.get(c, SIZE_NEXT);
            if next == NONE {
                current.set(c, SIZE_NEXT, index);
                node.set(c, SIZE_NEXT, NONE);
                node.set(c, SIZE_PREV, at);
                return;
            }
            let belongs_before = if used {
                word < current.get(c, WORD)
            } else {
                size <= current.get(c, SIZE)
            };
            if belongs_before {
                let before = current.get(c, SIZE_PREV);
                node.set(c, SIZE_NEXT, at);
                node.set(c, SIZE_PREV, before);
                self.linked(c, before).set(c, SIZE_NEXT, index);
                current.set(c, SIZE_PREV, index);
                return;
            }
            at = next;
        }
    }

    /// `void VramHeap_UnlinkSizeList(VramHeap* h, int index)` (0x366238): take a block out of
    /// the list of its size class.
    fn unlink_size_list(self, c: &mut Cpu, index: i32) {
        self.unlink(c, index, SIZE_PREV, SIZE_NEXT);
    }

    /// `void VramHeap_SplitBlock(VramHeap* h, int index, int size)` (0x3662d0): mark a free block
    /// used and cut it down to `size`. What is left over becomes a free block behind it, unless
    /// the size fits exactly or no spare node is left (the block then keeps its whole size).
    fn split_block(self, c: &mut Cpu, index: i32, size: i64) {
        let node = self.node(c, index);
        self.unlink_size_list(c, index);
        let whole = node.get(c, SIZE);
        if size != whole as i64 && self.word(c, SPARE) != NONE {
            let kept = size as i32;
            let rest_index = self.pop_spare_node(c);
            let rest = self.node(c, rest_index);
            let word = node.get(c, WORD);
            rest.set(c, WORD, word.wrapping_add(kept));
            rest.set(c, OWNER, NONE);
            rest.set(c, PREV, index);
            rest.set(c, SIZE, whole.wrapping_sub(kept));
            let next = node.get(c, NEXT);
            rest.set(c, NEXT, next);
            if next >= 0 {
                self.node(c, next).set(c, PREV, rest_index);
            }
            node.set(c, NEXT, rest_index);
            self.link_block(c, rest_index);
            node.set(c, SIZE, kept);
        }
        let word = node.get(c, WORD);
        node.set(c, WORD, word | USED);
        self.link_block(c, index);
    }

    /// `void VramHeap_FreeBlock(VramHeap* h, int index)` (0x3663d8): free a block, tell its owner
    /// that the block is gone, and merge it with the free blocks around it. The block keeps its
    /// owner field.
    fn free_block(self, c: &mut Cpu, index: i32) {
        let mut index = index;
        let mut node = self.node(c, index);
        let owner = node.get(c, OWNER);
        if owner != NO_OWNER {
            let records = self.word(c, OWNERS) as u32;
            let record = c.lw(records.wrapping_add((owner as u32).wrapping_mul(4))) as u32;
            let pair = if node.has(c, SECOND_PAIR) {
                RECORD_SECOND_PAIR
            } else {
                RECORD_FIRST_PAIR
            };
            for field in pair {
                c.sw(record.wrapping_add(field), NONE as u32 as u64);
            }
        }
        let word = node.get(c, WORD);
        node.set(c, WORD, word & !FLAGS);
        self.unlink_size_list(c, index);
        self.link_block(c, index);
        loop {
            // The lower block of the pair to merge: the one before if it is free, else this one.
            let prev = node.get(c, PREV);
            if self.is_free(c, prev) {
                index = prev;
                node = self.node(c, prev);
            } else {
                let next = node.get(c, NEXT);
                if !self.is_free(c, next) {
                    return;
                }
            }
            let next = node.get(c, NEXT);
            self.unlink_size_list(c, index);
            self.unlink_size_list(c, next);
            let size = node.get(c, SIZE);
            let more = self.node(c, next).get(c, SIZE);
            node.set(c, SIZE, size.wrapping_add(more));
            self.remove_node(c, next);
            self.link_block(c, index);
        }
    }

    /// Whether an address-order link names a free block.
    fn is_free(self, c: &mut Cpu, link: i32) -> bool {
        link >= 0 && !self.node(c, link).has(c, USED)
    }

    /// `int VramHeap_FindFreeBlock(VramHeap* h, int size)` (0x3667f8): the first free block of at
    /// least `size` bytes, from the size's own class upwards; -1 if there is none.
    fn find_free_block(self, c: &mut Cpu, size: i64) -> i32 {
        for class in size_class(size as i32)..CLASSES {
            let mut at = self.list_head(FREE_LISTS, class).get(c, SIZE_NEXT);
            while at >= 0 {
                let node = self.node(c, at);
                if node.get(c, SIZE) as i64 >= size {
                    return at;
                }
                at = node.get(c, SIZE_NEXT);
            }
        }
        NONE
    }

    /// `int VramHeap_EvictCheapestBlock(VramHeap* h, int size, int keep_a, int keep_b, int level)`
    /// (0x3668f8): free the cheapest used block of the size's own class that holds `size` bytes,
    /// is not locked and belongs to neither `keep_a` nor `keep_b`. A block whose owner was last
    /// used at `level` or before costs nothing. Returns whether a block was freed.
    fn evict_cheapest_block(
        self,
        c: &mut Cpu,
        size: i64,
        keep_a: i64,
        keep_b: i64,
        level: i64,
    ) -> bool {
        let mut best = NONE;
        let mut best_cost = COST_LIMIT;
        let mut at = self
            .list_head(USED_LISTS, size_class(size as i32))
            .get(c, SIZE_NEXT);
        while at >= 0 {
            let node = self.node(c, at);
            let block_size = node.get(c, SIZE);
            let owner = node.get(c, OWNER);
            let kept = [keep_a, keep_b].contains(&(owner as i64));
            if block_size as i64 >= size && !node.has(c, LOCKED) && !kept {
                let stats = OWNER_STATS.wrapping_add((owner as u32).wrapping_mul(STATS_BYTES));
                let last_used = c.lw(stats) as i32;
                let cost = if level < last_used as i64 {
                    let weight = c.lw(stats.wrapping_add(STATS_WEIGHT)) as i32;
                    block_size.wrapping_mul(weight)
                } else {
                    0
                };
                if cost < best_cost {
                    best_cost = cost;
                    best = at;
                }
            }
            at = node.get(c, SIZE_NEXT);
        }
        if best < 0 {
            return false;
        }
        self.free_block(c, best);
        true
    }

    /// `int VramHeap_Alloc(VramHeap* h, int size, int owner, int keep, int level, int page_align)`
    /// (0x366ce0): allocate a block for `owner`, evicting until one is free: the cheapest single
    /// block, or else the cheapest range. Blocks of `owner` and `keep` stay. Returns the block's
    /// index. It tries for as long as it takes: a size that can never fit does not return.
    fn alloc(
        self,
        c: &mut Cpu,
        size: i64,
        owner: i64,
        keep: i64,
        level: i64,
        page_align: bool,
    ) -> Result<i32, Unwound> {
        let mut size = size;
        if page_align {
            let bytes = size as i32;
            size = bytes.wrapping_add(bytes.wrapping_neg() & PAGE_MASK) as i64;
        }
        size = size.max(MIN_BLOCK);
        let index = loop {
            let index = self.find_free_block(c, size);
            if index >= 0 {
                break index;
            }
            if !self.evict_cheapest_block(c, size, owner, keep, level) {
                self.evict_range(c, size, owner, keep, level)?;
            }
        };
        self.split_block(c, index, size);
        self.node(c, index).set(c, OWNER, owner as i32);
        Ok(index)
    }

    /// Call `VramHeap_EvictRange` with whole registers. `v0` is the 0 of the failed eviction
    /// before it.
    fn evict_range(
        self,
        c: &mut Cpu,
        size: i64,
        keep_a: i64,
        keep_b: i64,
        level: i64,
    ) -> Result<(), Unwound> {
        c.g[A0][0] = self.0;
        c.g[A1][0] = size as u64;
        c.g[A2][0] = keep_a as u64;
        c.g[A3][0] = keep_b as u64;
        c.g[T0][0] = level as u64;
        c.g[V0][0] = 0;
        call_ptr(c, EVICT_RANGE, JOB_RA)
    }
}

// --- Register adapters. ------------------------------------------------------------------------

fn heap_arg(c: &Cpu) -> VramHeap {
    VramHeap(arg64(c, 0))
}

fn a_pop_spare_node(c: &mut Cpu) {
    let index = heap_arg(c).pop_spare_node(c);
    set_ret(c, index as u32);
    ret(c);
}

fn a_remove_node(c: &mut Cpu) {
    heap_arg(c).remove_node(c, arg(c, 1) as i32);
    ret(c);
}

fn a_link_block(c: &mut Cpu) {
    heap_arg(c).link_block(c, arg(c, 1) as i32);
    ret(c);
}

fn a_unlink_size_list(c: &mut Cpu) {
    heap_arg(c).unlink_size_list(c, arg(c, 1) as i32);
    ret(c);
}

fn a_split_block(c: &mut Cpu) {
    heap_arg(c).split_block(c, arg(c, 1) as i32, arg64(c, 2) as i64);
    ret(c);
}

fn a_free_block(c: &mut Cpu) {
    heap_arg(c).free_block(c, arg(c, 1) as i32);
    ret(c);
}

fn a_find_free_block(c: &mut Cpu) {
    let index = heap_arg(c).find_free_block(c, arg64(c, 1) as i64);
    set_ret(c, index as u32);
    ret(c);
}

fn a_evict_cheapest_block(c: &mut Cpu) {
    let [size, keep_a, keep_b, level] = [1, 2, 3, 4].map(|i| arg64(c, i) as i64);
    let evicted = heap_arg(c).evict_cheapest_block(c, size, keep_a, keep_b, level);
    set_ret(c, evicted as u32);
    ret(c);
}

fn a_alloc(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let [size, owner, keep, level] = [1, 2, 3, 4].map(|i| arg64(c, i) as i64);
    let page_align = arg64(c, 5) != 0;
    if let Ok(index) = heap_arg(c).alloc(c, size, owner, keep, level, page_align) {
        set_ret(c, index as u32);
        c.g[RA][0] = ra;
        ret(c);
    }
}

/// The replacements of this unit: (address, function, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0036_5fe8, a_pop_spare_node, "VramHeap_PopSpareNode"),
    (0x0036_6008, a_remove_node, "VramHeap_RemoveNode"),
    (0x0036_60a8, a_link_block, "VramHeap_LinkFreeBlock"),
    (0x0036_6238, a_unlink_size_list, "VramHeap_UnlinkSizeList"),
    (0x0036_62d0, a_split_block, "VramHeap_SplitBlock"),
    (0x0036_63d8, a_free_block, "VramHeap_FreeBlock"),
    (0x0036_67f8, a_find_free_block, "VramHeap_FindFreeBlock"),
    (
        0x0036_68f8,
        a_evict_cheapest_block,
        "VramHeap_EvictCheapestBlock",
    ),
    (0x0036_6ce0, a_alloc, "VramHeap_Alloc"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, Map, fall_back, hook, prev_cell};
    use crate::difftest::vectors::{self, Digest};
    use crate::difftest::{DATA, Rng, SP as STACK_TOP, fresh, ram_diff, scramble, seed_count};
    use crate::ssx3_ee::s12;
    use ssx3_ee_rt::cpu::sx;
    use std::sync::atomic::{AtomicU32, Ordering::Relaxed};

    /// This module's fixture range (the block addresses in the nodes are GS addresses, never
    /// followed).
    const F: u32 = DATA + 0x70_0000;
    /// The gate of the fake `VramHeap_EvictRange`: [`FAKED`] answers from the script,
    /// [`COUNTED`] counts the call and runs the real body, anything else just runs it.
    const GATE: u32 = F;
    const FAKED: u32 = 0x5e33_0001;
    const COUNTED: u32 = 0x5e33_0002;
    /// The calls so far, the call that unwinds, the first call that frees everything, and
    /// whether the fake writes `v0`.
    const CALLS: u32 = F + 0x4;
    const UNWIND_AT: u32 = F + 0x8;
    const FREE_ALL_FROM: u32 = F + 0xc;
    const WRITES_V0: u32 = F + 0x10;
    /// What the wrapped function left: `pc`, `sp`, `v0`, `ra`.
    const RESULT: u32 = F + 0x20;
    /// The registers and the entry `pc` of each faked call.
    const JOURNAL: u32 = F + 0x100;
    const JOURNAL_ROW: u32 = 0x40;
    const JOURNAL_ROWS: u32 = 32;

    const HEAP: u32 = F + 0x1000;
    const HEAP_BYTES: u32 = 0x23ec;
    /// The game keeps the node array at the start of the heap and moves it to the scratchpad while
    /// it draws. The boundary tests have it here for half of the seeds, so that it is in RAM.
    const NODES_APART: u32 = F + 0x4000;
    const SCRATCHPAD: u32 = 0x7000_0000;
    /// The nodes `VramHeap_Init` sets up, which fill the space in front of [`NODES`].
    const NODE_COUNT: u32 = 292;
    /// Pointers to the owner records; the entry before the table (owner -1) is valid too.
    const OWNER_TABLE: u32 = F + 0x6010;
    const RECORDS: u32 = F + 0x6100;
    const RECORD_BYTES: u32 = 0x40;
    const TABLE_LEN: u32 = 16;
    /// The owners the tests allocate for.
    const OWNER_COUNT: u32 = 12;
    const VRAM_BYTES: u32 = 0x20_0000;
    const LARGEST: u32 = 0x1_0000;

    const RETURN_TO: u32 = 0x0012_3458;
    const HEAP_INIT: u32 = 0x0036_5e40;
    const LINK: u32 = 0x0036_60a8;
    const UNLINK: u32 = 0x0036_6238;
    const FREE: u32 = 0x0036_63d8;
    const EVICT_CHEAPEST: u32 = 0x0036_68f8;
    const ALLOC: u32 = 0x0036_6ce0;

    // --- Helpers. ------------------------------------------------------------------------------

    fn rd(c: &mut Cpu, a: u32) -> u32 {
        c.bus.read32(a)
    }

    fn put(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn pick<T: Copy>(r: &mut Rng, of: &[T]) -> T {
        of[r.next_u32() as usize % of.len()]
    }

    fn one_in(r: &mut Rng, n: u32) -> bool {
        r.next_u32() % n == 0
    }

    /// A register whose low word alone is read: sign-extended, zero-extended or with junk above.
    fn reg(r: &mut Rng, v: u32) -> u64 {
        match r.next_u32() % 3 {
            0 => sx(v),
            1 => v as u64,
            _ => junk_above(r, v),
        }
    }

    fn junk_above(r: &mut Rng, v: u32) -> u64 {
        (r.next_u32() as u64) << 32 | v as u64
    }

    fn node_addr(c: &mut Cpu, index: u32) -> u32 {
        rd(c, HEAP + NODES).wrapping_add(index.wrapping_mul(NODE_BYTES))
    }

    #[derive(Clone, Copy)]
    struct Block {
        index: u32,
        word: u32,
        size: u32,
        owner: u32,
    }

    impl Block {
        fn used(&self) -> bool {
            self.word & 1 != 0
        }
    }

    /// The blocks in address order.
    fn blocks(c: &mut Cpu) -> Vec<Block> {
        let mut out = Vec::new();
        let mut index = rd(c, HEAP + 0x23c0);
        while (index as i32) >= 0 {
            assert!(out.len() < NODE_COUNT as usize, "the address list loops");
            let n = node_addr(c, index);
            out.push(Block {
                index,
                word: rd(c, n + WORD),
                size: rd(c, n + SIZE),
                owner: rd(c, n + OWNER),
            });
            index = rd(c, n + NEXT);
        }
        out
    }

    fn pick_block(c: &mut Cpu, r: &mut Rng, used: bool) -> Option<Block> {
        let of: Vec<Block> = blocks(c).into_iter().filter(|b| b.used() == used).collect();
        (!of.is_empty()).then(|| pick(r, &of))
    }

    /// Whether evicting can make room for `size` bytes: a run of blocks that are free, or neither
    /// locked nor kept. Without one the allocator never returns.
    fn has_room(blocks: &[Block], size: u32, keep: [u32; 2]) -> bool {
        let mut run = 0;
        blocks.iter().any(|b| {
            let stays = b.used() && (b.word & 2 != 0 || keep.contains(&b.owner));
            run = if stays { 0 } else { run + b.size };
            run >= size
        })
    }

    /// The body in `addr`'s override slot: the port the game's slot table put there. The
    /// fixtures build and use their heaps with the ports, so that they run the same with and
    /// without the oracle.
    fn port(addr: u32) -> fn(&mut Cpu) {
        crate::ssx3_ee::get_override(addr).expect("a function with an override slot")
    }

    /// Call `f` with `args` in `a0`.. and `t0`.., check that it returned, and return `v0`.
    fn call(c: &mut Cpu, entry: u32, f: fn(&mut Cpu), args: &[u64]) -> u64 {
        for (i, a) in args.iter().enumerate() {
            c.g[A0 + i][0] = *a;
        }
        let sp = c.g[SP][0];
        c.g[RA][0] = sx(RETURN_TO);
        c.pc = entry;
        c.cycles = 0;
        f(c);
        c.cycles = 0;
        assert_eq!(c.pc, RETURN_TO, "{entry:#x} did not return");
        assert_eq!(c.g[SP][0], sp, "{entry:#x} moved sp");
        c.g[V0][0]
    }

    // --- Fixtures. -----------------------------------------------------------------------------

    /// How the fixture's heap was used before the test.
    #[derive(Clone, Copy)]
    enum Fill {
        /// One free block.
        New,
        /// Up to half of the memory in use.
        Half,
        /// Up to 15/16 of it.
        Full,
    }

    fn block_size(r: &mut Rng) -> u32 {
        let most = pick(r, &[4, 32, LARGEST / 0x100]);
        0x100 * (1 + r.next_u32() % most)
    }

    fn some_owner(r: &mut Rng) -> u32 {
        if one_in(r, 5) {
            NO_OWNER as u32
        } else {
            r.next_u32() % OWNER_COUNT
        }
    }

    /// An empty heap as the game sets it up, with owner records and owner stats (also for the
    /// owners -1 and none, which index the entry before).
    fn new_heap(c: &mut Cpu, r: &mut Rng, nodes: u32) {
        put(c, HEAP + NODES, nodes);
        for i in 0..=TABLE_LEN {
            put(c, OWNER_TABLE + 4 * i - 4, RECORDS + RECORD_BYTES * i);
            for word in 0..RECORD_BYTES / 4 {
                put(c, RECORDS + RECORD_BYTES * i + 4 * word, r.next_u32());
            }
            let stats = OWNER_STATS + STATS_BYTES * i - STATS_BYTES;
            put(c, stats, r.next_u32() % 100);
            put(c, stats + STATS_WEIGHT, r.next_u32() % 8);
        }
        let base = 0x1000 * (r.next_u32() % 4);
        call(
            c,
            HEAP_INIT,
            port(HEAP_INIT),
            &[
                HEAP as u64,
                base as u64,
                VRAM_BYTES as u64,
                OWNER_TABLE as u64,
            ],
        );
    }

    /// Use the heap through the ports, then lock some blocks and choose the record
    /// pair of others.
    fn use_heap(c: &mut Cpu, r: &mut Rng, fill: Fill) {
        let (calls, limit) = match fill {
            Fill::New => return,
            Fill::Half => (r.next_u32() % 80, VRAM_BYTES / 2),
            Fill::Full => (150 + r.next_u32() % 300, VRAM_BYTES / 16 * 15),
        };
        for _ in 0..calls {
            let now = blocks(c);
            if one_in(r, 4) {
                if let Some(b) = pick_block(c, r, true) {
                    call(c, FREE, port(FREE), &[HEAP as u64, b.index as u64]);
                }
                continue;
            }
            let in_use: u32 = now.iter().filter(|b| b.used()).map(|b| b.size).sum();
            let (size, owner, keep) = (block_size(r), some_owner(r), 7);
            if in_use + size > limit || !has_room(&now, size, [owner, keep]) {
                continue;
            }
            let args = [HEAP, size, owner, keep, 50, 0].map(u64::from);
            call(c, ALLOC, port(ALLOC), &args);
        }
        for b in blocks(c).into_iter().filter(Block::used) {
            let flags = pick(r, &[0, 0, 0, LOCKED, SECOND_PAIR, SECOND_PAIR]);
            let n = node_addr(c, b.index);
            put(c, n + WORD, b.word | flags as u32);
        }
    }

    /// A scrambled machine at `entry` with a used heap in `a0`.
    fn heap_machine(c: &mut Cpu, seed: u32, entry: u32, fill: Fill) -> Rng {
        let mut r = fakes::machine(c, seed, 0x5e33_0000 ^ entry as u64, 0);
        put(c, GATE, 0);
        let nodes = if seed % 2 == 0 { HEAP } else { NODES_APART };
        new_heap(c, &mut r, nodes);
        use_heap(c, &mut r, fill);
        scramble(c, &mut r);
        c.pc = entry;
        c.g[RA][0] = sx(RETURN_TO);
        c.g[A0][0] = reg(&mut r, HEAP);
        r
    }

    fn some_fill(seed: u32) -> Fill {
        [Fill::Half, Fill::Full, Fill::Half, Fill::New][seed as usize / 2 % 4]
    }

    // --- The boundary oracle. ------------------------------------------------------------------

    /// The heap's own calls are Rust calls on the typed side; `VramHeap_EvictRange` is compared.
    fn own_calls_dropped(_: &mut Cpu, call: &[u64; 7]) -> Map {
        match call[0] as u32 {
            0x0036_5fe8 | 0x0036_6008 | 0x0036_60a8 | 0x0036_6238 | 0x0036_62d0 | 0x0036_63d8
            | 0x0036_67f8 | 0x0036_68f8 => Map::Drop(0),
            _ => Map::Keep,
        }
    }

    /// A stack pointer at or below the fixture's `sp` as one token: the old bodies keep their
    /// frames on the guest stack, the typed side none, and an unwind leaves each where it was.
    fn stack_token(sp: u64) -> u64 {
        crate::difftest::vectors::value_or_stack(sp, &(STACK_TOP - 0x4000..STACK_TOP + 1))
    }

    /// Store where the function left the machine. An unwind leaves `ra` at the call's return
    /// address, which differs between the two sides.
    fn store_result(c: &mut Cpu, has_result: bool) {
        let (pc, ra) = (c.pc, c.g[RA][0]);
        let returned = pc == RETURN_TO;
        let v0 = if has_result { c.g[V0][0] } else { 0 };
        let sp = stack_token(c.g[SP][0]);
        c.bus.write64(RESULT, pc as u64);
        c.bus.write64(RESULT + 8, sp);
        c.bus.write64(RESULT + 0x10, v0);
        c.bus.write64(RESULT + 0x18, if returned { ra } else { 0 });
    }

    /// Compare an old body with its adapter. `value`: the whole `v0` is compared; `void`: the
    /// adapter leaves `v0` as it was.
    macro_rules! boundary {
        ($old:path, $typed:ident, value, $seeds:expr, $setup:expr) => {{
            fn old(c: &mut Cpu) {
                $old(c);
                store_result(c, true);
            }
            fn typed(c: &mut Cpu) {
                $typed(c);
                store_result(c, true);
            }
            fakes::boundary_mapped(old, typed, $seeds, $setup, own_calls_dropped, &[]);
        }};
        ($old:path, $typed:ident, void, $seeds:expr, $setup:expr) => {{
            fn old(c: &mut Cpu) {
                $old(c);
                store_result(c, false);
            }
            fn typed(c: &mut Cpu) {
                let v0 = c.g[V0][0];
                $typed(c);
                assert_eq!(c.g[V0][0], v0, "v0 changed");
                store_result(c, false);
            }
            fakes::boundary_mapped(old, typed, $seeds, $setup, own_calls_dropped, &[]);
        }};
    }

    // --- The fake range eviction. --------------------------------------------------------------

    /// Faked calls that returned, and that unwound.
    static FAKE_RETURNS: AtomicU32 = AtomicU32::new(0);
    static FAKE_UNWINDS: AtomicU32 = AtomicU32::new(0);

    fn fake_evict_range(c: &mut Cpu) {
        let gate = rd(c, GATE);
        let n = rd(c, CALLS);
        if gate == FAKED || gate == COUNTED {
            put(c, CALLS, n + 1);
        }
        if gate != FAKED {
            return fall_back(c, prev_cell(fake_evict_range), s12::f_003669f0__generated);
        }
        let mut regs = [A0, A1, A2, A3, T0, V0, SP].map(|r| c.g[r][0]);
        regs[6] = stack_token(regs[6]);
        let entry = c.pc as u64;
        if n < JOURNAL_ROWS {
            for (i, v) in regs.into_iter().chain([entry]).enumerate() {
                c.bus.write64(JOURNAL + JOURNAL_ROW * n + 8 * i as u32, v);
            }
        }
        let ra = c.g[RA][0];
        // Free everything (locked or not) from the scripted call on, so that the size fits in
        // the end; before that one block every other call, so that a retry can find one or not.
        let free_all = n >= rd(c, FREE_ALL_FROM);
        let mut left = if free_all { u32::MAX } else { n % 2 };
        while left > 0 {
            let Some(b) = blocks(c).into_iter().find(Block::used) else {
                break;
            };
            call(c, FREE, port(FREE), &[HEAP as u64, b.index as u64]);
            left -= 1;
        }
        c.g[V0][0] = if rd(c, WRITES_V0) != 0 {
            fakes::mix(n as u64 + 1)
        } else {
            regs[5]
        };
        c.g[RA][0] = ra;
        c.pc = if n == rd(c, UNWIND_AT) {
            FAKE_UNWINDS.fetch_add(1, Relaxed);
            0xdead_0000 | n << 4
        } else {
            FAKE_RETURNS.fetch_add(1, Relaxed);
            ra as u32
        };
    }

    fn hook_evict_range() {
        hook(
            std::ptr::addr_of_mut!(s12::OVERRIDE_003669F0),
            fake_evict_range,
            prev_cell(fake_evict_range),
        );
    }

    // --- One boundary test per function. -------------------------------------------------------

    /// The chain has nodes or is empty (the node before the array is then read).
    #[test]
    fn pop_spare_node_boundary() {
        boundary!(
            s12::f_00365fe8__generated,
            a_pop_spare_node,
            value,
            64,
            &|c, seed| {
                let mut r = heap_machine(c, seed, 0x0036_5fe8, some_fill(seed));
                if one_in(&mut r, 4) {
                    put(c, HEAP + SPARE, u32::MAX);
                }
            }
        );
    }

    /// Nodes from the middle and the end of the address list, and nodes behind a list head of
    /// either table (the free table's 18th entry is the address list's own head).
    #[test]
    fn remove_node_boundary() {
        boundary!(
            s12::f_00366008__generated,
            a_remove_node,
            void,
            200,
            &|c, seed| {
                let mut r = heap_machine(c, seed, 0x0036_6008, some_fill(seed));
                let all = blocks(c);
                let index = if one_in(&mut r, 4) {
                    all[all.len() - 1].index
                } else {
                    pick(&mut r, &all).index
                };
                // The first block has no node before it.
                if index == all[0].index || one_in(&mut r, 4) {
                    let head = if one_in(&mut r, 2) {
                        TAG_USED as u32 | r.next_u32() % 17
                    } else {
                        TAG_FREE as u32 | r.next_u32() % 18
                    };
                    let n = node_addr(c, index);
                    put(c, n + PREV, head);
                }
                c.g[A1][0] = reg(&mut r, index);
            }
        );
    }

    /// Used and free blocks of every size against empty, short and long lists: in front, in the
    /// middle, behind the last, and equal to one there. Also lists that end in a negative link
    /// other than -1.
    #[test]
    fn link_block_boundary() {
        boundary!(
            s12::f_003660a8__generated,
            a_link_block,
            void,
            600,
            &|c, seed| {
                let mut r = heap_machine(c, seed, LINK, some_fill(seed));
                let block = pick(&mut r, &blocks(c));
                let keep = c.g;
                call(c, UNLINK, port(UNLINK), &[HEAP as u64, block.index as u64]);
                c.g = keep;
                c.pc = LINK;
                let n = node_addr(c, block.index);
                if one_in(&mut r, 3) {
                    put(c, n + WORD, block.word ^ 1);
                } else if one_in(&mut r, 4) {
                    // The address and size of another block: the order of equals shows.
                    let same: Vec<Block> = blocks(c)
                        .into_iter()
                        .filter(|b| b.used() && b.index != block.index)
                        .collect();
                    if !same.is_empty() {
                        let other = pick(&mut r, &same);
                        put(c, n + WORD, other.word);
                        put(c, n + SIZE, other.size);
                    }
                }
                if one_in(&mut r, 2) {
                    let size = match r.next_u32() % 5 {
                        0 => 0x100 * (1 + r.next_u32() % 64),
                        1 => r.next_u32() % 0x8000,
                        2 => 0x40 << (r.next_u32() % 16),
                        3 => 0u32.wrapping_sub(1 + r.next_u32() % 0x8000),
                        _ => pick(&mut r, &blocks(c)).size,
                    };
                    put(c, n + SIZE, size);
                }
                if seed % 8 == 0 {
                    let used = rd(c, n + WORD) & 1 != 0;
                    let size = rd(c, n + SIZE) as i32;
                    let table = if used { USED_LISTS } else { FREE_LISTS };
                    let head = node_at(HEAP + table, size_class(size)).0;
                    let first = rd(c, head + SIZE_NEXT);
                    let end = if (first as i32) >= 0 && one_in(&mut r, 2) {
                        node_addr(c, first)
                    } else {
                        head
                    };
                    put(
                        c,
                        end + SIZE_NEXT,
                        pick(&mut r, &[0x8000_0000, 0xffff_fffe]),
                    );
                }
                c.g[A1][0] = reg(&mut r, block.index);
            }
        );
    }

    /// Blocks at the front (their backward link is a tagged list head), in the middle and at the
    /// end of used and free lists.
    #[test]
    fn unlink_size_list_boundary() {
        boundary!(
            s12::f_00366238__generated,
            a_unlink_size_list,
            void,
            200,
            &|c, seed| {
                let mut r = heap_machine(c, seed, UNLINK, some_fill(seed));
                let block = pick(&mut r, &blocks(c));
                c.g[A1][0] = reg(&mut r, block.index);
            }
        );
    }

    /// An exact fit, an exact fit in the low word only, smaller and odd sizes, with and without a
    /// spare node, and a block that is already in use.
    #[test]
    fn split_block_boundary() {
        boundary!(
            s12::f_003662d0__generated,
            a_split_block,
            void,
            400,
            &|c, seed| {
                let mut r = heap_machine(c, seed, 0x0036_62d0, some_fill(seed));
                let used = one_in(&mut r, 8);
                let block = pick_block(c, &mut r, used).unwrap_or(blocks(c)[0]);
                c.g[A1][0] = reg(&mut r, block.index);
                c.g[A2][0] = match r.next_u32() % 8 {
                    0 | 1 => block.size as u64,
                    2 => 1 << 32 | block.size as u64,
                    3 => (r.next_u32() % block.size) as u64,
                    _ => 0x100 * (1 + r.next_u32() % (block.size / 0x100).max(1)) as u64,
                };
                if one_in(&mut r, 5) {
                    put(c, HEAP + SPARE, u32::MAX);
                }
            }
        );
    }

    /// Blocks between used neighbours, behind a free one, before one, and between two; owners
    /// with a record (either pair of fields), without one, and the -1 of a free block. Free
    /// neighbours carry any flags but the one for "in use".
    #[test]
    fn free_block_boundary() {
        boundary!(
            s12::f_003663d8__generated,
            a_free_block,
            void,
            600,
            &|c, seed| {
                let mut r = heap_machine(c, seed, FREE, some_fill(seed));
                let block = pick_block(c, &mut r, true).unwrap_or(blocks(c)[0]);
                let keep = c.g;
                let n = node_addr(c, block.index);
                for (side, field) in [(1, PREV), (2, NEXT)] {
                    let near = rd(c, n + field);
                    if seed / 8 & side == 0 || (near as i32) < 0 {
                        continue;
                    }
                    let near_node = node_addr(c, near);
                    if rd(c, near_node + WORD) & 1 != 0 {
                        call(c, FREE, port(FREE), &[HEAP as u64, near as u64]);
                    }
                }
                c.g = keep;
                c.pc = FREE;
                // Only the flag for "in use" keeps a neighbour from merging.
                for field in [PREV, NEXT] {
                    let near = rd(c, n + field);
                    if (near as i32) >= 0 {
                        let at = node_addr(c, near) + WORD;
                        let word = rd(c, at);
                        let flags = pick(&mut r, &[0, LOCKED, SECOND_PAIR, FLAGS & !USED]);
                        put(c, at, word | if word & 1 == 0 { flags as u32 } else { 0 });
                    }
                }
                if one_in(&mut r, 2) {
                    let owner = pick(&mut r, &[NO_OWNER as u32, u32::MAX, 0, 3, 11]);
                    put(c, n + OWNER, owner);
                }
                c.g[A1][0] = reg(&mut r, block.index);
            }
        );
    }

    /// Sizes that exist, that nothing holds, of every class and of classes outside the table on
    /// both ends; whole registers with junk above the size never fit, or always do.
    #[test]
    fn find_free_block_boundary() {
        boundary!(
            s12::f_003667f8__generated,
            a_find_free_block,
            value,
            600,
            &|c, seed| {
                let mut r = heap_machine(c, seed, 0x0036_67f8, some_fill(seed));
                let block = pick_block(c, &mut r, false);
                let exact = block.map_or(0x100, |b| b.size);
                c.g[A1][0] = match r.next_u32() % 8 {
                    0 => exact as u64,
                    1 => exact as u64 + 1,
                    2 => (0x100 * (1 + r.next_u32() % 64)) as u64,
                    3 => (0x40u32 << (r.next_u32() % 26)) as u64,
                    4 => pick(&mut r, &[0, 1, u64::MAX, sx(0xffff_ff00)]),
                    5 => 1 << 32 | exact as u64,
                    6 => 0xffff_ffff << 32 | exact as u64,
                    _ => junk_above(&mut r, exact),
                };
            }
        );
    }

    /// Levels on both sides of an owner's last use, kept owners as whole registers and with junk
    /// above, locked blocks, sizes of classes outside the table, and a cost on either side of the
    /// limit.
    #[test]
    fn evict_cheapest_block_boundary() {
        boundary!(
            s12::f_003668f8__generated,
            a_evict_cheapest_block,
            value,
            800,
            &|c, seed| {
                let mut r = heap_machine(c, seed, EVICT_CHEAPEST, some_fill(seed));
                let block = pick_block(c, &mut r, true).unwrap_or(blocks(c)[0]);
                c.g[A1][0] = match r.next_u32() % 8 {
                    0..=2 => block.size as u64,
                    3 => (0x100 * (1 + r.next_u32() % 64)) as u64,
                    4 => (0x100u32 << (r.next_u32() % 18)) as u64,
                    5 => pick(&mut r, &[0, 1, u64::MAX, sx(0xffff_ff00)]),
                    6 => 0xffff_ffff << 32 | block.size as u64,
                    _ => 1 << 32 | block.size as u64,
                };
                for keep in [A2, A3] {
                    c.g[keep][0] = match r.next_u32() % 4 {
                        0 => sx(block.owner),
                        1 => 1 << 32 | block.owner as u64,
                        2 => NO_OWNER as u64,
                        _ => (r.next_u32() % OWNER_COUNT) as u64,
                    };
                }
                let stats = OWNER_STATS.wrapping_add(block.owner.wrapping_mul(STATS_BYTES));
                let last_used = rd(c, stats);
                c.g[T0][0] = match r.next_u32() % 6 {
                    0 => last_used as u64,
                    1 => sx(last_used.wrapping_sub(1)),
                    2 => 1 << 32 | last_used as u64,
                    3 => 0xffff_ffff << 32 | last_used as u64,
                    _ => (r.next_u32() % 100) as u64,
                };
                if one_in(&mut r, 8) {
                    // The one candidate costs about as much as the limit. Only an odd size has
                    // a weight for every cost.
                    for b in blocks(c).into_iter().filter(|b| b.index != block.index) {
                        let at = node_addr(c, b.index) + WORD;
                        put(c, at, b.word | LOCKED as u32);
                    }
                    let size = block.size | 1;
                    let cost = 0x7fff_ffff - r.next_u32() % 6 + r.next_u32() % 2;
                    let n = node_addr(c, block.index);
                    put(c, n + WORD, block.word & !(LOCKED as u32));
                    put(c, n + SIZE, size);
                    put(c, n + OWNER, 3);
                    put(c, OWNER_STATS + STATS_BYTES * 3, 50);
                    let weight = cost.wrapping_mul(inverse(size));
                    put(c, OWNER_STATS + STATS_BYTES * 3 + STATS_WEIGHT, weight);
                    let (size, others) = (size as u64, NO_OWNER as u64);
                    c.g[A1][0] = size;
                    c.g[A2][0] = others;
                    c.g[A3][0] = others;
                    c.g[T0][0] = 0;
                }
            }
        );
    }

    /// The inverse of an odd number modulo 2^32.
    fn inverse(n: u32) -> u32 {
        // Each step doubles the number of right bits; an odd number is its own inverse to 3.
        (0..4).fold(n, |x, _| {
            x.wrapping_mul(2u32.wrapping_sub(n.wrapping_mul(x)))
        })
    }

    /// Allocations that fit, that evict one block, and that evict ranges (faked: it frees one
    /// block, none or all, writes `v0` or leaves it, returns or unwinds on the first or second
    /// call). Sizes below the minimum, odd ones, page-aligned ones and whole registers with junk
    /// above them, which fit nothing until the call unwinds.
    #[test]
    fn alloc_boundary() {
        hook_evict_range();
        boundary!(
            s12::f_00366ce0__generated,
            a_alloc,
            value,
            800,
            &|c, seed| {
                let fill = if seed / 2 % 4 == 0 {
                    Fill::Half
                } else {
                    Fill::Full
                };
                let mut r = heap_machine(c, seed, ALLOC, fill);
                let mut unwind_at = pick(&mut r, &[u32::MAX, u32::MAX, u32::MAX, 0, 1]);
                let size = match r.next_u32() % 6 {
                    0 => pick(&mut r, &[0, 1, 0xff, 0x100, 0x101]),
                    1 => 0x100 * (1 + r.next_u32() % 64),
                    2 => r.next_u32() % 0x8_0000,
                    _ => 0x40 * ((VRAM_BYTES / 16 + r.next_u32() % (VRAM_BYTES / 4)) / 0x40),
                };
                let align = pick(&mut r, &[0, 0, 1, 1 << 32, u64::MAX]);
                c.g[A1][0] = match r.next_u32() % 8 {
                    0 if align != 0 => junk_above(&mut r, size),
                    1 => 0xffff_ffff << 32 | size as u64,
                    2 => {
                        unwind_at = unwind_at.min(1);
                        1 << 32 | size as u64
                    }
                    _ => size as u64,
                };
                c.g[A2][0] = match r.next_u32() % 4 {
                    0 => NO_OWNER as u64,
                    1 => {
                        let owner = r.next_u32() % OWNER_COUNT;
                        junk_above(&mut r, owner)
                    }
                    _ => (r.next_u32() % OWNER_COUNT) as u64,
                };
                c.g[A3][0] = match r.next_u32() % 3 {
                    0 => junk_above(&mut r, 7),
                    _ => (r.next_u32() % OWNER_COUNT) as u64,
                };
                c.g[T0][0] = match r.next_u32() % 4 {
                    0 => junk_above(&mut r, 50),
                    _ => (r.next_u32() % 100) as u64,
                };
                c.g[T1][0] = align;
                put(c, CALLS, 0);
                put(c, UNWIND_AT, unwind_at);
                put(c, FREE_ALL_FROM, r.next_u32() % 4);
                put(c, WRITES_V0, r.next_u32() % 2);
                put(c, GATE, FAKED);
            }
        );
        assert!(FAKE_RETURNS.load(Relaxed) > 0, "no range eviction returned");
        assert!(FAKE_UNWINDS.load(Relaxed) > 0, "no range eviction unwound");
    }

    // --- A long sequence on one heap. ----------------------------------------------------------

    /// What the sequences did.
    #[derive(Default, Debug)]
    struct Seen {
        splits: u32,
        merges: u32,
        evicted_cheapest: u32,
        evicted_ranges: u32,
        aligned: u32,
    }

    /// The memory the heap functions work on.
    fn heap_memory() -> [std::ops::Range<usize>; 4] {
        let range = |start: u32, bytes: u32| start as usize..(start + bytes) as usize;
        [
            range(HEAP, HEAP_BYTES),
            range(NODES_APART, NODE_COUNT * NODE_BYTES),
            range(
                OWNER_TABLE - 4,
                RECORDS - OWNER_TABLE + 4 + RECORD_BYTES * (TABLE_LEN + 1),
            ),
            range(OWNER_STATS - STATS_BYTES, STATS_BYTES * (TABLE_LEN + 1)),
        ]
    }

    /// The generated bodies on one machine, the adapters on the other. Without the oracle
    /// (`vectors::replay()`) there is only the typed machine: what it does (the values the
    /// compared calls return, and the RAM and scratchpad it leaves) goes into [`Pair::outcome`].
    struct Pair {
        old: Option<Box<Cpu>>,
        typed: Box<Cpu>,
        step: u32,
        digest: Digest,
    }

    impl Pair {
        /// Two machines with the same new heap, its node array at `nodes`.
        fn new(seed: u32, nodes: u32) -> (Pair, Rng) {
            let set_up = || {
                let mut c = fresh();
                let mut r = fakes::machine(&mut c, seed, 0x5e33_5e90, 0);
                new_heap(&mut c, &mut r, nodes);
                put(&mut c, CALLS, 0);
                put(&mut c, GATE, COUNTED);
                (c, r)
            };
            let (typed, r) = set_up();
            let old = (!vectors::replay()).then(|| set_up().0);
            let (step, digest) = (0, Digest::default());
            (
                Pair {
                    old,
                    typed,
                    step,
                    digest,
                },
                r,
            )
        }

        /// The machine the steps look at: the old one, or the typed one in a replay.
        fn view(&mut self) -> &mut Cpu {
            match &mut self.old {
                Some(old) => &mut **old,
                None => &mut *self.typed,
            }
        }

        fn both(&mut self, f: impl Fn(&mut Cpu)) {
            if let Some(old) = &mut self.old {
                f(old);
            }
            f(&mut self.typed);
        }

        /// Make the same call on both and compare the heap; returns both `v0`s.
        fn call(
            &mut self,
            entry: u32,
            old: fn(&mut Cpu),
            typed: fn(&mut Cpu),
            args: &[u64],
        ) -> (u64, u64) {
            let typed_v0 = call(&mut self.typed, entry, typed, args);
            let Some(old_cpu) = self.old.as_deref_mut() else {
                return (typed_v0, typed_v0);
            };
            let results = (call(old_cpu, entry, old, args), typed_v0);
            for range in heap_memory() {
                let (a, b) = (
                    &old_cpu.bus.ram[range.clone()],
                    &self.typed.bus.ram[range.clone()],
                );
                if let Some(at) = a.iter().zip(b).position(|(x, y)| x != y) {
                    panic!(
                        "step {}: {entry:#x}({args:x?}) differs at {:#x}",
                        self.step,
                        range.start + at
                    );
                }
            }
            assert!(
                old_cpu.bus.spr == self.typed.bus.spr,
                "step {}: {entry:#x}({args:x?}) scratchpad",
                self.step
            );
            results
        }

        fn call_value(
            &mut self,
            entry: u32,
            old: fn(&mut Cpu),
            typed: fn(&mut Cpu),
            args: &[u64],
        ) -> u64 {
            let (a, b) = self.call(entry, old, typed, args);
            assert_eq!(a, b, "step {}: {entry:#x}({args:x?}) v0", self.step);
            self.digest.u64(b);
            b
        }

        /// The typed machine's outcome so far (the values of the compared calls, the RAM
        /// outside `stack` and the scratchpad), checked against the recorded one.
        fn outcome(&mut self, seed: u32, stack: std::ops::Range<u32>) {
            let mut d = std::mem::take(&mut self.digest);
            d.ram(&self.typed, &[stack]);
            d.spr(&self.typed);
            vectors::check_outcome(seed, &d);
        }
    }

    fn step(p: &mut Pair, r: &mut Rng, seen: &mut Seen) {
        let now = blocks(p.view());
        let used: Vec<Block> = now.iter().copied().filter(Block::used).collect();
        let in_use: u32 = used.iter().map(|b| b.size).sum();
        // Fill up for a while (allocations then have to evict), then drain to a quarter.
        let filling = p.step / 256 % 2 == 0;
        let frees = if filling {
            12
        } else if in_use > VRAM_BYTES / 4 {
            60
        } else {
            0
        };
        let choice = r.next_u32() % 100;
        if choice < 4 {
            // An owner is used again, and its record names blocks again.
            let owner = r.next_u32() % OWNER_COUNT;
            let (level, weight, name) = (r.next_u32() % 100, r.next_u32() % 8, r.next_u32());
            p.both(|c| {
                put(c, OWNER_STATS + STATS_BYTES * owner, level);
                put(c, OWNER_STATS + STATS_BYTES * owner + STATS_WEIGHT, weight);
                for field in RECORD_FIRST_PAIR.into_iter().chain(RECORD_SECOND_PAIR) {
                    // Entry 0 of the records belongs to owner -1.
                    put(
                        c,
                        RECORDS + RECORD_BYTES * (owner + 1) + field,
                        name ^ field,
                    );
                }
            });
        } else if choice < 10 && !used.is_empty() {
            // Unlock a block, or lock one while few are.
            let block = pick(r, &used);
            let locked = used.iter().filter(|b| b.word & 2 != 0).count();
            let flags = if block.word & 2 == 0 && locked < 5 {
                LOCKED
            } else {
                pick(r, &[0, SECOND_PAIR])
            };
            p.both(|c| {
                let n = node_addr(c, block.index);
                put(c, n + WORD, block.word & !6 | flags as u32);
            });
        } else if choice < 10 + frees && !used.is_empty() {
            let block = pick(r, &used);
            p.call(
                FREE,
                s12::f_003663d8__generated,
                a_free_block,
                &[HEAP as u64, block.index as u64],
            );
            seen.merges += (blocks(p.view()).len() < now.len()) as u32;
        } else if choice < 14 + frees && !used.is_empty() {
            let size = pick(r, &used).size;
            let (keep_a, keep_b) = (some_owner(r), some_owner(r));
            let args = [HEAP, size, keep_a, keep_b, r.next_u32() % 100].map(u64::from);
            let evicted = p.call_value(
                EVICT_CHEAPEST,
                s12::f_003668f8__generated,
                a_evict_cheapest_block,
                &args,
            );
            seen.evicted_cheapest += evicted as u32;
        } else {
            let align = one_in(r, 4);
            let (size, owner, keep) = (block_size(r), some_owner(r), some_owner(r));
            let bytes = if align {
                size.next_multiple_of(0x2000)
            } else {
                size
            };
            if !has_room(&now, bytes, [owner, keep]) {
                return;
            }
            let args = [HEAP, size, owner, keep, r.next_u32() % 100, align as u32].map(u64::from);
            let ranges = rd(p.view(), CALLS);
            let index = p.call_value(ALLOC, s12::f_00366ce0__generated, a_alloc, &args);
            let after = blocks(p.view());
            let block = after
                .iter()
                .find(|b| b.index as u64 == index)
                .expect("the new block is in the address list");
            assert!(block.used() && block.size >= bytes && block.owner == owner);
            seen.splits += (after.len() > now.len()) as u32;
            seen.evicted_ranges += rd(p.view(), CALLS) - ranges;
            seen.aligned += align as u32;
        }
    }

    /// Thousands of allocations, frees and evictions on one heap, with the heap, the owner
    /// records and the stats compared after each. `VramHeap_EvictRange` is its port on
    /// both sides. The node array is in the heap, behind it or in the scratchpad.
    #[test]
    fn long_sequence_matches() {
        hook_evict_range();
        let mut seen = Seen::default();
        for seed in 0..seed_count(8) {
            let nodes = [HEAP, NODES_APART, SCRATCHPAD][seed as usize % 3];
            let (mut p, mut r) = Pair::new(seed, nodes);
            for i in 0..3000 {
                p.step = i;
                step(&mut p, &mut r, &mut seen);
            }
            let stack = STACK_TOP - 0x1000..STACK_TOP;
            if let Some(old) = &p.old {
                let differing = ram_diff(old, &p.typed, stack.clone());
                assert!(differing.is_empty(), "seed {seed}: {differing:#?}");
            }
            p.outcome(seed, stack);
        }
        let Seen {
            splits,
            merges,
            evicted_cheapest,
            evicted_ranges,
            aligned,
        } = seen;
        assert!(
            [splits, merges, evicted_cheapest, evicted_ranges, aligned]
                .iter()
                .all(|&n| n > 0),
            "{seen:?}"
        );
    }

    /// Two allocations split a new heap and two frees merge it again, with the nodes in the
    /// scratchpad, where the game has them while it draws.
    #[test]
    fn split_and_merge_in_the_scratchpad() {
        let (mut p, _) = Pair::new(1, SCRATCHPAD);
        let nodes = |p: &mut Pair| p.view().bus.spr[..(NODE_COUNT * NODE_BYTES) as usize].to_vec();
        let mut states = vec![nodes(&mut p)];
        let mut indices = Vec::new();
        for (size, left) in [(0x1100, 2), (0x2300, 3)] {
            let args = [HEAP, size, 3, 7, 50, 0].map(u64::from);
            let index = p.call_value(ALLOC, s12::f_00366ce0__generated, a_alloc, &args);
            indices.push(index);
            assert_eq!(blocks(p.view()).len(), left);
            states.push(nodes(&mut p));
        }
        for (index, left) in indices.into_iter().zip([3, 1]) {
            let args = [HEAP as u64, index];
            p.call(FREE, s12::f_003663d8__generated, a_free_block, &args);
            assert_eq!(blocks(p.view()).len(), left);
            states.push(nodes(&mut p));
        }
        assert!(states.windows(2).all(|pair| pair[0] != pair[1]));
        p.outcome(1, STACK_TOP - 0x1000..STACK_TOP);
    }
}
