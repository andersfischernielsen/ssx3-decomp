//! `worldcache` (world state), native (`docs/plans/single-loop.md`, cluster n30, list
//! `list-n30-world-worldcache-1`): the world block pools, section allocators, the world memory
//! manager, the hull page and section-table objects, and the world cache's hull slots and
//! streamer entry points.
//!
//! The cache and its streamer are typed ([`ssx3_game_base::section_cache`]), and so are the
//! section tables, the memory manager, its section allocators and block arrays
//! ([`ssx3_game_base::world_tables`]): each is adopted where it is constructed or allocated.
//! A block pool is a part of the memory manager, read and changed through its bytes
//! (`read_pool`/`with_pool`). Calls into code that is
//! still register-level stay `gcall` calls by address; same-unit calls are included so the call
//! logs match the generated bodies'. Floats: only the raw `f12` priority word stored by
//! `cWorldCache_RequestHull` and the zero `f12` passed by `cWorldCache_StreamerReset` are
//! touched; `RequestHull` takes the 32-bit patterns as a Rust `u32`.
//!
//! Not reproduced on purpose: cycle charges, event back-edge delivery, guest stack frames and
//! saved registers, stale argument registers for callees that ignore them, and volatile register
//! leftovers. Kernel services: none.

use crate::abi::arg;
use crate::call::Unwound;
use crate::call::gcall;
use crate::guest::Addr;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::guest_struct::GuestField;
use ssx3_ee_rt::{Bus, Cpu, GuestObject};
#[cfg(test)]
use ssx3_game_base::section_cache::HULL_SLOTS;
use ssx3_game_base::section_cache::{
    FILE_SECTION_SIZE, FILE_SECTIONS, HULL_SLOT_SIZE, HullSlot, MAX_HULLS, SectionCache, Streamer,
    cache_mut, hull_slot, hull_slot_address, set_streamer_file, stream_reader, streamer,
    streamer_mut, with_hull_slot,
};

use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::world_tables::{
    BLOCK_BYTES, BlockPool, SectionAllocator, SectionTable, TABLE_KINDS, WorldMemman, adopt_blocks,
    adopt_words, block, read_memman, read_table, reference, reference_address, set_table_word,
    table_word, with_block, with_memman, with_table,
};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const WORLD_CACHE_STREAMER_SET_VIEW: u32 = 0x003a_9658;

// --- Guest data and offsets. -------------------------------------------------------------------

/// `gp`-relative world clock singleton slot (`gp + 0x2a74`), whose `+0x1c` is the frame counter.
const GP_CLOCK: u32 = 0x2a74;
const CLOCK_FRAME: u32 = 0x1c;

/// Table of world block-pool descriptors read by `WorldMemman_ctor` (`D_0044C1E0`).
const MEMMAN_POOL_TABLE: u32 = 0x0044_c1e0;
#[cfg(test)]
const MEMMAN_POOL_ENTRY: u32 = 0x0c;

/// The 16-byte vector copied into both streamer views by `cWorldCache_StreamerReset`.
const STREAMER_VIEW_SOURCE: u32 = 0x004f_f130;

/// The bytes of a [`BlockPool`] (the pools lie one after another at the start of the memory
/// manager, which has the section allocators' slots after them).
const POOL_STRIDE: u32 = 0x14;
#[cfg(test)]
const POOL_COUNT: u32 = 0x04;
#[cfg(test)]
const POOL_FREE_COUNT: u32 = 0x08;
#[cfg(test)]
const POOL_BLOCKS: u32 = 0x0c;
#[cfg(test)]
const POOL_FREE_HEAD: u32 = 0x10;
#[cfg(test)]
const BLOCK_STRIDE: u32 = 0x18;
#[cfg(test)]
const BLOCK_DATA: u32 = 0x00;
#[cfg(test)]
const BLOCK_USED: u32 = 0x10;
#[cfg(test)]
const BLOCK_NEXT: u32 = 0x14;

/// The bytes of a [`SectionAllocator`].
const ALLOC_SIZE: u32 = 0x14;

/// `WorldMemman` fields: three block pools followed by 64 allocator pointers.
const MEMMAN_ALLOCATORS: u32 = 3 * POOL_STRIDE;
const MEMMAN_SLOTS: u32 = 64;

/// `cHullPage` fields.
const HULL_DATA: u32 = 0x00;
const HULL_COUNT: u32 = 0x04;
const HULL_UNKNOWN: u32 = 0x08;
const HULL_BUFFER: u32 = 0x0c;

/// `cHullPage` (`0x10` bytes, tag "cHullPage", one per streamed hull page; the slot's page
/// pointer at `+0x8` of the cache's hull slot is its handle) as typed state
/// (`docs/plans/typed-state.md`): the hull data pointer, the entry capacity (the hull's first
/// `u16`), the number of entries added so far and the guest buffer of 4-byte
/// `{type, section, guid}` entries (`capacity * 4` bytes, read by `FreeHullPage`). The block is
/// the handle; its guest bytes are written by [`GuestObject::store`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct HullPage {
    pub data: u32,
    pub count: u32,
    pub current: u32,
    pub entries: u32,
}

impl GuestObject for HullPage {
    fn load(bus: &mut Bus, addr: u32) -> Self {
        let w = |bus: &mut Bus, o: u32| bus.read32(addr.wrapping_add(o));
        HullPage {
            data: w(bus, HULL_DATA),
            count: w(bus, HULL_COUNT),
            current: w(bus, HULL_UNKNOWN),
            entries: w(bus, HULL_BUFFER),
        }
    }

    fn store(&self, bus: &mut Bus, addr: u32) {
        for (o, v) in [
            (HULL_DATA, self.data),
            (HULL_COUNT, self.count),
            (HULL_UNKNOWN, self.current),
            (HULL_BUFFER, self.entries),
        ] {
            bus.write32(addr.wrapping_add(o), v);
        }
    }
}

impl HullPage {
    /// The address of the next free entry (`current * 4` into the entry buffer, wrapping).
    pub fn next_entry_addr(&self) -> u32 {
        self.current.wrapping_shl(2).wrapping_add(self.entries)
    }

    /// The address of entry `index`.
    pub fn entry_addr(&self, index: u32) -> u32 {
        index.wrapping_shl(2).wrapping_add(self.entries)
    }
}

/// The hull page at `addr`, to change (loaded from its block the first time).
pub fn hull_page(c: &mut Cpu, addr: u32) -> &mut HullPage {
    c.object::<HullPage>(addr)
}

/// The hull page at `addr`, read (a block no typed code has written is read as it is).
pub fn read_hull_page(c: &mut Cpu, addr: u32) -> HullPage {
    c.read_object::<HullPage, _>(addr, |p| *p)
}

/// `cWorldCacheTable` (section table): the bytes the constructor clears (the rows).
const SECTION_TABLE_ROWS: u32 = 0x04;
const SECTION_TABLE_ROW_BYTES: u32 = 0xe0;
#[cfg(test)]
const SECTION_TABLE_POOL: u32 = 0x00;
#[cfg(test)]
const SECTION_TABLE_CLASSES: u32 = 28;

/// Hull slot fields.
const SLOT_STATE: u32 = 0x00;
const SLOT_LOCKED: u32 = 0x04;
const SLOT_PAGE: u32 = 0x08;
const SLOT_PRIORITY: u32 = 0x0c;
const SLOT_TIME: u32 = 0x10;
const SLOT_RELEASE: u32 = 0x14;

/// Raw guest accesses that see the typed objects' words, not the stale bytes of their blocks.
pub(crate) fn peek_lw(c: &mut Cpu, at: u32) -> u64 {
    c.peek_span(at, 4, |c| c.lw(at))
}
pub(crate) fn peek_lh(c: &mut Cpu, at: u32) -> u64 {
    c.peek_span(at, 2, |c| c.lh(at))
}
pub(crate) fn peek_lhu(c: &mut Cpu, at: u32) -> u64 {
    c.peek_span(at, 2, |c| c.lhu(at))
}

/// One word of a hull slot.
#[derive(Clone, Copy)]
pub(crate) enum SlotWord {
    State,
    Pinned,
    Page,
    Priority,
    LastUse,
    ReleaseFrame,
}

impl SlotWord {
    /// Where the word is in its slot: for an index the typed cache has no slot for.
    fn offset(self) -> u32 {
        match self {
            Self::State => SLOT_STATE,
            Self::Pinned => SLOT_LOCKED,
            Self::Page => SLOT_PAGE,
            Self::Priority => SLOT_PRIORITY,
            Self::LastUse => SLOT_TIME,
            Self::ReleaseFrame => SLOT_RELEASE,
        }
    }

    fn get(self, s: &HullSlot) -> u32 {
        match self {
            Self::State => s.state,
            Self::Pinned => s.pinned,
            Self::Page => s.page,
            Self::Priority => s.priority.to_bits(),
            Self::LastUse => s.last_use,
            Self::ReleaseFrame => s.release_frame,
        }
    }

    fn set(self, s: &mut HullSlot, v: u32) {
        match self {
            Self::State => s.state = v,
            Self::Pinned => s.pinned = v,
            Self::Page => s.page = v,
            Self::Priority => s.priority = f32::from_bits(v),
            Self::LastUse => s.last_use = v,
            Self::ReleaseFrame => s.release_frame = v,
        }
    }
}

/// A word of the slot of hull `index`. The numbers come from the game and the original doesn't
/// check them: one the cache has no slot for is read from the words after the cache.
pub(crate) fn slot_get(c: &mut Cpu, cache: u32, index: u32, word: SlotWord) -> u32 {
    if index < MAX_HULLS {
        return word.get(&hull_slot(c, cache, index));
    }
    let at = hull_slot_address(cache, index).wrapping_add(word.offset());
    c.peek_span(at, 4, |c| c.bus.read32(at))
}

/// Write a word of the slot of hull `index`, as [`slot_get`] reads it.
pub(crate) fn slot_set(c: &mut Cpu, cache: u32, index: u32, word: SlotWord, v: u32) {
    if index < MAX_HULLS {
        with_hull_slot(c, cache, index, |s| word.set(s, v));
        return;
    }
    let at = hull_slot_address(cache, index).wrapping_add(word.offset());
    c.lend_span(at, 4, |c| c.sw(at, v as u64));
}

/// The count of the objects to flag, in a section's description in the file.
const SECTION_DESC_COUNT: u32 = 0x22;

/// Section object list/entry layouts used by `FlagSectionObjects`.
#[cfg(test)]
const LIST_ENTRIES: u32 = 0x0c;
const FLAG_BIT: u16 = 0x40;
/// The kind of resource whose references are a section's objects (`+0xc` of the table).
const SECTION_OBJECTS: u32 = 1;

/// Streamer node fields.
const NODE_LEFT: u32 = 0x50;
const NODE_RIGHT: u32 = 0x54;
const NODE_SECTION: u32 = 0x58;
const SECTION_INDEX: u32 = 2;

// --- World block pool. -------------------------------------------------------------------------

/// The pool at `pool` (the first bytes of a [`WorldMemman`], or one of its next two pools),
/// as it is in guest memory now.
fn read_pool(c: &mut Cpu, pool: u32) -> BlockPool {
    c.peek_span(pool, POOL_STRIDE, |c| {
        let bytes = c.bus.read_bytes(pool, POOL_STRIDE as usize);
        <BlockPool as GuestField>::from_le(&bytes)
    })
}

/// Change the pool at `pool`: the memory manager that holds it keeps its typed fields, the
/// pool's bytes are handed over for the change and loaded again.
fn with_pool<R>(c: &mut Cpu, pool: u32, f: impl FnOnce(&mut BlockPool) -> R) -> R {
    c.lend_span(pool, POOL_STRIDE, |c| {
        let bytes = c.bus.read_bytes(pool, POOL_STRIDE as usize);
        let mut p = <BlockPool as GuestField>::from_le(&bytes);
        let r = f(&mut p);
        let mut out = [0u8; POOL_STRIDE as usize];
        GuestField::to_le(&p, &mut out);
        c.bus.write_bytes(pool, &out);
        r
    })
}

