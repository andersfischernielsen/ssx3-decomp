//! `boardwakefx_4` (visual effects): the transition manager, its screen fade
//! renderer, the transition effect pool and the snow box.
//!
//! The objects stay in guest RAM at their original addresses because other
//! areas are still register-level; fields are read and written through the
//! named offsets below. Calls into code that is still register-level go
//! through `call_full`/`gcall` by address with whole 64-bit register lanes
//! where the old body forwards one.
//! The rider handler's `cPlayerIndicatorFX` part goes through the typed accessors in `rider_handler`, not raw offsets.
//!
//! Floats: the fade arithmetic in `cTransitionMan_Update`,
//! `cTransitionMan_GetTimeRemaining` and `cTransitionMan_Render` uses
//! [`FpuF32`] so every comparison and every value that reaches guest memory
//! has the PS2 FPU results. `SnowBox_ctor` scales the copied matrix with
//! [`VuF32`] in the same row/broadcast order as the VU0 `vmul`s and restores
//! the VU registers the old body left visible.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved
//! registers, event delivery at the old loop back edges (60 Hz boundary
//! fixtures never make an event due), and FPU/VU leftovers outside what the
//! old body's callers observe. Kernel services: none.

use crate::call::{Unwound, gcall};
use crate::ps2f::{FpuF32, Vec4, VuF32, vu0_scratch};
use crate::snowstate::SnowBox;
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_base::race::GameModule;
use ssx3_game_base::race::rider_handler::with_player_indicator_fx;
use ssx3_game_base::view_man::current_view;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const GAME_PROCESS_CTOR: u32 = 0x0035_4648;
const GAME_PROCESS_DTOR: u32 = 0x0035_46c8;
const SCRIPT_OBJ_CTOR: u32 = 0x0028_2cd0;
const SCRIPT_OBJ_CTOR_2: u32 = 0x0028_3298;
const SCRIPT_OBJ_UNREGISTER: u32 = 0x0028_32d8;
const SCRIPT_OBJ_DTOR: u32 = 0x0028_3228;
const SCRIPT_OBJ_ACTIVATE: u32 = 0x0028_3430;
const SCRIPT_OBJ_DEACTIVATE: u32 = 0x0028_3440;
const SCRIPT_GET_TRANSITION_TARGET: u32 = 0x0027_a4a0;
const TRANSITION_MAN_START: u32 = 0x002e_4370;
const TRANSITION_MAN_START_CAPTURED: u32 = 0x002e_4540;
const TRANSITION_MAN_STOP: u32 = 0x002e_4578;
const WORLD_PAINTER_QUERY_RESET_ALL: u32 = 0x002c_03e8;
const OPERATOR_DELETE: u32 = 0x0031_7e50;

// --- Guest data and offsets. -------------------------------------------------------------------

/// `gp - 0x3a34`: the `.lit4` float (0.7f) the pulse tint vector loads.
const GP_PULSE_TINT: i32 = -0x3a34;
/// `gp - 0x3a1c`: the `.lit4` opacity threshold of the screen fade.
const GP_OPAQUE_THRESHOLD: i32 = -0x3a1c;
/// `gp - 0x84c`: the script engine's transition-target context.
const GP_TRANSITION_CONTEXT: i32 = -0x84c;
/// `gp - 0x848`: the world pointer (`D_004A28A8`).
const GP_WORLD: i32 = -0x848;
/// `gp + 0x2a90`: the render/effect context (`D_004A5B80`).
const GP_EFFECT_CONTEXT: i32 = 0x2a90;
/// `gp + 0x2a74`: pointer to the frame clock (`D_004A5B64`).
const GP_FRAME_CLOCK: i32 = 0x2a74;

/// `cTransitionMan` fields.
const TM_VTABLE_0C: u32 = 0x0c;
const TM_SCRIPT_OBJ: u32 = 0x10;
const TM_MODE_18: u32 = 0x18;
const TM_VTABLE_1C: u32 = 0x1c;
const TM_START_TYPE: u32 = 0x28;
const TM_START_F14: u32 = 0x2c;
const TM_START_F13: u32 = 0x30;
const TM_START_F12: u32 = 0x34;
const TM_START_ARG2: u32 = 0x38;
const TM_START_LEVEL: u32 = 0x3c;
const TM_PAUSED: u32 = 0x40;
const TM_ACTIVE: u32 = 0x44;
const TM_TIME: u32 = 0x48;
const TM_FADE_O1: u32 = 0x4c;
const TM_FADE_O2: u32 = 0x50;
const TM_FADE_IN: u32 = 0x54;
const TM_HOLD: u32 = 0x58;
const TM_FADE_OUT: u32 = 0x5c;
const TM_USE_TEX: u32 = 0x60;
const TM_PENDING: u32 = 0x64;
const TM_REF: u32 = 0x68;
const TM_TEX: u32 = 0x6c;
const TM_COLOUR_PTR: u32 = 0x70;
const TM_RIDER: u32 = 0x74;
const TM_TICKS: u32 = 0x7c;
const TM_CLOCK_BASE: u32 = 0x80;
const TM_SCRIPT_STATE: u32 = 0x60;
const TM_SCRIPT_STEP: u32 = 0x64;
const TM_SCRIPT_LEVEL_OUT: u32 = 0x48;

/// `cTransitionMan` vtable addresses installed by the constructor/destructor.
const TRANSITION_VTABLE_0C: u32 = 0x0048_8158;
const TRANSITION_VTABLE_1C: u32 = 0x0048_8100;

/// `cTransitionObj` vtable installed by `TransitionEffect_ctor`.
const TRANSITION_OBJ_VTABLE: u32 = 0x0048_80e0;

/// `D_004FF1A0`: the identity matrix `SnowBox_ctor` copies and scales.
const IDENTITY_MATRIX: u32 = 0x004f_f1a0;
/// The four `cTransitionObj` buffers and their data slots.
const EFFECT_POOL_TABLE: u32 = 0x0053_82c0;
const EFFECT_POOL_DATA: u32 = 0x0053_8850;
const EFFECT_POOL_COUNT: u32 = 4;
const EFFECT_POOL_STRIDE: u32 = 0x64;

/// Render-context fields (`D_004A5B80`).
const CTX_VTABLE: u32 = 0x10d8;
const CTX_TOP: u32 = 0xe84;

/// Vtable slot offsets.
const SLOT_PENDING_REF: u32 = 0x1e8;
const SLOT_CLOCK_TICKS: u32 = 0x390;
const SLOT_TIMED_CALLBACK: u32 = 0x1e0;
const SLOT_PUSH_STATE: u32 = 0xa8;
const SLOT_STATE_B: u32 = 0xf8;
const SLOT_STATE_C: u32 = 0x128;
const SLOT_SCREEN_SETUP: u32 = 0xd0;
const SLOT_POP_STATE_FIRST: u32 = 0x100;
const SLOT_POP_STATE_SECOND: u32 = 0xb0;
const SLOT_FADE_DRAW: u32 = 0x10;

/// `D_004A5B64 + 0x10`: the frame-rate denominator word.
const FRAME_CLOCK_DENOM: u32 = 0x10;
/// The app's game module (`+0x84`), whose view manager's `m_uiCurrentView` the transition's
/// view index (`TM_RIDER`) is compared with.
const APP_GAME: u32 = 0x84;

// --- Helpers. ----------------------------------------------------------------------------------

/// A `gp`-relative address.
#[inline]
fn gp_at(gp: u32, off: i32) -> u32 {
    gp.wrapping_add(off as u32)
}

/// A sign-extended `lw`.
#[inline]
fn lw_ext(c: &mut Cpu, a: u32) -> u64 {
    sx(c.bus.read32(a))
}

/// A sign-extended `lh` as the low 32 bits callers add to a base.
#[inline]
fn lh_ext16(v: u16) -> u32 {
    v as i16 as i32 as u32
}

/// Read a small float from guest RAM.
#[inline]
fn rd_fpu(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(c.bus.read32(a))
}

/// A 64-bit unaligned store (`sdl`/`sdr` pair semantics).
#[inline]
fn store_u64_unaligned(c: &mut Cpu, a: u32, v: u64) {
    for i in 0..8u32 {
        c.bus.write8(a.wrapping_add(i), (v >> (8 * i)) as u8);
    }
}

/// A 64-bit unaligned load (`ldl`/`ldr` pair semantics).
#[inline]
fn load_u64_unaligned(c: &mut Cpu, a: u32) -> u64 {
    let mut v = 0u64;
    for i in 0..8u32 {
        v |= (c.bus.read8(a.wrapping_add(i)) as u64) << (8 * i);
    }
    v
}

/// Call `target` with whole 64-bit register lanes and return the whole `v0`.
#[inline]
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    Ok(icall(c, target, &Args::whole(&regs))?.v0)
}

/// Call a render-context vtable slot (`ctx`'s vtable at `+0x10d8`), reading
/// the table, delta and function pointer freshly at the call.
fn call_ctx_slot(c: &mut Cpu, ctx: u32, off: u32, extra: &[u32]) -> R<()> {
    let vt = c.bus.read32(ctx.wrapping_add(CTX_VTABLE));
    let delta = lh_ext16(c.bus.read16(vt.wrapping_add(off)));
    let func = c.bus.read32(vt.wrapping_add(off.wrapping_add(4)));
    let a0 = ctx.wrapping_add(delta);
    let a1 = extra.first().copied().unwrap_or(0);
    let a2 = extra.get(1).copied().unwrap_or(0);
    let a3 = extra.get(2).copied().unwrap_or(0);
    let _ = gcall(c, func, [a0, a1, a2, a3])?;
    Ok(())
}

// --- cPlayerPulseFX_Reset (0x2e3930). ----------------------------------------------------------

/// `void cPlayerPulseFX_Reset(cPlayerPulseFX* self)` (0x2e3930): write the
/// wake vector `a`, the tint vector `b` (using the `gp-0x3a34` constant for
/// its three tint lanes), a copy of `a` into `c`, and clear the flag word.
pub fn c_player_pulse_fx_reset(c: &mut Cpu, this: u32) {
    let gp = c.g[GP][0] as u32;
    let tint = f32::from_bits(c.bus.read32(gp_at(gp, GP_PULSE_TINT)));
    let half = f32::from_bits(0x3f00_0000);
    let one = f32::from_bits(0x3f80_0000);

    let a = [half, one, 0.0, 0.0];
    let b = [tint, one, tint, tint];
    with_player_indicator_fx(c, this, |p| {
        p.min_color = a;
        p.max_color = b;
        p.cur_color = a;
        p.pulse_ang = 0.0;
    });
}

// --- cTransitionMan_ctor (0x2e4228). -----------------------------------------------------------

/// `cTransitionMan* cTransitionMan_ctor(self, a1, a2)` (0x2e4228): construct
/// the game process at `self` and the script object at `self+0x10`, install
/// the two vtables, clear the default fields and reset the effect pool.
pub fn c_transition_man_ctor(c: &mut Cpu, this: u64, a1: u64, a2: u64) -> R<u64> {
    let this_lo = this as u32;
    let _ = call_full(c, GAME_PROCESS_CTOR, [this, a1, 0, 0, 0, 0, 0, 0])?;

    let script = sx(this_lo.wrapping_add(TM_SCRIPT_OBJ));
    let _ = call_full(c, SCRIPT_OBJ_CTOR, [script, 0, 0, 0, 0, 0, 0, 0])?;

    c.bus.write32(this_lo.wrapping_add(TM_RIDER), a2 as u32);
    for off in [
        TM_PAUSED,
        TM_ACTIVE,
        TM_FADE_O1,
        TM_FADE_O2,
        TM_USE_TEX,
        TM_PENDING,
        TM_REF,
        TM_COLOUR_PTR,
        0x78,
        TM_TICKS,
        TM_CLOCK_BASE,
    ] {
        c.bus.write32(this_lo.wrapping_add(off), 0);
    }
    c.bus
        .write32(this_lo.wrapping_add(TM_VTABLE_1C), TRANSITION_VTABLE_1C);
    c.bus
        .write32(this_lo.wrapping_add(TM_VTABLE_0C), TRANSITION_VTABLE_0C);
    c.bus.write32(this_lo.wrapping_add(TM_TEX), 0xffff_ffff);

    let _ = call_c_transition_man_reset_effect_pool(c)?;
    let _ = call_full(c, SCRIPT_OBJ_CTOR_2, [script, 0, 0, 0, 0, 0, 0, 0])?;
    Ok(this)
}

