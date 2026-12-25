//! `OverlapList` (0xa14 bytes): what a box touched in the world's cell tree when it was last
//! gathered. Every rider has one (`Rider::overlap_list`) for its collisions, rails and lights, and
//! every region of the light manager has one.
//!
//! The entries are addresses of records of the streamed sections, which stay in guest RAM.

use crate::call::Unwound;
use ssx3_ee_rt::Cpu;

/// The count of a table its last gather did not fill.
pub const NOT_GATHERED: u32 = u32::MAX;

ssx3_ee_rt::guest_struct! {
    /// The overlap list. The tables keep the old entries past their counts.
    pub struct OverlapList: 0xa14 {
        0x000 =>
            /// The cell tree the list is gathered from.
            pub nash: u32,
        0x004 =>
            /// The tree's count of deletions at the last gather: another one now means that an
            /// entry may be gone.
            pub deletions: u32,
        0x008 =>
            pub instance_count: u32,
        0x00c =>
            pub instances: [u32; 64],
        0x10c =>
            pub patch_count: u32,
        0x110 =>
            pub patches: [u32; 64],
        0x210 =>
            pub typed_count: u32,
        0x214 =>
            /// Rails, flexible rails and lights: records that name their own type.
            pub typed: [u32; 512],
    }
}

/// One of the three tables of an [`OverlapList`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum OverlapKind {
    Instances,
    Patches,
    Typed,
}

impl OverlapList {
    /// An empty list over the cell tree `nash`.
    pub fn init(&mut self, nash: u32) {
        self.nash = nash;
        self.deletions = 0;
        self.instance_count = NOT_GATHERED;
        self.patch_count = NOT_GATHERED;
        self.typed_count = NOT_GATHERED;
    }

    fn table(&self, kind: OverlapKind) -> (u32, &[u32]) {
        match kind {
            OverlapKind::Instances => (self.instance_count, &self.instances),
            OverlapKind::Patches => (self.patch_count, &self.patches),
            OverlapKind::Typed => (self.typed_count, &self.typed),
        }
    }

    fn table_mut(&mut self, kind: OverlapKind) -> (&mut u32, &mut [u32]) {
        match kind {
            OverlapKind::Instances => (&mut self.instance_count, &mut self.instances),
            OverlapKind::Patches => (&mut self.patch_count, &mut self.patches),
            OverlapKind::Typed => (&mut self.typed_count, &mut self.typed),
        }
    }
}

/// The entries of one table of the list at `list`, as a copy: the reader `by` calls into the game
/// for each of them. That holds as long as nothing it calls gathers this list again; nothing does
/// today. A table that was not gathered has none to give, and stops the machine.
pub fn overlaps(c: &mut Cpu, list: u32, kind: OverlapKind, by: &str) -> Result<Vec<u32>, Unwound> {
    let entries = c.read_object::<OverlapList, _>(list, |l| {
        let (count, table) = l.table(kind);
        table
            .get(..count as usize)
            .map(<[u32]>::to_vec)
            .ok_or((count, table.len()))
    });
    entries.map_err(|(count, room)| too_many(c, by, kind, count, room))
}

/// Fill one table of the list at `list` for `by`. More entries than it holds stop the machine.
pub fn set_overlaps(
    c: &mut Cpu,
    list: u32,
    kind: OverlapKind,
    entries: &[u32],
    by: &str,
) -> Result<(), Unwound> {
    let (count, table) = c.object::<OverlapList>(list).table_mut(kind);
    let room = table.len();
    if let Some(to) = table.get_mut(..entries.len()) {
        to.copy_from_slice(entries);
        *count = entries.len() as u32;
        return Ok(());
    }
    Err(too_many(c, by, kind, entries.len() as u32, room))
}

fn too_many(c: &mut Cpu, by: &str, kind: OverlapKind, count: u32, room: usize) -> Unwound {
    let pc = c.pc;
    c.fatal(
        pc,
        &format!("{by}: {count} entries in {kind:?}, at most {room}"),
    );
    Unwound
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIST: u32 = 0x0010_0000;

    #[test]
    fn layout() {
        OverlapList::check_layout();
        assert_eq!(OverlapList::SIZE, 0xa14);
        let named: usize = OverlapList::FIELDS.iter().map(|&(_, _, n)| n).sum();
        assert_eq!(named, 0xa14);
    }

    #[test]
    fn a_shorter_gather_keeps_the_old_entries_behind_it() {
        let mut c = Cpu::detached();
        c.object::<OverlapList>(LIST).init(7);
        for kind in [
            OverlapKind::Instances,
            OverlapKind::Patches,
            OverlapKind::Typed,
        ] {
            assert!(set_overlaps(&mut c, LIST, kind, &[1, 2, 3], "test").is_ok());
            assert!(set_overlaps(&mut c, LIST, kind, &[4], "test").is_ok());
            assert_eq!(overlaps(&mut c, LIST, kind, "test").ok(), Some(vec![4]));
        }
        c.flush_objects();
        for (count, first) in [(0x8, 0xc), (0x10c, 0x110), (0x210, 0x214)] {
            assert_eq!(c.bus.read32(LIST + count), 1);
            let words = [0, 4, 8].map(|k| c.bus.read32(LIST + first + k));
            assert_eq!(words, [4, 2, 3]);
        }
    }

    #[test]
    fn a_table_takes_what_it_holds_and_no_more() {
        for (kind, room) in [
            (OverlapKind::Instances, 64),
            (OverlapKind::Patches, 64),
            (OverlapKind::Typed, 512),
        ] {
            let mut c = Cpu::detached();
            c.hooks.fatal = |_, _, _| {};
            c.object::<OverlapList>(LIST).init(7);
            assert!(overlaps(&mut c, LIST, kind, "test").is_err());
            assert!(set_overlaps(&mut c, LIST, kind, &vec![9; room], "test").is_ok());
            assert_eq!(
                overlaps(&mut c, LIST, kind, "test").map(|v| v.len()).ok(),
                Some(room)
            );
            assert!(set_overlaps(&mut c, LIST, kind, &vec![9; room + 1], "test").is_err());
        }
    }
}
