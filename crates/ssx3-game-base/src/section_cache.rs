//! The world's section cache (`cWorldCache`): what a course is streamed in with. It is three objects
//! in one block, each with methods of its own: the cache, whose tables list the resources that are
//! loaded; the streamer, which decides what to load from the views it follows; and the stream
//! reader, which loads it.
//!
//! The states of the sections (in the streamer) and the slots of the hulls, the pages of memory a
//! section's data comes in with, are typed arrays of the streamer and the cache. The culling loops
//! ask for both per item ([`section_active`], [`hull_resident`]), and the renderer's shadow casters
//! read them from the frame snapshot: the cache and the streamer are snapshot objects.

use ssx3_ee_rt::Cpu;

use crate::ps2f::{FpuF32, VuF32, floats};
use crate::world::Resource;

const STREAMER: u32 = 0x10;
const STREAM_READER: u32 = 0x300;
pub const VIEW_SIZE: u32 = 0x50;

/// The states of the sections, from the streamer's start: a state and a priority each.
pub const SECTION_STATES: u32 = 0x14;
pub const SECTION_STATE_SIZE: u32 = 8;
/// How many sections there is room for.
pub const MAX_SECTIONS: u32 = 64;
/// The state of a section that is resident and switched on.
const SECTION_ACTIVE: u32 = 6;

/// The slots of the hulls, from the cache's start. The first word of a slot is its state.
pub const HULL_SLOTS: u32 = 0x3f0;
pub const HULL_SLOT_SIZE: u32 = 0x18;
/// How many hulls there is room for.
pub const MAX_HULLS: u32 = 256;
/// The state of a hull whose data is in memory.
const HULL_RESIDENT: u32 = 3;

/// The section descriptions in the file, and in each the number of its instances.
pub const FILE_SECTIONS: u32 = 0x14;
pub const FILE_SECTION_SIZE: u32 = 0x58;
const FILE_INSTANCE_COUNT: u32 = 0x26;

ssx3_ee_rt::guest_record! {
    /// A section's streaming state.
    pub struct SectionState: 0x8 {
        0x0 =>
            /// 0 unloaded, 1 load requested, 2 loading (its hull pending), 3 loaded and idle,
            /// 4 unloading, 5 resident, 6 resident and on.
            pub state: u32,
        0x4 =>
            /// How near the views are.
            pub priority: f32,
    }
}

ssx3_ee_rt::guest_record! {
    /// A hull's slot: the page its data comes in with.
    pub struct HullSlot: 0x18 {
        0x00 =>
            /// 0 free, 1 wanted, 2 loading, 3 resident, 4 releasing.
            pub state: u32,
        0x04 =>
            /// Whether it stays whatever its priority.
            pub pinned: u32,
        0x08 =>
            /// Its `cHullPage` while it loads or is resident, or 0.
            pub page: u32,
        0x0c =>
            /// The highest wanted slot loads first.
            pub priority: f32,
        0x10 =>
            /// The frame it was last asked for.
            pub last_use: u32,
        0x14 =>
            /// The frame it may be released from.
            pub release_frame: u32,
    }
}

ssx3_ee_rt::guest_struct! {
    /// The cache itself (`cWorldCache`), without its streamer and its reader.
    pub struct SectionCache: 0x1c00 {
        0x000 =>
        /// The section file (`.sdb`), in memory.
        pub file: u32,
        0x004 =>
        /// The table of the resources that belong to no section.
        pub shared_table: u32,
        0x008 =>
        /// A pointer to each section's table, 0 while it has none. Plugins read it:
        /// [`set_section_tables`].
        pub section_tables: u32,
        0x00c => pub memory_manager: u32,
        0x3e8 =>
        /// What turns the data of a chunk into a resource (`cPS2ChunkResolve`).
        pub resolver: u32,
        0x3ec => pub hull_count: u32,
        0x1bf0 =>
        /// How many frames a hull stays after it was last asked for.
        pub hull_lifetime: u32,
        0x3f0 =>
        /// The hulls' slots.
        pub hull_slots: [HullSlot; MAX_HULLS as usize],
    }
    skip [(0x10, 0x3d8)]
    snapshot: true
}

