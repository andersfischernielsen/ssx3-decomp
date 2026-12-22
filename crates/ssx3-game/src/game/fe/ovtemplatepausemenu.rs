//! `src/fe/ovtemplatepausemenu.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::guest::Addr;

use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// Memory helpers.

/// `a + off`.
#[inline(always)]
pub(crate) fn p(a: u32, off: u32) -> u32 {
    a.wrapping_add(off)
}

#[inline(always)]
pub(crate) fn lw(c: &mut Cpu, a: u32) -> u64 {
    Addr(a).lw(c)
}

#[inline(always)]
pub(crate) fn sw(c: &mut Cpu, a: u32, v: u64) {
    Addr(a).sw(c, v);
}

// ---------------------------------------------------------------------------
// Pause-menu template initialisers (five modes, same shape).

// ---------------------------------------------------------------------------
// Pause menu.

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    use crate::difftest::fakes::machine;

    use crate::difftest::Rng;
    use crate::difftest::DATA;
    use crate::difftest::GAME_GP;

    /// `D_0048DCD4`: the immutable empty `cBXString` buffer.
    pub(crate) const EMPTY: u32 = 0x0048_dcd4;

    /// `D_004A3E90`: the global empty-`cBXString` pointer (`gp+0xda0`).
    pub(crate) const EMPTY_PTR: u32 = 0x004a_3e90;

    /// Scrambled registers, fake hooks, a game-like `gp`, the BELibrary dummy
    /// and the static empty string the string code compares against.
    pub(crate) fn setup(c: &mut Cpu, seed: u32, salt: u64) -> Rng {
        let r = machine(c, seed, salt, 0);
        c.bus.write32(GAME_GP.wrapping_sub(0x1f04), DATA + 0x1000);
        c.bus.write32(GAME_GP.wrapping_sub(0x1efc), 0);
        c.bus.write32(EMPTY_PTR, EMPTY);
        c.bus.write32(EMPTY - 0xc, 0xffff_ffff);
        c.bus.write32(EMPTY - 8, 0);
        c.bus.write32(EMPTY, 0);
        r
    }

    // -------------------------------------------------------- pause-menu modes

    // ----------------------------------------------------------- pause menu

    // -- 0x001f8168 OVScreenPauseFreeride_Init -------------------------------

    // -- 0x001f8948 OVScreenPauseFreeride_OnWidgetAction ---------------------
}
