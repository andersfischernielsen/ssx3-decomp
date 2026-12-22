//! `md5_3` (misc), native (`docs/plans/single-loop.md`, cluster n32, list
//! `list-n32-misc-md5-3`): `MD5_Update` (0x0031d3a8) and `MD5_Final` (0x0031d4d0).
//!
//! The MD5 context (`lo`, `hi`, `a..d` at `+0x00..+0x17`, 64-byte buffer at `+0x18`) and the
//! digest stay in guest RAM at their original layout, reached through the named offsets below.
//! Calls into code that is still register-level stay `gcall` calls by address (`memcpy`
//! 0x0041605c, `MD5_Transform` 0x0031c350, `MD5_Update` 0x0031d3a8), so the call logs match the
//! old bodies'. `MD5_Update` reproduces the old body's split between the first partial buffer
//! copy, the buffered-block transform, the full-block loop and the final tail copy, including
//! each arm's `v0` leftover. `MD5_Final` lowers the old 0x40-byte frame as a typed-owned scratch
//! frame, writes the eight count bytes at its `+0` slot and lends it read-only to the second
//! `MD5_Update` (same size and offset as the old frame).
//!
//! Floats: none. Not reproduced on purpose: cycle charges, guest stack frames and saved registers
//! (apart from the scratch frame above), stale argument registers for callees that ignore them,
//! noncanonical upper halves of the 32-bit `int nbytes` parameter (the ABI sign-extends it), and
//! event back-edge delivery timing (native code charges no cycles, so the 60 Hz boundary fixtures
//! never make an event due). Kernel services: none. No function is held out of `TYPED`.

use crate::abi::arg;
use crate::call::{gcall, Unwound};
use ssx3_ee_rt::cpu::reg::{RA, SP, V0};
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

/// `MD5_Update` (`0x0031d3a8`).
const MD5_UPDATE: u32 = 0x0031_d3a8;
/// `MD5_Transform` (`0x0031c350`).
const MD5_TRANSFORM: u32 = 0x0031_c350;
/// `memcpy` (`0x0041_605c`).
const MEMCPY: u32 = 0x0041_605c;
/// `md5_finish_pad` (`0x0048daf8`), the 64-byte padding block.
const MD5_FINISH_PAD: u32 = 0x0048_daf8;

// --- Guest data and layouts. -------------------------------------------------------------------

/// `MD5_CTX` fields: 64-bit bit count (`+0`, `+4`), state words (`+8..+0x17`), buffer at `+0x18`.
const MD5_CTX_LO: u32 = 0x00;
const MD5_CTX_HI: u32 = 0x04;
const MD5_CTX_STATE: u32 = 0x08;
const MD5_CTX_BUF: u32 = 0x18;

/// MD5 block size in bytes.
const MD5_BLOCK: i32 = 64;

/// `MD5_Final`'s old frame size (`data[8]` at `sp+0`).
const MD5_FINAL_FRAME: u32 = 0x40;

// --- Helpers. ----------------------------------------------------------------------------------

/// Run `f` in a scratch frame of `bytes` below `sp`; restored on normal completion (the old frame
/// stays lowered when a callee unwinds).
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

// --- MD5_Update (0x0031d3a8). ------------------------------------------------------------------

