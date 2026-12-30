//! `seg_316fb8_4` (libc string helpers), native (`docs/plans/single-loop.md`, cluster n31, list
//! `list-n31-seg-seg_316fb8-4`): `strcasecmp` (0x0041aa88), `strncasecmp` (0x0041ab78) and
//! `tolower` (0x0041ea18), in list order.
//!
//! `tolower` is a leaf table lookup: `_ctype_ + 1` (`0x0049_9c81`) indexed by the low 32 bits of
//! the sign- or zero-extended character, bit 0 meaning upper case. Its whole incoming register is
//! returned unchanged when the bit is clear; when it is set the result is the sign-extended
//! low-word sum with `0x20`, so malformed upper halves keep the original's behaviour.
//!
//! `strcasecmp` and `strncasecmp` walk guest strings through the still register-level `tolower`
//! by address (`gcall`), with the loop's signed-byte (`lb`) indexes and the final difference's
//! unsigned-byte (`lbu`) indexes. `strncasecmp` tests the whole 64-bit `n` for zero at entry,
//! then decrements its sign-extended low word and compares that against `-1` (`n` whose low word
//! is zero but upper half is nonzero skips directly to the difference). The difference is the
//! sign-extended low word of `tolower(*a) - tolower(*b)`.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, `tolower`'s
//! incidental `a1`/`v1` leftovers, and event back-edge delivery timing (native code charges no
//! cycles, so the boundary fixtures never make an event due). Kernel services: none. No function
//! is held out of `TYPED`.

use crate::abi::{ret, set_reg, set_ret};
use crate::call::Unwound;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::{RA, V0};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt};

type R<T> = Result<T, Unwound>;

/// `_ctype_ + 1`: the newlib character class table (bit 0: upper case).
const CTYPE_TABLE: u32 = 0x0049_9c81;

// --- tolower (0x41ea18). -----------------------------------------------------------------------

/// `int tolower(int ch)` (0x41ea18): `ch + 0x20` (sign-extended low word) when
/// `_ctype_[ch] & 1`, else the whole incoming `ch` register.
pub fn tolower(c: &mut Cpu, ch: u64) -> u64 {
    let at = CTYPE_TABLE.wrapping_add(ch as u32);
    if c.bus.read8(at) & 1 != 0 {
        sx((ch as u32).wrapping_add(0x20))
    } else {
        ch
    }
}

fn a_tolower(c: &mut Cpu) {
    adapt(c, e_tolower)
}

fn e_tolower(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(tolower(c, a.d(0))))
}

// --- strcasecmp (0x41aa88). --------------------------------------------------------------------

/// `int strcasecmp(const char* a, const char* b)` (0x41aa88): compare case-insensitively while
/// scanning signed bytes, returning the signed low-word difference of the lowered unsigned
/// bytes at the stopping point.
pub fn strcasecmp(c: &mut Cpu, a: u32, b: u32) -> R<i32> {
    let mut pa = a;
    let mut pb = b;
    loop {
        let ca = c.bus.read8(pa) as i8 as i32;
        if ca == 0 {
            break;
        }
        let la = call_tolower(c, ca as u32)?;
        let cb = c.bus.read8(pb) as i8 as i32;
        let lb = call_tolower(c, cb as u32)?;
        if la != lb {
            break;
        }
        pa = pa.wrapping_add(1);
        pb = pb.wrapping_add(1);
    }
    let ca = c.bus.read8(pa) as u32;
    let la = call_tolower(c, ca)?;
    let cb = c.bus.read8(pb) as u32;
    let lb = call_tolower(c, cb)?;
    Ok(la.wrapping_sub(lb) as i32)
}

