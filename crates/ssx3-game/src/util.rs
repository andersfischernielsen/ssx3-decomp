//! Memory and string loops (`memset`, `strcpy`, `strcmp`,
//! `eaaa404^:docs/investigation/phase2-candidates.md`).
//!
//! These are leaves, but unlike Tier A they loop, and a loop is where the
//! machine delivers interrupts and thread switches. Each replacement keeps
//! the original's chunking (bytes until aligned, then quadwords/doublewords,
//! then a byte tail), charges the EE cycles block by block and per
//! iteration exactly as the generated dispatcher does, and makes the
//! back-edge event checks at the same loop heads.
//!
//! # Event checks
//!
//! Each replacement copies the loop shape of its original (structured loop
//! or `match pc` dispatcher re-enterable at its loop heads); the rules and
//! helpers are in [`crate::events`].
//!
//! Registers that the original leaves behind (loop flags in v0, the last
//! loaded quadword in a temporary, 0/-1 sentinels) are reproduced too: the
//! differential tests compare v0/v1 and the upper GPR halves as hard state.

use crate::abi::{gpr128, r32, ret, set_word};
use crate::events::{back_edge_unwinds, deliver_event_here, event_due, Resume};
use crate::mmi::{lq, pand, pcpyld, pcpyud, pnot, psubb, psubw};
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

/// Replacements in this package: (address, function, name).
pub const OVERRIDES: &[(u32, GuestFn, &str)] = &[];

// ---------------------------------------------------------------------------
// memset / EA_MemSet (dispatcher shape: resumable at their loop heads).

const MEMSET: u32 = 0x0041_6210;
const MEMSET_END: u32 = 0x0041_62d0;
/// Resume points (loop heads with an event check).
const MEMSET_QUADS: u32 = 0x0041_624c;
const MEMSET_DOUBLE_STEP: u32 = 0x0041_6270;
const MEMSET_BYTES: u32 = 0x0041_62ac;

#[derive(Clone, Copy, PartialEq, Debug)]
enum MemsetStage {
    Entry,
    /// 32 bytes per iteration from the replicated quadword in t0.
    Quads,
    /// 8 bytes per iteration from the replicated doubleword in v1; `resume`
    /// enters at the count step after a store (0x416270).
    Doubles {
        resume: bool,
    },
    /// The byte tail; `resume` enters the loop body (0x4162ac).
    Bytes {
        resume: bool,
    },
}

/// `memset(dst, c, n)` (0x416210, newlib): fills `n` bytes with the low byte
/// of `c` and returns `dst`.
///
/// When `n >= 8` and `dst` is 16-byte aligned the byte is replicated
/// (`pcpyh`, then `pcpyld` into a quadword) and stored 32 bytes per
/// iteration while `n >= 32`, then 8 bytes per iteration while `n >= 8`;
/// the rest (or everything, otherwise) goes byte by byte.
///
/// The original is a `match pc` dispatcher whose loops return on an unwind
/// request; the trampoline re-enters it at the loop head, so those heads are
/// entry points here too.
pub fn memset(c: &mut Cpu) {
    let mut stage = match c.pc {
        MEMSET => MemsetStage::Entry,
        MEMSET_QUADS => MemsetStage::Quads,
        MEMSET_DOUBLE_STEP => MemsetStage::Doubles { resume: true },
        MEMSET_BYTES => MemsetStage::Bytes { resume: true },
        pc => {
            c.jump_out(pc, MEMSET, MEMSET_END);
            return;
        }
    };
    loop {
        let flow = match stage {
            MemsetStage::Entry => memset_entry(c),
            MemsetStage::Quads => memset_quads(c),
            MemsetStage::Doubles { resume } => memset_doubles(c, resume),
            MemsetStage::Bytes { resume } => memset_bytes(c, resume),
        };
        match flow {
            Resume::Go(s) => stage = s,
            Resume::Done => {
                c.cycles += 2;
                c.g[V0][0] = c.g[A0][0];
                ret(c);
                return;
            }
            Resume::Unwind => return,
        }
    }
}