/// `void MD5_Update(MD5_CTX *ctx, const unsigned char *data, int nbytes)` (0x0031d3a8;
/// `md5_append`): add `nbytes` bytes to the MD5 context. Leaves the old body's `v0` on each arm
/// (the shifted count on the early return, `1` after a completed block loop, or the last
/// callee's result after a final `memcpy`).
pub fn md5_update(c: &mut Cpu, ctx: u32, data: u32, nbytes: i32) -> R<()> {
    let count0 = c.lw(ctx.wrapping_add(MD5_CTX_LO)) as u32;
    let offset = (count0 >> 3) & 0x3f;
    if nbytes <= 0 {
        c.g[V0][0] = sx(count0 >> 3);
        return Ok(());
    }

    let nbits = (nbytes as u32).wrapping_shl(3);
    let mut count1 = (c.lw(ctx.wrapping_add(MD5_CTX_HI)) as u32)
        .wrapping_add((((nbytes as u32) as i32) >> 29) as u32);
    let new_count0 = count0.wrapping_add(nbits);
    let carry = new_count0 < nbits;
    c.sw(ctx.wrapping_add(MD5_CTX_HI), u64::from(count1));
    c.sw(ctx.wrapping_add(MD5_CTX_LO), u64::from(new_count0));
    if carry {
        count1 = count1.wrapping_add(1);
        c.sw(ctx.wrapping_add(MD5_CTX_HI), u64::from(count1));
    }

    let buf = ctx.wrapping_add(MD5_CTX_BUF);
    let mut left: i32;
    let mut ptr: u32;
    if offset != 0 {
        let sum = offset.wrapping_add(nbytes as u32);
        let copy = if (sum as i32) < MD5_BLOCK + 1 {
            nbytes as u32
        } else {
            (MD5_BLOCK as u32).wrapping_sub(offset)
        };
        gcall(
            c,
            MEMCPY,
            [
                ctx.wrapping_add(offset).wrapping_add(MD5_CTX_BUF),
                data,
                copy,
            ],
        )?;
        if (offset.wrapping_add(copy) as i32) < MD5_BLOCK {
            return Ok(());
        }
        left = nbytes.wrapping_sub(copy as i32);
        ptr = data.wrapping_add(copy);
        gcall(c, MD5_TRANSFORM, [ctx, buf])?;
        c.g[V0][0] = (left < MD5_BLOCK) as u64;
        if left < MD5_BLOCK {
            if left == 0 {
                return Ok(());
            }
            gcall(c, MEMCPY, [buf, ptr, left as u32])?;
            return Ok(());
        }
    } else {
        left = nbytes;
        ptr = data;
        c.g[V0][0] = (left < MD5_BLOCK) as u64;
        if left < MD5_BLOCK {
            gcall(c, MEMCPY, [buf, ptr, left as u32])?;
            return Ok(());
        }
    }

    while left >= MD5_BLOCK {
        gcall(c, MD5_TRANSFORM, [ctx, ptr])?;
        left = left.wrapping_sub(MD5_BLOCK);
        ptr = ptr.wrapping_add(MD5_BLOCK as u32);
        c.g[V0][0] = (left < MD5_BLOCK) as u64;
    }
    if left != 0 {
        gcall(c, MEMCPY, [buf, ptr, left as u32])?;
    }
    Ok(())
}