fn done_i32(c: &mut Cpu, ra: u64, r: R<i32>) {
    if let Ok(v) = r {
        set_ret(c, v as u32);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_strcasecmp(c: &mut Cpu) {
    adapt(c, e_strcasecmp)
}

fn e_strcasecmp(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(strcasecmp(c, a.w(0), a.w(1))? as u32))
}

// --- strncasecmp (0x41ab78). -------------------------------------------------------------------

/// `int strncasecmp(const char* a, const char* b, int n)` (0x41ab78): compare at most `n`
/// characters case-insensitively; returns 0 for a whole-register `n == 0`, otherwise the
/// signed low-word difference of the lowered unsigned bytes at the stopping point.
pub fn strncasecmp(c: &mut Cpu, a: u32, b: u32, n: u64) -> R<i32> {
    if n == 0 {
        return Ok(0);
    }
    let mut pa = a;
    let mut pb = b;
    let mut remaining = n;
    loop {
        remaining = sx((remaining as u32).wrapping_sub(1));
        if remaining == u64::MAX {
            break;
        }
        let ca = (c.bus.read8(pa) as i8 as i32) as u32;
        let la = call_tolower(c, ca)?;
        let cb = (c.bus.read8(pb) as i8 as i32) as u32;
        let lb = call_tolower(c, cb)?;
        if la != lb {
            break;
        }
        if remaining == 0 {
            break;
        }
        if c.bus.read8(pa) == 0 || c.bus.read8(pb) == 0 {
            break;
        }
        pa = pa.wrapping_add(1);
        pb = pb.wrapping_add(1);
    }
    let ca = c.bus.read8(pa) as u32;
    let la = call_tolower(c, ca)?;
    let cb = c.bus.read8(pb) as u32;
    let lb = call_tolower(c, cb)?;
    Ok(la.wrapping_sub(lb) as i32)
}

fn a_strncasecmp(c: &mut Cpu) {
    adapt(c, e_strncasecmp)
}

fn e_strncasecmp(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(strncasecmp(c, a.w(0), a.w(1), a.d(2))? as u32))
}

