//! `gameload_3` (main), native (`docs/plans/single-loop.md`, cluster n24, list
//! `list-n24-main-gameload-3`): the load indicator's 2D sprite renderer.
//!
//! The graphics manager (`gp - 0x854`), its render-state stack (`+0xe84`, `0x14`-byte entries),
//! its vtable (`+0x10d8`), the default render state (`0x501420`), the identity matrix (`0x4ff1a0`),
//! `SSXApp` (`gp - 0x848`, load-icon texture id at `+0xa0`) and the `LoadIndicator` object (phase
//! at `+0`, field at `+4`, colour at `+0xc`) stay in guest RAM at their real addresses and
//! layouts, reached through the named offsets below because register-level code still reads
//! them. Calls into code that is still register-level stay `gvcall` / `gcall` / `call_full` by
//! address with whole 64-bit argument lanes (the graphics-manager vtable slots and `Math_Cos`),
//! so the call logs match the generated body's.
//!
//! Floats: the phase multiply, the unsigned screen width/height conversions (the old body's
//! signed/unsigned `cvt.s.w` paths) and the `(sin + 1) * 9` sprite size use [`FpuF32`] in the old
//! operation order; every value written to the vectors and to the colour is the exact PS2 bit
//! pattern. The vector buffers handed to `DrawSprite3D` live in a `0x40`-byte guest scratch frame
//! (the old frame's scratch space up to its saved `ra` at `+0x40`).
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, the old
//! body's callee-saved float temporaries (`f20`/`f21`), stale argument registers for callees that
//! ignore them, and the FPU leftovers of the calls. Kernel services: none.

use crate::abi::set_ret;
use crate::call::{call_ptr, gcall, gvcall, Unwound, JOB_RA};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::Cpu;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

/// `Math_Cos(angle)` (0x31c040), called through the function table with the angle in `f12`.
const MATH_COS: u32 = 0x0031_c040;

// --- Guest data and offsets. -------------------------------------------------------------------

/// The graphics manager (`*(gp - 0x854)`), the app (`*(gp - 0x848)`) and the float constants at
/// `gp - 0x51a4` (2*pi), `gp - 0x51a0` (sprite x) and `gp - 0x519c` (sprite y).
const GP_GFX: u32 = 0x854;
const GP_APP: u32 = 0x848;
const GP_TWO_PI: u32 = 0x51a4;
const GP_POS_X: u32 = 0x51a0;
const GP_POS_Y: u32 = 0x519c;

/// Graphics-manager fields and the 2D resources it points at.
const GFX_CUR_STATE: u32 = 0xe84;
const GFX_VTABLE: u32 = 0x10d8;
const STATE_SIZE: u32 = 0x14;
const STATE_W1: u32 = 0x04;
const STATE_W2: u32 = 0x08;
const STATE_TEXID: u32 = 0x10;
const DEFAULT_RENDER_STATE: u32 = 0x0050_1420;
const IDENTITY_MATRIX: u32 = 0x004f_f1a0;

/// `SSXApp` field holding the "loadicon" texture handle.
const APP_LOAD_ICON_TEXTURE: u32 = 0xa0;

/// `LoadIndicator` fields: the animation phase/field at `+0`/`+4`, and the colour (`sCol`, four
/// floats) at `+0xc`.
const LOAD_INDICATOR_PHASE: u32 = 0x00;
const LOAD_INDICATOR_FIELD_4: u32 = 0x04;
const LOAD_INDICATOR_COLOUR: u32 = 0x0c;

/// Graphics-manager vtable slots, as byte offsets of `{i16 delta; i16; u32 fn}`.
const VT_SCREEN_WIDTH: u32 = 0x50;
const VT_SCREEN_HEIGHT: u32 = 0x58;
const VT_SET_VIEWPORT: u32 = 0xb8;
const SLOT_PUSH_VIEW: u32 = 21;
const SLOT_POP_VIEW: u32 = 22;
const SLOT_SET_ORTHO: u32 = 26;
const SLOT_PUSH_MATRIX: u32 = 31;
const SLOT_POP_MATRIX: u32 = 32;
const SLOT_LOAD_MATRIX: u32 = 34;
const SLOT_DRAW_SPRITE3D: u32 = 78;

