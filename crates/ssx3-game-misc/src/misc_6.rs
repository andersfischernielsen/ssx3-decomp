//! `misc_6` (misc), native (cluster n32, list `list-n32-misc-misc-6`): `logf`, `EIntr`,
//! `memcmp`, `RaceStateRace_Update`, `HUD_DrawStretchedPanel`, `WorldLightMan_LightInstanceCB`,
//! `PATH_TrackSetVolume`, `StreamFile_ConsumeBytes` and `StreamFile_ReleaseChunk`.
//!
//! Guest objects and globals stay in guest RAM at their real layouts, reached through the named
//! offsets below. Calls into code that is still register-level stay `gcall` / `call_full` calls
//! by address, so the call logs match the generated twins'. Whole 64-bit lanes are preserved
//! where the old bodies pass or return them (`logf`'s soft-double/float arguments and results,
//! `RaceStateRace_Update`'s incoming AI pointer and whole `v0` comparison of
//! `AI_AllPlayersFinished`, `WorldLightMan_LightInstanceCB`'s incoming instance pointer,
//! `PATH_TrackSetVolume`'s whole `v0` passthrough, and `StreamFile_ConsumeBytes`'s whole `v0`).
//!
//! Floats: `logf` passes the raw `FpuF32` bits and calls the libm helpers with the exact `f12`
//! lane; `HUD_DrawStretchedPanel` uses [`FpuF32`] arithmetic in the old operation order and sets
//! `f12`..`f17` at each `HUD_DrawPanelSegment` call. `logf`'s exception record is a typed-owned
//! `0x70`-byte scratch frame filled by the typed code and lent to the one `matherr` call (which
//! reads only `EXC_ARG1` and never writes the record; the old body's `EXC_ERR` readback is a
//! local zero and `EXC_RETVAL` is carried in Rust because the callee does not write them).
//! `HUD_DrawStretchedPanel` likewise fills its
//! `0x80`-byte frame's 16-byte colour buffer and lends it to the read-only `HUD_DrawPanelSegment`
//! colour argument.
//!
//! `HUD_DrawMeterBar` (0x0021d1a0, n45) is native: the element getters and `HUD_AlignElemPos`
//! are the owned `ssx3_game_fe::hud_elements` cores (`elem_position_value`, `elem_size_value`,
//! `elem_scale_value`, `align_elem_position_value`; `ssx3-game-misc` already depends on
//! `ssx3-game-fe`, which does not depend on misc), so no scratch vector remains. The only guest
//! buffer is the four-vertex quad (typed code fills it, `DrawPrims` only reads it). The rect it
//! writes to its out-pointer is an owned result: [`hud_draw_meter_bar_value`] answers
//! `[x, y, w, h]`, [`hud_draw_meter_bar`] (the adapter's function) stores the same words in the
//! same order, and [`hud_draw_meter_bar_with`] hands the `(offset, value)` pairs to a callback at
//! the point the original stores them. `cOVStateHUD1P_Render` calls the value core.
//!
//! `StreamFile_ReleaseChunk` (0x003e13e8, n47) is native: the stream block comes from the owned
//! `ssx3_game_sys::ea_stream_file::stream_file_validate_value` core (no out-word scratch), and
//! `StreamFile_ConsumeBytes`, the stream mutex and `StreamFile_IssueRead` stay `gcall`s by address.
//!
//! `ComputerActorRider_CruiseApproachJump` (0x001009e0) is typed (test-only `CANDIDATES`, not yet
//! in `TYPED`): `ssx3_game_ai::computer_4::computer_actor_rider_find_jump_marker_value` answers
//! the five out words as an owned `JumpMarker`, `ssx3_game_ai::computer_think::steer_target_value`
//! and `ssx3_game_ai::computer::computer_actor_rider_compute_steer_value` pass the steering
//! target as a value. No guest scratch remains.
//!
//! `Rider_ProbeRail` (0x001086b8) is typed (test-only `CANDIDATES`): the rail search answers
//! its count and nearest point as owned values
//! (`ssx3_game_intersect::worldsphtree_8::overlap_list_find_nearest_rail_hit`); the one buffer
//! lent to it is the probe point it searches around.
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers (apart from
//! the read-only scratch frames above and the held bodies), event back-edge delivery timing in
//! `memcmp` (native code charges no cycles, so the 60 Hz boundary fixtures never make an event
//! due), incidental register/LO/HI leftovers (except the computed `mult`/`div` LO/HI in
//! `PATH_TrackSetVolume`), and stale argument registers for callees that ignore them. Kernel
//! services: none.

use crate::abi::{arg, arg64, farg, ret, set_fret, set_ret};
use crate::call::{JOB_RA, Unwound, call_ptr, gcall, gvcall};
use crate::events::{deliver_event_here, event_due};
use crate::guest::Addr;
use crate::ps2f::{FpuF32, VuF32, lanes};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::cpu::sx;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_animation::animmodel::skel_bone;
use ssx3_game_base::hud::{Hud1P, read_hud};
use ssx3_game_base::pathfinder::with_track;
use ssx3_game_base::race::rider_owner::{OWN_FIELDS, read_computer_fields, with_computer_fields};
use ssx3_game_base::race::{Ai, GameModule, read_rider};
use ssx3_game_base::ui::{TextureElement, read_texture_element};
use ssx3_game_base::vbase::vbase;
use ssx3_game_fe::hud_elements::{
    align_elem_position_value, elem_position_value, elem_scale_value, elem_size_value,
};
use ssx3_game_sys::ea_stream_file::stream_file_validate_value;

const RIDER_PROBE_RAIL_ENTRY: u32 = 0x0010_86b8;

type R<T> = Result<T, Unwound>;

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

/// Run `f` on a scratch frame of `bytes` bytes below `sp`, restored on normal completion (the
/// old body's frame stays lowered when a callee unwinds).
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

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

// --- Guest functions still called by address. --------------------------------------------------

const IEEE754_LOGF: u32 = 0x0040_e550;
const ISNANF: u32 = 0x0040_f9d0;
const EXTENDSFDF2: u32 = 0x0041_3af8;
const SUBDF3: u32 = 0x0041_1f70;
const GETREENT: u32 = 0x0041_5fb8;
const MATHERR: u32 = 0x0040_f878;
const TRUNCDFSF2: u32 = 0x0041_27a8;

const AI_ALL_PLAYERS_FINISHED: u32 = 0x0012_a250;
const AI_SET_RACE_STATE: u32 = 0x0011_3b10;
const GAME_MODULE_REQUEST_STATE: u32 = 0x0023_1250;

const HUD_DRAW_PANEL_SEGMENT: u32 = 0x0021_ea00;

const WORLD_LIGHT_MAN_GET_INSTANCE_LIGHTING: u32 = 0x002f_5400;

const PATH_PLAT_SET_VOLUME: u32 = 0x002a_f6c0;

const EA_MUTEX_LOCK: u32 = 0x003e_5700;
const EA_MUTEX_UNLOCK: u32 = 0x003e_5760;
const EA_FILE_SET_REQUEST_PRIORITY: u32 = 0x003d_cfc0;

// --- Guest data and named offsets. -------------------------------------------------------------

/// `logf`: `_LIB_VERSION` and the libm doubles/string (`0x4a0000 - offset`).
const LOGF_HI: u32 = 0x004a_0000;
const LOG_VERSION: u32 = LOGF_HI - 0x6978;
const LOG_MINUS_HUGE: u32 = LOGF_HI - 0x6f50;
const LOG_HUGE_VAL: u32 = LOGF_HI - 0x6980;
const LOG_NAME: u32 = LOGF_HI - 0x6f58;
const LOG_IEEE: u64 = u64::MAX;
const LOG_SVID: u64 = 0;
const LOG_POSIX: u64 = 2;
const LOG_EXC_TYPE: u32 = 0x00;
const LOG_EXC_NAME: u32 = 0x04;
const LOG_EXC_ARG1: u32 = 0x08;
const LOG_EXC_ARG2: u32 = 0x10;
const LOG_EXC_RETVAL: u32 = 0x18;
const LOG_EXC_ERR: u32 = 0x20;
const LOG_DOMAIN: u32 = 1;
const LOG_SING: u32 = 2;
const LOG_EDOM: u32 = 0x21;
const LOG_ERANGE: u32 = 0x22;

/// `memcmp`'s loop back-edge heads (a due event is delivered there).
const MEMCMP_QUAD_LOOP: u32 = 0x0041_5fe0;
const MEMCMP_BYTE_LOOP: u32 = 0x0041_6030;

/// `EIntr`: the COP0 Status interrupt-enable bit.
const STATUS_EIE: u32 = 0x0001_0000;

/// `RaceStateRace_Update`: AI frame counter (`+0xc`), the world (`gp-0x848`) and game module
/// (`+0x84`), the finished AI state (6) and the end-of-race module state (5).
#[cfg(test)]
const RACE_STATE_FRAMES: u32 = 0x0c;
const RACE_WORLD_GP: u32 = 0x848;
const RACE_WORLD_GAME_MODULE: u32 = 0x84;
const RACE_AI_STATE_FINISHED: u64 = 6;
const RACE_MODULE_STATE_END_RACE: u32 = 5;

/// `HUD_DrawStretchedPanel`: HUD texture fields, the world (`gp-0x854`) -> draw state (`+0xe84`)
/// texture slot, and the panel constants (36.0 cap, 72.0 wide threshold, 0.5, 1.0, 2.0).
#[cfg(test)]
const HUD_TEXTURE_ID: u32 = Hud1P::GLOW;
#[cfg(test)]
const HUD_TEX_V0: u32 = Hud1P::GLOW + 0xc;
#[cfg(test)]
const HUD_TEX_U0: u32 = Hud1P::GLOW + 0x10;
#[cfg(test)]
const HUD_TEX_U1: u32 = Hud1P::GLOW + 0x14;
#[cfg(test)]
const HUD_TEX_V1: u32 = Hud1P::GLOW + 0x18;
const HUD_WORLD_GP: u32 = 0x854;
const HUD_WORLD_DRAW_STATE: u32 = 0xe84;
const HUD_DRAW_STATE_TEXTURE: u32 = 0x10;
const HUD_CAP: u32 = 0x4210_0000;
const HUD_WIDE: u32 = 0x4290_0000;
const HUD_HALF: u32 = 0x3f00_0000;
const HUD_TWO: u32 = 0x4000_0000;

/// `WorldLightMan_LightInstanceCB`: world (`gp-0x848`), game module (`+0x84`), light manager
/// (`+0x90`) and the instance flags word (`+0x8`).
const LIGHT_WORLD_GP: u32 = 0x848;
const LIGHT_GAME_MODULE: u32 = 0x84;
#[cfg(test)]
const LIGHT_MAN: u32 = 0x90;
const INSTANCE_FLAGS: u32 = 0x08;

/// `PATH_TrackSetVolume`: track volume (`+0x4`), status (`+0xe`), scale (`+0x34`), platform
/// voice (`+0x54`), and the streaming mode's refill priority/handle on a stream file.
#[cfg(test)]
const TRACK_VOLUME: u32 = 0x04;
#[cfg(test)]
const TRACK_STATUS: u32 = 0x0e;
#[cfg(test)]
const TRACK_SCALE: u32 = 0x34;
#[cfg(test)]
const TRACK_PLAT: u32 = 0x54;

/// `StreamFile_ConsumeBytes`: stream file fields.
const SF_MUTEX: u32 = 0x04;
const SF_MODE: u32 = 0x38;
const SF_PRIORITY: u32 = 0x40;
const SF_LOW_WATER: u32 = 0x44;
const SF_NEEDS_REFILL: u32 = 0x48;
const SF_BUFFERED: u32 = 0x4c;
const SF_HANDLE: u32 = 0x174;
const SF_MODE_STREAMING: u64 = 1;

// --- logf (0x40da10). --------------------------------------------------------------------------

/// `float logf(float x)` (0x40da10): the SVID/POSIX wrapper around `__ieee754_logf`. With
/// `_LIB_VERSION == _IEEE_` (-1) the kernel result is returned directly; otherwise a NaN passes
/// through, a positive value returns the kernel result, and zero/negative inputs fill the
/// `struct exception`, compute the SVID (`-HUGE`) or POSIX (`-HUGE_VAL`) result, classify
/// zero as `SING` / other as `DOMAIN`, ask `matherr` (unless `_POSIX_`), set `errno` and return
/// the exception's result as a float.
pub fn logf(c: &mut Cpu, x: FpuF32) -> R<FpuF32> {
    with_stack(c, 0x70, |c, frame| {
        c.f[12] = x.0;
        call_full(c, IEEE754_LOGF, [0; 8])?;
        let result = FpuF32(c.f[0]);
        c.f[0] = result.0;
        let version = c.lw(LOG_VERSION);
        if version == LOG_IEEE {
            return Ok(result);
        }
        c.f[12] = x.0;
        call_full(c, ISNANF, [0; 8])?;
        c.f[0] = result.0;
        if c.g[V0][0] != 0 {
            return Ok(result);
        }
        c.f[0] = 0;
        let positive = crate::abi::c_lt_s(c, FpuF32::ZERO, x);
        if positive {
            return Ok(result);
        }

        // Fill the exception record on the scratch frame.
        c.sw(frame.wrapping_add(LOG_EXC_ERR), 0);
        let name = LOG_NAME;
        c.f[12] = x.0;
        c.sw(frame.wrapping_add(LOG_EXC_NAME), name as u64);
        let doubled = call_full(c, EXTENDSFDF2, [0; 8])?;
        c.sd(frame.wrapping_add(LOG_EXC_ARG1), doubled);
        c.sd(frame.wrapping_add(LOG_EXC_ARG2), doubled);
        let retval = if version == LOG_SVID {
            c.ld(LOG_MINUS_HUGE)
        } else {
            let huge = c.ld(LOG_HUGE_VAL);
            call_full(c, SUBDF3, [0, huge, 0, 0, 0, 0, 0, 0])?
        };
        c.sd(frame.wrapping_add(LOG_EXC_RETVAL), retval);

        // Classify and set errno.
        c.f[0] = 0;
        let zero = x.eq_s(FpuF32::ZERO);
        crate::abi::set_fcc(c, zero);
        let mut errno_value: u32 = 0;
        let mut ask_matherr = false;
        let mut reent: Option<u32> = None;
        if zero {
            let v = c.lw(LOG_VERSION);
            c.sw(frame.wrapping_add(LOG_EXC_TYPE), LOG_SING as u64);
            if v != LOG_POSIX {
                ask_matherr = true;
            } else {
                call_full(c, GETREENT, [0; 8])?;
                reent = Some(c.g[V0][0] as u32);
                errno_value = LOG_ERANGE;
            }
        } else {
            let v = c.lw(LOG_VERSION);
            c.sw(frame.wrapping_add(LOG_EXC_TYPE), LOG_DOMAIN as u64);
            ask_matherr = v != LOG_POSIX;
            errno_value = LOG_EDOM;
        }
        let mut set_errno = !ask_matherr || errno_value == LOG_ERANGE;
        if ask_matherr {
            call_full(c, MATHERR, [sx(frame), 0, 0, 0, 0, 0, 0, 0])?;
            let handled = c.g[V0][0] != 0;
            set_errno = !handled;
        }
        if set_errno {
            let code = if errno_value == LOG_ERANGE {
                LOG_ERANGE
            } else {
                call_full(c, GETREENT, [0; 8])?;
                reent = Some(c.g[V0][0] as u32);
                LOG_EDOM
            };
            if let Some(p) = reent {
                c.sw(p, code as u64);
            }
        }
        // `matherr` (0x40f878) returns 0 without writing `EXC_ERR` or `EXC_RETVAL`; the old
        // body's readback of the zero `EXC_ERR` is a local zero, and `retval` is carried in
        // Rust (written to the exception record for `matherr`'s `a0` layout).
        let err: u32 = 0;
        if err != 0 {
            call_full(c, GETREENT, [0; 8])?;
            let p = c.g[V0][0] as u32;
            c.sw(p, err as u64);
        }
        call_full(c, TRUNCDFSF2, [retval, 0, 0, 0, 0, 0, 0, 0])?;
        Ok(FpuF32(c.f[0]))
    })
}

// --- EIntr (0x42c0c0). -------------------------------------------------------------------------

/// `int EIntr(void)` (0x42c0c0): read the COP0 Status `EIE` bit, enable interrupts and answer
/// whether the bit had been set.
pub fn e_intr(c: &mut Cpu) -> bool {
    let enabled = c.cop0[12] & STATUS_EIE != 0;
    c.ei();
    enabled
}

// --- memcmp (0x415fc8). ------------------------------------------------------------------------

/// `int memcmp(const void* a, const void* b, size_t n)` (0x415fc8): when `n >= 16` and both
/// pointers are 16-byte aligned, compare quadwords while they match; the remaining bytes (or
/// the first differing quadword's bytes) are compared byte by byte and the first differing
/// unsigned byte difference (`a - b`, sign-extended 32-bit) is returned, else 0.
pub fn memcmp(c: &mut Cpu, a: u32, b: u32, n: u64) -> u64 {
    let mut pa = a;
    let mut pb = b;
    let mut rem = n;
    if !(rem < 0x10 || (a | b) & 0xf != 0) {
        loop {
            let aq = c.bus.read128(pa);
            let bq = c.bus.read128(pb);
            let last = (rem < 0x20) as u64;
            pa = pa.wrapping_add(0x10);
            pb = pb.wrapping_add(0x10);
            if aq != bq {
                pa = pa.wrapping_sub(0x10);
                pb = pb.wrapping_sub(0x10);
                break;
            }
            rem = sx((rem as u32).wrapping_sub(0x10));
            if last != 0 {
                break;
            }
            if event_due(c) {
                deliver_event_here(c, MEMCMP_QUAD_LOOP);
            }
        }
    }
    rem = sx((rem as u32).wrapping_sub(1));
    if rem != u64::MAX {
        loop {
            let av = c.lbu(pa);
            let bv = c.lbu(pb);
            pa = pa.wrapping_add(1);
            if av != bv {
                return sx((av as u32).wrapping_sub(bv as u32));
            }
            rem = sx((rem as u32).wrapping_sub(1));
            if rem != u64::MAX {
                pb = pb.wrapping_add(1);
                if event_due(c) {
                    deliver_event_here(c, MEMCMP_BYTE_LOOP);
                }
                continue;
            }
            break;
        }
    }
    0
}

// --- RaceStateRace_Update (0x113db0). ----------------------------------------------------------

/// `void RaceStateRace_Update(void* state, AI* ai)` (0x113db0): count the state's frame
/// (`ai + 0xc`); when every player has finished (whole `v0 == 1`), set the AI's race state to
/// 6 and request the game module's end-of-race state (`world->module, 5, 0, 0`).
pub fn race_state_race_update(c: &mut Cpu, ai: u64) -> R<()> {
    let addr = ai as u32;
    let state = c.object::<Ai>(addr);
    state.event_timer_tick = state.event_timer_tick.wrapping_add(1);
    let finished = call_full(c, AI_ALL_PLAYERS_FINISHED, [ai, 0, 0, 0, 0, 0, 0, 0])?;
    if finished != 1 {
        return Ok(());
    }
    call_full(
        c,
        AI_SET_RACE_STATE,
        [ai, RACE_AI_STATE_FINISHED, 0, 0, 0, 0, 0, 0],
    )?;
    let gp = c.g[GP][0] as u32;
    let world = c.lw(gp.wrapping_sub(RACE_WORLD_GP)) as u32;
    let game_module = c.lw(world.wrapping_add(RACE_WORLD_GAME_MODULE)) as u32;
    gcall(
        c,
        GAME_MODULE_REQUEST_STATE,
        [game_module, RACE_MODULE_STATE_END_RACE, 0, 0],
    )?;
    Ok(())
}

// --- HUD_DrawStretchedPanel (0x21e7e0). --------------------------------------------------------

/// The HUD's `mGlow` texture element (`hud + 0x474`), read typed.
fn glow<T>(c: &mut Cpu, hud: u32, f: impl FnOnce(&TextureElement) -> T) -> T {
    read_texture_element(c, hud.wrapping_add(Hud1P::GLOW), f)
}

/// Call `HUD_DrawPanelSegment(hud, colour, pos)` with the six float arguments in `f12..f17`.
fn hud_segment(c: &mut Cpu, hud: u32, colour: u32, pos: u32, f: [FpuF32; 6]) -> R<()> {
    for (i, v) in f.into_iter().enumerate() {
        c.f[12 + i] = v.0;
    }
    gcall(c, HUD_DRAW_PANEL_SEGMENT, [hud, colour, pos])?;
    Ok(())
}

/// `void HUD_DrawStretchedPanel(HUD* self, const Color* colour, float pos[2], float size[2],
/// float t, float scale_x, float scale_y, float alpha_min, float alpha_max)` (0x21e7e0): scale
/// the panel about its centre (`pos` and `size` updated in place), with the colour's red scaled
/// by a triangle wave of `t` between `alpha_min` and `alpha_max`; widths above 72 are drawn as
/// three 36-wide/`width-72` segments, others as one segment.
#[allow(clippy::too_many_arguments)]
pub fn hud_draw_stretched_panel(
    c: &mut Cpu,
    hud: u32,
    colour: u32,
    pos: u32,
    size: u32,
    t: FpuF32,
    scale_x: FpuF32,
    scale_y: FpuF32,
    alpha_min: FpuF32,
    alpha_max: FpuF32,
) -> R<()> {
    with_stack(c, 0x80, |c, frame| -> R<()> {
        let one = FpuF32::ONE;
        let two = FpuF32(HUD_TWO);
        let half = FpuF32(HUD_HALF);
        let cap = FpuF32(HUD_CAP);
        let wide_limit = FpuF32(HUD_WIDE);

        let lo = Addr(colour).read_u64_unaligned(c);
        let hi = Addr(colour.wrapping_add(8)).read_u64_unaligned(c);
        c.sd(frame, lo);
        c.sd(frame.wrapping_add(8), hi);
        let red = FpuF32(lo as u32);

        let past_peak = crate::abi::c_lt_s(c, one, t);
        let range = alpha_max - alpha_min;
        let wave = if past_peak {
            range * (two - t)
        } else {
            range * t
        };
        let scaled_red = red * (alpha_min + wave);

        let width0 = Addr(size).read_fpu(c);
        let height0 = Addr(size.wrapping_add(4)).read_fpu(c);
        let x0 = Addr(pos).read_fpu(c);
        let y0 = Addr(pos.wrapping_add(4)).read_fpu(c);
        let grow_h = height0 * (scale_y - one);
        let grow_w = width0 * (scale_x - one);
        c.sw(frame, u64::from(scaled_red.0));
        let half_h = grow_h * half;
        let half_w = grow_w * half;
        let y = y0 - half_h;
        let x = x0 - half_w;
        Addr(pos.wrapping_add(4)).write_fpu(c, y);
        Addr(pos).write_fpu(c, x);

        let w1 = Addr(size).read_fpu(c);
        let h1 = Addr(size.wrapping_add(4)).read_fpu(c);
        let width = w1 + grow_w;
        let height = h1 + grow_h;
        Addr(size).write_fpu(c, width);
        Addr(size.wrapping_add(4)).write_fpu(c, height);

        let gp = c.g[GP][0] as u32;
        let world = c.lw(gp.wrapping_sub(HUD_WORLD_GP)) as u32;
        let texture = glow(c, hud, |e| e.source_shape as u32);
        let draw_state = c.lw(world.wrapping_add(HUD_WORLD_DRAW_STATE)) as u32;
        c.sh(
            draw_state.wrapping_add(HUD_DRAW_STATE_TEXTURE),
            texture as u64,
        );

        let width = Addr(size).read_fpu(c);
        let wide = crate::abi::c_lt_s(c, wide_limit, width);
        if wide {
            let u0 = glow(c, hud, |e| FpuF32::from_f32(e.left));
            let u1 = glow(c, hud, |e| FpuF32::from_f32(e.right));
            let height = Addr(size.wrapping_add(4)).read_fpu(c);
            let v0 = glow(c, hud, |e| FpuF32::from_f32(e.top));
            let v1 = glow(c, hud, |e| FpuF32::from_f32(e.bottom));
            let mid = (u0 + u1) * half;
            hud_segment(c, hud, frame, pos, [cap, height, u0, v0, mid, v1])?;

            let px = Addr(pos).read_fpu(c) + cap;
            Addr(pos).write_fpu(c, px);
            let width = Addr(size).read_fpu(c);
            let height = Addr(size.wrapping_add(4)).read_fpu(c);
            let middle = width - wide_limit;
            let v0 = glow(c, hud, |e| FpuF32::from_f32(e.top));
            let v1 = glow(c, hud, |e| FpuF32::from_f32(e.bottom));
            hud_segment(c, hud, frame, pos, [middle, height, mid, v0, mid, v1])?;

            let width = Addr(size).read_fpu(c);
            let px = Addr(pos).read_fpu(c);
            let middle = width - wide_limit;
            let x = px + middle;
            Addr(pos).write_fpu(c, x);
            let height = Addr(size.wrapping_add(4)).read_fpu(c);
            let v0 = glow(c, hud, |e| FpuF32::from_f32(e.top));
            let u1 = glow(c, hud, |e| FpuF32::from_f32(e.right));
            let v1 = glow(c, hud, |e| FpuF32::from_f32(e.bottom));
            hud_segment(c, hud, frame, pos, [cap, height, mid, v0, u1, v1])?;
        } else {
            let height = Addr(size.wrapping_add(4)).read_fpu(c);
            let u0 = glow(c, hud, |e| FpuF32::from_f32(e.left));
            let v0 = glow(c, hud, |e| FpuF32::from_f32(e.top));
            let u1 = glow(c, hud, |e| FpuF32::from_f32(e.right));
            let v1 = glow(c, hud, |e| FpuF32::from_f32(e.bottom));
            hud_segment(c, hud, frame, pos, [width, height, u0, v0, u1, v1])?;
        }
        Ok(())
    })
}

// --- HUD_DrawMeterBar (0x21d1a0). --------------------------------------------------------------

/// `HUDState` field: the sprite table, 12 bytes (top cap, segment, bottom cap pointers) per style.
const MB_HUD_SPRITES: u32 = 0x4fc;
/// `gp - 0x854`: the renderer; its render-state record pointer and vtable pointer.
const MB_GP_RENDERER: u32 = 0x854;
const MB_RENDERER_STATE: u32 = 0xe84;
const MB_RENDERER_VPTR: u32 = 0x10d8;
/// Renderer vtable slot 71 (`+0x238`): `DrawPrims(count, vertices, 0)`.
const MB_SLOT_DRAW_PRIMS: u32 = 71;
/// Render-state record: the flag word (blend bits 5..9) and the texture id (a short).
const MB_STATE_FLAGS: u32 = 0x08;
const MB_STATE_TEXTURE: u32 = 0x10;
/// `tHUDDef` record (0x24 bytes): alignment bytes and the blend byte.
const MB_ELEM_SIZE: u32 = 0x24;
const MB_ELEM_HALIGN: u32 = 0x20;
const MB_ELEM_VALIGN: u32 = 0x21;
const MB_ELEM_BLEND: u32 = 0x22;
/// `sGaugeBar`: the segment scale and the number of middle segments.
const MB_BAR_COUNT: u32 = 4;
/// `sHudVertex` (0x30 bytes): `u, v, q`, the colour words (R, G, B, A), `x, y, 0, 1`.
const MB_VERTEX: u32 = 0x30;
const MB_V_U: u32 = 0x00;
const MB_V_V: u32 = 0x04;
const MB_V_Q: u32 = 0x08;
const MB_V_COLOUR: u32 = 0x10;
const MB_V_X: u32 = 0x20;
const MB_V_Y: u32 = 0x24;
const MB_V_ZERO: u32 = 0x28;
const MB_V_ONE: u32 = 0x2c;
/// Bottom cap and segment height (23.0), top cap height (31.0), the colour scale (128.0).
const MB_SEGMENT_H: u32 = 0x41b8_0000;
const MB_TOP_CAP_H: u32 = 0x41f8_0000;
const MB_COLOUR_SCALE: u32 = 0x4300_0000;

/// The arguments of `HUD_DrawMeterBar` (the register-level order: `a0..a3`, `t0..t2`, `f12..f14`;
/// the rect pointer `t3` is the caller's: see [`hud_draw_meter_bar`] and
/// [`hud_draw_meter_bar_value`]).
#[derive(Clone, Copy)]
pub struct MeterBar {
    /// `a0`: the `HUDState` (the sprite table lives in it; it is also the alignment's screen).
    pub hud: u32,
    /// `a1`: the layout element table (`tHUDDef` records).
    pub elems: u32,
    /// `a2`: the signed element index.
    pub elem: i8,
    /// `a3`: the sprite style (0..3).
    pub style: u32,
    /// `t0`: the `sGaugeBar` (`float scale; int count`).
    pub seg: u32,
    /// `t1`: the colour (`A, R, G, B` floats, 0..1).
    pub colour: u32,
    /// `t2`: the alignment flags (the whole register: `HUD_AlignElemPos`'s mirror/reflect word).
    pub flags: u64,
    /// `f12`: the fill fraction; exactly 1.0 draws the whole stack.
    pub fill: FpuF32,
    /// `f13`: extra x scale.
    pub scale_x: FpuF32,
    /// `f14`: extra y scale.
    pub scale_y: FpuF32,
}

/// The sprite's fields as the quads use them.
struct MbSprite {
    id: u32,
    v0: FpuF32,
    u0: FpuF32,
    u1: FpuF32,
    v1: FpuF32,
}

/// `HUDState.mpAdrenalinElem[style][k]` (`hud + 0x4fc + 12 * style + 4 * k`): typed for the five
/// styles the table holds, else the guest word.
fn mb_sprite_ptr(c: &mut Cpu, hud: u32, style: u32, k: usize) -> u32 {
    if style < 5 {
        read_hud(c, hud, |h| h.adrenalin_elem[style as usize][k])
    } else {
        let at = hud
            .wrapping_add(style.wrapping_mul(12))
            .wrapping_add(MB_HUD_SPRITES)
            .wrapping_add(4 * k as u32);
        c.lw(at) as u32
    }
}

/// The HUD a `BarConfig` pointer lives in and which config it is (`boost_bar_config[0..2]`,
/// then the 1P and 2P wipeout meters); `None` for a bar anywhere else (its words are guest bytes).
fn mb_bar_home(c: &mut Cpu, seg: u32) -> Option<(u32, usize)> {
    [0x53c_u32, 0x544, 0x54c, 0x554]
        .into_iter()
        .enumerate()
        .find_map(|(i, off)| {
            let hud = seg.wrapping_sub(off);
            c.live_object::<Hud1P>(hud).map(|_| (hud, i))
        })
}

/// `sGaugeBar.scale` (`float` at `+0`).
fn mb_bar_scale(c: &mut Cpu, seg: u32) -> FpuF32 {
    match mb_bar_home(c, seg) {
        Some((hud, i)) => read_hud(c, hud, |h| {
            let b = match i {
                0 => h.boost_bar_config[0],
                1 => h.boost_bar_config[1],
                2 => h.wipeout_meter_config_1p,
                _ => h.wipeout_meter_config_2p,
            };
            FpuF32::from_f32(b.part_scale)
        }),
        None => Addr(seg).read_fpu(c),
    }
}

/// `sGaugeBar.count` (`int` at `+4`).
fn mb_bar_count(c: &mut Cpu, seg: u32) -> i32 {
    match mb_bar_home(c, seg) {
        Some((hud, i)) => read_hud(c, hud, |h| match i {
            0 => h.boost_bar_config[0].num_mid_segments,
            1 => h.boost_bar_config[1].num_mid_segments,
            2 => h.wipeout_meter_config_1p.num_mid_segments,
            _ => h.wipeout_meter_config_2p.num_mid_segments,
        }),
        None => c.lw(seg.wrapping_add(MB_BAR_COUNT)) as i32,
    }
}

fn mb_sprite(c: &mut Cpu, sprite: u32) -> MbSprite {
    read_texture_element(c, sprite, |e| MbSprite {
        id: e.source_shape as u32,
        v0: FpuF32::from_f32(e.top),
        u0: FpuF32::from_f32(e.left),
        u1: FpuF32::from_f32(e.right),
        v1: FpuF32::from_f32(e.bottom),
    })
}

/// The renderer (`*(gp - 0x854)`).
fn mb_renderer(c: &mut Cpu) -> u32 {
    let gp = c.g[GP][0] as u32;
    c.lw(gp.wrapping_sub(MB_GP_RENDERER)) as u32
}

/// Make the sprite's texture current: the id goes to the render state's texture short.
fn mb_bind(c: &mut Cpu, sprite: &MbSprite) {
    let renderer = mb_renderer(c);
    let state = c.lw(renderer.wrapping_add(MB_RENDERER_STATE)) as u32;
    c.sh(state.wrapping_add(MB_STATE_TEXTURE), sprite.id as u64);
}

fn mb_vertex_f(c: &mut Cpu, quad: u32, i: u32, field: u32, v: FpuF32) {
    Addr(quad.wrapping_add(MB_VERTEX * i).wrapping_add(field)).write_fpu(c, v);
}

/// The four texture coordinates of the quad, the top edge at `v_top`.
fn mb_put_uvs(c: &mut Cpu, quad: u32, sprite: &MbSprite, v_top: FpuF32) {
    for (i, u, v) in [
        (0, sprite.u0, v_top),
        (1, sprite.u1, v_top),
        (2, sprite.u0, sprite.v1),
        (3, sprite.u1, sprite.v1),
    ] {
        mb_vertex_f(c, quad, i, MB_V_U, u);
        mb_vertex_f(c, quad, i, MB_V_V, v);
    }
}

/// The four screen corners of the quad.
fn mb_put_xy(c: &mut Cpu, quad: u32, x0: FpuF32, x1: FpuF32, top: FpuF32, bottom: FpuF32) {
    for (i, x, y) in [(0, x0, top), (1, x1, top), (2, x0, bottom), (3, x1, bottom)] {
        mb_vertex_f(c, quad, i, MB_V_X, x);
        mb_vertex_f(c, quad, i, MB_V_Y, y);
    }
}

/// `renderer->DrawPrims(4, quad, 0)` (the quad is only read).
fn mb_draw_quad(c: &mut Cpu, quad: u32) -> R<()> {
    let renderer = mb_renderer(c);
    gvcall(
        c,
        renderer,
        MB_RENDERER_VPTR,
        MB_SLOT_DRAW_PRIMS,
        &[4, quad, 0],
    )?;
    Ok(())
}

/// A partial bar's cap whose top `top` may reach above the fill line: the top edge moves down
/// to the fill line and the sprite's top `v` moves in proportion. Answers `(top, v_top, clipped)`.
fn mb_clip_cap(
    sprite: &MbSprite,
    top: FpuF32,
    fill_line: FpuF32,
    piece: FpuF32,
) -> (FpuF32, FpuF32, bool) {
    if top.le(fill_line) {
        let cut = fill_line - top;
        let dv = ((sprite.v1 - sprite.v0) * cut).div(piece);
        (fill_line, sprite.v0 + dv, true)
    } else {
        (top, sprite.v0, false)
    }
}

/// `HUD_DrawMeterBar` (0x21d1a0) with the rectangle it reports given to `rect` as
/// `(offset, value)` pairs in the order the register-level body stores them to its out-pointer
/// (`x, y, w, h` at `+0, +4, +8, +12`): the full bar's element rectangle, or the partial bar's
/// filled part. `rect` is called once, at the point the original stores it (after the vertex
/// set-up, before the first quad).
///
/// Draws a vertical meter at a HUD layout element: the element's position, size and scale (`y`
/// scale also times the gauge's segment scale) are aligned on the screen, the colour (times 128,
/// as ints) goes into the four vertices and the element's blend byte into the render state. A
/// full bar (`fill == 1.0`) is the bottom cap (sprite 2, 23 high), `count` segments (sprite 1,
/// 23 each) and the top cap (sprite 0, 31), bottom to top; a partial bar fills up to
/// `y + h * (1 - fill)`: the piece that crosses the fill line is cut there and the drawing stops.
/// Each quad is one `DrawPrims` call; the quad is a one-call-at-a-time bridge buffer filled here
/// and only read by the renderer.
///
/// The element getters and `HUD_AlignElemPos` are the owned cores (`hud_elements::*_value`): no
/// scratch vectors. Not reproduced on purpose: cycle charges, the no-op `a2` countdown, event
/// delivery at the loop back edges, register residue.
pub fn hud_draw_meter_bar_with(
    c: &mut Cpu,
    bar: &MeterBar,
    rect: &mut dyn FnMut(&mut Cpu, [(u32, FpuF32); 4]),
) -> R<()> {
    let elem = bar
        .elems
        .wrapping_add((bar.elem as i32 as u32).wrapping_mul(MB_ELEM_SIZE));

    // The element's position, size and scale; scaled by (sx, sy) and the segment scale.
    let position = elem_position_value(c, elem);
    let size = elem_size_value(c, elem, 0);
    let scale = elem_scale_value(c, elem);
    let scale_x = scale[0] * bar.scale_x;
    let scale_y = scale[1] * bar.scale_y;
    let seg_scale = mb_bar_scale(c, bar.seg);
    let width = size[0] * scale_x;
    let height = size[1] * scale_y;
    let piece_scale = scale_y * seg_scale;

    // Where it starts on the screen (unit scale).
    let h_align = c.lb(elem.wrapping_add(MB_ELEM_HALIGN));
    let v_align = c.lb(elem.wrapping_add(MB_ELEM_VALIGN));
    let [x, mut y] = align_elem_position_value(
        c,
        position,
        [width, height],
        [FpuF32::ONE, FpuF32::ONE],
        sx(bar.hud),
        bar.flags,
        h_align,
        v_align,
    )?;

    // The element's blend byte into bits 5..9 of the render state.
    let renderer = mb_renderer(c);
    let blend = c.lb(elem.wrapping_add(MB_ELEM_BLEND)) as u32;
    let state = c.lw(renderer.wrapping_add(MB_RENDERER_STATE)) as u32;
    let flags_at = state.wrapping_add(MB_STATE_FLAGS);
    let flags = (c.lw(flags_at) as u32 & 0xffff_fc1f) | ((blend << 5) & 0x3e0);
    c.sw(flags_at, flags as u64);

    with_stack(c, 4 * MB_VERTEX, |c, quad| -> R<()> {
        // The colour as ints (times 128) and the constant fields of the four vertices.
        let k = FpuF32(MB_COLOUR_SCALE);
        let alpha = (Addr(bar.colour).read_fpu(c) * k).to_i32() as u32;
        let red = (Addr(bar.colour.wrapping_add(4)).read_fpu(c) * k).to_i32() as u32;
        let green = (Addr(bar.colour.wrapping_add(8)).read_fpu(c) * k).to_i32() as u32;
        let blue = (Addr(bar.colour.wrapping_add(12)).read_fpu(c) * k).to_i32() as u32;
        for i in 0..4 {
            let v = quad.wrapping_add(MB_VERTEX * i);
            c.sw(v.wrapping_add(MB_V_COLOUR), red as u64);
            c.sw(v.wrapping_add(MB_V_COLOUR + 4), green as u64);
            c.sw(v.wrapping_add(MB_V_COLOUR + 8), blue as u64);
            c.sw(v.wrapping_add(MB_V_COLOUR + 12), alpha as u64);
            mb_vertex_f(c, quad, i, MB_V_Q, FpuF32::ONE);
            c.sw(v.wrapping_add(MB_V_ZERO), 0);
            mb_vertex_f(c, quad, i, MB_V_ONE, FpuF32::ONE);
        }

        let segment_h = FpuF32(MB_SEGMENT_H);
        let top_cap_h = FpuF32(MB_TOP_CAP_H);
        if bar.fill.eq_s(FpuF32::ONE) {
            // ---- Full bar, drawn from the element's bottom up.
            rect(c, [(0, x), (12, height), (4, y), (8, width)]);

            // Bottom cap (sprite 2).
            let sprite = mb_sprite_ptr(c, bar.hud, bar.style, 2);
            let sprite = mb_sprite(c, sprite);
            y = y + height;
            mb_bind(c, &sprite);
            let piece = piece_scale * segment_h;
            let top = y - piece;
            mb_put_uvs(c, quad, &sprite, sprite.v0);
            mb_put_xy(c, quad, x, x + width, top, y);
            mb_draw_quad(c, quad)?;

            // Segments (sprite 1), `count` of them, each `piece` high.
            y = y - piece;
            let sprite = mb_sprite_ptr(c, bar.hud, bar.style, 1);
            let sprite = mb_sprite(c, sprite);
            mb_bind(c, &sprite);
            mb_put_uvs(c, quad, &sprite, sprite.v0);
            let mut drawn = 0i32;
            if mb_bar_count(c, bar.seg) > 0 {
                loop {
                    let top = y - piece;
                    mb_put_xy(c, quad, x, x + width, top, y);
                    drawn = drawn.wrapping_add(1);
                    mb_draw_quad(c, quad)?;
                    y = y - piece;
                    if drawn >= mb_bar_count(c, bar.seg) {
                        break;
                    }
                }
            }

            // Top cap (sprite 0), 31 high.
            let sprite = mb_sprite_ptr(c, bar.hud, bar.style, 0);
            let sprite = mb_sprite(c, sprite);
            mb_bind(c, &sprite);
            let top = y - piece_scale * top_cap_h;
            mb_put_uvs(c, quad, &sprite, sprite.v0);
            mb_put_xy(c, quad, x, x + width, top, y);
            mb_draw_quad(c, quad)
        } else {
            // ---- Partial bar, up to the fill line y + h * (1 - fill).
            let empty = height * (FpuF32::ONE - bar.fill);
            let mut bottom = y + height;
            let fill_line = y + empty;
            rect(
                c,
                [(0, x), (12, bottom - fill_line), (8, width), (4, fill_line)],
            );

            // Bottom cap (sprite 2), clipped at the fill line.
            let sprite = mb_sprite_ptr(c, bar.hud, bar.style, 2);
            let sprite = mb_sprite(c, sprite);
            let piece = piece_scale * segment_h;
            let (top, v_top, clipped) = mb_clip_cap(&sprite, bottom - piece, fill_line, piece);
            mb_bind(c, &sprite);
            mb_put_uvs(c, quad, &sprite, v_top);
            mb_put_xy(c, quad, x, x + width, top, bottom);
            mb_draw_quad(c, quad)?;
            bottom = top;
            if clipped {
                return Ok(());
            }

            // Segments (sprite 1) until one crosses the fill line.
            let sprite = mb_sprite_ptr(c, bar.hud, bar.style, 1);
            let sprite = mb_sprite(c, sprite);
            mb_bind(c, &sprite);
            mb_put_uvs(c, quad, &sprite, sprite.v0);
            let mut crossed = false;
            if mb_bar_count(c, bar.seg) > 0 {
                let mut drawn = 0i32;
                let mut top = bottom - piece;
                loop {
                    let clipped = top.le(fill_line);
                    if clipped {
                        let cut = fill_line - top;
                        top = fill_line;
                        let dv = ((sprite.v1 - sprite.v0) * cut).div(piece);
                        let v_top = sprite.v0 + dv;
                        mb_vertex_f(c, quad, 1, MB_V_V, v_top);
                        mb_vertex_f(c, quad, 0, MB_V_V, v_top);
                    }
                    mb_put_xy(c, quad, x, x + width, top, bottom);
                    mb_draw_quad(c, quad)?;
                    bottom = top;
                    if clipped {
                        crossed = true;
                        break;
                    }
                    drawn = drawn.wrapping_add(1);
                    if drawn < mb_bar_count(c, bar.seg) {
                        top = bottom - piece;
                    } else {
                        break;
                    }
                }
            }
            if crossed {
                return Ok(());
            }

            // Top cap (sprite 0), clipped at the fill line.
            let sprite = mb_sprite_ptr(c, bar.hud, bar.style, 0);
            let sprite = mb_sprite(c, sprite);
            let piece = piece_scale * top_cap_h;
            let (top, v_top, _) = mb_clip_cap(&sprite, bottom - piece, fill_line, piece);
            mb_bind(c, &sprite);
            mb_put_uvs(c, quad, &sprite, v_top);
            mb_put_xy(c, quad, x, x + width, top, bottom);
            mb_draw_quad(c, quad)
        }
    })
}

/// `HUD_DrawMeterBar` with the rectangle it reports answered as a value: `[x, y, w, h]` of the
/// element (full bar) or of the filled part (partial bar). Callers that read the old out-rect
/// back call this instead of lending a stack buffer.
pub fn hud_draw_meter_bar_value(c: &mut Cpu, bar: &MeterBar) -> R<[FpuF32; 4]> {
    let mut out = [FpuF32::ZERO; 4];
    hud_draw_meter_bar_with(c, bar, &mut |_, pairs| {
        for (offset, v) in pairs {
            out[(offset / 4) as usize] = v;
        }
    })?;
    Ok(out)
}

/// `void HUD_DrawMeterBar(HUDState*, tHUDDef*, s8, int, const sGaugeBar*, const float* colour,
/// int flags, float* rect_out, float fill, float sx, float sy)` (0x21d1a0): the register-level
/// entry's typed form. The rectangle goes to `rect_out` when it is not null, as [`hud_draw_meter_bar_with`]
/// gives it, in the same order.
pub fn hud_draw_meter_bar(c: &mut Cpu, bar: &MeterBar, rect_out: u32) -> R<()> {
    hud_draw_meter_bar_with(c, bar, &mut |c, pairs| {
        if rect_out != 0 {
            for (offset, v) in pairs {
                Addr(rect_out.wrapping_add(offset)).write_fpu(c, v);
            }
        }
    })
}

// --- WorldLightMan_LightInstanceCB (0x2f5148). -------------------------------------------------

/// `void WorldLightMan_LightInstanceCB(Instance* inst)` (0x2f5148): the world's per-instance
/// lighting callback; looks up the light manager in `world->game_module->light_man`, forcing a
/// re-light check when bit 12 of the instance's flags (`+8`) is set.
pub fn world_light_man_light_instance_cb(c: &mut Cpu, inst: u64) -> R<()> {
    let gp = c.g[GP][0] as u32;
    let world = c.lw(gp.wrapping_sub(LIGHT_WORLD_GP)) as u32;
    let game = c.lw(world.wrapping_add(LIGHT_GAME_MODULE)) as u32;
    let light_man = c.read_object::<GameModule, _>(game, |g| g.world_light_man);
    let flags = c.lw((inst as u32).wrapping_add(INSTANCE_FLAGS)) as u32;
    let force = ((flags as i32) >> 12) as u32 & 1;
    call_full(
        c,
        WORLD_LIGHT_MAN_GET_INSTANCE_LIGHTING,
        [sx(light_man), inst, sx(force), 0, 0, 0, 0, 0],
    )?;
    Ok(())
}

// --- PATH_TrackSetVolume (0x3d62c8). -----------------------------------------------------------

/// `void PATH_TrackSetVolume(PathTrack* track, int volume)` (0x3d62c8): store the volume as a
/// signed byte; while the track is playing (negative status byte at `+0xe`), apply
/// `scale * volume / 100` to its platform voice and answer the callee's whole `v0`, otherwise
/// answer the sign-extended status byte.
pub fn path_track_set_volume(c: &mut Cpu, track: u32, volume: u32) -> R<u64> {
    let signed_volume = ((volume << 24) as i32 >> 24) as u32;
    let (status, scale, plat) = with_track(c, track, |t| {
        t.volume = signed_volume as u8;
        (t.level[2] as i8, t.scale as i32 as u32, t.handle)
    });
    if status >= 0 {
        return Ok(status as i64 as u64);
    }
    let product = crate::abi::mult(c, scale, signed_volume);
    let (q, _) = crate::abi::div(c, product, 100);
    gcall(c, PATH_PLAT_SET_VOLUME, [plat, q])?;
    Ok(c.g[V0][0])
}

// --- StreamFile_ConsumeBytes (0x3dfc48). -------------------------------------------------------

/// `void StreamFile_ConsumeBytes(StreamFile* st, int n)` (0x3dfc48): take `n` bytes off the
/// buffered count under the stream's mutex; when the count crosses the low-water mark, flag a
/// refill and, for streaming mode (`mode == 1`), reprioritise the file handle. Answers the old
/// body's whole `v0`: the low-water word on the early return, 1 otherwise, or the priority
/// call's `v0`.
pub fn stream_file_consume_bytes(c: &mut Cpu, st: u32, n: u32) -> R<u64> {
    let mutex = st.wrapping_add(SF_MUTEX);
    gcall(c, EA_MUTEX_LOCK, [mutex])?;
    let old_word = c.lw(st.wrapping_add(SF_BUFFERED)) as u32;
    let old = old_word as i32;
    let new_word = old_word.wrapping_sub(n);
    c.sw(st.wrapping_add(SF_BUFFERED), new_word as u64);
    gcall(c, EA_MUTEX_UNLOCK, [mutex])?;
    let low_word = c.lw(st.wrapping_add(SF_LOW_WATER)) as u32;
    let low = low_word as i32;
    if old < low {
        return Ok(sx(low_word));
    }
    let new = new_word as i32;
    let crossed = new < low;
    if crossed {
        let mode = c.lw(st.wrapping_add(SF_MODE));
        c.sw(st.wrapping_add(SF_NEEDS_REFILL), 1);
        if mode == SF_MODE_STREAMING {
            let priority = c.lw(st.wrapping_add(SF_PRIORITY)) as u32;
            let handle = c.lw(st.wrapping_add(SF_HANDLE)) as u32;
            gcall(c, EA_FILE_SET_REQUEST_PRIORITY, [handle, priority])?;
            return Ok(c.g[V0][0]);
        }
    }
    Ok(1)
}

// --- ComputerActorRider_CruiseApproachJump (0x001009e0). -------------------------------------

/// `ComputerActorRider_CruiseFollowPath(self, pad)`, `ComputerActorRider_PlanAirTricks(self, f1,
/// f0, f2, f3)` and `ComputerActorRider_CrouchAndBoost(self, pad)`.
const CAJ_CRUISE_FOLLOW_PATH: u32 = 0x0010_0680;
const CAJ_PLAN_AIR_TRICKS: u32 = 0x0010_bfa8;
const CAJ_CROUCH_AND_BOOST: u32 = 0x0010_c140;
/// The AI actor: its rider (+0x18, the ground motion's `_vb$6cRider` word, through `vbase`), the
/// cruise speed word (`desired_speed`, which `FindJumpMarker` fills), the think state
/// (`cruise_logic_id`) and the think handler (+0xf44, an 8-byte member pointer, raw: no declared
/// field).
const CAJ_AI_RIDER: u32 = 0x18;
const CAJ_THINK_FN: u32 = 0xf44;
/// The think-handler table; entry 1 (cruise) at +8.
const CAJ_THINK_TABLE: u32 = 0x0043_cf20;
/// `gp - 0x7fc4`: the height limit (10000.0); `gp - 0x7fc0`: the speed band (138.8889).
const CAJ_HEIGHT_LIMIT_GP: u32 = 0x7fc4;
const CAJ_SPEED_BAND_GP: u32 = 0x7fc0;

fn caj_rd(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn caj_wr(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

fn caj_rdf(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(caj_rd(c, a))
}

/// The length of the velocity the way the old body builds it on VU0: `vmul`, then the lane
/// sum through `vadda`/`vmadda`/`vmadd` with `vf6.x = 1`, then `sqrt` (Q).
fn caj_length(v: [VuF32; 4]) -> FpuF32 {
    let p = [v[0] * v[0], v[1] * v[1], v[2] * v[2], v[3] * v[3]];
    let acc = p[0] + p[1];
    let acc = VuF32::madd(acc, VuF32::ONE, p[2]);
    let sum = VuF32::madd(acc, VuF32::ONE, p[3]);
    FpuF32(VuF32::sqrt(sum).0)
}

/// An unaligned eight-byte copy (the old body's `ldl`/`ldr` pair into an `sdl`/`sdr` pair).
fn caj_copy8(c: &mut Cpu, dst: u32, src: u32) {
    let mut bytes = [0u8; 8];
    for (i, b) in bytes.iter_mut().enumerate() {
        *b = c.bus.read8(src.wrapping_add(i as u32));
    }
    for (i, b) in bytes.into_iter().enumerate() {
        c.bus.write8(dst.wrapping_add(i as u32), b);
    }
}

/// `void ComputerActorRider_CruiseApproachJump(ComputerActorRider* self, Pad* pad)` (0x1009e0):
/// approaching a jump marker while cruising. No marker ahead: back to the cruise think state
/// (handler = table[1], state 1) and follow the path. Otherwise steer to the target (stick x, 6
/// bits at bit 20 of pad word 0), and if the marker is below, the rider is not too high and the
/// steer is small, plan the air tricks and press both trick buttons (bits 14-15); else crouch and
/// boost when slower than the marker speed by more than the band, or set the pad's slow-down
/// bits (0x1f) when faster by more.
///
/// Not reproduced on purpose: the VU0 registers the old macro code left behind, `v0` of the
/// last call (the handler is `void`). The `|steer| >= 1` case cannot happen with the real
/// `ComputeSteer` (it clamps to 0.98), the branch is kept.
pub fn computer_actor_rider_cruise_approach_jump(c: &mut Cpu, me: u32, pad: u32) -> R<()> {
    let Some(marker) = ssx3_game_ai::computer_4::computer_actor_rider_find_jump_marker_value(
        c,
        me,
        me.wrapping_add(OWN_FIELDS),
    )?
    else {
        // Back to cruising.
        caj_copy8(
            c,
            me.wrapping_add(CAJ_THINK_FN),
            CAJ_THINK_TABLE.wrapping_add(8),
        );
        with_computer_fields(c, me.wrapping_add(OWN_FIELDS), |f| f.cruise_logic_id = 1);
        gcall(c, CAJ_CRUISE_FOLLOW_PATH, [me, pad])?;
        return Ok(());
    };

    let gp = c.g[GP][0] as u32;
    let (target, _) = ssx3_game_ai::computer_think::steer_target_value(c, me, gp);
    let steer = ssx3_game_ai::computer::computer_actor_rider_compute_steer_value(c, me, target)?;
    // Stick x = (int)(steer * 31), 6 bits at bit 20 of pad word 0.
    let word = caj_rd(c, pad);
    let bits = (steer * FpuF32(0x41f8_0000)).to_i32() as u32 & 0x3f;
    caj_wr(c, pad, word & 0xfc0f_ffff | bits << 20);

    let rider = vbase(c, me.wrapping_add(CAJ_AI_RIDER));
    let len = caj_length(lanes(read_rider(c, rider, |r| r.velocity)));
    // Marker below, rider low enough and a small steer: air tricks.
    let mut tricks = false;
    if marker.below != 0 {
        let height = FpuF32::from_f32(read_rider(c, rider, |r| r.path_dist_xy));
        let limit = caj_rdf(c, gp.wrapping_sub(CAJ_HEIGHT_LIMIT_GP));
        tricks = height.lt(limit) && steer.abs().lt(FpuF32::ONE);
    }
    if tricks {
        // `PlanAirTricks(self, o5, o6, o4, o3)`: the flag bits 1, 0, 2, 3.
        let [f3, f2, f1, f0] = marker.flags;
        gcall(c, CAJ_PLAN_AIR_TRICKS, [me, f1, f0, f2, f3])?;
        let word = caj_rd(c, pad);
        caj_wr(c, pad, word | 0xc000);
        return Ok(());
    }
    let speed = FpuF32::from_f32(read_computer_fields(c, me.wrapping_add(OWN_FIELDS), |f| {
        f.desired_speed
    }));
    let band = caj_rdf(c, gp.wrapping_sub(CAJ_SPEED_BAND_GP));
    if len.lt(speed - band) {
        gcall(c, CAJ_CROUCH_AND_BOOST, [me, pad])?;
    } else if (speed + band).lt(len) {
        let word = caj_rd(c, pad.wrapping_add(4));
        caj_wr(c, pad.wrapping_add(4), word & 0xffff_ffc0 | 0x1f);
    }
    Ok(())
}

// --- Rider_ProbeRail (0x001086b8). -----------------------------------------------------------

/// `gp - 0x7e3c`: 0.001, the "parallel" limit.
const PR_PARALLEL_GP: u32 = 0x7e3c;
/// `OverlapList_FindNearestRail`'s search radius.
const PR_RADIUS: u32 = 0x4396_0000;

type Pq = [VuF32; 4];

fn pr_rdq(c: &mut Cpu, a: u32) -> Pq {
    let q = c.bus.read128(a);
    [
        VuF32(q as u32),
        VuF32((q >> 32) as u32),
        VuF32((q >> 64) as u32),
        VuF32((q >> 96) as u32),
    ]
}

fn pr_wrq(c: &mut Cpu, a: u32, v: Pq) {
    let q =
        (v[0].0 as u128) | (v[1].0 as u128) << 32 | (v[2].0 as u128) << 64 | (v[3].0 as u128) << 96;
    c.bus.write128(a, q);
}

fn pr_add(a: Pq, b: Pq) -> Pq {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2], a[3] + b[3]]
}

fn pr_sub(a: Pq, b: Pq) -> Pq {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2], a[3] - b[3]]
}