/// Size and alignment tests; builds the fill pattern for the wide paths.
fn memset_entry(c: &mut Cpu) -> Resume<MemsetStage> {
    let n = c.g[A2][0];
    c.cycles += 3;
    c.g[V0][0] = (n < 8) as u64;
    c.g[V1][0] = c.g[A0][0];
    if n < 8 {
        return Resume::Go(MemsetStage::Bytes { resume: false });
    }
    c.cycles += 3;
    c.g[V0][0] = c.g[A0][0] & 0xf;
    c.g[A3][0] = c.g[A0][0];
    if c.g[V0][0] != 0 {
        return Resume::Go(MemsetStage::Bytes { resume: false });
    }
    c.cycles += 8;
    let byte = c.g[A1][0] & 0xff;
    c.g[T1][0] = byte;
    c.g[T2][0] = (n < 0x20) as u64;
    c.g[T0][0] = byte << 8 | byte;
    // pcpyh v1, t0: each 64-bit lane gets its lowest halfword four times
    // (the upper lane comes from t0's stale upper half).
    let rep = |x: u64| (x & 0xffff) * 0x0001_0001_0001_0001;
    c.g[V1] = [rep(c.g[T0][0]), rep(c.g[T0][1])];
    c.g[V0][0] = (n < 8) as u64;
    if n < 0x20 {
        return Resume::Go(MemsetStage::Doubles { resume: false });
    }
    c.cycles += 1;
    // pcpyld t0, v1, v1: the 8-byte pattern in both lanes.
    c.g[T0] = [c.g[V1][0], c.g[V1][0]];
    Resume::Go(MemsetStage::Quads)
}

/// 32 bytes per iteration (two `sq` of t0) while `n >= 32`.
fn memset_quads(c: &mut Cpu) -> Resume<MemsetStage> {
    let (mut dst, mut n) = (r32(c, A3), r32(c, A2));
    loop {
        // The loop state lives in the registers (re-read after an event).
        let pattern = gpr128(c, T0);
        c.cycles += 7;
        c.bus.write128(dst, pattern);
        n = n.wrapping_sub(0x20);
        dst = dst.wrapping_add(0x10);
        let done = n < 0x20;
        c.bus.write128(dst, pattern);
        dst = dst.wrapping_add(0x10);
        c.g[V0][0] = done as u64;
        set_word(c, A2, n);
        set_word(c, A3, dst);
        if done {
            break;
        }
        if back_edge_unwinds(c, MEMSET_QUADS) {
            return Resume::Unwind;
        }
        (dst, n) = (r32(c, A3), r32(c, A2));
    }
    c.cycles += 2;
    c.g[V0][0] = (n < 8) as u64;
    Resume::Go(MemsetStage::Doubles { resume: false })
}

/// 8 bytes per iteration (`sd` of v1) while `n >= 8`; enters with the
/// `n < 8` flag in v0.
fn memset_doubles(c: &mut Cpu, resume: bool) -> Resume<MemsetStage> {
    let (mut dst, mut n) = (r32(c, A3), r32(c, A2));
    let mut store = !resume;
    loop {
        if store {
            c.cycles += 4;
            if c.g[V0][0] != 0 {
                break;
            }
            c.sd(dst, c.g[V1][0]);
            if back_edge_unwinds(c, MEMSET_DOUBLE_STEP) {
                return Resume::Unwind;
            }
            (dst, n) = (r32(c, A3), r32(c, A2));
        }
        store = true;
        c.cycles += 3;
        n = n.wrapping_sub(8);
        dst = dst.wrapping_add(8);
        c.g[V0][0] = (n < 8) as u64;
        set_word(c, A2, n);
        set_word(c, A3, dst);
    }
    c.cycles += 1;
    c.g[V1][0] = c.g[A3][0];
    Resume::Go(MemsetStage::Bytes { resume: false })
}

/// The byte tail: `n` counts down to -1 (kept in v0); the pointer is v1.
fn memset_bytes(c: &mut Cpu, resume: bool) -> Resume<MemsetStage> {
    if !resume {
        c.cycles += 5;
        c.g[V0][0] = u64::MAX;
        set_word(c, A2, r32(c, A2).wrapping_sub(1));
        if r32(c, A2) == u32::MAX {
            return Resume::Done;
        }
        c.cycles += 2;
    }
    let (mut p, mut n) = (r32(c, V1), r32(c, A2));
    loop {
        c.cycles += 7;
        c.sb(p, c.g[A1][0]);
        n = n.wrapping_sub(1);
        p = p.wrapping_add(1);
        set_word(c, A2, n);
        set_word(c, V1, p);
        if n == u32::MAX {
            break;
        }
        if back_edge_unwinds(c, MEMSET_BYTES) {
            return Resume::Unwind;
        }
        (p, n) = (r32(c, V1), r32(c, A2));
    }
    Resume::Done
}

