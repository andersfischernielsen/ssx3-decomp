//! `boardwakefx_2` (visualfx), native (`docs/plans/single-loop.md`, cluster n27, list
//! `list-n27-visualfx-boardwakefx-2`): the board-wake strip render, the scatter-emit position
//! helper, the spray reset and the emitter reinitialisation.
//!
//! The wake object, the renderer's state stack and default state, the spray object, its emitter
//! records/data, the rider's vtable table at `+0x6c0` and the GP random-state word stay in guest RAM at their real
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
//! Typed, awaiting installation (test-only `CANDIDATES`): `cDynamicSprayFX_UpdateEmitter0`
//! (0x002e0ee8) and `cDynamicSprayFX_UpdateEmitter3` (0x002dfe88). The scatter offset is no longer a
//! guest out-value: [`scatter_emit_position_value`] returns it as an owned vector, the emitters
//! add it in Rust, and the position and velocity they build are lent, in a one-call `with_stack`
//! frame, to `DynamicEmitter_SpawnAt` (0x003717c0, still reached by address). The register
//! adapter `scatterEmitPosition` keeps its guest out pointer (a fixture aliases it with the
//! sources and the random-state block, which a value core cannot reproduce).
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, the old
//! VU0/FPU register and condition-bit leftovers, the old stack temporaries (the state copies are
//! written in the same order; the reset colour and scatter vectors are built in Rust), event
//! back-edge delivery timing (native code charges no cycles, so the 60 Hz boundary fixtures never
//! make an event due), and stale argument registers for callees that ignore them. Kernel
//! services: none.

use crate::abi::{arg, arg64, ret};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::fx_buffers::{WAKE_LINES, read_wake_lines};
use crate::guest::Addr;
use crate::ps2f::{self, FpuF32, VuF32};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::emitter::{PARTICLE_IN_DYNAMIC, read_particle_emitter};
use ssx3_game_base::race::attached_emitter_fx::read_attached_fx;
use ssx3_game_base::race::read_rider;
use ssx3_game_base::race::rider_handler::{
    DynamicSprayFx, read_board_wake_fx, read_dynamic_spray_fx, with_dynamic_spray_fx,
};
use ssx3_game_base::vbase::vbase;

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

const WAKE_STRIP: u32 = 0x10;
#[cfg(test)]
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
const FX_COLOUR: u32 = 0x90;

const EMITTER_RECORD_STRIDE: u32 = 0x210;
const EMITTER_DATA_STRIDE: u32 = 0xe8;
const EMITTER_VTABLE_AT_REC: u32 = 0x1f8;
/// The fixture's `SeedX0` word (`rec + 0x58`, `seed_x[0]` of the record's `ParticleEmitter`);
/// production reads it typed.
#[cfg(test)]
const EMITTER_FLOAT_AT_REC: u32 = 0x58;
const EMITTER_SLOT: u32 = 0x18;
const EMITTER_SLOT_FN: u32 = 4;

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

/// A float field of the spray part, as an FPU value.
fn spray_f(c: &mut Cpu, fx: u32, f: impl FnOnce(&DynamicSprayFx) -> f32) -> FpuF32 {
    FpuF32::from_f32(read_dynamic_spray_fx(c, fx, f))
}

/// A vector field of the spray part.
fn spray_q(c: &mut Cpu, fx: u32, f: impl FnOnce(&DynamicSprayFx) -> [f32; 4]) -> V4 {
    ps2f::lanes(read_dynamic_spray_fx(c, fx, f))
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
    let count = read_board_wake_fx(c, this, |w| w.num_wake_lines) as i64 as u64;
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
    let (first_raw, max_raw, verts, life) = read_board_wake_fx(c, this, |w| {
        (
            w.current_wake_line as i64 as u64,
            w.wake_max_num_lines as i64 as u64,
            w.wake_lines,
            FpuF32::from_f32(w.wake_life),
        )
    });
    let first = first_raw as u32;
    let max = max_raw as u32;
    let last_minus_one = first.wrapping_add(count_raw as u32).wrapping_sub(1);
    let (_, remainder) = crate::abi::div(c, last_minus_one, max);
    let over = sx((count_raw as u32).wrapping_add(2).wrapping_sub(max));
    let over_lt_one = (over as i64) < 1;
    let draw = sx((count_raw as u32).wrapping_sub(over as u32));
    let age = FpuF32(read_wake_lines(c, verts, |w| {
        w.lines
            .get(remainder as usize)
            .unwrap_or_else(|| panic!("cBoardWakeFX_Render: wake line {remainder} of {WAKE_LINES}"))
            .age
            .to_bits()
    }));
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
        let strip_at = this.wrapping_add(WAKE_STRIP);
        let strip = sx(strip_at);
        let tex = read_board_wake_fx(c, this, |w| w.wake_line_segs) as i64 as u64;
        c.f[12] = RENDER_K.0;
        c.f[13] = da.0;
        // The strip is the part's `mWakeVerts` array, read by the draw call.
        c.peek_at(&[strip_at], |c| {
            call_full(
                c,
                func,
                [call_this, strip, tex, first_raw, max_raw, draw_final, 0, 0],
            )
        })?;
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
    let bias = spray_f(c, this, |s| s.lean_side);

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
    let forward = spray_q(c, this, |s| s.board_forward);
    let scaled1 = vscale(forward, VuF32(scale1.0));
    let out1 = vadd(c.peek_at(&[out], |c| rdq(c, out)), scaled1);
    c.lend_at(&[out], |c| wrq(c, out, out1));

    let state1 = c.lw(state_at) as u32;
    let next2 =
        (state1.wrapping_mul(0x0001_8fcd).wrapping_add(0x00e9_507c) & 0x007f_ffff) | 0x3f80_0000;
    c.sw(state_at, next2 as u64);
    let rand1 = FpuF32(next2) - FpuF32::ONE;
    let scale2 = rand1 * FpuF32(0x41a0_0000) + FpuF32(0xc120_0000);
    let side = spray_q(c, this, |s| s.board_side);
    let scaled2 = vscale(side, VuF32(scale2.0));
    let cur = c.peek_at(&[out], |c| rdq(c, out));
    c.lend_at(&[out], |c| wrq(c, out, vadd(cur, scaled2)));

    // The old body leaves the scaled second vector in g[V0] (via `lq 2, sp+0x10`) and the
    // sign-extended scale in g[V1] (via `mfc1 3, f0`).
    c.g[V0][0] = (scaled2[0].0 as u64) | ((scaled2[1].0 as u64) << 32);
    c.g[V1][0] = sx(scale2.0);
}

