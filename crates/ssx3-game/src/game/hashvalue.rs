//! `src/hashvalue.cpp`: hand-written replacements.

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
        use crate::difftest::vectors::{Digest, check_outcome};
        for (i, s) in cases.iter().enumerate() {
            let mut d = Digest::default();
            d.u64(str_hash(s) as u64);
            check_outcome(i as u32, &d);
        }
    }
}
