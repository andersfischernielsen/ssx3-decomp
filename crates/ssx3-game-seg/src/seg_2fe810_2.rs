//! `seg_2fe810_2` (seg, `seg/seg_2FE810`), native (`docs/plans/single-loop.md`, cluster n31,
//! list `list-n31-seg-seg_2fe810-2`): libmpeg's callback dispatch, no-data callback wrapper and
//! pool helpers (`WorkAreaInit`, `WorkAreaMark`, `WorkAreaRestore`, `WorkAreaAlloc`).
//!
//! The MPEG handle, the decoder system block and the work-area pool stay in guest RAM at their
//! real layouts, reached through the named offsets below. Calls into code that is still
//! register-level (including the same-unit `libmpeg_DispatchCallback` and `libmpeg_Error`) stay
//! whole-lane calls by address (`call_full`: `a0`..`a3`, `t0`..`t3`, whole 64-bit `v0`), so the
//! call logs match the generated bodies'. `CallbackNodata`'s one-word callback record is a
//! scratch buffer lent to `libmpeg_DispatchCallback` for that single call (old frame size
//! `0x30`).
//!
//! Held out of `TYPED` with its old body in place:
//! - `__kernel_rem_pio2f` (0x0040ec58): its generated/old frame arrays `iq[20]` (`frame+0x00`),
//!   `f[20]` (`frame+0x50`), `fq[20]` (`frame+0xa0`) and `q[20]` (`frame+0xf0`) alias each other
//!   and the words below the frame (`frame-0x0c..frame-0x04`), and the old body reads those
//!   uninitialised words whenever `init_jk[prec] <= 0` (e.g. the image's `init_jk[3] == 0`) or
//!   after `chop` drops `jz` below zero (`iq[jz]`, `iq[jz-1]`, `q[-1]`, `fq[-1]`), with the
//!   observable return/`y[]` depending on that private stack prefill. Exact frontier: the
//!   private frame's adjacent-array / below-frame reads on those paths (and the private frame
//!   at `frame+0x00..frame+0x13f`); converting it needs a stack-mirroring hack, not typed
//!   locals, so it stays held.
//!
//! Floats: none. Not reproduced on purpose: cycle charges, guest stack frames and saved
//! registers, stale argument registers for callees that ignore them, and the dead `v0`
//! leftovers of void functions (except where the old body returns a loaded word:
//! `WorkAreaMark`, `WorkAreaRestore`). Kernel services: none.

use crate::abi::{arg, arg64, ret};
use crate::call::{call_ptr, Unwound, JOB_RA};
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

/// `libmpeg_DispatchCallback` (0x00402c30).
const LIBMPEG_DISPATCH_CALLBACK: u32 = 0x0040_2c30;
/// `libmpeg_reportError` (0x004034a8).
const LIBMPEG_ERROR: u32 = 0x0040_34a8;

// --- Guest layouts, offsets and constants. -----------------------------------------------------

/// `Mpeg` handle: pointer to the decoder system block.
const MPEG_SYS: u32 = 0x40;

/// Callback table entry layout relative to the system block + `8 * index`:
/// the function pointer at `+0xc`, its argument at `+0x10`.
#[cfg(test)]
const CB_ENTRY_STRIDE: u32 = 8;
const CB_FN: u32 = 0x0c;
const CB_ARG: u32 = 0x10;

/// Work area / pool: `{base at +0, size at +4, cursor at +8, mark at +0xc}`.
const POOL_BASE: u32 = 0x00;
const POOL_SIZE: u32 = 0x04;
const POOL_CURSOR: u32 = 0x08;
const POOL_MARK: u32 = 0x0c;

/// The work-area-too-small message string (`str_work_area_size_is_too_small`).
const WORK_AREA_MSG: u32 = 0x0049_7c48;

/// Old frame size of `libmpeg_CallbackNodata` (record at `sp+0`, saved `ra` at `sp+0x20`).
const CALLBACK_NODATA_FRAME: u32 = 0x30;

