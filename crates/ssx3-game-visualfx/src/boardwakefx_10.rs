//! `boardwakefx_10` (visualfx): the lens-FX source projection/visibility passes and the
//! snowfall update/render pair from `src/visualfx/boardwakefx.cpp` (cluster n27, list
//! `list-n27-visualfx-boardwakefx-10`).
//!
//! `LensFX_ProjectSource` (0x002e2b00) and `LensFX_UpdateSourceVisibility` (0x002e3130) are
//! native: the screen/occlusion out-values the projector and occlusion virtual slots
//! (`*(gp+0x2a90)+0x10d8` slots `+0x2d8`/`+0x2e0`, `lens+0x649c` slot `+0x20`) write are lent
//! `with_stack` buffers filled by those calls and read back afterwards (accepted boundary views:
//! the slots are real virtual boundaries); everything the body derives from them (sample
//! rectangle, clipped rectangle, flare radius, projected offset, horizontal screen offset,
//! per-source and per-element visibility) is plain Rust over [`FpuF32`]/[`VuF32`].
//!
//! `SnowFall_Update` (0x002e5da0) builds the two 0x40-byte weather records in a `0x120`-byte
//! `with_stack` frame from the gp override block or the sixteen world-painter weather getters,
//! passes each record's first value to the view's splash manager as `f12`, and lends the records
//! (typed-filled, read-only to `SnowBox_Update`) to the twelve snow boxes. `SnowFall_Render`
//! (0x002e6008) computes the current rider's movement in VU0, pushes and patches the renderer
//! state, copies the view matrix returned by the renderer's `+0x118` slot and replaces its
//! translation row from `0x004ff130`, computes the rider-colour tint on [`FpuF32`], then wraps
//! and renders every box owned by the current rider.
//!
//! Typed state: the lens manager's view count, busy word and vtable word (`+0x6490..+0x64a0`)
//! through `ssx3_game_base::lens` (`read_lens_views`, `lens_vptr`); the view manager's
//! `m_uiNumView`, `m_uiCurrentView` and `PlayerCamera[]` through `ssx3_game_base::view_man`
//! (`view_count`, `current_view`, `view_camera`). Other guest objects, globals, tables and
//! renderer state stay in RAM at their real addresses and layouts through the named offsets
//! below; calls into code that is still register-level (including the now-typed
//! `SnowBox_WrapOffset`/`SnowBox_Render` and weather getters, reached through their override
//! slots) go by address with whole 64-bit argument lanes so the call logs match the generated
//! bodies'. The loops have no event back-edges (native code charges no cycles). Not reproduced
//! on purpose: cycle charges, guest stack frames and saved registers, stale argument lanes for
//! callees that ignore them, and the incidental `v0` of `SnowFall_Update` (the old body's last
//! callee/loaded word). Kernel services: none.

use crate::abi::{arg, arg64, ret};
use crate::call::{JOB_RA, Unwound, call_ptr};
use crate::lensfx_state::{FlareElement, FlareSet, LensFx, element_addr, list_count, set_addr};
use crate::ps2f::{FpuF32, VuF32};
use crate::snowstate::{SnowBox, SnowFall};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_ee_rt::vu0::Src;
use ssx3_game_base::lens::{lens_vptr, read_lens_views};
use ssx3_game_base::race::{GameCamera, GameModule};
use ssx3_game_base::view_man::{current_view, view_camera, view_count};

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

/// Stack frame sizes.
const SNOW_FALL_FRAME: u32 = 0x120;
const REC_SIZE: u32 = 0x40;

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

// --- LensFX_ProjectSource (0x2e2b00). ----------------------------------------------------------

/// `gp + 0x2a90`: the camera / graphics object; its projector vtable pointer sits at `+0x10d8`.
const LENS_CAMERA_GP: u32 = 0x2a90;
const CAM_PROJECTOR_VT: u32 = 0x10d8;
/// Projector slots: `IsOccluded(point)` and `Project(out, point)`.
const VT_OCCLUDED: u32 = 0x2d8;
const VT_PROJECT: u32 = 0x2e0;
/// Light source: world position and kind bits (`& 0x70`).
const SRC_POS: u32 = 0x1c;
const SRC_KIND: u32 = 0xc;
/// `gp - 0x3a40`, `gp - 0x3a3c`, `gp - 0x3a38`: depth scale, near limit, x-offset scale.
const GP_DEPTH_SCALE: u32 = 0x3a40;
const GP_NEAR_LIMIT: u32 = 0x3a3c;
const GP_X_OFFSET_SCALE: u32 = 0x3a38;

/// A gcc 2.9x vtable slot `{i16 delta; i16; u32 fn}` at `vt + off`: `(sign-extended delta, fn)`.
#[inline]
fn read_slot(c: &mut Cpu, vt: u32, off: u32) -> (u32, u32) {
    let delta = c.bus.read16(vt.wrapping_add(off)) as i16 as i32 as u32;
    let func = c.bus.read32(vt.wrapping_add(off.wrapping_add(4)));
    (delta, func)
}

#[inline]
fn rd_f(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(c.bus.read32(a))
}

#[inline]
fn wr_f(c: &mut Cpu, a: u32, v: FpuF32) {
    c.bus.write32(a, v.0);
}

