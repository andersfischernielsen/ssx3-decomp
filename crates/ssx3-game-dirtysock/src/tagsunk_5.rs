//! `tagsunk_5` (dirtysock, `src/dirtysock/tagsunk.cpp`), native (`docs/plans/single-loop.md`,
//! cluster n21, list `list-n21-dirtysock-tagsunk-5`): the shared-login memory-card callbacks and
//! request wrappers, the TibExt memory hooks, the USB keyboard reader, the VoIP manager methods,
//! the DSock channel base queries and the network-event deleting destructors/clones.
//!
//! Calls to every other function stay `gcall`/`gcall_lanes` by address (including same-unit
//! functions in the other tagsunk lists) so the call logs match the generated bodies'. Whole
//! 64-bit lanes the old bodies forward are preserved in [`call_lanes`].
//!
//! `ChatEvent_Clone` (0x002680a8) holds its two temporary `cBXString`s as Rust text values
//! (`ssx3_game_bx::bxstring::bx_string_ctor_copy_value` / `bx_string_dtor_value`), no stack
//! objects.
//!
//! Floats: `cDSockChannel_Base_v05` returns the raw `.lit4` word through `FpuF32` (the old body
//! only does `lwc1`). Not reproduced on purpose: cycle charges, stack frames and register saves,
//! the stale `v0` leftovers of void functions whose old epilogue leaves a callee result, event
//! back-edge delivery in the 60 Hz fixtures (native code charges no cycles), and stale argument
//! registers for callees that ignore them. Kernel services: none (all callees here are guest
//! functions).

use crate::buddyapi::guest_text;
use crate::call::{Unwound, gcall};
use crate::events::{deliver_event_here, event_due};
use crate::guest::Addr;
use crate::ps2f::FpuF32;
use crate::tags::write_text;
use crate::tagsunk_2::call_wide;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
#[cfg(test)]
use ssx3_game_base::abi::arg;
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_base::scratch::lend;
use ssx3_game_bx::bxstring as bx;

type R<T> = Result<T, Unwound>;

// --- Guest functions called by address. --------------------------------------------------------

const SLOGIN_MC_GET_PORT_SLOT: u32 = 0x003f_a1d0;
const LIBC_STRCPY: u32 = 0x0041_66f4;
const PS2_MEMCARD_SET_STATE_ERROR: u32 = 0x002c_6ce0;
const MC_REQUEST_READ: u32 = 0x002c_6b50;
const MC_REQUEST_WRITE: u32 = 0x002c_6bd0;
const MC_REQUEST_FLUSH: u32 = 0x002c_6ae0;
const OPERATOR_NEW_NAMED: u32 = 0x0031_7e30;
const EA_MEM_FREE: u32 = 0x0031_7e98;
const OPERATOR_DELETE: u32 = 0x0031_7e50;
const EA_MEM_ALLOC_NAMED: u32 = 0x0031_7d70;
const MEM_FILL: u32 = 0x003e_6448;
const C_BX_STRING_DTOR: u32 = 0x0031_8260;

const USBKB_INIT: u32 = 0x003f_61d0;
const USBKB_DEFAULT_ON_CONNECT: u32 = 0x003f_6358;
const SCE_USBKB_SET_ARRANGEMENT: u32 = 0x0040_c7c0;
const SCE_USBKB_SET_READ_MODE: u32 = 0x0040_d430;
const USBKB_UPDATE: u32 = 0x003f_63f0;
const USBKB_IS_CONNECTED: u32 = 0x003f_6520;
const USBKB_GET_MAX_KEYBOARDS: u32 = 0x003f_6348;
const USBKB_GET_DATA: u32 = 0x003f_64e0;
const USBKB_GET_KEY: u32 = 0x003f_68f0;
const USBKB_IS_KEY_DOWN: u32 = 0x003f_6838;

const VOIP_MAN_CTOR: u32 = 0x0026_6d00;
const VOIP_MAN_DTOR: u32 = 0x0026_6d10;
const VOIP_MAN_STOP: u32 = 0x0026_6df8;
const VOIP_MAN_ACTIVATE: u32 = 0x0026_6e30;
const VOIP_MAN_DEACTIVATE: u32 = 0x0026_6e88;
const VOIP_RPC_START: u32 = 0x003f_6ab8;
const VOIP_RPC_STOP: u32 = 0x003f_6af0;
const VOIP_RPC_TURN_ON: u32 = 0x003f_6b20;
const VOIP_RPC_TURN_OFF: u32 = 0x003f_6b50;
const VOIP_RPC_SET_PARAMS: u32 = 0x003f_6c10;
const VOIP_RPC_GET_STATUS: u32 = 0x003f_6ba0;
const BE_GET_BE: u32 = 0x0014_dc80;
const BE_GET_INTERFACE: u32 = 0x0014_dd58;

// --- Guest data and offsets. -------------------------------------------------------------------

/// `gp+0x2e8`: the card manager; `gp+0x2e4`: the login state word.
const GP_CARD_MANAGER: u32 = 0x2e8;
const GP_LOGIN_STATE: u32 = 0x2e4;
/// `gp+0x304`: the VoIP manager singleton; `gp+0x308`: the voice level.
const GP_VOIP_MANAGER: u32 = 0x304;
const GP_VOICE_LEVEL: u32 = 0x308;

/// The `.lit4` constant at `gp-0x4a5c` read by `cDSockChannel_Base_v05`.
const GP_DSOCK_BASE_TICK: i32 = -0x4a5c;

/// `"\0"`-terminated source of the found save name copied by `McGetFoundName`.
const FOUND_NAME_SOURCE: u32 = 0x0053_7190;
/// The game's option-interface word inspected by `cVoipMan_Start`.
const BE_OPTION_WORD: u32 = 0x0053_5610;

/// `cUsbKeyboard`: eight slots (0x8c bytes each) and the enabled word at `+0x460`.
const USB_KB_SLOT_SIZE: u32 = 0x8c;
const USB_KB_SLOT_COUNT: u32 = 8;
const USB_KB_SLOT_FLAGS: u32 = 0x88;
const USB_KB_ENABLED: u32 = 0x460;
/// `sKbRead`: the LED word at `+0`, the key count at `+8`; each key pair is 2 bytes at `+0`.
const KB_DATA_COUNT: u32 = 8;
/// `cUsbKeyboard` channel offsets inside a slot: key count, read index, key ring.
const USB_CHANNEL_COUNT: u32 = 0x0;
const USB_CHANNEL_READ: u32 = 0x4;
const USB_CHANNEL_RING: u32 = 0x8;

/// Event back-edge heads of `cUsbKeyboard_Update`.
const USB_KB_CONNECT_HEAD: u32 = 0x0026_6938;
const USB_KB_PORT_HEAD: u32 = 0x0026_6990;
const USB_KB_KEY_HEAD: u32 = 0x0026_69e8;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn gp(c: &Cpu, off: u32) -> u32 {
    (c.g[GP][0] as u32).wrapping_add(off)
}

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// Call `target` with up to eight 32-bit argument words (`gcall` semantics) and return the
/// callee's whole 64-bit `v0`.
fn call(c: &mut Cpu, target: u32, args: &[u32]) -> R<u64> {
    gcall(c, target, args)?;
    Ok(c.g[V0][0])
}

/// Call `target` with whole 64-bit lanes in `a0`..`a3`, `t0`..`t3` (missing lanes zero) and return
/// the callee's whole 64-bit `v0`.
fn call_lanes(c: &mut Cpu, target: u32, lanes: &[u64]) -> R<u64> {
    Ok(icall(c, target, &Args::whole_zeroed(lanes, 8))?.v0)
}

// --- Shared-login memory-card callbacks and requests. -----------------------------------------

/// `cSharedLoginMan_McDeletePath(const char* name, int code)` (0x00266240): have the card object
/// delete the file `name`.
pub fn cshared_login_man_mc_delete_path(c: &mut Cpu, name: u32, code: u64) -> R<u64> {
    const FRAME: u32 = 0x90;
    const PATH_AT: u32 = 0x10;
    /// The original has no limit; a longer path is cut where its buffer ends.
    const MAX_PATH: usize = 0x4f;
    const STATE_DELETING: u64 = 0xd;
    // Each record is lent to its call at its place in the old frame. Nobody reads the port and
    // slot that the first call stores.
    lend(c, FRAME, |c, sp| {
        call_wide(c, SLOGIN_MC_GET_PORT_SLOT, [code, sx(sp)])
    })?;
    let mut path = guest_text(c, name);
    path.truncate(MAX_PATH);
    lend(c, FRAME, |c, sp| {
        write_text(c, sp + PATH_AT, &path);
        let card = c.lw(gp(c, GP_CARD_MANAGER));
        call_wide(c, PS2_MEMCARD_SET_STATE_ERROR, [card, sx(sp + PATH_AT)])
    })?;
    let state = gp(c, GP_LOGIN_STATE);
    c.sw(state, STATE_DELETING);
    Ok(STATE_DELETING)
}

fn login_mc_request(c: &mut Cpu, target: u32, status: u32, transfer: Option<(u32, u32)>) -> R<()> {
    let card_at = gp(c, GP_CARD_MANAGER);
    let card = rd32(c, card_at);
    if let Some((buffer, count)) = transfer {
        call(c, target, &[card, buffer, count])?;
    } else {
        call(c, target, &[card])?;
    }
    c.g[V0][0] = status as u64;
    let state_at = gp(c, GP_LOGIN_STATE);
    wr32(c, state_at, status);
    Ok(())
}

/// `cSharedLoginMan_McRead` (0x00266298): read count bytes into buffer
/// and record login state 6.
pub fn c_shared_login_man_mc_read(c: &mut Cpu, buffer: u32, count: u32) -> R<()> {
    login_mc_request(c, MC_REQUEST_READ, 6, Some((buffer, count)))
}

/// `cSharedLoginMan_McWrite` (0x002662c0): write count bytes from buffer
/// and record login state 0xe.
pub fn c_shared_login_man_mc_write(c: &mut Cpu, buffer: u32, count: u32) -> R<()> {
    login_mc_request(c, MC_REQUEST_WRITE, 0xe, Some((buffer, count)))
}

/// `void cSharedLoginMan_McFlush(void)` (0x00266320): request a card flush and record state 7.
pub fn c_shared_login_man_mc_flush(c: &mut Cpu) -> R<()> {
    login_mc_request(c, MC_REQUEST_FLUSH, 7, None)
}

/// `void cSharedLoginMan_McCb_State0F(void)` (0x00266348): set the login state word to 0xf.
pub fn shared_login_man_mc_cb_state_0f(c: &mut Cpu) {
    c.g[V0][0] = 0xf;
    let state_at = gp(c, GP_LOGIN_STATE);
    wr32(c, state_at, 0xf);
}

/// `void cSharedLoginMan_McGetFoundName(char* dst)` (0x00266550): copy the found save name from
/// `0x00537190` to `dst`, set `v1 = 0x10` and record state 0x10.
pub fn c_shared_login_man_mc_get_found_name(c: &mut Cpu, dst: u32) -> R<()> {
    call(c, LIBC_STRCPY, &[dst, FOUND_NAME_SOURCE])?;
    c.g[V1][0] = 0x10;
    let state_at = gp(c, GP_LOGIN_STATE);
    wr32(c, state_at, 0x10);
    Ok(())
}

// --- TibExt memory hooks. ---------------------------------------------------------------------

/// `void* TibExtMemAlloc(int unused, int size, int kind, int unused2)` (0x00266728): allocate
/// `size + 0x400` bytes tagged 0x23000000 when `kind == 0x20` (whole 64-bit compare), otherwise
/// 0x20000000; returns the callee's whole `v0`.
pub fn tib_ext_mem_alloc(c: &mut Cpu, _unused: u32, size: u32, kind: u64, _unused2: u32) -> R<u64> {
    let bytes = sx(size.wrapping_add(0x400));
    let tag = if (kind ^ 0x20) != 0 {
        0x2000_0000u64
    } else {
        0x2300_0000u64
    };
    let name = sx(0x0048_1080);
    call_lanes(c, OPERATOR_NEW_NAMED, &[bytes, name, tag, 0])
}

/// `void TibExtMemFree(void* unused, void* p)` (0x00266760): free `p` when it is not null (whole
/// 64-bit check and lane).
pub fn tib_ext_mem_free(c: &mut Cpu, _unused: u32, p: u64) -> R<()> {
    if p != 0 {
        call_lanes(c, EA_MEM_FREE, &[p])?;
    }
    Ok(())
}

// --- USB keyboard reader. ---------------------------------------------------------------------

