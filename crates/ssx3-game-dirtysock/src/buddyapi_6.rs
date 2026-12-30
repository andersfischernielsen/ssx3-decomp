//! `buddyapi_6` (dirtysock): the USB keyboard wrapper's IOP module, request and polling
//! functions, the keyboard/keypad query helpers and the key translation helpers.
//!
//! The wrapper's state stays in guest RAM at `0x0052_5f80` and layout (other areas are still
//! register-level); its fields are accessed through the named offsets below. Calls to every
//! other function stay `gcall`s/`gcall_full`s by address, including same-unit functions, so the
//! call logs match the old bodies'.
//!
//! The discarded out-record of `sceSifStopModule` (`a3`), the discarded result words given to
//! `sceUsbKbSync` (`a1`) and the module paths given to `sceSifLoadModule` (`a0`) are lent
//! (`scratch::lend`) to one call each and are never read back nor passed on.
//!
//! Floats: none. Not reproduced on purpose: cycle charges, stack frames and saved registers
//! (apart from the buffers lent to the driver calls), stale argument registers for
//! callees that do not read them, and event back-edge delivery in native code (the structured
//! loop checks remain). Kernel services: none (the USB/SIF driver calls remain guest calls by
//! address).

use crate::abi::{arg64, set_ret};
use crate::buddyapi::guest_text;
use crate::call::{Unwound, gcall};
use crate::events::{deliver_event_here, event_due};
use crate::tags::write_text;
use crate::tagsunk_2::call_wide;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_base::scratch::lend;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const SCE_SIF_LOAD_MODULE: u32 = 0x0042_ba68;
const SCE_SIF_STOP_MODULE: u32 = 0x0042_b438;
const SCE_SIF_UNLOAD_MODULE: u32 = 0x0042_b640;
const SCE_USB_KB_INIT: u32 = 0x0040_c028;
const SCE_USB_KB_END: u32 = 0x0040_c220;
const SCE_USB_KB_GET_INFO: u32 = 0x0040_c2e8;
const SCE_USB_KB_READ: u32 = 0x0040_c390;
const SCE_USB_KB_SET_LED_STATUS: u32 = 0x0040_c550;
const SCE_USB_KB_SET_LED_MODE: u32 = 0x0040_c628;
const SCE_USB_KB_SET_REPEAT: u32 = 0x0040_c728;
const SCE_USB_KB_SET_CODE_TYPE: u32 = 0x0040_c770;
const SCE_USB_KB_SYNC: u32 = 0x0040_c810;
const SCE_USB_KB_CNV_RAW_CODE: u32 = 0x0040_d268;
const SCE_USB_KB_CLEAR_RBUF: u32 = 0x0040_d4a0;

const USB_KB_LOAD_MODULES: u32 = 0x003f_5da8;
const USB_KB_UNLOAD_MODULE: u32 = 0x003f_5e90;
const USB_KB_REQUEST_INFO: u32 = 0x003f_5f08;
const USB_KB_SYNC_INFO: u32 = 0x003f_5f88;
const USB_KB_FIND_NEXT_READY: u32 = 0x003f_6040;
const USB_KB_REQUEST_READ: u32 = 0x003f_60b8;
const USB_KB_UPDATE: u32 = 0x003f_63f0;
const USB_KB_GET_MAX_KEYBOARDS: u32 = 0x003f_6348;
const USB_KB_IS_CONNECTED: u32 = 0x003f_6520;
const USB_KB_GET_KEYPAD_ENTRY: u32 = 0x003f_65a0;

/// `UsbKb_Init`'s default callbacks (game addresses).
const USB_KB_DEFAULT_CONNECT_CB: u32 = 0x003f_6358;
const USB_KB_NULL_CALLBACK: u32 = 0x003f_61c8;

// --- Guest state and offsets. ------------------------------------------------------------------

/// The keyboard wrapper's state block (`lui 0x52; addiu 0x5f80`).
const USB_KB_STATE: u32 = 0x0052_5f80;

/// Module id of `USBD.IRX` and `USBKB.IRX`.
const USB_KB_USBD_ID: u32 = 0x0;
const USB_KB_USBKB_ID: u32 = 0x4;
/// `sceUsbKbGetInfo`'s buffer and the per-keyboard connection status inside it.
const USB_KB_INFO: u32 = 0x8;
const USB_KB_CONNECTED: u32 = 0x10;
/// Keyboards the driver serves (`sceUsbKbInit` writes it; at most 8).
const USB_KB_MAX: u32 = 0x90;
/// Connection status last reported to the connect callback.
const USB_KB_SEEN: u32 = 0x94;
/// The pending request (`USB_KB_REQ_*`).
const USB_KB_REQUEST: u32 = 0x9c;
/// A request is in flight.
const USB_KB_BUSY: u32 = 0xa0;
/// Keyboard of the last read.
const USB_KB_READ_PORT: u32 = 0xa4;
/// The caller's keyboard data array (`USB_KB_DATA_SIZE` bytes per keyboard).
const USB_KB_DATA: u32 = 0xa8;
const USB_KB_PREV_LED: u32 = 0xac;
const USB_KB_PREV_MKEY: u32 = 0xb0;
const USB_KB_POLL_COUNT: u32 = 0xb4;
const USB_KB_POLL_PERIOD: u32 = 0xb8;
const USB_KB_CONNECT_CB: u32 = 0xbc;
const USB_KB_HOLD_CB: u32 = 0xc0;

// Pending requests.
const USB_KB_REQ_INFO: u64 = 1;
const USB_KB_REQ_READ: u64 = 2;
const USB_KB_REQ_HELD: u64 = 3;

/// The info poll period `UsbKb_Init` sets (frames) and the keyboard cap.
const USB_KB_POLL_FRAMES: u64 = 0x3c;
const USB_KB_MAX_KEYBOARDS: u64 = 8;

// One keyboard's data (`sceUsbKbRead`'s buffer).
const USB_KB_DATA_SIZE: u32 = 0x8c;
const USB_KB_DATA_LED: u32 = 0x0;
const USB_KB_DATA_MKEY: u32 = 0x4;
const USB_KB_DATA_LEN: u32 = 0x8;
const USB_KB_DATA_KEYS: u32 = 0xc;
const USB_KB_DATA_FRESH: u32 = 0x88;

// LED and modifier bits.
const USB_KB_LED_NUM_LOCK: u64 = 0x1;
const USB_KB_LED_CAPS_LOCK: u64 = 0x2;
const USB_KB_LED_SCROLL_LOCK: u64 = 0x4;

const USB_KB_MKEY_LCTRL: u64 = 0x01;
const USB_KB_MKEY_LSHIFT: u64 = 0x02;
const USB_KB_MKEY_LALT: u64 = 0x04;
const USB_KB_MKEY_LWIN: u64 = 0x08;
const USB_KB_MKEY_RCTRL: u64 = 0x10;
const USB_KB_MKEY_RSHIFT: u64 = 0x20;
const USB_KB_MKEY_RALT: u64 = 0x40;
const USB_KB_MKEY_RWIN: u64 = 0x80;

// Virtual-key codes.
const USB_KB_VK_SHIFT: u64 = 0x10;
const USB_KB_VK_CONTROL: u64 = 0x11;
const USB_KB_VK_MENU: u64 = 0x12;
const USB_KB_VK_CAPITAL: u64 = 0x14;
const USB_KB_VK_LWIN: u64 = 0x5b;
const USB_KB_VK_RWIN: u64 = 0x5c;
const USB_KB_VK_NUMLOCK: u64 = 0x90;
const USB_KB_VK_SCROLL: u64 = 0x91;
const USB_KB_VK_LSHIFT: u64 = 0xa0;
const USB_KB_VK_RSHIFT: u64 = 0xa1;
const USB_KB_VK_LCONTROL: u64 = 0xa2;
const USB_KB_VK_RCONTROL: u64 = 0xa3;
const USB_KB_VK_LMENU: u64 = 0xa4;
const USB_KB_VK_RMENU: u64 = 0xa5;

// USB key usages.
const USB_KB_USAGE_KEYPAD: u32 = 0x54;
const USB_KB_KEYPAD_KEYS: u64 = 0x10;
const USB_KB_USAGE_KEYPAD_1: u32 = 0x59;
const USB_KB_KEYPAD_DIGITS: u64 = 0xb;
const USB_KB_USAGE_ALT_A: u32 = 0x2e;
const USB_KB_USAGE_ALT_A_KEYS: u64 = 8;
const USB_KB_USAGE_ALT_B: u32 = 0x87;
const USB_KB_USAGE_ALT_B_KEYS: u64 = 5;

// Game key tables (pairs `{usage, key code}`, read at +1).
const USB_KB_KEY_TABLE: u32 = 0x0045_1350;
const USB_KB_KEY_TABLE_ALT_A: u32 = 0x0045_13dc;
const USB_KB_KEY_TABLE_ALT_B: u32 = 0x0045_133a;
const USB_KB_KEY_TABLE_NUMPAD: u32 = 0x0045_1420;
const USB_KB_KEYPAD_CHARS: u32 = 0x0045_1458;
const USB_KB_KEY_PAIR_GP: u32 = 0x2a20;

// Module file names.
const USB_KB_USBD_IRX: u32 = 0x0049_7038;
const USB_KB_USBKB_IRX: u32 = 0x0049_7048;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// Call `f` with all eight 64-bit argument registers and return its whole 64-bit `v0`.
fn gcall_full(c: &mut Cpu, f: u32, a: [u64; 8]) -> R<u64> {
    Ok(icall(c, f, &Args::whole(&a))?.v0)
}

/// `sceUsbKbSync(mode, &result)`: the result word is lent for the call and discarded.
fn kb_sync(c: &mut Cpu, mode: u64) -> R<u64> {
    lend(c, 0x10, |c, result| {
        gcall_full(
            c,
            SCE_USB_KB_SYNC,
            [mode, sx(result) as u64, 0, 0, 0, 0, 0, 0],
        )
    })
}

// --- Modules. ----------------------------------------------------------------------------------

/// `int UsbKb_LoadModules(const char *dir, const char *kb_args)` (0x003f_5da8): load the USB and
/// keyboard drivers from `dir`, whose number each goes into the state; -1 when one does not load.
pub fn usb_kb_load_modules(c: &mut Cpu, dir: u64, kb_args: u64) -> R<u32> {
    /// The path buffer `sceSifLoadModule` reads (the longest path and its NUL).
    const PATH: u32 = 0x100;
    if dir == 0 {
        c.sw(USB_KB_STATE + USB_KB_USBD_ID, u64::MAX);
        c.sw(USB_KB_STATE + USB_KB_USBKB_ID, u64::MAX);
        return Ok(0);
    }
    if kb_args == 0 {
        return Ok(u32::MAX);
    }
    let usbd = lend(c, PATH, |c, path| {
        lend_module_path(c, path, dir as u32, USB_KB_USBD_IRX);
        call_wide(c, SCE_SIF_LOAD_MODULE, [sx(path), 0, 0])
    })?;
    c.sw(USB_KB_STATE + USB_KB_USBD_ID, usbd);
    if (usbd as i64) < 0 {
        return Ok(u32::MAX);
    }
    let size = guest_text(c, kb_args as u32).len() as u64 + 1;
    let usbkb = lend(c, PATH, |c, path| {
        lend_module_path(c, path, dir as u32, USB_KB_USBKB_IRX);
        call_wide(c, SCE_SIF_LOAD_MODULE, [sx(path), size, kb_args])
    })?;
    c.sw(USB_KB_STATE + USB_KB_USBKB_ID, usbkb);
    Ok(if (usbkb as i64) < 0 { u32::MAX } else { 0 })
}

/// Write the path of the file named at `name` in the directory `dir`. The original has no limit; a
/// longer path is cut where its buffer ends.
fn lend_module_path(c: &mut Cpu, at: u32, dir: u32, name: u32) {
    const MAX_PATH: usize = 0xff;
    let mut path = guest_text(c, dir);
    path.extend(guest_text(c, name));
    path.truncate(MAX_PATH);
    write_text(c, at, &path);
}

/// `int UsbKb_UnloadModule(int id, int err)` (0x003f_5e90): stop and unload the IOP module
/// `id` (nothing for a negative id); returns 0 or `err` when either failed.
pub fn usb_kb_unload_module(c: &mut Cpu, id: u64, err: u64) -> R<u64> {
    if (id as i64) < 0 {
        return Ok(0);
    }
    // The module's discarded result word.
    let stop = lend(c, 0x10, |c, out| {
        gcall_full(
            c,
            SCE_SIF_STOP_MODULE,
            [id, 0, 0, sx(out) as u64, 0, 0, 0, 0],
        )
    })?;
    let mut result: u64 = 0;
    if !((-1i64) < (stop as i64)) {
        result = err;
    }
    let unload = gcall_full(c, SCE_SIF_UNLOAD_MODULE, [id, 0, 0, 0, 0, 0, 0, 0])?;
    if !((-1i64) < (unload as i64)) {
        result = err;
    }
    Ok(result)
}

