//! libusbkb (`src/lib/usbkb.cpp`) without the kernel: the driver lock (a count-1 semaphore the
//! commands took and the RPC end function or `sceUsbKbSync` gave back) is gone, the interrupt
//! handler goes through `Hooks::add_handler`/`remove_handler`/`irq_enable`.
//!
//! The word at [`SEMA`] stays as the "driver is up" flag (`-1` while down, as before; any other
//! value while up). It used to hold the semaphore id; now it holds [`UP`].
//!
//! Every command is the same shape: fail with -1 while the driver is down, with -11 for a bad
//! keyboard index, send the RPC through `sceSifCallRpc` (-2 and a message when it fails), then
//! record the pending request kind (`COUNT + 0x90`), keyboard (`+ 0x94`) and output pointer
//! (`+ 0x98`) that `libusbkb_SyncResult` completes.

use crate::abi::{arg, ret, set_ret};
use crate::call::{JOB_RA, Unwound, call_ptr, gcall};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;

type R<T> = Result<T, Unwound>;

/// Driver flag (was the semaphore id): `DOWN` while the driver is not running.
pub const SEMA: u32 = 0x0045_3438;
pub const DOWN: u32 = 0xffff_ffff;
/// What the flag holds while the driver runs.
pub const UP: u32 = 1;

/// Keyboard count; the pending request lives behind it (`+0x90` kind, `+0x94` keyboard,
/// `+0x98` output pointer, `+0x9c` interrupt handler id).
pub const COUNT: u32 = 0x0052_9000;
/// Pointer to the per-keyboard state array (stride [`STRIDE`]).
pub const BASE: u32 = 0x0052_9004;
pub const STRIDE: u32 = 0x38;
/// First keyboard state, where the array lives after init.
pub const FIRST_STATE: u32 = 0x0052_91d0;
/// RPC client block of the driver.
pub const CLIENT: u32 = 0x0052_90a0;
/// Send buffers of the driver RPCs (first byte: keyboard index).
pub const SEND: u32 = 0x0052_9100;
pub const SEND2: u32 = 0x0052_9140;
/// Callbacks `sync_result` calls, by request kind (one word each).
pub const CB_TABLE: u32 = 0x0045_3420;
/// The RPC end function passed with every command.
pub const END_CALLBACK: u32 = 0x0040_c8b0;

// Pending request words behind `COUNT`.
const REQ_KIND: u32 = COUNT + 0x90;
const REQ_KB: u32 = COUNT + 0x94;
const REQ_OUT: u32 = COUNT + 0x98;
const REQ_HANDLER: u32 = COUNT + 0x9c;

// Request kinds (the RPC function numbers).
const KIND_GET_INFO: u32 = 1;
const KIND_READ: u32 = 2;
const KIND_GET_LOCATION: u32 = 3;
const KIND_LED_STATUS: u32 = 4;
const KIND_LED_MODE: u32 = 5;
const KIND_CLEAR_RBUF: u32 = 6;

// Guest functions that are still register-level.
const SIF_INIT_RPC: u32 = 0x0042_6408;
const SIF_BIND_RPC: u32 = 0x0042_6b48;
const SIF_CALL_RPC: u32 = 0x0042_6d18;
const SIF_CHECK_STAT_RPC: u32 = 0x0042_6f08;
const SYNC_RESULT: u32 = 0x0040_c8c0;
const GET_INFO: u32 = 0x0040_c2e8;
const SYNC: u32 = 0x0040_c810;
const PRINTF: u32 = 0x0042_5c60;
const DINTR: u32 = 0x0042_c078;
const EINTR: u32 = 0x0042_c0c0;

/// The INTC cause the keyboard interrupt uses, and its handler (`0x410000 - 0x3078`).
const INTC_CAUSE: u32 = 3;
const INTC_HANDLER: u32 = 0x0040_cf88;
/// What `sceUsbKbInit` passes as the handler argument: the compiler left `0x530000` in `a3`.
const INTC_ARG: u32 = 0x0053_0000;

const BAD_INDEX: i32 = -11;
const BAD_MODE: i32 = -12;
const RPC_FAILED: i32 = -2;

/// Bind calls before the bind loop halts (the old body spun 0x10001 passes between two binds;
/// the HLE binds at once).
const BIND_RETRIES: u32 = 1000;

const NO_ARGS: [u32; 0] = [];

fn rd(c: &mut Cpu, a: u32) -> u32 {
    c.bus.read32(a)
}
fn wr(c: &mut Cpu, a: u32, v: u32) {
    c.bus.write32(a, v)
}

fn is_down(c: &mut Cpu) -> bool {
    rd(c, SEMA) == DOWN
}

/// Run `f` with `size` bytes of scratch stack at `base` (below `sp`, so callees keep off it).
fn with_stack<T>(c: &mut Cpu, size: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let saved = c.g[SP][0];
    let base = (saved as u32).wrapping_sub(size);
    c.g[SP][0] = sx(base);
    let r = f(c, base)?;
    c.g[SP][0] = saved;
    Ok(r)
}

/// `sceSifCallRpc(client, kind, 1, SEND, 0x10, SEND2, rsize, END_CALLBACK, 0)`: eight register
/// arguments and the ninth (end parameter) at `sp+0`.
fn call_rpc(c: &mut Cpu, frame: u32, kind: u32, rsize: u32) -> R<u32> {
    with_stack(c, frame, |c, base| {
        wr(c, base, 0);
        let args = [CLIENT, kind, 1, SEND, 0x10, SEND2, rsize, END_CALLBACK];
        const REGS: [usize; 8] = [A0, A1, A2, A3, T0, T1, T2, T3];
        for (r, v) in REGS.iter().zip(args) {
            c.g[*r][0] = sx(v);
        }
        call_ptr(c, SIF_CALL_RPC, JOB_RA)?;
        Ok(c.g[V0][0] as u32)
    })
}

/// A command's RPC: 0, or -2 after printing `fmt` with the failing result.
fn send(c: &mut Cpu, frame: u32, kind: u32, rsize: u32, fmt: u32) -> R<i32> {
    let rc = call_rpc(c, frame, kind, rsize)?;
    if rc != 0 {
        // `a2 = 1` and `a3 = SEND` are what the old body left in the registers (printf's
        // varargs; observable in the call log).
        gcall(c, PRINTF, [fmt, rc, 1, SEND])?;
        return Ok(RPC_FAILED);
    }
    Ok(0)
}

/// Record the pending request.
fn pending(c: &mut Cpu, kind: u32, kb: Option<u32>, out: u32) {
    wr(c, REQ_KIND, kind);
    if let Some(kb) = kb {
        wr(c, REQ_KB, kb);
    }
    wr(c, REQ_OUT, out);
}

/// `int sceUsbKbInit(int *count_out)` (0x40c028): start the driver. Returns 0, or -1 when the
/// bind fails, the keyboard count is not 1..=127 or the interrupt handler cannot be added.
///
/// A bind that does not complete after [`BIND_RETRIES`] calls halts.
pub fn sce_usb_kb_init(c: &mut Cpu, count_out: u32) -> R<i32> {
    // The old body's 0x100-byte frame: the count at sp+0, the sync result at sp+0xb0 (the
    // driver writes through the pointers); callees see the same stack addresses.
    with_stack(c, 0x100, |c, buf| init_body(c, buf, count_out))
}

fn init_body(c: &mut Cpu, buf: u32, count_out: u32) -> R<i32> {
    gcall(c, SIF_INIT_RPC, [0])?;
    let mut tries = 0;
    loop {
        let r = gcall(c, SIF_BIND_RPC, [CLIENT, 0x8000_0211, 0])? as i32;
        if r < 0 {
            gcall(c, PRINTF, [0x0049_8240])?;
            return Ok(-1);
        }
        if rd(c, CLIENT + 0x24) != 0 {
            break;
        }
        tries += 1;
        if tries >= BIND_RETRIES {
            let pc = c.pc;
            (c.hooks.fatal)(c, pc, "sceUsbKbInit: the keyboard server never bound");
            return Ok(-1);
        }
    }
    wr(c, SEMA, UP);
    let count = {
        if gcall(c, GET_INFO, [buf])? != 0 {
            0
        } else {
            gcall(c, SYNC, [0, buf + 0xb0])?;
            if rd(c, buf + 0xb0) != 0 {
                0
            } else {
                rd(c, buf) as i32
            }
        }
    };
    if count <= 0 || count >= 128 {
        wr(c, SEMA, DOWN);
        return Ok(-1);
    }
    let count = count as u32;
    wr(c, COUNT, count);
    wr(c, count_out, count);
    wr(c, BASE, FIRST_STATE);
    for i in 0..count {
        let e = FIRST_STATE.wrapping_add(STRIDE.wrapping_mul(i));
        for (off, v) in [
            (8, 1),
            (0x34, 0),
            (0, 1),
            (4, 1),
            (0xc, 0),
            (0x10, 0),
            (0x14, 0),
            (0x18, 0),
            (0x1c, 0),
            (0x2c, 0),
            (0x30, 0),
        ] {
            wr(c, e + off, v);
        }
        c.bus.write16(e + 0x20, 0);
    }
    wr(c, COUNT + 0x10, 0);
    let id = (c.hooks.add_handler)(c, false, INTC_CAUSE, INTC_HANDLER, INTC_ARG);
    wr(c, REQ_HANDLER, id as u32);
    if id >= 0 {
        crate::kernel::enable_intc(c, INTC_CAUSE)?;
        Ok(0)
    } else {
        wr(c, SEMA, DOWN);
        Ok(-1)
    }
}

