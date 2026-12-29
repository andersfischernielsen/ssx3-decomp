//! `src/intersect/worldsphtree.cpp`, native (`docs/plans/single-loop.md`, cluster n10, list
//! `list-n10-intersect-worldsphtree-22`): the collision constants' static initialiser.
//!
//! `Collision_StaticInit(initialize, priority)` writes the collision sphere-tree constants (56
//! `sV4_3400D8` vectors at `0x4ff2c0` and the eight corner directions of
//! `gSphTreeAlignAxis_c`) when `priority` is `0xffff` and `initialize` is not zero.
//!
//! The constants of the static initialiser are plain tables: the old body loads each float from
//! the `.lit4` pool (`gp - 0x2cac` upward) or builds `1.0`/`0.5`/`0` as immediates and stores it,
//! nothing else; the sources never overlap the destinations (`0x4ff2c0..0x4ff6c0`, not in the
//! file image) and no store reads one, so the order is free. A test compares the whole block with
//! the old body's output on the image.
//!
//! Not reproduced on purpose: cycle charges, the 0x90-byte frame and the constants the old body
//! leaves in the FPU registers.

use crate::abi::arg64;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::funcs::GuestFn;

// --- Guest functions. -----------------------------------------------------------------------------

/// `Collision_StaticInit(initialize, priority)`.
const COLLISION_STATIC_INIT: u32 = 0x0034_00d8;

// --- Guest layouts. ---------------------------------------------------------------------------------

/// `Collision_StaticInit`: the priority it initialises at, the first of the 56 `sV4_3400D8`
/// vectors and the `gSphTreeAlignAxis_c` table behind them (eight vectors).
const DEFAULT_INIT_PRIORITY: u64 = 0xffff;
const SV4_BASE: u32 = 0x004f_f2c0;
const ALIGN_AXIS: u32 = 0x004f_f640;
const ONE: u32 = 0x3f80_0000;
const MINUS_ONE: u32 = 0xbf80_0000;

/// The 56 vectors at `SV4_BASE` (bit patterns of the four floats of each).
#[rustfmt::skip]
const SV4: [[u32; 4]; 56] = [
    [0x3f800000, 0x3f800000, 0x3f800000, 0x3f000000],
    [0x3effeeb3, 0x3f800000, 0x3f800000, 0],
    [0x3e04a01b, 0x3f800000, 0x3f800000, 0],
    [0x3e65a6c6, 0x3f70b2fb, 0x3f0ae1ac, 0x39d349bf],
    [0x3eee2fbe, 0x3ea4b685, 0x3f7e8d54, 0],
    [0x3e36323c, 0x3f800000, 0x3f800000, 0],
    [0x3ee1e18f, 0x3ed3e8de, 0x3ea46aa1, 0x3ee1309c],
    [0x3f004157, 0x3e7e75bc, 0x3f800000, 0x3f800000],
    [0x3e8dc24c, 0x3f23ba56, 0x3e0975f3, 0],
    [0x3f64c5da, 0x3f06bead, 0x3f01512f, 0x3f5e6517],
    [0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000],
    [0x3f800000, 0, 0, 0],
    [0x3f800000, 0x3f0ccccd, 0x3f08f5c3, 0x3f0ccccd],
    [0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000],
    [0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000],
    [0x3f800000, 0, 0, 0],
    [0x3f800000, 0, 0, 0],
    [0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000],
    [0x3f800000, 0x3f000000, 0x3f800000, 0x3f000000],
    [0x3f800000, 0x3f000000, 0x3f800000, 0x3f000000],
    [0x3f800000, 0x3f000000, 0x3f800000, 0x3f000000],
    [0x3f800000, 0x3f48665e, 0x3d7ccd10, 0x3d233376],
    [0x3f800000, 0x3f800000, 0x3f4c7fdc, 0],
    [0x3f7d198b, 0x3f6c4d01, 0x3eafad08, 0],
    [0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000],
    [0x3f800000, 0x3f800000, 0x3f4c3255, 0],
    [0x3f800000, 0x3f6c19b1, 0x3eaf0004, 0],
    [0x3f800000, 0x3f48e64b, 0x3d780022, 0x3d266666],
    [0x3f800000, 0x3f4ccccd, 0x3ee66666, 0x3f800000],
    [0x3f800000, 0x3ea80022, 0x3f800000, 0x3eb5332b],
    [0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000],
    [0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000],
    [0x3f800000, 0x3f5c800f, 0x3ec332f0, 0],
    [0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000],
    [0x3f800000, 0x3ea61cbd, 0x3f800000, 0],
    [0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000],
    [0x3f800000, 0x3f800000, 0, 0],
    [0x3f336178, 0, 0, 0],
    [0x3f800000, 0x3f48690e, 0x3d7b84dc, 0x3d29d51b],
    [0x3f800000, 0x3ea65626, 0x3f800000, 0x3eb4a255],
    [0x3f800000, 0x3f800000, 0x3f4c386d, 0],
    [0x3f800000, 0x3efcccab, 0x3f800000, 0x3efbccd1],
    [0x3f800000, 0x3f800000, 0x3f800000, 0x3f800000],
    [0x3f800000, 0x3f4ccccd, 0x3f800000, 0x3f4ccccd],
    [0x3f800000, 0x3f800000, 0, 0],
    [0x3f800000, 0x3f800000, 0, 0],
    [0x3f800000, 0x3f800000, 0, 0],
    [0x3f800000, 0x3ea7995f, 0x3f800000, 0x3eb53309],
    [0x3f800000, 0x3f800000, 0x3d79db23, 0x3d1fbe77],
    [0x3f800000, 0x3f800000, 0x3f4cccab, 0],
    [0x3f800000, 0x3f757ffa, 0x3f1d47f1, 0],
    [0x3f800000, 0x3f6db329, 0x3eae1262, 0],
    [0x3f800000, 0x3f5fb2ff, 0x3e7f4cf5, 0x3c8fffbd],
    [0x3f800000, 0x3f48ccbc, 0x3d7b3312, 0x3d219978],
    [0x3f800000, 0, 0x3f800000, 0],
    [0x3f800000, 0x3f800000, 0, 0],
];

