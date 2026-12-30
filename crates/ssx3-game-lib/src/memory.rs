//! `memcpy` and `strlen` (newlib), as typed Rust (`docs/plans/single-loop.md`, cluster n9, list
//! `list-n9-memory`). Both are leaves: they touch only the bytes they copy or scan.
//!
//! Where the observable behaviour lives:
//!
//! - `memcpy` returns its whole 64-bit `dst` register; the size is compared against 0x20 as 64
//!   bits once, then only its low word counts (the original's loop counters are 32-bit and
//!   sign-extended). Only the low words of both pointers are addresses. With both pointers 16-byte
//!   aligned and a size of at least 0x20 it copies in 32-byte steps (each 16-byte half read and
//!   then written, in order), then in 8-byte steps, then bytes; everything else goes byte by
//!   byte. It never copies backwards, so an overlap with `dst > src` repeats what it just wrote;
//!   the access order is kept for that case. Everywhere else (`dst <= src`, or no overlap) a
//!   forward copy equals a `memmove`, which is what a copy inside main RAM becomes.
//! - `strlen` is the index of the first zero byte from `s` (only the low word of the pointer
//!   counts). The original scans 16 or 8 bytes at a time from an aligned start and bytes from an
//!   unaligned one; a block test never misses a zero, so only the reads past the first zero
//!   block differ between widths, and main RAM answers all widths alike.
//!
//! Not reproduced on purpose: cycle charges and event delivery in the loops, and the scratch
//! registers the original leaves behind (`a0` = -1, `v1`, `t0`, the last quadwords in the upper
//! halves of `v0`/`v1`). Malformed sizes are kept, not clamped: an aligned copy with a size whose
//! low word is under 0x20 but whose full register is not (`0x1_0000_0005`) wraps its 32-bit
//! counter and copies 4 GiB plus that low word; a size of 0xffff_fff0 or more copies about
//! 4 GiB. No test copies that much.

use crate::abi;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::bus::RAM_SIZE;
use ssx3_ee_rt::cpu::reg::V0;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt};

/// The offset in RAM of the `len` bytes at the guest address `addr`, when they lie inside one
/// of the windows the bus maps onto main RAM: the base window, the uncached aliases at
/// 0x2000_0000 and 0x3000_0000, and kseg0/kseg1 (the same mapping as the bus's own).
fn ram_window(addr: u32, len: u64) -> Option<usize> {
    const RAM: u32 = RAM_SIZE as u32;
    let o = match addr >> 28 {
        0 if addr < RAM => addr,
        0x2 | 0x3 if addr & 0x0fff_ffff < RAM => addr & 0x0fff_ffff,
        0x8..=0xb if addr & 0x1fff_ffff < RAM => addr & 0x1fff_ffff,
        _ => return None,
    } as usize;
    (o as u64 + len <= RAM_SIZE as u64).then_some(o)
}

/// `void *memcpy(void *dst, const void *src, size_t n)` (0x41605c, newlib): returns `dst`, the
/// whole register. See the module comment for how `n` and the pointers are read.
pub fn memcpy(c: &mut Cpu, dst: u64, src: u32, n: u64) -> u64 {
    let d = dst as u32;
    // 32-byte steps, 8-byte steps, bytes.
    let (quads, words, bytes) = if n < 0x20 || (src | d) & 0xf != 0 {
        (0, 0, n as u32)
    } else {
        let n = n as u32;
        // The 32-byte loop runs at least once; a low word under 0x20 (garbage above bit 31)
        // takes its counter all the way round.
        let quads = if n >= 0x20 { n / 0x20 } else { 1 << 27 };
        (quads, n % 0x20 / 8, n % 8)
    };
    let total = quads as u64 * 0x20 + words as u64 * 8 + bytes as u64;
    if total == 0 {
        return dst;
    }
    if let (Some(to), Some(from)) = (ram_window(d, total), ram_window(src, total)) {
        let len = total as usize;
        if to <= from || to >= from + len {
            c.bus.guard.bulk(from, len, false);
            c.bus.guard.bulk(to, len, true);
            c.bus.ram.copy_within(from..from + len, to);
            for page in (to >> 12)..=((to + len - 1) >> 12) {
                c.bus.mark(page << 12);
            }
            return dst;
        }
    }
    let (mut d, mut s) = (d, src);
    for _ in 0..quads {
        let lo = c.bus.read128(s);
        c.bus.write128(d, lo);
        let hi = c.bus.read128(s.wrapping_add(16));
        c.bus.write128(d.wrapping_add(16), hi);
        s = s.wrapping_add(32);
        d = d.wrapping_add(32);
    }
    for _ in 0..words {
        let v = c.bus.read64(s);
        c.bus.write64(d, v);
        s = s.wrapping_add(8);
        d = d.wrapping_add(8);
    }
    for _ in 0..bytes {
        let b = c.bus.read8(s);
        c.bus.write8(d, b);
        s = s.wrapping_add(1);
        d = d.wrapping_add(1);
    }
    dst
}