fn pr_scale(a: Pq, s: VuF32) -> Pq {
    [a[0] * s, a[1] * s, a[2] * s, a[3] * s]
}

/// The VU0 dot idiom of the old body (all four lanes: `vmul`, `adda` x+y, `madda` z, `madd` w
/// with a `vf6.x` of 1), the sum in lane x.
fn pr_dot(a: Pq, b: Pq) -> VuF32 {
    let p = [a[0] * b[0], a[1] * b[1], a[2] * b[2], a[3] * b[3]];
    let acc = p[0] + p[1];
    let acc = VuF32::madd(acc, VuF32::ONE, p[2]);
    VuF32::madd(acc, VuF32::ONE, p[3])
}

fn pr_fpu(v: VuF32) -> FpuF32 {
    FpuF32(v.0)
}

fn pr_vu(f: FpuF32) -> VuF32 {
    VuF32(f.0)
}

/// `|v| <= near` (`vsqrt` of the dot into Q, then `c.le.s`).
fn pr_within(v: Pq, near: FpuF32) -> bool {
    pr_fpu(VuF32::sqrt(pr_dot(v, v))).le(near)
}

/// Clamp the parameter `u` of a point on the probe to `[lo, hi]`: `lo` when `u < lo`, else
/// `min(u, hi)` (the old body's `c.le.s lo, u` then `min.s`).
fn pr_clamp(u: FpuF32, lo: FpuF32, hi: FpuF32) -> FpuF32 {
    if lo.le(u) { u.min(hi) } else { lo }
}

