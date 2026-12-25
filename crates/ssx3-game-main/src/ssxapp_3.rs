//! `ssxapp_3` (main), native (`docs/plans/single-loop.md`, cluster n24, list
//! `list-n24-main-ssxapp-3`): applying the display options to the BE graphics interface and
//! flushing the pad queue.
//!
//! The options record at `0x535610`, the `gp + 0x2a90` graphics manager and its vtable at
//! `+0x10d8` stay at their guest addresses and layouts, reached through the named offsets below.
//! Calls into code that is still register-level go through `call_full` by address with whole
//! 64-bit argument lanes, so the call logs match the generated bodies'. The options record's
//! three by-value `GetOptions()` copies to the old stack frame only feed the display mode and
//! the two option bytes, so the typed body reads those words/bytes directly from `0x535610` at
//! the same points (after the BE calls and after the first graphics-manager call); it does not
//! write the stack copies.
//!
//! Floats: none; the display mode is bit extraction and the option bytes are signed bytes.
//!
//! `ssx_LoadNetModules` formats the NETCNF and SPDUART argument strings with the owned
//! `sprintf` (`ssx3_game_sys::printf`) into a `with_stack` frame of the old size (`0x140`
//! bytes, the `0x100`-byte buffer at `frame+0`) lent to `bxIop_loadModule`.
//!
//! `SSXApp_ParseCommandLine` (0x227bf0) keeps the `-name` file argument as a Rust text value
//! (the `cBXString` the old body built on its stack): the owned `bx_string_*_value` cores
//! (`ctor_cstr`, `assign`, `dtor`, `alloc_copy`, `temp_to`) do what its `cBXString` calls did,
//! `strrchr`/`strchr` are called by address as the `ReverseFind`/`FindChar` wrappers did, `Right`
//! and `Left` are written on values here. Only the persistent members (`self + 0xc4/0xc8`,
//! `AssignCStr`) stay guest objects.
//!
//! `CrowdMan2d_InitSlot` (0x229910): the four mesh corners the graphics manager's virtual
//! `GetMeshQuad` slot fills (and its uv/colour out-arrays) live in the old `0x160`-byte frame at
//! the old offsets, lent to that one virtual call and read back (a real ABI boundary: the callee
//! is reached through a vtable slot and writes the buffers); everything after is `VuF32` lane
//! arithmetic in Rust (the old `vu0` multiply-accumulate, sub, scale and add order).
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, stale
//! argument registers for callees that ignore them, and the incidental `v0` of the void paths
//! (the adapter leaves the last callee result untouched). Kernel services: none.

use crate::call::{JOB_RA, Unwound, call_ptr};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_bx::bxstring as bx;
use ssx3_game_sys::printf::{Arg, sprintf_guest_format};

use crate::ps2f::VuF32;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

/// `cBE_getBE()` (0x14dc80).
const BE_GET_INSTANCE: u32 = 0x0014_dc80;
/// `cBE_getInterface(be, kind)` (0x14dd58).
const BE_GET_INTERFACE: u32 = 0x0014_dd58;
/// `PadQueue_Flush(queue)` (0x326c60).
const PAD_QUEUE_FLUSH: u32 = 0x0032_6c60;

/// `bxIop_loadModule(loader, path, wait, argLen, args)` (0x319718).
const IOP_LOAD_MODULE: u32 = 0x0031_9718;
/// `bxIop_installPowerOffHandler(loader)` (0x319930), `bxIop_loadMsifrpc(loader)` (0x3197d0).
const IOP_INSTALL_POWER_OFF: u32 = 0x0031_9930;
const IOP_LOAD_MSIFRPC: u32 = 0x0031_97d0;
/// `THREAD_yieldticks(ticks)` (0x3e52b0) and `func_0040B130(0)` (0x40b130).
const THREAD_YIELD_TICKS: u32 = 0x003e_52b0;
const NET_PRE_VOIP: u32 = 0x0040_b130;
/// `voipRpc_bind()` (0x3f6a40) / `voipRpc_unbind()` (0x3f6ab0) and
/// `cUsbKeyboard_createInstance()` (0x266788).
const VOIP_BIND: u32 = 0x003f_6a40;
const VOIP_UNBIND: u32 = 0x003f_6ab0;
const USB_KEYBOARD_CREATE: u32 = 0x0026_6788;

/// `gp + 0xda4`: the IOP module loader; `gp - 0x704`: the network-adapter-loaded flag.
const GP_IOP_LOADER: u32 = 0xda4;
const GP_NET_LOADED: u32 = 0x704;

/// The module paths and argument strings (`0x47xxxx` data) and the dial-up string pieces.
const STR_USBD: u32 = 0x0047_a988;
const STR_USBD_ARGS: u32 = 0x0047_a998;
const STR_USBKB: u32 = 0x0047_a9c8;
const STR_USBKB_ARGS: u32 = 0x0047_a9d8;
const STR_DEV9: u32 = 0x0047_a9e8;
const STR_INET: u32 = 0x0047_a9f8;
const STR_INET_ARGS: u32 = 0x0047_aa08;
const STR_ICON_FORMAT: u32 = 0x0047_aa20;
const STR_NETCNF: u32 = 0x0047_aa58;
const STR_INETCTL: u32 = 0x0047_aa68;
const STR_INETCTL_ARGS: u32 = 0x0047_aa78;
const STR_SMAP: u32 = 0x0047_aa90;
const STR_DIAL_FORMAT: u32 = 0x0047_aaa0;
const STR_SPDUART: u32 = 0x0047_aac8;
const STR_PPPOE: u32 = 0x0047_aad8;
const STR_LIBNET: u32 = 0x0047_aae8;
const STR_DRTYSCKF: u32 = 0x0047_aaf8;
const STR_LGAUD: u32 = 0x0047_ab08;
const STR_LGAUD_ARGS: u32 = 0x0047_ab18;
const STR_VOIPF: u32 = 0x0047_ab30;
const STR_PPP: u32 = 0x004a_29f8;
/// The two strings both argument formats print (`"cdrom0:\\"`, `";1"`).
const STR_CDROM: u32 = 0x0047_9918;
const STR_SUFFIX: u32 = 0x004a_29f0;
/// The `sprintf` buffer (`0x100` bytes) at the base of the `0x140`-byte frame.
const NET_BUFFER_BYTES: usize = 0x100;
const NET_FRAME: u32 = 0x140;

/// `strcmp` (0x41aa88), `strchr` (0x416404), `strrchr` (0x41acc0) and
/// `cBXString_AssignCStr(cell, text)` (0x3184e8).
const STRCMP: u32 = 0x0041_aa88;
const STRCHR: u32 = 0x0041_6404;
const STRRCHR: u32 = 0x0041_acc0;
const BX_ASSIGN_CSTR: u32 = 0x0031_84e8;

/// The command-line option names (`D_004A29B0`, `D_0047A7D8`, `D_0047A7E8`, `D_004A29B8`,
/// `D_004A29C0`, `D_0047A7F8`) and the app members they set.
const OPT_NAME: u32 = 0x004a_29b0;
const OPT_B: u32 = 0x0047_a7d8;
const OPT_C: u32 = 0x0047_a7e8;
const OPT_FLAG_60: u32 = 0x004a_29b8;
const OPT_CLEAR_64: u32 = 0x004a_29c0;
const OPT_FLAG_74: u32 = 0x0047_a7f8;
const APP_NAME_STEM: u32 = 0xcc;
const APP_STRING_C4: u32 = 0xc4;
const APP_STRING_C8: u32 = 0xc8;
const APP_FLAG_60: u32 = 0x60;
const APP_FLAG_64: u32 = 0x64;
const APP_FLAG_74: u32 = 0x74;
/// `gp + 0x1450` (`D_004A4540`): set from `self + 0x64 == 0`.
const GP_CMDLINE_FLAG: u32 = 0x1450;

