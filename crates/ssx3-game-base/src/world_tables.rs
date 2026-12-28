//! The world cache's resource tables, its memory manager and its chunk resolver
//! (`docs/investigation/structs/world.md`).
//!
//! **Section tables.** Each loaded section has a [`SectionTable`] (0xe8, tag "SectionTable"; the
//! one for the shared resources, section 0xff, is tagged "SharedTable"): for each of the 28
//! resource kinds a row `{references, count}`, where `references` points into the table's
//! storage (tag "WorldCacheTableMem", one word per reference: a count of its users in the low
//! byte, the address in words above it). The cache holds the tables of all sections in an array
//! of pointers (tag "SectionTables", one word per section, 0 while the section has none).
//!
//! **Memory.** The [`WorldMemman`] (0x13c, tag "WORLD MEMMAN") has three [`BlockPool`]s, each an
//! array of [`WorldBlock`]s (tag "WORLD BLOCK ARRAY", 0x18 each) whose buffers ("WORLD MEMBLOCK")
//! hold the streamed data, and a [`SectionAllocator`] (0x14, tag "Section Allocator") per section
//! that takes blocks from a pool.
//!
//! **Chunk resolver.** The [`ChunkResolve`] (0x14, tag "cPS2ChunkResolve") turns the handles in a
//! streamed chunk into addresses. Its v-table word stays guest memory: the virtual calls read it.
//!
//! The arrays of words ([`Words`]: the section-table pointers and the references) and of blocks
//! ([`WorldBlocks`]) take their length from their allocation. [`table_word`]/[`set_table_word`]
//! and [`block`]/[`with_block`] find the typed array that holds an address, else use the guest
//! bytes (a fixture's table, or a word past every array). None of the helpers adopts.

use ssx3_ee_rt::bus::Bus;
use ssx3_ee_rt::guest_struct::GuestField;
use ssx3_ee_rt::{Cpu, GuestArray};

use crate::section_cache::SectionCache;

/// The resource kinds a section table has a row for.
pub const TABLE_KINDS: u32 = 28;

ssx3_ee_rt::guest_record! {
    /// A section table's row for one kind of resource.
    pub struct TableRow: 0x8 {
        0x0 =>
            /// The first of the kind's references, in the table's storage.
            pub references: u32,
        0x4 =>
            /// How many there are.
            pub count: i32,
    }
}

ssx3_ee_rt::guest_struct! {
    /// `SectionTable`.
    pub struct SectionTable: 0xe8 {
        0x00 =>
            /// The references of every kind (one allocation).
            pub storage: u32,
        0x04 =>
            /// The rows by kind.
            pub rows: [TableRow; 28],
        0xe4 =>
            /// The section file's count of each kind (`short[28]`), which sized the rows.
            pub counts: u32,
    }
}

ssx3_ee_rt::guest_record! {
    /// One block of a pool: a buffer and how much of it is in use.
    pub struct WorldBlock: 0x18 {
        0x00 =>
            /// The buffer.
            pub data: u32,
        0x04 =>
            /// Its size in bytes.
            pub size: u32,
        0x08 =>
            /// The bytes handed out from it.
            pub used: u32,
        0x0c =>
            /// The bytes skipped to align what was handed out.
            pub padding: u32,
        0x10 =>
            /// Whether an allocator holds the block.
            pub in_use: u32,
        0x14 =>
            /// The next block: in the pool's free list, or in the allocator's chain.
            pub next: u32,
    }
}

ssx3_ee_rt::guest_record! {
    /// `WorldBlockPool`: equal blocks and a free list of them.
    pub struct BlockPool: 0x14 {
        0x00 =>
            /// The size of each block's buffer.
            pub block_size: u32,
        0x04 =>
            /// How many blocks there are.
            pub count: i32,
        0x08 =>
            /// How many of them are free.
            pub free_count: i32,
        0x0c =>
            /// The array of blocks.
            pub blocks: u32,
        0x10 =>
            /// The first free block, or 0.
            pub free_head: u32,
    }
}

