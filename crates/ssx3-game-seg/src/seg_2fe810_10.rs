//! `seg_2fe810_10` (seg): libmpeg's IPU colour-space conversion, frame-buffer helpers,
//! extension stubs, slice header and IPU bit-stream helpers as typed Rust
//! (`docs/plans/single-loop.md`, cluster n31, list `list-n31-seg-seg_2fe810-10`).
//!
//! The IPU and DMAC registers are hardware: they are read and written through the bus in the
//! order the old bodies used, with named register and object-field offsets. Guest state stays
//! in RAM at its original layout. Calls into code that is still register-level stay whole-lane
//! calls by address (`call_full`: `a0`..`a3`, `t0`..`t3`, whole 64-bit `v0`), so the call logs
//! match the old bodies' (same-unit calls included).
//!
//! `libmpeg_IpuCscDma` (0x0040_8df0) keeps its `0x14`-byte transfer state `{cnt, stop, size,
//! addr, n}` as the machine's typed [`CscXfer`] (`seg_2fe810_11`), shared with its channel 3
//! chunk handler `libmpeg_IpuFromDmaHandler` (0x0040_8ca8, native handler
//! `seg_2fe810_11::ipu_from_dma_handler`, registered through `Hooks::add_handler` with
//! argument 0 like `ssx3_game_sys::mpeg::convert_picture_csc`; the orchestrator registers the
//! handler entry).
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, register
//! garbage, event back-edge delivery timing (native code charges no cycles), and the dead
//! `mult` LO/HI writes in `libmpeg_SetupFrameBuffers`. The two IPU busy polls of
//! `libmpeg_IpuCsc` have no callback in the original; they are bounded and halt with a
//! message instead of spinning forever. The other IPU/DMAC waits keep the original
//! 5002-poll callback cadence (with a callback-count bound). Kernel services: `libmpeg_IpuCscDma`'s
//! `AddDmacHandler`/`RemoveDmacHandler` are `Hooks::add_handler`/`remove_handler`; the guarded
//! `EnableDmac`/`DisableDmac` wrappers stay guest calls. The chunk wait lets time pass to the
//! next event (`waits::wait_round`) and halts after about a second of scanlines.

use crate::abi::{arg, arg64, set_ret};
use crate::call::{call_ptr, Unwound, JOB_RA};
use crate::events::{deliver_event_here, event_due};
use crate::seg_2fe810_11::CscXfer;
use crate::seg_2fe810_5::{read_words, write_words};
use crate::waits::wait_round;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const DISPATCH_CALLBACK: u32 = 0x0040_2c30;
const CALLBACK_NODATA: u32 = 0x0040_2c80;
const ERRORF: u32 = 0x0040_3470;
const ERROR: u32 = 0x0040_34a8;
const MACROBLOCK_ADDRESS_INCREMENT: u32 = 0x0040_5fb8;
const IPU_COMMAND: u32 = 0x0040_6df0;
const IPU_WAIT_BUSY: u32 = 0x0040_6e20;
const IPU_WAIT_CMD: u32 = 0x0040_6ec8;
const SHOW_BITS: u32 = 0x0040_70f0;
const FLUSH_BITS: u32 = 0x0040_71f8;
const NEXT_START_CODE: u32 = 0x0040_7438;
const SLICE_HEADER_TAIL: u32 = 0x0040_74b8;
const SCE_IPU_STOP_DMA: u32 = 0x0040_9400;
const DINTR: u32 = 0x0042_c078;
const ENABLE_DMAC: u32 = 0x0042_49b8;
const DISABLE_DMAC: u32 = 0x0042_4950;
/// `libmpeg_IpuFromDmaHandler`: the DMAC channel 3 handler of `libmpeg_IpuCscDma`.
const IPU_FROM_DMA_HANDLER: u32 = 0x0040_8ca8;
/// `str_CSC_handler_error`.
const CSC_HANDLER_ERROR_MSG: u32 = 0x0049_80d8;
const EINTR: u32 = 0x0042_c0c0;

// --- Hardware registers and guest data. --------------------------------------------------------

const IPU_CMD: u32 = 0x1000_2000;
const IPU_CTRL: u32 = 0x1000_2010;
const IPU_BP: u32 = 0x1000_2020;
/// `ld` of 64 bits at `0x10002030`: `IPU_TOP` in the low word, `IPU_TOP_BUSY` in the high word.
const IPU_TOP_LD: u32 = 0x1000_2030;

const D_STAT: u32 = 0x1000_e010;
const D3_CHCR: u32 = 0x1000_b000;
const D3_MADR: u32 = 0x1000_b010;
const D3_QWC: u32 = 0x1000_b020;
const D4_CHCR: u32 = 0x1000_b400;
const D4_MADR: u32 = 0x1000_b410;
const D4_QWC: u32 = 0x1000_b420;

/// The IPU command dispatch table (`libmpeg_ipuCmdTable`, 16 words).
const IPU_CMD_TABLE: u32 = 0x0045_32c0;
/// `MpegDec` / `MpegSys` fields.
const DEC_OUT: u32 = 0x40;
const DEC_CALLBACK: u32 = 0x858;
const DEC_CMD_WORD: u32 = 0x818;
const DEC_BITS: u32 = 0x83c;
const DEC_WINDOW: u32 = 0x838;
const DEC_ERROR: u32 = 0x11c;
const DEC_ROW_STRIDE: u32 = 0x12c;
const DEC_DONE: u32 = 0x1b0;

// `libmpeg_ClearFrameFlags` offsets.
const CLEAR_FRAME_SYS: u32 = 0x40;
const CLEAR_FRAME_FLAGS: u32 = 0x28;
const CLEAR_FRAME_SLOTS: [u32; 6] = [0x1b8, 0x1c8, 0x1d8, 0x1bc, 0x1cc, 0x1dc];

// Slice header error messages.
const SLICE_ERRF_MSG: u32 = 0x0049_7f28;
const SLICE_ERR_MSG: u32 = 0x0049_7f50;

// Unsupported-extension messages.
const SEQ_SCALABLE_MSG: u32 = 0x0049_7d58;
const UNKNOWN_EXT_MSG: u32 = 0x0049_7d88;
const PIC_SPATIAL_MSG: u32 = 0x0049_7da0;
const PIC_TEMPORAL_MSG: u32 = 0x0049_7dd8;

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

/// The `0x10002010` busy test of the wait functions: `(ctrl & 0x80004000) == 0x80000000`
/// as a sign-extended 64-bit word.
const BUSY_MASK: u64 = 0xffff_ffff_8000_4000;
const BUSY_VALUE: u64 = 0xffff_ffff_8000_0000;

#[inline]
fn ipu_busy(c: &mut Cpu) -> bool {
    (c.lw(IPU_CTRL) & BUSY_MASK) == BUSY_VALUE
}

/// `libmpeg_IpuCsc`'s simpler wait: only the sign bit (bit 31) of `IPU_CTRL`.
#[inline]
fn ipu_sign_busy(c: &mut Cpu) -> bool {
    (c.lw(IPU_CTRL) as u32 & 0x8000_0000) != 0
}

/// Run `f` with `bytes` of scratch below `sp`; restore `sp` on success (an unwinding callee
/// leaves the frame open, as the old bodies' early `return` does).
fn with_stack<T>(c: &mut Cpu, bytes: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let saved = c.g[SP][0];
    let base = (saved as u32).wrapping_sub(bytes);
    c.g[SP][0] = sx(base);
    let r = f(c, base)?;
    c.g[SP][0] = saved;
    Ok(r)
}

/// Polls per `CallbackNodata` call in the generated loops (the callback runs when the
/// counter, compared as signed 32-bit, is not below 5001; the counter then resets).
const POLLS_PER_CALLBACK: i64 = 5001;
const MAX_CALLBACKS: u32 = 0x1000;
const NO_CALLBACK_POLL_LIMIT: u32 = 0x100_000;

/// One poll iteration of a busy wait: count and, every 5002nd iteration, call
/// `libmpeg_CallbackNodata(dec->callback)` exactly as the generated loop does.
fn wait_tick(c: &mut Cpu, dec: u32, polls: &mut u32, callbacks: &mut u32, what: &str) -> R<()> {
    let below = (*polls as i32 as i64) < POLLS_PER_CALLBACK;
    *polls = polls.wrapping_add(1);
    if !below {
        let cb = rd32(c, dec.wrapping_add(DEC_CALLBACK));
        call_full(c, CALLBACK_NODATA, [sx(cb), 0, 0, 0, 0, 0, 0, 0])?;
        *polls = 0;
        *callbacks = callbacks.wrapping_add(1);
        if *callbacks > MAX_CALLBACKS {
            let pc = c.pc;
            (c.hooks.fatal)(c, pc, what);
            return Err(Unwound);
        }
    }
    Ok(())
}

/// Busy-wait loop of `libmpeg_IpuVdec`, `libmpeg_ShowBits`, `libmpeg_FlushBits`.
fn wait_ipu_idle(c: &mut Cpu, dec: u32, head: u32, what: &str) -> R<()> {
    if !ipu_busy(c) {
        return Ok(());
    }
    let mut polls = 0u32;
    let mut callbacks = 0u32;
    loop {
        wait_tick(c, dec, &mut polls, &mut callbacks, what)?;
        if !ipu_busy(c) {
            return Ok(());
        }
        if event_due(c) {
            deliver_event_here(c, head);
        }
    }
}

/// `libmpeg_IpuCsc`'s sign-bit busy wait (no callback in the original): bounded and halting.
fn wait_ipu_idle_sign(c: &mut Cpu, head: u32, what: &str) -> R<()> {
    let mut n = 0u32;
    while ipu_sign_busy(c) {
        n = n.wrapping_add(1);
        if n > NO_CALLBACK_POLL_LIMIT {
            let pc = c.pc;
            (c.hooks.fatal)(c, pc, what);
            return Err(Unwound);
        }
        if event_due(c) {
            deliver_event_here(c, head);
        }
    }
    Ok(())
}