// --- Helpers. ----------------------------------------------------------------------------------

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// Run `f` in a scratch frame of `bytes` bytes below `sp`; restore `sp` on normal return (an
/// unwinding callee leaves the frame open, as the old body's early `return` does).
fn with_stack<T>(c: &mut Cpu, bytes: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let saved = c.g[SP][0];
    let base = (saved as u32).wrapping_sub(bytes);
    c.g[SP][0] = sx(base);
    let r = f(c, base)?;
    c.g[SP][0] = saved;
    Ok(r)
}

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

// --- libmpeg_DispatchCallback (0x00402c30). ---------------------------------------------------

/// `int libmpeg_DispatchCallback(Mpeg* mpeg, int* cbData)` (0x402c30): looks up the decoder
/// system block at `mpeg+0x40`, indexes `sys + 8 * cbData[0]`, and calls the entry's function
/// (`+0xc`) with `(mpeg, cbData, entry.arg)` (`+0x10`); returns its whole 64-bit `v0`, or 0
/// when there is no mpeg, no system block or no callback.
pub fn libmpeg_dispatch_callback(c: &mut Cpu, mpeg_full: u64, cb_data_full: u64) -> R<u64> {
    let mut result = 0u64;
    if mpeg_full != 0 {
        let sys_word = c.lw((mpeg_full as u32).wrapping_add(MPEG_SYS));
        if sys_word != 0 {
            let index = c.lw(cb_data_full as u32) as u32;
            let slot = (sys_word as u32).wrapping_add(index.wrapping_shl(3));
            let fn_word = c.lw(slot.wrapping_add(CB_FN));
            if fn_word != 0 {
                let cb_arg = c.lw(slot.wrapping_add(CB_ARG));
                result = call_full(
                    c,
                    fn_word as u32,
                    [mpeg_full, cb_data_full, cb_arg, 0, 0, 0, 0, 0],
                )?;
            }
        }
    }
    Ok(result)
}

fn a_libmpeg_dispatch_callback(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let mpeg = arg64(c, 0);
    let cb_data = arg64(c, 1);
    let r = libmpeg_dispatch_callback(c, mpeg, cb_data);
    done_u64(c, ra, r);
}

// --- libmpeg_CallbackNodata (0x00402c80). -----------------------------------------------------

/// `int libmpeg_CallbackNodata(Mpeg* mpeg)` (0x402c80): raises callback event 1 through a
/// one-word stack record and returns 1.
pub fn libmpeg_callback_nodata(c: &mut Cpu, mpeg_full: u64) -> R<u64> {
    with_stack(c, CALLBACK_NODATA_FRAME, |c, base| {
        c.sw(base, 1);
        let record = c.g[SP][0];
        let _ = call_full(
            c,
            LIBMPEG_DISPATCH_CALLBACK,
            [mpeg_full, record, 0, 0, 0, 0, 0, 0],
        )?;
        Ok(1u64)
    })
}

fn a_libmpeg_callback_nodata(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let mpeg = arg64(c, 0);
    let r = libmpeg_callback_nodata(c, mpeg);
    done_u64(c, ra, r);
}

// --- libmpeg_WorkAreaInit (0x00402d50). -------------------------------------------------------

/// `void libmpeg_WorkAreaInit(Pool* pool, u32 base, u32 size)` (0x402d50): stores the pool's
/// base, size, cursor and mark; both cursor and mark start at `base`.
pub fn libmpeg_work_area_init(c: &mut Cpu, pool: u32, base: u32, size: u32) {
    c.sw(pool.wrapping_add(POOL_MARK), base as u64);
    c.sw(pool.wrapping_add(POOL_SIZE), size as u64);
    c.sw(pool.wrapping_add(POOL_BASE), base as u64);
    c.sw(pool.wrapping_add(POOL_CURSOR), base as u64);
}

