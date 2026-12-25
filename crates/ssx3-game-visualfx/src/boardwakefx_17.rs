//! `boardwakefx_17` (visual effects): the four effect-family destructors, the transition-manager
//! forwarding start, the two empty script-binding getters and the lens-flare initialisers.
//!
//! Guest objects and their vtable tables stay in guest RAM at their original addresses and
//! layouts, reached through the named offsets below. The destructors' inline base-class
//! unwinding copies the two static tables into a scratch frame of the old body's size
//! (`0x130` bytes, or `0x150` for `cDynamicSprayFX`) and patches the two halfword offsets at
//! `frame+8` and `frame+0x58`; the frame address stays live because it is published into the
//! owner's `+0x6e8`/`+0x6c0` hook fields (accepted stack bridge). Calls into code that is still
//! register-level go by address with whole 64-bit argument lanes.
//!
//! Floats: none computed here; the lens-flare initialiser only copies raw word bit patterns from
//! the gp-relative literals and the static colour tables, and `cTransitionMan_Start_2` clears
//! `f14` by moving zero into it. Not reproduced on purpose: cycle charges, guest stack frames
//! and saved registers (apart from the destructor table scratch), stale argument registers for
//! callees that ignore them, the fixed 16-turn counter loop of `LensFX_InitFlareSet` (no
//! observable effect), event delivery at loop back edges (no cycles charged, so the 60 Hz
//! boundary fixtures never make an event due), and the void destructors' incidental `v0`.
//! Kernel services: none.

use crate::abi::{arg, arg64, ret, set_ret};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::events::{deliver_event_here, event_due};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const RIDER_DTOR: u32 = 0x0011_b978;
const BUILTIN_DELETE: u32 = 0x0031_7e50;
const EA_MEM_FREE: u32 = 0x0031_7e98;
const PS2_SET_BRIGHTNESS_ALPHA: u32 = 0x0037_c720;
const TRANSITION_MAN_START: u32 = 0x002e_4370;
const LENS_FX_FLARE_CTOR_STUB: u32 = 0x002e_2860;
const LENS_FX_SET_DEFAULT_FLARES: u32 = 0x002f_43e0;

// --- Guest data and field offsets. -------------------------------------------------------------

/// Owner hook fields written by the effect-family destructors.
const OWNER_HOOK_6E8: u32 = 0x6e8;
const OWNER_HOOK_6D0: u32 = 0x6d0;
const OWNER_HOOK_6C0: u32 = 0x6c0;
const OWNER_HOOK_STATIC_6D0: u32 = 0x0045_9b90;

/// The two static vtable copies of each effect family, as the old
/// `0x490000 - sub` expressions.
const PULSE_TABLE_A: u32 = 0x0048_89c8;
const PULSE_TABLE_B: u32 = 0x0048_8a10;
const PULSE_FRAME: u32 = 0x130;
const PULSE_DELTA: u32 = 0x40;
const PULSE_COPY_HEAD: u32 = 0x002e_3834;
const PULSE_FILL_HEAD: u32 = 0x002e_3898;

const SPEED_TABLE_A: u32 = 0x0048_8550;
const SPEED_TABLE_B: u32 = 0x0048_8598;
const SPEED_FRAME: u32 = 0x130;
const SPEED_DELTA: u32 = 0x3b0;
const SPEED_COPY_HEAD: u32 = 0x002e_6524;
const SPEED_FILL_HEAD: u32 = 0x002e_6588;

const BOARD_WAKE_TABLE_A: u32 = 0x0048_8da8;
const BOARD_WAKE_TABLE_B: u32 = 0x0048_8df0;
const BOARD_WAKE_FRAME: u32 = 0x130;
const BOARD_WAKE_DELTA: u32 = 0xc0;
const BOARD_WAKE_COPY_HEAD: u32 = 0x002d_ce04;
const BOARD_WAKE_FILL_HEAD: u32 = 0x002d_ce68;

const DYNAMIC_TABLE_A: u32 = 0x0048_8360;
const DYNAMIC_TABLE_B: u32 = 0x0048_83a8;
const DYNAMIC_FRAME: u32 = 0x150;
const DYNAMIC_DELTA: u32 = 0x130;
const DYNAMIC_COPY_HEAD: u32 = 0x002d_f234;
const DYNAMIC_FILL_HEAD: u32 = 0x002d_f298;
const DYNAMIC_ARRAY_CALL_HEAD: u32 = 0x002d_f318;

/// `cSpeedBoostStreamerFX` fields read by its destructor.
const SPEED_STREAMER: u32 = 0x3ac;

/// `cBoardWakeFX` buffers freed by its destructor.
const BOARD_WAKE_BUFFER_C: u32 = 0x0c;
const BOARD_WAKE_BUFFER_10: u32 = 0x10;

/// `gp - 0x854`: the PS2 graphics manager passed to the brightness setter.
const GP_GRAPHICS_MAN: u32 = 0x854;

/// `cDynamicSprayFX` fields.
const DYNAMIC_EMITTER_ARRAY: u32 = 0x28;
const DYNAMIC_ARRAY_COUNT_BIAS: u32 = 0x10;
const DYNAMIC_BUFFER_2C: u32 = 0x2c;
const DYNAMIC_BUFFER_7C: u32 = 0x7c;
const DYNAMIC_EMITTER_STRIDE: u32 = 0x210;
const DYNAMIC_EMITTER_VTABLE: u32 = 0x1f8;
const DYNAMIC_VSLOT_DELTA: u32 = 0x20;
const DYNAMIC_VSLOT_METHOD: u32 = 0x24;