// --- cTransitionMan_dtor (0x2e42d0). -----------------------------------------------------------

/// `void cTransitionMan_dtor(self, flags)` (0x2e42d0): install the base
/// vtables, stop the transition, release a pending effect through slot 60,
/// then unregister/destroy the embedded script object and the process.
pub fn c_transition_man_dtor(c: &mut Cpu, this: u64, flags: u64) -> R<()> {
    let this_lo = this as u32;
    c.bus
        .write32(this_lo.wrapping_add(TM_VTABLE_1C), TRANSITION_VTABLE_1C);
    c.bus
        .write32(this_lo.wrapping_add(TM_VTABLE_0C), TRANSITION_VTABLE_0C);
    call_full(c, TRANSITION_MAN_STOP, [this, 0, 0, 0, 0, 0, 0, 0])?;

    let script = sx(this_lo.wrapping_add(TM_SCRIPT_OBJ));
    if c.bus.read32(this_lo.wrapping_add(TM_TICKS)) != 0 {
        let gp = c.g[GP][0] as u32;
        let ctx = c.bus.read32(gp_at(gp, GP_EFFECT_CONTEXT));
        let vt = c.bus.read32(ctx.wrapping_add(CTX_VTABLE));
        let delta = lh_ext16(c.bus.read16(vt.wrapping_add(SLOT_TIMED_CALLBACK)));
        let func = c.bus.read32(vt.wrapping_add(SLOT_TIMED_CALLBACK + 4));
        let _ = gcall(
            c,
            func,
            [ctx.wrapping_add(delta), this_lo.wrapping_add(TM_REF)],
        )?;
        c.bus.write32(this_lo.wrapping_add(TM_TICKS), 0);
    }

    let _ = call_full(c, SCRIPT_OBJ_UNREGISTER, [script, 0, 0, 0, 0, 0, 0, 0])?;
    let _ = call_full(c, SCRIPT_OBJ_DTOR, [script, 0, 0, 0, 0, 0, 0, 0])?;
    let _ = call_full(c, GAME_PROCESS_DTOR, [this, flags, 0, 0, 0, 0, 0, 0])?;
    Ok(())
}

// --- cTransitionMan_StartOut (0x2e44f0). -------------------------------------------------------

/// `int cTransitionMan_StartOut(self, a1, a2, duration)` (0x2e44f0): start an
/// "out" transition while idle, otherwise record the fade-out and target and
/// return 1.
pub fn c_transition_man_start_out(
    c: &mut Cpu,
    this: u64,
    a1: u64,
    a2: u64,
    duration: FpuF32,
) -> R<u64> {
    let this_lo = this as u32;
    c.f[14] = duration.0;
    if c.bus.read32(this_lo.wrapping_add(TM_ACTIVE)) == 0 {
        c.f[12] = 0;
        c.f[13] = 0;
        call_full(c, TRANSITION_MAN_START, [this, a1, 0, a2, 0, 0, 0, 0])
    } else {
        c.bus.write32(this_lo.wrapping_add(TM_FADE_OUT), duration.0);
        c.bus.write32(this_lo.wrapping_add(TM_FADE_O2), a2 as u32);
        Ok(1)
    }
}

// --- cTransitionMan_StartCaptured (0x2e4540). --------------------------------------------------

/// `void cTransitionMan_StartCaptured(a0, a1, a2, a3, duration)` (0x2e4540):
/// forward to `cTransitionMan_Start` with `a2 = 0`, `t0 = 1`, the caller's
/// `a3` in `t1`, the zero float pair and the capture duration in `f14`.
pub fn c_transition_man_start_captured(
    c: &mut Cpu,
    a0: u64,
    a1: u64,
    a2: u64,
    a3: u64,
    duration: FpuF32,
) -> R<u64> {
    c.f[0] = 0;
    c.f[12] = 0;
    c.f[13] = 0;
    c.f[14] = duration.0;
    call_full(c, TRANSITION_MAN_START, [a0, a1, 0, a2, 1, a3, 0, 0])
}

// --- cTransitionMan_SetPaused (0x2e4638). ------------------------------------------------------

/// `void cTransitionMan_SetPaused(self, paused)` (0x2e4638): while active,
/// bump or drop the pause hold counter; inactive clears it.
pub fn c_transition_man_set_paused(c: &mut Cpu, this: u32, paused: u64) -> u64 {
    if c.bus.read32(this.wrapping_add(TM_ACTIVE)) != 0 {
        let count = c.bus.read32(this.wrapping_add(TM_PAUSED));
        if paused == 0 {
            let new = count.wrapping_sub(1);
            if count != 0 {
                c.bus.write32(this.wrapping_add(TM_PAUSED), new);
            }
            sx(new)
        } else {
            let new = count.wrapping_add(1);
            c.bus.write32(this.wrapping_add(TM_PAUSED), new);
            sx(new)
        }
    } else {
        c.bus.write32(this.wrapping_add(TM_PAUSED), 0);
        0
    }
}

// --- cTransitionMan_GetTimeRemaining (0x2e4678). -----------------------------------------------

/// `float cTransitionMan_GetTimeRemaining(self)` (0x2e4678): remaining
/// transition time `fadeIn + hold + fadeOut - time`, clamped at zero.
pub fn c_transition_man_get_time_remaining(c: &mut Cpu, this: u32) -> FpuF32 {
    if c.bus.read32(this.wrapping_add(TM_ACTIVE)) == 0 {
        return FpuF32::ZERO;
    }
    let f0 = rd_fpu(c, this.wrapping_add(TM_HOLD));
    let f1 = rd_fpu(c, this.wrapping_add(TM_FADE_IN));
    let f3 = rd_fpu(c, this.wrapping_add(TM_FADE_OUT));
    let f4 = rd_fpu(c, this.wrapping_add(TM_TIME));
    let v = (f1 + f0) + f3 - f4;
    if v.lt(FpuF32::ZERO) { FpuF32::ZERO } else { v }
}

// --- cTransitionMan_Update (0x2e46c8). ---------------------------------------------------------

/// `void cTransitionMan_Update(self)` (0x2e46c8): retire the timed fade
/// callback once the effect clock has advanced past `+0x80`, then advance the
/// fade position (explicit, surface-colour scaled or frame-time based) and
/// stop the transition when the three fade weights are reached.
pub fn c_transition_man_update(c: &mut Cpu, this: u64) -> R<()> {
    let this_lo = this as u32;
    let gp = c.g[GP][0] as u32;
    let ctx = c.bus.read32(gp_at(gp, GP_EFFECT_CONTEXT));

    if c.bus.read32(this_lo.wrapping_add(TM_TICKS)) != 0 {
        let vt = c.bus.read32(ctx.wrapping_add(CTX_VTABLE));
        let delta = lh_ext16(c.bus.read16(vt.wrapping_add(SLOT_CLOCK_TICKS)));
        let func = c.bus.read32(vt.wrapping_add(SLOT_CLOCK_TICKS + 4));
        let now = gcall(c, func, [ctx.wrapping_add(delta)])?;
        let base = c.bus.read32(this_lo.wrapping_add(TM_CLOCK_BASE));
        let elapsed = sx(now.wrapping_sub(base));
        if (elapsed as i64) >= 3 {
            let vt = c.bus.read32(ctx.wrapping_add(CTX_VTABLE));
            let delta = lh_ext16(c.bus.read16(vt.wrapping_add(SLOT_TIMED_CALLBACK)));
            let func = c.bus.read32(vt.wrapping_add(SLOT_TIMED_CALLBACK + 4));
            let _ = gcall(
                c,
                func,
                [ctx.wrapping_add(delta), this_lo.wrapping_add(TM_REF)],
            )?;
            c.bus.write32(this_lo.wrapping_add(TM_TICKS), 0);
        }
    }

    if c.bus.read32(this_lo.wrapping_add(TM_ACTIVE)) == 0 {
        return Ok(());
    }
    if c.bus.read32(this_lo.wrapping_add(TM_PAUSED)) != 0 {
        return Ok(());
    }

    let pos_new;
    if (c.bus.read32(this_lo.wrapping_add(TM_MODE_18)) as i32) <= 0 {
        let ptr = c.bus.read32(this_lo.wrapping_add(TM_COLOUR_PTR));
        if ptr == 0 {
            let clock = c.bus.read32(gp_at(gp, GP_FRAME_CLOCK));
            let raw = c.bus.read32(clock.wrapping_add(FRAME_CLOCK_DENOM));
            let denom = FpuF32::from_i32(raw as i32);
            let pos = rd_fpu(c, this_lo.wrapping_add(TM_TIME));
            let q = FpuF32::ONE.div(denom);
            pos_new = pos + q;
        } else {
            let w0 = rd_fpu(c, this_lo.wrapping_add(TM_FADE_IN));
            let w1 = rd_fpu(c, this_lo.wrapping_add(TM_HOLD));
            let w2 = rd_fpu(c, this_lo.wrapping_add(TM_FADE_OUT));
            let total = (w0 + w1) + w2;
            // The fade source may be a field of a typed rider part.
            let surface = c.peek_at(&[ptr], |c| rd_fpu(c, ptr));
            pos_new = surface * total;
        }
    } else {
        pos_new = rd_fpu(c, this_lo.wrapping_add(TM_START_LEVEL));
    }
    c.bus.write32(this_lo.wrapping_add(TM_TIME), pos_new.0);

    let w0 = rd_fpu(c, this_lo.wrapping_add(TM_FADE_IN));
    let w1 = rd_fpu(c, this_lo.wrapping_add(TM_HOLD));
    let w2 = rd_fpu(c, this_lo.wrapping_add(TM_FADE_OUT));
    let total = (w0 + w1) + w2;
    let pos = rd_fpu(c, this_lo.wrapping_add(TM_TIME));
    if total.le(pos) {
        let _ = call_full(c, TRANSITION_MAN_STOP, [this, 0, 0, 0, 0, 0, 0, 0])?;
    }
    Ok(())
}

// --- cTransitionMan_Render (0x2e47e8). ---------------------------------------------------------

/// Copy the 20-byte render state at `top` to `top+0x14` with the old
/// unaligned 8-byte + 8-byte + word grouping.
fn copy_render_state(c: &mut Cpu, top: u32) {
    let q0 = load_u64_unaligned(c, top);
    let q1 = load_u64_unaligned(c, top.wrapping_add(8));
    let word = c.bus.read32(top.wrapping_add(0x10));
    store_u64_unaligned(c, top.wrapping_add(0x14), q0);
    store_u64_unaligned(c, top.wrapping_add(0x1c), q1);
    c.bus.write32(top.wrapping_add(0x24), word);
}

