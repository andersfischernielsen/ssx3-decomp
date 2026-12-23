//! `boardwakefx_10` (visualfx): the lens-FX source projection/visibility passes and the
//! snowfall update/render pair from `src/visualfx/boardwakefx.cpp` (cluster n27, list
//! `list-n27-visualfx-boardwakefx-10`).
//!
//! Held out of `TYPED` under Rule 4 (private guest-stack scratch written by a legacy callee and
//! read back by the body; the old register-level bodies stay in `ssx3-game`):
//!
//! - `LensFX_ProjectSource` (0x002e2b00): its `0xc0`-byte frame holds the 16-byte projected
//!   screen vector `scr` at `frame+0x10..0x1f`, written through `a0` by the projector virtual
//!   slot (`camera+0x10d8`, slot `+0x2e0`, call return `0x002e2b98`), and read back by the body
//!   (`x/y` at `frame+0x10/+0x14`, `depth z` at `frame+0x18`). The same slot is called again
//!   with `a0 = frame+0x40` (call return `0x002e2dc0`) to write the 16-byte offset-projected
//!   vector `sc`, whose `z` at `frame+0x48` is read back into `lens+0x24`. Frontier: the
//!   16-byte callee-written `scr` at `frame+0x10..0x1f` and the 16-byte callee-written `sc` at
//!   `frame+0x40..0x4f` (the homogeneous source point at `frame+0x00..0x0f` is typed-filled and
//!   only lent to the calls).
//! - `LensFX_UpdateSourceVisibility` (0x002e3130): its `0xc0`-byte frame holds a 4-byte
//!   occlusion-query result at `frame+0x00` for the source loop (call return `0x002e31b8`) and
//!   another at `frame+0x04` for the element loop (call return `0x002e32a8`), each zeroed
//!   before the call and written through `a2` by the occlusion object's virtual slot `+0x20`
//!   (`occlusion+0x24`). The body reads `frame+0x00` back into the source's visibility at
//!   `source+0x6274` when the call returns non-zero, and `frame+0x04` back into the element's
//!   colour at `element+0x40`. Frontier: the 4-byte callee-written query outputs at
//!   `frame+0x00` and `frame+0x04`.
//!
//! `SnowFall_Update` (0x002e5da0) builds the two 0x40-byte weather records in a `0x120`-byte
//! `with_stack` frame from the gp override block or the sixteen world-painter weather getters,
//! passes each record's first value to the view's splash manager as `f12`, and lends the records
//! (typed-filled, read-only to `SnowBox_Update`) to the twelve snow boxes. `SnowFall_Render`
//! (0x002e6008) computes the current rider's movement in VU0, pushes and patches the renderer
//! state, copies the view matrix returned by the renderer's `+0x118` slot and replaces its
//! translation row from `0x004ff130`, computes the rider-colour tint on [`FpuF32`], then wraps
//! and renders every box owned by the current rider. Guest objects, globals, tables and
//! renderer state stay in RAM at their real addresses and layouts through the named offsets
//! below; calls into code that is still register-level (including the now-typed
//! `SnowBox_WrapOffset`/`SnowBox_Render` and weather getters, reached through their override
//! slots) go by address with whole 64-bit argument lanes so the call logs match the generated
//! bodies'. Not reproduced on purpose: cycle charges, guest stack frames and saved registers,
//! event back-edge delivery timing (native code charges no cycles, so the 60 Hz boundary
//! fixtures never make an event due), stale argument lanes for callees that ignore them, and
//! the incidental `v0` of `SnowFall_Update` (the old body's last callee/loaded word).
//! Kernel services: none.

use crate::abi::{arg, ret};
use crate::call::{call_ptr, Unwound, JOB_RA};
use crate::events::{deliver_event_here, event_due};
use crate::ps2f::FpuF32;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::vu0::Src;
use ssx3_ee_rt::Cpu;
use ssx3_game_base::race::{GameCamera, GameModule};

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const GET_SPLASH_MANAGER: u32 = 0x0023_06a8;
const SET_SNOW_AMOUNT: u32 = 0x002f_4330;
const SNOW_BOX_UPDATE: u32 = 0x002e_4f50;
const SNOW_BOX_WRAP_OFFSET: u32 = 0x002e_5430;
const SNOW_BOX_RENDER: u32 = 0x002e_55d8;

/// The sixteen `WorldPainter_GetWeatherNN(kind)` getters, in record order.
const WEATHER_GETTERS: [u32; 16] = [
    0x002e_e448,
    0x002e_e508,
    0x002e_e600,
    0x002e_e660,
    0x002e_e4c0,
    0x002e_e570,
    0x002e_e5b8,
    0x002e_e6a8,
    0x002e_e780,
    0x002e_e7c8,
    0x002e_e810,
    0x002e_e858,
    0x002e_e8a0,
    0x002e_e8e8,
    0x002e_e930,
    0x002e_e978,
];

// --- Guest data and field offsets. -------------------------------------------------------------