/// `cSunHalo` / lens-flare field words touched by the initialiser.
const FLARE_COUNT: u32 = 0x200;
const FLARE_CLEAR_204: u32 = 0x204;
const FLARE_CLEAR_2E: u32 = 0x2e;
const FLARE_CLEAR_2C: u32 = 0x2c;

/// Default flare records: nine 0x1c-byte lights at `self + 0x30`.
const FLARE_BASE: u32 = 0x30;
const FLARE_STRIDE: u32 = 0x1c;
const FLARE_TYPE: u32 = 0x00;
const FLARE_A: u32 = 0x04;
const FLARE_B: u32 = 0x08;
const FLARE_COL: u32 = 0x0c;
const FLARE_COUNT_VALUE: u32 = 9;

/// Static 16-byte colour records, 0x20 bytes apart (`D_004FAB80`..).
const FLARE_COLOUR_TABLE: u32 = 0x004f_ab80;
const FLARE_COLOUR_STRIDE: u32 = 0x20;

/// gp-relative `.lit4` literals read by `LensFX_SetDefaultFlares`.
const GP_LIT_38F0: u32 = 0x38f0;
const GP_LIT_38EC: u32 = 0x38ec;
const GP_LIT_38E8: u32 = 0x38e8;
const GP_LIT_38E4: u32 = 0x38e4;
const GP_LIT_38E0: u32 = 0x38e0;
const GP_LIT_38DC: u32 = 0x38dc;
const GP_LIT_38D8: u32 = 0x38d8;
const GP_LIT_38D4: u32 = 0x38d4;
const GP_LIT_38D0: u32 = 0x38d0;
const GP_LIT_38CC: u32 = 0x38cc;
const GP_LIT_38C8: u32 = 0x38c8;
const GP_LIT_38C4: u32 = 0x38c4;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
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

/// Run `f` in a scratch frame of `bytes` bytes below `sp`; restored when `f` completes normally.
fn with_frame<T>(c: &mut Cpu, bytes: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let old = c.g[SP][0];
    let base = (old as u32).wrapping_sub(bytes);
    c.g[SP][0] = sx(base);
    let r = f(c, base);
    if r.is_ok() {
        c.g[SP][0] = old;
    }
    r
}

/// Write the owner's three hook fields, then (when `flags_full == 0`) copy and patch the two
/// static vtable tables into the scratch frame and repoint `+0x6e8`/`+0x6c0` at the copies.
fn destructor_head(
    c: &mut Cpu,
    frame: u32,
    this: u32,
    flags_full: u64,
    table_a: u32,
    table_b: u32,
    delta: u32,
    copy_head: u32,
    fill_head: u32,
) {
    let owner = rd32(c, this);
    wr32(c, owner.wrapping_add(OWNER_HOOK_6E8), table_a);
    let owner = rd32(c, this);
    wr32(c, owner.wrapping_add(OWNER_HOOK_6D0), OWNER_HOOK_STATIC_6D0);
    let owner = rd32(c, this);
    wr32(c, owner.wrapping_add(OWNER_HOOK_6C0), table_b);
    if flags_full != 0 {
        return;
    }

    // First table: 0x40-byte loop plus one trailing 8-byte word.
    let mut src = table_a;
    let mut dst = frame;
    let end = table_a.wrapping_add(0x40);
    loop {
        let mut q = [0u64; 4];
        for (i, w) in q.iter_mut().enumerate() {
            *w = c.ld(src.wrapping_add((i * 8) as u32));
        }
        for (i, w) in q.iter().enumerate() {
            c.sd(dst.wrapping_add((i * 8) as u32), *w);
        }
        src = src.wrapping_add(0x20);
        dst = dst.wrapping_add(0x20);
        if src == end {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, copy_head);
        }
    }
    let tail = c.ld(src);
    c.sd(dst, tail);

    let owner = rd32(c, this);
    wr32(c, owner.wrapping_add(OWNER_HOOK_6E8), frame);
    let rider = rd32(c, this);
    let offset = this.wrapping_sub(rider.wrapping_sub(delta));
    let patch1 = (c.lhu(table_a.wrapping_add(8)) as u32).wrapping_add(offset);
    c.sh(frame.wrapping_add(8), patch1 as u64);

    // Second table: 0xa0-byte loop plus two trailing 8-byte words at frame+0x50.
    let mut src = table_b;
    let mut dst = frame.wrapping_add(0x50);
    let end = table_b.wrapping_add(0xa0);
    loop {
        let mut q = [0u64; 4];
        for (i, w) in q.iter_mut().enumerate() {
            *w = c.ld(src.wrapping_add((i * 8) as u32));
        }
        for (i, w) in q.iter().enumerate() {
            c.sd(dst.wrapping_add((i * 8) as u32), *w);
        }
        src = src.wrapping_add(0x20);
        dst = dst.wrapping_add(0x20);
        if src == end {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, fill_head);
        }
    }
    for i in 0..2u32 {
        let w = c.ld(src.wrapping_add(8 * i));
        c.sd(dst.wrapping_add(8 * i), w);
    }

    let owner = rd32(c, this);
    wr32(
        c,
        owner.wrapping_add(OWNER_HOOK_6C0),
        frame.wrapping_add(0x50),
    );
    let patch2 = (c.lhu(table_b.wrapping_add(8)) as u32).wrapping_add(offset);
    c.sh(frame.wrapping_add(0x58), patch2 as u64);
}

#[inline]
fn store_u64_unaligned(c: &mut Cpu, a: u32, v: u64) {
    for i in 0..8u32 {
        c.bus.write8(a.wrapping_add(i), (v >> (8 * i)) as u8);
    }
}