// --- Requests to the driver. -------------------------------------------------------------------

/// `void UsbKb_RequestInfo(void)` (0x003f_5f08): remember each keyboard's status as reported,
/// then request new ones; when the request went out mark it pending (request 1, busy).
pub fn usb_kb_request_info(c: &mut Cpu) -> R<u64> {
    let max = c.lw(USB_KB_STATE + USB_KB_MAX) as i64;
    let mut count: u32 = 0;
    if max > 0 {
        let mut i: u32 = 0;
        loop {
            let status = c.lbu(USB_KB_STATE + USB_KB_CONNECTED + i);
            count = count.wrapping_add(1);
            c.sb(USB_KB_STATE + USB_KB_SEEN + i, status);
            let max_now = c.lw(USB_KB_STATE + USB_KB_MAX) as i64;
            let more = (sx(count) as i64) < max_now;
            i = i.wrapping_add(1);
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, 0x003f_5f30);
            }
        }
    }
    let info = USB_KB_STATE + USB_KB_INFO;
    let res = gcall_full(
        c,
        SCE_USB_KB_GET_INFO,
        [sx(info) as u64, sx(count), 0, 0, 0, 0, 0, 0],
    )?;
    if res != 0 {
        return Ok(res);
    }
    c.sb(USB_KB_STATE + USB_KB_BUSY, 1);
    c.sw(USB_KB_STATE + USB_KB_REQUEST, 1);
    Ok(1)
}

/// `int UsbKb_SyncInfo(void)` (0x003f_5f88): poll the info request; while not done return what
/// the sync said; once done call the connect callback for every changed keyboard, clear the
/// request and return 0.
pub fn usb_kb_sync_info(c: &mut Cpu) -> R<u64> {
    let res = kb_sync(c, 1)?;
    if res != 0 {
        return Ok(res);
    }
    let max = c.lw(USB_KB_STATE + USB_KB_MAX) as i64;
    if (res as i64) < max {
        let mut i: u32 = 0;
        let mut off: u32 = 0;
        loop {
            let seen = c.lbu(USB_KB_STATE + USB_KB_SEEN + off) as u32;
            let status = c.lbu(USB_KB_STATE + USB_KB_CONNECTED + off) as u32;
            if seen != status {
                let cb = rd32(c, USB_KB_STATE + USB_KB_CONNECT_CB);
                gcall(c, cb, [i, status])?;
            }
            let max_now = c.lw(USB_KB_STATE + USB_KB_MAX) as i64;
            i = i.wrapping_add(1);
            let more = (sx(i) as i64) < max_now;
            off = off.wrapping_add(1);
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, 0x003f_5fe0);
            }
        }
    }
    c.sw(USB_KB_STATE + USB_KB_REQUEST, 0);
    c.sb(USB_KB_STATE + USB_KB_BUSY, 0);
    Ok(res)
}

/// `int UsbKb_FindNextReady(int first)` (0x003f_6040): first keyboard from `first` on (wrapping
/// past the last) that is connected and whose last data was taken; -1 when none is.
pub fn usb_kb_find_next_ready(c: &mut Cpu, first: u64) -> R<u64> {
    let max = c.lw(USB_KB_STATE + USB_KB_MAX) as i64;
    if max <= 0 {
        return Ok(u64::MAX);
    }
    let mut index = first;
    let mut count: u32 = 0;
    loop {
        if !((index as i64) < max) {
            index = 0;
        }
        let connected = c.lbu(USB_KB_STATE + USB_KB_CONNECTED + index as u32);
        if connected != 0 {
            let offset = (index as u32).wrapping_mul(USB_KB_DATA_SIZE);
            let data = rd32(c, USB_KB_STATE + USB_KB_DATA);
            let fresh = c.lbu(data.wrapping_add(offset).wrapping_add(USB_KB_DATA_FRESH));
            count = count.wrapping_add(1);
            if fresh == 0 {
                return Ok(index);
            }
        } else {
            count = count.wrapping_add(1);
        }
        let more = (sx(count) as i64) < max;
        index = sx((index as u32).wrapping_add(1));
        if !more {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, 0x003f_6068);
        }
    }
    Ok(u64::MAX)
}

/// `void UsbKb_RequestRead(void)` (0x003f_60b8): pick the next ready keyboard, remember it and
/// its LED/modifier words, then ask the driver for its data; when the request went out mark it
/// pending (request 2, busy).
pub fn usb_kb_request_read(c: &mut Cpu) -> R<u64> {
    let port = rd32(c, USB_KB_STATE + USB_KB_READ_PORT);
    let next = sx(port.wrapping_add(1));
    let idx = gcall_full(c, USB_KB_FIND_NEXT_READY, [next, 0, 0, 0, 0, 0, 0, 0])?;
    if idx == u64::MAX {
        return Ok(USB_KB_DATA_SIZE as u64);
    }
    let offset = (idx as u32).wrapping_mul(USB_KB_DATA_SIZE);
    let data_ptr = rd32(c, USB_KB_STATE + USB_KB_DATA);
    let data_addr = sx(data_ptr.wrapping_add(offset));
    wr32(c, USB_KB_STATE + USB_KB_READ_PORT, idx as u32);
    let led = c.lw(data_addr as u32);
    c.sw(USB_KB_STATE + USB_KB_PREV_LED, led);
    let mkey = c.lw((data_addr as u32).wrapping_add(USB_KB_DATA_MKEY));
    c.sw(USB_KB_STATE + USB_KB_PREV_MKEY, mkey);
    let res = gcall_full(c, SCE_USB_KB_READ, [idx, data_addr, led, 0, 0, 0, 0, 0])?;
    if res != 0 {
        return Ok(res);
    }
    c.sb(USB_KB_STATE + USB_KB_BUSY, 1);
    c.sw(USB_KB_STATE + USB_KB_REQUEST, 2);
    Ok(1)
}

/// `int UsbKb_SyncRead(void)` (0x003f_6138): wait for the read request; when that fails return
/// its result, else mark the read keyboard's data fresh when it brought keys or its modifier
/// or LED word changed, clear the request and return 0.
pub fn usb_kb_sync_read(c: &mut Cpu) -> R<u64> {
    let res = kb_sync(c, 0)?;
    if res != 0 {
        return Ok(res);
    }
    let port = rd32(c, USB_KB_STATE + USB_KB_READ_PORT);
    let data_ptr = rd32(c, USB_KB_STATE + USB_KB_DATA);
    let offset = port.wrapping_mul(USB_KB_DATA_SIZE);
    let data_addr = sx(data_ptr.wrapping_add(offset));
    let len = c.lw((data_addr as u32).wrapping_add(USB_KB_DATA_LEN)) as i64;
    let mut fresh = len > 0;
    if !fresh {
        let mkey = c.lw((data_addr as u32).wrapping_add(USB_KB_DATA_MKEY));
        let prev_mkey = c.lw(USB_KB_STATE + USB_KB_PREV_MKEY);
        fresh = mkey != prev_mkey;
        if !fresh {
            let prev_led = c.lw(USB_KB_STATE + USB_KB_PREV_LED);
            let led = c.lw((data_addr as u32).wrapping_add(USB_KB_DATA_LED));
            fresh = led != prev_led;
        }
    }
    if fresh {
        c.sb((data_addr as u32).wrapping_add(USB_KB_DATA_FRESH), 1);
    }
    c.sw(USB_KB_STATE + USB_KB_REQUEST, 0);
    c.sb(USB_KB_STATE + USB_KB_BUSY, 0);
    Ok(res)
}

// --- Start-up and shut-down. -------------------------------------------------------------------

/// `int UsbKb_Init(const char *dir, const char *kb_args, KbData *data,
/// void (*connect_cb)(int, int), int (*hold_cb)(int))` (0x003f_61d0): load the modules, start
/// the driver, clear per-keyboard bytes, install data/callbacks, set the poll period and wait
/// for the first info request.
pub fn usb_kb_init(
    c: &mut Cpu,
    dir: u64,
    kb_args: u64,
    data: u64,
    connect_cb: u64,
    hold_cb: u64,
) -> R<u32> {
    let loaded = gcall_full(
        c,
        USB_KB_LOAD_MODULES,
        [dir, kb_args, data, connect_cb, hold_cb, 0, 0, 0],
    )?;
    if (loaded as i64) < 0 {
        return Ok(u32::MAX);
    }
    let max_at = USB_KB_STATE + USB_KB_MAX;
    let started = gcall_full(
        c,
        SCE_USB_KB_INIT,
        [
            sx(max_at) as u64,
            kb_args,
            data,
            connect_cb,
            hold_cb,
            0,
            0,
            0,
        ],
    )?;
    if started == u64::MAX {
        return Ok(u32::MAX);
    }
    let max_loaded = c.lw(USB_KB_STATE + USB_KB_MAX) as i64;
    if !(max_loaded < USB_KB_MAX_KEYBOARDS as i64 + 1) {
        wr32(c, USB_KB_STATE + USB_KB_MAX, USB_KB_MAX_KEYBOARDS as u32);
    }
    let max_now = c.lw(USB_KB_STATE + USB_KB_MAX) as i64;
    c.sw(USB_KB_STATE + USB_KB_DATA, data);
    if max_now > 0 {
        let mut count: u32 = 0;
        let mut seen_at = USB_KB_STATE + USB_KB_SEEN;
        let mut fresh_at = (data as u32).wrapping_add(USB_KB_DATA_FRESH);
        loop {
            c.sb(seen_at.wrapping_sub(USB_KB_SEEN - USB_KB_CONNECTED), 0);
            count = count.wrapping_add(1);
            c.sb(seen_at, 0);
            c.sb(fresh_at, 0);
            seen_at = seen_at.wrapping_add(1);
            let max_loop = c.lw(USB_KB_STATE + USB_KB_MAX) as i64;
            let more = (sx(count) as i64) < max_loop;
            fresh_at = fresh_at.wrapping_add(USB_KB_DATA_SIZE);
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, 0x003f_6258);
            }
        }
    }
    wr32(
        c,
        USB_KB_STATE + USB_KB_POLL_COUNT,
        USB_KB_POLL_FRAMES as u32,
    );
    wr32(c, USB_KB_STATE + USB_KB_READ_PORT, 0);
    wr32(
        c,
        USB_KB_STATE + USB_KB_POLL_PERIOD,
        USB_KB_POLL_FRAMES as u32,
    );
    c.sb(USB_KB_STATE + USB_KB_BUSY, 0);
    let cb = if connect_cb != 0 {
        connect_cb
    } else {
        sx(USB_KB_DEFAULT_CONNECT_CB)
    };
    c.sw(USB_KB_STATE + USB_KB_CONNECT_CB, cb);
    let hold = if hold_cb != 0 {
        hold_cb
    } else {
        sx(USB_KB_NULL_CALLBACK)
    };
    c.sw(USB_KB_STATE + USB_KB_HOLD_CB, hold);
    call_usb_kb_request_info(c)?;
    loop {
        let res = gcall_full(c, USB_KB_SYNC_INFO, [0; 8])?;
        if res != 0 {
            if event_due(c) {
                deliver_event_here(c, 0x003f_62c8);
            }
            continue;
        }
        break;
    }
    Ok(0)
}

/// `int UsbKb_Shutdown(void)` (0x003f_62f8): stop the driver and unload `USBKB.IRX` then
/// `USBD.IRX`; returns the two unload results or-ed.
pub fn usb_kb_shutdown(c: &mut Cpu) -> R<u64> {
    gcall_full(c, SCE_USB_KB_END, [0; 8])?;
    let usbkb = c.lw(USB_KB_STATE + USB_KB_USBKB_ID);
    let r1 = gcall_full(c, USB_KB_UNLOAD_MODULE, [usbkb, 1, 0, 0, 0, 0, 0, 0])?;
    let usbd = c.lw(USB_KB_STATE + USB_KB_USBD_ID);
    let r2 = gcall_full(c, USB_KB_UNLOAD_MODULE, [usbd, 2, 0, 0, 0, 0, 0, 0])?;
    Ok(r1 | r2)
}

/// `int UsbKb_GetMaxKeyboards(void)` (0x003f_6348): how many keyboards the driver serves.
pub fn usb_kb_get_max_keyboards(c: &mut Cpu) -> R<u32> {
    Ok(rd32(c, USB_KB_STATE + USB_KB_MAX))
}