/// `int sceUsbKbEnd()` (0x40c220): remove the interrupt handler (and mask the cause), mark the
/// driver down. Always 0 (the kernel's remove and delete cannot fail).
pub fn sce_usb_kb_end(c: &mut Cpu) -> R<i32> {
    let was_enabled = gcall(c, DINTR, NO_ARGS)?;
    let id = rd(c, REQ_HANDLER) as i32;
    (c.hooks.remove_handler)(c, false, id);
    (c.hooks.irq_enable)(c, false, INTC_CAUSE, false);
    if was_enabled != 0 {
        gcall(c, EINTR, NO_ARGS)?;
    }
    wr(c, SEMA, DOWN);
    Ok(0)
}

/// `int sceUsbKbGetInfo(int *out)` (0x40c2e8): -1 while down, -2 when the RPC fails, else 0.
pub fn sce_usb_kb_get_info(c: &mut Cpu, out: u32) -> R<i32> {
    if is_down(c) {
        return Ok(-1);
    }
    let r = send(c, 0x30, KIND_GET_INFO, 0x90, 0x0049_82d0)?;
    if r == 0 {
        pending(c, KIND_GET_INFO, None, out);
    }
    Ok(r)
}

/// `int sceUsbKbRead(int idx, int *out)` (0x40c390): -1 while down, -11 for a bad index (an
/// unsigned compare), -2 when the RPC fails, else 0.
pub fn sce_usb_kb_read(c: &mut Cpu, idx: u32, out: u32) -> R<i32> {
    if is_down(c) {
        return Ok(-1);
    }
    if idx >= rd(c, COUNT) {
        return Ok(BAD_INDEX);
    }
    c.bus.write8(SEND, idx as u8);
    let r = send(c, 0x60, KIND_READ, 0x50, 0x0049_82f8)?;
    if r == 0 {
        pending(c, KIND_READ, Some(idx), out);
    }
    Ok(r)
}

/// `int sceUsbKbGetLocation(int idx, int *out)` (0x40c470): as `read`, but the index compare is
/// signed.
pub fn sce_usb_kb_get_location(c: &mut Cpu, idx: i32, out: u32) -> R<i32> {
    if is_down(c) {
        return Ok(-1);
    }
    if idx >= rd(c, COUNT) as i32 {
        return Ok(BAD_INDEX);
    }
    c.bus.write8(SEND, idx as u8);
    let r = send(c, 0x60, KIND_GET_LOCATION, 0x10, 0x0049_8320)?;
    if r == 0 {
        pending(c, KIND_GET_LOCATION, Some(idx as u32), out);
    }
    Ok(r)
}

/// `int sceUsbKbSetLEDStatus(int idx, int status)` (0x40c550): the low byte of `status` goes to
/// the keyboard. -1 while down, -11 for a bad index (signed), -2 when the RPC fails, else 0.
pub fn sce_usb_kb_set_led_status(c: &mut Cpu, idx: i32, status: u32) -> R<i32> {
    if is_down(c) {
        return Ok(-1);
    }
    if idx >= rd(c, COUNT) as i32 {
        return Ok(BAD_INDEX);
    }
    c.bus.write8(SEND, idx as u8);
    c.bus.write8(SEND + 1, status as u8);
    let r = send(c, 0x50, KIND_LED_STATUS, 0x10, 0x0049_8350)?;
    if r == 0 {
        pending(c, KIND_LED_STATUS, Some(idx as u32), 0);
    }
    Ok(r)
}

/// `int sceUsbKbSetLEDMode(int idx, int mode)` (0x40c628): mode 0..=2, recorded in the head of
/// the keyboard's state entry before the RPC. -1 while down, -11 for a bad index (signed), -12
/// for a bad mode (unsigned), -2 when the RPC fails, else 0.
pub fn sce_usb_kb_set_led_mode(c: &mut Cpu, idx: i32, mode: u32) -> R<i32> {
    if is_down(c) {
        return Ok(-1);
    }
    if idx >= rd(c, COUNT) as i32 {
        return Ok(BAD_INDEX);
    }
    if mode >= 3 {
        return Ok(BAD_MODE);
    }
    let base = rd(c, BASE);
    wr(
        c,
        base.wrapping_add((idx as u32).wrapping_mul(STRIDE)),
        mode,
    );
    c.bus.write8(SEND, idx as u8);
    c.bus.write8(SEND + 1, mode as u8);
    let r = send(c, 0x50, KIND_LED_MODE, 0x10, 0x0049_8380)?;
    if r == 0 {
        pending(c, KIND_LED_MODE, Some(idx as u32), 0);
    }
    Ok(r)
}

/// `int libusbkb_SyncResult()` (0x40c8c0): finish the pending request: its callback (kinds
/// 1..=5, a function pointer in [`CB_TABLE`]) gives the result; the request is cleared.
pub fn libusbkb_sync_result(c: &mut Cpu) -> R<u32> {
    let kind = rd(c, REQ_KIND);
    let mut result = 0;
    if kind.wrapping_sub(1) < 5 {
        let target = rd(c, CB_TABLE.wrapping_add(kind << 2));
        result = gcall(c, target, [0])?;
    }
    wr(c, REQ_OUT, 0);
    wr(c, REQ_KIND, 0);
    Ok(result)
}

/// `int sceUsbKbSync(int mode, int *out)` (0x40c810): mode 0 completes the pending request
/// (the HLE has answered already) and stores its result in `*out`; mode 1 polls the RPC (1
/// while busy, else as mode 0); other modes give -11. -1 while down.
pub fn sce_usb_kb_sync(c: &mut Cpu, mode: u32, out: u32) -> R<i32> {
    if is_down(c) {
        return Ok(-1);
    }
    match mode {
        0 => {
            let r = gcall(c, SYNC_RESULT, NO_ARGS)?;
            wr(c, out, r);
            Ok(0)
        }
        1 => {
            if gcall(c, SIF_CHECK_STAT_RPC, [CLIENT])? != 0 {
                return Ok(1);
            }
            let r = gcall(c, SYNC_RESULT, NO_ARGS)?;
            wr(c, out, r);
            Ok(0)
        }
        _ => Ok(BAD_INDEX),
    }
}

/// `int sceUsbKbClearRbuf(int idx)` (0x40d4a0): clear keyboard `idx`'s key buffer. -1 while
/// down, -11 for a bad index (unsigned), -2 when the RPC fails, else 0.
pub fn sce_usb_kb_clear_rbuf(c: &mut Cpu, idx: u32) -> R<i32> {
    if is_down(c) {
        return Ok(-1);
    }
    if idx >= rd(c, COUNT) {
        return Ok(BAD_INDEX);
    }
    c.bus.write8(SEND, idx as u8);
    let r = send(c, 0x50, KIND_CLEAR_RBUF, 0, 0x0049_82f8)?;
    if r == 0 {
        let e = rd(c, BASE).wrapping_add(STRIDE.wrapping_mul(idx));
        for off in [0x34, 0x10, 0x14, 0x2c, 0x30] {
            wr(c, e + off, 0);
        }
        c.bus.write16(e + 0x20, 0);
    }
    Ok(r)
}

/// `libusbkb_RpcEndCallback` (0x40c8b0): used to `iSignalSema` the driver lock; nothing now.
pub fn rpc_end_callback(_c: &mut Cpu) {}

// --- Keyboard state (the per-keyboard array at `[BASE]`, `STRIDE` bytes each) ---------------
//
// `sKbPort`: four words (`ledMode`, code type, arrangement, read mode), then the repeat state
// and the 4-entry key ring. `sKbData` (a report): LED, modifiers, key count, 62 key halfwords.

const P_CODE_TYPE: u32 = 0x4;
const P_ARRANGEMENT: u32 = 0x8;
const P_READ_MODE: u32 = 0xc;
const P_STATE: u32 = 0x10;
const P_COUNT: u32 = 0x14;
const P_DELAY: u32 = 0x18;
const P_RATE: u32 = 0x1c;
const P_LAST: u32 = 0x20;
const P_RING: u32 = 0x22;
const P_WR: u32 = 0x2c;
const P_RD: u32 = 0x30;
const P_N: u32 = 0x34;

const D_LED: u32 = 0x0;
const D_MOD: u32 = 0x4;
const D_N: u32 = 0x8;
const D_KEYS: u32 = 0xc;
const D_SIZE: u32 = 0x88;

/// The previous report (`libusbkb_state.prev`, an `sKbData`), and the receive buffer the
/// server filled (`SEND2`): LED, key count, modifiers, reserved, key codes.
const PREV: u32 = 0x0052_9008;
const RECV: u32 = SEND2;

