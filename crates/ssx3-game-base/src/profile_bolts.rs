//! `cBECharProfileDB::mpBoltsMap` (tag "Profile Bolts Map"), as typed state
//! (`docs/plans/typed-state.md`): one `short` per item id, the id's slot in the profile's
//! `mBolts` or -1 (`short[kBolt_Num]`, 910 slots, 0x71c bytes). `buildBoltList` allocates one per
//! character profile (`BE_InitCharProfileBoltMap`), the profile's destructor frees it.
//!
//! The map is a [`GuestArray`]: the slots and the bytes of the allocation past them (`tail`, kept
//! as they were). Its creator adopts it ([`adopt_profile_bolts_map`], right after the allocation
//! and the fill); the readers and writers go through [`bolt_slot`] and [`set_bolt_slot`], which
//! act on the typed map when one holds the address, else on the guest halfword. A free
//! (`free_block`) writes the map back and drops it. Guest code that reads the block through a
//! pointer runs after `c.release_object(map)`.

use ssx3_ee_rt::{Bus, Cpu, GuestArray};

/// `kBolt_Num`: the slots of a map.
pub const BOLT_NUM: u32 = 910;
/// The bytes of the slots (`BOLT_NUM` shorts).
pub const MAP_BYTES: u32 = 2 * BOLT_NUM;

/// The slots of a "Profile Bolts Map" block and the bytes after them.
pub struct ProfileBoltsMap {
    slots: Vec<i16>,
    tail: Vec<u8>,
}

impl ProfileBoltsMap {
    /// The slot of item `id`.
    pub fn get(&self, id: u32) -> Option<i16> {
        self.slots.get(id as usize).copied()
    }

    pub fn get_mut(&mut self, id: u32) -> Option<&mut i16> {
        self.slots.get_mut(id as usize)
    }

    /// The slots the allocation holds.
    pub fn len(&self) -> u32 {
        self.slots.len() as u32
    }

    pub fn is_empty(&self) -> bool {
        self.slots.is_empty()
    }

    /// Every slot, in id order.
    pub fn slots(&self) -> &[i16] {
        &self.slots
    }

    pub fn slots_mut(&mut self) -> &mut [i16] {
        &mut self.slots
    }
}

impl GuestArray for ProfileBoltsMap {
    fn load(bus: &mut Bus, addr: u32, len: u32) -> Self {
        let n = len / 2;
        ProfileBoltsMap {
            slots: (0..n)
                .map(|i| bus.read16(addr.wrapping_add(2 * i)) as i16)
                .collect(),
            tail: bus.read_bytes(addr.wrapping_add(2 * n), (len - 2 * n) as usize),
        }
    }

    fn store(&self, bus: &mut Bus, addr: u32) {
        for (i, &s) in self.slots.iter().enumerate() {
            bus.write16(addr.wrapping_add(2 * i as u32), s as u16);
        }
        bus.write_bytes(addr.wrapping_add(2 * self.len()), &self.tail);
    }
}

/// Adopt the map at `at` (`mpBoltsMap`, just allocated and filled); `None` when `at` is in no
/// live block.
pub fn adopt_profile_bolts_map(c: &mut Cpu, at: u32) -> Option<&mut ProfileBoltsMap> {
    c.array::<ProfileBoltsMap>(at)
}

/// The typed map holding `addr` and the byte offset of `addr` in it, if one is live: an array
/// adopted at `addr` itself, else one at the start of the block that holds it.
fn holder(c: &mut Cpu, addr: u32) -> Option<(u32, u32)> {
    if c.live_array::<ProfileBoltsMap>(addr).is_some() {
        return Some((addr, 0));
    }
    let start = c.block_start(addr)?;
    c.live_array::<ProfileBoltsMap>(start)?;
    Some((start, addr - start))
}

/// The halfword at `addr`, as the typed map holding it has it, else the guest halfword.
pub fn bolt_slot_at(c: &mut Cpu, addr: u32) -> i16 {
    if let Some((start, off)) = holder(c, addr)
        && off % 2 == 0
        && let Some(v) = c
            .live_array::<ProfileBoltsMap>(start)
            .and_then(|m| m.get(off / 2))
    {
        return v;
    }
    c.peek_span(addr, 2, |c| c.bus.read16(addr) as i16)
}

/// Set the halfword at `addr`, as [`bolt_slot_at`] finds it.
pub fn set_bolt_slot_at(c: &mut Cpu, addr: u32, value: i16) {
    if let Some((start, off)) = holder(c, addr)
        && off % 2 == 0
        && let Some(v) = c
            .live_array::<ProfileBoltsMap>(start)
            .and_then(|m| m.get_mut(off / 2))
    {
        *v = value;
        return;
    }
    c.lend_span(addr, 2, |c| c.bus.write16(addr, value as u16));
}