/// `gp - 0x848`: the app.
const GP_APP: u32 = 0x848;
/// `gp - 0x848`: the world (same slot as the app pointer base for the snow chains).
const GP_WORLD_APP: u32 = 0x848;
/// `gp + 0x164c`: non-zero when the weather comes from the override block.
const GP_WEATHER_OVERRIDE: u32 = 0x164c;
/// The eight override floats at `gp+0x1650..0x166c`, in record order.
const GP_OVERRIDE_F: [u32; 8] = [
    0x1650, 0x1654, 0x1668, 0x166c, 0x1658, 0x165c, 0x1660, 0x1664,
];
/// The override colour vectors at `D_005059B8` and `D_005059C8`.
const OVERRIDE_C0: u32 = 0x0050_59b8;
const OVERRIDE_C1: u32 = 0x0050_59c8;

/// `SnowFall` fields and stack frame sizes.
const SNOW_FALL_BOXES: u32 = 0x10;
const SNOW_FALL_BOX_COUNT: u32 = 12;
const SNOW_FALL_FRAME: u32 = 0x120;
const REC_SIZE: u32 = 0x40;

const VIEW_LOOP_HEAD: u32 = 0x002e_5e08;
const BOX_LOOP_HEAD: u32 = 0x002e_5fb0;

/// `SnowFall_Render` globals and renderer/snow-box layout.
const GP_RENDER_DISABLE: u32 = 0x1434;
const GP_FOG_FLAG: u32 = 0x1670;
const GP_GRAPHICS_MAN: u32 = 0x2a90;
const GP_TINT_SCALE: u32 = 0x3a04;
const RENDERER_STATE_TOP: u32 = 0xe84;
const RENDERER_STATE_TEX: u32 = 0xf70;
const RENDERER_VTABLE: u32 = 0x10d8;
const RENDERER_GET_VIEW: u32 = 0x118;
const RENDER_STATE_BYTES: u32 = 0x14;
const RENDER_STATE_TEMPLATE: u32 = 0x0050_1420;
const VIEW_ORIGIN: u32 = 0x004f_f130;
#[cfg(test)]
const RIDER_COLOUR: u32 = 0x80;
const SNOW_RENDER_FRAME: u32 = 0xf0;
const BOX_LOOP_HEAD_RENDER: u32 = 0x002e_6248;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.bus.read32(a)
}

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.bus.write32(a, v);
}

/// A 64-bit unaligned load (`ldl`/`ldr` pair semantics).
fn load_u64_unaligned(c: &mut Cpu, a: u32) -> u64 {
    let mut v = 0u64;
    for i in 0..8u32 {
        v |= (c.bus.read8(a.wrapping_add(i)) as u64) << (8 * i);
    }
    v
}

/// A 64-bit unaligned store (`sdl`/`sdr` pair semantics).
fn store_u64_unaligned(c: &mut Cpu, a: u32, v: u64) {
    for i in 0..8u32 {
        c.bus.write8(a.wrapping_add(i), (v >> (8 * i)) as u8);
    }
}

/// Copy a 20-byte render-state record with the old unaligned 8 + 8 + 4 grouping (all reads
/// before the stores, as the old `ldl`/`ldr`/`sdl`/`sdr` sequence).
fn copy_render_state20(c: &mut Cpu, src: u32, dst: u32) {
    let lo = load_u64_unaligned(c, src);
    let hi = load_u64_unaligned(c, src.wrapping_add(8));
    let word = rd32(c, src.wrapping_add(0x10));
    store_u64_unaligned(c, dst, lo);
    store_u64_unaligned(c, dst.wrapping_add(8), hi);
    wr32(c, dst.wrapping_add(0x10), word);
}

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
#[inline]
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    for (r, v) in [A0, A1, A2, A3, T0, T1, T2, T3].into_iter().zip(regs) {
        c.g[r][0] = v;
    }
    call_ptr(c, target, JOB_RA)?;
    Ok(c.g[V0][0])
}

/// A stack buffer bridge: `bytes` below `sp` (16-byte aligned), restored on success.
fn with_stack<T>(c: &mut Cpu, bytes: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let stack = c.g[SP][0];
    let buffer = (stack as u32).wrapping_sub(bytes) & !0xf;
    c.g[SP][0] = sx(buffer);
    let result = f(c, buffer);
    if result.is_ok() {
        c.g[SP][0] = stack;
    }
    result
}

// --- LensFX_ProjectSource (0x2e2b00) is held out of TYPED (see the module doc). ----------------
// --- LensFX_UpdateSourceVisibility (0x2e3130) is held out of TYPED (see the module doc). ------

// --- SnowFall_Update (0x2e5da0). ---------------------------------------------------------------