// ---------------------------------------------------------------------------
// Strings: newlib's word-at-a-time scans.
//
// A byte is zero iff the high bit of `(b - 1) & !b` is set; newlib tests
// 8 bytes at once with `(x - 0x0101..01) & !x & 0x8080..80` (a 64-bit
// subtraction, whose borrows can only cause false positives above a real
// zero byte) and 16 bytes at once with the same formula in MMI lanes
// (`psubb`: per-byte, no borrows). A hit only says "a zero is somewhere in
// here"; the exact position is then found by a byte loop.

/// 0x0101..01 and 0x8080..80 as the original builds them in a register.
const ONES: u64 = 0x0101_0101_0101_0101;
const HIGHS: u64 = 0x8080_8080_8080_8080;

/// `addiu r, r, k` on a register.
#[inline]
fn bump(c: &mut Cpu, r: usize, k: i32) {
    set_word(c, r, r32(c, r).wrapping_add(k as u32));
}

/// `strcpy(dst, src)` (0x4166f4, newlib): copies `src` with its NUL and
/// returns `dst`.
///
/// When both pointers are 8-byte aligned it copies whole blocks that hold
/// no zero byte: 16 bytes per iteration (MMI test, `sq`) if both are 16-byte
/// aligned, else 8 bytes (`sd`). The block with the NUL, and unaligned
/// strings, go byte by byte. A block is stored only after it was tested.
pub fn strcpy(c: &mut Cpu) {
    const QUAD_HEAD: u32 = 0x0041_6778;
    const DOUBLE_HEAD: u32 = 0x0041_67c4;
    const BYTE_HEAD: u32 = 0x0041_67ec;
    c.cycles += 5;
    c.g[A3][0] = c.g[A0][0];
    c.g[T0][0] = c.g[A1][0] | c.g[A3][0];
    c.g[V0][0] = c.g[T0][0] & 7;
    c.g[V1][0] = c.g[A3][0];
    // The wide paths leave v1 = dst and a1 = src at the block with the NUL.
    'bytes: {
        if c.g[V0][0] != 0 {
            break 'bytes;
        }
        c.cycles += 17;
        c.g[V0][0] = c.g[T0][0] & 0xf;
        c.g[T1][0] = ONES;
        c.g[A0][0] = HIGHS;
        if c.g[V0][0] == 0 {
            // 16-byte blocks: t1 = the block, t2/t0 = the constants.
            c.cycles += 11;
            c.g[T2] = pcpyld(c.g[T1], c.g[T1]);
            c.g[T1] = lq(c, r32(c, A1));
            c.g[T0] = pcpyld(c.g[A0], c.g[A0]);
            c.g[V1] = pnot(c.g[T1]);
            c.g[V0] = pand(pand(psubb(c.g[T1], c.g[T2]), c.g[V1]), c.g[T0]);
            c.g[A0] = pcpyud(c.g[V0], c.g[T1]);
            c.g[V1][0] = c.g[V0][0] | c.g[A0][0];
            c.g[A2][0] = c.g[A3][0];
            if c.g[V1][0] == 0 {
                loop {
                    c.cycles += 11;
                    c.sq(T1, r32(c, A2));
                    bump(c, A1, 0x10);
                    c.g[T1] = lq(c, r32(c, A1));
                    c.g[V1] = pnot(c.g[T1]);
                    c.g[V0] = pand(pand(psubb(c.g[T1], c.g[T2]), c.g[V1]), c.g[T0]);
                    c.g[A0] = pcpyud(c.g[V0], c.g[T1]);
                    c.g[V1][0] = c.g[V0][0] | c.g[A0][0];
                    bump(c, A2, 0x10);
                    if c.g[V1][0] != 0 {
                        break;
                    }
                    if event_due(c) {
                        deliver_event_here(c, QUAD_HEAD);
                    }
                }
                c.cycles += 2;
                c.g[V1][0] = c.g[A2][0];
                break 'bytes;
            }
        } else {
            // 8-byte blocks: t2 = the block.
            c.g[T2][0] = c.ld(r32(c, A1));
            c.cycles += 6;
            let x = c.g[T2][0];
            c.g[V1][0] = !x;
            c.g[V0][0] = x.wrapping_sub(c.g[T1][0]) & !x & c.g[A0][0];
            c.g[A2][0] = c.g[A3][0];
            if c.g[V0][0] == 0 {
                loop {
                    c.cycles += 9;
                    c.sd(r32(c, A2), c.g[T2][0]);
                    bump(c, A1, 8);
                    let x = c.ld(r32(c, A1));
                    c.g[T2][0] = x;
                    c.g[V0][0] = !x;
                    c.g[V1][0] = x.wrapping_sub(c.g[T1][0]) & !x & c.g[A0][0];
                    bump(c, A2, 8);
                    if c.g[V1][0] != 0 {
                        break;
                    }
                    if event_due(c) {
                        deliver_event_here(c, DOUBLE_HEAD);
                    }
                }
            }
        }
        c.cycles += 1;
        c.g[V1][0] = c.g[A2][0];
    }
    // Byte by byte, NUL included.
    loop {
        c.cycles += 7;
        let b = c.lbu(r32(c, A1));
        bump(c, A1, 1);
        c.sb(r32(c, V1), b);
        c.g[V0][0] = sx((b as u32) << 24);
        bump(c, V1, 1);
        if b == 0 {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, BYTE_HEAD);
        }
    }
    c.cycles += 2;
    c.g[V0][0] = c.g[A3][0];
    ret(c);
}