ssx3_ee_rt::guest_record! {
    /// What the streamer keeps loaded for one camera: the hulls within `radius` of `centre`.
    pub struct StreamView: 0x50 {
        0x00 => pub in_use: u32,
        0x04 =>
        /// 1 from a move to the next update.
        pub stale: u32,
        0x08 =>
        /// The frame of the last update.
        pub frame: u32,
        0x10 => pub centre: [f32; 4],
        0x20 => pub box_min: [f32; 4],
        0x30 => pub box_max: [f32; 4],
        0x40 => pub radius: f32,
        0x44 =>
        /// The distance to the nearest hull that is not loaded, of the sections that are on.
        pub clearance: f32,
        0x48 =>
        /// The same for the sections that are loaded, on or not.
        pub clearance_all: f32,
    }
}

ssx3_ee_rt::guest_struct! {
    /// The section streamer (`cWorldView`), without the states of its sections.
    pub struct Streamer: 0x2f0 {
        0x000 => pub cache: u32,
        0x004 =>
        /// The section file; 0 while none is attached. Plugins read it: [`set_streamer_file`].
        pub file: u32,
        0x008 => pub sections: u32,
        0x00c => pub nodes: u32,
        0x010 => pub hulls: u32,
        0x014 =>
        /// The sections' states.
        pub section_states: [SectionState; MAX_SECTIONS as usize],
        0x220 =>
        /// The box around the first section.
        pub bounds_min: [f32; 4],
        0x230 => pub bounds_max: [f32; 4],
        0x240 => pub views: [StreamView; 2],
        0x2e0 =>
        /// How many sections are loaded, and how many of them are on.
        pub loaded_sections: u32,
        0x2e4 => pub active_sections: u32,
    }
    snapshot: true
}

ssx3_ee_rt::guest_struct! {
    /// The stream reader (`cStreamMan`): it reads one hull at a time, in chunks that hold a resource
    /// each. A chunk's header and data can be split between two reads.
    pub struct StreamReader: 0xe8 {
        0x00 => pub cache: u32,
        0x04 =>
        /// The name of the stream file.
        pub name: [u8; 0x80],
        0x84 => pub file_buffer: u32,
        0x88 => pub file: u32,
        0x8c => pub unpack_buffer: u32,
        0x90 =>
        /// 1 while a hull is being read.
        pub active: u32,
        0x94 =>
        /// The hull being read, or -1.
        pub hull: i32,
        0x98 =>
        /// Its chunks that are still to come.
        pub chunks_left: u32,
        0x9c => pub request: u32,
        0xa0 =>
        /// The start of a header whose rest is in the next read, and its length.
        pub partial_len: i32,
        0xa4 => pub partial_header: [u8; 8],
        0xac =>
        /// 1 when there was no memory for the chunk: it is asked for again.
        pub retry: u32,
        0xb0 =>
        /// The bytes that are read but not used yet.
        pub bytes_left: i32,
        0xb4 => pub cursor: u32,
        0xb8 =>
        /// The chunk's resource kind and handle, and how much of its data is still to come.
        pub kind: u32,
        0xbc => pub handle: u32,
        0xc0 => pub size: i32,
        0xc4 => pub resolve_empty: u32,
        0xc8 =>
        /// 1 when the chunk's data is kept, 0 when it is skipped.
        pub copying: u32,
        0xcc => pub allocation: u32,
        0xd0 => pub destination: u32,
        0xd4 =>
        /// 1 in play: one chunk at a time and a wait after it.
        pub throttled: u32,
        0xd8 => pub rate: u32,
        0xdc => pub interval: f32,
        0xe0 => pub wait: f32,
        0xe4 => pub last_tick: u32,
    }
}

impl StreamReader {
    // Offsets of what callees get by address.
    pub const NAME: u32 = 0x04;
    pub const NAME_SIZE: u32 = 0x80;
    pub const BYTES_LEFT: u32 = 0xb0;
    pub const CURSOR: u32 = 0xb4;
}

/// The section streamer of `cache`: `this` of the `cWorldCache_Streamer*` methods.
pub fn streamer(cache: u32) -> u32 {
    cache.wrapping_add(STREAMER)
}

/// The stream reader of `cache`: `this` of the `cStreamMan_*` methods.
pub fn stream_reader(cache: u32) -> u32 {
    cache.wrapping_add(STREAM_READER)
}