ssx3_ee_rt::guest_struct! {
    /// `WorldMemman`.
    pub struct WorldMemman: 0x13c {
        0x000 =>
            /// The three block pools.
            pub pools: [BlockPool; 3],
        0x03c =>
            /// The allocator of each section, or 0.
            pub allocators: [u32; 64],
    }
}

ssx3_ee_rt::guest_struct! {
    /// `SectionAllocator`: a chain of blocks taken from one pool.
    pub struct SectionAllocator: 0x14 {
        0x00 =>
            /// The pool the blocks come from.
            pub pool: u32,
        0x04 =>
            /// The second constructor argument.
            pub tag: u32,
        0x08 =>
            /// How many blocks the chain holds.
            pub block_count: i32,
        0x0c =>
            /// The first block of the chain, or 0.
            pub head: u32,
        0x10 =>
            /// The block allocations come from now, or 0.
            pub current: u32,
    }
}

ssx3_ee_rt::guest_struct! {
    /// `cPS2ChunkResolve`. The v-table word at `+8` stays guest memory.
    pub struct ChunkResolve: 0x14 {
        0x00 =>
            /// The world (`Init`).
            pub world: u32,
        0x04 =>
            /// The shared per-kind state table (a static of the executable).
            pub state: u32,
        0x0c =>
            /// The chunk count `Init` was given.
            pub count: u32,
        0x10 =>
            /// The world's section count.
            pub section_count: u32,
    }
    skip [(0x8, 4)]
}

/// A guest array of words, the whole allocation: the words and, when the block is not a whole
/// number of words, the `tail` bytes, so every bit pattern round-trips.
pub struct Words {
    words: Vec<u32>,
    tail: Vec<u8>,
}

impl Words {
    pub fn get(&self, i: u32) -> Option<u32> {
        self.words.get(i as usize).copied()
    }

    pub fn get_mut(&mut self, i: u32) -> Option<&mut u32> {
        self.words.get_mut(i as usize)
    }

    pub fn len(&self) -> u32 {
        self.words.len() as u32
    }

    pub fn is_empty(&self) -> bool {
        self.words.is_empty()
    }
}

impl GuestArray for Words {
    fn load(bus: &mut Bus, addr: u32, len: u32) -> Self {
        let n = len / 4;
        Words {
            words: (0..n)
                .map(|i| bus.read32(addr.wrapping_add(4 * i)))
                .collect(),
            tail: bus.read_bytes(addr.wrapping_add(4 * n), (len - 4 * n) as usize),
        }
    }

    fn store(&self, bus: &mut Bus, addr: u32) {
        for (i, &w) in self.words.iter().enumerate() {
            bus.write32(addr.wrapping_add(4 * i as u32), w);
        }
        bus.write_bytes(addr.wrapping_add(4 * self.len()), &self.tail);
    }
}

/// A pool's blocks (tag "WORLD BLOCK ARRAY"), the whole allocation: whole blocks and the `tail`
/// bytes past them.
pub struct WorldBlocks {
    blocks: Vec<WorldBlock>,
    tail: Vec<u8>,
}

/// The bytes of one [`WorldBlock`].
pub const BLOCK_BYTES: u32 = 0x18;

impl WorldBlocks {
    pub fn get(&self, i: u32) -> Option<&WorldBlock> {
        self.blocks.get(i as usize)
    }

    pub fn get_mut(&mut self, i: u32) -> Option<&mut WorldBlock> {
        self.blocks.get_mut(i as usize)
    }

    pub fn len(&self) -> u32 {
        self.blocks.len() as u32
    }

    pub fn is_empty(&self) -> bool {
        self.blocks.is_empty()
    }
}

