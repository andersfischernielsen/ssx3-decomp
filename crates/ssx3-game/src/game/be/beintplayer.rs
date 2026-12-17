//! `src/be/beintplayer.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::guest::Addr;

use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Direct-call targets (the generated body's `c.pc = addr; Name(c)` calls).

pub(crate) mod callee {}

// ---------------------------------------------------------------------------
// Player slots. `BENewPlayerInt_GetSlot` (0x147798) computes
// `0x534fe0 + slot*28`; these functions inline that arithmetic.

// ---------------------------------------------------------------------------
// Singleton destructors: free the singleton and clear its gp slot.

// ---------------------------------------------------------------------------
// BECharInt attribute bytes. The character state is `char * 0x46` plus the
// character's record (0x530000 + 0x5538 + 8*char - char); each attribute is one
// byte at +index.

// ---------------------------------------------------------------------------
// Character resets and bulk attribute writes.

// ---------------------------------------------------------------------------
// New-player slots.

// ---------------------------------------------------------------------------
// New-player object.

// ---------------------------------------------------------------------------
// BE getters/setters.

// ---------------------------------------------------------------------------
// Front end and BE wrappers.

// ---------------------------------------------------------------------------
// Beast character controller.

#[inline(always)]
pub(crate) fn lh(c: &mut Cpu, a: u32) -> u64 {
    Addr(a).lh(c)
}

/// `mult rd, rs, rt` (LO/HI of pipeline 0, `rd = lo`).
#[inline(always)]
pub(crate) fn mul32(c: &mut Cpu, rd: usize, rs: usize, rt: usize) {
    c.mult(0, rd, rs, rt);
}

// ---------------------------------------------------------------------------
// `BENewPlayerInt_GetName` (0x147170): the player-name interface: if the
// fixed 28-byte name slot for `id` is empty, format the profile's name into it
// and copy it to ASCII; either way return the slot.

// ---------------------------------------------------------------------------
// New player defaults.

// ---------------------------------------------------------------------------
// BE new-player flags.

// ---------------------------------------------------------------------------
// BENewPlayerInt_IsSharingCharRecord (0x1477e8, beintnewrace.cpp).

// ------------------------------------------------- BECharInt_GetOverallRating

// ---------------------------------------------------------------------------
// BENewPlayerInt_GetAltCharacter (0x147410)

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    use crate::difftest::compare;
    use crate::difftest::fakes::machine;

    use crate::difftest::Rng;
    use crate::difftest::DATA;
    use crate::difftest::GAME_GP;

    pub(crate) use crate::game::main::gamemode::tests::w;

    use ssx3_ee_rt::funcs::GuestFn;

    // -----------------------------------------------------------------------
    // BE getters/setters.

    // ----------------------------------------------------------- front end

    /// `n` random bytes at `a`.
    pub(crate) fn fillb(c: &mut Cpu, r: &mut Rng, a: u32, n: u32) {
        for i in 0..n {
            c.bus.write8(a + i, r.next_u32() as u8);
        }
    }

    // ------------------------------------------------------------------
    // Beast character controller.

    pub(crate) fn r_u32(seed: u32, salt: u32) -> u32 {
        let mut x = seed.wrapping_mul(0x9e37_79b9) ^ salt;
        x ^= x >> 13;
        x.wrapping_mul(0x85eb_ca6b)
    }

    pub(crate) const SEEDS_7: u32 = 200;

    /// Every compared state must match: hard, caller-saved (`soft`) and LO/HI.
    pub(crate) fn strict(g: GuestFn, h: GuestFn, seeds: u32, setup: &dyn Fn(&mut Cpu, u32)) {
        for seed in 0..seeds {
            let r = compare(g, h, &|c| setup(c, seed));
            assert!(
                r.hard.is_empty() && r.soft.is_empty() && r.lohi.is_empty(),
                "seed {seed}: hard={:#?} soft={:#?} lohi={:#?}",
                r.hard,
                r.soft,
                r.lohi
            );
        }
    }

    /// The `BELibrary` singleton (`gp - 0x1f04`) and the world (`gp - 0x848`).
    pub(crate) fn globals_5(c: &mut Cpu) {
        let be = DATA + 0x3_0000;
        let world = DATA + 0x8_0000;
        w(c, GAME_GP.wrapping_sub(0x1f04), be);
        w(c, GAME_GP.wrapping_sub(0x848), world);
        let game = world + 0x1000;
        w(c, world + 0x84, game);
        let race = world + 0x2000;
        w(c, game + 0xc, race);
        w(c, race + 0x7c, 0);
    }

    /// Scrambled state, the fake call hooks, `gp` and the globals_5.
    pub(crate) fn base_10(c: &mut Cpu, seed: u32, salt: u64, calls: u32) -> Rng {
        let r = machine(c, seed, salt, calls);
        globals_5(c);
        r
    }

    // ------------------------------------------------------------------
    // BENewPlayerInt_IsSharingCharRecord (0x1477e8).
}
