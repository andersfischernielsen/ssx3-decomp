//! `src/ai/rider.cpp`, native (cluster n7, list `list-n7-ai-rider-5`): `Rider_UpdateIdleLookAnim`,
//! `Rider_EmptyStanceHook`, `Rider_CreateFocusBox`, `Rider_HasRenderSlot`, `Rider_PlaceAtMarker`
//! and `Rider_ResetMotion`.
//!
//! The rider's named fields go through the typed `Rider` (`read_rider`, `with_rider`); its AI
//! object (`+0x6c0`, the `cBeing` base) stays raw, and the records the register-level code still
//! reads stay in guest RAM at their layout. State only these functions use (the heading,
//! the wrapped angles, the roll, the look candidates) is Rust values. Callees that are still
//! register-level are `gcall`s by address, with every argument register the old body left set
//! for them; the float registers the old body left set for a callee (`f12`) are set where the
//! old body set them (the idle look leaves the heading in `f12` for the later calls, as the
//! generated body does). The vectors `Rider_Place` reads (the marker's position and direction)
//! are lent guest memory (`scratch::lend`).
//!
//! Floats: FPU arithmetic (the heading from the velocity, the wrapped angle differences, the
//! clock) goes through [`FpuF32`] in the old instruction order; the velocity scale of
//! `Rider_ResetMotion` (VU0 `vmulx.xyzw`) through [`VuF32`], lane by lane.
//!
//! Tick rate (`ssx3_game_base::tick`): the idle clock adds the `.lit4` step (follows the rate by
//! itself); the 10 s cooldown before a rider is looked at again is `ticks_from_frames60(600)`
//! (exact at 60, as the hand-written port had it).
//!
//! Not reproduced on purpose: cycle charges, event delivery, the old frames' callee-saved
//! register and FPR saves, the velocity copies the old body parked on its stack (`sp+0..0x30`)
//! that no callee reads, FCC and VU0 register leftovers, and the argument registers the old
//! bodies left stale for callees that do not read them. `Rider_HasRenderSlot` compares the
//! callee's answer as a 32-bit value (the slot is an `int` getter). Kernel services: none.

use crate::abi::{arg, set_ret};
use crate::call::{Unwound, gcall};
use crate::ps2f::{self, FpuF32, VuF32};
use ssx3_ee_rt::Cpu;
use ssx3_ee_rt::cpu::reg::*;
use ssx3_ee_rt::funcs::GuestFn;
use ssx3_game_base::anim::{with_anim, with_sequence};
use ssx3_game_base::icall::{Args, Done, Out, adapt};
use ssx3_game_base::race::{Ai, GameCamera, GameModule};
use ssx3_game_base::race::{read_rider, with_rider};
use ssx3_game_base::scratch::lend;
use ssx3_game_base::tick;
use ssx3_game_base::view_man::view_camera;

type R<T> = Result<T, Unwound>;

/// Four VU lanes (x, y, z, w), as stored in a quadword.
type V4 = [VuF32; 4];

const NO_ARGS: [u32; 0] = [];

// --- Guest functions still called by address. ------------------------------------------------

/// `float Math_Atan(float)` (`f12` in, `f0` out).
const MATH_ATAN: u32 = 0x0031_c228;
/// `int Rand_NextGame()`.
const RAND_NEXT_GAME: u32 = 0x0031_7810;
/// `int AI_GetFrameCounter()`: the AI tick counter.
const AI_GET_FRAME_COUNTER: u32 = 0x0012_98c8;
/// `void WScriptMan_PostResetEvent(WScriptMan*)`.
const POST_RESET_EVENT: u32 = 0x0030_99f8;

// --- Guest data and struct offsets. ------------------------------------------------------------

/// The number of slots of the other riders (`Rider::relations`).
const SLOT_COUNT: usize = 6;
/// The rider's AI object (`+0x6c0`, left raw: the `cBeing` base; a pointer into it goes to a
/// callee): its `this` adjustment (`+0x38`, a halfword) and method (`+0x3c`).
const R_AI_OBJECT: u32 = 0x6c0;
const AI_DELTA: u32 = 0x38;
const AI_METHOD: u32 = 0x3c;
/// The marker (`sPathEntry`): position at `+8` (x, y, z), direction at `+0x14`.
const MARKER_POS: u32 = 0x8;
const MARKER_DIR: u32 = 0x14;

/// The world singleton (`gp - 0x848`) and what hangs off it.
const GP_WORLD: u32 = 0x848;
/// `world + 0x84` is the game module; its AI holds the focus manager
/// (`Rider_CreateFocusBox`).
const WORLD_GAME: u32 = 0x84;
/// `Rider_ResetMotion`'s chain from the game object: the view manager (`GameModule::view_man`)
/// -> `PlayerCamera[0]` (`view_camera`) -> its controller (`GameCamera::controller`) ->
/// `+0x14` (the receiver record: halfword `this` adjustment at `+0x18`, method at `+0x1c`).
#[cfg(test)]
const CHAIN_B: u32 = 0x4;
const CHAIN_D: u32 = 0x14;
const RECV_DELTA: u32 = 0x18;
const RECV_METHOD: u32 = 0x1c;
/// The renderer (`gp - 0x854`), its view record (`+0x10d8`), and the view's `this` adjustment
/// (`+0x390`, a halfword) and method (`+0x394`) that answer the current render tick.
const GP_RENDERER: u32 = 0x854;
const RENDERER_VIEW: u32 = 0x10d8;
const VIEW_DELTA: u32 = 0x390;
const VIEW_METHOD: u32 = 0x394;
/// The word at `gp + 0xce8`: the script manager `Rider_ResetMotion` posts the reset event to.
const GP_SCRIPT_MAN: u32 = 0xce8;

/// The start marker table and the debug name of the focus box allocation.
const MARKER_TABLE: u32 = 0x004d_33a0;
const FOCUS_BOX_NAME: u32 = 0x0045_7960;
/// The size of the focus box.
const FOCUS_BOX_SIZE: u32 = 0x10;

/// `.lit4` words (`gp - off`): the idle clock step (1/60), the heading constants (the `x == 0`
/// headings, then the half-turn added or subtracted), the look limits (60 and 135 degrees), the
/// turn wrap factors (`1 / 2pi`, `2pi`) and the glance limit (120 degrees) with its own copies of
/// the wrap factors.
const LIT_IDLE_STEP: u32 = 0x7b54;
const LIT_HEADING_NEG: u32 = 0x7b50;
const LIT_HEADING_POS: u32 = 0x7b4c;
const LIT_TURN_ADD: u32 = 0x7b48;
const LIT_TURN_SUB: u32 = 0x7b44;
const LIT_LOOK_NEAR: u32 = 0x7b40;
const LIT_LOOK_BEHIND: u32 = 0x7b3c;
const LIT_INV_TURN: u32 = 0x7b38;
const LIT_TURN: u32 = 0x7b34;
const LIT_GLANCE_LIMIT: u32 = 0x7b30;
const LIT_GLANCE_INV_TURN: u32 = 0x7b2c;
const LIT_GLANCE_TURN: u32 = 0x7b28;
/// The velocity scale of `Rider_ResetMotion` (1/833.33).
const LIT_RESET_SCALE: u32 = 0x7988;