fn a_libmpeg_work_area_init(c: &mut Cpu) {
    let pool = arg(c, 0);
    let base = arg(c, 1);
    let size = arg(c, 2);
    libmpeg_work_area_init(c, pool, base, size);
    ret(c);
}

// --- libmpeg_WorkAreaMark (0x00402d68). -------------------------------------------------------

/// `int libmpeg_WorkAreaMark(Pool* pool)` (0x402d68): copies the cursor (`+8`) to the mark
/// (`+0xc`) and returns the loaded word (sign-extended, as the `lw` result).
pub fn libmpeg_work_area_mark(c: &mut Cpu, pool: u32) -> u64 {
    let cursor = c.lw(pool.wrapping_add(POOL_CURSOR));
    c.sw(pool.wrapping_add(POOL_MARK), cursor);
    cursor
}

fn a_libmpeg_work_area_mark(c: &mut Cpu) {
    let pool = arg(c, 0);
    let v = libmpeg_work_area_mark(c, pool);
    c.g[V0][0] = v;
    ret(c);
}

// --- libmpeg_WorkAreaRestore (0x00402d78). ----------------------------------------------------

/// `int libmpeg_WorkAreaRestore(Pool* pool)` (0x402d78): rewinds the cursor (`+8`) to the mark
/// (`+0xc`) and returns the loaded word (sign-extended, as the `lw` result).
pub fn libmpeg_work_area_restore(c: &mut Cpu, pool: u32) -> u64 {
    let mark = c.lw(pool.wrapping_add(POOL_MARK));
    c.sw(pool.wrapping_add(POOL_CURSOR), mark);
    mark
}

fn a_libmpeg_work_area_restore(c: &mut Cpu) {
    let pool = arg(c, 0);
    let v = libmpeg_work_area_restore(c, pool);
    c.g[V0][0] = v;
    ret(c);
}

// --- libmpeg_WorkAreaAlloc (0x00402d88). ------------------------------------------------------

/// `void* libmpeg_WorkAreaAlloc(Mpeg* dec, Pool* pool, u32 size, u32 align)` (0x402d88): bump
/// allocates `size` bytes at the next `align` boundary from the pool's cursor, checks the block
/// against `base + size` exactly as the old signed-extended words compare, advances the cursor
/// on success, and on overflow reports `WORK_AREA_MSG` through `libmpeg_Error` and returns 0.
pub fn libmpeg_work_area_alloc(
    c: &mut Cpu,
    dec_full: u64,
    pool: u32,
    size: u32,
    align: u32,
) -> R<u64> {
    let cursor = c.lw(pool.wrapping_add(POOL_CURSOR)) as u32;
    let pool_size = c.lw(pool.wrapping_add(POOL_SIZE)) as u32;
    let base = c.lw(pool.wrapping_add(POOL_BASE)) as u32;
    let aligned_minus_one = cursor.wrapping_add(align).wrapping_sub(1);
    let quotient = if align == 0 {
        u32::MAX
    } else {
        aligned_minus_one / align
    };
    let block_start = quotient.wrapping_mul(align);
    let pool_end = base.wrapping_add(pool_size);
    let block_end = block_start.wrapping_add(size);
    if sx(pool_end) < sx(block_end) {
        call_full(
            c,
            LIBMPEG_ERROR,
            [dec_full, sx(WORK_AREA_MSG), 0, 0, 0, 0, 0, 0],
        )?;
        Ok(0)
    } else {
        c.sw(pool.wrapping_add(POOL_CURSOR), block_end as u64);
        Ok(sx(block_start))
    }
}