fn a_md5_update(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let ctx = arg(c, 0);
    let data = arg(c, 1);
    let nbytes = arg(c, 2) as i32;
    let r = md5_update(c, ctx, data, nbytes);
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

// --- MD5_Final (0x0031d4d0). -------------------------------------------------------------------

/// `void MD5_Final(MD5_CTX *ctx, unsigned char digest[16])` (0x0031d4d0; `md5_finish`): pad the
/// message with the 64-byte padding block, append the 8-byte little-endian bit count from a
/// scratch frame, then store the 16 state bytes into `digest`; leaves `v0 = 0`.
pub fn md5_final(c: &mut Cpu, ctx: u32, digest: u32) -> R<()> {
    with_stack(c, MD5_FINAL_FRAME, |c, frame| -> R<()> {
        let mut data = [0u8; 8];
        for i in 0..8usize {
            let word = c.lw(ctx.wrapping_add(4 * ((i >> 2) as u32))) as u32;
            data[i] = (word >> ((i & 3) * 8)) as u8;
        }
        for (i, &b) in data.iter().enumerate() {
            c.sb(frame.wrapping_add(i as u32), u64::from(b));
        }

        let count0 = c.lw(ctx.wrapping_add(MD5_CTX_LO)) as u32;
        let len = ((0x37u32.wrapping_sub(count0 >> 3)) & 0x3f).wrapping_add(1);
        gcall(c, MD5_UPDATE, [ctx, MD5_FINISH_PAD, len])?;
        gcall(c, MD5_UPDATE, [ctx, frame, 8])?;

        for i in 0..16u32 {
            let word = c.lw(ctx.wrapping_add(MD5_CTX_STATE + 4 * (i >> 2))) as u32;
            let byte = (word >> ((i & 3) * 8)) as u8;
            c.sb(digest.wrapping_add(i), u64::from(byte));
        }
        c.g[V0][0] = 0;
        Ok(())
    })
}

fn a_md5_final(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let ctx = arg(c, 0);
    let digest = arg(c, 1);
    let r = md5_final(c, ctx, digest);
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0031_d3a8, a_md5_update, "MD5_Update"),
    (0x0031_d4d0, a_md5_final, "MD5_Final"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{elf_image, fill, Rng, DATA};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};
    use std::ptr::addr_of_mut;
    use std::sync::Once;

    /// This module's gate word and magic (`target/gate/native/n32/gates.tsv` row `md5_3`).
    const GATE: u32 = DATA + 0x4ad0;
    const MAGIC: u32 = 0x5e32_003e;

    /// Private fixture range: `DATA + 0x174_0000 .. DATA + 0x178_0000`.
    const F: u32 = DATA + 0x174_0000;
    const RESULT: u32 = F;
    const RESULT_PC: u32 = F + 8;
    const CFG_UNWIND: u32 = F + 0x20;
    const CFG_CALLS: u32 = F + 0x24;
    const MODE: u32 = F + 0x28;
    const CTX: u32 = F + 0x1000;
    const DIGEST_BASE: u32 = F + 0x2000;
    const BUF: u32 = F + 0x8000;

    const ENTRY_UPDATE: u32 = 0x0031_d3a8;
    const ENTRY_FINAL: u32 = 0x0031_d4d0;

    fn record(c: &mut Cpu) {
        let v = c.g[V0][0];
        let pc = c.pc as u64;
        c.bus.write64(RESULT, v);
        c.bus.write64(RESULT_PC, pc);
    }

    fn old_update(c: &mut Cpu) {
        ssx3_ee::s10::f_0031d3a8__generated(c);
        record(c);
    }

    fn new_update(c: &mut Cpu) {
        a_md5_update(c);
        record(c);
    }

    fn old_final(c: &mut Cpu) {
        ssx3_ee::s10::f_0031d4d0__generated(c);
        record(c);
    }

    fn new_final(c: &mut Cpu) {
        a_md5_final(c);
        record(c);
    }

    /// Count the gated callee call and unwind at the configured call index.
    fn try_unwind(c: &mut Cpu, mode: u32) -> bool {
        if c.bus.read32(GATE) != MAGIC || c.bus.read32(MODE) != mode {
            return false;
        }
        let n = c.bus.read32(CFG_CALLS).wrapping_add(1);
        c.bus.write32(CFG_CALLS, n);
        if n == c.bus.read32(CFG_UNWIND) {
            c.g[V0][0] = 0xbad0_0000u64 | u64::from(n);
            c.pc = 0xdead_0000 | (n << 4);
            true
        } else {
            false
        }
    }

    fn fake_memcpy(c: &mut Cpu) {
        if try_unwind(c, 1) {
            return;
        }
        fall_back(
            c,
            prev_cell(fake_memcpy),
            ssx3_ee::s15::f_0041605c__generated,
        );
    }

    fn fake_transform(c: &mut Cpu) {
        if try_unwind(c, 1) {
            return;
        }
        fall_back(
            c,
            prev_cell(fake_transform),
            ssx3_ee::s10::f_0031c350__generated,
        );
    }

    fn fake_update(c: &mut Cpu) {
        if try_unwind(c, 2) {
            return;
        }
        fall_back(
            c,
            prev_cell(fake_update),
            ssx3_ee::s10::f_0031d3a8__generated,
        );
    }

    fn arm(c: &mut Cpu) {
        static ONCE: Once = Once::new();
        ONCE.call_once(|| {
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_0041605C),
                fake_memcpy,
                prev_cell(fake_memcpy),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_0031C350),
                fake_transform,
                prev_cell(fake_transform),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_0031D3A8),
                fake_update,
                prev_cell(fake_update),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32, mode: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write64(RESULT, 0);
        c.bus.write64(RESULT_PC, 0);
        c.bus.write32(CFG_UNWIND, 0);
        c.bus.write32(CFG_CALLS, 0);
        c.bus.write32(MODE, mode);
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

    /// Branches reached: `nbytes <= 0` (0, -1, -5); positive count update without and with the
    /// 32-bit count carry; `offset == 0` with `nbytes < 64` (tail copy only), `== 64`, `65`,
    /// `128`, `129` and `200` (one and two full-block loops, with and without a tail); non-zero
    /// offset with `offset + nbytes < 64` (partial copy early return), `== 64` (full buffer,
    /// `copy = nbytes`, `left = 0`) and `> 64` (copy `= 64 - offset`, buffered transform with
    /// `left` 0, 1..63, 64 and >64, one and two loop iterations, tail or no tail); every `v0`
    /// arm (shifted count, `1`, and the last `memcpy` result). Seeds with pattern 22 (`offset 33`,
    /// `nbytes 160`) make five calls (buffered memcpy, buffered transform, two loop transforms,
    /// tail memcpy), and its `cycle % 6` seeds unwind at each call index 1..5 in turn, so every
    /// call site's `Unwound` path is exercised. Not reached: the `nbytes >> 29` term for
    /// `nbytes >= 2^29` (would require a huge copy/transform loop), `offset + nbytes` overflow,
    /// and event back-edge delivery.
    #[test]
    fn md5_update_boundary() {
        fakes::boundary(old_update, new_update, 192, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_UPDATE, 1);
            let pattern = seed % 24;
            let cycle = seed / 24;
            let (offset, nbytes, carry) = match pattern {
                0 => (0u32, 0i32, false),
                1 => (0, -1, false),
                2 => (7, -5, false),
                3 => (0, 1, false),
                4 => (0, 63, false),
                5 => (0, 64, false),
                6 => (0, 65, false),
                7 => (0, 128, false),
                8 => (0, 129, false),
                9 => (0, 200, false),
                10 => (1, 1, false),
                11 => (1, 62, false),
                12 => (1, 63, false),
                13 => (1, 64, false),
                14 => (1, 127, false),
                15 => (1, 128, false),
                16 => (63, 1, false),
                17 => (63, 2, false),
                18 => (63, 64, false),
                19 => (63, 65, false),
                20 => (10, 100, false),
                21 => (55, 60, false),
                22 => (33, 160, false),
                _ => (63, 1, true),
            };
            let count0 = if carry {
                0xffff_fff8u32 | (r.next_u32() & 7)
            } else {
                (r.next_u32() & 0x7fff_f000) | (offset << 3) | (r.next_u32() & 7)
            };
            let count1 = r.next_u32();
            fill(c, &mut r, CTX, 0x100 / 4);
            c.bus.write32(CTX, count0);
            c.bus.write32(CTX.wrapping_add(MD5_CTX_HI), count1);
            fill(c, &mut r, BUF, 0x400 / 4);
            let data = BUF + (seed % 4);
            c.bus.write32(
                CFG_UNWIND,
                match cycle % 6 {
                    1 => 1,
                    2 => 2,
                    3 => 3,
                    4 => 4,
                    5 => 5,
                    _ => 0,
                },
            );
            c.g[A0][0] = high(&mut r, seed) | CTX as u64;
            c.g[A1][0] = high(&mut r, seed / 2 + 1) | data as u64;
            c.g[A2][0] = sx(nbytes as u32);
            c.g[A3][0] = full(&mut r);
        });
    }

    /// Branches reached: context bit indices 0, 1, 7, 10, 50, 55, 56, 60 and 63, giving padding
    /// lengths 56..1 / 64..57; the first `MD5_Update` takes both the partial-copy early-return
    /// arm (`index <= 55`) and the full-buffer transform with a 56-byte tail (`index > 55`), and
    /// the second takes the buffered-block transform with `left = 0`; the digest pointer covers
    /// aligned and unaligned slots and aliases the state at `ctx + 8`; the fake `MD5_Update`
    /// unwinds at call 1 and call 2 on selected seeds. Not reached: the first/second update's
    /// full-block loop (`left >= 64`) and event back-edge delivery. High lanes of `ctx`/`digest`
    /// are varied (ignored by the 32-bit body and compared low-word where forwarded).
    #[test]
    fn md5_final_boundary() {
        fakes::boundary(old_final, new_final, 96, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_FINAL, 2);
            elf_image(c);
            const IDX: [u32; 9] = [0, 1, 7, 10, 50, 55, 56, 60, 63];
            let idx = IDX[(seed % 9) as usize];
            let count0 = (r.next_u32() & 0x7fff_f000) | (idx << 3) | (r.next_u32() & 7);
            let count1 = r.next_u32();
            fill(c, &mut r, CTX, 0x100 / 4);
            c.bus.write32(CTX, count0);
            c.bus.write32(CTX.wrapping_add(MD5_CTX_HI), count1);
            fill(c, &mut r, DIGEST_BASE, 0x100 / 4);
            let digest = if seed % 8 == 7 {
                CTX.wrapping_add(MD5_CTX_STATE)
            } else {
                DIGEST_BASE + (seed % 16)
            };
            c.bus.write32(
                CFG_UNWIND,
                match (seed / 9) % 4 {
                    2 => 1,
                    3 => 2,
                    _ => 0,
                },
            );
            c.g[A0][0] = high(&mut r, seed) | CTX as u64;
            c.g[A1][0] = high(&mut r, seed / 2 + 1) | digest as u64;
            c.g[A2][0] = full(&mut r);
            c.g[A3][0] = full(&mut r);
        });
    }
}