/// `void cTransitionMan_Render(self)` (0x2e47e8): for the current view only (`+0x74` equal to
/// the view manager's `m_uiCurrentView`),
/// update the screen rectangle, retire a pending fade reference, compute and
/// clamp the fade amount, reset the world painter when opaque, push and
/// decorate the fade render state, draw the fade object and pop the state.
pub fn transition_man_render(c: &mut Cpu, this: u32) -> R<()> {
    let gp = c.g[GP][0] as u32;
    let world = lw_ext(c, gp_at(gp, GP_WORLD));
    let game = lw_ext(c, (world as u32).wrapping_add(APP_GAME));
    let view_man = c.read_object::<GameModule, _>(game as u32, |g| g.view_man);
    let view = sx(current_view(c, view_man));
    let own_view = lw_ext(c, this.wrapping_add(TM_RIDER));
    if own_view != view {
        return Ok(());
    }

    let _ = crate::boardtrailfx_5::call_transition_effect_update_screen_rect(c)?;
    let on = c.bus.read32(this.wrapping_add(TM_ACTIVE));
    let ctx = c.bus.read32(gp_at(gp, GP_EFFECT_CONTEXT));
    if on == 0 {
        return Ok(());
    }

    let time = rd_fpu(c, this.wrapping_add(TM_TIME));
    let pending = c.bus.read32(this.wrapping_add(TM_PENDING));
    if pending != 0 {
        let fade_in = rd_fpu(c, this.wrapping_add(TM_FADE_IN));
        let hold = rd_fpu(c, this.wrapping_add(TM_HOLD));
        let sum = fade_in + hold;
        if sum.le(time) {
            call_ctx_slot(c, ctx, SLOT_PENDING_REF, &[this.wrapping_add(TM_REF)])?;
            c.bus.write32(this.wrapping_add(TM_PENDING), 0);
        }
    }

    let o1 = c.bus.read32(this.wrapping_add(TM_FADE_O1));
    let o;
    let amount;
    if o1 == 0 {
        let hold = rd_fpu(c, this.wrapping_add(TM_HOLD));
        let fade_out = rd_fpu(c, this.wrapping_add(TM_FADE_OUT));
        let diff = time - hold;
        o = c.bus.read32(this.wrapping_add(TM_FADE_O2));
        let q = diff.div(fade_out);
        amount = FpuF32::ONE - q;
    } else {
        let fade_in = rd_fpu(c, this.wrapping_add(TM_FADE_IN));
        if time.lt(fade_in) {
            o = o1;
            amount = time.div(fade_in);
        } else {
            let o2 = c.bus.read32(this.wrapping_add(TM_FADE_O2));
            if o2 != 0 {
                let hold = rd_fpu(c, this.wrapping_add(TM_HOLD));
                let sum = fade_in + hold;
                if time.lt(sum) {
                    o = o1;
                    amount = FpuF32::ONE;
                } else {
                    let diff = time - sum;
                    let fade_out = rd_fpu(c, this.wrapping_add(TM_FADE_OUT));
                    o = o2;
                    let q = diff.div(fade_out);
                    amount = FpuF32::ONE - q;
                }
            } else {
                o = o1;
                amount = time.div(fade_in);
            }
        }
    }

    let clamped = if FpuF32::ZERO.le(amount) {
        amount.min(FpuF32::ONE)
    } else {
        FpuF32::ZERO
    };

    let threshold = rd_fpu(c, gp_at(gp, GP_OPAQUE_THRESHOLD));
    if threshold.le(clamped) {
        let _ = gcall(c, WORLD_PAINTER_QUERY_RESET_ALL, [])?;
    }

    // Push a copy of the top render state and advance the stack pointer.
    let top = c.bus.read32(ctx.wrapping_add(CTX_TOP));
    copy_render_state(c, top);
    let nt = c.bus.read32(ctx.wrapping_add(CTX_TOP));
    c.bus
        .write32(ctx.wrapping_add(CTX_TOP), sx(nt.wrapping_add(0x14)) as u32);

    call_ctx_slot(c, ctx, SLOT_PUSH_STATE, &[])?;
    call_ctx_slot(c, ctx, SLOT_STATE_B, &[])?;
    call_ctx_slot(c, ctx, SLOT_STATE_C, &[])?;

    c.f[12] = 0;
    c.f[13] = 0;
    c.f[14] = 0x4420_0000;
    c.f[15] = 0x43f0_0000;
    c.f[16] = 0;
    c.f[17] = 0x3f80_0000;
    call_ctx_slot(c, ctx, SLOT_SCREEN_SETUP, &[])?;

    // Blend, mask and draw settings of the newly pushed state.
    let top = c.bus.read32(ctx.wrapping_add(CTX_TOP));
    let v = c.bus.read32(top.wrapping_add(8));
    c.bus
        .write32(top.wrapping_add(8), (v & 0xffff_fc1f) | 0x100);

    let top = c.bus.read32(ctx.wrapping_add(CTX_TOP));
    let v = c.bus.read32(top.wrapping_add(4));
    c.bus
        .write32(top.wrapping_add(4), (v & 0xffbf_ffff) | 0x0040_0000);

    let top = c.bus.read32(ctx.wrapping_add(CTX_TOP));
    let v = c.bus.read32(top.wrapping_add(4));
    c.bus
        .write32(top.wrapping_add(4), (v & 0xfe7f_ffff) | 0x0100_0000);

    let top = c.bus.read32(ctx.wrapping_add(CTX_TOP));
    let v = c.bus.read32(top.wrapping_add(4));
    c.bus.write32(top.wrapping_add(4), v & 0xffcf_ffff);

    let top = c.bus.read32(ctx.wrapping_add(CTX_TOP));
    let v = c.bus.read32(top.wrapping_add(4));
    c.bus
        .write32(top.wrapping_add(4), (v & 0xfff0_0fff) | 0x0001_4000);

    let top = c.bus.read32(ctx.wrapping_add(CTX_TOP));
    let v = c.bus.read32(top.wrapping_add(4));
    c.bus.write32(top.wrapping_add(4), (v & 0xffff_ff83) | 0x14);

    let top = c.bus.read32(ctx.wrapping_add(CTX_TOP));
    let v = c.bus.read32(top);
    c.bus.write32(top, v | 0xc);

    let top = c.bus.read32(ctx.wrapping_add(CTX_TOP));
    let v = c.bus.read32(top.wrapping_add(4));
    c.bus.write32(top.wrapping_add(4), (v & 0xffff_fffc) | 0x2);

    let top = c.bus.read32(ctx.wrapping_add(CTX_TOP));
    let v = c.bus.read32(top.wrapping_add(8));
    c.bus.write32(top.wrapping_add(8), v & 0xe000_03ff);

    let use_tex = c.bus.read32(this.wrapping_add(TM_USE_TEX));
    if use_tex == 0 {
        let top = c.bus.read32(ctx.wrapping_add(CTX_TOP));
        c.bus.write16(top.wrapping_add(0x10), 0xffff);
    } else {
        let tex = c.bus.read32(this.wrapping_add(TM_TEX));
        let top = c.bus.read32(ctx.wrapping_add(CTX_TOP));
        c.bus.write16(top.wrapping_add(0x10), tex as u16);
    }

    let use_tex = c.bus.read32(this.wrapping_add(TM_USE_TEX));
    let vt;
    let is_ctx;
    if use_tex == 0 {
        vt = c.bus.read32(o);
        is_ctx = false;
    } else {
        let pending = c.bus.read32(this.wrapping_add(TM_PENDING));
        if pending != 0 {
            vt = c.bus.read32(ctx.wrapping_add(CTX_VTABLE));
            is_ctx = true;
        } else {
            vt = c.bus.read32(o);
            is_ctx = false;
        }
    }
    if !is_ctx {
        c.f[12] = clamped.0;
        let delta = lh_ext16(c.bus.read16(vt.wrapping_add(SLOT_FADE_DRAW)));
        let func = c.bus.read32(vt.wrapping_add(SLOT_FADE_DRAW + 4));
        let obj_this = o.wrapping_add(delta);
        let _ = gcall(c, func, [obj_this])?;
    }

    call_ctx_slot(c, ctx, SLOT_POP_STATE_FIRST, &[])?;
    call_ctx_slot(c, ctx, SLOT_POP_STATE_SECOND, &[])?;
    let top = c.bus.read32(ctx.wrapping_add(CTX_TOP));
    c.bus
        .write32(ctx.wrapping_add(CTX_TOP), sx(top.wrapping_sub(0x14)) as u32);
    Ok(())
}

// --- cTransitionMan_ScriptActivate (0x2e4b98). -------------------------------------------------

/// `void cTransitionMan_ScriptActivate(this)` (0x2e4b98): activate the
/// script object, look up the transition targets and start either a captured
/// (type 7) or a full transition; then copy the level word into `time`.
pub fn c_transition_man_script_activate(c: &mut Cpu, this: u64) -> R<u64> {
    let this_lo = this as u32;
    let script_lo = this_lo.wrapping_add(TM_SCRIPT_OBJ);
    let _ = call_full(c, SCRIPT_OBJ_ACTIVATE, [sx(script_lo), 0, 0, 0, 0, 0, 0, 0])?;

    let start_type = lw_ext(c, this_lo.wrapping_add(TM_START_TYPE));
    let captured = start_type == 7;
    let gp = c.g[GP][0] as u32;
    let global = lw_ext(c, gp_at(gp, GP_TRANSITION_CONTEXT));

    let last = if !captured {
        let arg2 = lw_ext(c, this_lo.wrapping_add(TM_START_ARG2));
        let r1 = call_full(
            c,
            SCRIPT_GET_TRANSITION_TARGET,
            [global, start_type, arg2, 0, 0, 0, 0, 0],
        )?;
        let gp = c.g[GP][0] as u32;
        let global = lw_ext(c, gp_at(gp, GP_TRANSITION_CONTEXT));
        let arg1b = lw_ext(c, this_lo.wrapping_add(TM_START_TYPE));
        let arg2b = lw_ext(c, this_lo.wrapping_add(TM_START_ARG2));
        let r2 = call_full(
            c,
            SCRIPT_GET_TRANSITION_TARGET,
            [global, arg1b, arg2b, 0, 0, 0, 0, 0],
        )?;
        let f12 = rd_fpu(c, this_lo.wrapping_add(TM_START_F12));
        let f13 = rd_fpu(c, this_lo.wrapping_add(TM_START_F13));
        let f14 = rd_fpu(c, this_lo.wrapping_add(TM_START_F14));
        c.f[12] = f12.0;
        c.f[13] = f13.0;
        c.f[14] = f14.0;
        call_full(c, TRANSITION_MAN_START, [this, 2, r1, r2, 0, 0, 0, 0])?
    } else {
        let arg2 = lw_ext(c, this_lo.wrapping_add(TM_START_ARG2));
        let r = call_full(
            c,
            SCRIPT_GET_TRANSITION_TARGET,
            [global, 7, arg2, 0, 0, 0, 0, 0],
        )?;
        let f12 = rd_fpu(c, this_lo.wrapping_add(TM_START_F12));
        c.f[12] = f12.0;
        call_full(
            c,
            TRANSITION_MAN_START_CAPTURED,
            [this, 2, r, 0, 0, 0, 0, 0],
        )?
    };

    let level = c.bus.read32(this_lo.wrapping_add(TM_START_LEVEL));
    c.f[0] = level;
    c.bus
        .write32(this_lo.wrapping_add(TM_SCRIPT_LEVEL_OUT), level);
    Ok(last)
}

// --- cTransitionMan_ScriptDeactivate (0x2e4c60). -----------------------------------------------

/// `void cTransitionMan_ScriptDeactivate(this)` (0x2e4c60): deactivate the
/// script object at `this+0x10`, then stop the transition.
pub fn c_transition_man_script_deactivate(c: &mut Cpu, this: u64) -> R<u64> {
    let this_lo = this as u32;
    let script_lo = this_lo.wrapping_add(TM_SCRIPT_OBJ);
    let _ = call_full(
        c,
        SCRIPT_OBJ_DEACTIVATE,
        [sx(script_lo), 0, 0, 0, 0, 0, 0, 0],
    )?;
    call_full(c, TRANSITION_MAN_STOP, [this, 0, 0, 0, 0, 0, 0, 0])
}

// --- cTransitionMan_ScriptIsRunning (0x2e4c90). ------------------------------------------------

/// `int cTransitionMan_ScriptIsRunning(this)` (0x2e4c90): a script is running
/// when the script pointer at `+0x60` and its step counter at `+0x64` are set.
pub fn c_transition_man_script_is_running(c: &mut Cpu, this: u32) -> u64 {
    if c.bus.read32(this.wrapping_add(TM_SCRIPT_STATE)) != 0
        && c.bus.read32(this.wrapping_add(TM_SCRIPT_STEP)) != 0
    {
        1
    } else {
        0
    }
}

// --- cTransitionMan_ResetEffectPool (0x2e4cb0). ------------------------------------------------

/// `void cTransitionMan_ResetEffectPool()` (0x2e4cb0): clear the four global
/// transition-effect data slots from the last to the first.
pub fn c_transition_man_reset_effect_pool(c: &mut Cpu) -> u64 {
    for i in 0..EFFECT_POOL_COUNT {
        let a = EFFECT_POOL_DATA.wrapping_add(4 * (EFFECT_POOL_COUNT - 1 - i));
        c.bus.write32(a, 0);
    }
    // Leftover `v0` of the old loop (base-4 after the last decrement).
    (EFFECT_POOL_DATA.wrapping_sub(4)) as u64
}

