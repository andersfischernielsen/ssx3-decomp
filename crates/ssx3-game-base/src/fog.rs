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

/// The sort keys' particle indices for the keys `ks` (the guest table, as the draws read it).
fn key_indices(c: &mut Cpu, ks: impl Iterator<Item = u32>) -> Vec<u32> {
    ks.map(|k| c.bus.read32(SORT_KEYS.wrapping_add(k << 3)))
        .collect()
}

/// The sprites `keys` name, in key order, up to the first index outside the sprites.
fn pick(m: &FogParticleMan, keys: &[u32]) -> Vec<FogSprite> {
    keys.iter()
        .map_while(|&i| m.sprites.get(i as usize).copied())
        .collect()
}

/// The manager's `num_sphere` and the sprites its first `num_sphere` sort keys name, in key
/// order, from one read of the manager at `man`: only those sprites are copied. The list stops
/// at the first key whose index is outside the sprites, so a list shorter than the count means
/// the key after its last sprite is bad.
pub fn keyed_sprites(c: &mut Cpu, man: u32) -> (i32, Vec<FogSprite>) {
    let keys = key_indices(c, 0..MAX_SPRITES as u32);
    let (count, mut sprites) = read_fog_man(c, man, |m| {
        let n = (m.num_sphere.max(0) as usize).min(MAX_SPRITES);
        (m.num_sphere, pick(m, &keys[..n]))
    });
    if count as usize > MAX_SPRITES && sprites.len() == MAX_SPRITES {
        // Never from the render, which stops at `MAX_SPRITES` spheres: the keys past the table,
        // as the guest draw reads them.
        let more = key_indices(c, MAX_SPRITES as u32..count as u32);
        sprites.extend(read_fog_man(c, man, |m| pick(m, &more)));
    }
    (count, sprites)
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

    /// The sprites the keys name, in key order, cut at the first key outside the sprites; the
    /// count comes with them, and keys past the table are read for a count above it.
    #[test]
    fn keyed_sprites_follow_the_keys_and_stop_at_a_bad_one() {
        let mut c = Cpu::detached();
        c.bus.write_bytes(MAN, &pattern());
        let key = |c: &mut Cpu, k: u32, i: u32| c.bus.write32(SORT_KEYS + 8 * k, i);
        let at = |c: &mut Cpu, i: usize| read_fog_man(c, MAN, |m| m.sprites[i]);
        for (k, i) in [7, 0, 255, 7].into_iter().enumerate() {
            key(&mut c, k as u32, i);
        }
        c.bus.write32(MAN, 4);
        let want: Vec<FogSprite> = [7, 0, 255, 7].map(|i| at(&mut c, i)).into();
        assert_eq!(keyed_sprites(&mut c, MAN), (4, want.clone()));

        key(&mut c, 2, MAX_SPRITES as u32);
        assert_eq!(keyed_sprites(&mut c, MAN), (4, want[..2].to_vec()));

        c.bus.write32(MAN, -3i32 as u32);
        assert_eq!(keyed_sprites(&mut c, MAN), (-3, Vec::new()));

        for k in 0..MAX_SPRITES as u32 + 2 {
            key(&mut c, k, k % 5);
        }
        c.bus.write32(MAN, MAX_SPRITES as u32 + 2);
        let (n, s) = keyed_sprites(&mut c, MAN);
        assert_eq!((n, s.len()), (MAX_SPRITES as i32 + 2, MAX_SPRITES + 2));
        assert_eq!(s[MAX_SPRITES + 1], at(&mut c, (MAX_SPRITES + 1) % 5));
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