impl GuestArray for WorldBlocks {
    fn load(bus: &mut Bus, addr: u32, len: u32) -> Self {
        let n = len / BLOCK_BYTES;
        WorldBlocks {
            blocks: (0..n)
                .map(|i| {
                    let bytes = bus.read_bytes(addr.wrapping_add(BLOCK_BYTES * i), 0x18);
                    <WorldBlock as GuestField>::from_le(&bytes)
                })
                .collect(),
            tail: bus.read_bytes(
                addr.wrapping_add(n * BLOCK_BYTES),
                (len - n * BLOCK_BYTES) as usize,
            ),
        }
    }

    fn store(&self, bus: &mut Bus, addr: u32) {
        let mut bytes = [0u8; 0x18];
        for (i, b) in self.blocks.iter().enumerate() {
            GuestField::to_le(b, &mut bytes);
            bus.write_bytes(addr.wrapping_add(BLOCK_BYTES * i as u32), &bytes);
        }
        let at = addr.wrapping_add(BLOCK_BYTES * self.len());
        bus.write_bytes(at, &self.tail);
    }
}

/// The typed array of type `T` holding `addr`, and the byte offset of `addr` in it.
fn holder<T: GuestArray>(c: &mut Cpu, addr: u32) -> Option<(u32, u32)> {
    let start = c.block_start(addr)?;
    c.live_array::<T>(start)?;
    Some((start, addr - start))
}

/// The word at `addr` of a table array (a section-table pointer or a reference): the typed
/// array's word when one holds it, else the guest word.
pub fn table_word(c: &mut Cpu, addr: u32) -> u32 {
    if let Some((start, off)) = holder::<Words>(c, addr)
        && off % 4 == 0
        && let Some(w) = c.live_array::<Words>(start).and_then(|a| a.get(off / 4))
    {
        return w;
    }
    c.peek_span(addr, 4, |c| c.bus.read32(addr))
}

/// Set the word at `addr` of a table array, as [`table_word`] finds it.
pub fn set_table_word(c: &mut Cpu, addr: u32, value: u32) {
    if let Some((start, off)) = holder::<Words>(c, addr)
        && off % 4 == 0
        && let Some(w) = c
            .live_array::<Words>(start)
            .and_then(|a| a.get_mut(off / 4))
    {
        *w = value;
        return;
    }
    c.lend_span(addr, 4, |c| c.bus.write32(addr, value));
}

/// Adopt the array of words at `addr` (a section-table pointer array or a table's storage, just
/// allocated); `None` when `addr` is in no live block.
pub fn adopt_words(c: &mut Cpu, addr: u32) -> Option<&mut Words> {
    c.array::<Words>(addr)
}

/// The block at `addr` (a [`WorldBlock`] in a pool's array): the typed block when an array holds
/// it, else the guest bytes.
pub fn block(c: &mut Cpu, addr: u32) -> WorldBlock {
    if let Some((start, off)) = holder::<WorldBlocks>(c, addr)
        && off % BLOCK_BYTES == 0
        && let Some(b) = c
            .live_array::<WorldBlocks>(start)
            .and_then(|a| a.get(off / BLOCK_BYTES))
    {
        return *b;
    }
    let bytes = c.peek_span(addr, BLOCK_BYTES, |c| {
        c.bus.read_bytes(addr, BLOCK_BYTES as usize)
    });
    <WorldBlock as GuestField>::from_le(&bytes)
}

/// Change the block at `addr`, as [`block`] finds it.
pub fn with_block<R>(c: &mut Cpu, addr: u32, f: impl FnOnce(&mut WorldBlock) -> R) -> R {
    if let Some((start, off)) = holder::<WorldBlocks>(c, addr)
        && off % BLOCK_BYTES == 0
        && let Some(b) = c
            .live_array::<WorldBlocks>(start)
            .and_then(|a| a.get_mut(off / BLOCK_BYTES))
    {
        return f(b);
    }
    c.lend_span(addr, BLOCK_BYTES, |c| {
        let bytes = c.bus.read_bytes(addr, BLOCK_BYTES as usize);
        let mut b = <WorldBlock as GuestField>::from_le(&bytes);
        let r = f(&mut b);
        let mut out = [0u8; 0x18];
        GuestField::to_le(&b, &mut out);
        c.bus.write_bytes(addr, &out);
        r
    })
}

