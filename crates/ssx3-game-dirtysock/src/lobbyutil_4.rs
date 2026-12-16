//! `lobbyutil_4` (dirtysock): the MD5 block compression `CryptMD5_Transform`
//! (0x003f2220), native (`docs/plans/single-loop.md`, cluster n21, list
//! `list-n21-dirtysock-lobbyutil-4`).
//!
//! The MD5 context stays in guest RAM at its game layout: the four digest words at `+4`, `+8`,
//! `+0xc`, `+0x10` and the 64-byte block at `+0x14`. The decoded block words, constants and
//! saved registers that the old body kept in its `0x120`-byte guest stack frame are plain Rust
//! locals here; the function makes no guest calls. The old decode loop's back-edge event check
//! is kept as `event_due`/`deliver_event_here` at the same point (native code charges no cycles,
//! so the 60 Hz boundary fixtures do not deliver an event there).
//!
//! Floats: none. Not reproduced on purpose: cycle charges, the stack frame and saved registers,
//! and the stale GPR leftovers other than the returned `v0` (the updated digest word `B`).
//! Kernel services: none.

use crate::abi::{arg, ret, set_ret};
use crate::events::{deliver_event_here, event_due};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// MD5 context offsets (`CryptMD5_Context`).
const MD5_STATE_A: u32 = 0x04;
const MD5_STATE_B: u32 = 0x08;
const MD5_STATE_C: u32 = 0x0c;
const MD5_STATE_D: u32 = 0x10;
const MD5_BLOCK: u32 = 0x14;
const MD5_BLOCK_BYTES: u32 = 64;
const MD5_WORD_BYTES: u32 = 4;
const MD5_WORDS: usize = (MD5_BLOCK_BYTES / MD5_WORD_BYTES) as usize;

/// The old decode loop's event back-edge address.
const MD5_DECODE_HEAD: u32 = 0x003f_2258;

/// MD5 round constants and rotation amounts.
#[rustfmt::skip]
const MD5_CONSTANTS: [u32; 64] = [
    0xd76a_a478, 0xe8c7_b756, 0x2420_70db, 0xc1bd_ceee,
    0xf57c_0faf, 0x4787_c62a, 0xa830_4613, 0xfd46_9501,
    0x6980_98d8, 0x8b44_f7af, 0xffff_5bb1, 0x895c_d7be,
    0x6b90_1122, 0xfd98_7193, 0xa679_438e, 0x49b4_0821,
    0xf61e_2562, 0xc040_b340, 0x265e_5a51, 0xe9b6_c7aa,
    0xd62f_105d, 0x0244_1453, 0xd8a1_e681, 0xe7d3_fbc8,
    0x21e1_cde6, 0xc337_07d6, 0xf4d5_0d87, 0x455a_14ed,
    0xa9e3_e905, 0xfcef_a3f8, 0x676f_02d9, 0x8d2a_4c8a,
    0xfffa_3942, 0x8771_f681, 0x6d9d_6122, 0xfde5_380c,
    0xa4be_ea44, 0x4bde_cfa9, 0xf6bb_4b60, 0xbebf_bc70,
    0x289b_7ec6, 0xeaa1_27fa, 0xd4ef_3085, 0x0488_1d05,
    0xd9d4_d039, 0xe6db_99e5, 0x1fa2_7cf8, 0xc4ac_5665,
    0xf429_2244, 0x432a_ff97, 0xab94_23a7, 0xfc93_a039,
    0x655b_59c3, 0x8f0c_cc92, 0xffef_f47d, 0x8584_5dd1,
    0x6fa8_7e4f, 0xfe2c_e6e0, 0xa301_4314, 0x4e08_11a1,
    0xf753_7e82, 0xbd3a_f235, 0x2ad7_d2bb, 0xeb86_d391,
];

const MD5_ROTATIONS: [[u32; 4]; 4] = [
    [7, 12, 17, 22],
    [5, 9, 14, 20],
    [4, 11, 16, 23],
    [6, 10, 15, 21],
];

