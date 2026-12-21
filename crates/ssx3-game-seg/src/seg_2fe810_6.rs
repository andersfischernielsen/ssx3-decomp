//! `seg_2fe810_6` (`seg/seg_2FE810`), native (`docs/plans/single-loop.md`, cluster n31, list
//! `list-n31-seg-seg_2fe810-6`): `libmpeg_AddPredAndStore` (0x0040_4b78), the macroblock
//! finisher.
//!
//! The decoder state stays in guest RAM at its `S4B78` layout: the two `E4B78` macroblock
//! records at `+0x590` (stride `0x140`: block copy tables `fa`/`fb` at `+0x28`/`+0x38`, eight
//! `B4B78` descriptors at `+0x48` stride `0x1c`, `dst` at `+0x128`, `count` at `+0x12c`,
//! `f130` at `+0x130`, `enable` at `+0x138`, `f13C` at `+0x13c`) and the prediction pointer
//! `f81C` at `+0x81c`. Every field is re-read after the calls that can change it (count after
//! each `fa`/`fb` pair, the two flags after the block loop and after `libmpeg_Error`, `dst`,
//! `src` and `f81C` before the pixel pass). The block copy routines and `libmpeg_Error` stay
//! whole-lane calls by address (`call_full`: `a0`..`a3`, `t0`..`t3`, whole 64-bit `v0`), so the
//! call logs match the generated body's (same-unit calls included).
//!
//! The two pixel passes are the generated body's inlined MMI loops: 24 rounds of 16 halfword
//! samples read by `lq` (16-byte aligned), packed with `pminh`/`pmaxh`/`ppacb` and written by
//! `sq`. They are implemented over typed `u128` values with the same 16-byte bus accesses and
//! clamp mask (`D_00405B30` at `0x0040_5b30`), preserving read-before-write order and pointer
//! wrapping. The returned `v0` is the original body's leftover: `&e[n].dst` for the two clamp
//! store paths, and the low 64 bits of the last residual quad (the `lq v0` in the generated
//! residual loop) when prediction and residual are added.
//!
//! Floats: none. Not reproduced on purpose: cycle charges, guest stack frames and saved
//! registers, register garbage and the `mult` LO/HI side effects, stale argument registers for
//! callees that ignore them, and event back-edge delivery timing (native code charges no cycles,
//! so the 60 Hz boundary fixtures never make an event due). Kernel services: none. No function is
//! held out of `TYPED`.

use crate::abi::{arg, arg64};
use crate::call::{call_ptr, Unwound, JOB_RA};
use crate::events::{deliver_event_here, event_due};
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

/// `libmpeg_Error` (`0x0040_34a8`).
const LIBMPEG_ERROR: u32 = 0x0040_34a8;

// --- Guest data, constants and field offsets. --------------------------------------------------

/// `D_00497E98`, the "intra && skip" error message.
const ERROR_MSG: u32 = 0x0049_7e98;
/// `D_00405B30`, the `0x00FF` halfword clamp mask loaded by the generated pixel loops.
const CLAMP_MASK: u32 = 0x0040_5b30;

/// `S4B78` fields.
const MB_RECORD_BASE: u32 = 0x590;
const MB_ENTRY_STRIDE: u32 = 0x140;
const MB_PREDICTION: u32 = 0x81c;

/// `E4B78` fields relative to the record base.
const MB_SRC: u32 = 0x04;
const MB_FA: u32 = 0x28;
const MB_FB: u32 = 0x38;
const MB_BLOCKS: u32 = 0x48;
const MB_DST: u32 = 0x128;
const MB_COUNT: u32 = 0x12c;
const MB_F130: u32 = 0x130;
const MB_ENABLE: u32 = 0x138;
const MB_F13C: u32 = 0x13c;
const BLK_DESC_STRIDE: u32 = 0x1c;

/// Loop back-edge heads of the call loop and the two 24-round pixel loops.
const COUNT_LOOP_HEAD: u32 = 0x0040_4bf0;
const RESIDUAL_LOOP_HEAD: u32 = 0x0040_5a98;
const STORE_LOOP_HEAD: u32 = 0x0040_5af8;

/// Rounds of each pixel loop (`T4` starts at 24) and the bytes read/written per round.
const PIXEL_ROUNDS: u32 = 24;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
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

