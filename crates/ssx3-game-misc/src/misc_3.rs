//! `src/misc.cpp`, native (cluster n32, list `list-n32-misc-misc-3`): the lens-flare sun
//! sprite, the per-tick PATH voice service, the interrupt-disable leaf and the two held bodies.
//!
//! Guest objects stay in guest RAM where the register-level code reads them, through named
//! offsets: the lens FX, the viewport, the renderer (`*(gp + 0x2a90)`, its method table at
//! `+0x10d8`, render-state stack pointer at `+0xe84` and texture table at `+0xf50`), the PATH
//! player state (pointer at `0x44f420`, mode byte `0x44f434`, time `0x44f438`) and its 24 voice
//! slots. Calls into code that is still register-level (the world-painter sun getters, the
//! renderer's virtual slots, the PATH fades and platform streams, the track helpers, the
//! flare-set draw) stay `gcall`s by address, so the call logs match the old bodies'. The
//! renderer's virtual slots use their real implementations' addresses (`0x3765b8` push view,
//! `0x377458` view setup, `0x3956e8` push matrix, `0x395c38` load matrix, `0x377cf0` DrawSprite3D,
//! `0x395730` pop matrix, `0x376768` pop view). `LensFX_DrawSun` fills its position, size, UV and
//! colour vectors on a one-call stack bridge and lends them to DrawSprite3D; the render-state
//! stack record (20 bytes, possibly 4-byte aligned) is copied and patched at its real guest
//! addresses with the old unaligned load/store pairs. `PATH_UpdateTracks` keeps the old register
//! ordering across calls: the state pointer is re-read after every voice, the voice fields are
//! re-read at each step, and the 64-bit sign-extended compares keep their exact widths.
//!
//! Floats: `LensFX_DrawSun` uses [`FpuF32`] for the alpha multiply, the size == 1.0 compare and
//! the alpha <= 0.0 visibility test, in the old operation order; the flat-width host adjustment
//! (`ssx3_core::view::flat_width`, a no-op at 4:3/headless) scales the first size word as the old
//! body did. `DIntr` masks COP0 Status with EIE and repeats `di`/status read until EIE clears
//! (the event check is kept at the loop back edge, though `di` always clears EIE).
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and callee-saved spills, event
//! back-edge delivery timing (native code charges no cycles, so the 60 Hz fixtures never make an
//! event due), and stale argument registers for callees that ignore them. Kernel services: none.
//!
//! `HUD_DrawSpeedometer` (0x002200c0, n43) is typed (`hud_draw_speedometer`, adapter in
//! `CANDIDATES`, not yet installed): the element getters, `Font_MeasureText`, the alignment core,
//! `sprintf` and `strlen` are owned results (`ssx3_game_fe::hud_elements::*_value`,
//! `ssx3_game_render::text_draw::measure_text_value`, `ssx3_game_sys::printf`), the speed is a
//! Rust value (VU0 length as `VuF32` lanes), and only the number's text is lent on a one-call stack
//! buffer to `Font_DrawTextCentered`. The font's colour and scale are written through `with_font` at
//! the original points. Its boundary test folds the old side's getters, measure, `sprintf` and `strlen`.
//!
//! `StreamFile_GetChunk` (0x003e12e0, n47) is typed (`stream_file_get_chunk`): the stream block and
//! the channel entry come from the owned `stream_file_validate_value` core (no out-pointer
//! scratch), the manager's mutex calls stay `gcall`s by address, and the ring walk reads the
//! guest ring at its real layout. Its boundary test folds the old side's `StreamFile_Validate`.

use crate::abi::{arg64, ret, set_ret};
use crate::call::{Unwound, gcall, gvcall};
use crate::events::{deliver_event_here, event_due};
use crate::guest::Addr;
use crate::ps2f::{FpuF32, VuF32};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::font::{read_font, with_font};
use ssx3_game_base::hud::read_hud;
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::pathfinder::{read_track, with_track};
use ssx3_game_base::race::read_rider;
use ssx3_game_base::scratch::lend;
use ssx3_game_fe::hud_elements::{
    align_elem_position_value, elem_colour_value, elem_position_value, elem_scale_value,
};
use ssx3_game_render::text_draw::measure_text_value;
use ssx3_game_sys::ea_stream_file::stream_file_validate_value;
use ssx3_game_sys::printf::{Arg, sprintf_guest_format};
use ssx3_game_visualfx::lensfx_state::{FlareSet, LensFx};

type R<T> = Result<T, Unwound>;

// --- Guest data and layouts. ------------------------------------------------------------------

/// `gp` base the game runs with.
const GP_BASE: u32 = 0x004a_30f0;

const NO_ARGS: [u32; 0] = [];

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

/// Call `target` with `args`, returning its whole 64-bit `v0`.
fn call_u64(c: &mut Cpu, target: u32, args: &[u32]) -> R<u64> {
    gcall(c, target, args)?;
    Ok(c.g[V0][0])
}

// --- LensFX_DrawSun (0x002f4a08). --------------------------------------------------------------

/// LensFX fields.
#[cfg(test)]
const FX_VISIBLE: u32 = 0x2c;
#[cfg(test)]
const FX_SUN_X: u32 = 0x1f0;
#[cfg(test)]
const FX_SUN_Y: u32 = 0x1f4;
#[cfg(test)]
const FX_INTENSITY: u32 = 0x204;

/// WorldPainter sun getters and LensFX_DrawFlareSet.
const SUN_RED: u32 = 0x002e_e100;
const SUN_GREEN: u32 = 0x002e_e148;
const SUN_BLUE: u32 = 0x002e_e190;
const SUN_INTENSITY: u32 = 0x002e_e1d8;
const SUN_SIZE: u32 = 0x002e_e2b0;

/// Renderer fields (`*(gp + 0x2a90)`).
const RENDERER_GP: u32 = 0x2a90;
const RENDER_STATE: u32 = 0xe84;
const RENDER_VTABLE: u32 = 0x10d8;
const RENDER_TEX_TABLE: u32 = 0xf50;
const RENDER_TEX_BIAS: u32 = 0x33;
const DEFAULT_RENDER_STATE: u32 = 0x0050_1420;
const STATE_RECORD_BYTES: u32 = 0x14;

/// Renderer method-table byte offsets.
const SLOT_PUSH_VIEW: u32 = 0xa8;
const SLOT_POP_VIEW: u32 = 0xb0;
const SLOT_VIEW_SETUP: u32 = 0xd0;
const SLOT_PUSH_MATRIX: u32 = 0xf8;
const SLOT_POP_MATRIX: u32 = 0x100;
const SLOT_LOAD_MATRIX: u32 = 0x110;
const SLOT_DRAW_SPRITE: u32 = 0x270;
const IDENTITY_MATRIX: u32 = 0x004f_f1a0;

const SIZE_320: u32 = 0x43a0_0000;

/// A renderer vtable entry `{i16 delta; i16; u32 fn}` at `vt + slot`.
fn vslot(c: &mut Cpu, vt: u32, slot: u32) -> (u32, u32) {
    let delta = c.lh(vt.wrapping_add(slot)) as u32;
    let target = c.lw(vt.wrapping_add(slot.wrapping_add(4))) as u32;
    (delta, target)
}

fn sun_getter(c: &mut Cpu, target: u32, view: u32) -> R<FpuF32> {
    gcall(c, target, [view])?;
    Ok(FpuF32(c.f[0]))
}

