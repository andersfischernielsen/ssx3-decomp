//! `seg_2fe810_11` (segment loader, libmpeg bit readers, output chain and IPU DMA handlers),
//! native (`docs/plans/single-loop.md`, cluster n31, list `list-n31-seg-seg_2fe810-11`).
//!
//! `libmpeg_GetHeader` (0x00407520) lends a 0x18-byte `stampEvent` block (`op` at +0, `l1` at
//! +8, `l2` at +0x10) to the guest callback chain through `libmpeg_DispatchCallback`
//! (0x00402c30) and reads the callback-written `l1`/`l2` words back into `decState+0x828`/
//! `+0x830`: a lent buffer at a real boundary (a registered guest callback), accepted as an ABI
//! view.
//!
//! `libmpeg_IpuFromDmaHandler` (0x00408ca8) is the DMAC channel 3 handler of
//! `libmpeg_IpuCscDma`. Its transfer state `{cnt, stop, size, addr, n}` is [`CscXfer`], a value of
//! the machine's typed state: [`ipu_from_dma_state`] is the core, [`ipu_from_dma_handler`] the
//! native handler (**the orchestrator must register it** for the entry 0x408ca8 in
//! `game/bx/handlers.rs`, as for `ipu_to_dma_handler`), and the register-level body at
//! 0x408ca8 is a pointer adapter that copies the guest words in and out around the core.
//!
//! Installed bodies keep the decoder state pointer in guest memory and read/write its fields
//! through named offsets. Calls to code that is still register-level go through `call_full`
//! with whole 64-bit argument lanes (the old generated bodies forward whole incoming pointers
//! and `n`); a `gcall`-style truncation would lose the upper lanes. The IPU/DMAC registers are
//! guest MMIO state read/written through `c.lw`/`c.sw`. The bit reader's busy wait advances the
//! clock by the old polling loop's per-poll cost (12 cycles) and delivers due events so the
//! hardware model can finish; it halts after one second of scanlines.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, stale
//! `a1`-`a3` argument words for callees that ignore them, and the private guest-stack scratch
//! of the original functions (none of the installed bodies keeps locals there). Floats: none.
//! Kernel services: none.

use crate::abi::{arg, arg64, set_ret};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::events::{back_edge_unwinds, deliver_event_here, event_due};
use crate::waits::{At, MAX_WAIT, pass};
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::{Cpu, Time};
use ssx3_game_base::scratch::lend;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const LIBMPEG_CALLBACK_NODATA: u32 = 0x0040_2c80;
const LIBMPEG_ERROR: u32 = 0x0040_34a8;
const LIBMPEG_DECODE_SLICES: u32 = 0x0040_60c8;
const LIBMPEG_IPU_WAIT_CMD: u32 = 0x0040_6ec8;
const LIBMPEG_SHOW_BITS: u32 = 0x0040_70f0;
const LIBMPEG_FLUSH_BITS: u32 = 0x0040_71f8;
const LIBMPEG_GET_BITS: u32 = 0x0040_72e8;
const LIBMPEG_NEXT_START_CODE: u32 = 0x0040_7438;
const LIBMPEG_CHECK_OUTPUT_BUFFER: u32 = 0x0040_81d8;
const LIBMPEG_COPY_OUTPUT_RAW: u32 = 0x0040_8278;
const LIBMPEG_COMPUTE_PTS: u32 = 0x0040_8530;
const LIBMPEG_SET_OUTPUT_DONE: u32 = 0x0040_8508;
const LIBMPEG_OUTPUT_FRAME: u32 = 0x0040_86c0;
const LIBMPEG_OUTPUT_FIELD_PAIR: u32 = 0x0040_87d0;
const LIBMPEG_CONVERT_PICTURE_CSC: u32 = 0x0040_9088;
const LIBMPEG_DISPATCH_CALLBACK: u32 = 0x0040_2c30;
const LIBMPEG_SEQUENCE_HEADER: u32 = 0x0040_3620;
const LIBMPEG_PICTURE_HEADER: u32 = 0x0040_7630;
const LIBMPEG_GROUP_OF_PICTURES: u32 = 0x0040_7ad0;

// --- Guest data, tables and MMIO registers. ----------------------------------------------------

/// `libmpeg_ipuCmdTable` (`0x0045_0000 + 0x32c0`), indexed by the top nibble of a command.
const IPU_CMD_TABLE: u32 = 0x0045_32c0;
/// `D_004532E8`: frame-period multipliers indexed by `(flags >> 5) & 0xf`.
const FRAME_PERIOD_TABLE: u32 = 0x0045_32e8;
/// `libmpeg_extensionHandlerTable` (11 parser function pointers).
const EXTENSION_HANDLER_TABLE: u32 = 0x0049_7fe0;
/// `D_00498068` ("odd number of field pictures") and `D_00498088` ("unknown picture structure").
const MPEG_ERR_ODD_FIELD_PICTURE: u32 = 0x0049_8068;
const MPEG_ERR_UNKNOWN_STRUCTURE: u32 = 0x0049_8088;

const IPU_CMD: u32 = 0x1000_2000;
const IPU_CTRL: u32 = 0x1000_2010;
const DMAC_D_STAT: u32 = 0x1000_e010;
const DMAC3_CHCR: u32 = 0x1000_b000;
const DMAC3_MADR: u32 = 0x1000_b010;
const DMAC3_QWC: u32 = 0x1000_b020;
const DMAC4_CHCR: u32 = 0x1000_b400;
const DMAC4_MADR: u32 = 0x1000_b410;
const DMAC4_QWC: u32 = 0x1000_b420;

/// The IPU busy/error bits checked by the bit readers: `(IPU_CTRL & mask) == busy`.
const IPU_BUSY_MASK: u32 = 0x8000_4000;
const IPU_BUSY: u32 = 0x8000_0000;
/// What the old busy-poll loop charged per round; used as waiting time in the native loop.
const WAIT_POLL: Time = Time::from_cycles(12);
const GET_BITS_WAIT_HEAD: u32 = 0x0040_7338;

// MpegDec / internal decoder state offsets.
const MPEG_REFERENCE_STATE: u32 = 0x8;
const MPEG_PTS_OUT: u32 = 0x80;
const MPEG_TIME_SCALE: u32 = 0x88;
const MPEG_OUT_AC: u32 = 0xac;
const MPEG_CSC_FLAG: u32 = 0xb0;
const MPEG_DISPLAY_B4: u32 = 0xb4;
const MPEG_DISPLAY_B8: u32 = 0xb8;
const MPEG_DISPLAY_BC: u32 = 0xbc;
const MPEG_DISPLAY_C0: u32 = 0xc0;
const MPEG_DISPLAY_C4: u32 = 0xc4;
const MPEG_DISPLAY_C8: u32 = 0xc8;
const MPEG_OUT_CC: u32 = 0xcc;
const MPEG_OUT_D0: u32 = 0xd0;
const MPEG_OUTPUT_QUEUE_STATE: u32 = 0xf8;
const MPEG_TIME_STAMP_CURRENT: u32 = 0x118;
const MPEG_PENDING_ERROR: u32 = 0x120;
const MPEG_PICTURE_CODING_TYPE: u32 = 0x150;
const MPEG_PICTURE_STRUCTURE: u32 = 0x174;
const MPEG_FRAME_RECORD_FORWARD: u32 = 0x1b8;
const MPEG_FRAME_RECORD: u32 = 0x1c0;
const MPEG_FRAME_RECORD_BACKWARD: u32 = 0x1c4;
const MPEG_FIELD_RECORD_FORWARD: u32 = 0x1c8;
const MPEG_TOP_FIELD_RECORD: u32 = 0x1d0;
const MPEG_FIELD_RECORD_BACKWARD: u32 = 0x1d4;
const MPEG_FIELD_RECORD_BACKWARD_2: u32 = 0x1d8;
const MPEG_BOTTOM_FIELD_RECORD: u32 = 0x1e0;
const MPEG_FIELD_RECORD_BACKWARD_3: u32 = 0x1e4;
const MPEG_OUTPUT_FLAG: u32 = 0x820;
const MPEG_TOP_WORD: u32 = 0x838;
const MPEG_BITS_LEFT: u32 = 0x83c;
const MPEG_HANDLE: u32 = 0x858;
const MPEG_IPU_TABLE_ENTRY: u32 = 0x818;

// Public MPEG handle fields (`R86C0` / `R87D0`): two sets of (pts, dts, flags) stamps.
const HANDLE_PTS0: u32 = 0x10;
const HANDLE_DTS0: u32 = 0x18;
const HANDLE_FLAGS0: u32 = 0x20;
const HANDLE_PTS1: u32 = 0x28;
const HANDLE_DTS1: u32 = 0x30;
const HANDLE_FLAGS1: u32 = 0x38;

// Picture-record (`B86C0`/`B87D0`) fields.
const RECORD_F10: u32 = 0x10;
const RECORD_STATE: u32 = 0x28;
const RECORD_F44: u32 = 0x44;
const RECORD_F48: u32 = 0x48;
const RECORD_F4C: u32 = 0x4c;
const RECORD_F50: u32 = 0x50;
const RECORD_F54: u32 = 0x54;
const RECORD_F58: u32 = 0x58;
const RECORD_F5C: u32 = 0x5c;
const RECORD_F60: u32 = 0x60;

// Extension / user-data loop event-resume heads.
const EXTENSIONS_ENTRY: u32 = 0x0040_76f8;
const EXTENSIONS_END: u32 = 0x0040_7820;
const EXTENSIONS_EVENT_HEAD: u32 = 0x0040_7798;
const USER_DATA_EVENT_HEAD: u32 = 0x0040_7790;

// `libmpeg_GetHeader`: the loop's event head, the stamp event (`op` 5) and the decoder words.
const GET_HEADER_EVENT_HEAD: u32 = 0x0040_7560;
const STAMP_EVENT_OP: u64 = 5;
const MPEG_STAMP_L1: u32 = 0x828;
const MPEG_STAMP_L2: u32 = 0x830;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn ptr_add(ptr: u32, off: u32) -> u64 {
    sx(ptr.wrapping_add(off))
}