const STRCMP: u32 = 0x0041_65a8;
const STRCMP_END: u32 = 0x0041_66f4;
/// Resume points (loop heads with an event check).
const STRCMP_QUADS: u32 = 0x0041_6628;
const STRCMP_DOUBLES: u32 = 0x0041_6688;
const STRCMP_BYTES: u32 = 0x0041_66c0;

#[derive(Clone, Copy, PartialEq, Debug)]
enum StrcmpStage {
    Entry,
    /// 16 bytes per iteration: v0 = the block of `a` just compared equal,
    /// v1 = its complement; looks for a NUL in it, then compares the next.
    Quads,
    /// The same with 8-byte blocks (v0 = the block, t0 = its complement).
    Doubles,
    /// Byte loop head: v0 = `*a` (signed); fetch it unsigned into v1.
    ByteTest,
    /// Compare `*a` (v1) with `*b`.
    Bytes,
}

/// `strcmp(a, b)` (0x4165a8, newlib): `*a - *b` (as unsigned bytes) at the
/// first difference, or 0.
///
/// When both pointers are 8-byte aligned it compares whole blocks (16 bytes
/// with `psubw` if both are 16-byte aligned, else 8 bytes) and stops with 0
/// when an equal block holds a NUL; at the first unequal block (or for
/// unaligned strings from the start) it continues byte by byte.
///
/// Like `memset` it is a `match pc` dispatcher whose loops return on an
/// unwind request, so its loop heads are entry points too.
pub fn strcmp(c: &mut Cpu) {
    let mut stage = match c.pc {
        STRCMP => StrcmpStage::Entry,
        STRCMP_QUADS => StrcmpStage::Quads,
        STRCMP_DOUBLES => StrcmpStage::Doubles,
        STRCMP_BYTES => StrcmpStage::Bytes,
        pc => {
            c.jump_out(pc, STRCMP, STRCMP_END);
            return;
        }
    };
    loop {
        let flow = match stage {
            StrcmpStage::Entry => strcmp_entry(c),
            StrcmpStage::Quads => strcmp_quads(c),
            StrcmpStage::Doubles => strcmp_doubles(c),
            StrcmpStage::ByteTest => strcmp_byte_test(c),
            StrcmpStage::Bytes => strcmp_bytes(c),
        };
        match flow {
            Resume::Go(s) => stage = s,
            Resume::Done | Resume::Unwind => return,
        }
    }
}

