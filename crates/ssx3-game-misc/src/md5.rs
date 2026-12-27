//! `md5` (misc), native (cluster n32, list `list-n32-misc-md5-1`): `MD5_Init` (0x0031d368),
//! `MD5_HashString64` (0x00317690), `MD5_HashString64Discard` (0x003176f0), `MD5_HashString`
//! (0x00317710) and `MD5_HashStringDiscard` (0x00317798), in list order.
//!
//! The MD5 context (6 words, `lo`, `hi`, `a`, `b`, `c`, `d`) and the 16-byte digest live on the
//! old body's stack frame at named offsets below. `MD5_Init` writes the initial state words
//! straight to `ctx`; its old body leaves `v0 = 0x10325476`. Calls into code that is still
//! register-level stay whole-lane calls by address (`call_full`: `a0`..`a3`, `t0`..`t3`, whole
//! 64-bit `v0`), so the call logs match the old bodies'. The two discard wrappers lend a
//! one-call stack buffer as the hidden out pointer to their legacy callee and never read it back
//! (accepted Rule 4 one-call out bridge); their whole 64-bit result lanes are preserved.
//!
//! `MD5_HashString64` (0x00317690) and `MD5_HashString` (0x00317710) are native: the context
//! and digest scratch the old bodies kept on their frames (`MD5_Init`/`MD5_Update`/`MD5_Final`
//! chain) are a Rust value. `md5_string_digest_value` reads the NUL-terminated string and returns
//! the 16 digest bytes (`md5_value`, RFC 1321 over `md5_2::md5_transform_rounds`); the two bodies
//! store them at their out pointers in the old store order (aliasing of the outputs with each
//! other or with the string is visible in RAM, so the order stays). They make no guest calls.
//!
//! Floats: none. Not reproduced on purpose: cycle charges, guest stack frames and saved registers
//! (apart from the one-call out scratch of the discard wrappers), stale argument registers for callees that ignore them,
//! event back-edge delivery timing (native code charges no cycles, so the 60 Hz boundary fixtures
//! never make an event due), and register leftovers other than `v0`. Kernel services: none.

use crate::abi::{arg, arg64, ret, set_ret};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::md5_2::md5_transform_rounds;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

/// `MD5_HashString64` (`0x00317690`) and `MD5_HashString` (`0x00317710`).
const MD5_HASH_STRING64: u32 = 0x0031_7690;
const MD5_HASH_STRING: u32 = 0x0031_7710;

// --- Guest layouts, offsets and frame sizes. ---------------------------------------------------

/// `MD5_CTX` fields (`md5.cpp`): `lo`, `hi`, `a`, `b`, `c`, `d`; the 64-byte buffer follows at
/// `+0x18` (context size `0x58`).
const MD5_CTX_LO: u32 = 0x00;
const MD5_CTX_HI: u32 = 0x04;
const MD5_CTX_A: u32 = 0x08;
const MD5_CTX_B: u32 = 0x0c;
const MD5_CTX_C: u32 = 0x10;
const MD5_CTX_D: u32 = 0x14;

/// Initial state words written by `MD5_Init`; the last one loaded into `v0` is `d`.
const MD5_INIT_A: u32 = 0x6745_2301;
const MD5_INIT_B: u32 = 0xefcd_ab89;
const MD5_INIT_C: u32 = 0x98ba_dcfe;
const MD5_INIT_D: u32 = 0x1032_5476;

/// MD5 block size in bytes.
const MD5_BLOCK: usize = 64;

/// Old frame sizes of the two discard wrappers (the hidden out scratch at `sp+0`).
const DISCARD64_FRAME: u32 = 0x20;
const DISCARD128_FRAME: u32 = 0x30;

// --- Helpers. ----------------------------------------------------------------------------------

/// Run `f` in a scratch frame of `bytes` bytes below `sp`; restored on normal completion (the old
/// frames stay lowered when a callee unwinds).
fn with_stack<T>(c: &mut Cpu, bytes: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let old = c.g[SP][0];
    let base = (old as u32).wrapping_sub(bytes);
    c.g[SP][0] = sx(base);
    let r = f(c, base);
    if r.is_ok() {
        c.g[SP][0] = old;
    }
    r
}

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

// --- MD5_Init (0x0031d368). --------------------------------------------------------------------

