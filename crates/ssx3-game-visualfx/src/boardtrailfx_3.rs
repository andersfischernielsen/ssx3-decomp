//! `boardtrailfx_3` (visual effects), native (`docs/plans/single-loop.md`, cluster n27, list
//! `list-n27-visualfx-boardtrailfx-3`): the cut-scene transition manager constructor/start
//! hooks/pause/force-on and the rider power-up trail reset/update.
//!
//! Guest objects, the transition manager's fields, the rider/model/skeleton trail state and the
//! gp-relative globals stay in guest RAM at their original addresses and layouts, reached through
//! the named offsets below; the power-up trail's `_vb$6cRider` word (`+0x0`) goes through `vbase`.
//! Calls into code that is still register-level stay whole-64-bit
//! `call_full` calls by address (the transition manager base constructor, `SaveViewport`, the
//! trail glow helpers and `Rider_GetMainState`); the force-on virtual draw entry resolves through
//! the app's viewport table and calls by address.
//!
//! Floats: the transition start-out/start-in arithmetic uses [`FpuF32`] in the old FPU operation
//! order (division/subtraction/multiplication and the PS2 total-order compare of speed against
//! zero in the trail update). The power-up trail vectors are Rust values computed with the VU0
//! `vmulx`/`vadd`/`vsub` operations ([`VuF32`]) in the old order; only the glow call's three-float
//! size and four-float colour records are lent (`scratch::lend`) to the glow helper, which reads
//! them through pointers. The trail history keeps the 60 Hz frame gate
//! (`frame60_due`/`frame60_ran`; a no-op at 60 Hz, identical to the generated twin there).
//!
//! Not reproduced on purpose: cycle charges, guest stack frames and saved registers, stale
//! argument registers of callees that ignore them, caller-saved FPU leftovers (`f0`..`f2` of the
//! vector scales and glow constants), the divider LO/HI leftovers of the cursor modulo, and the
//! incidental final `v0` of the void trail update, the VU0 `vf3`..`vf5` and `g[2]` leftovers of
//! the trail vectors, and the dead stack copies of the vector scratch. Kernel services: none.

use crate::abi::ret;
use crate::call::Unwound;
use crate::ps2f::{FpuF32, VuF32, add4, floats, sub4};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::{reg::*, sx};
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_animation::animmodel::{MODEL_SKEL, skel_matrix};
use ssx3_game_base::icall::{Args, Done, Out, adapt, icall};
use ssx3_game_base::lighting::HANDLER_PLAYER_LIGHTS;
use ssx3_game_base::race::read_rider;
use ssx3_game_base::race::rider_handler::{read_trick_boost_fx, with_trick_boost_fx};
use ssx3_game_base::scratch::lend;
use ssx3_game_base::vbase::vbase;

type R<T> = Result<T, Unwound>;

// --- Guest functions still called by address. --------------------------------------------------

const GAME_PROCESS_CTOR: u32 = 0x0035_4648;
const SAVE_VIEWPORT: u32 = 0x002e_aa28;
/// `cPlayerLights::BoardIsAdditive(lights, on)` (0x392de8; override name `FXTrail_SetFlagA4`).
const FX_TRAIL_SET_FLAG: u32 = 0x0039_2de8;
/// `cPlayerLights::AddDirectional(lights, colour, direction, ..)` (0x392d90; override name
/// `FXTrail_AddPoint`).
const FX_TRAIL_ADD: u32 = 0x0039_2d90;
const RIDER_GET_MAIN_STATE: u32 = 0x0011_fe98;

// --- Guest data, layouts and constants. --------------------------------------------------------

/// `cCutSceneTransitionMan` vtable installed by the constructor.
const CUT_SCENE_VTABLE: u32 = 0x0048_7f30;

/// `cCutSceneTransitionMan` fields.
const CUT_SCENE_VTABLE_OFF: u32 = 0x0c;
const CUT_SCENE_STATE: u32 = 0x10;
const CUT_SCENE_TIME: u32 = 0x14;
const CUT_SCENE_DUR: u32 = 0x18;
const CUT_SCENE_PAUSED: u32 = 0x1c;
const CUT_SCENE_RECT: u32 = 0x34;

/// `gp + 0x2a90`: the render/effect context the force-on call goes through.
const GP_EFFECT_CONTEXT: u32 = 0x2a90;
/// The app viewport/object word and its gcc 2.9x vtable entry (`delta`, `fn` at +4).
const APP_VIEWPORT_TABLE: u32 = 0x10d8;
const VIEWPORT_SLOT_DELTA: u32 = 0x148;
const VIEWPORT_SLOT_FN: u32 = 0x14c;

/// `gp + 0x1630`: the debug override that forces the power-up trail speed to 10.0.
const GP_TRAIL_OVERRIDE: u32 = 0x1630;

/// The 0x40-byte stride shift of the trail history slots.
const NODE_SHIFT: u32 = 6;

/// `cTrickBoostFX` fields (typed through `TrickBoostFx`; the raw offsets are the history-key address and
/// the fallback for a cursor past the three slots).
const TRAIL_COUNT: u32 = 0x0c;
const TRAIL_SLOTS: u32 = 0x20;

/// Vector scale constants (12, 70, 18) and the glow colour/size constants.
const SCALE_12: u32 = 0x4140_0000;
const SCALE_70: u32 = 0x428c_0000;
const SCALE_18: u32 = 0x4190_0000;
const GLOW_SIZE: u32 = 0x4000_0000;
const ONE_BITS: u32 = 0x3f80_0000;

// --- Helpers. ----------------------------------------------------------------------------------

#[inline]
fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.bus.read32(a)
}

#[inline]
fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.bus.write32(a, v);
}

#[inline]
fn rd_f32(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(c.bus.read32(a))
}

#[inline]
fn wr_f32(c: &mut Cpu, a: u32, v: FpuF32) {
    c.bus.write32(a, v.0);
}