/// `void UsbKb_DefaultConnectCb(int keyboard, int status)` (0x003f_6358): the default connect
/// callback; returns `None` (leaving `v0` untouched) when disconnected.
pub fn usb_kb_default_connect_cb(c: &mut Cpu, keyboard: u64, status: u64) -> R<Option<u64>> {
    if status == 0 {
        return Ok(None);
    }
    let r1 = gcall_full(
        c,
        SCE_USB_KB_SET_LED_STATUS,
        [keyboard, 1, 0, 0, 0, 0, 0, 0],
    )?;
    if r1 == 0 {
        kb_sync(c, 0)?;
    }
    let r2 = gcall_full(c, SCE_USB_KB_SET_LED_MODE, [keyboard, 1, 0, 0, 0, 0, 0, 0])?;
    if r2 == 0 {
        kb_sync(c, 0)?;
    }
    gcall_full(c, SCE_USB_KB_CLEAR_RBUF, [keyboard, 0, 0, 0, 0, 0, 0, 0])?;
    gcall_full(c, SCE_USB_KB_SET_REPEAT, [keyboard, 0x1e, 2, 0, 0, 0, 0, 0])?;
    let last = gcall_full(c, SCE_USB_KB_SET_CODE_TYPE, [keyboard, 0, 0, 0, 0, 0, 0, 0])?;
    Ok(Some(last))
}

// --- Polling. ----------------------------------------------------------------------------------

/// `void UsbKb_Update(void)` (0x003f_63f0): finish the pending request, else let the hold
/// callback hold the library, else count the frame and request info or the next read.
pub fn usb_kb_update(c: &mut Cpu) -> R<u64> {
    let request = c.lw(USB_KB_STATE + USB_KB_REQUEST);
    let mut v: u64;
    if request == USB_KB_REQ_INFO {
        call_usb_kb_sync_info(c)?;
        v = c.lw(USB_KB_STATE + USB_KB_REQUEST);
    } else if request == 0 {
        v = c.lw(USB_KB_STATE + USB_KB_REQUEST);
    } else if request == USB_KB_REQ_READ {
        call_usb_kb_sync_read(c)?;
        v = c.lw(USB_KB_STATE + USB_KB_REQUEST);
    } else if request == USB_KB_REQ_HELD {
        let hold = rd32(c, USB_KB_STATE + USB_KB_HOLD_CB);
        let r = gcall_full(c, hold, [1, 0, 0, 0, 0, 0, 0, 0])?;
        if r != 0 {
            c.sw(USB_KB_STATE + USB_KB_REQUEST, 0);
        }
        v = c.lw(USB_KB_STATE + USB_KB_REQUEST);
    } else {
        v = c.lw(USB_KB_STATE + USB_KB_REQUEST);
    }
    if v != 0 {
        return Ok(v);
    }
    let hold = rd32(c, USB_KB_STATE + USB_KB_HOLD_CB);
    let held = gcall_full(c, hold, [0, 0, 0, 0, 0, 0, 0, 0])?;
    if held != 0 {
        c.sw(USB_KB_STATE + USB_KB_REQUEST, 3);
    }
    v = c.lw(USB_KB_STATE + USB_KB_REQUEST);
    if v != 0 {
        return Ok(v);
    }
    let count = c.lw(USB_KB_STATE + USB_KB_POLL_COUNT);
    let period = c.lw(USB_KB_STATE + USB_KB_POLL_PERIOD) as i64;
    let new_count = sx((count as u32).wrapping_add(1));
    wr32(c, USB_KB_STATE + USB_KB_POLL_COUNT, new_count as u32);
    if period < new_count as i64 {
        wr32(c, USB_KB_STATE + USB_KB_POLL_COUNT, 0);
        gcall_full(c, USB_KB_REQUEST_INFO, [0; 8])
    } else {
        gcall_full(c, USB_KB_REQUEST_READ, [0; 8])
    }
}

/// `KbData *UsbKb_GetData(int keyboard)` (0x003f_64e0): the keyboard's data entry when fresh
/// (fresh byte 1, which this clears), else null.
pub fn usb_kb_get_data(c: &mut Cpu, keyboard: u32) -> R<u32> {
    let offset = keyboard.wrapping_mul(USB_KB_DATA_SIZE);
    let data_ptr = rd32(c, USB_KB_STATE + USB_KB_DATA);
    let addr = data_ptr.wrapping_add(offset);
    let fresh_at = addr.wrapping_add(USB_KB_DATA_FRESH);
    if c.lbu(fresh_at) == 1 {
        c.sb(fresh_at, 0);
        let ptr = rd32(c, USB_KB_STATE + USB_KB_DATA);
        Ok(ptr.wrapping_add(offset))
    } else {
        Ok(0)
    }
}

/// `bool UsbKb_IsConnected(int keyboard)` (0x003f_6520): whether the status byte is non-zero.
pub fn usb_kb_is_connected(c: &mut Cpu, keyboard: u32) -> R<u32> {
    let at = USB_KB_STATE
        .wrapping_add(keyboard)
        .wrapping_add(USB_KB_CONNECTED);
    Ok((c.lbu(at) != 0) as u32)
}

/// `bool UsbKb_AnyConnected(void)` (0x003f_6538): poll, then whether any served keyboard is
/// connected (structured loop; the adapter hands mid-function resumes to the old body).
pub fn usb_kb_any_connected(c: &mut Cpu) -> R<u32> {
    gcall_full(c, USB_KB_UPDATE, [0; 8])?;
    let mut i: u32 = 0;
    loop {
        let max = gcall_full(c, USB_KB_GET_MAX_KEYBOARDS, [0; 8])?;
        if !((sx(i) as i64) < (max as i64)) {
            return Ok(0);
        }
        if event_due(c) {
            deliver_event_here(c, 0x003f_6560);
        }
        let connected = gcall_full(c, USB_KB_IS_CONNECTED, [sx(i), 0, 0, 0, 0, 0, 0, 0])?;
        i = i.wrapping_add(1);
        if connected == 1 {
            return Ok(1);
        }
    }
}

// --- Keys. -------------------------------------------------------------------------------------

/// `const u8 *UsbKb_GetKeypadEntry(int usage)` (0x003f_65a0): the `{usage, key code}` pair for
/// the alternate layout or the common table.
pub fn usb_kb_get_keypad_entry(_c: &mut Cpu, usage: u32) -> R<u32> {
    let base = if sx(usage.wrapping_sub(USB_KB_USAGE_ALT_A)) < USB_KB_USAGE_ALT_A_KEYS {
        USB_KB_KEY_TABLE_ALT_A
    } else if sx(usage.wrapping_sub(USB_KB_USAGE_ALT_B)) < USB_KB_USAGE_ALT_B_KEYS {
        USB_KB_KEY_TABLE_ALT_B
    } else {
        USB_KB_KEY_TABLE
    };
    Ok(sx((usage.wrapping_shl(1)).wrapping_add(base)) as u32)
}

/// `void UsbKb_LookupKeyChar(u8 *out, const KbData *data, int layout, int usage)`
/// (0x003f_65f8): the key code of `usage` into `*out`.
pub fn usb_kb_lookup_key_char(c: &mut Cpu, out: u32, data: u32, layout: u64, usage: u32) -> R<u32> {
    let byte = key_char(c, data, layout, usage)?;
    c.sb(out, byte as u64);
    Ok(byte)
}

/// The character that [`usb_kb_lookup_key_char`] stores.
fn key_char(c: &mut Cpu, data: u32, layout: u64, usage: u32) -> R<u32> {
    let led = c.lw(data);
    let num_lock = (led & USB_KB_LED_NUM_LOCK) != 0;
    let mut addr: Option<u32> = None;
    if num_lock {
        let diff = usage.wrapping_sub(USB_KB_USAGE_KEYPAD_1);
        if sx(diff) < USB_KB_KEYPAD_DIGITS {
            addr = Some(USB_KB_KEY_TABLE_NUMPAD.wrapping_add(diff.wrapping_shl(1)));
        }
    }
    let table = if let Some(a) = addr {
        a
    } else if layout != 0 {
        let r = gcall_full(
            c,
            USB_KB_GET_KEYPAD_ENTRY,
            [
                sx(usage) as u64,
                sx(data) as u64,
                layout,
                sx(usage) as u64,
                0,
                0,
                0,
                0,
            ],
        )?;
        r as u32
    } else {
        USB_KB_KEY_TABLE.wrapping_add(usage.wrapping_shl(1))
    };
    let byte = c.lbu(table.wrapping_add(1)) as u32;
    Ok(byte)
}

/// `void UsbKb_ConvertRawCode(u8 *out, const KbData *data, int arrangement, int usage)`
/// (0x003f_6670): the character of `usage` into `out[1]`.
pub fn usb_kb_convert_raw_code(
    c: &mut Cpu,
    out: u32,
    data: u32,
    arrangement: u32,
    usage: u64,
) -> R<u64> {
    let keypad = sx((usage as u32).wrapping_sub(USB_KB_USAGE_KEYPAD)) < USB_KB_KEYPAD_KEYS;
    if keypad {
        let operator = usage < USB_KB_USAGE_KEYPAD_1 as u64;
        let lit = if operator {
            true
        } else {
            (c.lw(data) & USB_KB_LED_NUM_LOCK) != 0
        };
        if lit {
            let offset = (usage as u32).wrapping_sub(USB_KB_USAGE_KEYPAD);
            let addr = sx(USB_KB_KEYPAD_CHARS.wrapping_add(offset));
            let byte = c.lbu(addr as u32);
            c.sb(out.wrapping_add(1), byte);
            Ok(addr)
        } else {
            c.sb(out.wrapping_add(1), 0);
            Ok(0x0045_0000)
        }
    } else {
        let led = c.lw(data);
        let mkey = c.lw(data.wrapping_add(USB_KB_DATA_MKEY));
        let usage16 = usage & 0xffff;
        let res = gcall_full(
            c,
            SCE_USB_KB_CNV_RAW_CODE,
            [sx(arrangement), mkey, led, usage16, 0, 0, 0, 0],
        )?;
        let ok = (res as i64) < 0x100;
        c.sb(out.wrapping_add(1), if ok { res as u64 } else { 0 });
        Ok(ok as u64)
    }
}

/// `bool UsbKb_CheckModifierKey(u32 mkey, u32 key, u32 *down)` (0x003f_6700).
pub fn usb_kb_check_modifier_key(c: &mut Cpu, mkey: u64, key: u64, down: u32) -> R<u64> {
    let held = modifier_key(mkey, key);
    if let Some(held) = held {
        c.sw(down, held);
    }
    Ok(held.is_some() as u64)
}

/// The bits of `mkey` for `key`, if it is such a key.
fn modifier_key(mkey: u64, key: u64) -> Option<u64> {
    let bits = match key {
        USB_KB_VK_LSHIFT => USB_KB_MKEY_LSHIFT,
        USB_KB_VK_MENU => USB_KB_MKEY_LALT,
        USB_KB_VK_SHIFT => USB_KB_MKEY_LSHIFT,
        USB_KB_VK_CONTROL => USB_KB_MKEY_LCTRL | USB_KB_MKEY_RCTRL,
        USB_KB_VK_LWIN => USB_KB_MKEY_LWIN,
        USB_KB_VK_RWIN => USB_KB_MKEY_RWIN,
        USB_KB_VK_RCONTROL => USB_KB_MKEY_RCTRL,
        USB_KB_VK_RSHIFT => USB_KB_MKEY_RSHIFT,
        USB_KB_VK_LCONTROL => USB_KB_MKEY_LCTRL,
        USB_KB_VK_LMENU => USB_KB_MKEY_LALT,
        USB_KB_VK_RMENU => USB_KB_MKEY_RALT,
        _ => return None,
    };
    Some(mkey & bits)
}

/// `bool UsbKb_CheckLedKey(u32 led, u32 key, u32 *down)` (0x003f_67e0).
pub fn usb_kb_check_led_key(c: &mut Cpu, led: u64, key: u64, down: u32) -> R<u64> {
    let held = led_key(led, key);
    if let Some(held) = held {
        c.sw(down, held);
    }
    Ok(held.is_some() as u64)
}

/// The bits of `led` for `key`, if it is such a key.
fn led_key(led: u64, key: u64) -> Option<u64> {
    let bits = match key {
        USB_KB_VK_NUMLOCK => USB_KB_LED_NUM_LOCK,
        USB_KB_VK_CAPITAL => USB_KB_LED_CAPS_LOCK,
        USB_KB_VK_SCROLL => USB_KB_LED_SCROLL_LOCK,
        _ => return None,
    };
    Some(led & bits)
}

/// `bool UsbKb_IsKeyDown(const KbData *data, int layout, int index, u32 key)` (0x003f_6838):
/// whether `key` is held: by its bit for a modifier or a lock, else as the key number `index` of
/// the data.
pub fn usb_kb_is_key_down(c: &mut Cpu, data: u32, layout: u64, index: u32, key: u64) -> R<u64> {
    let modifiers = c.lw(data.wrapping_add(USB_KB_DATA_MKEY));
    if let Some(held) = modifier_key(modifiers, key) {
        return Ok(held);
    }
    let locks = c.lw(data.wrapping_add(USB_KB_DATA_LED));
    if let Some(held) = led_key(locks, key) {
        return Ok(held);
    }
    let usage = data.wrapping_add(index.wrapping_shl(1));
    let usage = c.lhu(usage.wrapping_add(USB_KB_DATA_KEYS)) as u32;
    let char = key_char(c, data, layout, usage)?;
    Ok((char as u64 == key) as u64)
}