/// 0.5, 1000.0 and -1.0 (as the old body built them in `at`).
const HALF: FpuF32 = FpuF32(0x3f00_0000);
const THOUSAND: FpuF32 = FpuF32(0x447a_0000);
const MINUS_ONE: FpuF32 = FpuF32(0xbf80_0000);

/// The animations of the look (over the shoulder, left/right by the side flag) and the glance.
const ANIM_LOOK_BEHIND: u32 = 0x13f;
const ANIM_LOOK_OTHER: u32 = 0x140;
const ANIM_LOOK_SAME: u32 = 0x141;
const ANIM_GLANCE_OTHER: u32 = 0x13c;
const ANIM_GLANCE_SAME: u32 = 0x13d;
/// The layer whose animation must be idle for the clock to run.
const IDLE_LAYER: u32 = 1;
/// The look roll (percent) and the 10 s cooldown (frames at 60 Hz).
const LOOK_PERCENT: u32 = 90;
const LOOK_COOLDOWN_FRAMES: u32 = 600;
/// The placement type `Rider_PlaceAtMarker` places with.
const PLACE_TYPE: u32 = 5;
/// The lent memory of `Rider_PlaceAtMarker`: the position (`+0`) and direction (`+0x10`) handed
/// to `Rider_Place`.
const PLACE_LENT: u32 = 0x20;
const FR_PLACE_POS: u32 = 0x00;
const FR_PLACE_DIR: u32 = 0x10;

// --- Helpers. ----------------------------------------------------------------------------------

fn rd32(c: &mut Cpu, a: u32) -> u32 {
    c.lw(a) as u32
}

fn wr32(c: &mut Cpu, a: u32, v: u32) {
    c.sw(a, v as u64);
}

fn rdf(c: &mut Cpu, a: u32) -> FpuF32 {
    FpuF32(rd32(c, a))
}

/// The sign-extended halfword at `a`, as a 32-bit value (a `this` adjustment).
fn rd16s(c: &mut Cpu, a: u32) -> u32 {
    c.lh(a) as u32
}

fn gp(c: &Cpu) -> u32 {
    c.g[GP][0] as u32
}

/// A `.lit4` constant at `gp - off`.
fn lit(c: &mut Cpu, off: u32) -> FpuF32 {
    let a = gp(c).wrapping_sub(off);
    rdf(c, a)
}

/// A word at `gp - off` (a singleton pointer).
fn gp_word(c: &mut Cpu, off: u32) -> u32 {
    let a = gp(c).wrapping_sub(off);
    rd32(c, a)
}

/// `vmulx.xyzw`: every lane times a scalar (the scalar's bits come from a GPR).
fn vscale(a: V4, s: VuF32) -> V4 {
    [a[0] * s, a[1] * s, a[2] * s, a[3] * s]
}

