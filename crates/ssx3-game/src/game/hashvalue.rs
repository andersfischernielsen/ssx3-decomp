//! `src/hashvalue.cpp`: hand-written replacements.

use crate::abi::r32;
use crate::abi::ret;
use crate::events::deliver_event_here;
use crate::events::event_due;
use crate::guest::Addr;
#[cfg(test)]
use ssx3_ee as ee;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[(0x0031_7618, str_hash_elf, "StrHashElf")];

/// One step of the game's string hash: an ELF hash over *signed* chars that
/// folds the top nibble back in at bit 5 (`>> 23`, where the textbook ELF
/// hash uses `>> 24`).
#[inline(always)]
fn hash_step(h: u32, ch: u8) -> u32 {
    let h = (h << 4).wrapping_add(ch as i8 as i32 as u32);
    let top = h & 0xf000_0000;
    if top != 0 {
        h ^ (top >> 23) ^ top
    } else {
        h
    }
}

/// `GetHashValue32(const char*)` computed natively: the hash of `s` up to its
/// first NUL (or the end of the slice). Equals what the guest `StrHash`
/// (0x317670) returns for the same bytes.
pub fn str_hash(s: &[u8]) -> u32 {
    s.iter()
        .take_while(|&&b| b != 0)
        .fold(0, |h, &b| hash_step(h, b))
}

/// `u32 StrHashElf(u32* out, const char* s)` (0x317618): the classic ELF
/// string hash (`h = (h << 4) + c`, fold the top nibble back in), with the
/// characters sign-extended; stores it at `*out` and returns it.
pub fn str_hash_elf(c: &mut Cpu) {
    c.cycles += 4;
    let mut s = c.g[A1][0];
    c.g[V0][0] = Addr(s as u32).lb(c);
    c.g[V1][0] = 0;
    c.g[A2][0] = Addr(s as u32).lbu(c);
    if c.g[V0][0] != 0 {
        c.cycles += 2;
        c.g[A3][0] = 0xffff_ffff_f000_0000;
        loop {
            c.cycles += 7;
            let ch = sx((((c.g[A2][0] as u32) << 24) as i32 >> 24) as u32);
            let h = sx((c.g[V1][0] as u32) << 4);
            let h = sx((h as u32).wrapping_add(ch as u32));
            c.g[V0][0] = ch;
            c.g[V1][0] = h;
            c.g[A2][0] = h & c.g[A3][0];
            s = sx((s as u32).wrapping_add(1));
            c.g[A1][0] = s;
            if c.g[A2][0] != 0 {
                c.cycles += 3;
                c.g[V0][0] = h ^ sx((c.g[A2][0] as u32) >> 23);
                c.g[V1][0] = c.g[V0][0] ^ c.g[A2][0];
            }
            c.cycles += 3;
            c.g[V0][0] = Addr(s as u32).lb(c);
            c.g[A2][0] = Addr(s as u32).lbu(c);
            if c.g[V0][0] == 0 {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, 0x0031_7630);
            }
        }
    }
    c.cycles += 3;
    Addr(r32(c, A0)).sw(c, c.g[V1][0]);
    c.g[V0][0] = c.g[V1][0];
    ret(c);
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::difftest::check;

    use crate::difftest::fresh;

    use crate::difftest::Rng;
    use crate::difftest::DATA;
    use crate::difftest::RA as SENTINEL;

    /// The native helper agrees with the guest function.
    #[test]
    fn str_hash_native_matches_guest() {
        let mut r = Rng(0x5157_4a54);
        let mut cases: Vec<Vec<u8>> = [
            &b"cGameLoadState"[..],
            &b""[..],
            &b"a"[..],
            &b"EventSelect"[..],
            &b"\xff\x80\x7f long string with high bytes \xe9\xe8 and more text"[..],
        ]
        .iter()
        .map(|s| s.to_vec())
        .collect();
        for _ in 0..40 {
            let n = r.next_u32() % 64;
            cases.push((0..n).map(|_| (r.next_u32() as u8).max(1)).collect());
        }
        for s in cases {
            let mut c = fresh();
            for (i, &b) in s.iter().enumerate() {
                c.bus.write8(DATA + i as u32, b);
            }
            c.bus.write8(DATA + s.len() as u32, 0);
            c.g[A0][0] = sx(DATA);
            c.g[RA][0] = SENTINEL as u64;
            c.pc = 0x0031_7670;
            ssx3_ee::s10::f_00317670__generated(&mut c);
            assert_eq!(c.pc, SENTINEL);
            assert_eq!(c.g[V0][0] as u32, str_hash(&s), "{s:x?}");
            assert_eq!(c.g[V0][0], sx(str_hash(&s)));
        }
    }

    use crate::difftest::fakes::machine;

    /// StrHashElf: random strings of 0..40 bytes with high-bit characters
    /// (sign extension) and lengths that fold the top nibble.
    #[test]
    fn str_hash_elf_matches() {
        check(
            ee::s10::f_00317618__generated,
            str_hash_elf,
            300,
            &|c, seed| {
                let mut r = machine(c, seed, 0x317618, 0);
                c.pc = 0x0031_7618;
                let len = seed % 41;
                for i in 0..len {
                    let mut b = r.next_u32() as u8;
                    if b == 0 {
                        b = 0x41;
                    }
                    c.bus.write8(DATA + 0x100 + i, b);
                }
                c.bus.write8(DATA + 0x100 + len, 0);
                c.g[A0][0] = sx(DATA);
                c.g[A1][0] = sx(DATA + 0x100);
            },
        );
    }
}
