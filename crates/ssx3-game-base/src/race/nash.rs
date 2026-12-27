//! The world's spatial hash (`Nash`) for the code that walks it: eight trees of cells, one for each
//! combination of signs of a cell's coordinates.
//!
//! A cell holds three lists of items; the first word of an item is the next one. A walk takes a
//! cell by value and takes it again after it called game code, which can change the hash.
//! `ssx3-game-intersect` (`nash`) puts items in and takes them out.

use ssx3_ee_rt::Cpu;

/// The number of trees.
pub const ROOTS: u32 = 8;
/// A root: the key of its cell (level, x, y, z), then the cell.
const ROOT_SIZE: u32 = 0x14;
const ROOT_CELL: u32 = 0x10;

/// A cell. A child's number is the half of the cell it is in: 4 along x, 2 along y, 1 along z.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Cell {
    pub children: [u32; 8],
    pub instances: u32,
    pub patches: u32,
    /// Everything else; the item says what it is.
    pub others: u32,
}

/// The address of the key of root `k`.
pub fn root_key(nash: u32, k: u32) -> u32 {
    nash.wrapping_add(ROOT_SIZE * k)
}

/// The cell of root `k`, 0 for none.
pub fn root(c: &mut Cpu, nash: u32, k: u32) -> u32 {
    c.bus.read32(root_key(nash, k).wrapping_add(ROOT_CELL))
}

/// Child `k` of the cell at `at`, 0 for none.
pub fn child(c: &mut Cpu, at: u32, k: usize) -> u32 {
    c.bus.read32(at.wrapping_add(4 * k as u32))
}

/// The cell at `at`.
pub fn cell(c: &mut Cpu, at: u32) -> Cell {
    let mut word = |k: u32| c.bus.read32(at.wrapping_add(4 * k));
    Cell {
        children: std::array::from_fn(|k| word(k as u32)),
        instances: word(8),
        patches: word(9),
        others: word(10),
    }
}
