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
//! `libmpeg_DecodeSlice` (0x0040_6318) is typed control flow over the value cores of the
//! macroblock chain: `libmpeg_slice_header_value`, `libmpeg_decode_macroblock_value`,
//! [`libmpeg_skipped_macroblock_value`] and `lib_mpeg_setup_macroblock_value`. Its macroblock
//! state (`mbAddress`, `mbIncrement`, the [`MbHeader`] words, the predictors, field selects and
//! dual-prime vectors) is a set of Rust locals, no guest frame is lent. The `MbHeader` words
//! the old frame left uninitialised (read by the next macroblock before they are written) start
//! at zero.
//!
//! Floats: none. Not reproduced on purpose: cycle charges, guest stack frames and saved
//! registers (apart from the `0xc0`-byte frame whose two one-word callback records
//! `libmpeg_WaitBdec` lends to `libmpeg_DispatchCallback`), event back-edge delivery timing
//! (native code charges no cycles; the hardware-poll waits advance to the next event at most one
//! scanline and halt after about a second of rounds), and stale argument registers for callees
//! that ignore them. Kernel services: none; every function is in `TYPED`.

use crate::abi::{arg, arg64, ret, set_ret};
use crate::call::{call_ptr, Unwound, JOB_RA};
use crate::events::{deliver_event_here, event_due};
use crate::seg_2fe810_10::{libmpeg_slice_header_value, SlicePos};
use crate::seg_2fe810_4::lib_mpeg_setup_macroblock_value;
use crate::seg_2fe810_5::{read_words, write_words, MbVectors};
use crate::seg_2fe810_8::{libmpeg_decode_macroblock_value, MbHeader};
use crate::waits::wait_round;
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
const LIBMPEG_MACROBLOCK_ADDRESS_INCREMENT: u32 = 0x0040_5fb8;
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
const ERR_MB_ADDRESS_RANGE: u32 = 0x0049_7f70;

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

/// The result of the dual-prime arithmetic: the derived vectors, how many words the old body
/// stored (`words`; four in a frame picture, two otherwise) and the `v0` it left.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DualPrime {
    pub out: [u32; 4],
    pub words: usize,
    pub v0: u64,
}

fn dp_bottom_first(inp: [u32; 2], a: u64, b: u64) -> DualPrime {
    let (a32, b32) = (a as u32, b as u32);
    let (a_pos, b_pos) = ((a as i64) > 0, (b as i64) > 0);
    let out = [
        dp_third(a32, a_pos).wrapping_add(inp[0]),
        dp_third(b32, b_pos).wrapping_add(inp[1]).wrapping_sub(1),
        dp_half(a32, a_pos).wrapping_add(inp[0]),
        dp_half(b32, b_pos).wrapping_add(inp[1]).wrapping_add(1),
    ];
    DualPrime {
        out,
        words: 4,
        v0: sx(out[3]),
    }
}

fn dp_top_first(inp: [u32; 2], a: u64, b: u64) -> DualPrime {
    let (a32, b32) = (a as u32, b as u32);
    let (a_pos, b_pos) = ((a as i64) > 0, (b as i64) > 0);
    let out = [
        dp_half(a32, a_pos).wrapping_add(inp[0]),
        dp_half(b32, b_pos).wrapping_add(inp[1]).wrapping_sub(1),
        dp_third(a32, a_pos).wrapping_add(inp[0]),
        dp_third(b32, b_pos).wrapping_add(inp[1]).wrapping_add(1),
    ];
    DualPrime {
        out,
        words: 4,
        v0: sx(out[3]),
    }
}

fn dp_field(structure: u64, inp: [u32; 2], a: u64, b: u64) -> DualPrime {
    let (a32, b32) = (a as u32, b as u32);
    let (a_pos, b_pos) = ((a as i64) > 0, (b as i64) > 0);
    let sum = dp_half(b32, b_pos).wrapping_add(inp[1]);
    let second = if structure != 1 {
        sum.wrapping_add(1)
    } else {
        sum.wrapping_sub(1)
    };
    DualPrime {
        out: [dp_half(a32, a_pos).wrapping_add(inp[0]), second, 0, 0],
        words: 2,
        v0: sx(second),
    }
}

