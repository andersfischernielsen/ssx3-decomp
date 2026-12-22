//! `seg_2fe810_7` (seg), native (`docs/plans/single-loop.md`, cluster n31, list
//! `list-n31-seg-seg_2fe810-7`): the MPEG-1 IPU flag write, the bitstream-decoder wait, the
//! dual-prime vector derivation, macroblock address increment, slice driving and the skipped
//! macroblock setup from `src/seg/seg_2fe810.cpp`.
//!
//! The IPU/DMA registers are hardware and are read and written through the bus in the order the
//! old bodies used, with named register and `MpegDec` field offsets. Guest state stays in RAM at
//! its original layout. Calls into code that is still register-level stay whole-lane calls by
//! address (`call_full`: `a0`..`a3`, `t0`..`t3`, whole 64-bit `v0`), so the call logs match the
//! generated bodies' (same-unit calls included).
//!
//! Held out of `TYPED` under Rule 4 (private guest-stack scratch written by legacy callees and
//! read back by the caller across calls; the old register-level body stays in `ssx3-game`):
//!
//! - `libmpeg_DecodeSlice` (0x0040_6318): its `0xb0`-byte frame holds macroblock state passed by
//!   pointer to legacy callees and read back/passed on afterwards: `pmv[8]` at `frame+0x00`
//!   (read and passed to `libmpeg_SetupMacroblock`), `fieldSelect[4]` at `frame+0x20`,
//!   `dmVector[4]` at `frame+0x30`, `mbAddress` at `frame+0x40` and `mbIncrement` at
//!   `frame+0x44` (written by `_sliceA0` = `libmpeg_SliceHeader` 0x004061e8, re-read by the loop,
//!   passed to `libmpeg_SetupMacroblock` 0x00403e00 and updated by the caller), `mbType` at
//!   `frame+0x48`, `motionType` at `frame+0x4c` and `dctType` at `frame+0x50` (written by
//!   `libmpeg_DecodeMacroblock` 0x004065d0 or `libmpeg_SkippedMacroblock` 0x00406510 and read by
//!   `libmpeg_SetupMacroblock`). Frontier: the output words at `frame+0x00..0x53` crossing
//!   `libmpeg_SliceHeader`, `libmpeg_DecodeMacroblock`, `libmpeg_SkippedMacroblock` and
//!   `libmpeg_SetupMacroblock`.
//!
//! Floats: none. Not reproduced on purpose: cycle charges, guest stack frames and saved
//! registers (apart from the `0xc0`-byte frame whose two one-word callback records
//! `libmpeg_WaitBdec` lends to `libmpeg_DispatchCallback`), event back-edge delivery timing
//! (native code charges no cycles; the hardware-poll waits advance to the next event at most one
//! scanline and halt after about a second of rounds), and stale argument registers for callees
//! that ignore them. Kernel services: none; no function except the held `libmpeg_DecodeSlice` is
//! left out of `TYPED`.

use crate::abi::{arg, arg64, ret, set_ret};
use crate::call::{call_ptr, Unwound, JOB_RA};
use crate::events::{deliver_event_here, event_due};
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const LIBMPEG_DISPATCH_CALLBACK: u32 = 0x0040_2c30;
const LIBMPEG_ERRORF: u32 = 0x0040_3470;
const LIBMPEG_ERROR: u32 = 0x0040_34a8;
const LIBMPEG_ADD_PRED_AND_STORE: u32 = 0x0040_4b78;
const LIBMPEG_WAIT_BDEC: u32 = 0x0040_5b70;
const LIBMPEG_DECODE_SLICE: u32 = 0x0040_6318;
const LIBMPEG_IPU_WAIT_BUSY: u32 = 0x0040_6e20;
const LIBMPEG_IPU_VDEC: u32 = 0x0040_6f78;
const LIBMPEG_SHOW_BITS: u32 = 0x0040_70f0;
const LIBMPEG_FLUSH_BITS: u32 = 0x0040_71f8;
const DINTR: u32 = 0x0042_c078;
const EINTR: u32 = 0x0042_c0c0;

// --- Hardware registers and guest data. --------------------------------------------------------

const IPU_CTRL: u32 = 0x1000_2010;
const IPU_BP: u32 = 0x1000_2020;
const IPU_TOP_LD: u32 = 0x1000_2030;
const DMA_D3_CHCR: u32 = 0x1000_b000;
const DMA_D3_QWC: u32 = 0x1000_b020;
const DMA_D4_CHCR: u32 = 0x1000_b400;
const DMA_D4_QWC: u32 = 0x1000_b420;
const DMA_CH9_CHCR: u32 = 0x1000_d400;
const DMA_ENABLER: u32 = 0x1000_f520;
const DMA_ENABLEW: u32 = 0x1000_f590;

const IPU_CTRL_ECD: u32 = 0x4000;
const IPU_CTRL_RESET: u32 = 0x4000_0000;
const DMA_CHCR_START: u32 = 0x100;
const DMA_ENABLE_IPU: u32 = 0x1_0000;

/// `MpegDec` fields.
const DEC_ERROR: u32 = 0x11c;
const DEC_PICTURE_TYPE: u32 = 0x150;
const DEC_PICTURE_STRUCTURE: u32 = 0x174;
const DEC_TOP_FIELD_FIRST: u32 = 0x178;
const DEC_TOP_WINDOW: u32 = 0x838;
const DEC_BIT_COUNT: u32 = 0x83c;
const DEC_CALLBACK: u32 = 0x858;
const DEC_ROW_STRIDE: u32 = 0x12c;
const DEC_HEIGHT: u32 = 0x130;
const DEC_MB_BLOCK_OFFSET: u32 = 0x6cc;
const DEC_MB_STATE: u32 = 0x810;
const DEC_MB_COUNT: u32 = 0x814;
const DEC_STUFFING_FLAG: u32 = 0x848;
const DEC_ABORT_FLAG: u32 = 0x10a0;
const DEC_DONE: u32 = 0x1b0;

/// Error message strings.
const ERR_WAIT_BDEC: u32 = 0x0049_7eb0;
const ERR_INVALID_ADDRESS_INCREMENT: u32 = 0x0049_7ed0;
const ERR_SKIP_TO_NEXT: u32 = 0x0049_7f08;
const ERR_SKIPPED_MB_I_PICTURE: u32 = 0x0049_7f90;

/// One NTSC scanline of the wait-round bound (about a second of rounds).
const HSYNC_CYCLES: u64 = 294_912_000 * 1001 / 60_000 / 263;
const MAX_WAIT_ROUNDS: u32 = 0x4000;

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

/// Run `f` in a scratch frame of `bytes` bytes below `sp`; `sp` is restored on normal return and
/// left lowered when `f` unwinds (the old prologue/epilogue).
fn with_frame<T>(c: &mut Cpu, bytes: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let old = c.g[SP][0];
    let frame = (old as u32).wrapping_sub(bytes);
    c.g[SP][0] = sx(frame);
    let r = f(c, frame);
    if r.is_ok() {
        c.g[SP][0] = old;
    }
    r
}

/// Let a polling round advance to the next event (at most one scanline) and deliver events due
/// at `head`; halt after about a second of rounds.
fn wait_round(c: &mut Cpu, round: &mut u32, head: u32, what: &str) -> bool {
    *round += 1;
    if *round > MAX_WAIT_ROUNDS {
        (c.hooks.fatal)(c, head, what);
        return false;
    }
    let step = c.next_event.saturating_sub(c.cycles).clamp(1, HSYNC_CYCLES);
    c.cycles += step;
    if c.cycles >= c.next_event {
        deliver_event_here(c, head);
    }
    true
}

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