/// `cUsbKeyboard* cUsbKeyboard_ctor(cUsbKeyboard* self)` (0x002667e8): clear the enabled word,
/// call `kbReader_init(0, 0, buffers, setupKeyboard, 0)` (the 5th argument in `t0`), set enabled
/// when it returns non-negative (whole 64-bit test), clear the 0x460 bytes of slots and return
/// `self` (whole register).
pub fn c_usb_keyboard_ctor(c: &mut Cpu, this: u64) -> R<u64> {
    let low = this as u32;
    wr32(c, low.wrapping_add(USB_KB_ENABLED), 0);
    let init = call_lanes(c, USBKB_INIT, &[0, 0, 0x0053_71d0, 0x0026_68a8, 0])?;
    if (init as i64) >= 0 {
        wr32(c, low.wrapping_add(USB_KB_ENABLED), 1);
    }
    call_lanes(c, MEM_FILL, &[this, 0, 0x460])?;
    Ok(this)
}

/// `void usbkeyboard_setupKeyboard(int keyboard, int on)` (0x002668a8): forward both arguments to
/// `kbReader_defaultOnConnect`, then set the keyboard's arrangement and read mode to 0.
pub fn usb_keyboard_on_connect(c: &mut Cpu, keyboard: u64, on: u64) -> R<()> {
    call_lanes(c, USBKB_DEFAULT_ON_CONNECT, &[keyboard, on])?;
    call_lanes(c, SCE_USBKB_SET_ARRANGEMENT, &[keyboard, 0])?;
    call_lanes(c, SCE_USBKB_SET_READ_MODE, &[keyboard, 0])?;
    Ok(())
}

/// One connected keyboard port's new data (the inner body of `cUsbKeyboard_Update`): append
/// every non-empty key pair to its 64-entry ring, then refresh bit 4 from key 0x10 and bits
/// 1..3 from bit 0 of the read block's first word.
fn usb_keyboard_read_port(c: &mut Cpu, this: u32, port: u32, data: u32) -> R<()> {
    if (c.lw(data.wrapping_add(KB_DATA_COUNT)) as i64) > 0 {
        let mut k: u32 = 0;
        loop {
            let key_raw = call(c, USBKB_GET_KEY, &[data, 0, k])?;
            let key_ptr = key_raw as u32;
            let first = c.lbu(key_ptr);
            let mut store = first != 0;
            if !store {
                let second = c.lbu(key_ptr.wrapping_add(1));
                if second != 0 {
                    store = true;
                }
            }
            if store {
                let slot_off = (port as i32).wrapping_mul(USB_KB_SLOT_SIZE as i32) as u32;
                let count_at = this.wrapping_add(slot_off).wrapping_add(USB_CHANNEL_COUNT);
                let start_at = this.wrapping_add(slot_off).wrapping_add(USB_CHANNEL_READ);
                let count_i = c.lw(count_at) as i64;
                let start_i = c.lw(start_at) as i64;
                let count_u = count_i as u32;
                let start_u = start_i as u32;
                let nonneg = -1i64 < count_i;
                let base = if nonneg {
                    count_u
                } else {
                    count_u.wrapping_add(0x3f)
                };
                let q = ((base as i32) >> 6) as u32;
                let rounded = q.wrapping_shl(6);
                let idx = count_u.wrapping_sub(rounded);
                let ring_byte_off = idx.wrapping_shl(1);
                let room = (sx(count_u.wrapping_sub(start_u)) as i64) < 64;
                if !room {
                    wr32(c, start_at, start_u.wrapping_add(1));
                }
                let first_now = c.lbu(key_ptr);
                let addr0 = this
                    .wrapping_add(slot_off)
                    .wrapping_add(USB_CHANNEL_RING)
                    .wrapping_add(ring_byte_off);
                c.sb(addr0, first_now);
                let second_now = c.lbu(key_ptr.wrapping_add(1));
                let addr1 = this
                    .wrapping_add(slot_off)
                    .wrapping_add(USB_CHANNEL_RING + 1)
                    .wrapping_add(ring_byte_off);
                c.sb(addr1, second_now);
                let count_now = c.lw(count_at) as u32;
                wr32(c, count_at, count_now.wrapping_add(1));
            }
            k = sx(k.wrapping_add(1)) as u32;
            let len_now = c.lw(data.wrapping_add(KB_DATA_COUNT)) as i64;
            let more = (sx(k) as i64) < len_now;
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, USB_KB_KEY_HEAD);
            }
        }
    }

    let held = call(c, USBKB_IS_KEY_DOWN, &[data, 0, 0, 0x10])?;
    let slot_off = (port as i32).wrapping_mul(USB_KB_SLOT_SIZE as i32) as u32;
    let flags_at = this.wrapping_add(slot_off).wrapping_add(USB_KB_SLOT_FLAGS);
    let flags_now = c.lw(flags_at) as u32;
    if held == 0 {
        wr32(c, flags_at, flags_now & 0xffff_ffef);
    } else {
        wr32(c, flags_at, flags_now | 0x10);
    }

    // Bits 2, 3 and 1 from bit 0 of the read block's LED word.
    let data0 = c.lw(data) as u32;
    let mut flags = c.lw(flags_at) as u32;
    flags = (flags & !0x4) | ((data0 & 1) << 2);
    wr32(c, flags_at, flags);
    let data1 = c.lw(data) as u32;
    flags = (flags & !0x8) | ((data1 & 1) << 3);
    wr32(c, flags_at, flags);
    let data2 = c.lw(data) as u32;
    flags = (flags & !0x2) | ((data2 & 1) << 1);
    wr32(c, flags_at, flags);
    Ok(())
}

/// `void cUsbKeyboard_Update(cUsbKeyboard* self)` (0x002668e8): when enabled, poll the keyboard
/// library, refresh each of the eight slots' connected bit (clearing a disconnected slot's
/// flags), then for each active port below the connect count take its read block, queue its
/// non-empty key pairs in the 64-entry ring (advancing `mRead` when 64 are waiting), and refresh
/// the held/LED flags.
pub fn usb_keyboard_update(c: &mut Cpu, this: u32) -> R<()> {
    if c.lw(this.wrapping_add(USB_KB_ENABLED)) == 0 {
        return Ok(());
    }
    call_lanes(c, USBKB_UPDATE, &[])?;

    let mut i: u32 = 0;
    let mut slot = this;
    loop {
        let conn = call(c, USBKB_IS_CONNECTED, &[i])?;
        let active = ((conn ^ 1) < 1) as u64;
        let flags_at = slot.wrapping_add(USB_KB_SLOT_FLAGS);
        let flags = (c.lw(flags_at) & 0xffff_ffff_ffff_fffe) | active;
        let low = flags & 1;
        wr32(c, flags_at, flags as u32);
        if low == 0 {
            wr32(c, flags_at, 0);
        }
        i = sx(i.wrapping_add(1)) as u32;
        slot = slot.wrapping_add(USB_KB_SLOT_SIZE);
        let more = (sx(i) as i64) < USB_KB_SLOT_COUNT as i64;
        if !more {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, USB_KB_CONNECT_HEAD);
        }
    }

    let max_raw = call(c, USBKB_GET_MAX_KEYBOARDS, &[])?;
    if (max_raw as i64) <= 0 {
        return Ok(());
    }
    let max_low = max_raw as u32;
    let limit = sx(max_low) as i64;
    let mut port: u32 = 0;
    loop {
        let slot_off = (port as i32).wrapping_mul(USB_KB_SLOT_SIZE as i32) as u32;
        let slot_addr = this.wrapping_add(slot_off);
        let next_port = sx(port.wrapping_add(1)) as u32;
        let flags_bit = c.lw(slot_addr.wrapping_add(USB_KB_SLOT_FLAGS)) & 1;
        if flags_bit == 0 {
            port = next_port;
        } else {
            let data_raw = call(c, USBKB_GET_DATA, &[port])?;
            if data_raw == 0 {
                port = next_port;
            } else {
                usb_keyboard_read_port(c, this, port, data_raw as u32)?;
                port = next_port;
            }
        }
        let more = (sx(port) as i64) < limit;
        if !more {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, USB_KB_PORT_HEAD);
        }
    }
    Ok(())
}

/// `int cUsbKeyboard_GetKey(cUsbKeyboard* kb, int ch, int* key, int* mod)` (0x00266ba8): pop the
/// next queued key pair of channel `ch`; initialise both outputs to -1, overwrite them only when
/// the pair's byte is non-zero, advance the read index, and return 1 when a pair was popped, 0
/// otherwise.
pub fn c_usb_keyboard_get_key(c: &mut Cpu, kb: u32, ch: i64, key_out: u32, mod_out: u32) -> R<u64> {
    wr32(c, key_out, 0xffff_ffff);
    wr32(c, mod_out, 0xffff_ffff);
    if c.lw(kb.wrapping_add(USB_KB_ENABLED)) == 0 {
        return Ok(0);
    }
    let max = call(c, USBKB_GET_MAX_KEYBOARDS, &[])? as i64;
    if !(ch < max) {
        return Ok(0);
    }
    let off = (ch as u32 as i32).wrapping_mul(USB_KB_SLOT_SIZE as i32) as u32;
    let chan = kb.wrapping_add(off);
    let read_at = chan.wrapping_add(USB_CHANNEL_READ);
    let count_at = chan.wrapping_add(USB_CHANNEL_COUNT);
    let read_i = c.lw(read_at) as i64;
    let count_i = c.lw(count_at) as i64;
    let queued = read_i < count_i;
    let nonneg = -1i64 < read_i;
    if !queued {
        return Ok(0);
    }
    let read_u = read_i as u32;
    let base = if nonneg {
        read_u
    } else {
        read_u.wrapping_add(0x3f)
    };
    let q = ((base as i32) >> 6) as u32;
    let rounded = q.wrapping_shl(6);
    let idx = read_u.wrapping_sub(rounded);
    let ring_off = off.wrapping_add(idx.wrapping_shl(1));
    let char_addr = kb.wrapping_add(USB_CHANNEL_RING).wrapping_add(ring_off);
    let raw_addr = kb.wrapping_add(USB_CHANNEL_RING + 1).wrapping_add(ring_off);
    let first = c.lbu(char_addr);
    if first != 0 {
        wr32(c, key_out, first as u32);
    }
    let second = c.lbu(raw_addr);
    if second != 0 {
        wr32(c, mod_out, second as u32);
    }
    let read_now = c.lw(read_at) as u32;
    wr32(c, read_at, read_now.wrapping_add(1));
    Ok(1)
}

// --- VoIP manager. ----------------------------------------------------------------------------

/// `void* cVoipMan_Create(void)` (0x00266ca0): allocate 8 bytes tagged `0x4810a0` and construct
/// the VoIP manager, store it at `gp+0x304` and return the constructor's whole `v0`.
pub fn c_voip_man_create(c: &mut Cpu) -> R<u64> {
    let alloc = call_lanes(c, EA_MEM_ALLOC_NAMED, &[8, 0x0048_10a0, 0x2000_0000, 0])?;
    let ctor = call_lanes(c, VOIP_MAN_CTOR, &[alloc])?;
    let at = gp(c, GP_VOIP_MANAGER);
    wr32(c, at, ctor as u32);
    Ok(ctor)
}

/// `void cVoipMan_Destroy(void)` (0x00266cd8): destruct the manager at `gp+0x304` with flags 3
/// and clear the singleton when present.
pub fn c_voip_man_destroy(c: &mut Cpu) -> R<()> {
    let at = gp(c, GP_VOIP_MANAGER);
    let p = rd32(c, at);
    if p != 0 {
        call_lanes(c, VOIP_MAN_DTOR, &[sx(p), 3])?;
        let at = gp(c, GP_VOIP_MANAGER);
        wr32(c, at, 0);
    }
    Ok(())
}

/// `void cVoipMan_dtor(cVoipMan* self, int flags)` (0x00266d10): stop the manager, then delete it
/// through `operator delete` when bit 0 of `flags` is set.
pub fn voip_man_dtor(c: &mut Cpu, this: u64, flags: u64) -> R<()> {
    call_lanes(c, VOIP_MAN_STOP, &[this])?;
    if (flags & 1) != 0 {
        call_lanes(c, OPERATOR_DELETE, &[this])?;
    }
    Ok(())
}

/// `void cVoipMan_Start(cVoipMan* self, unsigned peer)` (0x00266d58): when not connected, start
/// the RPC session on ports 6000/6000, record connected, push the voice level and 85, then either
/// deactivate when the level is below 10 or (when bit 18 of the option word is set) activate.
pub fn c_voip_man_start(c: &mut Cpu, this: u64, peer: u64) -> R<()> {
    let low = this as u32;
    let connected = c.lw(low);
    if connected != 0 {
        c.g[V0][0] = connected;
        return Ok(());
    }
    call_lanes(c, VOIP_RPC_START, &[peer, 0x1770, 0x1770])?;
    let level_at = gp(c, GP_VOICE_LEVEL);
    let level_word = c.lw(level_at);
    wr32(c, low, 1);
    call_lanes(c, VOIP_RPC_SET_PARAMS, &[level_word, 0x55])?;
    let level_at = gp(c, GP_VOICE_LEVEL);
    let level = c.lw(level_at) as i64;
    if level < 10 {
        call_lanes(c, VOIP_MAN_DEACTIVATE, &[this])?;
        return Ok(());
    }
    let be = call_lanes(c, BE_GET_BE, &[])?;
    call_lanes(c, BE_GET_INTERFACE, &[be, 4])?;
    let word = rd32(c, BE_OPTION_WORD);
    let bit = ((word as i32) >> 18) & 1;
    c.g[V0][0] = bit as u64;
    if bit != 0 {
        call_lanes(c, VOIP_MAN_ACTIVATE, &[this])?;
    }
    Ok(())
}

