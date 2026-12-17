//! `loadscreens_prestart` (main loop and game modes), native (`docs/plans/single-loop.md`, cluster
//! n24, list `list-n24-main-loadscreens_prestart-1`): the pre-start screen update/render/exit,
//! the init/pre-game/pre-FE load screen v-tables and update/render/exit methods, the start
//! screen, and the game load screen enter/unload.
//!
//! The app (`gp - 0x848`), graphics manager (`gp - 0x854`, v-table at `+0x10d8`), pad queue
//! (`gp - 0x850`), load indicator (`app + 0xa4`), exit flags (`gp + 0x1234`, `+0x12d8`,
//! `+0x14e8`) and the screen/module objects stay in guest RAM at their original layouts and are
//! reached through named offsets. Calls into still register-level code go through `call_full`
//! by address with whole 64-bit argument lanes (same-unit calls included), and gcc 2.9x v-table
//! slots through `vslot` with `this = obj + delta`.
//!
//! Floats use the PS2 FPU helpers (`FpuF32`): the load-indicator fades add/subtract the global
//! step words and compare/clamp through the same total-order compares as `add.s`/`sub.s`/`c.lt.s`/
//! `c.eq.s`. `cGameLoadScreen_Unload` sets `f12 = 1.0f` for its volume call, as the old body's
//! `mtc1` did.
//!
//! Scratch bridge under Rule 4: the four render methods and `StartScreen_Enter` /
//! `cGameLoadScreen_Enter` keep the old frame base as the one-call 12-byte vector scratch handed
//! to the `sVec3` virtual method; `with_stack` lowers `sp` by the old frame size so the base
//! address and unwind behavior match.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers (apart from
//! the one-call scratch bases above), stale argument lanes for callees that ignore them, the
//! incoming callee-saved scratch values, and incidental `v0` leftovers of void paths (the
//! adapters leave the last callee result untouched, except where the function returns a value).
//! Event delivery at `cGameLoadScreen_Unload`'s loop back edge uses `event_due`/
//! `deliver_event_here`; the 60 Hz boundary fixtures never make an event due. Kernel services:
//! none.

use crate::abi::{arg64, ret, set_ret};
use crate::call::{call_ptr, Unwound, JOB_RA};
use crate::events::{deliver_event_here, event_due};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const LOAD_INDICATOR_ADVANCE: u32 = 0x0023_1f80;
const LOAD_INDICATOR_RENDER: u32 = 0x0023_1fc0;
const APP_MODULE_CTOR: u32 = 0x0023_1cd0;
const APP_MODULE_UPDATE: u32 = 0x0023_1cb0;
const APP_MODULE_TRY_EXIT: u32 = 0x0023_1cf0;
const APP_MODULE_RENDER_FADE: u32 = 0x0023_1d60;
const START_SCREEN_CTOR: u32 = 0x0023_2ae0;
const FUNC_00186A08: u32 = 0x0018_6a08;
const SSX_APP_START_GAME_LOAD: u32 = 0x0022_81d8;
const AUDIO_GET: u32 = 0x0028_b180;
const AUDIO_FUNC_28F768: u32 = 0x0028_f768;
const AUDIO_FUNC_28FA98: u32 = 0x0028_fa98;
const MEM_ALLOC: u32 = 0x0031_7d70;
const APP_SET_NEXT_MODULE: u32 = 0x0031_6ef8;
const OPERATOR_DELETE: u32 = 0x0031_7e50;
const FUNC_326CA0: u32 = 0x0032_6ca0;
const FUNC_326CC8: u32 = 0x0032_6cc8;
const FUNC_369FF8: u32 = 0x0036_9ff8;
const FUNC_36A020: u32 = 0x0036_a020;
const UI_ENGINE_CTOR: u32 = 0x0039_7b08;
const UI_ENGINE_RELEASE: u32 = 0x0039_7b70;
const UI_ENGINE_LOAD_FILE: u32 = 0x0039_7c40;
const UI_ENGINE_HIDE: u32 = 0x0039_7df8;
const UI_ENGINE_UPDATE: u32 = 0x0039_8038;
const UI_STATE_CTOR: u32 = 0x0039_e2a0;
const UI_STATE_MGR_PUSH: u32 = 0x0039_f400;

// --- Guest data, globals and layouts. ----------------------------------------------------------

/// `gp - 0x848`: `D_004A28A8`, the `SSXApp*` / app singleton.
const GP_APP: i32 = -0x848;
/// `gp - 0x850`: `D_004A28A0`, the pad queue.
const GP_PAD_QUEUE: i32 = -0x850;
/// `gp - 0x854`: `D_004A289C`, the graphics manager (`PS2GraphicsMan*`).
const GP_GRAPHICS_MAN: i32 = -0x854;
/// The load-indicator progress step (`gp - 0x5198`).
const GP_LOADER_STEP: i32 = -0x5198;
/// The pre-start timer steps (`gp - 0x5194`, `gp - 0x5190`).
const GP_TIMER_STEP: i32 = -0x5194;
const GP_TIMER_EXTRA: i32 = -0x5190;
/// The init load screen fade steps (`gp - 0x518c`, `gp - 0x5188`).
const GP_INIT_FADE_OUT: i32 = -0x518c;
const GP_INIT_FADE_IN: i32 = -0x5188;
/// The pre-game load screen fade steps (`gp - 0x5184`, `gp - 0x5180`).
const GP_PREGAME_FADE_OUT: i32 = -0x5184;
const GP_PREGAME_FADE_IN: i32 = -0x5180;
/// The pre-FE load screen fade steps (`gp - 0x517c`, `gp - 0x5178`).
const GP_PREFE_FADE_OUT: i32 = -0x517c;
const GP_PREFE_FADE_IN: i32 = -0x5178;
/// The three start-screen exit flags (`D_004A4324`, `D_004A45D8`, `D_004A43C8`).
const GP_EXIT_FLAG_4324: i32 = 0x1234;
const GP_EXIT_FLAG_45D8: i32 = 0x14e8;
const GP_EXIT_FLAG_43C8: i32 = 0x12d8;

/// App fields.
const APP_NEXT_MODULE: u32 = 0x04;
const APP_FONTS: u32 = 0x88;
const APP_LOCALE: u32 = 0x8c;
const APP_LOAD_INDICATOR: u32 = 0xa4;

/// Load indicator / module fields.
const LOADER_LEVEL: u32 = 0x04;
const PRESTART_TIMER: u32 = 0x04;
const PRESTART_NEXT: u32 = 0x08;
const PRESTART_MODULE_STATE: u32 = 0x04;
const INIT_MODE: u32 = 0x04;
const INIT_DONE: u32 = 0x08;
const PRE_LOAD_FLAG: u32 = 0x04;
const LOAD_SCREEN_DONE: u32 = 0x04;
const PAD_LOADING_COUNT: u32 = 0x2ee8;

/// Screen fields.
const START_ENGINE: u32 = 0x0c;
const START_FRAMES: u32 = 0x14;
const START_MODE: u32 = 0x18;

/// Graphics-manager v-table field and slots.
const GFX_VTABLE: u32 = 0x10d8;
const VT_ACTIVE: u32 = 0x88;
const VT_VEC_SEND: u32 = 0x78;
const VT_FRAME_END: u32 = 0x98;
const VT_FRAME_BEGIN: u32 = 0xa0;
const VT_LOAD_SCREEN: u32 = 0x160;
const VT_UNLOAD_OBJECT: u32 = 0x190;

/// UI engine node/state fields.
const UI_FONTS: u32 = 0x08;
const UI_NODE: u32 = 0x0c;
const UI_LOCALE: u32 = 0x10;
const UI_STATE_STACK: u32 = 0x18;
const UI_NODE_BYTE: u32 = 0x04;
const UI_NODE_VTABLE: u32 = 0x08;
const UI_NODE_F0C: u32 = 0x0c;
const UI_NODE_F10: u32 = 0x10;
const UI_NODE_F14: u32 = 0x14;
const UI_NODE_F18: u32 = 0x18;
const UI_STATE_VTABLE: u32 = 0x08;

/// The load-screen object offsets (`self + 0x10` and `+ 0x14` are the two owned sub-objects).
const SCREEN_UI: u32 = 0x0c;
const SCREEN_SUB_0: u32 = 0x10;
const SCREEN_SUB_1: u32 = 0x14;

/// V-tables installed by the constructors/destructors and the created modules.
const INIT_LOAD_SCREEN_VTABLE: u32 = 0x0046_d970;
const PRE_GAME_LOAD_SCREEN_VTABLE: u32 = 0x0047_d8a8;
const PRE_FE_LOAD_SCREEN_VTABLE: u32 = 0x0047_d860;
const PRE_GAME_MODULE_VTABLE: u32 = 0x0047_d788;
const PRE_FE_MODULE_VTABLE: u32 = 0x0047_d740;
const PRE_START_MODULE_VTABLE: u32 = 0x0047_d8f0;
const START_UI_NODE_VTABLE: u32 = 0x0046_d1d0;
const START_UI_STATE_VTABLE: u32 = 0x0047_ca18;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

#[inline]
fn rd_f(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(rd32(c, a))
}

#[inline]
fn gp_at(c: &Cpu, off: i32) -> u32 {
    (c.g[GP][0] as u32).wrapping_add(off as u32)
}

#[inline]
fn gp_ptr(c: &mut Cpu, off: i32) -> u32 {
    rd32(c, gp_at(c, off))
}

#[inline]
fn gp_f(c: &mut Cpu, off: i32) -> FpuF32 {
    rd_f(c, gp_at(c, off))
}

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    let v = c.g[V0][0];
    Ok(v)
}

/// Read a gcc 2.9x v-table slot `slot` of the object `obj` whose v-table pointer is at
/// `vtable_field`: `lh` delta at `+slot`, `lw` function pointer at `+slot+4`. Returns
/// `(sx(obj + delta), fn)`, i.e. the adjusted `this` and the call target.
fn vslot(c: &mut Cpu, obj: u32, vtable_field: u32, slot: u32) -> (u64, u32) {
    let vt = rd32(c, obj.wrapping_add(vtable_field));
    let at = vt.wrapping_add(slot);
    let delta = c.lh(at) as u32;
    let func = rd32(c, at.wrapping_add(4));
    (sx(obj.wrapping_add(delta)), func)
}

/// Run `f` in the old frame size below `sp`; `sp` is restored on normal completion and left
/// lowered when a call unwinds (the old prologue/epilogue).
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

/// The shared `PreStartScreen_Render` / `InitLoadScreen_Render` / `cPreGameLoadScreen_Render` /
/// `cPreFELoadScreen_Render` body: if the graphics manager's active query is nonzero, push a
/// zero vector, draw the load indicator and finish the frame; return 1 when drawn.
fn fe_load_screen_render(c: &mut Cpu) -> R<u32> {
    with_stack(c, 0x20, |c, base| {
        let gfx = gp_ptr(c, GP_GRAPHICS_MAN);
        let (active_this, active) = vslot(c, gfx, GFX_VTABLE, VT_ACTIVE);
        let is_active = call_full(c, active, [active_this, 0, 0, 0, 0, 0, 0, 0])?;
        if is_active == 0 {
            return Ok(0);
        }
        let gfx = gp_ptr(c, GP_GRAPHICS_MAN);
        let (send_this, send) = vslot(c, gfx, GFX_VTABLE, VT_VEC_SEND);
        c.sw(base, 0);
        c.sw(base.wrapping_add(4), 0);
        c.sw(base.wrapping_add(8), 0);
        call_full(c, send, [send_this, sx(base), 0, 0, 0, 0, 0, 0])?;
        let app = gp_ptr(c, GP_APP);
        let loader = rd32(c, app.wrapping_add(APP_LOAD_INDICATOR));
        call_full(c, LOAD_INDICATOR_RENDER, [sx(loader), 0, 0, 0, 0, 0, 0, 0])?;
        let gfx = gp_ptr(c, GP_GRAPHICS_MAN);
        let (end_this, end) = vslot(c, gfx, GFX_VTABLE, VT_FRAME_BEGIN);
        call_full(c, end, [end_this, 0, 0, 0, 0, 0, 0, 0])?;
        Ok(1)
    })
}

