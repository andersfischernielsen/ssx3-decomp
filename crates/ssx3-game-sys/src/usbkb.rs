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
use crate::call::{call_ptr, gcall, Unwound, JOB_RA};
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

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

/// The replacements of this unit: (address, register adapter, name).
///
/// `libusbkb_ReadCallback` (0x40c980) is not here: it makes no kernel call (it only decodes the
/// HID report through `KeyBufPush/Pop/ResetKeyBuf` and `ConvertKeyCodes`), so its old body
/// stays installed.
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
];

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, hook, Map};
    use crate::difftest::{elf_image, DATA};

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
}