// --- Helpers. -------------------------------------------------------------------------------------------

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

// --- The functions. -------------------------------------------------------------------------------------

/// One `sV4`: four words from `at`.
fn store_v4(c: &mut Cpu, at: u32, v: [u32; 4]) {
    for (k, w) in v.into_iter().enumerate() {
        wr32(c, at.wrapping_add(4 * k as u32), w);
    }
}

/// `gSphTreeAlignAxis_c`'s vector `i`: the corner direction, `-1`/`1` on x, y and z by the bits
/// 4, 2 and 1 of `i`, and a zero.
fn align_axis_corner(i: u32) -> [u32; 4] {
    let sign = |bit: u32| if i & bit != 0 { ONE } else { MINUS_ONE };
    [sign(4), sign(2), sign(1), 0]
}

/// `Collision_StaticInit(initialize, priority)`: both arguments are compared whole (a
/// `priority` with other upper bits, or an `initialize` that is non-zero only above the low
/// word, counts as it does in the old body). The initialiser has no calls.
fn collision_static_init(c: &mut Cpu, initialize: u64, priority: u64) {
    if priority != DEFAULT_INIT_PRIORITY || initialize == 0 {
        return;
    }
    for (i, v) in SV4.iter().enumerate() {
        store_v4(c, SV4_BASE + 16 * i as u32, *v);
    }
    for corner in 0..8 {
        store_v4(c, ALIGN_AXIS + 16 * corner, align_axis_corner(corner));
    }
}

// --- The adapters and the table. -----------------------------------------------------------------------------