/// `void LensFX_ProjectSource(LensFX* lens, View* view)` (0x2e2b00): project the flare's light
/// source onto the screen through the camera's projector. An occluded source clears both flags.
/// A visible one in front of the near plane gets a sample rectangle sized from its depth
/// (`clamp(800 d, 1, 16)` x `clamp(400 d, 1, 8)` pixels) centred on the projected point and
/// clipped to the view, a projected flare radius (80/100/200 world units by source kind `0x20`/
/// `0x10`/`0x40`, else 0) whose offset point is projected again for its depth, and a horizontal
/// screen offset normalised to -1..1. A source behind the near plane stays visible but off
/// screen.
///
/// The projector's out-vectors live in a lent 0x50-byte `with_stack` buffer (the real virtual
/// boundary): the homogeneous source point at `+0x00`, the projected screen vector at `+0x10`,
/// the offset-projected input at `+0x30` and its projection at `+0x40`.
pub fn lens_fx_project_source(c: &mut Cpu, lens_full: u64, view_full: u64) -> R<()> {
    let lens = lens_full as u32;
    let view = view_full as u32;
    let gp = c.g[GP][0] as u32;
    let cam = c.lw(gp.wrapping_add(LENS_CAMERA_GP)) as u32;
    let src = c.read_object::<FlareElement, _>(lens, |e| e.source);
    let pos = [
        c.bus.read32(src.wrapping_add(SRC_POS)),
        c.bus.read32(src.wrapping_add(SRC_POS + 4)),
        c.bus.read32(src.wrapping_add(SRC_POS + 8)),
    ];

    // Boundary: the projector virtual slots read and write these lent buffers.
    with_stack(c, 0x50, |c, buf| {
        let point = buf;
        let scr = buf.wrapping_add(0x10);
        let probe_in = buf.wrapping_add(0x30);
        let probe_out = buf.wrapping_add(0x40);
        wr32(c, point, pos[0]);
        wr32(c, point.wrapping_add(4), pos[1]);
        wr32(c, point.wrapping_add(8), pos[2]);
        wr32(c, point.wrapping_add(0xc), FpuF32::ONE.0);

        // Occluded?
        let vt = c.lw(cam.wrapping_add(CAM_PROJECTOR_VT)) as u32;
        let (delta, func) = read_slot(c, vt, VT_OCCLUDED);
        let occluded = call_full(
            c,
            func,
            [sx(cam.wrapping_add(delta)), sx(point), 0, 0, 0, 0, 0, 0],
        )?;
        if occluded != 0 {
            c.with_view::<FlareElement, _>(lens, |e| e.flags = [0; 2]);
            return Ok(());
        }

        // Project it: the screen vector (x, y, depth) comes back in `scr`.
        c.with_view::<FlareElement, _>(lens, |e| e.flags[0] = 1);
        let vt = c.lw(cam.wrapping_add(CAM_PROJECTOR_VT)) as u32;
        let (delta, func) = read_slot(c, vt, VT_PROJECT);
        for w in 0..4u32 {
            wr32(c, scr.wrapping_add(4 * w), 0);
        }
        call_full(
            c,
            func,
            [
                sx(scr),
                sx(cam.wrapping_add(delta)),
                sx(point),
                0,
                0,
                0,
                0,
                0,
            ],
        )?;
        let scr_x = rd_f(c, scr);
        let scr_y = rd_f(c, scr.wrapping_add(4));
        let depth = rd_f(c, scr.wrapping_add(8));
        let depth_scale = rd_f(c, gp.wrapping_sub(GP_DEPTH_SCALE));
        let near_limit = rd_f(c, gp.wrapping_sub(GP_NEAR_LIMIT));
        let scaled = depth * depth_scale;
        if scaled.le(near_limit) {
            // Behind the near plane: visible but not on screen.
            return Ok(());
        }

        // The sample rectangle from the depth.
        let w_raw = (scaled * FpuF32(0x4448_0000)).to_i32();
        let h_raw = (scaled * FpuF32(0x43c8_0000)).to_i32();
        let w = if w_raw <= 0 { 1 } else { w_raw.min(16) };
        let h = if h_raw <= 0 { 1 } else { h_raw.min(8) };

        // The rectangle around the projected point, clipped to the view.
        let sixteen = FpuF32(0x4180_0000);
        let eight = FpuF32(0x4100_0000);
        let four = FpuF32(0x4080_0000);
        let left = scr_x - eight;
        let top = scr_y - four;
        let [view_x, view_y, view_w, view_h] =
            c.read_object::<LensFx, _>(view, |f| f.viewport).map(FpuF32);
        let clipped_left = if FpuF32::ZERO.le(left) {
            left.min(view_x + view_w - sixteen)
        } else {
            FpuF32::ZERO
        };
        let clipped_top = if FpuF32::ZERO.le(top) {
            top.min(view_y + view_h - eight)
        } else {
            FpuF32::ZERO
        };
        let rect = [
            scr_x - FpuF32::from_i32(w >> 1),
            scr_y - FpuF32::from_i32(h >> 1),
            FpuF32::from_i32(w),
            FpuF32::from_i32(h),
            clipped_left,
            clipped_top,
            sixteen,
            eight,
        ];
        let src = c.with_view::<FlareElement, _>(lens, |e| {
            e.rect = rect.map(|v| v.0);
            e.flags[1] = 1;
            e.source
        });

        // The flare radius by source kind (0 for the other kinds).
        let kind = c.bus.read32(src.wrapping_add(SRC_KIND)) & 0x70;
        let radius = FpuF32(match kind {
            0x20 => 0x42a0_0000,
            0x10 => 0x42c8_0000,
            0x40 => 0x4348_0000,
            _ => 0,
        });

        // Project the point offset by the radius along the view axes (probe at `+0x30`).
        let matrix = c.read_object::<LensFx, _>(view, |f| f.matrix);
        let off_x = FpuF32(matrix[2]) * radius;
        let off_y = FpuF32(matrix[6]) * radius;
        let off_z = FpuF32(matrix[10]) * radius;
        wr_f(c, probe_out, off_x);
        wr_f(c, probe_out.wrapping_add(4), off_y);
        wr_f(c, probe_out.wrapping_add(8), off_z);
        wr32(c, probe_out.wrapping_add(0xc), 0);
        wr32(c, probe_in, (VuF32(pos[0]) - VuF32(off_x.0)).0);
        wr32(
            c,
            probe_in.wrapping_add(4),
            (VuF32(pos[1]) - VuF32(off_y.0)).0,
        );
        wr32(
            c,
            probe_in.wrapping_add(8),
            (VuF32(pos[2]) - VuF32(off_z.0)).0,
        );
        wr32(c, probe_in.wrapping_add(0xc), (VuF32::ONE - VuF32::ZERO).0);
        let vt = c.lw(cam.wrapping_add(CAM_PROJECTOR_VT)) as u32;
        let (delta, func) = read_slot(c, vt, VT_PROJECT);
        call_full(
            c,
            func,
            [
                sx(probe_out),
                sx(cam.wrapping_add(delta)),
                sx(probe_in),
                0,
                0,
                0,
                0,
                0,
            ],
        )?;
        let probe_depth = c.bus.read32(probe_out.wrapping_add(8));

        // The horizontal screen offset in -1..1.
        let scr_x = rd_f(c, scr);
        let [view_x, _, view_w, _] = c.read_object::<LensFx, _>(view, |f| f.viewport).map(FpuF32);
        let x_scale = rd_f(c, gp.wrapping_sub(GP_X_OFFSET_SCALE));
        let rel = scr_x - view_x;
        let norm = (rel + rel).div(view_w) - FpuF32::ONE;
        c.with_view::<FlareElement, _>(lens, |e| {
            e.depth = probe_depth;
            e.x_offset = (norm * x_scale).0;
        });
        Ok(())
    })
}

