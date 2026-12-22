//! `src/md5.cpp`: hand-written replacements (moved from the
//! batch modules by `tools/reorg_modules.py`).

use crate::call::call_ptr;
use crate::call::guest;

use crate::call::Frame;

#[cfg(test)]
use ssx3_ee as ee;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[
    (0x0031_7690, md5_hash_string64, "MD5_HashString64"),
    (0x0031_7710, md5_hash_string, "MD5_HashString"),
];

pub(crate) mod callee {

    pub(crate) use crate::game::mem::memstd::callee::MD5_UPDATE;

    pub(crate) use crate::game::misc::callee::MD5_FINAL;
    pub(crate) use crate::game::misc::callee::MD5_INIT;
}

/// `uint64_t MD5_HashString(const char *s, void *out, ...)` (0x317710):
/// hash `s` with MD5, writing the 128-bit digest to `out` and the first 16
/// bytes over `s`, returning `s`.
pub fn md5_hash_string(c: &mut Cpu) {
    use callee::*;
    guest(c, |c| {
        c.cycles += 33;
        let frame = Frame::open(c, 0xb0);
        frame.save(c, 18, 0x80);
        frame.save(c, 16, 0xa0);
        c.g[S2][0] = c.g[A0][0];
        frame.save(c, 17, 0x90);
        c.g[S0][0] = c.g[A2][0];
        c.g[S1][0] = c.g[A1][0];
        frame.save_ra(c, 0x70);
        c.g[A0][0] = c.g[SP][0];
        MD5_INIT.call(c, 0x0031_7738)?;
        c.g[A0][0] = c.g[S0][0];
        call_ptr(c, 0x0041_6810, 0x0031_7740)?;
        c.g[A2][0] = c.g[V0][0];
        c.g[A0][0] = c.g[SP][0];
        c.g[A1][0] = c.g[S0][0];
        MD5_UPDATE.call(c, 0x0031_7750)?;
        c.g[A0][0] = c.g[SP][0];
        c.g[A1][0] = sx(frame.at(c, 0x60));
        MD5_FINAL.call(c, 0x0031_775c)?;
        c.g[V1][0] = c.ld(frame.at(c, 0x68));
        c.g[V0][0] = c.g[S2][0];
        c.g[A0][0] = c.ld(frame.at(c, 0x60));
        c.sd((c.g[S1][0] as u32).wrapping_add(0x8), c.g[V1][0]);
        c.sd(c.g[S1][0] as u32, c.g[A0][0]);
        c.sd(c.g[S2][0] as u32, c.g[A0][0]);
        frame.restore(c, 16, 0xa0);
        c.g[V1][0] = c.ld((c.g[S1][0] as u32).wrapping_add(0x8));
        frame.restore(c, 17, 0x90);
        c.sd((c.g[S2][0] as u32).wrapping_add(0x8), c.g[V1][0]);
        frame.restore(c, 18, 0x80);
        frame.restore_ra(c, 0x70);
        frame.close(c);
        Ok(())
    })
}