/// Keypad conversion table: two rows (Num Lock off/on) of 21 `{raw byte, pad, code}` entries.
const KEYPAD_TABLE: u32 = 0x0049_8fc8;
const KEYPAD_ROW: u32 = 0x54;
/// Raw-code tables per arrangement (256 plain halfwords, then 256 shifted), and the message
/// printed for an unknown arrangement.
const CNV_TABLES: [u32; 3] = [0x0049_83c8, 0x0049_87c8, 0x0049_8bc8];
const MSG_BAD_ARRANGEMENT: u32 = 0x0049_83b0;

const CNV_RAW_CODE: u32 = 0x0040_d268;
const CNV_KEYPAD_CODE: u32 = 0x0040_d3c0;
const CONVERT_KEY_CODES: u32 = 0x0040_d118;
const KEY_BUF_PUSH: u32 = 0x0040_d040;
const KEY_BUF_POP: u32 = 0x0040_d0b0;
const RESET_KEY_BUF: u32 = 0x0040_d010;

fn rd16(c: &mut Cpu, a: u32) -> u32 {
    c.bus.read16(a) as u32
}
fn rd8(c: &mut Cpu, a: u32) -> u32 {
    c.bus.read8(a) as u32
}
fn wr16(c: &mut Cpu, a: u32, v: u32) {
    c.bus.write16(a, v as u16)
}

/// Keyboard `idx`'s state entry (no range check, as the driver has none).
fn port(c: &mut Cpu, idx: u32) -> u32 {
    rd(c, BASE).wrapping_add(idx.wrapping_mul(STRIDE))
}

/// A call with six register arguments (`a0..a3`, `t0`, `t1`).
fn call6(c: &mut Cpu, f: u32, a: [u32; 6]) -> R<u32> {
    const REGS: [usize; 6] = [A0, A1, A2, A3, T0, T1];
    for (r, v) in REGS.iter().zip(a) {
        c.g[*r][0] = sx(v);
    }
    call_ptr(c, f, JOB_RA)?;
    Ok(c.g[V0][0] as u32)
}

/// `int sceUsbKbSetRepeat(int idx, int delay, int rate)` (0x40c728): set the repeat delay and
/// rate (both non-negative) and restart the count. -11 for a negative delay, -12 for a negative
/// rate; the keyboard index is not checked.
pub fn sce_usb_kb_set_repeat(c: &mut Cpu, idx: i32, delay: i32, rate: i32) -> i32 {
    if delay < 0 {
        return BAD_INDEX;
    }
    if rate < 0 {
        return BAD_MODE;
    }
    let p = port(c, idx as u32);
    wr(c, p + P_RATE, rate as u32);
    wr(c, p + P_DELAY, delay as u32);
    wr(c, p + P_COUNT, 0);
    0
}

/// `int sceUsbKbSetCodeType(int idx, unsigned type)` (0x40c770): 0 raw codes, 1 converted. -11
/// for a bad index (signed), -12 for a bad type.
pub fn sce_usb_kb_set_code_type(c: &mut Cpu, idx: i32, ty: u32) -> i32 {
    if idx >= rd(c, COUNT) as i32 {
        return BAD_INDEX;
    }
    if ty >= 2 {
        return BAD_MODE;
    }
    let p = port(c, idx as u32);
    wr(c, p + P_CODE_TYPE, ty);
    0
}

/// `int sceUsbKbSetArrangement(int idx, unsigned arr)` (0x40c7c0): the key layout 0..=2. -11
/// for a bad index (signed), -12 for a bad layout.
pub fn sce_usb_kb_set_arrangement(c: &mut Cpu, idx: i32, arr: u32) -> i32 {
    if idx >= rd(c, COUNT) as i32 {
        return BAD_INDEX;
    }
    if arr >= 3 {
        return BAD_MODE;
    }
    let p = port(c, idx as u32);
    wr(c, p + P_ARRANGEMENT, arr);
    0
}

/// `int sceUsbKbSetReadMode(int idx, unsigned mode)` (0x40d430): 0 converted keys, 1 raw
/// reports. A change clears the repeat count, the ring positions, the repeated key and the
/// previous report's key count. -11 for a bad index (signed), -12 for a bad mode.
pub fn sce_usb_kb_set_read_mode(c: &mut Cpu, idx: i32, mode: u32) -> i32 {
    if idx >= rd(c, COUNT) as i32 {
        return BAD_INDEX;
    }
    if mode >= 2 {
        return BAD_MODE;
    }
    let p = port(c, idx as u32);
    if rd(c, p + P_READ_MODE) != mode {
        wr(c, p + P_COUNT, 0);
        wr(c, p + P_WR, 0);
        wr(c, p + P_RD, 0);
        wr(c, PREV + D_N, 0);
        wr16(c, p + P_LAST, 0);
        wr(c, p + P_READ_MODE, mode);
    }
    0
}

/// `void libusbkb_ResetKeyBuf(int idx)` (0x40d010): empty keyboard `idx`'s key ring and clear
/// its repeat count. (The old body left 0 in `v0`.)
pub fn libusbkb_reset_key_buf(c: &mut Cpu, idx: u32) {
    let p = port(c, idx);
    wr(c, p + P_COUNT, 0);
    wr(c, p + P_N, 0);
    wr(c, p + P_WR, 0);
    wr(c, p + P_RD, 0);
}

/// `int libusbkb_KeyBufPush(int idx, int code)` (0x40d040): queue the low 16 bits of `code`
/// in the 4-entry ring. -1 when full (signed count test), else 0.
pub fn libusbkb_key_buf_push(c: &mut Cpu, idx: u32, code: u32) -> i32 {
    let p = port(c, idx);
    if (rd(c, p + P_N) as i32) >= 4 {
        return -1;
    }
    let w = rd(c, p + P_WR);
    wr16(c, p.wrapping_add(w << 1).wrapping_add(P_RING), code);
    let w = w.wrapping_add(1);
    wr(c, p + P_WR, w);
    if (w as i32) >= 4 {
        wr(c, p + P_WR, 0);
    }
    let n = rd(c, p + P_N).wrapping_add(1);
    wr(c, p + P_N, n);
    0
}

/// `int libusbkb_KeyBufPop(int idx, u16 *out)` (0x40d0b0): the oldest queued key into `*out`.
/// -1 when empty (signed count test), else 0.
pub fn libusbkb_key_buf_pop(c: &mut Cpu, idx: u32, out: u32) -> i32 {
    let p = port(c, idx);
    if (rd(c, p + P_N) as i32) <= 0 {
        return -1;
    }
    let r = rd(c, p + P_RD);
    let key = rd16(c, p.wrapping_add(r << 1).wrapping_add(P_RING));
    wr16(c, out, key);
    let r = r.wrapping_add(1);
    wr(c, p + P_RD, r);
    if (r as i32) >= 4 {
        wr(c, p + P_RD, 0);
    }
    let n = rd(c, p + P_N).wrapping_sub(1);
    wr(c, p + P_N, n);
    0
}

/// `unsigned libusbkb_CnvKeypadCode(int leds, int raw)` (0x40d3c0): look `raw & 0xff` up in the
/// keypad table row `leds & 1` (Num Lock). A match gives its code with bit 0x4000 set, else
/// the byte itself.
pub fn libusbkb_cnv_keypad_code(c: &mut Cpu, leds: u32, raw: u32) -> u32 {
    let row = KEYPAD_TABLE.wrapping_add((leds & 1) * KEYPAD_ROW);
    let raw = raw & 0xff;
    for i in 0..21 {
        let e = row + i * 4;
        if rd8(c, e) == raw {
            return rd16(c, e + 2) | 0x4000;
        }
    }
    raw
}

/// `unsigned short sceUsbKbCnvRawCode(int arr, int mods, int leds, unsigned short raw)`
/// (0x40d268): map a raw HID code to a character code through the layout table (shifted half
/// when `mods & 0x22`). 0 gives 0, codes from 0x100 come back unchanged; a 0x4000 entry is a
/// keypad key (`libusbkb_CnvKeypadCode`), 0x8000 gives the raw code with bit 15 set; Caps Lock
/// (`leds & 2`) upper-cases letters, and lower-cases them again while shifted. An unknown
/// arrangement prints a message and reads through a null table.
pub fn sce_usb_kb_cnv_raw_code(c: &mut Cpu, arr: i32, mods: u32, leds: u32, raw: u32) -> R<u32> {
    let up = mods & 0x22 != 0;
    let ch = raw & 0xffff;
    let table = match usize::try_from(arr).ok().and_then(|a| CNV_TABLES.get(a)) {
        Some(t) => t + ((up as u32) << 9),
        None => {
            gcall(c, PRINTF, [MSG_BAD_ARRANGEMENT])?;
            0
        }
    };
    if ch == 0 {
        return Ok(0);
    }
    if ch >= 0x100 {
        return Ok(ch);
    }
    let mut cc = rd16(c, table.wrapping_add(ch << 1));
    if cc == 0x4000 {
        cc = gcall(c, CNV_KEYPAD_CODE, [leds & 0xff, ch & 0xff])?;
    }
    if cc == 0x8000 {
        cc = ch | 0x8000;
    }
    let caps = leds & 2 != 0;
    if cc.wrapping_sub(0x61) & 0xffff < 0x1a && caps {
        cc = cc.wrapping_sub(0x20) & 0xffff;
    }
    if cc.wrapping_sub(0x41) & 0xffff < 0x1a && caps && up {
        cc = cc.wrapping_add(0x20) & 0xffff;
    }
    Ok(cc)
}