/// `gp + 0x2a90`: graphics manager (above); its vtable slot `+0x308` (this delta, `lh`) / `+0x30c`
/// (function) is `GetMeshQuad(this, model, 0, pos, uv, col)`.
const GFX_GET_MESH_QUAD_SLOT: u32 = 0x308;
/// `gp + 0x16c8`: the resource handle tables the model lookup walks.
const GP_HANDLE_TABLES: u32 = 0x16c8;
/// `gp - 0x51f0`: the crowd quad half-extent factor.
const GP_CROWD_QUAD_SCALE: u32 = 0x51f0;
/// The `CrowdMan2d_InitSlot` frame and the buffers the virtual call fills.
const INIT_SLOT_FRAME: u32 = 0x160;
const INIT_SLOT_POS: u32 = 0x40;
const INIT_SLOT_UV: u32 = 0x70;
const INIT_SLOT_COL: u32 = 0x90;
/// Crowd slots: ids at `self + 8 + 4*i`, 0x40-byte slots (pos, dx, dy) at `self + 0x210 + 0x40*i`.
const CROWD_IDS: u32 = 0x8;
const CROWD_SLOT_POS: u32 = 0x210;
const CROWD_SLOT_DX: u32 = 0x220;
const CROWD_SLOT_DY: u32 = 0x230;
/// The model's matrix and the quad scale constants (0.5, 150.0).
const MODEL_MATRIX: u32 = 0x10;
const HALF: VuF32 = VuF32(0x3f00_0000);
const CROWD_LIFT: VuF32 = VuF32(0x4316_0000);

type V4 = [VuF32; 4];

// --- Guest globals, data and field offsets. ----------------------------------------------------

/// `gp - 0x850`: the pad queue pointer.
const GP_PAD_QUEUE: u32 = 0x850;
/// `gp + 0x2a90`: the graphics manager singleton.
const GP_GRAPHICS_MAN: u32 = 0x2a90;
/// `cGraphicsMan` vtable pointer at `+0x10d8`.
const GFX_VTABLE: u32 = 0x10d8;

/// `D_00535610`: the `0x288`-byte options record.
const OPTIONS: u32 = 0x0053_5610;
const OPTIONS_B5: u32 = 5;
const OPTIONS_B6: u32 = 6;
const OPTIONS_MODE_SHIFT: u32 = 20;
const OPTIONS_MODE_MASK: u32 = 3;

/// BE interface kind 4 (graphics).
const BE_GRAPHICS_INTERFACE: u64 = 4;

/// Graphics-manager vtable slots: mode (`v40(int)`) and (b6, b5) parameters.
const GFX_SET_MODE_SLOT: u32 = 0x140;
const GFX_SET_PARAMS_SLOT: u32 = 0x60;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn gp_plus(c: &Cpu, off: u32) -> u32 {
    (c.g[GP][0] as u32).wrapping_add(off)
}