/// `void* WorldBlockPool_Init(WorldBlockPool* self, int count, int blockSize)` (0x3a7598):
/// allocate the block array and every block's buffer, then link the blocks into a free list at
/// `+0x10`. Returns the block array pointer (left in `v0`).
pub fn world_block_pool_init(c: &mut Cpu, this: u32, count: u32, block_size: u32) -> R<u32> {
    with_pool(c, this, |p| {
        p.block_size = block_size;
        p.count = count as i32;
        p.free_count = count as i32;
    });

    let bytes = count.wrapping_mul(BLOCK_BYTES);
    let blocks =
        ssx3_game_mem::allocate::call_operator_new_named_a(c, bytes, 0x0049_4dc0, 0x2000_0000, 0)?;
    adopt_blocks(c, blocks);
    with_pool(c, this, |p| p.blocks = blocks);

    if read_pool(c, this).count != 0 {
        let mut i: u64 = 0;
        let mut offset: u32 = 0;
        loop {
            let at = blocks.wrapping_add(offset);
            let size = read_pool(c, this).block_size;
            with_block(c, at, |b| {
                b.in_use = 0;
                b.size = size;
                b.used = 0;
                b.padding = 0;
            });
            let data = ssx3_game_mem::allocate::call_operator_new_named_a(
                c,
                size,
                0x0049_4dd8,
                0x2500_0000,
                0,
            )?;

            let last = sx((read_pool(c, this).count as u32).wrapping_sub(1));
            let next = if i < last {
                blocks.wrapping_add(offset.wrapping_add(BLOCK_BYTES))
            } else {
                0
            };
            with_block(c, at, |b| {
                b.data = data;
                b.next = next;
            });

            i = sx((i as u32).wrapping_add(1));
            offset = offset.wrapping_add(BLOCK_BYTES);
            if i >= sx(read_pool(c, this).count as u32) {
                break;
            }
        }
    }

    let array = read_pool(c, this).blocks;
    with_pool(c, this, |p| p.free_head = array);
    Ok(array)
}

/// `void WorldBlockPool_dtor(WorldBlockPool* self, int flags)` (0x3a76c0): free each block's
/// buffer, the block array, and (when `flags & 1`) the pool itself.
pub fn world_block_pool_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<u32> {
    if read_pool(c, this).count != 0 {
        let mut i: u64 = 0;
        let mut offset: u32 = 0;
        loop {
            let blocks = read_pool(c, this).blocks;
            let data = block(c, blocks.wrapping_add(offset)).data;
            if data != 0 {
                let _ = ssx3_game_mem::delete::call_ea_mem_free_a(c, data)?;
            }
            i = sx((i as u32).wrapping_add(1));
            if i >= sx(read_pool(c, this).count as u32) {
                break;
            }
            offset = offset.wrapping_add(BLOCK_BYTES);
        }
    }

    let array = read_pool(c, this).blocks;
    if array != 0 {
        let _ = ssx3_game_mem::delete::call_ea_mem_free_a(c, array)?;
    }
    let flag = flags & 1;
    if flag == 0 {
        return Ok(flag);
    }
    ssx3_game_mem::delete::call_builtin_delete_a(c, this)
}

/// `void* WorldBlockPool_AllocBlock(WorldBlockPool* self)` (0x3a7768): pop a block from the
/// free list, decrement the free count, mark it used, and return it.
pub fn world_block_pool_alloc_block(c: &mut Cpu, this: u32) -> R<u32> {
    let pool = read_pool(c, this);
    let head = pool.free_head;
    let next = block(c, head).next;
    with_pool(c, this, |p| {
        p.free_count = pool.free_count.wrapping_sub(1);
        p.free_head = next;
    });
    with_block(c, head, |b| b.in_use = 1);
    Ok(head)
}

/// `void WorldBlockPool_FreeBlock(WorldBlockPool* self, void* block)` (0x3a7790): push a block
/// onto the free list, bump the free count, and return the new count.
pub fn world_block_pool_free_block(c: &mut Cpu, this: u32, block: u32) -> R<u32> {
    with_block(c, block, |b| b.in_use = 0);
    let old_head = read_pool(c, this).free_head;
    with_block(c, block, |b| b.next = old_head);
    let count = with_pool(c, this, |p| {
        p.free_head = block;
        p.free_count = p.free_count.wrapping_add(1);
        p.free_count
    });
    Ok(count as u32)
}

// --- Section allocator. ------------------------------------------------------------------------

/// `SectionAllocator* SectionAllocator_ctor(SectionAllocator* self, void* begin, void* end)`
/// (0x3a77b0): store the pool and the tag and clear the chain; return the whole incoming `self`
/// register.
pub fn section_allocator_ctor(c: &mut Cpu, this_full: u64, begin: u32, end: u32) -> R<u64> {
    let this = this_full as u32;
    let a = c.object::<SectionAllocator>(this);
    a.tag = end;
    a.pool = begin;
    a.block_count = 0;
    a.head = 0;
    a.current = 0;
    Ok(this_full)
}

/// `void SectionAllocator_dtor(SectionAllocator* self, int flags)` (0x3a77d0): free all blocks
/// and, for `flags & 1`, delete the allocator.
pub fn section_allocator_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<u32> {
    // `FreeAll` walks the chain through the allocator's own bytes.
    let base = c.lend_span(this, ALLOC_SIZE, |c| {
        crate::worldcache_3::call_section_allocator_free_all(c, this)
    })?;
    if flags & 1 == 0 {
        return Ok(base);
    }
    ssx3_game_mem::delete::call_builtin_delete_a(c, this)
}

// --- World memory manager. ---------------------------------------------------------------------

/// The allocator in slot `index` of the memory manager at `memman`, or the guest word where
/// the slot would be for an index past the 64 slots.
fn allocator_slot(c: &mut Cpu, memman: u32, index: u32) -> u32 {
    if index < MEMMAN_SLOTS {
        return read_memman(c, memman, |m| m.allocators[index as usize]);
    }
    let at = memman
        .wrapping_add(MEMMAN_ALLOCATORS)
        .wrapping_add(index.wrapping_mul(4));
    c.peek_span(at, 4, |c| c.bus.read32(at))
}

/// Set the allocator in slot `index` of the memory manager at `memman`, as [`allocator_slot`]
/// finds it.
fn set_allocator_slot(c: &mut Cpu, memman: u32, index: u32, value: u32) {
    if index < MEMMAN_SLOTS {
        with_memman(c, memman, |m| m.allocators[index as usize] = value);
    } else {
        let at = memman
            .wrapping_add(MEMMAN_ALLOCATORS)
            .wrapping_add(index.wrapping_mul(4));
        c.lend_span(at, 4, |c| c.bus.write32(at, value));
    }
}

/// `void* WorldMemman_ctor(WorldMemman* self)` (0x3a7a20): initialise the three block pools
/// from `D_0044C1E0`, clear the 64 allocator slots, and return the whole incoming `self`.
pub fn world_memman_ctor(c: &mut Cpu, this_full: u64) -> R<u64> {
    let this = this_full as u32;
    let table = MEMMAN_POOL_TABLE;

    let a1 = c.lw(table.wrapping_add(4)) as u32;
    let a2 = c.lw(table.wrapping_add(8)) as u32;
    let _ = call_world_block_pool_init(c, this, a1, a2)?;

    let a1 = c.lw(table.wrapping_add(0x10)) as u32;
    let a2 = c.lw(table.wrapping_add(0x14)) as u32;
    let _ = call_world_block_pool_init(c, this.wrapping_add(POOL_STRIDE), a1, a2)?;

    let a1 = c.lw(table.wrapping_add(0x1c)) as u32;
    let a2 = c.lw(table.wrapping_add(0x20)) as u32;
    let _ = call_world_block_pool_init(c, this.wrapping_add(2 * POOL_STRIDE), a1, a2)?;

    // The pools are set up (through their bytes); the manager is typed from here on.
    c.object::<WorldMemman>(this).allocators = [0; MEMMAN_SLOTS as usize];
    Ok(this_full)
}

/// `void WorldMemman_dtor(WorldMemman* self, int flags)` (0x3a7aa8): destroy the three block
/// pools and (when `flags & 1`) delete the manager.
pub fn world_memman_dtor(c: &mut Cpu, self_full: u64, flags: u32) -> R<u32> {
    if self_full != 0 {
        let this = self_full as u32;
        let start = sx(this.wrapping_add(MEMMAN_ALLOCATORS));
        if self_full != start {
            let mut cur = (start as u32).wrapping_sub(POOL_STRIDE);
            loop {
                let _ = call_world_block_pool_dtor(c, cur, 0)?;
                let more = self_full != sx(cur);
                cur = sx(cur.wrapping_sub(POOL_STRIDE)) as u32;
                if !more {
                    break;
                }
            }
        }
    }
    let flag = flags & 1;
    if flag == 0 {
        return Ok(0);
    }
    ssx3_game_mem::delete::call_builtin_delete_a(c, self_full as u32)
}

/// `void WorldMemman_CreateSectionAllocator(self, int index, int section)` (0x3a7b18):
/// allocate an allocator, construct it, and store it in the slot array at `+0x3c + index*4`.
pub fn worldmemman_create_section_allocator(
    c: &mut Cpu,
    this: u32,
    index: u32,
    section: u32,
) -> R<u32> {
    let ptr = ssx3_game_mem::allocate::call_ea_mem_alloc_named_a(
        c,
        ALLOC_SIZE,
        0x0049_4de8,
        0x2000_0000,
        0,
    )?;
    let begin = this.wrapping_add(section.wrapping_mul(POOL_STRIDE));
    let alloc = call_section_allocator_ctor(c, ptr, begin, index)?;
    set_allocator_slot(c, this, index, alloc);
    Ok(alloc)
}

/// `void WorldMemman_FreeSectionAllocator(self, int index)` (0x3a7b98): destroy and clear the
/// allocator in slot `index`, if present.
pub fn world_memman_free_section_allocator(c: &mut Cpu, this: u32, index: u32) -> R<()> {
    let ptr = allocator_slot(c, this, index);
    if ptr == 0 {
        set_allocator_slot(c, this, index, 0);
    } else {
        let _ = call_section_allocator_dtor(c, ptr, 3)?;
        set_allocator_slot(c, this, index, 0);
    }
    Ok(())
}

// --- Hull page and section table. --------------------------------------------------------------

/// `cHullPage* cHullPage_ctor(cHullPage* self, u16* data)` (0x3a7bd8): record the data pointer,
/// its first u16 count, allocate the count*4 buffer, and return the whole incoming `self`.
pub fn c_hull_page_ctor(c: &mut Cpu, this_full: u64, data: u32) -> R<u64> {
    let this = this_full as u32;
    let count = c.lhu(data) as u32;
    let page = hull_page(c, this);
    page.data = data;
    page.current = 0;
    page.count = count;
    let buffer = ssx3_game_mem::allocate::call_operator_new_named_a(
        c,
        count.wrapping_mul(4),
        0x0049_4e00,
        0x2000_0000,
        0,
    )?;
    hull_page(c, this).entries = buffer as u32;
    // The entries are written typed (`append_page_entry`) and read by `FreeHullPage`.
    adopt_words(c, buffer as u32);
    Ok(this_full)
}

/// `void cHullPage_dtor(cHullPage* self, int flags)` (0x3a7c30): clear the count, free the
/// buffer, and (when `flags & 1`) delete the page.
pub fn c_hull_page_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<u32> {
    let page = hull_page(c, this);
    page.count = 0;
    let buffer = page.entries;
    if buffer != 0 {
        let _ = ssx3_game_mem::delete::call_ea_mem_free_a(c, buffer)?;
    }
    let flag = flags & 1;
    if flag == 0 {
        return Ok(flag);
    }
    c.release_object(this);
    ssx3_game_mem::delete::call_builtin_delete_a(c, this)
}