/// `int libusbkb_ConvertKeyCodes(int idx, int mods, int leds, int count, u16 *src, u16 *dst)`
/// (0x40d118): copy up to `count` codes from `src` to `dst` (it may be `src`), stopping at a 0
/// code: unchanged for code type 0, through `sceUsbKbCnvRawCode` with the keyboard's
/// arrangement for type 1 (any other type writes nothing). Returns how many were written.
pub fn libusbkb_convert_key_codes(
    c: &mut Cpu,
    idx: u32,
    mods: u32,
    leds: u32,
    count: i32,
    src: u32,
    dst: u32,
) -> R<i32> {
    let p = port(c, idx);
    let ty = rd(c, p + P_CODE_TYPE);
    if ty > 1 {
        return Ok(0);
    }
    let arr = rd(c, p + P_ARRANGEMENT);
    let mut i: i32 = 0;
    if count > 0 && rd16(c, src) != 0 {
        loop {
            let at = (i as u32) << 1;
            let code = rd16(c, src.wrapping_add(at));
            let v = if ty == 0 {
                code
            } else {
                gcall(c, CNV_RAW_CODE, [arr, mods & 0xff, leds & 0xff, code])? & 0xffff
            };
            wr16(c, dst.wrapping_add(at), v);
            i += 1;
            if !(i < count && rd16(c, src.wrapping_add((i as u32) << 1)) != 0) {
                break;
            }
        }
    }
    Ok(i)
}

/// `int libusbkb_SetLEDStatusCallback()` / `libusbkb_SetLEDModeCallback()` (0x40cf48,
/// 0x40cf68, the same body): 0 when the reply echoes the keyboard number sent, else -1.
pub fn libusbkb_led_callback(c: &mut Cpu) -> i32 {
    if rd8(c, RECV + 1) == rd8(c, SEND + 1) {
        0
    } else {
        -1
    }
}

/// `int libusbkb_ReadCallback()` (0x40c980): the result handler of the read request. Turns the
/// HID report in [`RECV`] into key codes in the caller's report (`[REQ_OUT]`, an `sKbData`) for
/// keyboard `[REQ_KB]`, with key repeat. -1 when the report's count byte is 0xff, else 0.
///
/// Raw mode (read mode 1): the report's LED, modifiers and non-zero keys (one 0 key when there
/// are none) are converted and returned. Otherwise the repeat state advances first (state 1:
/// after `delay` counts the ring is emptied and the repeated key queued, state 2: it is queued
/// again every `rate` counts); a report without keys returns one queued key (with the previous
/// LED and modifiers) or none, a first code of 1 (roll-over) stops the repeat and returns
/// none, anything else returns the codes missing from the previous report (`PREV`) after
/// emptying the ring, and the report becomes the previous one.
///
/// The current report (`cur`) lives in a scratch frame because the register-level
/// `libusbkb_ConvertKeyCodes` is handed pointers to its keys, and the previous report is a
/// byte copy of it (including the unwritten bytes, as the original copies the whole struct).
pub fn libusbkb_read_callback(c: &mut Cpu) -> R<i32> {
    // The old body's 0x1a0-byte frame: `cur` at sp+0, the held-key conversion at sp+0x90, the
    // popped key at sp+0x110.
    with_stack(c, 0x1a0, read_callback_body)
}

fn read_callback_body(c: &mut Cpu, cur: u32) -> R<i32> {
    let held = cur + 0x90;
    let key = cur + 0x110;
    let out = rd(c, REQ_OUT);
    let kb = rd(c, REQ_KB);
    let p = port(c, kb);
    let count = rd8(c, RECV + 1);
    if count == 0xff {
        return Ok(-1);
    }
    let out_keys = out.wrapping_add(D_KEYS);

    if rd(c, p + P_READ_MODE) == 1 {
        let leds = rd8(c, RECV);
        let mods = rd8(c, RECV + 2);
        wr(c, out + D_LED, leds);
        wr(c, out + D_N, count);
        wr(c, out + D_MOD, mods);
        if count == 0 {
            return Ok(0);
        }
        let mut j = 0;
        for i in 0..count {
            let k = rd8(c, RECV + 4 + i);
            if k != 0 {
                wr16(c, out_keys.wrapping_add(j << 1), k);
                j += 1;
            }
        }
        wr(c, out + D_N, j);
        if j == 0 {
            wr16(c, out_keys, 0);
            wr(c, out + D_N, 1);
        }
        let n = rd(c, out + D_N);
        call6(
            c,
            CONVERT_KEY_CODES,
            [kb, mods & 0xff, leds & 0xff, n, out_keys, out_keys],
        )?;
        return Ok(0);
    }

    // The repeat advances first.
    let rep_last = |c: &mut Cpu| rd16(c, p + P_LAST);
    let int = |c: &mut Cpu, a: u32| rd(c, a) as i32;
    match int(c, p + P_STATE) {
        1 if int(c, p + P_COUNT) >= int(c, p + P_DELAY) => {
            wr(c, p + P_COUNT, 0);
            gcall(c, RESET_KEY_BUF, [kb])?;
            if int(c, p + P_DELAY) >= 2 {
                gcall(c, KEY_BUF_PUSH, [kb, 0])?;
            }
            let last = rep_last(c);
            gcall(c, KEY_BUF_PUSH, [kb, last])?;
            if int(c, p + P_RATE) >= 2 {
                gcall(c, KEY_BUF_PUSH, [kb, 0])?;
            }
            wr(c, p + P_STATE, 2);
        }
        2 if int(c, p + P_COUNT) >= int(c, p + P_RATE) => {
            wr(c, p + P_COUNT, 0);
            let last = rep_last(c);
            gcall(c, KEY_BUF_PUSH, [kb, last])?;
            if int(c, p + P_RATE) >= 2 {
                gcall(c, KEY_BUF_PUSH, [kb, 0])?;
            }
        }
        _ => {}
    }

    if count == 0 {
        if gcall(c, KEY_BUF_POP, [kb, key])? == 0 {
            let k = rd16(c, key);
            wr(c, out + D_N, 1);
            wr16(c, out_keys, k);
            let (led, mods) = (rd(c, PREV + D_LED), rd(c, PREV + D_MOD));
            wr(c, out + D_LED, led);
            wr(c, out + D_MOD, mods);
        } else {
            wr(c, out + D_N, 0);
        }
        return Ok(0);
    }
    if rd8(c, RECV + 4) == 1 {
        wr(c, p + P_STATE, 0);
        wr(c, out + D_N, 0);
        return Ok(0);
    }

    // The report's non-zero keys, as the current report.
    let leds = rd8(c, RECV);
    let mods = rd8(c, RECV + 2);
    wr(c, cur + D_LED, leds);
    wr(c, cur + D_MOD, mods);
    let mut j = 0;
    for i in 0..count {
        let k = rd8(c, RECV + 4 + i);
        if k != 0 {
            wr16(c, (cur + D_KEYS).wrapping_add(j << 1), k);
            j += 1;
        }
    }
    wr(c, cur + D_N, j);
    gcall(c, RESET_KEY_BUF, [kb])?;
    let first = rd16(c, cur + D_KEYS);
    if first == 0 || mods != rd(c, PREV + D_MOD) {
        wr16(c, out_keys, 0);
        wr(c, out + D_N, 1);
        wr16(c, p + P_LAST, 0);
        wr(c, out + D_LED, leds);
        wr(c, out + D_MOD, mods);
        wr(c, p + P_STATE, 0);
    } else {
        let n = j as i32;
        if rd16(c, PREV + D_KEYS) != 0 {
            // Only the keys the previous report did not have.
            let mut k = 0u32;
            for i in 0..n {
                let ck = rd16(c, (cur + D_KEYS).wrapping_add((i as u32) << 1));
                let mut jj = 0i32;
                while jj < int(c, PREV + D_N)
                    && ck != rd16(c, (PREV + D_KEYS).wrapping_add((jj as u32) << 1))
                {
                    jj += 1;
                }
                if jj == int(c, PREV + D_N) {
                    wr16(c, out_keys.wrapping_add(k << 1), ck);
                    k += 1;
                }
            }
            wr(c, out + D_N, k);
        } else {
            for i in 0..n as u32 {
                let ck = rd16(c, (cur + D_KEYS).wrapping_add(i << 1));
                wr16(c, out_keys.wrapping_add(i << 1), ck);
            }
            wr(c, out + D_N, n as u32);
        }
        wr(c, out + D_LED, leds);
        wr(c, out + D_MOD, mods);
        let on = rd(c, out + D_N);
        call6(
            c,
            CONVERT_KEY_CODES,
            [kb, mods & 0xff, leds & 0xff, on, out_keys, out_keys],
        )?;
        let on = int(c, out + D_N);
        if on > 0 {
            let last = rd16(c, out_keys.wrapping_add(((on - 1) as u32) << 1));
            wr16(c, p + P_LAST, last);
            if int(c, p + P_DELAY) > 0 && int(c, p + P_RATE) > 0 {
                wr(c, p + P_STATE, 1);
            }
        } else {
            let cn = int(c, cur + D_N);
            call6(
                c,
                CONVERT_KEY_CODES,
                [kb, mods & 0xff, leds & 0xff, cn as u32, cur + D_KEYS, held],
            )?;
            let last = rep_last(c);
            let mut i = 0i32;
            while i < cn && rd16(c, held.wrapping_add((i as u32) << 1)) != last {
                i += 1;
            }
            if i == cn {
                wr(c, p + P_STATE, 0);
                wr(c, out + D_N, 1);
                wr16(c, out_keys, 0);
                wr(c, out + D_LED, leds);
                wr(c, out + D_MOD, mods);
            }
        }
    }
    // The report becomes the previous one: all of the struct, written or not.
    for i in 0..D_SIZE {
        let b = c.bus.read8(cur + i);
        c.bus.write8(PREV + i, b);
    }
    Ok(0)
}