/// `void LensFX_DrawSun(LensFX* fx, Viewport* vp, int second_view)` (0x2f4a08): when the sun is
/// visible, read its colour, intensity, size and texture through the world painter (view 7 for a
/// nonzero `second_view`, else 6); scale the alpha by the sun and FX intensities, turn a size of
/// 1.0 into 320.0, and when the alpha is positive push the render state, set the view/matrices,
/// draw the sun sprite and its flare set, then pop the state.
pub fn lens_fx_draw_sun(c: &mut Cpu, fx: u32, vp: u32, second_view: u64) -> R<()> {
    if c.read_object::<FlareSet, _>(fx, |s| s.flags[0]) != 0 {
        let view = if second_view == 0 { 6 } else { 7 };
        let red = sun_getter(c, SUN_RED, view)?;
        let green = sun_getter(c, SUN_GREEN, view)?;
        let blue = sun_getter(c, SUN_BLUE, view)?;

        let sun_intensity = sun_getter(c, SUN_INTENSITY, view)?;
        let fx_intensity = FpuF32(c.read_object::<FlareSet, _>(fx, |s| s.intensity));
        let combined = fx_intensity * sun_intensity;
        let alpha = FpuF32::ONE * combined;

        let size_got = sun_getter(c, SUN_SIZE, view)?;
        let tex = ssx3_game_visualfx::view_colours::call_sun_texture(c, view)?;
        let size = if size_got.eq_s(FpuF32::ONE) {
            FpuF32(SIZE_320)
        } else {
            size_got
        };
        if alpha.le(FpuF32::ZERO) {
            return Ok(());
        }

        let rend = rd32(c, GP_BASE.wrapping_add(RENDERER_GP));
        // Push the draw state: copy the 20-byte record to the new top, advance the stack pointer,
        // then copy the default 2D record over the new top.
        let st_old = rd32(c, rend.wrapping_add(RENDER_STATE));
        let rec0 = Addr(st_old).read_u64_unaligned(c);
        let rec1 = Addr(st_old.wrapping_add(8)).read_u64_unaligned(c);
        let rec2 = rd32(c, st_old.wrapping_add(0x10));
        Addr(st_old.wrapping_add(0x14)).write_u64_unaligned(c, rec0);
        Addr(st_old.wrapping_add(0x1c)).write_u64_unaligned(c, rec1);
        wr32(c, st_old.wrapping_add(0x24), rec2);
        let st_reload = rd32(c, rend.wrapping_add(RENDER_STATE));
        let new_top = st_reload.wrapping_add(STATE_RECORD_BYTES);
        wr32(c, rend.wrapping_add(RENDER_STATE), new_top);
        let def0 = Addr(DEFAULT_RENDER_STATE).read_u64_unaligned(c);
        let def1 = Addr(DEFAULT_RENDER_STATE.wrapping_add(8)).read_u64_unaligned(c);
        let def2 = rd32(c, DEFAULT_RENDER_STATE.wrapping_add(0x10));
        Addr(st_reload.wrapping_add(0x14)).write_u64_unaligned(c, def0);
        Addr(st_reload.wrapping_add(0x1c)).write_u64_unaligned(c, def1);
        wr32(c, st_reload.wrapping_add(0x24), def2);

        // PushView (slot 0xa8).
        let vt = rd32(c, rend.wrapping_add(RENDER_VTABLE));
        let (delta, target) = vslot(c, vt, SLOT_PUSH_VIEW);
        gcall(c, target, [rend.wrapping_add(delta)])?;

        // View setup (slot 0xd0): viewport floats in f12..f15 and 0.0/1.0 in f16/f17.
        let vt = rd32(c, rend.wrapping_add(RENDER_VTABLE));
        let [vx, vy, vz, vw] = c.read_object::<LensFx, _>(vp, |f| f.viewport).map(FpuF32);
        let delta = c.lh(vt.wrapping_add(SLOT_VIEW_SETUP)) as u32;
        let target = c.lw(vt.wrapping_add(SLOT_VIEW_SETUP.wrapping_add(4))) as u32;
        c.f[12] = vx.0;
        c.f[13] = vy.0;
        c.f[14] = vz.0;
        c.f[15] = vw.0;
        c.f[16] = FpuF32::ZERO.0;
        c.f[17] = FpuF32::ONE.0;
        gcall(c, target, [rend.wrapping_add(delta), 1, 0])?;

        // PushMatrix (slot 0xf8) and LoadMatrix(identity) (slot 0x110).
        let vt = rd32(c, rend.wrapping_add(RENDER_VTABLE));
        let (delta, target) = vslot(c, vt, SLOT_PUSH_MATRIX);
        gcall(c, target, [rend.wrapping_add(delta)])?;
        let vt = rd32(c, rend.wrapping_add(RENDER_VTABLE));
        let (delta, target) = vslot(c, vt, SLOT_LOAD_MATRIX);
        gcall(c, target, [rend.wrapping_add(delta), IDENTITY_MATRIX])?;

        // Patch the new state record's blend/test fields (each read reloads the state pointer).
        let st = rd32(c, rend.wrapping_add(RENDER_STATE));
        let w = rd32(c, st.wrapping_add(4));
        wr32(c, st.wrapping_add(4), (w & 0xffbf_ffff) | 0x0040_0000);
        let st = rd32(c, rend.wrapping_add(RENDER_STATE));
        let w = rd32(c, st.wrapping_add(4));
        wr32(c, st.wrapping_add(4), (w & 0xfe7f_ffff) | 0x0100_0000);
        let st = rd32(c, rend.wrapping_add(RENDER_STATE));
        let w = rd32(c, st.wrapping_add(4));
        wr32(c, st.wrapping_add(4), w & 0xffcf_ffff);
        let st = rd32(c, rend.wrapping_add(RENDER_STATE));
        let w = rd32(c, st.wrapping_add(4));
        wr32(c, st.wrapping_add(4), (w & 0xfff0_0fff) | 0x0001_4000);
        let st = rd32(c, rend.wrapping_add(RENDER_STATE));
        let w = rd32(c, st.wrapping_add(4));
        wr32(c, st.wrapping_add(4), w & 0xffff_fffc);
        let st = rd32(c, rend.wrapping_add(RENDER_STATE));
        let w = rd32(c, st.wrapping_add(8));
        wr32(c, st.wrapping_add(8), w & 0xe000_03ff);
        let st = rd32(c, rend.wrapping_add(RENDER_STATE));
        let w = rd32(c, st.wrapping_add(4));
        wr32(c, st.wrapping_add(4), (w & 0xffff_ff83) | 0x0000_001c);
        let st = rd32(c, rend.wrapping_add(RENDER_STATE));
        let w = rd32(c, st.wrapping_add(8));
        wr32(c, st.wrapping_add(8), (w & 0xffff_fc1f) | 0x0000_0100);

        // The texture id from the renderer table into the state halfword.
        let tex_addr = rend.wrapping_add(tex.wrapping_add(RENDER_TEX_BIAS).wrapping_shl(2));
        let tex_id = rd32(c, tex_addr.wrapping_add(RENDER_TEX_TABLE));
        let st = rd32(c, rend.wrapping_add(RENDER_STATE));
        c.sh(st.wrapping_add(0x10), tex_id as u64);

        // DrawSprite((x, y, 0, 1), (size, size), (0, 0), (1, 1), colour).
        lend(c, 0x50, |c, buf| -> R<()> {
            wr32(c, buf, alpha.0);
            wr32(c, buf.wrapping_add(4), red.0);
            wr32(c, buf.wrapping_add(8), green.0);
            wr32(c, buf.wrapping_add(0xc), blue.0);

            let vt = rd32(c, rend.wrapping_add(RENDER_VTABLE));
            let delta = c.lh(vt.wrapping_add(SLOT_DRAW_SPRITE)) as u32;
            let sun = c.read_object::<FlareSet, _>(fx, |s| s.sun);
            let sun_x = FpuF32(sun[0]);
            let sun_y = FpuF32(sun[1]);
            wr32(c, buf.wrapping_add(0x10), sun_x.0);
            wr32(c, buf.wrapping_add(0x14), sun_y.0);
            wr32(c, buf.wrapping_add(0x18), FpuF32::ZERO.0);
            wr32(c, buf.wrapping_add(0x1c), FpuF32::ONE.0);

            let mut size_x = size.0;
            let flat = ssx3_core::view::flat_width();
            if flat != 1.0 {
                size_x = (f32::from_bits(size_x) * flat).to_bits();
            }
            wr32(c, buf.wrapping_add(0x20), size_x);
            wr32(c, buf.wrapping_add(0x24), size.0);
            wr32(c, buf.wrapping_add(0x30), FpuF32::ZERO.0);
            wr32(c, buf.wrapping_add(0x34), FpuF32::ZERO.0);
            wr32(c, buf.wrapping_add(0x40), FpuF32::ONE.0);
            wr32(c, buf.wrapping_add(0x44), FpuF32::ONE.0);

            let target = c.lw(vt.wrapping_add(SLOT_DRAW_SPRITE).wrapping_add(4)) as u32;
            gcall(
                c,
                target,
                [
                    rend.wrapping_add(delta),
                    buf.wrapping_add(0x10),
                    buf.wrapping_add(0x20),
                    buf.wrapping_add(0x30),
                    buf.wrapping_add(0x40),
                    buf,
                ],
            )?;
            Ok(())
        })?;

        ssx3_game_visualfx::boardwakefx_11::call_lens_fx_draw_flare_set(c, fx)?;

        // Pop the state; PopMatrix (slot 0x100), PopView (slot 0xb0).
        let st = rd32(c, rend.wrapping_add(RENDER_STATE));
        let vt = rd32(c, rend.wrapping_add(RENDER_VTABLE));
        wr32(
            c,
            rend.wrapping_add(RENDER_STATE),
            st.wrapping_sub(STATE_RECORD_BYTES),
        );
        let (delta, target) = vslot(c, vt, SLOT_POP_MATRIX);
        gcall(c, target, [rend.wrapping_add(delta)])?;
        let vt = rd32(c, rend.wrapping_add(RENDER_VTABLE));
        let (delta, target) = vslot(c, vt, SLOT_POP_VIEW);
        gcall(c, target, [rend.wrapping_add(delta)])?;
    }
    Ok(())
}

// --- PATH_UpdateTracks (0x003d4f10). -----------------------------------------------------------

const PATH_STATE: u32 = 0x0044_f420;
const PATH_MODE: u32 = 0x0044_f434;
const PATH_TIME: u32 = 0x0044_f438;
const PATH_TRACKS: u32 = 24;
const PATH_SLOT0: u32 = 0x58;
const PATH_TICK_NORMAL: u32 = 0x0c;
const PATH_TICK_STREAMED: u32 = 0x10;

#[cfg(test)]
const TRACK_BUSY: u32 = 0x03;
#[cfg(test)]
const TRACK_VOLUME_FADE: u32 = 0x0d;
#[cfg(test)]
const TRACK_PLAY_STATE: u32 = 0x0e;
#[cfg(test)]
const TRACK_AUX_FADE: u32 = 0x15;
#[cfg(test)]
const TRACK_FADE3: u32 = 0x1d;
#[cfg(test)]
const TRACK_LEAD: u32 = 0x24;
#[cfg(test)]
const TRACK_STREAMED: u32 = 0x2f;
#[cfg(test)]
const TRACK_ACTIVE: u32 = 0x30;
#[cfg(test)]
const TRACK_NODE: u32 = 0x36;
#[cfg(test)]
const TRACK_DEADLINE: u32 = 0x48;
#[cfg(test)]
const TRACK_STOP_AT: u32 = 0x4c;
#[cfg(test)]
const TRACK_HANDLE: u32 = 0x54;

const PATH_SERVICE_QUEUES: u32 = 0x003d_1e80;
const PATH_QUEUED_COUNT: u32 = 0x003d_4950;
const PATH_IS_BUSY: u32 = 0x002a_ebd0;
const PATH_GET_VOLUME: u32 = 0x002a_f428;

const TRACK_LOOP_HEAD: u32 = 0x003d_4f90;
const DRAIN_LOOP_HEAD: u32 = 0x003d_50e0;

