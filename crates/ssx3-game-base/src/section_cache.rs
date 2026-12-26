//! The world's section cache (`cWorldCache`), for the code outside the world crate: the views its
//! streamer follows, the pace of its reader, and what its file and tables say of a section.
//!
//! Two parts of the cache have methods of their own and are passed by address: the streamer, which
//! decides what to load, and the stream reader, which loads it.

use ssx3_ee_rt::Cpu;

use crate::ps2f::{FpuF32, VuF32};
use crate::world::{Resource, TABLE_ROW_SIZE, TABLE_ROWS};

/// The section file (`.sdb`).
const FILE: u32 = 0x00;
/// The table of the resources that belong to no section.
const SHARED_TABLE: u32 = 0x04;
const STREAMER: u32 = 0x10;
const SECTION_STATES: u32 = 0x24;
const SECTION_STATE_SIZE: u32 = 8;
const STREAM_READER: u32 = 0x300;
const READER_THROTTLED: u32 = 0x3d4;

/// The state of a section that is resident and switched on.
const SECTION_ACTIVE: u32 = 6;

// A view, in the streamer.
const VIEWS: u32 = 0x240;
pub const VIEW_SIZE: u32 = 0x50;
const VIEW_IN_USE: u32 = 0x00;
const VIEW_STALE: u32 = 0x04;
const VIEW_FRAME: u32 = 0x08;
const VIEW_CENTRE: u32 = 0x10;
const VIEW_BOX_MIN: u32 = 0x20;
const VIEW_BOX_MAX: u32 = 0x30;
const VIEW_RADIUS: u32 = 0x40;
const VIEW_CLEARANCE: u32 = 0x44;
const VIEW_CLEARANCE_ALL: u32 = 0x48;

/// The section descriptions in the file, and in each the number of its instances.
const FILE_SECTIONS: u32 = 0x14;
const FILE_SECTION_SIZE: u32 = 0x58;
const FILE_INSTANCE_COUNT: u32 = 0x26;

/// The section streamer of `cache`: `this` of the `cWorldCache_Streamer*` methods.
pub fn streamer(cache: u32) -> u32 {
    cache.wrapping_add(STREAMER)
}

/// The stream reader of `cache`: `this` of the `cStreamMan_*` methods.
pub fn stream_reader(cache: u32) -> u32 {
    cache.wrapping_add(STREAM_READER)
}

fn view_at(streamer: u32, view: u32) -> u32 {
    let views = streamer.wrapping_add(VIEWS);
    views.wrapping_add(view.wrapping_mul(VIEW_SIZE))
}

/// Whether the streamer loads what is around `view` (0 or 1).
pub fn view_in_use(c: &mut Cpu, cache: u32, view: u32) -> bool {
    let at = view_at(streamer(cache), view);
    c.bus.read32(at.wrapping_add(VIEW_IN_USE)) != 0
}

pub fn set_view_in_use(c: &mut Cpu, cache: u32, view: u32, in_use: bool) {
    let at = view_at(streamer(cache), view);
    c.bus
        .write32(at.wrapping_add(VIEW_IN_USE), u32::from(in_use));
}

/// Moves `view` of `streamer` to `centre`. What was measured from its old place is cleared, and the
/// view waits for the streamer's next update.
///
/// The original reads the centre from memory again after storing it in the view. That is the same
/// as long as the centre does not lie in the cache, and no caller passes one that does.
pub fn move_view(c: &mut Cpu, streamer: u32, view: u32, centre: [VuF32; 4], radius: FpuF32) {
    let at = view_at(streamer, view);
    let r = VuF32(radius.0);
    let [x, y, z, w] = centre;
    let zero = VuF32::ZERO;
    let min = [x - r, y - r, z - r, w - zero];
    let max = [x + r, y + r, z + r, w + zero];
    write_vector(c, at.wrapping_add(VIEW_CENTRE), centre);
    write_vector(c, at.wrapping_add(VIEW_BOX_MIN), min);
    write_vector(c, at.wrapping_add(VIEW_BOX_MAX), max);
    let clamped = radius.max(FpuF32::ZERO);
    c.bus.write32(at.wrapping_add(VIEW_RADIUS), clamped.0);
    c.bus.write32(at.wrapping_add(VIEW_STALE), 1);
    c.bus.write32(at.wrapping_add(VIEW_FRAME), 0);
    c.bus.write32(at.wrapping_add(VIEW_CLEARANCE), 0);
    c.bus.write32(at.wrapping_add(VIEW_CLEARANCE_ALL), 0);
}

fn write_vector(c: &mut Cpu, at: u32, v: [VuF32; 4]) {
    let q = v.iter().rev().fold(0, |q, x| q << 32 | u128::from(x.0));
    c.bus.write128(at, q);
}

/// Whether the reader spreads its work: one chunk at a time and a wait after it, as in play, or
/// every chunk that is there, as while loading.
pub fn set_reader_throttled(c: &mut Cpu, cache: u32, throttled: bool) {
    let at = cache.wrapping_add(READER_THROTTLED);
    c.bus.write32(at, u32::from(throttled));
}

/// Whether `section` is resident and switched on.
pub fn section_active(c: &mut Cpu, cache: u32, section: u32) -> bool {
    let states = cache.wrapping_add(SECTION_STATES);
    let at = states.wrapping_add(section.wrapping_mul(SECTION_STATE_SIZE));
    c.bus.read32(at) == SECTION_ACTIVE
}

/// How many instances `section` has, by the section file: loaded or not.
pub fn instance_count(c: &mut Cpu, cache: u32, section: u32) -> i16 {
    let file = c.bus.read32(cache.wrapping_add(FILE));
    let sections = c.bus.read32(file.wrapping_add(FILE_SECTIONS));
    let description = sections.wrapping_add(section.wrapping_mul(FILE_SECTION_SIZE));
    c.bus.read16(description.wrapping_add(FILE_INSTANCE_COUNT)) as i16
}

/// The references to the textures that belong to no section, and their count.
pub fn shared_textures(c: &mut Cpu, cache: u32) -> (u32, u32) {
    let table = c.bus.read32(cache.wrapping_add(SHARED_TABLE));
    let row = table.wrapping_add(TABLE_ROWS + Resource::Texture as u32 * TABLE_ROW_SIZE);
    let count = c.bus.read32(row.wrapping_add(4));
    (c.bus.read32(row), count)
}