/// `SectionTable* SectionTable_ctor(SectionTable* self, void* sizes)` (0x3a7c88): read the 28
/// signed 16-bit class counts, allocate and zero the pool, then lay out each non-empty class's
/// pointer. Returns the whole incoming `self`.
pub fn section_table_ctor(c: &mut Cpu, this_full: u64, sizes: u32) -> R<u64> {
    let this = this_full as u32;
    c.object::<SectionTable>(this);
    with_table(c, this, |t| t.counts = sizes);
    // `memset` clears the rows through their bytes.
    let _ = c.lend_span(
        this.wrapping_add(SECTION_TABLE_ROWS),
        SECTION_TABLE_ROW_BYTES,
        |c| {
            ssx3_game_libc::mem::call_memset(
                c,
                this.wrapping_add(SECTION_TABLE_ROWS),
                0,
                SECTION_TABLE_ROW_BYTES,
            )
        },
    )?;

    let mut total: u32 = 0;
    for i in 0..TABLE_KINDS {
        let count = c.lh(sizes.wrapping_add(i.wrapping_mul(2))) as u32;
        with_table(c, this, |t| t.rows[i as usize].count = count as i32);
        total = total.wrapping_add(count);
    }

    let size = total.wrapping_mul(4);
    let pool = ssx3_game_mem::allocate::call_operator_new_named_a(c, size, 0x0049_4e18, 0, 0)?;
    with_table(c, this, |t| t.storage = pool);
    // The storage is cleared through its bytes, then adopted (a typed array takes no raw write).
    let _ = ssx3_game_libc::mem::call_memset(c, pool, 0, size)?;
    adopt_words(c, pool);

    let mut offset: u32 = 0;
    with_table(c, this, |t| {
        for row in &mut t.rows {
            if row.count != 0 {
                row.references = pool.wrapping_add(offset.wrapping_mul(4));
                offset = offset.wrapping_add(row.count as u32);
            }
        }
    });
    Ok(this_full)
}

/// `void SectionTable_dtor(SectionTable* self, int flags)` (0x3a7d80): free the pool and
/// (when `flags & 1`) delete the table.
pub fn section_table_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<u32> {
    let pool = read_table(c, this, |t| t.storage);
    if pool != 0 {
        let _ = ssx3_game_mem::delete::call_ea_mem_free_a(c, pool)?;
    }
    let flag = flags & 1;
    if flag == 0 {
        return Ok(flag);
    }
    ssx3_game_mem::delete::call_builtin_delete_a(c, this)
}

// --- World cache lifetime. ---------------------------------------------------------------------

/// `void cWorldCache_dtor(cWorldCache* self, int flags)` (0x3a7e38): free the cache data, the
/// stream manager and the streamer, then optionally delete the cache.
pub fn world_cache_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<u32> {
    let _ = crate::worldcache_3::call_world_cache_free(c, this)?;
    let _ = crate::streamman::call_c_stream_man_dtor(c, stream_reader(this), 2)?;
    let last = call_c_world_cache_streamer_dtor(c, streamer(this), 2)?;
    if flags & 1 == 0 {
        return Ok(last);
    }
    ssx3_game_mem::delete::call_builtin_delete_a(c, this)
}

/// `void cWorldCache_Reset(cWorldCache* self)` (0x3a7f90): free the cache and clear its resolver,
/// its file and its hull count.
pub fn c_world_cache_reset(c: &mut Cpu, this: u32) -> R<u32> {
    let last = crate::worldcache_3::call_world_cache_free(c, this)?;
    let cache = cache_mut(c, this);
    cache.resolver = 0;
    cache.file = 0;
    cache.hull_count = 0;
    Ok(last)
}

/// `void cWorldCache_CreateSectionTable(cWorldCache* self, int index, int section)`
/// (0x3a81a8): create the section allocator, allocate a section table and store it in
/// `sections[index]`.
pub fn c_world_cache_create_section_table(
    c: &mut Cpu,
    this: u32,
    index: u32,
    section: u32,
) -> R<u32> {
    let memman = c.read_object::<SectionCache, _>(this, |s| s.memory_manager);
    let _ = call_worldmemman_create_section_allocator(c, memman, index, section)?;
    let sections = c.read_object::<SectionCache, _>(this, |s| s.section_tables);
    let slot = sections.wrapping_add(index.wrapping_mul(4));
    let obj = ssx3_game_mem::allocate::call_ea_mem_alloc_named_a(c, 0xe8, 0x0049_4e60, 0, 0)?;
    let file = c.read_object::<SectionCache, _>(this, |s| s.file);
    let table = c.lw(file.wrapping_add(FILE_SECTIONS)) as u32;
    let entry = table
        .wrapping_add(index.wrapping_mul(FILE_SECTION_SIZE))
        .wrapping_add(0x20);
    let created = call_section_table_ctor(c, obj, entry)?;
    set_table_word(c, slot, created);
    Ok(created)
}

// --- Hull slots. -------------------------------------------------------------------------------

/// `void cWorldCache_InitHullSlots(cWorldCache* self)` (0x3a82c8): fetch the hull count from the
/// streamer and clear that many hull slots.
pub fn c_world_cache_init_hull_slots(c: &mut Cpu, this: u32) -> R<u32> {
    let count = crate::worldview::call_c_world_cache_streamer_get_hull_count(c, streamer(this))?;
    cache_mut(c, this).hull_count = count;
    for i in 0..count {
        for word in [
            SlotWord::State,
            SlotWord::Pinned,
            SlotWord::Page,
            SlotWord::Priority,
            SlotWord::LastUse,
            SlotWord::ReleaseFrame,
        ] {
            slot_set(c, this, i, word, 0);
        }
    }
    Ok(0)
}

/// `void cWorldCache_RequestHull(cWorldCache* self, int index)` (0x3a8448): stamp the slot with
/// the clock frame, priority and lock clear, and advance its state (free 0 -> 1, 4 -> 3).
pub fn c_world_cache_request_hull(
    c: &mut Cpu,
    this: u32,
    index: u32,
    priority_bits: u32,
) -> R<u32> {
    let gp = c.g[GP][0] as u32;
    let clock = peek_lw(c, gp.wrapping_add(GP_CLOCK)) as u32;
    let stamp = peek_lw(c, clock.wrapping_add(CLOCK_FRAME)) as u32;
    slot_set(c, this, index, SlotWord::LastUse, stamp);
    slot_set(c, this, index, SlotWord::Priority, priority_bits);
    slot_set(c, this, index, SlotWord::Pinned, 0);
    let state = slot_get(c, this, index, SlotWord::State) as i32 as i64;
    if state < 4 {
        if state <= 0 && state == 0 {
            slot_set(c, this, index, SlotWord::State, 1);
        }
        Ok(1)
    } else {
        if state == 4 {
            slot_set(c, this, index, SlotWord::State, 3);
        }
        Ok(3)
    }
}

/// `void cWorldCache_ExpireHull(cWorldCache* self, int index)` (0x3a84c8): clear the slot lock
/// and set its time stamp to the clock frame minus the cache expiry.
pub fn c_world_cache_expire_hull(c: &mut Cpu, this: u32, index: u32) -> R<u32> {
    let gp = c.g[GP][0] as u32;
    let clock = peek_lw(c, gp.wrapping_add(GP_CLOCK)) as u32;
    slot_set(c, this, index, SlotWord::Pinned, 0);
    let now = peek_lw(c, clock.wrapping_add(CLOCK_FRAME)) as u32;
    let lifetime = c.read_object::<SectionCache, _>(this, |s| s.hull_lifetime);
    let diff = now.wrapping_sub(lifetime);
    slot_set(c, this, index, SlotWord::LastUse, diff);
    Ok(diff)
}

/// `void cWorldCache_SetHullPinned(cWorldCache* self, int index, int pinned)` (0x3a84f8):
/// store the pinned word in the slot lock field; returns the 0x18 constant left in `v0`.
pub fn c_world_cache_set_hull_pinned(c: &mut Cpu, this: u32, index: u32, pinned: u32) -> R<u32> {
    slot_set(c, this, index, SlotWord::Pinned, pinned);
    Ok(0x18)
}

/// `void cWorldCache_FreeHullPage(cWorldCache* self, int page)` (0x3a8528): release every
/// resource of the slot's hull page, destroy the page, and clear the slot's page/state words.
pub fn cworldcache_free_hull_page(c: &mut Cpu, this: u32, page: u32) -> R<u32> {
    let page_ptr = slot_get(c, this, page, SlotWord::Page);
    let count = read_hull_page(c, page_ptr).current;
    let mut idx = count.wrapping_sub(1);
    if (idx as i32) >= 0 {
        loop {
            let entry = read_hull_page(c, page_ptr).entry_addr(idx);
            // `{type: u8, key: u8, guid: u16}`: the resource id is the key and the guid.
            let word = table_word(c, entry);
            let b0 = word & 0xff;
            let id = word >> 8;
            idx = idx.wrapping_sub(1);
            let _ = crate::worldcache_2::call_cworld_cache_release_resource(c, this, b0, id)?;
            if (idx as i32) < 0 {
                break;
            }
        }
    }

    let base = this.wrapping_add(page.wrapping_mul(HULL_SLOT_SIZE));
    let page_ptr = slot_get(c, this, page, SlotWord::Page) as i32 as i64 as u64;
    if page_ptr != 0 {
        let _ = call_c_hull_page_dtor(c, page_ptr as u32, 3)?;
    }
    slot_set(c, this, page, SlotWord::Page, 0);
    slot_set(c, this, page, SlotWord::State, 0);
    Ok(base)
}

/// `int cWorldCache_IsHullResident(cWorldCache* self, int index)` (0x3a8618): true when the
/// slot state is 3.
pub fn c_world_cache_is_hull_resident(c: &mut Cpu, this: u32, index: u32) -> R<u32> {
    let state = slot_get(c, this, index, SlotWord::State) as i32 as i64 as u64;
    Ok(((state ^ 3) < 1) as u32)
}

/// `int cWorldCache_IsHullFree(cWorldCache* self, int index)` (0x3a8638): true when the slot
/// state is 0.
pub fn c_world_cache_is_hull_free(c: &mut Cpu, this: u32, index: u32) -> R<u32> {
    let state = slot_get(c, this, index, SlotWord::State) as i32 as i64 as u64;
    Ok((state < 1) as u32)
}

/// `void cWorldCache_SetHullResident(cWorldCache* self, int index)` (0x3a8650): set the slot
/// state to 3; returns the 0x18 constant left in `v0`.
pub fn c_world_cache_set_hull_resident(c: &mut Cpu, this: u32, index: u32) -> R<u32> {
    slot_set(c, this, index, SlotWord::State, 3);
    Ok(0x18)
}

// --- Section flags and streamer. ---------------------------------------------------------------

/// `void cWorldCache_FlagSectionObjects(cWorldCache* self, int section)` (0x3a8f10): OR the
/// `0x40` flag into every section object's `+0xa` word.
pub fn c_world_cache_flag_section_objects(c: &mut Cpu, this: u32, section: u32) -> R<u32> {
    let (file, lists) = c.read_object::<SectionCache, _>(this, |s| (s.file, s.section_tables));
    let table_base = c.lw(file.wrapping_add(FILE_SECTIONS)) as u32;
    let entry = table_base.wrapping_add(section.wrapping_mul(FILE_SECTION_SIZE));
    let count = c.lh(entry.wrapping_add(SECTION_DESC_COUNT));
    let list = table_word(c, lists.wrapping_add(section.wrapping_mul(4)));
    if count == 0 {
        return Ok(entry);
    }
    let mut i: u64 = 0;
    let mut last: u32;
    loop {
        let target = reference_address(reference(c, list, SECTION_OBJECTS, i as u32));
        let value = (c.lhu(target.wrapping_add(0xa)) as u32) | (FLAG_BIT as u32);
        i = i.wrapping_add(1);
        let more = i < count;
        c.sh(target.wrapping_add(0xa), value as u64);
        last = value;
        if !more {
            break;
        }
    }
    Ok(last)
}