/// The dual-prime derived vectors as owned values (MSSG's `calc_DMV`): `inp` is the differential
/// vector (the guest's `inp[0..2]`), `a` and `b` the horizontal and vertical vectors (whole
/// 64-bit lanes, tested as signed 64-bit). Reads the picture structure (`dec+0x174`) and
/// top-field-first flag (`dec+0x178`); stores nothing.
pub fn dual_prime_value(c: &mut Cpu, dec: u32, inp: [u32; 2], a: u64, b: u64) -> DualPrime {
    let structure = c.lw(dec.wrapping_add(DEC_PICTURE_STRUCTURE));
    if structure == 3 {
        if c.lw(dec.wrapping_add(DEC_TOP_FIELD_FIRST)) == 0 {
            dp_bottom_first(inp, a, b)
        } else {
            dp_top_first(inp, a, b)
        }
    } else {
        dp_field(structure, inp, a, b)
    }
}

/// `void libmpeg_DualPrimeArithmetic(dec, out, inp, a, b)` (0x405e30): the dual-prime derived
/// motion vectors. `dec` (a0) holds the picture structure at `+0x174` (3 = frame) and
/// top-field-first at `+0x178`; `out` (a1) receives four words (two in a field picture), `inp`
/// (a2) holds the differential vector, `a` (a3) and `b` (t0) the horizontal and vertical vectors.
pub fn libmpeg_dual_prime_arithmetic(
    c: &mut Cpu,
    dec: u32,
    out: u32,
    inp: u32,
    a: u64,
    b: u64,
) -> u64 {
    // The old body reads `inp` again after each store and re-reads the picture structure after
    // its stores, so an `out` overlapping `inp` or `dec` changes later words: keep the order.
    let structure = c.lw(dec.wrapping_add(DEC_PICTURE_STRUCTURE));
    let (a32, b32) = (a as u32, b as u32);
    let (a_pos, b_pos) = ((a as i64) > 0, (b as i64) > 0);
    let word = |c: &mut Cpu, out: u32, i: u32, v: u32| -> u64 {
        c.sw(out.wrapping_add(4 * i), sx(v));
        sx(v)
    };
    let rd = |c: &mut Cpu, k: u32| c.lw(inp.wrapping_add(4 * k)) as u32;
    if structure == 3 {
        let bottom_first = c.lw(dec.wrapping_add(DEC_TOP_FIELD_FIRST)) == 0;
        let (first, second): (fn(u32, bool) -> u32, fn(u32, bool) -> u32) = if bottom_first {
            (dp_third, dp_half)
        } else {
            (dp_half, dp_third)
        };
        let (f0, f1, g0, g1) = (first, first, second, second);
        let i0 = rd(c, 0);
        word(c, out, 0, f0(a32, a_pos).wrapping_add(i0));
        let i1 = rd(c, 1);
        word(c, out, 1, f1(b32, b_pos).wrapping_add(i1).wrapping_sub(1));
        let i0 = rd(c, 0);
        word(c, out, 2, g0(a32, a_pos).wrapping_add(i0));
        let i1 = rd(c, 1);
        word(c, out, 3, g1(b32, b_pos).wrapping_add(i1).wrapping_add(1))
    } else {
        let i0 = rd(c, 0);
        word(c, out, 0, dp_half(a32, a_pos).wrapping_add(i0));
        let i1 = rd(c, 1);
        let sum = dp_half(b32, b_pos).wrapping_add(i1);
        word(c, out, 1, sum);
        let structure = c.lw(dec.wrapping_add(DEC_PICTURE_STRUCTURE));
        let second = if structure != 1 {
            sum.wrapping_add(1)
        } else {
            sum.wrapping_sub(1)
        };
        word(c, out, 1, second)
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
    let mut io = MbHeader {
        mb_type: c.lw(mb_type) as u32,
        motion_type: c.lw(motion_type) as u32,
        dct_type: 0,
        vectors: MbVectors {
            pmv: read_words(c, pmv),
            field_select: read_words(c, field_select),
            dm_vector: [0; 4],
        },
    };
    let r = libmpeg_skipped_macroblock_value(c, dec_full, &mut io);
    // Words the old body did not reach keep their value.
    write_words(c, pmv, &io.vectors.pmv);
    c.sw(motion_type, sx(io.motion_type));
    write_words(c, field_select, &io.vectors.field_select);
    c.sw(mb_type, sx(io.mb_type));
    r
}

/// The owned core of `libmpeg_SkippedMacroblock` over an [`MbHeader`] (its `mb_type`,
/// `motion_type`, `vectors.pmv` and `vectors.field_select` are the old `mbType`, `motion_type`,
/// `pmv` and `fieldSelect` words; `dct_type` and `dm_vector` are not touched).
pub fn libmpeg_skipped_macroblock_value(c: &mut Cpu, dec_full: u64, io: &mut MbHeader) -> R<u64> {
    let dec = dec_full as u32;
    let index = c.lw(dec.wrapping_add(DEC_MB_STATE));
    let slot = dec.wrapping_add((index as u32).wrapping_mul(0x140));
    c.sw(slot.wrapping_add(DEC_MB_BLOCK_OFFSET), 1);
    c.sw(dec.wrapping_add(DEC_DONE), 1);

    let ptype = c.lw(dec.wrapping_add(DEC_PICTURE_TYPE));
    if ptype == 2 {
        io.vectors.pmv[0] = 0;
        io.vectors.pmv[5] = 0;
        io.vectors.pmv[4] = 0;
        io.vectors.pmv[1] = 0;
    }
    let structure = c.lw(dec.wrapping_add(DEC_PICTURE_STRUCTURE));

    if structure != 3 {
        io.motion_type = 1;
        let reread = c.lw(dec.wrapping_add(DEC_PICTURE_STRUCTURE));
        let bottom = ((reread ^ 2) < 1u64) as u32;
        io.vectors.field_select[0] = bottom;
        io.vectors.field_select[1] = bottom;
    } else {
        io.motion_type = 2;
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
    io.mb_type &= !1;
    Ok(ok)
}

// --- libmpeg_DecodeSlice (0x406318). -----------------------------------------------------------

/// `int libmpeg_DecodeSlice(MpegDec* dec, int n)` (0x406318): decodes one slice of up to `n`
/// macroblocks. Reads the slice header (a nonzero result is returned at once), then loops per
/// macroblock: waits for the IPU decoder (`WaitBdec`; on failure returns 4 when the abort flag
/// `dec+0x10a0` was set, else 2), reads the address increment when it is 0 (`ShowBits(23)`,
/// `MacroblockAddressIncrement`; returns 3 or 1 on a flagged error `dec+0x11c`), reports a
/// macroblock past the end (`Error`, 2), decodes a coded macroblock (increment 1) or a skipped
/// one, sets it up and stores the previous one's prediction (`AddPredAndStore`), then toggles
/// the buffer index `dec+0x810`. Returns 0 when all `n` macroblocks are done.
///
/// The old frame (`mbAddress`, `mbIncrement`, `mbType`, `motionType`, `dctType`, `pmv`,
/// `fieldSelect`, `dmVector`) is Rust locals; the callees that stay register-level are called by
/// address with the old arguments.
pub fn libmpeg_decode_slice(c: &mut Cpu, dec_full: u64, n: u64) -> R<u64> {
    let dec = dec_full as u32;
    let mut pos = SlicePos::default();
    let mut mb = MbHeader::default();

    let header = libmpeg_slice_header_value(c, dec_full, &mut pos, &mut mb.vectors.pmv)?;
    if header != 0 {
        return Ok(header as u64);
    }
    c.sw(dec.wrapping_add(DEC_ERROR), 0);

    loop {
        if (sx(pos.address) as i64) >= (n as i64) {
            return Ok(0);
        }
        let slot = c.lw(dec.wrapping_add(DEC_MB_STATE)) as u32;
        let entry = dec.wrapping_add((slot as i32).wrapping_mul(0x140) as u32);
        c.sw(entry.wrapping_add(DEC_MB_BLOCK_OFFSET), 0);

        if call_full(c, LIBMPEG_WAIT_BDEC, [dec_full, 0, 0, 0, 0, 0, 0, 0])? == 0 {
            if c.lw(dec.wrapping_add(DEC_ABORT_FLAG)) == 0 {
                return Ok(2);
            }
            c.sw(dec.wrapping_add(DEC_ABORT_FLAG), 0);
            return Ok(4);
        }

        if pos.increment == 0 {
            let peek = call_full(c, LIBMPEG_SHOW_BITS, [dec_full, 0x17, 0, 0, 0, 0, 0, 0])?;
            if peek == 0 {
                c.sw(dec.wrapping_add(DEC_ERROR), 0);
                return Ok(3);
            }
            if c.lw(dec.wrapping_add(DEC_ERROR)) != 0 {
                c.sw(dec.wrapping_add(DEC_ERROR), 0);
                return Ok(3);
            }
            let inc = call_full(
                c,
                LIBMPEG_MACROBLOCK_ADDRESS_INCREMENT,
                [dec_full, 0, 0, 0, 0, 0, 0, 0],
            )?;
            let flagged = c.lw(dec.wrapping_add(DEC_ERROR));
            pos.increment = inc as u32;
            if flagged != 0 {
                c.sw(dec.wrapping_add(DEC_ERROR), 0);
                return Ok(1);
            }
        }

        if (sx(pos.address) as i64) >= (n as i64) {
            call_full(
                c,
                LIBMPEG_ERROR,
                [dec_full, sx(ERR_MB_ADDRESS_RANGE), 0, 0, 0, 0, 0, 0],
            )?;
            return Ok(2);
        }

        let decoded = if pos.increment == 1 {
            libmpeg_decode_macroblock_value(c, dec_full, &mut mb)?
        } else {
            libmpeg_skipped_macroblock_value(c, dec_full, &mut mb)?
        };
        if decoded == 0 {
            c.sw(dec.wrapping_add(DEC_ERROR), 0);
            // A coded macroblock that failed returns 1; a skipped one takes the common exit (2)
            // through the loop's back edge.
            if pos.increment == 1 {
                return Ok(1);
            }
            if event_due(c) {
                deliver_event_here(c, 0x0040_6414);
            }
            return Ok(2);
        }

        let ready = lib_mpeg_setup_macroblock_value(
            c,
            dec_full,
            sx(pos.address),
            sx(pos.increment),
            sx(mb.mb_type),
            sx(mb.motion_type),
            &mb.vectors,
        )?;
        if ready == 0 {
            c.sw(dec.wrapping_add(DEC_ERROR), 0);
            if event_due(c) {
                deliver_event_here(c, 0x0040_6414);
            }
            return Ok(2);
        }

        if pos.address != 0 {
            let slot = c.lw(dec.wrapping_add(DEC_MB_STATE));
            call_full(
                c,
                LIBMPEG_ADD_PRED_AND_STORE,
                [dec_full, slot ^ 1, 0, 0, 0, 0, 0, 0],
            )?;
        }
        pos.address = pos.address.wrapping_add(1);
        let slot = c.lw(dec.wrapping_add(DEC_MB_STATE));
        c.sw(dec.wrapping_add(DEC_MB_STATE), slot ^ 1);
        pos.increment = pos.increment.wrapping_sub(1);
        if event_due(c) {
            deliver_event_here(c, 0x0040_6360);
        }
    }
}

fn a_libmpeg_decode_slice(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = libmpeg_decode_slice(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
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
    (0x0040_6318, a_libmpeg_decode_slice, "libmpeg_DecodeSlice"),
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
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, SP, T0, V0};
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
            // Separate output words: the typed core owns them (the former classes aliasing
            // `motion_type` / `field_select` with decoder fields are gone).
            let (ptype, structure, motion_type, field_select) = {
                let p = if seed % 2 == 0 {
                    1u32
                } else {
                    [0u32, 2, 3][((seed / 2) % 3) as usize]
                };
                let s = [0u32, 1, 2, 3, 0x8000_0003][((seed / 5) % 5) as usize];
                (p, s, MOTION_TYPE, FIELD_SELECT)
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

    // --- libmpeg_DecodeSlice. -----------------------------------------------------------------
    // The typed side runs the whole macroblock chain (SliceHeader, DecodeMacroblock,
    // SkippedMacroblock, SetupMacroblock, FormPredictions, DualPrime, MotionVectors, ...) as value
    // cores; the old side runs them as real entries, which `drop_slice_chain` removes from its
    // call log (the leaf calls inside stay compared). The leaves are fakes: the existing scripted
    // ones (`IpuVdec`, `ShowBits`, `FlushBits`, `WaitBdec`, `Error`, `Errorf`, `AddPredAndStore`,
    // `IpuWaitBusy`) and, for the bit reads and DMA starts the chain makes, `hashed_fake!`s that
    // answer from (seed, target, call index), identically on both sides.
    // Branches: SliceHeader non-zero results (Errorf 2, flagged error 1) and success (address
    // computed, predictors cleared); WaitBdec failure with and without the abort flag; increment
    // zero with ShowBits zero / flagged / MacroblockAddressIncrement with and without the error
    // flag; address past the end (Error, 2); coded macroblocks (all motion types, intra and
    // inter, both vector readers, faults) and skipped ones (P and B pictures); SetupMacroblock
    // success and failure (invalid motion type); AddPredAndStore for later macroblocks; the loop
    // ending at `n`; callee unwinds (Error/Errorf/IpuVdec/GetBits...). Not reproduced: the old
    // frame's uninitialised words (zeroed in both, the typed side starts them at 0 too).

    const HASH: u32 = FIX + 0x7000;

    fn mix(seed: u32, target: u32, n: u32) -> u64 {
        let mut x = (seed as u64) << 32 | (target as u64) << 8 | n as u64;
        x ^= x >> 33;
        x = x.wrapping_mul(0xff51_afd7_ed55_8ccd);
        x ^= x >> 33;
        x = x.wrapping_mul(0xc4ce_b9fe_1a85_ec53);
        x ^ (x >> 33)
    }

    fn hashed_answer(c: &mut Cpu, target: u32) -> (u32, u64) {
        let seq = begin_fake(c, target);
        let seed = c.bus.read32(HASH);
        let n = c.bus.read32(HASH + 4);
        c.bus.write32(HASH + 4, n.wrapping_add(1));
        let h = mix(seed, target, n);
        let v = match h % 5 {
            0 => 0,
            1 => 1,
            2 => (h >> 8) & 3,
            3 => (h >> 8) & 0xffff_ffff,
            _ => h,
        };
        (seq, v)
    }

    macro_rules! hashed_fake {
        ($name:ident, $target:expr, $generated:path) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c, prev_cell($name), $generated);
                }
                let (seq, v) = hashed_answer(c, $target);
                c.g[V0][0] = v;
                maybe_unwind(c, seq);
            }
        };
    }

    hashed_fake!(
        fake_get_bits,
        0x0040_72e8,
        ssx3_ee::s15::f_004072e8__generated
    );
    hashed_fake!(
        fake_next_start_code,
        0x0040_7438,
        ssx3_ee::s15::f_00407438__generated
    );
    hashed_fake!(
        fake_slice_header_tail,
        0x0040_74b8,
        ssx3_ee::s15::f_004074b8__generated
    );
    hashed_fake!(
        fake_ipu_from_dma_start,
        0x0040_8af8,
        ssx3_ee::s15::f_00408af8__generated
    );
    hashed_fake!(
        fake_fetch_ref_blocks,
        0x0040_8988,
        ssx3_ee::s15::f_00408988__generated
    );
    hashed_fake!(
        fake_setup_pred_block,
        0x0040_4758,
        ssx3_ee::s15::f_00404758__generated
    );

    fn drop_slice_chain(_c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        match r[0] as u32 {
            0x0040_61e8 | 0x0040_65d0 | 0x0040_6510 | 0x0040_3e00 | 0x0040_4050 | 0x0040_5e30
            | 0x0040_6b00 | 0x0040_6ca0 | 0x0040_6a78 => fakes::Map::Drop(0),
            _ => fakes::Map::Keep,
        }
    }

    pair!(
        old_decode_slice,
        new_decode_slice,
        ssx3_ee::s15::f_00406318__generated,
        a_libmpeg_decode_slice
    );

    #[test]
    fn libmpeg_decode_slice_boundary() {
        fakes::boundary_mapped(
            old_decode_slice,
            new_decode_slice,
            512,
            &|c, seed| {
                use std::ptr::addr_of_mut;
                let mut r = prepare(c, seed, 0x0040_6318);
                arm(c);
                hook(
                    addr_of_mut!(ssx3_ee::s15::OVERRIDE_004072E8),
                    fake_get_bits,
                    prev_cell(fake_get_bits),
                );
                hook(
                    addr_of_mut!(ssx3_ee::s15::OVERRIDE_00407438),
                    fake_next_start_code,
                    prev_cell(fake_next_start_code),
                );
                hook(
                    addr_of_mut!(ssx3_ee::s15::OVERRIDE_004074B8),
                    fake_slice_header_tail,
                    prev_cell(fake_slice_header_tail),
                );
                hook(
                    addr_of_mut!(ssx3_ee::s15::OVERRIDE_00408AF8),
                    fake_ipu_from_dma_start,
                    prev_cell(fake_ipu_from_dma_start),
                );
                hook(
                    addr_of_mut!(ssx3_ee::s15::OVERRIDE_00408988),
                    fake_fetch_ref_blocks,
                    prev_cell(fake_fetch_ref_blocks),
                );
                hook(
                    addr_of_mut!(ssx3_ee::s15::OVERRIDE_00404758),
                    fake_setup_pred_block,
                    prev_cell(fake_setup_pred_block),
                );
                put32(c, HASH, seed.wrapping_mul(0x9e37_79b9) ^ 0x51ce);
                put32(c, HASH + 4, 0);

                fill(c, &mut r, DEC, 0x1200 / 4);
                // The old frame is below `sp`: its uninitialised words read as zero on both sides.
                let sp = c.g[SP][0] as u32;
                for k in 0..0x100u32 / 4 {
                    c.bus.write32(sp.wrapping_sub(0x100) + 4 * k, 0);
                }
                put32(c, DEC + DEC_ERROR, 0);
                put32(c, DEC + DEC_ROW_STRIDE, 1 + (seed / 3) % 6);
                put32(c, DEC + DEC_HEIGHT, 1 + (seed / 5) % 4);
                put32(c, DEC + DEC_MB_STATE, (seed / 7) % 2);
                put32(c, DEC + DEC_ABORT_FLAG, if seed % 3 == 0 { 1 } else { 0 });
                put32(
                    c,
                    DEC + DEC_PICTURE_TYPE,
                    [1u32, 2, 3, 2][(seed % 4) as usize],
                );
                put32(
                    c,
                    DEC + DEC_PICTURE_STRUCTURE,
                    [3u32, 3, 1, 2][((seed / 4) % 4) as usize],
                );
                put32(c, DEC + 0x17c, (seed / 9) % 2); // frame_pred_frame_dct
                put32(c, DEC + 0x180, (seed / 11) % 2); // concealment motion vectors
                put32(c, DEC + 0x848, (seed / 13) % 2); // MPEG-2 flag
                for off in [0x164u32, 0x168, 0x16c, 0x170] {
                    put32(c, DEC + off, (seed / 17 + off) % 4 + 1); // f-codes / r-sizes
                }
                // Frame buffers read by `SetupMacroblock`: pointers into the decoder's own words.
                for off in [0x1c0u32, 0x1d0, 0x1e0] {
                    put32(c, DEC + off, DEC + 0x1100);
                }
                // Scripted leaves.
                let vlc: Vec<u64> = (0..16u32)
                    .map(|i| match (seed / 3 + i * 7) % 7 {
                        0 => 0,
                        1 => 1,
                        2 => 0x1f,
                        3 => 0x0000_0001_0000_0000 | (r.next_u32() as u64 & 0x1f),
                        4 => 0xffff_ffff_ffff_fff0,
                        5 => 0x1a,
                        _ => (r.next_u32() & 0x3f) as u64,
                    })
                    .collect();
                put_script(c, SCRIPT, &vlc, 1);
                put32(c, CFG_VLC_BASE, SCRIPT);
                let peek: Vec<u64> = (0..16u32)
                    .map(|i| {
                        if (seed + i) % 5 == 0 {
                            0
                        } else {
                            1 + (r.next_u32() & 0xff) as u64
                        }
                    })
                    .collect();
                put_script(c, PEEK_SCRIPT, &peek, 1);
                put32(c, CFG_PEEK_BASE, PEEK_SCRIPT);
                put64(
                    c,
                    CFG_WAIT_BDEC_RET,
                    match seed % 11 {
                        0 => 0,
                        1 => 0x0000_0001_0000_0000,
                        _ => 1,
                    },
                );
                put32(
                    c,
                    CFG_UNWIND,
                    if seed % 17 == 0 {
                        1 + (seed / 17) % 14
                    } else {
                        0
                    },
                );
                c.g[A0][0] = high_bits(&mut r, seed) | DEC as u64;
                c.g[A1][0] = match seed % 6 {
                    0 => 0x0000_0001_0000_0003,
                    1 => 0xffff_ffff_ffff_ffff,
                    2 => 1,
                    _ => (2 + (seed / 6) % 9) as u64,
                };
            },
            drop_slice_chain,
            &[],
        );
    }
}