/// Adopt the array of blocks at `addr` (a pool's, just allocated); `None` when `addr` is in no
/// live block.
pub fn adopt_blocks(c: &mut Cpu, addr: u32) -> Option<&mut WorldBlocks> {
    c.array::<WorldBlocks>(addr)
}

/// Read the section table at `addr` (the typed table when one lives there, else the guest bytes).
pub fn read_table<R>(c: &mut Cpu, addr: u32, f: impl FnOnce(&SectionTable) -> R) -> R {
    c.read_object(addr, f)
}

/// Change the section table at `addr` (the typed table when one lives there, else the guest
/// bytes).
pub fn with_table<R>(c: &mut Cpu, addr: u32, f: impl FnOnce(&mut SectionTable) -> R) -> R {
    c.with_view(addr, f)
}

/// Read the memory manager at `addr`, as [`read_table`] does.
pub fn read_memman<R>(c: &mut Cpu, addr: u32, f: impl FnOnce(&WorldMemman) -> R) -> R {
    c.read_object(addr, f)
}

/// Change the memory manager at `addr`, as [`with_table`] does.
pub fn with_memman<R>(c: &mut Cpu, addr: u32, f: impl FnOnce(&mut WorldMemman) -> R) -> R {
    c.with_view(addr, f)
}

/// Read the section allocator at `addr`, as [`read_table`] does.
pub fn read_allocator<R>(c: &mut Cpu, addr: u32, f: impl FnOnce(&SectionAllocator) -> R) -> R {
    c.read_object(addr, f)
}

/// Change the section allocator at `addr`, as [`with_table`] does.
pub fn with_allocator<R>(c: &mut Cpu, addr: u32, f: impl FnOnce(&mut SectionAllocator) -> R) -> R {
    c.with_view(addr, f)
}

/// Read the chunk resolver at `addr`, as [`read_table`] does.
pub fn read_resolver<R>(c: &mut Cpu, addr: u32, f: impl FnOnce(&ChunkResolve) -> R) -> R {
    c.read_object(addr, f)
}

/// Change the chunk resolver at `addr`, as [`with_table`] does.
pub fn with_resolver<R>(c: &mut Cpu, addr: u32, f: impl FnOnce(&mut ChunkResolve) -> R) -> R {
    c.with_view(addr, f)
}

/// The byte offset of `kind`'s row in a section table.
pub const fn row_offset(kind: u32) -> u32 {
    kind.wrapping_mul(8).wrapping_add(4)
}

/// The table of `section` in the cache at `cache` (0xff: the shared table), or 0.
pub fn section_table(c: &mut Cpu, cache: u32, section: u32) -> u32 {
    let (shared, tables) =
        c.read_object::<SectionCache, _>(cache, |s| (s.shared_table, s.section_tables));
    if section == 0xff {
        return shared;
    }
    table_word(c, tables.wrapping_add(section << 2))
}

/// The address of `kind`'s first reference in the table at `table`. A kind past the rows reads
/// the guest words where its row would be.
pub fn row_references(c: &mut Cpu, table: u32, kind: u32) -> u32 {
    if kind < TABLE_KINDS {
        return read_table(c, table, |t| t.rows[kind as usize].references);
    }
    let at = table.wrapping_add(row_offset(kind));
    c.peek_span(at, 4, |c| c.bus.read32(at))
}

/// `kind`'s row in the table at `table`: its first reference and its count, as
/// [`row_references`] reads them.
pub fn row(c: &mut Cpu, table: u32, kind: u32) -> (u32, i32) {
    if kind < TABLE_KINDS {
        return read_table(c, table, |t| {
            let r = t.rows[kind as usize];
            (r.references, r.count)
        });
    }
    let at = table.wrapping_add(row_offset(kind));
    c.peek_span(at, 8, |c| {
        (c.bus.read32(at), c.bus.read32(at.wrapping_add(4)) as i32)
    })
}