/// Wait for the from-IPU DMA channel's `STR` bit (bit 8 of `CHCR`) to clear.
fn wait_dma_str_clear(c: &mut Cpu, chcr: u32, head: u32, what: &str) -> R<()> {
    let mut n = 0u32;
    while ((c.lw(chcr) as u32) >> 8) & 1 != 0 {
        n = n.wrapping_add(1);
        if n > NO_CALLBACK_POLL_LIMIT {
            let pc = c.pc;
            (c.hooks.fatal)(c, pc, what);
            return Err(Unwound);
        }
        if event_due(c) {
            deliver_event_here(c, head);
        }
    }
    Ok(())
}

// --- libmpeg_IpuCsc (0x408b80). ---------------------------------------------------------------

/// `void libmpeg_IpuCsc(MpegDec* dec, u32 addr, int n)` (0x408b80): converts `n`
/// macroblocks to RGB with the IPU, the from-IPU DMA writing to `addr` (channel 3, quadword
/// count `n << 6`). Waits for the IPU to go idle (sign bit), stops interrupts, programs the
/// DMA channel, re-enables interrupts when they were on, runs the IPU command
/// `n | 0x70000000`, raises callback event 4 through a one-word stack record, then waits for
/// the DMA channel's `STR` to clear and the IPU to go idle again.
pub fn libmpeg_ipu_csc(c: &mut Cpu, dec_full: u64, addr_full: u64, n_full: u64) -> R<()> {
    let dec = dec_full as u32;
    wait_ipu_idle_sign(
        c,
        0x0040_8bb0,
        "libmpeg_IpuCsc: the IPU stays busy (initial wait)",
    )?;
    let intr = call_full(c, DINTR, [0; 8])?;
    c.sw(D3_MADR, ((addr_full as u32) & 0x0fff_ffff) as u64);
    c.sw(D3_QWC, (n_full as u32).wrapping_shl(6) as u64);
    c.sw(D3_CHCR, 0x100);
    if intr != 0 {
        call_full(c, EINTR, [0; 8])?;
    }
    call_full(
        c,
        IPU_COMMAND,
        [dec_full, n_full | 0x7000_0000, 0, 0, 0, 0, 0, 0],
    )?;
    with_stack(c, 0x70, |c, ev| {
        let ev_full = c.g[SP][0];
        let cb = rd32(c, dec.wrapping_add(DEC_CALLBACK));
        c.sw(ev, 4);
        call_full(c, DISPATCH_CALLBACK, [sx(cb), ev_full, 0, 0, 0, 0, 0, 0])?;
        wait_dma_str_clear(
            c,
            D3_CHCR,
            0x0040_8c48,
            "libmpeg_IpuCsc: the DMA channel stays busy",
        )?;
        wait_ipu_idle_sign(
            c,
            0x0040_8c70,
            "libmpeg_IpuCsc: the IPU stays busy (final wait)",
        )?;
        Ok(())
    })
}

// --- libmpeg_IpuCscDma (0x408df0). ------------------------------------------------------------

/// `void libmpeg_IpuCscDma(MpegDec* dec, u32 addr, int size)` (0x408df0): the long-picture
/// variant of `libmpeg_IpuCsc`. Sets up the transfer state (`n = size / 1023 + 1` chunks,
/// `addr = (addr + 0xffc00) & 0xfffffff`), waits for the IPU (sign bit), registers the chunk
/// handler on DMAC channel 3 (entry 0x408ca8, argument 0: the state is the machine's
/// [`CscXfer`]), acknowledges channel 3, enables it, stops interrupts, starts the first
/// 0xffc0-quadword chunk at `addr & 0xfffffff`, re-enables interrupts when they were on, starts
/// the IPU CSC command `0x700003ff`, raises callback event 4 (a one-word record lent to the
/// callback chain: an ABI view at a real boundary), waits until the handler has counted `n`
/// chunks, reports a handler stop through `libmpeg_Error`, waits for the IPU to go idle, then
/// disables the channel and removes the handler.
///
/// Like the old body, the handler's stop flag is read once, right after the event (before the
/// wait). Not reproduced: the stack frame (only the event record exists), cycle charges, register
/// garbage; the busy waits are bounded and halt, the chunk wait passes time to the next event.
pub fn libmpeg_ipu_csc_dma(c: &mut Cpu, dec_full: u64, addr_full: u64, size_full: u64) -> R<()> {
    let dec = dec_full as u32;
    let size = size_full as u32;
    let n = ((size as i32) / 0x3ff).wrapping_add(1) as u32;
    *c.state::<CscXfer>() = CscXfer {
        cnt: 0,
        stop: 0,
        size,
        addr: (addr_full as u32).wrapping_add(0x000f_fc00) & 0x0fff_ffff,
        n,
    };
    wait_ipu_idle_sign(
        c,
        0x0040_8e60,
        "libmpeg_IpuCscDma: the IPU stays busy (initial wait)",
    )?;
    let id = (c.hooks.add_handler)(c, true, 3, IPU_FROM_DMA_HANDLER, 0);
    c.sw(D_STAT, 8);
    call_full(c, ENABLE_DMAC, [3, 0, 0, 0, 0, 0, 0, 0])?;
    let intr = call_full(c, DINTR, [0; 8])?;
    c.sw(D3_MADR, ((addr_full as u32) & 0x0fff_ffff) as u64);
    c.sw(D3_QWC, 0xffc0);
    c.sw(D3_CHCR, 0x100);
    if intr != 0 {
        call_full(c, EINTR, [0; 8])?;
    }
    c.sw(IPU_CMD, 0x7000_03ff);
    with_stack(c, 0x30, |c, ev| {
        let ev_full = c.g[SP][0];
        let cb = rd32(c, dec.wrapping_add(DEC_CALLBACK));
        c.sw(ev, 4);
        call_full(c, DISPATCH_CALLBACK, [sx(cb), ev_full, 0, 0, 0, 0, 0, 0])?;
        Ok(())
    })?;
    // The old body samples the stop flag and the chunk count here, before the wait.
    let (stop, n) = {
        let x = c.state::<CscXfer>();
        (x.stop, x.n)
    };
    let mut rounds = 0u32;
    while (c.state::<CscXfer>().cnt as i32) < (n as i32) {
        if !wait_round(
            c,
            &mut rounds,
            0x0040_8f30,
            "libmpeg_IpuCscDma: the chunk handler never finished",
        ) {
            return Err(Unwound);
        }
    }
    if stop != 0 {
        call_full(
            c,
            ERROR,
            [dec_full, sx(CSC_HANDLER_ERROR_MSG), 0, 0, 0, 0, 0, 0],
        )?;
    }
    wait_ipu_idle_sign(
        c,
        0x0040_8f68,
        "libmpeg_IpuCscDma: the IPU stays busy (final wait)",
    )?;
    call_full(c, DISABLE_DMAC, [3, 0, 0, 0, 0, 0, 0, 0])?;
    (c.hooks.remove_handler)(c, true, id);
    Ok(())
}

// --- libmpeg_ClearFrameFlags (0x402bb0). ------------------------------------------------------

/// `int libmpeg_ClearFrameFlags(mpeg)` (0x402bb0, `sceMpegClearRefBuff`): clears the flag word
/// (`+0x28`) of each of the six picture records present in the system block at `mpeg+0x40`,
/// read in the original slot order, then returns 1.
pub fn libmpeg_clear_frame_flags(c: &mut Cpu, mpeg: u32) -> u32 {
    let sys = rd32(c, mpeg.wrapping_add(CLEAR_FRAME_SYS));
    for slot in CLEAR_FRAME_SLOTS {
        let record = rd32(c, sys.wrapping_add(slot));
        if record != 0 {
            c.sw(record.wrapping_add(CLEAR_FRAME_FLAGS), 0);
        }
    }
    1
}

// --- leaf_003fd908 (0x003fd908). --------------------------------------------------------------

/// `void leaf_003fd908(void)` (0x003fd908): straight-line leaf that only returns to `ra`.
pub fn leaf_003fd908() {}

// --- libmpeg_SetupFrameBuffers (0x4039f0). ----------------------------------------------------

/// `void libmpeg_SetupFrameBuffers(y0, u0, v0, y1, u1, v1, y2, u2, v2, y, uBuf, vBuf, w, h)`
/// (0x4039f0): computes the uncached plane addresses for three picture slots. Slots 0 and 1
/// get the bases; slot 2 gets `base + n*0x180`, where `n = trunc(w*h/512)` from the signed
/// 32-bit product. The first eight outputs are the register arguments `a0..a3, t0..t3`; the
/// ninth output pointer and the five inputs are stack arguments at `sp+0..sp+0x28`. The
/// ninth pointer is read after the first eight output stores, as in the original.
pub fn libmpeg_setup_frame_buffers(
    c: &mut Cpu,
    y0: u32,
    u0: u32,
    v0: u32,
    y1: u32,
    u1: u32,
    v1: u32,
    y2: u32,
    u2: u32,
) {
    let stack = c.g[SP][0] as u32;
    let h = rd32(c, stack.wrapping_add(0x28));
    let w = rd32(c, stack.wrapping_add(0x20));
    let y = rd32(c, stack.wrapping_add(0x08));
    let u_buf = rd32(c, stack.wrapping_add(0x10));
    let v_buf = rd32(c, stack.wrapping_add(0x18));

    let prod = (w as i32).wrapping_mul(h as i32);
    let q = if prod >= 0 {
        prod
    } else {
        prod.wrapping_add(0x1ff)
    };
    let n = q >> 9;
    let offset = n.wrapping_mul(0x180) as u32;

    let mask = 0x0fff_ffffu32;
    let unc = |a: u32| (a & mask) | 0x2000_0000;
    let adr = |a: u32| unc(a.wrapping_add(offset));

    let cy = unc(y);
    let cu = unc(u_buf);
    let cv = unc(v_buf);
    let ay = adr(y);
    let au = adr(u_buf);
    let av = adr(v_buf);

    c.sw(y0, cy as u64);
    c.sw(u0, cu as u64);
    c.sw(v0, cv as u64);
    c.sw(y1, cy as u64);
    c.sw(u1, cu as u64);
    c.sw(v1, cv as u64);
    c.sw(y2, ay as u64);
    let v_out2 = rd32(c, stack);
    c.sw(u2, au as u64);
    c.sw(v_out2, av as u64);
}