fn a_collision_static_init(c: &mut Cpu) {
    collision_static_init(c, arg64(c, 0), arg64(c, 1));
    crate::abi::ret(c);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[(
    COLLISION_STATIC_INIT,
    a_collision_static_init,
    "Collision_StaticInit",
)];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes;
    use crate::difftest::{Rng, elf_image, fill, fresh};
    use ssx3_ee_rt::cpu::reg::{A0, A1};

    const SEEDS: u32 = 300;
    const MAGIC: u32 = 0x5e0a_001e;

    fn word64(r: &mut Rng) -> u64 {
        (r.next_u32() as u64) << 32 | r.next_u32() as u64
    }

    // --- Collision_StaticInit. ------------------------------------------------------------------

    /// The registers of seed `seed`: initialise at `0xffff` (a non-canonical `initialize`, one
    /// that is non-zero only above the low word), skip (`initialize` zero, the priority another
    /// one, with upper bits or the sign extension of `0xffff_ffff`), or random words.
    fn static_init_args(r: &mut Rng, seed: u32) -> (u64, u64) {
        match seed % 12 {
            0 => (1, 0xffff),
            1 => (u64::MAX, 0xffff),
            2 => (1u64 << 32, 0xffff),
            3 => (0, 0xffff),
            4 => (1, 0xfffe),
            5 => (1, 1u64 << 32 | 0xffff),
            6 => (1, u64::MAX),
            7 => (1, 0),
            8 => (1, 0xffff_ffff),
            9 => (word64(r) | 1, 0xffff),
            10 => (word64(r), word64(r)),
            _ => (0, 0),
        }
    }

    /// The machine of the initialiser: the game image (the `.lit4` constants the old body loads),
    /// random words over the table block (it is not in the image: the old body's stores, or
    /// their absence, show), the arguments.
    fn static_init_machine(c: &mut Cpu, seed: u32, initialize: Option<(u64, u64)>) {
        let mut r = fakes::machine(c, seed, MAGIC as u64 ^ COLLISION_STATIC_INIT as u64, 0);
        elf_image(c);
        crate::difftest::colour_pool(c, 0x004a_0444, |k| SV4[k / 4][k % 4]);
        c.pc = COLLISION_STATIC_INIT;
        fill(c, &mut r, SV4_BASE, 4 * SV4.len() as u32 + 32);
        let (a0, a1) = initialize.unwrap_or_else(|| static_init_args(&mut r, seed));
        c.g[A0][0] = a0;
        c.g[A1][0] = a1;
    }

    // Branches: both registers compared whole (`initialize` zero, non-zero in the low word only
    // or in the upper word only; `priority` `0xffff`, `0xfffe`, with upper bits, the sign
    // extension of `0xffff_ffff`, zero, random): the stores of the 56 vectors and the eight
    // corners on a match (the block starts as random words, so every word shows), none otherwise
    // (the block stays as it was). The callee-less body leaves no calls to compare.
    #[test]
    fn collision_static_init_boundary() {
        fakes::boundary_mapped(
            ssx3_ee::s11::f_003400d8__generated,
            a_collision_static_init,
            SEEDS,
            &|c, seed| static_init_machine(c, seed, None),
            fakes::kernel_map,
            &[],
        );
    }

    // The old body does write the tables the test above compares: on the image it stores the 56
    // vectors and the eight corners of `gSphTreeAlignAxis_c` (the typed constants) over a random
    // block, and leaves the block as it was when the priority does not match. A replay has no
    // old body: it checks the typed one the same way.
    #[test]
    fn collision_static_init_old_body_writes_the_tables() {
        let body: fn(&mut Cpu) = if crate::difftest::vectors::replay() {
            a_collision_static_init
        } else {
            ssx3_ee::s11::f_003400d8__generated
        };
        let mut c = fresh();
        static_init_machine(&mut c, 1, Some((1, 0xffff)));
        body(&mut c);
        for (i, v) in SV4.iter().enumerate() {
            for (k, w) in v.iter().enumerate() {
                let at = SV4_BASE + 16 * i as u32 + 4 * k as u32;
                assert_eq!(c.bus.read32(at), *w, "vector {i} word {k}");
            }
        }
        for corner in 0..8u32 {
            for (k, w) in align_axis_corner(corner).iter().enumerate() {
                let at = ALIGN_AXIS + 16 * corner + 4 * k as u32;
                assert_eq!(c.bus.read32(at), *w, "corner {corner} word {k}");
            }
        }

        let mut before = fresh();
        static_init_machine(&mut before, 1, Some((1, 0xfffe)));
        let mut after = fresh();
        static_init_machine(&mut after, 1, Some((1, 0xfffe)));
        body(&mut after);
        for w in 0..4 * SV4.len() as u32 + 32 {
            let at = SV4_BASE + 4 * w;
            assert_eq!(after.bus.read32(at), before.bus.read32(at), "word {w}");
        }
    }
}
