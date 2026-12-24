//! `ssxapp_4` (main), native (`docs/plans/single-loop.md`, cluster n24, list
//! `list-n24-main-ssxapp-4`): the app locale / constructor / shutdown / init and the 2D crowd
//! constructor.
//!
//! The app object and the crowd object stay in guest RAM at their original layouts and are
//! reached through the named offsets below. Calls into code that is still register-level stay
//! `call_full` calls by address with whole 64-bit argument lanes (same-unit calls included, so
//! the call logs match the generated bodies').
//!
//! Floats: `SSXApp_Init` only writes the constant `1.0f` (`0x3f800000`) four times into the new
//! tint object; the old body materialises it through a PS2 FPU register and a stack copy, the
//! typed body stores the bit pattern directly.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, stack
//! temporaries (`SSXApp_LoadLocale`'s 0x288-byte copy of `0x535610`, `SSXApp_Init`'s spilled
//! pad-queue pointer and tint vector), stale argument registers for callees that ignore them,
//! the empty 40-iteration constructor loop in `CrowdMan2d_ctor` (no memory effect), and
//! volatile FPU/GPR leftovers other than the last callee's `v0` that void paths leave live.
//! Event back-edge delivery inside the fixed count loops is not reproduced (native code
//! charges no cycles; at 60 Hz no event is due in the boundary fixtures). Kernel services: none.
//! No function is held out of `TYPED`.

use crate::abi::{arg, arg64};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::ssxapp::CrowdMan2d;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const EA_MEM_ALLOC_NAMED: u32 = 0x0031_7d70;
const FE_LOCALE_CTOR: u32 = 0x0019_5880;
const FE_LOCALE_LOAD_COMMON_TABLE: u32 = 0x0019_5b70;
const BE_GET_INSTANCE: u32 = 0x0014_dc80;
const BE_GET_INTERFACE: u32 = 0x0014_dd58;
const CROWD_RENDER_CTOR: u32 = 0x002d_b6d8;
const CROWD_ANIM_CREATE: u32 = 0x002d_b980;
const CROWD_MAN2D_RESET: u32 = 0x0022_92e0;
const APP_CTOR: u32 = 0x0031_6cd0;
const MEM_FILL: u32 = 0x003e_6448;
const MC_MANAGER_EXISTS: u32 = 0x0023_c850;
const WORLD_TRIGGER_MANAGER_DESTROY: u32 = 0x002b_4b48;
const AUDIO_SHUTDOWN: u32 = 0x0028_4c28;
const APP_V02: u32 = 0x0031_7400;
const OPERATOR_DELETE: u32 = 0x0031_7e50;
const FONT_SET_FREE_FONTS: u32 = 0x0039_8438;
const PAD_QUEUE_SHUTDOWN: u32 = 0x0032_6a68;
const SCRIPT_ENGINE_UNLOAD: u32 = 0x0027_8308;
const EA_FILE_UNMOUNT_BIG: u32 = 0x003d_edc0;
const BE_LIBRARY_SHUTDOWN: u32 = 0x0014_dd98;
const GAME_MODE_MAN_DESTROY: u32 = 0x0023_80e8;
const FE_ASYNC_MANAGER_DTOR: u32 = 0x001a_35e8;
const CONSOLE_CONFIG_CREATE: u32 = 0x002c_7440;
const PAD_QUEUE_INIT: u32 = 0x0032_6a28;
const PS2_GRAPHICS_MAN_CREATE: u32 = 0x0037_5a08;
const LIGHT_MAN_CREATE: u32 = 0x0038_dbd0;
const PS2_BEZIER_MAN_CREATE: u32 = 0x0038_aef8;
const SSX_APP_PARSE_COMMAND_LINE: u32 = 0x0022_7bf0;
const SHPS_FIND: u32 = 0x003b_39b8;
const GRAPHICS_MAN_SNAPSHOT_TEXTURE_TABLE: u32 = 0x0036_9ff8;
const GAME_MODULE_CREATE: u32 = 0x0023_2328;
const APP_SET_NEXT_MODULE: u32 = 0x0031_6ef8;
const GAME_MODE_MAN_GET_INSTANCE: u32 = 0x0023_7cf8;
const FE_ASYNC_MANAGER_CTOR: u32 = 0x001a_3590;
const FE_ASYNC_MANAGER_INIT: u32 = 0x001a_3648;

// --- Guest globals, data and layout. -----------------------------------------------------------

/// `gp`-relative globals (positive offsets added, negative offsets subtracted).
const GP_EMPTY_STRING: u32 = 0x0da0;
const GP_V02_GFX: u32 = 0x2a90;
const GP_EXTRA_844: u32 = 0x844;
const GP_APP: u32 = 0x848;
const GP_SCRIPT_ENGINE: u32 = 0x84c;
const GP_PAD_QUEUE: u32 = 0x850;
const GP_GFX: u32 = 0x854;
const GP_CROWD_MAN: u32 = 0x6f0;

/// Fixed guest data blocks read or written here.
const BE_OPTIONS: u32 = 0x0053_5610;
const CROWD_ANIM_RECORD: u32 = 0x0053_6690;
const SSXAPP_VTABLE: u32 = 0x0047_d9c8;
const SHPS_DATA: u32 = 0x0047_ab40;
const SHPS_NAME: u32 = 0x004a_28b0;
const SHAPE_TAG: u32 = 0x0047_9a70;

/// Allocation tags passed in `a1`.
const LOCALE_ALLOC_TAG: u32 = 0x0047_a978;
const CROWD_ALLOC_TAG: u32 = 0x0047_b320;
const PAD_ALLOC_TAG: u32 = 0x0047_9a40;
const BE_BYTE_TAG: u32 = 0x0047_9a50;
const PAD_RECORD_TAG: u32 = 0x0047_9a60;
const TINT_ALLOC_TAG: u32 = 0x0047_9a80;
const NEXT_ALLOC_TAG: u32 = 0x0047_9a90;
const ASYNC_ALLOC_TAG: u32 = 0x0047_9aa0;

/// `SSXApp` fields.
const APP_VTABLE: u32 = 0x5c;
const APP_FLAG_60: u32 = 0x60;
const APP_FLAG_64: u32 = 0x64;
const APP_ZERO_68: u32 = 0x68;
const APP_ZERO_6C: u32 = 0x6c;
const APP_ZERO_70: u32 = 0x70;
const APP_ZERO_74: u32 = 0x74;
const APP_BIG_78: u32 = 0x78;
const APP_ZERO_7C: u32 = 0x7c;
const APP_ZERO_80: u32 = 0x80;
const APP_ZERO_84: u32 = 0x84;
const APP_FONTS: u32 = 0x88;
const APP_LOCALE: u32 = 0x8c;
const APP_CONSOLE_CONFIG: u32 = 0x9c;
const APP_SHAPE: u32 = 0xa0;
const APP_TINT: u32 = 0xa4;
const APP_INPUT_PADS: u32 = 0xa8;
const APP_INPUTS: u32 = 0xb0;
const APP_INPUT_MAPS: u32 = 0xb8;
const APP_GAME_MODE_MAN: u32 = 0xc0;
const APP_USER_NAME: u32 = 0xc4;
const APP_PASSWORD: u32 = 0xc8;
const APP_COMMAND_LINE: u32 = 0xcc;
const APP_BIG_D4: u32 = 0xd4;
const APP_BIG_D8: u32 = 0xd8;
const APP_BIG_DC: u32 = 0xdc;
const APP_BIG_E0: u32 = 0xe0;
const APP_BIG_E4: u32 = 0xe4;
const APP_BIG_E8: u32 = 0xe8;
const APP_BIG_TEX: u32 = 0xec;
const APP_BIG_TEX_COUNT: u32 = 11;
const APP_BIG_REWARDS: u32 = 0x118;
const APP_ASYNC_MANAGER: u32 = 0x11c;

/// `FELocale` fields and slot offsets.
const LOCALE_VTABLE: u32 = 0x4;
const LOCALE_SLOT: u32 = 0x18;

/// `CrowdMan2d` fields.
const CROWD_ID_COUNT: u32 = 128;
const CROWD_ANIM_WORD: u32 = 0x10;

/// Vtable fields and slot offsets.
const GFX_VTABLE: u32 = 0x10d8;
const ENGINE_VTABLE: u32 = 0x2a8;
const CONSOLE_VTABLE: u32 = 0x34;
const SLOT_DTOR: u32 = 0x8;
const SLOT_GFX_CREATE: u32 = 0x10;
const SLOT_GFX_PURGE: u32 = 0x18;
const SLOT_DISPLAY_OPTIONS: u32 = 0x160;
const SLOT_LOAD_SHAPE: u32 = 0x170;
const V02_SLOT: u32 = 0x3b8;

/// The `1.0f` bit pattern written into the four tint vector floats.
const ONE_F32: u32 = 0x3f80_0000;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn gp_base(c: &Cpu) -> u32 {
    c.g[GP][0] as u32
}

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