/// The three load-screen `TryExit`s: set the done flag (`done_off`) and return whether the load
/// indicator's progress is zero (`f0 == 0.0f`).
fn load_screen_try_exit(c: &mut Cpu, this: u32, done_off: u32) -> u32 {
    let app = gp_ptr(c, GP_APP);
    c.sw(this.wrapping_add(done_off), 1);
    let loader = rd32(c, app.wrapping_add(APP_LOAD_INDICATOR));
    let level = rd_f(c, loader.wrapping_add(LOADER_LEVEL));
    if level.eq_s(FpuF32::ZERO) {
        1
    } else {
        0
    }
}

/// The shared fade update of the init and pre-game/pre-FE load screens: advance the indicator,
/// step the loader progress toward 1 (fading in) or 0 (fading out) with the two given step
/// globals and clamp, then spawn the module when the app has none. `fade_in` selects the add
/// branch; `step` is `(fade_out, fade_in)`.
fn load_screen_update(
    c: &mut Cpu,
    this: u32,
    field: u32,
    steps: (i32, i32),
    spawn: impl FnOnce(&mut Cpu) -> R<()>,
) -> R<()> {
    with_stack(c, 0x20, |c, _| {
        let app = gp_ptr(c, GP_APP);
        let loader = rd32(c, app.wrapping_add(APP_LOAD_INDICATOR));
        call_full(c, LOAD_INDICATOR_ADVANCE, [sx(loader), 0, 0, 0, 0, 0, 0, 0])?;
        let fade_in = rd32(c, this.wrapping_add(field)) == 0;
        let app = gp_ptr(c, GP_APP);
        let loader = rd32(c, app.wrapping_add(APP_LOAD_INDICATOR));
        if fade_in {
            let step = gp_f(c, steps.1);
            let cur = rd_f(c, loader.wrapping_add(LOADER_LEVEL));
            let sum = cur + step;
            let clamp = FpuF32::ONE.lt(sum);
            c.sw(loader.wrapping_add(LOADER_LEVEL), sum.0 as u64);
            if clamp {
                c.sw(loader.wrapping_add(LOADER_LEVEL), FpuF32::ONE.0 as u64);
            }
        } else {
            let step = gp_f(c, steps.0);
            let cur = rd_f(c, loader.wrapping_add(LOADER_LEVEL));
            let out = cur - step;
            let clamp = out.lt(FpuF32::ZERO);
            c.sw(loader.wrapping_add(LOADER_LEVEL), out.0 as u64);
            if clamp {
                c.sw(loader.wrapping_add(LOADER_LEVEL), FpuF32::ZERO.0 as u64);
            }
        }
        let app = gp_ptr(c, GP_APP);
        if rd32(c, app.wrapping_add(APP_NEXT_MODULE)) == 0 {
            spawn(c)?;
        }
        Ok(())
    })
}

// --- PreStartScreen_Update (0x00232348). -------------------------------------------------------

/// `void PreStartScreen_Update(PreStartScreen* self)` (0x00232348): advance the loading
/// indicator, clamp its progress at 1.0, create the pre-start module (`+8`) and queue it when
/// the app has no next module, add the frame timer steps, and when the pad queue is loading
/// (`+0x2ee8 > 0`) ask the two loading helpers whether to mark the queued module ready
/// (`module + 4 = 1`).
pub fn pre_start_screen_update(c: &mut Cpu, this: u32) -> R<()> {
    with_stack(c, 0x30, |c, _| {
        let app = gp_ptr(c, GP_APP);
        let loader = rd32(c, app.wrapping_add(APP_LOAD_INDICATOR));
        call_full(c, LOAD_INDICATOR_ADVANCE, [sx(loader), 0, 0, 0, 0, 0, 0, 0])?;

        let app = gp_ptr(c, GP_APP);
        let loader = rd32(c, app.wrapping_add(APP_LOAD_INDICATOR));
        let step = gp_f(c, GP_LOADER_STEP);
        let cur = rd_f(c, loader.wrapping_add(LOADER_LEVEL));
        let sum = cur + step;
        let clamp = FpuF32::ONE.lt(sum);
        c.sw(loader.wrapping_add(LOADER_LEVEL), sum.0 as u64);
        if clamp {
            c.sw(loader.wrapping_add(LOADER_LEVEL), FpuF32::ONE.0 as u64);
        }

        // Spawn the pre-start module when the app has none, then load the timer (the old body
        // loads f1 after either path).
        let app = gp_ptr(c, GP_APP);
        if rd32(c, app.wrapping_add(APP_NEXT_MODULE)) == 0 {
            let module_full =
                call_full(c, MEM_ALLOC, [0xc, sx(0x0047_b8c8), 0x100, 0, 0, 0, 0, 0])?;
            let module = module_full as u32;
            let app = gp_ptr(c, GP_APP);
            c.sw(module.wrapping_add(PRESTART_MODULE_STATE), 0);
            c.sw(module, PRE_START_MODULE_VTABLE as u64);
            c.sw(module.wrapping_add(PRESTART_NEXT), 0);
            c.sw(this.wrapping_add(PRESTART_NEXT), module_full);
            call_full(
                c,
                APP_SET_NEXT_MODULE,
                [sx(app), module_full, 0, 0, 0, 0, 0, 0],
            )?;
        }

        let timer = rd_f(c, this.wrapping_add(PRESTART_TIMER));
        let step = gp_f(c, GP_TIMER_STEP);
        let pad = gp_ptr(c, GP_PAD_QUEUE);
        let timer = timer + step;
        c.sw(this.wrapping_add(PRESTART_TIMER), timer.0 as u64);
        let loading = c.lw(pad.wrapping_add(PAD_LOADING_COUNT)) as i64;
        if loading <= 0 {
            return Ok(());
        }

        let extra = gp_f(c, GP_TIMER_EXTRA);
        let timer = timer + extra;
        c.sw(this.wrapping_add(PRESTART_TIMER), timer.0 as u64);
        let r = call_full(c, FUNC_326CA0, [sx(pad), 0, 0, 0, 0, 0, 0, 0])?;
        if (r as i64) < 11 {
            return Ok(());
        }

        let pad = gp_ptr(c, GP_PAD_QUEUE);
        let res1 = call_full(c, FUNC_326CC8, [sx(pad), 0, 0, 0, 0, 0, 0, 0])?;
        let v1 = rd_f(c, (res1 as u32).wrapping_add(0x20));
        if v1.eq_s(FpuF32::ZERO) {
            return Ok(());
        }
        let pad = gp_ptr(c, GP_PAD_QUEUE);
        let res2 = call_full(c, FUNC_326CC8, [sx(pad), 0, 0, 0, 0, 0, 0, 0])?;
        let v2 = rd_f(c, (res2 as u32).wrapping_add(0x28));
        if v2.eq_s(FpuF32::ZERO) {
            return Ok(());
        }
        let next = rd32(c, this.wrapping_add(PRESTART_NEXT));
        c.sw(next.wrapping_add(PRESTART_MODULE_STATE), 1);
        Ok(())
    })
}

// --- PreStartScreen_Render (0x00232488). ------------------------------------------------------

/// `int PreStartScreen_Render(void)` (0x00232488).
pub fn pre_start_screen_render(c: &mut Cpu) -> R<u32> {
    fe_load_screen_render(c)
}

// --- PreStartScreen_TryExit (0x00232510). ------------------------------------------------------

/// `int PreStartScreen_TryExit(PreStartScreen* self)` (0x00232510): true once the timer at `+4`
/// reaches 0.75 s (`!(timer < 0.75f)`).
pub fn pre_start_screen_try_exit(c: &mut Cpu, this: u32) -> u32 {
    let timer = rd_f(c, this.wrapping_add(PRESTART_TIMER));
    let threshold = FpuF32::from_f32(0.75);
    if timer.lt(threshold) {
        0
    } else {
        1
    }
}

// --- InitLoadScreen_dtor (0x00232538). ---------------------------------------------------------

/// `InitLoadScreen` deleting destructor (vtable at `+0`, delete when bit 0 of `flags` is set).
pub fn init_load_screen_dtor(c: &mut Cpu, this_full: u64, flags_full: u64) -> R<()> {
    with_stack(c, 0x10, |c, _| {
        let this = this_full as u32;
        let flag = flags_full & 1;
        c.sw(this, INIT_LOAD_SCREEN_VTABLE as u64);
        if flag != 0 {
            call_full(c, OPERATOR_DELETE, [this_full, flag, 0, 0, 0, 0, 0, 0])?;
        }
        Ok(())
    })
}

// --- InitLoadScreen_Update (0x00232588). -------------------------------------------------------

/// `void InitLoadScreen_Update(InitLoadScreen* self)` (0x00232588): advance the loading
/// indicator, fade its progress down (done flag `+8` set) or up, and when the app has no next
/// module create the start screen (`StartScreen_ctor` with mode 2 or 0) and queue it.
pub fn init_load_screen_update(c: &mut Cpu, this: u32) -> R<()> {
    load_screen_update(
        c,
        this,
        INIT_DONE,
        (GP_INIT_FADE_OUT, GP_INIT_FADE_IN),
        |c| {
            let screen = call_full(c, MEM_ALLOC, [0x1c, sx(0x0047_b8d8), 0x100, 0, 0, 0, 0, 0])?;
            let mode = if rd32(c, this.wrapping_add(INIT_MODE)) != 0 {
                2u64
            } else {
                0u64
            };
            let created = call_full(c, START_SCREEN_CTOR, [screen, mode, 0, 0, 0, 0, 0, 0])?;
            let app = gp_ptr(c, GP_APP);
            call_full(c, APP_SET_NEXT_MODULE, [sx(app), created, 0, 0, 0, 0, 0, 0])?;
            Ok(())
        },
    )
}

// --- InitLoadScreen_Render (0x00232650). -------------------------------------------------------

/// `int InitLoadScreen_Render(void)` (0x00232650).
pub fn init_load_screen_render(c: &mut Cpu) -> R<u32> {
    fe_load_screen_render(c)
}

// --- InitLoadScreen_TryExit (0x002326d8). ------------------------------------------------------

/// `int InitLoadScreen_TryExit(InitLoadScreen* self)` (0x002326d8).
pub fn init_load_screen_try_exit(c: &mut Cpu, this: u32) -> u32 {
    load_screen_try_exit(c, this, INIT_DONE)
}

// --- cPreGameLoadScreen_ctor (0x00232720). -----------------------------------------------------

/// `cPreGameLoadScreen* cPreGameLoadScreen_ctor(cPreGameLoadScreen* self)` (0x00232720):
/// install v-table `0x47d8a8`, clear `+4`, return the whole incoming `self`.
pub fn c_pre_game_load_screen_ctor(c: &mut Cpu, this_full: u64) -> u64 {
    let this = this_full as u32;
    c.sw(this.wrapping_add(4), 0);
    c.sw(this, PRE_GAME_LOAD_SCREEN_VTABLE as u64);
    this_full
}

