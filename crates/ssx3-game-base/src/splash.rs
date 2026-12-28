//! `cSplashManager` (0x1030, one per view, a cObjNode in bucket 2, `docs/plans/typed-state.md`):
//! the snow-spray drops and ice crystals of a view.
//!
//! The manager's head is a partial part that owns only its words. The 30 drops and 30 crystals
//! are objects of their own, one per element ([`SplashDrop`], [`SplashCrystal`]), each holding one
//! record at `+0`, so the swap-remove in the update is a record copy. The element functions take
//! element pointers by address.
//!
//! What stays guest: the cObjNode words `+0x00..+0x10` (links and vtable). Never call
//! `obj_node::node_type` on a manager: view 1's `+0x10` reads as node type 1.
//!
//! An element index of [`MAX_ELEMENTS`] or more halts: the debug menu's NumDrops and
//! NumIceCrystals could raise the original past the arrays.

use ssx3_ee_rt::Cpu;

/// Drops and crystals in a manager.
pub const MAX_ELEMENTS: u32 = 30;

ssx3_ee_rt::guest_struct! {
    /// A `cSplashManager`'s own words.
    pub struct SplashManager: 0x1030 {
        0x10 =>
            /// `mViewIndex`.
            pub view: u32,
        0x14 =>
            /// `mNumActiveDrops`.
            pub drop_count: i32,
        0x18 =>
            /// `mNumActiveCrystals`.
            pub crystal_count: i32,
        0x100c =>
            /// `mLastCameraPositionValid`.
            pub camera_valid: u32,
        0x1010 =>
            /// `mLastCameraPosition` (w = 1.0).
            pub last_camera: [f32; 4],
        0x1020 =>
            /// `mLastCameraSpeed`.
            pub camera_speed: f32,
        0x1024 =>
            /// `mNumSplashesToAdd`: the emit remainder.
            pub splashes_to_add: f32,
        0x1028 =>
            /// `mLastSnowfallIntensity`.
            pub snowfall: f32,
    }
    skip [(0x00, 0x10)]
    partial: true
}

impl SplashManager {
    /// `mDropList`: the first drop.
    pub const DROPS: u32 = 0x1c;
    /// `mCrystalList`: the first crystal.
    pub const CRYSTALS: u32 = 0x724;

    /// The address of drop `i` of the manager at `base`.
    pub fn drop_at(base: u32, i: u32) -> u32 {
        assert!(
            i < MAX_ELEMENTS,
            "SplashManager: drop {i} of {MAX_ELEMENTS}"
        );
        base.wrapping_add(Self::DROPS + i * SplashDrop::SIZE)
    }

    /// The address of crystal `i` of the manager at `base`.
    pub fn crystal_at(base: u32, i: u32) -> u32 {
        assert!(
            i < MAX_ELEMENTS,
            "SplashManager: crystal {i} of {MAX_ELEMENTS}"
        );
        base.wrapping_add(Self::CRYSTALS + i * SplashCrystal::SIZE)
    }
}

ssx3_ee_rt::guest_record! {
    /// `tDrop`'s words.
    pub struct DropRec: 0x3c {
        0x00 => pub active: u32,
        0x04 => pub position: [f32; 2],
        0x0c => pub size: [f32; 2],
        0x14 => pub velocity: [f32; 2],
        0x1c => pub age: f32,
        0x20 => pub death: f32,
        0x24 => pub colour: [f32; 4],
        0x34 => pub rotation: f32,
        0x38 => pub rotation_change: f32,
    }
}

ssx3_ee_rt::guest_record! {
    /// `tCrystal`'s words.
    pub struct CrystalRec: 0x4c {
        0x00 =>
            /// The number spawned (old Rust: "drips").
            pub num_spawned: i32,
        0x04 => pub active: u32,
        0x08 => pub position: [f32; 2],
        0x10 =>
            /// Old Rust: "spin" or "radius".
            pub size: [f32; 2],
        0x18 => pub velocity: [f32; 2],
        0x20 => pub age: f32,
        0x24 => pub death: f32,
        0x28 => pub colour: [f32; 4],
        0x38 => pub rotation: f32,
        0x3c => pub rotation_change: f32,
        0x40 => pub small_move_time: f32,
        0x44 => pub small_move_x: f32,
        0x48 => pub small_move_y: f32,
    }
}

ssx3_ee_rt::guest_struct! {
    /// One `tDrop` of a manager's list.
    pub struct SplashDrop: 0x3c {
        0x00 => pub d: DropRec,
    }
}

ssx3_ee_rt::guest_struct! {
    /// One `tCrystal` of a manager's list.
    pub struct SplashCrystal: 0x4c {
        0x00 => pub c: CrystalRec,
    }
}

/// Read the manager at `base` (typed when live, else the guest words).
pub fn read_splash<R>(c: &mut Cpu, base: u32, f: impl FnOnce(&SplashManager) -> R) -> R {
    c.read_object(base, f)
}

/// Change the manager at `base` (typed when live, else the guest words).
pub fn with_splash<R>(c: &mut Cpu, base: u32, f: impl FnOnce(&mut SplashManager) -> R) -> R {
    c.with_view(base, f)
}

/// Read the drop at `addr` (typed when live, else the guest words).
pub fn read_drop<R>(c: &mut Cpu, addr: u32, f: impl FnOnce(&SplashDrop) -> R) -> R {
    c.read_object(addr, f)
}