/// One idle PATH voice slot `idx` at `t` (the inlined `path_update_track` of the old body).
/// The track is the typed record when one lives at `t`; the callees that take the pointer (the
/// fades, the queued count, the advance) are typed and read it themselves.
fn path_update_track(c: &mut Cpu, t: u32, idx: u32, streamed: bool, tick: u64, half: u64) -> R<()> {
    let (lead, node, active) = read_track(c, t, |k| (k.lead, k.node, k.header != 0));
    let time = c.lw(PATH_TIME);
    let mut s1 = sx((time as u32).wrapping_add(lead));
    let active = node >= 0 && active;
    if active {
        if (read_track(c, t, |k| k.level[1]) as i8) >= 0 {
            ssx3_game_sound::bankmonitor_18::call_path_track_update_volume_fade(c, t)?;
        }
        if (read_track(c, t, |k| k.dry[1]) as i8) >= 0 {
            ssx3_game_sound::bankmonitor_19::call_path_track_update_aux_send_fade(c, t, 0)?;
        }
        if (read_track(c, t, |k| k.send[1]) as i8) >= 0 {
            ssx3_game_sound::bankmonitor_19::call_path_track_update_fade3(c, t, 0)?;
        }
    }
    let track_streamed = read_track(c, t, |k| k.streamed) != 0;
    if track_streamed != streamed {
        return Ok(());
    }
    if !active {
        return Ok(());
    }

    let stop_at = read_track(c, t, |k| k.stop_at);
    let now = c.lw(PATH_TIME);
    if stop_at != 0 {
        let sum = sx((now as u32).wrapping_add(half as u32));
        if sum < sx(stop_at) {
            return Ok(());
        }
        let handle = read_track(c, t, |k| k.handle);
        ssx3_game_sound::bankmonitor::call_path_plat_clear_prebuffer(c, handle, 0)?;
        with_track(c, t, |k| k.stop_at = 0);
        return Ok(());
    }

    let handle = read_track(c, t, |k| k.handle);
    if call_u64(c, PATH_IS_BUSY, &[handle])? == 0 {
        return Ok(());
    }
    let queued = call_u64(c, PATH_QUEUED_COUNT, &[t])?;
    let deadline = read_track(c, t, |k| k.deadline);
    s1 = sx((s1 as u32).wrapping_add(tick as u32));
    let not_yet = if deadline != 0 {
        s1 < sx(deadline)
    } else {
        let lead_now = read_track(c, t, |k| k.lead);
        ((lead_now as i32) as i64) < (queued as i64)
    };
    if not_yet {
        return Ok(());
    }
    if read_track(c, t, |k| k.level[2]) == 0 {
        let handle = read_track(c, t, |k| k.handle);
        if call_u64(c, PATH_GET_VOLUME, &[handle])? == 0 {
            with_track(c, t, |k| k.level[2] = 0xff);
        }
    }
    ssx3_game_sound::bankmonitor_6::call_path_track_advance(c, idx)?;
    Ok(())
}

/// `void PATH_UpdateTracks(void)` (0x3d4f10): the per-tick service of the PATH interactive-music
/// player. Unless in streamed (`'B'`) mode, service the event queues first. For each of the 24
/// track slots that is in use and idle run its active fades, then (matching the track's streamed
/// flag and active state) stop a voice whose stop time has come, or advance a playing voice once
/// its queue runs low. Finally (normal mode) drain the event queues. Returns the old body's final
/// `v0`: the last state pointer in streamed mode, else 0 (the last empty queue-service answer).
pub fn path_update_tracks(c: &mut Cpu) -> R<u64> {
    let streamed = c.lbu(PATH_MODE) == 0x42;
    let state = c.lw(PATH_STATE);
    let tick_off = if streamed {
        PATH_TICK_STREAMED
    } else {
        PATH_TICK_NORMAL
    };
    let tick = c.lw((state as u32).wrapping_add(tick_off));
    if !streamed {
        let _ = call_u64(c, PATH_SERVICE_QUEUES, &NO_ARGS)?;
    }
    let half = sx((tick as u32) >> 1);
    let mut i: u32 = 0;
    let mut state_ptr = c.lw(PATH_STATE);
    let mut final_state = state_ptr;
    let _ = final_state;
    loop {
        let slot_addr = (state_ptr as u32)
            .wrapping_add(i.wrapping_shl(2))
            .wrapping_add(PATH_SLOT0);
        let t = c.lw(slot_addr);
        if t != 0 {
            let t32 = t as u32;
            if read_track(c, t32, |k| k.paused) == 0 {
                path_update_track(c, t32, i, streamed, tick, half)?;
            }
        }
        i = i.wrapping_add(1);
        let more = i < PATH_TRACKS;
        state_ptr = c.lw(PATH_STATE);
        final_state = state_ptr;
        if !more {
            break;
        }
        if event_due(c) {
            deliver_event_here(c, TRACK_LOOP_HEAD);
        }
    }
    if !streamed {
        loop {
            let r = call_u64(c, PATH_SERVICE_QUEUES, &NO_ARGS)?;
            if r == 0 {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, DRAIN_LOOP_HEAD);
            }
        }
        Ok(0)
    } else {
        Ok(final_state)
    }
}

// --- DIntr (0x0042c078). -----------------------------------------------------------------------

/// COP0 Status bit EIE (interrupts enabled).
const STATUS_EIE: u32 = 0x0001_0000;

/// `int DIntr(void)` (0x42c078): disable interrupts; returns 1 when Status.EIE was set. The
/// `di`/status loop repeats until EIE reads clear (the event check stays at its old loop head).
pub fn d_intr(c: &mut Cpu) -> u32 {
    let status = c.cop0[12];
    let was_on = status & STATUS_EIE != 0;
    if was_on {
        loop {
            c.di();
            if c.cop0[12] & STATUS_EIE == 0 {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, 0x0042_c090);
            }
        }
        1
    } else {
        0
    }
}

// --- StreamFile_GetChunk (0x003e12e0). ---------------------------------------------------------

/// Stream block: its mutex and the start of the chunk ring.
const SF_MUTEX: u32 = 0x4;
const SF_RING: u32 = 0x30;
/// Channel entry: its tag byte, the bytes still queued and the next chunk.
const CH_TAG: u32 = 0x4;
const CH_QUEUED: u32 = 0x8;
const CH_NEXT: u32 = 0xc;
/// Chunk header: a -1 word wraps to the ring start; the top byte of the second word is the
/// channel tag, the low 24 bits the chunk size.
const CHUNK_WRAP: u32 = 0x0;
const CHUNK_TAG_SIZE: u32 = 0x4;
const CHUNK_SIZE_MASK: u32 = 0x00ff_ffff;
const CHUNK_TAG_MASK: u32 = 0xff00_0000;
/// Loop back-edge head of the ring walk.
const CHUNK_LOOP_HEAD: u32 = 0x003e_13a0;

/// `u8* StreamFile_GetChunk(StreamFile* handle)` (0x3e12e0): takes the channel's next queued
/// chunk. Null for an invalid handle or an empty queue. Otherwise clears the chunk's tag byte
/// (keeping its size), subtracts the size from the queued count under the stream's mutex and,
/// when data remains, walks the ring (chunks by size, a -1 word wraps to the ring start) to the
/// next chunk carrying this channel's tag; returns the chunk taken.
///
/// The validated stream and channel are Rust values (the old body kept them in out-word scratch
/// at `sp+0..8`). The handle is tested as a whole 64-bit register, as the callee does.
///
/// Not reproduced on purpose: cycle charges, the frame and saved registers.
pub fn stream_file_get_chunk(c: &mut Cpu, handle: u64) -> R<u32> {
    let Some(valid) = stream_file_validate_value(c, handle) else {
        return Ok(0);
    };
    let (stream, channel) = (valid.stream, valid.channel);
    if rd32(c, channel.wrapping_add(CH_QUEUED)) == 0 {
        return Ok(0);
    }
    let chunk = rd32(c, channel.wrapping_add(CH_NEXT));
    let size = rd32(c, chunk.wrapping_add(CHUNK_TAG_SIZE)) & CHUNK_SIZE_MASK;
    wr32(c, chunk.wrapping_add(CHUNK_TAG_SIZE), size);
    ssx3_game_sys::ea_mutex::call_lock(c, stream.wrapping_add(SF_MUTEX))?;
    let left = rd32(c, channel.wrapping_add(CH_QUEUED)).wrapping_sub(size);
    wr32(c, channel.wrapping_add(CH_QUEUED), left);
    ssx3_game_sys::ea_mutex::call_unlock(c, stream.wrapping_add(SF_MUTEX))?;
    let mut at = chunk.wrapping_add(size);
    if (left as i32) > 0 {
        let tag = rd32(c, channel.wrapping_add(CH_TAG)) << 24;
        if rd32(c, at.wrapping_add(CHUNK_TAG_SIZE)) & CHUNK_TAG_MASK != tag {
            let mut wrap = rd32(c, at.wrapping_add(CHUNK_WRAP));
            loop {
                if wrap != u32::MAX {
                    at =
                        at.wrapping_add(rd32(c, at.wrapping_add(CHUNK_TAG_SIZE)) & CHUNK_SIZE_MASK);
                } else {
                    at = rd32(c, stream.wrapping_add(SF_RING));
                }
                if rd32(c, at.wrapping_add(CHUNK_TAG_SIZE)) & CHUNK_TAG_MASK == tag {
                    break;
                }
                wrap = rd32(c, at.wrapping_add(CHUNK_WRAP));
                if event_due(c) {
                    deliver_event_here(c, CHUNK_LOOP_HEAD);
                }
            }
        }
        wr32(c, channel.wrapping_add(CH_NEXT), at);
    }
    Ok(chunk)
}

// --- Register adapters. ------------------------------------------------------------------------

fn a_lens_fx_draw_sun(c: &mut Cpu) {
    adapt(c, e_lens_fx_draw_sun)
}

fn e_lens_fx_draw_sun(c: &mut Cpu, a: &Args) -> Done {
    lens_fx_draw_sun(c, a.w(0), a.w(1), a.d(2))?;
    Ok(Out::VOID)
}

fn a_path_update_tracks(c: &mut Cpu) {
    let ra = c.g[RA][0];
    if let Ok(v) = path_update_tracks(c) {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        ret(c);
    }
}

fn a_d_intr(c: &mut Cpu) {
    adapt(c, e_d_intr)
}

fn e_d_intr(c: &mut Cpu, _: &Args) -> Done {
    Ok(Out::word(d_intr(c)))
}