#[inline]
fn gp_minus(c: &Cpu, off: u32) -> u32 {
    (c.g[GP][0] as u32).wrapping_sub(off)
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

/// Run `f` in a scratch frame of `bytes` bytes below `sp`; `sp` is restored when `f` completes
/// normally and left lowered when it unwinds (the old prologue/epilogue).
fn with_stack<T>(c: &mut Cpu, bytes: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let old = c.g[SP][0];
    let base = (old as u32).wrapping_sub(bytes);
    c.g[SP][0] = sx(base);
    let r = f(c, base);
    if r.is_ok() {
        c.g[SP][0] = old;
    }
    r
}

// --- SSXApp_ApplyDisplayOptions (0x00228c08). -------------------------------------------------

/// `void SSXApp_ApplyDisplayOptions(void)` (0x228c08): ask and ignore the BE graphics interface,
/// read the display mode from the options record (`word0 >> 20 & 3`, mapping 1 -> 1, 2 -> 2,
/// else 0) and call the graphics manager's `v40(mode)` slot (`vt+0x140`). Then re-read the
/// graphics manager, read the options bytes `b6` and `b5` (sign-extended) and call the second
/// slot (`vt+0x60`) with `(this, b6, b5)`.
pub fn ssx_app_apply_display_options(c: &mut Cpu) -> R<()> {
    let be = call_full(c, BE_GET_INSTANCE, [0; 8])?;
    call_full(
        c,
        BE_GET_INTERFACE,
        [be, BE_GRAPHICS_INTERFACE, 0, 0, 0, 0, 0, 0],
    )?;

    let word = c.lw(OPTIONS) as u32;
    let raw_mode = (word >> OPTIONS_MODE_SHIFT) & OPTIONS_MODE_MASK;
    let mode = match raw_mode {
        1 | 2 => raw_mode as u64,
        _ => 0,
    };
    let gfx = c.lw(gp_plus(c, GP_GRAPHICS_MAN)) as u32;
    let vt = c.lw(gfx.wrapping_add(GFX_VTABLE)) as u32;
    let delta = c.lh(vt.wrapping_add(GFX_SET_MODE_SLOT)) as u32;
    let target = c.lw(vt.wrapping_add(GFX_SET_MODE_SLOT + 4)) as u32;
    let recv = sx(gfx.wrapping_add(delta));
    call_full(c, target, [recv, mode, 0, 0, 0, 0, 0, 0])?;

    let gfx = c.lw(gp_plus(c, GP_GRAPHICS_MAN)) as u32;
    let vt = c.lw(gfx.wrapping_add(GFX_VTABLE)) as u32;
    let fn_at = sx(vt.wrapping_add(GFX_SET_PARAMS_SLOT + 4));
    let delta = c.lh(vt.wrapping_add(GFX_SET_PARAMS_SLOT)) as u32;
    let recv = sx(gfx.wrapping_add(delta));
    let b6 = c.lb(OPTIONS.wrapping_add(OPTIONS_B6));
    let b5 = c.lb(OPTIONS.wrapping_add(OPTIONS_B5));
    let target = c.lw(fn_at as u32) as u32;
    call_full(c, target, [recv, b6, b5, 0, 0, 0, 0, 0])?;
    Ok(())
}

// --- SSXApp_FlushTicks (0x00227e68). ----------------------------------------------------------

/// `int SSXApp_FlushTicks(void)` (0x227e68): when the pad-queue global (`gp-0x850`) is nonzero,
/// call `PadQueue_Flush(queue)` with that whole loaded value as `a0` and return its result; else
/// return 0.
pub fn ssx_app_flush_ticks(c: &mut Cpu) -> R<u64> {
    let queue = c.lw(gp_minus(c, GP_PAD_QUEUE));
    if queue == 0 {
        return Ok(0);
    }
    call_full(c, PAD_QUEUE_FLUSH, [queue, 0, 0, 0, 0, 0, 0, 0])
}

// --- ssx_LoadNetModules (0x00228ee0). ---------------------------------------------------------

/// `bxIop_loadModule(loader, path, wait, arg_len, args)`; `loader` is read from `gp + 0xda4`.
fn load_module(c: &mut Cpu, path: u32, wait: u64, arg_len: u64, args: u32) -> R<u64> {
    let loader = c.lw(gp_plus(c, GP_IOP_LOADER));
    call_full(
        c,
        IOP_LOAD_MODULE,
        [loader, sx(path), wait, arg_len, sx(args), 0, 0, 0],
    )
}

/// Format the argument string `format(cdrom0:\\, ;1, 0[, cdrom0:\\, ;1])` into `buffer` (NUL
/// terminated) and return its length (embedded NUL included, as `sprintf` counts it).
fn net_args(c: &mut Cpu, buffer: u32, format: u32, with_icon: bool) -> u64 {
    let mut args = vec![
        Arg::GuestStr(STR_CDROM),
        Arg::GuestStr(STR_SUFFIX),
        Arg::Int(0),
    ];
    if with_icon {
        args.push(Arg::GuestStr(STR_CDROM));
        args.push(Arg::GuestStr(STR_SUFFIX));
    }
    let text = sprintf_guest_format(c, format, &args);
    if text.len() + 1 > NET_BUFFER_BYTES {
        let pc = c.pc;
        c.fatal(
            pc,
            "ssx_LoadNetModules: a module argument string overran its 0x100-byte buffer",
        );
        return 0;
    }
    for (i, b) in text.iter().enumerate() {
        c.bus.write8(buffer.wrapping_add(i as u32), *b);
    }
    c.bus.write8(buffer.wrapping_add(text.len() as u32), 0);
    text.len() as u64
}

/// `void ssx_LoadNetModules(void)` (0x228ee0): load the network IOP modules through the module
/// loader: USBD, USBKB, DEV9 (then the power-off handler), INET, NETCNF (its argument string
/// built by `sprintf`), INETCTL, SMAP, PPP, SPDUART (another `sprintf`), PPPOE (only when both
/// the SMAP and the SPDUART module loaded); then, if any network adapter loaded (`gp - 0x704`),
/// yield 10 ticks and load LIBNET, DRTYSCKF, LGAUD and VOIPF with the voice bind/unbind; finally
/// create the USB keyboard instance.
pub fn ssx_load_net_modules(c: &mut Cpu) -> R<()> {
    with_stack(c, NET_FRAME, |c, buffer| {
        load_module(c, STR_USBD, 0, 0x2b, STR_USBD_ARGS)?;
        load_module(c, STR_USBKB, 0, 0x10, STR_USBKB_ARGS)?;
        load_module(c, STR_DEV9, 0, 0, 0)?;
        let loader = c.lw(gp_plus(c, GP_IOP_LOADER));
        call_full(c, IOP_INSTALL_POWER_OFF, [loader, 0, 0, 0, 0, 0, 0, 0])?;
        load_module(c, STR_INET, 1, 0x12, STR_INET_ARGS)?;
        let len = net_args(c, buffer, STR_ICON_FORMAT, true);
        load_module(c, STR_NETCNF, 1, len.wrapping_add(1), buffer)?;
        load_module(c, STR_INETCTL, 1, 0x14, STR_INETCTL_ARGS)?;
        c.sw(gp_minus(c, GP_NET_LOADED), 0);
        let smap = load_module(c, STR_SMAP, 0, 0, 0)?;
        let smap_ok = (smap as i64) >= 0;
        if smap_ok {
            c.sw(gp_minus(c, GP_NET_LOADED), 1);
        }
        load_module(c, STR_PPP, 1, 0, 0)?;
        let len = net_args(c, buffer, STR_DIAL_FORMAT, false);
        let spduart = load_module(c, STR_SPDUART, 0, len.wrapping_add(1), buffer)?;
        if (spduart as i64) >= 0 {
            c.sw(gp_minus(c, GP_NET_LOADED), 1);
        }
        if c.lw(gp_minus(c, GP_NET_LOADED)) != 0 && smap_ok {
            load_module(c, STR_PPPOE, 1, 0, 0)?;
        }
        call_full(c, THREAD_YIELD_TICKS, [10, 0, 0, 0, 0, 0, 0, 0])?;
        if c.lw(gp_minus(c, GP_NET_LOADED)) != 0 {
            let loader = c.lw(gp_plus(c, GP_IOP_LOADER));
            call_full(c, IOP_LOAD_MSIFRPC, [loader, 0, 0, 0, 0, 0, 0, 0])?;
            load_module(c, STR_LIBNET, 1, 0, 0)?;
            call_full(c, NET_PRE_VOIP, [0; 8])?;
            load_module(c, STR_DRTYSCKF, 1, 0, 0)?;
            load_module(c, STR_LGAUD, 0, 0x12, STR_LGAUD_ARGS)?;
            let voip = load_module(c, STR_VOIPF, 0, 0, 0)?;
            if (voip as i64) >= 0 {
                call_full(c, VOIP_BIND, [0; 8])?;
            } else {
                call_full(c, VOIP_UNBIND, [0; 8])?;
            }
        }
        call_full(c, USB_KEYBOARD_CREATE, [0; 8])?;
        Ok(())
    })
}

// --- SSXApp_ParseCommandLine (0x00227bf0). ----------------------------------------------------

/// `cBXString::FindChar`/`ReverseFind` through `strchr`/`strrchr` on a text value: the byte offset
/// of the match, or -1.
fn find_offset(c: &mut Cpu, target: u32, text: u32, ch: u64) -> R<i64> {
    let found = call_full(c, target, [sx(text), ch, 0, 0, 0, 0, 0, 0])?;
    if found == 0 {
        Ok(-1)
    } else {
        Ok(sx((found as u32).wrapping_sub(text)) as i64)
    }
}

/// `cBXString::Left(text, count)` on values (a negative count is 0, a longer one the length).
fn left_value(c: &mut Cpu, text: u32, count: u64) -> R<u32> {
    let mut n = count;
    if (n as i64) >= 0 {
        let len = c.lw(text.wrapping_sub(8));
        if (len as i64) < (n as i64) {
            n = len;
        }
    } else {
        n = 0;
    }
    let tmp = bx::bx_string_alloc_copy_value(c, text, n, 0, 0)?;
    bx::bx_string_temp_to_value(c, tmp)
}

/// `cBXString::Right(text, count)` on values.
fn right_value(c: &mut Cpu, text: u32, count: u64) -> R<u32> {
    let mut n = count;
    let len = c.lw(text.wrapping_sub(8));
    if (n as i64) < 0 {
        n = 0;
    } else if (len as i64) < (n as i64) {
        n = len;
    }
    let start = sx((len as u32).wrapping_sub(n as u32));
    let tmp = bx::bx_string_alloc_copy_value(c, text, n, start, 0)?;
    bx::bx_string_temp_to_value(c, tmp)
}

/// `s = t` on a text value, then `t` is dropped.
fn assign_and_drop(c: &mut Cpu, s: u32, t: u32) -> R<u32> {
    let s = bx::bx_string_assign_value(c, s, t)?;
    bx::bx_string_dtor_value(c, t)?;
    Ok(s)
}

/// The `-name` argument: the file name without directory (after the last `/`, `\\` or `:`) and
/// without extension (before the first `.`), assigned to the string at `self + 0xcc`.
fn store_name_stem(c: &mut Cpu, this: u32, file: u64) -> R<()> {
    let mut s = bx::bx_string_ctor_cstr_value(c, file)?;
    let slash = find_offset(c, STRRCHR, s, 0x2f)?;
    let back = find_offset(c, STRRCHR, s, 0x5c)?;
    let colon = find_offset(c, STRRCHR, s, 0x3a)?;
    let last = slash.max(back.max(colon));
    if last >= 0 {
        let len = c.lw(s.wrapping_sub(8)) as u32;
        let tail = sx(len.wrapping_sub(last as u32).wrapping_sub(1));
        let t = right_value(c, s, tail)?;
        s = assign_and_drop(c, s, t)?;
    }
    let dot = find_offset(c, STRCHR, s, 0x2e)?;
    if dot >= 0 {
        let t = left_value(c, s, dot as u64)?;
        s = assign_and_drop(c, s, t)?;
    }
    let at = this.wrapping_add(APP_NAME_STEM);
    let current = c.lw(at) as u32;
    let stem = bx::bx_string_assign_value(c, current, s)?;
    c.sw(at, sx(stem));
    bx::bx_string_dtor_value(c, s)
}

/// `bool strcmp(opt, name) != 0`.
fn option_differs(c: &mut Cpu, opt: u64, name: u32) -> R<bool> {
    Ok(call_full(c, STRCMP, [opt, sx(name), 0, 0, 0, 0, 0, 0])? != 0)
}

/// `void SSXApp_ParseCommandLine(SSXApp* self, int argc, char** argv)` (0x227bf0): walk the
/// arguments from 1; an argument starting with `-` is matched against the option names in order:
/// the name option stores the stem of the next argument (see [`store_name_stem`]), two options
/// store the next argument into `self + 0xc4` / `+0xc8` (`AssignCStr`), three set `self + 0x60`
/// = 1, `+0x64` = 0, `+0x74` = 1. A value option at the end of the list ends the walk. Finally
/// `gp + 0x1450` = (`self + 0x64 == 0`).
pub fn ssx_app_parse_command_line(
    c: &mut Cpu,
    this_full: u64,
    argc_full: u64,
    argv_full: u64,
) -> R<()> {
    let this = this_full as u32;
    let argc = argc_full as i64;
    let bump = |i: u64| sx((i as u32).wrapping_add(1));
    let mut i: u64 = 1;
    let mut at = (argv_full as u32).wrapping_add(4);
    'walk: while (i as i64) < argc {
        let arg = c.lw(at);
        if c.lb(arg as u32) != 0x2d {
            at = at.wrapping_add(4);
            i = bump(i);
            continue;
        }
        let opt = sx((arg as u32).wrapping_add(1));
        if !option_differs(c, opt, OPT_NAME)? {
            i = bump(i);
            if (i as i64) >= argc {
                break 'walk;
            }
            at = at.wrapping_add(4);
            let file = c.lw(at);
            store_name_stem(c, this, file)?;
        } else if !option_differs(c, opt, OPT_B)? {
            i = bump(i);
            if (i as i64) >= argc {
                break 'walk;
            }
            at = at.wrapping_add(4);
            let text = c.lw(at);
            call_full(
                c,
                BX_ASSIGN_CSTR,
                [sx(this.wrapping_add(APP_STRING_C4)), text, 0, 0, 0, 0, 0, 0],
            )?;
        } else if !option_differs(c, opt, OPT_C)? {
            i = bump(i);
            if (i as i64) >= argc {
                break 'walk;
            }
            at = at.wrapping_add(4);
            let text = c.lw(at);
            call_full(
                c,
                BX_ASSIGN_CSTR,
                [sx(this.wrapping_add(APP_STRING_C8)), text, 0, 0, 0, 0, 0, 0],
            )?;
        } else if !option_differs(c, opt, OPT_FLAG_60)? {
            c.sw(this.wrapping_add(APP_FLAG_60), 1);
        } else if !option_differs(c, opt, OPT_CLEAR_64)? {
            c.sw(this.wrapping_add(APP_FLAG_64), 0);
        } else if !option_differs(c, opt, OPT_FLAG_74)? {
            c.sw(this.wrapping_add(APP_FLAG_74), 1);
        }
        at = at.wrapping_add(4);
        i = bump(i);
    }
    let cleared = c.lw(this.wrapping_add(APP_FLAG_64)) == 0;
    c.sw(gp_plus(c, GP_CMDLINE_FLAG), cleared as u64);
    Ok(())
}

