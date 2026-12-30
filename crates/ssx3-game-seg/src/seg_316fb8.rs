//! `seg_316fb8` (libc string helpers), native (`docs/plans/single-loop.md`, cluster n31, list
//! `list-n31-seg-seg_316fb8-1`): `strncmp` (0x00416b18).
//!
//! `strncmp` is a leaf. The original compares 16-byte blocks when both pointers are 16-byte
//! aligned and `n >= 16`, 8-byte blocks when both are 8-byte aligned, and bytes otherwise; the
//! wide paths only decide where the final bytewise comparison starts. Only the low 32 bits of
//! the pointers are addresses. `n` is first tested as the whole 64-bit register (`== 0`, `< 8`,
//! `< 16`), then every later counter is the sign-extended low word, so malformed upper halves
//! keep the original's behaviour. The result is the sign-extended 32-bit difference of the
//! first differing unsigned bytes, or 0.
//!
//! Not reproduced on purpose: cycle charges, event delivery in the loops, and the MMI scratch
//! registers. Kernel services: none.

use crate::abi;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt};

/// `0x0101_0101_0101_0101`: the "subtract one from every byte" constant of the NUL test.
const ONES: u64 = 0x0101_0101_0101_0101;

/// `0x8080_8080_8080_8080`: the byte sign bits.
const HIGHS: u64 = 0x8080_8080_8080_8080;

fn has_nul64(v: u64) -> bool {
    v.wrapping_sub(ONES) & !v & HIGHS != 0
}

fn has_nul128(v: u128) -> bool {
    const O: u128 = (ONES as u128) << 64 | ONES as u128;
    const H: u128 = (HIGHS as u128) << 64 | HIGHS as u128;
    v.wrapping_sub(O) & !v & H != 0
}

fn strncmp_end(c: &mut Cpu, a: u32, b: u32) -> i32 {
    c.bus.read8(a) as i32 - c.bus.read8(b) as i32
}

/// The bytewise tail: `count` is the whole 64-bit `v0`/`a2` value on entry, and the loop
/// counter from the first decrement on is the sign-extended low word (as in the original).
fn strncmp_tail(c: &mut Cpu, mut a: u32, mut b: u32, count: u64) -> i32 {
    if count == 0 {
        return strncmp_end(c, a, b);
    }
    let mut remaining = sx((count as u32).wrapping_sub(1));
    loop {
        let ca = c.bus.read8(a);
        let cb = c.bus.read8(b);
        if ca != cb {
            return strncmp_end(c, a, b);
        }
        if remaining == 0 || ca == 0 {
            return 0;
        }
        a = a.wrapping_add(1);
        b = b.wrapping_add(1);
        remaining = sx((remaining as u32).wrapping_sub(1));
    }
}

/// `int strncmp(const char* a, const char* b, size_t n)` (0x00416b18): compare up to `n` bytes,
/// stopping at the first difference or NUL; return the unsigned byte difference or 0.
pub fn strncmp(c: &mut Cpu, a: u32, b: u32, n: u64) -> i32 {
    if n == 0 {
        return 0;
    }
    if (a | b) & 7 != 0 {
        return strncmp_tail(c, a, b, n);
    }
    if n < 0x10 || (a | b) & 0xf != 0 {
        // 8-byte blocks (or a short count).
        if n < 8 {
            return strncmp_tail(c, a, b, n);
        }
        if c.bus.read64(a) != c.bus.read64(b) {
            return strncmp_tail(c, a, b, n);
        }
        let mut remaining = sx((n as u32).wrapping_sub(8));
        let mut pa = a;
        let mut pb = b;
        loop {
            if remaining == 0 {
                return 0;
            }
            if has_nul64(c.bus.read64(pa)) {
                return 0;
            }
            pa = pa.wrapping_add(8);
            let short = remaining < 8;
            pb = pb.wrapping_add(8);
            if short {
                return strncmp_tail(c, pa, pb, remaining);
            }
            if c.bus.read64(pa) == c.bus.read64(pb) {
                remaining = sx((remaining as u32).wrapping_sub(8));
                continue;
            }
            return strncmp_tail(c, pa, pb, remaining);
        }
    }
    // 16-byte blocks.
    if c.bus.read128(a) != c.bus.read128(b) {
        return strncmp_tail(c, a, b, n);
    }
    let mut remaining = sx((n as u32).wrapping_sub(0x10));
    let mut pa = a;
    let mut pb = b;
    loop {
        if remaining == 0 {
            return 0;
        }
        if has_nul128(c.bus.read128(pa)) {
            return 0;
        }
        pa = pa.wrapping_add(0x10);
        let short = remaining < 0x10;
        let qa = c.bus.read128(pa);
        pb = pb.wrapping_add(0x10);
        if short {
            return strncmp_tail(c, pa, pb, remaining);
        }
        if qa == c.bus.read128(pb) {
            remaining = sx((remaining as u32).wrapping_sub(0x10));
            continue;
        }
        return strncmp_tail(c, pa, pb, remaining);
    }
}

