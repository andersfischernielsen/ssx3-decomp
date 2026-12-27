//! The loaded world: from a resource handle to its address, and whether the data of an instance or
//! a patch is there to draw.
//!
//! A course is streamed in as sections. The world's cache has a table for each of them that lists
//! its resources by kind, and the state of every section and of every hull (the pages of memory
//! the sections' data comes in with). `docs/investigation/structs/world.md` has the layouts.

use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::GP;

use crate::section_cache::{SectionCache, hull_resident, section_active};

/// `gp + 0x16c8`: the world.
const WORLD_GP: u32 = 0x16c8;

/// A section table's first row: the references of a kind, then their count.
pub(crate) const TABLE_ROWS: u32 = 0x04;
pub(crate) const TABLE_ROW_SIZE: u32 = 8;

/// The section of the instances that belong to none: they are always there.
const NO_SECTION: u32 = 0xff;

const INSTANCE_SECTION: u32 = 0x7d;
const INSTANCE_HULL: u32 = 0x7e;
const PATCH_SECTION: u32 = 0x155;
const PATCH_HULL: u32 = 0x156;

ssx3_ee_rt::guest_struct! {
    /// The loaded world. The renderer reads its cache pointer from the frame snapshot; nothing reads
    /// the words the constructor clears.
    pub struct World: 0x18 {
        0x00 => pub cache: u32,
        0x04 => pub script_cache: u32,
        0x08 => pub painter_man: u32,
        0x10 => pub cleared: [u32; 2],
    }
    skip [(0xc, 4)]
    snapshot: true
}

/// The kinds of resource a section table lists, by row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub enum Resource {
    /// What a model's material list holds.
    Material = 0,
    Patch = 1,
    Model = 2,
    Instance = 3,
    /// What a chunk of type 5 refers to.
    Kind4 = 4,
    Spline = 8,
    Texture = 9,
    /// What a script's records of type 1 and 3 refer to.
    Kind12 = 12,
}

/// The loaded world (`World_GetInstance`).
pub fn current_world(c: &mut Cpu) -> u32 {
    let gp = c.g[GP][0] as u32;
    c.bus.read32(gp.wrapping_add(WORLD_GP))
}

/// The section cache of `world`.
pub fn world_cache(c: &mut Cpu, world: u32) -> u32 {
    c.read_object::<World, _>(world, |w| w.cache)
}

/// The script cache of `world`.
pub fn world_script_cache(c: &mut Cpu, world: u32) -> u32 {
    c.read_object::<World, _>(world, |w| w.script_cache)
}

/// The painter manager of `world`.
pub fn world_painter_man(c: &mut Cpu, world: u32) -> u32 {
    c.read_object::<World, _>(world, |w| w.painter_man)
}

/// The section cache of the loaded world.
pub fn current_cache(c: &mut Cpu) -> u32 {
    let world = current_world(c);
    world_cache(c, world)
}

/// The address of entry `index` of a section's resources of one kind. 0 when the section has no
/// table, or when the entry's address bits are 0. `section` and `index` are not checked: one past
/// the row's count reads what follows it.
pub fn section_resource(c: &mut Cpu, cache: u32, kind: Resource, section: u32, index: u32) -> u32 {
    let tables = c.read_object::<SectionCache, _>(cache, |s| s.section_tables);
    let table = c.bus.read32(tables.wrapping_add(section << 2));
    if table == 0 {
        return 0;
    }
    let row = TABLE_ROWS + kind as u32 * TABLE_ROW_SIZE;
    let references = c.bus.read32(table.wrapping_add(row));
    // A reference: a count of its users in the low byte, the address in words above it.
    let reference = c.bus.read32(references.wrapping_add(index << 2));
    (reference >> 8) << 2
}

/// The address of the resource `handle` names (the section in the low byte, the index above it), as
/// [`section_resource`] gives it.
pub fn resource(c: &mut Cpu, cache: u32, kind: Resource, handle: u32) -> u32 {
    section_resource(c, cache, kind, handle & 0xff, handle >> 8)
}

/// [`resource`] in the cache of `world`.
pub fn world_resource(c: &mut Cpu, world: u32, kind: Resource, handle: u32) -> u32 {
    let cache = world_cache(c, world);
    resource(c, cache, kind, handle)
}

