//! `boardwakefx_2` (visualfx), native (`docs/plans/single-loop.md`, cluster n27, list
//! `list-n27-visualfx-boardwakefx-2`): the board-wake strip render, the scatter-emit position
//! helper, the spray reset and the emitter reinitialisation.
//!
//! The wake object, the renderer's state stack and default state, the spray object, its emitter
//! records/data, the rider object and the GP random-state word stay in guest RAM at their real
//! layouts through the named offsets below. Calls into code that is still register-level (and
//! v-table slots a fixture points at real functions) go through `call_full`/`call_ptr` by address
//! with whole 64-bit argument lanes, so the call logs match the generated bodies'. The renderer
//! state copy keeps the old unaligned doubleword (`ldl`/`ldr` + `sdl`/`sdr`) order and the state
//! word bit updates re-read `stateTop` at each store; the reset stores its colour vector through
//! the old `sq` (16-byte aligned) address and the setup loop re-reads the emitter/data pointers
//! after every v-table call.
//!
//! Floats: `scatterEmitPosition` performs the PS2 scalar `abs.s`/`sub.s`/`mul.s`/`add.s`/`neg.s`
//! chain on [`FpuF32`] and its two `vmul`/`vadd` quad operations on [`VuF32`]; the render's
//! `sub.s`/`div.s`/`mul.s`/`c.le.s` chain is on [`FpuF32`] with the real 0.8 and 1.25 constants
//! (the fixture seeds 0.8 at `gp-0x3be8` for the generated twin).
//!
//! Held out of `TYPED` under Rule 4 (private guest-stack scratch written by a legacy callee and
//! passed on to another callee across calls; the old register-level bodies stay in `ssx3-game`):
//!
//! - `cDynamicSprayFX_UpdateEmitter3` (0x002dfe88): `cDynamicSprayFX_scatterEmitPosition`
//!   (0x002de398) writes the 16-byte emit position at `frame+0x00..0x0f`, and the same pointer is
//!   passed as the position (`a1`) to `cDynamicColourEmitter_update` (0x003717c0) in the emit
//!   branch. Frontier: the scatter-written 16-byte position vector at `frame+0x00..0x0f` (the
//!   velocity vector at `frame+0x20..0x2f` is typed-filled and lent to the update only).
//! - `cDynamicSprayFX_UpdateEmitter0` (0x002e0ee8): `cDynamicSprayFX_scatterEmitPosition`
//!   (0x002de398) writes the 16-byte emit position at `frame+0x00..0x0f`, and the same pointer is
//!   passed as the position (`a1`) to `cDynamicColourEmitter_update` (0x003717c0) in the emit
//!   branch. Frontier: the scatter-written 16-byte position vector at `frame+0x00..0x0f`.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, the old
//! VU0/FPU register and condition-bit leftovers, the old stack temporaries (the state copies are
//! written in the same order; the reset colour and scatter vectors are built in Rust), event
//! back-edge delivery timing (native code charges no cycles, so the 60 Hz boundary fixtures never
//! make an event due), and stale argument registers for callees that ignore them. Kernel
//! services: none.

use crate::abi::{arg, arg64, ret};
use crate::call::{call_ptr, Unwound, JOB_RA};
use crate::events::{deliver_event_here, event_due};
use crate::guest::Addr;
use crate::ps2f::{FpuF32, VuF32};
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;
type V4 = [VuF32; 4];

// --- Guest functions still called by address. --------------------------------------------------

/// `cDynamicSprayFX_ConfigureForRider(self)` (0x002e26b8).
const SPRAY_CONFIGURE_FOR_RIDER: u32 = 0x002e_26b8;
/// `cDynamicSprayFX_UpdateEmitterEnables(self)` (0x002e2550).
const SPRAY_UPDATE_EMITTER_ENABLES: u32 = 0x002e_2550;

// --- GP globals. -------------------------------------------------------------------------------

/// `gp + 0x1438`: `cRenderToggles_m_DisableBoardWake`.
const GP_DISABLE_WAKE: u32 = 0x1438;
/// `gp - 0x854`: `GrMan_boardwakefx` (the `cGfx` renderer object).
const GP_RENDERER: u32 = 0x854;
/// `gp + 0xa0c`: the spray random-state word.
const GP_RANDOM_STATE: u32 = 0xa0c;

// --- Renderer and wake layouts. ----------------------------------------------------------------

const GFX_STATE_TOP: u32 = 0xe84;
const GFX_FRAME: u32 = 0x1030;
const GFX_VTABLE: u32 = 0x10d8;
/// `cGfx` v-table slot `DrawStrip(verts, tex, first, max, n, a, da)`.
const VT_DRAW_STRIP: u32 = 0x2d0;
const VT_SLOT_FN: u32 = 4;
const STATE_BYTES: u32 = 0x14;
/// `sDrawState_s_defaultDrawState_DAB8` at 0x00501420.
const DEFAULT_STATE: u32 = 0x0050_1420;
/// The 0.8 fade limit the generated twin reads at `gp-0x3be8`.
const FADE_LIMIT: FpuF32 = FpuF32(0x3f4c_cccd);
const RENDER_K: FpuF32 = FpuF32(0x3fa0_0000); // 1.25