/// The result of [`scatter_emit_position_value`] besides the position.
///
/// The old body leaves the scaled second vector in `v0` (`lq 2, sp+0x10`) and the sign-extended
/// scale in `v1` (`mfc1 3, f0`); the register adapter keeps those, typed callers ignore them.
pub struct Scatter {
    /// `start` plus the two random vectors.
    pub pos: V4,
}

/// `scatterEmitPosition` as an owned value: `start` plus a random vector along `self+0x50` (scaled
/// by the lean side and a random spread) plus one along `self+0x40` (scaled by `rand * 20 - 10`),
/// each advancing the GP random state. The register adapter
/// ([`a_dynamic_spray_fx_add_random_velocity`]) keeps its guest out pointer (and its aliasing
/// behaviour); the spray emitters call this with the position they built in Rust.
pub fn scatter_emit_position_value(c: &mut Cpu, this: u32, start: V4) -> Scatter {
    let gp = c.g[GP][0] as u32;
    let state_at = gp.wrapping_add(GP_RANDOM_STATE);
    let state0 = c.lw(state_at) as u32;
    let bias = spray_f(c, this, |s| s.lean_side);

    let next1 = lcg(state0);
    let v55 = FpuF32(0x425c_0000);
    let spread = (FpuF32::ONE - bias.abs()) * v55;
    let lo = -spread;
    let biased = bias * v55;
    c.sw(state_at, next1 as u64);
    let rand0 = FpuF32(next1) - FpuF32::ONE;
    let mid = lo + (spread - lo) * rand0;
    let scale1 = biased + mid;
    let forward = spray_q(c, this, |s| s.board_forward);
    let pos = vadd(start, vscale(forward, VuF32(scale1.0)));

    let state1 = c.lw(state_at) as u32;
    let next2 = lcg(state1);
    c.sw(state_at, next2 as u64);
    let rand1 = FpuF32(next2) - FpuF32::ONE;
    let scale2 = rand1 * FpuF32(0x41a0_0000) + FpuF32(0xc120_0000);
    let side = spray_q(c, this, |s| s.board_side);
    Scatter {
        pos: vadd(pos, vscale(side, VuF32(scale2.0))),
    }
}

/// One step of the GP random state: a float in [1, 2) as bits.
#[inline]
fn lcg(s: u32) -> u32 {
    (s.wrapping_mul(0x0001_8fcd).wrapping_add(0x00e9_507c) & 0x007f_ffff) | 0x3f80_0000
}

// --- Spray emitters 0 and 3 (shared pieces). ---------------------------------------------------

/// `DynamicEmitter_SpawnAt(emitter, pos, vel, colour, flag, dt)` (0x003717c0), `dt` in `f12`.
const DYNAMIC_EMITTER_SPAWN_AT: u32 = 0x0037_17c0;

const FX_POS: u32 = 0xa0;
/// A surface row of the cache (`tSurfData`).
const SURF_ROW: u32 = 0xb0;
/// The emitter-3 slot inside the emitter block (`emitters + 0x630`).
const EMITTER3_SLOT: u32 = 0x630;

/// Curve-table (`self+0x2c`) words the emitters scale their velocity terms by.
const CURVE_D8: u32 = 0xd8;
const CURVE_DC: u32 = 0xdc;
const CURVE_E0: u32 = 0xe0;
const CURVE_390: u32 = 0x390;
const CURVE_394: u32 = 0x394;
const CURVE_398: u32 = 0x398;
const CURVE_39C: u32 = 0x39c;

/// Rider fields.
const RIDER_VTABLE: u32 = 0x6c0;
/// `{i16 delta; i16; u32 fn}` slot `+0x10` of the rider's `+0x6c0` sub-object: the trail point.
const RIDER_VT_TRAIL: u32 = 0x10;
/// The word `+0xa0` of the rider's attached emitter fx (`rider.attached_emitter_fx`).
#[cfg(test)]
const FLAG_WORD: u32 = 0xa0;

/// Spray config: emitter 0 enable word, emitter 3 spawn-interval limit.
const CFG_ENABLE_58: u32 = 0x58;
const CFG_LIMIT_6C: u32 = 0x6c;

#[inline]
fn rdf(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(c.bus.read32(a))
}

/// Run `f` in a scratch frame of `bytes` bytes below `sp`; restored when `f` completes normally
/// so an unwound callee leaves the frame open as the old body did.
fn with_stack<T>(c: &mut Cpu, bytes: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let old = c.g[SP][0] as u32;
    let base = old.wrapping_sub(bytes);
    c.g[SP][0] = sx(base);
    let result = f(c, base);
    if result.is_ok() {
        c.g[SP][0] = sx(base.wrapping_add(bytes));
    }
    result
}

/// VU0 four-lane dot product: componentwise products, then the x-lane FMAC
/// `((p.x + p.y) + p.z) + p.w` in the old operation order.
fn vu_dot(a: V4, b: V4) -> FpuF32 {
    let mut p = [VuF32::ZERO; 4];
    for l in 0..4 {
        p[l] = a[l] * b[l];
    }
    let acc = p[0] + p[1];
    let acc = VuF32::madd(acc, VuF32::ONE, p[2]);
    let acc = VuF32::madd(acc, VuF32::ONE, p[3]);
    FpuF32(acc.0)
}