// --- cPreFELoadScreen_ctor (0x00232738). -------------------------------------------------------

/// `cPreFELoadScreen* cPreFELoadScreen_ctor(cPreFELoadScreen* self)` (0x00232738):
/// install v-table `0x47d860`, clear `+4`, return the whole incoming `self`.
pub fn c_pre_fe_load_screen_ctor(c: &mut Cpu, this_full: u64) -> u64 {
    let this = this_full as u32;
    c.sw(this.wrapping_add(4), 0);
    c.sw(this, PRE_FE_LOAD_SCREEN_VTABLE as u64);
    this_full
}

// --- cPreGameLoadScreen_dtor (0x00232750). -----------------------------------------------------

/// `cPreGameLoadScreen` deleting destructor (vtable at `+0`).
pub fn c_pre_game_load_screen_dtor(c: &mut Cpu, this_full: u64, flags_full: u64) -> R<()> {
    with_stack(c, 0x10, |c, _| {
        let this = this_full as u32;
        let flag = flags_full & 1;
        c.sw(this, INIT_LOAD_SCREEN_VTABLE as u64);
        if flag != 0 {
            call_full(c, OPERATOR_DELETE, [this_full, flag, 0, 0, 0, 0, 0, 0])?;
        }
        Ok(())
    })
}

// --- cPreFELoadScreen_dtor (0x00232780). -------------------------------------------------------

/// `cPreFELoadScreen` deleting destructor (vtable at `+0`).
pub fn c_pre_fe_load_screen_dtor(c: &mut Cpu, this_full: u64, flags_full: u64) -> R<()> {
    with_stack(c, 0x10, |c, _| {
        let this = this_full as u32;
        let flag = flags_full & 1;
        c.sw(this, INIT_LOAD_SCREEN_VTABLE as u64);
        if flag != 0 {
            call_full(c, OPERATOR_DELETE, [this_full, flag, 0, 0, 0, 0, 0, 0])?;
        }
        Ok(())
    })
}

// --- cPreGameLoadScreen_TryExit (0x002327b0). --------------------------------------------------

/// `int cPreGameLoadScreen_TryExit(cPreGameLoadScreen* self)` (0x002327b0).
pub fn cpre_game_load_screen_try_exit(c: &mut Cpu, this: u32) -> u32 {
    load_screen_try_exit(c, this, LOAD_SCREEN_DONE)
}

// --- cPreFELoadScreen_TryExit (0x002327e8). ----------------------------------------------------

/// `int cPreFELoadScreen_TryExit(cPreFELoadScreen* self)` (0x002327e8).
pub fn cpre_fe_load_screen_try_exit(c: &mut Cpu, this: u32) -> u32 {
    load_screen_try_exit(c, this, LOAD_SCREEN_DONE)
}

// --- cPreGameLoadScreen_Render (0x00232820). ---------------------------------------------------

/// `int cPreGameLoadScreen_Render(void)` (0x00232820).
pub fn c_pre_game_load_screen_render(c: &mut Cpu) -> R<u32> {
    fe_load_screen_render(c)
}

// --- cPreFELoadScreen_Render (0x002328a8). -----------------------------------------------------

/// `int cPreFELoadScreen_Render(void)` (0x002328a8).
pub fn c_pre_fe_load_screen_render(c: &mut Cpu) -> R<u32> {
    fe_load_screen_render(c)
}

// --- cPreGameLoadScreen_Update (0x00232930). ---------------------------------------------------

/// `void cPreGameLoadScreen_Update(cPreGameLoadScreen* self)` (0x00232930): advance the
/// loading indicator, fade in when `+4` is clear or out when set, and when the app has no next
/// module create the 0x18-byte pre-game module (`vtable 0x47d788`) and queue it.
pub fn c_pre_game_load_screen_update(c: &mut Cpu, this: u32) -> R<()> {
    load_screen_update(
        c,
        this,
        PRE_LOAD_FLAG,
        (GP_PREGAME_FADE_OUT, GP_PREGAME_FADE_IN),
        |c| {
            let module_full =
                call_full(c, MEM_ALLOC, [0x18, sx(0x0047_b8e8), 0x100, 0, 0, 0, 0, 0])?;
            let module = module_full as u32;
            call_full(c, APP_MODULE_CTOR, [module_full, 0, 0, 0, 0, 0, 0, 0])?;
            let app = gp_ptr(c, GP_APP);
            c.sw(module, PRE_GAME_MODULE_VTABLE as u64);
            c.sw(module.wrapping_add(0x0c), 0);
            c.sw(module.wrapping_add(0x10), 0);
            c.sw(module.wrapping_add(0x14), 0);
            call_full(
                c,
                APP_SET_NEXT_MODULE,
                [sx(app), module_full, 0, 0, 0, 0, 0, 0],
            )?;
            Ok(())
        },
    )
}

// --- cPreFELoadScreen_Update (0x00232a08). -----------------------------------------------------

/// `void cPreFELoadScreen_Update(cPreFELoadScreen* self)` (0x00232a08): twin of
/// `cPreGameLoadScreen_Update` with its own fade steps; creates the 0x1c-byte front-end module
/// (`vtable 0x47d740`) and queues it when the app has none.
pub fn c_pre_fe_load_screen_update(c: &mut Cpu, this: u32) -> R<()> {
    load_screen_update(
        c,
        this,
        PRE_LOAD_FLAG,
        (GP_PREFE_FADE_OUT, GP_PREFE_FADE_IN),
        |c| {
            let module_full =
                call_full(c, MEM_ALLOC, [0x1c, sx(0x004a_2ab8), 0x100, 0, 0, 0, 0, 0])?;
            let module = module_full as u32;
            call_full(c, APP_MODULE_CTOR, [module_full, 0, 0, 0, 0, 0, 0, 0])?;
            let app = gp_ptr(c, GP_APP);
            c.sw(module, PRE_FE_MODULE_VTABLE as u64);
            c.sw(module.wrapping_add(0x0c), 0);
            c.sw(module.wrapping_add(0x10), 0);
            c.sw(module.wrapping_add(0x14), 0);
            call_full(
                c,
                APP_SET_NEXT_MODULE,
                [sx(app), module_full, 0, 0, 0, 0, 0, 0],
            )?;
            Ok(())
        },
    )
}

// --- StartScreen_Load (0x00232b28). ------------------------------------------------------------

/// `void StartScreen_Load(StartScreen* self)` (0x00232b28): tell the graphics manager to load
/// (`v44(0x100)`), allocate the UI engine (`+0xc`), load `data/ui/gl`-style package `0x47b9e0`,
/// hand it fonts/locale, give it a 0x1c-byte input node, and push the first UI state by `+0x18`:
/// 0 the 0x248-byte memory-card state through `0x186a08`, 2 a 0x48-byte plain `UIState` with
/// v-table `0x47ca18`, anything else none.
pub fn start_screen_load(c: &mut Cpu, this: u32) -> R<()> {
    with_stack(c, 0x30, |c, _| {
        let gfx = gp_ptr(c, GP_GRAPHICS_MAN);
        let (load_this, load) = vslot(c, gfx, GFX_VTABLE, VT_LOAD_SCREEN);
        call_full(c, load, [load_this, 0x100, 0, 0, 0, 0, 0, 0])?;

        let alloc = call_full(c, MEM_ALLOC, [0x70, sx(0x0047_b698), 0x100, 0, 0, 0, 0, 0])?;
        let ui_full = call_full(c, UI_ENGINE_CTOR, [alloc, 0, 0, 0, 0, 0, 0, 0])?;
        c.sw(this.wrapping_add(START_ENGINE), ui_full);
        call_full(
            c,
            UI_ENGINE_LOAD_FILE,
            [ui_full, sx(0x0047_b9e0), 0, 0, 0, 0, 0, 0],
        )?;

        let app = gp_ptr(c, GP_APP);
        let ui = rd32(c, this.wrapping_add(START_ENGINE));
        let locale = rd32(c, app.wrapping_add(APP_LOCALE));
        c.sw(ui.wrapping_add(UI_LOCALE), locale as u64);

        let node_full = call_full(c, MEM_ALLOC, [0x1c, sx(0x0047_b9f0), 0x100, 0, 0, 0, 0, 0])?;
        let node = node_full as u32;
        let ui = rd32(c, this.wrapping_add(START_ENGINE));
        c.sb(node.wrapping_add(UI_NODE_BYTE), 0);
        c.sw(
            node.wrapping_add(UI_NODE_VTABLE),
            START_UI_NODE_VTABLE as u64,
        );
        c.sw(node.wrapping_add(UI_NODE_F18), 0);
        c.sw(node.wrapping_add(UI_NODE_F0C), 0);
        c.sw(node.wrapping_add(UI_NODE_F10), 0);
        c.sw(node.wrapping_add(UI_NODE_F14), 0);
        c.sw(ui.wrapping_add(UI_NODE), node_full);

        let app = gp_ptr(c, GP_APP);
        let ui = rd32(c, this.wrapping_add(START_ENGINE));
        let fonts = rd32(c, app.wrapping_add(APP_FONTS));
        c.sw(ui.wrapping_add(UI_FONTS), fonts as u64);

        let mode = rd32(c, this.wrapping_add(START_MODE));
        if mode == 0 {
            let state_full = call_full(c, MEM_ALLOC, [0x248, sx(0x0047_b978), 0, 0, 0, 0, 0, 0])?;
            let ui = rd32(c, this.wrapping_add(START_ENGINE));
            let item_full = call_full(c, FUNC_00186A08, [state_full, sx(ui), 0, 0, 0, 0, 0, 0])?;
            let ui = rd32(c, this.wrapping_add(START_ENGINE));
            call_full(
                c,
                UI_STATE_MGR_PUSH,
                [
                    sx(ui.wrapping_add(UI_STATE_STACK)),
                    item_full,
                    0,
                    0,
                    0,
                    0,
                    0,
                    0,
                ],
            )?;
        } else if mode == 2 {
            let state_full = call_full(c, MEM_ALLOC, [0x48, sx(0x0047_ba00), 0, 0, 0, 0, 0, 0])?;
            let ui = rd32(c, this.wrapping_add(START_ENGINE));
            call_full(c, UI_STATE_CTOR, [state_full, sx(ui), 0, 0, 0, 0, 0, 0])?;
            let ui = rd32(c, this.wrapping_add(START_ENGINE));
            let state = state_full as u32;
            c.sw(
                state.wrapping_add(UI_STATE_VTABLE),
                START_UI_STATE_VTABLE as u64,
            );
            call_full(
                c,
                UI_STATE_MGR_PUSH,
                [
                    sx(ui.wrapping_add(UI_STATE_STACK)),
                    state_full,
                    0,
                    0,
                    0,
                    0,
                    0,
                    0,
                ],
            )?;
        }
        Ok(())
    })
}

// --- StartScreen_Enter (0x00232c98). -----------------------------------------------------------

/// `void StartScreen_Enter(StartScreen* self)` (0x00232c98): start the world (`0x369ff8`),
/// clear the screen frame counter and the three exit flags, then send a zero vector through the
/// graphics manager's `v15` slot.
pub fn start_screen_enter(c: &mut Cpu, this: u32) -> R<()> {
    with_stack(c, 0x30, |c, base| {
        let gfx = gp_ptr(c, GP_GRAPHICS_MAN);
        call_full(c, FUNC_369FF8, [sx(gfx), 0, 0, 0, 0, 0, 0, 0])?;
        c.sw(this.wrapping_add(START_FRAMES), 0);
        c.sw(gp_at(c, GP_EXIT_FLAG_4324), 0);
        c.sw(gp_at(c, GP_EXIT_FLAG_45D8), 0);
        c.sw(gp_at(c, GP_EXIT_FLAG_43C8), 0);
        let gfx = gp_ptr(c, GP_GRAPHICS_MAN);
        let (send_this, send) = vslot(c, gfx, GFX_VTABLE, VT_VEC_SEND);
        c.sw(base, 0);
        c.sw(base.wrapping_add(4), 0);
        c.sw(base.wrapping_add(8), 0);
        call_full(c, send, [send_this, sx(base), 0, 0, 0, 0, 0, 0])?;
        Ok(())
    })
}