// --- Register adapters (what the override table installs) -------------------------------

/// Finish an adapter: the result in `v0`, back to the caller (`ra` was clobbered by the calls
/// the body made). An unwound call leaves everything as it is.
fn finish(c: &mut Cpu, ra: u64, r: R<i32>) {
    if let Ok(v) = r {
        set_ret(c, v as u32);
        c.g[RA][0] = ra;
        ret(c);
    }
}

fn a_init(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = sce_usb_kb_init(c, arg(c, 0));
    finish(c, ra, r);
}

fn a_end(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = sce_usb_kb_end(c);
    finish(c, ra, r);
}

fn a_get_info(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = sce_usb_kb_get_info(c, arg(c, 0));
    finish(c, ra, r);
}

fn a_read(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = sce_usb_kb_read(c, arg(c, 0), arg(c, 1));
    finish(c, ra, r);
}

fn a_get_location(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = sce_usb_kb_get_location(c, arg(c, 0) as i32, arg(c, 1));
    finish(c, ra, r);
}

fn a_set_led_status(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = sce_usb_kb_set_led_status(c, arg(c, 0) as i32, arg(c, 1));
    finish(c, ra, r);
}

fn a_set_led_mode(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = sce_usb_kb_set_led_mode(c, arg(c, 0) as i32, arg(c, 1));
    finish(c, ra, r);
}

fn a_sync(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = sce_usb_kb_sync(c, arg(c, 0), arg(c, 1));
    finish(c, ra, r);
}

fn a_sync_result(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = libusbkb_sync_result(c).map(|v| v as i32);
    finish(c, ra, r);
}

fn a_clear_rbuf(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = sce_usb_kb_clear_rbuf(c, arg(c, 0));
    finish(c, ra, r);
}

fn a_rpc_end_callback(c: &mut Cpu) {
    rpc_end_callback(c);
    ret(c);
}

/// Finish a leaf adapter (no call clobbered `ra`): the result in `v0`, back to the caller.
fn leaf(c: &mut Cpu, v: i32) {
    set_ret(c, v as u32);
    ret(c);
}

fn a_set_repeat(c: &mut Cpu) {
    let v = sce_usb_kb_set_repeat(c, arg(c, 0) as i32, arg(c, 1) as i32, arg(c, 2) as i32);
    leaf(c, v);
}

fn a_set_code_type(c: &mut Cpu) {
    let v = sce_usb_kb_set_code_type(c, arg(c, 0) as i32, arg(c, 1));
    leaf(c, v);
}

fn a_set_arrangement(c: &mut Cpu) {
    let v = sce_usb_kb_set_arrangement(c, arg(c, 0) as i32, arg(c, 1));
    leaf(c, v);
}

fn a_set_read_mode(c: &mut Cpu) {
    let v = sce_usb_kb_set_read_mode(c, arg(c, 0) as i32, arg(c, 1));
    leaf(c, v);
}

fn a_reset_key_buf(c: &mut Cpu) {
    libusbkb_reset_key_buf(c, arg(c, 0));
    leaf(c, 0);
}

fn a_key_buf_push(c: &mut Cpu) {
    let v = libusbkb_key_buf_push(c, arg(c, 0), arg(c, 1));
    leaf(c, v);
}

fn a_key_buf_pop(c: &mut Cpu) {
    let v = libusbkb_key_buf_pop(c, arg(c, 0), arg(c, 1));
    leaf(c, v);
}

fn a_cnv_keypad_code(c: &mut Cpu) {
    let v = libusbkb_cnv_keypad_code(c, arg(c, 0), arg(c, 1));
    leaf(c, v as i32);
}

fn a_led_callback(c: &mut Cpu) {
    let v = libusbkb_led_callback(c);
    leaf(c, v);
}

fn a_cnv_raw_code(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = sce_usb_kb_cnv_raw_code(c, arg(c, 0) as i32, arg(c, 1), arg(c, 2), arg(c, 3))
        .map(|v| v as i32);
    finish(c, ra, r);
}

fn a_convert_key_codes(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = libusbkb_convert_key_codes(
        c,
        arg(c, 0),
        arg(c, 1),
        arg(c, 2),
        arg(c, 3) as i32,
        arg(c, 4),
        arg(c, 5),
    );
    finish(c, ra, r);
}

fn a_read_callback(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = libusbkb_read_callback(c);
    finish(c, ra, r);
}