// --- LensFX_UpdateSourceVisibility (0x2e3130). -------------------------------------------------

#[cfg(test)]
const LENS_BUSY: u32 = 0x6494;
#[cfg(test)]
const LENS_SOURCE_COUNT: u32 = 0x6490;
#[cfg(test)]
const LENS_OCCLUSION: u32 = 0x649c;
/// What a missed query stores, from the record it asked about: for a set the word there, for an
/// element a word at the pointer there (the source of the element two lists on). The game's
/// queries never miss.
const SET_FALLBACK: u32 = 0x624;
const ELEMENT_FALLBACK: u32 = LensFx::LISTS * LensFx::LIST_SIZE + 0x20;
/// `gp + 0xa28`: occlusion queries enabled.
const GP_OCCLUSION_ON: u32 = 0xa28;

/// `occlusion->Query(lens, at, &out)` (the slot at `+0x20` of the vtable at `lens+0x649c`, the
/// typed `LensViews::vptr`): the lent 4-byte `out` is zeroed first and read back by the caller.
/// Returns the whole `v0`.
fn occlusion_query(c: &mut Cpu, lens: u32, at: u32, out: u32) -> R<u64> {
    wr32(c, out, 0);
    let vt = lens_vptr(c, lens);
    let (delta, func) = read_slot(c, vt, 0x20);
    // The query (`LensFX_v04`, or the native renderer's hook) reads the record through
    // `lens_query_record`: the typed element or set when one is live.
    call_full(
        c,
        func,
        [sx(lens.wrapping_add(delta)), sx(at), sx(out), 0, 0, 0, 0, 0],
    )
}