fn a_stream_file_get_chunk(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let handle = arg64(c, 0);
    if let Ok(chunk) = stream_file_get_chunk(c, handle) {
        set_ret(c, chunk);
        c.g[RA][0] = ra;
        ret(c);
    }
}

// --- HUD_DrawSpeedometer (0x002200c0). ---------------------------------------------------------

/// The HUD settings word the units flag is in (the old body copied the whole block to its frame).
const SPD_SETTINGS: u32 = 0x0053_5610;
/// Settings word 0, bit 19: set = the first label and the plain factor, clear = the converted one.
const SPD_UNITS_FLAG: u32 = 0x8_0000;
/// The rider's velocity provider (an object whose vtable pointer is its first word) and its
/// `GetVelocity` slot (`0x10` bytes: slot 2).
const SPD_RIDER_VELOCITY: u32 = 0x6c0;
const SPD_SLOT_GET_VELOCITY: u32 = 2;
/// `cRider::mVelocity`: where the getter's answer points in the game.
const SPD_RIDER_VELOCITY_FIELD: u32 = 0x1e0;
/// The speedometer's HUD element in the HUD elements array and its alignment bytes.
const SPD_ELEM: u32 = 0x384;
const SPD_ELEM_ALIGN_X: u32 = 0x3a4;
const SPD_ELEM_ALIGN_Y: u32 = 0x3a5;
/// The HUD's text object (a `cFont`), `Hud1P::hud_font`.
#[cfg(test)]
const SPD_HUD_TEXT: u32 = 0x42c;

fn hud_font(c: &mut Cpu, hud: u32) -> u32 {
    read_hud(c, hud, |h| h.hud_font)
}
/// The two unit labels (settings bit set / clear) and the number format.
const SPD_LABEL_A: u32 = 0x004a_2308;
const SPD_LABEL_B: u32 = 0x004a_2310;
const SPD_NUMBER_FORMAT: u32 = 0x004a_2138;
/// `gp - n` constants: the speed scale, the converted-units factor, the number's scale for
/// fewer than three digits and for three or more, and the number's offset above the label.
const SPD_GP_SPEED_SCALE: u32 = 0x5320;
const SPD_GP_UNITS_FACTOR: u32 = 0x531c;
const SPD_GP_SCALE_SHORT: u32 = 0x5318;
const SPD_GP_SCALE_LONG: u32 = 0x5314;
const SPD_GP_LABEL_OFFSET: u32 = 0x5310;
/// Callees still register-level.
const BE_GET_INSTANCE: u32 = 0x0014_dc80;
const BE_GET_INTERFACE: u32 = 0x0014_dd58;

const HALF: FpuF32 = FpuF32(0x3f00_0000);

/// A `.lit4` constant at `gp - off`.
fn lit(c: &mut Cpu, off: u32) -> FpuF32 {
    let gp = c.g[GP][0] as u32;
    FpuF32(rd32(c, gp.wrapping_sub(off)))
}

/// The length of a quadword as the old body computes it on VU0: `lqc2`, the product,
/// `adda.x`/`madda.x`/`madd.x` with `vf6.x = 1` (x + y, then + z, then + w), `vsqrt`, `cfc2 Q`.
fn quad_length(q: [u32; 4]) -> FpuF32 {
    let v = q.map(VuF32);
    let p = [v[0] * v[0], v[1] * v[1], v[2] * v[2], v[3] * v[3]];
    let acc = p[0] + p[1];
    let acc = VuF32::madd(acc, VuF32::ONE, p[2]);
    let acc = VuF32::madd(acc, VuF32::ONE, p[3]);
    FpuF32(VuF32::sqrt(acc).0)
}

/// `void HUD_DrawSpeedometer(Hud* hud, Elem* elems, Rider* rider, int x)` (0x2200c0): the speed
/// readout. The rider's velocity length times the speed scale (times the units factor when
/// settings bit 19 is clear) is the speed. The unit label is drawn at the speedometer element
/// (position, scale and colour from the element getters, measured at the HUD font's scale,
/// aligned with `HUD_AlignElemPos`'s core); the number (`sprintf("%d", speed + 0.5)`) is drawn
/// centred over it, at a smaller scale for three or more digits. The font's scale ends at its
/// base scale.
///
/// The getters, the measure, the alignment, `sprintf` and `strlen` are owned results; the draws
/// read their text from guest memory, so the number is lent on a one-call stack buffer. The
/// font's scale and colour are written where the draw calls read them, at the original points.
///
/// Not reproduced on purpose: the 0x288-byte copy of the settings block (only word 0 is read),
/// the 8-byte `sprintf` buffer (a number of eight digits or more would have overrun it; the
/// lent buffer holds sixteen bytes), cycle charges and the frame.
pub fn hud_draw_speedometer(c: &mut Cpu, hud: u32, elems: u32, rider: u32, x: u32) -> R<()> {
    let be = gcall(c, BE_GET_INSTANCE, NO_ARGS)?;
    gcall(c, BE_GET_INTERFACE, [be, 4])?;
    let settings = rd32(c, SPD_SETTINGS);

    let velocity = gvcall(
        c,
        rider.wrapping_add(SPD_RIDER_VELOCITY),
        0,
        SPD_SLOT_GET_VELOCITY,
        &[],
    )?;
    // The game's getter answers `&rider.velocity`: the typed field. Any other answer is read
    // through a window (`lqc2` ignores the low four address bits).
    let velocity = velocity as u32;
    let q = if velocity == rider.wrapping_add(SPD_RIDER_VELOCITY_FIELD) && velocity & 15 == 0 {
        read_rider(c, rider, |r| r.velocity).map(f32::to_bits)
    } else {
        c.peek_at(&[velocity], |c| {
            let q = c.bus.read128(velocity);
            [0, 32, 64, 96].map(|bit| (q >> bit) as u32)
        })
    };
    let length = quad_length(q);
    let speed_scale = lit(c, SPD_GP_SPEED_SCALE);
    let mut speed = length * speed_scale;
    let mut label = SPD_LABEL_A;
    if settings & SPD_UNITS_FLAG == 0 {
        label = SPD_LABEL_B;
        let factor = lit(c, SPD_GP_UNITS_FACTOR);
        speed = speed * factor;
    }

    // The label: the element's position, scale and colour; the font takes colour and scale.
    let elem = elems.wrapping_add(SPD_ELEM);
    let position = elem_position_value(c, elem);
    let mut scale = elem_scale_value(c, elem);
    let colour = elem_colour_value(c, elem);
    let text = hud_font(c, hud);
    with_font(c, text, |f| f.color = colour.map(FpuF32::to_f32));
    let text = hud_font(c, hud);
    let base = read_font(c, text, |f| f.base_scale.map(FpuF32::from_f32));
    let font_scale = [base[0] * scale[0], base[1] * scale[1]];
    with_font(c, text, |f| f.scale = font_scale.map(FpuF32::to_f32));

    let text = hud_font(c, hud);
    let (edges, _) = measure_text_value(c, text, label, false, font_scale);
    let size = [edges[2], edges[3]];
    let align_x = c.lb(elems.wrapping_add(SPD_ELEM_ALIGN_X));
    let align_y = c.lb(elems.wrapping_add(SPD_ELEM_ALIGN_Y));
    let mut label_pos = align_elem_position_value(
        c,
        position,
        size,
        [FpuF32::ONE, FpuF32::ONE],
        sx(hud),
        sx(x),
        align_x,
        align_y,
    )?;
    let text = hud_font(c, hud);
    ssx3_game_render::text_draw::call_draw_text(c, text, label, label_pos[0].0, label_pos[1].0)?;

    // The number: sprintf("%d", (int)(speed + 0.5)), smaller from three digits.
    let number = (speed + HALF).to_i32();
    let digits = sprintf_guest_format(c, SPD_NUMBER_FORMAT, &[Arg::Int(sx(number as u32))]);
    let factor = if digits.len() < 3 {
        lit(c, SPD_GP_SCALE_SHORT)
    } else {
        lit(c, SPD_GP_SCALE_LONG)
    };
    scale = [scale[0] * factor, scale[1] * factor];
    let text = hud_font(c, hud);
    let base = read_font(c, text, |f| f.base_scale.map(FpuF32::from_f32));
    with_font(c, text, |f| {
        f.scale = [(base[0] * scale[0]).to_f32(), (base[1] * scale[1]).to_f32()];
    });

    // x = label x + width / 2; y = label y - (line * base.y * scale.y / 2 + offset).
    let offset = lit(c, SPD_GP_LABEL_OFFSET);
    label_pos[0] = label_pos[0] + size[0] * HALF;
    let text = hud_font(c, hud);
    let (line, base_y) = read_font(c, text, |f| {
        (
            FpuF32::from_i32(f.max_char_height),
            FpuF32::from_f32(f.base_scale[1]),
        )
    });
    let above = line * base_y * scale[1] * HALF + offset;
    label_pos[1] = label_pos[1] - above;
    lend(c, 0x10, |c, buf| {
        for (i, b) in digits.iter().chain(&[0u8]).enumerate() {
            c.sb(buf.wrapping_add(i as u32), *b as u64);
        }
        ssx3_game_render::text_draw::call_draw_text_centered(
            c,
            text,
            buf,
            label_pos[0].0,
            label_pos[1].0,
        )
    })?;

    // The font's scale goes back to its base scale.
    let text = hud_font(c, hud);
    with_font(c, text, |f| {
        f.scale = [
            f.base_scale[0],
            (FpuF32::from_f32(f.base_scale[1]) * FpuF32::ONE).to_f32(),
        ];
    });
    Ok(())
}

fn a_hud_draw_speedometer(c: &mut Cpu) {
    adapt(c, e_hud_draw_speedometer)
}