/// Which of the three is an object at `addr`. All begin with a pointer: only the address tells them
/// apart, and one adopted at another's address would write its bytes over it.
fn live_at(c: &mut Cpu, addr: u32) -> [bool; 3] {
    [
        c.live_object::<SectionCache>(addr).is_some(),
        c.live_object::<Streamer>(addr).is_some(),
        c.live_object::<StreamReader>(addr).is_some(),
    ]
}

/// The cache at `cache`, to change.
pub fn cache_mut(c: &mut Cpu, cache: u32) -> &mut SectionCache {
    debug_assert!(matches!(live_at(c, cache), [_, false, false]));
    c.object(cache)
}

/// The streamer at `streamer`, to change.
pub fn streamer_mut(c: &mut Cpu, streamer: u32) -> &mut Streamer {
    debug_assert!(matches!(live_at(c, streamer), [false, _, false]));
    c.object(streamer)
}

/// Sets [`SectionCache::section_tables`], in guest RAM too. Plugins find a loaded course's objects by
/// it: they read the word at `cache + 8` from their hooks. Freeing the tables leaves it as it is, as
/// the original does.
pub fn set_section_tables(c: &mut Cpu, cache: u32, tables: u32) {
    cache_mut(c, cache).section_tables = tables;
    c.sync_object(cache);
}

/// Sets [`Streamer::file`], in guest RAM too. Plugins find a loaded course's section file by it: they
/// read the word at `cache + 0x14` from their hooks. Freeing the file leaves it as it is, as the
/// original does.
pub fn set_streamer_file(c: &mut Cpu, streamer: u32, file: u32) {
    streamer_mut(c, streamer).file = file;
    c.sync_object(streamer);
}

/// The reader at `reader`, to change.
pub fn reader_mut(c: &mut Cpu, reader: u32) -> &mut StreamReader {
    debug_assert!(matches!(live_at(c, reader), [false, false, _]));
    c.object(reader)
}

/// Whether the streamer loads what is around `view` (0 or 1).
pub fn view_in_use(c: &mut Cpu, cache: u32, view: u32) -> bool {
    c.read_object::<Streamer, _>(streamer(cache), |s| s.views[view as usize].in_use != 0)
}

pub fn set_view_in_use(c: &mut Cpu, cache: u32, view: u32, in_use: bool) {
    streamer_mut(c, streamer(cache)).views[view as usize].in_use = u32::from(in_use);
}

/// Moves `view` of `streamer` to `centre`. What was measured from its old place is cleared, and the
/// view waits for the streamer's next update.
///
/// The original reads the centre from memory again after storing it in the view. That is the same
/// as long as the centre does not lie in the cache, and no caller passes one that does.
pub fn move_view(c: &mut Cpu, streamer: u32, view: u32, centre: [VuF32; 4], radius: FpuF32) {
    let r = VuF32(radius.0);
    let [x, y, z, w] = centre;
    let zero = VuF32::ZERO;
    let view = &mut streamer_mut(c, streamer).views[view as usize];
    view.centre = floats(centre);
    view.box_min = floats([x - r, y - r, z - r, w - zero]);
    view.box_max = floats([x + r, y + r, z + r, w + zero]);
    view.radius = radius.max(FpuF32::ZERO).to_f32();
    view.stale = 1;
    view.frame = 0;
    view.clearance = 0.0;
    view.clearance_all = 0.0;
}

/// Whether the reader spreads its work: one chunk at a time and a wait after it, as in play, or
/// every chunk that is there, as while loading.
pub fn set_reader_throttled(c: &mut Cpu, cache: u32, throttled: bool) {
    reader_mut(c, stream_reader(cache)).throttled = u32::from(throttled);
}

/// Whether `section` is resident and switched on.
///
/// The numbers in the game's files are in range, but the original doesn't check them. The words around
/// the states belong to the typed objects, so a number out of range is read through those.
pub fn section_active(c: &mut Cpu, cache: u32, section: u32) -> bool {
    let state = if section < MAX_SECTIONS {
        section_state(c, cache, section).state
    } else {
        let at = section_state_address(cache, section);
        c.peek_span(at, 4, |c| c.bus.read32(at))
    };
    state == SECTION_ACTIVE
}