/// The replacements of this unit: (address, register adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0040_c028, a_init, "sceUsbKbInit"),
    (0x0040_c220, a_end, "sceUsbKbEnd"),
    (0x0040_c2e8, a_get_info, "sceUsbKbGetInfo"),
    (0x0040_c390, a_read, "sceUsbKbRead"),
    (0x0040_c470, a_get_location, "sceUsbKbGetLocation"),
    (0x0040_c550, a_set_led_status, "sceUsbKbSetLEDStatus"),
    (0x0040_c628, a_set_led_mode, "sceUsbKbSetLEDMode"),
    (0x0040_c810, a_sync, "sceUsbKbSync"),
    (0x0040_c8b0, a_rpc_end_callback, "libusbkb_RpcEndCallback"),
    (0x0040_c8c0, a_sync_result, "libusbkb_SyncResult"),
    (0x0040_d4a0, a_clear_rbuf, "sceUsbKbClearRbuf"),
    (0x0040_c728, a_set_repeat, "sceUsbKbSetRepeat"),
    (0x0040_c770, a_set_code_type, "sceUsbKbSetCodeType"),
    (0x0040_c7c0, a_set_arrangement, "sceUsbKbSetArrangement"),
    (0x0040_c980, a_read_callback, "libusbkb_ReadCallback"),
    (0x0040_d010, a_reset_key_buf, "libusbkb_ResetKeyBuf"),
    (0x0040_d040, a_key_buf_push, "libusbkb_KeyBufPush"),
    (0x0040_d0b0, a_key_buf_pop, "libusbkb_KeyBufPop"),
    (0x0040_d118, a_convert_key_codes, "libusbkb_ConvertKeyCodes"),
    (0x0040_d268, a_cnv_raw_code, "sceUsbKbCnvRawCode"),
    (0x0040_d3c0, a_cnv_keypad_code, "libusbkb_CnvKeypadCode"),
    (0x0040_d430, a_set_read_mode, "sceUsbKbSetReadMode"),
    (0x0040_cf48, a_led_callback, "libusbkb_SetLEDStatusCallback"),
    (0x0040_cf68, a_led_callback, "libusbkb_SetLEDModeCallback"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, Map, hook};
    use crate::difftest::{DATA, elf_image, put_c_str};

    const STATES: u32 = DATA + 0x1000;
    const OUT: u32 = DATA + 0x3000;
    const PACKETS: u32 = DATA + 0x7040;
    /// The kernel-id word the old body stored (`CreateSema`'s id).
    const SKIP: &[std::ops::Range<u32>] = &[SEMA..SEMA + 4];

    /// The old body's kernel calls as the typed side makes them; `RemoveIntcHandler` answers 0
    /// like the real kernel (the typed side takes success for granted).
    fn map(c: &mut Cpu, r: &[u64; 7]) -> Map {
        if fakes::stub_name(r[0] as u32) == Some("RemoveIntcHandler") {
            let rec = [
                hook::REMOVE_HANDLER as u64,
                0,
                r[2] as u32 as u64,
                0,
                0,
                0,
                0,
            ];
            return Map::AsWith(rec, 0);
        }
        fakes::kernel_map(c, r)
    }

    /// A driver in a state the seed picks: down (seed % 4 == 0) or up, 0..=3 keyboards, the
    /// state array with nonzero fields (so a clear shows), the RPC library with free packets
    /// (the server may answer) or an empty pool (`sceSifCallRpc` fails fast, the -2 path).
    fn setup(c: &mut Cpu, seed: u32, pc: u32) {
        elf_image(c);
        let mut r = fakes::machine(c, seed, pc as u64, 0);
        c.pc = pc;
        c.bus
            .write32(SEMA, if seed % 4 == 0 { DOWN } else { 0x1234 });
        c.bus.write32(COUNT, seed / 4 % 4);
        c.bus.write32(BASE, STATES);
        for i in 0..4 {
            for off in [0x10, 0x14, 0x20, 0x2c, 0x30, 0x34] {
                c.bus.write32(STATES + i * STRIDE + off, r.next_u32() | 1);
            }
        }
        c.bus.write32(COUNT + 0x9c, r.next_u32());
        if seed / 16 % 2 == 1 {
            c.bus.write32(0x0045_5180, 1);
            c.bus.write32(0x0052_d680, 0x11);
            c.bus.write32(0x0052_d684, PACKETS);
            c.bus.write32(0x0052_d688, 4);
            for i in 0..0x40 {
                c.bus.write32(PACKETS + i * 4, 0x5a5a_5a5a);
            }
            c.bus.write32(0x0052_bce0, 0x0001_f000);
            c.bus.write32(CLIENT + 0x14, 0x0001_f400);
        } else {
            c.bus.write32(0x0052_d688, 0);
        }
    }

    // Gated fakes of the SIF RPC layer, hooked into the override slots (once per process). The
    // gate word is zero in every other test, which then runs the real bodies.
    const GATE: u32 = DATA + 0x6200;
    const MAGIC: u32 = 0x5553_424b;
    /// `sceSifCallRpc`'s result, `sceSifBindRpc`'s result, `GetInfo`'s result and count, and
    /// what `Sync` stores.
    const CALL_RESULT: u32 = DATA + 0x6204;
    const BIND_RESULT: u32 = DATA + 0x6208;
    const INFO_RESULT: u32 = DATA + 0x620c;
    const INFO_COUNT: u32 = DATA + 0x6210;
    const SYNC_STORE: u32 = DATA + 0x6214;

    fn fake_call_rpc(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fakes::fall_back(
                c,
                fakes::prev_cell(fake_call_rpc),
                ssx3_ee::s15::f_00426d18__generated,
            );
        }
        c.g[V0][0] = sx(c.bus.read32(CALL_RESULT));
        crate::abi::ret(c);
    }

    /// Bound: a zero result and a nonzero server word in the client block.
    fn fake_bind_rpc(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fakes::fall_back(
                c,
                fakes::prev_cell(fake_bind_rpc),
                ssx3_ee::s15::f_00426b48__generated,
            );
        }
        let r = c.bus.read32(BIND_RESULT);
        if r == 0 {
            let client = c.g[A0][0] as u32;
            c.bus.write32(client + 0x24, 0x0001_d2c4);
        }
        c.g[V0][0] = sx(r);
        crate::abi::ret(c);
    }

    fn fake_get_info(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fakes::fall_back(
                c,
                fakes::prev_cell(fake_get_info),
                ssx3_ee::s15::f_0040c2e8__generated,
            );
        }
        let out = c.g[A0][0] as u32;
        let n = c.bus.read32(INFO_COUNT);
        c.bus.write32(out, n);
        c.g[V0][0] = sx(c.bus.read32(INFO_RESULT));
        crate::abi::ret(c);
    }

    fn fake_sync(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fakes::fall_back(
                c,
                fakes::prev_cell(fake_sync),
                ssx3_ee::s15::f_0040c810__generated,
            );
        }
        let out = c.g[A1][0] as u32;
        let v = c.bus.read32(SYNC_STORE);
        c.bus.write32(out, v);
        c.g[V0][0] = 0;
        crate::abi::ret(c);
    }

    fn hook_fakes() {
        fakes::hook(
            std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_00426D18),
            fake_call_rpc,
            fakes::prev_cell(fake_call_rpc),
        );
        fakes::hook(
            std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_00426B48),
            fake_bind_rpc,
            fakes::prev_cell(fake_bind_rpc),
        );
        fakes::hook(
            std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_0040C2E8),
            fake_get_info,
            fakes::prev_cell(fake_get_info),
        );
        fakes::hook(
            std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_0040C810),
            fake_sync,
            fakes::prev_cell(fake_sync),
        );
    }

    /// The command fixtures: `sceSifCallRpc` fails (-1) or succeeds (0) by seed, so both the
    /// failure arm (the printf with the same result on both sides) and the success arm run.
    fn rpc_fake(c: &mut Cpu, seed: u32) {
        hook_fakes();
        c.bus.write32(GATE, MAGIC);
        c.bus
            .write32(CALL_RESULT, if seed / 7 % 2 == 0 { 0xffff_ffff } else { 0 });
    }

    /// A keyboard index argument: valid, equal to the count, large, negative.
    fn idx_of(seed: u32) -> u64 {
        sx([0, 1, 2, 3, 5, 0xffff_ffff][(seed / 32) as usize % 6])
    }

    #[test]
    fn get_info() {
        // Down (-1), RPC failure (-2); the answered arm (0 and the pending words) when the
        // server answers (not reached if the real `sceSifCallRpc` still fails).
        fakes::boundary_mapped(
            ssx3_ee::s15::f_0040c2e8__generated,
            a_get_info,
            96,
            &|c, seed| {
                setup(c, seed, 0x0040_c2e8);
                rpc_fake(c, seed);
                c.g[A0][0] = sx(OUT);
            },
            map,
            SKIP,
        );
    }

    #[test]
    fn read() {
        // Down, bad index (count 0 and the large/negative indexes), RPC failure, answered.
        fakes::boundary_mapped(
            ssx3_ee::s15::f_0040c390__generated,
            a_read,
            192,
            &|c, seed| {
                setup(c, seed, 0x0040_c390);
                rpc_fake(c, seed);
                c.g[A0][0] = idx_of(seed);
                c.g[A1][0] = sx(OUT);
            },
            map,
            SKIP,
        );
    }

    #[test]
    fn get_location() {
        fakes::boundary_mapped(
            ssx3_ee::s15::f_0040c470__generated,
            a_get_location,
            192,
            &|c, seed| {
                setup(c, seed, 0x0040_c470);
                rpc_fake(c, seed);
                c.g[A0][0] = idx_of(seed);
                c.g[A1][0] = sx(OUT);
            },
            map,
            SKIP,
        );
    }

    #[test]
    fn set_led_status() {
        // Also a status above 0xff (only the low byte is sent).
        fakes::boundary_mapped(
            ssx3_ee::s15::f_0040c550__generated,
            a_set_led_status,
            192,
            &|c, seed| {
                setup(c, seed, 0x0040_c550);
                rpc_fake(c, seed);
                c.g[A0][0] = idx_of(seed);
                c.g[A1][0] = sx([0, 1, 0x1ff, 0x1234_5678][seed as usize % 4]);
            },
            map,
            SKIP,
        );
    }

    #[test]
    fn set_led_mode() {
        // Modes 0..=2, 3 and 0xffffffff (-12), with the index cases of the others.
        fakes::boundary_mapped(
            ssx3_ee::s15::f_0040c628__generated,
            a_set_led_mode,
            192,
            &|c, seed| {
                setup(c, seed, 0x0040_c628);
                rpc_fake(c, seed);
                c.g[A0][0] = idx_of(seed);
                c.g[A1][0] = sx([0, 1, 2, 3, 0xffff_ffff][(seed / 3) as usize % 5]);
            },
            map,
            SKIP,
        );
    }

    #[test]
    fn clear_rbuf() {
        fakes::boundary_mapped(
            ssx3_ee::s15::f_0040d4a0__generated,
            a_clear_rbuf,
            192,
            &|c, seed| {
                setup(c, seed, 0x0040_d4a0);
                rpc_fake(c, seed);
                c.g[A0][0] = idx_of(seed);
            },
            map,
            SKIP,
        );
    }

    #[test]
    fn sync_result() {
        // Pending kinds 0..=7: no callback (0, 6, 7) and the callback path (1..=5, a real leaf
        // returning 0).
        fakes::boundary_mapped(
            ssx3_ee::s15::f_0040c8c0__generated,
            a_sync_result,
            64,
            &|c, seed| {
                setup(c, seed, 0x0040_c8c0);
                c.bus.write32(REQ_KIND, seed % 8);
                c.bus.write32(REQ_OUT, OUT);
                for k in 0..8 {
                    c.bus.write32(CB_TABLE + 4 * k, 0x0014_06c0);
                }
            },
            map,
            SKIP,
        );
    }

    #[test]
    fn sync() {
        // Down, mode 0, mode 1 (busy or not, as the real `sceSifCheckStatRpc` answers), other
        // modes (-11).
        fakes::boundary_mapped(
            ssx3_ee::s15::f_0040c810__generated,
            a_sync,
            192,
            &|c, seed| {
                setup(c, seed, 0x0040_c810);
                c.bus.write32(REQ_KIND, seed / 3 % 7);
                c.bus.write32(CB_TABLE + 4, 0x0014_06c0);
                c.bus.write32(CB_TABLE + 8, 0x0014_06c0);
                c.g[A0][0] = sx([0, 1, 2, 0xffff_ffff][(seed / 5) as usize % 4]);
                c.g[A1][0] = sx(OUT);
            },
            map,
            SKIP,
        );
    }

    #[test]
    fn rpc_end_callback() {
        fakes::boundary_mapped(
            ssx3_ee::s15::f_0040c8b0__generated,
            a_rpc_end_callback,
            8,
            &|c, seed| setup(c, seed, 0x0040_c8b0),
            map,
            SKIP,
        );
    }

    #[test]
    fn end() {
        // Interrupts on (EIntr runs) or off, the driver up or down; the handler removed and the
        // cause masked in every run. The remove-failed branch cannot happen (the kernel always
        // answers 0).
        fakes::boundary_mapped(
            ssx3_ee::s15::f_0040c220__generated,
            a_end,
            64,
            &|c, seed| {
                setup(c, seed, 0x0040_c220);
                if seed % 2 == 0 {
                    c.cop0[12] |= 0x1_0000;
                } else {
                    c.cop0[12] &= !0x1_0000;
                }
            },
            map,
            SKIP,
        );
    }

    #[test]
    fn init() {
        // Gated fakes of bind, GetInfo and Sync: the bind-failure exit, a GetInfo failure, a
        // Sync error, the count arms (<=0, 1..=127, >=128) and, on a good count, the state
        // reset, add_handler and irq_enable. The add_handler failure arm is not reachable.
        fakes::boundary_mapped(
            ssx3_ee::s15::f_0040c028__generated,
            a_init,
            140,
            &|c, seed| {
                setup(c, seed, 0x0040_c028);
                hook_fakes();
                c.bus.write32(GATE, MAGIC);
                // Bind fails (-1) on every third seed, else binds; GetInfo fails on some; the
                // keyboard count is -1, 0, 1, 5, 127, 128 or 200; Sync stores 0 or an error.
                c.bus
                    .write32(BIND_RESULT, if seed % 3 == 0 { 0xffff_ffff } else { 0 });
                c.bus
                    .write32(INFO_RESULT, if seed / 3 % 5 == 0 { 0xffff_ffff } else { 0 });
                c.bus.write32(
                    INFO_COUNT,
                    [0xffff_ffff, 0, 1, 5, 127, 128, 200][(seed / 7) as usize % 7],
                );
                c.bus
                    .write32(SYNC_STORE, if seed / 11 % 5 == 0 { 1 } else { 0 });
                c.g[A0][0] = sx(OUT);
            },
            map,
            &[SEMA..SEMA + 4, COUNT + 0x90..COUNT + 0xa0],
        );
    }

    // --- The key code and keyboard state functions ------------------------------------------

    /// The result in `v0` goes to RAM, so the oracle compares it.
    const RES: u32 = DATA + 0x6300;
    fn keep(c: &mut Cpu) {
        let v = c.g[V0][0] as u32;
        c.bus.write32(RES, v);
    }

    /// An old/typed pair of wrappers that keep the result.
    macro_rules! pair {
        ($old:ident, $new:ident, $gen:path, $typed:ident) => {
            fn $old(c: &mut Cpu) {
                $gen(c);
                keep(c);
            }
            fn $new(c: &mut Cpu) {
                $typed(c);
                keep(c);
            }
        };
    }

    pair!(
        o_set_repeat,
        n_set_repeat,
        ssx3_ee::s15::f_0040c728__generated,
        a_set_repeat
    );
    pair!(
        o_set_code_type,
        n_set_code_type,
        ssx3_ee::s15::f_0040c770__generated,
        a_set_code_type
    );
    pair!(
        o_set_arrangement,
        n_set_arrangement,
        ssx3_ee::s15::f_0040c7c0__generated,
        a_set_arrangement
    );
    pair!(
        o_set_read_mode,
        n_set_read_mode,
        ssx3_ee::s15::f_0040d430__generated,
        a_set_read_mode
    );
    pair!(
        o_reset,
        n_reset,
        ssx3_ee::s15::f_0040d010__generated,
        a_reset_key_buf
    );
    pair!(
        o_push,
        n_push,
        ssx3_ee::s15::f_0040d040__generated,
        a_key_buf_push
    );
    pair!(
        o_pop,
        n_pop,
        ssx3_ee::s15::f_0040d0b0__generated,
        a_key_buf_pop
    );
    pair!(
        o_keypad,
        n_keypad,
        ssx3_ee::s15::f_0040d3c0__generated,
        a_cnv_keypad_code
    );
    pair!(
        o_raw,
        n_raw,
        ssx3_ee::s15::f_0040d268__generated,
        a_cnv_raw_code
    );
    pair!(
        o_convert,
        n_convert,
        ssx3_ee::s15::f_0040d118__generated,
        a_convert_key_codes
    );
    pair!(
        o_led_status,
        n_led_status,
        ssx3_ee::s15::f_0040cf48__generated,
        a_led_callback
    );
    pair!(
        o_led_mode,
        n_led_mode,
        ssx3_ee::s15::f_0040cf68__generated,
        a_led_callback
    );
    pair!(
        o_read_cb,
        n_read_cb,
        ssx3_ee::s15::f_0040c980__generated,
        a_read_callback
    );

    /// A value from `t`, chosen by the seed and a salt (the picks of one seed are independent).
    fn pick<T: Copy>(seed: u32, salt: u32, t: &[T]) -> T {
        let h = (seed ^ salt.wrapping_mul(0x9e37_79b9)).wrapping_mul(0x85eb_ca6b);
        let h = (h ^ (h >> 15)).wrapping_mul(0xc2b2_ae35);
        t[(h >> 8) as usize % t.len()]
    }

    const RECV_BUF: u32 = SEND2;

    /// Conversion tables with every kind of entry: letters (upper case when shifted), keypad keys
    /// (0x4000), keys without a character (0x8000), and seven keys that differ by the layout.
    fn conversion_tables(c: &mut Cpu) {
        for (layout, table) in (0..).zip(CNV_TABLES) {
            for raw in 0..0x100u32 {
                let (plain, shifted) = match raw {
                    0x04..=0x1d => (0x61 + raw - 4, 0x41 + raw - 4),
                    0x1e..=0x27 => (0x30 + raw - 0x1e, 0x21 + raw - 0x1e),
                    0x28..=0x2e => (0x23 + layout, 0x2a + layout),
                    0x53..=0x63 => (0x4000, 0x4000),
                    _ => (0x8000, 0x8000),
                };
                c.bus.write16(table + 2 * raw, plain as u16);
                c.bus.write16(table + 0x200 + 2 * raw, shifted as u16);
            }
        }
        put_c_str(c, MSG_BAD_ARRANGEMENT, "arrangement?\n");
    }

    /// `setup`, then the keyboard state with small random values in every field the functions
    /// of this group read: code type 0..=3, arrangement 0..=3 (3 is invalid: the message
    /// path), read mode 0/1, repeat state 0..=3, count/delay/rate in -1..=3, a ring of random
    /// keys, write/read positions 0..=5 and a count of -1..=5 (so full, empty and out-of-range
    /// rings occur); the previous report and the receive buffer (count byte 0xff, 0, or 1..=6,
    /// first code 1 sometimes, modifiers that match the previous report or not, keys that
    /// overlap the previous ones); the pending request's keyboard and output buffer.
    fn rich(c: &mut Cpu, seed: u32, pc: u32) {
        setup(c, seed, pc);
        conversion_tables(c);
        let mut s = seed.wrapping_mul(0x9e37_79b9) | 1;
        let mut rnd = move |m: u32| {
            s ^= s << 13;
            s ^= s >> 17;
            s ^= s << 5;
            s % m
        };
        c.bus.write32(COUNT, rnd(5));
        for i in 0..4 {
            let p = STATES + i * STRIDE;
            c.bus.write32(p, rnd(2));
            c.bus.write32(p + P_CODE_TYPE, rnd(4));
            c.bus.write32(p + P_ARRANGEMENT, rnd(4));
            c.bus.write32(p + P_READ_MODE, rnd(2));
            c.bus.write32(p + P_STATE, rnd(4));
            c.bus.write32(p + P_COUNT, rnd(5).wrapping_sub(1));
            c.bus.write32(p + P_DELAY, rnd(5).wrapping_sub(1));
            c.bus.write32(p + P_RATE, rnd(5).wrapping_sub(1));
            c.bus.write16(p + P_LAST, rnd(8) as u16);
            for k in 0..4 {
                c.bus.write16(p + P_RING + 2 * k, rnd(0x40) as u16);
            }
            c.bus.write32(p + P_WR, rnd(6));
            c.bus.write32(p + P_RD, rnd(6));
            c.bus.write32(p + P_N, rnd(7).wrapping_sub(1));
        }
        c.bus.write32(PREV + D_LED, rnd(4));
        c.bus
            .write32(PREV + D_MOD, [0, 2, 0x22, 1][rnd(4) as usize]);
        c.bus.write32(PREV + D_N, rnd(5).wrapping_sub(1));
        for k in 0..8 {
            c.bus.write16(
                PREV + D_KEYS + 2 * k,
                [0, 4, 5, 6, 7, 0x20][rnd(6) as usize],
            );
        }
        c.bus.write8(RECV_BUF, rnd(256) as u8);
        c.bus.write8(
            RECV_BUF + 1,
            [0xff, 0, 1, 2, 3, 4, 6, 3, 2][rnd(9) as usize],
        );
        c.bus
            .write8(RECV_BUF + 2, [0, 2, 0x22, 1, 0x20][rnd(5) as usize]);
        c.bus.write8(RECV_BUF + 3, 0);
        for k in 0..8 {
            let v = if k == 0 && rnd(6) == 0 {
                1
            } else {
                [0, 4, 5, 6, 7, 0x20, 0x59][rnd(7) as usize]
            };
            c.bus.write8(RECV_BUF + 4 + k, v);
        }
        c.bus.write32(REQ_KB, rnd(4));
        c.bus.write32(REQ_OUT, OUT);
        for k in 0..0x30 {
            c.bus.write32(OUT + 4 * k, 0x7777_0000 + k);
        }
        // Source and destination of the code conversion.
        for k in 0..8 {
            let v = [0, 4, 5, 0x1d, 0x29, 0x59, 0x80, 0x100, 0x1_0004][rnd(9) as usize];
            c.bus.write16(DATA + 0x4000 + 2 * k, v as u16);
            c.bus.write16(DATA + 0x5000 + 2 * k, 0x5a5a);
        }
    }

    #[test]
    fn set_repeat() {
        // Negative delay (-11), negative rate (-12), set; indexes in and out of range.
        fakes::boundary_mapped(
            o_set_repeat,
            n_set_repeat,
            200,
            &|c, seed| {
                rich(c, seed, 0x0040_c728);
                let idx = pick(seed, 1, &[0, 1, 2, 3, 5, 0xffff_ffff]);
                c.g[A0][0] = sx(idx);
                c.g[A1][0] = sx(pick(seed, 2, &[0, 1, 30, 0xffff_ffff, 0x8000_0000]));
                c.g[A2][0] = sx(pick(seed, 3, &[0, 2, 7, 0xffff_ffff]));
            },
            map,
            SKIP,
        );
    }

    #[test]
    fn set_code_type() {
        // Bad index (-11, signed), bad type (-12, unsigned), set.
        fakes::boundary_mapped(
            o_set_code_type,
            n_set_code_type,
            200,
            &|c, seed| {
                rich(c, seed, 0x0040_c770);
                c.g[A0][0] = sx(pick(seed, 1, &[0, 1, 2, 3, 5, 0xffff_ffff]));
                c.g[A1][0] = sx(pick(seed, 2, &[0, 1, 2, 0xffff_ffff]));
            },
            map,
            SKIP,
        );
    }

    #[test]
    fn set_arrangement() {
        fakes::boundary_mapped(
            o_set_arrangement,
            n_set_arrangement,
            200,
            &|c, seed| {
                rich(c, seed, 0x0040_c7c0);
                c.g[A0][0] = sx(pick(seed, 1, &[0, 1, 2, 3, 5, 0xffff_ffff]));
                c.g[A1][0] = sx(pick(seed, 2, &[0, 1, 2, 3, 0xffff_ffff]));
            },
            map,
            SKIP,
        );
    }

    #[test]
    fn set_read_mode() {
        // Bad index, bad mode, the mode unchanged (no clearing) and changed (clearing).
        fakes::boundary_mapped(
            o_set_read_mode,
            n_set_read_mode,
            200,
            &|c, seed| {
                rich(c, seed, 0x0040_d430);
                c.g[A0][0] = sx(pick(seed, 1, &[0, 1, 2, 3, 5, 0xffff_ffff]));
                c.g[A1][0] = sx(pick(seed, 2, &[0, 1, 1, 0, 2, 0xffff_ffff]));
            },
            map,
            SKIP,
        );
    }

    #[test]
    fn reset_key_buf() {
        fakes::boundary_mapped(
            o_reset,
            n_reset,
            64,
            &|c, seed| {
                rich(c, seed, 0x0040_d010);
                c.g[A0][0] = sx(pick(seed, 1, &[0, 1, 2, 3]));
            },
            map,
            SKIP,
        );
    }

    #[test]
    fn key_buf_push() {
        // Full (count >= 4, also out of range), room with the write position wrapping or not.
        fakes::boundary_mapped(
            o_push,
            n_push,
            300,
            &|c, seed| {
                rich(c, seed, 0x0040_d040);
                c.g[A0][0] = sx(pick(seed, 1, &[0, 1, 2, 3]));
                c.g[A1][0] = sx(pick(seed, 2, &[0, 1, 0x1234, 0x1_ffff, 0xffff_ffff]));
            },
            map,
            SKIP,
        );
    }

    #[test]
    fn key_buf_pop() {
        // Empty (count <= 0), a key with the read position wrapping or not.
        fakes::boundary_mapped(
            o_pop,
            n_pop,
            300,
            &|c, seed| {
                rich(c, seed, 0x0040_d0b0);
                c.g[A0][0] = sx(pick(seed, 1, &[0, 1, 2, 3]));
                c.g[A1][0] = sx(OUT + 0x20);
            },
            map,
            SKIP,
        );
    }

    #[test]
    fn cnv_keypad_code() {
        // Both rows; codes from the table (entry 0, a later entry, the last) and codes that
        // are not in it (the byte comes back).
        fakes::boundary_mapped(
            o_keypad,
            n_keypad,
            300,
            &|c, seed| {
                rich(c, seed, 0x0040_d3c0);
                let mode = pick(seed, 1, &[0, 1, 2, 3, 0xffff_fffe, 0xffff_ffff]);
                let row = KEYPAD_TABLE + (mode & 1) * KEYPAD_ROW;
                let from_table = pick(seed, 2, &[0u32, 1, 5, 10, 20, 21]);
                let raw = if seed % 3 == 0 {
                    pick(seed, 3, &[0x1_0000u32, 0x55, 0xff, 0x100, 0x7b])
                } else {
                    c.bus.read8(row + from_table * 4) as u32 | pick(seed, 4, &[0, 0x300])
                };
                c.g[A0][0] = sx(mode);
                c.g[A1][0] = sx(raw);
            },
            map,
            SKIP,
        );
    }

    #[test]
    fn cnv_raw_code() {
        // Arrangements 0..=2 and the message arm (3, negative); raw 0, from 0x100, table
        // codes (plain, keypad 0x4000, 0x8000, letters); shift and caps in every combination.
        fakes::boundary_mapped(
            o_raw,
            n_raw,
            1200,
            &|c, seed| {
                rich(c, seed, 0x0040_d268);
                c.g[A0][0] = sx(pick(seed, 1, &[0, 1, 2, 0, 1, 2, 3, 0xffff_ffff]));
                c.g[A1][0] = sx(pick(seed, 2, &[0, 2, 0x20, 0x22, 0x13, 1]));
                c.g[A2][0] = sx(pick(seed, 3, &[0, 1, 2, 3, 0x1_0002, 6]));
                let raw = if seed % 2 == 0 {
                    pick(seed, 4, &[0u32, 0x100, 0x1_0004, 0xffff, 0x2_0000])
                } else {
                    (pick(
                        seed,
                        5,
                        &[
                            0u32, 1, 4, 5, 0x1d, 0x1e, 0x28, 0x2c, 0x53, 0x59, 0x62, 0x63, 0x87,
                        ],
                    )
                    .wrapping_add(seed / 3 % 7))
                        & 0xff
                };
                c.g[A3][0] = sx(raw);
            },
            map,
            SKIP,
        );
    }

    #[test]
    fn convert_key_codes() {
        // Code types 0 (copy), 1 (through CnvRawCode, arrangements 0..=3), 2/3 (nothing); counts
        // -1..=6; sources with a zero code at the start, in the middle or none; in place.
        fakes::boundary_mapped(
            o_convert,
            n_convert,
            1200,
            &|c, seed| {
                rich(c, seed, 0x0040_d118);
                c.g[A0][0] = sx(pick(seed, 1, &[0, 1, 2, 3]));
                c.g[A1][0] = sx(pick(seed, 2, &[0, 2, 0x22, 0x1ff]));
                c.g[A2][0] = sx(pick(seed, 3, &[0, 2, 3, 0x102]));
                c.g[A3][0] = sx(pick(seed, 4, &[0xffff_ffff, 0, 1, 3, 6, 8]));
                let src = DATA + 0x4000;
                c.g[T0][0] = sx(src);
                c.g[T1][0] = sx(if seed % 4 == 0 { src } else { DATA + 0x5000 });
            },
            map,
            SKIP,
        );
    }

    #[test]
    fn led_callbacks() {
        // The reply echoes the keyboard number (0) or not (-1); both entry points.
        fn fixture(c: &mut Cpu, seed: u32, pc: u32) {
            rich(c, seed, pc);
            let a = pick(seed, 1, &[0u8, 1, 2]);
            let b = pick(seed, 2, &[0u8, 1, 2]);
            c.bus.write8(SEND + 1, a);
            c.bus.write8(RECV_BUF + 1, b);
        }
        fakes::boundary_mapped(
            o_led_status,
            n_led_status,
            64,
            &|c, seed| fixture(c, seed, 0x0040_cf48),
            map,
            SKIP,
        );
        fakes::boundary_mapped(
            o_led_mode,
            n_led_mode,
            64,
            &|c, seed| fixture(c, seed, 0x0040_cf68),
            map,
            SKIP,
        );
    }

    #[test]
    fn read_callback() {
        // No report (0xff, -1); raw mode (with and without keys); repeat state 1 (before and at
        // the delay, delay and rate below and above 2) and 2; an empty report (a queued key or
        // none); roll-over (first code 1); a first zero code or changed modifiers; new keys
        // against an empty and a filled previous report; no new keys (the held keys are
        // looked up); repeat start (delay and rate set) or not. Code types 0..=3 and
        // arrangements 0..=3 reach the real conversion (and its message arm).
        fakes::boundary_mapped(
            o_read_cb,
            n_read_cb,
            3000,
            &|c, seed| rich(c, seed, 0x0040_c980),
            map,
            SKIP,
        );
    }
}
