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
//! Held out of `TYPED` under Rule 4 (private guest-stack scratch written by legacy callees and
//! passed on / read back by typed code; the typed bodies and boundary tests are kept below in
//! `held`/`tests` for the record):
//! - `MD5_HashString64` (0x00317690): `MD5_Init` writes the 0x58-byte `MD5_CTX` at
//!   `frame+0x00..frame+0x57`, `MD5_Update` rewrites it and passes it on to `MD5_Transform`,
//!   `MD5_Final` reads it and writes the 16-byte digest at `frame+0x60..frame+0x6f`; the body
//!   reads the low 8 bytes (`frame+0x60..frame+0x67`) back and stores them at `*out` (and returns
//!   them). Exact frontier: `frame+0x00..frame+0x57` (context across `MD5_Init`/`MD5_Update`/
//!   `MD5_Final`) and `frame+0x60..frame+0x6f` (digest; the high 8 bytes are written but not
//!   read).
//! - `MD5_HashString` (0x00317710): the same context and digest scratch (`frame+0x00..frame+0x57`,
//!   `frame+0x60..frame+0x6f`); the full 16-byte digest is read back and stored at both out
//!   pointers, with the high word reloaded from `out1+8` after the first three stores. Exact
//!   frontier: `frame+0x00..frame+0x57` and `frame+0x60..frame+0x6f`.
//!
//! Floats: none. Not reproduced on purpose: cycle charges, guest stack frames and saved registers
//! (apart from the scratch frames above), stale argument registers for callees that ignore them,
//! event back-edge delivery timing (native code charges no cycles, so the 60 Hz boundary fixtures
//! never make an event due), and register leftovers other than `v0`. Kernel services: none.

use crate::abi::{arg, arg64, ret, set_ret};
use crate::call::{call_ptr, Unwound, JOB_RA};
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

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

/// The replacements of this unit: (address, adapter, name). The two held hash bodies
/// (`MD5_HashString64`, `MD5_HashString`, see the module header) are not installed.
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0031_d368, a_md5_init, "MD5_Init"),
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

