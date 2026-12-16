//! `buddyapi_7` (dirtysock, `src/dirtysock/buddyapi.cpp` plus the `usbkb` leaves), native
//! (cluster n21, list `list-n21-dirtysock-buddyapi-7`): the VoIP RPC wrappers, the transport's
//! interrupt-clock handler, the Aries reply callback, the USB keyboard null callback and the
//! two report/repeat helpers.
//!
//! The VoIP client block, send/receive buffers and shared status pointer stay at their guest
//! addresses and layouts because the SIF library and the IOP shared block are still addressed
//! by the rest of the game; calls to every other function stay `gcall`/`gcall_full` by address
//! (including the SIF RPC functions and the same-unit `VoipRpc_Call`/`VoipRpc_GetSharedStatus`
//! wrappers), so the call logs match the generated bodies'. `VoipRpc_Call` writes the two send
//! words and the ninth `sceSifCallRpc` argument (the caller's `sp+0`) in a frame of the old size
//! (`0xb0`), restored when the body completes and left lowered when a callee unwinds.
//!
//! The 64-bit lanes the old bodies forward (the whole `fno`/`recv`/`recvSize` registers into
//! `sceSifCallRpc`, and the whole `arg`/`arg0`/`arg1` registers into `VoipRpc_Call`) are passed
//! as whole 64-bit register values through [`gcall5_full`] / [`gcall_full`].
//!
//! `DirtyRpc_IntcHandler` reads the EE `Count` register. Native code charges no cycles, while the
//! old body charged 13 cycles in its prologue before `mfc0`; the Count it latched is therefore
//! `cycles + 13` (low word), kept as [`DIRTY_RPC_COUNT_SKEW`] so the observable clock words match
//! without charging cycles.
//!
//! The wait/retry loops of `VoipRpc_Call` advance time by at most a scanline per round and deliver
//! due events (with a one-second bound that halts), as a wait on an IOP answer must let the
//! machine progress; the old structured loops' event checks are kept at the same heads.
//!
//! Floats: none. Not reproduced on purpose: cycle charges, stack frames and saved registers
//! (apart from `VoipRpc_Call`'s frame and ninth stack argument), the stale argument registers left
//! for callees that ignore them, and the dead `v0` leftovers of plain leaf functions that leave
//! `v0` alone. Kernel services: none (the SIF RPC calls are guest calls by address).

use crate::abi::{arg, arg64, set_ret};
use crate::call::{call_ptr, gcall, Unwound, JOB_RA};
use crate::events::{deliver_event_here, event_due};
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const SCE_SIF_CHECK_STAT_RPC: u32 = 0x0042_6f08;
const SCE_SIF_CALL_RPC: u32 = 0x0042_6d18;
const SCE_SIF_BIND_RPC: u32 = 0x0042_6b48;
const VOIP_RPC_CALL: u32 = 0x003f_6960;
const VOIP_RPC_GET_SHARED_STATUS: u32 = 0x003f_6c40;

// --- Guest state and offsets. ------------------------------------------------------------------

/// The VoIP enabled byte and the shared-status pointer, both in the game's gp-relative block.
const VOIP_RPC_ENABLED_GP: u32 = 0x2a24;
const VOIP_RPC_SHARED_STATUS_GP: u32 = 0x2a28;

/// The VoIP RPC block (`0x520000`-based real addresses).
const VOIP_RPC_HI: u32 = 0x0052_0000;
const VOIP_RPC_SEND_BUF: u32 = 0x0052_6080;
const VOIP_RPC_CLIENT: u32 = 0x0052_6100;
const VOIP_RPC_RECV_BUF: u32 = 0x0052_6140;
const VOIP_RPC_SHARED_STATUS: u32 = 0x0052_61c0;
const VOIP_RPC_BUF_SIZE: u32 = 0x80;
const VOIP_RPC_SERVER_ID: u32 = 0x237;
const VOIP_RPC_KSEG_MASK: u32 = 0x0fff_ffff;
const VOIP_RPC_UNCACHED: u32 = 0x2000_0000;

/// VoIP command numbers.
const VOIP_RPC_CMD_INIT: u32 = 0;
const VOIP_RPC_CMD_START: u32 = 2;
const VOIP_RPC_CMD_STOP: u32 = 3;
const VOIP_RPC_CMD_ENABLE_VOICE: u32 = 4;
const VOIP_RPC_CMD_DISABLE_VOICE: u32 = 5;
const VOIP_RPC_CMD_SET_PARAMS: u32 = 6;
const VOIP_RPC_CMD_GET_STATUS: u32 = 7;

/// `VoipRpc_Call`'s old frame size and the heads of its two retry/back-edge loops.
const VOIP_RPC_FRAME: u32 = 0xb0;
const VOIP_RPC_CALL_WAIT_HEAD: u32 = 0x003f_69c0;
const VOIP_RPC_CALL_RETRY_HEAD: u32 = 0x003f_69e0;

/// `DirtyRpc_IntcHandler` state words (relative to the `DirtyRpc` state pointer in `a1`).
const DIRTY_RPC_LAST_COUNT: u32 = 0x4df8;
const DIRTY_RPC_TOTAL: u32 = 0x4e00;
/// The old body's prologue cycles before its `mfc0 Count`; native code charges none.
const DIRTY_RPC_COUNT_SKEW: u64 = 13;

/// `ProtoAries_RpcReplyCallback`: the reply slot offsets written from `t3`.
const REPLY_CONTEXT: u32 = 0x10;
const REPLY_STATUS_0: u32 = 0xc;
const REPLY_STATUS_1: u32 = 0x8;

/// USB keyboard report buffer (`0x530000 - 0x6ec0`), its destination pointer (`0x530000 - 0x6f68`)
/// and the repeat table (`0x530000 - 0x7000`: count at +0, record pointer at +4, records
/// 0x38 bytes apart from +0x10: state +0, count +4, delay +8, rate +0xc).
const USB_KB_REPORT: u32 = 0x0052_9140;
const USB_KB_REPORT_FLAG: u32 = 0x6;
const USB_KB_REPORT_DEST_PTR: u32 = 0x0052_9098;
const USB_KB_COPY_REPORT_HEAD: u32 = 0x0040_cf20;
const USB_KB_REPEAT_TABLE: u32 = 0x0052_9000;
const USB_KB_REPEAT_POINTER: u32 = 0x0052_9004;
const USB_KB_REPEAT_FIRST: u32 = 0x10;
const USB_KB_REPEAT_STRIDE: u32 = 0x38;
const USB_KB_REPEAT_HEAD: u32 = 0x0040_cfa8;