// --- libmpeg_LoadIqMatrix (0x403ad0). ---------------------------------------------------------

/// `void libmpeg_LoadIqMatrix(MpegDec* sys, int ipuCmd, u32 srcAddr)` (0x403ad0): raises
/// callback event 2, waits for the IPU, clears its input FIFO (writes command 0), waits
/// again, stops interrupts, points to-IPU DMA channel 4 at `srcAddr & 0xfffffff` for four
/// quadwords and starts it (`CHCR 0x101`), re-enables interrupts when they were on, issues
/// the IPU command, waits for the IPU, and raises callback event 3. Both callback events use
/// a one-word stack record.
pub fn libmpeg_load_iq_matrix(
    c: &mut Cpu,
    sys_full: u64,
    ipu_cmd_full: u64,
    src_full: u64,
) -> R<()> {
    let sys = sys_full as u32;
    with_stack(c, 0x60, |c, ev| {
        let ev_full = c.g[SP][0];
        let cb = rd32(c, sys.wrapping_add(DEC_CALLBACK));
        c.sw(ev, 2);
        call_full(c, DISPATCH_CALLBACK, [sx(cb), ev_full, 0, 0, 0, 0, 0, 0])?;
        call_full(c, IPU_WAIT_BUSY, [sys_full, 0, 0, 0, 0, 0, 0, 0])?;
        c.sw(IPU_CMD, 0);
        call_full(c, IPU_WAIT_BUSY, [sys_full, 0, 0, 0, 0, 0, 0, 0])?;
        let intr = call_full(c, DINTR, [0; 8])?;
        c.sw(D4_MADR, ((src_full as u32) & 0x0fff_ffff) as u64);
        c.sw(D4_QWC, 4);
        c.sw(D4_CHCR, 0x101);
        if intr != 0 {
            call_full(c, EINTR, [0; 8])?;
        }
        call_full(c, IPU_COMMAND, [sys_full, ipu_cmd_full, 0, 0, 0, 0, 0, 0])?;
        call_full(c, IPU_WAIT_BUSY, [sys_full, 0, 0, 0, 0, 0, 0, 0])?;
        let cb = rd32(c, sys.wrapping_add(DEC_CALLBACK));
        c.sw(ev, 3);
        call_full(c, DISPATCH_CALLBACK, [sx(cb), ev_full, 0, 0, 0, 0, 0, 0])?;
        Ok(())
    })
}

// --- Unsupported MPEG extension stubs (0x403d70..0x403da0). -----------------------------------

fn report_unsupported(c: &mut Cpu, dec_full: u64, msg: u32) -> R<u64> {
    call_full(c, ERROR, [dec_full, sx(msg), 0, 0, 0, 0, 0, 0])
}

/// `void libmpeg_SequenceScalableExtension(int* self)` (0x403d70): tail call
/// `libmpeg_Error(self, "sequenceScalableExtension() ...")`.
pub fn libmpeg_sequence_scalable_extension(c: &mut Cpu, dec_full: u64) -> R<u64> {
    report_unsupported(c, dec_full, SEQ_SCALABLE_MSG)
}

/// `void libmpeg_UnknownExtension(int* self)` (0x403d80): tail call
/// `libmpeg_Error(self, "Unknown Extension")`.
pub fn libmpeg_unknown_extension(c: &mut Cpu, dec_full: u64) -> R<u64> {
    report_unsupported(c, dec_full, UNKNOWN_EXT_MSG)
}

/// `void libmpeg_PictureSpatialScalableExtension(int* self)` (0x403d90): tail call
/// `libmpeg_Error(self, "pictureSpatialScalableExtension() ...")`.
pub fn libmpeg_picture_spatial_scalable_extension(c: &mut Cpu, dec_full: u64) -> R<u64> {
    report_unsupported(c, dec_full, PIC_SPATIAL_MSG)
}

/// `void libmpeg_PictureTemporalScalableExtension(int* self)` (0x403da0): tail call
/// `libmpeg_Error(self, "pictureTemporalScalableExtension() ...")`.
pub fn libmpeg_picture_temporal_scalable_extension(c: &mut Cpu, dec_full: u64) -> R<u64> {
    report_unsupported(c, dec_full, PIC_TEMPORAL_MSG)
}

// --- libmpeg_StopDmaCallback (0x403db0). ------------------------------------------------------

/// `int libmpeg_StopDmaCallback(sys)` (0x403db0): `sceIpuStopDMA(lw(sys+0x40) + 0x4c)`; returns 1.
pub fn libmpeg_stop_dma_callback(c: &mut Cpu, sys: u32) -> R<u32> {
    let sub = rd32(c, sys.wrapping_add(DEC_OUT));
    call_full(
        c,
        SCE_IPU_STOP_DMA,
        [sx(sub.wrapping_add(0x4c)), 0, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(1)
}

// --- libmpeg_SliceHeader (0x4061e8). ----------------------------------------------------------

/// `int libmpeg_SliceHeader(MpegDec* self, a1, int* mbAddress, int* mbIncrement, int* predictors)`
/// (0x4061e8): clears `self+0x11c`, reads the next start code (`NextStartCode`, then
/// `ShowBits(32)`), rejects codes outside `0x101..0x1af` through `Errorf` (returns 2),
/// otherwise flushes 32 bits, reads the row extension (`SliceHeaderTail`) and macroblock
/// address increment, stores the increment through `mbIncrement`, reports the `+0x11c` error
/// flag through `Error` (returns 1), and on success computes
/// `(((row << 7) + (startCode & 0xff) - 1) * self[0x12c] + mbIncrement) - 1` into
/// `mbAddress`, stores increment 1 through `mbIncrement` and `self+0x1b0`, clears the eight
/// predictor words in the original store order, and returns 0.
pub fn libmpeg_slice_header(
    c: &mut Cpu,
    self_full: u64,
    mb_address: u32,
    mb_increment: u32,
    predictors: u32,
) -> R<u32> {
    let mut pos = SlicePos {
        address: rd32(c, mb_address),
        increment: rd32(c, mb_increment),
    };
    let mut preds = read_words::<8>(c, predictors);
    let r = libmpeg_slice_header_value(c, self_full, &mut pos, &mut preds);
    // Words the old body did not reach keep their value.
    c.sw(mb_address, pos.address as u64);
    c.sw(mb_increment, pos.increment as u64);
    write_words(c, predictors, &preds);
    r
}

/// The macroblock address and increment a slice header sets (the guest's `mbAddress` and
/// `mbIncrement` words).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SlicePos {
    pub address: u32,
    pub increment: u32,
}

/// The owned core of `libmpeg_SliceHeader`: `pos` and the eight predictor words `predictors`
/// are in/out values (only written where the old body wrote them).
pub fn libmpeg_slice_header_value(
    c: &mut Cpu,
    self_full: u64,
    pos: &mut SlicePos,
    predictors: &mut [u32; 8],
) -> R<u32> {
    let me = self_full as u32;
    c.sw(me.wrapping_add(DEC_ERROR), 0);
    call_full(c, NEXT_START_CODE, [self_full, 0, 0, 0, 0, 0, 0, 0])?;
    let sc_full = call_full(c, SHOW_BITS, [self_full, 0x20, 0, 0, 0, 0, 0, 0])?;
    let start_code = sc_full as u32;
    if start_code.wrapping_sub(0x101) >= 0xaf {
        call_full(
            c,
            ERRORF,
            [self_full, sx(SLICE_ERRF_MSG), sc_full, 0, 0, 0, 0, 0],
        )?;
        return Ok(2);
    }
    call_full(c, FLUSH_BITS, [self_full, 0x20, 0, 0, 0, 0, 0, 0])?;
    let row_ext_full = call_full(c, SLICE_HEADER_TAIL, [self_full, 0, 0, 0, 0, 0, 0, 0])?;
    let mb_inc_full = call_full(
        c,
        MACROBLOCK_ADDRESS_INCREMENT,
        [self_full, 0, 0, 0, 0, 0, 0, 0],
    )?;
    pos.increment = mb_inc_full as u32;
    let flagged = rd32(c, me.wrapping_add(DEC_ERROR));
    if flagged != 0 {
        call_full(c, ERROR, [self_full, sx(SLICE_ERR_MSG), 0, 0, 0, 0, 0, 0])?;
        return Ok(1);
    }
    let row_ext = row_ext_full as u32;
    let v1 = row_ext
        .wrapping_shl(7)
        .wrapping_add(start_code & 0xff)
        .wrapping_sub(1);
    let stride = rd32(c, me.wrapping_add(DEC_ROW_STRIDE));
    let prod = (v1 as i32).wrapping_mul(stride as i32) as u32;
    pos.address = prod.wrapping_add(mb_inc_full as u32).wrapping_sub(1);
    pos.increment = 1;
    c.sw(me.wrapping_add(DEC_DONE), 1);
    *predictors = [0; 8];
    Ok(0)
}

// --- libmpeg_IpuCommand (0x406df0). -----------------------------------------------------------

/// `void libmpeg_IpuCommand(MpegDec* d, u32 cmd)` (0x406df0): writes `cmd` to `IPU_CMD`,
/// then stores the command table word for `cmd >> 28` at `d+0x818`. Leaves (returns) the table
/// word in `v0`, sign-extended as the old `lw` did.
pub fn libmpeg_ipu_command(c: &mut Cpu, dec: u32, cmd: u32) -> u32 {
    let index = (cmd >> 28) as u32;
    c.sw(IPU_CMD, cmd as u64);
    let table_addr = index.wrapping_shl(2).wrapping_add(IPU_CMD_TABLE);
    let word = rd32(c, table_addr);
    c.sw(dec.wrapping_add(DEC_CMD_WORD), word as u64);
    word
}

// --- libmpeg_IpuWaitBusy (0x406e20). ----------------------------------------------------------

/// `void libmpeg_IpuWaitBusy(MpegDec* d)` (0x406e20): waits while the IPU is busy
/// (`(IPU_CTRL & 0x80004000) == 0x80000000`), calling `libmpeg_CallbackNodata(d->callback)`
/// every 5002 polls and resetting its counter after each callback.
pub fn libmpeg_ipu_wait_busy(c: &mut Cpu, dec: u32) -> R<()> {
    if !ipu_busy(c) {
        return Ok(());
    }
    let mut polls = 0u32;
    let mut callbacks = 0u32;
    loop {
        wait_tick(
            c,
            dec,
            &mut polls,
            &mut callbacks,
            "libmpeg_IpuWaitBusy: the IPU stays busy",
        )?;
        if !ipu_busy(c) {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, 0x0040_6e80);
        }
    }
    Ok(())
}