// --- Adapter. ----------------------------------------------------------------------------------

fn a_strncmp(c: &mut Cpu) {
    adapt(c, e_strncmp)
}

fn e_strncmp(c: &mut Cpu, args: &Args) -> Done {
    let a = args.w(0);
    let b = args.w(1);
    let n = args.d(2);
    Ok(Out::word(strncmp(c, a, b, n) as u32))
}

/// The replacements of this unit: (address, adapter, name).
/// strncmp called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_strncmp(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00416b18;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_strncmp)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [x0 as u64, x1 as u64, ssx3_ee_rt::cpu::sx(x2), 0, 0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let a = x0;
        let b = x1;
        let n = ssx3_ee_rt::cpu::sx(x2);
        let r = strncmp(c, a, b, n);
        abi::set_ret(c, r as u32);
        abi::ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[(0x0041_6b18, a_strncmp, "strncmp")];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes;
    use crate::difftest::{DATA, Rng};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};

    /// This module's gate word and magic (`target/gate/native/n31/gates.tsv` row `seg_316fb8`).
    const GATE: u32 = DATA + 0x4650;
    const MAGIC: u32 = 0x5e31_0023;

    // Fixture words: DATA + 0x174_0000 .. DATA + 0x178_0000.
    const FIXTURE: u32 = DATA + 0x174_0000;
    const RESULT: u32 = FIXTURE;
    const RESULT_PC: u32 = FIXTURE + 8;
    const A_BASE: u32 = FIXTURE + 0x1000;
    const B_BASE: u32 = FIXTURE + 0x2000;
    const SLOT_LEN: u32 = 0x200;

    const ENTRY: u32 = 0x0041_6b18;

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

    fn new_strncmp(c: &mut Cpu) {
        wrapped(c, a_strncmp)
    }

    #[derive(Clone, Copy)]
    struct Case {
        a_off: u32,
        b_off: u32,
        n: u64,
        a_diff: Option<u32>,
        b_diff: Option<u32>,
        a_set: Option<(u32, u8)>,
        b_set: Option<(u32, u8)>,
        a_nul: Option<u32>,
        b_nul: Option<u32>,
    }

    impl Case {
        fn new(a_off: u32, b_off: u32, n: u64) -> Self {
            Case {
                a_off,
                b_off,
                n,
                a_diff: None,
                b_diff: None,
                a_set: None,
                b_set: None,
                a_nul: None,
                b_nul: None,
            }
        }
        fn ad(mut self, at: u32) -> Self {
            self.a_diff = Some(at);
            self
        }
        fn bd(mut self, at: u32) -> Self {
            self.b_diff = Some(at);
            self
        }
        fn aset(mut self, at: u32, v: u8) -> Self {
            self.a_set = Some((at, v));
            self
        }
        fn bset(mut self, at: u32, v: u8) -> Self {
            self.b_set = Some((at, v));
            self
        }
        fn an(mut self, at: u32) -> Self {
            self.a_nul = Some(at);
            self
        }
        fn bn(mut self, at: u32) -> Self {
            self.b_nul = Some(at);
            self
        }
    }

    fn put_diff(c: &mut Cpu, addr: u32) {
        let v = c.bus.read8(addr);
        let nv = if v == 0xff { 0x01 } else { v.wrapping_add(1) };
        c.bus.write8(addr, nv);
    }

    fn setup(c: &mut Cpu, seed: u32, k: &Case) {
        let mut r = prepare(c, seed, ENTRY);
        let a = A_BASE + k.a_off;
        let b = B_BASE + k.b_off;
        for i in 0..SLOT_LEN {
            let v = match r.next_u32() % 8 {
                0 => 0x01,
                1 => 0x7f,
                2 => 0x80,
                3 => 0x81,
                4 => 0xff,
                5 => 0x7e,
                6 => 0xfe,
                _ => (r.next_u32() % 255 + 1) as u8,
            };
            c.bus.write8(a + i, v);
            c.bus.write8(b + i, v);
        }
        if let Some(at) = k.a_diff {
            put_diff(c, a + at);
        }
        if let Some(at) = k.b_diff {
            put_diff(c, b + at);
        }
        if let Some((at, v)) = k.a_set {
            c.bus.write8(a + at, v);
        }
        if let Some((at, v)) = k.b_set {
            c.bus.write8(b + at, v);
        }
        if let Some(at) = k.a_nul {
            c.bus.write8(a + at, 0);
        }
        if let Some(at) = k.b_nul {
            c.bus.write8(b + at, 0);
        }
        let a_hi = if seed % 5 == 0 {
            0xdead_beef_0000_0000u64
        } else if seed % 7 == 0 {
            0xffff_ffff_0000_0000u64
        } else {
            0
        };
        let b_hi = if seed % 6 == 0 {
            0x8000_0000_0000_0000u64
        } else if seed % 11 == 0 {
            0x1234_5678_0000_0000u64
        } else {
            0
        };
        c.g[A0][0] = a_hi | a as u64;
        c.g[A1][0] = b_hi | b as u64;
        c.g[A2][0] = k.n;
        c.g[A3][0] = r.next_u32() as u64;
    }

    fn run_cases(cases: &[Case]) {
        fakes::boundary_mapped(
            new_strncmp,
            cases.len() as u32,
            &|c, seed| setup(c, seed, &cases[seed as usize]),
            fakes::kernel_map,
            &[],
        );
    }

    /// Leaves only. Branches: `n == 0` entry; unaligned bytewise tail (difference at any
    /// byte, both-NUL stop, one-sided NUL difference, n exhaustion, unsigned diff sign edges);
    /// 8-aligned setup (short count, first doubleword differs, NUL in every block, tail after
    /// blocks, later block differs, exhaustion); 16-aligned quad setup (first quad differs,
    /// NUL in first/later quads, tail after quads, later quad differs, exhaustion); and the
    /// malformed upper-half `n` paths (whole-register `< 8`/`< 16`/`== 0` tests followed by
    /// sign-extended low-word counters). Pointer upper register halves are varied. Not reached:
    /// event back edges (native code charges no cycles, so no event is due).
    #[test]
    fn strncmp_boundary() {
        let mut cases = Vec::new();

        // n == 0 at every alignment class.
        for (ao, bo) in [(0, 0), (8, 0), (1, 0), (0, 15), (8, 8), (15, 15)] {
            cases.push(Case::new(ao, bo, 0));
        }

        // Equal non-NUL strings for every alignment class and n threshold.
        let aligns = [
            (0, 0),
            (8, 8),
            (8, 0),
            (0, 8),
            (1, 0),
            (0, 1),
            (4, 4),
            (15, 15),
            (3, 12),
            (8, 1),
            (1, 8),
            (0, 15),
            (12, 4),
        ];
        let counts = [1u64, 7, 8, 9, 15, 16, 17, 24, 31, 32, 33, 48, 49, 64, 80];
        for (ao, bo) in aligns {
            for &n in &counts {
                cases.push(Case::new(ao, bo, n));
            }
        }

        // Unaligned bytewise tail.
        for (ao, bo) in [(1, 0), (0, 1), (15, 15)] {
            for at in [0u32, 1, 7, 8, 15, 16, 31, 32] {
                cases.push(Case::new(ao, bo, 40).bd(at));
                cases.push(Case::new(ao, bo, at as u64).bd(at));
            }
            for at in [0u32, 1, 3, 7, 15, 31] {
                cases.push(Case::new(ao, bo, 48).an(at).bn(at).bd(47));
                cases.push(Case::new(ao, bo, at as u64 + 1).an(at).bn(at));
                cases.push(Case::new(ao, bo, 48).an(at));
                cases.push(Case::new(ao, bo, 48).bn(at));
            }
            for (x, y) in [
                (0x01u8, 0xffu8),
                (0xff, 0x01),
                (0x80, 0x7f),
                (0x7f, 0x80),
                (0x00, 0xff),
                (0xff, 0x00),
                (0x00, 0x80),
                (0x80, 0x00),
            ] {
                cases.push(Case::new(ao, bo, 16).aset(5, x).bset(5, y));
            }
        }

        // 16-byte blocks (both pointers 16-byte aligned, n >= 16).
        for at in [0u32, 1, 3, 7, 8, 12, 15] {
            for n in [16u64, 17, 64] {
                cases.push(Case::new(0, 0, n).bd(at));
            }
            cases.push(Case::new(0, 0, 16).ad(at));
        }
        cases.push(Case::new(0, 0, 16).bd(16));
        for at in [0u32, 3, 8, 15] {
            for n in [17u64, 32, 64] {
                cases.push(Case::new(0, 0, n).an(at).bn(at).bd(63));
                cases.push(Case::new(0, 0, n).an(at));
                cases.push(Case::new(0, 0, n).bn(at));
            }
        }
        for at in [16u32, 17, 20, 23, 30, 31] {
            for n in [17u64, 24, 31, 32, 48] {
                cases.push(Case::new(0, 0, n).bd(at));
                cases.push(Case::new(0, 0, n).an(at).bn(at));
            }
        }
        for (at, n) in [
            (16u32, 32u64),
            (24, 32),
            (31, 32),
            (32, 33),
            (32, 40),
            (40, 48),
            (47, 48),
            (48, 49),
            (48, 64),
            (63, 64),
            (64, 80),
        ] {
            cases.push(Case::new(0, 0, n).bd(at));
            cases.push(Case::new(0, 0, n).ad(at));
        }
        for (at, n) in [
            (16u32, 48u64),
            (24, 48),
            (31, 48),
            (32, 64),
            (40, 64),
            (47, 64),
            (48, 80),
            (63, 80),
        ] {
            cases.push(Case::new(0, 0, n).an(at).bn(at).bd(79));
            cases.push(Case::new(0, 0, n).an(at));
            cases.push(Case::new(0, 0, n).bn(at));
        }

        // 8-byte blocks and short counts.
        for (ao, bo) in [(8, 8), (8, 0), (0, 8)] {
            for at in 0..8u32 {
                cases.push(Case::new(ao, bo, 8).bd(at));
                cases.push(Case::new(ao, bo, 24).bd(at));
            }
        }
        for (ao, bo) in [(0, 0), (8, 8), (0, 8)] {
            for n in 1..8u64 {
                let last = (n - 1) as u32;
                cases.push(Case::new(ao, bo, n).bd(last));
                cases.push(Case::new(ao, bo, n).bd(n as u32));
                cases.push(Case::new(ao, bo, n).an(last).bn(last));
                cases.push(Case::new(ao, bo, n).an(last));
                cases.push(Case::new(ao, bo, n).bn(last));
            }
        }
        for (ao, bo) in [(0, 0), (8, 8), (0, 8)] {
            for n in 8..16u64 {
                cases.push(Case::new(ao, bo, n).bd(8));
                cases.push(Case::new(ao, bo, n).bd(n as u32));
                for at in [0u32, 3, 7] {
                    cases.push(Case::new(ao, bo, n).an(at).bn(at).bd(n as u32 + 4));
                    cases.push(Case::new(ao, bo, n).an(at));
                    cases.push(Case::new(ao, bo, n).bn(at));
                }
                if n > 8 {
                    cases.push(Case::new(ao, bo, n).an(8).bn(8));
                    cases.push(Case::new(ao, bo, n).an((n - 1) as u32).bn((n - 1) as u32));
                    cases.push(Case::new(ao, bo, n).bd((n - 1) as u32));
                }
            }
        }
        for at in [8u32, 15, 16, 24, 31] {
            for n in [16u64, 24, 32, 40] {
                cases.push(Case::new(8, 8, n).bd(at));
                cases.push(Case::new(8, 8, n).ad(at));
            }
        }
        for (at, n) in [
            (0u32, 16u64),
            (3, 16),
            (7, 16),
            (8, 24),
            (12, 24),
            (15, 24),
            (16, 32),
            (23, 32),
            (24, 40),
            (31, 40),
        ] {
            cases.push(Case::new(8, 8, n).an(at).bn(at).bd(46));
            cases.push(Case::new(8, 8, n).an(at));
            cases.push(Case::new(8, 8, n).bn(at));
        }

        // Malformed n: upper halves nonzero; keep every loop terminating.
        for (ao, bo) in [(1, 0), (0, 1)] {
            cases.push(Case::new(ao, bo, 0x1_0000_0000).bd(0));
            cases.push(Case::new(ao, bo, 0x1_0000_0000).an(0).bn(0));
            cases.push(Case::new(ao, bo, 0x1_0000_0000).bn(0));
            cases.push(Case::new(ao, bo, 0x1_0000_0000).an(5).bn(5));
            cases.push(Case::new(ao, bo, 0x2_0000_0001).bd(5));
            cases.push(Case::new(ao, bo, 0x1_0000_0005).bd(3));
            cases.push(Case::new(ao, bo, 0x1_0000_0005).bd(7));
            cases.push(Case::new(ao, bo, 0xffff_ffff_0000_0004).bd(6));
        }
        cases.push(Case::new(0, 0, 0x1_0000_0005).bd(2));
        cases.push(Case::new(0, 0, 0x1_0000_0005).bd(7));
        cases.push(Case::new(0, 0, 0x1_0000_0005).an(20).bn(20));
        cases.push(Case::new(0, 0, 0x1_0000_0005).bd(20));
        cases.push(Case::new(0, 0, 0x1_0000_0020).bd(24));
        cases.push(Case::new(0, 0, 0x1_0000_0020).bd(40));
        cases.push(Case::new(0, 0, 0x1_0000_0010));
        cases.push(Case::new(8, 8, 0x1_0000_0004).bd(12));
        cases.push(Case::new(8, 8, 0x1_0000_0004).an(9).bn(9));
        cases.push(Case::new(8, 8, 0x1_0000_0010).bd(20));

        run_cases(&cases);
    }
}