const ONES: u64 = 0x0101_0101_0101_0101;
const HIGHS: u64 = 0x8080_8080_8080_8080;

/// Whether some byte of `v` is zero (`(v - 0x01..) & !v & 0x80..`: never a false hit, only the
/// bytes above the first zero can be false).
fn has_nul64(v: u64) -> bool {
    v.wrapping_sub(ONES) & !v & HIGHS != 0
}

fn has_nul128(v: u128) -> bool {
    const O: u128 = (ONES as u128) << 64 | ONES as u128;
    const H: u128 = (HIGHS as u128) << 64 | HIGHS as u128;
    v.wrapping_sub(O) & !v & H != 0
}

/// The index of the first zero byte of `buf`.
fn first_nul(buf: &[u8]) -> Option<usize> {
    let mut at = 0;
    for block in buf.chunks_exact(16) {
        if has_nul128(u128::from_le_bytes(block.try_into().unwrap())) {
            break;
        }
        at += 16;
    }
    buf[at..].iter().position(|&b| b == 0).map(|i| at + i)
}

/// `size_t strlen(const char *s)` (0x416810, newlib): the number of bytes before the first zero.
/// Main RAM is scanned in place. Anything else (the scratchpad, memory past the end of RAM,
/// which reads as zeros) is read with the original's widths: 16 bytes from a 16-byte aligned
/// start, 8 from an 8-byte aligned one, bytes otherwise; a block that holds a zero is then
/// searched byte by byte.
pub fn strlen(c: &mut Cpu, s: u32) -> u32 {
    let mut p = s;
    if let Some(o) = ram_window(s, 1) {
        if let Some(i) = first_nul(&c.bus.ram[o..]) {
            return i as u32;
        }
        p = s.wrapping_add((RAM_SIZE - o) as u32);
    }
    if s & 0xf == 0 {
        while !has_nul128(c.bus.read128(p)) {
            p = p.wrapping_add(16);
        }
    } else if s & 7 == 0 {
        while !has_nul64(c.bus.read64(p)) {
            p = p.wrapping_add(8);
        }
    }
    while c.bus.read8(p) != 0 {
        p = p.wrapping_add(1);
    }
    p.wrapping_sub(s)
}

// ---------------------------------------------------------------------------
// Register adapters (the override table).

fn memcpy_a(c: &mut Cpu) {
    let (dst, src, n) = (abi::arg64(c, 0), abi::arg(c, 1), abi::arg64(c, 2));
    let ret = memcpy(c, dst, src, n);
    c.g[V0][0] = ret;
    abi::ret(c);
}

fn strlen_a(c: &mut Cpu) {
    adapt(c, strlen_a_entry)
}

fn strlen_a_entry(c: &mut Cpu, a: &Args) -> Done {
    let s = a.w(0);
    Ok(Out::word(strlen(c, s)))
}

/// The replacements of this unit: (address, register adapter, name).
/// memcpy called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_memcpy_a(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0041605c;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(memcpy_a)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            ssx3_ee_rt::cpu::sx(x0),
            x1 as u64,
            ssx3_ee_rt::cpu::sx(x2),
            0,
            0,
            0,
            0,
            0,
        ],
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
        let (dst, src, n) = (ssx3_ee_rt::cpu::sx(x0), x1, ssx3_ee_rt::cpu::sx(x2));
        let ret = memcpy(c, dst, src, n);
        c.g[V0][0] = ret;
        abi::ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// strlen called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_strlen_a(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00416810;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(strlen_a)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let s = x0;
        let len = strlen(c, s);
        abi::set_ret(c, len);
        abi::ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0041_605c, memcpy_a, "memcpy"),
    (0x0041_6810, strlen_a, "strlen"),
];