/// Apply `f` to each of the eight halfword lanes of two 128-bit values.
fn map_h(a: u128, b: u128, f: impl Fn(u16, u16) -> u16) -> u128 {
    let mut out = 0u128;
    for i in 0..8u32 {
        let x = (a >> (16 * i)) as u16;
        let y = (b >> (16 * i)) as u16;
        out |= (f(x, y) as u128) << (16 * i);
    }
    out
}

#[inline]
fn paddh(a: u128, b: u128) -> u128 {
    map_h(a, b, |x, y| x.wrapping_add(y))
}

#[inline]
fn pminh(a: u128, b: u128) -> u128 {
    map_h(a, b, |x, y| (x as i16).min(y as i16) as u16)
}

#[inline]
fn pmaxh(a: u128, b: u128) -> u128 {
    map_h(a, b, |x, y| (x as i16).max(y as i16) as u16)
}

/// `ppacb rd, rs, rt`: pack the even bytes of `rt` into the low half and the even bytes of `rs`
/// into the high half of `rd`.
fn ppacb(rs: u128, rt: u128) -> u128 {
    let s = rs.to_le_bytes();
    let t = rt.to_le_bytes();
    let mut out = [0u8; 16];
    for i in 0..8 {
        out[i] = t[2 * i];
        out[8 + i] = s[2 * i];
    }
    u128::from_le_bytes(out)
}

// --- libmpeg_AddPredAndStore (0x00404b78). ----------------------------------------------------

/// `void libmpeg_AddPredAndStore(Mpeg* m, int blk)` (0x00404b78): run macroblock record
/// `blk * 0x140`'s `fa[i]`/`fb[i]` copy routines when enabled and `count > 0` (count re-read
/// after each pair), report via `libmpeg_Error` when both flags are set, then clamp the
/// record's source to bytes with the 24-round MMI store loop (`f130`), clamp the prediction
/// pointer with it (`f13C` only), or add prediction and residual with the 24-round MMI residual
/// loop (neither flag). Returns the original body's leftover `v0`: the `&e[n].dst` field address
/// for the clamp store paths, or the last `lq v0` residual quad (low 64 bits) on the residual
/// path.
pub fn libmpeg_add_pred_and_store(c: &mut Cpu, m_full: u64, blk: u32) -> R<u64> {
    let m = m_full as u32;
    let offset = blk.wrapping_mul(MB_ENTRY_STRIDE);
    let entry = m.wrapping_add(MB_RECORD_BASE).wrapping_add(offset);

    let enable = rd32(c, entry.wrapping_add(MB_ENABLE));
    if enable != 0 {
        let count_addr = entry.wrapping_add(MB_COUNT);
        if (c.lw(count_addr) as i64) > 0 {
            let mut i = 0u32;
            loop {
                let desc = entry
                    .wrapping_add(MB_BLOCKS)
                    .wrapping_add(i.wrapping_mul(BLK_DESC_STRIDE));
                let fa = rd32(c, entry.wrapping_add(MB_FA).wrapping_add(i.wrapping_mul(4)));
                let _ = call_full(c, fa, [sx(desc), 0, 0, 0, 0, 0, 0, 0])?;
                let fb_desc = desc.wrapping_add(4 * BLK_DESC_STRIDE);
                let fb = rd32(c, entry.wrapping_add(MB_FB).wrapping_add(i.wrapping_mul(4)));
                let _ = call_full(c, fb, [sx(fb_desc), 0, 0, 0, 0, 0, 0, 0])?;
                i = i.wrapping_add(1);
                let next = sx(i) as i64;
                let count = c.lw(count_addr) as i64;
                if next < count {
                    if event_due(c) {
                        deliver_event_here(c, COUNT_LOOP_HEAD);
                    }
                } else {
                    break;
                }
            }
        }
    }

    let f130_addr = entry.wrapping_add(MB_F130);
    let f13c_addr = entry.wrapping_add(MB_F13C);
    if c.lw(f130_addr) != 0 && c.lw(f13c_addr) != 0 {
        let _ = call_full(c, LIBMPEG_ERROR, [m_full, sx(ERROR_MSG), 0, 0, 0, 0, 0, 0])?;
    }

    let dst_addr = entry.wrapping_add(MB_DST);
    if c.lw(f130_addr) != 0 {
        let dst = rd32(c, dst_addr);
        let src = rd32(c, entry.wrapping_add(MB_SRC));
        store_clamped(c, dst, src);
        Ok(sx(dst_addr))
    } else if c.lw(f13c_addr) == 0 {
        let pred = rd32(c, m.wrapping_add(MB_PREDICTION));
        let dst = rd32(c, dst_addr);
        let residual = rd32(c, entry.wrapping_add(MB_SRC));
        Ok(add_residual(c, dst, pred, residual))
    } else {
        let pred = rd32(c, m.wrapping_add(MB_PREDICTION));
        let dst = rd32(c, dst_addr);
        store_clamped(c, dst, pred);
        Ok(sx(dst_addr))
    }
}