/// A scratch quadword below `sp`, lent to the rail search for one call.
fn pr_framed<T>(c: &mut Cpu, size: u32, f: impl FnOnce(&mut Cpu, u32) -> R<T>) -> R<T> {
    let old = c.g[SP][0];
    let buf = (old as u32).wrapping_sub(size);
    c.g[SP][0] = sx(buf);
    let r = f(c, buf);
    c.g[SP][0] = old;
    r
}

/// `int Rider_ProbeRail(Rider* self, const sVec4* target, const sVec4* dir)` (0x1086b8): whether a
/// rail runs close to the rider's probe point. The probe is the current path node's position plus
/// the probe offset, looking along the node rotation's forward axis; the near radius is
/// `lerp(30, 50, blend)` and the far one `lerp(100 or 50, 170, blend)`. The point on the probe
/// segment (clamped to `near - far ..= far - near`) closest to `target` within the near radius is
/// a hit; otherwise, unless `dir` is (nearly) parallel to the probe, the point closest to the line
/// through `target` along `dir` is asked for the nearest rail in the overlap list (radius 300),
/// and that rail must lie within the near radius. Returns 1 or 0.
///
/// Not reproduced on purpose: the VU0 and FPU registers the old macro code left behind, the
/// stack temporaries, the argument registers of the last call.
pub fn rider_probe_rail(c: &mut Cpu, me: u32, target_at: u32, dir_at: u32) -> R<u32> {
    let gp = c.g[GP][0] as u32;
    let (model, index) = read_rider(c, me, |r| (r.anim_model, r.bone_board_root as u32));
    let one = FpuF32::ONE;
    // The model's skeleton bone (position words 0..4, rotation quaternion words 4..8).
    let Some(bone) = skel_bone(c, model, index) else {
        c.fatal(
            RIDER_PROBE_RAIL_ENTRY,
            "Rider_ProbeRail: skeleton array missing or bone past its block",
        );
        return Ok(0);
    };
    // The forward axis of the node rotation (x, y, z, w at +0x10): (1 - 2(y^2 + z^2),
    // 2(xy + wz), 2(xz - wy)), w lane 0.
    let qx = FpuF32(bone[4]);
    let qy = FpuF32(bone[5]);
    let qz = FpuF32(bone[6]);
    let qw = FpuF32(bone[7]);
    let yz = qy * qy + qz * qz;
    let fx = one - (yz + yz);
    let xy_wz = qx * qy + qw * qz;
    let fy = xy_wz + xy_wz;
    let xz_wy = qx * qz - qw * qy;
    let fz = xz_wy + xz_wy;
    let fwd: Pq = [pr_vu(fx), pr_vu(fy), pr_vu(fz), VuF32::ZERO];
    // The probe point: the node position plus the probe offset.
    let node_pos: Pq = [
        VuF32(bone[0]),
        VuF32(bone[1]),
        VuF32(bone[2]),
        VuF32(bone[3]),
    ];
    let offset = lanes(read_rider(c, me, |r| r.model_offset));
    let pos = pr_add(node_pos, offset);
    // Radii: near = 50 t + 30 (1 - t); far = 170 t + (100 or 50) (1 - t).
    let (t, short) = read_rider(c, me, |r| {
        (FpuF32::from_f32(r.slewed[9].cur), r.press_mode as u32)
    });
    let inv = one - t;
    let near = t * FpuF32(0x4248_0000) + inv * FpuF32(0x41f0_0000);
    let far = if short == 0 {
        t * FpuF32(0x432a_0000) + inv * FpuF32(0x42c8_0000)
    } else {
        t * FpuF32(0x432a_0000) + inv * FpuF32(0x4248_0000)
    };
    let lo = near - far;
    let hi = far - near;

    // The point on the probe closest to the target; within the near radius is a hit.
    let target = pr_rdq(c, target_at);
    let u = pr_clamp(pr_fpu(pr_dot(fwd, pr_sub(target, pos))), lo, hi);
    let closest = pr_add(pos, pr_scale(fwd, pr_vu(u)));
    if pr_within(pr_sub(closest, target), near) {
        return Ok(1);
    }

    // Else the point of the probe closest to the line through the target along `dir`, unless the
    // two are parallel.
    let dir = pr_rdq(c, dir_at);
    let dd = pr_fpu(pr_dot(dir, fwd));
    let den = one - dd * dd;
    let limit = FpuF32(c.lw(gp.wrapping_sub(PR_PARALLEL_GP)) as u32);
    if den.lt(limit) {
        return Ok(0);
    }
    let q = VuF32::div(VuF32::ONE, pr_vu(den));
    let ratio = pr_scale(pr_sub(pos, target), q);
    let slope = pr_sub(pr_scale(dir, pr_vu(dd)), fwd);
    let u = pr_clamp(pr_fpu(pr_dot(ratio, slope)), lo, hi);
    let probe = pr_add(pos, pr_scale(fwd, pr_vu(u)));
    // The nearest rail around that point (the point is lent in a scratch quadword).
    let list = ssx3_ee_rt::cpu::sx(read_rider(c, me, |r| r.overlap_list));
    let (count, hit) = pr_framed(c, 0x10, |c, buf| {
        pr_wrq(c, buf, probe);
        ssx3_game_intersect::worldsphtree_8::overlap_list_find_nearest_rail_hit(
            c,
            list,
            buf as u64,
            1,
            FpuF32(PR_RADIUS),
        )
    })?;
    if count == 0 {
        return Ok(0);
    }
    // The rail point must lie within the near radius of the probe point.
    Ok(pr_within(pr_sub(probe, hit), near) as u32)
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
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

fn a_logf(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let x = farg(c, 0);
    if let Ok(v) = logf(c, x) {
        set_fret(c, v);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_e_intr(c: &mut Cpu) {
    let v = e_intr(c);
    set_ret(c, v as u32);
    ret(c);
}

fn a_memcmp(c: &mut Cpu) {
    let a = arg(c, 0);
    let b = arg(c, 1);
    let n = arg64(c, 2);
    let v = memcmp(c, a, b, n);
    c.g[V0][0] = v;
    ret(c);
}

fn a_race_state_race_update(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let ai = arg64(c, 1);
    let r = race_state_race_update(c, ai);
    done_void(c, ra, r);
}

fn a_hud_draw_stretched_panel(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let hud = arg(c, 0);
    let colour = arg(c, 1);
    let pos = arg(c, 2);
    let size = arg(c, 3);
    let f = [farg(c, 0), farg(c, 1), farg(c, 2), farg(c, 3), farg(c, 4)];
    let r = hud_draw_stretched_panel(c, hud, colour, pos, size, f[0], f[1], f[2], f[3], f[4]);
    done_void(c, ra, r);
}

fn a_hud_draw_meter_bar(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let bar = MeterBar {
        hud: arg(c, 0),
        elems: arg(c, 1),
        elem: c.g[A2][0] as u8 as i8,
        style: arg(c, 3),
        seg: arg(c, 4),
        colour: arg(c, 5),
        flags: arg64(c, 6),
        fill: farg(c, 0),
        scale_x: farg(c, 1),
        scale_y: farg(c, 2),
    };
    let rect_out = arg(c, 7);
    let r = hud_draw_meter_bar(c, &bar, rect_out);
    done_void(c, ra, r);
}

fn a_world_light_man_light_instance_cb(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let inst = arg64(c, 0);
    let r = world_light_man_light_instance_cb(c, inst);
    done_void(c, ra, r);
}

fn a_path_track_set_volume(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let track = arg(c, 0);
    let volume = arg(c, 1);
    let r = path_track_set_volume(c, track, volume);
    done_u64(c, ra, r);
}

fn a_stream_file_consume_bytes(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let st = arg(c, 0);
    let n = arg(c, 1);
    let r = stream_file_consume_bytes(c, st, n);
    done_u64(c, ra, r);
}

fn a_rider_probe_rail(c: &mut Cpu) {
    let ra = c.g[RA][0];
    if let Ok(v) = rider_probe_rail(c, arg(c, 0), arg(c, 1), arg(c, 2)) {
        c.g[V0][0] = v as u64;
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

fn a_computer_actor_rider_cruise_approach_jump(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = computer_actor_rider_cruise_approach_jump(c, arg(c, 0), arg(c, 1));
    done_void(c, ra, r);
}

// --- StreamFile_ReleaseChunk (0x003e13e8). -----------------------------------------------------

/// `StreamFile_ConsumeBytes` and `StreamFile_IssueRead` (the mutex calls are `EA_MUTEX_*`).
const SF_CONSUME_BYTES: u32 = 0x003d_fc48;
const SF_ISSUE_READ: u32 = 0x003e_03d0;
/// Stream block (`SF_MUTEX` above): the chunk buffer's start and end, the read state (2 = stalled for
/// space, set to 1 = reading again), the two read sizes and the low-water flag choosing one.
const SF_BUFFER_START: u32 = 0x30;
const SF_BUFFER_END: u32 = 0x34;
const SF_READ_STATE: u32 = 0x38;
const SF_READ_SIZE: u32 = 0x3c;
const SF_READ_SIZE_LOW: u32 = 0x40;
const SF_LOW_WATER_HIT: u32 = 0x48;
const SF_STALLED: u32 = 2;
/// Chunk header: the status word (-2 = released) and the chunk's size in bytes.
const SF_CHUNK_STATUS: u32 = 0x0;
const SF_CHUNK_BYTES: u32 = 0x4;
const SF_CHUNK_RELEASED: u32 = 0xffff_fffe;

/// `void StreamFile_ReleaseChunk(StreamFile* handle, Chunk* chunk)` (0x3e13e8): gives a consumed
/// chunk's bytes back to the stream's ring buffer. For a valid handle and a chunk inside the
/// buffer (`[start, end - 8]`, compared as whole 64-bit registers) that is not released yet: marks
/// it released, consumes its bytes, and when the reader was stalled for space sets it reading
/// again (under the stream's mutex) and issues the next read (the low-water size when the flag is
/// set).
///
/// The validated stream is a Rust value (the old body kept it in out-word scratch at `sp+0..8`).
///
/// Not reproduced on purpose: cycle charges, the frame and saved registers.
pub fn stream_file_release_chunk(c: &mut Cpu, handle: u64, chunk: u64) -> R<()> {
    let Some(valid) = stream_file_validate_value(c, handle) else {
        return Ok(());
    };
    let stream = valid.stream;
    let start = sx(rd32(c, stream.wrapping_add(SF_BUFFER_START)));
    if chunk < start {
        return Ok(());
    }
    let end = rd32(c, stream.wrapping_add(SF_BUFFER_END));
    if sx(end.wrapping_sub(8)) < chunk {
        return Ok(());
    }
    let at = chunk as u32;
    if rd32(c, at.wrapping_add(SF_CHUNK_STATUS)) == SF_CHUNK_RELEASED {
        return Ok(());
    }
    let bytes = rd32(c, at.wrapping_add(SF_CHUNK_BYTES));
    wr32(c, at.wrapping_add(SF_CHUNK_STATUS), SF_CHUNK_RELEASED);
    gcall(c, SF_CONSUME_BYTES, [stream, bytes])?;
    gcall(c, EA_MUTEX_LOCK, [stream.wrapping_add(SF_MUTEX)])?;
    let state = rd32(c, stream.wrapping_add(SF_READ_STATE));
    if state == SF_STALLED {
        wr32(c, stream.wrapping_add(SF_READ_STATE), 1);
    }
    gcall(c, EA_MUTEX_UNLOCK, [stream.wrapping_add(SF_MUTEX)])?;
    if state != SF_STALLED {
        return Ok(());
    }
    let size_at = if rd32(c, stream.wrapping_add(SF_LOW_WATER_HIT)) == 0 {
        SF_READ_SIZE
    } else {
        SF_READ_SIZE_LOW
    };
    let size = rd32(c, stream.wrapping_add(size_at));
    gcall(c, SF_ISSUE_READ, [stream, size])?;
    Ok(())
}

fn a_stream_file_release_chunk(c: &mut Cpu) {
    let ra = c.g[RA][0];
    let r = stream_file_release_chunk(c, arg64(c, 0), arg64(c, 1));
    done_void(c, ra, r);
}

/// The replacements of this unit: (address, adapter, name).
pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x003e_13e8,
        a_stream_file_release_chunk,
        "StreamFile_ReleaseChunk",
    ),
    (0x0040_da10, a_logf, "logf"),
    (0x0042_c0c0, a_e_intr, "EIntr"),
    (0x0041_5fc8, a_memcmp, "memcmp"),
    (
        0x0011_3db0,
        a_race_state_race_update,
        "RaceStateRace_Update",
    ),
    (
        0x0021_e7e0,
        a_hud_draw_stretched_panel,
        "HUD_DrawStretchedPanel",
    ),
    (0x0021_d1a0, a_hud_draw_meter_bar, "HUD_DrawMeterBar"),
    (
        0x002f_5148,
        a_world_light_man_light_instance_cb,
        "WorldLightMan_LightInstanceCB",
    ),
    (0x003d_62c8, a_path_track_set_volume, "PATH_TrackSetVolume"),
    (
        0x003d_fc48,
        a_stream_file_consume_bytes,
        "StreamFile_ConsumeBytes",
    ),
    (
        0x0010_09e0,
        a_computer_actor_rider_cruise_approach_jump,
        "ComputerActorRider_CruiseApproachJump",
    ),
    (0x0010_86b8, a_rider_probe_rail, "Rider_ProbeRail"),
];

/// Typed and tested, not yet installed (the orchestrator moves a row into `TYPED` after the
/// strict tests pass).
#[cfg(test)]
pub const CANDIDATES: &[(u32, GuestFn, &str)] = &[];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, V0};

    /// This module's gate word and magic (`target/gate/native/n32/gates.tsv` row `misc_6`).
    const GATE: u32 = DATA + 0x4960;
    const MAGIC: u32 = 0x5e32_0027;
    /// Private fixture range: `DATA + 0x174_0000 .. DATA + 0x178_0000`.
    const F: u32 = DATA + 0x174_0000;
    const RESULT: u32 = F;
    const RESULT2: u32 = F + 8;
    const CFG: u32 = F + 0x10;

    const ENTRIES: [u32; 8] = [
        0x0040_da10,
        0x0042_c0c0,
        0x0041_5fc8,
        0x0011_3db0,
        0x0021_e7e0,
        0x002f_5148,
        0x003d_62c8,
        0x003d_fc48,
    ];

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        c.pc = entry;
        c.g[RA][0] = ssx3_ee_rt::cpu::sx(0x0040_0000u32.wrapping_add(8 * seed));
        c.bus.write64(RESULT, 0);
        c.bus.write64(RESULT2, 0);
        r
    }

    fn unit(r: &mut Rng, lo: f32, hi: f32) -> u32 {
        let u = r.next_u32() as f32 / u32::MAX as f32;
        (lo + (hi - lo) * u).to_bits()
    }

    fn arm_gate(c: &mut Cpu) {
        c.bus.write32(GATE, MAGIC);
    }

    // ---------------------------------------------------------------------------------------
    // logf boundary.

    const LOGF_REENT: u32 = F + 0x100;
    const LOGF_UNWIND: u32 = CFG;
    const LOGF_HANDLED: u32 = CFG + 4;

    fn logf_fake_ret(c: &mut Cpu, idx: u32) {
        if c.bus.read32(LOGF_UNWIND) == idx {
            c.pc = 0xdead_0000;
        } else {
            c.pc = c.g[RA][0] as u32;
        }
    }

    fn fake_ieee754_logf(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_ieee754_logf),
                ssx3_ee::s15::f_0040e550__generated,
            );
        }
        let x = FpuF32(c.f[12]);
        let v = x * FpuF32(0x3f00_0000) + FpuF32(0x3f80_0000);
        c.f[0] = v.0;
        logf_fake_ret(c, 1);
    }

    fn fake_isnanf(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_isnanf),
                ssx3_ee::s15::f_0040f9d0__generated,
            );
        }
        let mag = c.f[12] & 0x7fff_ffff;
        let nan = (mag > 0x7f80_0000) as u32;
        c.g[V0][0] = ssx3_ee_rt::cpu::sx(nan);
        logf_fake_ret(c, 2);
    }

    fn fake_extendsfdf2(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_extendsfdf2),
                ssx3_ee::s15::f_00413af8__generated,
            );
        }
        let x = c.f[12] as u64;
        let handled = (c.bus.read32(LOGF_HANDLED) & 1) as u64;
        let v = ((x << 32) ^ (x.wrapping_mul(0x9e37_79b9_7f4a_7c15) & !1u64)) | handled;
        c.g[V0][0] = v;
        logf_fake_ret(c, 3);
    }

    fn fake_subdf3(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_subdf3),
                ssx3_ee::s15::f_00411f70__generated,
            );
        }
        let a = c.g[A0][0];
        let b = c.g[A1][0];
        c.g[V0][0] = a.wrapping_sub(b) ^ 0x5555_5555_5555_5555;
        logf_fake_ret(c, 4);
    }

    fn fake_getreent(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_getreent),
                ssx3_ee::s15::f_00415fb8__generated,
            );
        }
        c.g[V0][0] = LOGF_REENT as u64;
        logf_fake_ret(c, 5);
    }

    fn fake_matherr(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_matherr),
                ssx3_ee::s15::f_0040f878__generated,
            );
        }
        let p = c.g[A0][0] as u32;
        let arg1 = c.ld(p.wrapping_add(8));
        let handled = (arg1 & 1) as u64;
        c.g[V0][0] = handled;
        logf_fake_ret(c, 6);
    }

    fn fake_truncdfsf2(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_truncdfsf2),
                ssx3_ee::s15::f_004127a8__generated,
            );
        }
        let d = c.g[A0][0];
        let bits = (d as u32) ^ ((d >> 32) as u32) ^ 0x3f80_0000;
        c.f[0] = bits;
        logf_fake_ret(c, 7);
    }

    fn arm_logf(c: &mut Cpu) {
        arm_gate(c);
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_0040E550),
            fake_ieee754_logf,
            prev_cell(fake_ieee754_logf),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_0040F9D0),
            fake_isnanf,
            prev_cell(fake_isnanf),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_00413AF8),
            fake_extendsfdf2,
            prev_cell(fake_extendsfdf2),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_00411F70),
            fake_subdf3,
            prev_cell(fake_subdf3),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_00415FB8),
            fake_getreent,
            prev_cell(fake_getreent),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_0040F878),
            fake_matherr,
            prev_cell(fake_matherr),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s15::OVERRIDE_004127A8),
            fake_truncdfsf2,
            prev_cell(fake_truncdfsf2),
        );
    }

    fn old_logf(c: &mut Cpu) {
        ssx3_ee::s15::f_0040da10__generated(c);
        c.bus.write32(RESULT, c.f[0]);
    }

    fn new_logf(c: &mut Cpu) {
        a_logf(c);
        c.bus.write32(RESULT, c.f[0]);
    }

    /// `logf` boundary: 384 seeds cycle every `_LIB_VERSION` (-1 `_IEEE_`, 0 `_SVID_`, 2
    /// `_POSIX_`, 1 `_XOPEN_`), positive/zero/negative/NaN/+inf/edge inputs, `matherr` handled
    /// and declined, and each of the seven callee unwinds (seed % 8). Branches reached: all
    /// version/NaN/positive/error branches, SVID `-HUGE` and POSIX `-HUGE_VAL`, zero `SING` vs
    /// nonzero `DOMAIN`, `matherr` handled/declined, `_POSIX_` direct `ERANGE`, `EDOM` paths,
    /// errno writes through `__getreent`, and the unwind early returns. Not reached: the final
    /// `EXC_ERR != 0` branch (the real `matherr` returns 0 and never writes `EXC_ERR`).
    #[test]
    fn logf_boundary() {
        fakes::boundary(old_logf, new_logf, 384, &|c, seed| {
            let mut r = prepare(c, seed, ENTRIES[0]);
            arm_logf(c);
            let version = match (seed / 16) % 4 {
                0 => u32::MAX,
                1 => 0,
                2 => 1,
                _ => 2,
            };
            c.bus.write32(LOG_VERSION, version);
            let mut minus = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
            if minus == 0 {
                minus = 1;
            }
            let mut huge = ((r.next_u32() as u64) << 32) | r.next_u32() as u64;
            if huge == 0 {
                huge = 0x3ff0_0000_0000_0000;
            }
            c.bus.write64(LOG_MINUS_HUGE, minus);
            c.bus.write64(LOG_HUGE_VAL, huge);
            c.bus.write32(LOGF_HANDLED, ((seed / 8) % 2) as u32);
            c.bus.write32(LOGF_UNWIND, seed % 8);
            let x = match (seed / 64) % 6 {
                0 => r.f32(1000.0) & 0x7fff_ffff,
                1 => {
                    if (seed / 8) % 2 == 0 {
                        0
                    } else {
                        0x8000_0000
                    }
                }
                2 => r.f32(1000.0) | 0x8000_0000,
                3 => 0x7fc0_0000 | (r.next_u32() & 0x803f_ffff),
                4 => 0x7f80_0000,
                _ => r.edge_f32(),
            };
            c.f[12] = x;
            c.f[13] = r.next_u32();
            c.g[A0][0] = r.next_u32() as u64;
            c.g[A1][0] = r.next_u32() as u64;
            c.g[A2][0] = r.next_u32() as u64;
            c.g[A3][0] = r.next_u32() as u64;
        });
    }

    // ---------------------------------------------------------------------------------------
    // EIntr boundary.

    fn old_e_intr(c: &mut Cpu) {
        ssx3_ee::s15::f_0042c0c0__generated(c);
        c.bus.write64(RESULT, c.g[V0][0]);
        c.bus.write32(RESULT2, c.cop0[12]);
    }

    fn new_e_intr(c: &mut Cpu) {
        a_e_intr(c);
        c.bus.write64(RESULT, c.g[V0][0]);
        c.bus.write32(RESULT2, c.cop0[12]);
    }

    /// `EIntr` boundary: leaf; Status `EIE` bit clear and set with random other bits; checks
    /// `v0` and the post-call Status (`ei` sets `EIE`). Branches reached: both.
    #[test]
    fn e_intr_boundary() {
        fakes::boundary_mapped(
            old_e_intr,
            new_e_intr,
            32,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRIES[1]);
                let status = r.next_u32() & !STATUS_EIE;
                c.cop0[12] = status | if seed % 2 == 0 { STATUS_EIE } else { 0 };
                c.cycles = 0;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // ---------------------------------------------------------------------------------------
    // memcmp boundary.

    const MEM_A: u32 = F + 0x1000;
    const MEM_B: u32 = F + 0x2000;

    fn old_memcmp(c: &mut Cpu) {
        ssx3_ee::s15::f_00415fc8__generated(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn new_memcmp(c: &mut Cpu) {
        a_memcmp(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    /// `memcmp` boundary: leaf; lengths 0..80, aligned/misaligned pointers, equal buffers and a
    /// differing byte inside or past `n`; a high-32-bit `n` with a first-quad mismatch. Branches
    /// reached: short/misaligned byte path, aligned quad loop equal-and-continue and
    /// equal-and-stop, quad mismatch falling to bytes, byte loop equal/exit and differing-byte
    /// return. Not reached: the event back edges (native code charges no cycles; fixtures never
    /// make an event due).
    #[test]
    fn memcmp_boundary() {
        fakes::boundary_mapped(
            old_memcmp,
            new_memcmp,
            192,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRIES[2]);
                let (oa, ob) = match seed % 4 {
                    0 | 1 => (0u32, 0u32),
                    2 => (r.next_u32() % 16, 0),
                    _ => ((r.next_u32() % 2) * 0x10, r.next_u32() % 16),
                };
                let a = MEM_A + oa;
                let b = MEM_B + ob;
                let mut bytes = [0u8; 0x100];
                for v in bytes.iter_mut() {
                    *v = r.next_u32() as u8;
                }
                for (i, v) in bytes.iter().enumerate() {
                    c.bus.write8(a + i as u32, *v);
                    c.bus.write8(b + i as u32, *v);
                }
                let high = seed % 16 == 0;
                let n: u64 = if high {
                    (1u64 << 32) | (5 + r.next_u32() % 8) as u64
                } else {
                    match seed % 8 {
                        0 => (r.next_u32() % 16) as u64,
                        1 => (16 + r.next_u32() % 16) as u64,
                        2 => (32 + r.next_u32() % 32) as u64,
                        3 => (64 + r.next_u32() % 32) as u64,
                        4 => 0,
                        5 => 15,
                        6 => 17,
                        _ => (r.next_u32() % 80) as u64,
                    }
                };
                if high || seed % 3 != 0 {
                    let flip = if high {
                        (r.next_u32() % 16) as usize
                    } else {
                        (r.next_u32() % (n as u32 + 4)) as usize % 0x100
                    };
                    let old = c.bus.read8(b + flip as u32);
                    c.bus
                        .write8(b + flip as u32, old ^ (1 + (r.next_u32() % 255)) as u8);
                }
                c.g[A0][0] = ssx3_ee_rt::cpu::sx(a);
                c.g[A1][0] = ssx3_ee_rt::cpu::sx(b);
                c.g[A2][0] = n;
            },
            fakes::kernel_map,
            &[],
        );
    }

    // ---------------------------------------------------------------------------------------
    // RaceStateRace_Update boundary.

    const RACE_UNWIND: u32 = CFG + 0x10;
    const RACE_AI: u32 = F + 0x100;
    const RACE_WORLD: u32 = F + 0x200;
    const RACE_MODULE: u32 = F + 0x300;

    fn race_fake_ret(c: &mut Cpu, idx: u32, v0: u64) {
        c.g[V0][0] = v0;
        if c.bus.read32(RACE_UNWIND) == idx {
            c.pc = 0xdead_0000;
        } else {
            c.pc = c.g[RA][0] as u32;
        }
    }

    fn fake_ai_all_players_finished(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_ai_all_players_finished),
                ssx3_ee::s00::f_0012a250__generated,
            );
        }
        let finished = (c.bus.read32(CFG + 0x14) != 0) as u64;
        let high = (c.bus.read32(CFG + 0x18) & 1) as u64;
        let answer = if finished != 0 {
            1u64 | (high << 32)
        } else {
            high << 32
        };
        race_fake_ret(c, 1, answer);
    }

    fn fake_ai_set_race_state(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_ai_set_race_state),
                ssx3_ee::s00::f_00113b10__generated,
            );
        }
        race_fake_ret(c, 2, 0x1111_2222_3333_4444);
    }

    fn fake_game_module_request_state(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_game_module_request_state),
                ssx3_ee::s06::f_00231250__generated,
            );
        }
        race_fake_ret(c, 3, 0xaaaa_bbbb_cccc_dddd);
    }

    fn arm_race(c: &mut Cpu) {
        arm_gate(c);
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s00::OVERRIDE_0012A250),
            fake_ai_all_players_finished,
            prev_cell(fake_ai_all_players_finished),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s00::OVERRIDE_00113B10),
            fake_ai_set_race_state,
            prev_cell(fake_ai_set_race_state),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s06::OVERRIDE_00231250),
            fake_game_module_request_state,
            prev_cell(fake_game_module_request_state),
        );
    }

    fn old_race_state(c: &mut Cpu) {
        ssx3_ee::s00::f_00113db0__generated(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    fn new_race_state(c: &mut Cpu) {
        a_race_state_race_update(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    /// `RaceStateRace_Update` boundary: random frame counter; `AI_AllPlayersFinished` answers
    /// 0, 1 or 1 with a noncanonical high word; the AI pointer in `a1` carries random high bits
    /// (forwarded whole to both AI calls); `gp-0x848 -> world -> +0x84` module; each of the three
    /// calls unwinds on selected seeds. Branches reached: finished != 1 (whole compare), finished
    /// == 1 with state/module calls, and unwind early returns.
    #[test]
    fn race_state_race_update_boundary() {
        fakes::boundary(old_race_state, new_race_state, 64, &|c, seed| {
            let mut r = prepare(c, seed, ENTRIES[3]);
            arm_race(c);
            c.bus.write32(RACE_AI + RACE_STATE_FRAMES, r.next_u32());
            c.bus.write32(CFG + 0x14, (seed % 3 == 0) as u32);
            c.bus.write32(CFG + 0x18, ((seed / 3) % 2) as u32);
            c.bus.write32(
                RACE_UNWIND,
                match seed % 9 {
                    0 => 1,
                    1 => 2,
                    2 => 3,
                    _ => 0,
                },
            );
            c.bus.write32(GAME_GP - RACE_WORLD_GP, RACE_WORLD);
            c.bus
                .write32(RACE_WORLD + RACE_WORLD_GAME_MODULE, RACE_MODULE);
            let ai = match seed % 4 {
                0 => RACE_AI as u64,
                1 => 0xdead_beef_0000_0000u64 | RACE_AI as u64,
                2 => 0xffff_ffff_0000_0000u64 | RACE_AI as u64,
                _ => ((r.next_u32() as u64) << 32) | RACE_AI as u64,
            };
            c.g[A0][0] = r.next_u32() as u64;
            c.g[A1][0] = ai;
            c.g[A2][0] = r.next_u32() as u64;
            c.g[A3][0] = r.next_u32() as u64;
        });
    }

    // ---------------------------------------------------------------------------------------
    // HUD_DrawStretchedPanel boundary.

    const HUD_SELF: u32 = F + 0x1000;
    const HUD_COLOUR: u32 = F + 0x2000;
    const HUD_POS: u32 = F + 0x3000;
    const HUD_SIZE: u32 = F + 0x3200;
    const HUD_WORLD: u32 = F + 0x3400;
    const HUD_DRAW_STATE: u32 = F + 0x3500;
    const HUD_JLOG: u32 = F + 0x4000;
    const HUD_JCOUNT: u32 = F + 0x40c0;
    const HUD_UNWIND: u32 = CFG + 0x20;

    fn fake_hud_panel_segment(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_hud_panel_segment),
                ssx3_ee::s05::f_0021ea00__generated,
            );
        }
        let n = c.bus.read32(HUD_JCOUNT);
        c.bus.write32(HUD_JCOUNT, n.wrapping_add(1));
        let rec = HUD_JLOG + 0x40 * n;
        for i in 0..6u32 {
            c.bus.write32(rec + 4 * i, c.f[12 + i as usize]);
        }
        let colour = c.g[A1][0] as u32;
        for i in 0..4u32 {
            let w = c.bus.read32(colour + 4 * i);
            c.bus.write32(rec + 0x20 + 4 * i, w);
        }
        let pos = c.g[A2][0] as u32;
        for i in 0..2u32 {
            let w = c.bus.read32(pos + 4 * i);
            c.bus.write32(rec + 0x30 + 4 * i, w);
        }
        c.bus.write32(rec + 0x38, c.g[A0][0] as u32);
        let h = fakes::mix(
            (n as u64) << 32
                ^ 0x21e7_e000
                ^ c.f[12] as u64
                ^ ((c.f[13] as u64) << 16)
                ^ ((c.g[A0][0] as u32 as u64) << 4),
        );
        c.g[V0][0] = h;
        let unwind = c.bus.read32(HUD_UNWIND);
        if unwind != 0 && n.wrapping_add(1) == unwind {
            c.pc = 0xdead_0000;
        } else {
            c.pc = c.g[RA][0] as u32;
        }
    }

    fn arm_hud(c: &mut Cpu) {
        arm_gate(c);
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s05::OVERRIDE_0021EA00),
            fake_hud_panel_segment,
            prev_cell(fake_hud_panel_segment),
        );
    }

    fn old_hud(c: &mut Cpu) {
        ssx3_ee::s05::f_0021e7e0__generated(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    fn new_hud(c: &mut Cpu) {
        a_hud_draw_stretched_panel(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    /// `HUD_DrawStretchedPanel` boundary: widths below, exactly at and above 72 (single segment
    /// and three-segment paths), triangle wave both sides of the peak, `pos == size` and
    /// `colour == pos` aliases, unaligned colour, and an unwind at each of the three segment
    /// calls. The fake journals `f12`..`f17`, the colour words, the position and `a0` per call.
    /// Branches reached: past-peak/rising wave, narrow/wide panel, all three wide segments, and
    /// unwinding early returns. Not reached: events (no loops here).
    #[test]
    fn hud_draw_stretched_panel_boundary() {
        fakes::boundary(old_hud, new_hud, 120, &|c, seed| {
            let mut r = prepare(c, seed, ENTRIES[4]);
            arm_hud(c);
            fill(c, &mut r, HUD_SELF, 0x4a0 / 4);
            c.bus.write32(HUD_SELF + HUD_TEXTURE_ID, r.next_u32());
            for off in [HUD_TEX_V0, HUD_TEX_U0, HUD_TEX_U1, HUD_TEX_V1] {
                c.bus.write32(HUD_SELF + off, r.edge_f32());
            }
            let width = match seed % 6 {
                0 => unit(&mut r, 10.0, 70.0),
                1 => 72.0f32.to_bits(),
                2 => unit(&mut r, 73.0, 260.0),
                3 => 72.5f32.to_bits(),
                4 => 0,
                _ => unit(&mut r, -80.0, -1.0),
            };
            let height = unit(&mut r, 5.0, 120.0);
            let size = if seed % 13 == 0 { HUD_POS } else { HUD_SIZE };
            let pos = HUD_POS;
            let colour = match seed % 11 {
                0 => pos,
                1 => size,
                _ => HUD_COLOUR + (seed % 4),
            };
            for i in 0..24u32 {
                c.bus.write8(colour + i, r.next_u32() as u8);
            }
            c.bus.write32(pos, r.f32(400.0));
            c.bus.write32(pos + 4, r.f32(300.0));
            c.bus.write32(size, width);
            c.bus.write32(size + 4, height);
            let t = match seed % 5 {
                0 => 1.0f32.to_bits(),
                1 => 0.0f32.to_bits(),
                2 => 2.0f32.to_bits(),
                3 => unit(&mut r, 0.0, 1.0),
                _ => unit(&mut r, 1.0, 2.0),
            };
            let sx = if seed % 7 == 0 {
                1.0f32.to_bits()
            } else {
                unit(&mut r, 0.5, 1.5)
            };
            let sy = if seed % 9 == 0 {
                1.0f32.to_bits()
            } else {
                unit(&mut r, 0.5, 1.5)
            };
            let amin = unit(&mut r, -1.0, 1.0);
            let amax = if seed % 6 == 0 {
                amin
            } else {
                unit(&mut r, -1.0, 1.0)
            };
            c.f[12] = t;
            c.f[13] = sx;
            c.f[14] = sy;
            c.f[15] = amin;
            c.f[16] = amax;
            c.bus.write32(GAME_GP - HUD_WORLD_GP, HUD_WORLD);
            c.bus
                .write32(HUD_WORLD + HUD_WORLD_DRAW_STATE, HUD_DRAW_STATE);
            c.bus.write32(HUD_UNWIND, seed % 4);
            c.bus.write32(HUD_JCOUNT, 0);
            c.g[A0][0] = HUD_SELF as u64;
            c.g[A1][0] = colour as u64;
            c.g[A2][0] = pos as u64;
            c.g[A3][0] = size as u64;
        });
    }

    // ---------------------------------------------------------------------------------------
    // WorldLightMan_LightInstanceCB boundary.

    const LIGHT_UNWIND: u32 = CFG + 0x30;
    const LIGHT_WORLD_F: u32 = F + 0x100;
    const LIGHT_GAME_F: u32 = F + 0x200;
    const LIGHT_MAN_F: u32 = F + 0x300;
    const LIGHT_INST_F: u32 = F + 0x400;

    fn fake_get_instance_lighting(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_get_instance_lighting),
                ssx3_ee::s09::f_002f5400__generated,
            );
        }
        let a0 = c.g[A0][0];
        let a1 = c.g[A1][0];
        let a2 = c.g[A2][0];
        let h = fakes::mix(a0 ^ a1.rotate_left(17) ^ (a2 << 40));
        c.g[V0][0] = h;
        if c.bus.read32(LIGHT_UNWIND) != 0 {
            c.pc = 0xdead_0000;
        } else {
            c.pc = c.g[RA][0] as u32;
        }
    }

    fn arm_light(c: &mut Cpu) {
        arm_gate(c);
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s09::OVERRIDE_002F5400),
            fake_get_instance_lighting,
            prev_cell(fake_get_instance_lighting),
        );
    }

    fn old_light(c: &mut Cpu) {
        ssx3_ee::s09::f_002f5148__generated(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    fn new_light(c: &mut Cpu) {
        a_world_light_man_light_instance_cb(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    /// `WorldLightMan_LightInstanceCB` boundary: `gp-0x848 -> world -> +0x84 -> light man`,
    /// instance flags with bit 12 set and clear, incoming `a0` canonical/sign-extended/random
    /// high bits (forwarded whole as `a1`), random `f12`/`f13`, and an unwinding callee. Branches
    /// reached: force bit clear/set and both call outcomes.
    #[test]
    fn world_light_man_light_instance_cb_boundary() {
        fakes::boundary(old_light, new_light, 64, &|c, seed| {
            let mut r = prepare(c, seed, ENTRIES[5]);
            arm_light(c);
            c.bus.write32(GAME_GP - LIGHT_WORLD_GP, LIGHT_WORLD_F);
            c.bus
                .write32(LIGHT_WORLD_F + LIGHT_GAME_MODULE, LIGHT_GAME_F);
            c.bus.write32(LIGHT_GAME_F + LIGHT_MAN, LIGHT_MAN_F);
            let flags = r.next_u32();
            let flags = if seed % 2 == 0 {
                flags | 0x1000
            } else {
                flags & !0x1000
            };
            c.bus.write32(LIGHT_INST_F + INSTANCE_FLAGS, flags);
            let inst = match seed % 4 {
                0 => LIGHT_INST_F as u64,
                1 => 0xdead_beef_0000_0000u64 | LIGHT_INST_F as u64,
                2 => 0xffff_ffff_0000_0000u64 | LIGHT_INST_F as u64,
                _ => ((r.next_u32() as u64) << 32) | LIGHT_INST_F as u64,
            };
            c.bus.write32(LIGHT_UNWIND, (seed % 8 == 0) as u32);
            c.g[A0][0] = inst;
            c.g[A1][0] = r.next_u32() as u64;
            c.g[A2][0] = r.next_u32() as u64;
            c.g[A3][0] = r.next_u32() as u64;
            c.f[12] = r.next_u32();
            c.f[13] = r.next_u32();
        });
    }

    // ---------------------------------------------------------------------------------------
    // PATH_TrackSetVolume boundary.

    const TRACK_UNWIND: u32 = CFG + 0x40;
    const TRACK_F: u32 = F + 0x100;

    fn fake_plat_set_volume(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_plat_set_volume),
                ssx3_ee::s08::f_002af6c0__generated,
            );
        }
        let a0 = c.g[A0][0];
        let a1 = c.g[A1][0];
        let h = ((a0 as u32 as u64) << 32) ^ (a1 as u32 as u64) ^ 0x55aa_55aa_55aa_55aa;
        c.g[V0][0] = fakes::mix(h);
        if c.bus.read32(TRACK_UNWIND) != 0 {
            c.pc = 0xdead_0000;
        } else {
            c.pc = c.g[RA][0] as u32;
        }
    }

    fn arm_track(c: &mut Cpu) {
        arm_gate(c);
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s08::OVERRIDE_002AF6C0),
            fake_plat_set_volume,
            prev_cell(fake_plat_set_volume),
        );
    }

    fn old_track(c: &mut Cpu) {
        ssx3_ee::s14::f_003d62c8__generated(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    fn new_track(c: &mut Cpu) {
        a_path_track_set_volume(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    /// `PATH_TrackSetVolume` boundary: status negative (playing) and non-negative, random
    /// signed volume/scale bytes, high incoming `a1` bits ignored, and the callee unwinding.
    /// Branches reached: non-playing early return (v0 status byte), playing multiply/divide and
    /// `PATH_PlatSetVolume` call, and the unwind early return.
    #[test]
    fn path_track_set_volume_boundary() {
        fakes::boundary(old_track, new_track, 96, &|c, seed| {
            let mut r = prepare(c, seed, ENTRIES[6]);
            arm_track(c);
            let status = r.next_u32() as u8;
            let status = if seed % 2 == 0 {
                status | 0x80
            } else {
                status & 0x7f
            };
            c.bus.write8(TRACK_F + TRACK_STATUS, status);
            c.bus.write8(TRACK_F + TRACK_VOLUME, r.next_u32() as u8);
            c.bus.write8(TRACK_F + TRACK_SCALE, r.next_u32() as u8);
            c.bus.write32(TRACK_F + TRACK_PLAT, r.next_u32());
            c.bus.write32(TRACK_UNWIND, (seed % 8 == 0) as u32);
            let vol = match seed % 4 {
                0 => r.next_u32(),
                1 => (r.next_u32() % 101) as u32,
                2 => 0x80,
                _ => 0xff,
            };
            c.g[A0][0] = match seed % 5 {
                0 => 0xdead_beef_0000_0000u64 | TRACK_F as u64,
                _ => TRACK_F as u64,
            };
            c.g[A1][0] = match seed % 3 {
                0 => ((r.next_u32() as u64) << 32) | vol as u64,
                _ => ssx3_ee_rt::cpu::sx(vol),
            };
        });
    }

    // ---------------------------------------------------------------------------------------
    // StreamFile_ConsumeBytes boundary.

    const SF_MUTATE: u32 = CFG + 0x50;
    const SF_UNWIND: u32 = CFG + 0x54;
    const SF_ST: u32 = F + 0x100;

    fn fake_ea_mutex_lock(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_ea_mutex_lock),
                ssx3_ee::s14::f_003e5700__generated,
            );
        }
        let a0 = c.g[A0][0] as u32;
        let st = a0.wrapping_sub(SF_MUTEX);
        if c.bus.read32(SF_MUTATE) != 0 {
            let v = c.bus.read32(st + SF_BUFFERED).wrapping_add(7);
            c.bus.write32(st + SF_BUFFERED, v);
        }
        c.g[V0][0] = fakes::mix(a0 as u64 ^ 0x1111_2222_3333_4444);
        if c.bus.read32(SF_UNWIND) == 1 {
            c.pc = 0xdead_0000;
        } else {
            c.pc = c.g[RA][0] as u32;
        }
    }

    fn fake_ea_mutex_unlock(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_ea_mutex_unlock),
                ssx3_ee::s14::f_003e5760__generated,
            );
        }
        let a0 = c.g[A0][0] as u32;
        let st = a0.wrapping_sub(SF_MUTEX);
        if c.bus.read32(SF_MUTATE) != 0 {
            let low = c.bus.read32(st + SF_LOW_WATER).wrapping_sub(1);
            c.bus.write32(st + SF_LOW_WATER, low);
            let mode = c.bus.read32(st + SF_MODE) ^ 1;
            c.bus.write32(st + SF_MODE, mode);
            let prio = c.bus.read32(st + SF_PRIORITY).wrapping_add(0x100);
            c.bus.write32(st + SF_PRIORITY, prio);
            let handle = c.bus.read32(st + SF_HANDLE).wrapping_add(1);
            c.bus.write32(st + SF_HANDLE, handle);
        }
        c.g[V0][0] = fakes::mix(a0 as u64 ^ 0x9999_8888_7777_6666);
        if c.bus.read32(SF_UNWIND) == 2 {
            c.pc = 0xdead_0000;
        } else {
            c.pc = c.g[RA][0] as u32;
        }
    }

    fn fake_ea_file_set_request_priority(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_ea_file_set_request_priority),
                ssx3_ee::s14::f_003dcfc0__generated,
            );
        }
        let a0 = c.g[A0][0] as u64;
        let a1 = c.g[A1][0] as u64;
        c.g[V0][0] = fakes::mix(a0.rotate_left(9) ^ a1 ^ 0xabcd_ef01_2345_6789);
        if c.bus.read32(SF_UNWIND) == 3 {
            c.pc = 0xdead_0000;
        } else {
            c.pc = c.g[RA][0] as u32;
        }
    }

    fn arm_stream(c: &mut Cpu) {
        arm_gate(c);
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s14::OVERRIDE_003E5700),
            fake_ea_mutex_lock,
            prev_cell(fake_ea_mutex_lock),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s14::OVERRIDE_003E5760),
            fake_ea_mutex_unlock,
            prev_cell(fake_ea_mutex_unlock),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s14::OVERRIDE_003DCFC0),
            fake_ea_file_set_request_priority,
            prev_cell(fake_ea_file_set_request_priority),
        );
    }

    fn old_stream(c: &mut Cpu) {
        ssx3_ee::s14::f_003dfc48__generated(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    fn new_stream(c: &mut Cpu) {
        a_stream_file_consume_bytes(c);
        c.bus.write64(RESULT, c.g[V0][0]);
    }

    /// `StreamFile_ConsumeBytes` boundary: buffered count already below / staying above /
    /// crossing the low-water mark, streaming and non-streaming modes, fake mutex lock/unlock
    /// that also mutate the stream fields between the body's reads, and each call unwinding.
    /// Branches reached: early below-low-water return, no-crossing return, crossing without
    /// reprioritisation, crossing with `EAFile_SetRequestPriority`, and all three unwind early
    /// returns.
    #[test]
    fn stream_file_consume_bytes_boundary() {
        fakes::boundary(old_stream, new_stream, 96, &|c, seed| {
            let mut r = prepare(c, seed, ENTRIES[7]);
            arm_stream(c);
            fill(c, &mut r, SF_ST, 0x200 / 4);
            let case = seed % 4;
            let low = (r.next_u32() % 0x2000) as i32;
            let (old, n) = match case {
                0 => (
                    low - 1 - (r.next_u32() % 100) as i32,
                    (r.next_u32() % 0x80) as u32,
                ),
                1 => (
                    low + 100 + (r.next_u32() % 0x800) as i32,
                    (r.next_u32() % 0x40) as u32,
                ),
                2 => (low + 100, 150),
                _ => (
                    low + 200 + (r.next_u32() % 0x200) as i32,
                    (r.next_u32() % 0x4ff) as u32,
                ),
            };
            c.bus.write32(SF_ST + SF_BUFFERED, old as u32);
            c.bus.write32(SF_ST + SF_LOW_WATER, low as u32);
            c.bus.write32(
                SF_ST + SF_MODE,
                match seed % 3 {
                    0 => 1,
                    1 => 0,
                    _ => (r.next_u32() % 3) as u32,
                },
            );
            c.bus.write32(SF_ST + SF_PRIORITY, r.next_u32() % 8);
            c.bus.write32(
                SF_ST + SF_HANDLE,
                match seed % 5 {
                    0 => 0,
                    1 => 0x8000_0000 | r.next_u32(),
                    _ => r.next_u32(),
                },
            );
            c.bus.write32(SF_ST + SF_NEEDS_REFILL, r.next_u32());
            c.bus.write32(SF_MUTATE, (seed % 2) as u32);
            c.bus.write32(
                SF_UNWIND,
                match seed % 16 {
                    0 => 1,
                    1 => 2,
                    2 => 3,
                    _ => 0,
                },
            );
            c.g[A0][0] = ssx3_ee_rt::cpu::sx(SF_ST);
            c.g[A1][0] = ssx3_ee_rt::cpu::sx(n);
        });
    }

    // ---------------------------------------------------------------------------------------
    // HUD_DrawMeterBar boundary.

    const MB_BASE: u32 = F + 0x1_0000;
    const MB_HUD: u32 = MB_BASE;
    const MB_ELEMS: u32 = MB_BASE + 0x1000;
    const MB_SEG: u32 = MB_BASE + 0x1400;
    const MB_COLOUR: u32 = MB_BASE + 0x1410;
    const MB_RECT: u32 = MB_BASE + 0x1420;
    const MB_SPRITE: u32 = MB_BASE + 0x1500;
    const MB_RENDERER_F: u32 = MB_BASE + 0x2000;
    const MB_STATE_F: u32 = MB_BASE + 0x4000;
    const MB_VT: u32 = MB_BASE + 0x4100;
    const MB_JLOG: u32 = MB_BASE + 0x5000;
    const MB_JCOUNT: u32 = MB_BASE + 0x6000;
    /// The `DrawPrims` method of the fixture's renderer: `Font_DrawText`'s address, hooked.
    const MB_DRAW_PRIMS_FN: u32 = 0x0039_1cb0;

    fn mb_get_pos(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(mb_get_pos),
                ssx3_ee::s04::f_001e91f8__generated,
            );
        }
        fakes::fold(c, ssx3_ee::s04::f_001e91f8__generated);
    }

    fn mb_get_size(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(mb_get_size),
                ssx3_ee::s04::f_001e9220__generated,
            );
        }
        fakes::fold(c, ssx3_ee::s04::f_001e9220__generated);
    }

    fn mb_get_scale(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(mb_get_scale),
                ssx3_ee::s04::f_001e9290__generated,
            );
        }
        fakes::fold(c, ssx3_ee::s04::f_001e9290__generated);
    }

    /// The old body's `HUD_AlignElemPos` runs for real (its entry is dropped by the map, the
    /// two alignment helpers it calls are compared).
    fn mb_align(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(mb_align), ssx3_ee::s04::f_001f10f8__generated);
        }
        ssx3_ee::s04::f_001f10f8__generated(c);
    }

    /// An alignment helper answers a coordinate in `f0` that depends on its real arguments (the
    /// vertical helper has no `a2`).
    fn mb_align_answer(c: &mut Cpu, target: u32) {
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

    fn mb_align_x(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(mb_align_x),
                ssx3_ee::s05::f_0021e750__generated,
            );
        }
        mb_align_answer(c, 0x0021_e750);
    }

    fn mb_align_y(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(mb_align_y),
                ssx3_ee::s05::f_0021e7a8__generated,
            );
        }
        mb_align_answer(c, 0x0021_e7a8);
    }

    /// `DrawPrims`: journals the quad's words (without the vertex padding) and the render
    /// state's texture short, then answers like any fake.
    fn mb_draw_prims(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(mb_draw_prims),
                ssx3_ee::s12::f_00391cb0__generated,
            );
        }
        let n = c.bus.read32(MB_JCOUNT);
        c.bus.write32(MB_JCOUNT, n.wrapping_add(1));
        let rec = MB_JLOG + 0x100 * (n % 15);
        let quad = c.g[A2][0] as u32;
        let mut at = rec;
        for v in 0..4u32 {
            for w in [0u32, 1, 2, 4, 5, 6, 7, 8, 9, 10, 11] {
                let word = c.bus.read32(quad.wrapping_add(0x30 * v + 4 * w));
                c.bus.write32(at, word);
                at += 4;
            }
        }
        let state = c.bus.read32(MB_RENDERER_F + MB_RENDERER_STATE);
        let tex = c.bus.read16(state + MB_STATE_TEXTURE) as u32;
        c.bus.write32(at, tex);
        fakes::fake_call(c, MB_DRAW_PRIMS_FN);
    }

    fn arm_meter(c: &mut Cpu) {
        arm_gate(c);
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s04::OVERRIDE_001E91F8),
            mb_get_pos,
            prev_cell(mb_get_pos),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s04::OVERRIDE_001E9220),
            mb_get_size,
            prev_cell(mb_get_size),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s04::OVERRIDE_001E9290),
            mb_get_scale,
            prev_cell(mb_get_scale),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s04::OVERRIDE_001F10F8),
            mb_align,
            prev_cell(mb_align),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s05::OVERRIDE_0021E750),
            mb_align_x,
            prev_cell(mb_align_x),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s05::OVERRIDE_0021E7A8),
            mb_align_y,
            prev_cell(mb_align_y),
        );
        hook(
            std::ptr::addr_of_mut!(ssx3_ee::s12::OVERRIDE_00391CB0),
            mb_draw_prims,
            prev_cell(mb_draw_prims),
        );
    }

    fn mb_setup(c: &mut Cpu, seed: u32) {
        let mut r = fakes::machine(c, seed, MAGIC as u64 ^ 0x0021_d1a0, 8);
        crate::difftest::elf_image(c);
        arm_meter(c);
        c.pc = 0x0021_d1a0;
        c.bus.write32(MB_JCOUNT, 0);
        let step = |r: &mut Rng, lo: f32, steps: u32, step: f32| {
            (lo + (r.next_u32() % steps) as f32 * step).to_bits()
        };
        // Sprites: id, v0, u0, u1, v1.
        for k in 0..4 {
            let s = MB_SPRITE + 0x20 * k;
            c.bus.write32(s, r.next_u32());
            for off in [0xc, 0x10, 0x14, 0x18] {
                c.bus.write32(s + off, r.f32(1.0));
            }
        }
        for style in 0..4 {
            for i in 0..3 {
                let p = MB_SPRITE + 0x20 * (r.next_u32() % 4);
                c.bus
                    .write32(MB_HUD + MB_HUD_SPRITES + 0xc * style + 4 * i, p);
            }
        }
        // Layout elements -1..4.
        for i in 0..6u32 {
            let e = MB_ELEMS - 0x24 + 0x24 * i;
            c.bus.write16(e, (r.next_u32() % 640) as u16);
            c.bus.write16(e + 2, (r.next_u32() % 448) as u16);
            c.bus.write16(e + 4, (1 + r.next_u32() % 64) as u16);
            let h = if r.next_u32() % 8 == 0 {
                -((r.next_u32() % 16) as i16)
            } else {
                (8 + r.next_u32() % 293) as i16
            };
            c.bus.write16(e + 6, h as u16);
            for off in [8, 0xc] {
                let s = step(&mut r, 0.25, 8, 0.25);
                c.bus.write32(e + off, s);
            }
            for off in [0x10, 0x14, 0x18, 0x1c] {
                c.bus.write32(e + off, r.f32(1.0));
            }
            c.bus.write8(e + MB_ELEM_HALIGN, (r.next_u32() % 4) as u8);
            c.bus.write8(e + MB_ELEM_VALIGN, (r.next_u32() % 4) as u8);
            c.bus.write8(e + MB_ELEM_BLEND, r.next_u32() as u8);
        }
        let seg_scale = step(&mut r, 0.5, 5, 0.25);
        c.bus.write32(MB_SEG, seg_scale);
        c.bus
            .write32(MB_SEG + 4, ((r.next_u32() % 7) as i32 - 1) as u32);
        for i in 0..4 {
            c.bus.write32(MB_COLOUR + 4 * i, r.f32(1.0));
        }
        // The renderer: render state and the vtable's DrawPrims.
        c.bus.write32(GAME_GP - MB_GP_RENDERER, MB_RENDERER_F);
        c.bus.write32(MB_RENDERER_F + MB_RENDERER_STATE, MB_STATE_F);
        c.bus.write32(MB_STATE_F + MB_STATE_FLAGS, r.next_u32());
        c.bus.write32(MB_RENDERER_F + MB_RENDERER_VPTR, MB_VT);
        let slot = MB_VT + 8 * MB_SLOT_DRAW_PRIMS;
        c.bus.write16(slot, ((r.next_u32() % 16) * 4) as u16);
        c.bus.write32(slot + 4, MB_DRAW_PRIMS_FN);
        // Arguments.
        let idx = (r.next_u32() % 6) as i32 - 1;
        c.g[A0][0] = MB_HUD as u64;
        c.g[A1][0] = MB_ELEMS as u64;
        c.g[A2][0] = (r.next_u32() & !0xff) as u64 | (idx as u8) as u64;
        c.g[A3][0] = (r.next_u32() % 4) as u64;
        c.g[T0][0] = MB_SEG as u64;
        c.g[T1][0] = MB_COLOUR as u64;
        c.g[T2][0] = (r.next_u32() % 4) as u64;
        c.g[T3][0] = if seed % 4 == 0 { 0 } else { MB_RECT as u64 };
        c.f[12] = if seed % 3 == 0 {
            0x3f80_0000
        } else {
            ((r.next_u32() % 1101) as f32 / 1000.0).to_bits()
        };
        c.f[13] = step(&mut r, 0.5, 7, 0.25);
        c.f[14] = step(&mut r, 0.5, 7, 0.25);
    }

    fn mb_map(_c: &mut Cpu, r: &[u64; 7]) -> fakes::Map {
        match r[0] as u32 {
            // The old body's `HUD_AlignElemPos` runs for real: its entry is not compared, the
            // alignment helpers it calls are.
            0x001f_10f8 => fakes::Map::Drop(0),
            // DrawPrims: the quad is a stack buffer (journalled by the fake), `f12`/`f13` are
            // whatever the alignment left.
            MB_DRAW_PRIMS_FN => fakes::Map::As([r[0], r[1], r[2], 0, r[4], 0, 0]),
            _ => fakes::Map::Keep,
        }
    }

    fn old_meter(c: &mut Cpu) {
        ssx3_ee::s05::f_0021d1a0__generated(c);
    }

    fn new_meter(c: &mut Cpu) {
        a_hud_draw_meter_bar(c);
    }

    /// The value core instead of the pointer-taking function: the rect it answers is stored
    /// (`x, y, w, h`) when the caller lent a pointer.
    fn new_meter_value(c: &mut Cpu) {
        let ra = c.g[RA][0];
        let bar = MeterBar {
            hud: arg(c, 0),
            elems: arg(c, 1),
            elem: c.g[A2][0] as u8 as i8,
            style: arg(c, 3),
            seg: arg(c, 4),
            colour: arg(c, 5),
            flags: arg64(c, 6),
            fill: farg(c, 0),
            scale_x: farg(c, 1),
            scale_y: farg(c, 2),
        };
        let rect_out = arg(c, 7);
        let r = hud_draw_meter_bar_value(c, &bar).map(|rect| {
            if rect_out != 0 {
                for (i, v) in rect.into_iter().enumerate() {
                    Addr(rect_out + 4 * i as u32).write_fpu(c, v);
                }
            }
        });
        done_void(c, ra, r);
    }

    /// `HUD_DrawMeterBar` against the generated body. The old side's getters run for real
    /// unrecorded (folded) and so does its `HUD_AlignElemPos` (entry dropped); the alignment
    /// helpers and `DrawPrims` are answered deterministically, and `DrawPrims` journals the
    /// quad's vertex words and the bound texture on every call, so the vertex set-up, the
    /// colour ints and the UV/position values are compared, not just the call arguments.
    ///
    /// Branches reached: element index -1..4 (the byte comes with junk upper bits), heights 8..300
    /// and negative (no texture: 0), random align/blend bytes and flags; fill exactly 1.0 on every
    /// third seed (full bar: bottom cap, `count` segments for count -1..5, top cap); other fills
    /// 0..1.1 (partial bar: bottom cap clipped or not, a segment crossing the fill line or the
    /// loop ending at the count, top cap clipped or not, the early returns); the rect pointer
    /// null on every fourth seed; an unwind at a random call (an alignment helper or a quad).
    /// Not reached: NaN/inf fills (the PS2 has none).
    #[test]
    fn hud_draw_meter_bar_boundary() {
        fakes::boundary_mapped(old_meter, new_meter, 300, &mb_setup, mb_map, &[]);
    }

    /// The same, through `hud_draw_meter_bar_value` (the rect as a value, stored by the test
    /// adapter): the owned rect equals what the old body wrote to its out-pointer.
    #[test]
    fn hud_draw_meter_bar_value_boundary() {
        fakes::boundary_mapped(old_meter, new_meter_value, 300, &mb_setup, mb_map, &[]);
    }
}