#[inline]
fn ipu_busy(c: &mut Cpu) -> bool {
    (rd32(c, IPU_CTRL) & IPU_BUSY_MASK) == IPU_BUSY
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

// --- 1. libmpeg_GetBits (0x004072e8). ---------------------------------------------------------

/// `int libmpeg_GetBits(MpegDec* d, int n)` (0x4072e8): read and consume `n` bits. First waits
/// for the IPU (raising the needs-data callback every 5002 polls), refills the cached top word
/// when the command cache is empty or fewer than `n` bits remain, shifts out the top `n` bits,
/// then advances the IPU by `n` bits and caches the next top word. `n` is compared as the whole
/// signed 64-bit register the old body used; the low word drives the shifts and commands.
pub fn libmpeg_get_bits(c: &mut Cpu, dec_full: u64, n_full: u64) -> R<u32> {
    let dec = dec_full as u32;
    if ipu_busy(c) {
        let mut wait_count: i32 = 0;
        let started = c.now();
        loop {
            let below = (wait_count as i64) < 5001;
            wait_count = wait_count.wrapping_add(1);
            if !below {
                let handle = c.lw(dec.wrapping_add(MPEG_HANDLE));
                let _ = call_full(c, LIBMPEG_CALLBACK_NODATA, [handle, 0, 0, 0, 0, 0, 0, 0])?;
                wait_count = 0;
            }
            if !ipu_busy(c) {
                break;
            }
            // Let time pass as the old 12-cycle poll loop did, and deliver due events at the
            // loop head; halt rather than spin if the IPU never becomes idle.
            pass(c, WAIT_POLL, At::Head(GET_BITS_WAIT_HEAD));
            if c.now().saturating_sub(started) >= MAX_WAIT {
                (c.hooks.fatal)(c, GET_BITS_WAIT_HEAD, "libmpeg_GetBits: IPU stays busy");
                return Err(Unwound);
            }
        }
    }
    let refill = rd32(c, dec.wrapping_add(MPEG_IPU_TABLE_ENTRY)) != 0
        || (c.lw(dec.wrapping_add(MPEG_BITS_LEFT)) as i64) < (n_full as i64);
    if refill {
        c.sw(IPU_CMD, 0x4000_0000);
        let entry = c.lw(IPU_CMD_TABLE.wrapping_add(4 * 4));
        c.sw(dec.wrapping_add(MPEG_IPU_TABLE_ENTRY), entry);
        let x = call_full(c, LIBMPEG_IPU_WAIT_CMD, [dec_full, 0, 0, 0, 0, 0, 0, 0])?;
        c.sw(dec.wrapping_add(MPEG_TOP_WORD), x as u32 as u64);
    }
    let w_full = n_full | 0x4000_0000;
    c.sw(dec.wrapping_add(MPEG_BITS_LEFT), 0x20);
    let word = rd32(c, dec.wrapping_add(MPEG_TOP_WORD));
    c.sw(IPU_CMD, w_full);
    let table_index = (w_full as u32) >> 28;
    let entry = c.lw(IPU_CMD_TABLE.wrapping_add(table_index << 2));
    let shift = 0x20u32.wrapping_sub(n_full as u32) & 31;
    let bits = word >> shift;
    c.sw(dec.wrapping_add(MPEG_IPU_TABLE_ENTRY), entry);
    let x = call_full(c, LIBMPEG_IPU_WAIT_CMD, [dec_full, 0, 0, 0, 0, 0, 0, 0])?;
    c.sw(dec.wrapping_add(MPEG_TOP_WORD), x as u32 as u64);
    Ok(bits)
}

// --- 2. libmpeg_GetHeader (0x00407520). --------------------------------------------------------

/// The stamp event block lent to the callback chain: `{op, pad, l1, l2}`.
const STAMP_EVENT_BYTES: u32 = 0x18;

/// `int libmpeg_GetHeader(MpegDec* d)` (0x407520): scan start codes and parse each header: the
/// sequence header (0x1b3), the group of pictures (0x1b8) and, on 0x100, the picture header
/// followed by the stamp event to the callback chain; returns the picture coding type
/// (`d+0x150`) after a picture, 0 at the sequence end (0x1b7). Other codes are skipped.
///
/// The stamp event is a 0x18-byte block lent to the callback chain (`op` 5, `l1`/`l2` -1) and
/// read back into `d+0x828`/`+0x830`: an ABI view at a real boundary (the registered guest
/// callback writes it). Events are delivered at the loop's back edge (head 0x407560) after a
/// header or a skipped code; the code compares use the whole 64-bit `v0` of `GetBits`.
pub fn libmpeg_get_header(c: &mut Cpu, dec_full: u64) -> R<u64> {
    let dec = dec_full as u32;
    loop {
        let _ = call_full(c, LIBMPEG_NEXT_START_CODE, [dec_full, 0, 0, 0, 0, 0, 0, 0])?;
        let code = call_full(c, LIBMPEG_GET_BITS, [dec_full, 0x20, 0, 0, 0, 0, 0, 0])?;
        match code {
            0x1b3 => {
                let _ = call_full(c, LIBMPEG_SEQUENCE_HEADER, [dec_full, 0, 0, 0, 0, 0, 0, 0])?;
            }
            0x100 => {
                let _ = call_full(c, LIBMPEG_PICTURE_HEADER, [dec_full, 0, 0, 0, 0, 0, 0, 0])?;
                let cb = c.lw(dec.wrapping_add(MPEG_HANDLE));
                let (l2, l1) = lend(c, STAMP_EVENT_BYTES, |c, ev| -> R<(u64, u64)> {
                    c.sw(ev, STAMP_EVENT_OP);
                    c.sd(ev.wrapping_add(0x10), u64::MAX);
                    c.sd(ev.wrapping_add(8), u64::MAX);
                    let _ =
                        call_full(c, LIBMPEG_DISPATCH_CALLBACK, [cb, sx(ev), 0, 0, 0, 0, 0, 0])?;
                    Ok((c.ld(ev.wrapping_add(0x10)), c.ld(ev.wrapping_add(8))))
                })?;
                c.sd(dec.wrapping_add(MPEG_STAMP_L2), l2);
                c.sd(dec.wrapping_add(MPEG_STAMP_L1), l1);
                return Ok(c.lw(dec.wrapping_add(MPEG_PICTURE_CODING_TYPE)));
            }
            0x1b7 => return Ok(0),
            0x1b8 => {
                let _ = call_full(
                    c,
                    LIBMPEG_GROUP_OF_PICTURES,
                    [dec_full, 0, 0, 0, 0, 0, 0, 0],
                )?;
            }
            _ => {}
        }
        if event_due(c) {
            deliver_event_here(c, GET_HEADER_EVENT_HEAD);
        }
    }
}

// --- 3. libmpeg_ExtensionAndUserData (0x004076f8). ---------------------------------------------

/// `void libmpeg_ExtensionAndUserData(MpegDec* d)` (0x4076f8): skip the 0x1b5 extension and
/// 0x1b2 user-data packets after a header. Extension ids above 10 use handler entry 0. The
/// handler table is snapshotted into a Rust local array; the loop resumes at the old back-edge
/// heads when an event asks to unwind, and returns the last `peekBits` result in `v0`.
pub fn libmpeg_extension_and_user_data(c: &mut Cpu, dec_full: u64) -> R<u64> {
    let mut handlers = [0u32; 11];
    for (k, slot) in handlers.iter_mut().enumerate() {
        *slot = rd32(c, EXTENSION_HANDLER_TABLE.wrapping_add(4 * k as u32));
    }
    let _ = call_full(c, LIBMPEG_NEXT_START_CODE, [dec_full, 0, 0, 0, 0, 0, 0, 0])?;
    loop {
        let start = call_full(c, LIBMPEG_SHOW_BITS, [dec_full, 0x20, 0, 0, 0, 0, 0, 0])?;
        if start == 0x1b5 {
            if back_edge_unwinds(c, EXTENSIONS_EVENT_HEAD) {
                return Err(Unwound);
            }
            let _ = call_full(c, LIBMPEG_FLUSH_BITS, [dec_full, 0x20, 0, 0, 0, 0, 0, 0])?;
            let raw = call_full(c, LIBMPEG_GET_BITS, [dec_full, 4, 0, 0, 0, 0, 0, 0])?;
            let idx = if raw > 10 { 0 } else { raw as usize };
            let target = handlers[idx];
            let _ = call_full(c, target, [dec_full, 0, 0, 0, 0, 0, 0, 0])?;
            let _ = call_full(c, LIBMPEG_NEXT_START_CODE, [dec_full, 0, 0, 0, 0, 0, 0, 0])?;
        } else if start == 0x1b2 {
            if back_edge_unwinds(c, USER_DATA_EVENT_HEAD) {
                return Err(Unwound);
            }
            let _ = call_full(c, LIBMPEG_FLUSH_BITS, [dec_full, 0x20, 0, 0, 0, 0, 0, 0])?;
            let _ = call_full(c, LIBMPEG_NEXT_START_CODE, [dec_full, 0, 0, 0, 0, 0, 0, 0])?;
        } else {
            return Ok(start);
        }
    }
}

// --- 4. libmpeg_DecodePictureSlices (0x00407dc0). ----------------------------------------------

/// `int libmpeg_DecodePictureSlices(MpegDec* d)` (0x407dc0): choose the picture record for the
/// picture structure (`3` frame, `1` top field, `2` bottom field; any other reports
/// `D_00498088` and uses the frame record), report and clear a pending field error when a frame
/// follows a field, decode the slices and mark the record decoded (+0x28) on success.
pub fn libmpeg_decode_picture_slices(c: &mut Cpu, dec_full: u64) -> R<u32> {
    let dec = dec_full as u32;
    let mut state = rd32(c, dec.wrapping_add(MPEG_PICTURE_STRUCTURE));
    if state == 3 && rd32(c, dec.wrapping_add(MPEG_PENDING_ERROR)) != 0 {
        let _ = call_full(
            c,
            LIBMPEG_ERROR,
            [dec_full, sx(MPEG_ERR_ODD_FIELD_PICTURE), 0, 0, 0, 0, 0, 0],
        )?;
        c.sw(dec.wrapping_add(MPEG_PENDING_ERROR), 0);
        state = rd32(c, dec.wrapping_add(MPEG_PICTURE_STRUCTURE));
    }
    let pic_record = match state {
        3 => rd32(c, dec.wrapping_add(MPEG_FRAME_RECORD)),
        1 => rd32(c, dec.wrapping_add(MPEG_TOP_FIELD_RECORD)),
        2 => rd32(c, dec.wrapping_add(MPEG_BOTTOM_FIELD_RECORD)),
        _ => {
            let rec = rd32(c, dec.wrapping_add(MPEG_FRAME_RECORD));
            let _ = call_full(
                c,
                LIBMPEG_ERROR,
                [dec_full, sx(MPEG_ERR_UNKNOWN_STRUCTURE), 0, 0, 0, 0, 0, 0],
            )?;
            rec
        }
    };
    let decoded = call_full(c, LIBMPEG_DECODE_SLICES, [dec_full, 0, 0, 0, 0, 0, 0, 0])?;
    if decoded != 0 {
        c.sw(pic_record.wrapping_add(RECORD_STATE), 1);
    }
    Ok(decoded as u32)
}

// --- 5. libmpeg_OutputPicture (0x00407e90). ----------------------------------------------------

/// `void libmpeg_OutputPicture(MpegDec* d, int n, int flag)` (0x407e90): when `flag` is set,
/// output the picture due (a frame for a frame picture, a field pair otherwise; the records are
/// chosen from the picture coding type), then move the queued time-stamp state from 1 to 2.
/// Returns the 1 or 2 the old body leaves in `v0`.
pub fn libmpeg_output_picture(c: &mut Cpu, dec_full: u64, n_full: u64, flag_full: u64) -> R<u64> {
    let dec = dec_full as u32;
    if flag_full != 0 {
        let structure = rd32(c, dec.wrapping_add(MPEG_PICTURE_STRUCTURE));
        let coding = rd32(c, dec.wrapping_add(MPEG_PICTURE_CODING_TYPE));
        if structure == 3 {
            let first = if coding == 3 {
                c.lw(dec.wrapping_add(MPEG_FRAME_RECORD_BACKWARD))
            } else {
                c.lw(dec.wrapping_add(MPEG_FRAME_RECORD_FORWARD))
            };
            let n_minus_one = sx((n_full as u32).wrapping_sub(1));
            let _ = call_full(
                c,
                LIBMPEG_OUTPUT_FRAME,
                [dec_full, first, n_minus_one, n_full, 0, 0, 0, 0],
            )?;
        } else {
            let (first_off, second_off) = if coding == 3 {
                (MPEG_FIELD_RECORD_BACKWARD, MPEG_FIELD_RECORD_BACKWARD_3)
            } else {
                (MPEG_FIELD_RECORD_FORWARD, MPEG_FIELD_RECORD_BACKWARD_2)
            };
            let first = c.lw(dec.wrapping_add(first_off));
            let second = c.lw(dec.wrapping_add(second_off));
            let n_minus_one = sx((n_full as u32).wrapping_sub(1));
            let _ = call_full(
                c,
                LIBMPEG_OUTPUT_FIELD_PAIR,
                [dec_full, first, second, n_minus_one, 0, 0, 0, 0],
            )?;
        }
    }
    let queue_state = c.lw(dec.wrapping_add(MPEG_OUTPUT_QUEUE_STATE));
    if queue_state == 1 {
        c.sw(dec.wrapping_add(MPEG_OUTPUT_QUEUE_STATE), 2);
        Ok(2)
    } else {
        Ok(1)
    }
}

// --- 6. libmpeg_SetOutputDone (0x00408508). ----------------------------------------------------

/// `void libmpeg_SetOutputDone(MpegDec* d)` (0x408508): when the reference state (+0x8) is not
/// 2, set it to 2 and copy the current stamp (+0x118) to +0xac; then set the output flag +0x820.
/// Returns the 1 the old body leaves in `v0`.
pub fn libmpeg_set_output_done(c: &mut Cpu, dec: u32) -> R<u32> {
    if rd32(c, dec.wrapping_add(MPEG_REFERENCE_STATE)) != 2 {
        let stamp = c.lw(dec.wrapping_add(MPEG_TIME_STAMP_CURRENT));
        c.sw(dec.wrapping_add(MPEG_REFERENCE_STATE), 2);
        c.sw(dec.wrapping_add(MPEG_OUT_AC), stamp);
    }
    c.sw(dec.wrapping_add(MPEG_OUTPUT_FLAG), 1);
    Ok(1)
}

// --- 7. libmpeg_OutputFrame (0x004086c0). ------------------------------------------------------

/// `void libmpeg_OutputFrame(MpegDec* d, PicRecord* rec, int n)` (0x4086c0): compute the
/// picture's time stamps into the public handle, copy its stamps and display fields into the
/// decoder state, check the output buffer and, when the record is decoded (+0x28 == 1),
/// convert or copy it and report the output done. Returns the whole `v0` the old body leaves
/// (1 on the early exits, the tail `libmpeg_SetOutputDone` answer otherwise).
pub fn libmpeg_output_frame(c: &mut Cpu, dec_full: u64, rec_full: u64) -> R<u64> {
    let dec = dec_full as u32;
    let rec = rec_full as u32;
    let handle = rd32(c, dec.wrapping_add(MPEG_HANDLE));
    let _ = call_full(
        c,
        LIBMPEG_COMPUTE_PTS,
        [
            dec_full,
            rec_full,
            ptr_add(handle, HANDLE_PTS0),
            ptr_add(handle, HANDLE_DTS0),
            ptr_add(handle, HANDLE_FLAGS0),
            0,
            0,
            0,
        ],
    )?;
    let h2 = rd32(c, dec.wrapping_add(MPEG_HANDLE));
    let flags = c.ld(h2.wrapping_add(HANDLE_FLAGS0));
    let pts_word = rd32(c, h2.wrapping_add(HANDLE_PTS0));
    let shifted = (((flags << 27) as i64 >> 32) as u64) & 0xf;
    let table_at = FRAME_PERIOD_TABLE.wrapping_add((shifted as u32) << 2);
    c.sw(dec.wrapping_add(MPEG_PTS_OUT), pts_word as u64);
    let f5c = rd32(c, rec.wrapping_add(RECORD_F5C));
    let scale = c.lwu(table_at);
    c.sw(dec.wrapping_add(MPEG_OUT_CC), f5c as u64);
    c.sd(dec.wrapping_add(MPEG_TIME_SCALE), scale);
    let f60 = rd32(c, rec.wrapping_add(RECORD_F60));
    c.sw(dec.wrapping_add(MPEG_OUT_D0), f60 as u64);
    let disp_b4 = rd32(c, rec.wrapping_add(RECORD_F44)) as u64;
    c.sw(dec.wrapping_add(MPEG_DISPLAY_B4), disp_b4);
    let disp_b8 = rd32(c, rec.wrapping_add(RECORD_F48)) as u64;
    c.sw(dec.wrapping_add(MPEG_DISPLAY_B8), disp_b8);
    let disp_bc = rd32(c, rec.wrapping_add(RECORD_F4C)) as u64;
    c.sw(dec.wrapping_add(MPEG_DISPLAY_BC), disp_bc);
    let disp_c0 = rd32(c, rec.wrapping_add(RECORD_F50)) as u64;
    c.sw(dec.wrapping_add(MPEG_DISPLAY_C0), disp_c0);
    let disp_c4 = rd32(c, rec.wrapping_add(RECORD_F54)) as u64;
    c.sw(dec.wrapping_add(MPEG_DISPLAY_C4), disp_c4);
    let disp_c8 = rd32(c, rec.wrapping_add(RECORD_F58)) as u64;
    c.sw(dec.wrapping_add(MPEG_DISPLAY_C8), disp_c8);
    let checked = call_full(
        c,
        LIBMPEG_CHECK_OUTPUT_BUFFER,
        [dec_full, rec_full, 0, 0, 0, 0, 0, 0],
    )?;
    if checked == 0 {
        return Ok(1);
    }
    if rd32(c, rec.wrapping_add(RECORD_STATE)) != 1 {
        return Ok(1);
    }
    let csc = rd32(c, dec.wrapping_add(MPEG_CSC_FLAG));
    if csc == 0 {
        let _ = call_full(
            c,
            LIBMPEG_COPY_OUTPUT_RAW,
            [dec_full, rec_full, 0, 0, 0, 0, 0, 0],
        )?;
    } else {
        let _ = call_full(
            c,
            LIBMPEG_CONVERT_PICTURE_CSC,
            [dec_full, rec_full, 0, 0, 0, 0, 0, 0],
        )?;
    }
    call_full(c, LIBMPEG_SET_OUTPUT_DONE, [dec_full, 0, 0, 0, 0, 0, 0, 0])
}

// --- 8. libmpeg_OutputFieldPair (0x004087d0). --------------------------------------------------

/// `void libmpeg_OutputFieldPair(MpegDec* d, PicRecord* rec1, PicRecord* rec2)` (0x4087d0):
/// output the two fields of an interlaced picture in display order (structure 2 keeps `rec1`
/// first and sets the top-field-first bit 0x40 in both flag words), compute both fields' time
/// stamps into the public handle, copy display fields, and when the buffer fits and both
/// records are decoded double the field row word around the conversion/copy and report done.
/// Returns the whole `v0` the old body leaves (1, or the second record's state word low word
/// sign-extended when only that record is not ready, or the tail `libmpeg_SetOutputDone` answer).
pub fn libmpeg_output_field_pair(
    c: &mut Cpu,
    dec_full: u64,
    rec1_full: u64,
    rec2_full: u64,
) -> R<u64> {
    let dec = dec_full as u32;
    let (first, second, top_flag) = if rd32(c, dec.wrapping_add(MPEG_PICTURE_STRUCTURE)) == 2 {
        (rec1_full, rec2_full, 0x40u64)
    } else {
        (rec2_full, rec1_full, 0u64)
    };
    let handle = rd32(c, dec.wrapping_add(MPEG_HANDLE));
    let _ = call_full(
        c,
        LIBMPEG_COMPUTE_PTS,
        [
            dec_full,
            first,
            ptr_add(handle, HANDLE_PTS0),
            ptr_add(handle, HANDLE_DTS0),
            ptr_add(handle, HANDLE_FLAGS0),
            0,
            0,
            0,
        ],
    )?;
    let h2 = rd32(c, dec.wrapping_add(MPEG_HANDLE));
    let pts0 = rd32(c, h2.wrapping_add(HANDLE_PTS0));
    let second_pts = ptr_add(h2, HANDLE_PTS1);
    let second_dts = ptr_add(h2, HANDLE_DTS1);
    let second_flags = ptr_add(h2, HANDLE_FLAGS1);
    c.sd(dec.wrapping_add(MPEG_TIME_SCALE), 1);
    c.sw(dec.wrapping_add(MPEG_PTS_OUT), pts0 as u64);
    let _ = call_full(
        c,
        LIBMPEG_COMPUTE_PTS,
        [
            dec_full,
            second,
            second_pts,
            second_dts,
            second_flags,
            0,
            0,
            0,
        ],
    )?;
    let h3 = rd32(c, dec.wrapping_add(MPEG_HANDLE));
    let first32 = first as u32;
    let second32 = second as u32;
    let pts1 = rd32(c, h3.wrapping_add(HANDLE_PTS1));
    c.sd(dec.wrapping_add(MPEG_TIME_SCALE), 1);
    c.sw(dec.wrapping_add(MPEG_PTS_OUT), pts1 as u64);
    let flags0 = c.ld(h3.wrapping_add(HANDLE_FLAGS0));
    let f5c = rd32(c, first32.wrapping_add(RECORD_F5C));
    let flags0 = flags0 | top_flag;
    let flags1 = c.ld(h3.wrapping_add(HANDLE_FLAGS1));
    c.sw(dec.wrapping_add(MPEG_OUT_CC), f5c as u64);
    c.sd(h3.wrapping_add(HANDLE_FLAGS0), flags0);
    let flags1 = flags1 | top_flag;
    let f60 = rd32(c, first32.wrapping_add(RECORD_F60));
    c.sd(h3.wrapping_add(HANDLE_FLAGS1), flags1);
    c.sw(dec.wrapping_add(MPEG_OUT_D0), f60 as u64);
    let disp_b4 = rd32(c, first32.wrapping_add(RECORD_F44)) as u64;
    c.sw(dec.wrapping_add(MPEG_DISPLAY_B4), disp_b4);
    let disp_b8 = rd32(c, second32.wrapping_add(RECORD_F48)) as u64;
    c.sw(dec.wrapping_add(MPEG_DISPLAY_B8), disp_b8);
    let disp_c0 = rd32(c, first32.wrapping_add(RECORD_F50)) as u64;
    c.sw(dec.wrapping_add(MPEG_DISPLAY_C0), disp_c0);
    let disp_c4 = rd32(c, second32.wrapping_add(RECORD_F54)) as u64;
    c.sw(dec.wrapping_add(MPEG_DISPLAY_C4), disp_c4);
    let checked = call_full(
        c,
        LIBMPEG_CHECK_OUTPUT_BUFFER,
        [dec_full, rec1_full, 0, 0, 0, 0, 0, 0],
    )?;
    if checked == 0 {
        return Ok(1);
    }
    let rec1 = rec1_full as u32;
    let rec2 = rec2_full as u32;
    if rd32(c, rec1.wrapping_add(RECORD_STATE)) != 1 {
        return Ok(1);
    }
    let state2 = c.lw(rec2.wrapping_add(RECORD_STATE));
    if state2 != 1 {
        return Ok(state2);
    }
    let doubled = sx(rd32(c, rec1.wrapping_add(RECORD_F10)) << 1);
    c.sw(rec1.wrapping_add(RECORD_F10), doubled);
    let csc = rd32(c, dec.wrapping_add(MPEG_CSC_FLAG));
    if csc == 0 {
        let _ = call_full(
            c,
            LIBMPEG_COPY_OUTPUT_RAW,
            [dec_full, rec1_full, 0, 0, 0, 0, 0, 0],
        )?;
    } else {
        let _ = call_full(
            c,
            LIBMPEG_CONVERT_PICTURE_CSC,
            [dec_full, rec1_full, 0, 0, 0, 0, 0, 0],
        )?;
    }
    let after = rd32(c, rec1.wrapping_add(RECORD_F10));
    let halved = sx(((after as i32) >> 1) as u32);
    c.sw(rec1.wrapping_add(RECORD_F10), halved);
    call_full(c, LIBMPEG_SET_OUTPUT_DONE, [dec_full, 0, 0, 0, 0, 0, 0, 0])
}

// --- 9. libmpeg_IpuFromDmaHandler (0x00408ca8). -----------------------------------------------

/// The transfer state of `libmpeg_IpuCscDma` and its channel 3 chunk handler
/// ([`ipu_from_dma_handler`]): chunks done, stop flag, macroblock quadwords left, next address and
/// the chunk count. Was a `0x14`-byte struct on `IpuCscDma`'s stack (`cnt` +0, `stop` +4,
/// `size` +8, `addr` +0xc, `n` +0x10) reached through the handler argument; every word is the raw
/// 32-bit guest word (the compares are signed).
#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub struct CscXfer {
    pub cnt: u32,
    pub stop: u32,
    pub size: u32,
    pub addr: u32,
    pub n: u32,
}