/// Finish a function that made calls: put the caller's return address back (nothing if a callee
/// unwound).
fn done_void(c: &mut Cpu, ra: u64, r: R<()>) {
    if r.is_ok() {
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

// --- Rider_UpdateIdleLookAnim. -----------------------------------------------------------------

/// The heading of the velocity row in `-pi..pi`: `atan(y / x)` (through `Math_Atan`, with `f12`
/// left holding the result for the later calls), a half turn added or subtracted for a negative
/// `x`; for `x == 0` the constant quarter turns (`y` itself when `y == 0`, and `f12` untouched).
fn heading_of(c: &mut Cpu, x: FpuF32, y: FpuF32) -> R<FpuF32> {
    if !x.eq_s(FpuF32::ZERO) {
        c.f[12] = y.div(x).0;
        gcall(c, MATH_ATAN, NO_ARGS)?;
        let mut h = FpuF32(c.f[0]);
        if x.lt(FpuF32::ZERO) {
            if FpuF32::ZERO.lt(y) {
                let half_turn = lit(c, LIT_TURN_ADD);
                h = h + half_turn;
            } else {
                let half_turn = lit(c, LIT_TURN_SUB);
                h = h - half_turn;
            }
        }
        c.f[12] = h.0;
        Ok(h)
    } else if y.eq_s(FpuF32::ZERO) {
        Ok(y)
    } else if FpuF32::ZERO.le(y) {
        Ok(lit(c, LIT_HEADING_POS))
    } else {
        Ok(lit(c, LIT_HEADING_NEG))
    }
}

/// `floor(diff * inv_turn + 0.5)` as a float: the truncating conversion corrected down for a
/// negative fraction (the whole turns to subtract from the angle difference).
fn whole_turns(diff: FpuF32, inv_turn: FpuF32) -> FpuF32 {
    let scaled = diff * inv_turn + HALF;
    let t = FpuF32::from_i32(scaled.to_i32());
    if scaled.lt(t) { t - FpuF32::ONE } else { t }
}

/// Start the look or glance animation `id` (blend -1) and clear the controller's blend source.
fn play_look(c: &mut Cpu, rider: u32, id: u32) -> R<()> {
    let anim = read_rider(c, rider, |r| r.rider_anim);
    ssx3_game_animation::anim_play::call_anim_controller_play_anim(c, anim, id, 0, MINUS_ONE.0)?;
    let anim = read_rider(c, rider, |r| r.rider_anim);
    with_anim(c, anim, |a| a.graft_mask = u64::MAX);
    Ok(())
}

/// One slot of the look loop: the animation to play when this rider is looked at (over 60
/// degrees off the heading, within 1000 units, present and visible, not looked at for the
/// cooldown), after stamping the slot and copying the look source into the controller.
fn look_at_slot(
    c: &mut Cpu,
    rider: u32,
    slot: usize,
    heading: FpuF32,
    cooldown: u32,
) -> R<Option<u32>> {
    let (present, visible, stamp) = read_rider(c, rider, |r| {
        let s = &r.relations[slot];
        (s.valid, s.aggressive, s.last_taunt_tick)
    });
    if present == 0 || visible == 0 {
        return Ok(None);
    }
    let ready_at = (stamp as u32).wrapping_add(cooldown);
    let now = gcall(c, AI_GET_FRAME_COUNTER, NO_ARGS)?;
    if (now as i32) < (ready_at as i32) {
        return Ok(None);
    }
    let angle = read_rider(c, rider, |r| FpuF32::from_f32(r.relations[slot].angle));
    let diff = angle - heading;
    let inv_turn = lit(c, LIT_INV_TURN);
    let turns = whole_turns(diff, inv_turn);
    let turn = lit(c, LIT_TURN);
    let dist = read_rider(c, rider, |r| FpuF32::from_f32(r.relations[slot].distance));
    let off = diff - turns * turn;
    if !dist.lt(THOUSAND) {
        return Ok(None);
    }
    let off_abs = off.abs();
    let near = lit(c, LIT_LOOK_NEAR);
    if !near.lt(off_abs) {
        return Ok(None);
    }
    let behind = lit(c, LIT_LOOK_BEHIND);
    let now = gcall(c, AI_GET_FRAME_COUNTER, NO_ARGS)?;
    let (anim, source) = with_rider(c, rider, |r| {
        r.relations[slot].last_taunt_tick = now as i32;
        (r.rider_anim, r.upper_body_bone_mask)
    });
    with_anim(c, anim, |a| a.graft_mask = source);
    if behind.lt(off_abs) {
        return Ok(Some(ANIM_LOOK_BEHIND));
    }
    let left = off.lt(FpuF32::ZERO);
    let side = read_rider(c, rider, |r| r.is_riding_fakie as u32);
    Ok(Some(if left as u32 != side {
        ANIM_LOOK_OTHER
    } else {
        ANIM_LOOK_SAME
    }))
}

/// One slot of the glance loop: the animation to play when the rider is present, within 1000
/// units and over 120 degrees off the heading (the controller's blend source is set from the
/// glance source first).
fn glance_at_slot(c: &mut Cpu, rider: u32, slot: usize, heading: FpuF32) -> R<Option<u32>> {
    let (present, angle) = read_rider(c, rider, |r| {
        let s = &r.relations[slot];
        (s.valid, FpuF32::from_f32(s.angle))
    });
    if present == 0 {
        return Ok(None);
    }
    let diff = angle - heading;
    let inv_turn = lit(c, LIT_GLANCE_INV_TURN);
    let turns = whole_turns(diff, inv_turn);
    let turn = lit(c, LIT_GLANCE_TURN);
    let dist = read_rider(c, rider, |r| FpuF32::from_f32(r.relations[slot].distance));
    let off = diff - turns * turn;
    if !dist.lt(THOUSAND) {
        return Ok(None);
    }
    let off_abs = off.abs();
    let limit = lit(c, LIT_GLANCE_LIMIT);
    if !limit.lt(off_abs) {
        return Ok(None);
    }
    let (anim, source, side) = read_rider(c, rider, |r| {
        (r.rider_anim, r.head_bone_mask, r.is_riding_fakie as u32)
    });
    with_anim(c, anim, |a| a.graft_mask = source);
    let left = off.lt(FpuF32::ZERO);
    Ok(Some(if left as u32 != side {
        ANIM_GLANCE_OTHER
    } else {
        ANIM_GLANCE_SAME
    }))
}

/// `void Rider_UpdateIdleLookAnim(Rider* rider)` (0x00115d48): while layer 1 of the animation
/// controller is idle, the rider's idle clock (`+0x35c`, one `.lit4` step a tick) runs; once it
/// reaches 1 s, each update: with a 90% roll, look at the first other rider (slots
/// `rider + 0x24 * i`) within 1000 units and more than 60 degrees off the heading that was not
/// looked at in the last 10 s (over the shoulder beyond 135 degrees, else left or right by the
/// side flag); otherwise (or when none qualifies) glance back at the first rider within 1000
/// units and more than 120 degrees off. Busy: the clock restarts. The second roll (`% 100 <
/// 100`) is always true; its call stays (the random state advances).
pub fn rider_update_idle_look_anim(c: &mut Cpu, rider: u32) -> R<()> {
    let anim = read_rider(c, rider, |r| r.rider_anim);
    if ssx3_game_animation::root_rotation::call_layer_anim_entry(c, anim, IDLE_LAYER)? != 0 {
        with_rider(c, rider, |r| r.proximity_action_delay = 0.0);
        return Ok(());
    }
    let step = lit(c, LIT_IDLE_STEP);
    let clock = with_rider(c, rider, |r| {
        let clock = FpuF32::from_f32(r.proximity_action_delay) + step;
        r.proximity_action_delay = clock.to_f32();
        clock
    });
    if clock.lt(FpuF32::ONE) {
        return Ok(());
    }

    let (x, y) = read_rider(c, rider, |r| {
        (
            FpuF32::from_f32(r.matrix[1][0]),
            FpuF32::from_f32(r.matrix[1][1]),
        )
    });
    let heading = heading_of(c, x, y)?;

    let roll = gcall(c, RAND_NEXT_GAME, NO_ARGS)? % 100;
    if roll < LOOK_PERCENT {
        let cooldown = tick::ticks_from_frames60(c, LOOK_COOLDOWN_FRAMES);
        for slot in 0..SLOT_COUNT {
            if let Some(id) = look_at_slot(c, rider, slot, heading, cooldown)? {
                return play_look(c, rider, id);
            }
        }
    }

    gcall(c, RAND_NEXT_GAME, NO_ARGS)?;
    for slot in 0..SLOT_COUNT {
        if let Some(id) = glance_at_slot(c, rider, slot, heading)? {
            return play_look(c, rider, id);
        }
    }
    Ok(())
}

fn a_rider_update_idle_look_anim(c: &mut Cpu) {
    adapt(c, e_rider_update_idle_look_anim)
}

fn e_rider_update_idle_look_anim(c: &mut Cpu, a: &Args) -> Done {
    rider_update_idle_look_anim(c, a.w(0))?;
    Ok(Out::VOID)
}

// --- Rider_EmptyStanceHook. --------------------------------------------------------------------

/// `void Rider_EmptyStanceHook(Rider* r)` (0x116930): the stance hook of a rider kind that has
/// none; it does nothing.
pub fn rider_empty_stance_hook(_c: &mut Cpu, _rider: u32) {}

fn a_rider_empty_stance_hook(c: &mut Cpu) {
    let rider = arg(c, 0);
    rider_empty_stance_hook(c, rider);
    crate::abi::ret(c);
}

// --- Rider_CreateFocusBox. ---------------------------------------------------------------------

/// `void Rider_CreateFocusBox(Rider* self)` (0x11bb40): allocate the focus box (0x10 bytes,
/// named), keep it at `+0x78c` and hand it to the focus manager (`world -> game -> +0xc ->
/// +0xa4`).
pub fn rider_create_focus_box(c: &mut Cpu, this: u32) -> R<()> {
    let focus_box = ssx3_game_mem::allocate::call_ea_mem_alloc_named_a(
        c,
        FOCUS_BOX_SIZE,
        FOCUS_BOX_NAME,
        0,
        0,
    )?;
    with_rider(c, this, |r| r.focus_box = focus_box);
    let world = gp_word(c, GP_WORLD);
    let game = rd32(c, world.wrapping_add(WORLD_GAME));
    let owner = c.read_object::<GameModule, _>(game, |g| g.ai);
    let manager = c.read_object::<Ai, _>(owner, |a| a.focus_man);
    ssx3_game_ui::focusman::call_focus_man_add_focus_box(c, manager, focus_box)?;
    Ok(())
}

fn a_rider_create_focus_box(c: &mut Cpu) {
    adapt(c, e_rider_create_focus_box)
}

fn e_rider_create_focus_box(c: &mut Cpu, a: &Args) -> Done {
    rider_create_focus_box(c, a.w(0))?;
    Ok(Out::VOID)
}

// --- Rider_HasRenderSlot. ----------------------------------------------------------------------

/// `bool Rider_HasRenderSlot(Rider* self)` (0x11c0e0): whether the rider's safe render tick is
/// older than the renderer's current tick (tick `-1` means never: false, with no call).
pub fn rider_has_render_slot(c: &mut Cpu, this: u32) -> R<bool> {
    let safe = read_rider(c, this, |r| r.safe_render_tick as u32);
    if safe == u32::MAX {
        return Ok(false);
    }
    let renderer = gp_word(c, GP_RENDERER);
    let view = rd32(c, renderer.wrapping_add(RENDERER_VIEW));
    let delta = rd16s(c, view.wrapping_add(VIEW_DELTA));
    let method = rd32(c, view.wrapping_add(VIEW_METHOD));
    let now = gcall(c, method, [renderer.wrapping_add(delta)])?;
    let safe = read_rider(c, this, |r| r.safe_render_tick as u32);
    Ok((safe as i32) < (now as i32))
}

fn a_rider_has_render_slot(c: &mut Cpu) {
    let ra = c.g[RA][0];
    if let Ok(v) = rider_has_render_slot(c, arg(c, 0)) {
        set_ret(c, v as u32);
        c.g[RA][0] = ra;
        c.pc = ra as u32;
    }
}

// --- Rider_PlaceAtMarker. ----------------------------------------------------------------------

/// `void Rider_PlaceAtMarker(Rider* self, int id, int type)` (0x11de60): look up the path marker
/// (`type`, `id`), tell the trick record the rider is reset, reset the sub and main state and
/// place the rider at the marker's position and direction (both with `w = 1`), type 5, snap
/// radius 0.
pub fn rider_place_at_marker(c: &mut Cpu, this: u32, id: u32, kind: u32) -> R<()> {
    let marker = ssx3_game_path::pathsys::call_find_marker(c, MARKER_TABLE, kind, id)?;
    let pos = [
        rd32(c, marker.wrapping_add(MARKER_POS)),
        rd32(c, marker.wrapping_add(MARKER_POS + 4)),
        rd32(c, marker.wrapping_add(MARKER_POS + 8)),
        FpuF32::ONE.0,
    ];
    let dir = [
        rd32(c, marker.wrapping_add(MARKER_DIR)),
        rd32(c, marker.wrapping_add(MARKER_DIR + 4)),
        rd32(c, marker.wrapping_add(MARKER_DIR + 8)),
        FpuF32::ONE.0,
    ];
    let trick = read_rider(c, this, |r| r.metrix);
    crate::ridermetrix_3::call_on_rider_reset(c, trick, 1)?;
    crate::rider_main_state::call_rider_set_sub_state(c, this, 0)?;
    crate::rider_main_state::call_rider_set_main_state(c, this, 0)?;
    c.f[12] = 0;
    lend(c, PLACE_LENT, |c, buf| {
        for (i, w) in pos.iter().enumerate() {
            wr32(c, buf + FR_PLACE_POS + 4 * i as u32, *w);
        }
        for (i, w) in dir.iter().enumerate() {
            wr32(c, buf + FR_PLACE_DIR + 4 * i as u32, *w);
        }
        crate::rider_23::call_rider_place(
            c,
            this,
            buf + FR_PLACE_POS,
            buf + FR_PLACE_DIR,
            PLACE_TYPE,
            c.f[12],
        )?;
        Ok(())
    })
}

fn a_rider_place_at_marker(c: &mut Cpu) {
    adapt(c, e_rider_place_at_marker)
}

fn e_rider_place_at_marker(c: &mut Cpu, a: &Args) -> Done {
    rider_place_at_marker(c, a.w(0), a.w(1), a.w(2))?;
    Ok(Out::VOID)
}

// --- Rider_ResetMotion. ------------------------------------------------------------------------

/// `void Rider_ResetMotion(Rider* self, int notify)` (0x11df18): clear the layer-2 sequence's
/// reset word, scale the motion quadword (`+0x1b0`) by 1/833.33 into the velocity row (`+0x1e0`,
/// its `z` word zeroed), reset the FX state and, for a notify, push the new velocity into the
/// rider's AI object (the receiver's method gets the AI object's method's answer); then post the
/// reset event to the script manager.
pub fn rider_reset_motion(c: &mut Cpu, this: u32, notify: bool) -> R<()> {
    let (motion, anim) = read_rider(c, this, |r| (ps2f::lanes(r.matrix[1]), r.rider_anim));
    let seq = ssx3_game_animation::anim_layers::call_anim_get_layer_sequence(c, anim, 2)?;
    with_sequence(c, seq, |s| s.time_scale = 0.0);
    let scale = VuF32(lit(c, LIT_RESET_SCALE).0);
    let velocity = vscale(motion, scale);
    let state = with_rider(c, this, |r| {
        r.velocity = ps2f::floats(velocity);
        r.velocity[2] = 0.0;
        r.rider_handler
    });
    crate::computer_3::call_rider_base_reset_fx(c, state)?;
    if notify {
        let ai_at = this.wrapping_add(R_AI_OBJECT);
        let ai = rd32(c, ai_at);
        let world = gp_word(c, GP_WORLD);
        let game = rd32(c, world.wrapping_add(WORLD_GAME));
        let delta = rd16s(c, ai.wrapping_add(AI_DELTA));
        let chain_a = c.read_object::<GameModule, _>(game, |g| g.view_man);
        let method = rd32(c, ai.wrapping_add(AI_METHOD));
        let chain_b = view_camera(c, chain_a, 0);
        let chain_c = c.read_object::<GameCamera, _>(chain_b, |cam| cam.controller);
        let receiver = rd32(c, chain_c.wrapping_add(CHAIN_D));
        let recv_delta = rd16s(c, receiver.wrapping_add(RECV_DELTA));
        let answer = gcall(c, method, [ai_at.wrapping_add(delta), chain_a, ai_at])?;
        let recv_method = rd32(c, receiver.wrapping_add(RECV_METHOD));
        gcall(c, recv_method, [chain_c.wrapping_add(recv_delta), answer])?;
    }
    let script_man = rd32(c, gp(c).wrapping_add(GP_SCRIPT_MAN));
    gcall(c, POST_RESET_EVENT, [script_man])?;
    Ok(())
}

fn a_rider_reset_motion(c: &mut Cpu) {
    adapt(c, e_rider_reset_motion)
}

fn e_rider_reset_motion(c: &mut Cpu, a: &Args) -> Done {
    let notify = a.d(1) != 0;
    rider_reset_motion(c, a.w(0), notify)?;
    Ok(Out::VOID)
}

/// The replacements of this unit: (address, adapter, name).
/// Rider_UpdateIdleLookAnim called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_update_idle_look_anim(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00115d48;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_update_idle_look_anim)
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
        let r = rider_update_idle_look_anim(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Rider_EmptyStanceHook called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_empty_stance_hook(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x00116930;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_empty_stance_hook)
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
        let rider = x0;
        rider_empty_stance_hook(c, rider);
        crate::abi::ret(c);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Rider_CreateFocusBox called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_create_focus_box(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0011bb40;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_create_focus_box)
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
        let r = rider_create_focus_box(c, x0);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Rider_HasRenderSlot called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_has_render_slot(
    c: &mut Cpu,
    x0: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0011c0e0;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_has_render_slot)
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
        if let Ok(v) = rider_has_render_slot(c, x0) {
            set_ret(c, v as u32);
            c.g[RA][0] = ra;
            c.pc = ra as u32;
        }
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Rider_ResetMotion called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_reset_motion(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0011df18;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_reset_motion)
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
        let notify = ssx3_ee_rt::cpu::sx(x1) != 0;
        let r = rider_reset_motion(c, x0, notify);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

/// Rider_PlaceAtMarker called directly (`tools/direct_calls.py`): its adapter's body on these arguments, or
/// its slot when something re-hooked it after the ports were installed.
pub fn call_rider_place_at_marker(
    c: &mut Cpu,
    x0: u32,
    x1: u32,
    x2: u32,
) -> Result<u32, ssx3_game_base::call::Unwound> {
    const AT: u32 = 0x0011de60;
    static SLOT: std::sync::OnceLock<ssx3_ee_rt::funcs::PortSlot> = std::sync::OnceLock::new();
    if SLOT
        .get_or_init(|| ssx3_game_base::ports::slot(AT))
        .rehooked(a_rider_place_at_marker)
    {
        return ssx3_game_base::call::gcall(c, AT, [x0, x1, x2]);
    }
    let _call =
        ssx3_game_base::ports::Direct::enter(AT, [x0 as u64, x1 as u64, x2 as u64, 0, 0, 0, 0, 0]);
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
        let r = rider_place_at_marker(c, x0, x1, x2);
        done_void(c, ra, r);
    })(c);
    ssx3_game_base::call::returned(c, ssx3_game_base::call::JOB_RA)?;
    Ok(c.g[ssx3_ee_rt::cpu::reg::V0][0] as u32)
}

pub const TYPED: &[(u32, GuestFn, &str)] = &[
    (
        0x0011_5d48,
        a_rider_update_idle_look_anim,
        "Rider_UpdateIdleLookAnim",
    ),
    (
        0x0011_6930,
        a_rider_empty_stance_hook,
        "Rider_EmptyStanceHook",
    ),
    (
        0x0011_bb40,
        a_rider_create_focus_box,
        "Rider_CreateFocusBox",
    ),
    (0x0011_c0e0, a_rider_has_render_slot, "Rider_HasRenderSlot"),
    (0x0011_de60, a_rider_place_at_marker, "Rider_PlaceAtMarker"),
    (0x0011_df18, a_rider_reset_motion, "Rider_ResetMotion"),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::difftest::fakes::{self, fall_back, hook};
    use crate::difftest::{DATA, GAME_GP, Rng, elf_image, put_floats};
    use ssx3_ee_rt::cpu::sx;
    use ssx3_game_base::difftest::Portable as _;

    // Rider offsets the fixtures write raw (the layout the old body reads).
    const R_ANIM: u32 = 0x784;
    const R_IDLE_CLOCK: u32 = 0x35c;
    const R_HEADING_VEC: u32 = 0x1b0;
    const R_SIDE_FLAG: u32 = 0x320;
    const R_LOOK_SOURCE: u32 = 0x8c0;
    const R_GLANCE_SOURCE: u32 = 0x8d0;
    const SLOT_SIZE: u32 = 0x24;
    const SLOT_PRESENT: u32 = 0x0;
    const SLOT_DIST: u32 = 0x8;
    const SLOT_ANGLE: u32 = 0xc;
    const SLOT_VISIBLE: u32 = 0x1c;
    const SLOT_STAMP: u32 = 0x20;
    const R_FOCUS_BOX: u32 = 0x78c;
    const R_TRICK: u32 = 0x790;
    const R_STATE: u32 = 0x77c;
    const R_SAFE_TICK: u32 = 0x888;
    const R_VELOCITY: u32 = 0x1e0;
    const R_MOTION_VEC: u32 = 0x1b0;

    /// The gate word of this module's fakes and its magic.
    const GATE: u32 = DATA + 0x6560;
    const MAGIC: u32 = 0x5e07_0056;

    // Fixture data lives in `DATA+0x10000..0x40000`.
    const MARKER: u32 = DATA + 0x10000;
    const THIS: u32 = DATA + 0x11000;
    const ANIM: u32 = DATA + 0x12000;
    const SEQ: u32 = DATA + 0x12100;
    const BOX: u32 = DATA + 0x12200;
    /// The singleton chains (world, game, ...), each object 0x100 apart.
    const WORLD: u32 = DATA + 0x14000;
    const OBJ_1: u32 = DATA + 0x14100;
    const OBJ_2: u32 = DATA + 0x14200;
    const OBJ_3: u32 = DATA + 0x14300;
    const OBJ_4: u32 = DATA + 0x14400;
    const OBJ_5: u32 = DATA + 0x14500;
    const AI_OBJ: u32 = DATA + 0x14600;
    const RENDERER: u32 = DATA + 0x14700;
    const VIEW: u32 = DATA + 0x14800;
    /// The answers and counters of the fakes.
    const FX: u32 = DATA + 0x20000;
    const FX_BUSY: u32 = FX;
    /// Two answers of `Rand_NextGame` (first call, later calls) and the call counter.
    const FX_RAND: u32 = FX + 4;
    const FX_RAND_COUNT: u32 = FX + 0xc;
    const FX_NOW: u32 = FX + 0x10;
    const FX_MARKER: u32 = FX + 0x14;
    const FX_SLOT_A: u32 = FX + 0x18;
    const FX_SLOT_B: u32 = FX + 0x1c;
    /// The record the fakes write what they were handed to (and its next-free pointer).
    const REC: u32 = DATA + 0x38000;
    const REC_NEXT: u32 = DATA + 0x37ff0;
    /// Where the wrappers store `v0`.
    const RES: u32 = DATA + 0x37fe0;
    /// The functions the method slots point at (real functions with gated fakes).
    const FN_A: u32 = 0x0011_d640;
    const FN_B: u32 = 0x0011_fee8;

    fn put32(c: &mut Cpu, a: u32, v: u32) {
        c.bus.write32(a, v);
    }

    /// Append words to the fakes' record.
    fn rec_words(c: &mut Cpu, words: &[u32]) {
        let mut p = c.bus.read32(REC_NEXT);
        if p == 0 {
            p = REC;
        }
        for w in words {
            c.bus.write32(p, *w);
            p += 4;
        }
        c.bus.write32(REC_NEXT, p);
    }

    /// Append `len` bytes of memory to the record.
    fn rec_mem(c: &mut Cpu, a: u32, len: u32) {
        let words: Vec<u32> = (0..len / 4).map(|i| c.bus.read32(a + 4 * i)).collect();
        rec_words(c, &words);
    }

    fn reg32(c: &Cpu, r: usize) -> u32 {
        c.g[r][0] as u32
    }

    macro_rules! gated_fakes {
        ($($name:ident $shard:ident $slot:ident $gen:ident |$c:ident| $body:block)*) => {
            $(
                fn $name($c: &mut Cpu) {
                    if $c.bus.read32(GATE) != MAGIC {
                        return fall_back($c);
                    }
                    let v: u32 = $body;
                    $c.g[V0][0] = sx(v);
                    $c.pc = $c.g[RA][0] as u32;
                }
            )*

            /// Hook the fakes into the override slots (once per process) and open the gate
            /// for this machine.
            fn arm(c: &mut Cpu) {
                $(hook(ssx3_game_base::ports::named(stringify!(ssx3_ee::$shard::$slot)), $name);)*
                c.bus.write32(GATE, MAGIC);
            }
        };
    }

    gated_fakes! {
        // AnimController_GetLayerAnimEntry: the fixture's busy answer.
        fake_layer_entry s10 OVERRIDE_00311AE8 f_00311ae8__generated |c| {
            c.bus.read32(FX_BUSY)
        }
        // AnimController_GetLayerSequence: the fixture's sequence record.
        fake_layer_seq s10 OVERRIDE_00311B20 f_00311b20__generated |c| {
            let _ = &c;
            SEQ
        }
        // Math_Atan: the arc tangent of f12 in f0.
        fake_atan s10 OVERRIDE_0031C228 f_0031c228__generated |c| {
            let f12 = f32::from_bits(c.f[12]);
            c.f[0] = f12.patan().to_bits();
            0
        }
        // Rand_NextGame: the fixture's roll for the first call, another for the later ones.
        fake_rand s10 OVERRIDE_00317810 f_00317810__generated |c| {
            let n = c.bus.read32(FX_RAND_COUNT);
            c.bus.write32(FX_RAND_COUNT, n + 1);
            c.bus.read32(FX_RAND + 4 * n.min(1))
        }
        // AI_GetFrameCounter: the fixture's tick.
        fake_frame_counter s00 OVERRIDE_001298C8 f_001298c8__generated |c| {
            c.bus.read32(FX_NOW)
        }
        // AnimController_PlayAnim: nothing to answer (the call log has it all).
        fake_play_anim s10 OVERRIDE_003128E8 f_003128e8__generated |c| {
            let _ = &c;
            0
        }
        // EA_MemAllocNamed: the fixture's box.
        fake_alloc s10 OVERRIDE_00317D70 f_00317d70__generated |c| {
            let _ = &c;
            BOX
        }
        fake_add_focus_box s00 OVERRIDE_001033B0 f_001033b0__generated |c| {
            let _ = &c;
            0
        }
        // PathData_FindMarker: the fixture's marker (or null).
        fake_find_marker s07 OVERRIDE_0026B5E0 f_0026b5e0__generated |c| {
            c.bus.read32(FX_MARKER)
        }
        fake_on_rider_reset s00 OVERRIDE_00119368 f_00119368__generated |c| {
            let _ = &c;
            0
        }
        fake_set_sub_state s00 OVERRIDE_0011FEC8 f_0011fec8__generated |c| {
            let _ = &c;
            0
        }
        fake_set_main_state s00 OVERRIDE_0011FE78 f_0011fe78__generated |c| {
            let _ = &c;
            0
        }
        // Rider_Place: records the position and direction buffers and the snap radius.
        fake_place s00 OVERRIDE_0011D660 f_0011d660__generated |c| {
            let (p, d) = (reg32(c, A1), reg32(c, A2));
            rec_mem(c, p, 0x10);
            rec_mem(c, d, 0x10);
            let f12 = c.f[12];
            rec_words(c, &[f12]);
            0
        }
        fake_reset_fx s00 OVERRIDE_00111890 f_00111890__generated |c| {
            let _ = &c;
            0
        }
        fake_post_reset s10 OVERRIDE_003099F8 f_003099f8__generated |c| {
            let _ = &c;
            0
        }
        // The method slots: the fixture's answers.
        fake_slot_a s00 OVERRIDE_0011D640 f_0011d640__generated |c| {
            c.bus.read32(FX_SLOT_A)
        }
        fake_slot_b s00 OVERRIDE_0011FEE8 f_0011fee8__generated |c| {
            c.bus.read32(FX_SLOT_B)
        }
    }

    fn store_v0(c: &mut Cpu) {
        let v = c.g[V0][0] as u32;
        c.bus.write32(RES, v);
    }

    fn new_idle(c: &mut Cpu) {
        a_rider_update_idle_look_anim(c);
    }

    fn new_hook(c: &mut Cpu) {
        a_rider_empty_stance_hook(c);
    }

    fn new_focus(c: &mut Cpu) {
        a_rider_create_focus_box(c);
    }

    fn new_slot(c: &mut Cpu) {
        a_rider_has_render_slot(c);
        store_v0(c);
    }

    fn new_marker(c: &mut Cpu) {
        a_rider_place_at_marker(c);
    }

    fn new_reset(c: &mut Cpu) {
        a_rider_reset_motion(c);
    }

    fn run(typed: fn(&mut Cpu), salt: u64, seeds: u32, fix: &dyn Fn(&mut Cpu, &mut Rng, u32)) {
        fakes::boundary_mapped(
            typed,
            seeds,
            &|c, seed| {
                let mut r = fakes::machine(c, seed, 0x5e07_0056_0000 ^ salt, 0);
                elf_image(c);
                arm(c);
                c.g[RA][0] = sx(0x0040_0000 + 8 * seed);
                fix(c, &mut r, seed);
            },
            fakes::kernel_map,
            &[],
        );
    }

    /// A random float in `[-range, range)` (bits).
    fn rf(r: &mut Rng, range: f32) -> u32 {
        r.f32(range)
    }

    fn put64(c: &mut Cpu, a: u32, v: u64) {
        c.bus.write64(a, v);
    }

    fn rand64(r: &mut Rng) -> u64 {
        (r.next_u32() as u64) << 32 | r.next_u32() as u64
    }

    /// The idle-look fixture: the rider, its controller, the six slots, the fakes' answers.
    /// `rem` is the first roll's remainder (the second roll is random); `clock` the idle clock.
    fn idle_fixture(c: &mut Cpu, r: &mut Rng, seed: u32, rem: u32, clock: f32, vel: [u32; 2]) {
        let now = 5000u32;
        put32(c, THIS + R_ANIM, ANIM);
        put64(c, ANIM + 0x20, rand64(r));
        put32(c, FX_BUSY, if seed % 9 == 4 { 0x12 } else { 0 });
        put32(c, FX_NOW, now);
        put32(c, FX_RAND, 100 * (r.next_u32() % 40) + rem);
        put32(c, FX_RAND + 4, r.next_u32());
        put32(c, THIS + R_IDLE_CLOCK, clock.to_bits());
        put32(c, THIS + R_HEADING_VEC, vel[0]);
        put32(c, THIS + R_HEADING_VEC + 4, vel[1]);
        put32(c, THIS + R_SIDE_FLAG, r.next_u32() % 2);
        put64(c, THIS + R_LOOK_SOURCE, rand64(r));
        put64(c, THIS + R_GLANCE_SOURCE, rand64(r));
        for i in 0..SLOT_COUNT as u32 {
            let slot = THIS + SLOT_SIZE * i;
            put32(c, slot + SLOT_PRESENT, (r.next_u32() % 4 != 0) as u32);
            put32(c, slot + SLOT_VISIBLE, (r.next_u32() % 5 != 0) as u32);
            let dist = if r.next_u32() % 4 == 0 {
                1500.0f32
            } else {
                (r.next_u32() % 1000) as f32
            };
            put32(c, slot + SLOT_DIST, dist.to_bits());
            let angle = (r.next_u32() % 14000) as f32 * 0.001 - 7.0;
            put32(c, slot + SLOT_ANGLE, angle.to_bits());
            let age = [0u32, 1, 599, 600, 601, 3000][(r.next_u32() % 6) as usize];
            put32(c, slot + SLOT_STAMP, now - age);
        }
        c.g[A0][0] = sx(THIS);
    }

    /// The `.lit4` constants of `Rider_UpdateIdleLookAnim` (the synthetic image holds hash words
    /// there): the clock step, the heading's quarter and half turns, the look and glance limits
    /// and the turn wraps.
    fn idle_lits() -> [(u32, f32); 12] {
        [
            (GAME_GP - LIT_IDLE_STEP, 1.0 / 60.0),
            (GAME_GP - LIT_HEADING_NEG, -std::f32::consts::FRAC_PI_2),
            (GAME_GP - LIT_HEADING_POS, std::f32::consts::FRAC_PI_2),
            (GAME_GP - LIT_TURN_ADD, std::f32::consts::PI),
            (GAME_GP - LIT_TURN_SUB, std::f32::consts::PI),
            (GAME_GP - LIT_LOOK_NEAR, 60.0f32.to_radians()),
            (GAME_GP - LIT_LOOK_BEHIND, 135.0f32.to_radians()),
            (GAME_GP - LIT_INV_TURN, 1.0 / std::f32::consts::TAU),
            (GAME_GP - LIT_TURN, std::f32::consts::TAU),
            (GAME_GP - LIT_GLANCE_LIMIT, 120.0f32.to_radians()),
            (GAME_GP - LIT_GLANCE_INV_TURN, 1.0 / std::f32::consts::TAU),
            (GAME_GP - LIT_GLANCE_TURN, std::f32::consts::TAU),
        ]
    }

    /// `Rider_UpdateIdleLookAnim`. By seed: layer 1 busy (1 in 9: the clock is cleared); the
    /// clock below 1 s after the step (0.0, 0.5, 0.98333) or past it; the velocity row (x, y)
    /// all zero (the heading is `y`; some seeds a negative zero), x zero with y positive or
    /// negative (the quarter turns), x negative with y positive (half turn added) or negative
    /// (subtracted), x positive, and edge floats; the first roll under 90 (the look loop) or not
    /// (95: only the glance loop); six slots each present or not, visible or not, within 1000 or
    /// not, at random angles (the wrapped difference near, past 60 degrees, past 120, past 135,
    /// both signs), looked at 0, 1, 599, 600, 601 or 3000 ticks ago (the cooldown on both sides
    /// of its edge); the side flag 0 or 1 (the look and glance directions both ways). Not
    /// reachable: a callee unwinding.
    #[test]
    fn rider_update_idle_look_anim_boundary() {
        run(new_idle, 0x115d48, 1500, &|c, r, seed| {
            c.pc = 0x0011_5d48;
            put_floats(c, &idle_lits());
            let clock = match seed % 8 {
                0 => 0.0f32,
                1 => 0.5,
                2 => 0.983_333_3,
                3 => 0.99,
                _ => 1.0 + (r.next_u32() % 100) as f32 * 0.01,
            };
            let f = |r: &mut Rng| ((r.next_u32() % 2000) as f32 * 0.001 - 1.0).to_bits();
            let vel = match seed % 9 {
                0 => [0, 0],
                1 => [0, 0.5f32.to_bits()],
                2 => [0, (-0.5f32).to_bits()],
                3 => [(-0.5f32).to_bits(), f(r)],
                4 => [0x8000_0000, 0],
                5 => [r.edge_f32(), r.edge_f32()],
                6 => [(-0.5f32).to_bits(), 0x3f00_0000],
                7 => [0.5f32.to_bits(), (-0.25f32).to_bits()],
                _ => [f(r), f(r)],
            };
            let rem = if seed % 10 == 0 {
                95
            } else {
                r.next_u32() % 90
            };
            idle_fixture(c, r, seed, rem, clock, vel);
        });
    }

    /// Typed only: the rider looked at 90 degrees to the side is looked at again only after 10 s
    /// (600 frames at 60 Hz: 600 ticks at 60, 1200 at 120, 2400 at 240).
    #[test]
    fn rider_update_idle_look_anim_cooldown_is_a_duration() {
        let now = 5000u32;
        // True when the rider looked at rider 0 (about 90 degrees to the right of the heading,
        // looked at `age` ticks ago): its stamp becomes `now`.
        let looked = |hz: u32, age: u32| -> bool {
            let mut c = crate::difftest::fresh();
            let mut r = Rng(0x5e07_0056_0001);
            elf_image(&mut c);
            crate::difftest::put_equal_floats(&mut c, &idle_lits());
            c.g[GP][0] = GAME_GP as u64;
            arm(&mut c);
            tick::set_for_test(&mut c, hz);
            idle_fixture(&mut c, &mut r, 1, 0, 2.0, [1.0f32.to_bits(), 0]);
            for i in 0..SLOT_COUNT as u32 {
                put32(&mut c, THIS + SLOT_SIZE * i + SLOT_PRESENT, 0);
            }
            let slot = THIS;
            put32(&mut c, slot + SLOT_PRESENT, 1);
            put32(&mut c, slot + SLOT_VISIBLE, 1);
            put32(&mut c, slot + SLOT_DIST, 100.0f32.to_bits());
            put32(
                &mut c,
                slot + SLOT_ANGLE,
                std::f32::consts::FRAC_PI_2.to_bits(),
            );
            put32(&mut c, slot + SLOT_STAMP, now - age);
            put32(&mut c, FX_BUSY, 0);
            assert!(rider_update_idle_look_anim(&mut c, THIS).is_ok());
            c.bus.read32(slot + SLOT_STAMP) == now
        };
        assert!(looked(60, 600), "60 Hz: 600 ticks have passed");
        assert!(!looked(60, 599), "60 Hz: inside 600 ticks");
        for hz in [120u32, 240] {
            let ticks = 10 * hz;
            assert!(!looked(hz, 600), "{hz} Hz: 600 ticks is not 10 s");
            assert!(!looked(hz, ticks - 1), "{hz} Hz: inside 10 s");
            assert!(looked(hz, ticks), "{hz} Hz: 10 s passed");
        }
    }

    /// `Rider_EmptyStanceHook`: nothing (no calls, no writes).
    #[test]
    fn rider_empty_stance_hook_boundary() {
        run(new_hook, 0x116930, 8, &|c, r, _| {
            c.pc = 0x0011_6930;
            c.g[A0][0] = sx(r.next_u32());
        });
    }

    /// `Rider_CreateFocusBox`. One path: the focus box is allocated, kept in the rider and handed
    /// to the focus manager found through the world singleton; the chain words are random.
    #[test]
    fn rider_create_focus_box_boundary() {
        run(new_focus, 0x11bb40, 40, &|c, r, _| {
            c.pc = 0x0011_bb40;
            put32(c, GAME_GP - GP_WORLD, WORLD);
            put32(c, WORLD + WORLD_GAME, OBJ_1);
            put32(c, OBJ_1 + 0xc, OBJ_2);
            put32(c, OBJ_2 + 0xa4, r.next_u32());
            put32(c, THIS + R_FOCUS_BOX, r.next_u32());
            c.g[A0][0] = sx(THIS);
        });
    }

    /// `Rider_HasRenderSlot`. By seed: no safe tick (-1: false, no call); otherwise the renderer's
    /// answer below, equal to or above the rider's tick (and a negative rider tick, a negative
    /// answer, the extremes), the view's `this` adjustment positive or negative.
    #[test]
    fn rider_has_render_slot_boundary() {
        run(new_slot, 0x11c0e0, 300, &|c, r, seed| {
            c.pc = 0x0011_c0e0;
            let tick = match seed % 6 {
                0 => u32::MAX,
                1 => 0x8000_0000,
                2 => 0x7fff_ffff,
                3 => (r.next_u32() % 100) | 0xffff_ff00,
                _ => r.next_u32() % 100_000,
            };
            put32(c, THIS + R_SAFE_TICK, tick);
            put32(c, GAME_GP - GP_RENDERER, RENDERER);
            put32(c, RENDERER + RENDERER_VIEW, VIEW);
            let delta = (r.next_u32() as i16 as i32 & !3) as u32;
            c.bus.write16(VIEW + VIEW_DELTA, delta as u16);
            put32(c, VIEW + VIEW_METHOD, FN_B);
            let answer = match r.next_u32() % 6 {
                0 => tick,
                1 => tick.wrapping_add(1),
                2 => tick.wrapping_sub(1),
                3 => r.next_u32(),
                4 => 0x8000_0000,
                _ => 0x7fff_ffff,
            };
            put32(c, FX_SLOT_B, answer);
            c.g[A0][0] = sx(THIS);
        });
    }

    /// `Rider_PlaceAtMarker`. One path: the marker (edge floats; null for 1 in 6 seeds, the words
    /// at 8..0x20 of address 0), the id and type random, the trick record random. The fake
    /// placement records the position and direction buffers (so the `w = 1` lanes and the lane
    /// order are compared) and the snap radius.
    #[test]
    fn rider_place_at_marker_boundary() {
        run(new_marker, 0x11de60, 200, &|c, r, seed| {
            c.pc = 0x0011_de60;
            for i in 0..8 {
                let w = r.edge_f32();
                put32(c, MARKER + 4 * i, w);
            }
            put32(c, FX_MARKER, if seed % 6 == 0 { 0 } else { MARKER });
            put32(c, THIS + R_TRICK, r.next_u32());
            c.g[A0][0] = sx(THIS);
            c.g[A1][0] = sx(r.next_u32());
            c.g[A2][0] = sx(r.next_u32());
        });
    }

    /// `Rider_ResetMotion`. By seed: notify (the receiver chain: this adjustments positive or
    /// negative, the method's answer handed on) or not (1 in 3); the motion quadword random
    /// with edge floats and zero lanes; the scale from the image's `.lit4` or a random float;
    /// the script manager word random. The velocity row and its `z` word are compared through
    /// RAM.
    #[test]
    fn rider_reset_motion_boundary() {
        run(new_reset, 0x11df18, 300, &|c, r, seed| {
            c.pc = 0x0011_df18;
            put32(c, THIS + R_ANIM, ANIM);
            put32(c, THIS + R_STATE, r.next_u32());
            put32(c, SEQ + 0x90, r.next_u32());
            for i in 0..4u32 {
                let w = match (seed / 3 + i) % 5 {
                    0 => r.edge_f32(),
                    1 => 0,
                    _ => rf(r, 100.0),
                };
                put32(c, THIS + R_MOTION_VEC + 4 * i, w);
                put32(c, THIS + R_VELOCITY + 4 * i, r.next_u32());
            }
            if seed % 2 == 0 {
                let v = rf(r, 2.0);
                put32(c, GAME_GP - LIT_RESET_SCALE, v);
            }
            put32(c, GAME_GP + GP_SCRIPT_MAN, r.next_u32());
            put32(c, GAME_GP - GP_WORLD, WORLD);
            put32(c, WORLD + WORLD_GAME, OBJ_1);
            put32(c, OBJ_1 + 0x84, OBJ_2);
            put32(c, OBJ_2 + CHAIN_B, OBJ_3);
            put32(c, OBJ_3 + 0xa0, OBJ_4);
            put32(c, OBJ_4 + CHAIN_D, OBJ_5);
            let delta2 = (r.next_u32() as i16 as i32 & !3) as u32;
            c.bus.write16(OBJ_5 + RECV_DELTA, delta2 as u16);
            put32(c, OBJ_5 + RECV_METHOD, FN_B);
            put32(c, THIS + R_AI_OBJECT, AI_OBJ);
            let delta1 = (r.next_u32() as i16 as i32 & !3) as u32;
            c.bus.write16(AI_OBJ + AI_DELTA, delta1 as u16);
            put32(c, AI_OBJ + AI_METHOD, FN_A);
            put32(c, FX_SLOT_A, r.next_u32());
            put32(c, FX_SLOT_B, r.next_u32());
            // Half the seeds: the view manager is a live typed object with wrong bytes behind it.
            if seed / 2 % 2 == 1 {
                crate::difftest::adopt_stale::<ssx3_game_base::view_man::GameViewMan>(c, OBJ_2);
            }
            c.g[A0][0] = sx(THIS);
            c.g[A1][0] = if seed % 3 == 0 {
                0
            } else {
                // A non-zero notify with a random upper half.
                (r.next_u32() as u64) << 32 | (1 + r.next_u32() % 5) as u64
            };
        });
    }
}