/// The replacements of this unit: (address, adapter, name).
/// tolower called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_tolower(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0041ea18;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_tolower)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [ssx3_ee_rt::cpu::sx(x0), 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let r = tolower(c, ssx3_ee_rt::cpu::sx(x0));
        set_reg(c, V0, r);
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// strcasecmp called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_strcasecmp(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0041aa88;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_strcasecmp)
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
        let ra = c.g[RA][0];
        let r = strcasecmp(c, x0, x1);
        done_i32(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0041_aa88, a_strcasecmp, "strcasecmp"),
    (0x0041_ab78, a_strncasecmp, "strncasecmp"),
    (0x0041_ea18, a_tolower, "tolower"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes;
    use crate::difftest::{DATA, Rng};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};

    /// This module's gate word and magic (`target/gate/native/n31/gates.tsv` row `seg_316fb8_4`).
    const GATE: u32 = DATA + 0x4680;
    const MAGIC: u32 = 0x5e31_0026;

    // Fixture words: DATA + 0x174_0000 .. DATA + 0x178_0000.
    const FIXTURE: u32 = DATA + 0x174_0000;
    const RESULT: u32 = FIXTURE;
    const RESULT_PC: u32 = FIXTURE + 8;
    const A_BASE: u32 = FIXTURE + 0x1000;
    const B_BASE: u32 = FIXTURE + 0x2000;

    const ENTRY_STRCASECMP: u32 = 0x0041_aa88;
    const ENTRY_STRNCASECMP: u32 = 0x0041_ab78;
    const ENTRY_TOLOWER: u32 = 0x0041_ea18;

    /// `_ctype_ + 1` in the test machine, seeded from the real table's shape plus seed noise.
    const CTYPE: u32 = 0x0049_9c81;

    fn mix32(mut x: u32) -> u32 {
        x ^= x >> 16;
        x = x.wrapping_mul(0x7feb_352d);
        x ^= x >> 15;
        x = x.wrapping_mul(0x846c_a68b);
        x ^ (x >> 16)
    }

    /// Seed the class table at its real address: ASCII upper letters have bit 0 set, other ASCII
    /// bytes clear, and offsets beyond the ASCII table vary with the seed (so both branches are
    /// reached, including the negative indexes of signed bytes).
    fn seed_ctype(c: &mut Cpu, seed: u32) {
        let noise = mix32(seed);
        for off in 0..0x200u32 {
            let bit = if (0x41..=0x5a).contains(&off) {
                1
            } else if off < 0x80 {
                0
            } else {
                ((off.wrapping_mul(0x9e37_79b1) ^ noise) >> 13 & 1) as u8
            };
            c.bus.write8(CTYPE.wrapping_add(off), bit);
        }
        for off in 0..0x80u32 {
            let bit = ((off.wrapping_mul(0x85eb_ca6b) ^ noise.rotate_left(7)) >> 9 & 1) as u8;
            c.bus.write8(CTYPE.wrapping_sub(off + 1), bit);
        }
    }

    fn prepare(c: &mut Cpu, seed: u32, pc: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ pc as u64, 0);
        c.pc = pc;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write32(GATE, MAGIC);
        c.bus.write64(RESULT, 0);
        c.bus.write64(RESULT_PC, 0);
        r
    }

    fn wrapped(c: &mut Cpu, f: fn(&mut Cpu)) {
        f(c);
        let v = c.g[V0][0];
        let pc = c.pc;
        c.bus.write64(RESULT, v);
        c.bus.write64(RESULT_PC, pc as u64);
    }

    fn new_tolower(c: &mut Cpu) {
        wrapped(c, a_tolower)
    }

    fn new_strcasecmp(c: &mut Cpu) {
        wrapped(c, a_strcasecmp)
    }

    fn new_strncasecmp(c: &mut Cpu) {
        wrapped(c, a_strncasecmp)
    }

    fn put_bytes(c: &mut Cpu, at: u32, bytes: &[u8]) {
        for (i, &b) in bytes.iter().enumerate() {
            c.bus.write8(at + i as u32, b);
        }
        c.bus.write8(at + bytes.len() as u32, 0);
    }

    fn ptr_hi(seed: u32, salt: u32) -> u64 {
        match (seed + salt) % 5 {
            0 => 0xdead_beef_0000_0000,
            1 => 0xffff_ffff_0000_0000,
            2 => 0x8000_0000_0000_0000,
            3 => 0x1234_5678_0000_0000,
            _ => 0,
        }
    }

    fn tolower_setup(c: &mut Cpu, seed: u32) {
        let mut r = prepare(c, seed, ENTRY_TOLOWER);
        seed_ctype(c, seed);
        let (low, hi) = match seed % 9 {
            0..=3 => (b'A' as u32 + (seed / 9) % 26, 0u64),
            4 => (b'a' as u32 + (seed / 9) % 26, 0),
            5 => (0, 0),
            6 => (
                0xffff_ff80u32 | (r.next_u32() & 0x7f),
                0xffff_ffff_0000_0000u64,
            ),
            7 => (r.next_u32() & 0x1ff, 0xdead_beef_0000_0000),
            _ => (
                r.next_u32() % 0x200,
                if r.next_u32() & 1 == 0 {
                    0
                } else {
                    0x1234_5678_0000_0000
                },
            ),
        };
        c.g[A0][0] = hi | low as u64;
    }

    /// Leaf (no guest calls). Branches: table bit clear (whole 64-bit argument returned) and set
    /// (sign-extended `ch + 0x20`), including ASCII upper/lower, NUL/digits, negative signed-byte
    /// table indexes, positive offsets past 0xFF, and malformed upper halves of `ch`. Not reached:
    /// event back edges (none). No kernel calls.
    #[test]
    fn tolower_boundary() {
        fakes::boundary_mapped(
            new_tolower,
            300,
            &|c, seed| tolower_setup(c, seed),
            fakes::kernel_map,
            &[],
        );
    }

    fn strcasecmp_setup(c: &mut Cpu, seed: u32) {
        let _ = prepare(c, seed, ENTRY_STRCASECMP);
        seed_ctype(c, seed);
        let (a, b): (&[u8], &[u8]) = match seed % 12 {
            0 => (&[], &[]),
            1 => (&[], b"a"),
            2 => (b"a", &[]),
            3 => (b"abc", b"ABC"),
            4 => (b"abc", b"ABD"),
            5 => (b"abc", b"ab"),
            6 => (b"ab", b"abc"),
            7 => (&[0x80], &[0x00]),
            8 => (&[b'A', 0x80], &[b'a', 0x00]),
            9 => (b"Hello World", b"hELLO wORLD"),
            10 => (b"A1_bC", b"a1_Bc"),
            _ => (b"xyz", b"xy"),
        };
        put_bytes(c, A_BASE, a);
        put_bytes(c, B_BASE, b);
        c.g[A0][0] = ptr_hi(seed, 0) | A_BASE as u64;
        c.g[A1][0] = ptr_hi(seed, 1) | B_BASE as u64;
        c.g[A2][0] = (seed as u64).rotate_left(17);
        c.g[A3][0] = (seed as u64).rotate_left(29);
    }

    /// Branches: empty/first-char NUL (`lb` stop), equal case-insensitive bytes and pointer
    /// increments, mismatch inside the loop, `a` ending before `b` (signed/unsigned byte
    /// indexing on the final difference), `b` ending before `a`, equal complete strings, high
    /// bytes >= 0x80 (signed loop lookup vs unsigned final lookup), malformed pointer upper
    /// halves, and both signs/zero of the difference. Not reached: event back edges (native code
    /// charges no cycles, so no event is due). Calls: only `tolower`.
    #[test]
    fn strcasecmp_boundary() {
        fakes::boundary(new_strcasecmp, 300, &|c, seed| strcasecmp_setup(c, seed));
    }

    fn strncasecmp_setup(c: &mut Cpu, seed: u32) {
        let _ = prepare(c, seed, ENTRY_STRNCASECMP);
        seed_ctype(c, seed);
        // Byte 0xE0 is signed -32, whose table entry makes tolower(-32) == 0, so a non-NUL byte
        // can compare equal to NUL and reach the NUL branch checks after the comparison.
        c.bus.write8(CTYPE.wrapping_sub(32), 1);
        let (a, b, n): (&[u8], &[u8], u64) = match seed % 16 {
            0 => (&[], &[], 0),
            1 => (b"a", b"A", 0),
            2 => (&[], &[], 1),
            3 => (b"a", b"A", 1),
            4 => (b"a", b"b", 1),
            5 => (b"abc", b"ABC", 5),
            6 => (b"Ab", b"aBc", 6),
            7 => (b"x", b"X", 0x1_0000_0000),
            8 => (b"x", b"y", 0x1234_5678_0000_0002),
            9 => (&[0x00, b'a'], &[0xE0, b'x'], 4),
            10 => (&[0xE0, b'x'], &[0x00, b'a'], 4),
            11 => (b"aBcD", b"AbCd", 8),
            12 => (&[b'A', 0x80], &[b'a', 0x00], 5),
            13 => (&[0x41, 0xC1, b'z'], &[0x61, 0xE1, b'Z'], 7),
            14 => (&[], &[], 0xffff_ffff_ffff_ffff),
            _ => (&[], &[], 0xffff_ffff_0000_0000),
        };
        put_bytes(c, A_BASE, a);
        put_bytes(c, B_BASE, b);
        c.g[A0][0] = ptr_hi(seed, 0) | A_BASE as u64;
        c.g[A1][0] = ptr_hi(seed, 1) | B_BASE as u64;
        c.g[A2][0] = n;
        c.g[A3][0] = (seed as u64).rotate_left(23);
    }

    /// Branches: whole-register `n == 0` early return; loop top `remaining == -1` (low-word-zero
    /// malformed `n`); comparison mismatch; `remaining == 0` after an equal byte (`n == 1`);
    /// NUL in `a` and NUL in `b` after the comparison; multi-character equal walks with pointer
    /// increments; high bytes (signed loop lookup vs unsigned final lookup); malformed upper `n`
    /// halves (both low-zero and low-small); and positive/negative/zero differences. Not reached:
    /// event back edges (native code charges no cycles, so no event is due). Calls: only
    /// `tolower`.
    #[test]
    fn strncasecmp_boundary() {
        fakes::boundary(new_strncasecmp, 300, &|c, seed| strncasecmp_setup(c, seed));
    }
}
