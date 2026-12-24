//! libc strncpy (0x00416ce0). Copy forward at the original access widths,
//! using the probed value for each wide store. A byte copy
//! finishes the tail and pads through the requested length after a NUL.

use crate::abi;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::{A0, V0, V1};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;

const ONES: u64 = 0x0101_0101_0101_0101;
const HIGHS: u64 = 0x8080_8080_8080_8080;

struct Cursor {
    dst: u32,
    src: u32,
    left: u64,
}

impl Cursor {
    fn advance(&mut self, bytes: u32) {
        self.dst = self.dst.wrapping_add(bytes);
        self.src = self.src.wrapping_add(bytes);
        // Only the initial unsigned comparison gets the full incoming count.
        self.left = sx((self.left as u32).wrapping_sub(bytes));
    }
}

/// The last wide probe or copied block survives the byte loop.
enum Scan {
    Bytes,
    Word(u64),
    Block(u128),
    Hit { upper_mask: u64, summary: u64 },
}

/// Independent byte subtractions. The first block subtracts from the
/// complement too, so every byte below 0x7f forces the byte loop. Only
/// the second block uses the usual NUL test.
fn block_mask(block: u128, first: bool) -> u128 {
    u128::from_le_bytes(block.to_le_bytes().map(|b| {
        let input = if first { !b } else { b };
        input.wrapping_sub(1) & !b & 0x80
    }))
}

/// A failed word probe leaves the complement of the probed word.
fn copy_words(c: &mut Cpu, pos: &mut Cursor) -> u64 {
    loop {
        let word = c.bus.read64(pos.src);
        if word.wrapping_sub(ONES) & !word & HIGHS != 0 {
            return !word;
        }
        c.bus.write64(pos.dst, word);
        pos.advance(8);
        if pos.left < 8 {
            return word;
        }
    }
}

fn copy_aligned(c: &mut Cpu, pos: &mut Cursor) -> Scan {
    let alignment = pos.src | pos.dst;
    if alignment & 7 != 0 || pos.left < 8 {
        return Scan::Bytes;
    }
    if alignment & 15 != 0 {
        return Scan::Word(copy_words(c, pos));
    }
    if pos.left < 16 {
        return Scan::Bytes;
    }

    let block = c.bus.read128(pos.src);
    let mask = block_mask(block, true);
    if mask != 0 {
        let upper_mask = (mask >> 64) as u64;
        return Scan::Hit {
            upper_mask,
            summary: mask as u64 | upper_mask,
        };
    }
    c.bus.write128(pos.dst, block);
    pos.advance(16);
    if pos.left < 16 {
        return Scan::Block(block);
    }

    let block = c.bus.read128(pos.src);
    let mask = block_mask(block, false);
    if mask != 0 {
        // The second probe folds the two halves into a temporary. Only
        // the upper mask survives in the secondary result.
        let upper_mask = (mask >> 64) as u64;
        return Scan::Hit {
            upper_mask,
            summary: upper_mask,
        };
    }
    // At least two words remain. The probe already checked the first.
    c.bus.write64(pos.dst, block as u64);
    pos.advance(8);
    let last = copy_words(c, pos);
    Scan::Block((block & !(u64::MAX as u128)) | last as u128)
}

fn strncpy(c: &mut Cpu, dst: u32, src: u32, count: u64) -> Scan {
    let mut pos = Cursor {
        dst,
        src,
        left: count,
    };
    let scan = copy_aligned(c, &mut pos);
    let mut padding = false;
    while pos.left != 0 {
        let byte = if padding { 0 } else { c.bus.read8(pos.src) };
        c.bus.write8(pos.dst, byte);
        pos.advance(1);
        padding = byte == 0;
    }
    scan
}