/// `ComputerActorRider_CruiseApproachJump` against its generated twin. The old twin runs the real
/// `FindJumpMarker`, `GetSteerTarget` and `ComputeSteer`; the typed body calls their owned cores,
/// so those three old call records (0x10b980, 0x100610, 0x100348) are folded away (gated fakes
/// pop the entry and run the real body) and everything they call stays compared (the marker query and the point-at-distance call are gated fakes that
/// journal their arguments into RAM, the motion object's two virtual slots are boundary fakes,
/// `Math_Atan` runs real). `CruiseFollowPath`, `PlanAirTricks` and `CrouchAndBoost` are gated
/// fakes that journal their argument registers.
///
/// Branches reached: no marker (count 0, negative, or no type 0x10 record: back to cruising);
/// a marker with the rider below it or not (start before / after the rider's distance), the
/// rider high (20000, 10000) or low, the stick packing, velocity length under, inside and over
/// the speed band (crouch and boost, nothing, slow-down bits), every flag-bit pattern for the
/// air-trick arguments; a virtual call of `ComputeSteer` that unwinds. Not reached: `|steer| >=
/// 1` (the real `ComputeSteer` clamps to 0.98).
#[cfg(test)]
mod approach_jump_tests {
    use super::*;
    const CAJ_RIDER_VELOCITY: u32 = 0x1e0;
    const CAJ_RIDER_HEIGHT: u32 = 0x4c8;
    use crate::difftest::fakes::{self, FAKE, Map, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, GAME_GP, Rng, elf_image, fill, put_words};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, RA, T0, V0};
    use ssx3_ee_rt::cpu::sx;
    use std::ptr::addr_of_mut;

    const GATE: u32 = DATA + 0x4a40;
    const MAGIC: u32 = 0x5e43_0c01;
    const JOURNAL: u32 = DATA + 0x7_0000;
    const ME: u32 = DATA + 0x8_0000;
    const RIDER: u32 = DATA + 0x9_0000;
    const PAD: u32 = DATA + 0xa_0000;
    const TRACK: u32 = DATA + 0xb_0000;
    const VT_TRACK: u32 = DATA + 0xb_1000;
    const MARKERS: u32 = DATA + 0xb_2000;
    const COUNT: u32 = DATA + 0xb_2400;
    const POINT: u32 = DATA + 0xb_2410;
    const VT_MOTION: u32 = DATA + 0xc_0000;
    const QUERY_FN: u32 = 0x0014_06c0;

    fn answer(c: &mut Cpu, v: u32) {
        c.g[V0][0] = sx(v);
        c.pc = c.g[RA][0] as u32;
    }

    fn journal(c: &mut Cpu, slot: u32, words: &[u64]) {
        for (i, w) in words.iter().enumerate() {
            c.bus.write64(JOURNAL + 0x40 * slot + 8 * i as u32, *w);
        }
    }

    fn fake_query(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_query),
                ssx3_ee::s01::f_001406c0__generated,
            );
        }
        let buf = c.g[A1][0] as u32;
        for i in 0..48u32 {
            let w = c.bus.read32(MARKERS + 4 * i);
            c.bus.write32(buf + 4 * i, w);
        }
        let regs = [c.f[12] as u64, c.f[13] as u64, c.g[A2][0], c.g[A0][0]];
        journal(c, 0, &regs);
        let n = c.bus.read32(COUNT);
        answer(c, n);
    }

    fn fake_point_at(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_point_at),
                ssx3_ee::s07::f_0026ab20__generated,
            );
        }
        let out = c.g[A0][0] as u32;
        let w = [
            c.f[12],
            c.bus.read32(POINT),
            c.bus.read32(POINT + 4),
            c.bus.read32(POINT + 8),
        ];
        put_words(c, out, &w);
        let regs = [c.f[12] as u64, c.g[A1][0], c.g[A2][0]];
        journal(c, 1, &regs);
        answer(c, 0);
    }

    fn fake_follow(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_follow),
                ssx3_ee::s00::f_00100680__generated,
            );
        }
        let regs = [c.g[A0][0], c.g[A1][0]];
        journal(c, 2, &regs);
        answer(c, 0);
    }

    fn fake_plan(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c, prev_cell(fake_plan), ssx3_ee::s00::f_0010bfa8__generated);
        }
        let regs = [c.g[A0][0], c.g[A1][0], c.g[A2][0], c.g[A3][0], c.g[T0][0]];
        journal(c, 3, &regs);
        answer(c, 0);
    }

    fn fake_crouch(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_crouch),
                ssx3_ee::s00::f_0010c140__generated,
            );
        }
        let regs = [c.g[A0][0], c.g[A1][0]];
        journal(c, 4, &regs);
        answer(c, 0);
    }

    fn arm(c: &mut Cpu) {
        hook(
            addr_of_mut!(ssx3_ee::s01::OVERRIDE_001406C0),
            fake_query,
            prev_cell(fake_query),
        );
        hook(
            addr_of_mut!(ssx3_ee::s07::OVERRIDE_0026AB20),
            fake_point_at,
            prev_cell(fake_point_at),
        );
        hook(
            addr_of_mut!(ssx3_ee::s00::OVERRIDE_00100680),
            fake_follow,
            prev_cell(fake_follow),
        );
        hook(
            addr_of_mut!(ssx3_ee::s00::OVERRIDE_0010BFA8),
            fake_plan,
            prev_cell(fake_plan),
        );
        hook(
            addr_of_mut!(ssx3_ee::s00::OVERRIDE_0010C140),
            fake_crouch,
            prev_cell(fake_crouch),
        );
        for (slot, f) in [
            (
                addr_of_mut!(ssx3_ee::s00::OVERRIDE_0010B980),
                fake_find_jump_marker as fn(&mut Cpu),
            ),
            (
                addr_of_mut!(ssx3_ee::s00::OVERRIDE_00100610),
                fake_get_steer_target,
            ),
            (
                addr_of_mut!(ssx3_ee::s00::OVERRIDE_00100348),
                fake_compute_steer,
            ),
        ] {
            hook(slot, f, prev_cell(f));
        }
        c.bus.write32(GATE, MAGIC);
    }

    /// Callees that take no float: their stale `f12`/`f13` are register residue, not compared.
    fn keep(_c: &mut Cpu, r: &[u64; 7]) -> Map {
        match r[0] as u32 {
            0x0010_bfa8 | 0x0010_c140 | 0x0010_c0a8 | 0x0011_2a50 | 0x0010_0680 => {
                Map::As([r[0], r[1], r[2], r[3], r[4], 0, 0])
            }
            _ => Map::Keep,
        }
    }

    /// The producers the typed side folds into Rust: pop the entry the trace recorded for the
    /// call and run the real body (its own callees stay recorded).
    fn fake_find_jump_marker(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_find_jump_marker),
                ssx3_ee::s00::f_0010b980__generated,
            );
        }
        let _ = ssx3_ee_rt::prof::trace::pop_last();
        ssx3_ee::s00::f_0010b980__generated(c);
    }

    fn fake_get_steer_target(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_get_steer_target),
                ssx3_ee::s00::f_00100610__generated,
            );
        }
        let _ = ssx3_ee_rt::prof::trace::pop_last();
        ssx3_ee::s00::f_00100610__generated(c);
    }

    fn fake_compute_steer(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(
                c,
                prev_cell(fake_compute_steer),
                ssx3_ee::s00::f_00100348__generated,
            );
        }
        let _ = ssx3_ee_rt::prof::trace::pop_last();
        ssx3_ee::s00::f_00100348__generated(c);
    }

    fn old_approach(c: &mut Cpu) {
        ssx3_ee::s00::f_001009e0__generated(c);
    }

    fn new_approach(c: &mut Cpu) {
        a_computer_actor_rider_cruise_approach_jump(c);
    }

    fn put_f32s(c: &mut Cpu, a: u32, v: [f32; 4]) {
        put_words(c, a, &v.map(f32::to_bits));
    }

    fn pick<T: Copy>(r: &mut Rng, v: &[T]) -> T {
        v[r.next_u32() as usize % v.len()]
    }

    #[test]
    fn computer_actor_rider_cruise_approach_jump_boundary() {
        fakes::boundary_mapped(
            old_approach,
            new_approach,
            300,
            &|c, seed| {
                elf_image(c);
                let mut r = fakes::machine(c, seed, 0x0010_09e0, 2);
                c.pc = 0x0010_09e0;
                // The boundary fakes answer a hashed pointer into the first 0x40000 bytes of the
                // test data: random quads for the two virtual slots to return.
                fill(c, &mut r, DATA, 0x1_0000);
                fill(c, &mut r, ME + 0xd00, 0x100);
                fill(c, &mut r, PAD, 4);
                for off in [0u32, 0x40, 0x80, 0xc0, 0x100] {
                    put_words(c, JOURNAL + off, &[0; 8]);
                }
                c.g[A0][0] = sx(ME);
                c.g[A1][0] = sx(PAD);
                c.bus.write32(ME + CAJ_AI_RIDER, RIDER);
                // The rider: steering inputs, the up axis (z positive or not), the motion object
                // with its two virtual slots, the track and the track position.
                for off in [0x110u32, 0x490, 0x4b0] {
                    let v = [
                        f32::from_bits(r.f32(2.0)),
                        f32::from_bits(r.f32(2.0)),
                        0.0,
                        0.0,
                    ];
                    put_f32s(c, RIDER + off, v);
                }
                c.bus.write32(RIDER + 0x6c0, VT_MOTION);
                for (slot, f) in [(0x10u32, FAKE), (0x28, FAKE + 0x10)] {
                    let delta = (r.next_u32() as i16 as i32 & !3) as u16;
                    c.bus.write16(VT_MOTION + slot, delta);
                    c.bus.write32(VT_MOTION + slot + 4, f);
                }
                let up_z = if seed % 3 == 0 {
                    1.0
                } else {
                    -f32::from_bits(r.f32(1.0))
                };
                put_f32s(
                    c,
                    RIDER + 0x1c0,
                    [
                        f32::from_bits(r.f32(2.0)),
                        f32::from_bits(r.f32(2.0)),
                        up_z,
                        0.0,
                    ],
                );
                let speed = pick(
                    &mut r,
                    &[0.0f32, 10.0, 100.0, 150.0, 200.0, 250.0, 300.0, 400.0],
                );
                put_f32s(c, RIDER + CAJ_RIDER_VELOCITY, [speed, 0.0, 0.0, 0.0]);
                let dist = pick(&mut r, &[0.0f32, 50.0, 100.0, -10.0, 300.0]);
                c.bus.write32(RIDER + 0x4c0, r.f32(100.0));
                c.bus.write32(RIDER + 0x4c4, dist.to_bits());
                let height = pick(&mut r, &[5.0f32, 20000.0, 9999.0, 10000.0, -3.0]);
                c.bus.write32(RIDER + CAJ_RIDER_HEIGHT, height.to_bits());
                c.bus.write32(RIDER + 0xab8, TRACK);
                c.bus.write32(TRACK + 0x34, VT_TRACK);
                let delta = (r.next_u32() as i16 as i32 & !3) as u16;
                c.bus.write16(VT_TRACK + 8, delta);
                c.bus.write32(VT_TRACK + 0xc, QUERY_FN);
                c.bus.write32(
                    COUNT,
                    pick(&mut r, &[0u32, 0xffff_ffff, 1, 2, 3, 5, 12, 12]),
                );
                for i in 0..12u32 {
                    let ty = pick(&mut r, &[0x10u32, 0x10, 0, 1, 2, 0x10]);
                    let flags = (r.next_u32() % 300) << 4 | r.next_u32() & 0xf;
                    let start = pick(&mut r, &[0.0f32, 40.0, 100.0, 200.0, -5.0, 60.0, 50.0]);
                    c.bus.write32(MARKERS + 16 * i, ty);
                    c.bus.write32(MARKERS + 16 * i + 4, flags);
                    c.bus.write32(MARKERS + 16 * i + 8, start.to_bits());
                    c.bus.write32(MARKERS + 16 * i + 12, r.f32(300.0));
                }
                for i in 0..3 {
                    let w = r.f32(100.0);
                    c.bus.write32(POINT + 4 * i, w);
                }
                // The `.lit4` speed unit `FindJumpMarker` scales the marker speed with.
                c.bus.write32(GAME_GP - 0x7e08, 1.0f32.to_bits());
                arm(c);
                // Half of the seeds: the `_vb$6cRider` word is a live typed word (after every raw
                // write).
                if (seed / 2) % 2 == 1 {
                    ssx3_game_base::vbase::adopt_vbase(c, ME + CAJ_AI_RIDER);
                }
            },
            keep,
            &[],
        );
    }
}