/// Call `target` with whole 64-bit register arguments (`a0`..`a3`, `t0`..`t3`) and return its
/// whole 64-bit `v0`.
fn call_full(c: &mut Cpu, target: u32, regs: [u64; 8]) -> R<u64> {
    Ok(icall(c, target, &Args::whole(&regs))?.v0)
}

/// A VU0 quadword as four lanes.
type Quad = [VuF32; 4];

/// `vmulx`: every lane of `v` times the scale (the old `qmtc2`/`vmul.xyzw ..., vf3x`).
#[inline]
fn scale4(v: Quad, scale_bits: u32) -> Quad {
    v.map(|lane| lane * VuF32(scale_bits))
}

// --- cCutSceneTransitionMan_ctor (0x2ea670). ---------------------------------------------------

/// `cCutSceneTransitionMan_ctor(this, bucket)` (0x2ea670): run the base process constructor with
/// the whole `this`/`bucket` arguments, install vtable `0x487f30`, clear `+0x10` and `+0x1c`,
/// save the viewport and return the whole incoming `this`.
pub fn c_cut_scene_transition_man_ctor(c: &mut Cpu, this_full: u64, a1_full: u64) -> R<u64> {
    call_full(c, GAME_PROCESS_CTOR, [this_full, a1_full, 0, 0, 0, 0, 0, 0])?;
    let this = this_full as u32;
    wr32(c, this.wrapping_add(CUT_SCENE_STATE), 0);
    wr32(c, this.wrapping_add(CUT_SCENE_PAUSED), 0);
    wr32(c, this.wrapping_add(CUT_SCENE_VTABLE_OFF), CUT_SCENE_VTABLE);
    call_full(c, SAVE_VIEWPORT, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    Ok(this_full)
}

// --- cCutSceneTransitionMan_StartIn (0x2ea6b8). -----------------------------------------------

/// `cCutSceneTransitionMan_StartIn(this, dur)` (0x2ea6b8): state 1 returns at once; state 0 saves
/// the viewport and starts at time 0; state 2 scales the remaining fraction by the new duration;
/// state 3 scales the elapsed fraction by it; any other state just enters state 3. Returns the
/// old final `v0` (1 for state 1, otherwise 3).
pub fn c_cut_scene_transition_man_start_in(c: &mut Cpu, this_full: u64, dur: FpuF32) -> R<u64> {
    let this = this_full as u32;
    let state = rd32(c, this.wrapping_add(CUT_SCENE_STATE));
    if state == 1 {
        return Ok(1);
    }
    let result = match state {
        0 => {
            call_full(c, SAVE_VIEWPORT, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
            wr_f32(c, this.wrapping_add(CUT_SCENE_DUR), dur);
            wr32(c, this.wrapping_add(CUT_SCENE_TIME), 0);
            3
        }
        2 => {
            let t = rd_f32(c, this.wrapping_add(CUT_SCENE_TIME));
            let old_dur = rd_f32(c, this.wrapping_add(CUT_SCENE_DUR));
            let r = t.div(old_dur);
            wr_f32(c, this.wrapping_add(CUT_SCENE_DUR), dur);
            let new_t = (FpuF32::ONE - r) * dur;
            wr_f32(c, this.wrapping_add(CUT_SCENE_TIME), new_t);
            3
        }
        3 => {
            let t = rd_f32(c, this.wrapping_add(CUT_SCENE_TIME));
            let old_dur = rd_f32(c, this.wrapping_add(CUT_SCENE_DUR));
            let r = t.div(old_dur);
            wr_f32(c, this.wrapping_add(CUT_SCENE_DUR), dur);
            let new_t = r * dur;
            wr_f32(c, this.wrapping_add(CUT_SCENE_TIME), new_t);
            3
        }
        _ => 3,
    };
    wr32(c, this.wrapping_add(CUT_SCENE_STATE), 3);
    Ok(result)
}

// --- cCutSceneTransitionMan_StartOut (0x2ea780). ----------------------------------------------

/// `cCutSceneTransitionMan_StartOut(this, speed)` (0x2ea780): state 0 returns untouched; state 1
/// starts from time `speed` and value 0; states 2 and 3 rescale value/time by `speed`; every state
/// except 0 enters state 2. Returns the old final `v0` (2).
pub fn c_cut_scene_transition_man_start_out(c: &mut Cpu, this: u32, speed: FpuF32) -> u64 {
    let state = rd32(c, this.wrapping_add(CUT_SCENE_STATE));
    match state {
        0 => {}
        1 => {
            wr_f32(c, this.wrapping_add(CUT_SCENE_DUR), speed);
            wr32(c, this.wrapping_add(CUT_SCENE_TIME), 0);
            wr32(c, this.wrapping_add(CUT_SCENE_STATE), 2);
        }
        2 => {
            let value = rd_f32(c, this.wrapping_add(CUT_SCENE_TIME));
            let old_time = rd_f32(c, this.wrapping_add(CUT_SCENE_DUR));
            let r = value.div(old_time);
            wr_f32(c, this.wrapping_add(CUT_SCENE_DUR), speed);
            let new_value = r * speed;
            wr_f32(c, this.wrapping_add(CUT_SCENE_TIME), new_value);
            wr32(c, this.wrapping_add(CUT_SCENE_STATE), 2);
        }
        3 => {
            let value = rd_f32(c, this.wrapping_add(CUT_SCENE_TIME));
            let old_time = rd_f32(c, this.wrapping_add(CUT_SCENE_DUR));
            let r = value.div(old_time);
            wr_f32(c, this.wrapping_add(CUT_SCENE_DUR), speed);
            let new_value = (FpuF32::ONE - r) * speed;
            wr_f32(c, this.wrapping_add(CUT_SCENE_TIME), new_value);
            wr32(c, this.wrapping_add(CUT_SCENE_STATE), 2);
        }
        _ => {
            wr32(c, this.wrapping_add(CUT_SCENE_STATE), 2);
        }
    }
    2
}

// --- cCutSceneTransitionMan_ForceOn (0x2ea860). -----------------------------------------------

/// `cCutSceneTransitionMan_ForceOn(this)` (0x2ea860): save the viewport once when off, set state 1,
/// then call the app viewport object's `+0x148` virtual slot with `this+0x34`; returns the slot's
/// whole `v0`.
pub fn c_cut_scene_transition_man_force_on(c: &mut Cpu, this_full: u64) -> R<u64> {
    let this = this_full as u32;
    if rd32(c, this.wrapping_add(CUT_SCENE_STATE)) == 0 {
        call_full(c, SAVE_VIEWPORT, [this_full, 0, 0, 0, 0, 0, 0, 0])?;
    }
    let gp = c.g[GP][0] as u32;
    let app = rd32(c, gp.wrapping_add(GP_EFFECT_CONTEXT));
    wr32(c, this.wrapping_add(CUT_SCENE_STATE), 1);
    let a1 = sx(this.wrapping_add(CUT_SCENE_RECT));
    let table = rd32(c, app.wrapping_add(APP_VIEWPORT_TABLE));
    let delta = c.lh(table.wrapping_add(VIEWPORT_SLOT_DELTA)) as u32;
    let target = rd32(c, table.wrapping_add(VIEWPORT_SLOT_FN));
    let obj = sx(app.wrapping_add(delta)) as u64;
    call_full(c, target, [obj, a1, 0, 0, 0, 0, 0, 0])
}

// --- cCutSceneTransitionMan_SetPaused (0x2ea8b8). ---------------------------------------------

/// `cCutSceneTransitionMan_SetPaused(this, up)` (0x2ea8b8): while in a fade state (2 or 3) clear
/// the hold counter; otherwise increment it for any nonzero whole `up` register, or decrement a
/// positive count for zero. Returns the old final `v0`.
pub fn c_cut_scene_transition_man_set_paused(c: &mut Cpu, this: u32, up: u64) -> u64 {
    let state = rd32(c, this.wrapping_add(CUT_SCENE_STATE));
    if state == 2 || state == 3 {
        wr32(c, this.wrapping_add(CUT_SCENE_PAUSED), 0);
        return 1;
    }
    let count = rd32(c, this.wrapping_add(CUT_SCENE_PAUSED)) as i32;
    if up == 0 {
        let new = count.wrapping_sub(1) as u32;
        if count > 0 {
            wr32(c, this.wrapping_add(CUT_SCENE_PAUSED), new);
        }
        sx(new)
    } else {
        let new = count.wrapping_add(1) as u32;
        wr32(c, this.wrapping_add(CUT_SCENE_PAUSED), new);
        sx(new)
    }
}

// --- RiderBase_ResetPowerUpTrail (0x2eadc0). ---------------------------------------------------

/// `RiderBase_ResetPowerUpTrail(this)` (0x2eadc0): clear the trail cursor (`+0x10`) then count
/// (`+0xc`), preserving `v0`.
pub fn rider_base_reset_power_up_trail(c: &mut Cpu, this: u32) {
    with_trick_boost_fx(c, this, |t| {
        t.current_blur_buffer = 0;
        t.num_active_blur_buffers = 0;
    });
}

// --- RiderBase_UpdatePowerUpTrail (0x2eadd0). --------------------------------------------------

/// `RiderBase_UpdatePowerUpTrail(this)` (0x2eadd0): while the rider is fast (or the debug override
/// is set) update the glow helper and, in main state 1, rebuild the cross-section edges and the
/// three-slot history (at 60 Hz); otherwise clear the trail count.
pub fn rider_base_update_power_up_trail(c: &mut Cpu, this: u32, a3_full: u64) -> R<()> {
    let gp = c.g[GP][0] as u32;
    let override_on = rd32(c, gp.wrapping_add(GP_TRAIL_OVERRIDE)) != 0;
    // The part's `_vb$6cRider` word: nothing below rewrites it, so it is read once.
    let rider = vbase(c, this);
    let speed = if override_on {
        FpuF32::from_f32(10.0)
    } else {
        FpuF32(read_rider(c, rider, |r| r.power_up_trick_timer.to_bits()))
    };
    let has_speed = FpuF32::ZERO.lt(speed);
    if has_speed {
        // The handler's `cPlayerLights` (its methods are still called by address).
        let handler = read_rider(c, rider, |r| r.rider_handler);
        let lights = sx(handler.wrapping_add(HANDLER_PLAYER_LIGHTS));
        call_full(c, FX_TRAIL_SET_FLAG, [lights, 1, 0, 0, 0, 0, 0, 0])?;

        // The glow call reads its size (three floats, `+0`) and colour (four words, `+0x10`)
        // records through pointers: they are lent to it.
        lend(c, 0x20, |c, glow| -> R<()> {
            wr32(c, glow, GLOW_SIZE);
            wr32(c, glow.wrapping_add(4), GLOW_SIZE);
            wr32(c, glow.wrapping_add(8), GLOW_SIZE);
            wr32(c, glow.wrapping_add(0x10), 0);
            wr32(c, glow.wrapping_add(0x14), 0);
            wr32(c, glow.wrapping_add(0x18), ONE_BITS);
            wr32(c, glow.wrapping_add(0x1c), 0);
            let handler = read_rider(c, rider, |r| r.rider_handler);
            let lights = sx(handler.wrapping_add(HANDLER_PLAYER_LIGHTS));
            let color = sx(glow.wrapping_add(0x10));
            let size = sx(glow);
            call_full(c, FX_TRAIL_ADD, [lights, color, size, a3_full, 0, 0, 0, 0])?;
            Ok(())
        })?;
    }
    if !has_speed {
        with_trick_boost_fx(c, this, |t| t.num_active_blur_buffers = 0);
        return Ok(());
    }
    let state = call_full(c, RIDER_GET_MAIN_STATE, [sx(rider), 0, 0, 0, 0, 0, 0, 0])?;
    if state != 1 {
        with_trick_boost_fx(c, this, |t| t.num_active_blur_buffers = 0);
        return Ok(());
    }

    let key = this.wrapping_add(TRAIL_COUNT);
    let (count, cursor) = read_trick_boost_fx(c, this, |t| {
        (
            t.num_active_blur_buffers as u32,
            t.current_blur_buffer as u32,
        )
    });
    let history_due = ssx3_game_base::tick::frame60_due(c, key, count);
    let new_cursor = ((cursor.wrapping_add(2) as i32) % 3) as u32;
    let next_count = count.wrapping_add(1) as i32;
    let new_count = if (next_count as i64) < 4 {
        next_count as u32
    } else {
        3
    };
    if history_due {
        with_trick_boost_fx(c, this, |t| {
            t.num_active_blur_buffers = new_count as i32;
            t.current_blur_buffer = new_cursor as i32;
        });
        ssx3_game_base::tick::frame60_ran(c, key, new_count);
    }

    // A row of the rider's bone matrix (`cAnimModel::SkelMatrices`).
    let load_row = |c: &mut Cpu, at: usize| -> Quad {
        let (skel, bone) = read_rider(c, rider, |r| (r.anim_model, r.bone_board_child as u32));
        let m = skel_matrix(c, skel, MODEL_SKEL, bone).unwrap_or_else(|| {
            (c.hooks.fatal)(
                c,
                0x002e_add0,
                "RiderBase_UpdatePowerUpTrail: skeleton array missing or bone past its block",
            );
            [0; 16]
        });
        std::array::from_fn(|i| VuF32(m[at + i]))
    };
    let pos = load_row(c, 12);
    let fwd = load_row(c, 0);
    let side = load_row(c, 8);

    // edge0 = pos - side * 12, edge1 = pos + side * 12.
    let edge = sub4(pos, scale4(side, SCALE_12));
    with_trick_boost_fx(c, this, |t| t.connect_vert_left = floats(edge));
    let edge = add4(pos, scale4(side, SCALE_12));
    with_trick_boost_fx(c, this, |t| t.connect_vert_right = floats(edge));
    if !history_due {
        return Ok(());
    }
    // Store `q` as vertex `v` of the history slot at the cursor.
    let put_slot = |c: &mut Cpu, v: usize, q: Quad| {
        let cursor = read_trick_boost_fx(c, this, |t| t.current_blur_buffer as u32);
        if cursor < 3 {
            with_trick_boost_fx(c, this, |t| {
                t.position_buffer[cursor as usize][v] = floats(q)
            });
        } else {
            let s = this
                .wrapping_add(cursor.wrapping_shl(NODE_SHIFT))
                .wrapping_add(TRAIL_SLOTS + 0x10 * v as u32);
            for (i, lane) in q.iter().enumerate() {
                wr32(c, s.wrapping_add(4 * i as u32), lane.0);
            }
        }
    };

    // slot v0 = pos + fwd * 70 - side * 18
    let ahead = add4(pos, scale4(fwd, SCALE_70));
    put_slot(c, 0, sub4(ahead, scale4(side, SCALE_18)));
    // slot v1 = pos + fwd * 70 + side * 18
    let ahead = add4(pos, scale4(fwd, SCALE_70));
    put_slot(c, 1, add4(ahead, scale4(side, SCALE_18)));
    // slot v2 = pos - fwd * 70 + side * 18
    let behind = sub4(pos, scale4(fwd, SCALE_70));
    put_slot(c, 2, add4(behind, scale4(side, SCALE_18)));
    // slot v3 = pos - fwd * 70 - side * 18
    let behind = sub4(pos, scale4(fwd, SCALE_70));
    put_slot(c, 3, sub4(behind, scale4(side, SCALE_18)));
    Ok(())
}

// --- Adapters. ---------------------------------------------------------------------------------

fn done_u64(c: &mut Cpu, ra: u64, r: R<u64>) {
    if let Ok(v) = r {
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        ret(c);
    }
}

fn a_c_cut_scene_transition_man_ctor(c: &mut Cpu) {
    adapt(c, e_c_cut_scene_transition_man_ctor)
}

fn e_c_cut_scene_transition_man_ctor(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(c_cut_scene_transition_man_ctor(
        c,
        a.d(0),
        a.d(1),
    )?))
}

fn a_c_cut_scene_transition_man_start_in(c: &mut Cpu) {
    adapt(c, e_c_cut_scene_transition_man_start_in)
}

fn e_c_cut_scene_transition_man_start_in(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(c_cut_scene_transition_man_start_in(
        c,
        a.d(0),
        a.f(0),
    )?))
}