/// Change the drop at `addr` (typed when live, else the guest words).
pub fn with_drop<R>(c: &mut Cpu, addr: u32, f: impl FnOnce(&mut SplashDrop) -> R) -> R {
    c.with_view(addr, f)
}

/// Read the crystal at `addr` (typed when live, else the guest words).
pub fn read_crystal<R>(c: &mut Cpu, addr: u32, f: impl FnOnce(&SplashCrystal) -> R) -> R {
    c.read_object(addr, f)
}

/// Change the crystal at `addr` (typed when live, else the guest words).
pub fn with_crystal<R>(c: &mut Cpu, addr: u32, f: impl FnOnce(&mut SplashCrystal) -> R) -> R {
    c.with_view(addr, f)
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE: u32 = 0x0010_0000;

    fn pattern() -> Vec<u8> {
        (0..SplashManager::SIZE)
            .map(|i| (i * 11 + 5) as u8)
            .collect()
    }

    #[test]
    fn layouts() {
        SplashManager::check_layout();
        SplashDrop::check_layout();
        SplashCrystal::check_layout();
        assert_eq!(SplashManager::drop_at(BASE, 30 - 1) + 0x3c, BASE + 0x724);
        assert_eq!(
            SplashManager::crystal_at(BASE, 30 - 1) + 0x4c,
            BASE + 0x100c
        );
        assert_eq!(SplashManager::drop_at(BASE, 1), BASE + 0x58);
        assert_eq!(SplashManager::crystal_at(BASE, 1), BASE + 0x770);
    }

    #[test]
    #[should_panic(expected = "drop 30 of 30")]
    fn a_drop_past_the_list_halts() {
        SplashManager::drop_at(BASE, 30);
    }

    #[test]
    #[should_panic(expected = "crystal 30 of 30")]
    fn a_crystal_past_the_list_halts() {
        SplashManager::crystal_at(BASE, 30);
    }

    /// The head, the elements and the node words change on their own and nothing else moves.
    #[test]
    fn parts_leave_their_neighbours_alone() {
        let mut c = Cpu::detached();
        let bytes = pattern();
        c.bus.write_bytes(BASE, &bytes);
        let mut expect = bytes;
        let mut put = |at: u32, v: u32| {
            expect[at as usize..at as usize + 4].copy_from_slice(&v.to_le_bytes());
        };

        let m = c.object::<SplashManager>(BASE);
        m.view = 1;
        m.drop_count = 4;
        m.crystal_count = 5;
        m.last_camera = [1.0, 2.0, 3.0, 1.0];
        m.snowfall = 0.25;
        put(0x10, 1);
        put(0x14, 4);
        put(0x18, 5);
        for (i, v) in [1.0f32, 2.0, 3.0, 1.0].iter().enumerate() {
            put(0x1010 + 4 * i as u32, v.to_bits());
        }
        put(0x1028, 0.25f32.to_bits());

        let d = c.object::<SplashDrop>(SplashManager::drop_at(BASE, 29));
        d.d.age = 2.5;
        d.d.colour[3] = 1.5;
        put(
            SplashManager::drop_at(BASE, 29) - BASE + 0x1c,
            2.5f32.to_bits(),
        );
        put(
            SplashManager::drop_at(BASE, 29) - BASE + 0x30,
            1.5f32.to_bits(),
        );

        let k = c.object::<SplashCrystal>(SplashManager::crystal_at(BASE, 0));
        k.c.num_spawned = -1;
        k.c.small_move_y = 4.0;
        put(0x724, -1i32 as u32);
        put(0x724 + 0x48, 4.0f32.to_bits());

        for at in [
            BASE,
            SplashManager::drop_at(BASE, 29),
            SplashManager::crystal_at(BASE, 0),
        ] {
            c.release_object(at);
        }
        assert_eq!(c.bus.read_bytes(BASE, expect.len()), expect);
    }

    /// The swap-remove of the update is a record copy.
    #[test]
    fn a_record_copy_moves_an_element() {
        let mut c = Cpu::detached();
        c.bus.write_bytes(BASE, &pattern());
        let (a, b) = (
            SplashManager::drop_at(BASE, 0),
            SplashManager::drop_at(BASE, 7),
        );
        let src = read_drop(&mut c, b, |d| d.d);
        with_drop(&mut c, a, |d| d.d = src);
        assert_eq!(c.bus.read_bytes(a, 0x3c), c.bus.read_bytes(b, 0x3c));
        let (a, b) = (
            SplashManager::crystal_at(BASE, 2),
            SplashManager::crystal_at(BASE, 9),
        );
        let src = read_crystal(&mut c, b, |k| k.c);
        with_crystal(&mut c, a, |k| k.c = src);
        assert_eq!(c.bus.read_bytes(a, 0x4c), c.bus.read_bytes(b, 0x4c));
    }

    #[test]
    fn readers_fall_back_to_the_guest_words() {
        let mut c = Cpu::detached();
        c.bus.write_bytes(BASE, &pattern());
        let guest = c.bus.read32(BASE + 0x1024);
        assert_eq!(
            read_splash(&mut c, BASE, |m| m.splashes_to_add.to_bits()),
            guest
        );
        with_splash(&mut c, BASE, |m| m.camera_valid = 1);
        assert_eq!(c.bus.read32(BASE + 0x100c), 1);
    }
}
