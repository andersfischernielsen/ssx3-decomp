//! `cFlagManager` as typed state (`docs/plans/typed-state.md`): the flag manager's head
//! and its fifteen flag groups as Rust values.
//!
//! The manager's `GameProcess` base and both vtable words stay guest (the base methods and
//! the generic virtual dispatch read them from the block), so the views skip them. A group's
//! first `0x58` bytes are the flag descriptor a flag is added with; a stream moves `0x60`
//! bytes, the descriptor followed by the track key and the member count.
//! `FlagGroup::header_bytes` / `set_header` move the descriptor between the typed fields and a
//! byte buffer without touching guest RAM. The animated vertices handed to a mesh stay in the
//! callers' guest stack frames; the groups' rest vertices (`Flag_Verts`) are a typed array of
//! plain values below.

use ssx3_ee_rt::Bus;
use ssx3_ee_rt::GuestArray;
use ssx3_ee_rt::guest_struct::GuestField;

/// The flags one group's roster holds (`+0x94..+0x184`). The largest group in the 17 events
/// has 31.
pub(crate) const ROSTER_LEN: usize = 60;

ssx3_ee_rt::guest_struct! {
    /// The flag manager's head: the shared wind gust. Partial: the fifteen groups at `+0x20` are
    /// `FlagGroup` objects of their own, and a free may write the manager back before them.
    pub struct FlagManager: 0x1718 {
        0x10 => pub wind: u32,
        0x14 => pub base: u32,
        0x18 => pub delta: u32,
        0x1c => pub phase: u32,
    }
    partial: true
}

impl FlagManager {
    /// The first embedded group.
    pub(crate) const GROUPS: u32 = 0x20;
    /// The number of embedded groups.
    pub(crate) const GROUP_COUNT: u32 = 15;
    /// The last embedded group.
    pub(crate) const LAST_GROUP: u32 = Self::GROUP_COUNT - 1;

    /// The address of group `i` inside the manager at `base`.
    pub(crate) fn group_addr(base: u32, i: u32) -> u32 {
        base.wrapping_add(Self::GROUPS)
            .wrapping_add(i.wrapping_mul(FlagGroup::SIZE))
    }
}

ssx3_ee_rt::guest_struct! {
    /// One flag group (a cloth flag shared by its roster of flag instances).
    pub struct FlagGroup: 0x188 {
        0x00 => pub pinned: u8,
        0x01 => pub mirror: u8,
        0x02 => pub edge_only: u8,
        0x03 => pub mode: u8,
        0x04 => pub speeds: [u32; 4],
        0x14 => pub amps: [u32; 4],
        0x24 => pub freq: [u32; 2],
        0x2c => pub ripple_freq: [u32; 2],
        0x34 => pub shape_calm: [u32; 3],
        0x40 => pub shape_wind: [u32; 3],
        0x4c => pub wind_blend: u32,
        0x50 => pub scroll_speeds: [u32; 2],
        0x58 => pub track: u32,
        0x5c => pub count: i32,
        0x60 => pub mesh: u32,
        0x64 => pub cols: i32,
        0x68 => pub rows: i32,
        0x6c => pub col_span: u32,
        0x70 => pub row_span: u32,
        0x74 => pub verts: u32,
        0x78 => pub phases: [u32; 4],
        0x88 => pub tex_v: u32,
        0x8c => pub tex_u: u32,
        0x90 => pub parity: i32,
        0x94 => pub roster: [u32; ROSTER_LEN],
    }
    skip [(0x184, 0x4)]
}

impl FlagGroup {
    /// The guest vtable word (`+0x184`), which stays guest.
    pub(crate) const VTABLE: u32 = 0x184;
    /// The size of the descriptor (`+0x00..+0x58`).
    pub(crate) const HEADER_SIZE: usize = 0x58;
    /// What a stream moves for a group: the descriptor, the track key and the member count.
    pub(crate) const STREAM_BYTES: u32 = 0x60;