/// `void cVoipMan_Stop(cVoipMan* self)` (0x00266df8): stop the RPC session and clear the
/// connected word when connected.
pub fn c_voip_man_stop(c: &mut Cpu, this: u64) -> R<()> {
    let low = this as u32;
    if c.lw(low) == 0 {
        c.g[V0][0] = 0;
        return Ok(());
    }
    call_lanes(c, VOIP_RPC_STOP, &[this])?;
    wr32(c, low, 0);
    Ok(())
}

/// `void cVoipMan_Activate(cVoipMan* self)` (0x00266e30): when connected, voice off and the
/// voice level at least 10, turn the voice on and record `voiceOn = 1`.
pub fn c_voip_man_activate(c: &mut Cpu, this: u64) -> R<()> {
    let low = this as u32;
    if c.lw(low) == 0 {
        c.g[V0][0] = 0;
        return Ok(());
    }
    let on = c.lw(low.wrapping_add(4));
    if on != 0 {
        c.g[V0][0] = on;
        return Ok(());
    }
    let level_at = gp(c, GP_VOICE_LEVEL);
    let level = c.lw(level_at);
    let below = ((level as i64) < 10) as u64;
    c.g[V0][0] = below;
    if below != 0 {
        return Ok(());
    }
    call_lanes(c, VOIP_RPC_TURN_ON, &[this])?;
    wr32(c, low.wrapping_add(4), 1);
    c.g[V0][0] = 1;
    Ok(())
}

/// `void cVoipMan_Deactivate(cVoipMan* self)` (0x00266e88): when connected and voice on, turn
/// the voice off and clear the voice-on word.
pub fn voip_man_deactivate(c: &mut Cpu, this: u64) -> R<()> {
    let low = this as u32;
    let connected = c.lw(low);
    if connected == 0 {
        c.g[V0][0] = 0;
        return Ok(());
    }
    let on = c.lw(low.wrapping_add(4));
    if on == 0 {
        c.g[V0][0] = on;
        return Ok(());
    }
    call_lanes(c, VOIP_RPC_TURN_OFF, &[this])?;
    wr32(c, low.wrapping_add(4), 0);
    Ok(())
}

/// `void cVoipMan_SetVolume(cVoipMan* self, int level, int maxLevel)` (0x00266f58): push the
/// level and maximum to the RPC layer when connected, and always store the level in
/// `gp+0x308`.
pub fn c_voip_man_set_volume(c: &mut Cpu, this: u32, level: u64, max_level: u64) -> R<()> {
    let connected = c.lw(this);
    if connected != 0 {
        call_lanes(c, VOIP_RPC_SET_PARAMS, &[level, max_level])?;
    }
    let level_at = gp(c, GP_VOICE_LEVEL);
    wr32(c, level_at, level as u32);
    Ok(())
}

/// `void cVoipMan_GetStatus(cVoipMan* self, void* outLevel, void* outMax)` (0x00266f90): when
/// connected, read the two words through the RPC layer passing both whole pointer lanes.
pub fn c_voip_man_get_status(c: &mut Cpu, this: u32, out_level: u64, out_max: u64) -> R<()> {
    voip_status(c, this, Some((out_level, out_max))).map(|_| ())
}

/// `cVoipMan_GetStatus` as an owned pair `(level, max)`: `None` when the manager is not
/// connected (nothing is read, the old body wrote nothing). The RPC layer is register-level and
/// writes through pointers, so the two words are lent on the stack (a real boundary).
pub fn c_voip_man_get_status_value(c: &mut Cpu, this: u32) -> R<Option<(u32, u32)>> {
    voip_status(c, this, None)
}

/// The shared body of both forms: with `Some(pointers)` the RPC gets the caller's whole lanes;
/// with `None` it gets a lent pair that is read back.
fn voip_status(c: &mut Cpu, this: u32, out: Option<(u64, u64)>) -> R<Option<(u32, u32)>> {
    if c.lw(this) == 0 {
        return Ok(None);
    }
    if let Some((level, max)) = out {
        call_lanes(c, VOIP_RPC_GET_STATUS, &[level, max])?;
        return Ok(None);
    }
    let pair = lend(c, 0x10, |c, base| -> R<(u32, u32)> {
        c.sw(base, 0);
        c.sw(base + 4, 0);
        call_lanes(c, VOIP_RPC_GET_STATUS, &[sx(base), sx(base + 4)])?;
        Ok((c.lw(base) as u32, c.lw(base + 4) as u32))
    })?;
    Ok(Some(pair))
}

// --- DSock channel queries. --------------------------------------------------------------------

/// `float cDSockChannel_Base_v05(void)` (0x00267dd8): the `.lit4` constant at `gp-0x4a5c`,
/// returned through `f0` (raw PS2 float bits).
pub fn dsock_channel_base_v05(c: &mut Cpu) -> FpuF32 {
    let at = gp(c, GP_DSOCK_BASE_TICK as u32);
    Addr(at).read_fpu(c)
}

/// `int cDSockChannel_IsConnected(cDSockChannel* this)` (0x00267e00): whether the state word at
/// `this+0xc` is 2 (whole 64-bit load after `lw` sign-extension, compared unsigned against 1).
pub fn dsock_channel_is_connected(c: &mut Cpu, this: u32) -> u64 {
    let v = c.lw(this.wrapping_add(0xc)) ^ 2;
    (v < 1) as u64
}

// --- Network event destructors and clones. ----------------------------------------------------

/// Shared deleting-destructor shape: republish `0x004812b0` at `this+4`, then delete `this` when
/// bit 0 of `flags` is set.
fn deleting_dtor(c: &mut Cpu, this: u64, flags: u64) -> R<()> {
    c.g[V0][0] = sx(0x0048_12b0);
    wr32(c, (this as u32).wrapping_add(4), 0x0048_12b0);
    if (flags & 1) != 0 {
        call_lanes(c, OPERATOR_DELETE, &[this])?;
    }
    Ok(())
}

/// `void NetEvent_dtor(NetEvent* self, int flags)` (0x00267e18).
pub fn net_event_dtor(c: &mut Cpu, this: u64, flags: u64) -> R<()> {
    deleting_dtor(c, this, flags)
}

/// `void NetEvent102_dtor(NetEvent102* self, int flags)` (0x00267e98).
pub fn net_event102_dtor(c: &mut Cpu, this: u64, flags: u64) -> R<()> {
    deleting_dtor(c, this, flags)
}

/// `void NetEvent102Base_dtor(NetEvent102Base* self, int flags)` (0x00267f28).
pub fn net_event102_base_dtor(c: &mut Cpu, this: u64, flags: u64) -> R<()> {
    deleting_dtor(c, this, flags)
}

/// `void NetErrorEvent_dtor(NetErrorEvent* self, int flags)` (0x00267fb8).
pub fn net_error_event_dtor(c: &mut Cpu, this: u64, flags: u64) -> R<()> {
    deleting_dtor(c, this, flags)
}

/// `NetEvent* NetEvent_Clone(NetEvent* self)` (0x00267e48): allocate 8 bytes tagged `0x480488`,
/// copy the source's first word and set the class vtable `0x004812b0`; returns the allocation
/// (whole `v0`).
pub fn net_event_clone(c: &mut Cpu, this: u32) -> R<u64> {
    let alloc = call_lanes(c, EA_MEM_ALLOC_NAMED, &[8, 0x0048_0488, 0x2000_0000, 0])?;
    let src = c.lw(this);
    let ptr = alloc as u32;
    wr32(c, ptr.wrapping_add(4), 0x0048_12b0);
    wr32(c, ptr, src as u32);
    Ok(alloc)
}

fn event_clone(c: &mut Cpu, this: u32, word: u32, vt: u32) -> R<u64> {
    let alloc = call_lanes(c, EA_MEM_ALLOC_NAMED, &[0xc, 0x0048_0488, 0x2000_0000, 0])?;
    let src = c.lw(this.wrapping_add(8));
    let ptr = alloc as u32;
    wr32(c, ptr, word);
    wr32(c, ptr.wrapping_add(4), vt);
    wr32(c, ptr.wrapping_add(8), src as u32);
    Ok(alloc)
}

/// `NetEvent102* NetEvent102_Clone(NetEvent102* self)` (0x00267ec8).
pub fn net_event102_clone(c: &mut Cpu, this: u32) -> R<u64> {
    event_clone(c, this, 0x102, 0x0048_1290)
}

/// `NetEvent102Base* NetEvent102Base_Clone(NetEvent* self)` (0x00267f58).
pub fn net_event102_base_clone(c: &mut Cpu, this: u32) -> R<u64> {
    event_clone(c, this, 0x102, 0x0048_1290)
}

/// `NetErrorEvent* NetErrorEvent_Clone(NetErrorEvent* self)` (0x00267fe8).
pub fn net_error_event_clone(c: &mut Cpu, this: u32) -> R<u64> {
    event_clone(c, this, 0x116, 0x0048_1250)
}

/// `void ChatEvent_dtor(ChatEvent* self, int flags)` (0x00268048): destroy the two strings at
/// `+0xc` and `+8` (in that order), republish `0x004812b0` at `+4`, and delete when owned.
pub fn chat_event_dtor(c: &mut Cpu, this: u64, flags: u64) -> R<()> {
    let low = this as u32;
    call_lanes(c, C_BX_STRING_DTOR, &[sx(low.wrapping_add(0xc)), 2])?;
    call_lanes(c, C_BX_STRING_DTOR, &[sx(low.wrapping_add(8)), 2])?;
    c.g[V0][0] = sx(0x0048_12b0);
    wr32(c, low.wrapping_add(4), 0x0048_12b0);
    if (flags & 1) != 0 {
        call_lanes(c, OPERATOR_DELETE, &[this])?;
    }
    Ok(())
}

/// `NetEvent* ChatEvent_Clone(const ChatEvent* self)` (0x002680a8): a new 0x10-byte event with
/// code `0xde`, the chat vtable and copies of the two strings at `+8` and `+0xc`. The strings are
/// copied through two temporaries (Rust text values) that are released afterwards. Answers the
/// whole allocator `v0`.
pub fn chat_event_clone(c: &mut Cpu, this: u32) -> R<u64> {
    let alloc = call_lanes(c, EA_MEM_ALLOC_NAMED, &[0x10, 0x0048_0498, 0x2000_0000, 0])?;
    let ptr = alloc as u32;
    let first = rd32(c, this.wrapping_add(8));
    let temp0 = bx::bx_string_ctor_copy_value(c, first)?;
    let second = rd32(c, this.wrapping_add(0xc));
    let temp1 = bx::bx_string_ctor_copy_value(c, second)?;
    wr32(c, ptr.wrapping_add(4), 0x0048_1230);
    wr32(c, ptr, 0xde);
    let copy0 = bx::bx_string_ctor_copy_value(c, temp0)?;
    wr32(c, ptr.wrapping_add(8), copy0);
    let copy1 = bx::bx_string_ctor_copy_value(c, temp1)?;
    wr32(c, ptr.wrapping_add(0xc), copy1);
    bx::bx_string_dtor_value(c, temp0)?;
    bx::bx_string_dtor_value(c, temp1)?;
    Ok(alloc)
}

/// `void NetEventE2_dtor(self, flags)` (0x00268158): destroy the string at `+8`, republish
/// `0x004812b0` at `+4`, and delete when owned.
pub fn net_event_e2_dtor(c: &mut Cpu, this: u64, flags: u64) -> R<()> {
    let low = this as u32;
    call_lanes(c, C_BX_STRING_DTOR, &[sx(low.wrapping_add(8)), 2])?;
    c.g[V0][0] = sx(0x0048_12b0);
    wr32(c, low.wrapping_add(4), 0x0048_12b0);
    if (flags & 1) != 0 {
        call_lanes(c, OPERATOR_DELETE, &[this])?;
    }
    Ok(())
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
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

fn a_cshared_login_man_mc_delete_path(c: &mut Cpu) {
    adapt(c, e_cshared_login_man_mc_delete_path)
}

fn e_cshared_login_man_mc_delete_path(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(cshared_login_man_mc_delete_path(
        c,
        a.w(0),
        a.d(1),
    )?))
}

fn a_c_shared_login_man_mc_read(c: &mut Cpu) {
    adapt(c, e_c_shared_login_man_mc_read)
}

fn e_c_shared_login_man_mc_read(c: &mut Cpu, a: &Args) -> Done {
    c_shared_login_man_mc_read(c, a.w(1), a.w(2))?;
    Ok(Out::VOID)
}