/// Where the state of `section` is: its streamer's `section_states[section]`.
pub fn section_state_address(cache: u32, section: u32) -> u32 {
    streamer(cache)
        .wrapping_add(SECTION_STATES)
        .wrapping_add(section.wrapping_mul(SECTION_STATE_SIZE))
}

/// The state of `section` (below [`MAX_SECTIONS`]): the typed streamer's when one lives at
/// `streamer(cache)`, else the guest words (a fixture's). It never loads the whole streamer.
pub fn section_state(c: &mut Cpu, cache: u32, section: u32) -> SectionState {
    if let Some(st) = c.live_object::<Streamer>(streamer(cache)) {
        return st.section_states[section as usize];
    }
    let at = section_state_address(cache, section);
    let bytes = c.bus.read_bytes(at, SECTION_STATE_SIZE as usize);
    <SectionState as ssx3_ee_rt::guest_struct::GuestField>::from_le(&bytes)
}

/// Change the state of `section` (below [`MAX_SECTIONS`]), as [`section_state`] reads it.
pub fn with_section_state<R>(
    c: &mut Cpu,
    cache: u32,
    section: u32,
    f: impl FnOnce(&mut SectionState) -> R,
) -> R {
    let st = streamer(cache);
    if c.live_object::<Streamer>(st).is_some() {
        return c.with_view::<Streamer, R>(st, |st| f(&mut st.section_states[section as usize]));
    }
    let mut v = section_state(c, cache, section);
    let r = f(&mut v);
    let mut bytes = [0u8; SECTION_STATE_SIZE as usize];
    ssx3_ee_rt::guest_struct::GuestField::to_le(&v, &mut bytes);
    c.bus
        .write_bytes(section_state_address(cache, section), &bytes);
    r
}

/// Whether the data of `hull` is in memory. Not checked either, see [`section_active`].
pub fn hull_resident(c: &mut Cpu, cache: u32, hull: i16) -> bool {
    let hull = i32::from(hull) as u32;
    let state = if hull < MAX_HULLS {
        hull_slot(c, cache, hull).state
    } else {
        let at = hull_slot_address(cache, hull);
        c.peek_span(at, 4, |c| c.bus.read32(at))
    };
    state == HULL_RESIDENT
}

/// Where the slot of `hull` is: the cache's `hull_slots[hull]`.
pub fn hull_slot_address(cache: u32, hull: u32) -> u32 {
    cache
        .wrapping_add(HULL_SLOTS)
        .wrapping_add(hull.wrapping_mul(HULL_SLOT_SIZE))
}

/// The slot of `hull` (below [`MAX_HULLS`]): the typed cache's when one lives at `cache`, else the
/// guest words (a fixture's). It never loads the whole cache.
pub fn hull_slot(c: &mut Cpu, cache: u32, hull: u32) -> HullSlot {
    if let Some(sc) = c.live_object::<SectionCache>(cache) {
        return sc.hull_slots[hull as usize];
    }
    let at = hull_slot_address(cache, hull);
    let bytes = c.bus.read_bytes(at, HULL_SLOT_SIZE as usize);
    <HullSlot as ssx3_ee_rt::guest_struct::GuestField>::from_le(&bytes)
}

/// Change the slot of `hull` (below [`MAX_HULLS`]), as [`hull_slot`] reads it.
pub fn with_hull_slot<R>(
    c: &mut Cpu,
    cache: u32,
    hull: u32,
    f: impl FnOnce(&mut HullSlot) -> R,
) -> R {
    if c.live_object::<SectionCache>(cache).is_some() {
        return c.with_view::<SectionCache, R>(cache, |sc| f(&mut sc.hull_slots[hull as usize]));
    }
    let mut v = hull_slot(c, cache, hull);
    let r = f(&mut v);
    let mut bytes = [0u8; HULL_SLOT_SIZE as usize];
    ssx3_ee_rt::guest_struct::GuestField::to_le(&v, &mut bytes);
    c.bus.write_bytes(hull_slot_address(cache, hull), &bytes);
    r
}

/// How many instances `section` has, by the section file: loaded or not.
pub fn instance_count(c: &mut Cpu, cache: u32, section: u32) -> i16 {
    let file = c.read_object::<SectionCache, _>(cache, |s| s.file);
    let sections = c.bus.read32(file.wrapping_add(FILE_SECTIONS));
    let description = sections.wrapping_add(section.wrapping_mul(FILE_SECTION_SIZE));
    c.bus.read16(description.wrapping_add(FILE_INSTANCE_COUNT)) as i16
}