// ---------------------------------------------------------------------------
// Tests: each function against its generated twin (the old body) through
// `fakes::boundary_mapped`; the leaves make no calls and the fixtures read the result from RAM.

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes;
    use crate::difftest::{DATA, Rng, fill};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2};

    // The leaves hook no override slot and call nothing, so the gate word (`DATA + 0x70b0`,
    // magic 0x5e09_000b) of the fakes is not needed; the magic only salts the fixtures.
    const SALT: u64 = 0x5e09_000b_0000_0000;
    /// Where the wrappers store the whole `v0`.
    const RESULT: u32 = DATA + 0x10000;
    /// A dump of the scratchpad window the copies use, so the RAM comparison sees it.
    const SPR_DUMP: u32 = DATA + 0x10100;
    const SPR_WINDOW: usize = 0x800;
    /// The random bytes every fixture starts with (it also holds the strings).
    const ARENA: u32 = DATA + 0x11000;
    const ARENA_LEN: u32 = 0x5000;
    /// The end of main RAM; its last 0x1000 bytes are random too. Past it the bus reads zeros
    /// and drops writes.
    const RAM_END: u32 = 0x0200_0000;
    const SPR: u32 = 0x7000_0000;

    fn wrapped(c: &mut Cpu, f: fn(&mut Cpu)) {
        f(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
        let spr = c.bus.spr[..SPR_WINDOW].to_vec();
        c.bus.write_bytes(SPR_DUMP, &spr);
    }

    fn new_memcpy(c: &mut Cpu) {
        wrapped(c, memcpy_a)
    }

    fn new_strlen(c: &mut Cpu) {
        wrapped(c, strlen_a)
    }

    /// A machine whose RAM arena, RAM end and scratchpad window hold random bytes.
    fn machine(c: &mut Cpu, seed: u32, pc: u32) -> Rng {
        let mut r = fakes::machine(c, seed, SALT ^ pc as u64, 0);
        c.pc = pc;
        fill(c, &mut r, ARENA, ARENA_LEN / 4);
        fill(c, &mut r, RAM_END - 0x1000, 0x400);
        for b in c.bus.spr[..SPR_WINDOW + 0x100].iter_mut() {
            *b = r.next_u32() as u8;
        }
        r
    }

    /// The same RAM address through one of the six windows (base, 0x2000_0000, 0x3000_0000,
    /// kseg0, kseg1, 0x9000_0000); `only` limits the choice to the first windows, which read
    /// zeros and drop writes past the end of RAM.
    fn alias(r: &mut Rng, addr: u32, only: u32) -> u32 {
        const WINDOWS: [u32; 6] = [
            0,
            0x2000_0000,
            0x3000_0000,
            0x8000_0000,
            0xa000_0000,
            0x9000_0000,
        ];
        if addr >= RAM_END {
            return addr;
        }
        addr | WINDOWS[(r.next_u32() % only) as usize]
    }

    /// Upper register halves the functions must not care about.
    fn junk(r: &mut Rng) -> u64 {
        match r.next_u32() % 4 {
            0 | 1 => 0,
            2 => (r.next_u32() as u64) << 32,
            _ => 0xffff_ffff_0000_0000,
        }
    }

    // --- memcpy. -----------------------------------------------------------------------------

    #[derive(Clone, Copy)]
    struct Job {
        dst: u32,
        src: u32,
        n: u64,
        dst_hi: u64,
        src_hi: u64,
    }

    fn job(dst: u32, src: u32, n: u64) -> Job {
        Job {
            dst,
            src,
            n,
            dst_hi: 0,
            src_hi: 0,
        }
    }

    /// The same copy with random aliases and register upper halves.
    fn scrambled(r: &mut Rng, k: Job, windows: u32) -> Job {
        Job {
            dst: alias(r, k.dst, windows),
            src: alias(r, k.src, windows),
            dst_hi: junk(r),
            src_hi: junk(r),
            ..k
        }
    }

    fn memcpy_setup(c: &mut Cpu, seed: u32, k: &Job) {
        machine(c, seed, 0x0041_605c);
        c.g[A0][0] = k.dst_hi | k.dst as u64;
        c.g[A1][0] = k.src_hi | k.src as u64;
        c.g[A2][0] = k.n;
    }

    fn run_memcpy(cases: &[Job]) {
        fakes::boundary_mapped(
            new_memcpy,
            cases.len() as u32,
            &|c, seed| memcpy_setup(c, seed, &cases[seed as usize]),
            fakes::kernel_map,
            &[],
        );
    }

    const SRC_AT: u32 = ARENA + 0x100;
    const DST_AT: u32 = ARENA + 0x2800;

    // Branches: every size from 0 to 40 and the thresholds above (31/32/33 the 64-bit compare,
    // 39/40 the 8-byte steps, 63/64/65 two 32-byte steps, larger sizes up to 0x2010) at ten
    // source/destination alignment pairs: both 16-byte aligned (the 32-byte, 8-byte and byte
    // steps) and every other pair (all bytes, each bit of the alignment test). Disjoint buffers,
    // random RAM windows (the in-RAM block copy) and random register upper halves.
    #[test]
    fn memcpy_counts_boundary() {
        let counts = (0..=40u64).chain([
            47, 48, 55, 56, 63, 64, 65, 71, 72, 95, 96, 127, 128, 129, 255, 256, 257, 0x3ff, 0x400,
            0x401, 0x1000, 0x1003, 0x2010,
        ]);
        let aligns = [
            (0, 0),
            (0, 1),
            (1, 0),
            (2, 2),
            (4, 4),
            (8, 8),
            (8, 0),
            (0, 8),
            (15, 15),
            (0, 4),
        ];
        let mut r = Rng(SALT | 1);
        let mut cases = Vec::new();
        for n in counts {
            for (dd, ss) in aligns {
                let k = job(DST_AT + dd, SRC_AT + ss, n);
                cases.push(scrambled(&mut r, k, 6));
            }
        }
        run_memcpy(&cases);
    }

    // Branches: forward overlaps in both directions at deltas around 0, 8 and 16, 32, 48, 64 and
    // non-multiples of 16, with the source 16-byte aligned (`dst = src + 16`, `+ 32`: the wide
    // loops read what they wrote, a repeating pattern), 8-aligned and unaligned; sizes that end in
    // each of the 32-byte, 8-byte and byte steps; random aliases, so that the overlap crosses
    // windows. Every overlap with `dst > src` runs the original's access order.
    #[test]
    fn memcpy_overlap_boundary() {
        let deltas = [
            -0x50, -0x40, -0x31, -0x30, -0x21, -0x20, -0x18, -0x11, -0x10, -8, -1, 0, 1, 8, 0xf,
            0x10, 0x11, 0x18, 0x20, 0x21, 0x30, 0x31, 0x40, 0x50,
        ];
        let counts = [8, 32, 33, 40, 64, 65, 96, 0x107, 0x118];
        let mut r = Rng(SALT | 2);
        let mut cases = Vec::new();
        for n in counts {
            for delta in deltas {
                for ss in [0, 8, 3] {
                    let s = ARENA + 0x1200 + ss;
                    let k = job(s.wrapping_add_signed(delta), s, n);
                    cases.push(scrambled(&mut r, k, 6));
                }
            }
        }
        run_memcpy(&cases);
    }

    // Branches: register halves. Destination upper halves 0, 1, 0xffff_ffff, 0xdead_beef and
    // 0x8000_0000 (the return value is the whole register); source upper halves 0, 0xcafe_babe,
    // 0xffff_ffff (ignored); aligned and unaligned pointers, sizes under and over 0x20. Then the
    // size register as 64 bits where its low word is a bounded count: a set upper half makes the
    // size "not small" even for a low word under 0x20 (copied bytewise when the pointers are
    // unaligned, the whole low word as the count when aligned and at least 0x20); the low word
    // 0 copies nothing.
    #[test]
    fn memcpy_register_halves_boundary() {
        let dst_his = [
            0u64,
            1 << 32,
            0xffff_ffff << 32,
            0xdead_beef << 32,
            0x8000_0000 << 32,
        ];
        let src_his = [0u64, 0xcafe_babe << 32, 0xffff_ffff << 32];
        let mut cases = Vec::new();
        let mut i = 0;
        for n in [0u64, 5, 31, 32, 33, 47, 64, 100] {
            for (dd, ss) in [(0, 0), (1, 0), (0, 3), (8, 8)] {
                for dst_hi in dst_his {
                    cases.push(Job {
                        dst_hi,
                        src_hi: src_his[i % src_his.len()],
                        ..job(DST_AT + dd, SRC_AT + ss, n)
                    });
                    i += 1;
                }
            }
        }
        for hi in [0u64, 1 << 32, 0xdead_beef << 32, 0xffff_ffff << 32] {
            for low in [0x20u64, 0x21, 0x40, 0x47, 0x5f, 0x100] {
                cases.push(job(DST_AT, SRC_AT, hi | low));
            }
            for (dd, ss) in [(0, 1), (8, 8)] {
                for low in [0u64, 1, 5, 0x1f, 0x20, 0x47] {
                    cases.push(job(DST_AT + dd, SRC_AT + ss, hi | low));
                }
            }
        }
        run_memcpy(&cases);
    }

    // Branches: copies that run into the end of main RAM (the destination end: writes past it
    // are dropped; the source end: the bytes past it read as zero), aligned and unaligned,
    // through the base window and the uncached aliases, the whole copy past the first page, and
    // copies that overlap themselves there (`dst > src` by 0x40, `dst < src` by 0x10).
    #[test]
    fn memcpy_ram_end_boundary() {
        let mut r = Rng(SALT | 3);
        let mut cases = Vec::new();
        for back in [0x8, 0x10, 0x18, 0x20, 0x28, 0x30, 0x40, 0x41, 0x100, 0x101] {
            for n in [0x20, 0x40, 0x47, 0x100] {
                let k = job(RAM_END - back, SRC_AT, n);
                cases.push(scrambled(&mut r, k, 3));
                let k = job(DST_AT, RAM_END - back, n);
                cases.push(scrambled(&mut r, k, 3));
            }
            let k = job(RAM_END - back, RAM_END - back - 0x40, 0x80);
            cases.push(scrambled(&mut r, k, 3));
            let k = job(RAM_END - back - 0x10, RAM_END - back, 0x40);
            cases.push(scrambled(&mut r, k, 3));
        }
        run_memcpy(&cases);
    }

    // Branches: scratchpad (not main RAM, so the bus path) as the destination, the source and
    // both, with overlaps; RAM to scratchpad and back, aligned and unaligned, sizes under and over
    // the steps. The scratchpad window is dumped into RAM for the comparison.
    #[test]
    fn memcpy_scratchpad_boundary() {
        let mut r = Rng(SALT | 4);
        let mut cases = Vec::new();
        for n in [8, 32, 33, 47, 64, 0x103] {
            for (dd, ss) in [(0, 0), (1, 0), (8, 8)] {
                let k = job(SPR + 0x100 + dd, SRC_AT + ss, n);
                cases.push(scrambled(&mut r, k, 1));
                let k = job(DST_AT + dd, SPR + 0x100 + ss, n);
                cases.push(scrambled(&mut r, k, 1));
            }
        }
        for delta in [0x10, 0x20, 0x18, -0x10] {
            for n in [0x40, 0x47] {
                let s = SPR + 0x200;
                cases.push(job(s.wrapping_add_signed(delta), s, n));
            }
        }
        run_memcpy(&cases);
    }

    // --- strlen. -----------------------------------------------------------------------------

    /// A string at the guest address `addr` (a RAM window or the scratchpad) with its NUL at
    /// `addr + nul`; `None`: no zero byte up to the end of RAM.
    #[derive(Clone, Copy)]
    struct Str {
        addr: u32,
        hi: u64,
        nul: Option<u32>,
    }

    fn strlen_setup(c: &mut Cpu, seed: u32, k: &Str) {
        let mut r = machine(c, seed, 0x0041_6810);
        let spr = k.addr >> 28 == 7;
        let at = if spr {
            (k.addr & 0x3fff) as usize
        } else {
            (k.addr & 0x01ff_ffff) as usize
        };
        let len = match k.nul {
            Some(n) => n as usize,
            None => RAM_END as usize - at,
        };
        let mem = if spr { &mut c.bus.spr } else { &mut c.bus.ram };
        for byte in &mut mem[at..at + len] {
            // Nonzero bytes, many with the high bit and the neighbours of 0 and 0x80.
            *byte = match r.next_u32() % 8 {
                0 => 0x80,
                1 => 0x81,
                2 => 0xff,
                3 => 0x01,
                4 => 0x7f,
                _ => (r.next_u32() % 255 + 1) as u8,
            };
        }
        if k.nul.is_some() {
            mem[at + len] = 0;
        }
        c.g[A0][0] = k.hi | k.addr as u64;
    }

    fn run_strlen(cases: &[Str]) {
        fakes::boundary_mapped(
            new_strlen,
            cases.len() as u32,
            &|c, seed| strlen_setup(c, seed, &cases[seed as usize]),
            fakes::kernel_map,
            &[],
        );
    }

    // Branches: all sixteen start alignments (unaligned: bytewise; 8-aligned: 8-byte blocks;
    // 16-aligned: 16-byte blocks) and every NUL position from 0 to 48 bytes (the first, second,
    // third and fourth 16-byte block, both halves of each), then positions at and around larger
    // power-of-two boundaries up to 0x3000; the string bytes are random with a high share of
    // 0x01, 0x7f, 0x80, 0x81 and 0xff, the bytes after the NUL random (zeros included); random
    // RAM windows and register upper halves.
    #[test]
    fn strlen_boundary() {
        let lens = (0..=48u32).chain([
            63, 64, 65, 79, 80, 81, 95, 96, 97, 127, 128, 129, 255, 256, 257, 0x3ff, 0x400, 0x401,
            0x1000, 0x1001, 0x3000,
        ]);
        let mut r = Rng(SALT | 5);
        let mut cases = Vec::new();
        for len in lens {
            for a in 0..16 {
                let addr = alias(&mut r, ARENA + a, 6);
                cases.push(Str {
                    addr,
                    hi: junk(&mut r),
                    nul: Some(len),
                });
            }
        }
        run_strlen(&cases);
    }

    // Branches: register upper halves of the pointer (0, 1, 0xffff_ffff, 0xdead_beef and
    // 0x8000_0000: only the low word is the address), canonical kernel pointers, at three start
    // alignments, short and block-sized strings.
    #[test]
    fn strlen_register_halves_boundary() {
        let his = [
            0u64,
            1 << 32,
            0xffff_ffff << 32,
            0xdead_beef << 32,
            0x8000_0000 << 32,
        ];
        let mut cases = Vec::new();
        for len in [0, 5, 16, 40] {
            for a in [0, 3, 8] {
                for hi in his {
                    for window in [0, 0x8000_0000] {
                        cases.push(Str {
                            addr: ARENA + a + window,
                            hi,
                            nul: Some(len),
                        });
                    }
                }
            }
        }
        run_strlen(&cases);
    }

    // Branches: strings in the scratchpad (the bus path), four alignments, positions around the
    // blocks; and strings with no zero up to the end of main RAM (the NUL is then the zero the
    // bus reads past the end: the scan leaves the RAM fast path), at every alignment and
    // distance from the end up to 0x45 bytes and a few more, with and without a NUL close before
    // the end, through the base window and the uncached aliases.
    #[test]
    fn strlen_scratchpad_and_ram_end_boundary() {
        let mut r = Rng(SALT | 6);
        let mut cases = Vec::new();
        for len in [0, 1, 7, 8, 15, 16, 17, 31, 32, 33, 63, 64, 65] {
            for a in [0, 1, 8, 15] {
                cases.push(Str {
                    addr: SPR + 0x100 + a,
                    hi: 0,
                    nul: Some(len),
                });
            }
        }
        for back in (1..=0x45u32).chain([0x7f, 0x80, 0x81, 0x101]) {
            let addr = alias(&mut r, RAM_END - back, 3);
            cases.push(Str {
                addr,
                hi: junk(&mut r),
                nul: None,
            });
            let close = back % 5 + 1;
            if back > close {
                let addr = alias(&mut r, RAM_END - back, 3);
                cases.push(Str {
                    addr,
                    hi: 0,
                    nul: Some(back - close),
                });
            }
        }
        run_strlen(&cases);
    }
}