// --- libmpeg_SetIpuMpeg1Bit (0x405b48). --------------------------------------------------------

/// `void libmpeg_SetIpuMpeg1Bit(u32 flag)` (0x405b48): clear bit 23 of the IPU control word at
/// `0x10002010` and OR in `flag << 23`; other bits stay.
pub fn libmpeg_set_ipu_mpeg1_bit(c: &mut Cpu, flag: u32) -> u32 {
    const MPEG1_CLEAR: u32 = 0xff7f_ffff;
    let old = (c.lw(IPU_CTRL) as u32) & MPEG1_CLEAR;
    let v = old | (flag << 23);
    c.sw(IPU_CTRL, sx(v));
    v
}

fn a_libmpeg_set_ipu_mpeg1_bit(c: &mut Cpu) {
    let v = libmpeg_set_ipu_mpeg1_bit(c, arg(c, 0));
    set_ret(c, v);
    ret(c);
}

// --- libmpeg_WaitBdec (0x405b70). --------------------------------------------------------------

/// `int libmpeg_WaitBdec(MpegDec* dec)` (0x405b70): wait for the IPU decode to finish. While
/// channel 3 has quadwords queued and `IPU_CTRL` has no ECD (`0x4000`), feed a stalled to-IPU
/// channel (`ch4` QWC zero and start bit clear) by calling the decoder callback
/// `dec[0x858]` with a one-word command `1`. If the abort flag `dec[0x10a0]` is set, mask the
/// IPU DMA enable, clear channels 4 and 3, unmask and clear ch3/ch4 QWC, reset `IPU_CTRL` and
/// return 0. Otherwise store `IPU_TOP` (`dec+0x838`) and the bit-count remainder (`dec+0x83c`),
/// and on ECD report the error, dispatch callbacks 2 and 3, reset, clear ch3 QWC and return 0;
/// else return 1.
pub fn libmpeg_wait_bdec(c: &mut Cpu, dec_full: u64) -> R<u64> {
    let dec = dec_full as u32;
    with_frame(c, 0xc0, |c, frame| {
        call_full(c, LIBMPEG_IPU_WAIT_BUSY, [dec_full, 0, 0, 0, 0, 0, 0, 0])?;

        if c.lw(DMA_D3_QWC) != 0 && (c.lw(IPU_CTRL) & IPU_CTRL_ECD as u64) == 0 {
            let mut rounds = 0u32;
            loop {
                if c.lw(DMA_D4_QWC) == 0 && (c.lw(DMA_D4_CHCR) & DMA_CHCR_START as u64) == 0 {
                    c.sw(frame, 1);
                    let cb = c.lw(dec.wrapping_add(DEC_CALLBACK));
                    call_full(
                        c,
                        LIBMPEG_DISPATCH_CALLBACK,
                        [cb, sx(frame), 0, 0, 0, 0, 0, 0],
                    )?;
                }
                if c.lw(DMA_D3_QWC) == 0 {
                    break;
                }
                if (c.lw(IPU_CTRL) & IPU_CTRL_ECD as u64) != 0 {
                    break;
                }
                if !wait_round(
                    c,
                    &mut rounds,
                    0x0040_5bf0,
                    "libmpeg_WaitBdec: the IPU stays busy",
                ) {
                    return Err(Unwound);
                }
            }
        }

        let abort = c.lw(dec.wrapping_add(DEC_ABORT_FLAG));
        if abort != 0 {
            let intr = call_full(c, DINTR, [0; 8])?;
            let en = (c.lw(DMA_ENABLER) as u32) | DMA_ENABLE_IPU;
            c.sw(DMA_ENABLEW, sx(en));
            c.sw(DMA_D4_CHCR, 0);
            c.sw(DMA_D3_CHCR, 0);
            let en2 = (c.lw(DMA_ENABLER) as u32) & !DMA_ENABLE_IPU;
            c.sw(DMA_ENABLEW, sx(en2));
            if intr != 0 {
                call_full(c, EINTR, [0; 8])?;
            }
            c.sw(DMA_D3_QWC, 0);
            c.sw(DMA_D4_QWC, 0);
            c.sw(IPU_CTRL, IPU_CTRL_RESET as u64);
            return Ok(0);
        }

        let top = c.ld(IPU_TOP_LD);
        let bp = c.lw(IPU_BP);
        c.sw(dec.wrapping_add(DEC_TOP_WINDOW), sx(top as u32));
        let n = if (top as i64) >= 0 {
            0x20u64
        } else {
            let rem = (bp as u64) & 0x1f;
            if rem == 0 {
                0
            } else {
                sx(0x20u32.wrapping_sub(rem as u32))
            }
        };
        c.sw(dec.wrapping_add(DEC_BIT_COUNT), n);

        if (c.lw(IPU_CTRL) & IPU_CTRL_ECD as u64) == 0 {
            return Ok(1);
        }

        call_full(
            c,
            LIBMPEG_ERROR,
            [dec_full, sx(ERR_WAIT_BDEC), 0, 0, 0, 0, 0, 0],
        )?;
        c.sw(frame.wrapping_add(0x20), 2);
        let cb = c.lw(dec.wrapping_add(DEC_CALLBACK));
        call_full(
            c,
            LIBMPEG_DISPATCH_CALLBACK,
            [cb, sx(frame.wrapping_add(0x20)), 0, 0, 0, 0, 0, 0],
        )?;
        let cb = c.lw(dec.wrapping_add(DEC_CALLBACK));
        c.sw(IPU_CTRL, IPU_CTRL_RESET as u64);
        c.sw(frame.wrapping_add(0x20), 3);
        call_full(
            c,
            LIBMPEG_DISPATCH_CALLBACK,
            [cb, sx(frame.wrapping_add(0x20)), 0, 0, 0, 0, 0, 0],
        )?;
        let intr = call_full(c, DINTR, [0; 8])?;
        let en = (c.lw(DMA_ENABLER) as u32) | DMA_ENABLE_IPU;
        c.sw(DMA_ENABLEW, sx(en));
        c.sw(DMA_D3_CHCR, 0);
        let en2 = (c.lw(DMA_ENABLER) as u32) & !DMA_ENABLE_IPU;
        c.sw(DMA_ENABLEW, sx(en2));
        if intr != 0 {
            call_full(c, EINTR, [0; 8])?;
        }
        c.sw(DMA_D3_QWC, 0);
        Ok(0)
    })
}

fn a_libmpeg_wait_bdec(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = libmpeg_wait_bdec(c, arg64(c, 0));
    done_u64(c, ra, r);
}

// --- libmpeg_DecodeDmVector (0x405e10). --------------------------------------------------------

/// `int libmpeg_DecodeDmVector(MpegDec* dec)` (0x405e10): tail call
/// `libmpeg_IpuVdec(dec, 3)` and return its result.
pub fn libmpeg_decode_dm_vector(c: &mut Cpu, dec_full: u64) -> R<u64> {
    call_full(c, LIBMPEG_IPU_VDEC, [dec_full, 3, 0, 0, 0, 0, 0, 0])
}

fn a_libmpeg_decode_dm_vector(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = libmpeg_decode_dm_vector(c, arg64(c, 0));
    done_u64(c, ra, r);
}

// --- libmpeg_DualPrimeArithmetic (0x405e30). ---------------------------------------------------