/// `void cWorldCache_StreamerDtor(cWorldCache_Streamer* self, int flags)` (0x3a8fb8):
/// forward to the streamer destructor stub and optionally delete the streamer.
pub fn c_world_cache_streamer_dtor(c: &mut Cpu, this: u32, flags: u32) -> R<()> {
    let _ = crate::worldcache_3::call_cworld_cache_streamer_dtor_stub(c)?;
    if flags & 1 != 0 {
        let _ = ssx3_game_mem::delete::call_builtin_delete_a(c, this)?;
    }
    Ok(())
}

/// `void cWorldCache_StreamerReset(cWorldCache_Streamer* self)` (0x3a9188): clear the streamer
/// state and its slot arrays, copy the view vector, and reset both view objects.
pub fn cworldcache_streamer_reset(c: &mut Cpu, this: u32) -> R<u32> {
    let source = Addr(STREAMER_VIEW_SOURCE).read_vec4(c).to_f32s();
    let s = streamer_mut(c, this);
    s.cache = 0;
    s.sections = 0;
    s.nodes = 0;
    s.hulls = 0;
    s.bounds_min = source;
    s.bounds_max = source;
    for state in &mut s.section_states {
        state.state = 0;
        state.priority = 0.0;
    }
    set_streamer_file(c, this, 0);

    for i in 0..2u32 {
        streamer_mut(c, this).views[i as usize].in_use = 0;
        c.f[12] = 0;
        let _ = gcall(
            c,
            WORLD_CACHE_STREAMER_SET_VIEW,
            [this, i, STREAMER_VIEW_SOURCE],
        )?;
    }

    let s = streamer_mut(c, this);
    s.active_sections = 0;
    s.loaded_sections = 0;
    Ok(0)
}

/// `void cWorldCache_StreamerReleaseNodeHulls(cWorldCache_Streamer* self, Node* node)` (0x3a9558):
/// recursively expire the node's section hull and release its left and right subtrees.
pub fn c_world_cache_streamer_release_node_hulls(c: &mut Cpu, this: u32, node: u32) -> R<u32> {
    let mut last: u32 = 0;
    let section = c.lw(node.wrapping_add(NODE_SECTION)) as u32;
    if section != 0 {
        let index = c.lhu(section.wrapping_add(SECTION_INDEX)) as u32;
        let cache = c.read_object::<Streamer, _>(this, |s| s.cache);
        last = call_c_world_cache_expire_hull(c, cache, index)?;
    }
    let left = c.lw(node.wrapping_add(NODE_LEFT)) as u32;
    if left != 0 {
        last = call_c_world_cache_streamer_release_node_hulls(c, this, left)?;
    }
    let right = c.lw(node.wrapping_add(NODE_RIGHT)) as u32;
    if right != 0 {
        last = call_c_world_cache_streamer_release_node_hulls(c, this, right)?;
    }
    Ok(last)
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u32(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        c.g[V0][0] = sx(v);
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

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_world_block_pool_init(c: &mut Cpu) {
    adapt(c, e_world_block_pool_init)
}

fn e_world_block_pool_init(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(world_block_pool_init(c, a.w(0), a.w(1), a.w(2))?))
}

fn a_world_block_pool_dtor(c: &mut Cpu) {
    adapt(c, e_world_block_pool_dtor)
}

fn e_world_block_pool_dtor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(world_block_pool_dtor(c, a.w(0), a.w(1))?))
}

fn a_world_block_pool_alloc_block(c: &mut Cpu) {
    adapt(c, e_world_block_pool_alloc_block)
}

fn e_world_block_pool_alloc_block(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(world_block_pool_alloc_block(c, a.w(0))?))
}

fn a_world_block_pool_free_block(c: &mut Cpu) {
    adapt(c, e_world_block_pool_free_block)
}

fn e_world_block_pool_free_block(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(world_block_pool_free_block(c, a.w(0), a.w(1))?))
}

fn a_section_allocator_ctor(c: &mut Cpu) {
    adapt(c, e_section_allocator_ctor)
}

fn e_section_allocator_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(section_allocator_ctor(c, a.d(0), a.w(1), a.w(2))?))
}

fn a_section_allocator_dtor(c: &mut Cpu) {
    adapt(c, e_section_allocator_dtor)
}

fn e_section_allocator_dtor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(section_allocator_dtor(c, a.w(0), a.w(1))?))
}

fn a_world_memman_ctor(c: &mut Cpu) {
    adapt(c, e_world_memman_ctor)
}

fn e_world_memman_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(world_memman_ctor(c, a.d(0))?))
}

fn a_world_memman_dtor(c: &mut Cpu) {
    adapt(c, e_world_memman_dtor)
}

fn e_world_memman_dtor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(world_memman_dtor(c, a.d(0), a.w(1))?))
}

fn a_worldmemman_create_section_allocator(c: &mut Cpu) {
    adapt(c, e_worldmemman_create_section_allocator)
}

fn e_worldmemman_create_section_allocator(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(worldmemman_create_section_allocator(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
    )?))
}

fn a_world_memman_free_section_allocator(c: &mut Cpu) {
    adapt(c, e_world_memman_free_section_allocator)
}

fn e_world_memman_free_section_allocator(c: &mut Cpu, a: &Args) -> Done {
    world_memman_free_section_allocator(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_c_hull_page_ctor(c: &mut Cpu) {
    adapt(c, e_c_hull_page_ctor)
}

fn e_c_hull_page_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(c_hull_page_ctor(c, a.d(0), a.w(1))?))
}

fn a_c_hull_page_dtor(c: &mut Cpu) {
    adapt(c, e_c_hull_page_dtor)
}

fn e_c_hull_page_dtor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(c_hull_page_dtor(c, a.w(0), a.w(1))?))
}

fn a_section_table_ctor(c: &mut Cpu) {
    adapt(c, e_section_table_ctor)
}

fn e_section_table_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(section_table_ctor(c, a.d(0), a.w(1))?))
}

fn a_section_table_dtor(c: &mut Cpu) {
    adapt(c, e_section_table_dtor)
}

fn e_section_table_dtor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(section_table_dtor(c, a.w(0), a.w(1))?))
}

fn a_world_cache_dtor(c: &mut Cpu) {
    adapt(c, e_world_cache_dtor)
}

fn e_world_cache_dtor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(world_cache_dtor(c, a.w(0), a.w(1))?))
}

fn a_c_world_cache_reset(c: &mut Cpu) {
    adapt(c, e_c_world_cache_reset)
}

fn e_c_world_cache_reset(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(c_world_cache_reset(c, a.w(0))?))
}

fn a_c_world_cache_create_section_table(c: &mut Cpu) {
    adapt(c, e_c_world_cache_create_section_table)
}

fn e_c_world_cache_create_section_table(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(c_world_cache_create_section_table(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
    )?))
}

fn a_c_world_cache_init_hull_slots(c: &mut Cpu) {
    adapt(c, e_c_world_cache_init_hull_slots)
}

fn e_c_world_cache_init_hull_slots(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(c_world_cache_init_hull_slots(c, a.w(0))?))
}

fn a_c_world_cache_request_hull(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let priority = c.f[12];
    let r = c_world_cache_request_hull(c, arg(c, 0), arg(c, 1), priority);
    done_u32(c, ra, r);
}

fn a_c_world_cache_expire_hull(c: &mut Cpu) {
    adapt(c, e_c_world_cache_expire_hull)
}

fn e_c_world_cache_expire_hull(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(c_world_cache_expire_hull(c, a.w(0), a.w(1))?))
}

fn a_c_world_cache_set_hull_pinned(c: &mut Cpu) {
    adapt(c, e_c_world_cache_set_hull_pinned)
}

fn e_c_world_cache_set_hull_pinned(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(c_world_cache_set_hull_pinned(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
    )?))
}

fn a_cworldcache_free_hull_page(c: &mut Cpu) {
    adapt(c, e_cworldcache_free_hull_page)
}

fn e_cworldcache_free_hull_page(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(cworldcache_free_hull_page(c, a.w(0), a.w(1))?))
}

fn a_c_world_cache_is_hull_resident(c: &mut Cpu) {
    adapt(c, e_c_world_cache_is_hull_resident)
}

fn e_c_world_cache_is_hull_resident(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(c_world_cache_is_hull_resident(
        c,
        a.w(0),
        a.w(1),
    )?))
}

fn a_c_world_cache_is_hull_free(c: &mut Cpu) {
    adapt(c, e_c_world_cache_is_hull_free)
}

fn e_c_world_cache_is_hull_free(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(c_world_cache_is_hull_free(c, a.w(0), a.w(1))?))
}

fn a_c_world_cache_set_hull_resident(c: &mut Cpu) {
    adapt(c, e_c_world_cache_set_hull_resident)
}

fn e_c_world_cache_set_hull_resident(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(c_world_cache_set_hull_resident(
        c,
        a.w(0),
        a.w(1),
    )?))
}

fn a_c_world_cache_flag_section_objects(c: &mut Cpu) {
    adapt(c, e_c_world_cache_flag_section_objects)
}

fn e_c_world_cache_flag_section_objects(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(c_world_cache_flag_section_objects(
        c,
        a.w(0),
        a.w(1),
    )?))
}

fn a_c_world_cache_streamer_dtor(c: &mut Cpu) {
    adapt(c, e_c_world_cache_streamer_dtor)
}

fn e_c_world_cache_streamer_dtor(c: &mut Cpu, a: &Args) -> Done {
    c_world_cache_streamer_dtor(c, a.w(0), a.w(1))?;
    Ok(Out::VOID)
}

fn a_cworldcache_streamer_reset(c: &mut Cpu) {
    adapt(c, e_cworldcache_streamer_reset)
}

fn e_cworldcache_streamer_reset(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(cworldcache_streamer_reset(c, a.w(0))?))
}

fn a_c_world_cache_streamer_release_node_hulls(c: &mut Cpu) {
    adapt(c, e_c_world_cache_streamer_release_node_hulls)
}

fn e_c_world_cache_streamer_release_node_hulls(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(c_world_cache_streamer_release_node_hulls(
        c,
        a.w(0),
        a.w(1),
    )?))
}