/// The references to the textures that belong to no section, and their count.
pub fn shared_textures(c: &mut Cpu, cache: u32) -> (u32, u32) {
    let table = c.read_object::<SectionCache, _>(cache, |s| s.shared_table);
    let (references, count) = crate::world_tables::row(c, table, Resource::Texture as u32);
    (references, count as u32)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::adopt_stale;
    use crate::ps2f::lanes;

    const CACHE: u32 = 0x0010_0000;
    const FILE: u32 = 0x0011_0000;
    const SECTIONS: u32 = 0x0012_0000;
    const TABLE: u32 = 0x0013_0000;
    const STATES: u32 = CACHE + 0x24;
    const HULLS: u32 = CACHE + 0x3f0;

    #[test]
    fn layout() {
        SectionCache::check_layout();
        Streamer::check_layout();
        StreamReader::check_layout();
        assert_eq!((MAX_SECTIONS, MAX_HULLS), (64, 256));
    }

    /// The three as live objects, whose words in RAM are wrong.
    fn live_cache() -> Box<Cpu> {
        let mut c = Cpu::detached();
        c.bus.write32(CACHE, FILE);
        c.bus.write32(CACHE + 4, TABLE);
        c.bus.write32(STATES + 8, SECTION_ACTIVE);
        c.bus.write32(FILE + FILE_SECTIONS, SECTIONS);
        let description = SECTIONS + 2 * FILE_SECTION_SIZE;
        c.bus
            .write16(description + FILE_INSTANCE_COUNT, -3i16 as u16);
        let row = TABLE + crate::world_tables::row_offset(Resource::Texture as u32);
        c.bus.write32(row, 0x51);
        c.bus.write32(row + 4, 0x52);
        adopt_stale::<SectionCache>(&mut c, CACHE);
        adopt_stale::<Streamer>(&mut c, streamer(CACHE));
        adopt_stale::<StreamReader>(&mut c, stream_reader(CACHE));
        c
    }

    #[test]
    fn what_other_code_asks_for() {
        let mut c = live_cache();
        assert_eq!(instance_count(&mut c, CACHE, 2), -3);
        assert_eq!(shared_textures(&mut c, CACHE), (0x51, 0x52));
        assert!(section_active(&mut c, CACHE, 1));
        assert!(!section_active(&mut c, CACHE, 0));
        for view in [0, 1] {
            assert!(!view_in_use(&mut c, CACHE, view));
            set_view_in_use(&mut c, CACHE, view, true);
            assert!(view_in_use(&mut c, CACHE, view));
        }
        set_view_in_use(&mut c, CACHE, 0, false);
        assert!(!view_in_use(&mut c, CACHE, 0));
        for throttled in [true, false] {
            set_reader_throttled(&mut c, CACHE, throttled);
            let reader = stream_reader(CACHE);
            let word = c.read_object::<StreamReader, _>(reader, |r| r.throttled);
            assert_eq!(word, u32::from(throttled));
        }
        c.flush_objects();
        assert_eq!(c.bus.read32(CACHE), FILE);
        assert_eq!(c.bus.read32(STATES + 8), SECTION_ACTIVE);
        assert_eq!(c.bus.read32(CACHE + 0x10 + 0x290), 1);
    }

    /// The two arrays are nobody's: they change under the live objects, and the next owner of the
    /// block finds its own.
    #[test]
    fn the_arrays_stay_in_memory() {
        let mut c = live_cache();
        c.note_block(CACHE, SectionCache::SIZE);
        let words = [
            (STATES, 6),
            (STATES + 8 * 63, 6),
            (HULLS, 3),
            (HULLS + 0x18 * 255, 3),
        ];
        let answers = |c: &mut Cpu| {
            [
                section_active(c, CACHE, 0),
                section_active(c, CACHE, 63),
                hull_resident(c, CACHE, 0),
                hull_resident(c, CACHE, 255),
            ]
        };
        assert_eq!(answers(&mut c), [false; 4]);
        for (at, state) in words {
            c.bus.write32(at, state);
        }
        assert_eq!(answers(&mut c), [true; 4]);
        c.flush_objects();
        assert_eq!(answers(&mut c), [true; 4]);

        c.free_block(CACHE);
        for (at, _) in words {
            c.bus.write32(at, 1);
        }
        c.note_block(CACHE, SectionCache::SIZE);
        cache_mut(&mut c, CACHE).file = FILE;
        streamer_mut(&mut c, streamer(CACHE)).cache = CACHE;
        reader_mut(&mut c, stream_reader(CACHE)).cache = CACHE;
        assert_eq!(answers(&mut c), [false; 4]);
        c.flush_objects();
        for (at, _) in words {
            assert_eq!(c.bus.read32(at), 1);
        }
    }

    /// Numbers before the first and past the last ask for words of the typed objects.
    #[test]
    fn words_beside_the_arrays_come_from_the_live_objects() {
        let mut c = live_cache();
        let (s, r) = (streamer(CACHE), stream_reader(CACHE));
        // What memory holds there would say yes.
        c.bus.write32(CACHE + 0x1c, 6);
        c.bus.write32(CACHE + 0x3c0, 3);
        c.bus.write32(CACHE + 0x3d8, 3);
        streamer_mut(&mut c, s).nodes = 5;
        assert!(!section_active(&mut c, CACHE, u32::MAX));
        assert!(!hull_resident(&mut c, CACHE, -2));
        assert!(!hull_resident(&mut c, CACHE, -1));
        c.bus.write32(CACHE + 0x1c, 0);
        c.bus.write32(CACHE + 0x3c0, 0);
        c.bus.write32(CACHE + 0x3d8, 0);
        streamer_mut(&mut c, s).nodes = 6;
        reader_mut(&mut c, r).size = 3;
        assert!(section_active(&mut c, CACHE, u32::MAX));
        assert!(hull_resident(&mut c, CACHE, -2));
        assert!(!hull_resident(&mut c, CACHE, -1));
        reader_mut(&mut c, r).rate = 3;
        assert!(hull_resident(&mut c, CACHE, -1));
        streamer_mut(&mut c, s).bounds_min[1] = f32::from_bits(6);
        assert!(section_active(&mut c, CACHE, 66));
    }

    #[test]
    fn a_moved_view_waits_for_an_update() {
        let mut c = live_cache();
        let s = streamer(CACHE);
        let view = &mut streamer_mut(&mut c, s).views[1];
        (view.frame, view.clearance, view.clearance_all) = (7, 1.0, 2.0);
        let centre = lanes([1.0, 2.0, 3.0, 4.0]);
        move_view(&mut c, s, 1, centre, FpuF32::from_f32(0.5));
        let view = c.read_object::<Streamer, _>(s, |s| s.views[1]);
        assert_eq!(view.centre, [1.0, 2.0, 3.0, 4.0]);
        assert_eq!(view.box_min, [0.5, 1.5, 2.5, 4.0]);
        assert_eq!(view.box_max, [1.5, 2.5, 3.5, 4.0]);
        assert_eq!((view.stale, view.frame, view.radius), (1, 0, 0.5));
        assert_eq!((view.clearance, view.clearance_all), (0.0, 0.0));
    }

    /// Each of the three refuses the addresses of the other two.
    #[cfg(debug_assertions)]
    #[test]
    fn only_at_their_own_address() {
        let refused = |change: fn(&mut Cpu)| {
            let change = std::panic::AssertUnwindSafe(change);
            std::panic::catch_unwind(move || change(&mut live_cache())).is_err()
        };
        assert!(!refused(|c| _ = cache_mut(c, CACHE)));
        assert!(refused(|c| _ = cache_mut(c, CACHE + STREAMER)));
        assert!(refused(|c| _ = cache_mut(c, CACHE + STREAM_READER)));
        assert!(!refused(|c| _ = streamer_mut(c, CACHE + STREAMER)));
        assert!(refused(|c| _ = streamer_mut(c, CACHE)));
        assert!(refused(|c| _ = streamer_mut(c, CACHE + STREAM_READER)));
        assert!(!refused(|c| _ = reader_mut(c, CACHE + STREAM_READER)));
        assert!(refused(|c| _ = reader_mut(c, CACHE)));
        assert!(refused(|c| _ = reader_mut(c, CACHE + STREAMER)));
    }
}
