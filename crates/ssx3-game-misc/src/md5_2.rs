//! `md5_2` (misc), native (`docs/plans/single-loop.md`, cluster n32, list
//! `list-n32-misc-md5-2`): `MD5_Transform` (0x0031c350).
//!
//! `MD5_Transform` folds one 64-byte block into the four-state-word `MD5_CTX` at `ctx + 0x08`
//! (the 64-bit bit count at `ctx + 0x00` is untouched). An aligned block is read as sixteen
//! little-endian words with `lw`; an unaligned block is assembled from its bytes with `lbu`
//! (the compiled body first copies it into a frame scratch buffer). The 64 MD5 steps use
//! wrapping 32-bit arithmetic, then the feed-forward re-reads each state word in the compiled
//! body's order (`a`, `d`, `c`, `b`) and stores its sum. The whole update happens before any
//! state store, and `v0` is the new state word `b` (sign-extended, as `set_ret` leaves it).
//!
//! Floats: none. Not reproduced on purpose: cycle charges, the guest stack frame, saved
//! registers and spills, the unaligned copy buffer, leftover scratch GPRs other than `v0`, and
//! event back-edge delivery timing (native code charges no cycles). Kernel services: none. Calls:
//! none. No function is held out of `TYPED`.

use crate::abi::{ret, set_ret};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt};

// --- Guest data and offsets. -------------------------------------------------------------------

/// `MD5_CTX` offset of the four state words `abcd[4]` (after the 64-bit bit count).
const MD5_STATE: u32 = 0x08;

/// The block is 64 bytes, sixteen little-endian words.
const MD5_BLOCK_WORDS: usize = 16;

/// The MD5 sine constants `K[i] = floor(|sin(i + 1)| * 2^32)` (RFC 1321).
const MD5_SINE: [u32; 64] = [
    0xd76a_a478,
    0xe8c7_b756,
    0x2420_70db,
    0xc1bd_ceee,
    0xf57c_0faf,
    0x4787_c62a,
    0xa830_4613,
    0xfd46_9501,
    0x6980_98d8,
    0x8b44_f7af,
    0xffff_5bb1,
    0x895c_d7be,
    0x6b90_1122,
    0xfd98_7193,
    0xa679_438e,
    0x49b4_0821,
    0xf61e_2562,
    0xc040_b340,
    0x265e_5a51,
    0xe9b6_c7aa,
    0xd62f_105d,
    0x0244_1453,
    0xd8a1_e681,
    0xe7d3_fbc8,
    0x21e1_cde6,
    0xc337_07d6,
    0xf4d5_0d87,
    0x455a_14ed,
    0xa9e3_e905,
    0xfcef_a3f8,
    0x676f_02d9,
    0x8d2a_4c8a,
    0xfffa_3942,
    0x8771_f681,
    0x6d9d_6122,
    0xfde5_380c,
    0xa4be_ea44,
    0x4bde_cfa9,
    0xf6bb_4b60,
    0xbebf_bc70,
    0x289b_7ec6,
    0xeaa1_27fa,
    0xd4ef_3085,
    0x0488_1d05,
    0xd9d4_d039,
    0xe6db_99e5,
    0x1fa2_7cf8,
    0xc4ac_5665,
    0xf429_2244,
    0x432a_ff97,
    0xab94_23a7,
    0xfc93_a039,
    0x655b_59c3,
    0x8f0c_cc92,
    0xffef_f47d,
    0x8584_5dd1,
    0x6fa8_7e4f,
    0xfe2c_e6e0,
    0xa301_4314,
    0x4e08_11a1,
    0xf753_7e82,
    0xbd3a_f235,
    0x2ad7_d2bb,
    0xeb86_d391,
];

/// Per-step left rotations, four per round.
const MD5_SHIFTS: [[u32; 4]; 4] = [
    [7, 12, 17, 22],
    [5, 9, 14, 20],
    [4, 11, 16, 23],
    [6, 10, 15, 21],
];

// --- Pure core. --------------------------------------------------------------------------------

/// Run the 64 MD5 steps over `words` from `state` and return the final round registers
/// `[a, b, c, d]` before feed-forward.
pub fn md5_transform_rounds(state: [u32; 4], words: &[u32; MD5_BLOCK_WORDS]) -> [u32; 4] {
    let [mut a, mut b, mut c, mut d] = state;
    for step in 0..64 {
        let (mix, k) = match step / 16 {
            0 => ((b & c) | (!b & d), step),
            1 => ((d & b) | (!d & c), (5 * step + 1) % 16),
            2 => (b ^ c ^ d, (3 * step + 5) % 16),
            _ => (c ^ (b | !d), (7 * step) % 16),
        };
        let sum = a
            .wrapping_add(mix)
            .wrapping_add(words[k])
            .wrapping_add(MD5_SINE[step]);
        let next = b.wrapping_add(sum.rotate_left(MD5_SHIFTS[step / 16][step % 4]));
        (a, b, c, d) = (d, next, b, c);
    }
    [a, b, c, d]
}

// --- MD5_Transform (0x31c350). -----------------------------------------------------------------