// --- libmpeg_IpuVdec (0x406f78). --------------------------------------------------------------

/// `int libmpeg_IpuVdec(MpegDec* d, int type)` (0x406f78): starts the IPU variable-length
/// decode command `(type << 26) | 0x30000000`, waits for the IPU command result to become
/// nonnegative (callback every 5002 polls), then stores the result window at `d+0x838`, the
/// bit count at `d+0x83c` (`32`, or `(-IPU_BP) & 0x1f` when the 64-bit `TOP` word is
/// negative), the `result == 0` flag at `d+0x11c`, and returns the sign-extended low 16 bits
/// of the result.
pub fn libmpeg_ipu_vdec(c: &mut Cpu, dec: u32, typ: u32) -> R<u32> {
    wait_ipu_idle(c, dec, 0x0040_6fc8, "libmpeg_IpuVdec: the IPU stays busy")?;
    let cmd_low = typ.wrapping_shl(26) | 0x3000_0000;
    let index = ((cmd_low as i32) >> 28) as u32;
    c.sw(IPU_CMD, cmd_low as u64);
    let table_addr = index.wrapping_shl(2).wrapping_add(IPU_CMD_TABLE);
    let mut result = c.ld(IPU_CMD);
    let table_word = rd32(c, table_addr);
    c.sw(dec.wrapping_add(DEC_CMD_WORD), table_word as u64);
    if (result as i64) < 0 {
        let mut polls = 0u32;
        let mut callbacks = 0u32;
        loop {
            wait_tick(
                c,
                dec,
                &mut polls,
                &mut callbacks,
                "libmpeg_IpuVdec: the IPU result stays negative",
            )?;
            result = c.ld(IPU_CMD);
            if (result as i64) >= 0 {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, 0x0040_7058);
            }
        }
    }
    let top = c.ld(IPU_TOP_LD);
    let top_low = top as u32;
    let bit_pos = rd32(c, IPU_BP) & 0x1f;
    c.sw(dec.wrapping_add(DEC_WINDOW), top_low as u64);
    let bits = if (top as i64) >= 0 {
        32u32
    } else {
        0u32.wrapping_sub(bit_pos) & 0x1f
    };
    c.sw(dec.wrapping_add(DEC_BITS), bits as u64);
    let result_low = result as u32;
    let flag = (result_low == 0) as u32;
    c.sw(dec.wrapping_add(DEC_ERROR), flag as u64);
    let ret = ((result_low as u16) as i16) as i32 as u32;
    Ok(ret)
}

// --- libmpeg_ShowBits (0x4070f0). -------------------------------------------------------------

/// `u32 libmpeg_ShowBits(MpegDec* d, int n)` (0x4070f0): the next `n` bits of the stream,
/// not consumed. When the decoder's pending command word (`d+0x818`) is nonzero or its
/// cached bit count (`d+0x83c`) is below `n`, waits for the IPU, issues the read command
/// `0x40000000`, stores command-table[4] at `d+0x818`, waits for the command through
/// `libmpeg_IpuWaitCmd(d)` and caches the sign-extended result at `d+0x838` with 32 bits at
/// `d+0x83c`. Returns `window >> ((-n) & 31)` (sign-extended as `sx` in `v0`).
pub fn libmpeg_show_bits(c: &mut Cpu, dec_full: u64, n_full: u64) -> R<u32> {
    let dec = dec_full as u32;
    let window;
    let need_wait = rd32(c, dec.wrapping_add(DEC_CMD_WORD)) != 0
        || (rd32(c, dec.wrapping_add(DEC_BITS)) as i32 as i64) < (n_full as i64);
    if need_wait {
        wait_ipu_idle(c, dec, 0x0040_7150, "libmpeg_ShowBits: the IPU stays busy")?;
        c.sw(IPU_CMD, 0x4000_0000);
        let table_word = rd32(c, IPU_CMD_TABLE.wrapping_add(0x10));
        c.sw(dec.wrapping_add(DEC_CMD_WORD), table_word as u64);
        let res = call_full(c, IPU_WAIT_CMD, [dec_full, 0, 0, 0, 0, 0, 0, 0])?;
        let res_low = res as u32;
        c.sw(dec.wrapping_add(DEC_WINDOW), (res_low as i32 as i64) as u64);
        c.sw(dec.wrapping_add(DEC_BITS), 0x20);
        window = rd32(c, dec.wrapping_add(DEC_WINDOW));
    } else {
        window = rd32(c, dec.wrapping_add(DEC_WINDOW));
    }
    let shift = 0u32.wrapping_sub(n_full as u32) & 31;
    Ok(window.wrapping_shr(shift))
}

// --- libmpeg_FlushBits (0x4071f8). ------------------------------------------------------------