/// `void MD5_Init(MD5_CTX *ctx)` (0x31d368): store the RFC 1321 initial state words and clear
/// the bit count. The compiled body leaves the last state word in `v0`.
pub fn md5_init(c: &mut Cpu, ctx: u32) {
    c.sw(ctx.wrapping_add(MD5_CTX_A), u64::from(MD5_INIT_A));
    c.sw(ctx.wrapping_add(MD5_CTX_D), u64::from(MD5_INIT_D));
    c.sw(ctx.wrapping_add(MD5_CTX_B), u64::from(MD5_INIT_B));
    c.sw(ctx.wrapping_add(MD5_CTX_C), u64::from(MD5_INIT_C));
    c.sw(ctx.wrapping_add(MD5_CTX_HI), 0);
    c.sw(ctx.wrapping_add(MD5_CTX_LO), 0);
}

fn a_md5_init(c: &mut Cpu) {
    let ctx = arg(c, 0);
    md5_init(c, ctx);
    set_ret(c, MD5_INIT_D);
    ret(c);
}

// --- MD5_HashString64Discard (0x003176f0). ----------------------------------------------------

/// `ulong MD5_HashString64Discard(const char *str)` (0x3176f0; `GetHashValue64`): call
/// `MD5_HashString64(stack_scratch, str)` and return its whole 64-bit digest word. The stack
/// output scratch is never read back.
pub fn md5_hash_string64_discard(c: &mut Cpu, str_full: u64) -> R<u64> {
    with_stack(c, DISCARD64_FRAME, |c, _frame| -> R<u64> {
        let out = c.g[SP][0];
        call_full(c, MD5_HASH_STRING64, [out, str_full, 0, 0, 0, 0, 0, 0])
    })
}

fn a_md5_hash_string64_discard(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = md5_hash_string64_discard(c, arg64(c, 0));
    done_u64(c, ra, r);
}

// --- MD5_HashStringDiscard (0x00317798). ------------------------------------------------------

/// `sHash128 MD5_HashStringDiscard(const char *str)` (0x317798; `GetHashValue128`, hidden
/// 16-byte return slot in `a0`, string in `a1`): call `MD5_HashString(sret, stack_scratch, str)`
/// and return the whole 64-bit `sret` lane. The stack output scratch is never read back.
pub fn md5_hash_string_discard(c: &mut Cpu, sret_full: u64, str_full: u64) -> R<u64> {
    with_stack(c, DISCARD128_FRAME, |c, _frame| -> R<u64> {
        let out2 = c.g[SP][0];
        call_full(
            c,
            MD5_HASH_STRING,
            [sret_full, out2, str_full, 0, 0, 0, 0, 0],
        )?;
        Ok(sret_full)
    })
}