/// One scanline of the NTSC frame (`ssx3_ps2::machine::HSYNC_CYCLES`) and the wait-round bound
/// (about a second of scanlines).
const HSYNC_CYCLES: u64 = 294_912_000 * 1001 / 60_000 / 263;
const MAX_WAIT_ROUNDS: u32 = 0x4000;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn gp_add(c: &Cpu, off: u32) -> u32 {
    (c.g[GP][0] as u32).wrapping_add(off)
}

/// Run `f` in a scratch frame of `bytes` bytes below `sp`; `sp` is restored when `f` completes
/// normally and left lowered when it unwinds, as the old prologue/epilogue pair did.
fn with_stack<T>(c: &mut Cpu, bytes: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let stack = c.g[SP][0];
    let base = (stack as u32).wrapping_sub(bytes) & !0xf;
    c.g[SP][0] = sx(base);
    let r = f(c, base);
    if r.is_ok() {
        c.g[SP][0] = stack;
    }
    r
}

/// Call `f` with eight whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn gcall_full(c: &mut Cpu, f: u32, a: [u64; 8]) -> R<u64> {
    const REGS: [usize; 8] = [A0, A1, A2, A3, T0, T1, T2, T3];
    for (r, v) in REGS.iter().zip(a) {
        c.g[*r][0] = v;
    }
    call_ptr(c, f, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// Call `f` with whole 64-bit lanes in `a0`..`a3` and `t0`; `t1`..`t3` are left untouched as the
/// old bodies left them.
fn gcall5_full(c: &mut Cpu, f: u32, a: [u64; 5]) -> R<()> {
    const REGS: [usize; 5] = [A0, A1, A2, A3, T0];
    for (r, v) in REGS.iter().zip(a) {
        c.g[*r][0] = v;
    }
    call_ptr(c, f, JOB_RA)?;
    Ok(())
}

/// Let a polling round advance the clock to the next event (at most one scanline) and deliver
/// events due at the loop head `head`; halt after about a second of rounds.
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

// --- VoIP RPC. ---------------------------------------------------------------------------------

/// `int VoipRpc_Call(int fno, u32 arg0, u32 arg1, void* recv, int recv_size)` (0x3f6960):
/// while the client is enabled, wait until `sceSifCheckStatRpc(client)` is no longer positive,
/// store the two argument words in the send buffer (`arg1` at +4, `arg0` at +0), put the ninth
/// argument (end parameter 0) at the frame's `sp+0`, and issue
/// `sceSifCallRpc(client, fno, 0, send, 0x80, recv, recv_size, 0)`, retrying while it returns a
/// negative value. Returns the full `v0` of the first non-negative call, or `0x520000` (what
/// `v0` held at entry) when disabled.
pub fn voip_rpc_call(
    c: &mut Cpu,
    fno: u64,
    arg0: u32,
    arg1: u32,
    recv: u64,
    recv_size: u64,
) -> R<u64> {
    let enabled_at = gp_add(c, VOIP_RPC_ENABLED_GP);
    if c.lbu(enabled_at) == 0 {
        return Ok(VOIP_RPC_HI as u64);
    }
    with_stack(c, VOIP_RPC_FRAME, |c, frame| -> R<u64> {
        let client = VOIP_RPC_CLIENT as u64;
        let mut check_round = 0u32;
        loop {
            let _ = gcall(c, SCE_SIF_CHECK_STAT_RPC, [VOIP_RPC_CLIENT])?;
            let status = c.g[V0][0] as i64;
            if status > 0 {
                if !wait_round(
                    c,
                    &mut check_round,
                    VOIP_RPC_CALL_WAIT_HEAD,
                    "VoipRpc_Call: sceSifCheckStatRpc never clears",
                ) {
                    return Ok(0);
                }
                continue;
            }
            break;
        }
        // The old store order: +4 first, then +0, then the stack argument.
        c.sw(VOIP_RPC_SEND_BUF.wrapping_add(4), arg1 as u64);
        c.sw(VOIP_RPC_SEND_BUF, arg0 as u64);
        c.sw(frame, 0);
        let mut retry_round = 0u32;
        loop {
            let result = gcall_full(
                c,
                SCE_SIF_CALL_RPC,
                [
                    client,
                    fno,
                    0,
                    VOIP_RPC_SEND_BUF as u64,
                    VOIP_RPC_BUF_SIZE as u64,
                    recv,
                    recv_size,
                    0,
                ],
            )?;
            if (result as i64) < 0 {
                c.sw(frame, 0);
                if !wait_round(
                    c,
                    &mut retry_round,
                    VOIP_RPC_CALL_RETRY_HEAD,
                    "VoipRpc_Call: sceSifCallRpc keeps failing",
                ) {
                    return Ok(0);
                }
                continue;
            }
            return Ok(result);
        }
    })
}

/// `void VoipRpc_Init(void)` (0x3f6a40): enable the client, bind it to the IOP voice server
/// (`sceSifBindRpc(client, 0x237, 0)`, result ignored), store the shared status block's uncached
/// address at `gp+0x2a28` and send it to the IOP with command 0
/// (`VoipRpc_Call(0, status, 0, recv, 0x80)`). The call's full `v0` is left in place.
pub fn voip_rpc_init(c: &mut Cpu) -> R<()> {
    let enabled_at = gp_add(c, VOIP_RPC_ENABLED_GP);
    c.sb(enabled_at, 1);
    let _ = gcall(
        c,
        SCE_SIF_BIND_RPC,
        [VOIP_RPC_CLIENT, VOIP_RPC_SERVER_ID, 0],
    )?;
    let status = (VOIP_RPC_SHARED_STATUS & VOIP_RPC_KSEG_MASK) | VOIP_RPC_UNCACHED;
    let status_at = gp_add(c, VOIP_RPC_SHARED_STATUS_GP);
    c.sw(status_at, status as u64);
    let _ = gcall(
        c,
        VOIP_RPC_CALL,
        [
            VOIP_RPC_CMD_INIT,
            status,
            0,
            VOIP_RPC_RECV_BUF,
            VOIP_RPC_BUF_SIZE,
        ],
    )?;
    Ok(())
}

/// `void VoipRpc_Disable(void)` (0x3f6ab0): clear the enabled flag.
pub fn voip_rpc_disable(c: &mut Cpu) {
    let enabled_at = gp_add(c, VOIP_RPC_ENABLED_GP);
    c.sb(enabled_at, 0);
}

/// `void VoipRpc_Start(u32 arg, u32 lo, u32 hi)` (0x3f6ab8): command 2 with the word `arg` (whole
/// 64-bit register forward) and `hi << 16 | (lo & 0xffff)`.
pub fn voip_rpc_start(c: &mut Cpu, arg: u64, lo: u32, hi: u32) -> R<()> {
    let packed = ((lo & 0xffff) as u64) | sx(hi << 16);
    gcall5_full(
        c,
        VOIP_RPC_CALL,
        [
            VOIP_RPC_CMD_START as u64,
            arg,
            packed,
            VOIP_RPC_RECV_BUF as u64,
            VOIP_RPC_BUF_SIZE as u64,
        ],
    )
}

fn voip_rpc_command(c: &mut Cpu, cmd: u32) -> R<()> {
    gcall(
        c,
        VOIP_RPC_CALL,
        [cmd, 0, 0, VOIP_RPC_RECV_BUF, VOIP_RPC_BUF_SIZE],
    )?;
    Ok(())
}

/// `void VoipRpc_Stop(void)` (0x3f6af0): command 3, arguments 0.
pub fn voip_rpc_stop(c: &mut Cpu) -> R<()> {
    voip_rpc_command(c, VOIP_RPC_CMD_STOP)
}

/// `void VoipRpc_EnableVoice(void)` (0x3f6b20): command 4, arguments 0.
pub fn voip_rpc_enable_voice(c: &mut Cpu) -> R<()> {
    voip_rpc_command(c, VOIP_RPC_CMD_ENABLE_VOICE)
}

/// `void VoipRpc_DisableVoice(void)` (0x3f6b50): command 5, arguments 0.
pub fn voip_rpc_disable_voice(c: &mut Cpu) -> R<()> {
    voip_rpc_command(c, VOIP_RPC_CMD_DISABLE_VOICE)
}

/// `int VoipRpc_IsActive(void)` (0x3f6b80): bit 0 of the shared status word.
pub fn voip_rpc_is_active(c: &mut Cpu) -> R<u32> {
    let status = gcall(c, VOIP_RPC_GET_SHARED_STATUS, [])?;
    Ok(status & 1)
}

/// `void VoipRpc_GetStatus(u32* out0, u32* out1)` (0x3f6ba0): command 7 into the receive buffer,
/// then copy its first two words to `*out0` and `*out1` in that order (re-reading the second word
/// after the first store, as the old body did); returns the first word as `v0`.
pub fn voip_rpc_get_status(c: &mut Cpu, out0: u32, out1: u32) -> R<u64> {
    let _ = gcall(
        c,
        VOIP_RPC_CALL,
        [
            VOIP_RPC_CMD_GET_STATUS,
            0,
            0,
            VOIP_RPC_RECV_BUF,
            VOIP_RPC_BUF_SIZE,
        ],
    )?;
    let first = c.lw(VOIP_RPC_RECV_BUF);
    c.sw(out0, first);
    let second = c.lw(VOIP_RPC_RECV_BUF.wrapping_add(4));
    c.sw(out1, second);
    Ok(first)
}

/// `void VoipRpc_SetParams(u32 arg0, u32 arg1)` (0x3f6c10): command 6 with the two words, both
/// forwarded whole (64-bit lanes).
pub fn voip_rpc_set_params(c: &mut Cpu, arg0: u64, arg1: u64) -> R<()> {
    gcall5_full(
        c,
        VOIP_RPC_CALL,
        [
            VOIP_RPC_CMD_SET_PARAMS as u64,
            arg0,
            arg1,
            VOIP_RPC_RECV_BUF as u64,
            VOIP_RPC_BUF_SIZE as u64,
        ],
    )
}

/// `u32 VoipRpc_GetSharedStatus(void)` (0x3f6c40): the first word of the status block pointed to
/// by `gp+0x2a28`.
pub fn voip_rpc_get_shared_status(c: &mut Cpu) -> u32 {
    let ptr_at = gp_add(c, VOIP_RPC_SHARED_STATUS_GP);
    let ptr = c.lw(ptr_at) as u32;
    c.lw(ptr) as u32
}

// --- Transport clock and callbacks. ------------------------------------------------------------

/// `void DirtyRpc_IntcHandler(int arg0, void *state)` (0x3f4410): add the Count difference since
/// the last interrupt to the 64-bit total and latch the current Count, returning 0. The old body
/// read `mfc0 Count` after charging 13 cycles; native code charges none, so the latched value is
/// `cycles + 13` in the low word.
pub fn dirty_rpc_intc_handler(c: &mut Cpu, state: u32) -> u32 {
    let last = c.lw(state.wrapping_add(DIRTY_RPC_LAST_COUNT)) as u32;
    let count = c.cycles.wrapping_add(DIRTY_RPC_COUNT_SKEW) as u32;
    let total = c.ld(state.wrapping_add(DIRTY_RPC_TOTAL));
    let delta = count.wrapping_sub(last) as u64;
    c.sd(
        state.wrapping_add(DIRTY_RPC_TOTAL),
        total.wrapping_add(delta),
    );
    c.sw(state.wrapping_add(DIRTY_RPC_LAST_COUNT), count as u64);
    c.ei();
    0
}

/// `void ProtoAries_RpcReplyCallback(void)` (0x3f5a50): read the reply slot pointer from the
/// caller's `sp`, store `t3`'s low word into `slot+0x10` and clear the two status words at
/// `slot+0xc` and `slot+0x8`; returns 0.
pub fn proto_aries_rpc_reply_callback(c: &mut Cpu, slot: u32, context: u32) -> u32 {
    c.sw(slot.wrapping_add(REPLY_CONTEXT), context as u64);
    c.sw(slot.wrapping_add(REPLY_STATUS_0), 0);
    c.sw(slot.wrapping_add(REPLY_STATUS_1), 0);
    0
}

/// `UsbKb_NullCallback` (0x003f61c8): straight-line leaf, returns 0.
pub fn usb_kb_null_callback() -> u32 {
    0
}

/// `int usbkb_copy_report(void)` (0x40cef8): when byte 6 of the received 7-byte report is zero,
/// copy the 7 bytes to the buffer pointed to by `0x529098` and return 0; otherwise return -1.
pub fn usbkb_copy_report(c: &mut Cpu) -> u32 {
    let flag = c.lbu(USB_KB_REPORT.wrapping_add(USB_KB_REPORT_FLAG)) as u32;
    if flag != 0 {
        return 0xffff_ffff;
    }
    let mut dst = c.lw(USB_KB_REPORT_DEST_PTR) as u32;
    let mut src = USB_KB_REPORT;
    let mut remaining: i32 = 6;
    loop {
        let byte = c.lbu(src) as u64;
        remaining = remaining.wrapping_sub(1);
        src = src.wrapping_add(1);
        c.sb(dst, byte);
        dst = dst.wrapping_add(1);
        if remaining >= 0 {
            if event_due(c) {
                deliver_event_here(c, USB_KB_COPY_REPORT_HEAD);
            }
            continue;
        }
        break;
    }
    0
}

/// `void usbkb_count_repeats(void)` (0x40cf88): for each key-repeat record of the table at
/// `0x529000` (records 0x38 bytes apart from pointer+0x10: state +0, count +4, delay +8, rate
/// +0xc), increment the count when delay and rate are positive and the state is 1 or 2. Then
/// re-enables interrupts and returns 0.
pub fn usbkb_count_repeats(c: &mut Cpu) -> u32 {
    if (c.lw(USB_KB_REPEAT_TABLE) as i64) > 0 {
        let mut rec = (c.lw(USB_KB_REPEAT_POINTER) as u32).wrapping_add(USB_KB_REPEAT_FIRST);
        let mut index: u32 = 0;
        loop {
            let delay = c.lw(rec.wrapping_add(8)) as i64;
            let mut count_it = delay > 0;
            if count_it {
                let rate = c.lw(rec.wrapping_add(0xc)) as i64;
                count_it = rate > 0;
            }
            if count_it {
                let state_word = c.lw(rec);
                if state_word != 0 {
                    let state = state_word as i64;
                    if state > 0 && state < 3 {
                        let old = c.lw(rec.wrapping_add(4));
                        let inc = sx((old as u32).wrapping_add(1));
                        c.sw(rec.wrapping_add(4), inc);
                    }
                }
            }
            index = index.wrapping_add(1);
            let limit = c.lw(USB_KB_REPEAT_TABLE) as i64;
            let more = (index as i32 as i64) < limit;
            rec = rec.wrapping_add(USB_KB_REPEAT_STRIDE);
            if more {
                if event_due(c) {
                    deliver_event_here(c, USB_KB_REPEAT_HEAD);
                }
                continue;
            }
            break;
        }
    }
    c.ei();
    0
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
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

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_voip_rpc_call(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = voip_rpc_call(
        c,
        arg64(c, 0),
        arg(c, 1),
        arg(c, 2),
        arg64(c, 3),
        arg64(c, 4),
    );
    done_u64(c, ra, r);
}

fn a_voip_rpc_init(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = voip_rpc_init(c);
    done_void(c, ra, r);
}

fn a_voip_rpc_disable(c: &mut Cpu) {
    voip_rpc_disable(c);
    c.pc = c.g[RA][0] as u32;
}

fn a_voip_rpc_start(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = voip_rpc_start(c, arg64(c, 0), arg(c, 1), arg(c, 2));
    done_void(c, ra, r);
}

fn a_voip_rpc_stop(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = voip_rpc_stop(c);
    done_void(c, ra, r);
}

fn a_voip_rpc_enable_voice(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = voip_rpc_enable_voice(c);
    done_void(c, ra, r);
}

fn a_voip_rpc_disable_voice(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = voip_rpc_disable_voice(c);
    done_void(c, ra, r);
}

fn a_voip_rpc_is_active(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = voip_rpc_is_active(c);
    done_u32(c, ra, r);
}

fn a_voip_rpc_get_status(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = voip_rpc_get_status(c, arg(c, 0), arg(c, 1));
    done_u64(c, ra, r);
}

fn a_voip_rpc_set_params(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = voip_rpc_set_params(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_voip_rpc_get_shared_status(c: &mut Cpu) {
    let v = voip_rpc_get_shared_status(c);
    set_ret(c, v);
    c.pc = c.g[RA][0] as u32;
}

fn a_dirty_rpc_intc_handler(c: &mut Cpu) {
    let v = dirty_rpc_intc_handler(c, arg(c, 1));
    set_ret(c, v);
    c.pc = c.g[RA][0] as u32;
}

fn a_proto_aries_rpc_reply_callback(c: &mut Cpu) {
    let stack = c.g[SP][0] as u32;
    let slot = c.lw(stack) as u32;
    let context = c.g[T3][0] as u32;
    let v = proto_aries_rpc_reply_callback(c, slot, context);
    set_ret(c, v);
    c.pc = c.g[RA][0] as u32;
}

fn a_usb_kb_null_callback(c: &mut Cpu) {
    set_ret(c, usb_kb_null_callback());
    c.pc = c.g[RA][0] as u32;
}

fn a_usbkb_copy_report(c: &mut Cpu) {
    let v = usbkb_copy_report(c);
    set_ret(c, v);
    c.pc = c.g[RA][0] as u32;
}

fn a_usbkb_count_repeats(c: &mut Cpu) {
    let v = usbkb_count_repeats(c);
    set_ret(c, v);
    c.pc = c.g[RA][0] as u32;
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x003f_6960, a_voip_rpc_call, "VoipRpc_Call"),
    (0x003f_6a40, a_voip_rpc_init, "VoipRpc_Init"),
    (0x003f_6ab0, a_voip_rpc_disable, "VoipRpc_Disable"),
    (0x003f_6ab8, a_voip_rpc_start, "VoipRpc_Start"),
    (0x003f_6af0, a_voip_rpc_stop, "VoipRpc_Stop"),
    (0x003f_6b20, a_voip_rpc_enable_voice, "VoipRpc_EnableVoice"),
    (
        0x003f_6b50,
        a_voip_rpc_disable_voice,
        "VoipRpc_DisableVoice",
    ),
    (0x003f_6b80, a_voip_rpc_is_active, "VoipRpc_IsActive"),
    (0x003f_6ba0, a_voip_rpc_get_status, "VoipRpc_GetStatus"),
    (0x003f_6c10, a_voip_rpc_set_params, "VoipRpc_SetParams"),
    (
        0x003f_6c40,
        a_voip_rpc_get_shared_status,
        "VoipRpc_GetSharedStatus",
    ),
    (
        0x003f_4410,
        a_dirty_rpc_intc_handler,
        "DirtyRpc_IntcHandler",
    ),
    (
        0x003f_5a50,
        a_proto_aries_rpc_reply_callback,
        "ProtoAries_RpcReplyCallback",
    ),
    (0x003f_61c8, a_usb_kb_null_callback, "UsbKb_NullCallback"),
    (0x0040_cef8, a_usbkb_copy_report, "usbkb_copy_report"),
    (0x0040_cf88, a_usbkb_count_repeats, "usbkb_count_repeats"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA, GAME_GP};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, T0, T3, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n21/gates.tsv` row `buddyapi_7`).
    const GATE: u32 = DATA + 0x2760;
    const MAGIC: u32 = 0x5e21_0007;

    // Fixture words: DATA + 0x10000 .. 0x2a000 (gate is the only exception).
    const RESULT: u32 = DATA + 0x10000;
    const CFG_V0: u32 = DATA + 0x10008;
    const CFG_SHARED_V0: u32 = DATA + 0x10010;
    const CFG_GET_FIRST: u32 = DATA + 0x10018;
    const CFG_GET_SECOND: u32 = DATA + 0x1001c;
    const CHECK_COUNTER: u32 = DATA + 0x10020;
    const CALL_COUNTER: u32 = DATA + 0x10024;
    const VOIP_JOURNAL: u32 = DATA + 0x10080;
    const SIF_JOURNAL: u32 = DATA + 0x100c0;
    const SCRIPT_CHECK: u32 = DATA + 0x10100;
    const SCRIPT_CALL: u32 = DATA + 0x10200;

    const DIRTY_STATE: u32 = DATA + 0x11000;
    const REPORT_DEST: u32 = DATA + 0x16000;
    const REPEAT_RECORDS_BASE: u32 = DATA + 0x17000;
    const REPLY_SLOT: u32 = DATA + 0x18000;
    const GETSTATUS_OUT: u32 = DATA + 0x19000;
    const STATUS_BLOCK: u32 = DATA + 0x1a000;

    // --- Gated fake callees. -------------------------------------------------------------------

    fn fake_voip_rpc_call(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_voip_rpc_call),
                ssx3_ee::s14::f_003f6960__generated,
            );
        }
        // The five lanes the real VoipRpc_Call consumes (its a0-a3 and t0).
        c.bus.write64(VOIP_JOURNAL, c.g[A0][0]);
        c.bus.write64(VOIP_JOURNAL + 8, c.g[A1][0]);
        c.bus.write64(VOIP_JOURNAL + 16, c.g[A2][0]);
        c.bus.write64(VOIP_JOURNAL + 24, c.g[A3][0]);
        c.bus.write64(VOIP_JOURNAL + 32, c.g[T0][0]);
        if c.g[A0][0] as u32 == VOIP_RPC_CMD_GET_STATUS {
            let first = c.bus.read32(CFG_GET_FIRST) as u64;
            let second = c.bus.read32(CFG_GET_SECOND) as u64;
            c.sw(VOIP_RPC_RECV_BUF, first);
            c.sw(VOIP_RPC_RECV_BUF + 4, second);
        }
        c.g[V0][0] = c.bus.read64(CFG_V0);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_voip_get_shared_status(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_voip_get_shared_status),
                ssx3_ee::s14::f_003f6c40__generated,
            );
        }
        c.g[V0][0] = c.bus.read64(CFG_SHARED_V0);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_sif_check_stat(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_sif_check_stat),
                ssx3_ee::s15::f_00426f08__generated,
            );
        }
        let n = c.bus.read32(CHECK_COUNTER);
        c.bus.write32(CHECK_COUNTER, n.wrapping_add(1));
        let v = if n < 8 {
            c.bus.read32(SCRIPT_CHECK + 4 * n)
        } else {
            0
        };
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_sif_call_rpc(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_sif_call_rpc),
                ssx3_ee::s15::f_00426d18__generated,
            );
        }
        // The callee consumes t0..t3 and a1; journal them (t-lanes are beyond the oracle's log).
        c.bus.write64(SIF_JOURNAL, c.g[T0][0]);
        c.bus.write64(SIF_JOURNAL + 8, c.g[T1][0]);
        c.bus.write64(SIF_JOURNAL + 16, c.g[T2][0]);
        c.bus.write64(SIF_JOURNAL + 24, c.g[T3][0]);
        c.bus.write64(SIF_JOURNAL + 32, c.g[A1][0]);
        let n = c.bus.read32(CALL_COUNTER);
        c.bus.write32(CALL_COUNTER, n.wrapping_add(1));
        let v = if n < 8 {
            c.bus.read64(SCRIPT_CALL + 8 * n)
        } else {
            0
        };
        c.g[V0][0] = v;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_sif_bind_rpc(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_sif_bind_rpc),
                ssx3_ee::s15::f_00426b48__generated,
            );
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            use std::ptr::addr_of_mut;
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003F6960),
                fake_voip_rpc_call,
                prev_cell(fake_voip_rpc_call),
            );
            hook(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003F6C40),
                fake_voip_get_shared_status,
                prev_cell(fake_voip_get_shared_status),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_00426F08),
                fake_sif_check_stat,
                prev_cell(fake_sif_check_stat),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_00426D18),
                fake_sif_call_rpc,
                prev_cell(fake_sif_call_rpc),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_00426B48),
                fake_sif_bind_rpc,
                prev_cell(fake_sif_bind_rpc),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    // --- Fixture helpers. ----------------------------------------------------------------------

    fn reset_fixture(c: &mut Cpu) {
        c.bus.write64(RESULT, 0);
        for i in 0..5u32 {
            c.bus.write64(VOIP_JOURNAL + 8 * i, 0);
            c.bus.write64(SIF_JOURNAL + 8 * i, 0);
        }
        for i in 0..8u32 {
            c.bus.write32(SCRIPT_CHECK + 4 * i, 0);
            c.bus.write64(SCRIPT_CALL + 8 * i, 0);
        }
        c.bus.write32(CHECK_COUNTER, 0);
        c.bus.write32(CALL_COUNTER, 0);
        c.bus.write64(CFG_V0, 0);
        c.bus.write64(CFG_SHARED_V0, 0);
    }

    fn put_u64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    fn set_check_script(c: &mut Cpu, vals: &[u32]) {
        for (i, v) in vals.iter().enumerate() {
            c.bus.write32(SCRIPT_CHECK + 4 * i as u32, *v);
        }
    }

    fn set_call_script(c: &mut Cpu, vals: &[u64]) {
        for (i, v) in vals.iter().enumerate() {
            c.bus.write64(SCRIPT_CALL + 8 * i as u32, *v);
        }
    }

    macro_rules! wrapped {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
        };
    }

    fn run_calls(
        old: fn(&mut Cpu),
        typed: fn(&mut Cpu),
        entry: u32,
        seeds: u32,
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        fakes::boundary(old, typed, seeds, &|c, seed| {
            let mut r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
            c.pc = entry;
            c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            arm(c);
            reset_fixture(c);
            fix(c, &mut r, seed);
        });
    }

    fn run_leaf(
        old: fn(&mut Cpu),
        typed: fn(&mut Cpu),
        entry: u32,
        seeds: u32,
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        fakes::boundary_mapped(
            old,
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
                c.pc = entry;
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
                arm(c);
                reset_fixture(c);
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- VoipRpc_Call. -------------------------------------------------------------------------
    // Branches: enabled byte 0 (disabled, v0 = 0x520000, no calls) and nonzero (1, 2, 0x80,
    // 0xff); check-stat 0 first, positive runs of 1-3, negative first and positive-then-negative
    // (the signed 64-bit > 0 test); call-rpc first non-negative (0, 1, 0x7fffffff and full 64-bit
    // positive values whose low word is negative), retries on full 64-bit negatives (including a
    // low word that is positive), returning the successful full 64-bit v0. The fake journals
    // t0..t3 and the full a1 lane (fno) so the noncanonical lanes are compared; the stack ninth
    // argument is written at the frame base. Event delivery at the loop heads is not triggered by
    // the 60 Hz budget.

    wrapped!(old_voip_rpc_call, ssx3_ee::s14::f_003f6960__generated);
    wrapped!(new_voip_rpc_call, a_voip_rpc_call);

    #[test]
    fn voip_rpc_call_boundary() {
        run_calls(
            old_voip_rpc_call,
            new_voip_rpc_call,
            0x003f_6960,
            240,
            &|c, r, seed| {
                let enabled = match seed % 6 {
                    0 => 0u8,
                    1 => 1,
                    2 => 0x80,
                    3 => 0xff,
                    4 => 2,
                    _ => 1,
                };
                c.bus.write8(GAME_GP + VOIP_RPC_ENABLED_GP, enabled);
                fill(c, r, VOIP_RPC_SEND_BUF, 4);
                fill(c, r, VOIP_RPC_RECV_BUF, 4);
                // Full 64-bit incoming lanes, some noncanonical.
                let fno_hi = if seed % 4 == 0 {
                    0u64
                } else {
                    (r.next_u32() as u64) << 32
                };
                let fno = fno_hi | r.next_u32() as u64;
                let arg0 = r.next_u32();
                let arg1 = r.next_u32();
                let recv_hi = if seed % 5 == 0 {
                    0u64
                } else {
                    (r.next_u32() as u64) << 32
                };
                let recv = recv_hi | r.next_u32() as u64;
                let size_hi = if seed % 3 == 0 {
                    0u64
                } else {
                    (r.next_u32() as u64) << 32
                };
                let recv_size = size_hi | 0x80u64;
                c.g[A0][0] = fno;
                c.g[A1][0] = ((r.next_u32() as u64) << 32) | arg0 as u64;
                c.g[A2][0] = ((r.next_u32() as u64) << 32) | arg1 as u64;
                c.g[A3][0] = recv;
                c.g[T0][0] = recv_size;

                match seed % 5 {
                    0 => {}
                    1 => set_check_script(c, &[1]),
                    2 => set_check_script(c, &[1, 1]),
                    3 => set_check_script(c, &[0xffff_ffff]),
                    _ => set_check_script(c, &[7, 0x8000_0000]),
                }
                match (seed / 5) % 8 {
                    0 => {}
                    1 => set_call_script(c, &[1]),
                    2 => set_call_script(c, &[0x7fff_ffff]),
                    3 => set_call_script(c, &[u64::MAX]),
                    4 => set_call_script(c, &[0xffff_ffff_0000_0001]),
                    5 => set_call_script(c, &[0x0000_0001_ffff_ffff]),
                    6 => set_call_script(c, &[u64::MAX - 1, 2]),
                    _ => set_call_script(c, &[0xffff_ffff_8000_0000, 0x8000_0000_8000_0001, 5]),
                }
            },
        );
    }

    // --- VoipRpc_Init. -------------------------------------------------------------------------
    // No branches: writes the enabled byte 1, calls BindRpc(client, 0x237, 0), stores the
    // uncached status pointer at gp+0x2a28 and calls VoipRpc_Call(0, status, 0, recv, 0x80).
    // The fake journal checks a0..a3/t0; the scripted full 64-bit return passes through v0.

    wrapped!(old_voip_rpc_init, ssx3_ee::s14::f_003f6a40__generated);
    wrapped!(new_voip_rpc_init, a_voip_rpc_init);

    #[test]
    fn voip_rpc_init_boundary() {
        run_calls(
            old_voip_rpc_init,
            new_voip_rpc_init,
            0x003f_6a40,
            80,
            &|c, _r, seed| {
                c.bus.write32(GAME_GP + VOIP_RPC_ENABLED_GP, 0x0000_0000);
                c.bus.write8(GAME_GP + VOIP_RPC_ENABLED_GP, 0x55);
                c.bus
                    .write32(GAME_GP + VOIP_RPC_SHARED_STATUS_GP, 0x1234_5678);
                let v = match seed % 4 {
                    0 => 0u64,
                    1 => 0x1234_5678,
                    2 => 0x0000_0001_ffff_ffff,
                    _ => 0xffff_ffff_0000_0007,
                };
                put_u64(c, CFG_V0, v);
            },
        );
    }

    // --- VoipRpc_Disable. ----------------------------------------------------------------------
    // Leaf: writes byte 0 at gp+0x2a24 (leaving the rest of the word and v0 alone).

    wrapped!(old_voip_rpc_disable, ssx3_ee::s14::f_003f6ab0__generated);
    wrapped!(new_voip_rpc_disable, a_voip_rpc_disable);

    #[test]
    fn voip_rpc_disable_boundary() {
        run_leaf(
            old_voip_rpc_disable,
            new_voip_rpc_disable,
            0x003f_6ab0,
            60,
            &|c, _r, seed| {
                let w = (0x1122_3344u32).wrapping_add(seed.wrapping_mul(0x0101_0101));
                c.bus
                    .write32(GAME_GP + VOIP_RPC_ENABLED_GP, w | 0x00ff_0000);
            },
        );
    }

    // --- VoipRpc_Start. ------------------------------------------------------------------------
    // No branches: packs lo & 0xffff with (hi << 16) sign-extended, forwards the whole incoming
    // a0 register as a1, and calls VoipRpc_Call(2, arg, packed, recv, 0x80). The fake journal
    // compares the whole 64-bit lanes and the scripted full v0 is left in place.

    wrapped!(old_voip_rpc_start, ssx3_ee::s14::f_003f6ab8__generated);
    wrapped!(new_voip_rpc_start, a_voip_rpc_start);

    #[test]
    fn voip_rpc_start_boundary() {
        run_calls(
            old_voip_rpc_start,
            new_voip_rpc_start,
            0x003f_6ab8,
            120,
            &|c, r, seed| {
                let arg = if seed % 3 == 0 {
                    (r.next_u32() as u64) << 32 | r.next_u32() as u64
                } else {
                    r.next_u32() as u64
                };
                let lo = r.next_u32();
                let hi = r.next_u32();
                put_u64(c, CFG_V0, (r.next_u32() as u64) << 32 | r.next_u32() as u64);
                c.g[A0][0] = arg;
                c.g[A1][0] = ((r.next_u32() as u64) << 32) | lo as u64;
                c.g[A2][0] = ((r.next_u32() as u64) << 32) | hi as u64;
            },
        );
    }

    // --- VoipRpc_Stop / EnableVoice / DisableVoice. --------------------------------------------
    // Each is branchless: calls VoipRpc_Call with the command number (3/4/5), zero args, recv
    // buffer and 0x80. The fake journal checks the five lanes; the scripted full v0 passes out.

    wrapped!(old_voip_rpc_stop, ssx3_ee::s14::f_003f6af0__generated);
    wrapped!(new_voip_rpc_stop, a_voip_rpc_stop);

    #[test]
    fn voip_rpc_stop_boundary() {
        run_calls(
            old_voip_rpc_stop,
            new_voip_rpc_stop,
            0x003f_6af0,
            60,
            &|c, r, _seed| {
                put_u64(c, CFG_V0, (r.next_u32() as u64) << 32 | r.next_u32() as u64);
            },
        );
    }

    wrapped!(
        old_voip_rpc_enable_voice,
        ssx3_ee::s14::f_003f6b20__generated
    );
    wrapped!(new_voip_rpc_enable_voice, a_voip_rpc_enable_voice);

    #[test]
    fn voip_rpc_enable_voice_boundary() {
        run_calls(
            old_voip_rpc_enable_voice,
            new_voip_rpc_enable_voice,
            0x003f_6b20,
            60,
            &|c, r, _seed| {
                put_u64(c, CFG_V0, (r.next_u32() as u64) << 32 | r.next_u32() as u64);
            },
        );
    }

    wrapped!(
        old_voip_rpc_disable_voice,
        ssx3_ee::s14::f_003f6b50__generated
    );
    wrapped!(new_voip_rpc_disable_voice, a_voip_rpc_disable_voice);

    #[test]
    fn voip_rpc_disable_voice_boundary() {
        run_calls(
            old_voip_rpc_disable_voice,
            new_voip_rpc_disable_voice,
            0x003f_6b50,
            60,
            &|c, r, _seed| {
                put_u64(c, CFG_V0, (r.next_u32() as u64) << 32 | r.next_u32() as u64);
            },
        );
    }

    // --- VoipRpc_IsActive. ---------------------------------------------------------------------
    // Branches: the status word's low bit 0 or 1 with upper bits zero, all-ones, sign bit, and a
    // high-word-only value; the result is 0 or 1.

    wrapped!(old_voip_rpc_is_active, ssx3_ee::s14::f_003f6b80__generated);
    wrapped!(new_voip_rpc_is_active, a_voip_rpc_is_active);

    #[test]
    fn voip_rpc_is_active_boundary() {
        run_calls(
            old_voip_rpc_is_active,
            new_voip_rpc_is_active,
            0x003f_6b80,
            60,
            &|c, _r, seed| {
                let v = match seed % 6 {
                    0 => 0u64,
                    1 => 1,
                    2 => 0xffff_ffff_ffff_fffe,
                    3 => 0x0000_0001_0000_0001,
                    4 => 0x8000_0000_0000_0001,
                    _ => 2,
                };
                put_u64(c, CFG_SHARED_V0, v);
            },
        );
    }

    // --- VoipRpc_GetStatus. --------------------------------------------------------------------
    // Branches: out0/out1 normal, out0 aliasing the second receive word (the store must precede
    // the second load), out1 aliasing the first receive word, and out0 == out1. The fake writes
    // the two receive words during the call; the first word is also returned in v0.

    wrapped!(old_voip_rpc_get_status, ssx3_ee::s14::f_003f6ba0__generated);
    wrapped!(new_voip_rpc_get_status, a_voip_rpc_get_status);

    #[test]
    fn voip_rpc_get_status_boundary() {
        run_calls(
            old_voip_rpc_get_status,
            new_voip_rpc_get_status,
            0x003f_6ba0,
            80,
            &|c, r, seed| {
                c.bus
                    .write32(CFG_GET_FIRST, r.next_u32() | ((seed as u32) << 24));
                c.bus.write32(CFG_GET_SECOND, r.next_u32());
                let (out0, out1) = match seed % 4 {
                    0 => (GETSTATUS_OUT, GETSTATUS_OUT + 4),
                    1 => (VOIP_RPC_RECV_BUF + 4, GETSTATUS_OUT + 8),
                    2 => (GETSTATUS_OUT + 8, VOIP_RPC_RECV_BUF),
                    _ => (GETSTATUS_OUT + 0xc, GETSTATUS_OUT + 0xc),
                };
                c.g[A0][0] = ((r.next_u32() as u64) << 32) | out0 as u64;
                c.g[A1][0] = ((r.next_u32() as u64) << 32) | out1 as u64;
            },
        );
    }

    // --- VoipRpc_SetParams. --------------------------------------------------------------------
    // No branches: forwards the whole incoming a0 into a1 and a1 into a2 with command 6; the
    // fake journal compares the 64-bit lanes and the scripted full v0 passes out.

    wrapped!(old_voip_rpc_set_params, ssx3_ee::s14::f_003f6c10__generated);
    wrapped!(new_voip_rpc_set_params, a_voip_rpc_set_params);

    #[test]
    fn voip_rpc_set_params_boundary() {
        run_calls(
            old_voip_rpc_set_params,
            new_voip_rpc_set_params,
            0x003f_6c10,
            80,
            &|c, r, seed| {
                let a0 = if seed % 2 == 0 {
                    (r.next_u32() as u64) << 32 | r.next_u32() as u64
                } else {
                    r.next_u32() as u64
                };
                let a1 = (r.next_u32() as u64) << 32 | r.next_u32() as u64;
                put_u64(c, CFG_V0, (r.next_u32() as u64) << 32 | r.next_u32() as u64);
                c.g[A0][0] = a0;
                c.g[A1][0] = a1;
            },
        );
    }

    // --- VoipRpc_GetSharedStatus. --------------------------------------------------------------
    // Leaf: follows the pointer at gp+0x2a28 and returns the signed-extended word there (both
    // signs of the status word; pointer offsets in the fixture status block).

    wrapped!(
        old_voip_rpc_get_shared_status,
        ssx3_ee::s14::f_003f6c40__generated
    );
    wrapped!(new_voip_rpc_get_shared_status, a_voip_rpc_get_shared_status);

    #[test]
    fn voip_rpc_get_shared_status_boundary() {
        run_leaf(
            old_voip_rpc_get_shared_status,
            new_voip_rpc_get_shared_status,
            0x003f_6c40,
            60,
            &|c, r, seed| {
                fill(c, r, STATUS_BLOCK, 4);
                c.bus.write32(
                    STATUS_BLOCK + 4 * (seed % 4),
                    match seed % 4 {
                        0 => 0,
                        1 => 0x8000_0000u32.wrapping_add(seed),
                        2 => r.next_u32() | 0x8000_0000,
                        _ => r.next_u32(),
                    },
                );
                let ptr = STATUS_BLOCK + 4 * (seed % 4);
                c.bus.write32(GAME_GP + VOIP_RPC_SHARED_STATUS_GP, ptr);
            },
        );
    }

    // --- DirtyRpc_IntcHandler. -----------------------------------------------------------------
    // Leaf: Count = cycles + 13 in the low word (including a 32-bit wrap), delta = Count - last
    // (both signs/wraps, zero-extended into the 64-bit total), total += delta (64-bit wrap), last
    // updated, interrupts re-enabled, v0 = 0.

    wrapped!(
        old_dirty_rpc_intc_handler,
        ssx3_ee::s14::f_003f4410__generated
    );
    wrapped!(new_dirty_rpc_intc_handler, a_dirty_rpc_intc_handler);

    #[test]
    fn dirty_rpc_intc_handler_boundary() {
        run_leaf(
            old_dirty_rpc_intc_handler,
            new_dirty_rpc_intc_handler,
            0x003f_4410,
            100,
            &|c, r, seed| {
                c.cycles = match seed % 5 {
                    0 => 0,
                    1 => 1,
                    2 => 0xffff_fff8,
                    3 => 0x0000_0001_ffff_fff0,
                    _ => (r.next_u32() as u64) << 32 | r.next_u32() as u64,
                };
                let last = match seed % 4 {
                    0 => 0u32,
                    1 => 100,
                    2 => 0xffff_ffff,
                    _ => c.cycles.wrapping_add(13) as u32,
                };
                c.bus.write32(DIRTY_STATE + DIRTY_RPC_LAST_COUNT, last);
                let total = match (seed / 4) % 4 {
                    0 => 0u64,
                    1 => 0x1111_1111_2222_2222,
                    2 => u64::MAX - 3,
                    _ => r.next_u32() as u64 | ((r.next_u32() as u64) << 32),
                };
                put_u64(c, DIRTY_STATE + DIRTY_RPC_TOTAL, total);
                c.g[A1][0] = sx(DIRTY_STATE);
            },
        );
    }

    // --- ProtoAries_RpcReplyCallback. ----------------------------------------------------------
    // Leaf: reads the reply slot pointer from the word at sp, stores t3's low word at +0x10 and
    // clears +0xc and +0x8 in the old order; v0 = 0.

    wrapped!(
        old_proto_aries_rpc_reply_callback,
        ssx3_ee::s14::f_003f5a50__generated
    );
    wrapped!(
        new_proto_aries_rpc_reply_callback,
        a_proto_aries_rpc_reply_callback
    );

    #[test]
    fn proto_aries_rpc_reply_callback_boundary() {
        run_leaf(
            old_proto_aries_rpc_reply_callback,
            new_proto_aries_rpc_reply_callback,
            0x003f_5a50,
            80,
            &|c, r, _seed| {
                fill(c, r, REPLY_SLOT, 16);
                let slot = REPLY_SLOT + 0x10;
                c.bus.write32(crate::difftest::SP, slot);
                c.g[T3][0] = (r.next_u32() as u64) << 32 | r.next_u32() as u64;
            },
        );
    }

    // --- UsbKb_NullCallback. -------------------------------------------------------------------
    // Leaf: sets v0 = 0 and touches nothing else.

    wrapped!(
        old_usb_kb_null_callback,
        ssx3_ee::s14::f_003f61c8__generated
    );
    wrapped!(new_usb_kb_null_callback, a_usb_kb_null_callback);

    #[test]
    fn usb_kb_null_callback_boundary() {
        run_leaf(
            old_usb_kb_null_callback,
            new_usb_kb_null_callback,
            0x003f_61c8,
            60,
            &|_c, _r, _seed| {},
        );
    }

    // --- usbkb_copy_report. --------------------------------------------------------------------
    // Branches: report byte 6 zero (copies all 7 bytes to the pointer at 0x529098 in order, v0=0)
    // and nonzero (returns -1); destination at a few offsets.

    wrapped!(old_usbkb_copy_report, ssx3_ee::s15::f_0040cef8__generated);
    wrapped!(new_usbkb_copy_report, a_usbkb_copy_report);

    #[test]
    fn usbkb_copy_report_boundary() {
        run_leaf(
            old_usbkb_copy_report,
            new_usbkb_copy_report,
            0x0040_cef8,
            80,
            &|c, r, seed| {
                for i in 0..7u32 {
                    c.bus.write8(USB_KB_REPORT + i, r.next_u32() as u8);
                }
                let flag = if seed % 2 == 0 {
                    0u8
                } else {
                    1 + (r.next_u32() % 255) as u8
                };
                c.bus.write8(USB_KB_REPORT + 6, flag);
                let dest = REPORT_DEST + 4 * (seed % 4);
                c.bus.write32(USB_KB_REPORT_DEST_PTR, dest);
                fill(c, r, REPORT_DEST, 8);
            },
        );
    }

    // --- usbkb_count_repeats. ------------------------------------------------------------------
    // Branches: table count 0/negative (skip loop), 1..6 records; per record delay <= 0, rate
    // <= 0, state 0, state negative, state >= 3, and state 1 or 2 (increment, including a
    // 0xffffffff count field wrapping to 0); the count word is re-read for the loop bound.

    wrapped!(old_usbkb_count_repeats, ssx3_ee::s15::f_0040cf88__generated);
    wrapped!(new_usbkb_count_repeats, a_usbkb_count_repeats);

    #[test]
    fn usbkb_count_repeats_boundary() {
        run_leaf(
            old_usbkb_count_repeats,
            new_usbkb_count_repeats,
            0x0040_cf88,
            140,
            &|c, r, seed| {
                let count = match seed % 7 {
                    0 => 0u32,
                    1 => 0xffff_ffff,
                    2 => 1,
                    3 => 2,
                    4 => 3,
                    5 => 4,
                    _ => 6,
                };
                c.bus.write32(USB_KB_REPEAT_TABLE, count);
                c.bus.write32(USB_KB_REPEAT_POINTER, REPEAT_RECORDS_BASE);
                for k in 0..6u32 {
                    let rec = REPEAT_RECORDS_BASE + USB_KB_REPEAT_FIRST + USB_KB_REPEAT_STRIDE * k;
                    fill(c, r, rec, USB_KB_REPEAT_STRIDE / 4);
                    let class = (seed + k) % 8;
                    let (state, delay, rate) = match class {
                        0 => (1u32, 1u32, 1u32),
                        1 => (2, 2, 2),
                        2 => (0, 1, 1),
                        3 => (3, 1, 1),
                        4 => (0x8000_0000u32.wrapping_add((seed & 1) << 30), 1, 1),
                        5 => (1, 0, 1),
                        6 => (1, 1, 0),
                        _ => (1, 0xffff_ffff, 0xffff_ffff),
                    };
                    let state = if class == 4 && (seed / 8) % 2 == 1 {
                        0xffff_ffff
                    } else {
                        state
                    };
                    let delay = if class == 5 && (seed / 8) % 2 == 1 {
                        0xffff_ffff
                    } else {
                        delay
                    };
                    let rate = if class == 6 && (seed / 8) % 2 == 1 {
                        0xffff_ffff
                    } else {
                        rate
                    };
                    c.bus.write32(rec, state);
                    let old_count = if (seed + k) % 3 == 0 {
                        0xffff_ffff
                    } else {
                        r.next_u32()
                    };
                    c.bus.write32(rec.wrapping_add(4), old_count);
                    c.bus.write32(rec.wrapping_add(8), delay);
                    c.bus.write32(rec.wrapping_add(0xc), rate);
                }
            },
        );
    }
}