/// Copy one 16-byte flare colour record (`ldl`/`ldr` + `sdl`/`sdr` pairs).
fn copy_colour(c: &mut Cpu, src: u32, dst: u32) {
    let lo = c.bus.read64(src);
    let hi = c.bus.read64(src.wrapping_add(8));
    store_u64_unaligned(c, dst, lo);
    store_u64_unaligned(c, dst.wrapping_add(8), hi);
}

#[inline]
fn gp_word(c: &mut Cpu, offset: u32) -> u32 {
    let gp = c.g[GP][0] as u32;
    c.bus.read32(gp.wrapping_sub(offset))
}

// --- cPlayerPulseFX_dtor (0x2e37d0). -----------------------------------------------------------

/// `void cPlayerPulseFX_dtor(cPlayerPulseFX* self, int flags)` (0x2e37d0): install the pulse
/// family's three owner hooks; with `flags == 0` copy and patch the two vtable tables into the
/// scratch frame; call the rider destructor for flag bit 1 and delete `self` for bit 0.
pub fn c_player_pulse_fx_dtor(c: &mut Cpu, this_full: u64, flags_full: u64) -> R<u64> {
    let this = this_full as u32;
    with_frame(c, PULSE_FRAME, |c, frame| {
        destructor_head(
            c,
            frame,
            this,
            flags_full,
            PULSE_TABLE_A,
            PULSE_TABLE_B,
            PULSE_DELTA,
            PULSE_COPY_HEAD,
            PULSE_FILL_HEAD,
        );
        if (flags_full & 2) != 0 {
            let rider = c.lw(this);
            call_full(c, RIDER_DTOR, [rider, 0, 0, 0, 0, 0, 0, 0])?;
        }
        if (flags_full & 1) != 0 {
            return call_full(c, BUILTIN_DELETE, [this_full, 0, 0, 0, 0, 0, 0, 0]);
        }
        Ok(0)
    })
}

// --- cTransitionMan_Start_2 (0x2e44c8). --------------------------------------------------------

/// `void cTransitionMan_Start_2(self, a1, a2)` (0x2e44c8): forward to `cTransitionMan_Start`
/// with `a3 = t0 = t1 = 0` and `f14 = 0`, returning its whole `v0`.
pub fn c_transition_man_start_2(c: &mut Cpu, this_full: u64, a1: u64, a2: u64) -> R<u64> {
    c.f[14] = 0;
    call_full(c, TRANSITION_MAN_START, [this_full, a1, a2, 0, 0, 0, 0, 0])
}

// --- cSpeedBoostStreamerFX_dtor (0x2e64c0). ----------------------------------------------------

/// `void cSpeedBoostStreamerFX_dtor(self, flags)` (0x2e64c0): install the streamer family's
/// owner hooks and table scratch; free the streamer at `+0x3ac` when set; clear the screen fade
/// through the graphics manager; call the rider destructor for flag bit 1 and delete `self`
/// for bit 0.
pub fn c_speed_boost_streamer_fx_dtor(c: &mut Cpu, this_full: u64, flags_full: u64) -> R<u64> {
    let this = this_full as u32;
    with_frame(c, SPEED_FRAME, |c, frame| {
        destructor_head(
            c,
            frame,
            this,
            flags_full,
            SPEED_TABLE_A,
            SPEED_TABLE_B,
            SPEED_DELTA,
            SPEED_COPY_HEAD,
            SPEED_FILL_HEAD,
        );
        let streamer = c.lw(this.wrapping_add(SPEED_STREAMER));
        if streamer != 0 {
            call_full(c, EA_MEM_FREE, [streamer, 0, 0, 0, 0, 0, 0, 0])?;
        }
        c.f[12] = 0;
        let gp = c.g[GP][0] as u32;
        let man = c.lw(gp.wrapping_sub(GP_GRAPHICS_MAN));
        call_full(c, PS2_SET_BRIGHTNESS_ALPHA, [man, 0, 0, 0, 0, 0, 0, 0])?;
        if (flags_full & 2) != 0 {
            let rider = c.lw(this);
            call_full(c, RIDER_DTOR, [rider, 0, 0, 0, 0, 0, 0, 0])?;
        }
        if (flags_full & 1) != 0 {
            return call_full(c, BUILTIN_DELETE, [this_full, 0, 0, 0, 0, 0, 0, 0]);
        }
        Ok(0)
    })
}

// --- cBoardWakeFX_dtor (0x2dcda0). -------------------------------------------------------------

/// `void cBoardWakeFX_dtor(cBoardWakeFX* self, int flags)` (0x2dcda0): install the wake
/// family's owner hooks and table scratch; free the buffers at `+0xc` and `+0x10` when set;
/// call the rider destructor for flag bit 1 and delete `self` for bit 0.
pub fn board_wake_fx_dtor(c: &mut Cpu, this_full: u64, flags_full: u64) -> R<u64> {
    let this = this_full as u32;
    with_frame(c, BOARD_WAKE_FRAME, |c, frame| {
        destructor_head(
            c,
            frame,
            this,
            flags_full,
            BOARD_WAKE_TABLE_A,
            BOARD_WAKE_TABLE_B,
            BOARD_WAKE_DELTA,
            BOARD_WAKE_COPY_HEAD,
            BOARD_WAKE_FILL_HEAD,
        );
        let first = c.lw(this.wrapping_add(BOARD_WAKE_BUFFER_C));
        if first != 0 {
            call_full(c, EA_MEM_FREE, [first, 0, 0, 0, 0, 0, 0, 0])?;
        }
        let second = c.lw(this.wrapping_add(BOARD_WAKE_BUFFER_10));
        if second != 0 {
            call_full(c, EA_MEM_FREE, [second, 0, 0, 0, 0, 0, 0, 0])?;
        }
        if (flags_full & 2) != 0 {
            let rider = c.lw(this);
            call_full(c, RIDER_DTOR, [rider, 0, 0, 0, 0, 0, 0, 0])?;
        }
        if (flags_full & 1) != 0 {
            return call_full(c, BUILTIN_DELETE, [this_full, 0, 0, 0, 0, 0, 0, 0]);
        }
        Ok(0)
    })
}

