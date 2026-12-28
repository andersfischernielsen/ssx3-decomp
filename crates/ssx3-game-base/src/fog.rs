//! `cPS2FogParticleMan` (0x3010, `GameModule.fog_man` at `+0x18`, `docs/plans/typed-state.md`):
//! the number of fog spheres and the 256 sprites the update fills and the draws read.
//!
//! The vtable word `+0x04` is the typed `vptr` (virtual calls through it use
//! [`typed_vcall`](crate::call::typed_vcall)). The sort keys [`SORT_KEYS`] are a separate static
//! (not in this block): the update writes them, the render sorts them ([`sort_fog_keys`], the
//! game's `qsort` over a slice) and both draw bodies read them. They are the typed
//! [`FogSortKeys`], adopted at `GameModule_LoadWorld`.

use crate::qsort::bsd_qsort;
use ssx3_ee_rt::Cpu;
use std::cmp::Ordering;

/// `mSprites`: the sprites in the block.
pub const MAX_SPRITES: usize = 256;
/// `cFogParticleMan_mSortKey`: `MAX_SPRITES` entries of `{index, z}` (a static, outside the block).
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
        0x004 =>
            /// The vtable word.
            pub vptr: u32,
        0x010 =>
            /// `mSprites`.
            pub sprites: [FogSprite; MAX_SPRITES],
    }
    partial: true
}

ssx3_ee_rt::guest_record! {
    /// One sort key: the sprite index and its depth key.
    pub struct FogSortKey: 0x8 {
        0x0 =>
            /// The sprite index.
            pub idx: i32,
        0x4 =>
            /// The depth key (compared signed).
            pub z: i32,
    }
}

impl FogSortKey {
    /// The key of sprite `idx` at depth `z`.
    pub fn new(idx: i32, z: i32) -> Self {
        Self {
            idx,
            z,
            raw: [0; 8],
        }
    }
}

ssx3_ee_rt::guest_struct! {
    /// The sort keys of `cFogParticleMan` (the static at [`SORT_KEYS`]).
    pub struct FogSortKeys: 0x800 {
        0x000 =>
            /// The keys; only the first `miNumSphere` are live.
            pub keys: [FogSortKey; MAX_SPRITES],
    }
}

/// Adopt the static sort keys (`GameModule_LoadWorld`, after the manager).
pub fn adopt_fog_sort_keys(c: &mut Cpu) {
    c.object::<FogSortKeys>(SORT_KEYS);
}

/// Read the sort keys (typed when live, else the guest words).
pub fn read_fog_keys<R>(c: &mut Cpu, f: impl FnOnce(&FogSortKeys) -> R) -> R {
    c.read_object(SORT_KEYS, f)
}

/// Change the sort keys (typed when live, else the guest words).
pub fn with_fog_keys<R>(c: &mut Cpu, f: impl FnOnce(&mut FogSortKeys) -> R) -> R {
    c.with_view(SORT_KEYS, f)
}

/// The comparator of the fog sort (`desc_key4_sort_compare`, 0x2dc168): descending by the signed
/// depth key, so the deeper key sorts first. The old body answers 1 when `a.z < b.z`, -1 when
/// `b.z < a.z`, else 0.
pub fn fog_key_order(a: &FogSortKey, b: &FogSortKey) -> Ordering {
    if a.z < b.z {
        Ordering::Greater
    } else if b.z < a.z {
        Ordering::Less
    } else {
        Ordering::Equal
    }
}

/// Sort `keys` as the guest `qsort` (0x418ef8) with the comparator 0x2dc168 does, unstable ties
/// included. The caller passes the first `count` keys; the ones past it keep their bytes.
pub fn sort_fog_keys(keys: &mut [FogSortKey]) {
    bsd_qsort(keys, &mut |a, b| fog_key_order(a, b));
}

/// Read the manager at `man` (typed when live, else the guest words).
pub fn read_fog_man<R>(c: &mut Cpu, man: u32, f: impl FnOnce(&FogParticleMan) -> R) -> R {
    c.read_object(man, f)
}