/// The core of `libmpeg_IpuFromDmaHandler` (0x408ca8): acknowledge the channel-3 interrupt,
/// count the finished chunk, stop when the channel is still busy, and otherwise queue the next
/// 0x3ff-quadword chunk or the remaining data on the last chunk. The register-level body's final
/// `ei` is the kernel's (or [`libmpeg_ipu_from_dma`]'s) job.
pub fn ipu_from_dma_state(c: &mut Cpu, x: &mut CscXfer) {
    c.sw(DMAC_D_STAT, 8);
    x.cnt = x.cnt.wrapping_add(1);
    let busy = rd32(c, DMAC3_QWC) != 0 || (rd32(c, DMAC3_CHCR) & 0x100) != 0;
    if busy {
        x.stop = 1;
        return;
    }
    // Chunk start: a full 0x3ff-quadword chunk while the chunk count is below the last chunk
    // index, the remaining macros on the last one, nothing past it (signed compares).
    let last = x.n.wrapping_sub(1) as i32;
    let count = x.cnt as i32;
    if count < last {
        c.sw(DMAC3_MADR, x.addr as u64);
        c.sw(DMAC3_QWC, 0xffc0);
        c.sw(DMAC3_CHCR, 0x100);
        c.sw(IPU_CMD, 0x7000_03ff);
        x.addr = x.addr.wrapping_add(0x000f_fc00) & 0x0fff_ffff;
        return;
    }
    if count != last {
        return;
    }
    x.size = x
        .size
        .wrapping_sub(x.cnt.wrapping_shl(10).wrapping_sub(x.cnt));
    c.sw(DMAC3_MADR, x.addr as u64);
    c.sw(DMAC3_QWC, x.size.wrapping_shl(6) as u64);
    c.sw(DMAC3_CHCR, 0x100);
    c.sw(IPU_CMD, (x.size | 0x7000_0000) as u64);
}

