//! Typed state for the small sound managers (`docs/plans/typed-state.md`): the guest layout of
//! each struct survives only as its view, written back at the RAM dump, at a free and after
//! each side of a boundary test.

ssx3_ee_rt::guest_struct! {
    /// One listener's nearby-emitter list of `cWorldSound` (0x120 bytes at the sound object and
    /// again at `+0x120`): how many emitters are near, their ids, and the position the list was
    /// built for. The word at `+0x11c` is both the position's `w` and the refresh flag the
    /// rebuild checks (0.0f means always rebuild). Lists are adopted one by one, keyed by their
    /// own address: `cWorldSound_RefreshNearbyEmitters` is handed a list, not the sound object.
    pub struct WorldSoundList: 0x120 {
        0x000 => pub count: u32,
        0x004 => pub ids: [u32; 67],
        0x110 => pub pos: [u32; 4],
    }
}

/// Entry `i` of the world-sound list at `list`. Past the 67 ids it is the word that follows them
/// in the guest layout: the list's own position, then the next list.
pub fn world_sound_list_entry(c: &mut ssx3_ee_rt::Cpu, list: u32, i: u32) -> u32 {
    if i < 67 {
        c.read_object::<WorldSoundList, _>(list, |l| l.ids[i as usize])
    } else {
        let at = list.wrapping_add(4).wrapping_add(i.wrapping_mul(4));
        c.peek_at(&[at], |c| c.bus.read32(at))
    }
}

/// For fixtures: adopts the `T` at `addr` as its block holds it, then turns every byte it owns
/// there around, so that a raw read of the block, or a raw write to it, gives another result.
/// The generated side writes the object back ([`ssx3_ee_rt::Cpu::release_object`]) before it runs.
#[cfg(all(test, feature = "ee-reference"))]
pub(crate) fn adopt_stale<T: ssx3_ee_rt::GuestObject>(c: &mut ssx3_ee_rt::Cpu, addr: u32) {
    c.object::<T>(addr);
    for (at, len) in T::guard_ranges() {
        for a in addr + at..addr + at + len {
            let byte = c.bus.read8(a);
            c.bus.write8(a, !byte);
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn layout() {
        super::WorldSoundList::check_layout();
        assert_eq!(super::WorldSoundList::SIZE, 0x120);
    }

    #[test]
    fn view_round_trips() {
        use ssx3_ee_rt::{Cpu, GuestObject};
        let mut c = Cpu::detached();
        let base = 0x0010_0000;
        let bytes: Vec<u8> = (0..0x120u32).map(|i| (i * 7 + 3) as u8).collect();
        c.bus.write_bytes(base, &bytes);
        let mut list = super::WorldSoundList::load(&mut c.bus, base);
        list.count = 2;
        list.ids[0] = 0xdead_beef;
        list.pos = [1, 2, 3, 0x3f80_0000];
        list.store(&mut c.bus, base);
        assert_eq!(c.bus.read32(base), 2);
        assert_eq!(c.bus.read32(base + 4), 0xdead_beef);
        assert_eq!(c.bus.read32(base + 0x11c), 0x3f80_0000);
        // A word no field names (id 66) survives the round trip.
        assert_eq!(c.bus.read32(base + 4 + 66 * 4), u32::from_le_bytes([bytes[268], bytes[269], bytes[270], bytes[271]]));
    }
}