fn a_md5_hash_string_discard(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = md5_hash_string_discard(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

// --- Owned MD5 value. --------------------------------------------------------------------------

/// The 16 digest bytes `MD5_Init`, `MD5_Update` and `MD5_Final` leave for `data` (RFC 1321).
pub fn md5_value(data: &[u8]) -> [u8; 16] {
    let mut state = [MD5_INIT_A, MD5_INIT_B, MD5_INIT_C, MD5_INIT_D];
    let bits = (data.len() as u64).wrapping_mul(8);
    // Message, the 0x80 pad byte, zeros up to 56 mod 64, then the little-endian bit count.
    let mut padded = data.to_vec();
    padded.push(0x80);
    while padded.len() % MD5_BLOCK != 56 {
        padded.push(0);
    }
    padded.extend_from_slice(&bits.to_le_bytes());
    for block in padded.as_chunks::<MD5_BLOCK>().0 {
        let words: [u32; 16] = std::array::from_fn(|i| {
            u32::from_le_bytes([
                block[4 * i],
                block[4 * i + 1],
                block[4 * i + 2],
                block[4 * i + 3],
            ])
        });
        let round = md5_transform_rounds(state, &words);
        for i in 0..4 {
            state[i] = state[i].wrapping_add(round[i]);
        }
    }
    let mut digest = [0u8; 16];
    for (i, word) in state.iter().enumerate() {
        digest[4 * i..4 * i + 4].copy_from_slice(&word.to_le_bytes());
    }
    digest
}

/// The digest of the NUL-terminated guest string at `str_ptr`.
pub fn md5_string_digest_value(c: &mut Cpu, str_ptr: u32) -> [u8; 16] {
    let mut bytes = Vec::new();
    let mut p = str_ptr;
    loop {
        let b = c.lbu(p) as u8;
        if b == 0 {
            break;
        }
        bytes.push(b);
        p = p.wrapping_add(1);
    }
    md5_value(&bytes)
}

fn low_word(digest: &[u8; 16]) -> u64 {
    u64::from_le_bytes(digest[..8].try_into().unwrap())
}

fn high_word(digest: &[u8; 16]) -> u64 {
    u64::from_le_bytes(digest[8..].try_into().unwrap())
}

// --- MD5_HashString64 (0x00317690). ------------------------------------------------------------

/// `ulong MD5_HashString64(ulong *out, char *str)` (0x317690): store the low 8 digest bytes at
/// `*out` and return them (whole 64-bit `v0`).
pub fn md5_hash_string64(c: &mut Cpu, out: u32, str_ptr: u32) -> u64 {
    let hash = low_word(&md5_string_digest_value(c, str_ptr));
    c.sd(out, hash);
    hash
}

fn a_md5_hash_string64(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let hash = md5_hash_string64(c, arg(c, 0), arg(c, 1));
    done_u64(c, ra, Ok(hash));
}

// --- MD5_HashString (0x00317710). --------------------------------------------------------------

/// `sHash128 MD5_HashString(sHash128 *sret, ulong *out, char *str)` (0x317710): write the digest
/// at both `sret` and `out` (high word reloaded from `out+8` after the first three stores, as the
/// old body did), and return the whole 64-bit `sret` lane.
pub fn md5_hash_string(c: &mut Cpu, sret_full: u64, out: u32, str_ptr: u32) -> u64 {
    let digest = md5_string_digest_value(c, str_ptr);
    let sret = sret_full as u32;
    c.sd(out.wrapping_add(8), high_word(&digest));
    c.sd(out, low_word(&digest));
    c.sd(sret, low_word(&digest));
    let high2 = c.ld(out.wrapping_add(8));
    c.sd(sret.wrapping_add(8), high2);
    sret_full
}

fn a_md5_hash_string(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = md5_hash_string(c, arg64(c, 0), arg(c, 1), arg(c, 2));
    done_u64(c, ra, Ok(v));
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0031_d368, a_md5_init, "MD5_Init"),
    (0x0031_7690, a_md5_hash_string64, "MD5_HashString64"),
    (0x0031_7710, a_md5_hash_string, "MD5_HashString"),
    (
        0x0031_76f0,
        a_md5_hash_string64_discard,
        "MD5_HashString64Discard",
    ),
    (
        0x0031_7798,
        a_md5_hash_string_discard,
        "MD5_HashStringDiscard",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::{
        a_md5_hash_string, a_md5_hash_string_discard, a_md5_hash_string64,
        a_md5_hash_string64_discard, a_md5_init,
    };
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, Rng, elf_image, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::Cpu;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};
    use ssx3_ee_rt::cpu::sx;
    use std::ptr::addr_of_mut;

    /// This module's gate word and magic (`target/gate/native/n32/gates.tsv` row `md5`).
    const GATE: u32 = DATA + 0x4ab0;
    const MAGIC: u32 = 0x5e32_003c;

    /// Private fixture range: `DATA + 0x174_0000 .. DATA + 0x178_0000`.
    const F: u32 = DATA + 0x174_0000;
    const RESULT: u32 = F;
    const RESULT_PC: u32 = F + 8;
    const CFG_UNWIND: u32 = F + 0x20;
    const CTX: u32 = F + 0x1000;
    const OUT0: u32 = F + 0x2000;
    const OUT1: u32 = F + 0x2100;
    const STR: u32 = F + 0x4000;

    const ENTRY_INIT: u32 = 0x0031_d368;
    const ENTRY_HASH64: u32 = 0x0031_7690;
    const ENTRY_HASH64_DISCARD: u32 = 0x0031_76f0;
    const ENTRY_HASH: u32 = 0x0031_7710;
    const ENTRY_HASH_DISCARD: u32 = 0x0031_7798;

    fn record(c: &mut Cpu) {
        let v = c.g[V0][0];
        let pc = c.pc as u64;
        c.bus.write64(RESULT, v);
        c.bus.write64(RESULT_PC, pc);
    }

    macro_rules! pair {
        ($old:ident, $new:ident, $oldf:expr, $adm:expr) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                record(c);
            }
            fn $new(c: &mut Cpu) {
                ($adm)(c);
                record(c);
            }
        };
    }

    pair!(
        old_init,
        new_init,
        ssx3_ee::s10::f_0031d368__generated,
        a_md5_init
    );
    // The typed hash bodies make no guest calls: the old chain runs real and folded.
    pair!(
        old_hash64,
        new_hash64,
        |c: &mut Cpu| fakes::fold(c, ssx3_ee::s10::f_00317690__generated),
        a_md5_hash_string64
    );
    pair!(
        old_hash64_discard,
        new_hash64_discard,
        ssx3_ee::s10::f_003176f0__generated,
        a_md5_hash_string64_discard
    );
    pair!(
        old_hash,
        new_hash,
        |c: &mut Cpu| fakes::fold(c, ssx3_ee::s10::f_00317710__generated),
        a_md5_hash_string
    );
    pair!(
        old_hash_discard,
        new_hash_discard,
        ssx3_ee::s10::f_00317798__generated,
        a_md5_hash_string_discard
    );

    // Gated unwind fakes on the legacy MD5 callees (fall back to the generated body otherwise).
    fn fake_hash64(c: &mut Cpu) {
        if c.bus.read32(GATE) == MAGIC && c.bus.read32(CFG_UNWIND) == 3 {
            c.pc = 0xdead_0003;
            return;
        }
        fall_back(
            c,
            prev_cell(fake_hash64),
            ssx3_ee::s10::f_00317690__generated,
        );
    }

    fn fake_hash(c: &mut Cpu) {
        if c.bus.read32(GATE) == MAGIC && c.bus.read32(CFG_UNWIND) == 4 {
            c.pc = 0xdead_0004;
            return;
        }
        fall_back(c, prev_cell(fake_hash), ssx3_ee::s10::f_00317710__generated);
    }

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317690),
                fake_hash64,
                prev_cell(fake_hash64),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317710),
                fake_hash,
                prev_cell(fake_hash),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write64(RESULT, 0);
        c.bus.write64(RESULT_PC, 0);
        c.bus.write32(CFG_UNWIND, 0);
        arm(c);
        r
    }

    fn full(r: &mut Rng) -> u64 {
        ((r.next_u32() as u64) << 32) | r.next_u32() as u64
    }

    fn high(r: &mut Rng, seed: u32) -> u64 {
        match seed % 4 {
            0 => 0,
            1 => 0xdead_beef_0000_0000,
            2 => 0xffff_ffff_0000_0000,
            _ => (r.next_u32() as u64) << 32,
        }
    }

    fn string_len(r: &mut Rng, seed: u32) -> usize {
        const LENS: [usize; 12] = [0, 1, 54, 55, 56, 57, 63, 64, 65, 119, 127, 128];
        if seed % 13 == 12 {
            (r.next_u32() % 160) as usize
        } else {
            LENS[(seed % 12) as usize]
        }
    }

    /// Fill the string region with random bytes and write a non-empty string of a length that
    /// spans the padding boundaries; returns its aligned base.
    fn put_string(c: &mut Cpu, r: &mut Rng, seed: u32) -> u32 {
        let len = string_len(r, seed);
        let base = STR + 0x10 * (seed % 4);
        fill(c, r, STR, 0x300 / 4);
        for i in 0..len {
            let b = 1 + (r.next_u32() % 95) as u8;
            c.bus.write8(base.wrapping_add(i as u32), b);
        }
        c.bus.write8(base.wrapping_add(len as u32), 0);
        base
    }

    /// Leaf (no calls; `boundary_mapped` with the kernel map and no skipped ranges). Branches:
    /// none (straight-line six stores); seeds vary the context offset (16 aligned slots), its
    /// ignored high `a0` lane and surrounding RAM; `v0` (0x10325476) and the return pc are
    /// compared through `RESULT`/`RESULT_PC`. Not reached: none.
    #[test]
    fn md5_init_boundary() {
        fakes::boundary_mapped(
            old_init,
            new_init,
            96,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_INIT);
                let ctx = CTX + 0x20 * (seed % 16);
                fill(c, &mut r, CTX, 0x300 / 4);
                c.g[A0][0] = high(&mut r, seed) | ctx as u64;
                c.g[A1][0] = full(&mut r);
                c.g[A2][0] = full(&mut r);
                c.g[A3][0] = full(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// `MD5_HashString64` (the old chain `MD5_Init`/`strlen`/`MD5_Update`/`MD5_Final` runs real and
    /// folded; the typed body makes no calls). Branches: no body branches; string lengths 0, 1,
    /// 54..57, 63..65, 119, 127, 128 and random cover the padding/transform arms of the old
    /// chain; output pointer and incoming high lanes varied; whole 64-bit digest `v0` and pc
    /// compared. Not reproduced: the old unwind levels inside the chain (no calls left).
    #[test]
    fn md5_hash_string64_boundary() {
        fakes::boundary_mapped(
            old_hash64,
            new_hash64,
            96,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_HASH64);
                elf_image(c);
                // MD5 finalization appends a one bit followed by zeroes.
                c.bus.ram[0x48_daf8..0x48_daf8 + 64].fill(0);
                c.bus.write8(0x0048_daf8, 0x80);
                let base = put_string(c, &mut r, seed);
                let out = OUT0 + 8 * (seed % 16);
                fill(c, &mut r, OUT0, 0x200 / 4);
                c.g[A0][0] = high(&mut r, seed) | out as u64;
                c.g[A1][0] = high(&mut r, seed / 2 + 1) | base as u64;
                c.g[A2][0] = full(&mut r);
                c.g[A3][0] = full(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// The owned digest equals the RFC 1321 vectors.
    #[test]
    fn md5_value_vectors() {
        let hex = |d: [u8; 16]| d.iter().map(|b| format!("{b:02x}")).collect::<String>();
        assert_eq!(
            hex(super::md5_value(b"")),
            "d41d8cd98f00b204e9800998ecf8427e"
        );
        assert_eq!(
            hex(super::md5_value(b"abc")),
            "900150983cd24fb0d6963f7d28e17f72"
        );
        assert_eq!(
            hex(super::md5_value(
                b"12345678901234567890123456789012345678901234567890123456789012345678901234567890"
            )),
            "57edf4a22be3c955ac49da2e2107b67a"
        );
    }

    /// Installed `MD5_HashString64Discard`. Branches: no body branches; unwind at
    /// `MD5_HashString64` (level 3); string lengths across the padding boundary; whole 64-bit
    /// digest `v0` and pc compared. Not reached: none.
    #[test]
    fn md5_hash_string64_discard_boundary() {
        fakes::boundary(old_hash64_discard, new_hash64_discard, 96, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_HASH64_DISCARD);
            elf_image(c);
            let base = put_string(c, &mut r, seed);
            c.bus
                .write32(CFG_UNWIND, if seed % 12 == 11 { 3 } else { 0 });
            c.g[A0][0] = high(&mut r, seed) | base as u64;
            c.g[A1][0] = full(&mut r);
            c.g[A2][0] = full(&mut r);
            c.g[A3][0] = full(&mut r);
        });
    }

    /// `MD5_HashString` (old chain real and folded; the typed body makes no calls). Branches: no body branches; unwind at `MD5_Update` (level 1) and
    /// `MD5_Final` (level 2); output aliasing covers distinct, swapped, equal, `sret == out+8`
    /// (the post-store high reload), `sret == string` and `out == string`; string lengths across
    /// the padding boundary; whole 64-bit `v0` and pc compared.
    #[test]
    fn md5_hash_string_boundary() {
        fakes::boundary_mapped(
            old_hash,
            new_hash,
            96,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_HASH);
                elf_image(c);
                // MD5 finalization appends a one bit followed by zeroes.
                c.bus.ram[0x48_daf8..0x48_daf8 + 64].fill(0);
                c.bus.write8(0x0048_daf8, 0x80);
                let base = put_string(c, &mut r, seed);
                fill(c, &mut r, OUT0, 0x300 / 4);
                let (out0, out1) = match seed % 8 {
                    0 => (OUT0, OUT1),
                    1 => (OUT1, OUT0),
                    2 => (OUT0, OUT0),
                    3 => (OUT1 + 8, OUT1),
                    4 => (OUT1, OUT1 - 8),
                    5 => (base, OUT1),
                    6 => (OUT0, base),
                    _ => (OUT0 + 0x80, OUT1 + 0x80),
                };
                c.g[A0][0] = high(&mut r, seed) | out0 as u64;
                c.g[A1][0] = high(&mut r, seed / 2 + 1) | out1 as u64;
                c.g[A2][0] = high(&mut r, seed / 3 + 2) | base as u64;
                c.g[A3][0] = full(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// Installed `MD5_HashStringDiscard`. Branches: no body branches; unwind at `MD5_HashString`
    /// (level 4); `sret` distinct or aliasing the string; string lengths across the padding
    /// boundary; whole 64-bit `v0` and pc compared. Not reached: none.
    #[test]
    fn md5_hash_string_discard_boundary() {
        fakes::boundary(old_hash_discard, new_hash_discard, 96, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_HASH_DISCARD);
            elf_image(c);
            let base = put_string(c, &mut r, seed);
            fill(c, &mut r, OUT0, 0x300 / 4);
            let out0 = if seed % 6 == 5 {
                base
            } else {
                OUT0 + 0x10 * (seed % 16)
            };
            c.bus
                .write32(CFG_UNWIND, if seed % 12 == 11 { 4 } else { 0 });
            c.g[A0][0] = high(&mut r, seed) | out0 as u64;
            c.g[A1][0] = high(&mut r, seed / 2 + 1) | base as u64;
            c.g[A2][0] = full(&mut r);
            c.g[A3][0] = full(&mut r);
        });
    }
}