/// `void CryptMD5_Transform(CryptMD5_Context* context)` (0x3f2220): compress the 64-byte
/// block following the digest state into the four state words; returns the updated `B` word
/// (the old body leaves it in `v0`).
pub fn crypt_md5_transform(c: &mut Cpu, context: u32) -> u32 {
    let block = context.wrapping_add(MD5_BLOCK);
    let mut words = [0u32; MD5_WORDS];
    // The compiler's decode loop walks the block from its last word down to its first,
    // assembling each little-endian word from four descending byte loads.
    for index in (0..MD5_WORDS).rev() {
        let at = block.wrapping_add((index as u32).wrapping_mul(MD5_WORD_BYTES));
        let byte3 = c.lbu(at.wrapping_add(3)) as u32;
        let byte2 = c.lbu(at.wrapping_add(2)) as u32;
        let byte1 = c.lbu(at.wrapping_add(1)) as u32;
        let byte0 = c.lbu(at) as u32;
        words[index] = (byte3 << 24) | (byte2 << 16) | (byte1 << 8) | byte0;
        if index != 0 && event_due(c) {
            deliver_event_here(c, MD5_DECODE_HEAD);
        }
    }

    let init_a = c.lw(context.wrapping_add(MD5_STATE_A)) as u32;
    let init_b = c.lw(context.wrapping_add(MD5_STATE_B)) as u32;
    let init_c = c.lw(context.wrapping_add(MD5_STATE_C)) as u32;
    let init_d = c.lw(context.wrapping_add(MD5_STATE_D)) as u32;
    let (mut a, mut b, mut cw, mut d) = (init_a, init_b, init_c, init_d);
    for step in 0..64usize {
        let round = step / MD5_WORDS;
        let (mix, word_index) = match round {
            0 => ((b & cw) | (!b & d), step),
            1 => ((d & b) | (!d & cw), (5 * step + 1) % MD5_WORDS),
            2 => (b ^ cw ^ d, (3 * step + 5) % MD5_WORDS),
            _ => (cw ^ (b | !d), (7 * step) % MD5_WORDS),
        };
        let sum = a
            .wrapping_add(MD5_CONSTANTS[step])
            .wrapping_add(mix)
            .wrapping_add(words[word_index]);
        let rotation = MD5_ROTATIONS[round][step % 4];
        let next = b.wrapping_add(sum.rotate_left(rotation));
        (a, b, cw, d) = (d, next, b, cw);
    }

    let updated_a = init_a.wrapping_add(a);
    let updated_b = init_b.wrapping_add(b);
    let updated_c = init_c.wrapping_add(cw);
    let updated_d = init_d.wrapping_add(d);
    // The old epilogue writes the state words in the order A, D, C, B.
    c.sw(context.wrapping_add(MD5_STATE_A), u64::from(updated_a));
    c.sw(context.wrapping_add(MD5_STATE_D), u64::from(updated_d));
    c.sw(context.wrapping_add(MD5_STATE_C), u64::from(updated_c));
    c.sw(context.wrapping_add(MD5_STATE_B), u64::from(updated_b));
    updated_b
}

// --- Adapter. ----------------------------------------------------------------------------------

fn a_crypt_md5_transform(c: &mut Cpu) {
    let updated_b = crypt_md5_transform(c, arg(c, 0));
    set_ret(c, updated_b);
    ret(c);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] =
    &[(0x003f_2220, a_crypt_md5_transform, "CryptMD5_Transform")];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes;
    use crate::difftest::{fill, DATA};
    use ssx3_ee_rt::cpu::reg::*;
    use ssx3_ee_rt::cpu::sx;

    const ENTRY: u32 = 0x003f_2220;
    const GATE: u32 = DATA + 0x2850;
    const MAGIC: u32 = 0x5e21_0016;
    const RESULT: u32 = DATA + 0x10f00;
    const CONTEXT_BASE: u32 = DATA + 0x10000;

    fn old(c: &mut Cpu) {
        ssx3_ee::s14::f_003f2220__generated(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    fn typed(c: &mut Cpu) {
        a_crypt_md5_transform(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    /// Leaf (no guest calls). Branches: the 16-word descending decode loop (all 16 words
    /// decoded, event-due check false in every round because `next_event` is the cycle budget);
    /// all four MD5 rounds and their 64 steps over randomised digest/block state; the four
    /// state-word stores A, D, C, B and the returned `v0` (updated `B`). The event-due true
    /// branch is not reached by the 60 Hz boundary fixtures.
    #[test]
    fn crypt_md5_transform_boundary() {
        fakes::boundary_mapped(
            old,
            typed,
            120,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ ENTRY as u64, 0);
                c.bus.write32(GATE, MAGIC);
                c.pc = ENTRY;
                c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
                c.bus.write64(RESULT, 0);
                let context = CONTEXT_BASE + 0x40 * (seed % 16);
                fill(c, &mut r, context, 0x60 / 4);
                c.g[A0][0] = sx(context);
            },
            fakes::kernel_map,
            &[],
        );
    }
}