// --- CrowdMan2d_InitSlot (0x00229910). --------------------------------------------------------

fn read_quad(c: &mut Cpu, at: u32) -> V4 {
    let q = c.bus.read128(at);
    [
        VuF32(q as u32),
        VuF32((q >> 32) as u32),
        VuF32((q >> 64) as u32),
        VuF32((q >> 96) as u32),
    ]
}

fn write_quad(c: &mut Cpu, at: u32, v: V4) {
    let q =
        (v[0].0 as u128) | (v[1].0 as u128) << 32 | (v[2].0 as u128) << 64 | (v[3].0 as u128) << 96;
    c.bus.write128(at, q);
}

/// `HandleToModel(id)`: the model record of a resource handle (0 when the first-level table has
/// no entry; a second-level entry whose high 24 bits are 0 also gives 0).
fn handle_to_model(c: &mut Cpu, id: u64) -> u32 {
    let tables = c.lw(gp_plus(c, GP_HANDLE_TABLES)) as u32;
    let root = c.lw(tables) as u32;
    let level1 = c.lw(root.wrapping_add(8)) as u32;
    let slot = ((id & 0xff) as u32).wrapping_shl(2).wrapping_add(level1);
    let entry = c.lw(slot) as u32;
    if entry == 0 {
        return 0;
    }
    let level2 = c.lw(entry.wrapping_add(0x1c)) as u32;
    let at = ((id as u32) >> 8).wrapping_shl(2).wrapping_add(level2);
    let word = c.lw(at) as u32;
    (word >> 8).wrapping_shl(2)
}

/// A point `(x, y, z, 1)` times the model matrix (rows at `mat`): the old `vu0` `mula`/`madda`/
/// `madda`/`madd` per lane.
fn mul_mv(c: &mut Cpu, mat: u32, p: V4) -> V4 {
    let rows = [
        read_quad(c, mat),
        read_quad(c, mat.wrapping_add(0x10)),
        read_quad(c, mat.wrapping_add(0x20)),
        read_quad(c, mat.wrapping_add(0x30)),
    ];
    std::array::from_fn(|l| {
        let acc = rows[0][l] * p[0];
        let acc = VuF32::madd(acc, rows[1][l], p[1]);
        let acc = VuF32::madd(acc, rows[2][l], p[2]);
        VuF32::madd(acc, rows[3][l], p[3])
    })
}

fn sub4(a: V4, b: V4) -> V4 {
    std::array::from_fn(|l| a[l] - b[l])
}

fn scale4(a: V4, k: VuF32) -> V4 {
    std::array::from_fn(|l| a[l] * k)
}