/// The reference `index` of `kind` in the table at `table` (the count of its users in the low
/// byte, the address in words above it). `index` is not checked: one past the row reads what
/// follows it.
pub fn reference(c: &mut Cpu, table: u32, kind: u32, index: u32) -> u32 {
    let first = row_references(c, table, kind);
    table_word(c, first.wrapping_add(index << 2))
}

/// The address a reference word names.
pub const fn reference_address(word: u32) -> u32 {
    (word >> 8) << 2
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::adopt_stale;

    const BLOCK: u32 = 0x0010_0000;

    #[test]
    fn layouts() {
        SectionTable::check_layout();
        assert_eq!(SectionTable::SIZE, 0xe8);
        assert_eq!(row_offset(TABLE_KINDS), 0xe4);
        WorldMemman::check_layout();
        assert_eq!(WorldMemman::SIZE, 0x13c);
        SectionAllocator::check_layout();
        assert_eq!(SectionAllocator::SIZE, 0x14);
        ChunkResolve::check_layout();
        assert_eq!(ChunkResolve::SIZE, 0x14);
    }

    #[test]
    fn words_find_their_array() {
        let mut c = Cpu::detached();
        c.note_block(BLOCK, 0x12);
        for i in 0..4 {
            c.bus.write32(BLOCK + 4 * i, 0x100 + i);
        }
        assert_eq!(table_word(&mut c, BLOCK + 8), 0x102, "guest word");
        adopt_words(&mut c, BLOCK).expect("block");
        set_table_word(&mut c, BLOCK + 4, 7);
        assert_eq!(table_word(&mut c, BLOCK + 4), 7);
        assert_eq!(c.bus.read32(BLOCK + 4), 0x101, "typed until written back");
        // The tail (two bytes past the last whole word) and the words past the block stay guest.
        set_table_word(&mut c, BLOCK + 0x14, 9);
        assert_eq!(table_word(&mut c, BLOCK + 0x14), 9);
        c.flush_objects();
        assert_eq!(c.bus.read32(BLOCK + 4), 7);
    }

    #[test]
    fn blocks_find_their_array() {
        let mut c = Cpu::detached();
        c.note_block(BLOCK, 2 * BLOCK_BYTES);
        c.bus.write32(BLOCK + BLOCK_BYTES + 4, 0x4000);
        assert_eq!(block(&mut c, BLOCK + BLOCK_BYTES).size, 0x4000);
        adopt_blocks(&mut c, BLOCK).expect("block");
        with_block(&mut c, BLOCK + BLOCK_BYTES, |b| b.used = 0x10);
        assert_eq!(block(&mut c, BLOCK + BLOCK_BYTES).used, 0x10);
        c.flush_objects();
        assert_eq!(c.bus.read32(BLOCK + BLOCK_BYTES + 8), 0x10);
    }

    #[test]
    fn references_read_the_typed_table() {
        let mut c = Cpu::detached();
        let table = BLOCK;
        let storage = BLOCK + 0x1000;
        c.note_block(table, 0xe8);
        c.note_block(storage, 0x40);
        c.bus.write32(table + row_offset(3), storage + 8);
        c.bus.write32(table + row_offset(3) + 4, 2);
        c.bus.write32(storage + 12, (0x0040_0000 >> 2 << 8) | 1);
        assert_eq!(
            reference_address(reference(&mut c, table, 3, 1)),
            0x0040_0000
        );
        adopt_stale::<SectionTable>(&mut c, table);
        adopt_words(&mut c, storage).expect("storage");
        assert_eq!(
            reference_address(reference(&mut c, table, 3, 1)),
            0x0040_0000
        );
        assert_eq!(row(&mut c, table, 3), (storage + 8, 2));
    }
}
