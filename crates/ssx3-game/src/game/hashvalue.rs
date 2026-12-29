//! `src/hashvalue.cpp`: hand-written replacements.

#[cfg(test)]
use ssx3_ee_rt::cpu::reg::*;
#[cfg(test)]
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;

/// Replacements in this unit: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

/// One step of the game's string hash: an ELF hash over *signed* chars that
/// folds the top nibble back in at bit 5 (`>> 23`, where the textbook ELF
/// hash uses `>> 24`).
#[inline(always)]
fn hash_step(h: u32, ch: u8) -> u32 {
    let h = (h << 4).wrapping_add(ch as i8 as i32 as u32);
    let top = h & 0xf000_0000;
    if top != 0 { h ^ (top >> 23) ^ top } else { h }
}

/// `GetHashValue32(const char*)` computed natively: the hash of `s` up to its
/// first NUL (or the end of the slice). Equals what the guest `StrHash`
/// (0x317670) returns for the same bytes.
pub fn str_hash(s: &[u8]) -> u32 {
    s.iter()
        .take_while(|&&b| b != 0)
        .fold(0, |h, &b| hash_step(h, b))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    use crate::difftest::fresh;

    use crate::difftest::DATA;
    use crate::difftest::RA as SENTINEL;
    use crate::difftest::Rng;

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
        // Without the oracle (replay, record) the native hash alone: its value per case is the
        // outcome the live run certified against the guest function.
        if crate::difftest::vectors::replay() {
            use crate::difftest::vectors::{Digest, check_outcome};
            for (i, s) in cases.iter().enumerate() {
                let mut d = Digest::default();
                d.u64(str_hash(s) as u64);
                check_outcome(i as u32, &d);
            }
            return;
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
}