/// The native DMAC channel 3 handler of `libmpeg_IpuCscDma` (entry 0x408ca8, argument ignored):
/// [`ipu_from_dma_state`] on the machine's [`CscXfer`]; returns 0.
pub fn ipu_from_dma_handler(c: &mut Cpu, _cause: u32, _arg: u32) -> u32 {
    let mut x = *c.state::<CscXfer>();
    ipu_from_dma_state(c, &mut x);
    *c.state::<CscXfer>() = x;
    0
}

/// `int libmpeg_IpuFromDmaHandler(int channel, XferState* x)` (0x408ca8): the pointer form of
/// [`ipu_from_dma_state`] for register-level callers: the guest words `x[0..5]` are copied into
/// a [`CscXfer`] and the changed ones written back. Returns 0.
pub fn libmpeg_ipu_from_dma(c: &mut Cpu, x: u32) -> R<u32> {
    let mut st = CscXfer {
        cnt: rd32(c, x),
        stop: rd32(c, x.wrapping_add(4)),
        size: rd32(c, x.wrapping_add(8)),
        addr: rd32(c, x.wrapping_add(0xc)),
        n: rd32(c, x.wrapping_add(0x10)),
    };
    let before = st;
    ipu_from_dma_state(c, &mut st);
    c.sw(x, st.cnt as u64);
    if st.stop != before.stop {
        c.sw(x.wrapping_add(4), st.stop as u64);
    }
    if st.size != before.size {
        c.sw(x.wrapping_add(8), st.size as u64);
    }
    if st.addr != before.addr {
        c.sw(x.wrapping_add(0xc), st.addr as u64);
    }
    c.ei();
    Ok(0)
}

// --- 10. libmpeg_IpuToDmaHandler (0x00408fb0). -------------------------------------------------