const WAKE_COUNT: u32 = 0x04;
const WAKE_FIRST: u32 = 0x08;
const WAKE_VERTS: u32 = 0x0c;
const WAKE_STRIP: u32 = 0x10;
const WAKE_TEX: u32 = 0xb4;
const WAKE_MAX: u32 = 0xb8;
const WAKE_LIFE: u32 = 0xbc;
const VERTEX_STRIDE: u32 = 0x70;
const VERTEX_AGE: u32 = 0x64;

/// Render-state word masks and values, in the generated twin's update order.
const RS_W0_CLEAR_2_3: u32 = 0xffff_fff3;
const RS_W4_CLEAR_22: u32 = 0xffbf_ffff;
const RS_W4_BIT_22: u32 = 0x0040_0000;
const RS_W4_CLEAR_23_24: u32 = 0xfe7f_ffff;
const RS_W4_CLEAR_20_21: u32 = 0xffcf_ffff;
const RS_W4_CLEAR_12_19: u32 = 0xfff0_0fff;
const RS_W4_12_VALUE: u32 = 0x0001_4000;
const RS_W4_CLEAR_0_1: u32 = 0xffff_fffc;
const RS_W4_0_VALUE: u32 = 2;
const RS_W8_CLEAR_10_28: u32 = 0xe000_03ff;
const RS_W8_CLEAR_5_9: u32 = 0xffff_fc1f;
const RS_W8_5_VALUE: u32 = 0xe0;
const RS_W4_CLEAR_2_6: u32 = 0xffff_ff83;
const RS_W4_2_VALUE: u32 = 0x14;

// --- Spray object and emitter layouts. ---------------------------------------------------------

/// `cDynamicSprayFX` fields.
const FX_OBJ: u32 = 0x00;
const FX_ZERO_04: u32 = 0x04;
const FX_ZERO_10: u32 = 0x10;
const FX_ZERO_1C: u32 = 0x1c;
const FX_EMITTERS: u32 = 0x28;
const FX_SPRAY_DATA: u32 = 0x2c;
const FX_BOARD_SIDE: u32 = 0x40;
const FX_BOARD_FORWARD: u32 = 0x50;
const FX_ZERO_74: u32 = 0x74;
const FX_ZERO_78: u32 = 0x78;
const FX_ZERO_80: u32 = 0x80;
const FX_COLOUR: u32 = 0x90;
const FX_ZERO_E0: u32 = 0xe0;
const FX_ALPHA: u32 = 0x120;
const FX_CONFIG_FLAG: u32 = 0x124;
const FX_LEAN_SIDE: u32 = 0x12c;
/// `self->obj + 0x870`: the rider mode word whose sign selects the configure flag.
const RIDER_MODE_WORD: u32 = 0x870;

/// `cDynamicSprayFX_SetupEmitters` fields and loop strides.
const SETUP_REINIT_FLAG: u32 = 0x60;
const EMITTER_RECORD_STRIDE: u32 = 0x210;
const EMITTER_DATA_STRIDE: u32 = 0xe8;
const EMITTER_VTABLE_AT_REC: u32 = 0x1f8;
const EMITTER_FLOAT_AT_REC: u32 = 0x58;
const EMITTER_SLOT: u32 = 0x18;
const EMITTER_SLOT_FN: u32 = 4;
const SETUP_LOOP_HEAD: u32 = 0x002d_f478;

// --- Helpers. ----------------------------------------------------------------------------------

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// A quadword (`lq`/`lqc2`: the low four address bits are ignored).
#[inline]
fn rdq(c: &mut Cpu, a: u32) -> V4 {
    let q = c.bus.read128(a);
    [
        VuF32(q as u32),
        VuF32((q >> 32) as u32),
        VuF32((q >> 64) as u32),
        VuF32((q >> 96) as u32),
    ]
}

/// A quadword store (`sq`/`sqc2`: the low four address bits are ignored).
#[inline]
fn wrq(c: &mut Cpu, a: u32, v: V4) {
    let q =
        (v[0].0 as u128) | (v[1].0 as u128) << 32 | (v[2].0 as u128) << 64 | (v[3].0 as u128) << 96;
    c.bus.write128(a, q);
}

#[inline]
fn vadd(a: V4, b: V4) -> V4 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2], a[3] + b[3]]
}

#[inline]
fn vscale(v: V4, s: VuF32) -> V4 {
    [v[0] * s, v[1] * s, v[2] * s, v[3] * s]
}

/// Copy a 0x14-byte render-state record, reads before writes (the old `ldl`/`ldr`/`lw`, then
/// `sdl`/`sdr`/`sw` order).
fn copy_state20(c: &mut Cpu, src: u32, dst: u32) {
    let lo = Addr(src).read_u64_unaligned(c);
    let hi = Addr(src.wrapping_add(8)).read_u64_unaligned(c);
    let word = c.lw(src.wrapping_add(0x10));
    Addr(dst).write_u64_unaligned(c, lo);
    Addr(dst.wrapping_add(8)).write_u64_unaligned(c, hi);
    c.sw(dst.wrapping_add(0x10), word);
}