/// `void LensFX_UpdateSourceVisibility(LensFX* self)` (0x2e3130): refresh how visible each
/// lens-flare source is. Nothing while `+0x6494` is set. When the occlusion test is on
/// (`gp+0xa28`), each of the `+0x6490` sources (0x210-byte records from `+0x6070`) whose queried
/// halfword (`+0x609e`) is set asks the occlusion query and stores its result, or the source's
/// fallback (`+0x6694`), at `+0x6274`. Then for each list `i` (count at `+0x60 + 4 i`, 0x30-byte
/// elements at `+0x88 + 0x3000 i`) a queried element (halfword `+0xe`) stores the query result,
/// or else copies the value from the matching source element (at `+0x6088 + 0x3000 i`), into
/// its target's `+0x40` (the old code indexes the target by `+ 4 i`, kept).
///
/// The query outputs live in a lent 8-byte `with_stack` buffer (a real virtual boundary).
/// Returns the old body's final `v0` (the busy word; the occlusion word when no list loop runs;
/// else `(lists << 2)` sign-extended), which `LensFX_UpdateCallback` passes on.
pub fn lens_fx_update_source_visibility(c: &mut Cpu, this_full: u64) -> R<u64> {
    let this = this_full as u32;
    let busy = read_lens_views(c, this, |v| v.busy) as i32 as i64 as u64;
    if busy != 0 {
        return Ok(busy);
    }
    let gp = c.g[GP][0] as u32;
    let occlusion_on = c.lw(gp.wrapping_add(GP_OCCLUSION_ON));
    let mut count = read_lens_views(c, this, |v| v.view_count) as i64 as u64;
    let mut v0 = occlusion_on;

    // Boundary: the occlusion slot writes the lent query outputs (`+0` sources, `+4` elements).
    with_stack(c, 0x10, |c, buf| {
        if occlusion_on != 0 && (count as i64) > 0 {
            let mut i: u32 = 0;
            loop {
                let set = set_addr(c, this, i);
                if c.read_object::<FlareSet, _>(set, |s| s.flags[1]) != 0 {
                    let hit = occlusion_query(c, this, set, buf)?;
                    let visibility = if hit != 0 {
                        c.bus.read32(buf)
                    } else {
                        c.bus.read32(set.wrapping_add(SET_FALLBACK))
                    };
                    c.with_view::<FlareSet, _>(set, |s| s.intensity = visibility);
                }
                count = read_lens_views(c, this, |v| v.view_count) as i64 as u64;
                i = i.wrapping_add(1);
                let more = (sx(i) as i64) < (count as i64);
                if !more {
                    break;
                }
            }
            v0 = 0;
        }

        // The element lists.
        if (count as i64) > 0 {
            let mut list: u32 = 0;
            loop {
                let index_off = list.wrapping_shl(2);
                if list_count(c, this, list) > 0 {
                    let mut k: u32 = 0;
                    loop {
                        let at = element_addr(c, this, list, k);
                        let (target, on_screen) =
                            c.read_object::<FlareElement, _>(at, |e| (e.source, e.flags[1] != 0));
                        if on_screen {
                            let hit = occlusion_query(c, this, at, buf.wrapping_add(4))?;
                            let v = if hit != 0 {
                                c.bus.read32(buf.wrapping_add(4))
                            } else {
                                // The word can lie inside a flare set.
                                let from = at.wrapping_add(ELEMENT_FALLBACK);
                                let from = c.peek_span(from, 4, |c| c.bus.read32(from));
                                c.bus
                                    .read32(from.wrapping_add(index_off).wrapping_add(0x40))
                            };
                            let slot = target.wrapping_add(index_off).wrapping_add(0x40);
                            wr32(c, slot, v);
                        }
                        k = k.wrapping_add(1);
                        if k as i32 >= list_count(c, this, list) {
                            break;
                        }
                    }
                }
                let next = list.wrapping_add(1);
                let lists = read_lens_views(c, this, |v| v.view_count) as i64 as u64;
                v0 = sx(next.wrapping_shl(2));
                list = next;
                if !((sx(next) as i64) < (lists as i64)) {
                    break;
                }
            }
        }
        Ok(())
    })?;
    Ok(v0)
}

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
        let view_man = c.read_object::<GameModule, _>(game, |g| g.view_man);
        // `m_uiNumView`, sign-extended as the old `lw`.
        let views = sx(view_count(c, view_man));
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
                let view_man_now = c.read_object::<GameModule, _>(game_now, |g| g.view_man);
                let count = sx(view_count(c, view_man_now));
                let override_next = c.lw(gp_now.wrapping_add(GP_WEATHER_OVERRIDE));
                let more = (sx(view) as u64) < count;
                if !more {
                    break;
                }
                override_flag = override_next;
            }
        }

        // 0x2e5fa0: the twelve boxes (S1 counts down from 11), taken once:
        // a box update cannot change the manager's slots.
        let boxes = c.read_object::<SnowFall, _>(this, |f| f.boxes);
        for (i, &current) in boxes.iter().enumerate() {
            if current != 0 {
                let view_idx = c.read_object::<SnowBox, _>(current, |b| b.view);
                let rec = sx(base.wrapping_add(view_idx.wrapping_shl(6))) as u64;
                call_full(c, SNOW_BOX_UPDATE, [sx(current), rec, 0, 0, 0, 0, 0, 0])?;
            }
            if i + 1 == boxes.len() {
                break;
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
        // `m_uiCurrentView` (sign-extended as the old `lw`) and `PlayerCamera[k]`.
        let k_full = sx(current_view(c, manager));
        let k = k_full as u32;
        let rider = view_camera(c, manager, k);
        let t0 = base;
        let t10 = base.wrapping_add(0x10);
        let t20 = base.wrapping_add(0x20);
        // The view camera's eye (`GameCamera.eye`).
        let eye = c.read_object::<GameCamera, _>(rider, |g| g.eye);
        let pos = eye.iter().rev().fold(0u128, |a, &w| a << 32 | w as u128);
        // The typed last-eye vector of this view (the view manager holds
        // two cameras, so the current view is always one of the two).
        let old = c.read_object::<SnowFall, _>(this, |f| f.last_eye[k as usize]);
        let old_pos = old.iter().rev().fold(0u128, |a, &w| a << 32 | w as u128);
        c.bus.write128(t0, pos);
        c.bus.write128(t10, old_pos);
        c.lqc2(3, t0);
        c.lqc2(4, t10);
        c.vu0().sub(0b1111, 5, 3, Src::Vec(4));
        c.sqc2(5, t20);
        let move_delta = c.bus.read128(t20);
        c.bus.write128(t10, move_delta);
        let rc = c.lw(gp.wrapping_add(GP_GRAPHICS_MAN)) as u32;
        c.object::<SnowFall>(this).last_eye[k as usize] = eye;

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
        let k2 = current_view(c, manager2);
        let rider2 = view_camera(c, manager2, k2);
        // The view camera's direction (`GameCamera.direction`).
        let colour = c.read_object::<GameCamera, _>(rider2, |g| g.direction);
        let scale = FpuF32(c.lw(gp_now.wrapping_sub(GP_TINT_SCALE)) as u32);
        let offset = FpuF32(0xbf00_0000);
        let tint_r = (FpuF32(colour[0]) * scale) + offset;
        let tint_g = (FpuF32(colour[1]) * scale) + offset;
        let tint_b = (FpuF32(colour[2]) * scale) + offset;

        // The twelve snow boxes, taken once: wrapping/rendering a box
        // cannot change the manager's slots.
        let boxes = c.read_object::<SnowFall, _>(this, |f| f.boxes);
        for (i, &current) in boxes.iter().enumerate() {
            if current != 0 {
                let owner = sx(c.read_object::<SnowBox, _>(current, |b| b.view));
                if owner == k_full {
                    call_full(
                        c,
                        SNOW_BOX_WRAP_OFFSET,
                        [
                            sx(current),
                            sx(base.wrapping_add(0x10)) as u64,
                            0,
                            0,
                            0,
                            0,
                            0,
                            0,
                        ],
                    )?;
                    let box_full2 = sx(current);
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
            if i + 1 == boxes.len() {
                break;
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

fn a_lens_fx_project_source(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lens_fx_project_source(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

fn a_lens_fx_update_source_visibility(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = lens_fx_update_source_visibility(c, arg64(c, 0));
    done_u64(c, ra, r);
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
    (
        0x002e_2b00,
        a_lens_fx_project_source,
        "LensFX_ProjectSource",
    ),
    (
        0x002e_3130,
        a_lens_fx_update_source_visibility,
        "LensFX_UpdateSourceVisibility",
    ),
    (0x002e_5da0, a_snowfall_update, "SnowFall_Update"),
    (0x002e_6008, a_snow_fall_render, "SnowFall_Render"),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, FAKE, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, adopt_stale, fill, fresh, put_vec};
    use crate::lensfx_state::{halt_message, live_lens};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, GP, RA, V0};
    use ssx3_game_base::lens::LensViews;
    use ssx3_game_base::view_man::GameViewMan;
    use std::ptr::addr_of_mut;

    /// This module's gate word and magic (`target/gate/native/n27/gates.tsv` row
    /// `boardwakefx_10`).
    const GATE: u32 = DATA + 0x3e20;
    const MAGIC: u32 = 0x5e27_001a;
    /// Private fixture range `DATA + 0x174_0000 .. DATA + 0x178_0000`.
    const F: u32 = DATA + 0x174_0000;

    /// `SnowFall::boxes`.
    const SNOW_FALL_BOXES: u32 = 0x10;

    /// The boxes of a fixture lie this far apart.
    const BOX_SIZE: u32 = SnowBox::SIZE;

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

    // --- Gated fakes of the lens-FX virtual slots (the camera projector and the occlusion
    // object), at real function addresses the fixtures' vtables point at. -----------------------

    const PS_LENS: u32 = F + 0x20000;
    const PS_SRC: u32 = F + 0x20200;
    const PS_VIEW: u32 = F + 0x20400;
    const PS_CAM: u32 = F + 0x21000;
    const PS_VT: u32 = F + 0x22000;
    const PS_CFG: u32 = F + 0x23000;
    const PS_JOURNAL: u32 = F + 0x23100;
    const Q_CFG: u32 = F + 0x23800;
    const Q_JOURNAL: u32 = F + 0x23900;
    const Q_VT: u32 = F + 0x24000;
    const TARGETS: u32 = F + 0x30000;
    const RESULT_V0: u32 = F + 0x90;
    const PS_OCCLUDED_FN: u32 = 0x002e_4370;
    const PS_PROJECT_FN: u32 = 0x002e_4540;
    const Q_FN: u32 = 0x002e_4578;
    const ENTRY_PROJECT: u32 = 0x002e_2b00;
    const ENTRY_VISIBILITY: u32 = 0x002e_3130;

    // In a flare set and in an element.
    const SET_QUERIED: u32 = 0x2e;
    const SET_VISIBILITY: u32 = 0x204;
    const ELEMENT_SOURCE: u32 = 0x20;
    const ELEMENT_QUERIED: u32 = 0x2e;

    /// `IsOccluded(point)`: journals the point (16 bytes) and `this`, answers the whole `v0` the
    /// fixture forced at `PS_CFG+0`, unwinds when `PS_CFG+8` is set.
    fn fake_occluded(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_occluded),
                ssx3_ee::s09::f_002e4370__generated,
            );
        }
        let point = c.g[A1][0] as u32;
        for w in 0..4u32 {
            let v = c.bus.read32(point.wrapping_add(4 * w));
            c.bus.write32(PS_JOURNAL + 4 * w, v);
        }
        c.bus.write64(PS_JOURNAL + 0x10, c.g[A0][0]);
        c.g[V0][0] = c.bus.read64(PS_CFG);
        c.pc = if c.bus.read32(PS_CFG + 8) != 0 {
            0xdead_0000
        } else {
            c.g[RA][0] as u32
        };
    }

    /// `Project(out, point)`: journals `this` and the 16-byte input, fills the 16-byte `out` from
    /// the fixture's vector n (`PS_CFG+0x10+0x10*n`), unwinds at the call whose flag
    /// (`PS_CFG+0x30+4*n`) is set.
    fn fake_project(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_project),
                ssx3_ee::s09::f_002e4540__generated,
            );
        }
        let n = c.bus.read32(PS_CFG + 0x38);
        c.bus.write32(PS_CFG + 0x38, n.wrapping_add(1));
        let k = n % 2;
        let out = c.g[A0][0] as u32;
        let input = c.g[A2][0] as u32;
        let base = PS_JOURNAL + 0x40 + 0x20 * k;
        c.bus.write64(base, c.g[A1][0]);
        for w in 0..4u32 {
            let v = c.bus.read32(input.wrapping_add(4 * w));
            c.bus.write32(base + 8 + 4 * w, v);
            let v = c.bus.read32(PS_CFG + 0x10 + 0x10 * k + 4 * w);
            c.bus.write32(out.wrapping_add(4 * w), v);
        }
        c.g[V0][0] = 0;
        c.pc = if c.bus.read32(PS_CFG + 0x30 + 4 * k) != 0 {
            0xdead_0000
        } else {
            c.g[RA][0] as u32
        };
    }

    /// `Query(this, at, &out)`: journals `this`, `at`, the value of `out` before the call and the
    /// record at `at`,
    /// writes a hashed float to `out` (not at every call) and answers 0 or a hashed whole `v0`;
    /// unwinds at the call index in `Q_CFG+4`.
    fn fake_query(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_query),
                ssx3_ee::s09::f_002e4578__generated,
            );
        }
        let n = c.bus.read32(Q_CFG);
        c.bus.write32(Q_CFG, n.wrapping_add(1));
        let out = c.g[A2][0] as u32;
        let base = Q_JOURNAL + (n % 16) * 0x20;
        c.bus.write64(base, c.g[A0][0]);
        c.bus.write64(base + 8, c.g[A1][0]);
        let before = c.bus.read32(out);
        c.bus.write32(base + 0x10, before);
        // The query's record: its rectangles and the depth, read as the production query reads
        // it (the typed element or set when one is live).
        let at = c.g[A1][0] as u32;
        let record = crate::lensfx_3::lens_query_record(c, at)
            .iter()
            .fold(0, |h, &w| fakes::mix(h ^ u64::from(w)));
        c.bus.write64(base + 0x18, record);
        let h = fakes::mix(0x2e4578u64 ^ ((n as u64) << 32) ^ MAGIC as u64);
        if h % 4 != 3 {
            c.bus.write32(out, (h >> 8) as u32 ^ 0x3f00_0000);
        }
        c.g[V0][0] = if (h >> 4) % 3 == 0 { 0 } else { h | 1 };
        c.pc = if n == c.bus.read32(Q_CFG + 4) {
            0xdead_0000
        } else {
            c.g[RA][0] as u32
        };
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
            hook_slot!(ssx3_ee::s09::OVERRIDE_002E4370, fake_occluded);
            hook_slot!(ssx3_ee::s09::OVERRIDE_002E4540, fake_project);
            hook_slot!(ssx3_ee::s09::OVERRIDE_002E4578, fake_query);
        });
    }

    // --- SnowFall_Update. ---------------------------------------------------------------------
    // Branches: zero, one and two views; weather record from the override block and from all
    // sixteen getters (kind 6 for view 0, 7 for the rest, record values journalled by the box
    // fake); every box slot null or present, boxes of both records (view 0/1); splash manager
    // return passed through in all 64 bits to SetSnowAmount with f12 from each record's f0;
    // zero/non-zero f12/f13 at the splash call from incoming or override c1. Unwind
    // propagation is not exercised.

    /// Write a fixture's manager and boxes back, for the generated body.
    fn release_snow(c: &mut Cpu, manager: u32, boxes: u32) {
        c.release_object(manager);
        for i in 0..12 {
            c.release_object(boxes + BOX_SIZE * i);
        }
    }

    fn old_update(c: &mut Cpu) {
        release_snow(c, SELF, BOX0);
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
                    BOX0 + BOX_SIZE * i
                };
                put32(c, SELF + SNOW_FALL_BOXES + 4 * i, box_addr);
                if box_addr != 0 {
                    let view_idx = if views >= 2 {
                        (r.next_u32() % 2) as u32
                    } else {
                        0
                    };
                    put32(c, box_addr, view_idx);
                    adopt_stale::<SnowBox>(c, box_addr);
                }
            }
            adopt_stale::<SnowFall>(c, SELF);
            // Half the seeds adopt the view manager (0x38 bytes at WEATHER), after the last raw
            // write.
            if (seed / 6) % 2 == 1 {
                adopt_stale::<GameViewMan>(c, WEATHER);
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
        release_snow(c, RENDER_SELF, RENDER_BOX0);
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
            let k = (seed % 2) as u32;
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
                    RENDER_BOX0 + BOX_SIZE * i
                };
                put32(c, RENDER_SELF + SNOW_FALL_BOXES + 4 * i, box_addr);
                if box_addr != 0 {
                    let owner = if r.next_u32() % 3 == 0 { k ^ 1 } else { k };
                    put32(c, box_addr, owner);
                    adopt_stale::<SnowBox>(c, box_addr);
                }
            }
            adopt_stale::<SnowFall>(c, RENDER_SELF);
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
            // Half the seeds adopt the view manager (0x38 bytes at RENDER_MANAGER), after the
            // last raw write.
            if (seed / 32) % 2 == 1 {
                adopt_stale::<GameViewMan>(c, RENDER_MANAGER);
            }
            c.g[A0][0] = high_bits(&mut r, seed) | RENDER_SELF as u64;
            c.g[A1][0] = 0;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
            c.f[12] = r.edge_f32();
            c.f[13] = r.edge_f32();
            c.f[14] = r.edge_f32();
        });
    }

    // --- LensFX_ProjectSource. ----------------------------------------------------------------
    // Branches: occluded (whole-64-bit non-zero `v0`, including only the upper half) and visible;
    // depth behind the near plane (visible, off screen), depths clamping the sample rectangle to
    // 1 and to 16 x 8, and in between; rectangles inside and outside the view (clipped at both
    // ends); every source kind (0x00, 0x10, 0x20, 0x30, 0x40, 0x50, 0x70) for the radius;
    // negative/zero/edge float inputs; vtable deltas; unwinds in the occlusion call and in either
    // projection call. The projector's out vectors are the lent stack buffers the fakes fill.

    fn old_project(c: &mut Cpu) {
        ssx3_ee::s09::f_002e2b00__generated(c);
    }
    fn new_project(c: &mut Cpu) {
        a_lens_fx_project_source(c);
    }

    #[test]
    fn lens_fx_project_source_boundary() {
        project_source_boundary(new_project);
    }

    #[test]
    fn lens_fx_project_source_live() {
        project_source_boundary(|c| {
            adopt_stale::<FlareElement>(c, PS_LENS);
            adopt_stale::<LensFx>(c, PS_VIEW);
            new_project(c);
        });
    }

    fn project_source_boundary(typed: fn(&mut Cpu)) {
        arm();
        fakes::boundary(old_project, typed, 256, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_PROJECT);
            put32(c, GAME_GP + LENS_CAMERA_GP, PS_CAM);
            put32(c, PS_CAM + CAM_PROJECTOR_VT, PS_VT);
            let delta = |r: &mut Rng| ((r.next_u32() as i16) & !3) as u16;
            put16(c, PS_VT + VT_OCCLUDED, delta(&mut r));
            put32(c, PS_VT + VT_OCCLUDED + 4, PS_OCCLUDED_FN);
            put16(c, PS_VT + VT_PROJECT, delta(&mut r));
            put32(c, PS_VT + VT_PROJECT + 4, PS_PROJECT_FN);
            // Depth scale, near limit, x-offset scale.
            put32(c, GAME_GP.wrapping_sub(GP_DEPTH_SCALE), 1.0f32.to_bits());
            put32(c, GAME_GP.wrapping_sub(GP_NEAR_LIMIT), 0.001f32.to_bits());
            put32(c, GAME_GP.wrapping_sub(GP_X_OFFSET_SCALE), r.f32(2.0));
            fill(c, &mut r, PS_LENS, 0x40 / 4);
            put32(c, PS_LENS + ELEMENT_SOURCE, PS_SRC);
            for i in 0..3u32 {
                put32(c, PS_SRC + SRC_POS + 4 * i, r.f32(500.0));
            }
            let kind = [0x00, 0x10, 0x20, 0x30, 0x40, 0x50, 0x70][((seed / 5) % 7) as usize];
            put32(c, PS_SRC + SRC_KIND, (r.next_u32() & !0x70) | kind);
            // The view rectangle (x, y, w, h), then the axis words +0x18/+0x28/+0x38.
            put_vec(
                c,
                PS_VIEW,
                [r.f32(50.0), r.f32(50.0), r.f32(640.0), r.f32(480.0)],
            );
            for off in [0x18u32, 0x28, 0x38] {
                put32(
                    c,
                    PS_VIEW + off,
                    if seed % 7 == 0 {
                        r.edge_f32()
                    } else {
                        r.f32(5.0)
                    },
                );
            }
            // What the projector writes: the screen vector (x, y, depth) and the probe.
            let depth = match seed % 7 {
                0 => r.f32(0.001),
                1 => 0.0011f32.to_bits(),
                2 => 0.05f32.to_bits(),
                3 => 0.002f32.to_bits(),
                4 => r.edge_f32(),
                5 => (-0.5f32).to_bits(),
                _ => r.f32(0.03),
            };
            let sx_ = if seed % 3 == 0 {
                r.f32(20.0)
            } else {
                r.f32(700.0)
            };
            let sy_ = if seed % 4 == 0 {
                r.f32(20.0)
            } else {
                r.f32(500.0)
            };
            put_vec(c, PS_CFG + 0x10, [sx_, sy_, depth, r.next_u32()]);
            put_vec(
                c,
                PS_CFG + 0x20,
                [r.f32(300.0), r.f32(300.0), r.f32(300.0), r.next_u32()],
            );
            let occluded = match seed % 10 {
                0 => full64(&mut r) | 1,
                5 => 1u64 << 32,
                _ => 0,
            };
            put64(c, PS_CFG, occluded);
            put32(c, PS_CFG + 8, (seed % 23 == 3) as u32);
            put32(c, PS_CFG + 0x30, (seed % 29 == 4) as u32);
            put32(c, PS_CFG + 0x34, (seed % 31 == 5) as u32);
            c.g[A0][0] = high_bits(&mut r, seed) | PS_LENS as u64;
            c.g[A1][0] = high_bits(&mut r, seed / 2) | PS_VIEW as u64;
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
            c.f[12] = r.edge_f32();
            c.f[13] = r.edge_f32();
        });
    }

    // --- LensFX_UpdateSourceVisibility. -------------------------------------------------------
    // Branches: busy (returns the busy word) and idle; occlusion on and off; -1..3 sources with
    // queried / unqueried flags; hit and miss answers (the fallback), out written and not
    // written by the callee; lists of -1..3 elements with queried / unqueried elements, hit
    // (query result stored) and miss (source element copied); an unwind at one call index.
    // The final `v0` is compared (it is the callee-visible result of the old body).

    fn old_visibility(c: &mut Cpu) {
        ssx3_ee::s09::f_002e3130__generated(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT_V0, v);
    }
    fn new_visibility(c: &mut Cpu) {
        a_lens_fx_update_source_visibility(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT_V0, v);
    }

    #[test]
    fn lens_fx_update_source_visibility_boundary() {
        visibility_boundary(new_visibility, 3);
    }

    // Two views, as the game has at most: a third set and list lie over live records and halt.
    #[test]
    fn lens_fx_update_source_visibility_live() {
        visibility_boundary(
            |c| {
                live_lens(c, PS_LENS, 4);
                new_visibility(c);
            },
            2,
        );
    }

    #[test]
    fn lens_fx_update_source_visibility_past_the_lists() {
        // Occlusion test on or off, the views, the length of list 1 and of a third.
        let cases = [
            (1, 3, 0, 0, "LensFX: flare set 2 of 2"),
            (
                0,
                3,
                0,
                1,
                "LensFX: element 0 of view 2 lies over a flare set",
            ),
            (
                0,
                2,
                257,
                0,
                "LensFX: element 256 of view 1 lies over a flare set",
            ),
        ];
        for (occlusion, views, second, third, message) in cases {
            let mut c = fresh();
            prepare(&mut c, 0, ENTRY_VISIBILITY);
            put32(&mut c, GAME_GP.wrapping_add(GP_OCCLUSION_ON), occlusion);
            put32(&mut c, PS_LENS + LENS_BUSY, 0);
            put32(&mut c, PS_LENS + LENS_SOURCE_COUNT, views);
            live_lens(&mut c, PS_LENS, 0);
            c.object::<LensFx>(PS_LENS).counts = [0, second];
            put32(&mut c, LensFx::count_addr(PS_LENS, 2), third);
            c.g[A0][0] = PS_LENS.into();
            assert_eq!(halt_message(|| new_visibility(&mut c)), message);
        }
    }

    fn visibility_boundary(typed: fn(&mut Cpu), views: u32) {
        arm();
        fakes::boundary(old_visibility, typed, 256, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_VISIBILITY);
            let this = PS_LENS;
            fill(c, &mut r, TARGETS, 0x420);
            let target = |r: &mut Rng| TARGETS + (r.next_u32() & 0xff0);
            put32(c, this + LENS_BUSY, (seed % 7 == 0) as u32 * 0x1_0001);
            put32(
                c,
                GAME_GP.wrapping_add(GP_OCCLUSION_ON),
                ((seed / 2) % 4 != 1) as u32 * 3,
            );
            let count = ((seed / 3) % (views + 2)) as i32 - 1;
            put32(c, this + LENS_SOURCE_COUNT, count as u32);
            put32(c, this + LENS_OCCLUSION, Q_VT);
            put16(c, Q_VT + 0x20, (r.next_u32() & 0x3c) as u16);
            put32(c, Q_VT + 0x24, Q_FN);
            put32(
                c,
                Q_CFG + 4,
                if seed % 11 == 0 {
                    (seed / 11) % 4
                } else {
                    u32::MAX
                },
            );
            for i in 0..3u32 {
                let set = LensFx::set_at(this, i);
                put16(c, set + SET_QUERIED, (r.next_u32() % 3 != 0) as u16);
                put32(c, set + SET_FALLBACK, r.f32(1.0));
                put32(c, set + SET_VISIBILITY, r.f32(1.0));
                let n = (r.next_u32() % 5) as i32 - 1;
                put32(c, LensFx::count_addr(this, i), n as u32);
                for k in 0..4u32 {
                    let el = LensFx::element_at(this, i, k);
                    let t = target(&mut r);
                    put32(c, el + ELEMENT_SOURCE, t);
                    put16(c, el + ELEMENT_QUERIED, (r.next_u32() % 3 != 0) as u16);
                    let t = target(&mut r);
                    put32(c, el + ELEMENT_FALLBACK, t);
                }
            }
            c.g[A0][0] = high_bits(&mut r, seed) | this as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
            c.f[12] = r.edge_f32();
            c.f[13] = r.edge_f32();
            // Half the seeds adopt the manager's `LensViews` (count, busy and the typed vtable
            // word), after the last raw write; not with a third flare set, which lies over them
            // (the game has at most two views).
            if (seed / 4) % 2 == 1 && count < 3 {
                adopt_stale::<LensViews>(c, LensViews::at(this));
            }
        });
    }
}
