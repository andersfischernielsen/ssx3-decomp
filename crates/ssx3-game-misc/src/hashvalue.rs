//! `hashvalue` (misc), native (`docs/plans/single-loop.md`, cluster n32, list
//! `list-n32-misc-hashvalue-1`): `StrHashElf` (0x00317618).
//!
//! `StrHashElf` is a leaf: it walks the NUL-terminated guest string at `s` with a byte load
//! (`lbu`; the separate signed `lb` only tests for NUL), sign-extends each character into the
//! ELF hash step `h = (h << 4) + c`, folds the top nibble back in at `>> 23` (not the textbook
//! `>> 24`), then stores the 32-bit hash at `*out` and returns it. Only the low 32 bits of the
//! pointers are addresses; high argument words are ignored. The hash always ends with bit 31
//! clear (the top nibble is folded away), so the old `v0` equals the 32-bit hash.
//!
//! Not reproduced on purpose: cycle charges, event back-edge delivery timing (native code
//! charges no cycles, so the fixtures never make an event due), and the pointer/counter scratch
//! registers left behind by the loop. Kernel services: none.

use crate::abi::{arg, ret, set_ret};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// One step of the game's ELF string hash: add the sign-extended character and fold the top
/// nibble back in at bit 5 (`>> 23`).
pub fn hash_step(h: u32, ch: u8) -> u32 {
    let h = (h << 4).wrapping_add(ch as i8 as i32 as u32);
    let top = h & 0xf000_0000;
    if top != 0 {
        h ^ (top >> 23) ^ top
    } else {
        h
    }
}

/// `u32 StrHashElf(u32 *out, const char *s)` (0x00317618): hash the NUL-terminated guest
/// string at `s`, store the hash at `*out`, and return it.
pub fn str_hash_elf(c: &mut Cpu, out: u32, s: u32) -> u32 {
    let mut h = 0u32;
    let mut p = s;
    loop {
        let b = c.bus.read8(p);
        if b == 0 {
            break;
        }
        h = hash_step(h, b);
        p = p.wrapping_add(1);
    }
    c.bus.write32(out, h);
    h
}

fn a_str_hash_elf(c: &mut Cpu) {
    let out = arg(c, 0);
    let s = arg(c, 1);
    let h = str_hash_elf(c, out, s);
    set_ret(c, h);
    ret(c);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[(0x0031_7618, a_str_hash_elf, "StrHashElf")];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes;
    use crate::difftest::{Rng, DATA};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};

    /// This module's gate word and magic (`target/gate/native/n32/gates.tsv` row `hashvalue`).
    const GATE: u32 = DATA + 0x4a90;
    const MAGIC: u32 = 0x5e32_003a;

    /// Private fixture range: `DATA + 0x174_0000 .. DATA + 0x178_0000`.
    const F: u32 = DATA + 0x174_0000;
    const RESULT: u32 = F;
    const RESULT_PC: u32 = F + 8;
    const STR: u32 = F + 0x1000;
    const OUT: u32 = F + 0x2000;
    const MAX_LEN: u32 = 80;

    const ENTRY: u32 = 0x0031_7618;

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.bus.write64(RESULT, 0);
        c.bus.write64(RESULT_PC, 0);
        c.bus.write32(GATE, MAGIC);
        r
    }

    fn wrapped(c: &mut Cpu, f: fn(&mut Cpu)) {
        f(c);
        let v = c.g[V0][0];
        let pc = c.pc;
        c.bus.write64(RESULT, v);
        c.bus.write64(RESULT_PC, pc as u64);
    }

    fn old_str_hash_elf(c: &mut Cpu) {
        wrapped(c, ssx3_ee::s10::f_00317618__generated)
    }

    fn new_str_hash_elf(c: &mut Cpu) {
        wrapped(c, a_str_hash_elf)
    }

    fn high(r: &mut Rng, seed: u32) -> u64 {
        match seed % 4 {
            0 => 0,
            1 => 0xdead_beef_0000_0000,
            2 => 0xffff_ffff_0000_0000,
            _ => (r.next_u32() as u64) << 32,
        }
    }

    /// Leaf (no calls; `boundary_mapped` with the kernel map and no skipped ranges). Branches:
    /// empty string (first byte NUL, loop skipped); non-empty strings hitting the fold branch
    /// (top nibble nonzero, immediately with 0x80/0xff and after enough ASCII bytes) and the
    /// non-fold branch; signed-character extension for 0x80..0xff; lengths 0..3, 7..9, 16, 18,
    /// 24, 32, 33, 49, 63 and 79; pointer and `ra` high halves varied (ignored); `*out`
    /// pre-filled and overwritten; v0 and return pc compared through `RESULT`/`RESULT_PC`. Not
    /// reached: the event back edge inside the loop (native code charges no cycles, so the
    /// fixtures never make an event due).
    #[test]
    fn str_hash_elf_boundary() {
        fakes::boundary_mapped(
            old_str_hash_elf,
            new_str_hash_elf,
            256,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                const LONG: [u32; 5] = [18, 32, 49, 63, MAX_LEN - 1];
                let len = match seed % 16 {
                    0 => 0,
                    1 => 1,
                    2 => 2,
                    3 => 3,
                    4 => 7,
                    5 => 8,
                    6 => 9,
                    7 => 16,
                    8 => 24,
                    9 => 33,
                    _ => LONG[(seed / 16) as usize % LONG.len()],
                };
                for i in 0..len {
                    let b = match seed.wrapping_add(i * 13) % 9 {
                        0 => 0x80,
                        1 => 0xff,
                        2 => 0x7f,
                        3 => 0x41,
                        4 => 0xe9,
                        5 => 0x01,
                        6 => 0xfe,
                        _ => (r.next_u32() % 255 + 1) as u8,
                    };
                    c.bus.write8(STR + i, b);
                }
                c.bus.write8(STR + len, 0);
                c.bus.write32(OUT, r.next_u32());
                let out = if seed % 11 == 0 {
                    STR.wrapping_sub(0x10)
                } else {
                    OUT
                };
                c.g[A0][0] = high(&mut r, seed) | out as u64;
                c.g[A1][0] = high(&mut r, seed / 2 + 1) | STR as u64;
                c.g[A2][0] = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
                c.g[A3][0] = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
                c.g[RA][0] =
                    high(&mut r, seed / 3 + 2) | 0x0040_0000u32.wrapping_add(8 * seed) as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }
}