/// The instance `handle` names in the loaded world, or 0.
pub fn find_instance(c: &mut Cpu, handle: u32) -> u32 {
    let cache = current_cache(c);
    resource(c, cache, Resource::Instance, handle)
}

/// The patch `handle` names in the loaded world, or 0.
pub fn find_patch(c: &mut Cpu, handle: u32) -> u32 {
    let cache = current_cache(c);
    resource(c, cache, Resource::Patch, handle)
}

/// Whether the section of `instance` is on and its hull in memory.
pub fn instance_loaded(c: &mut Cpu, cache: u32, instance: u32) -> bool {
    let section = u32::from(c.bus.read8(instance.wrapping_add(INSTANCE_SECTION)));
    if section == NO_SECTION {
        return true;
    }
    let hull = c.bus.read16(instance.wrapping_add(INSTANCE_HULL)) as i16;
    section_active(c, cache, section) && hull_resident(c, cache, hull)
}

/// Whether the section of `patch` is on and its hull in memory. A patch without a hull (a negative
/// one) is never there, and no section is always on for patches.
pub fn patch_loaded(c: &mut Cpu, cache: u32, patch: u32) -> bool {
    let hull = c.bus.read16(patch.wrapping_add(PATCH_HULL)) as i16;
    let section = u32::from(c.bus.read8(patch.wrapping_add(PATCH_SECTION)));
    hull >= 0 && section_active(c, cache, section) && hull_resident(c, cache, hull)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::section_cache::{reader_mut, stream_reader};

    const GAME_GP: u32 = 0x0040_0000;
    const WORLD: u32 = 0x0010_0000;
    const CACHE: u32 = 0x0010_1000;
    const TABLES: u32 = 0x0010_4000;
    const TABLE: u32 = 0x0010_5000;
    const REFERENCES: u32 = 0x0010_8000;
    const ITEM: u32 = 0x0011_0000;

    /// The world as an object, its block holding other words.
    fn hold_world(c: &mut Cpu) {
        for (at, word) in [(0, CACHE), (4, 0x51), (8, 0x52)] {
            c.bus.write32(WORLD + at, word);
        }
        crate::difftest::hold_live::<World>(c, WORLD);
    }

    /// Two sections (1 and 0xff) with every row of their tables; the reference for `index` names an
    /// address of its own, with a count of users below it.
    fn loaded_world() -> Box<Cpu> {
        let mut c = Cpu::detached();
        c.g[GP][0] = u64::from(GAME_GP);
        c.bus.write32(GAME_GP + 0x16c8, WORLD);
        hold_world(&mut c);
        c.bus.write32(CACHE + 8, TABLES);
        for (n, section) in [1, 0xff].into_iter().enumerate() {
            let table = TABLE + 0x100 * n as u32;
            c.bus.write32(TABLES + 4 * section, table);
            for row in 0..28 {
                let references = REFERENCES + 0x400 * n as u32 + 0x20 * row;
                c.bus.write32(table + 4 + 8 * row, references);
                for index in 0..4 {
                    let address = expected(section, row, index);
                    c.bus
                        .write32(references + 4 * index, (address << 6) | (0x5a + index));
                }
            }
        }
        c
    }

    fn expected(section: u32, row: u32, index: u32) -> u32 {
        0x0100_0000 + (section << 12) + (row << 4) + (index << 2)
    }

    #[test]
    fn layout() {
        World::check_layout();
        assert_eq!(World::SIZE, 0x18);
    }

    #[test]
    fn the_parts_of_the_loaded_world() {
        let mut c = loaded_world();
        assert_eq!(current_world(&mut c), WORLD);
        assert_eq!(current_cache(&mut c), CACHE);
        assert_eq!(world_script_cache(&mut c, WORLD), 0x51);
        assert_eq!(world_painter_man(&mut c, WORLD), 0x52);
        c.flush_objects();
        assert_eq!(c.bus.read32(WORLD), CACHE);
    }

    /// Reading makes no object: without one the bytes answer, at any address.
    #[test]
    fn a_world_is_an_object_from_its_first_write_to_its_release() {
        const OTHER: u32 = WORLD + 0x100;
        let mut c = Cpu::detached();
        for (at, cache) in [(0, 0x11), (WORLD, 0x22), (OTHER, 0x33)] {
            c.bus.write32(at, cache);
            assert_eq!(world_cache(&mut c, at), cache);
            assert!(c.live_object::<World>(at).is_none());
        }
        c.object::<World>(WORLD).cache = CACHE;
        assert_eq!(world_cache(&mut c, WORLD), CACHE);
        assert_eq!(c.bus.read32(WORLD), 0x22);
        assert_eq!(world_cache(&mut c, OTHER), 0x33);

        c.release_object(WORLD);
        assert!(c.live_object::<World>(WORLD).is_none());
        // The next owner of the block.
        c.bus.write32(WORLD, 0x44);
        assert_eq!(world_cache(&mut c, WORLD), 0x44);
        c.flush_objects();
        assert_eq!(c.bus.read32(WORLD), 0x44);
        c.object::<World>(WORLD).script_cache = 0x55;
        assert_eq!(world_cache(&mut c, WORLD), 0x44);
    }

    #[test]
    fn a_handle_names_the_entry_of_its_section_kind_and_index() {
        let mut c = loaded_world();
        for (kind, row) in [
            (Resource::Material, 0),
            (Resource::Patch, 1),
            (Resource::Model, 2),
            (Resource::Instance, 3),
            (Resource::Kind4, 4),
            (Resource::Spline, 8),
            (Resource::Kind12, 12),
        ] {
            for (section, index) in [(1, 0), (1, 3), (0xff, 0), (0xff, 2)] {
                let found = resource(&mut c, CACHE, kind, (index << 8) | section);
                assert_eq!(found, expected(section, row, index), "{kind:?}");
            }
        }
        assert_eq!(find_instance(&mut c, 0x201), expected(1, 3, 2));
        assert_eq!(find_patch(&mut c, 0x201), expected(1, 1, 2));
        let model = world_resource(&mut c, WORLD, Resource::Model, 0x201);
        assert_eq!(model, expected(1, 2, 2));
    }

    #[test]
    fn a_missing_section_or_entry_has_no_address() {
        let mut c = loaded_world();
        // What a missing section would be read through.
        c.bus.write32(0x1c, REFERENCES);
        assert_eq!(find_instance(&mut c, 0x002), 0);
        c.bus.write32(REFERENCES + 0x20 * 3 + 4, 0xff);
        assert_eq!(find_instance(&mut c, 0x101), 0);
    }

    /// Section `section` in state `state`, hull `hull` in state `slot`, every other one off.
    fn loaded(section: u8, state: u32, hull: i16, slot: u32) -> (bool, bool) {
        let mut c = Cpu::detached();
        loaded_in(&mut c, section, state, hull, slot)
    }

    fn loaded_in(c: &mut Cpu, section: u8, state: u32, hull: i16, slot: u32) -> (bool, bool) {
        let at = CACHE + 0x24 + 8 * u32::from(section);
        c.bus.write32(at, state);
        let at = (CACHE + 0x3f0).wrapping_add((i32::from(hull) * 0x18) as u32);
        c.bus.write32(at, slot);
        c.bus.write8(ITEM + 0x7d, section);
        c.bus.write16(ITEM + 0x7e, hull as u16);
        c.bus.write8(ITEM + 0x155, section);
        c.bus.write16(ITEM + 0x156, hull as u16);
        (
            instance_loaded(c, CACHE, ITEM),
            patch_loaded(c, CACHE, ITEM),
        )
    }

    #[test]
    fn data_is_loaded_with_its_section_on_and_its_hull_resident() {
        assert_eq!(loaded(5, 6, 9, 3), (true, true));
        assert_eq!(loaded(5, 5, 9, 3), (false, false));
        assert_eq!(loaded(5, 6, 9, 2), (false, false));
    }

    #[test]
    fn only_instances_have_a_section_that_is_always_on() {
        assert_eq!(loaded(0xff, 0, 9, 0), (true, false));
    }

    #[test]
    fn only_patches_need_a_hull_that_is_not_negative() {
        assert_eq!(loaded(5, 6, -2, 3), (true, false));
        // The word belongs to the stream reader, and the live one answers.
        let mut c = Cpu::detached();
        for (size, instance) in [(3, true), (0, false)] {
            reader_mut(&mut c, stream_reader(CACHE)).size = size;
            let memory = 3 - size as u32;
            assert_eq!(loaded_in(&mut c, 5, 6, -2, memory), (instance, false));
        }
    }
}