/// The replacements of this unit: (address, adapter, name).
/// cWorldCache_IsHullResident called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_c_world_cache_is_hull_resident(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003a8618;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_c_world_cache_is_hull_resident)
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
        let ra = c.g[RA][0];
        let r = c_world_cache_is_hull_resident(c, x0, x1);
        done_u32(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// WorldBlockPool_Init called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_world_block_pool_init(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003a7598;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_world_block_pool_init)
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
        let ra = c.g[RA][0];
        let r = world_block_pool_init(c, x0, x1, x2);
        done_u32(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// WorldBlockPool_dtor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_world_block_pool_dtor(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003a76c0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_world_block_pool_dtor)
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
        let ra = c.g[RA][0];
        let r = world_block_pool_dtor(c, x0, x1);
        done_u32(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// WorldBlockPool_FreeBlock called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_world_block_pool_free_block(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003a7790;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_world_block_pool_free_block)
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
        let ra = c.g[RA][0];
        let r = world_block_pool_free_block(c, x0, x1);
        done_u32(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SectionAllocator_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_section_allocator_ctor(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003a77b0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_section_allocator_ctor)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [ssx3_ee_rt::cpu::sx(x0), x1 as u64, x2 as u64, 0, 0, 0, 0, 0],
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
        let ra = c.g[RA][0];
        let r = section_allocator_ctor(c, ssx3_ee_rt::cpu::sx(x0), x1, x2);
        done_u64(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SectionAllocator_dtor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_section_allocator_dtor(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003a77d0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_section_allocator_dtor)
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
        let ra = c.g[RA][0];
        let r = section_allocator_dtor(c, x0, x1);
        done_u32(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// WorldMemman_dtor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_world_memman_dtor(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003a7aa8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_world_memman_dtor)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [ssx3_ee_rt::cpu::sx(x0), x1 as u64, 0, 0, 0, 0, 0, 0],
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
        let ra = c.g[RA][0];
        let r = world_memman_dtor(c, ssx3_ee_rt::cpu::sx(x0), x1);
        done_u32(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// cHullPage_dtor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_c_hull_page_dtor(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003a7c30;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_c_hull_page_dtor)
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
        let ra = c.g[RA][0];
        let r = c_hull_page_dtor(c, x0, x1);
        done_u32(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SectionTable_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_section_table_ctor(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003a7c88;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_section_table_ctor)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [ssx3_ee_rt::cpu::sx(x0), x1 as u64, 0, 0, 0, 0, 0, 0],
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
        let ra = c.g[RA][0];
        let r = section_table_ctor(c, ssx3_ee_rt::cpu::sx(x0), x1);
        done_u64(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SectionTable_dtor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_section_table_dtor(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003a7d80;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_section_table_dtor)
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
        let ra = c.g[RA][0];
        let r = section_table_dtor(c, x0, x1);
        done_u32(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// cWorldCache_ExpireHull called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_c_world_cache_expire_hull(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003a84c8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_c_world_cache_expire_hull)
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
        let ra = c.g[RA][0];
        let r = c_world_cache_expire_hull(c, x0, x1);
        done_u32(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// cWorldCache_FreeHullPage called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_cworldcache_free_hull_page(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003a8528;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_cworldcache_free_hull_page)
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
        let ra = c.g[RA][0];
        let r = cworldcache_free_hull_page(c, x0, x1);
        done_u32(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// cWorldCache_StreamerDtor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_c_world_cache_streamer_dtor(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003a8fb8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_c_world_cache_streamer_dtor)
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
        let ra = c.g[RA][0];
        let r = c_world_cache_streamer_dtor(c, x0, x1);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// cWorldCache_StreamerReleaseNodeHulls called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_c_world_cache_streamer_release_node_hulls(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003a9558;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_c_world_cache_streamer_release_node_hulls)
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
        let ra = c.g[RA][0];
        let r = c_world_cache_streamer_release_node_hulls(c, x0, x1);
        done_u32(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// WorldMemman_CreateSectionAllocator called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_worldmemman_create_section_allocator(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003a7b18;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_worldmemman_create_section_allocator)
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
        let ra = c.g[RA][0];
        let r = worldmemman_create_section_allocator(c, x0, x1, x2);
        done_u32(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x003a_7598, a_world_block_pool_init, "WorldBlockPool_Init"),
    (0x003a_76c0, a_world_block_pool_dtor, "WorldBlockPool_dtor"),
    (
        0x003a_7768,
        a_world_block_pool_alloc_block,
        "WorldBlockPool_AllocBlock",
    ),
    (
        0x003a_7790,
        a_world_block_pool_free_block,
        "WorldBlockPool_FreeBlock",
    ),
    (
        0x003a_77b0,
        a_section_allocator_ctor,
        "SectionAllocator_ctor",
    ),
    (
        0x003a_77d0,
        a_section_allocator_dtor,
        "SectionAllocator_dtor",
    ),
    (0x003a_7a20, a_world_memman_ctor, "WorldMemman_ctor"),
    (0x003a_7aa8, a_world_memman_dtor, "WorldMemman_dtor"),
    (
        0x003a_7b18,
        a_worldmemman_create_section_allocator,
        "WorldMemman_CreateSectionAllocator",
    ),
    (
        0x003a_7b98,
        a_world_memman_free_section_allocator,
        "WorldMemman_FreeSectionAllocator",
    ),
    (0x003a_7bd8, a_c_hull_page_ctor, "cHullPage_ctor"),
    (0x003a_7c30, a_c_hull_page_dtor, "cHullPage_dtor"),
    (0x003a_7c88, a_section_table_ctor, "SectionTable_ctor"),
    (0x003a_7d80, a_section_table_dtor, "SectionTable_dtor"),
    (0x003a_7e38, a_world_cache_dtor, "cWorldCache_dtor"),
    (0x003a_7f90, a_c_world_cache_reset, "cWorldCache_Reset"),
    (
        0x003a_81a8,
        a_c_world_cache_create_section_table,
        "cWorldCache_CreateSectionTable",
    ),
    (
        0x003a_82c8,
        a_c_world_cache_init_hull_slots,
        "cWorldCache_InitHullSlots",
    ),
    (
        0x003a_8448,
        a_c_world_cache_request_hull,
        "cWorldCache_RequestHull",
    ),
    (
        0x003a_84c8,
        a_c_world_cache_expire_hull,
        "cWorldCache_ExpireHull",
    ),
    (
        0x003a_84f8,
        a_c_world_cache_set_hull_pinned,
        "cWorldCache_SetHullPinned",
    ),
    (
        0x003a_8528,
        a_cworldcache_free_hull_page,
        "cWorldCache_FreeHullPage",
    ),
    (
        0x003a_8618,
        a_c_world_cache_is_hull_resident,
        "cWorldCache_IsHullResident",
    ),
    (
        0x003a_8638,
        a_c_world_cache_is_hull_free,
        "cWorldCache_IsHullFree",
    ),
    (
        0x003a_8650,
        a_c_world_cache_set_hull_resident,
        "cWorldCache_SetHullResident",
    ),
    (
        0x003a_8f10,
        a_c_world_cache_flag_section_objects,
        "cWorldCache_FlagSectionObjects",
    ),
    (
        0x003a_8fb8,
        a_c_world_cache_streamer_dtor,
        "cWorldCache_StreamerDtor",
    ),
    (
        0x003a_9188,
        a_cworldcache_streamer_reset,
        "cWorldCache_StreamerReset",
    ),
    (
        0x003a_9558,
        a_c_world_cache_streamer_release_node_hulls,
        "cWorldCache_StreamerReleaseNodeHulls",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::maybe_stale;

    // `cWorldCache` fields.
    const WC_WORLD: u32 = 0x00;
    const WC_LISTS: u32 = 0x08;
    const WC_MEMMAN: u32 = 0x0c;
    const WC_EXPIRY: u32 = 0x1bf0;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};
    use ssx3_ee_rt::cpu::sx;

    const GATE: u32 = DATA + 0x42e0;
    const MAGIC: u32 = 0x5e30_0003;

    const BASE: u32 = DATA + 0x174_0000;
    const RESULT: u32 = BASE + 0x0000;
    const CFG: u32 = BASE + 0x0040;
    const ALLOC_NEXT: u32 = BASE + 0x0100;
    const OBJ: u32 = BASE + 0x1000;
    const AUX: u32 = BASE + 0x8000;
    const BUF: u32 = BASE + 0x8000 + 0x8000;
    const ALLOC_STEP: u32 = 0x1000;

    const CFG_WORLD_CACHE_FREE: u32 = 0x00;
    const CFG_STREAM_MAN_DTOR: u32 = 0x04;
    const CFG_STREAMER_DTOR: u32 = 0x08;
    const CFG_DELETE: u32 = 0x0c;
    const CFG_EA_MEM_FREE: u32 = 0x10;
    const CFG_WORLD_BLOCK_POOL_INIT: u32 = 0x14;
    const CFG_WORLD_BLOCK_POOL_DTOR: u32 = 0x18;
    const CFG_SECTION_ALLOCATOR_CTOR: u32 = 0x1c;
    const CFG_SECTION_ALLOCATOR_DTOR: u32 = 0x20;
    const CFG_SECTION_ALLOCATOR_FREE_ALL: u32 = 0x24;
    const CFG_WORLD_MEMMAN_CREATE: u32 = 0x28;
    const CFG_HULL_PAGE_DTOR: u32 = 0x2c;
    const CFG_SECTION_TABLE_CTOR: u32 = 0x30;
    const CFG_RELEASE_RESOURCE: u32 = 0x34;
    const CFG_GET_HULL_COUNT: u32 = 0x38;
    const CFG_SET_VIEW: u32 = 0x3c;
    const CFG_EXPIRE_HULL: u32 = 0x40;
    const CFG_RELEASE_NODE_HULLS: u32 = 0x44;

    const ENTRY_INIT: u32 = 0x003a_7598;
    const ENTRY_DTOR: u32 = 0x003a_76c0;
    const ENTRY_ALLOC_BLOCK: u32 = 0x003a_7768;
    const ENTRY_FREE_BLOCK: u32 = 0x003a_7790;
    const ENTRY_ALLOC_CTOR: u32 = 0x003a_77b0;
    const ENTRY_ALLOC_DTOR: u32 = 0x003a_77d0;
    const ENTRY_MEMMAN_CTOR: u32 = 0x003a_7a20;
    const ENTRY_MEMMAN_DTOR: u32 = 0x003a_7aa8;
    const ENTRY_CREATE_ALLOC: u32 = 0x003a_7b18;
    const ENTRY_FREE_ALLOC: u32 = 0x003a_7b98;
    const ENTRY_HULL_CTOR: u32 = 0x003a_7bd8;
    const ENTRY_HULL_DTOR: u32 = 0x003a_7c30;
    const ENTRY_TABLE_CTOR: u32 = 0x003a_7c88;
    const ENTRY_TABLE_DTOR: u32 = 0x003a_7d80;
    const ENTRY_CACHE_DTOR: u32 = 0x003a_7e38;
    const ENTRY_RESET: u32 = 0x003a_7f90;
    const ENTRY_CREATE_TABLE: u32 = 0x003a_81a8;
    const ENTRY_INIT_SLOTS: u32 = 0x003a_82c8;
    const ENTRY_REQUEST_HULL: u32 = 0x003a_8448;
    const ENTRY_EXPIRE_HULL: u32 = 0x003a_84c8;
    const ENTRY_SET_PINNED: u32 = 0x003a_84f8;
    const ENTRY_FREE_PAGE: u32 = 0x003a_8528;
    const ENTRY_IS_RESIDENT: u32 = 0x003a_8618;
    const ENTRY_IS_FREE: u32 = 0x003a_8638;
    const ENTRY_SET_RESIDENT: u32 = 0x003a_8650;
    const ENTRY_FLAG_SECTION: u32 = 0x003a_8f10;
    const ENTRY_STREAMER_DTOR: u32 = 0x003a_8fb8;
    const ENTRY_STREAMER_RESET: u32 = 0x003a_9188;
    const ENTRY_RELEASE_NODE: u32 = 0x003a_9558;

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
    fn armed(c: &mut Cpu) -> bool {
        c.bus.read32(GATE) == MAGIC
    }
    fn cfg(c: &mut Cpu, off: u32) -> u32 {
        c.bus.read32(CFG + off)
    }
    fn bump(c: &mut Cpu) -> u32 {
        let p = c.bus.read32(ALLOC_NEXT);
        c.bus.write32(ALLOC_NEXT, p.wrapping_add(ALLOC_STEP));
        p
    }
    fn ret_cfg(c: &mut Cpu, off: u32) {
        let v = cfg(c, off);
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    fn fake_operator_new_named(c: &mut Cpu) {
        if !armed(c) {
            return fall_back(c);
        }
        let p = bump(c);
        c.g[V0][0] = sx(p);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_ea_mem_alloc_named(c: &mut Cpu) {
        if !armed(c) {
            return fall_back(c);
        }
        let p = bump(c);
        c.g[V0][0] = sx(p);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_delete(c: &mut Cpu) {
        if !armed(c) {
            return fall_back(c);
        }
        ret_cfg(c, CFG_DELETE);
    }

    fn fake_ea_mem_free(c: &mut Cpu) {
        if !armed(c) {
            return fall_back(c);
        }
        ret_cfg(c, CFG_EA_MEM_FREE);
    }

    fn fake_memset(c: &mut Cpu) {
        if !armed(c) {
            return fall_back(c);
        }
        let dst = c.g[A0][0] as u32;
        let len = c.g[A2][0] as u32;
        let mut i = 0u32;
        while i < len {
            c.bus.write8(dst.wrapping_add(i), 0);
            i = i.wrapping_add(1);
        }
        c.g[V0][0] = sx(dst);
        c.pc = c.g[RA][0] as u32;
    }

    macro_rules! fake_simple {
        ($name:ident, $cfg:expr, $gen:path) => {
            fn $name(c: &mut Cpu) {
                if !armed(c) {
                    return fall_back(c);
                }
                ret_cfg(c, $cfg);
            }
        };
    }

    fake_simple!(
        fake_world_block_pool_init,
        CFG_WORLD_BLOCK_POOL_INIT,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    fake_simple!(
        fake_world_block_pool_dtor,
        CFG_WORLD_BLOCK_POOL_DTOR,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    fake_simple!(
        fake_section_allocator_ctor,
        CFG_SECTION_ALLOCATOR_CTOR,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    fake_simple!(
        fake_section_allocator_dtor,
        CFG_SECTION_ALLOCATOR_DTOR,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    fake_simple!(
        fake_section_allocator_free_all,
        CFG_SECTION_ALLOCATOR_FREE_ALL,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    fake_simple!(
        fake_world_memman_create_section_allocator,
        CFG_WORLD_MEMMAN_CREATE,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    fake_simple!(
        fake_hull_page_dtor,
        CFG_HULL_PAGE_DTOR,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    fake_simple!(
        fake_section_table_ctor,
        CFG_SECTION_TABLE_CTOR,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    fake_simple!(
        fake_world_cache_free,
        CFG_WORLD_CACHE_FREE,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    fake_simple!(
        fake_stream_man_dtor,
        CFG_STREAM_MAN_DTOR,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    fake_simple!(
        fake_world_cache_release_resource,
        CFG_RELEASE_RESOURCE,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    fake_simple!(
        fake_world_cache_streamer_dtor,
        CFG_STREAMER_DTOR,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    fake_simple!(
        fake_world_cache_streamer_get_hull_count,
        CFG_GET_HULL_COUNT,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    fake_simple!(
        fake_world_cache_streamer_set_view,
        CFG_SET_VIEW,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    fake_simple!(
        fake_world_cache_expire_hull,
        CFG_EXPIRE_HULL,
        ssx3_game_base::difftest::fakes::deleted_body
    );
    fake_simple!(
        fake_world_cache_streamer_release_node_hulls,
        CFG_RELEASE_NODE_HULLS,
        ssx3_game_base::difftest::fakes::deleted_body
    );

    fn arm(c: &mut Cpu) {
        hook(0x0031_7e30, fake_operator_new_named);
        hook(0x0031_7d70, fake_ea_mem_alloc_named);
        hook(0x0031_7e50, fake_delete);
        hook(0x0031_7e98, fake_ea_mem_free);
        hook(0x0041_6210, fake_memset);
        hook(0x003a_7598, fake_world_block_pool_init);
        hook(0x003a_76c0, fake_world_block_pool_dtor);
        hook(0x003a_77b0, fake_section_allocator_ctor);
        hook(0x003a_77d0, fake_section_allocator_dtor);
        hook(0x003a_7818, fake_section_allocator_free_all);
        hook(0x003a_7b18, fake_world_memman_create_section_allocator);
        hook(0x003a_7c30, fake_hull_page_dtor);
        hook(0x003a_7c88, fake_section_table_ctor);
        hook(0x003a_7e98, fake_world_cache_free);
        hook(0x003a_6e20, fake_stream_man_dtor);
        hook(0x003a_8e20, fake_world_cache_release_resource);
        hook(0x003a_8fb8, fake_world_cache_streamer_dtor);
        hook(0x003a_9ab0, fake_world_cache_streamer_get_hull_count);
        hook(0x003a_9658, fake_world_cache_streamer_set_view);
        hook(0x003a_84c8, fake_world_cache_expire_hull);
        hook(0x003a_9558, fake_world_cache_streamer_release_node_hulls);
        c.bus.write32(GATE, MAGIC);
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        put64(c, RESULT, 0);
        put32(c, ALLOC_NEXT, BUF);
        for i in 0..32u32 {
            put32(c, CFG + 4 * i, 0);
        }
        arm(c);
        r
    }

    macro_rules! pair {
        ($new:ident, $adm:ident) => {
            fn $new(c: &mut Cpu) {
                $adm(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
        };
    }

    // --- 1. WorldBlockPool_Init. ----------------------------------------------------------------
    // Branches: count 0 (skips the block loop; still allocates a zero-sized array) and 1..3 (block
    // loop with intermediate next links and final null link); the block size field is distinct
    // from the fixed 0x18 array stride. All branches reached.

    pair!(new_init, a_world_block_pool_init);

    #[test]
    fn world_block_pool_init_boundary() {
        fakes::boundary(new_init, 16, &|c, seed| {
            let _r = prepare(c, seed, ENTRY_INIT);
            let count = (seed % 4) as u32;
            let size = 0x20 + (seed % 3) * 8;
            c.g[A0][0] = sx(OBJ);
            c.g[A1][0] = count as u64;
            c.g[A2][0] = size as u64;
        });
    }

    // --- 2. WorldBlockPool_dtor. -----------------------------------------------------------------
    // Branches: count 0 (empty loop), count 1..3, array null vs present, block data null vs
    // nonnull, flags bit 0 set vs clear. All branches reached.

    pair!(new_dtor, a_world_block_pool_dtor);

    #[test]
    fn world_block_pool_dtor_boundary() {
        fakes::boundary(new_dtor, 24, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_DTOR);
            put32(c, CFG + CFG_EA_MEM_FREE, 0x1111);
            put32(c, CFG + CFG_DELETE, 0x2222);
            let array = AUX;
            fill(c, &mut r, OBJ, 0x20 / 4);
            fill(c, &mut r, array, 0x60 / 4);
            let (count, array_ptr) = if seed % 8 == 0 {
                (0u32, 0u32)
            } else {
                (1 + (seed % 3) as u32, array)
            };
            put32(c, OBJ + POOL_COUNT, count);
            put32(c, OBJ + POOL_BLOCKS, array_ptr);
            for i in 0..3u32 {
                let block = array + i * BLOCK_STRIDE;
                let data = if (seed / 3 + i as u32) % 2 == 0 {
                    0
                } else {
                    BUF + i * 0x100
                };
                put32(c, block + BLOCK_DATA, data);
            }
            c.g[A0][0] = sx(OBJ);
            c.g[A1][0] = (seed % 2) as u64;
        });
    }

    // --- 3. WorldBlockPool_AllocBlock. -----------------------------------------------------------
    // Leaf (no calls; boundary_mapped with the kernel map and no skip). Branches: none; exercises
    // free-list pop, next head update, count decrement and used flag. All paths reached.

    pair!(new_alloc_block, a_world_block_pool_alloc_block);

    #[test]
    fn world_block_pool_alloc_block_boundary() {
        fakes::boundary_mapped(
            new_alloc_block,
            16,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_ALLOC_BLOCK);
                let pool = OBJ;
                let block = AUX;
                fill(c, &mut r, pool, 0x20 / 4);
                fill(c, &mut r, block, 0x20 / 4);
                put32(c, pool + POOL_FREE_HEAD, block);
                put32(c, pool + POOL_FREE_COUNT, r.next_u32());
                put32(c, block + BLOCK_NEXT, r.next_u32());
                put32(c, block + BLOCK_USED, r.next_u32());
                c.g[A0][0] = sx(pool);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- 4. WorldBlockPool_FreeBlock. ------------------------------------------------------------
    // Leaf (no calls; boundary_mapped with the kernel map and no skip). Branches: none; exercises
    // push onto the free list, count increment and the store-before-read order (including aliased
    // pool/block seeds where the block clear zeroes the pool head first). All paths reached.

    pair!(new_free_block, a_world_block_pool_free_block);

    #[test]
    fn world_block_pool_free_block_boundary() {
        fakes::boundary_mapped(
            new_free_block,
            16,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_FREE_BLOCK);
                let (pool, block) = if seed % 4 == 0 {
                    (OBJ, OBJ)
                } else {
                    (OBJ, AUX)
                };
                fill(c, &mut r, OBJ, 0x40 / 4);
                put32(c, pool + POOL_FREE_HEAD, r.next_u32());
                put32(c, pool + POOL_FREE_COUNT, r.next_u32());
                put32(c, block + BLOCK_USED, r.next_u32());
                c.g[A0][0] = sx(pool);
                c.g[A1][0] = sx(block);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- 5. SectionAllocator_ctor. ---------------------------------------------------------------
    // Leaf (no calls; boundary_mapped with the kernel map and no skip). Branches: none; whole
    // incoming self is returned unchanged (high-word seeds included), begin/end are stored low.

    pair!(new_alloc_ctor, a_section_allocator_ctor);

    #[test]
    fn section_allocator_ctor_boundary() {
        fakes::boundary_mapped(
            new_alloc_ctor,
            16,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_ALLOC_CTOR);
                fill(c, &mut r, OBJ, 0x20 / 4);
                c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- 6. SectionAllocator_dtor. ---------------------------------------------------------------
    // Branches: flags bit 0 clear (only FreeAll, returned v0 kept) and set (also delete, returned
    // v0 is delete's); flags forwarded to FreeAll. All branches reached.

    pair!(new_alloc_dtor, a_section_allocator_dtor);

    #[test]
    fn section_allocator_dtor_boundary() {
        fakes::boundary(new_alloc_dtor, 16, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_ALLOC_DTOR);
            put32(c, CFG + CFG_SECTION_ALLOCATOR_FREE_ALL, 0x3333);
            put32(c, CFG + CFG_DELETE, 0x4444);
            c.g[A0][0] = sx(OBJ);
            c.g[A1][0] = high_bits(&mut r, seed) | (seed % 2) as u64;
        });
    }

    // --- 7. WorldMemman_ctor. --------------------------------------------------------------------
    // Branches: the three block-pool initialiser calls with the table's size/count pairs and the
    // fixed 64-word clear; all seeds take every path. Whole incoming self returned.

    pair!(new_memman_ctor, a_world_memman_ctor);

    #[test]
    fn world_memman_ctor_boundary() {
        fakes::boundary(new_memman_ctor, 16, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_MEMMAN_CTOR);
            for i in 0..3u32 {
                put32(
                    c,
                    MEMMAN_POOL_TABLE + i * MEMMAN_POOL_ENTRY + 4,
                    0x10 + i * 0x10,
                );
                put32(
                    c,
                    MEMMAN_POOL_TABLE + i * MEMMAN_POOL_ENTRY + 8,
                    r.next_u32() % 4,
                );
            }
            fill(c, &mut r, OBJ, 0x140 / 4);
            c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
        });
    }

    // --- 8. WorldMemman_dtor. --------------------------------------------------------------------
    // Branches: self null (skips pools), self present (three pool destructions), flags bit 0
    // clear vs set (delete). The single-pool wrap branch `self == self+0x3c` is unreachable for
    // 32-bit addresses; all reached branches listed above.

    pair!(new_memman_dtor, a_world_memman_dtor);

    #[test]
    fn world_memman_dtor_boundary() {
        fakes::boundary(new_memman_dtor, 16, &|c, seed| {
            let _r = prepare(c, seed, ENTRY_MEMMAN_DTOR);
            put32(c, CFG + CFG_WORLD_BLOCK_POOL_DTOR, 0x6666);
            put32(c, CFG + CFG_DELETE, 0x5555);
            let self_ptr = if seed % 4 == 0 { 0 } else { OBJ };
            c.g[A0][0] = self_ptr as u64;
            c.g[A1][0] = (seed % 2) as u64;
        });
    }

    // --- 9. WorldMemman_CreateSectionAllocator. --------------------------------------------------
    // Branches: none; allocation, ctor call with (ptr, self+section*0x14, index), slot store and
    // returned ctor value. All paths reached.

    pair!(new_create_alloc, a_worldmemman_create_section_allocator);

    #[test]
    fn worldmemman_create_section_allocator_boundary() {
        fakes::boundary(new_create_alloc, 12, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_CREATE_ALLOC);
            put32(c, CFG + CFG_SECTION_ALLOCATOR_CTOR, 0x1122_3344);
            fill(c, &mut r, OBJ, 0x100 / 4);
            let index = (seed % 4) as u32;
            let section = ((seed / 4) % 3) as u32;
            c.g[A0][0] = sx(OBJ);
            c.g[A1][0] = index as u64;
            c.g[A2][0] = section as u64;
        });
    }

    // --- 10. WorldMemman_FreeSectionAllocator. ---------------------------------------------------
    // Branches: target slot null (writes 0, no call, v0 untouched) and nonnull (dtor with a1=3,
    // then clears slot). Both branches reached.

    pair!(new_free_alloc, a_world_memman_free_section_allocator);

    #[test]
    fn world_memman_free_section_allocator_boundary() {
        fakes::boundary(new_free_alloc, 24, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_FREE_ALLOC);
            put32(c, CFG + CFG_SECTION_ALLOCATOR_DTOR, 0x2222);
            fill(c, &mut r, OBJ, 0x100 / 4);
            let index = (seed % 4) as u32;
            let slot = OBJ + MEMMAN_ALLOCATORS + index * 4;
            let ptr = if seed % 3 == 0 {
                0
            } else {
                AUX + 0x100 * index
            };
            put32(c, slot, ptr);
            c.g[A0][0] = sx(OBJ);
            c.g[A1][0] = index as u64;
        });
    }

    #[test]
    fn hull_page_view_round_trips() {
        let mut c = Cpu::detached();
        let addr = 0x20_0000;
        for k in 0..4u32 {
            c.bus.write32(addr + 4 * k, 0x1111_0001 * (k + 1));
        }
        let p = HullPage::load(&mut c.bus, addr);
        assert_eq!(
            p,
            HullPage {
                data: 0x1111_0001,
                count: 0x2222_0002,
                current: 0x3333_0003,
                entries: 0x4444_0004
            }
        );
        for k in 0..4u32 {
            c.bus.write32(addr + 4 * k, 0);
        }
        p.store(&mut c.bus, addr);
        for k in 0..4u32 {
            assert_eq!(c.bus.read32(addr + 4 * k), 0x1111_0001 * (k + 1));
        }
        assert_eq!(
            p.next_entry_addr(),
            0x4444_0004 + 0x3333_0003u32.wrapping_mul(4)
        );
        assert_eq!(p.entry_addr(2), 0x4444_0004 + 8);
        assert_eq!(p.entry_addr(u32::MAX), 0x4444_0004u32.wrapping_sub(4));
    }

    // --- 11. cHullPage_ctor. ---------------------------------------------------------------------
    // Branches: none; count values 0, 1, 0x81 and random, allocation size count*4, whole incoming
    // self returned. All paths reached.

    pair!(new_hull_ctor, a_c_hull_page_ctor);

    #[test]
    fn c_hull_page_ctor_boundary() {
        fakes::boundary(new_hull_ctor, 16, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_HULL_CTOR);
            fill(c, &mut r, OBJ, 0x20 / 4);
            let n = match seed % 4 {
                0 => 0u16,
                1 => 1,
                2 => 0x81,
                _ => (r.next_u32() & 0x1fff) as u16,
            };
            put16(c, AUX, n);
            c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
            c.g[A1][0] = sx(AUX);
        });
    }

    // --- 12. cHullPage_dtor. ---------------------------------------------------------------------
    // Branches: buffer null vs nonnull (free call), flags bit 0 clear vs set (delete). All
    // branches reached.

    pair!(new_hull_dtor, a_c_hull_page_dtor);

    #[test]
    fn c_hull_page_dtor_boundary() {
        fakes::boundary(new_hull_dtor, 16, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_HULL_DTOR);
            put32(c, CFG + CFG_EA_MEM_FREE, 0x1111);
            put32(c, CFG + CFG_DELETE, 0x2222);
            fill(c, &mut r, OBJ, 0x20 / 4);
            put32(c, OBJ + HULL_BUFFER, if seed % 2 == 0 { 0 } else { AUX });
            c.g[A0][0] = sx(OBJ);
            c.g[A1][0] = ((seed / 2) % 2) as u64;
        });
    }

    // --- 13. SectionTable_ctor. ------------------------------------------------------------------
    // Branches: the 28-class count loop and pool layout loop, including empty classes (zero ptr
    // left by memset) and non-empty classes, plus an all-zero count table (size 0). All branches
    // reached.

    pair!(new_table_ctor, a_section_table_ctor);

    #[test]
    fn section_table_ctor_boundary() {
        fakes::boundary(new_table_ctor, 16, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_TABLE_CTOR);
            fill(c, &mut r, OBJ, 0x100 / 4);
            fill(c, &mut r, BUF, 0x200 / 4);
            let all_zero = seed % 8 == 0;
            for i in 0..SECTION_TABLE_CLASSES {
                let n = if all_zero || (seed + i) % 5 == 0 {
                    0u16
                } else {
                    (1 + (r.next_u32() % 3)) as u16
                };
                put16(c, AUX + 2 * i, n);
            }
            c.g[A0][0] = high_bits(&mut r, seed) | OBJ as u64;
            c.g[A1][0] = sx(AUX);
        });
    }

    // --- 14. SectionTable_dtor. ------------------------------------------------------------------
    // Branches: pool null vs present (free call), flags bit 0 clear vs set (delete). All branches
    // reached.

    pair!(new_table_dtor, a_section_table_dtor);

    #[test]
    fn section_table_dtor_boundary() {
        fakes::boundary(new_table_dtor, 16, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_TABLE_DTOR);
            put32(c, CFG + CFG_EA_MEM_FREE, 0x1111);
            put32(c, CFG + CFG_DELETE, 0x2222);
            fill(c, &mut r, OBJ, 0x20 / 4);
            put32(
                c,
                OBJ + SECTION_TABLE_POOL,
                if seed % 2 == 0 { 0 } else { AUX },
            );
            c.g[A0][0] = sx(OBJ);
            c.g[A1][0] = ((seed / 2) % 2) as u64;
        });
    }

    // --- 15. cWorldCache_dtor. -------------------------------------------------------------------
    // Branches: flags bit 0 clear (keeps streamer dtor's v0) vs set (delete's v0), with the
    // three sub-destructor calls made with their adjusted pointers. Both branches reached.

    pair!(new_cache_dtor, a_world_cache_dtor);

    #[test]
    fn world_cache_dtor_boundary() {
        fakes::boundary(new_cache_dtor, 16, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_CACHE_DTOR);
            put32(c, CFG + CFG_WORLD_CACHE_FREE, 0x3333);
            put32(c, CFG + CFG_STREAM_MAN_DTOR, 0x4444);
            put32(c, CFG + CFG_STREAMER_DTOR, 0x5555);
            put32(c, CFG + CFG_DELETE, 0x6666);
            fill(c, &mut r, OBJ, 0x400 / 4);
            c.g[A0][0] = sx(OBJ);
            c.g[A1][0] = (seed % 2) as u64;
            maybe_stale::<SectionCache>(c, &mut r, OBJ);
        });
    }

    // --- 16. cWorldCache_Reset. ------------------------------------------------------------------
    // Branches: none; calls Free, then clears the page pointer, world pointer and slot count.
    // All paths reached.

    pair!(new_reset, a_c_world_cache_reset);

    #[test]
    fn c_world_cache_reset_boundary() {
        fakes::boundary(new_reset, 8, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_RESET);
            put32(c, CFG + CFG_WORLD_CACHE_FREE, 0x1234);
            fill(c, &mut r, OBJ, 0x400 / 4);
            c.g[A0][0] = sx(OBJ);
            maybe_stale::<SectionCache>(c, &mut r, OBJ);
        });
    }

    // --- 17. cWorldCache_CreateSectionTable. -----------------------------------------------------
    // Branches: none; forwards (memman, index, section), stores the section table at
    // sections[index], and returns the constructor's value. All paths reached.

    pair!(new_create_table, a_c_world_cache_create_section_table);

    #[test]
    fn c_world_cache_create_section_table_boundary() {
        fakes::boundary(new_create_table, 12, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_CREATE_TABLE);
            put32(c, CFG + CFG_WORLD_MEMMAN_CREATE, 0x7777);
            put32(c, CFG + CFG_SECTION_TABLE_CTOR, 0x1234_5678);
            let world = BASE + 0x4000;
            let sections = BASE + 0x5000;
            let memman = BASE + 0x6000;
            let table = BASE + 0x10000;
            fill(c, &mut r, OBJ, 0x40 / 4);
            fill(c, &mut r, world, 0x40 / 4);
            fill(c, &mut r, sections, 0x40 / 4);
            put32(c, OBJ + WC_WORLD, world);
            put32(c, OBJ + WC_LISTS, sections);
            put32(c, OBJ + WC_MEMMAN, memman);
            put32(c, world + 0x14, table);
            let index = (seed % 4) as u32;
            let section = ((seed / 4) % 3) as u32;
            c.g[A0][0] = sx(OBJ);
            c.g[A1][0] = index as u64;
            c.g[A2][0] = section as u64;
            maybe_stale::<SectionCache>(c, &mut r, OBJ);
        });
    }

    // --- 18. cWorldCache_InitHullSlots. ----------------------------------------------------------
    // Branches: hull count 0 (skips the slot loop) and 1..3 (clears that many slots). Both
    // branches reached.

    pair!(new_init_slots, a_c_world_cache_init_hull_slots);

    #[test]
    fn c_world_cache_init_hull_slots_boundary() {
        fakes::boundary(new_init_slots, 16, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_INIT_SLOTS);
            put32(c, CFG + CFG_GET_HULL_COUNT, (seed % 4) as u32);
            fill(c, &mut r, OBJ, 0x480 / 4);
            c.g[A0][0] = sx(OBJ);
            maybe_stale::<SectionCache>(c, &mut r, OBJ);
        });
    }

    // --- 19. cWorldCache_RequestHull. ------------------------------------------------------------
    // Leaf (no calls; boundary_mapped with the kernel map and no skip). Branches: state < 4 with
    // >0 (1, 3), ==0 (store 1), <0 (no store); state >= 4 with ==4 (store 3) and >4 (no store).
    // All branches reached.

    pair!(new_request_hull, a_c_world_cache_request_hull);

    #[test]
    fn c_world_cache_request_hull_boundary() {
        fakes::boundary_mapped(
            new_request_hull,
            16,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_REQUEST_HULL);
                fill(c, &mut r, OBJ, 0x480 / 4);
                let clock = AUX + 0x100;
                put32(c, GAME_GP + GP_CLOCK, clock);
                put32(c, clock + CLOCK_FRAME, r.next_u32());
                let index = (seed % 6) as u32;
                let states = [0xffff_ffffu32, 0, 1, 3, 4, 5, 0x7fff_ffff, 0x8000_0000];
                let slot = OBJ + HULL_SLOTS + index * HULL_SLOT_SIZE;
                put32(c, slot + SLOT_STATE, states[(seed % 8) as usize]);
                c.g[A0][0] = sx(OBJ);
                c.g[A1][0] = index as u64;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
                c.f[12] = r.edge_f32();
                maybe_stale::<SectionCache>(c, &mut r, OBJ);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- 20. cWorldCache_ExpireHull. -------------------------------------------------------------
    // Leaf (no calls; boundary_mapped with the kernel map and no skip). Branches: none; includes
    // aliased clock/expiry word seeds so the lock-clear store is observed before the frame read.
    // All paths reached.

    pair!(new_expire_hull, a_c_world_cache_expire_hull);

    #[test]
    fn c_world_cache_expire_hull_boundary() {
        fakes::boundary_mapped(
            new_expire_hull,
            16,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_EXPIRE_HULL);
                let index = (seed % 4) as u32;
                let slot = OBJ + HULL_SLOTS + index * HULL_SLOT_SIZE;
                fill(c, &mut r, slot, 0x20 / 4);
                let expiry = r.next_u32();
                put32(c, OBJ + WC_EXPIRY, expiry);
                let clock = if seed % 4 == 0 {
                    slot + SLOT_LOCKED - CLOCK_FRAME
                } else {
                    AUX + 0x100
                };
                put32(c, clock + CLOCK_FRAME, r.next_u32());
                put32(c, GAME_GP + GP_CLOCK, clock);
                c.g[A0][0] = sx(OBJ);
                c.g[A1][0] = index as u64;
                maybe_stale::<SectionCache>(c, &mut r, OBJ);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- 21. cWorldCache_SetHullPinned. ----------------------------------------------------------
    // Leaf (no calls; boundary_mapped with the kernel map and no skip). Branches: none; stores
    // the low word at slot+4 and returns 0x18. All paths reached.

    pair!(new_set_pinned, a_c_world_cache_set_hull_pinned);

    #[test]
    fn c_world_cache_set_hull_pinned_boundary() {
        fakes::boundary_mapped(
            new_set_pinned,
            16,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_SET_PINNED);
                fill(c, &mut r, OBJ, 0x480 / 4);
                let index = (seed % 6) as u32;
                c.g[A0][0] = sx(OBJ);
                c.g[A1][0] = index as u64;
                c.g[A2][0] = full64(&mut r);
                maybe_stale::<SectionCache>(c, &mut r, OBJ);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- 22. cWorldCache_FreeHullPage. -----------------------------------------------------------
    // Branches: page pointer null (skips loop and page dtor), page pointer present with resource
    // count 0 (skips loop, runs dtor), count 1..3 (release loop descending); all combinations of
    // slot index and count reached (seed%3 * mode).

    pair!(new_free_page, a_cworldcache_free_hull_page);

    #[test]
    fn cworldcache_free_hull_page_boundary() {
        fakes::boundary(new_free_page, 24, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_FREE_PAGE);
            put32(c, CFG + CFG_RELEASE_RESOURCE, 0);
            put32(c, CFG + CFG_HULL_PAGE_DTOR, 0);
            fill(c, &mut r, OBJ, 0x500 / 4);
            let page = (seed % 3) as u32;
            let mode = ((seed / 3) % 3) as u32;
            let slot_page_field = OBJ + HULL_SLOTS + page * HULL_SLOT_SIZE + SLOT_PAGE;
            let page_addr = BASE + 0x18000;
            let res_addr = BASE + 0x19000;
            if mode == 0 {
                put32(c, slot_page_field, 0);
            } else {
                put32(c, slot_page_field, page_addr);
                let count = if mode == 1 { 0 } else { 1 + (seed % 3) as u32 };
                put32(c, page_addr + 8, count);
                put32(c, page_addr + 0xc, res_addr);
                for i in 0..count {
                    put32(c, res_addr + 4 * i, r.next_u32());
                }
                put32(c, page_addr, r.next_u32());
                put32(c, page_addr + 4, r.next_u32());
                put32(c, page_addr + 0x10, r.next_u32());
            }
            c.g[A0][0] = sx(OBJ);
            c.g[A1][0] = page as u64;
            maybe_stale::<SectionCache>(c, &mut r, OBJ);
        });
    }

    // --- 23. cWorldCache_IsHullResident. ---------------------------------------------------------
    // Leaf (no calls; boundary_mapped with the kernel map and no skip). Branches: state == 3 vs
    // all other states (zero, positive, negative, high-bit values). Both outcomes reached.

    pair!(new_is_resident, a_c_world_cache_is_hull_resident);

    #[test]
    fn c_world_cache_is_hull_resident_boundary() {
        fakes::boundary_mapped(
            new_is_resident,
            22,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_IS_RESIDENT);
                fill(c, &mut r, OBJ, 0x480 / 4);
                let index = (seed % 6) as u32;
                let states = [
                    0u32,
                    1,
                    2,
                    3,
                    4,
                    0xffff_ffff,
                    0x8000_0000,
                    0x7fff_ffff,
                    5,
                    0x0001_0003,
                ];
                let slot = OBJ + HULL_SLOTS + index * HULL_SLOT_SIZE;
                put32(c, slot + SLOT_STATE, states[(seed as usize) % states.len()]);
                c.g[A0][0] = sx(OBJ);
                c.g[A1][0] = index as u64;
                maybe_stale::<SectionCache>(c, &mut r, OBJ);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- 24. cWorldCache_IsHullFree. -------------------------------------------------------------
    // Leaf (no calls; boundary_mapped with the kernel map and no skip). Branches: state == 0 vs
    // non-zero (including negative/high-bit values). Both outcomes reached.

    pair!(new_is_free, a_c_world_cache_is_hull_free);

    #[test]
    fn c_world_cache_is_hull_free_boundary() {
        fakes::boundary_mapped(
            new_is_free,
            22,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_IS_FREE);
                fill(c, &mut r, OBJ, 0x480 / 4);
                let index = (seed % 6) as u32;
                let states = [0u32, 1, 2, 3, 0xffff_ffff, 0x8000_0000];
                let slot = OBJ + HULL_SLOTS + index * HULL_SLOT_SIZE;
                put32(c, slot + SLOT_STATE, states[(seed as usize) % states.len()]);
                c.g[A0][0] = sx(OBJ);
                c.g[A1][0] = index as u64;
                maybe_stale::<SectionCache>(c, &mut r, OBJ);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- 25. cWorldCache_SetHullResident. --------------------------------------------------------
    // Leaf (no calls; boundary_mapped with the kernel map and no skip). Branches: none; writes 3
    // to the slot state and returns 0x18. All paths reached.

    pair!(new_set_resident, a_c_world_cache_set_hull_resident);

    #[test]
    fn c_world_cache_set_hull_resident_boundary() {
        fakes::boundary_mapped(
            new_set_resident,
            16,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_SET_RESIDENT);
                fill(c, &mut r, OBJ, 0x480 / 4);
                let index = (seed % 6) as u32;
                c.g[A0][0] = sx(OBJ);
                c.g[A1][0] = index as u64;
                maybe_stale::<SectionCache>(c, &mut r, OBJ);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- 26. cWorldCache_FlagSectionObjects. -----------------------------------------------------
    // Leaf (no calls; boundary_mapped with the kernel map and no skip). Branches: class count 0
    // (returns the table entry address) vs >0; entry with zero target (A0 forced 0) vs nonzero
    // target; multi-entry loops with the 0x40 flag OR'd into +0xa. All branches reached.

    pair!(new_flag_section, a_c_world_cache_flag_section_objects);

    #[test]
    fn c_world_cache_flag_section_objects_boundary() {
        fakes::boundary_mapped(
            new_flag_section,
            16,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_FLAG_SECTION);
                let world = BASE + 0x4000;
                let lists = BASE + 0x5000;
                let table = BASE + 0x10000;
                let list = BASE + 0x6000;
                let entries = BASE + 0x7000;
                let index = (seed % 3) as u32;
                put32(c, OBJ, world);
                put32(c, OBJ + WC_LISTS, lists);
                put32(c, world + 0x14, table);
                let count = [0u16, 1, 2, 3][(seed % 4) as usize];
                put16(
                    c,
                    table + index * FILE_SECTION_SIZE + SECTION_DESC_COUNT,
                    count,
                );
                put32(c, lists + index * 4, list);
                put32(c, list + LIST_ENTRIES, entries);
                for i in 0..4u32 {
                    let target = if i == 1 { 0 } else { BASE + 0x20000 + 4 * i };
                    let low = r.next_u32() & 0xff;
                    let word = ((target >> 2) << 8) | low;
                    put32(c, entries + 4 * i, word);
                    if target != 0 {
                        put16(c, target + 0xa, r.next_u32() as u16);
                    }
                }
                c.g[A0][0] = sx(OBJ);
                c.g[A1][0] = index as u64;
                maybe_stale::<SectionCache>(c, &mut r, OBJ);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- 27. cWorldCache_StreamerDtor. -----------------------------------------------------------
    // Branches: flags bit 0 clear (stub call only, v0 untouched) vs set (also delete). Both
    // branches reached; the stub is the real no-op body.

    pair!(new_streamer_dtor, a_c_world_cache_streamer_dtor);

    #[test]
    fn c_world_cache_streamer_dtor_boundary() {
        fakes::boundary(new_streamer_dtor, 16, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_STREAMER_DTOR);
            put32(c, CFG + CFG_DELETE, 0x2222);
            fill(c, &mut r, OBJ, 0x20 / 4);
            c.g[A0][0] = sx(OBJ);
            c.g[A1][0] = (seed % 2) as u64;
            maybe_stale::<Streamer>(c, &mut r, OBJ);
        });
    }

    // --- 28. cWorldCache_StreamerReset. ----------------------------------------------------------
    // Branches: none; clears fields 0..0x10 and 0x14..0x210, copies the 16-byte view source into
    // +0x220 and +0x230, clears +0x240/+0x290 and calls SetView twice with f12=0, then clears
    // +0x2e4/+0x2e0. All paths reached.

    pair!(new_streamer_reset, a_cworldcache_streamer_reset);

    #[test]
    fn cworldcache_streamer_reset_boundary() {
        fakes::boundary(new_streamer_reset, 8, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_STREAMER_RESET);
            put32(c, CFG + CFG_SET_VIEW, 0x4444);
            fill(c, &mut r, OBJ, 0x300 / 4);
            for i in 0..4u32 {
                put32(c, STREAMER_VIEW_SOURCE + 4 * i, r.next_u32());
            }
            c.g[A0][0] = sx(OBJ);
            maybe_stale::<Streamer>(c, &mut r, OBJ);
        });
    }

    // --- 29. cWorldCache_StreamerReleaseNodeHulls. -----------------------------------------------
    // Branches: section present/absent (ExpireHull call), left child present/absent, right child
    // present/absent; all 8 combinations reached (seed bits 0..2). The recursive call is faked
    // for both sides so the log compares each subtree call's arguments.

    pair!(
        new_release_node,
        a_c_world_cache_streamer_release_node_hulls
    );

    #[test]
    fn c_world_cache_streamer_release_node_hulls_boundary() {
        fakes::boundary(new_release_node, 16, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_RELEASE_NODE);
            put32(c, CFG + CFG_EXPIRE_HULL, 0x1111);
            put32(c, CFG + CFG_RELEASE_NODE_HULLS, 0x2222);
            fill(c, &mut r, OBJ, 0x20 / 4);
            fill(c, &mut r, AUX, 0x60 / 4);
            let cache = BASE + 0x5000;
            put32(c, OBJ, cache);
            let has_section = seed & 1 != 0;
            let has_left = seed & 2 != 0;
            let has_right = seed & 4 != 0;
            let section = AUX + 0x200;
            if has_section {
                put32(c, AUX + NODE_SECTION, section);
                put16(c, section + SECTION_INDEX, ((seed / 8) % 4) as u16);
            } else {
                put32(c, AUX + NODE_SECTION, 0);
            }
            put32(c, AUX + NODE_LEFT, if has_left { AUX + 0x300 } else { 0 });
            put32(c, AUX + NODE_RIGHT, if has_right { AUX + 0x400 } else { 0 });
            c.g[A0][0] = sx(OBJ);
            c.g[A1][0] = sx(AUX);
            maybe_stale::<Streamer>(c, &mut r, OBJ);
        });
    }
}
