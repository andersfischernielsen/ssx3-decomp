//! The world's spatial hash (`Nash`, [`crate::nash`]) for the code that walks it: eight trees of
//! cells, one for each combination of signs of a cell's coordinates.
//!
//! A cell holds three lists of items; the first word of an item is the next one. A walk takes a
//! cell by value and takes it again after it called game code, which can change the hash.
//! `ssx3-game-intersect` (`nash`) puts items in and takes them out. The hash and its cells are
//! typed objects: every word is read through [`crate::nash`].

use crate::nash::{NashHash, read_cell};
use ssx3_ee_rt::Cpu;

/// The number of trees.
pub const ROOTS: u32 = 8;

/// A cell's words as a walk holds them between two reads. A child's number is the half of the
/// cell it is in: 4 along x, 2 along y, 1 along z.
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
    nash.wrapping_add(NashHash::root_offset(k))
}

/// Child `k` of the cell at `at`, as it is now; 0 for none.
pub fn child(c: &mut Cpu, at: u32, k: usize) -> u32 {
    read_cell(c, at, |n| n.children[k])
}

/// The cell at `at`, as it is now.
pub fn cell(c: &mut Cpu, at: u32) -> Cell {
    read_cell(c, at, |n| {
        let [instances, patches, others] = n.lists;
        Cell {
            children: n.children,
            instances,
            patches,
            others,
        }
    })
}