/// The old `vopmula`/`vopmsub` cross product with the w lane cleared: `a x b`, `w = 0`.
fn vu_cross(a: V4, b: V4) -> V4 {
    let x = VuF32::msub(a[1] * b[2], b[1], a[2]);
    let y = VuF32::msub(a[2] * b[0], b[2], a[0]);
    let z = VuF32::msub(a[0] * b[1], b[0], a[1]);
    [x, y, z, VuF32::ZERO]
}

/// The rider's up vector (its ground normal).
fn rider_up(c: &mut Cpu, rider: u32) -> V4 {
    ps2f::lanes(read_rider(c, rider, |r| r.ground_normal))
}

/// The rider's ground-side axis.
fn rider_axis(c: &mut Cpu, rider: u32) -> V4 {
    ps2f::lanes(read_rider(c, rider, |r| r.ground_side))
}

/// The rider's trail-point getter (virtual slot `+0x10` of `rider+0x6c0`): the address of the
/// trail vector. The slot is re-read from the rider every call.
fn rider_trail_point(c: &mut Cpu, fx: u32) -> R<u32> {
    let rider = vbase(c, fx.wrapping_add(FX_OBJ));
    let base = rider.wrapping_add(RIDER_VTABLE);
    let vt = c.lw(base) as u32;
    let delta = c.lh(vt.wrapping_add(RIDER_VT_TRAIL)) as u32;
    let target = c.lw(vt.wrapping_add(RIDER_VT_TRAIL + 4)) as u32;
    let v0 = call_full(
        c,
        target,
        [sx(base.wrapping_add(delta)), 0, 0, 0, 0, 0, 0, 0],
    )?;
    Ok(v0 as u32)
}

/// Spawn through `DynamicEmitter_SpawnAt` with the idle arguments (no velocity, no colour).
fn spawn_idle(c: &mut Cpu, emitter: u64, fx: u32, dt: FpuF32) -> R<()> {
    c.f[12] = dt.0;
    let pos = fx.wrapping_add(FX_POS);
    c.peek_at(&[pos], |c| {
        call_full(
            c,
            DYNAMIC_EMITTER_SPAWN_AT,
            [emitter, sx(pos), 0, 0, 0, 0, 0, 0],
        )
    })?;
    Ok(())
}

// --- cDynamicSprayFX_UpdateEmitter0 (0x002e0ee8). ----------------------------------------------

/// `void cDynamicSprayFX_UpdateEmitter0(SprayFX* fx)` (0x2e0ee8): when the spray has an emitter
/// (`fx+0xb0`), is faster than the speed limit, its config enables it (`cfg+0x58`) and the rider's
/// flag word (`rider+0x88c -> +0xa0`) is clear, spawn one particle: the position is
/// `fx.pos + fx.dir * 15` plus the scatter offset, the velocity is the rider's trail point times
/// curve `+0xd8` plus the rider's up vector times `+0xdc` plus (up times `+0xe0`) times the speed,
/// passed with the colour `fx+0x90` and flag 1; otherwise keep the emitter alive at `fx.pos`.
/// The position and velocity are lent to the one spawn call in a scratch frame.
pub fn dynamic_spray_fx_update_emitter0(c: &mut Cpu, fx: u32) -> R<()> {
    // The emitter's settings are the rider's surface row it keeps (`fx + 0xd0`), inside the
    // typed surface cache: it only reads them.
    let cfg = read_dynamic_spray_fx(c, fx, |s| s.mp_surf_data);
    c.peek_span(cfg, SURF_ROW, |c| update_emitter0(c, fx))
}

fn update_emitter0(c: &mut Cpu, fx: u32) -> R<()> {
    let gp = c.g[GP][0] as u32;
    let rider = vbase(c, fx.wrapping_add(FX_OBJ));
    let (has_emitter, emitter) = read_dynamic_spray_fx(c, fx, |s| {
        (s.mb_spray_on != 0, s.emitters as i32 as i64 as u64)
    });
    let flag_ptr = read_rider(c, rider, |r| r.attached_emitter_fx);
    let flag = read_attached_fx(c, flag_ptr, |f| f.disable_snow_trail_spray);

    let mut spawn = false;
    if has_emitter {
        let limit = rdf(c, gp.wrapping_sub(0x3afc));
        let speed = spray_f(c, fx, |s| s.abs_speed);
        if limit.lt(speed) {
            let cfg = read_dynamic_spray_fx(c, fx, |s| s.mp_surf_data);
            let enabled = c.lw(cfg.wrapping_add(CFG_ENABLE_58)) as u32 != 0;
            spawn = enabled && flag == 0;
        }
    }
    if !spawn {
        let dt = rdf(c, gp.wrapping_sub(0x3af4));
        return spawn_idle(c, emitter, fx, dt);
    }

    with_stack(c, 0xb0, |c, base| {
        let dir = spray_q(c, fx, |s| s.board_up);
        let start = vadd(
            spray_q(c, fx, |s| s.board_pos),
            vscale(dir, VuF32(0x4170_0000)),
        );
        let pos = scatter_emit_position_value(c, fx, start).pos;

        let trail = rider_trail_point(c, fx)?;
        let curves = read_dynamic_spray_fx(c, fx, |s| s.spray_data);
        let d8 = VuF32(c.bus.read32(curves.wrapping_add(CURVE_D8)));
        let trail_v = vscale(c.peek_at(&[trail], |c| rdq(c, trail)), d8);
        let curves = read_dynamic_spray_fx(c, fx, |s| s.spray_data);
        let dc = VuF32(c.bus.read32(curves.wrapping_add(CURVE_DC)));
        let obj = vbase(c, fx.wrapping_add(FX_OBJ));
        let up_dc = vscale(rider_up(c, obj), dc);
        let sum = vadd(trail_v, up_dc);
        let curves = read_dynamic_spray_fx(c, fx, |s| s.spray_data);
        let e0 = VuF32(c.bus.read32(curves.wrapping_add(CURVE_E0)));
        let obj = vbase(c, fx.wrapping_add(FX_OBJ));
        let up_e0 = vscale(rider_up(c, obj), e0);
        let speed = VuF32(spray_f(c, fx, |s| s.abs_speed).0);
        let vel = vadd(sum, vscale(up_e0, speed));

        wrq(c, base, pos);
        wrq(c, base.wrapping_add(0x10), vel);
        c.f[12] = c.bus.read32(gp.wrapping_sub(0x3af8));
        let colour = fx.wrapping_add(FX_COLOUR);
        c.peek_at(&[colour], |c| {
            call_full(
                c,
                DYNAMIC_EMITTER_SPAWN_AT,
                [
                    emitter,
                    sx(base),
                    sx(base.wrapping_add(0x10)),
                    sx(colour),
                    1,
                    0,
                    0,
                    0,
                ],
            )
        })?;
        Ok(())
    })
}