// --- TransitionEffect_FreeData (0x2e4d30). -----------------------------------------------------

/// `void TransitionEffect_FreeData(void* p)` (0x2e4d30): when `p` is exactly
/// one of the four transition-effect buffers, clear that buffer's data slot.
pub fn transition_effect_free_data(c: &mut Cpu, p: u64) {
    if p == 0 {
        return;
    }
    for i in 0..EFFECT_POOL_COUNT {
        let entry = EFFECT_POOL_TABLE.wrapping_add(EFFECT_POOL_STRIDE * i);
        if p == entry as u64 {
            c.bus.write32(EFFECT_POOL_DATA.wrapping_add(4 * i), 0);
            return;
        }
    }
}

// --- TransitionEffect_ctor (0x2e4d70). ---------------------------------------------------------

/// `void TransitionEffect_ctor(this)` (0x2e4d70): install the `cTransitionObj`
/// vtable and return the object.
pub fn transition_effect_ctor(c: &mut Cpu, this: u64) -> u64 {
    c.bus.write32(this as u32, TRANSITION_OBJ_VTABLE);
    this
}

// --- SnowBox_ctor (0x2e4d88). ------------------------------------------------------------------

/// `SnowBox* SnowBox_ctor(self, a1, a2, f12..f15)` (0x2e4d88): initialise
/// the snow box, seed three random values, copy the identity matrix and
/// scale its first three rows by `*(self+0xc)`, then store the unit vector.
pub fn snow_box_ctor(
    c: &mut Cpu,
    this: u64,
    a1: u64,
    a2: u64,
    f12: FpuF32,
    f13: FpuF32,
    f14: FpuF32,
    f15: FpuF32,
) -> R<u64> {
    let obj = this as u32;
    let one = 0x3f80_0000u32;

    {
        let b = c.object::<SnowBox>(obj);
        b.flake_count = 0;
        b.speed = 0;
        b.pos = [0, 0, 0, one];
        b.vel = [0; 4];
        b.prev_vel = [0; 4];
        b.timer = 0;
        b.period = 0;
        b.colour_yzw = [one; 3];
        b.view = a1 as u32;
        b.mode = a2 as u32;
        b.size = f12.0;
        b.param = f13.0;
        b.colour_x = f14.0;
        b.wind_scale = f15.0;
        b.armed = 1;
    }

    for i in 0..3 {
        let r = ssx3_game_bx::bxrandom::call_rand_next_main(c)?;
        c.object::<SnowBox>(obj).seeds[i] = r as u32;
    }

    let mut base = [[VuF32::ZERO; 4]; 4];
    for row in 0..4 {
        for lane in 0..4 {
            let a = IDENTITY_MATRIX.wrapping_add(4 * (4 * row + lane) as u32);
            base[row][lane] = VuF32(c.bus.read32(a));
        }
    }
    let scale = VuF32(c.read_object::<SnowBox, _>(obj, |b| b.size));
    let mut scaled = [[VuF32::ZERO; 4]; 4];
    for row in 0..4 {
        let s = if row < 3 { scale } else { VuF32::ONE };
        for lane in 0..4 {
            scaled[row][lane] = base[row][lane] * s;
        }
    }
    {
        let b = c.object::<SnowBox>(obj);
        for row in 0..4 {
            for lane in 0..4 {
                b.matrix[4 * row + lane] = scaled[row][lane].0;
            }
        }
    }

    let as_vec = |row: [VuF32; 4]| Vec4 {
        x: row[0],
        y: row[1],
        z: row[2],
        w: row[3],
    };
    for row in 0..4 {
        vu0_scratch::set_vf(c, 1 + row, 0xf, as_vec(scaled[row]));
        vu0_scratch::set_vf(c, 8 + row, 0xf, as_vec(scaled[row]));
    }
    vu0_scratch::set_vf(c, 5, 0xf, as_vec(base[1]));
    vu0_scratch::set_vf(c, 6, 0xf, as_vec(base[2]));
    vu0_scratch::set_vf(c, 7, 0xf, as_vec(base[3]));

    c.object::<SnowBox>(obj).pos = [0, 0, 0, one];
    Ok(this)
}

// --- SnowBox_Reset (0x2e4f10). -----------------------------------------------------------------

/// `void SnowBox_Reset(this)` (0x2e4f10): clear the two particle-range words
/// and arm the box.
pub fn snow_box_reset(c: &mut Cpu, this: u32) -> u64 {
    let b = c.object::<SnowBox>(this);
    b.timer = 0;
    b.armed = 1;
    b.period = 0;
    1
}

// --- SnowBox_dtor (0x2e4f28). ------------------------------------------------------------------

/// `void SnowBox_dtor(this, flags)` (0x2e4f28): deleting destructor, which
/// frees the box through `operator delete` when `flags & 1` is set.
pub fn snow_box_dtor(c: &mut Cpu, this: u64, flags: u64) -> R<()> {
    let free = flags & 1;
    if free != 0 {
        call_full(c, OPERATOR_DELETE, [this, free, 0, 0, 0, 0, 0, 0])?;
    }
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

fn done_plain_u64(c: &mut Cpu, ra: u64, v: u64) {
    c.g[V0][0] = v;
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn done_fpu(c: &mut Cpu, ra: u64, v: FpuF32) {
    c.f[0] = v.0;
    c.g[RA][0] = ra;
    c.pc = ra as u32;
}

fn a_c_player_pulse_fx_reset(c: &mut Cpu) {
    adapt(c, e_c_player_pulse_fx_reset)
}

fn e_c_player_pulse_fx_reset(c: &mut Cpu, a: &Args) -> Done {
    c_player_pulse_fx_reset(c, a.w(0));
    Ok(Out::VOID)
}

fn a_c_transition_man_ctor(c: &mut Cpu) {
    adapt(c, e_c_transition_man_ctor)
}

fn e_c_transition_man_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(c_transition_man_ctor(c, a.d(0), a.d(1), a.d(2))?))
}

fn a_c_transition_man_dtor(c: &mut Cpu) {
    adapt(c, e_c_transition_man_dtor)
}

fn e_c_transition_man_dtor(c: &mut Cpu, a: &Args) -> Done {
    c_transition_man_dtor(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

fn a_c_transition_man_start_out(c: &mut Cpu) {
    adapt(c, e_c_transition_man_start_out)
}

fn e_c_transition_man_start_out(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(c_transition_man_start_out(
        c,
        a.d(0),
        a.d(1),
        a.d(2),
        a.f(0),
    )?))
}

fn a_c_transition_man_start_captured(c: &mut Cpu) {
    adapt(c, e_c_transition_man_start_captured)
}

fn e_c_transition_man_start_captured(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(c_transition_man_start_captured(
        c,
        a.d(0),
        a.d(1),
        a.d(2),
        a.d(3),
        a.f(0),
    )?))
}

fn a_c_transition_man_set_paused(c: &mut Cpu) {
    adapt(c, e_c_transition_man_set_paused)
}

fn e_c_transition_man_set_paused(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(c_transition_man_set_paused(c, a.w(0), a.d(1))))
}

fn a_c_transition_man_get_time_remaining(c: &mut Cpu) {
    adapt(c, e_c_transition_man_get_time_remaining)
}

fn e_c_transition_man_get_time_remaining(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::fpu(c_transition_man_get_time_remaining(c, a.w(0))))
}

fn a_c_transition_man_update(c: &mut Cpu) {
    adapt(c, e_c_transition_man_update)
}

fn e_c_transition_man_update(c: &mut Cpu, a: &Args) -> Done {
    c_transition_man_update(c, a.d(0))?;
    Ok(Out::VOID)
}

fn a_transition_man_render(c: &mut Cpu) {
    adapt(c, e_transition_man_render)
}

fn e_transition_man_render(c: &mut Cpu, a: &Args) -> Done {
    transition_man_render(c, a.w(0))?;
    Ok(Out::VOID)
}

fn a_c_transition_man_script_activate(c: &mut Cpu) {
    adapt(c, e_c_transition_man_script_activate)
}

fn e_c_transition_man_script_activate(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(c_transition_man_script_activate(c, a.d(0))?))
}

fn a_c_transition_man_script_deactivate(c: &mut Cpu) {
    adapt(c, e_c_transition_man_script_deactivate)
}

fn e_c_transition_man_script_deactivate(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(c_transition_man_script_deactivate(c, a.d(0))?))
}

fn a_c_transition_man_script_is_running(c: &mut Cpu) {
    adapt(c, e_c_transition_man_script_is_running)
}

fn e_c_transition_man_script_is_running(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(c_transition_man_script_is_running(c, a.w(0))))
}

fn a_c_transition_man_reset_effect_pool(c: &mut Cpu) {
    adapt(c, e_c_transition_man_reset_effect_pool)
}

fn e_c_transition_man_reset_effect_pool(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::raw(c_transition_man_reset_effect_pool(c)))
}

fn a_transition_effect_free_data(c: &mut Cpu) {
    adapt(c, e_transition_effect_free_data)
}

fn e_transition_effect_free_data(c: &mut Cpu, a: &Args) -> Done {
    transition_effect_free_data(c, a.d(0));
    Ok(Out::VOID)
}

fn a_transition_effect_ctor(c: &mut Cpu) {
    adapt(c, e_transition_effect_ctor)
}

fn e_transition_effect_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(transition_effect_ctor(c, a.d(0))))
}

fn a_snow_box_ctor(c: &mut Cpu) {
    adapt(c, e_snow_box_ctor)
}

fn e_snow_box_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(snow_box_ctor(
        c,
        a.d(0),
        a.d(1),
        a.d(2),
        a.f(0),
        a.f(1),
        a.f(2),
        a.f(3),
    )?))
}

fn a_snow_box_reset(c: &mut Cpu) {
    adapt(c, e_snow_box_reset)
}

fn e_snow_box_reset(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(snow_box_reset(c, a.w(0))))
}

fn a_snow_box_dtor(c: &mut Cpu) {
    adapt(c, e_snow_box_dtor)
}