/// The old frame's scratch space (`sp` up to the saved `ra` at `+0x40`) and the vector buffer
/// offsets inside it.
const FRAME_SIZE: u32 = 0x40;
const SIZE_OFFSET: u32 = 0x00;
const POS_OFFSET: u32 = 0x10;
const UV0_OFFSET: u32 = 0x20;
const UV1_OFFSET: u32 = 0x30;

/// Float literals the old body materialises in registers.
const F_9: u32 = 0x4110_0000;
const F_18: u32 = 0x4190_0000;
const F_480: u32 = 0x43f0_0000;
const F_640: u32 = 0x4420_0000;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, at: u32) -> u32 {
    c.lw(at) as u32
}

#[inline]
fn wr32(c: &mut Cpu, at: u32, v: u32) {
    c.sw(at, v as u64);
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

/// Run `f` in a scratch frame of `bytes` bytes below `sp`; restored when `f` returns normally
/// and left lowered when it unwinds (the old prologue/epilogue).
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

/// Copy the 20-byte `RenderState` from `src` to `dst`, loading all bytes before any store as the
/// old `ldl`/`ldr`/`lw` sequence did.
fn copy_render_state(c: &mut Cpu, dst: u32, src: u32) {
    let mut bytes = [0u8; STATE_SIZE as usize];
    for (i, b) in bytes.iter_mut().enumerate() {
        *b = c.bus.read8(src.wrapping_add(i as u32));
    }
    for (i, b) in bytes.iter().enumerate() {
        c.bus.write8(dst.wrapping_add(i as u32), *b);
    }
}

/// Read, mask and OR one word of `*gfx->curState`, re-reading the current-state pointer each
/// time as the old body does.
fn patch_state_word(c: &mut Cpu, gfx: u32, field: u32, and_mask: u32, or_value: u32) {
    let cur = rd32(c, gfx.wrapping_add(GFX_CUR_STATE));
    let at = cur.wrapping_add(field);
    let old = rd32(c, at);
    wr32(c, at, (old & and_mask) | or_value);
}

/// The old body's unsigned 32-bit integer to float conversion: a negative 64-bit `v0` takes the
/// `(u >> 1) | (u & 1)` double path, an ordinary sign-extended return takes `cvt.s.w`.
fn width_or_height_to_f32(wide: u64) -> FpuF32 {
    let u = wide as u32;
    if (wide as i64) < 0 {
        let half = (u >> 1) | (u & 1);
        let f = FpuF32::from_i32(half as i32);
        f + f
    } else {
        FpuF32::from_i32(u as i32)
    }
}

// --- LoadIndicator_Render (0x00231fc0). --------------------------------------------------------

/// `void LoadIndicator::Render(LoadIndicator* this)` (0x231fc0): draw the pulsing loading sprite
/// at the bottom-right of a 640x480 2D pass. Pushes a copy of the render state, begins the 2D
/// scene, resets the new top from the default state with alpha/depth/test bits patched, loads the
/// identity matrix, sets the full-screen viewport and orthographic projection, computes the
/// sprite size from the phase, uploads the load-icon texture id, copies the colour's red lane and
/// draws `DrawSprite3D(pos, size, uv0, uv1, colour)`, then pops the matrix, view and state.
/// Returns the popped state pointer (the old body's live `v0`).
pub fn load_indicator_render(c: &mut Cpu, this: u32) -> R<u32> {
    let gp = c.g[GP][0] as u32;
    with_frame(c, FRAME_SIZE, |c, frame| {
        // Push a copy of the current render state.
        let gfx = rd32(c, gp.wrapping_sub(GP_GFX));
        let top = rd32(c, gfx.wrapping_add(GFX_CUR_STATE));
        copy_render_state(c, top.wrapping_add(STATE_SIZE), top);
        let next = rd32(c, gfx.wrapping_add(GFX_CUR_STATE)).wrapping_add(STATE_SIZE);
        wr32(c, gfx.wrapping_add(GFX_CUR_STATE), next);

        // PushView, PushMatrix, LoadMatrix(identity).
        let gfx = rd32(c, gp.wrapping_sub(GP_GFX));
        gvcall(c, gfx, GFX_VTABLE, SLOT_PUSH_VIEW, &[])?;
        let gfx = rd32(c, gp.wrapping_sub(GP_GFX));
        gvcall(c, gfx, GFX_VTABLE, SLOT_PUSH_MATRIX, &[])?;

        // Reset the new top from the default render state and patch its bits.
        let gfx = rd32(c, gp.wrapping_sub(GP_GFX));
        let new_top = rd32(c, gfx.wrapping_add(GFX_CUR_STATE));
        copy_render_state(c, new_top, DEFAULT_RENDER_STATE);
        patch_state_word(c, gfx, STATE_W1, 0xfe7f_ffff, 0x0100_0000);
        patch_state_word(c, gfx, STATE_W1, 0xffcf_ffff, 0);
        patch_state_word(c, gfx, STATE_W1, 0xfff0_0fff, 0x0001_4000);
        patch_state_word(c, gfx, STATE_W1, 0xffff_ff83, 0x0000_0014);
        patch_state_word(c, gfx, STATE_W2, 0xffff_ffff, 0x0000_03e0);

        let gfx = rd32(c, gp.wrapping_sub(GP_GFX));
        gvcall(c, gfx, GFX_VTABLE, SLOT_LOAD_MATRIX, &[IDENTITY_MATRIX])?;

        // Screen width and height. The old body caches the slot-23 `this` and function-pointer
        // address before the width call.
        let gfx_w = rd32(c, gp.wrapping_sub(GP_GFX));
        let vt_w = rd32(c, gfx_w.wrapping_add(GFX_VTABLE));
        let delta23 = c.lh(vt_w.wrapping_add(VT_SET_VIEWPORT)) as u32;
        let fn23_addr = vt_w.wrapping_add(VT_SET_VIEWPORT + 4);
        let delta10 = c.lh(vt_w.wrapping_add(VT_SCREEN_WIDTH)) as u32;
        let set_viewport_this = gfx_w.wrapping_add(delta23);
        let width_fn = rd32(c, vt_w.wrapping_add(VT_SCREEN_WIDTH + 4));
        let width_this = gfx_w.wrapping_add(delta10);
        let width_wide = call_full(c, width_fn, [sx(width_this), 0, 0, 0, 0, 0, 0, 0])?;
        let width = width_or_height_to_f32(width_wide);

        let gfx_h = rd32(c, gp.wrapping_sub(GP_GFX));
        let vt_h = rd32(c, gfx_h.wrapping_add(GFX_VTABLE));
        let delta11 = c.lh(vt_h.wrapping_add(VT_SCREEN_HEIGHT)) as u32;
        let height_fn = rd32(c, vt_h.wrapping_add(VT_SCREEN_HEIGHT + 4));
        let height_this = gfx_h.wrapping_add(delta11);
        let height_wide = call_full(c, height_fn, [sx(height_this), 0, 0, 0, 0, 0, 0, 0])?;
        let height = width_or_height_to_f32(height_wide);

        // SetViewport(0, 0, width, height, 1).
        c.f[12] = FpuF32::ZERO.0;
        c.f[13] = FpuF32::ZERO.0;
        c.f[14] = width.0;
        c.f[15] = height.0;
        let fn23 = rd32(c, fn23_addr);
        call_full(c, fn23, [sx(set_viewport_this), 1, 0, 0, 0, 0, 0, 0])?;

        // SetOrtho(0, 0, 640, 480, 0, 1, 1, 0).
        c.f[12] = FpuF32::ZERO.0;
        c.f[13] = FpuF32::ZERO.0;
        c.f[14] = FpuF32(F_640).0;
        c.f[15] = FpuF32(F_480).0;
        c.f[16] = FpuF32::ZERO.0;
        c.f[17] = FpuF32::ONE.0;
        let gfx = rd32(c, gp.wrapping_sub(GP_GFX));
        gvcall(c, gfx, GFX_VTABLE, SLOT_SET_ORTHO, &[1, 0])?;

        // sin(phase * 2*pi), then the pulsing sprite width (sin + 1) * 9.
        let phase = FpuF32(rd32(c, this.wrapping_add(LOAD_INDICATOR_PHASE)));
        let two_pi = FpuF32(rd32(c, gp.wrapping_sub(GP_TWO_PI)));
        c.f[12] = (phase * two_pi).0;
        gcall(c, MATH_COS, [])?;
        let pulse = FpuF32(c.f[0]);
        let plus_one = pulse + FpuF32::ONE;
        let size_x = plus_one * FpuF32(F_9);

        // Build the vectors handed to DrawSprite3D.
        let size_ptr = frame.wrapping_add(SIZE_OFFSET);
        let pos_ptr = frame.wrapping_add(POS_OFFSET);
        let uv0_ptr = frame.wrapping_add(UV0_OFFSET);
        let uv1_ptr = frame.wrapping_add(UV1_OFFSET);
        let pos_x = FpuF32(rd32(c, gp.wrapping_sub(GP_POS_X)));
        let pos_y = FpuF32(rd32(c, gp.wrapping_sub(GP_POS_Y)));
        wr32(c, size_ptr.wrapping_add(4), FpuF32(F_18).0);
        wr32(c, pos_ptr.wrapping_add(8), FpuF32::ZERO.0);
        wr32(c, pos_ptr.wrapping_add(0xc), FpuF32::ONE.0);
        wr32(c, size_ptr, size_x.0);
        wr32(c, pos_ptr, pos_x.0);
        wr32(c, pos_ptr.wrapping_add(4), pos_y.0);

        // The texture id goes into the new state's halfword at +0x10; the colour's red lane
        // takes the raw word at the object's +4.
        let app = rd32(c, gp.wrapping_sub(GP_APP));
        let gfx_state = rd32(c, gp.wrapping_sub(GP_GFX));
        let tex = rd32(c, app.wrapping_add(APP_LOAD_ICON_TEXTURE));
        let state_top = rd32(c, gfx_state.wrapping_add(GFX_CUR_STATE));
        c.sh(state_top.wrapping_add(STATE_TEXID), tex as u64);
        wr32(c, uv0_ptr.wrapping_add(4), FpuF32::ZERO.0);
        let gfx_draw = rd32(c, gp.wrapping_sub(GP_GFX));
        let colour_r = rd32(c, this.wrapping_add(LOAD_INDICATOR_FIELD_4));
        wr32(c, uv1_ptr.wrapping_add(4), FpuF32::ONE.0);
        wr32(c, this.wrapping_add(LOAD_INDICATOR_COLOUR), colour_r);
        wr32(c, uv0_ptr, FpuF32::ZERO.0);
        wr32(c, uv1_ptr, FpuF32::ONE.0);

        // DrawSprite3D(pos, size, uv0, uv1, colour).
        gvcall(
            c,
            gfx_draw,
            GFX_VTABLE,
            SLOT_DRAW_SPRITE3D,
            &[
                pos_ptr,
                size_ptr,
                uv0_ptr,
                uv1_ptr,
                this.wrapping_add(LOAD_INDICATOR_COLOUR),
            ],
        )?;

        // PopMatrix, PopView, pop the render state.
        let gfx = rd32(c, gp.wrapping_sub(GP_GFX));
        gvcall(c, gfx, GFX_VTABLE, SLOT_POP_MATRIX, &[])?;
        let gfx = rd32(c, gp.wrapping_sub(GP_GFX));
        gvcall(c, gfx, GFX_VTABLE, SLOT_POP_VIEW, &[])?;
        let gfx = rd32(c, gp.wrapping_sub(GP_GFX));
        let current = rd32(c, gfx.wrapping_add(GFX_CUR_STATE));
        let popped = current.wrapping_sub(STATE_SIZE);
        wr32(c, gfx.wrapping_add(GFX_CUR_STATE), popped);
        Ok(popped)
    })
}

// --- Adapter. ----------------------------------------------------------------------------------

fn a_load_indicator_render(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let this = c.g[A0][0] as u32;
    match load_indicator_render(c, this) {
        Ok(v) => {
            set_ret(c, v);
            c.g[RA][0] = ra;
            c.pc = ra as u32;
        }
        Err(_) => {}
    }
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] =
    &[(0x0023_1fc0, a_load_indicator_render, "LoadIndicator_Render")];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{fill, Rng, DATA, GAME_GP};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, T1, V0};
    use ssx3_ee_rt::cpu::sx;
    use std::ptr::addr_of_mut;

    /// This module's gate word and magic (`target/gate/native/n24/gates.tsv` row `gameload_3`).
    const GATE: u32 = DATA + 0x3450;
    const MAGIC: u32 = 0x5e24_0016;

    // This module's fixture range: DATA + 0xc4_0000 .. DATA + 0xc8_0000.
    const FIX: u32 = DATA + 0x0c4_0000;
    const RESULT: u32 = FIX;
    const CFG: u32 = FIX + 0x0100;
    const JOURNAL: u32 = FIX + 0x1000;
    const SELF: u32 = FIX + 0x3000;
    const APP: u32 = FIX + 0x4000;
    const STATES: u32 = FIX + 0x6000;
    const VT: u32 = FIX + 0x8000;
    const GFX: u32 = FIX + 0x1_0000;
    const STATE_TOP: u32 = STATES + 0x40;

    // CFG words.
    const CFG_CALL_INDEX: u32 = 0x00;
    const CFG_UNWIND_AT: u32 = 0x04;
    const CFG_WIDTH: u32 = 0x08;
    const CFG_HEIGHT: u32 = 0x0c;

    // Per-call journal record layout (0x80 bytes each; only the lanes the callee reads are
    // written, so the RAM diff checks the lanes the call log does not compare).
    const REC_BYTES: u32 = 0x80;
    const REC_F12: u32 = 0x00;
    const REC_F13: u32 = 0x04;
    const REC_F14: u32 = 0x08;
    const REC_F15: u32 = 0x0c;
    const REC_F16: u32 = 0x10;
    const REC_F17: u32 = 0x14;
    const REC_A0: u32 = 0x18;
    const REC_A1: u32 = 0x1c;
    const REC_A2: u32 = 0x20;
    const REC_POS: u32 = 0x30;
    const REC_SIZE: u32 = 0x40;
    const REC_UV0: u32 = 0x48;
    const REC_UV1: u32 = 0x50;
    const REC_COLOUR: u32 = 0x58;

    const CALL_SLOTS: u32 = 16;
    const ENTRY: u32 = 0x0023_1fc0;

    // Actual PS2GraphicsMan vtable slot implementations used as fixture targets.
    const PUSH_VIEW_FN: u32 = 0x0037_65b8;
    const POP_VIEW_FN: u32 = 0x0037_6768;
    const SET_VIEWPORT_FN: u32 = 0x0037_6a70;
    const SET_ORTHO_FN: u32 = 0x0037_7458;
    const SCREEN_WIDTH_FN: u32 = 0x0039_5330;
    const SCREEN_HEIGHT_FN: u32 = 0x0039_5350;
    const PUSH_MATRIX_FN: u32 = 0x0039_56e8;
    const POP_MATRIX_FN: u32 = 0x0039_5730;
    const LOAD_MATRIX_FN: u32 = 0x0039_5c38;
    const DRAW_SPRITE_FN: u32 = 0x0037_7cf0;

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

    fn delta_for(seed: u32, index: u32, r: &mut Rng) -> i16 {
        match (seed + index) % 6 {
            0 => 0,
            1 => 4,
            2 => -4,
            3 => 0x7ffc,
            4 => i16::MIN,
            _ => (r.next_u32() as i16) & !3,
        }
    }

    fn next_call(c: &mut Cpu) -> u32 {
        let n = c.bus.read32(CFG + CFG_CALL_INDEX);
        c.bus.write32(CFG + CFG_CALL_INDEX, n.wrapping_add(1));
        n
    }

    fn record(c: &mut Cpu, n: u32, off: u32, v: u32) {
        if n < CALL_SLOTS {
            c.bus.write32(JOURNAL + n * REC_BYTES + off, v);
        }
    }

    fn unwind_due(c: &mut Cpu, n: u32) -> bool {
        if n == c.bus.read32(CFG + CFG_UNWIND_AT) {
            let marker = 0xdead_0000u64 | ((n as u64) << 4);
            c.g[V0][0] = marker;
            c.pc = marker as u32;
            true
        } else {
            false
        }
    }

    fn answer_void(c: &mut Cpu) {
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    // --- Gated fake callees. ------------------------------------------------------------------
    // Each fake journals only the lanes/pointed data the real implementation reads, so the
    // call log compares the integer/float registers it knows while the RAM diff checks f14..f17,
    // the vector buffers and the colour.

    fn fake_push_view(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_push_view),
                ssx3_ee::s12::f_003765b8__generated,
            );
        }
        let n = next_call(c);
        record(c, n, REC_A0, c.g[A0][0] as u32);
        if unwind_due(c, n) {
            return;
        }
        answer_void(c);
    }

    fn fake_pop_view(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_pop_view),
                ssx3_ee::s12::f_00376768__generated,
            );
        }
        let n = next_call(c);
        record(c, n, REC_A0, c.g[A0][0] as u32);
        if unwind_due(c, n) {
            return;
        }
        answer_void(c);
    }

    fn fake_push_matrix(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_push_matrix),
                ssx3_ee::s13::f_003956e8__generated,
            );
        }
        let n = next_call(c);
        record(c, n, REC_A0, c.g[A0][0] as u32);
        if unwind_due(c, n) {
            return;
        }
        answer_void(c);
    }

    fn fake_pop_matrix(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_pop_matrix),
                ssx3_ee::s13::f_00395730__generated,
            );
        }
        let n = next_call(c);
        record(c, n, REC_A0, c.g[A0][0] as u32);
        if unwind_due(c, n) {
            return;
        }
        answer_void(c);
    }

    fn fake_load_matrix(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_load_matrix),
                ssx3_ee::s13::f_00395c38__generated,
            );
        }
        let n = next_call(c);
        record(c, n, REC_A0, c.g[A0][0] as u32);
        record(c, n, REC_A1, c.g[A1][0] as u32);
        if unwind_due(c, n) {
            return;
        }
        answer_void(c);
    }

    fn fake_screen_width(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_screen_width),
                ssx3_ee::s13::f_00395330__generated,
            );
        }
        let n = next_call(c);
        record(c, n, REC_A0, c.g[A0][0] as u32);
        if unwind_due(c, n) {
            return;
        }
        c.g[V0][0] = sx(c.bus.read32(CFG + CFG_WIDTH));
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_screen_height(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_screen_height),
                ssx3_ee::s13::f_00395350__generated,
            );
        }
        let n = next_call(c);
        record(c, n, REC_A0, c.g[A0][0] as u32);
        if unwind_due(c, n) {
            return;
        }
        c.g[V0][0] = sx(c.bus.read32(CFG + CFG_HEIGHT));
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_set_viewport(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_set_viewport),
                ssx3_ee::s12::f_00376a70__generated,
            );
        }
        let n = next_call(c);
        record(c, n, REC_A0, c.g[A0][0] as u32);
        record(c, n, REC_F12, c.f[12]);
        record(c, n, REC_F13, c.f[13]);
        record(c, n, REC_F14, c.f[14]);
        record(c, n, REC_F15, c.f[15]);
        if unwind_due(c, n) {
            return;
        }
        answer_void(c);
    }

    fn fake_set_ortho(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_set_ortho),
                ssx3_ee::s12::f_00377458__generated,
            );
        }
        let n = next_call(c);
        record(c, n, REC_A0, c.g[A0][0] as u32);
        record(c, n, REC_A2, c.g[A2][0] as u32);
        record(c, n, REC_F12, c.f[12]);
        record(c, n, REC_F13, c.f[13]);
        record(c, n, REC_F14, c.f[14]);
        record(c, n, REC_F15, c.f[15]);
        record(c, n, REC_F16, c.f[16]);
        record(c, n, REC_F17, c.f[17]);
        if unwind_due(c, n) {
            return;
        }
        answer_void(c);
    }

    fn fake_math_cos(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_math_cos),
                ssx3_ee::s10::f_0031c040__generated,
            );
        }
        let n = next_call(c);
        record(c, n, REC_F12, c.f[12]);
        if unwind_due(c, n) {
            return;
        }
        // Deterministic answer that depends on the angle in f12; both sides call the same fake.
        c.f[0] = c.f[12];
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_draw_sprite(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_draw_sprite),
                ssx3_ee::s12::f_00377cf0__generated,
            );
        }
        let n = next_call(c);
        record(c, n, REC_A0, c.g[A0][0] as u32);
        let pos = c.g[A1][0] as u32;
        for i in 0..4u32 {
            let __v = c.bus.read32(pos.wrapping_add(4 * i));
            record(c, n, REC_POS + 4 * i, __v);
        }
        let size = c.g[A2][0] as u32;
        for i in 0..2u32 {
            let __v = c.bus.read32(size.wrapping_add(4 * i));
            record(c, n, REC_SIZE + 4 * i, __v);
        }
        let uv0 = c.g[A3][0] as u32;
        for i in 0..2u32 {
            let __v = c.bus.read32(uv0.wrapping_add(4 * i));
            record(c, n, REC_UV0 + 4 * i, __v);
        }
        let uv1 = c.g[T0][0] as u32;
        for i in 0..2u32 {
            let __v = c.bus.read32(uv1.wrapping_add(4 * i));
            record(c, n, REC_UV1 + 4 * i, __v);
        }
        let colour = c.g[T1][0] as u32;
        for i in 0..4u32 {
            let __v = c.bus.read32(colour.wrapping_add(4 * i));
            record(c, n, REC_COLOUR + 4 * i, __v);
        }
        if unwind_due(c, n) {
            return;
        }
        answer_void(c);
    }

    fn arm(c: &mut Cpu) {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_003765B8),
                fake_push_view,
                prev_cell(fake_push_view),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_00376768),
                fake_pop_view,
                prev_cell(fake_pop_view),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_00376A70),
                fake_set_viewport,
                prev_cell(fake_set_viewport),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_00377458),
                fake_set_ortho,
                prev_cell(fake_set_ortho),
            );
            hook(
                addr_of_mut!(ssx3_ee::s12::OVERRIDE_00377CF0),
                fake_draw_sprite,
                prev_cell(fake_draw_sprite),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_00395330),
                fake_screen_width,
                prev_cell(fake_screen_width),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_00395350),
                fake_screen_height,
                prev_cell(fake_screen_height),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_003956E8),
                fake_push_matrix,
                prev_cell(fake_push_matrix),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_00395730),
                fake_pop_matrix,
                prev_cell(fake_pop_matrix),
            );
            hook(
                addr_of_mut!(ssx3_ee::s13::OVERRIDE_00395C38),
                fake_load_matrix,
                prev_cell(fake_load_matrix),
            );
            hook(
                addr_of_mut!(ssx3_ee::s10::OVERRIDE_0031C040),
                fake_math_cos,
                prev_cell(fake_math_cos),
            );
        });
        c.bus.write32(GATE, MAGIC);
    }

    fn set_slot(c: &mut Cpu, off: u32, delta: i16, fn_addr: u32) {
        c.bus.write16(VT + off, delta as u16);
        c.bus.write32(VT + off + 4, fn_addr);
    }

    fn prepare(c: &mut Cpu, seed: u32) -> Rng {
        let mut r = fakes::machine(c, seed, MAGIC as u64 ^ ENTRY as u64, 0);
        c.pc = ENTRY;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        put64(c, RESULT, 0);
        put32(c, CFG + CFG_CALL_INDEX, 0);
        put32(c, CFG + CFG_UNWIND_AT, u32::MAX);

        fill(c, &mut r, SELF, 0x80 / 4);
        put32(c, SELF + LOAD_INDICATOR_PHASE, r.edge_f32());
        put32(c, SELF + LOAD_INDICATOR_FIELD_4, r.edge_f32());

        fill(c, &mut r, APP, 0x100 / 4);
        put32(c, APP + APP_LOAD_ICON_TEXTURE, r.next_u32());

        fill(c, &mut r, STATES, 0x200 / 4);
        fill(c, &mut r, VT, 0x400 / 4);
        fill(c, &mut r, GFX, 0x1200 / 4);
        put32(c, GFX + GFX_CUR_STATE, STATE_TOP);
        put32(c, GFX + GFX_VTABLE, VT);
        fill(c, &mut r, 0x0050_1420, STATE_SIZE / 4);

        set_slot(c, 0x50, delta_for(seed, 0, &mut r), SCREEN_WIDTH_FN);
        set_slot(c, 0x58, delta_for(seed, 1, &mut r), SCREEN_HEIGHT_FN);
        set_slot(c, 0xa8, delta_for(seed, 2, &mut r), PUSH_VIEW_FN);
        set_slot(c, 0xb0, delta_for(seed, 3, &mut r), POP_VIEW_FN);
        set_slot(c, 0xb8, delta_for(seed, 4, &mut r), SET_VIEWPORT_FN);
        set_slot(c, 0xd0, delta_for(seed, 5, &mut r), SET_ORTHO_FN);
        set_slot(c, 0xf8, delta_for(seed, 6, &mut r), PUSH_MATRIX_FN);
        set_slot(c, 0x100, delta_for(seed, 7, &mut r), POP_MATRIX_FN);
        set_slot(c, 0x110, delta_for(seed, 8, &mut r), LOAD_MATRIX_FN);
        set_slot(c, 0x270, delta_for(seed, 9, &mut r), DRAW_SPRITE_FN);

        put32(c, GAME_GP.wrapping_sub(GP_GFX), GFX);
        put32(c, GAME_GP.wrapping_sub(GP_APP), APP);
        let two_pi = if seed % 3 == 0 {
            0x40c9_0fdb
        } else {
            r.edge_f32()
        };
        let pos_x = if seed % 3 == 1 {
            0x4415_c000
        } else {
            r.edge_f32()
        };
        let pos_y = if seed % 3 == 2 {
            0x43de_8000
        } else {
            r.edge_f32()
        };
        put32(c, GAME_GP.wrapping_sub(GP_TWO_PI), two_pi);
        put32(c, GAME_GP.wrapping_sub(GP_POS_X), pos_x);
        put32(c, GAME_GP.wrapping_sub(GP_POS_Y), pos_y);

        // Screen widths/heights: both the ordinary and the high-bit (negative 64-bit)
        // conversion branches, with zero, small, maximum and edge values.
        let width = if seed & 1 != 0 {
            match (seed / 4) % 4 {
                0 => 0x8000_0000,
                1 => 0xffff_ffff,
                2 => 0x8000_0001,
                _ => r.next_u32() | 0x8000_0000,
            }
        } else {
            match (seed / 4) % 4 {
                0 => 0,
                1 => 1,
                2 => 640,
                _ => r.next_u32() & 0x7fff_ffff,
            }
        };
        let height = if seed & 2 != 0 {
            match (seed / 2) % 4 {
                0 => 0x8000_0000,
                1 => 0xffff_ffff,
                2 => 0x7fff_fffe | 0x8000_0000,
                _ => r.next_u32() | 0x8000_0000,
            }
        } else {
            match (seed / 2) % 4 {
                0 => 0,
                1 => 1,
                2 => 480,
                _ => r.next_u32() & 0x7fff_ffff,
            }
        };
        put32(c, CFG + CFG_WIDTH, width);
        put32(c, CFG + CFG_HEIGHT, height);
        if seed % 8 == 7 {
            put32(c, CFG + CFG_UNWIND_AT, (seed / 8) % 11);
        }

        for i in 0..(CALL_SLOTS * REC_BYTES / 4) {
            put32(c, JOURNAL + 4 * i, 0);
        }

        c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
        c.g[A1][0] = full64(&mut r);
        c.g[A2][0] = full64(&mut r);
        c.g[A3][0] = full64(&mut r);
        arm(c);
        r
    }

    fn old_load_indicator_render(c: &mut Cpu) {
        ssx3_ee::s06::f_00231fc0__generated(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn new_load_indicator_render(c: &mut Cpu) {
        a_load_indicator_render(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    /// `LoadIndicator_Render`: every branch is reached: the screen-width signed and unsigned
    /// (high-bit) conversion paths and the screen-height paths (all four sign combinations over
    /// seeds); `SetViewport`/`SetOrtho`/`DrawSprite3D` with f12..f17 and the vector/colour
    /// contents; vtable deltas 0, +4, -4, 0x7ffc, i16::MIN and random aligned; edge and real
    /// phase/2pi/position/colour bits; state copy/patches and the texture halfword; and an unwind
    /// at call 0..7 (seeds 7 mod 8) as well as none. No branch or loop is unreachable.
    #[test]
    fn load_indicator_render_boundary() {
        fakes::boundary(
            old_load_indicator_render,
            new_load_indicator_render,
            64,
            &|c, seed| {
                let _ = prepare(c, seed);
            },
        );
    }
}
