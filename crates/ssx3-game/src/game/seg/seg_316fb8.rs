//! `src/seg/seg_316fb8.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::abi;
#[cfg(test)]
use crate::call::Callee;

use crate::guest::Addr;
#[cfg(test)]
use ssx3_ee as ee;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// __svfscanf (newlib, with the multibyte format scan)

/// Callees of `__svfscanf` (all in shard s15).
pub(crate) mod svfscanf_callee {}

// ---------------------------------------------------------------------------
// tolower (0x41ea18), strcasecmp (0x41aa88)

/// `_ctype_ + 1`: the newlib character class table (bit 0: upper case).
pub(crate) const CTYPE_TABLE: u32 = 0x0049_9c81;

/// `int tolower(int ch)` (0x41ea18): `ch + 0x20` if `_ctype_[ch]` says upper
/// case, else `ch` (a1 = the table entry's address, v1 = its upper bit).
pub fn tolower(c: &mut Cpu) {
    c.cycles += 8;
    let ch = c.g[A0][0];
    let at = CTYPE_TABLE.wrapping_add(ch as u32);
    c.g[A1][0] = sx(at);
    let upper = Addr(at).lbu(c) & 1;
    c.g[V1][0] = upper;
    c.g[V0][0] = if upper != 0 {
        sx((ch as u32).wrapping_add(0x20))
    } else {
        ch
    };
    abi::ret(c);
}

// Flags (kept in s3).

// Registers the original keeps its state in.
// FILE *fp
// va_list (8-byte slots)
// characters consumed
// integer base

// ---------------------------------------------------------------------------
// strncmp (0x416b18)

// ---------------------------------------------------------------------------
// _strtod_r (newlib's David Gay strtod on soft-float doubles)
// ---------------------------------------------------------------------------

#[cfg(test)]
pub(crate) const STRTOD_BFREE: Callee = Callee {
    addr: 0x0042_05b8,
    f: ee::s15::_Bfree,
};

#[cfg(test)]
pub(crate) const STRTOD_LSHIFT: Callee = Callee {
    addr: 0x0042_0cc8,
    f: ee::s15::__lshift,
};

#[cfg(test)]
pub(crate) const STRTOD_MDIFF: Callee = Callee {
    addr: 0x0042_0e90,
    f: ee::s15::__mdiff,
};

// Stages, named after their guest address. The ones marked "head" are loop
// heads with an event check on their back edge: the trampoline re-enters the
// function there after an unwind.

// ---------------------------------------------------------------------------
// strncasecmp (0x41ab78)

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::difftest::check;

    use crate::difftest::events::driven;

    pub(crate) use crate::game::seg::seg_2fe810::tests::oc383_machine;

    #[test]
    fn tolower_matches() {
        check(ee::s15::f_0041ea18__generated, tolower, 300, &|c, seed| {
            let mut r = oc383_machine(c, seed, 0xea18, 0x0041_ea18);
            let ch = if seed < 256 {
                seed
            } else {
                r.next_u32() & 0x1ff
            };
            c.g[A0][0] = if seed % 7 == 6 {
                sx(ch | 0xffff_ff00)
            } else {
                ch as u64
            };
        });
    }

    driven!(strtod_t_gen_driven, ssx3_ee::s15::f_004198d8__generated);
}