/// Return `v` (equal strings: 0).
fn strcmp_return(c: &mut Cpu, v: u64) -> Resume<StrcmpStage> {
    c.cycles += 2;
    c.g[V0][0] = v;
    ret(c);
    Resume::Done
}

/// Leave the block loops for the byte loop at `a` (v0 = `*a`, signed).
fn strcmp_to_bytes(c: &mut Cpu) -> Resume<StrcmpStage> {
    c.g[V0][0] = c.lb(r32(c, A0));
    Resume::Go(StrcmpStage::ByteTest)
}

/// Alignment tests; compares the first block.
fn strcmp_entry(c: &mut Cpu) -> Resume<StrcmpStage> {
    c.cycles += 4;
    c.g[T0][0] = c.g[A0][0] | c.g[A1][0];
    c.g[V0][0] = c.g[T0][0] & 7;
    if c.g[V0][0] != 0 {
        return strcmp_to_bytes(c);
    }
    c.cycles += 17;
    c.g[T1][0] = c.g[T0][0] & 0xf;
    c.g[A3][0] = ONES;
    c.g[A2][0] = HIGHS;
    c.g[V0][0] = c.ld(r32(c, A1));
    if c.g[T1][0] != 0 {
        // 8-byte blocks: compare the first.
        c.cycles += 3;
        c.g[V1][0] = c.ld(r32(c, A0));
        if c.g[V1][0] != c.g[V0][0] {
            return strcmp_to_bytes(c);
        }
        c.cycles += 2;
        c.g[V0][0] = c.ld(r32(c, A0));
        c.g[T0][0] = !c.g[V0][0];
        return Resume::Go(StrcmpStage::Doubles);
    }
    // 16-byte blocks: compare the first (a3 = word differences).
    c.cycles += 9;
    c.g[V1] = lq(c, r32(c, A0));
    c.g[T0] = pcpyld(c.g[A3], c.g[A3]);
    c.g[V0] = lq(c, r32(c, A1));
    c.g[T2] = pcpyld(c.g[A2], c.g[A2]);
    c.g[A3] = psubw(c.g[V0], c.g[V1]);
    c.g[A2] = pcpyud(c.g[A3], c.g[A0]);
    c.g[V1][0] = c.g[A2][0] | c.g[A3][0];
    if c.g[V1][0] != 0 {
        return strcmp_to_bytes(c);
    }
    c.cycles += 2;
    c.g[V0] = lq(c, r32(c, A0));
    c.g[V1] = pnot(c.g[V0]);
    Resume::Go(StrcmpStage::Quads)
}

fn strcmp_quads(c: &mut Cpu) -> Resume<StrcmpStage> {
    loop {
        // A NUL in the (equal) block ends the strings.
        c.cycles += 7;
        c.g[V0] = pand(pand(psubb(c.g[V0], c.g[T0]), c.g[V1]), c.g[T2]);
        c.g[V1] = pcpyud(c.g[V0], c.g[A0]);
        c.g[A2][0] = c.g[V1][0] | c.g[V0][0];
        bump(c, A0, 0x10);
        if c.g[A2][0] != 0 {
            return strcmp_return(c, 0);
        }
        // Compare the next blocks.
        c.cycles += 8;
        bump(c, A1, 0x10);
        c.g[V0] = lq(c, r32(c, A0));
        c.g[V1] = lq(c, r32(c, A1));
        c.g[A3] = psubw(c.g[V0], c.g[V1]);
        c.g[A2] = pcpyud(c.g[A3], c.g[A0]);
        c.g[T1][0] = c.g[A2][0] | c.g[A3][0];
        if c.g[T1][0] != 0 {
            c.cycles += 2;
            return strcmp_to_bytes(c);
        }
        c.g[V1] = pnot(c.g[V0]);
        if back_edge_unwinds(c, STRCMP_QUADS) {
            return Resume::Unwind;
        }
    }
}