fn a_c_cut_scene_transition_man_start_out(c: &mut Cpu) {
    adapt(c, e_c_cut_scene_transition_man_start_out)
}

fn e_c_cut_scene_transition_man_start_out(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(c_cut_scene_transition_man_start_out(
        c,
        a.w(0),
        a.f(0),
    )))
}

fn a_c_cut_scene_transition_man_force_on(c: &mut Cpu) {
    adapt(c, e_c_cut_scene_transition_man_force_on)
}

fn e_c_cut_scene_transition_man_force_on(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(c_cut_scene_transition_man_force_on(c, a.d(0))?))
}

fn a_c_cut_scene_transition_man_set_paused(c: &mut Cpu) {
    adapt(c, e_c_cut_scene_transition_man_set_paused)
}

fn e_c_cut_scene_transition_man_set_paused(c: &mut Cpu, a: &Args) -> Done {
    Ok(Out::raw(c_cut_scene_transition_man_set_paused(
        c,
        a.w(0),
        a.d(1),
    )))
}

fn a_rider_base_reset_power_up_trail(c: &mut Cpu) {
    adapt(c, e_rider_base_reset_power_up_trail)
}

fn e_rider_base_reset_power_up_trail(c: &mut Cpu, a: &Args) -> Done {
    rider_base_reset_power_up_trail(c, a.w(0));
    Ok(Out::VOID)
}

