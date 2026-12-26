//! The section cache of a world for the tests of what finds an instance by its handle: four
//! sections, and the first thirteen kinds of a section table's 28, up to the last one the lookup is
//! asked for. Every row has its own four references, so a wrong section, kind or index shows.
//! The seed's digits say what is missing, so every case comes up.

use crate::difftest::{Rng, hold_live};
use ssx3_ee_rt::Cpu;
use ssx3_game_base::world::World;

const SECTIONS: u32 = 4;
const KINDS: u32 = 13;
const INSTANCE: u32 = 3;
const INDICES: u32 = 4;

const TABLE_SIZE: u32 = 4 + 8 * KINDS;
const ROW_SIZE: u32 = 4 * INDICES;

const CACHE: u32 = 0x40;
const TABLE_LIST: u32 = 0x80;
const TABLES: u32 = 0x100;
const REFERENCES: u32 = TABLES + TABLE_SIZE * SECTIONS;

/// Put a live world and its cache at `at` (0x600 bytes). `instance` gives the address of the
/// instance at (section, index). In one seed of five every section has its table, in the others one
/// has none; in every section one reference is empty.
pub(crate) fn install(
    c: &mut Cpu,
    r: &mut Rng,
    seed: u32,
    at: u32,
    mut instance: impl FnMut(&mut Rng, u32, u32) -> u32,
) {
    let missing = seed / (SECTIONS * INDICES) % (SECTIONS + 1);
    let empty = seed / (SECTIONS * INDICES * (SECTIONS + 1));
    c.bus.write32(at, at + CACHE);
    c.bus.write32(at + CACHE + 8, at + TABLE_LIST);
    for section in 0..SECTIONS {
        let table = at + TABLES + TABLE_SIZE * section;
        let listed = if section == missing { 0 } else { table };
        c.bus.write32(at + TABLE_LIST + 4 * section, listed);
        for kind in 0..KINDS {
            let row = at + REFERENCES + ROW_SIZE * (SECTIONS * kind + section);
            c.bus.write32(table + 4 + 8 * kind, row);
            c.bus.write32(table + 8 + 8 * kind, INDICES);
            for index in 0..INDICES {
                let users = r.next_u32() & 0xff;
                let address = if kind != INSTANCE {
                    r.next_u32() | 4
                } else if (section + index + empty).is_multiple_of(INDICES) {
                    0
                } else {
                    instance(r, section, index)
                };
                c.bus.write32(row + 4 * index, (address >> 2) << 8 | users);
            }
        }
    }
    hold_live::<World>(c, at);
}

/// The handle of an instance: each of them in turn.
pub(crate) fn handle(seed: u32) -> u32 {
    seed % SECTIONS | seed / SECTIONS % INDICES << 8
}