// --- cBoardWakeFX_Render (0x002ddab8). ---------------------------------------------------------

/// `void cBoardWakeFX_Render(Wake* self)` (0x002ddab8): push a renderer state, copy the default
/// wake state into it, apply the wake strip's fixed state bits and texture, fade the newest
/// segment's alpha from its age, draw the strip through the renderer's virtual `DrawStrip` when
/// at least two segments remain, then pop the render state.
pub fn board_wake_fx_render(c: &mut Cpu, this: u32) -> R<()> {
    let gp = c.g[GP][0] as u32;
    let disable = c.lw(gp.wrapping_add(GP_DISABLE_WAKE));
    if disable != 0 {
        c.g[V0][0] = disable;
        return Ok(());
    }
    let count = c.lw(this.wrapping_add(WAKE_COUNT));
    if count == 0 {
        c.g[V0][0] = count;
        return Ok(());
    }

    // Push the current 20-byte render state to the next entry and advance stateTop.
    let gfx = c.lw(gp.wrapping_sub(GP_RENDERER)) as u32;
    let old_top = c.lw(gfx.wrapping_add(GFX_STATE_TOP)) as u32;
    copy_state20(c, old_top, old_top.wrapping_add(STATE_BYTES));
    let top_now = c.lw(gfx.wrapping_add(GFX_STATE_TOP));
    let new_top = sx((top_now as u32).wrapping_add(STATE_BYTES));
    c.sw(gfx.wrapping_add(GFX_STATE_TOP), new_top);

    // Copy the default wake state into the new entry (the generated twin re-reads the renderer).
    let gfx2 = c.lw(gp.wrapping_sub(GP_RENDERER)) as u32;
    let new_top2 = c.lw(gfx2.wrapping_add(GFX_STATE_TOP)) as u32;
    copy_state20(c, DEFAULT_STATE, new_top2);

    // Frame counter -> state+0x10 (low halfword), then the fixed state words.
    let gfx3 = c.lw(gp.wrapping_sub(GP_RENDERER)) as u32;
    let state = c.lw(gfx3.wrapping_add(GFX_STATE_TOP)) as u32;
    let frame = c.lw(gfx3.wrapping_add(GFX_FRAME));
    c.sh(state.wrapping_add(0x10), frame);

    let gfx_t3 = c.lw(gp.wrapping_sub(GP_RENDERER)) as u32;
    let patch = |c: &mut Cpu, off: u32, clear: u32, set: u32| {
        let top = c.lw(gfx_t3.wrapping_add(GFX_STATE_TOP)) as u32;
        let w = c.lw(top.wrapping_add(off)) as u32;
        c.sw(top.wrapping_add(off), (w & clear | set) as u64);
    };
    patch(c, 0, RS_W0_CLEAR_2_3, 0);
    patch(c, 4, RS_W4_CLEAR_22, RS_W4_BIT_22);
    patch(c, 4, RS_W4_CLEAR_23_24, 0);
    patch(c, 4, RS_W4_CLEAR_20_21, 0);
    patch(c, 4, RS_W4_CLEAR_12_19, RS_W4_12_VALUE);
    patch(c, 4, RS_W4_CLEAR_0_1, RS_W4_0_VALUE);
    patch(c, 8, RS_W8_CLEAR_10_28, 0);
    patch(c, 8, RS_W8_CLEAR_5_9, RS_W8_5_VALUE);
    patch(c, 4, RS_W4_CLEAR_2_6, RS_W4_2_VALUE);

    // Segment count/fade arithmetic.
    let count_raw = count; // T1
    let first_raw = c.lw(this.wrapping_add(WAKE_FIRST));
    let first = first_raw as u32;
    let max_raw = c.lw(this.wrapping_add(WAKE_MAX));
    let max = max_raw as u32;
    let last_minus_one = first.wrapping_add(count_raw as u32).wrapping_sub(1);
    let (_, remainder) = crate::abi::div(c, last_minus_one, max);
    let over = sx((count_raw as u32).wrapping_add(2).wrapping_sub(max));
    let over_lt_one = (over as i64) < 1;
    let draw = sx((count_raw as u32).wrapping_sub(over as u32));
    let verts = c.lw(this.wrapping_add(WAKE_VERTS)) as u32;
    let record = verts.wrapping_add(remainder.wrapping_mul(VERTEX_STRIDE));
    let life = FpuF32(c.lw(this.wrapping_add(WAKE_LIFE)) as u32);
    let age = FpuF32(c.lw(record.wrapping_add(VERTEX_AGE)) as u32);
    let ratio = (life - age).div(life);
    let alpha = if ratio.le(FADE_LIMIT) {
        ratio * RENDER_K
    } else {
        FpuF32::ONE
    };
    let draw_final: u64 = if over_lt_one { count_raw } else { draw };
    let few = (draw_final as i64) < 2;
    let da = (alpha - RENDER_K).div(FpuF32::from_i32(count_raw as u32 as i32));

    // Draw the strip (using the v-table snapshot from before the few check, and the fresh
    // renderer pointer for the pop, as the generated twin does).
    let mut gfx_v1 = c.lw(gp.wrapping_sub(GP_RENDERER)) as u32;
    if !few {
        let vt = c.lw(gfx_t3.wrapping_add(GFX_VTABLE)) as u32;
        let delta = c.lh(vt.wrapping_add(VT_DRAW_STRIP)) as u32;
        let func = c.lw(vt.wrapping_add(VT_DRAW_STRIP + VT_SLOT_FN)) as u32;
        let call_this = sx(gfx_t3.wrapping_add(delta));
        let strip = sx(this.wrapping_add(WAKE_STRIP));
        let tex = c.lw(this.wrapping_add(WAKE_TEX));
        c.f[12] = RENDER_K.0;
        c.f[13] = da.0;
        call_full(
            c,
            func,
            [call_this, strip, tex, first_raw, max_raw, draw_final, 0, 0],
        )?;
        gfx_v1 = c.lw(gp.wrapping_sub(GP_RENDERER)) as u32;
    }

    let top = c.lw(gfx_v1.wrapping_add(GFX_STATE_TOP)) as u32;
    let popped = sx(top.wrapping_sub(STATE_BYTES));
    c.sw(gfx_v1.wrapping_add(GFX_STATE_TOP), popped);
    c.g[V0][0] = popped;
    Ok(())
}