/// The slot of item `id` in the map at `map` (`mpBoltsMap[id]`): the `mBolts` index, or -1.
pub fn bolt_slot(c: &mut Cpu, map: u32, id: u32) -> i16 {
    bolt_slot_at(c, map.wrapping_add(2 * id))
}

/// Set the slot of item `id` in the map at `map` (`mpBoltsMap[id] = value`).
pub fn set_bolt_slot(c: &mut Cpu, map: u32, id: u32, value: i16) {
    set_bolt_slot_at(c, map.wrapping_add(2 * id), value);
}

#[cfg(test)]
mod tests {
    use super::*;

    const BLOCK: u32 = 0x0010_0000;
    /// The allocation: the slots and a tail the allocator rounds up to.
    const ALLOC: u32 = MAP_BYTES + 12;

    fn fixture() -> Box<Cpu> {
        let mut c = Cpu::detached();
        c.note_block(BLOCK, ALLOC);
        for i in 0..BOLT_NUM {
            c.bus.write16(BLOCK + 2 * i, (i * 3) as u16);
        }
        c.bus.write16(BLOCK + 2 * 5, 0xffff);
        c.bus.write_bytes(BLOCK + MAP_BYTES, &[0xa1; 12]);
        c
    }

    #[test]
    fn layout() {
        assert_eq!(MAP_BYTES, 0x71c);
        let mut c = fixture();
        let m = adopt_profile_bolts_map(&mut c, BLOCK).unwrap();
        assert_eq!(
            m.len(),
            BOLT_NUM + 6,
            "the tail halfwords are slots of the allocation too"
        );
        assert_eq!(m.get(5), Some(-1));
        assert_eq!(m.get(909), Some((909 * 3) as i16));
    }

    #[test]
    fn round_trip_keeps_the_tail_and_the_other_slots() {
        let mut c = fixture();
        let before = c.bus.read_bytes(BLOCK, ALLOC as usize);
        set_bolt_slot(&mut c, BLOCK, 1, 7);
        adopt_profile_bolts_map(&mut c, BLOCK).unwrap();
        set_bolt_slot(&mut c, BLOCK, 2, -1);
        set_bolt_slot(&mut c, BLOCK, 909, 524);
        assert_eq!(bolt_slot(&mut c, BLOCK, 2), -1);
        assert_eq!(bolt_slot(&mut c, BLOCK, 909), 524);
        assert_eq!(c.bus.read16(BLOCK + 4), 6, "stale until written back");
        c.release_object(BLOCK);
        let mut expect = before;
        expect[2..4].copy_from_slice(&7i16.to_le_bytes());
        expect[4..6].copy_from_slice(&(-1i16).to_le_bytes());
        expect[1818..1820].copy_from_slice(&524i16.to_le_bytes());
        assert_eq!(c.bus.read_bytes(BLOCK, ALLOC as usize), expect);
    }

    #[test]
    fn without_a_typed_map_the_guest_halfwords_stand_in() {
        let mut c = fixture();
        assert_eq!(bolt_slot(&mut c, BLOCK, 5), -1);
        assert_eq!(bolt_slot(&mut c, BLOCK, 10), 30);
        set_bolt_slot(&mut c, BLOCK, 10, 99);
        assert_eq!(c.bus.read16(BLOCK + 20), 99);
        assert!(
            c.live_array::<ProfileBoltsMap>(BLOCK).is_none(),
            "views never adopt"
        );
    }

    #[test]
    fn an_interior_address_finds_the_map_of_its_block() {
        let mut c = fixture();
        adopt_profile_bolts_map(&mut c, BLOCK).unwrap();
        set_bolt_slot_at(&mut c, BLOCK + 0x40, 11);
        assert_eq!(bolt_slot(&mut c, BLOCK, 32), 11);
        assert_eq!(bolt_slot_at(&mut c, BLOCK + 0x40), 11);
    }

    #[test]
    fn free_block_writes_the_map_back_and_drops_it() {
        let mut c = fixture();
        adopt_profile_bolts_map(&mut c, BLOCK).unwrap();
        set_bolt_slot(&mut c, BLOCK, 3, 42);
        c.free_block(BLOCK);
        assert_eq!(c.bus.read16(BLOCK + 6), 42);
        assert!(c.live_array::<ProfileBoltsMap>(BLOCK).is_none());
        assert_eq!(c.block_len(BLOCK), None);
        // A new allocation at the address loads afresh.
        c.note_block(BLOCK, ALLOC);
        c.bus.write16(BLOCK + 6, 8);
        assert_eq!(
            adopt_profile_bolts_map(&mut c, BLOCK).unwrap().get(3),
            Some(8)
        );
    }

    #[test]
    fn adopting_outside_a_block_gives_nothing() {
        let mut c = Cpu::detached();
        assert!(adopt_profile_bolts_map(&mut c, BLOCK).is_none());
    }
}