/// `void libmpeg_FlushBits(MpegDec* d, int n)` (0x4071f8): consumes `n` bits. Waits while
/// the IPU is busy, writes the flush command `n | 0x40000000` to `IPU_CMD`, stores the
/// command table word for the command nibble at `d+0x818`, waits for the command through
/// `libmpeg_IpuWaitCmd(d)`, then stores 32 bits at `d+0x83c` and the sign-extended low word
/// of the result at `d+0x838`.
pub fn libmpeg_flush_bits(c: &mut Cpu, dec_full: u64, n_full: u64) -> R<()> {
    let dec = dec_full as u32;
    wait_ipu_idle(c, dec, 0x0040_7240, "libmpeg_FlushBits: the IPU stays busy")?;
    let command = n_full | 0x4000_0000;
    c.sw(IPU_CMD, (command as u32) as u64);
    let index = ((command as u32) >> 28) as u32;
    let table_addr = index.wrapping_shl(2).wrapping_add(IPU_CMD_TABLE);
    let table_word = rd32(c, table_addr);
    c.sw(dec.wrapping_add(DEC_CMD_WORD), table_word as u64);
    let res = call_full(c, IPU_WAIT_CMD, [dec_full, 0, 0, 0, 0, 0, 0, 0])?;
    let res_low = res as u32;
    c.sw(dec.wrapping_add(DEC_BITS), 0x20);
    c.sw(dec.wrapping_add(DEC_WINDOW), (res_low as i32 as i64) as u64);
    Ok(())
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_u32(c: &mut Cpu, ra: u64, r: R<u32>) {
    if let Ok(v) = r {
        set_ret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_libmpeg_ipu_csc(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = libmpeg_ipu_csc(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_void(c, ra, r);
}

fn a_libmpeg_ipu_csc_dma(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = libmpeg_ipu_csc_dma(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_void(c, ra, r);
}

fn a_libmpeg_clear_frame_flags(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = libmpeg_clear_frame_flags(c, arg(c, 0));
    done_u32(c, ra, Ok(r));
}

fn a_leaf_003fd908(c: &mut Cpu) {
    let ra = c.g[RA][0];
    leaf_003fd908();
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn a_libmpeg_setup_frame_buffers(c: &mut Cpu) {
    let ra = c.g[RA][0];
    libmpeg_setup_frame_buffers(
        c,
        arg(c, 0),
        arg(c, 1),
        arg(c, 2),
        arg(c, 3),
        arg(c, 4),
        arg(c, 5),
        arg(c, 6),
        arg(c, 7),
    );
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn a_libmpeg_load_iq_matrix(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = libmpeg_load_iq_matrix(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_void(c, ra, r);
}

macro_rules! stub_adapter {
    ($name:ident, $core:ident) => {
        fn $name(c: &mut Cpu) {
            let ra = c.g[RA][0];
            let r = $core(c, arg64(c, 0));
            done_u64(c, ra, r);
        }
    };
}

stub_adapter!(
    a_libmpeg_sequence_scalable_extension,
    libmpeg_sequence_scalable_extension
);
stub_adapter!(a_libmpeg_unknown_extension, libmpeg_unknown_extension);
stub_adapter!(
    a_libmpeg_picture_spatial_scalable_extension,
    libmpeg_picture_spatial_scalable_extension
);
stub_adapter!(
    a_libmpeg_picture_temporal_scalable_extension,
    libmpeg_picture_temporal_scalable_extension
);

fn a_libmpeg_stop_dma_callback(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = libmpeg_stop_dma_callback(c, arg(c, 0));
    done_u32(c, ra, r);
}

fn a_libmpeg_slice_header(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = libmpeg_slice_header(c, arg64(c, 0), arg(c, 2), arg(c, 3), arg(c, 4));
    done_u32(c, ra, r);
}

fn a_libmpeg_ipu_command(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let v = libmpeg_ipu_command(c, arg(c, 0), arg(c, 1));
    done_u32(c, ra, Ok(v));
}

fn a_libmpeg_ipu_wait_busy(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = libmpeg_ipu_wait_busy(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_libmpeg_ipu_vdec(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = libmpeg_ipu_vdec(c, arg(c, 0), arg(c, 1));
    done_u32(c, ra, r);
}

fn a_libmpeg_show_bits(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = libmpeg_show_bits(c, arg64(c, 0), arg64(c, 1));
    done_u32(c, ra, r);
}

fn a_libmpeg_flush_bits(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = libmpeg_flush_bits(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0040_8b80, a_libmpeg_ipu_csc, "libmpeg_IpuCsc"),
    (0x0040_8df0, a_libmpeg_ipu_csc_dma, "libmpeg_IpuCscDma"),
    (
        0x0040_2bb0,
        a_libmpeg_clear_frame_flags,
        "libmpeg_ClearFrameFlags",
    ),
    (0x003f_d908, a_leaf_003fd908, "leaf_003fd908"),
    (
        0x0040_39f0,
        a_libmpeg_setup_frame_buffers,
        "libmpeg_SetupFrameBuffers",
    ),
    (
        0x0040_3ad0,
        a_libmpeg_load_iq_matrix,
        "libmpeg_LoadIqMatrix",
    ),
    (
        0x0040_3d70,
        a_libmpeg_sequence_scalable_extension,
        "libmpeg_SequenceScalableExtension",
    ),
    (
        0x0040_3d80,
        a_libmpeg_unknown_extension,
        "libmpeg_UnknownExtension",
    ),
    (
        0x0040_3d90,
        a_libmpeg_picture_spatial_scalable_extension,
        "libmpeg_PictureSpatialScalableExtension",
    ),
    (
        0x0040_3da0,
        a_libmpeg_picture_temporal_scalable_extension,
        "libmpeg_PictureTemporalScalableExtension",
    ),
    (
        0x0040_3db0,
        a_libmpeg_stop_dma_callback,
        "libmpeg_StopDmaCallback",
    ),
    (0x0040_61e8, a_libmpeg_slice_header, "libmpeg_SliceHeader"),
    (0x0040_6df0, a_libmpeg_ipu_command, "libmpeg_IpuCommand"),
    (0x0040_6e20, a_libmpeg_ipu_wait_busy, "libmpeg_IpuWaitBusy"),
    (0x0040_6f78, a_libmpeg_ipu_vdec, "libmpeg_IpuVdec"),
    (0x0040_70f0, a_libmpeg_show_bits, "libmpeg_ShowBits"),
    (0x0040_71f8, a_libmpeg_flush_bits, "libmpeg_FlushBits"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{Rng, DATA, SP};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, T0, T1, T2, T3, V0};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_ee_rt::Cpu;
    use std::ptr::addr_of_mut;

    /// This module's gate word and magic (`target/gate/native/n31/gates.tsv` row `seg_2fe810_10`).
    const GATE: u32 = DATA + 0x4630;
    const MAGIC: u32 = 0x5e31_0021;

    // Private fixture range: DATA + 0x1740000 .. DATA + 0x1780000.
    const FIX: u32 = DATA + 0x174_0000;
    const CFG: u32 = FIX;
    const RESULT: u32 = FIX + 0x100;
    const OBJ: u32 = FIX + 0x1000;
    const BUF: u32 = FIX + 0x2000;
    const SYS: u32 = FIX + 0x3000;
    const JOURNAL: u32 = FIX + 0x4000;

    // CFG words shared by the gated fakes.
    const CFG_DINTR: u32 = 0x00; // u64
    const CFG_EINTR: u32 = 0x08; // u64
    const CFG_DISPATCH_RET: u32 = 0x10; // u64
    const CFG_WAIT_RET: u32 = 0x18; // u64
    const CFG_CMD_RET: u32 = 0x20; // u64
    const CFG_STOP_RET: u32 = 0x28; // u64
    const CFG_ERROR_RET: u32 = 0x30; // u64
    const CFG_ERRORF_RET: u32 = 0x38; // u64
    const CFG_SHOW_BITS: u32 = 0x40; // u64
    const CFG_ROW_EXT: u32 = 0x48; // u64
    const CFG_MB_INC: u32 = 0x50; // u64
    const CFG_WAITCMD_RET: u32 = 0x58; // u64
    const CFG_CALLBACK_RET: u32 = 0x60; // u64
    const CFG_NEXT_RET: u32 = 0x68; // u64
    const CFG_FLUSH_RET: u32 = 0x70; // u64
    const CFG_MB_FLAG: u32 = 0x78; // u32
    const CFG_DISPATCH_MUT_ADDR: u32 = 0x7c; // u32
    const CFG_DISPATCH_MUT_VAL: u32 = 0x80; // u32
    const CFG_CALLBACK_COUNT: u32 = 0x84; // u32
    const CFG_DISPATCH_COUNT: u32 = 0x88; // u32
    /// Nonzero: the first dispatch plays the chunk handler of `libmpeg_IpuCscDma` (the old
    /// body's stack state at `a1 + 0x20`, the typed side's `CscXfer`): every chunk is fed
    /// (`cnt = n`) and the stop flag is `CFG_CSC_STOP`.
    const CFG_CSC_FEED: u32 = 0x8c; // u32
    const CFG_CSC_STOP: u32 = 0x90; // u32

    /// IPU input FIFO (the fixture feeds a quadword through it on some IpuVdec seeds).
    const IPU_IN_FIFO: u32 = 0x1000_7010;

    fn cfg32(c: &mut Cpu, off: u32) -> u32 {
        c.bus.read32(CFG + off)
    }

    fn cfg64(c: &mut Cpu, off: u32) -> u64 {
        c.bus.read64(CFG + off)
    }

    fn begin(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.bus.write32(GATE, MAGIC);
        r
    }

    fn full64(r: &mut Rng) -> u64 {
        ((r.next_u32() as u64) << 32) | r.next_u32() as u64
    }

    fn pick_full(r: &mut Rng, seed: u32) -> u64 {
        match seed % 6 {
            0 => 0,
            1 => u64::MAX,
            2 => 0x0000_0001_0000_0000,
            3 => 0x8000_0000_0000_0001,
            4 => 0xdead_beef_1234_5678,
            _ => full64(r),
        }
    }

    // --- Gated fake callees. All share this module's gate; answers come from CFG. -------------

    fn fake_dintr(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_dintr),
                ssx3_ee::s15::f_0042c078__generated,
            );
        }
        c.g[V0][0] = cfg64(c, CFG_DINTR);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_eintr(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_eintr),
                ssx3_ee::s15::f_0042c0c0__generated,
            );
        }
        c.g[V0][0] = cfg64(c, CFG_EINTR);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_callback_nodata(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_callback_nodata),
                ssx3_ee::s15::f_00402c80__generated,
            );
        }
        let n = cfg32(c, CFG_CALLBACK_COUNT);
        c.bus.write32(CFG + CFG_CALLBACK_COUNT, n.wrapping_add(1));
        // Reset the IPU so the busy bit clears (the fixture's busy IPU is a starved command).
        c.sw(IPU_CTRL, 0x4000_0000);
        c.g[V0][0] = cfg64(c, CFG_CALLBACK_RET);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_dispatch(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_dispatch),
                ssx3_ee::s15::f_00402c30__generated,
            );
        }
        let ev_ptr = c.g[A1][0] as u32;
        let ev = c.bus.read32(ev_ptr);
        let n = cfg32(c, CFG_DISPATCH_COUNT);
        c.bus.write32(JOURNAL.wrapping_add(4 * n), ev);
        c.bus.write32(CFG + CFG_DISPATCH_COUNT, n.wrapping_add(1));
        if n == 0 {
            let addr = cfg32(c, CFG_DISPATCH_MUT_ADDR);
            if addr != 0 {
                let val = cfg32(c, CFG_DISPATCH_MUT_VAL);
                c.bus.write32(addr, val);
            }
        }
        if cfg32(c, CFG_CSC_FEED) != 0 {
            // The old body's state (cnt +0, stop +4, n +0x10 from `a1 + 0x20`); on the typed
            // side these words are scratch below its event record, and the state is the value.
            let state = ev_ptr.wrapping_add(0x20);
            let stop = cfg32(c, CFG_CSC_STOP);
            let n = c.bus.read32(state + 0x10);
            c.bus.write32(state, n);
            c.bus.write32(state + 4, stop);
            let x = c.state::<CscXfer>();
            x.cnt = x.n;
            x.stop = stop;
        }
        // Finish the DMA channel 3 transfer and leave the IPU idle for libmpeg_IpuCsc.
        c.sw(D3_CHCR, 0);
        c.sw(IPU_CTRL, 0x4000_0000);
        c.g[V0][0] = cfg64(c, CFG_DISPATCH_RET);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_ipu_wait_busy(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_ipu_wait_busy),
                ssx3_ee::s15::f_00406e20__generated,
            );
        }
        c.g[V0][0] = cfg64(c, CFG_WAIT_RET);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_ipu_command(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_ipu_command),
                ssx3_ee::s15::f_00406df0__generated,
            );
        }
        c.g[V0][0] = cfg64(c, CFG_CMD_RET);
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
        c.g[V0][0] = cfg64(c, CFG_WAITCMD_RET);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_stop_dma(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_stop_dma),
                ssx3_ee::s15::f_00409400__generated,
            );
        }
        c.g[V0][0] = cfg64(c, CFG_STOP_RET);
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
        c.g[V0][0] = cfg64(c, CFG_ERROR_RET);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_errorf(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_errorf),
                ssx3_ee::s15::f_00403470__generated,
            );
        }
        c.g[V0][0] = cfg64(c, CFG_ERRORF_RET);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_next_start(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_next_start),
                ssx3_ee::s15::f_00407438__generated,
            );
        }
        c.g[V0][0] = cfg64(c, CFG_NEXT_RET);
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
        c.g[V0][0] = cfg64(c, CFG_SHOW_BITS);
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
        c.g[V0][0] = cfg64(c, CFG_FLUSH_RET);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_slice_tail(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_slice_tail),
                ssx3_ee::s15::f_004074b8__generated,
            );
        }
        c.g[V0][0] = cfg64(c, CFG_ROW_EXT);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_mb_inc(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_mb_inc),
                ssx3_ee::s15::f_00405fb8__generated,
            );
        }
        let v = cfg64(c, CFG_MB_INC);
        if cfg32(c, CFG_MB_FLAG) != 0 {
            let me = c.g[A0][0] as u32;
            c.bus.write32(me.wrapping_add(0x11c), 1);
        }
        c.g[V0][0] = v;
        c.pc = c.g[RA][0] as u32;
    }

    fn install_fakes() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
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
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_00402C80),
                fake_callback_nodata,
                prev_cell(fake_callback_nodata),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_00402C30),
                fake_dispatch,
                prev_cell(fake_dispatch),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_00406E20),
                fake_ipu_wait_busy,
                prev_cell(fake_ipu_wait_busy),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_00406DF0),
                fake_ipu_command,
                prev_cell(fake_ipu_command),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_00406EC8),
                fake_ipu_wait_cmd,
                prev_cell(fake_ipu_wait_cmd),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_00409400),
                fake_stop_dma,
                prev_cell(fake_stop_dma),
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
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_00407438),
                fake_next_start,
                prev_cell(fake_next_start),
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
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_004074B8),
                fake_slice_tail,
                prev_cell(fake_slice_tail),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_00405FB8),
                fake_mb_inc,
                prev_cell(fake_mb_inc),
            );
        });
    }

    macro_rules! pair_u64 {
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

    macro_rules! pair_void {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
            }
        };
    }

    /// Put a genuinely busy IPU in the fixture: a VDEC command with one macroblock and no
    /// input data starves in the IPU model and keeps the busy bit set until a reset.
    fn make_ipu_busy(c: &mut Cpu) {
        c.bus.write32(IPU_CMD, 0x3000_0001);
    }

    // --- libmpeg_IpuCsc. ---------------------------------------------------------------------
    // Branches reached: DIntr whole-word zero/nonzero (including high-bit-only nonzero, so
    // EIntr runs or not), address masking, quadword shift wrap, command OR with high n bits,
    // callback event 4 through the one-word record. Not reached: the bodies of the two
    // no-callback busy waits and the DMA STR wait (the fixture leaves the IPU idle and the
    // Dispatch fake clears D3_CHCR; those loops have no callback to clear them).
    pair_void!(
        old_ipu_csc,
        new_ipu_csc,
        ssx3_ee::s15::f_00408b80__generated,
        a_libmpeg_ipu_csc
    );

    #[test]
    fn libmpeg_ipu_csc_boundary() {
        install_fakes();
        fakes::boundary_mapped(
            old_ipu_csc,
            new_ipu_csc,
            64,
            &|c, seed| {
                let mut r = begin(c, seed, 0x0040_8b80);
                let dec = OBJ;
                c.bus.write32(dec + DEC_CALLBACK, BUF);
                let intr = match seed % 4 {
                    0 => 0,
                    1 => 1,
                    2 => 0x0000_0001_0000_0000,
                    _ => full64(&mut r) | 1,
                };
                c.bus.write64(CFG + CFG_DINTR, intr);
                c.bus.write64(CFG + CFG_EINTR, full64(&mut r));
                c.bus.write64(CFG + CFG_CMD_RET, full64(&mut r));
                c.bus.write64(CFG + CFG_DISPATCH_RET, full64(&mut r));
                let hi = if seed % 5 == 0 {
                    0x0000_0001_0000_0000u64
                } else {
                    0
                };
                c.g[A0][0] = hi | dec as u64;
                c.g[A1][0] = if seed % 3 == 0 {
                    full64(&mut r)
                } else {
                    r.next_u32() as u64
                };
                let n = match seed % 8 {
                    0 => 0,
                    1 => 1,
                    2 => 0x3ff,
                    3 => 0xffff_ffff,
                    4 => 0x8000_0000,
                    _ => r.next_u32(),
                };
                let hi_n = if seed % 2 == 0 {
                    0
                } else {
                    0xffff_ffff_0000_0000u64
                };
                c.g[A2][0] = hi_n | n as u64;
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- libmpeg_IpuCscDma. ------------------------------------------------------------------
    // Branches reached: DIntr whole-word zero/nonzero (EIntr or not), address masking and the
    // `+0xffc00` state address, `n = size / 1023 + 1` for sizes below, at and above one chunk
    // and negative ones, the handler stop flag set (libmpeg_Error with the message) or clear,
    // event 4 through the one-word record, the handler registration (channel 3, argument 0) and
    // removal. The first dispatch plays the chunk handler (all chunks fed), so the chunk wait
    // is not entered; the handler's own steps are tested in `seg_2fe810_11`. Not reached: the
    // bodies of the two IPU waits and the chunk wait (the fixture IPU is idle and the handler
    // finished before the wait).
    pair_void!(
        old_ipu_csc_dma,
        new_ipu_csc_dma,
        ssx3_ee::s15::f_00408df0__generated,
        a_libmpeg_ipu_csc_dma
    );

    /// The old body's kernel calls as the typed side makes them: handler registration with
    /// argument 0 (the old body passed a stack pointer); the guarded `Enable/DisableDmac`
    /// wrappers are guest calls on both sides.
    fn csc_dma_map(c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        if matches!(r[0] as u32, ENABLE_DMAC | DISABLE_DMAC) {
            return fakes::Map::Keep;
        }
        match fakes::kernel_map(c, r) {
            fakes::Map::As(mut a) if a[0] == fakes::hook::ADD_HANDLER as u64 => {
                a[4] = 0;
                fakes::Map::As(a)
            }
            m => m,
        }
    }

    #[test]
    fn libmpeg_ipu_csc_dma_boundary() {
        install_fakes();
        fakes::boundary_mapped(
            old_ipu_csc_dma,
            new_ipu_csc_dma,
            64,
            &|c, seed| {
                let mut r = begin(c, seed, 0x0040_8df0);
                let dec = OBJ;
                c.bus.write32(dec + DEC_CALLBACK, BUF);
                let intr = match seed % 4 {
                    0 => 0,
                    1 => 1,
                    2 => 0x0000_0001_0000_0000,
                    _ => full64(&mut r) | 1,
                };
                c.bus.write64(CFG + CFG_DINTR, intr);
                c.bus.write64(CFG + CFG_EINTR, full64(&mut r));
                c.bus.write64(CFG + CFG_ERROR_RET, full64(&mut r));
                c.bus.write64(CFG + CFG_DISPATCH_RET, full64(&mut r));
                c.bus.write32(CFG + CFG_CSC_FEED, 1);
                c.bus.write32(CFG + CFG_CSC_STOP, (seed % 3 == 0) as u32);
                let hi = if seed % 5 == 0 {
                    0x0000_0001_0000_0000u64
                } else {
                    0
                };
                c.g[A0][0] = hi | dec as u64;
                c.g[A1][0] = if seed % 3 == 1 {
                    full64(&mut r)
                } else {
                    r.next_u32() as u64
                };
                let size = match seed % 8 {
                    0 => 0,
                    1 => 1,
                    2 => 0x3ff,
                    3 => 0x3fe,
                    4 => 0x2000,
                    5 => 0xffff_ffff,
                    6 => 0x8000_0000,
                    _ => r.next_u32(),
                };
                let hi_n = if seed % 2 == 0 {
                    0
                } else {
                    0xffff_ffff_0000_0000u64
                };
                c.g[A2][0] = hi_n | size as u64;
                c.g[A3][0] = full64(&mut r);
            },
            csc_dma_map,
            &[],
        );
    }

    // --- libmpeg_ClearFrameFlags. ------------------------------------------------------------
    // Branches: each of the six slots present (record nonzero, flag cleared) or absent (zero);
    // all 64 presence patterns are visited.
    pair_u64!(
        old_clear_frame_flags,
        new_clear_frame_flags,
        ssx3_ee::s15::f_00402bb0__generated,
        a_libmpeg_clear_frame_flags
    );

    #[test]
    fn libmpeg_clear_frame_flags_boundary() {
        fakes::boundary_mapped(
            old_clear_frame_flags,
            new_clear_frame_flags,
            64,
            &|c, seed| {
                let mut r = begin(c, seed, 0x0040_2bb0);
                let rec = BUF;
                c.bus.write32(OBJ + CLEAR_FRAME_SYS, SYS);
                for (i, slot) in CLEAR_FRAME_SLOTS.iter().enumerate() {
                    let present = (seed >> i) & 1;
                    let record = if present != 0 {
                        rec + 0x100 * i as u32
                    } else {
                        0
                    };
                    c.bus.write32(SYS + *slot, record);
                    if record != 0 {
                        c.bus.write32(record + CLEAR_FRAME_FLAGS, r.next_u32());
                    }
                }
                let hi = if seed % 4 == 0 {
                    0xdead_beef_0000_0000u64
                } else {
                    0
                };
                c.g[A0][0] = hi | OBJ as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- leaf_003fd908. Leaf (no calls): boundary_mapped with the kernel map and no skips.
    // The return word is stored to compare that v0 is left untouched.
    pair_u64!(
        old_leaf_003fd908,
        new_leaf_003fd908,
        ssx3_ee::s15::f_003fd908__generated,
        a_leaf_003fd908
    );

    #[test]
    fn leaf_003fd908_boundary() {
        fakes::boundary_mapped(
            old_leaf_003fd908,
            new_leaf_003fd908,
            32,
            &|c, seed| {
                let _r = begin(c, seed, 0x003f_d908);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- libmpeg_SetupFrameBuffers. ----------------------------------------------------------
    // Branches: signed product nonnegative and negative (truncating /512), zero/negative/large
    // width and height (including overflow wraps), base masking and uncached bit; aliased
    // output pointers and the late read of the ninth (stack) output pointer. Stores happen in
    // the original order.
    pair_void!(
        old_setup_frame_buffers,
        new_setup_frame_buffers,
        ssx3_ee::s15::f_004039f0__generated,
        a_libmpeg_setup_frame_buffers
    );

    #[test]
    fn libmpeg_setup_frame_buffers_boundary() {
        fakes::boundary_mapped(
            old_setup_frame_buffers,
            new_setup_frame_buffers,
            96,
            &|c, seed| {
                let mut r = begin(c, seed, 0x0040_39f0);
                let w = match seed % 6 {
                    0 => 0,
                    1 => 1,
                    2 => 512,
                    3 => 0xffff_ffff,
                    4 => 0x8000_0000,
                    _ => r.next_u32(),
                };
                let h = match (seed / 6) % 6 {
                    0 => 0,
                    1 => 1,
                    2 => 512,
                    3 => 0xffff_ffff,
                    4 => 0x8000_0000,
                    _ => r.next_u32(),
                };
                let y = r.next_u32();
                let u = r.next_u32();
                let v = r.next_u32();
                c.bus.write32(SP + 0x00, BUF + 0x300);
                c.bus.write32(SP + 0x08, y);
                c.bus.write32(SP + 0x10, u);
                c.bus.write32(SP + 0x18, v);
                c.bus.write32(SP + 0x20, w);
                c.bus.write32(SP + 0x28, h);
                let base = BUF + 0x200;
                let ptrs: [u32; 8] = if seed % 7 == 0 {
                    [base; 8]
                } else {
                    [
                        base,
                        base + 0x10,
                        base + 0x20,
                        base + 0x30,
                        base + 0x40,
                        base + 0x50,
                        base + 0x60,
                        base + 0x70,
                    ]
                };
                for (i, p) in ptrs.iter().enumerate() {
                    let hi = if seed % 3 == 0 {
                        0x1234_0000_0000_0000u64
                    } else {
                        0
                    };
                    let reg = [A0, A1, A2, A3, T0, T1, T2, T3][i];
                    c.g[reg][0] = hi | *p as u64;
                }
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- libmpeg_LoadIqMatrix. ---------------------------------------------------------------
    // Branches: DIntr whole-word zero/nonzero (EIntr or not), callback object reload after the
    // first Dispatch fake may replace sys+0x858 (second event uses the new pointer), source
    // address masking, event records 2 and 3 written to the fixture journal.
    pair_void!(
        old_load_iq_matrix,
        new_load_iq_matrix,
        ssx3_ee::s15::f_00403ad0__generated,
        a_libmpeg_load_iq_matrix
    );

    #[test]
    fn libmpeg_load_iq_matrix_boundary() {
        install_fakes();
        fakes::boundary_mapped(
            old_load_iq_matrix,
            new_load_iq_matrix,
            64,
            &|c, seed| {
                let mut r = begin(c, seed, 0x0040_3ad0);
                let sys = SYS;
                c.bus.write32(sys + DEC_CALLBACK, BUF);
                let intr = match seed % 4 {
                    0 => 0,
                    1 => 1,
                    2 => 0x0000_0001_0000_0000,
                    _ => full64(&mut r) | 1,
                };
                c.bus.write64(CFG + CFG_DINTR, intr);
                c.bus.write64(CFG + CFG_EINTR, full64(&mut r));
                c.bus.write64(CFG + CFG_DISPATCH_RET, full64(&mut r));
                c.bus.write64(CFG + CFG_WAIT_RET, full64(&mut r));
                c.bus.write64(CFG + CFG_CMD_RET, full64(&mut r));
                if seed % 3 == 0 {
                    c.bus
                        .write32(CFG + CFG_DISPATCH_MUT_ADDR, sys + DEC_CALLBACK);
                    c.bus.write32(CFG + CFG_DISPATCH_MUT_VAL, BUF + 0x100);
                }
                let hi = if seed % 5 == 0 {
                    0xffff_ffff_0000_0000u64
                } else {
                    0
                };
                c.g[A0][0] = hi | sys as u64;
                c.g[A1][0] = hi ^ full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = 0;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- The four unsupported-extension stubs. ------------------------------------------------
    // Branches: straight-line tail call to libmpeg_Error with the whole incoming self lane and
    // the message pointer; the fake returns a full 64-bit v0 which is kept whole.
    macro_rules! stub_boundary {
        ($test:ident, $old:ident, $new:ident, $entry:expr, $gen:expr, $adm:ident) => {
            pair_u64!($old, $new, $gen, $adm);

            #[test]
            fn $test() {
                install_fakes();
                fakes::boundary_mapped(
                    $old,
                    $new,
                    32,
                    &|c, seed| {
                        let mut r = begin(c, seed, $entry);
                        c.bus.write64(CFG + CFG_ERROR_RET, full64(&mut r));
                        c.g[A0][0] = pick_full(&mut r, seed);
                        c.g[A1][0] = full64(&mut r);
                        c.g[A2][0] = full64(&mut r);
                        c.g[A3][0] = full64(&mut r);
                    },
                    fakes::kernel_map,
                    &[],
                );
            }
        };
    }

    stub_boundary!(
        libmpeg_sequence_scalable_extension_boundary,
        old_sequence_scalable,
        new_sequence_scalable,
        0x0040_3d70,
        ssx3_ee::s15::f_00403d70__generated,
        a_libmpeg_sequence_scalable_extension
    );

    stub_boundary!(
        libmpeg_unknown_extension_boundary,
        old_unknown_extension,
        new_unknown_extension,
        0x0040_3d80,
        ssx3_ee::s15::f_00403d80__generated,
        a_libmpeg_unknown_extension
    );

    stub_boundary!(
        libmpeg_picture_spatial_scalable_extension_boundary,
        old_picture_spatial,
        new_picture_spatial,
        0x0040_3d90,
        ssx3_ee::s15::f_00403d90__generated,
        a_libmpeg_picture_spatial_scalable_extension
    );

    stub_boundary!(
        libmpeg_picture_temporal_scalable_extension_boundary,
        old_picture_temporal,
        new_picture_temporal,
        0x0040_3da0,
        ssx3_ee::s15::f_00403da0__generated,
        a_libmpeg_picture_temporal_scalable_extension
    );

    // --- libmpeg_StopDmaCallback. ------------------------------------------------------------
    // Branches: none (straight line); sys+0x40 sub-object pointer plus 0x4c sign-extended into
    // the sceIpuStopDMA argument, including values that cross bit 31; result 1.
    pair_u64!(
        old_stop_dma_callback,
        new_stop_dma_callback,
        ssx3_ee::s15::f_00403db0__generated,
        a_libmpeg_stop_dma_callback
    );

    #[test]
    fn libmpeg_stop_dma_callback_boundary() {
        install_fakes();
        fakes::boundary_mapped(
            old_stop_dma_callback,
            new_stop_dma_callback,
            48,
            &|c, seed| {
                let mut r = begin(c, seed, 0x0040_3db0);
                c.bus.write64(CFG + CFG_STOP_RET, full64(&mut r));
                let sys = OBJ;
                let sub = match seed % 5 {
                    0 => 0,
                    1 => 1,
                    2 => 0x8000_0000,
                    3 => 0x7fff_fff0,
                    _ => r.next_u32(),
                };
                c.bus.write32(sys + DEC_OUT, sub);
                let hi = if seed % 4 == 0 {
                    0xdead_beef_0000_0000u64
                } else {
                    0
                };
                c.g[A0][0] = hi | sys as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- libmpeg_SliceHeader. ----------------------------------------------------------------
    // Branches reached: start code outside 0x101..0x1af (below and above; Errorf, return 2),
    // inside range with MBFlag fake setting self+0x11c (Error, return 1), success (return 0,
    // stores to mbAddress/mbIncrement/self+0x1b0 and predictor order), aliased outputs,
    // noncanonical high words on ShowBits v0 (Errorf a2 whole lane) and row/mb increment.
    pair_u64!(
        old_slice_header,
        new_slice_header,
        ssx3_ee::s15::f_004061e8__generated,
        a_libmpeg_slice_header
    );

    #[test]
    fn libmpeg_slice_header_boundary() {
        install_fakes();
        fakes::boundary_mapped(
            old_slice_header,
            new_slice_header,
            160,
            &|c, seed| {
                let mut r = begin(c, seed, 0x0040_61e8);
                let me = OBJ;
                c.bus.write32(me + DEC_ROW_STRIDE, 1 + r.next_u32() % 64);
                c.bus.write32(me + DEC_DONE, r.next_u32());
                // Separate output words: the typed core owns them (the former classes aliasing
                // `mbAddress`/`mbIncrement`/the predictors or `mbIncrement` with `self+0x11c`
                // are gone; the game never aliases them).
                let mb_addr = BUF;
                let mb_inc = BUF + 0x10;
                let preds = BUF + 0x20;
                c.bus.write32(mb_addr, r.next_u32());
                c.bus.write32(mb_inc, r.next_u32());
                for i in 0..8u32 {
                    c.bus.write32(preds + 4 * i, r.next_u32());
                }
                let start_code = match seed % 5 {
                    0 => 0x1b0 + (seed % 0x40),
                    1 => seed % 0x100,
                    2 => 0x101 + (seed % 0xaf),
                    _ => 0x101 + r.next_u32() % 0xaf,
                };
                let sc_full = if seed % 4 == 0 {
                    start_code as u64 | 0xffff_ffff_0000_0000
                } else {
                    start_code as u64
                };
                c.bus.write64(CFG + CFG_SHOW_BITS, sc_full);
                c.bus.write64(CFG + CFG_ROW_EXT, full64(&mut r));
                let mb_inc_full = if seed % 13 == 0 {
                    full64(&mut r) | 1
                } else {
                    full64(&mut r)
                };
                c.bus.write64(CFG + CFG_MB_INC, mb_inc_full);
                c.bus.write32(CFG + CFG_MB_FLAG, (seed % 4 == 1) as u32);
                c.bus.write64(CFG + CFG_ERROR_RET, full64(&mut r));
                c.bus.write64(CFG + CFG_ERRORF_RET, full64(&mut r));
                c.bus.write64(CFG + CFG_FLUSH_RET, full64(&mut r));
                c.bus.write64(CFG + CFG_NEXT_RET, full64(&mut r));
                let hi = if seed % 6 == 0 {
                    0xdead_beef_0000_0000u64
                } else {
                    0
                };
                c.g[A0][0] = hi | me as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = hi | mb_addr as u64;
                c.g[A3][0] = hi | mb_inc as u64;
                c.g[T0][0] = hi | preds as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- libmpeg_IpuCommand. Leaf (no calls): boundary_mapped. Branches: every command type
    // nibble 0..15 reads its table word at 0x4532c0; low command bits and full 64-bit A1 with
    // high bits; table words with the sign bit set exercise the sign-extended v0 return.
    pair_u64!(
        old_ipu_command,
        new_ipu_command,
        ssx3_ee::s15::f_00406df0__generated,
        a_libmpeg_ipu_command
    );

    #[test]
    fn libmpeg_ipu_command_boundary() {
        fakes::boundary_mapped(
            old_ipu_command,
            new_ipu_command,
            64,
            &|c, seed| {
                let mut r = begin(c, seed, 0x0040_6df0);
                for i in 0..16u32 {
                    c.bus.write32(IPU_CMD_TABLE + 4 * i, r.next_u32());
                }
                let nibble = (seed % 16) as u32;
                let low = match seed % 4 {
                    0 => 0,
                    1 => 0x0fff_ffff,
                    _ => r.next_u32() & 0x0fff_ffff,
                };
                let cmd = (nibble << 28) | low;
                let hi = if seed % 3 == 0 { full64(&mut r) } else { 0 };
                c.g[A0][0] = hi | OBJ as u64;
                c.g[A1][0] = hi ^ cmd as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- libmpeg_IpuWaitBusy. ----------------------------------------------------------------
    // Branches reached: idle IPU (immediate return, no callback) and busy IPU (starved VDEC
    // command: 5002 polls then one CallbackNodata which resets the IPU). The error-bit part of
    // the busy mask is not separately reached (the fixture never sets IPU ECD).
    pair_void!(
        old_ipu_wait_busy,
        new_ipu_wait_busy,
        ssx3_ee::s15::f_00406e20__generated,
        a_libmpeg_ipu_wait_busy
    );

    #[test]
    fn libmpeg_ipu_wait_busy_boundary() {
        install_fakes();
        fakes::boundary_mapped(
            old_ipu_wait_busy,
            new_ipu_wait_busy,
            48,
            &|c, seed| {
                let mut r = begin(c, seed, 0x0040_6e20);
                c.bus.write32(OBJ + DEC_CALLBACK, BUF);
                c.bus.write64(CFG + CFG_CALLBACK_RET, full64(&mut r));
                if seed % 3 != 0 {
                    make_ipu_busy(c);
                }
                let hi = if seed % 5 == 0 {
                    0xdead_beef_0000_0000u64
                } else {
                    0
                };
                c.g[A0][0] = hi | OBJ as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- libmpeg_IpuVdec. --------------------------------------------------------------------
    // Branches reached: initial busy wait (idle and starved-busy with callback) and the tail
    // window/bits choice (negative 64-bit TOP word: TOP_BUSY reports busy or an empty FIFO),
    // result low-16 sign extension. Not reachable on this platform: the negative-command
    // wait loop (the model's high word of the 64-bit IPU_CMD read is always zero).
    pair_u64!(
        old_ipu_vdec,
        new_ipu_vdec,
        ssx3_ee::s15::f_00406f78__generated,
        a_libmpeg_ipu_vdec
    );

    #[test]
    fn libmpeg_ipu_vdec_boundary() {
        install_fakes();
        fakes::boundary_mapped(
            old_ipu_vdec,
            new_ipu_vdec,
            96,
            &|c, seed| {
                let mut r = begin(c, seed, 0x0040_6f78);
                let dec = OBJ;
                c.bus.write32(dec + DEC_CALLBACK, BUF);
                c.bus.write32(dec + DEC_CMD_WORD, r.next_u32());
                c.bus.write32(dec + DEC_BITS, r.next_u32());
                c.bus.write32(dec + DEC_WINDOW, r.next_u32());
                c.bus.write32(dec + DEC_ERROR, r.next_u32());
                for i in 0..16u32 {
                    c.bus.write32(IPU_CMD_TABLE + 4 * i, r.next_u32());
                }
                c.bus.write64(CFG + CFG_CALLBACK_RET, full64(&mut r));
                match seed % 4 {
                    0 => {}
                    1 | 2 => make_ipu_busy(c),
                    _ => {
                        let q = (r.next_u32() as u128)
                            | ((r.next_u32() as u128) << 32)
                            | ((r.next_u32() as u128) << 64)
                            | ((r.next_u32() as u128) << 96);
                        c.bus.write128(IPU_IN_FIFO, q);
                        make_ipu_busy(c);
                    }
                }
                let typ = match seed % 6 {
                    0 => 0,
                    1 => 1,
                    2 => 2,
                    3 => 3,
                    4 => r.next_u32() & 0x3f,
                    _ => r.next_u32(),
                };
                let hi = if seed % 6 == 0 { full64(&mut r) } else { 0 };
                c.g[A0][0] = hi | dec as u64;
                c.g[A1][0] = hi ^ typ as u64;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- libmpeg_ShowBits. -------------------------------------------------------------------
    // Branches reached: pending command word nonzero (wait), bit count below n (wait), enough
    // cached bits (no wait), IPU idle and busy with the callback resetting it in the wait
    // path, sign-extended wait result, every shift amount from edge n values.
    pair_u64!(
        old_show_bits,
        new_show_bits,
        ssx3_ee::s15::f_004070f0__generated,
        a_libmpeg_show_bits
    );

    #[test]
    fn libmpeg_show_bits_boundary() {
        install_fakes();
        fakes::boundary_mapped(
            old_show_bits,
            new_show_bits,
            96,
            &|c, seed| {
                let mut r = begin(c, seed, 0x0040_70f0);
                let dec = OBJ;
                c.bus.write32(dec + DEC_CALLBACK, BUF);
                c.bus.write64(CFG + CFG_CALLBACK_RET, full64(&mut r));
                c.bus.write64(CFG + CFG_WAITCMD_RET, full64(&mut r));
                c.bus.write32(IPU_CMD_TABLE + 0x10, r.next_u32());
                c.bus.write32(dec + DEC_WINDOW, r.next_u32());
                let (pending, n_full, pos) = match seed % 8 {
                    0 => (0u32, 8u64, 40u32),
                    1 => (0, 8, 4),
                    2 => (0, 0, 0),
                    3 => (0, 32, 31),
                    4 => (r.next_u32() | 1, 0, 40),
                    5 => (r.next_u32() | 1, 8, 40),
                    6 => (r.next_u32() | 1, r.next_u32() as u64, r.next_u32()),
                    _ => (0, full64(&mut r), r.next_u32()),
                };
                c.bus.write32(dec + DEC_CMD_WORD, pending);
                c.bus.write32(dec + DEC_BITS, pos);
                if seed % 2 == 0 {
                    make_ipu_busy(c);
                }
                let hi = if seed % 5 == 0 {
                    0xdead_beef_0000_0000u64
                } else {
                    0
                };
                c.g[A0][0] = hi | dec as u64;
                c.g[A1][0] = n_full;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- libmpeg_FlushBits. ------------------------------------------------------------------
    // Branches reached: IPU idle and busy (callback resetting the IPU), all command table
    // nibbles 0..15 from edge n values, sign-extended wait result stored at d+0x838 and 0x20
    // stored at d+0x83c.
    pair_void!(
        old_flush_bits,
        new_flush_bits,
        ssx3_ee::s15::f_004071f8__generated,
        a_libmpeg_flush_bits
    );

    #[test]
    fn libmpeg_flush_bits_boundary() {
        install_fakes();
        fakes::boundary_mapped(
            old_flush_bits,
            new_flush_bits,
            64,
            &|c, seed| {
                let mut r = begin(c, seed, 0x0040_71f8);
                let dec = OBJ;
                c.bus.write32(dec + DEC_CALLBACK, BUF);
                c.bus.write64(CFG + CFG_CALLBACK_RET, full64(&mut r));
                c.bus.write64(CFG + CFG_WAITCMD_RET, full64(&mut r));
                for i in 0..16u32 {
                    c.bus.write32(IPU_CMD_TABLE + 4 * i, r.next_u32());
                }
                if seed % 2 == 0 {
                    make_ipu_busy(c);
                }
                let n_full = match seed % 6 {
                    0 => 0,
                    1 => 1,
                    2 => 0x0fff_ffff,
                    3 => 0x3000_0000,
                    4 => 0xffff_ffff_0000_0000u64,
                    _ => full64(&mut r),
                };
                let hi = if seed % 5 == 0 {
                    0xdead_beef_0000_0000u64
                } else {
                    0
                };
                c.g[A0][0] = hi | dec as u64;
                c.g[A1][0] = hi ^ n_full;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }
}
