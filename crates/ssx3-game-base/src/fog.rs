//! `cPS2FogParticleMan` (0x3010, `GameModule.fog_man` at `+0x18`, `docs/plans/typed-state.md`):
//! the number of fog spheres and the 256 sprites the update fills and the draws read.
//!
//! What stays guest: the vtable word `+0x04` and the global sort keys [`SORT_KEYS`] (not in this
//! block: the update writes them, the guest `qsort` sorts them, both draw bodies read them).

use ssx3_ee_rt::Cpu;

/// `mSprites`: the sprites in the block.
pub const MAX_SPRITES: usize = 256;
/// `cFogParticleMan_mSortKey`: `MAX_SPRITES` entries of `{index, z}` (guest, outside the block).
pub const SORT_KEYS: u32 = 0x0053_7ac0;

ssx3_ee_rt::guest_record! {
    /// One fog sprite as the draw reads it.
    pub struct FogSprite: 0x30 {
        0x00 =>
            /// The top left corner; lane 3 is 1/w, the GS Q.
            pub top_left: [f32; 4],
        0x10 =>
            /// The bottom right corner.
            pub bottom_right: [f32; 4],
        0x20 =>
            /// The colour as {a, r, g, b} (128 is full).
            pub colour: [f32; 4],
    }
}

ssx3_ee_rt::guest_struct! {
    /// `cPS2FogParticleMan`.
    pub struct FogParticleMan: 0x3010 {
        0x000 =>
            /// `miNumSphere`: the sprites in use (also read as the sort index).
            pub num_sphere: i32,
        0x010 =>
            /// `mSprites`.
            pub sprites: [FogSprite; MAX_SPRITES],
    }
    skip [(0x4, 0x4)]
    partial: true
}

/// Read the manager at `man` (typed when live, else the guest words).
pub fn read_fog_man<R>(c: &mut Cpu, man: u32, f: impl FnOnce(&FogParticleMan) -> R) -> R {
    c.read_object(man, f)
}

/// The sprites the first `count` sort keys name, in key order, from one read of the manager at
/// `man`: only those sprites are copied. Stops at the first key whose index is outside the
/// sprites, so fewer than `count` means the key after the last one returned is bad.
pub fn keyed_sprites(c: &mut Cpu, man: u32, count: i32) -> Vec<FogSprite> {
    let keys: Vec<u32> = (0..count.max(0) as u32)
        .map(|k| c.bus.read32(SORT_KEYS.wrapping_add(k << 3)))
        .collect();
    read_fog_man(c, man, |m| {
        keys.iter()
            .map_while(|&i| m.sprites.get(i as usize).copied())
            .collect()
    })
}

/// Change the manager at `man` (typed when live, else the guest words).
pub fn with_fog_man<R>(c: &mut Cpu, man: u32, f: impl FnOnce(&mut FogParticleMan) -> R) -> R {
    c.with_view(man, f)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ssx3_ee_rt::guest_struct::GuestField;

    const MAN: u32 = 0x0010_0000;

    fn pattern() -> Vec<u8> {
        (0..FogParticleMan::SIZE)
            .map(|i| (i * 5 + 1) as u8)
            .collect()
    }

    #[test]
    fn layout() {
        FogParticleMan::check_layout();
        assert_eq!(<FogSprite as GuestField>::SIZE, 0x30);
        assert_eq!(0x10 + MAX_SPRITES * 0x30, 0x3010);
    }

    /// The typed part changes its own words and leaves the vtable word and the pad alone.
    #[test]
    fn a_part_leaves_its_neighbours_alone() {
        let mut c = Cpu::detached();
        let bytes = pattern();
        c.bus.write_bytes(MAN, &bytes);
        let mut expect = bytes;
        let m = c.object::<FogParticleMan>(MAN);
        m.num_sphere = 3;
        m.sprites[255].colour = [128.0, 1.0, 2.0, 3.0];
        m.sprites[0].top_left[3] = 0.5;
        expect[0..4].copy_from_slice(&3i32.to_le_bytes());
        for (i, v) in [128.0f32, 1.0, 2.0, 3.0].iter().enumerate() {
            let at = 0x10 + 255 * 0x30 + 0x20 + i * 4;
            expect[at..at + 4].copy_from_slice(&v.to_le_bytes());
        }
        expect[0x10 + 0xc..0x10 + 0x10].copy_from_slice(&0.5f32.to_le_bytes());
        c.release_object(MAN);
        assert_eq!(c.bus.read_bytes(MAN, expect.len()), expect);
    }

    #[test]
    fn readers_fall_back_to_the_guest_words() {
        let mut c = Cpu::detached();
        c.bus.write_bytes(MAN, &pattern());
        let guest = c.bus.read32(MAN + 0x10 + 0x30 * 7 + 0x14);
        let seen = read_fog_man(&mut c, MAN, |m| m.sprites[7].bottom_right[1].to_bits());
        assert_eq!(seen, guest);
        with_fog_man(&mut c, MAN, |m| m.num_sphere = 9);
        assert_eq!(c.bus.read32(MAN), 9);
        assert_eq!(read_fog_man(&mut c, MAN, |m| m.num_sphere), 9);
    }
}