fn strcmp_doubles(c: &mut Cpu) -> Resume<StrcmpStage> {
    loop {
        c.cycles += 5;
        c.g[V0][0] = c.g[V0][0].wrapping_sub(c.g[A3][0]) & c.g[T0][0] & c.g[A2][0];
        bump(c, A0, 8);
        if c.g[V0][0] != 0 {
            return strcmp_return(c, 0);
        }
        c.cycles += 5;
        bump(c, A1, 8);
        c.g[V0][0] = c.ld(r32(c, A0));
        c.g[V1][0] = c.ld(r32(c, A1));
        if c.g[V1][0] != c.g[V0][0] {
            c.cycles += 2;
            return strcmp_to_bytes(c);
        }
        c.g[T0][0] = !c.g[V0][0];
        if back_edge_unwinds(c, STRCMP_DOUBLES) {
            return Resume::Unwind;
        }
    }
}

fn strcmp_byte_test(c: &mut Cpu) -> Resume<StrcmpStage> {
    c.cycles += 2;
    c.g[V1][0] = c.lbu(r32(c, A0));
    if c.g[V0][0] == 0 {
        return strcmp_diff(c);
    }
    if back_edge_unwinds(c, STRCMP_BYTES) {
        return Resume::Unwind;
    }
    Resume::Go(StrcmpStage::Bytes)
}

fn strcmp_bytes(c: &mut Cpu) -> Resume<StrcmpStage> {
    c.cycles += 5;
    // `*a` sign-extended (sll 24, sra 24) against `*b` loaded signed.
    let a = c.g[V1][0] as u8 as i8 as i64 as u64;
    c.g[V1][0] = c.lb(r32(c, A1));
    c.g[V0][0] = a;
    if c.g[V0][0] != c.g[V1][0] {
        c.g[V1][0] = c.lbu(r32(c, A0));
        return strcmp_diff(c);
    }
    c.cycles += 3;
    bump(c, A0, 1);
    bump(c, A1, 1);
    c.g[V0][0] = c.lb(r32(c, A0));
    Resume::Go(StrcmpStage::ByteTest)
}