/// `void SnowFall_Update(SnowFall* self)` (0x2e5da0): for each view, fill the 0x40-byte weather
/// record from the gp override block when `gp+0x164c` is set, else from the sixteen weather
/// getters for kind 6 (view 0) or 7, pass the record's `f[0]` to that view's splash manager as
/// `f12`, then update each of the twelve snow boxes with the record selected by its view index.
pub fn snowfall_update(c: &mut Cpu, this: u32) -> R<()> {
    with_stack(c, SNOW_FALL_FRAME, |c, base| -> R<()> {
        let gp = c.g[GP][0] as u32;
        let app = c.lw(gp.wrapping_sub(GP_APP)) as u32;
        let game = c.lw(app.wrapping_add(0x84)) as u32;
        let weather = c.read_object::<GameModule, _>(game, |g| g.view_man);
        let views = c.lw(weather.wrapping_add(0x10));
        let mut view: u32 = 0;
        let mut rec_ptr = base;
        if views != 0 {
            let mut override_flag = c.lw(gp.wrapping_add(GP_WEATHER_OVERRIDE));
            loop {
                let gp_now = c.g[GP][0] as u32;
                c.lwc1(0, gp_now.wrapping_add(GP_OVERRIDE_F[0]));
                if override_flag != 0 {
                    for (i, &off) in GP_OVERRIDE_F.iter().enumerate().skip(1) {
                        c.lwc1(i, gp_now.wrapping_add(off));
                    }
                    for k in 0..4u32 {
                        c.lwc1(8 + k as usize, OVERRIDE_C0.wrapping_add(4 * k));
                    }
                    for k in 0..4u32 {
                        c.lwc1(12 + k as usize, OVERRIDE_C1.wrapping_add(4 * k));
                    }
                    for f in 0..16u32 {
                        c.swc1(f as usize, rec_ptr.wrapping_add(4 * f));
                    }
                } else {
                    let kind = if view == 0 { 6u32 } else { 7u32 };
                    for (n, &getter) in WEATHER_GETTERS.iter().enumerate() {
                        call_full(c, getter, [sx(kind) as u64, 0, 0, 0, 0, 0, 0, 0])?;
                        let slot = rec_ptr.wrapping_add(4 * n as u32);
                        c.swc1(0, slot);
                    }
                }

                // 0x2e5f5c: the view's splash manager gets the record's f[0].
                let gp_now = c.g[GP][0] as u32;
                let app_now = c.lw(gp_now.wrapping_sub(GP_APP)) as u32;
                let game_now = c.lw(app_now.wrapping_add(0x84));
                let view_arg = sx(view) as u64;
                view = view.wrapping_add(1);
                let splash = call_full(
                    c,
                    GET_SPLASH_MANAGER,
                    [game_now, view_arg, 0, 0, 0, 0, 0, 0],
                )?;
                c.lwc1(12, rec_ptr);
                rec_ptr = rec_ptr.wrapping_add(REC_SIZE);
                call_full(c, SET_SNOW_AMOUNT, [splash, 0, 0, 0, 0, 0, 0, 0])?;

                let gp_now = c.g[GP][0] as u32;
                let app_now = c.lw(gp_now.wrapping_sub(GP_APP)) as u32;
                let game_now = c.lw(app_now.wrapping_add(0x84)) as u32;
                let weather_now = c.read_object::<GameModule, _>(game_now, |g| g.view_man);
                let count = c.lw(weather_now.wrapping_add(0x10));
                let override_next = c.lw(gp_now.wrapping_add(GP_WEATHER_OVERRIDE));
                let more = (sx(view) as u64) < count;
                if !more {
                    break;
                }
                if event_due(c) {
                    deliver_event_here(c, VIEW_LOOP_HEAD);
                }
                override_flag = override_next;
            }
        }

        // 0x2e5fa0: the twelve boxes (S1 counts down from 11).
        let slots_base = this.wrapping_add(SNOW_FALL_BOXES);
        let mut slot_ptr = slots_base;
        let mut box_full = c.lw(slot_ptr);
        for i in 0..SNOW_FALL_BOX_COUNT {
            slot_ptr = slot_ptr.wrapping_add(4);
            let current = box_full;
            if current != 0 {
                let box_ptr = current as u32;
                let view_idx = c.lw(box_ptr) as u32;
                let rec = sx(base.wrapping_add(view_idx.wrapping_shl(6))) as u64;
                call_full(c, SNOW_BOX_UPDATE, [current, rec, 0, 0, 0, 0, 0, 0])?;
            }
            if i + 1 == SNOW_FALL_BOX_COUNT {
                break;
            }
            box_full = c.lw(slot_ptr);
            if event_due(c) {
                deliver_event_here(c, BOX_LOOP_HEAD);
            }
        }
        Ok(())
    })
}

// --- SnowFall_Render (0x2e6008). ---------------------------------------------------------------