// --- cDynamicSprayFX_AddRandomVelocity (0x002de398, scatterEmitPosition). ----------------------

/// `void cDynamicSprayFX_scatterEmitPosition(SprayFX* self, Vec4* out)` (0x002de398): add two
/// random vectors to `*out` — one along `self+0x50` scaled by the lean side and a random spread,
/// one along `self+0x40` scaled by `rand * 20 - 10`, each advancing the GP random state.
pub fn scatter_emit_position(c: &mut Cpu, this: u32, out: u32) {
    let gp = c.g[GP][0] as u32;
    let state_at = gp.wrapping_add(GP_RANDOM_STATE);
    let state0 = c.lw(state_at) as u32;
    let bias = FpuF32(c.lw(this.wrapping_add(FX_LEAN_SIDE)) as u32);

    let next1 =
        (state0.wrapping_mul(0x0001_8fcd).wrapping_add(0x00e9_507c) & 0x007f_ffff) | 0x3f80_0000;
    let v55 = FpuF32(0x425c_0000);
    let spread = (FpuF32::ONE - bias.abs()) * v55;
    let lo = -spread;
    let biased = bias * v55;
    c.sw(state_at, next1 as u64);
    let rand0 = FpuF32(next1) - FpuF32::ONE;
    let mid = lo + (spread - lo) * rand0;
    let scale1 = biased + mid;
    let forward = rdq(c, this.wrapping_add(FX_BOARD_FORWARD));
    let scaled1 = vscale(forward, VuF32(scale1.0));
    let out1 = vadd(rdq(c, out), scaled1);
    wrq(c, out, out1);

    let state1 = c.lw(state_at) as u32;
    let next2 =
        (state1.wrapping_mul(0x0001_8fcd).wrapping_add(0x00e9_507c) & 0x007f_ffff) | 0x3f80_0000;
    c.sw(state_at, next2 as u64);
    let rand1 = FpuF32(next2) - FpuF32::ONE;
    let scale2 = rand1 * FpuF32(0x41a0_0000) + FpuF32(0xc120_0000);
    let side = rdq(c, this.wrapping_add(FX_BOARD_SIDE));
    let scaled2 = vscale(side, VuF32(scale2.0));
    let cur = rdq(c, out);
    wrq(c, out, vadd(cur, scaled2));

    // The old body leaves the scaled second vector in g[V0] (via `lq 2, sp+0x10`) and the
    // sign-extended scale in g[V1] (via `mfc1 3, f0`).
    c.g[V0][0] = (scaled2[0].0 as u64) | ((scaled2[1].0 as u64) << 32);
    c.g[V1][0] = sx(scale2.0);
}

// --- cDynamicSprayFX_Reset (0x002df3b0). -------------------------------------------------------