    /// The descriptor fields as the `0x58` bytes a compare reads.
    pub(crate) fn header_bytes(&self) -> [u8; Self::HEADER_SIZE] {
        let mut b = [0u8; Self::HEADER_SIZE];
        <u8 as GuestField>::to_le(&self.pinned, &mut b[0x00..]);
        <u8 as GuestField>::to_le(&self.mirror, &mut b[0x01..]);
        <u8 as GuestField>::to_le(&self.edge_only, &mut b[0x02..]);
        <u8 as GuestField>::to_le(&self.mode, &mut b[0x03..]);
        <[u32; 4] as GuestField>::to_le(&self.speeds, &mut b[0x04..]);
        <[u32; 4] as GuestField>::to_le(&self.amps, &mut b[0x14..]);
        <[u32; 2] as GuestField>::to_le(&self.freq, &mut b[0x24..]);
        <[u32; 2] as GuestField>::to_le(&self.ripple_freq, &mut b[0x2c..]);
        <[u32; 3] as GuestField>::to_le(&self.shape_calm, &mut b[0x34..]);
        <[u32; 3] as GuestField>::to_le(&self.shape_wind, &mut b[0x40..]);
        <u32 as GuestField>::to_le(&self.wind_blend, &mut b[0x4c..]);
        <[u32; 2] as GuestField>::to_le(&self.scroll_speeds, &mut b[0x50..]);
        b
    }

    /// Take the descriptor fields from `0x58` bytes (the rest of the group is kept).
    pub(crate) fn set_header(&mut self, b: &[u8]) {
        self.pinned = <u8 as GuestField>::from_le(&b[0x00..]);
        self.mirror = <u8 as GuestField>::from_le(&b[0x01..]);
        self.edge_only = <u8 as GuestField>::from_le(&b[0x02..]);
        self.mode = <u8 as GuestField>::from_le(&b[0x03..]);
        self.speeds = <[u32; 4] as GuestField>::from_le(&b[0x04..]);
        self.amps = <[u32; 4] as GuestField>::from_le(&b[0x14..]);
        self.freq = <[u32; 2] as GuestField>::from_le(&b[0x24..]);
        self.ripple_freq = <[u32; 2] as GuestField>::from_le(&b[0x2c..]);
        self.shape_calm = <[u32; 3] as GuestField>::from_le(&b[0x34..]);
        self.shape_wind = <[u32; 3] as GuestField>::from_le(&b[0x40..]);
        self.wind_blend = <u32 as GuestField>::from_le(&b[0x4c..]);
        self.scroll_speeds = <[u32; 2] as GuestField>::from_le(&b[0x50..]);
    }

    /// Whether the descriptor equals these bytes (what the old `memcmp` answered).
    pub(crate) fn header_matches(&self, b: &[u8]) -> bool {
        b.len() >= Self::HEADER_SIZE && self.header_bytes() == b[..Self::HEADER_SIZE]
    }
}

/// A group's rest vertices (`Flag_Verts`): one `[x, y, z]` word triple per grid vertex,
/// the grid the cloth animation starts from. Its length comes from its allocation.
pub struct FlagVerts(pub Vec<[u32; 3]>);

impl GuestArray for FlagVerts {
    fn load(bus: &mut Bus, addr: u32, len: u32) -> Self {
        FlagVerts(
            (0..len / 12)
                .map(|i| {
                    let at = addr.wrapping_add(12 * i);
                    [
                        bus.read32(at),
                        bus.read32(at.wrapping_add(4)),
                        bus.read32(at.wrapping_add(8)),
                    ]
                })
                .collect(),
        )
    }