// --- cDynamicSprayFX_UpdateEmitter3 (0x002dfe88). ----------------------------------------------

/// `void cDynamicSprayFX_UpdateEmitter3(cDynamicSprayFX* fx)` (0x002dfe88): with the interval
/// timer (`fx+0xb0`) set, advance the GP random state and, when the draw is below `cfg+0x6c`,
/// spawn one carve-spray particle in emitter slot `emitters + 0x630`: the position is
/// `fx.pos + fx.dir * 15` plus the scatter offset, the spawn flag comes from a second draw against
/// the product of an alignment ramp (rider axis . `fx+0xc0`), an edge ramp (rider `+0x214`,
/// `fx+0xb4`), a speed ramp (`fx+0xb8`) and the curve literals; the velocity is the trail point
/// times curve `+0x390` plus the rider's up vector times `+0x394` plus (up times `+0x398`) times
/// the speed plus (the side vector, forward x up flipped by `fx+0xb4 < 0`) times `+0x39c` times
/// the speed. Otherwise the emitter is only kept alive at `fx.pos`. The position and velocity are
/// lent to the one spawn call in a scratch frame.
pub fn dynamic_spray_update_emitter3(c: &mut Cpu, fx: u32) -> R<()> {
    // The emitter reads the rider's surface row it keeps (`fx + 0xd0`), inside the typed
    // surface cache.
    let cfg = read_dynamic_spray_fx(c, fx, |s| s.mp_surf_data);
    c.peek_span(cfg, SURF_ROW, |c| update_emitter3(c, fx))
}

fn update_emitter3(c: &mut Cpu, fx: u32) -> R<()> {
    let gp = c.g[GP][0] as u32;
    let (emitters, timer) = read_dynamic_spray_fx(c, fx, |s| (s.emitters, s.mb_spray_on as u32));
    let slot = sx(emitters.wrapping_add(EMITTER3_SLOT));
    if timer != 0 {
        let state_at = gp.wrapping_add(GP_RANDOM_STATE);
        let state0 = c.lw(state_at) as u32;
        let cfg = read_dynamic_spray_fx(c, fx, |s| s.mp_surf_data);
        let limit = rdf(c, cfg.wrapping_add(CFG_LIMIT_6C));
        let state1 = lcg(state0);
        c.sw(state_at, state1 as u64);
        let draw = FpuF32(state1) - FpuF32::ONE;
        if draw.lt(limit) {
            return emitter3_spawn(c, gp, fx, slot);
        }
    }
    let dt = rdf(c, gp.wrapping_sub(0x3b64));
    spawn_idle(c, slot, fx, dt)
}