/// `Rider_ProbeRail` against its generated twin, on the old test's fixture: the probe node and
/// rotation (identity or random), the offset, the blend, the short-far flag, a target near / at
/// mid range / far from the probe point, a direction parallel to the probe or not, and an overlap
/// list with one plain rail whose mask passes or not, or with none. The overlap query is real on
/// both sides (its calls are compared; the typed side lends a different scratch frame, which the
/// RAM comparison skips). Branches: the first hit, parallel, no rail in the list, a rail beyond
/// the near radius, a rail within it.
#[cfg(test)]
mod probe_rail_tests {
    use super::*;
    const PR_PATH: u32 = 0x780;
    const PR_NODE: u32 = 0x8a0;
    const PR_OFFSET: u32 = 0x9d0;
    const PR_BLEND: u32 = 0x25c;
    const PR_SHORT: u32 = 0x330;
    const PR_OVERLAP: u32 = 0x860;
    use crate::difftest::fakes;
    use crate::difftest::{DATA, elf_image, put_vec};
    use crate::ssx3_ee;
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, V0};
    use ssx3_ee_rt::cpu::sx;

    const RESULT: u32 = DATA + 0x7_0000;
    const GATE: u32 = DATA + 0x4b00;
    const MAGIC: u32 = 0x5e43_0c04;

    /// The rail search the typed side runs through its owned core: pop the entry the trace
    /// recorded for the old side's call and run the real body (its callees stay recorded).
    fn fold_nearest_rail(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fakes::fall_back(
                c,
                fakes::prev_cell(fold_nearest_rail),
                ssx3_ee::s11::f_00334680__generated,
            );
        }
        let _ = ssx3_ee_rt::prof::trace::pop_last();
        ssx3_ee::s11::f_00334680__generated(c);
    }

    fn old_probe(c: &mut Cpu) {
        ssx3_ee::s00::f_001086b8__generated(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn new_probe(c: &mut Cpu) {
        a_rider_probe_rail(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    #[test]
    fn rider_probe_rail_boundary() {
        fakes::boundary(old_probe, new_probe, 300, &|c, seed| {
            elf_image(c);
            let mut r = fakes::machine(c, seed, 0x1086_b8, 0);
            let me = DATA + 0x1000;
            let path = DATA + 0x3000;
            let nodes = DATA + 0x3100;
            let list = DATA + 0x4000;
            let rail = DATA + 0x5000;
            let rail_flags = DATA + 0x5200;
            let target = DATA + 0x7000;
            let dir = DATA + 0x7100;
            c.bus.write64(RESULT, 0);
            fakes::hook(
                std::ptr::addr_of_mut!(ssx3_ee::s11::OVERRIDE_00334680),
                fold_nearest_rail,
                fakes::prev_cell(fold_nearest_rail),
            );
            c.bus.write32(GATE, MAGIC);
            c.bus.write32(me + PR_PATH, path);
            c.bus.write32(path + 0x2c, nodes);
            c.note_block(nodes, 4 * 0x20);
            let node = r.next_u32() % 4;
            c.bus.write32(me + PR_NODE, node);
            let identity = seed % 5 == 0;
            let mut node_pos = [0f32; 3];
            for i in 0..4 {
                let p = [r.f32(100.0), r.f32(100.0), r.f32(100.0)];
                if i == node {
                    node_pos = p.map(f32::from_bits);
                }
                put_vec(c, nodes + 0x20 * i, [p[0], p[1], p[2], 0]);
                let q = if identity {
                    [0, 0, 0, 1.0f32.to_bits()]
                } else {
                    [r.f32(0.7), r.f32(0.7), r.f32(0.7), r.f32(1.0)]
                };
                put_vec(c, nodes + 0x20 * i + 0x10, q);
            }
            let off = [r.f32(5.0), r.f32(5.0), r.f32(5.0)];
            put_vec(c, me + PR_OFFSET, [off[0], off[1], off[2], 0]);
            c.bus
                .write32(me + PR_BLEND, (f32::from_bits(r.f32(0.5)) + 0.5).to_bits());
            c.bus.write32(me + PR_SHORT, r.next_u32() & 1);
            // The target: near the probe point, mid range, or far.
            let spread = [8.0f32, 60.0, 400.0][(seed / 5 % 3) as usize];
            let t: Vec<u32> = (0..3)
                .map(|i| {
                    let d = f32::from_bits(r.f32(spread));
                    (node_pos[i] + f32::from_bits(off[i]) + d).to_bits()
                })
                .collect();
            put_vec(c, target, [t[0], t[1], t[2], 0]);
            let d = if identity && seed % 2 == 0 {
                [1.0f32.to_bits(), 0, 0, 0]
            } else {
                [r.f32(1.0), r.f32(1.0), r.f32(1.0), 0]
            };
            put_vec(c, dir, d);
            // The overlap list: one plain rail (type 1) or none.
            c.bus.write32(me + PR_OVERLAP, list);
            c.bus.write32(list + 0x210, (seed % 7 != 0) as u32);
            c.bus.write32(list + 0x214, rail);
            c.bus.write32(rail + 8, 1);
            c.bus.write32(rail + 0x68, rail_flags);
            c.bus.write32(rail_flags + 0x1c, (seed % 11 != 5) as u32);
            c.bus.write32(rail_flags + 0x28, r.next_u32());
            for off in [0x6c, 0x70, 0x74] {
                c.bus.write32(rail + off, (-1.0e4f32).to_bits());
            }
            for off in [0x78, 0x7c, 0x80] {
                c.bus.write32(rail + off, 1.0e4f32.to_bits());
            }
            for i in 0..4 {
                let w = if i == 3 { 1.0f32.to_bits() } else { 0 };
                let base = if i == 3 { node_pos } else { [0.0; 3] };
                let v: Vec<u32> = (0..3)
                    .map(|k| (base[k] + f32::from_bits(r.f32(50.0))).to_bits())
                    .collect();
                put_vec(c, rail + 0x10 + 0x10 * i, [v[0], v[1], v[2], w]);
            }
            // Half of the seeds: the skeleton is a live typed array (after every raw write).
            if (seed / 2) % 2 == 1 {
                c.array::<ssx3_game_animation::animmodel::SkelPoses>(nodes);
            }
            c.g[A0][0] = sx(me);
            c.g[A1][0] = sx(target);
            c.g[A2][0] = sx(dir);
            c.pc = 0x0010_86b8;
        });
    }
}

/// `StreamFile_ReleaseChunk` against the generated body (n47), the old side's
/// `StreamFile_Validate` folded and every other callee faked (compared by arguments).
///
/// Branches reached: null handle; a block without the signature; a high-bit handle; the chunk
/// below the buffer start, above `end - 8` (both exact edges) and inside; already released;
/// the reader not stalled (state 0 and 1: no change, no read) and stalled (state 2: set to 1,
/// next read issued with the normal size, or the low-water size when the flag is set).
#[cfg(test)]
mod release_chunk_tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook, prev_cell};
    use crate::difftest::{DATA, Rng};
    use crate::ssx3_ee;
    use std::ptr::addr_of_mut;

    /// Gate word, magic and fixture block (inside `DATA + 0x174_0000 .. + 0x178_0000`).
    const GATE: u32 = DATA + 0x4e80;
    const MAGIC: u32 = 0x5e47_f202;
    const F: u32 = DATA + 0x174_0000 + 0x3_4000;
    const ENTRY: u32 = 0x003e_13e8;
    const STREAM: u32 = F;
    const CHANNEL: u32 = F + 0x400;
    const BUFFER: u32 = F + 0x1000;
    const BUFFER_BYTES: u32 = 0x400;
    const SIGNATURE: u32 = 0x4d52_5453;
    const RESULT: u32 = F + 0x800;

    macro_rules! release_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident |$c:ident| $body:expr;)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c, prev_cell($name), ssx3_ee::$shard::$gen);
                    }
                    $body
                }
            )*

            fn arm(c: &mut Cpu) {
                static ONCE: std::sync::Once = std::sync::Once::new();
                ONCE.call_once(|| {
                    $(
                        hook(
                            addr_of_mut!(ssx3_ee::$shard::$slot),
                            $name,
                            prev_cell($name),
                        );
                    )*
                });
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    release_fakes! {
        fake_validate s14 OVERRIDE_003DFBD0 f_003dfbd0__generated |c| fakes::fold(c, ssx3_ee::s14::f_003dfbd0__generated);
        fake_consume s14 OVERRIDE_003DFC48 f_003dfc48__generated |c| fakes::fake_call(c, 0x003d_fc48);
        fake_lock s14 OVERRIDE_003E5700 f_003e5700__generated |c| fakes::fake_call(c, 0x003e_5700);
        fake_unlock s14 OVERRIDE_003E5760 f_003e5760__generated |c| fakes::fake_call(c, 0x003e_5760);
        fake_issue_read s14 OVERRIDE_003E03D0 f_003e03d0__generated |c| fakes::fake_call(c, 0x003e_03d0);
    }

    fn setup(c: &mut Cpu, seed: u32) {
        let mut r: Rng = fakes::machine(c, seed, 0x5e47_f202_0000, 0);
        c.pc = ENTRY;
        arm(c);
        c.bus.write32(STREAM, SIGNATURE);
        c.bus.write32(STREAM + SF_BUFFER_START, BUFFER);
        c.bus.write32(STREAM + SF_BUFFER_END, BUFFER + BUFFER_BYTES);
        c.bus.write32(STREAM + SF_MUTEX, r.next_u32());
        let state = [0, 1, 2, 2, 2, 3][r.next_u32() as usize % 6];
        c.bus.write32(STREAM + SF_READ_STATE, state);
        c.bus
            .write32(STREAM + SF_READ_SIZE, 0x1000 + r.next_u32() % 0x1000);
        c.bus
            .write32(STREAM + SF_READ_SIZE_LOW, 0x100 + r.next_u32() % 0x100);
        c.bus.write32(STREAM + SF_LOW_WATER_HIT, r.next_u32() % 2);
        c.bus.write32(CHANNEL, STREAM);
        // The chunk: inside, below the start, at the exact upper edge (end - 8) or past it.
        let chunk = match seed % 7 {
            0 => BUFFER - 4 * (1 + r.next_u32() % 4),
            1 => BUFFER + BUFFER_BYTES - 8,
            2 => BUFFER + BUFFER_BYTES - 4,
            3 => BUFFER,
            _ => BUFFER + 4 * (r.next_u32() % ((BUFFER_BYTES - 8) / 4)),
        };
        if (BUFFER - 0x10..BUFFER + BUFFER_BYTES + 8).contains(&chunk) {
            let status = if seed % 5 == 4 {
                SF_CHUNK_RELEASED
            } else {
                r.next_u32() % 3
            };
            c.bus.write32(chunk + SF_CHUNK_STATUS, status);
            c.bus
                .write32(chunk + SF_CHUNK_BYTES, 8 + 4 * (r.next_u32() % 16));
        }
        let handle = match seed % 13 {
            5 => 0,
            8 => {
                c.bus.write32(STREAM, r.next_u32() | 1);
                CHANNEL as u64
            }
            11 => CHANNEL as u64 | 1 << 40,
            _ => CHANNEL as u64,
        };
        c.g[A0][0] = handle;
        // The chunk as a whole register, sign-extended as a pointer is.
        c.g[A1][0] = sx(chunk);
    }

    fn old(c: &mut Cpu) {
        ssx3_ee::s14::f_003e13e8__generated(c);
        c.bus.write32(RESULT, 1);
    }

    fn new(c: &mut Cpu) {
        a_stream_file_release_chunk(c);
        c.bus.write32(RESULT, 1);
    }

    #[test]
    fn stream_file_release_chunk_boundary() {
        fakes::boundary(old, new, 260, &setup);
    }
}