/// `void SnowFall_Render(SnowFall* self)` (0x2e6008): unless `gp+0x1434` is set, compute the
/// current rider's movement, push/patch the renderer state, copy the view matrix with the
/// origin row, compute the rider colour tint, wrap and render the boxes of the current rider,
/// and pop the render state. Returns the sign-extended word left in `v0` (the disable word, or
/// the popped state top).
pub fn snow_fall_render(c: &mut Cpu, this: u32) -> R<u64> {
    let gp = c.g[GP][0] as u32;
    let disable = c.lw(gp.wrapping_add(GP_RENDER_DISABLE));
    if disable != 0 {
        return Ok(disable);
    }
    with_stack(c, SNOW_RENDER_FRAME, |c, base| -> R<u64> {
        let gp = c.g[GP][0] as u32;
        // The current rider k and its movement since the last frame.
        let world = c.lw(gp.wrapping_sub(GP_WORLD_APP)) as u32;
        let game = c.lw(world.wrapping_add(0x84)) as u32;
        let manager = c.read_object::<GameModule, _>(game, |g| g.view_man);
        let k_full = c.lw(manager.wrapping_add(0x14));
        let k = k_full as u32;
        let rider_list = sx(manager.wrapping_add(k.wrapping_shl(2))) as u32;
        let rider = c.lw(rider_list.wrapping_add(4)) as u32;
        let last = this.wrapping_add(k.wrapping_shl(4));
        let t0 = base;
        let t10 = base.wrapping_add(0x10);
        let t20 = base.wrapping_add(0x20);
        // The view camera's eye (`GameCamera.eye`).
        let eye = c.read_object::<GameCamera, _>(rider, |g| g.eye);
        let pos = eye.iter().rev().fold(0u128, |a, &w| a << 32 | w as u128);
        c.bus.write128(t0, pos);
        c.lqc2(3, t0);
        c.lqc2(4, last.wrapping_add(0x40));
        c.vu0().sub(0b1111, 5, 3, Src::Vec(4));
        c.sqc2(5, t20);
        let move_delta = c.bus.read128(t20);
        c.bus.write128(t10, move_delta);
        let rc = c.lw(gp.wrapping_add(GP_GRAPHICS_MAN)) as u32;
        c.bus.write128(last.wrapping_add(0x40), pos);

        // Push the render state: duplicate the top, then load the template.
        let top = c.lw(rc.wrapping_add(RENDERER_STATE_TOP)) as u32;
        copy_render_state20(c, top, top.wrapping_add(RENDER_STATE_BYTES));
        let old_top = c.lw(rc.wrapping_add(RENDERER_STATE_TOP)) as u32;
        let new_top = old_top.wrapping_add(RENDER_STATE_BYTES);
        c.sw(rc.wrapping_add(RENDERER_STATE_TOP), sx(new_top));
        copy_render_state20(c, RENDER_STATE_TEMPLATE, new_top);

        // Word 1: bit 22 set; word 2: bits 5..9 = 7.
        let st = c.lw(rc.wrapping_add(RENDERER_STATE_TOP)) as u32;
        let v = (rd32(c, st.wrapping_add(4)) & 0xffbf_ffff) | 0x0040_0000;
        wr32(c, st.wrapping_add(4), v);
        let st = c.lw(rc.wrapping_add(RENDERER_STATE_TOP)) as u32;
        let v = (rd32(c, st.wrapping_add(8)) & 0xffff_fc1f) | 0xe0;
        wr32(c, st.wrapping_add(8), v);

        // Word 1 bits 2..6: 7 with the fog flag, else 5.
        let fog = c.lw(gp.wrapping_add(GP_FOG_FLAG)) != 0;
        let st = c.lw(rc.wrapping_add(RENDERER_STATE_TOP)) as u32;
        let v = (rd32(c, st.wrapping_add(4)) & 0xffff_ff83) | if fog { 0x1c } else { 0x14 };
        wr32(c, st.wrapping_add(4), v);

        // Word 1 bits 0..1 = 2; word 2 bits 10..28 cleared; texture.
        let st = c.lw(rc.wrapping_add(RENDERER_STATE_TOP)) as u32;
        let v = (rd32(c, st.wrapping_add(4)) & 0xffff_fffc) | 2;
        wr32(c, st.wrapping_add(4), v);
        let st = c.lw(rc.wrapping_add(RENDERER_STATE_TOP)) as u32;
        let v = rd32(c, st.wrapping_add(8)) & 0xe000_03ff;
        wr32(c, st.wrapping_add(8), v);
        let top = c.lw(rc.wrapping_add(RENDERER_STATE_TOP)) as u32;
        let tex = c.lw(rc.wrapping_add(RENDERER_STATE_TEX));
        c.sh(top.wrapping_add(0x10), tex);

        // The view matrix (renderer vtable +0x118) into frame+0x30.
        let vt = c.lw(rc.wrapping_add(RENDERER_VTABLE)) as u32;
        let delta = c.lh(vt.wrapping_add(RENDERER_GET_VIEW)) as u32;
        let method = c.lw(vt.wrapping_add(RENDERER_GET_VIEW + 4)) as u32;
        let this_arg = sx(rc.wrapping_add(delta));
        let viewed = call_full(c, method, [this_arg, 0, 0, 0, 0, 0, 0, 0])?;
        let src = viewed as u32;
        let mat = base.wrapping_add(0x30);
        for i in 0..4u32 {
            c.lqc2(1 + i as usize, src.wrapping_add(0x10 * i));
        }
        for i in 0..4u32 {
            c.sqc2(1 + i as usize, mat.wrapping_add(0x10 * i));
        }
        let origin = c.bus.read128(VIEW_ORIGIN);
        c.bus.write128(base.wrapping_add(0x60), origin);

        // The tint: rider colour (+0x80) * scale - 0.5.
        let gp_now = c.g[GP][0] as u32;
        let world2 = c.lw(gp_now.wrapping_sub(GP_WORLD_APP)) as u32;
        let game2 = c.lw(world2.wrapping_add(0x84)) as u32;
        let manager2 = c.read_object::<GameModule, _>(game2, |g| g.view_man);
        let k2 = c.lw(manager2.wrapping_add(0x14)) as u32;
        let rider2_ptr = manager2.wrapping_add(k2.wrapping_shl(2));
        let rider2 = c.lw(rider2_ptr.wrapping_add(4)) as u32;
        // The view camera's direction (`GameCamera.direction`).
        let colour = c.read_object::<GameCamera, _>(rider2, |g| g.direction);
        let scale = FpuF32(c.lw(gp_now.wrapping_sub(GP_TINT_SCALE)) as u32);
        let offset = FpuF32(0xbf00_0000);
        let tint_r = (FpuF32(colour[0]) * scale) + offset;
        let tint_g = (FpuF32(colour[1]) * scale) + offset;
        let tint_b = (FpuF32(colour[2]) * scale) + offset;

        // The twelve snow boxes.
        let slots_base = this.wrapping_add(SNOW_FALL_BOXES);
        let mut slot_ptr = slots_base;
        let mut box_full = c.lw(slot_ptr);
        for i in 0..SNOW_FALL_BOX_COUNT {
            let slot = slot_ptr;
            slot_ptr = slot_ptr.wrapping_add(4);
            let current = box_full;
            if current != 0 {
                let box_ptr = current as u32;
                let owner = c.lw(box_ptr);
                if owner == k_full {
                    call_full(
                        c,
                        SNOW_BOX_WRAP_OFFSET,
                        [
                            current,
                            sx(base.wrapping_add(0x10)) as u64,
                            0,
                            0,
                            0,
                            0,
                            0,
                            0,
                        ],
                    )?;
                    let box_full2 = c.lw(slot);
                    c.f[12] = tint_r.0;
                    c.f[13] = tint_g.0;
                    c.f[14] = tint_b.0;
                    call_full(
                        c,
                        SNOW_BOX_RENDER,
                        [box_full2, sx(mat) as u64, 0, 0, 0, 0, 0, 0],
                    )?;
                }
            }
            if i + 1 == SNOW_FALL_BOX_COUNT {
                break;
            }
            box_full = c.lw(slot_ptr);
            if event_due(c) {
                deliver_event_here(c, BOX_LOOP_HEAD_RENDER);
            }
        }

        // Pop the render state.
        let top = c.lw(rc.wrapping_add(RENDERER_STATE_TOP)) as u32;
        let popped = sx(top.wrapping_sub(RENDER_STATE_BYTES));
        c.sw(rc.wrapping_add(RENDERER_STATE_TOP), popped);
        Ok(popped)
    })
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        ret(c);
    }
}

fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        ret(c);
    }
}

fn a_snowfall_update(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = snowfall_update(c, arg(c, 0));
    done_void(c, ra, r);
}

fn a_snow_fall_render(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = snow_fall_render(c, arg(c, 0));
    done_u64(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x002e_5da0, a_snowfall_update, "SnowFall_Update"),
    (0x002e_6008, a_snow_fall_render, "SnowFall_Render"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(all(test, feature = "ee-reference"))]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell, FAKE};
    use crate::difftest::{fill, put_vec, Rng, DATA, GAME_GP};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, GP, RA, V0};
    use std::ptr::addr_of_mut;

    /// This module's gate word and magic (`target/gate/native/n27/gates.tsv` row
    /// `boardwakefx_10`).
    const GATE: u32 = DATA + 0x3e20;
    const MAGIC: u32 = 0x5e27_001a;
    /// Private fixture range `DATA + 0x174_0000 .. DATA + 0x178_0000`.
    const F: u32 = DATA + 0x174_0000;

    const CFG: u32 = F + 0x0000;
    const JOURNAL: u32 = F + 0x0100;
    const SELF: u32 = F + 0x2000;
    const APP: u32 = F + 0x3000;
    const GAME: u32 = F + 0x3100;
    const WEATHER: u32 = F + 0x3200;
    const BOX0: u32 = F + 0x4000;
    const RENDER_SELF: u32 = F + 0x10000;
    const RENDER_WORLD: u32 = F + 0x11000;
    const RENDER_GAME: u32 = F + 0x11100;
    const RENDER_MANAGER: u32 = F + 0x11200;
    const RENDER_RIDER0: u32 = F + 0x12000;
    const RENDER_BOX0: u32 = F + 0x14000;
    const RENDER_RC: u32 = F + 0x16000;
    const RENDER_STATE: u32 = F + 0x17000;
    const RENDER_VT: u32 = F + 0x18000;

    const CFG_GETTER_N: u32 = 0x00;
    const CFG_SPLASH_N: u32 = 0x04;
    const CFG_WRAP_N: u32 = 0x08;
    const CFG_RENDER_N: u32 = 0x0c;
    const CFG_BOX_N: u32 = 0x10;
    const CFG_SET_N: u32 = 0x18;

    const ENTRY_UPDATE: u32 = 0x002e_5da0;
    const ENTRY_RENDER: u32 = 0x002e_6008;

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

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.g[GP][0] = GAME_GP as u64;
        put64(c, CFG + 0, 0);
        put64(c, CFG + 8, 0);
        put64(c, CFG + 0x10, 0);
        put64(c, CFG + 0x18, 0);
        put32(c, GATE, MAGIC);
        r
    }

    // --- Gated fakes. -------------------------------------------------------------------------

    macro_rules! float_getter_fake {
        ($name:ident, $addr:literal, $gen:ident $(,)?) => {
            fn $name(c: &mut Cpu) {
                if c.bus.read32(GATE) != MAGIC {
                    return fall_back(c, prev_cell($name), ssx3_ee::s09::$gen);
                }
                let n = c.bus.read32(CFG + CFG_GETTER_N);
                c.bus.write32(CFG + CFG_GETTER_N, n.wrapping_add(1));
                let h = fakes::mix(($addr as u64) ^ ((n as u64) << 32) ^ MAGIC as u64);
                c.f[0] = (h as u32) ^ 0x3f80_0000;
                c.g[V0][0] = 0;
                c.pc = c.g[RA][0] as u32;
            }
        };
    }

    float_getter_fake!(fake_weather08, 0x002e_e448, f_002ee448__generated);
    float_getter_fake!(fake_weather18, 0x002e_e508, f_002ee508__generated);
    float_getter_fake!(fake_weather48, 0x002e_e600, f_002ee600__generated);
    float_getter_fake!(fake_weather50, 0x002e_e660, f_002ee660__generated);
    float_getter_fake!(fake_weather10, 0x002e_e4c0, f_002ee4c0__generated);
    float_getter_fake!(fake_weather20, 0x002e_e570, f_002ee570__generated);
    float_getter_fake!(fake_weather38, 0x002e_e5b8, f_002ee5b8__generated);
    float_getter_fake!(fake_weather40, 0x002e_e6a8, f_002ee6a8__generated);
    float_getter_fake!(fake_weather60, 0x002e_e780, f_002ee780__generated);
    float_getter_fake!(fake_weather68, 0x002e_e7c8, f_002ee7c8__generated);
    float_getter_fake!(fake_weather70, 0x002e_e810, f_002ee810__generated);
    float_getter_fake!(fake_weather78, 0x002e_e858, f_002ee858__generated);
    float_getter_fake!(fake_weather80, 0x002e_e8a0, f_002ee8a0__generated);
    float_getter_fake!(fake_weather88, 0x002e_e8e8, f_002ee8e8__generated);
    float_getter_fake!(fake_weather90, 0x002e_e930, f_002ee930__generated);
    float_getter_fake!(fake_weather98, 0x002e_e978, f_002ee978__generated);

    fn fake_splash_manager(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_splash_manager),
                ssx3_ee::s06::f_002306a8__generated,
            );
        }
        let n = c.bus.read32(CFG + CFG_SPLASH_N);
        c.bus.write32(CFG + CFG_SPLASH_N, n.wrapping_add(1));
        let h = fakes::mix((0x0023_06a8u64) ^ ((n as u64) << 32) ^ MAGIC as u64)
            | 0xdead_beef_0000_0000;
        c.g[V0][0] = h;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_set_snow_amount(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_set_snow_amount),
                ssx3_ee::s09::f_002f4330__generated,
            );
        }
        let n = c.bus.read32(CFG + CFG_SET_N);
        c.bus.write32(CFG + CFG_SET_N, n.wrapping_add(1));
        let base = JOURNAL + 0x600 + (n % 4) * 0x20;
        c.bus.write64(base, c.g[A0][0]);
        c.bus.write32(base + 8, c.f[12]);
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_snow_box_update(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_snow_box_update),
                ssx3_ee::s09::f_002e4f50__generated,
            );
        }
        let n = c.bus.read32(CFG + CFG_BOX_N);
        c.bus.write32(CFG + CFG_BOX_N, n.wrapping_add(1));
        let base = JOURNAL + (n % 16) * 0x60;
        c.bus.write64(base, c.g[A0][0]);
        let rec = c.g[A1][0] as u32;
        for w in 0..16u32 {
            let v = c.bus.read32(rec.wrapping_add(4 * w));
            c.bus.write32(base + 0x10 + 4 * w, v);
        }
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn journal_words(c: &mut Cpu, dst: u32, src: u32, words: u32) {
        for w in 0..words {
            let v = c.bus.read32(src.wrapping_add(4 * w));
            c.bus.write32(dst.wrapping_add(4 * w), v);
        }
    }

    fn fake_wrap_offset(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_wrap_offset),
                ssx3_ee::s09::f_002e5430__generated,
            );
        }
        let n = c.bus.read32(CFG + CFG_WRAP_N);
        c.bus.write32(CFG + CFG_WRAP_N, n.wrapping_add(1));
        let base = JOURNAL + 0x800 + (n % 16) * 0x40;
        c.bus.write64(base, c.g[A0][0]);
        let d = c.g[A1][0] as u32;
        journal_words(c, base + 0x10, d, 4);
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn fake_render_box(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_render_box),
                ssx3_ee::s09::f_002e55d8__generated,
            );
        }
        let n = c.bus.read32(CFG + CFG_RENDER_N);
        c.bus.write32(CFG + CFG_RENDER_N, n.wrapping_add(1));
        let base = JOURNAL + 0x1000 + (n % 16) * 0x80;
        c.bus.write64(base, c.g[A0][0]);
        let mat = c.g[A1][0] as u32;
        journal_words(c, base + 0x10, mat, 16);
        c.bus.write32(base + 0x60, c.f[12]);
        c.bus.write32(base + 0x64, c.f[13]);
        c.bus.write32(base + 0x68, c.f[14]);
        c.g[V0][0] = 0;
        c.pc = c.g[RA][0] as u32;
    }

    fn arm() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            macro_rules! hook_slot {
                ($slot:path, $fake:ident) => {
                    hook(addr_of_mut!($slot), $fake, prev_cell($fake));
                };
            }
            hook_slot!(ssx3_ee::s09::OVERRIDE_002EE448, fake_weather08);
            hook_slot!(ssx3_ee::s09::OVERRIDE_002EE508, fake_weather18);
            hook_slot!(ssx3_ee::s09::OVERRIDE_002EE600, fake_weather48);
            hook_slot!(ssx3_ee::s09::OVERRIDE_002EE660, fake_weather50);
            hook_slot!(ssx3_ee::s09::OVERRIDE_002EE4C0, fake_weather10);
            hook_slot!(ssx3_ee::s09::OVERRIDE_002EE570, fake_weather20);
            hook_slot!(ssx3_ee::s09::OVERRIDE_002EE5B8, fake_weather38);
            hook_slot!(ssx3_ee::s09::OVERRIDE_002EE6A8, fake_weather40);
            hook_slot!(ssx3_ee::s09::OVERRIDE_002EE780, fake_weather60);
            hook_slot!(ssx3_ee::s09::OVERRIDE_002EE7C8, fake_weather68);
            hook_slot!(ssx3_ee::s09::OVERRIDE_002EE810, fake_weather70);
            hook_slot!(ssx3_ee::s09::OVERRIDE_002EE858, fake_weather78);
            hook_slot!(ssx3_ee::s09::OVERRIDE_002EE8A0, fake_weather80);
            hook_slot!(ssx3_ee::s09::OVERRIDE_002EE8E8, fake_weather88);
            hook_slot!(ssx3_ee::s09::OVERRIDE_002EE930, fake_weather90);
            hook_slot!(ssx3_ee::s09::OVERRIDE_002EE978, fake_weather98);
            hook_slot!(ssx3_ee::s06::OVERRIDE_002306A8, fake_splash_manager);
            hook_slot!(ssx3_ee::s09::OVERRIDE_002F4330, fake_set_snow_amount);
            hook_slot!(ssx3_ee::s09::OVERRIDE_002E4F50, fake_snow_box_update);
            hook_slot!(ssx3_ee::s09::OVERRIDE_002E5430, fake_wrap_offset);
            hook_slot!(ssx3_ee::s09::OVERRIDE_002E55D8, fake_render_box);
        });
    }

    // --- SnowFall_Update. ---------------------------------------------------------------------
    // Branches: zero, one and two views; weather record from the override block and from all
    // sixteen getters (kind 6 for view 0, 7 for the rest, record values journalled by the box
    // fake); every box slot null or present, boxes of both records (view 0/1); splash manager
    // return passed through in all 64 bits to SetSnowAmount with f12 from each record's f0;
    // zero/non-zero f12/f13 at the splash call from incoming or override c1. Unwind
    // propagation is not exercised.

    fn old_update(c: &mut Cpu) {
        ssx3_ee::s09::f_002e5da0__generated(c);
    }
    fn new_update(c: &mut Cpu) {
        a_snowfall_update(c);
    }

    #[test]
    fn snowfall_update_boundary() {
        arm();
        fakes::boundary(old_update, new_update, 128, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_UPDATE);
            put32(c, GAME_GP.wrapping_sub(GP_APP), APP);
            put32(c, APP + 0x84, GAME);
            put32(c, GAME + 0x84, WEATHER);
            let views = [0u32, 1, 2][(seed % 3) as usize];
            put32(c, WEATHER + 0x10, views);
            let override_flag = if (seed / 3) % 2 == 0 { 0 } else { 1 };
            put32(c, GAME_GP.wrapping_add(GP_WEATHER_OVERRIDE), override_flag);
            for (i, &off) in GP_OVERRIDE_F.iter().enumerate() {
                put32(c, GAME_GP.wrapping_add(off), 0x3f00_0000 + i as u32 * 0x100);
            }
            for k in 0..8u32 {
                put32(c, OVERRIDE_C0 + 4 * k, 0x3f40_0000 + k as u32 * 0x100);
                put32(c, OVERRIDE_C1 + 4 * k, 0x3f80_0000 + k as u32 * 0x100);
            }
            fill(c, &mut r, SELF, 0x60 / 4);
            for i in 0..12u32 {
                let box_addr = if r.next_u32() % 3 == 0 {
                    0
                } else {
                    BOX0 + 0x80 * i
                };
                put32(c, SELF + SNOW_FALL_BOXES + 4 * i, box_addr);
                if box_addr != 0 {
                    let view_idx = if views >= 2 {
                        (r.next_u32() % 2) as u32
                    } else {
                        0
                    };
                    put32(c, box_addr, view_idx);
                }
            }
            c.g[A0][0] = high_bits(&mut r, seed) | SELF as u64;
            c.g[A1][0] = 0;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
            c.f[12] = r.edge_f32();
            c.f[13] = r.edge_f32();
        });
    }

    // --- SnowFall_Render. ---------------------------------------------------------------------
    // Branches: disable flag nonzero early return and zero; rider index k 0..3; rider movement
    // delta; all box slots null / present with matching and non-matching owners; wrap call and
    // render call with the copied matrix and translation row, tint r/g/b (including edge colour
    // floats), fog flag zero and nonzero, state top at both mod-8 alignments, positive and
    // negative vtable deltas; view-matrix virtual call through FAKE; wrap/render journalled.

    fn old_render(c: &mut Cpu) {
        ssx3_ee::s09::f_002e6008__generated(c);
        let v = c.g[V0][0];
        c.bus.write64(F + 0x80, v);
    }
    fn new_render(c: &mut Cpu) {
        a_snow_fall_render(c);
        let v = c.g[V0][0];
        c.bus.write64(F + 0x80, v);
    }

    #[test]
    fn snow_fall_render_boundary() {
        arm();
        fakes::boundary(old_render, new_render, 128, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_RENDER);
            let disable = if seed % 16 == 0 {
                [1u32, 0x8000_0000, 0xffff_ffff][((seed / 16) % 3) as usize]
            } else {
                0
            };
            put32(c, GAME_GP.wrapping_add(GP_RENDER_DISABLE), disable);
            put32(
                c,
                GAME_GP.wrapping_add(GP_FOG_FLAG),
                (r.next_u32() % 2) as u32,
            );
            put32(c, GAME_GP.wrapping_sub(GP_TINT_SCALE), 0.6f32.to_bits());
            put32(c, GAME_GP.wrapping_sub(GP_WORLD_APP), RENDER_WORLD);
            put32(c, RENDER_WORLD + 0x84, RENDER_GAME);
            put32(c, RENDER_GAME + 0x84, RENDER_MANAGER);
            for i in 0..4u32 {
                put32(c, RENDER_MANAGER + 4 + 4 * i, RENDER_RIDER0 + 0x100 * i);
            }
            let k = (seed % 4) as u32;
            put32(c, RENDER_MANAGER + 0x14, k);
            let rider = RENDER_RIDER0 + 0x100 * k;
            fill(c, &mut r, RENDER_RIDER0, 0x400 / 4);
            put_vec(
                c,
                rider + 0x20,
                [r.f32(10.0), r.f32(10.0), r.f32(10.0), r.f32(10.0)],
            );
            let mut colour = [0u32; 4];
            for w in 0..4u32 {
                colour[w as usize] = if (seed / 4) % 5 == 0 {
                    r.edge_f32()
                } else {
                    r.f32(0.7)
                };
            }
            put_vec(c, rider + RIDER_COLOUR, colour);
            fill(c, &mut r, RENDER_SELF, 0x100 / 4);
            for i in 0..12u32 {
                let box_addr = if r.next_u32() % 3 == 0 {
                    0
                } else {
                    RENDER_BOX0 + 0x40 * i
                };
                put32(c, RENDER_SELF + SNOW_FALL_BOXES + 4 * i, box_addr);
                if box_addr != 0 {
                    let owner = if r.next_u32() % 3 == 0 {
                        (k + 1) % 4
                    } else {
                        k
                    };
                    put32(c, box_addr, owner);
                }
            }
            put32(c, GAME_GP.wrapping_add(GP_GRAPHICS_MAN), RENDER_RC);
            let top = RENDER_STATE + 0x40 + if seed % 2 == 0 { 0 } else { 4 };
            put32(c, RENDER_RC + RENDERER_STATE_TOP, top);
            put32(c, RENDER_RC + RENDERER_STATE_TEX, r.next_u32());
            put32(c, RENDER_RC + RENDERER_VTABLE, RENDER_VT);
            let delta = if seed % 3 == 0 {
                0x0000u16
            } else if seed % 3 == 1 {
                (-8i16) as u16
            } else {
                ((r.next_u32() as i16) & !3) as u16
            };
            put16(c, RENDER_VT + RENDERER_GET_VIEW, delta);
            put32(c, RENDER_VT + RENDERER_GET_VIEW + 4, FAKE);
            fill(c, &mut r, RENDER_STATE, 0x200 / 4);
            fill(c, &mut r, RENDER_STATE_TEMPLATE, 8);
            fill(c, &mut r, VIEW_ORIGIN, 4);
            let view_ptr = DATA + (fakes::mix(FAKE as u64) as u32 & 0x3fff0);
            fill(c, &mut r, view_ptr, 16);
            c.g[A0][0] = high_bits(&mut r, seed) | RENDER_SELF as u64;
            c.g[A1][0] = 0;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
            c.f[12] = r.edge_f32();
            c.f[13] = r.edge_f32();
            c.f[14] = r.edge_f32();
        });
    }
}