/// `void cDynamicSprayFX_Reset(SprayFX* self)` (0x002df3b0): clear the burst state, reset the
/// colour to 1 and alpha to 0.5, then reconfigure for the rider when the stored flag disagrees
/// with the rider mode sign, and update the emitter enables.
pub fn dynamic_spray_fx_reset(c: &mut Cpu, this_full: u64) -> R<()> {
    let this = this_full as u32;
    c.sw(this.wrapping_add(FX_ALPHA), 0x3f00_0000);
    let obj = c.lw(this.wrapping_add(FX_OBJ)) as u32;
    c.sw(this.wrapping_add(FX_ZERO_10), 0);
    wrq(c, this.wrapping_add(FX_COLOUR), [VuF32::ONE; 4]);
    c.sw(this.wrapping_add(FX_ZERO_74), 0);
    c.sw(this.wrapping_add(FX_ZERO_04), 0);
    c.sw(this.wrapping_add(FX_ZERO_1C), 0);
    c.sw(this.wrapping_add(FX_ZERO_80), 0);
    c.sw(this.wrapping_add(FX_ZERO_78), 0);
    c.sw(this.wrapping_add(FX_ZERO_E0), 0);
    c.sw(this.wrapping_add(FX_LEAN_SIDE), 0);

    let stored = c.lw(this.wrapping_add(FX_CONFIG_FLAG));
    let mode = c.lw(obj.wrapping_add(RIDER_MODE_WORD)) as u32;
    let expected: u64 = if (mode & 0x8000_0000) == 0 { 1 } else { 0 };
    if stored != expected {
        call_full(
            c,
            SPRAY_CONFIGURE_FOR_RIDER,
            [this_full, 0, 0, 0, 0, 0, 0, 0],
        )?;
    }
    call_full(
        c,
        SPRAY_UPDATE_EMITTER_ENABLES,
        [this_full, 0, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

// --- cDynamicSprayFX_SetupEmitters (0x002df448). -----------------------------------------------

/// `void cDynamicSprayFX_SetupEmitters(SprayFX* self)` (0x002df448): call the slot-3 method of
/// each of the ten emitter records in turn with `(record + delta, data + i*0xe8, record+0x58)`,
/// re-reading the emitter/data bases after every call, then clear `self+0x60`.
pub fn c_dynamic_spray_fx_setup_emitters(c: &mut Cpu, this: u32) -> R<()> {
    let mut counter: i32 = 9;
    let mut rec_off: u32 = 0;
    let mut data_off: u32 = 0;
    let mut base = c.lw(this.wrapping_add(FX_EMITTERS)) as u32;
    loop {
        counter -= 1;
        let data = c.lw(this.wrapping_add(FX_SPRAY_DATA)) as u32;
        let rec = rec_off.wrapping_add(base);
        let vt = c.lw(rec.wrapping_add(EMITTER_VTABLE_AT_REC)) as u32;
        let a1 = sx(data.wrapping_add(data_off));
        let f12 = c.lw(rec.wrapping_add(EMITTER_FLOAT_AT_REC)) as u32;
        data_off = data_off.wrapping_add(EMITTER_DATA_STRIDE);
        let delta = c.lh(vt.wrapping_add(EMITTER_SLOT)) as u32;
        rec_off = rec_off.wrapping_add(EMITTER_RECORD_STRIDE);
        let func = c.lw(vt.wrapping_add(EMITTER_SLOT + EMITTER_SLOT_FN)) as u32;
        let a0 = sx(rec.wrapping_add(delta));
        c.f[12] = f12;
        call_full(c, func, [a0, a1, 0, 0, 0, 0, 0, 0])?;
        if counter >= 0 {
            base = c.lw(this.wrapping_add(FX_EMITTERS)) as u32;
            if event_due(c) {
                deliver_event_here(c, SETUP_LOOP_HEAD);
            }
        } else {
            c.sw(this.wrapping_add(SETUP_REINIT_FLAG), 0);
            return Ok(());
        }
    }
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_board_wake_fx_render(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = board_wake_fx_render(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_dynamic_spray_fx_add_random_velocity(c: &mut Cpu) {
    let this = arg(c, 0);
    let out = arg(c, 1);
    scatter_emit_position(c, this, out);
    ret(c);
}

fn a_dynamic_spray_fx_reset(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = dynamic_spray_fx_reset(c, arg64(c, 0));
    done_void(c, ra, r);
}

fn a_c_dynamic_spray_fx_setup_emitters(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = c_dynamic_spray_fx_setup_emitters(c, arg(c, 0));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x002d_dab8, a_board_wake_fx_render, "cBoardWakeFX_Render"),
    (
        0x002d_e398,
        a_dynamic_spray_fx_add_random_velocity,
        "cDynamicSprayFX_AddRandomVelocity",
    ),
    (
        0x002d_f3b0,
        a_dynamic_spray_fx_reset,
        "cDynamicSprayFX_Reset",
    ),
    (
        0x002d_f448,
        a_c_dynamic_spray_fx_setup_emitters,
        "cDynamicSprayFX_SetupEmitters",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA, GAME_GP};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, AT, RA, T0, T1, T2, T3, V0, V1};
    use ssx3_ee_rt::cpu::sx;

    /// This module's gate word and magic (`target/gate/native/n27/gates.tsv` row `boardwakefx_2`).
    const GATE: u32 = DATA + 0x3da0;
    const MAGIC: u32 = 0x5e27_0012;

    /// Private fixture range: DATA + 0x174_0000 .. DATA + 0x178_0000.
    const F: u32 = DATA + 0x174_0000;
    const RESULT: u32 = F;
    const CFG: u32 = F + 0x40;
    const CFG_MODE: u32 = 0x00;
    const CFG_CALLS: u32 = 0x04;
    const CFG_ANSWER_CONFIGURE: u32 = 0x08;
    const CFG_ANSWER_UPDATE: u32 = 0x10;
    const JOURNAL: u32 = F + 0x80;

    // Render/scatter/reset/setup fixtures (each test runs on its own fresh machine).
    const WAKE: u32 = F + 0x1000;
    const VERTS_BUF: u32 = F + 0x2000;
    const GFX: u32 = F + 0x3000;
    const GFX_VT: u32 = F + 0x5000;
    const GFX_STATE: u32 = F + 0x6000;
    const SPRAY: u32 = F + 0x1000;
    const SPRAY_OUT: u32 = F + 0x2000;
    const SELF: u32 = F + 0x1000;
    const RIDER: u32 = F + 0x1400;
    const ELEMS1: u32 = F + 0x2000;
    const ELEMS2: u32 = F + 0x4000;
    const DATA1: u32 = F + 0x6000;
    const DATA2: u32 = F + 0x7000;
    const VT: u32 = F + 0x8000;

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

    fn clobber(c: &mut Cpu) {
        for r in [AT, A0, A1, A2, A3, T0, T1, T2, T3, V1] {
            c.g[r][0] = 0;
        }
    }

    // --- Gated fake callees shared by reset/setup. --------------------------------------------

    fn fake_spray_configure(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_spray_configure),
                ssx3_ee::s09::f_002e26b8__generated,
            );
        }
        let mode = c.bus.read32(CFG + CFG_MODE);
        let n = c.bus.read32(CFG + CFG_CALLS);
        put32(c, CFG + CFG_CALLS, n.wrapping_add(1));
        if mode == 2 {
            // SetupEmitters' slot-3 method: journal the consumed arguments and mutate the
            // emitter/data bases at calls 0 and 4 so the caller must reload them.
            let a0 = c.g[A0][0];
            let a1 = c.g[A1][0];
            let slot = JOURNAL + 16 * n;
            put64(c, slot, a0);
            put64(c, slot + 8, a1);
            match n {
                0 => {
                    put32(c, SELF + FX_EMITTERS, ELEMS2);
                    put32(c, SELF + FX_SPRAY_DATA, DATA2);
                }
                4 => {
                    put32(c, SELF + FX_EMITTERS, ELEMS1);
                    put32(c, SELF + FX_SPRAY_DATA, DATA1);
                }
                _ => {}
            }
            let ans = c.bus.read64(CFG + CFG_ANSWER_CONFIGURE) ^ n as u64;
            clobber(c);
            c.g[V0][0] = ans;
        } else if mode == 3 {
            // DrawStrip's whole argument set: a0..a3, t0, t1 and both float lanes.
            put64(c, JOURNAL, c.g[A0][0]);
            put64(c, JOURNAL + 8, c.g[A1][0]);
            put64(c, JOURNAL + 16, c.g[A2][0]);
            put64(c, JOURNAL + 24, c.g[A3][0]);
            put64(c, JOURNAL + 32, c.g[T0][0]);
            put64(c, JOURNAL + 40, c.g[T1][0]);
            put64(c, JOURNAL + 48, c.f[12] as u64);
            put64(c, JOURNAL + 56, c.f[13] as u64);
            clobber(c);
            c.g[V0][0] = c.bus.read64(CFG + CFG_ANSWER_CONFIGURE);
        } else {
            // Reset's ConfigureForRider: journal the whole `a0` lane and answer.
            put64(c, JOURNAL, c.g[A0][0]);
            let ans = c.bus.read64(CFG + CFG_ANSWER_CONFIGURE);
            clobber(c);
            c.g[V0][0] = ans;
        }
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_spray_update(p: &mut Cpu) {
        if p.bus.read32(GATE) != MAGIC {
            return fall_back(
                p,
                prev_cell(fake_spray_update),
                ssx3_ee::s09::f_002e2550__generated,
            );
        }
        put64(p, JOURNAL + 8, p.g[A0][0]);
        let ans = p.bus.read64(CFG + CFG_ANSWER_UPDATE);
        clobber(p);
        p.g[V0][0] = ans;
        p.pc = p.g[RA][0] as u32;
    }

    fn arm(c: &mut Cpu) {
        use std::ptr::addr_of_mut;
        hook(
            addr_of_mut!(ssx3_ee::s09::OVERRIDE_002E26B8),
            fake_spray_configure,
            prev_cell(fake_spray_configure),
        );
        hook(
            addr_of_mut!(ssx3_ee::s09::OVERRIDE_002E2550),
            fake_spray_update,
            prev_cell(fake_spray_update),
        );
        put32(c, GATE, MAGIC);
    }

    macro_rules! pair {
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

    // --- cBoardWakeFX_Render. -----------------------------------------------------------------
    // Branches: disable flag nonzero (early out, v0 preserves the loaded word) and zero; count
    // zero and nonzero; push/copy/default-state/bit-patch path; draw < 2 (skip call) and >= 2
    // (virtual DrawStrip); over < 1 (draw = count) and over >= 1 (draw = count - over), including
    // negative draw; max == 0 (division special case); age ratio <= 0.8 and > 0.8; signed draw
    // threshold (draw_final < 2 both signs); positive and negative v-table deltas; aligned and
    // 4-mod-8 state-top addresses (unaligned doubleword copies); high words in `this`.

    pair!(
        old_render,
        new_render,
        ssx3_ee::s09::f_002ddab8__generated,
        a_board_wake_fx_render
    );

    #[test]
    fn board_wake_fx_render_boundary() {
        fakes::boundary(old_render, new_render, 128, &|c, seed| {
            let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x002d_dab8, 0);
            c.pc = 0x002d_dab8;
            c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
            put64(c, RESULT, 0);
            for i in 0..0x20u32 / 4 {
                put32(c, CFG + 4 * i, 0);
            }
            put32(c, CFG + CFG_MODE, 3);
            put64(c, CFG + CFG_ANSWER_CONFIGURE, full64(&mut r));
            for i in 0..0x80u32 / 4 {
                put32(c, JOURNAL + 4 * i, 0);
            }
            arm(c);

            let case = seed % 16;
            let disable = if case == 0 {
                match (seed / 16) % 3 {
                    0 => 1,
                    1 => 0x8000_0000,
                    _ => r.next_u32() | 1,
                }
            } else {
                0
            };
            let (count, first, max) = match case {
                2 => (1u32, 1u32, 5u32),
                3 => (4, 0, 3),
                4 => (3, 1, 2),
                5 => (4, 2, 5),
                6 => (2, 3, 4),
                7 => (5, 1, 4),
                8 => (1, 0, 0),
                9 => (6, 2, 5),
                10 => (7, 3, 6),
                11 => (2, 0, 5),
                12 => (3, 4, 4),
                13 => (5, 4, 5),
                14 => (4, 3, 4),
                15 => (6, 0, 5),
                _ => (0, 0, 4),
            };

            fill(c, &mut r, WAKE, 0x140 / 4);
            fill(c, &mut r, VERTS_BUF, 8 * 0x70 / 4);
            let life = 1.0f32 + (seed % 3) as f32 * 0.5;
            let age = if case % 2 == 0 { 0.0f32 } else { life * 0.9 };
            for k in 0..8u32 {
                put32(c, VERTS_BUF + 0x70 * k + VERTEX_AGE, age.to_bits());
            }
            put32(c, WAKE + WAKE_COUNT, count);
            put32(c, WAKE + WAKE_FIRST, first);
            put32(c, WAKE + WAKE_VERTS, VERTS_BUF + 0x40);
            put32(c, WAKE + WAKE_TEX, r.next_u32());
            put32(c, WAKE + WAKE_MAX, max);
            put32(c, WAKE + WAKE_LIFE, life.to_bits());

            let top = GFX_STATE + 0x40 + if seed % 2 == 0 { 0 } else { 4 };
            fill(c, &mut r, GFX_STATE, 0x100 / 4);
            fill(c, &mut r, GFX, 0x1200 / 4);
            fill(c, &mut r, GFX_VT, 0x400 / 4);
            put32(c, GAME_GP.wrapping_sub(0x3be8), FADE_LIMIT.0);
            put32(c, GAME_GP.wrapping_sub(GP_RENDERER), GFX);
            put32(c, GAME_GP.wrapping_add(GP_DISABLE_WAKE), disable);
            put32(c, GFX + GFX_STATE_TOP, top);
            put32(c, GFX + GFX_FRAME, r.next_u32());
            put32(c, GFX + GFX_VTABLE, GFX_VT);
            let delta = if seed % 2 == 0 {
                ((r.next_u32() as i16) & !3) as u16
            } else {
                (r.next_u32() as i16) as u16
            };
            c.bus.write16(GFX_VT + VT_DRAW_STRIP, delta);
            put32(c, GFX_VT + VT_DRAW_STRIP + 4, SPRAY_CONFIGURE_FOR_RIDER);
            for k in 0..5u32 {
                put32(c, DEFAULT_STATE + 4 * k, r.next_u32());
            }

            c.g[A0][0] = high_bits(&mut r, seed) | WAKE as u64;
        });
    }

    // --- cDynamicSprayFX_AddRandomVelocity (scatterEmitPosition). -----------------------------
    // Leaf: both random advances, the abs/sub/mul/add/neg scalar chain (incl. edge float bits),
    // both VU scale+add quad operations, state read/write order, and out pointer aliasing:
    // aligned out, out with ignored low bits, out aliasing the side/forward source vectors, and
    // out aliasing the GP random-state block (the second state read sees the first out store).
    // High words in `this`/`out`; final whole 64-bit v0 written to RESULT.

    pair!(
        old_scatter,
        new_scatter,
        ssx3_ee::s09::f_002de398__generated,
        a_dynamic_spray_fx_add_random_velocity
    );

    #[test]
    fn scatter_emit_position_boundary() {
        fakes::boundary_mapped(
            old_scatter,
            new_scatter,
            96,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x002d_e398, 0);
                c.pc = 0x002d_e398;
                c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
                put64(c, RESULT, 0);
                fill(c, &mut r, SPRAY, 0x200 / 4);
                for k in 0..4u32 {
                    put32(c, SPRAY + FX_BOARD_SIDE + 4 * k, r.edge_f32());
                    put32(c, SPRAY + FX_BOARD_FORWARD + 4 * k, r.edge_f32());
                }
                put32(c, SPRAY + FX_LEAN_SIDE, r.edge_f32());
                put32(c, GAME_GP.wrapping_add(GP_RANDOM_STATE), r.next_u32());
                let out = match seed % 6 {
                    0 => SPRAY_OUT,
                    1 => SPRAY_OUT + 4,
                    2 => SPRAY + FX_BOARD_SIDE,
                    3 => SPRAY + FX_BOARD_FORWARD,
                    4 => GAME_GP.wrapping_add(0xa00),
                    _ => SPRAY_OUT + 8,
                };
                c.g[A0][0] = high_bits(&mut r, seed) | SPRAY as u64;
                c.g[A1][0] = high_bits(&mut r, seed / 2) | out as u64;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- cDynamicSprayFX_Reset. ---------------------------------------------------------------
    // Branches: stored flag equals the rider mode sign (configure skipped) and differs (configure
    // called) for both signs; update-emitter-enables always called; whole 64-bit `a0` forwarded
    // to both calls; all field stores and the 16-byte aligned colour vector.

    pair!(
        old_reset,
        new_reset,
        ssx3_ee::s09::f_002df3b0__generated,
        a_dynamic_spray_fx_reset
    );

    #[test]
    fn dynamic_spray_fx_reset_boundary() {
        fakes::boundary(old_reset, new_reset, 64, &|c, seed| {
            let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x002d_f3b0, 0);
            c.pc = 0x002d_f3b0;
            c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
            put64(c, RESULT, 0);
            for i in 0..0x20u32 / 4 {
                put32(c, CFG + 4 * i, 0);
            }
            put32(c, CFG + CFG_MODE, 1);
            put64(c, CFG + CFG_ANSWER_CONFIGURE, full64(&mut r));
            put64(c, CFG + CFG_ANSWER_UPDATE, full64(&mut r));
            put64(c, JOURNAL, 0);
            put64(c, JOURNAL + 8, 0);

            fill(c, &mut r, SELF, 0x140 / 4);
            fill(c, &mut r, RIDER, 0x100 / 4);
            put32(c, SELF + FX_OBJ, RIDER);
            let (mode, stored) = match seed % 8 {
                0 => (0x7fff_ffffu32, 1u32),
                1 => (0, 0),
                2 => (0x8000_0000, 0),
                3 => (0xffff_ffff, 1),
                4 => (0x8000_0000, 0xffff_ffff),
                5 => (1, 0x0000_0001),
                6 => (0x8000_0001, 1),
                _ => (r.next_u32(), r.next_u32()),
            };
            put32(c, RIDER + RIDER_MODE_WORD, mode);
            put32(c, SELF + FX_CONFIG_FLAG, stored);
            c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
            arm(c);
        });
    }

    // --- cDynamicSprayFX_SetupEmitters. -------------------------------------------------------
    // Branches: all ten loop iterations; positive and negative slot deltas; f12 from each record;
    // the fake mutates `self+0x28`/`self+0x2c` at calls 0 and 4 so the caller must reload the
    // emitter/data bases; journaled whole 64-bit a0/a1 lanes; final v0 is the last call's answer.

    pair!(
        old_setup,
        new_setup,
        ssx3_ee::s09::f_002df448__generated,
        a_c_dynamic_spray_fx_setup_emitters
    );

    #[test]
    fn c_dynamic_spray_fx_setup_emitters_boundary() {
        fakes::boundary(old_setup, new_setup, 32, &|c, seed| {
            let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x002d_f448, 0);
            c.pc = 0x002d_f448;
            c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
            put64(c, RESULT, 0);
            for i in 0..0x20u32 / 4 {
                put32(c, CFG + 4 * i, 0);
            }
            put32(c, CFG + CFG_MODE, 2);
            put64(c, CFG + CFG_ANSWER_CONFIGURE, full64(&mut r));
            for i in 0..0x200u32 / 4 {
                put32(c, JOURNAL + 4 * i, 0);
            }
            fill(c, &mut r, SELF, 0x100 / 4);
            put32(c, SELF + FX_EMITTERS, ELEMS1);
            put32(c, SELF + FX_SPRAY_DATA, DATA1);
            fill(c, &mut r, ELEMS1, (0x210 * 10) / 4);
            fill(c, &mut r, ELEMS2, (0x210 * 10) / 4);
            fill(c, &mut r, DATA1, (0xe8 * 10) / 4);
            fill(c, &mut r, DATA2, (0xe8 * 10) / 4);
            fill(c, &mut r, VT, (0x20 * 10) / 4);
            for i in 0..10u32 {
                let vt_i = VT + 0x20 * i;
                let delta = if seed % 2 == 0 {
                    (r.next_u32() as i16) & !3
                } else {
                    r.next_u32() as i16
                };
                c.bus.write16(vt_i + EMITTER_SLOT, delta as u16);
                put32(c, vt_i + EMITTER_SLOT + 4, SPRAY_CONFIGURE_FOR_RIDER);
                for elems in [ELEMS1, ELEMS2] {
                    let rec = elems + 0x210 * i;
                    put32(c, rec + EMITTER_VTABLE_AT_REC, vt_i);
                    put32(c, rec + EMITTER_FLOAT_AT_REC, r.edge_f32());
                }
            }
            c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
            arm(c);
        });
    }
}