// --- Held typed bodies (Rule 4; test-only for the record). ------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod held {
    use super::{call_full, done_u64, with_stack, R};
    use crate::abi::{arg, arg64};
    use ssx3_ee_rt::cpu::reg::*;
    use ssx3_ee_rt::cpu::sx;
    use ssx3_ee_rt::Cpu;

    /// `MD5_Init` (`0x0031d368`), `MD5_Update` (`0x0031d3a8`), `MD5_Final` (`0x0031d4d0`) and
    /// `strlen` (`0x00416810`).
    const MD5_INIT: u32 = 0x0031_d368;
    const MD5_UPDATE: u32 = 0x0031_d3a8;
    const MD5_FINAL: u32 = 0x0031_d4d0;
    const STRLEN: u32 = 0x0041_6810;

    /// Old frame sizes of the two hash bodies (context at `sp+0`, digest at `sp+0x60`).
    const HASH64_FRAME: u32 = 0xa0;
    const HASH_FRAME: u32 = 0xb0;
    const DIGEST_OFF: u32 = 0x60;

    /// `ulong MD5_HashString64(ulong *out, char *str)` (0x317690). Held under Rule 4: the legacy
    /// `MD5_Init`/`MD5_Update`/`MD5_Final` chain writes the context at `frame+0x00..frame+0x57`
    /// and digest at `frame+0x60..frame+0x6f`, and the low digest word is read back at
    /// `frame+0x60..frame+0x67`.
    pub(crate) fn md5_hash_string64(c: &mut Cpu, out: u32, str_full: u64) -> R<u64> {
        with_stack(c, HASH64_FRAME, |c, frame| -> R<u64> {
            let ctx = c.g[SP][0];
            call_full(c, MD5_INIT, [ctx, 0, 0, 0, 0, 0, 0, 0])?;
            let len = call_full(c, STRLEN, [str_full, 0, 0, 0, 0, 0, 0, 0])?;
            call_full(c, MD5_UPDATE, [ctx, str_full, len, 0, 0, 0, 0, 0])?;
            let digest = sx(frame.wrapping_add(DIGEST_OFF));
            call_full(c, MD5_FINAL, [ctx, digest, 0, 0, 0, 0, 0, 0])?;
            let hash = c.ld(frame.wrapping_add(DIGEST_OFF));
            c.sd(out, hash);
            Ok(hash)
        })
    }

    pub(crate) fn a_md5_hash_string64(c: &mut Cpu) {
        let ra = c.g[RA][0];
        let r = md5_hash_string64(c, arg(c, 0), arg64(c, 1));
        done_u64(c, ra, r);
    }

    /// `sHash128 MD5_HashString(sHash128 *sret, ulong *out, char *str)` (0x317710): write the
    /// digest at both `sret` and `out` (high word reloaded from `out+8` after the first three
    /// stores), and return the whole 64-bit `sret` lane. Held under Rule 4: the legacy MD5 chain
    /// writes the context at `frame+0x00..frame+0x57` and digest at `frame+0x60..frame+0x6f`,
    /// both read back.
    pub(crate) fn md5_hash_string(
        c: &mut Cpu,
        sret_full: u64,
        out_full: u64,
        str_full: u64,
    ) -> R<u64> {
        with_stack(c, HASH_FRAME, |c, frame| -> R<u64> {
            let ctx = c.g[SP][0];
            call_full(c, MD5_INIT, [ctx, 0, 0, 0, 0, 0, 0, 0])?;
            let len = call_full(c, STRLEN, [str_full, 0, 0, 0, 0, 0, 0, 0])?;
            call_full(c, MD5_UPDATE, [ctx, str_full, len, 0, 0, 0, 0, 0])?;
            let digest = sx(frame.wrapping_add(DIGEST_OFF));
            call_full(c, MD5_FINAL, [ctx, digest, 0, 0, 0, 0, 0, 0])?;
            let high = c.ld(frame.wrapping_add(DIGEST_OFF + 8));
            let low = c.ld(frame.wrapping_add(DIGEST_OFF));
            let sret = sret_full as u32;
            let out = out_full as u32;
            c.sd(out.wrapping_add(8), high);
            c.sd(out, low);
            c.sd(sret, low);
            let high2 = c.ld(out.wrapping_add(8));
            c.sd(sret.wrapping_add(8), high2);
            Ok(sret_full)
        })
    }

    pub(crate) fn a_md5_hash_string(c: &mut Cpu) {
        let ra = c.g[RA][0];
        let r = md5_hash_string(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
        done_u64(c, ra, r);
    }
}

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::held::*;
    use super::{a_md5_hash_string64_discard, a_md5_hash_string_discard, a_md5_init};
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{elf_image, fill, Rng, DATA};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_ee_rt::Cpu;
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
    pair!(
        old_hash64,
        new_hash64,
        ssx3_ee::s10::f_00317690__generated,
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
        ssx3_ee::s10::f_00317710__generated,
        a_md5_hash_string
    );
    pair!(
        old_hash_discard,
        new_hash_discard,
        ssx3_ee::s10::f_00317798__generated,
        a_md5_hash_string_discard
    );

    // Gated unwind fakes on the legacy MD5 callees (fall back to the generated body otherwise).
    fn fake_update(c: &mut Cpu) {
        if c.bus.read32(GATE) == MAGIC && c.bus.read32(CFG_UNWIND) == 1 {
            c.pc = 0xdead_0001;
            return;
        }
        fall_back(
            c,
            prev_cell(fake_update),
            ssx3_ee::s10::f_0031d3a8__generated,
        );
    }

    fn fake_final(c: &mut Cpu) {
        if c.bus.read32(GATE) == MAGIC && c.bus.read32(CFG_UNWIND) == 2 {
            c.pc = 0xdead_0002;
            return;
        }
        fall_back(
            c,
            prev_cell(fake_final),
            ssx3_ee::s10::f_0031d4d0__generated,
        );
    }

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
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_0031D3A8),
                fake_update,
                prev_cell(fake_update),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_0031D4D0),
                fake_final,
                prev_cell(fake_final),
            );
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

    /// Held `MD5_HashString64`. Branches: no body branches; unwind at `MD5_Update` (level 1) and
    /// `MD5_Final` (level 2); string lengths 0, 1, 54..57, 63..65, 119, 127, 128 and random
    /// cover the padding/transform arms of the real legacy chain; output pointer and incoming
    /// high lanes varied; whole 64-bit digest `v0` and pc compared. Frontier:
    /// `frame+0x00..frame+0x57` and `frame+0x60..frame+0x6f`.
    #[test]
    fn md5_hash_string64_boundary() {
        fakes::boundary(old_hash64, new_hash64, 96, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_HASH64);
            elf_image(c);
            let base = put_string(c, &mut r, seed);
            let out = OUT0 + 8 * (seed % 16);
            fill(c, &mut r, OUT0, 0x200 / 4);
            c.bus.write32(
                CFG_UNWIND,
                match seed % 16 {
                    14 => 1,
                    15 => 2,
                    _ => 0,
                },
            );
            c.g[A0][0] = high(&mut r, seed) | out as u64;
            c.g[A1][0] = high(&mut r, seed / 2 + 1) | base as u64;
            c.g[A2][0] = full(&mut r);
            c.g[A3][0] = full(&mut r);
        });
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

    /// Held `MD5_HashString`. Branches: no body branches; unwind at `MD5_Update` (level 1) and
    /// `MD5_Final` (level 2); output aliasing covers distinct, swapped, equal, `sret == out+8`
    /// (the post-store high reload), `sret == string` and `out == string`; string lengths across
    /// the padding boundary; whole 64-bit `v0` and pc compared. Frontier:
    /// `frame+0x00..frame+0x57` and `frame+0x60..frame+0x6f`.
    #[test]
    fn md5_hash_string_boundary() {
        fakes::boundary(old_hash, new_hash, 96, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_HASH);
            elf_image(c);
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
            c.bus.write32(
                CFG_UNWIND,
                match seed % 16 {
                    14 => 1,
                    15 => 2,
                    _ => 0,
                },
            );
            c.g[A0][0] = high(&mut r, seed) | out0 as u64;
            c.g[A1][0] = high(&mut r, seed / 2 + 1) | out1 as u64;
            c.g[A2][0] = high(&mut r, seed / 3 + 2) | base as u64;
            c.g[A3][0] = full(&mut r);
        });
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