fn a_libmpeg_work_area_alloc(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let dec = arg64(c, 0);
    let pool = arg(c, 1);
    let size = arg(c, 2);
    let align = arg(c, 3);
    let r = libmpeg_work_area_alloc(c, dec, pool, size, align);
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0040_2c30,
        a_libmpeg_dispatch_callback,
        "libmpeg_DispatchCallback",
    ),
    (
        0x0040_2c80,
        a_libmpeg_callback_nodata,
        "libmpeg_CallbackNodata",
    ),
    (
        0x0040_2d50,
        a_libmpeg_work_area_init,
        "libmpeg_WorkAreaInit",
    ),
    (
        0x0040_2d68,
        a_libmpeg_work_area_mark,
        "libmpeg_WorkAreaMark",
    ),
    (
        0x0040_2d78,
        a_libmpeg_work_area_restore,
        "libmpeg_WorkAreaRestore",
    ),
    (
        0x0040_2d88,
        a_libmpeg_work_area_alloc,
        "libmpeg_WorkAreaAlloc",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{Rng, DATA};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, V0};
    use ssx3_ee_rt::cpu::sx;
    use std::ptr::addr_of_mut;
    use std::sync::Once;

    /// This module's gate word and magic (`target/gate/native/n31/gates.tsv` row `seg_2fe810_2`).
    const GATE: u32 = DATA + 0x45b0;
    const MAGIC: u32 = 0x5e31_0019;

    /// Private fixture range: `DATA + 0x174_0000 .. DATA + 0x178_0000`.
    const F: u32 = DATA + 0x174_0000;
    const RESULT: u32 = F;
    const RESULT_PC: u32 = F + 8;
    const CFG: u32 = F + 0x20;
    const CFG_ERROR_RET: u32 = CFG;
    const CFG_DISPATCH_RET: u32 = CFG + 0x08;
    const CFG_UNWIND: u32 = CFG + 0x10;
    const CFG_JOURNAL_A2: u32 = CFG + 0x14;
    const JOURNAL: u32 = F + 0x40;
    const JOURNAL_CB: u32 = F + 0x60;
    const AREA: u32 = F + 0x100;
    const MPEG: u32 = F + 0x200;
    const SYS: u32 = F + 0x300;
    const CB: u32 = F + 0x400;
    const POOL: u32 = F + 0x500;
    const DEC: u32 = F + 0x600;

    const ENTRY_DISPATCH: u32 = 0x0040_2c30;
    const ENTRY_CALLBACK_NODATA: u32 = 0x0040_2c80;
    const ENTRY_INIT: u32 = 0x0040_2d50;
    const ENTRY_MARK: u32 = 0x0040_2d68;
    const ENTRY_RESTORE: u32 = 0x0040_2d78;
    const ENTRY_ALLOC: u32 = 0x0040_2d88;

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

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0012_3450u32.wrapping_add(4 * seed));
        c.bus.write64(RESULT, 0);
        c.bus.write64(RESULT_PC, 0);
        c.bus.write64(CFG_ERROR_RET, 0);
        c.bus.write64(CFG_DISPATCH_RET, 0);
        c.bus.write32(CFG_UNWIND, 0);
        c.bus.write32(CFG_JOURNAL_A2, 0);
        c.bus.write64(JOURNAL, 0);
        c.bus.write64(JOURNAL + 8, 0);
        c.bus.write64(JOURNAL_CB, 0);
        c.bus.write64(JOURNAL_CB + 8, 0);
        c.bus.write64(JOURNAL_CB + 16, 0);
        c.bus.write32(GATE, MAGIC);
        r
    }

    macro_rules! pair64 {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                let v = c.g[V0][0];
                let pc = c.pc;
                c.bus.write64(RESULT, v);
                c.bus.write64(RESULT_PC, pc as u64);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
                let v = c.g[V0][0];
                let pc = c.pc;
                c.bus.write64(RESULT, v);
                c.bus.write64(RESULT_PC, pc as u64);
            }
        };
    }

    // --- Gated fake callees. -------------------------------------------------------------------

    fn fake_error(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_error),
                ssx3_ee::s15::f_004034a8__generated,
            );
        }
        c.bus.write64(JOURNAL, c.g[A0][0]);
        c.bus.write64(JOURNAL + 8, c.g[A1][0]);
        if c.bus.read32(CFG_JOURNAL_A2) != 0 {
            c.bus.write64(JOURNAL_CB + 16, c.g[A2][0]);
        }
        c.g[V0][0] = c.bus.read64(CFG_ERROR_RET);
        if c.bus.read32(CFG_UNWIND) != 0 {
            c.pc = 0xdead_0000;
        } else {
            c.pc = c.g[RA][0] as u32;
        }
    }

    fn fake_dispatch(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_dispatch),
                ssx3_ee::s15::f_00402c30__generated,
            );
        }
        let record = c.g[A1][0] as u32;
        let record_val = c.bus.read32(record);
        c.bus.write32(JOURNAL_CB, record_val);
        c.bus.write64(JOURNAL_CB + 8, c.g[A0][0]);
        c.bus.write64(JOURNAL_CB + 16, c.g[A1][0]);
        c.g[V0][0] = c.bus.read64(CFG_DISPATCH_RET);
        if c.bus.read32(CFG_UNWIND) != 0 {
            c.pc = 0xdead_0000;
        } else {
            c.pc = c.g[RA][0] as u32;
        }
    }

    fn install_fakes() {
        static ONCE: Once = Once::new();
        ONCE.call_once(|| {
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_00402C30),
                fake_dispatch,
                prev_cell(fake_dispatch),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_004034A8),
                fake_error,
                prev_cell(fake_error),
            );
        });
    }

    // --- libmpeg_DispatchCallback. -------------------------------------------------------------
    // Branches reached: mpeg null (whole-register zero) / nonzero (low pointer plus high bits);
    // system pointer at mpeg+0x40 zero / nonzero; callback index 0..3 and its high bits wrapping
    // out of `index << 3`; entry function zero (skip) / nonzero; callback target either a
    // synthesized missing function (fake miss answer) or the gated libmpeg_Error fake (whole
    // 64-bit return and argument journal); callback entry argument sign-extended; callback
    // unwinding (seed % 11 == 0) and normal return; whole `v0` returned. Not reached: a real
    // callback body (all callback targets are fakes).

    pair64!(
        old_dispatch_callback,
        new_dispatch_callback,
        ssx3_ee::s15::f_00402c30__generated,
        a_libmpeg_dispatch_callback
    );

    #[test]
    fn libmpeg_dispatch_callback_boundary() {
        install_fakes();
        fakes::boundary(
            old_dispatch_callback,
            new_dispatch_callback,
            96,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_DISPATCH);
                let cb_ret = match seed % 5 {
                    0 => 0,
                    1 => 0x8000_0000_0000_0001,
                    2 => u64::MAX,
                    _ => full64(&mut r),
                };
                c.bus.write64(CFG_ERROR_RET, cb_ret);
                c.bus.write32(CFG_JOURNAL_A2, 1);
                c.bus.write32(CFG_UNWIND, (seed % 11 == 0) as u32);
                // System block and callback entries.
                let sys_word = if seed % 7 == 0 { 0 } else { SYS };
                for j in 0..6u32 {
                    let fn_word = match (seed / 6 + j) % 5 {
                        0 => 0,
                        1 | 2 => LIBMPEG_ERROR,
                        _ => fakes::FAKE,
                    };
                    let arg_word = match (seed + j) % 6 {
                        0 => 0,
                        1 => 0x8000_0000,
                        2 => 0xffff_ffff,
                        3 => 0x7fff_ffff,
                        _ => r.next_u32(),
                    };
                    c.bus.write32(
                        SYS.wrapping_add(CB_ENTRY_STRIDE.wrapping_mul(j))
                            .wrapping_add(CB_FN),
                        fn_word,
                    );
                    c.bus.write32(
                        SYS.wrapping_add(CB_ENTRY_STRIDE.wrapping_mul(j))
                            .wrapping_add(CB_ARG),
                        arg_word,
                    );
                }
                let low_idx = (seed / 2) % 4;
                let index = if seed % 9 == 0 {
                    0x2000_0000 | low_idx
                } else {
                    low_idx
                };
                c.bus.write32(CB, index);
                let mpeg_full = if seed % 8 == 0 {
                    0
                } else {
                    high_bits(&mut r, seed) | MPEG as u64
                };
                c.bus.write32(MPEG.wrapping_add(MPEG_SYS), sys_word);
                let cb_full = high_bits(&mut r, seed / 3) | CB as u64;
                c.g[A0][0] = mpeg_full;
                c.g[A1][0] = cb_full;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
        );
    }

    // --- libmpeg_CallbackNodata. ---------------------------------------------------------------
    // Branch: dispatch callback called with (whole incoming a0, stack record pointer), record
    // word 1, returning 1; and the dispatch fake unwinding (seed % 6 == 0) leaving the early
    // return and the fake's whole `v0`. Incoming a1..a3 are not arguments of the callee.

    pair64!(
        old_callback_nodata,
        new_callback_nodata,
        ssx3_ee::s15::f_00402c80__generated,
        a_libmpeg_callback_nodata
    );

    #[test]
    fn libmpeg_callback_nodata_boundary() {
        install_fakes();
        fakes::boundary(old_callback_nodata, new_callback_nodata, 48, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_CALLBACK_NODATA);
            c.bus.write64(CFG_DISPATCH_RET, full64(&mut r));
            c.bus.write32(CFG_UNWIND, (seed % 6 == 0) as u32);
            let mpeg_full = match seed % 5 {
                0 => 0,
                1 => MPEG as u64,
                2 => 0xdead_beef_0000_0000u64 | MPEG as u64,
                3 => 0xffff_ffff_0000_0000u64 | MPEG as u64,
                _ => full64(&mut r),
            };
            c.g[A0][0] = mpeg_full;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- libmpeg_WorkAreaInit / Mark / Restore. ------------------------------------------------
    // Leaf (no calls; boundary_mapped with the kernel map and no skipped ranges). Init: pool
    // base/size/high argument bits, fixed and scattered pool addresses, v0 preserved. Mark and
    // Restore: cursor/mark random signed words, loaded word returned whole (sign-extended) and
    // stored low 32 bits at the sibling field.

    pair64!(
        old_work_area_init,
        new_work_area_init,
        ssx3_ee::s15::f_00402d50__generated,
        a_libmpeg_work_area_init
    );
    pair64!(
        old_work_area_mark,
        new_work_area_mark,
        ssx3_ee::s15::f_00402d68__generated,
        a_libmpeg_work_area_mark
    );
    pair64!(
        old_work_area_restore,
        new_work_area_restore,
        ssx3_ee::s15::f_00402d78__generated,
        a_libmpeg_work_area_restore
    );

    #[test]
    fn libmpeg_work_area_init_boundary() {
        fakes::boundary_mapped(
            old_work_area_init,
            new_work_area_init,
            24,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_INIT);
                let pool = AREA + 0x10 * (seed % 4);
                for i in 0..8u32 {
                    c.bus.write32(pool + 4 * i, r.next_u32());
                }
                let base = r.next_u32();
                let size = r.next_u32();
                c.g[A0][0] = high_bits(&mut r, seed) | pool as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | base as u64;
                c.g[A2][0] = high_bits(&mut r, seed / 3) | size as u64;
                c.g[A3][0] = r.next_u32() as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    #[test]
    fn libmpeg_work_area_mark_boundary() {
        fakes::boundary_mapped(
            old_work_area_mark,
            new_work_area_mark,
            24,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_MARK);
                let pool = AREA + 0x10 * (seed % 4);
                for i in 0..8u32 {
                    c.bus.write32(pool + 4 * i, r.next_u32());
                }
                let cursor = match seed % 4 {
                    0 => 0x8000_0000,
                    1 => 0x7fff_ffff,
                    2 => r.next_u32() & 0xffff_0000,
                    _ => r.next_u32(),
                };
                c.bus.write32(pool + POOL_CURSOR, cursor);
                c.g[A0][0] = high_bits(&mut r, seed) | pool as u64;
                c.g[A1][0] = r.next_u32() as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    #[test]
    fn libmpeg_work_area_restore_boundary() {
        fakes::boundary_mapped(
            old_work_area_restore,
            new_work_area_restore,
            24,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_RESTORE);
                let pool = AREA + 0x10 * (seed % 4);
                for i in 0..8u32 {
                    c.bus.write32(pool + 4 * i, r.next_u32());
                }
                let mark = match seed % 4 {
                    0 => 0x8000_0000,
                    1 => 0x7fff_ffff,
                    2 => r.next_u32() & 0xffff_0000,
                    _ => r.next_u32(),
                };
                c.bus.write32(pool + POOL_MARK, mark);
                c.g[A0][0] = high_bits(&mut r, seed) | pool as u64;
                c.g[A1][0] = r.next_u32() as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- libmpeg_WorkAreaAlloc. -----------------------------------------------------------------
    // Branches reached: align 0 (quotient all ones but product zero), align 1/2/4/8/16, block
    // fits vs overflows the pool end, wrapping 32-bit pool end/block end and the sign-extended
    // comparison shape (negative high-bit pool end); error call with dec/msg (normal return 0)
    // and the gated libmpeg_Error fake unwinding (seed % 11 == 0); success advances cursor and
    // returns whole sign-extended block start.

    pair64!(
        old_work_area_alloc,
        new_work_area_alloc,
        ssx3_ee::s15::f_00402d88__generated,
        a_libmpeg_work_area_alloc
    );

    #[test]
    fn libmpeg_work_area_alloc_boundary() {
        install_fakes();
        fakes::boundary(old_work_area_alloc, new_work_area_alloc, 96, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_ALLOC);
            c.bus.write64(CFG_ERROR_RET, full64(&mut r));
            c.bus.write32(CFG_JOURNAL_A2, 0);
            c.bus.write32(CFG_UNWIND, (seed % 11 == 0) as u32);
            let (base, size, cursor, align) = match seed % 12 {
                0 => (0, 0x100, 0x200, 0x10),
                1 => (0, 0x100, 0x200, 1),
                2 => (0x1000, 0x100, 0, 4),
                3 => (0x1000, 0x100, 0x200, 0x10),
                4 => (0x8000_0000, 0x100, 0x8000_0000, 1),
                5 => (0x8000_0000, 0x100, 0, 1),
                6 => (0x7fff_ff00, 0x200, 0x100, 0x10),
                7 => (0, 0xffff_ffff, 0, 1),
                8 => (0, 0x10, 0x100, 0x10),
                9 => (0x1000, 0x100, 0, 0),
                10 => (0x1000, 0x100, 0x23f, 0x40),
                _ => (
                    r.next_u32(),
                    r.next_u32() & 0x3ff,
                    r.next_u32() & 0x3ff,
                    1 << (r.next_u32() % 5),
                ),
            };
            c.bus.write32(POOL + POOL_BASE, base);
            c.bus.write32(POOL + POOL_SIZE, size);
            c.bus.write32(POOL + POOL_CURSOR, cursor);
            c.bus.write32(POOL + POOL_MARK, r.next_u32());
            let dec_full = match seed % 5 {
                0 => 0,
                1 => DEC as u64,
                2 => 0xdead_beef_0000_0000u64 | DEC as u64,
                3 => u64::MAX,
                _ => full64(&mut r),
            };
            c.g[A0][0] = dec_full;
            c.g[A1][0] = high_bits(&mut r, seed) | POOL as u64;
            c.g[A2][0] = ((r.next_u32() as u64) << 32) | size as u64;
            c.g[A3][0] = ((r.next_u32() as u64) << 32) | align as u64;
        });
    }
}