/// The generated body's inlined `libmpeg_storeClamped`: 24 rounds of 16 halfword samples from
/// `src` clamped to 0..255 with the guest mask and packed to 16 bytes at `dst`.
fn store_clamped(c: &mut Cpu, dst: u32, src: u32) {
    let mask = c.bus.read128(CLAMP_MASK);
    let mut a0 = dst;
    let mut a1 = src;
    for round in 0..PIXEL_ROUNDS {
        let mut lo = c.bus.read128(a1);
        lo = pminh(lo, mask);
        let mut hi = c.bus.read128(a1.wrapping_add(0x10));
        lo = pmaxh(lo, 0);
        hi = pminh(hi, mask);
        a1 = a1.wrapping_add(0x20);
        hi = pmaxh(hi, 0);
        a0 = a0.wrapping_add(0x10);
        c.bus.write128(a0.wrapping_sub(0x10), ppacb(hi, lo));
        if round + 1 < PIXEL_ROUNDS && event_due(c) {
            deliver_event_here(c, STORE_LOOP_HEAD);
        }
    }
}

/// The generated body's inlined `libmpeg_addResidual`: 24 rounds of 16 halfword prediction +
/// residual samples (wrapping add) clamped to 0..255 and packed to 16 bytes at `dst`. Returns the
/// low 64 bits of the last residual quad, which the generated loop's `lq v0` leaves in `v0`.
fn add_residual(c: &mut Cpu, dst: u32, pred: u32, residual: u32) -> u64 {
    let mask = c.bus.read128(CLAMP_MASK);
    let mut a0 = dst;
    let mut a1 = pred;
    let mut a2 = residual;
    let mut v0 = 0u64;
    for round in 0..PIXEL_ROUNDS {
        let q8 = c.bus.read128(a1);
        let q13 = c.bus.read128(a2);
        a0 = a0.wrapping_add(0x10);
        let q9 = c.bus.read128(a1.wrapping_add(0x10));
        let mut s8 = paddh(q8, q13);
        let q2 = c.bus.read128(a2.wrapping_add(0x10));
        v0 = q2 as u64;
        s8 = pminh(s8, mask);
        let mut s9 = paddh(q9, q2);
        s8 = pmaxh(s8, 0);
        s9 = pminh(s9, mask);
        a1 = a1.wrapping_add(0x20);
        s9 = pmaxh(s9, 0);
        a2 = a2.wrapping_add(0x20);
        c.bus.write128(a0.wrapping_sub(0x10), ppacb(s9, s8));
        if round + 1 < PIXEL_ROUNDS && event_due(c) {
            deliver_event_here(c, RESIDUAL_LOOP_HEAD);
        }
    }
    v0
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_libmpeg_add_pred_and_store(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let m = arg64(c, 0);
    let blk = arg(c, 1);
    let r = libmpeg_add_pred_and_store(c, m, blk);
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[(
    0x0040_4b78,
    a_libmpeg_add_pred_and_store,
    "libmpeg_AddPredAndStore",
)];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_ee_rt::Cpu;
    use std::ptr::addr_of_mut;
    use std::sync::Once;

    /// This module's gate word and magic (`target/gate/native/n31/gates.tsv` row `seg_2fe810_6`).
    const GATE: u32 = DATA + 0x45f0;
    const MAGIC: u32 = 0x5e31_001d;

    /// Private fixture range: `DATA + 0x174_0000 .. DATA + 0x178_0000`.
    const FIX: u32 = DATA + 0x174_0000;
    const RESULT: u32 = FIX;
    const RESULT_PC: u32 = FIX + 8;
    const CFG: u32 = FIX + 0x10;
    const CFG_COUNT: u32 = 0;
    const CFG_UNWIND_AT: u32 = 4;
    const CFG_RET: u32 = 8;
    const M: u32 = FIX + 0x1000;
    const M_WORDS: u32 = 0x900 / 4;
    const BUF_DST: u32 = FIX + 0x3000;
    const BUF_PRED: u32 = FIX + 0x4000;
    const BUF_SRC: u32 = FIX + 0x5000;
    const BUF_HALFWORDS: u32 = 0x300 / 2;

    const ENTRY: u32 = 0x0040_4b78;

    /// Edge halfwords for the pixel buffers: signed-negative, wrapping, 0..255 and above.
    const EDGE: [u16; 16] = [
        0x0000, 0x0001, 0x007f, 0x00fe, 0x00ff, 0x0100, 0x7fff, 0x8000, 0x8001, 0xff00, 0xffff,
        0x1234, 0xabcd, 0x0002, 0x00fd, 0x0101,
    ];
    const PRED_PREFIX: [u16; 8] = [
        0x7fff, 0x8000, 0xffff, 0x00ff, 0x0000, 0x0001, 0x00fe, 0xff00,
    ];
    const SRC_PREFIX: [u16; 8] = [
        0x0001, 0x0001, 0x0001, 0x0001, 0x0000, 0x00ff, 0x00ff, 0x00ff,
    ];

    fn full64(r: &mut Rng) -> u64 {
        ((r.next_u32() as u64) << 32) | r.next_u32() as u64
    }

    fn high_bits(r: &mut Rng, seed: u32) -> u64 {
        match seed % 4 {
            0 => 0,
            1 => 0xdead_beef_0000_0000,
            2 => 0xffff_ffff_0000_0000,
            _ => full64(r) & 0xffff_ffff_0000_0000,
        }
    }

    fn put_edges(c: &mut Cpu, r: &mut Rng, addr: u32, salt: u32, prefix: &[u16]) {
        for i in 0..BUF_HALFWORDS {
            let h = match prefix.get(i as usize) {
                Some(&h) => h,
                None if (i + salt) % 7 == 0 => r.next_u32() as u16,
                None => EDGE[((i.wrapping_mul(5).wrapping_add(salt)) as usize) % EDGE.len()],
            };
            c.bus.write16(addr.wrapping_add(i.wrapping_mul(2)), h);
        }
    }

    fn fake_error(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_error),
                ssx3_ee::s15::f_004034a8__generated,
            );
        }
        let n = c.bus.read32(CFG + CFG_COUNT).wrapping_add(1);
        c.bus.write32(CFG + CFG_COUNT, n);
        c.g[V0][0] = c.bus.read64(CFG + CFG_RET);
        let at = c.bus.read32(CFG + CFG_UNWIND_AT);
        if at != 0 && n == at {
            c.pc = 0xdead_0000;
        } else {
            c.pc = c.g[RA][0] as u32;
        }
    }

    fn install_fakes() {
        static ONCE: Once = Once::new();
        ONCE.call_once(|| {
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_004034A8),
                fake_error,
                prev_cell(fake_error),
            );
        });
    }

    fn prepare(c: &mut Cpu, seed: u32) -> Rng {
        let mut r = fakes::machine(c, seed, MAGIC as u64 ^ ENTRY as u64, 0);
        c.pc = ENTRY;
        c.g[RA][0] = sx(0x0012_3450u32.wrapping_add(4 * seed));
        c.bus.write32(GATE, MAGIC);
        c.bus.write64(RESULT, 0);
        c.bus.write64(RESULT_PC, 0);
        c.bus.write32(CFG + CFG_COUNT, 0);
        c.bus.write64(CFG + CFG_RET, full64(&mut r));

        // D_00405B30: the eight 0x00FF halfwords the generated loops load with `lq`.
        let mut mask = 0u128;
        for i in 0..8u32 {
            mask |= 0x00ffu128 << (16 * i);
        }
        c.bus.write128(CLAMP_MASK, mask);

        let combo = seed % 24;
        let cycle = seed / 24;
        let flags = combo % 4;
        let loop_class = combo / 4;
        let f130 = (flags & 1) != 0;
        let f13c = (flags & 2) != 0;
        let (enable, count) = match loop_class {
            0 => (false, 2u32),
            1 => (true, 0u32),
            2 => (
                true,
                if cycle % 2 == 0 {
                    0xffff_ffff
                } else {
                    0x8000_0000
                },
            ),
            3 => (true, 1),
            4 => (true, 2),
            _ => (true, 3),
        };
        let table_calls = match loop_class {
            3 => 2u32,
            4 => 4,
            5 => 6,
            _ => 0,
        };
        let total_calls = table_calls + u32::from(f130 && f13c);
        let unwind_at = match cycle {
            0 | 4 => 0,
            1 | 5 => u32::from(total_calls > 0),
            2 => total_calls,
            _ => {
                if total_calls >= 2 {
                    2
                } else if total_calls == 1 {
                    1
                } else {
                    0
                }
            }
        };
        c.bus.write32(CFG + CFG_UNWIND_AT, unwind_at);

        fill(c, &mut r, M, M_WORDS);
        put_edges(c, &mut r, BUF_DST, seed, &[]);
        put_edges(c, &mut r, BUF_PRED, seed.wrapping_add(3), &PRED_PREFIX);
        put_edges(c, &mut r, BUF_SRC, seed.wrapping_add(7), &SRC_PREFIX);

        let n = cycle % 2;
        let (dst_ptr, pred_ptr, src_ptr) = match (cycle / 2) % 3 {
            0 => (BUF_DST, BUF_PRED, BUF_SRC),
            1 => (BUF_PRED, BUF_PRED, BUF_SRC),
            _ => (BUF_SRC, BUF_PRED, BUF_SRC),
        };
        let entry = M
            .wrapping_add(MB_RECORD_BASE)
            .wrapping_add(n.wrapping_mul(MB_ENTRY_STRIDE));
        let nonzero = match cycle % 3 {
            0 => 1,
            1 => 0x8000_0000,
            _ => 0xffff_ffff,
        };
        c.bus.write32(
            entry.wrapping_add(MB_ENABLE),
            if enable { nonzero } else { 0 },
        );
        c.bus.write32(entry.wrapping_add(MB_COUNT), count);
        c.bus
            .write32(entry.wrapping_add(MB_F130), if f130 { nonzero } else { 0 });
        c.bus
            .write32(entry.wrapping_add(MB_F13C), if f13c { nonzero } else { 0 });
        c.bus.write32(entry.wrapping_add(MB_DST), dst_ptr);
        c.bus.write32(entry.wrapping_add(MB_SRC), src_ptr);
        c.bus.write32(M.wrapping_add(MB_PREDICTION), pred_ptr);
        for i in 0..4u32 {
            c.bus
                .write32(entry.wrapping_add(MB_FA).wrapping_add(4 * i), LIBMPEG_ERROR);
            c.bus
                .write32(entry.wrapping_add(MB_FB).wrapping_add(4 * i), LIBMPEG_ERROR);
        }

        c.g[A0][0] = high_bits(&mut r, seed) | M as u64;
        c.g[A1][0] = high_bits(&mut r, seed / 3) | n as u64;
        c.g[A2][0] = full64(&mut r);
        c.g[A3][0] = full64(&mut r);
        r
    }

    fn old_libmpeg_add_pred_and_store(c: &mut Cpu) {
        ssx3_ee::s15::f_00404b78__generated(c);
        let v = c.g[V0][0];
        let pc = c.pc;
        c.bus.write64(RESULT, v);
        c.bus.write64(RESULT_PC, pc as u64);
    }

    fn new_libmpeg_add_pred_and_store(c: &mut Cpu) {
        a_libmpeg_add_pred_and_store(c);
        let v = c.g[V0][0];
        let pc = c.pc;
        c.bus.write64(RESULT, v);
        c.bus.write64(RESULT_PC, pc as u64);
    }

    // Branches reached (144 seeds = 24 flag/loop combos x 6 cycles):
    // - enable 0 vs nonzero, count 0 / negative (0xffffffff, 0x80000000) / 1 / 2 / 3;
    // - fa/fb table pairs for n = 0 and 1 (offset 0 / 0x140), high bits in incoming a0/a1;
    // - flags f130/f13C: all four combinations, with error call when both set;
    // - error/table call unwinding at first, middle and last call vs normal return;
    // - source clamp store loop with src = e[n].src and prediction = f81C, and residual loop
    //   with halfword wrapping sums; clamp edges (negative, >255, 0..255, wrap) in every round;
    // - dst aliasing pred and src (cycle 2..5) and both n records.
    // Not reached: the event back edges of the three loops (native code charges no cycles, so
    // the 60 Hz fixtures never reach next_event), and a table entry changing count/fn pointers
    // mid-loop (the fakes only return or unwind).
    #[test]
    fn libmpeg_add_pred_and_store_boundary() {
        install_fakes();
        fakes::boundary(
            old_libmpeg_add_pred_and_store,
            new_libmpeg_add_pred_and_store,
            144,
            &|c, seed| {
                let _ = prepare(c, seed);
            },
        );
    }
}