/// `*a - *b` as unsigned bytes (v1 = `*a`).
fn strcmp_diff(c: &mut Cpu) -> Resume<StrcmpStage> {
    c.cycles += 3;
    c.g[V0][0] = c.lbu(r32(c, A1));
    set_word(c, V0, r32(c, V1).wrapping_sub(r32(c, V0)));
    ret(c);
    Resume::Done
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::events::{check_events, driven, schedule};
    use crate::difftest::{fill, scramble, Rng, DATA};

    /// A length biased toward the edges of each chunking stage.
    fn pick_len(r: &mut Rng) -> u32 {
        match r.next_u32() % 10 {
            0 => 0,
            1 => 1,
            2 => r.next_u32() % 8,
            3 => r.next_u32() % 40,
            4 => 14 + r.next_u32() % 24,
            5 => [7, 8, 9, 15, 16, 17, 18, 31, 32, 33, 63, 64, 127, 128, 129]
                [(r.next_u32() % 15) as usize],
            6 => r.next_u32() % 300,
            7 => 120 + r.next_u32() % 400,
            8 => r.next_u32() % 2000,
            _ => 3000 + r.next_u32() % 3000,
        }
    }

    /// Random bytes in the test area, a source and a destination (possibly
    /// overlapping, possibly unaligned) and a length.
    fn copy_setup(c: &mut Cpu, r: &mut Rng, allow_overlap: bool) -> (u32, u32, u32) {
        fill(c, r, DATA, 0x6000);
        let n = pick_len(r);
        let aligned = r.next_u32() % 2 == 0;
        let off = |r: &mut Rng| if aligned { 0 } else { r.next_u32() % 16 };
        let src = DATA + 0x100 + 0x10 * (r.next_u32() % 16) + off(r);
        let dst = if allow_overlap && r.next_u32() % 3 == 0 {
            let d = (r.next_u32() % 81) as i32 - 40;
            let d = if aligned { d & !15 } else { d };
            src.wrapping_add(d as u32)
        } else {
            DATA + 0x2000 + 0x10 * (r.next_u32() % 16) + off(r)
        };
        (dst, src, n)
    }

    driven!(gen_memcpy, ssx3_ee::s15::f_0041605c__generated);

    driven!(gen_ea_mem_copy, ssx3_ee::s14::f_003e6574__generated);

    driven!(gen_ustr_len, ssx3_ee::s14::f_003dbca0__generated);

    driven!(gen_memset, ssx3_ee::s15::f_00416210__generated);
    driven!(hand_memset, memset);
    driven!(gen_ea_mem_set, ssx3_ee::s14::f_003e6448__generated);

    #[test]
    fn memset_matches() {
        check_events(gen_memset, hand_memset, 600, &|c, seed| {
            let mut r = Rng(0x6d65_6d73_6574 ^ (seed as u64) << 20);
            scramble(c, &mut r);
            let (dst, _, n) = copy_setup(c, &mut r, false);
            c.g[A0][0] = sx(dst);
            c.g[A2][0] = sx(n);
            schedule(c, &mut r, seed, 0x0041_6210)
        });
    }

    /// A string of `len` non-zero bytes (biased toward 0x01, 0x7f, 0x80, 0xff,
    /// the edges of the zero-byte tests) at `at`, then the NUL.
    fn put_str(c: &mut Cpu, r: &mut Rng, at: u32, len: u32) {
        for i in 0..len {
            let b = match r.next_u32() % 6 {
                0 => [1u8, 0x7f, 0x80, 0xff, 0xfe, 2][(r.next_u32() % 6) as usize],
                _ => (r.next_u32() as u8).max(1),
            };
            c.bus.write8(at + i, b);
        }
        c.bus.write8(at + len, 0);
    }

    /// Two addresses in separate areas with the same, random or 8/16-byte
    /// alignment.
    fn str_ptrs(r: &mut Rng) -> (u32, u32) {
        let (a, b) = (
            DATA + 0x10 * (r.next_u32() % 32),
            DATA + 0x3000 + 0x10 * (r.next_u32() % 32),
        );
        match r.next_u32() % 4 {
            0 => (a, b),
            1 => (a + 8, b + 8 * (r.next_u32() % 2)),
            2 => {
                let o = r.next_u32() % 16;
                (a + o, b + o)
            }
            _ => (a + r.next_u32() % 16, b + r.next_u32() % 16),
        }
    }

    driven!(gen_strlen, ssx3_ee::s15::f_00416810__generated);

    driven!(gen_strcpy, ssx3_ee::s15::f_004166f4__generated);
    driven!(hand_strcpy, strcpy);

    driven!(gen_strcmp, ssx3_ee::s15::f_004165a8__generated);
    driven!(hand_strcmp, strcmp);

    #[test]
    fn strcpy_matches() {
        check_events(gen_strcpy, hand_strcpy, 600, &|c, seed| {
            let mut r = Rng(0x7374_7263_7079 ^ (seed as u64) << 20);
            scramble(c, &mut r);
            fill(c, &mut r, DATA, 0x2000);
            let (src, dst) = str_ptrs(&mut r);
            let len = pick_len(&mut r) % 3000;
            put_str(c, &mut r, src, len);
            c.g[A0][0] = sx(dst);
            c.g[A1][0] = sx(src);
            schedule(c, &mut r, seed, 0x0041_66f4)
        });
    }

    #[test]
    fn strcmp_matches() {
        check_events(gen_strcmp, hand_strcmp, 900, &|c, seed| {
            let mut r = Rng(0x7374_7263_6d70 ^ (seed as u64) << 20);
            scramble(c, &mut r);
            fill(c, &mut r, DATA, 0x2000);
            let (a, b) = str_ptrs(&mut r);
            let len = pick_len(&mut r) % 3000;
            put_str(c, &mut r, a, len);
            // b: a copy of a, then maybe changed at one position (a byte,
            // the NUL moved earlier or later).
            for i in 0..=len {
                let v = c.bus.read8(a + i);
                c.bus.write8(b + i, v);
            }
            match r.next_u32() % 4 {
                0 => {}
                1 if len > 0 => {
                    let i = r.next_u32() % len;
                    let v = (r.next_u32() as u8).max(1);
                    c.bus.write8(b + i, v);
                }
                2 if len > 0 => c.bus.write8(b + r.next_u32() % len, 0),
                _ => {
                    let extra = 1 + r.next_u32() % 20;
                    put_str(c, &mut r, b + len, extra)
                }
            }
            let (a, b) = if r.next_u32() % 2 == 0 {
                (a, b)
            } else {
                (b, a)
            };
            c.g[A0][0] = sx(a);
            c.g[A1][0] = sx(b);
            schedule(c, &mut r, seed, 0x0041_65a8)
        });
    }
}
