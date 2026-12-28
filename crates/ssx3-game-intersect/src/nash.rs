//! The game's spatial hash (`Nash`), as the rest of the game uses it: an item goes in with its box
//! and comes out with the same box.
//!
//! The hash has eight roots, one for each combination of signs of a cell's coordinates. A root
//! holds a tree of cells, and a cell three lists of items. The hash is typed
//! (`ssx3_game_base::nash::NashHash`): its count of removals is changed through `with_hash`.

use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_game_base::call::Unwound;
use ssx3_game_base::nash::with_hash;

use crate::aifwddiff::{
    Key, SPATIAL_HASH_INSERT, free_empty_table, gcall_wide, put_key, remove_from_table,
    root_address, spatial_key_from_aabb_value,
};

/// Test fixtures: how many items were ever removed (`NashHash::removals`).
#[cfg(test)]
const REMOVALS: u32 = 0xa0;

/// A key in guest memory: four words, aligned like the stack.
const KEY_SIZE: u32 = 0x10;
const KEY_ALIGN: u32 = 16;

/// The list of a cell that an item is in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum List {
    Instances = 0,
    Patches = 1,
    /// Everything else; the item says what it is.
    Others = 2,
}

/// Put `item` in the cell that holds its box, given as the bits of two corners.
pub fn insert(
    c: &mut Cpu,
    hash: u32,
    list: List,
    item: u64,
    min: [u32; 3],
    max: [u32; 3],
) -> Result<(), Unwound> {
    let key = spatial_key_from_aabb_value(c, min, max)?;
    let root = root_address(hash, key.signs());
    with_key(c, key, |c, key_at| {
        let args = [sx(root), list as u64, item, sx(key_at)];
        gcall_wide(c, SPATIAL_HASH_INSERT, args)
    })
}

/// Take `item` out of the cell that holds its box, and free the root's cells when none is left.
pub fn remove(
    c: &mut Cpu,
    hash: u32,
    list: List,
    item: u64,
    min: [u32; 3],
    max: [u32; 3],
) -> Result<(), Unwound> {
    // A reader that keeps a list of items compares the count to see whether the list is out of
    // date.
    with_hash(c, hash, |h| h.removals = h.removals.wrapping_add(1));
    let key = spatial_key_from_aabb_value(c, min, max)?;
    let octant = key.octant();
    with_key(c, key, |c, key_at| {
        remove_from_table(c, hash, octant, list as u64, item, key_at)
    })?;
    free_empty_table(c, hash, octant)
}