/// `uint64_t MD5_HashString64(const char *s, void *out)` (0x317690): hash
/// `s` with MD5, writing the digest to the stack context and its low word
/// to `out`, returning the low digest word.
pub fn md5_hash_string64(c: &mut Cpu) {
    use callee::*;
    guest(c, |c| {
        c.cycles += 24;
        let frame = Frame::open(c, 0xa0);
        frame.save(c, 17, 0x80);
        frame.save(c, 16, 0x90);
        c.g[S1][0] = c.g[A0][0];
        frame.save_ra(c, 0x70);
        c.g[A0][0] = c.g[SP][0];
        c.g[S0][0] = c.g[A1][0];
        MD5_INIT.call(c, 0x0031_76b0)?;
        c.g[A0][0] = c.g[S0][0];
        call_ptr(c, 0x0041_6810, 0x0031_76b8)?;
        c.g[A2][0] = c.g[V0][0];
        c.g[A0][0] = c.g[SP][0];
        c.g[A1][0] = c.g[S0][0];
        MD5_UPDATE.call(c, 0x0031_76c8)?;
        c.g[A0][0] = c.g[SP][0];
        c.g[A1][0] = sx(frame.at(c, 0x60));
        MD5_FINAL.call(c, 0x0031_76d4)?;
        c.g[V0][0] = c.ld(frame.at(c, 0x60));
        frame.restore(c, 16, 0x90);
        c.sd(c.g[S1][0] as u32, c.g[V0][0]);
        frame.restore(c, 17, 0x80);
        frame.restore_ra(c, 0x70);
        frame.close(c);
        Ok(())
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::difftest::check;

    use crate::difftest::DATA;

    use crate::difftest::fakes::machine;

    use crate::difftest::require_paths;

    driven!(upd_gen, ee::s10::f_0031d3a8__generated);

    driven!(muf_gen, ee::s10::f_0031d4d0__generated);

    use crate::difftest::events::driven;

    driven!(fin_carry_gen, ee::s10::f_0031d4d0__generated);

    driven!(fin_edge2_gen, ee::s10::f_0031d4d0__generated);

    /// `MD5_HashString`: the digest overwrites the string's first 16 bytes
    /// and the out area on both sides.
    #[test]
    fn md5_hash_string_matches() {
        check(
            ee::s10::f_00317710__generated,
            md5_hash_string,
            100,
            &|c, seed| {
                let mut r = machine(c, seed, 0x0031_7710, 0);
                let len = match seed % 8 {
                    0 => 0,
                    1 => 1,
                    2 => 55,
                    3 => 56,
                    4 => 57,
                    5 => 63,
                    6 => 64,
                    _ => (r.next_u32() % 65) as usize,
                };
                let out = DATA + 0x100;
                let s = DATA + 0x200;
                for i in 0..4 {
                    c.bus.write32(out + 4 * i, 0xeeee_0000 + i);
                }
                for i in 0..len {
                    c.bus.write8(s + i as u32, 1 + (r.next_u32() % 95) as u8);
                }
                c.bus.write8(s + len as u32, 0);
                for i in 0..0x10 {
                    c.bus.write8(s + len as u32 + 1 + i, 0x80 + i as u8);
                }
                c.g[A0][0] = s as u64;
                c.g[A1][0] = out as u64;
                c.g[A2][0] = s as u64;
                c.pc = 0x0031_7710;
            },
        );
        require_paths(ee::s10::f_00317710__generated, 100, &[2004], &|c, seed| {
            let mut r = machine(c, seed, 0x0031_7710, 0);
            let len = match seed % 8 {
                0 => 0,
                1 => 1,
                2 => 55,
                3 => 56,
                4 => 57,
                5 => 63,
                6 => 64,
                _ => (r.next_u32() % 65) as usize,
            };
            let out = DATA + 0x100;
            let s = DATA + 0x200;
            for i in 0..4 {
                c.bus.write32(out + 4 * i, 0xeeee_0000 + i);
            }
            for i in 0..len {
                c.bus.write8(s + i as u32, 1 + (r.next_u32() % 95) as u8);
            }
            c.bus.write8(s + len as u32, 0);
            for i in 0..0x10 {
                c.bus.write8(s + len as u32 + 1 + i, 0x80 + i as u8);
            }
            c.g[A0][0] = s as u64;
            c.g[A1][0] = out as u64;
            c.g[A2][0] = s as u64;
            c.pc = 0x0031_7710;
        });
    }

    /// `MD5_HashString64`: strings from empty across the padding boundary,
    /// hashed into a prefilled out word on both sides.
    #[test]
    fn md5_hash_string64_matches() {
        check(
            ee::s10::f_00317690__generated,
            md5_hash_string64,
            100,
            &|c, seed| {
                let mut r = machine(c, seed, 0x0031_7690, 0);
                let len = match seed % 8 {
                    0 => 0,
                    1 => 1,
                    2 => 55,
                    3 => 56,
                    4 => 57,
                    5 => 63,
                    6 => 64,
                    _ => (r.next_u32() % 65) as usize,
                };
                let out = DATA + 0x100;
                let s = DATA + 0x200;
                for i in 0..4 {
                    c.bus.write32(out + 4 * i, 0xeeee_0000 + i);
                }
                for i in 0..len {
                    c.bus.write8(s + i as u32, 1 + (r.next_u32() % 95) as u8);
                }
                c.bus.write8(s + len as u32, 0);
                c.g[A0][0] = out as u64;
                c.g[A1][0] = s as u64;
                c.pc = 0x0031_7690;
            },
        );
        require_paths(
            ee::s10::f_00317690__generated,
            100,
            &[
                1995, 2033, 2040, 2054, 2056, 2068, 2084, 2089, 2096, 2105, 2110, 2112, 2124, 2133,
                2152, 3052, 3586, 3593, 3635,
            ],
            &|c, seed| {
                let mut r = machine(c, seed, 0x0031_7690, 0);
                let len = match seed % 8 {
                    0 => 0,
                    1 => 1,
                    2 => 55,
                    3 => 56,
                    4 => 57,
                    5 => 63,
                    6 => 64,
                    _ => (r.next_u32() % 65) as usize,
                };
                let out = DATA + 0x100;
                let s = DATA + 0x200;
                for i in 0..4 {
                    c.bus.write32(out + 4 * i, 0xeeee_0000 + i);
                }
                for i in 0..len {
                    c.bus.write8(s + i as u32, 1 + (r.next_u32() % 95) as u8);
                }
                c.bus.write8(s + len as u32, 0);
                c.g[A0][0] = out as u64;
                c.g[A1][0] = s as u64;
                c.pc = 0x0031_7690;
            },
        );
    }
}