fn a_rider_base_update_power_up_trail(c: &mut Cpu) {
    adapt(c, e_rider_base_update_power_up_trail)
}

fn e_rider_base_update_power_up_trail(c: &mut Cpu, a: &Args) -> Done {
    rider_base_update_power_up_trail(c, a.w(0), a.d(3))?;
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, adapter, name).
/// cCutSceneTransitionMan_ctor called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_c_cut_scene_transition_man_ctor(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002ea670;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_c_cut_scene_transition_man_ctor)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1]);
    }
    let _call = ssx3_game_base::ports::Direct::enter(
        AT,
        [
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_ee_rt::cpu::sx(x1),
            0,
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
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r =
            c_cut_scene_transition_man_ctor(c, ssx3_ee_rt::cpu::sx(x0), ssx3_ee_rt::cpu::sx(x1));
        done_u64(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// cCutSceneTransitionMan_StartIn called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_c_cut_scene_transition_man_start_in(
    c: &mut Cpu,
    x0: u32,
    f0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002ea6b8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_c_cut_scene_transition_man_start_in)
    {
        c.f[12] = f0;
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call = ssx3_game_base::ports::Direct::enter_f(
        AT,
        [ssx3_ee_rt::cpu::sx(x0), 0, 0, 0, 0, 0, 0, 0],
        [f0, 0, 0, 0],
    );
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.f[12] = f0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let r = c_cut_scene_transition_man_start_in(
            c,
            ssx3_ee_rt::cpu::sx(x0),
            ssx3_game_base::ps2f::FpuF32(f0),
        );
        done_u64(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// cCutSceneTransitionMan_StartOut called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_c_cut_scene_transition_man_start_out(
    c: &mut Cpu,
    x0: u32,
    f0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002ea780;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_c_cut_scene_transition_man_start_out)
    {
        c.f[12] = f0;
        return ssx3_game_base::call::gcall(c, AT, [x0]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter_f(AT, [x0 as u64, 0, 0, 0, 0, 0, 0, 0], [f0, 0, 0, 0]);
    // The argument registers `gcall` leaves, for register-level code below the callee.
    c.g[ssx3_ee_rt::cpu::reg::A0][0] = ssx3_ee_rt::cpu::sx(x0);
    c.g[ssx3_ee_rt::cpu::reg::A1][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A2][0] = 0;
    c.g[ssx3_ee_rt::cpu::reg::A3][0] = 0;
    c.f[12] = f0;
    c.g[ssx3_ee_rt::cpu::reg::RA][0] = ssx3_ee_rt::cpu::sx(ssx3_game_base::call::JOB_RA);
    c.pc = AT;
    #[allow(clippy::redundant_closure_call)]
    (|c: &mut Cpu| {
        let ra = c.g[RA][0];
        let v = c_cut_scene_transition_man_start_out(c, x0, ssx3_game_base::ps2f::FpuF32(f0));
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// cCutSceneTransitionMan_ForceOn called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_c_cut_scene_transition_man_force_on(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002ea860;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_c_cut_scene_transition_man_force_on)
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
        let r = c_cut_scene_transition_man_force_on(c, ssx3_ee_rt::cpu::sx(x0));
        done_u64(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// cCutSceneTransitionMan_SetPaused called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_c_cut_scene_transition_man_set_paused(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x002ea8b8;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_c_cut_scene_transition_man_set_paused)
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
        let v = c_cut_scene_transition_man_set_paused(c, x0, ssx3_ee_rt::cpu::sx(x1));
        c.g[V0][0] = v;
        c.g[RA][0] = ra;
        ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x002e_a670,
        a_c_cut_scene_transition_man_ctor,
        "cCutSceneTransitionMan_ctor",
    ),
    (
        0x002e_a6b8,
        a_c_cut_scene_transition_man_start_in,
        "cCutSceneTransitionMan_StartIn",
    ),
    (
        0x002e_a780,
        a_c_cut_scene_transition_man_start_out,
        "cCutSceneTransitionMan_StartOut",
    ),
    (
        0x002e_a860,
        a_c_cut_scene_transition_man_force_on,
        "cCutSceneTransitionMan_ForceOn",
    ),
    (
        0x002e_a8b8,
        a_c_cut_scene_transition_man_set_paused,
        "cCutSceneTransitionMan_SetPaused",
    ),
    (
        0x002e_adc0,
        a_rider_base_reset_power_up_trail,
        "RiderBase_ResetPowerUpTrail",
    ),
    (
        0x002e_add0,
        a_rider_base_update_power_up_trail,
        "RiderBase_UpdatePowerUpTrail",
    ),
];

// --- Tests. ------------------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, FAKE, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, fill};
    use ssx3_ee_rt::cpu::reg::{A0, A1, A2, A3, V0};
    use ssx3_game_base::vbase::adopt_vbase;

    /// This module's gate word and magic (`target/gate/native/n27/gates.tsv` row `boardtrailfx_3`).
    const GATE: u32 = DATA + 0x3d50;
    const MAGIC: u32 = 0x5e27_000d;
    const TRAIL_CURSOR: u32 = 0x10;

    // Private fixture range: DATA + 0x174_0000 .. DATA + 0x178_0000.
    const FIX: u32 = DATA + 0x174_0000;
    const RESULT: u32 = FIX;
    const CFG: u32 = FIX + 0x100;
    const JOURNAL: u32 = FIX + 0x300;
    const THIS: u32 = FIX + 0x1000;
    const RIDER: u32 = FIX + 0x2000;
    const RIDER_SPEED: u32 = 0x2ec;
    const RIDER_MODEL: u32 = 0x77c;
    const RIDER_SKELETON: u32 = 0x780;
    const RIDER_BONE: u32 = 0x8a4;
    const MODEL: u32 = FIX + 0x4000;
    const SKEL: u32 = FIX + 0x6000;
    const NODES: u32 = FIX + 0x7000;
    const APP: u32 = FIX + 0x9000;
    const VT: u32 = FIX + 0xb000;

    const CFG_BASE_RET: u32 = 0x00;
    const CFG_SAVE_RET: u32 = 0x08;
    const CFG_STATE: u32 = 0x10;
    const CFG_BASE_UNWIND: u32 = 0x20;
    const CFG_SAVE_UNWIND: u32 = 0x24;
    const CFG_STATE_UNWIND: u32 = 0x28;
    const CFG_FLAG_UNWIND: u32 = 0x2c;
    const CFG_ADD_UNWIND: u32 = 0x30;

    const ENTRY_CTOR: u32 = 0x002e_a670;
    const ENTRY_START_IN: u32 = 0x002e_a6b8;
    const ENTRY_START_OUT: u32 = 0x002e_a780;
    const ENTRY_FORCE_ON: u32 = 0x002e_a860;
    const ENTRY_SET_PAUSED: u32 = 0x002e_a8b8;
    const ENTRY_RESET: u32 = 0x002e_adc0;
    const ENTRY_UPDATE: u32 = 0x002e_add0;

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

    // --- Gated fakes. -------------------------------------------------------------------------

    fn fake_game_process_ctor(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        c.g[V0][0] = c.bus.read64(CFG + CFG_BASE_RET);
        c.pc = if c.bus.read32(CFG + CFG_BASE_UNWIND) != 0 {
            0xdead_0000
        } else {
            c.g[RA][0] as u32
        };
    }

    fn fake_save_viewport(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        c.g[V0][0] = c.bus.read64(CFG + CFG_SAVE_RET);
        c.pc = if c.bus.read32(CFG + CFG_SAVE_UNWIND) != 0 {
            0xdead_0000
        } else {
            c.g[RA][0] as u32
        };
    }

    fn fake_fx_trail_set_flag(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        c.g[V0][0] = 0;
        c.pc = if c.bus.read32(CFG + CFG_FLAG_UNWIND) != 0 {
            0xdead_0000
        } else {
            c.g[RA][0] as u32
        };
    }

    fn fake_fx_trail_add(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        let color = c.g[A1][0] as u32;
        let size = c.g[A2][0] as u32;
        for i in 0..3u32 {
            let w = c.bus.read32(size + 4 * i);
            c.bus.write32(JOURNAL + 4 * i, w);
        }
        for i in 0..4u32 {
            let w = c.bus.read32(color + 4 * i);
            c.bus.write32(JOURNAL + 0xc + 4 * i, w);
        }
        c.g[V0][0] = 0;
        c.pc = if c.bus.read32(CFG + CFG_ADD_UNWIND) != 0 {
            0xdead_0000
        } else {
            c.g[RA][0] as u32
        };
    }

    fn fake_rider_main_state(c: &mut Cpu) {
        if c.bus.read32(GATE) != MAGIC {
            return fall_back(c);
        }
        c.g[V0][0] = c.bus.read64(CFG + CFG_STATE);
        c.pc = if c.bus.read32(CFG + CFG_STATE_UNWIND) != 0 {
            0xdead_0000
        } else {
            c.g[RA][0] as u32
        };
    }

    fn arm() {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| {
            hook(0x0035_4648, fake_game_process_ctor);
            hook(0x002e_aa28, fake_save_viewport);
            hook(0x0039_2de8, fake_fx_trail_set_flag);
            hook(0x0039_2d90, fake_fx_trail_add);
            hook(0x0011_fe98, fake_rider_main_state);
        });
    }

    fn prepare(c: &mut Cpu, seed: u32, entry: u32) -> Rng {
        let r = fakes::machine(c, seed, MAGIC as u64 ^ entry as u64, 0);
        arm();
        c.pc = entry;
        c.bus.write32(GATE, MAGIC);
        for i in 0..0x40u32 {
            c.bus.write32(CFG + 4 * i, 0);
        }
        for i in 0..0x10u32 {
            c.bus.write32(JOURNAL + 4 * i, 0);
        }
        c.bus.write64(RESULT, 0);
        r
    }

    fn new_ctor(c: &mut Cpu) {
        a_c_cut_scene_transition_man_ctor(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn new_start_in(c: &mut Cpu) {
        a_c_cut_scene_transition_man_start_in(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn new_start_out(c: &mut Cpu) {
        a_c_cut_scene_transition_man_start_out(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn new_force_on(c: &mut Cpu) {
        a_c_cut_scene_transition_man_force_on(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn new_set_paused(c: &mut Cpu) {
        a_c_cut_scene_transition_man_set_paused(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn new_reset(c: &mut Cpu) {
        a_rider_base_reset_power_up_trail(c);
        let v = c.g[V0][0];
        c.bus.write64(RESULT, v);
    }

    fn new_update(c: &mut Cpu) {
        a_rider_base_update_power_up_trail(c);
    }

    // --- cCutSceneTransitionMan_ctor. ----------------------------------------------------------
    // Branches: straight-line body; unwind at the base constructor and at SaveViewport;
    // noncanonical whole `this`/`bucket` argument forwarding and the returned whole `this`.

    #[test]
    fn c_cut_scene_transition_man_ctor_boundary() {
        fakes::boundary(new_ctor, 36, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_CTOR);
            fill(c, &mut r, THIS, 0x40 / 4);
            put64(c, CFG + CFG_BASE_RET, full64(&mut r));
            put64(c, CFG + CFG_SAVE_RET, full64(&mut r));
            put32(c, CFG + CFG_BASE_UNWIND, (seed % 11 == 0) as u32);
            put32(c, CFG + CFG_SAVE_UNWIND, (seed % 11 == 1) as u32);
            c.g[A0][0] = high_bits(&mut r, seed) | THIS as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
            c.f[12] = r.edge_f32();
            c.f[13] = r.edge_f32();
        });
    }

    // --- cCutSceneTransitionMan_StartIn. -------------------------------------------------------
    // Branches: state 1 early return; state 0 viewport call; state 2 and 3 rescale with edge
    // float values (zero, denormal, negative, max); default (4, -1, 0x80000000, 0x7fffffff)
    // enters state 3; unwind at SaveViewport; whole `this` forwarding and the old final `v0`.

    #[test]
    fn c_cut_scene_transition_man_start_in_boundary() {
        fakes::boundary(new_start_in, 36, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_START_IN);
            fill(c, &mut r, THIS, 0x40 / 4);
            let state = [
                0u32,
                1,
                0,
                2,
                0,
                3,
                4,
                0,
                0xffff_ffff,
                0x8000_0000,
                0x7fff_ffff,
                0,
            ][(seed % 12) as usize];
            put32(c, THIS + CUT_SCENE_STATE, state);
            let edge = |r: &mut Rng, k: u32| match k % 7 {
                0 => 0,
                1 => 0x8000_0000,
                2 => ONE_BITS,
                3 => 0x4000_0000,
                4 => 0x7f7f_ffff,
                5 => 1,
                _ => r.edge_f32(),
            };
            put32(c, THIS + CUT_SCENE_TIME, edge(&mut r, (seed / 8) % 7));
            put32(c, THIS + CUT_SCENE_DUR, edge(&mut r, (seed / 3) % 7));
            put64(c, CFG + CFG_SAVE_RET, full64(&mut r));
            put32(c, CFG + CFG_SAVE_UNWIND, (seed % 13 == 0) as u32);
            c.g[A0][0] = high_bits(&mut r, seed) | THIS as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
            c.f[12] = edge(&mut r, (seed / 5) % 7);
            c.f[13] = r.edge_f32();
        });
    }

    // --- cCutSceneTransitionMan_StartOut. ------------------------------------------------------
    // Branches: state 0 early return; state 1 initial time/value; state 2 and 3 rescaled
    // time/value with edge float bits; default (4, -1, 0x80000000, 0x7fffffff) state 2 only.
    // No guest calls.

    #[test]
    fn c_cut_scene_transition_man_start_out_boundary() {
        fakes::boundary_mapped(
            new_start_out,
            36,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_START_OUT);
                fill(c, &mut r, THIS, 0x40 / 4);
                let state =
                    [0u32, 1, 2, 3, 4, 0xffff_ffff, 0x8000_0000, 0x7fff_ffff][(seed % 8) as usize];
                put32(c, THIS + CUT_SCENE_STATE, state);
                let edge = |r: &mut Rng, k: u32| match k % 7 {
                    0 => 0,
                    1 => 0x8000_0000,
                    2 => ONE_BITS,
                    3 => 0x4000_0000,
                    4 => 0x7f7f_ffff,
                    5 => 1,
                    _ => r.edge_f32(),
                };
                put32(c, THIS + CUT_SCENE_TIME, edge(&mut r, (seed / 8) % 7));
                put32(c, THIS + CUT_SCENE_DUR, edge(&mut r, (seed / 3) % 7));
                c.g[A0][0] = high_bits(&mut r, seed) | THIS as u64;
                c.f[12] = edge(&mut r, (seed / 5) % 7);
                c.f[13] = r.edge_f32();
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- cCutSceneTransitionMan_ForceOn. -------------------------------------------------------
    // Branches: state +0x10 zero (SaveViewport called) or nonzero (skipped); signed virtual slot
    // deltas 0, 4, -4, 0x7fff, 0x8000; unwind at SaveViewport; whole this and slot arguments plus
    // the virtual call's returned `v0`.

    #[test]
    fn c_cut_scene_transition_man_force_on_boundary() {
        fakes::boundary(new_force_on, 40, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_FORCE_ON);
            fill(c, &mut r, THIS, 0x80 / 4);
            fill(c, &mut r, APP, 0x1200 / 4);
            put32(
                c,
                THIS + CUT_SCENE_STATE,
                if (seed / 2) % 2 == 0 {
                    0
                } else {
                    1 + r.next_u32() % 4
                },
            );
            put32(c, APP + APP_VIEWPORT_TABLE, VT);
            let delta: u16 = match seed % 5 {
                0 => 0,
                1 => 4,
                2 => (-4i16) as u16,
                3 => 0x7fff,
                _ => 0x8000,
            };
            put16(c, VT + VIEWPORT_SLOT_DELTA, delta);
            put32(c, VT + VIEWPORT_SLOT_FN, FAKE);
            put32(c, GAME_GP + GP_EFFECT_CONTEXT, APP);
            put64(c, CFG + CFG_SAVE_RET, full64(&mut r));
            put32(c, CFG + CFG_SAVE_UNWIND, (seed % 17 == 0) as u32);
            c.g[A0][0] = high_bits(&mut r, seed) | THIS as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = full64(&mut r);
            c.f[12] = r.edge_f32();
            c.f[13] = r.edge_f32();
        });
    }

    // --- cCutSceneTransitionMan_SetPaused. -----------------------------------------------------
    // Branches: fade states 2/3 clear the hold counter; other states with zero `up` decrement a
    // positive count or leave a nonpositive count (returned `v0` still decremented); any nonzero
    // whole 64-bit `up` (including high-bit-only) increments. No guest calls.

    #[test]
    fn c_cut_scene_transition_man_set_paused_boundary() {
        fakes::boundary_mapped(
            new_set_paused,
            36,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_SET_PAUSED);
                fill(c, &mut r, THIS, 0x40 / 4);
                let state = [0u32, 1, 2, 3, 4, 0x8000_0000][(seed % 6) as usize];
                put32(c, THIS + CUT_SCENE_STATE, state);
                let count = [
                    0u32,
                    1,
                    5,
                    0xffff_ffff,
                    0xffff_fffe,
                    0x7fff_ffff,
                    0x8000_0000,
                ][((seed / 3) % 7) as usize];
                put32(c, THIS + CUT_SCENE_PAUSED, count);
                c.g[A0][0] = high_bits(&mut r, seed) | THIS as u64;
                let up = match seed % 6 {
                    0 => 0,
                    1 => 1,
                    2 => 0x1_0000_0000,
                    3 => 0xffff_ffff_0000_0000,
                    4 => u64::MAX,
                    _ => full64(&mut r),
                };
                c.g[A1][0] = up;
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- RiderBase_ResetPowerUpTrail. ----------------------------------------------------------
    // Straight-line leaf: clears the cursor then the count and preserves the incoming `v0`.
    // No guest calls.

    #[test]
    fn rider_base_reset_power_up_trail_boundary() {
        fakes::boundary_mapped(
            new_reset,
            16,
            &|c, seed| {
                let mut r = prepare(c, seed, ENTRY_RESET);
                fill(c, &mut r, THIS, 0x40 / 4);
                c.g[A0][0] = high_bits(&mut r, seed) | THIS as u64;
                c.g[A1][0] = full64(&mut r);
                c.g[A2][0] = full64(&mut r);
                c.g[A3][0] = full64(&mut r);
            },
            fakes::kernel_map,
            &[],
        );
    }

    // --- RiderBase_UpdatePowerUpTrail. ---------------------------------------------------------
    // Branches: debug override off/on; speed positive (zero, -0.0, negative, denormal, max,
    // finite) vs not; glow calls skipped/present; glow size/colour journaled; main state whole
    // 64-bit == 1 vs other (0, 2, -1, noncanonical high bit); count clamp below/above 4 and
    // negative counts; cursor 0..3 and -1 (signed modulo); trail history sampled, edges and all
    // four slots written; unwind at each of the three calls; half the seeds with a typed
    // `_vb$6cRider` word. Not reached: the >60 Hz history-hold
    // branch (boundary tests run at 60 Hz; the typed body keeps the old hand body's frame clock).

    #[test]
    fn rider_base_update_power_up_trail_boundary() {
        fakes::boundary(new_update, 48, &|c, seed| {
            let mut r = prepare(c, seed, ENTRY_UPDATE);
            fill(c, &mut r, THIS, 0x180 / 4);
            fill(c, &mut r, RIDER, 0x900 / 4);
            fill(c, &mut r, MODEL, 0x1000 / 4);
            fill(c, &mut r, SKEL, 0x40 / 4);
            for i in 0..(0x100u32 / 4) {
                let w = r.edge_f32();
                c.bus.write32(NODES + 4 * i, w);
            }
            put32(c, THIS, RIDER);
            let count = [
                0u32,
                1,
                2,
                3,
                4,
                0xffff_ffff,
                0xffff_fffe,
                0x7fff_ffff,
                0x8000_0000,
                r.next_u32(),
            ][((seed / 3) % 10) as usize];
            put32(c, THIS + TRAIL_COUNT, count);
            let cursor = [0u32, 1, 2, 3, 0xffff_ffff][((seed / 11) % 5) as usize];
            put32(c, THIS + TRAIL_CURSOR, cursor);
            let speed = match seed % 10 {
                0 => 0u32,
                1 => 0x8000_0000,
                2 => ONE_BITS,
                3 => 0x40a0_0000,
                4 => 0xbf80_0000,
                5 => 1,
                6 => 0x7f7f_ffff,
                7 => 0x7fc0_0000,
                8 => 0x4040_0000,
                _ => r.edge_f32(),
            };
            put32(c, RIDER + RIDER_SPEED, speed);
            put32(c, RIDER + RIDER_MODEL, MODEL);
            put32(c, RIDER + RIDER_SKELETON, SKEL);
            put32(c, RIDER + RIDER_BONE, (seed / 13) % 4);
            put32(c, SKEL + MODEL_SKEL, NODES);
            c.note_block(NODES, 0x100);
            let unwind_case = seed % 17;
            let override_on = unwind_case >= 13 || (seed / 7) % 3 == 0;
            put32(c, GAME_GP + GP_TRAIL_OVERRIDE, override_on as u32);
            match unwind_case {
                13 => put32(c, CFG + CFG_FLAG_UNWIND, 1),
                14 => put32(c, CFG + CFG_ADD_UNWIND, 1),
                15 => put32(c, CFG + CFG_STATE_UNWIND, 1),
                _ => {}
            }
            let state = match (seed / 5) % 7 {
                0 => 1u64,
                1 => 0,
                2 => 2,
                3 => u64::MAX,
                4 => 0x1_0000_0000 | 1,
                5 => 0xffff_ffff_0000_0001,
                _ => full64(&mut r),
            };
            put64(c, CFG + CFG_STATE, state);
            c.g[A0][0] = high_bits(&mut r, seed) | THIS as u64;
            c.g[A1][0] = full64(&mut r);
            c.g[A2][0] = full64(&mut r);
            c.g[A3][0] = if seed % 6 == 0 { 0 } else { full64(&mut r) };
            c.f[12] = r.edge_f32();
            c.f[13] = r.edge_f32();
            // Half the seeds: the part's `_vb$6cRider` word is a live typed word (after every
            // raw write).
            if (seed / 2) % 2 == 1 {
                adopt_vbase(c, THIS);
            }
        });
    }
}