/// `void CrowdMan2d_InitSlot(CrowdMan2d* self, int index, tResourceID id)` (0x229910): store the
/// quad id, ask the graphics manager (virtual `GetMeshQuad`, `+0x308`/`+0x30c`) for the model's
/// first quad (corners in a `0x160`-byte frame at `+0x40`, uv at `+0x70`, colours at `+0x90`:
/// lent to that one call at a real vtable boundary and read back), transform the four corners
/// through the model matrix (`model + 0x10`, w = 1) and set the slot: centre = corner0 +
/// (corner3 - corner0) * 0.5 lifted by 150.0 in z, `dx` = (corner2 - corner0) * k, `dy` =
/// (corner1 - corner0) * k with `k` at `gp - 0x51f0`.
pub fn crowd_man2d_init_slot(c: &mut Cpu, this_full: u64, index_full: u64, id_full: u64) -> R<()> {
    let this = this_full as u32;
    let index = index_full as u32;
    c.sw(
        this.wrapping_add(index.wrapping_shl(2))
            .wrapping_add(CROWD_IDS),
        id_full,
    );
    let gfx = c.lw(gp_plus(c, GP_GRAPHICS_MAN)) as u32;
    let model = handle_to_model(c, id_full);
    with_stack(c, INIT_SLOT_FRAME, |c, frame| {
        let pos = frame.wrapping_add(INIT_SLOT_POS);
        let vt = c.lw(gfx.wrapping_add(GFX_VTABLE)) as u32;
        let delta = c.lh(vt.wrapping_add(GFX_GET_MESH_QUAD_SLOT)) as u32;
        let func = c.lw(vt.wrapping_add(GFX_GET_MESH_QUAD_SLOT + 4)) as u32;
        call_full(
            c,
            func,
            [
                sx(gfx.wrapping_add(delta)),
                sx(model),
                0,
                sx(pos),
                sx(frame.wrapping_add(INIT_SLOT_UV)),
                sx(frame.wrapping_add(INIT_SLOT_COL)),
                0,
                0,
            ],
        )?;
        let mat = model.wrapping_add(MODEL_MATRIX);
        let mut corners = [[VuF32::ZERO; 4]; 4];
        for (i, corner) in corners.iter_mut().enumerate() {
            let at = pos.wrapping_add(12 * i as u32);
            let p = [
                VuF32(c.lw(at) as u32),
                VuF32(c.lw(at.wrapping_add(4)) as u32),
                VuF32(c.lw(at.wrapping_add(8)) as u32),
                VuF32::ONE,
            ];
            *corner = mul_mv(c, mat, p);
        }
        let scale = VuF32(c.lw(gp_minus(c, GP_CROWD_QUAD_SCALE)) as u32);
        let half = scale4(sub4(corners[3], corners[0]), HALF);
        let centre: V4 = std::array::from_fn(|l| corners[0][l] + half[l]);
        let dx = scale4(sub4(corners[2], corners[0]), scale);
        let dy = scale4(sub4(corners[1], corners[0]), scale);
        let lift = [VuF32::ZERO, VuF32::ZERO, CROWD_LIFT, VuF32::ZERO];
        let top: V4 = std::array::from_fn(|l| centre[l] + lift[l]);
        let slot = this.wrapping_add(index.wrapping_shl(6));
        write_quad(c, slot.wrapping_add(CROWD_SLOT_POS), top);
        write_quad(c, slot.wrapping_add(CROWD_SLOT_DX), dx);
        write_quad(c, slot.wrapping_add(CROWD_SLOT_DY), dy);
        Ok(())
    })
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

fn a_ssx_app_apply_display_options(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ssx_app_apply_display_options(c);
    done_void(c, ra, r);
}

fn a_ssx_load_net_modules(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ssx_load_net_modules(c);
    done_void(c, ra, r);
}

fn a_ssx_app_flush_ticks(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = ssx_app_flush_ticks(c);
    done_u64(c, ra, r);
}

fn a_ssx_app_parse_command_line(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (this, argc, argv) = (c.g[A0][0], c.g[A1][0], c.g[A2][0]);
    let r = ssx_app_parse_command_line(c, this, argc, argv);
    done_void(c, ra, r);
}

fn a_crowd_man2d_init_slot(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let (this, index, id) = (c.g[A0][0], c.g[A1][0], c.g[A2][0]);
    let r = crowd_man2d_init_slot(c, this, index, id);
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0022_8c08,
        a_ssx_app_apply_display_options,
        "SSXApp_ApplyDisplayOptions",
    ),
    (0x0022_7e68, a_ssx_app_flush_ticks, "SSXApp_FlushTicks"),
    (0x0022_8ee0, a_ssx_load_net_modules, "ssx_LoadNetModules"),
    (
        0x0022_7bf0,
        a_ssx_app_parse_command_line,
        "SSXApp_ParseCommandLine",
    ),
    (0x0022_9910, a_crowd_man2d_init_slot, "CrowdMan2d_InitSlot"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, elf_image, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, GP, RA, SP, T0, V0};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_ee_rt::funcs::{FnEntry, register_functions};
    use std::ptr::addr_of_mut;

    /// This module's gate word and magic (`target/gate/native/n24/gates.tsv`, row `ssxapp_3`).
    const GATE: u32 = DATA + 0x35e0;
    const MAGIC: u32 = 0x5e24_002f;

    /// This module's private fixture range: DATA + 0x128_0000 .. DATA + 0x12c_0000.
    const F: u32 = DATA + 0x128_0000;
    const GFX: u32 = F + 0x1000;
    const VT: u32 = F + 0x4000;
    const QUEUE: u32 = F + 0x5000;

    const ENTRY_APPLY_DISPLAY_OPTIONS: u32 = 0x0022_8c08;
    const ENTRY_FLUSH_TICKS: u32 = 0x0022_7e68;

    fn put16(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
    }

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put8(c: &mut Cpu, a: u32, v: u8) {
        c.bus.write8(a, v);
    }

    // --- Gated fake callees. ------------------------------------------------------------------

    macro_rules! gated_fake {
        ($fake:ident, $target:expr, $shard:ident, $generated:ident) => {
            fn $fake(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c, prev_cell($fake), ssx3_ee::$shard::$generated);
                }
                let ra = c.g[RA][0] as u32;
                fakes::fake(c, $target, ra);
            }
        };
    }

    gated_fake!(fake_be_get, 0x0014_dc80, s01, f_0014dc80__generated);
    gated_fake!(fake_be_iface, 0x0014_dd58, s01, f_0014dd58__generated);
    gated_fake!(
        fake_pad_queue_flush,
        0x0032_6c60,
        s10,
        f_00326c60__generated
    );

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            use std::ptr::addr_of_mut;
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_0014DC80),
                fake_be_get,
                prev_cell(fake_be_get),
            );
            hook(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_0014DD58),
                fake_be_iface,
                prev_cell(fake_be_iface),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00326C60),
                fake_pad_queue_flush,
                prev_cell(fake_pad_queue_flush),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[GP][0] = GAME_GP as u64;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        arm(c);
        r
    }

    // --- SSXApp_ApplyDisplayOptions. ---------------------------------------------------------
    // Branches: all four display modes 0/1/2/3 (the 1, 0, 2 and default arms), both BE calls, both
    // graphics vtable slots with signed deltas, and signed/unsigned option bytes b5/b6. Not
    // reached: the unaligned copy loops (the options record at 0x535610 is always 8-aligned) and
    // unwind returns (`fake_det` always returns to `ra`).

    fn old_apply_display_options(c: &mut Cpu) {
        ssx3_ee::s05::f_00228c08__generated(c);
    }

    fn new_apply_display_options(c: &mut Cpu) {
        a_ssx_app_apply_display_options(c);
    }

    #[test]
    fn ssx_app_apply_display_options_boundary() {
        fakes::boundary(
            old_apply_display_options,
            new_apply_display_options,
            80,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_APPLY_DISPLAY_OPTIONS);
                fill(c, &mut r, VT, 0x180 / 4);
                let d1 = ((seed % 9) as i32 - 4) * 4;
                let d2 = ((seed / 3) as i32 % 9 - 4) * 4;
                put16(c, VT.wrapping_add(GFX_SET_MODE_SLOT), d1 as i16 as u16);
                put32(c, VT.wrapping_add(GFX_SET_MODE_SLOT + 4), fakes::FAKE);
                put16(c, VT.wrapping_add(GFX_SET_PARAMS_SLOT), d2 as i16 as u16);
                put32(c, VT.wrapping_add(GFX_SET_PARAMS_SLOT + 4), fakes::FAKE);
                put32(c, GFX.wrapping_add(GFX_VTABLE), VT);
                put32(c, GAME_GP.wrapping_add(GP_GRAPHICS_MAN), GFX);

                fill(c, &mut r, OPTIONS, 0x288 / 4);
                let w0 = (r.next_u32() & !(3 << OPTIONS_MODE_SHIFT))
                    | ((seed % 4) << OPTIONS_MODE_SHIFT);
                put32(c, OPTIONS, w0);
                let bytes = [0x00u8, 0x01, 0x7f, 0x80, 0xff, 0x5a, 0xa5];
                put8(
                    c,
                    OPTIONS.wrapping_add(OPTIONS_B5),
                    bytes[(seed % bytes.len() as u32) as usize],
                );
                put8(
                    c,
                    OPTIONS.wrapping_add(OPTIONS_B6),
                    bytes[((seed / 4 + 2) % bytes.len() as u32) as usize],
                );
            },
        );
    }

    // --- SSXApp_FlushTicks. ------------------------------------------------------------------
    // Branches: pad-queue global zero (return 0, no call) and nonzero (call PadQueue_Flush with
    // the loaded queue pointer). Not reached: unwind returns (`fake_det` always returns to `ra`).

    fn old_flush_ticks(c: &mut Cpu) {
        ssx3_ee::s05::f_00227e68__generated(c);
    }

    fn new_flush_ticks(c: &mut Cpu) {
        a_ssx_app_flush_ticks(c);
    }

    #[test]
    fn ssx_app_flush_ticks_boundary() {
        fakes::boundary(old_flush_ticks, new_flush_ticks, 48, &|c, seed| {
            let _ = prepare(c, seed, ENTRY_FLUSH_TICKS);
            let queue = if seed % 3 == 0 { 0 } else { QUEUE };
            put32(c, GAME_GP.wrapping_sub(GP_PAD_QUEUE), queue);
        });
    }

    // --- ssx_LoadNetModules. -----------------------------------------------------------------
    // Branches: SMAP module result negative / nonnegative; SPDUART result negative / nonnegative
    // (all four adapter-flag outcomes: none, either, both, so PPPOE runs only with SMAP loaded
    // and the flag set); VOIPF result negative / nonnegative (bind vs unbind) when an adapter
    // loaded; no adapter (no VOIP loads). The real `sprintf` is folded into the old body; the
    // loader fake copies the argument bytes it is given, so both argument strings are checked.

    const NET_CFG: u32 = F + 0x6000;
    const GP_LOADER_VALUE: u32 = F + 0x6200;
    /// The loader calls so far, and for each its argument length and bytes.
    const NET_LOADS: u32 = F + 0x6300;
    const NET_ARGS: u32 = F + 0x6400;

    fn put_cstr(c: &mut Cpu, at: u32, s: &str) {
        for (i, b) in s.bytes().chain(Some(0)).enumerate() {
            c.bus.write8(at + i as u32, b);
        }
    }

    /// Copy the argument bytes of a loader call to RAM, all of them: two of the strings hold a
    /// zero byte, and the comparison of the calls takes two stack buffers as equal.
    fn record_module_args(c: &mut Cpu) {
        let (len, args) = (c.g[A3][0] as u32, c.g[T0][0] as u32);
        assert!(len <= NET_BUFFER_BYTES as u32, "argument length {len:#x}");
        let n = c.bus.read32(NET_LOADS);
        put32(c, NET_LOADS, n + 1);
        let at = NET_ARGS + 0x110 * n;
        put32(c, at, len);
        for i in 0..len {
            let b = c.bus.read8(args.wrapping_add(i));
            put8(c, at + 0x10 + i, b);
        }
    }

    macro_rules! net_fakes {
        ($($name:ident $target:expr, $shard:ident $slot:ident $gen:ident;)*) => {
            $(
                fn $name(c: &mut Cpu) {
                    if c.bus.read32(GATE) != MAGIC {
                        return fall_back(c, prev_cell($name), ssx3_ee::$shard::$gen);
                    }
                    if $target == IOP_LOAD_MODULE {
                        record_module_args(c);
                    }
                    let ra = c.g[RA][0] as u32;
                    fakes::fake(c, $target, ra);
                }
            )*

            fn arm_net() {
                static ONCE: std::sync::Once = std::sync::Once::new();
                ONCE.call_once(|| {
                    $(
                        hook(
                            std::ptr::addr_of_mut!(ssx3_ee::$shard::$slot),
                            $name,
                            prev_cell($name),
                        );
                    )*
                });
            }
        };
    }

    net_fakes! {
        fake_net_load IOP_LOAD_MODULE, s10 OVERRIDE_00319718 f_00319718__generated;
        fake_net_power_off IOP_INSTALL_POWER_OFF, s10 OVERRIDE_00319930 f_00319930__generated;
        fake_net_msifrpc IOP_LOAD_MSIFRPC, s10 OVERRIDE_003197D0 f_003197d0__generated;
        fake_net_yield THREAD_YIELD_TICKS, s14 OVERRIDE_003E52B0 f_003e52b0__generated;
        fake_net_pre_voip NET_PRE_VOIP, s15 OVERRIDE_0040B130 f_0040b130__generated;
        fake_net_bind VOIP_BIND, s14 OVERRIDE_003F6A40 f_003f6a40__generated;
        fake_net_unbind VOIP_UNBIND, s14 OVERRIDE_003F6AB0 f_003f6ab0__generated;
        fake_net_keyboard USB_KEYBOARD_CREATE, s07 OVERRIDE_00266788 f_00266788__generated;
    }

    /// `sprintf` runs for real inside the old body (folded); the typed side formats natively.
    fn net_sprintf(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(net_sprintf),
                ssx3_ee::s15::f_00417828__generated,
            );
        }
        fakes::fold(c, ssx3_ee::s15::f_00417828__generated)
    }

    fn arm_net_sprintf() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_00417828),
                net_sprintf,
                prev_cell(net_sprintf),
            );
        });
    }

    /// Module answers: SMAP, SPDUART and VOIPF results come from the fixture (negative or not).
    fn net_map(c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        if r[0] as u32 != IOP_LOAD_MODULE {
            return fakes::Map::Keep;
        }
        let path = r[2] as u32;
        let which = match path {
            STR_SMAP => Some(0),
            STR_SPDUART => Some(8),
            STR_VOIPF => Some(16),
            _ => None,
        };
        match which {
            Some(o) => fakes::Map::AsWith(*r, c.bus.read64(NET_CFG + o)),
            None => fakes::Map::Keep,
        }
    }

    /// The two format strings, the modules' answers (SMAP, SPDUART and VOIPF fail or not).
    fn net_setup(c: &mut Cpu, seed: u32) {
        let _r = prepare(c, seed, 0x0022_8ee0);
        // The real `sprintf` (folded into the old body) reads the game's jump tables,
        // locale and reent: load the image before the fixture's own writes.
        elf_image(c);
        arm_net();
        arm_net_sprintf();
        put_cstr(
            c,
            STR_ICON_FORMAT,
            "icon=%sCNF\\SYS_NET.ICO%s%ciconsys=%sCNF\\ICON.SYS%s",
        );
        put_cstr(c, STR_DIAL_FORMAT, "dial=%sCNF\\DIAL_SPD.CNF%s%c-nogci");
        put_cstr(c, STR_CDROM, "cdrom0:\\");
        put_cstr(c, STR_SUFFIX, ";1");
        put32(c, GAME_GP.wrapping_add(GP_IOP_LOADER), GP_LOADER_VALUE);
        put32(c, GAME_GP.wrapping_sub(GP_NET_LOADED), 0x1234_5678);
        let smap = [0u64, 0xffff_ffff_ffff_ffff, 3, 0xffff_ffff_0000_0000][(seed % 4) as usize];
        let spd = [0u64, 0xffff_ffff_ffff_fffe, 1, 0x8000_0000_0000_0000][(seed / 4 % 4) as usize];
        let voip = [0u64, 0xffff_ffff_ffff_ffff, 7][(seed / 16 % 3) as usize];
        c.bus.write64(NET_CFG, smap);
        c.bus.write64(NET_CFG + 8, spd);
        c.bus.write64(NET_CFG + 16, voip);
    }

    #[test]
    fn ssx_load_net_modules_boundary() {
        fakes::boundary_mapped(
            ssx3_ee::s05::f_00228ee0__generated,
            a_ssx_load_net_modules,
            64,
            &net_setup,
            net_map,
            &[],
        );
    }

    /// Any of the calls unwinds (the generated body's two `sprintf` calls run for real).
    #[test]
    fn ssx_load_net_modules_unwinds() {
        fakes::boundary_mapped_unwinding(
            ssx3_ee::s05::f_00228ee0__generated,
            a_ssx_load_net_modules,
            // Every answer (4 x 4 x 3 rounds) with every call.
            48 * 23,
            23,
            &net_setup,
            net_map,
            &[],
        );
    }

    // --- Shared fixtures of the two string/crowd boundary tests. -----------------------------
    // Both run in a child process: they register the real `cBXString` family and its leaves in
    // the function table (`register_functions`), which the other tests of this file must not see.

    fn in_child(test: &str, env: &str) {
        let name = format!(
            "{}::{}",
            module_path!().split_once("::").map_or("", |p| p.1),
            test
        );
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args([name.as_str(), "--exact", "--test-threads=1", "--nocapture"])
            .env(env, "1")
            .output()
            .unwrap();
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        assert!(
            out.status.success() && text.contains("1 passed"),
            "child run of {name}:\n{text}"
        );
    }

    const EMPTY_STRING: u32 = 0x0048_dcd4;
    const GP_EMPTY_STRING: u32 = 0xda0;
    const HEAP_NEXT: u32 = F + 0x1_0020;
    const HEAP: u32 = F + 0x2_0000;

    fn put_text(c: &mut Cpu, a: u32, text: &[u8]) {
        for (i, b) in text.iter().enumerate() {
            c.bus.write8(a.wrapping_add(i as u32), *b);
        }
        c.bus.write8(a.wrapping_add(text.len() as u32), 0);
    }

    /// A static string: negative count, length and capacity words, the characters.
    fn put_static_string(c: &mut Cpu, text_at: u32, text: &[u8]) {
        put32(c, text_at.wrapping_sub(0xc), 0xffff_ffff);
        put32(c, text_at.wrapping_sub(8), text.len() as u32);
        put32(c, text_at.wrapping_sub(4), text.len() as u32);
        put_text(c, text_at, text);
    }

    macro_rules! leaf_fakes {
        ($($name:ident $shard:ident $generated:ident |$c:ident| $body:block)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c, prev_cell($name), ssx3_ee::$shard::$generated);
                    }
                    $body
                    $c.pc = $c.g[RA][0] as u32;
                }
            )*
        };
    }

    leaf_fakes! {
        fake_alloc_named s10 f_00317e30__generated |c| {
            let p = c.bus.read32(HEAP_NEXT);
            c.bus.write32(HEAP_NEXT, p.wrapping_add(0x80));
            c.g[V0][0] = p as u64;
        }
        fake_free s10 f_00317e98__generated |c| {
            c.g[V0][0] = 0;
        }
        fake_memcpy s15 f_0041605c__generated |c| {
            let dst = c.g[A0][0] as u32;
            let src = c.g[A1][0] as u32;
            let n = u32::min(c.g[A2][0] as u32, 0x400);
            for i in 0..n {
                let b = c.bus.read8(src.wrapping_add(i));
                c.bus.write8(dst.wrapping_add(i), b);
            }
            c.g[V0][0] = c.g[A0][0];
        }
        fake_strlen s15 f_00416810__generated |c| {
            let ptr = c.g[A0][0] as u32;
            let mut n = 0u32;
            while n < 0x400 && c.bus.read8(ptr.wrapping_add(n)) != 0 {
                n += 1;
            }
            c.g[V0][0] = n as u64;
        }
    }

    fn fake_assign_cstr(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_assign_cstr),
                ssx3_ee::s10::f_003184e8__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, BX_ASSIGN_CSTR, ra);
    }

    fn arm_leaves(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E30),
                fake_alloc_named,
                prev_cell(fake_alloc_named),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E98),
                fake_free,
                prev_cell(fake_free),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_0041605C),
                fake_memcpy,
                prev_cell(fake_memcpy),
            );
            hook(
                addr_of_mut!(ssx3_ee::s15::OVERRIDE_00416810),
                fake_strlen,
                prev_cell(fake_strlen),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_003184E8),
                fake_assign_cstr,
                prev_cell(fake_assign_cstr),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    // --- SSXApp_ParseCommandLine. -------------------------------------------------------------
    // The real `cBXString` family, `strchr`/`strrchr`/`strcmp` run on both sides over a bump
    // allocator; `AssignCStr` (called directly by both) is a logged fake. The old body's string
    // wrappers (ctor_cstr, assign, dtor, Left, Right, FindChar, ReverseFind and what they call
    // among themselves) are dropped from its call log: the typed side calls their cores.
    // Branches: every option (name, B, C, flag 60, clear 64, flag 74), a non-option argument, an
    // unknown option, a value option last in the list (ends the walk), `argc` of 1, name
    // arguments with `/`, `\`, `:` (last separator wins) and with several dots (first dot ends
    // the stem), without either, and `self + 0x64` zero and nonzero at the end. Not reached: a
    // name argument whose stem is empty (`dir/`, `.x`): the empty result goes through
    // `ctor_copy`'s `AssignCStr` path, whose entries the old wrapper log cannot be compared to
    // the typed side's lent-cell call (the typed core is the same code, only its call log
    // differs); callee unwinds (the boundary fakes never unwind).

    const P_SELF: u32 = F + 0x1_1000;
    const P_ARGV: u32 = F + 0x1_2000;
    const P_STRINGS: u32 = F + 0x1_3000;

    static PARSE_LISTS: &[&[&str]] = &[
        &["game"],
        &["game", "-name", "C:\\data\\run.one.two"],
        &[
            "game",
            "-name",
            "dir/sub/file.ext",
            "-in",
            "inp",
            "-out",
            "outp",
        ],
        &["game", "-name", "plain", "-d", "-nv", "-x"],
        &["game", "positional", "-zzz", "-x", "tail"],
        &["game", "-in"],
        &["game", "-out", "o1", "-name"],
        &["game", "-name", "a:b/c\\d.e"],
        &[
            "game", "-nv", "-d", "-name", "x.y.z", "-in", "i", "-out", "o",
        ],
        &["game", "-", "-name", "q"],
    ];

    fn parse_fn_table() -> &'static [FnEntry] {
        static TABLE: std::sync::OnceLock<Vec<FnEntry>> = std::sync::OnceLock::new();
        TABLE
            .get_or_init(|| {
                const REAL: [u32; 23] = [
                    0x0031_7e30,
                    0x0031_7e98,
                    0x0031_7fe8,
                    0x0031_8040,
                    0x0031_80b8,
                    0x0031_8120,
                    0x0031_8188,
                    0x0031_81e8,
                    0x0031_8260,
                    0x0031_82d8,
                    0x0031_83d8,
                    0x0031_8448,
                    0x0031_84e8,
                    0x0031_8540,
                    0x0031_8c18,
                    0x0031_8ca0,
                    0x0031_9028,
                    0x0031_90a8,
                    0x0041_605c,
                    0x0041_6810,
                    0x0041_6404,
                    0x0041_acc0,
                    0x0041_aa88,
                ];
                ssx3_ee::FUNCTIONS
                    .iter()
                    .filter(|e| REAL.contains(&e.start))
                    .copied()
                    .collect()
            })
            .as_slice()
    }

    fn parse_map(_c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        match r[0] as u32 {
            0x0031_7fe8 | 0x0031_8040 | 0x0031_80b8 | 0x0031_8120 | 0x0031_8188 | 0x0031_81e8
            | 0x0031_8260 | 0x0031_82d8 | 0x0031_83d8 | 0x0031_8448 | 0x0031_8540 | 0x0031_8c18
            | 0x0031_8ca0 | 0x0031_9028 | 0x0031_90a8 => fakes::Map::Drop(0),
            _ => fakes::Map::Keep,
        }
    }

    fn setup_parse(c: &mut Cpu, seed: u32) {
        register_functions(parse_fn_table());
        let mut r = prepare(c, seed, 0x0022_7bf0);
        arm_leaves(c);
        put_static_string(c, EMPTY_STRING, b"");
        put32(c, GAME_GP.wrapping_add(GP_EMPTY_STRING), EMPTY_STRING);
        put32(c, HEAP_NEXT, HEAP);
        put_text(c, OPT_NAME, b"name");
        put_text(c, OPT_B, b"in");
        put_text(c, OPT_C, b"out");
        put_text(c, OPT_FLAG_60, b"d");
        put_text(c, OPT_CLEAR_64, b"nv");
        put_text(c, OPT_FLAG_74, b"x");
        fill(c, &mut r, P_SELF, 0x100 / 4);
        for off in [APP_NAME_STEM, APP_STRING_C4, APP_STRING_C8] {
            put32(c, P_SELF + off, EMPTY_STRING);
        }
        put32(c, P_SELF + APP_FLAG_64, seed & 1);
        put32(c, GAME_GP.wrapping_add(GP_CMDLINE_FLAG), 0x5555_aaaa);
        let list = PARSE_LISTS[(seed as usize / 2) % PARSE_LISTS.len()];
        let mut at = P_STRINGS;
        for (i, arg) in list.iter().enumerate() {
            put32(c, P_ARGV + 4 * i as u32, at);
            put_text(c, at, arg.as_bytes());
            at += 0x40;
        }
        c.g[A0][0] = sx(P_SELF);
        c.g[A1][0] = sx(list.len() as u32);
        c.g[A2][0] = sx(P_ARGV);
    }

    #[test]
    fn ssx_app_parse_command_line_boundary() {
        const CHILD_ENV: &str = "SSX3_MAIN_SSXAPP_3_PARSE_CHILD";
        if std::env::var_os(CHILD_ENV).is_some() {
            fakes::boundary_mapped(
                ssx3_ee::s05::f_00227bf0__generated,
                a_ssx_app_parse_command_line,
                (2 * PARSE_LISTS.len()) as u32,
                &|c, seed| setup_parse(c, seed),
                parse_map,
                &[],
            );
            return;
        }
        in_child("ssx_app_parse_command_line_boundary", CHILD_ENV);
    }

    // --- CrowdMan2d_InitSlot. -----------------------------------------------------------------
    // The virtual `GetMeshQuad` call is a logged fake (it leaves the lent corner buffer as the
    // fixture filled it, so both bodies read the same corners back). Branches: the model found
    // (matrix random), no first-level entry (model 0), a second-level word with zero high bits
    // (model 0), slot index 0..3, signed vtable deltas, random corner/matrix floats including a
    // denormal. Not reached: callee unwinds (the boundary fake never unwinds).

    const I_SELF: u32 = F + 0x3_0000;
    const I_GFX: u32 = F + 0x3_4000;
    const I_VT: u32 = F + 0x3_6000;
    const I_TABLES: u32 = F + 0x3_7000;
    const I_ROOT: u32 = F + 0x3_7100;
    const I_LEVEL1: u32 = F + 0x3_7200;
    const I_ENTRY: u32 = F + 0x3_7600;
    const I_LEVEL2: u32 = F + 0x3_7700;
    const I_MODEL: u32 = F + 0x3_8000;

    fn put_f32s(c: &mut Cpu, r: &mut Rng, at: u32, n: u32, denormal: bool) {
        for i in 0..n {
            let v = ((r.next_u32() % 4000) as f32 - 2000.0) / 16.0;
            let bits = if denormal && i == 3 { 1 } else { v.to_bits() };
            put32(c, at + 4 * i, bits);
        }
    }

    fn setup_init_slot(c: &mut Cpu, seed: u32) {
        let mut r = prepare(c, seed, 0x0022_9910);
        arm(c);
        fill(c, &mut r, I_SELF, 0x400 / 4);
        put32(c, GAME_GP.wrapping_add(GP_GRAPHICS_MAN), I_GFX);
        put32(c, I_GFX + GFX_VTABLE, I_VT);
        let delta = [0i16, 4, -4, 0x7ffc, i16::MIN][(seed % 5) as usize];
        put16(c, I_VT + GFX_GET_MESH_QUAD_SLOT, delta as u16);
        put32(c, I_VT + GFX_GET_MESH_QUAD_SLOT + 4, fakes::FAKE);
        put32(c, GAME_GP.wrapping_add(GP_HANDLE_TABLES), I_TABLES);
        put32(c, I_TABLES, I_ROOT);
        put32(c, I_ROOT + 8, I_LEVEL1);
        let low = seed % 4;
        let high = (seed / 4) % 3;
        let id = (high << 8) | low;
        put32(
            c,
            I_LEVEL1 + 4 * low,
            if seed % 7 == 3 { 0 } else { I_ENTRY },
        );
        put32(c, I_ENTRY + 0x1c, I_LEVEL2);
        let word = if seed % 5 == 2 {
            0x0000_00ab
        } else {
            ((I_MODEL >> 2) << 8) | 0x5a
        };
        put32(c, I_LEVEL2 + 4 * high, word);
        put_f32s(c, &mut r, I_MODEL + MODEL_MATRIX, 16, false);
        put32(
            c,
            GAME_GP.wrapping_sub(GP_CROWD_QUAD_SCALE),
            0.45f32.to_bits(),
        );
        // The lent corner buffer in the old frame (`sp - 0x160 + 0x40`), as the callee leaves it.
        let sp = c.g[SP][0] as u32;
        put_f32s(
            c,
            &mut r,
            sp.wrapping_sub(INIT_SLOT_FRAME) + INIT_SLOT_POS,
            12,
            seed % 9 == 0,
        );
        c.g[A0][0] = sx(I_SELF);
        c.g[A1][0] = sx(seed % 4);
        c.g[A2][0] = sx(id);
    }

    #[test]
    fn crowd_man2d_init_slot_boundary() {
        fakes::boundary(
            ssx3_ee::s05::f_00229910__generated,
            a_crowd_man2d_init_slot,
            140,
            &|c, seed| setup_init_slot(c, seed),
        );
    }
}