/// `int libmpeg_IpuToDmaHandler(int channel, XferState* x)` (0x408fb0): acknowledge the
/// channel-4 interrupt; send the next chunk of at most 0xffff quadwords and advance the count
/// and address, or return 1 when nothing is left.
pub fn libmpeg_ipu_to_dma(c: &mut Cpu, x: u32) -> R<u32> {
    c.sw(DMAC_D_STAT, 0x10);
    let n_full = c.lw(x);
    if n_full == 0 {
        c.ei();
        return Ok(1);
    }
    if 0xffffu64 < n_full {
        let addr = c.lw(x.wrapping_add(4));
        c.sw(DMAC4_MADR, addr);
        c.sw(DMAC4_QWC, 0xffff);
        c.sw(DMAC4_CHCR, 0x101);
        let next_addr = (rd32(c, x.wrapping_add(4)).wrapping_add(0x000f_fff0)) & 0x0fff_ffff;
        let next_count = rd32(c, x).wrapping_sub(0xffff);
        c.sw(x, sx(next_count));
        c.sw(x.wrapping_add(4), sx(next_addr));
    } else {
        let addr = c.lw(x.wrapping_add(4));
        c.sw(DMAC4_MADR, addr);
        let count = c.lw(x);
        c.sw(DMAC4_QWC, count);
        c.sw(DMAC4_CHCR, 0x101);
        c.sw(x, 0);
    }
    c.ei();
    Ok(0)
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u32(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_whole(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_libmpeg_get_bits(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = libmpeg_get_bits(c, arg64(c, 0), arg64(c, 1));
    done_u32(c, ra, r);
}

fn a_libmpeg_get_header(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = libmpeg_get_header(c, arg64(c, 0));
    done_whole(c, ra, r);
}

fn a_libmpeg_extension_and_user_data(c: &mut Cpu) {
    if c.pc != EXTENSIONS_ENTRY {
        let pc = c.pc;
        c.jump_out(pc, EXTENSIONS_ENTRY, EXTENSIONS_END);
        return;
    }
    let ra = c.g[RA][0];
    let r = libmpeg_extension_and_user_data(c, arg64(c, 0));
    done_whole(c, ra, r);
}

fn a_libmpeg_decode_picture_slices(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = libmpeg_decode_picture_slices(c, arg64(c, 0));
    done_u32(c, ra, r);
}

fn a_libmpeg_output_picture(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = libmpeg_output_picture(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_whole(c, ra, r);
}

fn a_libmpeg_set_output_done(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = libmpeg_set_output_done(c, arg(c, 0));
    done_u32(c, ra, r);
}

fn a_libmpeg_output_frame(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = libmpeg_output_frame(c, arg64(c, 0), arg64(c, 1));
    done_whole(c, ra, r);
}

fn a_libmpeg_output_field_pair(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = libmpeg_output_field_pair(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_whole(c, ra, r);
}

fn a_libmpeg_ipu_from_dma(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = libmpeg_ipu_from_dma(c, arg(c, 1));
    done_u32(c, ra, r);
}

fn a_libmpeg_ipu_to_dma(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = libmpeg_ipu_to_dma(c, arg(c, 1));
    done_u32(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0040_72e8, a_libmpeg_get_bits, "libmpeg_GetBits"),
    (0x0040_7520, a_libmpeg_get_header, "libmpeg_GetHeader"),
    (
        0x0040_76f8,
        a_libmpeg_extension_and_user_data,
        "libmpeg_ExtensionAndUserData",
    ),
    (
        0x0040_7dc0,
        a_libmpeg_decode_picture_slices,
        "libmpeg_DecodePictureSlices",
    ),
    (
        0x0040_7e90,
        a_libmpeg_output_picture,
        "libmpeg_OutputPicture",
    ),
    (
        0x0040_8508,
        a_libmpeg_set_output_done,
        "libmpeg_SetOutputDone",
    ),
    (0x0040_86c0, a_libmpeg_output_frame, "libmpeg_OutputFrame"),
    (
        0x0040_87d0,
        a_libmpeg_output_field_pair,
        "libmpeg_OutputFieldPair",
    ),
    (
        0x0040_8ca8,
        a_libmpeg_ipu_from_dma,
        "libmpeg_IpuFromDmaHandler",
    ),
    (0x0040_8fb0, a_libmpeg_ipu_to_dma, "libmpeg_IpuToDmaHandler"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::vectors::{self, Digest};
    use crate::difftest::{DATA, Rng, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, V0};
    use ssx3_ee_rt::cpu::sx;
    use std::ptr::addr_of_mut;

    /// This module's gate word and magic (`target/gate/native/n31/gates.tsv`).
    const GATE: u32 = DATA + 0x4640;
    const MAGIC: u32 = 0x5e31_0022;

    // Private fixture range: DATA + 0x174_0000 .. DATA + 0x178_0000.
    const FIX: u32 = DATA + 0x174_0000;
    const RESULT: u32 = FIX;
    const ALT_HANDLE_PTR: u32 = FIX + 0x40;
    const CHECK_ANSWER: u32 = FIX + 0x44;
    const JOURNAL: u32 = FIX + 0x50;
    const ARGS_LOG: u32 = FIX + 0xb0;
    const COUNTERS: u32 = FIX + 0x100;
    const SHOW_SEQ: u32 = FIX + 0x200;
    const BITS_SEQ: u32 = FIX + 0x300;
    const MAILBOX: u32 = FIX + 0x400;
    const DEC: u32 = FIX + 0x1000;
    const HANDLE0_BASE: u32 = FIX + 0x3000;
    const HANDLE1_BASE: u32 = FIX + 0x4000;
    const REC_BASE: u32 = FIX + 0x5000;
    const XFER: u32 = FIX + 0x6000;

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
        c.bus.write64(RESULT, 0);
        install_fakes();
        c.bus.write32(GATE, MAGIC);
        for off in [0u32, 4, 8, 0xc, 0x10] {
            c.bus.write32(COUNTERS + off, 0);
        }
        r
    }

    // --- Shared gated fakes. -------------------------------------------------------------------

    fn fake_callback_nodata(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_callback_nodata),
                ssx3_ee::s15::f_00402c80__generated,
            );
        }
        // Clearing the IPU (RST) makes the polling loop finish after this callback.
        c.bus.write32(0x1000_2010, 0x4000_0000);
        c.bus.write32(ARGS_LOG + 0x20, (c.g[A0][0] >> 32) as u32);
        c.g[V0][0] = sx(1);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_ipu_wait_cmd(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_ipu_wait_cmd),
                ssx3_ee::s15::f_00406ec8__generated,
            );
        }
        c.bus.write32(ARGS_LOG, (c.g[A0][0] >> 32) as u32);
        let ans = c.bus.read32(MAILBOX);
        c.g[V0][0] = sx(ans);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_error(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_error),
                ssx3_ee::s15::f_004034a8__generated,
            );
        }
        c.bus.write32(ARGS_LOG + 4, (c.g[A0][0] >> 32) as u32);
        c.bus.write32(ARGS_LOG + 8, (c.g[A1][0] >> 32) as u32);
        c.g[V0][0] = sx(0);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_decode_slices(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_decode_slices),
                ssx3_ee::s15::f_004060c8__generated,
            );
        }
        c.bus.write32(ARGS_LOG, (c.g[A0][0] >> 32) as u32);
        let ans = c.bus.read32(MAILBOX + 4);
        c.g[V0][0] = sx(ans);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_output_frame(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_output_frame),
                ssx3_ee::s15::f_004086c0__generated,
            );
        }
        for (k, r) in [A0, A1, A2, A3].into_iter().enumerate() {
            c.bus
                .write32(ARGS_LOG + 4 * k as u32, (c.g[r][0] >> 32) as u32);
        }
        c.g[V0][0] = sx(0);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_output_field_pair(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_output_field_pair),
                ssx3_ee::s15::f_004087d0__generated,
            );
        }
        for (k, r) in [A0, A1, A2, A3].into_iter().enumerate() {
            c.bus
                .write32(ARGS_LOG + 4 * k as u32, (c.g[r][0] >> 32) as u32);
        }
        c.g[V0][0] = sx(0);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_set_output_done(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_set_output_done),
                ssx3_ee::s15::f_00408508__generated,
            );
        }
        c.bus.write32(ARGS_LOG + 0x24, (c.g[A0][0] >> 32) as u32);
        c.g[V0][0] = sx(1);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_compute_pts(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_compute_pts),
                ssx3_ee::s15::f_00408530__generated,
            );
        }
        let a0 = c.g[A0][0];
        let a1 = c.g[A1][0];
        let a2 = c.g[A2][0] as u32;
        let a3 = c.g[A3][0] as u32;
        let t0 = c.g[T0][0] as u32;
        let n = c.bus.read32(COUNTERS + 0x10);
        c.bus.write32(COUNTERS + 0x10, n + 1);
        if n < 8 {
            let base = JOURNAL + 12 * n;
            c.bus.write32(base, t0);
            c.bus.write32(base + 4, (a1 >> 32) as u32);
            c.bus.write32(base + 8, (a0 >> 32) as u32);
        }
        let pts = 0xaaaa_bbbb_0000_0000u64 | (a1 as u32 as u64);
        let dts = 0xcccc_dddd_0000_0000u64 | ((a0 as u32 as u64) & 0xffff);
        let flags =
            0x1234_5678_0000_0000u64 | ((((t0 >> 4) as u64) & 0xf) << 5) | ((a2 as u64) & 0x1f);
        c.sd(a2, pts);
        c.sd(a3, dts);
        c.sd(t0, flags);
        let alt = c.bus.read32(ALT_HANDLE_PTR);
        c.sw((a0 as u32).wrapping_add(MPEG_HANDLE), alt as u64);
        c.g[V0][0] = flags;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_check_output_buffer(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_check_output_buffer),
                ssx3_ee::s15::f_004081d8__generated,
            );
        }
        c.bus.write32(ARGS_LOG + 0x10, (c.g[A0][0] >> 32) as u32);
        c.bus.write32(ARGS_LOG + 0x14, (c.g[A1][0] >> 32) as u32);
        let ans = c.bus.read32(CHECK_ANSWER);
        c.g[V0][0] = sx(ans);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_convert_picture_csc(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_convert_picture_csc),
                ssx3_ee::s15::f_00409088__generated,
            );
        }
        c.bus.write32(ARGS_LOG + 0x18, (c.g[A0][0] >> 32) as u32);
        c.bus.write32(ARGS_LOG + 0x1c, (c.g[A1][0] >> 32) as u32);
        c.g[V0][0] = sx(0);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_copy_output_raw(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_copy_output_raw),
                ssx3_ee::s15::f_00408278__generated,
            );
        }
        c.bus.write32(ARGS_LOG + 0x18, (c.g[A0][0] >> 32) as u32);
        c.bus.write32(ARGS_LOG + 0x1c, (c.g[A1][0] >> 32) as u32);
        c.g[V0][0] = sx(0);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_next_start_code(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_next_start_code),
                ssx3_ee::s15::f_00407438__generated,
            );
        }
        c.bus.write32(ARGS_LOG, (c.g[A0][0] >> 32) as u32);
        c.g[V0][0] = sx(0);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_show_bits(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_show_bits),
                ssx3_ee::s15::f_004070f0__generated,
            );
        }
        c.bus.write32(ARGS_LOG + 4, (c.g[A0][0] >> 32) as u32);
        let n = c.bus.read32(COUNTERS);
        let val = if n < 16 {
            c.bus.read32(SHOW_SEQ + 4 * n)
        } else {
            c.bus.read32(SHOW_SEQ + 0x40)
        };
        c.bus.write32(COUNTERS, n + 1);
        c.g[V0][0] = sx(val);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_flush_bits(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_flush_bits),
                ssx3_ee::s15::f_004071f8__generated,
            );
        }
        c.bus.write32(ARGS_LOG + 8, (c.g[A0][0] >> 32) as u32);
        c.g[V0][0] = sx(0);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_get_bits(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_get_bits),
                ssx3_ee::s15::f_004072e8__generated,
            );
        }
        c.bus.write32(ARGS_LOG + 0x28, (c.g[A0][0] >> 32) as u32);
        let n = c.bus.read32(COUNTERS + 4);
        let val = if n < 16 {
            c.bus.read32(BITS_SEQ + 4 * n)
        } else {
            c.bus.read32(BITS_SEQ + 0x40)
        };
        c.bus.write32(COUNTERS + 4, n + 1);
        c.g[V0][0] = sx(val);
        c.pc = c.g[RA][0] as u32;
    }

    /// Stamp event words the fixture's `DispatchCallback` writes (`l1` at +0, `l2` at +8).
    const STAMP_MAIL: u32 = MAILBOX + 0x10;
    /// What the dispatch fake saw: the event `op` (u32), `l1` and `l2` as lent (u64 each).
    const STAMP_SEEN: u32 = FIX + 0x20;

    macro_rules! leaf_fake {
        ($name:ident, $gen:ident) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c, prev_cell($name), ssx3_ee::s15::$gen);
                }
                c.g[V0][0] = sx(0);
                c.pc = c.g[RA][0] as u32;
            }
        };
    }
    leaf_fake!(fake_sequence_header, f_00403620__generated);
    leaf_fake!(fake_picture_header, f_00407630__generated);
    leaf_fake!(fake_group_of_pictures, f_00407ad0__generated);

    /// `libmpeg_DispatchCallback` for the stamp event: records the lent block and writes the
    /// callback's `l1`/`l2` answers into it.
    fn fake_dispatch_callback(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_dispatch_callback),
                ssx3_ee::s15::f_00402c30__generated,
            );
        }
        let ev = c.g[A1][0] as u32;
        let op = c.bus.read32(ev);
        c.bus.write32(STAMP_SEEN, op);
        let (l1, l2) = (c.bus.read64(ev + 8), c.bus.read64(ev + 0x10));
        c.bus.write64(STAMP_SEEN + 8, l1);
        c.bus.write64(STAMP_SEEN + 0x10, l2);
        let (m1, m2) = (c.bus.read64(STAMP_MAIL), c.bus.read64(STAMP_MAIL + 8));
        c.bus.write64(ev + 8, m1);
        c.bus.write64(ev + 0x10, m2);
        c.g[V0][0] = sx(0);
        c.pc = c.g[RA][0] as u32;
    }

    fn install_fakes() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_00403620),
                fake_sequence_header,
                prev_cell(fake_sequence_header),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_00407630),
                fake_picture_header,
                prev_cell(fake_picture_header),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_00407AD0),
                fake_group_of_pictures,
                prev_cell(fake_group_of_pictures),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_00402C30),
                fake_dispatch_callback,
                prev_cell(fake_dispatch_callback),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_00402C80),
                fake_callback_nodata,
                prev_cell(fake_callback_nodata),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_00406EC8),
                fake_ipu_wait_cmd,
                prev_cell(fake_ipu_wait_cmd),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_004034A8),
                fake_error,
                prev_cell(fake_error),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_004060C8),
                fake_decode_slices,
                prev_cell(fake_decode_slices),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_004086C0),
                fake_output_frame,
                prev_cell(fake_output_frame),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_004087D0),
                fake_output_field_pair,
                prev_cell(fake_output_field_pair),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_00408508),
                fake_set_output_done,
                prev_cell(fake_set_output_done),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_00408530),
                fake_compute_pts,
                prev_cell(fake_compute_pts),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_004081D8),
                fake_check_output_buffer,
                prev_cell(fake_check_output_buffer),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_00409088),
                fake_convert_picture_csc,
                prev_cell(fake_convert_picture_csc),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_00408278),
                fake_copy_output_raw,
                prev_cell(fake_copy_output_raw),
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
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_004072E8),
                fake_get_bits,
                prev_cell(fake_get_bits),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_00407438),
                fake_next_start_code,
                prev_cell(fake_next_start_code),
            );
        });
    }

    // --- Pair wrappers. ------------------------------------------------------------------------

    macro_rules! pair_value {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
        };
    }

    pair_value!(
        old_get_bits,
        new_get_bits,
        ssx3_ee::s15::f_004072e8__generated,
        a_libmpeg_get_bits
    );
    pair_value!(
        old_get_header,
        new_get_header,
        ssx3_ee::s15::f_00407520__generated,
        a_libmpeg_get_header
    );
    pair_value!(
        old_extension_and_user_data,
        new_extension_and_user_data,
        ssx3_ee::s15::f_004076f8__generated,
        a_libmpeg_extension_and_user_data
    );
    pair_value!(
        old_decode_picture_slices,
        new_decode_picture_slices,
        ssx3_ee::s15::f_00407dc0__generated,
        a_libmpeg_decode_picture_slices
    );
    pair_value!(
        old_output_picture,
        new_output_picture,
        ssx3_ee::s15::f_00407e90__generated,
        a_libmpeg_output_picture
    );
    pair_value!(
        old_set_output_done,
        new_set_output_done,
        ssx3_ee::s15::f_00408508__generated,
        a_libmpeg_set_output_done
    );
    pair_value!(
        old_output_frame,
        new_output_frame,
        ssx3_ee::s15::f_004086c0__generated,
        a_libmpeg_output_frame
    );
    pair_value!(
        old_output_field_pair,
        new_output_field_pair,
        ssx3_ee::s15::f_004087d0__generated,
        a_libmpeg_output_field_pair
    );

    fn snapshot_dma3(c: &mut Cpu) {
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
        let v0 = c.bus.read32(DMAC3_MADR);
        c.bus.write32(RESULT + 8, v0);
        let v1 = c.bus.read32(DMAC3_QWC);
        c.bus.write32(RESULT + 12, v1);
        let v2 = c.bus.read32(DMAC3_CHCR);
        c.bus.write32(RESULT + 16, v2);
        let v3 = c.bus.read32(DMAC_D_STAT);
        c.bus.write32(RESULT + 20, v3);
        let v4 = c.bus.read32(IPU_CMD);
        c.bus.write32(RESULT + 24, v4);
    }

    fn old_ipu_from_dma(c: &mut Cpu) {
        ssx3_ee::s15::f_00408ca8__generated(c);
        snapshot_dma3(c);
    }

    fn new_ipu_from_dma(c: &mut Cpu) {
        a_libmpeg_ipu_from_dma(c);
        snapshot_dma3(c);
    }

    fn snapshot_dma4(c: &mut Cpu) {
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
        let v0 = c.bus.read32(DMAC4_MADR);
        c.bus.write32(RESULT + 8, v0);
        let v1 = c.bus.read32(DMAC4_QWC);
        c.bus.write32(RESULT + 12, v1);
        let v2 = c.bus.read32(DMAC4_CHCR);
        c.bus.write32(RESULT + 16, v2);
        let v3 = c.bus.read32(DMAC_D_STAT);
        c.bus.write32(RESULT + 20, v3);
    }

    fn old_ipu_to_dma(c: &mut Cpu) {
        ssx3_ee::s15::f_00408fb0__generated(c);
        snapshot_dma4(c);
    }

    fn new_ipu_to_dma(c: &mut Cpu) {
        a_libmpeg_ipu_to_dma(c);
        snapshot_dma4(c);
    }

    // --- 1. libmpeg_GetBits. -------------------------------------------------------------------
    // Branches reached: busy wait skipped / taken with one needs-data callback, refill because
    // the cached command is non-zero, refill because `+0x83c < n` (signed 64-bit, including
    // non-canonical high words), no refill, shift for n = 1..32 and n = 32. The IPU-never-idle
    // halt bound is not reached by the fixtures.

    #[test]
    fn libmpeg_get_bits_boundary() {
        const ENTRY: u32 = 0x0040_72e8;
        fakes::boundary(old_get_bits, new_get_bits, 48, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            c.g[A0][0] = high_bits(&mut r, seed) | DEC as u64;
            let n_low = 1 + (seed % 32) as u32;
            let high = if seed % 4 == 3 {
                match (seed / 4) % 3 {
                    0 => 0xdead_beef_0000_0000u64,
                    1 => 0xffff_ffff_0000_0000u64,
                    _ => 0x0000_0001_0000_0000u64,
                }
            } else {
                0
            };
            c.g[A1][0] = high | n_low as u64;
            fill(c, &mut r, IPU_CMD_TABLE, 16);
            fill(c, &mut r, DEC, 0x900 / 4);
            c.bus.write32(DEC + MPEG_HANDLE, HANDLE0_BASE);
            match seed % 4 {
                0 => {
                    c.bus.write32(DEC + MPEG_IPU_TABLE_ENTRY, 0x1234_5678);
                    c.bus.write32(DEC + MPEG_BITS_LEFT, n_low + 5);
                }
                1 => {
                    c.bus.write32(DEC + MPEG_IPU_TABLE_ENTRY, 0);
                    c.bus.write32(DEC + MPEG_BITS_LEFT, n_low - 1);
                }
                2 => {
                    c.bus.write32(DEC + MPEG_IPU_TABLE_ENTRY, 0);
                    c.bus.write32(DEC + MPEG_BITS_LEFT, n_low);
                }
                _ => {
                    c.bus.write32(DEC + MPEG_IPU_TABLE_ENTRY, 0);
                    c.bus.write32(DEC + MPEG_BITS_LEFT, n_low);
                }
            }
            if seed % 8 == 0 {
                c.bus.write32(IPU_CMD, 0x4000_0000);
            } else {
                c.bus.write32(IPU_CTRL, 0x4000_0000);
            }
            c.bus
                .write32(MAILBOX, 0x1234_0000u32 ^ seed.wrapping_mul(0x10001));
        });
    }

    // --- 3. libmpeg_ExtensionAndUserData. ------------------------------------------------------
    // Branches reached: extension packet with ids 0..10 (handler table entry) and ids 11/15
    // (mapped to entry 0), user-data packet, non-packet start code ending the loop. The
    // event-unwind branches at the two back-edge heads are not taken at 60 Hz (next_event is
    // the cycle budget); the fixtures list a mix of packet codes per seed.

    #[test]
    fn libmpeg_extension_and_user_data_boundary() {
        const ENTRY: u32 = 0x0040_76f8;
        fakes::boundary(
            old_extension_and_user_data,
            new_extension_and_user_data,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                c.g[A0][0] = high_bits(&mut r, seed) | DEC as u64;
                for k in 0..11u32 {
                    c.bus
                        .write32(0x0049_7fe0 + 4 * k, fakes::FAKE + 0x80 + 0x20 * k);
                }
                let len = 2 + (seed % 4) as usize;
                for k in 0..len {
                    let code = match ((seed as usize / 4) + k) % 3 {
                        0 => 0x1b5,
                        1 => 0x1b2,
                        _ => 0x1b5,
                    };
                    c.bus.write32(SHOW_SEQ + 4 * k as u32, code);
                }
                let tail = [0x1b7u32, 0x101, 0x77, 0][(seed as usize) % 4];
                c.bus.write32(SHOW_SEQ + 4 * len as u32, tail);
                c.bus.write32(SHOW_SEQ + 0x40, tail);
                for k in 0..len {
                    let id = match (seed as usize + k * 5) % 13 {
                        v if v <= 10 => v as u32,
                        11 => 11u32,
                        _ => 15u32,
                    };
                    c.bus.write32(BITS_SEQ + 4 * k as u32, id);
                }
                c.bus.write32(BITS_SEQ + 0x40, 0);
            },
        );
    }

    // --- 4. libmpeg_DecodePictureSlices. -------------------------------------------------------
    // Branches reached: structure 1, 2, 3; frame after a pending field error (report + clear)
    // and without one; unknown structure (0, 4, 0xffffffff) reporting D_00498088 and using the
    // frame record; decode answer zero (no mark) and non-zero (record +0x28 set to 1).

    #[test]
    fn libmpeg_decode_picture_slices_boundary() {
        const ENTRY: u32 = 0x0040_7dc0;
        fakes::boundary(
            old_decode_picture_slices,
            new_decode_picture_slices,
            48,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                fill(c, &mut r, DEC, 0x900 / 4);
                let states = [1u32, 2, 3, 3, 0, 4, 0xffff_ffff];
                let state = states[(seed as usize) % states.len()];
                c.bus.write32(DEC + MPEG_PICTURE_STRUCTURE, state);
                let pending = if state == 3 && (seed / 7) % 2 == 1 {
                    1 + r.next_u32() % 5
                } else {
                    0
                };
                c.bus.write32(DEC + MPEG_PENDING_ERROR, pending);
                let recs = [REC_BASE, REC_BASE + 0x100, REC_BASE + 0x200];
                for (k, off) in [
                    MPEG_FRAME_RECORD,
                    MPEG_TOP_FIELD_RECORD,
                    MPEG_BOTTOM_FIELD_RECORD,
                ]
                .iter()
                .enumerate()
                {
                    let rec = recs[k];
                    fill(c, &mut r, rec, 0x70 / 4);
                    c.bus.write32(DEC + *off, rec);
                }
                c.g[A0][0] = high_bits(&mut r, seed) | DEC as u64;
                let ans = [0u32, 1, 2, 0xffff_ffff][(seed as usize) % 4];
                c.bus.write32(MAILBOX + 4, ans);
            },
        );
    }

    // --- 5. libmpeg_OutputPicture. -------------------------------------------------------------
    // Branches reached: flag zero, flag non-zero (including high-word-only), frame vs field
    // path, picture coding type 3 vs other on each path, queued state 1 (-> 2) vs other.
    // Record pointers and the whole `n` lane (including its subtraction wrap at 0) are compared
    // in the call log.

    #[test]
    fn libmpeg_output_picture_boundary() {
        const ENTRY: u32 = 0x0040_7e90;
        fakes::boundary(old_output_picture, new_output_picture, 48, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            fill(c, &mut r, DEC, 0x900 / 4);
            fill(c, &mut r, REC_BASE, 0x800 / 4);
            for (k, off) in [
                MPEG_FRAME_RECORD_FORWARD,
                MPEG_FRAME_RECORD_BACKWARD,
                MPEG_FIELD_RECORD_FORWARD,
                MPEG_FIELD_RECORD_BACKWARD,
                MPEG_FIELD_RECORD_BACKWARD_2,
                MPEG_FIELD_RECORD_BACKWARD_3,
            ]
            .iter()
            .enumerate()
            {
                let rec = REC_BASE + (k as u32) * 0x100;
                fill(c, &mut r, rec, 0x70 / 4);
                c.bus.write32(DEC + *off, rec);
            }
            let state = [3u32, 3, 1, 2, 0, 4, 0xffff_ffff][(seed as usize) % 7];
            c.bus.write32(DEC + MPEG_PICTURE_STRUCTURE, state);
            let coding = [3u32, 1, 2, 0][((seed as usize) / 7) % 4];
            c.bus.write32(DEC + MPEG_PICTURE_CODING_TYPE, coding);
            let queue_state = [0u32, 1, 2, 0xffff_ffff][((seed as usize) / 12) % 4];
            c.bus.write32(DEC + MPEG_OUTPUT_QUEUE_STATE, queue_state);
            c.g[A0][0] = high_bits(&mut r, seed) | DEC as u64;
            let n_low = match seed % 5 {
                0 => 0u32,
                1 => 1u32,
                _ => 1 + r.next_u32() % 9,
            };
            let n_high = high_bits(&mut r, seed / 2);
            c.g[A1][0] = n_high | n_low as u64;
            c.g[A2][0] = match seed % 4 {
                0 => 0,
                1 => 1,
                2 => 0x0000_0001_0000_0000,
                _ => full64(&mut r) | 1,
            };
        });
    }

    // --- 6. libmpeg_SetOutputDone. -------------------------------------------------------------
    // Branches reached: reference state 2 (skip copy) and any other word (copy +0x118 to +0xac).

    #[test]
    fn libmpeg_set_output_done_boundary() {
        const ENTRY: u32 = 0x0040_8508;
        fakes::boundary_mapped(
            old_set_output_done,
            new_set_output_done,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                fill(c, &mut r, DEC, 0x900 / 4);
                let state = [2u32, 0, 1, 3, 0xffff_ffff][(seed as usize) % 5];
                c.bus.write32(DEC + MPEG_REFERENCE_STATE, state);
                c.bus.write32(DEC + MPEG_TIME_STAMP_CURRENT, r.next_u32());
                c.g[A0][0] = high_bits(&mut r, seed) | DEC as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- 7. libmpeg_OutputFrame. ---------------------------------------------------------------
    // Branches reached: buffer check zero vs non-zero, record state 1 vs other, CSC flag zero
    // (copy raw) vs non-zero (convert), the whole table index 0..15 (via the reloaded handle's
    // flags) and its zero-extended table entry, and the fake ComputePts changing `d+0x858` to
    // the alternate handle (the body must reload it). The tail `v0` is the SetOutputDone fake.

    #[test]
    fn libmpeg_output_frame_boundary() {
        const ENTRY: u32 = 0x0040_86c0;
        fakes::boundary(old_output_frame, new_output_frame, 64, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY);
            fill(c, &mut r, DEC, 0x900 / 4);
            for k in 0..16u32 {
                let w = 0x8000_0000 | r.next_u32();
                c.bus.write32(FRAME_PERIOD_TABLE + 4 * k, w);
            }
            let h0 = HANDLE0_BASE + 0x10 * (seed % 8);
            let h1 = HANDLE1_BASE + 0x10 * ((seed / 8) % 4);
            fill(c, &mut r, h0, 0x40 / 4);
            fill(c, &mut r, h1, 0x40 / 4);
            c.bus.write32(DEC + MPEG_HANDLE, h0);
            c.bus.write32(ALT_HANDLE_PTR, h1);
            let rec = REC_BASE + 0x100 * ((seed / 2) % 4);
            fill(c, &mut r, rec, 0x70 / 4);
            let check = if seed % 2 == 0 { 0u32 } else { 1u32 };
            c.bus.write32(CHECK_ANSWER, check);
            let ready = if (seed / 2) % 2 == 0 {
                1u32
            } else {
                1 + r.next_u32() % 3
            };
            c.bus.write32(rec + RECORD_STATE, ready);
            let csc = if (seed / 4) % 2 == 0 {
                0u32
            } else {
                1 + r.next_u32() % 5
            };
            c.bus.write32(DEC + MPEG_CSC_FLAG, csc);
            let flags = full64(&mut r);
            c.bus.write64(h1 + HANDLE_FLAGS0, flags);
            c.g[A0][0] = high_bits(&mut r, seed) | DEC as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 3) | rec as u64;
        });
    }

    // --- 8. libmpeg_OutputFieldPair. -----------------------------------------------------------
    // Branches reached: picture structure 2 (rec1 first + 0x40 flag) vs other (swap, 0); both
    // ComputePts calls with the handle reloaded between them and after the second; buffer check
    // zero; first field state not 1; second field state not 1 (returns its sign-extended word);
    // both ready with CSC flag zero/non-zero; row word doubled then halved (including negative
    // and wrap values).

    #[test]
    fn libmpeg_output_field_pair_boundary() {
        const ENTRY: u32 = 0x0040_87d0;
        fakes::boundary(
            old_output_field_pair,
            new_output_field_pair,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                fill(c, &mut r, DEC, 0x900 / 4);
                let h0 = HANDLE0_BASE + 0x10 * (seed % 8);
                let h1 = HANDLE1_BASE + 0x10 * ((seed / 8) % 8);
                fill(c, &mut r, h0, 0x40 / 4);
                fill(c, &mut r, h1, 0x40 / 4);
                c.bus.write32(DEC + MPEG_HANDLE, h0);
                c.bus.write32(ALT_HANDLE_PTR, h1);
                let rec1 = REC_BASE + 0x100 * ((seed % 3) as u32);
                let rec2 = REC_BASE + 0x100 * ((seed % 3) as u32 + 3);
                fill(c, &mut r, rec1, 0x70 / 4);
                fill(c, &mut r, rec2, 0x70 / 4);
                let structure = [2u32, 3, 1, 0][((seed / 3) % 4) as usize];
                c.bus.write32(DEC + MPEG_PICTURE_STRUCTURE, structure);
                let check = if seed % 2 == 0 { 0u32 } else { 1u32 };
                c.bus.write32(CHECK_ANSWER, check);
                let ready1 = if (seed / 2) % 2 == 0 {
                    1u32
                } else {
                    1 + r.next_u32() % 3
                };
                let ready2 = if (seed / 4) % 2 == 0 {
                    1u32
                } else {
                    match (seed / 8) % 3 {
                        0 => 0u32,
                        1 => 2u32,
                        _ => 0x8000_0000 | (r.next_u32() & 0xff),
                    }
                };
                c.bus.write32(rec1 + RECORD_STATE, ready1);
                c.bus.write32(rec2 + RECORD_STATE, ready2);
                let f10 = match seed % 4 {
                    0 => 0x4000_0001u32,
                    1 => 0xffff_ffff,
                    2 => 0x8000_0000,
                    _ => r.next_u32(),
                };
                c.bus.write32(rec1 + RECORD_F10, f10);
                let csc = if (seed / 8) % 2 == 0 {
                    0u32
                } else {
                    1 + r.next_u32() % 5
                };
                c.bus.write32(DEC + MPEG_CSC_FLAG, csc);
                let flags0 = full64(&mut r);
                c.bus.write64(h1 + HANDLE_FLAGS0, flags0);
                let flags1 = full64(&mut r);
                c.bus.write64(h1 + HANDLE_FLAGS1, flags1);
                c.g[A0][0] = high_bits(&mut r, seed) | DEC as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 3) | rec1 as u64;
                c.g[A2][0] = high_bits(&mut r, seed / 5) | rec2 as u64;
            },
        );
    }

    // --- 2. libmpeg_GetHeader. -----------------------------------------------------------------
    // Branches reached: sequence header (0x1b3), group of pictures (0x1b8), skipped codes (0x5,
    // 0x1b5, 0x1b4, 0, and a sign-extended 0x80000001 whose whole 64-bit compare fails), the
    // sequence end (0x1b7: returns 0) and the picture (0x100: header, stamp event with `op` 5
    // and `l1`/`l2` = -1 lent to the callback, the callback's words copied to `+0x830`/`+0x828`,
    // the sign-extended coding type returned). The whole incoming `d` lane reaches every callee.
    // Not reached: the event delivery at the back edge (no event is due in the fixture).
    #[test]
    fn libmpeg_get_header_boundary() {
        const ENTRY: u32 = 0x0040_7520;
        fakes::boundary_mapped(
            old_get_header,
            new_get_header,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                fill(c, &mut r, DEC + 0x820, 0x20);
                let pool = [
                    0x1b3u32,
                    0x1b8,
                    0x5,
                    0x1b5,
                    0x8000_0001,
                    0x1b4,
                    0,
                    0x1b3,
                    0x1b8,
                ];
                let len = (seed % 5) as usize;
                let mut seq: Vec<u32> = (0..len)
                    .map(|k| pool[(seed as usize / 5 + 3 * k) % pool.len()])
                    .collect();
                seq.push(if seed % 2 == 0 { 0x100 } else { 0x1b7 });
                for (k, v) in seq.iter().enumerate() {
                    c.bus.write32(BITS_SEQ + 4 * k as u32, *v);
                }
                let cb = if seed % 3 == 0 {
                    0x8000_1230
                } else {
                    DEC + 0x2000
                };
                c.bus.write32(DEC + MPEG_HANDLE, cb);
                let coding = if seed % 4 == 0 {
                    0x8000_0003
                } else {
                    r.next_u32() & 7
                };
                c.bus.write32(DEC + MPEG_PICTURE_CODING_TYPE, coding);
                c.bus.write64(STAMP_MAIL, full64(&mut r));
                c.bus.write64(STAMP_MAIL + 8, full64(&mut r));
                c.g[A0][0] = high_bits(&mut r, seed) | DEC as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- 9. libmpeg_IpuFromDmaHandler. ---------------------------------------------------------
    // Branches reached: stop because channel QWC is non-zero; stop because CHCR START is set;
    // free channel with count below last chunk (next 0x3ff chunk, address advanced), equal to
    // last (final remainder, rest and CSC count), above last (nothing), and signed-negative
    // count/last comparisons. The MMIO registers and `v0` are snapshotted into the fixture.

    #[test]
    fn libmpeg_ipu_from_dma_boundary() {
        const ENTRY: u32 = 0x0040_8ca8;
        fakes::boundary_mapped(
            old_ipu_from_dma,
            new_ipu_from_dma,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                fill(c, &mut r, XFER, 8);
                let scenario = seed % 8;
                let (n, cnt) = match scenario {
                    0 => (1u32, 0u32),
                    1 => (1u32, 0u32),
                    2 => (3, 0),
                    3 => (2, 1),
                    4 => (1, 2),
                    5 => (0, 0xffff_fffe),
                    6 => (1, 0),
                    _ => (5, 1 + (seed / 8) % 3),
                };
                c.bus.write32(XFER, cnt);
                c.bus.write32(XFER + 4, r.next_u32());
                c.bus.write32(XFER + 8, r.next_u32());
                let addr = match (seed / 3) % 4 {
                    0 => 0x01f4_0000 | (r.next_u32() & 0xff0),
                    1 => 0xf1f4_0000,
                    2 => r.next_u32(),
                    _ => 0x0fff_1234,
                };
                c.bus.write32(XFER + 0xc, addr);
                c.bus.write32(XFER + 0x10, n);
                match scenario {
                    0 => {
                        let qwc = 1 + r.next_u32() % 5;
                        c.bus.write32(DMAC3_QWC, qwc);
                    }
                    1 => {
                        c.bus.write32(DMAC3_QWC, 1);
                        c.bus.write32(DMAC3_CHCR, 0x100);
                        c.bus.write32(DMAC3_QWC, 0);
                    }
                    _ => {
                        c.bus.write32(DMAC3_CHCR, 0);
                        c.bus.write32(DMAC3_QWC, 0);
                    }
                }
                c.g[A0][0] = r.next_u32() as u64;
                c.g[A1][0] = high_bits(&mut r, seed) | XFER as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// The native handler (`CscXfer` in the machine's state) against the old body on the same
    /// transfer words: the channel 3 and IPU registers, `D_STAT`, `v0` and the state, over the
    /// scenarios of the pointer form (busy by QWC or by CHCR START, a chunk, the last chunk, past
    /// it, negative counts) and addresses with the high bits set.
    #[test]
    fn ipu_from_dma_handler_matches_the_generated_body() {
        for seed in 0..64u32 {
            let mut r = Rng(0x4ca8_0000 ^ seed as u64);
            let scenario = seed % 8;
            let (n, cnt) = match scenario {
                0 | 1 => (1u32, 0u32),
                2 => (3, 0),
                3 => (2, 1),
                4 => (1, 2),
                5 => (0, 0xffff_fffe),
                6 => (1, 0),
                _ => (5, 1 + (seed / 8) % 3),
            };
            let stop = r.next_u32() & 1;
            let size = r.next_u32();
            let addr = match (seed / 3) % 4 {
                0 => 0x01f4_0000 | (r.next_u32() & 0xff0),
                1 => 0xf1f4_0000,
                2 => r.next_u32(),
                _ => 0x0fff_1234,
            };
            let qwc = match scenario {
                0 => 1 + r.next_u32() % 5,
                _ => 0,
            };
            let chcr = if scenario == 1 { 0x100 } else { 0 };
            let setup = |c: &mut Cpu| {
                c.bus.write32(DMAC3_QWC, qwc);
                c.bus.write32(DMAC3_CHCR, chcr);
            };

            const REGS: [u32; 5] = [DMAC3_MADR, DMAC3_QWC, DMAC3_CHCR, DMAC_D_STAT, IPU_CMD];

            // The old body runs only with the oracle.
            let old = (!vectors::replay()).then(|| {
                let mut old = crate::difftest::fresh();
                setup(&mut *old);
                for (k, w) in [cnt, stop, size, addr, n].into_iter().enumerate() {
                    old.bus.write32(XFER + 4 * k as u32, w);
                }
                old.g[A0][0] = 3;
                old.g[A1][0] = XFER as u64;
                old.pc = 0x0040_8ca8;
                ssx3_ee::s15::f_00408ca8__generated(&mut old);
                let words: Vec<u32> = (0..5).map(|k| old.bus.read32(XFER + 4 * k)).collect();
                let regs = REGS.map(|reg| old.bus.read32(reg));
                (old.g[V0][0] as u32, words, regs)
            });

            let mut new = crate::difftest::fresh();
            setup(&mut *new);
            *new.state::<CscXfer>() = CscXfer {
                cnt,
                stop,
                size,
                addr,
                n,
            };
            let v = ipu_from_dma_handler(&mut new, 3, 0);
            let st = *new.state::<CscXfer>();
            let state = [st.cnt, st.stop, st.size, st.addr, st.n];
            let regs = REGS.map(|reg| new.bus.read32(reg));

            if let Some((old_v, words, old_regs)) = old {
                assert_eq!(old_v, v, "seed {seed}: result");
                assert_eq!(words, state, "seed {seed}: state");
                for (i, reg) in REGS.into_iter().enumerate() {
                    assert_eq!(old_regs[i], regs[i], "seed {seed}: register {reg:#x}");
                }
            }
            let mut d = Digest::default();
            for w in [v].into_iter().chain(state).chain(regs) {
                d.u64(w as u64);
            }
            vectors::check_outcome(seed, &d);
        }
    }

    // --- 10. libmpeg_IpuToDmaHandler. ----------------------------------------------------------
    // Branches reached: count zero (returns 1), count <= 0xffff (send all, clear the count),
    // count > 0xffff including the unsigned-high-bit word (send 0xffff, advance count and
    // address mod 0x10000000). The channel-4/DMAC registers and `v0` are snapshotted.

    #[test]
    fn libmpeg_ipu_to_dma_boundary() {
        const ENTRY: u32 = 0x0040_8fb0;
        fakes::boundary_mapped(
            old_ipu_to_dma,
            new_ipu_to_dma,
            64,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY);
                fill(c, &mut r, XFER, 8);
                let ns = [
                    0u32,
                    1,
                    0x1234,
                    0xffff,
                    0x0001_0000,
                    0xffff_ffff,
                    0x8000_0000,
                    0x0002_0000,
                ];
                let n = ns[(seed as usize) % ns.len()];
                let addr = match (seed / 8) % 4 {
                    0 => 0x0fff_1234u32,
                    1 => 0xf1f4_0000,
                    2 => r.next_u32(),
                    _ => 0x0fff_ff00,
                };
                c.bus.write32(XFER, n);
                c.bus.write32(XFER + 4, addr);
                c.bus.write32(DMAC4_CHCR, 0);
                c.g[A0][0] = r.next_u32() as u64;
                c.g[A1][0] = high_bits(&mut r, seed) | XFER as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// The IPU idles with the second event, or never: twelve cycles a poll, events at the loop
    /// head, the halt after sixty frames of scanlines.
    #[test]
    fn libmpeg_get_bits_lets_twelve_cycles_pass() {
        use crate::waits::testing::{LINE, watch};
        let busy = || {
            let mut c = crate::difftest::fresh();
            prepare(&mut c, 0, 0x0040_72e8);
            c.bus.write32(IPU_CMD, 0x4000_0000);
            assert!(ipu_busy(&mut c));
            c
        };
        let idle = |c: &mut Cpu, n: usize| {
            if n == 2 {
                c.bus.write32(IPU_CTRL, 0x4000_0000)
            }
        };
        let w = watch(&mut busy(), 100, idle, |c| {
            assert!(libmpeg_get_bits(c, DEC as u64, 8).is_ok());
        });
        assert_eq!(w.events, [(108, 0x0040_7338), (216, 0x0040_7338)]);
        assert_eq!((w.halts.len(), w.end.0), (0, 216));
        // The first event takes nearly all of the bound.
        const BOUND: u64 = 263 * 60 * LINE;
        let leap = |c: &mut Cpu, n: usize| {
            if n == 1 {
                c.cycles += BOUND - 120
            }
        };
        let w = watch(&mut busy(), 100, leap, |c| {
            assert!(libmpeg_get_bits(c, DEC as u64, 8).is_err());
        });
        assert_eq!(w.halts.len(), 1);
        assert_eq!((w.halts[0].0, w.halts[0].1), (BOUND, 0x0040_7338));
    }
}