// --- cDynamicSprayFX_dtor (0x2df1c8). ----------------------------------------------------------

/// `void cDynamicSprayFX_dtor(cDynamicSprayFX* self, int flags)` (0x2df1c8): install the spray
/// family's owner hooks and table scratch; run the emitter array's virtual destructors back to
/// front (reloading the array pointer after every call), free the array header, the `+0x2c`
/// and `+0x7c` buffers, call the rider destructor for flag bit 1 and delete `self` for bit 0.
pub fn cdynamic_spray_fx_dtor(c: &mut Cpu, this_full: u64, flags_full: u64) -> R<u64> {
    let this = this_full as u32;
    with_frame(c, DYNAMIC_FRAME, |c, frame| {
        destructor_head(
            c,
            frame,
            this,
            flags_full,
            DYNAMIC_TABLE_A,
            DYNAMIC_TABLE_B,
            DYNAMIC_DELTA,
            DYNAMIC_COPY_HEAD,
            DYNAMIC_FILL_HEAD,
        );
        let array = c.lw(this.wrapping_add(DYNAMIC_EMITTER_ARRAY));
        if array != 0 {
            let arr = array as u32;
            let count = c.lw(arr.wrapping_sub(DYNAMIC_ARRAY_COUNT_BIAS)) as i32;
            let span = count.wrapping_mul(DYNAMIC_EMITTER_STRIDE as i32) as u32;
            let mut elem = arr.wrapping_add(span);
            if elem != arr {
                elem = elem.wrapping_sub(DYNAMIC_EMITTER_STRIDE);
                loop {
                    let vt = c.lw(elem.wrapping_add(DYNAMIC_EMITTER_VTABLE)) as u32;
                    let delta = c.lh(vt.wrapping_add(DYNAMIC_VSLOT_DELTA)) as u32;
                    let method = c.lw(vt.wrapping_add(DYNAMIC_VSLOT_METHOD)) as u32;
                    let obj = sx(elem.wrapping_add(delta));
                    call_full(c, method, [obj, 0, 0, 0, 0, 0, 0, 0])?;
                    let now = c.lw(this.wrapping_add(DYNAMIC_EMITTER_ARRAY));
                    if now != sx(elem) {
                        elem = elem.wrapping_sub(DYNAMIC_EMITTER_STRIDE);
                        if event_due(c) {
                            deliver_event_here(c, DYNAMIC_ARRAY_CALL_HEAD);
                        }
                        continue;
                    }
                    break;
                }
            }
            let ptr = c.lw(this.wrapping_add(DYNAMIC_EMITTER_ARRAY));
            let header = sx((ptr as u32).wrapping_sub(DYNAMIC_ARRAY_COUNT_BIAS));
            call_full(c, EA_MEM_FREE, [header, 0, 0, 0, 0, 0, 0, 0])?;
        }
        let buffer2c = c.lw(this.wrapping_add(DYNAMIC_BUFFER_2C));
        if buffer2c != 0 {
            call_full(c, EA_MEM_FREE, [buffer2c, 0, 0, 0, 0, 0, 0, 0])?;
        }
        let buffer7c = c.lw(this.wrapping_add(DYNAMIC_BUFFER_7C));
        if buffer7c != 0 {
            call_full(c, EA_MEM_FREE, [buffer7c, 0, 0, 0, 0, 0, 0, 0])?;
        }
        if (flags_full & 2) != 0 {
            let rider = c.lw(this);
            call_full(c, RIDER_DTOR, [rider, 0, 0, 0, 0, 0, 0, 0])?;
        }
        if (flags_full & 1) != 0 {
            return call_full(c, BUILTIN_DELETE, [this_full, 0, 0, 0, 0, 0, 0, 0]);
        }
        Ok(0)
    })
}

// --- cTransitionMan_ScriptGetBindingCount (0x00284ad8). ----------------------------------------

/// `int cTransitionMan_ScriptGetBindingCount(this)` (0x00284ad8): always 0.
pub fn c_transition_man_script_get_binding_count_00284ad8() -> u32 {
    0
}

// --- cTransitionMan_ScriptGetBinding (0x00284ae0). ---------------------------------------------

/// `cScriptEntity* cTransitionMan_ScriptGetBinding(this, index)` (0x00284ae0): always null.
pub fn c_transition_man_script_get_binding_00284ae0(_this: u32, _index: u32) -> u32 {
    0
}

// --- LensFX_InitFlareSet (0x002f4380). ---------------------------------------------------------