/// The spawn branch of [`dynamic_spray_update_emitter3`].
fn emitter3_spawn(c: &mut Cpu, gp: u32, fx: u32, slot: u64) -> R<()> {
    with_stack(c, 0x110, |c, base| {
        let one = FpuF32::ONE;
        let zero = FpuF32::ZERO;
        let dir = spray_q(c, fx, |s| s.board_up);
        let start = vadd(
            spray_q(c, fx, |s| s.board_pos),
            vscale(dir, VuF32(0x4170_0000)),
        );
        let pos = scatter_emit_position_value(c, fx, start).pos;

        // f6 = min(|axis . forward| * 1.5, 1): the alignment ramp.
        let rider = vbase(c, fx.wrapping_add(FX_OBJ));
        let axis = rider_axis(c, rider);
        let forward_c0 = spray_q(c, fx, |s| s.velocity_dir);
        let aligned = vu_dot(axis, forward_c0).abs() * FpuF32(0x3fc0_0000);
        let f6 = if aligned.lt(one) { aligned } else { one };

        // The spawn-interval ramps.
        let l2 = rdf(c, gp.wrapping_sub(0x3b7c));
        let l3 = rdf(c, gp.wrapping_sub(0x3b78));
        let edge = (FpuF32::from_f32(read_rider(c, rider, |r| r.slewed[3].cur)).abs() - l2)
            * FpuF32(0x4040_0000);
        let l4 = rdf(c, gp.wrapping_sub(0x3b74));
        let lean = (spray_f(c, fx, |s| s.edge_lean).abs() - l3) * l4;
        let edge_ramp = if zero.le(edge) { edge.min(one) } else { zero };
        let sum = lean + f6;
        let l5 = rdf(c, gp.wrapping_sub(0x3b70));
        let scaled = edge_ramp * l5;
        let sum_ramp = if zero.le(sum) { sum.min(one) } else { zero };
        let mut chance = if scaled.lt(sum_ramp) {
            if zero.le(sum) { sum.min(one) } else { zero }
        } else {
            scaled
        };
        let l6 = rdf(c, gp.wrapping_sub(0x3b6c));
        let speed_ramp = (spray_f(c, fx, |s| s.speed) * l6 - FpuF32(0x41a0_0000))
            * rdf(c, gp.wrapping_sub(0x3b68));
        let speed_ramp = if zero.le(speed_ramp) {
            speed_ramp.min(one)
        } else {
            zero
        };
        chance = chance * speed_ramp;

        // The second draw decides the spawn flag (passed on as `t0`).
        let state_at = gp.wrapping_add(GP_RANDOM_STATE);
        let state = lcg(c.lw(state_at) as u32);
        c.sw(state_at, state as u64);
        let flag = (FpuF32(state) - one).lt(chance) as u64;

        // The side vector: forward x up, flipped for a negative `fx+0xb4`.
        let forward = spray_q(c, fx, |s| s.board_forward);
        let up = rider_up(c, rider);
        let cross = vu_cross(forward, up);
        let side = if spray_f(c, fx, |s| s.edge_lean).lt(zero) {
            vscale(cross, VuF32(0xbf80_0000))
        } else {
            cross
        };

        let trail = rider_trail_point(c, fx)?;
        let curves = read_dynamic_spray_fx(c, fx, |s| s.spray_data);
        let s390 = VuF32(c.bus.read32(curves.wrapping_add(CURVE_390)));
        let trail_v = vscale(c.peek_at(&[trail], |c| rdq(c, trail)), s390);
        let curves = read_dynamic_spray_fx(c, fx, |s| s.spray_data);
        let s394 = VuF32(c.bus.read32(curves.wrapping_add(CURVE_394)));
        let obj = vbase(c, fx.wrapping_add(FX_OBJ));
        let up394 = vscale(rider_up(c, obj), s394);
        let sum1 = vadd(trail_v, up394);
        let curves = read_dynamic_spray_fx(c, fx, |s| s.spray_data);
        let s398 = VuF32(c.bus.read32(curves.wrapping_add(CURVE_398)));
        let obj = vbase(c, fx.wrapping_add(FX_OBJ));
        let up398 = vscale(rider_up(c, obj), s398);
        let speed = VuF32(spray_f(c, fx, |s| s.abs_speed).0);
        let sum2 = vadd(sum1, vscale(up398, speed));
        let curves = read_dynamic_spray_fx(c, fx, |s| s.spray_data);
        let s39c = VuF32(c.bus.read32(curves.wrapping_add(CURVE_39C)));
        let speed = VuF32(spray_f(c, fx, |s| s.abs_speed).0);
        let vel = vadd(sum2, vscale(vscale(side, s39c), speed));

        wrq(c, base, pos);
        wrq(c, base.wrapping_add(0x20), vel);
        // `f12` is `f20`, the literal `gp-0x3b68` (the old body's last `lwc1 f20`).
        c.f[12] = c.bus.read32(gp.wrapping_sub(0x3b68));
        let colour = fx.wrapping_add(FX_COLOUR);
        c.peek_at(&[colour], |c| {
            call_full(
                c,
                DYNAMIC_EMITTER_SPAWN_AT,
                [
                    slot,
                    sx(base),
                    sx(base.wrapping_add(0x20)),
                    sx(colour),
                    flag,
                    0,
                    0,
                    0,
                ],
            )
        })?;
        Ok(())
    })
}

// --- cDynamicSprayFX_Reset (0x002df3b0). -------------------------------------------------------

/// `void cDynamicSprayFX_Reset(SprayFX* self)` (0x002df3b0): clear the burst state, reset the
/// colour to 1 and alpha to 0.5, then reconfigure for the rider when the stored flag disagrees
/// with the rider mode sign, and update the emitter enables.
pub fn dynamic_spray_fx_reset(c: &mut Cpu, this_full: u64) -> R<()> {
    let this = this_full as u32;
    let obj = vbase(c, this.wrapping_add(FX_OBJ));
    let stored = with_dynamic_spray_fx(c, this, |s| {
        s.burst_alpha = 0.5;
        s.powder_level = 0.0;
        s.colour = [1.0; 4];
        s.last_speed = 0.0;
        s.shed_amount = 0.0;
        s.head_puff_glow = 0.0;
        s.bone_indicies_valid = 0;
        s.shed_bone = 0;
        s.burst_strength = 0.0;
        s.lean_side = 0.0;
        s.is_player as i64 as u64
    });
    let mode = read_rider(c, obj, |r| r.view_index) as u32;
    let expected: u64 = if (mode & 0x8000_0000) == 0 { 1 } else { 0 };
    if stored != expected {
        c.lend_at(&[this], |c| {
            call_full(
                c,
                SPRAY_CONFIGURE_FOR_RIDER,
                [this_full, 0, 0, 0, 0, 0, 0, 0],
            )
        })?;
    }
    c.lend_at(&[this], |c| {
        call_full(
            c,
            SPRAY_UPDATE_EMITTER_ENABLES,
            [this_full, 0, 0, 0, 0, 0, 0, 0],
        )
    })?;
    Ok(())
}

// --- cDynamicSprayFX_SetupEmitters (0x002df448). -----------------------------------------------

/// The bytes of an emitter record `rec` and of the `this` a slot-3 method gets (`rec + delta`)
/// lent to that register-level method, which may write them: the typed parts they hold are
/// written back before the call and loaded again after it.
fn lend_record<R>(c: &mut Cpu, rec: u32, this: u32, f: impl FnOnce(&mut Cpu) -> R) -> R {
    let lo = rec.min(this);
    let hi = rec.max(this).wrapping_add(EMITTER_RECORD_STRIDE);
    c.lend_span(lo, hi.wrapping_sub(lo), f)
}