/// `const u8 *UsbKb_TranslateKey(const KbData *data, int arrangement, int index)`
/// (0x003f_68f0): key code `index` of `data` as `{key code, character}` in the static pair
/// (`gp+0x2a20`), which it returns.
pub fn usb_kb_translate_key(c: &mut Cpu, data: u32, arrangement: u32, index: u32) -> R<u32> {
    let at = data
        .wrapping_add(index.wrapping_shl(1))
        .wrapping_add(USB_KB_DATA_KEYS);
    let keycode = c.lhu(at) as u32;
    let pair = (c.g[GP][0] as u32).wrapping_add(USB_KB_KEY_PAIR_GP);
    call_usb_kb_lookup_key_char(c, pair, data, arrangement, keycode)?;
    call_usb_kb_convert_raw_code(c, pair, data, arrangement, keycode)?;
    Ok(pair)
}

// --- Adapters. ---------------------------------------------------------------------------------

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

fn done_opt_u64(c: &mut Cpu, ra: u64, r: R<Option<u64>>) {
    if let Ok(v) = r {
        if let Some(x) = v {
            c.g[V0][0] = x;
        }
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_usb_kb_load_modules(c: &mut Cpu) {
    adapt(c, e_usb_kb_load_modules)
}

fn e_usb_kb_load_modules(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(usb_kb_load_modules(c, a.d(0), a.d(1))?))
}

fn a_usb_kb_unload_module(c: &mut Cpu) {
    adapt(c, e_usb_kb_unload_module)
}

fn e_usb_kb_unload_module(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(usb_kb_unload_module(c, a.d(0), a.d(1))?))
}

fn a_usb_kb_request_info(c: &mut Cpu) {
    adapt(c, e_usb_kb_request_info)
}

fn e_usb_kb_request_info(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::raw(usb_kb_request_info(c)?))
}

fn a_usb_kb_sync_info(c: &mut Cpu) {
    adapt(c, e_usb_kb_sync_info)
}

fn e_usb_kb_sync_info(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::raw(usb_kb_sync_info(c)?))
}

fn a_usb_kb_find_next_ready(c: &mut Cpu) {
    adapt(c, e_usb_kb_find_next_ready)
}

fn e_usb_kb_find_next_ready(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(usb_kb_find_next_ready(c, a.d(0))?))
}

fn a_usb_kb_request_read(c: &mut Cpu) {
    adapt(c, e_usb_kb_request_read)
}

fn e_usb_kb_request_read(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::raw(usb_kb_request_read(c)?))
}

fn a_usb_kb_sync_read(c: &mut Cpu) {
    adapt(c, e_usb_kb_sync_read)
}

fn e_usb_kb_sync_read(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::raw(usb_kb_sync_read(c)?))
}

fn a_usb_kb_init(c: &mut Cpu) {
    adapt(c, e_usb_kb_init)
}

fn e_usb_kb_init(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(usb_kb_init(
        c,
        a.d(0),
        a.d(1),
        a.d(2),
        a.d(3),
        a.d(4),
    )?))
}

fn a_usb_kb_shutdown(c: &mut Cpu) {
    adapt(c, e_usb_kb_shutdown)
}

fn e_usb_kb_shutdown(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::raw(usb_kb_shutdown(c)?))
}

fn a_usb_kb_get_max_keyboards(c: &mut Cpu) {
    adapt(c, e_usb_kb_get_max_keyboards)
}

fn e_usb_kb_get_max_keyboards(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(usb_kb_get_max_keyboards(c)?))
}

fn a_usb_kb_default_connect_cb(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = usb_kb_default_connect_cb(c, arg64(c, 0), arg64(c, 1));
    done_opt_u64(c, ra, r);
}

fn a_usb_kb_update(c: &mut Cpu) {
    adapt(c, e_usb_kb_update)
}

fn e_usb_kb_update(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::raw(usb_kb_update(c)?))
}

fn a_usb_kb_get_data(c: &mut Cpu) {
    adapt(c, e_usb_kb_get_data)
}

fn e_usb_kb_get_data(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(usb_kb_get_data(c, a.w(0))?))
}

fn a_usb_kb_is_connected(c: &mut Cpu) {
    adapt(c, e_usb_kb_is_connected)
}

fn e_usb_kb_is_connected(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(usb_kb_is_connected(c, a.w(0))?))
}

fn a_usb_kb_any_connected(c: &mut Cpu) {
    if c.pc != 0x003f_6538 {
        let pc = c.pc;
        c.jump_out(pc, 0x003f_6538, 0x003f_65a0);
        return;
    }
    let ra = c.g[RA][0];
    let r = usb_kb_any_connected(c);
    done_u32(c, ra, r);
}

fn a_usb_kb_get_keypad_entry(c: &mut Cpu) {
    adapt(c, e_usb_kb_get_keypad_entry)
}

fn e_usb_kb_get_keypad_entry(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(usb_kb_get_keypad_entry(c, a.w(0))?))
}

fn a_usb_kb_lookup_key_char(c: &mut Cpu) {
    adapt(c, e_usb_kb_lookup_key_char)
}

fn e_usb_kb_lookup_key_char(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(usb_kb_lookup_key_char(
        c,
        a.w(0),
        a.w(1),
        a.d(2),
        a.w(3),
    )?))
}

fn a_usb_kb_convert_raw_code(c: &mut Cpu) {
    adapt(c, e_usb_kb_convert_raw_code)
}

fn e_usb_kb_convert_raw_code(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(usb_kb_convert_raw_code(
        c,
        a.w(0),
        a.w(1),
        a.w(2),
        a.d(3),
    )?))
}

fn a_usb_kb_check_modifier_key(c: &mut Cpu) {
    adapt(c, e_usb_kb_check_modifier_key)
}

fn e_usb_kb_check_modifier_key(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(usb_kb_check_modifier_key(
        c,
        a.d(0),
        a.d(1),
        a.w(2),
    )?))
}

fn a_usb_kb_check_led_key(c: &mut Cpu) {
    adapt(c, e_usb_kb_check_led_key)
}

fn e_usb_kb_check_led_key(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(usb_kb_check_led_key(c, a.d(0), a.d(1), a.w(2))?))
}

fn a_usb_kb_is_key_down(c: &mut Cpu) {
    adapt(c, e_usb_kb_is_key_down)
}

fn e_usb_kb_is_key_down(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(usb_kb_is_key_down(
        c,
        a.w(0),
        a.d(1),
        a.w(2),
        a.d(3),
    )?))
}

fn a_usb_kb_translate_key(c: &mut Cpu) {
    adapt(c, e_usb_kb_translate_key)
}

fn e_usb_kb_translate_key(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::word(usb_kb_translate_key(c, a.w(0), a.w(1), a.w(2))?))
}