/// `cSunHalo* LensFX_InitFlareSet(self)` (0x002f4380): run the flare constructor stub, clear
/// the `+0x204` word and the `+0x2e`/`+0x2c` halfwords in the old order, install the default
/// flares, and return the whole incoming `self`.
pub fn lensfx_init_flare_set(c: &mut Cpu, this_full: u64) -> R<u64> {
    call_full(c, LENS_FX_FLARE_CTOR_STUB, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    let this = this_full as u32;
    c.sw(this.wrapping_add(FLARE_CLEAR_204), 0);
    c.sh(this.wrapping_add(FLARE_CLEAR_2E), 0);
    c.sh(this.wrapping_add(FLARE_CLEAR_2C), 0);
    call_full(
        c,
        LENS_FX_SET_DEFAULT_FLARES,
        [this_full, 0, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(this_full)
}

// --- LensFX_SetDefaultFlares (0x002f43e0). -----------------------------------------------------

/// `void LensFX_SetDefaultFlares(LensFX* self)` (0x002f43e0): write the nine default 0x1c-byte
/// flare records (type, two raw float words from the gp-relative literals, and the 16-byte
/// colour copied from the static table), reset `mNumLens` to 0 and leave it at 9. Returns the
/// old final `v0` (9).
pub fn lensfx_set_default_flares(c: &mut Cpu, this: u32) -> u32 {
    wr32(c, this.wrapping_add(FLARE_COUNT), 0);
    let base = |i: u32| this.wrapping_add(FLARE_BASE + i * FLARE_STRIDE);
    let light = |c: &mut Cpu, i: u32, ty: u32, a: u32, b: u32| {
        let p = base(i);
        wr32(c, p.wrapping_add(FLARE_TYPE), ty);
        wr32(c, p.wrapping_add(FLARE_A), a);
        wr32(c, p.wrapping_add(FLARE_B), b);
        copy_colour(
            c,
            FLARE_COLOUR_TABLE.wrapping_add(i * FLARE_COLOUR_STRIDE),
            p.wrapping_add(FLARE_COL),
        );
    };

    let b04 = gp_word(c, GP_LIT_38F0);
    let a0 = gp_word(c, GP_LIT_38EC);
    light(c, 0, 1, a0, b04);

    let a1 = gp_word(c, GP_LIT_38E8);
    let b1 = gp_word(c, GP_LIT_38E4);
    light(c, 1, 3, a1, b1);

    let b2 = gp_word(c, GP_LIT_38E0);
    light(c, 2, 0, 0x3f00_0000, b2);

    let b3 = gp_word(c, GP_LIT_38DC);
    light(c, 3, 2, b2, b3);

    light(c, 4, 0, 0, b04);

    let a5 = gp_word(c, GP_LIT_38D8);
    let b5 = gp_word(c, GP_LIT_38D4);
    light(c, 5, 0, a5, b5);

    let a6 = gp_word(c, GP_LIT_38D0);
    let b6 = gp_word(c, GP_LIT_38CC);
    light(c, 6, 1, a6, b6);

    let a7 = gp_word(c, GP_LIT_38C8);
    light(c, 7, 3, a7, b04);

    let b8 = gp_word(c, GP_LIT_38C4);
    light(c, 8, 1, 0xbf80_0000, b8);

    wr32(c, this.wrapping_add(FLARE_COUNT), FLARE_COUNT_VALUE);
    FLARE_COUNT_VALUE
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        ret(c);
    }
}

fn a_c_player_pulse_fx_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_player_pulse_fx_dtor(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_c_transition_man_start_2(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_transition_man_start_2(c, arg64(c, 0), arg64(c, 1), arg64(c, 2));
    done_u64(c, ra, r);
}

fn a_c_speed_boost_streamer_fx_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_speed_boost_streamer_fx_dtor(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_board_wake_fx_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = board_wake_fx_dtor(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_cdynamic_spray_fx_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = cdynamic_spray_fx_dtor(c, arg64(c, 0), arg64(c, 1));
    done_u64(c, ra, r);
}

fn a_c_transition_man_script_get_binding_count_00284ad8(c: &mut Cpu) {
    let v = c_transition_man_script_get_binding_count_00284ad8();
    set_ret(c, v);
    ret(c);
}

fn a_c_transition_man_script_get_binding_00284ae0(c: &mut Cpu) {
    let v = c_transition_man_script_get_binding_00284ae0(arg(c, 0), arg(c, 1));
    set_ret(c, v);
    ret(c);
}

fn a_lensfx_init_flare_set(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lensfx_init_flare_set(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_lensfx_set_default_flares(c: &mut Cpu) {
    let v = lensfx_set_default_flares(c, arg(c, 0));
    set_ret(c, v);
    ret(c);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x002e_37d0, a_c_player_pulse_fx_dtor, "cPlayerPulseFX_dtor"),
    (
        0x002e_44c8,
        a_c_transition_man_start_2,
        "cTransitionMan_Start_2",
    ),
    (
        0x002e_64c0,
        a_c_speed_boost_streamer_fx_dtor,
        "cSpeedBoostStreamerFX_dtor",
    ),
    (0x002d_cda0, a_board_wake_fx_dtor, "cBoardWakeFX_dtor"),
    (
        0x002d_f1c8,
        a_cdynamic_spray_fx_dtor,
        "cDynamicSprayFX_dtor",
    ),
    (
        0x0028_4ad8,
        a_c_transition_man_script_get_binding_count_00284ad8,
        "cTransitionMan_ScriptGetBindingCount",
    ),
    (
        0x0028_4ae0,
        a_c_transition_man_script_get_binding_00284ae0,
        "cTransitionMan_ScriptGetBinding",
    ),
    (0x002f_4380, a_lensfx_init_flare_set, "LensFX_InitFlareSet"),
    (
        0x002f_43e0,
        a_lensfx_set_default_flares,
        "LensFX_SetDefaultFlares",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, T1, T2, T3, V0};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n27/gates.tsv` row `boardwakefx_17`).
    const GATE: u32 = DATA + 0x3e90;
    const MAGIC: u32 = 0x5e27_0021;

    // Private fixture range: DATA + 0x174_0000 .. DATA + 0x178_0000.
    const F: u32 = DATA + 0x174_0000;
    const RESULT: u32 = F;
    const CFG: u32 = F + 0x100;
    const CFG_RET: u32 = CFG;
    const CFG_DYN_MUTATE: u32 = CFG + 8;
    const CFG_DYN_THIS: u32 = CFG + 0x10;
    const CFG_JOURNAL: u32 = CFG + 0x20;
    const THIS: u32 = F + 0x1000;
    const RIDER: u32 = F + 0x2000;
    const ARRAY: u32 = F + 0x6000;
    const VT: u32 = F + 0x9000;
    const BUFFER_C: u32 = F + 0xb000;
    const BUFFER_10: u32 = F + 0xb100;
    const STREAMER: u32 = F + 0xb200;
    const MANAGER: u32 = F + 0xb300;

    const DYNAMIC_EMITTER_COUNT: u32 = 3;
    const FAKE_DELTA: u32 = 4;

    fn put16(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
    }

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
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

    fn zero_cfg(c: &mut Cpu) {
        for i in 0..0x40u32 {
            put32(c, CFG + 4 * i, 0);
        }
    }

    fn prepare(c: &mut Cpu, seed: u32, salt: u64) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ salt, 0);
        arm(c);
        zero_cfg(c);
        c.pc = salt as u32;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        r
    }

    fn flags_mode(seed: u32, r: &mut Rng) -> u64 {
        match seed % 8 {
            0 => 0,
            1 => 1,
            2 => 2,
            3 => 3,
            4 => 4,
            5 => 1u64 << 32,
            6 => 0xdead_beef_0000_0000,
            _ => full64(r) | 1,
        }
    }

    // --- Gated fakes. -------------------------------------------------------------------------

    fn fake_rider_dtor(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_rider_dtor),
                ssx3_ee::s00::f_0011b978__generated,
            );
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
        fakes::may_unwind(c);
    }

    fn fake_delete(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_delete),
                ssx3_ee::s10::f_00317e50__generated,
            );
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
        fakes::may_unwind(c);
    }

    fn fake_free(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_free), ssx3_ee::s10::f_00317e98__generated);
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
        fakes::may_unwind(c);
    }

    fn fake_brightness(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_brightness),
                ssx3_ee::s12::f_0037c720__generated,
            );
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
        fakes::may_unwind(c);
    }

    fn fake_transition_start(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_transition_start),
                ssx3_ee::s09::f_002e4370__generated,
            );
        }
        c.bus.write64(CFG_JOURNAL, c.g[T0][0]);
        c.bus.write64(CFG_JOURNAL + 8, c.g[T1][0]);
        c.bus.write64(CFG_JOURNAL + 16, c.f[14] as u64);
        c.g[V0][0] = c.bus.read64(CFG_RET);
        c.pc = c.g[RA][0] as u32;
        fakes::may_unwind(c);
    }

    fn fake_flare_ctor(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_flare_ctor),
                ssx3_ee::s09::f_002e2860__generated,
            );
        }
        if c.bus.read32(CFG_DYN_MUTATE) != 0 {
            let owner = c.bus.read32(CFG_DYN_THIS);
            c.bus
                .write32(owner + DYNAMIC_EMITTER_ARRAY, c.g[A0][0] as u32);
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
        fakes::may_unwind(c);
    }

    fn fake_default_flares(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_default_flares),
                ssx3_ee::s09::f_002f43e0__generated,
            );
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
        fakes::may_unwind(c);
    }

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s00::OVERRIDE_0011B978),
                fake_rider_dtor,
                prev_cell(fake_rider_dtor),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E50),
                fake_delete,
                prev_cell(fake_delete),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E98),
                fake_free,
                prev_cell(fake_free),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s12::OVERRIDE_0037C720),
                fake_brightness,
                prev_cell(fake_brightness),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s09::OVERRIDE_002E4370),
                fake_transition_start,
                prev_cell(fake_transition_start),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s09::OVERRIDE_002E2860),
                fake_flare_ctor,
                prev_cell(fake_flare_ctor),
            );
            hook(
                std::ptr::addr_of_mut!(ssx3_ee::s09::OVERRIDE_002F43E0),
                fake_default_flares,
                prev_cell(fake_default_flares),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    fn seed_tables(c: &mut Cpu, r: &mut Rng, table_a: u32, table_b: u32) {
        fill(c, r, table_a, 0x48 / 4);
        fill(c, r, table_b, 0xb0 / 4);
    }

    // --- cPlayerPulseFX_dtor. ------------------------------------------------------------------
    // Branches: flags == 0 copies/patches both tables; nonzero flags (including low bits 0,
    // high-bit-only and noncanonical values) skip the copies; flag bit 1 rider destructor;
    // flag bit 0 delete. Noncanonical whole `self` is forwarded to the delete call. Not reached:
    // event delivery at the copy-loop back edges (60 Hz fixtures have no due event).

    fn old_pulse_dtor(c: &mut Cpu) {
        ssx3_ee::s09::f_002e37d0__generated(c);
    }
    fn new_pulse_dtor(c: &mut Cpu) {
        a_c_player_pulse_fx_dtor(c);
    }

    #[test]
    fn c_player_pulse_fx_dtor_boundary() {
        fakes::boundary(old_pulse_dtor, new_pulse_dtor, 32, &|c, seed| {
            let mut r = prepare(c, seed, 0x002e37d0);
            fill(c, &mut r, THIS, 0x40 / 4);
            fill(c, &mut r, RIDER, 0x700 / 4);
            put32(c, THIS, RIDER);
            seed_tables(c, &mut r, PULSE_TABLE_A, PULSE_TABLE_B);
            c.g[A0][0] = high_bits(&mut r, seed) | THIS as u64;
            c.g[A1][0] = flags_mode(seed, &mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- cTransitionMan_Start_2. ---------------------------------------------------------------
    // Branches: none; forwards whole a0/a1/a2, zeroes a3/t0/t1/f14 (journaled by the fake), keeps
    // f12/f13 and returns the callee's whole v0.

    fn old_start_2(c: &mut Cpu) {
        ssx3_ee::s09::f_002e44c8__generated(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }
    fn new_start_2(c: &mut Cpu) {
        a_c_transition_man_start_2(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    #[test]
    fn c_transition_man_start_2_boundary() {
        fakes::boundary(old_start_2, new_start_2, 32, &|c, seed| {
            let mut r = prepare(c, seed, 0x002e44c8);
            put32(c, CFG_RET, r.next_u32());
            put32(c, CFG_RET + 4, r.next_u32());
            c.g[A0][0] = full64(&mut r);
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
            c.g[T0][0] = full64(&mut r);
            c.g[T1][0] = full64(&mut r);
            c.g[T2][0] = full64(&mut r);
            c.g[T3][0] = full64(&mut r);
            c.f[12] = r.edge_f32();
            c.f[13] = r.edge_f32();
            c.f[14] = r.edge_f32();
            c.f[15] = r.edge_f32();
        });
    }

    // --- cSpeedBoostStreamerFX_dtor. -----------------------------------------------------------
    // Branches: flags == 0 copy path; nonzero flags including high-only; streamer at +0x3ac
    // zero/nonzero; brightness setter with f12 = 0; rider destructor bit 1; delete bit 0.
    // Not reached: event delivery at the copy-loop back edges (60 Hz fixtures have none).

    fn old_speed_dtor(c: &mut Cpu) {
        ssx3_ee::s09::f_002e64c0__generated(c);
    }
    fn new_speed_dtor(c: &mut Cpu) {
        a_c_speed_boost_streamer_fx_dtor(c);
    }

    #[test]
    fn c_speed_boost_streamer_fx_dtor_boundary() {
        let setup = |c: &mut Cpu, seed: u32| {
            let mut r = prepare(c, seed, 0x002e64c0);
            fill(c, &mut r, THIS, 0x3b0 / 4);
            fill(c, &mut r, RIDER, 0x700 / 4);
            put32(c, THIS, RIDER);
            put32(
                c,
                THIS + SPEED_STREAMER,
                if (seed / 8) % 2 == 0 { 0 } else { STREAMER },
            );
            seed_tables(c, &mut r, SPEED_TABLE_A, SPEED_TABLE_B);
            c.bus
                .write32(GAME_GP.wrapping_sub(GP_GRAPHICS_MAN), MANAGER);
            c.g[A0][0] = high_bits(&mut r, seed) | THIS as u64;
            c.g[A1][0] = flags_mode(seed, &mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
            c.f[12] = r.edge_f32();
            c.f[13] = r.edge_f32();
        };
        fakes::boundary(old_speed_dtor, new_speed_dtor, 48, &setup);
        // And with each call in turn not coming back.
        fakes::boundary_mapped_unwinding(
            old_speed_dtor,
            new_speed_dtor,
            96,
            4,
            &setup,
            |_, _| fakes::Map::Keep,
            &[],
        );
    }

    // --- cBoardWakeFX_dtor. --------------------------------------------------------------------
    // Branches: flags == 0 copy path and nonzero flags; +0xc / +0x10 zero/nonzero in all four
    // combinations (each reloaded after the previous free); rider destructor bit 1; delete bit 0.
    // Not reached: event delivery at the copy-loop back edges (60 Hz fixtures have no due event).

    fn old_board_wake_dtor(c: &mut Cpu) {
        ssx3_ee::s09::f_002dcda0__generated(c);
    }
    fn new_board_wake_dtor(c: &mut Cpu) {
        a_board_wake_fx_dtor(c);
    }

    #[test]
    fn board_wake_fx_dtor_boundary() {
        fakes::boundary(old_board_wake_dtor, new_board_wake_dtor, 32, &|c, seed| {
            let mut r = prepare(c, seed, 0x002dcda0);
            fill(c, &mut r, THIS, 0x40 / 4);
            fill(c, &mut r, RIDER, 0x700 / 4);
            put32(c, THIS, RIDER);
            put32(
                c,
                THIS + BOARD_WAKE_BUFFER_C,
                if (seed / 4) % 2 == 0 { 0 } else { BUFFER_C },
            );
            put32(
                c,
                THIS + BOARD_WAKE_BUFFER_10,
                if (seed / 8) % 2 == 0 { 0 } else { BUFFER_10 },
            );
            seed_tables(c, &mut r, BOARD_WAKE_TABLE_A, BOARD_WAKE_TABLE_B);
            c.g[A0][0] = high_bits(&mut r, seed) | THIS as u64;
            c.g[A1][0] = flags_mode(seed, &mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- cDynamicSprayFX_dtor. -----------------------------------------------------------------
    // Branches: flags == 0 copy path and nonzero flags; emitter array null vs present; count
    // 0..3; the back-to-front virtual destructor loop with signed deltas (and the early stop
    // when a fake callback rewrites `+0x28`, plus natural termination); free of the array
    // header after reloading `+0x28`; +0x2c and +0x7c zero/nonzero; rider bit 1; delete bit 0.
    // Not reached: event delivery at the copy-fill and array-loop back edges (60 Hz fixtures).

    fn old_spray_dtor(c: &mut Cpu) {
        ssx3_ee::s09::f_002df1c8__generated(c);
    }
    fn new_spray_dtor(c: &mut Cpu) {
        a_cdynamic_spray_fx_dtor(c);
    }

    #[test]
    fn cdynamic_spray_fx_dtor_boundary() {
        fakes::boundary(old_spray_dtor, new_spray_dtor, 64, &|c, seed| {
            let mut r = prepare(c, seed, 0x002df1c8);
            fill(c, &mut r, THIS, 0x80 / 4);
            fill(c, &mut r, RIDER, 0x700 / 4);
            put32(c, THIS, RIDER);
            seed_tables(c, &mut r, DYNAMIC_TABLE_A, DYNAMIC_TABLE_B);
            let has_array = (seed / 8) % 2 == 0;
            let count = (seed / 16) % 4;
            let mutate = has_array && count >= 2 && seed % 16 == 0;
            fill(
                c,
                &mut r,
                ARRAY - 0x10,
                (0x10 + DYNAMIC_EMITTER_COUNT * DYNAMIC_EMITTER_STRIDE) / 4,
            );
            put32(c, ARRAY - 0x10, count);
            fill(c, &mut r, VT, 0x40 / 4);
            let delta: i16 = if mutate {
                0
            } else {
                match (seed / 4 + 1) % 4 {
                    0 => 0,
                    1 => FAKE_DELTA as i16,
                    2 => -(FAKE_DELTA as i16),
                    _ => 0x7ff0,
                }
            };
            put16(c, VT + DYNAMIC_VSLOT_DELTA, delta as u16);
            put32(
                c,
                VT + DYNAMIC_VSLOT_METHOD,
                if mutate { 0x002e_2860 } else { fakes::FAKE },
            );
            for i in 0..count {
                put32(
                    c,
                    ARRAY + DYNAMIC_EMITTER_STRIDE * i + DYNAMIC_EMITTER_VTABLE,
                    VT,
                );
            }
            put32(
                c,
                THIS + DYNAMIC_EMITTER_ARRAY,
                if has_array { ARRAY } else { 0 },
            );
            put32(
                c,
                THIS + DYNAMIC_BUFFER_2C,
                if (seed / 2) % 2 == 0 { 0 } else { F + 0xc000 },
            );
            put32(
                c,
                THIS + DYNAMIC_BUFFER_7C,
                if (seed / 4) % 2 == 0 { 0 } else { F + 0xc100 },
            );
            if mutate {
                put32(c, CFG_DYN_MUTATE, 1);
                put32(c, CFG_DYN_THIS, THIS);
            }
            c.g[A0][0] = high_bits(&mut r, seed) | THIS as u64;
            c.g[A1][0] = flags_mode(seed, &mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
        });
    }

    // --- cTransitionMan_ScriptGetBindingCount. -------------------------------------------------
    // Leaf, no branches: returns zero, ignores all arguments.

    fn old_binding_count(c: &mut Cpu) {
        ssx3_ee::s07::f_00284ad8__generated(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }
    fn new_binding_count(c: &mut Cpu) {
        a_c_transition_man_script_get_binding_count_00284ad8(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    #[test]
    fn c_transition_man_script_get_binding_count_00284ad8_boundary() {
        fakes::boundary_mapped(
            old_binding_count,
            new_binding_count,
            16,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x00284ad8);
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- cTransitionMan_ScriptGetBinding. ------------------------------------------------------
    // Leaf, no branches: returns zero (null script entity), ignores all arguments.

    fn old_binding(c: &mut Cpu) {
        ssx3_ee::s07::f_00284ae0__generated(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }
    fn new_binding(c: &mut Cpu) {
        a_c_transition_man_script_get_binding_00284ae0(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    #[test]
    fn c_transition_man_script_get_binding_00284ae0_boundary() {
        fakes::boundary_mapped(
            old_binding,
            new_binding,
            16,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x00284ae0);
                c.g[A0][0] = full64(&mut r);
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- LensFX_InitFlareSet. ------------------------------------------------------------------
    // Branches: none (the old fixed 16-turn counter loop has no observable effect beyond its
    // cycle charges/events); constructor stub call, the +0x204/+0x2e/+0x2c clears in old order,
    // default-flares call, and the whole incoming self returned (including high bits).

    fn old_init_flares(c: &mut Cpu) {
        ssx3_ee::s09::f_002f4380__generated(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }
    fn new_init_flares(c: &mut Cpu) {
        a_lensfx_init_flare_set(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    #[test]
    fn lensfx_init_flare_set_boundary() {
        fakes::boundary(old_init_flares, new_init_flares, 16, &|c, seed| {
            let mut r = prepare(c, seed, 0x002f4380);
            fill(c, &mut r, THIS, 0x210 / 4);
            c.g[A0][0] = high_bits(&mut r, seed) | THIS as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
            c.f[12] = r.edge_f32();
            c.f[13] = r.edge_f32();
        });
    }

    // --- LensFX_SetDefaultFlares. --------------------------------------------------------------
    // Leaf, no branches: nine flare records (type/a/b and 16-byte colour copy from the static
    // table into possibly 4-mod-8 destination offsets via unaligned stores), count reset to 0
    // and left at 9, final v0 = 9; gp-relative literals and colour table fully random.

    fn old_default_flares(c: &mut Cpu) {
        ssx3_ee::s09::f_002f43e0__generated(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }
    fn new_default_flares(c: &mut Cpu) {
        a_lensfx_set_default_flares(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    #[test]
    fn lensfx_set_default_flares_boundary() {
        fakes::boundary_mapped(
            old_default_flares,
            new_default_flares,
            16,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x002f43e0);
                let this = THIS + 4 * (seed % 2) as u32;
                fill(c, &mut r, THIS, 0x240 / 4);
                fill(c, &mut r, GAME_GP.wrapping_sub(GP_LIT_38F0), 12);
                fill(c, &mut r, FLARE_COLOUR_TABLE, (9 * FLARE_COLOUR_STRIDE) / 4);
                c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }
}