/// H1 of `calc_DMV`: `(x + (x > 0)) >> 1`, with `pos` = `x > 0` as a 64-bit signed test.
fn dp_half(x: u32, pos: bool) -> u32 {
    ((x.wrapping_add(pos as u32)) as i32 >> 1) as u32
}

/// H3 of `calc_DMV`: `(3x + (x > 0)) >> 1`.
fn dp_third(x: u32, pos: bool) -> u32 {
    ((x.wrapping_mul(3).wrapping_add(pos as u32)) as i32 >> 1) as u32
}

fn dp_bottom_first(c: &mut Cpu, out: u32, inp: u32, a: u64, b: u64) -> u64 {
    let (a32, b32) = (a as u32, b as u32);
    let (a_pos, b_pos) = ((a as i64) > 0, (b as i64) > 0);
    let in0 = c.lw(inp);
    c.sw(out, sx(dp_third(a32, a_pos).wrapping_add(in0 as u32)));
    let in1 = c.lw(inp.wrapping_add(4));
    let out1 = dp_third(b32, b_pos)
        .wrapping_add(in1 as u32)
        .wrapping_sub(1);
    c.sw(out.wrapping_add(4), sx(out1));
    let in0 = c.lw(inp);
    c.sw(
        out.wrapping_add(8),
        sx(dp_half(a32, a_pos).wrapping_add(in0 as u32)),
    );
    let in1 = c.lw(inp.wrapping_add(4));
    let out3 = sx(dp_half(b32, b_pos).wrapping_add(in1 as u32).wrapping_add(1));
    c.sw(out.wrapping_add(0xc), out3);
    out3
}

fn dp_top_first(c: &mut Cpu, out: u32, inp: u32, a: u64, b: u64) -> u64 {
    let (a32, b32) = (a as u32, b as u32);
    let (a_pos, b_pos) = ((a as i64) > 0, (b as i64) > 0);
    let in0 = c.lw(inp);
    c.sw(out, sx(dp_half(a32, a_pos).wrapping_add(in0 as u32)));
    let in1 = c.lw(inp.wrapping_add(4));
    let out1 = dp_half(b32, b_pos).wrapping_add(in1 as u32).wrapping_sub(1);
    c.sw(out.wrapping_add(4), sx(out1));
    let in0 = c.lw(inp);
    c.sw(
        out.wrapping_add(8),
        sx(dp_third(a32, a_pos).wrapping_add(in0 as u32)),
    );
    let in1 = c.lw(inp.wrapping_add(4));
    let out3 = sx(dp_third(b32, b_pos)
        .wrapping_add(in1 as u32)
        .wrapping_add(1));
    c.sw(out.wrapping_add(0xc), out3);
    out3
}

fn dp_field(c: &mut Cpu, dec: u32, out: u32, inp: u32, a: u64, b: u64) -> u64 {
    let (a32, b32) = (a as u32, b as u32);
    let (a_pos, b_pos) = ((a as i64) > 0, (b as i64) > 0);
    let in0 = c.lw(inp);
    c.sw(out, sx(dp_half(a32, a_pos).wrapping_add(in0 as u32)));
    let in1 = c.lw(inp.wrapping_add(4));
    let sum = sx(dp_half(b32, b_pos).wrapping_add(in1 as u32));
    c.sw(out.wrapping_add(4), sum);
    let structure = c.lw(dec.wrapping_add(DEC_PICTURE_STRUCTURE));
    let v = if structure != 1 {
        sx((sum as u32).wrapping_add(1))
    } else {
        sx((sum as u32).wrapping_sub(1))
    };
    c.sw(out.wrapping_add(4), v);
    v
}

/// `void libmpeg_DualPrimeArithmetic(dec, out, inp, a, b)` (0x405e30): the dual-prime derived
/// motion vectors (MSSG's `calc_DMV`). `dec` (a0) holds the picture structure at `+0x174`
/// (3 = frame) and top-field-first at `+0x178`; `out` (a1) receives four words, `inp` (a2) holds
/// the differential vector, `a` (a3) and `b` (t0) the horizontal and vertical vectors.
pub fn libmpeg_dual_prime_arithmetic(
    c: &mut Cpu,
    dec: u32,
    out: u32,
    inp: u32,
    a: u64,
    b: u64,
) -> u64 {
    let structure = c.lw(dec.wrapping_add(DEC_PICTURE_STRUCTURE));
    if structure == 3 {
        if c.lw(dec.wrapping_add(DEC_TOP_FIELD_FIRST)) == 0 {
            dp_bottom_first(c, out, inp, a, b)
        } else {
            dp_top_first(c, out, inp, a, b)
        }
    } else {
        dp_field(c, dec, out, inp, a, b)
    }
}

fn a_libmpeg_dual_prime_arithmetic(c: &mut Cpu) {
    let v =
        libmpeg_dual_prime_arithmetic(c, arg(c, 0), arg(c, 1), arg(c, 2), arg64(c, 3), arg64(c, 4));
    c.g[V0][0] = v;
    ret(c);
}

// --- libmpeg_MacroblockAddressIncrement (0x405fb8). --------------------------------------------

/// `int libmpeg_MacroblockAddressIncrement(MpegDec* dec)` (0x405fb8): read the macroblock
/// address increment from the stream. 34 is stuffing, 35 the escape worth 33; code 0 peeks 11
/// bits and skips 15 when the stuffing flag `dec+0x848` is set, otherwise (or on another code)
/// reports through `Errorf`, sets `dec+0x11c` and returns 1. Returns the sum.
pub fn libmpeg_macroblock_address_increment(c: &mut Cpu, dec_full: u64) -> R<u64> {
    let dec = dec_full as u32;
    let mut sum: u32 = 0;
    loop {
        let vlc = call_full(c, LIBMPEG_IPU_VDEC, [dec_full, 0, 0, 0, 0, 0, 0, 0])?;
        if vlc == 34 {
            // stuffing: another pass
        } else if vlc < 35 {
            if vlc == 0 {
                let peek = call_full(c, LIBMPEG_SHOW_BITS, [dec_full, 11, 0, 0, 0, 0, 0, 0])?;
                let padded = c.lw(dec.wrapping_add(DEC_STUFFING_FLAG));
                if padded != 0 && peek == 15 {
                    call_full(c, LIBMPEG_FLUSH_BITS, [dec_full, 11, 0, 0, 0, 0, 0, 0])?;
                } else {
                    call_full(
                        c,
                        LIBMPEG_ERRORF,
                        [
                            dec_full,
                            sx(ERR_INVALID_ADDRESS_INCREMENT),
                            vlc,
                            0,
                            0,
                            0,
                            0,
                            0,
                        ],
                    )?;
                    c.sw(dec.wrapping_add(DEC_ERROR), 1);
                    return Ok(1);
                }
            } else {
                sum = sum.wrapping_add(vlc as u32);
                break;
            }
        } else if vlc == 35 {
            sum = sum.wrapping_add(0x21);
        } else {
            sum = sum.wrapping_add(vlc as u32);
            break;
        }
        if event_due(c) {
            deliver_event_here(c, 0x0040_6000);
        }
    }
    Ok(sx(sum))
}

fn a_libmpeg_macroblock_address_increment(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = libmpeg_macroblock_address_increment(c, arg64(c, 0));
    done_u64(c, ra, r);
}

// --- libmpeg_DecodeSlices (0x4060c8). ----------------------------------------------------------

