//! The spatial hash (`Nash`, 0xa8 bytes at `GameModule+0x20`, `docs/plans/typed-state.md`) and
//! its cells (`nash_Cell`, 0x2c bytes, tag "Cell"): a loose octree per sign octant.
//!
//! The hash holds eight roots, one for each combination of signs of a key's coordinates (x
//! negative: +0x50, y negative: +0x28, z negative: +0x14), each a key (the level and the cell
//! coordinates at that level) and the root cell; then the count of removals (readers that keep a
//! list of items compare it to see whether their list is out of date) and the AI's
//! forward-difference cache. `GameModule_Load` builds it in place.
//!
//! A cell holds its eight children (indexed `x * 4 + y * 2 + z`, the child slot at
//! `x * 16 + y * 8 + z * 4`) and the heads of its three item lists (instances, patches, the
//! rest). It knows neither its level nor its coordinates: the walks compute them. The items are
//! the game's objects, linked through their own first two words (the head's previous link is 0,
//! so no item points into a cell). The spatial hash allocates a cell when an insert needs it
//! (`EA_MemAllocNamed`) and frees it when it is empty, which drops the typed cell.
//!
//! Both are snapshot objects: the renderer's shadow casters walk them in the frame snapshot.
//!
//! [`read_cell`]/[`with_cell`] and [`read_hash`]/[`with_hash`] use the guest bytes when no
//! typed object lives at the address (a fixture's cell). None of them adopts.

use ssx3_ee_rt::Cpu;

ssx3_ee_rt::guest_record! {
    /// One sign octant's root: the key of its root cell and the cell.
    pub struct NashRoot: 0x14 {
        0x00 =>
            /// The root cell's level (cells of `2^level` units).
            pub level: i32,
        0x04 =>
            /// The root cell's coordinates at that level.
            pub xyz: [i32; 3],
        0x10 =>
            /// The root cell, or 0 while the octant is empty.
            pub cell: u32,
    }
}

ssx3_ee_rt::guest_struct! {
    /// `Nash`.
    pub struct NashHash: 0xa8 {
        0x00 =>
            /// The roots by sign octant: `4 * (x < 0) + 2 * (y < 0) + (z < 0)`.
            pub roots: [NashRoot; 8],
        0xa0 =>
            /// How many items were ever removed.
            pub removals: u32,
        0xa4 =>
            /// The AI's forward-difference cache (`AIFwdDiffCache`).
            pub fwd_diff_cache: u32,
    }
    snapshot: true
}

ssx3_ee_rt::guest_struct! {
    /// `nash_Cell`.
    pub struct NashCell: 0x2c {
        0x00 =>
            /// The children, `x * 4 + y * 2 + z` (0: none).
            pub children: [u32; 8],
        0x20 =>
            /// The heads of the item lists: instances, patches, the rest (0: empty).
            pub lists: [u32; 3],
    }
    snapshot: true
}

/// The bytes of one [`NashRoot`].
pub const ROOT_SIZE: u32 = 0x14;

impl NashHash {
    /// The byte offset of the root of the sign octant `octant` (`4 * (x < 0) + 2 * (y < 0) + (z
    /// < 0)`).
    pub const fn root_offset(octant: u32) -> u32 {
        octant * ROOT_SIZE
    }
}

impl NashCell {
    /// The byte offset of the child slot `index` (`x * 4 + y * 2 + z`).
    pub const fn child_offset(index: u32) -> u32 {
        index * 4
    }

    /// The byte offset of the head of item list `list`.
    pub const fn list_offset(list: u32) -> u32 {
        0x20 + list * 4
    }

    /// Whether the cell holds nothing: no child and no item.
    pub fn is_empty(&self) -> bool {
        self.children.iter().chain(&self.lists).all(|&w| w == 0)
    }
}

/// Read the cell at `addr` (the typed cell when one lives there, else the guest bytes).
pub fn read_cell<R>(c: &mut Cpu, addr: u32, f: impl FnOnce(&NashCell) -> R) -> R {
    c.read_object(addr, f)
}

/// Change the cell at `addr` (the typed cell when one lives there, else the guest bytes).
pub fn with_cell<R>(c: &mut Cpu, addr: u32, f: impl FnOnce(&mut NashCell) -> R) -> R {
    c.with_view(addr, f)
}

/// Read the hash at `addr` (the typed hash when one lives there, else the guest bytes).
pub fn read_hash<R>(c: &mut Cpu, addr: u32, f: impl FnOnce(&NashHash) -> R) -> R {
    c.read_object(addr, f)
}

/// Change the hash at `addr` (the typed hash when one lives there, else the guest bytes).
pub fn with_hash<R>(c: &mut Cpu, addr: u32, f: impl FnOnce(&mut NashHash) -> R) -> R {
    c.with_view(addr, f)
}

#[cfg(test)]
mod tests {
    use super::{NashCell, NashHash, ROOT_SIZE, read_cell, with_cell};
    use ssx3_ee_rt::Cpu;

    #[test]
    fn layouts() {
        NashCell::check_layout();
        assert_eq!(NashCell::SIZE, 0x2c);
        NashHash::check_layout();
        assert_eq!(NashHash::SIZE, 0xa8);
        assert_eq!(ROOT_SIZE * 8, 0xa0);
        assert_eq!(NashHash::root_offset(7), 0x8c);
        assert_eq!(NashCell::list_offset(2), 0x28);
    }

    #[test]
    fn a_cell_without_an_object_reads_and_writes_the_guest_words() {
        const AT: u32 = 0x0010_0000;
        let mut c = Cpu::detached();
        c.bus.write32(AT + 0x24, 0x1234);
        assert_eq!(read_cell(&mut c, AT, |n| n.lists[1]), 0x1234);
        with_cell(&mut c, AT, |n| n.children[7] = 0x55);
        assert_eq!(c.bus.read32(AT + 0x1c), 0x55);
        assert!(!read_cell(&mut c, AT, |n| n.is_empty()));
        let cell = c.object::<NashCell>(AT);
        cell.children = [0; 8];
        cell.lists = [0; 3];
        assert!(read_cell(&mut c, AT, |n| n.is_empty()));
    }
}