/// `void cDynamicSprayFX_SetupEmitters(SprayFX* self)` (0x002df448): call the slot-3 method of
/// each of the ten emitter records in turn with `(record + delta, data + i*0xe8, SeedX0)`, the
/// `SeedX0` of the record's particle emitter (`rec + 0x20 + 0x38`), re-reading the emitter/data
/// bases after every call, then clear `self+0x60`.
pub fn c_dynamic_spray_fx_setup_emitters(c: &mut Cpu, this: u32) -> R<()> {
    let mut counter: i32 = 9;
    let mut rec_off: u32 = 0;
    let mut data_off: u32 = 0;
    let mut base = read_dynamic_spray_fx(c, this, |s| s.emitters);
    loop {
        counter -= 1;
        let data = read_dynamic_spray_fx(c, this, |s| s.spray_data);
        let rec = rec_off.wrapping_add(base);
        let vt = c.lw(rec.wrapping_add(EMITTER_VTABLE_AT_REC)) as u32;
        let a1 = sx(data.wrapping_add(data_off));
        let seed_x0 =
            read_particle_emitter(c, rec.wrapping_add(PARTICLE_IN_DYNAMIC), |p| p.seed_x[0]);
        data_off = data_off.wrapping_add(EMITTER_DATA_STRIDE);
        let delta = c.lh(vt.wrapping_add(EMITTER_SLOT)) as u32;
        rec_off = rec_off.wrapping_add(EMITTER_RECORD_STRIDE);
        let func = c.lw(vt.wrapping_add(EMITTER_SLOT + EMITTER_SLOT_FN)) as u32;
        let this_rec = rec.wrapping_add(delta);
        c.f[12] = seed_x0;
        lend_record(c, rec, this_rec, |c| {
            call_full(c, func, [sx(this_rec), a1, 0, 0, 0, 0, 0, 0])
        })?;
        if counter >= 0 {
            base = read_dynamic_spray_fx(c, this, |s| s.emitters);
        } else {
            with_dynamic_spray_fx(c, this, |s| s.mb_reinit_emitters = 0);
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

pub fn a_dynamic_spray_fx_update_emitter0(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = dynamic_spray_fx_update_emitter0(c, arg(c, 0));
    done_void(c, ra, r);
}

pub fn a_dynamic_spray_update_emitter3(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = dynamic_spray_update_emitter3(c, arg(c, 0));
    done_void(c, ra, r);
}

/// Authored adapters, installed by tests only (address, adapter, name); the orchestrator moves
/// them to `TYPED` after the boundary tests pass.
#[cfg(test)]
pub const CANDIDATES: &[(u32, GuestFn, &str)] = &[];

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
    (
        0x002e_0ee8,
        a_dynamic_spray_fx_update_emitter0,
        "cDynamicSprayFX_UpdateEmitter0",
    ),
    (
        0x002d_fe88,
        a_dynamic_spray_update_emitter3,
        "cDynamicSprayFX_UpdateEmitter3",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    const WAKE_COUNT: u32 = 0x04;
    const WAKE_FIRST: u32 = 0x08;
    const WAKE_VERTS: u32 = 0x0c;
    const WAKE_TEX: u32 = 0xb4;
    const WAKE_MAX: u32 = 0xb8;
    const WAKE_LIFE: u32 = 0xbc;
    const FX_EMITTERS: u32 = 0x28;
    const FX_SPRAY_DATA: u32 = 0x2c;
    const FX_BOARD_SIDE: u32 = 0x40;
    const FX_BOARD_FORWARD: u32 = 0x50;
    const FX_CONFIG_FLAG: u32 = 0x124;
    const FX_LEAN_SIDE: u32 = 0x12c;
    /// More `cDynamicSprayFX` fields the emitter updates read.
    const FX_DIR: u32 = 0x30;
    /// Emitter 0: non-zero when the spray has its dynamic emitter. Emitter 3: the spawn interval timer.
    const FX_B0: u32 = 0xb0;
    const FX_B4: u32 = 0xb4;
    const FX_B8: u32 = 0xb8;
    const FX_SPEED: u32 = 0xbc;
    const FX_FORWARD_C0: u32 = 0xc0;
    const FX_CFG: u32 = 0xd0;
    use super::*;

    // Rider offsets the fixtures write raw.
    const RIDER_MODE_WORD: u32 = 0x870;
    const RIDER_EDGE_214: u32 = 0x214;
    const RIDER_UP: u32 = 0x370;
    const RIDER_AXIS: u32 = 0x3b0;
    const RIDER_FLAG_PTR: u32 = 0x88c;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, adopt_stale, fill, put_vec, store32};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, AT, RA, T0, T1, T2, T3, V0, V1};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::vbase::VbPtr;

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
            // Half the seeds adopt the part's `_vb$6cRider` word, after the last raw write.
            if seed % 2 == 1 {
                adopt_stale::<VbPtr>(c, SELF);
            }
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
    // --- Spray emitters 0 and 3. --------------------------------------------------------------
    // The old bodies run for real; `DynamicEmitter_SpawnAt` and the rider's velocity getter are
    // gated fakes (the spawn fake journals its register lanes and the three vectors it is
    // lent), and `scatterEmitPosition` runs its real generated body folded into the old side's
    // trace (the typed side computes it in Rust).

    const FXE: u32 = F + 0x2_0000;
    const OBJE: u32 = F + 0x2_1000;
    const NEW_OBJE: u32 = F + 0x2_2000;
    const CFGE: u32 = F + 0x2_3000;
    const CURVEE: u32 = F + 0x2_4000;
    const NEW_CURVEE: u32 = F + 0x2_5000;
    const FLAGE: u32 = F + 0x2_6000;
    const EME: u32 = F + 0x2_7000;
    const VTE: u32 = F + 0x2_8000;
    const TRAILE: u32 = F + 0x2_9000;
    const SPAWN_CTL: u32 = F + 0x2_a000;
    const SPAWN_LOG: u32 = F + 0x2_a100;

    const CTL_RET: u32 = 0x00;
    const CTL_SPAWN_UNWIND: u32 = 0x08;
    const CTL_VEL_UNWIND: u32 = 0x0c;
    const CTL_MUTATE: u32 = 0x10;
    const CTL_FX: u32 = 0x14;

    const GET_VELOCITY: u32 = 0x0014_0910;

    fn uf(r: &mut Rng, lo: f32, hi: f32) -> u32 {
        let u = r.next_u32() as f32 / u32::MAX as f32;
        (lo + (hi - lo) * u).to_bits()
    }

    fn put_uvec(c: &mut Cpu, r: &mut Rng, a: u32, lo: f32, hi: f32) {
        let v = [uf(r, lo, hi), uf(r, lo, hi), uf(r, lo, hi), uf(r, lo, hi)];
        put_vec(c, a, v);
    }

    fn fake_spawn_at(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_spawn_at),
                ssx3_ee::s12::f_003717c0__generated,
            );
        }
        c.bus.write64(SPAWN_LOG, c.g[A0][0]);
        c.bus.write64(SPAWN_LOG + 0x08, c.g[T0][0]);
        c.bus.write32(SPAWN_LOG + 0x10, c.f[12]);
        for (r, off) in [(A1, 0x20u32), (A2, 0x30), (A3, 0x40)] {
            let ptr = c.g[r][0] as u32;
            for w in 0..4u32 {
                let v = if ptr == 0 {
                    0
                } else {
                    c.bus.read32(ptr.wrapping_add(4 * w))
                };
                c.bus.write32(SPAWN_LOG + off + 4 * w, v);
            }
        }
        c.g[V0][0] = c.bus.read64(SPAWN_CTL + CTL_RET);
        if c.bus.read32(SPAWN_CTL + CTL_SPAWN_UNWIND) != 0 {
            c.pc = 0xdead_0000;
        } else {
            c.pc = c.g[RA][0] as u32;
        }
    }

    fn fake_get_velocity(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_get_velocity),
                ssx3_ee::s01::f_00140910__generated,
            );
        }
        c.bus.write64(SPAWN_LOG + 0x60, c.g[A0][0]);
        if c.bus.read32(SPAWN_CTL + CTL_MUTATE) != 0 {
            let fx = c.bus.read32(SPAWN_CTL + CTL_FX);
            put32(c, fx + FX_SPRAY_DATA, NEW_CURVEE);
            store32(c, fx + FX_OBJ, NEW_OBJE);
            let speed = c.bus.read32(NEW_CURVEE);
            put32(c, fx + FX_SPEED, speed);
        }
        c.g[V0][0] = sx(TRAILE);
        if c.bus.read32(SPAWN_CTL + CTL_VEL_UNWIND) != 0 {
            c.pc = 0xdead_0000;
        } else {
            c.pc = c.g[RA][0] as u32;
        }
    }

    /// The real scatter, folded: its calls and its subtree stay out of the old side's trace.
    fn fake_scatter_fold(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_scatter_fold),
                ssx3_ee::s09::f_002de398__generated,
            );
        }
        fakes::fold(c, ssx3_ee::s09::f_002de398__generated)
    }

    fn arm_emitters(c: &mut Cpu) {
        use std::ptr::addr_of_mut;
        hook(
            addr_of_mut!(ssx3_ee::s12::OVERRIDE_003717C0),
            fake_spawn_at,
            prev_cell(fake_spawn_at),
        );
        hook(
            addr_of_mut!(ssx3_ee::s01::OVERRIDE_00140910),
            fake_get_velocity,
            prev_cell(fake_get_velocity),
        );
        hook(
            addr_of_mut!(ssx3_ee::s09::OVERRIDE_002DE398),
            fake_scatter_fold,
            prev_cell(fake_scatter_fold),
        );
        put32(c, GATE, MAGIC);
    }

    /// Fields both emitters read, filled from `seed`; `kind` is the branch category.
    fn emitter_fixture(c: &mut Cpu, seed: u32, entry: u32) -> (Rng, u32) {
        let mut r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        let gp = GAME_GP;
        for a in 0..0x40u32 {
            put32(c, SPAWN_CTL + 4 * a, 0);
            put32(c, SPAWN_LOG + 4 * a, 0);
        }
        put64(c, SPAWN_CTL + CTL_RET, full64(&mut r));
        put32(c, SPAWN_CTL + CTL_SPAWN_UNWIND, (seed % 19 == 0) as u32);
        put32(c, SPAWN_CTL + CTL_VEL_UNWIND, (seed % 23 == 0) as u32);
        put32(c, SPAWN_CTL + CTL_MUTATE, (seed % 7 == 0) as u32);
        put32(c, SPAWN_CTL + CTL_FX, FXE);

        fill(c, &mut r, FXE, 0x200 / 4);
        fill(c, &mut r, OBJE, 0x900 / 4);
        fill(c, &mut r, NEW_OBJE, 0x900 / 4);
        fill(c, &mut r, CFGE, 0x100 / 4);
        fill(c, &mut r, CURVEE, 0x400 / 4);
        fill(c, &mut r, NEW_CURVEE, 0x400 / 4);
        fill(c, &mut r, FLAGE, 0x100 / 4);
        fill(c, &mut r, EME, 0x800 / 4);
        put_uvec(c, &mut r, TRAILE, -50.0, 50.0);

        // The curve tables, the rider's vectors and the fx vectors.
        for base in [CURVEE, NEW_CURVEE] {
            for off in [0xd8u32, 0xdc, 0xe0, 0x390, 0x394, 0x398, 0x39c] {
                put32(c, base + off, uf(&mut r, -3.0, 3.0));
            }
        }
        // New curve word 0 doubles as the mutated speed.
        put32(c, NEW_CURVEE, uf(&mut r, 0.0, 2.0));
        for base in [OBJE, NEW_OBJE] {
            put_uvec(c, &mut r, base + RIDER_UP, -2.0, 2.0);
            put_uvec(c, &mut r, base + RIDER_AXIS, -1.0, 1.0);
            put32(c, base + RIDER_EDGE_214, uf(&mut r, -1.0, 1.0));
            put32(c, base + RIDER_VTABLE, VTE);
            put32(c, base + RIDER_FLAG_PTR, FLAGE);
        }
        // A negative delta other than -0x6c0 on some seeds (the signed halfword).
        let delta: i16 = if seed % 5 == 0 { -0x700 } else { -0x6c0 };
        c.bus.write16(VTE + RIDER_VT_TRAIL, delta as u16);
        put32(c, VTE + RIDER_VT_TRAIL + 4, GET_VELOCITY);

        put32(c, FXE + FX_OBJ, OBJE);
        put32(c, FXE + FX_EMITTERS, EME);
        put32(c, FXE + FX_SPRAY_DATA, CURVEE);
        put32(c, FXE + FX_CFG, CFGE);
        for off in [
            FX_DIR,
            FX_BOARD_SIDE,
            FX_BOARD_FORWARD,
            FX_POS,
            FX_COLOUR,
            FX_FORWARD_C0,
        ] {
            put_uvec(c, &mut r, FXE + off, -2.0, 2.0);
        }
        put32(c, FXE + FX_LEAN_SIDE, uf(&mut r, -1.0, 1.0));
        put32(c, FXE + FX_B4, uf(&mut r, -2.0, 2.0));
        put32(c, FXE + FX_B8, uf(&mut r, 0.0, 4000.0));
        put32(c, FXE + FX_SPEED, uf(&mut r, 0.0, 400.0));
        put32(c, gp.wrapping_add(GP_RANDOM_STATE), r.next_u32());
        // gp literals for both emitters (emitter 0: -0x3afc/-0x3af8/-0x3af4; emitter 3:
        // -0x3b7c..-0x3b64).
        for (off, v) in [
            (0x3afcu32, 100.0f32),
            (0x3af8, 1.0 / 60.0),
            (0x3af4, 1.0 / 50.0),
            (0x3b7c, 0.4),
            (0x3b78, 0.5),
            (0x3b74, 2.0),
            (0x3b70, 1.5),
            (0x3b6c, 0.1),
            (0x3b68, 0.01),
            (0x3b64, 1.0 / 45.0),
        ] {
            put32(c, gp.wrapping_sub(off), v.to_bits());
        }
        c.g[A0][0] = full64(&mut r) & 0xffff_ffff_0000_0000 | FXE as u64;
        c.g[A1][0] = full64(&mut r);
        c.g[A2][0] = full64(&mut r);
        c.g[A3][0] = full64(&mut r);
        c.f[12] = r.edge_f32();
        c.f[13] = r.edge_f32();
        // Half the seeds adopt the part's `_vb$6cRider` word, after the last raw write to it.
        if seed % 2 == 1 {
            adopt_stale::<VbPtr>(c, FXE);
        }
        (r, seed % 12)
    }

    fn old_emitter0(c: &mut Cpu) {
        ssx3_ee::s09::f_002e0ee8__generated(c);
    }

    fn new_emitter0(c: &mut Cpu) {
        a_dynamic_spray_fx_update_emitter0(c);
    }

    // cDynamicSprayFX_UpdateEmitter0. Branches: no emitter (kind 0), speed below the limit (1),
    // config disabled (2), rider flag set (3) -- all four idle paths; the spawn path with the
    // trail getter's signed v-table delta (-0x6c0 and -0x700), a getter that unwinds, a spawn
    // that unwinds, and post-getter mutation of the curve table, the rider and the speed (the
    // typed body must re-read them where the old one does); high words in `fx`.
    #[test]
    fn dynamic_spray_fx_update_emitter0_boundary() {
        fakes::boundary(old_emitter0, new_emitter0, 192, &|c, seed| {
            let (mut r, kind) = emitter_fixture(c, seed, 0x002e_0ee8);
            put32(c, FXE + FX_B0, (kind != 0) as u32 * (1 + r.next_u32() % 5));
            put32(c, CFGE + CFG_ENABLE_58, (kind != 2) as u32 * 7);
            put32(c, FLAGE + FLAG_WORD, (kind == 3) as u32 * 3);
            put32(
                c,
                FXE + FX_SPEED,
                if kind == 1 { 50.0f32 } else { 300.0 }.to_bits(),
            );
            arm_emitters(c);
        });
    }

    fn old_emitter3(c: &mut Cpu) {
        ssx3_ee::s09::f_002dfe88__generated(c);
    }

    fn new_emitter3(c: &mut Cpu) {
        a_dynamic_spray_update_emitter3(c);
    }

    // cDynamicSprayFX_UpdateEmitter3. Branches: timer zero (idle), timer set with the first draw
    // at or above the limit (idle: limit 0) and below it (spawn); in the spawn path the alignment
    // ramp below and above 1, the edge ramp negative/positive/above one, the lean ramp, both
    // outcomes of the `scaled < sum_ramp` comparison, the speed ramp below zero / in range /
    // above one, the spawn flag set and clear, the side vector flipped (`fx+0xb4 < 0`) and not,
    // the trail getter with both v-table deltas, getter and spawn unwinds, and post-getter
    // mutation of curve table, rider and speed.
    #[test]
    fn dynamic_spray_update_emitter3_boundary() {
        fakes::boundary(old_emitter3, new_emitter3, 256, &|c, seed| {
            let (mut r, kind) = emitter_fixture(c, seed, 0x002d_fe88);
            put32(c, FXE + FX_B0, (kind != 0) as u32 * (1 + r.next_u32() % 5));
            put32(
                c,
                CFGE + CFG_LIMIT_6C,
                if kind == 1 { 0.0f32 } else { 1.0 }.to_bits(),
            );
            // Rider axis against `fx+0xc0` in both ramp regions; a wider speed range.
            if seed % 3 == 0 {
                put_vec(c, FXE + FX_FORWARD_C0, [1.0f32.to_bits(), 0, 0, 0]);
                put_vec(c, OBJE + RIDER_AXIS, [0.2f32.to_bits(), 0, 0, 0]);
            }
            put32(
                c,
                FXE + FX_B8,
                uf(&mut r, 0.0, if seed % 2 == 0 { 400.0 } else { 4000.0 }),
            );
            arm_emitters(c);
        });
    }
}
