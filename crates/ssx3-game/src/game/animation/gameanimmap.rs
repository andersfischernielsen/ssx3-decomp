//! `src/animation/gameanimmap.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

#[allow(unused_imports)]
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
#[allow(unused_imports)]
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::difftest::check;

    use crate::difftest::scramble;
    use crate::difftest::Rng;
    use crate::difftest::DATA;

    /// Leaf setters and getters: random registers, argument pointing at the
    /// data area, struct contents random.
    pub(crate) fn oc438_leaf(gen: GuestFn, hand: GuestFn, entry: u32) {
        check(gen, hand, 200, &|c, seed| {
            let mut r = Rng(0x1eaf ^ entry as u64 ^ (seed as u64) << 32);
            scramble(c, &mut r);
            c.pc = entry;
            let p = DATA + (r.next_u32() & 0xf_ff00 & !3);
            c.g[A0][0] = p as u64;
            for k in 0..0x40 {
                c.bus.write32(p + 4 * k, r.next_u32());
            }
            // Flag bytes and ids: zero, small, negative, any.
            let word = match seed % 4 {
                0 => 0,
                1 => 1,
                2 => 0x8000_0000,
                _ => r.next_u32(),
            };
            c.bus.write32(p + 8, word);
            c.bus.write32(p, word ^ 0xe5);
        });
    }
}