// --- StartScreen_TryExit (0x00232cf8). ---------------------------------------------------------

/// `int StartScreen_TryExit(StartScreen* self)` (0x00232cf8): forward to `AppModule_TryExit`
/// (`0x231cf0`) and return its whole 64-bit result.
pub fn start_screen_try_exit(c: &mut Cpu, this_full: u64) -> R<u64> {
    with_stack(c, 0x10, |c, _| {
        call_full(c, APP_MODULE_TRY_EXIT, [this_full, 0, 0, 0, 0, 0, 0, 0])
    })
}

// --- StartScreen_Update (0x00232d18). ----------------------------------------------------------

/// `void StartScreen_Update(StartScreen* self)` (0x00232d18): run the app module update, update
/// the screen's UI engine (`+0xc` if set) and increment the frame counter at `+0x14`.
pub fn start_screen_update(c: &mut Cpu, this_full: u64) -> R<()> {
    with_stack(c, 0x20, |c, _| {
        let this = this_full as u32;
        call_full(c, APP_MODULE_UPDATE, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
        let engine = rd32(c, this.wrapping_add(START_ENGINE));
        call_full(c, UI_ENGINE_UPDATE, [sx(engine), 0, 0, 0, 0, 0, 0, 0])?;
        let frames = rd32(c, this.wrapping_add(START_FRAMES)).wrapping_add(1);
        c.sw(this.wrapping_add(START_FRAMES), frames as u64);
        Ok(())
    })
}

// --- StartScreen_Unload (0x00232d50). ----------------------------------------------------------

/// `void StartScreen_Unload(StartScreen* self)` (0x00232d50): call the graphics manager's
/// `v19`, release the screen's UI engine (`+0xc`) with flag 3 when present and clear it, then
/// tear down the world (`0x36a020`).
pub fn start_screen_unload(c: &mut Cpu, this: u32) -> R<()> {
    with_stack(c, 0x20, |c, _| {
        let gfx = gp_ptr(c, GP_GRAPHICS_MAN);
        let (v19_this, v19) = vslot(c, gfx, GFX_VTABLE, VT_FRAME_END);
        call_full(c, v19, [v19_this, 0, 0, 0, 0, 0, 0, 0])?;
        let engine = rd32(c, this.wrapping_add(START_ENGINE));
        if engine != 0 {
            call_full(c, UI_ENGINE_RELEASE, [sx(engine), 3, 0, 0, 0, 0, 0, 0])?;
        }
        c.sw(this.wrapping_add(START_ENGINE), 0);
        let gfx = gp_ptr(c, GP_GRAPHICS_MAN);
        call_full(c, FUNC_36A020, [sx(gfx), 0, 0, 0, 0, 0, 0, 0])?;
        Ok(())
    })
}

// --- StartScreen_Render (0x00232da8). ----------------------------------------------------------

/// `int StartScreen_Render(StartScreen* self)` (0x00232da8): when the graphics manager is
/// active, run `AppModule_RenderFade(self)` and hide the UI engine (`+0xc`) when it returns 0,
/// finish the frame, and return 1; otherwise return 0.
pub fn start_screen_render(c: &mut Cpu, this_full: u64) -> R<u32> {
    let this = this_full as u32;
    with_stack(c, 0x20, |c, _| {
        let gfx = gp_ptr(c, GP_GRAPHICS_MAN);
        let (active_this, active) = vslot(c, gfx, GFX_VTABLE, VT_ACTIVE);
        let is_active = call_full(c, active, [active_this, 0, 0, 0, 0, 0, 0, 0])?;
        if is_active == 0 {
            return Ok(0);
        }
        let fade = call_full(c, APP_MODULE_RENDER_FADE, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
        if fade == 0 {
            let engine = rd32(c, this.wrapping_add(START_ENGINE));
            call_full(c, UI_ENGINE_HIDE, [sx(engine), 0, 0, 0, 0, 0, 0, 0])?;
        }
        let gfx = gp_ptr(c, GP_GRAPHICS_MAN);
        let (end_this, end) = vslot(c, gfx, GFX_VTABLE, VT_FRAME_BEGIN);
        call_full(c, end, [end_this, 0, 0, 0, 0, 0, 0, 0])?;
        Ok(1)
    })
}

// --- cGameLoadScreen_Enter (0x00233260). ------------------------------------------------------

/// `void cGameLoadScreen_Enter(void)` (0x00233260): start the load through the graphics
/// manager and app module, clear the `gp + 0x1234` flag, send a zero vector through the
/// graphics manager's `v15` slot, then start the loading-screen audio loop (`0x28f768` with
/// the interface returned by `0x28b180`).
pub fn c_game_load_screen_enter(c: &mut Cpu) -> R<()> {
    with_stack(c, 0x20, |c, base| {
        let gfx = gp_ptr(c, GP_GRAPHICS_MAN);
        call_full(c, FUNC_369FF8, [sx(gfx), 0, 0, 0, 0, 0, 0, 0])?;
        let app = gp_ptr(c, GP_APP);
        call_full(c, SSX_APP_START_GAME_LOAD, [sx(app), 0, 0, 0, 0, 0, 0, 0])?;
        c.sw(gp_at(c, GP_EXIT_FLAG_4324), 0);
        let gfx = gp_ptr(c, GP_GRAPHICS_MAN);
        let (send_this, send) = vslot(c, gfx, GFX_VTABLE, VT_VEC_SEND);
        c.sw(base, 0);
        c.sw(base.wrapping_add(4), 0);
        c.sw(base.wrapping_add(8), 0);
        call_full(c, send, [send_this, sx(base), 0, 0, 0, 0, 0, 0])?;
        let audio = call_full(c, AUDIO_GET, [0; 8])?;
        call_full(c, AUDIO_FUNC_28F768, [audio, 0, 0, 0, 0, 0, 0, 0])?;
        Ok(())
    })
}

// --- cGameLoadScreen_Unload (0x002332e8). -----------------------------------------------------

/// `void cGameLoadScreen_Unload(cGameLoadScreen* self)` (0x002332e8): call the graphics
/// manager's `v19`, release the UI engine (`+0xc`) with flag 3 when present, release each of the
/// two sub-objects at `+0x10`/`+0x14` through the graphics manager's `v50` when present, tear
/// down the world (`0x36a020`), then stop the loading-screen audio loop at volume `f12 = 1.0f`.
pub fn c_game_load_screen_unload(c: &mut Cpu, this: u32) -> R<()> {
    with_stack(c, 0x30, |c, _| {
        let gfx = gp_ptr(c, GP_GRAPHICS_MAN);
        let (v19_this, v19) = vslot(c, gfx, GFX_VTABLE, VT_FRAME_END);
        call_full(c, v19, [v19_this, 0, 0, 0, 0, 0, 0, 0])?;
        let engine = rd32(c, this.wrapping_add(SCREEN_UI));
        if engine != 0 {
            call_full(c, UI_ENGINE_RELEASE, [sx(engine), 3, 0, 0, 0, 0, 0, 0])?;
        }
        let mut slot = this.wrapping_add(SCREEN_SUB_0);
        let mut remaining: u32 = (SCREEN_SUB_1 - SCREEN_SUB_0) / 4;
        loop {
            let obj = rd32(c, slot);
            let gfx = gp_ptr(c, GP_GRAPHICS_MAN);
            if obj != 0 {
                let (v50_this, v50) = vslot(c, gfx, GFX_VTABLE, VT_UNLOAD_OBJECT);
                call_full(c, v50, [v50_this, sx(obj), 0, 0, 0, 0, 0, 0])?;
            }
            remaining = remaining.wrapping_sub(1);
            let more = (sx(remaining) as i64) >= 0;
            slot = slot.wrapping_add(4);
            if !more {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, 0x0023_3330);
            }
        }
        let gfx = gp_ptr(c, GP_GRAPHICS_MAN);
        call_full(c, FUNC_36A020, [sx(gfx), 0, 0, 0, 0, 0, 0, 0])?;
        let audio = call_full(c, AUDIO_GET, [0; 8])?;
        c.f[12] = FpuF32::ONE.0;
        call_full(c, AUDIO_FUNC_28FA98, [audio, 0, 0, 0, 0, 0, 0, 0])?;
        Ok(())
    })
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
        c.g[V0][0] = sx(v);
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

fn a_pre_start_screen_update(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = pre_start_screen_update(c, arg64(c, 0) as u32);
    done_void(c, ra, r);
}

fn a_pre_start_screen_render(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = pre_start_screen_render(c);
    done_u32(c, ra, r);
}

fn a_pre_start_screen_try_exit(c: &mut Cpu) {
    let v = pre_start_screen_try_exit(c, arg64(c, 0) as u32);
    set_ret(c, v);
    ret(c);
}

fn a_init_load_screen_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = init_load_screen_dtor(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_init_load_screen_update(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = init_load_screen_update(c, arg64(c, 0) as u32);
    done_void(c, ra, r);
}

fn a_init_load_screen_render(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = init_load_screen_render(c);
    done_u32(c, ra, r);
}

fn a_init_load_screen_try_exit(c: &mut Cpu) {
    let v = init_load_screen_try_exit(c, arg64(c, 0) as u32);
    set_ret(c, v);
    ret(c);
}

fn a_c_pre_game_load_screen_ctor(c: &mut Cpu) {
    let v = c_pre_game_load_screen_ctor(c, arg64(c, 0));
    c.g[V0][0] = v;
    ret(c);
}

fn a_c_pre_fe_load_screen_ctor(c: &mut Cpu) {
    let v = c_pre_fe_load_screen_ctor(c, arg64(c, 0));
    c.g[V0][0] = v;
    ret(c);
}

fn a_c_pre_game_load_screen_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_pre_game_load_screen_dtor(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_c_pre_fe_load_screen_dtor(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_pre_fe_load_screen_dtor(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_cpre_game_load_screen_try_exit(c: &mut Cpu) {
    let v = cpre_game_load_screen_try_exit(c, arg64(c, 0) as u32);
    set_ret(c, v);
    ret(c);
}

fn a_cpre_fe_load_screen_try_exit(c: &mut Cpu) {
    let v = cpre_fe_load_screen_try_exit(c, arg64(c, 0) as u32);
    set_ret(c, v);
    ret(c);
}

fn a_c_pre_game_load_screen_render(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_pre_game_load_screen_render(c);
    done_u32(c, ra, r);
}

fn a_c_pre_fe_load_screen_render(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_pre_fe_load_screen_render(c);
    done_u32(c, ra, r);
}

fn a_c_pre_game_load_screen_update(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_pre_game_load_screen_update(c, arg64(c, 0) as u32);
    done_void(c, ra, r);
}

fn a_c_pre_fe_load_screen_update(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_pre_fe_load_screen_update(c, arg64(c, 0) as u32);
    done_void(c, ra, r);
}

fn a_start_screen_load(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = start_screen_load(c, arg64(c, 0) as u32);
    done_void(c, ra, r);
}

fn a_start_screen_enter(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = start_screen_enter(c, arg64(c, 0) as u32);
    done_void(c, ra, r);
}

fn a_start_screen_try_exit(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = start_screen_try_exit(c, arg64(c, 0));
    done_u64(c, ra, r);
}

fn a_start_screen_update(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = start_screen_update(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_start_screen_unload(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = start_screen_unload(c, arg64(c, 0) as u32);
    done_void(c, ra, r);
}

fn a_start_screen_render(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = start_screen_render(c, arg64(c, 0));
    done_u32(c, ra, r);
}

fn a_c_game_load_screen_enter(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_game_load_screen_enter(c);
    done_void(c, ra, r);
}

fn a_c_game_load_screen_unload(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_game_load_screen_unload(c, arg64(c, 0) as u32);
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0023_2348,
        a_pre_start_screen_update,
        "PreStartScreen_Update",
    ),
    (
        0x0023_2488,
        a_pre_start_screen_render,
        "PreStartScreen_Render",
    ),
    (
        0x0023_2510,
        a_pre_start_screen_try_exit,
        "PreStartScreen_TryExit",
    ),
    (0x0023_2538, a_init_load_screen_dtor, "InitLoadScreen_dtor"),
    (
        0x0023_2588,
        a_init_load_screen_update,
        "InitLoadScreen_Update",
    ),
    (
        0x0023_2650,
        a_init_load_screen_render,
        "InitLoadScreen_Render",
    ),
    (
        0x0023_26d8,
        a_init_load_screen_try_exit,
        "InitLoadScreen_TryExit",
    ),
    (
        0x0023_2720,
        a_c_pre_game_load_screen_ctor,
        "cPreGameLoadScreen_ctor",
    ),
    (
        0x0023_2738,
        a_c_pre_fe_load_screen_ctor,
        "cPreFELoadScreen_ctor",
    ),
    (
        0x0023_2750,
        a_c_pre_game_load_screen_dtor,
        "cPreGameLoadScreen_dtor",
    ),
    (
        0x0023_2780,
        a_c_pre_fe_load_screen_dtor,
        "cPreFELoadScreen_dtor",
    ),
    (
        0x0023_27b0,
        a_cpre_game_load_screen_try_exit,
        "cPreGameLoadScreen_TryExit",
    ),
    (
        0x0023_27e8,
        a_cpre_fe_load_screen_try_exit,
        "cPreFELoadScreen_TryExit",
    ),
    (
        0x0023_2820,
        a_c_pre_game_load_screen_render,
        "cPreGameLoadScreen_Render",
    ),
    (
        0x0023_28a8,
        a_c_pre_fe_load_screen_render,
        "cPreFELoadScreen_Render",
    ),
    (
        0x0023_2930,
        a_c_pre_game_load_screen_update,
        "cPreGameLoadScreen_Update",
    ),
    (
        0x0023_2a08,
        a_c_pre_fe_load_screen_update,
        "cPreFELoadScreen_Update",
    ),
    (0x0023_2b28, a_start_screen_load, "StartScreen_Load"),
    (0x0023_2c98, a_start_screen_enter, "StartScreen_Enter"),
    (0x0023_2cf8, a_start_screen_try_exit, "StartScreen_TryExit"),
    (0x0023_2d18, a_start_screen_update, "StartScreen_Update"),
    (0x0023_2d50, a_start_screen_unload, "StartScreen_Unload"),
    (0x0023_2da8, a_start_screen_render, "StartScreen_Render"),
    (
        0x0023_3260,
        a_c_game_load_screen_enter,
        "cGameLoadScreen_Enter",
    ),
    (
        0x0023_32e8,
        a_c_game_load_screen_unload,
        "cGameLoadScreen_Unload",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{Rng, DATA, GAME_GP};
    use crate::ssx3_ee;

    /// This module's gate word and magic (`target/gate/native/n24/gates.tsv`).
    const GATE: u32 = DATA + 0x3580;
    const MAGIC: u32 = 0x5e24_0029;

    /// This module's private fixture range: DATA + 0x110_0000 .. DATA + 0x114_0000.
    const F: u32 = DATA + 0x110_0000;
    const RESULT: u32 = F;
    const C_ALLOC: u32 = F + 0x0100;
    const C_START_CTOR: u32 = F + 0x0200;
    const C_TRY_EXIT: u32 = F + 0x0300;
    const C_RENDER_FADE: u32 = F + 0x0400;
    const C_UI_CTOR: u32 = F + 0x0500;
    const C_ITEM: u32 = F + 0x0600;
    const C_AUDIO: u32 = F + 0x0700;
    const C_326CA0: u32 = F + 0x0800;
    const C_326CC8: u32 = F + 0x0900;
    const VANS: u32 = F + 0x1000;

    const APP: u32 = F + 0x2000;
    const GFX: u32 = F + 0x2400;
    const PAD: u32 = F + 0x2800;
    const LOADER: u32 = F + 0x2c00;
    const SELF: u32 = F + 0x3000;
    const VT: u32 = F + 0x3400;
    const OBJA: u32 = F + 0x8000;
    const OBJB: u32 = F + 0x8400;
    const ALLOC_A: u32 = F + 0x10000;
    const ALLOC_B: u32 = F + 0x11000;
    const ALLOC_C: u32 = F + 0x12000;
    const ALLOC_D: u32 = F + 0x13000;

    fn put16(c: &mut Cpu, a: u32, v: u16) {
        c.bus.write16(a, v);
    }

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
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

    fn ptr_hi(ptr: u32, high: u64) -> u64 {
        (high & 0xffff_ffff_0000_0000) | ptr as u64
    }

    /// Give a synthetic v-table slot `slot` a signed `delta` and the synthetic function target
    /// `fakes::FAKE + 0x10 * id`.
    fn vslot(c: &mut Cpu, vt: u32, slot: u32, delta: i16, id: u32) {
        put16(c, vt + slot, delta as u16);
        put32(c, vt + slot + 4, fakes::FAKE + 0x10 * id);
    }

    fn vans(c: &mut Cpu, id: u32, value: u64) {
        put64(c, VANS + 8 * id, value);
    }

    /// Reset a scripted fake's call counter and install up to 16 whole-word answers.
    fn script(c: &mut Cpu, cell: u32, answers: &[u64]) {
        put32(c, cell, 0);
        for i in 0..16u32 {
            put64(c, cell + 8 + 8 * i, 0);
        }
        for (i, v) in answers.iter().enumerate() {
            put64(c, cell + 8 + 8 * i as u32, *v);
        }
    }

    /// The synthetic virtual-call miss hook: log the call, then answer from the fixture's VANS
    /// table keyed by `(target - FAKE) / 0x10`.
    fn fixture_miss(c: &mut Cpu, target: u32) {
        let ra = c.g[RA][0] as u32;
        fakes::fake(c, target, ra);
        if (fakes::FAKE..fakes::FAKE + 0x200).contains(&target) {
            let id = (target - fakes::FAKE) / 0x10;
            let v = c.bus.read64(VANS + 8 * id);
            c.g[V0][0] = v;
        }
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[GP][0] = GAME_GP as u64;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        put64(c, RESULT, 0);
        put32(c, GATE, MAGIC);
        for i in 0..32u32 {
            put64(c, VANS + 8 * i, 0);
        }
        c.hooks.miss = fixture_miss;
        r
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

    macro_rules! scripted_fake {
        ($fake:ident, $target:expr, $shard:ident, $generated:ident, $cell:expr) => {
            fn $fake(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c, prev_cell($fake), ssx3_ee::$shard::$generated);
                }
                let ra = c.g[RA][0] as u32;
                fakes::fake(c, $target, ra);
                let n = c.bus.read32($cell);
                let v = c.bus.read64($cell + 8 + 8 * n);
                c.bus.write32($cell, n.wrapping_add(1));
                c.g[V0][0] = v;
            }
        };
    }

    gated_fake!(fake_loader_advance, 0x0023_1f80, s06, f_00231f80__generated);
    gated_fake!(fake_loader_render, 0x0023_1fc0, s06, f_00231fc0__generated);
    gated_fake!(fake_app_ctor, 0x0023_1cd0, s06, f_00231cd0__generated);
    gated_fake!(fake_app_update, 0x0023_1cb0, s06, f_00231cb0__generated);
    scripted_fake!(
        fake_app_try_exit,
        0x0023_1cf0,
        s06,
        f_00231cf0__generated,
        C_TRY_EXIT
    );
    scripted_fake!(
        fake_render_fade,
        0x0023_1d60,
        s06,
        f_00231d60__generated,
        C_RENDER_FADE
    );
    scripted_fake!(
        fake_start_ctor,
        0x0023_2ae0,
        s06,
        f_00232ae0__generated,
        C_START_CTOR
    );
    scripted_fake!(
        fake_00186a08,
        0x0018_6a08,
        s02,
        f_00186a08__generated,
        C_ITEM
    );
    gated_fake!(
        fake_start_game_load,
        0x0022_81d8,
        s05,
        f_002281d8__generated
    );
    scripted_fake!(
        fake_audio_get,
        0x0028_b180,
        s07,
        f_0028b180__generated,
        C_AUDIO
    );
    gated_fake!(fake_audio_28f768, 0x0028_f768, s07, f_0028f768__generated);
    gated_fake!(fake_audio_28fa98, 0x0028_fa98, s07, f_0028fa98__generated);
    scripted_fake!(
        fake_mem_alloc,
        0x0031_7d70,
        s10,
        f_00317d70__generated,
        C_ALLOC
    );
    gated_fake!(fake_set_next, 0x0031_6ef8, s10, f_00316ef8__generated);
    gated_fake!(fake_delete, 0x0031_7e50, s10, f_00317e50__generated);
    scripted_fake!(
        fake_326ca0,
        0x0032_6ca0,
        s10,
        f_00326ca0__generated,
        C_326CA0
    );
    scripted_fake!(
        fake_326cc8,
        0x0032_6cc8,
        s10,
        f_00326cc8__generated,
        C_326CC8
    );
    gated_fake!(fake_369ff8, 0x0036_9ff8, s12, f_00369ff8__generated);
    gated_fake!(fake_36a020, 0x0036_a020, s12, f_0036a020__generated);
    scripted_fake!(
        fake_ui_ctor,
        0x0039_7b08,
        s13,
        f_00397b08__generated,
        C_UI_CTOR
    );
    gated_fake!(fake_ui_release, 0x0039_7b70, s13, f_00397b70__generated);
    gated_fake!(fake_ui_load_file, 0x0039_7c40, s13, f_00397c40__generated);
    gated_fake!(fake_ui_hide, 0x0039_7df8, s13, f_00397df8__generated);
    gated_fake!(fake_ui_update, 0x0039_8038, s13, f_00398038__generated);
    gated_fake!(fake_ui_state_ctor, 0x0039_e2a0, s13, f_0039e2a0__generated);
    gated_fake!(fake_ui_push, 0x0039_f400, s13, f_0039f400__generated);

    fn arm() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            use std::ptr::addr_of_mut;
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_00231F80),
                fake_loader_advance,
                prev_cell(fake_loader_advance),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_00231FC0),
                fake_loader_render,
                prev_cell(fake_loader_render),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_00231CD0),
                fake_app_ctor,
                prev_cell(fake_app_ctor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_00231CB0),
                fake_app_update,
                prev_cell(fake_app_update),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_00231CF0),
                fake_app_try_exit,
                prev_cell(fake_app_try_exit),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_00231D60),
                fake_render_fade,
                prev_cell(fake_render_fade),
            );
            hook(
                addr_of_mut!(ssx3_ee::s06::OVERRIDE_00232AE0),
                fake_start_ctor,
                prev_cell(fake_start_ctor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s02::OVERRIDE_00186A08),
                fake_00186a08,
                prev_cell(fake_00186a08),
            );
            hook(
                addr_of_mut!(ssx3_ee::s05::OVERRIDE_002281D8),
                fake_start_game_load,
                prev_cell(fake_start_game_load),
            );
            hook(
                addr_of_mut!(ssx3_ee::s07::OVERRIDE_0028B180),
                fake_audio_get,
                prev_cell(fake_audio_get),
            );
            hook(
                addr_of_mut!(ssx3_ee::s07::OVERRIDE_0028F768),
                fake_audio_28f768,
                prev_cell(fake_audio_28f768),
            );
            hook(
                addr_of_mut!(ssx3_ee::s07::OVERRIDE_0028FA98),
                fake_audio_28fa98,
                prev_cell(fake_audio_28fa98),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317D70),
                fake_mem_alloc,
                prev_cell(fake_mem_alloc),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00316EF8),
                fake_set_next,
                prev_cell(fake_set_next),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00317E50),
                fake_delete,
                prev_cell(fake_delete),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00326CA0),
                fake_326ca0,
                prev_cell(fake_326ca0),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_00326CC8),
                fake_326cc8,
                prev_cell(fake_326cc8),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_00369FF8),
                fake_369ff8,
                prev_cell(fake_369ff8),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_0036A020),
                fake_36a020,
                prev_cell(fake_36a020),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_00397B08),
                fake_ui_ctor,
                prev_cell(fake_ui_ctor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_00397B70),
                fake_ui_release,
                prev_cell(fake_ui_release),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_00397C40),
                fake_ui_load_file,
                prev_cell(fake_ui_load_file),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_00397DF8),
                fake_ui_hide,
                prev_cell(fake_ui_hide),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_00398038),
                fake_ui_update,
                prev_cell(fake_ui_update),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_0039E2A0),
                fake_ui_state_ctor,
                prev_cell(fake_ui_state_ctor),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_0039F400),
                fake_ui_push,
                prev_cell(fake_ui_push),
            );
        });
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

    macro_rules! pair_u64 {
        ($old:ident, $new:ident, $oldf:expr, $adm:ident) => {
            fn $old(c: &mut Cpu) {
                ($oldf)(c);
                let v = c.g[V0][0];
                put64(c, RESULT, v);
            }
            fn $new(c: &mut Cpu) {
                $adm(c);
                let v = c.g[V0][0];
                put64(c, RESULT, v);
            }
        };
    }

    /// Common app/graphics/loader/pad fixture; `step` seeds the six fade/loader step globals.
    fn base_fixture(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let mut r = prepare(c, seed, entry);
        put32(c, GAME_GP.wrapping_sub(0x848), APP);
        put32(c, GAME_GP.wrapping_sub(0x854), GFX);
        put32(c, GAME_GP.wrapping_sub(0x850), PAD);
        put32(c, GFX + GFX_VTABLE, VT);
        put32(c, APP + APP_LOAD_INDICATOR, LOADER);
        put32(c, APP + APP_FONTS, r.next_u32());
        put32(c, APP + APP_LOCALE, r.next_u32());
        put32(
            c,
            LOADER + LOADER_LEVEL,
            [0x3f00_0000, 0x3f76_0000, 0, 0x3f80_0000][(seed as usize / 3) % 4],
        );
        put32(c, APP + APP_NEXT_MODULE, 1);
        put32(c, PAD + PAD_LOADING_COUNT, 0);
        for off in [
            -0x5198, -0x5194, -0x5190, -0x518c, -0x5188, -0x5184, -0x5180, -0x517c, -0x5178,
        ] {
            put32(c, GAME_GP.wrapping_add(off as u32), 0x3daa_aaab);
        }
        r
    }

    // --- PreStartScreen_Update. ----------------------------------------------------------------
    // Branches: loader progress below/above 1.0 clamp; app next module none/present;
    // pad loading count <= 0 / > 0; 326ca0 answer < 11 / >= 11 (including a negative 64-bit
    // answer); first and second 326cc8 result fields zero/nonzero; module ready flag written.
    // Event/unwind paths not reached.

    pair_void!(
        old_pre_start_screen_update,
        new_pre_start_screen_update,
        ssx3_ee::s06::f_00232348__generated,
        a_pre_start_screen_update
    );

    #[test]
    fn pre_start_screen_update_boundary() {
        arm();
        fakes::boundary(
            old_pre_start_screen_update,
            new_pre_start_screen_update,
            64,
            &|c, seed| {
                let mut r = base_fixture(c, seed, 0x0023_2348);
                put32(c, SELF, r.next_u32());
                put32(
                    c,
                    SELF + PRESTART_TIMER,
                    [0u32, 0x3f00_0000, 0x3f7f_0000, 0x3f80_0000][(seed as usize / 5) % 4],
                );
                put32(c, SELF + PRESTART_NEXT, OBJA);
                put32(c, OBJA + PRESTART_MODULE_STATE, 0);
                put32(
                    c,
                    GAME_GP.wrapping_sub(0x5198),
                    [0x3daa_aaab, 0x3f80_0000, 0xbf80_0000][(seed % 3) as usize],
                );
                put32(c, GAME_GP.wrapping_sub(0x5194), 0x3d2a_aaab);
                put32(c, GAME_GP.wrapping_sub(0x5190), 0x3e19_999a);
                put32(c, APP + APP_NEXT_MODULE, if seed % 4 == 0 { 0 } else { 1 });
                put32(
                    c,
                    PAD + PAD_LOADING_COUNT,
                    [0u32, 0xffff_ffff, 1, 5][(seed as usize / 7) % 4],
                );
                let count_answer: u64 = match (seed / 11) % 5 {
                    0 => 0,
                    1 => 10,
                    2 => 11,
                    3 => 12,
                    _ => 0xffff_ffff_0000_0005,
                };
                script(c, C_326CA0, &[count_answer]);
                let zero = OBJA;
                put32(c, zero + 0x20, 0);
                put32(c, zero + 0x28, 0);
                let nonzero = OBJB;
                put32(c, nonzero + 0x20, 0x3f80_0000);
                put32(c, nonzero + 0x28, 0x3f80_0000);
                let first = if (seed / 3) % 2 == 0 { zero } else { nonzero };
                let second = if (seed / 4) % 2 == 0 { zero } else { nonzero };
                script(c, C_326CC8, &[first as u64, second as u64]);
                script(c, C_ALLOC, &[ptr_hi(OBJA, high_bits(&mut r, seed))]);
                c.g[A0][0] = ptr_hi(SELF, high_bits(&mut r, seed));
            },
        );
    }

    // --- PreStartScreen_Render. ----------------------------------------------------------------
    // Branches: active query zero vs nonzero; v-table slots 0x88, 0x78 (with zero vector on the
    // stack), and 0xa0. Event/unwind paths not reached.

    pair_u64!(
        old_pre_start_screen_render,
        new_pre_start_screen_render,
        ssx3_ee::s06::f_00232488__generated,
        a_pre_start_screen_render
    );

    #[test]
    fn pre_start_screen_render_boundary() {
        arm();
        fakes::boundary(
            old_pre_start_screen_render,
            new_pre_start_screen_render,
            32,
            &|c, seed| {
                let mut r = base_fixture(c, seed, 0x0023_2488);
                put32(c, GFX + GFX_VTABLE, VT);
                let delta = (r.next_u32() % 0x40) as i16 - 0x20;
                vslot(c, VT, VT_ACTIVE, delta, 0);
                let delta = (r.next_u32() % 0x40) as i16 - 0x20;
                vslot(c, VT, VT_VEC_SEND, delta, 1);
                let delta = (r.next_u32() % 0x40) as i16 - 0x20;
                vslot(c, VT, VT_FRAME_BEGIN, delta, 2);
                vans(
                    c,
                    0,
                    if seed % 2 == 0 {
                        0
                    } else {
                        r.next_u32() as u64 | 1
                    },
                );
            },
        );
    }

    // --- PreStartScreen_TryExit. ---------------------------------------------------------------
    // Leaf. Branches: timer < 0.75 (return 0) vs >= 0.75 (return 1), including edges.

    pair_u64!(
        old_pre_start_screen_try_exit,
        new_pre_start_screen_try_exit,
        ssx3_ee::s06::f_00232510__generated,
        a_pre_start_screen_try_exit
    );

    #[test]
    fn pre_start_screen_try_exit_boundary() {
        arm();
        fakes::boundary_mapped(
            old_pre_start_screen_try_exit,
            new_pre_start_screen_try_exit,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0023_2510);
                let timer = [0.0f32, -0.0, 0.1, 0.7499, 0.75, 1.0, -1.0][seed as usize % 7];
                put32(c, SELF + PRESTART_TIMER, timer.to_bits());
                let _ = r.next_u32();
                c.g[A0][0] = ptr_hi(SELF, high_bits(&mut r, seed));
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- InitLoadScreen_dtor. ------------------------------------------------------------------
    // Branches: flags bit 0 clear (store only) vs set (delete with whole this/flag).

    pair_void!(
        old_init_load_screen_dtor,
        new_init_load_screen_dtor,
        ssx3_ee::s06::f_00232538__generated,
        a_init_load_screen_dtor
    );

    #[test]
    fn init_load_screen_dtor_boundary() {
        arm();
        fakes::boundary(
            old_init_load_screen_dtor,
            new_init_load_screen_dtor,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0023_2538);
                c.g[A0][0] = ptr_hi(SELF, high_bits(&mut r, seed));
                let flag = full64(&mut r);
                c.g[A1][0] = if seed % 2 == 0 { flag & !1 } else { flag | 1 };
            },
        );
    }

    // --- InitLoadScreen_Update. ----------------------------------------------------------------
    // Branches: done flag (+8) clear/faded in vs set/faded out; clamp to 0/1; app next module
    // none/present; start-screen ctor mode 2 vs 0; alloc/ctor whole pointers and their high bits.

    pair_void!(
        old_init_load_screen_update,
        new_init_load_screen_update,
        ssx3_ee::s06::f_00232588__generated,
        a_init_load_screen_update
    );

    #[test]
    fn init_load_screen_update_boundary() {
        arm();
        fakes::boundary(
            old_init_load_screen_update,
            new_init_load_screen_update,
            64,
            &|c, seed| {
                let mut r = base_fixture(c, seed, 0x0023_2588);
                put32(c, SELF + INIT_DONE, if seed % 2 == 0 { 1 } else { 0 });
                put32(
                    c,
                    SELF + INIT_MODE,
                    if seed % 3 == 0 { 0 } else { r.next_u32() },
                );
                put32(c, APP + APP_LOAD_INDICATOR, LOADER);
                put32(
                    c,
                    LOADER + LOADER_LEVEL,
                    [0x3f00_0000, 0x3f7e_0000, 0, 0x3f80_0000][(seed as usize / 4) % 4],
                );
                put32(c, APP + APP_NEXT_MODULE, if seed % 4 == 0 { 0 } else { 1 });
                script(c, C_ALLOC, &[ptr_hi(ALLOC_A, high_bits(&mut r, seed))]);
                script(c, C_START_CTOR, &[ptr_hi(ALLOC_B, high_bits(&mut r, seed))]);
                c.g[A0][0] = ptr_hi(SELF, high_bits(&mut r, seed));
            },
        );
    }

    // --- InitLoadScreen_Render. ----------------------------------------------------------------
    // Branches: active query zero vs nonzero; v-table slots 0x88, 0x78, 0xa0.

    pair_u64!(
        old_init_load_screen_render,
        new_init_load_screen_render,
        ssx3_ee::s06::f_00232650__generated,
        a_init_load_screen_render
    );

    #[test]
    fn init_load_screen_render_boundary() {
        arm();
        fakes::boundary(
            old_init_load_screen_render,
            new_init_load_screen_render,
            32,
            &|c, seed| {
                let mut r = base_fixture(c, seed, 0x0023_2650);
                let delta = (r.next_u32() % 0x40) as i16 - 0x20;
                vslot(c, VT, VT_ACTIVE, delta, 0);
                let delta = (r.next_u32() % 0x40) as i16 - 0x20;
                vslot(c, VT, VT_VEC_SEND, delta, 1);
                let delta = (r.next_u32() % 0x40) as i16 - 0x20;
                vslot(c, VT, VT_FRAME_BEGIN, delta, 2);
                vans(
                    c,
                    0,
                    if seed % 2 == 0 {
                        0
                    } else {
                        r.next_u32() as u64 | 1
                    },
                );
            },
        );
    }

    // --- InitLoadScreen_TryExit. ---------------------------------------------------------------
    // Leaf. Branches: loader progress zero vs nonzero, done flag written.

    pair_u64!(
        old_init_load_screen_try_exit,
        new_init_load_screen_try_exit,
        ssx3_ee::s06::f_002326d8__generated,
        a_init_load_screen_try_exit
    );

    #[test]
    fn init_load_screen_try_exit_boundary() {
        arm();
        fakes::boundary_mapped(
            old_init_load_screen_try_exit,
            new_init_load_screen_try_exit,
            32,
            &|c, seed| {
                let mut r = base_fixture(c, seed, 0x0023_26d8);
                put32(c, SELF + INIT_DONE, 0);
                put32(
                    c,
                    LOADER + LOADER_LEVEL,
                    [0u32, 0x8000_0000, 0x3f80_0000, 1][seed as usize % 4],
                );
                c.g[A0][0] = ptr_hi(SELF, high_bits(&mut r, seed));
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- cPreGameLoadScreen_ctor. --------------------------------------------------------------
    // Leaf. No branches; stores +4 zero then v-table `0x47d8a8`, returns whole incoming self.

    pair_u64!(
        old_c_pre_game_load_screen_ctor,
        new_c_pre_game_load_screen_ctor,
        ssx3_ee::s06::f_00232720__generated,
        a_c_pre_game_load_screen_ctor
    );

    #[test]
    fn c_pre_game_load_screen_ctor_boundary() {
        arm();
        fakes::boundary_mapped(
            old_c_pre_game_load_screen_ctor,
            new_c_pre_game_load_screen_ctor,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0023_2720);
                put32(c, SELF, r.next_u32());
                put32(c, SELF + 4, r.next_u32());
                c.g[A0][0] = ptr_hi(SELF, high_bits(&mut r, seed));
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- cPreFELoadScreen_ctor. ----------------------------------------------------------------
    // Leaf. No branches; stores +4 zero then v-table `0x47d860`, returns whole incoming self.

    pair_u64!(
        old_c_pre_fe_load_screen_ctor,
        new_c_pre_fe_load_screen_ctor,
        ssx3_ee::s06::f_00232738__generated,
        a_c_pre_fe_load_screen_ctor
    );

    #[test]
    fn c_pre_fe_load_screen_ctor_boundary() {
        arm();
        fakes::boundary_mapped(
            old_c_pre_fe_load_screen_ctor,
            new_c_pre_fe_load_screen_ctor,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0023_2738);
                put32(c, SELF, r.next_u32());
                put32(c, SELF + 4, r.next_u32());
                c.g[A0][0] = ptr_hi(SELF, high_bits(&mut r, seed));
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- cPreGameLoadScreen_dtor. --------------------------------------------------------------
    // Branches: flags bit 0 clear vs set (delete with whole this/flag).

    pair_void!(
        old_c_pre_game_load_screen_dtor,
        new_c_pre_game_load_screen_dtor,
        ssx3_ee::s06::f_00232750__generated,
        a_c_pre_game_load_screen_dtor
    );

    #[test]
    fn c_pre_game_load_screen_dtor_boundary() {
        arm();
        fakes::boundary(
            old_c_pre_game_load_screen_dtor,
            new_c_pre_game_load_screen_dtor,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0023_2750);
                c.g[A0][0] = ptr_hi(SELF, high_bits(&mut r, seed));
                let flag = full64(&mut r);
                c.g[A1][0] = if seed % 2 == 0 { flag & !1 } else { flag | 1 };
            },
        );
    }

    // --- cPreFELoadScreen_dtor. ----------------------------------------------------------------
    // Branches: flags bit 0 clear vs set (delete with whole this/flag).

    pair_void!(
        old_c_pre_fe_load_screen_dtor,
        new_c_pre_fe_load_screen_dtor,
        ssx3_ee::s06::f_00232780__generated,
        a_c_pre_fe_load_screen_dtor
    );

    #[test]
    fn c_pre_fe_load_screen_dtor_boundary() {
        arm();
        fakes::boundary(
            old_c_pre_fe_load_screen_dtor,
            new_c_pre_fe_load_screen_dtor,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0023_2780);
                c.g[A0][0] = ptr_hi(SELF, high_bits(&mut r, seed));
                let flag = full64(&mut r);
                c.g[A1][0] = if seed % 2 == 0 { flag & !1 } else { flag | 1 };
            },
        );
    }

    // --- cPreGameLoadScreen_TryExit. -----------------------------------------------------------
    // Leaf. Branches: loader progress zero vs nonzero, done flag at +4 written.

    pair_u64!(
        old_cpre_game_load_screen_try_exit,
        new_cpre_game_load_screen_try_exit,
        ssx3_ee::s06::f_002327b0__generated,
        a_cpre_game_load_screen_try_exit
    );

    #[test]
    fn cpre_game_load_screen_try_exit_boundary() {
        arm();
        fakes::boundary_mapped(
            old_cpre_game_load_screen_try_exit,
            new_cpre_game_load_screen_try_exit,
            32,
            &|c, seed| {
                let mut r = base_fixture(c, seed, 0x0023_27b0);
                put32(c, SELF + LOAD_SCREEN_DONE, 0);
                put32(
                    c,
                    LOADER + LOADER_LEVEL,
                    [0u32, 0x8000_0000, 0x3f80_0000, 1][seed as usize % 4],
                );
                c.g[A0][0] = ptr_hi(SELF, high_bits(&mut r, seed));
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- cPreFELoadScreen_TryExit. -------------------------------------------------------------
    // Leaf. Branches: loader progress zero vs nonzero, done flag at +4 written.

    pair_u64!(
        old_cpre_fe_load_screen_try_exit,
        new_cpre_fe_load_screen_try_exit,
        ssx3_ee::s06::f_002327e8__generated,
        a_cpre_fe_load_screen_try_exit
    );

    #[test]
    fn cpre_fe_load_screen_try_exit_boundary() {
        arm();
        fakes::boundary_mapped(
            old_cpre_fe_load_screen_try_exit,
            new_cpre_fe_load_screen_try_exit,
            32,
            &|c, seed| {
                let mut r = base_fixture(c, seed, 0x0023_27e8);
                put32(c, SELF + LOAD_SCREEN_DONE, 0);
                put32(
                    c,
                    LOADER + LOADER_LEVEL,
                    [0u32, 0x8000_0000, 0x3f80_0000, 1][seed as usize % 4],
                );
                c.g[A0][0] = ptr_hi(SELF, high_bits(&mut r, seed));
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- cPreGameLoadScreen_Render. ------------------------------------------------------------
    // Branches: active query zero vs nonzero; v-table slots 0x88, 0x78, 0xa0.

    pair_u64!(
        old_c_pre_game_load_screen_render,
        new_c_pre_game_load_screen_render,
        ssx3_ee::s06::f_00232820__generated,
        a_c_pre_game_load_screen_render
    );

    #[test]
    fn c_pre_game_load_screen_render_boundary() {
        arm();
        fakes::boundary(
            old_c_pre_game_load_screen_render,
            new_c_pre_game_load_screen_render,
            32,
            &|c, seed| {
                let mut r = base_fixture(c, seed, 0x0023_2820);
                let delta = (r.next_u32() % 0x40) as i16 - 0x20;
                vslot(c, VT, VT_ACTIVE, delta, 0);
                let delta = (r.next_u32() % 0x40) as i16 - 0x20;
                vslot(c, VT, VT_VEC_SEND, delta, 1);
                let delta = (r.next_u32() % 0x40) as i16 - 0x20;
                vslot(c, VT, VT_FRAME_BEGIN, delta, 2);
                vans(
                    c,
                    0,
                    if seed % 2 == 0 {
                        0
                    } else {
                        r.next_u32() as u64 | 1
                    },
                );
            },
        );
    }

    // --- cPreFELoadScreen_Render. --------------------------------------------------------------
    // Branches: active query zero vs nonzero; v-table slots 0x88, 0x78, 0xa0.

    pair_u64!(
        old_c_pre_fe_load_screen_render,
        new_c_pre_fe_load_screen_render,
        ssx3_ee::s06::f_002328a8__generated,
        a_c_pre_fe_load_screen_render
    );

    #[test]
    fn c_pre_fe_load_screen_render_boundary() {
        arm();
        fakes::boundary(
            old_c_pre_fe_load_screen_render,
            new_c_pre_fe_load_screen_render,
            32,
            &|c, seed| {
                let mut r = base_fixture(c, seed, 0x0023_28a8);
                let delta = (r.next_u32() % 0x40) as i16 - 0x20;
                vslot(c, VT, VT_ACTIVE, delta, 0);
                let delta = (r.next_u32() % 0x40) as i16 - 0x20;
                vslot(c, VT, VT_VEC_SEND, delta, 1);
                let delta = (r.next_u32() % 0x40) as i16 - 0x20;
                vslot(c, VT, VT_FRAME_BEGIN, delta, 2);
                vans(
                    c,
                    0,
                    if seed % 2 == 0 {
                        0
                    } else {
                        r.next_u32() as u64 | 1
                    },
                );
            },
        );
    }

    // --- cPreGameLoadScreen_Update. ------------------------------------------------------------
    // Branches: flag +4 clear/fade in vs set/fade out; clamp to 0/1; app next module none/present;
    // pre-game module constructor/store (vtable 0x47d788, cleared +0xc/+0x10/+0x14).

    pair_void!(
        old_c_pre_game_load_screen_update,
        new_c_pre_game_load_screen_update,
        ssx3_ee::s06::f_00232930__generated,
        a_c_pre_game_load_screen_update
    );

    #[test]
    fn c_pre_game_load_screen_update_boundary() {
        arm();
        fakes::boundary(
            old_c_pre_game_load_screen_update,
            new_c_pre_game_load_screen_update,
            64,
            &|c, seed| {
                let mut r = base_fixture(c, seed, 0x0023_2930);
                put32(c, SELF + PRE_LOAD_FLAG, if seed % 2 == 0 { 1 } else { 0 });
                put32(
                    c,
                    LOADER + LOADER_LEVEL,
                    [0x3f00_0000, 0x3f7e_0000, 0, 0x3f80_0000][(seed as usize / 4) % 4],
                );
                put32(c, APP + APP_NEXT_MODULE, if seed % 4 == 0 { 0 } else { 1 });
                script(c, C_ALLOC, &[ptr_hi(ALLOC_C, high_bits(&mut r, seed))]);
                c.g[A0][0] = ptr_hi(SELF, high_bits(&mut r, seed));
            },
        );
    }

    // --- cPreFELoadScreen_Update. --------------------------------------------------------------
    // Branches: flag +4 clear/fade in vs set/fade out; clamp to 0/1; app next module none/present;
    // front-end module constructor/store (vtable 0x47d740, cleared +0xc/+0x10/+0x14).

    pair_void!(
        old_c_pre_fe_load_screen_update,
        new_c_pre_fe_load_screen_update,
        ssx3_ee::s06::f_00232a08__generated,
        a_c_pre_fe_load_screen_update
    );

    #[test]
    fn c_pre_fe_load_screen_update_boundary() {
        arm();
        fakes::boundary(
            old_c_pre_fe_load_screen_update,
            new_c_pre_fe_load_screen_update,
            64,
            &|c, seed| {
                let mut r = base_fixture(c, seed, 0x0023_2a08);
                put32(c, SELF + PRE_LOAD_FLAG, if seed % 2 == 0 { 1 } else { 0 });
                put32(
                    c,
                    LOADER + LOADER_LEVEL,
                    [0x3f00_0000, 0x3f7e_0000, 0, 0x3f80_0000][(seed as usize / 4) % 4],
                );
                put32(c, APP + APP_NEXT_MODULE, if seed % 4 == 0 { 0 } else { 1 });
                script(c, C_ALLOC, &[ptr_hi(ALLOC_C, high_bits(&mut r, seed))]);
                c.g[A0][0] = ptr_hi(SELF, high_bits(&mut r, seed));
            },
        );
    }

    // --- StartScreen_Load. ---------------------------------------------------------------------
    // Branches: graphics manager load slot; UI engine ctor/load file, node creation, fonts/locale;
    // mode `+0x18` 0 (memory-card state), 2 (plain UIState), other (none). Includes high bits in
    // the allocator/ctor/item results.

    pair_void!(
        old_start_screen_load,
        new_start_screen_load,
        ssx3_ee::s06::f_00232b28__generated,
        a_start_screen_load
    );

    #[test]
    fn start_screen_load_boundary() {
        arm();
        fakes::boundary(
            old_start_screen_load,
            new_start_screen_load,
            64,
            &|c, seed| {
                let mut r = base_fixture(c, seed, 0x0023_2b28);
                let delta = (r.next_u32() % 0x40) as i16 - 0x20;
                vslot(c, VT, VT_LOAD_SCREEN, delta, 0);
                put32(
                    c,
                    SELF + START_MODE,
                    [0u32, 2, 1, 3, 0xffff_ffff][seed as usize % 5],
                );
                put32(c, SELF + START_ENGINE, r.next_u32());
                script(
                    c,
                    C_ALLOC,
                    &[
                        ptr_hi(ALLOC_A, high_bits(&mut r, seed)),
                        ptr_hi(ALLOC_B, high_bits(&mut r, seed)),
                        ptr_hi(ALLOC_C, high_bits(&mut r, seed)),
                    ],
                );
                script(c, C_UI_CTOR, &[ptr_hi(ALLOC_D, high_bits(&mut r, seed))]);
                script(c, C_ITEM, &[ptr_hi(OBJA, high_bits(&mut r, seed))]);
                c.g[A0][0] = ptr_hi(SELF, high_bits(&mut r, seed));
            },
        );
    }

    // --- StartScreen_Enter. --------------------------------------------------------------------
    // Straight line: world start, counter/flag clears, zero-vector send slot. No branches beyond
    // unwinds (not reached).

    pair_void!(
        old_start_screen_enter,
        new_start_screen_enter,
        ssx3_ee::s06::f_00232c98__generated,
        a_start_screen_enter
    );

    #[test]
    fn start_screen_enter_boundary() {
        arm();
        fakes::boundary(
            old_start_screen_enter,
            new_start_screen_enter,
            32,
            &|c, seed| {
                let mut r = base_fixture(c, seed, 0x0023_2c98);
                let delta = (r.next_u32() % 0x40) as i16 - 0x20;
                vslot(c, VT, VT_VEC_SEND, delta, 0);
                put32(c, SELF + START_FRAMES, r.next_u32());
                put32(c, GAME_GP.wrapping_add(0x1234), r.next_u32());
                put32(c, GAME_GP.wrapping_add(0x14e8), r.next_u32());
                put32(c, GAME_GP.wrapping_add(0x12d8), r.next_u32());
                c.g[A0][0] = ptr_hi(SELF, high_bits(&mut r, seed));
            },
        );
    }

    // --- StartScreen_TryExit. ------------------------------------------------------------------
    // Branchless forwarding to AppModule_TryExit with the whole incoming self; returns its whole
    // 64-bit result (including nonzero high word from the scripted answer).

    pair_u64!(
        old_start_screen_try_exit,
        new_start_screen_try_exit,
        ssx3_ee::s06::f_00232cf8__generated,
        a_start_screen_try_exit
    );

    #[test]
    fn start_screen_try_exit_boundary() {
        arm();
        fakes::boundary(
            old_start_screen_try_exit,
            new_start_screen_try_exit,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, 0x0023_2cf8);
                let answer = if seed % 2 == 0 {
                    r.next_u32() as u64
                } else {
                    full64(&mut r)
                };
                script(c, C_TRY_EXIT, &[answer]);
                c.g[A0][0] = ptr_hi(SELF, high_bits(&mut r, seed));
            },
        );
    }

    // --- StartScreen_Update. -------------------------------------------------------------------
    // Branchless: app module update, UI engine update (engine pointer may be zero), frame counter
    // increment including wrap.

    pair_void!(
        old_start_screen_update,
        new_start_screen_update,
        ssx3_ee::s06::f_00232d18__generated,
        a_start_screen_update
    );

    #[test]
    fn start_screen_update_boundary() {
        arm();
        fakes::boundary(
            old_start_screen_update,
            new_start_screen_update,
            32,
            &|c, seed| {
                let mut r = base_fixture(c, seed, 0x0023_2d18);
                put32(
                    c,
                    SELF + START_ENGINE,
                    if seed % 4 == 0 { 0 } else { ALLOC_A },
                );
                put32(
                    c,
                    SELF + START_FRAMES,
                    if seed % 7 == 0 {
                        u32::MAX
                    } else {
                        r.next_u32()
                    },
                );
                c.g[A0][0] = ptr_hi(SELF, high_bits(&mut r, seed));
            },
        );
    }

    // --- StartScreen_Unload. -------------------------------------------------------------------
    // Branches: UI engine `+0xc` zero (no release, only clear) vs nonzero (release with flag 3);
    // v-table slot 0x98; world teardown.

    pair_void!(
        old_start_screen_unload,
        new_start_screen_unload,
        ssx3_ee::s06::f_00232d50__generated,
        a_start_screen_unload
    );

    #[test]
    fn start_screen_unload_boundary() {
        arm();
        fakes::boundary(
            old_start_screen_unload,
            new_start_screen_unload,
            32,
            &|c, seed| {
                let mut r = base_fixture(c, seed, 0x0023_2d50);
                let delta = (r.next_u32() % 0x40) as i16 - 0x20;
                vslot(c, VT, VT_FRAME_END, delta, 0);
                put32(
                    c,
                    SELF + START_ENGINE,
                    if seed % 2 == 0 { 0 } else { ALLOC_A },
                );
                c.g[A0][0] = ptr_hi(SELF, high_bits(&mut r, seed));
            },
        );
    }

    // --- StartScreen_Render. -------------------------------------------------------------------
    // Branches: active query zero vs nonzero; AppModule_RenderFade result zero (UI hide call) vs
    // nonzero (no hide); final frame-begin call; returns 1 active / 0 inactive.

    pair_u64!(
        old_start_screen_render,
        new_start_screen_render,
        ssx3_ee::s06::f_00232da8__generated,
        a_start_screen_render
    );

    #[test]
    fn start_screen_render_boundary() {
        arm();
        fakes::boundary(
            old_start_screen_render,
            new_start_screen_render,
            48,
            &|c, seed| {
                let mut r = base_fixture(c, seed, 0x0023_2da8);
                let delta = (r.next_u32() % 0x40) as i16 - 0x20;
                vslot(c, VT, VT_ACTIVE, delta, 0);
                let delta = (r.next_u32() % 0x40) as i16 - 0x20;
                vslot(c, VT, VT_FRAME_BEGIN, delta, 1);
                let active = match seed % 3 {
                    0 => 0u64,
                    1 => 1,
                    _ => r.next_u32() as u64 | 1,
                };
                vans(c, 0, active);
                let fade = if (seed / 3) % 2 == 0 {
                    0u64
                } else {
                    full64(&mut r) | 1
                };
                script(c, C_RENDER_FADE, &[fade]);
                put32(c, SELF + START_ENGINE, ALLOC_A);
                c.g[A0][0] = ptr_hi(SELF, high_bits(&mut r, seed));
            },
        );
    }

    // --- cGameLoadScreen_Enter. ----------------------------------------------------------------
    // Straight line: graphics load, app game-load start, flag clear, zero-vector send slot, audio
    // singleton get and audio call with the whole returned pointer (high word preserved).

    pair_void!(
        old_c_game_load_screen_enter,
        new_c_game_load_screen_enter,
        ssx3_ee::s06::f_00233260__generated,
        a_c_game_load_screen_enter
    );

    #[test]
    fn c_game_load_screen_enter_boundary() {
        arm();
        fakes::boundary(
            old_c_game_load_screen_enter,
            new_c_game_load_screen_enter,
            32,
            &|c, seed| {
                let mut r = base_fixture(c, seed, 0x0023_3260);
                let delta = (r.next_u32() % 0x40) as i16 - 0x20;
                vslot(c, VT, VT_VEC_SEND, delta, 0);
                put32(c, GAME_GP.wrapping_add(0x1234), r.next_u32());
                script(c, C_AUDIO, &[ptr_hi(ALLOC_A, high_bits(&mut r, seed))]);
            },
        );
    }

    // --- cGameLoadScreen_Unload. ---------------------------------------------------------------
    // Branches: UI engine `+0xc` zero vs nonzero; each of the two sub-objects `+0x10`/`+0x14`
    // zero vs nonzero (v50 call with the whole object pointer in a1); v-table slots 0x98 and
    // 0x190; final audio call carries `f12 = 1.0f`. Event back edge never due at the fixture's
    // cycle budget; unwind paths not reached.

    pair_void!(
        old_c_game_load_screen_unload,
        new_c_game_load_screen_unload,
        ssx3_ee::s06::f_002332e8__generated,
        a_c_game_load_screen_unload
    );

    #[test]
    fn c_game_load_screen_unload_boundary() {
        arm();
        fakes::boundary(
            old_c_game_load_screen_unload,
            new_c_game_load_screen_unload,
            64,
            &|c, seed| {
                let mut r = base_fixture(c, seed, 0x0023_32e8);
                let delta = (r.next_u32() % 0x40) as i16 - 0x20;
                vslot(c, VT, VT_FRAME_END, delta, 0);
                let delta = (r.next_u32() % 0x40) as i16 - 0x20;
                vslot(c, VT, VT_UNLOAD_OBJECT, delta, 1);
                put32(c, SELF + SCREEN_UI, if seed & 1 == 0 { 0 } else { ALLOC_A });
                put32(c, SELF + SCREEN_SUB_0, if seed & 2 == 0 { 0 } else { OBJA });
                put32(c, SELF + SCREEN_SUB_1, if seed & 4 == 0 { 0 } else { OBJB });
                script(c, C_AUDIO, &[ptr_hi(ALLOC_C, high_bits(&mut r, seed))]);
                c.g[A0][0] = ptr_hi(SELF, high_bits(&mut r, seed));
            },
        );
    }
}