    fn store(&self, bus: &mut Bus, addr: u32) {
        for (i, v) in self.0.iter().enumerate() {
            let at = addr.wrapping_add(12 * i as u32);
            bus.write32(at, v[0]);
            bus.write32(at.wrapping_add(4), v[1]);
            bus.write32(at.wrapping_add(8), v[2]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{FlagGroup, FlagManager, FlagVerts};
    use ssx3_ee_rt::{Cpu, GuestObject};

    const BASE: u32 = 0x0010_0000;

    #[test]
    fn layouts_are_valid() {
        FlagManager::check_layout();
        FlagGroup::check_layout();
        assert_eq!(FlagManager::SIZE, 0x1718);
        assert_eq!(FlagGroup::SIZE, 0x188);
        assert_eq!(FlagManager::group_addr(BASE, 14), BASE + 0x1590);
    }

    #[test]
    fn views_round_trip_and_keep_the_guest_words() {
        let mut c = Cpu::detached();
        let bytes: Vec<u8> = (0..0x1718u32).map(|i| (i * 7 + 3) as u8).collect();
        c.bus.write_bytes(BASE, &bytes);
        let mut m = FlagManager::load(&mut c.bus, BASE);
        assert_eq!(
            m.wind,
            u32::from_le_bytes(bytes[0x10..0x14].try_into().unwrap())
        );
        m.wind = 0xdead_beef;
        // The group range and the vtable word change in the block meanwhile.
        c.bus.write32(BASE + 0x0c, 0x1111_1111);
        c.bus.write32(BASE + 0x20, 0x2222_2222);
        m.store(&mut c.bus, BASE);
        assert_eq!(c.bus.read32(BASE + 0x10), 0xdead_beef);
        assert_eq!(c.bus.read32(BASE + 0x0c), 0x1111_1111, "vtable stays guest");
        assert_eq!(
            c.bus.read32(BASE + 0x20),
            0x2222_2222,
            "groups are their own objects"
        );

        let group = BASE + 0x20;
        let mut g = FlagGroup::load(&mut c.bus, group);
        g.count = 3;
        g.roster[59] = 0x3333_3333;
        c.bus.write32(group + FlagGroup::VTABLE, 0x4444_4444);
        g.store(&mut c.bus, group);
        assert_eq!(c.bus.read32(group + 0x5c), 3);
        assert_eq!(c.bus.read32(group + 0x94 + 59 * 4), 0x3333_3333);
        assert_eq!(c.bus.read32(group + FlagGroup::VTABLE), 0x4444_4444);
    }

    #[test]
    fn header_bytes_round_trip() {
        let mut c = Cpu::detached();
        let bytes: Vec<u8> = (0..0x188u32).map(|i| (i * 5 + 1) as u8).collect();
        c.bus.write_bytes(BASE, &bytes);
        let g = FlagGroup::load(&mut c.bus, BASE);
        assert_eq!(&g.header_bytes()[..], &bytes[..FlagGroup::HEADER_SIZE]);
        let mut h = FlagGroup::load(&mut c.bus, BASE);
        h.set_header(&bytes[..FlagGroup::HEADER_SIZE]);
        assert!(h.header_matches(&bytes[..FlagGroup::HEADER_SIZE]));
        assert!(!h.header_matches(&bytes[1..]));
    }

    #[test]
    fn verts_take_their_length_from_the_block() {
        let mut c = Cpu::detached();
        c.note_block(BASE, 24);
        c.bus.write32(BASE, 10);
        c.bus.write32(BASE + 12, 20);
        assert_eq!(
            c.array::<FlagVerts>(BASE).unwrap().0,
            [[10, 0, 0], [20, 0, 0]]
        );
        c.array::<FlagVerts>(BASE).unwrap().0[1] = [1, 2, 3];
        c.flush_objects();
        assert_eq!(c.bus.read32(BASE + 12), 1);
        assert_eq!(c.bus.read32(BASE + 20), 3);
    }

    /// A live manager and group whose blocks then hold other bytes: the typed values win,
    /// and a flush writes them back over the blocks except the guest words.
    #[test]
    fn live_objects_win_over_their_blocks() {
        let mut c = Cpu::detached();
        c.bus.write32(BASE + 0x10, 7);
        c.object::<FlagManager>(BASE).wind = 9;
        let group = FlagManager::group_addr(BASE, 0);
        c.bus.write32(group + 0x5c, 1);
        c.object::<FlagGroup>(group).count = 5;
        c.bus.write32(BASE + 0x10, 100);
        c.bus.write32(group + 0x5c, 200);
        assert_eq!(c.read_object::<FlagManager, _>(BASE, |m| m.wind), 9);
        assert_eq!(c.read_object::<FlagGroup, _>(group, |g| g.count), 5);
        c.bus.write32(group + FlagGroup::VTABLE, 0x4848);
        c.flush_objects();
        assert_eq!(c.bus.read32(BASE + 0x10), 9);
        assert_eq!(c.bus.read32(group + 0x5c), 5);
        assert_eq!(c.bus.read32(group + FlagGroup::VTABLE), 0x4848);
    }
}