/// Lend `key` to a call by address, below the stack pointer. An unwind leaves the pointer there.
fn with_key(
    c: &mut Cpu,
    key: Key,
    f: impl FnOnce(&mut Cpu, u32) -> Result<(), Unwound>,
) -> Result<(), Unwound> {
    let stack = c.g[SP][0];
    let at = (stack as u32).wrapping_sub(KEY_SIZE) & !(KEY_ALIGN - 1);
    c.g[SP][0] = sx(at);
    put_key(c, at, key);
    f(c, at)?;
    c.g[SP][0] = stack;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::aifwddiff::get_key;
    use crate::difftest::fakes::{fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, fresh};

    const GATE: u32 = DATA + 0x8010;
    const MAGIC: u32 = 0x5e0a_0002;
    /// Whether the hash calls and `delete` return.
    const HASH_RETURNS: u32 = DATA + 0x8014;
    const DELETE_RETURNS: u32 = DATA + 0x8018;
    /// The table the root has when `SpatialHash_Remove` returns.
    const TABLE_AFTER: u32 = DATA + 0x801c;
    /// What `delete` was given.
    const DELETED: u32 = DATA + 0x8020;
    const HASH: u32 = DATA + 0x1_0000;
    const EMPTY: u32 = DATA + 0x1_1000;
    const OCCUPIED: u32 = DATA + 0x1_2000;
    const ITEM: u64 = 0x1234_5678_0000_9abc;
    /// A box around 3000, 5000, -7000 needs a cell of 2048: 1, 2, -4.
    const BOX: ([f32; 3], [f32; 3]) = ([2990.0, 4990.0, -7010.0], [3010.0, 5010.0, -6990.0]);
    const KEY: Key = Key {
        level: 11,
        x: 1,
        y: 2,
        z: -4,
    };
    /// The root of a negative z, and its table's pointer.
    const ROOT: u32 = HASH + 0x14;
    const ROOT_TABLE: u32 = ROOT + 0x10;

    /// Return to the caller, or unwind it.
    fn finish(c: &mut Cpu, returns: u32) {
        c.pc = match c.bus.read32(returns) {
            0 => 0xdead_0000,
            _ => c.g[RA][0] as u32,
        };
    }

    /// The hash calls: the key is lent at the stack pointer.
    fn checked(c: &mut Cpu, first: u32) {
        assert_eq!(c.g[A0][0], sx(first));
        assert_eq!((c.g[A1][0], c.g[A2][0]), (List::Others as u64, ITEM));
        assert_eq!(c.g[A3][0], c.g[SP][0]);
        assert_eq!(get_key(c, c.g[A3][0] as u32), KEY);
        finish(c, HASH_RETURNS);
    }

    fn fake_insert(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_insert),
                ssx3_ee::s10::f_00328c20__generated,
            );
        }
        checked(c, ROOT)
    }

    fn fake_remove(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_remove),
                ssx3_ee::s10::f_003284b8__generated,
            );
        }
        // The removal is counted before the call, and the root goes along in `t0`.
        assert_eq!(c.bus.read32(HASH + REMOVALS), 8);
        assert_eq!(c.g[T0][0], sx(ROOT));
        let table = c.bus.read32(ROOT_TABLE);
        let after = c.bus.read32(TABLE_AFTER);
        c.bus.write32(ROOT_TABLE, after);
        checked(c, table)
    }

    fn fake_delete(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_delete),
                ssx3_ee::s10::f_00317e50__generated,
            );
        }
        let table = c.g[A0][0] as u32;
        c.bus.write32(DELETED, table);
        finish(c, DELETE_RETURNS);
    }

    /// A machine whose root has `table`, and `after` once an item was removed.
    fn machine(table: u32, after: u32) -> Box<Cpu> {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            use std::ptr::addr_of_mut;
            let insert = addr_of_mut!(ssx3_ee::s10::OVERRIDE_00328C20);
            hook(insert, fake_insert, prev_cell(fake_insert));
            let remove = addr_of_mut!(ssx3_ee::s10::OVERRIDE_003284B8);
            hook(remove, fake_remove, prev_cell(fake_remove));
            let delete = addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E50);
            hook(delete, fake_delete, prev_cell(fake_delete));
        });
        let mut c = fresh();
        c.g[SP][0] += 8;
        c.g[GP][0] = sx(GAME_GP);
        for (at, v) in [
            (GAME_GP - 0x2df8, 1.0f32.to_bits()),
            (GATE, MAGIC),
            (HASH_RETURNS, 1),
            (DELETE_RETURNS, 1),
            (HASH + REMOVALS, 7),
            (ROOT_TABLE, table),
            (TABLE_AFTER, after),
            (OCCUPIED + 0x28, 1),
        ] {
            c.bus.write32(at, v);
        }
        c
    }

    fn corners() -> ([u32; 3], [u32; 3]) {
        (BOX.0.map(f32::to_bits), BOX.1.map(f32::to_bits))
    }

    /// The stack pointer goes back after a return, and stays below the key after an unwind.
    #[test]
    fn the_key_is_lent_below_the_stack_pointer() {
        let (min, max) = corners();
        for call in [insert, remove] {
            for returns in [true, false] {
                let mut c = machine(OCCUPIED, OCCUPIED);
                let stack = c.g[SP][0];
                c.bus.write32(HASH_RETURNS, returns as u32);
                let r = call(&mut c, HASH, List::Others, ITEM, min, max);
                assert_eq!(r.is_ok(), returns);
                assert_eq!(c.g[SP][0], if returns { stack } else { stack - 0x18 });
            }
        }
    }

    /// The table to free is the one the root has after the removal, not the one before. The key is
    /// gone by then: an unwind of `delete` leaves the stack pointer where it was, and the root's
    /// pointer uncleared.
    #[test]
    fn the_table_left_empty_is_freed() {
        let (min, max) = corners();
        for (before, after) in [(EMPTY, OCCUPIED), (OCCUPIED, EMPTY), (EMPTY, EMPTY)] {
            for returns in [true, false] {
                let mut c = machine(before, after);
                let stack = c.g[SP][0];
                c.bus.write32(DELETE_RETURNS, returns as u32);
                let r = remove(&mut c, HASH, List::Others, ITEM, min, max);
                let freed = after == EMPTY;
                assert_eq!(r.is_ok(), returns || !freed);
                assert_eq!(c.g[SP][0], stack);
                assert_eq!(c.bus.read32(DELETED), if freed { EMPTY } else { 0 });
                let cleared = freed && returns;
                assert_eq!(c.bus.read32(ROOT_TABLE), if cleared { 0 } else { after });
            }
        }
    }
}