#[inline]
fn wr16(c: &mut Cpu, a: u32, v: u32) {
    c.sh(a, v as u64);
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

/// Call the virtual method in `slot` of the vtable at `obj + vt_field`, with `this = obj + delta`
/// and optional second argument `a1`, returning the whole 64-bit `v0`.
fn call_vslot(c: &mut Cpu, obj: u32, vt_field: u32, slot: u32, a1: Option<u32>) -> R<u64> {
    let vt = rd32(c, obj.wrapping_add(vt_field));
    let delta = c.lh(vt.wrapping_add(slot)) as u32;
    let method = rd32(c, vt.wrapping_add(slot + 4));
    let this = sx(obj.wrapping_add(delta));
    let second = match a1 {
        Some(v) => sx(v),
        None => 0,
    };
    call_full(c, method, [this, second, 0, 0, 0, 0, 0, 0])
}

// --- SSXApp_LoadLocale (0x00228a78). ----------------------------------------------------------

/// `void SSXApp_LoadLocale(SSXApp* self)` (0x228a78): make sure the locale exists (`self + 0x8c`
/// allocates a 0xc0-byte `FELocale` and constructs it), fetch BE interface 4, call the locale's
/// virtual slot 3 (`vt[3]` at `vt+0x18`) with the language from the options block's first word
/// (`0x535610`: `word >> 22 & 7`), then load the common table.
pub fn ssx_app_load_locale(c: &mut Cpu, this: u32) -> R<()> {
    let locale_field = this.wrapping_add(APP_LOCALE);
    if rd32(c, locale_field) == 0 {
        let block = call_full(
            c,
            EA_MEM_ALLOC_NAMED,
            [0xc0, sx(LOCALE_ALLOC_TAG), 0, 0, 0, 0, 0, 0],
        )?;
        let locale = call_full(c, FE_LOCALE_CTOR, [block, 0, 0, 0, 0, 0, 0, 0])?;
        wr32(c, locale_field, locale as u32);
    }
    let _be = call_full(c, BE_GET_INSTANCE, [0; 8])?;
    let _iface = call_full(c, BE_GET_INTERFACE, [_be, 4, 0, 0, 0, 0, 0, 0])?;
    let locale = rd32(c, locale_field);
    let lang = (rd32(c, BE_OPTIONS) >> 22) & 7;
    let _ = call_vslot(c, locale, LOCALE_VTABLE, LOCALE_SLOT, Some(lang))?;
    let locale = rd32(c, locale_field);
    let _ = call_full(
        c,
        FE_LOCALE_LOAD_COMMON_TABLE,
        [sx(locale), 0, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

// --- CrowdMan2d_ctor (0x00229180). ------------------------------------------------------------

/// `CrowdMan2d* CrowdMan2d_ctor(CrowdMan2d* self)` (0x229180): fill the 128 id words with -1,
/// publish `self` in the `gp-0x6f0` singleton, construct the 2D renderer and its animation set,
/// initialise the first animation record at `0x536690` and reset the manager. Returns `self`.
pub fn crowd_man2d_ctor(c: &mut Cpu, this: u64) -> R<u64> {
    let me = this as u32;
    {
        let m = c.object::<CrowdMan2d>(me);
        for i in 0..CROWD_ID_COUNT {
            m.ids[i as usize] = -1;
        }
    }
    // The old body also counts a 40-entry constructor loop with no store; it has no memory effect.
    let gp = gp_base(c);
    wr32(c, gp.wrapping_sub(GP_CROWD_MAN), me);
    let block = call_full(
        c,
        EA_MEM_ALLOC_NAMED,
        [0x10, sx(CROWD_ALLOC_TAG), 0x2000_0000, 0, 0, 0, 0, 0],
    )?;
    let render = call_full(c, CROWD_RENDER_CTOR, [block, 0, 0, 0, 0, 0, 0, 0])?;
    c.object::<CrowdMan2d>(me).render = render as u32;
    let anim = call_full(c, CROWD_ANIM_CREATE, [render, 0, 0, 0, 0, 0, 0, 0])?;
    c.object::<CrowdMan2d>(me).anim = anim as u32;
    let anim_word = rd32(c, (anim as u32).wrapping_add(CROWD_ANIM_WORD));
    wr16(c, CROWD_ANIM_RECORD + 6, 0xffff);
    wr16(c, CROWD_ANIM_RECORD, anim_word & 0xffff);
    wr32(c, CROWD_ANIM_RECORD + 0xc, 0x0002_0000);
    wr32(c, CROWD_ANIM_RECORD + 0x10, 0);
    wr16(c, CROWD_ANIM_RECORD + 2, 0xffff);
    wr16(c, CROWD_ANIM_RECORD + 4, 0xffff);
    wr32(c, CROWD_ANIM_RECORD + 8, 0);
    // Reset is called by address and may write the manager in RAM.
    c.release_object(me);
    let _ = call_full(c, CROWD_MAN2D_RESET, [this, 0, 0, 0, 0, 0, 0, 0])?;
    Ok(this)
}

// --- SSXApp_ctor (0x00226830). ----------------------------------------------------------------

/// `SSXApp* SSXApp_ctor(SSXApp* self)` (0x226830): run the app-manager constructor, install the
/// app vtable and empty-string BXString pointers, clear the six big-file fields at `0xd4..0xe8`,
/// the eleven texture slots at `0xec..0x114` and the two fields at `0x118`/`0x74`, set the two
/// `1` flags, and `MEM_fill` the three 8-word input blocks. Returns `self`.
pub fn ssxapp_ctor(c: &mut Cpu, this: u64) -> R<u64> {
    let me = this as u32;
    let _ = call_full(c, APP_CTOR, [this, 0, 0, 0, 0, 0, 0, 0])?;
    let gp = gp_base(c);
    let empty = rd32(c, gp.wrapping_add(GP_EMPTY_STRING));
    wr32(c, me.wrapping_add(APP_BIG_D4), 0);
    wr32(c, me.wrapping_add(APP_VTABLE), SSXAPP_VTABLE);
    wr32(c, me.wrapping_add(APP_COMMAND_LINE), empty);
    wr32(c, me.wrapping_add(APP_USER_NAME), empty);
    wr32(c, me.wrapping_add(APP_PASSWORD), empty);
    wr32(c, me.wrapping_add(APP_BIG_D8), 0);
    wr32(c, me.wrapping_add(APP_BIG_DC), 0);
    wr32(c, me.wrapping_add(APP_BIG_E0), 0);
    wr32(c, me.wrapping_add(APP_BIG_E4), 0);
    wr32(c, me.wrapping_add(APP_BIG_E8), 0);
    for i in 0..APP_BIG_TEX_COUNT {
        wr32(
            c,
            me.wrapping_add(APP_BIG_TEX + 4 * (APP_BIG_TEX_COUNT - 1 - i)),
            0,
        );
    }
    wr32(c, me.wrapping_add(APP_BIG_REWARDS), 0);
    wr32(c, me.wrapping_add(APP_ZERO_74), 0);
    wr32(c, me.wrapping_add(APP_ZERO_68), 0);
    wr32(c, me.wrapping_add(APP_ZERO_6C), 0);
    wr32(c, me.wrapping_add(APP_ZERO_70), 0);
    wr32(c, me.wrapping_add(APP_FLAG_64), 1);
    wr32(c, me.wrapping_add(APP_FLAG_60), 1);
    let _ = call_full(
        c,
        MEM_FILL,
        [sx(me.wrapping_add(APP_INPUT_PADS)), 0, 8, 0, 0, 0, 0, 0],
    )?;
    let _ = call_full(
        c,
        MEM_FILL,
        [sx(me.wrapping_add(APP_INPUT_MAPS)), 0, 8, 0, 0, 0, 0, 0],
    )?;
    let _ = call_full(
        c,
        MEM_FILL,
        [sx(me.wrapping_add(APP_INPUTS)), 0, 8, 0, 0, 0, 0, 0],
    )?;
    Ok(this)
}

// --- MCManager_Exists_Wrapper (0x00227fa0). ---------------------------------------------------

/// `bool MCManager_Exists_Wrapper(void)` (0x227fa0): forward to `MCManager_Exists` (0x23c850),
/// returning the callee's whole 64-bit `v0`.
pub fn mc_manager_exists_wrapper(c: &mut Cpu) -> R<u64> {
    call_full(c, MC_MANAGER_EXISTS, [0; 8])
}

// --- SSXApp_v02 (0x00228bb8). -----------------------------------------------------------------

/// `void SSXApp_v02(SSXApp* self)` (0x228bb8): tear down the world-trigger manager, the audio
/// system and the app base, then call the virtual slot at `0x3b8` of the graphics singleton at
/// `gp+0x2a90` (vtable field `+0x10d8`). Returns the callee's whole 64-bit `v0` (the old body
/// leaves it live).
pub fn ssxapp_v02(c: &mut Cpu, this: u64) -> R<u64> {
    let _ = call_full(
        c,
        WORLD_TRIGGER_MANAGER_DESTROY,
        [this, 0, 0, 0, 0, 0, 0, 0],
    )?;
    let _ = call_full(c, AUDIO_SHUTDOWN, [this, 0, 0, 0, 0, 0, 0, 0])?;
    let _ = call_full(c, APP_V02, [this, 0, 0, 0, 0, 0, 0, 0])?;
    let gp = gp_base(c);
    let obj = rd32(c, gp.wrapping_add(GP_V02_GFX));
    call_vslot(c, obj, GFX_VTABLE, V02_SLOT, Some(obj))
}

// --- SSXApp_Shutdown (0x00227fc0). ------------------------------------------------------------

/// `void SSXApp_Shutdown(SSXApp* self)` (0x227fc0): the app teardown (input maps, fonts, pad
/// queue, script engine, graphics manager, big files and textures, world triggers, audio, game
/// mode manager, async manager, console config) and clear the `SSXApp` global at `gp-0x848`.
/// Leaves the last callee's `v0`.
pub fn ssxapp_shutdown(c: &mut Cpu, this: u32) -> R<()> {
    let gp = gp_base(c);

    // The two InputMaps entries at self+0xb8.
    let mut maps = this.wrapping_add(APP_INPUT_MAPS);
    for _ in 0..2 {
        let p = rd32(c, maps);
        if p != 0 {
            let _ = call_full(c, OPERATOR_DELETE, [sx(p), 0, 0, 0, 0, 0, 0, 0])?;
        }
        maps = maps.wrapping_add(4);
    }

    // Fonts (self+0x88) and PadCache (gp-0x850).
    let fonts = rd32(c, this.wrapping_add(APP_FONTS));
    let pad_cache = if fonts != 0 {
        let _ = call_full(c, FONT_SET_FREE_FONTS, [sx(fonts), 0, 0, 0, 0, 0, 0, 0])?;
        let _ = call_full(c, OPERATOR_DELETE, [sx(fonts), 0, 0, 0, 0, 0, 0, 0])?;
        rd32(c, gp.wrapping_sub(GP_PAD_QUEUE))
    } else {
        rd32(c, gp.wrapping_sub(GP_PAD_QUEUE))
    };
    wr32(c, this.wrapping_add(APP_FONTS), 0);
    wr32(c, gp.wrapping_sub(GP_PAD_QUEUE), 0);
    let _ = call_full(c, PAD_QUEUE_SHUTDOWN, [sx(pad_cache), 0, 0, 0, 0, 0, 0, 0])?;
    let _ = call_full(c, OPERATOR_DELETE, [sx(pad_cache), 0, 0, 0, 0, 0, 0, 0])?;

    // Script engine (gp-0x84c); the graphics pointer is reloaded after the block.
    let engine = rd32(c, gp.wrapping_sub(GP_SCRIPT_ENGINE));
    let grman_initial = rd32(c, gp.wrapping_sub(GP_GFX));
    let grman = if engine != 0 {
        let _ = call_full(
            c,
            SCRIPT_ENGINE_UNLOAD,
            [sx(engine), sx(grman_initial), 0, 0, 0, 0, 0, 0],
        )?;
        let engine2 = rd32(c, gp.wrapping_sub(GP_SCRIPT_ENGINE));
        if engine2 != 0 {
            let _ = call_vslot(c, engine2, ENGINE_VTABLE, SLOT_DTOR, Some(3))?;
        }
        wr32(c, gp.wrapping_sub(GP_SCRIPT_ENGINE), 0);
        rd32(c, gp.wrapping_sub(GP_GFX))
    } else {
        grman_initial
    };

    // Graphics manager (gp-0x854): Purge, then the destructor if the reloaded pointer is nonzero.
    let _ = call_vslot(c, grman, GFX_VTABLE, SLOT_GFX_PURGE, None)?;
    let grman2 = rd32(c, gp.wrapping_sub(GP_GFX));
    if grman2 != 0 {
        let _ = call_vslot(c, grman2, GFX_VTABLE, SLOT_DTOR, Some(3))?;
    }

    // Script-data handle and clear the graphics global.
    let script_data = rd32(c, this.wrapping_add(APP_BIG_E4));
    wr32(c, gp.wrapping_sub(GP_GFX), 0);
    if script_data != 0 {
        let _ = call_full(
            c,
            EA_FILE_UNMOUNT_BIG,
            [sx(script_data), 100, 0, 0, 0, 0, 0, 0],
        )?;
    }

    // Model big file, then the 11 texture handles at self+0xec..0x114.
    let model = rd32(c, this.wrapping_add(APP_BIG_E8));
    if model != 0 {
        let _ = call_full(c, EA_FILE_UNMOUNT_BIG, [sx(model), 100, 0, 0, 0, 0, 0, 0])?;
    }
    let mut tex = this.wrapping_add(APP_BIG_TEX);
    for _ in 0..APP_BIG_TEX_COUNT {
        let handle = rd32(c, tex);
        if handle != 0 {
            let _ = call_full(c, EA_FILE_UNMOUNT_BIG, [sx(handle), 100, 0, 0, 0, 0, 0, 0])?;
        }
        tex = tex.wrapping_add(4);
    }

    // Rewards big file.
    let rewards = rd32(c, this.wrapping_add(APP_BIG_REWARDS));
    if rewards != 0 {
        let _ = call_full(c, EA_FILE_UNMOUNT_BIG, [sx(rewards), 100, 0, 0, 0, 0, 0, 0])?;
    }

    // World triggers and audio.
    let _ = call_full(c, WORLD_TRIGGER_MANAGER_DESTROY, [0; 8])?;
    let _ = call_full(c, AUDIO_SHUTDOWN, [0; 8])?;

    // The five big-file handles at self+0xd4, 0xd8, 0xdc, 0xe0 and 0x78.
    let mut pending = rd32(c, this.wrapping_add(APP_BIG_D4));
    for &next in &[APP_BIG_D8, APP_BIG_DC, APP_BIG_E0, APP_BIG_78] {
        if pending != 0 {
            let _ = call_full(c, EA_FILE_UNMOUNT_BIG, [sx(pending), 100, 0, 0, 0, 0, 0, 0])?;
        }
        pending = rd32(c, this.wrapping_add(next));
    }
    if pending != 0 {
        let _ = call_full(c, BE_LIBRARY_SHUTDOWN, [sx(pending), 0, 0, 0, 0, 0, 0, 0])?;
    }

    // Game mode manager, async manager and console config.
    let game_mode = rd32(c, this.wrapping_add(APP_GAME_MODE_MAN));
    let _ = call_full(
        c,
        GAME_MODE_MAN_DESTROY,
        [sx(game_mode), 0, 0, 0, 0, 0, 0, 0],
    )?;
    let async_mgr = rd32(c, this.wrapping_add(APP_ASYNC_MANAGER));
    if async_mgr != 0 {
        let _ = call_full(
            c,
            FE_ASYNC_MANAGER_DTOR,
            [sx(async_mgr), 3, 0, 0, 0, 0, 0, 0],
        )?;
    }
    let console = rd32(c, this.wrapping_add(APP_CONSOLE_CONFIG));
    if console != 0 {
        let _ = call_vslot(c, console, CONSOLE_VTABLE, SLOT_DTOR, Some(3))?;
    }

    wr32(c, gp.wrapping_sub(GP_APP), 0);
    Ok(())
}

// --- SSXApp_Init (0x00226900). ----------------------------------------------------------------

/// `void SSXApp_Init(SSXApp* self, int argc, char** argv)` (0x226900): build the console config,
/// pad queue, graphics/light/bezier managers, the two 0x2a4-byte pad records, parse the command
/// line, configure the graphics modes, build the tint and load the boot shape, install the game
/// mode manager and the FE async manager. Leaves the last callee's `v0`.
pub fn ssx_app_init_3(c: &mut Cpu, this: u64, argc: u64, argv: u64) -> R<()> {
    let me = this as u32;
    let gp = gp_base(c);
    wr32(c, gp.wrapping_sub(GP_APP), me);

    let console = call_full(c, CONSOLE_CONFIG_CREATE, [this, 0, 0, 0, 0, 0, 0, 0])?;
    wr32(c, me.wrapping_add(APP_CONSOLE_CONFIG), console as u32);
    let pm = call_full(
        c,
        EA_MEM_ALLOC_NAMED,
        [0x2efc, sx(PAD_ALLOC_TAG), 0, 0, 0, 0, 0, 0],
    )?;
    let pm_lo = pm as u32;
    let _ = call_full(c, PAD_QUEUE_INIT, [sx(pm_lo), 0, 0, 0, 0, 0, 0, 0])?;
    wr32(c, gp.wrapping_sub(GP_PAD_QUEUE), pm_lo);

    let gfx = call_full(c, PS2_GRAPHICS_MAN_CREATE, [0; 8])?;
    let gfx_lo = gfx as u32;
    wr32(c, gp.wrapping_sub(GP_GFX), gfx_lo);
    let _ = call_vslot(c, gfx_lo, GFX_VTABLE, SLOT_GFX_CREATE, None)?;

    let _ = call_full(c, LIGHT_MAN_CREATE, [0; 8])?;
    let _ = call_full(c, PS2_BEZIER_MAN_CREATE, [0; 8])?;
    let flag = call_full(
        c,
        EA_MEM_ALLOC_NAMED,
        [1, sx(BE_BYTE_TAG), 0, 0, 0, 0, 0, 0],
    )?;
    wr32(c, gp.wrapping_sub(GP_EXTRA_844), flag as u32);

    for i in 0..2u32 {
        let ptr = call_full(
            c,
            EA_MEM_ALLOC_NAMED,
            [0x2a4, sx(PAD_RECORD_TAG), 0, 0, 0, 0, 0, 0],
        )?;
        let p = ptr as u32;
        wr32(c, me.wrapping_add(APP_INPUT_PADS + 4 * i), p);
        ssx3_game_input::pad::pad(c, p).count = 0;
    }

    wr32(c, me.wrapping_add(APP_ZERO_84), 0);
    wr32(c, me.wrapping_add(APP_ZERO_80), 0);
    wr32(c, me.wrapping_add(APP_ZERO_7C), 0);
    let _ = call_full(
        c,
        SSX_APP_PARSE_COMMAND_LINE,
        [this, argc, argv, 0, 0, 0, 0, 0],
    )?;

    let gfx_now = rd32(c, gp.wrapping_sub(GP_GFX));
    let _ = call_vslot(c, gfx_now, GFX_VTABLE, SLOT_DISPLAY_OPTIONS, Some(0x100))?;

    let gfx_now2 = rd32(c, gp.wrapping_sub(GP_GFX));
    let vt = rd32(c, gfx_now2.wrapping_add(GFX_VTABLE));
    let delta = c.lh(vt.wrapping_add(SLOT_LOAD_SHAPE)) as u32;
    let this_adj = sx(gfx_now2.wrapping_add(delta));
    let shape = call_full(
        c,
        SHPS_FIND,
        [sx(SHPS_DATA), sx(SHPS_NAME), 0, 0, 0, 0, 0, 0],
    )?;
    let load_fn = rd32(c, vt.wrapping_add(SLOT_LOAD_SHAPE + 4));
    let shape_ret = call_full(
        c,
        load_fn,
        [
            this_adj,
            shape,
            sx(SHAPE_TAG),
            0,
            1,
            u64::MAX,
            sx(load_fn),
            0,
        ],
    )?;
    let self_global = rd32(c, gp.wrapping_sub(GP_APP));
    let gfx_global = rd32(c, gp.wrapping_sub(GP_GFX));
    wr32(c, self_global.wrapping_add(APP_SHAPE), shape_ret as u32);
    let _ = call_full(
        c,
        GRAPHICS_MAN_SNAPSHOT_TEXTURE_TABLE,
        [sx(gfx_global), 0, 0, 0, 0, 0, 0, 0],
    )?;

    let tint = call_full(
        c,
        EA_MEM_ALLOC_NAMED,
        [0x1c, sx(TINT_ALLOC_TAG), 0, 0, 0, 0, 0, 0],
    )?;
    let tint_lo = tint as u32;
    wr32(c, tint_lo, 0);
    wr32(c, tint_lo.wrapping_add(4), 0);
    wr32(c, tint_lo.wrapping_add(8), 0);
    wr32(c, me.wrapping_add(APP_TINT), tint_lo);
    for off in [0x0c, 0x10, 0x14, 0x18] {
        wr32(c, tint_lo.wrapping_add(off), ONE_F32);
    }

    let next = call_full(
        c,
        EA_MEM_ALLOC_NAMED,
        [0xc, sx(NEXT_ALLOC_TAG), 0x100, 0, 0, 0, 0, 0],
    )?;
    let module = call_full(c, GAME_MODULE_CREATE, [next, 0, 0, 0, 0, 0, 0, 0])?;
    let _ = call_full(c, APP_SET_NEXT_MODULE, [this, module, 0, 0, 0, 0, 0, 0])?;

    let game_mode = call_full(c, GAME_MODE_MAN_GET_INSTANCE, [0; 8])?;
    wr32(c, me.wrapping_add(APP_GAME_MODE_MAN), game_mode as u32);
    let async_block = call_full(
        c,
        EA_MEM_ALLOC_NAMED,
        [0x590, sx(ASYNC_ALLOC_TAG), 0, 0, 0, 0, 0, 0],
    )?;
    let async_obj = call_full(c, FE_ASYNC_MANAGER_CTOR, [async_block, 0, 0, 0, 0, 0, 0, 0])?;
    wr32(c, me.wrapping_add(APP_ASYNC_MANAGER), async_obj as u32);
    let _ = call_full(c, FE_ASYNC_MANAGER_INIT, [async_obj, 0, 0, 0, 0, 0, 0, 0])?;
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

fn a_ssx_app_load_locale(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this = arg(c, 0);
    let r = ssx_app_load_locale(c, this);
    done_void(c, ra, r);
}

fn a_crowd_man2d_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this = arg64(c, 0);
    let r = crowd_man2d_ctor(c, this);
    done_u64(c, ra, r);
}

fn a_ssxapp_ctor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this = arg64(c, 0);
    let r = ssxapp_ctor(c, this);
    done_u64(c, ra, r);
}

fn a_mc_manager_exists_wrapper(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = mc_manager_exists_wrapper(c);
    done_u64(c, ra, r);
}

fn a_ssxapp_v02(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this = arg64(c, 0);
    let r = ssxapp_v02(c, this);
    done_u64(c, ra, r);
}

fn a_ssxapp_shutdown(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this = arg(c, 0);
    let r = ssxapp_shutdown(c, this);
    done_void(c, ra, r);
}

fn a_ssx_app_init_3(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this = arg64(c, 0);
    let argc = arg64(c, 1);
    let argv = arg64(c, 2);
    let r = ssx_app_init_3(c, this, argc, argv);
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x0022_8a78, a_ssx_app_load_locale, "SSXApp_LoadLocale"),
    (0x0022_9180, a_crowd_man2d_ctor, "CrowdMan2d_ctor"),
    (0x0022_6830, a_ssxapp_ctor, "SSXApp_ctor"),
    (
        0x0022_7fa0,
        a_mc_manager_exists_wrapper,
        "MCManager_Exists_Wrapper",
    ),
    (0x0022_8bb8, a_ssxapp_v02, "SSXApp_v02"),
    (0x0022_7fc0, a_ssxapp_shutdown, "SSXApp_Shutdown"),
    (0x0022_6900, a_ssx_app_init_3, "SSXApp_Init"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, T1, V0};

    /// This module's gate word and magic (`target/gate/native/n24/gates.tsv` row `ssxapp_4`).
    const GATE: u32 = DATA + 0x35f0;
    const MAGIC: u32 = 0x5e24_0030;

    /// This module's private fixture range: `DATA + 0x12c_0000 .. DATA + 0x130_0000`.
    const FIX: u32 = DATA + 0x12c_0000;
    const CFG: u32 = FIX;
    const RESULT: u32 = FIX + 0x3ff00;

    const CFG_ALLOC_N: u32 = 0x00;
    const CFG_ALLOC_RETS: u32 = 0x10;
    const CFG_MUT_A_ADDR: u32 = 0x40;
    const CFG_MUT_B_ADDR: u32 = 0x48;
    const CFG_DEL_N: u32 = 0x50;
    const CFG_MUT_C_ADDR: u32 = 0x54;
    const CFG_MUT_D_ADDR: u32 = 0x5c;
    const CFG_JOURNAL: u32 = 0x70;

    const ENTRY_LOAD_LOCALE: u32 = 0x0022_8a78;
    const ENTRY_CROWD_CTOR: u32 = 0x0022_9180;
    const ENTRY_APP_CTOR: u32 = 0x0022_6830;
    const ENTRY_MC_WRAPPER: u32 = 0x0022_7fa0;
    const ENTRY_APP_V02: u32 = 0x0022_8bb8;
    const ENTRY_SHUTDOWN: u32 = 0x0022_7fc0;
    const ENTRY_APP_INIT: u32 = 0x0022_6900;

    // Fixture addresses returned by fakes.
    const LOCALE_A: u32 = FIX + 0x1000;
    const LOCALE_B: u32 = FIX + 0x1400;
    const LOADLOCALE_BLOCK: u32 = FIX + 0x1800;
    const BE_INSTANCE: u32 = FIX + 0x2000;
    const VT_LOCALE_A: u32 = FIX + 0x2400;
    const VT_LOCALE_B: u32 = FIX + 0x2500;
    const METHOD_LOAD_A: u32 = FIX + 0x2600;
    const METHOD_LOAD_B: u32 = FIX + 0x2610;
    const CROWD_ANIM_OBJ: u32 = FIX + 0x2800;
    const CROWD_RENDER_RET: u32 = FIX + 0x2c00;
    const INIT_CONSOLE: u32 = FIX + 0x3000;
    const INIT_GM: u32 = FIX + 0x3040;
    const INIT_MODULE: u32 = FIX + 0x3080;
    const INIT_SHAPE: u32 = FIX + 0x30c0;
    const INIT_ASYNC: u32 = FIX + 0x3100;
    const INIT_GFX0: u32 = FIX + 0x4000;
    const INIT_GFX1: u32 = FIX + 0x4400;
    const INIT_VT0: u32 = FIX + 0x6000;
    const INIT_VT1: u32 = FIX + 0x6400;
    const INIT_TGT_SLOT2: u32 = FIX + 0x7000;
    const INIT_TGT_OPTIONS: u32 = FIX + 0x7010;

    // Shutdown fixture objects.
    const SH_SELF: u32 = FIX + 0x1000;
    const SH_MAP_A: u32 = FIX + 0x1200;
    const SH_MAP_B: u32 = FIX + 0x1240;
    const SH_FONTS: u32 = FIX + 0x1280;
    const SH_ENGINE_A: u32 = FIX + 0x1300;
    const SH_ENGINE_B: u32 = FIX + 0x1340;
    const SH_GFX_A: u32 = FIX + 0x1400;
    const SH_GFX_B: u32 = FIX + 0x1440;
    const SH_CONSOLE: u32 = FIX + 0x1480;
    const SH_VT_ENGINE_A: u32 = FIX + 0x1500;
    const SH_VT_ENGINE_B: u32 = FIX + 0x1540;
    const SH_VT_GFX_A: u32 = FIX + 0x1600;
    const SH_VT_GFX_B: u32 = FIX + 0x1640;
    const SH_VT_CONSOLE: u32 = FIX + 0x1680;
    const SH_TGT_ENG_DTOR_A: u32 = FIX + 0x1800;
    const SH_TGT_ENG_DTOR_B: u32 = FIX + 0x1810;
    const SH_TGT_GFX_DTOR_A: u32 = FIX + 0x1820;
    const SH_TGT_GFX_DTOR_B: u32 = FIX + 0x1830;
    const SH_TGT_CONSOLE: u32 = FIX + 0x1840;

    // v02 fixture objects.
    const V02_OBJ_A: u32 = FIX + 0x2000;
    const V02_OBJ_B: u32 = FIX + 0x2040;
    const V02_VT_A: u32 = FIX + 0x4000;
    const V02_VT_B: u32 = FIX + 0x4100;
    const V02_TGT_A: u32 = FIX + 0x5000;
    const V02_TGT_B: u32 = FIX + 0x5010;

    // Real (hooked) test targets for the two virtual slots whose extra lanes/mutations matter.
    const SH_PURGE_TARGET: u32 = 0x0022_9278; // CrowdMan2d_dtor, used only as a test target here
    const INIT_SLOT46_TARGET: u32 = 0x002d_b700; // cCrowdRender2D_dtor, used only as a test target

    fn gate_ok(c: &mut Cpu) -> bool {
        c.bus.read32(GATE) == MAGIC
    }

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    fn put16(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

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

    fn reset_cfg(c: &mut Cpu) {
        for i in 0..0x20u32 {
            put32(c, CFG + 4 * i, 0);
        }
    }

    fn alloc_ret(c: &mut Cpu, i: u32, ptr: u32) {
        put32(c, CFG + CFG_ALLOC_RETS + 4 * i, ptr);
    }

    fn set_mut(c: &mut Cpu, slot: u32, addr: u32, val: u32) {
        put32(c, CFG + slot, addr);
        put32(c, CFG + slot + 4, val);
    }

    fn apply_mut(c: &mut Cpu, slot: u32) {
        let addr = c.bus.read32(CFG + slot);
        if addr != 0 {
            let val = c.bus.read32(CFG + slot + 4);
            c.bus.write32(addr, val);
        }
    }

    // --- Gated fake callees. ------------------------------------------------------------------

    macro_rules! gated_stub {
        ($name:ident, $target:expr, $shard:ident, $generated:ident) => {
            fn $name(c: &mut Cpu) {
                if !gate_ok(c) {
                    return fall_back(c, prev_cell($name), ssx3_ee::$shard::$generated);
                }
                let ra = c.g[RA][0] as u32;
                fakes::fake(c, $target, ra);
            }
        };
    }

    fn fake_alloc(c: &mut Cpu) {
        if !gate_ok(c) {
            return fall_back(
                c,
                prev_cell(fake_alloc),
                ssx3_ee::s10::f_00317d70__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, EA_MEM_ALLOC_NAMED, ra);
        let n = c.bus.read32(CFG + CFG_ALLOC_N);
        c.bus.write32(CFG + CFG_ALLOC_N, n.wrapping_add(1));
        if n < 8 {
            let ptr = c.bus.read32(CFG + CFG_ALLOC_RETS + 4 * n);
            if ptr != 0 {
                c.g[V0][0] = sx(ptr);
            }
        }
    }

    fn fake_locale_ctor(c: &mut Cpu) {
        if !gate_ok(c) {
            return fall_back(
                c,
                prev_cell(fake_locale_ctor),
                ssx3_ee::s02::f_00195880__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, FE_LOCALE_CTOR, ra);
        c.g[V0][0] = sx(LOCALE_A);
    }

    fn fake_be_get_instance(c: &mut Cpu) {
        if !gate_ok(c) {
            return fall_back(
                c,
                prev_cell(fake_be_get_instance),
                ssx3_ee::s01::f_0014dc80__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, BE_GET_INSTANCE, ra);
        c.g[V0][0] = sx(BE_INSTANCE);
    }

    fn fake_be_get_interface(c: &mut Cpu) {
        if !gate_ok(c) {
            return fall_back(
                c,
                prev_cell(fake_be_get_interface),
                ssx3_ee::s01::f_0014dd58__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, BE_GET_INTERFACE, ra);
        apply_mut(c, CFG_MUT_A_ADDR);
    }

    gated_stub!(
        fake_load_common_table,
        FE_LOCALE_LOAD_COMMON_TABLE,
        s02,
        f_00195b70__generated
    );

    fn fake_crowd_render_ctor(c: &mut Cpu) {
        if !gate_ok(c) {
            return fall_back(
                c,
                prev_cell(fake_crowd_render_ctor),
                ssx3_ee::s09::f_002db6d8__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, CROWD_RENDER_CTOR, ra);
        c.g[V0][0] = sx(CROWD_RENDER_RET);
    }

    fn fake_crowd_anim_create(c: &mut Cpu) {
        if !gate_ok(c) {
            return fall_back(
                c,
                prev_cell(fake_crowd_anim_create),
                ssx3_ee::s09::f_002db980__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, CROWD_ANIM_CREATE, ra);
        c.g[V0][0] = sx(CROWD_ANIM_OBJ);
    }

    gated_stub!(
        fake_crowd_reset,
        CROWD_MAN2D_RESET,
        s05,
        f_002292e0__generated
    );

    fn fake_app_ctor(c: &mut Cpu) {
        if !gate_ok(c) {
            return fall_back(
                c,
                prev_cell(fake_app_ctor),
                ssx3_ee::s10::f_00316cd0__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, APP_CTOR, ra);
        apply_mut(c, CFG_MUT_A_ADDR);
    }

    gated_stub!(fake_mem_fill, MEM_FILL, s14, f_003e6448__generated);
    gated_stub!(
        fake_mc_manager_exists,
        MC_MANAGER_EXISTS,
        s06,
        f_0023c850__generated
    );
    gated_stub!(
        fake_world_trigger_destroy,
        WORLD_TRIGGER_MANAGER_DESTROY,
        s08,
        f_002b4b48__generated
    );
    gated_stub!(
        fake_audio_shutdown,
        AUDIO_SHUTDOWN,
        s07,
        f_00284c28__generated
    );

    fn fake_app_v02(c: &mut Cpu) {
        if !gate_ok(c) {
            return fall_back(
                c,
                prev_cell(fake_app_v02),
                ssx3_ee::s10::f_00317400__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, APP_V02, ra);
        apply_mut(c, CFG_MUT_A_ADDR);
    }

    gated_stub!(
        fake_operator_delete,
        OPERATOR_DELETE,
        s10,
        f_00317e50__generated
    );
    gated_stub!(
        fake_font_set_free_fonts,
        FONT_SET_FREE_FONTS,
        s13,
        f_00398438__generated
    );
    gated_stub!(
        fake_pad_queue_shutdown,
        PAD_QUEUE_SHUTDOWN,
        s10,
        f_00326a68__generated
    );

    fn fake_script_engine_unload(c: &mut Cpu) {
        if !gate_ok(c) {
            return fall_back(
                c,
                prev_cell(fake_script_engine_unload),
                ssx3_ee::s07::f_00278308__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, SCRIPT_ENGINE_UNLOAD, ra);
        apply_mut(c, CFG_MUT_A_ADDR);
    }

    fn fake_ea_file_unmount_big(c: &mut Cpu) {
        if !gate_ok(c) {
            return fall_back(
                c,
                prev_cell(fake_ea_file_unmount_big),
                ssx3_ee::s14::f_003dedc0__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, EA_FILE_UNMOUNT_BIG, ra);
        let n = c.bus.read32(CFG + CFG_DEL_N);
        c.bus.write32(CFG + CFG_DEL_N, n.wrapping_add(1));
        if n == 0 {
            apply_mut(c, CFG_MUT_C_ADDR);
        }
    }

    gated_stub!(
        fake_be_library_shutdown,
        BE_LIBRARY_SHUTDOWN,
        s01,
        f_0014dd98__generated
    );
    gated_stub!(
        fake_game_mode_man_destroy,
        GAME_MODE_MAN_DESTROY,
        s06,
        f_002380e8__generated
    );

    fn fake_fe_async_manager_dtor(c: &mut Cpu) {
        if !gate_ok(c) {
            return fall_back(
                c,
                prev_cell(fake_fe_async_manager_dtor),
                ssx3_ee::s03::f_001a35e8__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, FE_ASYNC_MANAGER_DTOR, ra);
        apply_mut(c, CFG_MUT_D_ADDR);
    }

    fn fake_purge_target(c: &mut Cpu) {
        if !gate_ok(c) {
            return fall_back(
                c,
                prev_cell(fake_purge_target),
                ssx3_ee::s05::f_00229278__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, SH_PURGE_TARGET, ra);
        apply_mut(c, CFG_MUT_B_ADDR);
    }

    fn fake_console_config_create(c: &mut Cpu) {
        if !gate_ok(c) {
            return fall_back(
                c,
                prev_cell(fake_console_config_create),
                ssx3_ee::s08::f_002c7440__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, CONSOLE_CONFIG_CREATE, ra);
        c.g[V0][0] = sx(INIT_CONSOLE);
    }

    gated_stub!(
        fake_pad_queue_init,
        PAD_QUEUE_INIT,
        s10,
        f_00326a28__generated
    );

    fn fake_ps2_graphics_man_create(c: &mut Cpu) {
        if !gate_ok(c) {
            return fall_back(
                c,
                prev_cell(fake_ps2_graphics_man_create),
                ssx3_ee::s12::f_00375a08__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, PS2_GRAPHICS_MAN_CREATE, ra);
        c.g[V0][0] = sx(INIT_GFX0);
    }

    gated_stub!(
        fake_light_man_create,
        LIGHT_MAN_CREATE,
        s12,
        f_0038dbd0__generated
    );
    gated_stub!(
        fake_ps2_bezier_man_create,
        PS2_BEZIER_MAN_CREATE,
        s12,
        f_0038aef8__generated
    );

    fn fake_parse_command_line(c: &mut Cpu) {
        if !gate_ok(c) {
            return fall_back(
                c,
                prev_cell(fake_parse_command_line),
                ssx3_ee::s05::f_00227bf0__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, SSX_APP_PARSE_COMMAND_LINE, ra);
        apply_mut(c, CFG_MUT_A_ADDR);
        apply_mut(c, CFG_MUT_B_ADDR);
    }

    fn fake_shps_find(c: &mut Cpu) {
        if !gate_ok(c) {
            return fall_back(
                c,
                prev_cell(fake_shps_find),
                ssx3_ee::s13::f_003b39b8__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, SHPS_FIND, ra);
        c.g[V0][0] = sx(INIT_SHAPE);
    }

    gated_stub!(
        fake_graphics_snapshot,
        GRAPHICS_MAN_SNAPSHOT_TEXTURE_TABLE,
        s12,
        f_00369ff8__generated
    );

    fn fake_game_module_create(c: &mut Cpu) {
        if !gate_ok(c) {
            return fall_back(
                c,
                prev_cell(fake_game_module_create),
                ssx3_ee::s06::f_00232328__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, GAME_MODULE_CREATE, ra);
        c.g[V0][0] = sx(INIT_MODULE);
    }

    gated_stub!(
        fake_app_set_next_module,
        APP_SET_NEXT_MODULE,
        s10,
        f_00316ef8__generated
    );

    fn fake_game_mode_man_get_instance(c: &mut Cpu) {
        if !gate_ok(c) {
            return fall_back(
                c,
                prev_cell(fake_game_mode_man_get_instance),
                ssx3_ee::s06::f_00237cf8__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, GAME_MODE_MAN_GET_INSTANCE, ra);
        c.g[V0][0] = sx(INIT_GM);
    }

    fn fake_fe_async_manager_ctor(c: &mut Cpu) {
        if !gate_ok(c) {
            return fall_back(
                c,
                prev_cell(fake_fe_async_manager_ctor),
                ssx3_ee::s03::f_001a3590__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, FE_ASYNC_MANAGER_CTOR, ra);
        c.g[V0][0] = sx(INIT_ASYNC);
    }

    gated_stub!(
        fake_fe_async_manager_init,
        FE_ASYNC_MANAGER_INIT,
        s03,
        f_001a3648__generated
    );

    /// The SHAPE-load virtual target in `SSXApp_Init`: journals `t0`/`t1` into the fixture so the
    /// oracle (which does not compare `t0`..`t3` in its call log) sees them too.
    fn fake_slot46_target(c: &mut Cpu) {
        if !gate_ok(c) {
            return fall_back(
                c,
                prev_cell(fake_slot46_target),
                ssx3_ee::s09::f_002db700__generated,
            );
        }
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, INIT_SLOT46_TARGET, ra);
        put64(c, CFG + CFG_JOURNAL, c.g[T0][0]);
        put64(c, CFG + CFG_JOURNAL + 8, c.g[T1][0]);
    }

    macro_rules! hook_slot {
        ($slot:expr, $fake:ident) => {
            hook($slot, $fake, prev_cell($fake));
        };
    }

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            use std::ptr::addr_of_mut;
            hook_slot!(addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317D70), fake_alloc);
            hook_slot!(
                addr_of_mut!(ssx3_ee::s02::OVERRIDE_00195880),
                fake_locale_ctor
            );
            hook_slot!(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_0014DC80),
                fake_be_get_instance
            );
            hook_slot!(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_0014DD58),
                fake_be_get_interface
            );
            hook_slot!(
                addr_of_mut!(ssx3_ee::s02::OVERRIDE_00195B70),
                fake_load_common_table
            );
            hook_slot!(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002DB6D8),
                fake_crowd_render_ctor
            );
            hook_slot!(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002DB980),
                fake_crowd_anim_create
            );
            hook_slot!(
                addr_of_mut!(ssx3_ee::s05::OVERRIDE_002292E0),
                fake_crowd_reset
            );
            hook_slot!(addr_of_mut!(ssx3_ee::s10::OVERRIDE_00316CD0), fake_app_ctor);
            hook_slot!(addr_of_mut!(ssx3_ee::s14::OVERRIDE_003E6448), fake_mem_fill);
            hook_slot!(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_0023C850),
                fake_mc_manager_exists
            );
            hook_slot!(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002B4B48),
                fake_world_trigger_destroy
            );
            hook_slot!(
                addr_of_mut!(ssx3_ee::s07::OVERRIDE_00284C28),
                fake_audio_shutdown
            );
            hook_slot!(addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317400), fake_app_v02);
            hook_slot!(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E50),
                fake_operator_delete
            );
            hook_slot!(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_00398438),
                fake_font_set_free_fonts
            );
            hook_slot!(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00326A68),
                fake_pad_queue_shutdown
            );
            hook_slot!(
                addr_of_mut!(ssx3_ee::s07::OVERRIDE_00278308),
                fake_script_engine_unload
            );
            hook_slot!(
                addr_of_mut!(ssx3_ee::s14::OVERRIDE_003DEDC0),
                fake_ea_file_unmount_big
            );
            hook_slot!(
                addr_of_mut!(ssx3_ee::s01::OVERRIDE_0014DD98),
                fake_be_library_shutdown
            );
            hook_slot!(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_002380E8),
                fake_game_mode_man_destroy
            );
            hook_slot!(
                addr_of_mut!(ssx3_ee::s03::OVERRIDE_001A35E8),
                fake_fe_async_manager_dtor
            );
            hook_slot!(
                addr_of_mut!(ssx3_ee::s05::OVERRIDE_00229278),
                fake_purge_target
            );
            hook_slot!(
                addr_of_mut!(ssx3_ee::s08::OVERRIDE_002C7440),
                fake_console_config_create
            );
            hook_slot!(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00326A28),
                fake_pad_queue_init
            );
            hook_slot!(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_00375A08),
                fake_ps2_graphics_man_create
            );
            hook_slot!(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_0038DBD0),
                fake_light_man_create
            );
            hook_slot!(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_0038AEF8),
                fake_ps2_bezier_man_create
            );
            hook_slot!(
                addr_of_mut!(ssx3_ee::s05::OVERRIDE_00227BF0),
                fake_parse_command_line
            );
            hook_slot!(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003B39B8),
                fake_shps_find
            );
            hook_slot!(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_00369FF8),
                fake_graphics_snapshot
            );
            hook_slot!(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_00232328),
                fake_game_module_create
            );
            hook_slot!(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00316EF8),
                fake_app_set_next_module
            );
            hook_slot!(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_00237CF8),
                fake_game_mode_man_get_instance
            );
            hook_slot!(
                addr_of_mut!(ssx3_ee::s03::OVERRIDE_001A3590),
                fake_fe_async_manager_ctor
            );
            hook_slot!(
                addr_of_mut!(ssx3_ee::s03::OVERRIDE_001A3648),
                fake_fe_async_manager_init
            );
            hook_slot!(
                addr_of_mut!(ssx3_ee::s09::OVERRIDE_002DB700),
                fake_slot46_target
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    macro_rules! pair_result {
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

    // --- SSXApp_LoadLocale. -------------------------------------------------------------------
    // Branches: locale already present (`self+0x8c` nonzero) vs allocated + constructed; BE
    // getInstance/getInterface with interface 4; language 0..7 from options word bits 24..22;
    // vtable slot 3 with varied delta and language; optional getInterface fake rewrites
    // `self+0x8c` to a second locale (reload check); common-table call reloads the locale.
    // The source copy (0x535610, 0x288 bytes) exercises the aligned 8-byte loop and its tail.

    pair_result!(
        old_load_locale,
        new_load_locale,
        ssx3_ee::s05::f_00228a78__generated,
        a_ssx_app_load_locale
    );

    #[test]
    fn ssx_app_load_locale_boundary() {
        fakes::boundary(old_load_locale, new_load_locale, 64, &|c, seed| {
            let mut r = fakes::machine(c, seed, MAGIC as u64 ^ ENTRY_LOAD_LOCALE as u64, 0);
            c.pc = ENTRY_LOAD_LOCALE;
            reset_cfg(c);
            put64(c, RESULT, 0);
            alloc_ret(c, 0, LOADLOCALE_BLOCK);

            // Seed the real options block (0x288 bytes) and pick the language field.
            fill(c, &mut r, BE_OPTIONS, 0x288 / 4);
            let word0 = (r.next_u32() & !(0x7u32 << 22)) | ((seed % 8) << 22);
            put32(c, BE_OPTIONS, word0);

            for (loc, vt, delta, method) in [
                (LOCALE_A, VT_LOCALE_A, 0i16, METHOD_LOAD_A),
                (LOCALE_B, VT_LOCALE_B, -8i16, METHOD_LOAD_B),
            ] {
                fill(c, &mut r, loc, 0x20 / 4);
                put32(c, loc.wrapping_add(LOCALE_VTABLE), vt);
                fill(c, &mut r, vt, 0x40 / 4);
                put16(c, vt.wrapping_add(LOCALE_SLOT), delta as u16);
                put32(c, vt.wrapping_add(LOCALE_SLOT + 4), method);
            }

            let self_ptr = FIX + 0x800;
            fill(c, &mut r, self_ptr, 0x100 / 4);
            let has_locale = (seed / 8) % 3 != 0;
            put32(
                c,
                self_ptr + APP_LOCALE,
                if has_locale { LOCALE_A } else { 0 },
            );
            if (seed / 4) % 2 == 0 {
                set_mut(c, CFG_MUT_A_ADDR, self_ptr + APP_LOCALE, LOCALE_B);
            }
            c.g[A0][0] = self_ptr as u64;
            arm(c);
        });
    }

    // --- CrowdMan2d_ctor. ---------------------------------------------------------------------
    // Branches: the 128 id stores (fixed, plus the old body's empty 40-count loop), allocation
    // with flags 0x20000000, render constructor returning a different pointer than its block,
    // anim create returning the fixture anim object, partial 16-bit animation-record stores
    // with the anim's `+0x10` word, global singleton store, reset call. Whole 64-bit self return.

    pair_result!(
        old_crowd_ctor,
        new_crowd_ctor,
        ssx3_ee::s05::f_00229180__generated,
        a_crowd_man2d_ctor
    );

    #[test]
    fn crowd_man2d_ctor_boundary() {
        fakes::boundary(old_crowd_ctor, new_crowd_ctor, 32, &|c, seed| {
            let mut r = fakes::machine(c, seed, MAGIC as u64 ^ ENTRY_CROWD_CTOR as u64, 0);
            c.pc = ENTRY_CROWD_CTOR;
            reset_cfg(c);
            put64(c, RESULT, 0);
            alloc_ret(c, 0, FIX + 0x3000);

            let self_ptr = FIX + 0x1000;
            fill(c, &mut r, self_ptr, 0x240 / 4);
            fill(c, &mut r, CROWD_ANIM_OBJ, 0x40 / 4);
            put32(
                c,
                CROWD_ANIM_OBJ + CROWD_ANIM_WORD,
                0xabcd_0000 | (seed & 0xffff),
            );
            fill(c, &mut r, CROWD_ANIM_RECORD, 0x20 / 4);
            put32(c, GAME_GP.wrapping_sub(GP_CROWD_MAN), r.next_u32());

            c.g[A0][0] = high_bits(&mut r, seed) | self_ptr as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
            arm(c);
        });
    }

    // --- SSXApp_ctor. -------------------------------------------------------------------------
    // No data branches (the 11-word texture clear loop is fixed). Calls: App_ctor, then three
    // MEM_fill(address, 0, 8) calls; the empty-string global at gp+0xda0 is read after App_ctor
    // and optionally rewritten by that fake (reload check); returns self whole 64-bit.

    pair_result!(
        old_app_ctor,
        new_app_ctor,
        ssx3_ee::s05::f_00226830__generated,
        a_ssxapp_ctor
    );

    #[test]
    fn ssxapp_ctor_boundary() {
        fakes::boundary(old_app_ctor, new_app_ctor, 32, &|c, seed| {
            let mut r = fakes::machine(c, seed, MAGIC as u64 ^ ENTRY_APP_CTOR as u64, 0);
            c.pc = ENTRY_APP_CTOR;
            reset_cfg(c);
            put64(c, RESULT, 0);

            let self_ptr = FIX + 0x1000;
            fill(c, &mut r, self_ptr, 0x140 / 4);
            let empty_slot = GAME_GP.wrapping_add(GP_EMPTY_STRING);
            put32(c, empty_slot, r.next_u32());
            if (seed / 2) % 2 == 0 {
                set_mut(c, CFG_MUT_A_ADDR, empty_slot, r.next_u32());
            }
            c.g[A0][0] = high_bits(&mut r, seed) | self_ptr as u64;
            arm(c);
        });
    }

    // --- MCManager_Exists_Wrapper. ------------------------------------------------------------
    // Single call to MCManager_Exists (0x23c850); the callee ignores the caller's registers and
    // reads gp-0x47c itself. The wrapper forwards the callee's whole 64-bit v0.

    pair_result!(
        old_mc_manager_exists_wrapper,
        new_mc_manager_exists_wrapper,
        ssx3_ee::s05::f_00227fa0__generated,
        a_mc_manager_exists_wrapper
    );

    #[test]
    fn mc_manager_exists_wrapper_boundary() {
        fakes::boundary(
            old_mc_manager_exists_wrapper,
            new_mc_manager_exists_wrapper,
            16,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ ENTRY_MC_WRAPPER as u64, 0);
                c.pc = ENTRY_MC_WRAPPER;
                reset_cfg(c);
                put64(c, RESULT, 0);
                put32(c, GAME_GP.wrapping_sub(0x47c), seed);
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
                arm(c);
            },
        );
    }

    // --- SSXApp_v02. --------------------------------------------------------------------------
    // Calls world-trigger destroy, audio shutdown and App_v02 with the self pointer; then reads
    // the graphics singleton at gp+0x2a90 (optionally rewritten by App_v02: reload check) and
    // calls vtable slot 0x3b8 with the adjusted this and the object lane in a1; returns the
    // callee's whole v0.

    pair_result!(
        old_app_v02,
        new_app_v02,
        ssx3_ee::s05::f_00228bb8__generated,
        a_ssxapp_v02
    );

    #[test]
    fn ssxapp_v02_boundary() {
        fakes::boundary(old_app_v02, new_app_v02, 32, &|c, seed| {
            let mut r = fakes::machine(c, seed, MAGIC as u64 ^ ENTRY_APP_V02 as u64, 0);
            c.pc = ENTRY_APP_V02;
            reset_cfg(c);
            put64(c, RESULT, 0);

            for (obj, vt, delta, target) in [
                (V02_OBJ_A, V02_VT_A, -16i16, V02_TGT_A),
                (V02_OBJ_B, V02_VT_B, 24i16, V02_TGT_B),
            ] {
                put32(c, obj.wrapping_add(GFX_VTABLE), vt);
                fill(c, &mut r, vt, 0x40 / 4);
                put16(c, vt.wrapping_add(V02_SLOT), delta as u16);
                put32(c, vt.wrapping_add(V02_SLOT + 4), target);
            }
            let slot = GAME_GP.wrapping_add(GP_V02_GFX);
            put32(c, slot, V02_OBJ_A);
            if (seed / 4) % 2 == 0 {
                set_mut(c, CFG_MUT_A_ADDR, slot, V02_OBJ_B);
            }
            c.g[A0][0] = high_bits(&mut r, seed) | (FIX + 0x800) as u64;
            arm(c);
        });
    }

    // --- SSXApp_Shutdown. ---------------------------------------------------------------------
    // Branches: InputMaps entries zero/nonzero (4 combinations); Fonts zero/nonzero (free+delete
    // vs skip); PadCache zero/nonzero; ScriptEngine zero / nonzero with reloaded engine2 zero,
    // same or alternate (virtual destructor vs skip); GrMan Purge with reloaded pointer zero,
    // same or alternate object (destructor on either vtable vs skip); script-data, model, 11
    // texture, rewards and the five d4/d8/dc/e0/78 big files each zero/nonzero; delbigsync fake
    // rewrites the next handle after the first call; async manager zero/nonzero with its fake
    // rewriting the console pointer; console zero/nonzero. All global writes (gp-0x84c,
    // gp-0x854, gp-0x850, gp-0x848) and self fields compared.

    pair_result!(
        old_shutdown,
        new_shutdown,
        ssx3_ee::s05::f_00227fc0__generated,
        a_ssxapp_shutdown
    );

    #[test]
    fn ssxapp_shutdown_boundary() {
        fakes::boundary(old_shutdown, new_shutdown, 192, &|c, seed| {
            let mut r = fakes::machine(c, seed, MAGIC as u64 ^ ENTRY_SHUTDOWN as u64, 0);
            c.pc = ENTRY_SHUTDOWN;
            reset_cfg(c);
            put64(c, RESULT, 0);

            let gp_pad = GAME_GP.wrapping_sub(GP_PAD_QUEUE);
            let gp_engine = GAME_GP.wrapping_sub(GP_SCRIPT_ENGINE);
            let gp_gfx = GAME_GP.wrapping_sub(GP_GFX);
            let gp_app = GAME_GP.wrapping_sub(GP_APP);

            // Vtables and objects.
            put32(c, SH_ENGINE_A.wrapping_add(ENGINE_VTABLE), SH_VT_ENGINE_A);
            put32(c, SH_ENGINE_B.wrapping_add(ENGINE_VTABLE), SH_VT_ENGINE_B);
            fill(c, &mut r, SH_VT_ENGINE_A, 0x40 / 4);
            fill(c, &mut r, SH_VT_ENGINE_B, 0x40 / 4);
            put16(c, SH_VT_ENGINE_A.wrapping_add(SLOT_DTOR), (-8i16) as u16);
            put32(
                c,
                SH_VT_ENGINE_A.wrapping_add(SLOT_DTOR + 4),
                SH_TGT_ENG_DTOR_A,
            );
            put16(c, SH_VT_ENGINE_B.wrapping_add(SLOT_DTOR), 16);
            put32(
                c,
                SH_VT_ENGINE_B.wrapping_add(SLOT_DTOR + 4),
                SH_TGT_ENG_DTOR_B,
            );

            put32(c, SH_GFX_A.wrapping_add(GFX_VTABLE), SH_VT_GFX_A);
            put32(c, SH_GFX_B.wrapping_add(GFX_VTABLE), SH_VT_GFX_B);
            fill(c, &mut r, SH_VT_GFX_A, 0x40 / 4);
            fill(c, &mut r, SH_VT_GFX_B, 0x40 / 4);
            put16(c, SH_VT_GFX_A.wrapping_add(SLOT_GFX_PURGE), (-24i16) as u16);
            put32(
                c,
                SH_VT_GFX_A.wrapping_add(SLOT_GFX_PURGE + 4),
                SH_PURGE_TARGET,
            );
            put16(c, SH_VT_GFX_A.wrapping_add(SLOT_DTOR), 12);
            put32(
                c,
                SH_VT_GFX_A.wrapping_add(SLOT_DTOR + 4),
                SH_TGT_GFX_DTOR_A,
            );
            put16(c, SH_VT_GFX_B.wrapping_add(SLOT_GFX_PURGE), 0);
            put32(
                c,
                SH_VT_GFX_B.wrapping_add(SLOT_GFX_PURGE + 4),
                SH_PURGE_TARGET,
            );
            put16(c, SH_VT_GFX_B.wrapping_add(SLOT_DTOR), (-4i16) as u16);
            put32(
                c,
                SH_VT_GFX_B.wrapping_add(SLOT_DTOR + 4),
                SH_TGT_GFX_DTOR_B,
            );

            put32(c, SH_CONSOLE.wrapping_add(CONSOLE_VTABLE), SH_VT_CONSOLE);
            fill(c, &mut r, SH_VT_CONSOLE, 0x40 / 4);
            put16(c, SH_VT_CONSOLE.wrapping_add(SLOT_DTOR), 8);
            put32(c, SH_VT_CONSOLE.wrapping_add(SLOT_DTOR + 4), SH_TGT_CONSOLE);

            // Self fields.
            fill(c, &mut r, SH_SELF, 0x140 / 4);
            let (map0, map1) = match seed % 4 {
                0 => (0, 0),
                1 => (SH_MAP_A, 0),
                2 => (0, SH_MAP_B),
                _ => (SH_MAP_A, SH_MAP_B),
            };
            put32(c, SH_SELF + APP_INPUT_MAPS, map0);
            put32(c, SH_SELF + APP_INPUT_MAPS + 4, map1);
            put32(
                c,
                SH_SELF + APP_FONTS,
                if (seed / 4) % 2 == 0 { SH_FONTS } else { 0 },
            );
            let console_present = (seed / 8) % 2 == 0;
            put32(
                c,
                SH_SELF + APP_CONSOLE_CONFIG,
                if console_present { SH_CONSOLE } else { 0 },
            );
            put32(
                c,
                SH_SELF + APP_GAME_MODE_MAN,
                if seed % 2 == 0 { FIX + 0x3800 } else { 0 },
            );
            let async_present = (seed / 5) % 2 == 0;
            put32(
                c,
                SH_SELF + APP_ASYNC_MANAGER,
                if async_present { FIX + 0x3840 } else { 0 },
            );

            let handle = |r: &mut Rng| -> u32 {
                if r.next_u32() % 3 == 0 {
                    0
                } else {
                    FIX + 0x6000 + (r.next_u32() & 0xfc)
                }
            };
            let mutate_del = seed % 6 == 0;
            let d4 = if mutate_del {
                FIX + 0x6000
            } else {
                handle(&mut r)
            };
            put32(c, SH_SELF + APP_BIG_D4, d4);
            put32(c, SH_SELF + APP_BIG_D8, handle(&mut r));
            put32(c, SH_SELF + APP_BIG_DC, handle(&mut r));
            put32(c, SH_SELF + APP_BIG_E0, handle(&mut r));
            put32(c, SH_SELF + APP_BIG_78, handle(&mut r));
            // On mutation seeds the earlier big-file calls are all skipped, so the first
            // delbigsync call is the d4 one and its fake rewrite of self+0xd8 is observed when
            // the next field is loaded.
            put32(
                c,
                SH_SELF + APP_BIG_E4,
                if mutate_del { 0 } else { handle(&mut r) },
            );
            put32(
                c,
                SH_SELF + APP_BIG_E8,
                if mutate_del { 0 } else { handle(&mut r) },
            );
            for i in 0..APP_BIG_TEX_COUNT {
                put32(
                    c,
                    SH_SELF + APP_BIG_TEX + 4 * i,
                    if mutate_del { 0 } else { handle(&mut r) },
                );
            }
            put32(
                c,
                SH_SELF + APP_BIG_REWARDS,
                if mutate_del { 0 } else { handle(&mut r) },
            );

            let pad_cache = if (seed / 3) % 2 == 0 { FIX + 0x3c00 } else { 0 };
            put32(c, gp_pad, pad_cache);
            let engine_on = seed % 3 != 0;
            put32(c, gp_engine, if engine_on { SH_ENGINE_A } else { 0 });
            put32(c, gp_gfx, SH_GFX_A);
            put32(c, gp_app, SH_SELF);

            // Reload/mutation probes.
            if engine_on && seed % 7 == 0 {
                let val = if (seed / 7) % 2 == 0 { 0 } else { SH_ENGINE_B };
                set_mut(c, CFG_MUT_A_ADDR, gp_engine, val);
            }
            if seed % 5 == 0 {
                let val = if (seed / 5) % 2 == 0 { 0 } else { SH_GFX_B };
                set_mut(c, CFG_MUT_B_ADDR, gp_gfx, val);
            }
            if mutate_del {
                let val = if (seed / 6) % 2 == 0 { 0 } else { FIX + 0x6800 };
                set_mut(c, CFG_MUT_C_ADDR, SH_SELF + APP_BIG_D8, val);
            }
            if async_present && seed % 9 == 0 {
                let val = if (seed / 9) % 2 == 0 { 0 } else { SH_CONSOLE };
                set_mut(c, CFG_MUT_D_ADDR, SH_SELF + APP_CONSOLE_CONFIG, val);
            }

            c.g[A0][0] = high_bits(&mut r, seed) | SH_SELF as u64;
            arm(c);
        });
    }

    // --- SSXApp_Init. -------------------------------------------------------------------------
    // Linear body (two fixed pad allocations). Calls: console config create, alloc pm +
    // PadQueue_Init + gp-0x850 store, graphics create + vtable slot 2, light/bezier create,
    // 1-byte flag alloc, two 0x2a4 pad allocations, command-line parse (optionally rewrites
    // gp-0x854 and gp-0x848: reload checks), vtable slot 0x160 with 0x100, SHPS_Find, vtable
    // slot 0x170 load fn with six lanes (t0=1, t1=-1 journaled into fakes-owned RAM),
    // shape store to the reloaded self global, snapshot texture table, tint alloc and 16-byte
    // 1.0f vector (after the self+0xa4 store), module allocation/creation/install, game-mode
    // singleton store, async manager alloc/ctor/init. Leaves the last callee's v0.

    pair_result!(
        old_app_init,
        new_app_init,
        ssx3_ee::s05::f_00226900__generated,
        a_ssx_app_init_3
    );

    #[test]
    fn ssx_app_init_3_boundary() {
        fakes::boundary(old_app_init, new_app_init, 64, &|c, seed| {
            let mut r = fakes::machine(c, seed, MAGIC as u64 ^ ENTRY_APP_INIT as u64, 0);
            c.pc = ENTRY_APP_INIT;
            reset_cfg(c);
            put64(c, RESULT, 0);

            // Allocation returns (in call order).
            let allocs = [
                FIX + 0x10000, // pm (0x2efc)
                FIX + 0x14000, // 1-byte flag
                FIX + 0x15000, // pad record 0 (0x2a4)
                FIX + 0x16000, // pad record 1 (0x2a4)
                FIX + 0x17000, // tint (0x1c)
                FIX + 0x18000, // module block (0xc)
                FIX + 0x19000, // async manager (0x590)
            ];
            for (i, &ptr) in allocs.iter().enumerate() {
                alloc_ret(c, i as u32, ptr);
            }
            for &ptr in &[FIX + 0x15000, FIX + 0x16000, FIX + 0x17000] {
                fill(c, &mut r, ptr, 0x40 / 4);
            }

            let self_ptr = FIX + 0x1000;
            let alt_self = FIX + 0x1400;
            fill(c, &mut r, self_ptr, 0x140 / 4);
            fill(c, &mut r, alt_self, 0x140 / 4);

            // Graphics object vtable fields and slots.
            for (gfx, vt, delta10, delta160, delta170, tgt2, tgt160, tgt170) in [
                (
                    INIT_GFX0,
                    INIT_VT0,
                    -8i16,
                    16i16,
                    -16i16,
                    INIT_TGT_SLOT2,
                    INIT_TGT_OPTIONS,
                    INIT_SLOT46_TARGET,
                ),
                (
                    INIT_GFX1,
                    INIT_VT1,
                    24i16,
                    -24i16,
                    4i16,
                    FIX + 0x7020,
                    FIX + 0x7030,
                    INIT_SLOT46_TARGET,
                ),
            ] {
                put32(c, gfx.wrapping_add(GFX_VTABLE), vt);
                fill(c, &mut r, vt, 0x200 / 4);
                put16(c, vt.wrapping_add(SLOT_GFX_CREATE), delta10 as u16);
                put32(c, vt.wrapping_add(SLOT_GFX_CREATE + 4), tgt2);
                put16(c, vt.wrapping_add(SLOT_DISPLAY_OPTIONS), delta160 as u16);
                put32(c, vt.wrapping_add(SLOT_DISPLAY_OPTIONS + 4), tgt160);
                put16(c, vt.wrapping_add(SLOT_LOAD_SHAPE), delta170 as u16);
                put32(c, vt.wrapping_add(SLOT_LOAD_SHAPE + 4), tgt170);
            }

            let gp_gfx = GAME_GP.wrapping_sub(GP_GFX);
            let gp_app = GAME_GP.wrapping_sub(GP_APP);
            let gp_pad = GAME_GP.wrapping_sub(GP_PAD_QUEUE);
            let gp_flag = GAME_GP.wrapping_sub(GP_EXTRA_844);
            put32(c, gp_pad, r.next_u32());
            put32(c, gp_flag, r.next_u32());
            put32(c, gp_app, self_ptr);
            if (seed / 4) % 2 == 0 {
                set_mut(c, CFG_MUT_A_ADDR, gp_gfx, INIT_GFX1);
            }
            if (seed / 8) % 2 == 0 {
                set_mut(c, CFG_MUT_B_ADDR, gp_app, alt_self);
            }

            c.g[A0][0] = high_bits(&mut r, seed) | self_ptr as u64;
            c.g[A1][0] = match seed % 4 {
                0 => 0,
                1 => 1,
                2 => 0x0000_0003_0000_0004,
                _ => full64(&mut r),
            };
            c.g[A2][0] = match (seed / 2) % 4 {
                0 => 0,
                1 => (FIX + 0x800) as u64,
                _ => full64(&mut r),
            };
            arm(c);
        });
    }
}