/// The sort keys' particle indices for the keys `ks`, from one read of the typed keys; a key past
/// the table, which the render never reaches, reads the guest bytes after it as the draws did.
fn key_indices(c: &mut Cpu, ks: impl Iterator<Item = u32>) -> Vec<u32> {
    let ks: Vec<u32> = ks.collect();
    let typed: Vec<Option<u32>> = read_fog_keys(c, |t| {
        ks.iter()
            .map(|&k| t.keys.get(k as usize).map(|e| e.idx as u32))
            .collect()
    });
    ks.iter()
        .zip(typed)
        .map(|(&k, v)| v.unwrap_or_else(|| c.bus.read32(SORT_KEYS.wrapping_add(k << 3))))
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
        FogSortKeys::check_layout();
        assert_eq!(<FogSortKey as GuestField>::SIZE, 8);
        assert_eq!(MAX_SPRITES * 8, FogSortKeys::SIZE as usize);
        let named: usize = FogSortKeys::FIELDS.iter().map(|f| f.2).sum();
        assert_eq!(named, 0x800);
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

    /// The vtable word is a field now; the pad words around it keep their bytes.
    #[test]
    fn the_vptr_is_typed() {
        let mut c = Cpu::detached();
        c.bus.write_bytes(MAN, &pattern());
        c.bus.write32(MAN + 4, 0x0048_7000);
        let m = c.object::<FogParticleMan>(MAN);
        assert_eq!(m.vptr, 0x0048_7000);
        m.vptr = 0x0048_7100;
        c.release_object(MAN);
        assert_eq!(c.bus.read32(MAN + 4), 0x0048_7100);
        assert_eq!(read_fog_man(&mut c, MAN, |m| m.vptr), 0x0048_7100);
    }

    const KEYS_AT: u32 = SORT_KEYS;

    #[test]
    fn keys_round_trip_and_read_the_guest_words() {
        let mut c = Cpu::detached();
        let bytes: Vec<u8> = (0..0x810u32).map(|i| (i * 3 + 7) as u8).collect();
        c.bus.write_bytes(KEYS_AT, &bytes);
        let guest = c.bus.read32(KEYS_AT + 8 * 9 + 4) as i32;
        assert_eq!(read_fog_keys(&mut c, |k| k.keys[9].z), guest);
        with_fog_keys(&mut c, |k| k.keys[1].idx = 42);
        assert_eq!(c.bus.read32(KEYS_AT + 8), 42);
        adopt_fog_sort_keys(&mut c);
        let mut expect = bytes.clone();
        with_fog_keys(&mut c, |k| {
            k.keys[255].z = -5;
            k.keys[0] = FogSortKey::new(7, 8);
        });
        expect[8..12].copy_from_slice(&42u32.to_le_bytes());
        expect[255 * 8 + 4..255 * 8 + 8].copy_from_slice(&(-5i32).to_le_bytes());
        expect[0..4].copy_from_slice(&7u32.to_le_bytes());
        expect[4..8].copy_from_slice(&8u32.to_le_bytes());
        c.release_object(KEYS_AT);
        assert_eq!(
            c.bus.read_bytes(KEYS_AT, 0x810),
            expect,
            "the bytes after 0x800 stay"
        );
    }

    /// Descending by the signed key; ties go where the game's qsort leaves them (checked on the
    /// hand-worked order, which is the insertion sort's below seven keys, and on a long run).
    #[test]
    fn the_sort_is_descending_with_the_games_ties() {
        let mk = |v: &[(i32, i32)]| {
            v.iter()
                .map(|&(i, z)| FogSortKey::new(i, z))
                .collect::<Vec<_>>()
        };
        let out = |k: &[FogSortKey]| k.iter().map(|k| (k.idx, k.z)).collect::<Vec<_>>();
        // Insertion sort is stable: the ties keep their order.
        let mut k = mk(&[(0, 5), (1, -2), (2, 5), (3, 9), (4, -2), (5, i32::MIN)]);
        sort_fog_keys(&mut k);
        assert_eq!(
            out(&k),
            [(3, 9), (0, 5), (2, 5), (1, -2), (4, -2), (5, i32::MIN)]
        );
        let mut empty: [FogSortKey; 0] = [];
        sort_fog_keys(&mut empty);
        // A long run: ordered, a permutation, and the same as sorting by the comparator alone.
        let mut k: Vec<FogSortKey> = (0..200i32)
            .map(|i| FogSortKey::new(i, (i.wrapping_mul(7919) % 17) - 8))
            .collect();
        sort_fog_keys(&mut k);
        assert!(k.windows(2).all(|w| w[0].z >= w[1].z));
        let mut seen: Vec<i32> = k.iter().map(|k| k.idx).collect();
        seen.sort_unstable();
        assert_eq!(seen, (0..200).collect::<Vec<_>>());
        assert_eq!(
            fog_key_order(&FogSortKey::new(0, 1), &FogSortKey::new(1, 2)),
            Ordering::Greater
        );
        assert_eq!(
            fog_key_order(&FogSortKey::new(0, 2), &FogSortKey::new(1, 1)),
            Ordering::Less
        );
        assert_eq!(
            fog_key_order(&FogSortKey::new(0, 3), &FogSortKey::new(1, 3)),
            Ordering::Equal
        );
    }
}