fn e_hud_draw_speedometer(c: &mut Cpu, a: &Args) -> Done {
    hud_draw_speedometer(c, a.w(0), a.w(1), a.w(2), a.w(3))?;
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, adapter, name).
/// PATH_UpdateTracks called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_path_update_tracks(c: &mut Cpu) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x003d4f10;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_path_update_tracks)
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
        if let Ok(v) = path_update_tracks(c) {
            c.g[V0][0] = v;
            c.g[RA][0] = ra;
            ret(c);
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (0x003e_12e0, a_stream_file_get_chunk, "StreamFile_GetChunk"),
    (0x002f_4a08, a_lens_fx_draw_sun, "LensFX_DrawSun"),
    (0x003d_4f10, a_path_update_tracks, "PATH_UpdateTracks"),
    (0x0042_c078, a_d_intr, "DIntr"),
    (0x0022_00c0, a_hud_draw_speedometer, "HUD_DrawSpeedometer"),
];

/// Typed and tested, not yet installed (the orchestrator moves them into [`TYPED`]).
#[cfg(test)]
pub const CANDIDATES: &[(u32, GuestFn, &str)] = &[];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, adopt_stale, fill};

    /// This module's gate word and magic (`target/gate/native/n32/gates.tsv` row `misc_3`).
    const GATE: u32 = DATA + 0x4930;
    const MAGIC: u32 = 0x5e32_0024;
    /// Private fixture range: `DATA + 0x174_0000 .. DATA + 0x178_0000`.
    const F: u32 = DATA + 0x174_0000;

    // --- Shared fixture and fakes. -------------------------------------------------------------

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident |$c:ident| $body:expr;)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c);
                    }
                    $body
                }
            )*

            fn arm(c: &mut Cpu) {
                static ONCE: std::sync::Once = std::sync::Once::new();
                ONCE.call_once(|| {
                    $(
                        hook(
                            ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)),
                            $name);
                    )*
                });
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    // LensFX fixture layout.
    const JRN: u32 = F + 0x0000;
    const SUN_CFG: u32 = F + 0x0400;
    const REND: u32 = F + 0x1000;
    const RVT: u32 = F + 0x4000;
    const REND_STATE: u32 = F + 0x5000;
    const FX: u32 = F + 0x6000;
    const VP: u32 = F + 0x6400;

    const PUSH_VIEW_ADDR: u32 = 0x0037_65b8;
    const POP_VIEW_ADDR: u32 = 0x0037_6768;
    const VIEW_SETUP_ADDR: u32 = 0x0037_7458;
    const PUSH_MATRIX_ADDR: u32 = 0x0039_56e8;
    const POP_MATRIX_ADDR: u32 = 0x0039_5730;
    const LOAD_MATRIX_ADDR: u32 = 0x0039_5c38;
    const DRAW_SPRITE_ADDR: u32 = 0x0037_7cf0;

    const LENS_ENTRY: u32 = 0x002f_4a08;

    fn lens_cfg(c: &mut Cpu, view: u32, off: u32) -> u32 {
        let idx = if view == 7 { 1 } else { 0 };
        c.bus.read32(SUN_CFG + idx * 0x20 + off)
    }

    gated_fakes! {
        fake_sun_red s09 OVERRIDE_002EE100 f_002ee100__generated |c| {
            let view = c.g[A0][0] as u32;
            c.f[0] = lens_cfg(c, view, 0x00);
            answer(c, 0);
        };
        fake_sun_green s09 OVERRIDE_002EE148 f_002ee148__generated |c| {
            let view = c.g[A0][0] as u32;
            c.f[0] = lens_cfg(c, view, 0x04);
            answer(c, 0);
        };
        fake_sun_blue s09 OVERRIDE_002EE190 f_002ee190__generated |c| {
            let view = c.g[A0][0] as u32;
            c.f[0] = lens_cfg(c, view, 0x08);
            answer(c, 0);
        };
        fake_sun_intensity s09 OVERRIDE_002EE1D8 f_002ee1d8__generated |c| {
            let view = c.g[A0][0] as u32;
            c.f[0] = lens_cfg(c, view, 0x0c);
            answer(c, 0);
        };
        fake_sun_size s09 OVERRIDE_002EE2B0 f_002ee2b0__generated |c| {
            let view = c.g[A0][0] as u32;
            c.f[0] = lens_cfg(c, view, 0x10);
            answer(c, 0);
        };
        fake_sun_texture s09 OVERRIDE_002EE220 f_002ee220__generated |c| {
            let view = c.g[A0][0] as u32;
            let tex = lens_cfg(c, view, 0x14);
            answer(c, tex);
        };
        fake_draw_flare_set s09 OVERRIDE_002F4690 f_002f4690__generated |c| {
            answer(c, 0);
        };
        fake_push_view s12 OVERRIDE_003765B8 f_003765b8__generated |c| {
            answer(c, 0);
        };
        fake_pop_view s12 OVERRIDE_00376768 f_00376768__generated |c| {
            answer(c, 0);
        };
        fake_view_setup s12 OVERRIDE_00377458 f_00377458__generated |c| {
            for i in 0..6u32 {
                c.bus.write32(JRN + 4 * i, c.f[12 + i as usize]);
            }
            answer(c, 0);
        };
        fake_push_matrix s13 OVERRIDE_003956E8 f_003956e8__generated |c| {
            answer(c, 0);
        };
        fake_pop_matrix s13 OVERRIDE_00395730 f_00395730__generated |c| {
            answer(c, 0);
        };
        fake_load_matrix s13 OVERRIDE_00395C38 f_00395c38__generated |c| {
            answer(c, 0);
        };
        fake_draw_sprite s12 OVERRIDE_00377CF0 f_00377cf0__generated |c| {
            let pos = c.g[A1][0] as u32;
            let size = c.g[A2][0] as u32;
            let uv0 = c.g[A3][0] as u32;
            let uv1 = c.g[T0][0] as u32;
            let col = c.g[T1][0] as u32;
            let base = JRN + 0x20;
            for w in 0..4u32 {
                let v = c.bus.read32(pos.wrapping_add(4 * w));
                c.bus.write32(base + 4 * w, v);
            }
            for w in 0..2u32 {
                let v = c.bus.read32(size.wrapping_add(4 * w));
                c.bus.write32(base + 0x10 + 4 * w, v);
                let v = c.bus.read32(uv0.wrapping_add(4 * w));
                c.bus.write32(base + 0x18 + 4 * w, v);
                let v = c.bus.read32(uv1.wrapping_add(4 * w));
                c.bus.write32(base + 0x20 + 4 * w, v);
            }
            for w in 0..4u32 {
                let v = c.bus.read32(col.wrapping_add(4 * w));
                c.bus.write32(base + 0x28 + 4 * w, v);
            }
            answer(c, 0);
        };
        fake_path_service s14 OVERRIDE_003D1E80 f_003d1e80__generated |c| {
            let n = c.bus.read32(PATH_SQ_CTL);
            c.bus.write32(PATH_SQ_CTL, n.wrapping_add(1));
            let v = if n < 8 {
                c.bus.read32(PATH_SQ_CTL + 0x10 + 4 * n)
            } else {
                0
            };
            answer(c, v);
        };
        fake_path_volume_fade s14 OVERRIDE_003D5A98 f_003d5a98__generated |c| {
            answer(c, 0);
        };
        fake_path_aux_fade s14 OVERRIDE_003D5CC0 f_003d5cc0__generated |c| {
            answer(c, 0);
        };
        fake_path_fade3 s14 OVERRIDE_003D5EE8 f_003d5ee8__generated |c| {
            answer(c, 0);
        };
        fake_path_queued s14 OVERRIDE_003D4950 f_003d4950__generated |c| {
            let t = c.g[A0][0] as u32;
            let idx = if t >= PATH_TRACK_BASE
                && t < PATH_TRACK_BASE.wrapping_add(PATH_TRACKS * 0x100)
            {
                (t - PATH_TRACK_BASE) >> 8
            } else {
                PATH_TRACKS
            };
            let v = c.bus.read32(PATH_QUEUED_TBL + 4 * idx);
            answer(c, v);
        };
        fake_path_advance s14 OVERRIDE_003D3D20 f_003d3d20__generated |c| {
            answer(c, 0);
        };
        fake_path_release s08 OVERRIDE_002AE9F8 f_002ae9f8__generated |c| {
            answer(c, 0);
        };
        fake_path_busy s08 OVERRIDE_002AEBD0 f_002aebd0__generated |c| {
            let h = c.g[A0][0] as u32;
            let v = c.bus.read32(PATH_BUSY_TBL + 4 * (h & 7));
            answer(c, v);
        };
        fake_path_volume s08 OVERRIDE_002AF428 f_002af428__generated |c| {
            let h = c.g[A0][0] as u32;
            let v = c.bus.read32(PATH_VOL_TBL + 4 * (h & 7));
            answer(c, v);
        };
    }

    const PATH_ENTRY: u32 = 0x003d_4f10;
    const PATH_STATE_OBJ: u32 = F + 0x1000;
    const PATH_TRACK_BASE: u32 = F + 0x2000;
    const PATH_BUSY_TBL: u32 = F + 0x4000;
    const PATH_VOL_TBL: u32 = F + 0x4040;
    const PATH_QUEUED_TBL: u32 = F + 0x4100;
    const PATH_SQ_CTL: u32 = F + 0x4300;

    fn lens_setup(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, MAGIC as u64 ^ LENS_ENTRY as u64, 0);
        c.pc = LENS_ENTRY;
        arm(c);
        for i in 0..0x40u32 {
            c.bus.write32(JRN + 4 * i, 0);
        }
        for idx in 0..2u32 {
            let base = SUN_CFG + idx * 0x20;
            c.bus.write32(base, r.f32(1.0));
            c.bus.write32(base + 4, r.f32(1.0));
            c.bus.write32(base + 8, r.f32(1.0));
            let intensity = if seed % 4 == 3 { 0 } else { r.f32(2.0) };
            c.bus.write32(base + 0x0c, intensity);
            let size = if seed % 3 == 0 {
                0x3f80_0000
            } else {
                r.f32(400.0)
            };
            c.bus.write32(base + 0x10, size);
            c.bus.write32(base + 0x14, r.next_u32() % 8);
        }
        c.bus.write16(
            FX.wrapping_add(FX_VISIBLE),
            if seed % 9 == 0 { 0 } else { 1 },
        );
        c.bus.write32(FX.wrapping_add(FX_SUN_X), r.f32(600.0));
        c.bus.write32(FX.wrapping_add(FX_SUN_Y), r.f32(400.0));
        c.bus.write32(
            FX.wrapping_add(FX_INTENSITY),
            if seed % 5 == 2 { 0 } else { r.f32(1.0) },
        );
        for i in 0..4u32 {
            let bits = if seed % 7 == 0 {
                r.edge_f32()
            } else {
                r.f32(640.0)
            };
            c.bus.write32(VP + 4 * i, bits);
        }
        c.bus.write32(GAME_GP.wrapping_add(RENDERER_GP), REND);
        fill(c, &mut r, REND, 0x1200 / 4);
        let st = REND_STATE + 4 * (seed % 4);
        c.bus.write32(REND.wrapping_add(RENDER_STATE), st);
        fill(c, &mut r, REND_STATE, 0x80 / 4);
        for i in 0..5u32 {
            c.bus.write32(DEFAULT_RENDER_STATE + 4 * i, r.next_u32());
        }
        c.bus.write32(REND.wrapping_add(RENDER_VTABLE), RVT);
        fill(c, &mut r, RVT, 0x300 / 4);
        for (off, target) in [
            (SLOT_PUSH_VIEW, PUSH_VIEW_ADDR),
            (SLOT_POP_VIEW, POP_VIEW_ADDR),
            (SLOT_VIEW_SETUP, VIEW_SETUP_ADDR),
            (SLOT_PUSH_MATRIX, PUSH_MATRIX_ADDR),
            (SLOT_POP_MATRIX, POP_MATRIX_ADDR),
            (SLOT_LOAD_MATRIX, LOAD_MATRIX_ADDR),
            (SLOT_DRAW_SPRITE, DRAW_SPRITE_ADDR),
        ] {
            let delta = (r.next_u32() as i16) as u16;
            c.bus.write16(RVT + off, delta);
            c.bus.write32(RVT + off + 4, target);
        }
        c.g[A0][0] = sx(FX);
        c.g[A1][0] = sx(VP);
        c.g[A2][0] = match seed % 3 {
            0 => 0,
            1 => sx(1),
            _ => ((r.next_u32() as u64) << 32) | 0x0000_0001,
        };
    }

    fn new_lens(c: &mut Cpu) {
        a_lens_fx_draw_sun(c);
    }

    /// `LensFX_DrawSun` against the generated body.
    ///
    /// Branches reached: sun not visible (early exit, no calls); visible with view 6 (`a2 == 0`)
    /// and view 7 (`a2` nonzero, including nonzero high word); size == 1.0 (widened to 320.0) and
    /// other sizes; alpha <= 0.0 (hidden after the texture getter) and positive (full draw).
    /// The full draw reaches all seven renderer slots through their real implementation
    /// addresses with zero/positive/negative deltas, the unaligned state-record copy and each
    /// state mask/store (old record copy vs default record at `0x501420` and the blend/test bits),
    /// the texture-table halfword store, DrawSprite3D with the typed-filled pos/size/UV/colour
    /// buffers (journalled into fixture RAM), the flare-set call, state pop and both pop calls.
    #[test]
    fn lens_fx_draw_sun_boundary() {
        fakes::boundary(new_lens, 160, &|c, seed| {
            lens_setup(c, seed);
        });
    }

    #[test]
    fn lens_fx_draw_sun_live() {
        let live = |c: &mut Cpu| {
            adopt_stale::<FlareSet>(c, FX);
            new_lens(c);
        };
        fakes::boundary(live, 160, &|c, seed| {
            lens_setup(c, seed);
        });
    }

    fn path_setup(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, MAGIC as u64 ^ PATH_ENTRY as u64, 0);
        c.pc = PATH_ENTRY;
        arm(c);
        for reg in [A0, A1, A2, A3] {
            c.g[reg][0] = 0;
        }
        let streamed = seed % 2 == 0;
        let mode = if streamed {
            b'B'
        } else if seed % 4 == 0 {
            0
        } else {
            b'A'
        };
        c.bus.write8(PATH_MODE, mode);
        c.bus.write32(PATH_STATE, PATH_STATE_OBJ);
        let time = if seed % 11 == 0 {
            r.next_u32()
        } else {
            0x1000 + r.next_u32() % 0x1_0000
        };
        c.bus.write32(PATH_TIME, time);
        let tick_pool = [0u32, 1, 2, 0x100, 0x1000, 0xffff_ffff, 0x8000_0000];
        let tick_n = if seed % 13 == 0 {
            tick_pool[(seed as usize / 13) % tick_pool.len()]
        } else {
            1 + r.next_u32() % 0x1000
        };
        let tick_s = if seed % 17 == 0 {
            tick_pool[(seed as usize / 17) % tick_pool.len()]
        } else {
            1 + r.next_u32() % 0x1000
        };
        c.bus.write32(PATH_STATE_OBJ + PATH_TICK_NORMAL, tick_n);
        c.bus.write32(PATH_STATE_OBJ + PATH_TICK_STREAMED, tick_s);
        fill(c, &mut r, PATH_STATE_OBJ + 0x58, 24);

        let step = if streamed { tick_s } else { tick_n };
        let half = step >> 1;
        for i in 0..24u32 {
            let t = PATH_TRACK_BASE + i * 0x100;
            let used = r.next_u32() % 6 != 0;
            c.bus
                .write32(PATH_STATE_OBJ + 0x58 + 4 * i, if used { t } else { 0 });
            let queued = match r.next_u32() % 5 {
                0 => 0,
                1 => 1,
                2 => 5,
                3 => 100,
                _ => 0xffff_ffff,
            };
            c.bus.write32(PATH_QUEUED_TBL + 4 * i, queued);
            if !used {
                continue;
            }
            fill(c, &mut r, t, 0x60 / 4);
            let busy = if r.next_u32() % 5 == 0 {
                (1 + r.next_u32() % 3) as u8
            } else {
                0
            };
            c.bus.write8(t + TRACK_BUSY, busy);
            let node = if r.next_u32() % 4 == 0 {
                0xffffu16
            } else {
                (r.next_u32() % 12) as u16
            };
            c.bus.write16(t + TRACK_NODE, node);
            c.bus.write32(
                t + TRACK_ACTIVE,
                if r.next_u32() % 5 == 0 {
                    0
                } else {
                    1 + r.next_u32()
                },
            );
            for f in [TRACK_VOLUME_FADE, TRACK_AUX_FADE, TRACK_FADE3] {
                let v = if r.next_u32() % 3 == 0 {
                    (r.next_u32() % 0x80) as u8
                } else {
                    0xff
                };
                c.bus.write8(t + f, v);
            }
            let sflag = if r.next_u32() % 4 == 0 {
                2
            } else {
                (r.next_u32() % 2) as u8
            };
            c.bus.write8(t + TRACK_STREAMED, sflag);
            let handle = (1 + r.next_u32() % 4) as u32;
            c.bus.write32(t + TRACK_HANDLE, handle);
            let lead = match r.next_u32() % 5 {
                0 => -0x100i32,
                1 => -1,
                2 => 0,
                3 => 1,
                _ => (r.next_u32() % 0x200) as i32 - 0x100,
            };
            c.bus.write32(t + TRACK_LEAD, lead as u32);
            let stop_at = match i % 3 {
                0 => {
                    let sum = time.wrapping_add(half);
                    sum.wrapping_sub(1 + r.next_u32() % 3)
                }
                1 => {
                    let sum = time.wrapping_add(half);
                    sum.wrapping_add(1 + r.next_u32() % 3)
                }
                _ => 0,
            };
            c.bus.write32(t + TRACK_STOP_AT, stop_at);
            let deadline = if i % 2 == 0 {
                0
            } else {
                let base = time.wrapping_add(lead as u32).wrapping_add(step);
                let delta = (r.next_u32() % 5) as i32 - 2;
                base.wrapping_add(delta as u32)
            };
            c.bus.write32(t + TRACK_DEADLINE, deadline);
            if i % 2 == 0 {
                c.bus.write8(t + TRACK_PLAY_STATE, 0);
            } else {
                c.bus
                    .write8(t + TRACK_PLAY_STATE, (1 + r.next_u32() % 3) as u8);
            }
        }
        c.bus.write32(PATH_QUEUED_TBL + 4 * PATH_TRACKS, 0);
        for h in 0..8u32 {
            c.bus.write32(PATH_BUSY_TBL + 4 * h, (h + seed) % 2);
            c.bus.write32(PATH_VOL_TBL + 4 * h, (h + seed / 2) % 2);
        }
        let sched = match seed % 4 {
            0 => [0u32, 0, 0, 0, 0, 0, 0, 0],
            1 => [0, 1, 0, 0, 0, 0, 0, 0],
            2 => [1, 0, 1, 0, 0, 0, 0, 0],
            _ => [0, 1, 1, 0, 0, 0, 0, 0],
        };
        c.bus.write32(PATH_SQ_CTL, 0);
        for i in 0..8u32 {
            c.bus.write32(PATH_SQ_CTL + 0x10 + 4 * i, sched[i as usize]);
        }
    }

    fn new_path(c: &mut Cpu) {
        a_path_update_tracks(c);
    }

    /// `PATH_UpdateTracks` against the generated body.
    ///
    /// Branches reached: normal (`'A'`/other) and streamed (`'B'`) mode; used/idle/busy slots;
    /// negative/zero/positive node halfword; active/inactive voices; each of the three fade bytes
    /// on and off; matching/mismatching streamed flag; pending stop before and at its time
    /// (release, clear stop); platform not busy/busy; queued counts above/below the lead with and
    /// without a deadline (nonzero and zero); play-state clear/playing; getVolume zero/nonzero;
    /// track advance; the initial queue service in normal mode and drain loops of one, two and
    /// three calls. The event back-edge delivery (head `0x3d4f90`/`0x3d50e0`) is not reached by the
    /// 60 Hz fixtures (no cycles are charged natively, so no event is due).
    #[test]
    fn path_update_tracks_boundary() {
        fakes::boundary(new_path, 160, &|c, seed| {
            path_setup(c, seed);
        });
    }

    // DIntr test.
    const D_INTR_ENTRY: u32 = 0x0042_c078;
    const D_INTR_RESULT: u32 = F + 0x7000;

    fn new_d_intr(c: &mut Cpu) {
        a_d_intr(c);
        let v = c.g[V0][0];
        c.bus.write64(D_INTR_RESULT, v);
    }

    /// `DIntr` against the generated body: Status.EIE clear (returns 0 without `di`) and set
    /// (returns 1 after one `di`; the repeated-EIE/event branch is unreachable because `di`
    /// always clears EIE in this machine), with random other Status bits.
    #[test]
    fn d_intr_boundary() {
        fakes::boundary_mapped(
            new_d_intr,
            64,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, MAGIC as u64 ^ D_INTR_ENTRY as u64, 0);
                c.pc = D_INTR_ENTRY;
                c.bus.write32(GATE, MAGIC);
                c.bus.write64(D_INTR_RESULT, 0);
                let status = r.next_u32() & !STATUS_EIE;
                c.cop0[12] = if seed % 2 == 0 {
                    status
                } else {
                    status | STATUS_EIE
                };
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- HUD_DrawSpeedometer. ------------------------------------------------------------------

    const SPD_ENTRY: u32 = 0x0022_00c0;
    const SPD_GATE: u32 = F + 0x3_0000;
    const SPD_MAGIC: u32 = 0x5e43_0022;
    const SPD_HUD: u32 = F + 0x1_0000;
    const SPD_FONT: u32 = F + 0x1_1000;
    const SPD_TEXT_LINE: u32 = 0x14;
    const SPD_TEXT_BASE_SCALE: u32 = 0x30;
    const SPD_GLYPHS: u32 = F + 0x1_2000;
    const SPD_ELEMS: u32 = F + 0x1_3000;
    const SPD_RIDER: u32 = F + 0x1_4000;
    const SPD_VT: u32 = F + 0x1_5000;
    const SPD_VEC: u32 = F + 0x1_5100;
    /// What the velocity method answers: `SPD_VEC`, or (the game's shape) the rider's velocity.
    const SPD_ANSWER: u32 = SPD_GATE + 8;

    macro_rules! speedo_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident |$c:ident| $body:expr;)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(SPD_GATE) != SPD_MAGIC {
                        return fall_back($c);
                    }
                    $body
                }
            )*

            fn arm_speedo(c: &mut Cpu) {
                static ONCE: std::sync::Once = std::sync::Once::new();
                ONCE.call_once(|| {
                    $(
                        hook(
                            ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)),
                            $name);
                    )*
                });
                c.bus.write32(SPD_GATE, SPD_MAGIC);
            }
        };
    }

    /// An alignment helper answers a coordinate in `f0` that depends on its arguments (the vertical
    /// helper has no `a2`: the real `HUD_AlignElemPos` leaves a stale one there).
    fn align_answer(c: &mut Cpu, target: u32) {
        let h = fakes::mix(
            c.f[12] as u64
                ^ (c.f[13] as u64) << 32
                ^ (c.f[14] as u64).rotate_left(11)
                ^ c.g[A0][0]
                ^ c.g[A1][0].rotate_left(7)
                ^ if target == 0x0021_e750 {
                    c.g[A2][0].rotate_left(13)
                } else {
                    0
                },
        );
        c.f[0] = (((h % 2001) as i32 - 1000) as f32).to_bits();
        fakes::fake_call(c, target);
    }

    speedo_fakes! {
        spd_be_get s01 OVERRIDE_0014DC80 f_0014dc80__generated |c| fakes::fake_call(c, 0x0014_dc80);
        spd_be_interface s01 OVERRIDE_0014DD58 f_0014dd58__generated |c| fakes::fake_call(c, 0x0014_dd58);
        spd_draw_text s12 OVERRIDE_00391CB0 f_00391cb0__generated |c| fakes::fake_call(c, 0x0039_1cb0);
        spd_draw_centered s12 OVERRIDE_00392908 f_00392908__generated |c| fakes::fake_call(c, 0x0039_2908);
        spd_get_colour s04 OVERRIDE_001E91A8 f_001e91a8__generated |c| fakes::fold(c, ssx3_game_base::difftest::fakes::deleted_body);
        spd_get_pos s04 OVERRIDE_001E91F8 f_001e91f8__generated |c| fakes::fold(c, ssx3_game_base::difftest::fakes::deleted_body);
        spd_get_scale s04 OVERRIDE_001E9290 f_001e9290__generated |c| fakes::fold(c, ssx3_game_base::difftest::fakes::deleted_body);
        spd_measure s12 OVERRIDE_00391FB0 f_00391fb0__generated |c| fakes::fold(c, ssx3_game_base::difftest::fakes::deleted_body);
        spd_align s04 OVERRIDE_001F10F8 f_001f10f8__generated |c| ssx3_game_base::difftest::fakes::deleted_body(c);
        spd_align_x s05 OVERRIDE_0021E750 f_0021e750__generated |c| align_answer(c, 0x0021_e750);
        spd_align_y s05 OVERRIDE_0021E7A8 f_0021e7a8__generated |c| align_answer(c, 0x0021_e7a8);
        spd_sprintf s15 OVERRIDE_00417828 f_00417828__generated |c| {
            // `sprintf` calls `strlen` inside: that one runs plain, inside this fold.
            c.bus.write32(SPD_GATE + 4, 1);
            fakes::fold(c, ssx3_game_base::difftest::fakes::deleted_body);
            c.bus.write32(SPD_GATE + 4, 0);
        };
        spd_strlen s15 OVERRIDE_00416810 f_00416810__generated |c| {
            if c.bus.read32(SPD_GATE + 4) != 0 {
                ssx3_game_base::difftest::fakes::deleted_body(c)
            } else {
                fakes::fold(c, ssx3_game_base::difftest::fakes::deleted_body)
            }
        };
    }

    fn uf(r: &mut Rng, lo: f32, hi: f32) -> u32 {
        (lo + (r.next_u32() as f32 / u32::MAX as f32) * (hi - lo)).to_bits()
    }

    fn speedo_setup(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, 0x5e43_0022_0000_0000, 0);
        crate::difftest::elf_image(c);
        arm_speedo(c);
        c.pc = SPD_ENTRY;
        // The image's strings and constants: on hash words the folded `sprintf` (with the C
        // library state it reads) writes past the old body's 8-byte buffer, over its saved `ra`.
        // The number format is the one the typed code documents; the labels and the `gp`
        // constants are this fixture's own (a speed scale that gives 0 to about 250 for the
        // magnitudes below, a units factor, the short and long number scales and the offset).
        crate::difftest::c_library(c);
        for (at, text) in [
            (SPD_NUMBER_FORMAT, "%d"),
            (SPD_LABEL_A, "KPH"),
            (SPD_LABEL_B, "MPH"),
        ] {
            crate::difftest::put_c_str(c, at, text);
        }
        crate::difftest::put_floats(
            c,
            &[
                (GAME_GP.wrapping_sub(SPD_GP_SPEED_SCALE), 0.036),
                (GAME_GP.wrapping_sub(SPD_GP_UNITS_FACTOR), 0.621_371),
                (GAME_GP.wrapping_sub(SPD_GP_SCALE_SHORT), 1.0),
                (GAME_GP.wrapping_sub(SPD_GP_SCALE_LONG), 0.8),
                (GAME_GP.wrapping_sub(SPD_GP_LABEL_OFFSET), 6.0),
            ],
        );
        // The HUD, its font (glyphs for 0x20..=0x7e in order, no shadow) and the elements.
        c.bus.write32(SPD_HUD + SPD_HUD_TEXT, SPD_FONT);
        for (field, v) in [
            (0u32, 95u32),
            (4, SPD_GLYPHS),
            (8, 0),
            (0xc, 0x20),
            (0x10, 0x7e),
        ] {
            c.bus.write32(SPD_FONT + field, v);
        }
        c.bus
            .write32(SPD_FONT + SPD_TEXT_LINE, 1 + r.next_u32() % 40);
        for field in (0x18..0x28).step_by(4) {
            let v = uf(&mut r, 0.0, 3.0);
            c.bus.write32(SPD_FONT + field, v);
        }
        for k in 0..2 {
            let v = uf(&mut r, 1.0, 20.0);
            c.bus.write32(SPD_FONT + SPD_TEXT_BASE_SCALE + 4 * k, v);
        }
        fill(c, &mut r, SPD_GLYPHS, 95 * 3);
        let elem = SPD_ELEMS + SPD_ELEM;
        c.bus.write16(elem, (r.next_u32() % 640) as u16);
        c.bus.write16(elem + 2, (r.next_u32() % 448) as u16);
        for k in 0..2 {
            let v = uf(&mut r, 0.2, 3.0);
            c.bus.write32(elem + 8 + 4 * k, v);
        }
        for k in 0..4 {
            let v = uf(&mut r, 0.0, 1.0);
            c.bus.write32(elem + 0x10 + 4 * k, v);
        }
        c.bus
            .write8(SPD_ELEMS + SPD_ELEM_ALIGN_X, (r.next_u32() % 3) as u8);
        c.bus
            .write8(SPD_ELEMS + SPD_ELEM_ALIGN_Y, (r.next_u32() % 3) as u8);
        // The rider's velocity provider: a vtable slot with a small delta to the fake method,
        // answering `SPD_ANSWER` (the test map), a vector of one to four digits of speed.
        c.bus.write32(SPD_RIDER + SPD_RIDER_VELOCITY, SPD_VT);
        let delta = (r.next_u32() % 0x20) as i32 * 4 - 0x40;
        c.bus.write16(SPD_VT + 0x10, delta as i16 as u16);
        c.bus.write32(SPD_VT + 0x14, fakes::FAKE);
        let magnitude = [0.0, 20.0, 400.0, 1500.0, 3500.0][seed as usize % 5];
        // A third of the seeds take the game's shape: the method answers the rider's velocity,
        // adopted with wrong bytes behind it in half of them.
        let typed = (seed / 10) % 3;
        let vec = if typed != 0 {
            SPD_RIDER + SPD_RIDER_VELOCITY_FIELD
        } else {
            SPD_VEC
        };
        c.bus.write32(SPD_ANSWER, vec);
        for k in 0..4 {
            let v = r.f32(magnitude);
            c.bus.write32(vec + 4 * k, v);
        }
        // Settings word 0: the units flag both ways.
        let w0 = c.bus.read32(SPD_SETTINGS) & !SPD_UNITS_FLAG;
        let w0 = if (seed / 5) % 2 == 0 {
            w0 | SPD_UNITS_FLAG
        } else {
            w0
        };
        c.bus.write32(SPD_SETTINGS, w0);
        c.g[A0][0] = sx(SPD_HUD);
        c.g[A1][0] = sx(SPD_ELEMS);
        c.g[A2][0] = sx(SPD_RIDER);
        c.g[A3][0] = sx(r.next_u32());
        if typed == 2 {
            crate::difftest::adopt_stale::<ssx3_game_base::race::Rider>(c, SPD_RIDER);
        }
    }

    fn speedo_map(c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        match r[0] as u32 {
            // The old body's `HUD_AlignElemPos` runs for real: its own entry is not compared, the
            // alignment helpers it calls are.
            0x001f_10f8 => fakes::Map::Drop(0),
            // The velocity method of the fixture's provider answers the vector.
            t if t == fakes::FAKE => fakes::Map::AsWith(*r, u64::from(c.bus.read32(SPD_ANSWER))),
            _ => fakes::Map::Keep,
        }
    }

    fn new_speedo(c: &mut Cpu) {
        a_hud_draw_speedometer(c);
    }

    /// `HUD_DrawSpeedometer` against the generated body, with the getters, the measure, `sprintf`
    /// and `strlen` of the old side folded (their real bodies run, unrecorded) and the draws,
    /// the BE calls and the alignment helpers answered deterministically.
    ///
    /// Branches reached: units flag set and clear (second label and factor); one, two and three
    /// digits (the `strlen < 3` scale choice; magnitudes 0 to 3500 give 0 to about 250); the
    /// alignment bytes 0 to 2 on both axes; a random flags argument; random element position,
    /// scale, colour and font line/base scale; a velocity delta both signs. Not reached: negative
    /// speeds (a length is never negative) and the NaN/inf paths (the PS2 has none).
    #[test]
    fn hud_draw_speedometer_boundary() {
        fakes::boundary_mapped(new_speedo, 160, &speedo_setup, speedo_map, &[]);
    }

    // --- StreamFile_GetChunk. ------------------------------------------------------------------

    const SF_ENTRY: u32 = 0x003e_12e0;
    const SF_GATE: u32 = F + 0x3_0010;
    const SF_MAGIC: u32 = 0x5e47_f201;
    /// The stream block, the channel entry and the chunk ring of the fixture.
    const SF_STREAM: u32 = F + 0x3_4000;
    const SF_CHANNEL: u32 = F + 0x3_4400;
    const SF_RING_BASE: u32 = F + 0x3_5000;
    const SF_SIGNATURE: u32 = 0x4d52_5453;

    macro_rules! sf_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident |$c:ident| $body:expr;)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(SF_GATE) != SF_MAGIC {
                        return fall_back($c);
                    }
                    $body
                }
            )*

            fn arm_sf(c: &mut Cpu) {
                static ONCE: std::sync::Once = std::sync::Once::new();
                ONCE.call_once(|| {
                    $(
                        hook(
                            ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)),
                            $name);
                    )*
                });
                c.bus.write32(SF_GATE, SF_MAGIC);
            }
        };
    }

    sf_fakes! {
        // The old side's validation runs for real, unrecorded (the typed side owns the core).
        sf_validate s14 OVERRIDE_003DFBD0 f_003dfbd0__generated |c| fakes::fold(c, ssx3_game_base::difftest::fakes::deleted_body);
        sf_mutex_lock s14 OVERRIDE_003E5700 f_003e5700__generated |c| fakes::fake_call(c, 0x003e_5700);
        sf_mutex_unlock s14 OVERRIDE_003E5760 f_003e5760__generated |c| fakes::fake_call(c, 0x003e_5760);
    }

    /// A ring of chunks `[wrap word, tag|size]`: `n` real chunks then a wrap marker (-1) that
    /// sends the walk back to the ring start. Returns (chunk addresses, tag bytes).
    fn sf_ring(
        c: &mut Cpu,
        r: &mut Rng,
        mine: u32,
        n: usize,
        forced: usize,
    ) -> (Vec<u32>, Vec<u32>) {
        let mut at = SF_RING_BASE;
        let (mut addrs, mut tags) = (Vec::new(), Vec::new());
        for i in 0..n {
            let size = 0x10 + 4 * (r.next_u32() % 8);
            let tag = if i == forced {
                mine
            } else {
                1 + r.next_u32() % 3
            };
            c.bus.write32(at, 0);
            c.bus.write32(at + 4, tag << 24 | size);
            addrs.push(at);
            tags.push(tag);
            at += size;
        }
        // The marker: a tag no channel uses, so the walk always passes it.
        c.bus.write32(at, u32::MAX);
        c.bus.write32(at + 4, 0x0000_0010);
        (addrs, tags)
    }

    fn sf_setup(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, 0x5e47_f201_0000, 0);
        c.pc = SF_ENTRY;
        arm_sf(c);
        c.bus.write32(SF_STREAM, SF_SIGNATURE);
        c.bus.write32(SF_STREAM + SF_MUTEX, r.next_u32());
        c.bus.write32(SF_STREAM + SF_RING, SF_RING_BASE);
        // The channel's tag is 1..=3 (never the marker's 0).
        let mine = 1 + r.next_u32() % 3;
        let n = 4 + (r.next_u32() % 4) as usize;
        let first = r.next_u32() as usize % n;
        let forced = (first + 1 + r.next_u32() as usize % (n - 1)) % n;
        let (addrs, tags) = sf_ring(c, &mut r, mine, n, forced);
        // The next chunk is `first`, with a stale tag byte over its size.
        let size = c.bus.read32(addrs[first] + 4) & CHUNK_SIZE_MASK;
        c.bus.write32(SF_CHANNEL, SF_STREAM);
        c.bus.write32(SF_CHANNEL + CH_TAG, mine);
        c.bus.write32(SF_CHANNEL + CH_NEXT, addrs[first]);
        let _ = tags;
        // Queued: nothing, exactly the chunk (nothing left), less (negative) or more (walk on).
        let queued = match seed % 5 {
            0 => 0,
            1 => size,
            2 => size.wrapping_sub(1 + r.next_u32() % 8),
            _ => size + 1 + r.next_u32() % 0x100,
        };
        c.bus.write32(SF_CHANNEL + CH_QUEUED, queued);
        // Invalid handles: null, a block without the signature; valid ones, some with high bits.
        let handle = match seed % 11 {
            3 => 0,
            6 => {
                c.bus.write32(SF_STREAM, r.next_u32() | 1);
                SF_CHANNEL as u64
            }
            9 => (SF_CHANNEL as u64) | 1 << 40,
            _ => SF_CHANNEL as u64,
        };
        c.g[A0][0] = handle;
    }

    fn new_get_chunk(c: &mut Cpu) {
        a_stream_file_get_chunk(c);
        let v = c.g[V0][0];
        c.bus.write64(F + 0x7008, v);
    }

    /// `StreamFile_GetChunk` against the generated body, the old side's `StreamFile_Validate`
    /// folded and the mutex calls faked (compared by their arguments).
    ///
    /// Branches reached: null handle; handle with a bad signature; a high-bit handle; empty
    /// queue (`queued == 0`); queue exactly the chunk (nothing left, no walk) and shorter than
    /// the chunk (negative left, no walk); more queued: the next chunk already carries the tag,
    /// or the walk passes other tags, the wrap marker (-1: back to the ring start) and finds it.
    /// The stale tag byte of the taken chunk is cleared in all valid cases.
    #[test]
    fn stream_file_get_chunk_boundary() {
        fakes::boundary(new_get_chunk, 220, &sf_setup);
    }

    /// An event in the ring walk is delivered at the loop head. It makes the chunk the walk
    /// stands on longer, so both sides pass the next chunk of the channel and take the one after.
    #[test]
    fn stream_file_get_chunk_delivers_events() {
        const EVENTS: u32 = F + 0x7010;
        const THIRD: u32 = SF_RING_BASE + 0x40;
        fn event(c: &mut Cpu) -> bool {
            assert_eq!(c.pc, CHUNK_LOOP_HEAD);
            let n = c.bus.read32(EVENTS);
            c.bus.write32(EVENTS, n + 1);
            let word = c.bus.read32(THIRD + CHUNK_TAG_SIZE);
            c.bus.write32(THIRD + CHUNK_TAG_SIZE, word + 0x20);
            true
        }
        fn new(c: &mut Cpu) {
            new_get_chunk(c);
            assert_eq!(c.bus.read32(EVENTS), 1);
            assert_eq!(c.bus.read32(SF_CHANNEL + CH_NEXT), SF_RING_BASE + 0x80);
        }
        fakes::boundary(new, 1, &|c, _| {
            sf_setup(c, 4);
            // The channel's chunk, two of others, then two of the channel's, 0x20 bytes each.
            for (i, tag) in [1u32, 2, 3, 1, 1].into_iter().enumerate() {
                let at = SF_RING_BASE + 0x20 * i as u32;
                c.bus.write32(at + CHUNK_WRAP, 0);
                c.bus.write32(at + CHUNK_TAG_SIZE, tag << 24 | 0x20);
            }
            c.bus.write32(SF_CHANNEL + CH_TAG, 1);
            c.bus.write32(SF_CHANNEL + CH_NEXT, SF_RING_BASE);
            c.bus.write32(SF_CHANNEL + CH_QUEUED, 0x60);
            c.bus.write32(EVENTS, 0);
            c.hooks.event = event;
            c.next_event = 0;
        });
    }
}