/// `int libmpeg_DecodeSlices(MpegDec* dec)` (0x4060c8): decode the slices of a picture. Clear
/// `dec+0x810`/`+0x814`, compute the slice count `n` from `dec[0x12c] * dec[0x130]`, halved
/// unless the picture is a frame (`dec+0x174 == 3`), and call `libmpeg_DecodeSlice(dec, n)`
/// until it returns neither 1 (re-run slice) nor 3 (re-run all). Then wait for the IPU
/// (`IpuWaitBusy`) and bitstream decoder (`WaitBdec`); on a decoder failure set the slice result
/// to 4 and clear the abort flag, or 2 when the abort flag was zero. Poll channel 9's CHCR
/// start bit, call `AddPredAndStore(dec, dec[0x810] == 0)` when the slice result is 0, report
/// results 1 and 2 through `Error`, and return whether the result was 0.
pub fn libmpeg_decode_slices(c: &mut Cpu, dec_full: u64) -> R<u64> {
    let dec = dec_full as u32;
    c.sw(dec.wrapping_add(DEC_MB_STATE), 0);
    let h = c.lw(dec.wrapping_add(DEC_HEIGHT));
    let w = c.lw(dec.wrapping_add(DEC_ROW_STRIDE));
    let structure = c.lw(dec.wrapping_add(DEC_PICTURE_STRUCTURE));
    let product = (w as u32 as i32).wrapping_mul(h as u32 as i32);
    let mut n = sx(product as u32);
    c.sw(dec.wrapping_add(DEC_MB_COUNT), 0);
    if (structure ^ 3) != 0 {
        n = sx(((product as u32) as i32 >> 1) as u32);
    }

    let mut slice: u64;
    'outer: loop {
        loop {
            let r = call_full(c, LIBMPEG_DECODE_SLICE, [dec_full, n, 0, 0, 0, 0, 0, 0])?;
            slice = r;
            if slice == 1 {
                if event_due(c) {
                    deliver_event_here(c, 0x0040_611c);
                }
                continue;
            }
            if slice == 3 {
                if event_due(c) {
                    deliver_event_here(c, 0x0040_6118);
                }
                continue 'outer;
            }
            break;
        }
        break;
    }

    call_full(c, LIBMPEG_IPU_WAIT_BUSY, [dec_full, 0, 0, 0, 0, 0, 0, 0])?;
    let bdec = call_full(c, LIBMPEG_WAIT_BDEC, [dec_full, 0, 0, 0, 0, 0, 0, 0])?;
    if bdec == 0 {
        let abort = c.lw(dec.wrapping_add(DEC_ABORT_FLAG));
        if abort == 0 {
            slice = 2;
        } else {
            c.sw(dec.wrapping_add(DEC_ABORT_FLAG), 0);
            slice = 4;
        }
    }

    let s1 = sx((slice as u32).wrapping_sub(1));
    let s3 = (slice < 1u64) as u64;
    let mut rounds = 0u32;
    while (((c.lw(DMA_CH9_CHCR) as u32) >> 8) & 1) != 0 {
        if !wait_round(
            c,
            &mut rounds,
            0x0040_6178,
            "libmpeg_DecodeSlices: channel 9 DMA stays busy",
        ) {
            return Err(Unwound);
        }
    }

    let mut broken = (s1 < 2u64) as u64;
    if slice == 0 {
        let slot = c.lw(dec.wrapping_add(DEC_MB_STATE));
        let a1 = (slot < 1u64) as u64;
        call_full(
            c,
            LIBMPEG_ADD_PRED_AND_STORE,
            [dec_full, a1, 0, 0, 0, 0, 0, 0],
        )?;
        broken = (s1 < 2u64) as u64;
    }
    if broken != 0 {
        call_full(
            c,
            LIBMPEG_ERROR,
            [dec_full, sx(ERR_SKIP_TO_NEXT), 0, 0, 0, 0, 0, 0],
        )?;
    }
    Ok(s3)
}

fn a_libmpeg_decode_slices(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = libmpeg_decode_slices(c, arg64(c, 0));
    done_u64(c, ra, r);
}

// --- libmpeg_SkippedMacroblock (0x406510). -----------------------------------------------------

/// `int libmpeg_SkippedMacroblock(MpegDec* dec, int* pmv, int* motionType, int* fieldSelect,
/// int* mbType)` (0x406510): mark the current macroblock skipped (`dec + 0x6cc + dec[0x810] *
/// 0x140`, and `dec+0x1b0`); for a P picture (`dec+0x150 == 2`) clear four predictor words; set
/// the motion type to 2 for frame pictures (`dec+0x174 == 3`) or 1 plus the field-select
/// value for field pictures; report a skipped macroblock in an I picture (`dec+0x150 == 1`)
/// through `Error`; clear bit 0 of `*mbType`; return whether no error was reported.
pub fn libmpeg_skipped_macroblock(
    c: &mut Cpu,
    dec_full: u64,
    pmv: u32,
    motion_type: u32,
    field_select: u32,
    mb_type: u32,
) -> R<u64> {
    let dec = dec_full as u32;
    let index = c.lw(dec.wrapping_add(DEC_MB_STATE));
    let slot = dec.wrapping_add((index as u32).wrapping_mul(0x140));
    c.sw(slot.wrapping_add(DEC_MB_BLOCK_OFFSET), 1);
    c.sw(dec.wrapping_add(DEC_DONE), 1);

    let ptype = c.lw(dec.wrapping_add(DEC_PICTURE_TYPE));
    let structure;
    if ptype == 2 {
        c.sw(pmv, 0);
        c.sw(pmv.wrapping_add(0x14), 0);
        c.sw(pmv.wrapping_add(0x10), 0);
        c.sw(pmv.wrapping_add(0x4), 0);
        structure = c.lw(dec.wrapping_add(DEC_PICTURE_STRUCTURE));
    } else {
        structure = c.lw(dec.wrapping_add(DEC_PICTURE_STRUCTURE));
    }

    if structure != 3 {
        c.sw(motion_type, 1);
        let reread = c.lw(dec.wrapping_add(DEC_PICTURE_STRUCTURE));
        let bottom = ((reread ^ 2) < 1u64) as u64;
        c.sw(field_select, bottom);
        c.sw(field_select.wrapping_add(4), bottom);
    } else {
        c.sw(motion_type, 2);
    }

    let ptype = c.lw(dec.wrapping_add(DEC_PICTURE_TYPE));
    let mut ok: u64 = 1;
    if ptype == 1 {
        call_full(
            c,
            LIBMPEG_ERROR,
            [dec_full, sx(ERR_SKIPPED_MB_I_PICTURE), 0, 0, 0, 0, 0, 0],
        )?;
        ok = 0;
    }
    let flags = c.lw(mb_type) & 0xffff_ffff_ffff_fffeu64;
    c.sw(mb_type, flags);
    Ok(ok)
}