fn a_c_shared_login_man_mc_write(c: &mut Cpu) {
    adapt(c, e_c_shared_login_man_mc_write)
}

fn e_c_shared_login_man_mc_write(c: &mut Cpu, a: &Args) -> Done {
    c_shared_login_man_mc_write(c, a.w(1), a.w(2))?;
    Ok(Out::VOID)
}

fn a_c_shared_login_man_mc_flush(c: &mut Cpu) {
    adapt(c, e_c_shared_login_man_mc_flush)
}

fn e_c_shared_login_man_mc_flush(c: &mut Cpu, _: &Args) -> Done {
    c_shared_login_man_mc_flush(c)?;
    Ok(Out::VOID)
}

fn a_shared_login_man_mc_cb_state_0f(c: &mut Cpu) {
    let ra = c.g[RA][0];
    shared_login_man_mc_cb_state_0f(c);
    done_void(c, ra, Ok(()));
}

fn a_c_shared_login_man_mc_get_found_name(c: &mut Cpu) {
    adapt(c, e_c_shared_login_man_mc_get_found_name)
}

fn e_c_shared_login_man_mc_get_found_name(c: &mut Cpu, a: &Args) -> Done {
    c_shared_login_man_mc_get_found_name(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_tib_ext_mem_alloc(c: &mut Cpu) {
    adapt(c, e_tib_ext_mem_alloc)
}

fn e_tib_ext_mem_alloc(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(tib_ext_mem_alloc(
        c,
        a.w(0),
        a.w(1),
        a.d(2),
        a.w(3),
    )?))
}

fn a_tib_ext_mem_free(c: &mut Cpu) {
    adapt(c, e_tib_ext_mem_free)
}

fn e_tib_ext_mem_free(c: &mut Cpu, a: &Args) -> Done {
    tib_ext_mem_free(c, a.w(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_c_usb_keyboard_ctor(c: &mut Cpu) {
    adapt(c, e_c_usb_keyboard_ctor)
}

fn e_c_usb_keyboard_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(c_usb_keyboard_ctor(c, a.d(0))?))
}

fn a_usb_keyboard_on_connect(c: &mut Cpu) {
    adapt(c, e_usb_keyboard_on_connect)
}

fn e_usb_keyboard_on_connect(c: &mut Cpu, a: &Args) -> Done {
    usb_keyboard_on_connect(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_usb_keyboard_update(c: &mut Cpu) {
    adapt(c, e_usb_keyboard_update)
}

fn e_usb_keyboard_update(c: &mut Cpu, a: &Args) -> Done {
    usb_keyboard_update(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_c_usb_keyboard_get_key(c: &mut Cpu) {
    adapt(c, e_c_usb_keyboard_get_key)
}

fn e_c_usb_keyboard_get_key(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(c_usb_keyboard_get_key(
        c,
        a.w(0),
        a.d(1) as i64,
        a.w(2),
        a.w(3),
    )?))
}

fn a_c_voip_man_create(c: &mut Cpu) {
    adapt(c, e_c_voip_man_create)
}

fn e_c_voip_man_create(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::raw(c_voip_man_create(c)?))
}

fn a_c_voip_man_destroy(c: &mut Cpu) {
    adapt(c, e_c_voip_man_destroy)
}

fn e_c_voip_man_destroy(c: &mut Cpu, _: &Args) -> Done {
    c_voip_man_destroy(c)?;
    Ok(Out::VOID)
}

fn a_voip_man_dtor(c: &mut Cpu) {
    adapt(c, e_voip_man_dtor)
}

fn e_voip_man_dtor(c: &mut Cpu, a: &Args) -> Done {
    voip_man_dtor(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_c_voip_man_start(c: &mut Cpu) {
    adapt(c, e_c_voip_man_start)
}

fn e_c_voip_man_start(c: &mut Cpu, a: &Args) -> Done {
    c_voip_man_start(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_c_voip_man_stop(c: &mut Cpu) {
    adapt(c, e_c_voip_man_stop)
}

fn e_c_voip_man_stop(c: &mut Cpu, a: &Args) -> Done {
    c_voip_man_stop(c, a.d(0))?;
    Ok(Out::VOID)
}

fn a_c_voip_man_activate(c: &mut Cpu) {
    adapt(c, e_c_voip_man_activate)
}

fn e_c_voip_man_activate(c: &mut Cpu, a: &Args) -> Done {
    c_voip_man_activate(c, a.d(0))?;
    Ok(Out::VOID)
}

fn a_voip_man_deactivate(c: &mut Cpu) {
    adapt(c, e_voip_man_deactivate)
}

fn e_voip_man_deactivate(c: &mut Cpu, a: &Args) -> Done {
    voip_man_deactivate(c, a.d(0))?;
    Ok(Out::VOID)
}

fn a_c_voip_man_set_volume(c: &mut Cpu) {
    adapt(c, e_c_voip_man_set_volume)
}

fn e_c_voip_man_set_volume(c: &mut Cpu, a: &Args) -> Done {
    c_voip_man_set_volume(c, a.w(0), a.d(1), a.d(2))?;
    Ok(Out::VOID)
}

fn a_c_voip_man_get_status(c: &mut Cpu) {
    adapt(c, e_c_voip_man_get_status)
}

fn e_c_voip_man_get_status(c: &mut Cpu, a: &Args) -> Done {
    c_voip_man_get_status(c, a.w(0), a.d(1), a.d(2))?;
    Ok(Out::VOID)
}

fn a_dsock_channel_base_v05(c: &mut Cpu) {
    adapt(c, e_dsock_channel_base_v05)
}

fn e_dsock_channel_base_v05(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::fpu(dsock_channel_base_v05(c)))
}

fn a_dsock_channel_is_connected(c: &mut Cpu) {
    adapt(c, e_dsock_channel_is_connected)
}

fn e_dsock_channel_is_connected(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(dsock_channel_is_connected(c, a.w(0))))
}

fn a_net_event_dtor(c: &mut Cpu) {
    adapt(c, e_net_event_dtor)
}

fn e_net_event_dtor(c: &mut Cpu, a: &Args) -> Done {
    net_event_dtor(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_net_event_clone(c: &mut Cpu) {
    adapt(c, e_net_event_clone)
}

fn e_net_event_clone(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(net_event_clone(c, a.w(0))?))
}

fn a_net_event102_dtor(c: &mut Cpu) {
    adapt(c, e_net_event102_dtor)
}

fn e_net_event102_dtor(c: &mut Cpu, a: &Args) -> Done {
    net_event102_dtor(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_net_event102_clone(c: &mut Cpu) {
    adapt(c, e_net_event102_clone)
}

fn e_net_event102_clone(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(net_event102_clone(c, a.w(0))?))
}

fn a_net_event102_base_dtor(c: &mut Cpu) {
    adapt(c, e_net_event102_base_dtor)
}

fn e_net_event102_base_dtor(c: &mut Cpu, a: &Args) -> Done {
    net_event102_base_dtor(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_net_event102_base_clone(c: &mut Cpu) {
    adapt(c, e_net_event102_base_clone)
}

fn e_net_event102_base_clone(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(net_event102_base_clone(c, a.w(0))?))
}

fn a_net_error_event_dtor(c: &mut Cpu) {
    adapt(c, e_net_error_event_dtor)
}

fn e_net_error_event_dtor(c: &mut Cpu, a: &Args) -> Done {
    net_error_event_dtor(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_net_error_event_clone(c: &mut Cpu) {
    adapt(c, e_net_error_event_clone)
}

fn e_net_error_event_clone(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(net_error_event_clone(c, a.w(0))?))
}

fn a_chat_event_dtor(c: &mut Cpu) {
    adapt(c, e_chat_event_dtor)
}

fn e_chat_event_dtor(c: &mut Cpu, a: &Args) -> Done {
    chat_event_dtor(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_chat_event_clone(c: &mut Cpu) {
    adapt(c, e_chat_event_clone)
}

fn e_chat_event_clone(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(chat_event_clone(c, a.w(0))?))
}

fn a_net_event_e2_dtor(c: &mut Cpu) {
    adapt(c, e_net_event_e2_dtor)
}

fn e_net_event_e2_dtor(c: &mut Cpu, a: &Args) -> Done {
    net_event_e2_dtor(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, adapter, name).
/// cUsbKeyboard_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_c_usb_keyboard_ctor(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002667e8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_c_usb_keyboard_ctor)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [ssx3_ee_rt::cpu::sx(x0), 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = c_usb_keyboard_ctor(c, ssx3_ee_rt::cpu::sx(x0));
        done_u64(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// cVoipMan_Activate called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_c_voip_man_activate(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00266e30;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_c_voip_man_activate)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [ssx3_ee_rt::cpu::sx(x0), 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = c_voip_man_activate(c, ssx3_ee_rt::cpu::sx(x0));
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// cVoipMan_Deactivate called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_voip_man_deactivate(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00266e88;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_voip_man_deactivate)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [ssx3_ee_rt::cpu::sx(x0), 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = voip_man_deactivate(c, ssx3_ee_rt::cpu::sx(x0));
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// cVoipMan_Stop called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_c_voip_man_stop(c: &mut Cpu, x0: u32) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00266df8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_c_voip_man_stop)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [ssx3_ee_rt::cpu::sx(x0), 0, 0, 0, 0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = c_voip_man_stop(c, ssx3_ee_rt::cpu::sx(x0));
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0026_6240,
        a_cshared_login_man_mc_delete_path,
        "cSharedLoginMan_McDeletePath",
    ),
    (
        0x0026_6298,
        a_c_shared_login_man_mc_read,
        "cSharedLoginMan_McRead",
    ),
    (
        0x0026_62c0,
        a_c_shared_login_man_mc_write,
        "cSharedLoginMan_McWrite",
    ),
    (
        0x0026_6320,
        a_c_shared_login_man_mc_flush,
        "cSharedLoginMan_McFlush",
    ),
    (
        0x0026_6348,
        a_shared_login_man_mc_cb_state_0f,
        "cSharedLoginMan_McCb_State0F",
    ),
    (
        0x0026_6550,
        a_c_shared_login_man_mc_get_found_name,
        "cSharedLoginMan_McGetFoundName",
    ),
    (0x0026_6728, a_tib_ext_mem_alloc, "TibExtMemAlloc"),
    (0x0026_6760, a_tib_ext_mem_free, "TibExtMemFree"),
    (0x0026_67e8, a_c_usb_keyboard_ctor, "cUsbKeyboard_ctor"),
    (
        0x0026_68a8,
        a_usb_keyboard_on_connect,
        "cUsbKeyboard_OnConnect",
    ),
    (0x0026_68e8, a_usb_keyboard_update, "cUsbKeyboard_Update"),
    (0x0026_6ba8, a_c_usb_keyboard_get_key, "cUsbKeyboard_GetKey"),
    (0x0026_6ca0, a_c_voip_man_create, "cVoipMan_Create"),
    (0x0026_6cd8, a_c_voip_man_destroy, "cVoipMan_Destroy"),
    (0x0026_6d10, a_voip_man_dtor, "cVoipMan_dtor"),
    (0x0026_6d58, a_c_voip_man_start, "cVoipMan_Start"),
    (0x0026_6df8, a_c_voip_man_stop, "cVoipMan_Stop"),
    (0x0026_6e30, a_c_voip_man_activate, "cVoipMan_Activate"),
    (0x0026_6e88, a_voip_man_deactivate, "cVoipMan_Deactivate"),
    (0x0026_6f58, a_c_voip_man_set_volume, "cVoipMan_SetVolume"),
    (0x0026_6f90, a_c_voip_man_get_status, "cVoipMan_GetStatus"),
    (
        0x0026_7dd8,
        a_dsock_channel_base_v05,
        "cDSockChannel_Base_v05",
    ),
    (
        0x0026_7e00,
        a_dsock_channel_is_connected,
        "cDSockChannel_IsConnected",
    ),
    (0x0026_7e18, a_net_event_dtor, "NetEvent_dtor"),
    (0x0026_7e48, a_net_event_clone, "NetEvent_Clone"),
    (0x0026_7e98, a_net_event102_dtor, "NetEvent102_dtor"),
    (0x0026_7ec8, a_net_event102_clone, "NetEvent102_Clone"),
    (
        0x0026_7f28,
        a_net_event102_base_dtor,
        "NetEvent102Base_dtor",
    ),
    (
        0x0026_7f58,
        a_net_event102_base_clone,
        "NetEvent102Base_Clone",
    ),
    (0x0026_7fb8, a_net_error_event_dtor, "NetErrorEvent_dtor"),
    (0x0026_7fe8, a_net_error_event_clone, "NetErrorEvent_Clone"),
    (0x0026_8048, a_chat_event_dtor, "ChatEvent_dtor"),
    (0x0026_80a8, a_chat_event_clone, "ChatEvent_Clone"),
    (0x0026_8158, a_net_event_e2_dtor, "NetEventE2_dtor"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, fall_back_from, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, GP, RA, T0, V0};
    use ssx3_ee_rt::cpu::sx;

    const GATE: u32 = DATA + 0x2a90;
    const MAGIC: u32 = 0x5e21_003a;

    const RESULT: u32 = DATA + 0x10000;
    const CFG: u32 = DATA + 0x10100;
    const JOURNAL: u32 = DATA + 0x10200;

    // Full 64-bit answer words for the configurable fakes.
    const CFG_ANS_ALLOC: u32 = 0x00;
    const CFG_ANS_NEW: u32 = 0x08;
    const CFG_ANS_INIT: u32 = 0x10;
    const CFG_ANS_BE: u32 = 0x18;
    const CFG_ANS_GETMAX: u32 = 0x28;
    const CFG_ANS_DOWN: u32 = 0x30;
    const CFG_CONN: u32 = 0x38;
    const CFG_GETDATA: u32 = 0x58;
    const CFG_KEY_PAIRS: u32 = 0x78;
    const CFG_KEY_IDX: u32 = 0x98;
    const CFG_SETLVL_FLAG: u32 = 0x9c;
    const CFG_SETLVL_VALUE: u32 = 0xa0;
    /// Nonzero: the string copy/destroy callees run their real bodies.
    const CFG_REAL_STR: u32 = 0xb0;

    // Fixture regions inside DATA+0x10000..0x40000.
    const KB_DATA_BASE: u32 = DATA + 0x12000;
    const KEYBUF: u32 = DATA + 0x13000;
    const MC_NAME: u32 = DATA + 0x14000;
    const MC_CARD: u32 = DATA + 0x14200;
    const VOIP_OBJ: u32 = DATA + 0x15000;
    const CLONE_SRC: u32 = DATA + 0x16000;
    const USB_KB: u32 = DATA + 0x18000;
    const GETKEY_KB: u32 = DATA + 0x1a000;
    const GETKEY_KEY: u32 = DATA + 0x1a800;
    const GETKEY_MOD: u32 = DATA + 0x1a810;
    const DSOCK_THIS: u32 = DATA + 0x21000;
    const DTOR_OBJ: u32 = DATA + 0x22000;
    const CHAT_DTOR_OBJ: u32 = DATA + 0x23000;
    const CHAT_CLONE_SRC: u32 = DATA + 0x24000;
    const ALLOC_BUF: u32 = DATA + 0x30000;

    // Real game globals seeded by fixtures (outside the private DATA range).
    const FOUND_NAME_ADDR: u32 = FOUND_NAME_SOURCE;
    const OPTION_WORD_ADDR: u32 = BE_OPTION_WORD;
    const DSOCK_LIT4_ADDR: u32 = (GAME_GP as i32 + GP_DSOCK_BASE_TICK) as u32;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    fn cfg64(c: &mut Cpu, off: u32, v: u64) {
        put64(c, CFG + off, v);
    }

    fn join_hi(hi: u32, lo: u32) -> u64 {
        ((hi as u64) << 32) | lo as u64
    }

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    fn record_transfer(c: &mut Cpu) {
        put32(c, JOURNAL, arg(c, 1));
        put32(c, JOURNAL + 4, arg(c, 2));
        answer(c, 0);
    }

    fn answer64(c: &mut Cpu, v: u64) {
        c.g[V0][0] = v;
        c.pc = c.g[RA][0] as u32;
    }

    fn answer_cfg64(c: &mut Cpu, off: u32) {
        let lo = c.bus.read32(CFG + off);
        let hi = c.bus.read32(CFG + off + 4);
        answer64(c, join_hi(hi, lo));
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
                $(hook(ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)), $name);)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        fake_port_slot s14 OVERRIDE_003FA1D0 f_003fa1d0__generated |c| answer(c, 0);
        fake_strcpy s15 OVERRIDE_004166F4 f_004166f4__generated |c| answer(c, 0);
        fake_card_error s08 OVERRIDE_002C6CE0 f_002c6ce0__generated |c| answer(c, 0);
        fake_mc_read s08 OVERRIDE_002C6B50 f_002c6b50__generated |c| record_transfer(c);
        fake_mc_write s08 OVERRIDE_002C6BD0 f_002c6bd0__generated |c| record_transfer(c);
        fake_mc_flush s08 OVERRIDE_002C6AE0 f_002c6ae0__generated |c| answer(c, 0);
        fake_alloc_named s10 OVERRIDE_00317D70 f_00317d70__generated |c| answer_cfg64(c, CFG_ANS_ALLOC);
        fake_new_named s10 OVERRIDE_00317E30 f_00317e30__generated |c| answer_cfg64(c, CFG_ANS_NEW);
        fake_free s10 OVERRIDE_00317E98 f_00317e98__generated |c| answer(c, 0);
        fake_delete s10 OVERRIDE_00317E50 f_00317e50__generated |c| answer(c, 0);
        fake_str_copy s10 OVERRIDE_00317FE8 f_00317fe8__generated |c| {
            if c.bus.read32(CFG + CFG_REAL_STR) != 0 {
                return fall_back_from(c, fake_str_copy);
            }
            answer(c, 0)
        };
        fake_str_dtor s10 OVERRIDE_00318260 f_00318260__generated |c| {
            if c.bus.read32(CFG + CFG_REAL_STR) != 0 {
                return fall_back_from(c, fake_str_dtor);
            }
            answer(c, 0)
        };
        fake_memset s14 OVERRIDE_003E6448 f_003e6448__generated |c| answer(c, 0);
        fake_kb_init s14 OVERRIDE_003F61D0 f_003f61d0__generated |c| {
            c.bus.write64(JOURNAL, c.g[T0][0]);
            answer_cfg64(c, CFG_ANS_INIT);
        };
        fake_kb_default_on_connect s14 OVERRIDE_003F6358 f_003f6358__generated |c| answer(c, 0);
        fake_kb_set_arrangement s15 OVERRIDE_0040C7C0 f_0040c7c0__generated |c| answer(c, 0);
        fake_kb_set_read_mode s15 OVERRIDE_0040D430 f_0040d430__generated |c| answer(c, 0);
        fake_kb_poll s14 OVERRIDE_003F63F0 f_003f63f0__generated |c| answer(c, 0);
        fake_kb_is_connected s14 OVERRIDE_003F6520 f_003f6520__generated |c| {
            let port = (c.g[A0][0] as u32) & 7;
            let v = c.bus.read32(CFG + CFG_CONN + 4 * port);
            answer(c, v);
        };
        fake_kb_get_max s14 OVERRIDE_003F6348 f_003f6348__generated |c| answer_cfg64(c, CFG_ANS_GETMAX);
        fake_kb_get_data s14 OVERRIDE_003F64E0 f_003f64e0__generated |c| {
            let port = (c.g[A0][0] as u32) & 7;
            let p = c.bus.read32(CFG + CFG_GETDATA + 4 * port);
            c.g[V0][0] = sx(p);
            c.pc = c.g[RA][0] as u32;
        };
        fake_kb_get_key s14 OVERRIDE_003F68F0 f_003f68f0__generated |c| {
            let idx = c.bus.read32(CFG + CFG_KEY_IDX);
            c.bus.write32(CFG + CFG_KEY_IDX, idx.wrapping_add(1));
            let off = (idx % 16) * 2;
            let a = c.bus.read8(CFG + CFG_KEY_PAIRS + off);
            let b = c.bus.read8(CFG + CFG_KEY_PAIRS + off + 1);
            c.bus.write8(KEYBUF, a);
            c.bus.write8(KEYBUF + 1, b);
            c.g[V0][0] = sx(KEYBUF);
            c.pc = c.g[RA][0] as u32;
        };
        fake_kb_is_key_down s14 OVERRIDE_003F6838 f_003f6838__generated |c| answer_cfg64(c, CFG_ANS_DOWN);
        fake_voip_connect s14 OVERRIDE_003F6AB8 f_003f6ab8__generated |c| answer(c, 0);
        fake_voip_set_level s14 OVERRIDE_003F6C10 f_003f6c10__generated |c| {
            if c.bus.read32(CFG + CFG_SETLVL_FLAG) != 0 {
                let gp_addr = c.g[GP][0] as u32;
                let v = c.bus.read32(CFG + CFG_SETLVL_VALUE);
                c.bus.write32(gp_addr.wrapping_add(GP_VOICE_LEVEL), v);
            }
            answer(c, 0);
        };
        fake_voip_turn_on s14 OVERRIDE_003F6B20 f_003f6b20__generated |c| answer(c, 0);
        fake_voip_turn_off s14 OVERRIDE_003F6B50 f_003f6b50__generated |c| answer(c, 0);
        fake_voip_get_status s14 OVERRIDE_003F6BA0 f_003f6ba0__generated |c| answer(c, 0);
        fake_voip_stop s14 OVERRIDE_003F6AF0 f_003f6af0__generated |c| answer(c, 0);
        fake_be_get_be s01 OVERRIDE_0014DC80 f_0014dc80__generated |c| answer_cfg64(c, CFG_ANS_BE);
        fake_be_get_interface s01 OVERRIDE_0014DD58 f_0014dd58__generated |c| answer(c, 0);
        fake_voip_ctor s07 OVERRIDE_00266D00 f_00266d00__generated |c| {
            let p = c.g[A0][0];
            c.bus.write32(p as u32, 0);
            c.bus.write32((p as u32).wrapping_add(4), 0);
            c.g[V0][0] = p;
            c.pc = c.g[RA][0] as u32;
        };
        fake_voip_dtor s07 OVERRIDE_00266D10 f_00266d10__generated |c| answer(c, 0);
        fake_voip_stop_direct s07 OVERRIDE_00266DF8 f_00266df8__generated |c| answer(c, 0);
        fake_voip_activate s07 OVERRIDE_00266E30 f_00266e30__generated |c| answer(c, 0);
        fake_voip_deactivate s07 OVERRIDE_00266E88 f_00266e88__generated |c| answer(c, 0);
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

    macro_rules! wrapped_f0 {
        ($name:ident, $f:expr) => {
            fn $name(c: &mut Cpu) {
                ($f)(c);
                let v = c.f[0];
                c.bus.write32(RESULT, v);
            }
        };
    }

    fn run_calls(
        typed: fn(&mut Cpu),
        entry: u32,
        seeds: u32,
        fix: &dyn Fn(&mut Cpu, &mut Rng, u32),
    ) {
        fakes::boundary(typed, seeds, &|c, seed| {
            let mut r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
            c.pc = entry;
            c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
            c.bus.write64(RESULT, 0);
            c.bus.write64(JOURNAL, 0);
            fix(c, &mut r, seed);
            arm(c);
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
                c.bus.write64(RESULT, 0);
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- cSharedLoginMan_McRead. ----------------------------------------------------------------
    // Branches: no branch; card manager null or a pointer, state word overwritten with 6.

    wrapped!(new_mc_read, a_c_shared_login_man_mc_read);

    #[test]
    fn c_shared_login_man_mc_read_boundary() {
        run_calls(new_mc_read, 0x0026_6298, 12, &|c, r, seed| {
            put32(
                c,
                GAME_GP + GP_CARD_MANAGER,
                if seed % 3 == 0 {
                    0
                } else {
                    MC_CARD + 4 * (seed % 4)
                },
            );
            put32(c, GAME_GP + GP_LOGIN_STATE, r.next_u32());
            c.g[A0][0] = sx(r.next_u32());
            c.g[A1][0] = sx(MC_NAME + 4 * seed);
            c.g[A2][0] = sx(17 + seed);
            c.g[A3][0] = 0;
        });
    }

    // --- cSharedLoginMan_McWrite. ---------------------------------------------------------------
    // Branches: none; state word overwritten with 0xe.

    wrapped!(new_mc_write, a_c_shared_login_man_mc_write);

    #[test]
    fn c_shared_login_man_mc_write_boundary() {
        run_calls(new_mc_write, 0x0026_62c0, 12, &|c, r, seed| {
            put32(
                c,
                GAME_GP + GP_CARD_MANAGER,
                if seed % 3 == 0 {
                    0
                } else {
                    MC_CARD + 4 * (seed % 4)
                },
            );
            put32(c, GAME_GP + GP_LOGIN_STATE, r.next_u32());
            c.g[A0][0] = 0;
            c.g[A1][0] = sx(MC_NAME + 4 * seed);
            c.g[A2][0] = sx(17 + seed);
            c.g[A3][0] = 0;
        });
    }

    // --- cSharedLoginMan_McFlush. ---------------------------------------------------------------
    // Branches: none; state word overwritten with 7.

    wrapped!(new_mc_flush, a_c_shared_login_man_mc_flush);

    #[test]
    fn c_shared_login_man_mc_flush_boundary() {
        run_calls(new_mc_flush, 0x0026_6320, 12, &|c, r, seed| {
            put32(
                c,
                GAME_GP + GP_CARD_MANAGER,
                if seed % 3 == 0 {
                    0
                } else {
                    MC_CARD + 4 * (seed % 4)
                },
            );
            put32(c, GAME_GP + GP_LOGIN_STATE, r.next_u32());
            c.g[A0][0] = 0;
            c.g[A1][0] = 0;
            c.g[A2][0] = 0;
            c.g[A3][0] = 0;
        });
    }

    // --- cSharedLoginMan_McCb_State0F. ----------------------------------------------------------
    // Leaf: no branches; sets v0 = 0xf and the gp+0x2e4 state word.

    wrapped!(new_state0f, a_shared_login_man_mc_cb_state_0f);

    #[test]
    fn shared_login_man_mc_cb_state_0f_boundary() {
        run_leaf(new_state0f, 0x0026_6348, 16, &|c, r, _seed| {
            put32(c, GAME_GP + GP_LOGIN_STATE, r.next_u32());
        });
    }

    // --- cSharedLoginMan_McGetFoundName. --------------------------------------------------------
    // Branches: none; strcpy receives dst and 0x537190, state word becomes 0x10, v1 = 0x10.

    #[test]
    fn c_shared_login_man_mc_get_found_name_boundary() {
        run_calls(
            a_c_shared_login_man_mc_get_found_name,
            0x0026_6550,
            12,
            &|c, r, _seed| {
                let src = FOUND_NAME_ADDR;
                let len = (r.next_u32() % 12) as u32;
                for i in 0..len {
                    c.bus.write8(src + i, b'a' + (r.next_u32() % 26) as u8);
                }
                c.bus.write8(src + len, 0);
                put32(c, GAME_GP + GP_LOGIN_STATE, r.next_u32());
                c.g[A0][0] = sx(MC_NAME);
                c.g[A1][0] = sx(r.next_u32());
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
            },
        );
    }

    // --- TibExtMemAlloc. ------------------------------------------------------------------------
    // Branches: kind == 0x20 (full 64-bit, including high-word-only and high-word+0x20) selects
    // tag 0x23000000, every other kind selects 0x20000000; size wraps in the 32-bit add; the
    // whole 64-bit v0 returned by the allocator is forwarded and returned (noncanonical upper
    // words included).

    wrapped!(new_tib_alloc, a_tib_ext_mem_alloc);

    #[test]
    fn tib_ext_mem_alloc_boundary() {
        run_calls(new_tib_alloc, 0x0026_6728, 32, &|c, r, seed| {
            let kind = match seed % 7 {
                0 => 0x20,
                1 => 0x1_0000_0020,
                2 => 0,
                3 => 0x0000_0020_0000_0000u64,
                4 => 0xffff_ffff_ffff_ffff,
                5 => 0xffff_ffff_ffff_ffdf,
                _ => join_hi(r.next_u32(), r.next_u32()),
            };
            let size = match seed % 5 {
                0 => 0,
                1 => 0xffff_fc00,
                2 => 0xffff_ffff,
                _ => r.next_u32(),
            };
            let ans = join_hi(if seed % 3 == 0 { r.next_u32() } else { 0 }, r.next_u32());
            cfg64(c, CFG_ANS_NEW, ans);
            c.g[A0][0] = sx(r.next_u32());
            c.g[A1][0] = sx(size);
            c.g[A2][0] = kind;
            c.g[A3][0] = sx(r.next_u32());
        });
    }

    // --- TibExtMemFree. -------------------------------------------------------------------------
    // Branches: null pointer (whole 64-bit zero, no call) and non-zero pointers, including
    // high-word-only ones; the whole 64-bit pointer lane is passed to the free callee.

    #[test]
    fn tib_ext_mem_free_boundary() {
        run_calls(a_tib_ext_mem_free, 0x0026_6760, 32, &|c, r, seed| {
            let ptr = match seed % 7 {
                0 => 0,
                1 => 0,
                2 => 0x1_0000_0000,
                3 => 0xffff_ffff_ffff_ffff,
                4 => sx(ALLOC_BUF),
                5 => join_hi(r.next_u32(), 0),
                _ => join_hi(r.next_u32(), r.next_u32()),
            };
            c.g[A0][0] = sx(r.next_u32());
            c.g[A1][0] = ptr;
            c.g[A2][0] = 0;
            c.g[A3][0] = 0;
        });
    }

    // --- cUsbKeyboard_ctor. ---------------------------------------------------------------------
    // Branches: kbReader_init return negative (whole signed 64-bit, both low-negative and
    // high-word negative) leaves enabled 0; non-negative sets enabled 1; MEM_fill receives the
    // whole self lane; the constructor returns the whole self register, and the fifth init
    // argument (t0 = 0) is journaled by the fake.

    wrapped!(new_usb_ctor, a_c_usb_keyboard_ctor);

    #[test]
    fn c_usb_keyboard_ctor_boundary() {
        run_calls(new_usb_ctor, 0x0026_67e8, 32, &|c, r, seed| {
            let this = join_hi(if seed % 4 == 0 { r.next_u32() } else { 0 }, USB_KB);
            fill(c, r, USB_KB, 0x464 / 4);
            put32(c, USB_KB + USB_KB_ENABLED, r.next_u32());
            let init = match seed % 7 {
                0 => sx(0xffff_ffff),
                1 => 0,
                2 => 1,
                3 => 0x0000_0001_0000_0000,
                4 => 0xffff_ffff_0000_0000,
                5 => 0xffff_ffff_ffff_ffff,
                _ => join_hi(r.next_u32(), r.next_u32()),
            };
            cfg64(c, CFG_ANS_INIT, init);
            c.g[A0][0] = this;
            c.g[A1][0] = sx(r.next_u32());
            c.g[A2][0] = sx(r.next_u32());
            c.g[A3][0] = sx(r.next_u32());
            c.g[T0][0] = sx(r.next_u32());
        });
    }

    // --- cUsbKeyboard_OnConnect. ----------------------------------------------------------------
    // Branches: none; all three calls receive the whole keyboard lane, the first also the whole
    // `on` lane (zero, 1, all-ones, high-word-only nonzero, random), the next two zero.

    #[test]
    fn usb_keyboard_on_connect_boundary() {
        run_calls(a_usb_keyboard_on_connect, 0x0026_68a8, 24, &|c, r, seed| {
            let keyboard = join_hi(
                if seed % 3 == 0 { r.next_u32() } else { 0 },
                r.next_u32() & 0x0fff_ffff,
            );
            let on = match seed % 6 {
                0 => 0,
                1 => 1,
                2 => 0xffff_ffff_ffff_ffff,
                3 => 0x1_0000_0000,
                4 => sx(r.next_u32()),
                _ => join_hi(r.next_u32(), r.next_u32()),
            };
            c.g[A0][0] = keyboard;
            c.g[A1][0] = on;
            c.g[A2][0] = 0;
            c.g[A3][0] = 0;
        });
    }

    // --- cUsbKeyboard_Update. -------------------------------------------------------------------
    // Branches: disabled early return; enabled with all ports disconnected/connected/partly
    // (isConnected answers 0, 1, 2, or other, active only when the whole 64-bit answer is 1);
    // max ports non-positive (negative full, zero), 1..8, high-word-positive/low-word-zero and
    // positive-high/low-positive; per-port slot inactive (no GetData), active with null data,
    // active with a data block whose key count is <= 0 (and negative) or 1..5; key pairs (0,0),
    // (char,0), (0,raw), (char,raw); ring counts negative (signed % 64 index, including -1),
    // not full and full (mRead increments); IsKeyDown zero and non-zero (both low and high-word
    // only, whole 64-bit test) setting/clearing bit 4; LED bit 0 zero/non-zero setting bits 1..3;
    // both port-loop and key-loop back edges (events never due at 60 Hz fixtures).

    #[test]
    fn usb_keyboard_update_boundary() {
        run_calls(a_usb_keyboard_update, 0x0026_68e8, 64, &|c, r, seed| {
            // A buffer around the object so negative ring indices stay in fixture memory.
            fill(c, r, USB_KB - 0x100, (0x100 + 0x464) / 4);
            put32(
                c,
                USB_KB + USB_KB_ENABLED,
                if seed % 8 == 0 {
                    0
                } else {
                    1 + r.next_u32() % 3
                },
            );
            for i in 0..8u32 {
                let v = match (seed as usize / 3 + i as usize) % 4 {
                    0 => 0,
                    1 => 1,
                    2 => 2,
                    _ => r.next_u32() & 3,
                };
                put32(c, CFG + CFG_CONN + 4 * i, v);
            }
            // Make sure every pattern has a connected port for some seeds.
            if seed % 5 == 1 {
                put32(c, CFG + CFG_CONN, 1);
            }
            let max_ans = match seed % 9 {
                0 => 0,
                1 => 0xffff_ffff_ffff_ffff,
                2 => 1,
                3 => 2,
                4 => 8,
                5 => 0x1_0000_0000,
                6 => 0x1_0000_0002,
                7 => sx(0xffff_fffe),
                _ => (r.next_u32() % 9) as u64,
            };
            cfg64(c, CFG_ANS_GETMAX, max_ans);
            for i in 0..8u32 {
                let p = if (seed as usize / 2 + i as usize) % 3 == 0 {
                    0
                } else {
                    KB_DATA_BASE + 0x100 * i
                };
                put32(c, CFG + CFG_GETDATA + 4 * i, p);
                let d = KB_DATA_BASE + 0x100 * i;
                fill(c, r, d, 0x40 / 4);
                let led = if (seed + i) % 2 == 0 {
                    0
                } else {
                    r.next_u32() | 1
                };
                put32(c, d, led);
                let len = match (seed as usize + i as usize) % 7 {
                    0 => 0,
                    1 => 0xffff_ffff,
                    2 => 1,
                    3 => 2,
                    4 => 3,
                    5 => 5,
                    _ => r.next_u32() % 4,
                };
                put32(c, d + KB_DATA_COUNT, len);
            }
            let pairs: [(u8, u8); 16] = [
                (0, 0),
                (b'A', 0),
                (0, 0x1c),
                (b'B', 0x9c),
                (b'C', 0),
                (0, 0x55),
                (b'D', 0x2a),
                (0, 0),
                (b'E', 0),
                (0, 0),
                (b'F', 0x3b),
                (0x7f, 0),
                (0, 0x80),
                (b'G', 0x1e),
                (0, 0),
                (b'H', 0x0e),
            ];
            for (i, (a, b)) in pairs.iter().enumerate() {
                c.bus.write8(CFG + CFG_KEY_PAIRS + 2 * i as u32, *a);
                c.bus.write8(CFG + CFG_KEY_PAIRS + 2 * i as u32 + 1, *b);
            }
            put32(c, CFG + CFG_KEY_IDX, 0);
            let down = match seed % 5 {
                0 => 0,
                1 => 1,
                2 => 0xffff_ffff_ffff_ffff,
                3 => 0x1_0000_0000,
                _ => join_hi(r.next_u32(), r.next_u32()),
            };
            cfg64(c, CFG_ANS_DOWN, down);
            for i in 0..8u32 {
                let slot = USB_KB + i * USB_KB_SLOT_SIZE;
                let count: i32 = match (seed as usize + i as usize) % 9 {
                    0 => 0,
                    1 => -1,
                    2 => -5,
                    3 => 64,
                    4 => 70,
                    5 => 127,
                    6 => -70,
                    7 => (r.next_u32() % 200) as i32 - 100,
                    _ => (r.next_u32() % 300) as i32,
                };
                let start: i32 = match (seed as usize + 2 * i as usize) % 5 {
                    0 => count,
                    1 => count - 64,
                    2 => count + 10,
                    3 => count - 1,
                    _ => count - (r.next_u32() % 70) as i32,
                };
                put32(c, slot, count as u32);
                put32(c, slot + 4, start as u32);
                put32(
                    c,
                    slot + USB_KB_SLOT_FLAGS,
                    if (seed + i) % 3 == 0 { 0 } else { r.next_u32() },
                );
            }
            c.g[A0][0] = sx(USB_KB);
            c.g[A1][0] = 0;
            c.g[A2][0] = 0;
            c.g[A3][0] = 0;
        });
    }

    // --- cUsbKeyboard_GetKey. -------------------------------------------------------------------
    // Branches: closed keyboard (active == 0) and open (active != 0); channel below/at/above the
    // whole 64-bit max (negative, zero, small, high-word positive and high-word negative max;
    // negative, high-word-only, equal and above channel values); queue empty (read >= count),
    // negative/positive read and count, read < count; ring index signed % 64 including -1 and
    // large/negative read; pair byte 0 and non-zero for each output; read increment wrapping
    // 0x7fffffff -> 0x80000000; both output words start as -1; return 0/1.

    wrapped!(new_usb_get_key, a_c_usb_keyboard_get_key);

    #[test]
    fn c_usb_keyboard_get_key_boundary() {
        run_calls(new_usb_get_key, 0x0026_6ba8, 48, &|c, r, seed| {
            fill(c, r, GETKEY_KB, 0x500 / 4);
            let (max_full, ch_full): (u64, i64) = match seed % 12 {
                0 => (4, 0),
                1 => (4, 1),
                2 => (4, 4),
                3 => (4, 5),
                4 => (4, -1),
                5 => (0, 0),
                6 => (sx(0xffff_fffe), 0),
                7 => (0x1_0000_0001, 0x1_0000_0000),
                8 => (0x1_0000_0001, 3),
                9 => (4, 0x1_0000_0000),
                10 => (0xffff_ffff_0000_0004, 0),
                _ => (4, sx(0xffff_ffff) as i64),
            };
            cfg64(c, CFG_ANS_GETMAX, max_full);
            put32(
                c,
                GETKEY_KB + USB_KB_ENABLED,
                if seed % 6 == 0 { 0 } else { r.next_u32() | 1 },
            );
            for i in 0..5u32 {
                let chan = GETKEY_KB + i * USB_KB_SLOT_SIZE;
                let read: i32 = match (seed as usize + i as usize) % 8 {
                    0 => 0,
                    1 => -1,
                    2 => -5,
                    3 => 70,
                    4 => 0x7fff_ffff,
                    5 => (r.next_u32() % 100) as i32,
                    6 => -((r.next_u32() % 200) as i32),
                    _ => (r.next_u32() % 64) as i32,
                };
                let count: i32 = match (seed as usize + 2 * i as usize) % 5 {
                    0 => read,
                    1 => read.wrapping_add(1),
                    2 => read.wrapping_add(3),
                    3 => read.wrapping_sub(2),
                    _ => read.wrapping_add((r.next_u32() % 5) as i32),
                };
                put32(c, chan, count as u32);
                put32(c, chan + 4, read as u32);
                for j in 0..0x80u32 {
                    let v = if (seed as usize + i as usize + j as usize) % 4 == 0 {
                        0
                    } else {
                        r.next_u32() as u8
                    };
                    c.bus.write8(chan + 8 + j, v);
                }
            }
            // Force each output-byte combination on some queued channel.
            if max_full as i64 > 0 && ch_full >= 0 && ch_full < max_full as i64 {
                let low = ch_full as u32;
                if low < 5 {
                    let chan = GETKEY_KB + low * USB_KB_SLOT_SIZE;
                    put32(c, chan, 1);
                    put32(c, chan + 4, 0);
                    let (a, b) = match (seed / 12) % 4 {
                        0 => (0u8, 0u8),
                        1 => (b'x', 0u8),
                        2 => (0u8, 0x2a),
                        _ => (b'y', 0x1c),
                    };
                    c.bus.write8(chan + 8, a);
                    c.bus.write8(chan + 9, b);
                }
            }
            put32(c, GETKEY_KEY, 0x1234_5678);
            put32(c, GETKEY_MOD, 0x1234_5678);
            c.g[A0][0] = sx(GETKEY_KB);
            c.g[A1][0] = ch_full as u64;
            c.g[A2][0] = sx(GETKEY_KEY);
            c.g[A3][0] = sx(GETKEY_MOD);
        });
    }

    // --- cVoipMan_Create. -----------------------------------------------------------------------
    // Branches: single path; allocator receives (8, 0x4810a0, 0x20000000, 0), its whole 64-bit
    // result is forwarded to the constructor, both store gp+0x304 with the constructor's low
    // word and return the constructor's whole v0.

    wrapped!(new_voip_create, a_c_voip_man_create);

    #[test]
    fn c_voip_man_create_boundary() {
        run_calls(new_voip_create, 0x0026_6ca0, 16, &|c, r, seed| {
            let ans = join_hi(if seed % 3 == 0 { r.next_u32() } else { 0 }, ALLOC_BUF);
            cfg64(c, CFG_ANS_ALLOC, ans);
            put32(c, GAME_GP + GP_VOIP_MANAGER, 0xdead_beef);
            c.g[A0][0] = sx(r.next_u32());
            c.g[A1][0] = sx(r.next_u32());
        });
    }

    // --- cVoipMan_Destroy. ----------------------------------------------------------------------
    // Branches: null singleton (no dtor call, no store) and a present singleton (dtor with
    // flags 3 and `this`, then gp+0x304 cleared).

    #[test]
    fn c_voip_man_destroy_boundary() {
        run_calls(a_c_voip_man_destroy, 0x0026_6cd8, 24, &|c, r, seed| {
            let p: u32 = match seed % 4 {
                0 => 0,
                1 => VOIP_OBJ,
                2 => ALLOC_BUF,
                _ => r.next_u32() | 1,
            };
            put32(c, GAME_GP + GP_VOIP_MANAGER, p);
            c.g[A0][0] = sx(r.next_u32());
            c.g[A1][0] = sx(r.next_u32());
            c.g[A2][0] = 0;
            c.g[A3][0] = 0;
        });
    }

    // --- cVoipMan_dtor. -------------------------------------------------------------------------
    // Branches: flags bit 0 clear (only cVoipMan_Stop, with the whole self lane) and set (Stop,
    // then operator delete with the whole self lane); flags high words vary.

    #[test]
    fn voip_man_dtor_boundary() {
        run_calls(a_voip_man_dtor, 0x0026_6d10, 32, &|c, r, seed| {
            let this = join_hi(if seed % 3 == 0 { r.next_u32() } else { 0 }, VOIP_OBJ);
            let flags = match seed % 7 {
                0 => 0,
                1 => 1,
                2 => 2,
                3 => 3,
                4 => 0x1_0000_0000,
                5 => 0x1_0000_0001,
                _ => join_hi(r.next_u32(), r.next_u32()),
            };
            c.g[A0][0] = this;
            c.g[A1][0] = flags;
            c.g[A2][0] = 0;
            c.g[A3][0] = 0;
        });
    }

    // --- cVoipMan_Start. ------------------------------------------------------------------------
    // Branches: already connected (no calls); disconnected with voice level below 10
    // (start on ports 6000/6000, setVoiceLevel(level, 85), Deactivate); level >= 10 with option
    // bit 18 clear (start, setLevel, BE_getBE, BE_getInterface(be, 4), no Activate); bit 18 set
    // (Activate too). Fake setVoiceLevel can rewrite gp+0x308 so the post-call reload is tested;
    // the whole peer, this and BE pointer lanes are forwarded.

    #[test]
    fn c_voip_man_start_boundary() {
        run_calls(a_c_voip_man_start, 0x0026_6d58, 64, &|c, r, seed| {
            fill(c, r, VOIP_OBJ, 0x10 / 4);
            put32(
                c,
                VOIP_OBJ,
                if seed % 4 == 0 { r.next_u32() | 1 } else { 0 },
            );
            let level: u32 = match seed % 8 {
                0 => 0,
                1 => 9,
                2 => 10,
                3 => 11,
                4 => 0x8000_0000,
                5 => 0x7fff_ffff,
                6 => 100,
                _ => r.next_u32() % 20,
            };
            put32(c, GAME_GP + GP_VOICE_LEVEL, level);
            if seed % 5 == 0 {
                put32(c, CFG + CFG_SETLVL_FLAG, 1);
                put32(c, CFG + CFG_SETLVL_VALUE, if level < 10 { 20 } else { 3 });
            } else {
                put32(c, CFG + CFG_SETLVL_FLAG, 0);
            }
            let opt = match seed % 5 {
                0 => r.next_u32() & !(1u32 << 18),
                1 => r.next_u32() | (1u32 << 18),
                2 => 1u32 << 18,
                3 => 0,
                _ => r.next_u32(),
            };
            put32(c, OPTION_WORD_ADDR, opt);
            let be = join_hi(if seed % 3 == 0 { r.next_u32() } else { 0 }, ALLOC_BUF);
            cfg64(c, CFG_ANS_BE, be);
            let this = join_hi(if seed % 4 == 0 { r.next_u32() } else { 0 }, VOIP_OBJ);
            let peer = join_hi(if seed % 3 == 0 { r.next_u32() } else { 0 }, r.next_u32());
            c.g[A0][0] = this;
            c.g[A1][0] = peer;
            c.g[A2][0] = 0;
            c.g[A3][0] = 0;
        });
    }

    // --- cVoipMan_Stop. -------------------------------------------------------------------------
    // Branches: not connected (no call, no store) and connected (voipRpc_disconnect with the
    // whole self lane, then connected word cleared).

    #[test]
    fn c_voip_man_stop_boundary() {
        run_calls(a_c_voip_man_stop, 0x0026_6df8, 24, &|c, r, seed| {
            fill(c, r, VOIP_OBJ, 0x10 / 4);
            if seed % 3 == 0 {
                put32(c, VOIP_OBJ, 0);
            } else {
                put32(c, VOIP_OBJ, r.next_u32() | 1);
            }
            let this = join_hi(if seed % 3 == 0 { r.next_u32() } else { 0 }, VOIP_OBJ);
            c.g[A0][0] = this;
            c.g[A1][0] = 0;
            c.g[A2][0] = 0;
            c.g[A3][0] = 0;
        });
    }

    // --- cVoipMan_Activate. ---------------------------------------------------------------------
    // Branches: not connected; voice already on; voice off with voice level below 10 (including
    // negative sign-extended 32-bit level); voice off with level >= 10 (turnVoiceOn with the
    // whole self lane, voiceOn set to 1).

    #[test]
    fn c_voip_man_activate_boundary() {
        run_calls(a_c_voip_man_activate, 0x0026_6e30, 64, &|c, r, seed| {
            fill(c, r, VOIP_OBJ, 0x10 / 4);
            let call_path = seed % 2 == 1;
            if call_path {
                put32(c, VOIP_OBJ, r.next_u32() | 1);
                put32(c, VOIP_OBJ + 4, 0);
            } else {
                match (seed / 2) % 3 {
                    0 => {
                        put32(c, VOIP_OBJ, 0);
                        put32(c, VOIP_OBJ + 4, 0);
                    }
                    1 => {
                        put32(c, VOIP_OBJ, r.next_u32() | 1);
                        put32(c, VOIP_OBJ + 4, r.next_u32() | 1);
                    }
                    _ => {
                        put32(c, VOIP_OBJ, r.next_u32() | 1);
                        put32(c, VOIP_OBJ + 4, 0);
                    }
                }
            }
            let level: u32 = if call_path {
                match seed % 6 {
                    0 => 10,
                    1 => 11,
                    2 => 100,
                    3 => 0x7fff_ffff,
                    4 => r.next_u32() | 10,
                    _ => 10 + r.next_u32() % 50,
                }
            } else {
                match seed % 6 {
                    0 => 0,
                    1 => 9,
                    2 => 0x8000_0000,
                    3 => 0xffff_ffff,
                    4 => r.next_u32() % 10,
                    _ => 0,
                }
            };
            put32(c, GAME_GP + GP_VOICE_LEVEL, level);
            let this = join_hi(if seed % 3 == 0 { r.next_u32() } else { 0 }, VOIP_OBJ);
            c.g[A0][0] = this;
            c.g[A1][0] = 0;
            c.g[A2][0] = 0;
            c.g[A3][0] = 0;
        });
    }

    // --- cVoipMan_Deactivate. -------------------------------------------------------------------
    // Branches: not connected; connected with voice off; connected with voice on (turnVoiceOff
    // with the whole self lane and voiceOn cleared).

    #[test]
    fn voip_man_deactivate_boundary() {
        run_calls(a_voip_man_deactivate, 0x0026_6e88, 48, &|c, r, seed| {
            fill(c, r, VOIP_OBJ, 0x10 / 4);
            if seed % 2 == 1 {
                put32(c, VOIP_OBJ, r.next_u32() | 1);
                put32(c, VOIP_OBJ + 4, r.next_u32() | 1);
            } else {
                match (seed / 2) % 2 {
                    0 => {
                        put32(c, VOIP_OBJ, 0);
                        put32(c, VOIP_OBJ + 4, r.next_u32() | 1);
                    }
                    _ => {
                        put32(c, VOIP_OBJ, r.next_u32() | 1);
                        put32(c, VOIP_OBJ + 4, 0);
                    }
                }
            }
            let this = join_hi(if seed % 3 == 0 { r.next_u32() } else { 0 }, VOIP_OBJ);
            c.g[A0][0] = this;
            c.g[A1][0] = 0;
            c.g[A2][0] = 0;
            c.g[A3][0] = 0;
        });
    }

    // --- cVoipMan_SetVolume. --------------------------------------------------------------------
    // Branches: disconnected (no RPC call, still stores level at gp+0x308) and connected (RPC
    // call with the whole level and maxLevel lanes, then stores the level low word).

    #[test]
    fn c_voip_man_set_volume_boundary() {
        run_calls(a_c_voip_man_set_volume, 0x0026_6f58, 32, &|c, r, seed| {
            put32(c, CFG + CFG_SETLVL_FLAG, 0);
            fill(c, r, VOIP_OBJ, 0x10 / 4);
            put32(
                c,
                VOIP_OBJ,
                if seed % 4 == 0 { 0 } else { r.next_u32() | 1 },
            );
            put32(c, GAME_GP + GP_VOICE_LEVEL, 0xdead_beef);
            c.g[A0][0] = sx(VOIP_OBJ);
            c.g[A1][0] = join_hi(if seed % 3 == 0 { r.next_u32() } else { 0 }, r.next_u32());
            c.g[A2][0] = join_hi(if seed % 3 == 0 { r.next_u32() } else { 0 }, r.next_u32());
            c.g[A3][0] = 0;
        });
    }

    // --- cVoipMan_GetStatus. --------------------------------------------------------------------
    // Branches: disconnected (no RPC call) and connected (RPC getStatus with both whole 64-bit
    // output pointer lanes).

    #[test]
    fn c_voip_man_get_status_boundary() {
        run_calls(a_c_voip_man_get_status, 0x0026_6f90, 32, &|c, r, seed| {
            fill(c, r, VOIP_OBJ, 0x10 / 4);
            put32(
                c,
                VOIP_OBJ,
                if seed % 4 == 0 { 0 } else { r.next_u32() | 1 },
            );
            c.g[A0][0] = sx(VOIP_OBJ);
            c.g[A1][0] = join_hi(if seed % 3 == 0 { r.next_u32() } else { 0 }, r.next_u32());
            c.g[A2][0] = join_hi(if seed % 3 == 0 { r.next_u32() } else { 0 }, r.next_u32());
            c.g[A3][0] = 0;
        });
    }

    // --- cDSockChannel_Base_v05. ----------------------------------------------------------------
    // Leaf: no branches; lwc1 of the gp-0x4a5c constant is compared through f0 bits.

    wrapped_f0!(new_dsock_base, a_dsock_channel_base_v05);

    #[test]
    fn dsock_channel_base_v05_boundary() {
        run_leaf(new_dsock_base, 0x0026_7dd8, 24, &|c, r, seed| {
            let bits = match seed % 8 {
                0 => 0,
                1 => 0x3f80_0000,
                2 => 0xbf80_0000,
                3 => 0x7f7f_ffff,
                4 => 0x0080_0000,
                5 => 0x8000_0000,
                6 => r.next_u32(),
                _ => r.edge_f32(),
            };
            put32(c, DSOCK_LIT4_ADDR, bits);
        });
    }

    // --- cDSockChannel_IsConnected. -------------------------------------------------------------
    // Leaf: no branches; state word 2 returns 1, 0/1/3/other return 0.

    wrapped!(new_dsock_conn, a_dsock_channel_is_connected);

    #[test]
    fn dsock_channel_is_connected_boundary() {
        run_leaf(new_dsock_conn, 0x0026_7e00, 32, &|c, r, seed| {
            let state = match seed % 8 {
                0 => 2,
                1 => 0,
                2 => 1,
                3 => 3,
                4 => 0xffff_fffe,
                5 => 0x8000_0000,
                6 => 0x0000_0002,
                _ => r.next_u32(),
            };
            put32(c, DSOCK_THIS + 0xc, state);
            c.g[A0][0] = sx(DSOCK_THIS);
        });
    }

    // --- Deleting destructors: NetEvent_dtor, NetEvent102_dtor, NetEvent102Base_dtor,
    // NetErrorEvent_dtor. ------------------------------------------------------------------------
    // Branches: flags bit 0 clear (only vtable republished at this+4) and set (operator delete
    // with the whole self lane); upper flag words vary.

    fn dtor_fix(c: &mut Cpu, r: &mut Rng, seed: u32) {
        fill(c, r, DTOR_OBJ, 0x20 / 4);
        let this = join_hi(if seed % 3 == 0 { r.next_u32() } else { 0 }, DTOR_OBJ);
        let flags = match seed % 7 {
            0 => 0,
            1 => 1,
            2 => 2,
            3 => 3,
            4 => 0x1_0000_0000,
            5 => 0x1_0000_0001,
            _ => join_hi(r.next_u32(), r.next_u32()),
        };
        c.g[A0][0] = this;
        c.g[A1][0] = flags;
        c.g[A2][0] = sx(r.next_u32());
        c.g[A3][0] = sx(r.next_u32());
    }

    #[test]
    fn net_event_dtor_boundary() {
        run_calls(a_net_event_dtor, 0x0026_7e18, 32, &|c, r, seed| {
            dtor_fix(c, r, seed)
        });
    }

    #[test]
    fn net_event102_dtor_boundary() {
        run_calls(a_net_event102_dtor, 0x0026_7e98, 32, &|c, r, seed| {
            dtor_fix(c, r, seed)
        });
    }

    #[test]
    fn net_event102_base_dtor_boundary() {
        run_calls(a_net_event102_base_dtor, 0x0026_7f28, 32, &|c, r, seed| {
            dtor_fix(c, r, seed)
        });
    }

    #[test]
    fn net_error_event_dtor_boundary() {
        run_calls(a_net_error_event_dtor, 0x0026_7fb8, 32, &|c, r, seed| {
            dtor_fix(c, r, seed)
        });
    }

    // --- NetEvent_Clone. ------------------------------------------------------------------------
    // Branches: none; allocator gets (8, 0x480488, 0x20000000, 0), allocator's whole v0 is
    // returned, source word copied to +0 and 0x004812b0 written at +4 of the low32 pointer.

    wrapped!(new_net_clone, a_net_event_clone);

    #[test]
    fn net_event_clone_boundary() {
        run_calls(new_net_clone, 0x0026_7e48, 16, &|c, r, seed| {
            fill(c, r, CLONE_SRC, 0x40 / 4);
            let ans = join_hi(if seed % 3 == 0 { r.next_u32() } else { 0 }, ALLOC_BUF);
            cfg64(c, CFG_ANS_ALLOC, ans);
            c.g[A0][0] = join_hi(if seed % 4 == 0 { r.next_u32() } else { 0 }, CLONE_SRC);
            c.g[A1][0] = sx(r.next_u32());
        });
    }

    // --- NetEvent102_Clone, NetEvent102Base_Clone, NetErrorEvent_Clone. -------------------------
    // Branches: none; allocator gets (0xc, 0x480488, 0x20000000, 0), its whole v0 is returned,
    // event code/vtable/source word (+8 of source) are stored at +0/+4/+8.

    fn event_clone_fix(c: &mut Cpu, r: &mut Rng, seed: u32) {
        fill(c, r, CLONE_SRC, 0x40 / 4);
        let ans = join_hi(if seed % 3 == 0 { r.next_u32() } else { 0 }, ALLOC_BUF);
        cfg64(c, CFG_ANS_ALLOC, ans);
        c.g[A0][0] = join_hi(if seed % 4 == 0 { r.next_u32() } else { 0 }, CLONE_SRC);
        c.g[A1][0] = sx(r.next_u32());
        c.g[A2][0] = 0;
        c.g[A3][0] = 0;
    }

    wrapped!(new_net102_clone, a_net_event102_clone);

    #[test]
    fn net_event102_clone_boundary() {
        run_calls(new_net102_clone, 0x0026_7ec8, 16, &|c, r, seed| {
            event_clone_fix(c, r, seed)
        });
    }

    wrapped!(new_net102_base_clone, a_net_event102_base_clone);

    #[test]
    fn net_event102_base_clone_boundary() {
        run_calls(new_net102_base_clone, 0x0026_7f58, 16, &|c, r, seed| {
            event_clone_fix(c, r, seed)
        });
    }

    wrapped!(new_net_err_clone, a_net_error_event_clone);

    #[test]
    fn net_error_event_clone_boundary() {
        run_calls(new_net_err_clone, 0x0026_7fe8, 16, &|c, r, seed| {
            event_clone_fix(c, r, seed)
        });
    }

    // --- ChatEvent_dtor. ------------------------------------------------------------------------
    // Branches: string dtors on this+0xc then this+8, vtable republished at this+4, flags bit 0
    // clear and set (operator delete with the whole self lane).

    #[test]
    fn chat_event_dtor_boundary() {
        run_calls(a_chat_event_dtor, 0x0026_8048, 24, &|c, r, seed| {
            fill(c, r, CHAT_DTOR_OBJ, 0x20 / 4);
            let this = join_hi(if seed % 3 == 0 { r.next_u32() } else { 0 }, CHAT_DTOR_OBJ);
            let flags = match seed % 6 {
                0 => 0,
                1 => 1,
                2 => 2,
                3 => 3,
                4 => 0x1_0000_0000,
                _ => join_hi(r.next_u32(), r.next_u32()),
            };
            c.g[A0][0] = this;
            c.g[A1][0] = flags;
            c.g[A2][0] = 0;
            c.g[A3][0] = 0;
        });
    }

    // --- ChatEvent_Clone. -----------------------------------------------------------------------
    // Branches: none; allocator (0x10, 0x480498, 0x20000000, 0), the two strings at +8/+0xc copied
    // through temporaries and into the clone (real copy and destroy bodies run on the old side, the
    // entries of both are dropped from its call list as the typed side runs them as bx cores),
    // event code 0xde/vtable 0x00481230 stored, whole allocator v0 returned. Reference counts of
    // the source texts are 0..3, so every copy shares its buffer; not reached: the negative
    // (shared empty string) count, whose `AssignCStr` detour is covered by the bx tests.

    wrapped!(new_chat_clone, a_chat_event_clone);

    fn chat_clone_map(_c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        match r[0] as u32 {
            0x0031_7fe8 | 0x0031_8260 => fakes::Map::Drop(0),
            _ => fakes::Map::Keep,
        }
    }

    #[test]
    fn chat_event_clone_boundary() {
        fakes::boundary_mapped(
            new_chat_clone,
            16,
            &|c, seed| {
                let entry = 0x0026_80a8;
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
                c.pc = entry;
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
                c.bus.write64(RESULT, 0);
                c.bus.write64(JOURNAL, 0);
                fill(c, &mut r, CHAT_CLONE_SRC, 0x40 / 4);
                // Two texts with headers (refcount, length, capacity) in front of them.
                for (i, slot) in [8u32, 0xc].into_iter().enumerate() {
                    let text = CHAT_CLONE_SRC + 0x100 + 0x40 * i as u32 + 0xc;
                    put32(c, text - 0xc, (seed + i as u32) % 4);
                    put32(c, text - 8, 3);
                    put32(c, text - 4, 3);
                    c.bus.write32(text, 0x0063_6261);
                    put32(c, CHAT_CLONE_SRC + slot, text);
                }
                put32(c, CFG + CFG_REAL_STR, 1);
                let ans = join_hi(if seed % 3 == 0 { r.next_u32() } else { 0 }, ALLOC_BUF);
                cfg64(c, CFG_ANS_ALLOC, ans);
                c.g[A0][0] = join_hi(if seed % 4 == 0 { r.next_u32() } else { 0 }, CHAT_CLONE_SRC);
                c.g[A1][0] = sx(r.next_u32());
                c.g[A2][0] = 0;
                c.g[A3][0] = 0;
                arm(c);
            },
            chat_clone_map,
            &[],
        );
    }

    // --- NetEventE2_dtor. -----------------------------------------------------------------------
    // Branches: string dtor on this+8, vtable republished at this+4, flags bit 0 clear and set
    // (operator delete with the whole self lane).

    #[test]
    fn net_event_e2_dtor_boundary() {
        run_calls(a_net_event_e2_dtor, 0x0026_8158, 24, &|c, r, seed| {
            fill(c, r, CHAT_DTOR_OBJ, 0x20 / 4);
            let this = join_hi(if seed % 3 == 0 { r.next_u32() } else { 0 }, CHAT_DTOR_OBJ);
            let flags = match seed % 6 {
                0 => 0,
                1 => 1,
                2 => 2,
                3 => 3,
                4 => 0x1_0000_0000,
                _ => join_hi(r.next_u32(), r.next_u32()),
            };
            c.g[A0][0] = this;
            c.g[A1][0] = flags;
            c.g[A2][0] = 0;
            c.g[A3][0] = 0;
        });
    }
}

#[cfg(test)]
mod delete_path_tests {
    use super::*;
    use crate::difftest::Rng;
    use crate::login_fakes::*;

    const LONGEST: usize = 0x4f;

    fn delete_path(c: &mut Cpu, r: &mut Rng, _: &mut Script, seed: u32) {
        let length = [0, 1, 0x12, LONGEST, 0x50, 0x200][seed as usize];
        let name = text(c, 0, &letters(length));
        args(c, &[pointer(r, name), rand64(r)]);
    }

    fn row(seeds: u32) -> Row {
        Row {
            entry: 0x0026_6240,
            table: TYPED,
            seeds,
            fixture: delete_path,
            exits: &[(
                &[SLOGIN_MC_GET_PORT_SLOT, PS2_MEMCARD_SET_STATE_ERROR],
                Some(0xd),
            )],
        }
    }

    #[test]
    fn cshared_login_man_mc_delete_path_boundary() {
        check(row(4));
    }

    #[test]
    fn a_long_path_is_cut() {
        for seed in [4, 5] {
            let (outcome, _) = alone(row(6), seed);
            assert_eq!(outcome.calls[1].lent, [letters(LONGEST)]);
        }
    }
}