/// `void MD5_Transform(MD5_CTX *ctx, const unsigned char block[64])` (0x31c350): fold one
/// 64-byte block into the MD5 state at `ctx + 0x08`; returns the new state word `b` (`v0`).
pub fn md5_transform(c: &mut Cpu, ctx: u32, block: u32) -> u32 {
    let state: [u32; 4] =
        std::array::from_fn(|i| c.lw(ctx.wrapping_add(MD5_STATE + 4 * i as u32)) as u32);
    let words: [u32; MD5_BLOCK_WORDS] = if block & 3 == 0 {
        std::array::from_fn(|i| c.lw(block.wrapping_add(4 * i as u32)) as u32)
    } else {
        std::array::from_fn(|i| {
            let p = block.wrapping_add(4 * i as u32);
            u32::from_le_bytes([
                c.lbu(p) as u8,
                c.lbu(p.wrapping_add(1)) as u8,
                c.lbu(p.wrapping_add(2)) as u8,
                c.lbu(p.wrapping_add(3)) as u8,
            ])
        })
    };
    let round = md5_transform_rounds(state, &words);

    // Feed-forward: each state word is re-read and summed in the order a, d, c, b.
    let mut out = [0u32; 4];
    for i in [0usize, 3, 2, 1] {
        let addr = ctx.wrapping_add(MD5_STATE + 4 * i as u32);
        out[i] = (c.lw(addr) as u32).wrapping_add(round[i]);
        c.sw(addr, u64::from(out[i]));
    }
    out[1]
}

// --- Register adapter. -------------------------------------------------------------------------

fn a_md5_transform(c: &mut Cpu) {
    adapt(c, e_md5_transform)
}

fn e_md5_transform(c: &mut Cpu, a: &Args) -> Done {
    let ctx = a.w(0);
    let block = a.w(1);
    Ok(Out::word(md5_transform(c, ctx, block)))
}

/// The replacements of this unit: (address, adapter, name).
/// MD5_Transform called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_md5_transform(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0031c350;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_md5_transform)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ctx = x0;
        let block = x1;
        let v = md5_transform(c, ctx, block);
        set_ret(c, v);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[(0x0031_c350, a_md5_transform, "MD5_Transform")];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes;
    use crate::difftest::{DATA, Rng, fill};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};

    /// This module's gate word and magic (`target/gate/native/n32/gates.tsv` row `md5_2`).
    const GATE: u32 = DATA + 0x4ac0;
    const MAGIC: u32 = 0x5e32_003d;

    /// Private fixture range: `DATA + 0x174_0000 .. DATA + 0x178_0000`.
    const F: u32 = DATA + 0x174_0000;
    const RESULT: u32 = F;
    const RESULT_PC: u32 = F + 8;
    const CTX: u32 = F + 0x1000;
    const INPUT: u32 = F + 0x2000;

    const ENTRY: u32 = 0x0031_c350;

    /// RFC 1321 initial state.
    const INIT: [u32; 4] = [0x6745_2301, 0xefcd_ab89, 0x98ba_dcfe, 0x1032_5476];

    /// The padded block of `"abc"` (RFC 1321 A.5 test 3).
    const RFC_BLOCK: [u8; 64] = [
        0x61, 0x62, 0x63, 0x80, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, //
        0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, //
        0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, //
        0, 0, 0, 0, 0, 0, 0, 0, 0x18, 0, 0, 0, 0, 0, 0, 0,
    ];

    fn wrapped(c: &mut Cpu, f: fn(&mut Cpu)) {
        f(c);
        let v = c.g[V0][0];
        let pc = c.pc;
        c.bus.write64(RESULT, v);
        c.bus.write64(RESULT_PC, pc as u64);
    }

    fn new_md5_transform(c: &mut Cpu) {
        wrapped(c, a_md5_transform)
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
    /// both alignment arms (seed % 4: aligned block and misalignments 1, 2, 3 through the byte
    /// assembly); all 64 MD5 steps in each of the four rounds; feed-forward stores of all four
    /// state words; block patterns zero, all ones, the RFC `"abc"` padded block and random bytes;
    /// state words RFC initial, zero, all ones and random; input blocks both separate from `ctx`
    /// and aliasing the state at `ctx + 8 + misalign` (seeds 64..127); high halves of `ctx`/
    /// `block`/`ra` varied; `v0` and return pc compared through `RESULT`/`RESULT_PC`. Not
    /// reached: no uncovered path (the old body has no other branches; the event back edge is
    /// absent here).
    #[test]
    fn md5_transform_boundary() {
        fakes::boundary_mapped(
            new_md5_transform,
            128,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ ENTRY as u64, 0);
                c.pc = ENTRY;
                c.bus.write64(RESULT, 0);
                c.bus.write64(RESULT_PC, 0);
                c.bus.write32(GATE, MAGIC);
                let misalign = seed % 4;
                let pattern = (seed / 4) % 4;
                let state_kind = (seed / 16) % 4;
                let alias = seed / 64 != 0;
                fill(c, &mut r, CTX, 0x80 / 4);
                fill(c, &mut r, INPUT - 0x20, 0x100 / 4);
                let block: [u8; 64] = match pattern {
                    0 => [0; 64],
                    1 => [0xff; 64],
                    2 => RFC_BLOCK,
                    _ => std::array::from_fn(|_| r.next_u32() as u8),
                };
                let data = if alias {
                    CTX + MD5_STATE + misalign
                } else {
                    INPUT + misalign
                };
                for (i, &b) in block.iter().enumerate() {
                    c.bus.write8(data + i as u32, b);
                }
                let state: [u32; 4] = match state_kind {
                    0 => INIT,
                    1 => [0; 4],
                    2 => [u32::MAX; 4],
                    _ => [r.next_u32(), r.next_u32(), r.next_u32(), r.next_u32()],
                };
                for (i, &w) in state.iter().enumerate() {
                    c.bus.write32(CTX + MD5_STATE + 4 * i as u32, w);
                }
                c.g[A0][0] = high(&mut r, seed) | CTX as u64;
                c.g[A1][0] = high(&mut r, seed / 2 + 1) | data as u64;
                c.g[A2][0] = r.next_u32() as u64;
                c.g[A3][0] = r.next_u32() as u64;
                c.g[RA][0] =
                    high(&mut r, seed / 3 + 2) | 0x0040_0000u32.wrapping_add(8 * seed) as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }
}