fn a_strncpy(c: &mut Cpu) {
    let dst = abi::arg64(c, 0);
    let src = abi::arg(c, 1);
    let count = abi::arg64(c, 2);
    let scan = strncpy(c, dst as u32, src, count);
    abi::set_reg(c, V0, dst);
    match scan {
        Scan::Bytes => {}
        Scan::Word(word) => abi::set_reg(c, V1, word),
        Scan::Block(block) => {
            abi::set_gpr128(c, V0, dst as u128);
            abi::set_gpr128(c, V1, block);
        }
        Scan::Hit {
            upper_mask,
            summary,
        } => {
            // pcpyud pairs the upper mask with the high half of a0.
            let high = abi::gpr128(c, A0) & !(u64::MAX as u128);
            abi::set_gpr128(c, V0, (upper_mask as u128) << 64 | dst as u128);
            abi::set_gpr128(c, V1, high | summary as u128);
        }
    }
    abi::ret(c);
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[(0x0041_6ce0, a_strncpy, "strncpy")];

#[cfg(test)]
#[cfg(feature = "ee-reference")]
mod tests {
    use super::*;
    use crate::difftest::{DATA, fakes};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A1, A2, RA, SP};

    const RESULT: u32 = DATA + 0x6c_1000;
    const SRC: u32 = RESULT + 0x330;
    const DST: u32 = RESULT + 0x530;
    const SPR: u32 = 0x7000_0140;
    const ENTRY: u32 = 0x0041_6ce0;

    fn run(c: &mut Cpu, entry: GuestFn) {
        entry(c);
        for (i, reg) in [V0, V1, SP, RA].into_iter().enumerate() {
            let value = abi::gpr128(c, reg);
            c.bus.write128(RESULT + 16 * i as u32, value);
        }
        c.bus.write32(RESULT + 0x40, c.pc);
        c.bus.write32(RESULT + 0x44, c.f[0]);
        // boundary_mapped compares RAM. Mirror the scratchpad window and guards.
        for offset in (0..0x120).step_by(16) {
            let value = c.bus.read128(SPR - 16 + offset);
            c.bus.write128(RESULT + 0x100 + offset, value);
        }
    }

    #[test]
    fn strncpy_negative_count_decrement() {
        // A full copy with -1 would traverse almost 4 GiB.
        for bytes in [1, 8, 16] {
            let mut pos = Cursor {
                dst: 0,
                src: 0,
                left: u64::MAX,
            };
            pos.advance(bytes);
            assert_eq!(pos.left, u64::MAX - u64::from(bytes));
        }
    }

    #[test]
    fn strncpy_boundary() {
        // Source, destination, count, first NUL (outside the copy for truncation).
        const CASES: &[(u32, u32, u64, u32)] = &[
            (SRC, DST, 0, 0),
            (SRC + 1, DST, 1, 0),
            (SRC, DST + 3, 1, 1),
            (SRC + 3, DST + 5, 17, 6),
            (SRC + 7, DST, 33, 32),
            (SRC, DST + 7, 33, 33),
            (SRC + 8, DST, 7, 2),
            (SRC, DST + 8, 8, 8),
            (SRC + 8, DST + 8, 8, 0),
            (SRC, DST + 8, 9, 7),
            (SRC + 8, DST, 15, 10),
            (SRC + 8, DST, 24, 13),
            (SRC + 8, DST, 40, 40),
            (SRC, DST + 8, 43, 41),
            (SRC, DST, 8, 4),
            (SRC, DST, 15, 15),
            (SRC, DST, 16, 0),
            (SRC, DST, 16, 15),
            (SRC, DST, 16, 16),
            (SRC, DST, 17, 16),
            (SRC, DST, 24, 23),
            (SRC, DST, 31, 25),
            (SRC, DST, 32, 16),
            (SRC, DST, 32, 27),
            (SRC, DST, 32, 32),
            (SRC, DST, 33, 33),
            (SRC, DST, 55, 38),
            (SRC, DST, 55, 52),
            (SRC, DST, 56, 56),
            (SRC, SRC, 48, 34),
            (SRC, SRC + 1, 33, 12),
            (SRC, SRC - 1, 33, 12),
            (SRC, SRC + 8, 48, 20),
            (SRC, SRC - 8, 48, 20),
            (SRC, SRC + 16, 48, 24),
            (SRC, SRC - 16, 48, 24),
            (SPR, DST, 55, 38),
            (SRC, SPR, 55, 18),
            (SRC + 8, SPR + 8, 39, 13),
            (SPR + 3, DST + 1, 39, 28),
            (SPR, SPR + 16, 48, 21),
            (SPR + 3, SPR + 1, 33, 0),
            // Signed-negative full counts with bounded low words.
            (SRC + 1, DST, 0xffff_ffff_0000_0003, 1),
            // The NUL forces a byte fallback before any wide decrement.
            // A prematurely truncated count would skip the probes.
            (SRC + 8, DST, 0xffff_ffff_0000_0003, 1),
            (SRC, DST, 0xffff_ffff_0000_0003, 1),
            (SRC + 8, DST, 0xffff_ffff_0000_0008, 8),
            (SRC, DST, 0xffff_ffff_0000_0010, 16),
        ];
        fakes::boundary_mapped(
            |c| run(c, ssx3_ee::s15::f_00416ce0__generated),
            |c| run(c, a_strncpy),
            2 * CASES.len() as u32,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, ENTRY as u64, 0);
                c.pc = ENTRY;
                let (src, dst, count, nul) = CASES[seed as usize / 2 % CASES.len()];
                for offset in 0..0x120 {
                    c.bus.write8(SPR - 16 + offset, r.next_u32() as u8 | 1);
                    c.bus.write8(DST - 16 + offset, r.next_u32() as u8 | 1);
                    c.bus.write8(SRC - 16 + offset, r.next_u32() as u8 | 1);
                }
                // 0x7f and 0xff pass the first probe. Bytes below 0x7f
                // at the same position in both halves test the OR of the masks.
                // In the second block a low nonzero byte must pass the NUL test.
                for i in 0..64 {
                    c.bus.write8(src + i, r.next_u32() as u8 | 0x80);
                }
                c.bus.write8(src + 2, 0x7f);
                c.bus.write8(src + 9, 0xff);
                if seed & 1 != 0 {
                    c.bus.write8(src + 3, 0x7e);
                    c.bus.write8(src + 11, 0x41);
                } else {
                    c.bus.write8(src + 20, 0x41);
                }
                c.bus.write8(src + nul, 0);
                abi::set_reg(c, A0, 0x93ab_cdef_0000_0000 | dst as u64);
                abi::set_reg(c, A1, 0xa579_2468_0000_0000 | src as u64);
                abi::set_reg(c, A2, count);
            },
            fakes::kernel_map,
            &[],
        );
    }
}