fn a_libmpeg_skipped_macroblock(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = libmpeg_skipped_macroblock(c, arg64(c, 0), arg(c, 1), arg(c, 2), arg(c, 3), arg(c, 4));
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0040_5b48,
        a_libmpeg_set_ipu_mpeg1_bit,
        "libmpeg_SetIpuMpeg1Bit",
    ),
    (0x0040_5b70, a_libmpeg_wait_bdec, "libmpeg_WaitBdec"),
    (
        0x0040_5e10,
        a_libmpeg_decode_dm_vector,
        "libmpeg_DecodeDmVector",
    ),
    (
        0x0040_5e30,
        a_libmpeg_dual_prime_arithmetic,
        "libmpeg_DualPrimeArithmetic",
    ),
    (
        0x0040_5fb8,
        a_libmpeg_macroblock_address_increment,
        "libmpeg_MacroblockAddressIncrement",
    ),
    (0x0040_60c8, a_libmpeg_decode_slices, "libmpeg_DecodeSlices"),
    (
        0x0040_6510,
        a_libmpeg_skipped_macroblock,
        "libmpeg_SkippedMacroblock",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n31/gates.tsv` row `seg_2fe810_7`).
    const GATE: u32 = DATA + 0x4600;
    const MAGIC: u32 = 0x5e31_001e;

    // Private fixture range: DATA + 0x174_0000 .. DATA + 0x178_0000.
    const FIX: u32 = DATA + 0x174_0000;
    const RESULT: u32 = FIX;
    const RESULT_PC: u32 = FIX + 8;
    const CFG: u32 = FIX + 0x10;
    const CFG_SEQ: u32 = CFG;
    const CFG_UNWIND: u32 = CFG + 4;
    const CFG_DINTR: u32 = CFG + 8; // u64
    const CFG_WAIT_BDEC_RET: u32 = CFG + 0x10; // u64
    const CFG_DISPATCH_MODE: u32 = CFG + 0x18;
    const CFG_DISPATCH_COUNT: u32 = CFG + 0x1c;
    const CFG_VLC_BASE: u32 = CFG + 0x20;
    const CFG_VLC_CUR: u32 = CFG + 0x24;
    const CFG_PEEK_BASE: u32 = CFG + 0x28;
    const CFG_PEEK_CUR: u32 = CFG + 0x2c;
    const CFG_SLICE_BASE: u32 = CFG + 0x30;
    const CFG_SLICE_CUR: u32 = CFG + 0x34;
    const CFG_SLICE_SIDE: u32 = CFG + 0x38;

    const SCRIPT: u32 = FIX + 0x2000;
    const PEEK_SCRIPT: u32 = FIX + 0x2400;
    const SLICE_SCRIPT: u32 = FIX + 0x2800;
    const DEC: u32 = FIX + 0x3000;
    const OUT: u32 = FIX + 0x5000;
    const INP: u32 = FIX + 0x5100;
    const PMV: u32 = FIX + 0x5200;
    const MOTION_TYPE: u32 = FIX + 0x5300;
    const FIELD_SELECT: u32 = FIX + 0x5400;
    const MB_TYPE: u32 = FIX + 0x5500;
    const JOURNAL: u32 = FIX + 0x6000;

    const IPU_CMD: u32 = 0x1000_2000;
    const IPU_FIFO: u32 = 0x1000_7010;

    const E_SET_IPU: u32 = 0x0040_5b48;
    const E_WAIT_BDEC: u32 = 0x0040_5b70;
    const E_DECODE_DM: u32 = 0x0040_5e10;
    const E_DUAL_PRIME: u32 = 0x0040_5e30;
    const E_MBI: u32 = 0x0040_5fb8;
    const E_DECODE_SLICES: u32 = 0x0040_60c8;
    const E_SKIPPED: u32 = 0x0040_6510;

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write64(RESULT, 0);
        c.bus.write64(RESULT_PC, 0);
        for k in 0..0x40u32 / 4 {
            c.bus.write32(CFG + 4 * k, 0);
        }
        r
    }

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    fn high_bits(r: &mut Rng, seed: u32) -> u64 {
        match seed % 4 {
            0 => 0,
            1 => 0xdead_beef_0000_0000,
            2 => 0xffff_ffff_0000_0000,
            _ => ((r.next_u32() as u64) << 32) & 0xffff_ffff_0000_0000,
        }
    }

    fn full64(r: &mut Rng) -> u64 {
        ((r.next_u32() as u64) << 32) | r.next_u32() as u64
    }

    fn put_script(c: &mut Cpu, base: u32, vals: &[u64], default: u64) {
        for k in 0..16u32 {
            let v = vals.get(k as usize).copied().unwrap_or(default);
            c.bus.write64(base + 8 * k, v);
        }
    }

    macro_rules! pair {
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

    // --- Gated fakes. -------------------------------------------------------------------------

    fn begin_fake(c: &mut Cpu, target: u32) -> u32 {
        let seq = c.bus.read32(CFG_SEQ);
        c.bus.write32(CFG_SEQ, seq.wrapping_add(1));
        fakes::fake_call(c, target);
        seq
    }

    fn maybe_unwind(c: &mut Cpu, seq: u32) {
        if c.bus.read32(CFG_UNWIND) == seq.wrapping_add(1) {
            c.pc = 0xdead_0000;
        }
    }

    fn fake_ipu_wait_busy(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_ipu_wait_busy),
                ssx3_ee::s15::f_00406e20__generated,
            );
        }
        let seq = begin_fake(c, LIBMPEG_IPU_WAIT_BUSY);
        maybe_unwind(c, seq);
    }

    fn fake_dispatch_callback(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_dispatch_callback),
                ssx3_ee::s15::f_00402c30__generated,
            );
        }
        let seq = begin_fake(c, LIBMPEG_DISPATCH_CALLBACK);
        let count = c.bus.read32(CFG_DISPATCH_COUNT);
        c.bus.write32(CFG_DISPATCH_COUNT, count.wrapping_add(1));
        let ptr = c.g[A1][0] as u32;
        let cmd = c.lw(ptr) as u32;
        if count < 16 {
            c.bus.write32(JOURNAL + 4 * count, cmd);
        }
        if cmd == 1 {
            match c.bus.read32(CFG_DISPATCH_MODE) {
                0 => c.sw(DMA_D3_QWC, 0),
                1 => {
                    if count >= 1 {
                        c.sw(DMA_D3_QWC, 0);
                    }
                }
                _ => {}
            }
        }
        maybe_unwind(c, seq);
    }

    fn fake_dintr(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_dintr),
                ssx3_ee::s15::f_0042c078__generated,
            );
        }
        let seq = begin_fake(c, DINTR);
        let v = c.bus.read64(CFG_DINTR);
        c.g[V0][0] = v;
        maybe_unwind(c, seq);
    }

    fn fake_eintr(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_eintr),
                ssx3_ee::s15::f_0042c0c0__generated,
            );
        }
        let seq = begin_fake(c, EINTR);
        maybe_unwind(c, seq);
    }

    fn fake_error(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_error),
                ssx3_ee::s15::f_004034a8__generated,
            );
        }
        let seq = begin_fake(c, LIBMPEG_ERROR);
        maybe_unwind(c, seq);
    }

    fn fake_errorf(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_errorf),
                ssx3_ee::s15::f_00403470__generated,
            );
        }
        let seq = begin_fake(c, LIBMPEG_ERRORF);
        maybe_unwind(c, seq);
    }

    fn fake_ipu_vdec(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_ipu_vdec),
                ssx3_ee::s15::f_00406f78__generated,
            );
        }
        let seq = begin_fake(c, LIBMPEG_IPU_VDEC);
        let base = c.bus.read32(CFG_VLC_BASE);
        let idx = c.bus.read32(CFG_VLC_CUR);
        c.bus.write32(CFG_VLC_CUR, idx.wrapping_add(1));
        let v = if idx < 16 {
            c.bus.read64(base + 8 * idx)
        } else {
            1
        };
        c.g[V0][0] = v;
        maybe_unwind(c, seq);
    }

    fn fake_show_bits(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_show_bits),
                ssx3_ee::s15::f_004070f0__generated,
            );
        }
        let seq = begin_fake(c, LIBMPEG_SHOW_BITS);
        let base = c.bus.read32(CFG_PEEK_BASE);
        let idx = c.bus.read32(CFG_PEEK_CUR);
        c.bus.write32(CFG_PEEK_CUR, idx.wrapping_add(1));
        let v = if idx < 16 {
            c.bus.read64(base + 8 * idx)
        } else {
            0
        };
        c.g[V0][0] = v;
        maybe_unwind(c, seq);
    }

    fn fake_flush_bits(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_flush_bits),
                ssx3_ee::s15::f_004071f8__generated,
            );
        }
        let seq = begin_fake(c, LIBMPEG_FLUSH_BITS);
        maybe_unwind(c, seq);
    }

    fn fake_decode_slice(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_decode_slice),
                ssx3_ee::s15::f_00406318__generated,
            );
        }
        let seq = begin_fake(c, LIBMPEG_DECODE_SLICE);
        let base = c.bus.read32(CFG_SLICE_BASE);
        let idx = c.bus.read32(CFG_SLICE_CUR);
        c.bus.write32(CFG_SLICE_CUR, idx.wrapping_add(1));
        let v = if idx < 16 {
            c.bus.read64(base + 8 * idx)
        } else {
            0
        };
        let side = c.bus.read32(CFG_SLICE_SIDE);
        if side != 0 {
            let dec = c.g[A0][0] as u32;
            c.sw(dec.wrapping_add(DEC_MB_STATE), side as u64);
        }
        c.g[V0][0] = v;
        maybe_unwind(c, seq);
    }

    fn fake_wait_bdec(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_wait_bdec),
                ssx3_ee::s15::f_00405b70__generated,
            );
        }
        let seq = begin_fake(c, LIBMPEG_WAIT_BDEC);
        let v = c.bus.read64(CFG_WAIT_BDEC_RET);
        c.g[V0][0] = v;
        maybe_unwind(c, seq);
    }

    fn fake_add_pred(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_add_pred),
                ssx3_ee::s15::f_00404b78__generated,
            );
        }
        let seq = begin_fake(c, LIBMPEG_ADD_PRED_AND_STORE);
        maybe_unwind(c, seq);
    }

    fn arm(c: &mut Cpu) {
        use std::ptr::addr_of_mut;
        hook(
            addr_of_mut!(ssx3_ee::s15::OVERRIDE_00406E20),
            fake_ipu_wait_busy,
            prev_cell(fake_ipu_wait_busy),
        );
        hook(
            addr_of_mut!(ssx3_ee::s15::OVERRIDE_00402C30),
            fake_dispatch_callback,
            prev_cell(fake_dispatch_callback),
        );
        hook(
            addr_of_mut!(ssx3_ee::s15::OVERRIDE_0042C078),
            fake_dintr,
            prev_cell(fake_dintr),
        );
        hook(
            addr_of_mut!(ssx3_ee::s15::OVERRIDE_0042C0C0),
            fake_eintr,
            prev_cell(fake_eintr),
        );
        hook(
            addr_of_mut!(ssx3_ee::s15::OVERRIDE_004034A8),
            fake_error,
            prev_cell(fake_error),
        );
        hook(
            addr_of_mut!(ssx3_ee::s15::OVERRIDE_00403470),
            fake_errorf,
            prev_cell(fake_errorf),
        );
        hook(
            addr_of_mut!(ssx3_ee::s15::OVERRIDE_00406F78),
            fake_ipu_vdec,
            prev_cell(fake_ipu_vdec),
        );
        hook(
            addr_of_mut!(ssx3_ee::s15::OVERRIDE_004070F0),
            fake_show_bits,
            prev_cell(fake_show_bits),
        );
        hook(
            addr_of_mut!(ssx3_ee::s15::OVERRIDE_004071F8),
            fake_flush_bits,
            prev_cell(fake_flush_bits),
        );
        hook(
            addr_of_mut!(ssx3_ee::s15::OVERRIDE_00406318),
            fake_decode_slice,
            prev_cell(fake_decode_slice),
        );
        hook(
            addr_of_mut!(ssx3_ee::s15::OVERRIDE_00405B70),
            fake_wait_bdec,
            prev_cell(fake_wait_bdec),
        );
        hook(
            addr_of_mut!(ssx3_ee::s15::OVERRIDE_00404B78),
            fake_add_pred,
            prev_cell(fake_add_pred),
        );
        c.bus.write32(GATE, MAGIC);
    }

    // --- libmpeg_SetIpuMpeg1Bit. --------------------------------------------------------------
    // Leaf (boundary_mapped with the kernel map, no skipped ranges). Branches: none beyond the
    // straight-line read/mask/or/write; flags cover 0, 1, bit 8 (which sets bit 31), all ones and
    // high register bits; IPU_CTRL is seeded with random bits on some seeds.

    pair!(
        old_set_ipu,
        new_set_ipu,
        ssx3_ee::s15::f_00405b48__generated,
        a_libmpeg_set_ipu_mpeg1_bit
    );

    #[test]
    fn libmpeg_set_ipu_mpeg1_bit_boundary() {
        fakes::boundary_mapped(
            old_set_ipu,
            new_set_ipu,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, E_SET_IPU);
                if seed % 2 == 0 {
                    c.bus.write32(IPU_CTRL, r.next_u32());
                }
                let flag = match seed % 6 {
                    0 => 0,
                    1 => 1,
                    2 => 0x100,
                    3 => 0xffff_ffff,
                    4 => r.next_u32(),
                    _ => (r.next_u32() & 0xff) | (high_bits(&mut r, seed) as u32),
                };
                c.g[A0][0] = match seed % 4 {
                    0 => flag as u64,
                    1 => high_bits(&mut r, seed) | flag as u64,
                    2 => sx(flag),
                    _ => flag as u64,
                };
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- libmpeg_WaitBdec. --------------------------------------------------------------------
    // Branches: initial channel-3 QWC zero and nonzero; ECD initially clear and set; queued loop
    // with the dispatch callback ending it on its first or second call (QWC cleared); abort flag
    // zero and nonzero (abort path with DIntr zero/nonzero and EIntr skipped/run); normal path
    // with IPU_TOP nonnegative (two quadwords fed, high word zero) and negative (high word 0x80..),
    // BP remainder zero; ECD error path with Error, callbacks 2 and 3 (journaled), DIntr zero and
    // nonzero, ch3 QWC cleared. Fake unwinds at early calls. Not reached: a busy to-IPU channel 4
    // (QWC nonzero or CHCR start bit set, which would leave the old loop spinning), ECD becoming
    // set inside the loop (only the fixture can set it before entry), BP remainder nonzero, and
    // an event back-edge delivery (native code charges no cycles).

    pair!(
        old_wait_bdec,
        new_wait_bdec,
        ssx3_ee::s15::f_00405b70__generated,
        a_libmpeg_wait_bdec
    );

    #[test]
    fn libmpeg_wait_bdec_boundary() {
        fakes::boundary(old_wait_bdec, new_wait_bdec, 128, &|c, seed| {
            let mut r = prepare(c, seed, E_WAIT_BDEC);
            arm(c);
            fill(c, &mut r, DEC, 0x1200 / 4);
            let queued = [0u32, 0, 5, 1][(seed % 4) as usize];
            let ecd = (seed / 4) % 2 == 1;
            let abort = match (seed / 8) % 3 {
                0 => 0u32,
                1 => 1 | (r.next_u32() & 0x7fff),
                _ => 0x8000_0000,
            };
            let top_nonnegative = (seed / 24) % 2 == 1;
            let dispatch_mode = (seed / 48) % 2;
            let intr = match seed % 5 {
                0 => 0u64,
                1 => 1u64,
                2 => 0x0000_0001_0000_0000u64,
                3 => u64::MAX,
                _ => full64(&mut r),
            };
            put32(c, DEC + DEC_ABORT_FLAG, abort);
            put32(c, DEC + DEC_CALLBACK, r.next_u32());
            c.bus.write32(DMA_D3_QWC, queued);
            c.bus.write32(DMA_D4_CHCR, 0);
            c.bus.write32(DMA_D4_QWC, 0);
            if ecd {
                c.bus.write32(IPU_CMD, 0x3400_0000);
            }
            if !ecd && top_nonnegative {
                c.bus.write128(IPU_FIFO, r.next_u32() as u128);
                c.bus.write128(IPU_FIFO, r.next_u32() as u128);
            } else if !ecd && (seed / 96) % 2 == 1 {
                c.bus.write128(IPU_FIFO, r.next_u32() as u128);
            }
            put32(c, CFG_DISPATCH_MODE, dispatch_mode);
            put64(c, CFG_DINTR, intr);
            put32(
                c,
                CFG_UNWIND,
                if seed % 6 == 0 { 1 + (seed / 6) % 6 } else { 0 },
            );
            c.g[A0][0] = high_bits(&mut r, seed) | DEC as u64;
            c.g[A1][0] = r.next_u32() as u64;
            c.g[A2][0] = r.next_u32() as u64;
            c.g[A3][0] = r.next_u32() as u64;
        });
    }

    // --- libmpeg_DecodeDmVector. --------------------------------------------------------------
    // Branches: the single IpuVdec call (a1 = 3), full 64-bit result passed through, and fake
    // unwinding at the call. The script result includes high-only/noncanonical lanes.

    pair!(
        old_decode_dm,
        new_decode_dm,
        ssx3_ee::s15::f_00405e10__generated,
        a_libmpeg_decode_dm_vector
    );

    #[test]
    fn libmpeg_decode_dm_vector_boundary() {
        fakes::boundary(old_decode_dm, new_decode_dm, 48, &|c, seed| {
            let mut r = prepare(c, seed, E_DECODE_DM);
            arm(c);
            let val = match seed % 5 {
                0 => 0,
                1 => 0x0000_0001_0000_0000,
                2 => u64::MAX,
                3 => 0xdead_beef_0000_0001,
                _ => full64(&mut r),
            };
            put64(c, SCRIPT, val);
            put32(c, CFG_VLC_BASE, SCRIPT);
            put32(c, CFG_VLC_CUR, 0);
            put32(c, CFG_UNWIND, if seed % 4 == 0 { 1 } else { 0 });
            c.g[A0][0] = high_bits(&mut r, seed) | DEC as u64;
            c.g[A1][0] = r.next_u32() as u64;
            c.g[A2][0] = r.next_u32() as u64;
            c.g[A3][0] = r.next_u32() as u64;
        });
    }

    // --- libmpeg_DualPrimeArithmetic. ---------------------------------------------------------
    // Leaf (boundary_mapped). Branches: frame bottom-first, frame top-first, field picture with
    // structure 1 (top correction -1) and other structures (bottom correction +1); a and b
    // positive, zero, negative and noncanonical high words; input words positive/negative; output
    // aliasing input (reload order) and decode structure (field re-read after the second store).

    pair!(
        old_dual_prime,
        new_dual_prime,
        ssx3_ee::s15::f_00405e30__generated,
        a_libmpeg_dual_prime_arithmetic
    );

    #[test]
    fn libmpeg_dual_prime_arithmetic_boundary() {
        let operand = |r: &mut Rng, k: u32| -> u64 {
            match k % 10 {
                0 => 0,
                1 => 1,
                2 => u64::MAX,
                3 => 0xffff_ffff_0000_0001,
                4 => 0x0000_0001_0000_0001,
                5 => 0x8000_0000_0000_0000,
                6 => 0x8000_0000_0000_0003,
                7 => 0x0000_0000_8000_0003,
                8 => sx(r.next_u32()),
                _ => full64(r),
            }
        };
        fakes::boundary_mapped(
            old_dual_prime,
            new_dual_prime,
            256,
            &|c, seed| {
                let mut r = prepare(c, seed, E_DUAL_PRIME);
                fill(c, &mut r, DEC, 0x200 / 4);
                put32(
                    c,
                    DEC + DEC_PICTURE_STRUCTURE,
                    [3u32, 3, 1, 2, 0, 0x8000_0003][(seed % 6) as usize],
                );
                put32(
                    c,
                    DEC + DEC_TOP_FIELD_FIRST,
                    [0u32, 1, 2, 0x8000_0000][((seed / 6) % 4) as usize],
                );
                fill(c, &mut r, OUT, 4);
                fill(c, &mut r, INP, 4);
                let (out, inp) = match seed % 11 {
                    0 => (OUT, OUT),
                    1 => (DEC, DEC + 0x100),
                    2 => (DEC + 0x170, DEC + 0x174),
                    3 => (OUT, INP),
                    _ => (OUT, INP),
                };
                c.g[A0][0] = high_bits(&mut r, seed) | DEC as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | out as u64;
                c.g[A2][0] = high_bits(&mut r, seed / 3) | inp as u64;
                c.g[A3][0] = operand(&mut r, seed % 10);
                c.g[T0][0] = operand(&mut r, (seed / 10) % 10);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- libmpeg_MacroblockAddressIncrement. --------------------------------------------------
    // Branches: IpuVdec codes 34 (stuffing), 35 (escape +33), 1/7/33 (default sum), 36 (above the
    // escape range), 0 with stuffing flag clear (Errorf + dec+0x11c), 0 with flag set and peek 15
    // (ShowBits/FlushBits then another pass), 0 with flag set and a peek not 15 (Errorf), full
    // 64-bit noncanonical VLC and peek comparisons, and fake unwinds across the fake call
    // sequence.

    pair!(
        old_mbi,
        new_mbi,
        ssx3_ee::s15::f_00405fb8__generated,
        a_libmpeg_macroblock_address_increment
    );

    #[test]
    fn libmpeg_macroblock_address_increment_boundary() {
        fakes::boundary(old_mbi, new_mbi, 96, &|c, seed| {
            let mut r = prepare(c, seed, E_MBI);
            arm(c);
            let case = seed % 16;
            let vals: Vec<u64> = match case {
                0 => vec![34, 1],
                1 => vec![35, 7],
                2 => vec![7],
                3 => vec![36],
                4 => vec![0],
                5 => vec![0, 5],
                6 => vec![34, 35, 0, 3],
                7 => vec![34, 35, 34, 33],
                8 => vec![35, 0, 9],
                9 => vec![0],
                10 => vec![0, 33],
                11 => vec![0x0000_0001_0000_0001],
                12 => vec![34, 0, 7],
                13 => vec![0],
                14 => vec![35, 0, 0, 2],
                _ => vec![0x0000_0001_0000_0022],
            };
            let flag = if case == 4 || case == 8 { 0 } else { 1 };
            let peek: u64 = match case {
                9 => 0x0000_0001_0000_000f,
                13 => 14,
                _ => 15,
            };
            put_script(c, SCRIPT, &vals, 1);
            put_script(c, PEEK_SCRIPT, &[peek], 15);
            put32(c, CFG_VLC_BASE, SCRIPT);
            put32(c, CFG_VLC_CUR, 0);
            put32(c, CFG_PEEK_BASE, PEEK_SCRIPT);
            put32(c, CFG_PEEK_CUR, 0);
            fill(c, &mut r, DEC, 0x900 / 4);
            put32(c, DEC + DEC_STUFFING_FLAG, flag);
            put32(
                c,
                CFG_UNWIND,
                if seed % 4 == 0 { 1 + (seed / 4) % 8 } else { 0 },
            );
            c.g[A0][0] = high_bits(&mut r, seed) | DEC as u64;
            c.g[A1][0] = r.next_u32() as u64;
            c.g[A2][0] = r.next_u32() as u64;
            c.g[A3][0] = r.next_u32() as u64;
        });
    }

    // --- libmpeg_DecodeSlices. ----------------------------------------------------------------
    // Branches: slice results 1 (inner re-run), 3 (outer re-run), 0 (clean), 2 and 4 (Error or
    // not via the s1 < 2 test), noncanonical 64-bit results not equal to 1/3; product sign and
    // structure 3 vs not (halved signed n); WaitBdec success/failure with abort flag zero (result
    // 2) and nonzero (cleared, result 4), plus a noncanonical nonzero result; AddPredAndStore
    // called on result 0 with dec+0x810 modified by the slice fake to 0/nonzero; Error on results
    // 1 and 2 (s1 < 2); fake unwinds. Not reached: the channel-9 CHCR busy loop (the fixture
    // leaves CHCR zero; the wait is bounded).

    pair!(
        old_decode_slices,
        new_decode_slices,
        ssx3_ee::s15::f_004060c8__generated,
        a_libmpeg_decode_slices
    );

    #[test]
    fn libmpeg_decode_slices_boundary() {
        fakes::boundary(old_decode_slices, new_decode_slices, 96, &|c, seed| {
            let mut r = prepare(c, seed, E_DECODE_SLICES);
            arm(c);
            let slice_results: Vec<u64> = match seed % 9 {
                0 => vec![1, 3, 0],
                1 => vec![1, 1, 0],
                2 => vec![3, 0],
                3 => vec![0],
                4 => vec![2],
                5 => vec![4],
                6 => vec![0x0000_0001_0000_0001],
                7 => vec![0x0000_0001_0000_0000],
                _ => vec![0x0000_0001_0000_0003],
            };
            put_script(c, SLICE_SCRIPT, &slice_results, 0);
            put32(c, CFG_SLICE_BASE, SLICE_SCRIPT);
            put32(c, CFG_SLICE_CUR, 0);
            put32(
                c,
                CFG_SLICE_SIDE,
                [0u32, 1, 0xffff_ffff][(seed / 9 % 3) as usize],
            );
            put64(
                c,
                CFG_WAIT_BDEC_RET,
                match (seed / 12) % 5 {
                    0 => 1,
                    1 => 0,
                    2 => 0x0000_0001_0000_0000,
                    3 => u64::MAX,
                    _ => 2,
                },
            );
            fill(c, &mut r, DEC, 0x1200 / 4);
            let (w, h) = match (seed / 4) % 8 {
                0 => (0u32, 5u32),
                1 => (3, 4),
                2 => (0x8000_0000, 2),
                3 => (0xffff_ffff, 3),
                4 => (0x7fff_ffff, 2),
                5 => (5, 0xffff_fffe),
                6 => (r.next_u32(), r.next_u32()),
                _ => (1, 1),
            };
            put32(c, DEC + DEC_ROW_STRIDE, w);
            put32(c, DEC + DEC_HEIGHT, h);
            put32(
                c,
                DEC + DEC_PICTURE_STRUCTURE,
                [3u32, 3, 0, 1, 2, 0x8000_0003][(seed % 6) as usize],
            );
            put32(c, DEC + DEC_MB_STATE, r.next_u32());
            put32(c, DEC + DEC_MB_COUNT, r.next_u32());
            put32(
                c,
                DEC + DEC_ABORT_FLAG,
                [0u32, 1, 0x8000_0000][(seed / 11 % 3) as usize],
            );
            c.bus.write32(DMA_CH9_CHCR, 0);
            put32(
                c,
                CFG_UNWIND,
                if seed % 4 == 0 { 1 + (seed / 4) % 8 } else { 0 },
            );
            c.g[A0][0] = high_bits(&mut r, seed) | DEC as u64;
            c.g[A1][0] = r.next_u32() as u64;
            c.g[A2][0] = r.next_u32() as u64;
            c.g[A3][0] = r.next_u32() as u64;
        });
    }

    // --- libmpeg_SkippedMacroblock. -----------------------------------------------------------
    // Branches: picture type 2 (P: four predictor clears, in order) vs other; picture structure 3
    // (motion type 2, no field select) vs others (motion type 1, field select value from the
    // re-read structure == 2); picture type 1 (Error) vs not; aliases where motion_type points
    // at `dec+0x150` (written 1 then re-read makes an I error) and at `dec+0x174` (re-read sees
    // the new 1), and where field_select points at `dec+0x174`; the error path (ok = 0) and fake
    // unwinding at Error; mbType bit 0 cleared.

    pair!(
        old_skipped,
        new_skipped,
        ssx3_ee::s15::f_00406510__generated,
        a_libmpeg_skipped_macroblock
    );

    #[test]
    fn libmpeg_skipped_macroblock_boundary() {
        fakes::boundary(old_skipped, new_skipped, 96, &|c, seed| {
            let mut r = prepare(c, seed, E_SKIPPED);
            arm(c);
            fill(c, &mut r, DEC, 0x1200 / 4);
            fill(c, &mut r, PMV, 0x40 / 4);
            fill(c, &mut r, FIELD_SELECT, 0x40 / 4);
            put32(c, DEC + DEC_MB_STATE, seed % 4);
            let alias = seed % 8;
            let (ptype, structure, motion_type, field_select) = match alias {
                0 => (2u32, 1u32, DEC + DEC_PICTURE_TYPE, FIELD_SELECT),
                1 => (0u32, 2u32, DEC + DEC_PICTURE_STRUCTURE, FIELD_SELECT),
                2 => (0u32, 1u32, MOTION_TYPE, DEC + DEC_PICTURE_STRUCTURE),
                _ => {
                    let p = if seed % 2 == 0 {
                        1u32
                    } else {
                        [0u32, 2, 3][((seed / 2) % 3) as usize]
                    };
                    let s = [0u32, 1, 2, 3, 0x8000_0003][((seed / 5) % 5) as usize];
                    (p, s, MOTION_TYPE, FIELD_SELECT)
                }
            };
            put32(c, DEC + DEC_PICTURE_TYPE, ptype);
            put32(c, DEC + DEC_PICTURE_STRUCTURE, structure);
            put32(c, MB_TYPE, r.next_u32());
            put32(
                c,
                CFG_UNWIND,
                if seed % 5 == 0 && ptype == 1 { 1 } else { 0 },
            );
            c.g[A0][0] = high_bits(&mut r, seed) | DEC as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | PMV as u64;
            c.g[A2][0] = motion_type as u64;
            c.g[A3][0] = field_select as u64;
            c.g[T0][0] = high_bits(&mut r, seed / 3) | MB_TYPE as u64;
        });
    }
}