fn e_snow_box_dtor(c: &mut Cpu, a: &Args) -> Done {
    snow_box_dtor(c, a.d(0), a.d(1))?;
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, adapter, name).
/// cTransitionMan_ResetEffectPool called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_c_transition_man_reset_effect_pool(
    c: &mut Cpu,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002e4cb0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_c_transition_man_reset_effect_pool)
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
        let v = c_transition_man_reset_effect_pool(c);
        done_plain_u64(c, ra, v);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// cTransitionMan_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_c_transition_man_ctor(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002e4228;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_c_transition_man_ctor)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
            0,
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
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = c_transition_man_ctor(
            c,
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
        );
        done_u64(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// TransitionEffect_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_transition_effect_ctor(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002e4d70;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_transition_effect_ctor)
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
        let v = transition_effect_ctor(c, ssx3_ee_rt::cpu::sx(x0));
        done_plain_u64(c, ra, v);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// cTransitionMan_SetPaused called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_c_transition_man_set_paused(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002e4638;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_c_transition_man_set_paused)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [x0 as u64, ssx3_ee_rt::cpu::sx(x1), 0, 0, 0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let v = c_transition_man_set_paused(c, x0, ssx3_ee_rt::cpu::sx(x1));
        done_plain_u64(c, ra, v);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// cTransitionMan_GetTimeRemaining called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_c_transition_man_get_time_remaining(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002e4678;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_c_transition_man_get_time_remaining)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0]);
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
        let v = c_transition_man_get_time_remaining(c, x0);
        done_fpu(c, ra, v);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// cTransitionMan_StartOut called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_c_transition_man_start_out(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    f0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002e44f0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_c_transition_man_start_out)
    {
        c.f[12] = f0;
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call = ssx3_game_base::ports::Direct::enter_f(
        AT,
        [
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
            0,
            0,
            0,
            0,
            0,
        ],
        [f0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.f[12] = f0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = c_transition_man_start_out(
            c,
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
            ssx3_game_base::ps2f::FpuF32(f0),
        );
        done_u64(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// cTransitionMan_StartCaptured called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_c_transition_man_start_captured(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    x3: u32,
    f0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002e4540;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_c_transition_man_start_captured)
    {
        c.f[12] = f0;
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2, x3]);
    }
    let _call = ssx3_game_base::ports::Direct::enter_f(
        AT,
        [
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
            ssx3_ee_rt::cpu::sx(x3),
            0,
            0,
            0,
            0,
        ],
        [f0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = ssx3_ee_rt::cpu::sx(x3);
    c.f[12] = f0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = c_transition_man_start_captured(
            c,
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
            ssx3_ee_rt::cpu::sx(x3),
            ssx3_game_base::ps2f::FpuF32(f0),
        );
        done_u64(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// SnowBox_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_snow_box_ctor(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
    f0: u32,
    f1: u32,
    f2: u32,
    f3: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002e4d88;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_snow_box_ctor)
    {
        c.f[12] = f0;
        c.f[13] = f1;
        c.f[14] = f2;
        c.f[15] = f3;
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call = ssx3_game_base::ports::Direct::enter_f(
        AT,
        [
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
            0,
            0,
            0,
            0,
            0,
        ],
        [f0, f1, f2, f3],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = ssx3_ee_rt::cpu::sx(x1);
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = ssx3_ee_rt::cpu::sx(x2);
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.f[12] = f0;
    c.f[13] = f1;
    c.f[14] = f2;
    c.f[15] = f3;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = snow_box_ctor(
            c,
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            ssx3_ee_rt::cpu::sx(x2),
            ssx3_game_base::ps2f::FpuF32(f0),
            ssx3_game_base::ps2f::FpuF32(f1),
            ssx3_game_base::ps2f::FpuF32(f2),
            ssx3_game_base::ps2f::FpuF32(f3),
        );
        done_u64(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x002e_3930,
        a_c_player_pulse_fx_reset,
        "cPlayerPulseFX_Reset",
    ),
    (0x002e_4228, a_c_transition_man_ctor, "cTransitionMan_ctor"),
    (0x002e_42d0, a_c_transition_man_dtor, "cTransitionMan_dtor"),
    (
        0x002e_44f0,
        a_c_transition_man_start_out,
        "cTransitionMan_StartOut",
    ),
    (
        0x002e_4540,
        a_c_transition_man_start_captured,
        "cTransitionMan_StartCaptured",
    ),
    (
        0x002e_4638,
        a_c_transition_man_set_paused,
        "cTransitionMan_SetPaused",
    ),
    (
        0x002e_4678,
        a_c_transition_man_get_time_remaining,
        "cTransitionMan_GetTimeRemaining",
    ),
    (
        0x002e_46c8,
        a_c_transition_man_update,
        "cTransitionMan_Update",
    ),
    (
        0x002e_47e8,
        a_transition_man_render,
        "cTransitionMan_Render",
    ),
    (
        0x002e_4b98,
        a_c_transition_man_script_activate,
        "cTransitionMan_ScriptActivate",
    ),
    (
        0x002e_4c60,
        a_c_transition_man_script_deactivate,
        "cTransitionMan_ScriptDeactivate",
    ),
    (
        0x002e_4c90,
        a_c_transition_man_script_is_running,
        "cTransitionMan_ScriptIsRunning",
    ),
    (
        0x002e_4cb0,
        a_c_transition_man_reset_effect_pool,
        "cTransitionMan_ResetEffectPool",
    ),
    (
        0x002e_4d30,
        a_transition_effect_free_data,
        "TransitionEffect_FreeData",
    ),
    (
        0x002e_4d70,
        a_transition_effect_ctor,
        "TransitionEffect_ctor",
    ),
    (0x002e_4d88, a_snow_box_ctor, "SnowBox_ctor"),
    (0x002e_4f10, a_snow_box_reset, "SnowBox_Reset"),
    (0x002e_4f28, a_snow_box_dtor, "SnowBox_dtor"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, FAKE, fall_back, hook};
    use crate::difftest::{DATA, Rng, adopt_stale, fill};

    /// This module's gate word and magic (`target/gate/native/n27/gates.tsv`
    /// row `boardwakefx_4`).
    const GATE: u32 = DATA + 0x3dc0;
    const MAGIC: u32 = 0x5e27_0014;

    // Private fixture range: DATA + 0x174_0000 .. DATA + 0x178_0000.
    const FIX: u32 = DATA + 0x174_0000;
    const RESULT: u32 = FIX;
    const CFG: u32 = FIX + 0x100;
    const JOURNAL: u32 = FIX + 0x300;
    const THIS: u32 = FIX + 0x1000;
    const WORLD: u32 = FIX + 0x2000;
    const WM: u32 = FIX + 0x2100;
    const RACE: u32 = FIX + 0x2200;
    const O1: u32 = FIX + 0x2300;
    const O2: u32 = FIX + 0x2400;
    const OBJ_VT1: u32 = FIX + 0x2500;
    const OBJ_VT2: u32 = FIX + 0x2600;
    const TOP: u32 = FIX + 0x3000;
    const COLOUR: u32 = FIX + 0x3100;
    const CLOCK: u32 = FIX + 0x3200;
    const CTX: u32 = FIX + 0x10_000;
    const VT: u32 = FIX + 0x20_000;

    // Configuration words in CFG (all 8-byte aligned where read with 64-bit).
    const CFG_GPCTOR_RET: u32 = 0x00;
    const CFG_SC_CTOR_RET: u32 = 0x08;
    const CFG_SC_CTOR2_RET: u32 = 0x10;
    const CFG_STOP_RET: u32 = 0x18;
    const CFG_START_RET: u32 = 0x20;
    const CFG_CAPTURED_RET: u32 = 0x28;
    const CFG_RECT_RET: u32 = 0x30;
    const CFG_PAINT_RET: u32 = 0x38;
    const CFG_DEL_RET: u32 = 0x40;
    const CFG_GPDTOR_RET: u32 = 0x48;
    const CFG_UNREG_RET: u32 = 0x50;
    const CFG_SDTOR_RET: u32 = 0x58;
    const CFG_VIRT_RET: u32 = 0x60;
    const CFG_BXRAND_VALUES: u32 = 0x68;
    const CFG_TARGET_VALUES: u32 = 0x78;
    const CFG_BXRAND_N: u32 = 0x88;
    const CFG_TARGET_N: u32 = 0x8c;
    const CFG_GPCTOR_UNWIND: u32 = 0x90;
    const CFG_SC_CTOR_UNWIND: u32 = 0x94;
    const CFG_SC_CTOR2_UNWIND: u32 = 0x98;
    const CFG_STOP_UNWIND: u32 = 0x9c;
    const CFG_START_UNWIND: u32 = 0xa0;
    const CFG_CAPTURED_UNWIND: u32 = 0xa4;
    const CFG_RECT_UNWIND: u32 = 0xa8;
    const CFG_PAINT_UNWIND: u32 = 0xac;
    const CFG_DEL_UNWIND: u32 = 0xb0;
    const CFG_GPDTOR_UNWIND: u32 = 0xb4;
    const CFG_UNREG_UNWIND: u32 = 0xb8;
    const CFG_SDTOR_UNWIND: u32 = 0xbc;
    const CFG_VIRT_UNWIND: u32 = 0xc0;
    const CFG_TARGET_UNWIND: u32 = 0xc4;

    const ENTRY_PULSE: u32 = 0x002e_3930;
    const ENTRY_CTOR: u32 = 0x002e_4228;
    const ENTRY_DTOR: u32 = 0x002e_42d0;
    const ENTRY_OUT: u32 = 0x002e_44f0;
    const ENTRY_CAPTURED: u32 = 0x002e_4540;
    const ENTRY_PAUSED: u32 = 0x002e_4638;
    const ENTRY_TIME: u32 = 0x002e_4678;
    const ENTRY_UPDATE: u32 = 0x002e_46c8;
    const ENTRY_RENDER: u32 = 0x002e_47e8;
    const ENTRY_ACTIVATE: u32 = 0x002e_4b98;
    const ENTRY_DEACTIVATE: u32 = 0x002e_4c60;
    const ENTRY_RUNNING: u32 = 0x002e_4c90;
    const ENTRY_RESET: u32 = 0x002e_4cb0;
    const ENTRY_FREE: u32 = 0x002e_4d30;
    const ENTRY_EFFECT_CTOR: u32 = 0x002e_4d70;
    const ENTRY_SNOW_CTOR: u32 = 0x002e_4d88;
    const ENTRY_SNOW_RESET: u32 = 0x002e_4f10;
    const ENTRY_SNOW_DTOR: u32 = 0x002e_4f28;

    // --- Gated fakes. -------------------------------------------------------------------------

    macro_rules! callee_fake {
        ($name:ident, $gen:path, $ret:expr, $unwind:expr $(,)?) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c);
                }
                c.g[V0][0] = c.bus.read64(CFG + $ret);
                if c.bus.read32(CFG + $unwind) != 0 {
                    c.pc = 0xdead_0000;
                } else {
                    c.pc = c.g[RA][0] as u32;
                }
            }
        };
    }

    callee_fake!(
        fake_transition_stop,
        ssx3_game_base::difftest::fakes::deleted_body,
        CFG_STOP_RET,
        CFG_STOP_UNWIND,
    );
    callee_fake!(
        fake_start_captured,
        ssx3_game_base::difftest::fakes::deleted_body,
        CFG_CAPTURED_RET,
        CFG_CAPTURED_UNWIND,
    );
    callee_fake!(
        fake_update_screen_rect,
        ssx3_game_base::difftest::fakes::deleted_body,
        CFG_RECT_RET,
        CFG_RECT_UNWIND,
    );
    callee_fake!(
        fake_world_painter,
        ssx3_game_base::difftest::fakes::deleted_body,
        CFG_PAINT_RET,
        CFG_PAINT_UNWIND,
    );
    callee_fake!(
        fake_operator_delete,
        ssx3_game_base::difftest::fakes::deleted_body,
        CFG_DEL_RET,
        CFG_DEL_UNWIND,
    );
    callee_fake!(
        fake_game_process_ctor,
        ssx3_game_base::difftest::fakes::deleted_body,
        CFG_GPCTOR_RET,
        CFG_GPCTOR_UNWIND,
    );
    callee_fake!(
        fake_game_process_dtor,
        ssx3_game_base::difftest::fakes::deleted_body,
        CFG_GPDTOR_RET,
        CFG_GPDTOR_UNWIND,
    );
    callee_fake!(
        fake_script_obj_ctor,
        ssx3_game_base::difftest::fakes::deleted_body,
        CFG_SC_CTOR_RET,
        CFG_SC_CTOR_UNWIND,
    );
    callee_fake!(
        fake_script_obj_ctor2,
        ssx3_game_base::difftest::fakes::deleted_body,
        CFG_SC_CTOR2_RET,
        CFG_SC_CTOR2_UNWIND,
    );
    callee_fake!(
        fake_script_obj_unregister,
        ssx3_game_base::difftest::fakes::deleted_body,
        CFG_UNREG_RET,
        CFG_UNREG_UNWIND,
    );
    callee_fake!(
        fake_script_obj_dtor,
        ssx3_game_base::difftest::fakes::deleted_body,
        CFG_SDTOR_RET,
        CFG_SDTOR_UNWIND,
    );

    fn fake_start(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        c.bus.write64(JOURNAL, c.g[T0][0]);
        c.bus.write64(JOURNAL + 8, c.g[T1][0]);
        c.bus.write32(JOURNAL + 16, c.f[14]);
        c.g[V0][0] = c.bus.read64(CFG + CFG_START_RET);
        if c.bus.read32(CFG + CFG_START_UNWIND) != 0 {
            c.pc = 0xdead_0000;
        } else {
            c.pc = c.g[RA][0] as u32;
        }
    }

    fn fake_virt(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        c.g[V0][0] = c.bus.read64(CFG + CFG_VIRT_RET);
        if c.bus.read32(CFG + CFG_VIRT_UNWIND) != 0 {
            c.pc = 0xdead_0000;
        } else {
            c.pc = c.g[RA][0] as u32;
        }
    }

    fn fake_get_target(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let n = c.bus.read32(CFG + CFG_TARGET_N);
        c.bus.write32(CFG + CFG_TARGET_N, n.wrapping_add(1));
        let idx = n % 2;
        c.g[V0][0] = c.bus.read64(CFG + CFG_TARGET_VALUES + 8 * idx);
        if c.bus.read32(CFG + CFG_TARGET_UNWIND) != 0 {
            c.pc = 0xdead_0000;
        } else {
            c.pc = c.g[RA][0] as u32;
        }
    }

    fn fake_bxrand(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let n = c.bus.read32(CFG + CFG_BXRAND_N);
        c.bus.write32(CFG + CFG_BXRAND_N, n.wrapping_add(1));
        let idx = n % 3;
        let v = c.bus.read32(CFG + CFG_BXRAND_VALUES + 4 * idx);
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    fn arm(c: &mut Cpu) {
        hook(0x002e_4578, fake_transition_stop);
        hook(0x002e_4370, fake_start);
        hook(0x002e_4540, fake_start_captured);
        hook(0x002e_b8f0, fake_update_screen_rect);
        hook(0x002c_03e8, fake_world_painter);
        hook(0x0031_77f0, fake_bxrand);
        hook(0x0031_7e50, fake_operator_delete);
        hook(0x0035_4648, fake_game_process_ctor);
        hook(0x0035_46c8, fake_game_process_dtor);
        hook(0x0028_2cd0, fake_script_obj_ctor);
        hook(0x0028_3298, fake_script_obj_ctor2);
        hook(0x0028_32d8, fake_script_obj_unregister);
        hook(0x0028_3228, fake_script_obj_dtor);
        hook(0x0027_a4a0, fake_get_target);
        hook(0x002e_4d70, fake_virt);
        c.bus.write32(GATE, MAGIC);
    }

    fn base(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.bus.write64(RESULT, 0);
        r
    }

    fn zero_cfg(c: &mut Cpu) {
        for i in 0..0x40u32 {
            c.bus.write32(CFG + 4 * i, 0);
        }
        for i in 0..0x10u32 {
            c.bus.write32(JOURNAL + 4 * i, 0);
        }
    }

    fn rand64(r: &mut Rng) -> u64 {
        ((r.next_u32() as u64) << 32) | r.next_u32() as u64
    }

    fn hi_this(v: u32, seed: u32) -> u64 {
        if seed % 3 == 0 {
            0xdead_beef_0000_0000u64 | v as u64
        } else {
            v as u64
        }
    }

    fn new_pulse(c: &mut Cpu) {
        a_c_player_pulse_fx_reset(c);
    }

    fn new_ctor(c: &mut Cpu) {
        a_c_transition_man_ctor(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn new_dtor(c: &mut Cpu) {
        a_c_transition_man_dtor(c);
    }

    fn new_start_out(c: &mut Cpu) {
        a_c_transition_man_start_out(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn new_start_captured(c: &mut Cpu) {
        a_c_transition_man_start_captured(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn new_set_paused(c: &mut Cpu) {
        a_c_transition_man_set_paused(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn new_time(c: &mut Cpu) {
        a_c_transition_man_get_time_remaining(c);
        c.bus.write32(RESULT, c.f[0]);
    }

    fn new_update(c: &mut Cpu) {
        a_c_transition_man_update(c);
    }

    fn new_render(c: &mut Cpu) {
        a_transition_man_render(c);
    }

    fn new_activate(c: &mut Cpu) {
        a_c_transition_man_script_activate(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn new_deactivate(c: &mut Cpu) {
        a_c_transition_man_script_deactivate(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn new_running(c: &mut Cpu) {
        a_c_transition_man_script_is_running(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn new_reset_pool(c: &mut Cpu) {
        a_c_transition_man_reset_effect_pool(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn new_free_data(c: &mut Cpu) {
        a_transition_effect_free_data(c);
    }

    fn new_effect_ctor(c: &mut Cpu) {
        a_transition_effect_ctor(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn new_snow_ctor(c: &mut Cpu) {
        a_snow_box_ctor(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn new_snow_reset(c: &mut Cpu) {
        a_snow_box_reset(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn new_snow_dtor(c: &mut Cpu) {
        a_snow_box_dtor(c);
    }

    // --- cPlayerPulseFX_Reset. -----------------------------------------------------------------
    // Straight-line leaf (no branches): the three vectors, the gp-relative
    // tint float read, the 16-byte aligned object offsets (seed % 4) and the flag
    // word, with high pointer garbage ignored.

    #[test]
    fn c_player_pulse_fx_reset_boundary() {
        fakes::boundary_mapped(
            new_pulse,
            16,
            &|c, seed| {
                let mut r = base(c, seed, ENTRY_PULSE);
                let gp = c.g[GP][0] as u32;
                let tint = gp_at(gp, GP_PULSE_TINT);
                c.bus.write32(tint, r.edge_f32());
                let obj = THIS + 0x10 * (seed % 4);
                fill(c, &mut r, THIS, 0x80 / 4);
                // Half the seeds: the part is typed (its block stale), as after RiderBase_ctor.
                if (seed / 4) % 2 == 1 {
                    adopt_stale::<ssx3_game_base::race::rider_handler::PlayerIndicatorFx>(c, obj);
                }
                c.g[A0][0] = hi_this(obj, seed);
                c.g[A1][0] = r.next_u32() as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- cTransitionMan_ctor. ------------------------------------------------------------------
    // Branches: straight-line with three gated callees; unwind at the process
    // ctor, script ctor and script-ctor-2 (early returns at each point), the
    // zero/a1=zero/high-garbage argument lanes, the vtable and cleared fields,
    // the real reset-pool writes and the returned whole self.

    #[test]
    fn c_transition_man_ctor_boundary() {
        fakes::boundary(new_ctor, 32, &|c, seed| {
            let mut r = base(c, seed, ENTRY_CTOR);
            arm(c);
            zero_cfg(c);
            fill(c, &mut r, THIS, 0x90 / 4);
            c.bus.write64(CFG + CFG_GPCTOR_RET, rand64(&mut r));
            c.bus.write64(CFG + CFG_SC_CTOR_RET, rand64(&mut r));
            c.bus.write64(CFG + CFG_SC_CTOR2_RET, rand64(&mut r));
            c.bus
                .write32(CFG + CFG_GPCTOR_UNWIND, (seed % 11 == 0) as u32);
            c.bus
                .write32(CFG + CFG_SC_CTOR_UNWIND, (seed % 11 == 1) as u32);
            c.bus
                .write32(CFG + CFG_SC_CTOR2_UNWIND, (seed % 11 == 2) as u32);
            c.g[A0][0] = hi_this(THIS, seed);
            c.g[A1][0] = if seed % 4 == 0 { 0 } else { rand64(&mut r) };
            c.g[A2][0] = rand64(&mut r);
            c.g[A3][0] = rand64(&mut r);
        });
    }

    // --- cTransitionMan_dtor. ------------------------------------------------------------------
    // Branches: effect flag (+0x7c) zero/nonzero (virtual slot-60 call with
    // varied signed delta and the ref argument), unwind at Stop, unregister,
    // script dtor and process dtor, whole self/flags forwarding.

    #[test]
    fn c_transition_man_dtor_boundary() {
        fakes::boundary(new_dtor, 24, &|c, seed| {
            let mut r = base(c, seed, ENTRY_DTOR);
            arm(c);
            zero_cfg(c);
            fill(c, &mut r, THIS, 0x90 / 4);
            fill(c, &mut r, VT, 0x220 / 4);
            let gp = c.g[GP][0] as u32;
            c.bus.write32(gp_at(gp, GP_EFFECT_CONTEXT), CTX);
            c.bus.write32(CTX.wrapping_add(CTX_VTABLE), VT);
            let delta: u16 = match seed % 5 {
                0 => 0,
                1 => 8,
                2 => (-8i16) as u16,
                3 => 0x7fff,
                _ => 0x8000,
            };
            c.bus.write16(VT + 0x1e0, delta);
            c.bus.write32(VT + 0x1e4, FAKE);
            if seed % 2 != 0 {
                c.bus.write32(THIS + TM_TICKS, 1 + r.next_u32() % 5);
            } else {
                c.bus.write32(THIS + TM_TICKS, 0);
            }
            c.bus.write64(CFG + CFG_STOP_RET, rand64(&mut r));
            c.bus.write64(CFG + CFG_UNREG_RET, rand64(&mut r));
            c.bus.write64(CFG + CFG_SDTOR_RET, rand64(&mut r));
            c.bus.write64(CFG + CFG_GPDTOR_RET, rand64(&mut r));
            c.bus
                .write32(CFG + CFG_STOP_UNWIND, (seed % 11 == 0) as u32);
            c.bus
                .write32(CFG + CFG_UNREG_UNWIND, (seed % 11 == 1) as u32);
            c.bus
                .write32(CFG + CFG_SDTOR_UNWIND, (seed % 11 == 2) as u32);
            c.bus
                .write32(CFG + CFG_GPDTOR_UNWIND, (seed % 11 == 3) as u32);
            c.g[A0][0] = hi_this(THIS, seed);
            let flags = if seed % 4 == 0 { 0u64 } else { rand64(&mut r) };
            c.g[A1][0] = flags;
            c.g[A2][0] = rand64(&mut r);
            c.g[A3][0] = rand64(&mut r);
        });
    }

    // --- cTransitionMan_StartOut. --------------------------------------------------------------
    // Branches: idle (+0x44 == 0) starts the transition with a3 = a2, zero
    // float pair, f14 from f12 and returns Start's whole v0; active records
    // the duration and target and returns 1; unwind at Start.

    #[test]
    fn c_transition_man_start_out_boundary() {
        fakes::boundary(new_start_out, 24, &|c, seed| {
            let mut r = base(c, seed, ENTRY_OUT);
            arm(c);
            zero_cfg(c);
            fill(c, &mut r, THIS, 0x90 / 4);
            c.bus.write64(CFG + CFG_START_RET, rand64(&mut r));
            c.bus
                .write32(CFG + CFG_START_UNWIND, (seed % 7 == 0) as u32);
            c.bus.write32(
                THIS + TM_ACTIVE,
                if seed % 2 == 0 {
                    0
                } else {
                    1 + r.next_u32() % 4
                },
            );
            c.g[A0][0] = hi_this(THIS, seed);
            c.g[A1][0] = rand64(&mut r);
            c.g[A2][0] = rand64(&mut r);
            c.g[A3][0] = rand64(&mut r);
            c.f[12] = r.edge_f32();
            c.f[13] = r.edge_f32();
            c.f[14] = r.edge_f32();
        });
    }

    // --- cTransitionMan_StartCaptured. ---------------------------------------------------------
    // Straight-line forwarder: a3 = a2, t0 = 1, t1 = caller a3, f12 = f13 = 0,
    // f14 = duration (journals t0/t1/f14 in RAM), whole v0 from Start, and
    // unwind at Start.

    #[test]
    fn c_transition_man_start_captured_boundary() {
        fakes::boundary(new_start_captured, 16, &|c, seed| {
            let mut r = base(c, seed, ENTRY_CAPTURED);
            arm(c);
            zero_cfg(c);
            c.bus.write64(CFG + CFG_START_RET, rand64(&mut r));
            c.bus
                .write32(CFG + CFG_START_UNWIND, (seed % 7 == 0) as u32);
            c.g[A0][0] = rand64(&mut r);
            c.g[A1][0] = rand64(&mut r);
            c.g[A2][0] = rand64(&mut r);
            c.g[A3][0] = rand64(&mut r);
            c.f[0] = r.edge_f32();
            c.f[12] = r.edge_f32();
            c.f[13] = r.edge_f32();
            c.f[14] = r.edge_f32();
        });
    }

    // --- cTransitionMan_SetPaused. -------------------------------------------------------------
    // Branches: inactive clears +0x40 and returns 0; active + paused increments
    // (whole 64-bit paused test, including high-only nonzero); active +
    // unpaused decrements unless zero (was-zero returns -1 without storing),
    // with signed count values.

    #[test]
    fn c_transition_man_set_paused_boundary() {
        fakes::boundary_mapped(
            new_set_paused,
            30,
            &|c, seed| {
                let mut r = base(c, seed, ENTRY_PAUSED);
                fill(c, &mut r, THIS, 0x60 / 4);
                c.bus
                    .write32(THIS + TM_ACTIVE, if seed % 3 == 0 { 0 } else { 1 });
                let count = match seed % 6 {
                    0 => 0u32,
                    1 => 1,
                    2 => 0xffff_ffff,
                    3 => 0x8000_0000,
                    4 => 0x7fff_ffff,
                    _ => r.next_u32(),
                };
                c.bus.write32(THIS + TM_PAUSED, count);
                let paused = match seed % 5 {
                    0 => 0u64,
                    1 => 1,
                    2 => 0x1_0000_0000u64,
                    3 => 0xffff_ffff_ffff_ffffu64,
                    _ => rand64(&mut r),
                };
                c.g[A0][0] = hi_this(THIS, seed);
                c.g[A1][0] = paused;
                c.g[A2][0] = r.next_u32() as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- cTransitionMan_GetTimeRemaining. ------------------------------------------------------
    // Branches: inactive returns 0.0f; active computes fadeIn + hold + fadeOut
    // - time in PS2 FPU order, returning 0.0f when the difference is below
    // zero (edge-case float bits cover both signs/denormals).

    #[test]
    fn c_transition_man_get_time_remaining_boundary() {
        fakes::boundary_mapped(
            new_time,
            24,
            &|c, seed| {
                let mut r = base(c, seed, ENTRY_TIME);
                fill(c, &mut r, THIS, 0x70 / 4);
                c.bus.write32(THIS + TM_TIME, r.edge_f32());
                c.bus.write32(THIS + TM_FADE_IN, r.edge_f32());
                c.bus.write32(THIS + TM_HOLD, r.edge_f32());
                c.bus.write32(THIS + TM_FADE_OUT, r.edge_f32());
                c.bus
                    .write32(THIS + TM_ACTIVE, if seed % 4 == 0 { 0 } else { 1 });
                c.g[A0][0] = hi_this(THIS, seed);
                c.g[A1][0] = r.next_u32() as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- cTransitionMan_Update. ----------------------------------------------------------------
    // Branches: ticks flag zero/nonzero; elapsed (clock slot result minus base)
    // below/at/above 3 (including negative and high-bit differences); the
    // slot-60 callback and its tick clear; active/paused early exits; mode
    // +0x18 <= 0 (colour pointer zero: frame-clock conversion/division, or
    // non-null: surface * weight sum) or > 0 (explicit position); stop when
    // total <= position; unwind at the clock callback and at Stop.

    #[test]
    fn c_transition_man_update_boundary() {
        fakes::boundary(new_update, 32, &|c, seed| {
            let mut r = base(c, seed, ENTRY_UPDATE);
            arm(c);
            zero_cfg(c);
            fill(c, &mut r, THIS, 0x90 / 4);
            fill(c, &mut r, VT, 0x3a0 / 4);
            let gp = c.g[GP][0] as u32;
            c.bus.write32(gp_at(gp, GP_EFFECT_CONTEXT), CTX);
            c.bus.write32(gp_at(gp, GP_FRAME_CLOCK), CLOCK);
            c.bus.write32(CTX.wrapping_add(CTX_VTABLE), VT);
            let delta: u16 = match seed % 5 {
                0 => 0,
                1 => 8,
                2 => (-8i16) as u16,
                3 => 0x7fff,
                _ => 0x8000,
            };
            c.bus.write16(VT + 0x390, delta);
            c.bus.write32(VT + 0x394, 0x002e_4d70);
            c.bus.write16(VT + 0x1e0, delta);
            c.bus.write32(VT + 0x1e4, FAKE);

            let mut ticks = seed & 1 != 0;
            let mut active = (seed >> 1) & 1 != 0;
            let mut paused = (seed >> 2) & 1 != 0;
            let ptr_zero = (seed >> 4) & 1 != 0;
            let mut stop = seed % 3 == 0;
            if seed % 16 == 0 {
                ticks = true;
            }
            if seed % 16 == 8 {
                ticks = false;
                active = true;
                paused = false;
                stop = true;
            }
            let base_word = r.next_u32();
            c.bus.write32(
                THIS + TM_TICKS,
                if ticks { 1 + r.next_u32() % 5 } else { 0 },
            );
            c.bus.write32(THIS + TM_CLOCK_BASE, base_word);
            c.bus.write32(THIS + TM_ACTIVE, active as u32);
            c.bus.write32(THIS + TM_PAUSED, if paused { 1 } else { 0 });
            let raw: u32 = if stop { 1 } else { 2 + (seed % 2) as u32 };
            c.bus.write32(CLOCK + FRAME_CLOCK_DENOM, raw);
            c.bus.write32(
                THIS + TM_MODE_18,
                if stop {
                    5
                } else {
                    match (seed >> 3) & 3 {
                        0 => 0,
                        1 => 5,
                        2 => 0xffff_ffff,
                        _ => r.next_u32(),
                    }
                },
            );
            c.bus
                .write32(THIS + TM_COLOUR_PTR, if ptr_zero { 0 } else { COLOUR });
            c.bus.write32(COLOUR, 0x3f00_0000);
            c.bus.write32(
                THIS + TM_START_LEVEL,
                if stop { 0x3f80_0000 } else { 0x3f00_0000 },
            );
            c.bus.write32(THIS + TM_TIME, 0);
            c.bus
                .write32(THIS + TM_FADE_IN, if stop { 0 } else { 0x3f80_0000 });
            c.bus.write32(THIS + TM_HOLD, 0);
            c.bus.write32(THIS + TM_FADE_OUT, 0);
            let d: u32 = match seed % 5 {
                0 => 0xffff_fffb, // -5
                1 => 0,
                2 => 2,
                3 => 3,
                _ => 10,
            };
            let now = base_word.wrapping_add(d);
            c.bus.write64(
                CFG + CFG_VIRT_RET,
                ((r.next_u32() as u64) << 32) | now as u64,
            );
            c.bus.write64(CFG + CFG_STOP_RET, rand64(&mut r));
            c.bus
                .write32(CFG + CFG_VIRT_UNWIND, (seed % 16 == 0) as u32);
            c.bus
                .write32(CFG + CFG_STOP_UNWIND, (seed % 16 == 8) as u32);
            c.g[A0][0] = hi_this(THIS, seed);
            c.g[A1][0] = r.next_u32() as u64;
        });
    }

    // --- cTransitionMan_Render. ----------------------------------------------------------------
    // Branches: rider mismatch early return; active zero early return; pending
    // reference reached/not reached (slot-61 call and clear); o1 = 0 or
    // nonzero with time < fadeIn, o2 zero/nonzero, hold, fade-out; clamp
    // negative and positive; opacity threshold true/false (world-painter
    // call); texture id from -1 or +0x6c; fade object on o1/o2 vt[2] or the
    // ctx-owned skip when useTex && pending; the pushed render state copy,
    // masks and stack pointer increment/decrement; unwind at the screen-rect
    // update and at the world-painter reset.

    #[test]
    fn c_transition_man_render_boundary() {
        fakes::boundary(new_render, 36, &|c, seed| {
            let mut r = base(c, seed, ENTRY_RENDER);
            arm(c);
            zero_cfg(c);
            fill(c, &mut r, THIS, 0x90 / 4);
            fill(c, &mut r, VT, 0x220 / 4);
            fill(c, &mut r, TOP, 0x40 / 4);
            let gp = c.g[GP][0] as u32;
            c.bus.write32(gp_at(gp, GP_WORLD), WORLD);
            c.bus.write32(gp_at(gp, GP_EFFECT_CONTEXT), CTX);
            let threshold = if seed % 3 == 0 { 0x7f7f_ffff } else { 0 };
            c.bus.write32(gp_at(gp, GP_OPAQUE_THRESHOLD), threshold);
            c.bus.write32(WORLD + 0x84, WM);
            c.bus.write32(WM + 0x84, RACE);
            let active_rider = 0x3333_4444u32;
            c.bus.write32(RACE + 0x14, active_rider);

            c.bus.write32(CTX.wrapping_add(CTX_VTABLE), VT);
            let top = TOP + 4 * (seed % 3) as u32;
            c.bus.write32(CTX.wrapping_add(CTX_TOP), top);

            for &off in &[0x1e8u32, 0xa8, 0xf8, 0x128, 0xd0, 0x100, 0xb0] {
                let delta: u16 = match ((off / 4) as usize + seed as usize) % 5 {
                    0 => 0,
                    1 => 8,
                    2 => (-8i16) as u16,
                    3 => 0x7fff,
                    _ => 0x8000,
                };
                c.bus.write16(VT + off, delta);
                c.bus.write32(VT + off + 4, FAKE);
            }
            c.bus.write32(O1, OBJ_VT1);
            c.bus.write32(O2, OBJ_VT2);
            for vt in [OBJ_VT1, OBJ_VT2] {
                for i in 0..0x20 / 4u32 {
                    c.bus.write32(vt + 4 * i, r.next_u32());
                }
                let delta: u16 = match seed % 4 {
                    0 => 0,
                    1 => 16,
                    2 => (-16i16) as u16,
                    _ => 0x7fff,
                };
                c.bus.write16(vt + 0x10, delta);
                c.bus.write32(vt + 0x14, FAKE);
            }
            fill(c, &mut r, O1 + 0x10, 0x20 / 4);
            fill(c, &mut r, O2 + 0x10, 0x20 / 4);

            let rider = if seed % 12 == 0 {
                0x5555_6666
            } else {
                active_rider
            };
            c.bus.write32(THIS + TM_RIDER, rider);
            let mut active = if seed % 12 == 1 { 0 } else { 1 };
            if seed % 12 == 0 {
                active = 1;
            }
            c.bus.write32(THIS + TM_ACTIVE, active);
            let mut o1 = 0u32;
            let mut o2 = O2;
            let mut pending = 0u32;
            let mut fade_in = 0x3f80_0000u32;
            let mut hold = 0x3f80_0000u32;
            let mut time = 0x3f80_0000u32;
            let mut fade_out = 0x3f80_0000u32;
            let mut use_tex = 1u32;
            match seed % 12 {
                1 => {
                    c.bus.write32(THIS + TM_ACTIVE, 0);
                }
                2 => {
                    pending = 1;
                    time = 0x4080_0000;
                    fade_in = 0x3f80_0000;
                    hold = 0x3f80_0000;
                    o1 = 0;
                    o2 = O2;
                    fade_out = 0x3f80_0000;
                    use_tex = 0;
                }
                3 => {
                    pending = 1;
                    time = 0;
                    fade_in = 0x3f80_0000;
                    hold = 0x3f80_0000;
                    o1 = 0;
                    o2 = O2;
                    fade_out = 0x4000_0000;
                    use_tex = 1;
                }
                4 => {
                    pending = 0;
                    o1 = O1;
                    fade_in = 0x4000_0000;
                    time = 0x3f80_0000;
                    o2 = O2;
                    use_tex = 1;
                }
                5 => {
                    pending = 0;
                    o1 = O1;
                    fade_in = 0x3f80_0000;
                    time = 0x4000_0000;
                    o2 = 0;
                    use_tex = 0;
                }
                6 => {
                    pending = 0;
                    o1 = O1;
                    o2 = O2;
                    fade_in = 0x3f80_0000;
                    hold = 0x4000_0000;
                    time = 0x4000_0000;
                    use_tex = 0;
                }
                7 => {
                    pending = 0;
                    o1 = O1;
                    o2 = O2;
                    fade_in = 0x3f80_0000;
                    hold = 0x3f80_0000;
                    time = 0x40a0_0000;
                    fade_out = 0x4000_0000;
                    use_tex = 1;
                }
                8 => {
                    pending = 0;
                    o1 = 0;
                    o2 = O2;
                    time = 0x3f80_0000;
                    hold = 0;
                    fade_out = 0x4000_0000;
                    use_tex = 1;
                }
                9 => {
                    pending = 1;
                    time = 0x4080_0000;
                    fade_in = 0x3f80_0000;
                    hold = 0x3f80_0000;
                    o1 = O1;
                    o2 = O2;
                    fade_out = 0x3f80_0000;
                    use_tex = 1;
                }
                10 => {
                    pending = 0;
                    o1 = O1;
                    o2 = O2;
                    fade_in = 0x3f80_0000;
                    hold = 0;
                    time = 0;
                    use_tex = 0;
                }
                11 => {
                    pending = 0;
                    o1 = O1;
                    o2 = O2;
                    fade_in = 0x3f80_0000;
                    hold = 0x3f80_0000;
                    time = 0x4000_0000;
                    fade_out = 0x4000_0000;
                    use_tex = 0;
                }
                _ => {}
            }
            c.bus.write32(THIS + TM_TIME, time);
            c.bus.write32(THIS + TM_FADE_O1, o1);
            c.bus.write32(THIS + TM_FADE_O2, o2);
            c.bus.write32(THIS + TM_FADE_IN, fade_in);
            c.bus.write32(THIS + TM_HOLD, hold);
            c.bus.write32(THIS + TM_FADE_OUT, fade_out);
            c.bus.write32(THIS + TM_PENDING, pending);
            c.bus.write32(THIS + TM_USE_TEX, use_tex);
            c.bus.write32(THIS + TM_TEX, r.next_u32());
            c.bus.write32(THIS + TM_REF, r.next_u32());

            c.bus.write64(CFG + CFG_RECT_RET, rand64(&mut r));
            c.bus.write64(CFG + CFG_PAINT_RET, rand64(&mut r));
            c.bus
                .write32(CFG + CFG_RECT_UNWIND, (seed % 19 == 0) as u32);
            c.bus
                .write32(CFG + CFG_PAINT_UNWIND, (seed % 23 == 0) as u32);
            // Half the seeds: the view manager is typed (its block stale).
            if seed >= 18 {
                adopt_stale::<ssx3_game_base::view_man::GameViewMan>(c, RACE);
            }
            c.g[A0][0] = hi_this(THIS, seed);
            c.g[A1][0] = rand64(&mut r);
            c.g[A2][0] = rand64(&mut r);
            c.g[A3][0] = rand64(&mut r);
            c.f[12] = r.edge_f32();
            c.f[13] = r.edge_f32();
        });
    }

    // --- cTransitionMan_ScriptActivate. --------------------------------------------------------
    // Branches: type != 7 starts a full transition after two GetTransitionTarget
    // lookups (first result in a2, second in a3, f12/f13/f14 from +0x34/+0x30/
    // +0x2c, t0/t1 zero); type == 7 starts a captured transition with one
    // lookup, a3 = 0 and f12 only; the activated word at +0x18, the global
    // context pointer reloaded after calls, the level copy to +0x48, and
    // unwind at the target lookup, Start and StartCaptured.

    #[test]
    fn c_transition_man_script_activate_boundary() {
        fakes::boundary(new_activate, 32, &|c, seed| {
            let mut r = base(c, seed, ENTRY_ACTIVATE);
            arm(c);
            zero_cfg(c);
            fill(c, &mut r, THIS, 0x60 / 4);
            let gp = c.g[GP][0] as u32;
            c.bus
                .write32(gp_at(gp, GP_TRANSITION_CONTEXT), r.next_u32());
            let captured = seed % 2 == 0;
            c.bus.write32(
                THIS + TM_START_TYPE,
                if captured { 7 } else { 1 + r.next_u32() % 12 },
            );
            c.bus.write32(THIS + TM_START_ARG2, r.next_u32());
            c.bus.write32(THIS + TM_START_F12, r.edge_f32());
            c.bus.write32(THIS + TM_START_F13, r.edge_f32());
            c.bus.write32(THIS + TM_START_F14, r.edge_f32());
            c.bus.write32(THIS + TM_START_LEVEL, r.edge_f32());
            c.bus.write64(CFG + CFG_TARGET_VALUES, rand64(&mut r));
            c.bus.write64(CFG + CFG_TARGET_VALUES + 8, rand64(&mut r));
            c.bus.write64(CFG + CFG_START_RET, rand64(&mut r));
            c.bus.write64(CFG + CFG_CAPTURED_RET, rand64(&mut r));
            c.bus
                .write32(CFG + CFG_TARGET_UNWIND, (seed % 11 == 0) as u32);
            c.bus
                .write32(CFG + CFG_START_UNWIND, (seed % 11 == 3) as u32);
            c.bus
                .write32(CFG + CFG_CAPTURED_UNWIND, (seed % 11 == 4) as u32);
            c.g[A0][0] = hi_this(THIS, seed);
            c.g[A1][0] = rand64(&mut r);
            c.g[A2][0] = rand64(&mut r);
            c.g[A3][0] = rand64(&mut r);
            c.f[12] = r.edge_f32();
            c.f[13] = r.edge_f32();
            c.f[14] = r.edge_f32();
        });
    }

    // --- cTransitionMan_ScriptDeactivate. ------------------------------------------------------
    // Straight-line: real ScriptObj_Deactivate at this+0x10 (decrements
    // +0x18), then Stop with the whole self; returns Stop's whole v0; unwind
    // at Stop.

    #[test]
    fn c_transition_man_script_deactivate_boundary() {
        fakes::boundary(new_deactivate, 16, &|c, seed| {
            let mut r = base(c, seed, ENTRY_DEACTIVATE);
            arm(c);
            zero_cfg(c);
            fill(c, &mut r, THIS, 0x60 / 4);
            c.bus.write64(CFG + CFG_STOP_RET, rand64(&mut r));
            c.bus.write32(CFG + CFG_STOP_UNWIND, (seed % 5 == 0) as u32);
            c.g[A0][0] = hi_this(THIS, seed);
            c.g[A1][0] = rand64(&mut r);
        });
    }

    // --- cTransitionMan_ScriptIsRunning. -------------------------------------------------------
    // Branches: +0x60 zero returns 0 without reading +0x64; +0x60 nonzero and
    // +0x64 zero/1/-1/high-bit/other returns 0/1; high pointer garbage ignored.

    #[test]
    fn c_transition_man_script_is_running_boundary() {
        fakes::boundary_mapped(
            new_running,
            24,
            &|c, seed| {
                let mut r = base(c, seed, ENTRY_RUNNING);
                fill(c, &mut r, THIS, 0x70 / 4);
                let ptr = if seed % 4 == 0 { 0 } else { r.next_u32() | 1 };
                c.bus.write32(THIS + TM_SCRIPT_STATE, ptr);
                let step = match seed % 8 {
                    0 | 1 => 0u32,
                    2 => 1,
                    3 => 0xffff_ffff,
                    4 => 0x8000_0000,
                    5 => 0x7fff_ffff,
                    _ => r.next_u32(),
                };
                c.bus.write32(THIS + TM_SCRIPT_STEP, step);
                c.g[A0][0] = hi_this(THIS, seed);
                c.g[A1][0] = r.next_u32() as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- cTransitionMan_ResetEffectPool. -------------------------------------------------------
    // Straight-line leaf: clears the four data slots at 0x0053885c..0x00538850
    // (neighbouring words stay), leaves the loop's final v0 (base - 4).

    #[test]
    fn c_transition_man_reset_effect_pool_boundary() {
        fakes::boundary_mapped(
            new_reset_pool,
            8,
            &|c, seed| {
                let mut r = base(c, seed, ENTRY_RESET);
                fill(c, &mut r, EFFECT_POOL_DATA - 8, 8);
                c.g[A0][0] = r.next_u32() as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- TransitionEffect_FreeData. ------------------------------------------------------------
    // Branches: null pointer returns; each of the four table entries matches
    // and clears its data slot; the same low address with high garbage and a
    // non-member address match nothing.

    #[test]
    fn c_transition_effect_free_data_boundary() {
        fakes::boundary_mapped(
            new_free_data,
            16,
            &|c, seed| {
                let mut r = base(c, seed, ENTRY_FREE);
                fill(c, &mut r, EFFECT_POOL_DATA, 4);
                let p: u64 = match seed % 8 {
                    0 => 0,
                    1 => EFFECT_POOL_TABLE as u64,
                    2 => (EFFECT_POOL_TABLE + EFFECT_POOL_STRIDE) as u64,
                    3 => (EFFECT_POOL_TABLE + 2 * EFFECT_POOL_STRIDE) as u64,
                    4 => (EFFECT_POOL_TABLE + 3 * EFFECT_POOL_STRIDE) as u64,
                    5 => (0xdead_beefu64 << 32) | (EFFECT_POOL_TABLE + EFFECT_POOL_STRIDE) as u64,
                    6 => 0x1234_5678,
                    _ => 1u64 << 32,
                };
                c.g[A0][0] = p;
                c.g[A1][0] = r.next_u32() as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- TransitionEffect_ctor. ----------------------------------------------------------------
    // Straight-line leaf: store the vtable at the low word of self and return
    // the whole incoming self.

    #[test]
    fn c_transition_effect_ctor_boundary() {
        fakes::boundary_mapped(
            new_effect_ctor,
            8,
            &|c, seed| {
                let mut r = base(c, seed, ENTRY_EFFECT_CTOR);
                fill(c, &mut r, THIS, 0x20 / 4);
                c.g[A0][0] = hi_this(THIS, seed);
                c.g[A1][0] = r.next_u32() as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- SnowBox_ctor. -------------------------------------------------------------------------
    // Straight-line with three BXrand calls (journalled sequence): all cleared
    // fields, the copied float words, the identity matrix copied from
    // D_004FF1A0 and VU-scaled by *(self+0xc) with the row3 = *1.0 lane, the
    // final unit vector at +0x20 and the returned whole self.

    #[test]
    fn c_snow_box_ctor_boundary() {
        fakes::boundary(new_snow_ctor, 16, &|c, seed| {
            let mut r = base(c, seed, ENTRY_SNOW_CTOR);
            arm(c);
            zero_cfg(c);
            fill(c, &mut r, THIS, 0xc0 / 4);
            adopt_stale::<SnowBox>(c, THIS);
            for i in 0..16u32 {
                c.bus.write32(IDENTITY_MATRIX + 4 * i, r.edge_f32());
            }
            for i in 0..3u32 {
                c.bus.write32(CFG + CFG_BXRAND_VALUES + 4 * i, r.next_u32());
            }
            c.g[A0][0] = hi_this(THIS, seed);
            c.g[A1][0] = rand64(&mut r);
            c.g[A2][0] = rand64(&mut r);
            c.g[A3][0] = rand64(&mut r);
            c.f[12] = r.edge_f32();
            c.f[13] = r.edge_f32();
            c.f[14] = r.edge_f32();
            c.f[15] = r.edge_f32();
        });
    }

    // --- SnowBox_Reset. ------------------------------------------------------------------------
    // Straight-line leaf: clears +0x90 and +0x94, arms +0xb0, returns 1.

    #[test]
    fn c_snow_box_reset_boundary() {
        fakes::boundary_mapped(
            new_snow_reset,
            8,
            &|c, seed| {
                let mut r = base(c, seed, ENTRY_SNOW_RESET);
                fill(c, &mut r, THIS, 0xc0 / 4);
                adopt_stale::<SnowBox>(c, THIS);
                c.g[A0][0] = hi_this(THIS, seed);
                c.g[A1][0] = r.next_u32() as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- SnowBox_dtor. -------------------------------------------------------------------------
    // Branches: flags bit 0 clear (no call, v0 untouched) and set (operator
    // delete called with whole self and flags&1); high flags garbage and
    // unwind at operator delete.

    #[test]
    fn c_snow_box_dtor_boundary() {
        fakes::boundary(new_snow_dtor, 24, &|c, seed| {
            let mut r = base(c, seed, ENTRY_SNOW_DTOR);
            arm(c);
            zero_cfg(c);
            fill(c, &mut r, THIS, 0x20 / 4);
            c.bus.write64(CFG + CFG_DEL_RET, rand64(&mut r));
            c.bus.write32(CFG + CFG_DEL_UNWIND, (seed % 7 == 0) as u32);
            c.g[A0][0] = hi_this(THIS, seed);
            let flags: u64 = match seed % 6 {
                0 => 0,
                1 => 1,
                2 => 3,
                3 => 0xffff_ffff_ffff_ffff,
                4 => 0xdead_beef_0000_0000,
                _ => rand64(&mut r),
            };
            c.g[A1][0] = flags;
            c.g[A2][0] = rand64(&mut r);
            c.g[A3][0] = rand64(&mut r);
        });
    }
}