/// The replacements of this unit: (address, adapter, name).
/// UsbKb_RequestInfo called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_usb_kb_request_info(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003f5f08;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_usb_kb_request_info)
    {
        return ssx3_game_base::call::gcall(c, AT, []);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [0, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = usb_kb_request_info(c);
        done_u64(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// UsbKb_SyncInfo called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_usb_kb_sync_info(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003f5f88;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_usb_kb_sync_info)
    {
        return ssx3_game_base::call::gcall(c, AT, []);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [0, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = usb_kb_sync_info(c);
        done_u64(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// UsbKb_SyncRead called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_usb_kb_sync_read(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003f6138;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_usb_kb_sync_read)
    {
        return ssx3_game_base::call::gcall(c, AT, []);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [0, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = usb_kb_sync_read(c);
        done_u64(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// UsbKb_Shutdown called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_usb_kb_shutdown(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003f62f8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_usb_kb_shutdown)
    {
        return ssx3_game_base::call::gcall(c, AT, []);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [0, 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = usb_kb_shutdown(c);
        done_u64(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// UsbKb_LookupKeyChar called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_usb_kb_lookup_key_char(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003f65f8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_usb_kb_lookup_key_char)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            x0 as u64,
            x1 as u64,
            ssx3_ee_rt::cpu::sx(x2),
            x3 as u64,
            0,
            0,
            0,
            0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = usb_kb_lookup_key_char(c, x0, x1, ssx3_ee_rt::cpu::sx(x2), x3);
        done_u32(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// UsbKb_ConvertRawCode called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_usb_kb_convert_raw_code(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003f6670;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_usb_kb_convert_raw_code)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            x0 as u64,
            x1 as u64,
            x2 as u64,
            ssx3_ee_rt::cpu::sx(x3),
            0,
            0,
            0,
            0,
        ],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = usb_kb_convert_raw_code(c, x0, x1, x2, ssx3_ee_rt::cpu::sx(x3));
        done_u64(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x003f_5da8, a_usb_kb_load_modules, "UsbKb_LoadModules"),
    (0x003f_5e90, a_usb_kb_unload_module, "UsbKb_UnloadModule"),
    (0x003f_5f08, a_usb_kb_request_info, "UsbKb_RequestInfo"),
    (0x003f_5f88, a_usb_kb_sync_info, "UsbKb_SyncInfo"),
    (0x003f_6040, a_usb_kb_find_next_ready, "UsbKb_FindNextReady"),
    (0x003f_60b8, a_usb_kb_request_read, "UsbKb_RequestRead"),
    (0x003f_6138, a_usb_kb_sync_read, "UsbKb_SyncRead"),
    (0x003f_61d0, a_usb_kb_init, "UsbKb_Init"),
    (0x003f_62f8, a_usb_kb_shutdown, "UsbKb_Shutdown"),
    (
        0x003f_6348,
        a_usb_kb_get_max_keyboards,
        "UsbKb_GetMaxKeyboards",
    ),
    (
        0x003f_6358,
        a_usb_kb_default_connect_cb,
        "UsbKb_DefaultConnectCb",
    ),
    (0x003f_63f0, a_usb_kb_update, "UsbKb_Update"),
    (0x003f_64e0, a_usb_kb_get_data, "UsbKb_GetData"),
    (0x003f_6520, a_usb_kb_is_connected, "UsbKb_IsConnected"),
    (0x003f_6538, a_usb_kb_any_connected, "UsbKb_AnyConnected"),
    (
        0x003f_65a0,
        a_usb_kb_get_keypad_entry,
        "UsbKb_GetKeypadEntry",
    ),
    (0x003f_65f8, a_usb_kb_lookup_key_char, "UsbKb_LookupKeyChar"),
    (
        0x003f_6670,
        a_usb_kb_convert_raw_code,
        "UsbKb_ConvertRawCode",
    ),
    (
        0x003f_6700,
        a_usb_kb_check_modifier_key,
        "UsbKb_CheckModifierKey",
    ),
    (0x003f_67e0, a_usb_kb_check_led_key, "UsbKb_CheckLedKey"),
    (0x003f_6838, a_usb_kb_is_key_down, "UsbKb_IsKeyDown"),
    (0x003f_68f0, a_usb_kb_translate_key, "UsbKb_TranslateKey"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, Rng, fill};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, V0};
    use ssx3_ee_rt::cpu::sx;

    const GATE: u32 = DATA + 0x2750;
    const MAGIC: u32 = 0x5e21_0006;
    const FIX: u32 = DATA + 0x1_0000;
    const RESULT: u32 = FIX;
    const CFG: u32 = FIX + 0x100;
    const STR_DIR: u32 = FIX + 0x1000;
    const STR_ARGS: u32 = FIX + 0x1100;
    const KB_DATA: u32 = FIX + 0x2000;
    const MISC: u32 = FIX + 0x3000;

    // Fake script words (offsets into CFG).
    const CFG_STRLEN: u32 = 0x000;
    const CFG_SIF_CTR: u32 = 0x008;
    const CFG_SIF_SCRIPT: u32 = 0x010;
    const CFG_STOP: u32 = 0x030;
    const CFG_SIF_UNLOAD: u32 = 0x038;
    const CFG_INIT: u32 = 0x040;
    const CFG_GET_INFO: u32 = 0x048;
    const CFG_READ: u32 = 0x050;
    const CFG_LED_STATUS: u32 = 0x058;
    const CFG_LED_MODE: u32 = 0x060;
    const CFG_SYNC: u32 = 0x068;
    const CFG_CNV: u32 = 0x070;
    const CFG_CODE_TYPE: u32 = 0x078;
    const CFG_FIND: u32 = 0x080;
    const CFG_LOAD: u32 = 0x088;
    const CFG_REQINFO: u32 = 0x090;
    const CFG_SYNCINFO_CTR: u32 = 0x098;
    const CFG_SYNCINFO_SCRIPT: u32 = 0x0a0;
    const CFG_SYNCREAD: u32 = 0x0c0;
    const CFG_REQREAD: u32 = 0x0c8;
    const CFG_ISCONN_MASK: u32 = 0x0d0;
    const CFG_MAX: u32 = 0x0d8;
    const CFG_LOOKUP_CHAR: u32 = 0x0e0;
    const CFG_RAW_CHAR: u32 = 0x0e4;
    const CFG_HANDLED_MOD: u32 = 0x0e8;
    const CFG_DOWN_MOD: u32 = 0x0f0;
    const CFG_HANDLED_LED: u32 = 0x0f8;
    const CFG_DOWN_LED: u32 = 0x100;
    const CFG_HOLD_CTR: u32 = 0x108;
    const CFG_HOLD_SCRIPT: u32 = 0x110;
    const CFG_UNLOAD_CTR: u32 = 0x130;
    const CFG_UNLOAD_SCRIPT: u32 = 0x138;

    fn answer(c: &mut Cpu, v: u64) {
        c.g[V0][0] = v;
        c.pc = c.g[RA][0] as u32;
    }

    fn cfg64(c: &mut Cpu, off: u32) -> u64 {
        c.bus.read64(CFG + off)
    }

    fn script64(c: &mut Cpu, ctr: u32, script: u32) -> u64 {
        let n = c.bus.read32(CFG + ctr);
        c.bus.write32(CFG + ctr, n.wrapping_add(1));
        let idx = n.min(3);
        c.bus.read64(CFG + script + 8 * idx)
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident |$c:ident| $body:expr;)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c);
                    }
                    $body
                }
            )*

            fn arm(c: &mut Cpu) {
                static ONCE: std::sync::Once = std::sync::Once::new();
                ONCE.call_once(|| {
                    $(
                        hook(
                            ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)),
                            $name);
                    )*
                });
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_strcpy s15 OVERRIDE_004166F4 f_004166f4__generated |c| {
            let a0 = c.g[A0][0];
            answer(c, a0)
        };
        fake_strcat s15 OVERRIDE_004162D0 f_004162d0__generated |c| {
            let a0 = c.g[A0][0];
            answer(c, a0)
        };
        fake_strlen s15 OVERRIDE_00416810 f_00416810__generated |c| {
            let v = cfg64(c, CFG_STRLEN);
            answer(c, v)
        };
        fake_sif_load s15 OVERRIDE_0042BA68 f_0042ba68__generated |c| {
            let v = script64(c, CFG_SIF_CTR, CFG_SIF_SCRIPT);
            answer(c, v)
        };
        fake_sif_stop s15 OVERRIDE_0042B438 f_0042b438__generated |c| {
            let v = cfg64(c, CFG_STOP);
            answer(c, v)
        };
        fake_sif_unload s15 OVERRIDE_0042B640 f_0042b640__generated |c| {
            let v = cfg64(c, CFG_SIF_UNLOAD);
            answer(c, v)
        };
        fake_usb_init s15 OVERRIDE_0040C028 f_0040c028__generated |c| {
            let v = cfg64(c, CFG_INIT);
            answer(c, v)
        };
        fake_usb_end s15 OVERRIDE_0040C220 f_0040c220__generated |c| {
            answer(c, 0)
        };
        fake_usb_get_info s15 OVERRIDE_0040C2E8 f_0040c2e8__generated |c| {
            let v = cfg64(c, CFG_GET_INFO);
            answer(c, v)
        };
        fake_usb_read s15 OVERRIDE_0040C390 f_0040c390__generated |c| {
            let v = cfg64(c, CFG_READ);
            answer(c, v)
        };
        fake_usb_led_status s15 OVERRIDE_0040C550 f_0040c550__generated |c| {
            let v = cfg64(c, CFG_LED_STATUS);
            answer(c, v)
        };
        fake_usb_led_mode s15 OVERRIDE_0040C628 f_0040c628__generated |c| {
            let v = cfg64(c, CFG_LED_MODE);
            answer(c, v)
        };
        fake_usb_repeat s15 OVERRIDE_0040C728 f_0040c728__generated |c| {
            answer(c, 0)
        };
        fake_usb_code_type s15 OVERRIDE_0040C770 f_0040c770__generated |c| {
            let v = cfg64(c, CFG_CODE_TYPE);
            answer(c, v)
        };
        fake_usb_sync s15 OVERRIDE_0040C810 f_0040c810__generated |c| {
            let v = cfg64(c, CFG_SYNC);
            answer(c, v)
        };
        fake_usb_cnv s15 OVERRIDE_0040D268 f_0040d268__generated |c| {
            let v = cfg64(c, CFG_CNV);
            answer(c, v)
        };
        fake_usb_clear_rbuf s15 OVERRIDE_0040D4A0 f_0040d4a0__generated |c| {
            answer(c, 0)
        };
        fake_unload_module s14 OVERRIDE_003F5E90 f_003f5e90__generated |c| {
            let v = script64(c, CFG_UNLOAD_CTR, CFG_UNLOAD_SCRIPT);
            answer(c, v)
        };
        fake_load_modules s14 OVERRIDE_003F5DA8 f_003f5da8__generated |c| {
            let v = cfg64(c, CFG_LOAD);
            answer(c, v)
        };
        fake_request_info s14 OVERRIDE_003F5F08 f_003f5f08__generated |c| {
            let v = cfg64(c, CFG_REQINFO);
            answer(c, v)
        };
        fake_sync_info s14 OVERRIDE_003F5F88 f_003f5f88__generated |c| {
            let v = script64(c, CFG_SYNCINFO_CTR, CFG_SYNCINFO_SCRIPT);
            if v == 0 {
                c.bus.write32(USB_KB_STATE + USB_KB_REQUEST, 0);
                c.bus.write8(USB_KB_STATE + USB_KB_BUSY, 0);
            }
            answer(c, v)
        };
        fake_find_next_ready s14 OVERRIDE_003F6040 f_003f6040__generated |c| {
            let v = cfg64(c, CFG_FIND);
            answer(c, v)
        };
        fake_request_read s14 OVERRIDE_003F60B8 f_003f60b8__generated |c| {
            let v = cfg64(c, CFG_REQREAD);
            answer(c, v)
        };
        fake_sync_read s14 OVERRIDE_003F6138 f_003f6138__generated |c| {
            let v = cfg64(c, CFG_SYNCREAD);
            if v == 0 {
                c.bus.write32(USB_KB_STATE + USB_KB_REQUEST, 0);
                c.bus.write8(USB_KB_STATE + USB_KB_BUSY, 0);
            }
            answer(c, v)
        };
        fake_update s14 OVERRIDE_003F63F0 f_003f63f0__generated |c| {
            answer(c, 0)
        };
        fake_get_max s14 OVERRIDE_003F6348 f_003f6348__generated |c| {
            let v = cfg64(c, CFG_MAX);
            answer(c, v)
        };
        fake_is_connected s14 OVERRIDE_003F6520 f_003f6520__generated |c| {
            let idx = c.g[A0][0] as u32;
            let mask = c.bus.read32(CFG + CFG_ISCONN_MASK);
            let bit = if idx < 32 { (mask >> idx) & 1 } else { 0 };
            answer(c, sx(bit))
        };
        fake_lookup_key_char s14 OVERRIDE_003F65F8 f_003f65f8__generated |c| {
            let out = c.g[A0][0] as u32;
            let ch = c.bus.read32(CFG + CFG_LOOKUP_CHAR) as u8;
            c.bus.write8(out, ch);
            answer(c, 0)
        };
        fake_convert_raw_code s14 OVERRIDE_003F6670 f_003f6670__generated |c| {
            let out = c.g[A0][0] as u32;
            let ch = c.bus.read32(CFG + CFG_RAW_CHAR) as u8;
            c.bus.write8(out.wrapping_add(1), ch);
            answer(c, 0)
        };
        fake_check_modifier_key s14 OVERRIDE_003F6700 f_003f6700__generated |c| {
            let handled = cfg64(c, CFG_HANDLED_MOD);
            if handled != 0 {
                let down = c.g[A2][0] as u32;
                let v = cfg64(c, CFG_DOWN_MOD);
                c.bus.write32(down, v as u32);
            }
            answer(c, handled)
        };
        fake_check_led_key s14 OVERRIDE_003F67E0 f_003f67e0__generated |c| {
            let handled = cfg64(c, CFG_HANDLED_LED);
            if handled != 0 {
                let down = c.g[A2][0] as u32;
                let v = cfg64(c, CFG_DOWN_LED);
                c.bus.write32(down, v as u32);
            }
            answer(c, handled)
        };
        fake_standin_connect_cb s14 OVERRIDE_003F6358 f_003f6358__generated |c| {
            answer(c, 0)
        };
        fake_standin_hold_cb s14 OVERRIDE_003F61C8 f_003f61c8__generated |c| {
            let v = script64(c, CFG_HOLD_CTR, CFG_HOLD_SCRIPT);
            answer(c, v)
        };
    }

    // --- Fixture helpers. ----------------------------------------------------------------------

    fn clear_words(c: &mut Cpu, base: u32, bytes: u32) {
        for i in 0..(bytes / 4) {
            c.bus.write32(base + 4 * i, 0);
        }
    }

    fn reset_state(c: &mut Cpu) {
        clear_words(c, USB_KB_STATE, 0xd0);
    }

    fn set64(c: &mut Cpu, off: u32, v: u64) {
        c.bus.write64(CFG + off, v);
    }

    fn set32(c: &mut Cpu, off: u32, v: u32) {
        c.bus.write32(CFG + off, v);
    }

    fn setup_tables(c: &mut Cpu, seed: u32) {
        for a in 0x0045_1300u32..0x0045_1600 {
            let v = (a.wrapping_mul(37).wrapping_add(seed.wrapping_mul(13)) & 0xff) as u8;
            c.bus.write8(a, v);
        }
    }

    fn run(typed: fn(&mut Cpu), entry: u32, seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        fakes::boundary(typed, seeds, &|c, seed| {
            let mut r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
            c.pc = entry;
            c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            clear_words(c, CFG, 0x200);
            c.bus.write64(RESULT, 0);
            arm(c);
            fix(c, &mut r, seed);
        });
    }

    fn run_leaf(
        typed: fn(&mut Cpu),
        entry: u32,
        seeds: u32,
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
                c.pc = entry;
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
                clear_words(c, CFG, 0x200);
                c.bus.write64(RESULT, 0);
                arm(c);
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    macro_rules! v0_pair {
        ($new:ident, $newf:path) => {
            fn $new(c: &mut Cpu) {
                ($newf)(c);
                let v = c.g[V0][0];
                c.bus.write64(RESULT, v);
            }
        };
    }

    // --- UsbKb_UnloadModule. -------------------------------------------------------------------
    // Branches: id < 0 (full signed incl. high-bit), id >= 0; stop success/failure (-1, <=-2,
    // high-word values) and unload success/failure; returned err full 64 bits.

    v0_pair!(new_unload_module, a_usb_kb_unload_module);

    #[test]
    fn usb_kb_unload_module_boundary() {
        run(new_unload_module, 0x003f_5e90, 120, &|c, _r, seed| {
            reset_state(c);
            let stops = [
                0u64,
                1,
                u64::MAX,
                (-2i64) as u64,
                0x8000_0000_0000_0000,
                0x0000_0001_0000_0000,
            ];
            let unloads = [
                0u64,
                1,
                u64::MAX,
                (-5i64) as u64,
                0x7fff_ffff_ffff_ffff,
                0xffff_ffff_0000_0000,
            ];
            set64(c, CFG_STOP, stops[seed as usize % stops.len()]);
            set64(
                c,
                CFG_SIF_UNLOAD,
                unloads[(seed as usize / 7) % unloads.len()],
            );
            let id: u64 = match seed % 6 {
                0 => 0,
                1 => 5,
                2 => u64::MAX,
                3 => 0x8000_0000_0000_0000,
                4 => 0x0000_0001_0000_0005,
                _ => 0xffff_ffff_0000_0000,
            };
            let err: u64 = match seed % 5 {
                0 => 0,
                1 => 1,
                2 => 2,
                3 => 0x0000_0001_0000_0002,
                _ => 0x8000_0000_0000_0001,
            };
            c.g[A0][0] = id;
            c.g[A1][0] = err;
            c.g[A2][0] = 0;
            c.g[A3][0] = 0;
        });
    }

    // --- UsbKb_RequestInfo. --------------------------------------------------------------------
    // Branches: max <= 0 (skip copy loop), max > 0 (copy connected -> seen, count in a1);
    // get-info result zero (marks busy=1/request=1 and returns 1) or non-zero full 64-bit.

    v0_pair!(new_request_info, a_usb_kb_request_info);

    #[test]
    fn usb_kb_request_info_boundary() {
        run(new_request_info, 0x003f_5f08, 120, &|c, r, seed| {
            reset_state(c);
            let max_i: i32 = match seed % 9 {
                0 => 0,
                1 => -1,
                2 => 1,
                3 => 2,
                4 => 5,
                5 => 8,
                6 => 9,
                7 => -100,
                _ => (r.next_u32() % 8 + 1) as i32,
            };
            c.bus.write32(USB_KB_STATE + USB_KB_MAX, max_i as u32);
            for i in 0..8u32 {
                c.bus.write8(
                    USB_KB_STATE + USB_KB_CONNECTED + i,
                    ((seed + i * 7) & 0xff) as u8,
                );
                c.bus.write8(
                    USB_KB_STATE + USB_KB_SEEN + i,
                    ((seed * 3 + i * 5) & 0xff) as u8,
                );
            }
            let gi = [
                0u64,
                1,
                u64::MAX,
                0x0000_0001_0000_0000,
                0x7fff_ffff_ffff_ffff,
            ];
            set64(c, CFG_GET_INFO, gi[seed as usize % gi.len()]);
            c.g[A0][0] = 0;
            c.g[A1][0] = 0;
            c.g[A2][0] = 0;
            c.g[A3][0] = 0;
        });
    }

    // --- UsbKb_SyncInfo. -----------------------------------------------------------------------
    // Branches: sync result != 0 (full 64-bit, no loop/clear) and == 0; max <= 0 vs > 0; per
    // keyboard seen==connected (no callback) and differing (callback with index/status).

    v0_pair!(new_sync_info, a_usb_kb_sync_info);

    #[test]
    fn usb_kb_sync_info_boundary() {
        run(new_sync_info, 0x003f_5f88, 120, &|c, _r, seed| {
            reset_state(c);
            let max_i: i32 = match seed % 7 {
                0 => 0,
                1 => -1,
                2 => 1,
                3 => 2,
                4 => 3,
                5 => 8,
                _ => 4,
            };
            c.bus.write32(USB_KB_STATE + USB_KB_MAX, max_i as u32);
            for i in 0..8u32 {
                let conn = (((seed.wrapping_mul(5).wrapping_add(i * i * 3)) & 1) as u8)
                    * (if (seed + i) % 3 == 0 { 1 } else { 0 });
                c.bus.write8(USB_KB_STATE + USB_KB_CONNECTED + i, conn);
                let seen = if (seed + i) % 4 == 0 { conn } else { conn ^ 1 };
                c.bus.write8(USB_KB_STATE + USB_KB_SEEN + i, seen);
            }
            c.bus
                .write32(USB_KB_STATE + USB_KB_CONNECT_CB, USB_KB_DEFAULT_CONNECT_CB);
            c.bus.write32(USB_KB_STATE + USB_KB_REQUEST, 1);
            c.bus.write8(USB_KB_STATE + USB_KB_BUSY, 1);
            let syncs = [0u64, 1, u64::MAX, 0x0000_0001_0000_0000, 2];
            set64(c, CFG_SYNC, syncs[seed as usize % syncs.len()]);
            c.g[A0][0] = 0;
            c.g[A1][0] = 0;
            c.g[A2][0] = 0;
            c.g[A3][0] = 0;
        });
    }

    // --- UsbKb_FindNextReady (leaf). -----------------------------------------------------------
    // Branches: max <= 0 (returns -1); first < max / out of range wrapping to 0; connected 0/1;
    // fresh byte != 0 (continue) and == 0 (return index; full 64-bit index); none ready (-1);
    // negative/full-64 first values and non-canonical high words.

    v0_pair!(new_find_next_ready, a_usb_kb_find_next_ready);

    #[test]
    fn usb_kb_find_next_ready_boundary() {
        run_leaf(new_find_next_ready, 0x003f_6040, 120, &|c, r, seed| {
            reset_state(c);
            let max_i: i32 = match seed % 8 {
                0 => 0,
                1 => -1,
                2 => 1,
                3 => 2,
                4 => 3,
                5 => 4,
                6 => 8,
                _ => -5,
            };
            c.bus.write32(USB_KB_STATE + USB_KB_MAX, max_i as u32);
            c.bus.write32(USB_KB_STATE + USB_KB_DATA, KB_DATA);
            fill(c, r, KB_DATA, 0x120);
            for i in 0..8u32 {
                let conn = if (seed.wrapping_mul(3).wrapping_add(i)) % 3 != 0 {
                    1u8
                } else {
                    0u8
                };
                c.bus.write8(USB_KB_STATE + USB_KB_CONNECTED + i, conn);
                let fresh = if (seed.wrapping_add(i * 5)) % 4 == 0 {
                    0u8
                } else {
                    1u8
                };
                c.bus
                    .write8(KB_DATA + i * USB_KB_DATA_SIZE + USB_KB_DATA_FRESH, fresh);
            }
            c.bus
                .write8(USB_KB_STATE + USB_KB_CONNECTED.wrapping_sub(1), 0);
            let firsts = [
                0u64,
                1,
                2,
                3,
                4,
                u64::MAX,
                0x0000_0001_0000_0000,
                0xffff_ffff_0000_0000,
                5,
            ];
            c.g[A0][0] = firsts[seed as usize % firsts.len()];
            c.g[A1][0] = 0;
            c.g[A2][0] = 0;
            c.g[A3][0] = 0;
        });
    }

    // --- UsbKb_RequestRead. --------------------------------------------------------------------
    // Branches: find-next-ready -1 (returns 0x8c) vs index (incl. high-word full/negative);
    // read-port update/prev LED+modifier writes; read result zero (request 2/busy 1, returns 1)
    // and non-zero full 64-bit (returns it).

    v0_pair!(new_request_read, a_usb_kb_request_read);

    #[test]
    fn usb_kb_request_read_boundary() {
        run(new_request_read, 0x003f_60b8, 120, &|c, r, seed| {
            reset_state(c);
            c.bus.write32(
                USB_KB_STATE + USB_KB_READ_PORT,
                match seed % 5 {
                    0 => 0,
                    1 => 1,
                    2 => 7,
                    3 => 0xffff_ffff,
                    _ => 2,
                },
            );
            c.bus.write32(USB_KB_STATE + USB_KB_DATA, KB_DATA);
            fill(c, r, KB_DATA, 0x120);
            c.bus.write32(USB_KB_STATE + USB_KB_PREV_LED, 0x1111_2222);
            c.bus.write32(USB_KB_STATE + USB_KB_PREV_MKEY, 0x3333_4444);
            c.bus.write32(USB_KB_STATE + USB_KB_REQUEST, 0xdead_beef);
            c.bus.write8(USB_KB_STATE + USB_KB_BUSY, 1);
            let finds = [
                u64::MAX,
                0,
                1,
                2,
                3,
                0x0000_0001_0000_0002,
                0xffff_ffff_ffff_ffff,
            ];
            set64(c, CFG_FIND, finds[seed as usize % finds.len()]);
            let reads = [
                0u64,
                1,
                u64::MAX,
                0x0000_0001_0000_0000,
                0x7fff_ffff_ffff_ffff,
            ];
            set64(c, CFG_READ, reads[(seed as usize / 7) % reads.len()]);
            c.g[A0][0] = 0;
            c.g[A1][0] = 0;
            c.g[A2][0] = 0;
            c.g[A3][0] = 0;
        });
    }

    // --- UsbKb_SyncRead. -----------------------------------------------------------------------
    // Branches: sync result != 0 (full) vs 0; fresh from length > 0, modifier mismatch, LED
    // mismatch, or no change; fresh write; request/busy clear.

    v0_pair!(new_sync_read, a_usb_kb_sync_read);

    #[test]
    fn usb_kb_sync_read_boundary() {
        run(new_sync_read, 0x003f_6138, 120, &|c, r, seed| {
            reset_state(c);
            let port = (seed % 4) as u32;
            c.bus.write32(USB_KB_STATE + USB_KB_READ_PORT, port);
            c.bus.write32(USB_KB_STATE + USB_KB_DATA, KB_DATA);
            fill(c, r, KB_DATA, 0x120);
            let data = KB_DATA + port * USB_KB_DATA_SIZE;
            c.bus.write32(USB_KB_STATE + USB_KB_PREV_LED, 0xaaaa_5555);
            c.bus.write32(USB_KB_STATE + USB_KB_PREV_MKEY, 0x1234_5678);
            c.bus.write8(data + USB_KB_DATA_FRESH, 0);
            match seed % 5 {
                0 => c.bus.write32(data + USB_KB_DATA_LEN, 1 + (seed % 4)),
                1 => {
                    c.bus.write32(data + USB_KB_DATA_LEN, 0);
                    c.bus.write32(data + USB_KB_DATA_MKEY, 0x9999_0001);
                }
                2 => {
                    c.bus.write32(data + USB_KB_DATA_LEN, 0);
                    c.bus.write32(data + USB_KB_DATA_MKEY, 0x1234_5678);
                    c.bus.write32(data + USB_KB_DATA_LED, 0x0000_0001);
                }
                3 => {
                    c.bus.write32(data + USB_KB_DATA_LEN, 0);
                    c.bus.write32(data + USB_KB_DATA_MKEY, 0x1234_5678);
                    c.bus.write32(data + USB_KB_DATA_LED, 0xaaaa_5555);
                }
                _ => {
                    c.bus.write32(data + USB_KB_DATA_LEN, 0xffff_ffff);
                    c.bus.write32(data + USB_KB_DATA_MKEY, 0);
                }
            }
            c.bus.write32(USB_KB_STATE + USB_KB_REQUEST, 2);
            c.bus.write8(USB_KB_STATE + USB_KB_BUSY, 1);
            let syncs = [0u64, 1, u64::MAX, 0x0000_0001_0000_0000];
            set64(c, CFG_SYNC, syncs[seed as usize % syncs.len()]);
            c.g[A0][0] = 0;
            c.g[A1][0] = 0;
            c.g[A2][0] = 0;
            c.g[A3][0] = 0;
        });
    }

    // --- UsbKb_Init. ---------------------------------------------------------------------------
    // Branches: LoadModules fail (negative full) vs success; driver init result == -1 full vs
    // other full values; keyboard count clamp (>=9 -> 8), zero/negative skip, positive clear
    // loop over connected/seen/fresh; data/callbacks default vs provided (incl. high-word-only
    // non-zero); RequestInfo and SyncInfo loop (one extra round for some seeds).

    v0_pair!(new_init, a_usb_kb_init);

    #[test]
    fn usb_kb_init_boundary() {
        run(new_init, 0x003f_61d0, 120, &|c, r, seed| {
            reset_state(c);
            let max0: i32 = match seed % 8 {
                0 => 0,
                1 => -1,
                2 => 1,
                3 => 3,
                4 => 8,
                5 => 9,
                6 => 16,
                _ => (r.next_u32() % 8) as i32,
            };
            c.bus.write32(USB_KB_STATE + USB_KB_MAX, max0 as u32);
            fill(c, r, KB_DATA, 0x120);
            c.bus.write32(USB_KB_STATE + USB_KB_DATA, 0x4444_5555);
            c.bus.write32(USB_KB_STATE + USB_KB_POLL_COUNT, 7);
            c.bus.write32(USB_KB_STATE + USB_KB_READ_PORT, 9);
            c.bus.write32(USB_KB_STATE + USB_KB_POLL_PERIOD, 7);
            c.bus.write8(USB_KB_STATE + USB_KB_BUSY, 1);
            c.bus.write32(USB_KB_STATE + USB_KB_CONNECT_CB, 0x1111_2222);
            c.bus.write32(USB_KB_STATE + USB_KB_HOLD_CB, 0x3333_4444);
            for i in 0..8u32 {
                c.bus.write8(USB_KB_STATE + USB_KB_CONNECTED + i, 0x77);
                c.bus.write8(USB_KB_STATE + USB_KB_SEEN + i, 0x55);
            }
            let loads = [
                (-1i64) as u64,
                0u64,
                1,
                0x8000_0000_0000_0000,
                0x0000_0001_0000_0000,
            ];
            set64(c, CFG_LOAD, loads[seed as usize % loads.len()]);
            let inits = [
                u64::MAX,
                0u64,
                1,
                0x0000_0001_0000_0000,
                0x8000_0000_0000_0000,
            ];
            set64(c, CFG_INIT, inits[(seed as usize / 5) % inits.len()]);
            let first = match seed % 4 {
                0 => 0u64,
                1 => 1,
                2 => 0x0000_0001_0000_0000,
                _ => u64::MAX,
            };
            c.bus.write64(CFG + CFG_SYNCINFO_SCRIPT, first);
            c.bus.write64(CFG + CFG_SYNCINFO_SCRIPT + 8, 0);
            c.bus.write64(CFG + CFG_SYNCINFO_SCRIPT + 16, 0);
            c.bus.write64(CFG + CFG_SYNCINFO_SCRIPT + 24, 0);
            set64(c, CFG_REQINFO, 0xfeed_face);
            c.g[A0][0] = STR_DIR as u64;
            c.g[A1][0] = STR_ARGS as u64;
            c.g[A2][0] = KB_DATA as u64;
            let cb: u64 = match seed % 4 {
                0 => 0,
                1 => USB_KB_DEFAULT_CONNECT_CB as u64,
                2 => 0x0000_0001_0000_0000,
                _ => USB_KB_NULL_CALLBACK as u64,
            };
            let hold: u64 = match seed % 5 {
                0 => 0,
                1 => USB_KB_NULL_CALLBACK as u64,
                2 => 0x0000_0001_0000_0000,
                3 => 0x0000_0000_1234_5678,
                _ => USB_KB_DEFAULT_CONNECT_CB as u64,
            };
            c.g[A3][0] = cb;
            c.g[T0][0] = hold;
        });
    }

    // --- UsbKb_Shutdown. -----------------------------------------------------------------------
    // Branches: two module id words (sign-extended lw) fed to unload; two scripted unload
    // results or-ed with full 64 bits.

    v0_pair!(new_shutdown, a_usb_kb_shutdown);

    #[test]
    fn usb_kb_shutdown_boundary() {
        run(new_shutdown, 0x003f_62f8, 120, &|c, _r, seed| {
            reset_state(c);
            c.bus.write32(
                USB_KB_STATE + USB_KB_USBD_ID,
                match seed % 5 {
                    0 => 0,
                    1 => 0xffff_ffff,
                    2 => 1,
                    3 => 0x8000_0000,
                    _ => seed.wrapping_mul(0x0101_0101),
                },
            );
            c.bus.write32(
                USB_KB_STATE + USB_KB_USBKB_ID,
                match seed % 4 {
                    0 => 0,
                    1 => 0xffff_ffff,
                    2 => 7,
                    _ => 0x8000_0001,
                },
            );
            let pairs: [[u64; 2]; 5] = [
                [1, 0],
                [0, 2],
                [1, 2],
                [0, 0],
                [0x0000_0001_0000_0000, 0x8000_0000_0000_0000],
            ];
            let p = pairs[seed as usize % 5];
            c.bus.write64(CFG + CFG_UNLOAD_SCRIPT, p[0]);
            c.bus.write64(CFG + CFG_UNLOAD_SCRIPT + 8, p[1]);
            c.bus.write64(CFG + CFG_UNLOAD_SCRIPT + 16, 0);
            c.bus.write64(CFG + CFG_UNLOAD_SCRIPT + 24, 0);
            c.g[A0][0] = 0;
            c.g[A1][0] = 0;
            c.g[A2][0] = 0;
            c.g[A3][0] = 0;
        });
    }

    // --- UsbKb_GetMaxKeyboards (leaf). ---------------------------------------------------------

    v0_pair!(new_get_max, a_usb_kb_get_max_keyboards);

    #[test]
    fn usb_kb_get_max_keyboards_boundary() {
        run_leaf(new_get_max, 0x003f_6348, 120, &|c, _r, seed| {
            reset_state(c);
            let vals = [0u32, 1, 8, 9, 0xffff_ffff, 0x8000_0000, 0x7fff_ffff];
            c.bus
                .write32(USB_KB_STATE + USB_KB_MAX, vals[seed as usize % vals.len()]);
            c.g[A0][0] = 0;
            c.g[A1][0] = 0;
            c.g[A2][0] = 0;
            c.g[A3][0] = 0;
        });
    }

    // --- UsbKb_DefaultConnectCb. ---------------------------------------------------------------
    // Branches: status == 0 (no calls, v0 left untouched) vs non-zero (incl. high-word-only);
    // LED status/mode results zero (sync) or non-zero full; final code-type return full 64 bits.

    v0_pair!(new_default_cb, a_usb_kb_default_connect_cb);

    #[test]
    fn usb_kb_default_connect_cb_boundary() {
        run(new_default_cb, 0x003f_6358, 120, &|c, _r, seed| {
            reset_state(c);
            let keyboard: u64 = match seed % 4 {
                0 => 0,
                1 => 4,
                2 => 0x0000_0001_0000_0004,
                _ => 0xffff_ffff_ffff_fff8,
            };
            let status: u64 = match seed % 6 {
                0 => 0,
                1 => 1,
                2 => u64::MAX,
                3 => 0x0000_0001_0000_0000,
                4 => 0,
                _ => 2,
            };
            let leds = [0u64, 1, u64::MAX, 0x0000_0001_0000_0000];
            set64(c, CFG_LED_STATUS, leds[seed as usize % 4]);
            set64(c, CFG_LED_MODE, leds[(seed as usize / 3) % 4]);
            set64(c, CFG_SYNC, leds[(seed as usize / 5) % 4]);
            let ct = [
                0u64,
                1,
                u64::MAX,
                0x1234_5678_9abc_def0,
                0x0000_0001_0000_0000,
            ];
            set64(c, CFG_CODE_TYPE, ct[seed as usize % 5]);
            c.g[A0][0] = keyboard;
            c.g[A1][0] = status;
            c.g[A2][0] = 0;
            c.g[A3][0] = 0;
        });
    }

    // --- UsbKb_Update. -------------------------------------------------------------------------
    // Branches: pending request 0/1/2/3/unknown; sync return zero clears request (continues)
    // vs non-zero; hold callback(1) zero/non-zero; hold callback(0) zero/non-zero; poll count
    // vs period (<= and >, signed full); RequestInfo/RequestRead return full 64-bit values.

    v0_pair!(new_update, a_usb_kb_update);

    #[test]
    fn usb_kb_update_boundary() {
        run(new_update, 0x003f_63f0, 120, &|c, _r, seed| {
            reset_state(c);
            let reqs = [0u32, 1, 2, 3, 4, 0xffff_ffff];
            let req = reqs[seed as usize % reqs.len()];
            c.bus.write32(USB_KB_STATE + USB_KB_REQUEST, req);
            c.bus
                .write32(USB_KB_STATE + USB_KB_HOLD_CB, USB_KB_NULL_CALLBACK);
            c.bus.write32(
                USB_KB_STATE + USB_KB_POLL_COUNT,
                match seed % 5 {
                    0 => 59,
                    1 => 60,
                    2 => 0,
                    3 => 0xffff_ffff,
                    _ => 5,
                },
            );
            c.bus.write32(
                USB_KB_STATE + USB_KB_POLL_PERIOD,
                match seed % 6 {
                    0 => 60,
                    1 => 60,
                    2 => 1,
                    3 => 0x8000_0000,
                    4 => 0xffff_ffff,
                    _ => 10,
                },
            );
            let si = [0u64, 1, 0x0000_0001_0000_0000, u64::MAX];
            c.bus
                .write64(CFG + CFG_SYNCINFO_SCRIPT, si[(seed as usize / 3) % 4]);
            c.bus.write64(CFG + CFG_SYNCINFO_SCRIPT + 8, 0);
            c.bus.write64(CFG + CFG_SYNCINFO_SCRIPT + 16, 0);
            c.bus.write64(CFG + CFG_SYNCINFO_SCRIPT + 24, 0);
            set64(c, CFG_SYNCREAD, si[(seed as usize / 5) % 4]);
            let rinfo = [0u64, 1, u64::MAX, 0x0000_0001_0000_0000];
            set64(c, CFG_REQINFO, rinfo[(seed as usize / 2) % 4]);
            let rread = [0u64, 2, u64::MAX, 0x0000_0001_0000_0000];
            set64(c, CFG_REQREAD, rread[(seed as usize / 7) % 4]);
            let hs: [u64; 4] = match seed % 6 {
                0 => [0, 0, 0, 0],
                1 => [1, 0, 0, 0],
                2 => [0, 1, 0, 0],
                3 => [0x0000_0001_0000_0000, 0, 0, 0],
                4 => [1, 1, 0, 0],
                _ => [0, 0, 1, 0],
            };
            for i in 0..4u32 {
                c.bus.write64(CFG + CFG_HOLD_SCRIPT + 8 * i, hs[i as usize]);
            }
            c.g[A0][0] = 0;
            c.g[A1][0] = 0;
            c.g[A2][0] = 0;
            c.g[A3][0] = 0;
        });
    }

    // --- UsbKb_GetData (leaf). -----------------------------------------------------------------
    // Branches: fresh byte == 1 (clears it, returns entry pointer) vs other values (returns 0).

    v0_pair!(new_get_data, a_usb_kb_get_data);

    #[test]
    fn usb_kb_get_data_boundary() {
        run_leaf(new_get_data, 0x003f_64e0, 120, &|c, r, seed| {
            reset_state(c);
            c.bus.write32(USB_KB_STATE + USB_KB_DATA, KB_DATA);
            fill(c, r, KB_DATA, 0x120);
            for i in 0..8u32 {
                let fresh = match (seed + i) % 5 {
                    0 => 0u8,
                    1 => 1u8,
                    2 => 1u8,
                    3 => 2u8,
                    _ => 0xffu8,
                };
                c.bus
                    .write8(KB_DATA + i * USB_KB_DATA_SIZE + USB_KB_DATA_FRESH, fresh);
            }
            let kb = if seed % 11 == 0 {
                0x0000_0001_0000_0003u64
            } else {
                (seed % 8) as u64
            };
            c.g[A0][0] = kb;
            c.g[A1][0] = 0;
            c.g[A2][0] = 0;
            c.g[A3][0] = 0;
        });
    }

    // --- UsbKb_IsConnected (leaf). -------------------------------------------------------------
    // Branches: status byte zero/non-zero; keyboard low32 including non-canonical high word and
    // wrapping -1.

    v0_pair!(new_is_connected, a_usb_kb_is_connected);

    #[test]
    fn usb_kb_is_connected_boundary() {
        run_leaf(new_is_connected, 0x003f_6520, 120, &|c, _r, seed| {
            reset_state(c);
            for i in 0..8u32 {
                let v = match (seed + i) % 4 {
                    0 => 0u8,
                    1 => 1u8,
                    2 => 2u8,
                    _ => 0xffu8,
                };
                c.bus.write8(USB_KB_STATE + USB_KB_CONNECTED + i, v);
            }
            let kb = match seed % 5 {
                0 => 0u64,
                1 => 1,
                2 => 7,
                3 => 0x0000_0001_0000_0003,
                _ => 0xffff_ffff_ffff_ffff,
            };
            c.g[A0][0] = kb;
            c.g[A1][0] = 0;
            c.g[A2][0] = 0;
            c.g[A3][0] = 0;
        });
    }

    // --- UsbKb_AnyConnected. -------------------------------------------------------------------
    // Branches: max <= 0 (including full-64 negative) returns 0 after update; connected at an
    // index (returns 1), none (returns 0); update call then per-index getmax/isconnected calls.

    v0_pair!(new_any_connected, a_usb_kb_any_connected);

    #[test]
    fn usb_kb_any_connected_boundary() {
        run(new_any_connected, 0x003f_6538, 120, &|c, _r, seed| {
            reset_state(c);
            let maxes = [0u64, 1, 2, 3, 4, 5, u64::MAX, 0x8000_0000_0000_0000];
            set64(c, CFG_MAX, maxes[seed as usize % maxes.len()]);
            let masks = [0u32, 0xffff_ffff, 1, 2, 4, 0x15, 0x2a, 0x0f];
            set32(c, CFG_ISCONN_MASK, masks[(seed as usize / 3) % masks.len()]);
            c.g[A0][0] = 0;
            c.g[A1][0] = 0;
            c.g[A2][0] = 0;
            c.g[A3][0] = 0;
        });
    }

    // --- UsbKb_GetKeypadEntry (leaf). ----------------------------------------------------------

    v0_pair!(new_keypad_entry, a_usb_kb_get_keypad_entry);

    #[test]
    fn usb_kb_get_keypad_entry_boundary() {
        run_leaf(new_keypad_entry, 0x003f_65a0, 120, &|c, _r, seed| {
            reset_state(c);
            let usages: [u64; 24] = [
                0x2e,
                0x2f,
                0x35,
                0x2d,
                0x36,
                0x87,
                0x88,
                0x8b,
                0x86,
                0x8c,
                0,
                1,
                0x54,
                0x63,
                0x64,
                0xffff_ffff,
                0x8000_002e,
                0x0000_0001_0000_002e,
                0x2e,
                0x35,
                0x87,
                0x8b,
                0x100,
                0xffff_ffff_ffff_ffff,
            ];
            c.g[A0][0] = usages[seed as usize % usages.len()];
            c.g[A1][0] = 0;
            c.g[A2][0] = 0;
            c.g[A3][0] = 0;
        });
    }

    // --- UsbKb_LookupKeyChar. ------------------------------------------------------------------
    // Branches: LED num-lock clear vs set; num-lock digit range (0x59..0x63) vs other usage;
    // layout 0 (common table) vs non-zero (incl. high-word-only full); alternate table call;
    // output byte read from the table.

    v0_pair!(new_lookup, a_usb_kb_lookup_key_char);

    #[test]
    fn usb_kb_lookup_key_char_boundary() {
        run(new_lookup, 0x003f_65f8, 120, &|c, r, seed| {
            reset_state(c);
            setup_tables(c, seed);
            fill(c, r, KB_DATA, 0x120);
            let out = KB_DATA + 0x300;
            let data = KB_DATA;
            let led = match seed % 4 {
                0 => 0u32,
                1 => 1,
                2 => 0xffff_fffe,
                _ => 0x8000_0001,
            };
            c.bus.write32(data + USB_KB_DATA_LED, led);
            let usages = [
                0x59u32,
                0x5a,
                0x63,
                0x54,
                0x58,
                0x5b,
                0x64,
                0x04,
                0x2e,
                0x35,
                0x87,
                0x8b,
                0,
                0xffff_ffff,
            ];
            let usage = usages[(seed as usize / 2) % usages.len()];
            let layout: u64 = match seed % 4 {
                0 => 0,
                1 => 1,
                2 => 0x0000_0001_0000_0000,
                _ => u64::MAX,
            };
            c.g[A0][0] = out as u64;
            c.g[A1][0] = sx(data);
            c.g[A2][0] = layout;
            c.g[A3][0] = sx(usage);
        });
    }

    // --- UsbKb_ConvertRawCode. -----------------------------------------------------------------
    // Branches: keypad usage range (0x54..0x63) vs not; full-64 usage < 0x59 operator vs digit;
    // LED num-lock lit/unlit; table character; conversion result <256 signed vs >=256 (incl.
    // negative and high-word-only values), returning the function's v0.

    v0_pair!(new_convert, a_usb_kb_convert_raw_code);

    #[test]
    fn usb_kb_convert_raw_code_boundary() {
        run(new_convert, 0x003f_6670, 120, &|c, r, seed| {
            reset_state(c);
            setup_tables(c, seed);
            fill(c, r, KB_DATA, 0x120);
            let out = KB_DATA + 0x300;
            let data = KB_DATA;
            let led = match seed % 3 {
                0 => 0u32,
                1 => 1,
                _ => 0x8000_0001,
            };
            c.bus.write32(data + USB_KB_DATA_LED, led);
            c.bus
                .write32(data + USB_KB_DATA_MKEY, 0x1234_0000 ^ (seed & 0xffff));
            let usages: [u64; 20] = [
                0x54,
                0x55,
                0x58,
                0x59,
                0x5a,
                0x63,
                0x53,
                0x64,
                0,
                0xffff_ffff,
                0x0000_0001_0000_0054,
                0x0000_0001_0000_0059,
                0xffff_ffff_0000_0054,
                0xffff_ffff_0000_0059,
                0x54,
                0x59,
                0x55,
                0x5b,
                0x0f,
                0x100,
            ];
            let usage = usages[seed as usize % usages.len()];
            let arr = (seed % 4) as u32;
            let cnvs = [
                0u64,
                0x41,
                0xff,
                0x100,
                u64::MAX,
                0x0000_0001_0000_0000,
                0x7fff_ffff_8000_0000,
                0x0000_0000_0000_0100,
            ];
            set64(c, CFG_CNV, cnvs[(seed as usize / 3) % cnvs.len()]);
            c.g[A0][0] = out as u64;
            c.g[A1][0] = sx(data);
            c.g[A2][0] = sx(arr);
            c.g[A3][0] = usage;
        });
    }

    // --- UsbKb_CheckModifierKey (leaf). --------------------------------------------------------
    // Branches: every modifier key arm, generic/non-modifier keys, full-64 key values with a
    // high word; masked value written only when found (sw low32).

    v0_pair!(new_check_mod, a_usb_kb_check_modifier_key);

    #[test]
    fn usb_kb_check_modifier_key_boundary() {
        run_leaf(new_check_mod, 0x003f_6700, 120, &|c, _r, seed| {
            reset_state(c);
            let down = MISC + 0x40;
            c.bus.write32(down, 0xdead_beef);
            let keys: [u64; 24] = [
                0xa0,
                0x12,
                0x10,
                0x11,
                0x5b,
                0x5c,
                0xa1,
                0xa2,
                0xa3,
                0xa4,
                0xa5,
                0,
                0x13,
                0x5a,
                0x5d,
                0x9f,
                0xa6,
                0xffff_ffff,
                0x0000_0001_0000_00a0,
                0xffff_ffff_ffff_fff8,
                0x1,
                0x14,
                0x90,
                0xa0,
            ];
            let key = keys[seed as usize % keys.len()];
            let mkey: u64 = match seed % 5 {
                0 => 0,
                1 => 0xffff_ffff_ffff_00ff,
                2 => 0x1234_5678_9abc_def0,
                3 => (seed as u64).wrapping_mul(0x0101_0101_0101_0101),
                _ => 0x0000_0001_0000_0002,
            };
            c.g[A0][0] = mkey;
            c.g[A1][0] = key;
            c.g[A2][0] = down as u64;
            c.g[A3][0] = 0;
        });
    }

    // --- UsbKb_CheckLedKey (leaf). -------------------------------------------------------------

    v0_pair!(new_check_led, a_usb_kb_check_led_key);

    #[test]
    fn usb_kb_check_led_key_boundary() {
        run_leaf(new_check_led, 0x003f_67e0, 120, &|c, _r, seed| {
            reset_state(c);
            let down = MISC + 0x40;
            c.bus.write32(down, 0xdead_beef);
            let keys: [u64; 18] = [
                0x90,
                0x14,
                0x91,
                0,
                1,
                0x13,
                0x15,
                0x8f,
                0x92,
                0xffff_ffff,
                0x0000_0001_0000_0090,
                0xffff_ffff_ffff_fff8,
                0x14,
                0x90,
                0x91,
                0x0000_0000_0000_0014,
                0x100,
                0x90,
            ];
            let key = keys[seed as usize % keys.len()];
            let led: u64 = match seed % 5 {
                0 => 0,
                1 => 0xffff_ffff_ffff_00ff,
                2 => 0x1234_5678_9abc_def0,
                3 => (seed as u64).wrapping_mul(0x0101_0101_0101_0101),
                _ => 0x0000_0001_0000_0002,
            };
            c.g[A0][0] = led;
            c.g[A1][0] = key;
            c.g[A2][0] = down as u64;
            c.g[A3][0] = 0;
        });
    }

    // --- UsbKb_TranslateKey. -------------------------------------------------------------------
    // Branches: index shift into the key-code array; both calls receive the same pair pointer,
    // data, arrangement and key code; return value is the gp-relative pair pointer.

    v0_pair!(new_translate, a_usb_kb_translate_key);

    #[test]
    fn usb_kb_translate_key_boundary() {
        run(new_translate, 0x003f_68f0, 120, &|c, r, seed| {
            reset_state(c);
            fill(c, r, KB_DATA, 0x120);
            let data = KB_DATA;
            let index = (seed % 8) as u32;
            let keycode = match seed % 5 {
                0 => 0u16,
                1 => 0x41,
                2 => 0xff,
                3 => 0x100,
                _ => (0x30 + (seed % 20)) as u16,
            };
            c.bus.write16(data + USB_KB_DATA_KEYS + index * 2, keycode);
            set32(c, CFG_LOOKUP_CHAR, seed.wrapping_mul(7) & 0xff);
            set32(c, CFG_RAW_CHAR, seed.wrapping_mul(11) & 0xff);
            let arr = (seed % 3) as u32;
            c.g[A0][0] = sx(data);
            c.g[A1][0] = sx(arr);
            c.g[A2][0] = sx(index);
            c.g[A3][0] = 0;
        });
    }
}

#[cfg(test)]
mod keyboard_tests {
    use super::*;
    use crate::difftest::Rng;
    use crate::login_fakes::*;

    /// The longest directory that leaves room for `USBKB.IRX`, and for `USBD.IRX`.
    const LONGEST: usize = 0xff - 9;

    fn load_modules(c: &mut Cpu, r: &mut Rng, s: &mut Script, seed: u32) {
        // The modules' file names, which the synthetic image does not hold.
        put_text(c, USB_KB_USBD_IRX, b"USBD.IRX");
        put_text(c, USB_KB_USBKB_IRX, b"USBKB.IRX");
        let length = [1, 0x20, LONGEST, 0, LONGEST + 1, 0x300][seed as usize / 6];
        let dir = text(c, 0, &letters(length));
        let with = text(c, 1, &b"maxkbd=2"[..seed as usize % 3 * 4]);
        let mut words = [pointer(r, dir), pointer(r, with)];
        let first = [0, 0, u64::MAX, 7, 1 << 31, 0][seed as usize % 6];
        let second = [0, 1 << 63, 0, 9, 0, 0x7fff_ffff][seed as usize % 6];
        s.answers(SCE_SIF_LOAD_MODULE, &[first, second]);
        if seed == 6 {
            words[1] = 0;
        }
        if matches!(seed, 7 | 8) {
            words[0] = 0;
            words[1] *= u64::from(seed - 7);
        }
        args(c, &words);
    }

    fn load_row(seeds: u32) -> Row {
        const LOAD: u32 = SCE_SIF_LOAD_MODULE;
        Row {
            entry: 0x003f_5da8,
            table: TYPED,
            seeds,
            fixture: load_modules,
            exits: &[
                (&[], Some(0)),
                (&[], Some(u64::MAX)),
                (&[LOAD], Some(u64::MAX)),
                (&[LOAD, LOAD], Some(0)),
                (&[LOAD, LOAD], Some(u64::MAX)),
            ],
        }
    }

    #[test]
    fn usb_kb_load_modules_boundary() {
        check(load_row(24));
    }

    #[test]
    fn a_long_module_path_is_cut() {
        for seed in [24, 27, 30, 33] {
            let (outcome, _) = alone(load_row(36), seed);
            for call in &outcome.calls {
                let mut path = letters([LONGEST + 1, 0x300][(seed as usize - 24) / 6]);
                path.extend(if call.words[1] == 0 {
                    &b"USBD.IRX"[..]
                } else {
                    b"USBKB.IRX"
                });
                path.truncate(0xff);
                assert_eq!(call.lent[0], path);
            }
            assert_eq!(outcome.calls.len(), 2);
        }
    }

    const DATA_AT: u32 = OBJECT;
    /// Every modifier, every lock, neighbours of both, and characters.
    const KEYS: [u64; 22] = [
        0x10,
        0x11,
        0x12,
        0x5b,
        0x5c,
        0xa0,
        0xa1,
        0xa2,
        0xa3,
        0xa4,
        0xa5,
        0x90,
        0x14,
        0x91,
        0x0f,
        0x13,
        0x5a,
        0x9f,
        0xa6,
        0x92,
        0x1_0000_0010,
        0x1_0000_0014,
    ];

    fn is_key_down(c: &mut Cpu, r: &mut Rng, s: &mut Script, seed: u32) {
        let shape = seed / 22;
        let bits = [0, 0xffff_ffff, r.next_u32()][shape as usize % 3];
        c.bus.write32(DATA_AT + USB_KB_DATA_MKEY, bits);
        c.bus.write32(DATA_AT + USB_KB_DATA_LED, bits);
        let index = r.next_u32() % 8;
        let usage = pick(r, &[4, 0x1d, 0x28, 0x59, 0x5a, 0x61, 0x62, 0x58, 0]);
        c.bus.write16(DATA_AT + USB_KB_DATA_KEYS + 2 * index, usage);
        // The table entry that the layout's lookup finds.
        let char = r.next_u32() as u8;
        c.bus.write8(SPARE + 1, char);
        s.always(USB_KB_GET_KEYPAD_ENTRY, sx(SPARE));
        let layout = [0, 1, 1 << 32][seed as usize % 3];
        let mut key = KEYS[seed as usize % 22];
        if shape >= 3 {
            let at = USB_KB_KEY_TABLE + 2 * u32::from(usage) + 1;
            let listed = c.bus.read8(at);
            key = u64::from(if layout != 0 { char } else { listed });
            key |= [0, 0, 1 << 32][shape as usize % 3];
        }
        args(c, &[pointer(r, DATA_AT), layout, u64::from(index), key]);
    }

    #[test]
    fn usb_kb_is_key_down_boundary() {
        check(Row {
            entry: 0x003f_6838,
            table: TYPED,
            seeds: 198,
            fixture: is_key_down,
            exits: &[
                (&[], Some(0)),
                (&[], Some(1)),
                (&[], Some(2)),
                (&[], Some(4)),
                (&[USB_KB_GET_KEYPAD_ENTRY], Some(0)),
                (&[USB_KB_GET_KEYPAD_ENTRY], Some(1)),
            ],
        });
    }
}
